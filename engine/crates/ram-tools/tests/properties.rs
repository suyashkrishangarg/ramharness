//! Property and fuzz tests for the edit engine.
//!
//! These complement the example-based unit tests. The properties are:
//!
//! - decode/encode round-trips every supported encoding, BOM and line ending;
//! - a unique exact pattern changes exactly its own line;
//! - a duplicated exact pattern is always refused;
//! - an exact hunk replaces exactly its block;
//! - a generated add-file patch parses to the same contents.
//!
//! The fuzz properties check that arbitrary bytes and arbitrary patch text
//! never panic the decoder or the parser.

use std::path::Path;

use proptest::prelude::*;
use ram_tools::MatchKind;
use ram_tools::ToolErrorCode;
use ram_tools::edit::apply_hunk;
use ram_tools::edit::replace_text;
use ram_tools::patch::ParsedOp;
use ram_tools::patch::parse;
use ram_tools::text::DecodedText;
use ram_tools::text::Encoding;
use ram_tools::text::Eol;
use ram_tools::text::decode;

fn eol() -> impl Strategy<Value = Eol> {
    prop_oneof![Just(Eol::Lf), Just(Eol::CrLf), Just(Eol::Cr)]
}

fn encoding_and_bom() -> impl Strategy<Value = (Encoding, bool, Eol)> {
    prop_oneof![
        (Just(Encoding::Utf8), any::<bool>(), eol()),
        (Just(Encoding::Utf16Le), Just(true), eol()),
        (Just(Encoding::Utf16Be), Just(true), eol()),
    ]
}

/// Text with at least one newline, so the dominant line ending is meaningful.
fn multiline_text() -> impl Strategy<Value = String> {
    "[a-z \t]{0,40}\n[a-z \t\n]{0,160}"
}

fn words() -> impl Strategy<Value = String> {
    "[a-z ]{0,80}"
}

fn patch_line() -> impl Strategy<Value = String> {
    prop_oneof![
        Just("*** Begin Patch".to_string()),
        Just("*** End Patch".to_string()),
        Just("*** End of File".to_string()),
        Just("@@".to_string()),
        "\\*\\*\\* (Add|Delete|Update) File: [a-z./]{0,12}",
        "\\*\\*\\* Move to: [a-z./]{0,12}",
        "[+\\- ][a-z ]{0,20}",
        "[a-z ]{0,20}",
    ]
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 64, ..ProptestConfig::default() })]

    #[test]
    fn encode_decode_round_trips(
        text in multiline_text(),
        (encoding, bom, eol) in encoding_and_bom(),
    ) {
        let decoded = DecodedText {
            text: text.clone(),
            encoding,
            bom,
            eol,
            original_len: 0,
        };
        let bytes = decoded.encode(&text);
        let back = decode(&bytes, Path::new("property.txt")).expect("decode");
        prop_assert_eq!(&back.text, &text);
        prop_assert_eq!(back.encoding, encoding);
        prop_assert_eq!(back.bom, bom);
        prop_assert_eq!(back.eol, eol);
    }

    #[test]
    fn a_unique_line_is_replaced_without_touching_its_neighbours(
        prefix in words(),
        suffix in words(),
    ) {
        let before = format!("{prefix}\nUNIQUE_SENTINEL\n{suffix}\n");
        let (after, kind, _, count) =
            replace_text(&before, "UNIQUE_SENTINEL", "REPLACED", false).expect("unique match");
        prop_assert_eq!(kind, MatchKind::Exact);
        prop_assert_eq!(count, 1);
        prop_assert_eq!(after, format!("{prefix}\nREPLACED\n{suffix}\n"));
    }

    #[test]
    fn a_duplicated_pattern_is_always_ambiguous(word in "[a-z]{1,20}") {
        let before = format!("{word}\n{word}\n");
        let failure = replace_text(&before, &word, "x", false).expect_err("ambiguous");
        prop_assert_eq!(failure.code, ToolErrorCode::AmbiguousMatch);
    }

    #[test]
    fn an_exact_hunk_replaces_exactly_its_block(
        before in prop::collection::vec("[a-z]{1,12}", 0..8),
        target in prop::collection::vec("[A-Z]{1,12}", 1..5),
        replacement in prop::collection::vec("[A-Z]{1,12}", 1..5),
        after in prop::collection::vec("[a-z]{1,12}", 0..8),
    ) {
        let mut lines = before.clone();
        lines.extend(target.clone());
        lines.extend(after.clone());
        let text = format!("{}\n", lines.join("\n"));
        let (updated, kind, _) = apply_hunk(&text, &target, &replacement, None, false).expect("exact hunk");
        prop_assert_eq!(kind, MatchKind::Exact);

        let mut expected = before;
        expected.extend(replacement);
        expected.extend(after);
        prop_assert_eq!(updated, format!("{}\n", expected.join("\n")));
    }

    #[test]
    fn a_generated_add_patch_round_trips(contents in prop::collection::vec("[a-z ]{0,20}", 0..6)) {
        let mut patch = String::from("*** Begin Patch\n*** Add File: a.txt\n");
        for line in &contents {
            patch.push('+');
            patch.push_str(line);
            patch.push('\n');
        }
        patch.push_str("*** End Patch");
        let parsed = parse(&patch).expect("parse");
        let expected = if contents.is_empty() {
            String::new()
        } else {
            format!("{}\n", contents.join("\n"))
        };
        prop_assert_eq!(
            parsed.operations,
            vec![ParsedOp::Add {
                path: "a.txt".to_string(),
                contents: expected,
            }]
        );
    }

    /// Fuzz: arbitrary text and patterns never panic the matcher.
    #[test]
    fn replace_text_never_panics(
        text in any::<String>(),
        old in any::<String>(),
        new in any::<String>(),
    ) {
        let _ = replace_text(&text, &old, &new, false);
        let _ = replace_text(&text, &old, &new, true);
    }

    /// Fuzz: arbitrary bytes are either rejected or decoded, never a panic.
    #[test]
    fn decode_never_panics(bytes in prop::collection::vec(any::<u8>(), 0..512)) {
        let _ = decode(&bytes, Path::new("fuzz.bin"));
    }

    /// Fuzz: arbitrary strings and patch-shaped lines never panic the parser.
    #[test]
    fn the_patch_parser_never_panics(patch in any::<String>()) {
        let _ = parse(&patch);
    }

    #[test]
    fn the_patch_parser_never_panics_on_patch_shaped_lines(
        lines in prop::collection::vec(patch_line(), 0..24),
    ) {
        let patch = lines.join("\n");
        let _ = parse(&patch);
    }
}
