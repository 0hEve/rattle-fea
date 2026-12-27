use super::*;
use crate::{build_mesh, kernel, Geometry, Mesh, MeshSettings};

fn block() -> Mesh {
    build_mesh(
        &Geometry::Block {
            size_mm: [35.7, 14.2, 3.8],
        },
        &MeshSettings {
            divisions: Some([15, 11, 7]),
            ..Default::default()
        },
    )
    .unwrap()
}

#[test]
fn require_the_entire_ordered_block_and_reject_invalid_strides() {
    let Mesh {
        mut nodes,
        mut tets,
        ..
    } = block();
    assert_eq!(dimensions(&nodes, &tets), Some([16, 12, 8]));
    assert_eq!(dimensions(&nodes, &tets[1..]), None);
    assert_eq!(dimensions(&nodes, &tets[..tets.len() - 1]), None);
    assert_eq!(dimensions(&nodes[..nodes.len() - 1], &tets), None);
    for ids in [
        [0, 1, 0, 0],
        [0, 1, 17, 17],
        [0, 1, 17, 208],
        [0, 1, u32::MAX - 1, u32::MAX],
        [0, 1, 3, u32::MAX],
    ] {
        let saved = std::mem::replace(&mut tets[0], ids);
        assert!(dimensions(&nodes, &tets).is_none());
        tets[0] = saved;
    }
    let last = tets.len() - 1;
    tets.swap(last, last - 1);
    assert!(dimensions(&nodes, &tets).is_none());
    tets.swap(last, last - 1);

    // One changed coordinate or a pair of reversed axes still permits
    // positive tet volumes but cannot use the canonical block stencil.
    let x = nodes[789][0];
    nodes[789][0] = x.next_up();
    assert!(dimensions(&nodes, &tets).is_none());
    nodes[789][0] = x;
    for p in &mut nodes {
        p[0] = -p[0];
        p[2] = -p[2];
    }
    assert!(dimensions(&nodes, &tets).is_none());
}

fn compare<const N: usize>(actual: &[[f64; N]], reference: &[[f64; N]]) {
    assert_eq!(actual.len(), reference.len());
    let mut error = 0.0;
    let mut norm = 0.0;
    for (a, b) in actual.as_flattened().iter().zip(reference.as_flattened()) {
        error += (a - b).powi(2);
        norm += b * b;
    }
    assert!(
        (error / norm).sqrt() < 1e-8,
        "field error {}",
        (error / norm).sqrt()
    );
}

