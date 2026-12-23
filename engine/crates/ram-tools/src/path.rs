//! Path normalization, workspace confinement and protected paths.
//!
//! Tools never see a raw model path. [`Workspace::resolve`] expands `~`,
//! resolves relative paths against the workspace (not the process cwd),
//! removes `.`/`..`, resolves symlinks where the path exists, and refuses
//! anything that lands outside the workspace. [`ProtectedPaths`] is the second
//! gate: even inside the workspace, git internals, environment files, secrets
//! and shell startup files are off limits.

use std::ffi::OsString;
use std::path::Path;
use std::path::PathBuf;

use ram_sandbox::policy::path_is_within;

use crate::error::ToolFailure;

/// Why a raw path could not be turned into a workspace path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathFailure {
    pub path: PathBuf,
    /// True when the path exists as a path but is outside the workspace, so
    /// the caller can turn it into a policy denial instead of an argument
    /// error.
    pub outside: bool,
    pub message: String,
}

impl PathFailure {
    pub fn invalid(path: impl Into<PathBuf>, message: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            outside: false,
            message: message.into(),
        }
    }

    pub fn outside(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        Self {
            message: format!("{} is outside the workspace", path.display()),
            path,
            outside: true,
        }
    }

    pub fn into_tool_failure(self) -> ToolFailure {
        if self.outside {
            ToolFailure::new(
                crate::error::ToolErrorCode::Denied,
                self.message,
                "Use a path inside the workspace, or ask the user to widen the sandbox roots.",
            )
        } else {
            ToolFailure::invalid(
                self.message,
                "Pass a path relative to the workspace, an absolute path inside it, or a `~/` path.",
            )
        }
    }
}

/// The workspace root every file tool is confined to, and any folders
/// added to it (`--add-dir`). Relative paths are relative to the root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Workspace {
    root: PathBuf,
    added: Vec<PathBuf>,
    /// Full access: any path on the computer is allowed.
    open: bool,
}

impl Workspace {
    pub fn new(root: impl AsRef<Path>) -> Result<Self, ToolFailure> {
        let root = dunce::canonicalize(root.as_ref()).map_err(|error| {
            ToolFailure::new(
                crate::error::ToolErrorCode::Io,
                format!(
                    "could not open workspace {}: {error}",
                    root.as_ref().display()
                ),
                "Create the workspace directory first, then retry.",
            )
        })?;
        if !root.is_dir() {
            return Err(ToolFailure::invalid(
                format!("workspace {} is not a directory", root.display()),
                "Point the session at a directory.",
            ));
        }
        Ok(Self {
            root,
            added: Vec::new(),
            open: false,
        })
    }

    /// The same workspace, with every path on the computer allowed.
    pub fn opened(mut self) -> Self {
        self.open = true;
        self
    }

