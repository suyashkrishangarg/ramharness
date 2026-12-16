//! End-to-end dispatch tests with the unconfined backend.
//!
//! These cover the pipeline stages that do not need MXC: parsing, validation,
//! normalization, protected paths, workspace confinement, execution and
//! reduction. The MXC-backed tests live in `mxc.rs`.

use std::path::Path;
use std::sync::Arc;

use pretty_assertions::assert_eq;
use ram_sandbox::LocalBackend;
use ram_tools::ToolCall;
use ram_tools::ToolDispatcher;
use ram_tools::ToolErrorCode;
use ram_tools::policy::workspace_policy;
use ram_tools::shell::ShellInventory;
use serde_json::json;

fn dispatcher(temp: &tempfile::TempDir) -> ToolDispatcher {
    let shells = ShellInventory::discover();
    let mut policy = workspace_policy(temp.path(), &shells);
    policy.allow_unconfined = true;
    match ToolDispatcher::new(temp.path(), policy, Arc::new(LocalBackend::new())) {
        Ok(dispatcher) => dispatcher,
        Err(error) => panic!("dispatcher: {error:?}"),
    }
}

fn write(temp: &tempfile::TempDir, relative: &str, contents: &str) {
    let path = temp.path().join(relative);
    if let Some(parent) = path.parent()
        && let Err(error) = std::fs::create_dir_all(parent)
    {
        panic!("mkdir {}: {error}", parent.display());
    }
    if let Err(error) = std::fs::write(&path, contents) {
        panic!("write {}: {error}", path.display());
    }
}

#[test]
fn read_returns_numbered_lines() {
    let temp = tempfile::tempdir().expect("tempdir");
    write(
        &temp,
        "src/main.rs",
        "fn main() {\n    println!(\"hi\");\n}\n",
    );
    let tools = dispatcher(&temp);
    let result = tools.run(&ToolCall::new(
        "c1",
        "read",
        json!({ "path": "src/main.rs" }),
    ));
    assert!(result.ok, "{}", result.output);
    assert!(result.output.contains("     1\tfn main()"));
    assert!(result.output.contains("     2\t    println!"));
    assert!(result.metadata.duration_ms.is_some());
}

#[test]
fn unknown_tools_list_alternatives() {
    let temp = tempfile::tempdir().expect("tempdir");
    let tools = dispatcher(&temp);
    let result = tools.run(&ToolCall::new("c1", "reed", json!({ "path": "x" })));
    assert!(!result.ok);
    let failure = result.failure.expect("failure");
    assert_eq!(failure.code, ToolErrorCode::UnknownTool);
    assert!(failure.remedy.contains("read"));
}

#[test]
fn invalid_arguments_name_the_valid_fields() {
    let temp = tempfile::tempdir().expect("tempdir");
    let tools = dispatcher(&temp);
    let result = tools.run(&ToolCall::new("c1", "read", json!({ "pth": "x" })));
    assert!(!result.ok);
    let failure = result.failure.expect("failure");
    assert_eq!(failure.code, ToolErrorCode::InvalidArguments);
    assert!(failure.remedy.contains("path, offset, limit"));
}

#[test]
fn zero_offset_is_rejected_before_execution() {
    let temp = tempfile::tempdir().expect("tempdir");
    write(&temp, "a.txt", "one\ntwo\n");
    let tools = dispatcher(&temp);
    let result = tools.run(&ToolCall::new(
        "c1",
        "read",
        json!({ "path": "a.txt", "offset": 0 }),
    ));
    assert!(!result.ok);
    assert!(result.output.contains("1-based"));
}

