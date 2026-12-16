//! `glob`: find files by pattern, ignore-aware and capped.

use std::path::Path;
use std::path::PathBuf;
use std::time::SystemTime;

use globset::GlobBuilder;

use crate::error::ToolFailure;
use crate::path::ProtectedPaths;
use crate::path::Workspace;
use crate::spec::Limits;

/// A normalized glob request.
#[derive(Debug, Clone)]
pub struct GlobRequest {
    pub pattern: String,
    pub base: PathBuf,
    pub protected: ProtectedPaths,
}

struct Match {
    relative: String,
    modified: SystemTime,
}

/// Finds files below `request.base`.
pub fn glob(
    request: &GlobRequest,
    workspace: &Workspace,
    limits: &Limits,
) -> Result<(String, bool), ToolFailure> {
    let glob = GlobBuilder::new(&request.pattern)
        .literal_separator(true)
        .case_insensitive(cfg!(windows))
        .build()
        .map_err(|error| {
            ToolFailure::invalid(
                format!("invalid glob pattern `{}`: {error}", request.pattern),
                "Use a pattern such as `**/*.rs` or `src/**/*.ts`.",
            )
        })?;
    if !request.base.exists() {
        return Err(crate::list_dir::missing_base(&request.base, workspace));
    }
    let matcher = glob.compile_matcher();
    let matches_anywhere = !request.pattern.contains('/') && !request.pattern.contains('\\');

    let mut matches = Vec::new();
    for entry in walk(&request.base, &request.protected) {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let relative = relative_path(path, workspace.root());
        let file_name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        if !(matcher.is_match(&relative) || (matches_anywhere && matcher.is_match(&file_name))) {
            continue;
        }
        let modified = entry
            .metadata()
            .and_then(|metadata| metadata.modified().ok())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        matches.push(Match { relative, modified });
    }

    matches.sort_by(|left, right| {
        right
            .modified
            .cmp(&left.modified)
            .then_with(|| left.relative.cmp(&right.relative))
    });
    let total = matches.len();
    let truncated = total > limits.max_glob_results;
    matches.truncate(limits.max_glob_results);

    if matches.is_empty() {
        return Ok((
            format!(
                "no files matched `{}` under {}",
                request.pattern,
                request.base.display()
            ),
            false,
        ));
    }
    let mut output = format!("{total} file(s) matched `{}`\n", request.pattern);
    for found in &matches {
        output.push_str(&found.relative);
        output.push('\n');
    }
    if truncated {
        output.push_str(&format!(
            "... [showing {} of {total}; narrow the pattern]",
            limits.max_glob_results
        ));
    }
    Ok((output, truncated))
}

/// One walk entry, kept independent of `walkdir` in the public API.
pub struct Entry {
    path: PathBuf,
    metadata: Option<std::fs::Metadata>,
}

impl Entry {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn metadata(&self) -> Option<&std::fs::Metadata> {
        self.metadata.as_ref()
    }
}

/// Walks a directory, skipping build and dependency directories.
pub fn walk<'a>(base: &Path, protected: &'a ProtectedPaths) -> impl Iterator<Item = Entry> + 'a {
    let root = base.to_path_buf();
    walkdir::WalkDir::new(&root)
        .follow_links(false)
        .into_iter()
        .filter_entry(move |entry| {
            if entry.depth() == 0 {
                return true;
            }
            let name = entry.file_name().to_string_lossy();
            if matches!(
                name.as_ref(),
                ".git" | "node_modules" | "target" | ".ram" | "vendor"
            ) {
                return false;
            }
            !protected.is_protected(entry.path())
        })
        .filter_map(Result::ok)
        .map(|entry| {
            let metadata = entry.metadata().ok();
            Entry {
                path: entry.into_path(),
                metadata,
            }
        })
}

/// Path relative to the workspace, with forward slashes for model output.
pub fn relative_path(path: &Path, root: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glob_matches_recursively_and_sorts() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("src").join("deep")).expect("mkdir");
        std::fs::write(dir.path().join("src").join("main.rs"), "fn main() {}").expect("write");
        std::fs::write(dir.path().join("src").join("deep").join("lib.rs"), "").expect("write");
        std::fs::write(dir.path().join("README.md"), "").expect("write");
        let workspace = Workspace::new(dir.path()).expect("workspace");
        let request = GlobRequest {
            pattern: "**/*.rs".to_string(),
            base: workspace.root().to_path_buf(),
            protected: ProtectedPaths::with_home(workspace.root(), None),
        };
        let (output, truncated) = glob(&request, &workspace, &Limits::default()).expect("glob");
        assert!(!truncated);
        assert!(output.contains("src/main.rs"));
        assert!(output.contains("src/deep/lib.rs"));
        assert!(!output.contains("README.md"));
    }

    #[test]
    fn bare_patterns_match_file_names_anywhere() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("a")).expect("mkdir");
        std::fs::write(dir.path().join("a").join("note.txt"), "").expect("write");
        let workspace = Workspace::new(dir.path()).expect("workspace");
        let request = GlobRequest {
            pattern: "*.txt".to_string(),
            base: workspace.root().to_path_buf(),
            protected: ProtectedPaths::with_home(workspace.root(), None),
        };
        let (output, _) = glob(&request, &workspace, &Limits::default()).expect("glob");
        assert!(output.contains("a/note.txt"));
    }

    #[test]
    fn env_files_are_not_listed() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join(".env"), "SECRET=1").expect("write");
        std::fs::write(dir.path().join("main.rs"), "").expect("write");
        let workspace = Workspace::new(dir.path()).expect("workspace");
        let request = GlobRequest {
            pattern: "**/*".to_string(),
            base: workspace.root().to_path_buf(),
            protected: ProtectedPaths::with_home(workspace.root(), None),
        };
        let (output, _) = glob(&request, &workspace, &Limits::default()).expect("glob");
        assert!(output.contains("main.rs"));
        assert!(!output.contains(".env"));
    }
}
