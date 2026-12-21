//! ANSI styling, display width, and the light Markdown styling of the
//! model's text, one line at a time.

use unicode_width::UnicodeWidthChar;

pub const BOLD: &str = "1";
pub const DIM: &str = "2";
pub const RED: &str = "38;2;240;147;126";
pub const GREEN: &str = "38;2;143;220;106";
pub const YELLOW: &str = "38;2;242;211;107";
pub const CYAN: &str = "38;2;127;211;255";
/// The ramya ai house style: moss green is the one accent, sea blue is code,
/// night moss draws the frames. Red, green and yellow still carry meaning
/// (removed or failed, added, needs you).
pub const ACCENT: &str = "1;38;2;143;220;106";
pub const BORDER: &str = "38;2;63;84;58";
pub const BORDER_RUN: &str = "38;2;95;191;74";
pub const SELECTED: &str = "1;38;2;14;18;13;48;2;143;220;106";
pub const DEL_LINE: &str = "38;2;240;170;150;48;2;58;30;28";
pub const ADD_LINE: &str = "38;2;178;232;150;48;2;28;52;26";
/// Code in the model's text: sea blue on a faint night chip.
pub const CODE: &str = "38;2;127;211;255;48;2;24;32;30";
/// The three shades of the welcome bar, top to bottom: light moss, moss, sea.
pub const WELCOME: [&str; 3] = ["38;2;143;220;106", "38;2;79;174;60", "38;2;47;143;208"];

/// Renders a compact context-usage bar such as `▓▓░░░░ 32%`.
pub fn meter(used: u64, total: u64, cells: usize) -> String {
    if total == 0 || cells == 0 {
        return String::new();
    }
    let ratio = (used as f64 / total as f64).clamp(0.0, 1.0);
    let filled = (ratio * cells as f64).round() as usize;
    let empty = cells.saturating_sub(filled);
    format!(
        "{}{} {}%",
        "▓".repeat(filled),
        "░".repeat(empty),
        (ratio * 100.0).round() as u64
    )
}

/// Formats a compact inline diff preview (bounded to `max_lines`) for `edit`/`write`/`apply_patch`.
pub fn diff_preview(
    color: bool,
    tool: &str,
    args: &serde_json::Value,
    cols: usize,
    max_lines: usize,
) -> Vec<String> {
    let mut out = Vec::new();
    let room = cols.saturating_sub(8);
    let push_capped = |out: &mut Vec<String>, prefix: &str, tint: &str, line: &str| {
        if out.len() < max_lines {
            let shown = truncate(&format!("{prefix} {line}"), room);
            out.push(format!("    {}", paint(color, tint, &shown)));
        }
    };
    match tool {
        "edit" => {
            if let (Some(old), Some(new)) =
                (args["old_string"].as_str(), args["new_string"].as_str())
            {
                for line in old.lines() {
                    push_capped(&mut out, "-", DEL_LINE, line);
                }
                for line in new.lines() {
                    push_capped(&mut out, "+", ADD_LINE, line);
                }
                let total = old.lines().count() + new.lines().count();
                if total > max_lines {
                    out.push(paint(
                        color,
                        DIM,
                        &format!("    … {} more diff lines", total - max_lines),
                    ));
                }
            }
        }
        "apply_patch" => {
            if let Some(patch) = args["patch"].as_str() {
                let mut total = 0usize;
                for line in patch.lines() {
                    if let Some(rest) = line.strip_prefix('+') {
                        total += 1;
                        push_capped(&mut out, "+", ADD_LINE, rest);
                    } else if let Some(rest) = line.strip_prefix('-') {
                        total += 1;
                        push_capped(&mut out, "-", DEL_LINE, rest);
                    } else if line.starts_with("@@")
                        || line.starts_with("*** Update File:")
                        || line.starts_with("*** Add File:")
                    {
                        total += 1;
                        push_capped(&mut out, "·", DIM, line);
                    }
                }
                if total > max_lines {
                    out.push(paint(
                        color,
                        DIM,
                        &format!("    … {} more diff lines", total - max_lines),
                    ));
                }
            }
        }
        "write" => {
            if let Some(content) = args["content"].as_str() {
                for line in content.lines() {
                    push_capped(&mut out, "+", ADD_LINE, line);
                }
                let total = content.lines().count();
                if total > max_lines {
                    out.push(paint(
                        color,
                        DIM,
                        &format!("    … {} more lines", total - max_lines),
                    ));
                }
            }
        }
        _ => {}
    }
    out
}

