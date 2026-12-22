//! Plugins in Claude Code's format: one folder bundling skills, commands,
//! agents, hooks and MCP servers.
//!
//! ```text
//! my-plugin/
//!   .claude-plugin/plugin.json   {"name": "my-plugin", ...}   (optional)
//!   skills/<skill>/SKILL.md
//!   commands/*.md
//!   agents/*.md
//!   hooks/hooks.json             {"hooks": {"PostToolUse": [...]}}
//!   .mcp.json                    {"mcpServers": {...}} or a bare server map
//! ```
//!
//! Where plugins come from, all chosen by the user, never by a workspace:
//! - `--plugin-dir DIR` ([`set_plugin_dirs`]), origin `inline`;
//! - each folder in `~/.ramharness/plugins/`, origin `local`;
//! - Claude Code's marketplace installs enabled in `~/.claude/settings.json`
//!   (`"enabledPlugins": {"name@marketplace": true}`), read from
//!   `~/.claude/plugins/cache/<marketplace>/<name>/<version>/`, the newest
//!   version folder.
//!
//! A plugin named in `enabledPlugins` as `false` (`name@local`,
//! `name@inline` or `name@marketplace`) is not loaded.
//!
//! Every component is named under the plugin: skill `deploy:check`, command
//! `/deploy:status`, agent `deploy:reviewer`, MCP server
//! `plugin_deploy_api` (tools `mcp__plugin_deploy_api__*`, as Claude Code
//! names them). Manifest paths must start with `./` and stay inside the
//! plugin. `skills` adds to `skills/`; `commands` and `agents` replace their
//! folder; `hooks` and `mcpServers` merge with their files.
//! `${CLAUDE_PLUGIN_ROOT}`, `${CLAUDE_PLUGIN_DATA}` and
//! `${CLAUDE_PROJECT_DIR}` are expanded in hook commands, MCP server
//! configs and skill, command and agent text; hook processes also get them
//! as environment variables. Themes are not loaded; monitors are run by
//! [`crate::monitors`].
//!
//! `userConfig` in the manifest declares options the user sets. Values come
//! from `pluginConfigs["name@origin"].options` in `~/.claude/settings.json`
//! and then `~/.ramharness/settings.json` (the later file wins), else the
//! option's `default`. `${user_config.KEY}` is expanded in MCP and LSP
//! configs, and in skill, command, agent and output-style text, where a
//! `sensitive` value shows as a placeholder instead. Hook processes get
//! every option as `CLAUDE_PLUGIN_OPTION_<KEY>` (upper-cased). A `required`
//! option with no value, or a value of the wrong type, skips the plugin
//! with a note.

use std::path::Path;
use std::path::PathBuf;
use std::sync::OnceLock;

use serde_json::Value;

/// The manifest, inside the plugin folder.
const MANIFEST: &str = ".claude-plugin/plugin.json";

/// A manifest larger than this is refused.
const MAX_MANIFEST_BYTES: u64 = 256 * 1024;

/// Folders given with `--plugin-dir`.
static PLUGIN_DIRS: OnceLock<Vec<PathBuf>> = OnceLock::new();

/// Records the `--plugin-dir` folders for this process; the first call wins.
pub fn set_plugin_dirs(dirs: Vec<PathBuf>) {
    let _ = PLUGIN_DIRS.set(dirs);
}

/// One loaded plugin.
#[derive(Debug, Clone, PartialEq)]
pub struct Plugin {
    pub name: String,
    pub version: Option<String>,
    pub description: String,
    /// `inline`, `local` or the marketplace name.
    pub origin: String,
    pub root: PathBuf,
    /// `${CLAUDE_PLUGIN_DATA}`: kept across updates.
    pub data: PathBuf,
    /// `userConfig` options that have a value, in manifest order.
    pub options: Vec<UserOption>,
    manifest: Value,
}

/// One `userConfig` option with its value.
#[derive(Debug, Clone, PartialEq)]
pub struct UserOption {
    pub key: String,
    /// The value as text: numbers and booleans written out, lists joined
    /// with commas.
    pub value: String,
    pub sensitive: bool,
}

/// A command a plugin defines in its manifest's `commands` map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandSource {
    /// A folder of `.md` files.
    Dir(PathBuf),
    /// One file, named by the map key or else by the file name.
    File { name: Option<String>, path: PathBuf },
    /// Text in the manifest.
    Inline {
        name: String,
        description: String,
        content: String,
    },
}

