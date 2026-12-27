mod common;
use common::{meta, Client};
use serde_json::{json, Value};
use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};
use tempfile::tempdir;

fn close(value: &Value, reference: f64, tolerance: f64) {
    let v = value.as_f64().unwrap();
    assert!(
        (v - reference).abs() <= tolerance,
        "{v} differs from {reference} by more than {tolerance}"
    );
}

fn finish(c: &mut Client, mut job: Value) -> Value {
    let start = Instant::now();
    while matches!(job["state"].as_str(), Some("running" | "cancelling")) {
        assert!(start.elapsed() < Duration::from_secs(180));
        job = c.ok("job", json!({"job_id":job["job_id"],"wait_ms":500}));
    }
    job
}

fn axial(c: &mut Client) -> Value {
    let args = json!({"preset":"axial_bar","request_key":"axial-1","solve":true,"wait_ms":0});
    let run = c.ok("study_open", args.clone());
    assert!(run.to_string().len() < 4096);
    let status = finish(c, run.clone());
    assert_eq!(status["state"], "succeeded");
    let retry = c.ok("study_open", args);
    assert_eq!(retry["job_id"], run["job_id"]);
    assert_eq!(retry["study_id"], run["study_id"]);
    assert!(retry.to_string().len() < 4096);
    let summary = &status["summary"];
    assert!(
        summary["relative_residual"].as_f64().unwrap()
            <= summary["relative_tolerance"].as_f64().unwrap()
    );
    close(&summary["applied_n"][0], 1000., 1e-8);
    close(&summary["reaction_n"][0], -1000., 1e-3);
    close(&summary["max_displacement_mm"], 0.005, 5e-9);
    close(&summary["max_von_mises_mpa"], 10., 1e-5);
    close(&summary["strain_energy_n_mm"], 2.5, 2.5e-6);
    status
}

#[test]
fn mesh_warnings_reach_inspection_summary_and_results_once() {
    let dir = tempdir().unwrap();
    let mut c = Client::spawn(&[dir.path()]);
    let run = c.ok(
        "study_open",
        json!({"preset":"axial_bar","mesh":{"divisions":[1,3,3]},"solve":true}),
    );
    let job = finish(&mut c, run);
    let inspect = c.ok(
        "study_inspect",
        json!({"study_id":job["study_id"],"section":"warnings"}),
    );
    let results = c.ok(
        "results",
        json!({"job_id":job["job_id"],"table":"warnings"}),
    );
    let warnings = &job["summary"]["warnings"];
    assert_eq!(inspect["rows"], *warnings);
    assert_eq!(results["total"], 2);
    assert_eq!(warnings.as_array().unwrap().len(), 2);
    for (i, kind) in ["bending", "quality"].iter().enumerate() {
        assert!(warnings[i].as_str().unwrap().contains(kind));
        assert_eq!(results["rows"][i]["message"], warnings[i]);
    }
}

#[test]
fn peak_restraints_belong_to_the_solved_revision() {
    let dir = tempdir().unwrap();
    let mut c = Client::spawn(&[dir.path()]);
    let run = c.ok("study_open", json!({"preset":"cantilever","solve":true}));
    let original = finish(&mut c, run);
    let study = &original["study_id"];
    // The default peak is near the clamp but shares no vertex with it.
    assert_eq!(original["summary"]["max_von_mises_restrained_vertices"], 0);
    c.ok(
        "study_edit",
        json!({"study_id":study,"expected_revision":1,"constraints":[
            {"face":"x-","lock":[true,true,true]},
            {"face":"y-","lock":[false,true,false]},
            {"face":"y+","lock":[false,true,false]}
        ]}),
    );
    let run = c.ok("solve", json!({"study_id":study,"expected_revision":2}));
    let guided = finish(&mut c, run);
    assert_eq!(guided["summary"]["max_von_mises_restrained_vertices"], 3);
    let old = c.ok("job", json!({"job_id":original["job_id"]}));
    assert_eq!(old["summary"]["max_von_mises_restrained_vertices"], 0);
}

