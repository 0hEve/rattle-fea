use rattle_core::{
    build_mesh, materials, prepare, solve, Boundary, Cancel, Constraint, Face, Facet, Geometry,
    Load, Mesh, MeshSettings, Study, V3,
};

const ALL: [bool; 3] = [true; 3];
const X: [bool; 3] = [true, false, false];
const Y: [bool; 3] = [false, true, false];
const Z: [bool; 3] = [false, false, true];

fn support(face: &str, lock: [bool; 3]) -> Constraint {
    Constraint {
        face: face.into(),
        lock,
    }
}

fn force(face: &str, total_n: V3) -> Load {
    Load::Force {
        face: face.into(),
        total_n,
    }
}

fn pressure(face: &str, mpa: f64) -> Load {
    Load::Pressure {
        face: face.into(),
        mpa,
    }
}

fn triangle(nodes: [u32; 3], face: u32, owner: u32) -> Facet {
    Facet { nodes, face, owner }
}

// The nodal loads must come from the facets, independent of display normals.
fn face(id: &str, area_mm2: f64, triangles: usize) -> Face {
    Face {
        id: id.into(),
        area_mm2,
        center_mm: [0.; 3],
        normal: [0.; 3],
        min_mm: [0.; 3],
        max_mm: [2., 3., 6.],
        triangles,
    }
}

// One right tetrahedron with volume 6 mm³. Its inclined face has outward
// area vector (9, 6, 3) mm². No dependency on the mesher or the solver.
fn tetrahedron() -> Mesh {
    Mesh {
        nodes: vec![[0.; 3], [2., 0., 0.], [0., 3., 0.], [0., 0., 6.]],
        tets: vec![[0, 1, 2, 3]],
        facets: vec![
            triangle([0, 3, 2], 0, 0),
            triangle([0, 1, 3], 1, 0),
            triangle([0, 2, 1], 2, 0),
            triangle([1, 2, 3], 3, 0),
        ],
        faces: vec![
            face("x-", 9., 1),
            face("y-", 6., 1),
            face("z-", 3., 1),
            face("x+", 126_f64.sqrt(), 1),
        ],
        ..Default::default()
    }
}

fn near(actual: V3, expected: V3) {
    for k in 0..3 {
        assert!(
            (actual[k] - expected[k]).abs() <= 1e-12 * expected[k].abs().max(1e-6),
            "got {actual:?}, expected {expected:?}"
        );
    }
}

// Independently sum nodal forces and moments about the origin.
fn totals(mesh: &Mesh, bc: &Boundary) -> (V3, V3) {
    let (mut f, mut m) = ([0.; 3], [0.; 3]);
    // Keep the small gravity terms between the much larger opposing face loads.
    let mut correction = [0.; 3];
    for (&[x, y, z], &[a, b, c]) in mesh.nodes.iter().zip(&bc.forces) {
        for (k, force) in [a, b, c].into_iter().enumerate() {
            let term = force - correction[k];
            let sum = f[k] + term;
            correction[k] = (sum - f[k]) - term;
            f[k] = sum;
        }
        m[0] += y * c - z * b;
        m[1] += z * a - x * c;
        m[2] += x * b - y * a;
    }
    (f, m)
}

fn rejects(mesh: &Mesh, study: &Study, expected: &str) {
    let message = prepare(mesh, study).unwrap_err().to_string();
    assert!(
        message.contains(expected),
        "expected {expected:?} in {message:?}"
    );
}

#[test]
fn preset_properties_and_custom_materials() {
    let mesh = tetrahedron();
    let mut study = Study::default();
    let presets = materials();
    assert_eq!(presets[0].name, "Structural steel");
    assert_eq!(presets[0].young_mpa, 200_000.);
    assert_eq!(study.material, presets[0]);
    for name in [
        "Aluminium",
        "Titanium",
        "Brass",
        "Mild steel",
        "Stainless steel",
    ] {
        assert!(presets.iter().any(|m| m.name.starts_with(name)));
    }
    for material in presets {
        assert!(material.yield_mpa.unwrap() > 0.);
        study.material = material;
        prepare(&mesh, &study).unwrap();
    }
    study.material.poisson = -0.5;
    study.material.yield_mpa = None;
    prepare(&mesh, &study).unwrap();
    study.material.poisson = 0.499;
    assert!(prepare(&mesh, &study)
        .unwrap()
        .warnings
        .iter()
        .any(|w| w.contains("incompressible")));
}

