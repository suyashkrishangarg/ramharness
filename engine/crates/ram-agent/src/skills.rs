//! Agent Skills: folders of instructions the model loads when a task needs
//! them (the `SKILL.md` format Claude Code and Codex use).
//!
//! Progressive disclosure keeps the prompt small: the prompt lists each
//! skill's name and one-line description, and the `skill` tool returns the
//! full `SKILL.md` body, or one file bundled with it, only when asked.
//!
//! Skills are found in `.ramharness/skills`, `.claude/skills` and
//! `.agents/skills`, in the workspace first and then in the home folder; a
//! workspace skill wins over a home skill with the same name.

use std::path::Path;
use std::path::PathBuf;

use serde_json::json;

use crate::model::ToolSchema;

/// The tool that loads a skill.
pub const SKILL_TOOL: &str = "skill";

/// Folders searched under the workspace and the home folder, in order.
const SKILL_DIRS: &[&str] = &[".ramharness/skills", ".claude/skills", ".agents/skills"];

/// At most this many skills are listed, so the prompt stays bounded.
const MAX_SKILLS: usize = 64;

/// A bundled file larger than this is refused.
const MAX_FILE_BYTES: u64 = 256 * 1024;

/// One discovered skill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skill {
    pub name: String,
    pub description: String,
    /// The folder holding `SKILL.md`.
    pub dir: PathBuf,
    /// `${NAME}` values put into the instructions (a plugin's paths).
    pub vars: Vec<(String, String)>,
}

/// The skills a session can load.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Skills {
    skills: Vec<Skill>,
}

impl Skills {
    /// Finds skills under `workspace`, then under `home`.
    pub fn discover(workspace: &Path, home: Option<&Path>) -> Self {
        let mut skills: Vec<Skill> = Vec::new();
        let roots = std::iter::once(workspace).chain(home);
        for root in roots {
            for dir in SKILL_DIRS {
                let Ok(entries) = std::fs::read_dir(root.join(dir)) else {
                    continue;
                };
                let mut found: Vec<Skill> = entries
                    .flatten()
                    .filter_map(|entry| load(&entry.path()))
                    .collect();
                found.sort_by(|left, right| left.name.cmp(&right.name));
                for skill in found {
                    if skills.len() < MAX_SKILLS
                        && !skills.iter().any(|known| known.name == skill.name)
                    {
                        skills.push(skill);
                    }
                }
            }
        }
        // Plugin skills, named `plugin:skill`.
        for plugin in crate::plugins::discover(home) {
            let vars = plugin.text_vars(workspace);
            let mut found: Vec<Skill> = Vec::new();
            for dir in plugin.skill_dirs() {
                if dir.join("SKILL.md").is_file() {
                    found.extend(load(&dir));
                    continue;
                }
                let Ok(entries) = std::fs::read_dir(&dir) else {
                    continue;
                };
                found.extend(entries.flatten().filter_map(|entry| load(&entry.path())));
            }
            found.sort_by(|left, right| left.name.cmp(&right.name));
            for mut skill in found {
                skill.name = format!("{}:{}", plugin.name, skill.name);
                skill.vars = vars.clone();
                if skills.len() < MAX_SKILLS && !skills.iter().any(|known| known.name == skill.name)
                {
                    skills.push(skill);
                }
            }
        }
        Self { skills }
    }

    pub fn is_empty(&self) -> bool {
        self.skills.is_empty()
    }

    pub fn list(&self) -> &[Skill] {
        &self.skills
    }

    /// The prompt section listing the skills.
    pub fn index(&self) -> String {
        let mut text = String::from(
            "Skills: instructions for specific kinds of work. When the task matches a \
             skill's description, load it with the `skill` tool before you start, and \
             follow it.\n",
        );
        for skill in &self.skills {
            text.push_str(&format!("- {}: {}\n", skill.name, skill.description));
        }
        text
    }

    /// Answers a `skill` call: the skill's instructions, or one bundled file.
    pub fn answer(&self, arguments: &serde_json::Value) -> String {
        let Some(name) = arguments.get("name").and_then(serde_json::Value::as_str) else {
            return "invalid_arguments: `name` is required.\nRemedy: pass one of the listed \
                    skill names."
                .to_string();
        };
        let Some(skill) = self.skills.iter().find(|skill| skill.name == name) else {
            let names: Vec<&str> = self
                .skills
                .iter()
                .map(|skill| skill.name.as_str())
                .collect();
            return format!(
                "unknown_skill: `{name}` is not a skill here.\nRemedy: use one of: {}.",
                names.join(", ")
            );
        };
        match arguments.get("file").and_then(serde_json::Value::as_str) {
            None => instructions(skill),
            Some(file) => bundled_file(skill, file),
        }
    }
}

