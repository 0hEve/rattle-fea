use rattle_core::{Face, Facet, Mesh, Study, V3};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{results, schema::MAX_SELECTORS, studies::Snapshot, Failure, Result};

#[derive(Deserialize)]
struct Plane {
    axis: String,
    at_mm: f64,
}

#[derive(Deserialize)]
struct Filter {
    id: Option<String>,
    normal: Option<V3>,
    normal_tolerance: Option<f64>,
    center_mm: Option<V3>,
    point_mm: Option<V3>,
    plane: Option<Plane>,
    tolerance_mm: Option<f64>,
    min_area_mm2: Option<f64>,
    max_area_mm2: Option<f64>,
    expect_count: Option<usize>,
}

fn near(a: V3, b: V3, tolerance: f64) -> bool {
    a.into_iter()
        .zip(b)
        .all(|(x, y)| (x - y).abs() <= tolerance)
}

impl Filter {
    fn is_candidate(&self, face: &Face, tol: f64) -> bool {
        self.id.as_ref().is_none_or(|id| id == &face.id)
            && self.min_area_mm2.is_none_or(|min| face.area_mm2 >= min)
            && self.max_area_mm2.is_none_or(|max| face.area_mm2 <= max)
            && self.center_mm.is_none_or(|p| near(p, face.center_mm, tol))
            && self
                .normal
                .is_none_or(|n| near(n, face.normal, self.normal_tolerance.unwrap_or(1e-6)))
            && self.plane.as_ref().is_none_or(|p| {
                let axis = match p.axis.as_str() {
                    "x" => 0,
                    "y" => 1,
                    _ => 2,
                };
                (face.min_mm[axis] - p.at_mm).abs() <= tol
                    && (face.max_mm[axis] - p.at_mm).abs() <= tol
            })
            && self.point_mm.is_none_or(|p| {
                let nearest = std::array::from_fn(|i| p[i].clamp(face.min_mm[i], face.max_mm[i]));
                length(sub(p, nearest)) <= tol
            })
    }
}

fn sub(a: V3, b: V3) -> V3 {
    std::array::from_fn(|i| a[i] - b[i])
}

fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn length([x, y, z]: V3) -> f64 {
    // Squaring a finite distance or tolerance can overflow or underflow.
    x.hypot(y).hypot(z)
}

// A triangle's centroid is one third of each altitude from the corresponding
// edge. Maximize its smallest clearance, keeping the first facet on ties.
pub fn sample_facets(mesh: &Mesh) -> Vec<usize> {
    let mut samples = vec![0; mesh.faces.len()];
    let mut heights = vec![f64::NEG_INFINITY; mesh.faces.len()];
    for (id, facet) in mesh.facets.iter().enumerate() {
        let [a, b, c] = facet.nodes.map(|n| mesh.nodes[n as usize]);
        let (ab, ac, bc) = (sub(b, a), sub(c, a), sub(c, b));
        // Mesh validation guarantees finite, positive squared edge lengths.
        let longest = dot(ab, ab).max(dot(ac, ac)).max(dot(bc, bc)).sqrt();
        let height = length(cross(ab, ac)) / longest;
        let i = facet.face as usize;
        if height > heights[i] {
            heights[i] = height;
            samples[i] = id;
        }
    }
    samples
}

fn facet_centroid(mesh: &Mesh, facet: Facet) -> V3 {
    let [a, b, c] = facet.nodes.map(|n| mesh.nodes[n as usize]);
    let (ab, ac) = (sub(b, a), sub(c, a));
    std::array::from_fn(|k| a[k] + (ab[k] + ac[k]) / 3.)
}

// Scale edges and normals before multiplying by very large or small offsets.
// Keep just the exponent so division by a power of two preserves exact slopes.
fn direction(v: V3) -> V3 {
    let largest = v.into_iter().map(f64::abs).fold(0., f64::max);
    let exponent = largest.to_bits() & f64::INFINITY.to_bits();
    let scale = f64::from_bits(exponent).max(f64::MIN_POSITIVE);
    v.map(|x| x / scale)
}

