//! End-to-end `edit` tests through the dispatcher.
//!
//! These cover the acceptance criteria that need the real pipeline: write
//! classification, policy checks, no silent multi-match, encoding preservation
//! and symlink handling. Matching strategy details live in `src/edit.rs`.

use std::sync::Arc;

use pretty_assertions::assert_eq;
use ram_sandbox::LocalBackend;
use ram_tools::ResourceAccess;
use ram_tools::ToolCall;
use ram_tools::ToolClass;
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

fn write(temp: &tempfile::TempDir, relative: &str, contents: &[u8]) {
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

fn read(temp: &tempfile::TempDir, relative: &str) -> Vec<u8> {
    match std::fs::read(temp.path().join(relative)) {
        Ok(bytes) => bytes,
        Err(error) => panic!("read {relative}: {error}"),
    }
}

fn try_symlink(target: &std::path::Path, link: &std::path::Path) -> bool {
    #[cfg(windows)]
    {
        std::os::windows::fs::symlink_file(target, link).is_ok()
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).is_ok()
    }
}

fn edit_call(path: &str, old: &str, new: &str) -> ToolCall {
    ToolCall::new(
        "c1",
        "edit",
        json!({ "path": path, "old_string": old, "new_string": new }),
    )
}

#[test]
fn edit_is_a_write_tool_and_replaces_one_region() {
    let temp = tempfile::tempdir().expect("tempdir");
    write(&temp, "src/main.rs", b"fn main() {\n    old();\n}\n");
    let tools = dispatcher(&temp);

    let plan = tools
        .prepare(&edit_call("src/main.rs", "old();", "new();"))
        .expect("prepare");
    assert_eq!(plan.class, ToolClass::Write);
    assert_eq!(plan.resources.len(), 1);
    assert_eq!(plan.resources[0].access(), ResourceAccess::Write);
    assert_eq!(
        plan.resources[0].path_ref().expect("path"),
        dunce::canonicalize(temp.path().join("src/main.rs")).expect("canonical")
    );

    let result = tools.execute(plan);
    assert!(result.ok, "{}", result.output);
    assert!(result.output.contains("exact match"));
    assert_eq!(read(&temp, "src/main.rs"), b"fn main() {\n    new();\n}\n");
}

#[test]
fn a_multi_match_is_refused_and_the_file_is_untouched() {
    let temp = tempfile::tempdir().expect("tempdir");
    write(&temp, "a.txt", b"same\nsame\n");
    let tools = dispatcher(&temp);

    let result = tools.run(&edit_call("a.txt", "same", "other"));
    assert!(!result.ok);
    let failure = result.failure.expect("failure");
    assert_eq!(failure.code, ToolErrorCode::AmbiguousMatch);
    assert!(failure.message.contains("2 times"));
    assert!(failure.remedy.contains("replace_all=true"));
    assert_eq!(read(&temp, "a.txt"), b"same\nsame\n");
}

#[test]
fn replace_all_is_opt_in() {
    let temp = tempfile::tempdir().expect("tempdir");
    write(&temp, "a.txt", b"same\nsame\n");
    let tools = dispatcher(&temp);
    let result = tools.run(&ToolCall::new(
        "c1",
        "edit",
        json!({
            "path": "a.txt",
            "old_string": "same",
            "new_string": "other",
            "replace_all": true
        }),
    ));
    assert!(result.ok, "{}", result.output);
    assert_eq!(read(&temp, "a.txt"), b"other\nother\n");
}

#[test]
fn crlf_and_bom_survive_an_edit() {
    let temp = tempfile::tempdir().expect("tempdir");
    write(&temp, "note.txt", b"\xEF\xBB\xBFone\r\ntwo\r\n");
    let tools = dispatcher(&temp);

    let result = tools.run(&edit_call("note.txt", "two", "three"));
    assert!(result.ok, "{}", result.output);
    assert_eq!(read(&temp, "note.txt"), b"\xEF\xBB\xBFone\r\nthree\r\n");
}

