use rattle_core::{self as core, Mesh, Solution, V3};
use serde_json::{json, Value};

use crate::{jobs::Job, protocol::Call, short, studies::Snapshot, Failure, Result};

const PAGE_BYTES: usize = 24 * 1024;
#[derive(Clone, Copy)]
enum Field {
    Displacement(Option<usize>),
    Reaction(Option<usize>),
    Stress(usize),
    Principal(usize),
    Strain(usize),
    VonMises,
}

const FIELDS: &[(&str, Field)] = &[
    ("displacement_mm", Field::Displacement(None)),
    ("ux_mm", Field::Displacement(Some(0))),
    ("uy_mm", Field::Displacement(Some(1))),
    ("uz_mm", Field::Displacement(Some(2))),
    ("reaction_n", Field::Reaction(None)),
    ("rx_n", Field::Reaction(Some(0))),
    ("ry_n", Field::Reaction(Some(1))),
    ("rz_n", Field::Reaction(Some(2))),
    ("von_mises_mpa", Field::VonMises),
    ("xx_mpa", Field::Stress(0)),
    ("yy_mpa", Field::Stress(1)),
    ("zz_mpa", Field::Stress(2)),
    ("xy_mpa", Field::Stress(3)),
    ("yz_mpa", Field::Stress(4)),
    ("zx_mpa", Field::Stress(5)),
    ("principal_max_mpa", Field::Principal(0)),
    ("principal_mid_mpa", Field::Principal(1)),
    ("principal_min_mpa", Field::Principal(2)),
    ("strain_xx", Field::Strain(0)),
    ("strain_yy", Field::Strain(1)),
    ("strain_zz", Field::Strain(2)),
    ("gamma_xy", Field::Strain(3)),
    ("gamma_yz", Field::Strain(4)),
    ("gamma_zx", Field::Strain(5)),
];

pub fn fields() -> Vec<&'static str> {
    FIELDS.iter().map(|(name, _)| *name).collect()
}

fn window(args: &Value) -> std::ops::Range<usize> {
    let offset = args["offset"].as_u64().unwrap_or(0) as usize;
    // Solved element rows contain two tensors and the three principal values.
    let default_limit = if args["table"] == "elements" { 6 } else { 8 };
    let limit = args["limit"].as_u64().unwrap_or(default_limit) as usize;
    offset..offset.saturating_add(limit)
}

/// Only materialize the requested window. A byte-limited page can be shorter
/// than limit; always advance by the actual number emitted.
pub fn page(args: &Value, total: usize, mut row: impl FnMut(usize) -> Value) -> Result<Value> {
    let range = window(args);
    let offset = range.start;
    if offset > total {
        return Err(Failure::invalid("offset exceeds total").with("total", total));
    }
    let mut rows = Vec::new();
    let mut bytes = 0;
    for i in offset..total.min(range.end) {
        let item = row(i);
        bytes += item.to_string().len() + 1;
        if bytes > PAGE_BYTES {
            if rows.is_empty() {
                return Err(Failure::new(
                    "row_limit",
                    "A single row exceeds 24 KiB",
                    "Use a file export.",
                ));
            }
            break;
        }
        rows.push(item);
    }
    let next = offset + rows.len();
    Ok(
        json!({"offset":offset,"total":total,"next_offset":(next<total).then_some(next),"rows":rows}),
    )
}

pub fn centroid(mesh: &Mesh, id: usize) -> V3 {
    core::export::element_centroid_mm(mesh, id).expect("validated element ID and connectivity")
}

pub fn tensor([xx, yy, zz, xy, yz, zx]: core::Tensor) -> Value {
    json!({"xx":xx,"yy":yy,"zz":zz,"xy":xy,"yz":yz,"zx":zx})
}

fn strain(job: &Job, stress: core::Tensor) -> core::Tensor {
    let m = &job.snapshot.study.material;
    core::elastic_strain(stress, m.young_mpa, m.poisson)
}

pub fn magnitude([x, y, z]: V3) -> f64 {
    x.hypot(y).hypot(z)
}

// Unfiltered pages use a range, even at the last node of a million-node mesh.
// A face is a union of facets. Deduplicate boundary nodes and owner tets.
struct Selection {
    count: usize,
    ids: Option<Vec<usize>>,
    face: Option<usize>,
}

impl Selection {
    fn id(&self, index: usize) -> usize {
        self.ids.as_ref().map_or(index, |ids| ids[index])
    }

