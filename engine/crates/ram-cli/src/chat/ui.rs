//! The terminal UI's core: it takes keys, server events and questions, and
//! writes the conversation inline, redrawing only a small live area at the
//! bottom (Design.md). It never touches the real terminal, so tests drive
//! it with synthetic keys and read what it wrote.

use std::collections::BTreeMap;
use std::collections::HashMap;
use std::collections::VecDeque;
use std::io::Write;
use std::path::PathBuf;
use std::time::Instant;

use crossterm::event::KeyCode;
use crossterm::event::KeyEvent;
use crossterm::event::KeyEventKind;
use crossterm::event::KeyModifiers;
use serde_json::Value;
use serde_json::json;
use tokio::sync::oneshot;

use super::editor::Editor;
use super::pick::Offers;
use super::pick::Pick;
use super::style::ACCENT;
use super::style::BOLD;
use super::style::BORDER;
use super::style::BORDER_RUN;
use super::style::CYAN;
use super::style::DIM;
use super::style::GREEN;
use super::style::Markdown;
use super::style::RED;
use super::style::SELECTED;
use super::style::WELCOME;
use super::style::YELLOW;
use super::style::box_bottom;
use super::style::box_top;
use super::style::diff_preview;
use super::style::meter;
use super::style::paint;
use super::style::plain;
use super::style::rows;
use super::style::truncate;
use super::style::width;
use super::style::wrap;

/// What the UI asks its controller to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// A prompt, with the images it names (`data:` URLs, in order).
    Prompt(String, Vec<String>),
    /// Read the clipboard's image (Alt+V or Ctrl+V).
    PasteImage,
    Cancel,
    /// Show what changed since the last commit (`/diff`).
    Diff,
    Exit,
    Clear,
    Model(String),
    Mode(String),
    /// All the model settings, by name; an absent one is its default.
    Settings(serde_json::Map<String, serde_json::Value>),
    Plan(bool),
    /// Add a folder to the session (`/add-dir`).
    AddDir(String),
    /// Write the conversation's text to `path` (relative to the workspace;
    /// empty for a name the controller picks).
    Export {
        path: String,
        text: String,
    },
    /// Show a teammate's activity as it happens (`name`, `session_id`), or
    /// stop (ADR 0046).
    View(Option<(String, String)>),
    /// A message from the user to one teammate.
    TeamMessage {
        to: String,
        text: String,
    },
    /// Words for the running turn (`session/steer`, ADR 0049).
    Steer(String),
    /// Go on with an earlier session, named by the start of its id; empty
    /// lists the latest.
    Resume(String),
    /// Ask something on the side (`/btw`): the session never hears of it.
    Aside(String),
    /// Show what the agent remembers about this project (`/memory`).
    Memory,
    /// Undo the last turn's file changes, or only say what that would do.
    Rewind {
        apply: bool,
    },
    /// Show what one of ramharness's own subcommands prints (`/mcp`).
    Own(Vec<String>),
    /// Run a command the user typed (`!git status`), outside the sandbox as
    /// in their own shell. `tell`: the model sees it with the next prompt.
    Shell {
        command: String,
        tell: bool,
    },
    /// Put text on the clipboard.
    Copy(String),
}

/// One teammate, as the team line shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mate {
    pub name: String,
    pub session_id: String,
    pub working: bool,
}

/// A question from the engine, with where its answer goes.
pub enum Ask {
    Approval {
        tool: String,
        summary: String,
        reason: String,
        /// What the model says the call is for; may be empty.
        purpose: String,
        reply: oneshot::Sender<bool>,
    },
    Questions {
        list: Vec<Value>,
        index: usize,
        answers: serde_json::Map<String, Value>,
        reply: oneshot::Sender<Option<Value>>,
    },
}

/// What the status line and `/status` show.
#[derive(Debug, Clone, Default)]
pub struct Info {
    pub session: String,
    pub workspace: String,
    pub model: String,
    pub mode: String,
    pub plan: bool,
    /// The model settings that are set, by name.
    pub settings: serde_json::Map<String, serde_json::Value>,
}

impl Info {
    /// `effort: high · top_p: 0.9`.
    pub fn settings_text(&self) -> String {
        if self.settings.is_empty() {
            return "every setting is the model's own default".to_string();
        }
        let shown = self.settings.iter().map(|(name, value)| {
            let value = value.as_str().map_or(value.to_string(), str::to_string);
            format!("{name}: {value}")
        });
        shown.collect::<Vec<_>>().join(" · ")
    }
}

const COMMANDS: &[(&str, &str)] = &[
    ("/help", "keys and commands"),
    ("/exit", "leave"),
    ("/quit", "leave"),
    ("/clear", "start a new session"),
    ("/model", "show or switch the model: /model provider:model"),
    (
        "/effort",
        "how long the model thinks: /effort off, low, medium, high, xhigh, max or auto",
    ),
    (
        "/temperature",
        "how varied the replies are: /temperature 0 to 2, or auto",
    ),
    (
        "/set",
        "any setting the model takes: /set lists them, /set top_p 0.9, /set top_p auto",
    ),
    ("/mode", "show or set the permission mode"),
    ("/plan", "toggle plan mode"),
    ("/cost", "tokens used, by model"),
    ("/context", "the context size at the last step"),
    ("/status", "session, workspace, model and mode"),
    ("/export", "save the conversation as text: /export [file]"),
    ("/copy", "copy the last reply"),
    (
        "/diff",
        "what changed in the repository since the last commit",
    ),
    (
        "/rewind",
        "undo the last turn's file changes: shows the plan, then /rewind yes",
    ),
    (
        "/resume",
        "go on with an earlier session: /resume lists them",
    ),
    (
        "/goal",
        "work until it is really done: /goal [--check \"npm test\"] [--until \"...\"] [--for 8h] <task>",
    ),
    (
        "/btw",
        "ask on the side, even during a turn; the session never sees it: /btw <question>",
    ),
    ("/memory", "what the agent remembers about this project"),
    ("/usage", "tokens and cost over all sessions"),
    ("/skills", "the skills found here"),
    ("/mcp", "the MCP servers set up here"),
    ("/agents", "the subagents found here"),
    ("/hooks", "the hooks that run here"),
    ("/plugins", "the installed plugins"),
    ("/doctor", "check the sandbox, shells and model"),
    (
        "/add-dir",
        "let the session use another folder: /add-dir <path>",
    ),
];

/// What the model is doing between its visible steps, for the working line.
fn activity(kind: &str, payload: &Value) -> Option<String> {
    if kind == ram_events::kinds::REASONING_DELTA {
        return Some("Thinking".to_string());
    }
    if kind != ram_events::kinds::TOOL_INPUT {
        return None;
    }
    let tool = payload["tool"].as_str().unwrap_or("a tool");
    let writes = [
        "write",
        "edit",
        "multi_edit",
        "apply_patch",
        "notebook_edit",
    ]
    .contains(&tool);
    let target = payload["target"].as_str();
    Some(if writes {
        let size = payload["bytes"].as_u64().unwrap_or(0) / 1024;
        let size = if size > 0 {
            format!(" ({size} KB)")
        } else {
            String::new()
        };
        format!(
            "Writing {}{size}",
            truncate(target.unwrap_or("a change"), 40)
        )
    } else {
        format!("Preparing {}", tool.replace('_', " "))
    })
}

/// A calm pixel spinner: one block walking around a 2x2 square.
/// The most rows of a command shown above its approval keys.
const ASK_ROWS: usize = 12;

/// `line` with its control characters made visible, so that nothing in a
/// command can move the cursor or hide a part of it from who approves it.
fn shown_plainly(line: &str) -> String {
    line.replace('\t', "  ")
        .chars()
        .map(|c| if c.is_control() { '¿' } else { c })
        .collect()
}

const SPINNER: &[&str] = &["▖", "▘", "▝", "▗"];

enum Phase {
    Idle,
    Running { since: Instant },
}

pub struct Ui<W: Write> {
    out: W,
    color: bool,
    cols: usize,
    editor: Editor,
    phase: Phase,
    asks: VecDeque<Ask>,
    /// The streamed text not yet ended by a newline.
    partial: String,
    /// Whether the current message has printed its first line.
    message_started: bool,
    markdown: Markdown,
    /// Item ids and their type (`message`, `reasoning`).
    items: HashMap<String, String>,
    /// Rows the live area takes, and the row the cursor is on within it.
    live_rows: usize,
    live_cursor_row: usize,
    /// A one-line hint under the editor ("press Ctrl+C again to exit").
    notice: Option<String>,
    ctrl_c_armed: bool,
    frame: usize,
    pub info: Info,
    usage: BTreeMap<String, (u64, u64)>,
    context: u64,
    /// What to offer while the user types.
    pub offers: Offers,
    /// Ctrl+R: the editor's text looks for an earlier prompt.
    searching: bool,
    /// Prompts typed while a turn ran, sent one by one when it ends.
    queued: VecDeque<String>,
    /// What the model is doing until its next visible step ("Thinking",
    /// "Writing page.html (4 KB)").
    activity: Option<String>,
    /// What was typed before questions took the editor, put back after.
    stashed: Option<String>,
    /// The last whole reply, for `/copy`.
    last_reply: String,
    /// Commands the user ran with `!`, with their output, for the next prompt.
    ran: Vec<String>,
    /// The conversation as plain text, for `/export`.
    transcript: Vec<String>,
    /// The `statusLine` command's last output.
    custom_status: Option<String>,
    /// Where typed entries are kept across sessions, and the workspace key.
    history_file: Option<(PathBuf, String)>,
    /// Pasted images by number, until a prompt naming `[Image #N]` is sent.
    images: BTreeMap<usize, String>,
    /// The number the next pasted image gets.
    next_image: usize,
    /// The lead's teammates, when it has a team.
    team: Vec<Mate>,
    /// The teammate being viewed: its activity is shown and typing goes to
    /// it.
    focus: Option<String>,
    /// Highlighted row in the live `/` command popup.
    palette_index: usize,
    /// Tools still running. They are drawn in the live area and printed as
    /// one block when they end, so each result stays under its own call.
    pending: Vec<Pending>,
    /// The turn being shown that this UI did not start (a scheduled prompt).
    background: Option<String>,
    /// Why the last reply was cut short (`finish_reason` `length` or
    /// `repetition`), shown when the turn ends.
    cut_short: Option<String>,
}