    /// Adds folders the file tools may also use; each must be an existing
    /// directory.
    pub fn with_added(mut self, dirs: &[PathBuf]) -> Result<Self, ToolFailure> {
        for dir in dirs {
            let added = Self::new(dir)?.root;
            if added != self.root && !self.added.contains(&added) {
                self.added.push(added);
            }
        }
        Ok(self)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The folders added to the workspace, canonical.
    pub fn added(&self) -> &[PathBuf] {
        &self.added
    }

    /// Whether `path` is inside the root or an added folder.
    fn contains(&self, path: &Path) -> bool {
        self.open
            || path_is_within(path, &self.root)
            || self.added.iter().any(|dir| path_is_within(path, dir))
    }

    /// `raw` as an absolute path: relative ones start at the root, and so
    /// does `/src/main.rs` when the drive has no such file and the root has.
    /// Models write that for a file of the project.
    fn absolute(&self, raw: &str) -> Result<PathBuf, PathFailure> {
        let expanded = expand_home(raw)?;
        let literal = if expanded.is_absolute() {
            expanded
        } else {
            self.root.join(expanded)
        };
        let inner = raw.strip_prefix(['/', '\\']).unwrap_or_default();
        if inner.is_empty() || inner.starts_with(['/', '\\']) || path_exists(&literal) {
            return Ok(literal);
        }
        // `/c/Users/x`, as Git Bash writes a drive.
        if cfg!(windows)
            && let Some((drive, rest)) = inner.split_once('/')
            && drive.len() == 1
            && drive.starts_with(|c: char| c.is_ascii_alphabetic())
            && !self.root.join(drive).exists()
        {
            return Ok(PathBuf::from(format!("{drive}:\\{rest}")));
        }
        let ours = self.root.join(inner);
        // A new file goes to the folder that is there.
        let folder = |path: &Path| path.parent().is_some_and(Path::is_dir);
        if ours.is_absolute()
            && !self.contains_text(&literal)
            && (path_exists(&ours) || (folder(&ours) && !folder(&literal)))
        {
            return Ok(ours);
        }
        Ok(literal)
    }

    /// Whether `path`, as written, is inside the root or an added folder.
    fn contains_text(&self, path: &Path) -> bool {
        let path = normalize_lexically(path);
        path_is_within(&path, &self.root) || self.added.iter().any(|dir| path_is_within(&path, dir))
    }

    /// What a path outside the workspace most likely meant: the longest end
    /// of it that is in the workspace, or whose folder is. Models put a
    /// folder they imagined in front of a file of the project.
    ///
    /// Whether anything is at `outside` itself plays no part, so the answer
    /// tells nothing about the rest of the computer.
    pub fn counterpart(&self, outside: &Path) -> Option<String> {
        if self.contains_text(outside) {
            return None;
        }
        let names: Vec<_> = outside
            .components()
            .filter_map(|part| match part {
                std::path::Component::Normal(name) => Some(name),
                _ => None,
            })
            .collect();
        let ends = |fits: &dyn Fn(&Path) -> bool| {
            (0..names.len())
                .map(|from| names[from..].iter().collect::<PathBuf>())
                .find(|end| fits(&self.root.join(end)))
        };
        let end = ends(&|path| path_exists(path)).or_else(|| {
            // A new file, in a folder that is there.
            ends(&|path| {
                path.parent()
                    .is_some_and(|dir| dir != self.root && dir.is_dir())
            })
        });
        match end {
            Some(end) => {
                let end = end.to_string_lossy().replace('\\', "/");
                // Not a link that leads out of the workspace again.
                self.resolve(&end).is_ok().then_some(end)
            }
            None => (names.last().copied() == self.root.file_name()).then(|| ".".to_string()),
        }
    }

    /// Resolves `raw` to an absolute, canonical path inside the workspace.
    pub fn resolve(&self, raw: &str) -> Result<PathBuf, PathFailure> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(PathFailure::invalid(PathBuf::new(), "the path is empty"));
        }
        let absolute = self.absolute(trimmed)?;
        let normalized = normalize_lexically(&absolute);
        let resolved = canonicalize_best_effort(&normalized);
        if !self.contains(&resolved) {
            return Err(PathFailure::outside(resolved));
        }
        Ok(resolved)
    }

    /// Resolves a path that must already exist.
    pub fn resolve_existing(&self, raw: &str) -> Result<PathBuf, PathFailure> {
        let path = self.resolve(raw)?;
        if !path.exists() {
            return Err(PathFailure::invalid(
                path.clone(),
                format!("{} does not exist", path.display()),
            ));
        }
        Ok(path)
    }

    /// Resolves a path without following a symlink in the final component.
    ///
    /// Delete and move use this so they act on the link itself rather than
    /// silently removing or relocating its target. A symlink in a parent
    /// directory is still resolved and checked against the workspace.
    pub fn resolve_no_follow(&self, raw: &str) -> Result<PathBuf, PathFailure> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(PathFailure::invalid(PathBuf::new(), "the path is empty"));
        }
        let absolute = self.absolute(trimmed)?;
        let normalized = normalize_lexically(&absolute);
        if normalized == self.root {
            return Ok(self.root.clone());
        }
        let Some(name) = normalized.file_name() else {
            return Err(PathFailure::invalid(
                normalized,
                "the path has no file name",
            ));
        };
        let Some(parent) = normalized.parent() else {
            return Err(PathFailure::invalid(
                normalized,
                "the path has no parent directory",
            ));
        };
        let resolved = canonicalize_best_effort(parent).join(name);
        if !self.contains(&resolved) {
            return Err(PathFailure::outside(resolved));
        }
        Ok(resolved)
    }
}

