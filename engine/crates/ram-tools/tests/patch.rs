//! End-to-end `apply_patch` tests through the dispatcher.
//!
//! The acceptance criteria are all-or-nothing application, preserved encoding
//! and line endings, and the same path policy as the single-file edit tool.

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

fn patch_call(patch: &str) -> ToolCall {
    ToolCall::new("c1", "apply_patch", json!({ "patch": patch }))
}

#[test]
fn a_patch_can_add_update_delete_and_move() {
    let temp = tempfile::tempdir().expect("tempdir");
    write(&temp, "update.txt", b"old\n");
    write(&temp, "delete.txt", b"gone\n");
    write(&temp, "move.txt", b"content\n");
    let tools = dispatcher(&temp);

    let patch = "*** Begin Patch\n\
                 *** Add File: added.txt\n\
                 +new\n\
                 *** Update File: update.txt\n\
                 @@\n\
                 -old\n\
                 +changed\n\
                 *** Delete File: delete.txt\n\
                 *** Update File: move.txt\n\
                 *** Move to: moved.txt\n\
                 @@\n\
                 -content\n\
                 +moved content\n\
                 *** End Patch";
    let plan = tools.prepare(&patch_call(patch)).expect("prepare");
    assert_eq!(plan.class, ToolClass::Write);
    assert_eq!(plan.resources.len(), 5);
    assert!(
        plan.resources
            .iter()
            .all(|resource| resource.access() == ResourceAccess::Write)
    );

    let result = tools.execute(plan);
    assert!(result.ok, "{}", result.output);
    assert!(result.output.contains("5 change(s)"), "{}", result.output);
    assert_eq!(read(&temp, "added.txt"), b"new\n");
    assert_eq!(read(&temp, "update.txt"), b"changed\n");
    assert!(!temp.path().join("delete.txt").exists());
    assert!(!temp.path().join("move.txt").exists());
    assert_eq!(read(&temp, "moved.txt"), b"moved content\n");
}

#[test]
fn a_bad_hunk_leaves_every_file_unchanged() {
    let temp = tempfile::tempdir().expect("tempdir");
    write(&temp, "first.txt", b"one\n");
    write(&temp, "second.txt", b"two\n");
    let tools = dispatcher(&temp);

    let patch = "*** Begin Patch\n\
                 *** Update File: first.txt\n\
                 @@\n\
                 -one\n\
                 +ONE\n\
                 *** Update File: second.txt\n\
                 @@\n\
                 -missing\n\
                 +TWO\n\
                 *** End Patch";
    let result = tools.run(&patch_call(patch));
    assert!(!result.ok);
    let failure = result.failure.expect("failure");
    assert_eq!(failure.code, ToolErrorCode::NoMatch);
    assert_eq!(read(&temp, "first.txt"), b"one\n");
    assert_eq!(read(&temp, "second.txt"), b"two\n");
}

#[test]
fn duplicate_paths_after_normalization_are_rejected_before_execution() {
    let temp = tempfile::tempdir().expect("tempdir");
    write(&temp, "a.txt", b"one\n");
    let tools = dispatcher(&temp);

    let patch = "*** Begin Patch\n\
                 *** Update File: a.txt\n\
                 @@\n\
                 -one\n\
                 +two\n\
                 *** Update File: ./a.txt\n\
                 @@\n\
                 -two\n\
                 +three\n\
                 *** End Patch";
    let result = tools.run(&patch_call(patch));
    assert!(!result.ok);
    let failure = result.failure.expect("failure");
    assert_eq!(failure.code, ToolErrorCode::PatchFailed);
    assert!(failure.message.contains("more than once"));
    assert_eq!(read(&temp, "a.txt"), b"one\n");
}

#[test]
fn a_duplicate_textual_path_is_rejected_by_the_parser() {
    let temp = tempfile::tempdir().expect("tempdir");
    let tools = dispatcher(&temp);
    let patch = "*** Begin Patch\n\
                 *** Add File: a.txt\n\
                 +one\n\
                 *** Delete File: a.txt\n\
                 *** End Patch";
    let result = tools.run(&patch_call(patch));
    assert!(!result.ok);
    let failure = result.failure.expect("failure");
    assert_eq!(failure.code, ToolErrorCode::PatchFailed);
}

#[test]
fn an_update_preserves_crlf_and_bom() {
    let temp = tempfile::tempdir().expect("tempdir");
    write(&temp, "note.txt", b"\xEF\xBB\xBFone\r\ntwo\r\n");
    let tools = dispatcher(&temp);

    let patch = "*** Begin Patch\n\
                 *** Update File: note.txt\n\
                 @@\n\
                 -two\n\
                 +three\n\
                 *** End Patch";
    let result = tools.run(&patch_call(patch));
    assert!(result.ok, "{}", result.output);
    assert_eq!(read(&temp, "note.txt"), b"\xEF\xBB\xBFone\r\nthree\r\n");
}

