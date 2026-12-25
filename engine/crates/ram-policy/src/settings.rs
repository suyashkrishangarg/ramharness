//! Permission rules from a settings file, in Claude Code's syntax.
//!
//! ```json
//! {"permissions": {"allow": ["Bash(cargo test:*)", "Read(src/**)"],
//!                  "ask":   ["Bash(git push:*)"],
//!                  "deny":  ["Read(./.env)", "Edit(secrets/**)", "web_fetch"]}}
//! ```
//!
//! An entry is a tool name, optionally with an argument in parentheses.
//! Claude Code's names map to the ramharness tools that do the same thing
//! (`Bash` is `bash` and `pwsh`, `Read` is `read`, `glob`, `grep`,
//! `list_dir` and `view_image`, `Edit` and `Write` are `edit`, `write` and `apply_patch`, `WebFetch` is
//! `web_fetch`, `WebSearch` is `web_search`, `Task` is `task`); ramharness names and `mcp__server__tool`
//! are taken as written, and `mcp__server` or `mcp__server__*` is every tool
//! of that MCP server. `WebFetch(domain:example.com)` names one host
//! (`domain:*.example.com` its subdomains). For shell tools the argument is a command: `cmd:*`
//! matches `cmd` and anything after it, a plain command matches exactly. For
//! file tools it is a path glob: `./x` and `/x` are relative to the
//! workspace, `//x` is the absolute path `/x`, and `~/x` is under the home
//! folder. Entries this cannot express are returned as notes, never guessed.

use std::path::Path;

use serde_json::Value;

use crate::mode::PermissionMode;
use crate::rule::Decision;
use crate::rule::Rule;
use crate::rule::RuleSource;

const SHELL_TOOLS: &[&str] = &["bash", "pwsh"];
const READ_TOOLS: &[&str] = &["read", "glob", "grep", "list_dir", "view_image"];
const EDIT_TOOLS: &[&str] = &["edit", "write", "apply_patch"];

/// The rules in one settings object, and notes on entries that were skipped.
pub fn rules_from_settings(
    settings: &Value,
    source: RuleSource,
    home: Option<&Path>,
) -> (Vec<Rule>, Vec<String>) {
    let mut rules = Vec::new();
    let mut notes = Vec::new();
    let Some(permissions) = settings.get("permissions").and_then(Value::as_object) else {
        return (rules, notes);
    };
    for (key, decision) in [
        ("allow", Decision::Allow),
        ("ask", Decision::Ask),
        ("deny", Decision::Deny),
    ] {
        let Some(entries) = permissions.get(key) else {
            continue;
        };
        let Some(entries) = entries.as_array() else {
            notes.push(format!("permissions.{key} is not a list"));
            continue;
        };
        for entry in entries {
            let Some(text) = entry.as_str() else {
                notes.push(format!("permissions.{key}: {entry} is not a string"));
                continue;
            };
            match parse(text, decision, home) {
                Ok(parsed) => rules.extend(parsed.into_iter().map(|rule| rule.source(source))),
                Err(why) => notes.push(format!("permissions.{key}: {text:?} skipped: {why}")),
            }
        }
    }
    (rules, notes)
}

/// What `permissions.defaultMode` asks a session to start in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DefaultMode {
    /// A permission mode, as `--permission-mode` would set it.
    Permission(PermissionMode),
    /// Plan mode: read and plan, change nothing.
    Plan,
}

/// `permissions.defaultMode` in one settings object, in Claude Code's names
/// (`default`, `acceptEdits`, `plan`) or ramharness's (`read-only`,
/// `workspace-write`). `Ok(None)` when it is not set. A settings file never
/// turns every check off: `bypassPermissions` and `danger-full-access` are
/// refused, so full access always takes `--permission-mode` on the command line.
pub fn default_mode(settings: &Value) -> Result<Option<DefaultMode>, String> {
    let Some(value) = settings
        .get("permissions")
        .and_then(|permissions| permissions.get("defaultMode"))
    else {
        return Ok(None);
    };
    let Some(name) = value.as_str() else {
        return Err(format!("permissions.defaultMode: {value} is not a string"));
    };
    let mode = match name.trim() {
        "default" => DefaultMode::Permission(PermissionMode::ReadOnly),
        "acceptEdits" => DefaultMode::Permission(PermissionMode::WorkspaceWrite),
        "plan" => DefaultMode::Plan,
        "bypassPermissions" | "danger-full-access" | "danger_full_access" | "full" => {
            return Err(format!(
                "permissions.defaultMode {name:?} skipped: full access is never turned on by a settings file; pass --permission-mode danger-full-access"
            ));
        }
        other => match PermissionMode::parse(other) {
            Some(mode) => DefaultMode::Permission(mode),
            None => {
                return Err(format!(
                    "permissions.defaultMode {other:?} skipped: use default, acceptEdits, plan, read-only or workspace-write"
                ));
            }
        },
    };
    Ok(Some(mode))
}

