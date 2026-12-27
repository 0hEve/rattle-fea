//! Nonuniform stress benchmarks. See docs/convergence.md for runs and interpretation.
use anyhow::{Context, Result};
use rattle_core::{
    build_mesh, prepare, solve, Cancel, Constraint, Face, Geometry, Load, Material, Mesh,
    MeshSettings, Solution, Study, Tensor, V3,
};
use std::process::Command;

const DISPLACEMENT_LIMIT: f64 = 0.02;
const STRESS_LIMIT: f64 = 0.05;

fn material(young_mpa: f64, poisson: f64) -> Material {
    Material {
        name: "Analytical benchmark".into(),
        young_mpa,
        poisson,
        density_kg_m3: 1000., // Unused in both static cases.
        yield_mpa: None,
    }
}

fn unique_face(mesh: &Mesh, matches: impl Fn(&Face) -> bool) -> &Face {
    let mut faces = mesh.faces.iter().filter(|f| matches(f));
    let face = faces.next().expect("missing benchmark face");
    assert!(faces.next().is_none(), "ambiguous benchmark face");
    face
}

fn plane(mesh: &Mesh, axis: usize, at: f64) -> String {
    unique_face(mesh, |f| {
        (f.min_mm[axis] - at).abs() < 1e-8 && (f.max_mm[axis] - at).abs() < 1e-8
    })
    .id
    .clone()
}

fn sub(a: V3, b: V3) -> V3 {
    std::array::from_fn(|i| a[i] - b[i])
}

fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross([x, y, z]: V3, [u, v, w]: V3) -> V3 {
    [y * w - z * v, z * u - x * w, x * v - y * u]
}

fn norm(v: V3) -> f64 {
    dot(v, v).sqrt()
}

fn checked_solve(mesh: &Mesh, study: &Study, expected_n: V3, span_mm: f64) -> Result<Solution> {
    let result = solve(mesh, study, &Cancel::new(false), &|_, _| {})?;
    assert_eq!(result.displacement.len(), mesh.nodes.len());
    assert_eq!(result.reactions.len(), mesh.nodes.len());
    assert_eq!(result.stress.len(), mesh.tets.len());
    let summary = &result.summary;
    eprintln!(
        "{} nodes, {} tets, {} iterations, residual {:.3e}",
        mesh.nodes.len(),
        mesh.tets.len(),
        summary.iterations,
        summary.relative_residual
    );
    assert!(summary.relative_residual <= study.solver.relative_tolerance);
    assert!(
        norm(sub(summary.applied_n, expected_n)) < 1e-8 * norm(expected_n),
        "applied {:?} N, expected {expected_n:?} N",
        summary.applied_n
    );

    // Re-sum nodal loads and reactions about (0,0,0), including loaded supports.
    let mut scale = 0.;
    let mut force = [0.; 3];
    let mut moment = [0.; 3];
    let loads = prepare(mesh, study)?.forces;
    for (i, &p) in mesh.nodes.iter().enumerate() {
        scale += norm(loads[i]);
        let net = std::array::from_fn(|j| loads[i][j] + result.reactions[i][j]);
        let torque = cross(p, net);
        for j in 0..3 {
            force[j] += net[j];
            moment[j] += torque[j];
        }
    }
    assert!(norm(force) <= 1e-5 * scale, "net force {force:?} N");
    assert!(
        norm(moment) <= 1e-5 * scale * span_mm,
        "net moment {moment:?} N mm"
    );
    Ok(result)
}

fn check_convergence(name: &str, values: [f64; 3], reference: f64, limit: f64) {
    let [coarse, middle, fine] = values;
    let error = ((fine - reference) / reference).abs();
    let change = ((fine - middle) / reference).abs();
    eprintln!(
        "{name}: {values:.8?}, reference {reference:.8}, error {:.3}%, last change {:.3}%",
        error * 100.,
        change * 100.
    );
    assert!(
        coarse * reference > 0. && coarse.is_finite(),
        "{name}: {coarse}"
    );
    assert!(
        error <= limit && change <= limit,
        "{name}: {values:?} vs {reference}, error {error}, change {change}, limit {limit}"
    );
}

fn area_yz([a, b, c]: [V3; 3]) -> f64 {
    0.5 * cross(sub(b, a), sub(c, a))[0].abs()
}

fn beam_means(mesh: &Mesh, solution: &Solution, tip: &str) -> Result<[f64; 2]> {
    let tip = mesh.face_index(tip)?;
    let mut displacement = 0.;
    for f in mesh.facets.iter().filter(|f| f.face as usize == tip) {
        let area = area_yz(f.nodes.map(|n| mesh.nodes[n as usize]));
        let values = f.nodes.map(|n| solution.displacement[n as usize][1]);
        displacement += area * values.iter().sum::<f64>() / 3.;
    }
    // Both x=75 and y=2.5 are grid planes. Count both traces of the internal
    // cut, area-weighting each raw Tet4 stress without nodal smoothing.
    let mut stress = 0.;
    let mut area = 0.;
    for (tet, sigma) in mesh.tets.iter().zip(&solution.stress) {
        let mut cut = mesh
            .vertices(*tet)
            .into_iter()
            .filter(|p| (p[0] - 75.).abs() < 1e-8 && p[1] >= 2.5 - 1e-8);
        if let (Some(a), Some(b), Some(c)) = (cut.next(), cut.next(), cut.next()) {
            let weight = area_yz([a, b, c]);
            stress += weight * sigma[0];
            area += weight;
        }
    }
    assert!((area - 2. * 2.5 * 2.5).abs() < 1e-8);
    Ok([displacement / mesh.faces[tip].area_mm2, stress / area])
}