#[test]
fn principal_stress_and_strain_keep_the_load_sign_and_the_solved_material() {
    let dir = tempdir().unwrap();
    let mut c = Client::spawn(&[dir.path()]);
    let pull = axial(&mut c);
    let study = &pull["study_id"];
    c.ok(
        "study_edit",
        json!({"study_id":study,"expected_revision":1,
            "material":{"name":"Softer bar","young_mpa":100000,"poisson":0,
                        "density_kg_m3":7850,"yield_mpa":20},
            "loads":[{"kind":"pressure","face":"x+","mpa":10}]}),
    );
    let run = c.ok("solve", json!({"study_id":study,"expected_revision":2}));
    let push = finish(&mut c, run);
    assert!(pull["summary"]["yield_ratio"].is_null());
    close(&push["summary"]["yield_ratio"], 0.5, 1e-6);
    // Both uniaxial cases have a repeated zero principal stress. Query the
    // first job after changing E to catch accidental use of the live study.
    for (job, principal, strain) in [
        (&pull["job_id"], [10., 0., 0.], 0.00005),
        (&push["job_id"], [0., 0., -10.], -0.0001),
    ] {
        let query = json!({"job_id":job,"table":"elements","face":"x+"});
        let first = c.ok("results", query.clone());
        assert_eq!(first["total"], 8);
        assert_eq!(first["next_offset"], 6);
        assert!(first.to_string().len() < 4096);
        let mut next = query;
        next["offset"] = first["next_offset"].clone();
        let last = c.ok("results", next);
        assert!(last["next_offset"].is_null());
        let rows: Vec<_> = [&first, &last]
            .into_iter()
            .flat_map(|p| p["rows"].as_array().unwrap())
            .collect();
        assert_eq!(rows.len(), 8);
        assert!(rows
            .windows(2)
            .all(|w| w[0]["id"].as_u64() < w[1]["id"].as_u64()));
        for row in &rows {
            for (i, value) in principal.into_iter().enumerate() {
                close(&row["principal_mpa"][i], value, 1e-5);
            }
            close(&row["engineering_strain"]["xx"], strain, 1e-10);
        }
        for (field, expected, tolerance) in [
            ("principal_max_mpa", principal[0], 1e-5),
            ("principal_mid_mpa", principal[1], 1e-5),
            ("principal_min_mpa", principal[2], 1e-5),
            ("strain_xx", strain, 1e-10),
        ] {
            let probe = c.ok("probe", json!({"job_id":job,"field":field,"face":"x+"}));
            assert_eq!(probe["table"], "elements");
            assert_eq!(probe["count"], 8);
            for point in [&probe["min"], &probe["max"]] {
                close(&point["value"], expected, tolerance);
                let row = rows.iter().find(|r| r["id"] == point["id"]).unwrap();
                assert_eq!(point["xyz_mm"], row["centroid_mm"]);
            }
        }
    }
}

#[test]
fn engineering_shear_probes_use_gamma_and_preserve_component_order() {
    let dir = tempdir().unwrap();
    let mut c = Client::spawn(&[dir.path()]);
    // A transverse end load gives nonuniform stress. For this material
    // E = 100000 MPa and G = 40000 MPa, so engineering shear is tau / 40000.
    let run = c.ok(
        "study_open",
        json!({"preset":"cantilever","solve":true,
        "material":{"name":"Reference","young_mpa":100000,"poisson":0.25,"density_kg_m3":7850}}),
    );
    let job = finish(&mut c, run);
    let id = &job["job_id"];
    for (field, component) in [
        ("strain_xx", "xx"),
        ("strain_yy", "yy"),
        ("strain_zz", "zz"),
        ("gamma_xy", "xy"),
        ("gamma_yz", "yz"),
        ("gamma_zx", "zx"),
    ] {
        let probe = c.ok("probe", json!({"job_id":id,"field":field}));
        assert_eq!(probe["count"], job["summary"]["elements"]);
        for point in [&probe["min"], &probe["max"]] {
            let page = c.ok(
                "results",
                json!({"job_id":id,"table":"elements","ids":[point["id"]]}),
            );
            let row = &page["rows"][0];
            assert_eq!(point["value"], row["engineering_strain"][component]);
            let s = &row["stress_mpa"];
            let stress = s[component].as_f64().unwrap();
            let expected = if field.starts_with("gamma") {
                stress / 40000.
            } else {
                let trace = ["xx", "yy", "zz"]
                    .map(|k| s[k].as_f64().unwrap())
                    .iter()
                    .sum::<f64>();
                (1.25 * stress - 0.25 * trace) / 100000.
            };
            close(&point["value"], expected, 1e-15);
        }
    }
}

#[test]
fn one_call_study_solve_retry_and_immutable_revision_results() {
    let dir = tempdir().unwrap();
    let mut c = Client::spawn(&[dir.path()]);
    let first = axial(&mut c);
    let id = &first["study_id"];
    let job = &first["job_id"];
    let mut query = json!({"study_id":id,"expected_revision":1,"request_key":"first","wait_ms":0});
    assert_eq!(c.ok("solve", query.clone())["job_id"], *job);
    assert_eq!(
        c.ok("job", json!({"request_key":"first"}))["summary"],
        first["summary"]
    );
    c.error(
        "study_open",
        json!({"preset":"blank","solve":true,"request_key":"axial-1"}),
        "key_conflict",
    );
    c.error(
        "study_edit",
        json!({"study_id":id,"expected_revision":1,
        "constraints":[{"face":"missing","lock":[true,true,true]}]}),
        "invalid_setup",
    );
    c.error(
        "study_edit",
        json!({"study_id":id,"expected_revision":1,
        "loads":[{"kind":"force","total_n":[1,0,0],"face":"x-"}]}),
        "invalid_setup",
    );
    let updated = c.ok(
        "study_edit",
        json!({"study_id":id,"expected_revision":1,
        "loads":[{"kind":"pressure","face":"x+","mpa":10.}]}),
    );
    assert_eq!(updated["revision"], 2);
    close(&updated["applied_n"][0], -1000., 1e-8);
    query["wait_ms"] = 500.into();
    assert_eq!(c.ok("solve", query.clone())["job_id"], *job);
    query["expected_revision"] = 2.into();
    c.error("solve", query.clone(), "key_conflict");
    query["request_key"] = "second".into();
    let next = c.ok("solve", query);
    let next = finish(&mut c, next);
    assert_ne!(next["job_id"], *job);
    close(&next["summary"]["reaction_n"][0], 1000., 1e-3);
    for (job_id, signed) in [(job, 1.), (&next["job_id"], -1.)] {
        let probe = c.ok(
            "probe",
            json!({"job_id":job_id,"field":"ux_mm","face":"x+"}),
        );
        close(&probe["min"]["value"], signed * 0.005, 5e-9);
        close(&probe["max"]["value"], signed * 0.005, 5e-9);
        close(&probe["max"]["xyz_mm"][0], 100., 1e-12);
    }
    c.ok("study_close", json!({"study_id":id,"expected_revision":2}));
    c.error("job", json!({"job_id":job}), "unknown_job");
}

