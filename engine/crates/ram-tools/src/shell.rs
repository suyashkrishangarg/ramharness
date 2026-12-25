//! Shell discovery and exact argv construction.
//!
//! The engine never assembles a shell string and hopes a backend quotes it.
//! Each shell gets an explicit argv: the program, its non-interactive flags and
//! the script as one argument. [`crate::dispatch`] hands that argv to
//! [`ram_sandbox::CommandSpec`].

use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;

use ram_sandbox::CommandSpec;

use crate::error::ToolFailure;

/// The shells the v1 tools can drive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellKind {
    Bash,
    PowerShell,
    Cmd,
}

impl ShellKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Bash => "bash",
            Self::PowerShell => "powershell",
            Self::Cmd => "cmd",
        }
    }
}

/// One discovered shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shell {
    pub kind: ShellKind,
    pub program: PathBuf,
}

impl Shell {
    /// True for Windows PowerShell 5.1 (`powershell.exe`). It lacks the `&&`
    /// and `||` operators of PowerShell 7 (`pwsh`), which models assume.
    pub fn is_windows_powershell(&self) -> bool {
        self.kind == ShellKind::PowerShell
            && self
                .program
                .file_stem()
                .is_some_and(|stem| stem.eq_ignore_ascii_case("powershell"))
    }

    /// The argv for running `script` non-interactively.
    pub fn argv(&self, script: &str) -> Vec<String> {
        let flags: &[&str] = match self.kind {
            ShellKind::Bash => &["--noprofile", "--norc", "-c"],
            ShellKind::PowerShell => &[
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
            ],
            ShellKind::Cmd => &["/d", "/c"],
        };
        let mut argv = Vec::with_capacity(flags.len() + 2);
        argv.push(self.program.to_string_lossy().into_owned());
        argv.extend(flags.iter().map(|flag| (*flag).to_string()));
        argv.push(if self.kind == ShellKind::PowerShell {
            match cfg!(windows) {
                true => format!("{POWERSHELL_FILTERS}{POWERSHELL_LOCATION}{script}"),
                false => format!("{POWERSHELL_LOCATION}{script}"),
            }
        } else {
            script.to_string()
        });
        argv
    }

    /// Like [`Self::argv`] for bash, with an end of its own: when the script
    /// left programs running, it says so ([`left_running`]) and, with `stay`,
    /// lives as long as they do. It also names a program whose failure a pipe
    /// hid (`pipes.sh`). Returns the argv and the variables it needs.
    ///
    /// On Unix the script is not in the argv: `pkill -f "app serve"` matched
    /// the shell that ran it, and the call died without a word.
    pub fn attended(&self, script: &str, stay: bool) -> (Vec<String>, Vec<(String, String)>) {
        let wait = if stay { "wait || :; " } else { "" };
        let watched = has_a_pipe_to_watch(script);
        let say = if watched { "__ramh_say; " } else { "" };
        let end = format!(
            "__ramh_end() {{ local r=$? j; {say}j=$(jobs -pr); if [ -n \"$j\" ]; then \
             printf '\\036left:%s:%s\\036\\n' \"$r\" \"${{j//$'\\n'/ }}\"; {wait}fi; exit \"$r\"; }}; \
             trap __ramh_end EXIT; disown() {{ :; }}; "
        );
        let pipes = if watched { PIPES } else { "" };
        // The statuses of a pipe in the last line are gone once `eval` ends.
        let last = script.trim_end().lines().last().unwrap_or_default();
        let keep = if watched && last.contains('|') && !last.ends_with('\\') {
            "$'\\n'__ramh_keep"
        } else {
            ""
        };
        let mut argv = self.argv("");
        argv.pop();
        if cfg!(unix) {
            argv.push(format!(
                "{end}__ramh=${SCRIPT_VARIABLE}; __ramh_p=${PIPES_VARIABLE}; \
                 unset {SCRIPT_VARIABLE} {PIPES_VARIABLE}; eval \"$__ramh_p\"; eval \"$__ramh\"{keep}"
            ));
            let variables = vec![
                (SCRIPT_VARIABLE.to_string(), script.to_string()),
                (PIPES_VARIABLE.to_string(), pipes.to_string()),
            ];
            (argv, variables)
        } else {
            argv.push(format!(
                "{end}__ramh=$1 __ramh_p=$2; shift 2; eval \"$__ramh_p\"; eval \"$__ramh\"{keep}"
            ));
            argv.push("bash".to_string());
            argv.push(script.to_string());
            argv.push(pipes.to_string());
            (argv, Vec::new())
        }
    }

