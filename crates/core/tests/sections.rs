use anyhow::Result;
use rattle_core::{
    build_mesh, prepare,
    section::{cut, cut_solved, Axis},
    solve, Cancel, Geometry, Load, Mesh, MeshSettings, Solution, Study, V3,
};
use std::{f64::consts::PI, path::Path};

fn close(a: f64, b: f64, tol: f64) {
    assert!((a - b).abs() <= tol, "{a} vs {b} (tolerance {tol})");
}

fn close_vector(actual: V3, expected: V3, tol: f64) {
    for (a, b) in actual.into_iter().zip(expected) {
        close(a, b, tol);
    }
}

fn block(divisions: [usize; 3]) -> Mesh {
    build_mesh(
        &Geometry::Block { size_mm: [3.; 3] },
        &MeshSettings {
            divisions: Some(divisions),
            ..Default::default()
        },
    )
    .unwrap()
}

fn bar() -> Study {
    serde_json::from_str(include_str!("../../../examples/bar.json")).unwrap()
}

fn solved(study: &Study) -> Result<(Mesh, Solution, Vec<V3>)> {
    let mesh = build_mesh(&study.geometry, &study.mesh)?;
    let loads = prepare(&mesh, study)?.forces;
    let solution = solve(&mesh, study, &Cancel::new(false), &|_, _| {})?;
    Ok((mesh, solution, loads))
}

#[test]
fn solved_bar_recovers_area_and_axial_force_on_and_between_element_faces() -> Result<()> {
    let (mesh, solution, loads) = solved(&bar())?;
    for at in [0., 1.25, 50., 50.1, 100.] {
        let mut areas = Vec::new();
        let section = cut_solved(&mesh, &solution, &loads, Axis::X, at, |tri| {
            let [a, b, c] = tri.vertices_mm;
            assert!(tri.vertices_mm.iter().all(|p| p[0] == at));
            let area = ((b[1] - a[1]) * (c[2] - a[2]) - (c[1] - a[1]) * (b[2] - a[2])) / 2.;
            assert!(area > 0.);
            assert_eq!(area, tri.area_mm2);
            close(tri.von_mises_mpa.unwrap(), 10., 1e-6);
            areas.push(area);
        })?;
        close(areas.iter().sum(), 100., 1e-10);
        assert_eq!(section.triangle_count, areas.len());
        close(section.area_mm2, 100., 1e-10);
        let stress = section.stress.unwrap();
        close(stress.mean_von_mises_mpa, 10., 1e-6);
        for point in [stress.min, stress.max] {
            assert_eq!(point.xyz_mm[0], at);
            assert_eq!(
                point.von_mises_mpa,
                rattle_core::von_mises(solution.stress[point.element_id])
            );
        }
        close_vector(stress.resultant_n, [1000., 0., 0.], 1e-5);
        let comparison = section.free_body.unwrap();
        close_vector(comparison.positive_side_nodal_n, [1000., 0., 0.], 1e-10);
        close_vector(comparison.resultant_minus_nodal_n, [0.; 3], 1e-5);
    }
    // Both the loaded and supported faces straddle this plane. A zero
    // reference force is valid, including for the difference in N.
    let section = cut_solved(&mesh, &solution, &loads, Axis::Y, 5., |_| {})?;
    let comparison = section.free_body.unwrap();
    close_vector(comparison.positive_side_nodal_n, [0.; 3], 1e-5);
    close_vector(comparison.resultant_minus_nodal_n, [0.; 3], 1e-5);
    Ok(())
}

#[test]
fn positive_side_includes_reactions_and_loads_on_the_same_support() -> Result<()> {
    let mut study = bar();
    study.constraints[0].face = "x+".into();
    study.loads = vec![
        Load::Force {
            face: "x-".into(),
            total_n: [900., 0., 0.],
        },
        Load::Force {
            face: "x+".into(),
            total_n: [-100., 45., -22.],
        },
    ];
    let (mesh, solution, loads) = solved(&study)?;
    close_vector(solution.summary.reaction_n, [-800., -45., 22.], 1e-5);
    for at in [0., 50., 100.] {
        let section = cut_solved(&mesh, &solution, &loads, Axis::X, at, |_| {})?;
        // Compression is negative on the +X normal even at the upper end.
        close_vector(section.stress.unwrap().resultant_n, [-900., 0., 0.], 1e-5);
        let comparison = section.free_body.unwrap();
        close_vector(comparison.positive_side_nodal_n, [-900., 0., 0.], 1e-5);
        close_vector(comparison.resultant_minus_nodal_n, [0.; 3], 1e-5);
    }
    Ok(())
}

