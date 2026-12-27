//! Keep the small closed set of wire types in one place. The same definitions
//! drive tools/list and input checks. rattle-core validates engineering semantics.
use std::sync::OnceLock;

use serde_json::{json, Value};

use crate::{Failure, Result};

pub const PAGE_LIMIT: usize = 128;
pub const MAX_SELECTIONS: usize = 256;
pub const MAX_SELECTORS: usize = 16;
pub const MAX_WAIT_MS: u64 = 1000;

fn object(properties: Value, required: &[&str]) -> Value {
    json!({"type":"object","properties":properties,"required":required,"additionalProperties":false})
}

fn extend(mut object: Value, more: &Value) -> Value {
    object
        .as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    object
}

fn text(max: usize) -> Value {
    json!({"type":"string","minLength":1,"maxLength":max})
}

fn integer(min: u64, max: u64) -> Value {
    json!({"type":"integer","minimum":min,"maximum":max})
}

fn array(item: Value, min: usize, max: usize) -> Value {
    json!({"type":"array","minItems":min,"maxItems":max,"items":item})
}

fn choice(values: &[&str]) -> Value {
    json!({"type":"string","enum":values})
}

fn plane() -> Value {
    object(
        json!({"axis":choice(&["x","y","z"]),"at_mm":{"type":"number"}}),
        &["axis", "at_mm"],
    )
}

fn nullable(value: Value) -> Value {
    json!({"anyOf":[value,{"type":"null"}]})
}

fn variant(kind: &str, fields: Value, required: &[&str]) -> Value {
    let mut keys = required.to_vec();
    keys.push("kind");
    object(extend(fields, &json!({"kind":choice(&[kind])})), &keys)
}

