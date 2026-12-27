//! A closed edge graph can still cross itself. Check the original facets
//! before patch classification or remeshing can move a small intersection.
use crate::V3;
use anyhow::{bail, ensure, Context, Result};
use robust::{orient2d, orient3d, Coord, Coord3D};

mod bvh;

type Triangle = [V3; 3];
type Axes = [u8; 2];

// After check_shell each oriented edge has exactly one reverse. At a vertex
// the opposite edges must therefore form cycles. More than one cycle means
// separate sheets touch at that vertex, even if no two triangles cross.
pub(super) fn check_vertex_rings(nodes: &[V3], triangles: &[[u32; 3]]) -> Result<()> {
    let mut rings = vec![Vec::new(); nodes.len()];
    for &[a, b, c] in triangles {
        rings[a as usize].push((b, c));
        rings[b as usize].push((c, a));
        rings[c as usize].push((a, b));
    }
    let mut next = vec![0; nodes.len()];
    for (p, ring) in nodes.iter().zip(rings) {
        for &(from, to) in &ring {
            next[from as usize] = to;
        }
        let start = ring[0].0;
        let mut v = start;
        for _ in 1..ring.len() {
            v = next[v as usize];
            ensure!(
                v != start,
                "STL self-intersection at vertex {p:?} in source units. Separate the surfaces touching only at this point"
            );
        }
    }
    Ok(())
}

pub(super) fn check(nodes: &[V3], triangles: &[[u32; 3]]) -> Result<()> {
    let points = |i: usize| triangles[i].map(|v| nodes[v as usize]);
    // A nonzero projected determinant guarantees a one-to-one projection
    // on this plane, even if an ordinary cross product lost precision.
    let mut axes = Vec::with_capacity(triangles.len());
    for i in 0..triangles.len() {
        let tri = points(i);
        let plane = [[0, 1], [1, 2], [2, 0]]
            .into_iter()
            .find(|&plane| {
                let [a, b, c] = tri.map(|p| project(p, plane));
                orient2d(a, b, c) != 0.
            })
            .with_context(|| format!("STL triangle {i} is degenerate"))?;
        axes.push(plane);
    }

    if let Some((i, j)) = bvh::find_pair((0..triangles.len()).map(points), |i, j| {
        intersects(nodes, triangles[i], triangles[j], axes[i], axes[j])
    }) {
        bail!("STL self-intersection at triangles {i} and {j}. Repair crossing, touching or overlapping facets and export one watertight solid");
    }
    Ok(())
}

fn project(p: V3, [x, y]: Axes) -> Coord<f64> {
    Coord {
        x: p[x as usize],
        y: p[y as usize],
    }
}

fn side([a, b, c]: Triangle, p: V3) -> f64 {
    // Avoid adaptive expansion work on axis-aligned coplanar faces.
    if (0..3).any(|k| a[k] == b[k] && a[k] == c[k] && a[k] == p[k]) {
        return 0.;
    }
    let coord = |[x, y, z]: V3| Coord3D { x, y, z };
    orient3d(coord(a), coord(b), coord(c), coord(p))
}

fn same_side(a: f64, b: f64) -> bool {
    (a > 0. && b > 0.) || (a < 0. && b < 0.)
}

fn edges<T: Copy>([a, b, c]: [T; 3]) -> [[T; 2]; 3] {
    [[a, b], [b, c], [c, a]]
}

// Only called for edges with neither endpoint shared. Any contact counts.
fn hits([p, q]: [V3; 2], tri: Triangle, axes: Axes) -> bool {
    let (u, v) = (side(tri, p), side(tri, q));
    if same_side(u, v) {
        return false;
    }
    if u == 0. && v == 0. {
        // In the plane the segment and triangle are disjoint iff a line
        // through one of their edges strictly separates them.
        let [p, q] = [p, q].map(|r| project(r, axes));
        let [a, b, c] = tri.map(|r| project(r, axes));
        let [x, y, z] = [a, b, c].map(|r| orient2d(p, q, r));
        if same_side(x, y) && same_side(x, z) {
            return false;
        }
        let winding = orient2d(a, b, c);
        return !edges([a, b, c]).into_iter().any(|[a, b]| {
            same_side(-winding, orient2d(a, b, p)) && same_side(-winding, orient2d(a, b, q))
        });
    }

    // The line meets the plane within the segment. Its intersection lies
    // in the triangle iff all three edge orientations agree (zeros allowed).
    let signs = edges(tri).map(|[a, b]| side([p, q, a], b));
    signs.iter().all(|&s| s >= 0.) || signs.iter().all(|&s| s <= 0.)
}

fn intersects(nodes: &[V3], mut a: [u32; 3], mut b: [u32; 3], pa: Axes, pb: Axes) -> bool {
    // Put matching source IDs first, even when comparing the scaled points.
    let mut shared = 0;
    for i in 0..3 {
        if let Some(j) = b.iter().position(|&p| p == a[i]) {
            a.swap(i, shared);
            b.swap(j, shared);
            shared += 1;
        }
    }
    let a = a.map(|i| nodes[i as usize]);
    let b = b.map(|i| nodes[i as usize]);
    match shared {
        0 => {
            edges(a).into_iter().any(|e| hits(e, b, pb))
                || edges(b).into_iter().any(|e| hits(e, a, pa))
        }
        // Any intersection extending from the shared vertex must reach
        // the opposite edge of at least one of the two triangles.
        1 => hits([a[1], a[2]], b, pb) || hits([b[1], b[2]], a, pa),
        // A shared edge is legal unless the triangles fold back over
        // each other in the same plane.
        2 => {
            if side(a, b[2]) != 0. {
                return false;
            }
            let [p, q, r] = a.map(|p| project(p, pa));
            same_side(orient2d(p, q, r), orient2d(p, q, project(b[2], pa)))
        }
        _ => true,
    }
}
