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

/// Whether `program` starts outside the sandbox: then it must start inside.
fn installed(program: &str) -> bool {
    std::process::Command::new(program)
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
}

#[test]
fn developer_tools_start_in_the_sandbox() {
    let temp = tempfile::tempdir().expect("tempdir");
    // A project's own environment holds only a launcher for the real Python.
    let venv = installed("python")
        && std::process::Command::new("python")
            .args(["-m", "venv", "--without-pip", ".venv"])
            .current_dir(temp.path())
            .status()
            .is_ok_and(|status| status.success());
    let Some(tools) = mxc_dispatcher(&temp, false) else {
        return;
    };
    if !pwsh_available(&tools) {
        return;
    }
    // Some Windows builds close the null device to the sandbox, and git needs it.
    let git_can_start = ram_sandbox::null_device_open_to_sandbox() != Some(false);
    let mut commands: Vec<&str> = [
        ("python", "python -c 'import json, ssl; print(1)'"),
        ("node", "node -e 'console.log(1)'"),
        ("git", "git --version"),
        ("cargo", "cargo --version"),
        ("rustc", "rustc --version"),
        ("java", "java --version"),
        ("go", "go version"),
        ("uv", "uv --version"),
    ]
    .into_iter()
    .filter(|(program, _)| *program != "git" || git_can_start)
    .filter_map(|(program, command)| installed(program).then_some(command))
    .collect();
    if venv {
        commands.push(r".\.venv\Scripts\python.exe -c 'import json, ssl; print(1)'");
    }
    let failed: Vec<String> = commands
        .iter()
        .filter_map(|command| {
            let result = tools.run(&ToolCall::new("c1", "pwsh", json!({ "command": command })));
            (!result.ok).then(|| format!("{command}: {}", result.output))
        })
        .collect();
    if !failed.is_empty() && venv {
        for path in [r".venv\Scripts\python.exe", r".venv\Scripts", ".venv", ""] {
            let shown = std::process::Command::new("icacls")
                .arg(temp.path().join(path))
                .output()
                .map(|out| String::from_utf8_lossy(&out.stdout).into_owned());
            eprintln!("outside the sandbox: {}", shown.unwrap_or_default());
        }
        let inside = tools.run(&ToolCall::new(
            "c2",
            "pwsh",
            json!({ "command": r"Get-ChildItem .venv, .venv\Scripts; Get-Content .venv\pyvenv.cfg" }),
        ));
        eprintln!("inside the sandbox: {}", inside.output);
    }
    assert!(failed.is_empty(), "{}", failed.join("\n---\n"));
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
    // Git's own `head` cannot start in the Windows sandbox.
    let result = tools.run(&ToolCall::new(
        "c2",
        "pwsh",
        json!({ "command": "Write-Output one two three | head -2 2>&1" }),
    ));
    assert!(result.ok, "{}", result.output);
    assert!(result.output.contains("two"), "{}", result.output);
    assert!(!result.output.contains("three"), "{}", result.output);
    // Bash habits that stopped the whole command before.
    let result = tools.run(&ToolCall::new(
        "c3",
        "pwsh",
        json!({ "command": "cat > note.txt <<'EOF'\nfirst \"é\" $x\nsecond\nEOF\ncd . && Get-Content -Encoding UTF8 note.txt 2>/dev/null | head -1" }),
    ));
    assert!(result.ok, "{}", result.output);
    assert!(
        result.output.contains("first \"é\" $x"),
        "{}",
        result.output
    );
    let result = tools.run(&ToolCall::new(
        "c4",
        "pwsh",
        json!({ "command": "cd . && findstr two <<EOF\none\ntwo here\nEOF" }),
    ));
    assert!(result.output.contains("two here"), "{}", result.output);
    assert!(!result.output.contains("one"), "{}", result.output);
    let result = tools.run(&ToolCall::new(
        "c5",
        "pwsh",
        json!({ "command": "timeout -k 5 10 cmd /c 'echo in time& exit 3'; \"code $LASTEXITCODE\"; 'b','a' | timeout 9s sort.exe; 'p','q','r','s' | sed -n 3,4p" }),
    ));
    let lines: Vec<&str> = result.output.lines().map(str::trim).collect();
    for wanted in ["in time", "code 3", "a", "r", "s"] {
        assert!(lines.contains(&wanted), "{wanted}: {}", result.output);
    }
    assert!(!lines.contains(&"q"), "{}", result.output);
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
    assert!(result.output.contains("2\tsecond"), "{}", result.output);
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
    if result.output.contains("captureDenials fallback") {
        // Build 26100 has no native denial capture; MXC refuses to capture
        // (fail closed) and the write above still did not escape.
        eprintln!(
            "skipping the denial count on this Windows build: {}",
            result.output
        );
        return;
    }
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
        if shell.output.contains("captureDenials fallback") {
            // Build 26100: no native denial capture, MXC refuses (fail closed).
            eprintln!(
                "skipping the denial count on this Windows build: {}",
                shell.output
            );
            return;
        }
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

/// PowerShell reads its script from stdin, behaves like `-Command` and is
/// started ahead of the next call: after the first call, the next one finds
/// a shell already running and pays only for its script.
#[test]
fn pwsh_runs_from_stdin_and_the_next_call_finds_a_ready_shell() {
    let temp = tempfile::tempdir().expect("tempdir");
    let Some(tools) = mxc_dispatcher(&temp, false) else {
        return;
    };
    if !pwsh_available(&tools) {
        return;
    }
    let run =
        |command: &str| tools.run(&ToolCall::new("c1", "pwsh", json!({ "command": command })));

    let cold = run("'cold'");
    assert!(cold.ok, "{}", cold.output);
    // The replacement starts after the call; give it time to come up.
    std::thread::sleep(std::time::Duration::from_secs(3));
    let warm = run("\"s=[$s] e=[$e]\"; 'h\u{e9}llo \u{2713}'");
    assert!(warm.ok, "{}", warm.output);
    assert!(
        warm.output.contains("s=[] e=[]"),
        "helpers leaked: {}",
        warm.output
    );
    assert!(
        warm.output.contains("h\u{e9}llo \u{2713}"),
        "non-ASCII output arrives as UTF-8: {}",
        warm.output
    );
    let cold_ms = cold.metadata.duration_ms.unwrap_or(0);
    let mut warm_ms = warm.metadata.duration_ms.unwrap_or(0);
    // The other tests here start sandboxes too, so one warm call can be slow
    // for their sake. The best of a few is what the ready shell gives.
    for _ in 0..3 {
        if warm_ms < cold_ms {
            break;
        }
        std::thread::sleep(std::time::Duration::from_secs(3));
        warm_ms = warm_ms.min(run("'again'").metadata.duration_ms.unwrap_or(u64::MAX));
    }
    eprintln!("pwsh call: cold {cold_ms} ms, warm {warm_ms} ms");
    assert!(warm_ms < cold_ms, "cold {cold_ms} ms, warm {warm_ms} ms");

    // `-Command` semantics: a failing last native command exits 1, and
    // `exit N` exits N; a multi-line block runs whole.
    std::thread::sleep(std::time::Duration::from_secs(3));
    let failed = run("cmd /c exit 4");
    assert!(failed.output.starts_with("exit=1 "), "{}", failed.output);
    let exited = run("foreach ($i in 1..2) {\n  \"line $i\"\n}\nexit 3");
    assert!(exited.output.starts_with("exit=3 "), "{}", exited.output);
    assert!(exited.output.contains("line 2"), "{}", exited.output);
}
