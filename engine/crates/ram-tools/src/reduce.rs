//! Output reduction: line caps, byte budgets and truncation markers.
//!
//! Redaction is C2 work. This module only guarantees that one tool call cannot
//! flood the context window, and that truncation is explicit rather than
//! silent.

use std::path::PathBuf;

/// Byte budget for one tool result.
pub const MAX_OUTPUT_BYTES: usize = 50_000;

/// Byte budget for what one command printed. Every later step of a turn sends
/// it again, and the whole of it is kept in a file ([`crate::kept`]).
pub const MAX_COMMAND_BYTES: usize = 20_000;

/// The longest run of lines looked for as a repeating block.
const LONGEST_BLOCK: usize = 60;

/// Writes a block of lines that repeats, such as the frames of an endless
/// recursion or a warning printed in a loop, once with how often it came.
pub fn fold_repeats(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let mut output = String::new();
    let mut at = 0;
    let mut folded = false;
    while at < lines.len() {
        // How often the block of `size` lines at `at` comes in a row.
        let times = |size: usize| {
            let block = &lines[at..at + size];
            1 + lines[at + size..]
                .chunks_exact(size)
                .take_while(|next| *next == block)
                .count()
        };
        let repeat = (1..=LONGEST_BLOCK.min((lines.len() - at) / 3))
            .filter(|size| lines[at] == lines[at + size])
            .map(|size| (size, times(size)))
            .find(|(size, times)| *times >= 3 && size * (times - 1) >= 6);
        let (size, times) = repeat.unwrap_or((1, 1));
        for line in &lines[at..at + size] {
            output.push_str(line);
            output.push('\n');
        }
        if times > 1 {
            folded = true;
            let what = match size {
                1 => "line above repeats".to_string(),
                _ => format!("{size} lines above repeat"),
            };
            output.push_str(&format!("[the {what} {} more times]\n", times - 1));
        }
        at += size * times;
    }
    match folded {
        true => output,
        false => text.to_string(),
    }
}

/// Keeps at most `max_lines` lines, appending a marker when it cuts.
pub fn cap_lines(text: &str, max_lines: usize) -> (String, bool) {
    let mut output = String::new();
    let mut truncated = false;
    for (index, line) in text.lines().enumerate() {
        if index >= max_lines {
            truncated = true;
            break;
        }
        if index > 0 {
            output.push('\n');
        }
        output.push_str(line);
    }
    if truncated {
        let total = text.lines().count();
        output.push_str(&format!(
            "\n... [truncated: showing {max_lines} of {total} lines]"
        ));
    }
    (output, truncated)
}

/// Keeps a head and a tail of `text` within `max_bytes`.
pub fn cap_bytes(text: &str, max_bytes: usize) -> (String, bool) {
    cap_keeping(text, max_bytes, |_| None)
}

/// [`cap_bytes`], where `keep` may write the whole text to a file, which the
/// note in place of the cut part then names.
pub fn cap_keeping(
    text: &str,
    max_bytes: usize,
    keep: impl FnOnce(&str) -> Option<PathBuf>,
) -> (String, bool) {
    if text.len() <= max_bytes {
        return (text.to_string(), false);
    }
    let cut = text.len() - max_bytes;
    let marker = match keep(text) {
        Some(path) => format!(
            "\n... [{cut} bytes cut. All {} lines are in {}. Search it with the grep tool, or read a range with the read tool; a sandboxed command cannot open it] ...\n",
            text.lines().count(),
            path.display()
        ),
        None => format!(
            "\n... [{cut} bytes cut; use a narrower command, or read a range with offset and limit] ...\n"
        ),
    };
    let available = max_bytes.saturating_sub(marker.len());
    let head_bytes = available.saturating_mul(2) / 5;
    let tail_bytes = available.saturating_sub(head_bytes);
    let mut head_end = head_bytes.min(text.len());
    while head_end > 0 && !text.is_char_boundary(head_end) {
        head_end -= 1;
    }
    let mut tail_start = text.len().saturating_sub(tail_bytes);
    while tail_start < text.len() && !text.is_char_boundary(tail_start) {
        tail_start += 1;
    }
    let mut output = String::with_capacity(max_bytes);
    output.push_str(&text[..head_end]);
    output.push_str(&marker);
    output.push_str(&text[tail_start..]);
    (output, true)
}

/// Whether the first bytes look like binary data.
pub fn looks_binary(bytes: &[u8]) -> bool {
    bytes.iter().take(8192).any(|byte| *byte == 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn line_caps_are_explicit() {
        let (text, truncated) = cap_lines("a\nb\nc", 2);
        assert!(truncated);
        assert!(text.contains("showing 2 of 3 lines"));
        assert_eq!(cap_lines("a\nb", 5), ("a\nb".to_string(), false));
    }

    #[test]
    fn byte_caps_keep_a_head_and_a_tail() {
        let text = "a".repeat(1000);
        let (capped, truncated) = cap_bytes(&text, 100);
        assert!(truncated);
        assert!(capped.len() <= 100);
        assert!(capped.contains("900 bytes cut"));
    }

    #[test]
    fn a_cut_text_names_the_file_that_has_all_of_it() {
        let text = "a line\n".repeat(100);
        let (capped, _) = cap_keeping(&text, 300, |whole| {
            assert_eq!(whole, text);
            Some(PathBuf::from("out.txt"))
        });
        assert!(capped.len() <= 300);
        assert!(capped.contains("All 100 lines are in out.txt"), "{capped}");
        let (same, cut) = cap_keeping("short", 300, |_| panic!("nothing to keep"));
        assert_eq!((same.as_str(), cut), ("short", false));
    }

    #[test]
    fn repeated_lines_are_written_once() {
        let frames = "a\n  b\nc\n  d\n";
        let text = format!("start\n{}end\n", frames.repeat(50));
        assert_eq!(
            fold_repeats(&text),
            format!("start\n{frames}[the 4 lines above repeat 49 more times]\nend\n")
        );
        assert_eq!(
            fold_repeats(&"x\n".repeat(20)),
            "x\n[the line above repeats 19 more times]\n"
        );
        for same in ["a\na\na\nb", "1\n2\n3\n1\n2\n4\n", ""] {
            assert_eq!(fold_repeats(same), same);
        }
    }

    #[test]
    fn binary_detection_uses_nul_bytes() {
        assert!(looks_binary(b"abc\0def"));
        assert!(!looks_binary(b"plain text"));
    }
}
