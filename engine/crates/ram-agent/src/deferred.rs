//! Deferred tools: listed by name, loaded on demand with `tool_search`.
//!
//! Every model call resends the tool schemas. In the Lab's 52 Super VL runs,
//! 84% of all input tokens were the first call's context resent at each
//! step, and three built-in tools (`web_fetch`, `todo_write`, `forget`)
//! made up about 480 tokens of it while models called them 7 times in about
//! 3,000 tool calls. Claude Code answers the same problem with tool search;
//! this is that design. The tools for subagents, schedules and worktrees
//! joined them on 24 December 2026: over 1,000 tokens in every call, for
//! about one use in fifteen runs, and a subagent sent to look up one
//! function took 452 s of a 1,482 s run. `task` stays loaded when the user
//! has agent types of their own: its schema lists them.
//!
//! - deferred tools are named in the system prompt with one line each, and
//!   their schemas are not sent;
//! - `tool_search` loads them, by `select:a,b` or by keywords, and a loaded
//!   tool's schema is sent from the next step on;
//! - MCP tools are deferred too once their schemas would take more than 10%
//!   of the context window (Claude Code's `auto` mode).
//!
//! The loaded set is read back from the transcript ([`loaded_in`]): a
//! replayed or resumed session offers the same tools. A deferred tool the
//! model calls without loading it still runs.
//!
//! `RAMHARNESS_TOOL_SEARCH`: `auto` (default), `on` (also defer every MCP
//! tool) or `off` (send every schema).

use std::collections::BTreeSet;

use serde_json::Value;
use serde_json::json;

use crate::model::ChatMessage;
use crate::model::ChatRole;
use crate::model::ToolSchema;

pub const TOOL_SEARCH: &str = "tool_search";

/// Built-in tools deferred by default.
pub const DEFERRED_BUILTINS: &[&str] = &[
    "web_fetch",
    "web_search",
    "browser",
    "todo_write",
    "forget",
    "notebook_edit",
    "memory",
    "lsp",
    "task",
    "send_message",
    "cron_create",
    "cron_list",
    "cron_delete",
    "enter_worktree",
];

/// Whether a built-in tool is listed rather than sent.
fn defers_builtin(tool: &ToolSchema) -> bool {
    DEFERRED_BUILTINS.contains(&tool.name.as_str())
        && !(tool.name == "task"
            && tool
                .parameters
                .pointer("/properties/subagent_type")
                .is_some())
}

/// The first line of a `tool_search` answer that loaded tools.
const LOADED_PREFIX: &str = "Loaded tools: ";

/// Ends the result of a tool that sent the model to one not loaded yet.
const NOW_LOADED: &str = " It is loaded now: call it from your next step.";

/// Share of the context window MCP schemas may take before `auto` defers
/// them.
const MCP_SHARE: f64 = 0.10;

/// How tool search is configured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Off,
    Auto,
    On,
}

impl Mode {
    /// From `RAMHARNESS_TOOL_SEARCH`; anything unknown is `auto`.
    pub fn from_env() -> Self {
        match std::env::var("RAMHARNESS_TOOL_SEARCH").as_deref() {
            Ok("off" | "0" | "false") => Self::Off,
            Ok("on" | "1" | "true") => Self::On,
            _ => Self::Auto,
        }
    }
}

/// The tools of one turn that are listed rather than sent.
#[derive(Debug, Clone, Default)]
pub struct Deferral {
    deferred: Vec<ToolSchema>,
    /// Whether the user asked for something done on a live web site.
    errand: bool,
}

impl Deferral {
    /// Picks the deferred tools among `tools`. `context_window` is in tokens.
    pub fn new(tools: &[ToolSchema], mode: Mode, context_window: u64) -> Self {
        if mode == Mode::Off {
            return Self::default();
        }
        let mcp_chars: usize = tools
            .iter()
            .filter(|tool| is_mcp(&tool.name))
            .map(schema_chars)
            .sum();
        let defer_mcp =
            mode == Mode::On || (mcp_chars / 4) as f64 > context_window as f64 * MCP_SHARE;
        let deferred: Vec<ToolSchema> = tools
            .iter()
            .filter(|tool| defers_builtin(tool) || (defer_mcp && is_mcp(&tool.name)))
            .cloned()
            .collect();
        Self {
            deferred,
            errand: false,
        }
    }

