//! What the editor offers while the user types: commands after `/`, sessions
//! after `/resume `, files after `@`, and earlier prompts after Ctrl+R. The
//! arrows choose, Tab or Enter takes one.

use std::path::Path;

/// Files listed for `@`; a bigger folder is offered in part.
const MAX_FILES: usize = 20_000;
/// Offers kept for one text.
const MAX_PICKS: usize = 100;

/// One offer.
#[derive(Debug, Clone, PartialEq)]
pub struct Pick {
    pub label: String,
    pub detail: String,
    /// The editor's text once it is taken.
    pub text: String,
    /// Taking it also sends the text.
    pub send: bool,
}

/// Everything that can be offered besides the built-in commands.
#[derive(Debug, Default)]
pub struct Offers {
    /// `/name` and what it does.
    pub commands: Vec<(String, String)>,
    /// Paths in the workspace, `/` between folders.
    pub files: Vec<String>,
    /// Session ids and how to show them, newest first.
    pub sessions: Vec<(String, String)>,
}

impl Offers {
    /// The offers for `text`, with the cursor at its end. None when `text`
    /// already is one of them, so that Enter sends it.
    pub fn picks(&self, text: &str, built_in: &[(&str, &str)]) -> Vec<Pick> {
        if let Some(word) = text.strip_prefix("/resume ") {
            return self.sessions(word.trim());
        }
        if text.starts_with('/') && !text.contains(char::is_whitespace) {
            return self.commands(text, built_in);
        }
        let start = text.rfind(char::is_whitespace).map_or(0, |at| {
            at + text[at..].chars().next().map_or(1, char::len_utf8)
        });
        match text[start..].strip_prefix('@') {
            Some(word) => self.files(&text[..start], word),
            None => Vec::new(),
        }
    }

    fn commands(&self, text: &str, built_in: &[(&str, &str)]) -> Vec<Pick> {
        let mut picks: Vec<Pick> = Vec::new();
        let custom = self
            .commands
            .iter()
            .map(|(name, what)| (name.as_str(), what.as_str()));
        for (name, what) in built_in.iter().copied().chain(custom) {
            if name.starts_with(text) && !picks.iter().any(|pick| pick.label == name) {
                picks.push(Pick {
                    label: name.to_string(),
                    detail: what.to_string(),
                    text: format!("{name} "),
                    send: false,
                });
            }
        }
        picks
    }

    fn sessions(&self, word: &str) -> Vec<Pick> {
        let word = word.to_lowercase();
        if self.sessions.iter().any(|(id, _)| *id == word) {
            return Vec::new();
        }
        self.sessions
            .iter()
            .filter(|(id, title)| id.starts_with(&word) || title.to_lowercase().contains(&word))
            .map(|(id, title)| Pick {
                label: id.chars().take(8).collect(),
                detail: title.clone(),
                text: format!("/resume {id}"),
                send: true,
            })
            .collect()
    }

    fn files(&self, before: &str, word: &str) -> Vec<Pick> {
        let word = word.to_lowercase().replace('\\', "/");
        let mut found: Vec<(u8, usize, &String)> = self
            .files
            .iter()
            .filter_map(|path| {
                let lower = path.to_lowercase();
                let name = lower.rsplit('/').next().unwrap_or(&lower);
                let rank = if name.starts_with(&word) || lower.starts_with(&word) {
                    0
                } else if name.contains(&word) {
                    1
                } else if lower.contains(&word) {
                    2
                } else {
                    return None;
                };
                Some((rank, path.len(), path))
            })
            .collect();
        if found.iter().any(|(_, _, path)| path.to_lowercase() == word) {
            return Vec::new();
        }
        found.sort();
        found
            .into_iter()
            .take(MAX_PICKS)
            .map(|(_, _, path)| Pick {
                label: path.clone(),
                detail: String::new(),
                text: if path.contains(char::is_whitespace) {
                    format!("{before}@\"{path}\" ")
                } else {
                    format!("{before}@{path} ")
                },
                send: false,
            })
            .collect()
    }
}

