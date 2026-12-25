//! `ramharness chat`: the interactive terminal UI (Design.md).
//!
//! The UI core ([`ui::Ui`]) is driven by one channel of [`UiEvent`]s: keys
//! from a reading thread, the session's events, the end of each turn, and
//! questions from the engine. This module owns the real terminal and turns
//! the UI's [`ui::Action`]s into server calls.

mod clipboard;
pub(crate) mod display;
mod editor;
mod history;
mod pick;
mod status_line;
mod style;
pub(crate) mod ui;

use std::io::Write;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use ram_server::Notifier;
use ram_server::NotifyFuture;
use ram_server::NullNotifier;
use ram_server::Server;
use serde_json::Value;
use serde_json::json;
use tokio::sync::mpsc;
use tokio::sync::oneshot;

use ui::Action;
use ui::Ask;
use ui::Info;
use ui::Ui;

/// Everything the UI reacts to.
pub(crate) enum UiEvent {
    Key(crossterm::event::KeyEvent),
    Paste(String),
    Resize(usize),
    /// One session event (`{kind, payload}`).
    Event(Value),
    /// An event of a turn this UI did not start, such as a scheduled prompt
    /// firing (ADR 0040): it is shown as its own turn.
    Background(Value),
    TurnDone(Result<Value, String>),
    Ask(Ask),
    Note(String),
    /// What a command the user asked for printed.
    Ran {
        command: String,
        output: String,
        tell: bool,
    },
    Error(String),
    Model(String),
    /// The session's mode changed (`session/mode`): an approved plan turns plan mode off.
    Mode(Value),
    /// The `statusLine` command's output (`None`: the built-in line).
    Status(Option<String>),
    /// The workspace's files, to offer after `@`.
    Files(Vec<String>),
    /// A pasted image as a `data:` URL, or why there is none.
    Image(Result<String, String>),
    InputClosed,
}

type Sender = mpsc::UnboundedSender<UiEvent>;

/// Forwards a turn's events to the UI, through MessageDisplay hooks when
/// there are any.
struct ChannelNotifier {
    tx: Sender,
    display: Option<Arc<display::MessageDisplay>>,
}

/// The id the terminal UI attaches to its session's broadcasts under. Its own
/// turns reach it directly, so the hub skips it for those and sends it only
/// the turns it did not start.
const CHAT_CLIENT: &str = "chat-ui";

/// Starts forwarding the session's broadcast events (scheduled turns) to the
/// UI. The forwarder ends when the session is detached.
fn listen(
    server: &Server,
    session_id: &str,
    tx: &Sender,
    display: Option<Arc<display::MessageDisplay>>,
) {
    let mut events = server.broadcaster().attach(session_id, CHAT_CLIENT);
    let tx = tx.clone();
    tokio::spawn(async move {
        while let Some(notification) = events.recv().await {
            let params = &notification["params"];
            if notification["method"] == "session/mode" {
                if tx.send(UiEvent::Mode(params.clone())).is_err() {
                    return;
                }
                continue;
            }
            if notification["method"] != "event" {
                continue;
            }
            let event = params["event"].clone();
            let shown = match &display {
                Some(display) => {
                    let session = params["session_id"].as_str().unwrap_or_default();
                    display.event(session, event).await
                }
                None => vec![event],
            };
            for event in shown {
                if tx.send(UiEvent::Background(event)).is_err() {
                    return;
                }
            }
        }
    });
}

impl Notifier for ChannelNotifier {
    fn client_id(&self) -> Option<&str> {
        Some(CHAT_CLIENT)
    }

    fn send(&self, _value: Value) -> NotifyFuture<'_> {
        Box::pin(async { Ok(()) })
    }

    fn notify(&self, method: &str, params: Value) -> NotifyFuture<'_> {
        if method != "event" {
            return Box::pin(async { Ok(()) });
        }
        let event = params["event"].clone();
        let Some(display) = self.display.clone() else {
            let _ = self.tx.send(UiEvent::Event(event));
            return Box::pin(async { Ok(()) });
        };
        let tx = self.tx.clone();
        let session_id = params["session_id"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        Box::pin(async move {
            for shown in display.event(&session_id, event).await {
                let _ = tx.send(UiEvent::Event(shown));
            }
            Ok(())
        })
    }
}

/// Puts the engine's approvals and `ask_user` questions to the UI.
pub(crate) struct ChannelApprover(pub(crate) Sender);