#[test]
fn an_update_preserves_utf16() {
    let temp = tempfile::tempdir().expect("tempdir");
    let mut original = vec![0xFF, 0xFE];
    for unit in "one\ntwo\n".encode_utf16() {
        original.extend_from_slice(&unit.to_le_bytes());
    }
    write(&temp, "note.txt", &original);
    let tools = dispatcher(&temp);

    let patch = "*** Begin Patch\n\
                 *** Update File: note.txt\n\
                 @@\n\
                 -two\n\
                 +three\n\
                 *** End Patch";
    let result = tools.run(&patch_call(patch));
    assert!(result.ok, "{}", result.output);
    let mut expected = vec![0xFF, 0xFE];
    for unit in "one\nthree\n".encode_utf16() {
        expected.extend_from_slice(&unit.to_le_bytes());
    }
    assert_eq!(read(&temp, "note.txt"), expected);
}

#[test]
fn a_patch_cannot_add_a_protected_file() {
    let temp = tempfile::tempdir().expect("tempdir");
    let tools = dispatcher(&temp);
    let patch = "*** Begin Patch\n\
                 *** Add File: .env\n\
                 +SECRET=value\n\
                 *** End Patch";
    let result = tools.run(&patch_call(patch));
    assert!(!result.ok);
    let failure = result.failure.expect("failure");
    assert_eq!(failure.code, ToolErrorCode::Denied);
    assert!(failure.message.contains("protected by engine policy"));
    assert!(!temp.path().join(".env").exists());
}

#[test]
fn a_patch_cannot_write_outside_the_workspace() {
    let temp = tempfile::tempdir().expect("tempdir");
    let tools = dispatcher(&temp);
    let patch = "*** Begin Patch\n\
                 *** Add File: ../outside.txt\n\
                 +nope\n\
                 *** End Patch";
    let result = tools.run(&patch_call(patch));
    assert!(!result.ok);
    let failure = result.failure.expect("failure");
    assert_eq!(failure.code, ToolErrorCode::Denied);
}

#[test]
fn adding_an_existing_file_is_rejected_and_leaves_it_unchanged() {
    let temp = tempfile::tempdir().expect("tempdir");
    write(&temp, "a.txt", b"original\n");
    let tools = dispatcher(&temp);
    let patch = "*** Begin Patch\n\
                 *** Add File: a.txt\n\
                 +replacement\n\
                 *** End Patch";
    let result = tools.run(&patch_call(patch));
    assert!(!result.ok);
    let failure = result.failure.expect("failure");
    assert_eq!(failure.code, ToolErrorCode::InvalidArguments);
    assert_eq!(read(&temp, "a.txt"), b"original\n");
}

#[test]
fn deleting_a_missing_file_is_not_found() {
    let temp = tempfile::tempdir().expect("tempdir");
    let tools = dispatcher(&temp);
    let patch = "*** Begin Patch\n\
                 *** Delete File: missing.txt\n\
                 *** End Patch";
    let result = tools.run(&patch_call(patch));
    assert!(!result.ok);
    let failure = result.failure.expect("failure");
    assert_eq!(failure.code, ToolErrorCode::NotFound);
}

#[test]
fn a_move_creates_the_target_directory() {
    let temp = tempfile::tempdir().expect("tempdir");
    write(&temp, "a.txt", b"one\n");
    let tools = dispatcher(&temp);
    let patch = "*** Begin Patch\n\
                 *** Update File: a.txt\n\
                 *** Move to: nested/b.txt\n\
                 @@\n\
                 -one\n\
                 +two\n\
                 *** End Patch";
    let result = tools.run(&patch_call(patch));
    assert!(result.ok, "{}", result.output);
    assert!(!temp.path().join("a.txt").exists());
    assert_eq!(read(&temp, "nested/b.txt"), b"two\n");
}

#[test]
fn a_move_to_an_existing_target_is_rejected() {
    let temp = tempfile::tempdir().expect("tempdir");
    write(&temp, "a.txt", b"one\n");
    write(&temp, "b.txt", b"two\n");
    let tools = dispatcher(&temp);
    let patch = "*** Begin Patch\n\
                 *** Update File: a.txt\n\
                 *** Move to: b.txt\n\
                 @@\n\
                 -one\n\
                 +changed\n\
                 *** End Patch";
    let result = tools.run(&patch_call(patch));
    assert!(!result.ok);
    let failure = result.failure.expect("failure");
    assert_eq!(failure.code, ToolErrorCode::InvalidArguments);
    assert!(failure.message.contains("already exists"));
    assert_eq!(read(&temp, "a.txt"), b"one\n");
    assert_eq!(read(&temp, "b.txt"), b"two\n");
}

#[test]
fn an_empty_patch_is_rejected() {
    let temp = tempfile::tempdir().expect("tempdir");
    let tools = dispatcher(&temp);
    let result = tools.run(&patch_call("   "));
    assert!(!result.ok);
    let failure = result.failure.expect("failure");
    assert_eq!(failure.code, ToolErrorCode::InvalidArguments);
    assert!(failure.message.contains("patch is empty"));
}

