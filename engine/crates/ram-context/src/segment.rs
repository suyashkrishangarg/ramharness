//! Segments, history items and the cache-stable layout.
//!
//! Segments 1–5 are the static prefix. Their serialization is deterministic:
//! sorted tool specs, sorted skill and deferred-tool names, the memory chain in
//! root-to-cwd order, and no timestamps. [`ContextLayout::prefix_hash`] is the
//! identity a prompt cache keys on, and it must not change within a turn.

use std::fmt;

use sha2::Digest;
use sha2::Sha256;

use crate::error::ContextError;
use crate::memory::MemoryChain;
use crate::prompt::ComposedPrompt;
use crate::token::estimate_tokens;

/// One of the seven layout segments, in wire order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SegmentId {
    SystemPrompt,
    ToolSpecs,
    Memory,
    SkillsIndex,
    DeferredTools,
    History,
    Volatile,
}

impl SegmentId {
    pub fn number(self) -> u8 {
        match self {
            Self::SystemPrompt => 1,
            Self::ToolSpecs => 2,
            Self::Memory => 3,
            Self::SkillsIndex => 4,
            Self::DeferredTools => 5,
            Self::History => 6,
            Self::Volatile => 7,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::SystemPrompt => "system",
            Self::ToolSpecs => "tools",
            Self::Memory => "memory",
            Self::SkillsIndex => "skills",
            Self::DeferredTools => "deferred-tools",
            Self::History => "history",
            Self::Volatile => "volatile",
        }
    }

    /// Whether this segment belongs to the static prefix.
    pub fn is_prefix(self) -> bool {
        self.number() <= 5
    }
}

impl fmt::Display for SegmentId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.number())
    }
}

/// One rendered segment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    pub id: SegmentId,
    pub content: String,
}

impl Segment {
    pub fn new(id: SegmentId, content: impl Into<String>) -> Self {
        Self {
            id,
            content: content.into(),
        }
    }
}

/// Who produced one history item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Role {
    System,
    User,
    Assistant,
    Tool,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::User => "user",
            Self::Assistant => "assistant",
            Self::Tool => "tool",
        }
    }
}

/// One conversation item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryItem {
    pub role: Role,
    pub text: String,
    pub turn: u64,
    /// The tool name when [`Self::role`] is [`Role::Tool`].
    pub tool: Option<String>,
    /// Model reasoning that must never be shown as content.
    pub thinking: bool,
    /// A stable hash of a tool output, used to deduplicate repeated output.
    pub output_hash: Option<String>,
}

impl HistoryItem {
    pub fn user(turn: u64, text: impl Into<String>) -> Self {
        Self::new(Role::User, turn, text)
    }

    pub fn assistant(turn: u64, text: impl Into<String>) -> Self {
        Self::new(Role::Assistant, turn, text)
    }

    pub fn system(turn: u64, text: impl Into<String>) -> Self {
        Self::new(Role::System, turn, text)
    }

    pub fn tool(
        turn: u64,
        tool: impl Into<String>,
        text: impl Into<String>,
        output_hash: impl Into<String>,
    ) -> Self {
        let mut item = Self::new(Role::Tool, turn, text);
        item.tool = Some(tool.into());
        item.output_hash = Some(output_hash.into());
        item
    }

    pub fn thinking(turn: u64, text: impl Into<String>) -> Self {
        let mut item = Self::new(Role::Assistant, turn, text);
        item.thinking = true;
        item
    }

    fn new(role: Role, turn: u64, text: impl Into<String>) -> Self {
        Self {
            role,
            text: text.into(),
            turn,
            tool: None,
            thinking: false,
            output_hash: None,
        }
    }

    /// The deterministic one-line rendering used inside segment 6.
    pub fn render(&self) -> String {
        match &self.tool {
            Some(tool) => format!(
                "[{turn}] {tool}: {text}",
                turn = self.turn,
                text = self.text
            ),
            None => format!(
                "[{turn}] {role}: {text}",
                turn = self.turn,
                role = self.role.as_str(),
                text = self.text
            ),
        }
    }

    /// The estimated token cost of the item's text.
    pub fn tokens(&self) -> u64 {
        estimate_tokens(&self.text)
    }

    /// Whether this item is a compaction summary rather than raw text.
    ///
    /// Summaries use turn zero and the system role. They are not part of the
    /// raw verbatim buffer, so the 15% cap does not count them.
    pub fn is_summary(&self) -> bool {
        self.role == Role::System && self.turn == 0 && self.tool.is_none() && !self.thinking
    }
}

