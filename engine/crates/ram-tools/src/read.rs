//! `read`: numbered text lines with a bounded window. PDF and office files
//! read as their text (see `document`).

use std::path::PathBuf;

use crate::error::ToolErrorCode;
use crate::error::ToolFailure;
use crate::reduce::looks_binary;
use crate::spec::Limits;

/// The most lines one read may ask for.
pub const MAX_LINES: usize = 5000;

/// A normalized read request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadRequest {
    pub path: PathBuf,
    /// 1-based first line.
    pub offset: usize,
    pub limit: usize,
    /// No range was asked for: a long file of code is told by its outline.
    /// 16 of 449 reads brought in a whole long file, and carrying those made
    /// up a tenth of all input (coding runs, December 2026).
    pub outline: bool,
}

/// Reads a text file and renders numbered lines.
pub fn read(request: &ReadRequest, limits: &Limits) -> Result<(String, bool), ToolFailure> {
    let metadata = std::fs::metadata(&request.path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            ToolFailure::new(
                ToolErrorCode::NotFound,
                format!("{} does not exist", request.path.display()),
                "List the directory with list_dir or glob to find the right path.",
            )
        } else {
            ToolFailure::io(&request.path, &error)
        }
    })?;
    if metadata.is_dir() {
        return Err(ToolFailure::new(
            ToolErrorCode::NotAFile,
            format!("{} is a directory", request.path.display()),
            "Use list_dir or glob to inspect a directory.",
        ));
    }

    let bytes =
        std::fs::read(&request.path).map_err(|error| ToolFailure::io(&request.path, &error))?;
    let document = crate::document::text_of(&request.path, &bytes).transpose()?;
    if document.is_none() && looks_binary(&bytes) {
        return Err(ToolFailure::new(
            ToolErrorCode::Unsupported,
            format!("{} looks like a binary file", request.path.display()),
            "Use bash with `xxd`, `od` or `file` to inspect binary data.",
        ));
    }
    let outline = request.outline && document.is_none();
    let mut text = document.unwrap_or_else(|| String::from_utf8_lossy(&bytes).into_owned());
    // A notebook reads as its cells and outputs, not its JSON.
    if crate::notebook::is_notebook(&request.path)
        && let Some(rendered) = crate::notebook::render(&text)
    {
        text = rendered;
    }
    let lines: Vec<&str> = text.lines().collect();
    let total = lines.len();
    if total == 0 {
        return Ok((format!("{} is empty", request.path.display()), false));
    }

    if outline
        && total <= MAX_LINES
        && let Some(outline) = crate::definition::outline(&text)
    {
        return Ok((
            format!(
                "{} is long: {total} lines. Its definitions:\n{outline}[Read the part you need with offset and limit; limit={total} shows all of it.]\n",
                request.path.display()
            ),
            true,
        ));
    }

    let start = request.offset.saturating_sub(1).min(total);
    let mut end = start.saturating_add(request.limit).min(total);
    let mut body = String::new();
    // Stop on a whole line, so the next read can go on from there.
    let budget = limits.max_output_bytes.saturating_sub(1024);
    for (index, line) in lines.iter().enumerate().take(end).skip(start) {
        let line = truncate_line(line, limits.max_line_chars);
        if !body.is_empty() && body.len() + line.len() > budget {
            end = index;
            break;
        }
        body.push_str(&format!("{}\t{line}\n", index + 1));
    }
    let mut output = format!(
        "{} (lines {}-{end} of {total})\n{body}",
        request.path.display(),
        start + 1,
    );
    let truncated = end < total || start > 0;
    if crate::document::is_word(&request.path) {
        output.push_str("[`edit` changes this text in the document and keeps its look.]\n");
    }
    if end < total {
        output.push_str(&format!(
            "... [{} more lines; call read again with offset={}]",
            total - end,
            end + 1
        ));
    }
    Ok((output, truncated))
}

pub(crate) fn truncate_line(line: &str, max_chars: usize) -> String {
    if line.chars().count() <= max_chars {
        return line.to_string();
    }
    let mut truncated: String = line.chars().take(max_chars).collect();
    truncated.push_str(" ... [line truncated]");
    truncated
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn limits() -> Limits {
        Limits::default()
    }

    #[test]
    fn reads_a_window_with_line_numbers() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("notes.txt");
        std::fs::write(&path, "one\ntwo\nthree\nfour").expect("write");
        let request = ReadRequest {
            path,
            offset: 2,
            limit: 2,
            outline: false,
        };
        let (output, truncated) = read(&request, &limits()).expect("read");
        assert!(truncated);
        assert!(output.contains("lines 2-3 of 4"));
        assert!(output.contains("\n2\ttwo"));
        assert!(output.contains("\n3\tthree"));
        assert!(!output.contains("four"));
    }

    #[test]
    fn a_long_read_stops_on_a_whole_line() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("long.txt");
        std::fs::write(&path, format!("{}\n", "x".repeat(99)).repeat(1000)).expect("write");
        let request = ReadRequest {
            path,
            offset: 1,
            limit: 2000,
            outline: false,
        };
        let (output, truncated) = read(&request, &limits()).expect("read");
        assert!(truncated);
        assert!(output.len() < limits().max_output_bytes);
        let next = output.rsplit("offset=").next().expect("hint");
        assert!(output.contains("of 1000)"), "{next}");
        assert!(!output.contains("[line truncated]"));
    }

    #[test]
    fn a_directory_is_not_a_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let request = ReadRequest {
            path: dir.path().to_path_buf(),
            offset: 1,
            limit: 10,
            outline: false,
        };
        let failure = read(&request, &limits()).expect_err("directory");
        assert_eq!(failure.code, ToolErrorCode::NotAFile);
    }

    #[test]
    fn binary_files_are_refused_with_a_remedy() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("image.bin");
        std::fs::write(&path, b"\x89PNG\0\0\0").expect("write");
        let request = ReadRequest {
            path,
            offset: 1,
            limit: 10,
            outline: false,
        };
        let failure = read(&request, &limits()).expect_err("binary");
        assert_eq!(failure.code, ToolErrorCode::Unsupported);
        assert!(failure.remedy.contains("xxd"));
    }

    #[test]
    fn long_lines_are_truncated() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("long.txt");
        std::fs::write(&path, "x".repeat(100)).expect("write");
        let mut limits = limits();
        limits.max_line_chars = 10;
        let request = ReadRequest {
            path,
            offset: 1,
            limit: 1,
            outline: false,
        };
        let (output, _) = read(&request, &limits).expect("read");
        assert!(output.contains("[line truncated]"));
    }
}
