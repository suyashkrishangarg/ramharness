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
//!
//! A skill with `disable-model-invocation: true` is for people: the model does
//! not see it and cannot load it, and `/name words` puts its text in the
//! prompt. `name` defaults to the folder's name.
//!
//! Built-in skills come last: `docx`, `xlsx`, `pptx` and `pdf` make and read
//! documents with Python's standard library (Cowork's document skills). They
//! ship inside the binary and are written to `~/.ramharness/builtin-skills`
//! when missing or out of date; a skill of the same name replaces one.
//! `RAMHARNESS_NO_BUILTIN_SKILLS=1` turns them off.

use std::path::Path;
use std::path::PathBuf;

use serde_json::json;

use crate::model::ToolSchema;

/// The tool that loads a skill.
pub const SKILL_TOOL: &str = "skill";

/// Folders searched under the workspace and the home folder, in order.
const SKILL_DIRS: &[&str] = &[".ramharness/skills", ".claude/skills", ".agents/skills"];

/// Where the words after `/name` go in a skill's text.
const ARGUMENTS: &str = "$ARGUMENTS";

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
    /// Where it was found: `workspace`, `home`, `plugin` or `builtin`.
    pub source: &'static str,
    /// Only a person may start it (`disable-model-invocation`).
    pub user_only: bool,
    /// It runs in a subagent (`context: fork`), of this type if one is named.
    pub fork: Option<Option<String>>,
}

/// A skill's `` !`command` `` lines, run when the skill is loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillShell {
    pub name: String,
    pub source: &'static str,
    pub commands: Vec<String>,
    /// False for a workspace skill in a workspace that is not trusted.
    pub allowed: bool,
}

/// The skills a session can load.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Skills {
    skills: Vec<Skill>,
    /// Whether a workspace skill's `` !`command` `` lines may run.
    workspace_trusted: bool,
}

impl Skills {
    /// Finds skills under `workspace`, then under `home`.
    pub fn discover(workspace: &Path, home: Option<&Path>) -> Self {
        let mut skills: Vec<Skill> = Vec::new();
        let roots =
            std::iter::once((workspace, "workspace")).chain(home.map(|home| (home, "home")));
        for (root, source) in roots {
            for dir in SKILL_DIRS {
                let Ok(entries) = std::fs::read_dir(root.join(dir)) else {
                    continue;
                };
                let mut found: Vec<Skill> = entries
                    .flatten()
                    .filter_map(|entry| load(&entry.path()))
                    .map(|skill| Skill { source, ..skill })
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
                skill.source = "plugin";
                if skills.len() < MAX_SKILLS && !skills.iter().any(|known| known.name == skill.name)
                {
                    skills.push(skill);
                }
            }
        }
        if let Some(home) = home
            && std::env::var_os(NO_BUILTIN_ENV).is_none()
        {
            for skill in builtin(home) {
                if skills.len() < MAX_SKILLS && !skills.iter().any(|known| known.name == skill.name)
                {
                    skills.push(skill);
                }
            }
        }
        Self {
            skills,
            workspace_trusted: false,
        }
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
        let listed: Vec<&Skill> = self
            .skills
            .iter()
            .filter(|skill| !skill.user_only)
            .collect();
        let lengths: Vec<usize> = (listed.iter())
            .map(|skill| skill.description.chars().count())
            .collect();
        let limit = room_for_each(&lengths);
        for skill in listed {
            let description = one_line(&skill.description, limit);
            text.push_str(&format!("- {}: {description}\n", skill.name));
        }
        text
    }

    /// Lets a trusted workspace's skills run their `` !`command` `` lines.
    pub fn with_workspace_trust(mut self, trusted: bool) -> Self {
        self.workspace_trusted = trusted;
        self
    }

    /// The `` !`command` `` lines of the skill a `skill` call loads (not
    /// for a bundled file); `None` when it has none.
    pub fn shell(&self, arguments: &serde_json::Value) -> Option<SkillShell> {
        if arguments.get("file").is_some() {
            return None;
        }
        let name = arguments.get("name").and_then(serde_json::Value::as_str)?;
        let skill = (self.skills.iter()).find(|skill| skill.name == name && !skill.user_only)?;
        let text = std::fs::read_to_string(skill.dir.join("SKILL.md")).ok()?;
        let body = split_front_matter(&text).map_or(text.as_str(), |(_, body)| body);
        let body = crate::plugins::expand(body, &skill.vars);
        let commands = crate::commands::shell_commands(&body);
        (!commands.is_empty()).then(|| SkillShell {
            name: skill.name.clone(),
            source: skill.source,
            commands,
            allowed: skill.source != "workspace" || self.workspace_trusted,
        })
    }