#[test]
fn unequal_triangles_preserve_force_and_moment_including_supports() {
    let mut mesh = tetrahedron();
    // Group y- and z- triangles with areas 6 and 3 mm² into one selection.
    mesh.faces[1] = face("wrapped", 9., 2);
    mesh.faces.remove(2);
    mesh.facets[2].face = 1;
    mesh.facets[3].face = 2;
    let mut study = Study {
        loads: vec![
            force("wrapped", [27., 0., 81.]),
            force("wrapped", [0., -54., 0.]),
        ],
        ..Study::default()
    };
    let bc = prepare(&mesh, &study).unwrap();
    assert_eq!(bc.fixed, [ALL, [false; 3], ALL, ALL]);
    near(bc.forces[0], [9., -18., 27.]);
    near(bc.forces[1], [9., -18., 27.]);
    near(bc.forces[2], [3., -6., 9.]);
    near(bc.forces[3], [6., -12., 18.]);
    let (f, m) = totals(&mesh, &bc);
    near(f, [27., -54., 81.]);
    // Surface centroid (2/3, 1/3, 4/3) mm crossed with total force.
    near(m, [99., -18., -45.]);
    assert!(bc.warnings.iter().any(|w| w.contains("reactions")));

    // Pressure follows each local normal across the fold in the same selection.
    study.loads = vec![pressure("wrapped", 2.)];
    let bc = prepare(&mesh, &study).unwrap();
    near(bc.forces[2], [0., 0., 2.]);
    near(bc.forces[3], [0., 4., 0.]);
    near(totals(&mesh, &bc).0, [0., 12., 6.]);
}

#[test]
fn positive_pressure_points_inward_and_negative_pressure_reverses() {
    let mesh = tetrahedron();
    for sign in [1., -1.] {
        let study = Study {
            loads: vec![pressure("x+", 2. * sign)],
            ..Study::default()
        };
        let bc = prepare(&mesh, &study).unwrap();
        near(bc.forces[0], [0.; 3]);
        for &f in &bc.forces[1..] {
            near(f, [-6. * sign, -4. * sign, -2. * sign]);
        }
        let (f, m) = totals(&mesh, &bc);
        near(f, [-18. * sign, -12. * sign, -6. * sign]);
        near(m, [18. * sign, -32. * sign, 10. * sign]);
    }
}

#[test]
fn balanced_pressure_is_a_real_load_even_with_zero_force_and_moment() {
    let mesh = tetrahedron();
    let study = Study {
        loads: mesh.faces.iter().map(|f| pressure(&f.id, 2.)).collect(),
        ..Study::default()
    };
    let bc = prepare(&mesh, &study).unwrap();
    assert_eq!(
        bc.forces,
        [[6., 4., 2.], [-6., 0., 0.], [0., -4., 0.], [0., 0., -2.]]
    );
    assert_eq!(totals(&mesh, &bc), ([0.; 3], [0.; 3]));
}

#[test]
fn gravity_integrates_unequal_volumes_at_shared_and_restrained_nodes() {
    let mut mesh = tetrahedron();
    // Add a 12 mm³ tetrahedron below the first. The z=0 triangle is internal.
    mesh.nodes.push([0., 0., -12.]);
    mesh.tets.push([0, 2, 1, 4]);
    mesh.facets[2] = triangle([0, 2, 4], 0, 1);
    mesh.facets.push(triangle([0, 4, 1], 1, 1));
    mesh.facets.push(triangle([2, 1, 4], 2, 1));
    mesh.faces[0] = face("x-", 27., 2);
    mesh.faces[1] = face("y-", 18., 2);
    mesh.faces[2] = face("lower", 477_f64.sqrt(), 1);
    let mut study = Study {
        loads: vec![
            Load::Gravity {
                acceleration_m_s2: [1., -2., 0.],
            },
            Load::Gravity {
                acceleration_m_s2: [0., 0., 3.],
            },
        ],
        ..Study::default()
    };
    study.material.density_kg_m3 = 1000.;
    let bc = prepare(&mesh, &study).unwrap();
    for (i, mass) in [4.5e-6, 4.5e-6, 4.5e-6, 1.5e-6, 3e-6]
        .into_iter()
        .enumerate()
    {
        near(bc.forces[i], [mass, -2. * mass, 3. * mass]);
    }
    let (f, m) = totals(&mesh, &bc);
    near(f, [18e-6, -36e-6, 54e-6]);
    // Mass centroid (0.5, 0.75, -1.5) mm.
    near(m, [-13.5e-6, -54e-6, -31.5e-6]);
}

