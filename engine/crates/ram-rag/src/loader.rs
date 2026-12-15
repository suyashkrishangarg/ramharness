//! Workspace loading with the same ignore semantics as the checkpoint store.
//!
//! The loader is deterministic: it walks in sorted order, never follows a
//! symlink, never consults a global gitignore or a parent directory's rules, and
//! skips the engine's own reserved directories. A file that is too large, binary
//! or not UTF-8 is reported as skipped rather than silently dropped, so an index
//! build can explain what it did not cover.

use std::io::Read;
use std::path::Path;
use std::path::PathBuf;

use ignore::WalkBuilder;

use crate::chunk::Language;
use crate::error::RagError;

/// The default largest file the loader reads.
pub const DEFAULT_MAX_FILE_BYTES: u64 = 1_048_576;

/// Directories the engine owns or that never belong in an index.
const RESERVED: [&str; 4] = [".git", ".jj", ".ram", ".ramharness"];

/// One indexable file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceFile {
    /// Path relative to the workspace root, `/`-separated.
    pub path: String,
    pub bytes: u64,
    pub language: Language,
    /// blake3 of the raw bytes, hex encoded.
    pub hash: String,
}

/// Why a file was not indexed.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum SkipReason {
    TooLarge { bytes: u64, limit: u64 },
    Binary,
    NotUtf8,
    Unreadable { message: String },
}

impl SkipReason {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::TooLarge { .. } => "too-large",
            Self::Binary => "binary",
            Self::NotUtf8 => "not-utf8",
            Self::Unreadable { .. } => "unreadable",
        }
    }
}

/// A skipped file and the reason.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkippedFile {
    pub path: String,
    pub reason: SkipReason,
}

/// The result of one workspace scan.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LoadReport {
    pub files: Vec<SourceFile>,
    pub skipped: Vec<SkippedFile>,
}

impl LoadReport {
    pub fn bytes(&self) -> u64 {
        self.files.iter().map(|file| file.bytes).sum()
    }
}

/// Reads a workspace deterministically.
#[derive(Debug, Clone)]
pub struct Loader {
    root: PathBuf,
    max_file_bytes: u64,
}

impl Loader {
    pub fn new(root: impl AsRef<Path>) -> Self {
        Self {
            root: root.as_ref().to_path_buf(),
            max_file_bytes: DEFAULT_MAX_FILE_BYTES,
        }
    }

    pub fn with_max_file_bytes(mut self, limit: u64) -> Self {
        self.max_file_bytes = limit.max(1);
        self
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn max_file_bytes(&self) -> u64 {
        self.max_file_bytes
    }

    /// Scans the workspace, hashing every readable text file.
    pub fn scan(&self) -> Result<LoadReport, RagError> {
        let mut paths = Vec::new();
        let mut walk_errors = Vec::new();
        let walker = WalkBuilder::new(&self.root)
            .hidden(false)
            .parents(false)
            .git_global(false)
            .git_ignore(true)
            .git_exclude(true)
            .ignore(true)
            .require_git(false)
            .follow_links(false)
            .sort_by_file_path(Path::cmp)
            .build();

        for entry in walker {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    // A single unreadable directory must not abort the scan. The
                    // walker error's display text names the offending path.
                    walk_errors.push(error.to_string());
                    continue;
                }
            };
            let Some(file_type) = entry.file_type() else {
                continue;
            };
            if !file_type.is_file() {
                continue;
            }
            let path = entry.path();
            let Ok(relative) = path.strip_prefix(&self.root) else {
                continue;
            };
            if relative.components().any(|component| {
                RESERVED
                    .iter()
                    .any(|reserved| component.as_os_str() == *reserved)
            }) {
                continue;
            }
            paths.push(relative.to_path_buf());
        }

        paths.sort();
        paths.dedup();

