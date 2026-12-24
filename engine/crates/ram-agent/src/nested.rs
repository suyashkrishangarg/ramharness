//! Instruction files in the project's subfolders.
//!
//! The system prompt has those of the project folder. A part of a large
//! project can have rules of its own, which the model reads as a note when it
//! first reads a file there. The note is found again in the conversation, so
//! it comes once, and once more after a summary has replaced it.

use std::path::Path;
use std::path::PathBuf;

use serde_json::Value;

use crate::model::ChatMessage;
use crate::model::ModelToolCall;

/// The most of one file that is shown.
const MAX_CHARS: usize = 12_000;

/// The instruction files that count for the files `calls` read and that the
/// conversation does not have yet, outermost first, each with its note.
pub fn found(
    root: &Path,
    resolve: impl Fn(&str) -> Option<PathBuf>,
    calls: &[ModelToolCall],
    messages: &[ChatMessage],
) -> Vec<(PathBuf, String)> {
    let mut found: Vec<(PathBuf, String)> = Vec::new();
    for call in calls.iter().filter(|call| call.name == "read") {
        let path = serde_json::from_str::<Value>(&call.arguments)
            .ok()
            .and_then(|arguments| resolve(arguments["path"].as_str()?));
        let Some(path) = path else { continue };
        let inside = path.strip_prefix(root).ok().and_then(Path::parent);
        let mut folder = root.to_path_buf();
        for part in inside.into_iter().flat_map(Path::components) {
            folder.push(part);
            let Some((file, text)) = ["AGENTS.md", "CLAUDE.md"].iter().find_map(|name| {
                let file = folder.join(name);
                let text = std::fs::read_to_string(&file).ok()?;
                (!text.trim().is_empty()).then_some((file, text))
            }) else {
                continue;
            };
            let shown = file.strip_prefix(root).unwrap_or(&file).to_string_lossy();
            let head = format!("[instructions {}]", shown.replace('\\', "/"));
            // Read by the model itself, or told before.
            if file == path
                || found.iter().any(|(known, _)| *known == file)
                || messages
                    .iter()
                    .any(|m| m.note && m.content.starts_with(&head))
            {
                continue;
            }
            let short: String = text.trim().chars().take(MAX_CHARS).collect();
            let more = match short.len() < text.trim().len() {
                true => "\n[cut here: read the file for the rest]",
                false => "",
            };
            let note = format!(
                "{head} The project's instructions for files in this folder:\n{short}{more}"
            );
            found.push((file, note));
        }
    }
    found
}
