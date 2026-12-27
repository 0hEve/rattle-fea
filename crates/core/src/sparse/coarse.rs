//! Additive coarse correction for long-wavelength displacement errors.
//! The background grid supplies basis functions only. Its stiffness is
//! Pᵀ K P on the actual tetrahedra, including holes and support masks.
use super::{check_cancel, transfer, Block, Cancel, Mesh, Result, Rows, ROWS, V3, ZERO};
use rayon::prelude::*;

pub(super) struct Coarse {
    grid: Grid,
    factor: Vec<f64>,
}

// Store three fractions instead of eight weights per fine node.
struct Point {
    base: usize,
    local: V3,
}

struct Grid {
    n: usize,
    offsets: [usize; 8],
    points: Vec<Point>,
}

// Coarse column ID and its eight stiffness blocks for a single source cell.
type CellColumn = (usize, [Block; 8]);

/// Number the longest axis slowest to minimize the width of the band.
fn layout(cells: [usize; 3]) -> (usize, [usize; 8]) {
    let mut axes = [0, 1, 2];
    axes.sort_unstable_by_key(|&a| cells[a]);
    let mut stride = [0; 3];
    let mut n = 1;
    for a in axes {
        stride[a] = n;
        n *= cells[a] + 1;
    }
    let offsets = std::array::from_fn(|i| {
        (i & 1) * stride[0] + ((i >> 1) & 1) * stride[1] + (i >> 2) * stride[2]
    });
    (n, offsets)
}

// A cell spans offsets[7] nodes in the numbering. Allow one further
// cell for a graph edge, then include all three components of the last node.
fn width(span: usize) -> usize {
    3 * (2 * span + 1)
}

impl Grid {
    fn new(mesh: &Mesh) -> Option<Self> {
        let mut min = [f64::INFINITY; 3];
        let mut max = [f64::NEG_INFINITY; 3];
        for p in &mesh.nodes {
            for a in 0..3 {
                min[a] = min[a].min(p[a]);
                max[a] = max[a].max(p[a]);
            }
        }
        let length: V3 = std::array::from_fn(|a| max[a] - min[a]);
        if length.iter().any(|&v| v <= 0. || !v.is_finite()) {
            return None;
        }

        // Refine the longest spacing. Bound the direct factor to one fine
        // vector of storage and cap its size even on extremely thin parts.
        let budget = (mesh.nodes.len() / 64).min(1536);
        let mut cells = [1; 3];
        let (n, offsets) = loop {
            let spacing = |a: usize| length[a] / cells[a] as f64;
            let axis = (1..3).fold(0, |a, b| if spacing(b) > spacing(a) { b } else { a });
            cells[axis] += 1;
            let (n, offsets) = layout(cells);
            if n > budget || n * width(offsets[7]) > mesh.nodes.len() {
                cells[axis] -= 1;
                break layout(cells);
            }
        };
        let points = mesh
            .nodes
            .par_iter()
            .map(|p| {
                let mut base = 0;
                let mut local = [0.; 3];
                for a in 0..3 {
                    let t = (p[a] - min[a]) / length[a] * cells[a] as f64;
                    let cell = (t as usize).min(cells[a] - 1);
                    base += cell * offsets[1 << a];
                    local[a] = t - cell as f64;
                }
                Point { base, local }
            })
            .collect();
        Some(Self { n, offsets, points })
    }

