use super::{attach, read, BATCH_SIZE};
use crate::{build_mesh, mesh, mesh_stats, Geometry, Mesh, MeshSettings, Sum};

// A single MSH block spanning the batch boundary, with alternating orientations.
// The known block boundary gives us independent owners and outward windings.
fn grid(n: usize) -> (Mesh, Vec<u8>, usize) {
    let mut mesh = build_mesh(
        &Geometry::Block {
            size_mm: [n as f64; 3],
        },
        &MeshSettings {
            divisions: Some([n; 3]),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(mesh.tets.len() > BATCH_SIZE);
    mesh.grid = None;
    // Put the worst elements in the partial batch, with an exact tie.
    mesh.nodes.last_mut().unwrap()[2] = (n - 1) as f64 + 1. / 8192.;
    mesh.facets.reverse();
    let mut data = format!(
        "$MeshFormat\n2.2 1 8\n\x01\0\0\0\n$EndMeshFormat\n$Nodes\n{}\n",
        mesh.nodes.len()
    )
    .into_bytes();
    for (i, p) in mesh.nodes.iter().enumerate() {
        data.extend((i as u32 + 1).to_le_bytes());
        data.extend(p.iter().flat_map(|x| x.to_le_bytes()));
    }
    let count = mesh.tets.len() + mesh.facets.len();
    data.extend(format!("\n$EndNodes\n$Elements\n{count}\n").bytes());
    let mut words = |w: &[u32]| data.extend(w.iter().flat_map(|n| n.to_le_bytes()));
    words(&[2, mesh.facets.len() as u32, 2]);
    for (i, f) in mesh.facets.iter().enumerate() {
        let [a, b, c] = f.nodes.map(|n| n + 1);
        words(&[i as u32 + 1, 0, f.face + 1, c, b, a]);
    }
    words(&[4, mesh.tets.len() as u32, 2]);
    for (i, tet) in mesh.tets.iter().enumerate() {
        let mut nodes = tet.map(|n| n + 1);
        if i % 2 == 0 {
            nodes.swap(2, 3);
        }
        words(&[(mesh.facets.len() + i + 1) as u32, 0, 1]);
        words(&nodes);
    }
    let start = data.len() - mesh.tets.len() * 28;
    data.extend(b"\n$EndElements\n");
    (mesh, data, start)
}

#[test]
fn dense_import_preserves_order_winding_measurements_and_first_minimum() {
    compare_grid(23);
}

#[test]
#[ignore = "one million nodes in binary MSH, run separately in release mode"]
fn million_node_binary_import() {
    compare_grid(99);
}

fn compare_grid(n: usize) {
    let (expected, data, _) = grid(n);
    assert_eq!(expected.nodes.len(), (n + 1).pow(3));
    let mut volume = Sum::default();
    for &tet in &expected.tets {
        volume.add(mesh::tet_geometry(expected.vertices(tet)).0 / 6.);
    }
    let stats = mesh_stats(&expected).unwrap();
    assert!(stats.warnings[0].contains(&format!("element {} ", expected.tets.len() - 6)));
    for threads in [1, 4] {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap();
        let (actual, ids, sum) = pool
            .install(|| read(&data[..], expected.nodes.len(), "step"))
            .unwrap();
        assert_eq!(
            ids,
            ["step:1", "step:2", "step:3", "step:4", "step:5", "step:6"]
        );
        assert!(
            actual.nodes == expected.nodes,
            "node coordinates or order changed"
        );
        assert!(
            actual.tets == expected.tets,
            "tetrahedron connectivity or order changed"
        );
        assert_eq!(actual.warnings, stats.warnings);
        assert_eq!(sum.to_bits(), volume.value.to_bits());
        assert_eq!(actual.facets.len(), expected.facets.len());
        for (f, e) in actual.facets.iter().zip(&expected.facets) {
            assert_eq!((f.nodes, f.face, f.owner), (e.nodes, e.face, e.owner));
        }
    }
}

#[test]
fn earlier_geometry_error_wins_over_a_later_truncated_record() {
    let (mesh, mut data, start) = grid(23);
    // Duplicate the first node, then stop after the next record's tags.
    for i in [BATCH_SIZE + 3, BATCH_SIZE - 1] {
        let p = start + i * 28;
        data.copy_within(p + 12..p + 16, p + 16);
        let err = read(&data[..p + 40], mesh.nodes.len(), "step").unwrap_err();
        let id = mesh.facets.len() + i + 1;
        assert!(
            err.to_string().contains(&format!("tetrahedron {id}.")),
            "{err}"
        );
    }
}

#[test]
fn parallel_buckets_report_the_first_non_manifold_face_in_node_order() {
    let (mut mesh, _, _) = grid(23);
    let high = mesh.facets[0];
    let low = *mesh.facets.last().unwrap();
    mesh.facets.extend([high, high, low]);
    let err = attach(&mut mesh).unwrap_err();
    assert!(
        err.to_string()
            .ends_with("two records per mesh face, got 3"),
        "{err}"
    );
}
