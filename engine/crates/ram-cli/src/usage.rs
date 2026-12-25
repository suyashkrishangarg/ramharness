//! `ramharness usage` and `ramharness search`: what the session logs say
//! across chats. Both read the logs themselves, so they need no index and
//! cannot disagree with what happened.

use std::collections::BTreeMap;
use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;
use std::time::SystemTime;

use ram_events::EventEnvelope;
use ram_events::kinds;
use ram_events::segment::replay_session;
use serde_json::Value;
use serde_json::json;

const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// Characters shown on each side of a match.
const AROUND: usize = 60;

/// Session folders changed in the last `days`, latest first.
fn recent(root: &Path, days: u32) -> Vec<(String, PathBuf)> {
    let oldest = SystemTime::now().checked_sub(Duration::from_secs(u64::from(days) * 86_400));
    let mut found: Vec<(SystemTime, String, PathBuf)> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let dir = entry.path();
            // A folder's own time does not move when a file in it grows.
            let changed = std::fs::read_dir(&dir)
                .ok()?
                .filter_map(Result::ok)
                .filter(|file| file.file_name().to_string_lossy().starts_with("seg-"))
                .filter_map(|file| file.metadata().ok()?.modified().ok())
                .max()?;
            let id = entry.file_name().into_string().ok()?;
            oldest
                .is_none_or(|oldest| changed >= oldest)
                .then_some((changed, id, dir))
        })
        .collect();
    found.sort_by_key(|(changed, _, _)| std::cmp::Reverse(*changed));
    found.into_iter().map(|(_, id, dir)| (id, dir)).collect()
}

/// Reads every session on a few threads and keeps what `pick` returns, in order.
fn read_all<T: Send>(
    sessions: &[(String, PathBuf)],
    resolve_blobs: bool,
    pick: impl Fn(&str, &[EventEnvelope]) -> Option<T> + Sync,
) -> Vec<T> {
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get().min(8));
    let size = sessions.len().div_ceil(threads).max(1);
    let pick = &pick;
    std::thread::scope(|scope| {
        // Collected so that every thread starts before the first is waited for.
        #[allow(clippy::needless_collect)]
        let parts: Vec<_> = sessions
            .chunks(size)
            .map(|part| {
                scope.spawn(move || {
                    part.iter()
                        .filter_map(|(id, dir)| {
                            // A log that cannot be read is left out, not an error for the rest.
                            let replay = replay_session(dir, resolve_blobs).ok()?;
                            pick(id, &replay.events)
                        })
                        .collect::<Vec<T>>()
                })
            })
            .collect();
        parts
            .into_iter()
            .flat_map(|part| part.join().unwrap_or_default())
            .collect()
    })
}

#[derive(Default)]
struct Sum {
    calls: u64,
    input: u64,
    cached: u64,
    output: u64,
}

/// Tokens per session, day (in local time, `offset_minutes` east of UTC) and model.
fn sums(events: &[EventEnvelope], offset_minutes: i64) -> BTreeMap<(i64, String), Sum> {
    let mut out: BTreeMap<(i64, String), Sum> = BTreeMap::new();
    for event in events
        .iter()
        .filter(|event| event.kind == kinds::MODEL_CALL)
    {
        let usage = &event.payload["usage"];
        let count = |key: &str| usage[key].as_u64().unwrap_or(0);
        let day = (event.recorded_at_ms + offset_minutes * 60_000).div_euclid(DAY_MS);
        let model = event.payload["model"].as_str().unwrap_or("unknown");
        let sum = out.entry((day, model.to_string())).or_default();
        sum.calls += 1;
        sum.input += count("input_tokens");
        // The log keeps it beside `usage`, as the engine writes it.
        sum.cached += event.payload["cached_input_tokens"].as_u64().unwrap_or(0);
        sum.output += count("output_tokens");
    }
    out
}

