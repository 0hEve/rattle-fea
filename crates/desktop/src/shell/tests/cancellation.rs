use super::*;
use std::{fs, process::Command, sync::Arc};

#[test]
fn cancelling_consecutive_opens_never_restores_a_worker_or_discards_new_edits() {
    let mut ui = UiTest::new();
    let original = ui.app.doc.path.clone();
    let generation = ui.app.doc.generation;
    let path = ui._dir.path().join("another.json");
    let study = Study {
        geometry: Geometry::Step {
            path: ui._dir.path().join("missing.step"),
        },
        ..Study::default()
    };
    jobs::save_study(&study, &path).unwrap();
    ui.app.doc.start_mesh(OnMesh::Solve).unwrap();
    ui.app.open(path.clone()).unwrap();
    ui.app.open(path.clone()).unwrap();
    ui.app.doc.job.as_ref().unwrap().cancel();
    finish(&mut ui.app.doc).unwrap();
    assert_eq!(ui.app.doc.path, original);
    assert_eq!(ui.app.doc.generation, generation);
    assert!(ui.app.doc.solution.is_none());

    ui.app.open(path.clone()).unwrap();
    ui.app.doc.study.solver.max_iterations = 123;
    ui.app.doc.inputs_changed();
    finish(&mut ui.app.doc).unwrap();
    assert_eq!(ui.app.doc.path, Some(path));
    assert_eq!(ui.app.doc.study.solver.max_iterations, 123);
    assert!(ui.app.doc.dirty && ui.app.doc.mesh().is_none());
}

#[test]
#[ignore = "requires Gmsh with OpenCASCADE and HXT"]
fn cancel_running_cad_on_startup_open_and_refinement() {
    // Give this test its own temporary directory without changing the environment
    // of parallel tests. Only look for Gmsh output inside this process's scratch.
    let Some(scratch) = std::env::var_os("RATTLE_TEST_SCRATCH") else {
        let dir = tempfile::tempdir().unwrap();
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--nocapture",
                "cancel_running_cad_on_startup_open_and_refinement",
            ])
            .env("RATTLE_TEST_SCRATCH", dir.path())
            .env("TMPDIR", dir.path())
            .env("TMP", dir.path())
            .env("TEMP", dir.path())
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
        return;
    };
    let cancel = |ui: &mut UiTest| {
        // Gmsh itself writes source.txt after importing the solid and before
        // starting the fine surface mesh. Do not rely on a fixed startup delay.
        let start = Instant::now();
        let work = loop {
            if let Some(work) = fs::read_dir(&scratch)
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .find(|path| path.join("source.txt").is_file())
            {
                break work;
            }
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "Gmsh did not start"
            );
            std::thread::sleep(Duration::from_millis(10));
        };
        assert!(!work.join("solid.msh").exists());
        ui.click("Cancel");
        let start = Instant::now();
        while ui.app.doc.job.is_some() {
            assert!(
                start.elapsed() < Duration::from_secs(3),
                "Gmsh did not stop"
            );
            ui.app.tick(&ui.ctx);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(ui.app.doc.notice, "Cancelled");
        assert!(ui.app.doc.error.is_none());
        assert!(!work.exists());
    };

    let mut ui = UiTest::new();
    let bar = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/bar-stl.json");
    let fine = ui._dir.path().join("fine.json");
    let mut study = jobs::read_study(&bar).unwrap();
    study.mesh.size_mm = 0.2;
    jobs::save_study(&study, &fine).unwrap();
    ui.app = Desktop::new(&ui.ctx, Some(fine.clone()));
    cancel(&mut ui);
    assert_eq!(ui.app.doc.study, study);
    assert!(ui.app.doc.mesh().is_none() && ui.app.doc.solution.is_none());

    ui.app.open(bar).unwrap();
    finish(&mut ui.app.doc).unwrap();
    ui.click("Solve");
    finish(&mut ui.app.doc).unwrap();
    ui.app.select_face("stl:2".into());
    let original = ui.app.doc.study.clone();
    let generation = ui.app.doc.generation;
    let mesh = ui.app.doc.meshed.as_ref().unwrap().mesh.clone();
    let solution = ui.app.doc.solution.clone().unwrap();
    let preserved = |doc: &Document| {
        assert_eq!(doc.study, original);
        assert_eq!(doc.generation, generation);
        assert_eq!(doc.selected.as_deref(), Some("stl:2"));
        assert!(Arc::ptr_eq(&mesh, &doc.meshed.as_ref().unwrap().mesh));
        assert!(Arc::ptr_eq(&solution, doc.solution.as_ref().unwrap()));
        assert!(!doc.convergence.is_empty() && !doc.dirty);
    };
    ui.app.open(fine).unwrap();
    cancel(&mut ui);
    preserved(&ui.app.doc);
    assert!(!ui.app.has_draft());
    ui.click("Mesh");
    ui.app.settings = study.mesh;
    ui.click("Apply and mesh");
    ui.click("Keep assignments and mesh");
    cancel(&mut ui);
    preserved(&ui.app.doc);
}
