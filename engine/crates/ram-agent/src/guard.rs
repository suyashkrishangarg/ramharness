//! Loop guards: a model that repeats itself costs time and tokens and never
//! finishes. Both guards were added after a live run on a 2B local model
//! (2026-12-16): one reply streamed the same 34-byte line for minutes, and
//! one turn sent the same failing shell command 35 times.
//!
//! - [`repetition_start`] spots a reply whose tail is the same text over and
//!   over, so the client can stop the stream.
//! - [`RepeatGuard`] counts how often each failing tool call recurs while
//!   nothing succeeds: it adds a note to the result at
//!   [`RepeatGuard::WARN_AT`] and ends the turn at [`RepeatGuard::STOP_AT`].
//!   Counting per call, not only back to back, also catches a model that
//!   alternates between two failing commands (seen live the same day).
//!   It also catches a call that keeps succeeding with the same result: a
//!   35B model read one file 31 times in a row until its steps ran out
//!   (2026-12-22). The repeat gets a pointer to the output instead of a copy.
//! - [`TestGuard`] remembers a test run that failed after a change. A 120B
//!   model called such a failure "pre-existing" without looking, another time
//!   it saw the test pass without its change and forgot (2026-12-23): a turn
//!   that ends so, or without any test run, is asked about it once.

use std::collections::BTreeSet;
use std::collections::HashMap;
use std::collections::HashSet;
use std::path::Path;

/// The shortest periodic tail treated as a loop, in bytes.
const MIN_LOOP_BYTES: usize = 2000;
/// The fewest repeats of the period treated as a loop.
const MIN_REPEATS: usize = 10;
/// The longest period looked for, in bytes.
const MAX_PERIOD: usize = 400;

/// The text appended when a reply is cut because it was repeating itself.
pub const REPETITION_MARK: &str =
    "\n[ramharness stopped this reply: it kept repeating the same text]";

/// If `text` ends in a run of one period repeated at least ten times over at
/// least 2000 bytes, the byte offset where the run starts (after its first
/// period, on a char boundary). Ordinary prose and code do not repeat
/// exactly that long; a degenerate model does.
pub fn repetition_start(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let len = bytes.len();
    if len < MIN_LOOP_BYTES {
        return None;
    }
    for period in 1..=MAX_PERIOD.min(len / MIN_REPEATS) {
        let need = (period * MIN_REPEATS).max(MIN_LOOP_BYTES);
        if need > len {
            continue;
        }
        let periodic = (len - need + period..len).all(|i| bytes[i] == bytes[i - period]);
        if !periodic {
            continue;
        }
        // Walk back to where the run begins, then keep one period of it.
        let mut start = len - need;
        while start > 0 && bytes[start - 1] == bytes[start - 1 + period] {
            start -= 1;
        }
        let mut cut = start + period;
        while cut < len && !text.is_char_boundary(cut) {
            cut += 1;
        }
        return Some(cut);
    }
    None
}

/// Whether a thought goes round: 27 of its last 30 sentences were each said
/// four times. Seen live (2026-12-23): 60,000 tokens of "I'll make the tool
/// calls now", in a changing order, so no period repeats. Among 1,085
/// recorded thoughts it finds that one and its sequel and no other. Code is
/// left out: a draft is written again for good reasons.
pub fn restates(thought: &str) -> bool {
    const LAST: usize = 30;
    const SAID: usize = 27;
    const TIMES: u32 = 4;
    let mut code = false;
    let mut said: HashMap<&str, u32> = HashMap::new();
    let mut lines = Vec::new();
    for raw in thought.lines() {
        let line = raw.trim();
        if line.starts_with("```") {
            code = !code;
        } else if !code && !raw.starts_with("    ") && line.chars().count() >= 30 {
            *said.entry(line).or_default() += 1;
            lines.push(line);
        }
    }
    let last = &lines[lines.len().saturating_sub(LAST)..];
    last.iter().filter(|line| said[**line] >= TIMES).count() >= SAID
}

/// Counts each failing tool call while no call succeeds.
#[derive(Debug, Default)]
pub struct RepeatGuard {
    failures: HashMap<(String, String), u32>,
    worst: Option<(String, u32)>,
    /// Policy denials this turn, since the last change to a file. Other
    /// successes do not reset them: a 2B model alternated a successful read
    /// with a denied edit (2026-12-16).
    denials: u32,
    last_denied: Option<String>,
    /// How many commands ended in each error, since the last change to a file.
    errors: HashMap<String, u32>,
    /// The last result of each succeeding call.
    results: HashMap<(String, String), Seen>,
    /// The tool calls whose output the model still sees in full.
    visible: HashSet<String>,
    /// What earlier searches of one place did not find.
    absent: HashMap<String, HashSet<String>>,
    /// The lines earlier searches found, and the call that showed each.
    found: HashMap<String, String>,
    /// Searches in a row that showed nothing new.
    idle: u32,
    /// The look that came back the same most recently, and how often.
    looked: Option<(String, u32)>,
    /// How often the model was asked to stop and think this turn.
    steered: u32,
    /// Calls in a row with no edit among them.
    unedited: u32,
    /// Whether any file was changed.
    edited: bool,
    /// How often the model was asked where all those calls lead.
    asked_why: u32,
}

/// What to tell a model that goes round in a circle.
#[derive(Debug, PartialEq, Eq)]
pub enum Steer {
    /// Its next reply is a thought; the turn goes on after it.
    Think(String),
    /// Its next reply may be the last. A 30B model that had finished checked
    /// its diff 50 times, 3.5 million tokens: each time it answered "the fix
    /// is complete" it was told to go and do that (2026-12-23).
    Finish(String),
}

/// A call's result, and how often it came back the same.
#[derive(Debug)]
struct Seen {
    /// The call whose output holds it.
    call_id: String,
    output: String,
    count: u32,
}

impl RepeatGuard {
    /// Failures of one call before its result carries a note.
    pub const WARN_AT: u32 = 3;
    /// Failures of one call that end the turn.
    pub const STOP_AT: u32 = 5;

    /// Tools whose success is bookkeeping, not progress: a 2B model
    /// alternated a failing `edit` with a no-op `forget` 18 times, and each
    /// "success" cleared the counts (Harness Lab evolve run, 2026-12-16).
    pub const NOT_PROGRESS: &[&str] = &["forget", "job_output", "todo_write"];

    /// Records one call's outcome and returns a note to append to its result,
    /// if any. A success clears every count, unless the tool is bookkeeping.
    /// The same failing edit keeps its count until a file changes: looking
    /// at the file again does not make it fit.
    pub fn observe(&mut self, tool: &str, arguments: &str, failed: bool) -> Option<String> {
        if Self::CHANGES.contains(&tool) && !failed {
            self.unedited = 0;
            self.edited = true;
        } else if !Self::NOT_PROGRESS.contains(&tool) {
            self.unedited += 1;
        }
        if !failed && Self::NOT_PROGRESS.contains(&tool) {
            return None;
        }
        let checked = (!failed
            && self.edited
            && self.unedited > 0
            && self.unedited.is_multiple_of(Self::CHECKS))
        .then(|| {
            format!(
                "\n[meter] {} calls since your last edit. If what was asked is done and checked, reply now. If not, do only what is still missing.",
                self.unedited
            )
        });
        if !failed {
            if Self::CHANGES.contains(&tool) {
                self.errors.clear();
                self.failures.clear();
                self.worst = None;
                self.denials = 0;
            } else {
                let lasts = |tool: &str| Self::CHANGES.contains(&tool);
                self.failures.retain(|(tool, _), _| lasts(tool));
                self.worst = self.worst.take().filter(|(tool, _)| lasts(tool));
            }
            return checked;
        }
        let count = self
            .failures
            .entry((tool.to_string(), normalize(arguments)))
            .or_insert(0);
        *count += 1;
        let count = *count;
        if self.worst.as_ref().is_none_or(|(_, worst)| count > *worst) {
            self.worst = Some((tool.to_string(), count));
        }
        (count >= Self::WARN_AT).then(|| {
            format!(
                "\n[ramharness] This `{tool}` call has now failed {count} times. Do not send it again: read the error above and change the command or the approach."
            )
        })
    }

