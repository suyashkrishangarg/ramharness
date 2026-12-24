//! The code of a definition that a search found.
//!
//! A search for `def total` gave one line, and the next step read the file
//! from there: 46 of 61 times when it found one definition, and 16 of 18
//! when it found two (coding runs, December 2026). So such a search shows
//! the code at once and saves the step. Where a definition ends is told by
//! its indentation, which holds for every language people indent.

use std::sync::LazyLock;

use regex::Regex;

use crate::read::truncate_line;

/// The most definitions shown, and the most of each.
pub const MOST: usize = 2;
const MAX_LINES: usize = 80;
const MAX_BYTES: usize = 5000;

#[allow(clippy::expect_used)] // the patterns are fixed, and the tests use each
fn pattern(text: &str) -> Regex {
    Regex::new(text).expect("pattern")
}

/// Whether `line` begins a function, a class or the like.
pub fn begins(line: &str) -> bool {
    static NAMED: LazyLock<Regex> = LazyLock::new(|| {
        pattern(concat!(
            r"^\s*(?:(?:export|default|public|private|protected|internal|static|abstract|final|override|async|unsafe|const|pub(?:\([\w: ]+\))?)\s+)*",
            r"(?:def|class|fn|func|fun|function|struct|enum|trait|impl|interface|module|namespace)\b[ *(]*[\w$]",
        ))
    });
    // `int total(...) {`: a name and its arguments open a block.
    static TYPED: LazyLock<Regex> = LazyLock::new(|| pattern(r"^\s*[\w$].*[\w$>]\s*\(.*\{\s*$"));
    static CONTROL: LazyLock<Regex> = LazyLock::new(|| {
        pattern(
            r"^\s*(?:if|else|for|while|switch|match|return|try|catch|with|do|when|loop|let|var)\b",
        )
    });
    NAMED.is_match(line) || TYPED.is_match(line) && !CONTROL.is_match(line)
}

/// The numbered lines of the definition that begins at line `start` (from 1),
/// or `None` when there is no more to it than that line.
pub fn code(text: &str, start: usize, max_chars: usize) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    let first = lines.get(start.checked_sub(1)?)?;
    let depth = indent(first);
    let mut end = start;
    for (index, line) in lines.iter().enumerate().skip(start) {
        let inner = line.trim_start();
        if inner.is_empty() {
            continue;
        }
        if indent(line) <= depth {
            if inner.starts_with('}') && indent(line) == depth {
                end = index + 1;
                break;
            }
            // The end of a long list of arguments, or a brace on its own line.
            if indent(line) < depth || !inner.starts_with([')', ']', '{', '>']) {
                break;
            }
        }
        end = index + 1;
    }
    if end <= start {
        return None;
    }
    let mut body = String::new();
    let mut shown = start - 1;
    for line in &lines[start - 1..end] {
        let line = truncate_line(line, max_chars);
        if shown + 1 - start >= MAX_LINES || body.len() + line.len() > MAX_BYTES {
            break;
        }
        shown += 1;
        body.push_str(&format!("{shown}\t{line}\n"));
    }
    if shown < end {
        body.push_str(&format!(
            "... [it goes on to line {end}; read from offset={}]\n",
            shown + 1
        ));
    }
    Some(body)
}

/// From this size on, a file of code is shown by its outline first.
pub const LONG: usize = 16_000;
const MAX_OUTLINE: usize = 5000;
/// With fewer definitions the outline would say too little.
const FEWEST: usize = 8;

/// The definitions of a long file of code with their line numbers, or `None`
/// when it is short or says too little about itself this way. When there are
/// very many, the innermost are left out.
pub fn outline(text: &str) -> Option<String> {
    if text.len() < LONG {
        return None;
    }
    let mut found: Vec<(usize, &str)> = text
        .lines()
        .enumerate()
        .filter(|(_, line)| begins(line))
        .map(|(index, line)| (index + 1, line.trim_end()))
        .collect();
    let size = |found: &[(usize, &str)]| -> usize {
        found.iter().map(|(_, line)| line.len().min(120) + 6).sum()
    };
    let mut inner = false;
    while size(&found) > MAX_OUTLINE {
        let deepest = found.iter().map(|(_, line)| indent(line)).max()?;
        found.retain(|(_, line)| indent(line) < deepest);
        inner = true;
    }
    if found.len() < FEWEST {
        return None;
    }
    let mut out = String::new();
    for (number, line) in found {
        out.push_str(&format!("{number}\t{}\n", truncate_line(line, 120)));
    }
    if inner {
        out.push_str("... [and more inside these]\n");
    }
    Some(out)
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn definitions_are_told_from_other_lines() {
        for line in [
            "def total(self):",
            "    async def go():",
            "class Basket(Base):",
            "pub(crate) fn total(&self) -> u32 {",
            "export default function Page() {",
            "func (b *Basket) Total() int {",
            "  public static int total(int a) {",
            "interface Shape {",
        ] {
            assert!(begins(line), "{line}");
        }
        for line in [
            "    return total(self)",
            "if (total(a) > 2) {",
            "from basket import total",
            "# def of a thing",
            "class: center",
            "total = 3",
        ] {
            assert!(!begins(line), "{line}");
        }
    }

    #[test]
    fn a_definition_ends_where_its_indentation_does() {
        let python = "class A:\n    def one(\n        self,\n    ):\n        x = 1\n\n        return x\n\n    def two(self):\n        pass\n";
        assert_eq!(
            code(python, 2, 500).expect("code"),
            "2\t    def one(\n3\t        self,\n4\t    ):\n5\t        x = 1\n6\t\n7\t        return x\n"
        );
        let c = "int one(int a)\n{\n\treturn a;\n}\n\nint two;\n";
        assert_eq!(
            code(c, 1, 500).expect("code"),
            "1\tint one(int a)\n2\t{\n3\t\treturn a;\n4\t}\n"
        );
        assert_eq!(code("def one(): pass\nx = 1\n", 1, 500), None);
        assert_eq!(code("x\n", 9, 500), None);
    }

    #[test]
    fn a_long_file_is_told_by_its_outline() {
        let one = |n: usize| {
            format!(
                "class A{n}:\n    def go(self):\n{}\n",
                "        x = 1\n".repeat(200)
            )
        };
        let text: String = (0..8).map(one).collect();
        let outline = outline(&text).expect("outline");
        assert!(
            outline.starts_with("1\tclass A0:\n2\t    def go(self):\n204\tclass A1:\n"),
            "{outline}"
        );
        assert_eq!(super::outline(&one(1)), None);
        assert_eq!(super::outline(&"some words\n".repeat(3000)), None);
        let many: String = (0..90)
            .map(|n| {
                format!(
                    "class A{n}:\n{}",
                    format!("    def go(self, {}): pass\n", "a".repeat(70)).repeat(4)
                )
            })
            .collect();
        let short = super::outline(&many).expect("outline");
        assert!(
            short.contains("class A89:") && !short.contains("def go"),
            "{short}"
        );
        assert!(short.ends_with("[and more inside these]\n"));
    }

    #[test]
    fn a_long_one_says_where_it_goes_on() {
        let long = format!("def f():\n{}x = 1\n", "    a()\n".repeat(200));
        let shown = code(&long, 1, 500).expect("code");
        assert_eq!(shown.lines().count(), 81);
        assert!(
            shown.ends_with("[it goes on to line 201; read from offset=81]\n"),
            "{shown}"
        );
    }
}
