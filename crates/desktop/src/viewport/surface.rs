use std::{collections::HashMap, ops::Range};

use bytemuck::{Pod, Zeroable};
use glam::DVec3;
use rattle_core::{Mesh, V3};

use super::Pick;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(super) struct Vertex {
    pub(super) position: [f32; 3],
    pub(super) motion: [f32; 3],
    // w uses the same convention as neighbor.w for joins at this corner.
    pub(super) normal: [i8; 4],
    // Neighbor normal across the opposite edge. w distinguishes drawn
    // creases (+1) from smooth face boundaries (-1) and interior edges (0).
    pub(super) neighbor: [i8; 4],
    pub(super) face: u32,
}

pub(super) fn pack(n: DVec3, kind: i8) -> [i8; 4] {
    let [x, y, z] = (n * 127.0).round().to_array();
    [x as i8, y as i8, z as i8, kind]
}

const CREASE_COS: f64 = 0.75;

// A diagonal across a coarsely meshed fillet can give just two triangles
// a large dihedral. Check the surrounding surface before drawing a crease.
fn supported_crease([a, b]: [DVec3; 2], ends: [DVec3; 2], opposite: [DVec3; 2]) -> bool {
    // Keep straight ridges (e.g. corrugations). Allow about three degrees
    // of variation in how the endpoint normals tilt along the shared edge.
    let [Some(u), Some(v)] = ends.map(DVec3::try_normalize) else {
        return true;
    };
    let axis = a.cross(b).normalize_or_zero();
    if (u - v).dot(axis).abs() < 0.05 {
        return true;
    }

    // The change between opposite corners must point within the crease
    // angle of the local turn and match at least 75% of it in that direction.
    let [Some(left), Some(right)] = opposite.map(DVec3::try_normalize) else {
        return true;
    };
    let local = a - b;
    let nearby = left - right;
    let length = local.length();
    local.dot(nearby) >= CREASE_COS * length * length.max(nearby.length())
}

pub(super) struct Node {
    pub base: DVec3,
    pub motion: DVec3,
    id: usize,
}

impl Node {
    pub fn at(&self, warp: f64) -> DVec3 {
        self.base + self.motion * warp
    }
}

pub(super) struct Surface {
    pub nodes: Vec<Node>,
    pub triangles: Vec<[u32; 3]>,
    pub origin: DVec3,
    pub radius: f64,
    pub max_motion: f64,
    tree: Vec<Branch>,
    order: Vec<usize>,
}

impl Surface {
    /// Compact only boundary nodes. Triangle indices retain Mesh::facets order,
    /// so the draw, the pick and the raw element scalar always share an owner.
    pub fn new(mesh: &Mesh, displacement: &[V3]) -> Self {
        let mut remap = vec![u32::MAX; mesh.nodes.len()];
        let mut nodes = Vec::new();
        let mut extent = Bounds::empty();
        let mut max_motion = 0.0_f64;
        let triangles: Vec<_> = mesh
            .facets
            .iter()
            .map(|facet| {
                facet.nodes.map(|index| {
                    let id = index as usize;
                    if remap[id] == u32::MAX {
                        remap[id] = nodes.len() as u32;
                        let base = DVec3::from_array(mesh.nodes[id]);
                        let motion = displacement.get(id).copied().unwrap_or_default().into();
                        extent.include(base);
                        nodes.push(Node { base, motion, id });
                        max_motion = max_motion.max(motion.length_squared());
                    }
                    remap[id]
                })
            })
            .collect();
        // Subtract in f64 before converting to GPU floats. Imported models can
        // be far from the origin compared to the size of their local features.
        let origin = (extent.lo + extent.hi) * 0.5;
        for node in &mut nodes {
            node.base -= origin;
        }
        let centers: Vec<_> = triangles
            .iter()
            .map(|tri| {
                let [a, b, c] = tri.map(|i| nodes[i as usize].base);
                (a + b + c) / 3.0
            })
            .collect();
        let mut tree = Vec::new();
        let mut order: Vec<_> = (0..triangles.len()).collect();
        build_tree(&mut tree, &mut order, 0, &centers, &nodes, &triangles);
        Self {
            nodes,
            triangles,
            origin,
            tree,
            order,
            radius: ((extent.hi - extent.lo).length() * 0.5).max(f64::EPSILON),
            max_motion: max_motion.sqrt(),
        }
    }

