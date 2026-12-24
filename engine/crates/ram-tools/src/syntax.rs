//! Whether a changed file still parses.
//!
//! A model that breaks a file finds out when something runs it, which may be
//! many steps later. The parsers of the search index say so with the edit
//! itself, without a language server. Only a file that parsed before the
//! change, or a new one, is spoken of: what a parser does not know (a new
//! syntax, a template) is then no news.

use std::path::Path;
use std::path::PathBuf;

use tree_sitter::Language;
use tree_sitter::Node;
use tree_sitter::Parser;

/// Larger files are left alone.
const MAX_BYTES: u64 = 1024 * 1024;

fn language_of(path: &Path) -> Option<Language> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match extension.as_str() {
        "py" | "pyi" => tree_sitter_python::LANGUAGE.into(),
        "rs" => tree_sitter_rust::LANGUAGE.into(),
        "js" | "jsx" | "mjs" | "cjs" => tree_sitter_javascript::LANGUAGE.into(),
        "ts" | "mts" | "cts" => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
        "tsx" => tree_sitter_typescript::LANGUAGE_TSX.into(),
        "json" => tree_sitter_json::LANGUAGE.into(),
        _ => return None,
    })
}

/// The line, from 1, of the first place in `text` that does not parse.
fn first_error(text: &str, language: &Language) -> Option<usize> {
    let mut parser = Parser::new();
    parser.set_language(language).ok()?;
    let tree = parser.parse(text, None)?;
    let mut node = tree.root_node();
    if !node.has_error() {
        return None;
    }
    // Down to the innermost broken place: an outer one may be the whole file.
    loop {
        let mut cursor = node.walk();
        let broken = |child: &Node| child.has_error() || child.is_missing();
        let Some(inner) = node.children(&mut cursor).find(broken) else {
            return Some(node.start_position().row + 1);
        };
        node = inner;
    }
}

/// Files about to change, and which of them have an error already.
pub struct Before(Vec<(PathBuf, bool)>);

impl Before {
    pub fn of(paths: impl Iterator<Item = PathBuf>) -> Self {
        Self(
            paths
                .filter(|path| language_of(path).is_some())
                .map(|path| {
                    let broken = path.exists() && !matches!(check(&path), Some(None));
                    (path, broken)
                })
                .collect(),
        )
    }

    /// What to tell the model about files that do not parse any more.
    pub fn news(&self) -> String {
        let mut news = String::new();
        for (path, broken) in &self.0 {
            if !broken && let Some(Some((line, text))) = check(path) {
                // The TypeScript parser does not know all of the language: it
                // called 13 of 900 valid files broken, the others next to none.
                let typescript = path
                    .extension()
                    .is_some_and(|ext| ext.to_string_lossy().contains("ts"));
                let does = if typescript { "may" } else { "does" };
                news.push_str(&format!(
                    "\nSyntax error: {} {does} not parse after this change. The first error is near line {line}: {text}\n",
                    path.display()
                ));
            }
        }
        news
    }
}

/// `None`: not looked at. `Some(None)`: it parses. Else the first error's
/// line and what stands there.
#[allow(clippy::option_option)]
fn check(path: &Path) -> Option<Option<(usize, String)>> {
    let language = language_of(path)?;
    if std::fs::metadata(path).ok()?.len() > MAX_BYTES {
        return None;
    }
    let text = std::fs::read_to_string(path).ok()?;
    Some(first_error(&text, &language).map(|line| {
        let shown = text.lines().nth(line - 1).unwrap_or_default().trim();
        (line, shown.chars().take(120).collect())
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    /// How often valid files are called broken: `RAM_SYNTAX_DIRS` names
    /// folders of them, apart by `;`.
    #[test]
    #[ignore = "reads the folders it is given"]
    fn valid_files_are_not_called_broken() {
        let dirs = std::env::var("RAM_SYNTAX_DIRS").expect("RAM_SYNTAX_DIRS");
        for dir in dirs.split(';') {
            let mut counts = std::collections::BTreeMap::<String, (usize, usize)>::new();
            for entry in walkdir::WalkDir::new(dir).into_iter().flatten() {
                let Some(found) = check(entry.path()) else {
                    continue;
                };
                let kind = entry.path().extension().expect("known").to_string_lossy();
                let count = counts.entry(kind.into_owned()).or_default();
                count.0 += 1;
                if let Some((line, text)) = found {
                    count.1 += 1;
                    if count.1 <= 12 {
                        println!("  {}:{line}: {text}", entry.path().display());
                    }
                }
            }
            println!("{dir}: {counts:?} (files, called broken)");
        }
    }

    #[test]
    fn a_file_that_stops_parsing_is_named_once_it_does() {
        let temp = tempfile::tempdir().expect("folder");
        let at = |name: &str| temp.path().join(name);
        for (name, good, bad, line) in [
            (
                "a.py",
                "def f(a):\n    if (\n        a\n    ):\n        return 1\n",
                "def f(a):\n    if (\n        a\n    ):\n    ):\n        return 1\n",
                4,
            ),
            (
                "b.rs",
                "fn main() {}\n",
                "fn main() {\n    let x = ;\n}\n",
                2,
            ),
            (
                "c.ts",
                "const a: number = 1;\n",
                "const a: number = 1;\nfoo(;\n",
                2,
            ),
            ("d.json", "{\"a\": 1}\n", "{\"a\": 1,, }\n", 1),
        ] {
            let path = at(name);
            std::fs::write(&path, good).expect("write");
            let before = Before::of([path.clone()].into_iter());
            assert_eq!(before.news(), "", "{name}");
            std::fs::write(&path, bad).expect("write");
            let news = before.news();
            assert!(
                news.contains(&format!("near line {line}:")),
                "{name}: {news}"
            );
            // It was broken already: nothing new.
            assert_eq!(Before::of([path].into_iter()).news(), "", "{name}");
        }
        // A new file counts, one in no known language does not.
        let (new, text) = (at("new.py"), at("notes.txt"));
        let before = Before::of([new.clone(), text.clone()].into_iter());
        std::fs::write(&new, "def (:\n").expect("write");
        std::fs::write(&text, "def (:\n").expect("write");
        assert_eq!(before.news().matches("Syntax error").count(), 1);
    }
}
