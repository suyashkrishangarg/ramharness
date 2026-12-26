//! The browser process and the talk with it.
//!
//! It is the Chrome, Edge, Brave or Chromium that is on this computer, with a
//! profile of ramharness's own (`~/.ramharness/browser`), so nothing of the
//! user's daily browser is touched and a sign-in made here lasts. It speaks
//! the DevTools protocol over a pipe, never over a port: no other program,
//! and no command of the agent, can take it over. When this process ends the
//! pipe closes, and the browser with it.

use std::collections::HashMap;
use std::io::Read;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;
use std::process::Child;
use std::process::Command;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::PoisonError;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::time::Duration;

use serde_json::Value;
use serde_json::json;
use tokio::sync::oneshot;

/// `off`, `headless` (never a window) or the path of a browser.
const ENV: &str = "RAMHARNESS_BROWSER";
/// How long the browser may take to start.
const START: Duration = Duration::from_secs(30);
/// How many ramharness programs may each have a browser at once.
const MOST_PROFILES: usize = 6;

type Reply = oneshot::Sender<Result<Value, String>>;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the browser told on its own.
#[derive(Default)]
struct Told {
    /// Open pages, each with the page that opened it.
    pages: HashMap<String, Option<String>>,
    /// Messages pages put up, by session.
    messages: Vec<(String, String)>,
    /// Files that came down: id, name, and whether all of it is here.
    files: Vec<(String, String, bool)>,
}

pub struct Chrome {
    writer: Mutex<Box<dyn Write + Send>>,
    waiting: Mutex<HashMap<u64, Reply>>,
    next: AtomicU64,
    told: Mutex<Told>,
    alive: AtomicBool,
    /// Without a window nobody can take over.
    pub headless: bool,
    /// Held while the profile is in use.
    _profile: std::fs::File,
}

/// The browser to use, unless it is turned off.
pub fn installed() -> Option<PathBuf> {
    match std::env::var(ENV) {
        Ok(value) if value == "off" => None,
        Ok(value) if !value.is_empty() && value != "headless" => {
            Some(PathBuf::from(value)).filter(|path| path.is_file())
        }
        _ => ram_agent::page::find_browser(),
    }
}

fn headless() -> bool {
    let no_screen = cfg!(target_os = "linux")
        && ["DISPLAY", "WAYLAND_DISPLAY"]
            .iter()
            .all(|name| std::env::var_os(name).is_none_or(|value| value.is_empty()));
    no_screen || std::env::var(ENV).is_ok_and(|value| value == "headless")
}

/// The first profile no other ramharness uses, and the hold on it.
fn profile(home: &Path) -> Result<(PathBuf, std::fs::File), String> {
    let base = home.join(".ramharness");
    for number in 1..=MOST_PROFILES {
        let folder = match number {
            1 => base.join("browser"),
            _ => base.join(format!("browser-{number}")),
        };
        std::fs::create_dir_all(&folder).map_err(|err| format!("{}: {err}", folder.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let _ = std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700));
        }
        let hold = std::fs::File::create(folder.join("ramharness.lock"))
            .map_err(|err| format!("{}: {err}", folder.display()))?;
        if hold.try_lock().is_ok() {
            return Ok((folder, hold));
        }
    }
    Err("too many ramharness programs have a browser open".to_string())
}

fn command(program: &Path, folder: &Path, headless: bool) -> Command {
    let mut profile = std::ffi::OsString::from("--user-data-dir=");
    profile.push(folder);
    let mut arguments = vec![
        profile,
        "--remote-debugging-pipe".into(),
        "--no-first-run".into(),
        "--no-default-browser-check".into(),
        "--hide-crash-restore-bubble".into(),
        "--window-size=1280,900".into(),
    ];
    if headless {
        arguments.push("--headless=new".into());
    }
    // Without a keyring that is open, Chrome on Linux waits behind a question
    // for a new keyring's password. The folder is for its owner's eyes, and
    // commands in the sandbox do not see it.
    if cfg!(target_os = "linux") {
        arguments.push("--password-store=basic".into());
    }
    #[cfg(unix)]
    let mut command = {
        // The browser reads its orders from descriptor 3 and answers on 4.
        let mut command = Command::new("/bin/sh");
        command
            .arg("-c")
            .arg("exec \"$0\" \"$@\" 3<&0 4>&1 </dev/null >/dev/null 2>&1")
            .arg(program);
        command
    };
    #[cfg(not(unix))]
    let mut command = Command::new(program);
    command.args(arguments).stderr(Stdio::null());
    for (name, _) in std::env::vars_os() {
        let upper = name.to_string_lossy().to_uppercase();
        if ["KEY", "TOKEN", "SECRET", "PASSW"]
            .iter()
            .any(|word| upper.contains(word))
        {
            command.env_remove(name);
        }
    }
    command
}

