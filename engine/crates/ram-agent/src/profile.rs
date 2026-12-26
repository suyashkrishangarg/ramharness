//! Profiles: what the harness decides for the model, as data.
//!
//! - `minimal` follows Microsoft Freehand ("the best harness decides the
//!   least"): one shell tool, a prompt that describes the runtime and
//!   prescribes no workflow, and a meter line after every step. Freehand
//!   reports it beats first-party harnesses with frontier models and loses to
//!   them with weaker ones, so it is not the default for local models.
//! - `standard` adds the file tools (read, glob, grep, list_dir, edit,
//!   apply_patch) and short working guidance. It is the default.
//!
//! Which profile wins for which model is decided by Harness Lab runs on a
//! local and a cloud model, not here.

use std::path::Path;

use ram_tools::ToolSpec;
use ram_tools::catalog;
use ram_tools::shell::ShellInventory;

use crate::model::ToolSchema;
use ram_context::MemoryChain;

/// Context window assumed when the provider does not say.
pub const DEFAULT_CONTEXT_WINDOW: u64 = 128_000;

/// The standard profile's coding rules. A style without
/// `keep-coding-instructions` replaces them (`with_output_style`).
pub const CODING_RULES: &str = "You are a coding agent who also answers questions and writes \
                         documents. Use the tools to inspect and change \
                         the workspace, then reply to the user without a tool call when the task \
                         is done.\n\nWorking rules:\n- Read a file before you edit it; use `edit` \
                         for small changes, `write` for new files and whole rewrites, and \
                         `apply_patch` for multi-file changes.\n- Use \
                         `grep` and `glob` instead of shell commands to search. Begin with the names the task itself \
                         mentions: find where they are defined, and read that first.\n- Use the shell \
                         for what the file tools do not cover: running programs and tests (a script needed \
                         once goes in the command, as `python - <<'EOF'`, not in a file), \
                         deleting, moving or copying files and directories, and git.\n- Copy what cannot be \
                         had again, such as a database or a damaged file, before any program opens it, and work on the \
                         copy.\n- A limit of this computer or its sandbox is not yours to get round. When something you \
                         need is blocked or gone, say so and what would help.\n- Calls that do \
                         not depend on each other can be made together in one step.\n- Make a \
                         reported bug happen before you change any code, with the input from \
                         the report exactly as it is written, and run the same again \
                         afterwards.\n- Fix the \
                         cause of a bug, not one example of it: look for the same fault in the \
                         mirrored case, in sibling code and with other inputs, and try those \
                         too.\n- Check your work before you say it is done: run the build, or \
                         the tests the way the project runs them (importing a test file runs \
                         nothing). A failing test counts against your change unless you saw \
                         it fail without the change too: others rely on what it checks, so make the \
                         change narrower or nearer to the reported case; do not explain the test away. Say plainly if something could not \
                         be checked. Once the reported case and the tests around the change \
                         pass, reply: the same check in another form proves nothing new.\n- In a text for \
                         people, take every figure, name and date from its source, and add no fact, claim or \
                         promise that no source gives. Say each thing once. Hold every claim against all \
                         the sources before you finish: words like \"every\", \"only\" and \"most\" need each case checked. A remark about data \
                         (what led, rose or stood out) needs a calculation of its own; other totals do not show it.\n- After a change, keep the final reply short: what \
                         changed, where, and what was verified, not the text of a file you wrote. A question gets a whole answer: \
                         go through each thing it asks, with what shows it, such as the code you ran, the output you saw, or file and line. \
                         A simple question gets a simple answer. Before you send a reply, hold it against everything the user said and against itself.";

/// What replaces the coding rules under an output style that drops them.
const STYLE_BASE: &str = "Use the tools to work in the workspace, then reply to the user \
without a tool call when the task is done.";

/// Built-in profiles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfileKind {
    Minimal,
    Standard,
}

impl ProfileKind {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "minimal" => Some(Self::Minimal),
            "standard" => Some(Self::Standard),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Minimal => "minimal",
            Self::Standard => "standard",
        }
    }
}