#[test]
fn an_evicted_request_key_cannot_silently_repeat_an_old_solve() {
    let dir = tempdir().unwrap();
    let mut c = Client::spawn(&[dir.path()]);
    let study = c.ok(
        "study_open",
        json!({"preset":"axial_bar","mesh":{"divisions":[2,1,1]}}),
    );
    let id = &study["study_id"];
    let first = json!({"study_id":id,"expected_revision":1,"request_key":"old"});
    let run = c.ok("solve", first.clone());
    assert_eq!(finish(&mut c, run)["state"], "succeeded");
    for revision in 1..=16 {
        c.ok(
            "study_edit",
            json!({"study_id":id,"expected_revision":revision,
            "loads":[{"kind":"force","face":"x+","total_n":[revision,0,0]}]}),
        );
        let job = c.ok(
            "solve",
            json!({"study_id":id,"expected_revision":revision+1}),
        );
        assert_eq!(finish(&mut c, job)["state"], "succeeded");
    }
    c.error("solve", first, "unknown_job");
    c.error("job", json!({"request_key":"old"}), "unknown_job");
    c.ok("study_close", json!({"study_id":id,"expected_revision":17}));
    c.error("job", json!({"request_key":"old"}), "unknown_key");
}

#[test]
fn numeric_pages_are_bounded_contiguous_and_match_probes_and_exports() {
    let dir = tempdir().unwrap();
    let mut c = Client::spawn(&[dir.path()]);
    let job = axial(&mut c);
    let id = &job["job_id"];
    for (table, total) in [("nodes", 189), ("elements", 480), ("facets", 336)] {
        let mut offset = 0;
        loop {
            let page = c.ok(
                "results",
                json!({"job_id":id,"table":table,"limit":128,"offset":offset}),
            );
            assert_eq!(page["total"], total);
            assert!(page.to_string().len() < 26 * 1024);
            let rows = page["rows"].as_array().unwrap();
            assert!(!rows.is_empty() && rows.len() <= 128);
            for row in rows {
                assert_eq!(row["id"], offset);
                offset += 1;
            }
            if page["next_offset"].is_null() {
                break;
            }
            assert_eq!(page["next_offset"], offset);
        }
        assert_eq!(offset, total);
    }
    let reactions = c.ok(
        "results",
        json!({"job_id":id,"table":"reactions","face":"x-","limit":128}),
    );
    assert_eq!(reactions["total"], 9);
    for r in reactions["rows"].as_array().unwrap() {
        assert_eq!(r["fixed"], json!([true, true, true]));
        assert_eq!(r["displacement_mm"], json!([0., 0., 0.]));
    }
    let reaction = c.ok("probe", json!({"job_id":id,"face":"x-","field":"rx_n"}));
    assert_eq!(reaction["count"], 9);
    close(&reaction["resultant_n"][0], -1000., 1e-3);
    let warnings = c.ok("results", json!({"job_id":id,"table":"warnings"}));
    assert_eq!(warnings["total"], job["summary"]["warning_count"]);
    let facets = c.ok("results", json!({"job_id":id,"table":"facets","face":"x+"}));
    assert_eq!(facets["total"], 8);
    let facet = &facets["rows"][0];
    assert_eq!(facet["face_id"], "x+");
    let nodes = c.ok(
        "results",
        json!({"job_id":id,"table":"nodes","ids":facet["node_ids"]}),
    );
    for node in nodes["rows"].as_array().unwrap() {
        assert_eq!(node["xyz_mm"][0], 100.);
        close(&node["displacement_mm"][0], 0.005, 5e-9);
    }
    for component in ["xx", "yy", "zz", "xy", "yz", "zx"] {
        let field = format!("{component}_mpa");
        let probe = c.ok("probe", json!({"job_id":id,"field":field}));
        for extreme in ["min", "max"] {
            let value = &probe[extreme];
            let element = c.ok(
                "results",
                json!({"job_id":id,"table":"elements","ids":[value["id"]]}),
            );
            let row = &element["rows"][0];
            assert_eq!(row["centroid_mm"], value["xyz_mm"]);
            assert_eq!(row["stress_mpa"][component], value["value"]);
            assert_eq!(row["node_ids"].as_array().unwrap().len(), 4);
            close(
                &value["value"],
                if component == "xx" { 10. } else { 0. },
                1e-5,
            );
        }
    }
    let max = c.ok("probe", json!({"job_id":id,"field":"von_mises_mpa"}));
    assert_eq!(max["max"]["id"], job["summary"]["max_von_mises_element"]);
    assert_eq!(max["max"]["value"], job["summary"]["max_von_mises_mpa"]);
    c.error(
        "results",
        json!({"job_id":id,"table":"nodes","ids":[189]}),
        "invalid_input",
    );
    c.error(
        "results",
        json!({"job_id":id,"table":"nodes","face":"x+","ids":[0]}),
        "invalid_input",
    );
    c.error(
        "results",
        json!({"job_id":id,"table":"nodes","offset":190}),
        "invalid_input",
    );
    c.error(
        "probe",
        json!({"job_id":id,"face":"x+","field":"reaction_n"}),
        "empty_selection",
    );

    for (format, path, total) in [
        ("vtu", "mesh.vtu", 0),
        ("nodes_csv", "nodes.csv", 189),
        ("elements_csv", "elements.csv", 480),
    ] {
        let args = json!({"job_id":id,"format":format,"path":path});
        let saved = c.ok("write", args.clone());
        let contents = fs::read_to_string(dir.path().join(path)).unwrap();
        assert_eq!(saved["bytes"], contents.len());
        assert_eq!(saved["revision"], 1);
        c.error("write", args, "file_error");
        if total == 0 {
            assert!(
                contents.contains("NumberOfPoints=\"189\"")
                    && contents.contains("NumberOfCells=\"480\"")
            );
            assert!(contents.contains("stress_mpa") && contents.contains("displacement_mm"));
        } else {
            assert_eq!(contents.lines().count(), total + 1);
            let last = contents.lines().last().unwrap().split(',').next().unwrap();
            assert_eq!(last, (total - 1).to_string());
        }
    }
}