/// The plugins this user has, with notes on those skipped.
pub fn discover(home: Option<&Path>) -> Vec<Plugin> {
    discover_with_notes(home).0
}

/// [`discover`], with a note for each plugin skipped and why.
pub fn discover_with_notes(home: Option<&Path>) -> (Vec<Plugin>, Vec<String>) {
    let (plugins, notes) = discover_all(home);
    let on = plugins.into_iter().filter(|(_, on)| *on);
    (on.map(|(plugin, _)| plugin).collect(), notes)
}

/// Every plugin found and whether it is on, with a note for each skipped.
pub fn discover_all(home: Option<&Path>) -> (Vec<(Plugin, bool)>, Vec<String>) {
    let mut candidates: Vec<(PathBuf, String)> = PLUGIN_DIRS
        .get()
        .into_iter()
        .flatten()
        .map(|dir| (dir.clone(), "inline".to_string()))
        .collect();
    let mut enabled = serde_json::Map::new();
    if let Some(home) = home {
        if let Ok(entries) = std::fs::read_dir(home.join(".ramharness").join("plugins")) {
            let mut dirs: Vec<PathBuf> = entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.is_dir())
                .collect();
            dirs.sort();
            candidates.extend(dirs.into_iter().map(|dir| (dir, "local".to_string())));
        }
        for file in [
            home.join(".claude").join("settings.json"),
            home.join(".ramharness").join("settings.json"),
        ] {
            if let Some(map) = std::fs::read_to_string(&file)
                .ok()
                .and_then(|text| serde_json::from_str::<Value>(&text).ok())
                .and_then(|settings| settings.get("enabledPlugins").cloned())
                .and_then(|value| value.as_object().cloned())
            {
                enabled.extend(map);
            }
        }
        let cache = home.join(".claude").join("plugins").join("cache");
        for (id, on) in &enabled {
            if on.as_bool() != Some(true) {
                continue;
            }
            let Some((name, marketplace)) = id.split_once('@') else {
                continue;
            };
            if ["inline", "local"].contains(&marketplace)
                || !safe_part(name)
                || !safe_part(marketplace)
            {
                continue;
            }
            if let Some(dir) = newest_version(&cache.join(marketplace).join(name)) {
                candidates.push((dir, marketplace.to_string()));
            }
        }
    }
    let mut plugins: Vec<(Plugin, bool)> = Vec::new();
    let mut notes = Vec::new();
    for (root, origin) in candidates {
        match Plugin::load(&root, &origin, home) {
            Ok(plugin) => {
                let id = format!("{}@{}", plugin.name, plugin.origin);
                let on = enabled.get(&id).and_then(Value::as_bool) != Some(false);
                if on
                    && plugins
                        .iter()
                        .any(|(known, on)| *on && known.name == plugin.name)
                {
                    notes.push(format!(
                        "{}: a plugin named {} is already loaded",
                        root.display(),
                        plugin.name
                    ));
                    continue;
                }
                plugins.push((plugin, on));
            }
            Err(reason) => notes.push(format!("{}: {reason}", root.display())),
        }
    }
    (plugins, notes)
}

/// A name part safe to use as one path component.
fn safe_part(text: &str) -> bool {
    !text.is_empty()
        && text != "."
        && text != ".."
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// The most recently changed version folder under `dir`.
fn newest_version(dir: &Path) -> Option<PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .max_by_key(|entry| entry.metadata().and_then(|meta| meta.modified()).ok())
        .map(|entry| entry.path())
}

/// Claude Code's rule for plugin names: kebab-case, no `@`, `:`, spaces or
/// path separators.
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

