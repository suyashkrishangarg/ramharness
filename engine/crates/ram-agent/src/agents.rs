//! Custom subagents: Markdown files in Claude Code's `.claude/agents` format.
//!
//! A file `<dir>/reviewer.md` defines the agent type `reviewer`:
//!
//! ```text
//! ---
//! name: reviewer
//! description: Reviews a change for bugs. Use after editing code.
//! tools: Read, Grep, Glob
//! ---
//! You review code. Report only real bugs, with file and line.
//! ```
//!
//! Folders searched, workspace first, then the home folder:
//! `.ramharness/agents`, `.claude/agents`. A workspace agent wins over a
//! home agent with the same name. `name` defaults to the file name;
//! `description` is required (the parent model picks an agent by it).
//! `tools` limits the agent to those tools, in Claude Code's names (`Read`,
//! `Bash`, `mcp__server__tool`) or ramharness's; without it the agent has the
//! parent's tools. `disallowedTools` takes tools away (`Write`) or refuses some
//! calls (`Bash(rm:*)`). `model` picks the subagent's route: `inherit` or none
//! keeps the parent's, a name in the routing file's `models` is that route,
//! `provider:model` or a bare model id is used as given (a workspace agent may
//! not change the provider), and Claude Code's `haiku`/`sonnet`/`opus` keep
//! the parent's route unless the routing file maps them. The body is added to the subagent's system prompt.
//!
//! An agent is prompt text and a narrower tool list: it can only take tools
//! away, so a workspace's agents need no trust decision.

use std::path::Path;
use std::path::PathBuf;

use crate::skills::field;
use crate::skills::split_front_matter;

/// Folders searched under the workspace and the home folder, in order.
const AGENT_DIRS: &[&str] = &[".ramharness/agents", ".claude/agents"];

/// An agent file larger than this is skipped.
const MAX_FILE_BYTES: u64 = 64 * 1024;

/// One custom agent type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentDef {
    pub name: String,
    pub description: String,
    /// The tool names as written; `None` means the parent's tools.
    pub tools: Option<Vec<String>>,
    /// Entries the agent may not use, as written: `Write`, `Bash(rm:*)`.
    pub disallowed_tools: Vec<String>,
    /// As written; the server resolves it to a route (see the module docs).
    pub model: Option<String>,
    /// Added to the subagent's system prompt.
    pub prompt: String,
    pub file: PathBuf,
}

/// Finds the agents under `workspace`, then under `home`.
pub fn discover(workspace: &Path, home: Option<&Path>) -> Vec<AgentDef> {
    let mut agents: Vec<AgentDef> = Vec::new();
    for root in std::iter::once(workspace).chain(home) {
        for dir in AGENT_DIRS {
            let Ok(entries) = std::fs::read_dir(root.join(dir)) else {
                continue;
            };
            let mut found: Vec<AgentDef> = entries
                .flatten()
                .filter_map(|entry| load(&entry.path()))
                .collect();
            found.sort_by(|left, right| left.name.cmp(&right.name));
            for agent in found {
                if !agents.iter().any(|known| known.name == agent.name) {
                    agents.push(agent);
                }
            }
        }
    }
    // Plugin agents, named `plugin:agent`.
    for plugin in crate::plugins::discover(home) {
        let vars = plugin.text_vars(workspace);
        for mut agent in plugin.agent_files().iter().filter_map(|file| load(file)) {
            agent.name = format!("{}:{}", plugin.name, agent.name);
            agent.prompt = crate::plugins::expand(&agent.prompt, &vars);
            if !agents.iter().any(|known| known.name == agent.name) {
                agents.push(agent);
            }
        }
    }
    agents
}

