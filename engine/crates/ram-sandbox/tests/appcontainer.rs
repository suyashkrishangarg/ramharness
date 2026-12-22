#![cfg(windows)]
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::fs;
use std::time::Duration;

use ram_sandbox::{
    AppContainerBackend, AppContainerLimits, CancelToken, CommandSpec, ExitOutcome, SandboxBackend,
    SandboxPolicy,
};
use tempfile::tempdir;

fn test_backend(name: &str) -> AppContainerBackend {
    let pid = std::process::id();
    let unique_name = format!("ramharness_test_{name}_{pid}");
    AppContainerBackend::new(unique_name).expect("create appcontainer backend")
}

/// The long form of a temp folder. `TEMP` can be an 8.3 short path
/// (`C:\\Users\\RUNNER~1\\...` on GitHub's runners), and inside an AppContainer
/// PowerShell cannot expand a short name: it needs to list the parent folders.
/// The engine hands the sandbox canonical paths (`workspace_policy`), so the
/// tests do too.
fn long_path(path: &std::path::Path) -> std::path::PathBuf {
    dunce::canonicalize(path).expect("canonical temp path")
}

#[test]
fn appcontainer_backend_reports_available_on_windows() {
    let backend = test_backend("avail");
    assert!(backend.available());
    assert_eq!(backend.name(), "appcontainer");
    assert!(backend.profile().sid_string().starts_with("S-1-15-2-"));
}

#[test]
fn appcontainer_writes_succeed_inside_granted_workspace() {
    let workspace = tempdir().expect("tempdir workspace");
    let ws_path = long_path(workspace.path());
    let target = ws_path.join("inside.txt");

    let backend = test_backend("write_ok");
    let policy = SandboxPolicy::windows_process_container(&ws_path);

    let script = format!(
        "Set-Content -Path '{}' -Value 'appcontainer write ok'",
        target.display()
    );

    let spec = CommandSpec::new(
        vec![
            "powershell.exe".into(),
            "-NoProfile".into(),
            "-NonInteractive".into(),
            "-Command".into(),
            script,
        ],
        &ws_path,
        Duration::from_secs(15),
    )
    .expect("command spec");

    let outcome = backend.execute(&spec, &policy).expect("execute");
    assert!(
        outcome.outcome.is_success(),
        "command failed: exit={:?}, stdout={}, stderr={}",
        outcome.outcome,
        String::from_utf8_lossy(&outcome.stdout),
        String::from_utf8_lossy(&outcome.stderr)
    );

    assert!(target.exists(), "inside.txt was not created");
    let content = fs::read_to_string(&target).expect("read written file");
    assert!(content.contains("appcontainer write ok"));
}

#[test]
fn appcontainer_writes_fail_outside_granted_workspace() {
    let workspace = tempdir().expect("tempdir workspace");
    let ws_path = long_path(workspace.path());

    let outside = tempdir().expect("tempdir outside");
    let target_file = long_path(outside.path()).join("forbidden.txt");

    let backend = test_backend("write_denied");
    let policy = SandboxPolicy::windows_process_container(&ws_path);

    let cmd_str = format!(
        "Set-Content -Path '{}' -Value 'should fail'",
        target_file.display()
    );

    let spec = CommandSpec::new(
        vec![
            "powershell.exe".into(),
            "-NoProfile".into(),
            "-NonInteractive".into(),
            "-Command".into(),
            cmd_str,
        ],
        &ws_path,
        Duration::from_secs(15),
    )
    .expect("command spec");

    let outcome = backend.execute(&spec, &policy).expect("execute");
    assert!(
        !outcome.outcome.is_success(),
        "out of root write should have failed: stdout={}, stderr={}",
        String::from_utf8_lossy(&outcome.stdout),
        String::from_utf8_lossy(&outcome.stderr)
    );

    assert!(
        !target_file.exists(),
        "target file must not have been created outside granted roots"
    );

    // Stderr or denials should indicate access denial
    let stderr_text = String::from_utf8_lossy(&outcome.stderr);
    assert!(
        stderr_text.contains("is denied")
            || stderr_text.contains("PermissionDenied")
            || !outcome.denials.is_empty(),
        "expected access denial in stderr or violations, got: {stderr_text}"
    );

    // Verify structured denial was captured
    assert!(
        !outcome.denials.is_empty(),
        "denials must capture the out-of-root write attempt"
    );
    let denial = &outcome.denials[0];
    assert_eq!(denial.access, "write", "{stderr_text}");
}

