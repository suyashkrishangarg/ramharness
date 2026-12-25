//! `apply_patch`: parse a multi-file patch, compute every result, then commit.
//!
//! All hunks are matched and all new contents are computed before the first
//! target is touched. Writes are staged in the target directory and committed
//! with atomic renames; if a commit fails, committed files are restored from
//! the bytes read at the start. A bad hunk therefore cannot leave a half-applied
//! patch.

use std::io::Write;
use std::path::Path;
use std::path::PathBuf;

use crate::edit::MatchKind;
use crate::edit::apply_hunk;
use crate::error::ToolErrorCode;
use crate::error::ToolFailure;
use crate::text::read_text;
use crate::text::write_atomic;

/// One parsed file operation, with paths still unresolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParsedOp {
    Add {
        path: String,
        contents: String,
    },
    Delete {
        path: String,
    },
    Update {
        path: String,
        move_to: Option<String>,
        hunks: Vec<Hunk>,
    },
}

/// One update hunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hunk {
    /// The line named after `@@`; it picks the place when several fit.
    pub under: Option<String>,
    pub old_lines: Vec<String>,
    pub new_lines: Vec<String>,
    pub eof: bool,
}

/// A parsed patch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedPatch {
    pub operations: Vec<ParsedOp>,
}

/// A patch whose paths have been resolved and checked by the dispatcher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatchPlan {
    pub operations: Vec<PatchOp>,
}

/// One resolved operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatchOp {
    Add {
        path: PathBuf,
        contents: String,
    },
    Delete {
        path: PathBuf,
    },
    Update {
        path: PathBuf,
        move_to: Option<PathBuf>,
        hunks: Vec<Hunk>,
    },
}

/// What a successful patch changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatchOutcome {
    pub changed: Vec<String>,
    pub strategies: Vec<MatchKind>,
}

