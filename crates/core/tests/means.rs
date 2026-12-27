use rattle_core::{field_means, mesh::describe_faces, Facet, Mesh};

fn close(actual: f64, expected: f64) {
    assert!((actual - expected).abs() < 1e-13, "{actual} vs {expected}");
}

#[test]
fn unequal_triangles_and_tets_integrate_signed_linear_motion_and_raw_von_mises() {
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
    let stress = [[-2., 0., 0., 0., 0., 0.], [10., 0., 0., 0., 0., 0.]];

    // An affine field averages to its value at the geometric centroid.
    // The patch centroid is (6/7, 8/21, -5/21), the solid's is (1.5, 0.5, -0.5).
    let face = field_means(&mesh, &u, &stress, Some(0)).unwrap();
    close(face.measure, 7.);
    close(face.mean_von_mises_mpa, (4. * 2. + 3. * 10.) / 7.);
    for (actual, expected) in
        face.mean_displacement_mm
            .into_iter()
            .zip([-1. / 7., 1. / 7., -10. / 21.])
    {
        close(actual, expected);
    }
    let solid = field_means(&mesh, &u, &stress, None).unwrap();
    close(solid.measure, 8.);
    close(solid.mean_von_mises_mpa, (2. * 2. + 6. * 10.) / 8.);
    for (actual, expected) in solid.mean_displacement_mm.into_iter().zip([0.5, 0., -1.]) {
        close(actual, expected);
    }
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
