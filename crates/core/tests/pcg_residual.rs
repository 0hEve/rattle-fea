use rattle_core::{
    build_mesh, kernel, prepare, solve, Cancel, Constraint, Geometry, Load, MeshSettings,
    SolveOptions, Study,
};

#[test]
fn sparse_cantilever_converges_without_periodic_residual_replacement() -> anyhow::Result<()> {
    let mut study = Study {
        geometry: Geometry::Block {
            size_mm: [150., 5., 2.5],
        },
        mesh: MeshSettings {
            divisions: Some([30, 3, 3]),
            ..Default::default()
        },
        constraints: vec![Constraint {
            face: "x-".into(),
            lock: [true; 3],
        }],
        loads: vec![Load::Force {
            face: "x+".into(),
            total_n: [0., -5., 0.],
        }],
        solver: SolveOptions {
            relative_tolerance: 5e-10,
            max_iterations: 3500,
        },
        ..Default::default()
    };
    study.material.young_mpa = 70_000.;
    study.material.poisson = 0.;
    let mut mesh = build_mesh(&study.geometry, &study.mesh)?;
    // Exercise the same sparse path as a CAD mesh without requiring Gmsh.
    mesh.grid = None;
    let solution = solve(&mesh, &study, &Cancel::new(false), &|_, _| {})?;
    assert!(solution.summary.relative_residual <= study.solver.relative_tolerance);
    assert!((solution.summary.reaction_n[1] - 5.).abs() < 1e-6);

    // Independently check free equilibrium from element stresses, bypassing PCG
    // and the sparse matrix used to compute the reported residual.
    let mut internal = vec![[0.; 3]; mesh.nodes.len()];
    for (&tet, &stress) in mesh.tets.iter().zip(&solution.stress) {
        let (volume, g) = kernel::gradients(mesh.vertices(tet));
        for (node, force) in tet
            .into_iter()
            .zip(kernel::internal_forces(g, stress, volume))
        {
            for (sum, f) in internal[node as usize].iter_mut().zip(force) {
                *sum += f;
            }
        }
    }
    let boundary = prepare(&mesh, &study)?;
    let mut residual2 = 0.;
    let mut load2 = 0.;
    for (i, force) in internal.iter().enumerate() {
        for (k, &f) in force.iter().enumerate() {
            if !boundary.fixed[i][k] {
                let load = boundary.forces[i][k];
                residual2 += (load - f).powi(2);
                load2 += load * load;
            }
        }
    }
    let relative = (residual2 / load2).sqrt();
    eprintln!(
        "{} iterations, reported residual {:.3e}, stress-based residual {relative:.3e}",
        solution.summary.iterations, solution.summary.relative_residual
    );
    assert!(relative <= study.solver.relative_tolerance, "{relative:e}");
    Ok(())
}
