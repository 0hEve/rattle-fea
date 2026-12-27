mod common;

use base64::{engine::general_purpose::STANDARD, Engine};
use common::{meta, Client};
use serde_json::{json, Value};
use std::{io::Cursor, path::Path};

struct Image {
    data: Value,
    rgb: Vec<u8>,
    width: usize,
    height: usize,
}

impl Image {
    fn pixel(&self, x: usize, y: usize) -> [u8; 3] {
        let start = 3 * (y * self.width + x);
        self.rgb[start..start + 3].try_into().unwrap()
    }
}

fn view(c: &mut Client, args: Value) -> Image {
    let reply = c.rpc(
        "tools/call",
        json!({"_meta":meta(),"name":"view","arguments":args}),
    );
    let result = &reply["result"];
    let data = &result["structuredContent"];
    assert_eq!(result["isError"], false, "{data}");
    assert_eq!(result["resultType"], "complete");
    let blocks = result["content"].as_array().unwrap();
    assert_eq!(blocks.len(), 2);
    assert_eq!(blocks[0]["type"], "text");
    let text = blocks[0]["text"].as_str().unwrap();
    assert!(text.len() < 1024);
    assert_eq!(serde_json::from_str::<Value>(text).unwrap(), *data);
    assert_eq!(blocks[1]["type"], "image");
    assert_eq!(blocks[1]["mimeType"], "image/png");
    let bytes = STANDARD
        .decode(blocks[1]["data"].as_str().unwrap())
        .unwrap();
    assert!(bytes.len() <= 512 * 1024);
    let mut reader = png::Decoder::new(Cursor::new(bytes)).read_info().unwrap();
    let mut rgb = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut rgb).unwrap();
    assert_eq!(info.color_type, png::ColorType::Rgb);
    assert_eq!(info.bit_depth, png::BitDepth::Eight);
    assert_eq!(data["width_px"], info.width);
    assert_eq!(data["height_px"], info.height);
    assert!(info.width <= 800 && info.height <= 704);
    Image {
        data: data.clone(),
        rgb,
        width: info.width as usize,
        height: info.height as usize,
    }
}

fn cut(c: &mut Client, job: &Value, axis: &str, at: f64) -> (Image, Value) {
    let plane = json!({"axis":axis,"at_mm":at});
    let numeric = c.ok("section", json!({"job_id":job,"axis":axis,"at_mm":at}));
    let image = view(c, json!({"job_id":job,"section":plane}));
    let data = &image.data;
    assert_eq!(data["section"], plane);
    for key in [
        "job_id",
        "study_id",
        "revision",
        "area_mm2",
        "element_count",
    ] {
        assert_eq!(data[key], numeric[key], "{key}");
    }
    assert_eq!(data["facets"], numeric["triangle_count"]);
    assert_eq!(data["deformation_scale"], 0.);
    assert_eq!(data["field"], "von_mises_mpa");
    assert_eq!(data["unit"], "MPa");
    let peak = &numeric["max"]["von_mises_mpa"];
    assert_eq!(
        data["range"],
        json!([numeric["min"]["von_mises_mpa"], peak])
    );
    assert_eq!(data["legend_range"], json!([0., peak]));
    (image, numeric)
}

#[test]
fn selection_uses_depth_and_the_current_revision_without_writing_files() {
    let dir = tempfile::tempdir().unwrap();
    let mut c = Client::spawn(&[dir.path()]);
    let s = c.ok("study_open", json!({"preset":"blank"}));
    let id = &s["study_id"];
    let args = json!({"study_id":id,"expected_revision":1});
    let solid = view(&mut c, args.clone());
    assert_eq!(solid.data["field"], "geometry");
    assert_eq!(solid.data["direction"], "iso");
    assert_eq!(solid.data["facets"], s["mesh"]["triangles"]);
    assert!(solid.data.get("job_id").is_none());
    for (direction, visible) in [("z+", true), ("z-", false)] {
        let v = view(
            &mut c,
            json!({"study_id":id,"expected_revision":1,"face":"z+","direction":direction}),
        );
        assert_eq!(v.data["face"], "z+");
        assert_eq!(v.data["face_visible"], visible);
        let [r, g, b] = v.pixel(v.width / 2, v.height / 2);
        assert_eq!(r > g && g > b, visible);
        assert_ne!(v.pixel(v.width / 2, v.height / 2), v.pixel(0, 0));
    }
    c.error(
        "view",
        json!({"study_id":id,"expected_revision":1,"face":"missing"}),
        "invalid_input",
    );
    c.error(
        "view",
        json!({"study_id":id,"expected_revision":2}),
        "revision_conflict",
    );
    c.ok("study_close", args.clone());
    c.error("view", args, "unknown_study");
    assert_eq!(dir.path().read_dir().unwrap().count(), 0);
}

