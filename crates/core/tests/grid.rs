use rattle_core::{
    build_mesh, grid, materials, pcg, Cancel, Geometry, Material, Mesh, MeshSettings, System, V3,
};

fn block(cells: [usize; 3], size_mm: V3) -> Mesh {
    build_mesh(
        &Geometry::Block { size_mm },
        &MeshSettings {
            divisions: Some(cells),
            ..MeshSettings::default()
        },
    )
    .unwrap()
}

fn rollers(mesh: &Mesh) -> Vec<[bool; 3]> {
    mesh.nodes.iter().map(|p| p.map(|x| x == 0.0)).collect()
}

// Dense test-only B^T D B assembly, independent of the kernel and stencil.
// Each Tet4 has exactly one edge parallel to each axis. Differences on
// those three edges give the gradient of every linear shape function.
fn assemble(mesh: &Mesh, material: &Material) -> Vec<Vec<f64>> {
    let n = 3 * mesh.nodes.len();
    let mut k = vec![vec![0.0; n]; n];
    let nu = material.poisson;
    let c = material.young_mpa / ((1.0 + nu) * (1.0 - 2.0 * nu));
    for &tet in &mesh.tets {
        let p = mesh.vertices(tet);
        let mut g = [[0.0; 3]; 4];
        let mut vol = 1.0 / 6.0;
        for a in 0..3 {
            for i in 0..4 {
                for j in i + 1..4 {
                    let h = p[j][a] - p[i][a];
                    if h != 0.0 && (0..3).all(|b| a == b || p[i][b] == p[j][b]) {
                        g[i][a] = -1.0 / h;
                        g[j][a] = 1.0 / h;
                        vol *= h.abs();
                    }
                }
            }
        }
        let mut b = [[0.0; 6]; 12];
        for (i, [x, y, z]) in g.into_iter().enumerate() {
            b[3 * i] = [x, 0., 0., y, 0., z];
            b[3 * i + 1] = [0., y, 0., x, z, 0.];
            b[3 * i + 2] = [0., 0., z, 0., y, x];
        }
        let global = |i: usize| 3 * tet[i / 3] as usize + i % 3;
        for (i, e) in b.iter().enumerate() {
            let mut s = [0.; 6];
            for a in 0..3 {
                s[a] = c * ((1.0 - nu) * e[a] + nu * (e[(a + 1) % 3] + e[(a + 2) % 3]));
                s[a + 3] = 0.5 * c * (1.0 - 2.0 * nu) * e[a + 3];
            }
            for (j, v) in b.iter().enumerate() {
                k[global(j)][global(i)] += vol * (0..6).map(|a| v[a] * s[a]).sum::<f64>();
            }
        }
    }
    k
}

#[test]
fn all_columns_including_reactions_match_independent_tet_assembly() {
    for cells in [[1, 1, 1], [1, 3, 4], [3, 1, 2], [4, 3, 1], [5, 3, 2]] {
        let mesh = block(cells, [9.5, 3.2, 1.1]);
        let mut fixed = rollers(&mesh);
        fixed[mesh.nodes.len() / 2 + 1][2] = true;
        let material = materials()[0].clone();
        let k = assemble(&mesh, &material);
        let system = grid::build(&mesh, &material, &fixed, &Cancel::default()).unwrap();
        let mut x = vec![[0.; 3]; mesh.nodes.len()];
        let mut y = vec![[f64::NAN; 3]; x.len()];
        for col in 0..k.len() {
            x.as_flattened_mut()[col] = 1.0;
            for constrained in [false, true] {
                system.apply(&x, &mut y, constrained);
                for (row, &v) in y.as_flattened().iter().enumerate() {
                    if constrained && (fixed.as_flattened()[row] || fixed.as_flattened()[col]) {
                        assert_eq!(v, 0.0);
                    } else {
                        let expected = k[row][col];
                        assert!(
                            (v - expected).abs() <= 2e-14 * k[row][row],
                            "{cells:?} ({row},{col}): {v} vs {expected}"
                        );
                    }
                }
            }
            x.as_flattened_mut()[col] = 0.0;
        }
    }
}

