//! Syntax-aware chunking with exact byte and line citations.
//!
//! A chunk is a contiguous slice of the source file. `chunk_source` guarantees
//! `source[start_byte..end_byte] == text`, so a citation can always be verified
//! by re-reading the file. Tree-sitter supplies the boundaries for known
//! languages: top-level items are packed greedily up to `max_chars`, and an item
//! larger than the budget is split on line boundaries. Unknown or unparsable
//! files fall back to deterministic line windows.
//!
//! The chunker never calls a model and never depends on the clock, so the same
//! bytes always produce the same chunks. That is what makes a chunk hash a
//! stable identity across index rebuilds.

use std::path::Path;

use tree_sitter::Language as TsLanguage;
use tree_sitter::Parser;

use crate::error::RagError;

/// Identifies the chunking rules in an index generation.
pub const CHUNKER_VERSION: &str = "ramya-chunker-v1";

/// The default chunk budget, in characters.
pub const DEFAULT_MAX_CHARS: usize = 2_000;

/// The smallest accepted chunk budget. Smaller values make no sense for a
/// citation and risk pathological windows.
pub const MIN_MAX_CHARS: usize = 64;

/// A language with a tree-sitter grammar, or plain text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    Rust,
    Python,
    JavaScript,
    TypeScript,
    Tsx,
    Json,
    Bash,
    PowerShell,
    Markdown,
    Text,
}

impl Language {
    /// Detects a language from a file extension. Unknown files are text.
    pub fn from_path(path: impl AsRef<Path>) -> Self {
        let extension = path
            .as_ref()
            .extension()
            .and_then(|value| value.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        match extension.as_str() {
            "rs" => Self::Rust,
            "py" | "pyi" => Self::Python,
            "js" | "jsx" | "mjs" | "cjs" => Self::JavaScript,
            "ts" | "mts" | "cts" => Self::TypeScript,
            "tsx" => Self::Tsx,
            "json" => Self::Json,
            "sh" | "bash" => Self::Bash,
            "ps1" | "psm1" | "psd1" => Self::PowerShell,
            "md" | "markdown" => Self::Markdown,
            _ => Self::Text,
        }
    }

    /// The stable name used in the index and in citations.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rust => "rust",
            Self::Python => "python",
            Self::JavaScript => "javascript",
            Self::TypeScript => "typescript",
            Self::Tsx => "tsx",
            Self::Json => "json",
            Self::Bash => "bash",
            Self::PowerShell => "powershell",
            Self::Markdown => "markdown",
            Self::Text => "text",
        }
    }

    /// Parses the stable name written to the index.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "rust" => Some(Self::Rust),
            "python" => Some(Self::Python),
            "javascript" => Some(Self::JavaScript),
            "typescript" => Some(Self::TypeScript),
            "tsx" => Some(Self::Tsx),
            "json" => Some(Self::Json),
            "bash" => Some(Self::Bash),
            "powershell" => Some(Self::PowerShell),
            "markdown" => Some(Self::Markdown),
            "text" => Some(Self::Text),
            _ => None,
        }
    }

    /// The tree-sitter grammar, when one exists.
    pub fn grammar(self) -> Option<TsLanguage> {
        match self {
            Self::Rust => Some(tree_sitter_rust::LANGUAGE.into()),
            Self::Python => Some(tree_sitter_python::LANGUAGE.into()),
            Self::JavaScript => Some(tree_sitter_javascript::LANGUAGE.into()),
            Self::TypeScript => Some(tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into()),
            Self::Tsx => Some(tree_sitter_typescript::LANGUAGE_TSX.into()),
            Self::Json => Some(tree_sitter_json::LANGUAGE.into()),
            Self::Bash => Some(tree_sitter_bash::LANGUAGE.into()),
            Self::PowerShell => Some(tree_sitter_powershell::LANGUAGE.into()),
            Self::Markdown => Some(tree_sitter_md::LANGUAGE.into()),
            Self::Text => None,
        }
    }
}