/// Whether something is at `path`, a broken link included.
fn path_exists(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

fn expand_home(raw: &str) -> Result<PathBuf, PathFailure> {
    if raw == "~" {
        return home_dir().ok_or_else(|| {
            PathFailure::invalid(PathBuf::from("~"), "the home directory is not known")
        });
    }
    if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\")) {
        let home = home_dir().ok_or_else(|| {
            PathFailure::invalid(PathBuf::from(raw), "the home directory is not known")
        })?;
        return Ok(home.join(rest));
    }
    if raw.starts_with('~') {
        return Err(PathFailure::invalid(
            PathBuf::from(raw),
            "`~user` paths are not supported; use `~` or an absolute path",
        ));
    }
    Ok(PathBuf::from(raw))
}

fn home_dir() -> Option<PathBuf> {
    dirs::home_dir()
}

/// Removes `.` and resolves `..` without touching the filesystem.
pub fn normalize_lexically(path: &Path) -> PathBuf {
    let mut output = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::Prefix(prefix) => output.push(prefix.as_os_str()),
            std::path::Component::RootDir => output.push(std::path::MAIN_SEPARATOR.to_string()),
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                output.pop();
            }
            std::path::Component::Normal(part) => output.push(part),
        }
    }
    output
}

/// Canonicalizes the longest existing ancestor and re-appends the missing tail.
pub fn canonicalize_best_effort(path: &Path) -> PathBuf {
    if let Ok(resolved) = dunce::canonicalize(path) {
        return resolved;
    }
    let mut suffix: Vec<OsString> = Vec::new();
    let mut current = path.to_path_buf();
    while let Some(parent) = current.parent() {
        if let Some(name) = current.file_name() {
            suffix.push(name.to_os_string());
        }
        current = parent.to_path_buf();
        if let Ok(resolved) = dunce::canonicalize(&current) {
            let mut output = resolved;
            for part in suffix.iter().rev() {
                output.push(part);
            }
            return output;
        }
    }
    path.to_path_buf()
}

/// Names that are protected wherever they appear in a workspace.
const STARTUP_FILES: &[&str] = &[
    ".bashrc",
    ".bash_profile",
    ".bash_login",
    ".profile",
    ".zshrc",
    ".zprofile",
    ".zshenv",
    "Microsoft.PowerShell_profile.ps1",
    "Microsoft.VSCode_profile.ps1",
    "Microsoft.PowerShellISE_profile.ps1",
    "profile.ps1",
    "autoexec.bat",
    "autorun.cmd",
    "autorun.bat",
];

/// Workspace and home paths that tools may never read or write.
#[derive(Debug, Clone)]
pub struct ProtectedPaths {
    workspace: PathBuf,
    home: Option<PathBuf>,
    /// Folders added to the workspace: protected as the workspace is.
    added: Vec<PathBuf>,
    /// Full access: nothing is protected.
    lifted: bool,
}

impl ProtectedPaths {
    pub fn new(workspace: impl Into<PathBuf>) -> Self {
        Self {
            workspace: workspace.into(),
            home: home_dir(),
            added: Vec::new(),
            lifted: false,
        }
    }

    pub fn with_home(workspace: impl Into<PathBuf>, home: Option<PathBuf>) -> Self {
        Self {
            workspace: workspace.into(),
            home,
            added: Vec::new(),
            lifted: false,
        }
    }

    /// Protects nothing (full access).
    pub fn lifted(mut self) -> Self {
        self.lifted = true;
        self
    }

    /// Protects the git internals, `.env` files and the like in `dirs` as
    /// in the workspace.
    pub fn with_added(mut self, dirs: &[PathBuf]) -> Self {
        self.added.extend(dirs.iter().cloned());
        self
    }

    pub fn is_protected(&self, path: &Path) -> bool {
        if self.lifted {
            return false;
        }
        let path_text = normalized_text(path).to_ascii_lowercase();
        let has_proc = (path_text.contains("\\proc\\") || path_text.contains("/proc/"))
            && (path_text.contains("mem") || path_text.contains("kcore"));
        if path_text.contains("docker.sock")
            || path_text.contains("docker_engine")
            || path_text.contains("containerd.sock")
            || path_text.contains("kubernetes.io")
            || has_proc
        {
            return true;
        }
        if let Some(relative) = relative_components(path, &self.workspace) {
            return workspace_protected(&relative);
        }
        for dir in &self.added {
            if let Some(relative) = relative_components(path, dir) {
                return workspace_protected(&relative);
            }
        }
        if let Some(relative) = self
            .home
            .as_ref()
            .and_then(|home| relative_components(path, home))
        {
            return home_protected(&relative);
        }
        false
    }

