use rattle_core::mesh::{describe_faces, tet_point_weights};
use rattle_core::{
    build_mesh, build_mesh_cancellable, mesh_stats, Cancel, Facet, Geometry, Mesh, MeshSettings,
    MAX_NODES, V3,
};
use std::collections::HashMap;
use std::time::Instant;

fn block(size_mm: V3, divisions: [usize; 3]) -> Mesh {
    build_mesh(
        &Geometry::Block { size_mm },
        &MeshSettings {
            divisions: Some(divisions),
            ..MeshSettings::default()
        },
    )
    .unwrap()
}

fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= 1e-12 * expected.abs(),
        "{actual:e} != {expected:e}"
    );
}

fn close_vec(actual: V3, expected: V3) {
    for (a, e) in actual.into_iter().zip(expected) {
        close(a, e);
    }
}

// Use the base triangle's normal to check both orientation and volume.
fn signed_six_volume([a, b, c, d]: [V3; 4]) -> f64 {
    let [x, y, z] = [b, c, d].map(|p| [p[0] - a[0], p[1] - a[1], p[2] - a[2]]);
    (x[1] * y[2] - x[2] * y[1]) * z[0]
        + (x[2] * y[0] - x[0] * y[2]) * z[1]
        + (x[0] * y[1] - x[1] * y[0]) * z[2]
}

#[test]
fn cancelled_build_stops_before_generating_a_block_or_opening_cad() {
    let cancel = Cancel::new(true);
    for geometry in [
        Geometry::Block { size_mm: [1.; 3] },
        Geometry::Step {
            path: "missing.step".into(),
        },
    ] {
        let error =
            build_mesh_cancellable(&geometry, &MeshSettings::default(), &cancel).unwrap_err();
        assert_eq!(error.to_string(), "Meshing cancelled");
    }
}

#[test]
fn target_size_rounds_up_and_explicit_divisions_override_it() {
    let size_mm = [7.0, 2.1, 0.5];
    let geometry = Geometry::Block { size_mm };
    let mut settings = MeshSettings {
        size_mm: 2.0,
        ..MeshSettings::default()
    };
    let mesh = build_mesh(&geometry, &settings).unwrap();
    assert_eq!(mesh.grid, Some([4, 2, 1]));
    assert_eq!(mesh.nodes[0], [0.0; 3]);
    assert_eq!(mesh.nodes[1], [1.75, 0.0, 0.0]);
    assert_eq!(mesh.nodes[5], [0.0, 1.05, 0.0]);
    assert_eq!(mesh.nodes[15], [0.0, 0.0, 0.5]);
    assert_eq!(mesh.nodes.last(), Some(&size_mm));
    assert!(!mesh.warnings.is_empty());

    settings.divisions = Some([3, 5, 6]);
    settings.size_mm = 1e-12;
    let mut mesh = build_mesh(&geometry, &settings).unwrap();
    assert_eq!(mesh.grid, settings.divisions);
    assert_eq!(mesh.nodes.last(), Some(&size_mm));
    // Three cells across and a 28:1 spacing ratio warrant both checks.
    assert_eq!(mesh.warnings.len(), 2);
    assert!(mesh.warnings.iter().any(|w| w.contains("quality")));
    assert_eq!(mesh_stats(&mesh).unwrap().warnings, mesh.warnings);

    // Refresh element shape after an edit, preserving the cell-count warning.
    for point in &mut mesh.nodes {
        point[0] /= 10.;
    }
    let warnings = mesh_stats(&mesh).unwrap().warnings;
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].contains("bending"));
}

#[test]
fn unit_cube_uses_all_six_diagonal_paths() {
    let mesh = block([1.0; 3], [1; 3]);
    let mut tets = mesh.tets.clone();
    tets.iter_mut().for_each(|tet| tet.sort());
    tets.sort();
    assert_eq!(
        tets,
        [
            [0, 1, 3, 7],
            [0, 1, 5, 7],
            [0, 2, 3, 7],
            [0, 2, 6, 7],
            [0, 4, 5, 7],
            [0, 4, 6, 7],
        ]
    );
    let s = mesh_stats(&mesh).unwrap();
    close(s.volume_mm3, 1.0);
    close(s.min_quality, 1.2 / 4.0_f64.cbrt());
    close(s.mean_quality, s.min_quality);
    assert_eq!(s.warnings, mesh.warnings);
}

