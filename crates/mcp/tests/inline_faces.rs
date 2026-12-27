mod common;

use common::{meta, Client};
use serde_json::{json, Value};
use std::{fs, path::Path};
use tempfile::tempdir;

#[test]
fn top_level_examples_run_as_advertised() {
    let dir = tempdir().unwrap();
    let mut c = Client::spawn(&[dir.path()]);
    let list = c.rpc("tools/list", json!({"_meta":meta()}));
    let tools = list["result"]["tools"].as_array().unwrap();
    let example = |name: &str| {
        let tool = tools.iter().find(|t| t["name"] == name).unwrap();
        let help = tool["description"].as_str().unwrap();
        assert!(help.contains("resolved_faces"));
        let start = help.find('{').expect("missing JSON example");
        serde_json::from_str::<Value>(&help[start..]).unwrap()
    };

    let mut opened = c.ok("study_open", example("study_open"));
    let bar = c.ok("study_open", json!({"preset":"axial_bar"}));
    let mut edit = example("study_edit");
    assert_eq!(edit["study_id"], "STUDY");
    edit["study_id"] = bar["study_id"].clone();
    let preview = c.ok("study_edit", edit);
    assert_eq!(preview["dry_run"], true);
    assert_eq!(preview["changed"], true);
    assert_eq!(preview["revision"], bar["revision"]);
    for result in [&opened, &preview] {
        assert_eq!(result["ready"], true);
        assert_eq!(result["load_count"], 3);
        assert_eq!(
            result["resolved_faces"],
            json!([{"field":"loads[0].face","id":"x+"}])
        );
        // X force, Y pressure over 1000 mm² and Z gravity on 0.027 kg of aluminium.
        for (i, expected) in [1000., -100., -0.027 * 9.81].into_iter().enumerate() {
            assert!((result["applied_n"][i].as_f64().unwrap() - expected).abs() < 1e-6);
        }
    }
    while opened["state"] == "running" {
        opened = c.ok("job", json!({"job_id":opened["job_id"],"wait_ms":1000}));
    }
    assert_eq!(opened["state"], "succeeded");
}

#[test]
fn one_call_and_retry_report_the_pinned_faces_after_an_edit() {
    let dir = tempdir().unwrap();
    let mut c = Client::spawn(&[dir.path()]);
    let mut args = json!({"preset":"axial_bar","request_key":"inline","solve":true,"wait_ms":0,
        "constraints":[{"face":{"plane":{"axis":"x","at_mm":0}},"lock":[true,true,true]}],
        "loads":[{"kind":"force","total_n":[1000,0,0],"face":{
            "point_mm":[100,0,5],"normal":[1,0,0],"center_mm":[100,5,5],
            "min_area_mm2":99,"max_area_mm2":101}}]});
    let opened = c.ok("study_open", args.clone());
    assert_eq!(
        opened["resolved_faces"],
        json!([
            {"field":"constraints[0].face","id":"x-"},{"field":"loads[0].face","id":"x+"}
        ])
    );
    let edit = c.ok(
        "study_edit",
        json!({
            "study_id":opened["study_id"],"expected_revision":1,
            "loads":[{"kind":"force","face":"z+","total_n":[0,0,-1]}]
        }),
    );
    assert_eq!(edit["revision"], 2);
    assert!(edit.get("resolved_faces").is_none());
    args["wait_ms"] = 1000.into();
    let retry = c.ok("study_open", args.clone());
    assert_eq!(retry["job_id"], opened["job_id"]);
    assert_eq!(retry["revision"], 1);
    assert_eq!(retry["resolved_faces"], opened["resolved_faces"]);
    assert_eq!(retry["state"], "succeeded");
    assert!((retry["summary"]["reaction_n"][0].as_f64().unwrap() + 1000.).abs() < 1e-3);
    args["loads"][0]["face"]["point_mm"] = json!([100, 5, 5]);
    c.error("study_open", args.clone(), "key_conflict");
    args["request_key"] = "limited".into();
    args["solver"] = json!({"max_iterations":1});
    let failed = c.error("study_open", args, "solve_failed");
    assert_eq!(failed["resolved_faces"], opened["resolved_faces"]);
}