/// Earlier prompts that contain `text`, newest first, each once.
pub fn earlier(history: &[String], text: &str) -> Vec<Pick> {
    let text = text.to_lowercase();
    let mut picks: Vec<Pick> = Vec::new();
    for prompt in history.iter().rev() {
        if picks.len() == MAX_PICKS {
            break;
        }
        if prompt.to_lowercase().contains(&text) && !picks.iter().any(|pick| pick.text == *prompt) {
            picks.push(Pick {
                label: prompt.split_whitespace().collect::<Vec<_>>().join(" "),
                detail: String::new(),
                text: prompt.clone(),
                send: false,
            });
        }
    }
    picks
}

/// The files under `root` that Git would not ignore, nearest folders first.
pub fn files_in(root: &Path) -> Vec<String> {
    ignore::WalkBuilder::new(root)
        .hidden(false)
        .require_git(false)
        .filter_entry(|entry| entry.file_name() != ".git")
        .build()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_some_and(|kind| kind.is_file()))
        .filter_map(|entry| {
            let path = entry.path().strip_prefix(root).ok()?;
            Some(path.to_str()?.replace('\\', "/"))
        })
        .take(MAX_FILES)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn texts(picks: &[Pick]) -> Vec<&str> {
        picks.iter().map(|pick| pick.text.as_str()).collect()
    }

    fn offers() -> Offers {
        Offers {
            commands: vec![("/review".to_string(), "look at the diff".to_string())],
            files: ["src/lib.rs", "src/chat/library.md", "my notes.txt"]
                .map(String::from)
                .to_vec(),
            sessions: vec![
                ("01ab".to_string(), "2m ago  Fix the login".to_string()),
                ("01cd".to_string(), "1h ago  Write docs".to_string()),
            ],
        }
    }

    #[test]
    fn commands_and_sessions_are_offered_by_name() {
        let offers = offers();
        let built_in = [("/resume", "go on"), ("/rewind", "undo")];
        assert_eq!(
            texts(&offers.picks("/re", &built_in)),
            ["/resume ", "/rewind ", "/review "]
        );
        assert_eq!(
            texts(&offers.picks("/resume login", &built_in)),
            ["/resume 01ab"]
        );
        assert_eq!(offers.picks("/resume ", &built_in).len(), 2);
        assert_eq!(texts(&offers.picks("/resume 01ab", &built_in)), [""; 0]);
    }

    #[test]
    fn files_are_offered_for_the_last_word() {
        let offers = offers();
        assert_eq!(
            texts(&offers.picks("look at @lib", &[])),
            ["look at @src/lib.rs ", "look at @src/chat/library.md "]
        );
        assert_eq!(texts(&offers.picks("@note", &[])), ["@\"my notes.txt\" "]);
        // A whole path is left alone, and so is an address.
        assert_eq!(texts(&offers.picks("@src/lib.rs", &[])), [""; 0]);
        assert_eq!(texts(&offers.picks("a@lib", &[])), [""; 0]);
    }

    #[test]
    fn earlier_prompts_come_newest_first_and_once() {
        let history = ["fix a", "say hi", "fix b", "fix a"].map(String::from);
        assert_eq!(texts(&earlier(&history, "FIX")), ["fix a", "fix b"]);
    }

    #[test]
    fn ignored_files_are_not_listed() {
        let dir = tempfile::tempdir().expect("folder");
        std::fs::create_dir_all(dir.path().join("out")).expect("folder");
        for (name, text) in [(".gitignore", "out/\n"), ("out/a.bin", ""), ("b c.txt", "")] {
            std::fs::write(dir.path().join(name), text).expect("file");
        }
        let mut files = files_in(dir.path());
        files.sort();
        assert_eq!(files, [".gitignore", "b c.txt"]);
    }
}
