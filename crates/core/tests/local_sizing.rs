use rattle_core::{
    build_mesh, prepare, FaceSize, Geometry, Load, Mesh, MeshSettings, Study, MAX_FACE_SIZES,
};
use serde_json::json;
use std::path::PathBuf;

fn setting(face: &str, size_mm: f64, distance_mm: f64) -> FaceSize {
    FaceSize {
        face: face.into(),
        size_mm,
        distance_mm,
    }
}

fn plate() -> Study {
    let mut study: Study =
        serde_json::from_str(include_str!("../../../examples/plate-local.json")).unwrap();
    let Geometry::Step { path } = &mut study.geometry else {
        panic!()
    };
    *path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples")
        .join(&*path);
    study
}

fn stl_plate() -> Study {
    let mut study = plate();
    let Geometry::Step { path } = &study.geometry else {
        unreachable!()
    };
    study.geometry = Geometry::Stl {
        path: path.with_extension("stl"),
        scale_to_mm: 1.,
    };
    study.mesh.face_sizes[0].face = "stl:8".into();
    study.constraints[0].face = "stl:2".into();
    study.loads = vec![Load::Force {
        face: "stl:7".into(),
        total_n: [1000., 0., 0.],
    }];
    study
}

fn rejected(study: &Study, expected: &str) {
    let error = build_mesh(&study.geometry, &study.mesh).unwrap_err();
    assert!(format!("{error:#}").contains(expected), "{error:#}");
}

#[test]
fn old_studies_stay_compact_and_local_sizes_round_trip_strictly() {
    let old: Study = serde_json::from_str(include_str!("../../../examples/plate.json")).unwrap();
    assert!(old.mesh.face_sizes.is_empty());
    assert!(serde_json::to_value(old).unwrap()["mesh"]
        .get("face_sizes")
        .is_none());
    let study = plate();
    let saved = serde_json::to_vec(&study).unwrap();
    assert_eq!(serde_json::from_slice::<Study>(&saved).unwrap(), study);
    let valid = &study.mesh.face_sizes[0];
    for entries in [
        json!([{"face":"step:7","size_mm":0.5}]),
        json!([{"face":"step:7","size_mm":0.5,"distance_mm":4,"unknown":0}]),
        json!([setting(&"x".repeat(4096), 0.5, 4.)]),
        json!(vec![valid; MAX_FACE_SIZES + 1]),
    ] {
        assert!(serde_json::from_value::<MeshSettings>(json!({"face_sizes":entries})).is_err());
    }
}

#[test]
fn rejects_unsupported_unsafe_and_conflicting_settings_before_import() {
    let mut study = plate();
    study.geometry = Geometry::Block { size_mm: [10.; 3] };
    rejected(&study, "face_sizes");
    study.geometry = Geometry::Step {
        path: "absent.step".into(),
    };
    for bad in [
        "",
        "step:",
        "stl:7",
        "step:0",
        "step:-1",
        "step:+1",
        "step:07",
        "step:7 ",
        "step:7\n",
        "step:2147483648",
        "step:7};Exit;",
    ] {
        study.mesh.face_sizes = vec![setting(bad, 0.5, 4.)];
        rejected(&study, "face_sizes[0].face");
    }
    for bad in [0., -1., f64::NAN, f64::INFINITY, 1e-20, 1e30] {
        study.mesh.face_sizes = vec![setting("step:7", bad, 4.)];
        rejected(&study, "face_sizes[0].size_mm");
        study.mesh.face_sizes = vec![setting("step:7", 0.5, bad)];
        rejected(&study, "face_sizes[0].distance_mm");
    }
    study.mesh.face_sizes = vec![setting("step:7", study.mesh.size_mm, 4.)];
    rejected(&study, "global size_mm");
    study.mesh.face_sizes = vec![setting("step:7", 0.5, 4.); MAX_FACE_SIZES + 1];
    rejected(&study, "at most");
    study.mesh.face_sizes.truncate(2);
    rejected(&study, "duplicate");
    study.mesh.face_sizes.truncate(1);
    study.mesh.min_size_mm = Some(0.6);
    rejected(&study, "min_size_mm");
    study.mesh.min_size_mm = Some(0.5);
    rejected(&study, "not found");
}

fn triangles(mesh: &Mesh, id: &str) -> usize {
    mesh.faces[mesh.face_index(id).unwrap()].triangles
}

