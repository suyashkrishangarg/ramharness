//! `edit`: exact, whitespace, indentation and fuzzy replacement.
//!
//! Matching is deliberately ordered from strict to loose. A looser strategy is
//! only used when the stricter ones found nothing, and every strategy refuses
//! to guess when more than one region matches. `replace_all` is explicit and is
//! never enabled for fuzzy matches.

use std::path::PathBuf;

use crate::error::ToolErrorCode;
use crate::error::ToolFailure;
use crate::text::read_text;
use crate::text::write_atomic;

/// How a replacement was located.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchKind {
    Exact,
    Whitespace,
    Indentation,
    Fuzzy,
}

impl MatchKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Exact => "exact",
            Self::Whitespace => "whitespace",
            Self::Indentation => "indentation",
            Self::Fuzzy => "fuzzy",
        }
    }
}

/// A normalized edit request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditRequest {
    pub path: PathBuf,
    pub old_string: String,
    pub new_string: String,
    pub replace_all: bool,
}

/// The result of one edit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditOutcome {
    pub replacements: usize,
    pub strategy: MatchKind,
    pub first_line: usize,
    pub bytes_written: usize,
    /// The file did not exist: an empty `old_string` created it.
    pub created: bool,
    /// The changed place as it is now, numbered, with the lines around it.
    pub now: String,
}

/// Lines shown on each side of a change.
const AROUND: usize = 3;
/// Changed lines shown at most.
const SHOWN: usize = 40;

/// The place an edit changed, so the model need not read the file again to
/// see where its text landed. A longer exact replacement is only pointed at:
/// the model has just written it.
fn place(updated: &str, first_line: usize, new_lines: usize, kind: MatchKind) -> String {
    let lines: Vec<&str> = updated.lines().collect();
    let start = first_line.saturating_sub(1).min(lines.len());
    let end = (start + new_lines).min(lines.len());
    let show = |from: usize, to: usize| -> String {
        let shown = lines.iter().enumerate().take(to).skip(from);
        shown
            .map(|(index, line)| {
                let line = crate::read::truncate_line(line, 200);
                format!("{}\t{line}\n", index + 1)
            })
            .collect()
    };
    let mut shown = show(start.saturating_sub(AROUND), start);
    if kind == MatchKind::Exact && end - start > 3 {
        shown.push_str(&format!(
            "lines {}-{end}: your new text, exactly as sent\n",
            start + 1
        ));
    } else {
        shown.push_str(&show(start, end.min(start + SHOWN)));
        if end > start + SHOWN {
            shown.push_str(&format!("       ... up to line {end}\n"));
        }
    }
    shown.push_str(&show(end, end + AROUND));
    shown
}

/// Applies one edit to a file.
pub fn edit(request: &EditRequest, max_bytes: usize) -> Result<EditOutcome, ToolFailure> {
    if request.old_string.is_empty() {
        // An empty old_string on a missing file creates it: small models
        // reach for `edit` to make files and rarely get the patch format
        // right (ADR 0023).
        if request.path.exists() {
            return Err(ToolFailure::invalid(
                "old_string is empty and the file already exists",
                "Pass the exact text to replace. An empty old_string only creates a file that does not exist yet.",
            ));
        }
        let bytes = request.new_string.as_bytes();
        write_atomic(&request.path, bytes)?;
        return Ok(EditOutcome {
            replacements: 0,
            strategy: MatchKind::Exact,
            first_line: 1,
            bytes_written: bytes.len(),
            created: true,
            now: String::new(),
        });
    }
    if request.old_string == request.new_string {
        return Err(same_text());
    }
    if crate::document::is_word(&request.path) {
        return edit_word(request);
    }
    let decoded = read_text(&request.path, max_bytes)?;
    let old = crate::text::normalize_newlines(&request.old_string);
    let new = crate::text::normalize_newlines(&request.new_string);
    let (updated, strategy, first_line, replacements) =
        replace_text(&decoded.text, &old, &new, request.replace_all)?;
    if updated == decoded.text {
        return Err(ToolFailure::invalid(
            "the edit produced no change",
            "Check old_string and new_string; the replacement is identical to the file.",
        ));
    }
    let bytes = decoded.encode(&updated);
    write_atomic(&request.path, &bytes)?;
    Ok(EditOutcome {
        replacements,
        strategy,
        first_line,
        bytes_written: bytes.len(),
        created: false,
        now: if replacements == 1 {
            place(&updated, first_line, new.lines().count(), strategy)
        } else {
            String::new()
        },
    })
}

