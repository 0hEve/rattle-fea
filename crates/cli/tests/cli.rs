use rattle_core::{materials, Geometry, Load, Study};
use serde_json::Value;
use std::fs;
use std::path::Path;
use std::process::{Command, Output};

const BEAM: &str = include_str!("../../../examples/beam.json");
const BAR: &str = include_str!("../../../examples/bar.json");
const MILLION: &str = include_str!("../../../examples/axial-1m.json");

fn run(directory: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rattle"))
        .current_dir(directory)
        .args(args)
        .output()
        .unwrap()
}

fn success(output: &Output) -> Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn failure(output: Output, diagnostic: &str) {
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains(diagnostic), "{stderr}");
}

#[test]
fn materials_and_demo_use_the_shared_model_and_never_overwrite() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    assert_eq!(
        success(&run(dir, &["materials"])),
        serde_json::to_value(materials()).unwrap()
    );
    let output = run(dir, &["demo", "--out", "my study.json"]);
    assert_eq!(
        success(&output),
        serde_json::to_value(Study::default()).unwrap()
    );
    assert_eq!(fs::read(dir.join("my study.json")).unwrap(), output.stdout);
    assert_eq!(run(dir, &["demo"]).stdout, output.stdout);
    fs::write(dir.join("my study.json"), "preserve me").unwrap();
    failure(run(dir, &["demo", "--out", "my study.json"]), "overwrite");
    assert_eq!(
        fs::read_to_string(dir.join("my study.json")).unwrap(),
        "preserve me"
    );
}

#[test]
fn examples_have_explicit_mesh_counts_and_axial_reference_values() {
    let beam: Study = serde_json::from_str(BEAM).unwrap();
    assert_eq!(beam.mesh.divisions, Some([30, 6, 4]));
    for (example, nodes, tets) in [(BAR, 1025, 3840), (MILLION, 1_000_000, 5_821_794)] {
        let study: Study = serde_json::from_str(example).unwrap();
        let divisions = study.mesh.divisions.unwrap();
        assert_eq!(divisions.map(|d| d + 1).iter().product::<usize>(), nodes);
        assert_eq!(divisions.iter().product::<usize>() * 6, tets);
        assert!(study.mesh.max_nodes >= nodes);
        let Geometry::Block { size_mm: [l, w, h] } = study.geometry else {
            panic!()
        };
        let [Load::Force {
            face,
            total_n: [force, 0., 0.],
        }] = study.loads.as_slice()
        else {
            panic!()
        };
        assert_eq!(study.constraints[0].face, "x-");
        assert_eq!(study.constraints[0].lock, [true; 3]);
        assert_eq!(face, "x+");
        assert_eq!(study.material.poisson, 0.);
        assert_eq!(force / (w * h), 10.);
        assert_eq!(force * l / (study.material.young_mpa * w * h), 0.005);
    }
}

#[test]
fn output_conflicts_and_bad_inputs_fail_before_meshing_with_no_files_left_behind() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    fs::write(dir.join("study.json"), BAR).unwrap();
    failure(
        run(
            dir,
            &[
                "solve",
                "study.json",
                "--vtu",
                "a.vtu",
                "--summary",
                "study.json",
            ],
        ),
        "overwrite",
    );
    failure(
        run(
            dir,
            &[
                "solve",
                "study.json",
                "--nodes-csv",
                "data.csv",
                "--elements-csv",
                "./data.csv",
            ],
        ),
        "duplicate",
    );
    failure(
        run(dir, &["solve", "study.json", "--vtu", "missing/a.vtu"]),
        "output directory",
    );
    failure(
        run(
            dir,
            &[
                "solve",
                "study.json",
                "--vtu",
                "a.vtu",
                "--vtu-binary",
                "./a.vtu",
            ],
        ),
        "duplicate",
    );
    failure(
        run(dir, &["solve", "study.json", "--vtu-binary", "study.json"]),
        "overwrite",
    );
    failure(
        run(dir, &["inspect", "study.json", "--limit", "101"]),
        "invalid value",
    );
    assert_eq!(fs::read_to_string(dir.join("study.json")).unwrap(), BAR);
    fs::write(
        dir.join("study.json"),
        BAR.replacen("young_mpa", "young_pa", 1),
    )
    .unwrap();
    failure(
        run(dir, &["solve", "study.json", "--summary", "out.json"]),
        "unknown field",
    );
    assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
