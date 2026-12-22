//! Runs the user's own programs: `git` and `gh` for the Changes panel, and
//! their code editor. Unlike the engine they are not handed the app's stored
//! keys.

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

/// Editors that take a folder and `--goto file:line`: command and name.
const EDITORS: &[(&str, &str)] = &[
    ("code", "VS Code"),
    ("cursor", "Cursor"),
    ("windsurf", "Windsurf"),
    ("codium", "VSCodium"),
    ("zed", "Zed"),
];

fn find(command: &str) -> Option<std::path::PathBuf> {
    let names: Vec<String> = if cfg!(windows) {
        ["exe", "cmd"].iter().map(|ext| format!("{command}.{ext}")).collect()
    } else {
        vec![command.to_string()]
    };
    std::env::split_paths(&std::env::var_os("PATH")?)
        .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
        .chain(in_app(command))
        .find(|path| path.is_file())
}

/// On a Mac, the command an editor keeps inside its app: it is on PATH only
/// when the user asked the editor to put it there.
fn in_app(command: &str) -> Vec<std::path::PathBuf> {
    if !cfg!(target_os = "macos") {
        return Vec::new();
    }
    let inside = match command {
        "code" => "Visual Studio Code.app/Contents/Resources/app/bin/code",
        "cursor" => "Cursor.app/Contents/Resources/app/bin/cursor",
        "windsurf" => "Windsurf.app/Contents/Resources/app/bin/windsurf",
        "codium" => "VSCodium.app/Contents/Resources/app/bin/codium",
        "zed" => "Zed.app/Contents/MacOS/cli",
        _ => return Vec::new(),
    };
    let own = std::env::var_os("HOME").map(|home| Path::new(&home).join("Applications"));
    std::iter::once(Path::new("/Applications").to_path_buf())
        .chain(own)
        .map(|apps| apps.join(inside))
        .collect()
}

/// The editors on this computer, as `[command, name]`.
#[tauri::command]
pub fn editors() -> Vec<(&'static str, &'static str)> {
    EDITORS
        .iter()
        .copied()
        .filter(|(command, _)| find(command).is_some())
        .collect()
}

/// Opens a folder, or a file at a line in it.
#[tauri::command]
pub fn open_in_editor(command: String, folder: String, file: Option<String>) -> Result<(), String> {
    if !EDITORS.iter().any(|(known, _)| *known == command) {
        return Err(format!("{command} is not an editor this app knows"));
    }
    let exe = find(&command).ok_or_else(|| format!("{command} is not installed"))?;
    if !Path::new(&folder).is_dir() {
        return Err(format!("{folder} is not a folder"));
    }
    let mut cmd = Command::new(exe);
    cmd.arg(&folder);
    if let Some(file) = file {
        if command != "zed" {
            cmd.arg("--goto");
        }
        cmd.arg(file);
    }
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    no_window(&mut cmd);
    cmd.spawn().map(drop).map_err(|err| err.to_string())
}

/// Opens Windows' own voice typing (Win+H), which types into the focused text
/// box.
#[cfg(windows)]
#[tauri::command]
pub fn dictate() -> Result<(), String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse as keys;

    let key = |vk: u16, flags: u32| keys::INPUT {
        r#type: keys::INPUT_KEYBOARD,
        Anonymous: keys::INPUT_0 {
            ki: keys::KEYBDINPUT { wVk: vk, wScan: 0, dwFlags: flags, time: 0, dwExtraInfo: 0 },
        },
    };
    let h = u16::from(b'H');
    let inputs = [
        key(keys::VK_LWIN, 0),
        key(h, 0),
        key(h, keys::KEYEVENTF_KEYUP),
        key(keys::VK_LWIN, keys::KEYEVENTF_KEYUP),
    ];
    // SAFETY: `inputs` is a live array of the given length and element size.
    let sent = unsafe {
        keys::SendInput(inputs.len() as u32, inputs.as_ptr(), size_of::<keys::INPUT>() as i32)
    };
    if sent as usize == inputs.len() {
        Ok(())
    } else {
        Err("Windows did not open voice typing".into())
    }
}

#[cfg(not(windows))]
#[tauri::command]
pub fn dictate() -> Result<(), String> {
    Err("Voice typing is only wired up on Windows".into())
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