impl ram_agent::Approver for ChannelApprover {
    fn ask(
        &self,
        tool: &str,
        summary: &str,
        reason: &str,
        arguments: &Value,
    ) -> ram_agent::approval::ApprovalFuture {
        let (reply, answer) = oneshot::channel();
        let sent = self.0.send(UiEvent::Ask(Ask::Approval {
            tool: tool.to_string(),
            summary: summary.to_string(),
            reason: reason.to_string(),
            purpose: arguments["description"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
            reply,
        }));
        Box::pin(async move { sent.is_ok() && answer.await.unwrap_or(false) })
    }

    fn can_answer_questions(&self) -> bool {
        true
    }

    fn question(&self, questions: &Value) -> ram_agent::approval::AnswerFuture {
        let (reply, answer) = oneshot::channel();
        let list = questions.as_array().cloned().unwrap_or_default();
        if list.is_empty() {
            return Box::pin(async { None });
        }
        let sent = self.0.send(UiEvent::Ask(Ask::Questions {
            list,
            index: 0,
            answers: serde_json::Map::new(),
            reply,
        }));
        Box::pin(async move {
            if sent.is_err() {
                return None;
            }
            answer.await.ok().flatten()
        })
    }
}

/// The `statusLine` command and what it is run with.
#[derive(Clone)]
pub(crate) struct StatusLine {
    pub(crate) command: String,
    pub(crate) cwd: PathBuf,
}

impl StatusLine {
    /// Runs the command in the background; its line comes back as
    /// [`UiEvent::Status`].
    fn refresh<W: Write>(&self, ui: &Ui<W>, tx: &Sender) {
        let input = status_input(ui);
        let (line, tx) = (self.clone(), tx.clone());
        tokio::spawn(async move {
            let status = status_line::run(&line.command, &line.cwd, &input).await;
            let _ = tx.send(UiEvent::Status(status));
        });
    }
}

/// What the `statusLine` command gets on stdin: Claude Code's fields, and
/// ramharness's own (`mode`, `plan`, `usage`).
fn status_input<W: Write>(ui: &Ui<W>) -> Value {
    let info = &ui.info;
    let model = info.model.as_str();
    let display = model.split_once(':').map_or(model, |(_, name)| name);
    json!({
        "hook_event_name": "Status",
        "session_id": info.session,
        "cwd": info.workspace,
        "model": {"id": model, "display_name": display},
        "workspace": {"current_dir": info.workspace, "project_dir": info.workspace},
        "version": env!("CARGO_PKG_VERSION"),
        "mode": info.mode,
        "plan": info.plan,
        "context_tokens": ui.context_tokens(),
        "usage": ui.usage_json(),
    })
}

/// Writes `/export`'s text: `path` is relative to the workspace, and an
/// empty one gets a dated name.
fn export(workspace: &str, path: &str, text: &str) -> Result<PathBuf, String> {
    let name = if path.is_empty() {
        format!(
            "conversation-{}.txt",
            chrono::Local::now().format("%Y-%m-%d-%H%M%S")
        )
    } else {
        path.to_string()
    };
    let file = std::path::Path::new(workspace).join(name);
    if let Some(parent) = file.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|err| err.to_string())?;
    }
    std::fs::write(&file, text).map_err(|err| format!("{}: {err}", file.display()))?;
    Ok(file)
}

/// What the UI loop shows through, besides the server: the `statusLine`
/// command and MessageDisplay hooks.
#[derive(Default)]
pub(crate) struct Extras {
    pub(crate) status_line: Option<StatusLine>,
    pub(crate) display: Option<Arc<display::MessageDisplay>>,
}