/// Rules from entries given on the command line (`--allowed-tools`), as
/// session rules; entries that cannot be expressed are returned as errors.
pub fn rules_from_entries(
    entries: &[String],
    decision: Decision,
    home: Option<&Path>,
) -> Result<Vec<Rule>, String> {
    let mut rules = Vec::new();
    for entry in entries {
        let parsed = parse(entry, decision, home).map_err(|why| format!("{entry:?}: {why}"))?;
        rules.extend(
            parsed
                .into_iter()
                .map(|rule| rule.source(RuleSource::Session)),
        );
    }
    Ok(rules)
}

/// The ramharness tools a bare entry (no argument) names, such as `Bash`
/// (`bash`, `pwsh`) or `edit`; `None` when the entry has an argument.
pub fn bare_tool_names(entry: &str) -> Option<Vec<String>> {
    let entry = entry.trim();
    if entry.contains('(') {
        return None;
    }
    parse(entry, Decision::Deny, None)
        .ok()
        .map(|rules| rules.into_iter().filter_map(|rule| rule.tool).collect())
}

/// Splits a `--allowed-tools` value on commas and spaces that are outside
/// parentheses: `"Bash(git log:*),Read Edit"` is three entries.
pub fn split_entries(value: &str) -> Vec<String> {
    let mut entries = Vec::new();
    let mut current = String::new();
    let mut depth = 0usize;
    for ch in value.chars() {
        match ch {
            '(' => {
                depth += 1;
                current.push(ch);
            }
            ')' => {
                depth = depth.saturating_sub(1);
                current.push(ch);
            }
            ',' | ' ' if depth == 0 => {
                if !current.trim().is_empty() {
                    entries.push(current.trim().to_string());
                }
                current.clear();
            }
            _ => current.push(ch),
        }
    }
    if !current.trim().is_empty() {
        entries.push(current.trim().to_string());
    }
    entries
}

/// One entry as the rules it stands for.
fn parse(entry: &str, decision: Decision, home: Option<&Path>) -> Result<Vec<Rule>, String> {
    let entry = entry.trim();
    let (name, argument) = match entry.split_once('(') {
        Some((name, rest)) => {
            let argument = rest
                .strip_suffix(')')
                .ok_or_else(|| "missing `)`".to_string())?;
            (name.trim(), Some(argument.trim()))
        }
        None => (entry, None),
    };
    if name.is_empty() {
        return Err("no tool name".to_string());
    }
    let argument = argument.filter(|argument| !argument.is_empty() && *argument != "*");
    let tools: Vec<String> = match name {
        "Bash" => names(SHELL_TOOLS),
        "Read" => names(READ_TOOLS),
        "Edit" | "Write" | "MultiEdit" => names(EDIT_TOOLS),
        "WebFetch" => vec!["web_fetch".to_string()],
        "WebSearch" => vec!["web_search".to_string()],
        "NotebookEdit" => vec!["notebook_edit".to_string()],
        "Task" => vec!["task".to_string()],
        "Glob" => vec!["glob".to_string()],
        "Grep" => vec!["grep".to_string()],
        "LS" => vec!["list_dir".to_string()],
        "TodoWrite" => vec!["todo_write".to_string()],
        other if other.starts_with("mcp__") && mcp_server(other).is_some() => {
            let server = mcp_server(other).unwrap_or_default();
            if argument.is_some() {
                return Err(format!("{other} takes no argument"));
            }
            vec![format!("mcp__{server}__*")]
        }
        other
            if other
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') =>
        {
            vec![other.to_string()]
        }
        other => return Err(format!("{other:?} is not a tool name")),
    };
    let Some(argument) = argument else {
        return Ok(tools
            .into_iter()
            .map(|tool| Rule::new(decision).tool(tool))
            .collect());
    };
    let shell = tools
        .iter()
        .all(|tool| SHELL_TOOLS.contains(&tool.as_str()));
    let files = tools
        .iter()
        .all(|tool| READ_TOOLS.contains(&tool.as_str()) || EDIT_TOOLS.contains(&tool.as_str()));
    let template = if tools == ["web_fetch"] || tools == ["browser"] {
        let domain = argument
            .strip_prefix("domain:")
            .map(str::trim)
            .filter(|domain| valid_domain(domain))
            .ok_or_else(|| {
                format!(
                    "WebFetch takes `domain:host`, such as domain:example.com, not {argument:?}"
                )
            })?;
        Rule::new(decision).domain(domain.to_ascii_lowercase())
    } else if shell {
        let (command, prefix) = match argument.strip_suffix(":*") {
            Some(command) => (command, true),
            None => (argument, false),
        };
        let tokens: Vec<String> = command.split_whitespace().map(str::to_string).collect();
        if tokens.is_empty() {
            return Err("empty command".to_string());
        }
        if prefix {
            Rule::new(decision).command_prefix(tokens)
        } else {
            Rule::new(decision).exact_command(tokens)
        }
    } else if files {
        Rule::new(decision).path(path_pattern(argument, home)?)
    } else {
        return Err(format!(
            "{name} takes no argument here (only shell commands and file paths do)"
        ));
    };
    let rules: Vec<Rule> = tools
        .into_iter()
        .map(|tool| {
            let mut rule = template.clone();
            rule.tool = Some(tool);
            rule
        })
        .collect();
    for rule in &rules {
        rule.validate().map_err(|err| err.to_string())?;
    }
    Ok(rules)
}

