//! The C2.1 edit-failure baseline.
//!
//! This is a deterministic corpus of the edits a model actually issues, plus a
//! sample of real lines from `ram-tools` itself. Every case states the expected
//! outcome, so the test is also a regression suite: an unexpected failure or a
//! silent wrong-region edit fails the test.
//!
//! Run with `--nocapture` to print the table used in `docs/edit-baseline.md`.

use std::collections::BTreeMap;

use pretty_assertions::assert_eq;
use ram_tools::MatchKind;
use ram_tools::ToolErrorCode;
use ram_tools::edit::EditRequest;
use ram_tools::edit::edit;

#[derive(Clone, Copy)]
enum Expected {
    Applied {
        strategy: MatchKind,
        replacements: usize,
    },
    Refused(ToolErrorCode),
}

struct Case {
    name: &'static str,
    contents: Vec<u8>,
    old: String,
    new: String,
    replace_all: bool,
    expected: Expected,
    expected_contents: Vec<u8>,
}

impl Case {
    fn applied(
        name: &'static str,
        contents: &[u8],
        old: &str,
        new: &str,
        strategy: MatchKind,
        expected_contents: &[u8],
    ) -> Self {
        Self {
            name,
            contents: contents.to_vec(),
            old: old.to_string(),
            new: new.to_string(),
            replace_all: false,
            expected: Expected::Applied {
                strategy,
                replacements: 1,
            },
            expected_contents: expected_contents.to_vec(),
        }
    }

    fn applied_all(
        name: &'static str,
        contents: &[u8],
        old: &str,
        new: &str,
        strategy: MatchKind,
        expected_contents: &[u8],
    ) -> Self {
        Self {
            replace_all: true,
            expected: Expected::Applied {
                strategy,
                replacements: 2,
            },
            ..Self::applied(name, contents, old, new, strategy, expected_contents)
        }
    }

    fn refused(
        name: &'static str,
        contents: &[u8],
        old: &str,
        new: &str,
        code: ToolErrorCode,
    ) -> Self {
        Self {
            name,
            contents: contents.to_vec(),
            old: old.to_string(),
            new: new.to_string(),
            replace_all: false,
            expected: Expected::Refused(code),
            expected_contents: contents.to_vec(),
        }
    }

    fn refused_all(
        name: &'static str,
        contents: &[u8],
        old: &str,
        new: &str,
        code: ToolErrorCode,
    ) -> Self {
        Self {
            replace_all: true,
            ..Self::refused(name, contents, old, new, code)
        }
    }
}

fn utf16(text: &str, little_endian: bool) -> Vec<u8> {
    let mut bytes = if little_endian {
        vec![0xFF, 0xFE]
    } else {
        vec![0xFE, 0xFF]
    };
    for unit in text.encode_utf16() {
        if little_endian {
            bytes.extend_from_slice(&unit.to_le_bytes());
        } else {
            bytes.extend_from_slice(&unit.to_be_bytes());
        }
    }
    bytes
}