/// The UI loop: runs until the user leaves or input ends; returns the
/// session id in use at the end (`/clear` starts new ones).
pub(crate) async fn run_loop<W: Write>(
    server: Arc<Server>,
    mut session_id: String,
    ui: &mut Ui<W>,
    tx: Sender,
    mut rx: mpsc::UnboundedReceiver<UiEvent>,
    first_prompt: Option<String>,
    extras: Extras,
) -> String {
    let Extras {
        status_line,
        display,
    } = extras;
    let mut ticker = tokio::time::interval(Duration::from_millis(120));
    // The lead's team, and the teammate being viewed with the next event
    // to show (ADR 0046).
    let mut team_ticker = tokio::time::interval(Duration::from_secs(1));
    let mut viewing: Option<Viewing> = None;
    listen(&server, &session_id, &tx, display.clone());
    list_files(&ui.info.workspace, &tx);
    if let Some(line) = &status_line {
        line.refresh(ui, &tx);
    }
    let mut pending = match first_prompt {
        Some(prompt) => ui.send(prompt),
        None => Vec::new(),
    };
    loop {
        let refresh = pending.iter().any(|action| {
            matches!(
                action,
                Action::Model(_) | Action::Mode(_) | Action::Plan(_) | Action::Clear
            )
        });
        // Actions that turn into others, run next.
        let mut later: Vec<Action> = Vec::new();
        for action in pending.drain(..) {
            match action {
                Action::Prompt(prompt, images) => {
                    let (server, tx, session_id) = (server.clone(), tx.clone(), session_id.clone());
                    let display = display.clone();
                    tokio::spawn(async move {
                        let notifier = ChannelNotifier {
                            tx: tx.clone(),
                            display,
                        };
                        let outcome = server
                            .handle(
                                "session/prompt",
                                Some(json!({
                                    "session_id": session_id,
                                    "prompt": prompt,
                                    "images": images,
                                })),
                                &notifier,
                            )
                            .await
                            .map_err(|err| err.to_string());
                        let _ = tx.send(UiEvent::TurnDone(outcome));
                    });
                }
                Action::Cancel => {
                    let (server, session_id) = (server.clone(), session_id.clone());
                    tokio::spawn(async move {
                        let _ = server
                            .handle(
                                "session/cancel",
                                Some(json!({"session_id": session_id})),
                                &NullNotifier,
                            )
                            .await;
                    });
                }
                Action::Exit => {
                    if ui.running() {
                        let _ = server
                            .handle(
                                "session/cancel",
                                Some(json!({"session_id": session_id})),
                                &NullNotifier,
                            )
                            .await;
                    }
                    return session_id;
                }
                Action::Clear => {
                    let _ = server
                        .handle(
                            "session/end",
                            Some(json!({"session_id": session_id})),
                            &NullNotifier,
                        )
                        .await;
                    match server
                        .handle("session/start", Some(json!({})), &NullNotifier)
                        .await
                    {
                        Ok(info) => {
                            server.broadcaster().detach(&session_id, CHAT_CLIENT);
                            session_id =
                                info["session_id"].as_str().unwrap_or_default().to_string();
                            let workspace = PathBuf::from(&ui.info.workspace);
                            let root = &server.config().root;
                            let _ = crate::recent::record(root, &workspace, &session_id);
                            listen(&server, &session_id, &tx, display.clone());
                            ui.switch_session(&session_id);
                            ui.note(&format!("new session {session_id}"));
                            if !ui.info.settings.is_empty() {
                                later.push(Action::Settings(ui.info.settings.clone()));
                            }
                        }
                        Err(err) => {
                            ui.error(&format!("could not start a new session: {err}"));
                            return session_id;
                        }
                    }
                }
                Action::Resume(id) if id.is_empty() => {
                    match crate::earlier_sessions(&server.config().root, &session_id).await {
                        Ok(sessions) => ui.offer_sessions(sessions),
                        Err(err) => ui.error(&format!("/resume: {err}")),
                    }
                }
                Action::Resume(id) => match resume(&server, &session_id, &id).await {
                    Ok(found) => {
                        server.broadcaster().detach(&session_id, CHAT_CLIENT);
                        session_id = found;
                        let workspace = PathBuf::from(&ui.info.workspace);
                        let _ =
                            crate::recent::record(&server.config().root, &workspace, &session_id);
                        listen(&server, &session_id, &tx, display.clone());
                        ui.switch_session(&session_id);
                        show_last(ui, &server.config().root, &session_id);
                        if !ui.info.settings.is_empty() {
                            later.push(Action::Settings(ui.info.settings.clone()));
                        }
                    }
                    Err(err) => ui.error(&format!("/resume: {err}")),
                },
                Action::Aside(question) => {
                    let (server, tx) = (server.clone(), tx.clone());
                    let (session_id, settings) = (session_id.clone(), ui.info.settings.clone());
                    tokio::spawn(async move {
                        let said = aside(&server, &session_id, settings, &question).await;
                        let _ = tx.send(match said {
                            Ok(reply) => UiEvent::Note(format!("on the side:\n{reply}")),
                            Err(err) => UiEvent::Error(format!("/btw: {err}")),
                        });
                    });
                }
                Action::Memory => ui.note(&memory_text(&ui.info.workspace)),
                Action::Rewind { apply } => {
                    let params = json!({"session_id": session_id, "apply": apply});
                    match server
                        .handle("session/rewind", Some(params), &NullNotifier)
                        .await
                    {
                        Ok(report) => ui.note(&rewind_text(&report)),
                        Err(err) if err.to_string().contains("has no checkpoints") => {
                            ui.note("nothing to undo: no turn of this session changed a file");
                        }
                        Err(err) => ui.error(&format!("/rewind: {err}")),
                    }
                }
                Action::Own(args) => {
                    let (tx, workspace) = (tx.clone(), ui.info.workspace.clone());
                    tokio::spawn(async move {
                        let output = own_output(&workspace, &args).await;
                        let _ = tx.send(UiEvent::Ran {
                            command: args.join(" "),
                            output,
                            tell: false,
                        });
                    });
                }
                Action::Diff => {
                    let (tx, workspace) = (tx.clone(), ui.info.workspace.clone());
                    tokio::spawn(async move {
                        let output = changes(&workspace).await;
                        let _ = tx.send(UiEvent::Ran {
                            command: "git diff".to_string(),
                            output,
                            tell: false,
                        });
                    });
                }
                Action::Shell { command, tell } => {
                    let (tx, workspace) = (tx.clone(), ui.info.workspace.clone());
                    tokio::spawn(async move {
                        let output = shell_output(&workspace, &command).await;
                        let _ = tx.send(UiEvent::Ran {
                            command,
                            output,
                            tell,
                        });
                    });
                }
                Action::Copy(text) => match clipboard::write_text(&text) {
                    Ok(()) => ui.note("copied the last reply"),
                    Err(err) => ui.error(&format!("/copy: {err}")),
                },
                Action::Model(route) => {
                    switch_model(&server, &session_id, &route, false, &tx, ui).await;
                }
                Action::Mode(mode) => {
                    set_mode(&server, &session_id, json!({"permission_mode": mode}), ui).await;
                }
                Action::Settings(settings) => {
                    let mut params = json!(settings);
                    params["session_id"] = json!(session_id);
                    match server
                        .handle("session/settings", Some(params), &NullNotifier)
                        .await
                    {
                        Ok(result) => {
                            ui.info.settings = result.as_object().cloned().unwrap_or_default();
                            ui.info.settings.remove("session_id");
                            let set = ui.info.settings_text();
                            ui.note(&format!("{set} (from the next step)"));
                        }
                        Err(err) => ui.error(&err.to_string()),
                    }
                }
                Action::Plan(on) => {
                    set_mode(&server, &session_id, json!({"plan": on}), ui).await;
                }
                Action::AddDir(directory) => {
                    let params = json!({"session_id": session_id, "directory": directory});
                    match server
                        .handle("session/add_dir", Some(params), &NullNotifier)
                        .await
                    {
                        Ok(result) => {
                            let dir = result["directory"].as_str().unwrap_or_default();
                            if result["added"].as_bool() == Some(true) {
                                ui.note(&format!("added {dir} (from the next turn)"));
                            } else {
                                ui.note(&format!("{dir} was already added"));
                            }
                        }
                        Err(err) => ui.error(&format!("/add-dir: {err}")),
                    }
                }
                Action::PasteImage => {
                    let tx = tx.clone();
                    tokio::task::spawn_blocking(move || {
                        let _ = tx.send(UiEvent::Image(clipboard::read_image()));
                    });
                }
                Action::View(view) => {
                    viewing = view.map(|(name, session_id)| Viewing {
                        name,
                        session_id,
                        next: None,
                    });
                    poll_team(&server, &session_id, ui, &mut viewing).await;
                }
                Action::Steer(text) => {
                    let params = json!({"session_id": session_id, "message": text});
                    if server
                        .handle("session/steer", Some(params), &NullNotifier)
                        .await
                        .is_err()
                    {
                        later.extend(ui.requeue(text));
                    }
                }
                Action::TeamMessage { to, text } => {
                    let params = json!({"session_id": session_id, "to": to, "message": text});
                    if let Err(err) = server
                        .handle("team/message", Some(params), &NullNotifier)
                        .await
                    {
                        ui.error(&err.to_string());
                    }
                }
                Action::Export { path, text } => match export(&ui.info.workspace, &path, &text) {
                    Ok(file) => ui.note(&format!("conversation saved to {}", file.display())),
                    Err(err) => ui.error(&format!("/export: {err}")),
                },
            }
        }
        if !later.is_empty() {
            pending = later;
            continue;
        }
        if refresh && let Some(line) = &status_line {
            line.refresh(ui, &tx);
        }
        let event = tokio::select! {
            event = rx.recv() => event,
            _ = ticker.tick() => {
                ui.tick();
                continue;
            }
            _ = team_ticker.tick() => {
                poll_team(&server, &session_id, ui, &mut viewing).await;
                continue;
            }
        };
        let Some(event) = event else {
            return session_id;
        };
        pending = match event {
            UiEvent::Key(key) => ui.key(key),
            UiEvent::Paste(text) => {
                // A pasted (or dropped) image file's path becomes the image.
                match clipboard::pasted_image_path(&text).map(|path| ram_agent::image::load(&path))
                {
                    Some(Ok(image)) => ui.attach_image(image.data_url),
                    Some(Err(err)) => {
                        ui.paste(&text);
                        ui.note(&format!("pasted as text, not as an image: {err}"));
                    }
                    None => ui.paste(&text),
                }
                Vec::new()
            }
            UiEvent::Image(image) => {
                match image {
                    Ok(data_url) => ui.attach_image(data_url),
                    Err(err) => ui.note(&err),
                }
                Vec::new()
            }
            UiEvent::Files(files) => {
                ui.offers.files = files;
                Vec::new()
            }
            UiEvent::Resize(cols) => {
                ui.resize(cols);
                Vec::new()
            }
            UiEvent::Event(event) => {
                ui.event(&event);
                Vec::new()
            }
            UiEvent::Background(event) => ui.background_event(&event),
            UiEvent::TurnDone(outcome) => {
                list_files(&ui.info.workspace, &tx);
                if let Some(line) = &status_line {
                    line.refresh(ui, &tx);
                }
                ui.turn_done(outcome)
            }
            UiEvent::Status(status) => {
                ui.set_status(status);
                Vec::new()
            }
            UiEvent::Ask(ask) => {
                ui.ask(ask);
                Vec::new()
            }
            UiEvent::Note(text) => {
                ui.note(&text);
                Vec::new()
            }
            UiEvent::Ran {
                command,
                output,
                tell,
            } => {
                ui.ran(&command, &output, tell);
                Vec::new()
            }
            UiEvent::Error(text) => {
                ui.error(&text);
                Vec::new()
            }
            UiEvent::Model(model) => {
                ui.info.model = model;
                ui.tick();
                Vec::new()
            }
            UiEvent::Mode(mode) => {
                ui.set_mode(&mode);
                ui.tick();
                Vec::new()
            }
            UiEvent::InputClosed => vec![Action::Exit],
        };
    }
}

