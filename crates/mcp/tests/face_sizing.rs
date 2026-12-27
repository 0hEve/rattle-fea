mod common;
use common::{meta, Client};
use serde_json::{json, Value};
use std::{fs, path::Path};
use tempfile::tempdir;

#[test]
fn face_sizes_are_optional_bounded_and_strict_on_open_and_edit() {
    let dir = tempdir().unwrap();
    let mut c = Client::spawn(&[dir.path()]);
    let list = c.rpc("tools/list", json!({"_meta":meta()}));
    let tools = list["result"]["tools"].as_array().unwrap();
    let study = c.ok("study_open", json!({"preset":"blank"}));
    assert!(study["mesh_settings"].get("face_sizes").is_none());
    let local = json!({"face":"step:7","size_mm":0.5,"distance_mm":4});
    for (name, mut args) in [
        ("study_open", json!({})),
        (
            "study_edit",
            json!({"study_id":study["study_id"],"expected_revision":1}),
        ),
    ] {
        let tool = tools.iter().find(|t| t["name"] == name).unwrap();
        let sizes = &tool["inputSchema"]["properties"]["mesh"]["properties"]["face_sizes"];
        assert_eq!(sizes["minItems"], 0);
        assert_eq!(sizes["maxItems"], rattle_core::MAX_FACE_SIZES);
        assert_eq!(sizes["items"]["additionalProperties"], false);
        for invalid in [
            Value::Null,
            json!([{"face":"step:7","size_mm":0.5}]),
            json!([{"face":"step:7","size_mm":0.5,"distance_mm":4,"typo":1}]),
            json!([{"face":"","size_mm":0.5,"distance_mm":4}]),
            json!([{"face":"step:7","size_mm":1e-10,"distance_mm":4}]),
            json!([{"face":"step:7","size_mm":0.5,"distance_mm":1.1e9}]),
            json!(vec![&local; rattle_core::MAX_FACE_SIZES + 1]),
        ] {
            args["mesh"] = json!({"face_sizes":invalid});
            c.error(name, args.clone(), "invalid_input");
        }
        args["mesh"] = json!({"face_sizes":[local]});
        c.error(name, args.clone(), "mesh_error"); // Blocks have no CAD faces.
        args["mesh"] = json!({"face_sizes":[]});
        let unchanged = c.ok(name, args);
        assert_eq!(unchanged["revision"], 1);
        assert!(unchanged["mesh_settings"].get("face_sizes").is_none());
    }
}

#[test]
#[ignore = "requires Gmsh with OpenCASCADE and HXT"]
fn plate_bore_sizing_round_trips_and_clears_on_stl_reclassification() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/cad");
    for (kind, bore, fixed, pull) in [
        ("step", "step:7", "step:1", "step:6"),
        ("stl", "stl:8", "stl:2", "stl:7"),
    ] {
        let dir = tempdir().unwrap();
        let file = format!("plate.{kind}");
        fs::copy(fixtures.join(&file), dir.path().join(&file)).unwrap();
        let mut c = Client::spawn(&[dir.path()]);
        let mut geometry = json!({"kind":kind,"path":file});
        if kind == "stl" {
            geometry["scale_to_mm"] = 1.into();
        }
        let sizes = json!([{"face":bore,"size_mm":0.5,"distance_mm":4.0}]);
        let opened = c.ok(
            "study_open",
            json!({
                "geometry":geometry,"mesh":{"size_mm":2,"curvature_samples":0,"face_sizes":sizes},
                "constraints":[{"face":fixed,"lock":[true,true,true]}],
                "loads":[{"kind":"force","face":pull,"total_n":[1000,0,0]}]
            }),
        );
        let id = &opened["study_id"];
        assert_eq!(opened["mesh_settings"]["face_sizes"], sizes);
        let wall = |c: &mut Client, rev| {
            let page = c.ok(
                "faces",
                json!({"study_id":id,"expected_revision":rev,"id":bore,
                "center_mm":[20,12,3],"tolerance_mm":0.5,"expect_count":1}),
            );
            page["rows"][0]["triangles"].as_u64().unwrap()
        };
        let refined = wall(&mut c, 1);
        let mut clear = json!({"study_id":id,"expected_revision":1,"mesh":{"face_sizes":[]}});
        c.error("study_edit", clear.clone(), "reselect_faces");
        clear["constraints"] = json!([]);
        clear["loads"] = json!([]);
        let coarse = c.ok("study_edit", clear);
        assert!(coarse["mesh_settings"].get("face_sizes").is_none());
        let plain = wall(&mut c, 2);
        assert!(refined > 5 * plain);
        let restored = c.ok(
            "study_edit",
            json!({"study_id":id,"expected_revision":2,
            "mesh":{"face_sizes":sizes},"expect_faces":[{"id":bore,"expect_count":1}]}),
        );
        assert_eq!(restored["mesh_settings"]["face_sizes"], sizes);
        assert!(wall(&mut c, 3) > 5 * plain);
        c.ok(
            "write",
            json!({"study_id":id,"expected_revision":3,
            "format":"study_json","path":"local.json"}),
        );
        let saved: Value =
            serde_json::from_slice(&fs::read(dir.path().join("local.json")).unwrap()).unwrap();
        assert_eq!(saved["face_checks"].as_array().unwrap().len(), 1);
        assert_eq!(saved["face_checks"][0]["id"], bore);
        let reopened = c.ok("study_open", json!({"study_path":"local.json"}));
        assert_eq!(reopened["mesh_settings"]["face_sizes"], sizes);
        c.ok(
            "study_close",
            json!({"study_id":reopened["study_id"],"expected_revision":1}),
        );
        let updated = c.ok(
            "study_edit",
            json!({"study_id":id,"expected_revision":3,
            "mesh":{"feature_angle_deg":45}}),
        );
        if kind == "stl" {
            assert!(updated["mesh_settings"].get("face_sizes").is_none());
            // Explicitly carrying the same ID across reclassification must
            // not bypass a saved check. Recovery can drop just the local size.
            let error = c.error(
                "study_open",
                json!({"study_path":"local.json","mesh":{"feature_angle_deg":5,"face_sizes":sizes}}),
                "reselect_faces",
            );
            assert!(error["message"].as_str().unwrap().contains(bore));
            assert!(error["hint"].as_str().unwrap().contains("mesh.face_sizes"));
            let cleared = c.ok(
                "study_open",
                json!({"study_path":"local.json","mesh":{"feature_angle_deg":5,"face_sizes":[]}}),
            );
            assert!(cleared["mesh_settings"].get("face_sizes").is_none());
            c.ok(
                "study_close",
                json!({"study_id":cleared["study_id"],"expected_revision":1}),
            );
        } else {
            assert_eq!(updated["mesh_settings"]["face_sizes"], sizes);
        }
        c.ok("study_close", json!({"study_id":id,"expected_revision":4}));
    }
}
