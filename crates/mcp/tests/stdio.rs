mod common;
use common::{meta, Client};
use serde_json::{json, Value};
use std::fs;
use tempfile::tempdir;

#[test]
fn modern_discovery_inline_requests_and_legacy_handshake() {
    let dir = tempdir().unwrap();
    let mut c = Client::spawn(&[dir.path()]);
    let materials = c.ok("materials", json!({}));
    assert_eq!(materials["materials"], json!(rattle_core::materials()));
    let discovered = c.rpc("server/discover", json!({"_meta":meta()}));
    let result = &discovered["result"];
    assert_eq!(result["supportedVersions"][0], "2026-07-28");
    assert_eq!(result["resultType"], "complete");
    assert_eq!(
        result["_meta"]["io.modelcontextprotocol/serverInfo"]["name"],
        "rattle-mcp"
    );
    assert!(result["capabilities"]["tools"].is_object());
    assert!(result["ttlMs"].is_number() && result["cacheScope"] == "public");
    let list = c.rpc("tools/list", json!({"_meta":meta()}));
    let tools = &list["result"]["tools"];
    assert_eq!(tools.as_array().unwrap().len(), 13);
    for tool in tools.as_array().unwrap() {
        assert_eq!(tool["inputSchema"]["additionalProperties"], false);
        assert_eq!(tool["outputSchema"]["type"], "object");
    }
    let missing = c.rpc("tools/list", json!({}));
    assert_eq!(missing["error"]["code"], -32602);
    let no_caps = c.rpc(
        "ping",
        json!({"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28"}}),
    );
    assert_eq!(no_caps["error"]["code"], -32602);
    let mut wrong = meta();
    wrong["io.modelcontextprotocol/protocolVersion"] = json!("1900-01-01");
    let failed = c.rpc("tools/list", json!({"_meta":wrong}));
    assert_eq!(failed["error"]["code"], -32022);
    assert_eq!(failed["error"]["data"]["requested"], "1900-01-01");
    assert_eq!(
        failed["error"]["data"]["supported"],
        result["supportedVersions"]
    );
    let mut legacy = Client::spawn(&[dir.path()]);
    let init = legacy.rpc(
        "initialize",
        json!({"protocolVersion":"2025-11-25","capabilities":{},
        "clientInfo":{"name":"client","version":"1"}}),
    );
    assert_eq!(init["result"]["protocolVersion"], "2025-11-25");
    assert!(init["result"].get("resultType").is_none());
    legacy.modern = false;
    legacy.send(br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
    let list = legacy.rpc("tools/list", json!({}));
    assert_eq!(list["result"]["tools"], *tools);
    assert_eq!(legacy.ok("materials", json!({})), materials);
    let modern = legacy.rpc("ping", json!({"_meta":meta()}));
    assert_eq!(modern["result"]["resultType"], "complete");
}

#[test]
fn trace_is_optional_and_only_available_on_job() {
    let dir = tempdir().unwrap();
    let mut c = Client::spawn(&[dir.path()]);
    let list = c.rpc("tools/list", json!({"_meta":meta()}));
    let tools = list["result"]["tools"].as_array().unwrap();
    let job = tools.iter().find(|t| t["name"] == "job").unwrap();
    let input = &job["inputSchema"]["properties"]["trace"];
    assert_eq!(input["type"], "boolean");
    assert_eq!(input["default"], false);
    let output = &job["outputSchema"]["properties"];
    assert_eq!(output["trace"]["maxItems"], 128);
    assert_eq!(output["trace"]["items"]["additionalProperties"], false);
    assert_eq!(
        output["trace"]["items"]["required"],
        json!(["iteration", "elapsed_ms", "relative_residual"])
    );
    assert_eq!(output["trace"], output["error"]["properties"]["trace"]);
    assert_eq!(output["trace_downsampled"]["type"], "boolean");
    for tool in tools.iter().filter(|t| t["name"] != "job") {
        assert!(tool["inputSchema"]["properties"].get("trace").is_none());
        assert!(tool["outputSchema"]["properties"].get("trace").is_none());
    }
    let error = c.error("job", json!({"job_id":"j","trace":"true"}), "invalid_input");
    assert_eq!(error["field"], "arguments.trace");
}

