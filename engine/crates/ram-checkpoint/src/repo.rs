//! The shadow git repository.
//!
//! This module is the only place that runs `git`. Every command:
//!
//! - points `GIT_DIR` at the shadow store, never at the user's `.git`;
//! - points `GIT_INDEX_FILE` at a file inside the shadow store, so even an
//!   accidental index command cannot touch the user's index;
//! - points `GIT_CONFIG_GLOBAL` at an empty file and disables the system
//!   config, so user aliases, hooks and signing settings cannot change the
//!   result;
//! - runs from the workspace so `hash-object --stdin-paths` resolves relative
//!   paths.
//!
//! Content is written with `hash-object -w` without `--path`, so no
//! clean/smudge filter, `.gitattributes` rule or line-ending conversion can
//! rewrite a byte. `cat-file --batch` streams the bytes back unchanged.

use std::io::BufRead;
use std::io::BufReader;
use std::io::Read;
use std::io::Seek;
use std::io::SeekFrom;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;
use std::process::Child;
use std::process::ChildStdin;
use std::process::ChildStdout;
use std::process::Command;
use std::process::Stdio;

use crate::error::CheckpointError;
use crate::manifest::Manifest;
use crate::manifest::is_oid;

const AUTHOR_NAME: &str = "ramharness Checkpoint";
const AUTHOR_EMAIL: &str = "checkpoint@ramharness.invalid";

/// A checkpoint ref, as reported by `for-each-ref`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RefInfo {
    pub id: u64,
    pub commit: String,
    pub created_at_ms: i64,
    pub label: String,
}

/// A bare repository owned by the engine.
#[derive(Debug, Clone)]
pub(crate) struct ShadowRepo {
    git_dir: PathBuf,
    workspace: PathBuf,
    config: PathBuf,
}

impl ShadowRepo {
    /// Opens the shadow repository, initializing it on first use.
    pub(crate) fn open(workspace: &Path, root: &Path) -> Result<Self, CheckpointError> {
        let git_dir = root.join("repo.git");
        let config = root.join("gitconfig");
        if !config.exists() {
            std::fs::write(&config, b"# ramharness checkpoint shadow repository\n")
                .map_err(|error| CheckpointError::io(&config, error))?;
        }
        let repo = Self {
            git_dir,
            workspace: workspace.to_path_buf(),
            config,
        };
        if !repo.git_dir.join("HEAD").exists() {
            repo.init()?;
        }
        Ok(repo)
    }

    pub(crate) fn git_dir(&self) -> &Path {
        &self.git_dir
    }

    fn init(&self) -> Result<(), CheckpointError> {
        let mut command = self.base_command();
        command.args(["init", "--bare", "--quiet"]);
        command.arg(&self.git_dir);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        let output = command.output().map_err(spawn_error)?;
        if !output.status.success() {
            return Err(CheckpointError::GitFailed {
                command: "init".to_string(),
                message: String::from_utf8_lossy(&output.stderr).trim().to_string(),
            });
        }
        Ok(())
    }