/// The chunker budget.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChunkerConfig {
    /// The largest chunk, in characters. Clamped to [`MIN_MAX_CHARS`].
    pub max_chars: usize,
    /// Lines repeated at the start of the next window when a range is split on
    /// line boundaries. Tree-sitter packing does not overlap.
    pub overlap_lines: usize,
}

impl Default for ChunkerConfig {
    fn default() -> Self {
        Self {
            max_chars: DEFAULT_MAX_CHARS,
            overlap_lines: 0,
        }
    }
}

impl ChunkerConfig {
    fn budget(self) -> usize {
        self.max_chars.max(MIN_MAX_CHARS)
    }
}

/// One contiguous slice of a source file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    /// Zero-based position within the file's chunk list.
    pub ordinal: usize,
    /// One-based first line, inclusive.
    pub start_line: usize,
    /// One-based last line, inclusive.
    pub end_line: usize,
    pub start_byte: usize,
    pub end_byte: usize,
    pub text: String,
    /// blake3 of `text`, hex encoded.
    pub hash: String,
}

impl Chunk {
    pub fn tokens(&self) -> u64 {
        crate::estimate_tokens(&self.text)
    }
}

/// Splits one file into chunks.
pub fn chunk_source(
    path: &str,
    source: &str,
    language: Language,
    config: ChunkerConfig,
) -> Result<Vec<Chunk>, RagError> {
    if source.trim().is_empty() {
        return Ok(Vec::new());
    }
    let budget = config.budget();

    let ranges = match language.grammar() {
        Some(grammar) => parse_ranges(source, &grammar).unwrap_or_default(),
        None => Vec::new(),
    };

    let pieces = if ranges.is_empty() {
        line_windows(source, 0, source.len(), budget, config.overlap_lines)
    } else {
        pack_ranges(source, &ranges, budget, config.overlap_lines)
    };

    let mut chunks = Vec::with_capacity(pieces.len());
    for (start, end) in pieces {
        if let Some(chunk) = make_chunk(source, start, end, chunks.len()) {
            chunks.push(chunk);
        }
    }
    if chunks.is_empty() {
        // A parse can succeed with no usable ranges; never return nothing for a
        // non-empty file.
        for (start, end) in line_windows(source, 0, source.len(), budget, config.overlap_lines) {
            if let Some(chunk) = make_chunk(source, start, end, chunks.len()) {
                chunks.push(chunk);
            }
        }
    }
    let _ = path;
    Ok(chunks)
}

/// The top-level named child ranges of a parse, or `None` if parsing failed.
fn parse_ranges(source: &str, grammar: &TsLanguage) -> Option<Vec<(usize, usize)>> {
    let mut parser = Parser::new();
    parser.set_language(grammar).ok()?;
    let tree = parser.parse(source, None)?;
    let root = tree.root_node();
    let mut cursor = root.walk();
    let mut ranges = Vec::new();
    for node in root.named_children(&mut cursor) {
        if node.end_byte() > node.start_byte() {
            ranges.push((node.start_byte(), node.end_byte()));
        }
    }
    Some(ranges)
}

/// Packs consecutive ranges up to the budget, splitting oversized ranges.
fn pack_ranges(
    source: &str,
    ranges: &[(usize, usize)],
    budget: usize,
    overlap_lines: usize,
) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut current: Option<(usize, usize)> = None;

    for &(start, end) in ranges {
        if end <= start {
            continue;
        }
        if end - start > budget {
            if let Some(range) = current.take() {
                out.push(range);
            }
            out.extend(line_windows(source, start, end, budget, overlap_lines));
            continue;
        }
        match current {
            Some((window_start, _)) if end - window_start <= budget => {
                current = Some((window_start, end));
            }
            Some(range) => {
                out.push(range);
                current = Some((start, end));
            }
            None => current = Some((start, end)),
        }
    }

    if let Some(range) = current {
        out.push(range);
    }
    out
}

