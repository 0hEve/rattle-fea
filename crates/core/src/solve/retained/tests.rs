use super::*;
use crate::{build_mesh, prepare, solve, Constraint, Geometry, Load, Mesh, Study};
use std::{path::Path, sync::atomic::Ordering};

type Last = (Arc<PreparedBoundary>, PreparedOperator);

fn sparse_mesh(study: &Study) -> Arc<Mesh> {
    let mut mesh = build_mesh(&study.geometry, &study.mesh).unwrap();
    mesh.grid = None; // exercise sparse assembly without an external mesher
    Arc::new(mesh)
}

fn check(mesh: &Arc<Mesh>, study: &Study, last: Option<Last>, hit: bool) -> Last {
    let (old, operator) = last.unzip();
    let input = Arc::new(
        PreparedBoundary::new(mesh.clone(), Arc::new(study.clone()), old.as_deref()).unwrap(),
    );
    let reference = prepare(mesh, study).unwrap();
    assert_eq!(input.fixed, reference.fixed);
    assert_eq!(input.forces, reference.forces);
    assert_eq!(input.warnings, reference.warnings);

    // Keep only a weak observer. A miss must release the old allocation.
    let prior = operator.as_ref().map(|op| Arc::downgrade(&op.matrix));
    let cancel = Cancel::default();
    let (got, setup) = input
        .solve(operator, usize::MAX, &cancel, &|_, _| {})
        .unwrap();
    let setup = setup.unwrap();
    assert_eq!(prior.and_then(|m| m.upgrade()).is_some(), hit);
    let mut fresh = solve(mesh, study, &cancel, &|_, _| {}).unwrap();
    assert_eq!(got.displacement, fresh.displacement);
    assert_eq!(got.reactions, fresh.reactions);
    assert_eq!(got.stress, fresh.stress);
    fresh.summary.solve_seconds = got.summary.solve_seconds;
    assert_eq!(
        serde_json::to_value(got.summary).unwrap(),
        serde_json::to_value(fresh.summary).unwrap()
    );
    (input, setup)
}

#[test]
fn same_operator_only_for_identical_mesh_masks_and_elastic_constants() {
    let mut study = Study::default();
    study.mesh.divisions = Some([8, 4, 3]);
    let mesh = sparse_mesh(&study);
    let last = check(&mesh, &study, None, false);
    study.loads = vec![
        Load::Force {
            face: "y+".into(),
            total_n: [40., -20., 10.],
        },
        Load::Pressure {
            face: "x+".into(),
            mpa: 0.1,
        },
    ];
    let last = check(&mesh, &study, Some(last), true);
    study.material.density_kg_m3 *= 2.;
    study.material.yield_mpa = Some(0.01);
    study.solver.relative_tolerance = 1e-10;
    study.loads.push(Load::Gravity {
        acceleration_m_s2: [0., 0., -9.81],
    });
    let last = check(&mesh, &study, Some(last), true);
    // Even the smallest representable change must force fresh assembly.
    study.material.young_mpa = study.material.young_mpa.next_up();
    let last = check(&mesh, &study, Some(last), false);
    study.material.poisson = study.material.poisson.next_up();
    let last = check(&mesh, &study, Some(last), false);
    study.constraints.push(Constraint {
        face: "z-".into(),
        lock: [false, false, true],
    });
    let last = check(&mesh, &study, Some(last), false);
    // Same support nodes but a different component at each one.
    study.constraints[1].lock = [false, true, false];
    let last = check(&mesh, &study, Some(last), false);
    study.constraints.reverse();
    let last = check(&mesh, &study, Some(last), true);
    // Even identical re-imports and parts with matching counts have distinct identities.
    let last = check(&sparse_mesh(&study), &study, Some(last), false);
    study.geometry = Geometry::Block {
        size_mm: [88., 24., 16.],
    };
    check(&sparse_mesh(&study), &study, Some(last), false);
}

