//! End-to-end axial check using the native Rattle solver and actual CAD faces.
use rattle_core::{build_mesh, prepare, Constraint, Geometry, Load, Study};
use std::io::{Seek, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

#[test]
#[ignore = "requires native Gmsh and the Rattle toolchain on Apple Silicon"]
fn imported_bar_in_native_rattle() -> anyhow::Result<()> {
    let core = Path::new(env!("CARGO_MANIFEST_DIR"));
    let wrapper = std::env::var_os("RATTLE_MAC")
        .map(PathBuf::from)
        .unwrap_or_else(|| core.join("../../tools/rattle/rattle-mac"));
    let work = tempfile::tempdir()?;
    let solver = work.path().join("serial");
    let status = Command::new(wrapper)
        .arg(core.join("src/main.rt"))
        .arg("-o")
        .arg(&solver)
        .status()?;
    assert!(status.success());

    for name in ["bar.step", "bar.stl", "bar-binary.stl"] {
        let path = core.join("../../examples/cad").join(name);
        let geometry = if name.ends_with(".stl") {
            Geometry::Stl {
                path,
                scale_to_mm: 1.,
            }
        } else {
            Geometry::Step { path }
        };
        let mut study = Study {
            geometry,
            ..Default::default()
        };
        study.material.young_mpa = 200_000.;
        study.material.poisson = 0.;
        let mesh = build_mesh(&study.geometry, &study.mesh)?;
        let end = |sign: f64| {
            let ends: Vec<_> = mesh
                .faces
                .iter()
                .filter(|f| f.normal[0] * sign > 0.99999)
                .collect();
            assert_eq!(ends.len(), 1);
            ends[0].id.clone()
        };
        study.constraints = vec![Constraint {
            face: end(-1.),
            lock: [true; 3],
        }];
        study.loads = vec![Load::Force {
            face: end(1.),
            total_n: [1000., 0., 0.],
        }];
        let boundary = prepare(&mesh, &study)?;
        let mut input = tempfile::tempfile()?;
        writeln!(
            input,
            "{} {} {} {} 1e-10 5000",
            mesh.nodes.len(),
            mesh.tets.len(),
            study.material.young_mpa,
            study.material.poisson
        )?;
        for ((p, f), r) in mesh.nodes.iter().zip(boundary.fixed).zip(boundary.forces) {
            let [x, y, z] = *p;
            let [i, j, k] = f.map(u32::from);
            let [fx, fy, fz] = r;
            writeln!(input, "{x} {y} {z} {i} {j} {k} {fx} {fy} {fz}")?;
        }
        for [a, b, c, d] in &mesh.tets {
            writeln!(input, "{a} {b} {c} {d}")?;
        }
        input.rewind()?;
        let output = Command::new(&solver).arg("--stdin").stdin(input).output()?;
        assert!(
            output.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let result = String::from_utf8(output.stdout)?;
        let mut lines = result.lines();
        let summary = lines.next().unwrap();
        assert!(summary.starts_with("solution "));
        assert!(summary.split_whitespace().nth(2).unwrap().parse::<f64>()? <= 1e-10);
        let mut row = |kind: &str, index: usize| {
            let mut fields = lines.next().unwrap().split_whitespace();
            assert_eq!(fields.next(), Some(kind));
            assert_eq!(fields.next().unwrap().parse::<usize>().unwrap(), index);
            fields
                .map(|v| v.parse::<f64>().unwrap())
                .collect::<Vec<_>>()
        };
        let mut reaction = [0.; 3];
        for (i, p) in mesh.nodes.iter().enumerate() {
            let values = row("node", i);
            assert_eq!(values.len(), 6);
            let expected = [0.005 * p[0] / 100., 0., 0.];
            for k in 0..3 {
                assert!((values[k] - expected[k]).abs() < 5e-9);
                reaction[k] += values[k + 3];
            }
        }
        assert!((reaction[0] + 1000.).abs() < 1e-3);
        assert!(reaction[1].hypot(reaction[2]) < 1e-3);
        for i in 0..mesh.tets.len() {
            let values = row("tet", i);
            assert_eq!(values.len(), 7);
            for (s, expected) in values.iter().zip([10., 0., 0., 0., 0., 0., 10.]) {
                assert!((s - expected).abs() < 1e-5);
            }
        }
        assert!(lines.next().is_none());
        println!("{name} {summary} reaction {reaction:?} N");
    }
    Ok(())
}