    /// The same for a transcript: one with an errand is told what it can do.
    pub fn for_messages(mut self, messages: &[ChatMessage]) -> Self {
        self.errand = self.defers("browser")
            && messages
                .iter()
                .any(|message| message.role == ChatRole::User && is_errand(&message.content));
        self
    }

    pub fn is_empty(&self) -> bool {
        self.deferred.is_empty()
    }

    pub fn defers(&self, name: &str) -> bool {
        self.deferred.iter().any(|tool| tool.name == name)
    }

    /// The system-prompt section naming the deferred tools.
    pub fn prompt_section(&self) -> String {
        let mut text = format!(
            "\n\nMore tools are available but not loaded. Load them with `{TOOL_SEARCH}` \
(for example query \"select:{}\") before you call them:",
            self.deferred.first().map_or("", |tool| tool.name.as_str())
        );
        let browser = |tool: &&ToolSchema| self.errand && tool.name == "browser";
        for tool in self.deferred.iter().filter(|tool| !browser(tool)) {
            text.push_str(&format!(
                "\n- {}: {}",
                tool.name,
                summary(&tool.description)
            ));
        }
        if self.errand {
            text.push_str(ERRAND_NOTE);
        }
        text
    }

    /// The tools to send this step: every tool but the deferred ones not
    /// loaded yet.
    pub fn offered(&self, tools: &[ToolSchema], loaded: &BTreeSet<String>) -> Vec<ToolSchema> {
        tools
            .iter()
            .filter(|tool| !self.defers(&tool.name) || loaded.contains(&tool.name))
            .cloned()
            .collect()
    }

    /// The tools not loaded yet that `output`, a result, sends the model to
    /// in its remedy ("the `browser` tool"). Marks the result, by which
    /// [`loaded_in`] knows them again. Seen on 26 December 2026: told to use
    /// a tool it had no schema of, a model installed a browser of its own.
    pub fn sent_to(&self, output: &mut String, loaded: &mut BTreeSet<String>) {
        let Some(name) = self.named(output).filter(|name| !loaded.contains(name)) else {
            return;
        };
        output.push_str(NOW_LOADED);
        loaded.insert(name);
    }

    fn named(&self, output: &str) -> Option<String> {
        let last = output.lines().last()?;
        let last = last.strip_suffix(NOW_LOADED).unwrap_or(last);
        self.deferred
            .iter()
            .find(|tool| {
                last.starts_with("Remedy: ") && last.contains(&format!("the `{}` tool", tool.name))
            })
            .map(|tool| tool.name.clone())
    }

    /// A deferred tool asked for as if it were a skill, as a `tool_search`
    /// for it.
    pub fn asked_as_skill(&self, call: &str, arguments: &str) -> Option<String> {
        let arguments = serde_json::from_str::<Value>(arguments).ok()?;
        let name = arguments.get("name").and_then(Value::as_str)?;
        (call == "skill" && self.defers(name))
            .then(|| json!({"query": format!("select:{name}")}).to_string())
    }

    /// Answers a `tool_search` call; returns the text and the names loaded.
    pub fn answer(&self, arguments: &str) -> (String, Vec<String>) {
        let arguments = serde_json::from_str::<Value>(arguments).unwrap_or(Value::Null);
        let query = arguments
            .get("query")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let limit = arguments
            .get("max_results")
            .and_then(Value::as_u64)
            .unwrap_or(5)
            .clamp(1, 20) as usize;
        let found: Vec<&ToolSchema> = match query.strip_prefix("select:") {
            Some(list) => list
                .split(',')
                .filter_map(|name| self.deferred.iter().find(|tool| tool.name == name.trim()))
                .collect(),
            None => self.search(query, limit),
        };
        if found.is_empty() {
            let names: Vec<&str> = self
                .deferred
                .iter()
                .map(|tool| tool.name.as_str())
                .collect();
            return (
                format!(
                    "No deferred tool matches {query:?}.\nRemedy: load one of these by name with \"select:<name>\": {}.",
                    names.join(", ")
                ),
                Vec::new(),
            );
        }
        let names: Vec<String> = found.iter().map(|tool| tool.name.clone()).collect();
        let mut text = format!(
            "{LOADED_PREFIX}{}. Call them from your next step.",
            names.join(", ")
        );
        for tool in found {
            text.push_str(&format!("\n- {}: {}", tool.name, tool.description));
        }
        (text, names)
    }