#[test]
fn overlapping_partial_supports_are_unioned_by_node_and_axis() {
    let study = Study {
        constraints: vec![
            support("x-", X),
            support("y-", Y),
            support("z-", Z),
            support("x-", X),
        ],
        loads: vec![force("x+", [3., 6., 9.])],
        ..Study::default()
    };
    let bc = prepare(&tetrahedron(), &study).unwrap();
    assert_eq!(
        bc.fixed,
        [
            ALL,
            [false, true, true],
            [true, false, true],
            [true, true, false]
        ]
    );
    assert_eq!(bc.forces[1], [1., 2., 3.]);
    assert!(bc.warnings.iter().any(|w| w.contains("Partial")));
    assert!(bc.warnings.iter().any(|w| w.contains("reactions")));
}

#[test]
fn rank_detects_a_free_rotation_despite_nine_locks_on_three_axes() {
    for (scale, offset) in [(1., 0.), (1e-8, 0.), (1., 1e12), (1e8, -1e12)] {
        let mut mesh = tetrahedron();
        for p in &mut mesh.nodes {
            *p = p.map(|x| scale * x + offset);
        }
        for f in &mut mesh.faces {
            f.area_mm2 *= scale * scale;
        }
        let mut study = Study {
            // Rotation about x obeys all three supports because uy=-ωz, uz=ωy.
            constraints: vec![support("x-", X), support("z-", Y), support("y-", Z)],
            loads: vec![force("x+", [3., 0., 0.])],
            ..Study::default()
        };
        rejects(&mesh, &study, "rank 5/6");
        study.constraints.push(support("y-", Y));
        prepare(&mesh, &study).unwrap();
    }
}

#[test]
fn roller_rank_ignores_roundoff_even_when_a_short_lever_comes_first() {
    for size in [1e-12, 10., 1e8] {
        let study = Study {
            geometry: Geometry::Block { size_mm: [size; 3] },
            mesh: MeshSettings {
                divisions: Some([1; 3]),
                ..Default::default()
            },
            constraints: vec![support("z-", X), support("y-", Y), support("x-", Z)],
            loads: vec![force("y+", [0., 100., 0.])],
            ..Study::default()
        };
        for skew in [0., 1e-7] {
            let mut mesh = build_mesh(&study.geometry, &study.mesh).unwrap();
            mesh.grid = None;
            // Rotation about Y remains free. At the second node the X lock
            // sees only roundoff in Z and a zero or very short Y lever.
            for [x, y, z] in &mut mesh.nodes {
                *y += skew * *x;
                *z += f64::EPSILON * *x;
            }
            rejects(&mesh, &study, "rank 5/6");

            // A small but resolved tilt of the same plane does restrain Y rotation.
            for [x, _, z] in &mut mesh.nodes {
                *z += 1e-8 * *x;
            }
            prepare(&mesh, &study).unwrap();
        }
    }
}