#[test]
fn crossing_face_loads_and_gravity_are_split_by_node_not_clipped() -> Result<()> {
    let mut study = bar();
    study.mesh.divisions = Some([2, 1, 1]);
    study.loads = vec![
        Load::Force {
            face: "z+".into(),
            total_n: [40., 0., 0.],
        },
        Load::Pressure {
            face: "y+".into(),
            mpa: 0.1,
        },
        Load::Gravity {
            acceleration_m_s2: [0., 0., -10.],
        },
    ];
    let (mesh, solution, loads) = solved(&study)?;
    // Two equal cells distribute each uniform load 1/4, 1/2, 1/4 across X.
    // The clamp at X = 0 is excluded, even when cutting right at the clamp.
    let total = [40., -100., -0.785];
    for (at, share) in [
        (0., 0.75),
        (50.0_f64.next_down(), 0.75),
        (50., 0.25),
        (75., 0.25),
        (100., 0.25),
    ] {
        let expected = total.map(|f| f * share);
        let section = cut_solved(&mesh, &solution, &loads, Axis::X, at, |_| {})?;
        let raw = cut(&mesh, Some(&solution.stress), Axis::X, at, |_| {})?;
        let integrated = raw.stress.unwrap().resultant_n;
        assert_eq!(section.stress.unwrap().resultant_n, integrated);
        let comparison = section.free_body.unwrap();
        close_vector(comparison.positive_side_nodal_n, expected, 1e-12);
        close_vector(
            comparison.resultant_minus_nodal_n,
            std::array::from_fn(|i| integrated[i] - expected[i]),
            1e-12,
        );
    }
    Ok(())
}

#[test]
fn solved_section_rejects_mismatched_and_nonfinite_nodal_fields() -> Result<()> {
    let mut study = Study::default();
    study.mesh.divisions = Some([1; 3]);
    let (mesh, mut solution, mut loads) = solved(&study)?;
    let inspect = |s: &Solution, f: &[V3]| cut_solved(&mesh, s, f, Axis::X, 60., |_| {});
    assert!(inspect(&solution, &loads[1..]).is_err());
    loads.last_mut().unwrap()[2] = f64::NAN;
    assert!(inspect(&solution, &loads).is_err());
    loads.last_mut().unwrap()[2] = 0.;
    solution.reactions.pop();
    assert!(inspect(&solution, &loads).is_err());
    Ok(())
}

#[test]
fn shared_face_uses_the_positive_side_once_and_reverses_at_the_upper_bound() -> Result<()> {
    let mesh = block([3, 1, 1]);
    let stress: Vec<_> = (0..18)
        .map(|i| [1. + (i / 6) as f64, 0., 0., 0., 0., 0.])
        .collect();
    for (x, cell) in [(0., 0), (1., 1), (2., 2), (3., 2)] {
        let s = cut(&mesh, Some(&stress), Axis::X, x, |t| {
            assert_eq!(t.element_id / 6, cell);
        })?;
        assert_eq!((s.element_count, s.triangle_count), (2, 2));
        assert_eq!(s.area_mm2, 9.);
        let data = s.stress.unwrap();
        assert_eq!(data.resultant_n, [9. * (cell + 1) as f64, 0., 0.]);
        assert_eq!(data.min.element_id, data.max.element_id);
    }
    // A real, thin slice must not get snapped across a discontinuity.
    for (x, expected) in [(1.0_f64.next_down(), 1.), (1.0_f64.next_up(), 2.)] {
        let s = cut(&mesh, Some(&stress), Axis::X, x, |_| {})?;
        close(s.area_mm2, 9., 1e-12);
        assert_eq!(s.stress.unwrap().mean_von_mises_mpa, expected);
    }
    Ok(())
}

#[test]
fn quadrilaterals_count_once_and_mean_is_weighted_by_actual_area() -> Result<()> {
    let mesh = block([1; 3]);
    // At z = 2, the two tets that start along Z each cut a triangle of area 2.
    // The remaining four cover 5 mm², including two quadrilaterals.
    let mut stress = [[1., 0., 0., 0., 0., 0.]; 6];
    stress[4][0] = 10.;
    stress[5][0] = 10.;
    let s = cut(&mesh, Some(&stress), Axis::Z, 2., |_| {})?;
    assert_eq!((s.element_count, s.triangle_count), (6, 8));
    close(s.area_mm2, 9., 1e-12);
    let data = s.stress.unwrap();
    close(data.mean_von_mises_mpa, 5., 1e-12);
    assert_eq!((data.min.element_id, data.max.element_id), (0, 4));
    assert_eq!(data.max.xyz_mm[2], 2.);
    assert!(data.max.xyz_mm[0] < data.max.xyz_mm[2] && data.max.xyz_mm[1] < data.max.xyz_mm[2]);
    Ok(())
}