#[test]
fn point_weights_resolve_both_sides_of_a_translated_oblique_face() {
    let at = |p: V3| p.map(|x| 1e12 + x);
    let a = at([0.; 3]);
    let b = at([4., 2., 1.]);
    let c = at([-1., 3., 1.]);
    let upper = [a, b, c, at([2., -1., 4.])];
    let lower = [a, c, b, at([-2., 1., -4.])];
    let inside = at([19. / 16., 11. / 16., 39. / 16.]);
    assert_eq!(
        tet_point_weights(upper, inside),
        Some([1., 2., 5., 8.].map(|w| w / 16.))
    );
    let face = at([0.75, 1.25, 0.5]);
    for tet in [upper, lower] {
        assert_eq!(tet_point_weights(tet, face), Some([0.5, 0.25, 0.25, 0.]));
    }
    // Both element boxes still contain the point one representable step away.
    let below = [face[0], face[1], face[2].next_down()];
    assert!(tet_point_weights(upper, below).is_none());
    assert!(tet_point_weights(lower, below).is_some());
}

#[test]
fn interiors_pair_and_every_exterior_triangle_points_out_of_its_unique_owner() {
    let mesh = block([7.0, 5.0, 3.0], [2, 3, 4]);
    let mut incident: HashMap<[u32; 3], Vec<usize>> = HashMap::new();
    for (index, &tet) in mesh.tets.iter().enumerate() {
        close(signed_six_volume(mesh.vertices(tet)), 105.0 / 24.0);
        for i in 0..4 {
            let mut key = [tet[i], tet[(i + 1) % 4], tet[(i + 2) % 4]];
            key.sort();
            incident.entry(key).or_default().push(index);
        }
    }
    for facet in &mesh.facets {
        let mut key = facet.nodes;
        key.sort();
        assert_eq!(incident.remove(&key).unwrap(), [facet.owner as usize]);
        let other = mesh.tets[facet.owner as usize]
            .into_iter()
            .find(|n| !key.contains(n))
            .unwrap();
        let [a, b, c] = facet.nodes;
        assert!(signed_six_volume(mesh.vertices([a, b, c, other])) < 0.0);
        let axis = facet.face as usize / 2;
        let plane = if facet.face % 2 == 0 {
            0.0
        } else {
            [7.0, 5.0, 3.0][axis]
        };
        assert!(key.iter().all(|&n| mesh.nodes[n as usize][axis] == plane));
    }
    assert!(incident.values().all(|owners| owners.len() == 2));
}

#[test]
fn named_faces_have_exact_bounds_and_area_weighted_descriptors() {
    let size = [7.0, 5.0, 3.0];
    let divisions = [2, 3, 4];
    let mesh = block(size, divisions);
    assert_eq!(mesh.faces.len(), 6);
    for (i, id) in ["x-", "x+", "y-", "y+", "z-", "z+"].iter().enumerate() {
        assert_eq!(mesh.face_index(id).unwrap(), i);
        let face = &mesh.faces[i];
        let axis = i / 2;
        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
        let mut min = [0.0; 3];
        let mut max = size;
        let mut normal = [0.0; 3];
        if i % 2 == 0 {
            max[axis] = 0.0;
            normal[axis] = -1.0;
        } else {
            min[axis] = size[axis];
            normal[axis] = 1.0;
        }
        assert_eq!(face.min_mm, min);
        assert_eq!(face.max_mm, max);
        close_vec(
            face.center_mm,
            std::array::from_fn(|j| 0.5 * (min[j] + max[j])),
        );
        close_vec(face.normal, normal);
        close(face.area_mm2, size[u] * size[v]);
        assert_eq!(face.triangles, 2 * divisions[u] * divisions[v]);
    }
    let stats = mesh_stats(&mesh).unwrap();
    assert_eq!(
        (stats.nodes, stats.elements, stats.triangles),
        (60, 144, 104)
    );
    assert_eq!(stats.min_mm, [0.0; 3]);
    assert_eq!(stats.max_mm, size);
    close(stats.volume_mm3, 105.0);
    close(stats.min_edge_mm, 0.75);
    close(stats.max_edge_mm, 3.5_f64.hypot(5.0 / 3.0).hypot(0.75));
}

fn facet(nodes: [u32; 3]) -> Facet {
    Facet {
        nodes,
        owner: 0,
        face: 0,
    }
}

fn right_tet() -> Mesh {
    Mesh {
        nodes: vec![[0.0; 3], [2.0, 0.0, 0.0], [0.0, 3.0, 0.0], [0.0, 0.0, 4.0]],
        tets: vec![[0, 1, 2, 3]],
        facets: vec![facet([0, 1, 2]), facet([0, 3, 1])],
        ..Mesh::default()
    }
}

#[test]
fn point_weights_do_not_round_a_near_miss_onto_a_face() {
    let mesh = right_tet();
    let tet = mesh.vertices(mesh.tets[0]);
    // x/2 + y/3 + z/4 rounds to 1 for both points.
    assert_eq!(
        tet_point_weights(tet, [0.5, 0.75, 2.]),
        Some([0., 0.25, 0.25, 0.5])
    );
    assert!(tet_point_weights(tet, [0.5, 0.75, 2_f64.next_up()]).is_none());
}