/// Opens the session whose id starts with `id` and ends `current`, which
/// stays open when that fails.
async fn resume(server: &Server, current: &str, id: &str) -> Result<String, String> {
    let target = crate::session_named(&server.config().root, id)
        .await
        .map_err(|err| err.to_string())?;
    if target == current {
        return Err("that is this session".to_string());
    }
    let open = json!({"session_id": target});
    server
        .handle("session/resume", Some(open), &NullNotifier)
        .await
        .map_err(|err| err.to_string())?;
    let _ = server
        .handle(
            "session/end",
            Some(json!({"session_id": current})),
            &NullNotifier,
        )
        .await;
    Ok(target)
}

/// Answers `question` in a copy of the session that may only look, and
/// throws the copy away, so the session never hears of it.
async fn aside(
    server: &Server,
    session_id: &str,
    settings: serde_json::Map<String, Value>,
    question: &str,
) -> Result<String, String> {
    let call = async |method: &str, params: Value| {
        server
            .handle(method, Some(params), &NullNotifier)
            .await
            .map_err(|err| err.to_string())
    };
    let copy = call("session/fork", json!({"session_id": session_id})).await?;
    let copy = copy["session_id"].as_str().unwrap_or_default().to_string();
    let answer = async {
        call("session/resume", json!({"session_id": copy})).await?;
        // The echo provider has no tools, and so no mode.
        if !matches!(server.config().provider, ram_server::ProviderSpec::Echo) {
            let look = json!({"session_id": copy, "plan": false, "permission_mode": "read-only"});
            call("session/mode", look).await?;
        }
        if !settings.is_empty() {
            let mut settings = settings;
            settings.insert("session_id".to_string(), json!(copy));
            call("session/settings", Value::Object(settings)).await?;
        }
        let turn = json!({"session_id": copy, "prompt": question});
        let done = call("session/prompt", turn).await?;
        match done["message"].as_str() {
            Some(text) if done["status"] == "completed" => Ok(text.to_string()),
            _ => Err(done["error"].as_str().unwrap_or("no answer").to_string()),
        }
    }
    .await;
    let _ = call("session/end", json!({"session_id": copy})).await;
    forget(&server.config().root, &copy).await;
    answer
}

