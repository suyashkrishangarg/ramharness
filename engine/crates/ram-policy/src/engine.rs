//! The policy engine: one decision per prepared call.
//!
//! Evaluation order is fixed and every step fails closed:
//!
//! 1. A protected path is denied even inside the workspace.
//! 2. Executable project configuration is denied until the project is trusted.
//! 3. Rules decide, with deny over ask over allow.
//! 4. The permission mode supplies the baseline.

use std::path::Path;
use std::path::PathBuf;

use ram_tools::Resource;
use ram_tools::ToolAction;
use ram_tools::ToolClass;
use ram_tools::ToolPlan;
use ram_tools::path::ProtectedPaths;
use ram_tools::path::Workspace;
use ram_tools::shell::ShellKind;
use serde_json::Value;

use crate::capability::CapabilityToken;
use crate::classifier::ShellBypass;
use crate::classifier::ShellClassifier;
use crate::journal::DecisionLog;
use crate::journal::PolicyDecisionRecord;
use crate::journal::current_time_ms;
use crate::managed::VerifiedManagedPolicy;
use crate::mode::PermissionMode;
pub use crate::rule::Decision;
use crate::rule::MatchedRule;
use crate::rule::Rule;
use crate::rule::RuleSet;
use crate::rule::RuleSource;
use crate::suggest::suggest_rule;
use crate::trust::ProjectTrust;

/// A prepared call as the policy engine sees it.
#[derive(Debug, Clone)]
pub struct PolicyRequest {
    pub call_id: String,
    pub tool: String,
    pub class: ToolClass,
    pub resources: Vec<Resource>,
    /// Parsed shell command, when the call runs a script.
    pub command: Option<CommandSummary>,
    /// The model's original JSON arguments.
    pub arguments: Value,
    /// Nobody is asked about this call: it changes nothing, and what it reads
    /// is public (a web search). Rules and a managed policy still count.
    pub free: bool,
}

/// A best-effort view of a shell script for command-prefix rules.
///
/// The parser is deliberately conservative: a script with a control operator
/// (`&&`, `||`, `;`, `|`, a newline, a redirection, a backtick or `$(`) is
/// marked `compound` and never matches a prefix rule. A rule that allowed the
/// first command of a pipeline would allow the whole pipeline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandSummary {
    pub tokens: Vec<String>,
    pub compound: bool,
    pub bypass: Option<ShellBypass>,
}

impl CommandSummary {
    pub fn parse(script: &str) -> Self {
        Self::parse_shell(script, ShellKind::Bash)
    }

    pub fn parse_shell(script: &str, shell: ShellKind) -> Self {
        let classification = ShellClassifier::classify(script, shell);
        if let Some(bypass) = classification.bypass {
            return Self {
                tokens: classification.normalized_tokens,
                compound: true,
                bypass: Some(bypass),
            };
        }

        let mut tokens = Vec::new();
        let mut current = String::new();
        let mut quote: Option<char> = None;
        let mut escaped = false;
        let mut compound = classification.is_compound;
        let mut chars = script.chars().peekable();

        while let Some(ch) = chars.next() {
            if escaped {
                current.push(ch);
                escaped = false;
                continue;
            }
            match quote {
                Some(open) if ch == open => quote = None,
                Some(_) => current.push(ch),
                None => match ch {
                    '\'' | '"' => quote = Some(ch),
                    '\\' => match chars.peek() {
                        // Preserve a Windows path separator. A backslash only
                        // escapes a quote, whitespace or another backslash.
                        Some(next) if next.is_whitespace() || matches!(next, '\'' | '"' | '\\') => {
                            escaped = true;
                        }
                        _ => current.push('\\'),
                    },
                    '`' => {
                        compound = true;
                        current.push(ch);
                    }
                    '$' if chars.peek() == Some(&'(') => {
                        compound = true;
                        current.push(ch);
                    }
                    '&' | '|' | ';' | '\n' | '\r' => {
                        compound = true;
                        if !current.is_empty() {
                            tokens.push(std::mem::take(&mut current));
                        }
                    }
                    '>' | '<' => {
                        compound = true;
                        current.push(ch);
                    }
                    ch if ch.is_whitespace() => {
                        if !current.is_empty() {
                            tokens.push(std::mem::take(&mut current));
                        }
                    }
                    _ => current.push(ch),
                },
            }
        }
        if !current.is_empty() {
            tokens.push(current);
        }
        Self {
            tokens,
            compound,
            bypass: None,
        }
    }

    pub fn starts_with(&self, prefix: &[String]) -> bool {
        !prefix.is_empty()
            && self.tokens.len() >= prefix.len()
            && self
                .tokens
                .iter()
                .zip(prefix)
                .all(|(actual, expected)| actual == expected)
    }
}