/// Drops a shell here-document or a code fence around the patch, which some
/// models add.
fn unwrapped<'a>(lines: &'a [&'a str]) -> &'a [&'a str] {
    let (Some(first), Some(last)) = (lines.first(), lines.last()) else {
        return lines;
    };
    let (first, last) = (first.trim(), last.trim());
    let fenced = first.starts_with("```") && last == "```";
    let here_document = first
        .split_once("<<")
        .is_some_and(|(_, word)| !last.is_empty() && word.trim().trim_matches(['\'', '"']) == last);
    match fenced || here_document {
        true if lines.len() > 2 => &lines[1..lines.len() - 1],
        _ => lines,
    }
}

/// The line a hunk header names: `@@ fn main() {`, or what follows the line
/// numbers in `@@ -1,2 +1,3 @@ fn main() {`.
fn named_line(header: &str) -> Option<String> {
    let name = match header.rsplit_once("@@") {
        Some((_, name)) => name,
        None => header,
    };
    Some(name.trim().to_string()).filter(|name| !name.is_empty())
}

/// Parses the `*** Begin Patch` format.
pub fn parse(patch: &str) -> Result<ParsedPatch, ToolFailure> {
    let normalized = crate::text::normalize_newlines(patch);
    let lines: Vec<&str> = normalized.trim().lines().collect();
    let lines = unwrapped(&lines);
    if lines.first().map(|line| line.trim()) != Some("*** Begin Patch") {
        return Err(parse_error(
            "the patch must start with `*** Begin Patch`",
            "Pass the full patch, including the begin and end markers.",
        ));
    }
    if lines.last().map(|line| line.trim()) != Some("*** End Patch") {
        return Err(parse_error(
            "the patch must end with `*** End Patch`",
            "Close the patch with `*** End Patch`.",
        ));
    }

    let mut operations = Vec::new();
    let mut index = 1usize;
    let end = lines.len() - 1;
    while index < end {
        let line = lines[index];
        if line.trim().is_empty() || line.trim_start().starts_with("*** Environment ID:") {
            index += 1;
            continue;
        }
        if let Some(path) = line.strip_prefix("*** Add File: ") {
            let path = path.trim().to_string();
            index += 1;
            let mut contents = Vec::new();
            while index < end && !lines[index].starts_with("*** ") {
                let body = lines[index];
                let Some(body) = body.strip_prefix('+') else {
                    return Err(parse_error(
                        format!("add-file line {} must start with `+`", index + 1),
                        "Prefix every added line with `+`.",
                    ));
                };
                contents.push(body.to_string());
                index += 1;
            }
            operations.push(ParsedOp::Add {
                path,
                contents: join_lines(contents),
            });
        } else if let Some(path) = line.strip_prefix("*** Delete File: ") {
            operations.push(ParsedOp::Delete {
                path: path.trim().to_string(),
            });
            index += 1;
        } else if let Some(path) = line.strip_prefix("*** Update File: ") {
            let path = path.trim().to_string();
            index += 1;
            let mut move_to = None;
            if index < end
                && let Some(target) = lines[index].strip_prefix("*** Move to: ")
            {
                move_to = Some(target.trim().to_string());
                index += 1;
            }
            let mut hunks = Vec::new();
            let mut current: Option<Hunk> = None;
            while index < end && !is_section_marker(lines[index]) {
                let line = lines[index];
                if let Some(context) = line.strip_prefix("@@") {
                    if let Some(hunk) = current.take() {
                        validate_hunk(&hunk, index + 1)?;
                        hunks.push(hunk);
                    }
                    current = Some(Hunk {
                        under: named_line(context),
                        old_lines: Vec::new(),
                        new_lines: Vec::new(),
                        eof: false,
                    });
                    index += 1;
                    continue;
                }
                if line.trim() == "*** End of File" {
                    if let Some(hunk) = current.as_mut() {
                        hunk.eof = true;
                    }
                    index += 1;
                    continue;
                }
                // The first hunk may leave its `@@` out.
                let hunk = current.get_or_insert_with(|| Hunk {
                    under: None,
                    old_lines: Vec::new(),
                    new_lines: Vec::new(),
                    eof: false,
                });
                match line.chars().next() {
                    // An empty line is an empty line of context.
                    None => {
                        hunk.old_lines.push(String::new());
                        hunk.new_lines.push(String::new());
                    }
                    Some(' ') => {
                        let body = line[1..].to_string();
                        hunk.old_lines.push(body.clone());
                        hunk.new_lines.push(body);
                    }
                    Some('-') => hunk.old_lines.push(line[1..].to_string()),
                    Some('+') => hunk.new_lines.push(line[1..].to_string()),
                    _ => {
                        return Err(parse_error(
                            format!("unexpected hunk line {}: `{line}`", index + 1),
                            "Prefix context with a space, removals with `-`, and additions with `+`.",
                        ));
                    }
                }
                index += 1;
            }
            if let Some(hunk) = current.take() {
                validate_hunk(&hunk, index)?;
                hunks.push(hunk);
            }
            if hunks.is_empty() {
                return Err(parse_error(
                    format!("update for `{path}` has no hunks"),
                    "Add at least one `@@` hunk.",
                ));
            }
            operations.push(ParsedOp::Update {
                path,
                move_to,
                hunks,
            });
        } else {
            return Err(parse_error(
                format!("unknown patch marker on line {}: `{line}`", index + 1),
                "Use `*** Add File:`, `*** Delete File:` or `*** Update File:`.",
            ));
        }
    }

    if operations.is_empty() {
        return Err(parse_error(
            "the patch contains no file operations",
            "Add an Add File, Delete File or Update File section.",
        ));
    }
    let mut paths = std::collections::BTreeSet::new();
    for operation in &operations {
        let path = match operation {
            ParsedOp::Add { path, .. } | ParsedOp::Delete { path } => path,
            ParsedOp::Update { path, .. } => path,
        };
        if !paths.insert(path.clone()) {
            return Err(parse_error(
                format!("the patch touches `{path}` more than once"),
                "Combine the changes for one path into a single section.",
            ));
        }
        if let ParsedOp::Update {
            move_to: Some(target),
            ..
        } = operation
            && !paths.insert(target.clone())
        {
            return Err(parse_error(
                format!("the patch moves a file to `{target}`, which it also touches"),
                "Choose a move target that appears only once in the patch.",
            ));
        }
    }
    Ok(ParsedPatch { operations })
}

fn is_section_marker(line: &str) -> bool {
    line.starts_with("*** Add File: ")
        || line.starts_with("*** Delete File: ")
        || line.starts_with("*** Update File: ")
        || line.trim() == "*** Begin Patch"
        || line.trim() == "*** End Patch"
}

fn validate_hunk(hunk: &Hunk, line: usize) -> Result<(), ToolFailure> {
    if hunk.old_lines.is_empty() && hunk.new_lines.is_empty() {
        return Err(parse_error(
            format!("hunk near line {line} is empty"),
            "Add context, removed or added lines to the hunk.",
        ));
    }
    Ok(())
}

fn join_lines(lines: Vec<String>) -> String {
    if lines.is_empty() {
        return String::new();
    }
    let mut contents = lines.join("\n");
    contents.push('\n');
    contents
}

/// Applies a resolved patch transactionally.
pub fn apply(plan: &PatchPlan, max_bytes: usize) -> Result<PatchOutcome, ToolFailure> {
    let mut changes: Vec<Change> = Vec::new();
    let mut strategies = Vec::new();
    let mut unchanged = 0;
    for operation in &plan.operations {
        match operation {
            PatchOp::Add { path, contents } => {
                if std::fs::symlink_metadata(path).is_ok() {
                    return Err(ToolFailure::invalid(
                        format!("{} already exists", path.display()),
                        "Use Update File for an existing file, or choose a new path.",
                    ));
                }
                if contents.len() > max_bytes {
                    return Err(ToolFailure::new(
                        ToolErrorCode::Unsupported,
                        format!(
                            "the added file is {} bytes, larger than the {max_bytes}-byte limit",
                            contents.len()
                        ),
                        "Split the file, or use a shell tool for a very large file.",
                    ));
                }
                changes.push(Change {
                    path: path.clone(),
                    original: None,
                    updated: Some(contents.as_bytes().to_vec()),
                    label: format!("added {}", path.display()),
                });
            }
            PatchOp::Delete { path } => {
                let original = read_bytes(path)?;
                changes.push(Change {
                    path: path.clone(),
                    original: Some(original),
                    updated: None,
                    label: format!("deleted {}", path.display()),
                });
            }
            PatchOp::Update {
                path,
                move_to,
                hunks,
            } => {
                let decoded = read_text(path, max_bytes)?;
                let mut text = decoded.text.clone();
                for hunk in hunks {
                    let (next, strategy, _line) = apply_hunk(
                        &text,
                        &hunk.old_lines,
                        &hunk.new_lines,
                        hunk.under.as_deref(),
                        hunk.eof,
                    )?;
                    text = next;
                    strategies.push(strategy);
                }
                let updated = decoded.encode(&text);
                if let Some(target) = move_to {
                    if std::fs::symlink_metadata(target).is_ok() {
                        return Err(ToolFailure::invalid(
                            format!("move target {} already exists", target.display()),
                            "Delete the target first, or choose a different path.",
                        ));
                    }
                    changes.push(Change {
                        path: path.clone(),
                        original: Some(read_bytes(path)?),
                        updated: None,
                        label: format!("moved from {}", path.display()),
                    });
                    changes.push(Change {
                        path: target.clone(),
                        original: None,
                        updated: Some(updated),
                        label: format!("moved to {}", target.display()),
                    });
                } else {
                    let same = text == decoded.text;
                    unchanged += usize::from(same);
                    changes.push(Change {
                        path: path.clone(),
                        original: Some(read_bytes(path)?),
                        updated: Some(updated),
                        label: format!(
                            "{} {}",
                            if same { "unchanged" } else { "updated" },
                            path.display()
                        ),
                    });
                }
            }
        }
    }

    // Reported as done, it is sent again and again.
    if unchanged > 0 && unchanged == changes.len() {
        return Err(ToolFailure::invalid(
            "nothing would change: the patch only repeats lines the file already has",
            "Mark each line to take out with `-` and each new line with `+`, and write the new line the way it should read afterwards.",
        ));
    }
    commit(changes, strategies)
}

struct Change {
    path: PathBuf,
    original: Option<Vec<u8>>,
    updated: Option<Vec<u8>>,
    label: String,
}

fn commit(changes: Vec<Change>, strategies: Vec<MatchKind>) -> Result<PatchOutcome, ToolFailure> {
    let mut created_dirs = Vec::new();
    let mut staged = match stage_changes(&changes, &mut created_dirs) {
        Ok(staged) => staged,
        Err(failure) => {
            remove_created_dirs(&mut created_dirs);
            return Err(failure);
        }
    };

    let mut committed = Vec::new();
    for (index, change) in changes.iter().enumerate() {
        let result = if let Some(temp) = staged[index].take() {
            temp.persist(&change.path).map(|_| ()).map_err(|error| {
                ToolFailure::new(
                    ToolErrorCode::PatchFailed,
                    format!(
                        "could not replace {}: {}",
                        change.path.display(),
                        error.error
                    ),
                    "Check that the file is not open or read-only, then retry.",
                )
            })
        } else {
            std::fs::remove_file(&change.path).map_err(|error| {
                ToolFailure::new(
                    ToolErrorCode::PatchFailed,
                    format!("could not delete {}: {error}", change.path.display()),
                    "Check that the file is writable, then retry.",
                )
            })
        };
        if let Err(failure) = result {
            let rollback = rollback(&changes, &committed, &mut created_dirs);
            let message = match rollback {
                Ok(()) => failure.message,
                Err(error) => format!("{}; rollback also failed: {error}", failure.message),
            };
            return Err(ToolFailure::new(
                ToolErrorCode::PatchFailed,
                message,
                "No partial patch is kept when the rollback succeeds. Read the file and retry the patch.",
            ));
        }
        committed.push(index);
    }

    Ok(PatchOutcome {
        changed: changes.into_iter().map(|change| change.label).collect(),
        strategies,
    })
}

fn stage_changes(
    changes: &[Change],
    created_dirs: &mut Vec<PathBuf>,
) -> Result<Vec<Option<tempfile::NamedTempFile>>, ToolFailure> {
    let mut staged = Vec::with_capacity(changes.len());
    for change in changes {
        if let Some(updated) = &change.updated {
            let parent = change.path.parent().ok_or_else(|| {
                ToolFailure::invalid(
                    format!("{} has no parent directory", change.path.display()),
                    "Use a file path inside the workspace.",
                )
            })?;
            ensure_parent(parent, created_dirs)?;
            let mut temp = crate::text::temp_beside(&change.path, parent).map_err(|error| {
                ToolFailure::new(
                    ToolErrorCode::PatchFailed,
                    format!(
                        "could not stage {} in {}: {error}",
                        change.path.display(),
                        parent.display()
                    ),
                    "Check that the directory is writable, then retry.",
                )
            })?;
            temp.write_all(updated)
                .map_err(|error| ToolFailure::io(temp.path(), &error))?;
            temp.as_file()
                .sync_all()
                .map_err(|error| ToolFailure::io(temp.path(), &error))?;
            staged.push(Some(temp));
        } else {
            staged.push(None);
        }
    }
    Ok(staged)
}

fn remove_created_dirs(created_dirs: &mut Vec<PathBuf>) {
    for dir in created_dirs.iter().rev() {
        let _ = std::fs::remove_dir(dir);
    }
    created_dirs.clear();
}

fn rollback(
    changes: &[Change],
    committed: &[usize],
    created_dirs: &mut Vec<PathBuf>,
) -> Result<(), String> {
    let mut errors = Vec::new();
    for index in committed.iter().rev() {
        let change = &changes[*index];
        let result = match &change.original {
            Some(original) => write_atomic(&change.path, original).map_err(|error| error.message),
            None => match std::fs::remove_file(&change.path) {
                Ok(()) => Ok(()),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(error) => Err(format!("remove {}: {error}", change.path.display())),
            },
        };
        if let Err(error) = result {
            errors.push(error);
        }
    }
    remove_created_dirs(created_dirs);
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

fn ensure_parent(parent: &Path, created: &mut Vec<PathBuf>) -> Result<(), ToolFailure> {
    if parent.is_dir() {
        return Ok(());
    }
    let mut missing = Vec::new();
    let mut current = parent;
    while !current.exists() {
        missing.push(current.to_path_buf());
        let Some(next) = current.parent() else {
            break;
        };
        current = next;
    }
    for dir in missing.iter().rev() {
        std::fs::create_dir(dir).map_err(|error| ToolFailure::io(dir, &error))?;
        created.push(dir.clone());
    }
    Ok(())
}

fn read_bytes(path: &Path) -> Result<Vec<u8>, ToolFailure> {
    let metadata = std::fs::metadata(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            ToolFailure::new(
                ToolErrorCode::NotFound,
                format!("{} does not exist", path.display()),
                "Use Add File to create it, or check the path.",
            )
        } else {
            ToolFailure::io(path, &error)
        }
    })?;
    if metadata.is_dir() {
        return Err(ToolFailure::new(
            ToolErrorCode::NotAFile,
            format!("{} is a directory", path.display()),
            "Pass a file path.",
        ));
    }
    std::fs::read(path).map_err(|error| ToolFailure::io(path, &error))
}

