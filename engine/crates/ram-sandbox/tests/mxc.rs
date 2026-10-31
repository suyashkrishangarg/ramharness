//! Live MXC smoke tests for the sandbox backend itself.

#![cfg(windows)]

use std::time::Duration;

use ram_sandbox::CommandSpec;
use ram_sandbox::MxcBackend;
use ram_sandbox::SandboxBackend;
use ram_sandbox::SandboxPolicy;

fn cmd(script: &str, cwd: &std::path::Path) -> CommandSpec {
    let argv = vec![
        r"C:\Windows\System32\cmd.exe".to_string(),
        "/d".to_string(),
        "/c".to_string(),
        script.to_string(),
    ];
    match CommandSpec::new(argv, cwd, Duration::from_secs(60)) {
        Ok(spec) => spec,
        Err(error) => panic!("command spec: {error}"),
    }
}

#[test]
fn cmd_runs_under_process_container() {
    let backend = MxcBackend::new();
    if !backend.available() {
        eprintln!("skipping: MXC does not report processcontainer on this host");
        return;
    }
    let temp = tempfile::tempdir().expect("tempdir");
    let policy = SandboxPolicy::windows_process_container(temp.path());
    let outcome = backend
        .execute(&cmd("echo hello-from-mxc", temp.path()), &policy)
        .expect("run");
    assert!(
        outcome.success(),
        "exit={:?} stdout={} stderr={}",
        outcome.outcome,
        outcome.stdout_lossy(),
        outcome.stderr_lossy()
    );
    assert!(outcome.stdout_lossy().contains("hello-from-mxc"));
    assert_eq!(outcome.backend, "mxc");
}

/// Git Bash cannot run inside an MXC Windows ProcessContainer on this host.
///
/// MSYS2 creates its shared-memory directory under `\BaseNamedObjects`, and the
/// container's object namespace denies that create with `STATUS_ACCESS_DENIED`,
/// so the shell dies before running a command. The test pins the documented
/// cause instead of failing CI; on a host where MSYS2 can start, it asserts the
/// normal result. The tool layer turns the same signature into a model-visible
/// remedy that points at `pwsh`.
#[test]
fn git_bash_under_process_container_is_a_known_limitation() {
    let backend = MxcBackend::new();
    if !backend.available() {
        eprintln!("skipping: MXC does not report processcontainer on this host");
        return;
    }
    let bash = std::path::PathBuf::from(r"C:\Program Files\Git\bin\bash.exe");
    if !bash.is_file() {
        eprintln!("skipping: Git Bash was not found");
        return;
    }
    let temp = tempfile::tempdir().expect("tempdir");
    let policy = SandboxPolicy::windows_process_container(temp.path())
        .with_readonly_root(r"C:\Program Files\Git");
    let spec = CommandSpec::new(
        vec![
            bash.to_string_lossy().into_owned(),
            "--noprofile".to_string(),
            "--norc".to_string(),
            "-c".to_string(),
            "printf 'bash-mxc-ok\\n'".to_string(),
        ],
        temp.path(),
        Duration::from_secs(60),
    )
    .expect("command spec");
    let outcome = backend.execute(&spec, &policy).expect("run");
    if outcome.success() {
        assert!(outcome.stdout_lossy().contains("bash-mxc-ok"));
        return;
    }
    if outcome.success() {
        assert!(outcome.stdout_lossy().contains("bash-mxc-ok"));
        return;
    }
    // Either MSYS2 prints the failure before dying, or Windows terminates
    // the process immediately with STATUS_ACCESS_DENIED (0xC0000022 / -1073741502).
    let stderr = outcome.stderr_lossy();
    let is_access_denied = outcome.outcome == ram_sandbox::ExitOutcome::Exited(-1073741502);
    let mentions_named_objects =
        stderr.contains("NtCreateDirectoryObject") || stderr.contains("BaseNamedObjects");
    assert!(
        is_access_denied || mentions_named_objects,
        "unexpected outcome {:?}, stderr: {stderr}",
        outcome.outcome
    );
}

#[test]
fn an_out_of_root_write_fails_under_process_container() {
    let backend = MxcBackend::new();
    if !backend.available() {
        eprintln!("skipping: MXC does not report processcontainer on this host");
        return;
    }
    let temp = tempfile::tempdir().expect("tempdir");
    let escape = temp
        .path()
        .parent()
        .expect("parent")
        .join(format!("ramya-sandbox-escape-{}.txt", std::process::id()));
    let _ = std::fs::remove_file(&escape);
    let policy = SandboxPolicy::windows_process_container(temp.path());
    let script = format!("echo nope > \"{}\"", escape.display());
    let outcome = backend
        .execute(&cmd(&script, temp.path()), &policy)
        .expect("run");
    assert!(!escape.exists(), "sandbox let a write escape");
    assert!(!outcome.success());
}