#[test]
fn utf16_survives_an_edit() {
    let temp = tempfile::tempdir().expect("tempdir");
    let mut original = vec![0xFF, 0xFE];
    for unit in "one\ntwo\n".encode_utf16() {
        original.extend_from_slice(&unit.to_le_bytes());
    }
    write(&temp, "note.txt", &original);
    let tools = dispatcher(&temp);

    let result = tools.run(&edit_call("note.txt", "two", "three"));
    assert!(result.ok, "{}", result.output);
    let mut expected = vec![0xFF, 0xFE];
    for unit in "one\nthree\n".encode_utf16() {
        expected.extend_from_slice(&unit.to_le_bytes());
    }
    assert_eq!(read(&temp, "note.txt"), expected);
}

#[test]
fn protected_paths_are_denied_before_execution() {
    let temp = tempfile::tempdir().expect("tempdir");
    write(&temp, ".env", b"SECRET=value\n");
    let tools = dispatcher(&temp);

    let result = tools.run(&edit_call(".env", "SECRET=value", "SECRET=other"));
    assert!(!result.ok);
    let failure = result.failure.expect("failure");
    assert_eq!(failure.code, ToolErrorCode::Denied);
    assert!(failure.message.contains("protected by engine policy"));
    assert_eq!(read(&temp, ".env"), b"SECRET=value\n");
}

#[test]
fn a_write_outside_the_workspace_is_denied() {
    let temp = tempfile::tempdir().expect("tempdir");
    let tools = dispatcher(&temp);
    let result = tools.run(&edit_call("../outside.txt", "a", "b"));
    assert!(!result.ok);
    let failure = result.failure.expect("failure");
    assert_eq!(failure.code, ToolErrorCode::Denied);
    assert!(failure.remedy.contains("Write inside"));
}

#[test]
fn a_misplaced_path_is_answered_with_the_right_one_and_changes_nothing() {
    let temp = tempfile::tempdir().expect("tempdir");
    write(&temp, "src/core/mod.rs", b"a\n");
    let tools = dispatcher(&temp);
    let elsewhere = tempfile::tempdir().expect("elsewhere");
    let wrong = elsewhere.path().join("project/src/core/mod.rs");
    let result = tools.run(&edit_call(&wrong.to_string_lossy(), "a", "b"));
    let failure = result.failure.expect("failure");
    assert_eq!(failure.code, ToolErrorCode::InvalidArguments);
    assert!(
        failure.remedy.contains("Use `src/core/mod.rs`"),
        "{failure:?}"
    );
    assert_eq!(read(&temp, "src/core/mod.rs"), b"a\n");
}

#[test]
fn an_edit_through_a_symlink_updates_the_target_and_keeps_the_link() {
    let temp = tempfile::tempdir().expect("tempdir");
    let target = temp.path().join("target.txt");
    let link = temp.path().join("link.txt");
    if let Err(error) = std::fs::write(&target, b"old\n") {
        panic!("write target: {error}");
    }
    if !try_symlink(&target, &link) {
        // Creating a symlink needs developer mode or elevation on Windows.
        return;
    }
    let tools = dispatcher(&temp);
    let result = tools.run(&edit_call("link.txt", "old", "new"));
    assert!(result.ok, "{}", result.output);
    let metadata = match std::fs::symlink_metadata(&link) {
        Ok(metadata) => metadata,
        Err(error) => panic!("link metadata: {error}"),
    };
    assert!(metadata.file_type().is_symlink(), "the link was replaced");
    assert_eq!(std::fs::read(&target).expect("target"), b"new\n");
}

#[test]
fn an_empty_old_string_on_an_existing_file_is_refused_and_it_is_untouched() {
    let temp = tempfile::tempdir().expect("tempdir");
    write(&temp, "a.txt", b"one\n");
    let tools = dispatcher(&temp);
    let result = tools.run(&edit_call("a.txt", "", "x"));
    assert!(!result.ok);
    let failure = result.failure.expect("failure");
    assert_eq!(failure.code, ToolErrorCode::InvalidArguments);
    assert!(
        failure
            .message
            .contains("old_string is empty and the file already exists")
    );
    assert_eq!(read(&temp, "a.txt"), b"one\n");
}

