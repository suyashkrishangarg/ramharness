//! Text decoding, line-ending preservation and atomic replacement.
//!
//! The edit tools operate on decoded text normalized to `\n`, then re-encode
//! with the file's original BOM, encoding and dominant line ending. Writes go
//! through a temporary file in the target directory and an atomic rename, so a
//! crash or a failed write never leaves a half-written target.

use std::io::Write;
use std::path::Path;

use crate::error::ToolErrorCode;
use crate::error::ToolFailure;
use crate::reduce::looks_binary;

/// The encoding detected from a BOM.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Utf16Le,
    Utf16Be,
}

/// A file's dominant line ending.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Eol {
    Lf,
    CrLf,
    Cr,
}

impl Eol {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Lf => "\n",
            Self::CrLf => "\r\n",
            Self::Cr => "\r",
        }
    }
}

/// Decoded text plus everything needed to write it back byte-compatibly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedText {
    /// Text with `\n` line endings and the BOM removed.
    pub text: String,
    pub encoding: Encoding,
    pub bom: bool,
    pub eol: Eol,
    pub original_len: usize,
}

impl DecodedText {
    /// Re-encodes `text` with the original BOM, encoding and line ending.
    pub fn encode(&self, text: &str) -> Vec<u8> {
        let normalized = normalize_newlines(text);
        let converted = if self.eol == Eol::Lf {
            normalized
        } else {
            normalized.replace('\n', self.eol.as_str())
        };
        let mut bytes = Vec::with_capacity(converted.len() + 3);
        if self.bom {
            match self.encoding {
                Encoding::Utf8 => bytes.extend_from_slice(&[0xEF, 0xBB, 0xBF]),
                Encoding::Utf16Le => bytes.extend_from_slice(&[0xFF, 0xFE]),
                Encoding::Utf16Be => bytes.extend_from_slice(&[0xFE, 0xFF]),
            }
        }
        match self.encoding {
            Encoding::Utf8 => bytes.extend_from_slice(converted.as_bytes()),
            Encoding::Utf16Le => {
                for unit in converted.encode_utf16() {
                    bytes.extend_from_slice(&unit.to_le_bytes());
                }
            }
            Encoding::Utf16Be => {
                for unit in converted.encode_utf16() {
                    bytes.extend_from_slice(&unit.to_be_bytes());
                }
            }
        }
        bytes
    }
}

/// Reads a text file and decodes it.
pub fn read_text(path: &Path, max_bytes: usize) -> Result<DecodedText, ToolFailure> {
    let metadata = std::fs::metadata(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            ToolFailure::new(
                ToolErrorCode::NotFound,
                format!("{} does not exist", path.display()),
                "Use glob or list_dir to find the right path, or apply_patch Add File to create it.",
            )
        } else {
            ToolFailure::io(path, &error)
        }
    })?;
    if metadata.is_dir() {
        return Err(ToolFailure::new(
            ToolErrorCode::NotAFile,
            format!("{} is a directory", path.display()),
            "Pass a file path, not a directory.",
        ));
    }
    let len = usize::try_from(metadata.len()).unwrap_or(usize::MAX);
    if len > max_bytes {
        return Err(ToolFailure::new(
            ToolErrorCode::Unsupported,
            format!(
                "{} is {len} bytes, larger than the {max_bytes}-byte edit limit",
                path.display()
            ),
            "Split the file, or use a shell tool for a very large rewrite.",
        ));
    }
    let bytes = std::fs::read(path).map_err(|error| ToolFailure::io(path, &error))?;
    decode(&bytes, path)
}

