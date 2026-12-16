//! Git worktrees that isolate an agent's changes (ADR 0023).
//!
//! A worktree is made from the repository's `HEAD` on a new branch
//! `ramharness/<name>`, in a folder outside the workspace. Uncommitted changes
//! in the workspace are not in it. When the agent is done, a worktree with no
//! changes and no new commits is removed with its branch; one with changes is
//! kept, and its path and branch are reported.

use std::path::Path;
use std::path::PathBuf;
use std::process::Command;

/// A worktree made for one agent.
#[derive(Debug, Clone)]
pub struct Worktree {
    /// The worktree's root.
    pub path: PathBuf,
    /// Where the agent works: the worktree's copy of the workspace, which is
    /// the root unless the workspace is a folder inside the repository.
    pub workspace: PathBuf,
    pub branch: String,
    repo: PathBuf,
    base: String,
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

    /// Removes an unchanged worktree and its branch, or keeps a changed one.
    /// Returns one line for the user or the parent agent.
    pub fn finish(self) -> String {
        if self.changed() {
            return format!(
                "worktree kept with changes: {} (branch {}). Review and merge it, or remove it with `git worktree remove`.",
                self.path.display(),
                self.branch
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