    pub fn points(&self, triangle: usize, warp: f64) -> [DVec3; 3] {
        self.triangles[triangle].map(|i| self.nodes[i as usize].at(warp))
    }

    pub fn vertices(&self, mesh: &Mesh) -> Vec<Vertex> {
        // Tangential CAD faces and STL patch seams share shading normals.
        // Only nodes on a physical crease need a separate normal per face.
        let mut smooth = vec![DVec3::ZERO; self.nodes.len()];
        let mut crease = vec![false; self.nodes.len()];
        let mut joins = vec![0; self.nodes.len()];
        let normals: Vec<_> = self
            .triangles
            .iter()
            .enumerate()
            .map(|(i, tri)| {
                let [a, b, c] = self.points(i, 0.0);
                let area = (b - a).cross(c - a);
                for &n in tri {
                    smooth[n as usize] += area;
                }
                area.normalize_or_zero()
            })
            .collect();

        let mut vertices = Vec::<Vertex>::with_capacity(self.triangles.len() * 3);
        let mut edges: HashMap<(u32, u32), usize> = HashMap::new();
        for (i, tri) in self.triangles.iter().enumerate() {
            let face = mesh.facets[i].face;
            for k in 0..3 {
                let n = &self.nodes[tri[k] as usize];
                let a = tri[(k + 1) % 3];
                let b = tri[(k + 2) % 3];
                let edge = (a.min(b), a.max(b));
                let neighbor = if let Some(other) = edges.remove(&edge) {
                    let j: usize = other / 3;
                    let border = mesh.facets[j].face != face;
                    let cosine = normals[i].dot(normals[j]);
                    let kind = if cosine < CREASE_COS {
                        crease[a as usize] = true;
                        crease[b as usize] = true;
                        // Keep patch creases, near-right angles and folds.
                        // Only the stroke and its joins change, never shading.
                        if border
                            || cosine <= 0.25
                            || supported_crease(
                                [normals[i], normals[j]],
                                [a, b].map(|n| smooth[n as usize]),
                                [tri[k], self.triangles[j][other % 3]].map(|n| smooth[n as usize]),
                            )
                        {
                            127
                        } else {
                            0
                        }
                    } else if border {
                        -127
                    } else {
                        0
                    };
                    // A visible crease takes priority over a join that
                    // only belongs to a highlighted patch boundary.
                    if kind != 0 {
                        for end in [a, b] {
                            let join = &mut joins[end as usize];
                            if *join <= 0 {
                                *join = kind;
                            }
                        }
                    }
                    vertices[other].neighbor = pack(normals[i], kind);
                    pack(normals[j], kind)
                } else {
                    edges.insert(edge, vertices.len());
                    pack(DVec3::ZERO, 127)
                };
                vertices.push(Vertex {
                    position: n.base.as_vec3().to_array(),
                    motion: n.motion.as_vec3().to_array(),
                    normal: [0; 4],
                    neighbor,
                    face,
                });
            }
        }
        let mut split = HashMap::<_, DVec3>::new();
        for (i, tri) in self.triangles.iter().enumerate() {
            for &n in tri {
                if crease[n as usize] {
                    *split.entry((n, mesh.facets[i].face)).or_default() += normals[i];
                }
            }
        }
        for (i, tri) in self.triangles.iter().enumerate() {
            for (k, &n) in tri.iter().enumerate() {
                let vertex = &mut vertices[3 * i + k];
                let sharp = crease[n as usize];
                let normal = if sharp {
                    split[&(n, vertex.face)]
                } else {
                    smooth[n as usize]
                }
                .normalize_or_zero();
                let normal = if normal.dot(normals[i]) < CREASE_COS {
                    normals[i]
                } else {
                    normal
                };
                vertex.normal = pack(normal, if sharp { joins[n as usize] } else { 0 });
            }
        }
        vertices
    }