    /// The argv of a shell that reads its script from stdin, so it can be
    /// started before the script is known (ram_sandbox::Prestarted). `None`
    /// for shells that start fast enough not to need it.
    pub fn stdin_argv(&self) -> Option<Vec<String>> {
        (self.kind == ShellKind::PowerShell).then(|| self.argv(POWERSHELL_STDIN_BOOTSTRAP))
    }

    /// Builds a [`CommandSpec`] for one script.
    pub fn command(
        &self,
        script: &str,
        cwd: &Path,
        timeout: Duration,
    ) -> Result<CommandSpec, ToolFailure> {
        CommandSpec::new(self.argv(script), cwd, timeout).map_err(|error| {
            ToolFailure::invalid(
                format!("could not build a command: {error}"),
                "Check the command and timeout, then retry.",
            )
        })
    }

    /// Directories that must be readable and on `PATH` for this shell to work.
    pub fn search_dirs(&self) -> Vec<PathBuf> {
        let mut dirs = Vec::new();
        if let Some(parent) = self.program.parent() {
            dirs.push(parent.to_path_buf());
        }
        if self.kind == ShellKind::Bash
            && let Some(root) = git_root(&self.program)
        {
            dirs.push(root.join("bin"));
            dirs.push(root.join("usr").join("bin"));
            dirs.push(root.join("mingw64").join("bin"));
        }
        dirs
    }
}

/// Carries the script to a bash that must not show it in its argv.
const SCRIPT_VARIABLE: &str = "RAMHARNESS_SCRIPT";
/// Carries [`PIPES`] the same way: `pkill -f` must not find its words either.
const PIPES_VARIABLE: &str = "RAMHARNESS_PIPES";
/// Notices a failure that a pipe hides.
const PIPES: &str = include_str!("pipes.sh");

/// Whether a bash script has a pipe whose first program could fail unseen. A
/// script that looks at the statuses itself is left alone, and so is one that
/// traces itself: it would show our lines.
fn has_a_pipe_to_watch(script: &str) -> bool {
    let own = ["pipefail", "PIPESTATUS", "xtrace", "DEBUG"];
    let traces = script.split("set -").skip(1).any(|rest| {
        rest.split(|c: char| !c.is_ascii_alphabetic())
            .next()
            .is_some_and(|flags| flags.contains('x'))
    });
    script.replace("||", "").contains('|') && !traces && !own.iter().any(|w| script.contains(w))
}

/// What a bash started with [`Shell::attended`] left running when its script
/// ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftRunning {
    /// The script's exit code.
    pub code: i32,
    /// The process ids, separated by spaces.
    pub pids: String,
}

/// Finds the note of [`Shell::attended`] in `output`: the output without it,
/// and what it says.
pub fn left_running(output: &str) -> Option<(String, LeftRunning)> {
    const START: &str = "\u{1e}left:";
    let start = output.find(START)?;
    let rest = &output[start + START.len()..];
    let end = rest.find('\u{1e}')?;
    let (code, pids) = rest[..end].split_once(':')?;
    let left = LeftRunning {
        code: code.parse().ok()?,
        pids: pids.trim().to_string(),
    };
    let after = &rest[end + 1..];
    let after = after.strip_prefix('\n').unwrap_or(after);
    Some((format!("{}{after}", &output[..start]), left))
}

/// Whether a bash script sends something to the background with `&`. A wrong
/// yes only makes the call look for a note that does not come.
pub fn sends_to_background(script: &str) -> bool {
    let bytes = script.as_bytes();
    let mut quote = None;
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        match (quote, byte) {
            (Some(b'\''), b'\'') | (Some(b'"'), b'"') => quote = None,
            (Some(b'\''), _) => {}
            (_, b'\\') => at += 1,
            (None, b'\'' | b'"') => quote = Some(byte),
            (None, b'&') => {
                let before = at.checked_sub(1).map(|i| bytes[i]);
                let after = bytes.get(at + 1).copied();
                if after == Some(b'&') {
                    at += 1;
                } else if after != Some(b'>') && !matches!(before, Some(b'>' | b'<' | b'|')) {
                    return true;
                }
            }
            _ => {}
        }
        at += 1;
    }
    false
}

