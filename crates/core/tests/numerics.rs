use rattle_core::kernel::{block, gradients, internal_forces, lame, strain, stress, von_mises};
use rattle_core::pcg::{self, Operator};
use rattle_core::{elastic_strain, principal_stresses, serial, V3};
use std::cell::Cell;

const SKEW: [V3; 4] = [
    [5.0, -4.0, 3.0],
    [7.0, -3.0, 4.0],
    [4.0, -1.0, 2.0],
    [6.0, -2.0, 8.0],
];

fn near(actual: f64, expected: f64, absolute: f64) {
    assert!(
        (actual - expected).abs() <= absolute,
        "{actual:e} differs from {expected:e} by more than {absolute:e}"
    );
}

fn near_array<const N: usize>(actual: [f64; N], expected: [f64; N], absolute: f64) {
    for k in 0..N {
        near(actual[k], expected[k], absolute);
    }
}

fn dot(a: V3, b: V3) -> f64 {
    a.into_iter().zip(b).map(|(x, y)| x * y).sum()
}

fn cross([x, y, z]: V3, [a, b, c]: V3) -> V3 {
    [y * c - z * b, z * a - x * c, x * b - y * a]
}

#[test]
fn signed_volume_gradient_interpolation_and_degeneracy() {
    let (volume, g) = gradients(SKEW);
    // det of columns (2,1,1), (-1,3,-1), (1,2,5).
    near(volume, 33.0 / 6.0, 1e-14);
    for (i, grad) in g.into_iter().enumerate() {
        for (j, point) in SKEW.into_iter().enumerate() {
            let edge = std::array::from_fn(|k| point[k] - SKEW[0][k]);
            let value = dot(grad, edge) + f64::from(i == 0);
            near(value, f64::from(i == j), 1e-14);
        }
    }
    let mut reversed = SKEW;
    reversed.swap(0, 1);
    let (v, reversed_g) = gradients(reversed);
    near(v, -volume, 1e-14);
    near_array(reversed_g[0], g[1], 1e-14);
    reversed[2] = reversed[3];
    let (zero, invalid) = gradients(reversed);
    assert_eq!(zero, 0.0);
    assert!(invalid.iter().flatten().all(|v| v.is_nan()));
}

#[test]
fn constitutive_law_and_von_mises_invariants() {
    let (lambda, mu) = lame(1e6, 0.25);
    assert_eq!((lambda, mu), (400000.0, 400000.0));
    let s = stress([0.001; 6], lambda, mu);
    near_array(s, [2000., 2000., 2000., 400., 400., 400.], 1e-12);
    near(von_mises(s), 1200.0, 1e-12);
    near(von_mises([8., 8., 8., 0., 0., 0.]), 0.0, 0.0);
    for k in 0..6 {
        let mut uniaxial = [0.0; 6];
        uniaxial[k] = -12.0;
        let expected = if k < 3 { 12.0 } else { 12.0 * 3f64.sqrt() };
        near(von_mises(uniaxial), expected, 1e-13);
    }
    for scale in [1e-200, 1e200] {
        near(von_mises([scale, 0., 0., 0., 0., 0.]) / scale, 1., 1e-15);
    }
    assert!(von_mises([f64::NAN; 6]).is_nan());
    // Uniaxial strain with free transverse contraction, including an auxetic material.
    for nu in [-0.4, 0.0, 0.3] {
        let (l, m) = lame(200000.0, nu);
        let e = [0.001, -nu * 0.001, -nu * 0.001, 0.0, 0.0, 0.0];
        near_array(stress(e, l, m), [200., 0., 0., 0., 0., 0.], 1e-12);
        near_array(
            elastic_strain([200., 0., 0., 0., 0., 0.], 200000., nu),
            e,
            1e-18,
        );
    }
}

#[test]
fn principal_values_include_repeated_roots_compression_and_pure_shear() {
    assert_eq!(principal_stresses([0.; 6]), [0.; 3]);
    assert_eq!(principal_stresses([-8., -8., -8., 0., 0., 0.]), [-8.; 3]);
    assert_eq!(principal_stresses([-8., 2., 6., 0., 0., 0.]), [6., 2., -8.]);
    for i in 3..6 {
        let mut shear = [0.; 6];
        shear[i] = -12.;
        assert_eq!(principal_stresses(shear), [12., 0., -12.]);
    }
    // Rank one, then the same tensor with a hydrostatic shift and reversed sign.
    near_array(principal_stresses([2.; 6]), [6., 0., 0.], 2e-15);
    near_array(
        principal_stresses([3., 3., 3., -2., -2., -2.]),
        [5., 5., -1.],
        2e-15,
    );
    assert!(principal_stresses([f64::NAN; 6]).iter().all(|v| v.is_nan()));
}

