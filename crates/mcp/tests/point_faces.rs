mod common;
use common::Client;
use serde_json::{json, Value};
use std::path::Path;
use tempfile::tempdir;

fn check_samples(c: &mut Client, study: &Value, shared_vertex: [i32; 3]) {
    let id = &study["study_id"];
    let page = c.ok("faces", json!({"study_id":id,"limit":128}));
    let rows = page["rows"].as_array().unwrap();
    assert_eq!(study["face_count"], rows.len());
    for row in rows {
        let hit = c.ok(
            "faces",
            json!({"study_id":id,"point_mm":row["point_mm"],"expect_count":1}),
        );
        assert_eq!(&hit["rows"][0], row);

        let facets = c.ok(
            "study_inspect",
            json!({"study_id":id,"expected_revision":page["revision"],"section":"facets",
                "offset":row["sample_facet_id"],"limit":1}),
        );
        let facet = &facets["rows"][0];
        assert_eq!(facet["id"], row["sample_facet_id"]);
        assert_eq!(facet["face_id"], row["id"]);
        assert_eq!(facet["owner_element_id"], row["sample_element_id"]);
    }

    let err = c.error(
        "faces",
        json!({"study_id":id,"point_mm":shared_vertex,"expect_count":1}),
        "face_count",
    );
    assert_eq!(err["observed"], 3);
}

fn sample_von_mises_mpa(c: &mut Client, faces: &Value) -> f64 {
    let sample = &faces["rows"][0];
    let mut job = c.ok(
        "solve",
        json!({"study_id":faces["study_id"],"expected_revision":faces["revision"]}),
    );
    while job["state"] == "running" {
        job = c.ok("job", json!({"job_id":job["job_id"],"wait_ms":1000}));
    }
    assert_eq!(job["state"], "succeeded");
    let mut results = |table: &str, ids: Value| {
        let mut page = c.ok(
            "results",
            json!({"job_id":job["job_id"],"table":table,"ids":ids}),
        );
        assert_eq!(page["study_id"], faces["study_id"]);
        assert_eq!(page["revision"], faces["revision"]);
        page["rows"].take()
    };
    let facet = &results("facets", json!([sample["sample_facet_id"]]))[0];
    let element = &results("elements", json!([sample["sample_element_id"]]))[0];
    assert_eq!(facet["id"], sample["sample_facet_id"]);
    assert_eq!(facet["face_id"], sample["id"]);
    assert_eq!(facet["owner_element_id"], element["id"]);
    assert_eq!(element["id"], sample["sample_element_id"]);

    // Reconstruct the triangle centroid independently of the face index.
    let nodes = results("nodes", facet["node_ids"].clone());
    let nodes = nodes.as_array().unwrap();
    assert_eq!(nodes.len(), 3);
    for node in nodes {
        assert!(element["node_ids"]
            .as_array()
            .unwrap()
            .contains(&node["id"]));
    }
    for k in 0..3 {
        let sum: f64 = nodes.iter().map(|n| n["xyz_mm"][k].as_f64().unwrap()).sum();
        assert!((sum / 3. - sample["point_mm"][k].as_f64().unwrap()).abs() < 1e-10);
    }
    element["von_mises_mpa"].as_f64().unwrap()
}

#[test]
fn block_samples_pick_their_own_faces_even_when_every_vertex_is_shared() {
    let root = tempdir().unwrap();
    let mut c = Client::spawn(&[root.path()]);
    for args in [
        json!({"geometry":{"kind":"block","size_mm":[100,10,0.001]},"mesh":{"divisions":[1,1,1]}}),
        json!({"preset":"axial_bar"}),
    ] {
        let study = c.ok("study_open", args);
        assert_eq!(study["face_count"], 6);
        check_samples(&mut c, &study, [0, 0, 0]);
    }
}

#[test]
fn a_sample_can_still_match_another_face_within_tolerance() {
    let root = tempdir().unwrap();
    let mut c = Client::spawn(&[root.path()]);
    let study = c.ok(
        "study_open",
        json!({"geometry":{"kind":"block","size_mm":[5e-7,1,1]},"mesh":{"divisions":[1,1,1]}}),
    );
    let id = &study["study_id"];
    let page = c.ok("faces", json!({"study_id":id,"id":"x-"}));
    let err = c.error(
        "faces",
        json!({"study_id":id,"point_mm":page["rows"][0]["point_mm"],"expect_count":1}),
        "face_count",
    );
    assert_eq!(err["candidate_ids"], json!(["x-", "x+"]));
}