fn parse_error(message: impl Into<String>, remedy: impl Into<String>) -> ToolFailure {
    ToolFailure::new(ToolErrorCode::PatchFailed, message, remedy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn plan(path: &Path) -> PatchPlan {
        PatchPlan {
            operations: vec![PatchOp::Add {
                path: path.to_path_buf(),
                contents: "hello\n".to_string(),
            }],
        }
    }

    #[test]
    fn parses_add_update_and_delete() {
        let patch = "*** Begin Patch\n\
                     *** Add File: a.txt\n\
                     +one\n\
                     +two\n\
                     *** Update File: b.txt\n\
                     @@\n\
                     -old\n\
                     +new\n\
                     *** Delete File: c.txt\n\
                     *** End Patch";
        let parsed = parse(patch).expect("parse");
        assert_eq!(parsed.operations.len(), 3);
        assert_eq!(
            parsed.operations[0],
            ParsedOp::Add {
                path: "a.txt".to_string(),
                contents: "one\ntwo\n".to_string()
            }
        );
    }

    fn updated(before: &str, patch: &str) -> String {
        try_update(before, patch).expect("apply")
    }

    fn try_update(before: &str, patch: &str) -> Result<String, ToolFailure> {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("a.txt");
        std::fs::write(&path, before).expect("write");
        let ParsedOp::Update { hunks, .. } = parse(patch).expect("parse").operations.remove(0)
        else {
            panic!("not an update");
        };
        let plan = PatchPlan {
            operations: vec![PatchOp::Update {
                path: path.clone(),
                move_to: None,
                hunks,
            }],
        };
        apply(&plan, 1024)?;
        Ok(std::fs::read_to_string(path).expect("read"))
    }

    #[test]
    fn a_patch_that_changes_nothing_says_so() {
        for body in [" one\n two", " one\n-two\n+two"] {
            let patch =
                format!("*** Begin Patch\n*** Update File: a.txt\n@@\n{body}\n*** End Patch");
            let error = try_update("one\ntwo\n", &patch).expect_err("no change");
            assert!(error.message.contains("nothing would change"), "{error:?}");
        }
    }

    #[test]
    fn the_line_after_the_marker_picks_the_place() {
        let before = "def a():\n    x = 1\n\ndef b():\n    x = 1\n";
        let after = "def a():\n    x = 1\n\ndef b():\n    x = 2\n";
        for header in ["@@ def b():", "@@ -4,2 +4,2 @@ def b():"] {
            let patch = format!(
                "*** Begin Patch\n*** Update File: a.txt\n{header}\n-    x = 1\n+    x = 2\n*** End Patch"
            );
            assert_eq!(updated(before, &patch), after, "{header}");
        }
        let added =
            "*** Begin Patch\n*** Update File: a.txt\n@@ def a():\n+    y = 0\n*** End Patch";
        assert_eq!(
            updated(before, added),
            "def a():\n    y = 0\n    x = 1\n\ndef b():\n    x = 1\n"
        );
    }

    #[test]
    fn small_slips_in_the_format_are_accepted() {
        let body = "*** Begin Patch\n*** Update File: a.txt\n one\n\n-two\n+2\n*** End Patch";
        for patch in [
            body.to_string(),
            format!("```\n{body}\n```"),
            format!("apply_patch <<'EOF'\n{body}\nEOF\n"),
        ] {
            assert_eq!(updated("one\n\ntwo\n", &patch), "one\n\n2\n", "{patch}");
        }
    }

    #[test]
    fn add_file_is_all_or_nothing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("new.txt");
        let outcome = apply(&plan(&path), 1024).expect("apply");
        assert_eq!(outcome.changed.len(), 1);
        assert_eq!(std::fs::read_to_string(path).expect("read"), "hello\n");
    }

    #[test]
    fn a_bad_hunk_leaves_every_file_unchanged() {
        let dir = tempfile::tempdir().expect("tempdir");
        let first = dir.path().join("first.txt");
        let second = dir.path().join("second.txt");
        std::fs::write(&first, "one\n").expect("write");
        std::fs::write(&second, "two\n").expect("write");
        let plan = PatchPlan {
            operations: vec![
                PatchOp::Update {
                    path: first.clone(),
                    move_to: None,
                    hunks: vec![Hunk {
                        under: None,
                        old_lines: vec!["one".to_string()],
                        new_lines: vec!["ONE".to_string()],
                        eof: false,
                    }],
                },
                PatchOp::Update {
                    path: second.clone(),
                    move_to: None,
                    hunks: vec![Hunk {
                        under: None,
                        old_lines: vec!["missing".to_string()],
                        new_lines: vec!["TWO".to_string()],
                        eof: false,
                    }],
                },
            ],
        };
        let failure = apply(&plan, 1024).expect_err("bad hunk");
        assert_eq!(failure.code, ToolErrorCode::NoMatch);
        assert_eq!(std::fs::read_to_string(first).expect("first"), "one\n");
        assert_eq!(std::fs::read_to_string(second).expect("second"), "two\n");
    }

    #[test]
    fn a_duplicate_path_is_rejected() {
        let patch = "*** Begin Patch\n\
                     *** Add File: a.txt\n\
                     +one\n\
                     *** Delete File: a.txt\n\
                     *** End Patch";
        let failure = parse(patch).expect_err("duplicate");
        assert_eq!(failure.code, ToolErrorCode::PatchFailed);
    }

    #[test]
    fn update_preserves_crlf_and_bom() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("note.txt");
        std::fs::write(&path, b"\xEF\xBB\xBFone\r\ntwo\r\n").expect("write");
        let plan = PatchPlan {
            operations: vec![PatchOp::Update {
                path: path.clone(),
                move_to: None,
                hunks: vec![Hunk {
                    under: None,
                    old_lines: vec!["two".to_string()],
                    new_lines: vec!["three".to_string()],
                    eof: false,
                }],
            }],
        };
        apply(&plan, 1024).expect("apply");
        assert_eq!(
            std::fs::read(&path).expect("read"),
            b"\xEF\xBB\xBFone\r\nthree\r\n"
        );
    }

    #[test]
    fn a_staging_failure_removes_created_directories() {
        let dir = tempfile::tempdir().expect("tempdir");
        let blocker = dir.path().join("blocker");
        std::fs::write(&blocker, "file").expect("write");
        let plan = PatchPlan {
            operations: vec![
                PatchOp::Add {
                    path: dir.path().join("newdir/a.txt"),
                    contents: "a\n".to_string(),
                },
                PatchOp::Add {
                    path: dir.path().join("blocker/b.txt"),
                    contents: "b\n".to_string(),
                },
            ],
        };
        let failure = apply(&plan, 1024).expect_err("staging must fail");
        assert_eq!(failure.code, ToolErrorCode::PatchFailed);
        assert!(
            !dir.path().join("newdir").exists(),
            "the staging failure left a created directory"
        );
        assert!(!dir.path().join("blocker/b.txt").exists());
    }

    #[test]
    fn a_failed_commit_rolls_back_the_files_already_written() {
        let dir = tempfile::tempdir().expect("tempdir");
        let first = dir.path().join("first.txt");
        std::fs::write(&first, "one\n").expect("write");
        // Persisting over a directory fails on every platform, after the first
        // file has already been replaced.
        let blocker = dir.path().join("blocker");
        std::fs::create_dir(&blocker).expect("mkdir");
        let changes = vec![
            Change {
                path: first.clone(),
                original: Some(b"one\n".to_vec()),
                updated: Some(b"changed\n".to_vec()),
                label: "updated first".to_string(),
            },
            Change {
                path: blocker,
                original: Some(b"x".to_vec()),
                updated: Some(b"y".to_vec()),
                label: "updated blocker".to_string(),
            },
        ];
        let failure = commit(changes, Vec::new()).expect_err("commit must fail");
        assert_eq!(failure.code, ToolErrorCode::PatchFailed);
        assert_eq!(
            std::fs::read_to_string(&first).expect("first"),
            "one\n",
            "the first file was not restored"
        );
    }
}
