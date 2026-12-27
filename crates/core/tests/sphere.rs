//! Pressurized hollow sphere, A. F. Bower, Applied Mechanics of Solids §4.1.4.
//! https://solidmechanics.org/Text/Chapter4_1/Chapter4_1.php
use anyhow::Result;
use rattle_core::{
    build_mesh, export::element_centroid_mm, kernel, solve, von_mises, Cancel, Geometry, Load,
    Mesh, Solution, Study, V3,
};
use std::{f64::consts::PI, path::Path};

const INNER: f64 = 10.;
const OUTER: f64 = 20.;
const PRESSURE: f64 = 1.;

fn norm([x, y, z]: V3) -> f64 {
    (x * x + y * y + z * z).sqrt()
}

fn check_faces(mesh: &Mesh, study: &Study) -> Result<()> {
    assert_eq!(mesh.faces.len(), 5);
    assert_eq!(study.constraints.len(), 3);
    for axis in 0..3 {
        let lock = std::array::from_fn(|i| i == axis);
        let support = study
            .constraints
            .iter()
            .find(|c| c.lock == lock)
            .expect("missing symmetry plane");
        let f = &mesh.faces[mesh.face_index(&support.face)?];
        assert!(
            f.min_mm[axis].abs() < 1e-8 && f.max_mm[axis].abs() < 1e-8,
            "{f:?}"
        );
        assert!((f.normal[axis] + 1.).abs() < 1e-8, "{f:?}");
        let area = PI * (OUTER.powi(2) - INNER.powi(2)) / 4.;
        assert!((f.area_mm2 / area - 1.).abs() < 0.02, "{f:?}");
    }
    let [Load::Pressure { face, mpa }] = study.loads.as_slice() else {
        panic!("expected only internal pressure");
    };
    assert_eq!(*mpa, PRESSURE);
    let bore = &mesh.faces[mesh.face_index(face)?];
    let outer = mesh
        .faces
        .iter()
        .find(|f| !study.assigned_face_ids().any(|id| id == f.id))
        .expect("missing free outer wall");
    // Each octant projects to half its curved area along each axis.
    for (f, radius, normal) in [(bore, INNER, -0.5), (outer, OUTER, 0.5)] {
        let area = PI * radius.powi(2) / 2.;
        assert!((f.area_mm2 / area - 1.).abs() < 0.02, "{f:?}");
        for i in 0..3 {
            assert!((f.max_mm[i] - radius).abs() < 1e-6, "{f:?}");
            assert!((f.normal[i] - normal).abs() < 0.01, "{f:?}");
        }
    }
    Ok(())
}

#[derive(Default)]
struct RelativeRms {
    error_squared: f64,
    reference_squared: f64,
}

impl RelativeRms {
    fn add(&mut self, actual: f64, exact: f64, weight: f64) {
        self.error_squared += weight * (actual - exact).powi(2);
        self.reference_squared += weight * exact.powi(2);
    }

    fn value(self) -> f64 {
        (self.error_squared / self.reference_squared).sqrt()
    }
}

fn errors(mesh: &Mesh, solution: &Solution, study: &Study) -> Result<[f64; 3]> {
    let (young, nu) = (study.material.young_mpa, study.material.poisson);
    let a = PRESSURE * INNER.powi(3) / (OUTER.powi(3) - INNER.powi(3));
    let b = a * OUTER.powi(3);
    let mut displacement = RelativeRms::default();
    assert_eq!(mesh.nodes.len(), solution.displacement.len());
    for (&p, &u) in mesh.nodes.iter().zip(&solution.displacement) {
        let scale = ((1. - 2. * nu) * a + (1. + nu) * b / (2. * norm(p).powi(3))) / young;
        for i in 0..3 {
            displacement.add(u[i], scale * p[i], 1.);
        }
    }

    let mut tensor = RelativeRms::default();
    let mut mises = RelativeRms::default();
    assert_eq!(mesh.tets.len(), solution.stress.len());
    for (id, &stress) in solution.stress.iter().enumerate() {
        let volume = kernel::gradients(mesh.vertices(mesh.tets[id])).0;
        let p = element_centroid_mm(mesh, id)?;
        let r = norm(p);
        let n = p.map(|x| x / r);
        let hoop = a + 0.5 * b / r.powi(3);
        let radial = a - b / r.powi(3);
        mises.add(von_mises(stress), hoop - radial, volume);
        // σ = hoop I + (radial − hoop) n ⊗ n. Count both copies of each physical shear.
        let [xx, yy, zz, xy, yz, zx] = stress;
        let sigma = [[xx, xy, zx], [xy, yy, yz], [zx, yz, zz]];
        for i in 0..3 {
            for j in 0..3 {
                let diagonal = if i == j { hoop } else { 0. };
                tensor.add(
                    sigma[i][j],
                    diagonal + (radial - hoop) * n[i] * n[j],
                    volume,
                );
            }
        }
    }
    Ok([displacement.value(), tensor.value(), mises.value()])
}

#[test]
#[ignore = "requires Gmsh with OpenCASCADE and HXT, run in release mode"]
fn pressurized_sphere() -> Result<()> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/sphere");
    let mut study: Study = serde_json::from_slice(&std::fs::read(dir.join("sphere.json"))?)?;
    let Geometry::Step { path } = &mut study.geometry else {
        panic!("expected a STEP study");
    };
    assert_eq!(path, Path::new("octant.step"));
    *path = dir.join(&*path);
    assert_eq!(
        (study.material.young_mpa, study.material.poisson),
        (200_000., 0.3)
    );
    let mut previous = [f64::INFINITY; 3];
    let mut nodes = 0;
    for _ in 0..4 {
        let mesh = build_mesh(&study.geometry, &study.mesh)?;
        check_faces(&mesh, &study)?;
        assert!(mesh.nodes.len() > nodes, "mesh did not refine");
        nodes = mesh.nodes.len();
        let solution = solve(&mesh, &study, &Cancel::new(false), &|_, _| {})?;
        let summary = &solution.summary;
        let imbalance = norm(summary.imbalance_n);
        let residual = summary.relative_residual;
        let current = errors(&mesh, &solution, &study)?;
        let [u, stress, vm] = current.map(|x| 100. * x);
        eprintln!(
            "h={} mm, {nodes} nodes, {} tets, residual {residual:.3e}, imbalance {imbalance:.3e} N, \
             relative RMS: displacement {u:.4}%, tensor {stress:.4}%, von Mises {vm:.4}%",
            study.mesh.size_mm, mesh.tets.len()
        );
        // The faceted bore projects to approximately a quarter disk on each coordinate plane.
        let force = PRESSURE * PI * INNER.powi(2) / 4.;
        for f in summary.applied_n {
            assert!((f / force - 1.).abs() < 0.02, "applied {f} N vs {force} N");
        }
        assert!(imbalance <= 1e-5 * force);
        assert!(norm(summary.imbalance_moment_n_mm) <= 1e-5 * force * OUTER);
        assert!(residual <= study.solver.relative_tolerance);
        assert!(
            current.iter().zip(previous).all(|(&x, y)| x < y),
            "errors {current:?} vs {previous:?}"
        );
        previous = current;
        study.mesh.size_mm *= 0.5;
        study.mesh.min_size_mm = Some(study.mesh.size_mm / 2.);
        study.mesh.curvature_samples *= 2;
    }
    let [u, stress, vm] = previous;
    assert!(
        u < 0.002 && stress < 0.05 && vm < 0.02,
        "fine errors {previous:?}"
    );
    Ok(())
}