impl Plugin {
    /// Reads the plugin in `root`. Without a manifest the folder name is its
    /// name.
    pub fn load(root: &Path, origin: &str, home: Option<&Path>) -> Result<Self, String> {
        // Not `\\?\` verbatim paths: `${CLAUDE_PLUGIN_ROOT}/x` must work
        // for every program a plugin starts.
        let root = dunce::canonicalize(root).map_err(|err| format!("not readable ({err})"))?;
        let manifest_path = root.join(MANIFEST);
        let manifest: Value = if manifest_path.is_file() {
            let size = std::fs::metadata(&manifest_path)
                .map(|meta| meta.len())
                .unwrap_or(0);
            if size > MAX_MANIFEST_BYTES {
                return Err("plugin.json is too large".to_string());
            }
            let text = std::fs::read_to_string(&manifest_path)
                .map_err(|err| format!("plugin.json: {err}"))?;
            serde_json::from_str(&text).map_err(|err| format!("plugin.json: {err}"))?
        } else {
            Value::Object(serde_json::Map::new())
        };
        let name = match manifest.get("name") {
            Some(Value::String(name)) => name.clone(),
            Some(_) => return Err("`name` must be a string".to_string()),
            None => root
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default()
                .to_string(),
        };
        if !valid_name(&name) {
            return Err(format!(
                "plugin name {name:?} must be lower-case letters, digits, `-` or `_`"
            ));
        }
        let data_id: String = format!("{name}-{origin}")
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '-'
                }
            })
            .collect();
        let data = home
            .map(|home| home.join(".ramharness").join("plugins-data").join(data_id))
            .unwrap_or_else(|| root.join(".data"));
        let options = user_options(&manifest, &format!("{name}@{origin}"), home)?;
        Ok(Self {
            version: manifest
                .get("version")
                .and_then(Value::as_str)
                .map(str::to_string),
            description: manifest
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            name,
            origin: origin.to_string(),
            root,
            data,
            options,
            manifest,
        })
    }

    /// `name@origin`, as `enabledPlugins` keys it.
    pub fn id(&self) -> String {
        format!("{}@{}", self.name, self.origin)
    }

    /// The variables plugin text and configs may use, and the values they
    /// stand for. The `${CLAUDE_PLUGIN_DATA}` folder is created here.
    /// Configs (MCP, LSP) get every option as `${user_config.KEY}`.
    pub fn vars(&self, project: &Path) -> Vec<(String, String)> {
        let mut vars = self.path_vars(project);
        vars.extend(
            self.options
                .iter()
                .map(|option| (format!("user_config.{}", option.key), option.value.clone())),
        );
        vars
    }

    /// The three path variables: all a monitor's command may use.
    pub fn path_vars(&self, project: &Path) -> Vec<(String, String)> {
        let _ = std::fs::create_dir_all(&self.data);
        vec![
            (
                "CLAUDE_PLUGIN_ROOT".to_string(),
                self.root.display().to_string(),
            ),
            (
                "CLAUDE_PLUGIN_DATA".to_string(),
                self.data.display().to_string(),
            ),
            (
                "CLAUDE_PROJECT_DIR".to_string(),
                project.display().to_string(),
            ),
        ]
    }

    /// [`Self::vars`] for text the model reads: a `sensitive` option shows
    /// as a placeholder.
    pub fn text_vars(&self, project: &Path) -> Vec<(String, String)> {
        let mut vars = self.path_vars(project);
        vars.extend(self.options.iter().map(|option| {
            let value = if option.sensitive {
                format!("[sensitive option {}]", option.key)
            } else {
                option.value.clone()
            };
            (format!("user_config.{}", option.key), value)
        }));
        vars
    }

    /// The variables for hook commands, which are also their environment:
    /// the paths and `CLAUDE_PLUGIN_OPTION_<KEY>` for every option.
    /// `${user_config.*}` is not expanded in a shell command.
    pub fn hook_vars(&self, project: &Path) -> Vec<(String, String)> {
        let mut vars = self.path_vars(project);
        vars.extend(self.options.iter().map(|option| {
            (
                format!("CLAUDE_PLUGIN_OPTION_{}", option.key.to_ascii_uppercase()),
                option.value.clone(),
            )
        }));
        vars
    }

    /// A manifest path: `./` first, inside the plugin, existing.
    fn path(&self, text: &str) -> Option<PathBuf> {
        let relative = text.strip_prefix("./").or((text == ".").then_some(""))?;
        let path = dunce::canonicalize(self.root.join(relative)).ok()?;
        path.starts_with(&self.root).then_some(path)
    }

    /// A manifest field holding one path or a list of them.
    fn paths(&self, key: &str) -> Option<Vec<PathBuf>> {
        let value = self.manifest.get(key)?;
        let texts: Vec<&str> = match value {
            Value::String(text) => vec![text.as_str()],
            Value::Array(items) => items.iter().filter_map(Value::as_str).collect(),
            _ => return None,
        };
        Some(
            texts
                .into_iter()
                .filter_map(|text| self.path(text))
                .collect(),
        )
    }

    /// Folders whose subfolders are skills, or which are a skill themselves
    /// (they hold `SKILL.md`). `skills` in the manifest adds to `skills/`; a
    /// plugin with only a root `SKILL.md` is one skill.
    pub fn skill_dirs(&self) -> Vec<PathBuf> {
        let mut dirs: Vec<PathBuf> = Vec::new();
        let default = self.root.join("skills");
        if default.is_dir() {
            dirs.push(default);
        }
        dirs.extend(self.paths("skills").unwrap_or_default());
        if dirs.is_empty() && self.root.join("SKILL.md").is_file() {
            dirs.push(self.root.clone());
        }
        dirs.dedup();
        dirs
    }

    /// The plugin's `bin/` folder, put on the shell tools' PATH.
    pub fn bin_dir(&self) -> Option<PathBuf> {
        let dir = self.root.join("bin");
        dir.is_dir().then_some(dir)
    }

    /// Output style files or folders: `output-styles/`, and what the
    /// manifest's `outputStyles` names.
    pub fn output_style_paths(&self) -> Vec<PathBuf> {
        let mut paths = Vec::new();
        let default = self.root.join("output-styles");
        if default.is_dir() {
            paths.push(default);
        }
        paths.extend(self.paths("outputStyles").unwrap_or_default());
        paths.dedup();
        paths
    }

    /// Where the plugin's commands come from: `commands/`, or what the
    /// manifest's `commands` names instead.
    pub fn command_sources(&self) -> Vec<CommandSource> {
        match self.manifest.get("commands") {
            Some(Value::Object(map)) => map
                .iter()
                .filter_map(|(name, entry)| {
                    let description = entry
                        .get("description")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    match (
                        entry.get("source").and_then(Value::as_str),
                        entry.get("content").and_then(Value::as_str),
                    ) {
                        (Some(source), None) => self.path(source).map(|path| CommandSource::File {
                            name: Some(name.clone()),
                            path,
                        }),
                        (None, Some(content)) => Some(CommandSource::Inline {
                            name: name.clone(),
                            description,
                            content: content.to_string(),
                        }),
                        _ => None,
                    }
                })
                .collect(),
            Some(_) => self
                .paths("commands")
                .unwrap_or_default()
                .into_iter()
                .map(|path| {
                    if path.is_dir() {
                        CommandSource::Dir(path)
                    } else {
                        CommandSource::File { name: None, path }
                    }
                })
                .collect(),
            None => {
                let dir = self.root.join("commands");
                if dir.is_dir() {
                    vec![CommandSource::Dir(dir)]
                } else {
                    Vec::new()
                }
            }
        }
    }

    /// The agent files: `agents/*.md`, or the manifest's `agents` instead.
    pub fn agent_files(&self) -> Vec<PathBuf> {
        let listed = match self.paths("agents") {
            Some(paths) => paths,
            None => vec![self.root.join("agents")],
        };
        let mut files = Vec::new();
        for path in listed {
            if path.is_dir() {
                let mut found: Vec<PathBuf> = std::fs::read_dir(&path)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|entry| entry.path())
                    .filter(|file| file.extension().is_some_and(|ext| ext == "md"))
                    .collect();
                found.sort();
                files.extend(found);
            } else if path.extension().is_some_and(|ext| ext == "md") {
                files.push(path);
            }
        }
        files
    }

    /// The hook tables (`{"PostToolUse": [...]}`): `hooks/hooks.json`
    /// (which wraps its table in `"hooks"`) and the manifest's `hooks`,
    /// inline or by path.
    pub fn hook_tables(&self) -> Vec<Value> {
        let mut tables = Vec::new();
        let read = |path: &Path| -> Option<Value> {
            let value: Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
            value.get("hooks").cloned()
        };
        if let Some(table) = read(&self.root.join("hooks").join("hooks.json")) {
            tables.push(table);
        }
        let entries: Vec<&Value> = match self.manifest.get("hooks") {
            Some(Value::Array(items)) => items.iter().collect(),
            Some(value) => vec![value],
            None => Vec::new(),
        };
        for entry in entries {
            match entry {
                Value::String(text) => {
                    if let Some(table) = self.path(text).as_deref().and_then(read) {
                        tables.push(table);
                    }
                }
                Value::Object(_) => tables.push(entry.clone()),
                _ => {}
            }
        }
        tables
    }

    /// The MCP server entries: `.mcp.json` and the manifest's `mcpServers`
    /// (inline, or by path), later names replacing earlier ones.
    pub fn mcp_servers(&self) -> serde_json::Map<String, Value> {
        let mut servers = serde_json::Map::new();
        let read = |path: &Path| -> Option<serde_json::Map<String, Value>> {
            let value: Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
            let map = value.get("mcpServers").unwrap_or(&value);
            map.as_object().cloned()
        };
        if let Some(map) = read(&self.root.join(".mcp.json")) {
            servers.extend(map);
        }
        let entries: Vec<&Value> = match self.manifest.get("mcpServers") {
            Some(Value::Array(items)) => items.iter().collect(),
            Some(value) => vec![value],
            None => Vec::new(),
        };
        for entry in entries {
            match entry {
                Value::String(text) => {
                    if let Some(map) = self.path(text).as_deref().and_then(read) {
                        servers.extend(map);
                    }
                }
                Value::Object(map) => servers.extend(map.clone()),
                _ => {}
            }
        }
        servers
    }

    /// Language server configs (`.lsp.json` format) with where each came
    /// from: `.lsp.json` at the root, and the manifest's `lspServers` (a
    /// path, an inline object, or a list of them).
    pub fn lsp_configs(&self) -> Vec<(Value, PathBuf)> {
        let read = |path: &Path| -> Option<Value> {
            serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
        };
        let mut configs = Vec::new();
        let default = self.root.join(".lsp.json");
        if let Some(value) = read(&default) {
            configs.push((value, default));
        }
        let entries: Vec<&Value> = match self.manifest.get("lspServers") {
            Some(Value::Array(items)) => items.iter().collect(),
            Some(value) => vec![value],
            None => Vec::new(),
        };
        for entry in entries {
            match entry {
                Value::String(text) => {
                    if let Some(path) = self.path(text)
                        && let Some(value) = read(&path)
                    {
                        configs.push((value, path));
                    }
                }
                Value::Object(_) => configs.push((entry.clone(), self.root.join(MANIFEST))),
                _ => {}
            }
        }
        configs
    }
}

