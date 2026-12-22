//! Custom slash commands: prompt templates in Markdown files, the
//! `.claude/commands` format Claude Code uses.
//!
//! A file `<dir>/review.md` defines `/review`; `<dir>/git/commit.md` defines
//! `/git:commit`. Folders searched, workspace first, then the home folder:
//! `.ramharness/commands`, `.claude/commands`. A workspace command wins over
//! a home command with the same name.
//!
//! The body is the prompt. `$ARGUMENTS` is replaced by everything after the
//! name, and `$1` to `$9` by the words of it. A body that uses neither gets
//! the arguments appended. Optional YAML-style frontmatter may give a
//! `description`, which `ramharness commands` lists.
//!
//! `` !`command` `` in a body runs that shell command when the command is
//! used, and its output is put before the prompt (Claude Code's injected
//! shell). The commands are taken from the file as written: arguments are
//! never put into them. They run as the session's own shell calls, through
//! its PreSkillShellCommand and PreToolUse hooks, policy, approvals and
//! sandbox. A workspace's commands run them only in a trusted workspace;
//! otherwise a command is only text, which needs no trust decision.

use std::path::Path;
use std::path::PathBuf;

/// Folders searched under the workspace and the home folder, in order.
const COMMAND_DIRS: &[&str] = &[".ramharness/commands", ".claude/commands"];

/// A command shipped with ramharness. A file command of the same name
/// replaces it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuiltIn {
    pub name: &'static str,
    pub description: &'static str,
    pub body: &'static str,
}

/// The built-in commands. `/compact` is not here: the loop handles it.
pub const BUILT_IN: &[BuiltIn] = &[
    BuiltIn {
        name: "init",
        description: "write or improve AGENTS.md for this project",
        body: "Write AGENTS.md at the workspace root: the guide a coding agent reads before \
working here. Look at the project first: its README, build and package files, CI config, \
the layout of its folders and a few central source files. If AGENTS.md (or CLAUDE.md) \
already exists, read it and improve it instead of starting over.\n\n\
Include only what an agent cannot guess and needs often: the exact commands to build, \
test (all tests and one test), lint and format; the architecture in a few lines (the main \
parts and how they connect); conventions that differ from the language's defaults; and \
traps (generated files, slow steps, things not to touch). Keep it short, under about 120 \
lines, plain Markdown, no filler and nothing you did not verify in the files.",
    },
    BuiltIn {
        name: "review",
        description: "review the current changes for bugs",
        body: "Review the uncommitted changes in this repository (run `git status` and \
`git diff HEAD`; when arguments below name a branch, commit or path, review that \
instead).\n\n\
Read enough of the surrounding code to judge each change. Report real problems only: \
bugs, wrong edge cases, broken error handling, security issues, races, and changes that \
break callers. For each give the file and line, what goes wrong and a concrete input or \
state that triggers it, most severe first. Skip style preferences. Do not edit any file. \
If you find nothing wrong, say so in one line.",
    },
    BuiltIn {
        name: "security-review",
        description: "look for security holes in the current changes",
        body: "Review the uncommitted changes in this repository for security holes (run \
`git status` and `git diff HEAD`; when arguments below name a branch, commit or path, review \
that instead).\n\n\
Follow data that someone else controls (requests, files, environment, other services) from \
where it enters to where it is used, reading the code around the change. Look for injection \
into commands, queries, paths and pages; missing or wrong permission checks; secrets in code \
or logs; unsafe parsing; weak or misused cryptography; and requests an attacker can aim. \
Report only what the code shows can be reached. For each give the file and line, how it is \
attacked, what the attacker gains and the smallest fix, most severe first. Leave out \
theoretical risks and holes the change neither adds nor touches. Do not edit any file. If you \
find nothing, say what you checked in two lines.",
    },
    BuiltIn {
        name: "simplify",
        description: "make the current changes simpler without changing what they do",
        body: "Simplify the uncommitted changes in this repository (`git diff HEAD`; when \
arguments below name files or a folder, work on those instead).\n\n\
Look for code the project already has a helper for, repeated blocks, cases that cannot \
happen, options nobody uses, needless layers and comments that only repeat the code. Prefer \
deleting to moving. Keep behaviour, public names and test coverage as they are, and leave \
unrelated code alone. Make the changes, run the tests that cover them, and end with a short \
list of what went and why.",
    },
    BuiltIn {
        name: "commit",
        description: "commit the current changes with good messages",
        body: "Commit the uncommitted changes. Look at `git status`, `git diff HEAD` and the \
last ten commit messages first, and write messages the way this repository does. Split \
changes that are about different things into separate commits. Leave out files that look like \
secrets, local settings or build output, and say which. Do not push and do not change \
history.",
    },
    BuiltIn {
        name: "research",
        description: "research a question on the web and write a report with sources",
        body: "Research the question below and write a report. If there is no question, or \
what is asked could mean very different things, ask first.\n\n\
1. Split it into the three to six smaller questions its answer depends on, and list them as \
todos.\n\
2. For each, search with several wordings, then open and read the best pages: a search result \
line is not a source. Prefer primary sources (the maker's documents, the paper, the law, the \
data) and recent ones, and note each page's date. Use subagents for questions that do not \
depend on each other.\n\
3. Check every claim that matters against a second, independent source. Where sources \
disagree, say so and say which you trust and why.\n\
4. Write the report: the answer in a few sentences first, then the sections, each claim with a \
link to the page it came from, then what is uncertain or could not be found. Never cite a page \
you did not open, and never fill a gap with a guess.\n\n\
If web search is not available here, say how to turn it on and stop.",
    },
    BuiltIn {
        name: "new-skill",
        description: "write a skill: instructions the agent opens when a task needs them",
        body: "Write a skill for what is described below; if nothing is, make one from what \
was just done in this conversation. Ask at most two questions, and only if you cannot go on \
without the answers.\n\n\
A skill is a folder `.claude/skills/<name>/` in the workspace with a `SKILL.md`: front matter \
with `name` (lower case, hyphens) and `description`, then the instructions. The description is \
all the agent sees until it opens the skill, so say what the skill does and when to use it, \
in the words a user would use, under 200 characters. Write the instructions for someone \
capable who does not know this project: the steps, exact commands, what a good result looks \
like and the traps, under about 150 lines. Put long references and scripts in files beside it \
and say when to open each. Run any script you add. Then show the user the description and how \
to try it: `/<name>`.",
    },
];

