use rattle_core::{
    build_mesh, kernel, pcg, solve, sparse, Cancel, Constraint, Geometry, Load, Material, Mesh,
    MeshSettings, Study, System, V3,
};

fn material(nu: f64) -> Material {
    Material {
        name: "test".into(),
        young_mpa: 70_000.,
        poisson: nu,
        density_kg_m3: 2700.,
        yield_mpa: None,
    }
}

// Irregular, positively oriented tetrahedra with shuffled node numbers.
// Keep the outer planes flat for supports and loads.
fn warped([nx, ny, nz]: [usize; 3]) -> Mesh {
    let n = (nx + 1) * (ny + 1) * (nz + 1);
    let mut ids: Vec<_> = (0..n as u32).collect();
    let mut state = 0x4abc_348a_u32;
    let mut random = || {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        state
    };
    for i in 1..n {
        ids.swap(i, random() as usize % (i + 1));
    }
    let mut mesh = Mesh {
        nodes: vec![[0.; 3]; n],
        tets: Vec::with_capacity(6 * nx * ny * nz),
        ..Mesh::default()
    };
    let stride = [1, nx + 1, (nx + 1) * (ny + 1)];
    for z in 0..=nz {
        for y in 0..=ny {
            for x in 0..=nx {
                let i = x + stride[1] * y + stride[2] * z;
                mesh.nodes[ids[i] as usize] = std::array::from_fn(|a| {
                    let v = [x, y, z][a];
                    if v == 0 || v == [nx, ny, nz][a] {
                        v as f64
                    } else {
                        v as f64 + 0.24 * (random() as f64 / u32::MAX as f64 - 0.5)
                    }
                });
                if x < nx && y < ny && z < nz {
                    let d = i + stride.iter().sum::<usize>();
                    for a in 0..3 {
                        let j = i + stride[a];
                        let k = d - stride[a];
                        mesh.tets
                            .push([ids[i], ids[j], ids[d - stride[(a + 2) % 3]], ids[d]]);
                        mesh.tets
                            .push([ids[i], ids[k], ids[i + stride[(a + 2) % 3]], ids[d]]);
                    }
                }
            }
        }
    }
    mesh
}

fn dot(x: &[V3], y: &[V3]) -> f64 {
    x.iter()
        .flatten()
        .zip(y.iter().flatten())
        .map(|(x, y)| x * y)
        .sum()
}

fn relative_error(x: &[V3], y: &[V3]) -> f64 {
    let d2: f64 = x
        .iter()
        .flatten()
        .zip(y.iter().flatten())
        .map(|(a, b)| (a - b).powi(2))
        .sum();
    (d2 / dot(y, y)).sqrt()
}

// Independent element loop through B u → D ε → V Bᵀ σ. Never uses the
// stiffness sub-block function, the sparse graph or its implicit diagonal.
fn elements(mesh: &Mesh, mat: &Material, u: &[V3]) -> (Vec<V3>, f64) {
    let (lambda, mu) = kernel::lame(mat.young_mpa, mat.poisson);
    let mut f = vec![[0.; 3]; mesh.nodes.len()];
    let mut energy = 0.;
    for &tet in &mesh.tets {
        let (volume, g) = kernel::gradients(mesh.vertices(tet));
        assert!(volume > 0.);
        let strain = kernel::strain(g, tet.map(|i| u[i as usize]));
        let stress = kernel::stress(strain, lambda, mu);
        energy += 0.5 * volume * strain.iter().zip(stress).map(|(a, b)| a * b).sum::<f64>();
        for (i, force) in tet
            .into_iter()
            .zip(kernel::internal_forces(g, stress, volume))
        {
            for a in 0..3 {
                f[i as usize][a] += force[a];
            }
        }
    }
    (f, energy)
}

fn project(x: &mut [V3], fixed: &[[bool; 3]]) {
    for (v, mask) in x.iter_mut().zip(fixed) {
        for a in 0..3 {
            if mask[a] {
                v[a] = 0.;
            }
        }
    }
}

