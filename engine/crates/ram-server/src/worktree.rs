//! Git worktrees that isolate an agent's changes (ADR 0023).
//!
//! A worktree is made from the repository's `HEAD` on a new branch
//! `ramharness/<name>`, in a folder outside the workspace. Uncommitted changes
//! in the workspace are not in it. When the agent is done, a worktree with no
//! changes and no new commits is removed with its branch; one with changes is
//! kept, and its path and branch are reported.
//!
//! A `WorktreeCreate` hook replaces git: it gets the name and prints the
//! folder it made. Such a folder is removed only by a `WorktreeRemove` hook,
//! which also hears about git's own removals (ADR 0021).

use std::path::Path;
use std::path::PathBuf;
use std::process::Command;

use ram_agent::hooks::HookEvent;
use ram_agent::hooks::Hooks;
use serde_json::json;

/// A worktree made for one agent.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Worktree {
    /// The worktree's root.
    pub path: PathBuf,
    /// Where the agent works: the worktree's copy of the workspace, which is
    /// the root unless the workspace is a folder inside the repository.
    pub workspace: PathBuf,
    pub branch: String,
    repo: PathBuf,
    base: String,
    /// Made by a `WorktreeCreate` hook, not by git.
    by_hook: bool,
}

fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .map_err(|err| format!("git did not start: {err}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    } else {
        Err(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

/// Makes a worktree for `workspace`'s repository in `parent/<name>`.
pub fn create(workspace: &Path, parent: &Path, name: &str) -> Result<Worktree, String> {
    let top = git(workspace, &["rev-parse", "--show-toplevel"])
        .map_err(|_| "the workspace is not inside a git repository".to_string())?;
    let repo = PathBuf::from(top);
    let base = git(&repo, &["rev-parse", "HEAD"])
        .map_err(|_| "the repository has no commit to start a worktree from".to_string())?;
    std::fs::create_dir_all(parent).map_err(|err| format!("{}: {err}", parent.display()))?;
    let path = parent.join(name);
    let branch = format!("ramharness/{name}");
    git(
        &repo,
        &[
            "worktree",
            "add",
            "-b",
            &branch,
            &path.to_string_lossy(),
            &base,
        ],
    )?;
    let relative = dunce_relative(workspace, &repo);
    let workspace = match relative {
        Some(relative) if !relative.as_os_str().is_empty() => path.join(relative),
        _ => path.clone(),
    };
    Ok(Worktree {
        path,
        workspace,
        branch,
        repo,
        base,
        by_hook: false,
    })
}

/// Makes a worktree as [`create`] does, unless a `WorktreeCreate` hook
/// makes it: then the hook's last line of output names the folder.
pub async fn create_with_hooks(
    hooks: &Hooks,
    workspace: PathBuf,
    parent: PathBuf,
    name: String,
) -> Result<Worktree, String> {
    if !hooks.has(HookEvent::WorktreeCreate, None) {
        return tokio::task::spawn_blocking(move || create(&workspace, &parent, &name))
            .await
            .map_err(|err| err.to_string())?;
    }
    let outcome = hooks
        .run(HookEvent::WorktreeCreate, None, json!({ "name": name }))
        .await;
    if let Some(reason) = outcome.blocked {
        return Err(format!("the WorktreeCreate hook failed: {reason}"));
    }
    let printed = outcome
        .context
        .last()
        .and_then(|text| {
            text.lines()
                .rev()
                .map(str::trim)
                .find(|line| !line.is_empty())
        })
        .ok_or("the WorktreeCreate hook printed no path")?;
    let path = PathBuf::from(printed);
    if !path.is_absolute() || !path.is_dir() {
        return Err(format!(
            "the WorktreeCreate hook printed {printed:?}, which is not an existing absolute folder"
        ));
    }
    let base = git(&path, &["rev-parse", "HEAD"]).unwrap_or_default();
    Ok(Worktree {
        workspace: path.clone(),
        repo: path.clone(),
        path,
        branch: String::new(),
        base,
        by_hook: true,
    })
}

/// `workspace` relative to `repo`, comparing canonical paths.
fn dunce_relative(workspace: &Path, repo: &Path) -> Option<PathBuf> {
    let clean = |path: &Path| {
        let path = path.canonicalize().ok()?;
        let text = path.to_string_lossy().into_owned();
        Some(PathBuf::from(
            text.strip_prefix(r"\\?\")
                .map(str::to_string)
                .unwrap_or(text),
        ))
    };
    let workspace = clean(workspace)?;
    let repo = clean(repo)?;
    workspace.strip_prefix(&repo).ok().map(Path::to_path_buf)
}

impl Worktree {
    /// Whether the agent changed anything: uncommitted files or new commits.
    pub fn changed(&self) -> bool {
        let dirty = git(&self.path, &["status", "--porcelain"]).map_or(true, |s| !s.is_empty());
        let moved = git(&self.path, &["rev-parse", "HEAD"]).map_or(true, |head| head != self.base);
        dirty || moved
    }

    /// Whether a `WorktreeCreate` hook made it.
    pub fn by_hook(&self) -> bool {
        self.by_hook
    }

    /// What changed since it was made: `git status --short` and the new
    /// commits, one per line; empty when nothing did.
    pub fn changes(&self) -> String {
        let mut lines = Vec::new();
        if let Ok(status) = git(&self.path, &["status", "--short"]) {
            lines.extend(status.lines().map(str::to_string));
        }
        if !self.base.is_empty()
            && let Ok(log) = git(
                &self.path,
                &["log", "--oneline", &format!("{}..HEAD", self.base)],
            )
        {
            lines.extend(log.lines().map(|line| format!("commit {line}")));
        }
        lines.join("\n")
    }

    /// Removes a worktree git made, and its branch, changes and all.
    pub fn remove(&self) -> Result<(), String> {
        let removed = git(
            &self.repo,
            &[
                "worktree",
                "remove",
                "--force",
                &self.path.to_string_lossy(),
            ],
        );
        if let Err(err) = removed {
            // Git may have emptied and unregistered it, then failed on the
            // folder itself (Windows, while a handle is open): finish.
            if self.path.exists() {
                std::fs::remove_dir_all(&self.path)
                    .map_err(|io| format!("{err}; then {}: {io}", self.path.display()))?;
            }
            let _ = git(&self.repo, &["worktree", "prune"]);
        }
        git(&self.repo, &["branch", "-D", &self.branch]).map(|_| ())
    }

    /// Removes an unchanged worktree and its branch, or keeps a changed one.
    /// Returns one line for the user or the parent agent.
    pub fn finish(self) -> String {
        if self.changed() {
            if self.by_hook {
                return format!(
                    "worktree kept with changes: {}. Review and merge it.",
                    self.path.display()
                );
            }
            return format!(
                "worktree kept with changes: {} (branch {}). Review and merge it, or remove it with `git worktree remove`.",
                self.path.display(),
                self.branch
            );
        }
        if self.by_hook {
            return format!(
                "worktree had no changes but was kept: {} (a WorktreeCreate hook made it, and no WorktreeRemove hook removes it)",
                self.path.display()
            );
        }
        let removed = git(
            &self.repo,
            &[
                "worktree",
                "remove",
                "--force",
                &self.path.to_string_lossy(),
            ],
        )
        .and_then(|_| git(&self.repo, &["branch", "-D", &self.branch]));
        match removed {
            Ok(_) => "worktree removed: no changes".to_string(),
            Err(err) => format!(
                "worktree had no changes but was not removed ({err}): {}",
                self.path.display()
            ),
        }
    }
}

impl Worktree {
    /// [`Self::finish`], with `WorktreeRemove` hooks: they remove an
    /// unchanged worktree a hook made, and hear about git's removals.
    pub async fn finish_with_hooks(self, hooks: &Hooks) -> String {
        let removes = hooks.has(HookEvent::WorktreeRemove, None);
        let path = self.path.clone();
        if removes && self.by_hook {
            let tree = self.clone();
            let changed = tokio::task::spawn_blocking(move || tree.changed())
                .await
                .unwrap_or(true);
            if !changed {
                let outcome = hooks
                    .run(
                        HookEvent::WorktreeRemove,
                        None,
                        json!({ "worktree_path": path.to_string_lossy() }),
                    )
                    .await;
                return match outcome.blocked {
                    Some(reason) => format!(
                        "worktree had no changes; the WorktreeRemove hook failed ({reason}): {}",
                        path.display()
                    ),
                    None => "worktree removed by the WorktreeRemove hook: no changes".to_string(),
                };
            }
        }
        let note = tokio::task::spawn_blocking(move || self.finish())
            .await
            .unwrap_or_else(|err| format!("worktree not finished: {err}"));
        if removes && note.starts_with("worktree removed") {
            hooks
                .run(
                    HookEvent::WorktreeRemove,
                    None,
                    json!({ "worktree_path": path.to_string_lossy() }),
                )
                .await;
        }
        note
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("tempdir");
        for args in [
            vec!["init", "-q"],
            vec!["config", "user.email", "t@example.com"],
            vec!["config", "user.name", "t"],
        ] {
            git(dir.path(), &args).expect("git setup");
        }
        std::fs::create_dir_all(dir.path().join("app")).expect("app");
        std::fs::write(dir.path().join("app/a.txt"), "a\n").expect("seed");
        git(dir.path(), &["add", "."]).expect("add");
        git(dir.path(), &["commit", "-q", "-m", "seed"]).expect("commit");
        dir
    }

    #[test]
    fn an_unchanged_worktree_is_removed_with_its_branch() {
        let repo = repo();
        let parent = tempfile::tempdir().expect("parent");
        let tree = create(repo.path(), parent.path(), "s1-task-1").expect("create");
        assert!(tree.workspace.join("app/a.txt").is_file());
        assert!(!tree.changed());
        let path = tree.path.clone();
        assert_eq!(tree.finish(), "worktree removed: no changes");
        assert!(!path.exists());
        let branches = git(repo.path(), &["branch", "--list", "ramharness/*"]).expect("branches");
        assert!(branches.is_empty(), "{branches}");
    }

    #[test]
    fn a_changed_worktree_is_kept_and_the_workspace_is_untouched() {
        let repo = repo();
        let parent = tempfile::tempdir().expect("parent");
        // A workspace inside the repository maps to the same folder.
        let tree = create(&repo.path().join("app"), parent.path(), "s2").expect("create");
        assert!(tree.workspace.ends_with("app"));
        std::fs::write(tree.workspace.join("b.txt"), "b\n").expect("change");
        assert!(tree.changed());
        let note = tree.finish();
        assert!(note.starts_with("worktree kept with changes"), "{note}");
        assert!(note.contains("ramharness/s2"));
        assert!(!repo.path().join("app/b.txt").exists());
    }

    #[test]
    fn a_folder_outside_git_is_refused() {
        let plain = tempfile::tempdir().expect("plain");
        let parent = tempfile::tempdir().expect("parent");
        let err = create(plain.path(), parent.path(), "x").expect_err("no repo");
        assert!(err.contains("not inside a git repository"), "{err}");
    }
}