/// A command file larger than this is skipped.
const MAX_FILE_BYTES: u64 = 64 * 1024;

/// One discovered command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    /// The name after `/`, such as `review` or `git:commit`.
    pub name: String,
    pub description: String,
    pub body: String,
    pub file: PathBuf,
    /// Found in the workspace (not the home folder or a plugin).
    pub from_workspace: bool,
}

/// The commands of a workspace.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Commands {
    commands: Vec<Command>,
}

impl Commands {
    /// Finds commands under `workspace`, then under `home`.
    pub fn discover(workspace: &Path, home: Option<&Path>) -> Self {
        let mut commands: Vec<Command> = Vec::new();
        for root in std::iter::once(workspace).chain(home) {
            for dir in COMMAND_DIRS {
                let mut found = Vec::new();
                collect(&root.join(dir), "", &mut found, 0);
                found.sort_by(|left, right| left.name.cmp(&right.name));
                for mut command in found {
                    command.from_workspace = root == workspace;
                    if !commands.iter().any(|known| known.name == command.name) {
                        commands.push(command);
                    }
                }
            }
        }
        // Plugin commands, named `plugin:command`.
        for plugin in crate::plugins::discover(home) {
            let vars = plugin.text_vars(workspace);
            let mut found = Vec::new();
            for source in plugin.command_sources() {
                match source {
                    crate::plugins::CommandSource::Dir(dir) => collect(&dir, "", &mut found, 0),
                    crate::plugins::CommandSource::File { name, path } => {
                        let mut one = Vec::new();
                        if let Some(parent) = path.parent() {
                            collect(parent, "", &mut one, 3);
                        }
                        let stem = path.file_stem().and_then(|stem| stem.to_str());
                        if let Some(mut command) = one
                            .into_iter()
                            .find(|command| Some(command.name.as_str()) == stem)
                        {
                            if let Some(name) = name {
                                command.name = name;
                            }
                            found.push(command);
                        }
                    }
                    crate::plugins::CommandSource::Inline {
                        name,
                        description,
                        content,
                    } => found.push(Command {
                        description: if description.is_empty() {
                            first_line(&content)
                        } else {
                            description
                        },
                        name,
                        body: content,
                        file: plugin.root.join(".claude-plugin").join("plugin.json"),
                        from_workspace: false,
                    }),
                }
            }
            found.sort_by(|left, right| left.name.cmp(&right.name));
            for mut command in found {
                command.name = format!("{}:{}", plugin.name, command.name);
                command.body = crate::plugins::expand(&command.body, &vars);
                if !commands.iter().any(|known| known.name == command.name) {
                    commands.push(command);
                }
            }
        }
        Self { commands }
    }