/// One argument, short enough to read in a question.
fn cut(value: &str) -> String {
    const MOST: usize = 400;
    match value.char_indices().nth(MOST) {
        Some((at, _)) => format!("{}…", &value[..at]),
        None => value.to_string(),
    }
}

impl PolicyRequest {
    pub fn new(call_id: impl Into<String>, tool: impl Into<String>, class: ToolClass) -> Self {
        Self {
            call_id: call_id.into(),
            tool: tool.into(),
            class,
            resources: Vec::new(),
            command: None,
            arguments: Value::Null,
            free: false,
        }
    }

    pub fn with_resources(mut self, resources: Vec<Resource>) -> Self {
        self.resources = resources;
        self
    }

    pub fn with_command(mut self, command: CommandSummary) -> Self {
        self.command = Some(command);
        self
    }

    pub fn with_arguments(mut self, arguments: Value) -> Self {
        self.arguments = arguments;
        self
    }

    /// See [`Self::free`].
    pub fn with_free(mut self, free: bool) -> Self {
        self.free = free;
        self
    }

    /// Builds a request from a dispatcher plan.
    ///
    /// The plan has already canonicalized paths and checked sandbox
    /// confinement; the policy engine only decides whether to allow it.
    pub fn from_plan(plan: &ToolPlan, arguments: Value) -> Self {
        let command = match &plan.action {
            ToolAction::Shell(request) => Some(CommandSummary::parse_shell(
                &request.script,
                request.shell.kind,
            )),
            _ => None,
        };
        Self {
            call_id: plan.call_id.clone(),
            tool: plan.tool.clone(),
            class: plan.class,
            resources: plan.resources.clone(),
            command,
            arguments,
            free: false,
        }
    }

    /// A short, model- and user-visible description of the call.
    pub fn summary(&self) -> String {
        if let Some(command) = &self.command {
            // As it was written: whoever approves it must see the quotes and
            // operators, which the parsed words have lost.
            let written = self.arguments.get("command").and_then(Value::as_str);
            let rendered = match written.map(str::trim) {
                Some(written) if !written.is_empty() => written.to_string(),
                _ => command.tokens.join(" "),
            };
            if rendered.is_empty() {
                return format!("run {}", self.tool);
            }
            return format!("run `{rendered}`");
        }
        if let Some(path) = self.resources.iter().find_map(Resource::path_ref) {
            return format!("{} {}", self.tool, path.display());
        }
        // Whoever approves it must see what it is about: the address, the
        // search, or what a connector is told.
        for key in ["url", "query"] {
            if let Some(value) = self.arguments.get(key).and_then(Value::as_str) {
                return format!("{} {}", self.tool, cut(value));
            }
        }
        let mut text = self.tool.clone();
        for (key, value) in self.arguments.as_object().into_iter().flatten() {
            let value = value
                .as_str()
                .map_or_else(|| value.to_string(), str::to_string);
            text.push_str(&format!("\n{key}: {}", cut(&value)));
        }
        text
    }
}

/// Everything the engine needs to decide.
#[derive(Debug, Clone)]
pub struct PolicyConfig {
    pub mode: PermissionMode,
    pub workspace: PathBuf,
    pub rules: RuleSet,
    pub trust: ProjectTrust,
    /// Whether a sandbox backend is selected. Without one, automatic writes
    /// become asks.
    pub sandboxed: bool,
    /// Explicit opt-in for [`PermissionMode::DangerFullAccess`].
    pub allow_full_access: bool,
    /// Full access is meant literally: nothing is protected, and neither
    /// trust nor a sandbox is needed. Rules and a managed policy still
    /// apply. Off, full access means everything the sandbox allows.
    pub unconfined: bool,
    /// The chat has no project: its folder holds only what the agent made, so
    /// a sandboxed command is not asked about. Never read from the folder
    /// itself; the program that starts the session says so.
    pub no_project: bool,
    /// Optional verified organization-managed policy (C3.7).
    pub managed: Option<VerifiedManagedPolicy>,
}

impl PolicyConfig {
    pub fn new(workspace: impl Into<PathBuf>, mode: PermissionMode) -> Self {
        let workspace = workspace.into();
        let workspace = std::fs::canonicalize(&workspace).unwrap_or(workspace);
        Self {
            mode,
            workspace,
            rules: RuleSet::default(),
            trust: ProjectTrust::Unknown,
            sandboxed: true,
            allow_full_access: false,
            unconfined: false,
            no_project: false,
            managed: None,
        }
    }

    pub fn with_rules(mut self, rules: RuleSet) -> Self {
        self.rules = rules;
        self
    }

    pub fn with_trust(mut self, trust: ProjectTrust) -> Self {
        self.trust = trust;
        self
    }

    pub fn with_sandboxed(mut self, sandboxed: bool) -> Self {
        self.sandboxed = sandboxed;
        self
    }

