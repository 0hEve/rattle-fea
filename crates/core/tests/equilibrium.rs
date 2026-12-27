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
fn check_the_resultant_vector_even_if_each_component_is_small() {
    let (mut s, m) = block([120., 24., 16.], [30, 6, 4]);
    s.loads = vec![Load::Force {
        face: "x+".into(),
        total_n: [100.; 3],
    }];
    s.solver.relative_tolerance = 1e-3;
    let summary = run(&m, &s).summary;
    let [x, y, z] = summary.imbalance_n;
    assert!(x.hypot(y).hypot(z) > 1e-5 * 100. * 3f64.sqrt());
    assert!(summary.warnings.iter().any(|w| w.contains("balance")));
    s.solver.relative_tolerance = 1e-9;
    let accurate = run(&m, &s).summary;
    assert!(!accurate.warnings.iter().any(|w| w.contains("balance")));
}

#[test]
fn three_cells_and_distorted_cells_warn_independently_before_and_after_solving() {
    for (divisions, expected) in [([30, 3, 3], "bending"), ([10, 4, 4], "quality")] {
        let (mut study, mesh) = block([150., 5., 2.5], divisions);
        study.solver = SolveOptions::default();
        study.material.young_mpa = 70_000.;
        study.material.poisson = 0.;
        study.loads = vec![Load::Force {
            face: "x+".into(),
            total_n: [0., -5., 0.],
        }];
        assert_eq!(mesh.warnings.len(), 1);
        assert!(mesh.warnings[0].contains(expected));
        let solution = run(&mesh, &study);
        assert_eq!(solution.summary.warnings, mesh.warnings);
        let stats = mesh_stats(&mesh).unwrap();
        assert_eq!(stats.min_quality < 0.1, expected == "quality");
        assert_eq!(stats.warnings, mesh.warnings);
    }
}

#[test]
fn peak_counts_vertices_once_for_full_and_partial_restraints() {
    let (mut study, mesh) = block([20., 4., 8.], [5, 1, 2]);
    // The peak shares an edge with the clamp. Each vertex locks three axes.
    let clamped = run(&mesh, &study).summary;
    assert_eq!(clamped.max_von_mises_restrained_vertices, 2);
    assert_eq!(clamped.warnings, mesh.warnings);

    // One cell across Y puts every vertex on a side plane. The clamp and
    // side restraints overlap, and the remaining vertices lock only Y.
    for face in ["y-", "y+"] {
        study.constraints.push(Constraint {
            face: face.into(),
            lock: [false, true, false],
        });
    }
    let guided = run(&mesh, &study).summary;
    assert_eq!(guided.max_von_mises_restrained_vertices, 4);
    assert!(guided
        .warnings
        .iter()
        .any(|w| w.contains("Partial restraints")));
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
    assert!(!summary.warnings.iter().any(|w| w.contains("small-strain")));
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
        for force in answer.summary.imbalance_n {
            near(force, 0., 1e-6);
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
        assert!(!answer
            .summary
            .warnings
            .iter()
            .any(|w| w.contains("small-strain")));
        near(answer.summary.reaction_n[2], 100., 1e-6);
        let my: f64 = mesh
            .nodes
            .iter()
            .zip(&answer.reactions)
            .map(|(p, r)| p[2] * r[0] - p[0] * r[2])
            .sum();
        near(my, -6000., 1e-4);
        near(answer.summary.applied_moment_n_mm[1], 6000., 1e-9);
        near(answer.summary.reaction_moment_n_mm[1], my, 1e-9);
        near(answer.summary.imbalance_moment_n_mm[1], 0., 1e-4);
    }
}

#[test]
fn moments_use_the_reported_origin_and_retain_a_pure_couple() {
    let (mut study, mut mesh) = block([60., 12., 8.], [15, 3, 2]);
    mesh.grid = None;
    let offset = [1e6, -2e6, 3e6];
    for p in &mut mesh.nodes {
        for i in 0..3 {
            p[i] += offset[i];
        }
    }
    study.loads = vec![Load::Force {
        face: "x+".into(),
        total_n: [0., 50., -100.],
    }];
    // The loaded face centre is (60, 6, 4) relative to node 0. Adding the
    // opposite force at the clamp cancels the resultant and the X moment.
    for couple in [false, true] {
        if couple {
            study.loads.push(Load::Force {
                face: "x-".into(),
                total_n: [0., -50., 100.],
            });
        }
        let summary = run(&mesh, &study).summary;
        assert_eq!(summary.moment_origin_mm, offset);
        let force = if couple { [0.; 3] } else { [0., 50., -100.] };
        let moment = [if couple { 0. } else { -800. }, 6000., 3000.];
        for i in 0..3 {
            near(summary.applied_n[i], force[i], 1e-10);
            near(summary.reaction_n[i], -force[i], 1e-6);
            near(summary.applied_moment_n_mm[i], moment[i], 1e-9);
            near(summary.reaction_moment_n_mm[i], -moment[i], 1e-4);
            near(summary.imbalance_moment_n_mm[i], 0., 1e-4);
        }
        let json = serde_json::to_value(&summary).unwrap();
        assert_eq!(json["moment_origin_mm"], serde_json::json!(offset));
        assert_eq!(
            json["applied_moment_n_mm"],
            serde_json::json!(summary.applied_moment_n_mm)
        );
        assert_eq!(
            json["reaction_moment_n_mm"],
            serde_json::json!(summary.reaction_moment_n_mm)
        );
        assert_eq!(
            json["imbalance_moment_n_mm"],
            serde_json::json!(summary.imbalance_moment_n_mm)
        );
    }
}

