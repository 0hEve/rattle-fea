//! Incidence checks on the input STL shell and the generated volume mesh.
use crate::{Facet, Mesh, V3};
use anyhow::{ensure, Result};
use robust::{orient3d, Coord3D};

pub(super) fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub(super) fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub(super) fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(super) fn side([a, b, c]: [V3; 3], p: V3) -> f64 {
    // Avoid adaptive expansion work on axis-aligned coplanar faces.
    if (0..3).any(|k| a[k] == b[k] && a[k] == c[k] && a[k] == p[k]) {
        return 0.;
    }
    let coord = |[x, y, z]: V3| Coord3D { x, y, z };
    orient3d(coord(a), coord(b), coord(c), coord(p))
}

// Join cells only across complete edges (STL) or complete faces (Tet4).
struct Components(Vec<u32>);

impl Components {
    fn new(count: usize) -> Self {
        Self((0..count as u32).collect())
    }

    fn root(&mut self, mut i: u32) -> u32 {
        while self.0[i as usize] != i {
            let parent = self.0[i as usize];
            self.0[i as usize] = self.0[parent as usize];
            i = self.0[i as usize];
        }
        i
    }

    // Return the surviving and absorbed roots. Equal roots close a cycle.
    fn join(&mut self, a: u32, b: u32) -> (usize, usize) {
        let (i, j) = (self.root(a), self.root(b));
        self.0[i.max(j) as usize] = i.min(j);
        (i.min(j) as usize, i.max(j) as usize)
    }

    fn connected(&mut self) -> bool {
        (0..self.0.len() as u32).all(|i| self.root(i) == 0)
    }
}

/// Validate the closed shell and optionally mark planar boundaries in source units.
pub(super) fn check_shell(tris: &[[u32; 3]], split_planes: Option<&[V3]>) -> Result<Vec<[u32; 2]>> {
    ensure!(
        tris.len() >= 4,
        "A watertight STL needs at least four triangles"
    );
    let mut edges = Vec::with_capacity(tris.len() * 3);
    for (i, &[a, b, c]) in tris.iter().enumerate() {
        for (u, v) in [(a, b), (b, c), (c, a)] {
            edges.push(([u.min(v), u.max(v)], i as u32, u < v));
        }
    }
    edges.sort_unstable_by_key(|e| e.0);
    let mut parts = Components::new(tris.len());
    for adjacent in edges.chunk_by(|a, b| a.0 == b.0) {
        ensure!(
            adjacent.len() == 2,
            "STL is not watertight. An edge at triangle {} belongs to {} triangles, expected two",
            adjacent[0].1,
            adjacent.len()
        );
        let [a, b] = [adjacent[0], adjacent[1]];
        ensure!(
            a.2 != b.2,
            "STL has inconsistent winding at triangles {} and {}. Orient the shell consistently",
            a.1,
            b.1
        );
        parts.join(a.1, b.1);
    }
    ensure!(
        parts.connected(),
        "STL contains multiple disconnected shells. Export one watertight body"
    );
    let Some(nodes) = split_planes else {
        return Ok(Vec::new());
    };
    drop(parts);
    // Incidence and winding are now known. Reuse the sorted pairs, so every
    // perimeter edge (including each hole) is emitted at most once.
    let pairs = edges
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&[(edge, i, _), (_, j, _)]| (edge, i, j));
    Ok(plane_edges(tris, nodes, pairs))
}

fn plane_edges(
    tris: &[[u32; 3]],
    nodes: &[V3],
    pairs: impl Iterator<Item = ([u32; 2], u32, u32)> + Clone,
) -> Vec<[u32; 2]> {
    let points = |i: u32| tris[i as usize].map(|v| nodes[v as usize]);
    let mut planes = Components::new(tris.len());
    let mut keep = vec![false; tris.len()];
    for (edge, i, j) in pairs.clone() {
        let opposite = tris[j as usize]
            .into_iter()
            .find(|v| !edge.contains(v))
            .expect("nondegenerate triangle has a vertex opposite the edge");
        if side(points(i), nodes[opposite as usize]) == 0. {
            let (root, other) = planes.join(i, j);
            // A cycle of edge-adjacent triangles surrounds an interior
            // vertex or a hole. Isolated facets and open strips of quads
            // on a tessellated cylinder have no such evidence of a flat.
            keep[root] |= root == other || keep[other];
        }
    }
    // Rounding an inclined plane to STL coordinates can leave small islands
    // of exact coplanarity. If even one bend at the perimeter is too small
    // to distinguish by its single-precision cosine, skip the whole patch.
    // Never grow a patch to include an almost-coplanar neighbour.
    let unit_normal = |i| {
        let [a, b, c] = points(i);
        let n = cross(sub(b, a), sub(c, a));
        let length = n[0].hypot(n[1]).hypot(n[2]);
        n.map(|v| v / length)
    };
    for (_, i, j) in pairs.clone() {
        let a = planes.root(i) as usize;
        let b = planes.root(j) as usize;
        if a != b && (keep[a] || keep[b]) {
            let cosine = dot(unit_normal(i), unit_normal(j)) as f32;
            if !cosine.is_finite() || cosine >= 1. {
                keep[a] = false;
                keep[b] = false;
            }
        }
    }
    pairs
        .filter_map(|(edge, i, j)| {
            let a = planes.root(i) as usize;
            let b = planes.root(j) as usize;
            (a != b && (keep[a] || keep[b])).then_some(edge)
        })
        .collect()
}

// The four outward windings of a positively oriented tetrahedron.
fn sides([a, b, c, d]: [u32; 4]) -> [[u32; 3]; 4] {
    [[b, c, d], [a, d, c], [a, b, d], [a, c, b]]
}