#[test]
fn protected_paths_are_denied_with_a_remedy() {
    let temp = tempfile::tempdir().expect("tempdir");
    write(&temp, ".env", "SECRET=value\n");
    write(&temp, ".git/config", "[core]\n");
    let tools = dispatcher(&temp);

    for path in [".env", ".git/config"] {
        let result = tools.run(&ToolCall::new("c1", "read", json!({ "path": path })));
        assert!(!result.ok, "{path} should be denied");
        let failure = result.failure.expect("failure");
        assert_eq!(failure.code, ToolErrorCode::Denied, "{path}");
        assert!(
            failure.message.contains("protected by engine policy"),
            "{path}"
        );
        assert!(failure.remedy.contains("Choose a different path"), "{path}");
        assert!(result.output.contains("Remedy:"), "{path}");
    }
}

#[test]
fn grep_refuses_the_same_protected_path_as_read() {
    let temp = tempfile::tempdir().expect("tempdir");
    write(&temp, ".env", "SECRET=value\n");
    let tools = dispatcher(&temp);
    let read = tools.run(&ToolCall::new("c1", "read", json!({ "path": ".env" })));
    let grep = tools.run(&ToolCall::new(
        "c2",
        "grep",
        json!({ "pattern": "SECRET", "path": ".env" }),
    ));
    assert!(!read.ok);
    assert!(!grep.ok);
    assert_eq!(
        read.failure.expect("read failure").message,
        grep.failure.expect("grep failure").message
    );
}

#[test]
fn paths_cannot_escape_the_workspace() {
    let temp = tempfile::tempdir().expect("tempdir");
    let tools = dispatcher(&temp);
    let result = tools.run(&ToolCall::new(
        "c1",
        "read",
        json!({ "path": "../outside.txt" }),
    ));
    assert!(!result.ok);
    let failure = result.failure.expect("failure");
    assert_eq!(failure.code, ToolErrorCode::Denied);
    assert!(failure.remedy.contains("Read inside"));
}

#[test]
fn grep_finds_content_and_glob_finds_files() {
    let temp = tempfile::tempdir().expect("tempdir");
    write(
        &temp,
        "src/main.rs",
        "fn main() {\n    let needle = 1;\n}\n",
    );
    write(&temp, "src/lib.rs", "pub fn helper() {}\n");
    write(&temp, "README.md", "needle\n");
    let tools = dispatcher(&temp);

    let grep = tools.run(&ToolCall::new(
        "c1",
        "grep",
        json!({ "pattern": "needle", "include": "*.rs" }),
    ));
    assert!(grep.ok, "{}", grep.output);
    assert!(grep.output.contains("src/main.rs:2:"), "{}", grep.output);
    assert!(!grep.output.contains("README.md"));

    let glob = tools.run(&ToolCall::new(
        "c2",
        "glob",
        json!({ "pattern": "**/*.rs" }),
    ));
    assert!(glob.ok, "{}", glob.output);
    assert!(glob.output.contains("src/main.rs"));
    assert!(glob.output.contains("src/lib.rs"));
}

#[test]
fn list_dir_is_depth_limited() {
    let temp = tempfile::tempdir().expect("tempdir");
    write(&temp, "src/deep/lib.rs", "");
    let tools = dispatcher(&temp);
    let result = tools.run(&ToolCall::new("c1", "list_dir", json!({ "depth": 1 })));
    assert!(result.ok, "{}", result.output);
    assert!(result.output.contains("src/"));
    assert!(!result.output.contains("lib.rs"));
}

#[test]
fn prepare_does_not_execute_anything() {
    let temp = tempfile::tempdir().expect("tempdir");
    let tools = dispatcher(&temp);
    let marker = temp.path().join("marker.txt");
    let call = ToolCall::new(
        "c1",
        "bash",
        json!({ "command": "printf prepared > marker.txt" }),
    );
    let plan = tools.prepare(&call).expect("plan");
    assert!(!marker.exists(), "prepare must not spawn a process");
    let result = tools.execute(plan);
    assert!(result.ok, "{}", result.output);
    assert!(marker.exists(), "execute should run the prepared plan");
}