// Independently factor every free row and column of a small V-cycle.
// Includes a stretched mesh, one unchanged axis, odd counts and partial locks.
#[test]
fn preconditioner_is_symmetric_positive_definite_on_free_components() {
    let mesh = block([5, 4, 3], [16., 3., 1.]);
    let mut fixed = rollers(&mesh);
    fixed[43] = [false, true, true];
    let free: Vec<_> = fixed
        .as_flattened()
        .iter()
        .enumerate()
        .filter_map(|(i, locked)| (!locked).then_some(i))
        .collect();
    for nu in [-0.45, 0.3, 0.45] {
        let mut material = materials()[0].clone();
        material.poisson = nu;
        let system = grid::build(&mesh, &material, &fixed, &Cancel::default()).unwrap();
        let mut x = vec![[0.; 3]; mesh.nodes.len()];
        let mut y = vec![[f64::NAN; 3]; x.len()];
        let mut m = vec![vec![0.0; free.len()]; free.len()];
        for (j, &col) in free.iter().enumerate() {
            x.as_flattened_mut()[col] = 1.0;
            system.precondition(&x, &mut y);
            for (&locked, &v) in fixed.as_flattened().iter().zip(y.as_flattened()) {
                if locked {
                    assert_eq!(v, 0.0);
                }
            }
            for (i, &row) in free.iter().enumerate() {
                m[i][j] = y.as_flattened()[row];
            }
            x.as_flattened_mut()[col] = 0.0;
        }
        for i in 0..m.len() {
            for j in 0..i {
                let scale = (m[i][i] * m[j][j]).sqrt();
                assert!((m[i][j] - m[j][i]).abs() < 5e-13 * scale);
            }
        }
        for i in 0..m.len() {
            for j in 0..=i {
                let pivot = m[i][j] - (0..j).map(|t| m[i][t] * m[j][t]).sum::<f64>();
                if i == j {
                    assert!(pivot > 0.0, "nu {nu} pivot {i} = {pivot}");
                    m[i][i] = pivot.sqrt();
                } else {
                    m[i][j] = pivot / m[j][j];
                }
            }
        }
    }
}

struct Operator<'a>(&'a dyn System);

impl pcg::Operator for Operator<'_> {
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

// The structured block has equal-area triangles on each face.
fn traction(mesh: &Mesh, component: usize, force: f64) -> Vec<V3> {
    let mut rhs = vec![[0.; 3]; mesh.nodes.len()];
    let tip = mesh.face_index("x+").unwrap();
    let triangles = mesh.faces[tip].triangles;
    for facet in mesh.facets.iter().filter(|f| f.face as usize == tip) {
        for i in facet.nodes {
            rhs[i as usize][component] += force / (3 * triangles) as f64;
        }
    }
    rhs
}

#[test]
fn uniaxial_traction_recovers_displacement_energy_and_reactions() {
    for cells in [[1, 1, 1], [13, 9, 7], [32, 6, 3], [21, 17, 25]] {
        let size = [60., 17., 11.];
        let mesh = block(cells, size);
        let material = materials()[0].clone();
        let fixed = rollers(&mesh);
        let system = grid::build(&mesh, &material, &fixed, &Cancel::default()).unwrap();
        let force = 1000.;
        let rhs = traction(&mesh, 0, force);
        let mut u = vec![[0.0; 3]; rhs.len()];
        let (iterations, residual, status) = pcg::pcg(&Operator(&*system), &rhs, &mut u, 1e-8, 100);
        assert_eq!(status, 0, "{cells:?} {iterations} {residual}");
        assert!(
            residual <= 1e-8 && iterations < 70,
            "{cells:?} {iterations} {residual}"
        );
        let mut ku = vec![[0.; 3]; u.len()];
        system.apply(&u, &mut ku, false);
        let strain = force / (size[1] * size[2] * material.young_mpa);
        let tip_u = strain * size[0];
        let nu = material.poisson;
        let mut reaction = 0.0;
        let mut free_error = 0.0;
        let mut energy = 0.0;
        for (i, &[x, y, z]) in mesh.nodes.iter().enumerate() {
            let exact = [x * strain, -nu * y * strain, -nu * z * strain];
            for a in 0..3 {
                assert!((u[i][a] - exact[a]).abs() < 1e-7 * tip_u);
                energy += 0.5 * u[i][a] * ku[i][a];
                if !fixed[i][a] {
                    free_error += (ku[i][a] - rhs[i][a]).powi(2);
                } else if a == 0 {
                    reaction += ku[i][a];
                }
            }
        }
        assert!((free_error / pcg::dot(&rhs, &rhs)).sqrt() <= 1e-8);
        assert!((reaction + force).abs() < 1e-7 * force);
        assert!((energy - 0.5 * force * tip_u).abs() < 1e-8 * force * tip_u);
    }
}

