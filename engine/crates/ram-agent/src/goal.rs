//! `/goal`: a turn that goes on until its work is really done (ADR 0086).
//!
//! A reply does not end such a turn. The checks the user named run first, in
//! the session's own sandbox; then a model that did not do the work compares
//! the files with the request. What is missing goes back to the agent. The
//! turn ends when nothing is, when only the user can go on, when the time is
//! up, or when the work stands still.

use std::sync::Arc;
use std::time::Duration;
use std::time::SystemTime;

use ram_core::TokenUsage;
use serde_json::Value;

use crate::model::ChatMessage;
use crate::model::ModelClient;
use crate::model::ModelRequest;
use crate::model::StreamTarget;
use crate::model::ToolSchema;

/// Begins the last line of a goal's reply when the work is done.
pub const DONE: &str = "[goal] Done:";
/// Begins it when the work is not, whatever the reason.
pub const NOT_DONE: &str = "[goal] Not finished:";

const DEFAULT_LIMIT: Duration = Duration::from_secs(24 * 3600);
const LONGEST: Duration = Duration::from_secs(30 * 24 * 3600);
const SHORTEST: Duration = Duration::from_secs(60);

/// The time one check may take.
pub(crate) const CHECK_TIME_MS: u64 = 600_000;
/// Replies in a row that change nothing, or checks in a row that say the
/// same, before the work counts as standing still.
const STANDSTILL: u32 = 4;
/// Steps left for the reply once the time is up.
pub(crate) const STEPS_AFTER_TIME: u32 = 10;
/// The most model calls one look at the work takes.
const LOOK_STEPS: usize = 30;
const LOOK_TIME: Duration = Duration::from_secs(20 * 60);
/// What the model is shown of a check's output: its end.
const SHOWN: usize = 6000;

const LOOK: &str = "You check whether a job is really done before its worker may stop. You did not do the work, and what the worker says is a claim, not a proof. Go through what was asked point by point and look in the files with the tools; they change nothing. Look for what is missing, unfinished, a stand-in, or not what was asked. Do not ask for more than was asked, and leave out matters of taste. What the files cannot show, such as whether a command ran, take from the worker's reply and the checks named below.\n\nThen answer with JSON only:\n{\"done\": true}\n{\"done\": false, \"missing\": [\"what is missing, and where\"]}\n{\"question\": true} when the worker asks for something only the user can give or decide, and nothing useful is left to do without it.";

/// What the user typed after `/goal`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Goal {
    pub task: String,
    /// Commands that have to exit 0 (`--check`).
    pub checks: Vec<String>,
    /// When it counts as done, in the user's words (`--until`).
    pub until: Option<String>,
    /// `--for`.
    pub limit: Duration,
}

impl Goal {
    /// Reads `/goal [--check "CMD"]... [--until "TEXT"] [--for 8h] TASK`;
    /// `None` when `prompt` is something else.
    pub fn parse(prompt: &str) -> Option<Result<Self, String>> {
        let rest = prompt.trim().strip_prefix("/goal")?;
        if !(rest.is_empty() || rest.starts_with(char::is_whitespace)) {
            return None;
        }
        Some(Self::read(rest.trim_start()))
    }

    pub fn new(task: String) -> Self {
        Self {
            task,
            checks: Vec::new(),
            until: None,
            limit: DEFAULT_LIMIT,
        }
    }

    fn read(mut rest: &str) -> Result<Self, String> {
        let mut goal = Self::new(String::new());
        while let Some(option) = ["--check", "--until", "--for"].into_iter().find(|option| {
            rest.strip_prefix(option)
                .is_some_and(|after| after.starts_with(char::is_whitespace))
        }) {
            let (value, after) = value(rest[option.len()..].trim_start())
                .ok_or_else(|| format!("{option} needs a value, in quotes if it has spaces"))?;
            match option {
                "--check" => goal.checks.push(value),
                "--until" => goal.until = Some(value),
                _ => goal.limit = duration(&value)?,
            }
            rest = after.trim_start();
        }
        goal.task = rest.trim().to_string();
        if goal.task.is_empty() {
            return Err("say what to do: /goal [--check \"npm test\"] [--until \"what has to be true\"] [--for 8h] the task".to_string());
        }
        Ok(goal)
    }

    /// The prompt that [`Self::parse`] reads back as this goal.
    pub fn prompt(&self) -> String {
        let quoted = |text: &str| format!("\"{}\"", text.replace('"', "\\\""));
        let mut prompt = "/goal".to_string();
        for check in &self.checks {
            prompt.push_str(&format!(" --check {}", quoted(check)));
        }
        if let Some(until) = &self.until {
            prompt.push_str(&format!(" --until {}", quoted(until)));
        }
        if self.limit != DEFAULT_LIMIT {
            prompt.push_str(&format!(" --for {}s", self.limit.as_secs()));
        }
        prompt + " " + &self.task
    }