    fn new(snapshot: &Snapshot, solution: &Solution, table: &str, args: &Value) -> Result<Self> {
        let mesh = &snapshot.model.mesh;
        let boundary = snapshot.boundary.as_ref().unwrap();
        let size = match table {
            "elements" => mesh.tets.len(),
            "facets" => mesh.facets.len(),
            "warnings" => solution.summary.warnings.len(),
            _ => mesh.nodes.len(),
        };
        let face = args["face"]
            .as_str()
            .map(|name| {
                mesh.face_index(name)
                    .map_err(|error| Failure::invalid(error.to_string()))
            })
            .transpose()?;
        let mut ids = if let Some(face) = face {
            let facets = mesh
                .facets
                .iter()
                .enumerate()
                .filter(|(_, f)| f.face as usize == face);
            Some(match table {
                "warnings" => return Err(Failure::invalid("Warnings cannot be filtered by face")),
                "elements" => {
                    // Store only surface owners, even on a mesh with millions of interior tets.
                    let mut owners = Vec::with_capacity(mesh.faces[face].triangles);
                    owners.extend(facets.map(|(_, f)| f.owner as usize));
                    owners.sort_unstable();
                    owners.dedup();
                    owners
                }
                "facets" => facets.map(|(i, _)| i).collect(),
                _ => {
                    let mut include = vec![false; size];
                    for (_, facet) in facets {
                        for n in facet.nodes {
                            include[n as usize] = true;
                        }
                    }
                    include
                        .iter()
                        .enumerate()
                        .filter_map(|(i, &yes)| yes.then_some(i))
                        .collect()
                }
            })
        } else {
            None
        };
        if table == "reactions" {
            let fixed = |i: usize| boundary.fixed[i].iter().any(|&axis| axis);
            if let Some(ids) = &mut ids {
                ids.retain(|&i| fixed(i));
            } else {
                ids = Some((0..size).filter(|&i| fixed(i)).collect());
            }
        }
        if let Some(requested) = args["ids"].as_array() {
            let mut exact: Vec<_> = requested
                .iter()
                .map(|i| i.as_u64().unwrap() as usize)
                .collect();
            for &id in &exact {
                if id >= size
                    || ids
                        .as_ref()
                        .is_some_and(|ids| ids.binary_search(&id).is_err())
                {
                    return Err(
                        Failure::invalid("ID is not in this table or face selection")
                            .with("id", id),
                    );
                }
            }
            exact.sort_unstable();
            exact.dedup();
            ids = Some(exact);
        }
        Ok(Self {
            count: ids.as_ref().map_or(size, Vec::len),
            ids,
            face,
        })
    }
}

/// Keep setup previews and solved tables on the same indexing and geometry.
pub fn mesh_row(snapshot: &Snapshot, table: &str, id: usize) -> Value {
    let mesh = &snapshot.model.mesh;
    match table {
        "nodes" | "reactions" => {
            let mut row = json!({"id":id,"xyz_mm":mesh.nodes[id]});
            if let Some(bc) = &snapshot.boundary {
                row["fixed"] = json!(bc.fixed[id]);
                row["applied_n"] = json!(bc.forces[id]);
            }
            row
        }
        "elements" => json!({"id":id,"node_ids":mesh.tets[id],"centroid_mm":centroid(mesh,id)}),
        "facets" => {
            let facet = mesh.facets[id];
            json!({"id":id,"face_id":mesh.faces[facet.face as usize].id,
                "node_ids":facet.nodes,"owner_element_id":facet.owner})
        }
        _ => unreachable!(),
    }
}

pub fn rows(job: &Job, args: &Value, call: &Call) -> Result<Value> {
    let solution = job.solution()?;
    let table = args["table"].as_str().unwrap();
    let solved_row = |id: usize| {
        if table == "warnings" {
            let warning = &solution.summary.warnings[id];
            return json!({"id":id,"message":short(warning,4096),"truncated":warning.len()>4096});
        }
        let mut row = mesh_row(&job.snapshot, table, id);
        match table {
            "nodes" | "reactions" => {
                row["displacement_mm"] = json!(solution.displacement[id]);
                row["displacement_magnitude_mm"] = json!(magnitude(solution.displacement[id]));
                row["reaction_n"] = json!(solution.reactions[id]);
            }
            "elements" => {
                let stress = solution.stress[id];
                row["stress_mpa"] = tensor(stress);
                row["von_mises_mpa"] = json!(core::von_mises(stress));
                row["principal_mpa"] = json!(core::principal_stresses(stress));
                row["engineering_strain"] = tensor(strain(job, stress));
            }
            _ => (),
        }
        row
    };
    let mut data = if let Some(point) = args.get("point_mm") {
        if table != "elements" || args.get("face").is_some() || args.get("ids").is_some() {
            return Err(Failure::invalid(
                "Use point_mm only with table elements and omit face and ids",
            )
            .with("field", "arguments.point_mm"));
        }
        let mesh = &job.snapshot.model.mesh;
        let p: V3 = serde_json::from_value(point.clone())?;
        // Count all owners in mesh order, retaining only this page's weights.
        let range = window(args);
        let mut owners = Vec::new();
        let mut total = 0;
        for (id, &tet) in mesh.tets.iter().enumerate() {
            if id % 4096 == 0 {
                call.check()?;
            }
            if let Some(weights) = core::mesh::tet_point_weights(mesh.vertices(tet), p) {
                if range.contains(&total) {
                    owners.push((id, weights));
                }
                total += 1;
            }
        }
        let mut data = page(args, total, |i| {
            let (id, weights) = owners[i - range.start];
            let mut row = solved_row(id);
            let displacement: V3 = std::array::from_fn(|k| {
                mesh.tets[id]
                    .into_iter()
                    .zip(weights)
                    .map(|(n, w)| solution.displacement[n as usize][k] * w)
                    .sum()
            });
            row["barycentric_weights"] = json!(weights);
            row["point_displacement_mm"] = json!(displacement);
            row
        })?;
        data["point_mm"] = point.clone();
        data
    } else {
        let selection = Selection::new(&job.snapshot, &solution, table, args)?;
        page(args, selection.count, |i| solved_row(selection.id(i)))?
    };
    job.identify(&mut data);
    data["table"] = json!(table);
    if let Some(face) = args.get("face") {
        data["face"] = face.clone();
    }
    Ok(data)
}

