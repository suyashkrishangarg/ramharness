//! The desktop shell. The UI (in `../src`) is a client of `ramharness serve --stdio`;
//! this side only owns what a webview cannot do: child processes, files, the
//! OS credential store. No engine logic lives here (Phases.md §13: the UI is a
//! client, not a dependency).

mod artifacts;
mod awake;
#[cfg(unix)]
mod login_path;
#[cfg(unix)]
mod own_env;
mod quick;
mod terminal;
mod tools;

use std::collections::HashMap;
use std::io::BufRead;
use std::io::BufReader;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;
use std::process::Child;
use std::process::ChildStdin;
use std::process::Command;
use std::process::Stdio;
use std::sync::Mutex;
use std::sync::atomic::AtomicU32;
use std::sync::atomic::Ordering;

use serde::Serialize;
use tauri::AppHandle;
use tauri::Emitter;
use tauri::Manager;
use tauri::State;

/// Environment variables whose values are kept in the OS credential store
/// and handed to the engine when it starts. Names match the engine's
/// provider families (engine/crates/ram-server/src/provider/mod.rs).
const SECRET_NAMES: &[&str] = &[
    "GEMINI_API_KEY",
    "OPENAI_API_KEY",
    "OPENROUTER_API_KEY",
    "NVIDIA_API_KEY",
    "RAMHARNESS_COMPATIBLE_API_KEY",
    // For web search (engine/crates/ram-server/src/web_search.rs).
    "TINYFISH_API_KEY",
    "JINA_API_KEY",
    "TAVILY_API_KEY",
    "EXA_API_KEY",
    "FIRECRAWL_API_KEY",
];
const KEYRING_SERVICE: &str = "ramharness";

struct EngineProc {
    child: Child,
    stdin: ChildStdin,
}

#[derive(Default)]
struct Engines {
    next: AtomicU32,
    procs: Mutex<HashMap<u32, EngineProc>>,
}

#[derive(Clone, Serialize)]
struct LinePayload {
    id: u32,
    line: String,
}

#[derive(Clone, Serialize)]
struct ExitPayload {
    id: u32,
    code: Option<i32>,
}

#[derive(Serialize)]
struct CliOutput {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

/// For a program that is not the app itself: no console window on Windows, and
/// the user's own settings instead of an AppImage's.
fn prepare(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    own_env::restore(cmd);
}

/// The entries the engine reads too (engine/crates/ram-server/src/provider/keys.rs),
/// so a key saved here also works in the terminal and VS Code. Another user
/// home, as tests use, has its own.
fn secret_entry(name: &str) -> Result<keyring::Entry, String> {
    let service = match std::env::var("RAMHARNESS_USER_HOME") {
        Ok(home) if !home.trim().is_empty() => format!("{KEYRING_SERVICE} {home}"),
        _ => KEYRING_SERVICE.to_string(),
    };
    keyring::Entry::new(&service, name).map_err(|err| err.to_string())
}

/// The key variables of the providers the user added, as the engine names
/// them (engine/crates/ram-server/src/provider/custom.rs).
fn added_secret_names() -> Vec<String> {
    let home = std::env::var_os("RAMHARNESS_USER_HOME")
        .or_else(|| std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }));
    let Some(home) = home else {
        return Vec::new();
    };
    let path = Path::new(&home).join(".ramharness").join("providers.json");
    let file = std::fs::read_to_string(path).unwrap_or_default();
    let file: serde_json::Value = serde_json::from_str(&file).unwrap_or_default();
    file["providers"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, provider)| provider["key_env"].is_null())
        .map(|(name, _)| {
            format!(
                "RAMHARNESS_{}_API_KEY",
                name.to_ascii_uppercase().replace('-', "_")
            )
        })
        .collect()
}

fn secret_names() -> Vec<String> {
    let mut names: Vec<String> = SECRET_NAMES.iter().map(ToString::to_string).collect();
    names.extend(added_secret_names());
    names
}

/// Stored secrets, as environment variables.
fn secret_env() -> Vec<(String, String)> {
    secret_names()
        .into_iter()
        .filter_map(|name| {
            let value = secret_entry(&name).ok()?.get_password().ok()?;
            (!value.is_empty()).then_some((name, value))
        })
        .collect()
}

fn apply_env(cmd: &mut Command, env: &HashMap<String, String>) {
    for (key, value) in secret_env() {
        cmd.env(key, value);
    }
    for (key, value) in env {
        if value.is_empty() {
            continue;
        }
        cmd.env(key, value);
    }
}