#[test]
fn arbitrary_groups_correct_winding_and_preserve_nonunit_average_normals() {
    let mut mesh = right_tet();
    describe_faces(&mut mesh, &["fold".into()]).unwrap();
    let face = &mesh.faces[0];
    assert_eq!(mesh.facets[0].nodes, [0, 2, 1]);
    assert_eq!(mesh.facets[1].nodes, [0, 1, 3]);
    assert_eq!(face.area_mm2, 7.0);
    close_vec(face.center_mm, [2.0 / 3.0, 3.0 / 7.0, 16.0 / 21.0]);
    close_vec(face.normal, [0.0, -4.0 / 7.0, -3.0 / 7.0]);
    assert_eq!(face.min_mm, [0.0; 3]);
    assert_eq!(face.max_mm, [2.0, 3.0, 4.0]);

    mesh.facets.extend([facet([0, 2, 3]), facet([1, 2, 3])]);
    describe_faces(&mut mesh, &["shell".into()]).unwrap();
    assert_eq!(mesh.faces.len(), 1);
    assert_eq!(mesh.faces[0].id, "shell");
    close(mesh.faces[0].area_mm2, 13.0 + 61.0_f64.sqrt());
    close_vec(mesh.faces[0].normal, [0.0; 3]);
}

#[test]
fn invalid_face_assignments_fail_without_partial_changes() {
    let mut mesh = right_tet();
    for ids in [vec![], vec![" "], vec!["a", "a"], vec!["a", "empty"]] {
        let ids: Vec<_> = ids.into_iter().map(String::from).collect();
        assert!(describe_faces(&mut mesh, &ids).is_err());
    }
    let ids = ["region".to_string()];
    let good = mesh.facets[1];
    mesh.nodes.push([1.0; 3]);
    for bad in [
        Facet { face: 1, ..good },
        Facet {
            owner: u32::MAX,
            ..good
        },
        facet([4, 1, 2]),
        facet([u32::MAX, 1, 2]),
        facet([0, 1, 1]),
    ] {
        mesh.facets[1] = bad;
        assert!(describe_faces(&mut mesh, &ids).is_err());
        assert_eq!(mesh.facets[0].nodes, [0, 1, 2]);
        assert!(mesh.faces.is_empty());
    }
    mesh.facets[1] = good;
    mesh.tets[0][3] = 8;
    assert!(describe_faces(&mut mesh, &ids).is_err());
    mesh.tets[0][3] = 3;
    mesh.nodes[3][2] = 0.0;
    assert!(describe_faces(&mut mesh, &ids).is_err());
}

#[test]
fn regular_tet_mean_ratio_is_one_over_many_length_scales() {
    let root3 = 3.0_f64.sqrt();
    for scale in [1e-100, 1.0, 1e100] {
        let mesh = Mesh {
            nodes: [
                [0.0; 3],
                [1.0, 0.0, 0.0],
                [0.5, root3 / 2.0, 0.0],
                [0.5, root3 / 6.0, (2.0_f64 / 3.0).sqrt()],
            ]
            .map(|p| p.map(|v| (v - 3.0) * scale))
            .to_vec(),
            tets: vec![[0, 1, 2, 3]],
            ..Mesh::default()
        };
        let stats = mesh_stats(&mesh).unwrap();
        close(stats.min_quality, 1.0);
        close(stats.mean_quality, 1.0);
        close(stats.min_edge_mm, scale);
        close(stats.max_edge_mm, scale);
        close(stats.volume_mm3, scale.powi(3) / (6.0 * 2.0_f64.sqrt()));
    }
}

#[test]
fn mixed_tet_quality_and_warnings_include_the_worst_cell() {
    let h = 1e-4;
    let mesh = Mesh {
        nodes: vec![
            [0.0; 3],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0, 0.0, -h],
        ],
        tets: vec![[0, 1, 2, 3], [0, 2, 1, 4]],
        warnings: vec!["import warning".into()],
        ..Mesh::default()
    };
    let stats = mesh_stats(&mesh).unwrap();
    let q = |height: f64| 12.0 * (height / 2.0).powf(2.0 / 3.0) / (6.0 + 3.0 * height * height);
    close(stats.min_quality, q(h));
    close(stats.mean_quality, 0.5 * (q(1.0) + q(h)));
    close(stats.volume_mm3, (1.0 + h) / 6.0);
    close(stats.min_edge_mm, h);
    close(stats.max_edge_mm, 2.0_f64.sqrt());
    assert_eq!(stats.warnings[0], "import warning");
    assert!(stats.warnings[1].contains("quality at element 1"));
}

