//! Assembled linear tetrahedra on an arbitrary node graph. Each row owns
//! its 3x3 blocks, so a matrix product needs neither atomics nor a reduction.
use crate::{kernel, pcg::Refinement, Cancel, Material, Mesh, System, V3};
use anyhow::{ensure, Result};
use rayon::prelude::*;
use std::sync::{atomic::Ordering, Arc};

#[path = "sparse/blocks.rt"]
pub(crate) mod blocks;
mod coarse;
mod factor;
mod ordering;
#[path = "sparse/transfer.rt"]
pub(crate) mod transfer;

type Block = [V3; 3];
const ZERO: Block = [[0.; 3]; 3];
const ROWS: usize = 1024;
const PARALLEL_ROWS: usize = 8192;

fn check_cancel(cancel: &Cancel) -> Result<()> {
    ensure!(!cancel.load(Ordering::Relaxed), "assembly cancelled");
    Ok(())
}

pub fn build<'a>(
    mesh: &'a Mesh,
    material: &Material,
    fixed: &'a [[bool; 3]],
    cancel: &Cancel,
) -> Result<Box<dyn System + 'a>> {
    Ok(assemble(mesh, material, fixed, cancel)?.bind(fixed))
}

pub(crate) fn assemble(
    mesh: &Mesh,
    material: &Material,
    fixed: &[[bool; 3]],
    cancel: &Cancel,
) -> Result<Arc<Matrix>> {
    check_cancel(cancel)?;
    let n = mesh.nodes.len();
    ensure!(n > 0 && !mesh.tets.is_empty(), "empty tetrahedral mesh");
    ensure!(fixed.len() == n, "expected one constraint mask per node");
    ensure!(
        u32::try_from(n).is_ok() && u32::try_from(mesh.tets.len()).is_ok(),
        "tetrahedral mesh exceeds 32-bit index range"
    );
    let (e, nu) = (material.young_mpa, material.poisson);
    ensure!(
        e.is_finite() && e > 0. && nu > -1. && nu < 0.5,
        "invalid elastic material"
    );
    let (lambda, mu) = kernel::lame(e, nu);
    let incidence = Incidence::new(mesh, cancel)?;
    let mut diagonal = vec![ZERO; n];
    let rows = diagonal
        .par_chunks_mut(ROWS)
        .enumerate()
        .map(|(chunk, diag)| {
            Rows::assemble(mesh, &incidence, chunk * ROWS, diag, lambda, mu, cancel)
        })
        .collect::<Result<Vec<_>>>()?;
    drop(incidence);
    let fine = || factor::Factor::new(mesh, &rows, &diagonal, fixed, cancel);
    let (factor, coarse) = if n < PARALLEL_ROWS {
        (fine()?, None)
    } else {
        let (factor, coarse) = rayon::join(fine, || {
            coarse::Coarse::new(mesh, &rows, &diagonal, fixed, cancel)
        });
        (factor?, coarse?)
    };
    let supports = (0..n).filter(|&i| fixed[i] != [false; 3]).collect();
    check_cancel(cancel)?;
    Ok(Arc::new(Matrix {
        rows,
        supports,
        factor,
        coarse,
    }))
}

/// Node → incident tetrahedra. Count, prefix sum, fill. This is the only
/// auxiliary element-sized array, four u32 indices per tetrahedron.
struct Incidence {
    start: Vec<usize>,
    elements: Vec<u32>,
}

impl Incidence {
    fn new(mesh: &Mesh, cancel: &Cancel) -> Result<Self> {
        let n = mesh.nodes.len();
        let mut start = vec![0; n + 1];
        for (t, tet) in mesh.tets.iter().enumerate() {
            if t % 8192 == 0 {
                check_cancel(cancel)?;
            }
            for &node in tet {
                let i = node as usize;
                ensure!(i < n, "tetrahedron {t} refers to missing node {i}");
                start[i + 1] += 1;
            }
        }
        for i in 0..n {
            ensure!(start[i + 1] > 0, "node {i} belongs to no tetrahedron");
            start[i + 1] += start[i];
        }
        let mut elements = vec![0; start[n]];
        for (t, tet) in mesh.tets.iter().enumerate() {
            if t % 8192 == 0 {
                check_cancel(cancel)?;
            }
            for &node in tet {
                let next = &mut start[node as usize];
                elements[*next] = t as u32;
                *next += 1;
            }
        }
        // The cursors now point one past their rows.
        start.rotate_right(1);
        start[0] = 0;
        Ok(Self { start, elements })
    }

