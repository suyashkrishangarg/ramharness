//! Scheduled prompts: Claude Code's CronCreate, CronList and CronDelete, and
//! the one-shot wakeup behind `/loop`.
//!
//! A job is a prompt and a time: a five-field cron expression in local time
//! (`minute hour day-of-month month day-of-week`), once or recurring, or a
//! delay in seconds. Jobs belong to one session. A session the server opens
//! keeps them in `schedules.json` beside its log, so they outlive the process:
//! resuming the session brings them back, and `serve` resumes every session
//! with jobs when it starts. A job missed meanwhile fires once. A due job
//! becomes an ordinary turn, so the log has it and a replay reads it. The server's timer asks [`Schedules::take_due`] each
//! second; this module only keeps the jobs and does the date arithmetic.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicU32;
use std::sync::atomic::Ordering;
use std::time::Duration;

use chrono::DateTime;
use chrono::Datelike;
use chrono::Local;
use chrono::NaiveDate;
use chrono::NaiveDateTime;
use chrono::TimeZone;
use chrono::Timelike;
use serde_json::Value;
use serde_json::json;

use crate::external::ExternalCallFuture;
use crate::external::ExternalSchemasFuture;
use crate::external::ExternalTools;
use crate::model::ToolSchema;

pub const CREATE_TOOL: &str = "cron_create";
pub const LIST_TOOL: &str = "cron_list";
pub const DELETE_TOOL: &str = "cron_delete";

/// The most jobs one session keeps.
pub const MAX_JOBS: usize = 50;

/// A recurring job ends this long after it was made, as in Claude Code.
pub const RECURRING_LIFETIME: Duration = Duration::from_secs(7 * 24 * 3600);

/// The longest delay a one-shot wakeup takes.
pub const MAX_DELAY: Duration = Duration::from_secs(7 * 24 * 3600);

/// A parsed cron expression. Each field is a bit set of the values it allows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cron {
    minutes: u64,
    hours: u32,
    days: u32,
    months: u16,
    weekdays: u8,
    /// Day of month and day of week were both restricted: either may match.
    either_day: bool,
}

/// Parses one field: `*`, `n`, `a-b`, any of them with `/step`, and lists.
fn field(text: &str, min: u32, max: u32, name: &str) -> Result<u64, String> {
    let mut bits = 0u64;
    for item in text.split(',') {
        let (range, step) = match item.split_once('/') {
            Some((range, step)) => {
                let step: u32 = step
                    .parse()
                    .ok()
                    .filter(|step| *step > 0)
                    .ok_or_else(|| format!("{name}: bad step in {item:?}"))?;
                (range, step)
            }
            None => (item, 1),
        };
        let number = |text: &str| -> Result<u32, String> {
            text.parse::<u32>()
                .ok()
                .filter(|value| (min..=max).contains(value))
                .ok_or_else(|| format!("{name}: {text:?} is not in {min}-{max}"))
        };
        let (low, high) = if range == "*" {
            (min, max)
        } else if let Some((low, high)) = range.split_once('-') {
            (number(low)?, number(high)?)
        } else {
            let value = number(range)?;
            // `5/15` means from 5 to the end, every 15.
            (value, if step > 1 { max } else { value })
        };
        if low > high {
            return Err(format!("{name}: {range:?} runs backwards"));
        }
        let mut value = low;
        while value <= high {
            bits |= 1 << value;
            value += step;
        }
    }
    Ok(bits)
}

impl Cron {
    pub fn parse(expr: &str) -> Result<Self, String> {
        let parts: Vec<&str> = expr.split_whitespace().collect();
        let [minute, hour, day, month, weekday] = parts[..] else {
            return Err(format!(
                "cron needs five fields (minute hour day-of-month month day-of-week), got {}",
                parts.len()
            ));
        };
        let mut weekdays = field(weekday, 0, 7, "day-of-week")?;
        // 7 is Sunday too.
        if weekdays & (1 << 7) != 0 {
            weekdays = (weekdays | 1) & !(1 << 7);
        }
        Ok(Self {
            minutes: field(minute, 0, 59, "minute")?,
            hours: u32::try_from(field(hour, 0, 23, "hour")?).unwrap_or(u32::MAX),
            days: u32::try_from(field(day, 1, 31, "day-of-month")?).unwrap_or(u32::MAX),
            months: u16::try_from(field(month, 1, 12, "month")?).unwrap_or(u16::MAX),
            weekdays: u8::try_from(weekdays).unwrap_or(u8::MAX),
            either_day: day != "*" && weekday != "*",
        })
    }

