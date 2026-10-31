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
    let mut policy = base_policy(workspace);
    policy = policy.with_denied_paths(ProtectedPaths::new(workspace).all_denied_paths());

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
    let mut policy = SandboxPolicy::new(workspace);
    for root in ["/usr", "/bin", "/etc", "/opt"] {
        if Path::new(root).is_dir() {
            policy = policy.with_readonly_root(root);
        }
    }
    let path = std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".to_string());
    policy.environment.insert("PATH".to_string(), path);
    policy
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