    fn base_command(&self) -> Command {
        let mut command = Command::new("git");
        command
            .current_dir(&self.workspace)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .env_remove("GIT_OBJECT_DIRECTORY")
            .env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", &self.config)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_AUTHOR_NAME", AUTHOR_NAME)
            .env("GIT_AUTHOR_EMAIL", AUTHOR_EMAIL)
            .env("GIT_COMMITTER_NAME", AUTHOR_NAME)
            .env("GIT_COMMITTER_EMAIL", AUTHOR_EMAIL);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // CREATE_NO_WINDOW: a checkpoint must not flash a console window.
            command.creation_flags(0x0800_0000);
        }
        command
    }

    fn command(&self) -> Command {
        let mut command = self.base_command();
        command.arg("--git-dir").arg(&self.git_dir);
        command.env("GIT_DIR", &self.git_dir);
        command.env("GIT_INDEX_FILE", self.git_dir.join("shadow-index"));
        command
    }

    /// Runs git with optional stdin bytes and returns stdout.
    fn run(&self, args: &[&str], stdin: Option<&[u8]>) -> Result<Vec<u8>, CheckpointError> {
        let mut command = self.command();
        command.args(args);
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        match stdin {
            Some(bytes) => {
                let mut file =
                    tempfile::tempfile().map_err(|error| CheckpointError::io("<temp>", error))?;
                file.write_all(bytes)
                    .map_err(|error| CheckpointError::io("<temp>", error))?;
                file.seek(SeekFrom::Start(0))
                    .map_err(|error| CheckpointError::io("<temp>", error))?;
                command.stdin(Stdio::from(file));
            }
            None => {
                command.stdin(Stdio::null());
            }
        }
        let output = command.output().map_err(spawn_error)?;
        if !output.status.success() {
            return Err(CheckpointError::GitFailed {
                command: args.first().copied().unwrap_or("git").to_string(),
                message: String::from_utf8_lossy(&output.stderr).trim().to_string(),
            });
        }
        Ok(output.stdout)
    }

    /// Hashes and stores workspace-relative paths, returning blob ids in the
    /// same order. Paths must not contain a newline.
    pub(crate) fn hash_paths(&self, paths: &[String]) -> Result<Vec<String>, CheckpointError> {
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        let mut input = Vec::with_capacity(paths.len() * 40);
        for path in paths {
            input.extend_from_slice(path.as_bytes());
            input.push(b'\n');
        }
        let stdout = self.run(&["hash-object", "-w", "--stdin-paths"], Some(&input))?;
        let text = String::from_utf8(stdout)
            .map_err(|_| CheckpointError::Corrupt("hash-object returned non-UTF-8".to_string()))?;
        let hashes: Vec<String> = text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_string)
            .collect();
        if hashes.len() != paths.len() || hashes.iter().any(|hash| !is_oid(hash)) {
            return Err(CheckpointError::Corrupt(format!(
                "hash-object returned {} ids for {} paths",
                hashes.len(),
                paths.len()
            )));
        }
        Ok(hashes)
    }

    /// Hashes and stores one byte buffer.
    pub(crate) fn hash_bytes(&self, bytes: &[u8]) -> Result<String, CheckpointError> {
        let stdout = self.run(&["hash-object", "-w", "--stdin"], Some(bytes))?;
        let hash = String::from_utf8(stdout)
            .map_err(|_| CheckpointError::Corrupt("hash-object returned non-UTF-8".to_string()))?;
        let hash = hash.trim().to_string();
        if !is_oid(&hash) {
            return Err(CheckpointError::Corrupt(format!(
                "hash-object returned `{hash}`"
            )));
        }
        Ok(hash)
    }

    /// Writes a commit whose tree holds the manifest blob.
    pub(crate) fn write_commit(
        &self,
        manifest_blob: &str,
        label: &str,
        parent: Option<&str>,
    ) -> Result<String, CheckpointError> {
        let tree_input = format!("100644 blob {manifest_blob}\tmanifest\n");
        let tree = self.run(&["mktree"], Some(tree_input.as_bytes()))?;
        let tree = String::from_utf8(tree)
            .map_err(|_| CheckpointError::Corrupt("mktree returned non-UTF-8".to_string()))?;
        let tree = tree.trim().to_string();
        let mut args = vec!["commit-tree", tree.as_str(), "-m", label];
        if let Some(parent) = parent {
            args.push("-p");
            args.push(parent);
        }
        let commit = self.run(&args, None)?;
        let commit = String::from_utf8(commit)
            .map_err(|_| CheckpointError::Corrupt("commit-tree returned non-UTF-8".to_string()))?;
        let commit = commit.trim().to_string();
        if !is_oid(&commit) {
            return Err(CheckpointError::Corrupt(format!(
                "commit-tree returned `{commit}`"
            )));
        }
        Ok(commit)
    }

    pub(crate) fn update_ref(&self, name: &str, commit: &str) -> Result<(), CheckpointError> {
        self.run(&["update-ref", name, commit], None)?;
        Ok(())
    }

    /// Resolves a ref to a commit, or `None` when it does not exist.
    pub(crate) fn resolve(&self, name: &str) -> Result<Option<String>, CheckpointError> {
        let mut command = self.command();
        command.args(["rev-parse", "--verify", "--quiet", name]);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let output = command.output().map_err(spawn_error)?;
        if !output.status.success() {
            return Ok(None);
        }
        let text = String::from_utf8(output.stdout)
            .map_err(|_| CheckpointError::Corrupt("rev-parse returned non-UTF-8".to_string()))?;
        let text = text.trim();
        if text.is_empty() {
            return Ok(None);
        }
        Ok(Some(text.to_string()))
    }

    /// Lists `refs/checkpoints/*` in id order.
    pub(crate) fn list_refs(&self) -> Result<Vec<RefInfo>, CheckpointError> {
        let stdout = self.run(
            &[
                "for-each-ref",
                "--format=%(refname)%09%(objectname)%09%(committerdate:unix)%09%(subject)",
                "refs/checkpoints",
            ],
            None,
        )?;
        let text = String::from_utf8(stdout)
            .map_err(|_| CheckpointError::Corrupt("for-each-ref returned non-UTF-8".to_string()))?;
        let mut refs = Vec::new();
        for line in text.lines() {
            let mut parts = line.split('\t');
            let name = parts.next().unwrap_or_default();
            let commit = parts.next().unwrap_or_default();
            let seconds = parts.next().unwrap_or_default();
            let label = parts.next().unwrap_or_default();
            let Some(id) = name
                .strip_prefix("refs/checkpoints/")
                .and_then(|id| id.parse::<u64>().ok())
            else {
                continue;
            };
            if !is_oid(commit) {
                return Err(CheckpointError::Corrupt(format!(
                    "checkpoint ref `{name}` points at `{commit}`"
                )));
            }
            refs.push(RefInfo {
                id,
                commit: commit.to_string(),
                created_at_ms: seconds.parse::<i64>().unwrap_or(0).saturating_mul(1000),
                label: label.to_string(),
            });
        }
        refs.sort_by_key(|info| info.id);
        Ok(refs)
    }

    /// Reads the manifest stored in a checkpoint commit.
    pub(crate) fn read_manifest(&self, commit: &str) -> Result<Manifest, CheckpointError> {
        let spec = format!("{commit}:manifest");
        let Some(blob) = self.resolve(&spec)? else {
            return Err(CheckpointError::Corrupt(format!(
                "commit {commit} has no manifest"
            )));
        };
        let bytes = self.run(&["cat-file", "blob", &blob], None)?;
        Manifest::decode(&bytes)
    }

    /// The newest checkpoint commit, used as the parent of the next one.
    pub(crate) fn latest_commit(&self) -> Result<Option<String>, CheckpointError> {
        Ok(self.list_refs()?.last().map(|info| info.commit.clone()))
    }

    /// The commit time in milliseconds. Git records seconds, so this is the
    /// same value `for-each-ref` reports.
    pub(crate) fn commit_time_ms(&self, commit: &str) -> Result<i64, CheckpointError> {
        let stdout = self.run(&["show", "-s", "--format=%ct", commit], None)?;
        let text = String::from_utf8(stdout)
            .map_err(|_| CheckpointError::Corrupt("git show returned non-UTF-8".to_string()))?;
        let seconds: i64 = text
            .trim()
            .parse()
            .map_err(|_| CheckpointError::Corrupt(format!("bad commit time `{}`", text.trim())))?;
        Ok(seconds.saturating_mul(1000))
    }

    /// The next free checkpoint id.
    pub(crate) fn next_id(&self) -> Result<u64, CheckpointError> {
        match self.list_refs()?.last() {
            Some(info) => info
                .id
                .checked_add(1)
                .ok_or_else(|| CheckpointError::Corrupt("checkpoint id overflow".to_string())),
            None => Ok(1),
        }
    }

    /// Opens a long-lived `cat-file --batch` process for streaming restores.
    pub(crate) fn cat_file_batch(&self) -> Result<CatFileBatch, CheckpointError> {
        let mut command = self.command();
        command.args(["cat-file", "--batch"]);
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = command.spawn().map_err(spawn_error)?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| CheckpointError::Corrupt("cat-file has no stdin".to_string()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| CheckpointError::Corrupt("cat-file has no stdout".to_string()))?;
        Ok(CatFileBatch {
            child,
            stdin,
            stdout: BufReader::new(stdout),
        })
    }
}

