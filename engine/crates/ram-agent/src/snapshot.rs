//! A short picture of the workspace at session start: the date, the
//! top-level entries and, in a trusted workspace, the git branch, changes
//! and recent commits.
//!
//! Without it a model spends its first step or two listing files and running
//! `git status`; each step is a model round trip of one to two seconds on a
//! fast cloud model. The text is taken once per session, so the system prompt
//! stays the same from step to step and keeps its prompt-cache hits.

use std::path::Path;
use std::process::Command;
use std::process::Stdio;
use std::time::Duration;
use std::time::Instant;

/// Set to `1` to leave the snapshot out.
pub const NO_SNAPSHOT_ENV: &str = "RAMHARNESS_NO_SNAPSHOT";

const MAX_ENTRIES: usize = 40;
const MAX_STATUS_LINES: usize = 20;
const GIT_TIMEOUT: Duration = Duration::from_millis(1500);

/// Folders that are noise at the top level: build output and caches.
const SKIPPED: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "__pycache__",
    ".venv",
    "venv",
];

/// Programs worth naming when they are installed. Without the list, models
/// spent a step or two asking which of them there are.
const PROGRAMS: &[&str] = &[
    "python", "python3", "uv", "node", "npm", "git", "cargo", "go", "java", "dotnet", "gcc",
    "make", "ffmpeg", "pandoc",
];

/// Whether the snapshot is on (it is unless [`NO_SNAPSHOT_ENV`] is `1`).
pub fn enabled() -> bool {
    std::env::var(NO_SNAPSHOT_ENV).map_or(true, |value| value != "1")
}

/// The snapshot text. `git` runs only when `run_git` is set: a workspace's
/// git config can name programs that git runs (ADR 0043). `reach` is the PATH
/// commands get, which a sandbox makes shorter than the computer's own.
pub fn take(workspace: &Path, run_git: bool, reach: Option<std::ffi::OsString>) -> String {
    let mut out = format!(
        "Workspace snapshot, taken when this session started (it is not updated):\n{}",
        date_line(&chrono::Local::now())
    );
    out.push_str(&entries(workspace));
    let here = std::env::var_os("PATH").unwrap_or_default();
    let reach = reach.as_ref().unwrap_or(&here);
    out.push_str(&programs(reach, &here));
    if without_pytest(workspace, reach) {
        out.push_str("- pytest is not installed for `python`\n");
    }
    if run_git && let Some(git) = git(workspace) {
        out.push_str(&git);
    }
    out
}

/// Today's date, spelled out with the weekday, the local time and the
/// offset from UTC. A bare `2026-12-21` was not enough: models still
/// answered from their training data with a different day and weekday.
fn date_line<Tz: chrono::TimeZone>(now: &chrono::DateTime<Tz>) -> String
where
    Tz::Offset: std::fmt::Display,
{
    format!(
        "- Today is {} (local time {}, UTC{}). Use this date, not one from training data.\n",
        now.format("%A, %B %-d, %Y"),
        now.format("%H:%M"),
        now.format("%:z")
    )
}

fn entries(workspace: &Path) -> String {
    let Ok(read) = std::fs::read_dir(workspace) else {
        return String::new();
    };
    let mut names: Vec<String> = read
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            if SKIPPED.contains(&name.as_str()) {
                return None;
            }
            let dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
            Some(if dir { format!("{name}/") } else { name })
        })
        .collect();
    if names.is_empty() {
        return "- Top-level entries: none (the workspace is empty)\n".to_string();
    }
    names.sort_by_key(|name| name.to_lowercase());
    let total = names.len();
    names.truncate(MAX_ENTRIES);
    let more = if total > MAX_ENTRIES {
        format!(", and {} more", total - MAX_ENTRIES)
    } else {
        String::new()
    };
    format!(
        "- Top-level entries ({total}): {}{more}\n",
        names.join(", ")
    )
}

/// Which of [`PROGRAMS`] commands can start, and which are on this computer
/// but out of their reach. Only looks for the files; runs nothing.
fn programs(reach: &std::ffi::OsStr, here: &std::ffi::OsStr) -> String {
    let usable = on_path(reach);
    let beyond: Vec<&str> = on_path(here)
        .into_iter()
        .filter(|name| !usable.contains(name))
        .collect();
    let mut out = String::new();
    if !usable.is_empty() {
        out = format!("- Installed programs include: {}\n", usable.join(", "));
    }
    if !beyond.is_empty() {
        out.push_str(&format!(
            "- Installed, but the sandbox keeps commands from them: {}. Full access would allow them.\n",
            beyond.join(", ")
        ));
    }
    out
}