/// Decodes UTF-8 or BOM-marked UTF-16 text.
pub fn decode(bytes: &[u8], path: &Path) -> Result<DecodedText, ToolFailure> {
    let (encoding, bom, body) = if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        (Encoding::Utf8, true, &bytes[3..])
    } else if bytes.starts_with(&[0xFF, 0xFE]) {
        (Encoding::Utf16Le, true, &bytes[2..])
    } else if bytes.starts_with(&[0xFE, 0xFF]) {
        (Encoding::Utf16Be, true, &bytes[2..])
    } else {
        (Encoding::Utf8, false, bytes)
    };

    if encoding == Encoding::Utf8 && looks_binary(body) {
        return Err(ToolFailure::new(
            ToolErrorCode::Unsupported,
            format!("{} looks like a binary file", path.display()),
            crate::document::binary_remedy(path),
        ));
    }

    let decoded = match encoding {
        Encoding::Utf8 => std::str::from_utf8(body)
            .map_err(|error| {
                ToolFailure::new(
                    ToolErrorCode::Unsupported,
                    format!("{} is not valid UTF-8: {error}", path.display()),
                    "Convert the file to UTF-8 or UTF-16 with a BOM, then retry.",
                )
            })?
            .to_string(),
        Encoding::Utf16Le => decode_utf16(encoding_rs::UTF_16LE, body, path)?,
        Encoding::Utf16Be => decode_utf16(encoding_rs::UTF_16BE, body, path)?,
    };

    let eol = dominant_eol(&decoded);
    Ok(DecodedText {
        text: normalize_newlines(&decoded),
        encoding,
        bom,
        eol,
        original_len: bytes.len(),
    })
}

fn decode_utf16(
    encoding: &'static encoding_rs::Encoding,
    body: &[u8],
    path: &Path,
) -> Result<String, ToolFailure> {
    let (text, had_errors) = encoding.decode_without_bom_handling(body);
    if had_errors {
        return Err(ToolFailure::new(
            ToolErrorCode::Unsupported,
            format!("{} contains invalid UTF-16", path.display()),
            "Re-save the file as UTF-8 or valid UTF-16, then retry.",
        ));
    }
    Ok(text.into_owned())
}

/// Converts CRLF and lone CR to LF.
pub fn normalize_newlines(text: &str) -> String {
    if !text.contains('\r') {
        return text.to_string();
    }
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// Picks the most common line ending; ties prefer CRLF, then LF.
pub fn dominant_eol(text: &str) -> Eol {
    let bytes = text.as_bytes();
    let mut crlf = 0usize;
    let mut lf = 0usize;
    let mut cr = 0usize;
    let mut index = 0usize;
    while index < bytes.len() {
        match bytes[index] {
            b'\r' if bytes.get(index + 1) == Some(&b'\n') => {
                crlf += 1;
                index += 2;
            }
            b'\r' => {
                cr += 1;
                index += 1;
            }
            b'\n' => {
                lf += 1;
                index += 1;
            }
            _ => index += 1,
        }
    }
    if crlf >= lf && crlf >= cr && crlf > 0 {
        Eol::CrLf
    } else if cr > lf && cr > 0 {
        Eol::Cr
    } else {
        Eol::Lf
    }
}

/// The temporary file that will become `path`. It is not left as private as temporary files are by
/// default: a file being replaced keeps its permissions, and a new one gets what any program's new
/// file gets (0666 less the umask), so that a web server can read a page and a teammate a file.
pub(crate) fn temp_beside(path: &Path, parent: &Path) -> std::io::Result<tempfile::NamedTempFile> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let existing = std::fs::metadata(path).ok().map(|data| data.permissions());
        let asked = existing
            .as_ref()
            .map_or(0o666, |mode| mode.mode() & 0o777 | 0o600);
        let temp = tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(asked))
            .tempfile_in(parent)?;
        if let Some(mode) = existing {
            let _ = temp.as_file().set_permissions(mode);
        }
        Ok(temp)
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        tempfile::NamedTempFile::new_in(parent)
    }
}