#[test]
fn rotated_principal_stresses_and_engineering_strain() {
    // Q diag(90, 18, -27) Qᵀ, where Q has rows (1,2,2), (2,1,-2), (-2,2,-1) / 3.
    let mixed = [6., 30., 45., 36., -42., -6.];
    for scale in [1e-200, 1., 1e200] {
        let p = principal_stresses(mixed.map(|s| s * scale));
        near_array(p.map(|s| s / scale), [90., 18., -27.], 1e-13);
    }
    // A close pair must remain resolved, even when rotated off the diagonal.
    for split in [1e-10, f64::EPSILON] {
        assert_eq!(
            principal_stresses([1., 1., -2., split, 0., 0.]),
            [1. + split, 1. - split, -2.],
        );
    }
    let strain = elastic_strain(mixed, 1000., 0.25);
    near_array(
        strain,
        [-0.01275, 0.01725, 0.036, 0.09, -0.105, -0.015],
        1e-16,
    );
    let (lambda, mu) = lame(1000., 0.25);
    near_array(stress(strain, lambda, mu), mixed, 1e-13);
    let hydrostatic = [1e308, 1e308, 1e308, 0., 0., 0.];
    assert_eq!(
        elastic_strain(hydrostatic, 1e308, 0.25),
        [0.5, 0.5, 0.5, 0., 0., 0.]
    );
}

#[test]
fn six_rigid_modes_have_no_strain_or_stiffness_response() {
    let (v, g) = gradients(SKEW);
    let (l, m) = lame(70000., 0.31);
    for axis in [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]] {
        for u in [[axis; 4], SKEW.map(|p| cross(axis, p))] {
            near_array(strain(g, u), [0.; 6], 1e-14);
            for gi in g {
                let mut force = [0.; 3];
                for j in 0..4 {
                    let k = block(gi, g[j], v, l, m);
                    for a in 0..3 {
                        force[a] += dot(k[a], u[j]);
                    }
                }
                near_array(force, [0.; 3], 1e-9);
            }
        }
    }
}

#[test]
fn affine_field_recovers_all_components_and_conserves_force_moment_and_work() {
    let u = SKEW.map(|[x, y, z]| {
        [
            0.001 * (x + 2. * y + 3. * z + 4.),
            0.001 * (5. * x - 6. * y + 7. * z + 8.),
            0.001 * (9. * x + 10. * y + 11. * z + 12.),
        ]
    });
    let (v, g) = gradients(SKEW);
    let (l, m) = lame(1000., 0.25);
    let e = strain(g, u);
    near_array(e, [0.001, -0.006, 0.011, 0.007, 0.017, 0.012], 1e-15);
    let s = stress(e, l, m);
    near_array(s, [3.2, -2.4, 11.2, 2.8, 6.8, 4.8], 1e-13);
    near_array(elastic_strain(s, 1000., 0.25), e, 1e-15);
    let f = internal_forces(g, s, v);
    let mut force = [0.0; 3];
    let mut moment = [0.0; 3];
    let mut work = 0.0;
    for i in 0..4 {
        let torque = cross(SKEW[i], f[i]);
        for a in 0..3 {
            force[a] += f[i][a];
            moment[a] += torque[a];
        }
        work += dot(f[i], u[i]);
    }
    near_array(force, [0.; 3], 1e-13);
    near_array(moment, [0.; 3], 1e-12);
    near(
        work,
        v * e.into_iter().zip(s).map(|(a, b)| a * b).sum::<f64>(),
        1e-13,
    );
    assert!(work > 0.0);
}

#[test]
fn every_stiffness_column_matches_unit_displacement_and_transpose() {
    let (v, g) = gradients(SKEW);
    let (l, m) = lame(200000., 0.3);
    for j in 0..4 {
        for b in 0..3 {
            let mut u = [[0.0; 3]; 4];
            u[j][b] = 1.0;
            let f = internal_forces(g, stress(strain(g, u), l, m), v);
            for i in 0..4 {
                let kij = block(g[i], g[j], v, l, m);
                let kji = block(g[j], g[i], v, l, m);
                for a in 0..3 {
                    near(kij[a][b], kji[b][a], 1e-10);
                    near(kij[a][b], f[i][a], 1e-10);
                }
            }
        }
    }
}

struct Diagonal {
    values: V3,
    inverse: V3,
    cancel_at: usize,
    applications: Cell<usize>,
    // Simulate an underestimated recursive residual on the first update.
    false_convergence: Cell<bool>,
}

impl Diagonal {
    fn new() -> Self {
        Self {
            values: [2., 4., 8.],
            inverse: [1.; 3],
            cancel_at: usize::MAX,
            applications: Cell::new(0),
            false_convergence: Cell::new(false),
        }
    }

    fn actual_residual(&self, x: V3, b: V3) -> f64 {
        let r = std::array::from_fn(|k| b[k] - self.values[k] * x[k]);
        (dot(r, r) / dot(b, b)).sqrt()
    }
}

impl Operator for Diagonal {
    fn apply(&self, x: &[V3], y: &mut [V3]) {
        self.applications.set(self.applications.get() + 1);
        for (u, v) in x.iter().zip(y) {
            *v = std::array::from_fn(|k| self.values[k] * u[k]);
        }
    }

    fn precondition(&self, r: &[V3], z: &mut [V3]) {
        for (u, v) in r.iter().zip(z) {
            *v = std::array::from_fn(|k| self.inverse[k] * u[k]);
        }
    }

    fn progress(&self, iteration: usize, _: f64) -> bool {
        iteration < self.cancel_at
    }

    fn step(&self, x: &mut [V3], r: &mut [V3], p: &[V3], ap: &[V3], alpha: f64) -> f64 {
        let rr = pcg::step(x, r, p, ap, alpha);
        if self.false_convergence.replace(false) {
            0.0
        } else {
            rr
        }
    }
}

