//! Turning a sandbox denial into something a model can act on.
//!
//! A denial is not an error string. The model needs to know what was refused
//! and what to do instead; otherwise it retries the same call, or gives up and
//! reports a false failure. Every denial therefore carries a message and a
//! concrete remedy.

use std::path::Path;

use crate::command::Denial;
use crate::policy::SandboxPolicy;

/// Model-facing explanation of one denied access.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DenialExplanation {
    /// What was denied, in one sentence.
    pub message: String,
    /// What the caller can do instead. Never empty.
    pub remedy: String,
}

impl DenialExplanation {
    /// Renders the explanation the way tool output shows it to the model.
    pub fn render(&self) -> String {
        format!("{}\nRemedy: {}", self.message, self.remedy)
    }
}

/// Explains `denial` against the policy that produced it.
pub fn explain_denial(denial: &Denial, policy: &SandboxPolicy) -> DenialExplanation {
    let access = denial.access.as_str();
    let workspace = policy
        .primary_writable_root()
        .map(|root| root.display().to_string())
        .unwrap_or_else(|| "the workspace".to_string());
    let path = denial.path.as_deref().map(Path::new);

    if let Some(path) = path {
        if policy.is_denied(path) {
            return DenialExplanation {
                message: format!(
                    "{} access to {} was denied: the path is protected by engine policy.",
                    access_label(access),
                    path.display()
                ),
                remedy: format!(
                    "Choose a different path. Protected paths (git internals, environment files, secrets) are never readable or writable by tools. Work inside {workspace} instead."
                ),
            };
        }

        if is_write_access(access) && !policy.allows_write(path) {
            return DenialExplanation {
                message: format!(
                    "{} to {} was denied: the path is outside the writable workspace.",
                    access_label(access),
                    path.display()
                ),
                remedy: format!(
                    "Write inside {workspace}. Redirect the output there, or ask the user to widen the sandbox roots."
                ),
            };
        }

        if !policy.allows_read(path) {
            return DenialExplanation {
                message: format!(
                    "{} from {} was denied: the path is outside the readable roots.",
                    access_label(access),
                    path.display()
                ),
                remedy: format!(
                    "Read inside {workspace}. If the file is genuinely needed, ask the user to add its root to the sandbox policy."
                ),
            };
        }
    }

    if access.contains("network") || denial.reason.to_ascii_lowercase().contains("network") {
        return DenialExplanation {
            message: format!("network access was denied: {}", denial.reason),
            remedy: "Network is disabled for this session. Use local files and installed tooling, or ask the user to enable network for the session.".to_string(),
        };
    }

    DenialExplanation {
        message: format!(
            "{} access was denied: {}",
            access_label(access),
            denial.reason
        ),
        remedy: format!(
            "Retry with a path inside {workspace}. If the command genuinely needs this access, ask the user to widen the sandbox policy."
        ),
    }
}

fn access_label(access: &str) -> &str {
    match access {
        "read" => "read",
        "write" => "write",
        "delete" => "delete",
        "execute" => "execute",
        "enumerate" => "directory listing",
        "network" => "network",
        _ => "the requested",
    }
}

fn is_write_access(access: &str) -> bool {
    let access = access.to_ascii_lowercase();
    access.contains("write")
        || access.contains("delete")
        || access.contains("create")
        || access.contains("append")
        || access.contains("rename")
        || access.contains("move")
        || access.contains("execute")
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use std::path::PathBuf;

    fn workspace() -> PathBuf {
        std::path::absolute(std::env::temp_dir())
            .expect("absolute temp dir")
            .join("ramharness-denial-test")
    }

    fn policy() -> SandboxPolicy {
        let root = workspace();
        SandboxPolicy::new(&root)
            .with_readonly_root(root.join("vendor"))
            .with_denied_path(root.join(".env"))
    }

    #[test]
    fn protected_paths_get_a_protected_path_remedy() {
        let denial = Denial::new(
            Some(workspace().join(".env").display().to_string()),
            "read",
            "blocked",
        );
        let explanation = explain_denial(&denial, &policy());
        assert!(explanation.message.contains("protected by engine policy"));
        assert!(explanation.remedy.contains("Choose a different path"));
    }

    #[test]
    fn writes_outside_the_workspace_name_the_workspace() {
        let denial = Denial::new(
            Some(
                workspace()
                    .join("..")
                    .join("escape.txt")
                    .display()
                    .to_string(),
            ),
            "write",
            "blocked",
        );
        let explanation = explain_denial(&denial, &policy());
        assert!(
            explanation
                .message
                .contains("outside the writable workspace")
        );
        assert!(explanation.remedy.contains("ramharness-denial-test"));
    }

    #[test]
    fn reads_outside_the_roots_get_a_read_remedy() {
        let denial = Denial::new(
            Some(r"C:\Windows\System32\config\SAM".to_string()),
            "read",
            "blocked",
        );
        let explanation = explain_denial(&denial, &policy());
        assert!(explanation.message.contains("outside the readable roots"));
        assert!(explanation.remedy.contains("Read inside"));
    }

    #[test]
    fn network_denials_explain_the_network_mode() {
        let denial = Denial::new(None, "network", "egress to example.com denied");
        let explanation = explain_denial(&denial, &policy());
        assert!(explanation.message.contains("network access was denied"));
        assert!(explanation.remedy.contains("Network is disabled"));
    }

    #[test]
    fn render_always_includes_a_remedy() {
        let denial = Denial::new(None, "other", "opaque backend failure");
        let rendered = explain_denial(&denial, &policy()).render();
        assert_eq!(rendered.lines().count(), 2);
        assert!(rendered.contains("Remedy: "));
    }
}
