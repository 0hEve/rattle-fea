use rattle_core::{build_mesh, prepare, solve, Cancel, FaceSize, Geometry, Load, Mesh, Study};

// Give a small local mesh CAD-style end tags so these tests also run without Gmsh.
fn bar() -> (Study, Mesh) {
    let study: Study =
        serde_json::from_str(include_str!("../../../examples/bar-step.json")).unwrap();
    let mut mesh = build_mesh(
        &Geometry::Block {
            size_mm: [100., 10., 10.],
        },
        &study.mesh,
    )
    .unwrap();
    mesh.faces[0].id = "step:1".into();
    mesh.faces[1].id = "step:2".into();
    (study, mesh)
}

#[test]
fn legacy_study_round_trips_and_reused_tags_block_preparation_solve_and_save() {
    let (mut study, mut mesh) = bar();
    assert!(serde_json::to_value(&study)
        .unwrap()
        .get("face_checks")
        .is_none());
    prepare(&mesh, &study).unwrap();
    study.capture_face_checks(&mesh).unwrap();
    let saved = serde_json::to_value(&study).unwrap();
    assert_eq!(saved["face_checks"].as_array().unwrap().len(), 2);
    assert!(saved["face_checks"][0].get("triangles").is_none());
    let mut reopened: Study = serde_json::from_value(saved).unwrap();
    prepare(&mesh, &reopened).unwrap();

    mesh.faces[0].id = "step:2".into();
    mesh.faces[1].id = "step:1".into();
    let error = prepare(&mesh, &reopened).unwrap_err().to_string();
    assert!(
        error.contains("step:2") && error.contains("reselect"),
        "{error}"
    );
    assert!(solve(&mesh, &reopened, &Cancel::new(false), &|_, _| panic!()).is_err());
    assert!(reopened.capture_face_checks(&mesh).is_err());
    assert_eq!(reopened, study);
}

#[test]
fn capture_tracks_distinct_current_assignments_and_leaves_blocks_alone() {
    let (mut study, mesh) = bar();
    study.loads.push(Load::Pressure {
        face: "step:2".into(),
        mpa: 1.,
    });
    study.loads.push(Load::Gravity {
        acceleration_m_s2: [0., 0., -9.81],
    });
    study.capture_face_checks(&mesh).unwrap();
    assert_eq!(study.face_checks.len(), 2);
    study.face_checks[1].area_mm2 = 0.96;
    assert!(study.verify_face_checks(&mesh).is_err());
    study.loads = vec![Load::Pressure {
        face: "z+".into(),
        mpa: 2.,
    }];
    study.capture_face_checks(&mesh).unwrap();
    assert_eq!(study.face_checks.len(), 2);
    assert_eq!(study.face_checks[1].id, "z+");
    prepare(&mesh, &study).unwrap();
    study.loads.clear();
    study.constraints.clear();
    study.capture_face_checks(&mesh).unwrap();
    assert!(study.face_checks.is_empty());
    let mut block = Study::default();
    block.capture_face_checks(&mesh).unwrap();
    assert!(block.face_checks.is_empty());
}

#[test]
fn local_sizes_share_checks_with_loads_until_the_last_reference_is_removed() {
    let (mut study, mut mesh) = bar();
    mesh.faces[2].id = "step:3".into();
    study.capture_face_checks(&mesh).unwrap();
    // A prior save covered just the support and load. A new size can share a
    // checked face or introduce a face with no boundary condition at all.
    let size = |id: &str| FaceSize {
        face: id.into(),
        size_mm: 1.,
        distance_mm: 4.,
    };
    study.mesh.face_sizes = vec![size("step:2"), size("step:3")];
    prepare(&mesh, &study).unwrap();
    study.capture_face_checks(&mesh).unwrap();
    assert_eq!(study.face_checks.len(), 3);
    assert_eq!(
        study.assigned_face_ids().collect::<Vec<_>>(),
        ["step:1", "step:2"]
    );
    mesh.faces[2].id = "step:4".into();
    assert!(prepare(&mesh, &study)
        .unwrap_err()
        .to_string()
        .contains("step:3"));
    mesh.faces[2].id = "step:3".into();
    mesh.faces[2].normal[1] *= -1.;
    assert!(solve(&mesh, &study, &Cancel::new(false), &|_, _| panic!()).is_err());
    mesh.faces[2].normal[1] *= -1.;

    study.loads.clear();
    study.discard_unused_face_checks();
    assert_eq!(study.face_checks.len(), 3);
    study.mesh.face_sizes[0].size_mm = 0.5;
    mesh.faces[1].normal[0] *= -1.;
    assert!(study.verify_face_checks(&mesh).is_err());
    study.mesh.face_sizes.remove(0);
    study.discard_unused_face_checks();
    assert_eq!(study.face_checks.len(), 2);
    study.verify_face_checks(&mesh).unwrap();

    study.mesh.face_sizes.push(size("step:2"));
    study.capture_face_checks(&mesh).unwrap();
    assert_eq!(study.face_checks[1].normal, mesh.faces[1].normal);
    study.mesh.face_sizes.clear();
    study.discard_unused_face_checks();
    assert_eq!(study.face_checks.len(), 1);
    assert_eq!(study.face_checks[0].id, "step:1");
}

#[test]
fn small_remeshing_differences_pass_but_each_geometric_check_matters() {
    let (mut study, mut mesh) = bar();
    study.capture_face_checks(&mesh).unwrap();
    let check = &mut study.face_checks[1];
    check.area_mm2 *= 0.99;
    check.center_mm[1] += 0.01;
    check.min_mm[2] += 0.05;
    check.normal[2] += 0.001;
    study.verify_face_checks(&mesh).unwrap();

    let face = mesh.faces[1].clone();
    for change in [
        |f: &mut rattle_core::Face| f.area_mm2 *= 1.1,
        |f: &mut rattle_core::Face| f.center_mm[1] += 1.,
        |f: &mut rattle_core::Face| f.min_mm[2] += 1.,
        |f: &mut rattle_core::Face| f.max_mm[0] += 0.001,
        |f: &mut rattle_core::Face| f.normal[0] *= -1.,
        |f: &mut rattle_core::Face| f.id = "missing".into(),
    ] {
        mesh.faces[1] = face.clone();
        change(&mut mesh.faces[1]);
        assert!(study.verify_face_checks(&mesh).is_err());
    }
}