#[test]
fn pcg_uses_preconditioner_initial_guess_and_homogeneous_solution() {
    let b = [[2., -8., 24.], [-6., 4., 0.]];
    let mut op = Diagonal::new();
    op.inverse = [0.5, 0.25, 0.125];
    let mut x = [[4.; 3]; 2];
    let solved = pcg::pcg(&op, &b, &mut x, 1e-12, 1);
    assert_eq!(solved, (1, 0.0, 0));
    assert_eq!(x, [[1., -2., 3.], [-3., 1., 0.]]);
    // Initial residual, A p and a final independent residual evaluation.
    assert_eq!(op.applications.get(), 3);
    assert_eq!(pcg::pcg(&op, &b, &mut x, 1e-12, 0), (0, 0., 0));
    let zero = [[0.; 3]; 2];
    assert_eq!(pcg::pcg(&op, &zero, &mut x, 1e-12, 0), (0, 0., 0));
    assert_eq!(x, zero);
    assert_eq!(pcg::pcg(&op, &b, &mut x, 1e-12, 0), (0, 1., 1));
}

#[test]
fn pcg_checks_the_actual_residual_and_recovers_from_a_bad_estimate() {
    let b = [2., -8., 24.];
    let op = Diagonal::new();
    op.false_convergence.set(true);
    let mut x = [[0.; 3]];
    let (iteration, relative, status) = pcg::pcg(&op, &[b], &mut x, 1e-12, 12);
    assert_eq!(status, 0);
    assert!(iteration > 1);
    assert!(relative <= 1e-12);
    near(relative, op.actual_residual(x[0], b), 1e-28);
    near_array(x[0], [1., -2., 3.], 1e-12);
}

#[test]
fn pcg_iteration_limit_and_cancellation_return_the_true_residual() {
    let b = [2., -8., 24.];
    for (limit, cancel_at, expected_status) in [(1, 4, 1), (12, 1, 3), (12, 0, 3)] {
        let mut op = Diagonal::new();
        op.cancel_at = cancel_at;
        let mut x = [[0.; 3]];
        let (iteration, relative, status) = pcg::pcg(&op, &[b], &mut x, 1e-12, limit);
        assert_eq!((iteration, status), (limit.min(cancel_at), expected_status));
        near(relative, op.actual_residual(x[0], b), 1e-15);
        assert_eq!(op.applications.get(), if cancel_at == 0 { 0 } else { 2 });
    }
}

#[test]
fn pcg_rejects_nonpositive_curvature_bad_preconditioners_and_invalid_inputs() {
    let b = [[1.; 3]];
    let mut x = [[0.; 3]];
    for bad in [0., -1., f64::NAN, f64::INFINITY] {
        let mut op = Diagonal::new();
        op.values = [bad; 3];
        assert_eq!(pcg::pcg(&op, &b, &mut x, 1e-9, 3), (0, 1., 2));
        op.values = [1.; 3];
        op.inverse = [bad; 3];
        assert_eq!(pcg::pcg(&op, &b, &mut x, 1e-9, 3), (0, 1., 2));
        assert_eq!(pcg::pcg(&op, &b, &mut x, bad, 3).2, 2);
    }
    let op = Diagonal::new();
    assert_eq!(pcg::pcg(&op, &[], &mut x, 1e-8, 3).2, 2);
    assert_eq!(pcg::pcg(&op, &[[f64::NAN; 3]], &mut x, 1e-8, 3).2, 2);
    // Squaring this load underflows. It must not be reported as a solved zero load.
    assert_eq!(pcg::pcg(&op, &[[1e-200; 3]], &mut x, 1e-8, 3).2, 2);
    x[0][0] = f64::INFINITY;
    assert_eq!(pcg::pcg(&op, &b, &mut x, 1e-8, 3).2, 2);
}

#[test]
fn pcg_long_coupled_solve_survives_residual_replacement() {
    // Unit springs between neighbours with both end supports fixed. The
    // displacement due to a unit load on the first free node is linear.
    struct Springs;
    impl Operator for Springs {
        fn apply(&self, x: &[V3], y: &mut [V3]) {
            for i in 0..x.len() {
                let left = if i == 0 { 0. } else { x[i - 1][0] };
                let right = x.get(i + 1).map_or(0., |p| p[0]);
                y[i] = [2. * x[i][0] - left - right, 0., 0.];
            }
        }
        fn precondition(&self, r: &[V3], z: &mut [V3]) {
            z.copy_from_slice(r);
        }
        fn progress(&self, _: usize, _: f64) -> bool {
            true
        }
    }
    let n = 257;
    let mut x = vec![[0.; 3]; n];
    let mut b = x.clone();
    b[0][0] = 1.;
    let (iteration, relative, status) = pcg::pcg(&Springs, &b, &mut x, 1e-10, 300);
    assert_eq!(status, 0);
    assert!(iteration >= n);
    assert!(relative <= 1e-10);
    for (i, u) in x.into_iter().enumerate() {
        near(u[0], (n - i) as f64 / (n + 1) as f64, 1e-10);
    }
}