    /// The time limit in words.
    pub(crate) fn time(&self) -> String {
        spoken(self.limit)
    }

    /// What the agent reads after the prompt.
    pub(crate) fn opening(&self) -> String {
        let mut text = "[goal] You work on this until it is done: a reply alone does not end it. After each reply ".to_string();
        if !self.checks.is_empty() {
            text.push_str(&format!("{} has to pass, and then ", listed(&self.checks)));
        }
        text.push_str("someone who did not do the work compares the files with the request");
        if let Some(until) = &self.until {
            text.push_str(&format!(". It counts as done when this is true: {until}"));
        }
        text.push_str(&format!(
            ". You have up to {}. Work in parts, and test each before the next. Nobody is watching: decide small questions yourself, in the way that is easiest to undo, and name those decisions in your last reply. Ask only for what only the user can give, and do everything else first.",
            spoken(self.limit)
        ));
        text
    }

    /// Asks a model that did not do the work whether it is done. The error
    /// says why there was no answer.
    pub(crate) async fn look(
        &self,
        client: &Arc<dyn ModelClient>,
        dispatcher: &Arc<ram_tools::ToolDispatcher>,
        tools: &[ToolSchema],
        reply: &str,
        total: &mut TokenUsage,
    ) -> Result<Verdict, String> {
        let mut text = format!("What was asked:\n{}", self.task);
        if let Some(until) = &self.until {
            text.push_str(&format!("\n\nIt counts as done when: {until}"));
        }
        if !self.checks.is_empty() {
            text.push_str(&format!(
                "\n\nThese checks just ran and passed: {}",
                listed(&self.checks)
            ));
        }
        text.push_str(&format!("\n\nThe worker's reply:\n{reply}"));
        let tools: Vec<ToolSchema> = tools
            .iter()
            .filter(|tool| crate::hooks::AGENT_TOOLS.contains(&tool.name.as_str()))
            .cloned()
            .collect();
        let mut messages = vec![ChatMessage::system(LOOK), ChatMessage::user(text)];
        let (sink, mut drain) = tokio::sync::mpsc::channel(64);
        let drainer = tokio::spawn(async move { while drain.recv().await.is_some() {} });
        // Dropped with this future, so Esc stops the call.
        let cancel = tokio_util::sync::CancellationToken::new();
        let _stop = cancel.clone().drop_guard();
        let look = async {
            for step in 1..=LOOK_STEPS {
                let answer = client
                    .complete(
                        ModelRequest {
                            messages: messages.clone(),
                            // The last call offers no tools: it has to answer.
                            tools: if step < LOOK_STEPS {
                                tools.clone()
                            } else {
                                Vec::new()
                            },
                            sampling: Default::default(),
                        },
                        StreamTarget {
                            events: sink.clone(),
                            item_id: "goal".to_string(),
                        },
                        cancel.clone(),
                    )
                    .await
                    .map_err(|err| err.to_string())?;
                total.add(answer.usage);
                if answer.tool_calls.is_empty() {
                    return Verdict::read(&answer.text)
                        .ok_or_else(|| "it gave no clear answer".to_string());
                }
                messages.push(ChatMessage::assistant(
                    answer.text.clone(),
                    answer.tool_calls.clone(),
                ));
                for call in answer.tool_calls {
                    let output = if tools.iter().any(|tool| tool.name == call.name) {
                        let dispatcher = dispatcher.clone();
                        let arguments =
                            serde_json::from_str(&call.arguments).unwrap_or(Value::Null);
                        let run = ram_tools::ToolCall::new(call.id.clone(), call.name, arguments);
                        tokio::task::spawn_blocking(move || dispatcher.run(&run).output)
                            .await
                            .unwrap_or_else(|err| format!("the tool failed: {err}"))
                    } else {
                        "unknown_tool: you may only read.".to_string()
                    };
                    messages.push(ChatMessage::tool(call.id, output));
                }
            }
            Err("it did not come to an answer".to_string())
        };
        let verdict = tokio::time::timeout(LOOK_TIME, look)
            .await
            .unwrap_or_else(|_| Err("it took too long".to_string()));
        drainer.abort();
        verdict
    }
}

/// What the look at the work found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Verdict {
    Done,
    Missing(Vec<String>),
    /// Only the user can go on.
    Question,
}

impl Verdict {
    fn read(text: &str) -> Option<Self> {
        let (start, end) = text.find('{').zip(text.rfind('}'))?;
        let value: Value = serde_json::from_str(text.get(start..=end)?).ok()?;
        if value["question"] == true {
            return Some(Self::Question);
        }
        if value["done"].as_bool()? {
            return Some(Self::Done);
        }
        let missing = match &value["missing"] {
            Value::String(one) => vec![one.clone()],
            Value::Array(all) => all
                .iter()
                .filter_map(|one| one.as_str().map(str::to_string))
                .collect(),
            _ => Vec::new(),
        };
        Some(Self::Missing(missing))
    }
}

