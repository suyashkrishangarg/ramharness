//! The snapshot manifest.
//!
//! A manifest lists every checkpointed file with its mode, git blob id and
//! size, plus the empty directories that git itself cannot represent. It is
//! stored as a single blob in the shadow repository, so a commit is enough to
//! recover a complete checkpoint.
//!
//! Paths are workspace-relative, `/`-separated and hex-encoded on disk. Hex
//! keeps names with spaces, quotes or newlines unambiguous and avoids any
//! escaping rules.

use std::path::Component;
use std::path::Path;

use crate::error::CheckpointError;

/// The first line of an encoded manifest.
pub const MANIFEST_MAGIC: &str = "RAMHARNESS-CHECKPOINT";
/// The manifest format version.
pub const MANIFEST_VERSION: u32 = 1;

/// How a checkpointed entry is stored and restored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FileMode {
    /// A regular, non-executable file (`100644`).
    File,
    /// A regular executable file (`100755`).
    Executable,
    /// A symbolic link (`120000`); the blob holds the link target.
    Symlink,
}

impl FileMode {
    /// The git tree mode as an octal string.
    pub fn octal(self) -> &'static str {
        match self {
            Self::File => "100644",
            Self::Executable => "100755",
            Self::Symlink => "120000",
        }
    }

    /// Parses the octal spelling used in the manifest.
    pub fn parse(text: &str) -> Result<Self, CheckpointError> {
        match text {
            "100644" => Ok(Self::File),
            "100755" => Ok(Self::Executable),
            "120000" => Ok(Self::Symlink),
            other => Err(CheckpointError::Corrupt(format!(
                "unknown file mode `{other}`"
            ))),
        }
    }

    pub fn is_symlink(self) -> bool {
        self == Self::Symlink
    }
}

/// One checkpointed file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    /// Workspace-relative path with `/` separators.
    pub path: String,
    pub mode: FileMode,
    /// The git blob id holding the exact bytes.
    pub blob: String,
    /// The size of the blob in bytes.
    pub size: u64,
}

/// Everything a checkpoint covers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Manifest {
    files: Vec<FileEntry>,
    empty_dirs: Vec<String>,
}

impl Manifest {
    /// Builds a manifest with sorted, unique entries.
    pub fn new(
        mut files: Vec<FileEntry>,
        mut empty_dirs: Vec<String>,
    ) -> Result<Self, CheckpointError> {
        files.sort_by(|left, right| left.path.cmp(&right.path));
        empty_dirs.sort();
        empty_dirs.dedup();
        let manifest = Self { files, empty_dirs };
        manifest.validate()?;
        Ok(manifest)
    }

    pub fn files(&self) -> &[FileEntry] {
        &self.files
    }

    pub fn empty_dirs(&self) -> &[String] {
        &self.empty_dirs
    }

