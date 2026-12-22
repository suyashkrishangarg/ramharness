//! An app opened from the Dock, or from a Linux menu, gets the system's short PATH, not the one the
//! user's shell sets up, so `git` from Homebrew, `node` or `gh` would be
//! missing from the app, the engine and every tool it runs. This asks the login
//! shell for its PATH once, at start.

use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use std::process::Stdio;
use std::sync::mpsc;
use std::time::Duration;

/// A shell start-up file that waits for something must not hold up the app.
const WAIT: Duration = Duration::from_secs(4);

pub fn adopt() {
    // From a terminal the PATH is already the user's own.
    if std::env::var_os("TERM").is_some() {
        return;
    }
    let shell = std::env::var("SHELL").unwrap_or_else(|_| if cfg!(target_os = "macos") { "/bin/zsh" } else { "/bin/sh" }.into());
    let asked = ask(&shell).unwrap_or_default();
    let now = std::env::var("PATH").unwrap_or_default();
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let usual = [
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
        home.join(".local/bin"),
    ];
    if let Some(path) = merged(&asked, &now, &usual) {
        // Before any thread or window exists.
        std::env::set_var("PATH", path);
    }
}

/// `printenv` rather than `echo $PATH`: it reads the same in every shell.
fn ask(shell: &str) -> Option<String> {
    let mut cmd = Command::new(shell);
    crate::own_env::restore(&mut cmd);
    let mut child = cmd
        .args(["-ilc", "/usr/bin/printenv PATH"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut out = child.stdout.take()?;
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        let mut text = String::new();
        let _ = std::io::Read::read_to_string(&mut out, &mut text);
        let _ = send.send(text);
    });
    let text = receive.recv_timeout(WAIT).ok();
    if text.is_none() {
        let _ = child.kill();
    }
    let _ = child.wait();
    // Start-up files may print a greeting first.
    text?.lines().rev().find(|line| line.starts_with('/')).map(str::to_string)
}

/// The shell's folders, then those the app has, then the usual ones that exist.
fn merged(asked: &str, now: &str, usual: &[PathBuf]) -> Option<std::ffi::OsString> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    let known = std::env::split_paths(asked).chain(std::env::split_paths(now));
    for dir in known.chain(usual.iter().filter(|dir| dir.is_dir()).cloned()) {
        if dir != Path::new("") && !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    std::env::join_paths(dirs).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_shells_order_and_drops_repeats() {
        let path = merged("/a:/b", "/usr/bin:/a", &[PathBuf::from("/no/such/folder")]);
        assert_eq!(path.expect("a path"), "/a:/b:/usr/bin");
    }

    #[test]
    fn the_login_shell_answers() {
        assert!(ask(if cfg!(target_os = "macos") { "/bin/zsh" } else { "/bin/bash" }).expect("an answer").contains("/usr/bin"));
        assert_eq!(ask("/no/such/shell"), None);
    }
}