/// A built-in tool description, rendered into segment 2.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
}

impl ToolSpec {
    pub fn new(name: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
        }
    }
}

/// Everything the layout assembler needs.
#[derive(Debug, Clone, Copy)]
pub struct LayoutParts<'a> {
    pub prompt: &'a ComposedPrompt,
    pub tool_specs: &'a [ToolSpec],
    pub memory: &'a MemoryChain,
    pub skills: &'a [String],
    pub deferred_tools: &'a [String],
    pub history: &'a [HistoryItem],
    pub volatile: &'a [String],
}

/// The seven rendered segments.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContextLayout {
    segments: Vec<Segment>,
}

impl ContextLayout {
    /// Builds a layout from an explicit segment list. Segments must be unique
    /// and in wire order.
    pub fn new(mut segments: Vec<Segment>) -> Result<Self, ContextError> {
        segments.sort_by_key(|segment| segment.id);
        for pair in segments.windows(2) {
            if pair[0].id == pair[1].id {
                return Err(ContextError::InvalidLayout(format!(
                    "segment {} appears twice",
                    pair[0].id.number()
                )));
            }
        }
        Ok(Self { segments })
    }

    /// Assembles the canonical layout. Tool specs, skills and deferred tools are
    /// sorted, so two runs with the same inputs render the same bytes.
    pub fn assemble(parts: LayoutParts<'_>) -> Result<Self, ContextError> {
        let mut tool_specs = parts.tool_specs.to_vec();
        tool_specs.sort_by(|left, right| left.name.cmp(&right.name));
        let mut skills = parts.skills.to_vec();
        skills.sort();
        let mut deferred = parts.deferred_tools.to_vec();
        deferred.sort();

        let tools = tool_specs
            .iter()
            .map(|spec| format!("- {}: {}", spec.name, spec.description))
            .collect::<Vec<_>>()
            .join("\n");
        let history = parts
            .history
            .iter()
            .map(HistoryItem::render)
            .collect::<Vec<_>>()
            .join("\n");

        Self::new(vec![
            Segment::new(SegmentId::SystemPrompt, parts.prompt.text.clone()),
            Segment::new(SegmentId::ToolSpecs, tools),
            Segment::new(SegmentId::Memory, parts.memory.render()),
            Segment::new(SegmentId::SkillsIndex, skills.join("\n")),
            Segment::new(SegmentId::DeferredTools, deferred.join("\n")),
            Segment::new(SegmentId::History, history),
            Segment::new(SegmentId::Volatile, parts.volatile.join("\n")),
        ])
    }

    pub fn segments(&self) -> &[Segment] {
        &self.segments
    }

    pub fn segment(&self, id: SegmentId) -> Option<&Segment> {
        self.segments.iter().find(|segment| segment.id == id)
    }

    /// The static prefix, segments 1–5.
    pub fn prefix(&self) -> impl Iterator<Item = &Segment> {
        self.segments
            .iter()
            .filter(|segment| segment.id.is_prefix())
    }

    /// The exact bytes a prompt cache would key on.
    pub fn prefix_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        for segment in self.prefix() {
            bytes.extend_from_slice(render_segment(segment).as_bytes());
        }
        bytes
    }

    /// The sha256 of [`Self::prefix_bytes`], hex encoded.
    pub fn prefix_hash(&self) -> String {
        let digest = Sha256::digest(self.prefix_bytes());
        let mut text = String::with_capacity(digest.len() * 2);
        for byte in digest {
            use std::fmt::Write as _;
            let _ = write!(text, "{byte:02x}");
        }
        text
    }

    /// The whole layout, prefix and tail.
    pub fn render(&self) -> String {
        self.segments
            .iter()
            .map(render_segment)
            .collect::<Vec<_>>()
            .join("")
    }

    pub fn estimated_tokens(&self) -> u64 {
        self.segments.iter().fold(0u64, |total, segment| {
            total.saturating_add(estimate_tokens(&segment.content))
        })
    }

    /// Replaces segment 7, leaving the prefix and history untouched.
    pub fn with_volatile(&self, volatile: impl Into<String>) -> Self {
        let mut segments: Vec<Segment> = self
            .segments
            .iter()
            .filter(|segment| segment.id != SegmentId::Volatile)
            .cloned()
            .collect();
        segments.push(Segment::new(SegmentId::Volatile, volatile));
        Self { segments }
    }

    /// Replaces segment 6, leaving the prefix untouched.
    pub fn with_history(&self, history: &[HistoryItem]) -> Self {
        let rendered = history
            .iter()
            .map(HistoryItem::render)
            .collect::<Vec<_>>()
            .join("\n");
        let mut segments: Vec<Segment> = self
            .segments
            .iter()
            .filter(|segment| segment.id != SegmentId::History)
            .cloned()
            .collect();
        segments.push(Segment::new(SegmentId::History, rendered));
        segments.sort_by_key(|segment| segment.id);
        Self { segments }
    }
}

