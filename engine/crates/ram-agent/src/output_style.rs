//! Output styles, as in Claude Code: a named piece of the system prompt
//! that changes how the agent works and replies.
//!
//! A style is a markdown file with front matter: `name`, `description` and
//! `keep-coding-instructions` (default `false`). Without that flag, the
//! style replaces the profile's coding rules; with it, the style is added
//! after them. Styles come from, in order, a later one replacing an earlier
//! one of the same name:
//!
//! - the built-in `default`, `explanatory` and `learning`;
//! - `~/.claude/output-styles` and `~/.ramharness/output-styles`;
//! - plugins' `output-styles/` (or their manifest's `outputStyles`);
//! - the workspace's `.claude/output-styles` and `.ramharness/output-styles`.
//!
//! The `outputStyle` setting picks one (`~/.claude/settings.json`, then
//! `~/.ramharness/settings.json`, then the workspace's `.claude` and
//! `.ramharness` `settings.json` and `settings.local.json`; the last one
//! set wins), and `--output-style` overrides it. Names match ignoring case.

use std::path::Path;
use std::path::PathBuf;

use crate::skills::field;
use crate::skills::split_front_matter;

/// The name of the style that changes nothing.
pub const DEFAULT_STYLE: &str = "default";

/// The longest style body read.
const MAX_BODY_BYTES: usize = 32 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputStyle {
    pub name: String,
    pub description: String,
    /// The text put in the system prompt.
    pub body: String,
    /// Keep the profile's coding rules and add the style after them.
    pub keep_coding_instructions: bool,
    /// `built-in`, or the file it came from.
    pub source: String,
}

impl OutputStyle {
    /// Whether this is the style that changes nothing.
    pub fn is_default(&self) -> bool {
        self.name.eq_ignore_ascii_case(DEFAULT_STYLE)
    }
}

const EXPLANATORY: &str = "Besides doing the task, help the user understand this codebase and \
your choices. Around the code you write, add short insights, each a block that starts with \
`★ Insight` and holds two or three points: why this approach, how the change fits the project, \
or a pattern in this code worth knowing. Keep them specific to this code, not general \
programming advice, and keep doing the task fully.";

const LEARNING: &str = "The user wants to learn by doing. Do the task, but leave one or two \
small, meaningful pieces for the user to write: a design decision, the core of a function, the \
handling of an edge case. Put a `TODO(human)` comment where each goes, and in your reply say \
what to write, why it matters and what to weigh. Do the routine parts yourself, and say when \
you are waiting for the user's piece. Add short `★ Insight` blocks, as in the explanatory style, \
where they teach something about this code.";

/// The built-in styles.
pub fn builtins() -> Vec<OutputStyle> {
    let style = |name: &str, description: &str, body: &str, keep| OutputStyle {
        name: name.to_string(),
        description: description.to_string(),
        body: body.to_string(),
        keep_coding_instructions: keep,
        source: "built-in".to_string(),
    };
    vec![
        style(
            DEFAULT_STYLE,
            "The standard coding agent: does the task and replies briefly",
            "",
            true,
        ),
        style(
            "explanatory",
            "Explains its choices and the codebase while it works",
            EXPLANATORY,
            true,
        ),
        style(
            "learning",
            "Leaves small pieces for you to write, to learn by doing",
            LEARNING,
            true,
        ),
    ]
}

/// Reads one style file; `None` if it cannot be read or is empty.
fn read_style(path: &Path, vars: &[(String, String)]) -> Option<OutputStyle> {
    let text = std::fs::read_to_string(path).ok()?;
    let stem = path.file_stem()?.to_string_lossy().to_string();
    let (front, body) = split_front_matter(&text).unwrap_or(("", &text));
    let mut body = crate::plugins::expand(body.trim(), vars);
    if body.len() > MAX_BODY_BYTES {
        let mut end = MAX_BODY_BYTES;
        while !body.is_char_boundary(end) {
            end -= 1;
        }
        body.truncate(end);
    }
    if body.is_empty() {
        return None;
    }
    let name = field(front, "name")
        .map(|name| name.trim_matches(['"', '\'']).trim().to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or(stem);
    Some(OutputStyle {
        name,
        description: field(front, "description")
            .map(|text| text.trim_matches(['"', '\'']).to_string())
            .unwrap_or_default(),
        body,
        keep_coding_instructions: field(front, "keep-coding-instructions")
            .is_some_and(|value| value.trim().eq_ignore_ascii_case("true")),
        source: path.display().to_string(),
    })
}

/// The `.md` files of a folder, sorted, or the path itself when it is a file.
fn style_files(path: &Path) -> Vec<PathBuf> {
    if path.is_file() {
        return vec![path.to_path_buf()];
    }
    let mut files: Vec<PathBuf> = std::fs::read_dir(path)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
        })
        .collect();
    files.sort();
    files
}

/// Adds a style, replacing one of the same name.
fn add(styles: &mut Vec<OutputStyle>, style: OutputStyle) {
    styles.retain(|old| !old.name.eq_ignore_ascii_case(&style.name));
    styles.push(style);
}

/// Every style a session in `workspace` can use.
pub fn discover(workspace: &Path, home: Option<&Path>) -> Vec<OutputStyle> {
    let mut styles = builtins();
    let mut load = |dir: &Path, vars: &[(String, String)]| {
        for file in style_files(dir) {
            if let Some(style) = read_style(&file, vars) {
                add(&mut styles, style);
            }
        }
    };
    if let Some(home) = home {
        load(&home.join(".claude").join("output-styles"), &[]);
        load(&home.join(".ramharness").join("output-styles"), &[]);
        for plugin in crate::plugins::discover(Some(home)) {
            let vars = plugin.text_vars(workspace);
            for dir in plugin.output_style_paths() {
                load(&dir, &vars);
            }
        }
    }
    load(&workspace.join(".claude").join("output-styles"), &[]);
    load(&workspace.join(".ramharness").join("output-styles"), &[]);
    styles
}

