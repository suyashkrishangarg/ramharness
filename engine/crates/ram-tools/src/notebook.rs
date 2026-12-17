//! Jupyter notebooks: `read` shows them cell by cell with their outputs,
//! and `notebook_edit` replaces, inserts or deletes one cell (Claude Code's
//! NotebookEdit). The rest of the file (metadata, other cells, outputs) is
//! kept as it was.

use std::path::PathBuf;

use serde_json::Value;
use serde_json::json;

use crate::error::ToolFailure;
use crate::text::write_atomic;
use crate::write::ReadLedger;

/// Output text kept per cell when reading.
const MAX_OUTPUT_CHARS: usize = 2_000;

/// Whether `path` names a notebook.
pub fn is_notebook(path: &std::path::Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("ipynb"))
}

/// A cell's `source`, which is a string or a list of lines.
fn source_text(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(lines)) => lines.iter().filter_map(Value::as_str).collect(),
        _ => String::new(),
    }
}

/// The notebook as text: a header per cell (number, type, id), its
/// source, and its outputs (text kept, pictures named). `None` when the
/// file is not notebook JSON.
pub fn render(text: &str) -> Option<String> {
    let notebook: Value = serde_json::from_str(text).ok()?;
    let cells = notebook.get("cells")?.as_array()?;
    let language = notebook
        .pointer("/metadata/kernelspec/language")
        .or_else(|| notebook.pointer("/metadata/language_info/name"))
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let mut out = format!("[notebook: {} cells, language {language}]\n", cells.len());
    for (index, cell) in cells.iter().enumerate() {
        let kind = cell
            .get("cell_type")
            .and_then(Value::as_str)
            .unwrap_or("code");
        let id = cell
            .get("id")
            .and_then(Value::as_str)
            .map(|id| format!(" id={id}"))
            .unwrap_or_default();
        out.push_str(&format!("--- cell {} [{kind}]{id}\n", index + 1));
        let source = source_text(cell.get("source"));
        out.push_str(source.trim_end());
        out.push('\n');
        let mut shown = String::new();
        for output in cell
            .get("outputs")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let kind = output
                .get("output_type")
                .and_then(Value::as_str)
                .unwrap_or("");
            match kind {
                "stream" => shown.push_str(&source_text(output.get("text"))),
                "error" => shown.push_str(&format!(
                    "{}: {}\n",
                    output
                        .get("ename")
                        .and_then(Value::as_str)
                        .unwrap_or("Error"),
                    output.get("evalue").and_then(Value::as_str).unwrap_or("")
                )),
                _ => {
                    let data = output.get("data");
                    if let Some(plain) = data.and_then(|data| data.get("text/plain")) {
                        shown.push_str(&source_text(Some(plain)));
                        shown.push('\n');
                    }
                    for (mime, _) in data.and_then(Value::as_object).into_iter().flatten() {
                        if mime.starts_with("image/") {
                            shown.push_str(&format!("[{mime} output]\n"));
                        }
                    }
                }
            }
        }
        if !shown.trim().is_empty() {
            let mut shown = shown.trim_end().to_string();
            if shown.chars().count() > MAX_OUTPUT_CHARS {
                shown = shown.chars().take(MAX_OUTPUT_CHARS).collect::<String>() + " [output cut]";
            }
            out.push_str(">>> output:\n");
            out.push_str(&shown);
            out.push('\n');
        }
    }
    Some(out)
}

/// What `notebook_edit` does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditMode {
    Replace,
    Insert,
    Delete,
}

/// A normalized `notebook_edit` request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotebookRequest {
    pub path: PathBuf,
    /// A cell's `id`, or its 1-based number as text.
    pub cell: Option<String>,
    pub source: String,
    pub cell_type: Option<String>,
    pub mode: EditMode,
}

/// The index of `cell` (an id or a 1-based number).
fn find(cells: &[Value], cell: &str) -> Option<usize> {
    cells
        .iter()
        .position(|candidate| candidate.get("id").and_then(Value::as_str) == Some(cell))
        .or_else(|| {
            let number: usize = cell.trim().parse().ok()?;
            (1..=cells.len()).contains(&number).then(|| number - 1)
        })
}

