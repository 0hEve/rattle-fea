use rattle_core::kernel::{block, gradients, internal_forces, lame, strain, stress, von_mises};
use rattle_core::V3;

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
    }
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

use rattle_core::pcg::{self, Operator};
use std::cell::Cell;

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
