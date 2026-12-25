#![allow(clippy::expect_used, clippy::unwrap_used)] // tests: a failed setup should panic

use std::sync::Arc;

use crossterm::event::KeyCode;
use crossterm::event::KeyEvent;
use crossterm::event::KeyModifiers;
use pretty_assertions::assert_eq;
use serde_json::Value;
use serde_json::json;
use tokio::sync::mpsc;
use tokio::sync::oneshot;

use super::UiEvent;
use super::ui::Action;
use super::ui::Ask;
use super::ui::Info;
use super::ui::Ui;

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn ctrl(c: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
}

fn typed(text: &str) -> Vec<KeyEvent> {
    text.chars().map(|c| key(KeyCode::Char(c))).collect()
}

fn ui() -> Ui<Vec<u8>> {
    Ui::new(
        Vec::new(),
        false,
        80,
        Info {
            session: "s1".to_string(),
            workspace: "/w".to_string(),
            model: "echo".to_string(),
            mode: "sandbox-only".to_string(),
            plan: false,
            ..Info::default()
        },
    )
}

/// What an 80-column terminal would show after these bytes: a small
/// emulator of the sequences the UI writes (cursor up and right, erase to
/// the end of the screen, colours ignored), with wrapping.
fn screen(ui: Ui<Vec<u8>>) -> String {
    use unicode_width::UnicodeWidthChar;
    const COLS: usize = 80;
    let raw = String::from_utf8(ui.into_inner()).unwrap();
    let mut rows: Vec<Vec<char>> = vec![Vec::new()];
    let (mut row, mut col) = (0usize, 0usize);
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => {
                if chars.next() != Some('[') {
                    continue;
                }
                let mut arg = String::new();
                let mut command = ' ';
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        command = c;
                        break;
                    }
                    arg.push(c);
                }
                let n: usize = arg.parse().unwrap_or(1);
                match command {
                    'A' => row = row.saturating_sub(n),
                    'C' => col = (col + n).min(COLS),
                    'J' => {
                        rows[row].truncate(col);
                        rows.truncate(row + 1);
                    }
                    _ => {}
                }
            }
            '\r' => col = 0,
            '\n' => {
                row += 1;
                if rows.len() <= row {
                    rows.push(Vec::new());
                }
            }
            c => {
                let w = c.width().unwrap_or(0);
                if col + w > COLS {
                    row += 1;
                    col = 0;
                    if rows.len() <= row {
                        rows.push(Vec::new());
                    }
                }
                let line = &mut rows[row];
                while line.len() < col + w {
                    line.push(' ');
                }
                line[col] = c;
                if w == 2 {
                    line[col + 1] = '\0';
                }
                col += w;
            }
        }
    }
    rows.iter()
        .map(|line| {
            line.iter()
                .filter(|c| **c != '\0')
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn press(ui: &mut Ui<Vec<u8>>, keys: Vec<KeyEvent>) -> Vec<Action> {
    keys.into_iter().flat_map(|k| ui.key(k)).collect()
}

#[test]
fn enter_sends_while_shift_enter_and_a_backslash_add_lines() {
    let mut ui = ui();
    let mut keys = typed("one");
    keys.push(KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT));
    keys.extend(typed("two\\"));
    keys.push(key(KeyCode::Enter));
    keys.extend(typed("three"));
    keys.push(key(KeyCode::Enter));
    assert_eq!(
        press(&mut ui, keys),
        vec![Action::Prompt("one\ntwo\nthree".to_string(), Vec::new())]
    );
    assert!(ui.running());
    // While it runs, typing goes to the editor and Esc interrupts.
    assert_eq!(press(&mut ui, typed("x")), vec![]);
    assert_eq!(
        press(&mut ui, vec![key(KeyCode::Esc)]),
        vec![Action::Cancel]
    );
    ui.turn_done(Ok(json!({})));
    assert!(!ui.running());
    let shown = screen(ui);
    assert!(shown.contains("> one\n  two\n  three\n"), "{shown}");
}

#[test]
fn local_commands_answer_without_a_turn() {
    let mut ui = ui();
    let mut keys = typed("/st");
    keys.push(key(KeyCode::Tab));
    keys.push(key(KeyCode::Enter));
    keys.extend(typed("/model gemini:gemini-3.5-flash-lite"));
    keys.push(key(KeyCode::Enter));
    keys.push(KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT));
    keys.extend(typed("/mode read-only"));
    keys.push(key(KeyCode::Enter));
    let actions = press(&mut ui, keys);
    assert_eq!(
        actions,
        vec![
            Action::Model("gemini:gemini-3.5-flash-lite".to_string()),
            Action::Plan(true),
            Action::Mode("read-only".to_string()),
        ]
    );
    assert!(!ui.running());
    let shown = screen(ui);
    assert!(shown.contains("session s1\n"), "{shown}");
    assert!(shown.contains("workspace /w\n"), "{shown}");
}

#[test]
fn ctrl_c_clears_then_exits_on_the_second_press() {
    let mut ui = ui();
    let mut keys = typed("draft");
    keys.push(ctrl('c'));
    assert_eq!(press(&mut ui, keys), vec![]);
    assert_eq!(press(&mut ui, vec![ctrl('c')]), vec![]);
    assert_eq!(press(&mut ui, vec![ctrl('c')]), vec![Action::Exit]);
    assert!(screen(ui).contains("press ctrl+c again to exit"));
}