/// The same on a Word document, by the text `read` shows of it.
fn edit_word(request: &EditRequest) -> Result<EditOutcome, ToolFailure> {
    let old = crate::text::normalize_newlines(&request.old_string);
    let new = crate::text::normalize_newlines(&request.new_string);
    let bytes =
        std::fs::read(&request.path).map_err(|error| ToolFailure::io(&request.path, &error))?;
    let done = crate::docx_edit::edit(&bytes, &old, &new, request.replace_all)?;
    write_atomic(&request.path, &done.bytes)?;
    Ok(EditOutcome {
        replacements: done.replacements,
        strategy: done.strategy,
        first_line: done.first_line,
        bytes_written: done.bytes.len(),
        created: false,
        now: if done.replacements == 1 {
            // Not "exactly as sent": empty lines are left out, for one.
            place(
                &done.text,
                done.first_line,
                new.lines().count(),
                MatchKind::Fuzzy,
            )
        } else {
            String::new()
        },
    })
}

/// Replaces `old` in `text`, returning the new text and how it matched.
pub fn replace_text(
    text: &str,
    old: &str,
    new: &str,
    replace_all: bool,
) -> Result<(String, MatchKind, usize, usize), ToolFailure> {
    if old.is_empty() {
        return Err(ToolFailure::invalid(
            "old_string is empty",
            "Pass the text to replace.",
        ));
    }

    // Exact substring first. This is the only strategy that can match inside a
    // line, and the only one where replace_all can touch overlapping text.
    let exact = exact_matches(text, old);
    if !exact.is_empty() {
        if exact.len() > 1 && !replace_all {
            let at: Vec<usize> = exact.iter().map(|index| line_of(text, *index)).collect();
            return Err(ambiguous(old, &at, MatchKind::Exact));
        }
        let first_line = line_of(text, exact[0]);
        let mut updated = text.to_string();
        for index in exact.iter().rev() {
            updated.replace_range(*index..*index + old.len(), new);
        }
        return Ok((updated, MatchKind::Exact, first_line, exact.len()));
    }

    let old_lines = split_pattern_lines(old);
    if old_lines.is_empty() {
        return Err(no_match(text, old, Some(new)));
    }
    for strategy in [
        MatchKind::Whitespace,
        MatchKind::Indentation,
        MatchKind::Fuzzy,
    ] {
        let matches = find_line_matches(text, &old_lines, strategy);
        if matches.is_empty() {
            continue;
        }
        if matches.len() > 1 && !replace_all {
            return Err(ambiguous(old, &numbered(&matches), strategy));
        }
        if strategy == MatchKind::Fuzzy && replace_all {
            return Err(ToolFailure::invalid(
                "replace_all is not supported for fuzzy matches",
                "Add surrounding context so the edit matches exactly, or edit one occurrence at a time.",
            ));
        }
        let selected = non_overlapping(&matches, old_lines.len());
        let first_line = numbered(&selected)[0];
        let mut updated = text.to_string();
        for start in selected.iter().rev() {
            let (span_start, span_end) =
                block_span(text, *start, old_lines.len(), old.ends_with('\n'));
            let mut replacement = new.to_string();
            if old.ends_with('\n') && !replacement.ends_with('\n') {
                replacement.push('\n');
            }
            if matches!(strategy, MatchKind::Indentation | MatchKind::Fuzzy) {
                replacement = reindent(&replacement, leading_whitespace(line_text(text, *start)));
            }
            updated.replace_range(span_start..span_end, &replacement);
        }
        return Ok((updated, strategy, first_line, selected.len()));
    }

    Err(no_match(text, old, Some(new)))
}