fn output(name: &str, required: &[&str]) -> Value {
    let mut fields = json!({"error":{"type":"object","required":["code","message","hint"],
        "properties":{"code":{"type":"string"},"message":{"type":"string"},"hint":{"type":"string"}}}});
    if name == "job" {
        let sample = object(
            json!({
                "iteration":{"type":"integer","minimum":0},
                "elapsed_ms":{"type":"number","minimum":0,"description":"Milliseconds since the solve worker started."},
                "relative_residual":{"type":"number","minimum":0}
            }),
            &["iteration", "elapsed_ms", "relative_residual"],
        );
        for (key, schema) in [
            ("trace", array(sample, 0, crate::jobs::MAX_TRACE_SAMPLES)),
            ("trace_downsampled", json!({"type":"boolean"})),
        ] {
            fields[key] = schema.clone();
            fields["error"]["properties"][key] = schema;
        }
    }
    let mut keys = required.to_vec();
    if matches!(name, "study_open" | "study_inspect" | "study_edit") {
        keys.extend([
            "ready",
            "geometry",
            "material",
            "mesh_settings",
            "solver",
            "face_count",
            "constraint_count",
            "load_count",
            "applied_n",
            "warning_count",
            "warnings",
            "warnings_truncated",
        ]);
    }
    if matches!(name, "study_open" | "study_edit") {
        fields["resolved_faces"] = array(
            object(json!({"field":text(32),"id":text(128)}), &["field", "id"]),
            1,
            MAX_SELECTORS,
        );
        if name == "study_open" {
            fields["error"]["properties"]["resolved_faces"] = fields["resolved_faces"].clone();
        }
    }
    if matches!(name, "solve" | "job" | "study_open") {
        keys.extend([
            "job_id",
            "state",
            "iteration",
            "relative_residual",
            "summary",
        ]);
    }
    if matches!(name, "faces" | "results" | "study_inspect") {
        keys.extend(["offset", "next_offset", "total", "rows"]);
    }
    match name {
        "materials" => keys.push("default"),
        "study_inspect" => keys.extend(["section", "constraints", "loads"]),
        "study_edit" => keys.extend(["dry_run", "changed"]),
        "probe" => keys.extend([
            "study_id",
            "field",
            "face",
            "table",
            "count",
            "resultant_n",
            "area_mm2",
            "volume_mm3",
            "mean_displacement_mm",
            "mean_stress_mpa",
            "mean_strain",
            "mean_von_mises_mpa",
        ]),
        "results" => keys.extend(["study_id", "table", "face", "point_mm"]),
        "view" => keys.extend([
            "job_id",
            "face",
            "face_visible",
            "unit",
            "range",
            "legend_range",
            "section",
            "area_mm2",
            "element_count",
            "center_mm",
            "center_px",
        ]),
        "write" => keys.extend(["study_id", "revision", "job_id"]),
        _ => (),
    }
    for key in keys {
        fields[key] = match key {
            "revision" | "total" | "bytes" | "count" | "offset" | "iteration" | "face_count"
            | "constraint_count" | "load_count" | "warning_count" | "element_count"
            | "triangle_count" | "width_px" | "height_px" | "facets" => {
                json!({"type":"integer","minimum":0})
            }
            "axis" => choice(&["x", "y", "z"]),
            "section" if name == "view" => plane(),
            "area_mm2" | "volume_mm3" if name == "probe" => {
                json!({"type":"number","exclusiveMinimum":0})
            }
            "mean_displacement_mm" | "point_mm" => array(json!({"type":"number"}), 3, 3),
            "mean_stress_mpa" | "mean_strain" => {
                let components = ["xx", "yy", "zz", "xy", "yz", "zx"];
                let properties = components.map(|key| (key, json!({"type":"number"})));
                object(Value::from_iter(properties), &components)
            }
            "at_mm" | "area_mm2" | "mean_von_mises_mpa" => json!({"type":"number"}),
            "min" | "max" if name == "section" => object(
                json!({"element_id":{"type":"integer","minimum":0}, "von_mises_mpa":{"type":"number"},
                    "xyz_mm":array(json!({"type":"number"}),3,3)}),
                &["element_id", "xyz_mm", "von_mises_mpa"],
            ),
            "positive_side_nodal_n" | "resultant_minus_nodal_n" if name == "section" => {
                array(json!({"type":"number"}), 3, 3)
            }
            "rows" | "materials" | "constraints" | "loads" | "warnings" => json!({"type":"array"}),
            "mesh" | "min" | "max" | "material" | "summary" | "mesh_settings" | "solver"
            | "geometry" => json!({"type":"object"}),
            "closed" | "dry_run" | "changed" | "ready" | "warnings_truncated" | "face_visible" => {
                json!({"type":"boolean"})
            }
            "state" => choice(&["running", "cancelling", "succeeded", "cancelled"]),
            "applied_n" => json!({"type":["array","null"]}),
            "resultant_n" | "normal" | "center_mm" => array(json!({"type":"number"}), 3, 3),
            "range" | "legend_range" | "center_px" => array(json!({"type":"number"}), 2, 2),
            "deformation_scale" | "mm_per_pixel" => json!({"type":"number","minimum":0}),
            "relative_residual" => json!({"type":["number","null"]}),
            "next_offset" => json!({"type":["integer","null"]}),
            _ => json!({"type":"string"}),
        };
    }
    json!({"type":"object","properties":fields,"additionalProperties":false,
        "oneOf":[{"required":required},{"required":["error"]}]})
}

fn tool(name: &str, description: &str, input: Value, keys: &[&str], read: bool) -> Value {
    json!({"name":name,"description":description,"inputSchema":input,
        "outputSchema":output(name,keys),
        "annotations":{"readOnlyHint":read, "openWorldHint":false,
                        "destructiveHint":matches!(name, "study_edit" | "study_close" | "job" | "write")}})
}

// Some clients display unions and fixed-length arrays as "unknown". Keep a
// copyable example in each top-level description, even with no schema viewer.
fn study_help(action: &str, first_fields: &str) -> String {
    let setup = r#""material":"Aluminium 6061-T6",
"constraints":[{"face":"x-","lock":[true,true,true]}],
"loads":[{"kind":"force","face":{"point_mm":[100,5,5],"normal":[1,0,0]},"total_n":[1000,0,0]},
         {"kind":"pressure","face":"y+","mpa":0.1},
         {"kind":"gravity","acceleration_m_s2":[0,0,-9.81]}],
"expect_faces":[{"point_mm":[0,5,5],"expect_count":1}]"#;
    format!(
        "{action}\n\
         Use an exact name from materials or a full object. Set face to a string ID or a faces filter \
         matching exactly one face on the mesh. Filters (max {MAX_SELECTORS} per call) return IDs in \
         resolved_faces. Put expect_count in expect_faces. Locks follow XYZ. Force is total N per face. \
         Positive pressure acts inward (MPa). Gravity uses m/s². CAD size_mm and min_size_mm \
         set spacing targets. Read mesh.min_edge_mm and mesh.max_edge_mm for actual lengths.\n\
         {{{first_fields},\n{setup}}}"
    )
}