    fn search(&self, query: &str, limit: usize) -> Vec<&ToolSchema> {
        let words: Vec<String> = query
            .split(|c: char| !c.is_alphanumeric() && c != '_')
            .filter(|word| !word.is_empty())
            .map(str::to_lowercase)
            .collect();
        let mut scored: Vec<(usize, &ToolSchema)> = self
            .deferred
            .iter()
            .map(|tool| {
                let name = tool.name.to_lowercase();
                let description = tool.description.to_lowercase();
                let score = words
                    .iter()
                    .map(|word| {
                        if name == *word {
                            10
                        } else if name.contains(word.as_str()) {
                            4
                        } else if description.contains(word.as_str()) {
                            1
                        } else {
                            0
                        }
                    })
                    .sum();
                (score, tool)
            })
            .filter(|(score, _)| *score > 0)
            .collect();
        scored.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
        scored
            .into_iter()
            .take(limit)
            .map(|(_, tool)| tool)
            .collect()
    }
}

/// The `tool_search` schema.
pub fn schema() -> ToolSchema {
    ToolSchema {
        name: TOOL_SEARCH.to_string(),
        description: "Load tools the system prompt lists as not loaded, so you can call them \
from your next step. Query \"select:name1,name2\" loads those tools; other words load the best \
matches by name and description."
            .to_string(),
        parameters: json!({
            "type": "object",
            "properties": {
                "query": {"type": "string", "description": "\"select:<names>\" or keywords."},
                "max_results": {"type": "integer", "minimum": 1, "maximum": 20, "description": "Default 5."}
            },
            "required": ["query"],
            "additionalProperties": false
        }),
    }
}

/// Models say that they have no account and leave the errand undone.
const ERRAND_NOTE: &str = "\n\nYou have a real browser, the `browser` tool, with a window the user \
sees. Shopping, ordering and booking are work you do there: find the item, compare, put it in the \
cart, and to order it go on to the checkout. There `hand_over` asks the user to sign in, in that \
window, and waits for it; so a missing account, address or payment is no reason to decline or to \
hand back instructions. Start by opening the site.";

/// Words of a request that is done on a live web site.
const ERRANDS: &[&str] = &[
    "flight", "flights", "airfare", "hotel", "hotels", "cheapest", "browser", "website",
];

/// Words that say so only together with a thing for the user: "order me a
/// book", "buy a kettle", but not "sort the order".
const BUYING: &[&str] = &["buy", "order", "book", "reserve", "rent", "shop"];
const FOR_THE_USER: &[&str] = &["me", "us", "a", "an", "one", "some", "two", "tickets"];

/// Endings of site names that no source file has.
const SITES: &[&str] = &[
    "com", "in", "org", "net", "shop", "store", "uk", "de", "fr", "eu",
];

/// The longest request read as an errand; a longer one is a report or a
/// brief, which names sites in passing.
const ERRAND_CHARS: usize = 600;

/// Whether `request` asks for something done on a live web site. The
/// `browser` is then sent from the start: with the tool only listed, a model
/// declined to order a book in four runs of four, and with its schema in
/// front of it, it went to the shop (26 December 2026).
fn is_errand(request: &str) -> bool {
    if request.chars().count() > ERRAND_CHARS {
        return false;
    }
    let request = request.to_lowercase();
    let words: Vec<&str> = request
        .split_whitespace()
        .map(|word| word.trim_matches(|c: char| !c.is_alphanumeric()))
        .collect();
    let site = |word: &&str| {
        word.split('/').next().is_some_and(|host| {
            host.rsplit_once('.')
                .is_some_and(|(name, end)| name.len() > 1 && SITES.contains(&end))
        }) || word.starts_with("http")
    };
    words
        .iter()
        .any(|word| ERRANDS.contains(word) || site(word))
        || words
            .windows(2)
            .any(|pair| BUYING.contains(&pair[0]) && FOR_THE_USER.contains(&pair[1]))
}