    fn row(&self, i: usize) -> &[u32] {
        &self.elements[self.start[i]..self.start[i + 1]]
    }
}

/// A consecutive range of compressed sparse rows. Store only off-diagonals.
/// The assembly diagonal is discarded after preconditioner setup.
struct Rows {
    start: Vec<usize>,
    columns: Vec<u32>,
    blocks: Vec<Block>,
}

impl Rows {
    fn assemble(
        mesh: &Mesh,
        incidence: &Incidence,
        first: usize,
        diagonal: &mut [Block],
        lambda: f64,
        mu: f64,
        cancel: &Cancel,
    ) -> Result<Self> {
        let mut start = Vec::with_capacity(diagonal.len() + 1);
        let mut columns = Vec::new();
        let mut neighbors = Vec::new();
        start.push(0);
        for i in first..first + diagonal.len() {
            if i % 128 == 0 {
                check_cancel(cancel)?;
            }
            neighbors.clear();
            for &t in incidence.row(i) {
                neighbors.extend(mesh.tets[t as usize]);
            }
            neighbors.sort_unstable();
            neighbors.dedup();
            columns.extend(neighbors.iter().copied().filter(|&j| j as usize != i));
            start.push(columns.len());
        }

        let mut blocks = vec![ZERO; columns.len()];
        for (row, diag) in diagonal.iter_mut().enumerate() {
            let i = first + row;
            let range = start[row]..start[row + 1];
            let cols = &columns[range.clone()];
            let values = &mut blocks[range];
            if row % 128 == 0 {
                check_cancel(cancel)?;
            }
            for &t in incidence.row(i) {
                let tet = mesh.tets[t as usize];
                let (volume, g) = kernel::gradients(mesh.vertices(tet));
                ensure!(
                    volume.is_finite() && volume > 0.,
                    "tetrahedron {t} has invalid signed volume {volume}"
                );
                let gi = g[tet.iter().position(|&j| j as usize == i).unwrap()];
                for (&j, gj) in tet.iter().zip(g) {
                    let k = kernel::block(gi, gj, volume, lambda, mu);
                    let dest = if j as usize == i {
                        &mut *diag
                    } else {
                        &mut values[cols.binary_search(&j).unwrap()]
                    };
                    for a in 0..3 {
                        for b in 0..3 {
                            dest[a][b] += k[a][b];
                        }
                    }
                }
            }
            ensure!(
                values
                    .iter()
                    .chain([&*diag])
                    .flatten()
                    .flatten()
                    .all(|v| v.is_finite()),
                "non-finite stiffness at node {i}"
            );
        }
        Ok(Self {
            start,
            columns,
            blocks,
        })
    }

    fn row(&self, i: usize) -> (&[u32], &[Block]) {
        let range = self.start[i]..self.start[i + 1];
        (&self.columns[range.clone()], &self.blocks[range])
    }

    fn apply(&self, x: &[V3], first: usize, y: &mut [V3]) {
        // Shape gradients sum to zero. K_ii = -sum_{j != i} K_ij.
        // Taking differences first also eliminates rigid translations exactly.
        for (row, out) in y.iter_mut().enumerate() {
            let xi = x[first + row];
            let (cols, blocks) = self.row(row);
            let mut f = [0.; 3];
            for (&j, k) in cols.iter().zip(blocks) {
                let xj = x[j as usize];
                let d = [xj[0] - xi[0], xj[1] - xi[1], xj[2] - xi[2]];
                for a in 0..3 {
                    f[a] += blocks::dot(k[a], d);
                }
            }
            *out = f;
        }
    }
}

