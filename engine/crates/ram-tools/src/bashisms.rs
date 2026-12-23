//! Four bash habits, rewritten for PowerShell on Windows. Each made the whole
//! command fail and cost the model a turn: `>/dev/null`, a here-document
//! (`python - <<'EOF'`), `\"` inside a program's `-c "..."` text, and
//! `NAME=value command`.
//! Anything this small reader is not sure about stays as it was.

/// Programs whose inline script is often given in double quotes.
const INLINE: [&str; 9] = [
    "python", "python3", "py", "node", "perl", "ruby", "php", "deno", "bun",
];

/// `script` without the habits; `None` when it has none. `quotes` says that
/// the shell is Windows PowerShell 5.1, which needs a quote inside a
/// program's argument written as `` \`" ``.
pub fn rewrite(script: &str, quotes: bool) -> Option<String> {
    if let Some(text) = here_document(script, quotes) {
        return Some(text);
    }
    let text = one_line_habits(script, quotes);
    (text != script).then_some(text)
}

fn one_line_habits(script: &str, quotes: bool) -> String {
    let script = &variables(script);
    match quotes {
        true => null_device(&inline_quotes(script)),
        false => null_device(script),
    }
}

/// Walks `text` and calls `at` for each byte outside quotes. `at` says how
/// many bytes to replace and with what.
fn outside_quotes(text: &str, mut at: impl FnMut(&str) -> Option<(usize, String)>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut quote: Option<char> = None;
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if let Some(open) = quote {
            if c == '`' && open == '"' {
                let width = 1 + rest[1..].chars().next().map_or(0, char::len_utf8);
                out.push_str(&rest[..width]);
                rest = &rest[width..];
                continue;
            }
            if c == open {
                quote = None;
            }
        } else if let Some((width, with)) = at(rest) {
            out.push_str(&with);
            rest = &rest[width..];
            continue;
        } else if c == '"' || c == '\'' {
            quote = Some(c);
        }
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

fn null_device(script: &str) -> String {
    if !script.contains("/dev/null") {
        return script.to_string();
    }
    outside_quotes(script, |rest| {
        for (start, with) in [("&>", "*>$null"), (">", ">$null")] {
            if let Some(after) = rest.strip_prefix(start) {
                let after = after.trim_start_matches('>');
                let path = after.trim_start_matches(' ');
                if let Some(end) = path.strip_prefix("/dev/null")
                    && !end.starts_with(|c: char| c.is_alphanumeric() || "/._-".contains(c))
                {
                    return Some((rest.len() - end.len(), with.to_string()));
                }
            }
        }
        None
    })
}

/// `NAME=value command` and `export NAME=value` set a variable for a program.
fn variables(script: &str) -> String {
    // A line of a here-string only looks like a command.
    if !script.contains('=') || script.contains("@'") || script.contains("@\"") {
        return script.to_string();
    }
    outside_quotes(script, |rest| {
        let before = script[..script.len() - rest.len()].trim_end_matches([' ', '\t']);
        if !(before.is_empty() || before.ends_with(['\n', ';']) || before.ends_with("&&")) {
            return None;
        }
        let (export, mut left) = match rest.strip_prefix("export ") {
            Some(after) => (true, after.trim_start_matches(' ')),
            None => (false, rest),
        };
        let mut set = Vec::new();
        while let Some((name, value, after)) = assignment(left) {
            set.push(format!("$env:{name}={value}"));
            left = after.trim_start_matches(' ');
        }
        if set.is_empty() {
            return None;
        }
        let ends = left.is_empty() || left.starts_with(['\r', '\n', ';', '&', '|']);
        // Without a command after it, `NAME=value` is something else.
        if ends != export {
            return None;
        }
        let set = set.join("; ");
        // PowerShell 7 takes no bare assignment before `&&`.
        let with = match (script.contains("&&"), export) {
            (true, true) => format!("$({set}) "),
            (true, false) => format!("$({set}) && "),
            (false, true) => set,
            (false, false) => format!("{set}; "),
        };
        Some((rest.len() - left.len(), with))
    })
}

/// The name, the value as PowerShell writes it, and what follows.
fn assignment(text: &str) -> Option<(&str, String, &str)> {
    let (name, rest) = text.split_once('=')?;
    if name.starts_with(|c: char| c.is_ascii_digit())
        || name.is_empty()
        || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return None;
    }
    let (value, after) = match rest.chars().next() {
        Some(quote @ ('\'' | '"')) => rest[1..].split_once(quote)?,
        _ => rest.split_at(
            rest.find(|c: char| c.is_whitespace() || ";&|".contains(c))
                .unwrap_or(rest.len()),
        ),
    };
    if !after.is_empty() && !after.starts_with(|c: char| c.is_whitespace() || ";&|".contains(c)) {
        return None;
    }
    if ["$PWD", "$(pwd)"].contains(&value) {
        return Some((name, "\"$PWD\"".to_string(), after));
    }
    // A list of folders is parted by `;` on Windows.
    let list = name.ends_with("PATH") && value.contains(':');
    (!list && !value.contains(['$', '`', '\'', '"', '\\', '(', '\n']))
        .then(|| (name, format!("'{value}'"), after))
}

