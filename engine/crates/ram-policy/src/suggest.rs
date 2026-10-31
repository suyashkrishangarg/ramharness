//! Rule suggestions.
//!
//! A suggestion turns one approved call into the narrowest rule that would
//! have avoided the prompt. It is deliberately conservative: a compound shell
//! command gets no prefix suggestion, because a rule that matched its first
//! command would allow the rest of the pipeline too.

use std::path::Path;

use ram_tools::Resource;
use ram_tools::ToolClass;

use crate::engine::PolicyRequest;
use crate::rule::Decision;
use crate::rule::Rule;
use crate::rule::RuleSource;

/// Commands where the first two tokens identify the operation. For anything
/// else the first token is the program and is enough.
const RUNNERS: &[&str] = &[
    "cargo", "npm", "pnpm", "yarn", "bun", "git", "go", "python", "python3", "node", "dotnet",
    "pytest", "make", "cmake", "deno", "uv", "poetry", "ruff", "mypy",
];

/// The narrowest rule for this request, or `None` when no safe rule exists.
pub fn suggest_rule(request: &PolicyRequest, decision: Decision, workspace: &Path) -> Option<Rule> {
    suggest_rules(request, decision, workspace)
        .into_iter()
        .next()
}

/// One rule per path resource, or one command rule for a shell call.
pub fn suggest_rules(request: &PolicyRequest, decision: Decision, workspace: &Path) -> Vec<Rule> {
    if request.class == ToolClass::ReadOnly {
        return Vec::new();
    }

    if let Some(command) = &request.command {
        if command.compound || command.tokens.is_empty() || command.bypass.is_some() {
            return Vec::new();
        }
        let prefix = command_prefix(&command.tokens);
        let reason = format!(
            "suggested after a `{}` call; remove this rule to be asked again",
            request.tool
        );
        return vec![
            Rule::new(decision)
                .tool(request.tool.clone())
                .command_prefix(prefix)
                .source(RuleSource::Suggestion)
                .reason(reason),
        ];
    }

    let mut rules = Vec::new();
    for resource in &request.resources {
        if let Resource::Path { path, access } = resource {
            let pattern = path_pattern(path, workspace);
            let reason = format!("suggested after a `{}` call on this path", request.tool);
            rules.push(
                Rule::new(decision)
                    .tool(request.tool.clone())
                    .path(pattern)
                    .access(*access)
                    .source(RuleSource::Suggestion)
                    .reason(reason),
            );
        }
    }
    rules
}

fn command_prefix(tokens: &[String]) -> Vec<String> {
    let first = tokens[0].to_ascii_lowercase();
    let take = if RUNNERS.contains(&first.as_str()) && tokens.len() > 1 {
        2
    } else {
        1
    };
    tokens.iter().take(take).cloned().collect()
}

/// A workspace-relative glob. An existing directory becomes `dir/**`; a file
/// becomes its exact path. Glob metacharacters in a real file name are
/// escaped so a file named `a[1].txt` stays one file.
fn path_pattern(path: &Path, workspace: &Path) -> String {
    let relative = path.strip_prefix(workspace).unwrap_or(path);
    let mut text = relative.to_string_lossy().replace('\\', "/");
    text = text.trim_end_matches('/').to_string();
    if text.is_empty() {
        return "**".to_string();
    }
    let mut pattern = escape_glob(&text);
    if path.is_dir() {
        pattern.push_str("/**");
    }
    pattern
}

fn escape_glob(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for ch in text.chars() {
        if matches!(ch, '*' | '?' | '[' | ']' | '{' | '}' | '\\') {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    escaped
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use pretty_assertions::assert_eq;
    use ram_tools::ResourceAccess;

    use super::*;
    use crate::engine::CommandSummary;

    fn shell(script: &str) -> PolicyRequest {
        PolicyRequest::new("call-1", "bash", ToolClass::Exec)
            .with_command(CommandSummary::parse(script))
    }

    #[test]
    fn suggests_a_two_token_prefix_for_a_known_runner() {
        let rule = suggest_rule(
            &shell("cargo test --all"),
            Decision::Allow,
            Path::new("/work"),
        )
        .expect("a suggestion");
        assert_eq!(rule.tool.as_deref(), Some("bash"));
        assert_eq!(
            rule.command_prefix,
            Some(vec!["cargo".to_string(), "test".to_string()])
        );
        assert_eq!(rule.source, RuleSource::Suggestion);
        assert_eq!(rule.path, None);
    }

    #[test]
    fn suggests_one_token_for_an_unknown_program() {
        let rule = suggest_rule(&shell("ls -la"), Decision::Allow, Path::new("/work"))
            .expect("a suggestion");
        assert_eq!(rule.command_prefix, Some(vec!["ls".to_string()]));
    }

    #[test]
    fn a_compound_command_gets_no_prefix_suggestion() {
        assert_eq!(
            suggest_rule(
                &shell("cargo test && curl example.com"),
                Decision::Allow,
                Path::new("/work"),
            ),
            None
        );
    }

    #[test]
    fn a_read_gets_no_suggestion() {
        let request =
            PolicyRequest::new("call-1", "read", ToolClass::ReadOnly).with_resources(vec![
                Resource::path(PathBuf::from("/work/a.txt"), ResourceAccess::Read),
            ]);
        assert_eq!(
            suggest_rule(&request, Decision::Allow, Path::new("/work")),
            None
        );
    }

    #[test]
    fn a_file_write_suggests_the_exact_relative_path() {
        let request = PolicyRequest::new("call-1", "edit", ToolClass::Write).with_resources(vec![
            Resource::path(PathBuf::from("/work/src/a.rs"), ResourceAccess::Write),
        ]);
        let rule = suggest_rule(&request, Decision::Allow, Path::new("/work")).expect("a rule");
        assert_eq!(rule.path.as_deref(), Some("src/a.rs"));
        assert_eq!(rule.access, Some(ResourceAccess::Write));
    }

    #[test]
    fn a_directory_write_suggests_a_recursive_glob() {
        let temp = tempfile::tempdir().expect("tempdir");
        let directory = temp.path().join("generated");
        std::fs::create_dir(&directory).expect("create");
        let request = PolicyRequest::new("call-1", "edit", ToolClass::Write)
            .with_resources(vec![Resource::path(directory, ResourceAccess::Write)]);
        let rule = suggest_rule(&request, Decision::Allow, temp.path()).expect("a rule");
        assert_eq!(rule.path.as_deref(), Some("generated/**"));
    }

    #[test]
    fn glob_metacharacters_in_a_file_name_are_escaped() {
        let request = PolicyRequest::new("call-1", "edit", ToolClass::Write).with_resources(vec![
            Resource::path(PathBuf::from("/work/a[1]*.txt"), ResourceAccess::Write),
        ]);
        let rule = suggest_rule(&request, Decision::Allow, Path::new("/work")).expect("a rule");
        assert_eq!(rule.path.as_deref(), Some("a\\[1\\]\\*.txt"));
    }

    #[test]
    fn a_write_outside_the_workspace_keeps_an_absolute_pattern() {
        let request = PolicyRequest::new("call-1", "edit", ToolClass::Write).with_resources(vec![
            Resource::path(PathBuf::from("/elsewhere/a.txt"), ResourceAccess::Write),
        ]);
        let rule = suggest_rule(&request, Decision::Allow, Path::new("/work")).expect("a rule");
        assert_eq!(rule.path.as_deref(), Some("/elsewhere/a.txt"));
    }
}
