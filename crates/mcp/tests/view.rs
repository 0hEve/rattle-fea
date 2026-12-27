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
    c.ok(
        "study_close",
        json!({"study_id":study,"expected_revision":2}),
    );
    c.error(
        "view",
        json!({"job_id":job,"field":"displacement_mm"}),
        "unknown_job",
    );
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