impl Plugin {
    /// The plugin's monitor entries: `experimental.monitors` or `monitors`
    /// in the manifest (a `./` path to a JSON array, or the array itself),
    /// else `monitors/monitors.json`.
    pub fn monitor_entries(&self) -> Vec<Value> {
        let declared = self
            .manifest
            .pointer("/experimental/monitors")
            .or_else(|| self.manifest.get("monitors"));
        let read = |path: &Path| -> Vec<Value> {
            std::fs::read_to_string(path)
                .ok()
                .and_then(|text| serde_json::from_str::<Value>(&text).ok())
                .and_then(|value| value.as_array().cloned())
                .unwrap_or_default()
        };
        match declared {
            Some(Value::Array(items)) => items.clone(),
            Some(Value::String(text)) => {
                self.path(text).map(|path| read(&path)).unwrap_or_default()
            }
            _ => read(&self.root.join("monitors").join("monitors.json")),
        }
    }
}

/// The values of a manifest's `userConfig` options for plugin `id`.
fn user_options(
    manifest: &Value,
    id: &str,
    home: Option<&Path>,
) -> Result<Vec<UserOption>, String> {
    let Some(schema) = manifest.get("userConfig") else {
        return Ok(Vec::new());
    };
    let schema = schema
        .as_object()
        .ok_or_else(|| "`userConfig` must be an object".to_string())?;
    let mut set = serde_json::Map::new();
    if let Some(home) = home {
        for file in [
            home.join(".claude").join("settings.json"),
            home.join(".ramharness").join("settings.json"),
        ] {
            if let Some(map) = std::fs::read_to_string(&file)
                .ok()
                .and_then(|text| serde_json::from_str::<Value>(&text).ok())
                .and_then(|settings| {
                    settings
                        .get("pluginConfigs")?
                        .get(id)?
                        .get("options")?
                        .as_object()
                        .cloned()
                })
            {
                set.extend(map);
            }
        }
    }
    let mut options = Vec::new();
    for (key, spec) in schema {
        let valid_key = key.chars().next().is_some_and(|c| !c.is_ascii_digit())
            && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !valid_key {
            return Err(format!(
                "userConfig key {key:?} must be letters, digits or `_`, not starting with a digit"
            ));
        }
        let kind = spec.get("type").and_then(Value::as_str).unwrap_or("string");
        let value = match set.get(key).or_else(|| spec.get("default")) {
            Some(value) => value,
            None if spec.get("required").and_then(Value::as_bool) == Some(true) => {
                return Err(format!(
                    "option {key} is required: set pluginConfigs[\"{id}\"].options.{key} in settings.json"
                ));
            }
            None => continue,
        };
        let text = option_text(key, kind, spec, value)?;
        if text.is_empty() && spec.get("required").and_then(Value::as_bool) == Some(true) {
            return Err(format!("option {key} is required and is empty"));
        }
        options.push(UserOption {
            key: key.clone(),
            value: text,
            sensitive: spec.get("sensitive").and_then(Value::as_bool) == Some(true),
        });
    }
    Ok(options)
}

