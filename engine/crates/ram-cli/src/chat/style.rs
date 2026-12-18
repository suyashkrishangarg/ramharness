//! ANSI styling, display width, and the light Markdown styling of the
//! model's text, one line at a time.

use unicode_width::UnicodeWidthChar;

pub const BOLD: &str = "1";
pub const DIM: &str = "2";
pub const RED: &str = "31";
pub const GREEN: &str = "32";
pub const YELLOW: &str = "33";
pub const CYAN: &str = "36";

/// Wraps `text` in an SGR code, or leaves it plain when colour is off.
pub fn paint(color: bool, code: &str, text: &str) -> String {
    if color && !text.is_empty() {
        format!("\x1b[{code}m{text}\x1b[0m")
    } else {
        text.to_string()
    }
}

/// The columns `text` takes, escape sequences not counted.
pub fn width(text: &str) -> usize {
    let mut total = 0;
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            // CSI: ESC [ ... final byte in @..~
            if chars.next() == Some('[') {
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
            continue;
        }
        total += c.width().unwrap_or(0);
    }
    total
}

/// `text` without its escape sequences.
pub fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            if chars.next() == Some('[') {
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
            continue;
        }
        out.push(c);
    }
    out
}

/// Cuts `text` (plain) to at most `max` columns, ending in `…` when cut.
pub fn truncate(text: &str, max: usize) -> String {
    if width(text) <= max {
        return text.to_string();
    }
    let mut out = String::new();
    let mut used = 0;
    for c in text.chars() {
        let w = c.width().unwrap_or(0);
        if used + w + 1 > max {
            break;
        }
        out.push(c);
        used += w;
    }
    out.push('…');
    out
}

/// The rows a line of `cols`-wide terminal takes (at least one).
pub fn rows(text: &str, cols: usize) -> usize {
    let cols = cols.max(1);
    width(text).div_ceil(cols).max(1)
}

/// Styles the model's Markdown line by line: fenced code in cyan, headings
/// in bold, bullets as `•`, and inline `code` and **bold**.
#[derive(Debug, Default)]
pub struct Markdown {
    in_fence: bool,
}

impl Markdown {
    pub fn reset(&mut self) {
        self.in_fence = false;
    }

    /// A copy that continues inside a code fence when `other` is in one.
    pub fn in_fence_from(&mut self, other: &Markdown) {
        self.in_fence = other.in_fence;
    }

    pub fn line(&mut self, color: bool, line: &str) -> String {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            self.in_fence = !self.in_fence;
            return paint(color, DIM, line);
        }
        if self.in_fence {
            return paint(color, CYAN, line);
        }
        if trimmed.starts_with('#') {
            let heading = trimmed.trim_start_matches('#').trim_start();
            return paint(color, BOLD, heading);
        }
        let indent = &line[..line.len() - trimmed.len()];
        for bullet in ["- ", "* ", "+ "] {
            if let Some(rest) = trimmed.strip_prefix(bullet) {
                return format!("{indent}• {}", inline(color, rest));
            }
        }
        inline(color, line)
    }
}

/// Inline `code` and **bold**; unmatched markers are kept as typed.
pub fn inline(color: bool, text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix('`')
            && let Some(end) = after.find('`')
        {
            out.push_str(&paint(color, CYAN, &after[..end]));
            rest = &after[end + 1..];
            continue;
        }
        if let Some(after) = rest.strip_prefix("**")
            && let Some(end) = after.find("**")
            && end > 0
        {
            out.push_str(&paint(color, BOLD, &after[..end]));
            rest = &after[end + 2..];
            continue;
        }
        let next = rest
            .char_indices()
            .skip(1)
            .find(|(_, c)| *c == '`' || *c == '*')
            .map_or(rest.len(), |(i, _)| i);
        out.push_str(&rest[..next]);
        rest = &rest[next..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn width_skips_escapes_and_counts_wide_characters() {
        assert_eq!(width(&paint(true, BOLD, "abc")), 3);
        assert_eq!(width("日本"), 4);
        assert_eq!(rows("abcdef", 3), 2);
        assert_eq!(rows("", 3), 1);
        assert_eq!(truncate("abcdef", 4), "abc…");
        assert_eq!(truncate("abc", 4), "abc");
    }

    #[test]
    fn markdown_is_styled_line_by_line() {
        let mut md = Markdown::default();
        assert_eq!(md.line(false, "## Title"), "Title");
        assert_eq!(md.line(false, "  - item `x`"), "  • item x");
        assert_eq!(
            md.line(true, "a **b** `c` d*e"),
            "a \x1b[1mb\x1b[0m \x1b[36mc\x1b[0m d*e"
        );
        assert_eq!(md.line(true, "```rust"), "\x1b[2m```rust\x1b[0m");
        assert_eq!(
            md.line(true, "# not a heading"),
            "\x1b[36m# not a heading\x1b[0m"
        );
        md.line(true, "```");
        assert_eq!(md.line(false, "**unclosed"), "**unclosed");
    }
}