    pub fn file(&self, path: &str) -> Option<&FileEntry> {
        self.files
            .binary_search_by(|entry| entry.path.as_str().cmp(path))
            .ok()
            .map(|index| &self.files[index])
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    pub fn len(&self) -> usize {
        self.files.len()
    }

    /// The sum of the recorded file sizes.
    pub fn total_bytes(&self) -> u64 {
        self.files
            .iter()
            .fold(0u64, |total, entry| total.saturating_add(entry.size))
    }

    /// Rejects a manifest that could write outside the workspace or that is
    /// not in canonical order.
    pub fn validate(&self) -> Result<(), CheckpointError> {
        let mut previous: Option<&str> = None;
        for entry in &self.files {
            validate_relative(&entry.path)?;
            if !is_oid(&entry.blob) {
                return Err(CheckpointError::Corrupt(format!(
                    "invalid blob id `{}` for {}",
                    entry.blob, entry.path
                )));
            }
            if previous.is_some_and(|path| path >= entry.path.as_str()) {
                return Err(CheckpointError::Corrupt(format!(
                    "manifest paths are not unique and sorted at {}",
                    entry.path
                )));
            }
            previous = Some(&entry.path);
        }
        let mut previous: Option<&str> = None;
        for dir in &self.empty_dirs {
            validate_relative(dir)?;
            if previous.is_some_and(|path| path >= dir.as_str()) {
                return Err(CheckpointError::Corrupt(format!(
                    "manifest directories are not unique and sorted at {dir}"
                )));
            }
            previous = Some(dir);
        }
        Ok(())
    }

    /// Encodes the manifest as bytes for the shadow object store.
    pub fn encode(&self) -> Vec<u8> {
        use std::fmt::Write as _;

        let mut text = String::with_capacity(64 + self.files.len() * 96);
        let _ = writeln!(text, "{MANIFEST_MAGIC} {MANIFEST_VERSION}");
        let _ = writeln!(text, "files {}", self.files.len());
        for entry in &self.files {
            let _ = writeln!(
                text,
                "{} {} {} {}",
                entry.mode.octal(),
                entry.blob,
                entry.size,
                hex_encode(entry.path.as_bytes())
            );
        }
        let _ = writeln!(text, "dirs {}", self.empty_dirs.len());
        for dir in &self.empty_dirs {
            let _ = writeln!(text, "{}", hex_encode(dir.as_bytes()));
        }
        text.into_bytes()
    }

    /// Decodes a manifest written by [`Self::encode`].
    pub fn decode(bytes: &[u8]) -> Result<Self, CheckpointError> {
        let text = std::str::from_utf8(bytes)
            .map_err(|error| CheckpointError::Corrupt(format!("manifest is not UTF-8: {error}")))?;
        let mut lines = text.lines();
        let header = lines
            .next()
            .ok_or_else(|| CheckpointError::Corrupt("manifest is empty".to_string()))?;
        if header != format!("{MANIFEST_MAGIC} {MANIFEST_VERSION}") {
            return Err(CheckpointError::Corrupt(format!(
                "unknown manifest header `{header}`"
            )));
        }
        let file_count = count_line(lines.next(), "files")?;
        // A corrupt count must not reserve gigabytes before the first missing
        // line is noticed; the vector grows as lines are decoded.
        let mut files = Vec::with_capacity(file_count.min(4096));
        for _ in 0..file_count {
            let line = lines
                .next()
                .ok_or_else(|| CheckpointError::Corrupt("manifest ends mid-file".to_string()))?;
            files.push(decode_file(line)?);
        }
        let dir_count = count_line(lines.next(), "dirs")?;
        let mut empty_dirs = Vec::with_capacity(dir_count.min(4096));
        for _ in 0..dir_count {
            let line = lines
                .next()
                .ok_or_else(|| CheckpointError::Corrupt("manifest ends mid-dir".to_string()))?;
            empty_dirs.push(decode_path(line)?);
        }
        if lines.next().is_some() {
            return Err(CheckpointError::Corrupt(
                "manifest has trailing data".to_string(),
            ));
        }
        Self::new(files, empty_dirs)
    }
}

fn count_line(line: Option<&str>, label: &str) -> Result<usize, CheckpointError> {
    let line =
        line.ok_or_else(|| CheckpointError::Corrupt(format!("manifest is missing `{label}`")))?;
    let value = line
        .strip_prefix(label)
        .and_then(|rest| rest.strip_prefix(' '))
        .ok_or_else(|| CheckpointError::Corrupt(format!("expected `{label} N`, got `{line}`")))?;
    value
        .parse()
        .map_err(|_| CheckpointError::Corrupt(format!("invalid count in `{line}`")))
}

fn decode_file(line: &str) -> Result<FileEntry, CheckpointError> {
    let mut parts = line.split(' ');
    let mode = parts
        .next()
        .ok_or_else(|| CheckpointError::Corrupt(format!("invalid file line `{line}`")))?;
    let blob = parts
        .next()
        .ok_or_else(|| CheckpointError::Corrupt(format!("invalid file line `{line}`")))?;
    let size = parts
        .next()
        .ok_or_else(|| CheckpointError::Corrupt(format!("invalid file line `{line}`")))?;
    let path = parts
        .next()
        .ok_or_else(|| CheckpointError::Corrupt(format!("invalid file line `{line}`")))?;
    if parts.next().is_some() {
        return Err(CheckpointError::Corrupt(format!(
            "invalid file line `{line}`"
        )));
    }
    Ok(FileEntry {
        path: decode_path(path)?,
        mode: FileMode::parse(mode)?,
        blob: blob.to_string(),
        size: size
            .parse()
            .map_err(|_| CheckpointError::Corrupt(format!("invalid size in `{line}`")))?,
    })
}

fn decode_path(text: &str) -> Result<String, CheckpointError> {
    let bytes = hex_decode(text)?;
    String::from_utf8(bytes)
        .map_err(|_| CheckpointError::Corrupt(format!("path `{text}` is not UTF-8")))
}

/// Rejects absolute paths, parent traversal, drive prefixes and the reserved
/// engine directories. The manifest is data, so every path is validated before
/// it can reach the filesystem.
pub fn validate_relative(path: &str) -> Result<(), CheckpointError> {
    let unsafe_path = || CheckpointError::UnsafePath {
        path: path.to_string(),
    };
    if path.is_empty() || path.contains('\0') {
        return Err(unsafe_path());
    }
    if cfg!(windows) && path.contains(':') {
        return Err(unsafe_path());
    }
    if path.starts_with('/') || path.starts_with('\\') {
        return Err(unsafe_path());
    }
    if path.split(['/', '\\']).any(str::is_empty) {
        return Err(unsafe_path());
    }
    for component in Path::new(path).components() {
        match component {
            Component::Normal(_) => {}
            _ => return Err(unsafe_path()),
        }
    }
    let first = path
        .split(['/', '\\'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if matches!(first.as_str(), ".git" | ".jj" | ".ram" | ".ramharness") {
        return Err(unsafe_path());
    }
    Ok(())
}

pub(crate) fn is_oid(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn hex_encode(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        text.push(DIGITS[(byte >> 4) as usize] as char);
        text.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    text
}

fn hex_decode(text: &str) -> Result<Vec<u8>, CheckpointError> {
    if !text.len().is_multiple_of(2) {
        return Err(CheckpointError::Corrupt(format!(
            "odd-length hex string `{text}`"
        )));
    }
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len() / 2);
    for [high, low] in bytes.as_chunks::<2>().0 {
        let high = hex_value(*high)
            .ok_or_else(|| CheckpointError::Corrupt(format!("invalid hex string `{text}`")))?;
        let low = hex_value(*low)
            .ok_or_else(|| CheckpointError::Corrupt(format!("invalid hex string `{text}`")))?;
        decoded.push((high << 4) | low);
    }
    Ok(decoded)
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn entry(path: &str, mode: FileMode) -> FileEntry {
        FileEntry {
            path: path.to_string(),
            mode,
            blob: "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391".to_string(),
            size: 0,
        }
    }

    #[test]
    fn a_manifest_round_trips() {
        let manifest = Manifest::new(
            vec![
                entry("a.txt", FileMode::File),
                entry("dir/b.rs", FileMode::Executable),
                entry("link", FileMode::Symlink),
            ],
            vec!["empty".to_string(), "nested/empty".to_string()],
        )
        .expect("manifest");

        let decoded = Manifest::decode(&manifest.encode()).expect("decode");

        assert_eq!(decoded, manifest);
        assert_eq!(decoded.len(), 3);
        assert_eq!(decoded.total_bytes(), 0);
        assert_eq!(
            decoded.file("dir/b.rs").map(|entry| entry.mode),
            Some(FileMode::Executable)
        );
        assert_eq!(decoded.file("missing"), None);
    }

    #[test]
    fn names_with_spaces_and_unicode_round_trip() {
        let manifest = Manifest::new(
            vec![
                entry("sp ace/uni cøde.txt", FileMode::File),
                entry("文件.md", FileMode::File),
            ],
            Vec::new(),
        )
        .expect("manifest");
        let decoded = Manifest::decode(&manifest.encode()).expect("decode");
        assert_eq!(decoded, manifest);
    }

    #[test]
    fn parent_traversal_is_rejected() {
        for path in ["../outside", "a/../../outside", "/absolute", "\\absolute"] {
            assert!(
                matches!(
                    validate_relative(path),
                    Err(CheckpointError::UnsafePath { .. })
                ),
                "{path}"
            );
        }
    }

    #[test]
    fn reserved_directories_are_rejected() {
        for path in [
            ".git/config",
            ".GIT/hooks/pre-commit",
            ".ramharness/state",
            ".ram/config",
        ] {
            assert!(
                matches!(
                    validate_relative(path),
                    Err(CheckpointError::UnsafePath { .. })
                ),
                "{path}"
            );
        }
    }

    #[test]
    fn a_drive_relative_path_is_rejected_on_windows() {
        if cfg!(windows) {
            assert!(matches!(
                validate_relative("C:file"),
                Err(CheckpointError::UnsafePath { .. })
            ));
        }
    }

    #[test]
    fn a_manifest_with_duplicate_paths_is_rejected() {
        let error = Manifest::new(
            vec![
                entry("a.txt", FileMode::File),
                entry("a.txt", FileMode::File),
            ],
            Vec::new(),
        )
        .expect_err("duplicate");
        assert!(matches!(error, CheckpointError::Corrupt(_)));
    }

    #[test]
    fn a_manifest_with_a_bad_blob_id_is_rejected() {
        let mut file = entry("a.txt", FileMode::File);
        file.blob = "not-a-blob".to_string();
        let error = Manifest::new(vec![file], Vec::new()).expect_err("bad blob");
        assert!(matches!(error, CheckpointError::Corrupt(_)));
    }

    #[test]
    fn a_bad_header_is_rejected() {
        let error = Manifest::decode(b"OTHER 1\nfiles 0\ndirs 0\n").expect_err("header");
        assert!(matches!(error, CheckpointError::Corrupt(_)));
    }

    #[test]
    fn trailing_data_is_rejected() {
        let manifest = Manifest::default();
        let mut bytes = manifest.encode();
        bytes.extend_from_slice(b"extra\n");
        assert!(matches!(
            Manifest::decode(&bytes),
            Err(CheckpointError::Corrupt(_))
        ));
    }

    #[test]
    fn a_truncated_manifest_is_rejected() {
        let manifest =
            Manifest::new(vec![entry("a.txt", FileMode::File)], Vec::new()).expect("manifest");
        let bytes = manifest.encode();
        let truncated = &bytes[..bytes.len() - 8];
        assert!(matches!(
            Manifest::decode(truncated),
            Err(CheckpointError::Corrupt(_))
        ));
    }

    #[test]
    fn a_huge_file_count_is_rejected_without_reserving_it() {
        let error = Manifest::decode(b"RAMHARNESS-CHECKPOINT 1\nfiles 999999999\ndirs 0\n")
            .expect_err("huge count");
        assert!(matches!(error, CheckpointError::Corrupt(_)));
    }

    #[test]
    fn file_modes_round_trip() {
        for mode in [FileMode::File, FileMode::Executable, FileMode::Symlink] {
            assert_eq!(FileMode::parse(mode.octal()), Ok(mode));
        }
        assert!(FileMode::parse("100600").is_err());
    }

    #[test]
    fn hex_round_trips() {
        for bytes in [b"".as_slice(), b"a", b"\x00\xff\x10"] {
            assert_eq!(hex_decode(&hex_encode(bytes)).expect("hex"), bytes);
        }
        assert!(hex_decode("abc").is_err());
        assert!(hex_decode("zz").is_err());
    }
}