fn cases() -> Vec<Case> {
    vec![
        Case::applied(
            "exact single line",
            b"alpha\nbeta\ngamma\n",
            "beta",
            "BETA",
            MatchKind::Exact,
            b"alpha\nBETA\ngamma\n",
        ),
        Case::applied(
            "exact multi-line block",
            b"fn main() {\n    let x = 1;\n}\n",
            "    let x = 1;\n}",
            "    let x = 2;\n}",
            MatchKind::Exact,
            b"fn main() {\n    let x = 2;\n}\n",
        ),
        Case::applied(
            "exact token inside a line",
            b"let value = old_name;\n",
            "old_name",
            "new_name",
            MatchKind::Exact,
            b"let value = new_name;\n",
        ),
        Case::applied_all(
            "replace_all exact",
            b"same\nsame\n",
            "same",
            "other",
            MatchKind::Exact,
            b"other\nother\n",
        ),
        Case::refused(
            "ambiguous exact, two occurrences",
            b"same\nsame\n",
            "same",
            "other",
            ToolErrorCode::AmbiguousMatch,
        ),
        Case::refused(
            "ambiguous exact, three occurrences",
            b"x\nx\nx\n",
            "x",
            "y",
            ToolErrorCode::AmbiguousMatch,
        ),
        Case::applied(
            "trailing whitespace on every line",
            b"alpha   \nbeta\t\n",
            "alpha\nbeta",
            "one\ntwo",
            MatchKind::Whitespace,
            b"one\ntwo\n",
        ),
        Case::applied(
            "trailing whitespace mismatch",
            b"value = 1;   \n",
            "value = 1;\t",
            "value = 2;",
            MatchKind::Whitespace,
            b"value = 2;\n",
        ),
        Case::applied(
            "two spaces versus four spaces",
            b"fn main() {\n    let x = 1;\n}\n",
            "\tlet x = 1;",
            "\tlet x = 2;\n\tlet y = 3;",
            MatchKind::Indentation,
            b"fn main() {\n    let x = 2;\n    let y = 3;\n}\n",
        ),
        Case::applied(
            "four spaces versus a tab",
            b"if x {\n\tvalue();\n}\n",
            "    value();",
            "    first();\n    second();",
            MatchKind::Indentation,
            b"if x {\n\tfirst();\n\tsecond();\n}\n",
        ),
        Case::applied(
            "one typo in a line",
            b"the quick brown fox\njumps over the lazy dog\n",
            "the quik brown fox",
            "the slow brown fox",
            MatchKind::Fuzzy,
            b"the slow brown fox\njumps over the lazy dog\n",
        ),
        Case::refused(
            "fuzzy matches two near-identical lines",
            b"alpha one\nalpha two\nalpha one\n",
            "alpha ono",
            "beta",
            ToolErrorCode::AmbiguousMatch,
        ),
        Case::applied(
            "CRLF is preserved",
            b"one\r\ntwo\r\n",
            "two",
            "three",
            MatchKind::Exact,
            b"one\r\nthree\r\n",
        ),
        Case::applied(
            "UTF-8 BOM and CRLF are preserved",
            b"\xEF\xBB\xBFone\r\ntwo\r\n",
            "two",
            "three",
            MatchKind::Exact,
            b"\xEF\xBB\xBFone\r\nthree\r\n",
        ),
        Case::applied(
            "UTF-16LE with BOM is preserved",
            &utf16("one\ntwo\n", true),
            "two",
            "three",
            MatchKind::Exact,
            &utf16("one\nthree\n", true),
        ),
        Case::applied(
            "UTF-16BE with BOM is preserved",
            &utf16("one\ntwo\n", false),
            "two",
            "three",
            MatchKind::Exact,
            &utf16("one\nthree\n", false),
        ),
        Case::applied(
            "CRLF in old_string against an LF file",
            b"one\ntwo\n",
            "one\r\ntwo",
            "ONE\nTWO",
            MatchKind::Exact,
            b"ONE\nTWO\n",
        ),
        Case::applied(
            "LF in new_string against a CRLF file",
            b"one\r\ntwo\r\n",
            "two",
            "three\r\nfour",
            MatchKind::Exact,
            b"one\r\nthree\r\nfour\r\n",
        ),
        Case::refused(
            "empty old_string",
            b"a\n",
            "",
            "x",
            ToolErrorCode::InvalidArguments,
        ),
        Case::refused(
            "no match",
            b"alpha\nbeta\n",
            "missing",
            "x",
            ToolErrorCode::NoMatch,
        ),
        Case::applied(
            "indented multi-line insertion",
            b"fn main() {\n    body();\n}\n",
            "\tbody();",
            "\tfirst();\n\tsecond();",
            MatchKind::Indentation,
            b"fn main() {\n    first();\n    second();\n}\n",
        ),
        Case::refused_all(
            "replace_all is refused for fuzzy matching",
            b"the quick brown fox\n",
            "the quik brown fox",
            "x",
            ToolErrorCode::InvalidArguments,
        ),
    ]
}