#[test]
#[ignore = "allocates 120 MB for a synthetic vector arithmetic check"]
fn pcg_three_million_unknowns() {
    // Exercises the solver workspace and reductions, without a mesh or a global matrix.
    let op = Diagonal::new();
    let b = vec![[2., -8., 24.]; 1_000_000];
    let mut x = vec![[0.; 3]; b.len()];
    let (iteration, relative, status) = pcg::pcg(&op, &b, &mut x, 1e-12, 3);
    assert_eq!((iteration, status), (3, 0));
    assert!(relative <= 1e-12);
    for u in x {
        near_array(u, [1., -2., 3.], 1e-12);
    }
}

fn cube(size: V3) -> [V3; 8] {
    std::array::from_fn(|i| std::array::from_fn(|k| if i & (1 << k) == 0 { 0. } else { size[k] }))
}

fn check_balance(nodes: &[V3], loads: &[V3], reactions: &[V3]) {
    let mut force = [0.; 3];
    let mut moment = [0.; 3];
    for i in 0..nodes.len() {
        let f = std::array::from_fn(|k| loads[i][k] + reactions[i][k]);
        let m = cross(nodes[i], f);
        for k in 0..3 {
            force[k] += f[k];
            moment[k] += m[k];
        }
    }
    near_array(force, [0.; 3], 1e-7);
    near_array(moment, [0.; 3], 1e-6);
}

#[test]
fn irregular_patch_solves_two_interior_nodes_from_prescribed_boundary_motion() {
    // Join an off-centre interior point to each boundary triangle, then split
    // one Tet4 around its centroid. Only the eight corner values are known.
    let mut nodes = cube([1.; 3]).to_vec();
    nodes.push([0.23, 0.42, 0.61]);
    let mut tets = vec![
        [8, 0, 4, 6],
        [8, 0, 6, 2],
        [8, 1, 3, 7],
        [8, 1, 7, 5],
        [8, 0, 1, 5],
        [8, 0, 5, 4],
        [8, 2, 6, 7],
        [8, 2, 7, 3],
        [8, 0, 2, 3],
        [8, 0, 3, 1],
        [8, 4, 5, 7],
        [8, 4, 7, 6],
    ];
    let original = tets.swap_remove(0);
    nodes.push(std::array::from_fn(|k| {
        original.iter().map(|&i| nodes[i as usize][k]).sum::<f64>() / 4.
    }));
    for a in 0..4 {
        let mut tet = original;
        tet[a] = 9;
        tets.push(tet);
    }
    let field =
        |[x, y, z]: V3| [2. * x + y + z, x + 2. * y + z, x + y + 2. * z].map(|v| 0.0005 * v);
    let mut u = [[0.; 3]; 10];
    let mut fixed = [[false; 3]; 10];
    for i in 0..8 {
        u[i] = field(nodes[i]);
        fixed[i] = [true; 3];
    }
    let problem = serial::Problem {
        nodes: &nodes,
        tets: &tets,
        fixed: &fixed,
        forces: &[[0.; 3]; 10],
        young_mpa: 1e6,
        poisson: 0.25,
    };
    let mut reactions = [[0.; 3]; 10];
    let mut stresses = [[0.; 6]; 15];
    let (iteration, relative, status) = problem
        .solve(&mut u, &mut reactions, &mut stresses, 1e-12, 50)
        .unwrap();
    assert_eq!(status, 0);
    assert!(iteration > 0 && relative <= 1e-12);
    for i in 0..10 {
        near_array(u[i], field(nodes[i]), 1e-14);
    }
    for s in stresses {
        near_array(s, [2000., 2000., 2000., 400., 400., 400.], 1e-8);
        near(von_mises(s), 1200., 1e-8);
    }
    check_balance(&nodes, problem.forces, &reactions);
    near(0.5 * pcg::dot(&reactions, &u), 3.6, 1e-10);
}