/// An edit whose new text is its old text. Models send it when they copy a
/// long block and lose the change on the way (2026-12-23: 13 times in one
/// task), so the way out is a shorter one.
pub(crate) fn same_text() -> ToolFailure {
    ToolFailure::invalid(
        "nothing would change: old_string and new_string are identical",
        "Put only the line that has to change into old_string, and write it in new_string the way it should read afterwards.",
    )
}

/// Applies one patch hunk. `eof` selects the last match instead of rejecting
/// multiple matches, because the patch explicitly says it belongs at EOF.
pub fn apply_hunk(
    text: &str,
    old_lines: &[String],
    new_lines: &[String],
    under: Option<&str>,
    eof: bool,
) -> Result<(String, MatchKind, usize), ToolFailure> {
    let under = under.and_then(|line| line_like(text, line));
    if let (Some(line), true) = (under, old_lines.is_empty()) {
        let (_, end) = block_span(text, line, 1, true);
        let mut updated = text.to_string();
        let mut added = new_lines.join("\n");
        match updated[..end].ends_with('\n') {
            true => added.push('\n'),
            false => added.insert(0, '\n'),
        }
        updated.insert_str(end, &added);
        return Ok((updated, MatchKind::Exact, line_of(text, end)));
    }
    if old_lines.is_empty() {
        let mut updated = text.to_string();
        if !updated.is_empty() && !updated.ends_with('\n') {
            updated.push('\n');
        }
        updated.push_str(&new_lines.join("\n"));
        if !updated.ends_with('\n') {
            updated.push('\n');
        }
        return Ok((updated, MatchKind::Exact, line_of(text, text.len())));
    }
    let old = old_lines.join("\n");
    for strategy in [
        MatchKind::Exact,
        MatchKind::Whitespace,
        MatchKind::Indentation,
        MatchKind::Fuzzy,
    ] {
        let mut matches = find_line_matches(text, old_lines, strategy);
        if matches.is_empty() {
            continue;
        }
        if matches.len() > 1
            && !eof
            && let Some(first) = under.and_then(|line| matches.iter().find(|at| **at >= line))
        {
            matches = vec![*first];
        }
        if matches.len() > 1 && !eof {
            return Err(ambiguous(&old, &numbered(&matches), strategy));
        }
        if eof {
            matches.sort_unstable();
            matches = vec![matches[matches.len() - 1]];
        }
        let start = matches[0];
        let first_line = numbered(&matches)[0];
        let (span_start, span_end) = block_span(text, start, old_lines.len(), false);
        let mut replacement = new_lines.join("\n");
        if matches!(strategy, MatchKind::Indentation | MatchKind::Fuzzy) {
            replacement = reindent(&replacement, leading_whitespace(line_text(text, start)));
        }
        let mut updated = text.to_string();
        updated.replace_range(span_start..span_end, &replacement);
        return Ok((updated, strategy, first_line));
    }
    Err(no_match(text, &old, Some(&new_lines.join("\n"))))
}

/// The first line that reads like `wanted`, ignoring the spaces around it.
fn line_like(text: &str, wanted: &str) -> Option<usize> {
    let wanted = wanted.trim();
    text.lines()
        .position(|line| !wanted.is_empty() && line.trim() == wanted)
}

fn exact_matches(text: &str, needle: &str) -> Vec<usize> {
    let mut matches = Vec::new();
    let mut start = 0usize;
    while start <= text.len() {
        let Some(offset) = text[start..].find(needle) else {
            break;
        };
        let index = start + offset;
        matches.push(index);
        start = index + needle.len().max(1);
    }
    matches
}

fn split_pattern_lines(pattern: &str) -> Vec<String> {
    let mut lines: Vec<String> = pattern.split('\n').map(str::to_string).collect();
    if pattern.ends_with('\n') {
        lines.pop();
    }
    lines
}

#[derive(Debug, Clone)]
struct Line {
    text: String,
    start: usize,
    end: usize,
}

