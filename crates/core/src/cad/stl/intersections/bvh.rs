//! Median-split bounding volume hierarchy for the input triangle pairs.
use super::{Triangle, V3};

#[derive(Clone, Copy)]
struct Bounds {
    min: V3,
    max: V3,
}

impl Bounds {
    fn triangle([a, b, c]: Triangle) -> Self {
        Self {
            min: std::array::from_fn(|i| a[i].min(b[i]).min(c[i])),
            max: std::array::from_fn(|i| a[i].max(b[i]).max(c[i])),
        }
    }

    fn union(self, other: Self) -> Self {
        Self {
            min: std::array::from_fn(|i| self.min[i].min(other.min[i])),
            max: std::array::from_fn(|i| self.max[i].max(other.max[i])),
        }
    }

    fn overlaps(&self, other: &Self) -> bool {
        (0..3).all(|i| self.min[i] <= other.max[i] && other.min[i] <= self.max[i])
    }
}

struct Node<'a> {
    bounds: Bounds,
    contents: Contents<'a>,
}

enum Contents<'a> {
    Leaf(&'a [usize]),
    Branch(Box<[Node<'a>; 2]>),
}

impl<'a> Node<'a> {
    fn build(ids: &'a mut [usize], boxes: &[Bounds]) -> Self {
        let bounds = ids.iter().map(|&i| boxes[i]).reduce(Bounds::union).unwrap();
        let contents = if ids.len() <= 8 {
            Contents::Leaf(ids)
        } else {
            let span = |k: usize| bounds.max[k] - bounds.min[k];
            let axis = (0..3).max_by(|&a, &b| span(a).total_cmp(&span(b))).unwrap();
            let center = |i: usize| boxes[i].min[axis] + boxes[i].max[axis];
            let mid = ids.len() / 2;
            ids.select_nth_unstable_by(mid, |&i, &j| center(i).total_cmp(&center(j)));
            let (left, right) = ids.split_at_mut(mid);
            Contents::Branch(Box::new([
                Self::build(left, boxes),
                Self::build(right, boxes),
            ]))
        };
        Self { bounds, contents }
    }

    fn find(&self, query: &Bounds, test: &impl Fn(usize) -> bool) -> Option<usize> {
        if !self.bounds.overlaps(query) {
            return None;
        }
        match &self.contents {
            Contents::Leaf(ids) => ids.iter().copied().find(|&i| test(i)),
            Contents::Branch(children) => children.iter().find_map(|c| c.find(query, test)),
        }
    }
}

pub(super) fn find_pair(
    triangles: impl Iterator<Item = Triangle>,
    test: impl Fn(usize, usize) -> bool,
) -> Option<(usize, usize)> {
    let boxes: Vec<_> = triangles.map(Bounds::triangle).collect();
    let mut ids: Vec<_> = (0..boxes.len()).collect();
    let root = Node::build(&mut ids, &boxes);
    for (i, b) in boxes.iter().enumerate() {
        if let Some(j) = root.find(b, &|j| i < j && b.overlaps(&boxes[j]) && test(i, j)) {
            return Some((i, j));
        }
    }
    None
}