#[test]
fn an_empty_old_string_creates_a_missing_file_with_its_folders() {
    let temp = tempfile::tempdir().expect("tempdir");
    let tools = dispatcher(&temp);
    let result = tools.run(&edit_call("notes/new.txt", "", "feature on\n"));
    assert!(result.ok, "{}", result.output);
    assert!(result.output.starts_with("created "), "{}", result.output);
    assert_eq!(read(&temp, "notes/new.txt"), b"feature on\n");
}

#[test]
fn a_missing_file_is_reported_as_not_found() {
    let temp = tempfile::tempdir().expect("tempdir");
    let tools = dispatcher(&temp);
    let result = tools.run(&edit_call("missing.txt", "a", "b"));
    assert!(!result.ok);
    let failure = result.failure.expect("failure");
    assert_eq!(failure.code, ToolErrorCode::NotFound);
    assert!(failure.remedy.contains("apply_patch"));
}

#[test]
fn editing_a_directory_is_a_not_a_file_error() {
    let temp = tempfile::tempdir().expect("tempdir");
    if let Err(error) = std::fs::create_dir(temp.path().join("dir")) {
        panic!("mkdir: {error}");
    }
    let tools = dispatcher(&temp);
    let result = tools.run(&edit_call("dir", "a", "b"));
    assert!(!result.ok);
    let failure = result.failure.expect("failure");
    assert_eq!(failure.code, ToolErrorCode::NotAFile);
}

#[test]
fn an_edit_does_not_follow_a_link_that_escapes_the_workspace() {
    let temp = tempfile::tempdir().expect("tempdir");
    let outside = tempfile::tempdir().expect("outside");
    let outside_file = outside.path().join("secret.txt");
    if let Err(error) = std::fs::write(&outside_file, b"secret\n") {
        panic!("write outside: {error}");
    }
    let link = temp.path().join("escape.txt");
    if !try_symlink(&outside_file, &link) {
        return;
    }
    let tools = dispatcher(&temp);
    let result = tools.run(&edit_call("escape.txt", "secret", "changed"));
    assert!(!result.ok);
    let failure = result.failure.expect("failure");
    assert_eq!(failure.code, ToolErrorCode::Denied);
    assert_eq!(std::fs::read(&outside_file).expect("outside"), b"secret\n");
}

#[test]
fn the_catalog_marks_edit_as_a_write_tool() {
    let spec = ram_tools::catalog()
        .into_iter()
        .find(|spec| spec.name == "edit")
        .expect("edit spec");
    assert_eq!(spec.class, ToolClass::Write);
    assert_eq!(spec.parameters["required"][0], "path");
    assert_eq!(
        spec.parameters["properties"]["replace_all"]["type"],
        "boolean"
    );
}

#[test]
fn the_catalog_marks_apply_patch_as_a_write_tool() {
    let spec = ram_tools::catalog()
        .into_iter()
        .find(|spec| spec.name == "apply_patch")
        .expect("apply_patch spec");
    assert_eq!(spec.class, ToolClass::Write);
    assert_eq!(spec.parameters["required"][0], "patch");
}

#[test]
fn an_edit_that_changes_nothing_is_rejected() {
    let temp = tempfile::tempdir().expect("tempdir");
    write(&temp, "a.txt", b"one\n");
    let tools = dispatcher(&temp);
    let result = tools.run(&edit_call("a.txt", "one", "one"));
    assert!(!result.ok);
    let failure = result.failure.expect("failure");
    assert_eq!(failure.code, ToolErrorCode::InvalidArguments);
}

#[test]
fn the_plan_uses_an_absolute_workspace_path() {
    let temp = tempfile::tempdir().expect("tempdir");
    write(&temp, "nested/a.txt", b"one\n");
    let tools = dispatcher(&temp);
    let plan = tools
        .prepare(&edit_call("nested/../nested/a.txt", "one", "two"))
        .expect("prepare");
    assert!(plan.resources[0].path_ref().expect("path").is_absolute());
    assert_eq!(
        plan.resources[0].path_ref().expect("path"),
        dunce::canonicalize(temp.path().join("nested/a.txt")).expect("canonical")
    );
    assert!(plan.resources[0].path_ref().expect("path").is_file());
}