/// Puts PowerShell in its process's folder when it could not get there itself.
///
/// PowerShell reads every folder above a path before it goes there. A sandbox
/// that shows only the workspace refuses that, and PowerShell then starts at
/// `C:\\` without a word: each relative path misses. A drive rooted at the
/// topmost readable folder needs none of the folders above it, and programs
/// started there still get the real path. `cd` to a full path goes through the
/// drive too. Off Windows, and wherever PowerShell got there, nothing happens.
pub const POWERSHELL_LOCATION: &str = concat!(
    "& { $d = [Environment]::CurrentDirectory; ",
    "if ([IO.Path]::DirectorySeparatorChar -ne '\\' -or ([string]$PWD.ProviderPath).TrimEnd('\\') -eq $d.TrimEnd('\\')) { return }; ",
    "$r = $d; while ($true) { $up = [IO.Path]::GetDirectoryName($r); if (-not $up) { break }; ",
    "try { $null = [IO.Directory]::GetDirectories($up) } catch { break }; $r = $up }; ",
    "try { $null = New-PSDrive -Name work -PSProvider FileSystem -Root $r -Scope Global -ErrorAction Stop; ",
    "$global:__ramh_root = $r.TrimEnd('\\'); ",
    "function global:Set-Location { param([Parameter(Position = 0)][Alias('Path')][string]$LiteralPath = 'work:\\', [switch]$PassThru) ",
    "$p = $LiteralPath.Replace('/', '\\'); $r = $global:__ramh_root; ",
    "if ($p -eq $r -or $p.StartsWith($r + '\\', [StringComparison]::OrdinalIgnoreCase)) { $p = 'work:\\' + $p.Substring($r.Length).TrimStart('\\') }; ",
    "Microsoft.PowerShell.Management\\Set-Location -LiteralPath $p -PassThru:$PassThru }; ",
    "Set-Location $d -ErrorAction Stop } ",
    "catch { [Console]::Error.WriteLine('ramharness: PowerShell could not open ' + $d + ', so relative paths start at ' + $PWD.Path + '. Use full paths.') } }; "
);

/// `head`, `tail`, `grep`, `wc`, `sed -n` and `timeout` for Windows, as much as
/// is used around another command. Any other `sed` goes to the real one.
///
/// Models write them by habit. Windows has none of them, and the ones that
/// come with Git cannot start in the sandbox and fail without a word. Its own
/// `timeout` only waits; ours runs the command and leaves the limit to the
/// tool, which has one anyway.
pub const POWERSHELL_FILTERS: &str = include_str!("filters.ps1");

/// What PowerShell runs when its script comes on stdin.
///
/// It behaves like `-Command <script>`: the script runs in the global scope,
/// `exit N` exits with N, and the exit code is 1 when the last statement
/// failed. The helpers live in a child scope so a script's `$s` or `$e`
/// starts empty. Differences, measured against `-Command` on 23 scripts
/// (20 identical): a parse error also shows its position and every error,
/// and a top-level `Write-Error` names the script block. Output is UTF-8;
/// with `-Command` and redirected output, Windows PowerShell 5.1 writes the
/// OEM code page and any non-ASCII text arrived garbled.
///
/// What `Start-Process` and `Start-Job` started is noted, and said at the end
/// as [`Shell::attended`] does ([`left_running`]). With [`POWERSHELL_STAYS`]
/// before the script, the shell then lives as long as they do.
pub const POWERSHELL_STDIN_BOOTSTRAP: &str = concat!(
    "$global:__ramh_left = @(); $global:__ramh_code = 0; $global:__ramh_stay = $false; ",
    "function global:Start-Process { $own = @($args) -like '-pas*'; ",
    "$p = if ($own) { Microsoft.PowerShell.Management\\Start-Process @args } ",
    "else { Microsoft.PowerShell.Management\\Start-Process @args -PassThru }; ",
    "$global:__ramh_left += @($p); if ($own) { $p } }; ",
    "$__ramh = & { ",
    "$u = New-Object Text.UTF8Encoding $false; ",
    "try { [Console]::OutputEncoding = $u } catch {}; ",
    "$global:OutputEncoding = $u; ",
    "$s = (New-Object IO.StreamReader([Console]::OpenStandardInput(), $u)).ReadToEnd(); ",
    "$t = $null; $e = $null; ",
    "$null = [Management.Automation.Language.Parser]::ParseInput($s, [ref]$t, [ref]$e); ",
    "if ($e.Count -gt 0) { ",
    "[Console]::Error.Write(((New-Object Management.Automation.ParseException (,$e)).ErrorRecord | Out-String)); ",
    "exit 1 }; ",
    // Not `exit 1`: PowerShell holds a table back for a moment to measure its
    // columns, and `exit` throws it away. A model asked which programs there
    // are, got an empty failure and did without Python (2026-12-24).
    // Text on stderr that `2>&1` caught counts as a failure in Windows
    // PowerShell, even when the program says it succeeded.
    "[ScriptBlock]::Create($s + \"`n\" + 'if (-not $? -and -not ($LASTEXITCODE -eq 0 -and $Error[0].FullyQualifiedErrorId -like ''NativeCommandError*'')) { $global:__ramh_code = 1; $host.SetShouldExit(1) }') }; ",
    // `finally` runs after `exit`, too.
    "try { . $__ramh } finally { ",
    "$j = @(Get-Job -State Running); ",
    "$l = @($global:__ramh_left | Where-Object { $_ -and -not $_.HasExited }); ",
    "if ($l -or $j) { $i = @($l | ForEach-Object { $_.Id }); if ($j) { $i += $PID }; ",
    "[Console]::Out.Write([string][char]30 + 'left:' + $global:__ramh_code + ':' + ($i -join ' ') + [char]30 + \"`n\"); ",
    "[Console]::Out.Flush(); ",
    "if ($global:__ramh_stay) { foreach ($x in $l) { $x.WaitForExit() }; if ($j) { $null = $j | Wait-Job } } } }"
);

