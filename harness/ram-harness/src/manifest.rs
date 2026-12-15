//! Task manifest: the stable description of one comparison task.

use std::path::Path;

use serde::{Deserialize, Serialize};

/// Schema written by every C0.6 manifest.
pub const MANIFEST_SCHEMA: &str = "ramharness.harness.tasks.v1";

/// A manifest is one JSON file with a fixed schema and an ordered task list.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Manifest {
    pub schema: String,
    pub tasks: Vec<Task>,
}

/// One task the Lab can run through any harness.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Task {
    /// Four-digit stable id, used in run directories and reports.
    pub id: String,
    pub title: String,
    /// Fixture directory, relative to the harness root, copied per run.
    pub repo: String,
    /// The exact prompt sent to every harness.
    pub prompt: String,
    /// Verification script, relative to the harness root.
    pub verify_script: String,
    /// Arguments passed to the verification script.
    #[serde(default)]
    pub verify_args: Vec<String>,
    /// Whole-run timeout.
    pub timeout_secs: u64,
}

/// Manifest loading and validation failures.
#[derive(Debug, thiserror::Error)]
pub enum ManifestError {
    #[error("could not read {path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("{path} is not valid JSON: {source}")]
    Json {
        path: String,
        #[source]
        source: serde_json::Error,
    },
    #[error("unsupported manifest schema {found:?}; expected {expected:?}")]
    Schema { found: String, expected: String },
    #[error("{0}")]
    Invalid(String),
}

impl Manifest {
    /// Load and validate a manifest.
    pub fn load(path: &Path) -> Result<Self, ManifestError> {
        let text = std::fs::read_to_string(path).map_err(|source| ManifestError::Io {
            path: path.display().to_string(),
            source,
        })?;
        let manifest: Self = serde_json::from_str(&text).map_err(|source| ManifestError::Json {
            path: path.display().to_string(),
            source,
        })?;
        manifest.validate()?;
        Ok(manifest)
    }

    /// Reject a manifest that cannot produce comparable runs.
    pub fn validate(&self) -> Result<(), ManifestError> {
        if self.schema != MANIFEST_SCHEMA {
            return Err(ManifestError::Schema {
                found: self.schema.clone(),
                expected: MANIFEST_SCHEMA.to_string(),
            });
        }
        if self.tasks.is_empty() {
            return Err(ManifestError::Invalid(
                "manifest contains no tasks".to_string(),
            ));
        }

        let mut seen = std::collections::HashSet::new();
        for task in &self.tasks {
            if task.id.len() != 4 || !task.id.chars().all(|ch| ch.is_ascii_digit()) {
                return Err(ManifestError::Invalid(format!(
                    "task id {:?} must be four digits",
                    task.id
                )));
            }
            if !seen.insert(task.id.clone()) {
                return Err(ManifestError::Invalid(format!(
                    "duplicate task id {}",
                    task.id
                )));
            }
            if task.prompt.trim().is_empty() {
                return Err(ManifestError::Invalid(format!(
                    "task {} has an empty prompt",
                    task.id
                )));
            }
            if task.repo.trim().is_empty() || task.verify_script.trim().is_empty() {
                return Err(ManifestError::Invalid(format!(
                    "task {} needs a repo and a verify script",
                    task.id
                )));
            }
            if !(1..=3_600).contains(&task.timeout_secs) {
                return Err(ManifestError::Invalid(format!(
                    "task {} timeout must be 1..=3600 seconds",
                    task.id
                )));
            }
        }
        Ok(())
    }

    /// Find one task by id.
    pub fn task(&self, id: &str) -> Option<&Task> {
        self.tasks.iter().find(|task| task.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(id: &str) -> Task {
        Task {
            id: id.to_string(),
            title: "title".to_string(),
            repo: "fixtures/workspace".to_string(),
            prompt: "do the thing".to_string(),
            verify_script: "tasks/verify.ps1".to_string(),
            verify_args: vec!["-Case".to_string(), id.to_string()],
            timeout_secs: 120,
        }
    }

    #[test]
    fn valid_manifest_has_twenty_unique_tasks() {
        let manifest = Manifest {
            schema: MANIFEST_SCHEMA.to_string(),
            tasks: (1..=20).map(|index| task(&format!("{index:04}"))).collect(),
        };
        assert!(manifest.validate().is_ok());
    }

    #[test]
    fn duplicate_id_is_rejected() {
        let manifest = Manifest {
            schema: MANIFEST_SCHEMA.to_string(),
            tasks: vec![task("0001"), task("0001")],
        };
        let error = manifest.validate().expect_err("duplicate must fail");
        assert!(error.to_string().contains("duplicate task id 0001"));
    }

    #[test]
    fn a_zero_timeout_is_rejected() {
        let mut bad = task("0001");
        bad.timeout_secs = 0;
        let manifest = Manifest {
            schema: MANIFEST_SCHEMA.to_string(),
            tasks: vec![bad],
        };
        let error = manifest.validate().expect_err("zero timeout must fail");
        assert!(error.to_string().contains("timeout must be"));
    }

    #[test]
    fn unknown_schema_is_rejected() {
        let manifest = Manifest {
            schema: "other".to_string(),
            tasks: vec![task("0001")],
        };
        let error = manifest.validate().expect_err("schema must fail");
        assert!(error.to_string().contains("unsupported manifest schema"));
    }
}