#[tauri::command]
fn engine_start(
    app: AppHandle,
    engines: State<'_, Engines>,
    exe: String,
    args: Vec<String>,
    cwd: Option<String>,
    env: HashMap<String, String>,
) -> Result<u32, String> {
    let mut cmd = Command::new(&exe);
    cmd.args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(dir) = cwd.as_deref().filter(|dir| Path::new(dir).is_dir()) {
        cmd.current_dir(dir);
    }
    apply_env(&mut cmd, &env);
    prepare(&mut cmd);
    let mut child = cmd
        .spawn()
        .map_err(|err| format!("could not start {exe}: {err}"))?;
    let stdin = child.stdin.take().ok_or("no stdin")?;
    let stdout = child.stdout.take().ok_or("no stdout")?;
    let stderr = child.stderr.take().ok_or("no stderr")?;
    let id = engines.next.fetch_add(1, Ordering::Relaxed) + 1;

    let out_app = app.clone();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            if line.trim().is_empty() {
                continue;
            }
            let _ = out_app.emit("engine-line", LinePayload { id, line });
        }
        let _ = out_app.emit("engine-exit", ExitPayload { id, code: None });
    });
    let err_app = app.clone();
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines() {
            let Ok(line) = line else { break };
            let _ = err_app.emit("engine-stderr", LinePayload { id, line });
        }
    });
    engines
        .procs
        .lock()
        .map_err(|_| "engine table poisoned")?
        .insert(id, EngineProc { child, stdin });
    Ok(id)
}

#[tauri::command]
fn engine_send(engines: State<'_, Engines>, id: u32, line: String) -> Result<(), String> {
    let mut procs = engines.procs.lock().map_err(|_| "engine table poisoned")?;
    let proc = procs.get_mut(&id).ok_or("the engine is not running")?;
    proc.stdin
        .write_all(line.as_bytes())
        .and_then(|()| proc.stdin.write_all(b"\n"))
        .and_then(|()| proc.stdin.flush())
        .map_err(|err| format!("the engine stopped reading: {err}"))
}

#[tauri::command]
fn engine_stop(engines: State<'_, Engines>, id: u32) -> Result<(), String> {
    let proc = engines
        .procs
        .lock()
        .map_err(|_| "engine table poisoned")?
        .remove(&id);
    if let Some(mut proc) = proc {
        // Closing stdin ends `serve --stdio` cleanly; kill if it lingers.
        drop(proc.stdin);
        std::thread::spawn(move || {
            for _ in 0..30 {
                if let Ok(Some(_)) = proc.child.try_wait() {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            let _ = proc.child.kill();
            let _ = proc.child.wait();
        });
    }
    Ok(())
}

/// Runs the CLI once (`ramharness skills --json`, `mcp add`, ...).
#[tauri::command]
async fn cli(
    exe: String,
    args: Vec<String>,
    cwd: Option<String>,
    env: HashMap<String, String>,
) -> Result<CliOutput, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut cmd = Command::new(&exe);
        cmd.args(&args).stdin(Stdio::null());
        if let Some(dir) = cwd.as_deref().filter(|dir| Path::new(dir).is_dir()) {
            cmd.current_dir(dir);
        }
        apply_env(&mut cmd, &env);
        prepare(&mut cmd);
        let output = cmd
            .output()
            .map_err(|err| format!("could not run {exe}: {err}"))?;
        Ok(CliOutput {
            code: output.status.code(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    })
    .await
    .map_err(|err| err.to_string())?
}

fn home() -> Option<PathBuf> {
    std::env::var_os("RAMHARNESS_USER_HOME")
        .or_else(|| std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }))
        .map(PathBuf::from)
}

#[tauri::command]
fn home_dir() -> Option<String> {
    home().map(|path| path.to_string_lossy().into_owned())
}

