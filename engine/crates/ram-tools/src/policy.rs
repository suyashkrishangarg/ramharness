//! Building the sandbox policy the tools run under.
//!
//! The policy is data and the dispatcher never mutates it after construction.
//! This module is the one place that knows which extra read-only roots and
//! environment entries a shell needs; everything else copies the policy
//! verbatim.

use std::path::Path;
use std::path::PathBuf;

use ram_sandbox::SandboxPolicy;

use crate::path::ProtectedPaths;
use crate::shell::ShellInventory;

/// The standard policy for a workspace session.
///
/// Windows uses MXC's ProcessContainer requirements: the system root is
/// read-only, the workspace is writable, and the environment is a verbatim
/// block with the user profile redirected into the workspace.
pub fn workspace_policy(workspace: &Path, shells: &ShellInventory) -> SandboxPolicy {
    let canonical = dunce::canonicalize(workspace).unwrap_or_else(|_| workspace.to_path_buf());
    let mut policy = base_policy(&canonical);
    policy = policy.with_denied_paths(ProtectedPaths::new(&canonical).all_denied_paths());

    let mut search_dirs: Vec<PathBuf> = Vec::new();
    for shell in shells.all() {
        for directory in shell.search_dirs() {
            if directory.is_dir() {
                search_dirs.push(directory);
            }
        }
    }
    for directory in &search_dirs {
        if !policy.readonly_roots.contains(directory) {
            policy = policy.with_readonly_root(directory);
        }
    }

    // Developer toolchains on the host PATH (python, node, git, cargo...)
    // are exposed read-only so the agent can build and test its work.
    // RAMHARNESS_SANDBOX_TOOLCHAINS=0 turns this off.
    if std::env::var("RAMHARNESS_SANDBOX_TOOLCHAINS").map_or(true, |value| value != "0") {
        for directory in toolchain_dirs(&canonical, std::env::var_os("PATH").as_deref()) {
            if !policy.readonly_roots.contains(&directory) {
                policy = policy.with_readonly_root(&directory);
            }
            search_dirs.push(directory);
        }
    }

    let path_value = build_path(&policy, &search_dirs);
    policy.environment.insert("PATH".to_string(), path_value);
    policy
        .environment
        .insert("HOME".to_string(), workspace.to_string_lossy().into_owned());
    policy.environment.insert(
        "USERPROFILE".to_string(),
        workspace.to_string_lossy().into_owned(),
    );
    policy.environment.insert(
        "APPDATA".to_string(),
        workspace.join("appdata").to_string_lossy().into_owned(),
    );
    policy.environment.insert(
        "TMPDIR".to_string(),
        workspace.to_string_lossy().into_owned(),
    );
    policy.environment.insert("CI".to_string(), "1".to_string());
    policy
        .environment
        .insert("TERM".to_string(), "dumb".to_string());
    policy
        .environment
        .insert("LANG".to_string(), "C.UTF-8".to_string());
    policy
        .environment
        .insert("GIT_PAGER".to_string(), "cat".to_string());
    policy
        .environment
        .insert("PAGER".to_string(), "cat".to_string());
    policy
}

#[cfg(windows)]
fn base_policy(workspace: &Path) -> SandboxPolicy {
    SandboxPolicy::windows_process_container(workspace)
}

#[cfg(not(windows))]
fn base_policy(workspace: &Path) -> SandboxPolicy {
    SandboxPolicy::unix_process(workspace)
}

/// Executables whose folders are worth exposing to the sandbox.
const TOOLCHAIN_EXECUTABLES: &[&str] = &[
    "python", "python3", "py", "node", "npm", "git", "cargo", "rustc", "go", "java", "dotnet",
    "uv", "pip", "deno", "bun",
];