#[test]
fn mixed_loads_partial_locks_and_prescribed_motion_match_the_edge_solver() {
    let mesh = block();
    let mut fixed: Vec<_> = mesh.nodes.iter().map(|p| p.map(|x| x == 0.0)).collect();
    fixed[789] = [false, true, true];
    let mut forces = vec![[0.0; 3]; mesh.nodes.len()];
    forces[0] = [-10., 4., 7.];
    forces[789] = [15., 3., -4.];
    forces[1111] = [4., -73., 192.];
    let problem = serial::Problem {
        nodes: &mesh.nodes,
        tets: &mesh.tets,
        fixed: &fixed,
        forces: &forces,
        young_mpa: 70_000.,
        poisson: 0.32,
    };
    let (l, m) = kernel::lame(problem.young_mpa, problem.poisson);
    // This small mesh fits the original edge graph. Use the full solve as
    // the reference and run the stencil directly on the same reduced load.
    let mut prescribed = vec![[0.; 3]; mesh.nodes.len()];
    prescribed[0] = [0.0007, -0.0001, 0.0005];
    prescribed[789][2] = -0.0003;
    let mut u_ref = prescribed.clone();
    let mut r_ref = vec![[f64::NAN; 3]; mesh.nodes.len()];
    let mut s_ref = vec![[f64::NAN; 6]; mesh.tets.len()];
    let (steps, relative, status) = problem
        .solve(&mut u_ref, &mut r_ref, &mut s_ref, 1e-10, 500)
        .unwrap();
    assert_eq!(status, 0, "residual {relative:e} after {steps} steps");

    let fields = |u: &[V3]| {
        let mut r: Vec<_> = forces.iter().map(|f| f.map(|v| -v)).collect();
        let mut stresses = Vec::new();
        for &tet in &mesh.tets {
            let (v, g) = kernel::gradients(serial::gather(&mesh.nodes, tet));
            let stress = kernel::stress(kernel::strain(g, serial::gather(u, tet)), l, m);
            stresses.push(stress);
            let local = kernel::internal_forces(g, stress, v);
            for (i, f) in tet.into_iter().zip(local) {
                for (a, b) in r[i as usize].iter_mut().zip(f) {
                    *a += b;
                }
            }
        }
        (r, stresses)
    };
    let mut rhs = fields(&prescribed).0;
    for (f, mask) in rhs.as_flattened_mut().iter_mut().zip(fixed.as_flattened()) {
        *f = if *mask { 0. } else { -*f };
    }
    let mut u = vec![[0.; 3]; mesh.nodes.len()];
    assert_eq!(
        iterate(&problem, l, f64::NAN, &rhs, &mut u, 1e-10, 100),
        None
    );
    assert_eq!(iterate(&problem, l, m, &rhs, &mut u, 1e-10, 16), Some(16));
    u.fill([0.; 3]);
    let steps = iterate(&problem, l, m, &rhs, &mut u, 1e-10, 500).unwrap();
    assert!((17..500).contains(&steps));
    for (a, b) in u
        .as_flattened_mut()
        .iter_mut()
        .zip(prescribed.as_flattened())
    {
        *a += b;
    }
    let (reactions, stresses) = fields(&u);
    compare(&u, &u_ref);
    // Reference reactions vanish on free components, so this also tests
    // the free residual by reassembling every element in the original deck.
    compare(&reactions, &r_ref);
    compare(&stresses, &s_ref);
}

#[test]
fn v_cycle_is_symmetric_positive_and_masks_locked_components() {
    use pcg::Operator;

    // Odd cell counts, one uncoarsenable axis and partial interior locks.
    let n = [40, 2, 23];
    let mut fixed = vec![[false; 3]; 40 * 2 * 23];
    for (i, lock) in fixed.iter_mut().enumerate() {
        *lock = [i % 40 == 0, i % 23 == 0, i < 80];
    }
    let (l, m) = kernel::lame(70_000., -0.2);
    let (levels, sites, edges, factor) = hierarchy(n, [53., 1., 9.], &fixed, l, m).unwrap();
    let grid = Grid {
        levels: &levels,
        sites: &sites,
        edges: &edges,
        factor: &factor,
    };
    let apply = |phase: f64| {
        let r: Vec<V3> = (0..fixed.len())
            .map(|i| std::array::from_fn(|a| (phase * (3 * i + a) as f64).sin()))
            .collect();
        let mut z = vec![[f64::NAN; 3]; r.len()];
        grid.precondition(&r, &mut z);
        for (&v, &locked) in z.as_flattened().iter().zip(fixed.as_flattened()) {
            if locked {
                assert_eq!(v, 0.0);
            }
        }
        let energy = pcg::dot(&r, &z);
        assert!(energy.is_finite() && energy > 0.0);
        (r, z, energy)
    };
    let (x, mx, a) = apply(0.134);
    let (y, my, b) = apply(0.237);
    assert!((pcg::dot(&x, &my) - pcg::dot(&mx, &y)).abs() < 1e-12 * (a * b).sqrt());
}

#[test]
fn stretched_million_node_hierarchy_stays_within_the_workspace_bound() {
    // Halving a different direction each time can give more than twice as
    // many coarse nodes as fine nodes. Only masks are needed for this check.
    let fixed = vec![[false; 3]; 1_000_000];
    let (l, m) = kernel::lame(70_000., 0.3);
    let (levels, sites, _, _) =
        hierarchy([4, 4, 62_500], [3., 300., 625_000_000.], &fixed, l, m).unwrap();
    assert!(levels.last().unwrap().count() <= DIRECT_NODES);
    assert!((3_000_000..4_000_000).contains(&sites.len()));
    assert_eq!(std::mem::size_of::<Site>(), 4);
}