/// The `skill` tool's schema.
pub fn skill_schema() -> ToolSchema {
    ToolSchema {
        name: SKILL_TOOL.to_string(),
        description: "Load a skill's instructions by name, or one file bundled with it \
                      (`file`, a path relative to the skill folder)."
            .to_string(),
        parameters: json!({
            "type": "object",
            "properties": {
                "name": {"type": "string", "description": "The skill's name, as listed."},
                "file": {"type": "string", "description": "Optional file inside the skill folder."}
            },
            "required": ["name"],
            "additionalProperties": false
        }),
    }
}

/// Reads `dir/SKILL.md`; `None` when it is missing or has no name and
/// description.
fn load(dir: &Path) -> Option<Skill> {
    let text = std::fs::read_to_string(dir.join("SKILL.md")).ok()?;
    let (front, _) = split_front_matter(&text)?;
    let name = field(front, "name")?;
    let description = field(front, "description")?;
    let valid_name = !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    (valid_name && !description.is_empty()).then(|| Skill {
        name,
        description: one_line(&description, 300),
        dir: dir.to_path_buf(),
        vars: Vec::new(),
    })
}

/// Splits `---\nfront\n---\nbody`.
pub(crate) fn split_front_matter(text: &str) -> Option<(&str, &str)> {
    let text = text.trim_start_matches('\u{feff}');
    let rest = text
        .strip_prefix("---\r\n")
        .or_else(|| text.strip_prefix("---\n"))?;
    let end = rest
        .match_indices("\n---")
        .map(|(index, _)| index)
        .find(|index| {
            let after = &rest[index + 4..];
            after.is_empty() || after.starts_with('\n') || after.starts_with("\r\n")
        })?;
    let body = rest[end + 4..].trim_start_matches(['\r', '\n']);
    Some((&rest[..end], body))
}

/// A top-level `key: value` field, with YAML `>`/`|` blocks and indented
/// continuation lines folded into one string.
pub(crate) fn field(front: &str, key: &str) -> Option<String> {
    let mut lines = front.lines().peekable();
    while let Some(line) = lines.next() {
        let Some(value) = line
            .strip_prefix(key)
            .and_then(|rest| rest.strip_prefix(':'))
        else {
            continue;
        };
        let mut value = value.trim().to_string();
        if matches!(value.as_str(), ">" | "|" | ">-" | "|-" | "") {
            value.clear();
        }
        while let Some(next) = lines.peek() {
            if next.starts_with(' ') || next.starts_with('\t') {
                if !value.is_empty() {
                    value.push(' ');
                }
                value.push_str(next.trim());
                lines.next();
            } else {
                break;
            }
        }
        let value = value.trim();
        let unquoted = value
            .strip_prefix('"')
            .and_then(|inner| inner.strip_suffix('"'))
            .or_else(|| {
                value
                    .strip_prefix('\'')
                    .and_then(|inner| inner.strip_suffix('\''))
            })
            .unwrap_or(value);
        return Some(unquoted.to_string());
    }
    None
}

fn one_line(text: &str, limit: usize) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() > limit {
        let cut: String = text.chars().take(limit).collect();
        format!("{cut}...")
    } else {
        text
    }
}

fn instructions(skill: &Skill) -> String {
    let text = match std::fs::read_to_string(skill.dir.join("SKILL.md")) {
        Ok(text) => text,
        Err(err) => return format!("skill_unreadable: {err}"),
    };
    let body = split_front_matter(&text).map_or(text.as_str(), |(_, body)| body);
    let mut files: Vec<String> = Vec::new();
    collect_files(&skill.dir, &skill.dir, &mut files, 0);
    files.retain(|file| file != "SKILL.md");
    files.sort();
    let body = crate::plugins::expand(body.trim(), &skill.vars);
    let mut answer = format!("# Skill: {}\n\n{}", skill.name, body);
    if !files.is_empty() {
        answer.push_str(&format!(
            "\n\nFiles bundled with this skill (load one with `skill` and `file`): {}",
            files.join(", ")
        ));
    }
    answer
}

fn collect_files(root: &Path, dir: &Path, files: &mut Vec<String>, depth: usize) {
    if depth > 3 || files.len() >= 100 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_files(root, &path, files, depth + 1);
        } else if let Ok(relative) = path.strip_prefix(root) {
            files.push(relative.to_string_lossy().replace('\\', "/"));
        }
    }
}