    /// Records the output of a failed command, and says so when different
    /// commands keep ending in one error. A 30B model imported a name that
    /// does not exist eight times, each time in another script (2026-12-23):
    /// the same call never came twice.
    pub fn observe_error(&mut self, output: &str) -> Option<String> {
        let line = output
            .lines()
            .map(str::trim)
            .rfind(|line| !line.is_empty() && !line.starts_with('['))
            .filter(|line| !line.starts_with("exit="))?;
        let count = self.errors.entry(line.to_string()).or_insert(0);
        *count += 1;
        (*count >= Self::WARN_AT).then(|| {
            format!(
                "\n[ramharness] {count} commands have now ended in this same error. Writing the command another way will not change it: look up what the error names, or do without it."
            )
        })
    }

    /// Tools that only look: the same call with the same result cannot tell
    /// the model anything new.
    pub const LOOKS: &[&str] = &["read", "grep", "glob", "list_dir"];
    /// Identical looks that end the turn.
    pub const STOP_LOOKING_AT: u32 = 8;
    /// Identical runs of one command, with no new edit between them, that end
    /// the turn: a 35B model ran one checksum 102 times (2026-12-22).
    pub const STOP_RUNNING_AT: u32 = 25;
    /// Tools that change files.
    const CHANGES: &[&str] = &["edit", "write", "notebook_edit", "apply_patch"];
    /// Outputs shorter than this are cheaper to repeat than to point at.
    const SHORT: usize = 400;

    /// Sets the calls whose output is still in the conversation in full.
    pub fn set_visible(&mut self, call_ids: HashSet<String>) {
        self.visible = call_ids;
    }

    /// Records a succeeding call's output. When the same call gave the same
    /// output before and the model can still see it, returns the text to send
    /// in its place.
    pub fn observe_result(
        &mut self,
        tool: &str,
        arguments: &str,
        call_id: &str,
        output: &str,
    ) -> Option<String> {
        let key = (tool.to_string(), normalize(arguments));
        // A command's running time is not news.
        let output = &without_duration(output);
        if Self::CHANGES.contains(&tool) {
            self.absent.clear();
            self.found.clear();
        }
        let search = (tool == "grep").then(|| self.search_note(arguments, call_id, output));
        if let Some(note) = &search
            && output.starts_with("no matches for ")
        {
            return note.map(|note| format!("{output}\n{note}"));
        }
        let note = search.flatten();
        let news = note.map(|note| format!("{output}\n{note}"));
        let seen = match self.results.get_mut(&key) {
            Some(seen) if seen.output == *output => seen,
            _ => {
                // New text in a file makes every command worth running again.
                // The same edit once more does not.
                if Self::CHANGES.contains(&tool) {
                    self.results.retain(|(name, _), _| {
                        Self::LOOKS.contains(&name.as_str())
                            || Self::CHANGES.contains(&name.as_str())
                    });
                }
                self.results.insert(
                    key,
                    Seen {
                        call_id: call_id.to_string(),
                        output: output.to_string(),
                        count: 1,
                    },
                );
                return news;
            }
        };
        seen.count += 1;
        let count = seen.count;
        let visible = self.visible.contains(&seen.call_id);
        if !visible {
            seen.call_id = call_id.to_string();
        }
        // Any call can be part of a circle (write, run, search, again), but a
        // command may be waiting for something: it gets far more tries, until
        // the model was asked about it as often as it can be.
        if Self::LOOKS.contains(&tool) {
            self.looked = Some((tool.to_string(), count.max(self.idle)));
        } else if !Self::NOT_PROGRESS.contains(&tool) {
            let count = if count < Self::STOP_RUNNING_AT && self.steered < Self::STEERS {
                count.min(Self::STOP_LOOKING_AT - 1)
            } else {
                count
            };
            self.looked = Some((tool.to_string(), count));
        }
        if Self::CHANGES.contains(&tool) && !output.starts_with("unchanged: ") {
            return Some(format!(
                "{output}\n[ramharness] You made this same change before in this turn: you are going back and forth. Run something that shows which version is right, then keep that one."
            ));
        }
        if !visible || output.len() < Self::SHORT {
            return news;
        }
        let mut text = format!(
            "[ramharness] Exactly the same output as your earlier identical `{tool}` call. It is still in the conversation above, so it is not repeated here."
        );
        if count >= Self::WARN_AT {
            text.push_str(&format!(
                " You have now sent this call {count} times. Do not send it again: make the change you have in mind, or run something that tells you something new."
            ));
        }
        Some(text)
    }