struct Pending {
    call_id: String,
    tool: String,
    args: Value,
}

impl<W: Write> Ui<W> {
    pub fn new(out: W, color: bool, cols: usize, info: Info) -> Self {
        Self {
            out,
            color,
            cols: cols.max(20),
            editor: Editor::default(),
            phase: Phase::Idle,
            asks: VecDeque::new(),
            partial: String::new(),
            message_started: false,
            markdown: Markdown::default(),
            items: HashMap::new(),
            live_rows: 0,
            live_cursor_row: 0,
            notice: None,
            ctrl_c_armed: false,
            frame: 0,
            info,
            usage: BTreeMap::new(),
            context: 0,
            offers: Offers::default(),
            searching: false,
            queued: VecDeque::new(),
            activity: None,
            stashed: None,
            last_reply: String::new(),
            ran: Vec::new(),
            transcript: Vec::new(),
            custom_status: None,
            history_file: None,
            images: BTreeMap::new(),
            next_image: 1,
            team: Vec::new(),
            focus: None,
            palette_index: 0,
            pending: Vec::new(),
            background: None,
            cut_short: None,
        }
    }

    /// Updates the teammates the team line shows.
    pub fn set_team(&mut self, team: Vec<Mate>) {
        if team == self.team {
            return;
        }
        self.team = team;
        if let Some(name) = &self.focus
            && !self.team.iter().any(|mate| &mate.name == name)
        {
            self.focus = None;
        }
        self.redraw();
    }

    /// The teammate being viewed.
    pub fn focus(&self) -> Option<&str> {
        self.focus.as_deref()
    }

    /// Moves the view to the next teammate (`step` 1) or the previous one
    /// (`-1`); past the last one it returns to the lead.
    fn cycle_focus(&mut self, step: isize) -> Vec<Action> {
        let places = self.team.len() as isize + 1;
        let at = self
            .focus
            .as_ref()
            .and_then(|name| self.team.iter().position(|mate| &mate.name == name))
            .map_or(0, |index| index as isize + 1);
        let next = (at + step).rem_euclid(places);
        if next == 0 {
            self.focus = None;
            let line = paint(self.color, DIM, "  ── back to the lead ──");
            self.commit(&[line]);
            return vec![Action::View(None)];
        }
        let mate = self.team[(next - 1) as usize].clone();
        self.focus = Some(mate.name.clone());
        let line = paint(
            self.color,
            CYAN,
            &format!(
                "  ── viewing {0}: what you type goes to {0} · shift+↓/↑ to switch ──",
                mate.name
            ),
        );
        self.commit(&[line]);
        vec![Action::View(Some((mate.name, mate.session_id)))]
    }

    fn team_line(&self) -> Option<String> {
        if self.team.is_empty() {
            return None;
        }
        let c = self.color;
        let mut parts = vec![if self.focus.is_none() {
            paint(c, BOLD, "▸lead")
        } else {
            "lead".to_string()
        }];
        for mate in &self.team {
            let dot = if mate.working {
                paint(c, GREEN, "●")
            } else {
                paint(c, DIM, "○")
            };
            let name = if self.focus.as_deref() == Some(mate.name.as_str()) {
                paint(c, BOLD, &format!("▸{}", mate.name))
            } else {
                mate.name.clone()
            };
            parts.push(format!("{name} {dot}"));
        }
        Some(format!(
            "  {} {}  {}",
            paint(c, DIM, "team:"),
            parts.join("  "),
            paint(c, DIM, "shift+↓ view")
        ))
    }

    /// Shows one event of the viewed teammate's session, under its name.
    pub fn mate_event(&mut self, name: &str, event: &Value) {
        let c = self.color;
        let payload = &event["payload"];
        let lead = paint(c, CYAN, &format!("{name} │"));
        let room = self.cols.saturating_sub(width(name) + 4);
        let mut lines = Vec::new();
        match event["kind"].as_str().unwrap_or_default() {
            ram_events::kinds::TURN_STARTED => {
                let prompt = payload["prompt"].as_str().unwrap_or_default();
                let first = prompt.lines().next().unwrap_or_default();
                lines.push(format!(
                    "{lead} ▶ {}",
                    truncate(first, room.saturating_sub(2))
                ));
            }
            ram_events::kinds::MODEL_CALL => {
                let text = payload["text"].as_str().unwrap_or_default();
                let shown: Vec<&str> = text
                    .lines()
                    .filter(|line| !line.trim().is_empty())
                    .collect();
                for line in shown.iter().take(8) {
                    lines.push(format!("{lead} {}", truncate(line, room)));
                }
                if shown.len() > 8 {
                    lines.push(format!("{lead} {}", paint(c, DIM, "…")));
                }
            }
            ram_events::kinds::TOOL_STARTED => {
                let tool = payload["tool"].as_str().unwrap_or("tool");
                let dot = paint(c, ACCENT, "●");
                let line = tool_line(
                    c,
                    &dot,
                    tool,
                    &payload["arguments"],
                    &self.info.workspace,
                    room,
                );
                lines.push(format!("{lead} {line}"));
            }
            ram_events::kinds::TOOL_COMPLETED => {
                let line = result_line(payload["output"].as_str().unwrap_or(""), room);
                lines.push(format!("{lead}{}", paint(c, DIM, &line)));
            }
            kind @ (ram_events::kinds::TOOL_FAILED | ram_events::kinds::TOOL_DENIED) => {
                let output = payload["output"].as_str().unwrap_or("");
                let first = output.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
                let status = kind.trim_start_matches("tool.");
                let line = truncate(&format!("  └  {status}: {first}"), room);
                lines.push(format!("{lead}{}", paint(c, RED, &line)));
            }
            ram_events::kinds::TURN_COMPLETED => {
                lines.push(format!("{lead} {}", paint(c, DIM, "✓ done; idle")));
            }
            ram_events::kinds::TURN_CANCELLED | ram_events::kinds::TURN_INTERRUPTED => {
                lines.push(format!("{lead} {}", paint(c, RED, "✗ stopped")));
            }
            _ => {}
        }
        if !lines.is_empty() {
            self.end_message();
            self.commit(&lines);
        }
    }

    /// Loads the history typed earlier in this workspace, and keeps what
    /// is typed from now on in `file`.
    pub fn with_history(mut self, file: PathBuf, workspace: String) -> Self {
        self.editor
            .set_history(super::history::load(&file, &workspace));
        self.history_file = Some((file, workspace));
        self
    }

    /// Replaces the status line (the `statusLine` command's output).
    pub fn set_status(&mut self, status: Option<String>) {
        self.custom_status = status;
        self.redraw();
    }

    fn remember(&self, text: &str) {
        if let Some((file, workspace)) = &self.history_file {
            super::history::append(file, workspace, text);
        }
    }

    /// Commands to offer besides the UI's own: `/name` and what it does.
    pub fn with_commands(mut self, commands: Vec<(String, String)>) -> Self {
        self.offers.commands = commands;
        self
    }

    #[cfg(test)]
    pub fn into_inner(self) -> W {
        self.out
    }

    /// The context size at the last model step.
    pub fn context_tokens(&self) -> u64 {
        self.context
    }

    /// Calls and tokens by model.
    pub fn usage_json(&self) -> Value {
        let mut out = serde_json::Map::new();
        for (model, (calls, total)) in &self.usage {
            out.insert(
                model.clone(),
                json!({"calls": calls, "total_tokens": total}),
            );
        }
        Value::Object(out)
    }

    pub fn running(&self) -> bool {
        matches!(self.phase, Phase::Running { .. })
    }

    // ---- drawing ----

    fn write(&mut self, text: &str) {
        let _ = self.out.write_all(text.as_bytes());
    }

    fn flush(&mut self) {
        let _ = self.out.flush();
    }

    /// Erases the live area, leaving the cursor where it started.
    fn clear_live(&mut self) {
        if self.live_rows == 0 {
            return;
        }
        if self.live_cursor_row > 0 {
            self.write(&format!("\x1b[{}A", self.live_cursor_row));
        }
        // Shown again after a box that takes one key, where it is hidden.
        self.write("\r\x1b[J\x1b[?25h");
        self.live_rows = 0;
        self.live_cursor_row = 0;
    }

