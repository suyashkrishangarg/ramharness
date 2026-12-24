//! A long output is kept whole, and a command in the real sandbox reads it
//! but cannot change it (ADR 0066).
#![allow(clippy::expect_used)]

use ram_sandbox::SandboxBackend;
use ram_server::provider::agent_dispatcher;
use ram_tools::ToolCall;
use serde_json::json;

#[test]
fn a_command_reads_a_kept_output_and_cannot_change_it() {
    let home = tempfile::tempdir().expect("home");
    let workspace = tempfile::tempdir().expect("workspace");
    // SAFETY: the only test of this program, and no other thread runs yet.
    unsafe { std::env::set_var("RAMHARNESS_USER_HOME", home.path()) };
    let (tools, shells) = agent_dispatcher(workspace.path(), false, None).expect("dispatcher");
    let windows = cfg!(windows) && shells.shell_for("pwsh").is_some();
    let shell = if windows { "pwsh" } else { "bash" };
    let run = |command: String| {
        let arguments = json!({ "command": command, "timeout_ms": 300_000 });
        tools.run(&ToolCall::new("c1", shell, arguments))
    };
    let long = if windows {
        "1..4000 | ForEach-Object { if ($_ -eq 2000) { 'odd one' } else { \"line number $_\" } }"
    } else {
        "for i in $(seq 4000); do [ $i = 2000 ] && echo odd one || echo line number $i; done"
    };
    let result = run(long.to_string());
    assert!(result.ok && !result.output.contains("odd one"));
    let path = result
        .output
        .split_once(" lines are in ")
        .and_then(|(_, rest)| rest.split_once(". Search it"))
        .map(|(path, _)| path.to_string())
        .expect("the file is named");

    let odd = run(if windows {
        format!("Get-Content '{path}' | Where-Object {{ $_ -notmatch 'line number' }}")
    } else {
        format!("grep -v 'line number' '{path}'")
    });
    assert!(odd.output.contains("odd one"), "{}", odd.output);

    // On a host without a sandbox nothing is refused.
    if ram_sandbox::MxcBackend::new().available() {
        let before = std::fs::read(&path).expect("file");
        run(if windows {
            format!("Add-Content '{path}' changed; Remove-Item '{path}'")
        } else {
            format!("echo changed >> '{path}'; rm -f '{path}'")
        });
        assert_eq!(std::fs::read(&path).ok(), Some(before));
    }
}