#[test]
fn streamed_text_and_tools_are_written_as_blocks() {
    let mut ui = ui();
    ui.send("go".to_string());
    let event = |kind: &str, payload: Value| json!({"kind": kind, "payload": payload});
    ui.event(&event(
        "item.started",
        json!({"item_id": "r", "item_type": "reasoning"}),
    ));
    ui.event(&event(
        "item.delta",
        json!({"item_id": "r", "delta": "secret thoughts\n"}),
    ));
    ui.event(&event(
        "item.started",
        json!({"item_id": "m", "item_type": "message"}),
    ));
    ui.event(&event(
        "item.delta",
        json!({"item_id": "m", "delta": "Hel"}),
    ));
    ui.event(&event(
        "item.delta",
        json!({"item_id": "m", "delta": "lo **there**\n- a `b`\nlast"}),
    ));
    ui.event(&event(
        "tool.started",
        json!({"tool": "read", "arguments": {"path": "calc.py"}}),
    ));
    ui.event(&event(
        "tool.completed",
        json!({"tool": "read", "output": "line one\nline two\n[meter] step 1"}),
    ));
    ui.event(&event(
        "tool.denied",
        json!({"tool": "pwsh", "output": "denied: not in the workspace"}),
    ));
    ui.event(&event(
        "model.call",
        json!({"model": "gemini:x", "usage": {"input_tokens": 1500, "total_tokens": 1600}}),
    ));
    ui.turn_done(Ok(json!({})));
    let mut keys = typed("/cost");
    keys.push(key(KeyCode::Enter));
    press(&mut ui, keys);
    let shown = screen(ui);
    assert!(!shown.contains("secret"), "{shown}");
    for expected in [
        "● Hello there\n  • a b\n  last\n",
        "● Read calc.py\n  └  line one (+1 lines)\n",
        "  └  denied: not in the workspace\n",
        "gemini:x: 1 calls, 1.6k tokens",
    ] {
        assert!(
            shown.contains(expected),
            "missing {expected:?} in:\n{shown}"
        );
    }
}

#[tokio::test]
async fn approvals_need_y_or_n_and_questions_take_numbers_or_text() {
    let mut ui = ui();
    ui.send("go".to_string());
    let (reply, mut answer) = oneshot::channel();
    ui.ask(Ask::Approval {
        tool: "pwsh".to_string(),
        summary: "rm -r build".to_string(),
        reason: "outside the rules".to_string(),
        purpose: String::new(),
        reply,
    });
    // Enter and other keys do not answer.
    press(&mut ui, vec![key(KeyCode::Enter), key(KeyCode::Char('x'))]);
    assert_eq!(answer.try_recv(), Err(oneshot::error::TryRecvError::Empty));
    press(&mut ui, vec![key(KeyCode::Char('y'))]);
    assert_eq!(answer.await, Ok(true));

    let (reply, answer) = oneshot::channel();
    ui.ask(Ask::Questions {
        list: vec![
            json!({"question": "Which color?", "options": [{"label": "red"}, {"label": "blue"}]}),
            json!({"question": "Which sizes?", "multiSelect": true,
                   "options": [{"label": "S"}, {"label": "M"}, {"label": "L"}]}),
            json!({"question": "Anything else?", "options": []}),
        ],
        index: 0,
        answers: serde_json::Map::new(),
        reply,
    });
    let mut keys = typed("2");
    keys.push(key(KeyCode::Enter));
    keys.extend(typed("1, 3"));
    keys.push(key(KeyCode::Enter));
    keys.extend(typed("gift wrap"));
    keys.push(key(KeyCode::Enter));
    press(&mut ui, keys);
    assert_eq!(
        answer.await,
        Ok(Some(json!({
            "Which color?": "blue",
            "Which sizes?": ["S", "L"],
            "Anything else?": "gift wrap",
        })))
    );

    let (reply, answer) = oneshot::channel();
    ui.ask(Ask::Approval {
        tool: "write".to_string(),
        summary: "a.txt".to_string(),
        reason: String::new(),
        purpose: String::new(),
        reply,
    });
    press(&mut ui, vec![key(KeyCode::Esc)]);
    assert_eq!(answer.await, Ok(false));
    let shown = screen(ui);
    assert!(shown.contains("pwsh: allowed"), "{shown}");
    assert!(shown.contains("write: not allowed"), "{shown}");
}

#[tokio::test]
async fn an_approval_shows_the_whole_command_and_what_it_is_for() {
    let mut ui = ui();
    ui.send("go".to_string());
    let (reply, _answer) = oneshot::channel();
    ui.ask(Ask::Approval {
        tool: "bash".to_string(),
        summary: format!("run `echo {}\nrm -r \x1b[2Kbuild`", "word ".repeat(40)),
        reason: String::new(),
        purpose: "Clear the old build".to_string(),
        reply,
    });
    let shown = screen(ui);
    assert!(shown.contains("Clear the old build"), "{shown}");
    assert!(shown.contains("rm -r ¿[2Kbuild"), "{shown}");
}

