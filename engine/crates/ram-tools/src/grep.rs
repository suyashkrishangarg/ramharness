//! `grep`: in-process regular-expression search over workspace files.

use std::path::PathBuf;

use globset::GlobBuilder;
use regex::RegexBuilder;

use crate::error::ToolFailure;
use crate::glob::relative_path;
use crate::glob::walk;
use crate::path::ProtectedPaths;
use crate::path::Workspace;
use crate::reduce::looks_binary;
use crate::spec::Limits;

/// A normalized grep request.
#[derive(Debug, Clone)]
pub struct GrepRequest {
    pub pattern: String,
    pub base: PathBuf,
    pub include: Option<String>,
    pub case_sensitive: bool,
    pub fixed_strings: bool,
    pub max_matches: usize,
    pub protected: ProtectedPaths,
}

/// Searches below `request.base` and renders `path:line:text`.
pub fn grep(
    request: &GrepRequest,
    workspace: &Workspace,
    limits: &Limits,
) -> Result<(String, bool), ToolFailure> {
    let expression = if request.fixed_strings {
        regex::escape(&request.pattern)
    } else {
        request.pattern.clone()
    };
    let regex = RegexBuilder::new(&expression)
        .case_insensitive(!request.case_sensitive)
        .build()
        .map_err(|error| {
            ToolFailure::invalid(
                format!("invalid regular expression `{}`: {error}", request.pattern),
                "Fix the expression, or pass fixed_strings=true to search for a literal string.",
            )
        })?;
    let include = match &request.include {
        Some(pattern) => Some(
            GlobBuilder::new(pattern)
                .literal_separator(true)
                .case_insensitive(cfg!(windows))
                .build()
                .map_err(|error| {
                    ToolFailure::invalid(
                        format!("invalid include glob `{pattern}`: {error}"),
                        "Use a glob such as `*.rs` or `src/**/*.ts`.",
                    )
                })?
                .compile_matcher(),
        ),
        None => None,
    };
    let include_anywhere = request
        .include
        .as_ref()
        .is_some_and(|pattern| !pattern.contains('/') && !pattern.contains('\\'));

    let files: Vec<PathBuf> = if request.base.is_file() {
        vec![request.base.clone()]
    } else {
        walk(&request.base, &request.protected)
            .filter(|entry| entry.path().is_file())
            .filter(|entry| {
                let relative = relative_path(entry.path(), workspace.root());
                let file_name = entry
                    .path()
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                include.as_ref().is_none_or(|matcher| {
                    matcher.is_match(&relative)
                        || (include_anywhere && matcher.is_match(&file_name))
                })
            })
            .map(|entry| entry.path().to_path_buf())
            .collect()
    };

    let mut output = String::new();
    let mut matches = 0usize;
    let mut files_with_matches = 0usize;
    let mut skipped_large = 0usize;
    let mut skipped_binary = 0usize;
    let mut truncated = false;

    for file in &files {
        if matches >= request.max_matches {
            truncated = true;
            break;
        }
        let metadata = match std::fs::metadata(file) {
            Ok(metadata) => metadata,
            Err(_) => continue,
        };
        if usize::try_from(metadata.len()).unwrap_or(usize::MAX) > limits.max_file_bytes {
            skipped_large += 1;
            continue;
        }
        let bytes = match std::fs::read(file) {
            Ok(bytes) => bytes,
            Err(_) => continue,
        };
        if looks_binary(&bytes) {
            skipped_binary += 1;
            continue;
        }
        let text = String::from_utf8_lossy(&bytes);
        let relative = relative_path(file, workspace.root());
        let mut file_matched = false;
        for (index, line) in text.lines().enumerate() {
            if matches >= request.max_matches {
                truncated = true;
                break;
            }
            if !regex.is_match(line) {
                continue;
            }
            matches += 1;
            file_matched = true;
            let line = truncate_line(line, limits.max_line_chars);
            output.push_str(&format!("{relative}:{}:{line}\n", index + 1));
        }
        if file_matched {
            files_with_matches += 1;
        }
    }

    if matches == 0 {
        let mut message = format!(
            "no matches for `{}` under {}",
            request.pattern,
            request.base.display()
        );
        if skipped_large > 0 || skipped_binary > 0 {
            message.push_str(&format!(
                " ({skipped_binary} binary and {skipped_large} large file(s) skipped)"
            ));
        }
        return Ok((message, false));
    }

    let mut header = format!("{matches} match(es) in {files_with_matches} file(s)\n");
    header.push_str(&output);
    if truncated {
        header.push_str(&format!(
            "... [stopped at {} matches; narrow the search]",
            request.max_matches
        ));
    }
    Ok((header, truncated))
}

fn truncate_line(line: &str, max_chars: usize) -> String {
    if line.chars().count() <= max_chars {
        return line.to_string();
    }
    let mut truncated: String = line.chars().take(max_chars).collect();
    truncated.push_str(" ... [line truncated]");
    truncated
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ToolErrorCode;

    fn workspace() -> (tempfile::TempDir, Workspace) {
        let temp = tempfile::tempdir().expect("tempdir");
        let workspace = Workspace::new(temp.path()).expect("workspace");
        (temp, workspace)
    }

    fn request(workspace: &Workspace, pattern: &str) -> GrepRequest {
        GrepRequest {
            pattern: pattern.to_string(),
            base: workspace.root().to_path_buf(),
            include: None,
            case_sensitive: true,
            fixed_strings: false,
            max_matches: 200,
            protected: ProtectedPaths::with_home(workspace.root(), None),
        }
    }

    #[test]
    fn finds_matches_with_line_numbers() {
        let (temp, workspace) = workspace();
        std::fs::write(
            temp.path().join("main.rs"),
            "fn main() {\n    let x = 1;\n}\n",
        )
        .expect("write");
        let (output, truncated) = grep(
            &request(&workspace, "let x"),
            &workspace,
            &Limits::default(),
        )
        .expect("grep");
        assert!(!truncated);
        assert!(output.contains("main.rs:2:"));
    }

    #[test]
    fn include_filters_files() {
        let (temp, workspace) = workspace();
        std::fs::write(temp.path().join("main.rs"), "needle").expect("write");
        std::fs::write(temp.path().join("notes.txt"), "needle").expect("write");
        let mut request = request(&workspace, "needle");
        request.include = Some("*.rs".to_string());
        let (output, _) = grep(&request, &workspace, &Limits::default()).expect("grep");
        assert!(output.contains("main.rs"));
        assert!(!output.contains("notes.txt"));
    }

    #[test]
    fn env_files_are_not_searched() {
        let (temp, workspace) = workspace();
        std::fs::write(temp.path().join(".env"), "TOKEN=needle").expect("write");
        std::fs::write(temp.path().join("main.rs"), "needle").expect("write");
        let (output, _) = grep(
            &request(&workspace, "needle"),
            &workspace,
            &Limits::default(),
        )
        .expect("grep");
        assert!(output.contains("main.rs"));
        assert!(!output.contains(".env"));
    }

    #[test]
    fn an_invalid_regex_has_a_remedy() {
        let (_temp, workspace) = workspace();
        let failure = grep(&request(&workspace, "["), &workspace, &Limits::default())
            .expect_err("invalid regex");
        assert_eq!(failure.code, ToolErrorCode::InvalidArguments);
        assert!(failure.remedy.contains("fixed_strings"));
    }
}
