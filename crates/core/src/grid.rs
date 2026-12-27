//! Matrix-free Cartesian Tet4 stiffness and geometric multigrid.
//! The mesh stores x fastest. A cell corner's bits are x, y and z,
//! so every Freudenthal edge changes a nonempty subset of bits in one direction.
use crate::{kernel, Cancel, Material, Mesh, System, V3};
use anyhow::{ensure, Context, Result};
use rayon::prelude::*;
use std::sync::atomic::Ordering;

#[path = "grid/math.rt"]
mod math;
mod multigrid;
#[path = "grid/standalone.rt"]
pub(crate) mod standalone;
use multigrid::Cycle;

type Block = [V3; 3];
type Dims = [usize; 3];
type Locks = [bool; 3];

/// Build from a validated block mesh. The grid marker certifies the six
/// Freudenthal paths per cell. Clear it if editing the mesh topology.
pub fn build<'a>(
    mesh: &'a Mesh,
    material: &Material,
    fixed: &'a [[bool; 3]],
    cancel: &Cancel,
) -> anyhow::Result<Box<dyn System + 'a>> {
    ensure!(!cancel.load(Ordering::Relaxed), "cancelled");
    let cells = mesh.grid.context("expected a Cartesian Tet4 mesh")?;
    let n = cells.map(|c| c.saturating_add(1));
    let count = n.into_iter().try_fold(1usize, usize::checked_mul);
    ensure!(
        !cells.contains(&0)
            && count == Some(mesh.nodes.len())
            && fixed.len() == mesh.nodes.len()
            && mesh.tets.len() == 6 * cells.iter().product::<usize>(),
        "invalid grid dimensions, element count or constraint count"
    );
    let size = mesh.nodes[mesh.nodes.len() - 1];
    ensure!(
        size.iter().all(|v| v.is_finite() && *v > 0.0),
        "invalid grid dimensions"
    );
    let h = spacing(n, size);
    let [nx, ny, _] = n;
    ensure!(
        mesh.nodes
            .par_iter()
            .with_min_len(4096)
            .enumerate()
            .all(|(i, p)| {
                let at = [i % nx, i / nx % ny, i / (nx * ny)];
                (0..3).all(|a| (p[a] - h[a] * at[a] as f64).abs() <= 8.0 * f64::EPSILON * size[a])
            }),
        "expected uniformly spaced Cartesian nodes in x-fast order"
    );
    ensure!(
        material.young_mpa.is_finite()
            && material.young_mpa > 0.0
            && material.poisson > -1.0
            && material.poisson < 0.5,
        "invalid elastic constants"
    );
    let lame = kernel::lame(material.young_mpa, material.poisson);
    let matrix = Matrix::new(n, size, lame, fixed)?;
    let cycle = Cycle::new(&matrix, size, lame, cancel)?;
    Ok(Box::new(Grid { matrix, cycle }))
}

struct Grid {
    matrix: Matrix,
    cycle: Cycle,
}

impl System for Grid {
    fn apply(&self, x: &[V3], y: &mut [V3], constrained: bool) {
        let a = &self.matrix;
        let mut projected;
        let x = if constrained
            && a.fixed
                .iter()
                .any(|&(i, lock)| (0..3).any(|j| lock[j] && x[i][j] != 0.0))
        {
            projected = x.to_vec();
            a.project(&mut projected);
            &projected[..]
        } else {
            x
        };
        a.map(y, |i, row| a.product(i, row, x));
        if constrained {
            a.project(y);
        }
    }

    fn precondition(&self, r: &[V3], z: &mut [V3]) {
        self.cycle.apply(&self.matrix, r, z);
    }

    fn name(&self) -> &'static str {
        "Tet4 grid / geometric multigrid PCG"
    }
}

struct Row {
    center: Block,
    edges: Vec<(isize, Block)>,
    smoother: V3,
}

struct Matrix {
    n: Dims,
    rows: Vec<Row>,
    offsets: [usize; 7],
    pairs: [Block; 7],
    fixed: Vec<(usize, Locks)>,
}

fn spacing(n: Dims, size: V3) -> V3 {
    std::array::from_fn(|a| size[a] / (n[a] - 1) as f64)
}

fn side(i: usize, n: usize) -> usize {
    if i == 0 {
        1
    } else if i + 1 == n {
        2
    } else {
        0
    }
}

impl Matrix {
    fn new(n: Dims, size: V3, lame: (f64, f64), fixed: &[Locks]) -> Result<Self> {
        let cell = math::cell_stiffness(spacing(n, size), lame.0, lame.1)
            .context("invalid grid cell volume")?;
        let [nx, ny, _] = n;
        let plane = nx * ny;
        let offsets = [1, nx, nx + 1, plane, plane + 1, plane + nx, plane + nx + 1];
        // For each axis a node is interior, on the low side, or on the high
        // side. Assemble each of those 27 neighborhoods just once per level.
        let mut rows = Vec::with_capacity(27);
        let mut pairs = [[[0.0; 3]; 3]; 7];
        let omega = math::damping(&cell);
        for id in 0..27 {
            let k = math::stencil(&cell, id);
            if id == 0 {
                pairs.copy_from_slice(&k[8..]);
            }
            let mut edges = Vec::new();
            for (j, &block) in k.iter().enumerate() {
                if j != 7 && block != [[0.0; 3]; 3] {
                    let step = offsets[j.abs_diff(7) - 1] as isize;
                    edges.push((if j > 7 { step } else { -step }, block));
                }
            }
            let center = k[7];
            let smoother = std::array::from_fn(|a| omega / center[a][a]);
            ensure!(
                smoother.iter().all(|x| x.is_finite() && *x > 0.0),
                "invalid grid stiffness"
            );
            rows.push(Row {
                center,
                edges,
                smoother,
            });
        }
        let fixed = fixed
            .iter()
            .copied()
            .enumerate()
            .filter(|(_, l)| l.contains(&true))
            .collect();
        Ok(Self {
            n,
            rows,
            offsets,
            pairs,
            fixed,
        })
    }

    fn project(&self, x: &mut [V3]) {
        for &(i, lock) in &self.fixed {
            for a in 0..3 {
                if lock[a] {
                    x[i][a] = 0.0;
                }
            }
        }
    }

    #[inline]
    fn product(&self, i: usize, row: &Row, x: &[V3]) -> V3 {
        if row.edges.len() == 14 {
            math::interior(x, i, &self.offsets, &self.pairs)
        } else {
            math::boundary(x, i, &row.edges)
        }
    }

    fn map(&self, out: &mut [V3], f: impl Fn(usize, &Row) -> V3 + Sync) {
        let [nx, ny, nz] = self.n;
        lines(out, nx, |j, line| {
            let k = 3 * side(j % ny, ny) + 9 * side(j / ny, nz);
            let start = j * nx;
            line[0] = f(start, &self.rows[k + 1]);
            for (i, value) in line[1..nx - 1].iter_mut().enumerate() {
                *value = f(start + 1 + i, &self.rows[k]);
            }
            line[nx - 1] = f(start + nx - 1, &self.rows[k + 2]);
        });
    }
}

fn lines(out: &mut [V3], nx: usize, f: impl Fn(usize, &mut [V3]) + Sync) {
    if out.len() < 8192 {
        for (j, line) in out.chunks_mut(nx).enumerate() {
            f(j, line);
        }
    } else {
        out.par_chunks_mut(nx)
            .with_min_len((2048 / nx).max(1))
            .enumerate()
            .for_each(|(j, line)| f(j, line));
    }
}