#[test]
fn invalid_frames_are_bounded_and_do_not_desynchronize_stdio() {
    let dir = tempdir().unwrap();
    let mut c = Client::spawn(&[dir.path()]);
    c.send(&[0xff, 0xff]);
    assert_eq!(c.read()["error"]["code"], -32700);
    c.send(&vec![b'x'; 1024 * 1024 + 100]);
    assert_eq!(c.read()["error"]["code"], -32600);
    for invalid in [
        json!([]),
        json!({"jsonrpc":"2.0","method":"ping","id":null}),
        json!({"id":4.2,"method":"ping","jsonrpc":"2.0"}),
    ] {
        c.send(invalid.to_string().as_bytes());
        assert_eq!(c.read()["error"]["code"], -32600);
    }
    c.send(br#"{"jsonrpc":"2.0","method":"notifications/unknown"}"#);
    c.send(br#"{"jsonrpc":"2.0","method":"tools/call","params":{"name":"study_open"}} "#);
    assert_eq!(
        c.rpc("no/method", json!({"_meta":meta()}))["error"]["code"],
        -32601
    );
    for params in [
        json!({"_meta":meta(),"name":"no/tool"}),
        json!({"_meta":meta(),"name":"materials","arguments":[]}),
    ] {
        assert_eq!(c.rpc("tools/call", params)["error"]["code"], -32602);
    }
    let ping = json!({"jsonrpc":"2.0","method":"ping","id":"hello","params":{"_meta":meta()}});
    c.send(ping.to_string().as_bytes());
    assert_eq!(c.read()["id"], "hello");
}

#[test]
fn strict_arguments_and_units_even_on_unloaded_meshes() {
    let dir = tempdir().unwrap();
    let mut c = Client::spawn(&[dir.path()]);
    for bad in [
        json!({"preset":"blank","unknown":true}),
        json!({"preset":"blank","mesh":{"size":4}}),
        json!({"preset":"blank","mesh":{"divisions":[1,2]}}),
        json!({"mesh":{"size_mm":0}}),
        json!({"geometry":{"kind":"stl","path":"no-units.stl"}}),
        json!({"geometry":{"kind":"block","size_mm":[1,2,3],"path":"sneaky.step"}}),
        json!({"preset":"blank","material":{"name":"test","young_mpa":1,"density_kg_m3":1,"poisson":0.5}}),
        json!({"preset":"blank","solver":{"relative_tolerance":0.2}}),
        json!({"loads":[{"kind":"force","face":"x+","total_n":[5,1,null]}]}),
        json!({"constraints":[{"face":0,"lock":[true,true,true]}]}),
        json!({"preset":"blank","study_path":"other.json"}),
        json!({"wait_ms":5001}),
    ] {
        c.error("study_open", bad, "invalid_input");
    }
    c.error(
        "study_open",
        json!({"material":"Missing"}),
        "unknown_material",
    );
    c.error(
        "faces",
        json!({"study_id":"s","limit":129}),
        "invalid_input",
    );
    c.error(
        "job",
        json!({"job_id":"j","request_key":"k"}),
        "invalid_input",
    );
    c.error("study_edit", json!({"study_id":"s"}), "invalid_input");
}

#[test]
fn mesh_tables_can_be_paged_before_solving_without_changing_revision() {
    let dir = tempdir().unwrap();
    let mut c = Client::spawn(&[dir.path()]);
    let study = c.ok(
        "study_open",
        json!({"geometry":{"kind":"block","size_mm":[1,1,1]},"mesh":{"divisions":[1,1,1]}}),
    );
    let id = &study["study_id"];
    for (section, total) in [("nodes", 8), ("elements", 6), ("facets", 12)] {
        let page = c.ok(
            "study_inspect",
            json!({"study_id":id,"section":section,"offset":total-1,"limit":1}),
        );
        assert_eq!(page["total"], total);
        assert!(page["next_offset"].is_null());
        let row = &page["rows"][0];
        assert_eq!(row["id"], total - 1);
        match section {
            "nodes" => {
                assert_eq!(row["xyz_mm"], json!([1., 1., 1.]));
                assert!(row.get("displacement_mm").is_none());
            }
            "elements" => {
                assert_eq!(row["node_ids"].as_array().unwrap().len(), 4);
                assert!(row.get("stress_mpa").is_none());
            }
            _ => {
                assert_eq!(row["node_ids"].as_array().unwrap().len(), 3);
                assert!(row["face_id"].is_string());
                assert!(row["owner_element_id"].as_u64().unwrap() < 6);
            }
        }
    }
    let same = c.ok(
        "study_edit",
        json!({"study_id":id,"expected_revision":1,"mesh":{"divisions":[1,1,1]}}),
    );
    assert_eq!(same["changed"], false);
    assert_eq!(same["revision"], 1);
}

#[test]
fn filtered_face_expectations_are_checked_before_paging_and_committing() {
    let dir = tempdir().unwrap();
    let mut c = Client::spawn(&[dir.path()]);
    let study = c.ok(
        "study_open",
        json!({"geometry":{"kind":"block","size_mm":[100,10,10]},"mesh":{"divisions":[10,2,2]}}),
    );
    assert_eq!(study["ready"], false);
    assert_eq!(study["mesh"]["nodes"], 99);
    assert_eq!(study["mesh"]["elements"], 240);
    let id = &study["study_id"];
    let conflict = c.error(
        "faces",
        json!({"study_id":id,"limit":1,"expect_count":1}),
        "face_count",
    );
    assert_eq!(conflict["observed"], 6);
    let face=c.ok("faces",json!({"study_id":id,"normal":[1,0,0],"center_mm":[100,5,5],
        "min_area_mm2":99.9,"max_area_mm2":100.1,"plane":{"axis":"x","at_mm":100},"expect_count":1}));
    assert_eq!(face["rows"][0]["id"], "x+");
    assert_eq!(face["rows"][0]["point_mm"][0], 100.0);
    let first = c.ok("faces", json!({"study_id":id,"limit":2}));
    let second = c.ok(
        "faces",
        json!({"study_id":id,"offset":first["next_offset"]}),
    );
    assert_eq!(second["rows"].as_array().unwrap().len(), 4);
    assert_eq!(second["next_offset"], Value::Null);
    c.error(
        "study_edit",
        json!({"study_id":id,"expected_revision":1,"mesh":{"size_mm":2},
        "expect_faces":[{"id":"missing","expect_count":1}]}),
        "face_count",
    );
    let budget = c.error(
        "study_edit",
        json!({"study_id":id,"expected_revision":1,"mesh":{"max_nodes":10}}),
        "mesh_error",
    );
    assert_eq!(budget["stage"], "block");
    assert_eq!(budget["max_nodes"], 10);
    assert_eq!(budget["observed_nodes"], 99);
    assert!(budget["hint"].as_str().unwrap().contains("divisions"));
    let mut edit = json!({"study_id":id,"expected_revision":1,"mesh":{"size_mm":5},
        "expect_faces":[{"id":"x+","expect_count":1}],"dry_run":true});
    let preview = c.ok("study_edit", edit.clone());
    assert_eq!(preview["revision"], 1);
    assert_eq!(preview["mesh"]["nodes"], 189);
    assert_eq!(
        c.ok("study_inspect", json!({"study_id":id}))["mesh"],
        study["mesh"]
    );
    edit["dry_run"] = false.into();
    let updated = c.ok("study_edit", edit.clone());
    assert_eq!(updated["revision"], 2);
    assert_eq!(updated["mesh"], preview["mesh"]);
    assert_eq!(
        c.error("study_edit", edit, "revision_conflict")["current_revision"],
        2
    );
    c.error(
        "faces",
        json!({"study_id":id,"expected_revision":1}),
        "revision_conflict",
    );
    c.error(
        "solve",
        json!({"study_id":id,"expected_revision":2}),
        "incomplete_study",
    );
    c.ok("study_close", json!({"study_id":id,"expected_revision":2}));
    c.error("study_inspect", json!({"study_id":id}), "unknown_study");
}

#[test]
fn study_files_round_trip_core_json_across_processes_inside_authorized_roots() {
    let root = tempdir().unwrap();
    let other = tempdir().unwrap();
    let mut c = Client::spawn(&[root.path(), other.path()]);
    let study = c.ok("study_open", json!({"preset":"blank"}));
    let dest = other.path().join("saved study.json");
    let mut write = json!({"format":"study_json","path":dest,"study_id":study["study_id"],"expected_revision":1});
    let saved = c.ok("write", write.clone());
    let bytes = fs::read(&dest).unwrap();
    assert_eq!(saved["bytes"], bytes.len());
    let core: rattle_core::Study = serde_json::from_slice(&bytes).unwrap();
    assert!(core.loads.is_empty() && core.constraints.is_empty());
    assert_eq!(json!(core.mesh), study["mesh_settings"]);
    fs::write(&dest, "preserve me").unwrap();
    c.error("write", write.clone(), "file_error");
    assert_eq!(fs::read_to_string(&dest).unwrap(), "preserve me");
    write["overwrite"] = true.into();
    c.ok("write", write.clone());
    assert_eq!(fs::read(&dest).unwrap(), bytes);
    write["path"] = json!("../escaped.json");
    c.error("write", write.clone(), "file_error");
    write["path"] = json!("bad.extension");
    c.error("write", write, "file_error");
    drop(c);
    let mut fresh = Client::spawn(&[other.path()]);
    let reopened = fresh.ok("study_open", json!({"study_path":"saved study.json"}));
    assert_eq!(reopened["mesh"], study["mesh"]);
    assert_ne!(reopened["study_id"], study["study_id"]);
    let outside = root.path().join("part.step");
    fs::write(&outside, "untrusted").unwrap();
    let mut nested = json!(core);
    nested["geometry"] = json!({"kind":"step","path":outside});
    fs::write(other.path().join("nested.json"), nested.to_string()).unwrap();
    fresh.error(
        "study_open",
        json!({"study_path":"nested.json"}),
        "file_error",
    );
    fresh.error(
        "study_open",
        json!({"geometry":{"kind":"step","path":outside}}),
        "file_error",
    );
}

#[cfg(unix)]
#[test]
fn cancelling_running_gmsh_reaps_the_child_and_unblocks_the_next_request() {
    use std::{
        os::unix::fs::PermissionsExt,
        process::Command,
        time::{Duration, Instant},
    };

    let root = tempdir().unwrap();
    let scratch = tempdir().unwrap();
    let ready = root.path().join("ready");
    let helper = root.path().join("gmsh");
    // exec keeps the same PID. A natural exit would take much longer than cancellation.
    fs::write(&helper, "#!/bin/sh\necho $$ > \"$READY\"\nexec sleep 15\n").unwrap();
    fs::set_permissions(&helper, fs::Permissions::from_mode(0o700)).unwrap();
    let examples = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut c = Client::spawn_with(&[&examples], |command| {
        command
            .env("RATTLE_GMSH", helper)
            .env("READY", &ready)
            .env("TMPDIR", scratch.path());
    });
    c.send(
        json!({"jsonrpc":"2.0","id":"cad","method":"tools/call",
        "params":{"_meta":meta(),"name":"study_open","arguments":{
            "study_path":"bar-stl.json","solve":true,"request_key":"retry"
        }}})
        .to_string()
        .as_bytes(),
    );
    let start = Instant::now();
    let pid = loop {
        if let Some(pid) = fs::read_to_string(&ready)
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok())
        {
            break pid;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "Gmsh helper did not start"
        );
        std::thread::sleep(Duration::from_millis(10));
    };
    let running = || {
        Command::new("kill")
            .arg("-0")
            .arg(pid.to_string())
            .output()
            .unwrap()
            .status
            .success()
    };
    assert!(running());
    let start = Instant::now();
    c.send(br#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":"cad"}}"#);
    // Client checks the next response ID, so a late reply to "cad" also fails.
    let study = c.ok(
        "study_open",
        json!({"preset":"axial_bar","solve":true,"request_key":"retry"}),
    );
    assert!(start.elapsed() < Duration::from_secs(5));
    assert_eq!(study["revision"], 1);
    assert!(!running(), "Gmsh helper still exists after cancellation");
    assert_eq!(fs::read_dir(scratch.path()).unwrap().count(), 0);
}

#[cfg(unix)]
#[test]
fn neither_input_nor_overwrite_follows_leaf_or_directory_symlinks() {
    use std::os::unix::fs::symlink;
    let root = tempdir().unwrap();
    let outside = tempdir().unwrap();
    let victim = outside.path().join("victim.json");
    fs::write(&victim, "untouched").unwrap();
    symlink(outside.path(), root.path().join("escape")).unwrap();
    symlink(&victim, root.path().join("link.json")).unwrap();
    symlink(&victim, root.path().join("link.stl")).unwrap();
    let mut c = Client::spawn(&[root.path()]);
    let study = c.ok("study_open", json!({"preset":"blank"}));
    for path in ["link.json", "escape/victim.json", "escape/new.json"] {
        c.error("study_open", json!({"study_path":path}), "file_error");
        c.error(
            "write",
            json!({"study_id":study["study_id"],"expected_revision":1,
            "format":"study_json","path":path,"overwrite":true}),
            "file_error",
        );
    }
    c.error(
        "study_open",
        json!({"geometry":{"kind":"stl","path":"link.stl","scale_to_mm":1}}),
        "file_error",
    );
    assert_eq!(fs::read_to_string(victim).unwrap(), "untouched");
    assert!(!outside.path().join("new.json").exists());
    assert!(root.path().join("link.json").is_symlink());
}

#[test]
#[ignore = "allocates a million-node volume mesh"]
fn million_node_mesh_returns_only_a_compact_preview() {
    let root = tempdir().unwrap();
    let mut c = Client::spawn(&[root.path()]);
    let study = c.ok(
        "study_open",
        json!({"geometry":{"kind":"block","size_mm":[99,99,99]},
        "mesh":{"divisions":[99,99,99]}}),
    );
    assert_eq!(study["mesh"]["nodes"], 1_000_000);
    assert_eq!(study["mesh"]["elements"], 5_821_794);
    assert!(study.to_string().len() < 4096);
    let page = c.ok("faces", json!({"study_id":study["study_id"],"limit":1}));
    assert_eq!(page["rows"].as_array().unwrap().len(), 1);
    assert_eq!(page["total"], 6);
}