#[test]
fn a_missing_end_marker_is_a_parse_error() {
    let temp = tempfile::tempdir().expect("tempdir");
    let tools = dispatcher(&temp);
    let patch = "*** Begin Patch\n*** Add File: a.txt\n+one\n";
    let result = tools.run(&patch_call(patch));
    assert!(!result.ok);
    let failure = result.failure.expect("failure");
    assert_eq!(failure.code, ToolErrorCode::PatchFailed);
    assert!(failure.message.contains("*** End Patch"));
    assert!(!temp.path().join("a.txt").exists());
}

#[test]
fn a_hunk_without_a_prefix_is_a_parse_error() {
    let temp = tempfile::tempdir().expect("tempdir");
    write(&temp, "a.txt", b"one\n");
    let tools = dispatcher(&temp);
    let patch = "*** Begin Patch\n\
                 *** Update File: a.txt\n\
                 @@\n\
                 one\n\
                 *** End Patch";
    let result = tools.run(&patch_call(patch));
    assert!(!result.ok);
    let failure = result.failure.expect("failure");
    assert_eq!(failure.code, ToolErrorCode::PatchFailed);
    assert!(failure.message.contains("unexpected hunk line"));
}

#[test]
fn the_end_of_file_marker_is_not_a_section_marker() {
    let temp = tempfile::tempdir().expect("tempdir");
    write(&temp, "a.txt", b"one\ntwo\n");
    let tools = dispatcher(&temp);
    let patch = "*** Begin Patch\n\
                 *** Update File: a.txt\n\
                 @@\n\
                 -two\n\
                 +three\n\
                 *** End of File\n\
                 *** End Patch";
    let result = tools.run(&patch_call(patch));
    assert!(result.ok, "{}", result.output);
    assert_eq!(read(&temp, "a.txt"), b"one\nthree\n");
}

/// Creates a file symlink, returning false when the platform refuses it.
///
/// Windows needs developer mode or elevation; the tests skip instead of
/// failing on a machine that cannot create symlinks at all.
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

#[test]
fn deleting_a_symlink_is_refused_and_keeps_the_target() {
    let temp = tempfile::tempdir().expect("tempdir");
    write(&temp, "target.txt", b"keep me\n");
    let target = temp.path().join("target.txt");
    let link = temp.path().join("link.txt");
    if !try_symlink(&target, &link) {
        return;
    }
    let tools = dispatcher(&temp);

    let patch = "*** Begin Patch\n\
                 *** Delete File: link.txt\n\
                 *** End Patch";
    let result = tools.run(&patch_call(patch));
    assert!(!result.ok);
    let failure = result.failure.expect("failure");
    assert_eq!(failure.code, ToolErrorCode::Unsupported);
    assert!(failure.message.contains("symlink"), "{}", failure.message);
    assert_eq!(read(&temp, "target.txt"), b"keep me\n");
    let metadata = match std::fs::symlink_metadata(&link) {
        Ok(metadata) => metadata,
        Err(error) => panic!("link metadata: {error}"),
    };
    assert!(metadata.file_type().is_symlink(), "the link was removed");
}

#[test]
fn moving_a_symlink_is_refused_and_keeps_the_target() {
    let temp = tempfile::tempdir().expect("tempdir");
    write(&temp, "target.txt", b"keep me\n");
    let target = temp.path().join("target.txt");
    let link = temp.path().join("link.txt");
    if !try_symlink(&target, &link) {
        return;
    }
    let tools = dispatcher(&temp);

    let patch = "*** Begin Patch\n\
                 *** Update File: link.txt\n\
                 *** Move to: moved.txt\n\
                 @@\n\
                 -keep me\n\
                 +changed\n\
                 *** End Patch";
    let result = tools.run(&patch_call(patch));
    assert!(!result.ok);
    let failure = result.failure.expect("failure");
    assert_eq!(failure.code, ToolErrorCode::Unsupported);
    assert!(failure.message.contains("symlink"), "{}", failure.message);
    assert_eq!(read(&temp, "target.txt"), b"keep me\n");
    assert!(!temp.path().join("moved.txt").exists());
    let metadata = match std::fs::symlink_metadata(&link) {
        Ok(metadata) => metadata,
        Err(error) => panic!("link metadata: {error}"),
    };
    assert!(metadata.file_type().is_symlink(), "the link was removed");
}

#[test]
fn adding_over_a_dangling_symlink_is_refused() {
    let temp = tempfile::tempdir().expect("tempdir");
    let missing = temp.path().join("missing.txt");
    let link = temp.path().join("link.txt");
    if !try_symlink(&missing, &link) {
        return;
    }
    let tools = dispatcher(&temp);

    let patch = "*** Begin Patch\n\
                 *** Add File: link.txt\n\
                 +contents\n\
                 *** End Patch";
    let result = tools.run(&patch_call(patch));
    assert!(!result.ok);
    let failure = result.failure.expect("failure");
    assert_eq!(failure.code, ToolErrorCode::InvalidArguments);
    assert!(failure.message.contains("already exists"));
    let metadata = match std::fs::symlink_metadata(&link) {
        Ok(metadata) => metadata,
        Err(error) => panic!("link metadata: {error}"),
    };
    assert!(
        metadata.file_type().is_symlink(),
        "the dangling link was replaced"
    );
    assert!(!missing.exists());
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