fn on_path(path: &std::ffi::OsStr) -> Vec<&'static str> {
    // The Microsoft Store's `python.exe` in WindowsApps only opens the store.
    let dirs: Vec<_> = std::env::split_paths(path)
        .filter(|dir| dir.is_absolute() && !dir.ends_with("WindowsApps"))
        .collect();
    let endings: &[&str] = if cfg!(windows) {
        &[".exe", ".cmd"]
    } else {
        &[""]
    };
    PROGRAMS
        .iter()
        .copied()
        .filter(|name| {
            dirs.iter().any(|dir| {
                endings
                    .iter()
                    .any(|ending| dir.join(format!("{name}{ending}")).is_file())
            })
        })
        .collect()
}

/// Whether this is a Python project and the `python` that commands start has
/// no pytest. Models try it first whatever the project uses: 17 of 121 test
/// runs in 28 coding tasks ended there (December 2026).
fn without_pytest(workspace: &Path, reach: &std::ffi::OsStr) -> bool {
    let project = [
        "setup.py",
        "setup.cfg",
        "tox.ini",
        "pyproject.toml",
        "conftest.py",
    ]
    .iter()
    .any(|name| workspace.join(name).is_file());
    let python = if cfg!(windows) {
        "python.exe"
    } else {
        "python3"
    };
    let folder = std::env::split_paths(reach)
        .filter(|dir| dir.is_absolute() && !dir.ends_with("WindowsApps"))
        .find(|dir| dir.join(python).is_file());
    let (true, Some(folder)) = (project, folder) else {
        return false;
    };
    // Beside python.exe, or above the folder of programs of an environment.
    let above = folder.parent().unwrap_or(&folder);
    let mut places = vec![
        folder.join("Lib/site-packages"),
        above.join("Lib/site-packages"),
    ];
    for lib in ["lib", "lib64", "local/lib"] {
        let versions = std::fs::read_dir(above.join(lib));
        for entry in versions.into_iter().flatten().flatten() {
            if entry.file_name().to_string_lossy().starts_with("python3") {
                places.push(entry.path().join("site-packages"));
                places.push(entry.path().join("dist-packages"));
            }
        }
    }
    places.retain(|place| place.is_dir());
    !places.is_empty() && !places.iter().any(|place| place.join("pytest").is_dir())
}

fn git(workspace: &Path) -> Option<String> {
    let branch = run_git(workspace, &["rev-parse", "--abbrev-ref", "HEAD"])?;
    let mut out = format!("- Git branch: {}\n", branch.trim());
    let status = run_git(
        workspace,
        &["status", "--porcelain", "--untracked-files=normal"],
    )
    .unwrap_or_default();
    let lines: Vec<&str> = status.lines().filter(|line| !line.is_empty()).collect();
    if lines.is_empty() {
        out.push_str("- Git status: clean\n");
    } else {
        out.push_str(&format!("- Git status ({} changed):\n", lines.len()));
        for line in lines.iter().take(MAX_STATUS_LINES) {
            out.push_str(&format!("  {line}\n"));
        }
        if lines.len() > MAX_STATUS_LINES {
            out.push_str(&format!("  ... {} more\n", lines.len() - MAX_STATUS_LINES));
        }
    }
    if let Some(log) = run_git(workspace, &["log", "--oneline", "-n", "3"])
        && !log.trim().is_empty()
    {
        out.push_str("- Recent commits:\n");
        for line in log.lines() {
            out.push_str(&format!("  {line}\n"));
        }
    }
    Some(out)
}