/// Folders on `path` that hold a known toolchain executable, excluding the
/// home folder itself, anything that contains the workspace, and Windows
/// app-execution aliases (they cannot start inside a container).
pub fn toolchain_dirs(workspace: &Path, path: Option<&std::ffi::OsStr>) -> Vec<PathBuf> {
    let Some(path) = path else {
        return Vec::new();
    };
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from);
    let mut found: Vec<PathBuf> = Vec::new();
    for directory in std::env::split_paths(path) {
        if !directory.is_dir() || workspace.starts_with(&directory) {
            continue;
        }
        if home.as_ref().is_some_and(|home| &directory == home) {
            continue;
        }
        let lower = directory.to_string_lossy().to_ascii_lowercase();
        if lower.contains("windowsapps") {
            continue;
        }
        let has_tool = TOOLCHAIN_EXECUTABLES.iter().any(|name| {
            let plain = directory.join(name);
            plain.is_file()
                || directory.join(format!("{name}.exe")).is_file()
                || directory.join(format!("{name}.cmd")).is_file()
        });
        let directory = dunce::canonicalize(&directory).unwrap_or(directory);
        if has_tool && !found.contains(&directory) {
            found.push(directory);
        }
    }
    found
}

fn build_path(policy: &SandboxPolicy, search_dirs: &[PathBuf]) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(existing) = policy.environment.get("PATH") {
        parts.extend(
            std::env::split_paths(existing.as_str())
                .map(|part| part.to_string_lossy().into_owned()),
        );
    }
    for directory in search_dirs {
        let text = directory.to_string_lossy().into_owned();
        if !parts.iter().any(|part| part.eq_ignore_ascii_case(&text)) {
            parts.push(text);
        }
    }
    if parts.is_empty() {
        parts.push(".".to_string());
    }
    std::env::join_paths(parts.iter().map(String::as_str))
        .map(|joined| joined.to_string_lossy().into_owned())
        .unwrap_or_else(|_| parts.join(if cfg!(windows) { ";" } else { ":" }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_workspace_is_the_only_writable_root() {
        let temp = tempfile::tempdir().expect("tempdir");
        std::fs::write(temp.path().join(".env"), "A=1").expect("write");
        let shells = ShellInventory::discover();
        let policy = workspace_policy(temp.path(), &shells);
        assert_eq!(policy.writable_roots.len(), 1);
        assert!(policy.allows_write(&temp.path().join("src").join("main.rs")));
        assert!(!policy.allows_write(&temp.path().join(".git").join("config")));
        assert!(!policy.allows_read(&temp.path().join(".env")));
        assert!(!policy.allow_unconfined);
    }

    #[test]
    fn toolchain_folders_are_found_and_unsafe_ones_skipped() {
        let tools = tempfile::tempdir().expect("tools");
        let empty = tempfile::tempdir().expect("empty");
        let exe = if cfg!(windows) {
            "python.exe"
        } else {
            "python"
        };
        std::fs::write(tools.path().join(exe), "").expect("write");
        let workspace = tools.path().join("ws");
        std::fs::create_dir(&workspace).expect("ws");
        let path = std::env::join_paths([tools.path(), empty.path()]).expect("join");

        let found = toolchain_dirs(Path::new("C:/elsewhere"), Some(&path));
        let canonical = dunce::canonicalize(tools.path()).expect("canonical");
        assert_eq!(found, vec![canonical]);
        // A folder that contains the workspace is never exposed.
        assert!(toolchain_dirs(&workspace, Some(&path)).is_empty());
    }

    #[test]
    fn shell_directories_are_read_only_and_on_path() {
        let temp = tempfile::tempdir().expect("tempdir");
        let shells = ShellInventory::discover();
        let policy = workspace_policy(temp.path(), &shells);
        if let Some(bash) = &shells.bash {
            let dir = bash.program.parent().expect("parent");
            assert!(policy.readonly_roots.iter().any(|root| root == dir));
        }
        assert!(policy.environment.contains_key("PATH"));
        assert_eq!(
            policy.environment.get("HOME").map(String::as_str),
            Some(temp.path().to_string_lossy().as_ref())
        );
    }
}