#[test]
fn rejects_stale_grid_data_and_honors_cancellation() {
    let mut mesh = block([3, 5, 2], [6.0, 7.0, 8.0]);
    let material = materials()[0].clone();
    let fixed = rollers(&mesh);
    let cancel = Cancel::default();
    assert!(grid::build(&mesh, &material, &fixed, &Cancel::new(true)).is_err());
    assert!(grid::build(&mesh, &material, &fixed[1..], &cancel).is_err());
    mesh.nodes.swap(1, 2);
    assert!(grid::build(&mesh, &material, &fixed, &cancel).is_err());
    mesh.nodes.swap(1, 2);
    mesh.tets.pop();
    assert!(grid::build(&mesh, &material, &fixed, &cancel).is_err());
    mesh.grid = Some([usize::MAX, 1, 1]);
    assert!(grid::build(&mesh, &material, &fixed, &cancel).is_err());
}

#[test]
fn concurrent_cycles_do_not_share_active_buffers_or_respond_to_locked_loads() {
    let mesh = block([22, 21, 20], [6.0, 7.0, 8.0]);
    let fixed = rollers(&mesh);
    let system = grid::build(&mesh, &materials()[0], &fixed, &Cancel::default()).unwrap();
    let run = |locked_only: bool| {
        let r: Vec<_> = fixed
            .iter()
            .map(|m| m.map(|lock| f64::from(locked_only == lock)))
            .collect();
        let mut z = vec![[f64::NAN; 3]; r.len()];
        system.precondition(&r, &mut z);
        z
    };
    let expected = run(false);
    let (a, b) = rayon::join(|| run(false), || run(true));
    assert_eq!(a, expected);
    assert!(b.as_flattened().iter().all(|v| *v == 0.0));
}

