//! PowerShell works in the workspace even where the sandbox hides the
//! folders above it, which makes it start at `C:\` by itself.
#![cfg(windows)]
#![allow(clippy::expect_used)]

use std::sync::Arc;

use ram_sandbox::AppContainerBackend;
use ram_tools::dispatch::ToolCall;
use ram_tools::dispatch::ToolDispatcher;
use ram_tools::policy::workspace_policy;
use ram_tools::shell::ShellInventory;
use serde_json::json;

#[test]
fn relative_and_full_paths_reach_the_workspace() {
    let temp = tempfile::tempdir().expect("folder");
    let root = dunce::canonicalize(temp.path()).expect("path");
    std::fs::create_dir(root.join("sub")).expect("folder");
    std::fs::write(root.join("note.txt"), "found it").expect("file");
    std::fs::write(root.join("where.cmd"), "@cd").expect("file");
    let backend = AppContainerBackend::new(format!("ramharness_location_{}", std::process::id()))
        .expect("backend");
    let policy = workspace_policy(&root, &ShellInventory::discover());
    let tools = ToolDispatcher::new(&root, policy, Arc::new(backend)).expect("dispatcher");
    let root = root.display();
    let script = format!(
        "Get-Content note.txt; .\\where.cmd; cd '{root}\\sub'; cmd /c cd; cd ..; cd \"{root}/sub\"; \
         Set-Content new.txt made; Get-Content '{root}\\sub\\new.txt'"
    );
    // PowerShell starts slowly in this sandbox, most of all on a busy CI machine.
    let call = json!({ "command": script, "timeout_ms": 600_000 });
    let result = tools.run(&ToolCall::new("c1", "pwsh", call));
    assert!(result.ok, "{}", result.output);
    let lines: Vec<&str> = result.output.lines().map(str::trim).collect();
    let (here, sub) = (root.to_string(), format!("{root}\\sub"));
    for wanted in ["found it", here.as_str(), sub.as_str(), "made"] {
        assert!(lines.contains(&wanted), "{wanted}: {}", result.output);
    }
}