    fn day_matches(&self, date: NaiveDate) -> bool {
        let day = self.days & (1 << date.day()) != 0;
        let weekday = self.weekdays & (1 << date.weekday().num_days_from_sunday()) != 0;
        if self.either_day {
            day || weekday
        } else {
            day && weekday
        }
    }

    /// The first matching minute strictly after `after`, within a few years.
    pub fn next_after(&self, after: DateTime<Local>) -> Option<DateTime<Local>> {
        let start =
            after.naive_local().with_second(0)?.with_nanosecond(0)? + chrono::Duration::minutes(1);
        let mut at: NaiveDateTime = start;
        let limit = start + chrono::Duration::days(5 * 366);
        while at < limit {
            if self.months & (1 << at.month()) == 0 {
                // First minute of the next month.
                let (year, month) = if at.month() == 12 {
                    (at.year() + 1, 1)
                } else {
                    (at.year(), at.month() + 1)
                };
                at = NaiveDate::from_ymd_opt(year, month, 1)?.and_hms_opt(0, 0, 0)?;
                continue;
            }
            if !self.day_matches(at.date()) {
                at = at.date().succ_opt()?.and_hms_opt(0, 0, 0)?;
                continue;
            }
            if self.hours & (1 << at.hour()) == 0 {
                at = at.date().and_hms_opt(at.hour(), 0, 0)? + chrono::Duration::hours(1);
                continue;
            }
            if self.minutes & (1 << at.minute()) == 0 {
                at += chrono::Duration::minutes(1);
                continue;
            }
            // A time a daylight-saving jump skips does not exist: go on.
            if let Some(local) = Local.from_local_datetime(&at).earliest() {
                return Some(local);
            }
            at += chrono::Duration::minutes(1);
        }
        None
    }
}

#[derive(Debug, Clone)]
enum When {
    Cron {
        expr: String,
        cron: Cron,
        recurring: bool,
    },
    Delay {
        seconds: u64,
    },
}

#[derive(Debug, Clone)]
struct Job {
    id: String,
    prompt: String,
    when: When,
    next: DateTime<Local>,
    created: DateTime<Local>,
}

impl Job {
    fn save(&self) -> Value {
        let (kind, schedule, recurring) = match &self.when {
            When::Cron {
                expr, recurring, ..
            } => ("cron", json!(expr), *recurring),
            When::Delay { seconds } => ("delay", json!(seconds), false),
        };
        json!({
            "id": self.id,
            "prompt": self.prompt,
            "kind": kind,
            "schedule": schedule,
            "recurring": recurring,
            "next": self.next.to_rfc3339(),
            "created": self.created.to_rfc3339(),
        })
    }

    fn load(saved: &Value) -> Option<Self> {
        let time = |key: &str| {
            DateTime::parse_from_rfc3339(saved.get(key)?.as_str()?)
                .ok()
                .map(|at| at.with_timezone(&Local))
        };
        let when = match saved.get("kind")?.as_str()? {
            "cron" => {
                let expr = saved.get("schedule")?.as_str()?.to_string();
                When::Cron {
                    cron: Cron::parse(&expr).ok()?,
                    expr,
                    recurring: saved.get("recurring")?.as_bool()?,
                }
            }
            "delay" => When::Delay {
                seconds: saved.get("schedule")?.as_u64()?,
            },
            _ => return None,
        };
        Some(Self {
            id: saved.get("id")?.as_str()?.to_string(),
            prompt: saved.get("prompt")?.as_str()?.to_string(),
            when,
            next: time("next")?,
            created: time("created")?,
        })
    }