#[test]
fn binary_vtu_uses_the_solved_job_and_the_same_workspace_guards() {
    let parent = tempdir().unwrap();
    let dir = tempfile::tempdir_in(parent.path()).unwrap();
    let mut c = Client::spawn(&[dir.path()]);
    let job = axial(&mut c);
    let mut args = json!({"job_id":job["job_id"],"format":"vtu_binary","path":"bar.vtu"});
    let saved = c.ok("write", args.clone());
    let path = dir.path().join("bar.vtu");
    let bytes = fs::read(&path).unwrap();
    assert_eq!(saved["bytes"], bytes.len());
    assert_eq!(saved["format"], "vtu_binary");
    assert_eq!(saved["revision"], job["revision"]);
    let marker = b"<AppendedData encoding=\"raw\">\n_";
    assert!(bytes.windows(marker.len()).any(|w| w == marker));
    fs::write(&path, "keep me").unwrap();
    c.error("write", args.clone(), "file_error");
    assert_eq!(fs::read_to_string(&path).unwrap(), "keep me");
    args["overwrite"] = json!(true);
    c.ok("write", args.clone());
    assert_eq!(fs::read(&path).unwrap(), bytes);
    args["overwrite"] = json!(false);
    for bad in ["bar.csv", "bar.json", "../outside.vtu"] {
        args["path"] = json!(bad);
        c.error("write", args.clone(), "file_error");
    }
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    assert!(!parent.path().join("outside.vtu").exists());
}

#[test]
fn late_job_trace_matches_core_callbacks_and_the_final_equilibrium_check() {
    let dir = tempdir().unwrap();
    let mut c = Client::spawn(&[dir.path()]);
    let run = c.ok(
        "study_open",
        json!({"preset":"cantilever","request_key":"graph","solve":true,"wait_ms":0}),
    );
    assert!(run.get("trace").is_none());
    let job = finish(&mut c, run);
    let id = &job["job_id"];
    let plain = c.ok("job", json!({"job_id":id}));
    assert_eq!(plain["state"], "succeeded");
    assert!(plain.to_string().len() < 4096);
    assert!(plain.get("trace").is_none() && plain.get("trace_downsampled").is_none());
    assert_eq!(plain, c.ok("job", json!({"job_id":id,"trace":false})));

    let graph = c.ok("job", json!({"request_key":"graph","trace":true}));
    assert_eq!(graph["summary"], plain["summary"]);
    assert_eq!(graph["trace_downsampled"], false);
    let points = graph["trace"].as_array().unwrap();
    let study = rattle_core::Study::default();
    let mesh = rattle_core::build_mesh(&study.geometry, &study.mesh).unwrap();
    let callbacks = std::sync::Mutex::new(Vec::new());
    rattle_core::solve(&mesh, &study, &rattle_core::Cancel::new(false), &|i, r| {
        callbacks.lock().unwrap().push((i, r));
    })
    .unwrap();
    let expected = callbacks.into_inner().unwrap();
    assert_eq!(points.len(), expected.len());
    let mut previous_ms = 0.0;
    for (point, (i, residual)) in points.iter().zip(expected) {
        assert_eq!(point["iteration"], i);
        let ms = point["elapsed_ms"].as_f64().unwrap();
        assert!(ms >= previous_ms);
        previous_ms = ms;
        if i < points.len() - 1 {
            assert_eq!(point["relative_residual"], residual);
        }
    }
    let last = points.last().unwrap();
    assert_eq!(last["iteration"], plain["summary"]["iterations"]);
    assert_eq!(
        last["relative_residual"],
        plain["summary"]["relative_residual"]
    );
    assert!(previous_ms + 1e-6 >= plain["summary"]["solve_seconds"].as_f64().unwrap() * 1000.);
    assert_eq!(
        graph,
        c.ok("job", json!({"job_id":id,"trace":true,"cancel":true}))
    );
    assert_eq!(plain, c.ok("job", json!({"job_id":id})));
}