#[test]
fn point_filters_combine_with_face_metadata_and_guard_edits() {
    let root = tempdir().unwrap();
    let mut c = Client::spawn(&[root.path()]);
    let study = c.ok(
        "study_open",
        json!({"preset":"axial_bar","expect_faces":[
            {"point_mm":[100,2.5,2.5],"tolerance_mm":0,"expect_count":1},
            {"point_mm":[50,5,5],"expect_count":0}
        ]}),
    );
    let id = &study["study_id"];
    let face = c.ok(
        "faces",
        json!({"study_id":id,"point_mm":[100.0000005,1,3],"normal":[1,0,0],
            "center_mm":[100,5,5],"plane":{"axis":"x","at_mm":100},
            "min_area_mm2":99,"max_area_mm2":101,"expect_count":1}),
    );
    assert_eq!(face["rows"][0]["id"], "x+");
    assert_eq!(face["rows"][0]["point_mm"][0], 100.);
    assert!((sample_von_mises_mpa(&mut c, &face) - 10.).abs() < 1e-5);
    c.ok(
        "faces",
        json!({"study_id":id,"point_mm":[100.000002,1,3],"expect_count":0}),
    );
    let err = c.error(
        "study_edit",
        json!({"study_id":id,"expected_revision":1,"mesh":{"divisions":[5,1,1]},
        "expect_faces":[
            {"id":"x+","point_mm":[100,1,3],"expect_count":1},
            {"id":"x-","point_mm":[100,1,3],"expect_count":1}
        ]}),
        "face_count",
    );
    assert_eq!(err["field"], "expect_faces[1]");
    assert_eq!(err["observed"], 0);
    let unchanged = c.ok(
        "study_inspect",
        json!({"study_id":id,"expected_revision":1}),
    );
    assert_eq!(unchanged["mesh"], study["mesh"]);
}

#[test]
fn shared_edges_and_vertices_count_each_face_once_before_paging() {
    let root = tempdir().unwrap();
    let mut c = Client::spawn(&[root.path()]);
    let study = c.ok("study_open", json!({"preset":"axial_bar"}));
    let id = &study["study_id"];
    let err = c.error(
        "faces",
        json!({"study_id":id,"point_mm":[100,0,5],"expect_count":1,"limit":1}),
        "face_count",
    );
    assert_eq!(err["observed"], 2);
    assert_eq!(err["candidate_ids"], json!(["x+", "y-"]));
    let page = c.ok(
        "faces",
        json!({"study_id":id,"point_mm":[0,0,0],"tolerance_mm":0,
            "expect_count":3,"limit":1,"offset":1}),
    );
    assert_eq!(page["rows"][0]["id"], "y-");
    assert_eq!(page["next_offset"], 2);
    c.ok(
        "faces",
        json!({"study_id":id,"point_mm":[-3,-4,5],"tolerance_mm":5,"expect_count":2}),
    );
}

#[test]
fn rejects_invalid_points_and_uses_euclidean_distance_at_extreme_scales() {
    let root = tempdir().unwrap();
    let mut c = Client::spawn(&[root.path()]);
    let study = c.ok("study_open", json!({"preset":"blank"}));
    let id = &study["study_id"];
    for point in [
        json!([1, 2]),
        json!([1, 2, 3, 4]),
        json!([0, null, 0]),
        json!([0, "NaN", 0]),
    ] {
        c.error(
            "faces",
            json!({"study_id":id,"point_mm":point}),
            "invalid_input",
        );
    }
    for tol in [1e-250, 4.99, 1e250, f64::MAX] {
        // Two offsets each as large as the radius put the point outside it.
        c.ok(
            "faces",
            json!({"study_id":id,"point_mm":[-tol,-tol,5],"tolerance_mm":tol,"expect_count":0}),
        );
    }
}

#[test]
#[ignore = "requires Gmsh and examples/bracket/bracket.step"]
fn bracket_step_picks_metal_around_holes_and_the_curved_bore() {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut c = Client::spawn(&[&examples]);
    let study = c.ok(
        "study_open",
        json!({"study_path":"bracket/bracket.json","expect_faces":[
            {"point_mm":[0,-15,74],"expect_count":0},
            {"point_mm":[-46,0,10],"expect_count":0}
        ]}),
    );
    assert_eq!(study["face_count"], 38);
    check_samples(&mut c, &study, [-46, -21, 0]);
    let id = &study["study_id"];
    for (point, expected) in [
        ([-52, 6, 10], "step:16"),
        ([40, 6, 10], "step:21"),
        ([-17, -15, 74], "step:36"),
    ] {
        let hit = c.ok(
            "faces",
            json!({"study_id":id,"point_mm":point,"expect_count":1}),
        );
        assert_eq!(hit["rows"][0]["id"], expected);
    }
    let bore = c.ok(
        "faces",
        json!({"study_id":id,"point_mm":[13,0,74],"tolerance_mm":0.1,"expect_count":1}),
    );
    assert_eq!(bore["rows"][0]["id"], "step:38");
    assert!(sample_von_mises_mpa(&mut c, &bore).is_finite());
    c.ok("study_close", json!({"study_id":id,"expected_revision":1}));
}

#[test]
#[ignore = "requires Gmsh and examples/cad/plate.step and plate.stl"]
fn drilled_plate_samples_pick_their_own_faces() {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/cad");
    let mut c = Client::spawn(&[&examples]);
    for geometry in [
        json!({"kind":"step","path":"plate.step"}),
        json!({"kind":"stl","path":"plate.stl","scale_to_mm":1}),
    ] {
        let study = c.ok(
            "study_open",
            json!({"geometry":geometry,"mesh":{"size_mm":2},
                "expect_faces":[{"point_mm":[20,12,6],"expect_count":0}]}),
        );
        assert_eq!(study["face_count"], 7);
        check_samples(&mut c, &study, [0, 0, 0]);
    }
}
