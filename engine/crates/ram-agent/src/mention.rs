//! `@path` mentions in a prompt: the named workspace files come with it.
//!
//! A mention is `@` at the start of the prompt or after whitespace,
//! followed by a path (`@src/main.rs`, `@"docs/my notes.md"`). Trailing
//! punctuation is not part of the path, so `look at @a.rs, then` names
//! `a.rs`. The loop resolves each mention inside the workspace, checks it
//! with the policy as a read, and adds the file as a logged note: text
//! inline, an image as a picture for models that see images.
//!
//! A small file the prompt names without `@` (`summarize notes.txt`) comes
//! along as well: opening it is what the model would do first, in a step that
//! sends everything again.

/// Mentions read from one prompt; more are ignored.
pub const MAX_MENTIONS: usize = 10;
/// Bytes of one mentioned text file that are inlined.
pub const MAX_TEXT_BYTES: usize = 100 * 1024;

/// Files named without `@` that come along; the model opens others itself.
pub const MAX_NAMED: usize = 5;
/// The most such a file may add. A longer one is read in parts, or searched.
pub const MAX_NAMED_BYTES: usize = 12 * 1024;

/// Words of `prompt` that could be a file of the workspace, in order, without
/// repeats: they have an ending and are no address. Whether they exist is for
/// the caller to see.
pub fn named(prompt: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for word in
        prompt.split(|c: char| c.is_whitespace() || matches!(c, '"' | '`' | '(' | ')' | ','))
    {
        let word = word.trim_matches(|c: char| {
            matches!(
                c,
                '\'' | '*' | '[' | ']' | '{' | '}' | '<' | '>' | ';' | ':' | '!' | '?'
            )
        });
        let word = word.trim_end_matches(['.', '\'']);
        let ending = word
            .rsplit(['/', '\\'])
            .next()
            .and_then(|name| name.rsplit_once('.'))
            .is_some_and(|(_, ending)| {
                (1..=8).contains(&ending.len()) && ending.chars().all(|c| c.is_ascii_alphanumeric())
            });
        if ending
            && !word.contains("://")
            && !word.contains('@')
            && !found.iter().any(|known| known == word)
        {
            found.push(word.to_string());
        }
    }
    found
}

/// The paths mentioned in `prompt`, in order, without repeats.
pub fn mentions(prompt: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let bytes = prompt.as_bytes();
    let mut index = 0;
    while index < bytes.len() && found.len() < MAX_MENTIONS {
        let at_start = index == 0 || bytes[index - 1].is_ascii_whitespace();
        if bytes[index] != b'@' || !at_start {
            index += 1;
            continue;
        }
        let rest = &prompt[index + 1..];
        let (path, used) = if let Some(quoted) = rest.strip_prefix('"') {
            match quoted.find('"') {
                Some(end) => (quoted[..end].to_string(), end + 2),
                None => (String::new(), 1),
            }
        } else {
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            let word = rest[..end].trim_end_matches(|c: char| {
                matches!(
                    c,
                    ',' | ';' | ':' | '!' | '?' | ')' | ']' | '}' | '\'' | '"'
                ) || (c == '.' && !rest[..end].ends_with(".."))
            });
            (word.to_string(), end)
        };
        if !path.is_empty() && !found.contains(&path) {
            found.push(path);
        }
        index += 1 + used;
    }
    found
}

/// The note for a mentioned text file from its first bytes and its full
/// size: the content, cut at [`MAX_TEXT_BYTES`]; `None` when the bytes are
/// not UTF-8 text.
pub fn text_note(shown: &str, bytes: &[u8], total: u64) -> Option<String> {
    let cut = bytes.len().min(MAX_TEXT_BYTES);
    let text = match std::str::from_utf8(&bytes[..cut]) {
        Ok(text) => text,
        // A cut inside a character: keep the valid prefix.
        Err(err) if err.error_len().is_none() => {
            std::str::from_utf8(&bytes[..err.valid_up_to()]).ok()?
        }
        Err(_) => return None,
    };
    if text.contains('\0') {
        return None;
    }
    let more = if total > text.len() as u64 {
        format!(
            "\n[... {} more bytes; read the file for the rest]",
            total - text.len() as u64
        )
    } else {
        String::new()
    };
    Some(format!("[file @{shown}]\n```\n{text}\n```{more}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn mentions_are_paths_after_an_at_sign() {
        assert_eq!(
            mentions(
                "@a.rs look at @src/b.rs, then @\"docs/my notes.md\". mail me@example.com @a.rs"
            ),
            vec!["a.rs", "src/b.rs", "docs/my notes.md"]
        );
        assert_eq!(
            mentions("compare @../x.txt and @.env."),
            vec!["../x.txt", ".env"]
        );
        assert!(mentions("no mentions @ here").is_empty());
    }

    #[test]
    fn files_named_in_passing_are_found() {
        assert_eq!(
            named(
                "Merge mon.txt, `wed.txt` and (docs/fri.md). Is x.y in it? See https://a.io/b.html or @c.rs."
            ),
            vec!["mon.txt", "wed.txt", "docs/fri.md", "x.y"]
        );
        assert!(
            named("Tell me about 3 things... and e.g. this")
                .iter()
                .all(|w| w == "e.g")
        );
    }

    #[test]
    fn text_files_are_inlined_and_binary_ones_are_not() {
        assert_eq!(
            text_note("a.txt", b"hello", 5).as_deref(),
            Some("[file @a.txt]\n```\nhello\n```")
        );
        assert_eq!(text_note("b.bin", b"\x00\x01\x02", 3), None);
        let long = "é".repeat(MAX_TEXT_BYTES);
        let note = text_note("long.txt", long.as_bytes(), long.len() as u64).expect("text");
        assert!(note.ends_with("more bytes; read the file for the rest]"));
    }
}