    fn describe(&self) -> Value {
        let (kind, schedule, recurring) = match &self.when {
            When::Cron {
                expr, recurring, ..
            } => ("cron", expr.clone(), *recurring),
            When::Delay { seconds } => ("delay", format!("{seconds} s"), false),
        };
        json!({
            "id": self.id,
            "kind": kind,
            "schedule": schedule,
            "recurring": recurring,
            "next": self.next.format("%Y-%m-%d %H:%M:%S %:z").to_string(),
            "prompt": self.prompt,
        })
    }
}

/// One session's jobs.
#[derive(Debug, Default)]
pub struct Schedules {
    jobs: Mutex<Vec<Job>>,
    next_id: AtomicU32,
    /// Where the jobs are kept; `None` keeps them in memory only.
    file: Option<PathBuf>,
}

impl Schedules {
    /// Jobs kept in `file`: loads what it holds, and rewrites it after
    /// every change. A job that cannot be read back is dropped.
    pub fn persisted(file: PathBuf) -> Self {
        let saved = std::fs::read_to_string(&file)
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .unwrap_or(Value::Null);
        let jobs: Vec<Job> = saved
            .get("jobs")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Job::load)
            .collect();
        let next_id = saved
            .get("next_id")
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or_default();
        Self {
            jobs: Mutex::new(jobs),
            next_id: AtomicU32::new(next_id),
            file: Some(file),
        }
    }

    /// Whether `file` holds at least one job.
    pub fn file_has_jobs(file: &std::path::Path) -> bool {
        std::fs::read_to_string(file)
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|saved| {
                saved
                    .get("jobs")
                    .and_then(Value::as_array)
                    .map(|jobs| !jobs.is_empty())
            })
            .unwrap_or(false)
    }

    /// Writes the jobs to the file, if there is one; an empty list removes it.
    fn save(&self, jobs: &[Job]) {
        let Some(file) = &self.file else {
            return;
        };
        if jobs.is_empty() {
            let _ = std::fs::remove_file(file);
            return;
        }
        let saved = json!({
            "next_id": self.next_id.load(Ordering::Relaxed),
            "jobs": jobs.iter().map(Job::save).collect::<Vec<_>>(),
        });
        let written = file
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| {
                let temp = file.with_extension("json.tmp");
                std::fs::write(&temp, saved.to_string())?;
                std::fs::rename(&temp, file)
            });
        if let Err(err) = written {
            eprintln!(
                "ramharness: could not save scheduled jobs to {}: {err}",
                file.display()
            );
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<Job>> {
        self.jobs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn add(&self, prompt: &str, when: When, now: DateTime<Local>) -> Result<Value, String> {
        let prompt = prompt.trim();
        if prompt.is_empty() {
            return Err("invalid_arguments: `prompt` is empty.".to_string());
        }
        let next = match &when {
            When::Cron { cron, .. } => cron
                .next_after(now)
                .ok_or("invalid_arguments: that cron expression never matches a date.")?,
            When::Delay { seconds } => {
                now + chrono::Duration::seconds(i64::try_from(*seconds).unwrap_or(i64::MAX))
            }
        };
        let mut jobs = self.lock();
        if jobs.len() >= MAX_JOBS {
            return Err(format!(
                "limit: this session already has {MAX_JOBS} jobs.\nRemedy: delete one with {DELETE_TOOL}."
            ));
        }
        let id = format!("job-{}", self.next_id.fetch_add(1, Ordering::Relaxed) + 1);
        let job = Job {
            id,
            prompt: prompt.to_string(),
            when,
            next,
            created: now,
        };
        let shown = job.describe();
        jobs.push(job);
        self.save(&jobs);
        Ok(shown)
    }

    /// Adds a cron job; `recurring: false` fires once at the next match.
    pub fn add_cron(
        &self,
        expr: &str,
        prompt: &str,
        recurring: bool,
        now: DateTime<Local>,
    ) -> Result<Value, String> {
        let cron = Cron::parse(expr).map_err(|err| format!("invalid_arguments: {err}"))?;
        let when = When::Cron {
            expr: expr.split_whitespace().collect::<Vec<_>>().join(" "),
            cron,
            recurring,
        };
        self.add(prompt, when, now)
    }

    /// Adds a one-shot job `seconds` from `now`.
    pub fn add_delay(
        &self,
        seconds: u64,
        prompt: &str,
        now: DateTime<Local>,
    ) -> Result<Value, String> {
        if seconds == 0 || seconds > MAX_DELAY.as_secs() {
            return Err(format!(
                "invalid_arguments: delay_seconds must be 1 to {}.",
                MAX_DELAY.as_secs()
            ));
        }
        self.add(prompt, When::Delay { seconds }, now)
    }

    pub fn list(&self) -> Vec<Value> {
        self.lock().iter().map(Job::describe).collect()
    }

    pub fn delete(&self, id: &str) -> bool {
        let mut jobs = self.lock();
        let before = jobs.len();
        jobs.retain(|job| job.id != id);
        let deleted = jobs.len() != before;
        if deleted {
            self.save(&jobs);
        }
        deleted
    }

    pub fn is_empty(&self) -> bool {
        self.lock().is_empty()
    }

    /// [`Self::take_due`] at the current local time.
    pub fn take_due_now(&self) -> Vec<String> {
        self.take_due(Local::now())
    }

    /// The prompts due at `now`, as the turns to run, oldest first. One-shot
    /// jobs go; recurring ones move to their next time, or go once their
    /// lifetime is over. A job missed while the session was busy fires once.
    pub fn take_due(&self, now: DateTime<Local>) -> Vec<String> {
        let lifetime = chrono::Duration::from_std(RECURRING_LIFETIME).unwrap_or_default();
        let mut due = Vec::new();
        let mut jobs = self.lock();
        jobs.retain_mut(|job| {
            if job.next > now {
                return true;
            }
            due.push((job.next, format!("[scheduled {}] {}", job.id, job.prompt)));
            match &job.when {
                When::Cron {
                    cron,
                    recurring: true,
                    ..
                } => match cron.next_after(now) {
                    Some(next) if next - job.created <= lifetime => {
                        job.next = next;
                        true
                    }
                    _ => false,
                },
                _ => false,
            }
        });
        if !due.is_empty() {
            self.save(&jobs);
        }
        drop(jobs);
        due.sort_by_key(|(at, _)| *at);
        due.into_iter().map(|(_, prompt)| prompt).collect()
    }
}

/// The three tools over one session's [`Schedules`].
pub struct ScheduleTools {
    schedules: Arc<Schedules>,
}

impl ScheduleTools {
    pub fn new(schedules: Arc<Schedules>) -> Self {
        Self { schedules }
    }
}

fn schemas() -> Vec<ToolSchema> {
    vec![
        ToolSchema {
            name: CREATE_TOOL.to_string(),
            description: "Schedule a prompt to run in this session later: at a cron time \
                          (five fields, local time: minute hour day-of-month month day-of-week), \
                          once or recurring, or after `delay_seconds`. When it is due it runs as \
                          a new turn that starts with `[scheduled <id>]`. Use it to check on \
                          something later, to repeat a task, or to pace a loop. Jobs last while \
                          this session runs; recurring ones end after 7 days."
                .to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "prompt": {"type": "string", "description": "What to do when it is due, written for yourself later."},
                    "cron": {"type": "string", "description": "e.g. \"*/30 * * * *\" (every 30 minutes) or \"0 9 * * 1-5\" (09:00 on weekdays)."},
                    "recurring": {"type": "boolean", "description": "With cron: run at every match (default true), or once at the next."},
                    "delay_seconds": {"type": "integer", "minimum": 1, "maximum": MAX_DELAY.as_secs(), "description": "Instead of cron: run once this many seconds from now."}
                },
                "required": ["prompt"],
                "additionalProperties": false
            }),
        },
        ToolSchema {
            name: LIST_TOOL.to_string(),
            description: "List this session's scheduled jobs and when each runs next.".to_string(),
            parameters: json!({"type": "object", "properties": {}, "additionalProperties": false}),
        },
        ToolSchema {
            name: DELETE_TOOL.to_string(),
            description: "Cancel a scheduled job by its id.".to_string(),
            parameters: json!({
                "type": "object",
                "properties": {"id": {"type": "string"}},
                "required": ["id"],
                "additionalProperties": false
            }),
        },
    ]
}

