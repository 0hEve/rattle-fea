use super::*;
use std::sync::Arc;

const KEEP: &str = "Keep assignments and mesh";
const CLEAR: &str = "Clear assignments and mesh";

#[test]
fn checked_refinement_requires_the_complete_original_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("part.stp");
    let geometry = Geometry::Step { path: path.clone() };
    let mut bytes = vec![0; 32_769];
    std::fs::write(&path, &bytes).unwrap();
    let source = jobs::CadSource::capture(&geometry).unwrap().unwrap();
    source.check(&geometry).unwrap();
    // A replacement may have the same size and differ only near the end.
    *bytes.last_mut().unwrap() = 1;
    std::fs::write(&path, &bytes).unwrap();
    assert!(source.check(&geometry).is_err());
    bytes.pop();
    std::fs::write(&path, &bytes).unwrap();
    assert!(source.check(&geometry).is_err());
    bytes.extend([0, 0]);
    std::fs::write(&path, &bytes).unwrap();
    assert!(source.check(&geometry).is_err());
    std::fs::remove_file(&path).unwrap();
    assert!(source.check(&geometry).is_err());
}

#[test]
fn only_spacing_edits_with_a_current_checked_import_offer_to_keep_assignments() {
    let mut ui = UiTest::new();
    let doc = &mut ui.app.doc;
    let geometry = Geometry::Stl {
        path: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/cad/bar.stl"),
        scale_to_mm: 1.,
    };
    doc.study.geometry = geometry.clone();
    let mut spacing = doc.study.mesh.clone();
    spacing.size_mm *= 0.5;
    assert!(doc.refinement(&geometry, &spacing).is_none());
    // Stand in for a loaded STL so eligibility runs without Gmsh.
    let data = doc.meshed.as_mut().unwrap();
    data.source = jobs::CadSource::capture(&geometry).unwrap().map(Arc::new);
    doc.study.capture_face_checks(&data.mesh).unwrap();
    assert!(doc.refinement(&geometry, &spacing).is_some());
    assert!(doc.refinement(&geometry, &doc.study.mesh).is_none());
    for edit in [
        |s: &mut MeshSettings| s.feature_angle_deg = 5.,
        |s: &mut MeshSettings| s.split_stl_planes = true,
        |s: &mut MeshSettings| s.optimize = !s.optimize,
        |s: &mut MeshSettings| s.max_nodes /= 2,
    ] {
        let mut settings = spacing.clone();
        edit(&mut settings);
        assert!(doc.refinement(&geometry, &settings).is_none());
    }
    let Geometry::Stl { path, .. } = &geometry else {
        unreachable!()
    };
    for other in [
        Geometry::Stl {
            path: path.clone(),
            scale_to_mm: 25.4,
        },
        Geometry::Stl {
            path: path.with_file_name("other.stl"),
            scale_to_mm: 1.,
        },
    ] {
        assert!(doc.refinement(&other, &spacing).is_none());
    }
    doc.study.face_checks[0].area_mm2 *= 2.;
    ui.app.go(Tab::Mesh);
    ui.app.settings = spacing;
    ui.click("Apply and mesh");
    let options = ui.visible_text();
    assert!(options.iter().any(|s| s == CLEAR));
    assert!(!options.iter().any(|s| s == KEEP));
    ui.click("Cancel");
}

#[test]
#[ignore = "requires Gmsh with OpenCASCADE and HXT"]
fn refine_loaded_bracket_and_solve_with_the_same_seats_and_thrust() {
    let mut ui = UiTest::new();
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/bracket");
    let path = ui._dir.path().join("bracket.json");
    let source = ui._dir.path().join("bracket.step");
    std::fs::copy(fixtures.join("bracket.json"), &path).unwrap();
    std::fs::copy(fixtures.join("bracket.step"), &source).unwrap();
    ui.app.open(path.clone()).unwrap();
    finish(&mut ui.app.doc).unwrap();
    ui.click("Solve");
    finish(&mut ui.app.doc).unwrap();
    let original = ui.app.doc.study.clone();
    assert!(original.face_checks.is_empty());
    let mesh = ui.app.doc.meshed.as_ref().unwrap().mesh.clone();
    let solution = ui.app.doc.solution.clone().unwrap();
    let generation = ui.app.doc.generation;
    let unchanged = |doc: &Document| {
        assert_eq!(doc.study, original);
        assert_eq!(doc.generation, generation);
        assert!(!doc.dirty);
        assert!(Arc::ptr_eq(&mesh, &doc.meshed.as_ref().unwrap().mesh));
        assert!(Arc::ptr_eq(&solution, doc.solution.as_ref().unwrap()));
    };

    ui.click("Mesh");
    ui.app.settings.size_mm = 1.5;
    ui.app.settings.min_size_mm = Some(0.75);
    ui.app.settings.curvature_samples = 48;
    ui.click("Apply and mesh");
    let options = ui.visible_text();
    for action in [KEEP, CLEAR, "Cancel"] {
        assert!(options.iter().any(|s| s == action), "{options:?}");
    }
    ui.click("Cancel");
    unchanged(&ui.app.doc);

    // Same path, size and occupied faces. Even a change outside those faces
    // must stop a transfer, including one made while the dialog is open.
    ui.click("Apply and mesh");
    let bytes = std::fs::read_to_string(&source).unwrap();
    let changed = bytes.replace("Pedestal bracket", "Modified bracket");
    assert_ne!(bytes, changed);
    assert_eq!(bytes.len(), changed.len());
    std::fs::write(&source, changed).unwrap();
    ui.click(KEEP);
    let error = finish(&mut ui.app.doc).unwrap_err();
    assert!(format!("{error:#}").contains("CAD file contents changed"));
    unchanged(&ui.app.doc);
    std::fs::write(&source, bytes).unwrap();

    ui.click("Apply and mesh");
    ui.click(KEEP);
    ui.app.doc.job.as_ref().unwrap().cancel();
    finish(&mut ui.app.doc).unwrap();
    unchanged(&ui.app.doc);
    ui.click("Apply and mesh");
    ui.click(KEEP);
    finish(&mut ui.app.doc).unwrap();
    let doc = &ui.app.doc;
    assert!(doc.dirty && doc.solution.is_none() && doc.convergence.is_empty());
    assert_eq!(doc.study.constraints, original.constraints);
    assert_eq!(doc.study.loads, original.loads);
    assert_eq!(doc.study.mesh, ui.app.settings);
    assert!(doc.mesh().unwrap().nodes.len() > mesh.nodes.len());
    let ids = doc
        .study
        .face_checks
        .iter()
        .map(|c| c.id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(ids, ["step:16", "step:21", "step:36"]);
    doc.study.verify_face_checks(doc.mesh().unwrap()).unwrap();
    ui.click("Solve");
    finish(&mut ui.app.doc).unwrap();
    let refined = &ui.app.doc.solution.as_ref().unwrap().summary;
    assert!((refined.applied_n[1] - 1000.).abs() < 1e-8);
    assert!((refined.reaction_n[1] + 1000.).abs() < 0.01);
    assert!(refined.max_displacement_mm > solution.summary.max_displacement_mm);
    ui.app.save(false).unwrap();
    assert_eq!(jobs::read_study(&path).unwrap(), ui.app.doc.study);

    ui.click("Mesh");
    ui.app.settings = original.mesh;
    ui.click("Apply and mesh");
    assert!(ui.visible_text().iter().any(|s| s == KEEP));
    ui.click(CLEAR);
    finish(&mut ui.app.doc).unwrap();
    assert!(!ui.app.doc.has_face_assignments());
    assert!(ui.app.doc.study.face_checks.is_empty());
}