/// The `outputStyle` the settings files pick, the last one set winning:
/// the files are read from the last.
pub fn selected(workspace: &Path, home: Option<&Path>) -> Option<String> {
    let mut files = Vec::new();
    if let Some(home) = home {
        files.push(home.join(".claude").join("settings.json"));
        files.push(home.join(".ramharness").join("settings.json"));
    }
    for dir in [".claude", ".ramharness"] {
        files.push(workspace.join(dir).join("settings.json"));
        files.push(workspace.join(dir).join("settings.local.json"));
    }
    files
        .iter()
        .rev()
        .filter_map(|file| std::fs::read_to_string(file).ok())
        .filter_map(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .filter_map(|settings| {
            settings
                .get("outputStyle")
                .and_then(serde_json::Value::as_str)
                .map(|name| name.trim().to_string())
        })
        .find(|name| !name.is_empty())
}

/// Finds a style by name, ignoring case.
pub fn find<'a>(styles: &'a [OutputStyle], name: &str) -> Option<&'a OutputStyle> {
    styles
        .iter()
        .find(|style| style.name.eq_ignore_ascii_case(name.trim()))
}

/// The style a session uses: `explicit` (`--output-style`), else the
/// settings' choice. `Ok(None)` is the default style. An unknown explicit
/// name is an error; an unknown name from settings gives the default and a
/// note.
pub fn resolve(
    workspace: &Path,
    home: Option<&Path>,
    explicit: Option<&str>,
) -> Result<(Option<OutputStyle>, Option<String>), String> {
    let styles = discover(workspace, home);
    let names = || {
        styles
            .iter()
            .map(|style| style.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    if let Some(name) = explicit {
        return match find(&styles, name) {
            Some(style) if style.is_default() => Ok((None, None)),
            Some(style) => Ok((Some(style.clone()), None)),
            None => Err(format!(
                "unknown output style {name:?}; available: {}",
                names()
            )),
        };
    }
    let Some(name) = selected(workspace, home) else {
        return Ok((None, None));
    };
    Ok(match find(&styles, &name) {
        Some(style) if style.is_default() => (None, None),
        Some(style) => (Some(style.clone()), None),
        None => (
            None,
            Some(format!(
                "the outputStyle setting names {name:?}, which was not found; using the default (available: {})",
                names()
            )),
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap_or_else(|err| panic!("{err}"));
        }
        std::fs::write(path, text).unwrap_or_else(|err| panic!("{err}"));
    }

    #[test]
    fn styles_come_from_home_and_workspace_and_settings_pick_one() {
        let temp = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let (home, workspace) = (temp.path().join("home"), temp.path().join("ws"));
        write(
            &home.join(".claude/output-styles/terse.md"),
            "---\nname: Terse\ndescription: Few words\n---\nAnswer in one line.\n",
        );
        write(
            &workspace.join(".ramharness/output-styles/reviewer.md"),
            "---\ndescription: Reviews\nkeep-coding-instructions: true\n---\nReview first.\n",
        );
        // A workspace style replaces the built-in of the same name.
        write(
            &workspace.join(".claude/output-styles/learning.md"),
            "Teach slowly.",
        );

        let styles = discover(&workspace, Some(&home));
        let terse = find(&styles, "terse").unwrap_or_else(|| panic!("terse"));
        assert_eq!(
            (terse.name.as_str(), terse.description.as_str()),
            ("Terse", "Few words")
        );
        assert_eq!(terse.body, "Answer in one line.");
        assert!(!terse.keep_coding_instructions);
        let reviewer = find(&styles, "Reviewer").unwrap_or_else(|| panic!("reviewer"));
        assert!(reviewer.keep_coding_instructions);
        let learning = find(&styles, "learning").unwrap_or_else(|| panic!("learning"));
        assert_eq!(learning.body, "Teach slowly.");
        assert!(find(&styles, "explanatory").is_some());

        assert_eq!(resolve(&workspace, Some(&home), None), Ok((None, None)));
        write(
            &home.join(".claude/settings.json"),
            r#"{"outputStyle": "Explanatory"}"#,
        );
        write(
            &workspace.join(".ramharness/settings.local.json"),
            r#"{"outputStyle": "terse"}"#,
        );
        let (style, note) = resolve(&workspace, Some(&home), None).unwrap_or_default();
        assert_eq!(style.map(|style| style.name), Some("Terse".to_string()));
        assert_eq!(note, None);

        let (style, _) = resolve(&workspace, Some(&home), Some("explanatory")).unwrap_or_default();
        assert!(style.is_some_and(|style| style.body.contains("★ Insight")));
        assert_eq!(
            resolve(&workspace, Some(&home), Some("Default")),
            Ok((None, None))
        );
        assert!(
            resolve(&workspace, Some(&home), Some("pirate"))
                .is_err_and(|err| err.contains("pirate") && err.contains("Terse"))
        );

        write(
            &workspace.join(".ramharness/settings.local.json"),
            r#"{"outputStyle": "pirate"}"#,
        );
        let (style, note) = resolve(&workspace, Some(&home), None).unwrap_or_default();
        assert_eq!(style, None);
        assert!(note.is_some_and(|note| note.contains("pirate")));
    }
}