#[test]
#[ignore = "requires native Gmsh with OpenCASCADE and HXT"]
fn local_bore_spacing_refines_step_and_stl_without_refining_the_whole_part() {
    for mut study in [plate(), stl_plate()] {
        // Isolate the explicit field from the curvature target on the faceted wall.
        study.mesh.curvature_samples = 0;
        let bore = &study.mesh.face_sizes[0].face;
        let end = &study.constraints[0].face;
        let mesh = |settings: &MeshSettings| build_mesh(&study.geometry, settings).unwrap();
        let mut plain = study.mesh.clone();
        plain.face_sizes.clear();
        let coarse = mesh(&plain);
        let local = mesh(&study.mesh);
        // A save made before local sizing guarded only the two ends.
        let mut saved = study.clone();
        saved.mesh = plain.clone();
        saved.capture_face_checks(&coarse).unwrap();
        assert_eq!(saved.face_checks.len(), 2);
        saved.mesh = study.mesh.clone();
        saved.capture_face_checks(&local).unwrap();
        assert_eq!(saved.face_checks.len(), 3);
        assert!(saved.face_checks.iter().any(|check| &check.id == bore));
        plain.size_mm = study.mesh.face_sizes[0].size_mm;
        let uniform = mesh(&plain);
        let ids = |m: &Mesh| m.faces.iter().map(|f| f.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&local), ids(&coarse));
        let wall = &local.faces[local.face_index(bore).unwrap()];
        assert!(wall.min_mm[0] > 15. && wall.max_mm[0] < 25.);
        assert!(wall.triangles > 5 * triangles(&coarse, bore));
        assert!(wall.triangles * 4 > 3 * triangles(&uniform, bore));
        assert!(triangles(&local, end) < 2 * triangles(&coarse, end));
        assert!(local.nodes.len() < uniform.nodes.len() / 4);
        saved.mesh.face_sizes[0].distance_mm = 10.;
        let wider = mesh(&saved.mesh);
        assert!(wider.nodes.len() > local.nodes.len() * 5 / 4);
        prepare(&wider, &saved).unwrap();

        let boundary = prepare(&local, &study).unwrap();
        let mut total = 0.;
        for (i, &[x, _, _]) in local.nodes.iter().enumerate() {
            assert_eq!(boundary.fixed[i], [x.abs() < 1e-7; 3]);
            let [fx, fy, fz] = boundary.forces[i];
            assert_eq!(fx > 0., (x - 40.).abs() < 1e-7);
            assert_eq!([fy, fz], [0.; 2]);
            total += fx;
        }
        assert!((total - 1000.).abs() < 1e-8);
        println!(
            "{bore}: coarse, local, uniform (nodes, bore triangles): {:?}",
            [&coarse, &local, &uniform].map(|m| (m.nodes.len(), triangles(m, bore)))
        );
    }
}

#[test]
#[ignore = "requires native Gmsh with OpenCASCADE and HXT"]
fn reused_stl_tag_on_a_size_only_bore_requires_reselection() {
    let mut study = stl_plate();
    let original = build_mesh(&study.geometry, &study.mesh).unwrap();
    study.capture_face_checks(&original).unwrap();
    let saved = serde_json::to_vec(&study).unwrap();
    let mut reopened: Study = serde_json::from_slice(&saved).unwrap();
    reopened.mesh.feature_angle_deg = 5.;
    let changed = build_mesh(&reopened.geometry, &reopened.mesh).unwrap();
    let area = |mesh: &Mesh| mesh.faces[mesh.face_index("stl:8").unwrap()].area_mm2;
    assert!(area(&original) > 140. && area(&changed) < 2.);
    let error = prepare(&changed, &reopened).unwrap_err().to_string();
    assert!(
        error.contains("stl:8") && error.contains("reselect"),
        "{error}"
    );
    assert!(reopened.capture_face_checks(&changed).is_err());
    assert_eq!(reopened.face_checks, study.face_checks);

    // Both end faces still match. Clearing only the stale size is sufficient.
    reopened.mesh.face_sizes.clear();
    reopened.discard_unused_face_checks();
    assert_eq!(reopened.face_checks.len(), 2);
    let plain = build_mesh(&reopened.geometry, &reopened.mesh).unwrap();
    prepare(&plain, &reopened).unwrap();
    reopened.mesh.face_sizes = study.mesh.face_sizes;
    reopened.capture_face_checks(&changed).unwrap();
    prepare(&changed, &reopened).unwrap();
}

#[test]
#[ignore = "requires native Gmsh with OpenCASCADE and HXT"]
fn overlapping_fields_use_the_finer_target_in_either_order() {
    let mut study = plate();
    // A very short ramp on the top face needs a surface target between distance samples.
    study.mesh.face_sizes.push(setting("step:3", 0.8, 0.01));
    for _ in 0..2 {
        let mesh = build_mesh(&study.geometry, &study.mesh).unwrap();
        assert!(triangles(&mesh, "step:7") > 1100);
        assert!(triangles(&mesh, "step:3") > 2500);
        assert!(triangles(&mesh, "step:5") < 1500);
        study.mesh.face_sizes.reverse();
    }
}

#[test]
#[ignore = "requires native Gmsh with OpenCASCADE and HXT"]
fn unknown_faces_and_excessive_local_requests_fail_cleanly() {
    let mut study = plate();
    for (local, expected) in [
        (setting("step:999999", 0.5, 4.), "Unknown face step:999999"),
        (setting("step:7", 1e-8, 4.), "face_sizes too fine"),
        (setting("step:7", 0.045, 10_000.), "face_sizes too fine"),
    ] {
        study.mesh.face_sizes = vec![local];
        rejected(&study, expected);
    }
    study.mesh.face_sizes = vec![setting("step:7", 0.5, 4.)];
    for limit in [1500, 2000] {
        study.mesh.max_nodes = limit;
        rejected(&study, &format!("max_nodes={limit}"));
    }

    // Classification replaces the original skin. The first patch has tag 2,
    // so testing a tag against the number of faces would accept the wrong ID.
    let Geometry::Step { path } = study.geometry else {
        unreachable!()
    };
    study.geometry = Geometry::Stl {
        path: path.with_extension("stl"),
        scale_to_mm: 1.,
    };
    study.mesh.face_sizes[0].face = "stl:1".into();
    rejected(&study, "Unknown face stl:1");
    study.mesh.face_sizes[0] = setting("stl:8", 1e-8, 4.);
    rejected(&study, "face_sizes too fine");
}
