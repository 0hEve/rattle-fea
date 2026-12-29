//! Exercise the real dispatcher and worker without requiring an external mesher.
use super::*;

fn fixture(operator_cache_mib: Option<u16>) -> Server {
    let study = Study::default();
    let mut model = Model::build(&study, None, &Call::default()).unwrap();
    Arc::get_mut(&mut model.mesh).unwrap().grid = None;
    let snapshot =
        Snapshot::prepare("s".into(), 1, study, Arc::new(model), None, &json!({})).unwrap();
    let workspace = Workspace::new(vec![std::env::current_dir().unwrap()]).unwrap();
    let mut server = Server::new(workspace, operator_cache_mib);
    server.projects.insert(
        "s".into(),
        Project {
            current: Arc::new(snapshot),
            source: None,
        },
    );
    server
}

fn call(server: &mut Server, tool: &str, args: Value) -> Value {
    let Output::Data(value) = server.call(tool, &args, &Call::default()).unwrap() else {
        panic!("unexpected image from {tool}")
    };
    value
}

fn run(server: &mut Server, revision: u64, key: &str, wait: u64) -> Value {
    call(
        server,
        "solve",
        json!({
            "study_id":"s","expected_revision":revision,"request_key":key,"wait_ms":wait
        }),
    )
}

fn retained(server: &Server) -> bool {
    server.jobs.operator_slot().lock().unwrap().is_some()
}

fn load(server: &mut Server) {
    call(
        server,
        "study_edit",
        json!({
            "study_id":"s","expected_revision":1,
            "loads":[{"kind":"force","face":"x+","total_n":[20.,40.,-100.]}]
        }),
    );
}

#[test]
fn operator_budget_only_changes_retention() {
    let mut reference = None;
    // The default block with sparse assembly needs more than 1 MiB.
    for (budget, fits) in [
        (None, true),
        (Some(0), false),
        (Some(1), false),
        (Some(16), true),
    ] {
        let mut s = fixture(budget);
        let first = run(&mut s, 1, "original", 1000);
        assert_eq!(first["state"], "succeeded");
        assert_eq!(retained(&s), fits);
        load(&mut s);
        let mut second = run(&mut s, 2, "changed", 1000);
        assert_eq!(second["state"], "succeeded");
        assert_eq!(retained(&s), fits);
        assert_eq!(run(&mut s, 1, "original", 0), first);
        let summary = &mut second["summary"];
        summary.as_object_mut().unwrap().remove("solve_seconds");
        assert_eq!(reference.get_or_insert_with(|| summary.clone()), summary);
    }
}

#[test]
fn edits_and_keyed_retries_keep_the_original_results_and_release_stale_setup() {
    let mut s = fixture(Some(2048));
    let first = run(&mut s, 1, "original", 1000);
    assert_eq!(first["state"], "succeeded");
    let query = json!({"job_id":first["job_id"],"table":"nodes","face":"x+"});
    let rows = call(&mut s, "results", query.clone());
    load(&mut s);
    assert!(retained(&s));
    let second = run(&mut s, 2, "changed", 1000);
    assert_ne!(second["job_id"], first["job_id"]);
    assert_ne!(
        second["summary"]["reaction_n"],
        first["summary"]["reaction_n"]
    );
    let mut material = json!({"study_id":"s","expected_revision":2,
        "material":"Aluminium 6061-T6","dry_run":true});
    call(&mut s, "study_edit", material.clone());
    assert!(retained(&s));
    let invalid = json!({"study_id":"s","expected_revision":2,
        "constraints":[{"face":"x-","lock":[true,false,false]}]});
    assert!(s.call("study_edit", &invalid, &Call::default()).is_err());
    assert!(retained(&s));
    material["dry_run"] = false.into();
    call(&mut s, "study_edit", material);
    assert!(!retained(&s));
    run(&mut s, 3, "softer", 1000);
    assert!(retained(&s));
    call(
        &mut s,
        "study_edit",
        json!({"study_id":"s","expected_revision":3,
        "constraints":[{"face":"y-","lock":[true,true,true]}]}),
    );
    assert!(!retained(&s));
    run(&mut s, 4, "supports", 1000);
    assert!(retained(&s));
    assert_eq!(run(&mut s, 1, "original", 0), first);
    assert_eq!(call(&mut s, "results", query), rows);
    assert_eq!(run(&mut s, 2, "changed", 0), second);
    let owner = Arc::downgrade(s.jobs.operator_slot());
    call(
        &mut s,
        "study_close",
        json!({"study_id":"s","expected_revision":4}),
    );
    assert!(owner.upgrade().is_none());
    assert!(!retained(&s));
    assert!(s.jobs.get(&json!({"request_key":"original"})).is_err());
}

#[test]
fn inline_picks_preserve_the_operator_until_a_changed_support_is_committed() {
    let mut s = fixture(None);
    let first = run(&mut s, 1, "original", 1000);
    let mut edit = json!({"study_id":"s","expected_revision":1,
        "constraints":[{"face":{"normal":[-1,0,0]},"lock":[true,true,true]}],
        "loads":[{"kind":"force","face":{"normal":[0,0,1]},"total_n":[0,0,-100]}]});
    let load_only = call(&mut s, "study_edit", edit.clone());
    assert_eq!(load_only["resolved_faces"][0]["id"], "x-");
    assert_eq!(load_only["resolved_faces"][1]["id"], "z+");
    assert!(retained(&s));
    let second = run(&mut s, 2, "changed", 1000);
    assert!((second["summary"]["applied_n"][2].as_f64().unwrap() + 100.).abs() < 1e-8);

    edit["constraints"][0]["face"] = json!({"normal":[0,-1,0]});
    let stale = s.call("study_edit", &edit, &Call::default());
    assert_eq!(stale.err().unwrap().0["code"], "revision_conflict");
    edit["expected_revision"] = 2.into();
    edit["dry_run"] = true.into();
    let preview = call(&mut s, "study_edit", edit.clone());
    assert_eq!(preview["resolved_faces"][0]["id"], "y-");
    assert_eq!(preview["revision"], 2);
    assert!(retained(&s));
    edit["dry_run"] = false.into();
    let changed = call(&mut s, "study_edit", edit);
    assert_eq!(changed["revision"], 3);
    assert_eq!(changed["resolved_faces"], preview["resolved_faces"]);
    assert!(!retained(&s));
    assert_eq!(run(&mut s, 1, "original", 0), first);
}