#[test]
#[ignore = "requires Gmsh with OpenCASCADE and HXT in RATTLE_GMSH or on PATH"]
fn step_quarter_turn_preserves_free_roller_rotation() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    std::fs::write(
        dir.path().join("box.geo"),
        r#"SetFactory("OpenCASCADE");
Box(1)={0,0,0,10,10,10};
Save "plain.step";
Rotate {{0,1,0},{0,0,0},Pi/2} { Volume{1}; }
Save "rotated.step";
"#,
    )?;
    let gmsh = std::env::var_os("RATTLE_GMSH").unwrap_or_else(|| "gmsh".into());
    let status = std::process::Command::new(gmsh)
        .current_dir(dir.path())
        .env("GMSH_HOME", dir.path())
        .args(["-nopopup", "-parse_and_exit", "-v", "2", "box.geo"])
        .status()?;
    assert!(status.success(), "Gmsh STEP export failed with {status}");

    for name in ["plain.step", "rotated.step"] {
        let mut study = Study {
            geometry: Geometry::Step {
                path: dir.path().join(name),
            },
            ..Study::default()
        };
        study.material.young_mpa = 200_000.;
        study.material.poisson = 0.;
        let mesh = build_mesh(&study.geometry, &study.mesh)?;
        let side = |axis: usize, sign: f64| {
            let face = mesh
                .faces
                .iter()
                .find(|f| f.normal[axis] * sign > 0.99999)
                .unwrap();
            face.id.as_str()
        };
        study.constraints = vec![
            support(side(2, -1.), X),
            support(side(1, -1.), Y),
            support(side(0, -1.), Z),
        ];
        study.loads = vec![force(side(1, 1.), [0., 100., 0.])];
        rejects(&mesh, &study, "rank 5/6");

        // A second X support removes the free rotation, allowing pure Y extension.
        study.constraints.push(support(side(0, -1.), X));
        let solution = solve(&mesh, &study, &Cancel::new(false), &|_, _| {})?;
        assert!((solution.summary.max_displacement_mm - 5e-5).abs() < 1e-10);
        assert!((solution.summary.reaction_n[1] + 100.).abs() < 1e-5);
    }
    Ok(())
}

#[test]
fn each_connected_component_needs_its_own_six_independent_restraints() {
    let mut mesh = tetrahedron();
    // Neither the size nor the position of this solid should set the
    // rotational tolerance for the first one.
    let mut second = tetrahedron();
    for p in &mut second.nodes {
        *p = p.map(|x| (x + 10.) * 1e12);
    }
    for f in &mut second.faces {
        f.area_mm2 *= 1e24;
    }
    mesh.nodes.extend(second.nodes);
    mesh.tets.push([4, 5, 6, 7]);
    mesh.facets.extend(
        second
            .facets
            .iter()
            .map(|f| triangle(f.nodes.map(|n| n + 4), f.face + 4, 1)),
    );
    mesh.faces.extend(second.faces.into_iter().map(|mut f| {
        f.id = format!("other-{}", f.id);
        f
    }));
    let mut study = Study::default();
    rejects(&mesh, &study, "rank 0/6");
    study
        .constraints
        .push(support("other-x-", [true, true, false]));
    rejects(&mesh, &study, "rank 5/6");
    study.constraints.push(support("other-x-", Z));
    prepare(&mesh, &study).unwrap();
}

#[test]
fn material_and_solver_limits_are_checked_before_assembly() {
    let mesh = tetrahedron();
    for bad in [0., -1., f64::NAN, f64::NEG_INFINITY, f64::INFINITY] {
        let mut study = Study::default();
        study.material.young_mpa = bad;
        rejects(&mesh, &study, "Young");
        study = Study::default();
        study.material.density_kg_m3 = bad;
        rejects(&mesh, &study, "density");
        study = Study::default();
        study.material.yield_mpa = Some(bad);
        rejects(&mesh, &study, "yield");
    }
    for bad in [-1., 0.5, 1., f64::NAN, f64::NEG_INFINITY, f64::INFINITY] {
        let mut study = Study::default();
        study.material.poisson = bad;
        rejects(&mesh, &study, "Poisson");
    }
    let mut study = Study::default();
    for bad in [f64::NAN, f64::INFINITY, 0., -1., 1e-15, 0.01001] {
        study.solver.relative_tolerance = bad;
        rejects(&mesh, &study, "relative_tolerance");
    }
    study.solver.max_iterations = 1;
    for valid in [1e-14, 1e-2] {
        study.solver.relative_tolerance = valid;
        prepare(&mesh, &study).unwrap();
    }
    study.solver.max_iterations = 0;
    rejects(&mesh, &study, "max_iterations");
}