fn lines(text: &str) -> Vec<Line> {
    let mut output = Vec::new();
    let mut start = 0usize;
    for segment in text.split_inclusive('\n') {
        let has_newline = segment.ends_with('\n');
        let body = if has_newline {
            &segment[..segment.len() - 1]
        } else {
            segment
        };
        output.push(Line {
            text: body.to_string(),
            start,
            end: start + body.len(),
        });
        start += segment.len();
    }
    output
}

fn find_line_matches(text: &str, pattern: &[String], kind: MatchKind) -> Vec<usize> {
    let file_lines = lines(text);
    if pattern.len() > file_lines.len() {
        return Vec::new();
    }
    let mut matches = Vec::new();
    for start in 0..=file_lines.len() - pattern.len() {
        let window = &file_lines[start..start + pattern.len()];
        let matched = match kind {
            MatchKind::Exact => window
                .iter()
                .zip(pattern)
                .all(|(line, pattern)| line.text == *pattern),
            MatchKind::Whitespace => window
                .iter()
                .zip(pattern)
                .all(|(line, pattern)| line.text.trim_end() == pattern.trim_end()),
            MatchKind::Indentation => window
                .iter()
                .zip(pattern)
                .all(|(line, pattern)| line.text.trim() == pattern.trim()),
            MatchKind::Fuzzy => fuzzy_window(window, pattern),
        };
        if matched {
            matches.push(start);
        }
    }
    matches
}

fn fuzzy_window(window: &[Line], pattern: &[String]) -> bool {
    if window.len() != pattern.len() {
        return false;
    }
    let mut total = 0.0f64;
    let mut lowest = 1.0f64;
    for (line, pattern) in window.iter().zip(pattern) {
        let score = line_similarity(&line.text, pattern);
        total += score;
        lowest = lowest.min(score);
    }
    let average = total / window.len() as f64;
    average >= 0.85 && lowest >= 0.5
}

fn line_similarity(left: &str, right: &str) -> f64 {
    if left == right {
        return 1.0;
    }
    let left_norm = normalize_line(left);
    let right_norm = normalize_line(right);
    if left_norm == right_norm {
        return 1.0;
    }
    let left_chars: Vec<char> = left_norm.chars().take(400).collect();
    let right_chars: Vec<char> = right_norm.chars().take(400).collect();
    if left_chars.is_empty() || right_chars.is_empty() {
        return 0.0;
    }
    let longest = left_chars.len().max(right_chars.len());
    if longest > 0 && left_chars.len().abs_diff(right_chars.len()) * 2 > longest {
        return 0.0;
    }
    let distance = crate::error::edit_distance(&left_chars, &right_chars);
    1.0 - distance as f64 / longest as f64
}

fn normalize_line(line: &str) -> String {
    let mut output = String::with_capacity(line.len());
    let mut last_space = false;
    for character in line.trim().chars() {
        let mapped = match character {
            '\u{2010}' | '\u{2011}' | '\u{2012}' | '\u{2013}' | '\u{2014}' | '\u{2015}'
            | '\u{2212}' => '-',
            '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}' => '\'',
            '\u{201C}' | '\u{201D}' | '\u{201E}' | '\u{201F}' => '"',
            '\u{00A0}' | '\u{2002}' | '\u{2003}' | '\u{2004}' | '\u{2005}' | '\u{2006}'
            | '\u{2007}' | '\u{2008}' | '\u{2009}' | '\u{200A}' | '\u{202F}' | '\u{205F}'
            | '\u{3000}' => ' ',
            other => other,
        };
        if mapped.is_whitespace() {
            if !last_space {
                output.push(' ');
                last_space = true;
            }
        } else {
            output.push(mapped);
            last_space = false;
        }
    }
    output
}

fn non_overlapping(matches: &[usize], width: usize) -> Vec<usize> {
    let mut selected = Vec::new();
    let mut next = 0usize;
    for start in matches {
        if *start >= next {
            selected.push(*start);
            next = start + width;
        }
    }
    selected
}