    /// The nearest triangle along the ray and its distance. A section removes
    /// everything beyond its plane, measured on the undeformed part.
    pub fn pick(
        &self,
        mesh: &Mesh,
        origin: DVec3,
        dir: DVec3,
        warp: f64,
        cut: Option<Cut>,
    ) -> Option<(Pick, f64)> {
        let mut best = f64::INFINITY;
        let mut hit = None;
        let mut index = 0;
        while let Some(branch) = self.tree.get(index) {
            if !branch.intersects(origin, dir, warp, best) {
                index = branch.skip;
                continue;
            }
            index += 1;
            for &id in &self.order[branch.leaves.clone()] {
                let tri = self.points(id, warp);
                if let Some((t, [u, v])) = ray_triangle(origin, dir, tri) {
                    let removed = cut.is_some_and(|cut| {
                        let [a, b, c] = self.points(id, 0.0);
                        cut.removes(a + (b - a) * u + (c - a) * v)
                    });
                    if t < best && !removed {
                        let point = origin + dir * t;
                        let distances = tri.map(|p| p.distance_squared(point));
                        let corner = (0..3)
                            .min_by(|&a, &b| distances[a].total_cmp(&distances[b]))
                            .unwrap();
                        let facet = mesh.facets[id];
                        hit = Some(Pick {
                            face: facet.face as usize,
                            node: self.nodes[self.triangles[id][corner] as usize].id,
                            element: facet.owner as usize,
                        });
                        best = t;
                    }
                }
            }
        }
        hit.map(|pick| (pick, best))
    }
}

/// A plane in centered model coordinates with its normal on the removed side.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Cut {
    pub normal: DVec3,
    pub offset: f64,
}

impl Cut {
    pub fn removes(self, base: DVec3) -> bool {
        self.normal.dot(base) > self.offset
    }
}

// Double-sided Möller–Trumbore. Use a relative parallel test so this works
// both for tiny CAD details and for models spanning thousands of millimeters.
pub(super) fn ray_triangle(
    origin: DVec3,
    dir: DVec3,
    [a, b, c]: [DVec3; 3],
) -> Option<(f64, [f64; 2])> {
    let ab = b - a;
    let ac = c - a;
    let p = dir.cross(ac);
    let det = ab.dot(p);
    if det.abs() <= f64::EPSILON * ab.length() * ac.length() {
        return None;
    }
    let from_a = origin - a;
    let u = from_a.dot(p) / det;
    let q = from_a.cross(ab);
    let v = dir.dot(q) / det;
    let t = ac.dot(q) / det;
    let eps = 1e-12;
    (u >= -eps && v >= -eps && u + v <= 1.0 + eps && t >= 0.0).then_some((t, [u, v]))
}

#[derive(Clone, Copy)]
struct Bounds {
    lo: DVec3,
    hi: DVec3,
}

impl Bounds {
    fn empty() -> Self {
        Self {
            lo: DVec3::splat(f64::INFINITY),
            hi: DVec3::splat(f64::NEG_INFINITY),
        }
    }

    fn include(&mut self, p: DVec3) {
        self.lo = self.lo.min(p);
        self.hi = self.hi.max(p);
    }
}

// A flat bounding volume hierarchy. Children follow their parent in memory,
// and a miss jumps over the entire subtree. Bounding base and displacement
// separately keeps the tree valid while the deformation slider is moving.
struct Branch {
    base: Bounds,
    motion: Bounds,
    skip: usize,
    leaves: Range<usize>,
}

impl Branch {
    fn intersects(&self, origin: DVec3, dir: DVec3, warp: f64, mut far: f64) -> bool {
        let d0 = self.motion.lo * warp;
        let d1 = self.motion.hi * warp;
        let lo = self.base.lo + d0.min(d1);
        let hi = self.base.hi + d0.max(d1);
        let mut near = 0.0_f64;
        for k in 0..3 {
            if dir[k] == 0.0 {
                if origin[k] < lo[k] || origin[k] > hi[k] {
                    return false;
                }
            } else {
                let a = (lo[k] - origin[k]) / dir[k];
                let b = (hi[k] - origin[k]) / dir[k];
                near = near.max(a.min(b));
                far = far.min(a.max(b));
                if far < near {
                    return false;
                }
            }
        }
        true
    }
}