/// The server in `mcp__server` or `mcp__server__*`; `None` for one tool
/// (`mcp__server__tool`) or a name that is not a server's.
fn mcp_server(name: &str) -> Option<&str> {
    let rest = name.strip_prefix("mcp__")?;
    let server = rest.strip_suffix("__*").unwrap_or(rest);
    let valid = !server.is_empty()
        && !server.contains("__")
        && server
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    valid.then_some(server)
}

/// A host name, optionally `*.` before it: letters, digits, `-` and `.`.
fn valid_domain(domain: &str) -> bool {
    let host = domain.strip_prefix("*.").unwrap_or(domain);
    !host.is_empty()
        && !host.starts_with('.')
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
}

fn names(tools: &[&str]) -> Vec<String> {
    tools.iter().map(|tool| (*tool).to_string()).collect()
}

fn path_pattern(argument: &str, home: Option<&Path>) -> Result<String, String> {
    if let Some(rest) = argument.strip_prefix("//") {
        return Ok(format!("/{rest}"));
    }
    if let Some(rest) = argument.strip_prefix("~/") {
        let home = home.ok_or_else(|| "no home folder for `~/`".to_string())?;
        let home = home.to_string_lossy().replace('\\', "/");
        return Ok(format!("{}/{rest}", home.trim_end_matches('/')));
    }
    let relative = argument
        .strip_prefix("./")
        .or_else(|| argument.strip_prefix('/'))
        .unwrap_or(argument);
    if relative.is_empty() {
        return Err("empty path".to_string());
    }
    Ok(relative.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use serde_json::json;

    fn one(entry: &str, decision: Decision) -> Vec<Rule> {
        parse(entry, decision, Some(Path::new("/home/me"))).expect(entry)
    }

    #[test]
    fn claude_code_entries_become_ramharness_rules() {
        assert_eq!(
            one("Bash(cargo test:*)", Decision::Allow),
            vec![
                Rule::new(Decision::Allow)
                    .tool("bash")
                    .command_prefix(vec!["cargo".into(), "test".into()]),
                Rule::new(Decision::Allow)
                    .tool("pwsh")
                    .command_prefix(vec!["cargo".into(), "test".into()]),
            ]
        );
        let exact = one("Bash(npm run build)", Decision::Allow);
        assert!(exact.iter().all(|rule| rule.exact));
        assert_eq!(
            one("Read(./.env)", Decision::Deny)
                .iter()
                .map(|rule| (rule.tool.clone().unwrap_or_default(), rule.path.clone()))
                .collect::<Vec<_>>(),
            ["read", "glob", "grep", "list_dir", "view_image"]
                .iter()
                .map(|tool| (tool.to_string(), Some(".env".to_string())))
                .collect::<Vec<_>>()
        );
        assert_eq!(
            one("Edit(~/notes/**)", Decision::Ask)[0].path.as_deref(),
            Some("/home/me/notes/**")
        );
        assert_eq!(
            one("Write(//etc/**)", Decision::Deny)
                .iter()
                .map(|rule| rule.tool.clone().unwrap_or_default())
                .collect::<Vec<_>>(),
            ["edit", "write", "apply_patch"]
        );
        assert_eq!(
            one("Write(//etc/**)", Decision::Deny)[0].path.as_deref(),
            Some("/etc/**")
        );
        assert_eq!(
            one("WebFetch", Decision::Deny),
            vec![Rule::new(Decision::Deny).tool("web_fetch")]
        );
        assert_eq!(
            one("mcp__github__create_issue", Decision::Ask),
            vec![Rule::new(Decision::Ask).tool("mcp__github__create_issue")]
        );
        assert_eq!(one("Bash(*)", Decision::Ask).len(), 2);
    }

    #[test]
    fn an_exact_command_rule_does_not_cover_more_arguments() {
        use crate::engine::CommandSummary;
        use crate::engine::PolicyConfig;
        use crate::engine::PolicyEngine;
        use crate::engine::PolicyRequest;
        use crate::mode::PermissionMode;
        use crate::rule::RuleSet;
        use crate::trust::ProjectTrust;
        use ram_tools::ToolClass;

        let temp = tempfile::tempdir().expect("tempdir");
        let (rules, notes) = rules_from_settings(
            &json!({"permissions": {"allow": ["Bash(npm run build)", "Bash(cargo test:*)"]}}),
            RuleSource::User,
            None,
        );
        assert!(notes.is_empty(), "{notes:?}");
        let engine = PolicyEngine::new(
            PolicyConfig::new(temp.path(), PermissionMode::WorkspaceWrite)
                .with_trust(ProjectTrust::Trusted)
                .with_rules(RuleSet::new(rules)),
        )
        .expect("engine");
        let decide = |script: &str| {
            let mut request = PolicyRequest::new("c", "bash", ToolClass::Exec);
            request.command = Some(CommandSummary::parse(script));
            engine.evaluate(&request)
        };
        assert!(decide("npm run build").is_allowed());
        assert!(decide("npm run build --prod").requires_approval());
        assert!(decide("cargo test -p x").is_allowed());
    }

    #[test]
    fn command_line_entries_split_outside_parentheses() {
        assert_eq!(
            split_entries("Bash(git log:*),Read  Edit(src/a b.rs)"),
            vec!["Bash(git log:*)", "Read", "Edit(src/a b.rs)"]
        );
        assert_eq!(
            bare_tool_names("Bash"),
            Some(vec!["bash".to_string(), "pwsh".to_string()])
        );
        assert_eq!(
            bare_tool_names("web_fetch"),
            Some(vec!["web_fetch".to_string()])
        );
        assert_eq!(bare_tool_names("Bash(rm:*)"), None);
        let rules = rules_from_entries(&["Read(src/**)".to_string()], Decision::Allow, None)
            .expect("rules");
        assert!(rules.iter().all(|rule| rule.source == RuleSource::Session));
        assert!(rules_from_entries(&["Bash(ls".to_string()], Decision::Allow, None).is_err());
    }

    #[test]
    fn entries_it_cannot_express_become_notes() {
        let (rules, notes) = rules_from_settings(
            &json!({"permissions": {
                "allow": ["Read(src/**)", "WebFetch(domain:example.com)", "mcp__github", "Bash(ls", "WebFetch(https://x.io)"],
                "deny": "Bash(rm:*)",
                "defaultMode": "plan"
            }}),
            RuleSource::Project,
            None,
        );
        assert_eq!(rules.len(), 7);
        assert!(rules.iter().all(|rule| rule.source == RuleSource::Project));
        assert_eq!(notes.len(), 3, "{notes:?}");
        assert!(notes[0].contains("Bash(ls"), "{notes:?}");
        assert!(notes[1].contains("domain:host"), "{notes:?}");
        assert!(notes[2].contains("not a list"), "{notes:?}");
    }

    #[test]
    fn a_whole_mcp_server_and_a_web_domain_can_be_named() {
        let server = vec![Rule::new(Decision::Deny).tool("mcp__github__*")];
        assert_eq!(one("mcp__github", Decision::Deny), server);
        assert_eq!(one("mcp__github__*", Decision::Deny), server);
        assert_eq!(
            one("mcp__github__create_issue", Decision::Deny)[0]
                .tool
                .as_deref(),
            Some("mcp__github__create_issue")
        );
        assert_eq!(
            one("WebFetch(domain:Docs.RS)", Decision::Allow),
            vec![
                Rule::new(Decision::Allow)
                    .tool("web_fetch")
                    .domain("docs.rs")
            ]
        );
        assert_eq!(
            one("WebFetch(domain:*.github.com)", Decision::Deny)[0]
                .domain
                .as_deref(),
            Some("*.github.com")
        );
        for bad in [
            "WebFetch(domain:)",
            "WebFetch(domain:*.)",
            "WebFetch(docs.rs)",
            "mcp__github(x)",
        ] {
            assert!(parse(bad, Decision::Allow, None).is_err(), "{bad}");
        }
    }

    #[test]
    fn domain_and_server_rules_decide_calls() {
        use crate::engine::PolicyConfig;
        use crate::engine::PolicyEngine;
        use crate::engine::PolicyRequest;
        use crate::mode::PermissionMode;
        use crate::rule::RuleSet;
        use crate::trust::ProjectTrust;
        use ram_tools::ToolClass;

        let temp = tempfile::tempdir().expect("tempdir");
        let (rules, notes) = rules_from_settings(
            &json!({"permissions": {
                "allow": ["WebFetch(domain:docs.rs)", "WebFetch(domain:*.python.org)", "mcp__github"],
                "deny": ["mcp__github__delete_repo"]
            }}),
            RuleSource::User,
            None,
        );
        assert!(notes.is_empty(), "{notes:?}");
        let engine = PolicyEngine::new(
            PolicyConfig::new(temp.path(), PermissionMode::WorkspaceWrite)
                .with_trust(ProjectTrust::Trusted)
                .with_rules(RuleSet::new(rules)),
        )
        .expect("engine");
        let fetch = |url: &str| {
            let request = PolicyRequest::new("c", "web_fetch", ToolClass::Browser)
                .with_arguments(json!({ "url": url }));
            engine.evaluate(&request)
        };
        assert!(fetch("https://docs.rs/serde").is_allowed());
        assert!(fetch("https://DOCS.RS./x").is_allowed());
        assert!(fetch("https://peps.python.org/pep-8").is_allowed());
        // The parent is not its own subdomain; look-alikes and userinfo tricks are not docs.rs.
        for url in [
            "https://python.org/",
            "https://docs.rs.evil.com/",
            "https://evildocs.rs/",
            "https://docs.rs@evil.com/",
            "https://notpython.org/",
            "not a url",
        ] {
            assert!(fetch(url).requires_approval(), "{url}");
        }
        let mcp = |tool: &str| {
            engine
                .evaluate(&PolicyRequest::new("c", tool, ToolClass::Mcp).with_arguments(json!({})))
        };
        assert!(mcp("mcp__github__create_issue").is_allowed());
        assert!(mcp("mcp__github__delete_repo").is_denied());
        assert!(mcp("mcp__githubx__create_issue").requires_approval());
    }

    #[test]
    fn default_mode_takes_claude_code_and_ramharness_names() {
        let mode = |value: Value| default_mode(&json!({"permissions": {"defaultMode": value}}));
        assert_eq!(
            mode(json!("default")),
            Ok(Some(DefaultMode::Permission(PermissionMode::ReadOnly)))
        );
        assert_eq!(
            mode(json!("acceptEdits")),
            Ok(Some(DefaultMode::Permission(
                PermissionMode::WorkspaceWrite
            )))
        );
        assert_eq!(mode(json!("plan")), Ok(Some(DefaultMode::Plan)));
        assert_eq!(
            mode(json!("workspace-write")),
            Ok(Some(DefaultMode::Permission(
                PermissionMode::WorkspaceWrite
            )))
        );
        assert_eq!(default_mode(&json!({"permissions": {}})), Ok(None));
        for refused in ["bypassPermissions", "danger-full-access", "yolo"] {
            assert!(mode(json!(refused)).is_err(), "{refused}");
        }
        assert!(mode(json!(3)).is_err());
    }
}
