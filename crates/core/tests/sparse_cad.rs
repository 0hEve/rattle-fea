//! Reproducible, opt-in benchmarks for the full imported-solid solve.
//! See docs/sparse-performance.md for the baseline and environment.
use rattle_core::{build_mesh, solve, Cancel, Constraint, Geometry, Load, MeshSettings, Study};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;
use std::time::Instant;

fn plate(size_mm: f64) {
    let geometry = Geometry::Step {
        path: Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/cad/plate.step"),
    };
    let mesh = MeshSettings {
        size_mm,
        ..Default::default()
    };
    let start = Instant::now();
    let solid = build_mesh(&geometry, &mesh).unwrap();
    let meshing = start.elapsed();
    let end = |sign: f64| {
        let mut ends = solid.faces.iter().filter(|f| f.normal[0] * sign > 0.99999);
        let id = ends.next().unwrap().id.clone();
        assert!(ends.next().is_none());
        id
    };
    let mut study = Study {
        geometry,
        mesh,
        constraints: vec![Constraint {
            face: end(-1.),
            lock: [true; 3],
        }],
        loads: vec![Load::Force {
            face: end(1.),
            total_n: [1000., 0., 0.],
        }],
        ..Default::default()
    };
    study.material.young_mpa = 200_000.;
    study.material.poisson = 0.3;
    study.solver.relative_tolerance = 1e-8;
    let solution = solve(&solid, &study, &Cancel::new(false), &|_, _| {}).unwrap();
    let total = start.elapsed();
    // Check identical node order, connectivity and boundary tags across
    // the two runs with the same Rust toolchain. Exclude hashing from timing.
    let mut hash = DefaultHasher::new();
    for p in &solid.nodes {
        p.map(f64::to_bits).hash(&mut hash);
    }
    solid.tets.hash(&mut hash);
    for facet in &solid.facets {
        (facet.nodes, facet.face).hash(&mut hash);
    }
    eprintln!(
        "h={size_mm} mm, {} nodes, {} tets, hash {:016x}, meshing {meshing:?}, total {total:?}\n{:#?}",
        solid.nodes.len(),
        solid.tets.len(),
        hash.finish(),
        solution.summary
    );
    let s = solution.summary;
    assert!(s.relative_residual <= 1e-8);
    assert!((s.applied_n[0] - 1000.).abs() < 1e-9);
    assert!(s.imbalance_n.iter().all(|v| v.abs() < 1e-4));
    assert!(s.max_von_mises_mpa.is_finite() && s.max_von_mises_mpa > 0.);
    assert!(s.strain_energy_n_mm > 0.);
}

#[test]
#[ignore = "requires Gmsh with OpenCASCADE and HXT"]
fn plate_025() {
    plate(0.25);
}

#[test]
#[ignore = "requires Gmsh with OpenCASCADE and HXT and several GiB of memory"]
fn plate_016() {
    plate(0.16);
}

fn thin_cantilever(size_mm: f64, check_limit: Option<usize>) -> anyhow::Result<()> {
    use std::{fs, process::Command, sync::Mutex};

    let dir = tempfile::tempdir()?;
    fs::write(
        dir.path().join("beam.geo"),
        r#"SetFactory("OpenCASCADE");
Box(1) = {0, 0, 0, 150, 5, 2.5};
Save "beam.step";
"#,
    )?;
    let gmsh = std::env::var_os("RATTLE_GMSH").unwrap_or_else(|| "gmsh".into());
    let status = Command::new(gmsh)
        .current_dir(dir.path())
        .env("GMSH_HOME", dir.path())
        .env("HOME", dir.path())
        .args(["-nopopup", "-parse_and_exit", "-v", "1", "beam.geo"])
        .status()?;
    assert!(status.success());
    let mut study = Study {
        geometry: Geometry::Step {
            path: dir.path().join("beam.step"),
        },
        mesh: MeshSettings {
            size_mm,
            ..Default::default()
        },
        constraints: vec![Constraint {
            face: "step:1".into(),
            lock: [true; 3],
        }],
        loads: vec![Load::Force {
            face: "step:2".into(),
            total_n: [0., -5., 0.],
        }],
        ..Default::default()
    };
    study.material.young_mpa = 70_000.;
    study.material.poisson = 0.;
    study.solver.relative_tolerance = 1e-8;
    if let Some(limit) = check_limit {
        study.solver.max_iterations = limit;
    }
    let mesh = build_mesh(&study.geometry, &study.mesh)?;
    eprintln!(
        "h={size_mm} mm, {} nodes, {} tets",
        mesh.nodes.len(),
        mesh.tets.len()
    );
    assert!(mesh.faces[mesh.face_index("step:1")?].normal[0] < -0.99999);
    assert!(mesh.faces[mesh.face_index("step:2")?].normal[0] > 0.99999);
    let last = Mutex::new((0, 0.));
    let result = solve(&mesh, &study, &Cancel::new(false), &|i, r| {
        *last.lock().unwrap() = (i, r);
    });
    // At the iteration limit PCG recomputes b - K u. On the finer beam,
    // rounding the stored displacement can keep this just above tolerance.
    // In that case the integrated solver must refuse to return any fields.
    if let (Some(limit), Err(err)) = (check_limit, &result) {
        let (iterations, residual) = last.into_inner().unwrap();
        assert!(err.to_string().contains("solver did not converge"), "{err}");
        assert_eq!(iterations, limit);
        assert!(residual.is_finite() && residual > study.solver.relative_tolerance);
        eprintln!("No solution accepted after {iterations} iterations, true residual {residual:e}");
        return Ok(());
    }
    let solution = result?;
    let s = solution.summary;
    let tip: Vec<_> = mesh
        .nodes
        .iter()
        .zip(&solution.displacement)
        .filter(|(p, _)| (p[0] - 150.).abs() < 1e-8)
        .map(|(_, u)| u[1])
        .collect();
    let mean = tip.iter().sum::<f64>() / tip.len() as f64;
    let inertia = 2.5 * 5_f64.powi(3) / 12.;
    let beam = -5. * 150_f64.powi(3) / (3. * 70_000. * inertia);
    eprintln!("mean tip {mean} mm, beam estimate {beam} mm\n{s:#?}");
    assert!(s.relative_residual <= 1e-8);
    assert!((mean / beam - 1.).abs() < 0.02);
    assert!((s.reaction_n[1] - 5.).abs() < 1e-5);
    assert!(s.imbalance_moment_n_mm.iter().all(|m| m.abs() < 1e-3));
    Ok(())
}

#[test]
#[ignore = "requires Gmsh with OpenCASCADE and HXT"]
fn thin_025() -> anyhow::Result<()> {
    thin_cantilever(0.25, None)
}

#[test]
#[ignore = "diagnostic for the true residual check, requires Gmsh with OpenCASCADE and HXT"]
fn thin_016_stopping_decision() -> anyhow::Result<()> {
    thin_cantilever(0.16, Some(96))
}