#[test]
fn irregular_mesh_matches_element_forces_reactions_and_energy() {
    let mesh = warped([5, 4, 3]);
    let mat = material(0.31);
    let fixed: Vec<_> = mesh
        .nodes
        .iter()
        .map(|&[x, y, z]| [x == 0., y == 0., z == 0.])
        .collect();
    let system = sparse::build(&mesh, &mat, &fixed, &Cancel::new(false)).unwrap();
    assert_eq!(system.name(), "Tet4 sparse block IC(0)");
    let input: Vec<_> = mesh
        .nodes
        .iter()
        .map(|&[x, y, z]| [y * z - x, x.sin() + z, x * y])
        .collect();
    let mut u = input.clone();
    project(&mut u, &fixed);
    let (mut reference, energy) = elements(&mesh, &mat, &u);
    let mut f = vec![[f64::NAN; 3]; u.len()];
    system.apply(&u, &mut f, false);
    assert!(relative_error(&f, &reference) < 2e-14);
    assert!(energy > 0. && (0.5 * dot(&u, &f) / energy - 1.).abs() < 2e-14);
    project(&mut reference, &fixed);
    assert!(relative_error(&f, &reference) > 0.1);
    system.apply(&input, &mut f, true);
    assert!(relative_error(&f, &reference) < 2e-14);
    for (force, mask) in f.iter().zip(&fixed) {
        for a in 0..3 {
            if mask[a] {
                assert_eq!(force[a], 0.);
            }
        }
    }
}

#[test]
fn rounding_sweep_projects_locked_equations_and_honors_cancel() {
    let mesh = warped([2, 1, 1]);
    let fixed: Vec<_> = mesh
        .nodes
        .iter()
        .map(|&[x, y, z]| [x == 0., y == 0., z == 0.])
        .collect();
    let system = sparse::build(&mesh, &material(0.3), &fixed, &Cancel::default()).unwrap();
    let mut x = vec![[0.; 3]; mesh.nodes.len()];
    let mut rhs = vec![[1., -2., 3.]; x.len()];
    project(&mut rhs, &fixed);
    let mut r = rhs.clone();
    assert!(matches!(
        system.refine(&mut x, &mut r, &Cancel::new(true)),
        pcg::Refinement::Cancelled
    ));
    assert_eq!(r, rhs);
    assert!(matches!(
        system.refine(&mut x, &mut r, &Cancel::default()),
        pcg::Refinement::Candidate
    ));
    let mut ku = vec![[0.; 3]; x.len()];
    system.apply(&x, &mut ku, true);
    assert!(dot(&r, &r) < dot(&rhs, &rhs));
    for i in 0..x.len() {
        for a in 0..3 {
            if fixed[i][a] {
                assert_eq!((x[i][a], r[i][a]), (0., 0.));
            }
            assert!((r[i][a] - (rhs[i][a] - ku[i][a])).abs() < 1e-13);
        }
    }
}

#[test]
fn rigid_motion_has_no_internal_force() {
    let mesh = warped([3, 3, 2]);
    let n = mesh.nodes.len();
    let fixed = vec![[false; 3]; n];
    let system = sparse::build(&mesh, &material(0.3), &fixed, &Cancel::new(false)).unwrap();
    let mut f = vec![[f64::NAN; 3]; n];
    system.apply(&vec![[1e12, -2e12, 3e12]; n], &mut f, false);
    assert!(f.iter().all(|v| *v == [0.; 3]));
    let rotation: Vec<_> = mesh
        .nodes
        .iter()
        .map(|&[x, y, z]| [z - y, x - z, y - x])
        .collect();
    system.apply(&rotation, &mut f, false);
    assert!(f.iter().flatten().all(|v| v.abs() < 1e-8));
}