    /// What `/name words` means when `name` is a skill: its instructions, with
    /// the words in place of `$ARGUMENTS` or after them.
    pub fn expansion(&self, prompt: &str) -> Option<crate::commands::Expansion> {
        let rest = prompt.trim_start().strip_prefix('/')?;
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let (name, args) = rest.split_at(end);
        let skill = self.skills.iter().find(|skill| skill.name == name)?;
        let args = args.trim();
        let text = instructions(skill);
        let shell = crate::commands::shell_commands(&text);
        let prompt = format!("Follow this skill.\n\n{}", filled(&text, args));
        Some(crate::commands::Expansion {
            name: name.to_string(),
            args: args.to_string(),
            source: "skill",
            prompt,
            shell,
            from_workspace: skill.source == "workspace",
        })
    }

    /// The arguments of the `task` call that a `skill` call for a forked
    /// skill stands for; `None` for any other call.
    pub fn forked(&self, arguments: &serde_json::Value) -> Option<serde_json::Value> {
        let text = |key: &str| arguments.get(key).and_then(serde_json::Value::as_str);
        if text("file").is_some() {
            return None;
        }
        let name = text("name")?;
        let skill = (self.skills.iter()).find(|skill| skill.name == name && !skill.user_only)?;
        let agent = skill.fork.as_ref()?;
        let mut task = json!({
            "description": skill.name,
            "prompt": filled(&instructions(skill), text("args").unwrap_or_default().trim()),
        });
        if let Some(agent) = agent {
            task["subagent_type"] = json!(agent);
        }
        Some(task)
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
                .filter(|skill| !skill.user_only)
                .map(|skill| skill.name.as_str())
                .collect();
            return format!(
                "unknown_skill: `{name}` is not a skill here.\nRemedy: use one of: {}.",
                names.join(", ")
            );
        };
        let file = arguments.get("file").and_then(serde_json::Value::as_str);
        if skill.user_only && file.is_none_or(|file| file.to_lowercase().contains("skill.md")) {
            return format!(
                "user_only: only the user may start `{name}`.\nRemedy: ask them to type \
                 `/{name}`, and do not do its steps another way."
            );
        }
        match file {
            None => {
                let args = arguments.get("args").and_then(serde_json::Value::as_str);
                filled(&instructions(skill), args.unwrap_or_default().trim())
            }
            Some(file) => bundled_file(skill, file),
        }
    }
}

/// The folders outside the workspace that hold skills: the home skill
/// folders, the built-in skills and plugin skills. Commands may read them,
/// so a skill's scripts run where they are.
pub fn home_skill_roots(home: Option<&Path>) -> Vec<PathBuf> {
    let Some(home) = home else {
        return Vec::new();
    };
    let mut roots: Vec<PathBuf> = SKILL_DIRS.iter().map(|dir| home.join(dir)).collect();
    if std::env::var_os(NO_BUILTIN_ENV).is_none() {
        // Written now if missing, so the folder exists to be granted.
        builtin(home);
        roots.push(home.join(".ramharness").join("builtin-skills"));
    }
    for plugin in crate::plugins::discover(Some(home)) {
        roots.extend(plugin.skill_dirs());
    }
    roots.retain(|root| root.is_dir());
    roots.dedup();
    roots
}

/// Set to turn the built-in skills off.
pub const NO_BUILTIN_ENV: &str = "RAMHARNESS_NO_BUILTIN_SKILLS";

/// The built-in skills' files, by skill: (path in the skill folder, text).
type BuiltinSkill = (&'static str, &'static [(&'static str, &'static str)]);