/// Deletes a session this UI made for itself.
async fn forget(root: &Path, session_id: &str) {
    // Only ever a folder directly in the root.
    if session_id.is_empty()
        || !session_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        return;
    }
    let _ = std::fs::remove_dir_all(root.join(session_id));
    if let Ok(index) = ram_events::index::SessionIndex::open(root).await {
        let _ = index.delete(session_id).await;
        index.close().await;
    }
}

/// The project's notes from earlier sessions, and where they are.
fn memory_text(workspace: &str) -> String {
    let Some(home) = ram_server::provider::user_home() else {
        return "there is no home folder to keep memories in".to_string();
    };
    // The path the tools use, which names the folder.
    let workspace = dunce::canonicalize(workspace).unwrap_or_else(|_| PathBuf::from(workspace));
    let dir = ram_server::provider::memory_dir(&home, &workspace);
    let index = std::fs::read_to_string(dir.join("MEMORY.md")).unwrap_or_default();
    if index.trim().is_empty() {
        return "nothing remembered about this project yet; ask the agent to remember something"
            .to_string();
    }
    format!(
        "{}\n\nThe notes are in {}. Edit or delete them there, or ask the agent to forget one.",
        index.trim_end(),
        dir.display()
    )
}

/// Shows the last exchange of a session that goes on.
fn show_last<W: Write>(ui: &mut Ui<W>, root: &Path, session_id: &str) {
    use ram_core::TurnRole;
    let Ok(history) = ram_core::history_from_log(root, session_id) else {
        return;
    };
    let (messages, typed) = (history.messages, history.typed);
    let Some(at) = messages
        .iter()
        .rposition(|message| message.role == TurnRole::User && !message.note)
    else {
        return;
    };
    let reply = messages[at..]
        .iter()
        .rfind(|message| message.role == TurnRole::Assistant && !message.text.is_empty())
        .map_or("", |message| message.text.as_str());
    let prompt = typed.as_deref().unwrap_or(&messages[at].text);
    ui.left_at(crate::typed_part(prompt), reply);
}

