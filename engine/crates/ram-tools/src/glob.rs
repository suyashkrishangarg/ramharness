//! `glob`: find files by pattern, ignore-aware and capped.

use std::path::Path;
use std::path::PathBuf;
use std::time::SystemTime;

use globset::GlobBuilder;
use globset::GlobMatcher;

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

/// The files a pattern names, in the ways a model writes one: from the
/// workspace, from the folder that is searched, whole paths, with `./` in
/// front, or a bare name for any folder.
pub struct Names {
    matcher: GlobMatcher,
    bare: bool,
}

impl Names {
    pub fn new(pattern: &str) -> Result<Self, globset::Error> {
        let bare = !pattern.contains(['/', '\\']);
        let mut plain = pattern;
        while let Some(rest) = plain.strip_prefix("./").filter(|rest| !rest.is_empty()) {
            plain = rest;
        }
        let matcher = GlobBuilder::new(plain)
            .literal_separator(true)
            .case_insensitive(cfg!(windows))
            .build()?
            .compile_matcher();
        Ok(Self { matcher, bare })
    }

    pub fn fit(&self, path: &Path, base: &Path, root: &Path) -> bool {
        let fits = |path: &Path| self.matcher.is_match(path);
        path.strip_prefix(root).is_ok_and(fits)
            || path.strip_prefix(base).is_ok_and(fits)
            || fits(path)
            || self.bare && path.file_name().is_some_and(|name| fits(Path::new(name)))
    }
}

/// Finds files below `request.base`.
pub fn glob(
    request: &GlobRequest,
    workspace: &Workspace,
    limits: &Limits,
) -> Result<(String, bool), ToolFailure> {
    let names = Names::new(&request.pattern).map_err(|error| {
        ToolFailure::invalid(
            format!("invalid glob pattern `{}`: {error}", request.pattern),
            "Use a pattern such as `**/*.rs` or `src/**/*.ts`.",
        )
    })?;
    if !request.base.exists() {
        return Err(crate::list_dir::missing_base(&request.base, workspace));
    }

    let mut matches = Vec::new();
    for entry in walk(&request.base, &request.protected) {
        let path = &entry.path;
        if !names.fit(path, &request.base, workspace.root()) {
            continue;
        }
        let relative = relative_path(path, workspace.root());
        let modified = entry
            .metadata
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
                "no files matched `{}` under {}{}",
                request.pattern,
                request.base.display(),
                ignored_note(&request.base)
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

/// One file a search may look at.
pub struct Entry {
    pub path: PathBuf,
    pub metadata: Option<std::fs::Metadata>,
}

/// The files below `base` by name, without build and dependency folders,
/// protected paths and what the project's `.gitignore` files leave out.
/// `base` itself is always walked, so a search aimed at an ignored folder
/// finds what is in it.
pub fn walk(base: &Path, protected: &ProtectedPaths) -> impl Iterator<Item = Entry> + use<> {
    let protected = protected.clone();
    ignore::WalkBuilder::new(base)
        .hidden(false)
        .parents(false)
        .require_git(false)
        .git_global(false)
        .sort_by_file_name(std::ffi::OsStr::cmp)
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
        .build()
        .filter_map(Result::ok)
        .filter_map(|entry| {
            // The walk read this with the folder: no second look at the disk.
            let kind = entry.file_type()?;
            let metadata = if kind.is_symlink() {
                std::fs::metadata(entry.path()).ok()
            } else {
                entry.metadata().ok()
            };
            let is_file =
                kind.is_file() || metadata.as_ref().is_some_and(std::fs::Metadata::is_file);
            is_file.then(|| Entry {
                path: entry.into_path(),
                metadata,
            })
        })
}

/// Said when a search of a whole project finds nothing.
pub fn ignored_note(base: &Path) -> &'static str {
    if base.join(".gitignore").is_file() {
        "\nFiles that .gitignore leaves out were not searched. To search one of those folders, give it as `path`."
    } else {
        ""
    }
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
    fn a_pattern_may_be_written_from_the_workspace_the_folder_or_the_disk() {
        let root = Path::new(if cfg!(windows) { "C:/w" } else { "/w" });
        let (base, file) = (root.join("src"), root.join("src/deep/lib.rs"));
        let fit = |pattern: &str| {
            Names::new(pattern)
                .expect("a pattern")
                .fit(&file, &base, root)
        };
        assert!(fit("src/deep/*.rs"), "from the workspace");
        assert!(fit("./src/deep/*.rs"), "the same with a dot");
        assert!(fit("deep/*.rs"), "from the folder that is searched");
        assert!(fit("lib.rs"), "a bare name");
        assert!(fit(&format!("{}/**/*.rs", root.display())), "a whole path");
        assert!(!fit("./lib.rs"), "a dot means right there");
        assert!(!fit("deep/*.py"));
        assert!(!fit("other/*.rs"));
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
