//! Sentences that hold only when every case does.
//!
//! "North led in every month", "it fell steadily until April": models put
//! such remarks into a report from totals that do not show them, also when
//! the system prompt asks for a check (seen in both reports of
//! Nemotron 3.5 Super that were read closely, December 2026). Said once more next to the sentence
//! itself, right after it was written, the check is made. No judgement is
//! passed here: the words are found, the model looks.

use std::sync::LazyLock;

use regex_lite::Regex;

const MOST: usize = 4;
const LONGEST: usize = 200;

#[allow(clippy::expect_used)] // a fixed pattern that the tests use
static ABSOLUTE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b(?:every|everywhere|always|never|nobody|no one|none|only|alone|combined|steadily|consistently|continuously|throughout|without exception|each (?:month|year|week|day|quarter|region|time|one)|all (?:months|years|regions|quarters|three|four|five|six)|despite|(?:fewer|less|lower|higher|larger|smaller)\b[^.;]{0,80}\bthan)\b",
    )
    .expect("pattern")
});

/// "only 11.2%" is a small number, not a claim about every case.
#[allow(clippy::expect_used)]
static ONLY_SO_MANY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bonly (?:about |around |some |just )?(?:[$€£₹]?\d|one\b|two\b|three\b|a\b)")
        .expect("pattern")
});

/// The most or the least of all cases: "the lowest-volume product". Common
/// and mostly right, so these only fill what the first sort leaves free.
#[allow(clippy::expect_used)]
static EXTREME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b(?:most|least|lowest|highest|largest|smallest|biggest|strongest|weakest|best|worst|fastest|slowest|standout)\b",
    )
    .expect("pattern")
});

/// What to add to the result of writing `text`, or `None` when no sentence in
/// it makes such a claim about figures.
pub fn note(text: &str) -> Option<String> {
    let all: Vec<&str> = text
        .lines()
        .filter(|line| !line.trim_start().starts_with(['|', '#', '`']))
        .flat_map(sentences)
        .collect();
    let absolute = |sentence: &str| ABSOLUTE.is_match(&ONLY_SO_MANY.replace_all(sentence, ""));
    let every = all.iter().filter(|sentence| absolute(sentence));
    let extreme = all
        .iter()
        .filter(|sentence| !absolute(sentence) && EXTREME.is_match(sentence));
    let found: Vec<String> = every
        .chain(extreme)
        .take(MOST)
        .map(|sentence| sentence.chars().take(LONGEST).collect())
        .collect();
    // A text without figures makes no claim about them.
    let figures = text.chars().filter(char::is_ascii_digit).count();
    if found.is_empty() || figures < 20 {
        return None;
    }
    Some(format!(
        "[ramharness] These sentences are true only if every case or comparison in them fits:\n- {}\nHold each against its source now; where it is about figures, calculate it. Correct what does not hold.",
        found.join("\n- ")
    ))
}

/// The sentences of a line; a point inside a number ends none.
fn sentences(line: &str) -> impl Iterator<Item = &str> {
    let line = line.trim().trim_start_matches(['-', '>', ' ']);
    let line = line.strip_prefix("* ").unwrap_or(line);
    line.split_inclusive(". ")
        .flat_map(|part| part.split_inclusive("; "))
        .map(str::trim)
        .filter(|part| !part.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sentences_about_every_case_are_named() {
        let text = "# Sales, every month\n\nTotal: $116,090 in 54 orders, 38.6% of it from North.\n\n| Every | 1 |\n\n- **North led** in every month. Desks made 68.4% of it.\n- January alone beat February to April; it was 26,600.\n";
        let note = note(text).expect("note");
        assert!(note.contains("- **North led** in every month.\n"), "{note}");
        assert!(
            note.contains("- January alone beat February to April;\n"),
            "{note}"
        );
        assert!(
            !note.contains("Desks") && !note.contains("| Every"),
            "{note}"
        );
    }

    #[test]
    fn extremes_come_after_claims_about_every_case_and_small_numbers_are_none() {
        let text = "Total: 116,090 in 54 orders; North 44,845, South 36,840.\nLamps made only 11.2% of it.\nDesks are the lowest-volume product.\nNorth leads every product line.\n";
        let note = note(text).expect("note");
        let (every, extreme) = (note.find("every product"), note.find("lowest-volume"));
        assert!(every.is_some() && every < extreme, "{note}");
        assert!(!note.contains("Lamps"), "{note}");
    }

    #[test]
    fn a_comparison_made_in_passing_is_named() {
        let text = "North 44,845, South 36,840, East 34,405.\n- Desks made 79,380 despite fewer units sold than lamps.\n- Lamps sold a lower number of units than chairs.\n";
        let note = note(text).expect("note");
        assert!(
            note.contains("despite fewer") && note.contains("than chairs"),
            "{note}"
        );
    }

    #[test]
    fn a_text_without_such_claims_or_figures_is_left_alone() {
        assert_eq!(note("We never close. Come every day."), None);
        assert_eq!(
            note("North made 44,845 of 116,090, South 36,840, East 34,405."),
            None
        );
    }
}
