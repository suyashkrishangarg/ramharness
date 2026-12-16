//! C2.5 acceptance tests: cache-stable prefix, constraint retention, the 15%
//! verbatim cap, one durable event per reduction, prompt separation, the
//! memory chain, summary fallback and tool-output dedupe.

use pretty_assertions::assert_eq;
use ram_context::BASE_SYSTEM_PROMPT;
use ram_context::CompactionRequest;
use ram_context::ConstraintLedger;
use ram_context::ConstraintPriority;
use ram_context::ConstraintSource;
use ram_context::ContextLayout;
use ram_context::HistoryItem;
use ram_context::LayoutParts;
use ram_context::MemoryChain;
use ram_context::PromptComposer;
use ram_context::Role;
use ram_context::SummaryV0;
use ram_context::Tier;
use ram_context::ToolSpec;
use ram_context::compact;
use ram_context::nim_overlay;
use ram_events::kinds;
use ram_events::segment::SessionLog;
use ram_events::segment::replay_session;

fn layout(prompt: &ram_context::ComposedPrompt, history: &[HistoryItem]) -> ContextLayout {
    let memory = MemoryChain::default();
    let parts = LayoutParts {
        prompt,
        tool_specs: &[
            ToolSpec::new("write", "write a file"),
            ToolSpec::new("read", "read a file"),
        ],
        memory: &memory,
        skills: &["edit".to_string(), "bash".to_string()],
        deferred_tools: &["web".to_string()],
        history,
        volatile: &[
            "date: 2026-10-28".to_string(),
            "cwd: /workspace".to_string(),
        ],
    };
    match ContextLayout::assemble(parts) {
        Ok(layout) => layout,
        Err(error) => panic!("layout: {error}"),
    }
}

fn ledger_with_constraints() -> ConstraintLedger {
    let mut ledger = ConstraintLedger::new(1000);
    ledger.add_user_message(1, "never delete the user's work");
    ledger.add(
        ConstraintSource::System,
        ConstraintPriority::Critical,
        1,
        "the protected paths are read-only",
    );
    ledger.add(
        ConstraintSource::Tool,
        ConstraintPriority::Low,
        2,
        format!("stale tool note {}", "x".repeat(400)),
    );
    ledger
}

#[test]
fn the_prefix_hash_is_stable_within_a_turn() {
    let prompt = PromptComposer::new("echo").compose();
    let base = layout(&prompt, &[HistoryItem::user(1, "hello")]);
    let hash = base.prefix_hash();

    let changed_tail = base
        .with_history(&[
            HistoryItem::user(1, "hello"),
            HistoryItem::assistant(1, "hi"),
        ])
        .with_volatile("date: 2026-10-29\ncwd: /elsewhere");
    assert_eq!(changed_tail.prefix_hash(), hash);

    // Tool specs and skills are sorted, so input order cannot change the hash.
    let memory = MemoryChain::default();
    let reordered = ContextLayout::assemble(LayoutParts {
        prompt: &prompt,
        tool_specs: &[
            ToolSpec::new("read", "read a file"),
            ToolSpec::new("write", "write a file"),
        ],
        memory: &memory,
        skills: &["bash".to_string(), "edit".to_string()],
        deferred_tools: &["web".to_string()],
        history: &[],
        volatile: &[],
    })
    .expect("layout");
    assert_eq!(reordered.prefix_hash(), hash);

    let memory = MemoryChain::default();
    let changed_prefix = ContextLayout::assemble(LayoutParts {
        prompt: &prompt,
        tool_specs: &[
            ToolSpec::new("read", "read a file"),
            ToolSpec::new("write", "write a file differently"),
        ],
        memory: &memory,
        skills: &["bash".to_string(), "edit".to_string()],
        deferred_tools: &["web".to_string()],
        history: &[],
        volatile: &[],
    })
    .expect("layout");
    assert_ne!(changed_prefix.prefix_hash(), hash);
}

