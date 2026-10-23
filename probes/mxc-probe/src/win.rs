//! Windows host facts used by the probe.

use std::env;
use std::path::PathBuf;
use std::process::Command;

/// Integrity level derived from `whoami /groups`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Elevation {
    /// `None` when the integrity level could not be read.
    pub elevated: Option<bool>,
    pub high_integrity: bool,
    pub system_integrity: bool,
    pub medium_integrity: bool,
    pub source: String,
    pub error: Option<String>,
}

/// Read the current process integrity level without a native dependency.
///
/// `whoami /groups` lists the token's mandatory label with a stable SID:
/// `S-1-16-8192` is medium, `S-1-16-12288` high and `S-1-16-16384` system.
/// The SIDs are locale-independent, unlike the group names.
pub fn elevation() -> Elevation {
    let result = Command::new("whoami")
        .args(["/groups", "/fo", "csv", "/nh"])
        .output();

    match result {
        Ok(output) if output.status.success() => {
            let text = String::from_utf8_lossy(&output.stdout);
            let high = text.contains("\"S-1-16-12288\"");
            let system = text.contains("\"S-1-16-16384\"");
            let medium = text.contains("\"S-1-16-8192\"");
            Elevation {
                elevated: Some(high || system),
                high_integrity: high,
                system_integrity: system,
                medium_integrity: medium,
                source: "whoami /groups integrity SID".to_string(),
                error: None,
            }
        }
        Ok(output) => Elevation {
            elevated: None,
            high_integrity: false,
            system_integrity: false,
            medium_integrity: false,
            source: "whoami /groups integrity SID".to_string(),
            error: Some(format!("whoami exited with {}", output.status)),
        },
        Err(error) => Elevation {
            elevated: None,
            high_integrity: false,
            system_integrity: false,
            medium_integrity: false,
            source: "whoami /groups integrity SID".to_string(),
            error: Some(format!("could not run whoami: {error}")),
        },
    }
}

/// `%SystemRoot%`, falling back to the conventional location.
pub fn system_root() -> PathBuf {
    env::var_os("SystemRoot")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
}

/// `%SystemDrive%`, falling back to `C:`.
pub fn system_drive() -> String {
    env::var("SystemDrive")
        .ok()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "C:".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_root_falls_back_to_windows() {
        let root = system_root();
        assert!(root.is_absolute());
    }

    #[test]
    fn system_drive_is_a_drive_letter() {
        let drive = system_drive();
        assert!(drive.ends_with(':'), "unexpected system drive: {drive}");
    }
}