#[test]
fn progress_and_cancellation_use_job_ids_without_leaking_partial_data() {
    let dir = tempdir().unwrap();
    let mut c = Client::spawn(&[dir.path()]);
    let mut metadata = meta();
    metadata["progressToken"] = "watch".into();
    let request = json!({"_meta":metadata,"name":"study_open",
        "arguments":{"preset":"axial_bar","solve":true,"wait_ms":1000}});
    let small = c.rpc("tools/call", request);
    assert_eq!(small["result"]["structuredContent"]["state"], "succeeded");
    assert!(!c.progress.is_empty());
    assert!(c.progress.iter().all(|p| p["progressToken"] == "watch"));
    assert!(c
        .progress
        .windows(2)
        .all(|p| p[0]["progress"].as_u64() < p[1]["progress"].as_u64()));

    let args = json!({"preset":"cantilever","mesh":{"divisions":[60,32,32]},
        "request_key":"cancel-me","solve":true,"wait_ms":0});
    let job = c.ok("study_open", args.clone());
    assert_eq!(job["state"], "running");
    let cancel = c.ok(
        "job",
        json!({"request_key":"cancel-me","cancel":true,"trace":true}),
    );
    assert!(cancel["trace"].is_array());
    let done = finish(&mut c, cancel);
    assert_eq!(done["state"], "cancelled");
    assert_eq!(done["job_id"], job["job_id"]);
    assert_eq!(c.ok("study_open", args)["state"], "cancelled");
    let stopped = c.ok("job", json!({"job_id":job["job_id"],"trace":true}));
    assert_eq!(stopped["state"], "cancelled");
    assert!(stopped["trace"].is_array() && stopped.get("summary").is_none());
    assert_eq!(
        stopped,
        c.ok(
            "job",
            json!({"request_key":"cancel-me","trace":true,"cancel":true})
        )
    );
    c.error(
        "results",
        json!({"job_id":job["job_id"],"table":"elements"}),
        "result_unavailable",
    );
    c.error(
        "view",
        json!({"job_id":job["job_id"],"field":"von_mises_mpa"}),
        "result_unavailable",
    );
}

#[test]
fn solver_failure_is_actionable_and_replayed_by_key() {
    let dir = tempdir().unwrap();
    let mut c = Client::spawn(&[dir.path()]);
    let args = json!({"preset":"cantilever","request_key":"limited","solve":true,
        "solver":{"max_iterations":1},"wait_ms":1000});
    let failure = c.error("study_open", args.clone(), "solve_failed");
    assert_eq!(failure["state"], "failed");
    assert!(failure["job_id"].is_string() && failure["study_id"].is_string());
    let again = c.error("study_open", args, "solve_failed");
    assert_eq!(again, failure);
    assert_eq!(
        c.error(
            "view",
            json!({"job_id":failure["job_id"],"field":"displacement_mm"}),
            "solve_failed"
        ),
        failure
    );
    assert_eq!(
        c.error("job", json!({"request_key":"limited"}), "solve_failed"),
        failure
    );
    let traced = c.error(
        "job",
        json!({"request_key":"limited","trace":true}),
        "solve_failed",
    );
    assert_eq!(traced["trace_downsampled"], false);
    assert_eq!(traced["trace"].as_array().unwrap().len(), 2);
    assert_eq!(traced["trace"][1]["iteration"], 1);
    assert_eq!(traced["message"], failure["message"]);
}