#[test]
fn job_colors_and_displaced_positions_stay_on_the_solved_mesh() {
    let dir = tempfile::tempdir().unwrap();
    let mut c = Client::spawn(&[dir.path()]);
    let run = c.ok(
        "study_open",
        json!({"preset":"axial_bar","solve":true,"wait_ms":1000}),
    );
    let job = &run["job_id"];
    let study = &run["study_id"];
    let mut state = run.clone();
    while state["state"] == "running" {
        state = c.ok("job", json!({"job_id":job,"wait_ms":1000}));
    }
    assert_eq!(state["state"], "succeeded");
    let edited = c.ok(
        "study_edit",
        json!({"study_id":study,"expected_revision":1,"mesh":{"divisions":[1,1,1]}}),
    );
    assert_ne!(edited["mesh"]["triangles"], run["mesh"]["triangles"]);
    for (field, unit, scale) in [
        ("displacement_mm", "mm", 20000),
        ("von_mises_mpa", "MPa", 0),
    ] {
        let v = view(
            &mut c,
            json!({"job_id":job,"field":field,"direction":"y-","deformation_scale":scale}),
        );
        assert_eq!(v.data["study_id"], *study);
        assert_eq!(v.data["job_id"], *job);
        assert_eq!(v.data["revision"], 1);
        assert_eq!(v.data["facets"], run["mesh"]["triangles"]);
        assert_eq!(v.data["unit"], unit);
        assert_eq!(v.data["deformation_scale"].as_f64(), Some(scale as f64));
        let probe = c.ok("probe", json!({"job_id":job,"field":field}));
        assert_eq!(
            v.data["range"],
            json!([probe["min"]["value"], probe["max"]["value"]])
        );
        let y = v.height / 2 - 16;
        let [r, g, b] = v.pixel(v.width / 2, y);
        if field == "displacement_mm" {
            // 100 mm + 20,000 times 0.005 mm. Interpolate within each face triangle.
            assert!((728. * v.data["mm_per_pixel"].as_f64().unwrap() - 200.).abs() < 1e-4);
            assert!(g > r && g > b);
            assert_ne!(v.pixel(120, y), v.pixel(135, y));
            assert!(v.pixel(50, y)[2] > 140 && v.pixel(750, y)[0] > 180);
        } else {
            // Almost uniform stress must not map solver roundoff to a rainbow.
            assert_eq!(v.data["legend_range"][0], 0.);
            assert!(r > g && r > b);
            assert_eq!(v.pixel(50, y), v.pixel(750, y));
        }
    }
    // The original bar has 24 intersected tets here. The remesh has six.
    let (slice, _) = cut(&mut c, job, "x", 52.);
    let data = &slice.data;
    assert_eq!(data["revision"], 1);
    assert_eq!(data["element_count"], 24);
    assert_eq!(data["facets"], 32);
    assert_eq!(data["area_mm2"], 100.);
    assert_eq!(data["center_mm"], json!([52., 5., 5.]));
    assert_eq!(data["center_px"], json!([400., 336.]));
    assert!((544. * data["mm_per_pixel"].as_f64().unwrap() - 10.).abs() < 1e-10);
    assert!((data["legend_range"][1].as_f64().unwrap() - 10.).abs() < 1e-6);
    // No false gradients, triangle outlines or cracks across the 10 MPa bar.
    for y in 65..607 {
        for x in 129..671 {
            assert_eq!(slice.pixel(x, y), [203, 48, 47]);
        }
    }
    let err = c.error(
        "view",
        json!({"job_id":job,"section":{"axis":"y","at_mm":11}}),
        "invalid_section",
    );
    assert_eq!(err["axis"], "y");
    assert_eq!(err["range_mm"], json!([0., 10.]));
    c.ok(
        "study_close",
        json!({"study_id":study,"expected_revision":2}),
    );
    c.error(
        "view",
        json!({"job_id":job,"field":"displacement_mm"}),
        "unknown_job",
    );
    c.error(
        "view",
        json!({"job_id":job,"section":{"axis":"x","at_mm":50}}),
        "unknown_job",
    );
    assert_eq!(dir.path().read_dir().unwrap().count(), 0);
}