const BUILTIN: &[BuiltinSkill] = &[
    (
        "docx",
        &[
            ("SKILL.md", include_str!("../builtin-skills/docx/SKILL.md")),
            (
                "make_docx.py",
                include_str!("../builtin-skills/docx/make_docx.py"),
            ),
            (
                "edit_docx.py",
                include_str!("../builtin-skills/docx/edit_docx.py"),
            ),
        ],
    ),
    (
        "xlsx",
        &[
            ("SKILL.md", include_str!("../builtin-skills/xlsx/SKILL.md")),
            (
                "make_xlsx.py",
                include_str!("../builtin-skills/xlsx/make_xlsx.py"),
            ),
        ],
    ),
    (
        "pptx",
        &[
            ("SKILL.md", include_str!("../builtin-skills/pptx/SKILL.md")),
            (
                "make_pptx.py",
                include_str!("../builtin-skills/pptx/make_pptx.py"),
            ),
            (
                "change_pptx.py",
                include_str!("../builtin-skills/pptx/change_pptx.py"),
            ),
        ],
    ),
    (
        "pdf",
        &[
            ("SKILL.md", include_str!("../builtin-skills/pdf/SKILL.md")),
            (
                "make_pdf.py",
                include_str!("../builtin-skills/pdf/make_pdf.py"),
            ),
            (
                "pdf_tool.py",
                include_str!("../builtin-skills/pdf/pdf_tool.py"),
            ),
        ],
    ),
];

/// Writes the built-in skills under `home` when missing or changed, and
/// loads them. A skill that cannot be written is left out.
fn builtin(home: &Path) -> Vec<Skill> {
    let base = home.join(".ramharness").join("builtin-skills");
    let mut found = Vec::new();
    for (name, files) in BUILTIN {
        let dir = base.join(name);
        let stamp = files
            .iter()
            .fold(0xcbf2_9ce4_8422_2325_u64, |hash, (path, text)| {
                path.bytes().chain(text.bytes()).fold(hash, |hash, byte| {
                    (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
                })
            });
        let stamp = format!("{stamp:016x}");
        let stamp_file = dir.join(".stamp");
        if std::fs::read_to_string(&stamp_file).ok().as_deref() != Some(stamp.as_str()) {
            let written = std::fs::create_dir_all(&dir).and_then(|()| {
                for (path, text) in *files {
                    std::fs::write(dir.join(path), text)?;
                }
                std::fs::write(&stamp_file, &stamp)
            });
            if let Err(err) = written {
                ram_events::notice!(
                    "built-in skill {name} not written to {}: {err}",
                    dir.display()
                );
                continue;
            }
        }
        found.extend(load(&dir));
    }
    found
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
                "file": {"type": "string", "description": "Optional file inside the skill folder."},
                "args": {"type": "string", "description": "What the skill is asked to do, if its text does not say it all."}
            },
            "required": ["name"],
            "additionalProperties": false
        }),
    }
}

/// Characters of description the prompt may hold for all skills together:
/// about 1,500 tokens in every call.
const LIST_ROOM: usize = 6_000;
/// What a skill's description keeps however many skills there are.
const LEAST_ROOM: usize = 300;
/// The longest description the skills format allows.
const MOST_ROOM: usize = 1_024;

/// The longest description every skill may have so that the list fits
/// [`LIST_ROOM`]. A few skills keep the end of a long one, which often says
/// when to use the skill; many skills share the room.
fn room_for_each(lengths: &[usize]) -> usize {
    let fits = |limit: usize| {
        lengths
            .iter()
            .map(|length| (*length).min(limit))
            .sum::<usize>()
            <= LIST_ROOM
    };
    (LEAST_ROOM..=MOST_ROOM)
        .rev()
        .find(|limit| fits(*limit))
        .unwrap_or(LEAST_ROOM)
}

/// The first line of words in a skill's text, for one that has no
/// description.
fn first_words(body: &str) -> Option<String> {
    body.lines()
        .map(str::trim)
        .find(|line| line.starts_with(|c: char| c.is_alphanumeric()))
        .map(str::to_string)
}