    /// Records a search, and says so when it showed nothing new. A 35B model
    /// sent one list of names 12 times, each time in another order or with
    /// one more (2026-12-23): the same call never came twice.
    fn search_note(&mut self, arguments: &str, call: &str, output: &str) -> Option<&'static str> {
        let (known, note) = if output.starts_with("no matches for ") {
            (
                self.known_absent(arguments),
                "[ramharness] Your earlier searches here already showed that: nothing with these names is in it. Search a wider folder, or read the code that calls or imports it.",
            )
        } else {
            let mut known = true;
            // The first line counts the matches.
            for line in output.lines().skip(1) {
                known &= self
                    .found
                    .get(line)
                    .is_some_and(|earlier| self.visible.contains(earlier));
                self.found
                    .entry(line.to_string())
                    .and_modify(|earlier| {
                        if !self.visible.contains(earlier) {
                            *earlier = call.to_string();
                        }
                    })
                    .or_insert_with(|| call.to_string());
            }
            (
                known,
                "[ramharness] Nothing new: your earlier searches showed every line of this. Read one of these places, or try something else.",
            )
        };
        self.idle = if known { self.idle.max(1) + 1 } else { 1 };
        if !known {
            return None;
        }
        self.looked = Some(("grep".to_string(), self.idle));
        Some(note)
    }

    /// Whether earlier searches of the same place already ruled out all that
    /// this one, which found nothing, asks for.
    fn known_absent(&mut self, arguments: &str) -> bool {
        let Ok(mut place) = serde_json::from_str::<serde_json::Value>(arguments) else {
            return false;
        };
        let Some(serde_json::Value::String(pattern)) = place
            .as_object_mut()
            .and_then(|place| place.remove("pattern"))
        else {
            return false;
        };
        let plain = |text: &str| {
            text.chars()
                .all(|c| c.is_alphanumeric() || " _".contains(c))
        };
        // `a|b` asks for two things; a group is one.
        let whole = place["fixed_strings"] == true || pattern.contains(['(', '[', '\\']);
        let asked: Vec<&str> = match whole {
            true => vec![&pattern],
            false => pattern.split('|').collect(),
        };
        let absent = self.absent.entry(place.to_string()).or_default();
        // Without `Tuple` there is no `print_Tuple` either.
        let known = asked.iter().all(|asked| {
            absent.contains(*asked)
                || plain(asked)
                    && absent
                        .iter()
                        .any(|old| plain(old) && asked.contains(old.as_str()))
        });
        absent.extend(asked.iter().copied().map(String::from));
        known
    }

    /// Repeats of one call after which the model is asked to stop and think.
    pub const STEER_AT: u32 = 4;

    /// Calls in a row without an edit after which the model is asked where they
    /// lead. A 35B model whose fix did not work read 130 places, no two the
    /// same, until its steps ran out; a 30B model ran 70 small scripts against
    /// the wrong files. In 21 recorded runs, those that went straight never
    /// passed 29 such calls (2026-12-23).
    pub const WANDERS_AT: u32 = 30;

    /// Calls after an edit at which the result says how many there were. In 67
    /// recorded runs half of all input tokens came after the last edit, 23
    /// steps of them on average; of those that got this far without another
    /// edit, six in ten never made one (2026-12-24).
    pub const CHECKS: u32 = 8;

    /// The model gave its final reply and was asked something: what it did
    /// before says nothing about where it goes from here.
    pub fn replied(&mut self) {
        self.unedited = 0;
    }

    /// How often a turn is steered out of a circle before it is given up.
    pub const STEERS: u32 = 3;

    /// When the model goes round in a circle: what to tell it.
    /// More of the same context makes a loop more likely; words about what is
    /// known break it. The tools stay in the request: taking them out changes
    /// its first bytes, and the provider reads the whole conversation anew.
    pub fn circling(&mut self) -> Option<Steer> {
        self.circle().or_else(|| self.wandering())
    }

    fn wandering(&mut self) -> Option<Steer> {
        if self.unedited < Self::WANDERS_AT || self.asked_why >= Self::STEERS {
            return None;
        }
        self.asked_why += 1;
        let calls = std::mem::take(&mut self.unedited);
        if self.edited {
            return Some(Steer::Finish(format!(
                "[harness] That was {calls} calls since your last edit. If the work is done, reply now with the result and make no tool call; that ends the task. If something is missing, name it and make the call or the edit that settles it."
            )));
        }
        Some(Steer::Think(format!(
            "[harness] That was {calls} calls in a row without an edit. Make no tool call in this step. Answer in a few sentences: what do you know now about the task, what is still unknown, and what would settle it: something you have not run yet, a place you have not looked at, or the change itself? If the task needs no edit, say what is left to do."
        )))
    }

    fn circle(&mut self) -> Option<Steer> {
        if self.steered >= Self::STEERS {
            return None;
        }
        let over = |last: &Option<(String, u32)>| {
            last.clone().filter(|(_, count)| *count >= Self::STEER_AT)
        };
        let checks = self.edited && self.worst.as_ref().is_none_or(|(_, n)| *n < Self::STEER_AT);
        let (tool, count, outcome) = if let Some((tool, count)) = over(&self.worst) {
            (tool, count, "it failed each time")
        } else if let Some((tool, count)) = over(&self.looked) {
            (tool, count, "the answer was the same each time")
        } else {
            return None;
        };
        self.steered += 1;
        // It gets a few more tries, not a full new round.
        for failures in self.failures.values_mut() {
            *failures = (*failures).min(2);
        }
        for seen in self.results.values_mut() {
            seen.count = seen.count.min(2);
        }
        self.idle = self.idle.min(2);
        self.worst = None;
        self.looked = None;
        if checks && !Self::LOOKS.contains(&tool.as_str()) {
            return Some(Steer::Finish(format!(
                "[harness] The same `{tool}` call {count} times, and the answer was the same each time: it has nothing more to tell you. If the work is done, reply now with the result and make no tool call; that ends the task. If something is missing, make a different call."
            )));
        }
        Some(Steer::Think(format!(
            "[harness] You are going in a circle: the same `{tool}` call {count} times, and {outcome}. Make no tool call in this step. Answer in a few sentences: what do you know now about the task, which file and lines have to change, and what exactly will you do next? If something is missing, name a different way to find it."
        )))
    }

    /// Records a call the permission policy refused and returns a note for
    /// its result once refusals pile up.
    pub fn observe_denial(&mut self, tool: &str) -> Option<String> {
        self.denials += 1;
        self.last_denied = Some(tool.to_string());
        (self.denials >= Self::WARN_AT).then(|| {
            format!(
                "\n[ramharness] {} calls were refused by the permission policy in this turn. Stop trying to change things the policy blocks: finish with what is allowed, or reply to the user and say what you need.",
                self.denials
            )
        })
    }

    /// Why the turn should end, once it should.
    pub fn stopped(&self) -> Option<String> {
        if let Some((tool, count)) = self
            .worst
            .as_ref()
            .filter(|(_, count)| *count >= Self::STOP_AT)
        {
            return Some(format!(
                "Stopped: the model sent the same failing `{tool}` call {count} times. The last error is in the tool output above; rephrase the task or try a stronger model."
            ));
        }
        if let Some((tool, count)) = self
            .looked
            .as_ref()
            .filter(|(_, count)| *count >= Self::STOP_LOOKING_AT)
        {
            return Some(format!(
                "Stopped: the model sent the same `{tool}` call {count} times and got the same answer each time. Say how to go on, or try a stronger model."
            ));
        }
        (self.denials >= Self::STOP_AT).then(|| {
            format!(
                "Stopped: the permission policy refused {} calls in this turn (last: `{}`). Rerun with a broader --permission-mode, or approve the calls when asked.",
                self.denials,
                self.last_denied.as_deref().unwrap_or("?")
            )
        })
    }
}

/// The newest test run that failed, until one passes.
#[derive(Debug, Default)]
pub struct TestGuard {
    failing: Option<String>,
    /// The failing run passed without the change: the change is to blame.
    ours: bool,
    /// The change is set aside with `git stash` right now.
    stashed: bool,
    /// Whether any tests ran at all.
    ran: bool,
    asked: bool,
    /// The project's own way to run its tests was named already.
    told: bool,
    /// How to tell old failures from new ones was said already.
    compared: bool,
    /// That the tests pass was said already for the change as it is.
    settled: bool,
}

impl TestGuard {
    /// Records one finished shell command, and returns a note for its result
    /// when it looks like a test run and was none. `way` says how the project
    /// runs its tests, when its files do.
    pub fn observe(
        &mut self,
        command: &str,
        output: &str,
        failed: bool,
        way: impl FnOnce() -> Option<String>,
    ) -> Option<String> {
        // Whether the command's tests ran without the change.
        let mut without = None;
        for part in parts(command) {
            if part.contains("git stash") {
                let does = |words: &[&str]| words.iter().any(|word| part.contains(word));
                if !does(&["list", "show"]) {
                    self.stashed = !does(&["pop", "apply", "drop"]);
                }
            } else if part.contains("git worktree") {
                // The project as it was, in another folder: the model looked.
                self.failing = None;
                return None;
            } else if runs_tests(part) {
                without = Some(self.stashed);
            }
        }
        let without = without?;
        // Nothing ran: that says nothing about the change. Models went looking
        // for a way they had been told at the start (2026-12-25).
        let missing = runner_missing(output);
        if (missing || failed && did_not_start(output))
            && !self.told
            && let Some(way) = way().filter(|way| !uses(command, way))
        {
            self.told = true;
            return Some(format!(
                "\n[ramharness] This ran no test. {way} It takes its own options, not those of the runner you tried."
            ));
        }
        if missing {
            return Some(
                "\n[ramharness] The program that should run the tests is not here, so no test ran. Trying it again changes nothing. The project may bring its own way to run them: look once for a script, a config or a line in its README. If there is none, call the tests that cover the change from a short script."
                    .to_string(),
            );
        }
        if none_matched(output) {
            return Some(
                "\n[ramharness] By this output no test ran: nothing matched what you named. Run the whole test file, or name tests the way this runner expects."
                    .to_string(),
            );
        }
        if !failed && only_loaded(command, output) {
            return Some(
                "\n[ramharness] This printed nothing: a test file that is only loaded runs none of its tests. Run them the way the project does, and look for the number that passed."
                    .to_string(),
            );
        }
        // A script the model wrote stumbled before any test did.
        if failed && !reports_failures(output) && own_script_broke(output) {
            return None;
        }
        self.ran = true;
        let failed = failed || reports_failures(output);
        if without {
            // It failed before the change too, or only since.
            self.ours = !failed;
            if failed {
                self.failing = None;
            }
        } else {
            self.ours = false;
            self.failing = failed.then(|| command.trim().chars().take(160).collect());
        }
        None
    }

