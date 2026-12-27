//! Reproduce the face selections and mesh study in examples/bracket.
use anyhow::Result;
use rattle_core::{
    build_mesh, kernel, mesh_stats, solve, von_mises, Cancel, Geometry, Load, Study, V3,
};
use std::f64::consts::PI;
use std::path::Path;

fn close(actual: V3, expected: V3, tolerance: f64) {
    for (a, b) in actual.into_iter().zip(expected) {
        assert!((a - b).abs() < tolerance, "{actual:?} vs {expected:?}");
    }
}

fn measure(study: &Study) -> Result<[f64; 2]> {
    let mesh = build_mesh(&study.geometry, &study.mesh)?;
    let stats = mesh_stats(&mesh)?;
    assert_eq!(mesh.faces.len(), 38);
    assert!((stats.volume_mm3 / 122_463.09 - 1.).abs() < 0.002);

    // Verify the IDs against the machined rings and the curved bore wall.
    let check_face = |id: &str, center: V3, normal: V3, area: f64| -> Result<()> {
        let face = &mesh.faces[mesh.face_index(id)?];
        close(face.center_mm, center, 0.01);
        close(face.normal, normal, 1e-8);
        assert!((face.area_mm2 / area - 1.).abs() < 0.02, "{face:?}");
        Ok(())
    };
    assert_eq!(study.constraints.len(), 2);
    for (support, x) in study.constraints.iter().zip([-46., 46.]) {
        assert_eq!(support.lock, [true; 3]);
        check_face(
            &support.face,
            [x, 0., 10.],
            [0., 0., 1.],
            PI * (11. * 11. - 5.5 * 5.5),
        )?;
    }
    let [Load::Force { face, total_n }] = study.loads.as_slice() else {
        panic!("expected a single thrust load");
    };
    assert_eq!(*total_n, [0., 1000., 0.]);
    check_face(
        face,
        [0., -15., 74.],
        [0., -1., 0.],
        PI * (21. * 21. - 13. * 13.),
    )?;
    check_face("step:38", [0., 0., 74.], [0.; 3], 2. * PI * 13. * 30.)?;

    let solution = solve(&mesh, study, &Cancel::new(false), &|_, _| {})?;
    let summary = &solution.summary;
    assert!(summary.relative_residual <= study.solver.relative_tolerance);
    close(summary.applied_n, *total_n, 1e-8);
    close(summary.reaction_n, [0., -1000., 0.], 0.01);
    let mut moment = [0.; 3];
    for (&[x, y, z], &[fx, fy, fz]) in mesh.nodes.iter().zip(&solution.reactions) {
        moment[0] += y * fz - z * fy;
        moment[1] += z * fx - x * fz;
        moment[2] += x * fy - y * fx;
    }
    close(moment, [74_000., 0., 0.], 1.);

    // Uniform thrust is the only load, so 2U = F times area-mean displacement.
    let uy = 2. * summary.strain_energy_n_mm / total_n[1];
    let mut volume = 0.;
    let mut integral = 0.;
    for (&tet, &stress) in mesh.tets.iter().zip(&solution.stress) {
        let p = mesh.vertices(tet);
        let z = p.iter().map(|point| point[2]).sum::<f64>() / 4.;
        if (26.0..=38.0).contains(&z) {
            let dv = kernel::gradients(p).0;
            volume += dv;
            integral += dv * von_mises(stress);
        }
    }
    let vm = integral / volume;
    eprintln!(
        "h={} mm, {} nodes, {} tets, max |u|={:.6} mm, ring uy={uy:.6} mm, web mean={vm:.4} MPa",
        study.mesh.size_mm, stats.nodes, stats.elements, summary.max_displacement_mm
    );
    assert!((0.23..0.28).contains(&uy));
    assert!((34.0..40.0).contains(&vm));
    Ok([uy, vm])
}

#[test]
#[ignore = "requires Gmsh with OpenCASCADE and HXT, run in release mode"]
fn thrust_bracket() -> Result<()> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/bracket");
    let mut study: Study = serde_json::from_slice(&std::fs::read(dir.join("bracket.json"))?)?;
    let Geometry::Step { path } = &mut study.geometry else {
        panic!("expected a STEP study");
    };
    assert_eq!(path, Path::new("bracket.step"));
    *path = dir.join(&*path);
    let demo = measure(&study)?;
    let mut refine = |size, samples| {
        study.mesh.size_mm = size;
        study.mesh.min_size_mm = Some(size / 2.);
        study.mesh.curvature_samples = samples;
        measure(&study)
    };
    let middle = refine(1.5, 48)?;
    let fine = refine(1.2, 60)?;
    for i in 0..2 {
        let change = (fine[i] - middle[i]).abs();
        assert!(
            change < (middle[i] - demo[i]).abs() && change / fine[i] < 0.02,
            "expected smaller changes under 2%: {demo:?}, {middle:?}, {fine:?}"
        );
    }
    Ok(())
}