fn load(path: &Path) -> Option<AgentDef> {
    if path.extension().and_then(|ext| ext.to_str()) != Some("md")
        || std::fs::metadata(path).ok()?.len() > MAX_FILE_BYTES
    {
        return None;
    }
    let text = std::fs::read_to_string(path).ok()?;
    let (front, body) = split_front_matter(&text)?;
    let name = field(front, "name")
        .filter(|name| !name.is_empty())
        .or_else(|| Some(path.file_stem()?.to_str()?.to_string()))?;
    let valid = name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    let description = field(front, "description").unwrap_or_default();
    if !valid || description.is_empty() {
        return None;
    }
    let tools = field(front, "tools").map(|list| {
        list.split(|c: char| c == ',' || c.is_whitespace())
            .map(|word| word.trim_matches(['[', ']', '"', '\'', '-']))
            .filter(|word| !word.is_empty())
            .map(str::to_string)
            .collect()
    });
    Some(AgentDef {
        name,
        description: description.split_whitespace().collect::<Vec<_>>().join(" "),
        tools,
        disallowed_tools: field(front, "disallowedTools")
            .map(|list| denied_entries(&list))
            .unwrap_or_default(),
        model: field(front, "model").filter(|model| !model.is_empty()),
        prompt: body.trim().to_string(),
        file: path.to_path_buf(),
    })
}

/// The entries of a `disallowedTools` value: words, or a YAML list. A comma or
/// space inside parentheses belongs to the entry (`Bash(git push:*)`).
fn denied_entries(list: &str) -> Vec<String> {
    let mut entries = vec![String::new()];
    let mut depth = 0usize;
    for ch in list.chars() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ => {}
        }
        if depth == 0 && (ch == ',' || ch.is_whitespace()) {
            entries.push(String::new());
        } else if let Some(entry) = entries.last_mut() {
            entry.push(ch);
        }
    }
    entries
        .iter()
        .map(|entry| entry.trim_matches(['[', ']', '"', '\'', '-']).to_string())
        .filter(|entry| !entry.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        std::fs::write(path, text).expect("write");
    }

    #[test]
    fn denied_tools_are_read_as_words_or_a_list() {
        assert_eq!(
            denied_entries("Write, Bash(git push:*) Edit"),
            vec!["Write", "Bash(git push:*)", "Edit"]
        );
        assert_eq!(
            denied_entries("- Write - \"Bash(rm:*)\""),
            vec!["Write", "Bash(rm:*)"]
        );
        assert_eq!(denied_entries("[Write, Edit]"), vec!["Write", "Edit"]);
        assert!(denied_entries("").is_empty());
    }

    #[test]
    fn agents_are_found_parsed_and_the_workspace_wins() {
        let workspace = tempfile::tempdir().expect("workspace");
        let home = tempfile::tempdir().expect("home");
        write(
            &workspace.path().join(".claude/agents/reviewer.md"),
            "---\nname: reviewer\ndescription: >\n  Reviews code\n  for bugs.\ntools: Read, Grep\nmodel: sonnet\n---\nReport bugs only.\n",
        );
        write(
            &workspace.path().join(".ramharness/agents/lister.md"),
            "---\ndescription: Lists files\ntools:\n  - Glob\n  - mcp__fs__list\n---\nList.",
        );
        write(
            &home.path().join(".claude/agents/reviewer.md"),
            "---\ndescription: home reviewer\n---\nHome.",
        );
        write(
            &home.path().join(".claude/agents/helper.md"),
            "---\ndescription: Helps\n---\nHelp.",
        );
        // No description, a bad name, not Markdown: skipped.
        write(
            &home.path().join(".claude/agents/silent.md"),
            "---\nname: silent\n---\nx",
        );
        write(
            &home.path().join(".claude/agents/bad.md"),
            "---\nname: bad name\ndescription: d\n---\nx",
        );
        write(&home.path().join(".claude/agents/notes.txt"), "x");

        let agents = discover(workspace.path(), Some(home.path()));
        let names: Vec<&str> = agents.iter().map(|agent| agent.name.as_str()).collect();
        assert_eq!(names, vec!["lister", "reviewer", "helper"]);
        assert_eq!(
            agents[0].tools.as_deref(),
            Some(&["Glob".to_string(), "mcp__fs__list".to_string()][..])
        );
        assert_eq!(agents[1].description, "Reviews code for bugs.");
        assert_eq!(
            agents[1].tools.as_deref(),
            Some(&["Read".to_string(), "Grep".to_string()][..])
        );
        assert_eq!(agents[1].model.as_deref(), Some("sonnet"));
        assert_eq!(agents[1].prompt, "Report bugs only.");
        assert_eq!(agents[2].tools, None);
    }
}
