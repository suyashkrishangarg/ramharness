//! Which shell commands only read, so the scheduler may run them in parallel.
//!
//! This decides scheduling only: a read-only command still goes through the
//! permission policy as a command, and the sandbox is unchanged. A wrong "yes"
//! could race a read with a write, so the test is narrow on purpose: one
//! simple command (no chaining, pipes, redirection, substitution or script
//! blocks) whose program is on a list of read-only tools, without the flags
//! that make those tools write or run other programs. Everything else is
//! treated as a command that may write.

use crate::shell::ShellKind;

/// Characters that chain, pipe, redirect, substitute or open a script block.
const UNSAFE_CHARACTERS: &[char] = &[
    ';', '|', '&', '>', '<', '`', '$', '\n', '\r', '{', '}', '(', ')', '@',
];

/// Programs and cmdlets that only read, lowercased, without `.exe`.
const READ_ONLY_PROGRAMS: &[&str] = &[
    // POSIX and Git Bash
    "ls",
    "dir",
    "cat",
    "head",
    "tail",
    "wc",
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
    let argument = argument.to_ascii_lowercase();
    match program {
        "find" => [
            "-exec", "-execdir", "-ok", "-okdir", "-delete", "-fprint", "-fprint0", "-fprintf",
            "-fls",
        ]
        .contains(&argument.as_str()),
        "rg" => argument.starts_with("--pre"),
        "git" => argument.starts_with("--output") || argument.starts_with("--ext-diff"),
        _ => false,
    }
}

/// Whether `script` only reads; see the module docs.
pub fn is_read_only_command(script: &str, shell: ShellKind) -> bool {
    let script = script.trim();
    if script.is_empty() || script.contains(UNSAFE_CHARACTERS) {
        return false;
    }
    // cmd.exe expands %VAR% and treats ^ as an escape.
    if shell == ShellKind::Cmd && (script.contains('%') || script.contains('^')) {
        return false;
    }
    let mut words = script.split_whitespace();
    let Some(first) = words.next() else {
        return false;
    };
    let program = program_name(first);
    let arguments: Vec<&str> = words.collect();
    if program == "git" {
        let Some(subcommand) = arguments.iter().find(|word| !word.starts_with('-')) else {
            return false;
        };
        // `git -c key=value` can set a pager or hook that runs a program.
        if arguments
            .iter()
            .take_while(|word| *word != subcommand)
            .any(|word| *word == "-c" || word.starts_with("--exec-path"))
        {
            return false;
        }
        return READ_ONLY_GIT.contains(&subcommand.to_ascii_lowercase().as_str())
            && !arguments.iter().any(|word| writes_or_runs("git", word));
    }
    READ_ONLY_PROGRAMS.contains(&program.as_str())
        && !arguments.iter().any(|word| writes_or_runs(&program, word))
}

/// `C:\Tools\rg.exe` -> `rg`; `Get-Content` -> `get-content`.
fn program_name(word: &str) -> String {
    let word = word.trim_matches(|c| c == '"' || c == '\'');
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
            "C:\\Tools\\rg.exe foo",
            "wc -l data/a.txt",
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
        ] {
            assert!(!read_only(script), "{script}");
        }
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