pub fn tools() -> &'static [Value] {
    static TOOLS: OnceLock<Vec<Value>> = OnceLock::new();
    TOOLS.get_or_init(definitions)
}

fn definitions() -> Vec<Value> {
    let number = json!({"type":"number"});
    let positive = json!({"type":"number","exclusiveMinimum":0});
    let boolean = json!({"type":"boolean"});
    let unit = json!({"type":"number","minimum":0});
    let vec3 = array(number.clone(), 3, 3);
    let id = text(128);
    let path = text(4096);
    let count = integer(0, u32::MAX as u64);
    let study = json!({"study_id":id,"expected_revision":integer(1,u32::MAX as u64)});
    let require_revision = &["study_id", "expected_revision"];
    let page = json!({"offset":count,"limit":integer(1,PAGE_LIMIT as u64)});
    let wait = json!({"wait_ms":integer(0,MAX_WAIT_MS),"request_key":id});
    let geometry = json!({"oneOf":[
        variant("block", json!({"size_mm":array(positive.clone(),3,3)}),&["size_mm"]),
        variant("step", json!({"path":path}), &["path"]),
        variant("stl", json!({"path":path,"scale_to_mm":positive}),&["path","scale_to_mm"])
    ]});
    let length = json!({"type":"number","minimum":1e-9,"maximum":1e9});
    let face_size = object(
        json!({"face":text("step:2147483647".len()),"size_mm":length,"distance_mm":length}),
        &["face", "size_mm", "distance_mm"],
    );
    let mut face_sizes = array(face_size, 0, rattle_core::MAX_FACE_SIZES);
    face_sizes["description"] = json!("Replace local STEP/STL sizes, or clear with []. Use each current face ID once. Set min_size_mm <= size_mm < global size_mm. Spacing returns to the global target at distance_mm. Overlaps use the smallest target. Changing the STL feature angle or split_stl_planes clears inherited sizes.");
    let mesh = object(
        json!({
            "size_mm":positive,"min_size_mm":nullable(positive.clone()),
            "face_sizes":face_sizes,
            "divisions":nullable(array(integer(1,rattle_core::MAX_NODES as u64),3,3)),
            "curvature_samples":integer(0,rattle_core::MAX_NODES as u64),"feature_angle_deg":{"type":"number","exclusiveMinimum":0,"maximum":180},"optimize":boolean,
            "split_stl_planes":{"type":"boolean","default":false,"description":"STL only. Separate flat faces from adjoining fillets. Changing this can renumber faces. Inspect faces again before assigning supports, loads or local sizes."},
            "max_nodes":integer(1,rattle_core::MAX_NODES as u64)
        }),
        &[],
    );
    let material = object(
        json!({"name":id,"young_mpa":positive,"poisson":{"type":"number","exclusiveMinimum":-1,"exclusiveMaximum":0.5},
        "density_kg_m3":positive,"yield_mpa":nullable(positive.clone())}),
        &["name", "young_mpa", "poisson", "density_kg_m3"],
    );
    let mut filter = json!({"id":id,"normal":vec3,"center_mm":vec3,"point_mm":vec3,
        "plane":plane(),
        "min_area_mm2":unit,"max_area_mm2":unit});
    // Tolerances only modify a filter. They cannot select a face on their own.
    let required = filter
        .as_object()
        .unwrap()
        .keys()
        .map(|key| json!({"required":[key]}))
        .collect();
    filter["tolerance_mm"] = unit.clone();
    filter["normal_tolerance"] = unit;
    let mut selector = object(filter.clone(), &[]);
    selector["anyOf"] = Value::Array(required);
    let face = json!({"anyOf":[id,selector],"description":format!(
        "Face ID or faces filter matching exactly one face on the resulting mesh. Up to {MAX_SELECTORS} filters across constraints and loads. See resolved_faces."
    )});
    filter["expect_count"] = count.clone();
    let constraint = object(
        json!({"face":face,"lock":array(boolean.clone(),3,3)}),
        &["face", "lock"],
    );
    let load = json!({"oneOf":[
        variant("force",json!({"face":face,"total_n":vec3}),&["face","total_n"]),
        variant("pressure",json!({"face":face,"mpa":number}),&["face","mpa"]),
        variant("gravity",json!({"acceleration_m_s2":vec3}),&["acceleration_m_s2"])
    ]});
    let setup = json!({
        "material":{"anyOf":[id,material]},"mesh":mesh,
        "solver":object(json!({"relative_tolerance":{"type":"number","minimum":1e-14,"maximum":1e-2},"max_iterations":integer(1,u32::MAX as u64)}),&[]),
        "constraints":array(constraint,0,MAX_SELECTIONS),"loads":array(load,0,MAX_SELECTIONS),
        "expect_faces":array(object(filter.clone(), &["expect_count"]),1,16)
    });
    let open = extend(
        extend(
            json!({"geometry":geometry,"study_path":path,
        "preset":choice(&["cantilever","axial_bar","blank"]),"solve":boolean}),
            &setup,
        ),
        &wait,
    );
    let edit = extend(extend(json!({"dry_run":boolean}), &study), &setup);
    let setup_keys = &["study_id", "revision", "mesh", "ready"];
    let job_keys = &["study_id", "revision", "job_id", "state"];
    vec![
        tool("materials", "List core material presets. Pass an exact name or a complete material in MPa, kg/m³.",
            object(json!({}),&[]), &["materials"], true),
        tool("study_open", &study_help(
            "Mesh a preset (default cantilever), study_path JSON or geometry. STEP uses file units. STL needs scale_to_mm. New geometry has no loads or supports. Only solve:true accepts request_key and wait_ms. Retry timeouts with the same key and inputs.",
            r#""geometry":{"kind":"block","size_mm":[100,10,10]},"solve":true,"request_key":"block-1""#),
            object(open,&[]), setup_keys,false),
        tool("study_inspect","Read the current revision, setup, mesh statistics and applied resultant. Use section to page constraints, loads, warnings, nodes, elements or facets before solving.",
            object(extend(extend(study.clone(),&page), &json!({"section":choice(&["constraints","loads","warnings","nodes","elements","facets"])})),&["study_id"]), setup_keys,true),
        tool("faces","Find face IDs by point_mm (within tolerance_mm of a reference mesh triangle), plane (all vertices), center, area or mean outward normal. Tolerances default to 1e-6. expect_count checks all matches before paging. Rows include a triangle centroid point_mm in mm. For results on the same study revision, use table=elements and ids=[sample_element_id] for the owner's raw stress in MPa or table=facets and ids=[sample_facet_id] for the triangle. Both IDs start at zero.",
            object(extend(extend(study.clone(),&page),&filter),&["study_id"]), &["study_id","revision","total","rows"],true),
        tool("study_edit", &study_help(
            "Atomically patch mesh/solver and replace supplied material, constraints or loads. Use dry_run:true to preview. On conflict, call study_inspect before retrying. For axial_bar, replace STUDY and set expected_revision to the current revision.",
            r#""study_id":"STUDY","expected_revision":1,"dry_run":true"#),
            object(edit,require_revision),setup_keys,false),
        tool("solve","Solve or reuse the pinned revision. Provide a request_key for safe retries. Returns job_id and state. Short wait defaults to 250 ms, 0 returns immediately. Poll job if running.",
            object(extend(study.clone(),&wait),require_revision),job_keys,false),
        tool("job","Poll by exactly one of job_id or request_key. wait_ms defaults to 0. Set cancel:true to request cancellation. Use trace:true to plot relative_residual against elapsed_ms or iteration, even after completion. On solve_failed, see error.trace.",
            object(extend(json!({"job_id":id,"cancel":boolean,
                "trace":{"type":"boolean","default":false,"description":"Return an ordered snapshot. Replace the previous trace on each poll. Long runs retain the first and latest samples and set trace_downsampled."}}),&wait),&[]),job_keys,false),
        tool("results","Page solved nodes (mm, N), raw tet elements (MPa), fixed-node reactions, exterior facets or warnings. Filter by face ID or exact zero-based ids. For elements, use point_mm [x,y,z] instead to get raw stress, strain and signed displacement in every tet containing the undeformed point. Follow next_offset until null (128 rows or 24 KiB per page). Export large ranges.",
            object(extend(json!({"job_id":id,"face":id,"table":choice(&["nodes","elements","reactions","facets","warnings"]),
                "point_mm":array(json!({"type":"number","minimum":-1e75,"maximum":1e75}),3,3),
                "ids":array(count.clone(),1,PAGE_LIMIT)}),&page), &["job_id","table"]), &["job_id","revision","total","rows"],true),
        tool("probe","Scalar min/max, zero-based IDs and locations on the whole job or one face. Face extrema use unique nodes or adjoining tetrahedra. Set include_means for displacement, signed stress, engineering strain and raw von Mises means. Reactions return resultant_n over restrained nodes.",
            object(json!({"job_id":id,"face":id,"field":choice(&crate::results::fields()),
                "include_means":{"type":"boolean","default":false,"description":"Displacement or element probes only. Weight mean_displacement_mm (signed XYZ), mean_stress_mpa, mean_strain (engineering shear) and mean_von_mises_mpa by undeformed face area (area_mm2) or whole volume (volume_mm3)."}}),&["job_id","field"]), &["job_id","revision","min","max"],true),
        tool("section","Cut solved tetrahedra at an undeformed x, y or z coordinate in mm. Returns area (mm²), area-mean and extreme raw von Mises (MPa) and XYZ forces (N). resultant_n integrates traction on the positive normal. For a free-body check, positive_side_nodal_n sums applied forces and reactions at nodes > at_mm (>= at the mesh maximum). resultant_minus_nodal_n is integrated minus nodal. Crossing loads and supports split by node. Coincident faces use the positive side, inward at the upper bound. Look up element_id with results. Check mesh refinement before interpreting forces or peaks.",
            object(json!({"job_id":id,"axis":choice(&["x","y","z"]),"at_mm":number}), &["job_id","axis","at_mm"]),
            &["study_id","revision","job_id","axis","at_mm","normal","area_mm2","element_count","triangle_count","mean_von_mises_mpa","min","max","resultant_n","positive_side_nodal_n","resultant_minus_nodal_n"],true),
        tool("view",r#"Return a PNG. To see inside a solved solid, use {"job_id":"JOB","section":{"axis":"x","at_mm":50}}. The undeformed cut shows raw von Mises stress (MPa) from zero to the cut maximum. Omit face, direction and deformation_scale. For the exterior, use study_id + expected_revision with optional face, or job_id + field with the full solution range. Direction is the camera position (default iso). Deformation scale defaults to 0, 1 is true scale."#,
            object(extend(json!({"face":id,"job_id":id,"section":plane(),"field":choice(&["von_mises_mpa","displacement_mm"]),
                "direction":choice(&["iso","x+","x-","y+","y-","z+","z-"]),
                "deformation_scale":{"type":"number","minimum":0,"maximum":1e6}}),&study), &[]),
            &["study_id","revision","field","direction","deformation_scale","facets","width_px","height_px","mm_per_pixel"],true),
        tool("write","Save core study_json by study_id + expected_revision. Export vtu (ASCII), vtu_binary (raw), nodes_csv or elements_csv by job_id. Both grid formats use .vtu. Requires a workspace path with matching extension. Existing files require overwrite:true.",
            object(extend(json!({"path":path,"format":choice(&["study_json","vtu","vtu_binary","nodes_csv","elements_csv"]),
                "job_id":id,"overwrite":boolean}),&study), &["path","format"]), &["format","path","bytes"],false),
        tool("study_close","Release the study and its jobs after saving. Running jobs must finish or be cancelled first.",
            object(study,require_revision), &["study_id","closed"],false),
    ]
}

// Only the schema keywords emitted above are supported here. No client schemas,
// references, regular expressions or external resources are evaluated.
pub fn validate(schema: &Value, value: &Value) -> Result<()> {
    check(schema, value, "arguments")
}

fn check(s: &Value, v: &Value, path: &str) -> Result<()> {
    let fail = |reason: &str| Failure::invalid(format!("{path}: {reason}")).with("field", path);
    if let Some(variants) = s["oneOf"].as_array() {
        let variant = variants
            .iter()
            .find(|t| t["properties"]["kind"]["enum"][0] == v["kind"])
            .ok_or_else(|| fail("missing or unsupported kind"))?;
        return check(variant, v, path);
    }
    if let Some(variants) = s["anyOf"].as_array().filter(|_| s.get("type").is_none()) {
        let variant = variants
            .iter()
            .find(|schema| match schema["type"].as_str() {
                Some("object") => v.is_object(),
                Some("number") => v.is_number(),
                Some("string") => v.is_string(),
                Some("null") => v.is_null(),
                Some("array") => v.is_array(),
                _ => false,
            })
            .ok_or_else(|| fail("value has the wrong type for this field"))?;
        return check(variant, v, path);
    }
    let ty = s["type"]
        .as_str()
        .ok_or_else(|| fail("unsupported study property"))?;
    let valid = match ty {
        "object" if v.is_object() => {
            // Typed objects use anyOf for presence of at least one selector field.
            if let Some(options) = s["anyOf"].as_array() {
                if !options
                    .iter()
                    .any(|o| v.get(o["required"][0].as_str().unwrap()).is_some())
                {
                    return Err(fail("supply at least one face filter besides tolerances"));
                }
            }
            for key in s["required"].as_array().unwrap() {
                let key = key.as_str().unwrap();
                if v.get(key).is_none() {
                    return Err(fail(&format!("missing field {key}")));
                }
            }
            for (key, value) in v.as_object().unwrap() {
                let schema = s["properties"]
                    .get(key)
                    .ok_or_else(|| fail(&format!("unknown field {}", crate::short(key, 80))))?;
                check(schema, value, &format!("{path}.{key}"))?;
            }
            true
        }
        "array" if v.is_array() => {
            let items = v.as_array().unwrap();
            let min = s["minItems"].as_u64().unwrap() as usize;
            let max = s["maxItems"].as_u64().unwrap() as usize;
            if !(min..=max).contains(&items.len()) {
                return Err(fail(&format!("expected {min}..={max} items")));
            }
            for (index, item) in items.iter().enumerate() {
                check(&s["items"], item, &format!("{path}[{index}]"))?;
            }
            true
        }
        "string" if v.is_string() => {
            if let Some(options) = s["enum"].as_array() {
                if !options.contains(v) {
                    return Err(fail(&format!("choose one of {}", s["enum"])));
                }
            }
            let value = v.as_str().unwrap();
            if value.trim().is_empty()
                || value.chars().any(char::is_control)
                || s["maxLength"]
                    .as_u64()
                    .is_some_and(|max| value.chars().count() > max as usize)
            {
                return Err(fail(
                    "expected bounded, nonblank text without control characters",
                ));
            }
            true
        }
        "integer" => v.as_u64().is_some_and(|n| {
            n >= s["minimum"].as_u64().unwrap() && n <= s["maximum"].as_u64().unwrap()
        }),
        "number" => v.as_f64().is_some_and(|n| {
            n.is_finite()
                && s["minimum"].as_f64().is_none_or(|min| n >= min)
                && s["exclusiveMinimum"].as_f64().is_none_or(|min| n > min)
                && s["maximum"].as_f64().is_none_or(|max| n <= max)
                && s["exclusiveMaximum"].as_f64().is_none_or(|max| n < max)
        }),
        "boolean" => v.is_boolean(),
        "null" => v.is_null(),
        _ => false,
    };
    if !valid {
        return Err(fail(&format!("expected {s}")));
    }
    Ok(())
}

pub fn validate_study(data: &Value) -> Result<()> {
    let open = tools().iter().find(|t| t["name"] == "study_open").unwrap();
    for (field, value) in data.as_object().unwrap() {
        check(&open["inputSchema"]["properties"][field], value, field)?;
    }
    Ok(())
}