/// The deferred tools the transcript has loaded: named in a `tool_search`
/// answer, called directly, or needed by what the user asked for.
pub fn loaded_in(messages: &[ChatMessage], deferral: &Deferral) -> BTreeSet<String> {
    let mut loaded = BTreeSet::new();
    if deferral.errand {
        loaded.insert("browser".to_string());
    }
    let mut searches: BTreeSet<&str> = BTreeSet::new();
    for message in messages {
        match message.role {
            ChatRole::Assistant => {
                for call in &message.tool_calls {
                    if call.name == TOOL_SEARCH || call.name == "skill" {
                        searches.insert(call.id.as_str());
                    } else if deferral.defers(&call.name) {
                        loaded.insert(call.name.clone());
                    }
                }
            }
            ChatRole::Tool => {
                let answers_search = message
                    .tool_call_id
                    .as_deref()
                    .is_some_and(|id| searches.contains(id));
                if answers_search
                    && let Some(list) = message.content.lines().next().and_then(|line| {
                        line.strip_prefix(LOADED_PREFIX)
                            .and_then(|rest| rest.split_once(". "))
                            .map(|(names, _)| names)
                    })
                {
                    loaded.extend(
                        list.split(", ")
                            .filter(|name| deferral.defers(name))
                            .map(str::to_string),
                    );
                } else if message.content.ends_with(NOW_LOADED) {
                    loaded.extend(deferral.named(&message.content));
                }
            }
            _ => {}
        }
    }
    loaded
}

pub(crate) fn is_mcp(name: &str) -> bool {
    name.starts_with("mcp__")
}

fn schema_chars(tool: &ToolSchema) -> usize {
    tool.name.len() + tool.description.len() + tool.parameters.to_string().len()
}

