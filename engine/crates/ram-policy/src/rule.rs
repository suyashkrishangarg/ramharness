//! JSON rules and the deny-over-ask-over-allow evaluation order.
//!
//! A rule matches a [`PolicyRequest`] when every field it declares matches.
//! `tool` matches the tool name, `*`, or a name ending in `*` as a prefix
//! (`mcp__github__*` is every tool of the `github` MCP server); `domain`
//! matches the host of the call's `url` argument (`example.com` exactly,
//! `*.example.com` any subdomain); `command_prefix` matches the first
//! tokens of a non-compound shell command; `path` is a glob matched against
//! both the workspace-relative and absolute path; `access` matches the
//! resource access mode.
//!
//! Precedence is global: one deny match beats any number of ask and allow
//! matches. An allow rule only applies when it covers every resource the call
//! touches; an allow rule for one file never allows a call that also writes a
//! second file.

use std::path::Path;

use globset::GlobBuilder;
use serde::Deserialize;
use serde::Serialize;

use ram_tools::Resource;
use ram_tools::ResourceAccess;

use crate::engine::PolicyRequest;
use crate::trust::ProjectTrust;

/// The outcome a rule or the mode baseline asks for.
///
/// The ordering is the precedence: `Allow < Ask < Deny`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Decision {
    Allow,
    Ask,
    Deny,
}

impl Decision {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Ask => "ask",
            Self::Deny => "deny",
        }
    }
}

/// Where a rule came from. Project rules are ignored until the project is
/// trusted; managed, user and session rules always apply.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RuleSource {
    /// Organization-managed signed policy (C3.7). Cannot be skipped or overridden.
    Managed,
    #[default]
    User,
    Project,
    Session,
    Suggestion,
}

/// One policy rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub decision: Decision,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command_prefix: Option<Vec<String>>,
    /// The command must be exactly `command_prefix`, with nothing after it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub exact: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The host of the call's `url` argument: `example.com` or `*.example.com`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access: Option<ResourceAccess>,
    #[serde(default)]
    pub source: RuleSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// The result of one rule matching one request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuleMatch {
    pub decision: Decision,
    /// True when the rule covers every resource in the request. Only allow
    /// rules require full coverage; a deny or ask rule applies to a partial
    /// match too.
    pub covers_all: bool,
}

/// A rule that won the precedence check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchedRule {
    pub decision: Decision,
    pub rule: Rule,
}

impl Rule {
    pub fn new(decision: Decision) -> Self {
        Self {
            decision,
            tool: None,
            command_prefix: None,
            exact: false,
            path: None,
            domain: None,
            access: None,
            source: RuleSource::User,
            reason: None,
        }
    }

    pub fn tool(mut self, tool: impl Into<String>) -> Self {
        self.tool = Some(tool.into());
        self
    }

    pub fn command_prefix(mut self, tokens: Vec<String>) -> Self {
        self.command_prefix = Some(tokens);
        self
    }

    /// Matches only the command `tokens`, with no further arguments.
    pub fn exact_command(mut self, tokens: Vec<String>) -> Self {
        self.command_prefix = Some(tokens);
        self.exact = true;
        self
    }

    pub fn path(mut self, pattern: impl Into<String>) -> Self {
        self.path = Some(pattern.into());
        self
    }

    /// Matches a call whose `url` argument has this host (`*.x` for subdomains).
    pub fn domain(mut self, domain: impl Into<String>) -> Self {
        self.domain = Some(domain.into());
        self
    }

    pub fn access(mut self, access: ResourceAccess) -> Self {
        self.access = Some(access);
        self
    }

    pub fn source(mut self, source: RuleSource) -> Self {
        self.source = source;
        self
    }

    pub fn reason(mut self, reason: impl Into<String>) -> Self {
        self.reason = Some(reason.into());
        self
    }