    /// Static paths that can be denied at the sandbox level, including
    /// non-existent ones.
    pub fn denied_roots(&self) -> Vec<PathBuf> {
        let mut paths = vec![
            self.workspace.join(".git").join("config"),
            self.workspace.join(".git").join("hooks"),
            self.workspace.join(".ram"),
            self.workspace.join("docker.sock"),
        ];
        for name in STARTUP_FILES {
            paths.push(self.workspace.join(name));
        }
        if let Some(home) = &self.home {
            for name in [".ssh", ".aws", ".gnupg", ".ram"] {
                paths.push(home.join(name));
            }
            paths.push(home.join(".ramharness").join("secrets"));
            for name in STARTUP_FILES {
                paths.push(home.join(name));
            }
        }
        paths
    }

    /// Existing `.env*` files, so a sandboxed shell cannot read them either.
    ///
    /// The walk is bounded and skips dependency and build directories. A file
    /// created after the policy is built is still refused by the file tools,
    /// which check [`Self::is_protected`] directly.
    pub fn discover_env_files(&self) -> Vec<PathBuf> {
        const MAX_ENV_FILES: usize = 512;
        let mut found = Vec::new();
        let walker = walkdir::WalkDir::new(&self.workspace)
            .follow_links(false)
            .into_iter()
            .filter_entry(|entry| {
                !matches!(
                    entry.file_name().to_string_lossy().as_ref(),
                    ".git" | "node_modules" | "target" | ".ram" | "vendor"
                )
            });
        for entry in walker.filter_map(Result::ok) {
            if found.len() >= MAX_ENV_FILES {
                break;
            }
            if !entry.file_type().is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy();
            if is_env_file(&name) {
                found.push(entry.path().to_path_buf());
            }
        }
        found
    }

    /// Everything the sandbox policy should deny.
    pub fn all_denied_paths(&self) -> Vec<PathBuf> {
        let mut paths = self.denied_roots();
        paths.extend(self.discover_env_files());
        paths
    }
}

fn workspace_protected(relative: &[String]) -> bool {
    for window in relative.windows(2) {
        if window[0] == ".git" && matches!(window[1].as_str(), "config" | "hooks") {
            return true;
        }
    }
    if relative
        .iter()
        .any(|part| part == ".ram" || part == "secrets")
    {
        return true;
    }
    if let Some(name) = relative.last() {
        if is_env_file(name) {
            return true;
        }
        if STARTUP_FILES
            .iter()
            .any(|startup| startup.eq_ignore_ascii_case(name))
        {
            return true;
        }
    }
    false
}

fn home_protected(relative: &[String]) -> bool {
    let Some(first) = relative.first() else {
        return false;
    };
    if matches!(first.as_str(), ".ssh" | ".aws" | ".gnupg" | ".ram") {
        return true;
    }
    if first == ".ramharness" && relative.get(1).is_some_and(|part| part == "secrets") {
        return true;
    }
    relative.last().is_some_and(|name| {
        STARTUP_FILES
            .iter()
            .any(|startup| startup.eq_ignore_ascii_case(name))
    })
}

fn is_env_file(name: &str) -> bool {
    name.starts_with(".env") && !name.eq_ignore_ascii_case(".env.example")
}

fn relative_components(path: &Path, root: &Path) -> Option<Vec<String>> {
    let path_text = normalized_text(path);
    let root_text = normalized_text(root);
    if let Some(rest) = path_text
        .strip_prefix(&root_text)
        .filter(|rest| rest.is_empty() || rest.starts_with('\\') || rest.starts_with('/'))
    {
        return Some(
            rest.split(['\\', '/'])
                .filter(|part| !part.is_empty())
                .map(str::to_string)
                .collect(),
        );
    }

    let can_path = canonicalize_best_effort(path);
    let can_root = canonicalize_best_effort(root);
    let can_path_text = normalized_text(&can_path);
    let can_root_text = normalized_text(&can_root);
    let rest = can_path_text.strip_prefix(&can_root_text)?;
    if !(rest.is_empty() || rest.starts_with('\\') || rest.starts_with('/')) {
        return None;
    }
    Some(
        rest.split(['\\', '/'])
            .filter(|part| !part.is_empty())
            .map(str::to_string)
            .collect(),
    )
}

