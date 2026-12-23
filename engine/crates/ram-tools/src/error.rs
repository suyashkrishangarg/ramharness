//! Model-visible failures and results.
//!
//! A failure is not an exception: the loop keeps running, and the model gets a
//! message plus a remedy it can act on. The code is stable enough for tests and
//! telemetry, the message and remedy are prose.

use ram_sandbox::DenialExplanation;
use serde::Serialize;

/// Stable failure categories.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolErrorCode {
    UnknownTool,
    InvalidArguments,
    Denied,
    NotFound,
    NotAFile,
    Unsupported,
    AmbiguousMatch,
    NoMatch,
    PatchFailed,
    Io,
    Timeout,
    Cancelled,
    CommandFailed,
    Backend,
}

impl ToolErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::UnknownTool => "unknown_tool",
            Self::InvalidArguments => "invalid_arguments",
            Self::Denied => "denied",
            Self::NotFound => "not_found",
            Self::NotAFile => "not_a_file",
            Self::Unsupported => "unsupported",
            Self::AmbiguousMatch => "ambiguous_match",
            Self::NoMatch => "no_match",
            Self::PatchFailed => "patch_failed",
            Self::Io => "io",
            Self::Timeout => "timeout",
            Self::Cancelled => "cancelled",
            Self::CommandFailed => "command_failed",
            Self::Backend => "backend",
        }
    }
}

/// A tool call that did not produce a usable result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ToolFailure {
    pub code: ToolErrorCode,
    pub message: String,
    pub remedy: String,
}

impl ToolFailure {
    pub fn new(code: ToolErrorCode, message: impl Into<String>, remedy: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            remedy: remedy.into(),
        }
    }

    pub fn invalid(message: impl Into<String>, remedy: impl Into<String>) -> Self {
        Self::new(ToolErrorCode::InvalidArguments, message, remedy)
    }

    pub fn denied(explanation: DenialExplanation) -> Self {
        Self::new(
            ToolErrorCode::Denied,
            explanation.message,
            explanation.remedy,
        )
    }

    pub fn unknown_tool(name: &str, known: &[&str]) -> Self {
        let suggestions = closest_names(name, known);
        let remedy = if suggestions.is_empty() {
            format!("Use one of: {}.", known.join(", "))
        } else {
            format!(
                "Did you mean {}? Use one of: {}.",
                suggestions.join(" or "),
                known.join(", ")
            )
        };
        Self::new(
            ToolErrorCode::UnknownTool,
            format!("there is no tool named `{name}`"),
            remedy,
        )
    }

    pub fn io(path: &std::path::Path, error: &std::io::Error) -> Self {
        Self::new(
            ToolErrorCode::Io,
            format!("could not access {}: {error}", path.display()),
            "Check that the path exists and is readable, then retry.",
        )
    }

    pub fn render(&self) -> String {
        format!(
            "{}: {}\nRemedy: {}",
            self.code.as_str(),
            self.message,
            self.remedy
        )
    }
}

fn closest_names<'a>(name: &str, known: &'a [&str]) -> Vec<&'a str> {
    let name = name.to_ascii_lowercase();
    let letters = |text: &str| text.chars().collect::<Vec<char>>();
    known
        .iter()
        .copied()
        .filter(|candidate| {
            candidate.starts_with(&name)
                || name.starts_with(candidate)
                || edit_distance(&letters(&name), &letters(candidate)) <= 2
        })
        .collect()
}

/// How many characters to add, drop or change to turn one into the other.
pub(crate) fn edit_distance(left: &[char], right: &[char]) -> usize {
    let mut previous: Vec<usize> = (0..=right.len()).collect();
    let mut current = vec![0; right.len() + 1];
    for (row, left_char) in left.iter().enumerate() {
        current[0] = row + 1;
        for (column, right_char) in right.iter().enumerate() {
            let cost = usize::from(left_char != right_char);
            current[column + 1] = (previous[column + 1] + 1)
                .min(current[column] + 1)
                .min(previous[column] + cost);
        }
        std::mem::swap(&mut previous, &mut current);
    }
    previous[right.len()]
}

/// Non-fatal facts about one tool run.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ToolMetadata {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backend: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub truncated: bool,
    #[serde(default)]
    pub denial_count: usize,
    /// Structured refusals, each naming the operation and, when known, the path.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub violations: Vec<ram_sandbox::SandboxViolation>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// One tool call's outcome.
#[derive(Debug, Clone, Serialize)]
pub struct ToolResult {
    pub call_id: String,
    pub tool: String,
    pub ok: bool,
    /// What the model reads. For failures this includes the remedy.
    pub output: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure: Option<ToolFailure>,
    pub metadata: ToolMetadata,
}

impl ToolResult {
    pub fn success(
        call_id: impl Into<String>,
        tool: impl Into<String>,
        output: impl Into<String>,
        metadata: ToolMetadata,
    ) -> Self {
        Self {
            call_id: call_id.into(),
            tool: tool.into(),
            ok: true,
            output: output.into(),
            failure: None,
            metadata,
        }
    }

    pub fn failed(
        call_id: impl Into<String>,
        tool: impl Into<String>,
        failure: ToolFailure,
        metadata: ToolMetadata,
    ) -> Self {
        let output = failure.render();
        Self::failed_with_output(call_id, tool, output, failure, metadata)
    }

    /// A call that was stopped before it could produce a real outcome.
    pub fn cancelled(call_id: impl Into<String>, tool: impl Into<String>) -> Self {
        Self::failed(
            call_id,
            tool,
            ToolFailure::new(
                ToolErrorCode::Cancelled,
                "the tool call was cancelled before it ran",
                "Re-run the call if you still need its result.",
            ),
            ToolMetadata::default(),
        )
    }

    /// A failure that keeps the command's output above the remedy.
    pub fn failed_with_output(
        call_id: impl Into<String>,
        tool: impl Into<String>,
        output: impl Into<String>,
        failure: ToolFailure,
        metadata: ToolMetadata,
    ) -> Self {
        Self {
            call_id: call_id.into(),
            tool: tool.into(),
            ok: false,
            output: output.into(),
            failure: Some(failure),
            metadata,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn a_failure_always_renders_its_remedy() {
        let failure =
            ToolFailure::invalid("offset must be at least 1", "Pass offset=1 or omit it.");
        let rendered = failure.render();
        assert!(rendered.starts_with("invalid_arguments: "));
        assert!(rendered.contains("Remedy: Pass offset=1"));
    }

    #[test]
    fn unknown_tools_suggest_near_matches() {
        let failure = ToolFailure::unknown_tool("reed", &["read", "grep", "bash"]);
        assert!(failure.remedy.contains("read"));
        assert_eq!(failure.code, ToolErrorCode::UnknownTool);
    }

    #[test]
    fn distance_is_symmetric_enough_for_suggestions() {
        assert_eq!(edit_distance(&['a', 'b'], &['a', 'b']), 0);
        assert_eq!(edit_distance(&['a', 'x'], &['a', 'b']), 1);
        assert_eq!(edit_distance(&[], &['a', 'b', 'c']), 3);
    }
}