#[test]
fn every_tier_retains_user_and_critical_constraints() {
    let prompt = PromptComposer::new("echo").compose();
    let history: Vec<HistoryItem> = (1..=8)
        .map(|turn| HistoryItem::user(turn, format!("goal {turn} {}", "y".repeat(500))))
        .collect();
    let base = layout(&prompt, &history);
    let ledger = ledger_with_constraints();

    for tier in [Tier::T0, Tier::T1, Tier::T2] {
        let outcome = compact(CompactionRequest {
            layout: &base,
            history: &history,
            constraints: &ledger,
            tier,
            usable_tokens: 1000,
        })
        .expect("compact");

        let texts: Vec<&str> = outcome
            .constraints
            .constraints()
            .iter()
            .map(|constraint| constraint.text.as_str())
            .collect();
        assert!(
            texts.contains(&"never delete the user's work"),
            "{tier} dropped a user constraint"
        );
        assert!(
            texts.contains(&"the protected paths are read-only"),
            "{tier} dropped a critical constraint"
        );
        assert!(
            outcome
                .constraints
                .constraints()
                .iter()
                .all(|constraint| constraint.source == ConstraintSource::User
                    || constraint.priority == ConstraintPriority::Critical),
            "{tier} kept a droppable constraint"
        );
        assert!(outcome.events_match_reductions(), "{tier}");
    }
}

#[test]
fn the_raw_verbatim_buffer_stays_under_fifteen_percent() {
    let prompt = PromptComposer::new("echo").compose();
    let history: Vec<HistoryItem> = (1..=20)
        .map(|turn| HistoryItem::user(turn, format!("turn {turn} {}", "z".repeat(400))))
        .collect();
    let base = layout(&prompt, &history);
    let ledger = ConstraintLedger::new(1000);

    let outcome = compact(CompactionRequest {
        layout: &base,
        history: &history,
        constraints: &ledger,
        tier: Tier::T0,
        usable_tokens: 1000,
    })
    .expect("compact");

    assert_eq!(outcome.raw_budget, 150);
    assert!(outcome.raw_tokens <= outcome.raw_budget);
    assert!(outcome.constraints.retention().within_budget());
    // The raw copies were evicted; the constraints were not.
    assert_eq!(outcome.constraints.constraints().len(), 20);
}

#[test]
fn every_reduction_has_one_durable_event() {
    let prompt = PromptComposer::new("echo").compose();
    let history = vec![
        HistoryItem::user(1, "hello"),
        HistoryItem::thinking(1, "private reasoning"),
        HistoryItem::tool(1, "read", "same", "hash"),
        HistoryItem::tool(2, "read", "same", "hash"),
        HistoryItem::tool(3, "read", "stale", "other"),
        HistoryItem::tool(4, "read", "newest", "third"),
        HistoryItem::user(5, format!("huge {}", "q".repeat(2000))),
    ];
    let base = layout(&prompt, &history);
    let ledger = ConstraintLedger::new(1000);

    let outcome = compact(CompactionRequest {
        layout: &base,
        history: &history,
        constraints: &ledger,
        tier: Tier::T0,
        usable_tokens: 1000,
    })
    .expect("compact");
    assert!(!outcome.reductions.is_empty());
    assert!(outcome.events_match_reductions());

    let root = tempfile::tempdir().expect("root");
    let (mut log, _recovery) =
        SessionLog::open(root.path(), "context-session", "agent").expect("session log");
    outcome.record_all(&mut log).expect("record");
    log.sync().expect("sync");

    let replay = replay_session(root.path().join("context-session"), false).expect("replay");
    assert!(!replay.was_unclean());
    let recorded: Vec<&ram_events::EventEnvelope> =
        replay.events_of_kind(kinds::CONTEXT_REDUCED).collect();
    assert_eq!(recorded.len(), outcome.reductions.len());
    for (event, reduction) in recorded.iter().zip(outcome.reductions.iter()) {
        assert_eq!(event.payload["kind"], reduction.kind.as_str());
        assert_eq!(event.payload["tier"], "T0");
        assert_eq!(event.payload["items"], reduction.items);
        assert_eq!(event.payload["tokens"], reduction.tokens);
        let retained = event.payload["retained_constraints"]
            .as_array()
            .expect("retained constraints");
        assert!(!retained.is_empty());
        let dropped = event.payload["dropped_constraints"]
            .as_array()
            .expect("dropped constraints");
        assert!(dropped.is_empty());
    }
}

#[test]
fn the_base_prompt_has_no_provider_specific_text() {
    let lower = BASE_SYSTEM_PROMPT.to_ascii_lowercase();
    for token in ["nemotron", "nvidia", "openai", "chat completions"] {
        assert!(!lower.contains(token), "base prompt leaks `{token}`");
    }
    for word in lower.split(|character: char| !character.is_alphanumeric()) {
        assert_ne!(word, "nim", "base prompt leaks the nim profile name");
    }

    let overlay = nim_overlay().to_ascii_lowercase();
    assert!(overlay.contains("nemotron"));
    assert!(overlay.contains("nvidia"));
    assert!(overlay.contains("openai-compatible"));

    let echo = PromptComposer::new("echo").compose();
    let nim = PromptComposer::new("nim").compose();
    assert!(!echo.overlay_applied);
    assert!(nim.overlay_applied);
    assert!(nim.text.starts_with(&echo.text));
}

