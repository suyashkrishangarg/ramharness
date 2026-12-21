//! Runs the user's own `git` and `gh` for the Changes panel. Unlike the
//! engine they are not handed the app's stored keys.

use std::path::Path;
use std::process::Command;
use std::process::Stdio;

use crate::no_window;
use crate::CliOutput;

const TOOLS: &[&str] = &["git", "gh"];

/// Runs `name` in `cwd` and waits for it. Never asks for a password: there is
/// no terminal to type one in.
#[tauri::command]
pub async fn tool(name: String, args: Vec<String>, cwd: String) -> Result<CliOutput, String> {
    if !TOOLS.contains(&name.as_str()) {
        return Err(format!("{name} is not a tool this app runs"));
    }
    if !Path::new(&cwd).is_dir() {
        return Err(format!("{cwd} is not a folder"));
    }
    tauri::async_runtime::spawn_blocking(move || {
        let mut cmd = Command::new(&name);
        cmd.args(&args)
            .current_dir(&cwd)
            .stdin(Stdio::null())
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GH_PROMPT_DISABLED", "1")
            .env("NO_COLOR", "1");
        no_window(&mut cmd);
        let output = cmd.output().map_err(|err| match err.kind() {
            std::io::ErrorKind::NotFound => format!("{name} is not installed"),
            _ => format!("could not run {name}: {err}"),
        })?;
        Ok(CliOutput {
            code: output.status.code(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    })
    .await
    .map_err(|err| err.to_string())?
}

#[cfg(test)]
mod tests {
    use super::tool;

    fn run(name: &str, args: &[&str], cwd: &str) -> Result<crate::CliOutput, String> {
        let args = args.iter().map(ToString::to_string).collect();
        tauri::async_runtime::block_on(tool(name.into(), args, cwd.into()))
    }

    #[test]
    fn runs_git_and_nothing_else() {
        let here = env!("CARGO_MANIFEST_DIR");
        let out = run("git", &["--version"], here).expect("git runs");
        assert!(out.stdout.starts_with("git version"));
        assert!(run("cmd", &["/c", "echo hi"], here).is_err());
        assert!(run("git", &["--version"], "no/such/folder").is_err());
    }
}
