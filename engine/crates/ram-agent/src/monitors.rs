//! Plugin monitors: background commands whose output the model hears
//! (Claude Code's `experimental.monitors`, ADR 0039).
//!
//! ```json
//! [{"name": "deploy-status", "command": "\"${CLAUDE_PLUGIN_ROOT}/watch.sh\"",
//!   "description": "Deployment status", "when": "always"}]
//! ```
//!
//! A monitor is a shell command in the session's working directory that
//! keeps running. Each line it prints becomes a note the model reads before
//! its next step, `[monitor plugin:name] line`, logged like every note. A
//! monitor with `when: "always"` (the default) starts at the session's first
//! turn; `"on-skill-invoke:<skill>"` starts the first time that skill loads.
//! The command may use `${CLAUDE_PLUGIN_ROOT}`, `${CLAUDE_PLUGIN_DATA}` and
//! `${CLAUDE_PROJECT_DIR}`, and gets no extra environment. Monitors stop,
//! with every process they started, when the session's provider is dropped.
//!
//! As in Claude Code, `exec` (the non-interactive mode) and subagents do not
//! run monitors; `run` and `serve` do.

use std::collections::VecDeque;
use std::io::BufRead;
use std::path::Path;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::Mutex;

use serde_json::Value;

/// Lines kept for the model between steps; older ones are counted, not kept.
const MAX_PENDING_LINES: usize = 200;
/// A longer line is cut here.
const MAX_LINE_CHARS: usize = 2_000;

/// When a monitor starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum When {
    /// At the session's first turn.
    Always,
    /// The first time this skill loads (`skill` or `plugin:skill`).
    OnSkill(String),
}

/// One monitor a plugin declares.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonitorSpec {
    /// `plugin:name`.
    pub id: String,
    pub plugin: String,
    pub description: String,
    /// The shell command, with the plugin's path variables filled in.
    pub command: String,
    pub when: When,
}

/// The monitors of the user's plugins, with notes on entries skipped.
pub fn discover(workspace: &Path, home: Option<&Path>) -> (Vec<MonitorSpec>, Vec<String>) {
    let mut specs: Vec<MonitorSpec> = Vec::new();
    let mut notes = Vec::new();
    for plugin in crate::plugins::discover(home) {
        let vars = plugin.path_vars(workspace);
        for entry in plugin.monitor_entries() {
            match parse(&plugin.name, &entry, &vars) {
                Ok(spec) if specs.iter().any(|known| known.id == spec.id) => {
                    notes.push(format!(
                        "{}: a monitor of that name already exists",
                        spec.id
                    ));
                }
                Ok(spec) => specs.push(spec),
                Err(reason) => notes.push(format!("plugin {}: {reason}", plugin.name)),
            }
        }
    }
    (specs, notes)
}

fn parse(plugin: &str, entry: &Value, vars: &[(String, String)]) -> Result<MonitorSpec, String> {
    let text = |key: &str| {
        entry
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
    };
    let name = text("name").ok_or("a monitor needs a `name`")?;
    let command = text("command").ok_or_else(|| format!("monitor {name} needs a `command`"))?;
    let description =
        text("description").ok_or_else(|| format!("monitor {name} needs a `description`"))?;
    if command.contains("${user_config.") {
        return Err(format!(
            "monitor {name}: a monitor command cannot use ${{user_config.*}}"
        ));
    }
    let when = match text("when").unwrap_or("always") {
        "always" => When::Always,
        other => match other.strip_prefix("on-skill-invoke:") {
            Some(skill) if !skill.trim().is_empty() => When::OnSkill(skill.trim().to_string()),
            _ => return Err(format!("monitor {name}: unknown `when` {other:?}")),
        },
    };
    Ok(MonitorSpec {
        id: format!("{plugin}:{name}"),
        plugin: plugin.to_string(),
        description: description.to_string(),
        command: crate::plugins::expand(command, vars),
        when,
    })
}

/// What the monitors printed since the model last read it.
#[derive(Debug, Default)]
struct Feed {
    lines: VecDeque<String>,
    dropped: usize,
}

/// The running monitors of one session.
pub struct Monitors {
    specs: Vec<MonitorSpec>,
    cwd: PathBuf,
    feed: Arc<Mutex<Feed>>,
    /// The ids started so far, and the guards that end their process trees.
    started: Mutex<Vec<(String, Option<ram_sandbox::process::ProcessGuard>)>>,
}

impl std::fmt::Debug for Monitors {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Monitors({})", self.specs.len())
    }
}