#[test]
fn serial_solves_an_irregular_patch_with_componentwise_prescribed_motion() {
    use rattle_core::{build_mesh, Geometry, MeshSettings};

    // Large enough to use both the edge factor and the coarse correction.
    // The translations are prescribed only on the locked axes. The free
    // motion must include Poisson contraction and the same translation.
    let size = [18., 5., 5.];
    let mut mesh = build_mesh(
        &Geometry::Block { size_mm: size },
        &MeshSettings {
            divisions: Some([18, 5, 5]),
            ..Default::default()
        },
    )
    .unwrap();
    for (i, p) in mesh.nodes.iter_mut().enumerate() {
        if (0..3).all(|a| p[a] > 0. && p[a] < size[a]) {
            p[0] += 0.15 * (i as f64).sin();
            p[2] += 0.11 * (i as f64).cos();
        }
    }
    let fixed: Vec<_> = mesh
        .nodes
        .iter()
        .map(|&[x, y, z]| [x == 0. || x == size[0], y == 0., z == 0.])
        .collect();
    let mut forces = vec![[0.; 3]; mesh.nodes.len()];
    forces[0] = [7., -4., 3.];
    let problem = serial::Problem {
        nodes: &mesh.nodes,
        tets: &mesh.tets,
        fixed: &fixed,
        forces: &forces,
        young_mpa: 1000.,
        poisson: 0.25,
    };
    let field = |[x, y, z]: V3| [0.003 + x / 1000., -0.002 - y / 4000., 0.001 - z / 4000.];
    let mut u: Vec<V3> = mesh
        .nodes
        .iter()
        .zip(&fixed)
        .map(|(&p, mask)| std::array::from_fn(|a| if mask[a] { field(p)[a] } else { f64::NAN }))
        .collect();
    let mut reactions = vec![[0.; 3]; u.len()];
    let mut stresses = vec![[0.; 6]; mesh.tets.len()];
    let (steps, relative, status) = problem
        .solve(&mut u, &mut reactions, &mut stresses, 1e-12, 300)
        .unwrap();
    assert_eq!(status, 0);
    assert!(steps > 0 && steps <= 300 && relative <= 1e-12);
    for (i, &p) in mesh.nodes.iter().enumerate() {
        near_array(u[i], field(p), 1e-12);
        for a in 0..3 {
            if fixed[i][a] {
                assert_eq!(u[i][a], field(p)[a]);
            } else {
                assert_eq!(reactions[i][a], 0.);
            }
        }
    }
    for &s in &stresses {
        near_array(s, [1., 0., 0., 0., 0., 0.], 1e-9);
    }
    check_balance(&mesh.nodes, &forces, &reactions);

    // A prescribed translation leaves a zero reduced load. Recover the
    // supported forces without taking an iteration.
    let locked = vec![[true; 3]; u.len()];
    let prescribed = serial::Problem {
        fixed: &locked,
        ..problem
    };
    u.fill([1.; 3]);
    stresses.fill([f64::NAN; 6]);
    let result = prescribed
        .solve(&mut u, &mut reactions, &mut stresses, 1e-12, 300)
        .unwrap();
    assert_eq!(result, (0, 0., 0));
    assert_eq!(reactions[0], [-7., 4., -3.]);
    assert!(stresses.iter().all(|s| *s == [0.; 6]));
}

#[test]
fn axial_bar_recovers_poisson_contraction_load_scaling_and_support_loads() {
    let nodes = cube([100., 10., 10.]);
    let tets = [
        [0, 1, 3, 7],
        [0, 3, 2, 7],
        [0, 2, 6, 7],
        [0, 6, 4, 7],
        [0, 4, 5, 7],
        [0, 5, 1, 7],
    ];
    for (poisson, load) in [(0., 1000.), (0.3, 1000.), (0.3, 2000.), (0.3, -500.)] {
        let fixed = nodes.map(|p| {
            if poisson == 0. {
                [p[0] == 0.; 3]
            } else {
                p.map(|x| x == 0.)
            }
        });
        let mut forces = [[0.; 3]; 8];
        forces[0] = [25., -3., 9.];
        for i in [1, 3, 7, 1, 7, 5] {
            forces[i][0] += load / 6.;
        }
        let problem = serial::Problem {
            nodes: &nodes,
            tets: &tets,
            fixed: &fixed,
            forces: &forces,
            young_mpa: 200000.,
            poisson,
        };
        let mut u = [[0.; 3]; 8];
        let mut reactions = [[0.; 3]; 8];
        let mut stresses = [[0.; 6]; 6];
        let (_, relative, status) = problem
            .solve(&mut u, &mut reactions, &mut stresses, 1e-11, 100)
            .unwrap();
        assert_eq!(status, 0);
        assert!(relative <= 1e-11);
        let sigma = load / 100.;
        let eps = sigma / problem.young_mpa;
        for i in 0..8 {
            let [x, y, z] = nodes[i];
            near_array(
                u[i],
                [eps * x, -poisson * eps * y, -poisson * eps * z],
                1e-12,
            );
            for k in 0..3 {
                if !fixed[i][k] {
                    assert_eq!(reactions[i][k], 0.);
                }
            }
        }
        for s in stresses {
            near_array(s, [sigma, 0., 0., 0., 0., 0.], 1e-8);
            near(von_mises(s), sigma.abs(), 1e-8);
        }
        check_balance(&nodes, &forces, &reactions);
        near(0.5 * pcg::dot(&u, &forces), 0.5 * load * eps * 100., 1e-9);
    }
}