#[test]
fn prompts_typed_during_a_turn_steer_it_or_are_queued_after_it() {
    let mut ui = ui();
    ui.send("go".to_string());
    let mut keys = typed("/cost");
    keys.push(key(KeyCode::Enter));
    keys.extend(typed("second"));
    keys.push(key(KeyCode::Enter));
    keys.extend(typed("draft"));
    // Words steer the running turn; a command waits for its end.
    assert_eq!(
        press(&mut ui, keys),
        vec![Action::Steer("second".to_string())]
    );
    // The turn had just ended and refused it: it becomes the next prompt.
    assert_eq!(ui.requeue("second".to_string()), vec![]);
    assert!(ui.running());
    // The local command is answered, then the prompt starts the next turn.
    assert_eq!(
        ui.turn_done(Ok(json!({}))),
        vec![Action::Prompt("second".to_string(), Vec::new())]
    );
    assert!(ui.running());
    // An interrupt puts what is queued back in the editor, unsent.
    let mut keys = vec![key(KeyCode::Backspace); 5];
    keys.extend(typed("third"));
    keys.push(key(KeyCode::Enter));
    keys.extend(typed("fourth"));
    assert_eq!(
        press(&mut ui, keys),
        vec![Action::Steer("third".to_string())]
    );
    assert_eq!(ui.requeue("third".to_string()), vec![]);
    assert_eq!(
        press(&mut ui, vec![key(KeyCode::Esc)]),
        vec![Action::Cancel]
    );
    assert_eq!(ui.turn_done(Ok(json!({}))), vec![]);
    assert!(!ui.running());
    let shown = screen(ui);
    assert!(shown.contains("no model calls yet"), "{shown}");
    assert!(shown.contains("> second\n"), "{shown}");
    assert!(shown.contains("❯ third\n  fourth\n"), "{shown}");
    assert!(shown.ends_with("echo · Sandbox only · /help"), "{shown}");
}

#[test]
fn queued_prompts_show_under_the_spinner() {
    let mut ui = ui();
    ui.send("go".to_string());
    let mut keys = typed("next one");
    keys.push(key(KeyCode::Enter));
    keys.extend(typed("draft"));
    assert_eq!(
        press(&mut ui, keys),
        vec![Action::Steer("next one".to_string())]
    );
    ui.requeue("next one".to_string());
    let shown = screen(ui);
    assert!(shown.contains("  ↳ next one\n"), "{shown}");
    assert!(shown.contains("queued: next one\n"), "{shown}");
    assert!(shown.contains("❯ draft\n"), "{shown}");
}

#[test]
fn history_is_kept_across_sessions_per_workspace() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("chat_history.jsonl");
    let mut first = ui().with_history(file.clone(), "/w".to_string());
    let mut keys = typed("earlier prompt");
    keys.push(key(KeyCode::Enter));
    press(&mut first, keys);
    first.turn_done(Ok(json!({})));
    let mut other = ui().with_history(file.clone(), "/elsewhere".to_string());
    assert_eq!(
        press(&mut other, vec![key(KeyCode::Up), key(KeyCode::Enter)]),
        vec![]
    );
    let mut next = ui().with_history(file, "/w".to_string());
    assert_eq!(
        press(&mut next, vec![key(KeyCode::Up), key(KeyCode::Enter)]),
        vec![Action::Prompt("earlier prompt".to_string(), Vec::new())]
    );
}

#[test]
fn export_gives_the_conversation_as_plain_text() {
    let mut ui = Ui::new(Vec::new(), true, 80, Info::default());
    ui.send("go".to_string());
    ui.event(&json!({"kind": "item.delta", "payload": {"item_id": "m", "delta": "**done**\n"}}));
    ui.turn_done(Ok(json!({})));
    let actions = ui.send("/export notes/chat.txt".to_string());
    let [Action::Export { path, text }] = actions.as_slice() else {
        panic!("{actions:?}");
    };
    assert_eq!(path, "notes/chat.txt");
    assert!(text.contains("> go\n"), "{text}");
    assert!(text.contains("● done\n"), "{text}");
    assert!(!text.contains('\x1b'), "{text:?}");
    let workspace = tempfile::tempdir().unwrap();
    let written = super::export(&workspace.path().display().to_string(), path, text).unwrap();
    assert_eq!(std::fs::read_to_string(written).unwrap(), *text);
    let named = super::export(&workspace.path().display().to_string(), "", "x").unwrap();
    assert!(
        named
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("conversation-")
    );
}

#[test]
fn add_dir_asks_the_controller_and_needs_a_path() {
    let mut ui = ui();
    assert_eq!(
        ui.send("/add-dir ../shared docs".to_string()),
        vec![Action::AddDir("../shared docs".to_string())]
    );
    assert_eq!(ui.send("/add-dir".to_string()), vec![]);
    assert!(!ui.running());
    assert!(screen(ui).contains("usage: /add-dir <path>"));
}

#[test]
fn a_custom_status_replaces_the_built_in_line() {
    let mut ui = ui();
    ui.set_status(Some("main · 3 files changed".to_string()));
    let shown = screen(ui);
    assert!(shown.ends_with("  main · 3 files changed"), "{shown}");
}

#[test]
fn chat_and_run_take_an_optional_prompt() {
    let cli = crate::parse_cli(["ramharness", "chat", "--provider", "echo"]).expect("chat parses");
    assert!(matches!(cli.command, crate::Command::Chat(args) if args.prompt.is_none()));
    // Without one it comes through a pipe, or `run` says that it is missing.
    let cli = crate::parse_cli(["ramharness", "run"]).expect("run parses");
    assert!(matches!(cli.command, crate::Command::Run(args) if args.prompt.is_none()));
}

