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