#[test]
fn the_memory_chain_runs_root_to_cwd_then_memory() {
    let workspace = tempfile::tempdir().expect("workspace");
    let nested = workspace.path().join("crates").join("engine");
    std::fs::create_dir_all(&nested).expect("nested");
    std::fs::create_dir_all(workspace.path().join(".ramharness")).expect("memory dir");
    std::fs::write(workspace.path().join("AGENTS.md"), "root").expect("root agents");
    std::fs::write(nested.join("AGENTS.md"), "nested").expect("nested agents");
    std::fs::write(workspace.path().join(".ramharness/memory.md"), "memory").expect("memory");

    let chain = MemoryChain::discover(workspace.path(), &nested).expect("chain");
    let paths: Vec<&str> = chain
        .files()
        .iter()
        .map(|file| file.path.as_str())
        .collect();
    assert_eq!(
        paths,
        vec![
            "AGENTS.md",
            "crates/engine/AGENTS.md",
            ".ramharness/memory.md"
        ]
    );
    let rendered = chain.render();
    assert!(rendered.find("root") < rendered.find("nested"));
    assert!(rendered.find("nested") < rendered.find("memory"));
}

#[test]
fn the_summary_fallback_is_deterministic_and_valid() {
    let history = vec![
        HistoryItem::user(1, "goal"),
        HistoryItem::assistant(1, "answer"),
    ];
    let first = SummaryV0::fallback(&history, &["constraint".to_string()]);
    let second = SummaryV0::fallback(&history, &["constraint".to_string()]);
    assert_eq!(first, second);
    first.validate().expect("valid");
    assert_eq!(first.render(), second.render());

    let json = serde_json::to_string(&first).expect("json");
    assert_eq!(SummaryV0::parse(&json).expect("parse"), first);
}

#[test]
fn a_repeated_tool_output_keeps_only_the_newest_copy() {
    let prompt = PromptComposer::new("echo").compose();
    let history = vec![
        HistoryItem::tool(1, "read", "same output", "hash"),
        HistoryItem::tool(2, "read", "same output", "hash"),
        HistoryItem::tool(3, "read", "different output", "other"),
    ];
    let base = layout(&prompt, &history);
    let ledger = ConstraintLedger::new(1000);

    let outcome = compact(CompactionRequest {
        layout: &base,
        history: &history,
        constraints: &ledger,
        tier: Tier::T0,
        usable_tokens: 1000,
    })
    .expect("compact");

    let tools: Vec<&HistoryItem> = outcome
        .history
        .iter()
        .filter(|item| item.role == Role::Tool)
        .collect();
    assert_eq!(tools.len(), 2);
    assert_eq!(tools[0].turn, 2);
    assert_eq!(tools[0].text, "same output");
    assert_eq!(tools[1].turn, 3);
}

#[test]
fn memory_files_are_bounded() {
    let workspace = tempfile::tempdir().expect("workspace");
    let path = workspace.path().join("AGENTS.md");
    let text = format!("{}é", "a".repeat(ram_context::MAX_MEMORY_BYTES));
    std::fs::write(&path, text).expect("write");

    let chain = MemoryChain::discover(workspace.path(), workspace.path()).expect("chain");
    let file = &chain.files()[0];
    assert!(file.truncated);
    assert!(file.text.len() <= ram_context::MAX_MEMORY_BYTES);
}

#[test]
fn a_path_outside_the_workspace_is_refused() {
    let workspace = tempfile::tempdir().expect("workspace");
    let outside = tempfile::tempdir().expect("outside");
    let error = MemoryChain::discover(workspace.path(), outside.path()).expect_err("outside");
    assert!(matches!(
        error,
        ram_context::ContextError::OutsideWorkspace { .. }
    ));
}

#[test]
fn the_memory_store_round_trips() {
    let workspace = tempfile::tempdir().expect("workspace");
    let store = ram_context::MemoryStore::open(workspace.path()).expect("store");
    assert_eq!(store.read().expect("read"), None);
    store.write("remember this").expect("write");
    assert_eq!(
        store.read().expect("read").as_deref(),
        Some("remember this")
    );
    assert!(store.path().is_file());
}