fn build_tree(
    tree: &mut Vec<Branch>,
    order: &mut [usize],
    start: usize,
    centers: &[DVec3],
    nodes: &[Node],
    triangles: &[[u32; 3]],
) -> usize {
    let index = tree.len();
    tree.push(Branch {
        base: Bounds::empty(),
        motion: Bounds::empty(),
        skip: 0,
        leaves: 0..0,
    });
    if order.len() <= 8 {
        let branch = &mut tree[index];
        branch.leaves = start..start + order.len();
        for &id in order.iter() {
            for i in triangles[id] {
                let node = &nodes[i as usize];
                branch.base.include(node.base);
                branch.motion.include(node.motion);
            }
        }
    } else {
        let mut bounds = Bounds::empty();
        for &id in order.iter() {
            bounds.include(centers[id]);
        }
        let axis = (bounds.hi - bounds.lo).max_position();
        let mid = order.len() / 2;
        order.select_nth_unstable_by(mid, |&i, &j| centers[i][axis].total_cmp(&centers[j][axis]));
        let (left, right) = order.split_at_mut(mid);
        let l = build_tree(tree, left, start, centers, nodes, triangles);
        let r = build_tree(tree, right, start + mid, centers, nodes, triangles);
        for child in [l, r] {
            let (base, motion) = (tree[child].base, tree[child].motion);
            tree[index].base.include(base.lo);
            tree[index].base.include(base.hi);
            tree[index].motion.include(motion.lo);
            tree[index].motion.include(motion.hi);
        }
    }
    tree[index].skip = tree.len();
    index
}

#[cfg(test)]
mod tests {
    use super::*;
    use rattle_core::Facet;

    #[test]
    #[ignore = "builds a one-million-node block and its draw buffers"]
    fn million_node_block_only_uploads_the_skin() {
        let study = rattle_core::Study::default();
        let settings = rattle_core::MeshSettings {
            divisions: Some([99; 3]),
            ..study.mesh
        };
        let mesh = rattle_core::build_mesh(&study.geometry, &settings).unwrap();
        assert_eq!(mesh.nodes.len(), 1_000_000);
        let surface = Surface::new(&mesh, &[]);
        assert_eq!(surface.nodes.len(), 1_000_000 - 98_usize.pow(3));
        assert_eq!(surface.triangles.len(), 117_612);
        assert_eq!(surface.vertices(&mesh).len(), 3 * 117_612);
        let hit = surface
            .pick(&mesh, DVec3::Z * surface.radius, -DVec3::Z, 0., None)
            .unwrap()
            .0;
        assert_eq!(mesh.faces[hit.face].id, "z+");
        assert!(mesh.tets[hit.element].contains(&(hit.node as u32)));
    }

    #[test]
    fn small_features_survive_large_cad_offsets_and_parallel_rays_miss() {
        let mesh = Mesh {
            nodes: vec![[1e9, 0., 0.], [1e9 + 1e-4, 0., 0.], [1e9, 1e-4, 0.]],
            facets: vec![Facet {
                nodes: [0, 1, 2],
                owner: 8,
                face: 3,
            }],
            ..Mesh::default()
        };
        let s = Surface::new(&mesh, &[]);
        let vertices = s.vertices(&mesh);
        assert_ne!(vertices[0].position, vertices[1].position);
        let point = DVec3::new(1e9 + 0.8e-4, 0.1e-4, 0.) - s.origin;
        assert!(s.pick(&mesh, point, DVec3::X, 0., None).is_none());
        let ray = point + DVec3::Z;
        let (hit, _) = s.pick(&mesh, ray, -DVec3::Z, 0., None).unwrap();
        assert_eq!((hit.face, hit.node, hit.element), (3, 1, 8));
    }

    #[test]
    fn nearest_visible_tet_and_node_track_warp_without_rebuilding() {
        let mut mesh = Mesh::default();
        for i in 0..20 {
            let k = 3 * i;
            mesh.nodes
                .extend([[0., 0., i as f64], [10., 0., i as f64], [0., 10., i as f64]]);
            mesh.facets.push(Facet {
                face: i,
                owner: i + 70,
                nodes: [k, k + 1, k + 2],
            });
        }
        let mut motion = vec![[0.; 3]; mesh.nodes.len()];
        motion[0..3].fill([0., 0., 10.]);
        let s = Surface::new(&mesh, &motion);
        let origin = DVec3::new(8., 1., 40.) - s.origin;
        let (a, near) = s.pick(&mesh, origin, -DVec3::Z, 0., None).unwrap();
        // Cutting away the top layers exposes the first one below the plane.
        let cut = Cut {
            normal: DVec3::Z,
            offset: 16.5 - s.origin.z,
        };
        let (c, far) = s.pick(&mesh, origin, -DVec3::Z, 0., Some(cut)).unwrap();
        assert_eq!((c.face, c.element), (16, 86));
        assert!((far - near - 3.).abs() < 1e-9);
        assert_eq!((a.face, a.node, a.element), (19, 58, 89));
        let (b, _) = s.pick(&mesh, origin, -DVec3::Z, 3., None).unwrap();
        assert_eq!((b.face, b.node, b.element), (0, 1, 70));
        assert!(s.pick(&mesh, origin, DVec3::Z, 0., None).is_none());
        assert!(s
            .pick(&mesh, origin + DVec3::Y * 2., -DVec3::Z, 0., None)
            .is_none());
    }

