//! Permission policy and approvals.
//!
//! The policy engine answers one question for every prepared tool call: may it
//! run, must a human approve it, or is it denied? It sits above `ram-tools`:
//! the dispatcher enforces sandbox confinement, and this crate decides whether
//! a confined call is allowed without asking.
//!
//! ```text
//! ToolPlan -> PolicyRequest -> protected paths -> project trust
//!          -> rules (deny > ask > allow) -> mode baseline -> PolicyDecision
//! ```
//!
//! Two invariants matter more than the rest:
//!
//! 1. **Deny beats ask beats allow.** A single deny rule wins over every allow
//!    rule, and protected paths and an untrusted project win over both.
//! 2. **Fail closed.** An approval that times out is a denial, and a decision
//!    that cannot be enforced is denied with a reason instead of guessed.

pub mod approval;
pub mod capability;
pub mod classifier;
pub mod engine;
pub mod journal;
pub mod managed;
pub mod mode;
pub mod rule;
pub mod settings;
pub mod suggest;
pub mod trust;

pub use approval::ApprovalDecision;
pub use approval::ApprovalError;
pub use approval::ApprovalId;
pub use approval::ApprovalOutcome;
pub use approval::ApprovalRegistry;
pub use approval::ApprovalRequest;
pub use approval::DEFAULT_APPROVAL_TIMEOUT;
pub use capability::CapabilityError;
pub use capability::CapabilityToken;
pub use classifier::BypassKind;
pub use classifier::ClassificationResult;
pub use classifier::ShellBypass;
pub use classifier::ShellClassifier;
pub use engine::CommandSummary;
pub use engine::Decision;
pub use engine::PolicyConfig;
pub use engine::PolicyDecision;
pub use engine::PolicyEngine;
pub use engine::PolicyError;
pub use engine::PolicyRequest;
pub use journal::DecisionLog;
pub use journal::PolicyDecisionRecord;
pub use managed::MANAGED_POLICY_SCHEMA;
pub use managed::ManagedPolicyDocument;
pub use managed::ManagedPolicyError;
pub use managed::ManagedPolicyPayload;
pub use managed::ManagedPolicyTrustStore;
pub use managed::OwnershipPolicy;
pub use managed::VerifiedManagedPolicy;
pub use managed::replay_active_policy_hash;
pub use mode::PermissionMode;
pub use rule::MatchedRule;
pub use rule::Rule;
pub use rule::RuleError;
pub use rule::RuleSet;
pub use rule::RuleSource;
pub use suggest::suggest_rule;
pub use suggest::suggest_rules;
pub use trust::ProjectTrust;
pub use trust::TrustEntry;
pub use trust::TrustStore;
