//! Walking the workspace.
//!
//! The snapshot set is what a careful `git add -A` would record: every
//! tracked or untracked file that is not ignored, plus empty directories,
//! which git cannot represent. `.git` and `.jj` are never entered, and the
//! shadow store is skipped when it lives inside the workspace.
//!
//! A second, unfiltered walk finds ignored files. Those are the files a rewind
//! cannot restore, so they become side-effect warnings instead of being
//! silently overwritten or deleted.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::time::UNIX_EPOCH;

use ignore::DirEntry;
use ignore::WalkBuilder;

use crate::error::CheckpointError;
use crate::manifest::FileMode;
use crate::manifest::validate_relative;

/// One file selected for a snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WalkedFile {
    /// Workspace-relative path with `/` separators.
    pub path: String,
    pub mode: FileMode,
    pub size: u64,
    pub absolute: PathBuf,
    pub stamp: Stamp,
}

/// What tells that a file was not touched since it was last looked at.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Stamp {
    pub size: u64,
    /// Nanoseconds since 1970; 0 when the file system does not say.
    pub modified: u128,
    /// When the file's data or attributes changed (Unix), or when it was
    /// created (Windows): it catches a copy that keeps the old time.
    pub changed: u128,
}

impl Stamp {
    fn of(metadata: &fs::Metadata) -> Self {
        let nanos = |time: std::io::Result<std::time::SystemTime>| {
            time.ok()
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |time| time.as_nanos())
        };
        #[cfg(unix)]
        let changed = {
            use std::os::unix::fs::MetadataExt;
            let seconds = u128::try_from(metadata.ctime()).unwrap_or(0);
            let rest = u128::try_from(metadata.ctime_nsec()).unwrap_or(0);
            seconds * 1_000_000_000 + rest
        };
        #[cfg(not(unix))]
        let changed = nanos(metadata.created());
        Self {
            size: metadata.len(),
            modified: nanos(metadata.modified()),
            changed,
        }
    }
}

/// The snapshot set of one workspace.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Walked {
    pub files: Vec<WalkedFile>,
    pub empty_dirs: Vec<String>,
}

/// An ignored file that a rewind cannot restore.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExtraFile {
    pub path: String,
    pub modified_ms: Option<i64>,
}

/// Walks the files a checkpoint covers.
pub(crate) fn snapshot_set(
    workspace: &Path,
    exclude: &[PathBuf],
) -> Result<Walked, CheckpointError> {
    let mut builder = WalkBuilder::new(workspace);
    builder
        .hidden(false)
        .follow_links(false)
        .require_git(false)
        .git_ignore(true)
        .git_global(false)
        .git_exclude(true)
        .parents(false)
        .threads(1);
    install_filter(&mut builder, workspace, exclude);

    let mut walked = Walked::default();
    for result in builder.build() {
        let entry = result.map_err(|error| walk_error(workspace, error))?;
        if entry.depth() == 0 {
            continue;
        }
        let Some(relative) = relative_path(workspace, entry.path())? else {
            continue;
        };
        let Some(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            walked.files.push(symlink_file(entry.path(), relative)?);
        } else if file_type.is_file() {
            let metadata = match entry.metadata() {
                Ok(metadata) => metadata,
                // Removed since the folder was listed.
                Err(error) if is_gone(&error) => continue,
                Err(error) => return Err(walk_error(workspace, error)),
            };
            walked.files.push(WalkedFile {
                path: relative,
                mode: if is_executable(&metadata) {
                    FileMode::Executable
                } else {
                    FileMode::File
                },
                size: metadata.len(),
                absolute: entry.path().to_path_buf(),
                stamp: Stamp::of(&metadata),
            });
        } else if file_type.is_dir() && is_empty_dir(entry.path()) {
            walked.empty_dirs.push(relative);
        }
    }

    walked
        .files
        .sort_by(|left, right| left.path.cmp(&right.path));
    walked.empty_dirs.sort();
    Ok(walked)
}

fn is_gone(error: &ignore::Error) -> bool {
    error
        .io_error()
        .is_some_and(|error| error.kind() == std::io::ErrorKind::NotFound)
}