#[test]
fn reject_bad_sizes_counts_and_limits_before_allocation() {
    let cube = Geometry::Block { size_mm: [1.0; 3] };
    let mut settings = MeshSettings::default();
    for bad in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(build_mesh(
            &Geometry::Block {
                size_mm: [1.0, bad, 1.0]
            },
            &settings
        )
        .is_err());
        assert!(build_mesh(
            &cube,
            &MeshSettings {
                size_mm: bad,
                ..settings.clone()
            }
        )
        .is_err());
        assert!(build_mesh(
            &cube,
            &MeshSettings {
                min_size_mm: Some(bad),
                ..settings.clone()
            }
        )
        .is_err());
    }
    settings.min_size_mm = Some(5.0);
    assert!(build_mesh(&cube, &settings).is_err());
    settings.min_size_mm = None;
    settings.size_mm = f64::from_bits(1);
    assert!(build_mesh(&cube, &settings).is_err());
    settings.size_mm = 1.0;
    for divisions in [
        [0, 2, 2],
        [usize::MAX, 1, 1],
        [usize::MAX / 2, 2, 4],
        [100; 3],
    ] {
        settings.divisions = Some(divisions);
        assert!(build_mesh(&cube, &settings).is_err());
    }
    settings.divisions = Some([1; 3]);
    for scale in [1e-200, 1e200] {
        assert!(build_mesh(
            &Geometry::Block {
                size_mm: [scale; 3]
            },
            &settings
        )
        .is_err());
    }
    for max in [0, 7, MAX_NODES + 1] {
        settings.max_nodes = max;
        assert!(build_mesh(&cube, &settings).is_err());
    }
    settings.max_nodes = 8;
    assert_eq!(build_mesh(&cube, &settings).unwrap().nodes.len(), 8);
}

#[test]
fn reject_missing_nonfinite_degenerate_and_inverted_elements() {
    assert!(mesh_stats(&Mesh::default()).is_err());
    let mut mesh = right_tet();
    for tet in [[0, 1, 2, 4], [0, 1, 2, 2], [0, 2, 1, 3]] {
        mesh.tets[0] = tet;
        assert!(mesh_stats(&mesh).is_err());
    }
    mesh.tets[0] = [0, 1, 2, 3];
    for z in [0.0, f64::NAN, f64::INFINITY, f64::MAX] {
        mesh.nodes[3][2] = z;
        assert!(mesh_stats(&mesh).is_err());
    }
    mesh.tets.clear();
    assert!(mesh_stats(&mesh).is_err());
}

#[test]
fn large_stats_preserve_volume_and_report_first_bad_element_in_order() {
    let mut mesh = block([0.3, 0.1, 0.7], [15, 16, 17]);
    let stats = mesh_stats(&mesh).unwrap();
    close(stats.volume_mm3, 0.021);
    mesh.tets[5000].swap(1, 2);
    mesh.tets[13000][2] = u32::MAX;
    let error = mesh_stats(&mesh).unwrap_err().to_string();
    assert!(error.contains("element 5000"), "{error}");
}

#[test]
#[ignore = "allocates a full million-node mesh. Run with --release --ignored --nocapture"]
fn million_nodes() {
    let start = Instant::now();
    let mesh = block([120.0, 90.0, 75.0], [99; 3]);
    let built = start.elapsed();
    let start = Instant::now();
    let s = mesh_stats(&mesh).unwrap();
    let measured = start.elapsed();
    assert_eq!(s.nodes, 1_000_000);
    assert_eq!(s.elements, 5_821_794);
    assert_eq!(s.triangles, 117_612);
    close(s.volume_mm3, 810_000.0);
    assert!(s.warnings.is_empty());
    assert_eq!(mesh.faces.len(), 6);
    close(mesh.faces[0].area_mm2, 6_750.0);
    close_vec(mesh.faces[0].center_mm, [0.0, 45.0, 37.5]);
    close_vec(mesh.faces[0].normal, [-1.0, 0.0, 0.0]);
    eprintln!(
        "million nodes, generation {built:?}, statistics {measured:?}, volume {} mm^3",
        s.volume_mm3
    );
}

#[test]
#[ignore = "one million nodes in a single row of cells"]
fn long_thin_block() {
    let mesh = block([13579.0, 0.3, 1.3], [249_999, 1, 1]);
    let stats = mesh_stats(&mesh).unwrap();
    assert_eq!(stats.nodes, MAX_NODES);
    assert_eq!(stats.triangles, 1_999_996);
    close(stats.volume_mm3, 13579.0 * 0.3 * 1.3);
    close(mesh.faces[2].area_mm2, 13579.0 * 1.3);
    close_vec(mesh.faces[2].normal, [0.0, -1.0, 0.0]);
    close_vec(mesh.faces[2].center_mm, [6789.5, 0.0, 0.65]);
}