/// The whole loop against a real server with the echo provider: a first
/// prompt, a typed one, `/clear`, and Ctrl+D.
#[tokio::test(flavor = "multi_thread")]
async fn the_loop_runs_turns_on_a_real_server_until_ctrl_d() {
    let root = tempfile::tempdir().expect("root");
    let workspace = tempfile::tempdir().expect("workspace");
    let cli = crate::parse_cli([
        "ramharness",
        "chat",
        "--provider",
        "echo",
        "--no-checkpoints",
    ])
    .expect("parses");
    let crate::Command::Chat(args) = cli.command else {
        panic!("not chat");
    };
    let (tx, mut out) = mpsc::unbounded_channel();
    let (to_loop, rx) = mpsc::unbounded_channel();
    let server = Arc::new(
        crate::server_for(
            &args,
            root.path().to_path_buf(),
            workspace.path().to_path_buf(),
            Some(Arc::new(super::ChannelApprover(tx.clone()))),
        )
        .expect("server"),
    );
    let info = server
        .handle("session/start", Some(json!({})), &ram_server::NullNotifier)
        .await
        .expect("start");
    let first = info["session_id"].as_str().unwrap().to_string();
    let mut ui = ui();

    // Each line is typed once the one before it was answered.
    tokio::spawn(async move {
        let mut lines = ["second prompt", "/btw on the side", "/clear"].into_iter();
        while let Some(event) = out.recv().await {
            let answered = matches!(&event, UiEvent::TurnDone(_))
                || matches!(&event, UiEvent::Note(note) if note.starts_with("on the side"));
            let _ = to_loop.send(event);
            if !answered {
                continue;
            }
            let Some(line) = lines.next() else { break };
            for k in typed(line).into_iter().chain([key(KeyCode::Enter)]) {
                let _ = to_loop.send(UiEvent::Key(k));
            }
            if line == "/clear" {
                break;
            }
        }
        while to_loop.send(UiEvent::Key(ctrl('d'))).is_ok() {
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
    });
    let last = tokio::time::timeout(
        std::time::Duration::from_secs(60),
        super::run_loop(
            server.clone(),
            first.clone(),
            &mut ui,
            tx,
            rx,
            Some("first prompt".to_string()),
            super::Extras {
                status_line: Some(super::StatusLine {
                    command: "echo custom status".to_string(),
                    cwd: workspace.path().to_path_buf(),
                }),
                display: None,
            },
        ),
    )
    .await
    .expect("the loop ends");
    assert_ne!(last, first, "/clear starts a new session");
    server.shutdown().await;
    let sessions = std::fs::read_dir(root.path())
        .expect("root")
        .flatten()
        .filter(|entry| entry.file_name().len() == 36)
        .count();
    assert_eq!(sessions, 2, "/btw leaves no session behind");
    let shown = screen(ui);
    for expected in [
        "> /btw on the side\n",
        "echo: on the side",
        "> first prompt\n",
        "● echo: first prompt\n",
        "> second prompt\n",
        "● echo: second prompt\n",
        "new session ",
        "custom status",
    ] {
        assert!(
            shown.contains(expected),
            "missing {expected:?} in:\n{shown}"
        );
    }
}

/// Live: one Gemini turn through the loop. Needs `GEMINI_API_KEY`; run with
/// `cargo test -p ramharness-cli live_gemini -- --ignored --nocapture`.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "calls Gemini; needs GEMINI_API_KEY"]
async fn live_gemini_turn_shows_tools_text_and_usage() {
    let root = tempfile::tempdir().expect("root");
    let workspace = tempfile::tempdir().expect("workspace");
    std::fs::write(
        workspace.path().join("notes.txt"),
        "the code word is PELICAN-42\n",
    )
    .expect("seed");
    let cli = crate::parse_cli([
        "ramharness",
        "chat",
        "--provider",
        "gemini",
        "--model",
        "gemini-3.5-flash-lite",
        "--no-checkpoints",
    ])
    .expect("parses");
    let crate::Command::Chat(args) = cli.command else {
        panic!("not chat");
    };
    let (tx, rx) = mpsc::unbounded_channel();
    let server = Arc::new(
        crate::server_for(
            &args,
            root.path().to_path_buf(),
            workspace.path().to_path_buf(),
            Some(Arc::new(super::ChannelApprover(tx.clone()))),
        )
        .expect("server"),
    );
    let info = server
        .handle("session/start", Some(json!({})), &ram_server::NullNotifier)
        .await
        .expect("start");
    let session = info["session_id"].as_str().unwrap().to_string();
    let mut ui = ui();
    let keys = tx.clone();
    // Ctrl+D is ignored while the turn runs; send it each second until the
    // loop, idle again, takes it and ends (and its receiver is gone).
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            if keys.send(UiEvent::Key(ctrl('d'))).is_err() {
                return;
            }
        }
    });
    tokio::time::timeout(
        std::time::Duration::from_secs(90),
        super::run_loop(
            server.clone(),
            session,
            &mut ui,
            tx,
            rx,
            Some("Read notes.txt and tell me the code word.".to_string()),
            super::Extras::default(),
        ),
    )
    .await
    .expect("the loop ends");
    server.shutdown().await;
    let shown = screen(ui);
    eprintln!("{shown}");
    assert!(shown.contains("● Read notes.txt"), "{shown}");
    assert!(shown.contains("PELICAN-42"), "{shown}");
    assert!(shown.contains("gemini:gemini-3.5-flash-lite · "), "{shown}");
}

