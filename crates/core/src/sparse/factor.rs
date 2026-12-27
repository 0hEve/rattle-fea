//! Zero-fill block incomplete Cholesky on the free equations. Any shifts
//! affect the preconditioner alone. The operator always uses the original K.
use super::blocks::{dot, inverse_cholesky, subtract_product, transposed_product};
use super::{
    check_cancel, ordering::Partition, transfer, Block, Cancel, Mesh, Result, Rows, PARALLEL_ROWS,
    ROWS, V3, ZERO,
};
use anyhow::ensure;
use rayon::prelude::*;

#[derive(Clone, Copy, Default)]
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
    pub(super) fn heap_bytes(&self) -> usize {
        use super::bytes;
        fn children(part: &Partition) -> usize {
            part.children.as_ref().map_or(0, |pair| {
                size_of::<[Partition; 2]>() + children(&pair[0]) + children(&pair[1])
            })
        }
        children(&self.tree)
            + bytes(&self.order)
            + bytes(&self.rank)
            + bytes(&self.start)
            + bytes(&self.lower)
            + bytes(&self.inverse)
    }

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

        // Locate each row up front so subtrees can fill disjoint parts of L.
        let mut start = vec![0; n + 1];
        let count = |(i, size): (usize, &mut usize)| {
            let node = order[i] as usize;
            if fixed[node] != [true; 3] {
                let (columns, _) = rows[node / ROWS].row(node % ROWS);
                *size = columns
                    .iter()
                    .filter(|&&j| rank[j as usize] < i as u32 && fixed[j as usize] != [true; 3])
                    .count();
            }
        };
        if n < PARALLEL_ROWS {
            start[1..].iter_mut().enumerate().for_each(count);
        } else {
            start[1..]
                .par_iter_mut()
                .enumerate()
                .with_min_len(2048)
                .for_each(count);
        }
        check_cancel(cancel)?;
        for i in 0..n {
            start[i + 1] += start[i];
        }
        let mut factor = Self {
            tree,
            order,
            rank,
            lower: vec![Entry::default(); start[n]],
            inverse: vec![ZERO; n],
            start,
            name: "Tet4 sparse block IC(0)",
        };
        let build = Assembly {
            rows,
            diagonal,
            fixed,
            cancel,
            order: &factor.order,
            rank: &factor.rank,
            start: &factor.start,
        };
        // Restart the whole factor on a weak pivot. Repairing just that row
        // leaves unstable multipliers in the rest of the triangular solve.
        for shift in [0., 0.02, 0.08, 0.5] {
            if build.try_factor(&factor.tree, &mut factor.lower, &mut factor.inverse, shift)? {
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
        factor.start.fill(0);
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
            factor.inverse[i] = inv;
        }
        Ok(factor)
    }
}

struct Assembly<'a> {
    rows: &'a [Rows],
    diagonal: &'a [Block],
    fixed: &'a [[bool; 3]],
    cancel: &'a Cancel,
    order: &'a [u32],
    rank: &'a [u32],
    start: &'a [usize],
}

impl Assembly<'_> {
    fn try_factor(
        &self,
        part: &Partition,
        lower: &mut [Entry],
        inverse: &mut [Block],
        shift: f64,
    ) -> Result<bool> {
        let Self {
            rows,
            diagonal,
            fixed,
            cancel,
            order,
            rank,
            start,
        } = *self;
        let base = start[part.first];
        let mut begin = part.first;
        // The children have no coupling. Only their separator depends on
        // both. A smaller subtree can use the same elimination order serially.
        if let Some(children) = part.children.as_ref().filter(|_| part.len >= PARALLEL_ROWS) {
            let [left, right] = children.as_ref();
            let (l, r) = lower.split_at_mut(start[right.first] - base);
            let (il, ir) = inverse.split_at_mut(left.len);
            let (a, b) = rayon::join(
                || self.try_factor(left, l, il, shift),
                || self.try_factor(right, r, ir, shift),
            );
            let (a, b) = (a?, b?);
            if !a || !b {
                return Ok(false);
            }
            begin += left.len + right.len;
        }
        for i in begin..part.first + part.len {
            if i % 512 == 0 {
                check_cancel(cancel)?;
            }
            let node = order[i] as usize;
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
            let (previous, remaining) = lower.split_at_mut(start[i] - base);
            let row = &mut remaining[..start[i + 1] - start[i]];
            if !row.is_empty() {
                let mut entries = row.iter_mut();
                for (&neighbor, &block) in cols.iter().zip(blocks) {
                    let j = neighbor as usize;
                    if rank[j] < i as u32 && fixed[j] != [true; 3] {
                        *entries.next().unwrap() = Entry {
                            col: rank[j],
                            block: transfer::project(block, fixed[node], fixed[j]),
                        };
                    }
                }
            }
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
                for other in &previous[start[j] - base..start[j + 1] - base] {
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
                        row[k].block[a][b] = dot(block[a], inverse[j - part.first][b]);
                    }
                }
                subtract_product(&mut pivot, row[k].block, row[k].block);
            }
            let Some(inv) = inverse_cholesky(pivot, diag) else {
                return Ok(false);
            };
            inverse[i - part.first] = inv;
        }
        Ok(true)
    }
}

impl Factor {
    pub fn solve(&self, rhs: &[V3]) -> Vec<V3> {
        let mut work = vec![[0.; 3]; self.order.len()];
        self.sweep(&self.tree, rhs, &mut work, false);
        self.sweep(&self.tree, rhs, &mut work, true);
        work
    }

    /// Interpolate the coarse correction in the same pass that restores node order.
    pub fn scatter(&self, work: &[V3], out: &mut [V3], add: impl Fn(usize, &mut V3) + Sync) {
        let copy = |(i, z): (usize, &mut V3)| {
            *z = work[self.rank[i] as usize];
            add(i, z);
        };
        if out.len() < PARALLEL_ROWS {
            out.iter_mut().enumerate().for_each(copy);
        } else {
            out.par_iter_mut()
                .enumerate()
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
            if part.len < PARALLEL_ROWS {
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