/// What `session/rewind` would do or did, in words.
fn rewind_text(report: &Value) -> String {
    let mut text = report["plan"].as_str().unwrap_or_default().to_string();
    for warning in report["warnings"].as_array().into_iter().flatten() {
        text.push_str(&format!(
            "\ncannot undo: {}",
            warning.as_str().unwrap_or_default()
        ));
    }
    text.push_str(if report["noop"] == true {
        "\nnothing to undo: the files are as they were before the last turn"
    } else if report["applied"] == true {
        "\ndone; the model is told with your next message"
    } else {
        "\nnothing changed yet: /rewind yes does it"
    });
    text
}

/// What `ramharness <args>` prints.
async fn own_output(workspace: &str, args: &[String]) -> String {
    match std::env::current_exe() {
        Ok(exe) => {
            let mut command = tokio::process::Command::new(exe);
            command.args(args);
            output_of(command, workspace).await
        }
        Err(err) => format!("could not find ramharness itself: {err}"),
    }
}

/// What a command typed by the user prints, in the shell they would use.
async fn shell_output(workspace: &str, text: &str) -> String {
    let command = if cfg!(windows) {
        let mut command = tokio::process::Command::new("powershell");
        command.args(["-NoLogo", "-NoProfile", "-Command", text]);
        command
    } else {
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "sh".to_string());
        let mut command = tokio::process::Command::new(shell);
        command.args(["-c", text]);
        command
    };
    output_of(command, workspace).await
}

/// Lists the workspace's files for `@` in the background.
fn list_files(workspace: &str, tx: &Sender) {
    let (root, tx) = (PathBuf::from(workspace), tx.clone());
    tokio::task::spawn_blocking(move || tx.send(UiEvent::Files(pick::files_in(&root))));
}

/// What changed since the last commit, new files included, for `/diff`.
async fn changes(workspace: &str) -> String {
    let git = |args: &[&str]| {
        let mut command = tokio::process::Command::new("git");
        command.args(args);
        output_of(command, workspace)
    };
    let new = git(&["ls-files", "--others", "--exclude-standard"]).await;
    if new.contains("not a git repository") {
        return "this folder is not a Git repository".to_string();
    }
    let mut text = git(&["--no-pager", "diff", "HEAD", "--stat", "--patch"]).await;
    if text.contains("ambiguous argument 'HEAD'") {
        text = "there is no commit yet to compare with".to_string();
    }
    if !new.trim().is_empty() {
        text.push_str(&format!("\nnew files:\n{new}"));
    }
    if text.trim().is_empty() {
        return "nothing has changed since the last commit".to_string();
    }
    text
}

async fn output_of(mut command: tokio::process::Command, workspace: &str) -> String {
    const LIMIT: Duration = Duration::from_secs(600);
    command
        .current_dir(workspace)
        .env("NO_COLOR", "1")
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    match tokio::time::timeout(LIMIT, command.output()).await {
        Err(_) => "stopped after ten minutes".to_string(),
        Ok(Err(err)) => format!("could not start it: {err}"),
        Ok(Ok(output)) => {
            let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
            text.push_str(&String::from_utf8_lossy(&output.stderr));
            if let Some(code) = output.status.code().filter(|code| *code != 0) {
                text.push_str(&format!("\n(exit code {code})"));
            }
            text
        }
    }
}

/// The teammate whose activity the chat shows.
struct Viewing {
    name: String,
    session_id: String,
    /// The next event to show; `None` until the first read, which starts at
    /// the teammate's last turn.
    next: Option<u64>,
}

