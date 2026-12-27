use super::msh::read;
use crate::{Mesh, V3};

const TETRA: [V3; 4] = [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];

fn parse(nodes: &[V3], surface: &[[u32; 3]], tet: [u32; 4]) -> anyhow::Result<(Mesh, Vec<String>)> {
    let mut b = format!(
        "$MeshFormat\n2.2 1 8\n\x01\0\0\0\n$EndMeshFormat\n$Nodes\n{}\n",
        nodes.len()
    )
    .into_bytes();
    for (i, p) in nodes.iter().enumerate().rev() {
        b.extend((i as u32 + 1).to_le_bytes());
        for v in p {
            b.extend(v.to_le_bytes());
        }
    }
    b.extend(format!("\n$EndNodes\n$Elements\n{}\n", surface.len() + 1).bytes());
    let mut add = |ns: &[u32]| b.extend(ns.iter().flat_map(|x| x.to_le_bytes()));
    add(&[2, surface.len() as u32, 2]);
    for (i, &[a, b, c]) in surface.iter().enumerate() {
        add(&[i as u32 + 1, 0, [73, 4, 73, 9, 10][i], a, b, c]);
    }
    add(&[4, 1, 2, 6, 0, 1]);
    add(&tet);
    b.extend(b"\n$EndElements\n");
    read(&b[..], 5, "step")
}

const SURFACE: [[u32; 3]; 4] = [[1, 2, 3], [1, 2, 4], [1, 3, 4], [2, 3, 4]];

#[test]
fn signed_tet_and_real_surface_tags_survive_shuffled_records() {
    let (mesh, ids) = parse(&TETRA, &SURFACE, [1, 2, 4, 3]).unwrap();
    assert_eq!(ids, ["step:4", "step:9", "step:73"]);
    assert_eq!(mesh.nodes, TETRA);
    assert_eq!(mesh.tets, [[0, 1, 2, 3]]);
    assert_eq!(
        mesh.facets.iter().map(|f| f.face).collect::<Vec<_>>(),
        [2, 0, 2, 1]
    );
    assert!(mesh.facets.iter().all(|f| f.owner == 0));
    assert_eq!(mesh.facets[0].nodes, [0, 2, 1]);
}

#[test]
fn missing_duplicate_or_invalid_cells_are_rejected() {
    let tet = [1, 2, 3, 4];
    assert!(parse(&TETRA, &SURFACE[..3], tet).is_err());
    let mut duplicate = SURFACE.to_vec();
    duplicate.push(SURFACE[0]);
    assert!(parse(&TETRA, &duplicate, tet).is_err());
    assert!(parse(&TETRA, &SURFACE, [1, 2, 3, 0]).is_err());
    assert!(parse(&TETRA, &SURFACE, [1, 2, 3, 5]).is_err());
    assert!(parse(&TETRA, &SURFACE, [1, 2, 3, 1]).is_err());
    let mut bad = TETRA;
    bad[3][2] = f64::INFINITY;
    assert!(parse(&bad, &SURFACE, tet).is_err());
}

#[test]
fn node_limit_is_checked_before_reading_or_allocating_node_records() {
    let b = b"$MeshFormat\n2.2 1 8\n\x01\0\0\0\n$EndMeshFormat\n$Nodes\n4294967295\n";
    let err = read(&b[..], 100, "step").unwrap_err().to_string();
    assert!(err.contains("max_nodes=100"), "{err}");
}