/// Finds the engine: a chosen path, next to this app, the installer's folder,
/// PATH, then a source checkout's build output.
#[tauri::command]
fn resolve_engine(preferred: Option<String>) -> Option<String> {
    let exe_name = if cfg!(windows) { "ramharness.exe" } else { "ramharness" };
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(path) = preferred.filter(|p| !p.trim().is_empty()) {
        candidates.push(PathBuf::from(path));
    }
    if let Ok(me) = std::env::current_exe() {
        let mut dir = me.parent().map(Path::to_path_buf);
        if let Some(d) = &dir {
            candidates.push(d.join(exe_name));
        }
        // A checkout: desktop/src-tauri/target/<profile>/ -> engine/target/<profile>/
        for _ in 0..6 {
            let Some(d) = dir else { break };
            for profile in ["release", "debug"] {
                candidates.push(d.join("engine").join("target").join(profile).join(exe_name));
            }
            dir = d.parent().map(Path::to_path_buf);
        }
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        candidates.push(PathBuf::from(local).join("ramharness").join(exe_name));
    }
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            candidates.push(dir.join(exe_name));
        }
    }
    candidates
        .into_iter()
        .find(|path| path.is_file())
        .map(|path| path.to_string_lossy().into_owned())
}

/// Reads a text file; a missing file is `None`.
#[tauri::command]
fn read_text(path: String) -> Result<Option<String>, String> {
    match std::fs::read_to_string(&path) {
        Ok(text) => Ok(Some(text)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(format!("{path}: {err}")),
    }
}

/// Writes a settings or memory file the user edits in the app.
#[tauri::command]
fn write_text(path: String, content: String) -> Result<(), String> {
    let path = PathBuf::from(path);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|err| err.to_string())?;
    }
    std::fs::write(&path, content).map_err(|err| format!("{}: {err}", path.display()))
}

/// Where files the user adds to a chat are kept, in the chat's folder, when
/// they are not text the message itself can carry.
const KEPT_FILES: &str = ".ramharness-files";

/// Saves an added file (the request's body) in the chat's folder and returns
/// its path from there. A name already taken by another file gets a number.
#[tauri::command]
fn keep_file(request: tauri::ipc::Request<'_>) -> Result<String, String> {
    let tauri::ipc::InvokeBody::Raw(data) = request.body() else {
        return Err("no file in the request".into());
    };
    let header = |name: &str| {
        let value = request.headers().get(name).and_then(|value| value.to_str().ok());
        let value = value.ok_or_else(|| format!("no {name}"))?;
        percent_encoding::percent_decode_str(value)
            .decode_utf8()
            .map(std::borrow::Cow::into_owned)
            .map_err(|err| err.to_string())
    };
    keep(Path::new(&header("folder")?), &header("name")?, data)
}

fn keep(folder: &Path, name: &str, data: &[u8]) -> Result<String, String> {
    let name = Path::new(name)
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("the file has no name")?;
    let dir = folder.join(KEPT_FILES);
    let fail = |err: std::io::Error| format!("{}: {err}", dir.display());
    std::fs::create_dir_all(&dir).map_err(fail)?;
    // Not part of the project: Git leaves the folder alone.
    std::fs::write(dir.join(".gitignore"), "*\n").map_err(fail)?;
    let (stem, end) = match name.rfind('.') {
        Some(at) if at > 0 => name.split_at(at),
        _ => (name, ""),
    };
    let mut tries = 1;
    loop {
        let name = if tries == 1 { name.to_string() } else { format!("{stem}-{tries}{end}") };
        let path = dir.join(&name);
        let same = std::fs::read(&path).map(|old| old == data);
        if same.is_err() {
            std::fs::write(&path, data).map_err(fail)?;
        }
        if same.unwrap_or(true) {
            return Ok(format!("{KEPT_FILES}/{name}"));
        }
        tries += 1;
    }
}

const SKIP_DIRS: &[&str] = &[
    KEPT_FILES,
    ".git", "node_modules", "target", "dist", "build", ".next", "__pycache__", ".venv",
    "venv", ".ramharness", ".trail", ".idea", ".vs", "out", ".cache",
];

#[derive(Serialize)]
struct FileEntry {
    path: String,
    dir: bool,
}

/// The workspace's files, relative and `/`-separated, for `@` mentions and
/// the file panel. Build output and dependency folders are skipped.
#[tauri::command]
async fn list_files(root: String, limit: Option<usize>) -> Result<Vec<FileEntry>, String> {
    let limit = limit.unwrap_or(8000);
    tauri::async_runtime::spawn_blocking(move || {
        let root = PathBuf::from(root);
        let mut out = Vec::new();
        let mut stack = vec![root.clone()];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else { continue };
            let mut entries: Vec<_> = entries.filter_map(Result::ok).collect();
            entries.sort_by_key(|e| e.file_name());
            for entry in entries {
                if out.len() >= limit {
                    return out;
                }
                let name = entry.file_name().to_string_lossy().into_owned();
                let Ok(kind) = entry.file_type() else { continue };
                let path = entry.path();
                let rel = path
                    .strip_prefix(&root)
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_default();
                if kind.is_dir() {
                    if SKIP_DIRS.contains(&name.as_str()) {
                        continue;
                    }
                    out.push(FileEntry { path: rel, dir: true });
                    stack.push(path);
                } else if kind.is_file() {
                    out.push(FileEntry { path: rel, dir: false });
                }
            }
        }
        out
    })
    .await
    .map_err(|err| err.to_string())
}

