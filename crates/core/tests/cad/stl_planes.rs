use super::*;
use rattle_core::FaceSize;
use serde_json::json;

#[test]
fn separation_is_opt_in_and_stl_only() {
    for value in [json!({}), json!({"split_stl_planes":false})] {
        let settings: MeshSettings = serde_json::from_value(value).unwrap();
        assert_eq!(settings, MeshSettings::default());
        assert!(serde_json::to_value(settings)
            .unwrap()
            .get("split_stl_planes")
            .is_none());
    }
    let settings: MeshSettings = serde_json::from_value(json!({"split_stl_planes":true})).unwrap();
    assert!(settings.split_stl_planes);
    assert_eq!(
        serde_json::to_value(&settings).unwrap()["split_stl_planes"],
        true
    );
    assert!(serde_json::from_value::<MeshSettings>(json!({"split_stl_planes":1})).is_err());
    for part in [step("bar.step"), Geometry::Block { size_mm: [10.; 3] }] {
        error(&part, &settings, "split_stl_planes");
    }
}

#[test]
#[ignore = "requires native Gmsh with HXT"]
fn splitting_keeps_the_six_bar_faces() {
    let settings = MeshSettings {
        split_stl_planes: true,
        ..Default::default()
    };
    for name in ["bar.stl", "bar-binary.stl"] {
        let mesh = build_mesh(&stl(name, 1.), &settings).unwrap();
        verify(&mesh);
        assert_eq!(mesh.faces.len(), 6);
        assert!((mesh_stats(&mesh).unwrap().volume_mm3 - 10_000.).abs() < 1e-6);
        for f in &mesh.faces {
            let expected = if f.normal[0].abs() > 0.99 {
                100.
            } else {
                1000.
            };
            assert!((f.area_mm2 - expected).abs() < 1e-6);
        }
    }
}

// Revolve a grooved washer around Y. The two flat rings are coplanar but
// disconnected. A shallow groove and a quarter round meet them below 40°.
// Each ring has a hole and no interior vertices. The wall is a strip of quads.
fn washer(path: PathBuf) -> Geometry {
    const N: usize = 48;
    let q = 0.75_f64.sqrt();
    let profile = [
        (2., -3.),
        (4., -3.),
        (4.5, -2.875),
        (5., -3.),
        (7., -3.),
        (7.5, -2. - q),
        (7. + q, -2.5),
        (8., -2.),
        (8., 3.),
        (2., 3.),
    ];
    let point = |i: usize, k: usize| {
        let (r, y) = profile[i % profile.len()];
        let angle = 2. * PI * (k % N) as f64 / N as f64;
        [r * angle.cos(), y, r * angle.sin()]
    };
    let mut bytes = vec![0; 80];
    bytes.extend(((2 * N * profile.len()) as u32).to_le_bytes());
    for i in 0..profile.len() {
        for k in 0..N {
            let (a, b) = (point(i, k), point(i + 1, k));
            let (c, d) = (point(i + 1, k + 1), point(i, k + 1));
            for tri in [[a, b, c], [a, c, d]] {
                bytes.extend([0; 12]);
                for v in tri.into_iter().flatten() {
                    bytes.extend((v as f32).to_le_bytes());
                }
                bytes.extend([0; 2]);
            }
        }
    }
    fs::write(&path, bytes).unwrap();
    Geometry::Stl {
        path,
        scale_to_mm: 1.,
    }
}

#[test]
#[ignore = "requires native Gmsh with HXT"]
fn tangent_round_and_groove_stay_off_the_loaded_ring_during_refinement() {
    let dir = tempfile::tempdir().unwrap();
    let part = washer(dir.path().join("washer.stl"));
    let mut settings = MeshSettings {
        size_mm: 0.8,
        min_size_mm: Some(0.25),
        curvature_samples: 0,
        ..Default::default()
    };
    let old = build_mesh(&part, &settings).unwrap();
    assert_eq!(old.faces.len(), 3);
    assert!(old.faces.iter().all(|f| f.normal[1] > -0.99));

    settings.split_stl_planes = true;
    let mesh = build_mesh(&part, &settings).unwrap();
    verify(&mesh);
    assert_eq!(mesh.faces.len(), 6);
    let mut rings: Vec<_> = mesh
        .faces
        .iter()
        .filter(|f| f.normal[1] < -0.99999)
        .collect();
    rings.sort_by(|a, b| a.area_mm2.total_cmp(&b.area_mm2));
    assert_eq!(rings.len(), 2);
    let (inner, outer) = (rings[0], rings[1]);
    assert!((inner.area_mm2 / (12. * PI) - 1.).abs() < 0.01);
    assert!((outer.area_mm2 / (24. * PI) - 1.).abs() < 0.01);

    let mut study = Study {
        geometry: part,
        mesh: settings,
        constraints: vec![Constraint {
            face: inner.id.clone(),
            lock: [true; 3],
        }],
        loads: vec![Load::Pressure {
            face: outer.id.clone(),
            mpa: 1000. / outer.area_mm2,
        }],
        ..Default::default()
    };
    study.capture_face_checks(&mesh).unwrap();
    assert!(study.verify_face_checks(&old).is_err());
    let mut local = study.clone();
    local.mesh.face_sizes.push(FaceSize {
        face: outer.id.clone(),
        size_mm: 0.35,
        distance_mm: 1.5,
    });
    let saved = serde_json::to_vec(&local).unwrap();
    let reopened: Study = serde_json::from_slice(&saved).unwrap();
    assert_eq!(local, reopened);
    let fine = build_mesh(&reopened.geometry, &reopened.mesh).unwrap();
    verify(&fine);
    let refined = &fine.faces[fine.face_index(&outer.id).unwrap()];
    assert!(refined.triangles > 2 * outer.triangles);
    for (m, setup) in [(&mesh, &study), (&fine, &reopened)] {
        let bc = prepare(m, setup).unwrap();
        // The hole centre must lie outside each front triangle. Winding
        // about -Y is counterclockwise in the XZ projection.
        for facet in &m.facets {
            let [a, b, c] = facet.nodes.map(|n| m.nodes[n as usize]);
            if [a, b, c].iter().all(|p| (p[1] + 3.).abs() < 1e-6) {
                assert!([(a, b), (b, c), (c, a)]
                    .into_iter()
                    .any(|(p, q)| p[0] * q[2] < p[2] * q[0]));
            }
        }
        let mut y = 0.;
        for (i, &[x, depth, z]) in m.nodes.iter().enumerate() {
            let [fx, fy, fz] = bc.forces[i];
            if bc.fixed[i][1] {
                assert!((depth + 3.).abs() < 1e-6 && (1.95..4.05).contains(&x.hypot(z)));
            }
            if fy != 0. {
                assert!((depth + 3.).abs() < 1e-6 && (4.95..7.05).contains(&x.hypot(z)));
                assert!(fy > 0. && fx.abs() + fz.abs() < 1e-8);
                y += fy;
            }
        }
        let area = m.faces[m.face_index(&outer.id).unwrap()].area_mm2;
        assert!((y - 1000. * area / outer.area_mm2).abs() < 1e-8);
    }
}