#[test]
fn dry_run_commit_and_equivalent_picks_preserve_row_indices_and_revisions() {
    let dir = tempdir().unwrap();
    let mut c = Client::spawn(&[dir.path()]);
    let study = c.ok("study_open", json!({"preset":"axial_bar"}));
    let id = &study["study_id"];
    let mut edit = json!({"study_id":id,"expected_revision":1,"dry_run":true,
        "loads":[{"kind":"gravity","acceleration_m_s2":[0,0,-9.81]},
                 {"kind":"force","face":"x+","total_n":[1000,0,0]},
                 {"kind":"pressure","face":{"normal":[1,0,0]},"mpa":2}]});
    let preview = c.ok("study_edit", edit.clone());
    assert_eq!(
        preview["resolved_faces"],
        json!([{"field":"loads[2].face","id":"x+"}])
    );
    assert_eq!(preview["revision"], 1);
    assert_eq!(preview["changed"], true);
    assert!((preview["applied_n"][0].as_f64().unwrap() - 800.).abs() < 1e-6);
    let before = c.ok(
        "study_inspect",
        json!({"study_id":id,"expected_revision":1}),
    );
    assert_eq!(before["load_count"], 1);
    edit["dry_run"] = false.into();
    let committed = c.ok("study_edit", edit.clone());
    assert_eq!(committed["revision"], 2);
    assert_eq!(committed["resolved_faces"], preview["resolved_faces"]);
    edit["loads"][2]["face"] = json!({"point_mm":[100,0,5]});
    c.error("study_edit", edit.clone(), "revision_conflict");
    edit["expected_revision"] = 2.into();
    edit["loads"][2]["face"] = json!({"id":"x+","point_mm":[100,5,5]});
    let same = c.ok("study_edit", edit);
    assert_eq!(same["changed"], false);
    assert_eq!(same["revision"], 2);
    assert_eq!(same["resolved_faces"], preview["resolved_faces"]);
}

#[test]
fn missing_and_ambiguous_faces_fail_before_solving_or_committing() {
    let dir = tempdir().unwrap();
    let mut c = Client::spawn(&[dir.path()]);
    let error = c.error(
        "study_open",
        json!({"preset":"axial_bar","solve":true,"request_key":"miss",
        "constraints":[{"face":"x-","lock":[true,true,true]},
                       {"face":{"point_mm":[50,5,5]},"lock":[true,true,true]}]}),
        "face_count",
    );
    assert_eq!(error["field"], "constraints[1].face");
    assert_eq!(error["expected"], 1);
    assert_eq!(error["observed"], 0);
    assert_eq!(error["candidate_ids"], json!([]));
    c.error("job", json!({"request_key":"miss"}), "unknown_key");
    let study = c.ok("study_open", json!({"preset":"axial_bar"}));
    let id = &study["study_id"];
    let error = c.error(
        "study_edit",
        json!({"study_id":id,"expected_revision":1,
        "mesh":{"divisions":[5,1,1]},
        "loads":[{"kind":"pressure","face":"x+","mpa":1},
                 {"kind":"force","face":{"point_mm":[100,0,5]},"total_n":[100,0,0]}]}),
        "face_count",
    );
    assert_eq!(error["field"], "loads[1].face");
    assert_eq!(error["observed"], 2);
    assert_eq!(error["candidate_ids"], json!(["x+", "y-"]));
    let unchanged = c.ok(
        "study_inspect",
        json!({"study_id":id,"expected_revision":1}),
    );
    assert_eq!(unchanged["mesh"], study["mesh"]);
    assert_eq!(unchanged["applied_n"], study["applied_n"]);
}