    pub fn list(&self) -> &[Command] {
        &self.commands
    }

    pub fn get(&self, name: &str) -> Option<&Command> {
        self.commands.iter().find(|command| command.name == name)
    }

    /// The body a command name stands for: a file command, else a built-in.
    fn body(&self, name: &str) -> Option<&str> {
        self.get(name)
            .map(|command| command.body.as_str())
            .or_else(|| {
                BUILT_IN
                    .iter()
                    .find(|built_in| built_in.name == name)
                    .map(|built_in| built_in.body)
            })
    }

    /// The prompt a `/name args` prompt stands for, or `None` when the
    /// prompt does not start with a known command (it is then sent as is).
    pub fn expand(&self, prompt: &str) -> Option<String> {
        self.expansion(prompt).map(|expansion| expansion.prompt)
    }

    /// [`Self::expand`] with the command's name, arguments and source, as a
    /// `UserPromptExpansion` hook is told them.
    pub fn expansion(&self, prompt: &str) -> Option<Expansion> {
        let rest = prompt.trim_start().strip_prefix('/')?;
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let (name, args) = rest.split_at(end);
        let body = self.body(name)?;
        Some(Expansion {
            name: name.to_string(),
            args: args.trim().to_string(),
            shell: shell_commands(body),
            from_workspace: self.get(name).is_some_and(|command| command.from_workspace),
            source: if self.get(name).is_some() {
                "custom"
            } else {
                "builtin"
            },
            prompt: fill(body, args.trim()),
        })
    }
}

/// A `/name args` prompt and the prompt it stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expansion {
    pub name: String,
    pub args: String,
    /// `custom` (a command file), `builtin` or `skill`.
    pub source: &'static str,
    pub prompt: String,
    /// The body's `` !`command` `` shell commands, as written.
    pub shell: Vec<String>,
    /// The command came from the workspace's own folders.
    pub from_workspace: bool,
}

/// The `` !`command` `` shell commands in a body, in order.
pub fn shell_commands(body: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = body;
    while let Some(start) = rest.find("!`") {
        let after = &rest[start + 2..];
        let Some(end) = after.find('`') else {
            break;
        };
        let command = after[..end].trim();
        if !command.is_empty() && !command.contains('\n') {
            found.push(command.to_string());
        }
        rest = &after[end + 1..];
    }
    found
}

/// Puts the arguments into a body.
fn fill(body: &str, args: &str) -> String {
    let words: Vec<&str> = args.split_whitespace().collect();
    let uses_arguments = body.contains("$ARGUMENTS");
    let mut uses_positional = false;
    let mut out = String::with_capacity(body.len() + args.len());
    let mut chars = body.char_indices().peekable();
    while let Some((at, ch)) = chars.next() {
        if ch == '$' {
            if body[at..].starts_with("$ARGUMENTS") {
                out.push_str(args);
                for _ in 0.."ARGUMENTS".len() {
                    chars.next();
                }
                continue;
            }
            if let Some(&(_, digit)) = chars.peek()
                && let Some(index) = digit.to_digit(10).filter(|index| *index >= 1)
            {
                chars.next();
                uses_positional = true;
                out.push_str(words.get(index as usize - 1).copied().unwrap_or(""));
                continue;
            }
        }
        out.push(ch);
    }
    if !uses_arguments && !uses_positional && !args.is_empty() {
        out = format!("{}\n\nArguments: {args}", out.trim_end());
    }
    out
}

