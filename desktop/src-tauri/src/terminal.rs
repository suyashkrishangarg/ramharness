//! Terminals for the panel beside the chat: the user's own shell in the
//! project folder. It is theirs, not the agent's: no sandbox, and none of the
//! app's stored keys in its environment.

use std::collections::HashMap;
use std::io::Read;
use std::io::Write;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::AtomicU32;
use std::sync::atomic::Ordering;

use portable_pty::native_pty_system;
use portable_pty::ChildKiller;
use portable_pty::CommandBuilder;
use portable_pty::MasterPty;
use portable_pty::PtySize;
use tauri::AppHandle;
use tauri::Emitter;
use tauri::State;

struct Terminal {
    master: Box<dyn MasterPty + Send>,
    input: Box<dyn Write + Send>,
    killer: Box<dyn ChildKiller + Send + Sync>,
}

#[derive(Default)]
pub struct Terminals {
    next: AtomicU32,
    open: Mutex<HashMap<u32, Terminal>>,
}

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize {
        rows: rows.max(2),
        cols: cols.max(10),
        pixel_width: 0,
        pixel_height: 0,
    }
}

fn on_path(name: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(name).is_file()))
}

fn shell() -> CommandBuilder {
    if cfg!(windows) {
        let name = if on_path("pwsh.exe") { "pwsh.exe" } else { "powershell.exe" };
        let mut cmd = CommandBuilder::new(name);
        cmd.arg("-NoLogo");
        return cmd;
    }
    let mut cmd = CommandBuilder::new(std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into()));
    cmd.arg("-l");
    #[cfg(unix)]
    for (name, value) in crate::own_env::changes() {
        match value {
            Some(value) => cmd.env(name, value),
            None => cmd.env_remove(name),
        }
    }
    cmd
}

/// The longest start of `bytes` that does not end inside a character.
fn whole_characters(bytes: &[u8]) -> usize {
    match std::str::from_utf8(bytes) {
        Ok(_) => bytes.len(),
        Err(err) if err.error_len().is_none() => err.valid_up_to(),
        Err(_) => bytes.len(),
    }
}

#[tauri::command]
pub fn term_open(
    app: AppHandle,
    terminals: State<'_, Terminals>,
    cwd: String,
    cols: u16,
    rows: u16,
) -> Result<u32, String> {
    if !Path::new(&cwd).is_dir() {
        return Err(format!("{cwd} is not a folder"));
    }
    let pair = native_pty_system()
        .openpty(size(cols, rows))
        .map_err(|err| err.to_string())?;
    let mut cmd = shell();
    cmd.cwd(&cwd);
    cmd.env("TERM", "xterm-256color");
    let mut child = pair
        .slave
        .spawn_command(cmd)
        .map_err(|err| err.to_string())?;
    drop(pair.slave);
    let mut output = pair
        .master
        .try_clone_reader()
        .map_err(|err| err.to_string())?;
    let input = pair.master.take_writer().map_err(|err| err.to_string())?;
    let id = terminals.next.fetch_add(1, Ordering::Relaxed) + 1;
    let terminal = Terminal {
        master: pair.master,
        input,
        killer: child.clone_killer(),
    };
    terminals
        .open
        .lock()
        .map_err(|_| "terminal table poisoned")?
        .insert(id, terminal);

    let out_app = app.clone();
    std::thread::spawn(move || {
        let mut buffer = [0u8; 16 * 1024];
        let mut kept = 0;
        while let Ok(n) = output.read(&mut buffer[kept..]) {
            if n == 0 {
                break;
            }
            let end = whole_characters(&buffer[..kept + n]);
            let text = String::from_utf8_lossy(&buffer[..end]).into_owned();
            buffer.copy_within(end..kept + n, 0);
            kept = kept + n - end;
            let _ = out_app.emit("term-data", (id, text));
        }
    });
    std::thread::spawn(move || {
        let _ = child.wait();
        let _ = app.emit("term-exit", id);
    });
    Ok(id)
}

#[tauri::command]
pub fn term_write(terminals: State<'_, Terminals>, id: u32, text: String) -> Result<(), String> {
    let mut open = terminals.open.lock().map_err(|_| "terminal table poisoned")?;
    let terminal = open.get_mut(&id).ok_or("the terminal is closed")?;
    terminal
        .input
        .write_all(text.as_bytes())
        .and_then(|()| terminal.input.flush())
        .map_err(|err| err.to_string())
}

#[tauri::command]
pub fn term_resize(terminals: State<'_, Terminals>, id: u32, cols: u16, rows: u16) -> Result<(), String> {
    let open = terminals.open.lock().map_err(|_| "terminal table poisoned")?;
    let terminal = open.get(&id).ok_or("the terminal is closed")?;
    terminal
        .master
        .resize(size(cols, rows))
        .map_err(|err| err.to_string())
}

#[tauri::command]
pub fn term_close(terminals: State<'_, Terminals>, id: u32) -> Result<(), String> {
    let gone = terminals
        .open
        .lock()
        .map_err(|_| "terminal table poisoned")?
        .remove(&id);
    if let Some(mut terminal) = gone {
        // Closing the console on Windows waits for its output to be read, so not on this thread.
        std::thread::spawn(move || {
            let _ = terminal.killer.kill();
            drop(terminal);
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::whole_characters;

    #[test]
    fn waits_for_the_rest_of_a_character() {
        let text = "aé✓".as_bytes();
        assert_eq!(whole_characters(text), 6);
        assert_eq!(whole_characters(&text[..5]), 3);
        assert_eq!(whole_characters(&text[..2]), 1);
        // Not text at all: passed on, not kept forever.
        assert_eq!(whole_characters(&[0xff, b'a']), 2);
    }
}