    pub fn with_full_access(mut self, allowed: bool) -> Self {
        self.allow_full_access = allowed;
        self
    }

    pub fn with_unconfined(mut self, unconfined: bool) -> Self {
        self.unconfined = unconfined;
        self
    }

    /// See [`Self::no_project`].
    pub fn with_no_project(mut self, no_project: bool) -> Self {
        self.no_project = no_project;
        self
    }

    pub fn with_managed(mut self, managed: VerifiedManagedPolicy) -> Self {
        self.managed = Some(managed);
        self
    }
}

/// A policy decision with a human-readable reason.
#[derive(Debug, Clone, PartialEq)]
pub struct PolicyDecision {
    pub decision: Decision,
    pub reason: String,
    /// The rule that produced the decision, when a rule matched.
    pub rule: Option<Rule>,
    /// A rule the user could add after seeing this decision.
    pub suggestion: Option<Rule>,
    /// Capability token attached when the call is allowed.
    pub token: Option<CapabilityToken>,
}

impl PolicyDecision {
    pub fn allow(reason: impl Into<String>) -> Self {
        Self {
            decision: Decision::Allow,
            reason: reason.into(),
            rule: None,
            suggestion: None,
            token: None,
        }
    }

    pub fn ask(reason: impl Into<String>) -> Self {
        Self {
            decision: Decision::Ask,
            reason: reason.into(),
            rule: None,
            suggestion: None,
            token: None,
        }
    }

    pub fn deny(reason: impl Into<String>) -> Self {
        Self {
            decision: Decision::Deny,
            reason: reason.into(),
            rule: None,
            suggestion: None,
            token: None,
        }
    }

    pub fn is_allowed(&self) -> bool {
        self.decision == Decision::Allow
    }

    pub fn requires_approval(&self) -> bool {
        self.decision == Decision::Ask
    }

    pub fn is_denied(&self) -> bool {
        self.decision == Decision::Deny
    }
}

/// A configuration the engine refuses to enforce.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PolicyError {
    #[error("danger-full-access requires an explicit opt-in")]
    FullAccessNotAllowed,
    #[error("danger-full-access requires a sandbox backend")]
    FullAccessWithoutSandbox,
    #[error("managed policy locks mode to {locked}, cannot use {requested}")]
    ManagedLockViolation { requested: String, locked: String },
    #[error("managed policy disables feature {0:?}")]
    ManagedFeatureDisabled(String),
    #[error("invalid policy rule: {0}")]
    InvalidRule(String),
    #[error("invalid workspace: {0}")]
    InvalidWorkspace(String),
}

/// Evaluates prepared calls against modes, rules, protected paths and trust.
#[derive(Debug)]
pub struct PolicyEngine {
    mode: PermissionMode,
    rules: RuleSet,
    protected: ProtectedPaths,
    workspace: PathBuf,
    trust: ProjectTrust,
    sandboxed: bool,
    unconfined: bool,
    no_project: bool,
    managed: Option<VerifiedManagedPolicy>,
    capability_secret: [u8; 32],
    decision_log: DecisionLog,
}

impl PolicyEngine {
    pub fn new(config: PolicyConfig) -> Result<Self, PolicyError> {
        let mut rules = config.rules;
        if let Some(managed) = &config.managed {
            if let Some(locked) = managed.lock_mode()
                && config.mode.exceeds(locked)
            {
                return Err(PolicyError::ManagedLockViolation {
                    requested: config.mode.as_str().to_string(),
                    locked: locked.as_str().to_string(),
                });
            }
            if config.mode == PermissionMode::DangerFullAccess
                && managed.is_feature_disabled("danger_full_access")
            {
                return Err(PolicyError::ManagedFeatureDisabled(
                    "danger_full_access".to_string(),
                ));
            }
            for rule in managed.rules() {
                rules.push(rule.clone());
            }
        }
        rules
            .validate()
            .map_err(|error| PolicyError::InvalidRule(error.to_string()))?;
        if config.mode == PermissionMode::DangerFullAccess {
            if !config.allow_full_access {
                return Err(PolicyError::FullAccessNotAllowed);
            }
            if !config.sandboxed && !config.unconfined {
                return Err(PolicyError::FullAccessWithoutSandbox);
            }
        }
        let workspace = Workspace::new(&config.workspace)
            .map_err(|failure| PolicyError::InvalidWorkspace(failure.message))?;
        let unconfined = config.unconfined && config.mode == PermissionMode::DangerFullAccess;
        let mut protected = ProtectedPaths::new(workspace.root());
        if unconfined {
            protected = protected.lifted();
        }

        let mut capability_secret = [0u8; 32];
        let ws_str = workspace.root().to_string_lossy();
        let hash = blake3::hash(format!("{ws_str}:{:?}", config.mode).as_bytes());
        capability_secret.copy_from_slice(hash.as_bytes());

        Ok(Self {
            mode: config.mode,
            rules,
            protected,
            workspace: workspace.root().to_path_buf(),
            trust: config.trust,
            sandboxed: config.sandboxed,
            unconfined,
            no_project: config.no_project,
            managed: config.managed,
            capability_secret,
            decision_log: DecisionLog::new(),
        })
    }

