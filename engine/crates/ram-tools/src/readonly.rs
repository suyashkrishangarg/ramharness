//! Which shell commands only read, so the scheduler may run them in parallel.
//!
//! This decides scheduling only: a read-only command still goes through the
//! permission policy as a command, and the sandbox is unchanged. A wrong "yes"
//! could race a read with a write, so the test is narrow on purpose: plain
//! commands joined by `&&`, `||`, `;` or `|`, with no redirection to a file,
//! substitution or script block, where every program is on a list of read-only
//! tools and has no flag that makes it write or run other programs.
//! Everything else is treated as a command that may write.

use crate::shell::ShellKind;

/// Characters that redirect, substitute or open a script block when they are
/// not in quotes. A lone `&` runs a command in the background or calls one.
const UNSAFE_CHARACTERS: &[char] = &['&', '>', '<', '`', '$', '{', '}', '(', ')', '@', '\r'];

/// Redirections that write no file.
const HARMLESS_REDIRECTIONS: &[&str] = &["2>&1", "2>/dev/null", ">/dev/null", "2>$null", ">$null"];

/// Programs and cmdlets that only read, lowercased, without `.exe`.
const READ_ONLY_PROGRAMS: &[&str] = &[
    "cd",
    // POSIX and Git Bash
    "ls",
    "dir",
    "cat",
    "head",
    "tail",
    "wc",
    "cut",
    "tr",
    "nl",
    "pwd",
    "echo",
    "which",
    "tree",
    "stat",
    "file",
    "du",
    "df",
    "grep",
    "egrep",
    "fgrep",
    "rg",
    "find",
    "diff",
    "cmp",
    "md5sum",
    "sha1sum",
    "sha256sum",
    "realpath",
    "basename",
    "dirname",
    // cmd.exe
    "type",
    "where",
    "findstr",
    // PowerShell cmdlets and their aliases
    "get-content",
    "gc",
    "get-childitem",
    "gci",
    "select-string",
    "sls",
    "test-path",
    "get-item",
    "gi",
    "get-location",
    "gl",
    "resolve-path",
    "rvpa",
    "get-filehash",
    "get-command",
    "gcm",
    "write-output",
    "write-host",
    "select-object",
    "select",
    "sort-object",
    "measure-object",
    "measure",
    "format-table",
    "ft",
    "format-list",
    "fl",
    "out-string",
];

/// Git subcommands that only read.
const READ_ONLY_GIT: &[&str] = &[
    "status",
    "log",
    "diff",
    "show",
    "ls-files",
    "rev-parse",
    "blame",
    "grep",
    "describe",
    "shortlog",
];

/// Flags that make an otherwise read-only tool write or run a program.
fn writes_or_runs(program: &str, argument: &str) -> bool {
    let lower = argument.to_ascii_lowercase();
    let starts = |prefixes: &[&str]| prefixes.iter().any(|prefix| lower.starts_with(prefix));
    match program {
        "find" => starts(&["-exec", "-ok", "-delete", "-fprint", "-fls"]),
        "rg" => starts(&["--pre", "--hostname-bin"]),
        "tree" => argument.starts_with("-o"),
        "file" => argument == "-C" || starts(&["--compile"]),
        "git" => argument.starts_with("-O") || starts(&["--output", "--ext-diff", "--open-files"]),
        _ => false,
    }
}

/// Whether `script` only reads; see the module docs.
pub fn is_read_only_command(script: &str, shell: ShellKind) -> bool {
    commands(script.trim(), shell)
        .is_some_and(|commands| commands.iter().all(|words| only_reads(words)))
}

/// Whether one command, as its words without quotes, only reads.
fn only_reads(words: &[String]) -> bool {
    let Some((first, arguments)) = words.split_first() else {
        return false;
    };
    let program = program_name(first);
    if program != "git" {
        return READ_ONLY_PROGRAMS.contains(&program.as_str())
            && !arguments.iter().any(|word| writes_or_runs(&program, word));
    }
    let mut rest = arguments.iter();
    let subcommand = loop {
        match rest.next().map(String::as_str) {
            // `-C folder` only says where to look.
            Some("-C") => {
                rest.next();
            }
            // `git -c key=value` can set a pager or hook that runs a program.
            Some("-c") | None => return false,
            Some(flag) if flag.starts_with("--exec-path") || flag.starts_with("--config-env") => {
                return false;
            }
            Some(flag) if flag.starts_with('-') => {}
            Some(subcommand) => break subcommand,
        }
    };
    READ_ONLY_GIT.contains(&subcommand.to_ascii_lowercase().as_str())
        && !rest.any(|word| writes_or_runs("git", word))
}

