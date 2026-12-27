mod common;

use common::{meta, Client};
use serde_json::{json, Value};

fn near(value: &Value, expected: f64) {
    assert!(
        (value.as_f64().unwrap() - expected).abs() < 1e-4,
        "{value} vs {expected}"
    );
}

#[test]
fn compact_section_uses_the_solved_revision_and_resolvable_extrema() {
    let dir = tempfile::tempdir().unwrap();
    let mut c = Client::spawn(&[dir.path()]);
    let list = c.rpc("tools/list", json!({"_meta":meta()}));
    let tool = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "section")
        .unwrap();
    assert_eq!(tool["annotations"]["readOnlyHint"], true);
    let run = c.ok(
        "study_open",
        json!({"preset":"axial_bar","solve":true,"request_key":"bar-1","wait_ms":1000}),
    );
    let job = &run["job_id"];
    let study = &run["study_id"];
    let mut status = run.clone();
    while status["state"] == "running" {
        status = c.ok("job", json!({"job_id":job,"wait_ms":1000}));
    }
    assert_eq!(status["state"], "succeeded");
    let edit = c.ok(
        "study_edit",
        json!({"study_id":study,"expected_revision":1,"mesh":{"divisions":[1,1,1]}}),
    );
    assert_eq!(edit["revision"], 2);
    for (x, elements, triangles) in [(50., 8, 8), (52., 24, 32)] {
        let s = c.ok("section", json!({"job_id":job,"axis":"x","at_mm":x}));
        assert!(s.to_string().len() < 1024);
        for key in tool["outputSchema"]["oneOf"][0]["required"]
            .as_array()
            .unwrap()
        {
            assert!(s.get(key.as_str().unwrap()).is_some(), "{key}");
        }
        assert_eq!(s["job_id"], *job);
        assert_eq!(s["study_id"], *study);
        assert_eq!(s["revision"], 1);
        assert_eq!(s["axis"], "x");
        assert_eq!(s["normal"], json!([1., 0., 0.]));
        assert_eq!(s["at_mm"], x);
        assert_eq!(s["element_count"], elements);
        assert_eq!(s["triangle_count"], triangles);
        near(&s["area_mm2"], 100.);
        near(&s["mean_von_mises_mpa"], 10.);
        near(&s["resultant_n"][0], 1000.);
        near(&s["resultant_n"][1], 0.);
        near(&s["resultant_n"][2], 0.);
        for p in [&s["min"], &s["max"]] {
            let id = &p["element_id"];
            let data = c.ok(
                "results",
                json!({"job_id":job,"table":"elements","ids":[id]}),
            );
            assert_eq!(data["rows"][0]["von_mises_mpa"], p["von_mises_mpa"]);
            assert_eq!(p["xyz_mm"][0], x);
            near(&p["von_mises_mpa"], 10.);
        }
    }
    let error = c.error(
        "section",
        json!({"job_id":job,"axis":"z","at_mm":11}),
        "invalid_section",
    );
    assert_eq!(error["range_mm"], json!([0., 10.]));
    assert!(error["message"].as_str().unwrap().contains("outside"));
    c.ok(
        "study_close",
        json!({"study_id":study,"expected_revision":2}),
    );
    c.error(
        "section",
        json!({"job_id":job,"axis":"x","at_mm":0}),
        "unknown_job",
    );
}

#[test]
fn section_requires_a_job_a_coordinate_and_one_known_axis() {
    let dir = tempfile::tempdir().unwrap();
    let mut c = Client::spawn(&[dir.path()]);
    for args in [
        json!({"axis":"x","at_mm":1}),
        json!({"job_id":"job","at_mm":1}),
        json!({"job_id":"job","axis":"x"}),
        json!({"job_id":"job","axis":"oblique","at_mm":1}),
        json!({"job_id":"job","axis":"z","at_mm":"1"}),
        json!({"job_id":"job","axis":"z","at_mm":1,"include_triangles":true}),
    ] {
        c.error("section", args, "invalid_input");
    }
}
