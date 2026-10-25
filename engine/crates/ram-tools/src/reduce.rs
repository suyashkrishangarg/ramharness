//! Output reduction: line caps, byte budgets and truncation markers.
//!
//! Redaction is C2 work. This module only guarantees that one tool call cannot
//! flood the context window, and that truncation is explicit rather than
//! silent.

/// Byte budget for one tool result.
pub const MAX_OUTPUT_BYTES: usize = 1_000_000;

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
    if text.len() <= max_bytes {
        return (text.to_string(), false);
    }
    let marker = format!("\n... [truncated: {max_bytes} byte budget] ...\n");
    let available = max_bytes.saturating_sub(marker.len());
    let head_bytes = available.saturating_mul(7) / 10;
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
        assert!(capped.contains("truncated"));
    }

    #[test]
    fn binary_detection_uses_nul_bytes() {
        assert!(looks_binary(b"abc\0def"));
        assert!(!looks_binary(b"plain text"));
    }
}
