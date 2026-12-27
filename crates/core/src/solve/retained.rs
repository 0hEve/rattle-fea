//! Repeated solves of immutable validated inputs. No solver workspace, loads
//! or results are carried from one solve to the next.
use super::{check_cancel, solve_validated};
use crate::{boundary::PreparedBoundary, sparse, Cancel, Progress, Solution};
use anyhow::Result;
use std::{
    sync::{Arc, Weak},
    time::Instant,
};

/// A single sparse operator and its preconditioners. The key must not keep
/// the previous revision alive. A missing key is a miss, never a guess.
pub struct PreparedOperator {
    source: Weak<PreparedBoundary>,
    matrix: Arc<sparse::Matrix>,
}

impl PreparedBoundary {
    /// Exact inputs to sparse assembly. Shared ownership keeps both meshes
    /// alive for the pointer comparison. No fingerprint or tolerance is used.
    pub fn same_operator(&self, other: &Self) -> bool {
        let a = &self.study.material;
        let b = &other.study.material;
        Arc::ptr_eq(&self.mesh, &other.mesh)
            && a.young_mpa.to_bits() == b.young_mpa.to_bits()
            && a.poisson.to_bits() == b.poisson.to_bits()
            && self.fixed == other.fixed
    }

    /// Consume the previous setup. Only a successful solve can return one.
    /// The budget applies to matrix and factor storage, including spare capacity.
    pub fn solve(
        self: &Arc<Self>,
        previous: Option<PreparedOperator>,
        budget: usize,
        cancel: &Cancel,
        progress: &Progress<'_>,
    ) -> Result<(Solution, Option<PreparedOperator>)> {
        let start = Instant::now();
        check_cancel(cancel)?;
        let compatible = previous.filter(|op| {
            op.source
                .upgrade()
                .is_some_and(|old| self.same_operator(&old))
        });
        let mut next = None;
        let matrix = if self.mesh.grid.is_none() {
            let matrix = match compatible {
                Some(op) => op.matrix,
                None => sparse::assemble(&self.mesh, &self.study.material, &self.fixed, cancel)?,
            };
            if matrix.storage_bytes() <= budget {
                next = Some(PreparedOperator {
                    source: Arc::downgrade(self),
                    matrix: matrix.clone(),
                });
            }
            Some(matrix)
        } else {
            None
        };
        let solution = solve_validated(
            &self.mesh,
            &self.study,
            self,
            cancel,
            progress,
            start,
            matrix,
        )?;
        Ok((solution, next))
    }
}

#[cfg(test)]
mod tests;
