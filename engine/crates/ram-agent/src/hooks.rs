//! Hooks: user commands run at fixed points of a turn (ADR 0021).
//!
//! The settings shape is Claude Code's:
//!
//! ```json
//! {"hooks": {"PreToolUse": [{"matcher": "write|edit",
//!                            "hooks": [{"type": "command", "command": "...", "timeout": 30}]}]}}
//! ```
//!
//! A command gets one JSON object on stdin and answers with its exit code:
//! 0 is success, 2 blocks (stderr is the reason), anything else is an error
//! that is reported to the user and otherwise ignored. On exit 0, stdout may
//! be a JSON object with `decision: "block"` and `reason`, or for
//! `PreToolUse` `hookSpecificOutput.permissionDecision: "deny"` with
//! `permissionDecisionReason`; `UserPromptSubmit` stdout that is not JSON is
//! added to the conversation as context.
//!
//! Settings are read from `.ramharness/settings.json` and
//! `.ramharness/settings.local.json`, in the home folder and, for a trusted
//! workspace, in the workspace. Hooks in Claude Code's own settings are not
//! read: they are written for Claude Code's tool names and inputs.

use std::path::Path;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use serde_json::Value;
use serde_json::json;
use tokio::io::AsyncWriteExt;

/// When a hook runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookEvent {
    /// Before a tool call; can refuse it.
    PreToolUse,
    /// After a tool call completed; can add a note to its result.
    PostToolUse,
    /// Before the model sees a prompt; can refuse it or add context.
    UserPromptSubmit,
    /// When the model gives its final answer; can send it back to work.
    Stop,
    /// When a subagent gives its final answer; can send it back to work.
    SubagentStop,
    /// At the first turn a session runs in this process (`startup` or
    /// `resume`); can add context.
    SessionStart,
    /// Before older context is summarized (`auto`); cannot stop it.
    PreCompact,
    /// When a call waits for the user's approval; runs without waiting.
    Notification,
}

impl HookEvent {
    pub const ALL: [HookEvent; 8] = [
        HookEvent::PreToolUse,
        HookEvent::PostToolUse,
        HookEvent::UserPromptSubmit,
        HookEvent::Stop,
        HookEvent::SubagentStop,
        HookEvent::SessionStart,
        HookEvent::PreCompact,
        HookEvent::Notification,
    ];

    pub fn name(self) -> &'static str {
        match self {
            HookEvent::PreToolUse => "PreToolUse",
            HookEvent::PostToolUse => "PostToolUse",
            HookEvent::UserPromptSubmit => "UserPromptSubmit",
            HookEvent::Stop => "Stop",
            HookEvent::SubagentStop => "SubagentStop",
            HookEvent::SessionStart => "SessionStart",
            HookEvent::PreCompact => "PreCompact",
            HookEvent::Notification => "Notification",
        }
    }

    /// Events whose `matcher` is read: the tool name, the session start's
    /// source, or the compaction trigger.
    fn uses_matcher(self) -> bool {
        matches!(
            self,
            HookEvent::PreToolUse
                | HookEvent::PostToolUse
                | HookEvent::SessionStart
                | HookEvent::PreCompact
        )
    }
}

/// One configured command.
#[derive(Debug, Clone)]
struct HookCommand {
    event: HookEvent,
    /// Matches the whole tool name; `None` matches every tool.
    matcher: Option<regex_lite::Regex>,
    command: String,
    timeout: Duration,
    /// Extra environment: a plugin's `CLAUDE_PLUGIN_ROOT` and friends.
    env: Vec<(String, String)>,
}

/// What the hooks for one event decided.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HookOutcome {
    /// Set when a hook blocked: its reason.
    pub blocked: Option<String>,
    /// Text to add to the conversation (`UserPromptSubmit` context).
    pub context: Vec<String>,
}

/// The hooks of a session.
#[derive(Debug, Clone, Default)]
pub struct Hooks {
    commands: Vec<HookCommand>,
    /// The workspace: the commands' working directory.
    cwd: PathBuf,
    /// A subagent's hooks: `Stop` commands came from `SubagentStop` and are
    /// told so.
    subagent: bool,
}

/// The default time a command may run.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(60);