/// Reads command files under `dir`; subfolders become `prefix:` namespaces.
fn collect(dir: &Path, prefix: &str, out: &mut Vec<Command>, depth: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        if !stem
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            continue;
        }
        if path.is_dir() {
            if depth < 3 {
                collect(&path, &format!("{prefix}{stem}:"), out, depth + 1);
            }
            continue;
        }
        if path.extension().and_then(|ext| ext.to_str()) != Some("md")
            || entry.metadata().map(|meta| meta.len()).unwrap_or(u64::MAX) > MAX_FILE_BYTES
        {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let (description, body) = split_frontmatter(&text);
        out.push(Command {
            name: format!("{prefix}{stem}"),
            description: description.unwrap_or_else(|| first_line(&body)),
            body,
            file: path,
            from_workspace: false,
        });
    }
}

/// The frontmatter's `description` and the body after it.
fn split_frontmatter(text: &str) -> (Option<String>, String) {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let Some(rest) = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))
    else {
        return (None, text.trim().to_string());
    };
    let Some(end) = rest.find("\n---") else {
        return (None, text.trim().to_string());
    };
    let description = rest[..end].lines().find_map(|line| {
        line.strip_prefix("description:")
            .map(|value| value.trim().trim_matches(['"', '\'']).to_string())
    });
    let body = rest[end + 4..].trim_start_matches(['-', '\r', '\n']).trim();
    (description, body.to_string())
}

fn first_line(body: &str) -> String {
    body.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default()
        .chars()
        .take(80)
        .collect()
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        std::fs::write(path, text).expect("write");
    }

    #[test]
    fn commands_are_found_namespaced_and_the_workspace_wins() {
        let workspace = tempfile::tempdir().expect("workspace");
        let home = tempfile::tempdir().expect("home");
        write(
            &workspace.path().join(".claude/commands/review.md"),
            "---\ndescription: Review a file\n---\nReview $ARGUMENTS carefully.",
        );
        write(
            &workspace.path().join(".ramharness/commands/git/commit.md"),
            "Commit with message $1.",
        );
        write(
            &home.path().join(".claude/commands/review.md"),
            "home review",
        );
        write(&home.path().join(".claude/commands/fix.md"), "Fix the bug.");
        write(&home.path().join(".claude/commands/bad name.md"), "skipped");

        let commands = Commands::discover(workspace.path(), Some(home.path()));
        let names: Vec<&str> = commands.list().iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, vec!["git:commit", "review", "fix"]);
        assert_eq!(
            commands.get("review").expect("review").description,
            "Review a file"
        );
        assert_eq!(
            commands.get("fix").expect("fix").description,
            "Fix the bug."
        );

        assert_eq!(
            commands.expand("/review src/a.rs").as_deref(),
            Some("Review src/a.rs carefully.")
        );
        assert_eq!(
            commands.expand("/git:commit fix-typo extra").as_deref(),
            Some("Commit with message fix-typo.")
        );
        assert_eq!(
            commands.expand("/fix the parser").as_deref(),
            Some("Fix the bug.\n\nArguments: the parser")
        );
        assert_eq!(commands.expand("/usr/bin/env is a path"), None);
        assert_eq!(commands.expand("not a command"), None);
    }

    #[test]
    fn a_dollar_sign_that_is_not_a_placeholder_is_kept() {
        assert_eq!(
            fill("Costs $5 and $x; see $0.", ""),
            "Costs  and $x; see $0."
        );
        assert_eq!(fill("Pay $ARGUMENTS now", "$10"), "Pay $10 now");
    }

    #[test]
    fn shell_lines_are_found_as_written() {
        assert_eq!(
            shell_commands("a !`git status` b `code` !`` c !`echo x`, !`unclosed"),
            vec!["git status".to_string(), "echo x".to_string()]
        );
        assert!(shell_commands("no shell here").is_empty());
    }

    #[test]
    fn built_in_commands_expand_unless_a_file_replaces_them() {
        let workspace = tempfile::tempdir().expect("workspace");
        let commands = Commands::discover(workspace.path(), None);
        let init = commands.expand("/init focus on tests").expect("init");
        assert!(init.contains("AGENTS.md") && init.ends_with("\n\nArguments: focus on tests"));
        let review = commands.expand("/review").expect("review");
        assert!(review.contains("git diff HEAD") && !review.contains("Arguments"));
        assert_eq!(commands.expand("/compact"), None);

        write(&workspace.path().join(".claude/commands/review.md"), "mine");
        let commands = Commands::discover(workspace.path(), None);
        assert_eq!(commands.expand("/review").as_deref(), Some("mine"));
    }
}