#[test]
fn section_pixels_match_world_space_extrema_on_all_three_axes() {
    let dir = tempfile::tempdir().unwrap();
    let mut c = Client::spawn(&[dir.path()]);
    let run = c.ok(
        "study_open",
        json!({"preset":"cantilever","mesh":{"divisions":[1,1,1]},"solve":true,"wait_ms":1000}),
    );
    for (axis, at, direction, right, up) in [
        ("x", 40., "x+", 1, 2),
        ("y", 5., "y-", 0, 2),
        ("z", 5., "z+", 0, 1),
    ] {
        let (image, numeric) = cut(&mut c, &run["job_id"], axis, at);
        let d = &image.data;
        assert_eq!(d["direction"], direction);
        let sample = |point: &Value| {
            let offset = |i: usize| {
                (point["xyz_mm"][i].as_f64().unwrap() - d["center_mm"][i].as_f64().unwrap())
                    / d["mm_per_pixel"].as_f64().unwrap()
            };
            let x = d["center_px"][0].as_f64().unwrap() + offset(right);
            let y = d["center_px"][1].as_f64().unwrap() - offset(up);
            image.pixel(x as usize, y as usize)
        };
        assert_eq!(sample(&numeric["max"]), [203, 48, 47]);
        let [red, _, blue] = sample(&numeric["min"]);
        assert!(red < 80 && blue > 140);
    }
}

#[test]
fn each_face_triangle_uses_its_own_tetrahedrons_constant_stress() {
    let dir = tempfile::tempdir().unwrap();
    let mut c = Client::spawn(&[dir.path()]);
    let run = c.ok(
        "study_open",
        json!({"preset":"cantilever","mesh":{"divisions":[1,1,1]},"solve":true,"wait_ms":1000}),
    );
    let job = &run["job_id"];
    let v = view(
        &mut c,
        json!({"job_id":job,"direction":"y-","field":"von_mises_mpa"}),
    );
    // On the front of a single cell, the upper-left tet carries much more
    // stress than its lower-right neighbor. The colors meet at the diagonal.
    let y = v.height / 2 - 16;
    let red = v.pixel(200, y);
    let blue = v.pixel(600, y);
    assert!(red[0] > 170 && red[2] < 80);
    assert!(blue[0] < 80 && blue[2] > 140);
    assert_eq!(v.pixel(400, y - 10), red);
    assert_eq!(v.pixel(400, y + 10), blue);
}

