//! `web_fetch` with `find`: the passages of a long page that hold what was
//! asked for, instead of the page piece by piece.

use std::collections::HashSet;

/// Characters shown before and after a match.
const BEFORE: usize = 300;
const AFTER: usize = 900;
/// The size of a passage when no exact match exists and the closest are shown.
const BLOCK: usize = 1_000;
const CLOSEST: usize = 5;
/// Places named after those that did not fit.
const NAMED: usize = 12;

/// A part of the text, in characters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Span {
    start: usize,
    end: usize,
}

/// The passages of `text` with one of the phrases of `query` (separated by
/// `|`), at most `max_chars` of them; `None` when not even a word is there.
pub fn passages(text: &str, query: &str, max_chars: usize) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    let lower: Vec<char> = chars.iter().map(|c| fold(*c)).collect();
    let phrases: Vec<Vec<char>> = query
        .split('|')
        .map(|phrase| {
            let words: Vec<&str> = phrase.split_whitespace().collect();
            words.join(" ").chars().map(fold).collect::<Vec<char>>()
        })
        .filter(|phrase| !phrase.is_empty())
        .collect();
    let hits: Vec<usize> = (0..lower.len())
        .filter(|at| phrases.iter().any(|phrase| matches_at(&lower, *at, phrase)))
        .collect();
    let (spans, head) = if hits.is_empty() {
        let spans = closest(&lower, &phrases);
        (
            spans,
            format!("Nothing matches {query:?} exactly; the closest passages:"),
        )
    } else {
        let head = format!("{} matches for {query:?}", hits.len());
        (around(&hits, &lower), head)
    };
    if spans.is_empty() {
        return None;
    }
    let mut out = head;
    let mut room = max_chars;
    let mut left = Vec::new();
    for span in spans {
        let size = span.end - span.start;
        if size > room && room < max_chars {
            left.push(span.start);
            continue;
        }
        let shown: String = chars[span.start..span.end].iter().take(room).collect();
        room = room.saturating_sub(size);
        out.push_str(&format!(
            "\n\n--- characters {}-{} ---\n{}",
            span.start,
            span.end,
            shown.trim()
        ));
    }
    if !left.is_empty() {
        let places: Vec<String> = left.iter().take(NAMED).map(usize::to_string).collect();
        out.push_str(&format!(
            "\n\n[{} more passages, at characters {}{}]",
            left.len(),
            places.join(", "),
            if left.len() > NAMED { ", …" } else { "" }
        ));
    }
    Some(out)
}

/// One character in lower case, so that places stay the same.
fn fold(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// Whether `phrase` starts at `at`; a space in it is any white space, as a
/// phrase may go over the end of a line.
fn matches_at(text: &[char], at: usize, phrase: &[char]) -> bool {
    let mut place = at;
    for wanted in phrase {
        if *wanted == ' ' {
            let start = place;
            while text.get(place).is_some_and(|c| c.is_whitespace()) {
                place += 1;
            }
            if place == start {
                return false;
            }
        } else if text.get(place) == Some(wanted) {
            place += 1;
        } else {
            return false;
        }
    }
    true
}

/// The text around each hit, whole lines, passages that touch made one.
fn around(hits: &[usize], text: &[char]) -> Vec<Span> {
    let mut spans: Vec<Span> = Vec::new();
    for hit in hits {
        let from = hit.saturating_sub(BEFORE);
        let start = (from..*hit)
            .find(|at| *at == 0 || text[at - 1] == '\n')
            .unwrap_or(from);
        let to = (hit + AFTER).min(text.len());
        let end = (*hit..to)
            .rev()
            .find(|at| text[*at] == '\n')
            .filter(|at| to < text.len() && at - hit > AFTER / 2)
            .unwrap_or(to);
        match spans.last_mut() {
            Some(last) if start <= last.end => last.end = last.end.max(end),
            _ => spans.push(Span { start, end }),
        }
    }
    spans
}

/// The passages with the most of the words, in the order of the page.
fn closest(text: &[char], phrases: &[Vec<char>]) -> Vec<Span> {
    let words: HashSet<Vec<char>> = phrases
        .iter()
        .flat_map(|phrase| phrase.split(|c| !c.is_alphanumeric()))
        .filter(|word| word.len() > 2)
        .map(<[char]>::to_vec)
        .collect();
    let mut found: Vec<(usize, Span)> = (0..text.len())
        .step_by(BLOCK)
        .map(|start| {
            let end = (start + BLOCK).min(text.len());
            let score = words
                .iter()
                .filter(|word| (start..end).any(|at| matches_at(text, at, word)))
                .count();
            (score, Span { start, end })
        })
        .filter(|(score, _)| *score > 0)
        .collect();
    let best = found.iter().map(|(score, _)| *score).max().unwrap_or(0);
    // One word of several says little when another passage has most of them.
    found.retain(|(score, _)| score * 2 > best);
    found.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.start.cmp(&b.1.start)));
    found.truncate(CLOSEST);
    let mut spans: Vec<Span> = found.into_iter().map(|(_, span)| span).collect();
    spans.sort_by_key(|span| span.start);
    spans
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    fn page() -> String {
        let filler = "Nothing of note is said on this line of the page.\n".repeat(200);
        format!(
            "{filler}Section 4. The Harbour\n   Office opens at eight.\n{filler}Fees are due at noon.\n{filler}"
        )
    }

    #[test]
    fn shows_only_the_passages_that_match() {
        let found = passages(&page(), "harbour office | fees", 20_000).expect("both are there");
        assert!(found.starts_with("2 matches for"), "{found}");
        assert!(found.contains("opens at eight") && found.contains("due at noon"));
        assert!(found.len() < 4_000, "{}", found.len());
    }

    #[test]
    fn the_place_named_is_where_the_passage_starts() {
        let text = page();
        let found = passages(&text, "fees are due", 20_000).expect("it is there");
        let place = found.split("--- characters ").nth(1).expect("a place");
        let start: usize = place
            .split('-')
            .next()
            .and_then(|n| n.parse().ok())
            .expect("a number");
        let shown: String = text.chars().skip(start).take(1_200).collect();
        assert!(shown.contains("Fees are due at noon"));
    }

    #[test]
    fn falls_back_to_the_closest_and_says_so() {
        let found = passages(&page(), "opening hours of the harbour office", 20_000)
            .expect("words are there");
        assert!(found.starts_with("Nothing matches"), "{found}");
        assert!(found.contains("opens at eight"));
        assert!(passages(&page(), "zeppelin", 20_000).is_none());
        assert!(passages(&page(), " | ", 20_000).is_none());
    }

    #[test]
    fn names_what_did_not_fit() {
        let found =
            passages(&format!("{}{}", page(), page()), "harbour", 1_500).expect("two are there");
        assert!(
            found.contains("[1 more passages, at characters "),
            "{found}"
        );
    }
}