/// A streaming `git cat-file --batch` session.
#[derive(Debug)]
pub(crate) struct CatFileBatch {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl CatFileBatch {
    /// Copies one blob into `writer`, returning its size.
    pub(crate) fn copy_blob(
        &mut self,
        oid: &str,
        writer: &mut impl Write,
    ) -> Result<u64, CheckpointError> {
        writeln!(self.stdin, "{oid}")
            .and_then(|()| self.stdin.flush())
            .map_err(|error| CheckpointError::io("<cat-file>", error))?;
        let mut header = String::new();
        self.stdout
            .read_line(&mut header)
            .map_err(|error| CheckpointError::io("<cat-file>", error))?;
        let header = header.trim_end();
        let mut parts = header.split(' ');
        let _oid = parts.next();
        let kind = parts.next();
        let size = parts.next();
        if kind != Some("blob") {
            return Err(CheckpointError::Corrupt(format!(
                "object {oid} is not a blob: `{header}`"
            )));
        }
        let size: u64 = size
            .and_then(|size| size.parse().ok())
            .ok_or_else(|| CheckpointError::Corrupt(format!("bad object header `{header}`")))?;
        let copied = std::io::copy(&mut self.stdout.by_ref().take(size), writer)
            .map_err(|error| CheckpointError::io("<cat-file>", error))?;
        if copied != size {
            return Err(CheckpointError::Corrupt(format!(
                "blob {oid} ended after {copied} of {size} bytes"
            )));
        }
        let mut newline = [0u8; 1];
        self.stdout
            .read_exact(&mut newline)
            .map_err(|error| CheckpointError::io("<cat-file>", error))?;
        Ok(size)
    }

