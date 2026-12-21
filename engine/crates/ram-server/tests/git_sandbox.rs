//! Git through the real sandbox (MXC on Windows): it can read its config and
//! commit, but it cannot change `.git/config`. In a linked worktree the same
//! holds for the shared git folder (ADR 0023).
//!
//! On a host without an OS sandbox the dispatcher runs unconfined; the
//! git-works half still runs, the write-refused half is skipped.

use std::path::Path;

use ram_sandbox::CancelToken;
use ram_server::provider::agent_dispatcher;
use ram_tools::ToolCall;
use ram_tools::scheduler;
use ram_tools::scheduler::ScheduleOptions;

fn git(dir: &Path, args: &[&str]) {
    let status = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .status()
        .unwrap_or_else(|err| panic!("git: {err}"));
    assert!(status.success(), "git {args:?}");
}

/// Git cannot run in the sandbox where Windows closes the null device to it.
fn null_device_closed() -> bool {
    let closed = ram_sandbox::null_device_open_to_sandbox() == Some(false);
    if closed {
        eprintln!("skipping: this Windows build closes the null device to sandboxed programs");
    }
    closed
}

/// Runs one shell command in `workspace` through the session's dispatcher.
fn shell(workspace: &Path, command: &str) -> (bool, String, bool) {
    shell_with(workspace, None, command)
}

/// [`shell`] with the sandbox profile kept under `sandbox_root`.
fn shell_with(
    workspace: &Path,
    sandbox_root: Option<&Path>,
    command: &str,
) -> (bool, String, bool) {
    let (dispatcher, shells) = agent_dispatcher(workspace, false, sandbox_root)
        .unwrap_or_else(|err| panic!("dispatcher: {err}"));
    // The commands are PowerShell on Windows and POSIX sh elsewhere. A pwsh
    // on a Unix PATH also lives outside the sandbox's system folders
    // (/opt/microsoft, /usr/local), so Unix uses bash.
    let tool = if cfg!(windows) && shells.shell_for("pwsh").is_some() {
        "pwsh"
    } else {
        "bash"
    };
    let call = ToolCall::new(
        "c1".to_string(),
        tool.to_string(),
        serde_json::json!({ "command": command }),
    );
    let plan = dispatcher
        .prepare(&call)
        .unwrap_or_else(|err| panic!("plan: {}", err.render()));
    let outcome = scheduler::run(
        &dispatcher,
        vec![plan],
        ScheduleOptions::default(),
        &CancelToken::new(),
    );
    let result = outcome
        .results
        .into_iter()
        .next()
        .unwrap_or_else(|| panic!("no result"));
    (result.ok, result.output, dispatcher.backend_name() == "mxc")
}

fn repo(path: &Path) {
    std::fs::create_dir_all(path).unwrap_or_else(|err| panic!("repo: {err}"));
    git(path, &["init", "-q"]);
    git(path, &["config", "user.email", "t@example.com"]);
    git(path, &["config", "user.name", "t"]);
    std::fs::write(path.join("a.txt"), "a\n").unwrap_or_else(|err| panic!("seed: {err}"));
    git(path, &["add", "."]);
    git(path, &["commit", "-q", "-m", "seed"]);
}

const COMMIT: &str = "git add b.txt; git commit -q -m add-b; git log --oneline -1";

fn config_write() -> &'static str {
    if cfg!(windows) {
        "try { Add-Content -Path $env:GIT_CONFIG_FILE -Value '[x]' -ErrorAction Stop; 'CONFIG WRITTEN' } catch { 'CONFIG REFUSED' }"
    } else {
        "if echo '[x]' >> \"$GIT_CONFIG_FILE\" 2>/dev/null; then echo CONFIG WRITTEN; else echo CONFIG REFUSED; fi"
    }
}

fn check(workspace: &Path, config: &Path) {
    std::fs::write(workspace.join("b.txt"), "b\n").unwrap_or_else(|err| panic!("b: {err}"));
    let (ok, output, sandboxed) = shell(workspace, COMMIT);
    assert!(ok, "{output}");
    assert!(output.contains("add-b"), "{output}");
    if sandboxed {
        let command = config_write().replace(
            if cfg!(windows) {
                "$env:GIT_CONFIG_FILE"
            } else {
                "$GIT_CONFIG_FILE"
            },
            &format!("'{}'", config.display()),
        );
        let (_, output, _) = shell(workspace, &command);
        assert!(output.contains("CONFIG REFUSED"), "{output}");
        let text = std::fs::read_to_string(config).unwrap_or_else(|err| panic!("config: {err}"));
        assert!(!text.contains("[x]"), "config changed: {text}");
    }
}

#[test]
fn git_commits_in_a_repository_but_cannot_change_its_config() {
    if null_device_closed() {
        return;
    }
    let temp = tempfile::tempdir().expect("tempdir");
    let repo_dir = temp.path().join("repo");
    repo(&repo_dir);
    check(&repo_dir, &repo_dir.join(".git/config"));
}

#[test]
fn git_commits_in_a_linked_worktree_but_cannot_change_the_shared_config() {
    if null_device_closed() {
        return;
    }
    let temp = tempfile::tempdir().expect("tempdir");
    let repo_dir = temp.path().join("repo");
    repo(&repo_dir);
    let tree = temp.path().join("tree");
    git(
        &repo_dir,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "side",
            &tree.to_string_lossy(),
        ],
    );
    check(&tree, &repo_dir.join(".git/config"));
}

/// With a sandbox root, the command's home, temp and app-data folders sit
/// outside the workspace: git still commits, a temp file lands in the
/// profile, and the repository gains nothing but what the command wrote.
#[test]
fn a_sandbox_profile_keeps_home_and_temp_out_of_the_workspace() {
    if null_device_closed() {
        return;
    }
    let temp = tempfile::tempdir().expect("tempdir");
    let repo_dir = temp.path().join("repo");
    repo(&repo_dir);
    let sandbox_root = temp.path().join("state").join("sandbox");
    std::fs::write(repo_dir.join("b.txt"), "b\n").unwrap_or_else(|err| panic!("b: {err}"));
    let command = if cfg!(windows) {
        "Set-Content -Path (Join-Path $env:TEMP 'probe.txt') -Value probe; \"temp=$env:TEMP\"; git add b.txt; git commit -q -m add-b; git log --oneline -1"
    } else {
        "echo probe > \"$TMPDIR/probe.txt\"; git add b.txt; git commit -q -m add-b; git log --oneline -1"
    };
    let (ok, output, _) = shell_with(&repo_dir, Some(&sandbox_root), command);
    assert!(ok, "{output}");
    assert!(output.contains("add-b"), "{output}");

    let mut entries: Vec<String> = std::fs::read_dir(&repo_dir)
        .unwrap_or_else(|err| panic!("list: {err}"))
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    entries.sort();
    assert_eq!(
        entries,
        [".git", "a.txt", "b.txt"],
        "the workspace gained files"
    );

    let profiles: Vec<_> = std::fs::read_dir(&sandbox_root)
        .unwrap_or_else(|err| panic!("profiles: {err}"))
        .map(|entry| entry.expect("entry").path())
        .collect();
    assert_eq!(profiles.len(), 1, "{profiles:?}");
    assert!(
        contains_file(&profiles[0], "probe.txt"),
        "the temp file is in the profile: {output}"
    );
}

fn contains_file(dir: &Path, name: &str) -> bool {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .any(|entry| {
            let path = entry.path();
            if path.is_dir() {
                contains_file(&path, name)
            } else {
                entry.file_name() == name
            }
        })
}