impl ExternalTools for ScheduleTools {
    fn schemas(&self) -> ExternalSchemasFuture<'_> {
        Box::pin(async { schemas() })
    }

    fn handles(&self, name: &str) -> bool {
        matches!(name, CREATE_TOOL | LIST_TOOL | DELETE_TOOL)
    }

    /// A job's turn goes through the policy like any other; making one
    /// changes nothing.
    fn policy_class(&self, _name: &str) -> Option<ram_tools::ToolClass> {
        None
    }

    fn call(&self, name: &str, arguments: Value) -> ExternalCallFuture {
        let result = match name {
            CREATE_TOOL => {
                let prompt = arguments
                    .get("prompt")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let now = Local::now();
                match (
                    arguments.get("cron").and_then(Value::as_str),
                    arguments.get("delay_seconds").and_then(Value::as_u64),
                ) {
                    (Some(_), Some(_)) => Err(
                        "invalid_arguments: give `cron` or `delay_seconds`, not both.".to_string(),
                    ),
                    (Some(expr), None) => {
                        let recurring = arguments
                            .get("recurring")
                            .and_then(Value::as_bool)
                            .unwrap_or(true);
                        self.schedules.add_cron(expr, prompt, recurring, now)
                    }
                    (None, Some(seconds)) => self.schedules.add_delay(seconds, prompt, now),
                    (None, None) => {
                        Err("invalid_arguments: give `cron` or `delay_seconds`.".to_string())
                    }
                }
                .map(|job| format!("scheduled: {job}"))
            }
            LIST_TOOL => {
                let jobs = self.schedules.list();
                Ok(if jobs.is_empty() {
                    "No scheduled jobs.".to_string()
                } else {
                    Value::Array(jobs).to_string()
                })
            }
            _ => {
                let id = arguments
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if self.schedules.delete(id) {
                    Ok(format!("deleted {id}"))
                } else {
                    Err(format!(
                        "invalid_arguments: no job {id:?}; {LIST_TOOL} shows the ids."
                    ))
                }
            }
        };
        Box::pin(async move { result })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> DateTime<Local> {
        let naive = NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M").expect("time");
        Local
            .from_local_datetime(&naive)
            .earliest()
            .expect("local time")
    }

    fn next(expr: &str, after: &str) -> String {
        Cron::parse(expr)
            .expect("parse")
            .next_after(at(after))
            .expect("a next time")
            .format("%Y-%m-%d %H:%M %a")
            .to_string()
    }

    #[test]
    fn cron_fields_steps_ranges_and_lists() {
        assert_eq!(
            next("*/15 * * * *", "2026-12-18 10:07"),
            "2026-12-18 10:15 Fri"
        );
        assert_eq!(
            next("0 9 * * 1-5", "2026-12-18 10:00"),
            "2026-12-21 09:00 Mon"
        );
        assert_eq!(
            next("30 8,20 * * *", "2026-12-18 08:30"),
            "2026-12-18 20:30 Fri"
        );
        assert_eq!(
            next("0 0 1 * *", "2026-12-18 10:00"),
            "2027-01-01 00:00 Fri"
        );
        assert_eq!(
            next("0 12 29 2 *", "2026-03-01 00:00"),
            "2028-02-29 12:00 Tue"
        );
        // Sunday as 7; day-of-month or day-of-week when both are set.
        assert_eq!(
            next("0 6 * * 7", "2026-12-18 10:00"),
            "2026-12-20 06:00 Sun"
        );
        assert_eq!(
            next("0 6 25 * 1", "2026-12-18 10:00"),
            "2026-12-21 06:00 Mon"
        );
        assert_eq!(
            next("5/20 * * * *", "2026-12-18 10:06"),
            "2026-12-18 10:25 Fri"
        );
    }

    #[test]
    fn bad_cron_is_refused_with_the_reason() {
        assert!(Cron::parse("* * * *").unwrap_err().contains("five fields"));
        assert!(Cron::parse("60 * * * *").unwrap_err().contains("minute"));
        assert!(Cron::parse("*/0 * * * *").unwrap_err().contains("step"));
        assert!(
            Cron::parse("5-1 * * * *")
                .unwrap_err()
                .contains("backwards")
        );
        assert!(
            Cron::parse("0 0 31 2 *")
                .expect("parses")
                .next_after(Local::now())
                .is_none()
        );
    }

    #[test]
    fn due_jobs_fire_once_and_recurring_ones_move_on_until_their_lifetime_ends() {
        let schedules = Schedules::default();
        let now = at("2026-12-18 10:00");
        schedules
            .add_delay(90, "check the build", now)
            .expect("delay");
        schedules
            .add_cron("*/30 * * * *", "poll", true, now)
            .expect("cron");
        schedules
            .add_cron("0 11 * * *", "once", false, now)
            .expect("once");
        assert!(schedules.take_due(at("2026-12-18 10:01")).is_empty());
        assert_eq!(
            schedules.take_due(at("2026-12-18 10:30")),
            vec![
                "[scheduled job-1] check the build",
                "[scheduled job-2] poll"
            ]
        );
        // Missed while busy: fires once, not once per missed time.
        assert_eq!(
            schedules.take_due(at("2026-12-18 11:45")),
            vec!["[scheduled job-2] poll", "[scheduled job-3] once"]
        );
        assert_eq!(schedules.list().len(), 1);
        assert!(schedules.take_due(at("2026-12-25 10:30")).len() == 1);
        assert!(schedules.is_empty(), "a recurring job ends after 7 days");
    }

    #[test]
    fn persisted_jobs_come_back_and_a_missed_one_fires_once() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("s1").join("schedules.json");
        let first = Schedules::persisted(file.clone());
        first
            .add_cron(
                "*/5 * * * *",
                "check the build",
                true,
                at("2026-12-19 10:01"),
            )
            .expect("cron");
        first
            .add_delay(60, "say hi", at("2026-12-19 10:01"))
            .expect("delay");
        drop(first);

        let second = Schedules::persisted(file.clone());
        let listed = second.list();
        assert_eq!(listed.len(), 2, "{listed:?}");
        assert_eq!(listed[0]["schedule"], "*/5 * * * *");
        // The process was down past both times: each fires once, in the
        // order they were due (10:02, then 10:05).
        let due = second.take_due(at("2026-12-19 10:30"));
        assert_eq!(
            due,
            vec![
                "[scheduled job-2] say hi".to_string(),
                "[scheduled job-1] check the build".to_string()
            ]
        );
        let third = Schedules::persisted(file.clone());
        assert_eq!(
            third.list().len(),
            1,
            "the one-shot job is gone from the file"
        );
        let id = third
            .add_delay(5, "later", at("2026-12-19 10:31"))
            .expect("delay")["id"]
            .clone();
        assert_eq!(id, "job-3", "ids continue after a restart");
        assert!(third.delete("job-1") && third.delete("job-3"));
        assert!(!file.exists(), "an empty list removes the file");
        assert!(!Schedules::file_has_jobs(&file));
    }

    #[test]
    fn delete_and_limits() {
        let schedules = Schedules::default();
        let now = Local::now();
        assert!(schedules.add_delay(0, "x", now).is_err());
        assert!(schedules.add_delay(5, "  ", now).is_err());
        schedules.add_delay(5, "x", now).expect("delay");
        assert!(schedules.delete("job-1"));
        assert!(!schedules.delete("job-1"));
        for _ in 0..MAX_JOBS {
            schedules.add_delay(5, "x", now).expect("delay");
        }
        assert!(
            schedules
                .add_delay(5, "x", now)
                .unwrap_err()
                .starts_with("limit")
        );
    }
}