fn normalized_text(path: &Path) -> String {
    let text = path.to_string_lossy().replace('/', "\\");
    let text = text.trim_end_matches('\\');
    if cfg!(windows) {
        text.to_lowercase()
    } else {
        text.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn workspace() -> (tempfile::TempDir, Workspace) {
        let temp = tempfile::tempdir().expect("tempdir");
        let workspace = Workspace::new(temp.path()).expect("workspace");
        (temp, workspace)
    }

    #[test]
    fn an_outside_path_is_matched_to_the_file_it_meant() {
        let (temp, workspace) = workspace();
        std::fs::create_dir_all(temp.path().join("src/core")).expect("folders");
        std::fs::write(temp.path().join("src/core/mod.rs"), "x").expect("write");
        let name = workspace.root().file_name().expect("name").to_owned();
        let far = tempfile::tempdir().expect("elsewhere");
        let meant = |tail: &str| workspace.counterpart(&far.path().join("app").join(tail));

        assert_eq!(meant("src/core/mod.rs").as_deref(), Some("src/core/mod.rs"));
        assert_eq!(meant("src/core/new.rs").as_deref(), Some("src/core/new.rs"));
        assert_eq!(meant("notes.txt"), None);
        assert_eq!(
            workspace.counterpart(&far.path().join(name)).as_deref(),
            Some(".")
        );
        assert_eq!(
            workspace.counterpart(&workspace.root().join("src/core/mod.rs")),
            None
        );
    }

    #[test]
    fn resolve_no_follow_keeps_the_final_symlink() {
        let (temp, workspace) = workspace();
        let plain = temp.path().join("plain.txt");
        std::fs::write(&plain, "x").expect("write");
        // Without a link, both resolvers agree; this part runs everywhere.
        assert_eq!(
            workspace.resolve("plain.txt").expect("resolve"),
            workspace
                .resolve_no_follow("plain.txt")
                .expect("resolve no follow")
        );

        let target = temp.path().join("target.txt");
        std::fs::write(&target, "x").expect("write");
        let link = temp.path().join("link.txt");
        #[cfg(windows)]
        let created = std::os::windows::fs::symlink_file(&target, &link).is_ok();
        #[cfg(unix)]
        let created = std::os::unix::fs::symlink(&target, &link).is_ok();
        if !created {
            // Creating a symlink needs developer mode or elevation on Windows.
            return;
        }
        let followed = workspace.resolve("link.txt").expect("follow");
        assert_eq!(followed, dunce::canonicalize(&target).expect("canonical"));
        let no_follow = workspace.resolve_no_follow("link.txt").expect("no follow");
        let expected = dunce::canonicalize(temp.path())
            .expect("canonical root")
            .join("link.txt");
        assert_eq!(no_follow, expected);
        assert!(
            std::fs::symlink_metadata(&no_follow)
                .expect("metadata")
                .file_type()
                .is_symlink()
        );
    }

    #[test]
    fn relative_paths_resolve_against_the_workspace() {
        let (temp, workspace) = workspace();
        let resolved = workspace.resolve("src/main.rs").expect("resolve");
        assert_eq!(
            resolved,
            dunce::canonicalize(temp.path())
                .expect("canonical")
                .join("src")
                .join("main.rs")
        );
    }

    #[test]
    fn a_leading_slash_means_the_workspace_when_only_that_has_the_file() {
        let (temp, workspace) = workspace();
        let root = dunce::canonicalize(temp.path()).expect("canonical");
        std::fs::create_dir_all(root.join("ramh-src")).expect("folder");
        std::fs::write(root.join("ramh-src/main.rs"), "x").expect("file");
        let wanted = root.join("ramh-src").join("main.rs");
        assert_eq!(
            workspace.resolve("/ramh-src/main.rs").expect("file"),
            wanted
        );
        assert_eq!(
            workspace
                .clone()
                .opened()
                .resolve("/ramh-src/main.rs")
                .expect("file"),
            wanted
        );
        // A new file beside it.
        assert_eq!(
            workspace.resolve("/ramh-src/new.rs").expect("new file"),
            root.join("ramh-src").join("new.rs")
        );
        if cfg!(windows) {
            let text = wanted.to_string_lossy().replace('\\', "/");
            let git_bash = format!("/{}{}", text[..1].to_lowercase(), &text[2..]);
            assert_eq!(workspace.resolve(&git_bash).expect("drive"), wanted);
        }
        // The boundary stays where it is.
        for outside in [
            "/ramh-none/main.rs",
            "/../outside.txt",
            "/ramh-src/../../outside.txt",
        ] {
            assert!(workspace.resolve(outside).expect_err(outside).outside);
        }
    }

    #[test]
    fn parent_components_cannot_escape() {
        let (_temp, workspace) = workspace();
        let error = workspace.resolve("../outside.txt").expect_err("escape");
        assert!(error.outside);
    }

    #[test]
    fn absolute_paths_outside_are_outside() {
        let (_temp, workspace) = workspace();
        let error = workspace.resolve("C:\\Windows\\System32\\drivers\\etc\\hosts");
        if cfg!(windows) {
            assert!(error.expect_err("outside").outside);
        }
    }

    #[test]
    fn env_files_are_protected_but_the_example_is_not() {
        let (temp, _workspace) = workspace();
        let protected = ProtectedPaths::with_home(temp.path(), None);
        assert!(protected.is_protected(&temp.path().join(".env")));
        assert!(protected.is_protected(&temp.path().join(".env.local")));
        assert!(!protected.is_protected(&temp.path().join(".env.example")));
        assert!(!protected.is_protected(&temp.path().join("src").join("main.rs")));
    }

    #[test]
    fn git_internals_and_secret_directories_are_protected() {
        let (temp, _workspace) = workspace();
        let protected = ProtectedPaths::with_home(temp.path(), None);
        assert!(protected.is_protected(&temp.path().join(".git").join("config")));
        assert!(protected.is_protected(&temp.path().join(".git").join("hooks").join("pre-commit")));
        assert!(
            protected.is_protected(&temp.path().join("nested").join("secrets").join("key.txt"))
        );
        assert!(protected.is_protected(&temp.path().join(".ram").join("config.toml")));
        assert!(!protected.is_protected(&temp.path().join(".git").join("HEAD")));
    }

    #[test]
    fn home_credentials_are_protected() {
        let home = tempfile::tempdir().expect("home");
        let workspace = tempfile::tempdir().expect("workspace");
        let protected =
            ProtectedPaths::with_home(workspace.path(), Some(home.path().to_path_buf()));
        assert!(protected.is_protected(&home.path().join(".ssh").join("id_rsa")));
        assert!(protected.is_protected(&home.path().join(".aws").join("credentials")));
        assert!(
            protected.is_protected(
                &home
                    .path()
                    .join(".ramharness")
                    .join("secrets")
                    .join("token")
            )
        );
        assert!(!protected.is_protected(&home.path().join("projects").join("main.rs")));
    }

    #[test]
    fn environment_discovery_finds_dotenv_files() {
        let (temp, _workspace) = workspace();
        std::fs::write(temp.path().join(".env"), "A=1").expect("write");
        std::fs::write(temp.path().join(".env.example"), "A=").expect("write");
        std::fs::create_dir_all(temp.path().join("nested")).expect("mkdir");
        std::fs::write(temp.path().join("nested").join(".env.production"), "B=2").expect("write");
        let protected = ProtectedPaths::with_home(temp.path(), None);
        let found = protected.discover_env_files();
        assert_eq!(found.len(), 2);
    }

    #[test]
    fn lexical_normalization_handles_parent_components() {
        // Backslashes separate components only on Windows.
        let (raw, expected) = if cfg!(windows) {
            (
                "C:\\work\\repo\\..\\other\\.\\file.txt",
                "C:\\work\\other\\file.txt",
            )
        } else {
            ("/work/repo/../other/./file.txt", "/work/other/file.txt")
        };
        assert_eq!(normalize_lexically(Path::new(raw)), PathBuf::from(expected));
    }
}