impl Monitors {
    pub fn new(specs: Vec<MonitorSpec>, cwd: &Path) -> Self {
        Self {
            specs,
            cwd: cwd.to_path_buf(),
            feed: Arc::new(Mutex::new(Feed::default())),
            started: Mutex::new(Vec::new()),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.specs.is_empty()
    }

    /// Starts the `always` monitors not yet running.
    pub fn start_always(&self) {
        let due: Vec<MonitorSpec> = self
            .specs
            .iter()
            .filter(|spec| spec.when == When::Always)
            .cloned()
            .collect();
        for spec in due {
            self.start(&spec);
        }
    }

    /// Starts the monitors waiting for `skill` (as loaded: `plugin:skill`
    /// for a plugin's skill).
    pub fn skill_loaded(&self, skill: &str) {
        let due: Vec<MonitorSpec> = self
            .specs
            .iter()
            .filter(|spec| match &spec.when {
                When::OnSkill(name) => skill == name || skill == format!("{}:{name}", spec.plugin),
                When::Always => false,
            })
            .cloned()
            .collect();
        for spec in due {
            self.start(&spec);
        }
    }

    /// The lines printed since the last call, as one note; `None` when
    /// there are none.
    pub fn take_output(&self) -> Option<String> {
        let mut feed = self
            .feed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if feed.lines.is_empty() {
            return None;
        }
        let mut text = String::new();
        if feed.dropped > 0 {
            text.push_str(&format!(
                "[monitors] {} earlier lines were dropped\n",
                feed.dropped
            ));
            feed.dropped = 0;
        }
        let lines: Vec<String> = feed.lines.drain(..).collect();
        text.push_str(&lines.join("\n"));
        Some(text)
    }

    fn start(&self, spec: &MonitorSpec) {
        {
            let mut started = self
                .started
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if started.iter().any(|(id, _)| *id == spec.id) {
                return;
            }
            started.push((spec.id.clone(), None));
        }
        let guard = match spawn(spec, &self.cwd, &self.feed) {
            Ok(guard) => Some(guard),
            Err(err) => {
                push(
                    &self.feed,
                    format!("[monitor {}] did not start: {err}", spec.id),
                );
                None
            }
        };
        let mut started = self
            .started
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(slot) = started.iter_mut().find(|(id, _)| *id == spec.id) {
            slot.1 = guard;
        }
    }
}

fn push(feed: &Mutex<Feed>, line: String) {
    let mut feed = feed
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if feed.lines.len() >= MAX_PENDING_LINES {
        feed.lines.pop_front();
        feed.dropped += 1;
    }
    feed.lines.push_back(line);
}

/// Starts one monitor; its output goes to `feed`, line by line, and its end
/// is noted there too. The guard ends its process tree when dropped.
fn spawn(
    spec: &MonitorSpec,
    cwd: &Path,
    feed: &Arc<Mutex<Feed>>,
) -> std::io::Result<ram_sandbox::process::ProcessGuard> {
    #[cfg(windows)]
    let mut command = {
        use std::os::windows::process::CommandExt;
        let mut command = std::process::Command::new("cmd");
        command.raw_arg(format!("/D /S /C \"{}\"", spec.command));
        // No console window per monitor.
        command.creation_flags(0x0800_0000);
        command
    };
    #[cfg(not(windows))]
    let mut command = {
        let mut command = std::process::Command::new("sh");
        command.arg("-c").arg(&spec.command);
        command
    };
    command
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut guard = ram_sandbox::process::ProcessGuard::new()?;
    guard.configure(&mut command);
    let mut child = command.spawn()?;
    if let Err(err) = guard.attach(&child) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(err);
    }
    let readers: Vec<std::thread::JoinHandle<()>> = [
        child
            .stdout
            .take()
            .map(|out| Box::new(out) as Box<dyn std::io::Read + Send>),
        child
            .stderr
            .take()
            .map(|err| Box::new(err) as Box<dyn std::io::Read + Send>),
    ]
    .into_iter()
    .flatten()
    .map(|stream| {
        let feed = feed.clone();
        let id = spec.id.clone();
        std::thread::spawn(move || {
            for line in std::io::BufReader::new(stream).lines() {
                let Ok(line) = line else {
                    break;
                };
                let line = line.trim_end();
                if line.trim().is_empty() {
                    continue;
                }
                let line: String = line.chars().take(MAX_LINE_CHARS).collect();
                push(&feed, format!("[monitor {id}] {line}"));
            }
        })
    })
    .collect();
    let feed = feed.clone();
    let id = spec.id.clone();
    std::thread::spawn(move || {
        let status = child.wait();
        for reader in readers {
            let _ = reader.join();
        }
        let how = match status {
            Ok(status) => status.code().map_or("was stopped".to_string(), |code| {
                format!("exited with code {code}")
            }),
            Err(err) => format!("could not be watched: {err}"),
        };
        push(&feed, format!("[monitor {id}] {how}"));
    });
    Ok(guard)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn entries_are_checked_and_their_paths_filled_in() {
        let vars = vec![("CLAUDE_PLUGIN_ROOT".to_string(), "/p".to_string())];
        let spec = parse(
            "deploy",
            &json!({"name": "status", "command": "${CLAUDE_PLUGIN_ROOT}/watch.sh",
                "description": "Deploy status", "when": "on-skill-invoke:ship"}),
            &vars,
        )
        .expect("spec");
        assert_eq!(spec.id, "deploy:status");
        assert_eq!(spec.command, "/p/watch.sh");
        assert_eq!(spec.when, When::OnSkill("ship".to_string()));
        let always = parse(
            "deploy",
            &json!({"name": "a", "command": "x", "description": "d"}),
            &vars,
        )
        .expect("spec");
        assert_eq!(always.when, When::Always);
        for (entry, needle) in [
            (json!({"command": "x", "description": "d"}), "`name`"),
            (json!({"name": "a", "description": "d"}), "`command`"),
            (json!({"name": "a", "command": "x"}), "`description`"),
            (
                json!({"name": "a", "command": "x ${user_config.k}", "description": "d"}),
                "user_config",
            ),
            (
                json!({"name": "a", "command": "x", "description": "d", "when": "sometimes"}),
                "unknown `when`",
            ),
        ] {
            let err = parse("deploy", &entry, &vars).expect_err("refused");
            assert!(err.contains(needle), "{needle}: {err}");
        }
    }

