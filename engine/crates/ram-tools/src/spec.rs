//! Tool definitions and the limits that keep one call bounded.
//!
//! The catalog is the single source of truth for tool names, classes and JSON
//! schemas. A provider adapter serializes [`catalog`] directly; tests use the
//! same list to catch a tool that exists in code but not in the schema.

use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;
use serde_json::json;

/// How a tool affects the workspace and system resources.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolClass {
    ReadOnly,
    Write,
    Exec,
    Mcp,
    Hook,
    Plugin,
    Forge,
    Browser,
}

impl ToolClass {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read_only",
            Self::Write => "write",
            Self::Exec => "exec",
            Self::Mcp => "mcp",
            Self::Hook => "hook",
            Self::Plugin => "plugin",
            Self::Forge => "forge",
            Self::Browser => "browser",
        }
    }

    pub fn is_read_only(self) -> bool {
        matches!(self, Self::ReadOnly)
    }

    pub fn is_write(self) -> bool {
        matches!(self, Self::Write | Self::Forge)
    }

    pub fn is_exec(self) -> bool {
        matches!(self, Self::Exec | Self::Hook)
    }

    pub fn is_extension(self) -> bool {
        matches!(self, Self::Mcp | Self::Plugin | Self::Browser)
    }
}

/// One tool's public definition.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    pub class: ToolClass,
    pub parameters: Value,
}

/// Bounds applied by the dispatch pipeline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Limits {
    pub max_read_lines: usize,
    pub max_line_chars: usize,
    pub max_output_bytes: usize,
    pub max_command_bytes: usize,
    pub max_glob_results: usize,
    pub max_grep_matches: usize,
    pub max_list_entries: usize,
    pub max_file_bytes: usize,
    pub default_shell_timeout_ms: u64,
    pub max_shell_timeout_ms: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_read_lines: 2000,
            max_line_chars: 2000,
            max_output_bytes: crate::reduce::MAX_OUTPUT_BYTES,
            max_command_bytes: crate::reduce::MAX_COMMAND_BYTES,
            max_glob_results: 500,
            max_grep_matches: 200,
            max_list_entries: 1000,
            max_file_bytes: 2 * 1024 * 1024,
            default_shell_timeout_ms: 120_000,
            max_shell_timeout_ms: 600_000,
        }
    }
}