/// A cell's `source` as Jupyter writes it: lines keeping their newlines.
fn source_lines(text: &str) -> Value {
    Value::Array(
        text.split_inclusive('\n')
            .map(|line| Value::String(line.to_string()))
            .collect(),
    )
}

/// Applies the edit; returns a one-line report.
pub fn edit(request: &NotebookRequest, ledger: &ReadLedger) -> Result<String, ToolFailure> {
    if let Some(refusal) = ledger.refuse(&request.path) {
        return Err(refusal);
    }
    let text = std::fs::read_to_string(&request.path)
        .map_err(|error| ToolFailure::io(&request.path, &error))?;
    let mut notebook: Value = serde_json::from_str(&text).map_err(|error| {
        ToolFailure::invalid(
            format!("the notebook is not valid JSON: {error}"),
            "Check the file with read.",
        )
    })?;
    let minor = notebook
        .get("nbformat_minor")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let cells = notebook
        .get_mut("cells")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| {
            ToolFailure::invalid("the file has no `cells` list", "Is this a notebook?")
        })?;
    let at = match request.cell.as_deref() {
        Some(cell) => Some(find(cells, cell).ok_or_else(|| {
            ToolFailure::invalid(
                format!("no cell {cell:?}"),
                "Use a cell id or number as `read` shows them.",
            )
        })?),
        None => None,
    };
    let report = match request.mode {
        EditMode::Delete => {
            let index = at.ok_or_else(|| {
                ToolFailure::invalid("delete needs `cell_id`", "Name the cell to delete.")
            })?;
            cells.remove(index);
            format!("deleted cell {}", index + 1)
        }
        EditMode::Replace => {
            let index = at.ok_or_else(|| {
                ToolFailure::invalid("replace needs `cell_id`", "Name the cell to replace.")
            })?;
            let cell = &mut cells[index];
            cell["source"] = source_lines(&request.source);
            if let Some(kind) = &request.cell_type {
                cell["cell_type"] = json!(kind);
            }
            if cell.get("cell_type").and_then(Value::as_str) == Some("code") {
                // Old outputs describe old code.
                cell["outputs"] = json!([]);
                cell["execution_count"] = Value::Null;
            } else if let Some(map) = cell.as_object_mut() {
                map.remove("outputs");
                map.remove("execution_count");
            }
            format!("replaced cell {}", index + 1)
        }
        EditMode::Insert => {
            let kind = request.cell_type.clone().ok_or_else(|| {
                ToolFailure::invalid(
                    "insert needs `cell_type`",
                    "Pass cell_type \"code\" or \"markdown\".",
                )
            })?;
            // After the named cell, or first.
            let index = at.map_or(0, |index| index + 1);
            let mut cell =
                json!({"cell_type": kind, "metadata": {}, "source": source_lines(&request.source)});
            if kind == "code" {
                cell["outputs"] = json!([]);
                cell["execution_count"] = Value::Null;
            }
            if minor >= 5 {
                let id: String = format!("{:x}", sha_like(&request.source, cells.len()));
                cell["id"] = json!(id);
            }
            cells.insert(index, cell);
            format!("inserted cell {}", index + 1)
        }
    };
    let mut bytes = serde_json::to_vec_pretty(&notebook).map_err(|error| {
        ToolFailure::invalid(
            format!("could not write the notebook: {error}"),
            "Try again.",
        )
    })?;
    bytes.push(b'\n');
    write_atomic(&request.path, &bytes)?;
    ledger.record(&request.path);
    Ok(format!("{report} in {}\n", request.path.display()))
}