type Ends = (Child, Box<dyn Read + Send>, Box<dyn Write + Send>);

#[cfg(unix)]
fn start(mut command: Command) -> std::io::Result<Ends> {
    let mut child = command
        .arg("about:blank")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
        return Err(std::io::Error::other("no pipe"));
    };
    Ok((child, Box::new(output), Box::new(input)))
}

#[cfg(windows)]
fn start(mut command: Command) -> std::io::Result<Ends> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::HANDLE_FLAG_INHERIT;
    use windows_sys::Win32::Foundation::SetHandleInformation;

    fn inherited(handle: &impl AsRawHandle) -> std::io::Result<usize> {
        let raw = handle.as_raw_handle();
        // SAFETY: `raw` is an open handle: `handle` lives through the call.
        let done = unsafe { SetHandleInformation(raw, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) };
        if done == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(raw as usize)
    }

    let (orders, input) = std::io::pipe()?;
    let (output, answers) = std::io::pipe()?;
    let pipes = format!(
        "--remote-debugging-io-pipes={},{}",
        inherited(&orders)?,
        inherited(&answers)?
    );
    let child = command
        .arg(pipes)
        .arg("about:blank")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()?;
    // Our copies of its ends close here, so that the pipes end with it.
    drop((orders, answers));
    Ok((child, Box::new(output), Box::new(input)))
}

impl Chrome {
    /// Starts the browser and waits until it answers.
    pub async fn launch(home: &Path) -> Result<Arc<Self>, String> {
        let program = installed().ok_or("no Chrome, Edge, Brave or Chromium was found")?;
        let headless = headless();
        let (folder, hold) = profile(home)?;
        let (child, output, input) = start(command(&program, &folder, headless))
            .map_err(|err| format!("{} did not start: {err}", program.display()))?;
        let chrome = Arc::new(Self {
            writer: Mutex::new(input),
            waiting: Mutex::default(),
            next: AtomicU64::new(1),
            told: Mutex::default(),
            alive: AtomicBool::new(true),
            headless,
            _profile: hold,
        });
        let reader = Arc::downgrade(&chrome);
        std::thread::spawn(move || listen(output, child, &reader));
        chrome
            .ask(
                None,
                "Target.setDiscoverTargets",
                json!({"discover": true}),
                START,
            )
            .await
            .map_err(|err| format!("{} does not answer: {err}", program.display()))?;
        Ok(chrome)
    }

    pub fn alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    fn send(&self, id: u64, session: Option<&str>, method: &str, params: Value) -> bool {
        let mut message = json!({"id": id, "method": method, "params": params});
        if let Some(session) = session {
            message["sessionId"] = json!(session);
        }
        let mut bytes = message.to_string().into_bytes();
        bytes.push(0);
        let mut writer = lock(&self.writer);
        writer
            .write_all(&bytes)
            .and_then(|()| writer.flush())
            .is_ok()
    }

    /// Sends one order and waits for its answer.
    pub async fn ask(
        &self,
        session: Option<&str>,
        method: &str,
        params: Value,
        limit: Duration,
    ) -> Result<Value, String> {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let (reply, answer) = oneshot::channel();
        lock(&self.waiting).insert(id, reply);
        // Seen after the entry is made, so that either the end of the reader
        // clears it or this does.
        if !self.alive() || !self.send(id, session, method, params) {
            lock(&self.waiting).remove(&id);
            return Err("the browser was closed".to_string());
        }
        match tokio::time::timeout(limit, answer).await {
            Ok(Ok(answer)) => answer,
            Ok(Err(_)) => Err("the browser was closed".to_string()),
            Err(_) => {
                lock(&self.waiting).remove(&id);
                Err(format!("no answer within {} s", limit.as_secs()))
            }
        }
    }

