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
        let restrained = fixed
            .iter()
            .copied()
            .enumerate()
            .filter(|&(_, lock)| lock != [false; 3]);
        for (i, lock) in restrained.clone() {
            let modes = components.entry(self.root(i)).or_default();
            for (anchor, locked) in modes.anchors.iter_mut().zip(lock) {
                if locked {
                    anchor.get_or_insert(nodes[i]);
                }
            }
        }

        // Measure the whole solid relative to one of its nodes. Neither a
        // world-space offset nor the size of another solid sets its tolerance.
        for (i, &point) in nodes.iter().enumerate() {
            ensure!(self.0[i] != -1, "node {i} belongs to no tetrahedron");
            let root = self.root(i);
            if let Some(modes) = components.get_mut(&root) {
                for d in difference(point, nodes[root]) {
                    modes.scale = modes.scale.max(d.abs());
                }
            }
        }

        // Pivot on the longest remaining lever first. Normalizing a short,
        // noisy lever too early can amplify its error in later projections.
        // Rescan the masks rather than storing a row per restrained axis.
        for pivot in 0..3 {
            for (i, lock) in restrained.clone() {
                let modes = components.get_mut(&self.root(i)).unwrap();
                if modes.rotation_rank == pivot {
                    modes.consider(nodes[i], lock);
                }
            }
            for modes in components.values_mut() {
                modes.finish_pivot(pivot);
            }
        }
        for (i, &parent) in self.0.iter().enumerate() {
            if parent < 0 {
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
    scale: f64,
    rotations: [V3; 3],
    rotation_rank: usize,
}

impl RigidModes {
    fn rank(&self) -> usize {
        self.anchors.iter().flatten().count() + self.rotation_rank
    }

    // The next basis slot holds the largest residual seen in this pass.
    // Its length is relative to the component size, even for a tiny input row.
    fn finish_pivot(&mut self, pivot: usize) {
        const RELATIVE_TOLERANCE: f64 = 1.0e-10;
        let row = &mut self.rotations[pivot];
        let length = dot(*row, *row).sqrt();
        if length > RELATIVE_TOLERANCE {
            *row = row.map(|x| x / length);
            self.rotation_rank += 1;
        }
    }

    fn consider(&mut self, point: V3, lock: [bool; 3]) {
        for (axis, locked) in lock.into_iter().enumerate() {
            if !locked {
                continue;
            }
            let anchor = self.anchors[axis].unwrap();
            let [x, y, z] = difference(point, anchor).map(|d| d / self.scale);
            let mut row = match axis {
                0 => [0., z, -y],
                1 => [-z, 0., x],
                _ => [y, -x, 0.],
            };
            // Reorthogonalized Gram-Schmidt on dimensionless rotation rows.
            for _ in 0..2 {
                for &basis in &self.rotations[..self.rotation_rank] {
                    let projection = dot(row, basis);
                    for k in 0..3 {
                        row[k] -= projection * basis[k];
                    }
                }
            }
            let best = &mut self.rotations[self.rotation_rank];
            if dot(row, row) > dot(*best, *best) {
                *best = row;
            }
        }
    }
}