#[test]
fn matrix_and_preconditioner_are_symmetric_positive_on_free_components() {
    // Cross multiple row chunks and nested-dissection separators.
    let mesh = warped([23, 19, 17]);
    let fixed: Vec<_> = mesh
        .nodes
        .iter()
        .map(|&[x, y, _]| [x == 0., x == 0. || y == 0., x == 0.])
        .collect();
    let system = sparse::build(&mesh, &material(0.44), &fixed, &Cancel::new(false)).unwrap();
    assert!(system.name().contains("two-level"));
    let u: Vec<_> = mesh
        .nodes
        .iter()
        .map(|&[x, y, z]| [x.sin(), 2. * y, x - z])
        .collect();
    let v: Vec<_> = mesh
        .nodes
        .iter()
        .map(|&[x, y, z]| [z * x, y.cos(), z])
        .collect();
    for precondition in [false, true] {
        let run = |x: &[V3]| {
            let mut out = vec![[f64::NAN; 3]; x.len()];
            if precondition {
                system.precondition(x, &mut out);
            } else {
                system.apply(x, &mut out, true);
            }
            out
        };
        let a = run(&u);
        let b = run(&v);
        let norm = (dot(&u, &a) * dot(&v, &b)).sqrt();
        assert!(dot(&u, &a) > 0. && dot(&v, &b) > 0.);
        assert!((dot(&u, &b) - dot(&a, &v)).abs() < 1e-12 * norm);
        let mut free = u.clone();
        project(&mut free, &fixed);
        let mut projected = a.clone();
        project(&mut projected, &fixed);
        assert_eq!(projected, a);
        assert_eq!(run(&free), a);
    }
}

#[test]
fn scheduling_does_not_change_the_factor_or_coarse_correction() {
    // Cross multiple separators and restriction chunks on a shuffled graph.
    let mesh = warped([26, 25, 23]);
    let fixed: Vec<_> = mesh.nodes.iter().map(|p| [p[0] == 0.; 3]).collect();
    let run = |threads| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| {
                let op = sparse::build(&mesh, &material(0.3), &fixed, &Cancel::new(false)).unwrap();
                assert!(op.name().contains("two-level"));
                let mut out = vec![[0.; 3]; mesh.nodes.len()];
                op.precondition(&mesh.nodes, &mut out);
                out
            })
    };
    assert!(run(1) == run(3));
}

struct Adapter<'a>(&'a dyn System);
impl pcg::Operator for Adapter<'_> {
    fn apply(&self, x: &[V3], y: &mut [V3]) {
        self.0.apply(x, y, true);
    }
    fn precondition(&self, r: &[V3], z: &mut [V3]) {
        self.0.precondition(r, z);
    }
    fn progress(&self, _: usize, _: f64) -> bool {
        true
    }
}

fn bending(dims: [usize; 3], nu: f64, limit: usize) {
    let mesh = warped(dims);
    let mat = material(nu);
    let start = std::time::Instant::now();
    let fixed: Vec<_> = mesh.nodes.iter().map(|p| [p[0] == 0.; 3]).collect();
    let system = sparse::build(&mesh, &mat, &fixed, &Cancel::new(false)).unwrap();
    let setup = start.elapsed();
    let rhs: Vec<_> = mesh
        .nodes
        .iter()
        .map(|p| {
            if p[0] == dims[0] as f64 {
                [0., -1., 0.]
            } else {
                [0.; 3]
            }
        })
        .collect();
    let mut u = vec![[0.; 3]; rhs.len()];
    let start = std::time::Instant::now();
    let result = pcg::pcg(&Adapter(&*system), &rhs, &mut u, 1e-8, limit);
    let elapsed = start.elapsed();
    eprintln!(
        "{} with {} nodes and {} tets, setup {setup:?}, PCG {elapsed:?}, {result:?}",
        system.name(),
        mesh.nodes.len(),
        mesh.tets.len()
    );
    assert_eq!(result.2, 0, "{result:?}");
    assert!(result.1 <= 1e-8);
    let (mut f, _) = elements(&mesh, &mat, &u);
    let reaction: f64 = f
        .iter()
        .zip(&fixed)
        .filter(|(_, mask)| mask[1])
        .map(|(force, _)| force[1])
        .sum();
    let load = ((dims[1] + 1) * (dims[2] + 1)) as f64;
    assert!((reaction / load - 1.).abs() < 1e-6);
    project(&mut f, &fixed);
    let residual = relative_error(&f, &rhs);
    eprintln!(
        "Independent free residual {residual:e}, net Y = {} N",
        reaction - load
    );
    assert!(residual < 1.1e-8);
}