#[test]
#[ignore = "run in release mode for the 234,325-node grid"]
fn cantilever() -> Result<()> {
    let mut means = [[0.; 2]; 3];
    for (row, n) in means.iter_mut().zip([6, 12, 24]) {
        let geometry = Geometry::Block {
            size_mm: [150., 5., 2.5],
        };
        let settings = MeshSettings {
            divisions: Some([30 * n, n, n / 2]),
            ..Default::default()
        };
        let mesh = build_mesh(&geometry, &settings)?;
        assert_eq!(mesh.grid, settings.divisions);
        let tip = plane(&mesh, 0, 150.);
        let load = [0., -5., 0.];
        let study = Study {
            geometry,
            mesh: settings,
            material: material(70_000., 0.),
            constraints: vec![Constraint {
                face: plane(&mesh, 0, 0.),
                lock: [true; 3],
            }],
            loads: vec![Load::Force {
                face: tip.clone(),
                total_n: load,
            }],
            solver: Default::default(),
        };
        let solution = checked_solve(&mesh, &study, load, 150.)?;
        *row = beam_means(&mesh, &solution, &tip)?;
        eprintln!("{n} cells through depth: {row:?}");
    }
    let inertia = 2.5 * 5_f64.powi(3) / 12.;
    let tip = -5. * 150_f64.powi(3) / (3. * 70_000. * inertia);
    let upper = 5. * (150. - 75.) * 1.25 / inertia;
    check_convergence("tip uy (mm)", means.map(|m| m[0]), tip, DISPLACEMENT_LIMIT);
    check_convergence(
        "upper sigma_xx (MPa)",
        means.map(|m| m[1]),
        upper,
        STRESS_LIMIT,
    );
    Ok(())
}

// Equally spaced angular midpoints give equal arc lengths, independent of how
// Gmsh grades the mesh. Interpolate displacement only. Stress is piecewise constant.
fn arc_means(mesh: &Mesh, displacement: &[V3], stress: &[Tensor], count: usize) -> V3 {
    const R: f64 = 10.;
    const Z: f64 = 2.5;
    let mut samples: Vec<_> = (0..count)
        .map(|i| {
            let angle = std::f64::consts::FRAC_PI_2 * (i as f64 + 0.5) / count as f64;
            ([R * angle.cos(), R * angle.sin(), Z], None)
        })
        .collect();
    for (&tet, &[xx, yy, _, xy, _, _]) in mesh.tets.iter().zip(stress) {
        let p = mesh.vertices(tet);
        if p.iter().all(|v| v[2] < Z) || p.iter().all(|v| v[2] > Z) {
            continue;
        }
        // y increases along the arc. Only test points inside this tet's y range.
        let first = samples.partition_point(|(q, _)| p.iter().all(|v| v[1] > q[1]));
        let end = samples.partition_point(|(q, _)| p.iter().any(|v| v[1] >= q[1]));
        let [origin, a, b, c] = p;
        let [a, b, c] = [a, b, c].map(|v| sub(v, origin));
        let cofactors = [cross(b, c), cross(c, a), cross(a, b)];
        let det = dot(a, cofactors[0]);
        for (q, sample) in &mut samples[first..end] {
            let d = sub(*q, origin);
            let [u, v, w] = cofactors.map(|row| dot(row, d) / det);
            let weights = [1. - u - v - w, u, v, w];
            if sample.is_some() || !weights.iter().all(|&x| x >= -1e-10) {
                continue;
            }
            let (cos, sin) = (q[0] / R, q[1] / R);
            let ur = weights
                .into_iter()
                .zip(tet)
                .map(|(weight, n)| {
                    let [ux, uy, _] = displacement[n as usize];
                    weight * (ux * cos + uy * sin)
                })
                .sum::<f64>();
            let shear = 2. * xy * cos * sin;
            let radial = xx * cos * cos + yy * sin * sin + shear;
            let hoop = xx * sin * sin + yy * cos * cos - shear;
            *sample = Some([ur, radial, hoop]);
        }
    }
    let mut sum = [0.; 3];
    for (p, sample) in samples {
        let values = sample.unwrap_or_else(|| panic!("arc point {p:?} outside mesh"));
        for j in 0..3 {
            sum[j] += values[j];
        }
    }
    sum.map(|x| x / count as f64)
}

