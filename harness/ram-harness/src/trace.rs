//! Trace bundles: an append-only JSONL event log plus a summary document.
//!
//! Every recorded string passes through the [`Redactor`] before it reaches disk.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::redact::Redactor;

/// Summary written next to `trace.jsonl`.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunSummary {
    pub schema: String,
    pub run_id: String,
    pub task_id: String,
    pub task_title: String,
    pub harness: String,
    pub model: String,
    #[serde(default)]
    pub sandbox: String,
    pub started_unix_ms: u64,
    pub duration_ms: u64,
    pub prompt: String,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub passed: bool,
    pub usage: UsageReport,
    pub verification: VerificationReport,
    pub workdir: String,
    pub trace_path: String,
    pub gateway_log: Option<String>,
    pub error: Option<String>,
}

/// Token usage and what it cost.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageReport {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub reasoning_tokens: u64,
    pub total_tokens: u64,
    pub cost_usd: f64,
    pub pricing: String,
    /// Tokens per `provider:model`, from the `model.call` events, when the
    /// harness reports them (ramharness). Shows how a routed run split its
    /// work between models.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub by_model: std::collections::BTreeMap<String, ModelUsage>,
}

/// One model's share of a run.
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ModelUsage {
    pub calls: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub total_tokens: u64,
}

/// Result of the task's verification script.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VerificationReport {
    pub script: String,
    pub exit_code: Option<i32>,
    pub passed: bool,
    pub duration_ms: u64,
    pub output: String,
}

/// Append-only JSONL writer for one run.
pub struct TraceWriter {
    file: BufWriter<File>,
    redactor: Redactor,
    sequence: u64,
}

impl TraceWriter {
    /// Create a trace file. The caller creates the directory.
    pub fn create(path: &Path, redactor: Redactor) -> std::io::Result<Self> {
        Ok(Self {
            file: BufWriter::new(File::create(path)?),
            redactor,
            sequence: 0,
        })
    }

    /// Append one event. Returns the sequence number.
    pub fn event(&mut self, kind: &str, data: Value) -> std::io::Result<u64> {
        self.sequence += 1;
        let record = json!({
            "seq": self.sequence,
            "atUnixMs": unix_millis(),
            "kind": kind,
            "data": redact_value(data, &self.redactor),
        });
        writeln!(self.file, "{record}")?;
        self.file.flush()?;
        Ok(self.sequence)
    }

    /// Flush and return the number of events written.
    pub fn finish(mut self) -> std::io::Result<u64> {
        self.file.flush()?;
        Ok(self.sequence)
    }
}

/// Write a redacted summary document.
pub fn write_summary(
    path: &Path,
    summary: &RunSummary,
    redactor: &Redactor,
) -> std::io::Result<()> {
    let value = serde_json::to_value(summary).unwrap_or(Value::Null);
    std::fs::write(
        path,
        format!(
            "{}\n",
            serde_json::to_string_pretty(&redact_value(value, redactor)).unwrap_or_default()
        ),
    )
}

/// Load a summary document written by an earlier run.
pub fn read_summary(path: &Path) -> Result<RunSummary, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("could not read {}: {error}", path.display()))?;
    serde_json::from_str(&text)
        .map_err(|error| format!("invalid summary {}: {error}", path.display()))
}

fn redact_value(value: Value, redactor: &Redactor) -> Value {
    match value {
        Value::String(text) => Value::String(redactor.redact(&text)),
        Value::Array(items) => Value::Array(
            items
                .into_iter()
                .map(|item| redact_value(item, redactor))
                .collect(),
        ),
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(key, value)| (key, redact_value(value, redactor)))
                .collect(),
        ),
        other => other,
    }
}

fn unix_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| u64::try_from(duration.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("ram-harness-test-{}-{name}", std::process::id()))
    }

    #[test]
    fn trace_events_are_jsonl_and_redacted() {
        let path = temp_path("trace.jsonl");
        let mut redactor = Redactor::default();
        redactor.add_secret("nvapi-abcdefghijklmnop");
        let mut writer = TraceWriter::create(&path, redactor).expect("trace");
        writer
            .event("prompt", json!({"text": "use nvapi-abcdefghijklmnop"}))
            .expect("event");
        writer
            .event(
                "done",
                json!({"nested": {"key": "sk-123456789012345678901234"}}),
            )
            .expect("event");
        assert_eq!(writer.finish().expect("finish"), 2);

        let text = std::fs::read_to_string(&path).expect("read trace");
        assert_eq!(text.lines().count(), 2);
        assert!(text.contains("\"seq\":1"));
        assert!(text.contains("\"kind\":\"prompt\""));
        assert!(!text.contains("abcdefghijklmnop"));
        assert!(!text.contains("123456789012345678901234"));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn summary_round_trips() {
        let path = temp_path("summary.json");
        let redactor = Redactor::default();
        let summary = RunSummary {
            schema: "ramharness.harness.run.v1".to_string(),
            run_id: "0001-ramharness-1".to_string(),
            task_id: "0001".to_string(),
            task_title: "title".to_string(),
            harness: "ramharness".to_string(),
            model: "model".to_string(),
            sandbox: "workspace-write".to_string(),
            started_unix_ms: 1,
            duration_ms: 2,
            prompt: "prompt".to_string(),
            exit_code: Some(0),
            timed_out: false,
            passed: true,
            usage: UsageReport {
                input_tokens: 3,
                output_tokens: 4,
                reasoning_tokens: 0,
                total_tokens: 7,
                cost_usd: 0.0,
                pricing: "nim-free-dev".to_string(),
                by_model: Default::default(),
            },
            verification: VerificationReport {
                script: "verify.ps1".to_string(),
                exit_code: Some(0),
                passed: true,
                duration_ms: 1,
                output: "ok".to_string(),
            },
            workdir: "work".to_string(),
            trace_path: "trace.jsonl".to_string(),
            gateway_log: None,
            error: None,
        };
        write_summary(&path, &summary, &redactor).expect("write");
        let loaded = read_summary(&path).expect("read");
        assert_eq!(loaded.run_id, "0001-ramharness-1");
        assert!(loaded.passed);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn summary_redacts_prompt_and_error() {
        let path = temp_path("summary-redacted.json");
        let mut redactor = Redactor::default();
        redactor.add_secret("nvapi-abcdefghijklmnop");
        let mut summary = RunSummary {
            schema: "ramharness.harness.run.v1".to_string(),
            run_id: "r".to_string(),
            task_id: "0001".to_string(),
            task_title: "title".to_string(),
            harness: "ramharness".to_string(),
            model: "model".to_string(),
            sandbox: "workspace-write".to_string(),
            started_unix_ms: 1,
            duration_ms: 2,
            prompt: "nvapi-abcdefghijklmnop".to_string(),
            exit_code: None,
            timed_out: false,
            passed: false,
            usage: UsageReport::default(),
            verification: VerificationReport::default(),
            workdir: "work".to_string(),
            trace_path: "trace.jsonl".to_string(),
            gateway_log: None,
            error: Some("bad nvapi-abcdefghijklmnop".to_string()),
        };
        summary.passed = false;
        write_summary(&path, &summary, &redactor).expect("write");
        let text = std::fs::read_to_string(&path).expect("read");
        assert!(!text.contains("abcdefghijklmnop"));
        assert!(text.contains("<redacted>"));
        let _ = std::fs::remove_file(path);
    }
}
