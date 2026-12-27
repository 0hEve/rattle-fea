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