/// Deletes a session's log folder. Only a uuid-named folder directly under
/// the session root.
#[tauri::command]
fn delete_session(root: String, session_id: String) -> Result<(), String> {
    let valid = session_id.len() == 36
        && session_id.chars().all(|c| c.is_ascii_hexdigit() || c == '-');
    if !valid {
        return Err("not a session id".into());
    }
    let dir = Path::new(&root).join(&session_id);
    if dir.is_dir() {
        std::fs::remove_dir_all(&dir).map_err(|err| format!("{}: {err}", dir.display()))?;
    }
    Ok(())
}

/// The keys in a stored value: several are separated by commas (the
/// engine splits them the same way, `ram_agent::keys`).
fn split_keys(value: &str) -> Vec<&str> {
    let mut keys: Vec<&str> = Vec::new();
    for key in value.split(|c: char| c == ',' || c == ';' || c.is_whitespace()) {
        if !key.is_empty() && !keys.contains(&key) {
            keys.push(key);
        }
    }
    keys
}

/// The saved keys of a provider, each only by its last four characters.
#[tauri::command]
fn secret_list(name: String) -> Vec<String> {
    let value = secret_entry(&name).and_then(|e| e.get_password().map_err(|err| err.to_string()));
    let value = value.unwrap_or_default();
    let end = |key: &str| {
        let count = key.chars().count();
        // A short key would be half given away by its end.
        let shown = if count >= 12 { 4 } else { 0 };
        key.chars().skip(count - shown).collect()
    };
    split_keys(&value).into_iter().map(end).collect()
}

/// Adds a key beside the saved ones.
#[tauri::command]
fn secret_add(name: String, value: String) -> Result<(), String> {
    let kept = secret_entry(&name)?.get_password().unwrap_or_default();
    let all = format!("{kept},{value}");
    secret_set(name, split_keys(&all).join(","))
}

/// Forgets one of the saved keys, by its place in the list.
#[tauri::command]
fn secret_drop(name: String, at: usize) -> Result<(), String> {
    let kept = secret_entry(&name)?.get_password().unwrap_or_default();
    let mut keys = split_keys(&kept);
    if at < keys.len() {
        keys.remove(at);
    }
    secret_set(name, keys.join(","))
}

#[tauri::command]
fn secret_status() -> HashMap<String, bool> {
    secret_names()
        .into_iter()
        .map(|name| {
            let set = secret_entry(&name)
                .and_then(|e| e.get_password().map_err(|err| err.to_string()))
                .is_ok_and(|v| !v.is_empty());
            (name, set)
        })
        .collect()
}

#[tauri::command]
fn secret_set(name: String, value: String) -> Result<(), String> {
    if !secret_names().contains(&name) {
        return Err(format!("{name} is not a key this app stores"));
    }
    let entry = secret_entry(&name)?;
    if value.trim().is_empty() {
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(err.to_string()),
        }
    } else {
        entry
            .set_password(value.trim())
            .map_err(|err| err.to_string())
    }
}

/// Whether a key is in the app's own environment (set outside the app).
#[tauri::command]
fn env_present(names: Vec<String>) -> HashMap<String, bool> {
    names
        .into_iter()
        .map(|name| {
            let set = std::env::var(&name).is_ok_and(|v| !v.is_empty());
            (name, set)
        })
        .collect()
}

/// A folder named on the command line (`ramharness-desktop C:\\code\\app`),
/// opened as a project.
#[tauri::command]
fn launch_folder() -> Option<String> {
    folder_in(std::env::args(), &std::env::current_dir().unwrap_or_default())
}