impl Hooks {
    /// Reads the settings files: home first, then (when `trusted`) the
    /// workspace. Problems are returned as notes, never as errors.
    pub fn discover(workspace: &Path, home: Option<&Path>, trusted: bool) -> (Self, Vec<String>) {
        let mut files = Vec::new();
        if let Some(home) = home {
            files.push(home.join(".ramharness").join("settings.json"));
            files.push(home.join(".ramharness").join("settings.local.json"));
        }
        let workspace_files = [
            workspace.join(".ramharness").join("settings.json"),
            workspace.join(".ramharness").join("settings.local.json"),
        ];
        let mut notes = Vec::new();
        if trusted {
            files.extend(workspace_files);
        } else if workspace_files.iter().any(|file| file.is_file()) {
            notes.push("workspace hooks are ignored until the workspace is trusted".to_string());
        }
        let mut hooks = Self {
            commands: Vec::new(),
            cwd: workspace.to_path_buf(),
            subagent: false,
        };
        for file in files {
            let Ok(text) = std::fs::read_to_string(&file) else {
                continue;
            };
            match serde_json::from_str::<Value>(&text) {
                Ok(settings) => {
                    notes.extend(
                        hooks
                            .add_settings(&settings)
                            .into_iter()
                            .map(|note| format!("{}: {note}", file.display())),
                    );
                }
                Err(err) => notes.push(format!("{}: not valid JSON ({err})", file.display())),
            }
        }
        // Plugin hooks: the plugin's variables expanded in the commands and
        // set in the process's environment.
        for plugin in crate::plugins::discover(home) {
            let vars = plugin.vars(workspace);
            for table in plugin.hook_tables() {
                let table = crate::plugins::expand_json(&table, &vars);
                notes.extend(
                    hooks
                        .add_table(&table, &vars)
                        .into_iter()
                        .map(|note| format!("plugin {}: {note}", plugin.name)),
                );
            }
        }
        (hooks, notes)
    }

    /// Hooks from one settings object; returns notes on entries it skipped.
    pub fn from_settings(workspace: &Path, settings: &Value) -> (Self, Vec<String>) {
        let mut hooks = Self {
            commands: Vec::new(),
            cwd: workspace.to_path_buf(),
            subagent: false,
        };
        let notes = hooks.add_settings(settings);
        (hooks, notes)
    }

    fn add_settings(&mut self, settings: &Value) -> Vec<String> {
        match settings.get("hooks") {
            Some(table) => self.add_table(table, &[]),
            None => Vec::new(),
        }
    }