    /// A note for the first test run that fails among others that pass, after
    /// a file was changed. Of 46 recorded runs 19 set the change aside to see
    /// what had failed before, a median of four calls later (2026-12-25).
    pub fn older_failures(&mut self, output: &str) -> Option<&'static str> {
        let others = counted(output).iter().any(|(count, word)| {
            *count > 2 && ["passed", "passing", "tests"].contains(&word.as_str())
        });
        if self.compared || self.stashed || self.failing.is_none() || !others {
            return None;
        }
        self.compared = true;
        Some(
            "\n[ramharness] Some of these may have failed before your change. If they do not look like yours, find out in one command: `git stash`, the same tests, `git stash pop`. Only what your change broke is yours to fix.",
        )
    }

    /// A file was changed: what passed before says nothing about it.
    pub fn edited(&mut self) {
        self.settled = false;
    }

    /// A note for the first tests that ran and passed with the change as it is.
    /// In 56 recorded runs 26% of all tokens came after that point, most of
    /// them for more test runs, one by one; 6 runs changed the code once more
    /// (2026-12-25).
    pub fn passed(&mut self, command: &str, output: &str) -> Option<&'static str> {
        let ran = counted(output).iter().any(|(count, word)| {
            *count > 0 && ["passed", "passing", "test", "tests"].contains(&word.as_str())
        });
        let tests = parts(command).any(runs_tests);
        if self.settled || self.stashed || self.failing.is_some() || !tests || !ran {
            return None;
        }
        self.settled = true;
        Some(
            "\n[ramharness] These tests pass with your change in. If they cover it and the reported case works, reply now. If more has to be checked, check all of it in one command.",
        )
    }

    /// What to ask, once a turn, before it ends: about a failure that is the
    /// last word on the tests, or about tests nobody ran. `changed` are the
    /// files changed in this turn, `created` those of them that are new,
    /// `root` is the workspace.
    pub fn unanswered(
        &mut self,
        changed: &BTreeSet<String>,
        created: &BTreeSet<String>,
        root: &Path,
    ) -> Option<String> {
        // A script written to try something and deleted since is no change.
        let changed: Vec<&String> = (changed.iter())
            .filter(|file| root.join(file).exists())
            .collect();
        if self.asked || changed.is_empty() {
            return None;
        }
        let ask = match self.failing.take() {
            Some(command) if self.ours => format!(
                "The last test run with your change failed, and passed without it, so your change broke something:\n{command}\nFix that and run it again."
            ),
            Some(command) => format!(
                "The last test run failed, and none has passed since:\n{command}\nIf you have not seen the same failure without your change, look now: set the change aside for a moment (for example with `git stash`, then `git stash pop`) and run the test again. A failure your change causes is yours to fix. If it was there before, say so."
            ),
            None if !self.ran => {
                // The tests that are there cannot cover a file that was not.
                let file = (changed.iter())
                    .find(|file| !created.contains(**file) && has_tests(root, file))?;
                format!(
                    "You changed {file} and ran none of the project's tests. Run those that cover the change, the way the project runs them, and fix what it broke."
                )
            }
            None => return None,
        };
        self.asked = true;
        Some(format!(
            "[harness] {ask} Then give your whole reply again, to the user, who does not see this note."
        ))
    }
}

/// Files that are not code: no test covers them.
const NOT_CODE: &[&str] = &[
    "adoc", "css", "csv", "gif", "html", "jpg", "json", "lock", "md", "mdx", "pdf", "png", "rst",
    "svg", "toml", "txt", "xml", "yaml", "yml",
];

/// Whether `file` is code with tests in a folder above it, by their names.
fn has_tests(root: &Path, file: &str) -> bool {
    let path = root.join(file);
    let kind = path.extension().and_then(|kind| kind.to_str());
    if kind.is_none_or(|kind| NOT_CODE.contains(&kind.to_ascii_lowercase().as_str())) {
        return false;
    }
    path.ancestors()
        .skip(1)
        .take_while(|folder| folder.starts_with(root))
        .filter_map(|folder| std::fs::read_dir(folder).ok())
        .flat_map(|entries| entries.flatten().take(2_000))
        .any(|entry| {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            let stem = name.split('.').next().unwrap_or_default();
            ["test", "tests", "__tests__", "spec"].contains(&stem)
                || stem.starts_with("test_")
                || stem.ends_with("_test")
                || name.contains(".test.")
                || name.contains(".spec.")
        })
}

/// The commands in `command`, and the lines of a script in it.
fn parts(command: &str) -> impl Iterator<Item = &str> {
    command
        .split(['\n', ';', '|', '&'])
        .map(str::trim_start)
        .filter(|part| !part.is_empty())
}

/// Programs that only look at files, also when those are tests.
const LOOKING: &[&str] = &[
    "cat",
    "cd",
    "dir",
    "find",
    "findstr",
    "gc",
    "get-childitem",
    "get-content",
    "git",
    "grep",
    "head",
    "ls",
    "rg",
    "sed",
    "select-string",
    "tail",
    "type",
];

/// Whether one command, or one line of a script in it, runs tests.
fn runs_tests(part: &str) -> bool {
    let words = part.split(|c: char| c.is_whitespace() || c == '(');
    let program = words.clone().next().unwrap_or_default();
    // What a script says about tests is not a run of them.
    !["#", "//", "print", "assert", "echo", "write-host"]
        .iter()
        .any(|talk| part.to_ascii_lowercase().starts_with(talk))
        && !LOOKING.contains(&program.to_ascii_lowercase().as_str())
        && names_tests(part)
}

/// Runners whose name holds `test` further in.
const RUNNERS: &[&str] = &[
    "autotest", "ctest", "doctest", "nextest", "nosetest", "pytest", "runtest", "unittest",
    "vitest",
];

/// Whether `part` names tests: `test_x`, `runTests`, `pytest`. A word that only
/// ends that way, such as `latest` or `-shortest`, does not count.
fn names_tests(part: &str) -> bool {
    // PowerShell's own word for "is there such a file".
    part.split(|c: char| c.is_whitespace() || c == '(')
        .filter(|word| !word.eq_ignore_ascii_case("Test-Path"))
        .flat_map(|word| word.split(|c: char| !c.is_ascii_alphanumeric()))
        .any(|word| {
            let lower = word.to_ascii_lowercase();
            lower.starts_with("test")
                || word.contains("Test")
                || RUNNERS.iter().any(|runner| lower.starts_with(runner))
        })
}

/// Whether `command` named a test file and nothing came out. A 120B model
/// took that for a pass, and so did [`TestGuard`] (2026-12-23).
fn only_loaded(command: &str, output: &str) -> bool {
    let quiet = output
        .strip_prefix("exit=0 ")
        .and_then(|rest| rest.split_once('\n'))
        .is_some_and(|(_, printed)| printed.trim().is_empty());
    // A call such as `test_x()` is a test run; `> file` keeps the output.
    quiet
        && !command.contains('(')
        && !command.replace("2>&1", "").contains('>')
        && command
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|word| ["test", "tests", "spec"].contains(&word.to_ascii_lowercase().as_str()))
}

/// A note for a command that failed because Python did not find a package that
/// is in the workspace itself: it looks next to the script it runs, not in the
/// folder it was started in. Models took five to eight calls to find that out.
pub fn own_package(output: &str, root: &Path) -> Option<String> {
    let (_, after) = output.rsplit_once("No module named ")?;
    let name: String = after
        .trim_start_matches(['\'', '"'])
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect();
    if name.is_empty() {
        return None;
    }
    let dir = [".", "src", "lib"].into_iter().find(|dir| {
        let dir = root.join(dir);
        dir.join(&name).join("__init__.py").is_file() || dir.join(format!("{name}.py")).is_file()
    })?;
    Some(format!(
        "\n[ramharness] `{name}` is part of this workspace, but Python looks for it next to the script it runs. From the workspace root, start the command with `PYTHONPATH={dir} `."
    ))
}