/// One option's value as text, checked against its `type`.
fn option_text(key: &str, kind: &str, spec: &Value, value: &Value) -> Result<String, String> {
    let wrong = || format!("option {key} must be a {kind}");
    match kind {
        "string" | "directory" | "file" => match value {
            Value::String(text) => {
                if let Some(choices) = spec.get("options").and_then(Value::as_array)
                    && !choices.iter().any(|choice| choice.as_str() == Some(text))
                {
                    return Err(format!("option {key} must be one of its `options`"));
                }
                Ok(text.clone())
            }
            Value::Array(items)
                if kind == "string"
                    && spec.get("multiple").and_then(Value::as_bool) == Some(true) =>
            {
                let texts: Option<Vec<&str>> = items.iter().map(Value::as_str).collect();
                texts.map(|texts| texts.join(",")).ok_or_else(wrong)
            }
            _ => Err(wrong()),
        },
        "number" => {
            let number = value.as_f64().ok_or_else(wrong)?;
            let below = spec
                .get("min")
                .and_then(Value::as_f64)
                .is_some_and(|min| number < min);
            let above = spec
                .get("max")
                .and_then(Value::as_f64)
                .is_some_and(|max| number > max);
            if below || above {
                return Err(format!("option {key} is outside its `min`/`max`"));
            }
            Ok(value.to_string())
        }
        "boolean" => value
            .as_bool()
            .map(|flag| flag.to_string())
            .ok_or_else(wrong),
        other => Err(format!("option {key} has unknown type {other:?}")),
    }
}

