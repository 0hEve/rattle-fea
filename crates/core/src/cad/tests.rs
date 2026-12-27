use super::{gmsh, msh::read, warn_resolution, warn_step_areas};
use crate::{
    build_mesh, mesh_stats, solve, Cancel, Constraint, FaceSize, Geometry, Load, Mesh,
    MeshSettings, Study, V3,
};
use std::{fs, process::Command};

const TETRA: [V3; 4] = [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];

fn parse(
    nodes: &[V3],
    surface: &[[u32; 3]],
    tet: [u32; 4],
) -> anyhow::Result<(Mesh, Vec<String>, f64)> {
    let mut b = format!(
        "$MeshFormat\n2.2 1 8\n\x01\0\0\0\n$EndMeshFormat\n$Nodes\n{}\n",
        nodes.len()
    )
    .into_bytes();
    for (i, p) in nodes.iter().enumerate().rev() {
        b.extend((i as u32 + 1).to_le_bytes());
        for v in p {
            b.extend(v.to_le_bytes());
        }
    }
    b.extend(format!("\n$EndNodes\n$Elements\n{}\n", surface.len() + 1).bytes());
    let mut add = |ns: &[u32]| b.extend(ns.iter().flat_map(|x| x.to_le_bytes()));
    add(&[2, surface.len() as u32, 2]);
    for (i, &[a, b, c]) in surface.iter().enumerate() {
        add(&[i as u32 + 1, 0, [73, 4, 73, 9, 10][i], a, b, c]);
    }
    add(&[4, 1, 2, 6, 0, 1]);
    add(&tet);
    b.extend(b"\n$EndElements\n");
    read(&b[..], 5, "step")
}

const SURFACE: [[u32; 3]; 4] = [[1, 2, 3], [1, 2, 4], [1, 3, 4], [2, 3, 4]];

#[test]
fn signed_tet_and_real_surface_tags_survive_shuffled_records() {
    let (mesh, ids, volume) = parse(&TETRA, &SURFACE, [1, 2, 4, 3]).unwrap();
    assert_eq!(volume, 1. / 6.);
    assert_eq!(ids, ["step:4", "step:9", "step:73"]);
    assert_eq!(mesh.nodes, TETRA);
    assert_eq!(mesh.tets, [[0, 1, 2, 3]]);
    assert_eq!(
        mesh.facets.iter().map(|f| f.face).collect::<Vec<_>>(),
        [2, 0, 2, 1]
    );
    assert!(mesh.facets.iter().all(|f| f.owner == 0));
    assert_eq!(mesh.facets[0].nodes, [0, 2, 1]);
}

#[test]
fn import_reports_low_quality_once_even_after_reorienting_a_tet() {
    let mut nodes = TETRA;
    nodes[3][2] = 1e-4;
    let (mesh, _, volume) = parse(&nodes, &SURFACE, [1, 2, 4, 3]).unwrap();
    assert_eq!(mesh.warnings.len(), 1);
    assert!(mesh.warnings[0].contains("quality at element 0"));
    let stats = mesh_stats(&mesh).unwrap();
    assert_eq!(stats.warnings, mesh.warnings);
    assert_eq!(stats.volume_mm3, volume);
}