#[test]
fn invalid_or_ineffective_loads_do_not_produce_a_phantom_solve() {
    let mesh = tetrahedron();
    for (loads, message) in [
        (vec![], "at least one load"),
        (vec![force("x+", [0.; 3])], "zero or cancel"),
        (
            vec![pressure("x+", 2.), pressure("x+", -2.)],
            "zero or cancel",
        ),
        (
            vec![pressure("x+", 2.), force("x+", [18., 12., 6.])],
            "zero or cancel",
        ),
        (vec![force("x-", [3., 0., 0.])], "restrained directions"),
        (vec![force("x+", [1e-200, 0., 0.])], "squared norm"),
        (vec![force("x+", [1e200, 0., 0.])], "squared norm"),
        (vec![force("x+", [f64::NAN; 3])], "finite in N"),
        (vec![pressure("x+", f64::INFINITY)], "finite in MPa"),
        (vec![pressure("x+", f64::MAX)], "non-finite nodal force"),
        (
            vec![Load::Gravity {
                acceleration_m_s2: [0., f64::NEG_INFINITY, 0.],
            }],
            "finite in m/s²",
        ),
    ] {
        rejects(
            &mesh,
            &Study {
                loads,
                ..Study::default()
            },
            message,
        );
    }
    // A very large reaction-only component must not pollute the free norm.
    let study = Study {
        loads: vec![force("x-", [1e200, 0., 0.]), force("x+", [3., 0., 0.])],
        ..Study::default()
    };
    prepare(&mesh, &study).unwrap();
}

#[test]
fn selections_must_be_unambiguous_present_and_effective() {
    let mesh = tetrahedron();
    for (constraints, message) in [
        (vec![], "underconstrained"),
        (vec![support("missing", ALL)], "unknown face"),
        (vec![support("x-", [false; 3])], "lock at least one"),
        (
            vec![support("x-", ALL), support("x+", ALL)],
            "all displacement",
        ),
    ] {
        rejects(
            &mesh,
            &Study {
                constraints,
                ..Study::default()
            },
            message,
        );
    }
    for load in [force("unknown", [1.; 3]), pressure("stale", 5.)] {
        rejects(
            &mesh,
            &Study {
                loads: vec![load],
                ..Study::default()
            },
            "unknown face",
        );
    }
    let mut mesh = tetrahedron();
    mesh.faces[1].id = "x-".into();
    rejects(&mesh, &Study::default(), "duplicate face");
    let mut mesh = tetrahedron();
    mesh.facets.pop();
    rejects(&mesh, &Study::default(), "no boundary triangles");
    let mut mesh = tetrahedron();
    mesh.faces[3].area_mm2 *= 2.;
    rejects(&mesh, &Study::default(), "does not match");
}

#[test]
fn malformed_meshes_return_errors_instead_of_indexing_invalid_nodes() {
    let study = Study::default();
    rejects(&Mesh::default(), &study, "nonempty");
    let mut mesh = tetrahedron();
    mesh.tets[0][3] = 100;
    rejects(&mesh, &study, "invalid node index");
    for z in [0., -6., 1e-17, f64::INFINITY, f64::NAN] {
        let mut mesh = tetrahedron();
        mesh.nodes[3][2] = z;
        rejects(&mesh, &study, "tetrahedron 0");
    }
    let mut mesh = tetrahedron();
    mesh.nodes.push([0., 0., 3.]);
    rejects(&mesh, &study, "belongs to no tetrahedron");
    let mut mesh = tetrahedron();
    mesh.facets.push(mesh.facets[0]);
    rejects(&mesh, &study, "duplicate boundary triangle");
    let mut mesh = tetrahedron();
    mesh.nodes.push([0., 0., -3.]);
    mesh.tets.push([0, 2, 1, 4]);
    // The original z- facet has become an internal interface.
    rejects(&mesh, &study, "multiple tetrahedra");
    for (facet, message) in [
        (triangle([0, 3, 2], 7, 0), "invalid face index"),
        (triangle([0, 3, 2], 0, 77), "invalid owner"),
        (triangle([0, 3, 55], 0, 0), "does not belong"),
        (triangle([0, 2, 2], 0, 0), "degenerate triangle"),
        (triangle([0, 2, 3], 0, 0), "outward winding"),
    ] {
        let mut mesh = tetrahedron();
        mesh.facets[0] = facet;
        rejects(&mesh, &study, message);
    }
}