fn bundled_file(skill: &Skill, file: &str) -> String {
    let relative = Path::new(file);
    let escapes = relative.is_absolute()
        || relative.components().any(|component| {
            matches!(
                component,
                std::path::Component::ParentDir | std::path::Component::Prefix(_)
            )
        });
    if escapes {
        return format!(
            "invalid_arguments: `{file}` is outside the skill folder.\nRemedy: pass a path \
             relative to the skill folder, as listed."
        );
    }
    let path = skill.dir.join(relative);
    // Links could still point outside: compare canonical paths.
    let inside = match (dunce_canonical(&path), dunce_canonical(&skill.dir)) {
        (Some(path), Some(dir)) => path.starts_with(dir),
        _ => false,
    };
    if !inside {
        return format!(
            "not_found: `{file}` is not a file in skill `{}`.",
            skill.name
        );
    }
    match std::fs::metadata(&path) {
        Ok(meta) if meta.len() > MAX_FILE_BYTES => {
            format!("too_large: `{file}` is over {MAX_FILE_BYTES} bytes.")
        }
        Ok(_) => std::fs::read_to_string(&path)
            .unwrap_or_else(|err| format!("unreadable: `{file}` ({err}).")),
        Err(_) => format!(
            "not_found: `{file}` is not a file in skill `{}`.",
            skill.name
        ),
    }
}

fn dunce_canonical(path: &Path) -> Option<PathBuf> {
    let canonical = std::fs::canonicalize(path).ok()?;
    let text = canonical.to_string_lossy();
    Some(match text.strip_prefix(r"\\?\") {
        Some(stripped) if !stripped.starts_with("UNC") => PathBuf::from(stripped),
        _ => canonical,
    })
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn write_skill(root: &Path, dir: &str, name: &str, text: &str) {
        let folder = root.join(dir).join(name);
        std::fs::create_dir_all(&folder).expect("mkdir");
        std::fs::write(folder.join("SKILL.md"), text).expect("write");
    }

    #[test]
    fn front_matter_fields_are_read_with_folded_blocks() {
        let text = "---\nname: pdf-tools\ndescription: >\n  Fill and merge PDF\n  forms.\nlicense: MIT\n---\n# Body\nStep one.\n";
        let (front, body) = split_front_matter(text).expect("front matter");
        assert_eq!(field(front, "name").as_deref(), Some("pdf-tools"));
        assert_eq!(
            field(front, "description").as_deref(),
            Some("Fill and merge PDF forms.")
        );
        assert_eq!(body, "# Body\nStep one.\n");
    }

    #[test]
    fn workspace_skills_win_and_invalid_ones_are_skipped() {
        let workspace = tempfile::tempdir().expect("workspace");
        let home = tempfile::tempdir().expect("home");
        write_skill(
            workspace.path(),
            ".agents/skills",
            "style",
            "---\nname: style\ndescription: Workspace style\n---\nUse tabs.",
        );
        write_skill(
            home.path(),
            ".claude/skills",
            "style",
            "---\nname: style\ndescription: Home style\n---\nUse spaces.",
        );
        write_skill(
            home.path(),
            ".claude/skills",
            "deploy",
            "---\nname: deploy\ndescription: \"Ship it\"\n---\nRun deploy.",
        );
        write_skill(
            workspace.path(),
            ".claude/skills",
            "broken",
            "no front matter here",
        );
        let skills = Skills::discover(workspace.path(), Some(home.path()));
        let listed: Vec<(&str, &str)> = skills
            .list()
            .iter()
            .map(|skill| (skill.name.as_str(), skill.description.as_str()))
            .collect();
        assert_eq!(
            listed,
            vec![("style", "Workspace style"), ("deploy", "Ship it")]
        );
        assert!(skills.index().contains("- deploy: Ship it"));
    }

    #[test]
    fn the_tool_returns_the_body_and_bundled_files_but_nothing_outside() {
        let workspace = tempfile::tempdir().expect("workspace");
        write_skill(
            workspace.path(),
            ".ramharness/skills",
            "report",
            "---\nname: report\ndescription: Write reports\n---\nUse the template.",
        );
        let folder = workspace.path().join(".ramharness/skills/report");
        std::fs::write(folder.join("template.md"), "# Title").expect("template");
        std::fs::write(workspace.path().join("secret.txt"), "no").expect("secret");
        let skills = Skills::discover(workspace.path(), None);

        let body = skills.answer(&json!({"name": "report"}));
        assert!(
            body.starts_with("# Skill: report\n\nUse the template."),
            "{body}"
        );
        assert!(body.contains("template.md"), "{body}");
        assert_eq!(
            skills.answer(&json!({"name": "report", "file": "template.md"})),
            "# Title"
        );
        for escape in [
            "../../../secret.txt",
            "../..",
            "/etc/passwd",
            "C:/Windows/win.ini",
        ] {
            let answer = skills.answer(&json!({"name": "report", "file": escape}));
            assert!(
                answer.starts_with("invalid_arguments") || answer.starts_with("not_found"),
                "{escape}: {answer}"
            );
        }
        assert!(
            skills
                .answer(&json!({"name": "nope"}))
                .starts_with("unknown_skill")
        );
    }
}