#[test]
fn cantilever_converges_with_balanced_support_reactions() {
    bending([42, 6, 6], 0.33, 500);
}

#[test]
fn weak_pivots_do_not_change_the_solved_equations() {
    // Numerical stress case for the shifted factor, not a physical
    // recommendation to use linear tetrahedra near incompressibility.
    bending([8, 5, 4], 0.48, 250);
}

#[test]
fn two_level_converges_on_shuffled_bending() {
    bending([30, 19, 14], 0.3, 100);
}

fn solid() -> (Study, Mesh) {
    let study = Study {
        geometry: Geometry::Block {
            size_mm: [32., 20., 12.],
        },
        mesh: MeshSettings {
            divisions: Some([32, 20, 12]),
            ..Default::default()
        },
        constraints: ["x-", "y-", "z-"]
            .into_iter()
            .enumerate()
            .map(|(i, face)| Constraint {
                face: face.into(),
                lock: std::array::from_fn(|a| a == i),
            })
            .collect(),
        loads: vec![Load::Force {
            face: "x+".into(),
            total_n: [1000., 0., 0.],
        }],
        material: material(0.3),
        ..Default::default()
    };
    let mut mesh = build_mesh(&study.geometry, &study.mesh).unwrap();
    mesh.grid = None;
    (study, mesh)
}