    /// Each fine row contributes to just the eight coarse rows of its cell.
    /// Accumulate K P for one fine node at a time, keeping only columns
    /// that can contribute to the upper triangle of Pᵀ K P.
    fn cell(
        &self,
        nodes: &[u32],
        rows: &[Rows],
        diagonal: &[Block],
        fixed: &[[bool; 3]],
        cancel: &Cancel,
    ) -> Result<Option<Vec<CellColumn>>> {
        let mut columns = Vec::new();
        if nodes.is_empty() {
            return Ok(Some(columns));
        }
        let mut slot = vec![usize::MAX; self.n];
        let mut product = vec![ZERO; self.n];
        let mut seen = vec![false; self.n];
        let mut touched = Vec::new();
        for (index, &node) in nodes.iter().enumerate() {
            if index % 128 == 0 {
                check_cancel(cancel)?;
            }
            let i = node as usize;
            if fixed[i] == [true; 3] {
                continue;
            }
            let p = &self.points[i];
            let (cols, blocks) = rows[i / ROWS].row(i % ROWS);
            let edges = cols.iter().copied().zip(blocks.iter().copied());
            for (j, block) in edges.chain([(node, diagonal[i])]) {
                let j = j as usize;
                let q = &self.points[j];
                if p.base.abs_diff(q.base) > self.offsets[7] {
                    // A long edge would exceed our storage bound. Never drop it.
                    return Ok(None);
                }
                let block = transfer::project(block, fixed[i], fixed[j]);
                for (&offset, w) in self.offsets.iter().zip(transfer::weights(q.local)) {
                    let col = q.base + offset;
                    if col < p.base {
                        continue;
                    }
                    if !seen[col] {
                        touched.push(col);
                        seen[col] = true;
                    }
                    transfer::add_block(&mut product[col], w, block);
                }
            }
            let weights = transfer::weights(p.local);
            for col in touched.drain(..) {
                if slot[col] == usize::MAX {
                    slot[col] = columns.len();
                    columns.push((col, [ZERO; 8]));
                }
                let values = &mut columns[slot[col]].1;
                for k in 0..8 {
                    if p.base + self.offsets[k] <= col {
                        transfer::add_block(&mut values[k], weights[k], product[col]);
                    }
                }
                product[col] = ZERO;
                seen[col] = false;
            }
        }
        Ok(Some(columns))
    }
}

impl Coarse {
    pub(super) fn heap_bytes(&self) -> usize {
        super::bytes(&self.grid.points) + super::bytes(&self.factor)
    }

    pub fn new(
        mesh: &Mesh,
        rows: &[Rows],
        diagonal: &[Block],
        fixed: &[[bool; 3]],
        cancel: &Cancel,
    ) -> Result<Option<Self>> {
        let Some(grid) = Grid::new(mesh) else {
            return Ok(None);
        };
        check_cancel(cancel)?;
        let mut cells = vec![Vec::new(); grid.n];
        for (i, p) in grid.points.iter().enumerate() {
            cells[p.base].push(i as u32);
        }
        let tiles = cells
            .par_iter()
            .map(|nodes| grid.cell(nodes, rows, diagonal, fixed, cancel))
            .collect::<Result<Vec<_>>>()?;
        let width = width(grid.offsets[7]);
        let mut factor = vec![0.; 3 * grid.n * width];
        // Reduce in cell order, independent of how Rayon scheduled the work.
        for (base, tile) in tiles.into_iter().enumerate() {
            let Some(columns) = tile else {
                return Ok(None);
            };
            for (col, blocks) in columns {
                for (&offset, block) in grid.offsets.iter().zip(blocks) {
                    let row = base + offset;
                    if col < row {
                        continue;
                    }
                    for (a, values) in block.iter().enumerate() {
                        let i = 3 * row + a;
                        for (b, value) in values.iter().enumerate() {
                            let j = 3 * col + b;
                            if j >= i {
                                factor[i * width + (j - i)] += value;
                            }
                        }
                    }
                }
            }
        }

        // Empty or nearly empty basis functions can occur outside a curved
        // surface. Regularize only the coarse inverse, never the fine K.
        let scale = factor.iter().step_by(width).copied().fold(0., f64::max);
        let shift = 1e-10 * scale;
        if !shift.is_finite() || shift <= 0. {
            return Ok(None);
        }
        for i in 0..3 * grid.n {
            if i % 16 == 0 {
                check_cancel(cancel)?;
            }
            let (row, rest) = factor[i * width..].split_at_mut(width);
            if !transfer::eliminate(row, rest, shift) {
                return Ok(None);
            }
        }
        Ok(Some(Self { grid, factor }))
    }