/// Finds ignored files that exist now, capped so a build directory cannot make
/// a rewind plan unbounded.
pub(crate) fn extra_files(
    workspace: &Path,
    exclude: &[PathBuf],
    known: &BTreeSet<String>,
    cap: usize,
) -> Result<(Vec<ExtraFile>, bool), CheckpointError> {
    let mut builder = WalkBuilder::new(workspace);
    builder
        .hidden(false)
        .follow_links(false)
        .require_git(false)
        .git_ignore(false)
        .git_global(false)
        .git_exclude(false)
        .ignore(false)
        .parents(false)
        .threads(1);
    install_filter(&mut builder, workspace, exclude);

    let mut extras = Vec::new();
    let mut truncated = false;
    for result in builder.build() {
        let entry = result.map_err(|error| walk_error(workspace, error))?;
        if entry.depth() == 0 {
            continue;
        }
        let Some(relative) = relative_path(workspace, entry.path())? else {
            continue;
        };
        if known.contains(&relative) {
            continue;
        }
        let Some(file_type) = entry.file_type() else {
            continue;
        };
        if !(file_type.is_file() || file_type.is_symlink()) {
            continue;
        }
        if extras.len() >= cap {
            truncated = true;
            break;
        }
        let modified_ms = entry
            .metadata()
            .ok()
            .and_then(|metadata| metadata.modified().ok())
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|duration| duration.as_millis() as i64);
        extras.push(ExtraFile {
            path: relative,
            modified_ms,
        });
    }
    extras.sort_by(|left, right| left.path.cmp(&right.path));
    Ok((extras, truncated))
}

fn install_filter(builder: &mut WalkBuilder, workspace: &Path, exclude: &[PathBuf]) {
    let exclude = exclude.to_vec();
    let workspace = workspace.to_path_buf();
    builder.filter_entry(move |entry: &DirEntry| {
        if entry.depth() == 0 {
            return true;
        }
        let name = entry.file_name().to_string_lossy();
        if name == ".git" || name == ".jj" {
            return false;
        }
        // The engine's own folders are reserved (`validate_relative`): a
        // checkpoint neither records nor restores them.
        if entry.depth() == 1
            && matches!(name.to_ascii_lowercase().as_str(), ".ram" | ".ramharness")
        {
            return false;
        }
        let path = entry.path();
        if path != workspace && exclude.iter().any(|skip| path.starts_with(skip)) {
            return false;
        }
        true
    });
}

fn relative_path(workspace: &Path, path: &Path) -> Result<Option<String>, CheckpointError> {
    let Ok(relative) = path.strip_prefix(workspace) else {
        return Ok(None);
    };
    let text = relative
        .to_str()
        .ok_or_else(|| CheckpointError::UnsupportedPath {
            path: path.to_path_buf(),
        })?;
    let text = text.replace('\\', "/");
    if text.is_empty() {
        return Ok(None);
    }
    validate_relative(&text)?;
    Ok(Some(text))
}

fn symlink_file(path: &Path, relative: String) -> Result<WalkedFile, CheckpointError> {
    let target = fs::read_link(path).map_err(|error| CheckpointError::io(path, error))?;
    let target = target
        .to_str()
        .ok_or_else(|| CheckpointError::UnsupportedPath {
            path: path.to_path_buf(),
        })?;
    Ok(WalkedFile {
        path: relative,
        mode: FileMode::Symlink,
        size: target.len() as u64,
        absolute: path.to_path_buf(),
        stamp: Stamp::default(),
    })
}

fn is_empty_dir(path: &Path) -> bool {
    fs::read_dir(path)
        .map(|mut entries| entries.next().is_none())
        .unwrap_or(false)
}

