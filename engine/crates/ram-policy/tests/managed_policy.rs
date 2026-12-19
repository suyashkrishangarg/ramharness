//! Integration tests for signed managed organization policies (C3.7).

use std::collections::BTreeSet;

use ed25519_dalek::SigningKey;
use pretty_assertions::assert_eq;
use ram_events::kinds;
use ram_events::segment::SessionLog;
use ram_events::segment::replay_session;
use ram_policy::Decision;
use ram_policy::MANAGED_POLICY_SCHEMA;
use ram_policy::ManagedPolicyDocument;
use ram_policy::ManagedPolicyError;
use ram_policy::ManagedPolicyPayload;
use ram_policy::ManagedPolicyTrustStore;
use ram_policy::OwnershipPolicy;
use ram_policy::PermissionMode;
use ram_policy::PolicyConfig;
use ram_policy::PolicyEngine;
use ram_policy::PolicyError;
use ram_policy::PolicyRequest;
use ram_policy::ProjectTrust;
use ram_policy::Rule;
use ram_policy::RuleSet;
use ram_policy::RuleSource;
use ram_policy::VerifiedManagedPolicy;
use ram_policy::replay_active_policy_hash;
use ram_tools::Resource;
use ram_tools::ResourceAccess;
use ram_tools::ToolClass;
use serde_json::json;

const NOW_MS: i64 = 1_760_000_000_000;

fn key_from_seed(seed: u8) -> SigningKey {
    SigningKey::from_bytes(&[seed; 32])
}

fn trust_store(key_id: &str, signing_key: &SigningKey) -> ManagedPolicyTrustStore {
    let mut store = ManagedPolicyTrustStore::new();
    store.insert(key_id, signing_key.verifying_key());
    store
}

fn sample_payload(key_id: &str) -> ManagedPolicyPayload {
    ManagedPolicyPayload {
        schema: MANAGED_POLICY_SCHEMA.to_string(),
        key_id: key_id.to_string(),
        organization: Some("Acme Corp".to_string()),
        issued_at_ms: NOW_MS - 60_000,
        expires_at_ms: NOW_MS + 3_600_000,
        lock_mode: Some(PermissionMode::WorkspaceWrite),
        disabled_features: BTreeSet::from(["mcp".to_string(), "network".to_string()]),
        rules: vec![
            Rule::new(Decision::Deny)
                .tool("bash")
                .command_prefix(vec!["curl".to_string()])
                .reason("egress commands are blocked by org policy"),
        ],
    }
}

#[test]
fn unsigned_policy_is_rejected() {
    let key = key_from_seed(1);
    let store = trust_store("org-2026", &key);
    let doc = ManagedPolicyDocument {
        payload: sample_payload("org-2026"),
        signature: None,
    };
    assert_eq!(
        VerifiedManagedPolicy::verify(&doc, &store, NOW_MS),
        Err(ManagedPolicyError::Unsigned)
    );

    let blank = ManagedPolicyDocument {
        payload: sample_payload("org-2026"),
        signature: Some("   ".to_string()),
    };
    assert_eq!(
        VerifiedManagedPolicy::verify(&blank, &store, NOW_MS),
        Err(ManagedPolicyError::Unsigned)
    );
}

#[test]
fn expired_and_not_yet_valid_policies_are_rejected() {
    let key = key_from_seed(2);
    let store = trust_store("org-2026", &key);
    let payload = sample_payload("org-2026");
    let doc = payload.sign(&key).expect("sign");

    let expired = VerifiedManagedPolicy::verify(&doc, &store, payload.expires_at_ms);
    assert!(matches!(expired, Err(ManagedPolicyError::Expired { .. })));

    let early = VerifiedManagedPolicy::verify(&doc, &store, payload.issued_at_ms - 1);
    assert!(matches!(early, Err(ManagedPolicyError::NotYetValid { .. })));

    let mut inverted = sample_payload("org-2026");
    inverted.expires_at_ms = inverted.issued_at_ms;
    let inverted_doc = inverted.sign(&key).expect("sign");
    assert!(matches!(
        VerifiedManagedPolicy::verify(&inverted_doc, &store, NOW_MS),
        Err(ManagedPolicyError::InvalidWindow { .. })
    ));
}