    pub fn solve(&self, r: &[V3], fixed: &[[bool; 3]]) -> Vec<V3> {
        // Fixed chunks and ordered reduction make Pᵀ r reproducible.
        const CHUNK: usize = 16384;
        let parts: Vec<_> = self
            .grid
            .points
            .par_chunks(CHUNK)
            .enumerate()
            .map(|(chunk, points)| {
                let mut part = vec![[0.; 3]; self.grid.n];
                for (local, p) in points.iter().enumerate() {
                    let i = chunk * CHUNK + local;
                    let value = std::array::from_fn(|a| if fixed[i][a] { 0. } else { r[i][a] });
                    for (&d, w) in self.grid.offsets.iter().zip(transfer::weights(p.local)) {
                        transfer::add_scaled(&mut part[p.base + d], w, value);
                    }
                }
                part
            })
            .collect();
        let mut x = vec![[0.; 3]; self.grid.n];
        for part in parts {
            for (out, value) in x.iter_mut().zip(part) {
                transfer::add_scaled(out, 1., value);
            }
        }
        transfer::solve(
            &self.factor,
            width(self.grid.offsets[7]),
            x.as_flattened_mut(),
        );
        // Dampen the overlap with the fine solve. This fixed positive weight
        // keeps the preconditioner linear and symmetric throughout PCG.
        for value in x.as_flattened_mut() {
            *value *= 0.5;
        }
        x
    }

    pub fn add(&self, i: usize, correction: &[V3], out: &mut V3) {
        let p = &self.grid.points[i];
        for (&d, w) in self.grid.offsets.iter().zip(transfer::weights(p.local)) {
            transfer::add_scaled(out, w, correction[p.base + d]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{build_mesh, kernel, sparse::Incidence, Geometry, MeshSettings};

    #[test]
    fn projected_affine_field_is_recovered_by_the_coarse_solve() {
        // An affine displacement is in the trilinear space. After imposing
        // the supports, P (Pᵀ K P)⁻¹ Pᵀ K should still recover it, up to the
        // small diagonal shift and the explicit half weight.
        let mesh = build_mesh(
            &Geometry::Block {
                size_mm: [10., 9., 8.],
            },
            &MeshSettings {
                divisions: Some([10, 9, 8]),
                ..Default::default()
            },
        )
        .unwrap();
        let cancel = Cancel::new(false);
        let incidence = Incidence::new(&mesh, &cancel).unwrap();
        let mut diagonal = vec![ZERO; mesh.nodes.len()];
        let (lambda, mu) = kernel::lame(70_000., 0.3);
        let rows =
            Rows::assemble(&mesh, &incidence, 0, &mut diagonal, lambda, mu, &cancel).unwrap();
        let fixed: Vec<_> = mesh
            .nodes
            .iter()
            .map(|&[x, y, z]| [x == 0., y == 0., z == 0.])
            .collect();
        let u: Vec<_> = mesh
            .nodes
            .iter()
            .zip(&fixed)
            .map(|(&[x, y, z], lock)| {
                let v = [y - z + 1., 0.25 * x + z, x - y];
                std::array::from_fn(|a| if lock[a] { 0. } else { v[a] })
            })
            .collect();
        let mut f = vec![[0.; 3]; u.len()];
        rows.apply(&u, 0, &mut f);
        let coarse = Coarse::new(&mesh, &[rows], &diagonal, &fixed, &cancel)
            .unwrap()
            .unwrap();
        let correction = coarse.solve(&f, &fixed);
        for i in 0..u.len() {
            let mut value = [0.; 3];
            coarse.add(i, &correction, &mut value);
            for (a, v) in value.iter().enumerate() {
                if !fixed[i][a] {
                    assert!((2. * v - u[i][a]).abs() < 1e-6);
                }
            }
        }
    }
}
