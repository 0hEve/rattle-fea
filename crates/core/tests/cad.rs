use rattle_core::{
    build_mesh, mesh_stats, prepare, Constraint, Geometry, Load, Mesh, MeshSettings, Study, V3,
};
use std::collections::HashMap;
use std::f64::consts::PI;
use std::fs;
use std::path::PathBuf;

fn example(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/cad")
        .join(name)
}

fn step(name: &str) -> Geometry {
    Geometry::Step {
        path: example(name),
    }
}

fn stl(name: &str, scale_to_mm: f64) -> Geometry {
    Geometry::Stl {
        path: example(name),
        scale_to_mm,
    }
}

fn error(geometry: &Geometry, settings: &MeshSettings, message: &str) {
    let err = build_mesh(geometry, settings).unwrap_err();
    assert!(
        format!("{err:#}").contains(message),
        "Expected {message:?} in {err:#}"
    );
}

#[test]
fn rejects_bad_settings_before_launching_gmsh() {
    let settings = MeshSettings::default();
    for scale in [0., -1., f64::INFINITY, f64::NAN] {
        error(&stl("bar.stl", scale), &settings, "scale_to_mm");
    }
    error(&step("bar.stl"), &settings, ".stp");
    error(&stl("malicious.geo", 1.), &settings, ".stl");
    error(&step("not-present.step"), &settings, "not found");
    for (invalid, key) in [
        (
            MeshSettings {
                size_mm: f64::NAN,
                ..settings.clone()
            },
            "size_mm",
        ),
        (
            MeshSettings {
                min_size_mm: Some(5.),
                ..settings.clone()
            },
            "min_size_mm",
        ),
        (
            MeshSettings {
                divisions: Some([3; 3]),
                ..settings.clone()
            },
            "divisions",
        ),
        (
            MeshSettings {
                feature_angle_deg: 181.,
                ..settings.clone()
            },
            "feature_angle_deg",
        ),
        (
            MeshSettings {
                max_nodes: 0,
                ..settings.clone()
            },
            "max_nodes",
        ),
        (
            MeshSettings {
                curvature_samples: usize::MAX,
                ..settings.clone()
            },
            "curvature_samples",
        ),
    ] {
        error(&step("bar.step"), &invalid, key);
    }
}

#[test]
fn rejects_damaged_and_disconnected_stl_before_meshing() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("bad.StL");
    let run = |data: &[u8], message| {
        fs::write(&path, data).unwrap();
        error(
            &Geometry::Stl {
                path: path.clone(),
                scale_to_mm: 1.,
            },
            &MeshSettings::default(),
            message,
        );
    };
    let ascii = fs::read_to_string(example("bar.stl"))
        .unwrap()
        .replace("\r\n", "\n");
    let first = &ascii[ascii.find("facet normal").unwrap()..ascii.find("endfacet").unwrap() + 8];
    run(ascii.replacen(first, "", 1).as_bytes(), "watertight");
    run(
        ascii
            .replacen(
                first,
                &first.repeat(2).replace("endfacetfacet", "endfacet\nfacet"),
                1,
            )
            .as_bytes(),
        "watertight",
    );
    run(ascii.replacen("0 5 5", "0 0 0", 1).as_bytes(), "degenerate");
    run(
        ascii.replacen("0 5 5", "0 NaN 5", 1).as_bytes(),
        "Non-finite",
    );
    let reversed = ascii.replacen(
        "vertex 0 0 0\n    vertex 0 0 10",
        "vertex 0 0 10\n    vertex 0 0 0",
        1,
    );
    assert_ne!(reversed, ascii, "expected to reverse the first STL facet");
    run(reversed.as_bytes(), "winding");
    run(reversed.replace('\n', "\r\n").as_bytes(), "winding");
    let mut binary = fs::read(example("bar-binary.stl")).unwrap();
    run(&binary[..binary.len() - 1], "binary STL");
    let count = u32::from_le_bytes(binary[80..84].try_into().unwrap());
    let mut second = binary[84..].to_vec();
    for record in second.as_chunks_mut::<50>().0 {
        for p in record[12..48].as_chunks_mut::<12>().0 {
            let x = f32::from_le_bytes(p[..4].try_into().unwrap());
            p[..4].copy_from_slice(&(x + 150.).to_le_bytes());
        }
    }
    binary[80..84].copy_from_slice(&(count * 2).to_le_bytes());
    binary.extend(second);
    run(&binary, "disconnected");
}

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn det([a, b, c]: V3, [d, e, f]: V3, [g, h, i]: V3) -> f64 {
    a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g)
}