    fn hear(&self, message: &Value) {
        if let Some(id) = message["id"].as_u64() {
            let Some(reply) = lock(&self.waiting).remove(&id) else {
                return;
            };
            let answer = match message.get("error") {
                Some(error) => Err(error["message"].as_str().unwrap_or("failed").to_string()),
                None => Ok(message["result"].clone()),
            };
            let _ = reply.send(answer);
            return;
        }
        let params = &message["params"];
        let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
        match message["method"].as_str().unwrap_or_default() {
            "Target.targetCreated" if params["targetInfo"]["type"] == "page" => {
                let info = &params["targetInfo"];
                let opener = info["openerId"].as_str().map(str::to_string);
                lock(&self.told)
                    .pages
                    .insert(text(&info["targetId"]), opener);
            }
            "Target.targetDestroyed" => {
                lock(&self.told).pages.remove(&text(&params["targetId"]));
            }
            "Page.javascriptDialogOpening" => {
                let session = text(&message["sessionId"]);
                // A page waits for the answer, and so would we. Only what is
                // no question is agreed to.
                let accept = params["type"] == "alert" || params["type"] == "beforeunload";
                let id = self.next.fetch_add(1, Ordering::SeqCst);
                self.send(
                    id,
                    Some(&session),
                    "Page.handleJavaScriptDialog",
                    json!({"accept": accept}),
                );
                if params["type"] != "beforeunload" {
                    let answered = if accept {
                        ""
                    } else {
                        " (answered with Cancel)"
                    };
                    let said = format!("{}{answered}", text(&params["message"]));
                    lock(&self.told).messages.push((session, said));
                }
            }
            "Browser.downloadWillBegin" => lock(&self.told).files.push((
                text(&params["guid"]),
                text(&params["suggestedFilename"]),
                false,
            )),
            "Browser.downloadProgress" if params["state"] == "completed" => {
                let mut told = lock(&self.told);
                if let Some(file) = told.files.iter_mut().find(|file| params["guid"] == file.0) {
                    file.2 = true;
                }
            }
            _ => {}
        }
    }

    pub fn is_open(&self, page: &str) -> bool {
        lock(&self.told).pages.contains_key(page)
    }

    /// A page `opener` opened that is not in `known`.
    pub fn opened_by(&self, opener: &str, known: &[&str]) -> Option<String> {
        let told = lock(&self.told);
        let mut new = told.pages.iter().filter(|(page, from)| {
            from.as_deref() == Some(opener) && !known.contains(&page.as_str())
        });
        new.next().map(|(page, _)| page.clone())
    }

    /// The empty page a browser starts with, once.
    pub async fn first_page(&self) -> Option<String> {
        let answer = self.ask(None, "Target.getTargets", json!({}), START).await;
        let answer = answer.ok()?;
        let page = answer["targetInfos"].as_array()?.iter().find(|info| {
            info["type"] == "page" && info["url"] == "about:blank" && info["attached"] == false
        })?;
        page["targetId"].as_str().map(str::to_string)
    }

    pub fn take_messages(&self, session: &str) -> Vec<String> {
        let mut told = lock(&self.told);
        let (own, others) = std::mem::take(&mut told.messages)
            .into_iter()
            .partition(|(from, _)| from == session);
        told.messages = others;
        let own: Vec<(String, String)> = own;
        own.into_iter().map(|(_, text)| text).collect()
    }

    /// The names of the files that have come down since the last look.
    pub fn take_files(&self) -> Vec<String> {
        let mut told = lock(&self.told);
        let (done, going): (Vec<_>, Vec<_>) = std::mem::take(&mut told.files)
            .into_iter()
            .partition(|file| file.2);
        told.files = going;
        done.into_iter().map(|file| file.1).collect()
    }
}

/// Reads what the browser says until it ends.
fn listen(mut output: Box<dyn Read + Send>, mut child: Child, chrome: &std::sync::Weak<Chrome>) {
    let mut held = Vec::new();
    let mut chunk = vec![0; 64 * 1024];
    while let Ok(count @ 1..) = output.read(&mut chunk) {
        let mut rest = &chunk[..count];
        while let Some(end) = rest.iter().position(|byte| *byte == 0) {
            held.extend_from_slice(&rest[..end]);
            rest = &rest[end + 1..];
            let Some(chrome) = chrome.upgrade() else {
                break;
            };
            if let Ok(message) = serde_json::from_slice::<Value>(&held) {
                chrome.hear(&message);
            }
            held.clear();
        }
        held.extend_from_slice(rest);
    }
    if let Some(chrome) = chrome.upgrade() {
        chrome.alive.store(false, Ordering::SeqCst);
        lock(&chrome.waiting).clear();
    }
    let _ = child.wait();
}