#[test]
fn pasted_images_go_with_the_prompt_that_names_them() {
    let mut ui = ui();
    // Alt+V and Ctrl+V ask the controller for the clipboard's image.
    assert_eq!(
        press(
            &mut ui,
            vec![KeyEvent::new(KeyCode::Char('v'), KeyModifiers::ALT)]
        ),
        vec![Action::PasteImage]
    );
    assert_eq!(press(&mut ui, vec![ctrl('v')]), vec![Action::PasteImage]);
    ui.attach_image("data:image/png;base64,AAAA".to_string());
    ui.attach_image("data:image/png;base64,BBBB".to_string());
    ui.attach_image("data:image/png;base64,CCCC".to_string());
    // The user clears the markers, then names #3 before #2 (and no #1).
    for _ in 0.."[Image #1] [Image #2] [Image #3] ".len() {
        ui.key(key(KeyCode::Backspace));
    }
    let mut keys = typed("compare [Image #3] with [Image #2] and [Image #9]");
    keys.push(key(KeyCode::Enter));
    assert_eq!(
        press(&mut ui, keys),
        vec![Action::Prompt(
            "compare [Image #1] with [Image #2] and [Image #9]".to_string(),
            vec![
                "data:image/png;base64,CCCC".to_string(),
                "data:image/png;base64,BBBB".to_string()
            ]
        )]
    );
    ui.turn_done(Ok(json!({})));
    // #1 was never sent, so a later prompt can still name it; #2 and #3
    // went once.
    let mut keys = typed("again [Image #1] [Image #2]");
    keys.push(key(KeyCode::Enter));
    assert_eq!(
        press(&mut ui, keys),
        vec![Action::Prompt(
            "again [Image #1] [Image #2]".to_string(),
            vec!["data:image/png;base64,AAAA".to_string()]
        )]
    );
}

fn mates() -> Vec<super::ui::Mate> {
    ["alice", "bob"]
        .iter()
        .map(|name| super::ui::Mate {
            name: (*name).to_string(),
            session_id: format!("lead-team-{name}"),
            working: *name == "alice",
        })
        .collect()
}

#[test]
fn shift_down_views_teammates_and_typing_goes_to_the_viewed_one() {
    let mut ui = ui();
    // Without a team, shift+down is the editor's down.
    assert!(
        ui.key(KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT))
            .is_empty()
    );
    ui.set_team(mates());
    let shift_down = KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT);
    assert_eq!(
        ui.key(shift_down),
        vec![Action::View(Some((
            "alice".to_string(),
            "lead-team-alice".to_string()
        )))]
    );
    for key in typed("check the logs") {
        ui.key(key);
    }
    assert_eq!(
        ui.key(super::tests::key(KeyCode::Enter)),
        vec![Action::TeamMessage {
            to: "alice".to_string(),
            text: "check the logs".to_string(),
        }]
    );
    // Commands still go to the lead's UI.
    assert!(ui.send("/status".to_string()).is_empty());
    assert_eq!(
        ui.key(shift_down),
        vec![Action::View(Some((
            "bob".to_string(),
            "lead-team-bob".to_string()
        )))]
    );
    assert_eq!(ui.key(shift_down), vec![Action::View(None)]);
    // Back with the lead, typing is a prompt again.
    assert_eq!(
        ui.send("hello".to_string()),
        vec![Action::Prompt("hello".to_string(), Vec::new())]
    );
    // Shift+up from the lead goes to the last teammate.
    assert_eq!(
        ui.key(KeyEvent::new(KeyCode::Up, KeyModifiers::SHIFT)),
        vec![Action::View(Some((
            "bob".to_string(),
            "lead-team-bob".to_string()
        )))]
    );
    // A teammate that left the team is no longer viewed.
    ui.set_team(mates().into_iter().take(1).collect());
    assert_eq!(ui.focus(), None);
}

#[test]
fn the_team_line_and_a_viewed_teammates_activity_are_shown() {
    let mut ui = ui();
    ui.start();
    ui.set_team(mates());
    ui.key(KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT));
    ui.mate_event(
        "alice",
        &json!({"kind": "turn.started", "payload": {"prompt": "[message from lead] count the files"}}),
    );
    ui.mate_event(
        "alice",
        &json!({"kind": "tool.started", "payload": {"tool": "pwsh", "arguments": {"command": "ls"}}}),
    );
    ui.mate_event(
        "alice",
        &json!({"kind": "tool.completed", "payload": {"output": "a.txt\nb.txt"}}),
    );
    ui.mate_event(
        "alice",
        &json!({"kind": "model.call", "payload": {"text": "There are 2 files."}}),
    );
    ui.mate_event("alice", &json!({"kind": "turn.completed", "payload": {}}));
    let shown = screen(ui);
    for expected in [
        "viewing alice: what you type goes to alice",
        "alice │ ▶ [message from lead] count the files",
        "alice │ ● Run ls",
        "alice │  └  a.txt (+1 lines)",
        "alice │ There are 2 files.",
        "alice │ ✓ done; idle",
        "team: lead  ▸alice ●  bob ○  shift+↓ view",
        "\nalice>",
    ] {
        assert!(shown.contains(expected), "{expected:?} in:\n{shown}");
    }
}

