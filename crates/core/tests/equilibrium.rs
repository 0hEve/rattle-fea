//! Exercise the full solve — meshing, loads, constraints, PCG, stress and reactions.
use rattle_core::*;
use std::sync::atomic::Ordering;

fn near(value: f64, reference: f64, tolerance: f64) {
    assert!(
        (value - reference).abs() <= tolerance,
        "{value:.12e} != {reference:.12e} ± {tolerance:e}"
    );
}

fn block(size_mm: V3, divisions: [usize; 3]) -> (Study, Mesh) {
    let study = Study {
        geometry: Geometry::Block { size_mm },
        mesh: MeshSettings {
            divisions: Some(divisions),
            ..Default::default()
        },
        solver: SolveOptions {
            relative_tolerance: 1e-10,
            ..Default::default()
        },
        ..Default::default()
    };
    let m = build_mesh(&study.geometry, &study.mesh).unwrap();
    (study, m)
}

fn run(m: &Mesh, s: &Study) -> Solution {
    let answer = solve(m, s, &Cancel::new(false), &|_, _| {}).unwrap();
    assert!(answer.summary.relative_residual <= s.solver.relative_tolerance);
    assert_eq!(answer.displacement.len(), m.nodes.len());
    assert_eq!(answer.stress.len(), m.tets.len());
    answer
}

#[test]
fn tensile_bar_with_extra_load_applied_directly_on_clamp() {
    let (mut s, m) = block([100., 10., 10.], [20, 2, 2]);
    s.material.poisson = 0.;
    s.material.young_mpa = 200000.;
    s.loads = vec![
        Load::Force {
            face: "x+".into(),
            total_n: [1000., 0., 0.],
        },
        Load::Pressure {
            face: "x-".into(),
            mpa: 2.,
        },
    ];
    let solution = run(&m, &s);
    let summary = &solution.summary;
    near(summary.max_displacement_mm, 0.005, 1e-10);
    near(summary.max_von_mises_mpa, 10., 1e-6);
    near(summary.applied_n[0], 1200., 1e-9);
    near(summary.reaction_n[0], -1200., 1e-6);
    near(summary.strain_energy_n_mm, 2.5, 1e-8);
    for (x, r) in m.nodes.iter().zip(solution.reactions) {
        if x[0] > 0. {
            assert_eq!(r, [0.; 3]);
        }
    }
}

#[test]
fn triaxial_patch_with_partial_supports_on_regular_and_perturbed_nodes() {
    // Exact constant stress on a cuboid. Symmetry planes remove only normal
    // motion. No constraint opposes transverse Poisson contraction.
    let (mut s, mut m) = block([8., 6., 4.], [4, 3, 2]);
    let e = 81000.;
    let nu = 0.28;
    s.material.young_mpa = e;
    s.material.poisson = nu;
    s.constraints = ["x-", "y-", "z-"]
        .into_iter()
        .enumerate()
        .map(|(i, face)| Constraint {
            face: face.into(),
            lock: std::array::from_fn(|j| i == j),
        })
        .collect();
    let sigma = [11., -7., 3.];
    s.loads = ["x+", "y+", "z+"]
        .into_iter()
        .zip(sigma)
        .map(|(face, normal)| Load::Pressure {
            face: face.into(),
            mpa: -normal,
        })
        .collect();
    for irregular in [false, true] {
        if irregular {
            m.grid = None;
            for x in &mut m.nodes {
                if (0..3).all(|a| x[a] > 0. && x[a] < [8., 6., 4.][a]) {
                    x[0] += 0.18 * x[1].sin();
                    x[1] += 0.16 * x[0].cos();
                    x[2] -= 0.22 * x[0].sin();
                }
            }
        }
        let answer = run(&m, &s);
        for (u, p) in answer.displacement.iter().zip(&m.nodes) {
            for a in 0..3 {
                let axial = (sigma[a] - nu * (sigma[(a + 1) % 3] + sigma[(a + 2) % 3])) / e;
                near(u[a], axial * p[a], 1e-10);
            }
        }
        for stress in answer.stress {
            for a in 0..3 {
                near(stress[a], sigma[a], 1e-6);
                near(stress[a + 3], 0., 1e-6);
            }
        }
        for a in 0..3 {
            near(answer.summary.imbalance_n[a], 0., 1e-6);
        }
    }
}

#[test]
fn structured_and_unstructured_bending_agree_including_support_moment() {
    let (mut study, mut mesh) = block([60., 12., 8.], [15, 3, 2]);
    study.loads = vec![Load::Force {
        face: "x+".into(),
        total_n: [0., 0., -100.],
    }];
    let a = run(&mesh, &study);
    mesh.grid = None;
    let b = run(&mesh, &study);
    for (x, y) in a
        .displacement
        .iter()
        .flatten()
        .zip(b.displacement.iter().flatten())
    {
        near(*x, *y, 1e-9);
    }
    for (x, y) in a.stress.iter().flatten().zip(b.stress.iter().flatten()) {
        near(*x, *y, 1e-5);
    }
    for answer in [&a, &b] {
        near(answer.summary.reaction_n[2], 100., 1e-6);
        let my: f64 = mesh
            .nodes
            .iter()
            .zip(&answer.reactions)
            .map(|(p, r)| p[2] * r[0] - p[0] * r[2])
            .sum();
        near(my, -6000., 1e-4);
    }
}

#[test]
fn cancellation_and_nonconvergence_never_return_partial_fields() {
    let (mut s, m) = block([100., 10., 10.], [20, 2, 2]);
    let flag = Cancel::new(false);
    let err = solve(&m, &s, &flag, &|_, _| flag.store(true, Ordering::Relaxed)).unwrap_err();
    assert!(err.to_string().contains("cancel"));
    s.solver.max_iterations = 1;
    let err = solve(&m, &s, &Cancel::new(false), &|_, _| {}).unwrap_err();
    assert!(err.to_string().contains("converge"), "{err}");
}

#[test]
fn accelerated_solution_matches_the_standalone_rattle_operator() {
    let (study, mesh) = block([24., 8., 8.], [6, 2, 2]);
    let boundary = prepare(&mesh, &study).unwrap();
    let reference = serial::Problem {
        nodes: &mesh.nodes,
        tets: &mesh.tets,
        fixed: &boundary.fixed,
        forces: &boundary.forces,
        young_mpa: study.material.young_mpa,
        poisson: study.material.poisson,
    };
    let mut u = vec![[0.; 3]; mesh.nodes.len()];
    let mut r = u.clone();
    let mut stress = vec![[0.; 6]; mesh.tets.len()];
    let (_, relative, status) = reference
        .solve(&mut u, &mut r, &mut stress, 1e-10, 5000)
        .unwrap();
    assert_eq!(status, 0);
    assert!(relative <= 1e-10);
    let fast = run(&mesh, &study);
    for (x, y) in fast.displacement.iter().flatten().zip(u.iter().flatten()) {
        near(*x, *y, 1e-10);
    }
    for (x, y) in fast.reactions.iter().flatten().zip(r.iter().flatten()) {
        near(*x, *y, 1e-6);
    }
    for (x, y) in fast.stress.iter().flatten().zip(stress.iter().flatten()) {
        near(*x, *y, 1e-6);
    }
}