#[test]
fn the_edit_corpus_matches_the_recorded_baseline() {
    let temp = tempfile::tempdir().expect("tempdir");
    let cases = cases();
    let mut strategies: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut refusals: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut applied = 0usize;
    let mut refused = 0usize;
    let mut unexpected = 0usize;

    println!("{:<44} {:<14} strategy / code", "case", "outcome");
    for (index, case) in cases.iter().enumerate() {
        let path = temp.path().join(format!("case-{index:02}.txt"));
        if let Err(error) = std::fs::write(&path, &case.contents) {
            panic!("write {}: {error}", path.display());
        }
        let request = EditRequest {
            path: path.clone(),
            old_string: case.old.clone(),
            new_string: case.new.clone(),
            replace_all: case.replace_all,
        };
        let result = edit(&request, 1_048_576);
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) => panic!("read {}: {error}", path.display()),
        };
        match result {
            Ok(outcome) => {
                let Expected::Applied {
                    strategy,
                    replacements,
                } = case.expected
                else {
                    unexpected += 1;
                    println!("{:<44} UNEXPECTED  applied", case.name);
                    continue;
                };
                if outcome.strategy != strategy || outcome.replacements != replacements {
                    unexpected += 1;
                    println!(
                        "{:<44} UNEXPECTED  {} x{} (wanted {} x{})",
                        case.name,
                        outcome.strategy.as_str(),
                        outcome.replacements,
                        strategy.as_str(),
                        replacements
                    );
                    continue;
                }
                if bytes != case.expected_contents {
                    unexpected += 1;
                    println!("{:<44} WRONG FILE", case.name);
                    continue;
                }
                applied += 1;
                *strategies.entry(outcome.strategy.as_str()).or_insert(0) += 1;
                println!(
                    "{:<44} {:<14} {} x{}",
                    case.name,
                    "applied",
                    outcome.strategy.as_str(),
                    outcome.replacements
                );
            }
            Err(failure) => match case.expected {
                Expected::Refused(code) if failure.code == code => {
                    refused += 1;
                    *refusals.entry(failure.code.as_str()).or_insert(0) += 1;
                    println!(
                        "{:<44} {:<14} {}",
                        case.name,
                        "refused",
                        failure.code.as_str()
                    );
                }
                _ => {
                    unexpected += 1;
                    println!("{:<44} UNEXPECTED  {}", case.name, failure.code.as_str());
                }
            },
        }
    }

    println!();
    println!(
        "corpus: {} cases, {applied} applied, {refused} refused as expected, {unexpected} unexpected",
        cases.len()
    );
    println!("strategies: {strategies:?}");
    println!("refusals: {refusals:?}");
    assert_eq!(unexpected, 0, "the edit baseline regressed");
}

#[test]
fn the_real_source_sample_applies_exactly() {
    const SOURCES: &[(&str, &str)] = &[
        ("args.rs", include_str!("../src/args.rs")),
        ("dispatch.rs", include_str!("../src/dispatch.rs")),
        ("edit.rs", include_str!("../src/edit.rs")),
        ("error.rs", include_str!("../src/error.rs")),
        ("glob.rs", include_str!("../src/glob.rs")),
        ("grep.rs", include_str!("../src/grep.rs")),
        ("list_dir.rs", include_str!("../src/list_dir.rs")),
        ("patch.rs", include_str!("../src/patch.rs")),
        ("path.rs", include_str!("../src/path.rs")),
        ("policy.rs", include_str!("../src/policy.rs")),
        ("read.rs", include_str!("../src/read.rs")),
        ("reduce.rs", include_str!("../src/reduce.rs")),
        ("shell.rs", include_str!("../src/shell.rs")),
        ("spec.rs", include_str!("../src/spec.rs")),
        ("text.rs", include_str!("../src/text.rs")),
    ];

    let temp = tempfile::tempdir().expect("tempdir");
    let mut sampled = 0usize;
    let mut skipped = 0usize;
    for (name, contents) in SOURCES {
        // The longest line that occurs exactly once is a realistic edit target:
        // it is long enough to be meaningful and cannot be ambiguous.
        let line = contents
            .lines()
            .filter(|line| !line.trim().is_empty() && contents.matches(*line).count() == 1)
            .max_by_key(|line| line.len());
        let Some(line) = line else {
            skipped += 1;
            continue;
        };
        let path = temp.path().join(name);
        if let Err(error) = std::fs::write(&path, contents) {
            panic!("write {}: {error}", path.display());
        }
        let replacement = format!("{line} // baseline");
        let expected = contents.replacen(line, &replacement, 1);
        let request = EditRequest {
            path: path.clone(),
            old_string: line.to_string(),
            new_string: replacement,
            replace_all: false,
        };
        let outcome = match edit(&request, 1_048_576) {
            Ok(outcome) => outcome,
            Err(failure) => panic!("{name}: {}", failure.render()),
        };
        assert_eq!(outcome.strategy, MatchKind::Exact, "{name}");
        assert_eq!(outcome.replacements, 1, "{name}");
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) => panic!("read {}: {error}", path.display()),
        };
        assert_eq!(String::from_utf8_lossy(&bytes), expected, "{name}");
        sampled += 1;
    }
    println!("real source sample: {sampled} applied exactly, {skipped} skipped (no unique line)");
    assert_eq!(sampled + skipped, SOURCES.len());
    assert!(sampled >= 10, "the sample shrank to {sampled} files");
}