#[test]
fn tensor_columns_and_hole_survive_axis_changes() -> Result<()> {
    let mut mesh = block([3; 3]);
    // Remove the column of cells along Z. Only the volume connectivity may
    // contribute to the cut, even with no surface facets or grid metadata.
    mesh.grid = None;
    mesh.facets.clear();
    mesh.faces.clear();
    mesh.tets.retain(|tet| {
        !tet.iter().all(|&id| {
            let [x, y, _] = mesh.nodes[id as usize];
            (1.0..=2.).contains(&x) && (1.0..=2.).contains(&y)
        })
    });
    let stress = vec![[1., -2., 3., -4., 5., -6.]; mesh.tets.len()];
    for (axis, area, traction) in [
        (Axis::X, 6., [1., -4., -6.]),
        (Axis::Y, 6., [-4., -2., 5.]),
        (Axis::Z, 8., [-6., 5., 3.]),
    ] {
        let s = cut(&mesh, Some(&stress), axis, 1.5, |tri| {
            let [u, v] = axis.in_plane();
            let [a, b, c] = tri.vertices_mm;
            assert!((b[u] - a[u]) * (c[v] - a[v]) > (b[v] - a[v]) * (c[u] - a[u]));
            assert!([0, 1].iter().any(|&i| {
                [a, b, c].iter().all(|p| p[i] <= 1.) || [a, b, c].iter().all(|p| p[i] >= 2.)
            }));
        })?;
        assert_eq!(s.area_mm2, area);
        assert_eq!(s.stress.unwrap().resultant_n, traction.map(|f| f * area));
    }
    Ok(())
}

#[test]
fn vertex_and_edge_contacts_do_not_create_spurious_results() -> Result<()> {
    let mesh = Mesh {
        nodes: vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
        tets: vec![[0, 1, 2, 3]],
        ..Default::default()
    };
    let cut_x = |x| cut(&mesh, None, Axis::X, x, |_| {});
    let s = cut_x(0.5)?;
    assert!(s.stress.is_none());
    assert_eq!(s.area_mm2, 0.125);
    assert!(cut_x(1.).unwrap_err().to_string().contains("no solid area"));
    assert!(cut_x(2.).unwrap_err().to_string().contains("outside"));
    assert!(cut_x(f64::NAN).is_err());
    assert!(cut(&mesh, Some(&[]), Axis::X, 0.5, |_| {}).is_err());
    assert!(cut(&mesh, Some(&[[f64::NAN; 6]]), Axis::X, 0.5, |_| {}).is_err());
    // At x=1 the quadrilateral collapses onto a triangle through vertex 1.
    // At x=2 just an edge remains. The node permutation changes the diagonal.
    for tet in [[0, 1, 2, 3], [1, 0, 3, 2], [2, 1, 3, 0]] {
        let skew = Mesh {
            nodes: vec![[0., 0., 0.], [1., 1., 0.], [2., 0., 1.], [2., 0., 0.]],
            tets: vec![tet],
            ..Default::default()
        };
        for (x, area, triangles) in [(1., 0.25, 1), (1.5, 0.3125, 2)] {
            let s = cut(&skew, None, Axis::X, x, |t| assert!(t.area_mm2 > 0.))?;
            assert_eq!(s.area_mm2, area);
            assert_eq!(s.triangle_count, triangles);
            assert_eq!(s.element_count, 1);
        }
        assert!(cut(&skew, None, Axis::X, 2., |_| panic!("edge emitted")).is_err());
    }
    Ok(())
}

#[test]
#[ignore = "requires Gmsh with OpenCASCADE and HXT"]
fn step_bore_area_and_solved_net_section_force() -> Result<()> {
    let mut study: Study = serde_json::from_str(include_str!("../../../examples/plate.json"))?;
    study.geometry = Geometry::Step {
        path: Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/cad/plate.step"),
    };
    let mesh = build_mesh(&study.geometry, &study.mesh)?;
    let solution = solve(&mesh, &study, &Cancel::new(false), &|_, _| {})?;
    let horizontal = cut(&mesh, None, Axis::Z, 3., |_| {})?;
    let net = cut(&mesh, Some(&solution.stress), Axis::X, 20., |_| {})?;
    let force = net.stress.unwrap().resultant_n;
    eprintln!(
        "bore plane area {} mm², net area {} mm², force {force:?} N",
        horizontal.area_mm2, net.area_mm2
    );
    // The circular wall is faceted, and raw Tet4 stresses need not balance
    // exactly on an arbitrary internal plane.
    close(horizontal.area_mm2, 40. * 24. - PI * 4.0_f64.powi(2), 1.5);
    close(net.area_mm2, (24. - 8.) * 6., 1.);
    close(force[0], 1000., 20.);
    close(force[1], 0., 10.);
    close(force[2], 0., 10.);
    Ok(())
}

#[test]
#[ignore = "one million nodes"]
fn million_node_section_streams_only_the_cut() -> Result<()> {
    let mesh = block([99; 3]);
    assert_eq!(mesh.nodes.len(), 1_000_000);
    for axis in [Axis::X, Axis::Y, Axis::Z] {
        let start = std::time::Instant::now();
        let mut count = 0;
        let s = cut(&mesh, None, axis, 1.5, |_| count += 1)?;
        eprintln!("{axis:?}: {count} triangles in {:?}", start.elapsed());
        assert_eq!(count, 8 * 99 * 99);
        assert_eq!(s.element_count, 6 * 99 * 99);
        close(s.area_mm2, 9., 1e-12);
    }
    Ok(())
}