    pub fn mode(&self) -> PermissionMode {
        self.mode
    }

    pub fn trust(&self) -> ProjectTrust {
        self.trust
    }

    pub fn managed(&self) -> Option<&VerifiedManagedPolicy> {
        self.managed.as_ref()
    }

    pub fn policy_hash(&self) -> Option<&str> {
        self.managed
            .as_ref()
            .map(VerifiedManagedPolicy::policy_hash)
    }

    /// A copy with `rules` added to its own, such as session rules from a
    /// PermissionRequest hook's `updatedPermissions`. The copy preserves any
    /// active managed policy and its decision log starts empty.
    pub fn with_added_rules(&self, rules: impl IntoIterator<Item = Rule>) -> Self {
        let mut set = self.rules.clone();
        for rule in rules {
            set.push(rule);
        }
        Self {
            mode: self.mode,
            rules: set,
            protected: self.protected.clone(),
            workspace: self.workspace.clone(),
            trust: self.trust,
            sandboxed: self.sandboxed,
            unconfined: self.unconfined,
            no_project: self.no_project,
            managed: self.managed.clone(),
            capability_secret: self.capability_secret,
            decision_log: DecisionLog::new(),
        }
    }

    pub fn rules(&self) -> &RuleSet {
        &self.rules
    }

    pub fn workspace(&self) -> &Path {
        &self.workspace
    }

    pub fn protected(&self) -> &ProtectedPaths {
        &self.protected
    }

    pub fn capability_secret(&self) -> &[u8; 32] {
        &self.capability_secret
    }

    pub fn decision_log(&self) -> &DecisionLog {
        &self.decision_log
    }

    /// Decides one prepared call, attaching an unforgeable capability token
    /// on allow and logging the decision event.
    pub fn evaluate(&self, request: &PolicyRequest) -> PolicyDecision {
        let mut decision = self.evaluate_internal(request);

        if decision.decision == Decision::Allow {
            let token = CapabilityToken::mint(
                &request.call_id,
                &request.tool,
                request.class,
                request.resources.clone(),
                60_000,
                &self.capability_secret,
            );
            decision.token = Some(token);
        }

        self.decision_log.record(PolicyDecisionRecord {
            call_id: request.call_id.clone(),
            tool: request.tool.clone(),
            class: request.class,
            decision: decision.decision,
            reason: decision.reason.clone(),
            rule: decision.rule.clone(),
            token: decision.token.clone(),
            timestamp_ms: current_time_ms(),
        });

        decision
    }

    fn evaluate_internal(&self, request: &PolicyRequest) -> PolicyDecision {
        // These commands get around a sandbox or a rule: with neither to get
        // around, they are commands like any other.
        let guarded = !self.unconfined || self.managed.is_some() || !self.rules.is_empty();
        if guarded && let Some(bypass) = request.command.as_ref().and_then(|c| c.bypass.as_ref()) {
            return PolicyDecision::deny(format!("rejected shell execution: {bypass}"));
        }

        if let Some(feature) = self
            .managed
            .as_ref()
            .and_then(|managed| managed.blocked_feature_for(request))
        {
            return PolicyDecision::deny(format!("managed policy disables feature {feature:?}"));
        }

        for resource in &request.resources {
            if let Some(path) = resource.path_ref()
                && self.protected.is_protected(path)
            {
                return PolicyDecision::deny(format!(
                    "{} is a protected path and can never be touched",
                    path.display()
                ));
            }
        }

        if (request.class == ToolClass::Exec
            || request.class == ToolClass::Hook
            || request.class == ToolClass::Plugin
            || request.class == ToolClass::Mcp)
            && !self.unconfined
            && !self.trust.allows_exec()
        {
            return PolicyDecision::deny(format!(
                "the project is {}; executable and extension calls need an explicit trust decision",
                self.trust.as_str()
            ));
        }

        if let Some(matched) = self.rules.evaluate(request, self.trust, &self.workspace) {
            return self.decision_from_rule(request, matched);
        }

        self.baseline(request)
    }

    /// The rule a user could add to stop being asked about this call.
    pub fn suggest_allow_rule(&self, request: &PolicyRequest) -> Option<Rule> {
        suggest_rule(request, Decision::Allow, &self.workspace)
    }

