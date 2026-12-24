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
pub const POWERSHELL_STDIN_BOOTSTRAP: &str = concat!(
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
    "[ScriptBlock]::Create($s + \"`n\" + 'if (-not $? -and -not ($LASTEXITCODE -eq 0 -and $Error[0].FullyQualifiedErrorId -like ''NativeCommandError*'')) { $host.SetShouldExit(1) }') }; ",
    ". $__ramh"
);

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
}