fn submit(ui: &mut Ui<Vec<u8>>, text: &str) -> Vec<Action> {
    for key in typed(text) {
        ui.key(key);
    }
    ui.key(key(KeyCode::Enter))
}

#[test]
fn a_command_the_user_runs_is_told_to_the_model_once() {
    let mut ui = ui();
    assert_eq!(
        submit(&mut ui, "!git status"),
        vec![Action::Shell {
            command: "git status".to_string(),
            tell: true
        }]
    );
    assert!(!ui.running());
    ui.ran("git status", "clean\n", true);
    ui.ran("git --no-pager diff", "+secret", false);
    let sent = submit(&mut ui, "go on");
    let Some(Action::Prompt(prompt, _)) = sent.first() else {
        panic!("{sent:?}");
    };
    assert_eq!(
        prompt,
        "go on\n\n[I ran `git status` myself. It printed:]\nclean"
    );
    ui.turn_done(Ok(json!({"message": "All done.", "status": "completed"})));
    let sent = submit(&mut ui, "more");
    assert_eq!(sent, vec![Action::Prompt("more".to_string(), Vec::new())]);
}

#[test]
fn session_commands_become_actions() {
    let mut ui = ui();
    assert_eq!(submit(&mut ui, "/memory"), vec![Action::Memory]);
    assert_eq!(submit(&mut ui, "/btw"), vec![]);
    assert_eq!(
        submit(&mut ui, "/btw why this way?"),
        vec![Action::Aside("why this way?".to_string())]
    );
    assert_eq!(submit(&mut ui, "/copy"), vec![]);
    ui.turn_done(Ok(json!({"message": "All done.", "status": "completed"})));
    assert_eq!(
        submit(&mut ui, "/copy"),
        vec![Action::Copy("All done.".to_string())]
    );
    assert_eq!(
        submit(&mut ui, "/rewind"),
        vec![Action::Rewind { apply: false }]
    );
    assert_eq!(
        submit(&mut ui, "/rewind yes"),
        vec![Action::Rewind { apply: true }]
    );
    assert_eq!(
        submit(&mut ui, "/resume 01a"),
        vec![Action::Resume("01a".to_string())]
    );
    assert_eq!(
        submit(&mut ui, "/mcp"),
        vec![Action::Own(vec!["mcp".to_string()])]
    );
    ui.switch_session("s2");
    assert_eq!(submit(&mut ui, "/copy"), vec![]);
    let shown = screen(ui);
    assert!(shown.contains("there is no reply to copy yet"), "{shown}");
}

#[test]
fn slash_command_popup_filters_live_under_the_composer() {
    let mut ui = ui();
    press(&mut ui, typed("/mo"));
    press(&mut ui, vec![key(KeyCode::Down)]);
    let shown = screen(ui);
    assert!(shown.contains("/model"), "{shown}");
    assert!(shown.contains("/mode"), "{shown}");
    assert!(!shown.contains("/export"), "{shown}");
    assert!(shown.contains("❯ /mo"), "{shown}");
}

/// A model for a lead that starts `alice` and for alice herself.
fn team_model() -> String {
    let sse = |delta: Value, finish: &str| {
        format!(
            "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
            json!({"choices": [{"delta": delta}]}),
            json!({"choices": [{"delta": {}, "finish_reason": finish}]})
        )
    };
    let server = tiny_http::Server::http("127.0.0.1:0").expect("tiny_http");
    let addr = server.server_addr().to_ip().expect("ip");
    std::thread::spawn(move || {
        while let Ok(mut request) = server.recv() {
            let mut body = String::new();
            if request.as_reader().read_to_string(&mut body).is_err() {
                return;
            }
            let asked: Value = serde_json::from_str(&body).unwrap_or_default();
            let all = asked["messages"].to_string();
            let reply = if all.contains("You are alice, a teammate") {
                if all.contains("USER-NOTE") {
                    sse(json!({"content": "ALICE-GOT-IT"}), "stop")
                } else {
                    sse(json!({"content": "ALICE-FIRST"}), "stop")
                }
            } else if all.contains("spawn_teammate") && all.contains("\"role\":\"tool\"") {
                sse(json!({"content": "LEAD-DONE"}), "stop")
            } else {
                let call = json!({"index": 0, "id": "call_0", "type": "function", "function": {
                    "name": "spawn_teammate",
                    "arguments": json!({"name": "alice", "prompt": "WORK"}).to_string()
                }});
                sse(json!({"tool_calls": [call]}), "tool_calls")
            };
            let header =
                tiny_http::Header::from_bytes("Content-Type", "text/event-stream").expect("header");
            let _ = request.respond(tiny_http::Response::new(
                tiny_http::StatusCode(200),
                vec![header],
                std::io::Cursor::new(reply.into_bytes()),
                None,
                None,
            ));
        }
    });
    format!("http://{addr}/v1")
}