/// Reads the lead's team for the team line, and the viewed teammate's new
/// events.
async fn poll_team<W: Write>(
    server: &Server,
    session_id: &str,
    ui: &mut Ui<W>,
    viewing: &mut Option<Viewing>,
) {
    let params = json!({"session_id": session_id});
    let Ok(roster) = server
        .handle("team/list", Some(params), &NullNotifier)
        .await
    else {
        return;
    };
    let team: Vec<ui::Mate> = roster["members"]
        .as_array()
        .map(|members| {
            members
                .iter()
                .map(|member| ui::Mate {
                    name: member["name"].as_str().unwrap_or_default().to_string(),
                    session_id: member["session_id"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string(),
                    working: member["working"].as_bool().unwrap_or(false),
                })
                .collect()
        })
        .unwrap_or_default();
    ui.set_team(team);
    if ui.focus().is_none() {
        *viewing = None;
    }
    let Some(view) = viewing.as_mut() else {
        return;
    };
    let params = json!({"session_id": view.session_id, "since": view.next.unwrap_or(0)});
    let Ok(answer) = server
        .handle("session/events", Some(params), &NullNotifier)
        .await
    else {
        return;
    };
    let events = answer["events"].as_array().cloned().unwrap_or_default();
    let start = match view.next {
        Some(_) => 0,
        // A first look shows the teammate's latest turn, not all of them.
        None => events
            .iter()
            .rposition(|event| event["kind"] == ram_events::kinds::TURN_STARTED)
            .unwrap_or(0),
    };
    for event in &events[start..] {
        ui.mate_event(&view.name, event);
    }
    if let Some(last) = answer["last_seq"].as_u64() {
        view.next = Some(last + 1);
    } else if view.next.is_none() {
        view.next = Some(0);
    }
}

async fn set_mode<W: Write>(server: &Server, session_id: &str, change: Value, ui: &mut Ui<W>) {
    let mut params = change;
    params["session_id"] = json!(session_id);
    match server
        .handle("session/mode", Some(params), &NullNotifier)
        .await
    {
        Ok(result) => {
            ui.set_mode(&result);
            let plan = if ui.info.plan { ", plan mode" } else { "" };
            let mode = ui.info.mode.clone();
            ui.note(&format!("mode: {mode}{plan}"));
        }
        Err(err) => ui.error(&err.to_string()),
    }
}

/// Switches the model; a PreModelSwitch hook that asks puts a yes/no to
/// the user, and a yes repeats the request with `confirm`.
async fn switch_model<W: Write>(
    server: &Arc<Server>,
    session_id: &str,
    route: &str,
    confirm: bool,
    tx: &Sender,
    ui: &mut Ui<W>,
) {
    let params = json!({"session_id": session_id, "model": route, "confirm": confirm});
    match server
        .handle("session/model", Some(params), &NullNotifier)
        .await
    {
        Ok(result) => {
            let to = result["model"].as_str().unwrap_or(route).to_string();
            ui.info.model = to.clone();
            ui.note(&format!("model: {to} (from the next turn)"));
        }
        Err(err) if err.to_string().contains("confirm: true") => {
            let (reply, answer) = oneshot::channel();
            ui.ask(Ask::Approval {
                tool: "model switch".to_string(),
                summary: route.to_string(),
                reason: err.to_string(),
                purpose: String::new(),
                reply,
            });
            let (server, tx, session_id, route) = (
                server.clone(),
                tx.clone(),
                session_id.to_string(),
                route.to_string(),
            );
            tokio::spawn(async move {
                if answer.await != Ok(true) {
                    return;
                }
                let params = json!({"session_id": session_id, "model": route, "confirm": true});
                let event = match server
                    .handle("session/model", Some(params), &NullNotifier)
                    .await
                {
                    Ok(result) => {
                        let to = result["model"].as_str().unwrap_or(&route).to_string();
                        let _ = tx.send(UiEvent::Model(to.clone()));
                        UiEvent::Note(format!("model: {to} (from the next turn)"))
                    }
                    Err(err) => UiEvent::Error(err.to_string()),
                };
                let _ = tx.send(event);
            });
        }
        Err(err) => ui.error(&err.to_string()),
    }
}

/// Leaves raw mode and bracketed paste however the UI ends.
struct TerminalGuard;

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        ram_events::notice::send_to(None);
        let _ = crossterm::execute!(std::io::stdout(), crossterm::event::DisableBracketedPaste);
        let _ = crossterm::terminal::disable_raw_mode();
    }
}

