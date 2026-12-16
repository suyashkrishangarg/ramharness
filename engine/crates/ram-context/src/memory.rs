//! Project memory and the `AGENTS.md` chain.
//!
//! Memory is discovered deterministically: every `AGENTS.md` from the
//! workspace root down to the current directory, in root-to-cwd order, then the
//! workspace memory file. A nested file is more specific than its parent, so it
//! appears later. The chain is part of the static prefix (segment 3), which
//! means discovery must not depend on the clock, the environment or iteration
//! order.
//!
//! A memory file is bounded. A file larger than [`MAX_MEMORY_BYTES`] is read up
//! to the limit, truncated at a character boundary and marked
//! [`MemoryFile::truncated`], so one runaway file cannot consume the context.

use std::io::Read;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;

use crate::error::ContextError;

/// The per-directory project instruction file.
pub const AGENTS_FILE: &str = "AGENTS.md";

/// Claude Code's instruction file, read after `AGENTS.md` in the same folder
/// so projects set up for Claude Code work unchanged.
pub const CLAUDE_FILE: &str = "CLAUDE.md";

/// The workspace memory file, relative to the workspace root.
pub const MEMORY_FILE: &str = ".ramharness/memory.md";

/// The largest memory file the context will read.
pub const MAX_MEMORY_BYTES: usize = 32 * 1024;

/// Where one memory file came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemorySource {
    Agents,
    Claude,
    Workspace,
}

impl MemorySource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Agents => "agents",
            Self::Claude => "claude",
            Self::Workspace => "workspace",
        }
    }
}

/// One discovered memory file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryFile {
    /// Path relative to the workspace root, with `/` separators.
    pub path: String,
    pub source: MemorySource,
    pub text: String,
    pub truncated: bool,
}

/// The ordered memory chain.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MemoryChain {
    files: Vec<MemoryFile>,
}

impl MemoryChain {
    /// Discovers the chain from `workspace` down to `cwd`.
    ///
    /// `cwd` must be inside `workspace`; a path outside it is refused rather
    /// than silently ignored.
    pub fn discover(workspace: &Path, cwd: &Path) -> Result<Self, ContextError> {
        let workspace = absolute(workspace)?;
        let cwd = absolute(cwd)?;
        if !cwd.starts_with(&workspace) {
            return Err(ContextError::OutsideWorkspace { path: cwd });
        }

        let mut directories = vec![cwd.clone()];
        let mut current = cwd;
        while current != workspace {
            let Some(parent) = current.parent() else {
                break;
            };
            if !parent.starts_with(&workspace) {
                break;
            }
            directories.push(parent.to_path_buf());
            current = parent.to_path_buf();
        }
        directories.reverse();

        let mut files = Vec::new();
        for directory in directories {
            let path = directory.join(AGENTS_FILE);
            if path.is_file() {
                files.push(read_memory(&workspace, &path, MemorySource::Agents)?);
            }
            let claude = directory.join(CLAUDE_FILE);
            if claude.is_file() {
                files.push(read_memory(&workspace, &claude, MemorySource::Claude)?);
            }
        }

        let memory = workspace.join(MEMORY_FILE);
        if memory.is_file() {
            files.push(read_memory(&workspace, &memory, MemorySource::Workspace)?);
        }

        Ok(Self { files })
    }

    pub fn files(&self) -> &[MemoryFile] {
        &self.files
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// The deterministic segment-3 rendering.
    pub fn render(&self) -> String {
        let mut blocks = Vec::with_capacity(self.files.len());
        for file in &self.files {
            let mut block = format!("### {}\n", file.path);
            block.push_str(file.text.trim());
            if file.truncated {
                block.push_str("\n[truncated at the memory limit]");
            }
            blocks.push(block);
        }
        blocks.join("\n\n")
    }
}

/// Reads and writes the workspace memory file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryStore {
    root: PathBuf,
}

impl MemoryStore {
    /// Opens the store under a workspace root, creating `.ramharness/`.
    pub fn open(root: impl AsRef<Path>) -> Result<Self, ContextError> {
        let root = absolute(root.as_ref())?;
        let directory = root.join(".ramharness");
        std::fs::create_dir_all(&directory).map_err(|error| ContextError::io(&directory, error))?;
        Ok(Self { root })
    }

    pub fn path(&self) -> PathBuf {
        self.root.join(MEMORY_FILE)
    }

    pub fn read(&self) -> Result<Option<String>, ContextError> {
        let path = self.path();
        if !path.is_file() {
            return Ok(None);
        }
        Ok(Some(
            read_memory(&self.root, &path, MemorySource::Workspace)?.text,
        ))
    }

    /// Replaces the memory file atomically.
    pub fn write(&self, text: &str) -> Result<(), ContextError> {
        let path = self.path();
        if text.len() > MAX_MEMORY_BYTES {
            return Err(ContextError::MemoryTooLarge {
                path,
                bytes: text.len(),
                limit: MAX_MEMORY_BYTES,
            });
        }
        let directory = path
            .parent()
            .ok_or_else(|| ContextError::InvalidLayout("memory file has no parent".to_string()))?;
        std::fs::create_dir_all(directory).map_err(|error| ContextError::io(directory, error))?;

        let temporary = directory.join(format!(".memory-{}.tmp", std::process::id()));
        let mut file = std::fs::File::create(&temporary)
            .map_err(|error| ContextError::io(&temporary, error))?;
        file.write_all(text.as_bytes())
            .map_err(|error| ContextError::io(&temporary, error))?;
        file.sync_all()
            .map_err(|error| ContextError::io(&temporary, error))?;
        drop(file);
        match std::fs::rename(&temporary, &path) {
            Ok(()) => Ok(()),
            Err(_) => {
                // Windows does not replace an existing file with `rename`.
                let _ = std::fs::remove_file(&path);
                std::fs::rename(&temporary, &path).map_err(|error| ContextError::io(&path, error))
            }
        }
    }
}

