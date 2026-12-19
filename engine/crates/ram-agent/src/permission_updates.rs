//! A PermissionRequest hook's `updatedPermissions`, as in Claude Code: when
//! it allows a call, it may also change the permissions for later calls.
//!
//! - `addRules`, `replaceRules` and `removeRules` change `{toolName,
//!   ruleContent}` rules for one `behavior` (`allow`, `ask`, `deny`) at a
//!   `destination`:
//!   - `session`, in memory;
//!   - `localSettings`, the workspace's `.ramharness/settings.local.json`;
//!   - `projectSettings`, the workspace's `.ramharness/settings.json`;
//!   - `userSettings`, the home folder's `.ramharness/settings.json`.
//!
//!   A settings file keeps the change for later sessions, and the session
//!   gets it at once too.
//! - `setMode` with `plan` turns plan mode on, and `default` (or `manual`)
//!   turns it off. Other modes change the permission mode, which only the
//!   user may do (`session/mode`), so they are refused.
//! - `addDirectories` adds folders as `/add-dir` does. `removeDirectories`
//!   is refused, because a folder stays for the session once added.
//!
//! Every change applies from the next turn. What was done and refused comes
//! back as notes, which are logged with the decision.

use std::path::Path;
use std::path::PathBuf;

use ram_policy::rule::Decision;
use serde_json::Value;
use serde_json::json;

/// Where the changes go.
pub struct Targets<'a> {
    pub mode: Option<&'a crate::mode::ModeSwitch>,
    pub dirs: Option<&'a crate::added_dirs::AddedDirs>,
    pub workspace: &'a Path,
    pub home: Option<&'a Path>,
}

/// The home folder whose settings `userSettings` names, as the server
/// finds it: `RAMHARNESS_USER_HOME`, else the user's home folder.
pub fn user_home() -> Option<PathBuf> {
    std::env::var_os("RAMHARNESS_USER_HOME")
        .or_else(|| std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }))
        .map(PathBuf::from)
}

/// Applies the entries; returns one note per entry.
pub fn apply(updates: &[Value], targets: &Targets<'_>) -> Vec<String> {
    updates
        .iter()
        .map(|update| match apply_one(update, targets) {
            Ok(done) => done,
            Err(why) => format!("not applied: {why}"),
        })
        .collect()
}

fn apply_one(update: &Value, targets: &Targets<'_>) -> Result<String, String> {
    let kind = update["type"].as_str().unwrap_or_default();
    match kind {
        "addRules" | "replaceRules" | "removeRules" => {
            let behavior = update["behavior"].as_str().unwrap_or_default();
            if !matches!(behavior, "allow" | "ask" | "deny") {
                return Err(format!(
                    "{kind}: behavior {behavior:?} is not allow, ask or deny"
                ));
            }
            let entries = rule_entries(&update["rules"])?;
            let destination = update["destination"].as_str().unwrap_or("session");
            let file = settings_file(destination, targets)?;
            if let Some(file) = &file {
                edit_settings(file, kind, behavior, &entries)?;
            }
            let mode = targets
                .mode
                .ok_or_else(|| "this session has no permission rules to change".to_string())?;
            let mut session = mode.session_entries();
            change(&mut session, kind, behavior, &entries);
            let rules = compile(&session, targets.home)?;
            mode.set_session_rules(session, rules);
            let place = file.map_or("for this session".to_string(), |file| {
                format!("in {} and for this session", file.display())
            });
            Ok(format!("{kind} {behavior} {} {place}", entries.join(", ")))
        }
        "setMode" => {
            let mode = targets
                .mode
                .ok_or_else(|| "this session has no mode to change".to_string())?;
            let mut next = mode.mode();
            next.plan = match update["mode"].as_str().unwrap_or_default() {
                "plan" => true,
                "default" | "manual" => false,
                other => {
                    return Err(format!(
                        "setMode {other:?}: a hook may only turn plan mode on (plan) or off \
                         (default); the permission mode is the user's to change"
                    ));
                }
            };
            mode.set(next)?;
            Ok(format!(
                "plan mode {}",
                if next.plan { "on" } else { "off" }
            ))
        }
        "addDirectories" => {
            let dirs = targets
                .dirs
                .ok_or_else(|| "this session cannot add folders".to_string())?;
            let mut added = Vec::new();
            for dir in update["directories"].as_array().into_iter().flatten() {
                let Some(raw) = dir.as_str() else {
                    continue;
                };
                let path = Path::new(raw);
                let path = if path.is_absolute() {
                    path.to_path_buf()
                } else {
                    targets.workspace.join(path)
                };
                let (canonical, _) = dirs.add(&path)?;
                added.push(canonical.display().to_string());
            }
            Ok(format!("added folders {}", added.join(", ")))
        }
        "removeDirectories" => {
            Err("removeDirectories: a folder stays for the session once added".to_string())
        }
        other => Err(format!("unknown update type {other:?}")),
    }
}

/// `{toolName, ruleContent}` items as settings entries (`Bash(npm test)`).
fn rule_entries(rules: &Value) -> Result<Vec<String>, String> {
    let rules = rules
        .as_array()
        .filter(|rules| !rules.is_empty())
        .ok_or_else(|| "rules must be a non-empty list".to_string())?;
    rules
        .iter()
        .map(|rule| {
            let tool = rule["toolName"]
                .as_str()
                .map(str::trim)
                .filter(|tool| !tool.is_empty())
                .ok_or_else(|| format!("a rule without toolName: {rule}"))?;
            Ok(match rule["ruleContent"].as_str().map(str::trim) {
                Some(content) if !content.is_empty() => format!("{tool}({content})"),
                _ => tool.to_string(),
            })
        })
        .collect()
}