/// A goal being worked on.
#[derive(Debug)]
pub(crate) struct Pursuit {
    pub goal: Goal,
    started: SystemTime,
    /// Whether the agent was told that the time is up.
    pub over: bool,
    /// Whether a tool ran since the last reply.
    pub worked: bool,
    last: String,
    same: u32,
    idle: u32,
    outages: u32,
}

impl Pursuit {
    pub fn new(goal: Goal) -> Self {
        Self {
            goal,
            started: SystemTime::now(),
            over: false,
            worked: false,
            last: String::new(),
            same: 0,
            idle: 0,
            outages: 0,
        }
    }

    fn left(&self) -> Duration {
        self.goal
            .limit
            .saturating_sub(self.started.elapsed().unwrap_or_default())
    }

    /// Whether the time ran out and the agent does not know it yet.
    pub fn time_ran_out(&mut self) -> bool {
        let now = !self.over && self.left().is_zero();
        self.over |= now;
        now
    }

    pub fn out_of_time(&self) -> String {
        format!(
            "[goal] The {} are over. Leave the files in a state that works, then reply: what is done and tested, what is not, and the next step.",
            spoken(self.goal.limit)
        )
    }

    /// Notes what is `missing` after a reply; `Some` with the reason when
    /// the work stands still and going on would only cost.
    pub fn missed(&mut self, missing: &str) -> Option<&'static str> {
        self.idle = if self.worked { 0 } else { self.idle + 1 };
        self.same = if self.last == missing {
            self.same + 1
        } else {
            1
        };
        self.worked = false;
        self.last = missing.to_string();
        if self.idle >= 2 {
            Some("two replies in a row did no more work on it")
        } else if self.same >= STANDSTILL {
            Some("the same is missing after several tries")
        } else {
            None
        }
    }

    /// How long to wait before the provider is asked again: 1, 2, 4, 8, then
    /// 15 minutes. `None` when waiting does not help, or the time is up.
    pub fn wait_out(&mut self, error: &str) -> Option<Duration> {
        let left = self.left();
        if left.is_zero() || !may_pass(error) {
            return None;
        }
        let minutes = (1u64 << self.outages.min(4)).min(15);
        self.outages += 1;
        Some(Duration::from_secs(minutes * 60).min(left))
    }

    pub fn outages(&self) -> u32 {
        self.outages
    }

    pub fn answered(&mut self) {
        self.outages = 0;
    }
}

/// Whether an error can go away by itself. A refused key, an unknown model
/// or a bad request does not.
fn may_pass(error: &str) -> bool {
    let status = error
        .split("HTTP ")
        .nth(1)
        .and_then(|rest| rest.get(..3))
        .and_then(|code| code.parse::<u16>().ok());
    !status.is_some_and(|code| (400..500).contains(&code) && ![408, 409, 425, 429].contains(&code))
}

/// Whether a check's output says that it passed.
pub(crate) fn passed(output: &str) -> bool {
    output.starts_with("exit=0 ")
}

/// What went wrong in a check, without the line that differs every time.
pub(crate) fn failure(command: &str, output: &str) -> String {
    let (first, rest) = output.split_once('\n').unwrap_or((output, ""));
    let how = match first.split_whitespace().next() {
        Some(exit) if exit.starts_with("exit=") => format!("ended with {exit}"),
        Some("timed_out") => "did not end in 10 minutes".to_string(),
        _ => format!("did not run: {first}"),
    };
    let mut from = rest.len().saturating_sub(SHOWN);
    while !rest.is_char_boundary(from) {
        from += 1;
    }
    let cut = if from > 0 { "…" } else { "" };
    format!("`{command}` {how}.\n{cut}{}", rest[from..].trim())
}

/// "`a`, `b`".
pub(crate) fn listed(commands: &[String]) -> String {
    let names: Vec<String> = commands.iter().map(|one| format!("`{one}`")).collect();
    names.join(", ")
}

/// The first value in `text` (a word, or text in quotes) and what follows.
fn value(text: &str) -> Option<(String, &str)> {
    let quote = text.chars().next().filter(|c| "\"'".contains(*c));
    let Some(quote) = quote else {
        let end = text.find(char::is_whitespace).unwrap_or(text.len());
        return (end > 0).then(|| (text[..end].to_string(), &text[end..]));
    };
    let mut value = String::new();
    let mut chars = text.char_indices().skip(1).peekable();
    while let Some((at, c)) = chars.next() {
        match c {
            '\\' if chars.peek().is_some_and(|(_, next)| *next == quote) => {
                value.push(quote);
                chars.next();
            }
            c if c == quote => {
                return (!value.trim().is_empty()).then(|| (value, &text[at + 1..]));
            }
            c => value.push(c),
        }
    }
    None
}

