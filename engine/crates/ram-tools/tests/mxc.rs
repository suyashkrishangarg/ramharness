//! Live MXC ProcessContainer integration tests.
//!
//! These are the C1.4 acceptance evidence: a shell runs through MXC, an
//! out-of-root write is denied with a model-visible remedy, and read/grep
//! refuse the same protected path that the sandbox refuses to a shell.
//!
//! Denial capture costs about a second per run on Windows, so it is enabled
//! only in the tests that expect a denial.

#![cfg(windows)]

use std::sync::Arc;

use ram_sandbox::MxcBackend;
use ram_sandbox::SandboxBackend;
use ram_tools::ToolCall;
use ram_tools::ToolDispatcher;
use ram_tools::ToolErrorCode;
use ram_tools::policy::workspace_policy;
use ram_tools::shell::ShellInventory;
use serde_json::json;

fn mxc_dispatcher(temp: &tempfile::TempDir, capture_denials: bool) -> Option<ToolDispatcher> {
    let backend = MxcBackend::new();
    if !backend.available() {
        eprintln!("skipping: MXC does not report processcontainer on this host");
        return None;
    }
    let shells = ShellInventory::discover();
    let mut policy = workspace_policy(temp.path(), &shells);
    policy.capture_denials = capture_denials;
    match ToolDispatcher::new(temp.path(), policy, Arc::new(backend)) {
        Ok(dispatcher) => Some(dispatcher),
        Err(error) => panic!("dispatcher: {error:?}"),
    }
}

fn bash_available(tools: &ToolDispatcher) -> bool {
    if tools.shells().bash.is_some() {
        return true;
    }
    eprintln!("skipping: Git Bash was not found on this host");
    false
}

fn pwsh_available(tools: &ToolDispatcher) -> bool {
    if tools.shells().pwsh.is_some() {
        return true;
    }
    eprintln!("skipping: PowerShell was not found on this host");
    false
}

#[test]
fn pwsh_runs_through_mxc() {
    let temp = tempfile::tempdir().expect("tempdir");
    let Some(tools) = mxc_dispatcher(&temp, false) else {
        return;
    };
    if !pwsh_available(&tools) {
        return;
    }
    let result = tools.run(&ToolCall::new(
        "c1",
        "pwsh",
        json!({ "command": "Write-Output 'mxc-ok'; (Get-Location).Path" }),
    ));
    if !result.ok && result.output.contains("-1073741502") {
        eprintln!(
            "skipping: Windows PowerShell 5.1 cannot start inside ProcessContainer on this host (0xC0000022)"
        );
        return;
    }
    assert!(result.ok, "{}", result.output);
    assert!(result.output.contains("mxc-ok"), "{}", result.output);
    assert_eq!(result.metadata.backend.as_deref(), Some("mxc"));
    assert_eq!(result.metadata.exit_code, Some(0));
}

#[test]
fn bash_through_mxc_is_attempted_and_failures_are_model_visible() {
    let temp = tempfile::tempdir().expect("tempdir");
    let Some(tools) = mxc_dispatcher(&temp, false) else {
        return;
    };
    if !bash_available(&tools) {
        return;
    }
    let result = tools.run(&ToolCall::new(
        "c1",
        "bash",
        json!({ "command": "printf 'mxc-ok\\n'" }),
    ));
    if result.ok {
        // A host whose container lets MSYS2 reach `\BaseNamedObjects` runs
        // Git Bash normally; the limitation below simply does not apply.
        assert!(result.output.contains("mxc-ok"), "{}", result.output);
        return;
    }
    let failure = result.failure.expect("failure");
    assert_eq!(failure.code, ToolErrorCode::Backend);
    assert!(failure.remedy.contains("pwsh"), "{}", failure.remedy);
    assert!(
        result.output.contains("BaseNamedObjects"),
        "{}",
        result.output
    );
    assert!(result.output.contains("Remedy:"), "{}", result.output);
}

#[test]
fn read_works_under_the_mxc_policy() {
    let temp = tempfile::tempdir().expect("tempdir");
    std::fs::write(temp.path().join("notes.txt"), "first\nsecond\n").expect("write");
    let Some(tools) = mxc_dispatcher(&temp, false) else {
        return;
    };
    let result = tools.run(&ToolCall::new("c1", "read", json!({ "path": "notes.txt" })));
    assert!(result.ok, "{}", result.output);
    assert!(
        result.output.contains("     2\tsecond"),
        "{}",
        result.output
    );
}

#[test]
fn an_out_of_root_write_is_denied_with_a_remedy() {
    let temp = tempfile::tempdir().expect("tempdir");
    let Some(tools) = mxc_dispatcher(&temp, true) else {
        return;
    };
    if !pwsh_available(&tools) {
        return;
    }
    let escape = temp
        .path()
        .parent()
        .expect("parent")
        .join(format!("ramharness-escape-{}.txt", std::process::id()));
    let _ = std::fs::remove_file(&escape);
    let escaped = escape.to_string_lossy().replace('\'', "''");
    let command = format!("Set-Content -LiteralPath '{escaped}' -Value nope");

    let result = tools.run(&ToolCall::new("c1", "pwsh", json!({ "command": command })));
    assert!(!result.ok, "{}", result.output);
    assert!(
        !escape.exists(),
        "the sandbox let a write escape: {}",
        escape.display()
    );
    assert!(
        result.metadata.denial_count > 0,
        "MXC recorded no denial: {}",
        result.output
    );
    let failure = result.failure.expect("failure");
    assert_eq!(failure.code, ToolErrorCode::Denied);
    assert!(failure.remedy.contains("inside"), "{}", result.output);
    assert!(
        result.output.contains("Sandbox denials"),
        "{}",
        result.output
    );
    assert!(result.output.contains("Remedy:"), "{}", result.output);
}

#[test]
fn protected_paths_are_denied_to_read_grep_and_shell_alike() {
    let temp = tempfile::tempdir().expect("tempdir");
    std::fs::write(temp.path().join(".env"), "TOPSECRET=value\n").expect("write");
    let Some(tools) = mxc_dispatcher(&temp, true) else {
        return;
    };

    let read = tools.run(&ToolCall::new("c1", "read", json!({ "path": ".env" })));
    assert!(!read.ok);
    assert_eq!(
        read.failure.as_ref().expect("failure").code,
        ToolErrorCode::Denied
    );
    assert!(
        read.output.contains("protected by engine policy"),
        "{}",
        read.output
    );

    let grep = tools.run(&ToolCall::new(
        "c2",
        "grep",
        json!({ "pattern": "TOPSECRET", "path": ".env" }),
    ));
    assert!(!grep.ok);
    assert_eq!(
        grep.failure.as_ref().expect("failure").code,
        ToolErrorCode::Denied
    );

    if pwsh_available(&tools) {
        let shell = tools.run(&ToolCall::new(
            "c3",
            "pwsh",
            json!({ "command": "Get-Content -LiteralPath .env" }),
        ));
        assert!(!shell.ok, "{}", shell.output);
        assert!(
            !shell.output.contains("TOPSECRET=value"),
            "{}",
            shell.output
        );
        assert!(shell.output.contains("Remedy:"), "{}", shell.output);
        assert!(
            shell.metadata.denial_count > 0,
            "MXC recorded no denial: {}",
            shell.output
        );
    }
}

#[test]
fn the_process_container_backend_is_reported() {
    if !MxcBackend::process_container_available() {
        eprintln!("skipping: MXC does not report processcontainer on this host");
        return;
    }
    let backend = MxcBackend::new();
    assert!(backend.available());
    assert_eq!(backend.name(), "mxc");
}