fn dangling_output_symlinks_are_not_followed_or_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let link = dir.join("study.json");
    std::os::unix::fs::symlink("does-not-exist", &link).unwrap();
    failure(run(dir, &["demo", "--out", "study.json"]), "overwrite");
    assert!(link.is_symlink());
    assert!(!dir.join("does-not-exist").exists());
}

#[test]
fn inspect_pages_faces_before_selection_and_validate_rejects_bad_studies() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let mut study: Study = serde_json::from_str(BAR).unwrap();
    study.constraints.clear();
    study.loads.clear();
    fs::write(dir.join("bar.json"), serde_json::to_vec(&study).unwrap()).unwrap();
    let page = success(&run(dir, &["inspect", "bar.json", "--limit", "2"]));
    assert_eq!(page["mesh"]["face_count"], 6);
    assert_eq!(page["next_offset"], 2);
    let faces = page["faces"].as_array().unwrap();
    assert_eq!(faces.len(), 2);
    let pull = faces.iter().find(|f| f["id"] == "x+").unwrap();
    assert_eq!(pull["area_mm2"], 100.);
    assert_eq!(pull["normal"], serde_json::json!([1., 0., 0.]));
    assert_eq!(pull["min_mm"][0], 100.);
    assert_eq!(pull["max_mm"][0], 100.);
    let last = success(&run(dir, &["inspect", "bar.json", "--offset", "2"]));
    assert!(last["next_offset"].is_null());
    assert_eq!(last["faces"].as_array().unwrap().len(), 4);
    failure(
        run(dir, &["inspect", "bar.json", "--offset", "7"]),
        "offset",
    );
    failure(run(dir, &["validate", "bar.json"]), "support");
    fs::write(dir.join("bar.json"), BAR.replace("x+", "stale")).unwrap();
    failure(run(dir, &["validate", "bar.json"]), "stale");
    fs::write(dir.join("bar.json"), BAR.replace("5000", "0")).unwrap();
    failure(run(dir, &["validate", "bar.json"]), "max_iterations");
    assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
}

#[test]
fn validate_and_deck_retain_forces_applied_to_supports() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let mut study: Study = serde_json::from_str(BAR).unwrap();
    study.loads.push(Load::Force {
        face: "x-".into(),
        total_n: [0., -50., 0.],
    });
    fs::write(dir.join("bar.json"), serde_json::to_vec(&study).unwrap()).unwrap();
    let check = success(&run(dir, &["validate", "bar.json"]));
    assert_eq!(check["valid"], true);
    assert_eq!(check["locked_dofs"], 75);
    assert_eq!(check["loaded_nodes"], 50);
    let deck = run(dir, &["deck", "bar.json"]);
    assert!(
        deck.status.success(),
        "{}",
        String::from_utf8_lossy(&deck.stderr)
    );
    let mut lines = std::str::from_utf8(&deck.stdout).unwrap().lines();
    let numbers = |line: &str| {
        line.split_whitespace()
            .map(|s| s.parse::<f64>().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        numbers(lines.next().unwrap()),
        [1025., 3840., 200000., 0., 1e-10, 5000.]
    );
    let mut total = [0.; 3];
    for _ in 0..1025 {
        let row = numbers(lines.next().unwrap());
        assert_eq!(row.len(), 9);
        assert_eq!(row[3..6], if row[0] == 0. { [1.; 3] } else { [0.; 3] });
        if row[0] == 0. {
            assert!(row[7] < 0.);
        }
        for axis in 0..3 {
            total[axis] += row[6 + axis];
        }
    }
    assert!((total[0] - 1000.).abs() < 1e-10);
    assert!((total[1] + 50.).abs() < 1e-10);
    for _ in 0..3840 {
        let ids: Vec<_> = lines
            .next()
            .unwrap()
            .split_whitespace()
            .map(|s| s.parse::<usize>().unwrap())
            .collect();
        assert_eq!(ids.len(), 4);
        assert!(ids.iter().all(|&id| id < 1025));
    }
    assert!(lines.next().is_none());
}