/// Runs git with its program-running settings turned off; `None` on any
/// failure or after [`GIT_TIMEOUT`].
fn run_git(workspace: &Path, args: &[&str]) -> Option<String> {
    let mut child = Command::new("git")
        .arg("-C")
        .arg(workspace)
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.untrackedCache=false",
        ])
        .arg("--no-optional-locks")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) | Err(_) => return None,
            Ok(None) if started.elapsed() > GIT_TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    let mut text = String::new();
    std::io::Read::read_to_string(child.stdout.as_mut()?, &mut text).ok()?;
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[allow(clippy::expect_used)] // a test: a failed setup should panic
    fn a_missing_pytest_is_noticed() {
        let dir = tempfile::tempdir().expect("dir");
        let bin = dir.path().join("env/bin");
        let packages = dir.path().join("env/lib/python3.12/site-packages");
        std::fs::create_dir_all(&bin).expect("bin");
        std::fs::create_dir_all(&packages).expect("packages");
        let python = if cfg!(windows) {
            "python.exe"
        } else {
            "python3"
        };
        std::fs::write(bin.join(python), "").expect("python");
        assert!(!without_pytest(dir.path(), bin.as_os_str()));
        std::fs::write(dir.path().join("setup.py"), "").expect("setup");
        assert!(without_pytest(dir.path(), bin.as_os_str()));
        assert!(!without_pytest(dir.path(), std::ffi::OsStr::new("")));
        std::fs::create_dir(packages.join("pytest")).expect("pytest");
        assert!(!without_pytest(dir.path(), bin.as_os_str()));
    }

    #[test]
    fn installed_programs_are_named_and_store_stubs_are_not() {
        let temp = tempfile::tempdir().expect("tempdir");
        let ending = if cfg!(windows) { ".exe" } else { "" };
        for (dir, name) in [("bin", "node"), ("bin", "python"), ("WindowsApps", "go")] {
            let dir = temp.path().join(dir);
            std::fs::create_dir_all(&dir).expect("dir");
            std::fs::write(dir.join(format!("{name}{ending}")), "").expect("program");
        }
        let path = |dirs: &[&str]| {
            std::env::join_paths(dirs.iter().map(|dir| temp.path().join(dir))).expect("path")
        };
        let all = path(&["bin", "WindowsApps"]);
        assert_eq!(
            programs(&all, &all),
            "- Installed programs include: python, node\n"
        );
        let none = path(&["WindowsApps"]);
        assert_eq!(programs(&none, &none), "");
        assert_eq!(
            programs(&none, &all),
            "- Installed, but the sandbox keeps commands from them: python, node. Full access would allow them.\n"
        );
    }

    #[test]
    #[allow(clippy::expect_used)] // a test: a failed setup should panic
    fn entries_are_listed_sorted_with_folders_marked_and_noise_skipped() {
        let dir = tempfile::tempdir().expect("dir");
        std::fs::write(dir.path().join("b.txt"), "").expect("file");
        std::fs::create_dir(dir.path().join("Src")).expect("dir");
        std::fs::create_dir(dir.path().join("node_modules")).expect("dir");
        let text = take(dir.path(), false, None);
        assert!(text.contains("- Today is "), "{text}");
        assert!(
            text.contains("- Top-level entries (2): b.txt, Src/\n"),
            "{text}"
        );
        assert!(!text.contains("Git"), "{text}");
    }

    #[test]
    #[allow(clippy::expect_used)] // a test: a fixed time should parse
    fn the_date_line_names_the_weekday_time_and_offset() {
        let now = chrono::DateTime::parse_from_rfc3339("2026-12-21T22:30:00+05:30").expect("time");
        assert_eq!(
            date_line(&now),
            "- Today is Monday, December 21, 2026 (local time 22:30, UTC+05:30). \
             Use this date, not one from training data.\n"
        );
    }

    #[test]
    #[allow(clippy::expect_used)] // a test: a failed setup should panic
    fn a_repository_shows_its_branch_changes_and_commits() {
        let dir = tempfile::tempdir().expect("dir");
        let git = |args: &[&str]| {
            Command::new("git")
                .arg("-C")
                .arg(dir.path())
                .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
                .args(args)
                .output()
                .ok()
                .filter(|output| output.status.success())
        };
        if git(&["init", "-q", "-b", "trunk"]).is_none() {
            eprintln!("skipped: no git");
            return;
        }
        std::fs::write(dir.path().join("a.txt"), "1").expect("file");
        git(&["add", "a.txt"]).expect("add");
        git(&["commit", "-q", "-m", "first commit"]).expect("commit");
        std::fs::write(dir.path().join("a.txt"), "2").expect("file");
        std::fs::write(dir.path().join("new.txt"), "").expect("file");
        let text = take(dir.path(), true, None);
        assert!(text.contains("- Git branch: trunk\n"), "{text}");
        assert!(
            text.contains("- Git status (2 changed):\n   M a.txt\n  ?? new.txt\n"),
            "{text}"
        );
        assert!(text.contains("first commit"), "{text}");
        assert!(!take(dir.path(), false, None).contains("Git"));
    }
}