#[test]
#[ignore = "requires Gmsh and examples/cad/bar.step and bar.stl"]
fn imported_bar_face_selection_solve_and_reopen() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/cad");
    for kind in ["step", "stl"] {
        let dir = tempdir().unwrap();
        let folder = dir.path().join("nested");
        fs::create_dir(&folder).unwrap();
        let file_name = format!("bar.{kind}");
        let source = folder.join(&file_name);
        fs::copy(fixtures.join(&file_name), &source).unwrap();
        let mut c = Client::spawn(&[dir.path()]);
        let mut geometry = json!({"kind":kind,"path":format!("nested/{file_name}")});
        if kind == "stl" {
            geometry["scale_to_mm"] = 1.into();
        }
        let study=c.ok("study_open",json!({"geometry":geometry,"mesh":{"size_mm":5},
            "material":{"name":"verification","young_mpa":200000,"poisson":0,"density_kg_m3":7850}}));
        close(&study["mesh"]["volume_mm3"], 10000., 1e-6);
        let id = &study["study_id"];
        let mut face = |x: i32| {
            let page = c.ok(
                "faces",
                json!({"study_id":id,"plane":{"axis":"x","at_mm":x},"expect_count":1}),
            );
            close(&page["rows"][0]["area_mm2"], 100., 1e-6);
            page["rows"][0]["id"].clone()
        };
        let (fixed, pull) = (face(0), face(100));
        let edit = json!({"study_id":id,"expected_revision":1,
            "constraints":[{"face":fixed,"lock":[true,true,true]}],
            "loads":[{"kind":"force","face":pull,"total_n":[1000,0,0]}]});
        c.ok("study_edit", edit);
        c.error(
            "study_edit",
            json!({"study_id":id,"expected_revision":2,"mesh":{"size_mm":4}}),
            "reselect_faces",
        );
        let save = json!({"study_id":id,"expected_revision":2,"format":"study_json","path":"nested/solved.json"});
        c.ok("write", save.clone());
        let saved: Value =
            serde_json::from_slice(&fs::read(folder.join("solved.json")).unwrap()).unwrap();
        assert_eq!(saved["geometry"]["path"], file_name);
        assert_eq!(saved["face_checks"].as_array().unwrap().len(), 2);
        assert_eq!(saved["face_checks"][0]["id"], fixed);
        assert_eq!(saved["face_checks"][1]["id"], pull);
        c.error(
            "study_open",
            json!({"study_path":"nested/solved.json","mesh":{"size_mm":4}}),
            "reselect_faces",
        );
        let run = c.ok(
            "study_open",
            json!({"study_path":"nested/solved.json","solve":true}),
        );
        let done = finish(&mut c, run);
        close(&done["summary"]["reaction_n"][0], -1000., 1e-3);
        let tip = c.ok(
            "probe",
            json!({"job_id":done["job_id"],"field":"ux_mm","face":pull}),
        );
        close(&tip["min"]["value"], 0.005, 5e-9);
        close(&tip["max"]["value"], 0.005, 5e-9);
        let stress = c.ok("probe", json!({"job_id":done["job_id"],"field":"xx_mpa"}));
        close(&stress["max"]["value"], 10., 1e-5);
        fs::write(&source, "changed after import").unwrap();
        let mut save = save;
        save["path"] = json!("changed.json");
        c.error("write", save, "file_error");
        assert!(!dir.path().join("changed.json").exists());
    }
}

#[test]
#[ignore = "requires Gmsh with OpenCASCADE and HXT"]
fn saved_step_with_reused_end_tags_needs_fresh_picks() {
    let dir = tempdir().unwrap();
    let mut c = Client::spawn(&[dir.path()]);
    let original = include_str!("../../../examples/cad/bar.step");
    let source = dir.path().join("bar.step");
    fs::write(&source, original).unwrap();
    let mut input: Value =
        serde_json::from_str(include_str!("../../../examples/bar-step.json")).unwrap();
    input["geometry"]["path"] = "bar.step".into();
    fs::write(dir.path().join("legacy.json"), input.to_string()).unwrap();
    let study = c.ok("study_open", json!({"study_path":"legacy.json"}));
    c.ok(
        "write",
        json!({"study_id":study["study_id"],"expected_revision":1,
        "format":"study_json","path":"checked.json"}),
    );

    // Same solid, same surface tags and areas. Reverse only the order of the ends.
    fs::write(&source, original.replace("(#17,#137,", "(#137,#17,")).unwrap();
    let failure = c.error(
        "study_open",
        json!({"study_path":"checked.json","solve":true}),
        "reselect_faces",
    );
    assert!(failure["message"].as_str().unwrap().contains("step:1"));
    let blank = c.ok(
        "study_open",
        json!({"study_path":"checked.json","constraints":[],"loads":[]}),
    );
    assert_eq!(blank["ready"], false);
    let id = &blank["study_id"];
    let mut end = |x| {
        c.ok(
            "faces",
            json!({"study_id":id,"plane":{"axis":"x","at_mm":x},
        "expect_count":1}),
        )["rows"][0]["id"]
            .clone()
    };
    let (fixed, pull) = (end(0), end(100));
    assert_eq!(fixed, "step:2");
    assert_eq!(pull, "step:1");
    c.ok(
        "study_edit",
        json!({"study_id":id,"expected_revision":1,
        "constraints":[{"face":fixed,"lock":[true,true,true]}],
        "loads":[{"kind":"force","face":pull,"total_n":[1000,0,0]}]}),
    );
    c.ok(
        "write",
        json!({"study_id":id,"expected_revision":2,
        "format":"study_json","path":"repaired.json"}),
    );
    let run = c.ok(
        "study_open",
        json!({"study_path":"repaired.json","solve":true}),
    );
    let done = finish(&mut c, run);
    let stress = c.ok("probe", json!({"job_id":done["job_id"],"field":"xx_mpa"}));
    close(&stress["min"]["value"], 10., 1e-5);

    // Retargeting just the load must add its new check and drop the old one.
    let id = &done["study_id"];
    let side = c.ok(
        "faces",
        json!({"study_id":id,"plane":{"axis":"y","at_mm":10},"expect_count":1}),
    );
    let side = &side["rows"][0]["id"];
    c.ok(
        "study_edit",
        json!({"study_id":id,"expected_revision":1,
        "loads":[{"kind":"pressure","face":side,"mpa":1}]}),
    );
    c.ok(
        "write",
        json!({"study_id":id,"expected_revision":2,
        "format":"study_json","path":"side.json"}),
    );
    let updated: Value =
        serde_json::from_slice(&fs::read(dir.path().join("side.json")).unwrap()).unwrap();
    let checks = updated["face_checks"].as_array().unwrap();
    assert_eq!(checks.len(), 2);
    assert_eq!(checks[0]["id"], fixed);
    assert_eq!(checks[1]["id"], *side);
}