/// A resolved profile for one workspace.
#[derive(Debug, Clone)]
pub struct Profile {
    pub kind: ProfileKind,
    pub system_prompt: String,
    pub tools: Vec<ToolSchema>,
    /// Model calls allowed in one turn: a stop for one that never ends, not a
    /// budget. At 200 it cut off an hour's work in the middle, three times
    /// out of three (26 December 2026).
    pub max_steps: u32,
    /// Append a one-line meter (step, context, cache, time) after each step.
    pub meter: bool,
    /// The model's context window in tokens.
    pub context_window: u64,
    /// Clear older tool outputs once a call's input passes this share of the
    /// window. `None` leaves the context alone (Freehand style).
    pub clear_tool_outputs_at: Option<f64>,
    /// Clear older steps, whatever the window, once this many tokens
    /// of them lie behind the newest [`Self::keep_output_tokens`]. Each step
    /// sends them again, so a long task pays for them many times over. Not too
    /// soon: at 12,000 behind 10,000 a 35B model read the same files again (44
    /// of its next 50 reads) and never finished (2026-12-23).
    pub clear_stale_tokens: Option<u64>,
    /// How much of the newest outputs, long inputs and thinking stays whenever
    /// old ones are cleared, in tokens as the provider counts them (a fifth
    /// of a small window).
    pub keep_output_tokens: u64,
    /// Tool outputs of this many most recent steps are never cleared.
    pub keep_recent_steps: usize,
    /// Summarize older context once the estimated input passes this share of
    /// the window. A provider's context-overflow error always triggers one
    /// summary and a retry, whatever this is.
    pub compact_at: Option<f64>,
    /// Summarize the oldest steps of a turn once what clearing leaves of
    /// them (stubs, short calls, remarks) passes this many tokens. After 200
    /// steps it was 27,000, sent again with every step (26 December 2026).
    pub summarize_leftovers: Option<u64>,
    /// Steps kept verbatim when the context is summarized.
    pub keep_steps_on_compact: usize,
    /// Largest share of the window one tool output may take.
    pub max_output_share: f64,
    /// Threshold summaries allowed in one turn. More means the task does
    /// not fit the window and summarizing again only burns calls; overflow
    /// recovery still runs.
    pub max_compactions_per_turn: u32,
    /// Skills the model can load with the `skill` tool.
    pub skills: crate::skills::Skills,
    /// Plan mode: no edit tools, only read-only commands, and the reply is
    /// a plan (see [`Profile::with_plan_mode`]).
    pub plan_mode: bool,
    /// The session ends with this turn's reply, as in `ramharness run`.
    pub one_turn: bool,
    /// When set, the only tools offered, external ones included (a custom
    /// subagent's `tools` list; see [`Profile::with_only_tools`]).
    pub only_tools: Option<Vec<String>>,
    /// The model takes images: pictures the user sends reach it.
    pub sees_images: bool,
    /// The user's settings took `view_image` away; a model switch does not
    /// bring it back.
    image_tool_barred: bool,
    /// The instruction files read into the system prompt (absolute paths),
    /// which `InstructionsLoaded` hooks hear about.
    pub instruction_files: Vec<std::path::PathBuf>,
}

/// The tool the model uses to clear its own older tool outputs.
pub const FORGET_TOOL: &str = "forget";

fn forget_schema() -> ToolSchema {
    ToolSchema {
        name: FORGET_TOOL.to_string(),
        description:
            "Free context by clearing the outputs of your earlier tool calls. Outputs of the \
most recent `keep_last` steps (default 1) stay; older ones become a short stub. Use it after \
large outputs you no longer need. Put what you still need from them in `note` (file paths, \
line numbers, values, conclusions): it stays in the conversation. Run the tool again if you \
need an output back."
                .to_string(),
        parameters: serde_json::json!({
            "type": "object",
            "properties": {
                "keep_last": { "type": "integer", "minimum": 0, "maximum": 20, "description": "Earlier steps whose outputs stay. Default 1." },
                "note": { "type": "string", "maxLength": 4000, "description": "What to remember from the cleared outputs. It stays in the conversation in their place." }
            },
            "additionalProperties": false
        }),
    }
}

