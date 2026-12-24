//! `a && b` and `a || b` for Windows PowerShell 5.1, which has neither operator.
//!
//! Models write it by habit, and each time the command did not run at all and cost a turn. The
//! chain is rewritten as nested `if ($?)` blocks, or as one `if` after another when it has `||`.
//! Anything this small reader is not sure about (here-strings, comments, a chain inside brackets)
//! is left as it was, so PowerShell's own error still reaches the model.

/// One command of a statement, and whether it runs when the one before it failed (`||`).
struct Part {
    text: String,
    or: bool,
}

/// `script` with its top-level chains rewritten, or `None` when nothing was changed.
pub fn and_chains(script: &str) -> Option<String> {
    if !script.contains("&&") && !script.contains("||") {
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
        .map(|(index, parts)| match parts.iter().any(|part| part.or) {
            true => row(parts, index == last),
            false => nest(parts, index == last),
        })
        .collect();
    Some(written.join("\n"))
}

/// Whether the command that just ran succeeded. In 5.1 `2>&1` on a program makes `$?` false
/// whenever it writes to stderr, so there its exit code is asked too.
fn succeeded(command: &str) -> &'static str {
    match command.contains("2>") {
        true => {
            "$? -or ($LASTEXITCODE -eq 0 -and $Error[0].FullyQualifiedErrorId -like 'NativeCommandError*')"
        }
        false => "$?",
    }
}

fn nest(parts: &[Part], last: bool) -> String {
    // The script's exit code is its last statement's: a chain that stopped early must fail.
    // `exit` would drop output PowerShell still holds back (see the stdin bootstrap).
    let otherwise = if last {
        " else { $host.SetShouldExit($(if ($LASTEXITCODE) { $LASTEXITCODE } else { 1 })) }"
    } else {
        ""
    };
    let mut parts = parts.iter().rev();
    let first = parts.next().map(|part| part.text.clone());
    parts.fold(first.unwrap_or_default(), |rest, part| {
        let ok = succeeded(&part.text);
        format!("{}; if ({ok}) {{ {rest} }}{otherwise}", part.text)
    })
}

/// A chain with `||`: each command runs or not by how the last one that ran ended.
fn row(parts: &[Part], last: bool) -> String {
    let mut out = String::new();
    for (index, part) in parts.iter().enumerate() {
        let run = format!("{}; $ramh_ok = {}", part.text, succeeded(&part.text));
        out.push_str(&match (index, part.or) {
            (0, _) => run,
            (_, true) => format!("; if (-not $ramh_ok) {{ {run} }}"),
            (_, false) => format!("; if ($ramh_ok) {{ {run} }}"),
        });
    }
    if last {
        out.push_str(
            "; $host.SetShouldExit($(if ($ramh_ok) { 0 } elseif ($LASTEXITCODE) { $LASTEXITCODE } else { 1 }))",
        );
    }
    out
}

/// Statements, each as the commands its `&&` and `||` join.
fn split(script: &str) -> Option<Vec<Vec<Part>>> {
    let mut statements = Vec::new();
    let mut parts: Vec<Part> = Vec::new();
    let mut or = false;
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
                if depth != 0 {
                    return None;
                }
                chars.next();
                parts.push(take(&mut part, or)?);
                or = c == '|';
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
                    parts.push(take(&mut part, or)?);
                    or = false;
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
        parts.push(take(&mut part, or)?);
        statements.push(parts);
    } else if !parts.is_empty() {
        return None;
    }
    Some(statements)
}

fn take(part: &mut String, or: bool) -> Option<Part> {
    let text = std::mem::take(part).trim().to_string();
    (!text.is_empty()).then_some(Part { text, or })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chain_becomes_nested_conditions() {
        assert_eq!(
            and_chains(r"cd C:\w && python -m unittest").as_deref(),
            Some(
                r"cd C:\w; if ($?) { python -m unittest } else { $host.SetShouldExit($(if ($LASTEXITCODE) { $LASTEXITCODE } else { 1 })) }"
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
            "echo 'a || b'",
            "if ($x) { a && b }",
            "if ($x) { a || b }",
            "a ||",
            "a && b # then && c",
            "$t = @'\n&&\n'@",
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
        assert_eq!(run("echo one || echo two"), ("one".into(), Some(0)));
        assert_eq!(
            run("cmd /c exit 3 || echo two && echo three"),
            ("two\r\nthree".into(), Some(0))
        );
        assert_eq!(run("cmd /c exit 3 && echo two || echo no").0, "no");
        assert_eq!(run("cmd /c exit 3 || cmd /c exit 4").1, Some(4));
        // Text on stderr is no failure.
        assert_eq!(run("cmd /c 'echo e 1>&2' 2>$null && echo two").0, "two");
        assert_eq!(run("cmd /c 'exit 3' 2>&1 || echo two").0, "two");
        assert!(
            !run("cmd /c 'echo e 1>&2' 2>&1 || echo two")
                .0
                .contains("two")
        );
        assert_eq!(
            run("cd C:\\no-such-folder && echo two"),
            (String::new(), Some(1))
        );
    }
}