#[test]
fn shell_success_reports_backend_and_output() {
    let temp = tempfile::tempdir().expect("tempdir");
    let tools = dispatcher(&temp);
    let result = tools.run(&ToolCall::new(
        "c1",
        "bash",
        json!({ "command": "printf 'hello-from-bash\\n'" }),
    ));
    assert!(result.ok, "{}", result.output);
    assert!(
        result.output.contains("hello-from-bash"),
        "{}",
        result.output
    );
    assert_eq!(result.metadata.backend.as_deref(), Some("local"));
    assert_eq!(result.metadata.exit_code, Some(0));
}

#[test]
fn shell_failure_is_a_result_not_a_panic() {
    let temp = tempfile::tempdir().expect("tempdir");
    let tools = dispatcher(&temp);
    let result = tools.run(&ToolCall::new("c1", "bash", json!({ "command": "exit 7" })));
    assert!(!result.ok);
    let failure = result.failure.expect("failure");
    assert_eq!(failure.code, ToolErrorCode::CommandFailed);
    assert_eq!(result.metadata.exit_code, Some(7));
    assert!(result.output.contains("exit=7"));
}

#[test]
fn shell_cwd_is_confined_to_the_workspace() {
    let temp = tempfile::tempdir().expect("tempdir");
    let tools = dispatcher(&temp);
    let result = tools.run(&ToolCall::new(
        "c1",
        "bash",
        json!({ "command": "pwd", "cwd": ".." }),
    ));
    assert!(!result.ok);
    assert_eq!(result.failure.expect("failure").code, ToolErrorCode::Denied);
}

#[test]
fn a_missing_shell_cwd_fails_instead_of_running_elsewhere() {
    let temp = tempfile::tempdir().expect("tempdir");
    let tools = dispatcher(&temp);
    let result = tools.run(&ToolCall::new(
        "c1",
        "bash",
        json!({ "command": "pwd", "cwd": "workspace" }),
    ));
    assert!(!result.ok);
    assert!(
        result.metadata.exit_code.is_none(),
        "the command must not run"
    );
    let failure = result.failure.expect("failure");
    assert_eq!(failure.code, ToolErrorCode::NotFound);
    assert!(
        failure.remedy.contains("use \".\" for the root"),
        "{}",
        failure.remedy
    );
}

#[test]
fn results_serialize_with_stable_field_names() {
    let temp = tempfile::tempdir().expect("tempdir");
    write(&temp, "a.txt", "one\n");
    let tools = dispatcher(&temp);
    let result = tools.run(&ToolCall::new("c1", "read", json!({ "path": "a.txt" })));
    let value = serde_json::to_value(&result).expect("serialize");
    assert_eq!(value["call_id"], "c1");
    assert_eq!(value["tool"], "read");
    assert_eq!(value["ok"], true);
    assert!(value["metadata"]["duration_ms"].is_u64());
}

#[test]
fn a_shell_without_a_shell_binary_reports_a_remedy() {
    let temp = tempfile::tempdir().expect("tempdir");
    let tools = dispatcher(&temp);
    if tools.shells().bash.is_some() {
        return;
    }
    let result = tools.run(&ToolCall::new(
        "c1",
        "bash",
        json!({ "command": "echo hi" }),
    ));
    assert!(!result.ok);
    let failure = result.failure.expect("failure");
    assert_eq!(failure.code, ToolErrorCode::Backend);
    assert!(failure.remedy.contains("RAMHARNESS_BASH"));
}

#[test]
fn workspace_files_are_visible_to_the_dispatcher() {
    let temp = tempfile::tempdir().expect("tempdir");
    let tools = dispatcher(&temp);
    assert_eq!(
        tools.workspace().root(),
        dunce::canonicalize(temp.path()).expect("canonical")
    );
    assert_eq!(tools.policy().writable_roots.len(), 1);
    assert!(Path::new(tools.workspace().root()).is_dir());
}