// The matrix and both factors own all their storage. Only the short-lived
// System view borrows the prescribed components from this solve's boundary.
pub(crate) struct Matrix {
    rows: Vec<Rows>,
    supports: Vec<usize>,
    factor: factor::Factor,
    coarse: Option<coarse::Coarse>,
}

fn bytes<T>(v: &Vec<T>) -> usize {
    v.capacity() * size_of::<T>()
}

impl Matrix {
    pub(crate) fn bind(self: Arc<Self>, fixed: &[[bool; 3]]) -> Box<dyn System + '_> {
        Box::new(Sparse {
            matrix: self,
            fixed,
        })
    }

    pub(crate) fn storage_bytes(&self) -> usize {
        size_of::<Self>()
            + bytes(&self.rows)
            + self
                .rows
                .iter()
                .map(|r| bytes(&r.start) + bytes(&r.columns) + bytes(&r.blocks))
                .sum::<usize>()
            + bytes(&self.supports)
            + self.factor.heap_bytes()
            + self.coarse.as_ref().map_or(0, coarse::Coarse::heap_bytes)
    }
}

struct Sparse<'a> {
    matrix: Arc<Matrix>,
    fixed: &'a [[bool; 3]],
}

impl Sparse<'_> {
    fn project(&self, x: &mut [V3]) {
        for &i in &self.matrix.supports {
            for a in 0..3 {
                if self.fixed[i][a] {
                    x[i][a] = 0.;
                }
            }
        }
    }
}

impl System for Sparse<'_> {
    fn apply(&self, x: &[V3], y: &mut [V3], constrained: bool) {
        // PCG already supplies admissible vectors. Only copy an input if a
        // caller actually provides nonzero values on constrained components.
        let mut projected;
        let x = if constrained
            && self
                .matrix
                .supports
                .iter()
                .any(|&i| (0..3).any(|a| self.fixed[i][a] && x[i][a] != 0.))
        {
            projected = x.to_vec();
            self.project(&mut projected);
            &projected
        } else {
            x
        };
        if self.matrix.rows.len() < 5 {
            for (i, out) in y.chunks_mut(ROWS).enumerate() {
                self.matrix.rows[i].apply(x, i * ROWS, out);
            }
        } else {
            y.par_chunks_mut(ROWS).enumerate().for_each(|(i, out)| {
                self.matrix.rows[i].apply(x, i * ROWS, out);
            });
        }
        if constrained {
            self.project(y);
        }
    }

    fn precondition(&self, r: &[V3], z: &mut [V3]) {
        if let Some(coarse) = &self.matrix.coarse {
            // Both terms act on the same residual. The second is positive
            // semidefinite because restriction is the transpose of interpolation.
            let (fine, correction) = rayon::join(
                || self.matrix.factor.solve(r),
                || coarse.solve(r, self.fixed),
            );
            self.matrix
                .factor
                .scatter(&fine, z, |i, value| coarse.add(i, &correction, value));
        } else {
            let fine = self.matrix.factor.solve(r);
            self.matrix.factor.scatter(&fine, z, |_, _| {});
        }
        self.project(z);
    }

    fn refine(&self, x: &mut [V3], r: &mut [V3], cancel: &Cancel) -> Refinement {
        // Each coordinate uses the residual left by its predecessors.
        for i in 0..x.len() {
            if i % ROWS == 0 && cancel.load(Ordering::Relaxed) {
                return Refinement::Cancelled;
            }
            let (cols, blocks) = self.matrix.rows[i / ROWS].row(i % ROWS);
            blocks::refine_row(i, cols, blocks, self.fixed, x, r);
        }
        Refinement::Candidate
    }

    fn name(&self) -> &'static str {
        if self.matrix.coarse.is_some() {
            "Tet4 sparse two-level PCG"
        } else {
            self.matrix.factor.name
        }
    }
}
