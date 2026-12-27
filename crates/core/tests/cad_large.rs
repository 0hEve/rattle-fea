//! Run separately from the small CAD fixtures. This exercises the mesher and
//! incidence checks near the node cap without allocating a solver or results.
use rattle_core::{build_mesh, mesh_stats, Geometry, MeshSettings, MAX_NODES};
use std::path::PathBuf;

#[test]
#[ignore = "native Gmsh, large mesh, allow several GiB of memory"]
fn dense_step_bar() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/cad/bar.step");
    let settings = MeshSettings {
        size_mm: 0.19,
        ..Default::default()
    };
    let mesh = build_mesh(&Geometry::Step { path }, &settings).unwrap();
    let stats = mesh_stats(&mesh).unwrap();
    println!("{stats:#?}");
    assert!((800_000..=MAX_NODES).contains(&stats.nodes));
    assert!(stats.elements > 4_000_000);
    assert!((stats.volume_mm3 - 10_000.).abs() < 1e-6);
    assert_eq!(mesh.faces.len(), 6);
    let ends: Vec<_> = mesh
        .faces
        .iter()
        .filter(|f| f.normal[0].abs() > 0.99)
        .collect();
    assert_eq!(ends.len(), 2);
    assert!(ends.iter().all(|f| (f.area_mm2 - 100.).abs() < 1e-6));
}