/// `ramharness usage`: one row per session, day and model.
pub fn usage(root: &Path, days: u32, offset_minutes: i64, json: bool) -> anyhow::Result<()> {
    let rows: Vec<Value> = read_all(&recent(root, days), false, |id, events| {
        let rows: Vec<Value> = sums(events, offset_minutes)
            .into_iter()
            .map(|((day, model), sum)| {
                json!({
                    "session_id": id, "day": day, "model": model, "calls": sum.calls,
                    "input_tokens": sum.input, "cached_input_tokens": sum.cached,
                    "output_tokens": sum.output,
                })
            })
            .collect();
        Some(rows)
    })
    .into_iter()
    .flatten()
    .collect();
    if json {
        println!("{}", json!({ "days": days, "rows": rows }));
        return Ok(());
    }
    let mut models: BTreeMap<&str, (u64, u64, u64)> = BTreeMap::new();
    for row in &rows {
        let sum = models
            .entry(row["model"].as_str().unwrap_or(""))
            .or_default();
        sum.0 += row["calls"].as_u64().unwrap_or(0);
        sum.1 += row["input_tokens"].as_u64().unwrap_or(0);
        sum.2 += row["output_tokens"].as_u64().unwrap_or(0);
    }
    if models.is_empty() {
        println!("nothing used in the last {days} days");
        return Ok(());
    }
    println!("Last {days} days");
    for (model, (calls, input, output)) in models {
        println!("{model:<48} {calls:>6} calls {input:>12} in {output:>10} out");
    }
    Ok(())
}

/// The text around the first place `needle` (in lower case) is in `text`.
fn around(text: &str, needle: &str) -> Option<String> {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let at = flat.to_lowercase().find(needle)?;
    // Lower case can change a character's length: count characters, not bytes.
    let start = flat.to_lowercase()[..at].chars().count();
    let from = start.saturating_sub(AROUND);
    let mut out: String = flat
        .chars()
        .skip(from)
        .take(needle.chars().count() + 2 * AROUND)
        .collect();
    if from > 0 {
        out.insert(0, '…');
    }
    Some(out)
}

fn first_match(events: &[EventEnvelope], needle: &str) -> Option<Value> {
    events.iter().find_map(|event| {
        let (who, key) = match event.kind.as_str() {
            kinds::TURN_STARTED => ("you", "prompt"),
            kinds::MODEL_CALL => ("agent", "text"),
            _ => return None,
        };
        let text = around(event.payload[key].as_str()?, needle)?;
        Some(json!({ "who": who, "text": text, "seq": event.seq, "at_ms": event.recorded_at_ms }))
    })
}

/// `ramharness search`: chats in which you or the agent said `text`.
pub fn search(root: &Path, text: &str, limit: usize, json: bool) -> anyhow::Result<()> {
    let needle = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    anyhow::ensure!(!needle.is_empty(), "say what to look for");
    let mut found = read_all(&recent(root, 3650), true, |id, events| {
        let mut hit = first_match(events, &needle)?;
        hit["session_id"] = json!(id);
        Some(hit)
    });
    found.truncate(limit);
    if json {
        println!("{}", json!({ "matches": found }));
        return Ok(());
    }
    for hit in found {
        let part = |key: &str| hit[key].as_str().unwrap_or_default().to_string();
        println!("{}  {}: {}", part("session_id"), part("who"), part("text"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use ram_events::segment::SessionLog;

    fn log(root: &Path, id: &str, prompt: &str) {
        let (mut log, _) = SessionLog::open(root, id, "agent").expect("log");
        log.append(kinds::TURN_STARTED, json!({"prompt": prompt}))
            .expect("append");
        for _ in 0..2 {
            log.append(
                kinds::MODEL_CALL,
                json!({"model": "m", "text": "The Façade is done", "cached_input_tokens": 4, "usage":
                    {"input_tokens": 10, "output_tokens": 3}}),
            )
            .expect("append");
        }
        log.sync().expect("sync");
    }

    #[test]
    fn adds_up_calls_by_model_and_finds_words_from_both_sides() {
        let temp = tempfile::tempdir().expect("tempdir");
        log(temp.path(), "one", "paint the wall");
        log(temp.path(), "two", "other");
        let sessions = recent(temp.path(), 1);
        assert_eq!(sessions.len(), 2);
        let totals = read_all(&sessions, false, |_, events| {
            sums(events, 0)
                .into_values()
                .next()
                .map(|s| (s.calls, s.input, s.cached, s.output))
        });
        assert_eq!(totals, [(2, 20, 8, 6), (2, 20, 8, 6)]);
        let found = |needle: &str| {
            read_all(&sessions, true, |_, events| first_match(events, needle))
                .into_iter()
                .map(|hit| hit["who"].clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(found("the wall"), ["you"]);
        assert_eq!(found("façade is"), ["agent", "agent"]);
        assert!(found("nothing").is_empty());
    }

    #[test]
    fn shows_the_words_around_a_match() {
        let long = format!("{} needle {}", "a ".repeat(100), "b ".repeat(100));
        let shown = around(&long, "needle").expect("found");
        assert!(shown.starts_with('…') && shown.contains("a needle b"));
        assert!(shown.chars().count() <= 6 + 2 * AROUND + 1);
    }
}