/// In bash `\"` is a quote inside a double-quoted argument. PowerShell ends
/// the string there.
fn inline_quotes(script: &str) -> String {
    if !script.contains("\\\"") {
        return script.to_string();
    }
    let mut out = String::with_capacity(script.len() + 16);
    let mut rest = script;
    while let Some(at) = [" -c \"", " -e \"", " --eval \""]
        .iter()
        .filter_map(|flag| rest.find(flag).map(|at| at + flag.len()))
        .min()
    {
        let (before, body) = rest.split_at(at);
        out.push_str(before);
        rest = body;
        let program = before
            .rsplit(['|', ';', '&', '\n', '('])
            .next()
            .unwrap_or_default()
            .split_whitespace()
            .next()
            .and_then(|word| word.rsplit(['/', '\\']).next())
            .unwrap_or_default()
            .trim_end_matches(".exe");
        if !INLINE.contains(&program) {
            continue;
        }
        // Up to the closing quote, as bash reads it.
        let mut escaped = false;
        let end = body.char_indices().find_map(|(index, c)| {
            if escaped {
                escaped = false;
                return None;
            }
            escaped = c == '\\' || c == '`';
            (c == '"').then_some(index)
        });
        let Some(end) = end else { continue };
        out.push_str(&body[..end].replace("\\\"", "\\`\""));
        rest = &body[end..];
    }
    out.push_str(rest);
    out
}