#[test]
fn arc_sampling_of_known_fields() {
    // Two tets split the arc at 45 degrees. The normal stresses jump by
    // 4 MPa there. The mean of 2 cos(theta) sin(theta) is 2/pi.
    let mesh = Mesh {
        nodes: vec![
            [0.; 3],
            [20., 0., 0.],
            [10., 10., 0.],
            [0., 20., 0.],
            [0., 0., 20.],
        ],
        tets: vec![[0, 1, 2, 4], [0, 2, 3, 4]],
        ..Default::default()
    };
    let displacement: Vec<_> = mesh
        .nodes
        .iter()
        .map(|[x, y, _]| [0.1 * x, 0.3 * y, 0.])
        .collect();
    let stress = [[6., 2., 0., 2., 0., 0.], [10., 6., 0., 2., 0., 0.]];
    let shear = 4. / std::f64::consts::PI;
    let measured = arc_means(&mesh, &displacement, &stress, 4096);
    for (value, expected) in measured.into_iter().zip([2., 6. + shear, 6. - shear]) {
        assert!((value - expected).abs() < 1e-7, "{value} vs {expected}");
    }
}

#[test]
#[ignore = "requires the Gmsh CLI for STEP creation and solid meshing"]
fn thick_cylinder() -> Result<()> {
    let dir = tempfile::tempdir()?;
    std::fs::write(
        dir.path().join("quarter-cylinder.geo"),
        include_str!("../../../examples/verification/quarter-cylinder.geo"),
    )?;
    let gmsh = std::env::var_os("RATTLE_GMSH").unwrap_or_else(|| "gmsh".into());
    let status = Command::new(gmsh)
        .current_dir(dir.path())
        .args([
            "-nopopup",
            "-nt",
            "1",
            "-v",
            "2",
            "-parse_and_exit",
            "quarter-cylinder.geo",
        ])
        .status()
        .context("set RATTLE_GMSH to the absolute path of the Gmsh CLI")?;
    assert!(status.success(), "Gmsh STEP export failed: {status}");
    let geometry = Geometry::Step {
        path: dir.path().join("quarter-cylinder.step"),
    };
    // Lamé solution with epsilon_zz = 0, evaluated at r=10 mm.
    let (young, nu) = (1000., 0.3);
    let (a, b, r) = (1. / 15., 80. / 3., 10.);
    let ur = (1. + nu) / young * ((1. - 2. * nu) * a * r + b / r);
    let fields = [
        ("arc ur (mm)", ur, DISPLACEMENT_LIMIT),
        ("arc radial (MPa)", a - b / (r * r), STRESS_LIMIT),
        ("arc hoop (MPa)", a + b / (r * r), STRESS_LIMIT),
    ];
    let mut means = [[0.; 3]; 3];
    let mut previous_edges = 0;
    for (row, factor) in means.iter_mut().zip([1, 2, 4]) {
        let settings = MeshSettings {
            size_mm: 2. / factor as f64,
            curvature_samples: 20 * factor,
            ..Default::default()
        };
        let mesh = build_mesh(&geometry, &settings)?;
        assert_eq!(mesh.faces.len(), 6);
        let bore = unique_face(&mesh, |f| {
            f.normal[0] < -0.5
                && f.normal[1] < -0.5
                && (f.max_mm[0] - 5.).abs() < 1e-8
                && (f.max_mm[1] - 5.).abs() < 1e-8
        });
        // Count edges along the circular rim at z=0. More triangles alone
        // could also come from refining just the axial direction.
        let bore_index = mesh.face_index(&bore.id)?;
        let edges = mesh
            .facets
            .iter()
            .filter(|f| f.face as usize == bore_index)
            .filter(|f| {
                f.nodes
                    .iter()
                    .filter(|&&n| mesh.nodes[n as usize][2].abs() < 1e-8)
                    .count()
                    == 2
            })
            .count();
        assert!(edges > previous_edges, "bore rim did not refine");
        previous_edges = edges;
        let constraints = [(0, 0.), (1, 0.), (2, 0.), (2, 5.)]
            .into_iter()
            .map(|(axis, at)| Constraint {
                face: plane(&mesh, axis, at),
                lock: std::array::from_fn(|j| j == axis),
            })
            .collect();
        let study = Study {
            geometry: geometry.clone(),
            mesh: settings,
            material: material(young, nu),
            constraints,
            loads: vec![Load::Pressure {
                face: bore.id.clone(),
                mpa: 1.,
            }],
            solver: Default::default(),
        };
        // Projected area of the bore in each transverse direction is 5 x 5 mm².
        let solution = checked_solve(&mesh, &study, [25., 25., 0.], 20.)?;
        let sample = |n| arc_means(&mesh, &solution.displacement, &solution.stress, n);
        let half = sample(4096);
        *row = sample(8192);
        for (i, (name, reference, limit)) in fields.iter().enumerate() {
            let change = ((row[i] - half[i]) / reference).abs();
            assert!(
                change <= limit / 10.,
                "{name} sensitive to arc sampling: {change}"
            );
        }
        eprintln!(
            "h={} mm, {edges} bore rim edges: {row:?}",
            study.mesh.size_mm
        );
    }
    for (i, (name, reference, limit)) in fields.into_iter().enumerate() {
        check_convergence(name, means.map(|m| m[i]), reference, limit);
    }
    Ok(())
}