/// The first sentence of a description, at most about 100 characters.
fn summary(description: &str) -> String {
    let first = description
        .split_inclusive(". ")
        .next()
        .unwrap_or(description)
        .trim()
        .trim_end_matches('.');
    if first.chars().count() <= 100 {
        return first.to_string();
    }
    let cut: String = first.chars().take(97).collect();
    format!("{}...", cut.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ModelToolCall;

    fn tool(name: &str, description: &str) -> ToolSchema {
        ToolSchema {
            name: name.to_string(),
            description: description.to_string(),
            parameters: json!({"type": "object"}),
        }
    }

    fn tools() -> Vec<ToolSchema> {
        vec![
            tool("read", "Read a file."),
            tool(
                "web_fetch",
                "Fetch a web page and return its text. More words here.",
            ),
            tool("todo_write", "Keep a task list for multi-step work."),
            tool("mcp__wiki__ask", "Ask a question about a repository."),
        ]
    }

    #[test]
    fn built_ins_are_deferred_and_small_mcp_sets_are_not() {
        let deferral = Deferral::new(&tools(), Mode::Auto, 128_000);
        assert!(deferral.defers("web_fetch"));
        assert!(deferral.defers("todo_write"));
        assert!(!deferral.defers("read"));
        assert!(!deferral.defers("mcp__wiki__ask"));
        assert!(Deferral::new(&tools(), Mode::On, 128_000).defers("mcp__wiki__ask"));
        assert!(Deferral::new(&tools(), Mode::Off, 128_000).is_empty());
        // A context window the MCP schemas would crowd defers them in auto.
        assert!(Deferral::new(&tools(), Mode::Auto, 50).defers("mcp__wiki__ask"));
    }

    #[test]
    fn the_subagent_tool_is_sent_when_the_user_has_agent_types() {
        let mut task = tool("task", "Hand work to a subagent.");
        assert!(Deferral::new(&[task.clone()], Mode::Auto, 128_000).defers("task"));
        task.parameters = json!({"properties": {"subagent_type": {"enum": ["reviewer"]}}});
        assert!(!Deferral::new(&[task], Mode::Auto, 128_000).defers("task"));
    }

    #[test]
    fn the_prompt_names_each_deferred_tool_with_its_first_sentence() {
        let section = Deferral::new(&tools(), Mode::Auto, 128_000).prompt_section();
        assert!(
            section.contains("- web_fetch: Fetch a web page and return its text\n"),
            "{section}"
        );
        assert!(
            section.contains("- todo_write: Keep a task list for multi-step work"),
            "{section}"
        );
        assert!(!section.contains("read:"), "{section}");
    }

    #[test]
    fn search_loads_by_select_or_keywords_and_the_transcript_remembers() {
        let deferral = Deferral::new(&tools(), Mode::Auto, 128_000);
        let (text, names) = deferral.answer(r#"{"query":"select:web_fetch"}"#);
        assert_eq!(names, ["web_fetch"]);
        assert!(text.starts_with("Loaded tools: web_fetch. "), "{text}");
        let (_, by_words) = deferral.answer(r#"{"query":"task list"}"#);
        assert_eq!(by_words, ["todo_write"]);
        let (missing, none) = deferral.answer(r#"{"query":"select:nope"}"#);
        assert!(none.is_empty());
        assert!(missing.contains("web_fetch, todo_write"), "{missing}");

        let call = ModelToolCall {
            id: "s1".to_string(),
            name: TOOL_SEARCH.to_string(),
            arguments: r#"{"query":"select:web_fetch"}"#.to_string(),
            extra: None,
        };
        let messages = vec![
            ChatMessage::assistant(String::new(), vec![call]),
            ChatMessage::tool("s1".to_string(), text),
        ];
        let loaded = loaded_in(&messages, &deferral);
        assert_eq!(loaded.into_iter().collect::<Vec<_>>(), ["web_fetch"]);
        let offered = deferral.offered(&tools(), &loaded_in(&messages, &deferral));
        let names: Vec<&str> = offered.iter().map(|tool| tool.name.as_str()).collect();
        assert_eq!(names, ["read", "web_fetch", "mcp__wiki__ask"]);
    }

    #[test]
    fn an_errand_loads_the_browser() {
        for errand in [
            "Order me one copy of Atomic Habits from amazon.in",
            "find the cheapest flight from Delhi to Mumbai on Friday",
            "Go to olx.in/bengaluru and list five study tables.",
            "Book a table for two",
        ] {
            assert!(is_errand(errand), "{errand}");
        }
        for work in [
            "Sort the order lines by book title in src/main.rs",
            "Fix the bug in shop.py where e.g. an order is lost",
            "In orders.go, order by date",
            "What does this repository do?",
        ] {
            assert!(!is_errand(work), "{work}");
        }
        assert!(!is_errand(&"see github.com for details ".repeat(40)));
        let offer = |text: &str| {
            let messages = [ChatMessage::user(text.to_string())];
            let tools = [tool("web_fetch", "Read."), tool("browser", "A browser.")];
            let deferral = Deferral::new(&tools, Mode::Auto, 128_000).for_messages(&messages);
            (loaded_in(&messages, &deferral), deferral.prompt_section())
        };
        let (loaded, prompt) = offer("open example.com");
        assert!(loaded.contains("browser") && prompt.ends_with(ERRAND_NOTE));
        assert!(!prompt.contains("- browser:"));
        let (loaded, prompt) = offer("fix the test");
        assert!(loaded.is_empty() && prompt.ends_with("- browser: A browser"));
    }

    #[test]
    fn a_remedy_that_names_a_tool_loads_it() {
        let deferral = Deferral::new(&tools(), Mode::Auto, 128_000);
        let mut loaded = BTreeSet::new();
        let mut plain = "The page says: use the `web_fetch` tool.".to_string();
        deferral.sent_to(&mut plain, &mut loaded);
        assert!(loaded.is_empty());
        let mut output = "failed: x.\nRemedy: open it with the `web_fetch` tool.".to_string();
        deferral.sent_to(&mut output, &mut loaded);
        assert!(loaded.contains("web_fetch") && output.ends_with(NOW_LOADED));
        let messages = vec![ChatMessage::tool("c1".to_string(), output.clone())];
        assert_eq!(loaded_in(&messages, &deferral), loaded);
        let before = output.clone();
        deferral.sent_to(&mut output, &mut loaded);
        assert_eq!(output, before);

        let asked = deferral.asked_as_skill("skill", r#"{"name":"web_fetch"}"#);
        let (_, names) = deferral.answer(&asked.expect("a tool"));
        assert_eq!(names, ["web_fetch"]);
        assert!(
            deferral
                .asked_as_skill("skill", r#"{"name":"pdf"}"#)
                .is_none()
        );
    }
}