/// Put before a script for [`POWERSHELL_STDIN_BOOTSTRAP`] whose programs stay.
pub const POWERSHELL_STAYS: &str = "$global:__ramh_stay = $true; ";

/// Whether a PowerShell script starts a program without waiting for it. One
/// that opens with what must come first (`param`, `using`) is left alone.
pub fn starts_a_process(script: &str) -> bool {
    let script = script.trim_start().to_ascii_lowercase();
    !script.starts_with("param")
        && !script.starts_with("using ")
        && (script.contains("start-job")
            || (script.contains("start-process") && !script.contains("-wait")))
}

/// The shells found on this host.
#[derive(Debug, Clone, Default)]
pub struct ShellInventory {
    pub bash: Option<Shell>,
    pub pwsh: Option<Shell>,
    pub cmd: Option<Shell>,
}

impl ShellInventory {
    pub fn discover() -> Self {
        let bash = discover_bash();
        let pwsh = discover_powershell();
        let cmd = discover_cmd();
        Self { bash, pwsh, cmd }
    }

    pub fn shell_for(&self, tool: &str) -> Option<&Shell> {
        match tool {
            "bash" => self.bash.as_ref(),
            "pwsh" => self.pwsh.as_ref(),
            _ => None,
        }
    }

    pub fn all(&self) -> Vec<&Shell> {
        [self.bash.as_ref(), self.pwsh.as_ref(), self.cmd.as_ref()]
            .into_iter()
            .flatten()
            .collect()
    }
}

fn discover_bash() -> Option<Shell> {
    if let Some(program) = env_program("RAMHARNESS_BASH") {
        return Some(Shell {
            kind: ShellKind::Bash,
            program,
        });
    }
    let mut candidates = vec![
        PathBuf::from(r"C:\Program Files\Git\bin\bash.exe"),
        PathBuf::from(r"C:\Program Files\Git\usr\bin\bash.exe"),
    ];
    candidates.extend(find_on_path(&["bash.exe", "bash"]));
    candidates
        .into_iter()
        .filter(|path| path.is_file() && !is_wsl_stub(path))
        .map(|program| Shell {
            kind: ShellKind::Bash,
            program,
        })
        .next()
}

fn discover_powershell() -> Option<Shell> {
    if let Some(program) = env_program("RAMHARNESS_PWSH") {
        return Some(Shell {
            kind: ShellKind::PowerShell,
            program,
        });
    }
    let mut candidates = vec![PathBuf::from(r"C:\Program Files\PowerShell\7\pwsh.exe")];
    candidates.extend(find_on_path(&["pwsh.exe", "pwsh"]));
    candidates.push(PathBuf::from(
        r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe",
    ));
    candidates.extend(find_on_path(&["powershell.exe", "powershell"]));
    candidates
        .into_iter()
        .filter(|path| path.is_file())
        .map(|program| Shell {
            kind: ShellKind::PowerShell,
            program,
        })
        .next()
}