#[test]
fn tampered_and_wrongly_signed_policies_are_rejected() {
    let real_key = key_from_seed(3);
    let attacker_key = key_from_seed(4);
    let store = trust_store("org-2026", &real_key);

    let wrong_sig_doc = sample_payload("org-2026")
        .sign(&attacker_key)
        .expect("sign");
    assert!(matches!(
        VerifiedManagedPolicy::verify(&wrong_sig_doc, &store, NOW_MS),
        Err(ManagedPolicyError::InvalidSignature { .. })
    ));

    let mut tampered = sample_payload("org-2026").sign(&real_key).expect("sign");
    tampered.payload.lock_mode = Some(PermissionMode::DangerFullAccess);
    assert!(matches!(
        VerifiedManagedPolicy::verify(&tampered, &store, NOW_MS),
        Err(ManagedPolicyError::InvalidSignature { .. })
    ));
}

#[test]
fn unknown_key_and_bad_schema_are_rejected() {
    let key = key_from_seed(5);
    let store = trust_store("other-key", &key);
    let doc = sample_payload("org-2026").sign(&key).expect("sign");
    assert!(matches!(
        VerifiedManagedPolicy::verify(&doc, &store, NOW_MS),
        Err(ManagedPolicyError::UnknownKey { .. })
    ));

    let mut bad_schema = sample_payload("other-key");
    bad_schema.schema = "ramharness.managed-policy.v99".to_string();
    let bad_doc = bad_schema.sign(&key).expect("sign");
    assert!(matches!(
        VerifiedManagedPolicy::verify(&bad_doc, &store, NOW_MS),
        Err(ManagedPolicyError::UnsupportedSchema { .. })
    ));
}

#[test]
fn lock_mode_cannot_be_loosened_by_user_or_project_config() {
    let temp = tempfile::tempdir().expect("tempdir");
    let key = key_from_seed(6);
    let store = trust_store("org-2026", &key);
    let mut payload = sample_payload("org-2026");
    payload.lock_mode = Some(PermissionMode::ReadOnly);
    let managed = VerifiedManagedPolicy::verify(&payload.sign(&key).expect("sign"), &store, NOW_MS)
        .expect("verify");

    let err = PolicyEngine::new(
        PolicyConfig::new(temp.path(), PermissionMode::WorkspaceWrite)
            .with_trust(ProjectTrust::Trusted)
            .with_managed(managed.clone()),
    )
    .expect_err("workspace-write must be rejected when locked to read-only");
    assert!(matches!(err, PolicyError::ManagedLockViolation { .. }));

    let err_full = PolicyEngine::new(
        PolicyConfig::new(temp.path(), PermissionMode::DangerFullAccess)
            .with_full_access(true)
            .with_trust(ProjectTrust::Trusted)
            .with_managed(managed.clone()),
    )
    .expect_err("danger-full-access must be rejected when locked to read-only");
    assert!(matches!(err_full, PolicyError::ManagedLockViolation { .. }));

    let engine = PolicyEngine::new(
        PolicyConfig::new(temp.path(), PermissionMode::ReadOnly)
            .with_trust(ProjectTrust::Trusted)
            .with_managed(managed),
    )
    .expect("matching read-only mode succeeds");
    assert_eq!(engine.mode(), PermissionMode::ReadOnly);
}