    /// Rejects an empty field or an invalid glob before the rule can run.
    pub fn validate(&self) -> Result<(), RuleError> {
        if let Some(tool) = &self.tool
            && tool.trim().is_empty()
        {
            return Err(RuleError::EmptyField("tool"));
        }
        if let Some(domain) = &self.domain
            && domain.trim_start_matches("*.").trim().is_empty()
        {
            return Err(RuleError::EmptyField("domain"));
        }
        if let Some(prefix) = &self.command_prefix
            && (prefix.is_empty() || prefix.iter().any(|token| token.trim().is_empty()))
        {
            return Err(RuleError::EmptyField("command_prefix"));
        }
        if let Some(pattern) = &self.path {
            if pattern.trim().is_empty() {
                return Err(RuleError::EmptyField("path"));
            }
            GlobBuilder::new(pattern)
                .case_insensitive(cfg!(windows))
                .build()
                .map_err(|error| RuleError::InvalidGlob {
                    pattern: pattern.clone(),
                    message: error.to_string(),
                })?;
        }
        Ok(())
    }

    /// Evaluates this rule against one request.
    ///
    /// An invalid glob returns `None`; [`Self::validate`] is the gate that
    /// keeps an invalid rule out of a [`RuleSet`].
    pub fn evaluate(&self, request: &PolicyRequest, workspace: &Path) -> Option<RuleMatch> {
        if let Some(tool) = &self.tool
            && !tool_matches(tool, &request.tool)
        {
            return None;
        }

        if let Some(domain) = &self.domain
            && !domain_matches(domain, &request.arguments)
        {
            return None;
        }

        if let Some(prefix) = &self.command_prefix {
            let command = request.command.as_ref()?;
            if !command.starts_with(prefix) || (self.exact && command.tokens.len() != prefix.len())
            {
                return None;
            }
            // An allow rule must not cover a compound command: allowing the
            // first command of `cargo test && rm -rf target` would allow the
            // rest too. A deny or ask rule is conservative, so it still
            // applies to the matching first command.
            if command.compound && self.decision == Decision::Allow {
                return None;
            }
        }

        let has_path_criteria = self.path.is_some() || self.access.is_some();
        if !has_path_criteria {
            return Some(RuleMatch {
                decision: self.decision,
                covers_all: true,
            });
        }

        let matcher = match &self.path {
            Some(pattern) => Some(
                GlobBuilder::new(pattern)
                    .case_insensitive(cfg!(windows))
                    .build()
                    .ok()?
                    .compile_matcher(),
            ),
            None => None,
        };

        let mut considered = 0usize;
        let mut matched_any = false;
        let mut matched_all = true;
        for resource in &request.resources {
            let Resource::Path { path, access } = resource else {
                matched_all = false;
                continue;
            };
            considered += 1;
            let path_ok = match &matcher {
                Some(matcher) => path_candidates(path, workspace)
                    .iter()
                    .any(|candidate| matcher.is_match(candidate)),
                None => true,
            };
            let access_ok = self.access.is_none_or(|expected| expected == *access);
            if path_ok && access_ok {
                matched_any = true;
            } else {
                matched_all = false;
            }
        }

        if considered == 0 || !matched_any {
            return None;
        }
        Some(RuleMatch {
            decision: self.decision,
            covers_all: matched_all,
        })
    }
}

/// `*` matches every tool, `prefix*` every tool starting with `prefix`.
fn tool_matches(pattern: &str, tool: &str) -> bool {
    match pattern.strip_suffix('*') {
        Some(prefix) => tool.starts_with(prefix),
        None => pattern == tool,
    }
}

/// Whether the `url` argument's host is `pattern`, or a subdomain of it for
/// `*.pattern`. A call with no `url`, or one that does not parse, matches no
/// domain rule.
fn domain_matches(pattern: &str, arguments: &serde_json::Value) -> bool {
    let Some(host) = arguments
        .get("url")
        .and_then(serde_json::Value::as_str)
        .and_then(|url| url::Url::parse(url.trim()).ok())
        .and_then(|url| url.host_str().map(str::to_ascii_lowercase))
    else {
        return false;
    };
    let host = host.trim_end_matches('.');
    let pattern = pattern.trim().trim_end_matches('.').to_ascii_lowercase();
    match pattern.strip_prefix("*.") {
        Some(parent) => host
            .strip_suffix(parent)
            .is_some_and(|rest| rest.ends_with('.') && rest.len() > 1),
        None => host == pattern,
    }
}

