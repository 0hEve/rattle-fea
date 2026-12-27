mod common;

use common::{meta, Client};
use serde_json::{json, Value};
use std::path::Path;

fn solve(c: &mut Client, mut args: Value) -> Value {
    args["solve"] = json!(true);
    let mut job = c.ok("study_open", args);
    while job["state"] == "running" {
        job = c.ok("job", json!({"job_id":job["job_id"], "wait_ms":1000}));
    }
    assert_eq!(job["state"], "succeeded");
    job
}

fn close(value: &Value, expected: f64, tolerance: f64) {
    assert!(
        (value.as_f64().unwrap() - expected).abs() <= tolerance,
        "{value} vs {expected}"
    );
}

#[test]
fn means_are_opt_in_and_use_the_solved_face_even_after_remeshing() {
    let root = tempfile::tempdir().unwrap();
    let mut c = Client::spawn(&[root.path()]);
    let list = c.rpc("tools/list", json!({"_meta":meta()}));
    let tools = list["result"]["tools"].as_array().unwrap();
    let probe = tools.iter().find(|t| t["name"] == "probe").unwrap();
    let option = &probe["inputSchema"]["properties"]["include_means"];
    assert_eq!(option["type"], "boolean");
    assert_eq!(option["default"], false);
    let output = &probe["outputSchema"]["properties"];
    assert_eq!(output["mean_displacement_mm"]["minItems"], 3);
    assert_eq!(output["mean_displacement_mm"]["maxItems"], 3);
    for key in ["area_mm2", "volume_mm3", "mean_von_mises_mpa"] {
        assert_eq!(output[key]["type"], "number");
    }
    let components = ["xx", "yy", "zz", "xy", "yz", "zx"];
    for key in ["mean_stress_mpa", "mean_strain"] {
        assert_eq!(output[key]["type"], "object");
        assert_eq!(output[key]["additionalProperties"], false);
        assert_eq!(output[key]["required"], json!(components));
        for component in components {
            assert_eq!(output[key]["properties"][component]["type"], "number");
        }
    }

    let job = solve(
        &mut c,
        json!({"preset":"cantilever","material":"Structural steel"}),
    );
    let id = &job["job_id"];
    let mut args = json!({"job_id":id,"field":"displacement_mm","face":"x+"});
    let original = c.ok("probe", args.clone());
    let extras = [
        "area_mm2",
        "mean_displacement_mm",
        "mean_von_mises_mpa",
        "mean_stress_mpa",
        "mean_strain",
    ];
    for key in extras {
        assert!(original.get(key).is_none());
    }
    args["include_means"] = json!(false);
    assert_eq!(c.ok("probe", args.clone()), original);
    c.ok(
        "study_edit",
        json!({"study_id":job["study_id"],"expected_revision":1,
        "mesh":{"divisions":[2,1,1]},"material":"Aluminium 6061-T6"}),
    );
    args["include_means"] = json!(true);
    let mut face = c.ok("probe", args);
    assert!(face.to_string().len() < 1024);
    assert!(face.get("volume_mm3").is_none());
    close(&face["area_mm2"], 24. * 16., 1e-10);
    // The only load is a uniform -500 N in Z. Nodal magnitudes stay positive.
    let uz = 2. * job["summary"]["strain_energy_n_mm"].as_f64().unwrap() / -500.;
    close(&face["mean_displacement_mm"][2], uz, 1e-12);
    assert!(face["min"]["value"].as_f64().unwrap() > 0.);
    let section = c.ok("section", json!({"job_id":id,"axis":"x","at_mm":120}));
    close(
        &face["mean_von_mises_mpa"],
        section["mean_von_mises_mpa"].as_f64().unwrap(),
        1e-10,
    );
    // Traction on the X cut gives signed zx shear. Use the original steel's
    // shear modulus, even after the study changes to aluminium.
    let tau_zx = section["resultant_n"][2].as_f64().unwrap() / (24. * 16.);
    assert!(tau_zx < 0.);
    close(&face["mean_stress_mpa"]["zx"], tau_zx, 1e-10);
    let shear_modulus = 200_000. / (2. * (1. + 0.3));
    close(&face["mean_strain"]["zx"], tau_zx / shear_modulus, 1e-15);
    for key in extras {
        face.as_object_mut().unwrap().remove(key);
    }
    assert_eq!(face, original);
    c.ok(
        "study_close",
        json!({"study_id":job["study_id"],"expected_revision":2}),
    );
}

