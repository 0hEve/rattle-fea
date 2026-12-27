use super::integration::{difference, dot};
use crate::V3;
use anyhow::{ensure, Result};
use std::collections::HashMap;

/// Disjoint sets of nodes joined by tetrahedra. Roots store the negative
/// component size. Both node indices and sizes fit in i32 under MAX_NODES.
pub(super) struct Components(Vec<i32>);

impl Components {
    pub fn new(count: usize) -> Self {
        Self(vec![-1; count])
    }

    fn root(&mut self, mut node: usize) -> usize {
        while self.0[node] >= 0 {
            let parent = self.0[node] as usize;
            if self.0[parent] >= 0 {
                self.0[node] = self.0[parent];
            }
            node = parent;
        }
        node
    }

    pub fn connect(&mut self, tet: [u32; 4]) {
        let mut a = self.root(tet[0] as usize);
        for &node in &tet[1..] {
            let mut b = self.root(node as usize);
            if a != b {
                if self.0[a] > self.0[b] {
                    std::mem::swap(&mut a, &mut b);
                }
                self.0[a] += self.0[b];
                self.0[b] = a as i32;
            }
        }
    }

    pub fn check(mut self, nodes: &[V3], fixed: &[[bool; 3]]) -> Result<()> {
        let mut components = HashMap::<usize, RigidModes>::new();
        for (i, &lock) in fixed.iter().enumerate() {
            if lock != [false; 3] {
                let modes = components.entry(self.root(i)).or_default();
                if modes.rank() < 6 {
                    modes.restrain(nodes[i], lock);
                }
            }
        }
        for (i, &parent) in self.0.iter().enumerate() {
            if parent < 0 {
                ensure!(parent != -1, "node {i} belongs to no tetrahedron");
                let rank = components.get(&i).map_or(0, RigidModes::rank);
                ensure!(
                    rank == 6,
                    "underconstrained component containing node {i} (rigid body rank {rank}/6). \
                     Restrain all three translations and three rotations on this solid."
                );
            }
        }
        Ok(())
    }
}

/// For a rigid displacement t + ω × p, a locked axis e contributes the
/// six-column row [e, p × e]. The first lock on each axis pivots its translation.
/// Subtract that row from subsequent locks on the same axis. Only three
/// rotation columns remain, and the world-space origin cancels out.
#[derive(Default)]
struct RigidModes {
    anchors: [Option<V3>; 3],
    rotations: [V3; 3],
    rotation_rank: usize,
}

impl RigidModes {
    fn rank(&self) -> usize {
        self.anchors.iter().flatten().count() + self.rotation_rank
    }

    fn restrain(&mut self, point: V3, lock: [bool; 3]) {
        for (axis, locked) in lock.into_iter().enumerate() {
            if !locked {
                continue;
            }
            let Some(anchor) = self.anchors[axis] else {
                self.anchors[axis] = Some(point);
                continue;
            };
            if self.rotation_rank == 3 {
                continue;
            }
            let [x, y, z] = difference(point, anchor);
            let mut row = match axis {
                0 => [0., z, -y],
                1 => [-z, 0., x],
                _ => [y, -x, 0.],
            };
            // Reorthogonalized Gram-Schmidt. Compare lengths relatively so a
            // change in model scale cannot turn a redundant lock into a pivot.
            let initial = dot(row, row);
            for _ in 0..2 {
                for &basis in &self.rotations[..self.rotation_rank] {
                    let projection = dot(row, basis);
                    for k in 0..3 {
                        row[k] -= projection * basis[k];
                    }
                }
            }
            let residual = dot(row, row);
            const RELATIVE_TOLERANCE: f64 = 1.0e-10;
            if residual > initial * RELATIVE_TOLERANCE * RELATIVE_TOLERANCE {
                let length = residual.sqrt();
                self.rotations[self.rotation_rank] = row.map(|x| x / length);
                self.rotation_rank += 1;
            }
        }
    }
}
