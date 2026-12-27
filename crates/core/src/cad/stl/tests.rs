use super::*;
use std::path::Path;

fn convert(file: File, scale: f64, output: File) -> Result<(f64, f64)> {
    super::convert(file, scale, output, false)
}

// Two bottom triangles, a four-triangle roof and four rectangular sides.
// The shell stays connected, consistently wound and watertight as the apex
// moves through the bottom. Remeshing can erase this small penetration.
fn dented_box([w, h]: [f64; 2], apex: V3) -> Vec<[V3; 3]> {
    let rim = [[0., 0., 0.], [w, 0., 0.], [w, h, 0.], [0., h, 0.]];
    let top = rim.map(|[x, y, _]| [x, y, 1.]);
    let mut triangles = vec![[rim[0], rim[2], rim[1]], [rim[0], rim[3], rim[2]]];
    for i in 0..4 {
        let j = (i + 1) % 4;
        triangles.push([top[i], top[j], apex]);
        triangles.push([rim[i], rim[j], top[j]]);
        triangles.push([rim[i], top[j], top[i]]);
    }
    triangles
}

#[test]
fn planar_cycles_require_exact_coplanarity_and_a_distinct_perimeter() {
    let cuts = |height, drop: f64| {
        let mut skin = Skin::default();
        for mut tri in dented_box([4., 4.], [2., 2., height]) {
            for [x, y, z] in &mut tri {
                // Tilt one side towards the roof, then incline the whole part.
                if *y == 0. && *z == 0. {
                    *y = -1.;
                    *z = 1. - drop;
                }
                *z += *x + *y;
            }
            skin.push(tri, 1.).unwrap();
        }
        check_shell(&skin.triangles, Some(&skin.nodes)).unwrap()
    };
    // Only the four-triangle roof has an interior vertex. The open quad
    // strips on the other faces are left to ordinary crease detection.
    assert_eq!(cuts(1., 0.125).len(), 4);
    assert!(cuts(1.00001, 0.125).is_empty());
    // An exact island on a rounded-off plane must not become a load target.
    assert!(cuts(1., 0.000001).is_empty());
}

fn encode(triangles: &[[V3; 3]], binary: bool) -> File {
    let mut file = tempfile::tempfile().unwrap();
    if binary {
        file.write_all(&[0; 80]).unwrap();
        file.write_all(&(triangles.len() as u32).to_le_bytes())
            .unwrap();
        for &tri in triangles {
            file.write_all(&[0; 12]).unwrap();
            for x in tri.into_iter().flatten() {
                file.write_all(&(x as f32).to_le_bytes()).unwrap();
            }
            file.write_all(&[0; 2]).unwrap();
        }
    } else {
        writeln!(file, "solid dent").unwrap();
        for tri in triangles {
            writeln!(file, "facet normal 0 0 0 outer loop").unwrap();
            for [x, y, z] in tri {
                writeln!(file, "vertex {x} {y} {z}").unwrap();
            }
            writeln!(file, "endloop endfacet").unwrap();
        }
        writeln!(file, "endsolid dent").unwrap();
    }
    file.rewind().unwrap();
    file
}

#[test]
fn dent_must_clear_the_bottom_before_remeshing() {
    for binary in [false, true] {
        for (size, x, y) in [([5., 5.], 2.4, 2.55), ([40., 20.], 17.1, 10.2)] {
            for z in [-0.01, 0., 0.01] {
                let input = encode(&dented_box(size, [x, y, z]), binary);
                let output = tempfile::tempfile().unwrap();
                let result = convert(input, 1., output.try_clone().unwrap());
                if z > 0. {
                    let (volume, _) = result.unwrap();
                    let expected = size[0] * size[1] * (2. + z) / 3.;
                    assert!((volume / expected - 1.).abs() < 1e-8);
                } else {
                    let error = result.unwrap_err().to_string();
                    assert!(
                        error.contains("STL self-intersection at triangles"),
                        "{error}"
                    );
                    assert_eq!(output.metadata().unwrap().len(), 0);
                }
            }
        }
    }
}

