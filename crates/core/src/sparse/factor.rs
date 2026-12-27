//! Zero-fill block incomplete Cholesky on the free equations. Any shifts
//! affect the preconditioner alone. The operator always uses the original K.
use super::blocks::{dot, inverse_cholesky, subtract_product, transposed_product};
use super::{check_cancel, ordering::Partition, Block, Cancel, Mesh, Result, Rows, ROWS, V3};
use anyhow::ensure;
use rayon::prelude::*;

struct Entry {
    col: u32,
    block: Block,
}

pub(super) struct Factor {
    tree: Partition,
    order: Vec<u32>,
    rank: Vec<u32>,
    start: Vec<usize>,
    lower: Vec<Entry>,
    inverse: Vec<Block>,
    pub name: &'static str,
}

impl Factor {
    pub fn new(
        mesh: &Mesh,
        rows: &[Rows],
        diagonal: &[Block],
        fixed: &[[bool; 3]],
        cancel: &Cancel,
    ) -> Result<Self> {
        let n = mesh.nodes.len();
        let mut order: Vec<_> = (0..n as u32).collect();
        let tree = Partition::new(mesh, rows, &mut order, cancel)?;
        let mut rank = vec![0; n];
        for (i, &node) in order.iter().enumerate() {
            rank[node as usize] = i as u32;
        }

        let edges = rows.iter().map(|r| r.columns.len()).sum::<usize>() / 2;
        let mut factor = Self {
            tree,
            order,
            rank,
            start: Vec::with_capacity(n + 1),
            lower: Vec::with_capacity(edges),
            inverse: Vec::with_capacity(n),
            name: "Tet4 sparse block IC(0)",
        };
        // Restart the whole factor on a weak pivot. Repairing just that row
        // leaves unstable multipliers in the rest of the triangular solve.
        for shift in [0., 0.02, 0.08, 0.5] {
            if factor.try_factor(rows, diagonal, fixed, cancel, shift)? {
                if shift != 0. {
                    factor.name = "Tet4 sparse shifted block IC(0)";
                }
                return Ok(factor);
            }
        }
        // Diagonal scaling remains SPD even when the mesh is too poorly
        // conditioned for incomplete Cholesky. Retain the same permutation.
        factor.name = "Tet4 sparse Jacobi";
        factor.lower = Vec::new();
        factor.start.clear();
        factor.start.resize(n + 1, 0);
        factor.inverse.clear();
        for (i, &node) in factor.order.iter().enumerate() {
            if i % 512 == 0 {
                check_cancel(cancel)?;
            }
            let d = diagonal[node as usize];
            let mut inv = [[0.; 3]; 3];
            for a in 0..3 {
                ensure!(d[a][a] > 0., "nonpositive stiffness at node {node}");
                inv[a][a] = 1. / d[a][a].sqrt();
            }
            factor.inverse.push(inv);
        }
        Ok(factor)
    }