#[test]
fn two_level_preserves_axial_stress_rollers_and_cancellation() {
    let (mut study, mut mesh) = solid();
    for p in &mut mesh.nodes {
        if (0..3).all(|a| p[a] > 0. && p[a] < [32., 20., 12.][a]) {
            p[0] += 0.1 * p[1].sin();
            p[1] += 0.1 * p[2].sin();
            p[2] += 0.1 * p[0].cos();
        }
    }
    study.solver.relative_tolerance = 1e-10;
    let cancel = Cancel::new(false);
    let answer = solve(&mesh, &study, &cancel, &|_, _| {}).unwrap();
    assert!(answer.summary.backend.contains("two-level"));
    assert!(answer.summary.relative_residual <= 1e-10);
    let stress = 1000. / (20. * 12.);
    let strain = stress / study.material.young_mpa;
    for (p, u) in mesh.nodes.iter().zip(&answer.displacement) {
        let exact = [strain * p[0], -0.3 * strain * p[1], -0.3 * strain * p[2]];
        for a in 0..3 {
            assert!((u[a] - exact[a]).abs() < 1e-11);
            if p[a] == 0. {
                assert_eq!(u[a], 0.);
            }
        }
    }
    for s in &answer.stress {
        assert!((s[0] - stress).abs() < 1e-6);
        assert!(s[1..].iter().all(|v| v.abs() < 1e-6));
    }
    assert!(answer.summary.imbalance_n.iter().all(|v| v.abs() < 1e-6));
    let err = solve(&mesh, &study, &cancel, &|iteration, _| {
        if iteration == 1 {
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    })
    .unwrap_err();
    assert!(err.to_string().contains("cancel"));
}

#[test]
fn long_edges_keep_the_fine_equations_and_skip_the_banded_solve() {
    let (study, mut mesh) = solid();
    for p in &mut mesh.nodes {
        if p[0] == 32. {
            p[0] = 100.;
        }
    }
    let fixed: Vec<_> = mesh.nodes.iter().map(|p| [p[0] == 0.; 3]).collect();
    let system = sparse::build(&mesh, &study.material, &fixed, &Cancel::new(false)).unwrap();
    assert!(!system.name().contains("two-level"));
    let u: Vec<_> = mesh.nodes.iter().map(|p| [p[0], 0., 0.]).collect();
    let (expected, _) = elements(&mesh, &study.material, &u);
    let mut out = vec![[0.; 3]; u.len()];
    system.apply(&u, &mut out, false);
    assert!(relative_error(&out, &expected) < 1e-12);
    system.precondition(&u, &mut out);
    assert!(dot(&u, &out) > 0.);
}

#[test]
#[ignore = "large memory and runtime, use --release --ignored --nocapture"]
fn million_nodes() {
    bending([99; 3], 0.3, 2000);
}

#[test]
fn cancellation_and_bad_connectivity_return_errors() {
    let mut mesh = warped([1, 1, 1]);
    let fixed = vec![[false; 3]; mesh.nodes.len()];
    let mat = material(0.3);
    let error = |mesh: &Mesh, cancel| {
        sparse::build(mesh, &mat, &fixed, &Cancel::new(cancel))
            .err()
            .unwrap()
            .to_string()
    };
    assert!(error(&mesh, true).contains("cancel"));
    mesh.tets[0].swap(1, 2);
    assert!(error(&mesh, false).contains("volume"));
    mesh.tets[0][0] = mesh.tets[0][1];
    assert!(error(&mesh, false).contains("volume"));
    mesh.tets[0][0] = u32::MAX;
    assert!(error(&mesh, false).contains("missing node"));
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
#[ignore = "compile the shared sparse kernels with Rattle MPE"]
fn rattle_sparse_kernels() -> anyhow::Result<()> {
    use std::{fs, path::Path, process::Command};

    let core = Path::new(env!("CARGO_MANIFEST_DIR"));
    let wrapper = std::env::var_os("RATTLE_MAC")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| core.join("../../tools/rattle/rattle-mac"));
    let tmp = tempfile::tempdir()?;
    for name in ["blocks.rt", "transfer.rt"] {
        fs::copy(core.join("src/sparse").join(name), tmp.path().join(name))?;
    }
    let main = tmp.path().join("main.rt");
    fs::write(
        &main,
        r#"
mod blocks;
mod transfer;
fn main() -> u8 {
    let w = transfer::weights([0.75, 0.5, 0.25]);
    let mut v = [0.0; 3];
    for i in 0..8 {
        transfer::add_scaled(&mut v, w[i], [(i & 1) as f64, ((i >> 1) & 1) as f64, (i >> 2) as f64]);
    }
    assert!(v[0] == 0.75 && v[1] == 0.5 && v[2] == 0.25);
    let mut out = [[0.0; 3]; 3];
    let k = transfer::project([[1.0; 3]; 3], [true, false, false], [false, true, false]);
    transfer::add_block(&mut out, 2.0, k);
    assert!(out[0][0] == 0.0 && out[1][1] == 0.0);
    assert!(blocks::dot(out[2], [1.0; 3]) == 4.0);

    // At 2^53 a proposed +1.5 rounds to +2. Only one equation is free.
    let mut u = [[9007199254740992.0, 0.0, 0.0], [0.0; 3]];
    let mut r = [[1.5, 0.0, 0.0], [0.0; 3]];
    let fixed = [[false, true, true], [true; 3]];
    blocks::refine_row(0, &[1], &[[[-1.0; 3]; 3]], &fixed, &mut u, &mut r);
    assert!(u[0][0] == 9007199254740994.0 && r[0][0] == -0.5);
    assert!(r[0][1] == 0.0 && r[1][0] == 0.0);

    // Symmetric tridiagonal matrix with diagonal [4,5,5] and off-diagonal 2.
    let mut a = [4.0, 2.0];
    let mut rest = [5.0, 2.0, 5.0, 0.0];
    assert!(transfer::eliminate(&mut a, &mut rest, 0.0));
    let mut b = [rest[0], rest[1]];
    let mut c = [rest[2], rest[3]];
    assert!(transfer::eliminate(&mut b, &mut c, 0.0));
    let mut empty = [0.0; 0];
    assert!(transfer::eliminate(&mut c, &mut empty, 0.0));
    let mut x = [8.0, 18.0, 19.0];
    transfer::solve(&[a[0], a[1], b[0], b[1], c[0], c[1]], 2, &mut x);
    assert!(x[0] == 1.0 && x[1] == 2.0 && x[2] == 3.0);
    0
}
"#,
    )?;
    assert!(Command::new(wrapper).arg(main).status()?.success());
    Ok(())
}