#[test]
fn check_contacts_before_and_after_unit_conversion() {
    let sloped = |apex| {
        let mut tris = dented_box([4., 4.], apex);
        for [x, y, z] in tris.iter_mut().flatten() {
            *z += *x + *y;
        }
        tris
    };
    // At scale 0.1, the apex height 3 * 0.1 rounds above the plane
    // through the scaled corners, hiding the original contact.
    let tris = sloped([1., 2., 0.]);
    for binary in [false, true] {
        let err = convert(encode(&tris, binary), 0.1, tempfile::tempfile().unwrap()).unwrap_err();
        assert!(err.to_string().contains("STL self-intersection"), "{err}");
    }
    // The converse: a one-ULP gap above the diagonal collapses in mm.
    let tris = sloped([3., 3., 6_f64.next_up() - 6.]);
    convert(encode(&tris, false), 1., tempfile::tempfile().unwrap()).unwrap();
    let err = convert(encode(&tris, false), 0.1, tempfile::tempfile().unwrap()).unwrap_err();
    assert!(err.to_string().contains("Scaling rounded"), "{err}");
}

#[test]
fn coordinate_range_is_checked_before_orientation_arithmetic() {
    for (x, scale) in [(1e-100, 1.), (1., 1e100), (1e-50, 1e-50)] {
        let tri = [[0., 0., 0.], [x, 0., 0.], [0., 1., 0.]];
        let err = Skin::default().push(tri, scale).unwrap_err();
        assert!(err.to_string().contains("out-of-range"), "{err}");
    }
}

#[test]
fn separate_rings_touching_at_one_vertex_are_not_a_manifold() {
    let apex = [1., 2., 0.];
    let mut tris = dented_box([4., 4.], apex);
    let [a, c, b] = tris[0];
    let d = tris[1][1];
    tris.splice(
        0..2,
        [[b, a, apex], [c, b, apex], [d, c, apex], [a, d, apex]],
    );
    for binary in [false, true] {
        let err = convert(encode(&tris, binary), 1., tempfile::tempfile().unwrap()).unwrap_err();
        assert!(
            err.to_string().contains("STL self-intersection at vertex"),
            "{err}"
        );
    }
}

#[test]
fn closed_example_skins_pass_without_gmsh() {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/cad");
    for name in ["bar.stl", "bar-binary.stl", "plate.stl", "sphere.stl"] {
        let input = File::open(examples.join(name)).unwrap();
        let (volume, area) = convert(input, 25.4, tempfile::tempfile().unwrap()).unwrap();
        assert!(volume > 0. && area > 0.);
    }
}

#[test]
fn curved_sphere_gets_no_extra_edges() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/cad/sphere.stl");
    let skin = |split| {
        let mut file = tempfile::tempfile().unwrap();
        super::convert(
            File::open(&path).unwrap(),
            25.4,
            file.try_clone().unwrap(),
            split,
        )
        .unwrap();
        file.rewind().unwrap();
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).unwrap();
        bytes
    };
    assert_eq!(skin(true), skin(false));
}

// Exercise the pair predicate independently of edge incidence. Changing
// vertex order must not turn a crossing into a permitted shared feature.
fn pair(a: [V3; 3], b: [V3; 3], illegal: bool) {
    let orderings = |[p, q, r]: [V3; 3]| {
        [
            [p, q, r],
            [q, r, p],
            [r, p, q],
            [p, r, q],
            [r, q, p],
            [q, p, r],
        ]
    };
    for a in orderings(a) {
        for b in orderings(b) {
            let mut skin = Skin::default();
            skin.push(a, 1.).unwrap();
            skin.push(b, 1.).unwrap();
            let result = intersections::check(&skin.nodes, &skin.triangles);
            assert_eq!(result.is_err(), illegal, "{a:?} vs {b:?}: {result:?}");
            if let Err(e) = result {
                assert!(e.to_string().contains("triangles 0 and 1"), "{e}");
            }
        }
    }
}

