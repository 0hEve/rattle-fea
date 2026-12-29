use serde_json::Value;
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};
use tempfile::tempdir;

const SERVER: &str = env!("CARGO_BIN_EXE_rattle-mcp");

fn print_config(cwd: &Path, roots: &[&Path]) -> Output {
    let mut command = Command::new(SERVER);
    command.current_dir(cwd).arg("--print-config");
    for root in roots {
        command.arg("--root").arg(root);
    }
    command.output().unwrap()
}

fn check_config(output: Output, roots: &[&Path], budget: Option<&str>) {
    assert!(output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    let config: Value = serde_json::from_slice(&output.stdout).unwrap();
    let server = &config["mcpServers"]["rattle-fea"];
    let command = Path::new(server["command"].as_str().unwrap());
    assert!(command.is_absolute());
    assert_eq!(
        command.canonicalize().unwrap(),
        Path::new(SERVER).canonicalize().unwrap()
    );
    let args = server["args"].as_array().unwrap();
    let (pairs, remainder) = args.as_chunks::<2>();
    assert!(remainder.is_empty());
    assert_eq!(pairs.len(), roots.len() + usize::from(budget.is_some()));
    if let Some(mib) = budget {
        assert_eq!(pairs[roots.len()][0], "--operator-cache-mib");
        assert_eq!(pairs[roots.len()][1], mib);
    }
    for ([flag, path], root) in pairs.iter().zip(roots) {
        assert_eq!(flag, "--root");
        let path = Path::new(path.as_str().unwrap());
        assert!(path.is_absolute());
        assert_eq!(path.canonicalize().unwrap(), root.canonicalize().unwrap());
    }

    // A client can launch the printed command from elsewhere. EOF produces no frames.
    let server = Command::new(command)
        .args(args.iter().map(|arg| arg.as_str().unwrap()))
        .output()
        .unwrap();
    assert!(server.status.success(), "{server:?}");
    assert!(server.stdout.is_empty(), "{server:?}");
}

#[test]
fn default_root_is_the_directory_where_config_was_printed() {
    let cwd = tempdir().unwrap();
    check_config(print_config(cwd.path(), &[]), &[cwd.path()], None);
    assert_eq!(fs::read_dir(cwd.path()).unwrap().count(), 0);
}

#[test]
fn relative_and_absolute_roots_keep_their_order_and_special_characters() {
    let cwd = tempdir().unwrap();
    let relative = Path::new("Études 研究");
    let first = cwd.path().join(relative);
    #[cfg(unix)]
    let second = cwd.path().join(r#"CAD "A"\parts"#);
    #[cfg(windows)]
    let second = cwd.path().join("CAD parts");
    fs::create_dir(&first).unwrap();
    fs::create_dir(&second).unwrap();
    check_config(
        print_config(cwd.path(), &[relative, &second]),
        &[&first, &second],
        None,
    );
}

#[test]
fn explicit_operator_budget_round_trips_including_zero_and_default() {
    let cwd = tempdir().unwrap();
    for mib in ["0", "96", "1536", "2048"] {
        let output = Command::new(SERVER)
            .current_dir(cwd.path())
            .args(["--print-config", "--operator-cache-mib", mib])
            .output()
            .unwrap();
        check_config(output, &[cwd.path()], Some(mib));
    }
}

#[test]
fn invalid_operator_budget_cannot_start_or_print_a_config() {
    for mib in ["-1", "2049", "2.5", "invalid"] {
        for extra in [None, Some("--print-config")] {
            let output = Command::new(SERVER)
                .args(extra)
                .arg(format!("--operator-cache-mib={mib}"))
                .output()
                .unwrap();
            assert!(!output.status.success(), "{output:?}");
            assert!(output.stdout.is_empty(), "{output:?}");
            assert!(!output.stderr.is_empty());
        }
    }
}

#[test]
fn a_missing_directory_or_regular_file_rejects_the_whole_config() {
    let cwd = tempdir().unwrap();
    let missing = cwd.path().join("missing");
    let file = cwd.path().join("file");
    fs::write(&file, "unchanged").unwrap();
    for invalid in [&missing, &file] {
        let output = print_config(cwd.path(), &[cwd.path(), invalid]);
        assert!(!output.status.success(), "{output:?}");
        assert!(output.stdout.is_empty(), "{output:?}");
        assert!(!output.stderr.is_empty());
    }
    assert!(!missing.exists());
    assert_eq!(fs::read_to_string(file).unwrap(), "unchanged");
}