fn check_axial_solution(result: &Value, force: f64) {
    let summary = &result["summary"];
    let tolerance = result["solver"]["relative_tolerance"].as_f64().unwrap();
    assert!(summary["relative_residual"].as_f64().unwrap() <= tolerance);
    assert!((summary["max_displacement_mm"].as_f64().unwrap() - 0.005).abs() < 5e-9);
    assert!((summary["max_displacement_vector_mm"][0].as_f64().unwrap() - 0.005).abs() < 5e-9);
    assert!((summary["max_displacement_position_mm"][0].as_f64().unwrap() - 100.).abs() < 1e-8);
    assert!((summary["max_von_mises_mpa"].as_f64().unwrap() - 10.).abs() < 1e-5);
    let stress = &summary["stress_at_max_von_mises_mpa"];
    assert!((stress["xx"].as_f64().unwrap() - 10.).abs() < 1e-5);
    for component in ["yy", "zz", "xy", "yz", "zx"] {
        assert!(stress[component].as_f64().unwrap().abs() < 1e-5);
    }
    assert!((summary["reaction_n"][0].as_f64().unwrap() + force).abs() < 1e-6 * force);
    assert!(
        result["solve_wall_seconds"].as_f64().unwrap()
            >= summary["solve_seconds"].as_f64().unwrap()
    );
}

#[test]
#[ignore = "requires Gmsh with OpenCASCADE and HXT"]
fn cad_bars_resolve_relative_paths_and_select_the_two_end_faces() {
    let dir = tempfile::tempdir().unwrap();
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    for name in ["bar-step.json", "bar-stl.json"] {
        let path = examples.join(name);
        let path = path.to_str().unwrap();
        let study: Study = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        let Load::Force { face, .. } = &study.loads[0] else {
            panic!()
        };
        let page = success(&run(dir.path(), &["inspect", path]));
        let faces = page["faces"].as_array().unwrap();
        for (id, x) in [(&study.constraints[0].face, 0.), (face, 100.)] {
            let end = faces.iter().find(|f| f["id"] == *id).unwrap();
            for bound in ["min_mm", "max_mm"] {
                assert!((end[bound][0].as_f64().unwrap() - x).abs() < 1e-8);
            }
            assert!((end["area_mm2"].as_f64().unwrap() - 100.).abs() < 1e-8);
        }
        let result = success(&run(dir.path(), &["solve", path]));
        check_axial_solution(&result, 1000.);
    }
}

#[test]
#[ignore = "requires Gmsh with OpenCASCADE and HXT"]
fn inspect_still_lists_faces_when_stl_reclassification_invalidates_a_load() {
    let dir = tempfile::tempdir().unwrap();
    let mut study = Study {
        geometry: Geometry::Stl {
            path: Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/cad/plate.stl"),
            scale_to_mm: 1.,
        },
        ..Default::default()
    };
    let mesh = rattle_core::build_mesh(&study.geometry, &study.mesh).unwrap();
    let bore = &mesh.faces[mesh.face_index("stl:8").unwrap()];
    assert!(bore.area_mm2 > 140.);
    study.constraints[0].face = mesh
        .faces
        .iter()
        .find(|f| f.normal[0] < -0.99)
        .unwrap()
        .id
        .clone();
    study.loads = vec![Load::Pressure {
        face: bore.id.clone(),
        mpa: 1.,
    }];
    study.capture_face_checks(&mesh).unwrap();
    study.mesh.size_mm = 2.;
    let path = dir.path().join("plate.json");
    fs::write(&path, serde_json::to_vec(&study).unwrap()).unwrap();
    success(&run(dir.path(), &["validate", "plate.json"]));

    study.mesh.feature_angle_deg = 5.;
    fs::write(&path, serde_json::to_vec(&study).unwrap()).unwrap();
    let page = success(&run(dir.path(), &["inspect", "plate.json"]));
    let patch = page["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["id"] == bore.id)
        .unwrap();
    assert!(patch["area_mm2"].as_f64().unwrap() < 2.);
    for command in ["validate", "deck", "solve"] {
        failure(run(dir.path(), &[command, "plate.json"]), "reselect");
    }
}

#[test]
#[ignore = "allocates a one-million-node mesh and solution"]
fn million_node_axial_benchmark() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("block.json"), MILLION).unwrap();
    let output = run(dir.path(), &["solve", "block.json"]);
    let report = success(&output);
    println!("{}", String::from_utf8_lossy(&output.stdout));
    assert!(output.stdout.len() < 4096);
    assert_eq!(report["mesh"]["nodes"], 1_000_000);
    assert_eq!(report["mesh"]["elements"], 5_821_794);
    check_axial_solution(&report, 100_000.);
}