#[test]
fn selector_schema_is_closed_and_only_inline_rows_count_toward_the_limit() {
    let dir = tempdir().unwrap();
    let mut c = Client::spawn(&[dir.path()]);
    let list = c.rpc("tools/list", json!({"_meta":meta()}));
    let study = c.ok("study_open", json!({"preset":"axial_bar"}));
    for (name, mut args) in [
        ("study_open", json!({"preset":"axial_bar"})),
        (
            "study_edit",
            json!({"study_id":study["study_id"],"expected_revision":1}),
        ),
    ] {
        let tool = list["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == name)
            .unwrap();
        let face = &tool["inputSchema"]["properties"]["constraints"]["items"]["properties"]["face"];
        assert_eq!(face["anyOf"][0]["type"], "string");
        assert_eq!(face["anyOf"][1]["additionalProperties"], false);
        assert_eq!(
            tool["outputSchema"]["properties"]["resolved_faces"]["maxItems"],
            16
        );
        for invalid in [
            json!({}),
            json!({"tolerance_mm":0,"normal_tolerance":0}),
            json!({"normal":[1,0,0],"expect_count":2}),
            json!({"point_mm":[1,2]}),
            json!({"id":"x+","offset":0}),
            json!({"normal":[1,0,0],"tolerance_mm":-1}),
            json!({"plane":{"axis":"w","at_mm":1}}),
            json!({"min_area_mm2":101,"max_area_mm2":99}),
        ] {
            args["loads"] = json!([{"kind":"pressure","face":invalid,"mpa":1}]);
            let err = c.error(name, args.clone(), "invalid_input");
            assert!(err["field"].as_str().unwrap().contains("loads[0].face"));
        }
        let load = json!({"kind":"force","face":{"normal":[1,0,0]},"total_n":[1,0,0]});
        args["loads"] = json!(vec![&load; 16]);
        args["constraints"] = json!([{"face":{"normal":[-1,0,0]},"lock":[true,true,true]}]);
        c.error(name, args.clone(), "invalid_input");
        args["constraints"][0]["face"] = "x-".into();
        let direct = json!({"kind":"force","face":"x+","total_n":[1,0,0]});
        let mut loads = vec![&direct; 240];
        loads.extend([&load; 16]);
        args["loads"] = json!(loads);
        let result = c.ok(name, args);
        assert_eq!(result["load_count"], 256);
        assert_eq!(result["resolved_faces"].as_array().unwrap().len(), 16);
        assert_eq!(result["resolved_faces"][15]["field"], "loads[255].face");
    }
    c.error(
        "study_open",
        json!({"mesh":{"face_sizes":[
        {"face":{"id":"step:7"},"size_mm":0.5,"distance_mm":4}]}}),
        "invalid_input",
    );
    c.error(
        "study_open",
        json!({"loads":[
        {"kind":"gravity","face":{"normal":[1,0,0]},"acceleration_m_s2":[0,0,-9.81]}]}),
        "invalid_input",
    );
    c.error(
        "study_open",
        json!({"constraints":[{"face":{"normal":[-1,0,0]},"lock":[false,false,false]}]}),
        "invalid_setup",
    );
}

#[test]
#[ignore = "requires Gmsh with OpenCASCADE and HXT"]
fn filleted_step_bracket_solves_from_points_and_saves_checked_ids() {
    let dir = tempdir().unwrap();
    let part = "examples/bracket/bracket.step";
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(part);
    let copy = dir.path().join(part);
    fs::create_dir_all(copy.parent().unwrap()).unwrap();
    fs::copy(fixture, copy).unwrap();
    let mut c = Client::spawn(&[dir.path()]);
    // Exercise the exact shortcut agents copy, including the open-bore check.
    let (_, block) = include_str!("../../../AGENTS.md")
        .split_once("### Bracket shortcut")
        .unwrap()
        .1
        .split_once("```json")
        .unwrap();
    let (example, _) = block.split_once("```").unwrap();
    let args: Value = serde_json::from_str(example).unwrap();
    assert_eq!(
        args["expect_faces"],
        json!([{"point_mm":[0,-15,74],"expect_count":0}])
    );
    let mut job = c.ok("study_open", args.clone());
    let id = job["study_id"].clone();
    assert_eq!(
        job["resolved_faces"],
        json!([
        {"field":"constraints[0].face","id":"step:16"},
        {"field":"constraints[1].face","id":"step:21"},
        {"field":"loads[0].face","id":"step:36"}])
    );
    while job["state"] == "running" {
        job = c.ok("job", json!({"job_id":job["job_id"],"wait_ms":1000}));
    }
    assert_eq!(job["state"], "succeeded");
    assert!((job["summary"]["reaction_n"][1].as_f64().unwrap() + 1000.).abs() < 1e-3);
    let mut edit = json!({"study_id":id,"expected_revision":1,"constraints":args["constraints"],
        "loads":args["loads"],"dry_run":true});
    edit["loads"][0]["face"]["point_mm"] = json!([0, -15, 74]);
    let hole = c.error("study_edit", edit.clone(), "face_count");
    assert_eq!(hole["field"], "loads[0].face");
    assert_eq!(hole["observed"], 0);
    edit["loads"][0]["face"] = json!({"min_area_mm2":1e-9});
    let broad = c.error("study_edit", edit.clone(), "face_count");
    assert_eq!(broad["observed"], 38);
    assert_eq!(broad["candidate_ids"].as_array().unwrap().len(), 6);

    // The triangular ring area changes on remesh. A filter pinned to the
    // original area must pass on the old mesh and fail on the candidate.
    let ring = c.ok("faces", json!({"study_id":id,"id":"step:36"}));
    let area = &ring["rows"][0]["area_mm2"];
    edit["loads"][0]["face"] =
        json!({"point_mm":[-17,-15,74],"min_area_mm2":area,"max_area_mm2":area});
    assert_eq!(c.ok("study_edit", edit.clone())["changed"], false);
    edit["mesh"] = json!({"size_mm":4,"min_size_mm":2,"curvature_samples":16});
    assert_eq!(c.error("study_edit", edit, "face_count")["observed"], 0);

    c.ok(
        "write",
        json!({"study_id":id,"expected_revision":1,"format":"study_json","path":"saved.json"}),
    );
    let path = dir.path().join("saved.json");
    let mut saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let study: rattle_core::Study = serde_json::from_value(saved.clone()).unwrap();
    assert_eq!(
        study.assigned_face_ids().collect::<Vec<_>>(),
        ["step:16", "step:21", "step:36"]
    );
    assert_eq!(study.face_checks.len(), 3);
    saved["face_checks"][0]["area_mm2"] = 1.into();
    fs::write(path, saved.to_string()).unwrap();
    c.error(
        "study_open",
        json!({"study_path":"saved.json","constraints":args["constraints"],
        "loads":args["loads"]}),
        "reselect_faces",
    );
    c.ok("study_close", json!({"study_id":id,"expected_revision":1}));
}