// cargo test --release -p rattle-core --test grid million_node -- --ignored --nocapture
#[test]
#[ignore = "one million nodes and 5,821,794 tetrahedra"]
fn million_node_cantilevers() {
    use rattle_core::kernel;

    for size in [[100.; 3], [120., 24., 16.]] {
        let mesh = block([99; 3], size);
        assert_eq!(mesh.nodes.len(), 1_000_000);
        assert_eq!(mesh.tets.len(), 5_821_794);
        let fixed: Vec<_> = mesh.nodes.iter().map(|p| [p[0] == 0.0; 3]).collect();
        let rhs = traction(&mesh, 2, -500.);
        let mut u = vec![[0.0; 3]; rhs.len()];
        let material = materials()[0].clone();
        let start = std::time::Instant::now();
        let system = grid::build(&mesh, &material, &fixed, &Cancel::default()).unwrap();
        let (iterations, residual, status) = pcg::pcg(&Operator(&*system), &rhs, &mut u, 1e-8, 100);
        eprintln!("{size:?} mm, {} threads, setup + PCG {:?}, {iterations} iterations, residual {residual:e}", rayon::current_num_threads(), start.elapsed());
        assert_eq!(status, 0);
        assert!(iterations < 80 && residual <= 1e-8);
        let mut ku = vec![[0.0; 3]; rhs.len()];
        system.apply(&u, &mut ku, false);
        let check = |forces: &[V3]| {
            let mut reaction = 0.0;
            let mut error = 0.0;
            for i in 0..forces.len() {
                if fixed[i][2] {
                    reaction += forces[i][2];
                } else {
                    for j in 0..3 {
                        error += (forces[i][j] - rhs[i][j]).powi(2);
                    }
                }
            }
            let relative = (error / pcg::dot(&rhs, &rhs)).sqrt();
            assert!(relative <= 1e-8, "{relative:e}");
            assert!((reaction - 500.).abs() < 5e-5);
            assert!(pcg::dot(&u, forces) > 0.0);
            relative
        };
        check(&ku);

        // Verify the actual mesh coordinates, even at non-binary spacing,
        // independently of the block stencil. Keep this outside the timer.
        ku.fill([0.0; 3]);
        let (lambda, mu) = kernel::lame(material.young_mpa, material.poisson);
        for &tet in &mesh.tets {
            let (volume, g) = kernel::gradients(mesh.vertices(tet));
            let strain = kernel::strain(g, tet.map(|i| u[i as usize]));
            let stress = kernel::stress(strain, lambda, mu);
            for (i, force) in tet
                .into_iter()
                .zip(kernel::internal_forces(g, stress, volume))
            {
                for a in 0..3 {
                    ku[i as usize][a] += force[a];
                }
            }
        }
        eprintln!("Element force residual {:.6e}", check(&ku));
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
#[ignore = "compiles the same stiffness and multigrid arithmetic with Rattle MPE"]
fn rattle_grid_matches_native_interior_and_corner_forces() -> anyhow::Result<()> {
    use std::{fs, path::Path, process::Command};

    let core = Path::new(env!("CARGO_MANIFEST_DIR"));
    let wrapper = std::env::var_os("RATTLE_MAC")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| core.join("../../tools/rattle/rattle-mac"));
    let tmp = tempfile::tempdir()?;
    fs::copy(core.join("src/kernel.rt"), tmp.path().join("kernel.rt"))?;
    fs::copy(core.join("src/grid/math.rt"), tmp.path().join("math.rt"))?;
    let main = tmp.path().join("main.rt");
    fs::write(
        &main,
        r#"
mod kernel;
mod math;
fn main() -> u8 {
    let (lambda, mu) = kernel::lame(200000.0, 0.3);
    let cell = math::cell_stiffness([1., 2., 3.], lambda, mu).unwrap();
    let w = math::damping(&cell);
    if !(w > 0.0 && w < 1.0) { return 1; }
    let interior = math::stencil(&cell, 0);
    let corner = math::stencil(&cell, 26);
    let offsets = [1usize, 3, 4, 9, 10, 12, 13];
    let mut blocks = [[[0.0; 3]; 3]; 7];
    let mut edges = Vec::new();
    for j in 0..7 {
        blocks[j] = interior[j + 8];
        edges.push((-(offsets[j] as isize), corner[6 - j]));
    }
    let mut x = [[0.0; 3]; 27];
    x[13] = [1., 2., 3.];
    let a = math::interior(&x, 13, &offsets, &blocks);
    let b = math::boundary(&x, 26, &edges);
    println!("{} {} {} {} {} {}", a[0], a[1], a[2], b[0], b[1], b[2]);
    0
}
"#,
    )?;
    let result = Command::new(wrapper).arg(main).output()?;
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let values = String::from_utf8(result.stdout)?;
    let actual: Vec<f64> = values
        .split_whitespace()
        .map(str::parse)
        .collect::<Result<_, _>>()?;
    let mesh = block([2; 3], [2., 4., 6.]);
    let fixed = rollers(&mesh);
    let mut material = materials()[0].clone();
    material.young_mpa = 200000.;
    material.poisson = 0.3;
    let grid = grid::build(&mesh, &material, &fixed, &Cancel::default())?;
    let mut x = [[0.; 3]; 27];
    x[13] = [1., 2., 3.];
    let mut y = [[0.; 3]; 27];
    grid.apply(&x, &mut y, false);
    assert_eq!(actual.len(), 6);
    for (v, expected) in actual.into_iter().zip(y[13].into_iter().chain(y[26])) {
        assert!((v - expected).abs() <= 1e-12 * expected.abs().max(1.0));
    }
    Ok(())
}