/// Reconstruct incidence independently from every tetrahedron and verify the
/// exact outward boundary, including the inward-facing wall of a through hole.
fn verify(mesh: &Mesh) {
    assert!(mesh.grid.is_none());
    let mut adjacency: HashMap<[u32; 3], Vec<usize>> = HashMap::new();
    for (i, &tet) in mesh.tets.iter().enumerate() {
        let [a, b, c, d] = mesh.vertices(tet);
        assert!(det(sub(b, a), sub(c, a), sub(d, a)) > 0.);
        for omit in 0..4 {
            let mut ids = tet;
            ids.swap(omit, 3);
            let mut side = [ids[0], ids[1], ids[2]];
            side.sort_unstable();
            adjacency.entry(side).or_default().push(i);
        }
    }
    let mut counts = vec![0; mesh.faces.len()];
    for facet in &mesh.facets {
        counts[facet.face as usize] += 1;
        let mut side = facet.nodes;
        side.sort_unstable();
        assert_eq!(adjacency.remove(&side).unwrap(), [facet.owner as usize]);
        let [a, b, c] = facet.nodes.map(|i| mesh.nodes[i as usize]);
        let other = mesh.tets[facet.owner as usize]
            .into_iter()
            .find(|i| !side.contains(i))
            .unwrap();
        assert!(det(sub(b, a), sub(c, a), sub(mesh.nodes[other as usize], a)) < 0.);
    }
    assert!(adjacency.values().all(|v| v.len() == 2));
    assert!(mesh
        .faces
        .iter()
        .zip(counts)
        .all(|(f, n)| f.triangles == n && n > 0 && f.area_mm2 > 0.));
}

#[test]
#[ignore = "requires native Gmsh with OpenCASCADE and HXT"]
fn step_bore_preserves_curvature_and_ids_under_refinement() {
    let part = step("plate.step");
    let coarse = build_mesh(
        &part,
        &MeshSettings {
            min_size_mm: Some(4.),
            optimize: false,
            ..Default::default()
        },
    )
    .unwrap();
    let settings = MeshSettings {
        curvature_samples: 32,
        ..Default::default()
    };
    let fine = build_mesh(&part, &settings).unwrap();
    let ids = |m: &Mesh| m.faces.iter().map(|f| f.id.clone()).collect::<Vec<_>>();
    assert_eq!(ids(&fine), ids(&coarse));
    assert_eq!(fine.faces.len(), 7);
    assert!(fine.faces.iter().all(|f| f.id.starts_with("step:")));
    assert!(fine.nodes.len() > coarse.nodes.len());
    verify(&fine);
    let bore = fine
        .faces
        .iter()
        .position(|f| f.min_mm[0] > 15. && f.max_mm[0] < 25.)
        .unwrap();
    let face = &fine.faces[bore];
    let bore_error = |m: &Mesh| (m.faces[bore].area_mm2 / (2. * PI * 4. * 6.) - 1.).abs();
    let warns = |m: &Mesh| {
        m.warnings
            .iter()
            .any(|w| w.contains("STEP face area") && w.contains(&face.id))
    };
    assert_eq!(warns(&coarse), bore_error(&coarse) > 0.02);
    assert!(bore_error(&fine) < 0.01);
    assert!(!warns(&fine));
    for f in fine.facets.iter().filter(|f| f.face as usize == bore) {
        let [a, b, c] = f.nodes.map(|n| fine.nodes[n as usize]);
        for [x, y, _] in [a, b, c] {
            assert!(((x - 20.).hypot(y - 12.) - 4.).abs() < 1e-6);
        }
        assert!(det(sub(b, a), sub(c, a), sub([20., 12., 3.], a)) > 0.);
    }
    // Positive pressure pushes away from the bore axis into the plate,
    // even though the curved face has a near-zero average normal.
    let support = fine.faces.iter().find(|f| f.normal[0] < -0.99).unwrap();
    let study = Study {
        geometry: part,
        mesh: settings,
        constraints: vec![Constraint {
            face: support.id.clone(),
            lock: [true; 3],
        }],
        loads: vec![Load::Pressure {
            face: face.id.clone(),
            mpa: 1.,
        }],
        ..Default::default()
    };
    let boundary = prepare(&fine, &study).unwrap();
    let mut radial = 0.;
    for (&[x, y, _], [fx, fy, fz]) in fine.nodes.iter().zip(boundary.forces) {
        if [fx, fy, fz] != [0.; 3] {
            let r = (x - 20.).hypot(y - 12.);
            let projected = ((x - 20.) * fx + (y - 12.) * fy) / r;
            assert!((r - 4.).abs() < 1e-6 && projected > 0.);
            radial += projected;
        }
    }
    assert!((radial / face.area_mm2 - 1.).abs() < 0.01);
    let volume = mesh_stats(&fine).unwrap().volume_mm3;
    assert!((volume / (6. * (40. * 24. - PI * 16.)) - 1.).abs() < 0.001);
}

