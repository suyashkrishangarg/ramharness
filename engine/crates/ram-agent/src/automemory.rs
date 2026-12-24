//! Auto memory, as in Claude Code: a per-project folder of notes the agent
//! keeps between sessions.
//!
//! The folder is outside the workspace (the server passes
//! `~/.ramharness/projects/<workspace key>/memory`), so a repository never
//! sees or ships it. `MEMORY.md` is the index, one line per memory; it is
//! put in the system prompt when a session starts, so the prompt stays the
//! same for the whole session. Each memory is `<name>.md` with front matter.
//! The `memory` tool saves, reads and deletes notes and writes nowhere else.
//! `RAMHARNESS_AUTO_MEMORY=0` turns the feature off.

use std::path::Path;
use std::path::PathBuf;

use serde_json::Value;
use serde_json::json;

use crate::external::ExternalCallFuture;
use crate::external::ExternalSchemasFuture;
use crate::external::ExternalTools;
use crate::model::ToolSchema;

/// The tool name.
pub const MEMORY_TOOL: &str = "memory";

/// The index file.
const INDEX: &str = "MEMORY.md";

/// Index lines put in the prompt; the rest are left out with a note.
const MAX_INDEX_LINES: usize = 200;

/// The longest note the tool saves.
const MAX_NOTE_BYTES: usize = 16 * 1024;

/// How to call the tool, for error remedies and the prompt.
const USAGE: &str = "call `memory` with `op` (`save`, `read` or `delete`) and `name`; \
                     `save` also takes `description` (one line) and `content`.";

/// Whether auto memory is on (`RAMHARNESS_AUTO_MEMORY` is not `0`).
pub fn enabled() -> bool {
    std::env::var("RAMHARNESS_AUTO_MEMORY").map_or(true, |value| value.trim() != "0")
}

/// One project's memory folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoMemory {
    dir: PathBuf,
}

/// A memory name: lower-case letters, digits and `-`, 1 to 64 characters.
fn valid_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

impl AutoMemory {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The index as written, or empty.
    fn index(&self) -> String {
        std::fs::read_to_string(self.dir.join(INDEX)).unwrap_or_default()
    }

    /// The system prompt section: how to use memory, and the index.
    pub fn prompt_section(&self) -> String {
        let index = self.index();
        let lines: Vec<&str> = index
            .lines()
            .filter(|line| !line.trim().is_empty())
            .collect();
        let mut text = String::from(
            "\n\nMemory: you keep notes for this project between sessions. Save with the \
             `memory` tool what a later session needs and cannot get from the code or its \
             history: the user's preferences and corrections, decisions and why, facts about \
             their setup. Update a note rather than adding a near copy; delete one that \
             proves wrong. Read a note before relying on its details.\n",
        );
        text.push_str("To use it, ");
        text.push_str(USAGE);
        text.push('\n');
        if lines.is_empty() {
            text.push_str("No memories yet.");
        } else {
            text.push_str("Memories (read one with `memory` op `read`):\n");
            for line in lines.iter().take(MAX_INDEX_LINES) {
                text.push_str(line);
                text.push('\n');
            }
            if lines.len() > MAX_INDEX_LINES {
                text.push_str(&format!(
                    "({} more lines in the index are not shown.)\n",
                    lines.len() - MAX_INDEX_LINES
                ));
            }
        }
        text
    }

    /// Saves (or replaces) a note and its index line.
    fn save(&self, name: &str, description: &str, content: &str) -> Result<String, String> {
        if content.len() > MAX_NOTE_BYTES {
            return Err(format!(
                "the note is longer than {MAX_NOTE_BYTES} bytes; keep one fact per note"
            ));
        }
        let description = description.split_whitespace().collect::<Vec<_>>().join(" ");
        if description.is_empty() {
            return Err("`description` is required: one line saying what the note is".to_string());
        }
        std::fs::create_dir_all(&self.dir)
            .map_err(|err| format!("cannot create the folder: {err}"))?;
        let file = format!("{name}.md");
        let note = format!(
            "---\nname: {name}\ndescription: {description}\n---\n\n{}\n",
            content.trim()
        );
        std::fs::write(self.dir.join(&file), note).map_err(|err| format!("cannot save: {err}"))?;
        let line = format!("- [{name}]({file}) — {description}");
        let mut replaced = false;
        let mut lines: Vec<String> = self
            .index()
            .lines()
            .map(|existing| {
                if existing.contains(&format!("]({file})")) {
                    replaced = true;
                    line.clone()
                } else {
                    existing.to_string()
                }
            })
            .collect();
        if !replaced {
            lines.push(line);
        }
        std::fs::write(self.dir.join(INDEX), lines.join("\n") + "\n")
            .map_err(|err| format!("cannot update the index: {err}"))?;
        Ok(format!(
            "{} memory `{name}`.",
            if replaced { "Updated" } else { "Saved" }
        ))
    }

    fn read(&self, name: &str) -> Result<String, String> {
        std::fs::read_to_string(self.dir.join(format!("{name}.md")))
            .map_err(|_| format!("no memory named `{name}`"))
    }

    fn delete(&self, name: &str) -> Result<String, String> {
        let file = format!("{name}.md");
        std::fs::remove_file(self.dir.join(&file))
            .map_err(|_| format!("no memory named `{name}`"))?;
        let kept: Vec<String> = self
            .index()
            .lines()
            .filter(|line| !line.contains(&format!("]({file})")))
            .map(str::to_string)
            .collect();
        let text = if kept.is_empty() {
            String::new()
        } else {
            kept.join("\n") + "\n"
        };
        std::fs::write(self.dir.join(INDEX), text)
            .map_err(|err| format!("cannot update the index: {err}"))?;
        Ok(format!("Deleted memory `{name}`."))
    }