/// Splits a script of plain commands into the words of each, with quotes
/// removed. `None` when it holds anything else.
fn commands(script: &str, shell: ShellKind) -> Option<Vec<Vec<String>>> {
    let cmd = shell == ShellKind::Cmd;
    // cmd.exe expands %VAR%, treats ^ as an escape and chains with `&`.
    // PowerShell also reads curly quotes as quotes.
    if cmd && script.contains(['%', '^', '\n', ';'])
        || script.contains([
            '\u{2018}', '\u{2019}', '\u{201a}', '\u{201c}', '\u{201d}', '\u{201e}',
        ])
    {
        return None;
    }
    let posix = shell == ShellKind::Bash;
    let mut commands = vec![Vec::new()];
    let mut word: Option<String> = None;
    let mut quote: Option<char> = None;
    let mut rest = script;
    while let Some(c) = rest.chars().next() {
        let after = &rest[c.len_utf8()..];
        if let Some(open) = quote {
            if c == open {
                quote = None;
            } else if open == '"' && matches!(c, '$' | '`') {
                return None;
            } else if open == '"' && posix && c == '\\' && after.starts_with(['"', '\\', '$', '`'])
            {
                word.get_or_insert_default().push_str(&after[..1]);
                rest = &after[1..];
                continue;
            } else {
                word.get_or_insert_default().push(c);
            }
            rest = after;
            continue;
        }
        if word.is_none()
            && let Some(redirection) = HARMLESS_REDIRECTIONS.iter().find(|redirection| {
                rest.strip_prefix(**redirection).is_some_and(|after| {
                    after.is_empty() || after.starts_with([' ', ';', '|', '\n'])
                })
            })
        {
            rest = &rest[redirection.len()..];
            continue;
        }
        let chain = ["&&", "||", ";", "|", "\n"]
            .into_iter()
            .find(|operator| rest.starts_with(operator));
        if let Some(operator) = chain {
            commands.last_mut()?.extend(word.take());
            commands.push(Vec::new());
            rest = &rest[operator.len()..];
            continue;
        }
        match c {
            '"' => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            '\'' if !cmd => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            '\\' if posix => {
                let escaped = after.chars().next().filter(|c| *c != '\n')?;
                word.get_or_insert_default().push(escaped);
                rest = &after[escaped.len_utf8()..];
                continue;
            }
            c if UNSAFE_CHARACTERS.contains(&c) => return None,
            c if c.is_whitespace() => commands.last_mut()?.extend(word.take()),
            c => word.get_or_insert_default().push(c),
        }
        rest = after;
    }
    if quote.is_some() {
        return None;
    }
    commands.last_mut()?.extend(word);
    Some(commands)
}

/// `C:\Tools\rg.exe` -> `rg`; `Get-Content` -> `get-content`.
fn program_name(word: &str) -> String {
    let name = word.rsplit(['/', '\\']).next().unwrap_or(word);
    let name = name.to_ascii_lowercase();
    name.strip_suffix(".exe")
        .map(str::to_string)
        .unwrap_or(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_only(script: &str) -> bool {
        is_read_only_command(script, ShellKind::PowerShell)
            && is_read_only_command(script, ShellKind::Bash)
    }

    #[test]
    fn simple_reads_are_read_only() {
        for script in [
            "ls -la src",
            "cat README.md",
            "Get-Content data/a.txt",
            "Get-ChildItem -Recurse src",
            "rg -n TODO src",
            "git status --short",
            "git log --oneline -5",
            "git diff HEAD~1 -- src/lib.rs",
            "find . -name *.rs",
            "wc -l data/a.txt",
            "cd src && ls",
            "git -C repo status",
            "rg 'a|b;c' src | head -5",
            "rg \"fn (a|b)\" src || echo none",
            "ls missing 2>&1; pwd",
        ] {
            assert!(read_only(script), "{script}");
        }
    }

    #[test]
    fn anything_that_can_write_or_chain_is_not() {
        for script in [
            "",
            "echo hi > out.txt",
            "cat a.txt | tee b.txt",
            "ls; rm -rf x",
            "ls && rm x",
            "Get-Content a.txt | Set-Content b.txt",
            "echo $(rm x)",
            "echo `rm x`",
            "Remove-Item old -Recurse",
            "rm -rf old",
            "python test.py",
            "cargo test",
            "find . -name x -delete",
            "find . -exec rm {} ;",
            "rg --pre ./script foo",
            "git commit -m x",
            "git checkout main",
            "git branch new",
            "git -c core.pager=evil log",
            "git diff --output=out.patch",
            "& { rm x }",
            "Get-ChildItem @args",
            "sort -o out.txt in.txt",
            "find . \"-delete\"",
            "find . -del'ete'",
            "ls && ",
            "ls & rm x",
            "ls 2>&1x",
            "ls 2>out.txt",
            "echo \"$(rm x)\"",
            "echo 'open",
            "tree -o out.txt",
            "git grep -Orm x",
        ] {
            assert!(!read_only(script), "{script}");
        }
    }

    #[test]
    fn each_shell_has_its_own_escapes() {
        let bash = |script| is_read_only_command(script, ShellKind::Bash);
        let powershell = |script| is_read_only_command(script, ShellKind::PowerShell);
        assert!(!bash("find . -del\\ete"));
        assert!(bash("rg \"say \\\"hi\\\"\" src"));
        assert!(powershell("C:\\Tools\\rg.exe foo"));
        assert!(powershell("type \"C:\\a b\\\" | Select-Object -First 5"));
        assert!(powershell("ls missing 2>$null"));
        assert!(!powershell("echo \u{201c}a\u{201d}; ls"));
        assert!(!is_read_only_command("dir ' & del x '", ShellKind::Cmd));
        assert!(!is_read_only_command("dir & del x", ShellKind::Cmd));
        assert!(is_read_only_command("dir && type a.txt", ShellKind::Cmd));
    }

    #[test]
    fn cmd_variables_and_escapes_are_not() {
        assert!(!is_read_only_command(
            "type %USERPROFILE%\\x",
            ShellKind::Cmd
        ));
        assert!(!is_read_only_command("dir ^& del x", ShellKind::Cmd));
        assert!(is_read_only_command("type README.md", ShellKind::Cmd));
    }
}
