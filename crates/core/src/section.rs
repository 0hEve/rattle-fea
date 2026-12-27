//! Plane sections of the undeformed Tet4 mesh. All stresses are raw element values.
use crate::{von_mises, Mesh, Solution, Sum, Tensor, V3};
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Axis {
    X,
    Y,
    Z,
}

impl Axis {
    pub fn index(self) -> usize {
        self as usize
    }

    /// In-plane coordinate indices in right-handed order about the positive normal.
    pub fn in_plane(self) -> [usize; 2] {
        [(self.index() + 1) % 3, (self.index() + 2) % 3]
    }

    pub fn normal(self) -> V3 {
        let mut n = [0.; 3];
        n[self.index()] = 1.;
        n
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Triangle {
    pub element_id: usize,
    /// Wound about the positive axis. A quadrilateral yields two consecutive triangles.
    pub vertices_mm: [V3; 3],
    pub area_mm2: f64,
    pub von_mises_mpa: Option<f64>,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Extreme {
    pub element_id: usize,
    /// A representative point inside a cut triangle of this constant-stress tet.
    pub xyz_mm: V3,
    pub von_mises_mpa: f64,
}

#[derive(Debug)]
pub struct Stress {
    pub mean_von_mises_mpa: f64,
    pub min: Extreme,
    pub max: Extreme,
    /// Integral of σ · n over the undeformed section, with n the positive unit axis.
    pub resultant_n: V3,
}

#[derive(Debug)]
pub struct FreeBody {
    /// Applied forces plus support reactions at positive-side nodes, in global XYZ.
    pub positive_side_nodal_n: V3,
    /// Integrated traction on the positive normal minus the nodal sum, in global XYZ.
    pub resultant_minus_nodal_n: V3,
}

#[derive(Debug)]
pub struct Section {
    pub area_mm2: f64,
    pub element_count: usize,
    pub triangle_count: usize,
    pub stress: Option<Stress>,
    /// Only available from [`cut_solved`], which also has the applied nodal forces.
    pub free_body: Option<FreeBody>,
}

/// Cut a validated mesh, optionally with `Solution::stress` from the same mesh.
/// Pass `|_| {}` for a constant-memory summary or collect the emitted triangles
/// for display. Discard any partial output if this returns an error.
///
/// At a coincident face take the trace from the positive side (min ≤ at < max
/// per element), except at the global maximum where we take the inward trace.
/// Shared faces thus have exactly one owner. Point and line contacts have zero
/// area. Equal extrema use the first contributing element in mesh order.
pub fn cut(
    mesh: &Mesh,
    stress: Option<&[Tensor]>,
    axis: Axis,
    at_mm: f64,
    emit: impl FnMut(Triangle),
) -> Result<Section> {
    cut_fields(mesh, stress, None, axis, at_mm, emit)
}

/// As [`cut`], with a discrete free-body comparison. Pass the full
/// `Boundary::forces` (including loads at supports) from the same validated solve.
/// Count nodes strictly above the plane, including on-plane nodes only at
/// the mesh maximum, just as for the cut's element ownership rule.
/// A load or restraint crossing the plane is split by node, without clipping
/// surface or body loads to the part of each element above the plane.
pub fn cut_solved(
    mesh: &Mesh,
    solution: &Solution,
    applied: &[V3],
    axis: Axis,
    at_mm: f64,
    emit: impl FnMut(Triangle),
) -> Result<Section> {
    ensure!(
        applied.len() == mesh.nodes.len() && solution.reactions.len() == mesh.nodes.len(),
        "section needs one applied force and reaction per node of the same mesh"
    );
    cut_fields(
        mesh,
        Some(&solution.stress),
        Some((applied, &solution.reactions)),
        axis,
        at_mm,
        emit,
    )
}

fn cut_fields(
    mesh: &Mesh,
    stress: Option<&[Tensor]>,
    nodal: Option<(&[V3], &[V3])>,
    axis: Axis,
    at_mm: f64,
    mut emit: impl FnMut(Triangle),
) -> Result<Section> {
    ensure!(at_mm.is_finite(), "section coordinate must be finite in mm");
    ensure!(
        stress.is_none_or(|s| s.len() == mesh.tets.len()),
        "section needs one stress tensor per element of the same mesh"
    );
    let k = axis.index();
    let [u, v] = axis.in_plane();
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for node in &mesh.nodes {
        ensure!(
            node[k].is_finite(),
            "non-finite mesh coordinate along {axis:?}"
        );
        lo = lo.min(node[k]);
        hi = hi.max(node[k]);
    }
    ensure!(lo < hi, "mesh has no extent along {axis:?}");
    ensure!(
        (lo..=hi).contains(&at_mm),
        "{axis:?} = {at_mm} mm is outside the mesh range [{lo}, {hi}] mm"
    );
    let upper = at_mm == hi;
    let positive = |p: &V3| p[k] > at_mm || (upper && p[k] == at_mm);
    let mut area = Sum::default();
    let mut weighted = Sum::default();
    let mut force = [Sum::default(); 3];
    let mut extremes: Option<(Extreme, Extreme)> = None;
    let mut element_count = 0;
    let mut triangle_count = 0;

    for (element_id, &tet) in mesh.tets.iter().enumerate() {
        ensure!(
            tet.iter().all(|&n| (n as usize) < mesh.nodes.len()),
            "element {element_id} references a missing node"
        );
        let above = tet.map(|n| positive(&mesh.nodes[n as usize]));
        if above == [above[0]; 4] {
            continue;
        }

        let (points, count) = polygon(mesh.vertices(tet), above, k, at_mm);
        let mut first = true;
        let mut value = None;
        for i in 2..count {
            let [a, mut b, mut c] = [points[0], points[i - 1], points[i]];
            let cross = (b[u] - a[u]) * (c[v] - a[v]) - (c[u] - a[u]) * (b[v] - a[v]);
            let da = 0.5 * cross.abs();
            if da == 0. {
                continue; // Edges meeting at an on-plane vertex can give repeated points.
            }
            ensure!(
                da.is_finite(),
                "section area out of range at element {element_id}"
            );
            if cross < 0. {
                std::mem::swap(&mut b, &mut c);
            }
            if first {
                element_count += 1;
                first = false;
                if let Some(s) = stress {
                    let vm = von_mises(s[element_id]);
                    ensure!(vm.is_finite(), "non-finite stress at element {element_id}");
                    value = Some(vm);
                    let point = Extreme {
                        element_id,
                        xyz_mm: std::array::from_fn(|d| {
                            a[d] + ((b[d] - a[d]) + (c[d] - a[d])) / 3.
                        }),
                        von_mises_mpa: vm,
                    };
                    let (min, max) = extremes.get_or_insert((point, point));
                    if vm < min.von_mises_mpa {
                        *min = point;
                    }
                    if vm > max.von_mises_mpa {
                        *max = point;
                    }
                }
            }
            area.add(da);
            if let (Some(s), Some(vm)) = (stress, value) {
                weighted.add(da * vm);
                let [xx, yy, zz, xy, yz, zx] = s[element_id];
                let traction = match axis {
                    Axis::X => [xx, xy, zx],
                    Axis::Y => [xy, yy, yz],
                    Axis::Z => [zx, yz, zz],
                };
                for (sum, component) in force.iter_mut().zip(traction) {
                    sum.add(da * component);
                }
            }
            triangle_count += 1;
            emit(Triangle {
                element_id,
                vertices_mm: [a, b, c],
                area_mm2: da,
                von_mises_mpa: value,
            });
        }
    }
    ensure!(area.value > 0., "no solid area at {axis:?} = {at_mm} mm");
    let resultant_n = force.map(|s| s.value);
    let mean = weighted.value / area.value;
    ensure!(
        area.value.is_finite() && mean.is_finite() && resultant_n.iter().all(|x| x.is_finite()),
        "section integrals are out of range"
    );
    let free_body = if let Some((applied, reactions)) = nodal {
        let mut net = [Sum::default(); 3];
        for (i, node) in mesh.nodes.iter().enumerate() {
            if positive(node) {
                // Cancel loads carried directly at supports before accumulating.
                for d in 0..3 {
                    net[d].add(applied[i][d] + reactions[i][d]);
                }
            }
        }
        let positive_side_nodal_n = net.map(|s| s.value);
        let resultant_minus_nodal_n: V3 =
            std::array::from_fn(|d| resultant_n[d] - positive_side_nodal_n[d]);
        ensure!(
            resultant_minus_nodal_n.iter().all(|x| x.is_finite()),
            "section force comparison is out of range"
        );
        Some(FreeBody {
            positive_side_nodal_n,
            resultant_minus_nodal_n,
        })
    } else {
        None
    };
    Ok(Section {
        area_mm2: area.value,
        element_count,
        triangle_count,
        free_body,
        stress: extremes.map(|(min, max)| Stress {
            mean_von_mises_mpa: mean,
            min,
            max,
            resultant_n,
        }),
    })
}

// A 1:3 split crosses three edges. A 2:2 split gives a quadrilateral
// in row-major order (low × high). Swap the last pair to walk its rim.
fn polygon(vertices: [V3; 4], above: [bool; 4], k: usize, at: f64) -> ([V3; 4], usize) {
    let mut points = [[0.; 3]; 4];
    let mut count = 0;
    for i in 0..4 {
        if above[i] {
            continue;
        }
        for j in 0..4 {
            if above[j] {
                points[count] = crossing(vertices[i], vertices[j], k, at);
                count += 1;
            }
        }
    }
    if count == 4 {
        points.swap(2, 3);
    }
    (points, count)
}

// Interpolate from the nearer endpoint for accuracy. The order is independent
// of the tet winding, so shared edges produce identical points, even at a vertex.
fn crossing(a: V3, b: V3, k: usize, at: f64) -> V3 {
    let (a, b) = if at - a[k] <= b[k] - at {
        (a, b)
    } else {
        (b, a)
    };
    if a[k] == at {
        return a;
    }
    let t = (at - a[k]) / (b[k] - a[k]);
    let mut p: V3 = std::array::from_fn(|i| a[i] + t * (b[i] - a[i]));
    p[k] = at;
    p
}
