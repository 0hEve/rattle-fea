mod common;
use rattle_core::{
    build_mesh, pcg, prepare, serial, solve, Cancel, Constraint, Geometry, Load, Mesh,
    MeshSettings, SolveOptions, Study, V3,
};
use std::cell::{Cell, RefCell};

#[test]
fn sparse_cantilever_converges_without_periodic_residual_replacement() -> anyhow::Result<()> {
    cantilever(30, 5e-10, 3500)
}

#[test]
fn sparse_cantilever_recovers_when_rounded_displacements_stall() -> anyhow::Result<()> {
    // At 240 nodes, ordinary restarts alone miss this tolerance for 500 steps.
    cantilever(14, 1.25e-10, 500)
}

fn model(
    nx: usize,
    relative_tolerance: f64,
    max_iterations: usize,
) -> anyhow::Result<(Mesh, Study)> {
    let mut study = Study {
        geometry: Geometry::Block {
            size_mm: [150., 5., 2.5],
        },
        mesh: MeshSettings {
            divisions: Some([nx, 3, 3]),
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
            relative_tolerance,
            max_iterations,
        },
        ..Default::default()
    };
    study.material.young_mpa = 70_000.;
    study.material.poisson = 0.;
    let mut mesh = build_mesh(&study.geometry, &study.mesh)?;
    // Exercise the same sparse path as a CAD mesh without requiring Gmsh.
    mesh.grid = None;
    Ok((mesh, study))
}

fn cantilever(nx: usize, relative_tolerance: f64, max_iterations: usize) -> anyhow::Result<()> {
    let (mesh, study) = model(nx, relative_tolerance, max_iterations)?;
    let solution = solve(&mesh, &study, &Cancel::new(false), &|_, _| {})?;
    assert!(solution.summary.relative_residual <= study.solver.relative_tolerance);
    assert!((solution.summary.reaction_n[1] - 5.).abs() < 1e-6);

    let relative = common::element_residual(&mesh, &study, &solution)?;
    eprintln!(
        "{} iterations, reported residual {:.3e}, stress-based residual {relative:.3e}",
        solution.summary.iterations, solution.summary.relative_residual
    );
    assert!(relative <= study.solver.relative_tolerance, "{relative:e}");
    Ok(())
}

#[test]
fn standalone_cantilever_checks_element_forces_and_charges_the_last_step() -> anyhow::Result<()> {
    let (mesh, study) = model(14, 1.25e-10, 500)?;
    check_standalone(&mesh, &study)
}

#[test]
fn standalone_block_bending_checks_stress_and_iteration_limit() -> anyhow::Result<()> {
    // Too large for the standalone edge graph. Jacobi alone would need
    // hundreds of steps, so this also exercises dispatch to the V-cycle.
    let mut study = Study {
        geometry: Geometry::Block { size_mm: [100.; 3] },
        ..Default::default()
    };
    study.mesh.divisions = Some([46; 3]);
    study.solver.max_iterations = 35;
    let mesh = build_mesh(&study.geometry, &study.mesh)?;
    check_standalone(&mesh, &study)
}

fn check_standalone(mesh: &Mesh, study: &Study) -> anyhow::Result<()> {
    let boundary = prepare(mesh, study)?;
    let problem = serial::Problem {
        nodes: &mesh.nodes,
        tets: &mesh.tets,
        fixed: &boundary.fixed,
        forces: &boundary.forces,
        young_mpa: study.material.young_mpa,
        poisson: study.material.poisson,
    };
    let mut x = vec![[0.; 3]; mesh.nodes.len()];
    let mut reactions = x.clone();
    let mut stress = vec![[0.; 6]; mesh.tets.len()];
    let tol = study.solver.relative_tolerance;
    let limit = study.solver.max_iterations;
    let (used, relative, status) = problem
        .solve(&mut x, &mut reactions, &mut stress, tol, limit)
        .unwrap();
    assert_eq!(status, 0, "residual {relative:e} after {used} steps");
    assert!(used > 1 && used <= limit && relative <= tol);
    let independent = common::field_residual(mesh, study, &x, &stress)?;
    assert!(independent <= tol && (relative - independent).abs() < 1e-20);
    for a in 0..3 {
        let total: f64 = reactions
            .iter()
            .zip(&boundary.forces)
            .map(|(r, f)| r[a] + f[a])
            .sum();
        assert!(total.abs() < 1e-6, "unbalanced force {total:e} on axis {a}");
    }

    let last = problem
        .solve(&mut x, &mut reactions, &mut stress, tol, used)
        .unwrap();
    assert_eq!(last, (used, relative, 0));
    let (steps, residual, status) = problem
        .solve(&mut x, &mut reactions, &mut stress, tol, used - 1)
        .unwrap();
    assert_eq!((steps, status), (used - 1, 1));
    assert!(residual > tol);
    Ok(())
}