/// `90m`, `8h`, `2d`; a bare number is hours.
pub fn duration(text: &str) -> Result<Duration, String> {
    let wrong = || format!("--for {text}: use a time such as 30m, 8h or 2d (at most 30d)");
    let text = text.trim();
    let digits = text.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    let unit = match &text[digits.len()..] {
        "s" => 1.0,
        "m" | "min" => 60.0,
        "" | "h" => 3600.0,
        "d" => 86_400.0,
        _ => return Err(wrong()),
    };
    let amount: f64 = digits.trim().parse().map_err(|_| wrong())?;
    let time = Duration::try_from_secs_f64(amount * unit).map_err(|_| wrong())?;
    if (SHORTEST..=LONGEST).contains(&time) {
        Ok(time)
    } else {
        Err(wrong())
    }
}

/// "8 hours", "90 minutes".
fn spoken(time: Duration) -> String {
    let minutes = time.as_secs().div_ceil(60);
    match minutes {
        m if m >= 60 && m % 60 == 0 => format!("{} hours", m / 60),
        m => format!("{m} minutes"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn goal(prompt: &str) -> Goal {
        match Goal::parse(prompt) {
            Some(Ok(goal)) => goal,
            other => panic!("{prompt}: {other:?}"),
        }
    }

    #[test]
    fn a_goal_is_read_with_its_options_and_written_back() {
        let read = goal(
            "/goal --check \"npm test -- --name \\\"a b\\\"\" --check ./lint.sh --until 'the page loads' --for 90m fix the login --for good",
        );
        assert_eq!(
            read,
            Goal {
                task: "fix the login --for good".to_string(),
                checks: vec![
                    "npm test -- --name \"a b\"".to_string(),
                    "./lint.sh".to_string()
                ],
                until: Some("the page loads".to_string()),
                limit: Duration::from_secs(90 * 60),
            }
        );
        assert_eq!(goal(&read.prompt()), read);
        assert_eq!(goal("/goal write a book").limit, DEFAULT_LIMIT);
        assert_eq!(Goal::parse("/goals write a book"), None);
        assert_eq!(Goal::parse("a /goal"), None);
        for wrong in [
            "/goal",
            "/goal --for 8h",
            "/goal --for ever x",
            "/goal --check \"npm x",
            "/goal --for 90d x",
        ] {
            assert!(matches!(Goal::parse(wrong), Some(Err(_))), "{wrong}");
        }
    }

    #[test]
    fn a_verdict_is_read_from_the_text_around_it() {
        assert_eq!(
            Verdict::read("Fine.\n{\"done\": true}"),
            Some(Verdict::Done)
        );
        assert_eq!(
            Verdict::read("```json\n{\"done\": false, \"missing\": [\"the tests\"]}\n```"),
            Some(Verdict::Missing(vec!["the tests".to_string()]))
        );
        assert_eq!(
            Verdict::read("{\"question\": true}"),
            Some(Verdict::Question)
        );
        assert_eq!(Verdict::read("It is done."), None);
    }

    #[test]
    fn work_that_stands_still_ends() {
        let mut pursuit = Pursuit::new(goal("/goal x"));
        for _ in 1..STANDSTILL {
            pursuit.worked = true;
            assert_eq!(pursuit.missed("a"), None);
        }
        pursuit.worked = true;
        assert!(pursuit.missed("a").is_some());
        pursuit.worked = true;
        assert_eq!(pursuit.missed("b"), None);
        assert_eq!(pursuit.missed("c"), None);
        assert!(pursuit.missed("d").is_some());
    }

    #[test]
    fn an_outage_is_waited_out_and_a_refused_key_is_not() {
        let mut pursuit = Pursuit::new(goal("/goal x"));
        let mut waits = Vec::new();
        for _ in 0..6 {
            waits.extend(pursuit.wait_out("gave up after 6 attempts: HTTP 503: busy"));
        }
        let minutes: Vec<u64> = waits.iter().map(|wait| wait.as_secs() / 60).collect();
        assert_eq!(minutes, vec![1, 2, 4, 8, 15, 15]);
        assert_eq!(pursuit.wait_out("HTTP 401: no such key"), None);
        assert!(pursuit.wait_out("HTTP 429: too many").is_some());
    }

    #[test]
    fn a_failed_check_shows_its_end_without_the_time() {
        let output = "exit=1 duration=12ms backend=local\n2 failed";
        assert!(!passed(output));
        assert_eq!(
            failure("npm test", output),
            "`npm test` ended with exit=1.\n2 failed"
        );
        assert!(passed("exit=0 duration=1ms backend=local\n"));
    }
}