    #[test]
    fn coplanar_interior_edges_are_hidden_but_region_borders_remain() {
        let mut mesh = Mesh {
            nodes: vec![[0., 0., 0.], [1., 0., 0.], [1., 1., 0.], [0., 1., 0.]],
            facets: vec![
                Facet {
                    face: 0,
                    owner: 0,
                    nodes: [0, 1, 2],
                },
                Facet {
                    face: 0,
                    owner: 1,
                    nodes: [0, 2, 3],
                },
            ],
            ..Mesh::default()
        };
        let s = Surface::new(&mesh, &[]);
        let vertices = s.vertices(&mesh);
        assert_eq!(vertices.iter().filter(|v| v.neighbor[3] != 0).count(), 4);
        mesh.facets[1].face = 1;
        assert!(s.vertices(&mesh).iter().all(|v| v.neighbor[3] != 0));
    }

    #[test]
    fn coarse_fillet_skips_diagonal_strokes_and_joins_but_keeps_real_creases() {
        // Two fans on a cylinder parallel to X. The triangles either side
        // of edge 0-1 turn 53 degrees, but both fans have the same normal.
        let strip = |rise, flank, other_face| {
            let middle = [[0, 1, 2], [3, 1, 0]];
            let left = [[1, 5, 2], [5, 4, 2], [4, 0, 2]];
            let right = [[0, 6, 3], [6, 7, 3], [7, 1, 3]];
            let mesh = Mesh {
                nodes: vec![
                    [0., -1., 0.],
                    [0., 1., 0.],
                    [-1., 0., rise],
                    [1., 0., rise],
                    [-2., -1., flank],
                    [-2., 1., flank],
                    [2., -1., flank],
                    [2., 1., flank],
                ],
                facets: middle
                    .into_iter()
                    .chain(left)
                    .chain(right)
                    .enumerate()
                    .map(|(i, nodes)| Facet {
                        nodes,
                        owner: 0,
                        face: u32::from(other_face == Some(i)),
                    })
                    .collect(),
                ..Mesh::default()
            };
            Surface::new(&mesh, &[]).vertices(&mesh)
        };
        // The shared edge is opposite corner 2 then corner 0.
        let flags = |v: &[Vertex]| [v[2].neighbor[3], v[3].neighbor[3]];
        let round = strip(0.5, 0., None);
        assert_eq!(flags(&round), [0; 2]);
        assert!(round.iter().all(|v| v.normal[3] == 0));
        assert_ne!(round[2].neighbor[..3], [0; 3]); // still available for silhouettes

        // A smooth patch border meets the hidden diagonal at node 1.
        // Its join should only appear when the patch is highlighted.
        let seam = strip(0.5, 0., Some(2));
        assert_eq!(flags(&seam), [0; 2]);
        assert_eq!(seam[0].neighbor[3], -127);
        assert_eq!([seam[0].normal[3], seam[1].normal[3]], [0, -127]);

        // A patch crease still gets both strokes and the endpoint joins.
        let border = strip(0.5, 0., Some(1));
        assert_eq!(flags(&border), [127; 2]);
        assert_eq!([border[0].normal[3], border[1].normal[3]], [127; 2]);

        // Preserve a sustained ridge with flat or curved flanks, and a
        // fold past 90 degrees even when the surrounding normals agree.
        for (rise, flank) in [(0.5, 1.), (0.5, 0.8), (1.5, 0.)] {
            assert_eq!(flags(&strip(rise, flank, None)), [127; 2]);
        }
    }
}