#[test]
fn matching_pressure_and_outward_traction_cancel_on_a_refined_block() {
    let mut study = Study {
        geometry: rattle_core::Geometry::Block {
            size_mm: [2., 1.1, 1.3],
        },
        ..Study::default()
    };
    study.mesh.divisions = Some([2, 7, 11]);
    let mesh = rattle_core::build_mesh(&study.geometry, &study.mesh).unwrap();
    let area = mesh.faces[mesh.face_index("x+").unwrap()].area_mm2;
    study.loads = vec![force("x+", [2. * area, 0., 0.]), pressure("x+", 2.)];
    rejects(&mesh, &study, "zero or cancel");
    // A small physical component on another axis must survive that cancellation.
    study.loads.push(force("x+", [0., 1e-20, 0.]));
    let bc = prepare(&mesh, &study).unwrap();
    let (resultant, _) = totals(&mesh, &bc);
    assert_eq!(resultant[0], 0.);
    assert!((resultant[1] - 1e-20).abs() < 1e-32);
}

#[test]
#[ignore = "allocates a million-node block. Run in release mode with --ignored --nocapture"]
fn million_node_loading() {
    let mut study = Study {
        geometry: rattle_core::Geometry::Block { size_mm: [99.; 3] },
        ..Study::default()
    };
    study.mesh.divisions = Some([99; 3]);
    let mesh = rattle_core::build_mesh(&study.geometry, &study.mesh).unwrap();
    study
        .loads
        .extend(mesh.faces.iter().map(|f| pressure(&f.id, 2.)));
    study.loads.push(Load::Gravity {
        acceleration_m_s2: [0., 0., -9.81],
    });

    let start = std::time::Instant::now();
    let bc = prepare(&mesh, &study).unwrap();
    let elapsed = start.elapsed();
    assert_eq!(bc.forces.len(), 1_000_000);
    assert_eq!(bc.fixed.iter().filter(|&&m| m == ALL).count(), 10_000);
    let (resultant, _) = totals(&mesh, &bc);
    let mass = 99_f64.powi(3) * 1e-9 * 7850.;
    let expected = [0., 0., -500. - 9.81 * mass];
    for k in 0..3 {
        assert!((resultant[k] - expected[k]).abs() < 1e-9, "{resultant:?}");
    }
    eprintln!("million-node preparation {elapsed:?}, resultant {resultant:?} N");
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
#[ignore = "uses the optional Rattle MPE toolchain on Apple Silicon"]
fn rattle_load_integration() {
    let dir = tempfile::tempdir().unwrap();
    let main = dir.path().join("main.rt");
    std::fs::write(
        dir.path().join("integration.rt"),
        include_str!("../src/boundary/integration.rt"),
    )
    .unwrap();
    std::fs::write(
        &main,
        r#"
mod integration;
fn main() -> u8 {
    let a = [0.0, 0.0, 0.0];
    let b = [2.0, 0.0, 0.0];
    let c = [0.0, 3.0, 0.0];
    let d = [0.0, 0.0, 4.0];
    let v = integration::volume_mm3([a, b, c, d]);
    let area = integration::area_vector([a, c, b]);
    let f = integration::surface_force(area, 0.25, [12.0, -24.0, 0.0], 5.0);
    let g = integration::body_force(v, 1000.0, [0.0, 0.0, -9.81]);
    if v != 4.0 || area[2] != -3.0 || f[0] != 1.0 || f[1] != -2.0 || f[2] != 5.0 {
        return 1;
    }
    if (g[2] + 9.81e-6).abs() > 1.0e-18 || integration::volume_mm3([a, c, b, d]) != 0.0 {
        return 2;
    }
    0
}
"#,
    )
    .unwrap();
    let status = std::process::Command::new("../../tools/rattle/rattle-mac")
        .arg(main)
        .status()
        .unwrap();
    assert!(status.success(), "Rattle load check failed with {status}");
}