/// Wraps `text` in a rounded horizontal border line of exact visible width `cols`.
pub fn box_top(color: bool, border: &str, cols: usize, label: &str) -> String {
    let inner = cols.saturating_sub(2);
    if label.is_empty() || inner < 6 {
        return paint(color, border, &format!("╭{}╮", "─".repeat(inner)));
    }
    let tag = truncate(&format!(" {label} "), inner.saturating_sub(2));
    let used = width(&tag);
    let rest = inner.saturating_sub(1 + used);
    format!(
        "{}{}{}",
        paint(color, border, "╭─"),
        paint(color, ACCENT, &tag),
        paint(color, border, &format!("{}╮", "─".repeat(rest)))
    )
}

pub fn box_bottom(color: bool, border: &str, cols: usize, label: &str) -> String {
    let inner = cols.saturating_sub(2);
    if label.is_empty() || inner < 6 {
        return paint(color, border, &format!("╰{}╯", "─".repeat(inner)));
    }
    let tag = truncate(&format!(" {label} "), inner.saturating_sub(2));
    let used = width(&tag);
    let rest = inner.saturating_sub(1 + used);
    format!(
        "{}{}{}",
        paint(color, border, "╰─"),
        paint(color, DIM, &tag),
        paint(color, border, &format!("{}╯", "─".repeat(rest)))
    )
}

/// Wraps `text` in an SGR code, or leaves it plain when colour is off.
pub fn paint(color: bool, code: &str, text: &str) -> String {
    if color && !text.is_empty() {
        format!("\x1b[{code}m{text}\x1b[0m")
    } else {
        text.to_string()
    }
}

/// Breaks styled `text` at spaces into lines of at most `room` columns,
/// escape sequences not counted; a word longer than `room` is cut.
pub fn wrap(text: &str, room: usize) -> Vec<String> {
    let room = room.max(8);
    let mut lines = Vec::new();
    let mut line = String::new();
    let mut used = 0usize;
    // Byte offset of the last space in `line` and the columns before it.
    let mut space: Option<(usize, usize)> = None;
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            line.push(c);
            for e in chars.by_ref() {
                line.push(e);
                if e.is_ascii_alphabetic() {
                    break;
                }
            }
            continue;
        }
        let w = c.width().unwrap_or(0);
        if used + w > room && c != ' ' {
            match space.take() {
                Some((at, before)) => {
                    let rest = line.split_off(at + 1);
                    line.pop();
                    lines.push(std::mem::take(&mut line));
                    line = rest;
                    used -= before + 1;
                }
                None => {
                    lines.push(std::mem::take(&mut line));
                    used = 0;
                }
            }
        }
        if c == ' ' {
            if used >= room {
                lines.push(std::mem::take(&mut line));
                used = 0;
                space = None;
                continue;
            }
            space = Some((line.len(), used));
        }
        line.push(c);
        used += w;
    }
    lines.push(line);
    lines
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
        if let Some(lang) = trimmed.strip_prefix("```") {
            // The fence itself is markup: show only the language, dim.
            self.in_fence = !self.in_fence;
            return paint(color, DIM, lang.trim());
        }
        if self.in_fence {
            return paint(color, CODE, line);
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
            out.push_str(&paint(color, CODE, &after[..end]));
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
            format!("a \x1b[{BOLD}mb\x1b[0m \x1b[{CODE}mc\x1b[0m d*e")
        );
        assert_eq!(md.line(true, "```rust"), format!("\x1b[{DIM}mrust\x1b[0m"));
        assert_eq!(
            md.line(true, "# not a heading"),
            format!("\x1b[{CODE}m# not a heading\x1b[0m")
        );
        md.line(true, "```");
        assert_eq!(md.line(false, "**unclosed"), "**unclosed");
    }
}
