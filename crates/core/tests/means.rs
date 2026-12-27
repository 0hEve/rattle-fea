use rattle_core::{
    build_mesh, field_means, mesh::describe_faces, Facet, Geometry, Mesh, MeshSettings,
};

fn close(actual: f64, expected: f64) {
    assert!((actual - expected).abs() < 1e-13, "{actual} vs {expected}");
}

#[test]
fn unequal_triangles_and_tets_integrate_signed_fields_and_raw_von_mises() {
    // Two pyramids on opposite sides of a common triangular base of area 6.
    // Their heights are 1 and 3. Group three exterior triangles on two planes.
    let facet = |nodes, owner, face| Facet { nodes, owner, face };
    let mut mesh = Mesh {
        nodes: vec![
            [0., 0., 0.],
            [6., 0., 0.],
            [0., 2., 0.],
            [0., 0., 1.],
            [0., 0., -3.],
        ],
        tets: vec![[0, 1, 2, 3], [0, 2, 1, 4]],
        facets: vec![
            facet([0, 2, 3], 0, 0), // area 1
            facet([0, 1, 3], 0, 0), // area 3, same owner
            facet([0, 2, 4], 1, 0), // area 3
            facet([1, 2, 3], 0, 1),
            facet([1, 2, 4], 1, 1),
            facet([0, 1, 4], 1, 1),
        ],
        ..Mesh::default()
    };
    describe_faces(&mut mesh, &["patch".into(), "rest".into()]).unwrap();
    let u: Vec<_> = mesh
        .nodes
        .iter()
        .map(|&[x, y, z]| [x - 1., y + z, 2. * z])
        .collect();
    // Raw equivalents are 4 and 9 MPa. The mean yz shear changes sign
    // between area weights (4:3) and volume weights (2:6).
    let stress = [[-2., 0., 0., 0., -2., 0.], [0., 6., 3., 1., 1., -4.]];

    // An affine field averages to its value at the geometric centroid.
    // The patch centroid is (6/7, 8/21, -5/21), the solid's is (1.5, 0.5, -0.5).
    let face = field_means(&mesh, &u, &stress, Some(0)).unwrap();
    close(face.measure, 7.);
    close(face.mean_von_mises_mpa, (4. * 4. + 3. * 9.) / 7.);
    for (actual, integral) in face
        .mean_stress_mpa
        .into_iter()
        .zip([-8., 18., 9., 3., -5., -12.])
    {
        close(actual, integral / 7.);
    }
    for (actual, expected) in
        face.mean_displacement_mm
            .into_iter()
            .zip([-1. / 7., 1. / 7., -10. / 21.])
    {
        close(actual, expected);
    }
    let solid = field_means(&mesh, &u, &stress, None).unwrap();
    close(solid.measure, 8.);
    close(solid.mean_von_mises_mpa, (2. * 4. + 6. * 9.) / 8.);
    for (actual, integral) in solid
        .mean_stress_mpa
        .into_iter()
        .zip([-4., 36., 18., 6., 2., -24.])
    {
        close(actual, integral / 8.);
    }
    for (actual, expected) in solid.mean_displacement_mm.into_iter().zip([0.5, 0., -1.]) {
        close(actual, expected);
    }
}

#[test]
fn small_signed_contributions_survive_cancellation() {
    // Six unit-volume tets. Uncompensated addition loses all four unit terms.
    let mesh = build_mesh(
        &Geometry::Block {
            size_mm: [1., 2., 3.],
        },
        &MeshSettings {
            divisions: Some([1; 3]),
            ..MeshSettings::default()
        },
    )
    .unwrap();
    let mut stress = [[1.; 6]; 6];
    stress[0] = [1e16; 6];
    stress[5] = [-1e16; 6];
    let means = field_means(&mesh, &[[0.; 3]; 8], &stress, None).unwrap();
    assert_eq!(means.mean_stress_mpa, [4. / 6.; 6]);
}

#[test]
fn rejects_mismatched_nonfinite_and_empty_inputs() {
    let mut mesh = Mesh::default();
    assert!(field_means(&mesh, &[], &[], None).is_err());
    mesh.nodes = vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
    mesh.tets.push([0, 1, 2, 3]);
    let u = [[0.; 3]; 4];
    let stress = [[0.; 6]];
    assert!(field_means(&mesh, &u, &stress, Some(0)).is_err());
    assert!(field_means(&mesh, &u[..3], &stress, None).is_err());
    assert!(field_means(&mesh, &u, &[], None).is_err());
    assert!(field_means(&mesh, &[[f64::NAN; 3]; 4], &stress, None).is_err());
    assert!(field_means(&mesh, &u, &[[f64::INFINITY; 6]], None).is_err());
    // Hydrostatic stress has zero von Mises even when its integral overflows.
    mesh.nodes[1][0] = 12.;
    let hydrostatic = [[f64::MAX, f64::MAX, f64::MAX, 0., 0., 0.]];
    assert!(field_means(&mesh, &u, &hydrostatic, None).is_err());
    mesh.facets.push(Facet {
        nodes: [0, 1, 2],
        face: 0,
        owner: 0,
    });
    describe_faces(&mut mesh, &["bottom".into()]).unwrap();
    mesh.facets[0].owner = 1;
    assert!(field_means(&mesh, &u, &stress, Some(0)).is_err());
    mesh.tets[0][3] = 4;
    assert!(field_means(&mesh, &u, &stress, None).is_err());
}