pub fn probe(job: &Job, args: &Value, call: &Call) -> Result<Value> {
    let solution = job.solution()?;
    let mesh = &job.snapshot.model.mesh;
    let field = args["field"].as_str().unwrap();
    let (_, component) = FIELDS.iter().find(|(name, _)| *name == field).unwrap();
    let table = match component {
        Field::Displacement(_) => "nodes",
        Field::Reaction(_) => "reactions",
        Field::Stress(_) | Field::Principal(_) | Field::Strain(_) | Field::VonMises => "elements",
    };
    let include_means = args["include_means"] == true;
    if include_means && table == "reactions" {
        return Err(Failure::invalid(
            "Reactions are nodal forces. Omit include_means for their resultant_n or probe displacement_mm for geometric means.",
        )
        .with("field", "arguments.include_means"));
    }
    let selection = Selection::new(&job.snapshot, &solution, table, args)?;
    if selection.count == 0 {
        return Err(Failure::new(
            "empty_selection",
            "No matching values",
            "Check the face ID and whether it has any restrained nodes.",
        ));
    }
    let mut min = (f64::INFINITY, 0);
    let mut max = (f64::NEG_INFINITY, 0);
    let mut resultant = [0.; 3];
    for i in 0..selection.count {
        if i % 4096 == 0 {
            call.check()?;
        }
        let id = selection.id(i);
        let value = match *component {
            Field::Displacement(axis) => {
                let u = solution.displacement[id];
                axis.map_or_else(|| magnitude(u), |a| u[a])
            }
            Field::Reaction(axis) => {
                let r = solution.reactions[id];
                for k in 0..3 {
                    resultant[k] += r[k];
                }
                axis.map_or_else(|| magnitude(r), |a| r[a])
            }
            Field::Stress(axis) => solution.stress[id][axis],
            Field::Principal(axis) => core::principal_stresses(solution.stress[id])[axis],
            Field::Strain(axis) => strain(job, solution.stress[id])[axis],
            Field::VonMises => core::von_mises(solution.stress[id]),
        };
        if value < min.0 {
            min = (value, id);
        }
        if value > max.0 {
            max = (value, id);
        }
    }
    let point = |(value, id)| {
        json!({"value":value,"id":id,"xyz_mm":
        if table=="elements" {centroid(mesh,id)} else {mesh.nodes[id]}})
    };
    let mut data = json!({"field":field,"table":table,"count":selection.count,"min":point(min),"max":point(max)});
    if table == "reactions" {
        data["resultant_n"] = json!(resultant);
    }
    if include_means {
        call.check()?;
        let invalid_means = |message: &str| {
            Failure::new("invalid_means", message, "Check geometry, loads and units.")
        };
        let means = core::field_means(
            mesh,
            &solution.displacement,
            &solution.stress,
            selection.face,
        )
        .map_err(|error| invalid_means(&error.to_string()))?;
        // The solved material is homogeneous and linear, so its compliance
        // maps the mean stress directly to the mean engineering strain.
        let mean_strain = strain(job, means.mean_stress_mpa);
        if !mean_strain.iter().all(|v| v.is_finite()) {
            return Err(invalid_means("mean strain is out of range"));
        }
        let measure = if selection.face.is_some() {
            "area_mm2"
        } else {
            "volume_mm3"
        };
        data[measure] = json!(means.measure);
        data["mean_displacement_mm"] = json!(means.mean_displacement_mm);
        data["mean_stress_mpa"] = tensor(means.mean_stress_mpa);
        data["mean_strain"] = tensor(mean_strain);
        data["mean_von_mises_mpa"] = json!(means.mean_von_mises_mpa);
    }
    if let Some(face) = args.get("face") {
        data["face"] = face.clone();
    }
    job.identify(&mut data);
    Ok(data)
}