#[test]
fn disabled_features_and_managed_rules_override_user_and_project_allows() {
    let temp = tempfile::tempdir().expect("tempdir");
    let key = key_from_seed(7);
    let store = trust_store("org-2026", &key);
    let mut payload = sample_payload("org-2026");
    payload.disabled_features.insert("computer_use".to_string());
    let managed = VerifiedManagedPolicy::verify(&payload.sign(&key).expect("sign"), &store, NOW_MS)
        .expect("verify");

    let user_rules = RuleSet::new(vec![
        Rule::new(Decision::Allow)
            .tool("mcp__github__search")
            .source(RuleSource::User),
        Rule::new(Decision::Allow)
            .tool("web_fetch")
            .source(RuleSource::Project),
        Rule::new(Decision::Allow)
            .tool("computer")
            .source(RuleSource::User),
        Rule::new(Decision::Allow)
            .tool("bash")
            .source(RuleSource::User),
    ]);

    let engine = PolicyEngine::new(
        PolicyConfig::new(temp.path(), PermissionMode::WorkspaceWrite)
            .with_trust(ProjectTrust::Trusted)
            .with_rules(user_rules)
            .with_managed(managed),
    )
    .expect("engine");

    // Disabled MCP feature beats user allow.
    let mcp = PolicyRequest::new("c1", "mcp__github__search", ToolClass::Mcp);
    assert!(engine.evaluate(&mcp).is_denied());

    // Disabled network feature blocks web_fetch and web_search.
    let fetch = PolicyRequest::new("c2", "web_fetch", ToolClass::ReadOnly);
    assert!(engine.evaluate(&fetch).is_denied());

    // Disabled computer_use feature blocks computer tool.
    let comp = PolicyRequest::new("c3", "computer", ToolClass::Browser);
    assert!(engine.evaluate(&comp).is_denied());

    // Managed deny rule beats user allow rule.
    let curl = PolicyRequest::new("c4", "bash", ToolClass::Exec)
        .with_command(ram_policy::CommandSummary::parse(
            "curl https://example.com",
        ))
        .with_arguments(json!({"cmd": "curl https://example.com"}));
    assert!(engine.evaluate(&curl).is_denied());

    // Adding session rules preserves the managed policy.
    let with_session = engine.with_added_rules(vec![
        Rule::new(Decision::Allow)
            .tool("mcp__github__search")
            .source(RuleSource::Session),
    ]);
    assert!(with_session.evaluate(&mcp).is_denied());
    assert_eq!(with_session.policy_hash(), engine.policy_hash());

    // Allowed unrelated read still works.
    let read =
        PolicyRequest::new("c5", "read", ToolClass::ReadOnly).with_resources(vec![Resource::path(
            temp.path().join("README.md"),
            ResourceAccess::Read,
        )]);
    assert!(engine.evaluate(&read).is_allowed());
}

#[test]
fn danger_full_access_feature_disable_blocks_engine_creation() {
    let temp = tempfile::tempdir().expect("tempdir");
    let key = key_from_seed(8);
    let store = trust_store("org-2026", &key);
    let mut payload = sample_payload("org-2026");
    payload.lock_mode = None;
    payload
        .disabled_features
        .insert("danger_full_access".to_string());
    let managed = VerifiedManagedPolicy::verify(&payload.sign(&key).expect("sign"), &store, NOW_MS)
        .expect("verify");

    let err = PolicyEngine::new(
        PolicyConfig::new(temp.path(), PermissionMode::DangerFullAccess)
            .with_full_access(true)
            .with_trust(ProjectTrust::Trusted)
            .with_managed(managed),
    )
    .expect_err("danger_full_access disabled by org policy");
    assert_eq!(
        err,
        PolicyError::ManagedFeatureDisabled("danger_full_access".to_string())
    );
}

#[test]
fn active_policy_hash_is_durable_and_replayable_from_session_log() {
    let temp = tempfile::tempdir().expect("tempdir");
    let key = key_from_seed(9);
    let store = trust_store("org-2026", &key);
    let doc = sample_payload("org-2026").sign(&key).expect("sign");

    let file_path = temp.path().join("managed-policy.json");
    std::fs::write(&file_path, serde_json::to_vec_pretty(&doc).expect("json")).expect("write");

    let managed =
        VerifiedManagedPolicy::load_file(&file_path, &store, OwnershipPolicy::SkipForTest, NOW_MS)
            .expect("load_file");
    let expected_hash = managed.policy_hash().to_string();

    let log_dir = temp.path().join("session-log");
    let (mut log, _) = SessionLog::open(&log_dir, "s-managed", "ramharness").expect("open");
    log.append_committed(kinds::POLICY_LOADED, managed.to_event_payload())
        .expect("append");
    drop(log);

    let replayed = replay_session(log_dir.join("s-managed"), true).expect("replay");
    assert_eq!(
        replay_active_policy_hash(&replayed.events),
        Some(expected_hash)
    );
}

#[test]
fn relative_policy_path_is_rejected_under_require_system_owned() {
    let key = key_from_seed(10);
    let store = trust_store("org-2026", &key);
    let err = VerifiedManagedPolicy::load_file(
        std::path::Path::new("relative/managed-policy.json"),
        &store,
        OwnershipPolicy::RequireSystemOwned,
        NOW_MS,
    )
    .expect_err("relative path must be rejected");
    assert!(matches!(
        err,
        ManagedPolicyError::InsecurePermissions { .. }
    ));
}