#[test]
fn yield_ratio_uses_the_raw_peak_and_only_warns_above_reference_yield() {
    let (mut study, mesh) = block([8., 4., 4.], [4, 2, 2]);
    study.material.poisson = 0.;
    study.loads = vec![Load::Force {
        face: "x+".into(),
        total_n: [160., 0., 0.],
    }];
    study.material.yield_mpa = None;
    let baseline = run(&mesh, &study).summary;
    near(baseline.max_von_mises_mpa, 10., 1e-7);
    assert_eq!(baseline.yield_ratio, None);
    assert_eq!(
        serde_json::to_value(&baseline).unwrap().get("yield_ratio"),
        Some(&serde_json::Value::Null)
    );
    assert!(!baseline.warnings.iter().any(|w| w.contains("yield")));
    for reference in [20., baseline.max_von_mises_mpa, 5.] {
        study.material.yield_mpa = Some(reference);
        let summary = run(&mesh, &study).summary;
        let ratio = baseline.max_von_mises_mpa / reference;
        assert_eq!(summary.yield_ratio, Some(ratio));
        assert_eq!(
            serde_json::to_value(&summary).unwrap()["yield_ratio"],
            ratio
        );
        let warning = summary.warnings.iter().find(|w| w.contains("yield"));
        assert_eq!(warning.is_some(), ratio > 1.);
        if let Some(message) = warning {
            assert!(message.contains("5.0 MPa") && message.contains("permanent deformation"));
        }
    }
    // Even an unrepresentable reference ratio must not discard a valid solve.
    study.material.yield_mpa = Some(f64::MIN_POSITIVE);
    let extreme = run(&mesh, &study).summary;
    assert_eq!(extreme.yield_ratio, None);
    assert!(extreme.warnings.iter().any(|w| w.contains("numeric range")));
}

#[test]
fn thin_block_warns_on_local_compression_despite_small_overall_motion() {
    let (mut study, mesh) = block([60., 6., 1.], [60, 6, 3]);
    study.constraints[0].face = "z-".into();
    study.material.young_mpa = 10.;
    study.material.poisson = 0.;
    study.material.yield_mpa = None;
    study.loads = vec![Load::Pressure {
        face: "z+".into(),
        mpa: 12.,
    }];
    let solution = run(&mesh, &study);
    near(solution.summary.max_displacement_mm, 1.2, 1e-8);
    near(solution.displacement.last().unwrap()[2], -1.2, 1e-8);
    let warnings = &solution.summary.warnings;
    assert_eq!(warnings.len(), 2, "{warnings:?}");
    assert!(warnings.iter().any(|w| w.contains("bending")));
    assert!(warnings
        .iter()
        .any(|w| w.contains("120.000% at element ") && w.contains("small-strain")));
}

#[test]
fn strain_warning_uses_tensor_shear_in_the_frobenius_norm() {
    let (mut study, mesh) = block([4., 4., 8.], [4, 4, 8]);
    study.material.young_mpa = 10.;
    study.material.poisson = 0.;
    study.material.yield_mpa = None;
    // The side supports carry complementary shear for u_y = γxy x.
    study
        .constraints
        .extend(["y-", "y+"].map(|face| Constraint {
            face: face.into(),
            lock: [true, false, false],
        }));
    // G = 5 MPa. The norm is γxy / sqrt(2).
    for (gamma, warn) in [(0.06, false), (0.08, true)] {
        study.loads = vec![Load::Force {
            face: "x+".into(),
            total_n: [0., gamma * 5. * 32., 0.],
        }];
        let result = run(&mesh, &study);
        near(result.stress[0][3], gamma * 5., 1e-8);
        let warning = result
            .summary
            .warnings
            .iter()
            .any(|w| w.contains("small-strain"));
        assert_eq!(warning, warn);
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