#[cfg(unix)]
fn is_executable(metadata: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    metadata.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn is_executable(_metadata: &fs::Metadata) -> bool {
    false
}

fn walk_error(workspace: &Path, error: ignore::Error) -> CheckpointError {
    CheckpointError::io(workspace, std::io::Error::other(error.to_string()))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use pretty_assertions::assert_eq;

    use super::*;

    fn workspace() -> tempfile::TempDir {
        tempfile::tempdir().expect("tempdir")
    }

    fn write(root: &Path, relative: &str, contents: &str) {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("parent");
        }
        fs::write(path, contents).expect("write");
    }

    #[test]
    fn dotfiles_are_included_and_git_is_skipped() {
        let temp = workspace();
        write(temp.path(), "a.txt", "a");
        write(temp.path(), ".hidden", "h");
        write(temp.path(), ".git/config", "secret");
        write(temp.path(), ".git/hooks/pre-commit", "hook");

        let walked = snapshot_set(temp.path(), &[temp.path().join("store")]).expect("walk");

        let paths: Vec<&str> = walked.files.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(paths, vec![".hidden", "a.txt"]);
    }

    #[test]
    fn the_engine_folders_are_skipped_so_the_walk_succeeds() {
        let temp = workspace();
        write(temp.path(), "a.txt", "a");
        write(temp.path(), ".ramharness/settings.json", "{}");
        write(temp.path(), ".ramharness/skills/s/SKILL.md", "x");
        write(temp.path(), ".RAM/config", "x");
        write(
            temp.path(),
            "docs/.ramharness/kept.md",
            "nested is ordinary",
        );

        let walked = snapshot_set(temp.path(), &[temp.path().join("store")]).expect("walk");

        let paths: Vec<&str> = walked.files.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(paths, vec!["a.txt", "docs/.ramharness/kept.md"]);
    }

    #[test]
    fn gitignored_files_are_excluded_from_the_snapshot() {
        let temp = workspace();
        write(temp.path(), ".gitignore", "target/\n*.log\n");
        write(temp.path(), "src/main.rs", "fn main() {}");
        write(temp.path(), "target/debug/app", "binary");
        write(temp.path(), "debug.log", "log");

        let walked = snapshot_set(temp.path(), &[temp.path().join("store")]).expect("walk");

        let paths: Vec<&str> = walked.files.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(paths, vec![".gitignore", "src/main.rs"]);
    }

    #[test]
    fn empty_directories_are_recorded() {
        let temp = workspace();
        fs::create_dir_all(temp.path().join("empty/nested")).expect("dirs");
        write(temp.path(), "full/a.txt", "a");

        let walked = snapshot_set(temp.path(), &[temp.path().join("store")]).expect("walk");

        assert_eq!(walked.empty_dirs, vec!["empty/nested"]);
    }

    #[test]
    fn the_store_is_skipped_when_it_lives_inside_the_workspace() {
        let temp = workspace();
        write(temp.path(), "a.txt", "a");
        let store = temp.path().join(".store");
        write(temp.path(), ".store/repo.git/HEAD", "ref: refs/heads/main");

        let walked = snapshot_set(temp.path(), &[store]).expect("walk");

        let paths: Vec<&str> = walked.files.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(paths, vec!["a.txt"]);
    }

    #[test]
    fn extra_files_reports_ignored_files() {
        let temp = workspace();
        write(temp.path(), ".gitignore", "build/\n");
        write(temp.path(), "src/main.rs", "fn main() {}");
        write(temp.path(), "build/out.bin", "out");
        let known: BTreeSet<String> = ["src/main.rs".to_string()].into_iter().collect();

        let (extras, truncated) =
            extra_files(temp.path(), &[temp.path().join("store")], &known, 10).expect("extras");

        assert!(!truncated);
        assert_eq!(extras.len(), 2);
        assert!(extras.iter().any(|extra| extra.path == "build/out.bin"));
        assert!(extras.iter().any(|extra| extra.path == ".gitignore"));
    }

    #[test]
    fn extra_files_is_capped() {
        let temp = workspace();
        write(temp.path(), ".gitignore", "ignored/\n");
        for index in 0..5 {
            write(temp.path(), &format!("ignored/{index}.bin"), "x");
        }
        let known: BTreeSet<String> = [".gitignore".to_string()].into_iter().collect();

        let (extras, truncated) =
            extra_files(temp.path(), &[temp.path().join("store")], &known, 2).expect("extras");

        assert!(truncated);
        assert_eq!(extras.len(), 2);
    }
}