fn render_segment(segment: &Segment) -> String {
    format!(
        "## {title}\n{content}\n",
        title = segment.id.title(),
        content = segment.content.trim_end()
    )
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn layout() -> ContextLayout {
        ContextLayout::new(vec![
            Segment::new(SegmentId::SystemPrompt, "base"),
            Segment::new(SegmentId::ToolSpecs, "- read"),
            Segment::new(SegmentId::Memory, ""),
            Segment::new(SegmentId::SkillsIndex, ""),
            Segment::new(SegmentId::DeferredTools, ""),
            Segment::new(SegmentId::History, "hello"),
            Segment::new(SegmentId::Volatile, "today"),
        ])
        .expect("layout")
    }

    #[test]
    fn segments_are_numbered_and_sorted() {
        let layout = layout();
        let numbers: Vec<u8> = layout
            .segments()
            .iter()
            .map(|segment| segment.id.number())
            .collect();
        assert_eq!(numbers, vec![1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(
            layout
                .segment(SegmentId::History)
                .map(|s| s.content.as_str()),
            Some("hello")
        );
    }

    #[test]
    fn a_duplicate_segment_is_rejected() {
        let error = ContextLayout::new(vec![
            Segment::new(SegmentId::SystemPrompt, "a"),
            Segment::new(SegmentId::SystemPrompt, "b"),
        ])
        .expect_err("duplicate");
        assert!(matches!(error, ContextError::InvalidLayout(_)));
    }

    #[test]
    fn the_prefix_hash_ignores_history_and_volatile() {
        let layout = layout();
        let hash = layout.prefix_hash();
        let changed = layout
            .with_volatile("tomorrow")
            .with_history(&[HistoryItem::user(1, "new")]);
        assert_eq!(changed.prefix_hash(), hash);
        assert_ne!(changed.render(), layout.render());
    }

    #[test]
    fn the_prefix_hash_changes_with_a_prefix_segment() {
        let layout = layout();
        let mut segments = layout.segments().to_vec();
        for segment in &mut segments {
            if segment.id == SegmentId::ToolSpecs {
                segment.content = "- read\n- write".to_string();
            }
        }
        let changed = ContextLayout::new(segments).expect("layout");
        assert_ne!(changed.prefix_hash(), layout.prefix_hash());
    }

    #[test]
    fn rendering_is_deterministic() {
        let first = layout().render();
        let second = layout().render();
        assert_eq!(first, second);
        assert!(first.contains("## system\nbase\n"));
        assert!(first.contains("## history\nhello\n"));
    }

    #[test]
    fn assembling_sorts_tools_and_skills() {
        let prompt = ComposedPrompt {
            provider: "echo".to_string(),
            text: "base".to_string(),
            overlay_applied: false,
        };
        let memory = MemoryChain::default();
        let tools = vec![ToolSpec::new("write", "w"), ToolSpec::new("read", "r")];
        let skills = vec!["b".to_string(), "a".to_string()];
        let deferred = vec!["z".to_string(), "y".to_string()];
        let layout = ContextLayout::assemble(LayoutParts {
            prompt: &prompt,
            tool_specs: &tools,
            memory: &memory,
            skills: &skills,
            deferred_tools: &deferred,
            history: &[],
            volatile: &[],
        })
        .expect("layout");

        assert_eq!(
            layout
                .segment(SegmentId::ToolSpecs)
                .map(|s| s.content.as_str()),
            Some("- read: r\n- write: w")
        );
        assert_eq!(
            layout
                .segment(SegmentId::SkillsIndex)
                .map(|s| s.content.as_str()),
            Some("a\nb")
        );
        assert_eq!(
            layout
                .segment(SegmentId::DeferredTools)
                .map(|s| s.content.as_str()),
            Some("y\nz")
        );
    }
}