    fn try_factor(
        &mut self,
        rows: &[Rows],
        diagonal: &[Block],
        fixed: &[[bool; 3]],
        cancel: &Cancel,
        shift: f64,
    ) -> Result<bool> {
        let Self {
            order,
            rank,
            lower,
            start,
            inverse,
            ..
        } = self;
        lower.clear();
        start.clear();
        inverse.clear();
        start.push(0);
        for (i, &node) in order.iter().enumerate() {
            if i % 512 == 0 {
                check_cancel(cancel)?;
            }
            let node = node as usize;
            let (cols, blocks) = rows[node / ROWS].row(node % ROWS);
            let mut diag = diagonal[node];
            // Unit pivots for prescribed components. Their rows and columns
            // are uncoupled so locked residuals cannot affect the free solve.
            for a in 0..3 {
                if fixed[node][a] {
                    for b in 0..3 {
                        diag[a][b] = 0.;
                        diag[b][a] = 0.;
                    }
                    diag[a][a] = 1.;
                }
                ensure!(diag[a][a] > 0., "nonpositive stiffness at node {node}");
            }
            for (&neighbor, &block) in cols.iter().zip(blocks) {
                let j = neighbor as usize;
                if rank[j] < i as u32 && fixed[j] != [true; 3] && fixed[node] != [true; 3] {
                    let mut block = block;
                    for a in 0..3 {
                        for b in 0..3 {
                            if fixed[node][a] || fixed[j][b] {
                                block[a][b] = 0.;
                            }
                        }
                    }
                    lower.push(Entry {
                        col: rank[j],
                        block,
                    });
                }
            }
            let (previous, row) = lower.split_at_mut(start[i]);
            row.sort_unstable_by_key(|e| e.col);
            let mut pivot = diag;
            for (a, row) in pivot.iter_mut().enumerate() {
                row[a] *= 1. + shift;
            }
            for k in 0..row.len() {
                let j = row[k].col as usize;
                let mut block = row[k].block;
                // K_ij - sum_{s < j} L_is L_js^T, intersecting two sorted
                // rows without a dense workspace or any fill entries.
                let mut p = 0;
                for other in &previous[start[j]..start[j + 1]] {
                    while p < k && row[p].col < other.col {
                        p += 1;
                    }
                    if p == k {
                        break;
                    }
                    if row[p].col == other.col {
                        subtract_product(&mut block, row[p].block, other.block);
                        p += 1;
                    }
                }
                for a in 0..3 {
                    for b in 0..3 {
                        row[k].block[a][b] = dot(block[a], inverse[j][b]);
                    }
                }
                subtract_product(&mut pivot, row[k].block, row[k].block);
            }
            let Some(inv) = inverse_cholesky(pivot, diag) else {
                return Ok(false);
            };
            inverse.push(inv);
            start.push(lower.len());
        }
        Ok(true)
    }

    pub fn solve(&self, rhs: &[V3], out: &mut [V3]) {
        let mut work = vec![[0.; 3]; self.order.len()];
        self.sweep(&self.tree, rhs, &mut work, false);
        self.sweep(&self.tree, rhs, &mut work, true);
        let copy = |(z, &rank): (&mut V3, &u32)| *z = work[rank as usize];
        if out.len() < 8192 {
            out.iter_mut().zip(&self.rank).for_each(copy);
        } else {
            out.par_iter_mut()
                .zip(&self.rank)
                .with_min_len(2048)
                .for_each(copy);
        }
    }

    fn sweep(&self, part: &Partition, rhs: &[V3], x: &mut [V3], backward: bool) {
        let split = part.children.as_ref().map_or(0, |c| c[0].len + c[1].len);
        let separator = split..part.len;
        if backward {
            // Scatter the transpose in reverse order. No second copy of L.
            for local in separator.clone().rev() {
                let i = part.first + local;
                let value = transposed_product(self.inverse[i], x[local]);
                x[local] = value;
                for e in &self.lower[self.start[i]..self.start[i + 1]] {
                    let y = &mut x[e.col as usize - part.first];
                    let update = transposed_product(e.block, value);
                    for a in 0..3 {
                        y[a] -= update[a];
                    }
                }
            }
        }
        if let Some(children) = &part.children {
            let (l, r) = x[..split].split_at_mut(children[0].len);
            if part.len < 8192 {
                self.sweep(&children[0], rhs, l, backward);
                self.sweep(&children[1], rhs, r, backward);
            } else {
                rayon::join(
                    || self.sweep(&children[0], rhs, l, backward),
                    || self.sweep(&children[1], rhs, r, backward),
                );
            }
        }
        if !backward {
            for local in separator {
                let i = part.first + local;
                let mut value = rhs[self.order[i] as usize];
                for e in &self.lower[self.start[i]..self.start[i + 1]] {
                    let neighbor = x[e.col as usize - part.first];
                    for (a, v) in value.iter_mut().enumerate() {
                        *v -= dot(e.block[a], neighbor);
                    }
                }
                x[local] = self.inverse[i].map(|row| dot(row, value));
            }
        }
    }
}