    /// The live area's lines, and the cursor's (line, column) when it
    /// belongs in the editor.
    fn live_lines(&self) -> (Vec<String>, Option<(usize, usize)>) {
        let c = self.color;
        let mut lines = Vec::new();
        if let Some(ask) = self.asks.front() {
            match ask {
                Ask::Approval {
                    tool,
                    summary,
                    reason,
                    purpose,
                    ..
                } => {
                    let inner = self.cols.saturating_sub(4);
                    let title = if matches!(tool.as_str(), "pwsh" | "bash" | "shell" | "powershell")
                    {
                        "Run this command?".to_string()
                    } else if tool == "web_fetch" {
                        "Read this site in this chat?".to_string()
                    } else {
                        format!("Allow {}?", tool_label(tool).to_lowercase())
                    };
                    lines.push(box_top(c, YELLOW, self.cols, &title));
                    let bar = paint(c, YELLOW, "│");
                    if !purpose.is_empty() {
                        lines.push(format!(
                            "{bar} {}",
                            truncate(&shown_plainly(purpose), inner)
                        ));
                    }
                    // Whoever allows it must see all of it, or how much is not shown.
                    let whole: Vec<String> = summary
                        .lines()
                        .flat_map(|line| wrap(&shown_plainly(line), inner))
                        .collect();
                    lines.extend(
                        whole
                            .iter()
                            .take(ASK_ROWS)
                            .map(|row| format!("{bar} {row}")),
                    );
                    if whole.len() > ASK_ROWS {
                        let more = format!("… {} more lines not shown", whole.len() - ASK_ROWS);
                        lines.push(format!("{bar} {}", paint(c, YELLOW, &more)));
                    }
                    if !reason.is_empty() {
                        lines.push(format!(
                            "{} {}",
                            paint(c, YELLOW, "│"),
                            paint(c, DIM, &truncate(reason, inner))
                        ));
                    }
                    lines.push(format!(
                        "{} {} allow   {} deny   {} cancel",
                        paint(c, YELLOW, "│"),
                        paint(c, GREEN, "y"),
                        paint(c, RED, "n"),
                        paint(c, DIM, "esc")
                    ));
                    lines.push(box_bottom(c, YELLOW, self.cols, ""));
                    return (lines, None);
                }
                Ask::Questions { list, index, .. } => {
                    let question = &list[*index];
                    let multi = question["multiSelect"].as_bool().unwrap_or(false);
                    lines.push(format!(
                        "{} {}",
                        paint(c, YELLOW, "?"),
                        question["question"].as_str().unwrap_or("")
                    ));
                    for (n, option) in question["options"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .enumerate()
                    {
                        let label = option["label"].as_str().unwrap_or("");
                        let description = option["description"].as_str().unwrap_or("");
                        let line = if description.is_empty() {
                            format!("  {}. {label}", n + 1)
                        } else {
                            format!("  {}. {label} — {description}", n + 1)
                        };
                        lines.push(truncate(&line, self.cols - 1));
                    }
                    let hint = if multi {
                        "  numbers (1,3) pick options, or type an answer · esc to cancel"
                    } else {
                        "  a number picks an option, or type an answer · esc to cancel"
                    };
                    lines.push(paint(c, DIM, hint));
                    let (row, col) = self.editor_lines(&mut lines);
                    return (lines, Some((row, col)));
                }
            }
        }
        let team = self.team_line();
        match self.phase {
            Phase::Running { since } => {
                if !self.partial.is_empty() {
                    let lead = if self.message_started { "  " } else { "● " };
                    let mut md = Markdown::default();
                    md.in_fence_from(&self.markdown);
                    lines.push(format!("{lead}{}", md.line(c, &self.partial)));
                }
                let spin = SPINNER[self.frame % SPINNER.len()];
                for call in &self.pending {
                    let dot = paint(c, BORDER_RUN, spin);
                    lines.push(tool_line(
                        c,
                        &dot,
                        &call.tool,
                        &call.args,
                        &self.info.workspace,
                        self.cols,
                    ));
                }
                let seconds = since.elapsed().as_secs();
                let doing = self.activity.as_deref().unwrap_or("Working");
                lines.push(format!(
                    "{} {}",
                    paint(c, ACCENT, spin),
                    paint(
                        c,
                        DIM,
                        &format!("{doing} {seconds}s · enter to steer · esc to stop")
                    )
                ));
                for prompt in &self.queued {
                    let first = prompt.lines().next().unwrap_or("");
                    let line = truncate(&format!("  queued: {first}"), self.cols - 1);
                    lines.push(paint(c, DIM, &line));
                }
                lines.extend(team);
                let (row, col) = self.editor_lines(&mut lines);
                (lines, Some((row, col)))
            }
            Phase::Idle => {
                lines.extend(team);
                let (row, col) = self.editor_lines(&mut lines);
                let picks = self.picks();
                if self.searching {
                    let hint = if picks.is_empty() {
                        "  no earlier prompt has this · esc to stop looking"
                    } else {
                        "  earlier prompts · type to search · enter takes one"
                    };
                    lines.push(paint(c, DIM, hint));
                }
                if !picks.is_empty() {
                    let sel = self.palette_index.min(picks.len() - 1);
                    let start = sel.saturating_sub(5);
                    let shown = picks.iter().enumerate().skip(start).take(6);
                    let wide = shown.clone().map(|(_, pick)| width(&pick.label)).max();
                    let wide = wide.unwrap_or_default().min(24);
                    for (idx, pick) in shown {
                        let gap = " ".repeat(wide.saturating_sub(width(&pick.label)) + 2);
                        let text = format!("  {}{gap}{}", pick.label, pick.detail);
                        let text = truncate(&text, self.cols - 1);
                        let style = if idx == sel { SELECTED } else { DIM };
                        lines.push(paint(c, style, &text));
                    }
                } else if self.searching {
                } else if let Some(notice) = &self.notice {
                    lines.push(paint(c, YELLOW, &format!("  {notice}")));
                } else {
                    lines.push(paint(c, DIM, &format!("  {}", self.status())));
                }
                (lines, Some((row, col)))
            }
        }
    }

    /// What is offered for the text in the editor.
    fn picks(&self) -> Vec<Pick> {
        if !self.asks.is_empty() || self.running() || !self.editor.at_end() {
            return Vec::new();
        }
        let text = self.editor.text();
        if self.searching {
            return super::pick::earlier(self.editor.history(), text);
        }
        self.offers.picks(text, COMMANDS)
    }

    /// Puts the chosen offer in the editor; the text to send, if it is sent.
    fn take_pick(&mut self, picks: &[Pick]) -> Option<String> {
        let pick = picks.get(self.palette_index.min(picks.len().saturating_sub(1)))?;
        self.palette_index = 0;
        self.searching = false;
        self.editor.set(&pick.text);
        pick.send.then(|| self.editor.take())
    }

    /// Offers `sessions` for `/resume`: ids and how to show them.
    pub fn offer_sessions(&mut self, sessions: Vec<(String, String)>) {
        if sessions.is_empty() {
            self.note("there is no earlier session to go on with");
            return;
        }
        self.offers.sessions = sessions;
        self.palette_index = 0;
        self.editor.set("/resume ");
        self.redraw();
    }

    /// Adds the rules around the editor and the text in it, and returns
    /// the cursor's row and column.
    fn editor_lines(&self, lines: &mut Vec<String>) -> (usize, usize) {
        let c = self.color;
        let rule_color = if self.info.plan {
            ACCENT
        } else if self.running() {
            BORDER_RUN
        } else {
            BORDER
        };
        lines.push(paint(c, rule_color, &"─".repeat(self.cols)));
        let first = lines.len();
        let first_lead = match &self.focus {
            Some(name) => format!("{name}> "),
            None => "❯ ".to_string(),
        };
        let indent = " ".repeat(width(&first_lead));
        let lead_color = if self.info.plan { ACCENT } else { BOLD };
        for (n, line) in self.editor.text().split('\n').enumerate() {
            let lead = if n == 0 { &first_lead } else { &indent };
            lines.push(format!("{}{line}", paint(c, lead_color, lead)));
        }
        lines.push(paint(c, rule_color, &"─".repeat(self.cols)));
        let (row, col) = self.editor.cursor_position();
        let line = self.editor.text().split('\n').nth(row).unwrap_or("");
        let col_width: usize = width(&line.chars().take(col).collect::<String>());
        let lead_width = if row == 0 {
            width(&first_lead)
        } else {
            indent.len()
        };
        (first + row, lead_width + col_width)
    }

    fn status(&self) -> String {
        if let Some(custom) = &self.custom_status {
            return truncate(custom, self.cols.saturating_sub(3));
        }
        let mut parts = vec![
            if self.info.model.is_empty() {
                "model ?".to_string()
            } else {
                short_model(&self.info.model)
            },
            mode_label(&self.info.mode).to_string(),
        ];
        if self.info.plan {
            parts.push("plan mode (shift+tab)".to_string());
        }
        if self.context > 0 {
            let bar = meter(self.context, 128_000, 6);
            parts.push(format!("ctx {} {bar}", tokens(self.context)));
        }
        let total: u64 = self.usage.values().map(|(_, t)| t).sum();
        if total > 0 {
            parts.push(format!("{} tokens", tokens(total)));
        }
        parts.push("/help".to_string());
        truncate(&parts.join(" · "), self.cols.saturating_sub(3))
    }

    /// Draws the live area at the cursor (which is at the start of a row).
    fn draw_live(&mut self) {
        let (lines, cursor) = self.live_lines();
        let cols = self.cols;
        let mut physical = Vec::with_capacity(lines.len());
        for line in &lines {
            physical.push(rows(line, cols));
        }
        let total: usize = physical.iter().sum();
        let text = lines.join("\r\n");
        self.write(&text);
        // The cursor is now at the end of the last row.
        let mut at_row = total - 1;
        if let Some((line, col)) = cursor {
            let before: usize = physical[..line].iter().sum();
            let row = before + col / cols;
            let column = col % cols;
            if at_row > row {
                self.write(&format!("\x1b[{}A", at_row - row));
            }
            // `ESC[0C` moves one column in many terminals: column 0 is `\r` alone.
            if column > 0 {
                self.write(&format!("\r\x1b[{column}C"));
            } else {
                self.write("\r");
            }
            at_row = row;
        } else {
            self.write("\x1b[?25l");
        }
        self.live_rows = total;
        self.live_cursor_row = at_row;
        self.flush();
    }

    fn redraw(&mut self) {
        self.clear_live();
        self.draw_live();
    }

    /// Writes finished lines to the scrollback, above the live area.
    fn commit(&mut self, lines: &[String]) {
        self.transcript.extend(lines.iter().map(|line| plain(line)));
        self.clear_live();
        for line in lines {
            // Raw mode: a bare newline would keep the column.
            self.write(&line.replace('\n', "\r\n"));
            self.write("\r\n");
        }
        self.draw_live();
    }

    /// What the person said, broken at spaces, with the lines after the first
    /// under its text.
    fn said(&self, text: &str) -> String {
        let room = self.cols.saturating_sub(3);
        let lines: Vec<String> = text.split('\n').flat_map(|line| wrap(line, room)).collect();
        paint(self.color, BOLD, &lines.join("\n  "))
    }

    /// Takes over the mode a `session/mode` answer or broadcast states.
    pub fn set_mode(&mut self, mode: &Value) {
        self.info.plan = mode["plan"].as_bool().unwrap_or(false);
        self.info.mode = mode["permission_mode"]
            .as_str()
            .unwrap_or_default()
            .to_string();
    }

    /// Shows text from the controller (a command's answer, an error).
    pub fn note(&mut self, text: &str) {
        let room = self.cols.saturating_sub(3);
        let lines: Vec<String> = text
            .lines()
            .flat_map(|line| wrap(line, room))
            .map(|line| paint(self.color, DIM, &format!("  {line}")))
            .collect();
        self.commit(&lines);
    }

    pub fn error(&mut self, text: &str) {
        let room = self.cols.saturating_sub(5);
        let lines: Vec<String> = text.lines().flat_map(|line| wrap(line, room)).collect();
        let text = lines.join("\n    ");
        self.commit(&[paint(self.color, RED, &format!("  ✗ {text}"))]);
    }

    /// The welcome block: name, model and mode, and the folder.
    pub fn start(&mut self) {
        let c = self.color;
        let inner = self.cols.saturating_sub(6);
        let bar = |row: usize| paint(c, WELCOME[row], "▌");
        let model = if self.info.model.is_empty() {
            "default model".to_string()
        } else {
            short_model(&self.info.model)
        };
        let lines = vec![
            String::new(),
            format!(
                " {} {} {}",
                bar(0),
                paint(c, ACCENT, "ramharness"),
                paint(c, DIM, env!("CARGO_PKG_VERSION"))
            ),
            format!(
                " {} {}",
                bar(1),
                truncate(&format!("{model} · {}", mode_label(&self.info.mode)), inner)
            ),
            format!(
                " {} {}",
                bar(2),
                paint(c, DIM, &short_path(&self.info.workspace, inner))
            ),
            String::new(),
            paint(
                c,
                DIM,
                &truncate(
                    "  enter send · shift+tab plan · / commands · @ files · esc stop · ctrl+d exit",
                    self.cols.saturating_sub(1),
                ),
            ),
            String::new(),
        ];
        self.commit(&lines);
    }

    pub fn resize(&mut self, cols: usize) {
        self.cols = cols.max(20);
        self.redraw();
    }

    pub fn tick(&mut self) {
        if self.running() && self.asks.is_empty() {
            self.frame += 1;
            self.redraw();
        }
    }

    // ---- input ----

    pub fn paste(&mut self, text: &str) {
        self.editor.insert_str(text);
        self.redraw();
    }

    /// Adds a pasted image: `[Image #N]` goes in the editor, and the image
    /// is sent with the prompt that still names it.
    pub fn attach_image(&mut self, data_url: String) {
        let number = self.next_image;
        self.next_image += 1;
        self.images.insert(number, data_url);
        self.editor.insert_str(&format!("[Image #{number}] "));
        self.redraw();
    }

    /// The images `text` names, in the order named, with the names
    /// renumbered from 1 so they match what the engine attaches. Each image
    /// is sent once; one no prompt names stays until one does.
    fn take_images(&mut self, text: &str) -> (String, Vec<String>) {
        let mut out = String::with_capacity(text.len());
        let mut images = Vec::new();
        let mut rest = text;
        while let Some(start) = rest.find("[Image #") {
            out.push_str(&rest[..start]);
            let after = &rest[start + "[Image #".len()..];
            let digits = after.chars().take_while(char::is_ascii_digit).count();
            let number = after[..digits].parse::<usize>().ok();
            match number {
                Some(number) if after[digits..].starts_with(']') => {
                    if let Some(url) = self.images.remove(&number) {
                        images.push(url);
                        out.push_str(&format!("[Image #{}]", images.len()));
                    } else {
                        out.push_str(&rest[start..start + "[Image #".len() + digits + 1]);
                    }
                    rest = &after[digits + 1..];
                }
                _ => {
                    out.push_str("[Image #");
                    rest = after;
                }
            }
        }
        out.push_str(rest);
        (out, images)
    }

    pub fn key(&mut self, key: KeyEvent) -> Vec<Action> {
        if key.kind == KeyEventKind::Release {
            return Vec::new();
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl_c_or(key, ctrl) && !self.asks.is_empty() {
            return self.answer_escape();
        }
        if !self.asks.is_empty() {
            return self.ask_key(key, ctrl);
        }
        if self.running() {
            // Typing goes on while a turn runs; Enter queues the prompt.
            let plain_enter = key.code == KeyCode::Enter
                && !key
                    .modifiers
                    .intersects(KeyModifiers::SHIFT | KeyModifiers::ALT)
                && !self.editor.text().ends_with('\\');
            match key.code {
                KeyCode::Esc => {
                    self.unqueue();
                    return vec![Action::Cancel];
                }
                KeyCode::Char('c') if ctrl => {
                    self.unqueue();
                    return vec![Action::Cancel];
                }
                KeyCode::Char('d') if ctrl => return Vec::new(),
                KeyCode::Enter if plain_enter && self.focus.is_some() => {
                    let text = self.editor.take();
                    self.remember(&text);
                    let actions = self.submit(text);
                    self.redraw();
                    return actions;
                }
                KeyCode::Enter if plain_enter => {
                    let text = self.editor.take();
                    let mut actions = Vec::new();
                    if !text.trim().is_empty() {
                        self.remember(&text);
                        if text.trim_start().starts_with('/') {
                            // Commands wait for the turn to end.
                            self.queued.push_back(text);
                        } else {
                            // Words go to the running turn (ADR 0049).
                            let line = paint(
                                self.color,
                                DIM,
                                &format!("  ↳ {}", text.trim().replace('\n', "\n    ")),
                            );
                            self.end_message();
                            self.commit(&[line]);
                            actions.push(Action::Steer(text.trim().to_string()));
                        }
                    }
                    self.redraw();
                    return actions;
                }
                _ => {}
            }
        }
        if !(key.code == KeyCode::Char('c') && ctrl) {
            self.ctrl_c_armed = false;
            self.notice = None;
        }
        let mut actions = Vec::new();
        match key.code {
            KeyCode::Enter
                if key
                    .modifiers
                    .intersects(KeyModifiers::SHIFT | KeyModifiers::ALT) =>
            {
                self.editor.insert('\n');
            }
            KeyCode::Char('j') if ctrl => self.editor.insert('\n'),
            KeyCode::Char('v' | 'V') if ctrl || key.modifiers.contains(KeyModifiers::ALT) => {
                actions.push(Action::PasteImage);
            }
            KeyCode::Enter => {
                if self.editor.text().ends_with('\\') {
                    self.editor.backspace();
                    self.editor.insert('\n');
                } else {
                    let picks = self.picks();
                    let whole = self.editor.text().trim();
                    let exact = !self.searching && picks.iter().any(|pick| pick.label == whole);
                    let send = if exact || picks.is_empty() {
                        self.palette_index = 0;
                        self.searching = false;
                        Some(self.editor.take())
                    } else {
                        self.take_pick(&picks)
                    };
                    if let Some(text) = send {
                        self.remember(&text);
                        actions = self.submit(text);
                    }
                }
            }
            KeyCode::Char('c') if ctrl => {
                if !self.editor.is_empty() {
                    self.editor.clear();
                } else if self.ctrl_c_armed {
                    actions.push(Action::Exit);
                } else {
                    self.ctrl_c_armed = true;
                    self.notice = Some("press ctrl+c again to exit".to_string());
                }
            }
            KeyCode::Char('d') if ctrl => {
                if self.editor.is_empty() {
                    actions.push(Action::Exit);
                } else {
                    self.editor.delete();
                }
            }
            KeyCode::Char('r') if ctrl => {
                self.searching = !self.searching;
                self.palette_index = 0;
            }
            KeyCode::Char('a') if ctrl => self.editor.home(),
            KeyCode::Char('e') if ctrl => self.editor.end(),
            KeyCode::Char('u') if ctrl => self.editor.kill_to_line_start(),
            KeyCode::Char('w') if ctrl => self.editor.delete_word_back(),
            KeyCode::Char(c) if !ctrl => {
                self.editor.insert(c);
                self.palette_index = 0;
            }
            KeyCode::Backspace => {
                self.editor.backspace();
                self.palette_index = 0;
            }
            KeyCode::Delete => self.editor.delete(),
            KeyCode::Left => self.editor.left(),
            KeyCode::Right => self.editor.right(),
            KeyCode::Home => self.editor.home(),
            KeyCode::End => self.editor.end(),
            KeyCode::Down
                if key.modifiers.contains(KeyModifiers::SHIFT) && !self.team.is_empty() =>
            {
                actions = self.cycle_focus(1);
            }
            KeyCode::Up if key.modifiers.contains(KeyModifiers::SHIFT) && !self.team.is_empty() => {
                actions = self.cycle_focus(-1);
            }
            KeyCode::Up => {
                if !self.picks().is_empty() {
                    self.palette_index = self.palette_index.saturating_sub(1);
                } else {
                    self.editor.up();
                }
            }
            KeyCode::Down => {
                let matches = self.picks();
                if !matches.is_empty() {
                    self.palette_index = (self.palette_index + 1).min(matches.len() - 1);
                } else {
                    self.editor.down();
                }
            }
            KeyCode::Esc if self.searching => {
                self.searching = false;
                self.palette_index = 0;
            }
            KeyCode::Esc => {
                self.editor.clear();
                self.palette_index = 0;
            }
            KeyCode::Tab => {
                let picks = self.picks();
                if let Some(text) = self.take_pick(&picks) {
                    actions = self.submit(text);
                }
            }
            KeyCode::BackTab => actions.push(Action::Plan(!self.info.plan)),
            _ => {}
        }
        self.redraw();
        actions
    }

    /// Sends `text` as if it was typed and Enter pressed.
    pub fn send(&mut self, text: String) -> Vec<Action> {
        let actions = self.submit(text);
        self.redraw();
        actions
    }

    /// `/set`: lists the settings the model's provider takes, or changes one.
    fn set(&mut self, name: &str, value: &str) -> Vec<Action> {
        use ram_agent::sampling::Kind;
        use ram_agent::sampling::SETTINGS;
        if value.is_empty() {
            let provider = self.info.model.split(':').next().unwrap_or_default();
            let lines: Vec<String> = SETTINGS
                .iter()
                .filter(|setting| {
                    setting.name == name
                        || (name.is_empty() && setting.providers.contains(&provider))
                })
                .map(|setting| {
                    let takes = match setting.kind {
                        Kind::Number { min, max, .. } => format!("{min} to {max}"),
                        Kind::Whole { min, .. } => format!("{min} or more"),
                        Kind::Choice(choices) => choices.join(", "),
                        Kind::Switch => "true, false".to_string(),
                        Kind::Texts => "text, or [\"a\", \"b\"]".to_string(),
                    };
                    format!("{}: {} ({takes})", setting.name, setting.help)
                })
                .collect();
            let set = self.info.settings_text();
            self.note(&format!(
                "{set}\n{}\n/set <name> <value>, or auto for the model's default",
                lines.join("\n")
            ));
            return Vec::new();
        }
        let mut settings = self.info.settings.clone();
        if value == "auto" {
            settings.remove(name);
        } else {
            let value = ram_agent::sampling::Sampling::typed(value);
            settings.insert(name.to_string(), value);
        }
        vec![Action::Settings(settings)]
    }

    /// Handles what was typed: a local command, or a prompt for the session.
    fn submit(&mut self, text: String) -> Vec<Action> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Vec::new();
        }
        let (command, rest) = match trimmed.split_once(char::is_whitespace) {
            Some((command, rest)) => (command, rest.trim()),
            None => (trimmed, ""),
        };
        if let Some(to) = self.focus.clone()
            && !trimmed.starts_with('/')
        {
            let echo = self.said(&format!("→ {to}: {text}"));
            self.commit(&[String::new(), echo]);
            return vec![Action::TeamMessage {
                to,
                text: trimmed.to_string(),
            }];
        }
        let echo = self.said(&format!("> {text}"));
        if let Some(command) = trimmed.strip_prefix('!').map(str::trim)
            && !command.is_empty()
        {
            self.commit(&[String::new(), echo]);
            return vec![Action::Shell {
                command: command.to_string(),
                tell: true,
            }];
        }
        let own = |args: &[&str]| vec![Action::Own(args.iter().map(ToString::to_string).collect())];
        match command {
            "/copy" if self.last_reply.is_empty() => {
                self.note("there is no reply to copy yet");
                return Vec::new();
            }
            "/copy" => return vec![Action::Copy(self.last_reply.clone())],
            "/diff" => {
                return vec![Action::Diff];
            }
            "/rewind" => {
                return vec![Action::Rewind {
                    apply: rest == "yes",
                }];
            }
            "/resume" => return vec![Action::Resume(rest.to_string())],
            "/memory" => return vec![Action::Memory],
            "/btw" if rest.is_empty() => {
                self.note("usage: /btw <question>");
                return Vec::new();
            }
            "/btw" => {
                self.commit(&[String::new(), echo]);
                return vec![Action::Aside(rest.to_string())];
            }
            "/usage" | "/skills" | "/mcp" | "/agents" | "/hooks" | "/plugins" | "/doctor" => {
                return own(&[&command[1..]]);
            }
            "/exit" | "/quit" => return vec![Action::Exit],
            "/help" => {
                let mut lines = vec![String::new()];
                // A long description goes on under itself.
                let room = self.cols.saturating_sub(14);
                let mut row = |name: &str, what: &str| {
                    let name = paint(self.color, BOLD, &format!("{name:<9}"));
                    let what = wrap(what, room).join("\n             ");
                    lines.push(format!("  {name}  {what}"));
                };
                for (name, what) in COMMANDS {
                    row(name, what);
                }
                if !self.offers.commands.is_empty() {
                    let names: Vec<_> = (self.offers.commands.iter())
                        .map(|(name, _)| name.as_str())
                        .collect();
                    row("engine", &names.join(" "));
                }
                for text in [
                    "!command runs a command yourself; the model sees it with your next message",
                    "keys: enter send · @ files · ctrl+r earlier prompts · shift+enter or ctrl+j new line · esc interrupt or clear · up/down history · tab complete · enter during a turn steers it · shift+tab plan mode · alt+v paste image · shift+↓/↑ view teammates · ctrl+d exit",
                ] {
                    let text = wrap(text, self.cols.saturating_sub(3)).join("\n  ");
                    lines.push(paint(self.color, DIM, &format!("  {text}")));
                }
                self.commit(&lines);
                return Vec::new();
            }
            "/clear" => return vec![Action::Clear],
            "/export" => {
                let text = self.transcript.join("\n") + "\n";
                return vec![Action::Export {
                    path: rest.to_string(),
                    text,
                }];
            }
            "/plan" => return vec![Action::Plan(!self.info.plan)],
            "/add-dir" if rest.is_empty() => {
                self.note("usage: /add-dir <path> (absolute, or relative to the workspace)");
                return Vec::new();
            }
            "/add-dir" => return vec![Action::AddDir(rest.to_string())],
            "/model" if rest.is_empty() => {
                let model = self.info.model.clone();
                self.note(&format!("model: {model}"));
                return Vec::new();
            }
            "/model" => return vec![Action::Model(rest.to_string())],
            "/set" | "/effort" | "/temperature" => {
                let (name, value) = match command {
                    "/set" => rest.split_once(char::is_whitespace).unwrap_or((rest, "")),
                    named => (named.trim_start_matches('/'), rest),
                };
                return self.set(name, value.trim());
            }
            "/mode" if rest.is_empty() => {
                let mode = self.info.mode.clone();
                self.note(&format!(
                    "mode: {mode}{} (read-only, workspace-write, danger-full-access, sandbox-only)",
                    if self.info.plan { ", plan" } else { "" }
                ));
                return Vec::new();
            }
            "/mode" => return vec![Action::Mode(rest.to_string())],
            "/cost" => {
                let text = if self.usage.is_empty() {
                    "no model calls yet".to_string()
                } else {
                    self.usage
                        .iter()
                        .map(|(model, (calls, total))| {
                            format!("{model}: {calls} calls, {} tokens", tokens(*total))
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                };
                self.note(&text);
                return Vec::new();
            }
            "/context" => {
                let context = self.context;
                self.note(&format!(
                    "context at the last step: {} tokens",
                    tokens(context)
                ));
                return Vec::new();
            }
            "/status" => {
                let info = self.info.clone();
                self.note(&format!(
                    "session {}\nworkspace {}\nmodel {}\nmode {}{}",
                    info.session,
                    info.workspace,
                    info.model,
                    info.mode,
                    if info.plan { ", plan" } else { "" }
                ));
                return Vec::new();
            }
            _ => {}
        }
        self.commit(&[String::new(), echo]);
        self.phase = Phase::Running {
            since: Instant::now(),
        };
        self.message_started = false;
        self.partial.clear();
        self.markdown.reset();
        let (mut text, images) = self.take_images(&text);
        for ran in self.ran.drain(..) {
            text.push_str("\n\n");
            text.push_str(&ran);
        }
        vec![Action::Prompt(text, images)]
    }

    /// Shows what a command the user ran printed, and keeps it for the next
    /// prompt when the model should know.
    pub fn ran(&mut self, command: &str, output: &str, tell: bool) {
        const SHOWN: usize = 200;
        const KEPT: usize = 8_000;
        let output = output.trim_end();
        let lines: Vec<&str> = output.lines().collect();
        if lines.is_empty() {
            self.note("(no output)");
        } else {
            self.note(&lines[..lines.len().min(SHOWN)].join("\n"));
            if lines.len() > SHOWN {
                self.note(&format!("... {} more lines", lines.len() - SHOWN));
            }
        }
        if tell {
            let kept = ram_agent::cap_bytes(output, KEPT).0;
            self.ran
                .push(format!("[I ran `{command}` myself. It printed:]\n{kept}"));
        }
    }

    // ---- questions ----

    pub fn ask(&mut self, ask: Ask) {
        if matches!(ask, Ask::Questions { .. }) && self.stashed.is_none() && !self.editor.is_empty()
        {
            self.stashed = Some(self.editor.text().to_string());
            self.editor.clear();
        }
        self.asks.push_back(ask);
        self.redraw();
    }

    fn answer_escape(&mut self) -> Vec<Action> {
        if let Some(ask) = self.asks.pop_front() {
            match ask {
                Ask::Approval { tool, reply, .. } => {
                    let _ = reply.send(false);
                    let line = paint(self.color, RED, &format!("  └ {tool}: not allowed"));
                    self.commit(&[line]);
                }
                Ask::Questions { reply, .. } => {
                    let _ = reply.send(None);
                    self.editor.clear();
                    self.unstash();
                    self.note("questions cancelled");
                }
            }
        }
        self.redraw();
        Vec::new()
    }

    fn ask_key(&mut self, key: KeyEvent, ctrl: bool) -> Vec<Action> {
        let Some(front) = self.asks.front_mut() else {
            return Vec::new();
        };
        match front {
            Ask::Approval { .. } => {
                let allowed = match key.code {
                    KeyCode::Char('y' | 'Y') => true,
                    KeyCode::Char('n' | 'N') => false,
                    _ => return Vec::new(),
                };
                if let Some(Ask::Approval { tool, reply, .. }) = self.asks.pop_front() {
                    let _ = reply.send(allowed);
                    let line = if allowed {
                        paint(self.color, GREEN, &format!("  └ {tool}: allowed"))
                    } else {
                        paint(self.color, RED, &format!("  └ {tool}: not allowed"))
                    };
                    self.commit(&[line]);
                }
            }
            Ask::Questions { .. } => match key.code {
                KeyCode::Enter => {
                    let text = self.editor.text().trim().to_string();
                    if !text.is_empty() {
                        self.editor.clear();
                        self.answer_question(&text);
                    }
                }
                KeyCode::Char(c) if !ctrl => self.editor.insert(c),
                KeyCode::Backspace => self.editor.backspace(),
                KeyCode::Left => self.editor.left(),
                KeyCode::Right => self.editor.right(),
                _ => {}
            },
        }
        self.redraw();
        Vec::new()
    }

    fn answer_question(&mut self, text: &str) {
        let Some(Ask::Questions {
            list,
            index,
            answers,
            ..
        }) = self.asks.front_mut()
        else {
            return;
        };
        let question = &list[*index];
        let options: Vec<&str> = question["options"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|option| option["label"].as_str())
            .collect();
        let multi = question["multiSelect"].as_bool().unwrap_or(false);
        let picked: Option<Vec<&str>> = text
            .split(',')
            .map(|part| {
                part.trim()
                    .parse::<usize>()
                    .ok()
                    .and_then(|n| n.checked_sub(1))
                    .and_then(|n| options.get(n).copied())
            })
            .collect();
        let answer = match picked {
            Some(labels) if !labels.is_empty() && (multi || labels.len() == 1) => {
                if multi {
                    json!(labels)
                } else {
                    json!(labels[0])
                }
            }
            _ => json!(text),
        };
        let shown = match &answer {
            Value::Array(labels) => labels
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", "),
            other => other.as_str().unwrap_or_default().to_string(),
        };
        let asked = question["question"].as_str().unwrap_or("").to_string();
        answers.insert(asked.clone(), answer);
        *index += 1;
        // The last answer takes the questions away before the redraw.
        if *index >= list.len()
            && let Some(Ask::Questions { answers, reply, .. }) = self.asks.pop_front()
        {
            let _ = reply.send(Some(Value::Object(answers)));
            self.unstash();
        }
        let line = format!(
            "  {} {asked} {}",
            paint(self.color, YELLOW, "?"),
            paint(self.color, BOLD, &shown)
        );
        self.commit(&[line]);
    }

    // ---- engine events ----

    /// One event from the session (`{kind, payload}`).
    pub fn event(&mut self, event: &Value) {
        let payload = &event["payload"];
        let kind = event["kind"].as_str().unwrap_or_default();
        self.activity = activity(kind, payload);
        match kind {
            ram_events::kinds::ITEM_STARTED => {
                if let (Some(id), Some(kind)) =
                    (payload["item_id"].as_str(), payload["item_type"].as_str())
                {
                    self.items.insert(id.to_string(), kind.to_string());
                }
            }
            ram_events::kinds::ITEM_DELTA => {
                let kind = payload["item_id"]
                    .as_str()
                    .and_then(|id| self.items.get(id))
                    .map_or("message", String::as_str);
                if kind != "message" {
                    return;
                }
                if let Some(delta) = payload["delta"].as_str() {
                    self.stream(delta);
                }
            }
            ram_events::kinds::ITEM_COMPLETED => self.end_message(),
            ram_events::kinds::TOOL_STARTED => {
                self.end_message();
                self.pending.push(Pending {
                    call_id: payload["call_id"].as_str().unwrap_or_default().to_string(),
                    tool: payload["tool"].as_str().unwrap_or("tool").to_string(),
                    args: payload["arguments"].clone(),
                });
                self.redraw();
            }
            kind @ (ram_events::kinds::TOOL_COMPLETED
            | ram_events::kinds::TOOL_FAILED
            | ram_events::kinds::TOOL_DENIED
            | ram_events::kinds::TOOL_INTERRUPTED) => {
                self.end_message();
                let call = self.take_pending(payload);
                let status = kind.trim_start_matches("tool.");
                let output = payload["output"].as_str().unwrap_or("");
                let block = self.tool_block(&call, status, output);
                self.commit(&block);
            }
            ram_events::kinds::MODEL_CALL => {
                let model = payload["model"].as_str().unwrap_or("unknown").to_string();
                let usage = &payload["usage"];
                let entry = self.usage.entry(model.clone()).or_default();
                entry.0 += 1;
                entry.1 += usage["total_tokens"].as_u64().unwrap_or(0);
                if let Some(input) = usage["input_tokens"].as_u64() {
                    self.context = input;
                }
                self.info.model = model;
                self.cut_short = payload["finish_reason"].as_str().and_then(cut_short);
            }
            ram_events::kinds::CONTEXT_REDUCED => {
                self.note("context reduced to fit the window");
            }
            ram_events::kinds::CONTEXT_NOTE => {
                if let Some(said) = goal_note(payload) {
                    self.end_message();
                    self.note(&truncate(said, self.cols.saturating_sub(4)));
                }
            }
            ram_events::kinds::SYSTEM_NOTICE => {
                if let Some(message) = payload["message"].as_str() {
                    let message = truncate(message, self.cols.saturating_sub(4));
                    self.note(&message);
                }
            }
            ram_events::kinds::TURN_CANCELLED | ram_events::kinds::TURN_INTERRUPTED => {
                self.end_message();
                self.flush_pending();
            }
            _ => {}
        }
    }

    /// Shows a turn this UI did not start, such as a scheduled prompt firing
    /// (ADR 0040): its prompt is echoed with a clock, its steps are drawn as
    /// any turn's, and it ends with the usual summary line. Returns the
    /// actions its end releases (prompts typed while it ran).
    pub fn background_event(&mut self, event: &Value) -> Vec<Action> {
        let payload = &event["payload"];
        let turn = payload["turn_id"].as_str().unwrap_or_default().to_string();
        match event["kind"].as_str().unwrap_or_default() {
            ram_events::kinds::TURN_STARTED => {
                if self.running() {
                    // The engine runs one turn at a time, so this is only a
                    // display race; the turn's steps still show.
                    return Vec::new();
                }
                let prompt = payload["prompt"].as_str().unwrap_or_default();
                let first = prompt.lines().next().unwrap_or_default();
                let echo = paint(
                    self.color,
                    BOLD,
                    &format!("◷ {}", truncate(first, self.cols.saturating_sub(4))),
                );
                self.transcript.push(format!("> {prompt}"));
                self.commit(&[String::new(), echo]);
                self.phase = Phase::Running {
                    since: Instant::now(),
                };
                self.message_started = false;
                self.partial.clear();
                self.markdown.reset();
                self.background = Some(turn);
                self.redraw();
                Vec::new()
            }
            kind @ (ram_events::kinds::TURN_COMPLETED
            | ram_events::kinds::TURN_FAILED
            | ram_events::kinds::TURN_CANCELLED
            | ram_events::kinds::TURN_INTERRUPTED) => {
                if self.background.as_deref() != Some(turn.as_str()) {
                    self.event(event);
                    return Vec::new();
                }
                self.background = None;
                let mut result = json!({ "usage": payload["usage"].clone() });
                if kind == ram_events::kinds::TURN_FAILED {
                    let reason = payload["error"]
                        .as_str()
                        .or_else(|| payload["reason"].as_str())
                        .unwrap_or("the scheduled turn failed");
                    result["error"] = json!(reason);
                } else if kind != ram_events::kinds::TURN_COMPLETED {
                    result["status"] = json!("cancelled");
                }
                self.turn_done(Ok(result))
            }
            _ => {
                self.event(event);
                Vec::new()
            }
        }
    }

    /// The running call an end event is for: by id, else the latest one.
    fn take_pending(&mut self, payload: &Value) -> Pending {
        let id = payload["call_id"].as_str().unwrap_or_default();
        let at = if id.is_empty() {
            self.pending.len().checked_sub(1)
        } else {
            self.pending.iter().position(|p| p.call_id == id)
        };
        match at {
            Some(at) => self.pending.remove(at),
            // A denied call never started.
            None => Pending {
                call_id: id.to_string(),
                tool: payload["tool"].as_str().unwrap_or("tool").to_string(),
                args: payload["arguments"].clone(),
            },
        }
    }

    /// One finished call: its line, its diff when it changed a file, and
    /// its result.
    fn tool_block(&self, call: &Pending, status: &str, output: &str) -> Vec<String> {
        let c = self.color;
        let ok = status == "completed";
        let dot = match status {
            "completed" => paint(c, ACCENT, "●"),
            "denied" => paint(c, YELLOW, "●"),
            _ => paint(c, RED, "●"),
        };
        let mut block = vec![
            String::new(),
            tool_line(
                c,
                &dot,
                &call.tool,
                &call.args,
                &self.info.workspace,
                self.cols,
            ),
        ];
        let diff = if ok {
            diff_preview(c, &call.tool, &call.args, self.cols, 12)
        } else {
            Vec::new()
        };
        let changed = !diff.is_empty();
        block.extend(diff);
        if ok {
            // A diff says what an edit did; its "edited … 1 replacement" line adds nothing.
            if !changed {
                let output = relative(output, &self.info.workspace);
                let line = match tool_summary(&call.tool, &output, true) {
                    Some(text) => truncate(&format!("  └  {text}"), self.cols - 1),
                    None => result_line(&output, self.cols),
                };
                block.push(paint(c, DIM, &line));
            }
        } else {
            let output = output.trim_start();
            let output = output
                .strip_prefix(status)
                .and_then(|rest| rest.strip_prefix(':'))
                .map_or(output, str::trim_start);
            let output = relative(output, &self.info.workspace);
            let text = tool_summary(&call.tool, &output, false).unwrap_or_else(|| {
                let first = output.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
                format!("{status}: {first}")
            });
            let line = truncate(&format!("  └  {text}"), self.cols - 1);
            block.push(paint(
                c,
                if status == "denied" { YELLOW } else { RED },
                &line,
            ));
        }
        block
    }

    /// Calls still running when a turn ends were stopped with it.
    fn flush_pending(&mut self) {
        let calls = std::mem::take(&mut self.pending);
        let mut lines = Vec::new();
        for call in &calls {
            lines.extend(self.tool_block(call, "interrupted", "stopped"));
        }
        if !lines.is_empty() {
            self.commit(&lines);
        }
    }

    fn stream(&mut self, delta: &str) {
        self.partial.push_str(delta);
        let mut finished = Vec::new();
        while let Some(newline) = self.partial.find('\n') {
            let line: String = self.partial.drain(..=newline).collect();
            let line = line.trim_end_matches(['\r', '\n']).to_string();
            finished.push(line);
        }
        if finished.is_empty() {
            self.redraw();
            return;
        }
        let mut lines = Vec::new();
        for line in finished {
            if !self.message_started {
                lines.push(String::new());
            }
            let lead = if self.message_started { "  " } else { "● " };
            self.message_started = true;
            let styled = self.markdown.line(self.color, &line);
            for (n, part) in wrap(&styled, self.cols.saturating_sub(3))
                .into_iter()
                .enumerate()
            {
                lines.push(format!("{}{part}", if n == 0 { lead } else { "  " }));
            }
        }
        self.commit(&lines);
    }

    fn end_message(&mut self) {
        if !self.partial.is_empty() {
            self.stream("\n");
        }
        self.message_started = false;
        self.markdown.reset();
    }

    /// Puts text stashed for questions back in the editor.
    fn unstash(&mut self) {
        if !self
            .asks
            .iter()
            .any(|ask| matches!(ask, Ask::Questions { .. }))
            && let Some(text) = self.stashed.take()
        {
            self.editor.set(&text);
        }
    }

    /// Shows where a session was left: its last prompt and the reply to it.
    pub fn left_at(&mut self, prompt: &str, reply: &str) {
        const ROWS: usize = 6;
        let mut lines: Vec<&str> = prompt.lines().take(ROWS).collect();
        if prompt.lines().count() > ROWS {
            lines.push("…");
        }
        let echo = self.said(&format!("> {}", lines.join("\n")));
        self.commit(&[String::new(), echo]);
        if !reply.is_empty() {
            self.stream(reply);
            self.end_message();
            self.last_reply = reply.to_string();
        }
        self.redraw();
    }

    /// Starts over on another session's screen: what was kept of the last one
    /// does not belong to it.
    pub fn switch_session(&mut self, session: &str) {
        self.info.session = session.to_string();
        self.last_reply.clear();
        self.ran.clear();
        self.usage.clear();
        self.context = 0;
    }

    /// An interrupt puts queued prompts back in the editor, unsent.
    /// A steering message the turn did not take (it had just ended): it is
    /// sent as the next prompt.
    pub fn requeue(&mut self, text: String) -> Vec<Action> {
        if self.running() {
            self.queued.push_back(text);
            self.redraw();
            Vec::new()
        } else {
            self.send(text)
        }
    }

    fn unqueue(&mut self) {
        if self.queued.is_empty() {
            return;
        }
        let mut parts: Vec<String> = self.queued.drain(..).collect();
        if !self.editor.is_empty() {
            parts.push(self.editor.text().to_string());
        }
        self.editor.set(&parts.join("\n"));
    }

    /// The turn ended: `Ok` with its result, or the error. Returns what
    /// the queued prompts ask for: they are submitted in order until one
    /// starts a turn.
    pub fn turn_done(&mut self, outcome: Result<Value, String>) -> Vec<Action> {
        self.end_message();
        self.flush_pending();
        if let Some(notice) = self.cut_short.take() {
            self.note(&format!("⚠ {notice}"));
        }
        let elapsed = match self.phase {
            Phase::Running { since } => Some(since.elapsed()),
            Phase::Idle => None,
        };
        self.phase = Phase::Idle;
        match outcome {
            Ok(result) => {
                if let Some(message) = result["message"].as_str().filter(|m| !m.is_empty()) {
                    self.last_reply = message.to_string();
                }
                if let Some(error) = result["error"].as_str() {
                    self.error(error);
                } else if let Some(elapsed) = elapsed {
                    let took = duration(elapsed);
                    let line = if result["status"].as_str() == Some("cancelled") {
                        format!("  ■ Stopped after {took}")
                    } else {
                        match result["usage"]["total_tokens"].as_u64().filter(|n| *n > 0) {
                            Some(n) => format!("  ✓ Worked {took} · {} tokens", tokens(n)),
                            None => format!("  ✓ Worked {took}"),
                        }
                    };
                    let line = paint(self.color, DIM, &line);
                    self.commit(&[String::new(), line]);
                }
            }
            Err(error) => self.error(&error),
        }
        let mut actions = Vec::new();
        while !self.running()
            && let Some(next) = self.queued.pop_front()
        {
            actions.extend(self.submit(next));
            if actions.contains(&Action::Exit) {
                break;
            }
        }
        self.redraw();
        actions
    }

    /// Leaves the terminal tidy: the live area is erased.
    pub fn finish(&mut self) {
        self.clear_live();
        self.flush();
    }
}

fn ctrl_c_or(key: KeyEvent, ctrl: bool) -> bool {
    key.code == KeyCode::Esc || (ctrl && key.code == KeyCode::Char('c'))
}

/// `12.3k` style token counts.
/// What to tell the user when a reply did not end on its own: the model
/// reached its output limit, or the client stopped a loop. `None` for an
/// ordinary stop.
pub(crate) fn cut_short(finish_reason: &str) -> Option<String> {
    match finish_reason {
        "length" | "max_tokens" => Some(
            "The reply was cut short: the model reached its output limit. Ask it to continue."
                .to_string(),
        ),
        "repetition" => Some("The reply was stopped: the model was repeating itself.".to_string()),
        "content_filter" => Some("The provider's content filter stopped the reply.".to_string()),
        _ => None,
    }
}

fn tokens(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}k", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

/// The argument that says most about a tool call.
pub fn summarize(arguments: &Value) -> String {
    // A step in the browser; the number of a button says nothing to a person.
    if let Some(action) = arguments["action"].as_str() {
        let what = ["order", "url", "find", "text"]
            .iter()
            .find_map(|key| arguments[*key].as_str())
            .unwrap_or_default();
        return format!("{} {what}", action.replace('_', " "))
            .trim_end()
            .to_string();
    }
    // A search: what it looks for, and where.
    if let Some(pattern) = arguments["pattern"].as_str() {
        let places: Vec<&str> = ["path", "include"]
            .iter()
            .filter_map(|key| arguments[*key].as_str())
            .filter(|place| !place.is_empty() && *place != ".")
            .collect();
        return match places.is_empty() {
            true => pattern.to_string(),
            false => format!("{pattern} in {}", places.join(", ")),
        };
    }
    for key in [
        "command",
        "path",
        "file_path",
        "query",
        "url",
        "description",
        "prompt",
        "name",
    ] {
        if let Some(text) = arguments[key].as_str() {
            // A script says little in its first line; its description does.
            if key == "command"
                && text.lines().count() > 1
                && let Some(said) = arguments["description"].as_str()
                && !said.is_empty()
            {
                return said.to_string();
            }
            let one_line = text.lines().next().unwrap_or("");
            return if text.lines().count() > 1 {
                format!("{one_line} …")
            } else {
                one_line.to_string()
            };
        }
    }
    match arguments {
        Value::Object(map) if map.is_empty() => String::new(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// What a person wants to know about a finished call, for the tools whose
/// raw output starts with bookkeeping: how much a read read, and what a
/// command printed (its last line when it failed, which is usually the
/// error). `None` falls back to the output's first line.
pub fn tool_summary(tool: &str, output: &str, ok: bool) -> Option<String> {
    match tool {
        "read" | "view" if ok => {
            let head = output.lines().next()?;
            let span = head.rsplit_once("(lines ")?.1.strip_suffix(')')?;
            let (range, total) = span.split_once(" of ")?;
            let (from, to) = range.split_once('-')?;
            let (from, to): (usize, usize) = (from.parse().ok()?, to.parse().ok()?);
            let count = to + 1 - from.min(to + 1);
            let total: usize = total.parse().ok()?;
            Some(if count >= total {
                format!("{total} lines")
            } else {
                format!("lines {from}-{to} of {total}")
            })
        }
        "bash" | "pwsh" | "powershell" | "shell" => {
            let mut lines = output.lines();
            let head = lines.next()?;
            if !head.contains(" duration=") {
                return None;
            }
            let exit = head.split_whitespace().next().unwrap_or("");
            // The engine appends its own advice after what the command
            // printed; that is for the model, not the person.
            let body: Vec<&str> = lines
                .map(str::trim_end)
                .take_while(|l| *l != "Sandbox denials:" && !l.starts_with("Remedy:"))
                .filter(|l| !l.starts_with("command_failed:"))
                .filter(|l| !l.trim().is_empty() && *l != "stderr:" && !l.starts_with("[meter]"))
                .collect();
            // A failure's most telling line names an error; else its last.
            let telling = |l: &&&str| {
                let l = l.to_ascii_lowercase();
                l.contains("error") || l.contains("failed") || l.contains("not found")
            };
            let shown = if ok {
                body.first()
            } else {
                body.iter().rev().find(telling).or(body.last())
            };
            let more = if body.len() > 1 {
                format!(" (+{} lines)", body.len() - 1)
            } else {
                String::new()
            };
            Some(match (ok, shown) {
                (true, None) => "done, no output".to_string(),
                (true, Some(line)) => format!("{}{more}", line.trim()),
                (false, shown) => {
                    let why = match exit.strip_prefix("exit=") {
                        Some(code) => format!("exit {code}"),
                        None => exit.replace('_', " "),
                    };
                    match shown {
                        Some(line) => format!("{why} · {}", line.trim()),
                        None => why,
                    }
                }
            })
        }
        _ => None,
    }
}

/// The dim line under a tool call: its output's first line, and how many
/// more there are. `[meter]` lines are the model's, not the user's.
pub fn result_line(output: &str, cols: usize) -> String {
    let lines: Vec<&str> = output
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.starts_with("[meter]"))
        .collect();
    let Some(first) = lines.first() else {
        return "  └  (no output)".to_string();
    };
    let more = if lines.len() > 1 {
        format!(" (+{} lines)", lines.len() - 1)
    } else {
        String::new()
    };
    let room = cols.saturating_sub(7 + width(&more));
    format!("  └  {}{more}", truncate(first.trim_end(), room))
}

/// What was missing when the work on a goal went on: the part of its note
/// that is news to a person.
pub fn goal_note(payload: &Value) -> Option<&str> {
    if payload["source"] != "goal" {
        return None;
    }
    let said = payload["message"].as_str()?.split("\n\n").next()?;
    said.strip_prefix("[goal] ")
        .filter(|said| said.starts_with("Not done yet"))
}

/// The verb a person would use for a tool.
pub fn tool_label(tool: &str) -> &str {
    match tool {
        "read" | "view" | "notebook_read" => "Read",
        "write" => "Write",
        "edit" | "multi_edit" | "apply_patch" | "notebook_edit" => "Edit",
        "glob" => "Find",
        "grep" => "Search",
        "list_dir" => "List",
        "bash" | "pwsh" | "powershell" | "shell" => "Run",
        "web_fetch" => "Fetch",
        "browser" => "Browser",
        "web_search" => "Web search",
        "todo_write" => "Update tasks",
        "task" => "Agent",
        "ask_user" => "Ask",
        "view_image" => "View image",
        "memory" => "Memory",
        "run_program" => "Program",
        "job_output" => "Check job",
        "job_input" => "Answer job",
        "job_stop" => "Stop job",
        "tool_search" => "Load tools",
        other => other,
    }
}

/// `● Read calc.py`: the verb in bold and what it worked on, with paths
/// relative to the workspace.
pub fn tool_line(
    color: bool,
    dot: &str,
    tool: &str,
    args: &Value,
    workspace: &str,
    cols: usize,
) -> String {
    let label = tool_label(tool);
    let summary = if tool == "apply_patch" {
        patch_files(args["patch"].as_str().unwrap_or_default()).join(", ")
    } else {
        summarize(args)
    };
    let summary = relative(&summary, workspace);
    let summary = truncate(&summary, cols.saturating_sub(width(label) + 5));
    if summary.is_empty() {
        format!("{dot} {}", paint(color, BOLD, label))
    } else {
        format!("{dot} {} {summary}", paint(color, BOLD, label))
    }
}

fn patch_files(patch: &str) -> Vec<&str> {
    patch
        .lines()
        .filter_map(|line| {
            line.strip_prefix("*** Update File: ")
                .or_else(|| line.strip_prefix("*** Add File: "))
                .or_else(|| line.strip_prefix("*** Delete File: "))
        })
        .collect()
}

/// `text` with the workspace prefix taken off its paths (ASCII case is
/// ignored, as Windows paths are).
pub fn relative(text: &str, workspace: &str) -> String {
    let root = workspace.trim_end_matches(['\\', '/']);
    if root.len() < 3 {
        return text.to_string();
    }
    let lower = text.to_ascii_lowercase();
    let needle = root.to_ascii_lowercase();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while let Some(found) = lower[at..].find(&needle) {
        let start = at + found;
        let mut end = start + needle.len();
        out.push_str(&text[at..start]);
        match text[end..].chars().next() {
            Some('\\' | '/') => end += 1,
            _ => out.push('.'),
        }
        at = end;
    }
    out.push_str(&text[at..]);
    out
}

/// `nvidia/nemotron-3.5` from `nim:nvidia/nemotron-3.5`, then the last
/// path part: `nemotron-3.5`.
pub fn short_model(model: &str) -> String {
    let model = model.split_once(':').map_or(model, |(_, m)| m);
    model.rsplit('/').next().unwrap_or(model).to_string()
}

/// Permission modes in words.
pub fn mode_label(mode: &str) -> &str {
    match mode {
        "read-only" => "Read only",
        "workspace-write" => "Edit files",
        "danger-full-access" => "Full access",
        "sandbox-only" => "Sandbox only",
        other => other,
    }
}

/// The folder with the home folder as `~`, its middle cut to fit `room`.
pub fn short_path(path: &str, room: usize) -> String {
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .unwrap_or_default();
    let path = if home.len() > 2
        && path
            .to_ascii_lowercase()
            .starts_with(&home.to_ascii_lowercase())
    {
        format!("~{}", &path[home.len()..])
    } else {
        path.to_string()
    };
    if width(&path) <= room {
        return path;
    }
    let sep = if path.contains('\\') { '\\' } else { '/' };
    let parts: Vec<&str> = path.split(sep).collect();
    if parts.len() > 3 {
        let tail = parts[parts.len() - 2..].join(&sep.to_string());
        let short = format!("{}{sep}…{sep}{tail}", parts[0]);
        if width(&short) <= room {
            return short;
        }
    }
    truncate(&path, room)
}

/// `41s`, `1m 48s`.
fn duration(elapsed: std::time::Duration) -> String {
    let secs = elapsed.as_secs();
    if secs < 1 {
        format!("{}ms", elapsed.as_millis())
    } else if secs < 60 {
        format!("{secs}s")
    } else {
        format!("{}m {}s", secs / 60, secs % 60)
    }
}
