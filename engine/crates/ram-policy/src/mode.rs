//! Permission modes.
//!
//! A mode is the baseline used when no rule matches. It never overrides a
//! deny rule, a protected path or the project trust gate.

use serde::Deserialize;
use serde::Serialize;

/// How much the engine may do without asking.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PermissionMode {
    /// Reads are automatic; writes and commands need approval.
    ReadOnly,
    /// Reads and workspace writes are automatic; commands need approval.
    #[default]
    WorkspaceWrite,
    /// Everything is automatic. Requires an explicit opt-in and a sandbox.
    DangerFullAccess,
}

impl PermissionMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read-only",
            Self::WorkspaceWrite => "workspace-write",
            Self::DangerFullAccess => "danger-full-access",
        }
    }

    /// Parses the CLI spelling, accepting `-` or `_` separators.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "read-only" | "read_only" | "readonly" => Some(Self::ReadOnly),
            "workspace-write" | "workspace_write" | "workspace" => Some(Self::WorkspaceWrite),
            "danger-full-access" | "danger_full_access" | "full" => Some(Self::DangerFullAccess),
            _ => None,
        }
    }

    /// Whether the mode can allow a write without asking, assuming the call is
    /// otherwise inside the workspace and a sandbox is selected.
    pub fn allows_automatic_writes(self) -> bool {
        matches!(self, Self::WorkspaceWrite | Self::DangerFullAccess)
    }

    /// Relative permissiveness rank: higher means more permissive.
    pub fn permissiveness(self) -> u8 {
        match self {
            Self::ReadOnly => 0,
            Self::WorkspaceWrite => 1,
            Self::DangerFullAccess => 2,
        }
    }

    /// True when `self` allows strictly more than `limit`.
    pub fn exceeds(self, limit: Self) -> bool {
        self.permissiveness() > limit.permissiveness()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_names_round_trip() {
        for mode in [
            PermissionMode::ReadOnly,
            PermissionMode::WorkspaceWrite,
            PermissionMode::DangerFullAccess,
        ] {
            assert_eq!(PermissionMode::parse(mode.as_str()), Some(mode));
        }
    }

    #[test]
    fn underscore_spellings_are_accepted() {
        assert_eq!(
            PermissionMode::parse("read_only"),
            Some(PermissionMode::ReadOnly)
        );
        assert_eq!(
            PermissionMode::parse("danger_full_access"),
            Some(PermissionMode::DangerFullAccess)
        );
        assert_eq!(PermissionMode::parse("yolo"), None);
    }

    #[test]
    fn read_only_never_allows_automatic_writes() {
        assert!(!PermissionMode::ReadOnly.allows_automatic_writes());
        assert!(PermissionMode::WorkspaceWrite.allows_automatic_writes());
        assert!(PermissionMode::DangerFullAccess.allows_automatic_writes());
    }
}