/// A validated list of rules.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RuleSet {
    rules: Vec<Rule>,
}

impl RuleSet {
    pub fn new(rules: Vec<Rule>) -> Self {
        Self { rules }
    }

    pub fn rules(&self) -> &[Rule] {
        &self.rules
    }

    pub fn push(&mut self, rule: Rule) {
        self.rules.push(rule);
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    pub fn len(&self) -> usize {
        self.rules.len()
    }

    pub fn validate(&self) -> Result<(), RuleError> {
        for rule in &self.rules {
            rule.validate()?;
        }
        Ok(())
    }

    /// Parses a JSON array of rules.
    pub fn from_json(value: &serde_json::Value) -> Result<Self, RuleError> {
        if !value.is_array() {
            return Err(RuleError::NotAnArray);
        }
        let rules: Vec<Rule> = serde_json::from_value(value.clone())
            .map_err(|error| RuleError::Json(error.to_string()))?;
        let set = Self::new(rules);
        set.validate()?;
        Ok(set)
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::to_value(&self.rules).unwrap_or(serde_json::Value::Null)
    }

    /// Returns the winning rule, if any.
    ///
    /// Project rules are skipped while the project is not trusted. A deny
    /// match wins over an ask match, which wins over an allow match. An allow
    /// match only counts when it covers every resource in the request.
    pub fn evaluate(
        &self,
        request: &PolicyRequest,
        trust: ProjectTrust,
        workspace: &Path,
    ) -> Option<MatchedRule> {
        let mut best: Option<MatchedRule> = None;
        for rule in &self.rules {
            if rule.source == RuleSource::Project && !trust.allows_project_rules() {
                continue;
            }
            let Some(found) = rule.evaluate(request, workspace) else {
                continue;
            };
            if found.decision == Decision::Allow && !found.covers_all {
                continue;
            }
            let better = match &best {
                None => true,
                Some(current) => found.decision > current.decision,
            };
            if better {
                best = Some(MatchedRule {
                    decision: found.decision,
                    rule: rule.clone(),
                });
            }
        }
        best
    }
}

/// The strings a path glob may match: workspace-relative first, absolute
/// second. Matching both lets a rule say `src/**` or the full path.
fn path_candidates(path: &Path, workspace: &Path) -> Vec<String> {
    let absolute = normalized(path);
    let mut candidates = Vec::new();
    if let Ok(rel) = path.strip_prefix(workspace) {
        candidates.push(normalized(rel));
    } else {
        let can_path = ram_tools::path::canonicalize_best_effort(path);
        let can_ws = ram_tools::path::canonicalize_best_effort(workspace);
        if let Ok(rel) = can_path.strip_prefix(&can_ws) {
            candidates.push(normalized(rel));
        }
    }
    candidates.push(absolute);
    candidates
}

fn normalized(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    if cfg!(windows) {
        text.to_lowercase()
    } else {
        text
    }
}

/// A rule that cannot be parsed or enforced.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RuleError {
    #[error("rule field `{0}` is empty")]
    EmptyField(&'static str),
    #[error("rule glob `{pattern}` is invalid: {message}")]
    InvalidGlob { pattern: String, message: String },
    #[error("rules must be a JSON array")]
    NotAnArray,
    #[error("invalid rule JSON: {0}")]
    Json(String),
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use pretty_assertions::assert_eq;
    use ram_tools::ToolClass;
    use serde_json::json;

    use super::*;
    use crate::engine::CommandSummary;

    fn request(tool: &str, class: ToolClass, resources: Vec<Resource>) -> PolicyRequest {
        PolicyRequest::new("call-1", tool, class).with_resources(resources)
    }

    fn path(value: &str, access: ResourceAccess) -> Resource {
        Resource::path(PathBuf::from(value), access)
    }

    #[test]
    fn decision_order_is_deny_over_ask_over_allow() {
        assert!(Decision::Deny > Decision::Ask);
        assert!(Decision::Ask > Decision::Allow);
    }

    #[test]
    fn a_deny_rule_beats_an_allow_rule() {
        let set = RuleSet::new(vec![
            Rule::new(Decision::Allow).tool("edit"),
            Rule::new(Decision::Deny).tool("edit"),
        ]);
        let workspace = Path::new("/work");
        let matched = set
            .evaluate(
                &request("edit", ToolClass::Write, Vec::new()),
                ProjectTrust::Trusted,
                workspace,
            )
            .expect("a match");
        assert_eq!(matched.decision, Decision::Deny);
    }

    #[test]
    fn an_ask_rule_beats_an_allow_rule() {
        let set = RuleSet::new(vec![
            Rule::new(Decision::Allow).tool("bash"),
            Rule::new(Decision::Ask).tool("bash"),
        ]);
        let workspace = Path::new("/work");
        let matched = set
            .evaluate(
                &request("bash", ToolClass::Exec, Vec::new()),
                ProjectTrust::Trusted,
                workspace,
            )
            .expect("a match");
        assert_eq!(matched.decision, Decision::Ask);
    }

    #[test]
    fn a_deny_rule_beats_an_ask_rule() {
        let set = RuleSet::new(vec![
            Rule::new(Decision::Ask).tool("bash"),
            Rule::new(Decision::Deny).tool("bash"),
        ]);
        let workspace = Path::new("/work");
        let matched = set
            .evaluate(
                &request("bash", ToolClass::Exec, Vec::new()),
                ProjectTrust::Trusted,
                workspace,
            )
            .expect("a match");
        assert_eq!(matched.decision, Decision::Deny);
    }

    #[test]
    fn an_allow_rule_for_one_path_does_not_cover_a_second_path() {
        let set = RuleSet::new(vec![
            Rule::new(Decision::Allow)
                .path("src/**")
                .access(ResourceAccess::Write),
        ]);
        let workspace = Path::new("/work");
        let matched = set.evaluate(
            &request(
                "edit",
                ToolClass::Write,
                vec![
                    path("/work/src/a.rs", ResourceAccess::Write),
                    path("/work/outside/b.rs", ResourceAccess::Write),
                ],
            ),
            ProjectTrust::Trusted,
            workspace,
        );
        assert_eq!(matched, None);
    }

    #[test]
    fn an_allow_rule_covers_every_matching_path() {
        let set = RuleSet::new(vec![
            Rule::new(Decision::Allow)
                .path("src/**")
                .access(ResourceAccess::Write),
        ]);
        let workspace = Path::new("/work");
        let matched = set
            .evaluate(
                &request(
                    "edit",
                    ToolClass::Write,
                    vec![
                        path("/work/src/a.rs", ResourceAccess::Write),
                        path("/work/src/nested/b.rs", ResourceAccess::Write),
                    ],
                ),
                ProjectTrust::Trusted,
                workspace,
            )
            .expect("a match");
        assert_eq!(matched.decision, Decision::Allow);
    }

    #[test]
    fn a_partial_deny_still_applies() {
        let set = RuleSet::new(vec![Rule::new(Decision::Deny).path("secrets/**")]);
        let workspace = Path::new("/work");
        let matched = set
            .evaluate(
                &request(
                    "edit",
                    ToolClass::Write,
                    vec![
                        path("/work/src/a.rs", ResourceAccess::Write),
                        path("/work/secrets/key", ResourceAccess::Read),
                    ],
                ),
                ProjectTrust::Trusted,
                workspace,
            )
            .expect("a match");
        assert_eq!(matched.decision, Decision::Deny);
    }

    #[test]
    fn a_command_prefix_matches_only_that_command() {
        let set = RuleSet::new(vec![
            Rule::new(Decision::Allow)
                .tool("bash")
                .command_prefix(vec!["cargo".to_string(), "test".to_string()]),
        ]);
        let workspace = Path::new("/work");
        let allowed = PolicyRequest::new("call-1", "bash", ToolClass::Exec)
            .with_command(CommandSummary::parse("cargo test --all"));
        assert!(
            set.evaluate(&allowed, ProjectTrust::Trusted, workspace)
                .is_some()
        );
        let other = PolicyRequest::new("call-2", "bash", ToolClass::Exec)
            .with_command(CommandSummary::parse("cargo publish"));
        assert_eq!(set.evaluate(&other, ProjectTrust::Trusted, workspace), None);
    }

    #[test]
    fn a_compound_command_never_matches_a_prefix_rule() {
        let set = RuleSet::new(vec![
            Rule::new(Decision::Allow)
                .tool("bash")
                .command_prefix(vec!["cargo".to_string(), "test".to_string()]),
        ]);
        let workspace = Path::new("/work");
        let compound = PolicyRequest::new("call-1", "bash", ToolClass::Exec)
            .with_command(CommandSummary::parse("cargo test && rm -rf target"));
        assert_eq!(
            set.evaluate(&compound, ProjectTrust::Trusted, workspace),
            None
        );
    }

    #[test]
    fn a_deny_prefix_rule_still_matches_a_compound_command() {
        let set = RuleSet::new(vec![
            Rule::new(Decision::Deny)
                .tool("bash")
                .command_prefix(vec!["git".to_string(), "push".to_string()]),
        ]);
        let workspace = Path::new("/work");
        let compound = PolicyRequest::new("call-1", "bash", ToolClass::Exec)
            .with_command(CommandSummary::parse("git push && rm -rf target"));
        let matched = set
            .evaluate(&compound, ProjectTrust::Trusted, workspace)
            .expect("a match");
        assert_eq!(matched.decision, Decision::Deny);
    }

    #[test]
    fn project_rules_are_ignored_until_the_project_is_trusted() {
        let set = RuleSet::new(vec![
            Rule::new(Decision::Allow)
                .tool("bash")
                .source(RuleSource::Project),
        ]);
        let workspace = Path::new("/work");
        let exec = request("bash", ToolClass::Exec, Vec::new());
        assert_eq!(set.evaluate(&exec, ProjectTrust::Unknown, workspace), None);
        assert!(
            set.evaluate(&exec, ProjectTrust::Trusted, workspace)
                .is_some()
        );
    }

    #[test]
    fn user_rules_apply_even_when_the_project_is_untrusted() {
        let set = RuleSet::new(vec![Rule::new(Decision::Allow).tool("bash")]);
        let workspace = Path::new("/work");
        assert!(
            set.evaluate(
                &request("bash", ToolClass::Exec, Vec::new()),
                ProjectTrust::Untrusted,
                workspace,
            )
            .is_some()
        );
    }

    #[test]
    fn rules_round_trip_through_json() {
        let value = json!([
            {
                "decision": "deny",
                "tool": "bash",
                "command_prefix": ["git", "push"],
                "source": "user",
                "reason": "pushing is the owner's call"
            },
            {
                "decision": "allow",
                "path": "src/**",
                "access": "write",
                "source": "user"
            }
        ]);
        let set = RuleSet::from_json(&value).expect("valid rules");
        assert_eq!(set.len(), 2);
        assert_eq!(set.to_json(), value);
    }

    #[test]
    fn non_array_json_is_rejected() {
        assert_eq!(
            RuleSet::from_json(&json!({ "decision": "allow" })),
            Err(RuleError::NotAnArray)
        );
    }

    #[test]
    fn an_empty_field_is_rejected() {
        let set = RuleSet::new(vec![Rule::new(Decision::Allow).tool("")]);
        assert_eq!(set.validate(), Err(RuleError::EmptyField("tool")));
    }

    #[test]
    fn an_invalid_glob_is_rejected() {
        let set = RuleSet::new(vec![Rule::new(Decision::Allow).path("[")]);
        assert!(matches!(set.validate(), Err(RuleError::InvalidGlob { .. })));
    }
}