    /// Answers a `memory` call.
    pub fn answer(&self, arguments: &Value) -> Result<String, String> {
        if let Some(unknown) = arguments.as_object().and_then(|fields| {
            fields
                .keys()
                .find(|key| !["op", "name", "description", "content"].contains(&key.as_str()))
        }) {
            return Err(format!(
                "invalid_arguments: unknown argument `{unknown}`.\nRemedy: {USAGE}"
            ));
        }
        let text = |key: &str| {
            arguments
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
        };
        let name = text("name").trim();
        if !valid_name(name) {
            return Err(format!(
                "invalid_arguments: `name` must be 1-64 lower-case letters, digits or `-`, \
                 such as `user-prefers-tabs`.\nRemedy: {USAGE}"
            ));
        }
        let result = match text("op") {
            "save" => self.save(name, text("description"), text("content")),
            "read" => self.read(name),
            "delete" => self.delete(name),
            other => Err(format!("unknown op {other:?}. {USAGE}")),
        };
        result.map_err(|problem| format!("memory_failed: {problem}"))
    }
}

/// The `memory` tool's schema.
pub fn schema() -> ToolSchema {
    ToolSchema {
        name: MEMORY_TOOL.to_string(),
        description: "Save, read or delete a note in this project's memory, kept between \
                      sessions. One fact per note; saving an existing name replaces it. \
                      Not for what the code or its history shows, such as a fix you made."
            .to_string(),
        parameters: json!({
            "type": "object",
            "properties": {
                "op": {"type": "string", "enum": ["save", "read", "delete"]},
                "name": {"type": "string", "description": "Lower-case words joined by `-`, such as `user-prefers-tabs`."},
                "description": {"type": "string", "description": "For save: one line saying what the note holds; shown in the index."},
                "content": {"type": "string", "description": "For save: the note. For a correction or decision, add why."}
            },
            "required": ["op", "name"],
            "additionalProperties": false
        }),
    }
}

impl ExternalTools for AutoMemory {
    fn schemas(&self) -> ExternalSchemasFuture<'_> {
        Box::pin(async { vec![schema()] })
    }

    fn handles(&self, name: &str) -> bool {
        name == MEMORY_TOOL
    }

    /// Writes only inside its own folder outside the workspace.
    fn policy_class(&self, _name: &str) -> Option<ram_tools::ToolClass> {
        None
    }

    fn call(&self, _name: &str, arguments: Value) -> ExternalCallFuture {
        let result = self.answer(&arguments);
        Box::pin(async move { result })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_are_saved_indexed_replaced_read_and_deleted() {
        let temp = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let memory = AutoMemory::new(temp.path().join("memory"));
        assert!(memory.prompt_section().ends_with("No memories yet."));

        let save = |name: &str, description: &str, content: &str| {
            memory.answer(&json!({"op": "save", "name": name, "description": description, "content": content}))
        };
        assert_eq!(
            save(
                "user-prefers-tabs",
                "Indent with tabs",
                "The user wants tabs."
            ),
            Ok("Saved memory `user-prefers-tabs`.".into())
        );
        assert_eq!(
            save(
                "db-choice",
                "Postgres, not SQLite",
                "Chosen for concurrency."
            ),
            Ok("Saved memory `db-choice`.".into())
        );
        assert_eq!(
            save(
                "user-prefers-tabs",
                "Indent with tabs, width 4",
                "Tabs, shown as 4."
            ),
            Ok("Updated memory `user-prefers-tabs`.".into())
        );

        let index =
            std::fs::read_to_string(temp.path().join("memory/MEMORY.md")).unwrap_or_default();
        assert_eq!(
            index,
            "- [user-prefers-tabs](user-prefers-tabs.md) — Indent with tabs, width 4\n\
             - [db-choice](db-choice.md) — Postgres, not SQLite\n"
        );
        let section = memory.prompt_section();
        assert!(
            section.contains("- [db-choice](db-choice.md) — Postgres, not SQLite"),
            "{section}"
        );

        let note = memory
            .answer(&json!({"op": "read", "name": "db-choice"}))
            .unwrap_or_default();
        assert!(
            note.contains("description: Postgres, not SQLite")
                && note.contains("Chosen for concurrency."),
            "{note}"
        );

        assert_eq!(
            memory.answer(&json!({"op": "delete", "name": "db-choice"})),
            Ok("Deleted memory `db-choice`.".into())
        );
        assert!(!memory.prompt_section().contains("db-choice"));
        assert!(
            memory
                .answer(&json!({"op": "read", "name": "db-choice"}))
                .is_err()
        );
    }

    #[test]
    fn bad_names_and_missing_descriptions_are_refused() {
        let temp = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let memory = AutoMemory::new(temp.path());
        for name in ["", "../escape", "Has Caps", "a/b", &"x".repeat(65)] {
            let result = memory
                .answer(&json!({"op": "save", "name": name, "description": "d", "content": "c"}));
            assert!(result.is_err(), "{name:?}");
        }
        let guessed = memory.answer(&json!({"key": "tabs", "value": "use tabs"}));
        assert!(guessed.is_err_and(|e| e.contains("`key`") && e.contains("`op`")));
        let missing = memory.answer(&json!({"op": "save", "name": "ok", "content": "c"}));
        assert!(missing.is_err_and(|e| e.contains("description")));
        assert!(!temp.path().join("ok.md").exists());
    }
}