fn near_triangle(p: V3, [a, b, c]: [V3; 3], tol: f64) -> bool {
    if (0..3)
        .any(|i| a[i].min(b[i]).min(c[i]) - p[i] > tol || p[i] - a[i].max(b[i]).max(c[i]) > tol)
    {
        return false;
    }

    let normal = direction(cross(sub(b, a), sub(c, a)));
    let mut interior = true;
    let mut nearest_offset = sub(p, a);
    let mut nearest_distance = f64::INFINITY;
    for (start, end) in [(a, b), (b, c), (c, a)] {
        let offset = sub(p, start);
        let distance = length(offset);
        if distance <= tol {
            return true;
        }
        // Measure the plane offset from a nearby vertex to reduce cancellation.
        if distance < nearest_distance {
            nearest_offset = offset;
            nearest_distance = distance;
        }

        // The signed edge tests are unchanged by projecting p onto the plane.
        let edge = direction(sub(end, start));
        let area = cross(edge, offset);
        if dot(area, normal) > 0.0 {
            continue;
        }
        interior = false;
        // Use the line distance only when the foot lies on the finite edge.
        if dot(offset, edge) > 0.0
            && dot(sub(p, end), edge) < 0.0
            && length(area) / length(edge) <= tol
        {
            return true;
        }
    }
    interior && dot(nearest_offset, normal).abs() / length(normal) <= tol
}

fn retain_near_point(mesh: &Mesh, indices: &mut Vec<usize>, p: V3, tol: f64) {
    if indices.is_empty() {
        return;
    }
    // Facets may be interleaved. Scan them once, skipping rejected faces and
    // faces already hit. Keep the original face order for paging and errors.
    let mut pending = vec![false; mesh.faces.len()];
    for &i in indices.iter() {
        pending[i] = true;
    }
    let mut remaining = indices.len();
    for facet in &mesh.facets {
        let i = facet.face as usize;
        if pending[i] && near_triangle(p, facet.nodes.map(|n| mesh.nodes[n as usize]), tol) {
            pending[i] = false;
            remaining -= 1;
            if remaining == 0 {
                break;
            }
        }
    }
    indices.retain(|&i| !pending[i]);
}

fn matching(mesh: &Mesh, args: &Value) -> Result<Vec<usize>> {
    let filter: Filter = serde_json::from_value(args.clone())?;
    if matches!((filter.min_area_mm2,filter.max_area_mm2),(Some(a),Some(b)) if a>b) {
        return Err(Failure::invalid("min_area_mm2 exceeds max_area_mm2"));
    }
    let tol = filter.tolerance_mm.unwrap_or(1e-6);
    let mut indices: Vec<_> = mesh
        .faces
        .iter()
        .enumerate()
        .filter_map(|(i, f)| filter.is_candidate(f, tol).then_some(i))
        .collect();
    if let Some(p) = filter.point_mm {
        retain_near_point(mesh, &mut indices, p, tol);
    }
    if let Some(expected) = filter.expect_count {
        if expected != indices.len() {
            let ids: Vec<_> = indices.iter().take(6).map(|&i| &mesh.faces[i].id).collect();
            return Err(Failure::new(
                "face_count",
                "Unexpected number of matching faces",
                "Inspect faces without expect_count. Check bounds, normals, units and tolerances.",
            )
            .with("expected", expected)
            .with("observed", indices.len())
            .with("candidate_ids", json!(ids)));
        }
    }
    Ok(indices)
}

pub fn check(mesh: &Mesh, args: &Value) -> Result<()> {
    if let Some(filters) = args["expect_faces"].as_array() {
        for (i, f) in filters.iter().enumerate() {
            matching(mesh, f).map_err(|e| e.with("field", format!("expect_faces[{i}]")))?;
        }
    }
    Ok(())
}