fn discover_cmd() -> Option<Shell> {
    let mut candidates = Vec::new();
    if let Some(comspec) = std::env::var_os("COMSPEC") {
        candidates.push(PathBuf::from(comspec));
    }
    candidates.push(PathBuf::from(r"C:\Windows\System32\cmd.exe"));
    candidates
        .into_iter()
        .filter(|path| path.is_file())
        .map(|program| Shell {
            kind: ShellKind::Cmd,
            program,
        })
        .next()
}

fn env_program(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .map(PathBuf::from)
        .filter(|path| path.is_file())
}

fn find_on_path(names: &[&str]) -> Vec<PathBuf> {
    let Some(path) = std::env::var_os("PATH") else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for directory in std::env::split_paths(&path) {
        for name in names {
            let candidate = directory.join(name);
            if candidate.is_file() {
                found.push(candidate);
            }
        }
    }
    found
}

/// The `WindowsApps` `bash.exe` is a WSL launcher, not Git Bash; running it
/// would leave the Windows sandbox entirely.
fn is_wsl_stub(path: &Path) -> bool {
    let text = path.to_string_lossy();
    text.contains("WindowsApps") || text.ends_with(r"System32\bash.exe")
}

fn git_root(bash: &Path) -> Option<PathBuf> {
    let bin = bash.parent()?;
    let root = bin.parent()?;
    let has_usr_bin = root.join("usr").join("bin").is_dir();
    if has_usr_bin {
        Some(root.to_path_buf())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn grep_shows_the_lines_around_a_match() {
        let run = |command: &str| {
            let script = format!(
                "{POWERSHELL_FILTERS}\n$t = 1..12 | ForEach-Object {{ \"line $_\" }}; $t | {command}"
            );
            let out = std::process::Command::new("powershell.exe")
                .args(["-NoProfile", "-NonInteractive", "-Command", &script])
                .output()
                .expect("powershell runs");
            String::from_utf8_lossy(&out.stdout)
                .trim()
                .replace("\r\n", "|")
        };
        assert_eq!(run("grep -A 2 -n 'line 3$'"), "3:line 3|4-line 4|5-line 5");
        assert_eq!(run("grep -B1 'line 5'"), "line 4|line 5");
        assert_eq!(
            run("grep -C1 -E 'line (2|9)$'"),
            "line 1|line 2|line 3|--|line 8|line 9|line 10"
        );
        assert_eq!(run("grep 'line 1$'"), "line 1");
    }

    /// PowerShell holds a table back to measure its columns, and `exit` threw
    /// it away.
    #[cfg(windows)]
    #[test]
    fn a_table_is_shown_even_when_the_last_command_fails() {
        use std::io::Write;
        let run = |script: &str| {
            let mut child = std::process::Command::new("powershell.exe")
                .args(["-NoProfile", "-NonInteractive", "-Command"])
                .arg(POWERSHELL_STDIN_BOOTSTRAP)
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .spawn()
                .expect("powershell runs");
            child
                .stdin
                .take()
                .expect("stdin")
                .write_all(script.as_bytes())
                .expect("script");
            let out = child.wait_with_output().expect("output");
            (
                String::from_utf8_lossy(&out.stdout).into_owned(),
                out.status.code(),
            )
        };
        let (shown, code) = run(
            "Get-Command Get-Item, no-such-program -ErrorAction SilentlyContinue | Select-Object Name, Source",
        );
        assert!(shown.contains("Get-Item"), "{shown}");
        assert_eq!(code, Some(1));
        assert_eq!(run("exit 3").1, Some(3));
        assert_eq!(run("cmd /c exit 4").1, Some(1));
        assert_eq!(run("'fine'").1, Some(0));
    }

    #[test]
    fn a_started_program_is_noticed_in_powershell() {
        assert!(starts_a_process("Start-Process node -ArgumentList app.js"));
        assert!(starts_a_process("$j = Start-Job { npm start }"));
        assert!(!starts_a_process("Start-Process setup.exe -Wait"));
        assert!(!starts_a_process("param($a); Start-Process node"));
        assert!(!starts_a_process("Get-Process node"));
    }

    #[test]
    fn bash_argv_is_exact_and_non_interactive() {
        let shell = Shell {
            kind: ShellKind::Bash,
            program: PathBuf::from(r"C:\Program Files\Git\bin\bash.exe"),
        };
        let argv = shell.argv("echo hi");
        assert_eq!(argv[0], r"C:\Program Files\Git\bin\bash.exe");
        assert_eq!(&argv[1..4], &["--noprofile", "--norc", "-c"]);
        assert_eq!(argv[4], "echo hi");
    }

    #[test]
    fn powershell_argv_disables_profiles() {
        let shell = Shell {
            kind: ShellKind::PowerShell,
            program: PathBuf::from("pwsh.exe"),
        };
        let argv = shell.argv("Write-Output hi");
        assert!(argv.contains(&"-NoProfile".to_string()));
        assert!(argv.contains(&"-NonInteractive".to_string()));
        assert!(
            argv.last()
                .is_some_and(|last| last.ends_with("}; Write-Output hi"))
        );
    }

    #[test]
    fn a_failure_hidden_by_a_pipe_is_named() {
        let Some(bash) = discover_bash() else { return };
        let run = |script: &str| {
            let (argv, variables) = bash.attended(script, false);
            let out = std::process::Command::new(&argv[0])
                .args(&argv[1..])
                .envs(variables)
                .output()
                .expect("bash runs");
            assert!(out.stderr.is_empty(), "{script}: {out:?}");
            let text = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
            (text.trim().to_string(), out.status.code())
        };
        let hid = |text: &str| (text.to_string(), Some(0));
        // In the last line, before other commands, in a loop, in brackets.
        assert_eq!(
            run("sh -c 'echo a; exit 4' 2>&1 | tail -1"),
            hid("a\n\n[sh -c 'echo a; exit 4' ended with 4; the pipe hid it]")
        );
        assert_eq!(
            run("set -eu; false | cat\necho on"),
            hid("on\n\n[false ended with 1; the pipe hid it]")
        );
        assert_eq!(
            run("for i in 1 2; do false | cat; done; true"),
            hid("[false ended with 1; the pipe hid it]")
        );
        assert_eq!(
            run("cd /; (exit 3) | cat"),
            hid("[the first program of a pipe ended with 3; the pipe hid it]")
        );
        // Nothing to say, and nothing changed.
        for (script, text, code) in [
            ("echo a | cat", "a", 0),
            ("grep nothing /dev/null | cat", "", 0),
            ("yes | head -1", "y", 0),
            ("echo a | grep b", "", 1),
            ("false || echo or", "or", 0),
            ("false | cat; echo ${PIPESTATUS[0]}", "1", 0),
            ("echo a | cat; echo b c >/dev/null; echo $_", "a\nc", 0),
            ("echo a | cat; exit 7", "a", 7),
            ("cat <<'X' | cat\na\nX", "a", 0),
        ] {
            assert_eq!(run(script), (text.to_string(), Some(code)), "{script}");
        }
    }

    #[test]
    fn wsl_stubs_are_not_bash() {
        assert!(is_wsl_stub(Path::new(
            r"C:\Users\me\AppData\Local\Microsoft\WindowsApps\bash.exe"
        )));
        assert!(!is_wsl_stub(Path::new(
            r"C:\Program Files\Git\bin\bash.exe"
        )));
    }

    #[test]
    fn discovery_finds_a_real_shell_on_this_host() {
        let inventory = ShellInventory::discover();
        assert!(inventory.bash.is_some() || inventory.pwsh.is_some());
        // cmd.exe exists only on Windows.
        assert_eq!(inventory.cmd.is_some(), cfg!(windows));
        if let Some(bash) = &inventory.bash {
            assert!(!is_wsl_stub(&bash.program));
        }
    }

    #[test]
    fn a_lone_ampersand_sends_to_the_background() {
        for script in [
            "serve & sleep 1",
            "nohup ./x > log 2>&1 &",
            "a && b &\necho $!",
        ] {
            assert!(sends_to_background(script), "{script}");
        }
        for script in [
            "a && b",
            "make 2>&1 | tail",
            "x &> log",
            "a |& b",
            "echo 'a & b' \"c & d\"",
            "curl a?b=1\\&c=2",
        ] {
            assert!(!sends_to_background(script), "{script}");
        }
    }

    #[test]
    fn the_note_of_what_was_left_is_taken_out_of_the_output() {
        let (output, left) = left_running("up\n\u{1e}left:3:41 42\u{1e}\nlater\n").expect("note");
        assert_eq!(output, "up\nlater\n");
        assert_eq!((left.code, left.pids.as_str()), (3, "41 42"));
        assert_eq!(left_running("up\n"), None);
        assert_eq!(left_running("up\n\u{1e}left:0:41"), None);
    }
}
