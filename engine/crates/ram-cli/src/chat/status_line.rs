//! The `statusLine` setting, as in Claude Code: a command whose first line
//! of output replaces the status line under the prompt.
//!
//! ```json
//! { "statusLine": { "type": "command", "command": "~/.ramharness/status.sh" } }
//! ```
//!
//! It is read from the same settings files as hooks: the home folder's
//! `.ramharness/settings.json` and `settings.local.json`, then, for a trusted
//! workspace, the workspace's; a later file wins. The command gets the
//! session as JSON on stdin and has two seconds to answer.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use serde_json::Value;
use tokio::io::AsyncReadExt;
use tokio::io::AsyncWriteExt;

/// How long the command may take.
pub const TIMEOUT: Duration = Duration::from_secs(2);

/// The status line command from the settings files, if any.
pub fn command(workspace: &Path, home: Option<&Path>, trusted: bool) -> Option<String> {
    let mut files = Vec::new();
    if let Some(home) = home {
        files.push(home.join(".ramharness").join("settings.json"));
        files.push(home.join(".ramharness").join("settings.local.json"));
    }
    if trusted {
        files.push(workspace.join(".ramharness").join("settings.json"));
        files.push(workspace.join(".ramharness").join("settings.local.json"));
    }
    let mut found = None;
    for file in files {
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        let Ok(settings) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        let line = &settings["statusLine"];
        if line["type"].as_str().unwrap_or("command") != "command" {
            continue;
        }
        if let Some(command) = line["command"].as_str().filter(|c| !c.trim().is_empty()) {
            found = Some(command.to_string());
        }
    }
    found
}

/// Runs the command with `input` on stdin; its first non-empty line of
/// output, or `None` when it fails, prints nothing or takes too long.
pub async fn run(command: &str, cwd: &Path, input: &Value) -> Option<String> {
    let mut process = ram_agent::hooks::shell_process(command);
    process
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let mut child = process.spawn().ok()?;
    let payload = input.to_string();
    let work = async move {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(payload.as_bytes()).await;
        }
        let mut out = String::new();
        if let Some(mut stdout) = child.stdout.take() {
            let _ = stdout.read_to_string(&mut out).await;
        }
        let status = child.wait().await.ok()?;
        status.success().then_some(out)
    };
    let out = tokio::time::timeout(TIMEOUT, work).await.ok()??;
    out.lines()
        .map(|line| line.trim_end_matches('\r'))
        .find(|line| !line.trim().is_empty())
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_settings_file_wins_and_untrusted_workspaces_are_skipped() {
        let home = tempfile::tempdir().unwrap();
        let workspace = tempfile::tempdir().unwrap();
        let write = |dir: &Path, name: &str, command: &str| {
            std::fs::create_dir_all(dir.join(".ramharness")).unwrap();
            let settings =
                serde_json::json!({"statusLine": {"type": "command", "command": command}});
            std::fs::write(dir.join(".ramharness").join(name), settings.to_string()).unwrap();
        };
        assert_eq!(command(workspace.path(), Some(home.path()), true), None);
        write(home.path(), "settings.json", "home");
        write(home.path(), "settings.local.json", "home local");
        write(workspace.path(), "settings.json", "workspace");
        assert_eq!(
            command(workspace.path(), Some(home.path()), false).as_deref(),
            Some("home local")
        );
        assert_eq!(
            command(workspace.path(), Some(home.path()), true).as_deref(),
            Some("workspace")
        );
    }

    #[tokio::test]
    async fn the_first_line_of_output_is_the_status() {
        let dir = tempfile::tempdir().unwrap();
        let input = serde_json::json!({"model": {"display_name": "m"}});
        let line = run("echo first&& echo second", dir.path(), &input).await;
        assert_eq!(line.as_deref(), Some("first"));
        assert_eq!(run("exit 3", dir.path(), &input).await, None);
        // The session goes in on stdin.
        let filter = if cfg!(windows) {
            "findstr display_name"
        } else {
            "grep display_name"
        };
        let line = run(filter, dir.path(), &input).await.unwrap_or_default();
        assert!(line.contains(r#""display_name":"m""#), "{line}");
    }
}