// Defer only arrays containing inline selectors. All rows are already
// schema-checked, and only concrete IDs ever reach the core Study.
pub struct Pending(Vec<(&'static str, Value)>);

impl Pending {
    pub fn take(data: &mut Value) -> Result<Self> {
        let mut pending = Vec::new();
        let mut count = 0;
        for key in ["constraints", "loads"] {
            let selectors = inline_rows(&data[key]).count();
            if selectors == 0 {
                continue;
            }
            count += selectors;
            if count > MAX_SELECTORS {
                return Err(Failure::invalid(format!(
                    "At most {MAX_SELECTORS} face selectors across constraints and loads. Use face IDs for additional rows."
                )).with("field", key));
            }
            pending.push((key, data.as_object_mut().unwrap().remove(key).unwrap()));
        }
        Ok(Self(pending))
    }

    pub fn resolve(self, mesh: &Mesh, study: &mut Study) -> Result<()> {
        for (key, mut rows) in self.0 {
            for (i, row) in rows.as_array_mut().unwrap().iter_mut().enumerate() {
                if row["face"].is_object() {
                    row["face"]["expect_count"] = 1.into();
                    let hit = matching(mesh, &row["face"])
                        .map_err(|e| e.with("field", format!("{key}[{i}].face")))?;
                    row["face"] = json!(mesh.faces[hit[0]].id);
                }
            }
            match key {
                "constraints" => study.constraints = serde_json::from_value(rows)?,
                _ => study.loads = serde_json::from_value(rows)?,
            }
        }
        Ok(())
    }
}

fn inline_rows(rows: &Value) -> impl Iterator<Item = usize> + '_ {
    rows.as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .filter_map(|(i, row)| row["face"].is_object().then_some(i))
}

// Read the IDs from the pinned revision, including on retries and no-op edits.
pub fn report(study: &Study, args: &Value, data: &mut Value) {
    let mut resolved = Vec::new();
    for key in ["constraints", "loads"] {
        for i in inline_rows(&args[key]) {
            let selected = match key {
                "constraints" => json!(study.constraints[i]),
                _ => json!(study.loads[i]),
            };
            resolved.push(json!({"field":format!("{key}[{i}].face"),"id":selected["face"]}));
        }
    }
    if !resolved.is_empty() {
        data["resolved_faces"] = Value::Array(resolved);
    }
}

pub fn list(snapshot: &Snapshot, args: &Value) -> Result<Value> {
    let mesh = &snapshot.model.mesh;
    let matches = matching(mesh, args)?;
    let mut result = results::page(args, matches.len(), |i| {
        let index = matches[i];
        let facet_id = snapshot.model.sample_facets[index];
        let facet = mesh.facets[facet_id];
        let mut face = json!(mesh.faces[index]);
        face["face_index"] = index.into();
        face["point_mm"] = json!(facet_centroid(mesh, facet));
        face["sample_facet_id"] = facet_id.into();
        face["sample_element_id"] = facet.owner.into();
        face
    })?;
    snapshot.identify(&mut result);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_favor_edge_clearance_over_area_across_scales() {
        let facet = |nodes| Facet {
            nodes,
            face: 0,
            owner: 0,
        };
        for (scale, offset) in [(1e-100, 0.), (1., 1e9), (1e100, 0.)] {
            let place = |p: V3| p.map(|x| offset + scale * x);
            // The first triangle has more area but is long and thin. The
            // second is inclined and its centroid is at local (1, 1, 1).
            let mut mesh = Mesh {
                nodes: vec![
                    place([0.; 3]),
                    place([3., 0., 0.]),
                    place([0., 3., 3.]),
                    place([300., 5., 0.]),
                ],
                tets: vec![[0, 1, 3, 2]],
                facets: vec![facet([0, 1, 3]), facet([0, 1, 2])],
                ..Mesh::default()
            };
            rattle_core::mesh::describe_faces(&mut mesh, &["patch".into()]).unwrap();
            assert_eq!(sample_facets(&mesh), [1]);
            let point = facet_centroid(&mesh, mesh.facets[1]);
            assert!(near(point, place([1.; 3]), scale * 1e-14));

            // Equal clearance on a reflected triangle keeps the first facet.
            mesh.nodes[3] = place([0., 3., -3.]);
            assert_eq!(sample_facets(&mesh), [0]);
        }
    }

    #[test]
    fn distance_to_a_closed_triangle_includes_its_edges_and_vertices() {
        let [a, b, c] = [[0., 0., 0.], [4., 0., 0.], [0., 3., 0.]];
        for tri in [[a, b, c], [c, b, a]] {
            assert!(near_triangle([2., 1.5, 0.], tri, 0.));
            assert!(near_triangle(b, tri, 0.));
            // Coplanar and inside the box, but 1.25 mm beyond the sloping edge.
            assert!(!near_triangle([2.75, 2.5, 0.], tri, 1.24));
            assert!(near_triangle([2.75, 2.5, 0.], tri, 1.25));
            assert!(!near_triangle([2.75, 2.5, 3.], tri, 3.24));
            assert!(near_triangle([2.75, 2.5, 3.], tri, 3.25));
            assert!(!near_triangle([-3., -4., 12.], tri, 12.99));
            assert!(near_triangle([-3., -4., 12.], tri, 13.));
        }
        // The midpoint is exact even though the edge slope 1/49 is not.
        let edge = [[0.; 3], [49., 1., 0.], [49., 0., 0.]];
        assert!(near_triangle([24.5, 0.5, 0.], edge, 0.));
    }

    #[test]
    fn interior_distance_is_perpendicular_to_the_facet() {
        let tri = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
        assert!(near_triangle([0.25, 0.25, 0.5], tri, 0.));
        assert!(!near_triangle([0.5; 3], tri, 0.28));
        assert!(near_triangle([0.5; 3], tri, 0.29));
    }

    #[test]
    fn a_tiny_offset_above_a_short_edge_does_not_round_to_a_hit() {
        let [a, b, c] = [[0.; 3], [1e-100, 0., 0.], [0., 1e-100, 1e-100]];
        let p = [5e-101, 1e-250, 0.];
        for tri in [[a, b, c], [c, a, b], [c, b, a]] {
            assert!(!near_triangle(p, tri, 0.));
            assert!(near_triangle(p, tri, 1e-250));
        }
    }
}