/// Replaces `${NAME}` for each of `vars` in `text`; other text is kept.
pub fn expand(text: &str, vars: &[(String, String)]) -> String {
    let mut out = text.to_string();
    for (name, value) in vars {
        let token = format!("${{{name}}}");
        if out.contains(&token) {
            out = out.replace(&token, value);
        }
    }
    out
}

/// [`expand`] over every string in a JSON value.
pub fn expand_json(value: &Value, vars: &[(String, String)]) -> Value {
    match value {
        Value::String(text) => Value::String(expand(text, vars)),
        Value::Array(items) => {
            Value::Array(items.iter().map(|item| expand_json(item, vars)).collect())
        }
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, item)| (key.clone(), expand_json(item, vars)))
                .collect(),
        ),
        other => other.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn write(path: &Path, text: &str) {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).unwrap_or_else(|err| panic!("dir: {err}"));
        }
        std::fs::write(path, text).unwrap_or_else(|err| panic!("write: {err}"));
    }

    fn plugin_tree(root: &Path) {
        write(
            &root.join(MANIFEST),
            &json!({
                "name": "deploy",
                "version": "1.2.0",
                "description": "Deploy helpers",
                "skills": ["./extra-skills/"],
                "agents": ["./agents/reviewer.md"],
                "hooks": {"PostToolUse": [{"matcher": "edit", "hooks": [{"type": "command", "command": "echo inline"}]}]},
                "mcpServers": {"api": {"command": "node", "args": ["${CLAUDE_PLUGIN_ROOT}/server.js"]}}
            })
            .to_string(),
        );
        write(
            &root.join("skills/check/SKILL.md"),
            "---\nname: check\ndescription: Checks.\n---\nbody",
        );
        write(
            &root.join("extra-skills/ship/SKILL.md"),
            "---\nname: ship\ndescription: Ships.\n---\nbody",
        );
        write(
            &root.join("agents/reviewer.md"),
            "---\ndescription: Reviews.\n---\nprompt",
        );
        write(
            &root.join("agents/ignored.md"),
            "---\ndescription: Not listed.\n---\nprompt",
        );
        write(&root.join("commands/status.md"), "Show status");
        write(
            &root.join("hooks/hooks.json"),
            &json!({"hooks": {"Stop": [{"hooks": [{"type": "command", "command": "\"${CLAUDE_PLUGIN_ROOT}\"/stop.sh"}]}]}}).to_string(),
        );
        write(
            &root.join(".mcp.json"),
            &json!({"mcpServers": {"db": {"command": "db-server"}}}).to_string(),
        );
    }

    #[test]
    fn a_plugin_folder_gives_its_components() {
        let temp = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let root = temp.path().join("deploy-plugin");
        plugin_tree(&root);
        let plugin =
            Plugin::load(&root, "local", Some(temp.path())).unwrap_or_else(|err| panic!("{err}"));
        let root = dunce::canonicalize(root).unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(plugin.name, "deploy");
        assert_eq!(plugin.id(), "deploy@local");
        assert_eq!(plugin.version.as_deref(), Some("1.2.0"));
        assert_eq!(
            plugin.skill_dirs(),
            vec![root.join("skills"), root.join("extra-skills")]
        );
        // `agents` in the manifest replaces the folder.
        assert_eq!(
            plugin.agent_files(),
            vec![root.join("agents").join("reviewer.md")]
        );
        assert_eq!(
            plugin.command_sources(),
            vec![CommandSource::Dir(root.join("commands"))]
        );
        let tables = plugin.hook_tables();
        assert_eq!(tables.len(), 2);
        assert!(tables[0].get("Stop").is_some() && tables[1].get("PostToolUse").is_some());
        let servers = plugin.mcp_servers();
        assert_eq!(servers.len(), 2);
        let vars = plugin.vars(Path::new("/project"));
        let api = expand_json(&servers["api"], &vars);
        assert_eq!(api["args"][0], format!("{}/server.js", root.display()));
    }

    #[test]
    fn manifest_paths_must_start_with_dot_slash_and_stay_inside() {
        let temp = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let root = temp.path().join("p");
        write(&root.join("outside/agent.md"), "x");
        write(
            &root.join(MANIFEST),
            &json!({"name": "p", "agents": ["agents/a.md", "./../outside/agent.md"]}).to_string(),
        );
        write(
            &temp.path().join("outside/agent.md"),
            "---\ndescription: x\n---\n",
        );
        let plugin = Plugin::load(&root, "local", None).unwrap_or_else(|err| panic!("{err}"));
        assert!(plugin.agent_files().is_empty());
    }

    #[test]
    fn a_folder_without_a_manifest_is_named_after_itself_and_bad_names_are_refused() {
        let temp = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let root = temp.path().join("solo");
        write(
            &root.join("SKILL.md"),
            "---\nname: solo\ndescription: One skill.\n---\n",
        );
        let plugin = Plugin::load(&root, "inline", None).unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(plugin.name, "solo");
        assert_eq!(
            plugin.skill_dirs(),
            vec![dunce::canonicalize(root).unwrap_or_else(|err| panic!("{err}"))]
        );
        let bad = temp.path().join("Bad Name");
        write(&bad.join("SKILL.md"), "x");
        assert!(Plugin::load(&bad, "inline", None).is_err());
    }

    #[test]
    fn home_plugins_and_enabled_marketplace_installs_are_found() {
        let temp = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let home = temp.path();
        plugin_tree(&home.join(".ramharness/plugins/deploy"));
        write(
            &home.join(".claude/plugins/cache/acme/lint/0.1.0/.claude-plugin/plugin.json"),
            &json!({"name": "lint"}).to_string(),
        );
        write(
            &home.join(".claude/plugins/cache/acme/off/1.0.0/.claude-plugin/plugin.json"),
            &json!({"name": "off"}).to_string(),
        );
        write(
            &home.join(".claude/settings.json"),
            &json!({"enabledPlugins": {"lint@acme": true, "off@acme": false, "evil@../x": true}})
                .to_string(),
        );
        let (plugins, notes) = discover_with_notes(Some(home));
        let ids: Vec<String> = plugins.iter().map(Plugin::id).collect();
        assert_eq!(
            ids,
            vec!["deploy@local".to_string(), "lint@acme".to_string()],
            "{notes:?}"
        );
        // Disabled by id.
        write(
            &home.join(".ramharness/settings.json"),
            &json!({"enabledPlugins": {"deploy@local": false}}).to_string(),
        );
        let ids: Vec<String> = discover(Some(home)).iter().map(Plugin::id).collect();
        assert_eq!(ids, vec!["lint@acme".to_string()]);
    }

    #[test]
    fn plugin_text_reaches_the_model_with_its_paths_filled_in() {
        let temp = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let home = temp.path().join("home");
        let root = home.join(".ramharness/plugins/deploy");
        plugin_tree(&root);
        write(
            &root.join("skills/check/SKILL.md"),
            "---\nname: check\ndescription: Checks.\n---\nRun ${CLAUDE_PLUGIN_ROOT}/check.sh",
        );
        write(
            &root.join("commands/status.md"),
            "Status of $ARGUMENTS via ${CLAUDE_PLUGIN_ROOT}/s.sh",
        );
        let workspace = temp.path().join("work");
        std::fs::create_dir_all(&workspace).unwrap_or_else(|err| panic!("{err}"));
        let root = dunce::canonicalize(root).unwrap_or_else(|err| panic!("{err}"));
        let skills = crate::skills::Skills::discover(&workspace, Some(&home));
        let text = skills.answer(&json!({"name": "deploy:check"}));
        assert!(
            text.contains(&format!("{}/check.sh", root.display())),
            "{text}"
        );
        let commands = crate::commands::Commands::discover(&workspace, Some(&home));
        let prompt = commands.expand("/deploy:status prod").unwrap_or_default();
        assert_eq!(
            prompt,
            format!("Status of prod via {}/s.sh", root.display())
        );
        let agents = crate::agents::discover(&workspace, Some(&home));
        assert!(agents.iter().any(|agent| agent.name == "deploy:reviewer"));
    }

    #[test]
    fn user_config_values_come_from_settings_then_defaults() {
        let temp = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let home = temp.path();
        let root = home.join(".ramharness/plugins/deployer");
        write(
            &root.join(MANIFEST),
            &json!({"name": "deployer", "userConfig": {
                "api_endpoint": {"type": "string", "title": "API", "description": "d"},
                "api_token": {"type": "string", "title": "T", "description": "d", "sensitive": true},
                "retries": {"type": "number", "title": "R", "description": "d", "default": 3, "max": 9},
                "regions": {"type": "string", "title": "G", "description": "d", "multiple": true},
                "unset": {"type": "boolean", "title": "U", "description": "d"}
            }})
            .to_string(),
        );
        write(
            &home.join(".claude/settings.json"),
            &json!({"pluginConfigs": {"deployer@local": {"options": {
                "api_endpoint": "https://old", "api_token": "s3cret", "regions": ["eu", "us"]}}}})
            .to_string(),
        );
        write(
            &home.join(".ramharness/settings.json"),
            &json!({"pluginConfigs": {"deployer@local": {"options": {"api_endpoint": "https://api"}}}})
                .to_string(),
        );
        let (plugins, notes) = discover_with_notes(Some(home));
        assert_eq!(plugins.len(), 1, "{notes:?}");
        let plugin = &plugins[0];
        let project = Path::new("/project");
        let config = expand(
            "${user_config.api_endpoint} ${user_config.api_token} ${user_config.retries} ${user_config.regions} ${user_config.unset}",
            &plugin.vars(project),
        );
        assert_eq!(config, "https://api s3cret 3 eu,us ${user_config.unset}");
        let text = expand("${user_config.api_token}", &plugin.text_vars(project));
        assert_eq!(text, "[sensitive option api_token]");
        let env = plugin.hook_vars(project);
        assert!(env.contains(&(
            "CLAUDE_PLUGIN_OPTION_API_TOKEN".to_string(),
            "s3cret".to_string()
        )));
        assert!(env.contains(&("CLAUDE_PLUGIN_OPTION_RETRIES".to_string(), "3".to_string())));
        assert!(!env.iter().any(|(key, _)| key.starts_with("user_config.")));

        // A required option without a value, and a value out of range, skip
        // the plugin with a note naming the option.
        for (schema, needle) in [
            (
                json!({"key": {"type": "string", "title": "K", "description": "d", "required": true}}),
                "option key is required",
            ),
            (
                json!({"key": {"type": "number", "title": "K", "description": "d", "default": 10, "max": 9}}),
                "outside",
            ),
            (
                json!({"key": {"type": "boolean", "title": "K", "description": "d", "default": "yes"}}),
                "must be a boolean",
            ),
            (
                json!({"9key": {"type": "string", "title": "K", "description": "d"}}),
                "not starting with a digit",
            ),
        ] {
            write(
                &root.join(MANIFEST),
                &json!({"name": "deployer", "userConfig": schema}).to_string(),
            );
            let (plugins, notes) = discover_with_notes(Some(home));
            assert!(plugins.is_empty());
            assert!(
                notes.iter().any(|note| note.contains(needle)),
                "{needle}: {notes:?}"
            );
        }
    }

    #[test]
    fn expansion_replaces_only_named_variables() {
        let vars = vec![("CLAUDE_PLUGIN_ROOT".to_string(), "/p".to_string())];
        assert_eq!(
            expand("${CLAUDE_PLUGIN_ROOT}/x $HOME ${OTHER}", &vars),
            "/p/x $HOME ${OTHER}"
        );
    }
}