fn block_span(text: &str, start: usize, width: usize, include_newline: bool) -> (usize, usize) {
    let file_lines = lines(text);
    let start_offset = file_lines[start].start;
    let mut end_offset = file_lines[start + width - 1].end;
    if include_newline && text[end_offset..].starts_with('\n') {
        end_offset += 1;
    }
    (start_offset, end_offset)
}

fn line_text(text: &str, index: usize) -> &str {
    text.split_inclusive('\n')
        .nth(index)
        .map(|segment| segment.strip_suffix('\n').unwrap_or(segment))
        .unwrap_or("")
}

fn line_of(text: &str, offset: usize) -> usize {
    text[..offset.min(text.len())].matches('\n').count() + 1
}

fn leading_whitespace(text: &str) -> &str {
    let trimmed = text.trim_start();
    &text[..text.len() - trimmed.len()]
}

fn reindent(new_text: &str, target_indent: &str) -> String {
    if new_text.is_empty() {
        return String::new();
    }
    let lines: Vec<&str> = new_text.split('\n').collect();
    let common = common_indent(&lines);
    lines
        .iter()
        .map(|line| {
            if line.is_empty() {
                String::new()
            } else if let Some(rest) = line.strip_prefix(common) {
                format!("{target_indent}{rest}")
            } else {
                format!("{target_indent}{line}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn common_indent<'a>(lines: &[&'a str]) -> &'a str {
    let Some(first) = lines.iter().find(|line| !line.trim().is_empty()) else {
        return "";
    };
    let first: &'a str = first;
    let first_indent = leading_whitespace(first);
    let mut length = first_indent.len();
    for line in lines.iter().filter(|line| !line.trim().is_empty()) {
        let indent = leading_whitespace(line);
        // The common indent is the longest shared prefix, not the shortest
        // indent: a tab and four spaces share nothing.
        let common = first_indent
            .bytes()
            .zip(indent.bytes())
            .take_while(|(left, right)| left == right)
            .count();
        length = length.min(common);
        while length > 0 && !first.is_char_boundary(length) {
            length -= 1;
        }
    }
    &first[..length]
}

/// The line numbers people use, from what [`find_line_matches`] returns.
fn numbered(matches: &[usize]) -> Vec<usize> {
    matches.iter().map(|line| line + 1).collect()
}

/// `at` holds the line of each match, counted from 1.
fn ambiguous(pattern: &str, at: &[usize], kind: MatchKind) -> ToolFailure {
    let lines: Vec<String> = at.iter().take(8).map(usize::to_string).collect();
    let preview: String = pattern.chars().take(80).collect();
    ToolFailure::new(
        ToolErrorCode::AmbiguousMatch,
        format!(
            "`{preview}` matches {} times at lines {} using the {} strategy; refusing to guess",
            at.len(),
            lines.join(", "),
            kind.as_str()
        ),
        "Add surrounding context so the match is unique, or set replace_all=true when every occurrence should change.",
    )
}

/// Why `pattern` is not in `text`: the change is already made, or the first
/// line that differs at the closest place. "Not found" alone made a 35B model
/// send the same text 15 times (2026-12-22).
fn no_match(text: &str, pattern: &str, replacement: Option<&str>) -> ToolFailure {
    let preview: String = pattern.chars().take(120).collect();
    let failure = |detail: String, remedy: &str| {
        ToolFailure::new(
            ToolErrorCode::NoMatch,
            format!("could not find `{preview}` in the file{detail}"),
            remedy,
        )
    };
    if let Some(new) = replacement.filter(|new| new.trim().len() >= 12)
        && let Some(at) = text.find(new.trim_end())
    {
        return failure(
            format!(
                ". Your new text is already there, at line {}: this edit was made before",
                line_of(text, at)
            ),
            "Do not send this edit again. Go on with the next change, or check the result.",
        );
    }
    let wanted = split_pattern_lines(pattern);
    let lines: Vec<&str> = text.lines().collect();
    let Some((start, same)) = closest(&lines, &wanted) else {
        return failure(
            ": none of its lines are there".to_string(),
            "Check the path, or grep for a distinctive part of it.",
        );
    };
    let differs = (0..wanted.len())
        .find(|index| {
            lines
                .get(start + index)
                .is_none_or(|line| line.trim() != wanted[*index].trim())
        })
        .unwrap_or(0);
    let cut = |line: &str| crate::read::truncate_line(line, 200);
    let mut detail = format!(
        ". The closest place is line {}, where {same} of its {} lines are the same. The first difference:\n  you sent: {}\n  line {}:   {}\nThe file there now:\n",
        start + 1,
        wanted.len(),
        cut(&wanted[differs]),
        start + differs + 1,
        lines
            .get(start + differs)
            .map_or_else(|| "(end of file)".to_string(), |line| cut(line)),
    );
    let from = start.saturating_sub(2);
    let to = (start + wanted.len().min(30) + 2).min(lines.len());
    for (index, line) in lines.iter().enumerate().take(to).skip(from) {
        detail.push_str(&format!("{}\t{}\n", index + 1, cut(line)));
    }
    failure(
        detail,
        "Copy old_string from the lines above, without the line numbers.",
    )
}

/// The start of the window of `lines` that shares the most lines with
/// `wanted`, and how many. `None` when only blank or trivial lines agree.
fn closest(lines: &[&str], wanted: &[String]) -> Option<(usize, usize)> {
    let telling = |line: &str| line.trim().len() >= 4;
    let mut best: Option<(usize, usize)> = None;
    for start in 0..lines.len() {
        let window = lines.iter().skip(start).zip(wanted);
        let mut same = 0;
        let mut told = false;
        for (line, wanted) in window {
            if line.trim() == wanted.trim() {
                same += 1;
                told |= telling(line);
            }
        }
        if told && best.is_none_or(|(_, most)| same > most) {
            best = Some((start, same));
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn temp_file(contents: &[u8]) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("note.txt");
        std::fs::write(&path, contents).expect("write");
        (dir, path)
    }

    fn request(path: PathBuf, old: &str, new: &str) -> EditRequest {
        EditRequest {
            path,
            old_string: old.to_string(),
            new_string: new.to_string(),
            replace_all: false,
        }
    }

    #[test]
    fn exact_edit_replaces_one_region() {
        let (_dir, path) = temp_file(b"alpha\nbeta\ngamma\n");
        let outcome = edit(&request(path.clone(), "beta", "BETA"), 1024).expect("edit");
        assert_eq!(outcome.strategy, MatchKind::Exact);
        assert_eq!(
            std::fs::read_to_string(path).expect("read"),
            "alpha\nBETA\ngamma\n"
        );
    }

    #[test]
    fn a_miss_shows_the_first_line_that_differs() {
        let (_dir, path) = temp_file(b"import re\n\npattern = 1\nnames = ('a', 'b')\nend = 2\n");
        let failure = edit(
            &request(
                path,
                "pattern = 1\nnames = ('beta', 'gamma', 'rho')\nend = 2",
                "pattern = 1\nend = 2",
            ),
            10_000,
        )
        .expect_err("miss");
        assert_eq!(failure.code, ToolErrorCode::NoMatch);
        let text = format!("{} {}", failure.message, failure.remedy);
        for part in [
            "closest place is line 3, where 2 of its 3 lines",
            "you sent: names = ('beta', 'gamma', 'rho')",
            "line 4:   names = ('a', 'b')",
            "5\tend = 2",
        ] {
            assert!(text.contains(part), "{part}\n{text}");
        }
    }

    #[test]
    fn an_edit_that_was_already_made_says_so() {
        let (_dir, path) = temp_file(b"one\nresult = compute(7)\n");
        let failure = edit(
            &request(path, "result = compute(old, 3)", "result = compute(7)"),
            10_000,
        )
        .expect_err("miss");
        let text = format!("{} {}", failure.message, failure.remedy);
        assert!(text.contains("already there, at line 2"), "{text}");
    }

    #[test]
    fn a_miss_with_nothing_alike_does_not_guess() {
        let (_dir, path) = temp_file(b"one\n\n}\n");
        let failure = edit(&request(path, "zebra\n}", "x"), 10_000).expect_err("miss");
        let text = format!("{} {}", failure.message, failure.remedy);
        assert!(text.contains("none of its lines are there"), "{text}");
    }

    #[test]
    fn a_multi_match_is_refused_without_replace_all() {
        let (_dir, path) = temp_file(b"same\nsame\n");
        let failure = edit(&request(path.clone(), "same", "other"), 1024).expect_err("ambiguous");
        assert_eq!(failure.code, ToolErrorCode::AmbiguousMatch);
        assert_eq!(std::fs::read_to_string(path).expect("read"), "same\nsame\n");
    }

    #[test]
    fn replace_all_is_explicit() {
        let (_dir, path) = temp_file(b"same\nsame\n");
        let mut request = request(path.clone(), "same", "other");
        request.replace_all = true;
        let outcome = edit(&request, 1024).expect("edit");
        assert_eq!(outcome.replacements, 2);
        assert_eq!(
            std::fs::read_to_string(path).expect("read"),
            "other\nother\n"
        );
    }

    #[test]
    fn trailing_whitespace_is_ignored_second() {
        let (_dir, path) = temp_file(b"alpha   \nbeta\t\n");
        let outcome = edit(&request(path.clone(), "alpha\nbeta", "one\ntwo"), 1024).expect("edit");
        assert_eq!(outcome.strategy, MatchKind::Whitespace);
        assert_eq!(std::fs::read_to_string(path).expect("read"), "one\ntwo\n");
    }

    #[test]
    fn indentation_is_ignored_and_reapplied() {
        let (_dir, path) = temp_file(b"fn main() {\n    let x = 1;\n}\n");
        let outcome = edit(
            &request(path.clone(), "\tlet x = 1;", "\tlet x = 2;\n\tlet y = 3;"),
            1024,
        )
        .expect("edit");
        assert_eq!(outcome.strategy, MatchKind::Indentation);
        assert_eq!(
            std::fs::read_to_string(path).expect("read"),
            "fn main() {\n    let x = 2;\n    let y = 3;\n}\n"
        );
    }

    #[test]
    fn common_indent_is_a_prefix_not_a_length() {
        // A tab and four spaces share no prefix; taking the shorter length
        // would wrongly treat the tab as common indentation.
        assert_eq!(common_indent(&["\tone", "    two"]), "");
        assert_eq!(common_indent(&["    one", "    two"]), "    ");
        assert_eq!(common_indent(&["    one", "        two"]), "    ");
    }

    #[test]
    fn common_indent_never_slices_a_multibyte_space() {
        // U+2000 and U+2001 are three-byte whitespace characters that share
        // two bytes. The common length lands inside a character and must be
        // clamped down, not sliced.
        let lines = ["\u{2000}first", "\u{2001}second"];
        assert_eq!(common_indent(&lines), "");
    }

    #[test]
    fn an_exact_multiline_edit_is_literal() {
        let (_dir, path) = temp_file(b"fn main() {\n    let x = 1;\n}\n");
        let outcome = edit(
            &request(
                path.clone(),
                "    let x = 1;",
                "    let x = 2;\n    let y = 3;",
            ),
            1024,
        )
        .expect("edit");
        assert_eq!(outcome.strategy, MatchKind::Exact);
        assert_eq!(
            std::fs::read_to_string(path).expect("read"),
            "fn main() {\n    let x = 2;\n    let y = 3;\n}\n"
        );
    }

    #[test]
    fn a_loose_match_reports_the_line_it_changed() {
        let text = "one\ntwo\nthree\n    four = 4\nfive\n    four = 4\n";
        let old = "three\n  four = 4";
        let (_, kind, line, _) = replace_text(text, old, "three\n  four = 5", false).expect("ok");
        assert_eq!((kind, line), (MatchKind::Indentation, 3));
        let twice = replace_text(text, "      four = 4", "x", false).expect_err("two places");
        assert!(twice.message.contains("lines 4, 6"), "{}", twice.message);
    }

    #[test]
    fn fuzzy_matching_handles_a_typo() {
        let (_dir, path) = temp_file(b"the quick brown fox\njumps over the lazy dog\n");
        let outcome = edit(
            &request(path.clone(), "the quik brown fox", "the slow brown fox"),
            1024,
        )
        .expect("edit");
        assert_eq!(outcome.strategy, MatchKind::Fuzzy);
        assert_eq!(
            std::fs::read_to_string(path).expect("read"),
            "the slow brown fox\njumps over the lazy dog\n"
        );
    }

    #[test]
    fn fuzzy_matching_refuses_an_ambiguous_region() {
        let (_dir, path) = temp_file(b"alpha one\nalpha two\nalpha one\n");
        let failure = edit(&request(path, "alpha ono", "beta"), 1024).expect_err("ambiguous");
        assert_eq!(failure.code, ToolErrorCode::AmbiguousMatch);
    }

    #[test]
    fn crlf_and_bom_survive_an_edit() {
        let (_dir, path) = temp_file(b"\xEF\xBB\xBFone\r\ntwo\r\n");
        edit(&request(path.clone(), "two", "three"), 1024).expect("edit");
        assert_eq!(
            std::fs::read(&path).expect("read"),
            b"\xEF\xBB\xBFone\r\nthree\r\n"
        );
    }

    #[test]
    fn utf16_survives_an_edit() {
        let mut bytes = vec![0xFF, 0xFE];
        for unit in "one\ntwo\n".encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        let (_dir, path) = temp_file(&bytes);
        edit(&request(path.clone(), "two", "three"), 1024).expect("edit");
        let expected = {
            let mut bytes = vec![0xFF, 0xFE];
            for unit in "one\nthree\n".encode_utf16() {
                bytes.extend_from_slice(&unit.to_le_bytes());
            }
            bytes
        };
        assert_eq!(std::fs::read(&path).expect("read"), expected);
    }

    #[test]
    fn a_symlink_keeps_pointing_at_the_edited_target() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("target.txt");
        let link = dir.path().join("link.txt");
        std::fs::write(&target, "old\n").expect("write");
        #[cfg(windows)]
        let created = std::os::windows::fs::symlink_file(&target, &link).is_ok();
        #[cfg(unix)]
        let created = std::os::unix::fs::symlink(&target, &link).is_ok();
        if !created {
            return;
        }
        // The tool resolves paths before it edits (`WorkspacePath::resolve`
        // follows the link and checks its target is in the workspace), so
        // the edit writes the target and the link stays a link. `edit`
        // itself never follows links: a caller that skipped the check must
        // not reach outside the workspace through one.
        let resolved = crate::path::canonicalize_best_effort(&link);
        edit(&request(resolved, "old", "new"), 1024).expect("edit");
        assert!(
            link.symlink_metadata()
                .expect("link")
                .file_type()
                .is_symlink()
        );
        assert_eq!(std::fs::read_to_string(&target).expect("target"), "new\n");
    }

    #[test]
    fn an_edit_shows_where_it_landed() {
        let text = (1..=9).map(|n| format!("line {n}\n")).collect::<String>();
        assert_eq!(
            place(&text, 5, 1, MatchKind::Exact),
            "2\tline 2\n3\tline 3\n4\tline 4\n5\tline 5\n6\tline 6\n7\tline 7\n8\tline 8\n"
        );
        assert_eq!(
            place(&text, 1, 6, MatchKind::Exact),
            "lines 1-6: your new text, exactly as sent\n7\tline 7\n8\tline 8\n9\tline 9\n"
        );
        // Text that was moved to another indentation is shown in full.
        assert!(place(&text, 1, 6, MatchKind::Fuzzy).contains("5\tline 5\n"));
        // At the end of the file, or with nothing left, it must not go out of bounds.
        assert_eq!(place("", 1, 0, MatchKind::Exact), "");
        assert_eq!(place("a\n", 2, 0, MatchKind::Exact), "1\ta\n");
    }
}