#[test]
#[ignore = "requires native Gmsh with OpenCASCADE and HXT"]
fn step_units_and_paths_and_stl_scale_match_the_bar() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("part with spaces; $prototype.STP");
    let cm = fs::read_to_string(example("bar.step"))
        .unwrap()
        .replace(".MILLI.,.METRE.", ".CENTI.,.METRE.");
    fs::write(&path, cm).unwrap();
    let mut binary = fs::read(example("bar-binary.stl")).unwrap();
    binary[..5].copy_from_slice(b"solid");
    let bin_path = folder.path().join("solid.STL");
    fs::write(&bin_path, binary).unwrap();
    for (part, scale) in [
        (step("bar.step"), 1.),
        (Geometry::Step { path }, 10.),
        (stl("bar.stl", 0.5), 0.5),
        (
            Geometry::Stl {
                path: bin_path,
                scale_to_mm: 25.4,
            },
            25.4,
        ),
    ] {
        let mesh = build_mesh(
            &part,
            &MeshSettings {
                size_mm: 4. * scale,
                ..Default::default()
            },
        )
        .unwrap();
        let stats = mesh_stats(&mesh).unwrap();
        verify(&mesh);
        assert_eq!(mesh.faces.len(), 6);
        assert!(mesh.warnings.iter().any(|w| w.contains("heuristic")));
        assert!(!mesh.warnings.iter().any(|w| w.contains("Mesh vs")));
        assert!((stats.volume_mm3 / (10_000. * scale.powi(3)) - 1.).abs() < 1e-8);
        let end = mesh.faces.iter().find(|f| f.normal[0] > 0.99999).unwrap();
        assert!((end.center_mm[0] - 100. * scale).abs() < 1e-7);
        assert!((end.area_mm2 / (100. * scale * scale) - 1.).abs() < 1e-8);
    }
}

