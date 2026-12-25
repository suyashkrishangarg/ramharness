//! Figures in a written text that the model has seen nowhere.
//!
//! A model that reads a table and adds it up in its head gets some totals
//! wrong: in one report of a 33B model all of them were (December 2026). The
//! harness knows every number that a file, a command or the user showed. One
//! in a text for people that is none of them was worked out without a tool,
//! or made up. Those are named, and the model is asked to calculate them.

use std::collections::HashSet;

/// Smaller numbers are counted or said without a source all the time.
const SMALLEST: f64 = 100.0;
/// One such figure may be a simple difference; from two on they are named.
const FROM: usize = 2;
const MOST: usize = 8;

/// One number in a text, as it is written.
struct Figure<'a> {
    text: &'a str,
    value: f64,
    /// Not a share, a year or a part of a name or date.
    counts: bool,
}

/// The numbers in `text`; `1,234.5` is one.
fn figures(text: &str) -> Vec<Figure<'_>> {
    let bytes = text.as_bytes();
    let digit = |at: usize| bytes.get(at).is_some_and(u8::is_ascii_digit);
    let mut found = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        if !digit(at) {
            at += 1;
            continue;
        }
        let start = at;
        while digit(at) {
            at += 1;
        }
        let mut thousands = false;
        while at - start <= 24
            && bytes.get(at) == Some(&b',')
            && (1..=3).all(|step| digit(at + step))
            && !digit(at + 4)
        {
            thousands = true;
            at += 4;
        }
        let mut decimals = false;
        if bytes.get(at) == Some(&b'.') && digit(at + 1) {
            decimals = true;
            at += 1;
            while digit(at) {
                at += 1;
            }
        }
        let shown = &text[start..at];
        let Ok(value) = shown.replace(',', "").parse::<f64>() else {
            continue;
        };
        let joins = |byte: u8| byte.is_ascii_alphanumeric() || b"-/:_.#".contains(&byte);
        let before = start.checked_sub(1).is_some_and(|i| joins(bytes[i]));
        let after = bytes.get(at).is_some_and(|byte| match byte {
            b'%' => true,
            // The end of a sentence, or a range such as 09:21-09:52.
            b'.' | b'-' | b'/' | b':' => digit(at + 1),
            byte => byte.is_ascii_alphanumeric() || *byte == b'_',
        });
        let year = !thousands && !decimals && (1900.0..=2100.0).contains(&value);
        found.push(Figure {
            text: shown,
            value,
            counts: !before && !after && !year,
        });
    }
    found
}

/// Whole numbers that `value` may stand for, also when it was rounded.
#[allow(clippy::cast_possible_truncation)] // far below the limits of either
fn whole(value: f64) -> [i64; 2] {
    [value.floor() as i64, value.round() as i64]
}

/// Adds the numbers of a text the model was shown.
pub fn see(seen: &mut HashSet<i64>, text: &str) {
    for figure in figures(text) {
        seen.extend(whole(figure.value));
        // `35,210` in a table is two values.
        if figure.text.contains(',') {
            let parts = figure.text.split([',', '.']);
            seen.extend(parts.filter_map(|part| part.parse::<i64>().ok()));
        }
    }
}

/// What to add to the result of writing `text`, or `None` when its figures
/// were all shown to the model.
pub fn note(text: &str, seen: &HashSet<i64>) -> Option<String> {
    let mut unknown: Vec<&str> = Vec::new();
    for figure in figures(text) {
        if figure.counts
            && figure.value >= SMALLEST
            && !whole(figure.value).iter().any(|value| seen.contains(value))
            && !unknown.contains(&figure.text)
        {
            unknown.push(figure.text);
        }
    }
    if unknown.len() < FROM {
        return None;
    }
    let more = match unknown.len().saturating_sub(MOST) {
        0 => String::new(),
        more => format!(" and {more} more"),
    };
    unknown.truncate(MOST);
    Some(format!(
        "[ramharness] These figures are in nothing you have read or run: {}{more}. Sums worked out without a tool go wrong. Calculate them from the source with one command now, and correct the text where it differs.",
        unknown.join("; ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(text: &str) -> HashSet<i64> {
        let mut seen = HashSet::new();
        see(&mut seen, text);
        seen
    }

    #[test]
    fn totals_nobody_calculated_are_named() {
        let table = "2026-01-15,North,Desk,35,210\n2026-01-28,South,Desk,3,210\n";
        let report = "# 2026\n\nTotal: **$109,595**, North $46,595 (42.5%).\nA desk is 210. 100% of it in 2026-01.\n";
        let note = note(report, &seen(table)).expect("note");
        assert!(note.contains("run: 109,595; 46,595. Sums"), "{note}");
    }

    #[test]
    fn figures_that_were_shown_are_fine_in_any_form() {
        let output = "total 116090\nNorth 44845.0\nshare 38.63 mean 1234.56\nrow,35,210\n";
        let report = "116,090 in all, North 44,845; a mean of 1,235 or 1234.6. Desk: 210.";
        assert_eq!(note(report, &seen(output)), None);
        // One is let through: it may be a difference.
        assert_eq!(note("116,090 less 44,845 is 71,245", &seen(output)), None);
    }

    #[test]
    fn dates_times_names_and_small_numbers_are_no_figures() {
        let text =
            "On 2026-12-25 at 10:300, v4.200.1, ISO-9001, page_404, 38.6% of 12 and 99, in 2025.";
        assert_eq!(note(text, &HashSet::new()), None);
    }
}