/// Replaces a file atomically with a temporary file and rename.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), ToolFailure> {
    let parent = path.parent().ok_or_else(|| {
        ToolFailure::new(
            ToolErrorCode::InvalidArguments,
            format!("{} has no parent directory", path.display()),
            "Pass a file path inside the workspace.",
        )
    })?;
    std::fs::create_dir_all(parent).map_err(|error| ToolFailure::io(parent, &error))?;
    let mut temp = temp_beside(path, parent).map_err(|error| {
        ToolFailure::new(
            ToolErrorCode::Io,
            format!(
                "could not create a temporary file in {}: {error}",
                parent.display()
            ),
            "Check that the directory is writable, then retry.",
        )
    })?;
    temp.write_all(bytes)
        .map_err(|error| ToolFailure::io(temp.path(), &error))?;
    temp.as_file()
        .sync_all()
        .map_err(|error| ToolFailure::io(temp.path(), &error))?;
    temp.persist(path).map_err(|error| {
        ToolFailure::new(
            ToolErrorCode::Io,
            format!("could not replace {}: {}", path.display(), error.error),
            "Check that the file is not open or read-only, then retry.",
        )
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[cfg(unix)]
    #[test]
    fn a_new_file_can_be_read_by_others_and_an_old_one_keeps_its_mode() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        let plain = dir.path().join("plain");
        std::fs::write(&plain, "x").unwrap();
        let page = dir.path().join("index.html");
        write_atomic(&page, b"hello").unwrap();
        assert_eq!(mode(&page), mode(&plain));
        for kept in [0o600, 0o755] {
            std::fs::set_permissions(&page, std::fs::Permissions::from_mode(kept)).unwrap();
            write_atomic(&page, b"again").unwrap();
            assert_eq!(mode(&page), kept);
        }
    }

    #[test]
    fn crlf_round_trips() {
        let decoded = decode(b"one\r\ntwo\r\n", Path::new("x.txt")).expect("decode");
        assert_eq!(decoded.eol, Eol::CrLf);
        assert_eq!(decoded.text, "one\ntwo\n");
        assert_eq!(decoded.encode(&decoded.text), b"one\r\ntwo\r\n");
    }

    #[test]
    fn utf8_bom_is_preserved() {
        let bytes = b"\xEF\xBB\xBFhello\n";
        let decoded = decode(bytes, Path::new("x.txt")).expect("decode");
        assert!(decoded.bom);
        assert_eq!(decoded.text, "hello\n");
        assert_eq!(decoded.encode("bye\n"), b"\xEF\xBB\xBFbye\n");
    }

    #[test]
    fn utf16_le_round_trips() {
        let mut bytes = vec![0xFF, 0xFE];
        for unit in "hi\r\n".encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        let decoded = decode(&bytes, Path::new("x.txt")).expect("decode");
        assert_eq!(decoded.encoding, Encoding::Utf16Le);
        assert_eq!(decoded.eol, Eol::CrLf);
        assert_eq!(decoded.text, "hi\n");
        assert_eq!(decoded.encode("bye\n"), {
            let mut expected = vec![0xFF, 0xFE];
            for unit in "bye\r\n".encode_utf16() {
                expected.extend_from_slice(&unit.to_le_bytes());
            }
            expected
        });
    }

    #[test]
    fn a_bare_cr_file_is_detected() {
        let decoded = decode(b"a\rb\r", Path::new("x.txt")).expect("decode");
        assert_eq!(decoded.eol, Eol::Cr);
        assert_eq!(decoded.text, "a\nb\n");
        assert_eq!(decoded.encode("a\nb\n"), b"a\rb\r");
    }

    #[test]
    fn mixed_line_endings_are_normalized_to_the_dominant_ending() {
        let decoded = decode(b"one\r\ntwo\nthree\n", Path::new("x.txt")).expect("decode");
        assert_eq!(decoded.eol, Eol::Lf);
        assert_eq!(decoded.encode(&decoded.text), b"one\ntwo\nthree\n");
    }

    #[test]
    fn atomic_write_replaces_without_leaving_the_old_content() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("note.txt");
        std::fs::write(&path, "old").expect("write");
        write_atomic(&path, b"new").expect("atomic");
        assert_eq!(std::fs::read(&path).expect("read"), b"new");
        let leftovers = std::fs::read_dir(dir.path())
            .expect("read dir")
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name() != "note.txt")
            .count();
        assert_eq!(leftovers, 0);
    }
}