#[test]
fn clearing_the_setup_drops_the_operator_and_preserves_old_jobs() {
    let mut s = fixture(None);
    let first = run(&mut s, 1, "original", 1000);
    assert!(retained(&s));
    call(
        &mut s,
        "study_edit",
        json!({"study_id":"s","expected_revision":1,"constraints":[],"loads":[]}),
    );
    assert!(!retained(&s));
    assert_eq!(run(&mut s, 1, "original", 0), first);
}

#[test]
fn cancelling_an_edit_keeps_the_committed_revision_and_its_setup() {
    let mut s = fixture(None);
    let first = run(&mut s, 1, "original", 1000);
    let cancelled = Call::default();
    cancelled.cancel_flag().store(true, Ordering::Relaxed);
    let edit = json!({"study_id":"s","expected_revision":1,"mesh":{"divisions":[8,4,4]}});
    let error = s.call("study_edit", &edit, &cancelled).err().unwrap().0;
    assert_eq!(error["code"], "cancelled");
    assert!(retained(&s));
    assert_eq!(run(&mut s, 1, "original", 0), first);
    load(&mut s);
    assert!(retained(&s));
}

#[test]
fn remesh_while_running_cannot_repopulate_the_slot() {
    let mut s = fixture(Some(2048));
    let slot = s.jobs.operator_slot().clone();
    let detached = Arc::downgrade(&slot);
    // Hold the worker just before it takes its input, without relying on timing.
    let gate = slot.lock().unwrap();
    let job = run(&mut s, 1, "running", 0);
    assert_eq!(job["state"], "running");
    call(
        &mut s,
        "study_edit",
        json!({"study_id":"s","expected_revision":1,
        "mesh":{"divisions":[8,4,4]}}),
    );
    drop(gate);
    drop(slot);
    let old = run(&mut s, 1, "running", 1000);
    assert_eq!(old["state"], "succeeded");
    assert_eq!(old["revision"], 1);
    assert!(detached.upgrade().is_none());
    assert!(!retained(&s));
    let new = run(&mut s, 2, "new", 1000);
    assert_ne!(old["summary"]["nodes"], new["summary"]["nodes"]);
    assert!(!retained(&s)); // remeshed block uses geometric multigrid
}

#[test]
fn cancellation_and_shutdown_discard_in_flight_setup() {
    let mut s = fixture(Some(2048));
    run(&mut s, 1, "initial", 1000);
    load(&mut s);
    assert!(retained(&s));
    let slot = s.jobs.operator_slot().clone();
    let gate = slot.lock().unwrap();
    let running = run(&mut s, 2, "stop", 0);
    let cancel = call(
        &mut s,
        "job",
        json!({"job_id":running["job_id"],"cancel":true}),
    );
    assert_eq!(cancel["state"], "cancelling");
    drop(gate);
    let cancelled = run(&mut s, 2, "stop", 1000);
    assert_eq!(cancelled["state"], "cancelled");
    assert!(cancelled.get("summary").is_none());
    assert!(!retained(&s));
    assert_eq!(run(&mut s, 2, "retry", 1000)["state"], "succeeded");
    assert!(retained(&s));

    call(
        &mut s,
        "study_edit",
        json!({"study_id":"s","expected_revision":2,
        "solver":{"relative_tolerance":1e-9}}),
    );
    let gate = slot.lock().unwrap();
    let worker = s
        .jobs
        .start(s.projects["s"].current.clone(), &json!({}))
        .unwrap();
    drop(s);
    drop(gate);
    let final_state = worker
        .status(&json!({"wait_ms":1000}), &Call::default(), false)
        .unwrap();
    assert_eq!(final_state["state"], "cancelled");
    assert!(slot.lock().unwrap().is_none());
}

#[test]
fn failure_and_a_different_study_evict_the_last_setup() {
    let mut s = fixture(Some(2048));
    let first = run(&mut s, 1, "initial", 1000);
    call(
        &mut s,
        "study_edit",
        json!({"study_id":"s","expected_revision":1,
        "solver":{"max_iterations":1}}),
    );
    assert!(retained(&s));
    let attempt = json!({"study_id":"s","expected_revision":2,
        "request_key":"limit","wait_ms":1000});
    let failure = s.call("solve", &attempt, &Call::default()).err().unwrap().0;
    assert_eq!(failure["code"], "solve_failed");
    assert!(!retained(&s));
    call(
        &mut s,
        "study_edit",
        json!({"study_id":"s","expected_revision":2,
        "solver":{"max_iterations":5000}}),
    );
    run(&mut s, 3, "again", 1000);
    assert!(retained(&s));
    call(
        &mut s,
        "study_open",
        json!({"preset":"axial_bar","solve":true,"wait_ms":1000}),
    );
    assert!(!retained(&s));
    assert_eq!(run(&mut s, 1, "initial", 0), first);
    assert!(!retained(&s));
}