#[test]
fn appcontainer_helper_binary_check_reports_available() {
    let helper_path = env!("CARGO_BIN_EXE_ram-appcontainer-helper");
    let output = std::process::Command::new(helper_path)
        .arg("--check")
        .output()
        .expect("run helper binary --check");

    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("\"available\": true"));
    assert!(stdout.contains("\"backend\": \"appcontainer\""));
    assert!(stdout.contains("S-1-15-2-"));
}

#[test]
fn appcontainer_helper_binary_runs_command_in_workspace() {
    let workspace = tempdir().expect("tempdir workspace");
    let ws_path = long_path(workspace.path());
    let target = ws_path.join("helper_out.txt");

    let helper_path = env!("CARGO_BIN_EXE_ram-appcontainer-helper");
    let output = std::process::Command::new(helper_path)
        .arg("--workspace")
        .arg(&ws_path)
        .arg("--")
        .arg("powershell.exe")
        .arg("-NoProfile")
        .arg("-NonInteractive")
        .arg("-Command")
        .arg(format!(
            "Set-Content -Path '{}' -Value 'helper binary ok'",
            target.display()
        ))
        .output()
        .expect("run helper binary");

    assert!(
        output.status.success(),
        "helper failed: status={:?}, stderr={}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(target.exists(), "target created by helper binary");
    let content = fs::read_to_string(&target).expect("read content");
    assert!(content.contains("helper binary ok"));
}

#[test]
fn appcontainer_network_is_denied_by_default() {
    let workspace = tempdir().expect("tempdir workspace");
    let ws_path = long_path(workspace.path());

    let backend = test_backend("net_deny");
    let policy = SandboxPolicy::windows_process_container(&ws_path);

    // Attempt outbound socket connect
    let script = "try { $client = New-Object System.Net.Sockets.TcpClient('1.1.1.1', 80); exit 0 } catch { exit 42 }";

    let spec = CommandSpec::new(
        vec![
            "powershell.exe".into(),
            "-NoProfile".into(),
            "-NonInteractive".into(),
            "-Command".into(),
            script.into(),
        ],
        &ws_path,
        Duration::from_secs(10),
    )
    .expect("command spec");

    let outcome = backend.execute(&spec, &policy).expect("execute");
    assert!(
        outcome.outcome == ExitOutcome::Exited(42) || !outcome.outcome.is_success(),
        "outbound network must be refused: exit={:?}",
        outcome.outcome
    );
}

#[test]
fn appcontainer_job_object_kills_descendant_on_cancel() {
    let workspace = tempdir().expect("tempdir workspace");
    let ws_path = long_path(workspace.path());

    let backend = test_backend("cancel");
    let policy = SandboxPolicy::windows_process_container(&ws_path);

    let spec = CommandSpec::new(
        vec![
            "powershell.exe".into(),
            "-NoProfile".into(),
            "-NonInteractive".into(),
            "-Command".into(),
            "Start-Sleep -Seconds 30".into(),
        ],
        &ws_path,
        Duration::from_secs(30),
    )
    .expect("command spec");

    let cancel = CancelToken::new();
    let cancel_clone = cancel.clone();

    // Trigger cancel after 150ms
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        cancel_clone.cancel();
    });

    let start = std::time::Instant::now();
    let outcome = backend
        .execute_cancellable(&spec, &policy, &cancel)
        .expect("execute cancellable");

    assert_eq!(outcome.outcome, ExitOutcome::Killed);
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "cancellation took too long: {:?}",
        start.elapsed()
    );
}

#[test]
fn appcontainer_limits_job_resources() {
    let workspace = tempdir().expect("tempdir workspace");
    let ws_path = long_path(workspace.path());

    let limits = AppContainerLimits {
        active_process_limit: Some(10),
        job_memory_limit_bytes: Some(256 * 1024 * 1024),
        cpu_rate_hard_cap_percent: Some(50),
    };

    let backend = test_backend("limits").with_limits(limits);
    let policy = SandboxPolicy::windows_process_container(&ws_path);

    let spec = CommandSpec::new(
        vec![
            "powershell.exe".into(),
            "-NoProfile".into(),
            "-NonInteractive".into(),
            "-Command".into(),
            "Write-Output 'limits ok'".into(),
        ],
        &ws_path,
        // PowerShell's first start in a new container is slow on a busy machine.
        Duration::from_secs(60),
    )
    .expect("command spec");

    let outcome = backend.execute(&spec, &policy).expect("execute");
    assert!(outcome.outcome.is_success());
    let stdout = String::from_utf8_lossy(&outcome.stdout);
    assert!(stdout.contains("limits ok"));
}