    /// Adds an event table (`{"PreToolUse": [...]}`).
    fn add_table(&mut self, table: &Value, env: &[(String, String)]) -> Vec<String> {
        let mut notes = Vec::new();
        let Some(table) = table.as_object() else {
            return notes;
        };
        for (name, groups) in table {
            let Some(event) = HookEvent::ALL.into_iter().find(|e| e.name() == name) else {
                notes.push(format!("unsupported hook event {name:?}"));
                continue;
            };
            for group in groups.as_array().into_iter().flatten() {
                let pattern = group
                    .get("matcher")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|p| !p.is_empty() && *p != "*");
                let matcher = match pattern {
                    Some(pattern) if event.uses_matcher() => {
                        match regex_lite::Regex::new(&format!("^(?:{pattern})$")) {
                            Ok(regex) => Some(regex),
                            Err(err) => {
                                notes.push(format!("bad matcher {pattern:?}: {err}"));
                                continue;
                            }
                        }
                    }
                    _ => None,
                };
                for hook in group
                    .get("hooks")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    let kind = hook
                        .get("type")
                        .and_then(Value::as_str)
                        .unwrap_or("command");
                    let command = hook.get("command").and_then(Value::as_str).unwrap_or("");
                    if kind != "command" || command.trim().is_empty() {
                        notes.push(format!("{name}: only hooks of type \"command\" are run"));
                        continue;
                    }
                    let timeout = hook
                        .get("timeout")
                        .and_then(Value::as_u64)
                        .map(Duration::from_secs)
                        .unwrap_or(DEFAULT_TIMEOUT);
                    self.commands.push(HookCommand {
                        event,
                        matcher: matcher.clone(),
                        command: command.to_string(),
                        timeout,
                        env: env.to_vec(),
                    });
                }
            }
        }
        notes
    }

    /// The hooks a subagent runs: tool hooks, `PreCompact` and
    /// `Notification` as they are, and `SubagentStop` in place of `Stop`.
    /// The parent's prompt, start and stop hooks belong to the parent's turn.
    pub fn for_subagent(mut self) -> Self {
        self.commands.retain_mut(|command| match command.event {
            HookEvent::PreToolUse
            | HookEvent::PostToolUse
            | HookEvent::PreCompact
            | HookEvent::Notification => true,
            HookEvent::SubagentStop => {
                command.event = HookEvent::Stop;
                true
            }
            HookEvent::UserPromptSubmit | HookEvent::Stop | HookEvent::SessionStart => false,
        });
        self.subagent = true;
        self
    }

    /// The name hooks are told for `event`.
    fn event_name(&self, event: HookEvent) -> &'static str {
        if self.subagent && event == HookEvent::Stop {
            HookEvent::SubagentStop.name()
        } else {
            event.name()
        }
    }

    /// Each configured command as (event, matcher, command, timeout in
    /// seconds), in the order they run.
    pub fn describe(&self) -> Vec<(&'static str, Option<String>, String, u64)> {
        self.commands
            .iter()
            .map(|hook| {
                (
                    hook.event.name(),
                    hook.matcher.as_ref().map(|matcher| {
                        let anchored = matcher.as_str();
                        anchored
                            .strip_prefix("^(?:")
                            .and_then(|inner| inner.strip_suffix(")$"))
                            .unwrap_or(anchored)
                            .to_string()
                    }),
                    hook.command.clone(),
                    hook.timeout.as_secs(),
                )
            })
            .collect()
    }

    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }

    /// Whether any hook runs for `event` (and `tool`, for tool events).
    pub fn has(&self, event: HookEvent, tool: Option<&str>) -> bool {
        self.matching(event, tool).next().is_some()
    }

    fn matching<'a>(
        &'a self,
        event: HookEvent,
        tool: Option<&'a str>,
    ) -> impl Iterator<Item = &'a HookCommand> + 'a {
        self.commands.iter().filter(move |command| {
            command.event == event
                && match (&command.matcher, tool) {
                    (Some(matcher), Some(tool)) => matcher.is_match(tool),
                    _ => true,
                }
        })
    }

    /// Runs the hooks for `event` in order. `input` holds the event's own
    /// fields; the common ones are added. The first block stops the rest.
    pub async fn run(&self, event: HookEvent, tool: Option<&str>, mut input: Value) -> HookOutcome {
        let mut outcome = HookOutcome::default();
        if let Some(object) = input.as_object_mut() {
            object.insert("hook_event_name".to_string(), json!(self.event_name(event)));
            object.insert("cwd".to_string(), json!(self.cwd.to_string_lossy()));
        }
        let stdin = input.to_string();
        for command in self.matching(event, tool) {
            match run_command(command, &self.cwd, &stdin).await {
                Ok((code, stdout, stderr)) => {
                    if code == Some(2) {
                        outcome.blocked = Some(reason_or(stderr.trim(), event));
                        return outcome;
                    }
                    if code != Some(0) {
                        eprintln!(
                            "ramharness: {} hook `{}` failed ({}): {}",
                            self.event_name(event),
                            command.command,
                            code.map_or("killed".to_string(), |c| format!("exit {c}")),
                            stderr.trim()
                        );
                        continue;
                    }
                    let stdout = stdout.trim();
                    match serde_json::from_str::<Value>(stdout) {
                        Ok(answer) if answer.is_object() => {
                            if let Some(reason) = blocked_by(&answer, event) {
                                outcome.blocked = Some(reason_or(&reason, event));
                                return outcome;
                            }
                            if let Some(context) = answer
                                .pointer("/hookSpecificOutput/additionalContext")
                                .and_then(Value::as_str)
                                .filter(|text| !text.trim().is_empty())
                            {
                                outcome.context.push(context.trim().to_string());
                            }
                        }
                        _ => {
                            if matches!(
                                event,
                                HookEvent::UserPromptSubmit | HookEvent::SessionStart
                            ) && !stdout.is_empty()
                            {
                                outcome.context.push(stdout.to_string());
                            }
                        }
                    }
                }
                Err(err) => eprintln!(
                    "ramharness: {} hook `{}` did not run: {err}",
                    self.event_name(event),
                    command.command
                ),
            }
        }
        outcome
    }
}

