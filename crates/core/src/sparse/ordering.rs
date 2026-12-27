//! Geometric nested dissection. A cut is only a way to propose two sets of
//! nodes. The actual matrix graph determines the separator, even across a
//! long edge, a hole or a disconnected region.
use super::{check_cancel, Cancel, Mesh, Result, Rows, ROWS};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

pub(super) struct Partition {
    pub first: usize,
    pub len: usize,
    pub children: Option<Box<[Partition; 2]>>,
}

impl Partition {
    pub fn new(mesh: &Mesh, rows: &[Rows], order: &mut [u32], cancel: &Cancel) -> Result<Self> {
        // Siblings mark disjoint, noncontiguous node IDs and have no edges
        // between them. Atomics let them share one scratch array safely.
        let left: Vec<_> = (0..order.len()).map(|_| AtomicBool::new(false)).collect();
        Self::split(mesh, rows, order, 0, &left, cancel)
    }

    fn split(
        mesh: &Mesh,
        rows: &[Rows],
        order: &mut [u32],
        first: usize,
        left: &[AtomicBool],
        cancel: &Cancel,
    ) -> Result<Self> {
        check_cancel(cancel)?;
        let len = order.len();
        let mut min = [f64::INFINITY; 3];
        let mut max = [f64::NEG_INFINITY; 3];
        for &node in order.iter() {
            let p = mesh.nodes[node as usize];
            for a in 0..3 {
                min[a] = min[a].min(p[a]);
                max[a] = max[a].max(p[a]);
            }
        }
        let axis = (1..3).fold(0, |a, b| {
            if max[b] - min[b] > max[a] - min[a] {
                b
            } else {
                a
            }
        });
        let compare = |&a: &u32, &b: &u32| {
            mesh.nodes[a as usize][axis]
                .total_cmp(&mesh.nodes[b as usize][axis])
                .then(a.cmp(&b))
        };
        let mut part = Self {
            first,
            len,
            children: None,
        };
        if len <= 2048 {
            order.sort_unstable_by(compare);
            return Ok(part);
        }

        let mid = len / 2;
        order.select_nth_unstable_by(mid, compare);
        let (lo, hi) = order.split_at_mut(mid);
        for &i in lo.iter() {
            left[i as usize].store(true, Relaxed);
        }
        // Eliminate the separator last. This leaves two independent
        // triangular solves whose mutable slices are disjoint.
        let mut end = hi.len();
        let mut j = 0;
        while j < end {
            let i = hi[j] as usize;
            let (columns, _) = rows[i / ROWS].row(i % ROWS);
            if columns.iter().any(|&col| left[col as usize].load(Relaxed)) {
                end -= 1;
                hi.swap(j, end);
            } else {
                j += 1;
            }
        }
        for &i in lo.iter() {
            left[i as usize].store(false, Relaxed);
        }
        hi[end..].sort_unstable_by(compare);
        if end > 0 {
            let (a, b) = rayon::join(
                || Self::split(mesh, rows, lo, first, left, cancel),
                || Self::split(mesh, rows, &mut hi[..end], first + mid, left, cancel),
            );
            part.children = Some(Box::new([a?, b?]));
        }
        Ok(part)
    }
}
