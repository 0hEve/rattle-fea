//! Symmetric V-cycle with rediscretized Tet4 matrices on the same physical box.
//! Restriction is the exact transpose of interpolation (including projections).
use super::{lines, math, side, spacing, Cancel, Dims, Locks, Matrix, Ordering, V3};
use anyhow::{ensure, Result};
use std::sync::Mutex;

pub(super) enum Cycle {
    Direct(Vec<f64>),
    Recursive(Box<Coarse>),
}

pub(super) struct Coarse {
    matrix: Matrix,
    cycle: Cycle,
    prolong: Transfer,
    restrict: Transfer,
    work: Mutex<Work>,
}

#[derive(Default)]
struct Work {
    x: Vec<V3>,
    rhs: Vec<V3>,
    correction: Vec<V3>,
}

impl Cycle {
    pub(super) fn new(a: &Matrix, size: V3, lame: (f64, f64), cancel: &Cancel) -> Result<Self> {
        ensure!(!cancel.load(Ordering::Relaxed), "cancelled");
        let count = a.n.iter().product::<usize>();
        if count <= 64 {
            return Ok(Self::Direct(factor(a)?));
        }
        // Coarsen the most closely spaced directions first on stretched grids.
        // Leave each pair of end planes in place, even for an odd cell count.
        let h = spacing(a.n, size);
        let min_h = (0..3)
            .filter(|&j| a.n[j] > 2)
            .map(|j| h[j])
            .fold(f64::INFINITY, f64::min);
        let n = std::array::from_fn(|j| {
            if h[j] <= 1.6 * min_h {
                (a.n[j] - 1).div_ceil(2) + 1
            } else {
                a.n[j]
            }
        });
        let coarse_count = n.iter().product();
        let mut fixed = vec![[false; 3]; coarse_count];
        for &(i, lock) in &a.fixed {
            let at = [i % a.n[0], i / a.n[0] % a.n[1], i / (a.n[0] * a.n[1])];
            let [x, y, z]: Dims = std::array::from_fn(|j| {
                let (lo, frac) = math::position(at[j], a.n[j], n[j]);
                lo + usize::from(frac >= 0.5)
            });
            let c = &mut fixed[x + n[0] * (y + n[1] * z)];
            for j in 0..3 {
                c[j] |= lock[j];
            }
        }
        let matrix = Matrix::new(n, size, lame, &fixed)?;
        let cycle = Self::new(&matrix, size, lame, cancel)?;
        let (prolong, restrict) = Transfer::pair(a.n, n);
        Ok(Self::Recursive(Box::new(Coarse {
            matrix,
            cycle,
            prolong,
            restrict,
            work: Mutex::default(),
        })))
    }

    pub(super) fn apply(&self, a: &Matrix, r: &[V3], z: &mut [V3]) {
        match self {
            Self::Direct(k) => {
                z.copy_from_slice(r);
                a.project(z);
                math::solve(k, z.as_flattened_mut());
            }
            Self::Recursive(coarse) => {
                // Reuse storage between iterations, without holding a mutex
                // across Rayon work or sharing live buffers between callers.
                let mut work = std::mem::take(&mut *coarse.work.lock().unwrap());
                let Work { x, rhs, correction } = &mut work;
                let count = coarse.matrix.n.iter().product();
                x.resize(r.len(), [0.0; 3]);
                rhs.resize(count, [0.0; 3]);
                correction.resize(count, [0.0; 3]);
                // Starting at zero, pre-smooth, then reuse the output for the residual.
                a.map(x, |i, row| math::jacobi([0.0; 3], row.smoother, r[i]));
                a.project(x);
                a.map(z, |i, row| math::residual(r[i], a.product(i, row, x)));
                a.project(z);
                coarse.restrict.apply(z, rhs, false);
                coarse.cycle.apply(&coarse.matrix, rhs, correction);
                coarse.prolong.apply(correction, x, true);
                a.project(x);
                // The matching post-sweep makes the whole correction symmetric.
                a.map(z, |i, row| {
                    let residual = math::residual(r[i], a.product(i, row, x));
                    math::jacobi(x[i], row.smoother, residual)
                });
                a.project(z);
                *coarse.work.lock().unwrap() = work;
            }
        }
    }
}