    fn decision_from_rule(&self, request: &PolicyRequest, matched: MatchedRule) -> PolicyDecision {
        let reason = matched
            .rule
            .reason
            .clone()
            .unwrap_or_else(|| rule_reason(&matched.rule, matched.decision));
        let suggestion = if matched.decision == Decision::Ask {
            self.suggest_allow_rule(request)
        } else {
            None
        };
        PolicyDecision {
            decision: matched.decision,
            reason,
            rule: Some(matched.rule),
            suggestion,
            token: None,
        }
    }

    fn baseline(&self, request: &PolicyRequest) -> PolicyDecision {
        let (decision, reason) = match self.mode {
            _ if request.free => (
                Decision::Allow,
                "what is found on the web may be read without approval",
            ),
            PermissionMode::ReadOnly => match request.class {
                ToolClass::ReadOnly => (Decision::Allow, "read-only mode allows reads"),
                ToolClass::Write
                | ToolClass::Exec
                | ToolClass::Mcp
                | ToolClass::Hook
                | ToolClass::Plugin
                | ToolClass::Forge
                | ToolClass::Browser => (
                    Decision::Ask,
                    "read-only mode requires approval for writes, commands, and extensions",
                ),
            },
            PermissionMode::WorkspaceWrite => match request.class {
                ToolClass::ReadOnly => (Decision::Allow, "workspace-write mode allows reads"),
                ToolClass::Write | ToolClass::Forge => {
                    if !self.paths_inside_workspace(request) {
                        (Decision::Ask, "the write is outside the workspace")
                    } else if self.sandboxed {
                        (
                            Decision::Allow,
                            "workspace-write mode allows writes inside the workspace",
                        )
                    } else {
                        (
                            Decision::Ask,
                            "without a sandbox, workspace writes require approval",
                        )
                    }
                }
                ToolClass::Exec if self.no_project && self.sandboxed => (
                    Decision::Allow,
                    "without a project, the sandbox holds the command",
                ),
                ToolClass::Exec => (
                    Decision::Ask,
                    "workspace-write mode requires approval for commands",
                ),
                ToolClass::Mcp | ToolClass::Hook | ToolClass::Plugin | ToolClass::Browser => (
                    Decision::Ask,
                    "workspace-write mode requires approval for extension and browser calls",
                ),
            },
            PermissionMode::DangerFullAccess => {
                (Decision::Allow, "danger-full-access allows every call")
            }
        };

        let suggestion = if decision == Decision::Ask {
            self.suggest_allow_rule(request)
        } else {
            None
        };
        PolicyDecision {
            decision,
            reason: reason.to_string(),
            rule: None,
            suggestion,
            token: None,
        }
    }

    /// True when every path resource is inside the workspace. A write with no
    /// path resource is not provably inside, so it returns false.
    fn paths_inside_workspace(&self, request: &PolicyRequest) -> bool {
        let mut saw_path = false;
        for resource in &request.resources {
            if let Some(path) = resource.path_ref() {
                saw_path = true;
                let canonical = ram_tools::path::canonicalize_best_effort(path);
                if !canonical.starts_with(&self.workspace) && !path.starts_with(&self.workspace) {
                    return false;
                }
            }
        }
        saw_path
    }
}