/// A short stable id for a new cell (nbformat 4.5 wants one).
fn sha_like(text: &str, salt: usize) -> u64 {
    // FNV-1a over the source and the cell count.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.bytes().chain(salt.to_le_bytes()) {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash & 0xffff_ffff
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notebook() -> String {
        json!({
            "nbformat": 4, "nbformat_minor": 5,
            "metadata": {"kernelspec": {"language": "python", "name": "python3"}},
            "cells": [
                {"cell_type": "markdown", "id": "intro", "metadata": {}, "source": ["# Title\n", "Text"]},
                {"cell_type": "code", "id": "calc", "metadata": {}, "execution_count": 1,
                 "source": "x = 2\nprint(x * 21)",
                 "outputs": [
                    {"output_type": "stream", "name": "stdout", "text": ["42\n"]},
                    {"output_type": "display_data", "data": {"image/png": "AAAA", "text/plain": ["<Figure>"]}, "metadata": {}}
                 ]},
                {"cell_type": "code", "id": "boom", "metadata": {}, "execution_count": 2, "source": "1/0",
                 "outputs": [{"output_type": "error", "ename": "ZeroDivisionError", "evalue": "division by zero", "traceback": []}]}
            ]
        })
        .to_string()
    }

    #[test]
    fn a_notebook_reads_as_cells_with_outputs() {
        let text = render(&notebook()).unwrap_or_default();
        assert_eq!(
            text,
            "[notebook: 3 cells, language python]\n\
             --- cell 1 [markdown] id=intro\n# Title\nText\n\
             --- cell 2 [code] id=calc\nx = 2\nprint(x * 21)\n>>> output:\n42\n<Figure>\n[image/png output]\n\
             --- cell 3 [code] id=boom\n1/0\n>>> output:\nZeroDivisionError: division by zero\n"
        );
        assert_eq!(render("{\"not\": \"a notebook\"}"), None);
    }

    fn setup() -> (tempfile::TempDir, PathBuf, ReadLedger) {
        let temp = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
        let path = temp.path().join("n.ipynb");
        std::fs::write(&path, notebook()).unwrap_or_else(|err| panic!("{err}"));
        let ledger = ReadLedger::default();
        ledger.record(&path);
        (temp, path, ledger)
    }

    fn cells(path: &std::path::Path) -> Vec<Value> {
        let value: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap_or_default())
            .unwrap_or_default();
        value["cells"].as_array().cloned().unwrap_or_default()
    }

    #[test]
    fn cells_are_replaced_inserted_and_deleted() {
        let (_temp, path, ledger) = setup();
        let request =
            |cell: Option<&str>, source: &str, kind: Option<&str>, mode| NotebookRequest {
                path: path.clone(),
                cell: cell.map(str::to_string),
                source: source.to_string(),
                cell_type: kind.map(str::to_string),
                mode,
            };
        assert_eq!(
            edit(
                &request(Some("calc"), "x = 3\nprint(x)", None, EditMode::Replace),
                &ledger
            ),
            Ok(format!("replaced cell 2 in {}\n", path.display()))
        );
        let after = cells(&path);
        assert_eq!(after[1]["source"], json!(["x = 3\n", "print(x)"]));
        assert_eq!(after[1]["outputs"], json!([]));
        assert_eq!(after[1]["id"], "calc");

        edit(
            &request(Some("1"), "import os", Some("code"), EditMode::Insert),
            &ledger,
        )
        .unwrap_or_else(|err| panic!("{err:?}"));
        let after = cells(&path);
        assert_eq!(after.len(), 4);
        assert_eq!(after[1]["source"], json!(["import os"]));
        assert!(after[1]["id"].is_string());

        edit(&request(Some("boom"), "", None, EditMode::Delete), &ledger)
            .unwrap_or_else(|err| panic!("{err:?}"));
        let after = cells(&path);
        assert_eq!(after.len(), 3);
        assert!(after.iter().all(|cell| cell["id"] != "boom"));

        let missing = edit(&request(Some("nope"), "", None, EditMode::Delete), &ledger);
        assert!(missing.is_err());
    }

    #[test]
    fn an_unread_notebook_is_refused() {
        let (_temp, path, _) = setup();
        let refused = edit(
            &NotebookRequest {
                path,
                cell: Some("calc".into()),
                source: "x".into(),
                cell_type: None,
                mode: EditMode::Replace,
            },
            &ReadLedger::default(),
        );
        assert!(refused.is_err());
    }
}
