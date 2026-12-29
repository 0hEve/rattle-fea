use super::*;
use rattle_core::FaceSize;

#[test]
fn pick_and_edit_a_face_without_leaving_mesh_or_committing_the_draft() {
    let mut ui = UiTest::new();
    // Give the test mesh CAD-style IDs so the widget test runs without Gmsh.
    let doc = &mut ui.app.doc;
    doc.study.geometry = Geometry::Stl {
        path: "part.stl".into(),
        scale_to_mm: 1.0,
    };
    doc.study.mesh.size_mm = 2.0;
    let mesh = std::sync::Arc::get_mut(&mut doc.meshed.as_mut().unwrap().mesh).unwrap();
    for (i, face) in mesh.faces.iter_mut().enumerate() {
        face.id = format!("stl:{}", i + 1);
    }
    ui.app.go(Tab::Mesh);
    ui.frame(vec![]);
    ui.frame(vec![]);
    ui.click_pos(pos2(620.0, 430.0));
    let face = ui.app.doc.selected.clone().unwrap();
    assert_eq!(ui.app.tab, Tab::Mesh);
    assert!(!ui.app.has_draft());
    ui.click("Add sizing");
    ui.click("0.5");
    ui.frame(vec![Event::Text("0.75".into())]);
    ui.click("4.0");
    ui.frame(vec![Event::Text("3.5".into())]);
    assert_eq!(
        ui.app.settings.face_sizes,
        [FaceSize {
            face,
            size_mm: 0.75,
            distance_mm: 3.5,
        }]
    );
    assert!(ui.app.has_draft());
    assert!(!ui.app.doc.dirty);
    assert!(ui.app.doc.study.mesh.face_sizes.is_empty());
    ui.click("Apply and mesh");
    assert!(matches!(ui.app.dialog, Some(Dialog::Remesh { .. })));
    ui.click("Cancel");
    assert!(ui.app.doc.has_face_assignments());
    ui.click("Remove sizing");
    assert!(!ui.app.has_draft());
    ui.click("Add sizing");
    ui.click("Revert");
    assert!(!ui.app.has_draft());
    assert!(ui.app.settings.face_sizes.is_empty());
}

#[test]
fn a_stale_size_can_be_removed_even_when_the_mesh_failed_to_load() {
    let mut ui = UiTest::new();
    ui.app.doc.meshed = None;
    ui.app.doc.study.geometry = Geometry::Step {
        path: "part.step".into(),
    };
    ui.app.doc.study.mesh.face_sizes.push(FaceSize {
        face: "step:999".into(),
        size_mm: 0.5,
        distance_mm: 4.0,
    });
    ui.app.go(Tab::Mesh);
    ui.click("step:999 ·");
    ui.click("Remove sizing");
    assert!(ui.app.settings.face_sizes.is_empty());
    assert_eq!(ui.app.doc.study.mesh.face_sizes.len(), 1);
    assert!(ui.app.has_draft());
    ui.click("Apply and mesh");
    let Some(Dialog::Remesh {
        clear: OnMesh::Remesh(_, pending),
        keep: None,
    }) = &ui.app.dialog
    else {
        panic!("missing confirmation");
    };
    assert!(pending.face_sizes.is_empty());
    ui.click("Cancel");
    ui.click("Revert");
    // Even a size with no loads or supports needs a mesh before save.
    ui.app.doc.study.constraints.clear();
    ui.app.doc.study.loads.clear();
    assert!(ui.app.save(false).is_err());
}

#[test]
fn geometry_and_stl_classification_clear_only_the_candidate_sizes() {
    let mut ui = UiTest::new();
    ui.app.doc.study.geometry = Geometry::Stl {
        path: "part.stl".into(),
        scale_to_mm: 1.0,
    };
    ui.app.doc.study.mesh.face_sizes.push(FaceSize {
        face: "stl:5".into(),
        size_mm: 1.0,
        distance_mm: 8.0,
    });
    ui.app.go(Tab::Mesh);
    for edit in [
        |ui: &mut UiTest| ui.click("Separate flat STL faces"),
        |ui: &mut UiTest| ui.app.settings.feature_angle_deg += 1.0,
        |ui: &mut UiTest| {
            ui.app.go(Tab::Geometry);
            let Geometry::Stl { scale_to_mm, .. } = &mut ui.app.geometry else {
                unreachable!()
            };
            *scale_to_mm = 25.4;
        },
    ] {
        edit(&mut ui);
        let labels = ui.visible_text();
        assert!(labels.iter().any(|s| s.contains("clear local face sizes")));
        assert!(!labels.iter().any(|s| s == "Local face sizing"));
        ui.click("Apply and mesh");
        let Some(Dialog::Remesh {
            clear: OnMesh::Remesh(_, pending),
            keep: None,
        }) = &ui.app.dialog
        else {
            panic!("missing confirmation");
        };
        assert!(pending.face_sizes.is_empty());
        ui.click("Cancel");
        ui.click("Revert");
        assert_eq!(ui.app.doc.study.mesh.face_sizes.len(), 1);
        assert_eq!(ui.app.settings, ui.app.doc.study.mesh);
        assert!(!ui.app.doc.dirty);
    }
}

#[test]
#[ignore = "requires Gmsh with OpenCASCADE and HXT"]
fn choose_refine_save_and_remove_plate_bore_sizes() {
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/cad");
    for (geometry, bore) in [
        (
            Geometry::Step {
                path: fixtures.join("plate.step"),
            },
            "step:7",
        ),
        (
            Geometry::Stl {
                path: fixtures.join("plate.stl"),
                scale_to_mm: 1.0,
            },
            "stl:8",
        ),
    ] {
        let mut ui = UiTest::new();
        let path = ui._dir.path().join("plate.json");
        let study = Study {
            geometry,
            mesh: MeshSettings {
                size_mm: 2.0,
                curvature_samples: 0,
                ..Default::default()
            },
            constraints: vec![],
            loads: vec![],
            ..Study::default()
        };
        jobs::save_study(&study, &path).unwrap();
        ui.app.open(path.clone()).unwrap();
        finish(&mut ui.app.doc).unwrap();
        let triangles = |doc: &Document| {
            let mesh = doc.mesh().unwrap();
            mesh.faces[mesh.face_index(bore).unwrap()].triangles
        };
        let coarse = triangles(&ui.app.doc);
        ui.click("Mesh");
        ui.click("Choose face");
        ui.click(&format!("{bore}    "));
        ui.click("Add sizing");
        ui.click("Apply and mesh");
        finish(&mut ui.app.doc).unwrap();
        assert!(ui.app.doc.dirty);
        assert!(triangles(&ui.app.doc) > 5 * coarse);
        ui.app.save(false).unwrap();
        let saved = jobs::read_study(&path).unwrap();
        assert_eq!(saved.mesh.face_sizes[0].face, bore);
        assert_eq!(saved.face_checks.len(), 1);
        assert_eq!(saved.face_checks[0].id, bore);
        assert!(ui.app.doc.selected.is_none());
        ui.click(&format!("{bore} ·"));
        ui.click("Remove sizing");
        assert!(ui.app.has_draft());
        ui.click("Apply and mesh");
        finish(&mut ui.app.doc).unwrap();
        assert!(ui.app.doc.study.mesh.face_sizes.is_empty());
        assert!(ui.app.doc.study.face_checks.is_empty());
        assert!(ui.app.doc.dirty);
        assert_eq!(triangles(&ui.app.doc), coarse);
    }
}