#[test]
fn contacts_are_allowed_only_on_shared_vertices_and_complete_edges() {
    let a = [[0., 0., 0.], [4., 0., 0.], [0., 4., 0.]];
    pair(a, [a[1], a[0], [1., -1., 0.]], false);
    pair(a, [a[1], a[0], [2., 5., 0.]], true);
    pair(a, [a[0], [-1., 0., 0.], [0., -1., 0.]], false);
    pair(a, [a[0], [1., 0., 0.], [2., -1., 0.]], true);
    pair(a, [a[0], [1., 1., 1.], [1., 1., -1.]], true);
    pair(a, [[2., 0., 0.], [2., -1., 1.], [2., 1., 1.]], true);
    pair(a, [[3., 3., 0.], [4., 2., 0.], [4., 4., 0.]], false);
    pair(a, [[1., 1., 0.], [2., 1., 0.], [1., 2., 0.]], true);
    pair(a, [[2., -1., 0.], [2., 4., 0.], [3., -1., 0.]], true);
}

#[test]
fn almost_coplanar_facets_are_distinguished_from_folded_ones() {
    // z = x + y. With the last vertex as the origin an ordinary f64
    // determinant rounds to zero even at the next representable height.
    let a = [[0., 0., 0.], [1., 0., 1.], [0., 1., 1.]];
    for z in [64_f64.next_down(), 64., 64_f64.next_up()] {
        pair(a, [a[0], a[1], [32., 32., z]], z == 64.);
    }

    // Exactly collinear, despite a nonzero rounded cross product.
    let e = f64::EPSILON;
    let points = [[e, 3. * e, 0.], [1., 3., 0.], [2., 6., 0.]];
    let err = intersections::check(&points, &[[0, 1, 2]]).unwrap_err();
    assert!(err.to_string().contains("degenerate"));
}

#[test]
#[ignore = "large generated closed skins; time the source intersection check separately"]
fn dense_subdivided_cube() {
    for n in [64, 128, 256] {
        let mut skin = Skin::default();
        for axis in 0..3 {
            for side in [0, n] {
                let point = |x, y| {
                    let mut p = [x as f64, y as f64, side as f64];
                    p.rotate_left(axis);
                    p
                };
                for x in 0..n {
                    for y in 0..n {
                        let (a, c) = (point(x, y), point(x + 1, y + 1));
                        let (mut b, mut d) = (point(x + 1, y), point(x, y + 1));
                        if side == 0 {
                            std::mem::swap(&mut b, &mut d);
                        }
                        skin.push([a, b, c], 1.).unwrap();
                        skin.push([a, c, d], 1.).unwrap();
                    }
                }
            }
        }
        drop(skin.vertices);
        check_shell(&skin.triangles, None).unwrap();
        let time_check = |nodes: &[V3]| {
            let start = std::time::Instant::now();
            intersections::check_vertex_rings(nodes, &skin.triangles).unwrap();
            intersections::check(nodes, &skin.triangles).unwrap();
            start.elapsed()
        };
        let aligned = time_check(&skin.nodes);
        // Integer rotation times nine preserves exact coplanarity without
        // any axis-aligned planes, exercising the adaptive 3D predicates.
        for p in &mut skin.nodes {
            let [x, y, z] = *p;
            *p = [
                x + 8. * y + 4. * z,
                8. * x + y - 4. * z,
                -4. * x + 4. * y - 7. * z,
            ];
        }
        let rotated = time_check(&skin.nodes);
        println!(
            "{} triangles: {aligned:?} aligned, {rotated:?} rotated",
            skin.triangles.len()
        );
    }
}