fn absolute(path: &Path) -> Result<PathBuf, ContextError> {
    std::path::absolute(path).map_err(|error| ContextError::io(path, error))
}

fn read_memory(
    workspace: &Path,
    path: &Path,
    source: MemorySource,
) -> Result<MemoryFile, ContextError> {
    let relative = path
        .strip_prefix(workspace)
        .map_err(|_| ContextError::OutsideWorkspace {
            path: path.to_path_buf(),
        })?;
    let file = std::fs::File::open(path).map_err(|error| ContextError::io(path, error))?;
    let mut bytes = Vec::new();
    let mut reader = file.take((MAX_MEMORY_BYTES + 1) as u64);
    reader
        .read_to_end(&mut bytes)
        .map_err(|error| ContextError::io(path, error))?;

    let truncated = bytes.len() > MAX_MEMORY_BYTES;
    if truncated {
        bytes.truncate(MAX_MEMORY_BYTES);
        // A byte cut can land inside a multi-byte character. Drop the partial
        // tail until the prefix is valid UTF-8; at most three bytes go.
        while !bytes.is_empty() && std::str::from_utf8(&bytes).is_err() {
            bytes.pop();
        }
    }
    let text = String::from_utf8(bytes).map_err(|_| ContextError::Io {
        path: path.to_path_buf(),
        message: "memory file is not UTF-8".to_string(),
    })?;

    Ok(MemoryFile {
        path: relative.to_string_lossy().replace('\\', "/"),
        source,
        text,
        truncated,
    })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn write(root: &Path, relative: &str, text: &str) {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("parent");
        }
        std::fs::write(path, text).expect("write");
    }

    #[test]
    fn claude_md_is_read_after_agents_md_in_the_same_folder() {
        let temp = tempfile::tempdir().expect("tempdir");
        std::fs::write(temp.path().join(AGENTS_FILE), "agents rule").expect("agents");
        std::fs::write(temp.path().join(CLAUDE_FILE), "claude rule").expect("claude");
        let chain = MemoryChain::discover(temp.path(), temp.path()).expect("chain");
        let sources: Vec<MemorySource> = chain.files().iter().map(|file| file.source).collect();
        assert_eq!(sources, vec![MemorySource::Agents, MemorySource::Claude]);
        assert!(chain.render().contains("claude rule"));
    }

    #[test]
    fn the_chain_runs_from_root_to_cwd_then_memory() {
        let workspace = tempfile::tempdir().expect("workspace");
        let nested = workspace.path().join("sub");
        std::fs::create_dir_all(&nested).expect("nested");
        write(workspace.path(), "AGENTS.md", "root rules");
        write(workspace.path(), "sub/AGENTS.md", "nested rules");
        write(workspace.path(), ".ramharness/memory.md", "memory");

        let chain = MemoryChain::discover(workspace.path(), &nested).expect("chain");
        let paths: Vec<&str> = chain
            .files()
            .iter()
            .map(|file| file.path.as_str())
            .collect();
        assert_eq!(
            paths,
            vec!["AGENTS.md", "sub/AGENTS.md", ".ramharness/memory.md"]
        );
        assert_eq!(
            chain.files().iter().map(|f| f.source).collect::<Vec<_>>(),
            vec![
                MemorySource::Agents,
                MemorySource::Agents,
                MemorySource::Workspace
            ]
        );
        let rendered = chain.render();
        assert!(rendered.find("root rules") < rendered.find("nested rules"));
        assert!(rendered.find("nested rules") < rendered.find("memory"));
    }

    #[test]
    fn a_missing_chain_is_empty() {
        let workspace = tempfile::tempdir().expect("workspace");
        let chain = MemoryChain::discover(workspace.path(), workspace.path()).expect("chain");
        assert!(chain.is_empty());
        assert_eq!(chain.render(), "");
    }

    #[test]
    fn a_cwd_outside_the_workspace_is_refused() {
        let workspace = tempfile::tempdir().expect("workspace");
        let outside = tempfile::tempdir().expect("outside");
        let error = MemoryChain::discover(workspace.path(), outside.path()).expect_err("outside");
        assert!(matches!(error, ContextError::OutsideWorkspace { .. }));
    }

    #[test]
    fn an_oversized_file_is_truncated_at_a_character_boundary() {
        let workspace = tempfile::tempdir().expect("workspace");
        let text = format!("{}é", "a".repeat(MAX_MEMORY_BYTES));
        write(workspace.path(), "AGENTS.md", &text);

        let chain = MemoryChain::discover(workspace.path(), workspace.path()).expect("chain");
        let file = &chain.files()[0];
        assert!(file.truncated);
        assert!(file.text.len() <= MAX_MEMORY_BYTES);
        assert!(file.text.is_char_boundary(file.text.len()));
    }

    #[test]
    fn the_store_round_trips() {
        let workspace = tempfile::tempdir().expect("workspace");
        let store = MemoryStore::open(workspace.path()).expect("store");
        assert_eq!(store.read().expect("read"), None);
        store.write("remember this").expect("write");
        assert_eq!(
            store.read().expect("read").as_deref(),
            Some("remember this")
        );
    }

    #[test]
    fn the_store_refuses_an_oversized_write() {
        let workspace = tempfile::tempdir().expect("workspace");
        let store = MemoryStore::open(workspace.path()).expect("store");
        let error = store
            .write(&"a".repeat(MAX_MEMORY_BYTES + 1))
            .expect_err("too large");
        assert!(matches!(error, ContextError::MemoryTooLarge { .. }));
    }
}