#[test]
#[ignore = "requires native Gmsh with OpenCASCADE and HXT"]
fn stl_bore_survives_classification_and_angle_controls_patches() {
    let part = stl("plate.stl", 1.);
    let settings = MeshSettings {
        min_size_mm: Some(1.),
        ..Default::default()
    };
    let mesh = build_mesh(&part, &settings).unwrap();
    verify(&mesh);
    assert!(mesh.faces.len() >= 7 && mesh.faces.iter().all(|f| f.id.starts_with("stl:")));
    assert!(!mesh.warnings.iter().any(|w| w.contains("STEP face area")));
    let volume = mesh_stats(&mesh).unwrap().volume_mm3;
    assert!((volume / (6. * (40. * 24. - PI * 16.)) - 1.).abs() < 0.01);
    assert!(mesh
        .faces
        .iter()
        .any(|f| f.min_mm[0] > 15. && f.max_mm[0] < 25.));
    let sharp = build_mesh(
        &part,
        &MeshSettings {
            feature_angle_deg: 5.,
            ..settings
        },
    )
    .unwrap();
    assert!(sharp.faces.len() > mesh.faces.len());
}

#[test]
#[ignore = "requires native Gmsh with OpenCASCADE and HXT"]
fn rejects_open_step_multiple_solids_and_excess_nodes() {
    let settings = MeshSettings::default();
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("part.step");
    let run = |data: &str, message| {
        fs::write(&path, data).unwrap();
        error(&Geometry::Step { path: path.clone() }, &settings, message);
    };
    run("This is not a STEP file", "Gmsh STEP import failed");
    let bar = fs::read_to_string(example("bar.step")).unwrap();
    run(
        &bar.replace(
            "ADVANCED_BREP_SHAPE_REPRESENTATION",
            "MANIFOLD_SURFACE_SHAPE_REPRESENTATION",
        )
        .replace(
            "MANIFOLD_SOLID_BREP('',#16)",
            "SHELL_BASED_SURFACE_MODEL('',(#16))",
        ),
        "found 0",
    );
    run(
        &bar.replace("(#11,#15)", "(#11,#15,#900)").replace(
            "#15 = MANIFOLD_SOLID_BREP",
            "#900 = MANIFOLD_SOLID_BREP('',#16);\n#15 = MANIFOLD_SOLID_BREP",
        ),
        "found 2",
    );
    // At 2.5 mm the surface uses about 870 nodes and the volume about 1100.
    // Changing the cap should stop at the right stage on either Gmsh version.
    for (max_nodes, stage) in [(20, "preflight"), (200, "surface"), (980, "volume")] {
        let err = build_mesh(
            &step("bar.step"),
            &MeshSettings {
                max_nodes,
                size_mm: 2.5,
                ..Default::default()
            },
        )
        .unwrap_err();
        let limit = err
            .downcast_ref::<rattle_core::mesh::NodeLimit>()
            .expect("node limit");
        assert_eq!(limit.stage, stage);
        assert_eq!(limit.max_nodes, max_nodes);
        assert_eq!(limit.observed_nodes.is_none(), stage == "preflight");
        if let Some(count) = limit.observed_nodes {
            assert!(count > max_nodes);
            assert!(err.to_string().contains(&count.to_string()));
        }
    }
}

#[test]
#[ignore = "requires native Gmsh with OpenCASCADE and HXT"]
fn closed_curved_stl_can_be_split_into_meshable_patches() {
    let settings = MeshSettings {
        size_mm: 2.,
        min_size_mm: Some(1.),
        feature_angle_deg: 60.,
        ..Default::default()
    };
    let mesh = build_mesh(&stl("sphere.stl", 1.), &settings).unwrap();
    verify(&mesh);
    assert!(mesh.faces.len() >= 2);
    let volume = mesh_stats(&mesh).unwrap().volume_mm3;
    assert!((volume / (4. * PI * 1000. / 3.) - 1.).abs() < 0.06);
}

#[test]
fn rejects_intersecting_stl_despite_paired_edges() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("intersecting.stl");
    let bar = fs::read_to_string(example("bar.stl")).unwrap();
    fs::write(&path, bar.replace("vertex 100 0 0", "vertex -12 3 4")).unwrap();
    error(
        &Geometry::Stl {
            path,
            scale_to_mm: 1.,
        },
        &MeshSettings::default(),
        "STL self-intersection at triangles",
    );
}

#[path = "cad/stl_planes.rs"]
mod stl_planes;