#[test]
fn a_previous_validation_cannot_authorize_bad_edits() {
    let study = Study::default();
    let mesh = sparse_mesh(&study);
    let input = PreparedBoundary::new(mesh.clone(), Arc::new(study.clone()), None).unwrap();
    let reject = |mesh: &Arc<Mesh>, candidate: Study| {
        let expected = prepare(mesh, &candidate).unwrap_err();
        let err = PreparedBoundary::new(mesh.clone(), Arc::new(candidate), Some(&input))
            .err()
            .unwrap();
        assert_eq!(err.to_string(), expected.to_string());
    };
    let mut invalid = study.clone();
    invalid.loads = vec![Load::Force {
        face: "x-".into(),
        total_n: [1., 0., 0.],
    }];
    reject(&mesh, invalid);
    let mut unsupported = study.clone();
    unsupported.constraints[0].lock = [true, false, false];
    reject(&mesh, unsupported);
    let mut bad_options = study.clone();
    bad_options.solver.max_iterations = 0;
    reject(&mesh, bad_options);
    let mut bad_material = study.clone();
    bad_material.material.young_mpa = -1.;
    reject(&mesh, bad_material);
    let mut other = sparse_mesh(&study);
    Arc::get_mut(&mut other).unwrap().tets[0].swap(1, 2);
    reject(&other, study);
}

#[test]
fn budget_expiry_cancellation_and_grid_do_not_keep_an_operator() {
    let study = Study::default();
    let mesh = sparse_mesh(&study);
    let (input, op) = check(&mesh, &study, None, false);
    let cancel = Cancel::default();
    let bytes = op.matrix.storage_bytes();
    let weak = Arc::downgrade(&op.matrix);
    let (_, setup) = input.solve(Some(op), bytes, &cancel, &|_, _| {}).unwrap();
    assert!(weak.upgrade().is_some());
    let (_, setup) = input.solve(setup, bytes - 1, &cancel, &|_, _| {}).unwrap();
    assert!(setup.is_none() && weak.upgrade().is_none());

    let (_, op) = check(&mesh, &study, None, false); // source dropped
    let weak = Arc::downgrade(&op.matrix);
    let (_, setup) = input.solve(Some(op), bytes, &cancel, &|_, _| {}).unwrap();
    assert!(weak.upgrade().is_none());
    let weak = Arc::downgrade(&setup.as_ref().unwrap().matrix);
    let result = input.solve(setup, bytes, &cancel, &|i, _| {
        if i == 1 {
            cancel.store(true, Ordering::Relaxed);
        }
    });
    assert!(result.err().unwrap().to_string().contains("cancel"));
    assert!(weak.upgrade().is_none());

    let grid = Arc::new(build_mesh(&study.geometry, &study.mesh).unwrap());
    let grid = Arc::new(PreparedBoundary::new(grid, Arc::new(study), Some(&input)).unwrap());
    let (_, setup) = grid
        .solve(None, usize::MAX, &Cancel::default(), &|_, _| {})
        .unwrap();
    assert!(setup.is_none());
}

#[test]
#[ignore = "requires Gmsh with OpenCASCADE and HXT and several GiB of RAM, use --release"]
fn retained_step_fields() {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    for (name, h) in [
        ("bracket/bracket.json", 2.5),
        ("plate-fine.json", 0.45),
        ("plate-fine.json", 0.32),
        ("bracket/bracket-fine.json", 0.66),
    ] {
        let path = examples.join(name);
        let mut study: Study = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let Geometry::Step { path: step } = &mut study.geometry else {
            unreachable!()
        };
        *step = path.parent().unwrap().join(&*step);
        study.mesh.size_mm = h;
        let mesh = sparse_mesh(&study);
        let last = check(&mesh, &study, None, false);
        eprintln!(
            "{name} h={h} nodes={} matrix_bytes={}",
            mesh.nodes.len(),
            last.1.matrix.storage_bytes()
        );
        let Load::Force { total_n, .. } = &mut study.loads[0] else {
            unreachable!()
        };
        *total_n = [100., 700., -200.];
        check(&mesh, &study, Some(last), true);
    }
}