#[test]
fn point_results_interpolate_inside_the_solved_mesh_after_remeshing() {
    let dir = tempdir().unwrap();
    let mut c = Client::spawn(&[dir.path()]);
    let job = axial(&mut c);
    c.ok(
        "study_edit",
        json!({"study_id":job["study_id"],"expected_revision":1,"mesh":{"divisions":[1,1,1]}}),
    );
    let point = [44.6875, 4.0625, 2.5];
    let page = c.ok(
        "results",
        json!({"job_id":job["job_id"],"table":"elements","point_mm":point}),
    );
    assert_eq!(page["revision"], 1);
    assert_eq!(page["point_mm"], json!(point));
    assert_eq!(page["total"], 1);
    assert!(page["next_offset"].is_null());
    let row = &page["rows"][0];
    assert_eq!(row["id"], 48);
    assert_eq!(row["node_ids"], json!([8, 9, 30, 93]));
    assert_eq!(row["centroid_mm"], json!([43.75, 2.5, 1.25]));
    assert_eq!(
        row["barycentric_weights"],
        json!([0.0625, 0.125, 0.3125, 0.5])
    );
    close(&row["stress_mpa"]["xx"], 10., 1e-5);
    close(&row["engineering_strain"]["xx"], 0.00005, 1e-10);
    for (k, u) in [point[0] * 0.00005, 0., 0.].into_iter().enumerate() {
        close(&row["point_displacement_mm"][k], u, 1e-9);
    }
}

#[test]
fn point_results_page_distinct_raw_stresses_on_a_shared_face() {
    let dir = tempdir().unwrap();
    let mut c = Client::spawn(&[dir.path()]);
    let run = c.ok("study_open", json!({"preset":"cantilever","solve":true}));
    let job = finish(&mut c, run);
    let id = &job["job_id"];
    let mut query = json!({"job_id":id,"table":"elements","point_mm":[3,3,1],"limit":1});
    let first = c.ok("results", query.clone());
    assert_eq!(first["total"], 2);
    assert_eq!(first["next_offset"], 1);
    query["offset"] = first["next_offset"].clone();
    let last = c.ok("results", query.clone());
    assert_eq!(last["total"], 2);
    assert!(last["next_offset"].is_null());
    let raw = c.ok(
        "results",
        json!({"job_id":id,"table":"elements","ids":[0,2]}),
    );
    assert_ne!(raw["rows"][0]["stress_mpa"], raw["rows"][1]["stress_mpa"]);
    // The shared triangle has vertices 0, 32 and 249 on the 4 mm grid.
    let nodes = c.ok(
        "results",
        json!({"job_id":id,"table":"nodes","ids":[0,32,249]}),
    );
    for (i, page) in [first, last].into_iter().enumerate() {
        let mut row = page["rows"][0].clone();
        let fields = row.as_object_mut().unwrap();
        let u = fields.remove("point_displacement_mm").unwrap();
        fields.remove("barycentric_weights").unwrap();
        assert_eq!(row, raw["rows"][i]);
        for k in 0..3 {
            let value = |n: usize| nodes["rows"][n]["displacement_mm"][k].as_f64().unwrap();
            close(
                &u[k],
                0.25 * value(0) + 0.5 * value(1) + 0.25 * value(2),
                1e-14,
            );
        }
        assert!(u[2].as_f64().unwrap() < 0.);
    }
    query["point_mm"] = json!([4, 4, 4]);
    query["offset"] = json!(23);
    let vertex = c.ok("results", query.clone());
    assert_eq!(vertex["total"], 24);
    assert!(vertex["next_offset"].is_null());
    query["offset"] = json!(25);
    assert_eq!(c.error("results", query, "invalid_input")["total"], 24);
}