/// Whether the program that runs the tests is not there. A module the code
/// itself cannot import comes with a traceback.
fn runner_missing(output: &str) -> bool {
    let output = output.to_ascii_lowercase();
    !output.contains("traceback (most recent call last)")
        && [
            "no module named ",
            "command not found",
            "is not recognized as ",
            "missing script:",
        ]
        .iter()
        .any(|words| output.contains(words))
}

/// Whether a test command ended before any test did, for want of a file or a
/// module: it was started in the wrong place or the wrong way.
fn did_not_start(output: &str) -> bool {
    !own_script_broke(output)
        && !counts_tests(output)
        && [
            "No module named ",
            "can't open file ",
            "Cannot find module ",
        ]
        .iter()
        .any(|words| output.contains(words))
}

/// Whether `command` already runs one of the programs `way` names in backticks.
fn uses(command: &str, way: &str) -> bool {
    let command = command.replace('\\', "/");
    way.split('`')
        .skip(1)
        .step_by(2)
        .filter_map(|run| run.split(' ').rfind(|word| !word.starts_with('-')))
        .any(|program| command.contains(program))
}

/// Pairs of a number and the word after it, as in "3 passed" and "Ran 3 tests".
fn counted(output: &str) -> Vec<(u32, String)> {
    // Next to each other but for spaces: a seed at the end of one line and
    // "tests finished" further on are no count.
    let words: Vec<&str> = output
        .split_whitespace()
        .map(|word| word.trim_matches(|c: char| c.is_ascii_punctuation()))
        .collect();
    words
        .windows(2)
        .filter_map(|pair| Some((pair[0].parse().ok()?, pair[1].to_ascii_lowercase())))
        .filter(|(_, word)| COUNTED.contains(&word.as_str()))
        .collect()
}

/// What runners count when a test ran.
const COUNTED: &[&str] = &[
    "error",
    "errors",
    "exceptions",
    "failed",
    "failing",
    "failures",
    "passed",
    "passing",
    "skipped",
    "test",
    "tests",
];

fn counts_tests(output: &str) -> bool {
    counted(output).iter().any(|(count, _)| *count > 0)
}

/// Whether the runner started and counted none. `0 failed` alone says nothing.
fn none_matched(output: &str) -> bool {
    let lower = output.to_ascii_lowercase();
    let none = counted(output).iter().any(|(count, word)| {
        *count == 0 && ["passed", "passing", "test", "tests"].contains(&word.as_str())
    });
    let said = [
        "no tests ran",
        "no tests found",
        "no tests to run",
        "collected 0 items",
    ]
    .iter()
    .any(|words| lower.contains(words));
    (none || said) && !counts_tests(output) && !reports_failures(output)
}

/// Whether a script given on the command line ended in an error of its own.
fn own_script_broke(output: &str) -> bool {
    ["File \"<string>\"", "File \"<stdin>\"", "[eval]:"]
        .iter()
        .any(|place| output.contains(place))
}

/// Whether a test runner's summary counts failures. The exit code is lost
/// when a command ends in `| tail`.
fn reports_failures(output: &str) -> bool {
    let words: Vec<&str> = output
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    words.windows(2).enumerate().any(|(at, pair)| {
        let counts = |word: &str| word.parse::<u32>().is_ok_and(|count| count > 0);
        let fails = |word: &str| {
            ["failed", "failing", "failures"].contains(&word.to_ascii_lowercase().as_str())
        };
        // "2 failed", and unittest's "FAILED (failures=2)".
        // A failure a project expects is a pass: "OK (expected failures=2)".
        let expected = at > 0 && words[at - 1].eq_ignore_ascii_case("expected");
        counts(pair[0]) && fails(pair[1]) || pair[0] == "failures" && counts(pair[1]) && !expected
    })
}

/// `output` without the `duration=123ms` of a command's first line.
fn without_duration(output: &str) -> String {
    let (first, rest) = output.split_once('\n').unwrap_or((output, ""));
    if !first.starts_with("exit=") {
        return output.to_string();
    }
    let first: Vec<&str> = first
        .split(' ')
        .filter(|word| !word.starts_with("duration="))
        .collect();
    format!("{}\n{rest}", first.join(" "))
}

