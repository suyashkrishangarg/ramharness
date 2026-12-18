//! `WorktreeCreate` and `WorktreeRemove` hooks (ADR 0021): a hook makes the
//! worktree in git's place, and removes it when it is left unchanged.

use std::path::Path;

use ram_agent::hooks::Hooks;
use ram_server::worktree;
use serde_json::json;

fn git(dir: &Path, args: &[&str]) {
    let status = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .status()
        .unwrap_or_else(|err| panic!("git: {err}"));
    assert!(status.success(), "git {args:?}");
}

#[allow(clippy::expect_used)] // a test helper: a failed setup should panic
fn repo_with_hooks(hooks: serde_json::Value) -> (tempfile::TempDir, std::path::PathBuf, Hooks) {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("work");
    std::fs::create_dir_all(workspace.join(".ramharness")).expect("mkdir");
    git(&workspace, &["init", "-q"]);
    git(&workspace, &["config", "user.email", "t@example.com"]);
    git(&workspace, &["config", "user.name", "t"]);
    std::fs::write(workspace.join("a.txt"), "a\n").expect("seed");
    git(&workspace, &["add", "a.txt"]);
    git(&workspace, &["commit", "-q", "-m", "seed"]);
    std::fs::write(
        workspace.join(".ramharness/settings.json"),
        json!({ "hooks": hooks }).to_string(),
    )
    .expect("settings");
    let (hooks, notes) = Hooks::discover(&workspace, None, true);
    assert!(notes.is_empty(), "{notes:?}");
    (temp, workspace, hooks)
}

fn command(text: String) -> serde_json::Value {
    json!([{ "hooks": [{ "type": "command", "command": text }] }])
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worktree_create_hook_makes_the_worktree_and_a_remove_hook_removes_it() {
    let temp = tempfile::tempdir().expect("tempdir");
    let made = temp.path().join("by-hook");
    let shown = made.to_string_lossy().to_string();
    let (create, remove) = if cfg!(windows) {
        (
            format!("git worktree add -q -b hooked \"{shown}\" HEAD >nul 2>&1 && echo {shown}"),
            format!("git worktree remove --force \"{shown}\""),
        )
    } else {
        (
            format!(
                "git worktree add -q -b hooked '{shown}' HEAD >/dev/null 2>&1 && echo '{shown}'"
            ),
            format!("git worktree remove --force '{shown}'"),
        )
    };
    let (_repo, workspace, hooks) = repo_with_hooks(json!({
        "WorktreeCreate": command(create),
        "WorktreeRemove": command(remove),
    }));
    let parent = workspace.join("../sessions/worktrees");
    let tree = worktree::create_with_hooks(&hooks, workspace.clone(), parent.clone(), "t1".into())
        .await
        .expect("the hook made a worktree");
    assert_eq!(tree.path, made);
    assert_eq!(tree.workspace, made);
    assert!(
        made.join("a.txt").exists(),
        "the hook's worktree holds the repo"
    );
    assert!(!parent.join("t1").exists(), "git made its own worktree too");

    let note = tree.finish_with_hooks(&hooks).await;
    assert_eq!(
        note,
        "worktree removed by the WorktreeRemove hook: no changes"
    );
    assert!(!made.exists(), "the WorktreeRemove hook did not run");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failing_worktree_create_hook_fails_the_creation() {
    let (_repo, workspace, hooks) = repo_with_hooks(json!({
        "WorktreeCreate": command(if cfg!(windows) {
            "echo no room 1>&2 & exit /b 1".to_string()
        } else {
            "echo no room >&2; exit 1".to_string()
        }),
    }));
    let parent = workspace.join("../sessions/worktrees");
    let err = worktree::create_with_hooks(&hooks, workspace, parent.clone(), "t2".into())
        .await
        .expect_err("a failed hook must fail the creation");
    assert!(err.contains("WorktreeCreate hook failed"), "{err}");
    assert!(err.contains("no room"), "{err}");
    assert!(!parent.join("t2").exists(), "git made the worktree anyway");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_remove_hook_hears_about_gits_own_removal() {
    let temp = tempfile::tempdir().expect("tempdir");
    let heard = temp.path().join("heard.json");
    let shown = heard.to_string_lossy().to_string();
    let (_repo, workspace, hooks) = repo_with_hooks(json!({
        "WorktreeRemove": command(if cfg!(windows) {
            format!("more > \"{shown}\"")
        } else {
            format!("cat > '{shown}'")
        }),
    }));
    let parent = workspace.join("../sessions/worktrees");
    let tree = worktree::create_with_hooks(&hooks, workspace, parent.clone(), "t3".into())
        .await
        .expect("git made the worktree");
    assert_eq!(tree.branch, "ramharness/t3");
    let note = tree.finish_with_hooks(&hooks).await;
    assert_eq!(note, "worktree removed: no changes");
    assert!(!parent.join("t3").exists());
    let input: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&heard).expect("the hook ran"))
            .expect("the hook's input is JSON");
    assert_eq!(input["hook_event_name"], "WorktreeRemove");
    assert!(
        input["worktree_path"]
            .as_str()
            .is_some_and(|path| path.ends_with("t3")),
        "{input}"
    );
}