        let mut report = LoadReport::default();
        for relative in paths {
            let path = self.root.join(&relative);
            let key = relative.to_string_lossy().replace('\\', "/");
            match self.inspect(&path) {
                Ok((bytes, language, hash, _text)) => report.files.push(SourceFile {
                    path: key,
                    bytes,
                    language,
                    hash,
                }),
                Err(reason) => report.skipped.push(SkippedFile { path: key, reason }),
            }
        }
        for message in walk_errors {
            report.skipped.push(SkippedFile {
                path: "<walk>".to_string(),
                reason: SkipReason::Unreadable { message },
            });
        }
        report
            .skipped
            .sort_by(|left, right| left.path.cmp(&right.path));
        Ok(report)
    }

    /// Reads one file that the scan accepted.
    pub fn read(&self, relative: &str) -> Result<String, RagError> {
        let path = self.root.join(relative);
        match self.inspect(&path) {
            Ok((_bytes, _language, _hash, text)) => Ok(text),
            Err(reason) => Err(RagError::io(
                path,
                std::io::Error::other(format!("file is not indexable: {reason:?}")),
            )),
        }
    }

    fn inspect(&self, path: &Path) -> Result<(u64, Language, String, String), SkipReason> {
        let metadata = std::fs::metadata(path).map_err(|error| SkipReason::Unreadable {
            message: error.to_string(),
        })?;
        if metadata.len() > self.max_file_bytes {
            return Err(SkipReason::TooLarge {
                bytes: metadata.len(),
                limit: self.max_file_bytes,
            });
        }

        let file = std::fs::File::open(path).map_err(|error| SkipReason::Unreadable {
            message: error.to_string(),
        })?;
        let mut bytes = Vec::with_capacity(metadata.len() as usize);
        file.take(self.max_file_bytes.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|error| SkipReason::Unreadable {
                message: error.to_string(),
            })?;
        if bytes.len() as u64 > self.max_file_bytes {
            return Err(SkipReason::TooLarge {
                bytes: bytes.len() as u64,
                limit: self.max_file_bytes,
            });
        }
        if bytes.iter().take(8_192).any(|byte| *byte == 0) {
            return Err(SkipReason::Binary);
        }
        let text = String::from_utf8(bytes).map_err(|_| SkipReason::NotUtf8)?;
        let hash = blake3::hash(text.as_bytes()).to_hex().to_string();
        Ok((metadata.len(), Language::from_path(path), hash, text))
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn write(root: &Path, relative: &str, bytes: &[u8]) {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("parent");
        }
        std::fs::write(path, bytes).expect("write");
    }

    #[test]
    fn the_scan_is_sorted_and_skips_ignored_files() {
        let root = tempfile::tempdir().expect("root");
        write(root.path(), "b.rs", b"fn b() {}");
        write(root.path(), "a.rs", b"fn a() {}");
        write(root.path(), "ignored.txt", b"secret");
        write(root.path(), ".gitignore", b"ignored.txt\n");
        write(root.path(), ".git/config", b"[core]");
        write(root.path(), ".ramharness/memory.md", b"memory");
        write(root.path(), "sub/c.md", b"# heading");

        let report = Loader::new(root.path()).scan().expect("scan");
        let paths: Vec<&str> = report.files.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(paths, vec![".gitignore", "a.rs", "b.rs", "sub/c.md"]);
        let language = |path: &str| {
            report
                .files
                .iter()
                .find(|file| file.path == path)
                .map(|file| file.language)
        };
        assert_eq!(language("a.rs"), Some(Language::Rust));
        assert_eq!(language("sub/c.md"), Some(Language::Markdown));
        assert_eq!(language(".gitignore"), Some(Language::Text));
        assert!(report.skipped.is_empty());
    }

    #[test]
    fn binary_and_oversized_files_are_reported() {
        let root = tempfile::tempdir().expect("root");
        write(root.path(), "binary.bin", &[0u8, 1, 2, 3]);
        write(root.path(), "big.txt", &[b'a'; 64]);
        write(root.path(), "ok.txt", b"fine");

        let report = Loader::new(root.path())
            .with_max_file_bytes(32)
            .scan()
            .expect("scan");
        let paths: Vec<&str> = report.files.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(paths, vec!["ok.txt"]);
        let reasons: Vec<(&str, &str)> = report
            .skipped
            .iter()
            .map(|file| (file.path.as_str(), file.reason.as_str()))
            .collect();
        assert_eq!(
            reasons,
            vec![("big.txt", "too-large"), ("binary.bin", "binary")]
        );
    }

    #[test]
    fn a_non_utf8_file_is_skipped() {
        let root = tempfile::tempdir().expect("root");
        write(root.path(), "latin1.txt", &[0xff, 0xfe, 0x41]);
        let report = Loader::new(root.path()).scan().expect("scan");
        assert!(report.files.is_empty());
        assert_eq!(report.skipped[0].reason, SkipReason::NotUtf8);
    }

    #[test]
    fn the_hash_is_the_blake3_of_the_bytes() {
        let root = tempfile::tempdir().expect("root");
        write(root.path(), "a.rs", b"fn a() {}");
        let report = Loader::new(root.path()).scan().expect("scan");
        assert_eq!(
            report.files[0].hash,
            blake3::hash(b"fn a() {}").to_hex().to_string()
        );
        assert_eq!(report.files[0].bytes, 9);
    }

    #[test]
    fn read_returns_the_same_text() {
        let root = tempfile::tempdir().expect("root");
        write(root.path(), "a.rs", b"fn a() {}");
        let loader = Loader::new(root.path());
        assert_eq!(loader.read("a.rs").expect("read"), "fn a() {}");
    }
}