/// Group every triangle by its lowest node, then compare the other two nodes
/// within that small bucket. The global index stores just one u32 per side.
pub(super) fn attach(mesh: &mut Mesh) -> Result<()> {
    let (tets, facets) = (&mesh.tets, &mut mesh.facets);
    let boundary = tets.len() * 4;
    ensure!(
        boundary + facets.len() <= u32::MAX as usize,
        "Too many mesh faces"
    );
    let all = || {
        tets.iter()
            .copied()
            .flat_map(sides)
            .chain(facets.iter().map(|f| f.nodes))
    };
    let lowest = |[a, b, c]: [u32; 3]| a.min(b).min(c) as usize;
    // The total side count above bounds every prefix sum.
    let mut offsets = vec![0u32; mesh.nodes.len() + 1];
    for nodes in all() {
        offsets[lowest(nodes)] += 1;
    }
    for i in 1..offsets.len() {
        offsets[i] += offsets[i - 1];
    }
    let mut indices = vec![0u32; boundary + facets.len()];
    for (id, nodes) in all().enumerate() {
        let start = &mut offsets[lowest(nodes)];
        *start -= 1;
        indices[*start as usize] = id as u32;
    }

    pair_sides(tets, facets, &offsets, &mut indices)?;
    drop(offsets);
    let mut parts = Components::new(tets.len());
    let (pairs, remainder) = indices.as_chunks::<2>();
    debug_assert!(remainder.is_empty());
    for &[a, b] in pairs {
        if b < boundary as u32 {
            parts.join(a / 4, b / 4);
        } else {
            let facet = &mut facets[b as usize - boundary];
            facet.owner = a / 4;
            facet.nodes = sides(tets[facet.owner as usize])[a as usize % 4];
        }
    }
    ensure!(
        parts.connected(),
        "Gmsh produced multiple disconnected bodies. Export one solid"
    );
    Ok(())
}

// Each lowest-node bucket contains whole faces. Validate and pair the sides
// in place, leaving just the connectivity and owner updates for a serial pass.
fn pair_sides(
    tets: &[[u32; 4]],
    facets: &[Facet],
    offsets: &[u32],
    indices: &mut [u32],
) -> Result<()> {
    // Offsets are global even when the slice covers only one part of the mesh.
    let position = |offset: u32| (offset - offsets[0]) as usize;
    if indices.len() > 64 * 1024 && offsets.len() > 2 {
        let mid = offsets.len() / 2;
        let (left, right) = indices.split_at_mut(position(offsets[mid]));
        let (a, b) = rayon::join(
            || pair_sides(tets, facets, &offsets[..=mid], left),
            || pair_sides(tets, facets, &offsets[mid..], right),
        );
        // Preserve the first failure in node order, regardless of scheduling.
        return a.and(b);
    }

    let boundary = (tets.len() * 4) as u32;
    let mut local = Vec::new();
    for span in offsets.windows(2) {
        local.clear();
        let bucket = &mut indices[position(span[0])..position(span[1])];
        for &id in bucket.iter() {
            let [a, b, c] = if id < boundary {
                sides(tets[id as usize / 4])[id as usize % 4]
            } else {
                facets[(id - boundary) as usize].nodes
            };
            // Rotate, preserving the orientation, so the first node is implicit.
            let (u, v) = if a < b && a < c {
                (b, c)
            } else if b < c {
                (c, a)
            } else {
                (a, b)
            };
            // The two full node IDs form a single sortable key.
            let key = (u64::from(u.min(v)) << 32) | u64::from(u.max(v));
            local.push((key, id, u < v));
        }
        local.sort_unstable_by_key(|entry| entry.0);
        for (i, pair) in local.chunk_by(|a, b| a.0 == b.0).enumerate() {
            ensure!(pair.len() == 2, "Incomplete or non-manifold Gmsh boundary. Expected exactly two records per mesh face, got {}", pair.len());
            let (a, b) = (pair[0].1.min(pair[1].1), pair[0].1.max(pair[1].1));
            ensure!(
                a < boundary,
                "Gmsh surface triangle has no incident tetrahedron"
            );
            if b < boundary {
                ensure!(
                    pair[0].2 != pair[1].2,
                    "Overlapping tetrahedra on the same side of an interior face"
                );
            }
            bucket[2 * i] = a;
            bucket[2 * i + 1] = b;
        }
    }
    Ok(())
}

#[test]
fn rejects_bodies_touching_at_an_edge_or_invalid_face_pairs() {
    let a = [0, 1, 2, 3];
    let b = [0, 1, 4, 5];
    let facet = |nodes| Facet {
        nodes,
        owner: u32::MAX,
        face: 0,
    };
    let mut mesh = Mesh {
        nodes: vec![
            [0., 0., 0.],
            [1., 0., 0.],
            [0., 1., 0.],
            [0., 0., 1.],
            [0., -1., 0.],
            [0., 0., -1.],
        ],
        tets: vec![a, b],
        facets: [a, b].into_iter().flat_map(sides).map(facet).collect(),
        ..Mesh::default()
    };
    let error = |mesh: &mut Mesh| attach(mesh).unwrap_err().to_string();
    assert!(error(&mut mesh).contains("disconnected bodies"));

    // Two copies of a surface with no matching tetrahedron still form a pair.
    mesh.facets.extend([facet([0, 2, 4]); 2]);
    assert!(error(&mut mesh).contains("no incident tetrahedron"));

    mesh.tets = vec![a, a];
    mesh.facets.clear();
    assert!(error(&mut mesh).contains("Overlapping tetrahedra"));
}
