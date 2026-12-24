//! `list_dir`: a depth-limited, ignore-aware directory tree.

use std::path::PathBuf;

use crate::error::ToolErrorCode;
use crate::error::ToolFailure;
use crate::glob::relative_path;
use crate::path::ProtectedPaths;
use crate::path::Workspace;
use crate::spec::Limits;

/// A normalized directory listing request.
#[derive(Debug, Clone)]
pub struct ListDirRequest {
    pub base: PathBuf,
    pub depth: usize,
    pub protected: ProtectedPaths,
}

/// Lists a directory tree.
pub fn list_dir(
    request: &ListDirRequest,
    workspace: &Workspace,
    limits: &Limits,
) -> Result<(String, bool), ToolFailure> {
    if !request.base.exists() {
        return Err(missing_base(&request.base, workspace));
    }
    if !request.base.is_dir() {
        return Err(ToolFailure::new(
            ToolErrorCode::NotAFile,
            format!("{} is not a directory", request.base.display()),
            "Pass a directory path, or use glob to find files.",
        ));
    }

    let mut entries: Vec<(String, bool)> = Vec::new();
    for entry in walkdir::WalkDir::new(&request.base)
        .min_depth(1)
        .max_depth(request.depth)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| {
            let name = entry.file_name().to_string_lossy();
            !matches!(
                name.as_ref(),
                ".git" | "node_modules" | "target" | ".ram" | "vendor"
            ) && !request.protected.is_protected(entry.path())
        })
        .filter_map(Result::ok)
    {
        entries.push((
            relative_path(entry.path(), workspace.root()),
            entry.file_type().is_dir(),
        ));
    }
    entries.sort_by(|left, right| left.0.cmp(&right.0));

    let total = entries.len();
    let truncated = total > limits.max_list_entries;
    entries.truncate(limits.max_list_entries);

    if entries.is_empty() {
        return Ok((format!("{} is empty", request.base.display()), false));
    }

    let base_relative = relative_path(&request.base, workspace.root());
    let mut output = if base_relative.is_empty() {
        "./\n".to_string()
    } else {
        format!("{base_relative}/\n")
    };
    for (relative, is_directory) in &entries {
        let depth = relative.matches('/').count();
        let name = relative.rsplit('/').next().unwrap_or(relative);
        output.push_str(&"  ".repeat(depth));
        output.push_str(name);
        if *is_directory {
            output.push('/');
        }
        output.push('\n');
    }
    if truncated {
        output.push_str(&format!(
            "... [showing {} of {total} entries]",
            limits.max_list_entries
        ));
    }
    Ok((output, truncated))
}

/// A search or listing base that does not exist: say so, and where relative
/// paths start (models often pass the workspace's own name as a path).
pub(crate) fn missing_base(base: &std::path::Path, workspace: &Workspace) -> ToolFailure {
    let near = near(base, workspace)
        .map(|path| format!("Did you mean {path}? "))
        .unwrap_or_default();
    ToolFailure::new(
        ToolErrorCode::NotFound,
        format!("{} does not exist", base.display()),
        format!(
            "{near}Relative paths start at the workspace root ({}); use \".\" for the root itself.",
            workspace.root().display()
        ),
    )
}

/// A path that does exist and ends like `missing`: the same without its first
/// folders, or below one of the workspace's top folders.
pub(crate) fn near(missing: &std::path::Path, workspace: &Workspace) -> Option<String> {
    let root = workspace.root();
    let mut parts = missing.strip_prefix(root).ok()?.components();
    let whole = parts.as_path().to_path_buf();
    while parts.next().is_some() {
        let rest = parts.as_path();
        if rest.as_os_str().is_empty() {
            break;
        }
        if root.join(rest).exists() {
            return Some(relative_path(&root.join(rest), root));
        }
    }
    let mut below: Vec<PathBuf> = std::fs::read_dir(root)
        .ok()?
        .filter_map(Result::ok)
        .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
        .map(|entry| entry.path().join(&whole))
        .filter(|path| path.exists())
        .collect();
    // More than one is a guess.
    (below.len() == 1).then(|| relative_path(&below.remove(0), root))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_a_depth_limited_tree() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("src").join("deep")).expect("mkdir");
        std::fs::write(dir.path().join("src").join("main.rs"), "").expect("write");
        std::fs::write(dir.path().join("src").join("deep").join("lib.rs"), "").expect("write");
        let workspace = Workspace::new(dir.path()).expect("workspace");
        let request = ListDirRequest {
            base: workspace.root().to_path_buf(),
            depth: 2,
            protected: ProtectedPaths::with_home(workspace.root(), None),
        };
        let (output, _) = list_dir(&request, &workspace, &Limits::default()).expect("list");
        assert!(output.contains("src/"));
        assert!(output.contains("main.rs"));
        assert!(!output.contains("lib.rs"));
    }

    #[test]
    fn protected_directories_are_hidden() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join(".git")).expect("mkdir");
        std::fs::write(dir.path().join(".git").join("config"), "").expect("write");
        std::fs::write(dir.path().join("main.rs"), "").expect("write");
        let workspace = Workspace::new(dir.path()).expect("workspace");
        let request = ListDirRequest {
            base: workspace.root().to_path_buf(),
            depth: 2,
            protected: ProtectedPaths::with_home(workspace.root(), None),
        };
        let (output, _) = list_dir(&request, &workspace, &Limits::default()).expect("list");
        assert!(output.contains("main.rs"));
        assert!(!output.contains("config"));
    }

    #[test]
    fn a_missing_path_points_to_one_that_ends_the_same() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("tests").join("unit")).expect("mkdir");
        std::fs::create_dir_all(dir.path().join("app").join("web")).expect("mkdir");
        let workspace = Workspace::new(dir.path()).expect("workspace");
        let near = |path: &str| near(&workspace.root().join(path), &workspace);
        assert_eq!(near("app/tests/unit").as_deref(), Some("tests/unit"));
        assert_eq!(near("app/tests").as_deref(), Some("tests"));
        assert_eq!(near("web").as_deref(), Some("app/web"));
        assert_eq!(near("nowhere/at/all"), None);
    }

    #[test]
    fn a_missing_base_says_where_relative_paths_start() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = Workspace::new(dir.path()).expect("workspace");
        let request = ListDirRequest {
            base: workspace.root().join("workspace"),
            depth: 1,
            protected: ProtectedPaths::with_home(workspace.root(), None),
        };
        let failure = list_dir(&request, &workspace, &Limits::default()).expect_err("missing");
        let text = failure.render();
        assert!(text.starts_with("not_found:"), "{text}");
        assert!(text.contains("does not exist"), "{text}");
        assert!(text.contains("use \".\" for the root"), "{text}");
    }
}