/// Reads `dir/SKILL.md`; `None` when it is missing or says nothing.
fn load(dir: &Path) -> Option<Skill> {
    let text = std::fs::read_to_string(dir.join("SKILL.md")).ok()?;
    let (front, body) = split_front_matter(&text).unwrap_or(("", &text));
    let name = field(front, "name").or_else(|| Some(dir.file_name()?.to_str()?.to_string()))?;
    let description = field(front, "description")
        .filter(|text| !text.is_empty())
        .or_else(|| first_words(body))?;
    let valid_name = !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    valid_name.then(|| Skill {
        name,
        description: one_line(&description, MOST_ROOM),
        dir: dir.to_path_buf(),
        vars: Vec::new(),
        source: "builtin",
        fork: (field(front, "context").as_deref() == Some("fork"))
            .then(|| field(front, "agent").filter(|agent| !agent.is_empty())),
        user_only: field(front, "disable-model-invocation").is_some_and(|value| {
            matches!(
                value.to_ascii_lowercase().as_str(),
                "true" | "yes" | "on" | "1"
            )
        }),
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

/// The instructions with what was asked in place of `$ARGUMENTS`, or after
/// them.
fn filled(text: &str, args: &str) -> String {
    let mut filled = text.replace(ARGUMENTS, args);
    if !args.is_empty() && !text.contains(ARGUMENTS) {
        filled.push_str("\n\nWhat the user asked for: ");
        filled.push_str(args);
    }
    filled
}

fn instructions(skill: &Skill) -> String {
    let text = match std::fs::read_to_string(skill.dir.join("SKILL.md")) {
        Ok(text) => text,
        Err(err) => return format!("skill_unreadable: {err}"),
    };
    let body = split_front_matter(&text).map_or(text.as_str(), |(_, body)| body);
    let mut files: Vec<String> = Vec::new();
    collect_files(&skill.dir, &skill.dir, &mut files, 0);
    files.retain(|file| file != "SKILL.md" && !file.starts_with('.'));
    files.sort();
    let body = crate::plugins::expand(body.trim(), &skill.vars);
    let mut answer = format!(
        "# Skill: {}\nFolder: {}\n\n{}",
        skill.name,
        dunce_canonical(&skill.dir)
            .unwrap_or_else(|| skill.dir.clone())
            .display(),
        body
    );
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
            "---\nname: not a name\ndescription: Broken\n---\nNothing.",
        );
        let skills = Skills::discover(workspace.path(), Some(home.path()));
        let asked = skills.expansion("/deploy to staging").expect("a skill");
        assert!(
            asked
                .prompt
                .starts_with("Follow this skill.\n\n# Skill: deploy\n")
                && asked
                    .prompt
                    .ends_with("Run deploy.\n\nWhat the user asked for: to staging"),
            "{}",
            asked.prompt
        );
        assert!(!asked.from_workspace);
        assert_eq!(skills.expansion("/usr/bin"), None);
        assert_eq!(skills.expansion("deploy it"), None);
        let listed: Vec<(&str, &str)> = skills
            .list()
            .iter()
            .map(|skill| (skill.name.as_str(), skill.description.as_str()))
            .filter(|(name, _)| !BUILTIN.iter().any(|(builtin, _)| builtin == name))
            .collect();
        assert_eq!(
            listed,
            vec![("style", "Workspace style"), ("deploy", "Ship it")]
        );
        assert!(skills.index().contains("- deploy: Ship it"));
    }

    #[test]
    fn a_skill_for_people_is_hidden_from_the_model_and_runs_when_typed() {
        let workspace = tempfile::tempdir().expect("workspace");
        write_skill(
            workspace.path(),
            ".claude/skills",
            "release",
            "---\ndescription: Ship it\ndisable-model-invocation: true\n---\n\
             Release $ARGUMENTS now. State: !`git status`",
        );
        let skills = Skills::discover(workspace.path(), None);
        assert_eq!(skills.list()[0].name, "release");
        assert!(!skills.index().contains("release"));
        for arguments in [
            json!({"name": "release"}),
            json!({"name": "release", "file": "SKILL.md"}),
        ] {
            assert!(skills.answer(&arguments).starts_with("user_only"));
            assert_eq!(skills.shell(&arguments), None);
        }
        assert!(!skills.answer(&json!({"name": "nope"})).contains("release"));

        let typed = skills.expansion("/release v2").expect("a skill");
        assert!(typed.prompt.contains("Release v2 now."), "{}", typed.prompt);
        assert_eq!(typed.shell, vec!["git status"]);
        assert!(typed.from_workspace);
    }

    #[test]
    fn a_forked_skill_becomes_a_subagent_task_with_its_arguments() {
        let workspace = tempfile::tempdir().expect("workspace");
        for (name, front, body) in [
            (
                "look",
                "context: fork\nagent: explore",
                "Look into $ARGUMENTS.",
            ),
            ("plain", "license: MIT", "Count the words."),
        ] {
            let text = format!("---\ndescription: d\n{front}\n---\n{body}");
            write_skill(workspace.path(), ".ramharness/skills", name, &text);
        }
        let skills = Skills::discover(workspace.path(), None);
        let task = skills
            .forked(&json!({"name": "look", "args": "the parser"}))
            .expect("a task");
        assert_eq!(task["subagent_type"], "explore");
        let prompt = task["prompt"].as_str().expect("prompt");
        assert!(prompt.contains("Look into the parser."), "{prompt}");
        assert_eq!(skills.forked(&json!({"name": "plain"})), None);
        assert_eq!(
            skills.forked(&json!({"name": "look", "file": "a.md"})),
            None
        );
        let loaded = skills.answer(&json!({"name": "plain", "args": "of a.txt"}));
        assert!(
            loaded.ends_with("What the user asked for: of a.txt"),
            "{loaded}"
        );
    }

    #[test]
    fn a_long_description_is_kept_while_there_is_room() {
        assert_eq!(room_for_each(&[]), MOST_ROOM);
        assert_eq!(room_for_each(&[900; 6]), MOST_ROOM);
        assert_eq!(room_for_each(&[900; 10]), 600);
        assert_eq!(room_for_each(&[900; 40]), LEAST_ROOM);
        // Short ones leave their room to the long ones.
        assert_eq!(
            room_for_each(&[100, 100, 100, 100, 1000, 1000, 1000, 1000, 1000, 1000]),
            933
        );
    }

    #[test]
    fn a_skill_without_a_description_is_listed_by_its_first_words() {
        let workspace = tempfile::tempdir().expect("workspace");
        for (name, text) in [
            ("plain", "# Plain\n\nCheck the links.\nThen more."),
            ("named", "---\nname: named\n---\n## Steps\nCount the words."),
            ("empty", "---\nname: empty\n---\n"),
        ] {
            write_skill(workspace.path(), ".ramharness/skills", name, text);
        }
        let index = Skills::discover(workspace.path(), None).index();
        assert!(index.contains("- plain: Check the links.\n"), "{index}");
        assert!(index.contains("- named: Count the words.\n"), "{index}");
        assert!(!index.contains("empty"), "{index}");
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
            body.starts_with("# Skill: report\nFolder: ")
                && body.contains("report\n\nUse the template."),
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

    #[test]
    fn builtin_document_skills_are_written_to_home_and_yield_to_a_skill_of_the_same_name() {
        let workspace = tempfile::tempdir().expect("workspace");
        let home = tempfile::tempdir().expect("home");
        let skills = Skills::discover(workspace.path(), Some(home.path()));
        let names: Vec<&str> = skills.list().iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, vec!["docx", "xlsx", "pptx", "pdf"]);
        let script = home
            .path()
            .join(".ramharness/builtin-skills/docx/make_docx.py");
        assert!(script.is_file());
        let answer = skills.answer(&json!({"name": "xlsx"}));
        assert!(answer.contains("make_xlsx.py"), "{answer}");
        assert!(!answer.contains(".stamp"), "{answer}");
        let file = skills.answer(&json!({"name": "pdf", "file": "make_pdf.py"}));
        assert!(file.starts_with("#!/usr/bin/env python3"), "{file}");

        // A changed copy is put back; an unchanged one is left alone.
        std::fs::write(&script, "broken").expect("write");
        Skills::discover(workspace.path(), Some(home.path()));
        assert_eq!(
            std::fs::read_to_string(&script).expect("read"),
            "broken",
            "the stamp still matches, so the copy is trusted"
        );
        std::fs::write(
            home.path().join(".ramharness/builtin-skills/docx/.stamp"),
            "old",
        )
        .expect("write");
        Skills::discover(workspace.path(), Some(home.path()));
        assert!(
            std::fs::read_to_string(&script)
                .expect("read")
                .contains("def main")
        );

        write_skill(
            workspace.path(),
            ".claude/skills",
            "docx",
            "---\nname: docx\ndescription: my own docx skill\n---\nMine.\n",
        );
        let skills = Skills::discover(workspace.path(), Some(home.path()));
        let roots = home_skill_roots(Some(home.path()));
        assert_eq!(
            roots,
            vec![home.path().join(".ramharness").join("builtin-skills")],
            "only folders that exist are granted"
        );
        assert!(home_skill_roots(None).is_empty());
        let docx: Vec<&Skill> = skills.list().iter().filter(|s| s.name == "docx").collect();
        assert_eq!(docx.len(), 1);
        assert_eq!(docx[0].description, "my own docx skill");
    }
}
