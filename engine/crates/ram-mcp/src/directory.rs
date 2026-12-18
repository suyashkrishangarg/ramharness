//! The connector directory: well-known MCP servers that can be added by name
//! (ADR 0042), as Cowork's connector directory offers them.
//!
//! The catalog is compiled in from `connectors.json`. Every entry was checked
//! against the provider's own documentation when it was added; each keeps
//! its `docs` link so it can be checked again. Adding one writes an ordinary
//! `mcpServers` entry, so nothing about a connector is special afterwards.

use serde::Deserialize;
use serde_json::Value;
use serde_json::json;

const CATALOG: &str = include_str!("connectors.json");

/// One connector of the directory.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct Connector {
    pub name: String,
    pub title: String,
    pub category: String,
    pub description: String,
    /// A Streamable HTTP server's endpoint.
    #[serde(default)]
    pub url: Option<String>,
    /// A stdio server's program and arguments; `{path}` is filled in.
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    /// The program that must be on PATH (`npx`, `uvx`).
    #[serde(default)]
    pub requires: Option<String>,
    /// `oauth` (sign in with `ramharness mcp login`) or `none`.
    pub auth: String,
    #[serde(default)]
    pub note: Option<String>,
    pub docs: String,
}

impl Connector {
    /// Whether the server needs a folder (`{path}` in its arguments).
    pub fn needs_path(&self) -> bool {
        self.args.iter().any(|arg| arg.contains("{path}"))
    }

    /// The `mcpServers` entry for this connector, with `{path}` filled in.
    pub fn entry(&self, path: Option<&str>) -> Result<Value, String> {
        if let Some(url) = &self.url {
            return Ok(json!({"type": "http", "url": url, "headers": {}}));
        }
        let command = self
            .command
            .as_deref()
            .ok_or_else(|| format!("connector {} has neither url nor command", self.name))?;
        if self.needs_path() && path.is_none_or(str::is_empty) {
            return Err(format!(
                "connector {} needs a folder: pass --path <folder>",
                self.name
            ));
        }
        let args: Vec<String> = self
            .args
            .iter()
            .map(|arg| arg.replace("{path}", path.unwrap_or_default()))
            .collect();
        Ok(json!({"command": command, "args": args, "env": {}}))
    }
}

/// The directory, in catalog order.
pub fn catalog() -> Vec<Connector> {
    // The catalog is part of the build; a parse error fails the tests.
    serde_json::from_str(CATALOG).unwrap_or_default()
}

/// The connector named `name`.
pub fn find(name: &str) -> Option<Connector> {
    catalog()
        .into_iter()
        .find(|connector| connector.name == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_catalog_parses_and_every_entry_is_complete() {
        let all = catalog();
        assert!(all.len() >= 10, "{}", all.len());
        let mut names: Vec<&str> = all.iter().map(|c| c.name.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), all.len(), "names are unique");
        for connector in &all {
            assert!(
                connector.url.is_some() != connector.command.is_some(),
                "{}: exactly one of url and command",
                connector.name
            );
            if let Some(url) = &connector.url {
                assert!(url.starts_with("https://"), "{url}");
            }
            assert!(matches!(connector.auth.as_str(), "oauth" | "none"));
            assert!(connector.docs.starts_with("https://"));
            assert!(
                connector
                    .name
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
            );
        }
    }

    #[test]
    fn entries_are_mcp_servers_entries_with_the_path_filled_in() {
        let notion = find("notion").expect("notion");
        assert_eq!(
            notion.entry(None).expect("entry"),
            json!({"type": "http", "url": "https://mcp.notion.com/mcp", "headers": {}})
        );
        let git = find("git").expect("git");
        assert!(git.needs_path());
        assert!(git.entry(None).is_err());
        assert_eq!(
            git.entry(Some("C:/repo")).expect("entry")["args"],
            json!(["mcp-server-git", "--repository", "C:/repo"])
        );
        assert!(find("no-such").is_none());
    }
}
