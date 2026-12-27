use rattle_core::{Face, Mesh, V3};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{results, studies::Snapshot, Failure, Result};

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
    fn matches(&self, face: &Face) -> bool {
        let tol = self.tolerance_mm.unwrap_or(1e-6);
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
    }
}

fn matching(mesh: &Mesh, args: &Value) -> Result<Vec<usize>> {
    let filter: Filter = serde_json::from_value(args.clone())?;
    if matches!((filter.min_area_mm2,filter.max_area_mm2),(Some(a),Some(b)) if a>b) {
        return Err(Failure::invalid("min_area_mm2 exceeds max_area_mm2"));
    }
    let indices: Vec<_> = mesh
        .faces
        .iter()
        .enumerate()
        .filter_map(|(i, f)| filter.matches(f).then_some(i))
        .collect();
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

pub fn list(snapshot: &Snapshot, args: &Value) -> Result<Value> {
    let mesh = &snapshot.model.mesh;
    let matches = matching(mesh, args)?;
    let mut result = results::page(args, matches.len(), |i| {
        let index = matches[i];
        let mut face = json!(mesh.faces[index]);
        face["face_index"] = index.into();
        face["point_mm"] = json!(mesh.nodes[snapshot.model.points[index] as usize]);
        face
    })?;
    snapshot.identify(&mut result);
    Ok(result)
}