fn blocked_by(answer: &Value, event: HookEvent) -> Option<String> {
    let text = |pointer: &str| {
        answer
            .pointer(pointer)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    if event == HookEvent::PreToolUse
        && answer
            .pointer("/hookSpecificOutput/permissionDecision")
            .and_then(Value::as_str)
            == Some("deny")
    {
        return Some(text("/hookSpecificOutput/permissionDecisionReason"));
    }
    if answer.get("decision").and_then(Value::as_str) == Some("block") {
        return Some(text("/reason"));
    }
    if answer.get("continue").and_then(Value::as_bool) == Some(false) {
        return Some(text("/stopReason"));
    }
    None
}

fn reason_or(reason: &str, event: HookEvent) -> String {
    if reason.is_empty() {
        format!("a {} hook said no", event.name())
    } else {
        reason.to_string()
    }
}

async fn run_command(
    command: &HookCommand,
    cwd: &Path,
    stdin: &str,
) -> std::io::Result<(Option<i32>, String, String)> {
    #[cfg(windows)]
    let mut process = {
        // `/S` strips the outer quotes and runs the rest as written; Rust's
        // own quoting would turn inner quotes into `\"`, which cmd keeps.
        let mut process = tokio::process::Command::new("cmd");
        process.raw_arg(format!("/D /S /C \"{}\"", command.command));
        process
    };
    #[cfg(not(windows))]
    let mut process = {
        let mut process = tokio::process::Command::new("sh");
        process.arg("-c").arg(&command.command);
        process
    };
    process
        .current_dir(cwd)
        .env("RAMHARNESS_PROJECT_DIR", cwd)
        .env("CLAUDE_PROJECT_DIR", cwd)
        .envs(command.env.iter().map(|(key, value)| (key, value)))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = process.spawn()?;
    if let Some(mut pipe) = child.stdin.take() {
        // A hook that ignores stdin may close it early; that is fine.
        let _ = pipe.write_all(stdin.as_bytes()).await;
    }
    match tokio::time::timeout(command.timeout, child.wait_with_output()).await {
        Ok(output) => {
            let output = output?;
            Ok((
                output.status.code(),
                String::from_utf8_lossy(&output.stdout).into_owned(),
                String::from_utf8_lossy(&output.stderr).into_owned(),
            ))
        }
        Err(_) => Err(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            format!("no answer within {} s", command.timeout.as_secs()),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hooks(settings: Value) -> Hooks {
        let (hooks, notes) = Hooks::from_settings(Path::new("."), &settings);
        assert!(notes.is_empty(), "{notes:?}");
        hooks
    }

    #[tokio::test]
    async fn a_subagent_runs_subagent_stop_in_place_of_stop() {
        let echo_input = if cfg!(windows) {
            "more 1>&2 & exit /b 2"
        } else {
            "cat >&2; exit 2"
        };
        let parent = if cfg!(windows) {
            "echo parent 1>&2 & exit /b 2"
        } else {
            "echo parent >&2; exit 2"
        };
        let hooks = hooks(json!({"hooks": {
            "Stop": [{"hooks": [{"type": "command", "command": parent}]}],
            "SubagentStop": [{"hooks": [{"type": "command", "command": echo_input}]}],
            "SessionStart": [{"hooks": [{"type": "command", "command": "echo hi"}]}],
            "Notification": [{"hooks": [{"type": "command", "command": "echo hi"}]}],
        }}));
        let parent_outcome = hooks.run(HookEvent::Stop, None, json!({})).await;
        assert_eq!(parent_outcome.blocked.as_deref(), Some("parent"));

        let child = hooks.for_subagent();
        let events: Vec<&str> = child
            .describe()
            .into_iter()
            .map(|(event, ..)| event)
            .collect();
        assert_eq!(events, vec!["Notification", "Stop"]);
        let blocked = child
            .run(HookEvent::Stop, None, json!({}))
            .await
            .blocked
            .expect("blocked");
        let input: Value = serde_json::from_str(blocked.trim()).expect("json");
        assert_eq!(input["hook_event_name"], "SubagentStop");
    }

    #[test]
    fn session_start_and_pre_compact_match_their_source() {
        let hooks = hooks(json!({"hooks": {
            "SessionStart": [{"matcher": "startup|clear", "hooks": [{"type": "command", "command": "x"}]}],
            "PreCompact": [{"matcher": "manual", "hooks": [{"type": "command", "command": "x"}]}],
        }}));
        assert!(hooks.has(HookEvent::SessionStart, Some("startup")));
        assert!(!hooks.has(HookEvent::SessionStart, Some("resume")));
        assert!(!hooks.has(HookEvent::PreCompact, Some("auto")));
    }

    #[test]
    fn matchers_match_whole_tool_names() {
        let hooks = hooks(json!({"hooks": {"PreToolUse": [
            {"matcher": "write|edit", "hooks": [{"type": "command", "command": "x"}]},
            {"matcher": "mcp__.*", "hooks": [{"type": "command", "command": "y"}]}
        ]}}));
        assert!(hooks.has(HookEvent::PreToolUse, Some("write")));
        assert!(hooks.has(HookEvent::PreToolUse, Some("mcp__notes__lookup")));
        assert!(!hooks.has(HookEvent::PreToolUse, Some("rewrite")));
        assert!(!hooks.has(HookEvent::PostToolUse, Some("write")));
    }

    #[test]
    fn a_missing_or_star_matcher_matches_every_tool() {
        let hooks = hooks(json!({"hooks": {
            "PostToolUse": [{"matcher": "*", "hooks": [{"command": "x"}]}],
            "Stop": [{"hooks": [{"type": "command", "command": "y"}]}]
        }}));
        assert!(hooks.has(HookEvent::PostToolUse, Some("anything")));
        assert!(hooks.has(HookEvent::Stop, None));
    }

    #[test]
    fn unknown_events_and_bad_entries_become_notes() {
        let (hooks, notes) = Hooks::from_settings(
            Path::new("."),
            &json!({"hooks": {
                "SessionEnd": [{"hooks": [{"command": "x"}]}],
                "PreToolUse": [{"matcher": "(", "hooks": [{"command": "x"}]},
                               {"hooks": [{"type": "prompt", "prompt": "p"}]}]
            }}),
        );
        assert!(hooks.is_empty());
        assert_eq!(notes.len(), 3, "{notes:?}");
    }

    #[test]
    fn json_answers_block_in_each_form() {
        let deny = json!({"hookSpecificOutput": {"permissionDecision": "deny",
            "permissionDecisionReason": "no writes to .env"}});
        assert_eq!(
            blocked_by(&deny, HookEvent::PreToolUse).as_deref(),
            Some("no writes to .env")
        );
        assert_eq!(blocked_by(&deny, HookEvent::Stop), None);
        let block = json!({"decision": "block", "reason": "run the tests first"});
        assert_eq!(
            blocked_by(&block, HookEvent::Stop).as_deref(),
            Some("run the tests first")
        );
        assert_eq!(
            blocked_by(&json!({"decision": "approve"}), HookEvent::Stop),
            None
        );
    }

    #[tokio::test]
    async fn exit_codes_and_output_decide() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (echo_block, echo_context) = if cfg!(windows) {
            ("echo careful 1>&2 & exit /b 2", "echo the build is green")
        } else {
            ("echo careful >&2; exit 2", "echo the build is green")
        };
        let (block, _) = Hooks::from_settings(
            dir.path(),
            &json!({"hooks": {"PreToolUse": [{"hooks": [{"command": echo_block}]}]}}),
        );
        let outcome = block
            .run(
                HookEvent::PreToolUse,
                Some("shell"),
                json!({"tool_name": "shell"}),
            )
            .await;
        assert_eq!(outcome.blocked.as_deref(), Some("careful"));

        let (context, _) = Hooks::from_settings(
            dir.path(),
            &json!({"hooks": {"UserPromptSubmit": [{"hooks": [{"command": echo_context}]}]}}),
        );
        let outcome = context
            .run(HookEvent::UserPromptSubmit, None, json!({"prompt": "hi"}))
            .await;
        assert_eq!(outcome.blocked, None);
        assert_eq!(outcome.context, vec!["the build is green".to_string()]);
    }
}