#[test]
fn point_results_reject_invalid_filters_and_never_snap_outside_points() {
    let dir = tempdir().unwrap();
    let mut c = Client::spawn(&[dir.path()]);
    let list = c.rpc("tools/list", json!({"_meta":meta()}));
    let tools = list["result"]["tools"].as_array().unwrap();
    let results = tools.iter().find(|t| t["name"] == "results").unwrap();
    for schema in ["inputSchema", "outputSchema"] {
        let point = &results[schema]["properties"]["point_mm"];
        assert_eq!(point["minItems"], 3);
        assert_eq!(point["maxItems"], 3);
        assert_eq!(point["items"]["type"], "number");
    }
    let job = axial(&mut c);
    let query = json!({"job_id":job["job_id"],"table":"elements","point_mm":[-1e-12,0,0]});
    let miss = c.ok("results", query.clone());
    assert_eq!(miss["point_mm"], query["point_mm"]);
    assert_eq!(miss["total"], 0);
    assert_eq!(miss["rows"], json!([]));
    assert!(miss["next_offset"].is_null());
    for bad in [
        json!({"table":"nodes"}),
        json!({"table":"reactions"}),
        json!({"table":"facets"}),
        json!({"table":"warnings"}),
        json!({"face":"x-"}),
        json!({"ids":[0]}),
        json!({"limit":129}),
        json!({"point_mm":[0,0]}),
        json!({"point_mm":[0,0,0,0]}),
        json!({"point_mm":[0,"NaN",0]}),
        json!({"point_mm":[0,null,0]}),
        json!({"point_mm":[0,0,f64::MAX]}),
        json!({"point_mm":[-1e250,0,0]}),
    ] {
        let mut args = query.clone();
        args.as_object_mut()
            .unwrap()
            .extend(bad.as_object().unwrap().clone());
        c.error("results", args, "invalid_input");
    }
}

#[test]
#[ignore = "requires Gmsh with OpenCASCADE and HXT"]
fn point_results_only_find_solid_material_in_the_drilled_plate() {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut c = Client::spawn(&[&examples]);
    let run = c.ok(
        "study_open",
        json!({"study_path":"plate.json","solve":true}),
    );
    let job = finish(&mut c, run);
    let mut at = |point: [f64; 3]| {
        c.ok(
            "results",
            json!({"job_id":job["job_id"],"table":"elements","point_mm":point}),
        )
    };
    for z in [0., 3., 6.] {
        assert_eq!(at([20., 12., z])["total"], 0);
    }
    let metal = at([21.1, 17.2, 3.3]);
    assert_eq!(metal["total"], 1);
    assert!(metal["rows"][0]["von_mises_mpa"].as_f64().unwrap() > 0.);
}

#[test]
#[ignore = "solves a million-node volume mesh and retains all element stresses"]
fn million_node_solution_can_be_queried_at_both_ends_without_bulk_output() {
    let dir = tempdir().unwrap();
    let mut c = Client::spawn(&[dir.path()]);
    let run = c.ok(
        "study_open",
        json!({
            "geometry":{"kind":"block","size_mm":[100,100,100]},
            "mesh":{"divisions":[99,99,99]},
            "material":{"name":"verification","young_mpa":200000,"poisson":0,"density_kg_m3":7850},
            "constraints":[{"face":"x-","lock":[true,true,true]}],
            "loads":[{"kind":"force","face":"x+","total_n":[100000,0,0]}],
            "solve":true,"request_key":"million","wait_ms":0
        }),
    );
    assert!(run.to_string().len() < 4096);
    let status = finish(&mut c, run);
    assert_eq!(status["state"], "succeeded");
    assert!(status.to_string().len() < 4096);
    let id = &status["job_id"];
    let face = c.ok(
        "probe",
        json!({"job_id":id,"field":"principal_max_mpa","face":"x+"}),
    );
    assert_eq!(face["count"], 2 * 99 * 99);
    close(&face["max"]["value"], 10., 1e-5);
    let start = Instant::now();
    let center = c.ok(
        "results",
        json!({"job_id":id,"table":"elements","point_mm":[50,50,50]}),
    );
    eprintln!(
        "5,821,794 tets, center point round trip {:?}",
        start.elapsed()
    );
    assert_eq!(center["total"], 6);
    assert!(center["next_offset"].is_null());
    for row in center["rows"].as_array().unwrap() {
        close(&row["point_displacement_mm"][0], 0.0025, 5e-9);
        close(&row["stress_mpa"]["xx"], 10., 1e-5);
    }
    for (table, total, page_size) in [("nodes", 1_000_000, 8), ("elements", 5_821_794, 6)] {
        let first = c.ok("results", json!({"job_id":id,"table":table}));
        assert_eq!(first["total"], total);
        assert_eq!(first["next_offset"], page_size);
        assert!(first.to_string().len() < 4096);
        let last = c.ok(
            "results",
            json!({"job_id":id,"table":table,"offset":total-1,"limit":128}),
        );
        assert_eq!(last["rows"][0]["id"], total - 1);
        assert_eq!(last["rows"].as_array().unwrap().len(), 1);
        assert!(last["next_offset"].is_null());
        let row = &last["rows"][0];
        if table == "nodes" {
            close(&row["displacement_mm"][0], 0.005, 5e-9);
        } else {
            close(&row["stress_mpa"]["xx"], 10., 1e-5);
            close(&row["principal_mpa"][0], 10., 1e-5);
            close(&row["engineering_strain"]["xx"], 0.00005, 5e-11);
        }
    }
}