/// Arguments compared as JSON when they parse, so key order and spacing do
/// not hide a repeat.
fn normalize(arguments: &str) -> String {
    serde_json::from_str::<serde_json::Value>(arguments)
        .map(|value| value.to_string())
        .unwrap_or_else(|_| arguments.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn different_commands_with_one_error_are_told_so() {
        let mut guard = RepeatGuard::default();
        let missing = "exit=1 duration=9ms\nstderr:\nImportError: cannot import name 'a' from 'b'\n\n[cwd] /x";
        assert!(guard.observe_error(missing).is_none());
        assert!(guard.observe_error(missing).is_none());
        assert!(guard.observe_error("exit=1\nNameError: x").is_none());
        let note = guard
            .observe_error(missing)
            .expect("the third is one too many");
        assert!(note.contains("3 commands"), "{note}");
        // A command that says nothing is no pattern.
        for _ in 0..4 {
            assert!(guard.observe_error("exit=1 duration=9ms\n").is_none());
        }
        // A change to a file may fix it.
        guard.observe("edit", "{}", false);
        assert!(guard.observe_error(missing).is_none());
    }

    #[test]
    fn a_failed_test_run_is_asked_about_once_unless_one_passed_or_the_model_looked() {
        let root = tempfile::tempdir().expect("folder");
        std::fs::write(root.path().join("a.py"), "").expect("file");
        let failing = |steps: &[(&str, &str, bool)]| {
            let mut guard = TestGuard::default();
            for (command, output, failed) in steps {
                guard.observe(command, output, *failed, || None);
            }
            let changed = BTreeSet::from(["a.py".to_string()]);
            let first = guard.unanswered(&changed, &BTreeSet::new(), root.path());
            assert_eq!(
                guard.unanswered(&changed, &BTreeSet::new(), root.path()),
                None
            );
            first
        };
        let failing_with = |steps: &[(&str, &str, bool)], words: &str| {
            assert!(
                failing(steps).is_some_and(|ask| ask.contains(words)),
                "{steps:?}"
            );
        };
        // It fails with the change and not without: said so, in one command
        // or in three, until it passes.
        let one = ("git stash; pytest; git stash pop", "3 passed", false);
        failing_with(&[("pytest", "", true), one], "passed without it");
        failing_with(
            &[
                ("pytest", "", true),
                ("git stash", "", false),
                ("pytest", "", false),
                ("git stash pop", "", false),
                (
                    "python -c \"\n# the test case\nf()\nprint('tests ok')\"",
                    "",
                    false,
                ),
            ],
            "passed without it",
        );
        let failing = |steps: &[(&str, &str, bool)]| failing(steps).is_some();
        assert!(!failing(&[
            ("pytest", "", true),
            one,
            ("pytest", "", false)
        ]));
        assert!(failing(&[("cargo test", "", true)]));
        assert!(failing(&[(
            "npm test | tail -5",
            "Tests: 1 failed, 81 passed",
            false
        )]));
        assert!(failing(&[
            ("python -m unittest", "FAILED (failures=2)", false),
            ("ls tests", "", false)
        ]));
        assert!(!failing(&[
            ("cargo test", "", true),
            ("cargo test", "0 failed", false)
        ]));
        assert!(!failing(&[
            ("pytest", "", true),
            ("git stash && pytest; git stash pop", "1 failed", true)
        ]));
        assert!(!failing(&[
            ("grep -rn x tests/", "", true),
            ("cargo build", "", true)
        ]));
    }

    #[test]
    fn a_package_of_the_workspace_that_python_misses_is_pointed_out() {
        let dir = tempfile::tempdir().expect("tempdir");
        for package in ["app", "src/web"] {
            std::fs::create_dir_all(dir.path().join(package)).expect("mkdir");
            std::fs::write(dir.path().join(package).join("__init__.py"), "").expect("write");
        }
        let note = |name: &str| {
            own_package(
                &format!("ModuleNotFoundError: No module named '{name}'"),
                dir.path(),
            )
        };
        assert!(note("app").is_some_and(|text| text.contains("`PYTHONPATH=. `")));
        assert!(note("app.models").is_some_and(|text| text.contains("`app` is part")));
        assert!(note("web").is_some_and(|text| text.contains("`PYTHONPATH=src `")));
        assert_eq!(note("numpy"), None);
        assert_eq!(own_package("all fine", dir.path()), None);
    }

    #[test]
    fn a_missing_test_runner_is_not_a_failed_test() {
        let root = tempfile::tempdir().expect("folder");
        std::fs::create_dir_all(root.path().join("tests")).expect("folder");
        std::fs::write(root.path().join("a.py"), "").expect("file");
        let ask = |output: &str| {
            let mut guard = TestGuard::default();
            let note = guard.observe("python -m pytest tests", output, true, || None);
            assert_eq!(note.is_some(), output.starts_with("python.exe"));
            guard
                .unanswered(
                    &BTreeSet::from(["a.py".to_string()]),
                    &BTreeSet::new(),
                    root.path(),
                )
                .expect("asked")
        };
        let missing = ask("python.exe: No module named pytest");
        assert!(missing.contains("ran none of the project's tests"));
        let broken = ask("Traceback (most recent call last):\nNo module named 'b'");
        assert!(broken.contains("The last test run failed"));
    }

    #[test]
    fn an_expected_failure_is_a_pass() {
        assert!(!reports_failures(
            "Ran 9 tests\n\nOK (skipped=1, expected failures=2)"
        ));
        assert!(reports_failures("FAILED (failures=1, expected failures=2)"));
        assert!(reports_failures("FAILED (failures=3)"));
        assert!(reports_failures("== 2 failed, 5 passed in 1s =="));
    }

    #[test]
    fn a_script_that_stumbles_is_not_a_failed_test() {
        let mut guard = TestGuard::default();
        let script = "python -c \"from tests.a import T\nunittest.main()\"";
        let broke = "exit=1\nTraceback (most recent call last):\n  File \"<string>\", line 1, in <module>\nImportError: no T";
        guard.observe(script, broke, true, || None);
        assert!(guard.failing.is_none() && !guard.ran);
        guard.observe(
            script,
            "exit=1\n  File \"<string>\"\nFAILED (failures=1)",
            true,
            || None,
        );
        assert!(guard.failing.is_some());
    }

    #[test]
    fn a_test_file_that_is_only_loaded_is_no_test_run() {
        let root = tempfile::tempdir().expect("folder");
        std::fs::create_dir_all(root.path().join("tests")).expect("folder");
        std::fs::write(root.path().join("a.py"), "").expect("file");
        let run = |command: &str, output: &str| {
            let mut guard = TestGuard::default();
            let note = guard.observe(command, output, false, || None);
            let asked = guard.unanswered(
                &BTreeSet::from(["a.py".to_string()]),
                &BTreeSet::new(),
                root.path(),
            );
            (note.is_some(), asked.is_some())
        };
        let silent = "exit=0 duration=9ms backend=x\n";
        assert_eq!(
            run("python tests/test_a.py 2>&1 | tail -3", silent),
            (true, true)
        );
        assert_eq!(
            run("pytest tests", &format!("{silent}3 passed")),
            (false, false)
        );
        assert_eq!(
            run("python -c 'from tests.test_a import f; f()'", silent),
            (false, false)
        );
        assert_eq!(run("pytest tests > out.txt", silent), (false, false));
    }

    #[test]
    fn searches_for_names_already_ruled_out_are_a_circle() {
        let mut guard = RepeatGuard::default();
        let search = |guard: &mut RepeatGuard, pattern: &str| {
            let arguments = serde_json::json!({"path": "a.py", "pattern": pattern}).to_string();
            guard.observe_result("grep", &arguments, "c", "no matches for `x` under a.py")
        };
        assert_eq!(search(&mut guard, "Tuple|_print_list"), None);
        assert_eq!(search(&mut guard, "Tuple|other"), None);
        for pattern in ["print_Tuple", "_print_list|Tuple"] {
            let note = search(&mut guard, pattern).expect("known");
            assert!(note.starts_with("no matches for"), "{note}");
            assert_eq!(guard.circling(), None);
        }
        assert!(search(&mut guard, "other|def Tuple").is_some());
        assert!(guard.circling().is_some());
        // Lines it has seen, asked for in other words, are no news either.
        let mut guard = RepeatGuard::default();
        guard.set_visible(HashSet::from(["c".to_string()]));
        let mut find = |pattern: &str, lines: &str| {
            let arguments = serde_json::json!({ "pattern": pattern }).to_string();
            guard.observe_result("grep", &arguments, "c", &format!("n match(es)\n{lines}"))
        };
        assert_eq!(find("a|b", "f:1:a\nf:2:b\n"), None);
        let note = find("b", "f:2:b\n").expect("a note");
        assert!(
            note.contains("f:2:b\n") && note.contains("Nothing new"),
            "{note}"
        );
        assert_eq!(find("b|c", "f:2:b\nf:3:c\n"), None);
        for pattern in ["c", "c|b", "a"] {
            assert!(find(pattern, "f:3:c\n").is_some());
        }
        assert!(guard.circling().is_some());
        // A new name, or a changed file, is a new question.
        let mut guard = RepeatGuard::default();
        assert_eq!(search(&mut guard, "list"), None);
        guard.observe_result("edit", "{}", "e", "edited");
        assert_eq!(search(&mut guard, "Tuple"), None);
    }

    #[test]
    fn tests_nobody_ran_are_asked_about_when_the_project_has_some() {
        let root = tempfile::tempdir().expect("folder");
        for folder in ["app/tests", "site"] {
            std::fs::create_dir_all(root.path().join(folder)).expect("folder");
        }
        for file in ["app/core/a.py", "app/README.md", "site/a.js"] {
            let path = root.path().join(file);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("folder");
            std::fs::write(path, "").expect("file");
        }
        let ask = |file: &str, command: &str| {
            let mut guard = TestGuard::default();
            guard.observe(command, "", false, || None);
            guard.unanswered(
                &BTreeSet::from([file.to_string()]),
                &BTreeSet::new(),
                root.path(),
            )
        };
        let asked = ask("app/core/a.py", "python -c 'f()'").expect("asked");
        assert!(asked.contains("You changed app/core/a.py"), "{asked}");
        assert_eq!(ask("app/core/a.py", "pytest app"), None);
        assert_eq!(ask("app/README.md", "ls"), None);
        assert_eq!(ask("site/a.js", "ls"), None);
        // Written to try something, and gone again.
        assert_eq!(ask("app/core/probe.py", "ls"), None);
        // No test that is there covers a file that is new.
        let new = BTreeSet::from(["app/core/a.py".to_string()]);
        assert_eq!(
            TestGuard::default().unanswered(&new, &new, root.path()),
            None
        );
    }

    #[test]
    fn a_long_exact_loop_is_found_and_cut_after_one_period() {
        let head = "Here are the files:\n";
        let line = "filler line for context pressure ";
        let text = format!("{head}{}", line.repeat(80));
        let cut = repetition_start(&text).expect("loop found");
        assert_eq!(&text[..cut], format!("{head}{line}"));
    }

    #[test]
    fn a_thought_that_restates_itself_in_any_order_is_a_loop() {
        let say = |n: usize| format!("Sentence number {} of this long thought.\n", n % 7);
        // The step changes, so that no period repeats.
        let round: String = (0..60).map(|n| say(n * n + n / 5)).collect();
        assert!(restates(&round));
        assert!(!restates(&round[..round.len() / 5]));
        let news: String = (0..200)
            .map(|n| format!("Finding number {n} is about another file.\n"))
            .collect();
        assert!(!restates(&news));
        assert!(!restates(&format!("```\n{round}```\n")));
    }

    #[test]
    fn ordinary_text_and_short_repeats_are_left_alone() {
        let prose: String = (0..300)
            .map(|i| format!("line {i} of the report\n"))
            .collect();
        assert_eq!(repetition_start(&prose), None);
        // A 40-character rule repeated five times is not a loop.
        assert_eq!(repetition_start(&"-".repeat(40).repeat(5)), None);
    }

    #[test]
    fn the_cut_lands_on_a_char_boundary() {
        let text = format!("ok {}", "é—".repeat(1200));
        let cut = repetition_start(&text).expect("loop found");
        assert!(text.is_char_boundary(cut));
    }

    #[test]
    fn identical_failures_warn_at_three_and_stop_at_five() {
        let mut guard = RepeatGuard::default();
        assert!(
            guard
                .observe("pwsh", r#"{"command":"x && y"}"#, true)
                .is_none()
        );
        assert!(
            guard
                .observe("pwsh", r#"{ "command": "x && y" }"#, true)
                .is_none()
        );
        let note = guard.observe("pwsh", r#"{"command":"x && y"}"#, true);
        assert!(note.unwrap().contains("failed 3 times"));
        assert!(guard.stopped().is_none());
        guard.observe("pwsh", r#"{"command":"x && y"}"#, true);
        guard.observe("pwsh", r#"{"command":"x && y"}"#, true);
        assert!(
            guard
                .stopped()
                .is_some_and(|why| why.contains("`pwsh` call 5 times"))
        );
    }

    #[test]
    fn the_same_successful_look_points_back_and_finally_stops() {
        let mut guard = RepeatGuard::default();
        let args = "{\"path\":\"a.py\"}";
        let text = "x = 1\n".repeat(200);
        assert_eq!(guard.observe_result("read", args, "c1", &text), None);
        guard.set_visible(HashSet::from(["c1".to_string()]));
        let again = guard
            .observe_result("read", args, "c2", &text)
            .expect("a pointer");
        assert!(
            again.len() < 200 && !again.contains("Do not send it again"),
            "{again}"
        );
        let third = guard
            .observe_result("read", args, "c3", &text)
            .expect("a pointer");
        assert!(third.contains("3 times"), "{third}");

        // Cleared from the conversation: the model gets it in full again.
        guard.set_visible(HashSet::new());
        assert_eq!(guard.observe_result("read", args, "c4", &text), None);
        guard.set_visible(HashSet::from(["c4".to_string()]));
        for call in ["c5", "c6", "c7"] {
            assert!(guard.observe_result("read", args, call, &text).is_some());
            assert!(guard.stopped().is_none());
        }
        assert!(guard.observe_result("read", args, "c8", &text).is_some());
        assert!(
            guard
                .stopped()
                .expect("stopped")
                .contains("same `read` call 8 times")
        );
    }

    #[test]
    fn a_changed_result_and_a_polling_command_are_left_alone() {
        let mut guard = RepeatGuard::default();
        guard.set_visible(HashSet::from(["c".to_string()]));
        let args = "{\"path\":\"a.py\"}";
        for n in 0..20 {
            let text = format!("version {n}\n").repeat(100);
            assert_eq!(guard.observe_result("read", args, "c", &text), None);
        }
        for _ in 0..20 {
            assert_eq!(guard.observe_result("pwsh", "{}", "c", "not ready"), None);
        }
        assert!(guard.stopped().is_none());
        for _ in 0..5 {
            guard.observe_result("pwsh", "{}", "c", "not ready");
        }
        assert!(guard.stopped().is_some());
    }

    #[test]
    fn tests_run_again_after_a_new_edit_are_not_a_circle() {
        let mut guard = RepeatGuard::default();
        for n in 0..10 {
            guard.observe_result("edit", &format!("{{\"n\":{n}}}"), "e", "edited");
            guard.observe_result("pwsh", "{}", "c", "exit=0 duration=9ms\nok");
            assert_eq!(guard.circling(), None);
        }
        // The same write and run, over and over, are one.
        for n in 0..3 {
            guard.observe_result("write", "{}", "e", "written");
            guard.observe_result("pwsh", "{}", "c", &format!("exit=0 duration={n}ms\nok"));
        }
        assert_eq!(guard.circling(), None);
        guard.observe_result("write", "{}", "e", "written");
        guard.observe_result("pwsh", "{}", "c", "exit=0 duration=7ms\nok");
        assert!(guard.circling().is_some());
    }

    #[test]
    fn a_finished_model_that_keeps_checking_may_end() {
        let mut guard = RepeatGuard::default();
        let check = |guard: &mut RepeatGuard| {
            guard.observe("pwsh", "{}", false);
            guard.observe_result("pwsh", "{}", "c", "1 file changed");
        };
        guard.observe("edit", "{}", false);
        guard.observe_result("edit", "{}", "e", "edited");
        let mut asked = 0;
        let mut calls = 0;
        while guard.stopped().is_none() {
            check(&mut guard);
            calls += 1;
            if let Some(steer) = guard.circling() {
                assert!(matches!(steer, Steer::Finish(_)), "{steer:?}");
                asked += 1;
            }
        }
        assert_eq!((asked, calls), (RepeatGuard::STEERS, 14));
    }

    #[test]
    fn a_word_that_ends_in_test_is_no_test() {
        for run in [
            "pytest -q",
            "python -m unittest",
            "npm test",
            "npx vitest run",
            "./runTests.sh",
            "python tests/run.py",
            "cargo nextest run",
            "test_x()",
            "tox -e TEST",
        ] {
            assert!(runs_tests(run), "{run}");
        }
        for other in [
            "ffmpeg -i a.mp4 -shortest b.mp4",
            "docker pull app:latest",
            "if (Test-Path a.txt) { 1 }",
        ] {
            assert!(!runs_tests(other), "{other}");
        }
    }

    #[test]
    fn checks_after_an_edit_are_counted_out_loud() {
        let mut guard = RepeatGuard::default();
        let look = |guard: &mut RepeatGuard, n: u32| {
            guard.observe("read", &format!("{{\"path\":\"f{n}\"}}"), false)
        };
        assert!(
            (0..20).all(|n| look(&mut guard, n).is_none()),
            "no edit yet"
        );
        guard.observe("edit", "{}", false);
        let notes: Vec<u32> = (1..=20)
            .filter(|n| look(&mut guard, *n).is_some())
            .collect();
        assert_eq!(notes, [8, 16]);
        guard.observe("edit", "{}", false);
        assert!((1..8).all(|n| look(&mut guard, n).is_none()), "counts anew");
    }

    #[test]
    fn a_long_row_of_calls_without_an_edit_is_asked_about() {
        let mut guard = RepeatGuard::default();
        let look = |guard: &mut RepeatGuard, times: u32| {
            for n in 0..times {
                guard.observe("read", &format!("{{\"offset\":{n}}}"), false);
            }
            guard.circling()
        };
        assert_eq!(look(&mut guard, 29), None);
        guard.observe("todo_write", "{}", false);
        let Some(Steer::Think(ask)) = look(&mut guard, 1) else {
            panic!("not asked");
        };
        assert!(ask.contains("30 calls in a row"), "{ask}");
        assert_eq!(look(&mut guard, 28), None);
        // A command counts like a look, a failed edit too; one that worked starts over.
        guard.observe("edit", "{}", false);
        guard.observe("edit", "{}", true);
        guard.observe("pwsh", "{}", false);
        assert_eq!(look(&mut guard, 27), None);
        guard.observe("edit", "{}", false);
        // It is asked three times in one turn, and never stopped for it.
        // After an edit the reply may end the task.
        assert!(matches!(look(&mut guard, 30), Some(Steer::Finish(_))));
        assert!(look(&mut guard, 30).is_some());
        assert_eq!(look(&mut guard, 60), None);
        assert!(guard.stopped().is_none());
    }

    #[test]
    fn an_edit_made_again_after_it_was_undone_gets_a_note() {
        let mut guard = RepeatGuard::default();
        let mut edit = |arguments: &str| guard.observe_result("edit", arguments, "e", "edited");
        assert_eq!(edit("{\"to\":1}"), None);
        assert_eq!(edit("{\"to\":2}"), None);
        let note = edit("{\"to\":1}").expect("a note");
        assert!(note.starts_with("edited\n"), "{note}");
        assert!(note.contains("back and forth"), "{note}");
    }

    #[test]
    fn the_same_failing_edit_counts_on_between_looks_until_a_file_changes() {
        let mut guard = RepeatGuard::default();
        for _ in 0..2 {
            assert_eq!(guard.observe("edit", "{\"a\":1}", true), None);
            guard.observe("read", "{}", false);
        }
        assert!(guard.observe("edit", "{\"a\":1}", true).is_some());
        guard.observe("edit", "{\"a\":2}", false);
        assert_eq!(guard.observe("edit", "{\"a\":1}", true), None);
    }

    #[test]
    fn a_change_that_worked_clears_the_denials_before_it() {
        let mut guard = RepeatGuard::default();
        for _ in 0..4 {
            guard.observe_denial("read");
        }
        guard.observe("edit", "{}", false);
        guard.observe_denial("read");
        assert!(guard.stopped().is_none());
    }

    #[test]
    fn denials_add_up_even_between_successes() {
        let mut guard = RepeatGuard::default();
        for _ in 0..4 {
            guard.observe_denial("edit");
            guard.observe("read", "{}", false);
        }
        assert!(guard.stopped().is_none());
        assert!(
            guard
                .observe_denial("pwsh")
                .unwrap()
                .contains("5 calls were refused")
        );
        assert!(
            guard
                .stopped()
                .is_some_and(|why| why.contains("refused 5 calls"))
        );
    }

    #[test]
    fn alternating_failures_are_counted_per_call() {
        let mut guard = RepeatGuard::default();
        for _ in 0..4 {
            guard.observe("pwsh", "{\"command\":\"a && b\"}", true);
            guard.observe("pwsh", "{\"command\":\"a && c\"}", true);
        }
        assert!(guard.stopped().is_none());
        guard.observe("pwsh", "{\"command\":\"a && b\"}", true);
        assert!(guard.stopped().is_some());
    }

    #[test]
    fn a_success_resets_every_count() {
        let mut guard = RepeatGuard::default();
        guard.observe("pwsh", "{\"command\":\"a\"}", true);
        guard.observe("pwsh", "{\"command\":\"a\"}", true);
        guard.observe("pwsh", "{\"command\":\"b\"}", false);
        assert!(guard.observe("pwsh", "{\"command\":\"a\"}", true).is_none());
        assert!(guard.stopped().is_none());
    }

    #[test]
    fn bookkeeping_successes_do_not_hide_a_loop() {
        let mut guard = RepeatGuard::default();
        let edit = "{\"path\":\"hello.txt\",\"old_string\":\"\"}";
        for _ in 0..4 {
            guard.observe("edit", edit, true);
            guard.observe("forget", "{\"keep_last\":1}", false);
        }
        assert!(guard.stopped().is_none());
        guard.observe("edit", edit, true);
        assert!(guard.stopped().is_some());
    }

    #[test]
    fn a_test_command_that_cannot_start_is_told_the_projects_own() {
        let way =
            || Some("How this project runs its tests: `python tests/runtests.py`.".to_string());
        let mut guard = TestGuard::default();
        let missing = "exit=1\npython.exe: No module named pytest";
        let note = guard.observe("python -m pytest tests/a.py", missing, true, way);
        assert!(note.is_some_and(|note| note.contains("`python tests/runtests.py`")));
        // Once is enough.
        let note = guard.observe("python -m pytest tests/a.py", missing, true, way);
        assert!(note.is_some_and(|note| !note.contains("runtests")));

        let wrong = "exit=1\nTraceback (most recent call last):\nModuleNotFoundError: No module named 'tests'";
        let note = |command: &str, output: &str| {
            TestGuard::default()
                .observe(command, output, true, way)
                .is_some()
        };
        assert!(note("python -m web test --settings=tests.settings", wrong));
        assert!(!note("python tests\\runtests.py b", wrong));
        assert!(!note(
            "python -m pytest tests",
            &format!("{wrong}\n3 passed, 1 failed")
        ));
    }

    #[test]
    fn tests_that_pass_with_the_change_in_are_named_once_per_edit() {
        let mut guard = TestGuard::default();
        let (run, green) = (
            "python -m pytest tests/test_a.py",
            "exit=0\n12 passed in 0.31s",
        );
        assert!(guard.passed("ls tests", green).is_none());
        assert!(guard.passed(run, "exit=0\nno tests ran").is_none());
        assert!(guard.passed(run, green).is_some());
        assert!(guard.passed(run, green).is_none());
        guard.edited();
        guard.observe(run, "2 failed, 10 passed", true, || None);
        assert!(guard.passed(run, "2 failed, 10 passed").is_none());
        guard.observe(run, green, false, || None);
        assert!(guard.passed(run, green).is_some());
    }

    #[test]
    fn failures_among_passes_are_compared_once() {
        let mut guard = TestGuard::default();
        let mut note = |command: &str, output: &str, failed: bool| {
            guard.observe(command, output, failed, || None);
            guard.older_failures(output).is_some()
        };
        assert!(!note("run tests", "9 passed", false));
        assert!(!note("run tests a", "1 failed", true));
        assert!(!note("git stash; run tests a", "2 failed, 9 passed", true));
        assert!(!note("git stash pop; run tests a", "9 passed", false));
        assert!(note("run tests", "2 failed, 9 passed", true));
        assert!(!note("run tests", "2 failed, 9 passed", true));
    }

    #[test]
    fn a_run_that_matched_no_test_is_no_test_run() {
        let ran_none = |output: &str| {
            let mut guard = TestGuard::default();
            let note = guard.observe("run tests x", output, false, || None);
            note.is_some() && !guard.ran
        };
        assert!(ran_none(
            "exit=0\n== tests finished: 0 passed, in 0.00 seconds =="
        ));
        assert!(ran_none(
            "hash randomization: on (PYTHONHASHSEED=892419322)\n\n== tests finished: 0 passed, in 0.00 seconds =="
        ));
        assert!(ran_none("exit=0\nRan 0 tests in 0.000s\n\nOK"));
        assert!(ran_none("collected 0 items\n\nno tests ran in 0.01s"));
        assert!(!ran_none(
            "test result: ok. 4 passed; 0 failed\n\nrunning 0 tests\n0 passed"
        ));
        assert!(!ran_none("Ran 12 tests in 0.4s\n\nOK"));
        assert!(!ran_none("0 passed, 2 failed"));
        assert!(!ran_none("exit=0\nall good"));
    }
}