/// Deterministic line windows over a byte range.
fn line_windows(
    source: &str,
    start: usize,
    end: usize,
    budget: usize,
    overlap_lines: usize,
) -> Vec<(usize, usize)> {
    if end <= start {
        return Vec::new();
    }
    let mut lines: Vec<(usize, usize)> = Vec::new();
    let mut cursor = start;
    for line in source[start..end].split_inclusive('\n') {
        let line_start = cursor;
        cursor = cursor.saturating_add(line.len());
        lines.push((line_start, cursor));
    }
    if lines.is_empty() {
        return vec![(start, end)];
    }

    let mut out = Vec::new();
    let mut index = 0usize;
    while index < lines.len() {
        let window_start = lines[index].0;
        let window_end = lines[index].1;
        if window_end - window_start > budget {
            out.extend(hard_split(source, window_start, window_end, budget));
            index = index.saturating_add(1);
            continue;
        }

        let mut next = index.saturating_add(1);
        let mut end_of_window = window_end;
        while next < lines.len() && lines[next].1 - window_start <= budget {
            end_of_window = lines[next].1;
            next = next.saturating_add(1);
        }
        out.push((window_start, end_of_window));

        if overlap_lines == 0 || next >= lines.len() {
            index = next;
        } else {
            let carried = next
                .saturating_sub(overlap_lines)
                .max(index.saturating_add(1));
            index = carried;
        }
    }
    out
}

/// Splits one oversized line at character boundaries.
fn hard_split(source: &str, start: usize, end: usize, budget: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut cursor = start;
    while cursor < end {
        let mut cut = (cursor.saturating_add(budget)).min(end);
        while cut > cursor && !source.is_char_boundary(cut) {
            cut = cut.saturating_sub(1);
        }
        if cut == cursor {
            cut = end;
        }
        out.push((cursor, cut));
        cursor = cut;
    }
    out
}