fn factor(a: &Matrix) -> Result<Vec<f64>> {
    let count = a.n.iter().product::<usize>();
    let n = 3 * count;
    let mut k = vec![0.0; n * n];
    let mut locked = vec![Locks::default(); count];
    for &(i, lock) in &a.fixed {
        locked[i] = lock;
    }
    let [nx, ny, nz] = a.n;
    for i in 0..count {
        let row =
            &a.rows[side(i % nx, nx) + 3 * side(i / nx % ny, ny) + 9 * side(i / (nx * ny), nz)];
        for &(delta, block) in row.edges.iter().chain(std::iter::once(&(0, row.center))) {
            let j = (i as isize + delta) as usize;
            for c in 0..3 {
                for d in 0..3 {
                    if !locked[i][c] && !locked[j][d] {
                        k[(3 * i + c) * n + 3 * j + d] = block[c][d];
                    }
                }
            }
        }
    }
    for i in 0..n {
        let d = &mut k[i * n + i];
        // Point supports can coincide after coarsening. A relative shift
        // belongs only to the coarse preconditioner, never the physical K.
        if locked[i / 3][i % 3] {
            *d = 1.0;
        } else {
            *d *= 1.0 + 1e-10;
        }
    }
    ensure!(math::factor(&mut k, n), "invalid coarse grid factor");
    Ok(k)
}

// Ratios are in [1,2], so a coarse hat has at most four nonzero fine samples.
#[derive(Clone, Copy, Default)]
struct Hat {
    start: usize,
    len: usize,
    weights: [f64; 4],
}

impl Hat {
    fn push(&mut self, index: usize, weight: f64) {
        if self.len == 0 {
            self.start = index;
        }
        debug_assert_eq!(index, self.start + self.len);
        self.weights[self.len] = weight;
        self.len += 1;
    }

    #[inline]
    fn taps(&self) -> impl Iterator<Item = (usize, f64)> + '_ {
        self.weights[..self.len]
            .iter()
            .enumerate()
            .map(|(i, &v)| (self.start + i, v))
    }
}

struct Transfer {
    source: Dims,
    axes: [Vec<Hat>; 3],
}

impl Transfer {
    fn pair(fine: Dims, coarse: Dims) -> (Self, Self) {
        let mut p = Self {
            source: coarse,
            axes: fine.map(|n| vec![Hat::default(); n]),
        };
        let mut r = Self {
            source: fine,
            axes: coarse.map(|n| vec![Hat::default(); n]),
        };
        for axis in 0..3 {
            for (i, hat) in p.axes[axis].iter_mut().enumerate() {
                let (j, frac) = math::position(i, fine[axis], coarse[axis]);
                hat.push(j, 1.0 - frac);
                r.axes[axis][j].push(i, 1.0 - frac);
                if frac != 0.0 {
                    hat.push(j + 1, frac);
                    r.axes[axis][j + 1].push(i, frac);
                }
            }
        }
        (p, r)
    }

    fn apply(&self, x: &[V3], y: &mut [V3], add: bool) {
        let [nx, ny, _] = self.source;
        let [xs, ys, zs] = &self.axes;
        lines(y, xs.len(), |j, line| {
            let yt = &ys[j % ys.len()];
            let zt = &zs[j / ys.len()];
            for (dest, xt) in line.iter_mut().zip(xs) {
                let mut value = if add { *dest } else { [0.0; 3] };
                for (iz, wz) in zt.taps() {
                    for (iy, wy) in yt.taps() {
                        let base = nx * (iy + ny * iz);
                        for (ix, wx) in xt.taps() {
                            math::add_scaled(&mut value, wx * (wy * wz), x[base + ix]);
                        }
                    }
                }
                *dest = value;
            }
        });
    }
}
