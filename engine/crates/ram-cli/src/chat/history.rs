//! Input history kept across sessions: `<root>/chat_history.jsonl`, one
//! `{"workspace", "text"}` line per thing typed. Up in a new chat walks back
//! through what was typed in the same workspace.

use std::io::Write;
use std::path::Path;

use serde_json::Value;
use serde_json::json;

/// Entries loaded into the editor.
pub const LOADED: usize = 500;
/// Past this many lines the file is cut back to [`KEPT`] when loaded.
const MAX_LINES: usize = 10_000;
const KEPT: usize = 5_000;

/// The last [`LOADED`] entries typed in `workspace`, oldest first.
pub fn load(file: &Path, workspace: &str) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(file) else {
        return Vec::new();
    };
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    if lines.len() > MAX_LINES {
        let kept = lines[lines.len() - KEPT..].join("\n") + "\n";
        let _ = std::fs::write(file, kept);
    }
    let mut entries: Vec<String> = Vec::new();
    for line in &lines {
        let Ok(entry) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if entry["workspace"].as_str() != Some(workspace) {
            continue;
        }
        if let Some(text) = entry["text"].as_str()
            && entries.last().map(String::as_str) != Some(text)
        {
            entries.push(text.to_string());
        }
    }
    let skip = entries.len().saturating_sub(LOADED);
    entries.split_off(skip)
}

/// Adds one entry; failures are ignored (history is a convenience).
pub fn append(file: &Path, workspace: &str, text: &str) {
    if text.trim().is_empty() {
        return;
    }
    let line = json!({"workspace": workspace, "text": text}).to_string();
    if let Ok(mut out) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(file)
    {
        let _ = writeln!(out, "{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_are_kept_per_workspace_in_order() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("chat_history.jsonl");
        assert!(load(&file, "a").is_empty());
        append(&file, "a", "first");
        append(&file, "b", "elsewhere");
        append(&file, "a", "two\nlines");
        append(&file, "a", "two\nlines");
        append(&file, "a", "  ");
        assert_eq!(load(&file, "a"), vec!["first", "two\nlines"]);
        assert_eq!(load(&file, "b"), vec!["elsewhere"]);
    }
}