    /// Reads one blob into memory. Only for short blobs such as symlink
    /// targets and manifests.
    pub(crate) fn read_blob(&mut self, oid: &str) -> Result<Vec<u8>, CheckpointError> {
        let mut buffer = Vec::new();
        self.copy_blob(oid, &mut buffer)?;
        Ok(buffer)
    }
}

impl Drop for CatFileBatch {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn spawn_error(error: std::io::Error) -> CheckpointError {
    if error.kind() == std::io::ErrorKind::NotFound {
        CheckpointError::GitUnavailable(error.to_string())
    } else {
        CheckpointError::io("<git>", error)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use pretty_assertions::assert_eq;

    use super::*;
    use crate::manifest::FileEntry;
    use crate::manifest::FileMode;

    fn repo() -> (tempfile::TempDir, tempfile::TempDir, ShadowRepo) {
        let workspace = tempfile::tempdir().expect("workspace");
        let root = tempfile::tempdir().expect("root");
        let repo = ShadowRepo::open(workspace.path(), root.path()).expect("repo");
        (workspace, root, repo)
    }

    #[test]
    fn the_shadow_repository_is_initialized_once() {
        let (workspace, root, repo) = repo();
        let git_dir = repo.git_dir().to_path_buf();
        assert!(git_dir.join("HEAD").exists());
        let again = ShadowRepo::open(workspace.path(), root.path()).expect("again");
        assert_eq!(again.git_dir(), git_dir);
    }

    #[test]
    fn hashing_an_empty_buffer_matches_git() {
        let (_workspace, _root, repo) = repo();
        let hash = repo.hash_bytes(b"").expect("hash");
        assert_eq!(hash, "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391");
    }

    #[test]
    fn a_commit_round_trips_its_manifest() {
        let (workspace, _root, repo) = repo();
        fs::write(workspace.path().join("a.txt"), b"hello\n").expect("write");
        let hash = repo.hash_paths(&["a.txt".to_string()]).expect("hash paths");
        assert_eq!(hash.len(), 1);

        let manifest = Manifest::new(
            vec![FileEntry {
                path: "a.txt".to_string(),
                mode: FileMode::File,
                blob: hash[0].clone(),
                size: 6,
            }],
            Vec::new(),
        )
        .expect("manifest");
        let blob = repo.hash_bytes(&manifest.encode()).expect("manifest blob");
        let commit = repo
            .write_commit(&blob, "before edit", None)
            .expect("commit");

        assert_eq!(repo.read_manifest(&commit).expect("read"), manifest);
        assert_eq!(repo.commit_time_ms(&commit).expect("time") % 1000, 0);

        repo.update_ref("refs/checkpoints/1", &commit)
            .expect("update ref");
        assert_eq!(repo.latest_commit().expect("latest"), Some(commit));
        let refs = repo.list_refs().expect("refs");
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].id, 1);
        assert_eq!(refs[0].label, "before edit");
        assert_eq!(repo.next_id().expect("next"), 2);
    }

    #[test]
    fn cat_file_streams_exact_bytes() {
        let (_workspace, _root, repo) = repo();
        let bytes = b"line one\r\nline two\x00\xff";
        let hash = repo.hash_bytes(bytes).expect("hash");
        let mut batch = repo.cat_file_batch().expect("batch");
        let mut restored = Vec::new();
        let size = batch.copy_blob(&hash, &mut restored).expect("copy");
        assert_eq!(size, bytes.len() as u64);
        assert_eq!(restored, bytes);
        assert_eq!(batch.read_blob(&hash).expect("read"), bytes);
    }

    #[test]
    fn a_missing_ref_resolves_to_none() {
        let (_workspace, _root, repo) = repo();
        assert_eq!(repo.resolve("refs/checkpoints/99").expect("resolve"), None);
    }

    #[test]
    fn the_shadow_command_cannot_be_redirected_at_the_user_repository() {
        let (_workspace, _root, repo) = repo();
        let command = repo.command();
        let envs: Vec<(String, Option<String>)> = command
            .get_envs()
            .map(|(key, value)| {
                (
                    key.to_string_lossy().into_owned(),
                    value.map(|value| value.to_string_lossy().into_owned()),
                )
            })
            .collect();
        let value = |name: &str| {
            envs.iter()
                .find(|(key, _)| key == name)
                .and_then(|(_, value)| value.clone())
        };

        assert_eq!(
            value("GIT_DIR").as_deref(),
            Some(repo.git_dir().to_string_lossy().as_ref())
        );
        assert_eq!(
            value("GIT_INDEX_FILE").as_deref(),
            Some(
                repo.git_dir()
                    .join("shadow-index")
                    .to_string_lossy()
                    .as_ref()
            )
        );
        assert_eq!(value("GIT_CONFIG_NOSYSTEM").as_deref(), Some("1"));
        assert_eq!(value("GIT_WORK_TREE"), None);
        assert_eq!(value("GIT_OBJECT_DIRECTORY"), None);
        assert_eq!(value("GIT_ALTERNATE_OBJECT_DIRECTORIES"), None);
    }
}