#[test]
fn reject_ambiguous_sources_expensive_options_and_edge_on_views() {
    let dir = tempfile::tempdir().unwrap();
    let mut c = Client::spawn(&[dir.path()]);
    let plane = json!({"axis":"z","at_mm":0});
    for args in [
        json!({}),
        json!({"study_id":"s"}),
        json!({"job_id":"j"}),
        json!({"study_id":"s","expected_revision":1,"deformation_scale":0}),
        json!({"job_id":"j","field":"von_mises_mpa","face":"x+"}),
        json!({"job_id":"j","field":"von_mises_mpa","expected_revision":1}),
        json!({"job_id":"j","field":"von_mises_mpa","study_id":"s","expected_revision":1}),
        json!({"job_id":"j","field":"displacement_mm","deformation_scale":-1}),
        json!({"job_id":"j","field":"displacement_mm","deformation_scale":1e300}),
        json!({"job_id":"j","field":"ux_mm"}),
        json!({"study_id":"s","expected_revision":1,"direction":"unknown"}),
        json!({"study_id":"s","expected_revision":1,"width":100000}),
        json!({"study_id":"s","expected_revision":1,"path":"image.png"}),
        json!({"study_id":"s","expected_revision":1,"section":plane}),
        json!({"section":plane}),
        json!({"job_id":"j","section":plane,"study_id":"s"}),
        json!({"job_id":"j","section":plane,"expected_revision":1}),
        json!({"job_id":"j","section":plane,"face":"x+"}),
        json!({"job_id":"j","section":plane,"field":"displacement_mm"}),
        json!({"job_id":"j","section":plane,"direction":"iso"}),
        json!({"job_id":"j","section":plane,"deformation_scale":1}),
        json!({"job_id":"j","section":{"axis":"x"}}),
        json!({"job_id":"j","section":{"at_mm":0}}),
        json!({"job_id":"j","section":{"axis":"w","at_mm":0}}),
        json!({"job_id":"j","section":{"axis":"z","at_mm":"0"}}),
        json!({"job_id":"j","section":{"axis":"z","at_mm":0,"path":"image.png"}}),
    ] {
        c.error("view", args, "invalid_input");
    }
    let thin = c.ok(
        "study_open",
        json!({"geometry":{"kind":"block","size_mm":[100,1e-8,25]}}),
    );
    c.error(
        "view",
        json!({"study_id":thin["study_id"],"expected_revision":1,"direction":"z+"}),
        "invalid_view",
    );
    view(
        &mut c,
        json!({"study_id":thin["study_id"],"expected_revision":1,"direction":"y-"}),
    );
}

#[test]
#[ignore = "requires Gmsh with OpenCASCADE and HXT"]
fn section_exposes_a_bore_hidden_by_the_solid_end_face() {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut c = Client::spawn(&[&examples]);
    let mut run = c.ok(
        "study_open",
        json!({"study_path":"plate.json","solve":true}),
    );
    while run["state"] == "running" {
        run = c.ok("job", json!({"job_id":run["job_id"],"wait_ms":1000}));
    }
    let job = &run["job_id"];
    let outside = view(
        &mut c,
        json!({"job_id":job,"field":"von_mises_mpa","direction":"x+"}),
    );
    let (slice, _) = cut(&mut c, job, "x", 20.);
    assert!((slice.data["area_mm2"].as_f64().unwrap() - 96.).abs() < 1.);
    let bore = c.ok(
        "results",
        json!({"job_id":job,"table":"elements","point_mm":slice.data["center_mm"]}),
    );
    assert_eq!(bore["total"], 0);
    let (x, y) = (slice.width / 2, slice.height / 2 - 16);
    let background = slice.pixel(0, 0);
    assert_ne!(outside.pixel(x, y), background);
    assert_ne!(slice.pixel(x - 180, y), background);
    assert_ne!(slice.pixel(x + 180, y), background);
    // Both strips stop at the bore, leaving an 8 mm gap through the full depth.
    for row in y - 80..y + 80 {
        assert_eq!(slice.pixel(x, row), background);
    }
    let (plan, _) = cut(&mut c, job, "z", 3.);
    let y = plan.height / 2 - 16;
    assert_eq!(plan.pixel(x, y), background);
    assert_ne!(plan.pixel(x, y + 100), background);
}

#[test]
#[ignore = "requires Gmsh with OpenCASCADE and HXT"]
fn top_view_preserves_the_drilled_plates_through_hole() {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples")
        .canonicalize()
        .unwrap();
    let mut c = Client::spawn(&[&examples]);
    let s = c.ok("study_open", json!({"study_path":"plate.json"}));
    let v = view(
        &mut c,
        json!({"study_id":s["study_id"],"expected_revision":1,"direction":"z+"}),
    );
    let (x, y) = (v.width / 2, v.height / 2 - 16);
    assert_eq!(v.pixel(x, y), v.pixel(0, 0));
    assert_ne!(v.pixel(x + 100, y), v.pixel(0, 0));
}