    #[test]
    fn lines_are_capped_and_the_drop_is_counted() {
        let feed = Mutex::new(Feed::default());
        for index in 0..(MAX_PENDING_LINES + 5) {
            push(&feed, format!("line {index}"));
        }
        let monitors = Monitors {
            specs: Vec::new(),
            cwd: PathBuf::from("."),
            feed: Arc::new(feed),
            started: Mutex::new(Vec::new()),
        };
        let text = monitors.take_output().expect("output");
        assert!(text.starts_with("[monitors] 5 earlier lines were dropped\nline 5\n"));
        assert!(text.ends_with(&format!("line {}", MAX_PENDING_LINES + 4)));
        assert_eq!(monitors.take_output(), None);
    }

    #[test]
    fn a_monitor_runs_once_reports_its_lines_and_its_end() {
        let dir = tempfile::tempdir().expect("dir");
        let echo = if cfg!(windows) {
            "echo first& echo second"
        } else {
            "echo first; echo second"
        };
        let spec = MonitorSpec {
            id: "p:watch".to_string(),
            plugin: "p".to_string(),
            description: "d".to_string(),
            command: echo.to_string(),
            when: When::Always,
        };
        let monitors = Monitors::new(vec![spec], dir.path());
        monitors.start_always();
        monitors.start_always();
        let mut seen = String::new();
        for _ in 0..100 {
            if let Some(text) = monitors.take_output() {
                seen.push_str(&text);
                seen.push('\n');
            }
            if seen.contains("exited") {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert_eq!(
            seen.trim(),
            "[monitor p:watch] first\n[monitor p:watch] second\n[monitor p:watch] exited with code 0"
        );
    }

    #[test]
    fn dropping_the_monitors_ends_the_whole_process_tree() {
        let dir = tempfile::tempdir().expect("dir");
        let python = if cfg!(windows) { "python" } else { "python3" };
        // The shell starts python, which keeps writing a file until killed.
        std::fs::write(
            dir.path().join("beat.py"),
            "import time, pathlib\nwhile True:\n    pathlib.Path('beat').write_text(str(time.time()))\n    time.sleep(0.1)\n",
        )
        .expect("script");
        let command = format!("{python} beat.py");
        let spec = MonitorSpec {
            id: "p:beat".to_string(),
            plugin: "p".to_string(),
            description: "d".to_string(),
            command,
            when: When::OnSkill("go".to_string()),
        };
        let monitors = Monitors::new(vec![spec], dir.path());
        monitors.start_always();
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(
            !dir.path().join("beat").exists(),
            "started before its skill"
        );
        monitors.skill_loaded("p:go");
        let beat = dir.path().join("beat");
        for _ in 0..100 {
            if beat.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(beat.exists(), "the monitor did not start");
        drop(monitors);
        std::thread::sleep(std::time::Duration::from_millis(400));
        let before = std::fs::read_to_string(&beat).expect("beat");
        std::thread::sleep(std::time::Duration::from_millis(600));
        let after = std::fs::read_to_string(&beat).expect("beat");
        assert_eq!(before, after, "the monitor's child kept running");
    }
}