/// `cmd <<'EOF'`, the text, `EOF`: the text becomes a here-string that is
/// piped into `cmd`, or written to the file for `cat > file <<EOF`.
fn here_document(script: &str, quotes: bool) -> Option<String> {
    let start = script.find("<<")?;
    let line_start = script[..start].rfind('\n').map_or(0, |at| at + 1);
    let line_end = script[start..].find('\n').map(|at| start + at)?;
    let before = &script[line_start..start];
    // Not a here-document when the marks stand inside quotes.
    if before.matches('"').count() % 2 == 1 || before.matches('\'').count() % 2 == 1 {
        return None;
    }
    let after = script[start + 2..line_end]
        .trim_start_matches('-')
        .trim_start();
    let (tag, rest_of_line) = match after.chars().next()? {
        quote @ ('\'' | '"') => after[1..].split_once(quote)?,
        _ => {
            let end = after
                .find(|c: char| !c.is_alphanumeric() && c != '_')
                .unwrap_or(after.len());
            after.split_at(end)
        }
    };
    if tag.is_empty() || !tag.chars().all(|c| c.is_alphanumeric() || c == '_') {
        return None;
    }
    let mut body = Vec::new();
    let mut lines = script[line_end + 1..].split('\n');
    loop {
        let line = lines.next()?.trim_end_matches('\r');
        if line.trim() == tag {
            break;
        }
        // This would end the here-string.
        if line.starts_with("'@") {
            return None;
        }
        body.push(line);
    }
    let later: Vec<&str> = lines.collect();
    let later = later.join("\n");
    if later.contains("<<") {
        return None;
    }
    // The command that reads the text is the last one before the marks.
    let cut = ["&&", ";", "||"]
        .iter()
        .filter_map(|mark| before.rfind(mark).map(|at| at + mark.len()))
        .max()
        .unwrap_or(0);
    let (ahead, command) = before.split_at(cut);
    let command = command.trim();
    let rest_of_line = rest_of_line.trim();
    let reader = match command
        .strip_prefix("cat")
        .map(str::trim_start)
        .filter(|rest| rest.is_empty() || rest.starts_with('>'))
    {
        Some(target) => {
            // `cat > file <<EOF` and `cat <<EOF > file`.
            let target = if target.is_empty() {
                rest_of_line
            } else {
                target
            };
            let file = target.strip_prefix('>')?.trim().trim_matches(['"', '\'']);
            if file.is_empty() || file.contains(['>', '|', ';', '&', '\'', '$']) {
                return None;
            }
            format!(
                "[IO.File]::WriteAllText($ExecutionContext.SessionState.Path.\
                 GetUnresolvedProviderPathFromPSPath('{file}'), $ramh_text + \"`n\")"
            )
        }
        None if command.is_empty() || command.contains(['<', '>']) => return None,
        None => format!("$ramh_text | {command} {rest_of_line}")
            .trim_end()
            .to_string(),
    };
    // The text itself stays as it is; the commands around it do not.
    let commands = |script: &str| {
        let script = one_line_habits(script, quotes);
        crate::chain::and_chains(&script).unwrap_or(script)
    };
    let mut out = format!(
        "{}$ramh_text = @'\n{}\n'@\n{}",
        one_line_habits(&script[..line_start], quotes),
        body.join("\n"),
        commands(&format!("{ahead} {reader}")).trim_start()
    );
    if !later.trim().is_empty() {
        out.push('\n');
        out.push_str(&commands(&later));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_null_device_has_another_name() {
        for (bash, powershell) in [
            ("git log 2>/dev/null | head -5", "git log 2>$null | head -5"),
            ("x > /dev/null 2>&1", "x >$null 2>&1"),
            ("x &>/dev/null", "x *>$null"),
        ] {
            assert_eq!(rewrite(bash, true).as_deref(), Some(powershell));
        }
        for same in ["echo '>/dev/null'", "ls /dev/null", "x >/dev/nullable"] {
            assert_eq!(rewrite(same, true), None, "{same}");
        }
    }

    #[test]
    fn a_variable_before_a_command_is_set_for_it() {
        for (bash, powershell) in [
            ("A=. python t.py", "$env:A='.'; python t.py"),
            ("A=1 B='x y' run", "$env:A='1'; $env:B='x y'; run"),
            ("export A=1\nrun", "$env:A='1'\nrun"),
            ("PYTHONPATH=$PWD run", "$env:PYTHONPATH=\"$PWD\"; run"),
            ("cd x && A=1 run", "cd x && $($env:A='1') && run"),
            ("export A=1 && run", "$($env:A='1') && run"),
        ] {
            assert_eq!(rewrite(bash, true).as_deref(), Some(powershell));
        }
        for same in [
            "A=1",
            "run A=1 b",
            "$a=1; run",
            "PYTHONPATH=a:b run",
            "A=$B run",
            "python -c \"\nA=1 if x else 2\"",
            "$t = @'\nA=1 b\n'@",
        ] {
            assert_eq!(rewrite(same, true), None, "{same}");
        }
    }

    /// What it writes runs in the real shell, also in a chain.
    #[cfg(windows)]
    #[test]
    fn windows_powershell_sees_the_variable() {
        for script in [
            "RAM_T=yes cmd /c echo %RAM_T%",
            "cd . && RAM_T=yes cmd /c echo %RAM_T%",
            "export RAM_T=yes && cmd /c echo %RAM_T%",
        ] {
            let text = rewrite(script, true).expect("rewritten");
            let text = crate::chain::and_chains(&text).unwrap_or(text);
            let out = std::process::Command::new("powershell.exe")
                .args(["-NoProfile", "-NonInteractive", "-Command", &text])
                .output()
                .expect("powershell runs");
            assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "yes", "{text}");
        }
    }

    #[test]
    fn quotes_inside_an_inline_script_are_kept() {
        assert_eq!(
            rewrite(r#"cd x && python -c "print(\"hi\")" "#, true).as_deref(),
            Some("cd x && python -c \"print(\\`\"hi\\`\")\" ")
        );
        for same in [
            r#"python -c "print('hi')""#,
            r#"dir "C:\some dir\" -c "x\""#,
        ] {
            assert_eq!(rewrite(same, true), None, "{same}");
        }
        assert_eq!(rewrite(r#"python -c "print(\"hi\")""#, false), None);
    }

    #[test]
    fn commands_around_a_here_document_are_rewritten_too() {
        let script = "cat > a <<'E'\nx >/dev/null\nE\ncat a 2>/dev/null";
        let text = rewrite(script, true).expect("rewritten");
        assert!(text.contains("x >/dev/null\n'@"), "{text}");
        assert!(text.ends_with("cat a 2>$null"), "{text}");
    }

    #[test]
    fn a_here_document_is_piped_or_written() {
        assert_eq!(
            rewrite("cd x && python - <<'EOF'\nprint(\"a\")\nEOF\n", true).as_deref(),
            Some(
                "$ramh_text = @'\nprint(\"a\")\n'@\ncd x; if ($?) { $ramh_text | python - } else { if ($LASTEXITCODE) { exit $LASTEXITCODE }; exit 1 }"
            )
        );
        let file = rewrite("cat > a.py << EOF\nx = 1\nEOF\npython a.py", true).expect("rewritten");
        assert!(file.contains("PSPath('a.py'), $ramh_text"), "{file}");
        assert!(file.ends_with("\npython a.py"), "{file}");
        for same in [
            "echo \"a << b\"\nEOF",
            "python - <<'EOF'\nno end",
            "python -c \"print(1 << 2)\"",
        ] {
            assert_eq!(rewrite(same, true), None, "{same}");
        }
    }
}