impl Profile {
    /// Builds a profile for `workspace` with the shells found on this host.
    pub fn build(kind: ProfileKind, workspace: &Path, shells: &ShellInventory) -> Self {
        let shell_tools = available_shells(shells);
        let os = std::env::consts::OS;
        let old_powershell = shells
            .shell_for("pwsh")
            .is_some_and(ram_tools::shell::Shell::is_windows_powershell);
        let shell_names = shell_tools
            .iter()
            .map(|tool| {
                if *tool == "pwsh" && old_powershell {
                    "pwsh (Windows PowerShell 5.1)".to_string()
                } else {
                    (*tool).to_string()
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        let runtime = format!(
            "You are running inside ramharness on {os}. Your working directory is {} and it \
             is the only place you can write. Write paths relative to it; every command \
             already starts there. Commands run inside a sandbox with your user's \
             files outside the workspace read-only or hidden. Available shell tool(s): \
             {shell_names}.",
            workspace.display()
        );
        let (system_prompt, names): (String, Vec<&str>) = match kind {
            ProfileKind::Minimal => (
                format!(
                    "{runtime}\n\nA tool call runs a command and returns its output. Replying \
                     without a tool call ends your turn and shows the reply to the user. After \
                     each step a [meter] line reports the step number, context size, prompt-cache \
                     hits and elapsed time.\n\nNothing else is decided for you. How you approach \
                     the task, which commands you run, how long you let them run and how you use \
                     your context are yours to manage; `forget` clears old tool outputs."
                ),
                shell_tools.clone(),
            ),
            ProfileKind::Standard => {
                let mut names = vec![
                    "read",
                    "glob",
                    "grep",
                    "list_dir",
                    "edit",
                    "write",
                    "notebook_edit",
                    "apply_patch",
                ];
                names.extend(shell_tools.iter().copied());
                let tests = crate::project_tests::line(workspace)
                    .map_or(String::new(), |line| format!(" {line}"));
                (format!("{runtime}{tests}\n\n{CODING_RULES}"), names)
            }
        };
        let specs = catalog();
        let tools = names
            .iter()
            .filter_map(|name| specs.iter().find(|spec| spec.name == *name))
            .map(|spec| {
                let mut tool = schema(spec);
                if tool.name == "pwsh" && old_powershell {
                    tool.description = WINDOWS_POWERSHELL.to_string();
                }
                // Background jobs are offered by the standard profile only:
                // the minimal one decides as little as possible (ADR 0022).
                if kind == ProfileKind::Standard && spec.class == ram_tools::ToolClass::Exec {
                    tool = crate::jobs::with_monitor(crate::jobs::with_background(tool, "command"));
                }
                tool
            })
            .chain(std::iter::once(forget_schema()))
            .chain(
                (kind == ProfileKind::Standard)
                    .then(crate::jobs::job_tools)
                    .into_iter()
                    .flatten(),
            )
            .chain((kind == ProfileKind::Standard).then(crate::todo::schema))
            .collect();
        Self {
            kind,
            system_prompt,
            tools,
            max_steps: 2_000,
            meter: true,
            context_window: DEFAULT_CONTEXT_WINDOW,
            clear_tool_outputs_at: match kind {
                // The minimal profile leaves context management to the model.
                ProfileKind::Minimal => None,
                ProfileKind::Standard => Some(0.6),
            },
            clear_stale_tokens: match kind {
                ProfileKind::Minimal => None,
                ProfileKind::Standard => Some(15_000),
            },
            keep_output_tokens: 30_000,
            keep_recent_steps: 3,
            compact_at: match kind {
                ProfileKind::Minimal => None,
                ProfileKind::Standard => Some(0.85),
            },
            summarize_leftovers: match kind {
                ProfileKind::Minimal => None,
                ProfileKind::Standard => Some(20_000),
            },
            keep_steps_on_compact: 2,
            max_output_share: 0.25,
            max_compactions_per_turn: 100,
            skills: crate::skills::Skills::default(),
            plan_mode: false,
            one_turn: false,
            only_tools: None,
            sees_images: false,
            image_tool_barred: false,
            instruction_files: Vec::new(),
        }
    }

    /// Plan mode: the model explores and replies with a plan; nothing is
    /// changed. The edit tools are removed and the loop refuses commands
    /// that are not read-only and MCP calls. The user resumes the session
    /// without `--plan` to carry the plan out.
    pub fn with_plan_mode(mut self, on: bool) -> Self {
        if !on {
            return self;
        }
        self.plan_mode = true;
        self.tools.retain(|tool| {
            !matches!(
                tool.name.as_str(),
                "edit" | "apply_patch" | "write" | "notebook_edit"
            )
        });
        self.system_prompt.push_str(PLAN_MODE);
        self
    }

    /// Offers only the tools named, here and from external sources (MCP
    /// servers, `web_fetch`); the loop refuses any other call.
    pub fn with_only_tools(mut self, names: Vec<String>) -> Self {
        let removed: Vec<String> = self
            .tools
            .iter()
            .map(|tool| tool.name.clone())
            .filter(|name| !names.contains(name))
            .collect();
        for tool in removed {
            // `without_tool` also takes the name out of the prompt but keeps
            // the last tool; drop that one plainly.
            self = self.without_tool(&tool);
            self.tools.retain(|schema| schema.name != tool);
        }
        self.only_tools = Some(names);
        self
    }

    /// Whether a tool may be offered and called in this session.
    pub fn offers(&self, tool: &str) -> bool {
        self.only_tools
            .as_ref()
            .is_none_or(|names| names.iter().any(|name| name == tool))
    }

    /// Lists `skills` in the prompt and adds the `skill` tool; no change
    /// when there are none.
    /// Applies an output style: its text goes at the end of the prompt,
    /// and unless it keeps them, it replaces the coding rules.
    pub fn with_output_style(mut self, style: &crate::output_style::OutputStyle) -> Self {
        if !style.keep_coding_instructions {
            self.system_prompt = self.system_prompt.replacen(CODING_RULES, STYLE_BASE, 1);
        }
        self.system_prompt
            .push_str(&format!("\n\nOutput style: {}\n{}", style.name, style.body));
        self
    }

    pub fn with_skills(mut self, skills: crate::skills::Skills) -> Self {
        if skills.is_empty() {
            return self;
        }
        self.system_prompt.push_str("\n\n");
        self.system_prompt.push_str(&skills.index());
        self.tools.push(crate::skills::skill_schema());
        self.skills = skills;
        self
    }

    /// Whether the model takes images. When it does, the standard profile
    /// offers `view_image`. Called again when the session's model changes.
    pub fn with_vision(mut self, on: bool) -> Self {
        use crate::image::IMAGE_TOOL;
        self.sees_images = on;
        self.tools.retain(|schema| schema.name != IMAGE_TOOL);
        if on
            && self.kind == ProfileKind::Standard
            && !self.image_tool_barred
            && self.offers(IMAGE_TOOL)
        {
            self.tools.push(crate::image::schema());
        }
        self
    }

    /// The byte cap for one tool output, at about four bytes a token.
    pub fn max_output_bytes(&self) -> usize {
        let tokens = (self.context_window as f64 * self.max_output_share) as usize;
        tokens.saturating_mul(4).max(2048)
    }

    /// Sets the model's context window.
    pub fn with_context_window(mut self, tokens: u64) -> Self {
        self.context_window = tokens.max(1024);
        self
    }

    /// Appends the project's instruction files (`AGENTS.md`, `CLAUDE.md`,
    /// `.ramharness/memory.md`) to the system prompt.
    pub fn with_project_memory(mut self, workspace: &Path) -> Self {
        if let Ok(chain) = MemoryChain::discover(workspace, workspace)
            && !chain.is_empty()
        {
            self.system_prompt.push_str(
                "\n\nProject instructions from the workspace (follow them unless the user says otherwise):\n\n",
            );
            self.system_prompt.push_str(&chain.render());
            self.instruction_files = chain
                .files()
                .iter()
                .map(|file| workspace.join(&file.path))
                .collect();
        }
        self
    }

    /// Tells the model about folders added to the workspace (`--add-dir`).
    pub fn with_added_dirs(mut self, dirs: &[std::path::PathBuf]) -> Self {
        if !dirs.is_empty() {
            let list: Vec<String> = dirs.iter().map(|dir| dir.display().to_string()).collect();
            self.system_prompt.push_str(&format!(
                "\n\nThese folders were added to the workspace: you may also read and write in \
                 them, with absolute paths: {}.",
                list.join(", ")
            ));
        }
        self
    }

    /// Appends a workspace snapshot ([`crate::snapshot`]) to the system
    /// prompt.
    pub fn with_snapshot(mut self, snapshot: &str) -> Self {
        if !snapshot.is_empty() {
            self.system_prompt.push_str("\n\n");
            self.system_prompt.push_str(snapshot.trim_end());
        }
        self
    }

    /// Removes a tool, for example `bash` when the sandbox cannot start it.
    pub fn without_tool(mut self, tool: &str) -> Self {
        self.image_tool_barred |= tool == crate::image::IMAGE_TOOL;
        if self.tools.len() > 1 {
            self.tools.retain(|schema| schema.name != tool);
            self.system_prompt = self
                .system_prompt
                .replace(&format!("{tool}, "), "")
                .replace(&format!(", {tool}"), "");
        }
        self
    }

    pub fn allows(&self, tool: &str) -> bool {
        self.tools.iter().any(|schema| schema.name == tool)
    }
}

const PLAN_MODE: &str = "\n\nPlan mode is on: plan the work, do not do it. Read the code with \
the read and search tools; only read-only shell commands (such as `git status`, `ls`, `rg`) \
run, and edits are refused. When you understand the task, reply with the plan: the goal, the \
files to change and how, the order of the steps, how to check the result, and any open \
questions for the user. The user reviews the plan and resumes the session to carry it out.";

/// The `pwsh` tool's description when only Windows PowerShell 5.1 is
/// installed. Models write PowerShell 7 syntax by default; a 2B model looped
/// 35 times on `cd x && python ...` before this was said (2026-12-16).
const WINDOWS_POWERSHELL: &str = "Run a command in Windows PowerShell 5.1 inside the sandbox. \
This is not PowerShell 7: `||`, `??` and `a ? b : c` are parse errors. Commands already start \
in the workspace, so leave out `cd`.";

/// Shell tools this host can run, preferred one first.
fn available_shells(shells: &ShellInventory) -> Vec<&'static str> {
    let order: &[&'static str] = if cfg!(windows) {
        // Git Bash cannot start inside an MXC ProcessContainer (ADR 0007).
        &["pwsh", "bash"]
    } else {
        &["bash", "pwsh"]
    };
    let found: Vec<&'static str> = order
        .iter()
        .copied()
        .filter(|tool| shells.shell_for(tool).is_some())
        .collect();
    if found.is_empty() {
        vec![order[0]]
    } else {
        found
    }
}

fn schema(spec: &ToolSpec) -> ToolSchema {
    ToolSchema {
        name: spec.name.to_string(),
        description: spec.description.to_string(),
        parameters: spec.parameters.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_output_style_replaces_or_keeps_the_coding_rules() {
        let shells = ShellInventory::discover();
        let base = Profile::build(ProfileKind::Standard, Path::new("."), &shells);
        assert!(base.system_prompt.contains(CODING_RULES));
        let style = |keep| crate::output_style::OutputStyle {
            name: "Terse".into(),
            description: String::new(),
            body: "Answer in one line.".into(),
            keep_coding_instructions: keep,
            source: "test".into(),
        };
        let replaced = base.clone().with_output_style(&style(false));
        assert!(!replaced.system_prompt.contains("You are a coding agent"));
        assert!(replaced.system_prompt.contains(STYLE_BASE));
        assert!(
            replaced
                .system_prompt
                .ends_with("\n\nOutput style: Terse\nAnswer in one line.")
        );
        assert_eq!(replaced.tools.len(), base.tools.len());
        let kept = base.with_output_style(&style(true));
        assert!(kept.system_prompt.contains(CODING_RULES));
        assert!(kept.system_prompt.ends_with("Answer in one line."));
    }

    #[test]
    fn minimal_has_only_shell_tools_and_a_short_prompt() {
        let shells = ShellInventory::discover();
        let profile = Profile::build(ProfileKind::Minimal, Path::new("."), &shells);
        assert!(!profile.tools.is_empty());
        assert!(
            profile
                .tools
                .iter()
                .all(|tool| tool.name == "bash" || tool.name == "pwsh" || tool.name == FORGET_TOOL)
        );
        // Freehand's prompt is about 200 words; stay in that range.
        assert!(profile.system_prompt.split_whitespace().count() < 220);
    }

    #[test]
    fn standard_adds_file_tools() {
        let shells = ShellInventory::discover();
        let profile = Profile::build(ProfileKind::Standard, Path::new("."), &shells);
        for name in ["read", "edit", "apply_patch", "grep"] {
            assert!(profile.allows(name), "{name}");
        }
    }

    #[test]
    fn a_tool_can_be_removed_but_not_the_last_one() {
        let shells = ShellInventory::discover();
        let profile =
            Profile::build(ProfileKind::Standard, Path::new("."), &shells).without_tool("bash");
        assert!(!profile.allows("bash"));
        assert!(profile.allows("read"));
        let mut single = Profile::build(ProfileKind::Minimal, Path::new("."), &shells);
        single.tools.truncate(1);
        let only = single.tools[0].name.clone();
        assert_eq!(single.without_tool(&only).tools.len(), 1);
    }

    // Windows PowerShell 5.1 exists only on Windows, and its path is told
    // apart with Windows path rules.
    #[cfg(windows)]
    #[test]
    fn windows_powershell_is_named_and_its_syntax_is_stated() {
        use ram_tools::shell::Shell;
        use ram_tools::shell::ShellKind;
        let shell = |program: &str| Shell {
            kind: ShellKind::PowerShell,
            program: program.into(),
        };
        let old = ShellInventory {
            bash: None,
            pwsh: Some(shell(
                r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe",
            )),
            cmd: None,
        };
        let profile = Profile::build(ProfileKind::Minimal, Path::new("."), &old);
        let pwsh = profile
            .tools
            .iter()
            .find(|tool| tool.name == "pwsh")
            .unwrap();
        assert!(pwsh.description.contains("`||`, `??` and"));
        assert!(
            profile
                .system_prompt
                .contains("pwsh (Windows PowerShell 5.1)")
        );

        let new = ShellInventory {
            bash: None,
            pwsh: Some(shell(r"C:\Program Files\PowerShell\7\pwsh.exe")),
            cmd: None,
        };
        let profile = Profile::build(ProfileKind::Minimal, Path::new("."), &new);
        let pwsh = profile
            .tools
            .iter()
            .find(|tool| tool.name == "pwsh")
            .unwrap();
        assert!(!pwsh.description.contains("5.1"));
        assert!(!profile.system_prompt.contains("5.1"));
    }

    #[test]
    fn names_round_trip() {
        for kind in [ProfileKind::Minimal, ProfileKind::Standard] {
            assert_eq!(ProfileKind::parse(kind.as_str()), Some(kind));
        }
        assert_eq!(ProfileKind::parse("nope"), None);
    }
}