fn rule_reason(rule: &Rule, decision: Decision) -> String {
    let source = match rule.source {
        RuleSource::Managed => "a managed organization policy rule",
        RuleSource::User => "a user rule",
        RuleSource::Project => "a project rule",
        RuleSource::Session => "a session rule",
        RuleSource::Suggestion => "a suggested rule",
    };
    match decision {
        Decision::Allow => format!("{source} allows this call"),
        Decision::Ask => format!("{source} requires approval for this call"),
        Decision::Deny => format!("{source} denies this call"),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use pretty_assertions::assert_eq;
    use ram_tools::ResourceAccess;
    use serde_json::json;

    use super::*;
    use crate::rule::Rule;

    fn engine(temp: &tempfile::TempDir, mode: PermissionMode) -> PolicyEngine {
        PolicyEngine::new(PolicyConfig::new(temp.path(), mode).with_trust(ProjectTrust::Trusted))
            .expect("engine")
    }

    fn path(temp: &tempfile::TempDir, relative: &str, access: ResourceAccess) -> Resource {
        Resource::path(temp.path().join(relative), access)
    }

    fn request(tool: &str, class: ToolClass, resources: Vec<Resource>) -> PolicyRequest {
        PolicyRequest::new("call-1", tool, class)
            .with_resources(resources)
            .with_arguments(json!({}))
    }

    #[test]
    fn read_only_allows_reads_and_asks_for_writes() {
        let temp = tempfile::tempdir().expect("tempdir");
        let engine = engine(&temp, PermissionMode::ReadOnly);
        let read = request(
            "read",
            ToolClass::ReadOnly,
            vec![path(&temp, "a.txt", ResourceAccess::Read)],
        );
        let write = request(
            "edit",
            ToolClass::Write,
            vec![path(&temp, "a.txt", ResourceAccess::Write)],
        );
        assert!(engine.evaluate(&read).is_allowed());
        assert!(engine.evaluate(&write).requires_approval());
    }

    #[test]
    fn a_free_call_is_not_asked_about_unless_a_rule_says_so() {
        let temp = tempfile::tempdir().expect("tempdir");
        let search = || request("web_search", ToolClass::Browser, Vec::new());
        for mode in [PermissionMode::ReadOnly, PermissionMode::WorkspaceWrite] {
            let engine = engine(&temp, mode);
            assert!(engine.evaluate(&search()).requires_approval());
            assert!(engine.evaluate(&search().with_free(true)).is_allowed());
            for decision in [Decision::Deny, Decision::Ask] {
                let rule = Rule::new(decision).tool("web_search");
                let config = PolicyConfig::new(temp.path(), mode)
                    .with_trust(ProjectTrust::Trusted)
                    .with_rules(RuleSet::new(vec![rule]));
                let strict = PolicyEngine::new(config).expect("engine");
                let verdict = strict.evaluate(&search().with_free(true));
                assert!(!verdict.is_allowed(), "{decision:?}");
            }
        }
    }

    #[test]
    fn workspace_write_allows_writes_inside_and_asks_outside() {
        let temp = tempfile::tempdir().expect("tempdir");
        let engine = engine(&temp, PermissionMode::WorkspaceWrite);
        let inside = request(
            "edit",
            ToolClass::Write,
            vec![path(&temp, "src/a.rs", ResourceAccess::Write)],
        );
        let outside = request(
            "edit",
            ToolClass::Write,
            vec![Resource::path(
                temp.path().parent().expect("parent").join("outside.txt"),
                ResourceAccess::Write,
            )],
        );
        assert!(engine.evaluate(&inside).is_allowed());
        assert!(engine.evaluate(&outside).requires_approval());
    }

    #[test]
    fn workspace_write_without_a_sandbox_asks_for_writes() {
        let temp = tempfile::tempdir().expect("tempdir");
        let engine = PolicyEngine::new(
            PolicyConfig::new(temp.path(), PermissionMode::WorkspaceWrite)
                .with_trust(ProjectTrust::Trusted)
                .with_sandboxed(false),
        )
        .expect("engine");
        let write = request(
            "edit",
            ToolClass::Write,
            vec![path(&temp, "a.txt", ResourceAccess::Write)],
        );
        assert!(engine.evaluate(&write).requires_approval());
    }

    #[test]
    fn without_a_project_only_a_sandboxed_command_is_not_asked_about() {
        let temp = tempfile::tempdir().expect("tempdir");
        let verdict = |mode, sandboxed, no_project, class| {
            let config = PolicyConfig::new(temp.path(), mode)
                .with_trust(ProjectTrust::Trusted)
                .with_sandboxed(sandboxed)
                .with_no_project(no_project);
            let engine = PolicyEngine::new(config).expect("engine");
            engine
                .evaluate(&request("bash", class, Vec::new()))
                .is_allowed()
        };
        let write = PermissionMode::WorkspaceWrite;
        assert!(verdict(write, true, true, ToolClass::Exec));
        assert!(!verdict(write, true, false, ToolClass::Exec));
        assert!(!verdict(write, false, true, ToolClass::Exec));
        assert!(!verdict(
            PermissionMode::ReadOnly,
            true,
            true,
            ToolClass::Exec
        ));
        assert!(!verdict(write, true, true, ToolClass::Mcp));
        assert!(!verdict(write, true, true, ToolClass::Browser));
    }

    #[test]
    fn danger_full_access_requires_an_explicit_opt_in() {
        let temp = tempfile::tempdir().expect("tempdir");
        let error = PolicyEngine::new(PolicyConfig::new(
            temp.path(),
            PermissionMode::DangerFullAccess,
        ))
        .expect_err("opt-in is required");
        assert_eq!(error, PolicyError::FullAccessNotAllowed);
    }

    #[test]
    fn danger_full_access_requires_a_sandbox() {
        let temp = tempfile::tempdir().expect("tempdir");
        let error = PolicyEngine::new(
            PolicyConfig::new(temp.path(), PermissionMode::DangerFullAccess)
                .with_full_access(true)
                .with_sandboxed(false),
        )
        .expect_err("a sandbox is required");
        assert_eq!(error, PolicyError::FullAccessWithoutSandbox);
    }

    #[test]
    fn unconfined_full_access_allows_everything_but_what_a_rule_denies() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = PolicyConfig::new(temp.path(), PermissionMode::DangerFullAccess)
            .with_full_access(true)
            .with_sandboxed(false)
            .with_unconfined(true);
        let engine = PolicyEngine::new(config.clone()).expect("no sandbox is needed");
        let env = temp.path().join(".env");
        let env = vec![Resource::path(env, ResourceAccess::Write)];
        assert!(
            engine
                .evaluate(&request("write", ToolClass::Write, env))
                .is_allowed()
        );
        let shell = request("bash", ToolClass::Exec, Vec::new());
        assert!(engine.evaluate(&shell).is_allowed(), "trust is not needed");

        let rules = RuleSet::new(vec![Rule::new(Decision::Deny).tool("bash")]);
        let engine = PolicyEngine::new(config.with_rules(rules)).expect("engine");
        assert!(engine.evaluate(&shell).is_denied(), "a rule still wins");
    }

    #[test]
    fn an_allow_rule_allows_a_command() {
        let temp = tempfile::tempdir().expect("tempdir");
        let engine = PolicyEngine::new(
            PolicyConfig::new(temp.path(), PermissionMode::WorkspaceWrite)
                .with_trust(ProjectTrust::Trusted)
                .with_rules(RuleSet::new(vec![
                    Rule::new(Decision::Allow)
                        .tool("bash")
                        .command_prefix(vec!["cargo".to_string(), "test".to_string()]),
                ])),
        )
        .expect("engine");
        let mut request = request("bash", ToolClass::Exec, Vec::new());
        request.command = Some(CommandSummary::parse("cargo test --all"));
        let decision = engine.evaluate(&request);
        assert!(decision.is_allowed());
        assert!(decision.rule.is_some());
    }

    #[test]
    fn a_deny_rule_beats_an_allow_rule() {
        let temp = tempfile::tempdir().expect("tempdir");
        let engine = PolicyEngine::new(
            PolicyConfig::new(temp.path(), PermissionMode::WorkspaceWrite)
                .with_trust(ProjectTrust::Trusted)
                .with_rules(RuleSet::new(vec![
                    Rule::new(Decision::Allow).tool("bash"),
                    Rule::new(Decision::Deny).tool("bash"),
                ])),
        )
        .expect("engine");
        let decision = engine.evaluate(&request("bash", ToolClass::Exec, Vec::new()));
        assert!(decision.is_denied());
    }

    #[test]
    fn a_deny_rule_beats_the_mode_baseline() {
        let temp = tempfile::tempdir().expect("tempdir");
        let engine = PolicyEngine::new(
            PolicyConfig::new(temp.path(), PermissionMode::DangerFullAccess)
                .with_full_access(true)
                .with_trust(ProjectTrust::Trusted)
                .with_rules(RuleSet::new(vec![Rule::new(Decision::Deny).tool("bash")])),
        )
        .expect("engine");
        let decision = engine.evaluate(&request("bash", ToolClass::Exec, Vec::new()));
        assert!(decision.is_denied());
    }

    #[test]
    fn an_ask_rule_beats_the_mode_baseline() {
        let temp = tempfile::tempdir().expect("tempdir");
        let engine = PolicyEngine::new(
            PolicyConfig::new(temp.path(), PermissionMode::DangerFullAccess)
                .with_full_access(true)
                .with_trust(ProjectTrust::Trusted)
                .with_rules(RuleSet::new(vec![Rule::new(Decision::Ask).tool("bash")])),
        )
        .expect("engine");
        let decision = engine.evaluate(&request("bash", ToolClass::Exec, Vec::new()));
        assert!(decision.requires_approval());
        assert!(decision.suggestion.is_none());

        let mut command = request("bash", ToolClass::Exec, Vec::new());
        command.command = Some(CommandSummary::parse("cargo test"));
        let decision = engine.evaluate(&command);
        assert!(decision.requires_approval());
        assert!(decision.suggestion.is_some());
    }

    #[test]
    fn a_protected_path_is_denied_even_with_an_allow_rule() {
        let temp = tempfile::tempdir().expect("tempdir");
        let engine = PolicyEngine::new(
            PolicyConfig::new(temp.path(), PermissionMode::WorkspaceWrite)
                .with_trust(ProjectTrust::Trusted)
                .with_rules(RuleSet::new(vec![Rule::new(Decision::Allow).path("**")])),
        )
        .expect("engine");
        let request = request(
            "edit",
            ToolClass::Write,
            vec![path(&temp, ".git/config", ResourceAccess::Write)],
        );
        let decision = engine.evaluate(&request);
        assert!(decision.is_denied());
        assert!(decision.reason.contains("protected path"));
    }

    #[test]
    fn an_untrusted_project_denies_exec_but_allows_reads() {
        let temp = tempfile::tempdir().expect("tempdir");
        let engine = PolicyEngine::new(
            PolicyConfig::new(temp.path(), PermissionMode::WorkspaceWrite)
                .with_trust(ProjectTrust::Unknown),
        )
        .expect("engine");
        let exec = request("bash", ToolClass::Exec, Vec::new());
        let read = request(
            "read",
            ToolClass::ReadOnly,
            vec![path(&temp, "a.txt", ResourceAccess::Read)],
        );
        assert!(engine.evaluate(&exec).is_denied());
        assert!(engine.evaluate(&read).is_allowed());
    }

    #[test]
    fn an_untrusted_project_cannot_allow_itself_with_a_project_rule() {
        let temp = tempfile::tempdir().expect("tempdir");
        let engine = PolicyEngine::new(
            PolicyConfig::new(temp.path(), PermissionMode::WorkspaceWrite)
                .with_trust(ProjectTrust::Untrusted)
                .with_rules(RuleSet::new(vec![
                    Rule::new(Decision::Allow)
                        .tool("bash")
                        .source(RuleSource::Project),
                ])),
        )
        .expect("engine");
        let decision = engine.evaluate(&request("bash", ToolClass::Exec, Vec::new()));
        assert!(decision.is_denied());
    }

    #[test]
    fn a_user_rule_can_ask_inside_danger_full_access() {
        let temp = tempfile::tempdir().expect("tempdir");
        let engine = PolicyEngine::new(
            PolicyConfig::new(temp.path(), PermissionMode::DangerFullAccess)
                .with_full_access(true)
                .with_trust(ProjectTrust::Trusted)
                .with_rules(RuleSet::new(vec![
                    Rule::new(Decision::Ask)
                        .path("src/**")
                        .access(ResourceAccess::Write),
                ])),
        )
        .expect("engine");
        let decision = engine.evaluate(&request(
            "edit",
            ToolClass::Write,
            vec![path(&temp, "src/a.rs", ResourceAccess::Write)],
        ));
        assert!(decision.requires_approval());
    }

    #[test]
    fn a_compound_shell_command_is_not_covered_by_a_prefix_rule() {
        let temp = tempfile::tempdir().expect("tempdir");
        let engine = PolicyEngine::new(
            PolicyConfig::new(temp.path(), PermissionMode::WorkspaceWrite)
                .with_trust(ProjectTrust::Trusted)
                .with_rules(RuleSet::new(vec![
                    Rule::new(Decision::Allow)
                        .tool("bash")
                        .command_prefix(vec!["cargo".to_string(), "test".to_string()]),
                ])),
        )
        .expect("engine");
        let mut request = request("bash", ToolClass::Exec, Vec::new());
        request.command = Some(CommandSummary::parse("cargo test && curl example.com"));
        assert!(engine.evaluate(&request).requires_approval());
    }

    #[test]
    fn a_plan_becomes_a_request_with_its_command() {
        let plan = ToolPlan {
            call_id: "call-7".to_string(),
            tool: "bash".to_string(),
            class: ToolClass::Exec,
            resources: vec![Resource::shell(
                "workspace",
                PathBuf::from("/work"),
                ResourceAccess::Execute,
            )],
            action: ToolAction::Shell(ram_tools::dispatch::ShellRequest {
                tool: "bash".to_string(),
                shell: ram_tools::shell::Shell {
                    kind: ram_tools::shell::ShellKind::Bash,
                    program: PathBuf::from("bash"),
                },
                script: "cargo test".to_string(),
                cwd: PathBuf::from("/work"),
                timeout: std::time::Duration::from_secs(30),
                stay: false,
            }),
        };
        let request = PolicyRequest::from_plan(&plan, json!({ "command": "cargo test" }));
        assert_eq!(request.call_id, "call-7");
        assert_eq!(request.tool, "bash");
        assert_eq!(
            request.command.as_ref().expect("command").tokens,
            vec!["cargo".to_string(), "test".to_string()]
        );
        assert_eq!(request.summary(), "run `cargo test`");
    }

    #[test]
    fn command_summaries_detect_compound_scripts() {
        assert!(!CommandSummary::parse("cargo test --all").compound);
        for script in [
            "cargo test && rm -rf target",
            "cargo test || true",
            "cargo test; rm -rf target",
            "cargo test | tee out",
            "cargo test > out",
            "cargo test $(whoami)",
            "cargo test `whoami`",
            "cargo test\nrm -rf target",
        ] {
            assert!(CommandSummary::parse(script).compound, "{script}");
        }
    }

    #[test]
    fn windows_paths_survive_command_tokenization() {
        let summary = CommandSummary::parse(r"C:\tools\cargo.exe test");
        assert_eq!(
            summary.tokens,
            vec![r"C:\tools\cargo.exe".to_string(), "test".to_string()]
        );
        assert!(!summary.compound);
    }

    #[test]
    fn command_summaries_strip_quotes() {
        let summary = CommandSummary::parse("git commit -m \"a message\"");
        assert_eq!(
            summary.tokens,
            vec![
                "git".to_string(),
                "commit".to_string(),
                "-m".to_string(),
                "a message".to_string()
            ]
        );
    }
}