const UNIT: serial::Problem<'static> = serial::Problem {
    nodes: &[[0.; 3], [1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
    tets: &[[0, 1, 2, 3]],
    fixed: &[
        [true; 3],
        [false, true, true],
        [false, false, true],
        [false; 3],
    ],
    forces: &[[0.; 3], [4., 0., 0.], [7., 5., 0.], [9., 8., 6.]],
    young_mpa: 1000.,
    poisson: 0.25,
};

#[test]
fn serial_mixed_tractions_recover_independent_shear_and_normal_fields() {
    let mut u = [[0.; 3]; 4];
    let mut reactions = [[0.; 3]; 4];
    let mut stresses = [[0.; 6]; 1];
    let (_, relative, status) = UNIT
        .solve(&mut u, &mut reactions, &mut stresses, 1e-12, 20)
        .unwrap();
    assert_eq!(status, 0);
    assert!(relative <= 1e-12);
    // Each unit-simplex face normal to an axis distributes sigma * n / 6
    // to the corresponding vertex. Recover strain by isotropic compliance.
    near_array(stresses[0], [24., 30., 36., 42., 48., 54.], 1e-11);
    near_array(u[1], [0.0075, 0., 0.], 1e-14);
    near_array(u[2], [0.105, 0.015, 0.], 1e-14);
    near_array(u[3], [0.135, 0.12, 0.0225], 1e-14);
    near_array(reactions[0], [-20., -20., -23.], 1e-12);
    near_array(reactions[1], [0., 7., 9.], 1e-12);
    near_array(reactions[2], [0., 0., 8.], 1e-12);
    check_balance(UNIT.nodes, UNIT.forces, &reactions);
}

#[test]
fn serial_requires_opposite_face_neighbors_in_one_solid() {
    // Clamp the base and pull on node 3. An unloaded extra body can have
    // a free rigid mode even if this load converges with zero residual.
    let solve = |extra_nodes: &[V3], extra_tets: &[[u32; 4]]| {
        let nodes = [UNIT.nodes, extra_nodes].concat();
        let tets = [UNIT.tets, extra_tets].concat();
        let n = nodes.len();
        let mut fixed = vec![[false; 3]; n];
        fixed[..3].fill([true; 3]);
        let mut forces = vec![[0.; 3]; n];
        forces[3][2] = 1.;
        let problem = serial::Problem {
            nodes: &nodes,
            tets: &tets,
            fixed: &fixed,
            forces: &forces,
            young_mpa: 200000.,
            poisson: 0.,
        };
        let mut u = vec![[0.; 3]; n];
        let mut r = vec![[0.; 3]; n];
        let mut s = vec![[0.; 6]; tets.len()];
        let (_, residual, status) = problem.solve(&mut u, &mut r, &mut s, 1e-12, 20)?;
        assert_eq!(status, 0);
        assert!(residual <= 1e-12);
        check_balance(&nodes, &forces, &r);
        Ok::<_, &'static str>((u[3][2], s[0][2]))
    };

    let below = [0., 0., -1.];
    let back = [0., -1., 0.];
    for (uz, zz) in [
        solve(&[], &[]).unwrap(),
        solve(&[below], &[[1, 0, 2, 4]]).unwrap(),
    ] {
        near(uz, 3e-5, 1e-16);
        near(zz, 6., 1e-12);
    }
    // The shared face omits node 0, so the first tet must be visited again.
    solve(&[[1.; 3]], &[[1, 2, 3, 4]]).unwrap();
    for duplicate in [[0, 1, 2, 3], [1, 2, 0, 3], [3, 2, 1, 0]] {
        assert!(solve(&[], &[duplicate]).unwrap_err().contains("duplicate"));
    }
    assert!(solve(&[[0., 0., 2.]], &[[1, 2, 0, 4]])
        .unwrap_err()
        .contains("same side"));
    assert!(
        solve(&[below, [0., 0., -2.]], &[[1, 0, 2, 4], [1, 0, 2, 5]])
            .unwrap_err()
            .contains("non-manifold")
    );
    assert!(solve(&[back, below], &[[0, 1, 4, 5]])
        .unwrap_err()
        .contains("full faces"));
    assert!(solve(&[[-1., 0., 0.], below, back], &[[0, 4, 5, 6]])
        .unwrap_err()
        .contains("full faces"));
    // Both halves have face neighbors, but the halves share only edge 0-1.
    let pairs = [[1, 0, 2, 4], [0, 1, 5, 6], [1, 0, 5, 7]];
    assert!(solve(&[below, back, [0., -1., -1.], [0., -1., 1.]], &pairs)
        .unwrap_err()
        .contains("full faces"));
    assert!(solve(&[below], &[]).unwrap_err().contains("unused node"));
}

#[test]
fn serial_rejects_bad_geometry_supports_fields_materials_and_limits() {
    let mut u = [[0.; 3]; 4];
    let mut r = [[0.; 3]; 4];
    let mut s = [[0.; 6]; 1];
    for problem in [
        serial::Problem {
            tets: &[[0, 1, 2, 4]],
            ..UNIT
        },
        serial::Problem {
            tets: &[[0, 2, 1, 3]],
            ..UNIT
        },
        serial::Problem {
            tets: &[[0, 1, 2, 2]],
            ..UNIT
        },
        serial::Problem {
            fixed: &[[false; 3]; 4],
            ..UNIT
        },
        // Six locked components at only two points still allow rotation about their line.
        serial::Problem {
            fixed: &[[true; 3], [true; 3], [false; 3], [false; 3]],
            ..UNIT
        },
        serial::Problem {
            forces: &[[0.; 3]; 4],
            ..UNIT
        },
        serial::Problem {
            forces: &[[1.; 3], [0.; 3], [0.; 3], [0.; 3]],
            ..UNIT
        },
        serial::Problem {
            forces: &[[f64::NAN; 3]; 4],
            ..UNIT
        },
        serial::Problem {
            forces: &[],
            ..UNIT
        },
        serial::Problem {
            young_mpa: 0.,
            ..UNIT
        },
        serial::Problem {
            young_mpa: f64::INFINITY,
            ..UNIT
        },
        serial::Problem {
            poisson: 0.5,
            ..UNIT
        },
        serial::Problem {
            poisson: -1.,
            ..UNIT
        },
        serial::Problem {
            poisson: f64::NAN,
            ..UNIT
        },
    ] {
        assert!(problem.solve(&mut u, &mut r, &mut s, 1e-10, 10).is_err());
    }
    assert!(UNIT.solve(&mut u, &mut r, &mut [], 1e-10, 10).is_err());
    assert!(UNIT.solve(&mut u, &mut r, &mut s, 1e-10, 0).is_err());
    assert!(UNIT.solve(&mut u, &mut r, &mut s, f64::NAN, 5).is_err());
    u[0][1] = f64::INFINITY;
    assert!(UNIT.solve(&mut u, &mut r, &mut s, 1e-10, 5).is_err());
    u[0][1] = 0.;
    let (n, residual, status) = UNIT.solve(&mut u, &mut r, &mut s, 1e-12, 1).unwrap();
    assert_eq!((n, status), (1, 1));
    assert!(residual > 1e-12);
    let disconnected = serial::Problem {
        nodes: &[
            [0.; 3],
            [1., 0., 0.],
            [0., 1., 0.],
            [0., 0., 1.],
            [2., 2., 2.],
        ],
        fixed: &[[true; 3]; 5],
        forces: &[[1.; 3]; 5],
        ..UNIT
    };
    assert!(disconnected
        .solve(&mut [[0.; 3]; 5], &mut [[0.; 3]; 5], &mut s, 1e-8, 10)
        .is_err());
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
#[ignore = "builds with the pinned native Rattle toolchain on Apple Silicon"]
fn rattle_inspection() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let main = tmp.path().join("main.rt");
    std::fs::write(
        tmp.path().join("kernel.rt"),
        include_str!("../src/kernel.rt"),
    )?;
    std::fs::write(
        &main,
        r#"
mod kernel;
fn main() -> u8 {
    let stress = [6.0, 30.0, 45.0, 36.0, -42.0, -6.0];
    let p = kernel::principal_stresses(stress);
    let e = kernel::elastic_strain(stress, 1000.0, 0.25);
    let expected_p = [90.0, 18.0, -27.0];
    let expected_e = [-0.01275, 0.01725, 0.036, 0.09, -0.105, -0.015];
    for i in 0..3 {
        if !p[i].is_finite() || (p[i] - expected_p[i]).abs() > 1e-12 { return 1; }
    }
    for i in 0..6 {
        if !e[i].is_finite() || (e[i] - expected_e[i]).abs() > 1e-15 { return 2; }
    }
    if kernel::strain_norm_squared([0.0, 0.0, 0.0, 1.0, 0.0, 0.0]) != 0.5 { return 3; }
    0
}
"#,
    )?;
    let status = std::process::Command::new("../../tools/rattle/rattle-mac")
        .arg(main)
        .status()?;
    assert!(
        status.success(),
        "Rattle inspection check failed with {status}"
    );
    Ok(())
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn build_rattle_solver(dir: &std::path::Path) -> std::path::PathBuf {
    use std::path::Path;
    use std::process::Command;

    let core = Path::new(env!("CARGO_MANIFEST_DIR"));
    let wrapper = std::env::var_os("RATTLE_MAC")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| core.join("../../tools/rattle/rattle-mac"));
    let binary = dir.join("serial");
    let build = Command::new(wrapper)
        .arg(core.join("src/main.rt"))
        .arg("-o")
        .arg(&binary)
        .status()
        .unwrap();
    assert!(build.success());
    binary
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
#[ignore = "builds with the pinned native Rattle toolchain on Apple Silicon"]
fn rattle_bar_and_stdin_match_the_mixed_traction_solution() {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let tmp = tempfile::tempdir().unwrap();
    let binary = build_rattle_solver(tmp.path());
    // The executable checks every bar node and element before printing.
    assert!(Command::new(&binary).status().unwrap().success());
    let run = |input: &str| {
        let mut child = Command::new(&binary)
            .arg("--stdin")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    };
    let input = "4 1 1e3 0.25 1e-12 20\n\
                 0 0 0 1 1 1 0 0 0\n\
                 1 0 0 0 1 1 4 0 0\n\
                 0 1 0 0 0 1 7 5 0\n\
                 0 0 1 0 0 0 9 8 6\n\
                 0 1 2 3\n";
    let result = run(input);
    assert!(result.status.success(), "{:?}", result.stderr);
    let response = String::from_utf8(result.stdout).unwrap();
    let rows: Vec<_> = response.lines().collect();
    assert_eq!(rows.len(), 6);
    let numbers = |line: &str| {
        line.split_whitespace()
            .skip(2)
            .map(|s| s.parse::<f64>().unwrap())
            .collect::<Vec<_>>()
    };
    assert!(rows[0].starts_with("solution "));
    assert!(numbers(rows[0])[0] <= 1e-12);
    assert!(rows[4].starts_with("node 3 "));
    near_array(
        numbers(rows[4]).try_into().unwrap(),
        [0.135, 0.12, 0.0225, 0., 0., 0.],
        1e-14,
    );
    assert!(rows[5].starts_with("tet 0 "));
    let stress = numbers(rows[5]);
    near_array(
        stress[..6].try_into().unwrap(),
        [24., 30., 36., 42., 48., 54.],
        1e-11,
    );
    near(stress[6], 21060f64.sqrt(), 1e-11);
    let duplicate = format!("{}1 2 0 3\n", input.replacen("4 1", "4 2", 1));
    let hinge = input.replacen("4 1", "6 2", 1).replace(
        "0 1 2 3\n",
        "0 -1 0 0 0 0 0 0 0\n0 0 -1 0 0 0 0 0 0\n0 1 2 3\n0 1 4 5\n",
    );
    for (deck, reason) in [(duplicate, "duplicate"), (hinge, "full faces")] {
        let rejected = run(&deck);
        assert_eq!(rejected.status.code(), Some(1));
        assert!(rejected.stdout.is_empty());
        assert!(String::from_utf8_lossy(&rejected.stderr).contains(reason));
    }
    for invalid in [
        input.replace("0 1 2 3", "0 1 3 2"),
        input.replace("1e-12 20", "1e-12 1"),
        input.replace("0 1 2 3", "0 1 2 4"),
        input.replace("1e3", "nan"),
        input.replace("0 1 2 3", ""),
        format!("{input}extra\n"),
    ] {
        let rejected = run(&invalid);
        assert!(!rejected.status.success());
        assert!(rejected.stdout.is_empty());
        assert!(!rejected.stderr.is_empty());
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
#[ignore = "builds with the pinned native Rattle toolchain on Apple Silicon"]
fn rattle_sparse_budget_keeps_the_same_irregular_solid_solution() -> anyhow::Result<()> {
    use rattle_core::{build_mesh, Geometry, MeshSettings};
    use std::fmt::Write;
    use std::process::Command;

    // At 1 MiB the initial one-edge-per-tet estimate fits, but the
    // deduplicated graph does not. Perturb the interior off the grid.
    let size = [14., 7., 6.];
    let mesh = build_mesh(
        &Geometry::Block { size_mm: size },
        &MeshSettings {
            divisions: Some([14, 7, 6]),
            ..Default::default()
        },
    )?;
    let (n, m) = (mesh.nodes.len(), mesh.tets.len());
    let mut deck = format!("{n} {m} 70000 0.3 1e-9 1000\n");
    for (i, &p) in mesh.nodes.iter().enumerate() {
        let [mut x, y, z] = p;
        if (0..3).all(|a| p[a] > 0. && p[a] < size[a]) {
            x += 0.15 * (i as f64).sin();
        }
        let lock = u8::from(x == 0.);
        let fy = if p == size { -1 } else { 0 };
        writeln!(deck, "{x} {y} {z} {lock} {lock} {lock} 0 {fy} 0")?;
    }
    for [a, b, c, d] in mesh.tets {
        writeln!(deck, "{a} {b} {c} {d}")?;
    }
    let tmp = tempfile::tempdir()?;
    let binary = build_rattle_solver(tmp.path());
    let path = tmp.path().join("solid.deck");
    std::fs::write(&path, &deck)?;
    let execute = |budget: Option<&str>| -> std::io::Result<_> {
        let mut cmd = Command::new(&binary);
        cmd.env_remove("RATTLE_FEA_SPARSE_MIB");
        if let Some(value) = budget {
            cmd.env("RATTLE_FEA_SPARSE_MIB", value);
        }
        cmd.arg("--stdin")
            .stdin(std::fs::File::open(&path)?)
            .output()
    };
    let run = |budget: Option<&str>| -> anyhow::Result<_> {
        let output = execute(budget)?;
        let diagnostic = String::from_utf8(output.stderr)?;
        assert!(output.status.success(), "{diagnostic}");
        assert_eq!(
            diagnostic.contains("Skipping edge assembly"),
            budget.is_some()
        );
        let text = String::from_utf8(output.stdout)?;
        let (header, fields) = text.split_once('\n').unwrap();
        let words: Vec<_> = header.split_whitespace().collect();
        assert_eq!(words[0], "solution");
        assert!((0.0..=1e-9).contains(&words[2].parse::<f64>()?));
        assert_eq!(fields.lines().count(), n + m);
        Ok((words[1].parse::<usize>()?, fields.to_owned()))
    };
    let (steps, sparse) = run(None)?;
    let (fallback_steps, fallback) = run(Some("1"))?;
    assert!(steps > 16 && steps < fallback_steps);
    for budget in ["0", "invalid"] {
        let (disabled_steps, disabled) = run(Some(budget))?;
        assert_eq!(fallback_steps, disabled_steps);
        assert!(fallback == disabled);
    }
    for (i, (a, b)) in sparse.lines().zip(fallback.lines()).enumerate() {
        let mut a = a.split_whitespace();
        let mut b = b.split_whitespace();
        assert_eq!((a.next(), a.next()), (b.next(), b.next()));
        for _ in 0..if i < n { 6 } else { 7 } {
            near(a.next().unwrap().parse()?, b.next().unwrap().parse()?, 1e-8);
        }
        assert_eq!((a.next(), b.next()), (None, None));
    }

    // The true-residual check may use only the remaining iterations.
    let limit = |count: usize| deck.replacen("1e-9 1000", &format!("1e-9 {count}"), 1);
    std::fs::write(&path, limit(steps))?;
    let (used, last) = run(None)?;
    assert_eq!(used, steps);
    assert!(last == sparse);
    std::fs::write(&path, limit(steps - 1))?;
    let short = execute(None)?;
    assert!(!short.status.success() && short.stdout.is_empty());
    assert!(
        String::from_utf8(short.stderr)?.contains(&format!("status=1 iterations={} ", steps - 1))
    );
    Ok(())
}