fn settings_file(destination: &str, targets: &Targets<'_>) -> Result<Option<PathBuf>, String> {
    let dir = |root: &Path| root.join(".ramharness");
    Ok(match destination {
        "session" => None,
        "localSettings" => Some(dir(targets.workspace).join("settings.local.json")),
        "projectSettings" => Some(dir(targets.workspace).join("settings.json")),
        "userSettings" => Some(
            dir(targets
                .home
                .ok_or_else(|| "userSettings: no home folder".to_string())?)
            .join("settings.json"),
        ),
        other => return Err(format!("unknown destination {other:?}")),
    })
}

fn change(list: &mut Vec<(String, String)>, kind: &str, behavior: &str, entries: &[String]) {
    match kind {
        "replaceRules" => {
            list.retain(|(key, _)| key != behavior);
            list.extend(
                entries
                    .iter()
                    .map(|entry| (behavior.to_string(), entry.clone())),
            );
        }
        "removeRules" => list.retain(|(key, entry)| !(key == behavior && entries.contains(entry))),
        _ => {
            for entry in entries {
                let pair = (behavior.to_string(), entry.clone());
                if !list.contains(&pair) {
                    list.push(pair);
                }
            }
        }
    }
}

fn compile(
    entries: &[(String, String)],
    home: Option<&Path>,
) -> Result<Vec<ram_policy::rule::Rule>, String> {
    let mut rules = Vec::new();
    for (behavior, entry) in entries {
        let decision = match behavior.as_str() {
            "allow" => Decision::Allow,
            "ask" => Decision::Ask,
            _ => Decision::Deny,
        };
        rules.extend(ram_policy::settings::rules_from_entries(
            std::slice::from_ref(entry),
            decision,
            home,
        )?);
    }
    Ok(rules)
}

/// Changes `permissions.<behavior>` in a settings file, keeping the rest.
fn edit_settings(
    file: &Path,
    kind: &str,
    behavior: &str,
    entries: &[String],
) -> Result<(), String> {
    let mut settings = match std::fs::read_to_string(file) {
        Ok(text) => serde_json::from_str::<Value>(&text)
            .map_err(|err| format!("{}: not valid JSON ({err}); left unchanged", file.display()))?,
        Err(_) => json!({}),
    };
    if !settings.is_object() {
        return Err(format!(
            "{} is not a JSON object; left unchanged",
            file.display()
        ));
    }
    if !settings["permissions"].is_object() {
        settings["permissions"] = json!({});
    }
    let mut list: Vec<(String, String)> = settings["permissions"][behavior]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|entry| (behavior.to_string(), entry.to_string()))
        .collect();
    change(&mut list, kind, behavior, entries);
    settings["permissions"][behavior] =
        json!(list.into_iter().map(|(_, entry)| entry).collect::<Vec<_>>());
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent).map_err(|err| format!("{}: {err}", parent.display()))?;
    }
    let text = serde_json::to_string_pretty(&settings).map_err(|err| err.to_string())?;
    std::fs::write(file, text + "\n").map_err(|err| format!("{}: {err}", file.display()))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn rules_mode_and_folders_are_applied_and_unsafe_changes_refused() {
        let temp = tempfile::tempdir().unwrap();
        let workspace = temp.path().join("work");
        let extra = temp.path().join("extra");
        std::fs::create_dir_all(&workspace).unwrap();
        std::fs::create_dir_all(&extra).unwrap();
        let mode = crate::mode::ModeSwitch::default();
        let dirs = crate::added_dirs::AddedDirs::default();
        let targets = Targets {
            mode: Some(&mode),
            dirs: Some(&dirs),
            workspace: &workspace,
            home: None,
        };
        let notes = apply(
            &[
                json!({"type": "addRules", "rules": [{"toolName": "Bash", "ruleContent": "npm test"}],
                       "behavior": "allow", "destination": "localSettings"}),
                json!({"type": "addRules", "rules": [{"toolName": "web_fetch"}],
                       "behavior": "deny", "destination": "session"}),
                json!({"type": "removeRules", "rules": [{"toolName": "web_fetch"}],
                       "behavior": "deny", "destination": "session"}),
                json!({"type": "setMode", "mode": "plan", "destination": "session"}),
                json!({"type": "setMode", "mode": "bypassPermissions", "destination": "session"}),
                json!({"type": "addDirectories", "directories": [extra.display().to_string()],
                       "destination": "session"}),
                json!({"type": "removeDirectories", "directories": ["x"], "destination": "session"}),
                json!({"type": "addRules", "rules": [{"toolName": "Bash"}], "behavior": "maybe",
                       "destination": "session"}),
            ],
            &targets,
        );
        assert!(
            notes[0].starts_with("addRules allow Bash(npm test) in "),
            "{notes:?}"
        );
        assert!(
            notes[4].starts_with("not applied: setMode \"bypassPermissions\""),
            "{notes:?}"
        );
        assert!(
            notes[6].starts_with("not applied: removeDirectories"),
            "{notes:?}"
        );
        assert!(
            notes[7].starts_with("not applied: addRules: behavior"),
            "{notes:?}"
        );
        assert_eq!(
            mode.session_entries(),
            vec![("allow".to_string(), "Bash(npm test)".to_string())]
        );
        assert!(mode.mode().plan);
        assert_eq!(dirs.dirs(), vec![dunce::canonicalize(&extra).unwrap()]);
        let saved: Value = serde_json::from_str(
            &std::fs::read_to_string(workspace.join(".ramharness/settings.local.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(saved, json!({"permissions": {"allow": ["Bash(npm test)"]}}));
    }
}