/// Trims a range and turns it into a chunk, or `None` when it is blank.
fn make_chunk(source: &str, start: usize, end: usize, ordinal: usize) -> Option<Chunk> {
    let slice = source.get(start..end)?;
    let trimmed = slice.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lead = slice.len().saturating_sub(slice.trim_start().len());
    let start_byte = start.saturating_add(lead);
    let end_byte = start_byte.saturating_add(trimmed.len());
    let text = source.get(start_byte..end_byte)?.to_string();
    let start_line = 1 + source
        .get(..start_byte)?
        .bytes()
        .filter(|byte| *byte == b'\n')
        .count();
    let end_line = start_line + text.bytes().filter(|byte| *byte == b'\n').count();
    let hash = blake3::hash(text.as_bytes()).to_hex().to_string();
    Some(Chunk {
        ordinal,
        start_line,
        end_line,
        start_byte,
        end_byte,
        text,
        hash,
    })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    const RUST: &str = "\
fn alpha() {
    println!(\"alpha\");
}

fn beta(value: u32) -> u32 {
    value + 1
}
";

    #[test]
    fn rust_items_are_packed_into_one_exact_chunk() {
        let chunks = chunk_source("src/lib.rs", RUST, Language::Rust, ChunkerConfig::default())
            .expect("chunks");
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].text, RUST.trim());
        assert_eq!(
            &RUST[chunks[0].start_byte..chunks[0].end_byte],
            chunks[0].text
        );
        assert_eq!(
            chunks[0].hash,
            blake3::hash(chunks[0].text.as_bytes()).to_hex().to_string()
        );
        assert_eq!(chunks[0].start_line, 1);
        assert_eq!(chunks[0].end_line, 7);
    }

    #[test]
    fn items_that_do_not_fit_are_split_into_separate_chunks() {
        let config = ChunkerConfig {
            max_chars: MIN_MAX_CHARS,
            overlap_lines: 0,
        };
        let chunks = chunk_source("src/lib.rs", RUST, Language::Rust, config).expect("chunks");
        assert!(chunks.len() >= 2, "expected a split, got {}", chunks.len());
        for chunk in &chunks {
            assert_eq!(&RUST[chunk.start_byte..chunk.end_byte], chunk.text);
            assert!(chunk.text.chars().count() <= MIN_MAX_CHARS);
        }
        assert!(chunks[0].text.contains("fn alpha"));
        assert!(chunks.last().expect("last").text.contains("fn beta"));
    }

    #[test]
    fn a_small_budget_splits_a_large_item_on_lines() {
        let source = format!(
            "fn huge() {{\n{}\n}}\n",
            (0..200)
                .map(|index| format!("    let value_{index} = {index};"))
                .collect::<Vec<_>>()
                .join("\n")
        );
        let config = ChunkerConfig {
            max_chars: 200,
            overlap_lines: 0,
        };
        let chunks = chunk_source("src/huge.rs", &source, Language::Rust, config).expect("chunks");
        assert!(chunks.len() > 1);
        for chunk in &chunks {
            assert!(chunk.text.chars().count() <= 200, "chunk over budget");
            assert_eq!(&source[chunk.start_byte..chunk.end_byte], chunk.text);
        }
        let joined: String = chunks
            .iter()
            .map(|chunk| chunk.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(joined.contains("value_199"));
    }

    #[test]
    fn text_falls_back_to_line_windows() {
        let source = (0..40)
            .map(|index| format!("line {index} with some words"))
            .collect::<Vec<_>>()
            .join("\n");
        let config = ChunkerConfig {
            max_chars: 120,
            overlap_lines: 2,
        };
        let chunks = chunk_source("notes.txt", &source, Language::Text, config).expect("chunks");
        assert!(chunks.len() > 1);
        for chunk in &chunks {
            assert_eq!(&source[chunk.start_byte..chunk.end_byte], chunk.text);
            assert!(chunk.text.chars().count() <= 120);
        }
        // Overlap means the start of the second chunk is before the end of the
        // first.
        assert!(chunks[1].start_byte < chunks[0].end_byte);
    }

    #[test]
    fn a_long_single_line_is_hard_split_at_char_boundaries() {
        let source = format!("é{}", "a".repeat(500));
        let config = ChunkerConfig {
            max_chars: 64,
            overlap_lines: 0,
        };
        let chunks = chunk_source("long.txt", &source, Language::Text, config).expect("chunks");
        assert!(chunks.len() > 1);
        for chunk in &chunks {
            assert!(chunk.text.is_char_boundary(0));
            assert_eq!(&source[chunk.start_byte..chunk.end_byte], chunk.text);
        }
    }

    #[test]
    fn chunking_is_deterministic() {
        let config = ChunkerConfig::default();
        let first = chunk_source("src/lib.rs", RUST, Language::Rust, config).expect("first");
        let second = chunk_source("src/lib.rs", RUST, Language::Rust, config).expect("second");
        assert_eq!(first, second);
    }

    #[test]
    fn an_empty_file_has_no_chunks() {
        assert!(
            chunk_source(
                "empty.rs",
                "   \n\n",
                Language::Rust,
                ChunkerConfig::default()
            )
            .expect("chunks")
            .is_empty()
        );
    }

    #[test]
    fn languages_are_detected_from_extensions() {
        assert_eq!(Language::from_path("a/b.rs"), Language::Rust);
        assert_eq!(Language::from_path("a/b.tsx"), Language::Tsx);
        assert_eq!(Language::from_path("a/b.ps1"), Language::PowerShell);
        assert_eq!(Language::from_path("a/b.md"), Language::Markdown);
        assert_eq!(Language::from_path("a/b.unknownext"), Language::Text);
        assert_eq!(Language::Text.as_str(), "text");
    }
}