#[test]
fn stalled_pcg_verifies_one_budgeted_trial_and_discards_partial_work() {
    // Simulate rounding the stored field after an exact step on the identity.
    // The recurrence reports zero while the true residual stays at GAP.
    const GAP: f64 = 1.5e-8;
    struct Rounded {
        candidate: Option<f64>,
        attempts: Cell<usize>,
        history: RefCell<Vec<f64>>,
    }
    impl pcg::Operator for Rounded {
        fn apply(&self, x: &[V3], y: &mut [V3]) {
            y.copy_from_slice(x);
        }
        fn precondition(&self, r: &[V3], z: &mut [V3]) {
            z.copy_from_slice(r);
        }
        fn progress(&self, i: usize, residual: f64) -> bool {
            let mut history = self.history.borrow_mut();
            assert_eq!(i, history.len());
            history.push(residual);
            true
        }
        fn step(&self, x: &mut [V3], r: &mut [V3], p: &[V3], ap: &[V3], alpha: f64) -> f64 {
            let rr = pcg::step(x, r, p, ap, alpha);
            x[0][0] = 1. - GAP;
            rr
        }
        fn refine(&self, x: &mut [V3], r: &mut [V3]) -> pcg::Refinement {
            assert_eq!(self.history.borrow().len(), 3);
            self.attempts.set(self.attempts.get() + 1);
            assert_eq!(r[0][0], 1. - x[0][0]);
            x[0][0] = self.candidate.unwrap_or(1.);
            r.fill([0.; 3]); // Even a bad trial claims to have converged.
            if self.candidate.is_some() {
                pcg::Refinement::Candidate
            } else {
                pcg::Refinement::Cancelled
            }
        }
    }
    for (limit, tol, candidate, expected) in [
        (2, 1e-8, Some(1.), (2, 1, 0)),           // no budget left
        (3, 1e-8, Some(1.), (3, 0, 1)),           // converges on the last step
        (3, 1e-8, Some(1. - 1.25e-8), (3, 1, 1)), // improved, still above target
        (6, 1e-8, Some(0.), (6, 1, 1)),           // worse trial, restart only
        (6, 1e-8, Some(f64::NAN), (6, 1, 1)),
        (6, 1e-8, None, (2, 3, 1)),      // cancelled during refinement
        (6, 1e-10, Some(1.), (6, 1, 0)), // far from tolerance
        (6, 1e-7, Some(1.), (1, 0, 0)),  // ordinary convergence
    ] {
        let op = Rounded {
            candidate,
            attempts: Cell::new(0),
            history: RefCell::new(Vec::new()),
        };
        let mut x = [[0.; 3]];
        let (i, residual, status) = pcg::pcg(&op, &[[1., 0., 0.]], &mut x, tol, limit);
        assert_eq!((i, status, op.attempts.get()), expected);
        let history = op.history.into_inner();
        assert_eq!(history.len(), i + 1);
        assert_eq!(history[i], residual);
        assert_eq!(residual, (1. - x[0][0]).abs());
        assert_eq!(status == 0, residual <= tol);
        assert!(history[1..].iter().all(|&v| v <= history[1]));
        if i == 3 {
            assert_eq!(x[0][0], candidate.unwrap());
        } else {
            assert_eq!(x[0][0], 1. - GAP);
        }
    }
}