#[test]
fn source_measurements_are_positive_finite_and_complete() {
    for bad in [
        "", "1 2", "1 2 NaN", "1 inf 2", "-1 2 3", "1 0 2", "1 2 3 4",
    ] {
        assert!(gmsh::source_measures(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn step_areas_match_sparse_ids_and_report_only_the_largest_errors() {
    let check = |areas: [f64; 3], text: &str| {
        let (mut mesh, ids, _) = parse(&TETRA, &SURFACE, [1, 2, 3, 4]).unwrap();
        crate::mesh::describe_faces(&mut mesh, &ids).unwrap();
        for (face, area) in mesh.faces.iter_mut().zip(areas) {
            face.area_mm2 = area;
        }
        warn_step_areas(&mut mesh, text.as_bytes()).map(|()| mesh.warnings)
    };
    let source = "step:73 300 step:4 100 \r\nstep:9 200 ";
    assert!(check([102., 196., 300.], source).unwrap().is_empty());
    let warnings = check([97., 220., 225.], source).unwrap();
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].contains("3 faces"));
    assert!(warnings[0].contains("step:73 -25.0%, step:9 +10.0%"));
    assert!(!warnings[0].contains("step:4"));
    for bad in [
        "",
        "step:4 100",
        "step:1 1",
        "step:9",
        "step:9 0",
        "step:9 NaN",
    ] {
        let text = format!("step:4 100 step:73 300 {bad}");
        assert!(check([100., 200., 300.], &text).is_err(), "{bad:?}");
    }
}

#[test]
fn resolution_checks_both_measures_in_both_directions_and_separates_sizing() {
    let check = |volume, area, size| {
        let mut warnings = Vec::new();
        let source = gmsh::source_measures("100 200 12\r\n").unwrap();
        warn_resolution(&mut warnings, "stl", source, volume, area, size);
        warnings
    };
    assert!(check(98., 204., 4.).is_empty());
    for (volume, area, difference) in [
        (97., 200., "-3.0%"),
        (103., 200., "+3.0%"),
        (100., 194., "-3.0%"),
        (100., 206., "+3.0%"),
    ] {
        let warnings = check(volume, area, 4.);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("STL") && warnings[0].contains(difference));
        assert!(warnings[0].contains("min_size_mm") && warnings[0].contains("STL facets"));
    }
    let sizing = check(100., 200., 4.1);
    assert_eq!(sizing.len(), 1);
    assert!(sizing[0].contains("heuristic") && sizing[0].contains("size_mm"));
}

#[test]
fn missing_duplicate_or_invalid_cells_are_rejected() {
    let tet = [1, 2, 3, 4];
    assert!(parse(&TETRA, &SURFACE[..3], tet).is_err());
    let mut duplicate = SURFACE.to_vec();
    duplicate.push(SURFACE[0]);
    assert!(parse(&TETRA, &duplicate, tet).is_err());
    assert!(parse(&TETRA, &SURFACE, [1, 2, 3, 0]).is_err());
    assert!(parse(&TETRA, &SURFACE, [1, 2, 3, 5]).is_err());
    assert!(parse(&TETRA, &SURFACE, [1, 2, 3, 1]).is_err());
    let mut bad = TETRA;
    bad[3][2] = f64::INFINITY;
    assert!(parse(&bad, &SURFACE, tet).is_err());
}

#[test]
fn node_limit_is_checked_before_reading_or_allocating_node_records() {
    let b = b"$MeshFormat\n2.2 1 8\n\x01\0\0\0\n$EndMeshFormat\n$Nodes\n4294967295\n";
    let err = read(&b[..], 100, "step").unwrap_err().to_string();
    assert!(err.contains("max_nodes=100"), "{err}");
}

// Generate small analytic fixtures privately with the same Gmsh as the importer.
fn step_fixture(dir: &tempfile::TempDir, solid: &str) -> Geometry {
    let geo = format!(
        "General.AbortOnError = 4;\nSetFactory(\"OpenCASCADE\");\n{solid}\nSave \"part.step\";\n"
    );
    fs::write(dir.path().join("shape.geo"), geo).unwrap();
    let status = Command::new(gmsh::locate().unwrap())
        .current_dir(dir.path())
        .args([
            "-nopopup",
            "-nt",
            "1",
            "-v",
            "2",
            "-parse_and_exit",
            "shape.geo",
        ])
        .status()
        .unwrap();
    assert!(status.success());
    Geometry::Step {
        path: dir.path().join("part.step"),
    }
}

#[test]
#[ignore = "requires native Gmsh with OpenCASCADE and HXT"]
fn pressure_patch_warns_despite_accurate_solid_totals_and_clears_on_refinement() {
    fn patch(mesh: &Mesh) -> &crate::Face {
        mesh.faces.iter().find(|f| f.min_mm[2] > 27.99).unwrap()
    }

    let dir = tempfile::tempdir().unwrap();
    let geometry = step_fixture(
        &dir,
        "Box(1)={0,0,0,80,40,20};
         Cylinder(2)={40,20,20,0,0,8,2};
         BooleanUnion{Volume{1}; Delete;}{Volume{2}; Delete;}",
    );
    let settings = MeshSettings {
        min_size_mm: Some(4.),
        ..Default::default()
    };
    let mesh = build_mesh(&geometry, &settings).unwrap();
    let top = patch(&mesh);
    let base = mesh.faces.iter().find(|f| f.max_mm[2] < 1e-8).unwrap();
    let exact = 4. * std::f64::consts::PI;
    let stats = mesh_stats(&mesh).unwrap();
    let area: f64 = mesh.faces.iter().map(|f| f.area_mm2).sum();
    assert!((stats.volume_mm3 / (64_000. + 8. * exact) - 1.).abs() < 0.001);
    assert!((area / (11_200. + 32. * std::f64::consts::PI) - 1.).abs() < 0.001);
    assert!(top.area_mm2 < 0.9 * exact);
    assert_eq!(stats.warnings, mesh.warnings);
    let warning = &mesh.warnings[0];
    assert!(warning.contains(&format!("{} -", top.id)) && warning.contains("pressure"));
    let study = Study {
        geometry,
        mesh: settings,
        constraints: vec![Constraint {
            face: base.id.clone(),
            lock: [true; 3],
        }],
        loads: vec![Load::Pressure {
            face: top.id.clone(),
            mpa: 2.,
        }],
        ..Default::default()
    };
    let solved = solve(&mesh, &study, &Cancel::new(false), &|_, _| {}).unwrap();
    assert!((solved.summary.applied_n[2] + 2. * top.area_mm2).abs() < 1e-8);
    assert!(solved.summary.warnings.contains(warning));

    let refined = MeshSettings {
        curvature_samples: 40,
        ..Default::default()
    };
    let fine = build_mesh(&study.geometry, &refined).unwrap();
    assert!((patch(&fine).area_mm2 / exact - 1.).abs() < 0.01);
    assert!(!fine.warnings.iter().any(|w| w.contains("STEP face area")));
}

#[test]
#[ignore = "requires native Gmsh with OpenCASCADE and HXT"]
fn many_small_bores_share_one_bounded_warning_across_area_batches() {
    let dir = tempfile::tempdir().unwrap();
    let geometry = step_fixture(
        &dir,
        "Box(1)={0,0,0,140,52,20};
         For i In {0:11}
           Cylinder(i+2)={20+20*(i%6),14+24*Floor(i/6),-1,0,0,22,2};
         EndFor
         BooleanDifference{Volume{1}; Delete;}{Volume{2:13}; Delete;}",
    );
    let settings = MeshSettings {
        min_size_mm: Some(4.),
        ..Default::default()
    };
    let mesh = build_mesh(&geometry, &settings).unwrap();
    assert_eq!(mesh.faces.len(), 18);
    assert_eq!(mesh.warnings.len(), 1, "{:?}", mesh.warnings);
    let warning = &mesh.warnings[0];
    assert!(warning.contains("12 faces"), "{warning}");
    assert_eq!(warning.matches("step:").count(), 2);
    assert!(warning.len() <= 160);
}

#[test]
#[ignore = "requires native Gmsh with OpenCASCADE and HXT"]
fn coarse_step_cylinder_warns_even_when_the_solve_converges() {
    let dir = tempfile::tempdir().unwrap();
    let geometry = step_fixture(&dir, "Cylinder(1)={0,0,0,0,0,20,2};");
    let settings = MeshSettings {
        min_size_mm: Some(4.),
        ..Default::default()
    };
    let mesh = build_mesh(&geometry, &settings).unwrap();
    let exact = 80. * std::f64::consts::PI;
    let stats = mesh_stats(&mesh).unwrap();
    assert!(stats.volume_mm3 < 0.95 * exact);
    assert!(stats.min_quality > 0.1);
    assert_eq!(stats.warnings, mesh.warnings);
    let warning = mesh.warnings.iter().find(|w| w.contains("volume")).unwrap();
    assert!(warning.contains("251.33 mm³") && warning.contains("276.46 mm²"));
    assert!(warning.contains("min_size_mm") && warning.contains("curvature_samples"));
    assert!(warning.len() <= 160); // Full corrective action fits an MCP preview.
    let end = |sign: f64| {
        mesh.faces
            .iter()
            .find(|f| f.normal[2] * sign > 0.99999)
            .unwrap()
            .id
            .clone()
    };
    let mut study = Study {
        geometry,
        mesh: settings,
        constraints: vec![Constraint {
            face: end(-1.),
            lock: [true; 3],
        }],
        loads: vec![Load::Force {
            face: end(1.),
            total_n: [0., 0., 100.],
        }],
        ..Default::default()
    };
    study.material.young_mpa = 200_000.;
    study.material.poisson = 0.;
    let result = solve(&mesh, &study, &Cancel::new(false), &|_, _| {}).unwrap();
    assert!(result.summary.relative_residual <= study.solver.relative_tolerance);
    assert!(result.summary.warnings.contains(warning));
    let exact_extension = 100. * 20. / (200_000. * 4. * std::f64::consts::PI);
    let tip: Vec<_> = mesh
        .nodes
        .iter()
        .zip(&result.displacement)
        .filter(|(p, _)| (p[2] - 20.).abs() < 1e-8)
        .map(|(_, u)| u[2])
        .collect();
    assert!(tip.iter().sum::<f64>() / tip.len() as f64 > 1.1 * exact_extension);

    let refined = MeshSettings {
        size_mm: 0.5,
        curvature_samples: 40,
        ..Default::default()
    };
    let fine = build_mesh(&study.geometry, &refined).unwrap();
    assert!((mesh_stats(&fine).unwrap().volume_mm3 / exact - 1.).abs() < 0.02);
    assert!(!fine
        .warnings
        .iter()
        .any(|w| w.contains("volume") || w.contains("heuristic")));

    // Refining the end alone still loses the curved wall. Refining the wall
    // recovers the volume, but neither changes the global spacing heuristic.
    let wall = mesh.faces.iter().find(|f| f.normal[2].abs() < 0.5).unwrap();
    for (face, size_mm, expect_loss) in [(end(1.), 2., true), (wall.id.clone(), 0.5, false)] {
        let local = MeshSettings {
            curvature_samples: 0,
            face_sizes: vec![FaceSize {
                face,
                size_mm,
                distance_mm: 3.,
            }],
            ..Default::default()
        };
        let m = build_mesh(&study.geometry, &local).unwrap();
        let stats = mesh_stats(&m).unwrap();
        assert_eq!((stats.volume_mm3 / exact - 1.).abs() > 0.02, expect_loss);
        assert_eq!(m.warnings.iter().any(|w| w.contains("volume")), expect_loss);
        assert!(m.warnings.iter().any(|w| w.contains("global target")));
        assert_eq!(stats.warnings, m.warnings);
    }
}

#[test]
#[ignore = "requires native Gmsh with OpenCASCADE and HXT"]
fn thin_step_beam_warns_despite_exact_volume() {
    let dir = tempfile::tempdir().unwrap();
    let geometry = step_fixture(&dir, "Box(1)={0,0,0,150,5,2.5};");
    let mesh = super::import(&geometry, &MeshSettings::default()).unwrap();
    let stats = mesh_stats(&mesh).unwrap();
    assert!((stats.volume_mm3 - 1875.).abs() < 1e-8);
    assert!(stats.min_quality > 0.1);
    assert!(mesh
        .warnings
        .iter()
        .any(|w| w.contains("2.50 mm") && w.contains("heuristic")));
    assert!(!mesh.warnings.iter().any(|w| w.contains("volume")));
}

#[test]
#[ignore = "requires native Gmsh with OpenCASCADE and HXT"]
fn thin_sheet_retains_both_shape_and_sizing_warnings_on_import() {
    let dir = tempfile::tempdir().unwrap();
    let geometry = step_fixture(&dir, "Box(1)={10,10,200,10,10,0.01};");
    let settings = MeshSettings {
        min_size_mm: Some(4.),
        ..Default::default()
    };
    let mesh = super::import(&geometry, &settings).unwrap();
    assert!(mesh
        .warnings
        .iter()
        .any(|w| w.contains("quality at element")));
    assert!(mesh.warnings.iter().any(|w| w.contains("heuristic")));
    assert_eq!(mesh_stats(&mesh).unwrap().warnings, mesh.warnings);
}
