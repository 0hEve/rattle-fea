use rattle_core::{kernel, pcg, sparse, Cancel, Material, Mesh, System, V3};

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