fn folder_in(args: impl IntoIterator<Item = String>, cwd: &Path) -> Option<String> {
    args.into_iter()
        .skip(1)
        .filter(|arg| !arg.starts_with('-'))
        .map(|arg| cwd.join(arg))
        .find(|path| path.is_dir())
        .map(|path| {
            let full = std::fs::canonicalize(&path).unwrap_or(path);
            full.to_string_lossy().trim_start_matches(r"\\?\").to_string()
        })
}

/// The app was opened while it runs: the window that is there comes forward, with the folder.
fn opened_again(app: &tauri::AppHandle, args: Vec<String>, cwd: &Path) {
    if args.iter().any(|arg| arg == awake::BACKGROUND) {
        return;
    }
    quick::show_main(app);
    if let Some(folder) = folder_in(args, cwd) {
        let _ = app.emit_to("main", "open-folder", folder);
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(unix)]
    login_path::adopt();
    // WebKitGTK shows an empty window with NVIDIA's own driver unless this is off.
    #[cfg(target_os = "linux")]
    if Path::new("/proc/driver/nvidia/version").exists()
        && std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none()
    {
        std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
    }
    tauri::Builder::default()
        // Two copies would run each scheduled task twice. This has to be the first plugin.
        .plugin(tauri_plugin_single_instance::init(|app, args, cwd| {
            opened_again(app, args, Path::new(&cwd));
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec![awake::BACKGROUND]),
        ))
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .setup(|app| Ok(quick::setup(app)?))
        .manage(Engines::default())
        .manage(artifacts::Pages::default())
        .manage(terminal::Terminals::default())
        .manage(quick::StayInTray::default())
        .manage(awake::Awake::default())
        .invoke_handler(tauri::generate_handler![
            engine_start,
            engine_send,
            engine_stop,
            cli,
            home_dir,
            resolve_engine,
            read_text,
            write_text,
            keep_file,
            list_files,
            delete_session,
            secret_status,
            secret_set,
            secret_list,
            secret_add,
            secret_drop,
            env_present,
            launch_folder,
            artifacts::artifact_put,
            tools::tool,
            tools::editors,
            tools::open_in_editor,
            tools::dictate,
            terminal::term_open,
            terminal::term_write,
            terminal::term_resize,
            terminal::term_close,
            quick::quick_keys,
            quick::quick_ask,
            quick::stay_in_tray,
            awake::keep_awake,
            awake::starts_at_login,
            awake::start_at_login,
        ])
        .register_uri_scheme_protocol("artifact", |context, request| {
            let pages = context.app_handle().state::<artifacts::Pages>();
            artifacts::serve(&pages, request.uri().path())
        })
        .build(tauri::generate_context!())
        .expect("error while starting the ramharness desktop app")
        .run(|_app, _event| {
            // A click on the Dock icon.
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { .. } = _event {
                quick::show_main(_app);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::folder_in;
    use super::keep;

    #[test]
    fn the_folder_to_open_is_found_from_where_the_command_was_typed() {
        let root = std::fs::canonicalize(std::env::temp_dir()).expect("temp");
        let root = root.join(format!("rh-open-{}", std::process::id()));
        std::fs::create_dir_all(root.join("app")).expect("folder");
        let args = |list: &[&str]| list.iter().map(|arg| arg.to_string()).collect::<Vec<_>>();
        let found = folder_in(args(&["exe", "--flag", "app"]), &root).expect("found");
        assert!(found.ends_with("app") && !found.starts_with(r"\\?\"), "{found}");
        assert_eq!(folder_in(args(&["exe", "missing"]), &root), None);
        std::fs::remove_dir_all(&root).expect("clean up");
    }

    #[test]
    fn an_added_file_stays_in_the_chats_folder_and_keeps_its_neighbours() {
        let root = std::env::temp_dir().join(format!("rh-keep-{}", std::process::id()));
        std::fs::create_dir_all(&root).expect("folder");
        assert_eq!(keep(&root, "a.pdf", b"one").as_deref(), Ok(".ramharness-files/a.pdf"));
        assert_eq!(keep(&root, "a.pdf", b"one").as_deref(), Ok(".ramharness-files/a.pdf"));
        assert_eq!(keep(&root, "a.pdf", b"two").as_deref(), Ok(".ramharness-files/a-2.pdf"));
        assert_eq!(keep(&root, "../../up", b"x").as_deref(), Ok(".ramharness-files/up"));
        assert!(!root.parent().expect("parent").join("up").exists());
        assert!(keep(&root, "..", b"x").is_err());
        std::fs::remove_dir_all(&root).expect("clean up");
    }
}