#[test]
fn volume_means_and_nodal_reactions_have_distinct_semantics() {
    let root = tempfile::tempdir().unwrap();
    let mut c = Client::spawn(&[root.path()]);
    let job = solve(&mut c, json!({"preset":"axial_bar"}));
    let id = &job["job_id"];
    let solid = c.ok(
        "probe",
        json!({"job_id":id,"field":"von_mises_mpa","include_means":true}),
    );
    assert!(solid.get("area_mm2").is_none());
    assert_eq!(solid["count"], 480);
    close(&solid["volume_mm3"], 10000., 1e-10);
    close(&solid["mean_von_mises_mpa"], 10., 1e-6);
    close(&solid["mean_stress_mpa"]["xx"], 10., 1e-6);
    close(&solid["mean_strain"]["xx"], 0.00005, 1e-11);
    close(&solid["mean_displacement_mm"][0], 0.0025, 1e-9);
    let mut args = json!({"job_id":id,"field":"rx_n","face":"x-"});
    let reaction = c.ok("probe", args.clone());
    close(&reaction["resultant_n"][0], -1000., 1e-3);
    assert!(reaction.get("mean_displacement_mm").is_none());
    args["include_means"] = json!(true);
    let error = c.error("probe", args.clone(), "invalid_input");
    assert_eq!(error["field"], "arguments.include_means");
    args["field"] = json!("ux_mm");
    args["include_means"] = json!("true");
    c.error("probe", args, "invalid_input");
    c.ok(
        "study_close",
        json!({"study_id":job["study_id"],"expected_revision":1}),
    );
}

#[test]
fn volume_mean_zz_balances_the_end_load_in_tension_and_compression() {
    let root = tempfile::tempdir().unwrap();
    let mut c = Client::spawn(&[root.path()]);
    for force in [1000., -1000.] {
        let job = solve(
            &mut c,
            json!({"geometry":{"kind":"block","size_mm":[10,8,30]},
                "mesh":{"divisions":[2,2,6]},"material":"Structural steel",
                "constraints":[{"face":"z-","lock":[true,true,true]}],
                "loads":[{"kind":"force","face":"z+","total_n":[0,0,force]}]}),
        );
        let solid = c.ok(
            "probe",
            json!({"job_id":job["job_id"],"field":"zz_mpa","include_means":true}),
        );
        // The clamp prevents lateral contraction at one end. Stress varies,
        // but the volume integral of zz still equals force times length.
        let stress = &solid["mean_stress_mpa"];
        let zz = force * 30. / solid["volume_mm3"].as_f64().unwrap();
        close(&stress["zz"], zz, 1e-6);
        let lateral = stress["xx"].as_f64().unwrap() + stress["yy"].as_f64().unwrap();
        close(
            &solid["mean_strain"]["zz"],
            (zz - 0.3 * lateral) / 200_000.,
            1e-11,
        );
        c.ok(
            "study_close",
            json!({"study_id":job["study_id"],"expected_revision":1}),
        );
    }
}

#[test]
#[ignore = "requires Gmsh with OpenCASCADE and HXT"]
fn step_bracket_ring_motion_matches_compliance() {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut c = Client::spawn(&[&examples]);
    let job = solve(
        &mut c,
        json!({"study_path":"bracket/bracket.json",
        "expect_faces":[{"id":"step:36","point_mm":[-17,-15,74],"expect_count":1}]}),
    );
    let ring = c.ok(
        "probe",
        json!({"job_id":job["job_id"],"face":"step:36",
        "field":"uy_mm","include_means":true}),
    );
    let uy = 2. * job["summary"]["strain_energy_n_mm"].as_f64().unwrap() / 1000.;
    assert!((0.23..0.28).contains(&uy));
    close(&ring["mean_displacement_mm"][1], uy, 1e-12);
    close(
        &ring["area_mm2"],
        std::f64::consts::PI * (21. * 21. - 13. * 13.),
        15.,
    );
    c.ok(
        "study_close",
        json!({"study_id":job["study_id"],"expected_revision":1}),
    );
}