#[tokio::test(flavor = "multi_thread")]
async fn the_chat_views_a_teammate_and_writes_to_it() {
    let temp = tempfile::tempdir().expect("temp");
    let home = temp.path().join("home");
    let workspace = temp.path().join("work");
    std::fs::create_dir_all(&home).expect("home");
    std::fs::create_dir_all(&workspace).expect("work");
    // SAFETY: the other tests here use the echo provider, which reads none
    // of these.
    unsafe {
        std::env::set_var("RAMHARNESS_AGENT_TEAMS", "1");
        std::env::set_var("RAMHARNESS_NO_SNAPSHOT", "1");
    }
    let server = Arc::new(
        ram_server::Server::new(
            ram_server::ServerConfig::new(temp.path().join("root"), &workspace)
                .with_provider(ram_server::ProviderSpec::Chat {
                    name: "compatible",
                    base_url: team_model(),
                    model: "scripted".to_string(),
                    key_env: None,
                    key_required: false,
                })
                .with_trust(ram_policy::ProjectTrust::Trusted)
                .with_checkpoints(false),
        )
        .expect("server"),
    );
    let info = server
        .handle("session/start", Some(json!({})), &ram_server::NullNotifier)
        .await
        .expect("start");
    let lead = info["session_id"].as_str().unwrap().to_string();
    let (tx, rx) = mpsc::unbounded_channel();
    let (keys, asked, session) = (tx.clone(), server.clone(), lead.clone());
    tokio::spawn(async move {
        // Alice's turns that ended, once she is there and has nothing to do.
        let ended = async || {
            let params = json!({"session_id": session});
            let team = asked
                .handle("team/list", Some(params), &ram_server::NullNotifier)
                .await
                .ok()?;
            let alice = team["members"].get(0)?;
            let params = json!({"session_id": alice["session_id"]});
            let log = asked
                .handle("session/events", Some(params), &ram_server::NullNotifier)
                .await
                .ok()?;
            let ended = (log["events"].as_array()?.iter())
                .filter(|event| event["kind"] == "turn.completed")
                .count();
            (alice["working"] == false).then_some(ended)
        };
        // The chat looks at the team now and then: give it time for that too.
        let pause = std::time::Duration::from_millis(2500);
        while ended().await.unwrap_or(0) < 1 {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        tokio::time::sleep(pause).await;
        let _ = keys.send(UiEvent::Key(KeyEvent::new(
            KeyCode::Down,
            KeyModifiers::SHIFT,
        )));
        for k in typed("USER-NOTE").into_iter().chain([key(KeyCode::Enter)]) {
            let _ = keys.send(UiEvent::Key(k));
        }
        while ended().await.unwrap_or(0) < 2 {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        tokio::time::sleep(pause).await;
        // A turn that still runs ignores the key.
        while keys.send(UiEvent::Key(ctrl('d'))).is_ok() {
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
    });
    let mut ui = ui();
    tokio::time::timeout(
        std::time::Duration::from_secs(90),
        super::run_loop(
            server.clone(),
            lead,
            &mut ui,
            tx,
            rx,
            Some("go".to_string()),
            super::Extras {
                status_line: None,
                display: None,
            },
        ),
    )
    .await
    .expect("the loop ends");
    server.shutdown().await;
    let shown = screen(ui);
    for expected in [
        "LEAD-DONE",
        "viewing alice",
        "→ alice: USER-NOTE",
        "alice │ ▶ [message from user] USER-NOTE",
        "alice │ ALICE-GOT-IT",
        "alice │ ✓ done; idle",
    ] {
        assert!(shown.contains(expected), "{expected:?} in:\n{shown}");
    }
    // The first look showed alice's latest turn, before the message.
    let first = shown.find("alice │ ALICE-FIRST").expect("her turn so far");
    assert!(
        first < shown.find("→ alice: USER-NOTE").unwrap_or(0),
        "{shown}"
    );
}

#[test]
fn tool_summaries_say_what_a_person_wants_to_know() {
    use super::ui::tool_summary;
    let read = "calc.py (lines 1-6 of 6)\n     1\tdef add(a, b):\n";
    assert_eq!(tool_summary("read", read, true).as_deref(), Some("6 lines"));
    let part = "big.py (lines 1-200 of 900)\n";
    assert_eq!(
        tool_summary("read", part, true).as_deref(),
        Some("lines 1-200 of 900")
    );
    let passed = "exit=0 duration=88ms backend=mxc\nTESTS PASSED\n";
    assert_eq!(
        tool_summary("pwsh", passed, true).as_deref(),
        Some("TESTS PASSED")
    );
    let quiet = "exit=0 duration=5ms backend=mxc\n";
    assert_eq!(
        tool_summary("bash", quiet, true).as_deref(),
        Some("done, no output")
    );
    let failed = "exit=1 duration=80ms backend=mxc\nstderr:\nTraceback\nNameError: x\n  in add\ncommand_failed: `pwsh` exited with code 1\nRemedy: retry\n";
    assert_eq!(
        tool_summary("pwsh", failed, false).as_deref(),
        Some("exit 1 · NameError: x")
    );
    assert_eq!(tool_summary("grep", "a.py:1: x", true), None);
}

#[test]
fn styled_text_wraps_at_spaces_and_skips_escapes() {
    use super::style::wrap;
    assert_eq!(
        wrap("alpha beta gamma delta", 11),
        vec!["alpha beta", "gamma delta"]
    );
    let styled = "a \x1b[1mbold\x1b[0m word here";
    let parts = wrap(styled, 9);
    assert_eq!(parts[0], "a \x1b[1mbold\x1b[0m");
    assert_eq!(parts[1], "word here");
    assert_eq!(wrap("abcdefghijkl", 8), vec!["abcdefgh", "ijkl"]);
}

#[test]
fn a_scheduled_turn_is_shown_as_its_own_turn_and_releases_queued_prompts() {
    let mut ui = ui();
    let event = |kind: &str, payload: Value| json!({"kind": kind, "payload": payload});
    ui.background_event(&event(
        "turn.started",
        json!({"turn_id": "t9", "prompt": "[scheduled job-1] check the build"}),
    ));
    assert!(ui.running(), "the scheduled turn shows as running");
    ui.background_event(&event(
        "item.started",
        json!({"item_id": "m", "item_type": "message", "turn_id": "t9"}),
    ));
    ui.background_event(&event(
        "item.delta",
        json!({"item_id": "m", "delta": "The build is green.\n", "turn_id": "t9"}),
    ));
    // A prompt typed meanwhile steers the scheduled turn, as during any turn.
    let steer = press(&mut ui, typed("thanks"));
    assert!(steer.is_empty());
    let actions = ui.background_event(&event(
        "turn.completed",
        json!({"turn_id": "t9", "usage": {"total_tokens": 1200}}),
    ));
    assert!(!ui.running(), "the turn ended");
    assert!(actions.is_empty(), "{actions:?}");
    let shown = screen(ui);
    assert!(
        shown.contains("◷ [scheduled job-1] check the build"),
        "{shown}"
    );
    assert!(shown.contains("The build is green."), "{shown}");
    assert!(shown.contains("✓ Worked"), "{shown}");
}

#[test]
fn the_end_of_some_other_turn_does_not_end_the_scheduled_one() {
    let mut ui = ui();
    let event = |kind: &str, payload: Value| json!({"kind": kind, "payload": payload});
    ui.background_event(&event(
        "turn.started",
        json!({"turn_id": "t1", "prompt": "[scheduled job-2] ping"}),
    ));
    ui.background_event(&event("turn.completed", json!({"turn_id": "other"})));
    assert!(ui.running());
    ui.background_event(&event(
        "turn.failed",
        json!({"turn_id": "t1", "error": "provider down"}),
    ));
    assert!(!ui.running());
    assert!(screen(ui).contains("provider down"));
}

#[test]
fn a_reply_cut_short_says_so_when_the_turn_ends() {
    let shown = |finish_reason: &str| {
        let mut ui = ui();
        ui.background_event(
            &json!({"kind": "turn.started", "payload": {"turn_id": "t1", "prompt": "write"}}),
        );
        ui.event(&json!({"kind": "model.call", "payload": {
            "turn_id": "t1", "text": "Once upon", "finish_reason": finish_reason,
            "usage": {"total_tokens": 10}
        }}));
        ui.turn_done(Ok(json!({"usage": {"total_tokens": 10}})));
        screen(ui)
    };
    let cut = shown("length");
    assert!(
        cut.contains("cut short") && cut.contains("output limit"),
        "{cut}"
    );
    assert!(shown("repetition").contains("repeating itself"));
    let ordinary = shown("stop");
    assert!(
        !ordinary.contains("cut short") && !ordinary.contains("⚠"),
        "{ordinary}"
    );
}

#[test]
fn offers_are_taken_with_enter_and_sessions_open_at_once() {
    let mut ui = ui();
    ui.offers.files = vec!["src/main.rs".to_string()];
    let mut keys = typed("read @mai");
    keys.push(key(KeyCode::Enter));
    keys.extend(typed("now"));
    keys.push(key(KeyCode::Enter));
    assert_eq!(
        press(&mut ui, keys),
        vec![Action::Prompt(
            "read @src/main.rs now".to_string(),
            Vec::new()
        )]
    );
    ui.turn_done(Ok(json!({})));

    // Ctrl+R finds it again; it can be changed before it is sent.
    let mut keys = vec![KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL)];
    keys.extend(typed("MAIN"));
    keys.push(key(KeyCode::Enter));
    keys.extend(typed(" again"));
    keys.push(key(KeyCode::Enter));
    assert_eq!(
        press(&mut ui, keys),
        vec![Action::Prompt(
            "read @src/main.rs now again".to_string(),
            Vec::new()
        )]
    );
    ui.turn_done(Ok(json!({})));

    ui.offer_sessions(vec![
        ("01ab".to_string(), "Fix the login".to_string()),
        ("01cd".to_string(), "Write docs".to_string()),
    ]);
    assert_eq!(
        press(&mut ui, vec![key(KeyCode::Down), key(KeyCode::Enter)]),
        vec![Action::Resume("01cd".to_string())]
    );
}

#[test]
fn a_search_says_what_it_looks_for_and_where() {
    let words = |arguments| super::ui::summarize(&arguments);
    assert_eq!(words(json!({"pattern": "main", "path": "."})), "main");
    assert_eq!(
        words(json!({"pattern": "main", "path": "src", "include": "*.rs"})),
        "main in src, *.rs"
    );
}
