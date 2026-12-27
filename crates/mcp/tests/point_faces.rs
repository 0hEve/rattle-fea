mod common;
use common::Client;
use serde_json::json;
use std::path::Path;
use tempfile::tempdir;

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
    c.ok("study_close", json!({"study_id":id,"expected_revision":1}));
}