/// Every built-in tool, in stable order.
pub fn catalog() -> Vec<ToolSpec> {
    vec![
        ToolSpec {
            name: "read",
            description: "Read a file from the workspace: text, or the text of a PDF, Word, Excel or PowerPoint file. Returns numbered lines and records the path for later edits.",
            class: ToolClass::ReadOnly,
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Workspace-relative, absolute or ~/ path." },
                    "offset": { "type": "integer", "minimum": 1, "description": "1-based first line. Default 1." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 5000, "description": "Maximum lines to return. Default 2000." }
                },
                "required": ["path"],
                "additionalProperties": false
            }),
        },
        ToolSpec {
            name: "glob",
            description: "Find files by glob pattern. Results are workspace-relative and sorted by modification time.",
            class: ToolClass::ReadOnly,
            parameters: json!({
                "type": "object",
                "properties": {
                    "pattern": { "type": "string", "description": "Glob such as `**/*.rs` or `src/**/*.ts`." },
                    "path": { "type": "string", "description": "Directory to search. Default the workspace root." }
                },
                "required": ["pattern"],
                "additionalProperties": false
            }),
        },
        ToolSpec {
            name: "grep",
            description: "Search file contents with a regular expression. Returns path:line:text matches. Skips files .gitignore leaves out, unless `path` names their folder.",
            class: ToolClass::ReadOnly,
            parameters: json!({
                "type": "object",
                "properties": {
                    "pattern": { "type": "string", "description": "Regular expression, or a literal when fixed_strings is true." },
                    "path": { "type": "string", "description": "File or directory to search. Default the workspace root." },
                    "include": { "type": "string", "description": "Only search files matching this glob, such as `*.rs`." },
                    "case_sensitive": { "type": "boolean", "description": "Default true." },
                    "fixed_strings": { "type": "boolean", "description": "Treat the pattern as a literal string." },
                    "files_only": { "type": "boolean", "description": "Return only the paths of matching files, each with its number of matching lines." },
                    "max_matches": { "type": "integer", "minimum": 1, "maximum": 2000, "description": "Default 200." }
                },
                "required": ["pattern"],
                "additionalProperties": false
            }),
        },
        ToolSpec {
            name: "list_dir",
            description: "List a directory as a depth-limited tree. Ignore-aware and capped.",
            class: ToolClass::ReadOnly,
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Directory to list. Default the workspace root." },
                    "depth": { "type": "integer", "minimum": 1, "maximum": 4, "description": "Tree depth. Default 1." }
                },
                "required": [],
                "additionalProperties": false
            }),
        },
        ToolSpec {
            name: "edit",
            description: "Replace text in one file. Tries exact, trailing-whitespace, indentation and fuzzy matching; refuses to guess when a match is ambiguous. To create a new file, pass an empty old_string and the whole content as new_string.",
            class: ToolClass::Write,
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Workspace-relative, absolute or ~/ path." },
                    "old_string": { "type": "string", "description": "Exact text to replace, including indentation when possible. Empty creates a file that does not exist yet." },
                    "new_string": { "type": "string", "description": "Replacement text." },
                    "replace_all": { "type": "boolean", "description": "Replace every exact/whitespace/indentation match. Default false; fuzzy matches are never replaced in bulk." }
                },
                "required": ["path", "old_string", "new_string"],
                "additionalProperties": false
            }),
        },
        ToolSpec {
            name: "write",
            description: "Write a whole file: create it, or replace one you have read in this session (refused if it changed since). For changes to part of a file use `edit`.",
            class: ToolClass::Write,
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Workspace-relative, absolute or ~/ path. Missing folders are created." },
                    "content": { "type": "string", "description": "The complete file content." }
                },
                "required": ["path", "content"],
                "additionalProperties": false
            }),
        },
        ToolSpec {
            name: "notebook_edit",
            description: "Change one cell of a Jupyter notebook (.ipynb) you have read: replace its source, insert a new cell after it (or first, without cell_id), or delete it.",
            class: ToolClass::Write,
            parameters: json!({
                "type": "object",
                "properties": {
                    "notebook_path": { "type": "string", "description": "The .ipynb file." },
                    "cell_id": { "type": "string", "description": "The cell's id, or its number as read shows it." },
                    "new_source": { "type": "string", "description": "The cell's new source (empty for delete)." },
                    "cell_type": { "type": "string", "enum": ["code", "markdown", "raw"], "description": "Required for insert; changes the type on replace." },
                    "edit_mode": { "type": "string", "enum": ["replace", "insert", "delete"], "description": "Default replace." }
                },
                "required": ["notebook_path", "new_source"],
                "additionalProperties": false
            }),
        },
        ToolSpec {
            name: "apply_patch",
            description: "Apply a multi-file patch atomically. Supports Add File, Update File (including Move to) and Delete File sections.",
            class: ToolClass::Write,
            parameters: json!({
                "type": "object",
                "properties": {
                    "patch": { "type": "string", "description": "A patch beginning with `*** Begin Patch` and ending with `*** End Patch`." }
                },
                "required": ["patch"],
                "additionalProperties": false
            }),
        },
        ToolSpec {
            name: "bash",
            description: "Run a bash command inside the sandbox. The working directory defaults to the workspace root.",
            class: ToolClass::Exec,
            parameters: json!({
                "type": "object",
                "properties": {
                    "command": { "type": "string", "description": "Script passed to bash -c." },
                    "timeout_ms": { "type": "integer", "minimum": 1, "maximum": 600000, "description": "Default 120000." },
                    "cwd": { "type": "string", "description": "Working directory inside the workspace." },
                    "description": { "type": "string", "description": "Short human-readable purpose." }
                },
                "required": ["command"],
                "additionalProperties": false
            }),
        },
        ToolSpec {
            name: "pwsh",
            description: "Run a PowerShell command inside the sandbox. Uses pwsh when present, otherwise Windows PowerShell.",
            class: ToolClass::Exec,
            parameters: json!({
                "type": "object",
                "properties": {
                    "command": { "type": "string", "description": "Script passed to PowerShell." },
                    "timeout_ms": { "type": "integer", "minimum": 1, "maximum": 600000, "description": "Default 120000." },
                    "cwd": { "type": "string", "description": "Working directory inside the workspace." },
                    "description": { "type": "string", "description": "Short human-readable purpose." }
                },
                "required": ["command"],
                "additionalProperties": false
            }),
        },
    ]
}

/// Tool names, in catalog order.
pub fn tool_names() -> Vec<&'static str> {
    catalog().iter().map(|spec| spec.name).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_catalog_has_the_ten_tools() {
        assert_eq!(
            tool_names(),
            vec![
                "read",
                "glob",
                "grep",
                "list_dir",
                "edit",
                "write",
                "notebook_edit",
                "apply_patch",
                "bash",
                "pwsh"
            ]
        );
    }

    #[test]
    fn every_schema_is_an_object_with_required_fields() {
        for spec in catalog() {
            assert_eq!(spec.parameters["type"], "object", "{}", spec.name);
            assert_eq!(
                spec.parameters["additionalProperties"], false,
                "{}",
                spec.name
            );
            assert!(
                spec.parameters["required"].is_array(),
                "{} has no required list",
                spec.name
            );
        }
    }
}
