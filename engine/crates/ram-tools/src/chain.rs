//! `a && b` for Windows PowerShell 5.1, which does not have the operator.
//!
//! Models write it by habit, and each time the command did not run at all and cost a turn. The
//! chain is rewritten as nested `if ($?)` blocks. Anything this small reader is not sure about
//! (here-strings, comments, `||`, a chain inside brackets) is left as it was, so PowerShell's own
//! error still reaches the model.

/// `script` with its top-level `&&` chains rewritten, or `None` when nothing was changed.
pub fn and_chains(script: &str) -> Option<String> {
    if !script.contains("&&") {
        return None;
    }
    let statements = split(script)?;
    if statements.iter().all(|parts| parts.len() == 1) {
        return None;
    }
    let last = statements.len() - 1;
    let written: Vec<String> = statements
        .iter()
        .enumerate()
        .map(|(index, parts)| nest(parts, index == last))
        .collect();
    Some(written.join("\n"))
}

fn nest(parts: &[String], last: bool) -> String {
    // The script's exit code is its last statement's: a chain that stopped early must fail.
    let otherwise = if last {
        " else { if ($LASTEXITCODE) { exit $LASTEXITCODE }; exit 1 }"
    } else {
        ""
    };
    let mut parts = parts.iter().rev();
    let first = parts.next().cloned().unwrap_or_default();
    parts.fold(first, |rest, part| {
        format!("{part}; if ($?) {{ {rest} }}{otherwise}")
    })
}

/// Statements, each as the commands its `&&` join.
fn split(script: &str) -> Option<Vec<Vec<String>>> {
    let mut statements = Vec::new();
    let mut parts: Vec<String> = Vec::new();
    let mut part = String::new();
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    let mut chars = script.chars().peekable();
    let mut before = ' ';
    while let Some(c) = chars.next() {
        let next = chars.peek().copied();
        if let Some(open) = quote {
            part.push(c);
            if c == '`' && open == '"' {
                part.extend(chars.next());
            } else if c == open {
                quote = None;
            }
            before = c;
            continue;
        }
        match c {
            '\'' | '"' if before == '@' => return None,
            '\'' | '"' => quote = Some(c),
            '`' => {
                part.push(c);
                part.extend(chars.next());
                before = ' ';
                continue;
            }
            '#' if before.is_whitespace() || before == ';' => return None,
            '(' | '{' | '[' => depth += 1,
            ')' | '}' | ']' => depth -= 1,
            '&' | '|' if next == Some(c) => {
                if c == '|' || depth != 0 {
                    return None;
                }
                chars.next();
                parts.push(take(&mut part)?);
                before = ' ';
                continue;
            }
            ';' | '\n' if depth == 0 => {
                if part.trim().is_empty() {
                    // A chain may go on after a line break; a stray separator is dropped.
                    if c == ';' && !parts.is_empty() {
                        return None;
                    }
                } else {
                    parts.push(take(&mut part)?);
                    statements.push(std::mem::take(&mut parts));
                }
                before = ' ';
                continue;
            }
            _ => {}
        }
        part.push(c);
        before = c;
    }
    if quote.is_some() || depth != 0 {
        return None;
    }
    if !part.trim().is_empty() {
        parts.push(take(&mut part)?);
        statements.push(parts);
    } else if !parts.is_empty() {
        return None;
    }
    // In 5.1 `2>&1` on a program makes `$?` false whenever it writes to stderr, even when it
    // succeeds, so the rest of the chain would be skipped without a word.
    let early = |parts: &Vec<String>| parts[..parts.len() - 1].iter().any(|p| p.contains("2>"));
    (!statements.iter().any(early)).then_some(statements)
}

fn take(part: &mut String) -> Option<String> {
    let text = std::mem::take(part).trim().to_string();
    (!text.is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chain_becomes_nested_conditions() {
        assert_eq!(
            and_chains(r"cd C:\w && python -m unittest").as_deref(),
            Some(
                r"cd C:\w; if ($?) { python -m unittest } else { if ($LASTEXITCODE) { exit $LASTEXITCODE }; exit 1 }"
            )
        );
        assert_eq!(
            and_chains("a && b; c").as_deref(),
            Some("a; if ($?) { b }\nc")
        );
    }

    #[test]
    fn what_it_is_not_sure_about_stays_as_it_was() {
        for script in [
            "echo 'a && b'",
            r#"echo "x `" && y""#,
            "a || b",
            "a && b || c",
            "if ($x) { a && b }",
            "a && b # then && c",
            "$t = @'\n&&\n'@",
            "python t.py 2>&1 && echo ok",
            "a &&",
            "&& a",
            "a; b",
        ] {
            assert_eq!(and_chains(script), None, "{script}");
        }
    }

    /// What it writes runs in the real shell, and stops and fails where `&&` would.
    #[cfg(windows)]
    #[test]
    fn windows_powershell_runs_the_chain() {
        let run = |script: &str| {
            let script = and_chains(script).expect("a chain");
            let out = std::process::Command::new("powershell.exe")
                .args(["-NoProfile", "-NonInteractive", "-Command", &script])
                .output()
                .expect("powershell runs");
            (
                String::from_utf8_lossy(&out.stdout).trim().to_string(),
                out.status.code(),
            )
        };
        assert_eq!(run("echo one && echo two"), ("one\r\ntwo".into(), Some(0)));
        assert_eq!(run("cmd /c exit 3 && echo two"), (String::new(), Some(3)));
        assert_eq!(
            run("cmd /c exit 3 && echo two; echo three"),
            ("three".into(), Some(0))
        );
        assert_eq!(run("echo one && cmd /c exit 4").1, Some(1));
        assert_eq!(
            run("cd C:\\no-such-folder && echo two"),
            (String::new(), Some(1))
        );
    }
}