/// `ramharness chat`.
pub(crate) async fn chat(mut args: crate::RunArgs) -> anyhow::Result<()> {
    use std::io::IsTerminal;
    if args.json {
        anyhow::bail!("chat is interactive; for JSON output use `ramharness run --json`");
    }
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        anyhow::bail!("chat needs a terminal; in scripts use `ramharness run`");
    }
    if let Some(prompt) = args.prompt.take() {
        args.prompt = Some(std::mem::take(&mut args.goal).apply(prompt)?);
    }
    if args.worktree.is_some() {
        anyhow::bail!("chat does not take --worktree yet; use `ramharness run --worktree`");
    }
    let root = crate::session_root(args.root.take())?;
    let workspace: PathBuf = match args.workspace.take() {
        Some(workspace) => workspace,
        None => std::env::current_dir()?,
    };
    if args.continue_last {
        let last = crate::recent::last(&root, &workspace).ok_or_else(|| {
            anyhow::anyhow!("--continue: no earlier session in {}", workspace.display())
        })?;
        args.session_id = Some(last);
        args.resume = true;
    }
    crate::setup_hooks(&args, &workspace).await;
    if args.init_only {
        return Ok(());
    }
    let (tx, rx) = mpsc::unbounded_channel();
    let approver: Arc<dyn ram_agent::Approver> = Arc::new(ChannelApprover(tx.clone()));
    let server = Arc::new(crate::server_for(
        &args,
        root.clone(),
        workspace.clone(),
        Some(approver),
    )?);
    let (session_id, provider) = if args.resume {
        let session_id = args
            .session_id
            .clone()
            .ok_or_else(|| anyhow::anyhow!("--resume needs --session-id"))?;
        let info = server
            .handle(
                "session/resume",
                Some(json!({"session_id": session_id})),
                &NullNotifier,
            )
            .await?;
        (
            session_id,
            info["provider"].as_str().unwrap_or("").to_string(),
        )
    } else {
        let mut params = serde_json::Map::new();
        if let Some(session_id) = &args.session_id {
            params.insert("session_id".to_string(), json!(session_id));
        }
        let info = server
            .handle("session/start", Some(Value::Object(params)), &NullNotifier)
            .await?;
        let session_id = info["session_id"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("server returned no session id"))?
            .to_string();
        (
            session_id,
            info["provider"].as_str().unwrap_or("").to_string(),
        )
    };
    if let Err(err) = crate::recent::record(&root, &workspace, &session_id) {
        eprintln!("ramharness: could not note the session for --continue: {err}");
    }
    let home = ram_server::provider::user_home();
    let commands = ram_agent::commands::Commands::discover(&workspace, home.as_deref());
    let offered: Vec<(String, String)> = commands
        .list()
        .iter()
        .map(|command| (format!("/{}", command.name), command.description.clone()))
        .chain(ram_agent::commands::BUILT_IN.iter().map(|command| {
            (
                format!("/{}", command.name),
                command.description.to_string(),
            )
        }))
        .chain(
            ram_agent::skills::Skills::discover(&workspace, home.as_deref())
                .list()
                .iter()
                .map(|skill| (format!("/{}", skill.name), skill.description.clone())),
        )
        // the agent loop runs `/compact [focus]` itself (ADR 0016)
        .chain(std::iter::once((
            "/compact".to_string(),
            "sum up the conversation to free room: /compact [what to keep]".to_string(),
        )))
        .collect();
    let info = Info {
        session: session_id.clone(),
        workspace: workspace.display().to_string(),
        model: match &args.model {
            Some(model) => format!("{provider}:{model}"),
            None => ram_server::ProviderSpec::parse(&provider, None)
                .ok()
                .and_then(|spec| spec.model().map(|model| format!("{provider}:{model}")))
                .unwrap_or_else(|| provider.clone()),
        },
        mode: args
            .permission_mode
            .clone()
            .unwrap_or_else(|| "sandbox-only".to_string()),
        settings: args.tools.sampling()?.json(),
        plan: args.plan,
    };
    let color = std::env::var_os("NO_COLOR").is_none();
    let cols = crossterm::terminal::size().map_or(80, |(cols, _)| usize::from(cols));

    crossterm::terminal::enable_raw_mode()?;
    let guard = TerminalGuard;
    // Anything printed past the UI would break its picture.
    let notices = tx.clone();
    ram_events::notice::send_to(Some(Arc::new(move |text| {
        let _ = notices.send(UiEvent::Note(text));
    })));
    let _ = crossterm::execute!(std::io::stdout(), crossterm::event::EnableBracketedPaste);
    let keys = tx.clone();
    std::thread::spawn(move || {
        loop {
            let event = match crossterm::event::read() {
                Ok(crossterm::event::Event::Key(key)) => UiEvent::Key(key),
                Ok(crossterm::event::Event::Paste(text)) => UiEvent::Paste(text),
                Ok(crossterm::event::Event::Resize(cols, _)) => UiEvent::Resize(usize::from(cols)),
                Ok(_) => continue,
                Err(_) => UiEvent::InputClosed,
            };
            let closed = matches!(event, UiEvent::InputClosed);
            if keys.send(event).is_err() || closed {
                return;
            }
        }
    });
    // A newer release, at most one network check a day (ADR 0055).
    let updates = tx.clone();
    tokio::spawn(async move {
        if let Some(text) = crate::update::passive_notice().await {
            let _ = updates.send(UiEvent::Note(text));
        }
    });
    let trusted = server.config().trust == ram_policy::ProjectTrust::Trusted;
    let status_line =
        status_line::command(&workspace, home.as_deref(), trusted).map(|command| StatusLine {
            command,
            cwd: workspace.clone(),
        });
    let mut ui = Ui::new(std::io::stdout(), color, cols, info)
        .with_commands(offered)
        .with_history(
            root.join("chat_history.jsonl"),
            workspace.display().to_string(),
        );
    ui.start();
    if args.resume {
        show_last(&mut ui, &server.config().root, &session_id);
    }
    let first = args
        .prompt
        .clone()
        .filter(|prompt| !prompt.trim().is_empty());
    let session_id = run_loop(
        server.clone(),
        session_id,
        &mut ui,
        tx,
        rx,
        first,
        Extras {
            status_line,
            display: display::MessageDisplay::discover(&workspace, home.as_deref(), trusted),
        },
    )
    .await;
    ui.finish();
    drop(guard);
    let _ = server
        .handle(
            "session/end",
            Some(json!({"session_id": session_id})),
            &NullNotifier,
        )
        .await;
    server.shutdown().await;
    eprintln!("Resume this session: ramharness chat --resume --session-id {session_id}");
    Ok(())
}

#[cfg(test)]
mod tests;
