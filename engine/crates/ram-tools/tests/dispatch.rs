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
    assert!(result.output.contains("\n1\tfn main()"));
    assert!(result.output.contains("2\t    println!"));
    assert!(result.metadata.duration_ms.is_some());
}

/// The model writes paths the way results name them.
#[test]
fn results_name_a_workspace_file_by_its_short_path() {
    let temp = tempfile::tempdir().expect("tempdir");
    write(&temp, "src/main.rs", "fn main() {}\n");
    let tools = dispatcher(&temp);
    let full = temp.path().join("src/main.rs").display().to_string();
    for (tool, arguments, start) in [
        (
            "read",
            json!({ "path": full }),
            "src/main.rs (lines 1-1 of 1)",
        ),
        (
            "edit",
            json!({ "path": full, "old_string": "{}", "new_string": "{ }" }),
            "edited src/main.rs: 1 replacement(s)",
        ),
        (
            "write",
            json!({ "path": "src/new.rs", "content": "x" }),
            "created src/new.rs (1 bytes)",
        ),
    ] {
        let result = tools.run(&ToolCall::new("c1", tool, arguments));
        assert!(result.output.starts_with(start), "{}", result.output);
    }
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

#[test]
fn write_replaces_only_a_file_this_session_read_unchanged() {
    let temp = tempfile::tempdir().expect("tempdir");
    write(&temp, "notes.md", "user notes\n");
    let tools = dispatcher(&temp);
    let call =
        |id: &str, name: &str, args: serde_json::Value| tools.run(&ToolCall::new(id, name, args));

    let created = call(
        "c1",
        "write",
        json!({ "path": "out/new.md", "content": "fresh\n" }),
    );
    assert!(created.ok, "{}", created.output);
    assert!(created.output.starts_with("created "), "{}", created.output);

    let refused = call(
        "c2",
        "write",
        json!({ "path": "notes.md", "content": "lost\n" }),
    );
    assert!(!refused.ok);
    assert!(
        refused.output.contains("was not read"),
        "{}",
        refused.output
    );
    assert_eq!(
        std::fs::read_to_string(temp.path().join("notes.md"))
            .ok()
            .as_deref(),
        Some("user notes\n")
    );

    assert!(call("c3", "read", json!({ "path": "notes.md" })).ok);
    let replaced = call(
        "c4",
        "write",
        json!({ "path": "notes.md", "content": "rewritten\n" }),
    );
    assert!(replaced.ok, "{}", replaced.output);
    assert_eq!(
        std::fs::read_to_string(temp.path().join("notes.md"))
            .ok()
            .as_deref(),
        Some("rewritten\n")
    );

    // Someone else changes it: the next write is refused until it is read again.
    std::thread::sleep(std::time::Duration::from_millis(20));
    write(&temp, "notes.md", "changed meanwhile, longer\n");
    let stale = call(
        "c5",
        "write",
        json!({ "path": "notes.md", "content": "x\n" }),
    );
    assert!(stale.output.contains("changed since"), "{}", stale.output);

    // An edit counts as seeing the file.
    assert!(
        call(
            "c6",
            "edit",
            json!({ "path": "notes.md", "old_string": "longer", "new_string": "long" })
        )
        .ok
    );
    assert!(
        call(
            "c7",
            "write",
            json!({ "path": "notes.md", "content": "after edit\n" })
        )
        .ok
    );
}

#[test]
fn a_notebook_reads_as_cells_and_a_cell_is_edited_after_reading() {
    let temp = tempfile::tempdir().expect("tempdir");
    write(
        &temp,
        "analysis.ipynb",
        &json!({"nbformat": 4, "nbformat_minor": 5, "metadata": {},
            "cells": [{"cell_type": "code", "id": "a1", "metadata": {}, "execution_count": 1,
                "source": ["print(6 * 7)"],
                "outputs": [{"output_type": "stream", "name": "stdout", "text": ["42\n"]}]}]})
        .to_string(),
    );
    let tools = dispatcher(&temp);
    let edit =
        json!({"notebook_path": "analysis.ipynb", "cell_id": "a1", "new_source": "print(7 * 6)"});
    let unread = tools.run(&ToolCall::new("c0", "notebook_edit", edit.clone()));
    assert!(!unread.ok, "{}", unread.output);

    let read = tools.run(&ToolCall::new(
        "c1",
        "read",
        json!({ "path": "analysis.ipynb" }),
    ));
    assert!(read.ok, "{}", read.output);
    assert!(
        read.output.contains("--- cell 1 [code] id=a1"),
        "{}",
        read.output
    );
    assert!(read.output.contains(">>> output:"), "{}", read.output);
    assert!(!read.output.contains("\"cells\""), "{}", read.output);

    let edited = tools.run(&ToolCall::new("c2", "notebook_edit", edit));
    assert!(edited.ok, "{}", edited.output);
    let again = tools.run(&ToolCall::new(
        "c3",
        "read",
        json!({ "path": "analysis.ipynb" }),
    ));
    assert!(again.output.contains("print(7 * 6)"), "{}", again.output);
    assert!(!again.output.contains(">>> output:"), "{}", again.output);
}

#[test]
fn an_added_folder_is_usable_and_protected_like_the_workspace() {
    let temp = tempfile::tempdir().expect("tempdir");
    let other = tempfile::tempdir().expect("other");
    let outside = tempfile::tempdir().expect("outside");
    write(&other, "lib/notes.txt", "shared notes\n");
    write(&other, ".env", "SECRET=value\n");
    write(&other, ".git/config", "[core]\n");
    write(&outside, "x.txt", "x\n");
    let tools = dispatcher(&temp)
        .with_added_dirs(&[other.path().to_path_buf()])
        .expect("added");
    let other_root = dunce::canonicalize(other.path()).expect("canonical");
    let path = |relative: &str| other_root.join(relative).display().to_string();

    let read = tools.run(&ToolCall::new(
        "c1",
        "read",
        json!({ "path": path("lib/notes.txt") }),
    ));
    assert!(read.ok, "{}", read.output);
    assert!(read.output.contains("shared notes"));
    let wrote = tools.run(&ToolCall::new(
        "c2",
        "write",
        json!({ "path": path("lib/new.txt"), "content": "made here\n" }),
    ));
    assert!(wrote.ok, "{}", wrote.output);
    assert_eq!(
        std::fs::read_to_string(other_root.join("lib/new.txt")).expect("written"),
        "made here\n"
    );

    for protected in [".env", ".git/config"] {
        let read = tools.run(&ToolCall::new(
            "c3",
            "read",
            json!({ "path": path(protected) }),
        ));
        assert!(!read.ok, "{protected} must stay protected: {}", read.output);
        assert_eq!(read.failure.expect("failure").code, ToolErrorCode::Denied);
    }
    let elsewhere = dunce::canonicalize(outside.path())
        .expect("canonical")
        .join("x.txt");
    let read = tools.run(&ToolCall::new(
        "c4",
        "read",
        json!({ "path": elsewhere.display().to_string() }),
    ));
    assert!(!read.ok, "a folder not added stays out: {}", read.output);

    let policy = tools.policy();
    assert!(policy.writable_roots.contains(&other_root));
    assert!(policy.denied_paths.contains(&other_root.join(".env")));
    assert!(
        tools
            .with_added_dirs(&[temp.path().join("no-such-folder")])
            .is_err(),
        "a missing folder is refused"
    );
}

#[test]
fn a_long_output_is_kept_whole_for_the_file_tools() {
    let temp = tempfile::tempdir().expect("tempdir");
    let (root, elsewhere) = (
        temp.path().join("kept"),
        tempfile::tempdir().expect("other"),
    );
    let workspace = tempfile::tempdir().expect("workspace");
    let tools = dispatcher(&workspace)
        .with_kept_outputs(ram_tools::kept::KeptOutputs::new(&root, workspace.path()));
    let (shell, command) = if cfg!(windows) {
        ("pwsh", "1..4000 | ForEach-Object { \"line number $_\" }")
    } else {
        (
            "bash",
            "for i in $(seq 4000); do echo \"line number $i\"; done",
        )
    };
    let run = |tools: &ToolDispatcher, name: &str, arguments: serde_json::Value| {
        tools.run(&ToolCall::new("c1", name, arguments))
    };
    let result = run(&tools, shell, json!({ "command": command }));
    assert!(result.ok, "{}", result.output);
    assert!(result.output.len() <= 20_000);
    assert!(!result.output.contains("line number 2000\n"));
    let path = result
        .output
        .split_once(" lines are in ")
        .and_then(|(_, rest)| rest.split_once(". Search it"))
        .map(|(path, _)| path.to_string())
        .expect("the file is named");

    let read = run(
        &tools,
        "read",
        json!({ "path": path, "offset": 2000, "limit": 3 }),
    );
    assert!(read.output.contains("line number 2000"), "{}", read.output);
    let grep = run(
        &tools,
        "grep",
        json!({ "path": path, "pattern": "number 2345$" }),
    );
    assert!(grep.output.contains("line number 2345"), "{}", grep.output);
    // Reading is all, and only the workspace's own.
    let write = run(&tools, "write", json!({ "path": path, "content": "x" }));
    assert!(!write.ok);
    let other = dispatcher(&elsewhere)
        .with_kept_outputs(ram_tools::kept::KeptOutputs::new(&root, elsewhere.path()));
    assert!(!run(&other, "read", json!({ "path": path })).ok);
}

#[test]
fn a_text_says_how_many_words_it_has() {
    let temp = tempfile::tempdir().expect("tempdir");
    let dispatcher = dispatcher(&temp);
    let run = |id: &str, tool: &str, arguments: serde_json::Value| {
        dispatcher.run(&ToolCall::new(id, tool, arguments)).output
    };
    let written = run(
        "w1",
        "write",
        json!({"path": "note.md", "content": "one two\nthree\n"}),
    );
    assert!(
        written.starts_with("created note.md (14 bytes, 3 words)"),
        "{written}"
    );
    let edited = run(
        "e1",
        "edit",
        json!({"path": "note.md", "old_string": "two", "new_string": "2 2"}),
    );
    assert!(
        edited.starts_with("edited note.md, 4 words: 1 replacement"),
        "{edited}"
    );
    let code = run("w2", "write", json!({"path": "a.py", "content": "x = 1\n"}));
    assert!(code.starts_with("created a.py (6 bytes)"), "{code}");
}