#[test]
fn solve_bar_exports_one_solution_and_keeps_progress_off_stdout() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    fs::write(dir.join("bar.json"), BAR.replace("x+", "stale")).unwrap();
    failure(
        run(dir, &["solve", "bar.json", "--vtu", "bad.vtu"]),
        "stale",
    );
    assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
    fs::write(dir.join("bar.json"), BAR).unwrap();
    let summary_only = success(&run(dir, &["solve", "bar.json"]));
    assert_eq!(summary_only["field_export_seconds"], 0.0);
    assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
    let output = run(
        dir,
        &[
            "solve",
            "bar.json",
            "--summary",
            "result.json",
            "--vtu",
            "result.vtu",
            "--vtu-binary",
            "binary.vtu",
            "--nodes-csv",
            "nodes.csv",
            "--elements-csv",
            "elements.csv",
        ],
    );
    let result = success(&output);
    let progress = String::from_utf8_lossy(&output.stderr);
    assert!(progress.contains("Iteration") && progress.contains("Solved in"));
    assert_eq!(fs::read(dir.join("result.json")).unwrap(), output.stdout);
    assert!(output.stdout.len() < 4096);
    assert_eq!(result["mesh"]["nodes"], 1025);
    assert_eq!(result["mesh"]["elements"], 3840);
    assert!(result["field_export_seconds"].as_f64().unwrap() > 0.);
    check_axial_solution(&result, 1000.);
    let summary = &result["summary"];
    assert!(fs::read_to_string(dir.join("result.vtu"))
        .unwrap()
        .contains(r#"NumberOfPoints="1025" NumberOfCells="3840""#));
    let binary = fs::read(dir.join("binary.vtu")).unwrap();
    let marker = b"<AppendedData encoding=\"raw\">\n_";
    assert!(binary.windows(marker.len()).any(|w| w == marker));
    assert!(binary.ends_with(b"</AppendedData>\n</VTKFile>\n"));
    let nodes = fs::read_to_string(dir.join("nodes.csv")).unwrap();
    let x: Vec<f64> = nodes
        .lines()
        .skip(1)
        .map(|line| line.split(',').nth(1).unwrap().parse().unwrap())
        .collect();
    assert_eq!(x.len(), 1025);
    let elements = fs::read_to_string(dir.join("elements.csv")).unwrap();
    assert_eq!(elements.lines().count(), 3841);
    let peak = summary["max_von_mises_element"].as_u64().unwrap() as usize;
    let row: Vec<f64> = elements
        .lines()
        .nth(peak + 1)
        .unwrap()
        .split(',')
        .map(|s| s.parse().unwrap())
        .collect();
    assert_eq!(row[0], peak as f64);
    // Any element can win on a uniform bar. Only the x = 0 face is fixed.
    let restrained = row[1..5].iter().filter(|&&id| x[id as usize] == 0.).count();
    assert_eq!(summary["max_von_mises_restrained_vertices"], restrained);
    assert_eq!(summary["warnings"], serde_json::json!([]));
    assert_eq!(
        serde_json::json!(&row[5..8]),
        summary["max_von_mises_centroid_mm"]
    );
    assert_eq!(row[14], summary["max_von_mises_mpa"]);
}