#[test]
fn appcontainer_output_reaches_the_tap_while_the_command_runs() {
    let workspace = tempdir().expect("tempdir workspace");
    let ws_path = long_path(workspace.path());
    let backend = test_backend("tap");
    let policy = SandboxPolicy::windows_process_container(&ws_path);
    let spec = CommandSpec::new(
        vec![
            "powershell.exe".into(),
            "-NoProfile".into(),
            "-NonInteractive".into(),
            "-Command".into(),
            "Write-Output tap-early-31; [Console]::Out.Flush(); Start-Sleep -Seconds 6; Write-Output tap-late".into(),
        ],
        &ws_path,
        Duration::from_secs(60),
    )
    .expect("command spec");
    let token = CancelToken::with_output_tap();
    let watcher = token.clone();
    let seen_early = std::thread::spawn(move || {
        // Longer than PowerShell takes to start; the command itself waits after the first line.
        let deadline = std::time::Instant::now() + Duration::from_secs(50);
        while std::time::Instant::now() < deadline {
            let text = watcher.tapped().unwrap_or_default();
            if text.contains("tap-early-31") {
                return Some(text.contains("tap-late"));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        None
    });
    let outcome = backend
        .execute_cancellable(&spec, &policy, &token)
        .expect("execute");
    assert!(outcome.outcome.is_success(), "{:?}", outcome.outcome);
    assert_eq!(
        seen_early.join().expect("watcher"),
        Some(false),
        "the first line should be in the tap before the command ends"
    );
    assert!(token.tapped().unwrap_or_default().contains("tap-late"));
}

/// Whether any single app container (not the two built-in groups) has an entry
/// on `path`'s access list.
fn has_container_entry(path: &std::path::Path, sid: &str) -> bool {
    let out = std::process::Command::new("icacls")
        .arg(path)
        .output()
        .expect("icacls");
    String::from_utf8_lossy(&out.stdout).contains(sid)
}

#[test]
fn a_run_leaves_the_interactive_desktop_and_the_workspace_as_they_were() {
    use ram_sandbox::AppContainerAcl;
    let workspace = tempdir().expect("tempdir");
    let ws_path = long_path(workspace.path());
    let backend = test_backend("leaves_nothing");
    let sid = backend.profile().sid_string().to_string();
    let spec = CommandSpec::new(
        vec!["cmd.exe".into(), "/c".into(), "echo hi".into()],
        &ws_path,
        Duration::from_secs(15),
    )
    .expect("spec");
    let outcome = backend
        .execute(&spec, &SandboxPolicy::windows_process_container(&ws_path))
        .expect("execute");
    assert!(outcome.outcome.is_success(), "{:?}", outcome.outcome);

    // An entry for one container on the interactive desktop stops every
    // Chromium app from starting, so there must be none even now.
    if AppContainerAcl::window_station_lists("S-1-15-2-1").expect("read") {
        assert!(!AppContainerAcl::window_station_lists(&sid).expect("read"));
    }
    drop(backend);
    assert!(!AppContainerAcl::window_station_lists(&sid).expect("read"));
    assert!(!has_container_entry(&ws_path, &sid));
}

#[test]
fn the_helper_cleans_up_after_itself() {
    use ram_sandbox::AppContainerAcl;
    let workspace = tempdir().expect("tempdir");
    let ws_path = long_path(workspace.path());
    let name = format!("ramharness_test_helper_{}", std::process::id());
    let sid = {
        let probe = AppContainerBackend::new(name.as_str()).expect("probe");
        probe.profile().sid_string().to_string()
    };
    let status = std::process::Command::new(env!("CARGO_BIN_EXE_ram-appcontainer-helper"))
        .args(["--profile", &name, "--workspace"])
        .arg(&ws_path)
        .args(["--", "cmd.exe", "/c", "exit 3"])
        .status()
        .expect("helper");
    assert_eq!(status.code(), Some(3));
    assert!(!AppContainerAcl::window_station_lists(&sid).expect("read"));
    assert!(!has_container_entry(&ws_path, &sid));
    let profile = std::path::PathBuf::from(std::env::var("LOCALAPPDATA").expect("LOCALAPPDATA"))
        .join("Packages")
        .join(&name);
    assert!(
        !profile.exists(),
        "profile folder left at {}",
        profile.display()
    );
}
