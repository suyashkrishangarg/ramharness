//! SQLite (WAL) session index.
//!
//! Segments are the source of truth; this index exists so a later session can
//! list, resume and inspect sessions without scanning every segment file. It is
//! deliberately off the append hot path: the engine tap sends updates to a
//! background thread through an unbounded channel, so a slow disk never stalls
//! the model loop.
//!
//! The database uses WAL with `synchronous=NORMAL`: a crash can lose the most
//! recent index update, but never the event log, and the index can be rebuilt
//! from segments.

use crate::EventLogError;
use crate::unix_time_ms;
use serde::Deserialize;
use serde::Serialize;
use sqlx::Row;
use sqlx::SqlitePool;
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::sqlite::SqliteJournalMode;
use sqlx::sqlite::SqlitePoolOptions;
use sqlx::sqlite::SqliteRow;
use sqlx::sqlite::SqliteSynchronous;
use std::path::Path;
use std::path::PathBuf;
use std::sync::mpsc;
use std::sync::mpsc::Receiver;
use std::sync::mpsc::Sender;
use std::thread::JoinHandle;
use std::time::Duration;

/// Index database file name inside the sessions root.
pub const INDEX_FILE_NAME: &str = "index.db";

/// How long the start of a session waits for the index.
const WAIT_FOR_INDEX: Duration = Duration::from_secs(2);

/// How long the writer waits before it tries to open the index again.
const REOPEN_AFTER: Duration = Duration::from_secs(5);

/// Bumped when the index schema changes in an incompatible way.
pub const INDEX_SCHEMA_VERSION: i64 = 1;

const UPSERT_SQL: &str = "\
INSERT INTO sessions (
    session_id, agent_id, started_at_ms, updated_at_ms,
    last_seq, event_count, status, session_dir
) VALUES (?, ?, ?, ?, ?, ?, ?, ?)
ON CONFLICT(session_id) DO UPDATE SET
    agent_id = excluded.agent_id,
    updated_at_ms = excluded.updated_at_ms,
    last_seq = excluded.last_seq,
    event_count = excluded.event_count,
    status = excluded.status,
    session_dir = excluded.session_dir";

/// Lifecycle state of an indexed session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionStatus {
    /// The session is running or was not shut down cleanly.
    Open,
    /// The session ended normally.
    Closed,
    /// The session ended after recovery found a torn tail or open tool calls.
    Interrupted,
}

impl SessionStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Closed => "closed",
            Self::Interrupted => "interrupted",
        }
    }

    fn from_db(value: &str) -> Option<Self> {
        match value {
            "open" => Some(Self::Open),
            "closed" => Some(Self::Closed),
            "interrupted" => Some(Self::Interrupted),
            _ => None,
        }
    }
}

/// One row of the session index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRecord {
    pub session_id: String,
    pub agent_id: String,
    pub started_at_ms: i64,
    pub updated_at_ms: i64,
    /// Sequence number of the last durable event, if any.
    pub last_seq: Option<u64>,
    pub event_count: u64,
    pub status: SessionStatus,
    pub session_dir: String,
}

impl SessionRecord {
    /// A fresh record for a session that is about to start.
    pub fn started(
        session_id: impl Into<String>,
        agent_id: impl Into<String>,
        session_dir: impl Into<String>,
    ) -> Self {
        let now = unix_time_ms();
        Self {
            session_id: session_id.into(),
            agent_id: agent_id.into(),
            started_at_ms: now,
            updated_at_ms: now,
            last_seq: None,
            event_count: 0,
            status: SessionStatus::Open,
            session_dir: session_dir.into(),
        }
    }
}

fn to_i64(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn row_to_record(row: &SqliteRow) -> Result<SessionRecord, sqlx::Error> {
    let status_text: String = row.try_get("status")?;
    let status = SessionStatus::from_db(&status_text).ok_or_else(|| {
        sqlx::Error::Decode(Box::new(std::io::Error::other(format!(
            "unknown session status {status_text:?}"
        ))))
    })?;
    let last_seq: Option<i64> = row.try_get("last_seq")?;
    let event_count: i64 = row.try_get("event_count")?;
    Ok(SessionRecord {
        session_id: row.try_get("session_id")?,
        agent_id: row.try_get("agent_id")?,
        started_at_ms: row.try_get("started_at_ms")?,
        updated_at_ms: row.try_get("updated_at_ms")?,
        last_seq: last_seq.and_then(|seq| u64::try_from(seq).ok()),
        event_count: u64::try_from(event_count).unwrap_or(0),
        status,
        session_dir: row.try_get("session_dir")?,
    })
}

/// Async handle to the SQLite index.
pub struct SessionIndex {
    root: PathBuf,
    pool: SqlitePool,
}

/// True for SQLite's "database is locked" (`SQLITE_BUSY`, code 5, with any
/// extended code).
fn is_busy(err: &EventLogError) -> bool {
    match err {
        EventLogError::Index(sqlx::Error::Database(db)) => db
            .code()
            .and_then(|code| code.parse::<i32>().ok())
            .is_some_and(|code| code & 0xff == 5),
        _ => false,
    }
}

impl SessionIndex {
    /// Opens (creating if needed) the index under `root`.
    ///
    /// Several processes may open one root at once. Creating the file and
    /// switching it to WAL can return `SQLITE_BUSY` without waiting for the
    /// busy timeout, so opening is retried with a short backoff for up to
    /// about ten seconds.
    pub async fn open(root: impl AsRef<Path>) -> Result<Self, EventLogError> {
        let root = root.as_ref().to_path_buf();
        std::fs::create_dir_all(&root)?;
        let mut attempt: u32 = 0;
        loop {
            match Self::open_once(&root).await {
                Err(err) if is_busy(&err) && attempt < 100 => {
                    attempt += 1;
                    let jitter = u64::from(std::process::id() % 7 + attempt % 5);
                    tokio::time::sleep(Duration::from_millis(50 + jitter * 10)).await;
                }
                result => return result,
            }
        }
    }

    async fn open_once(root: &Path) -> Result<Self, EventLogError> {
        let root = root.to_path_buf();
        let options = SqliteConnectOptions::new()
            .filename(root.join(INDEX_FILE_NAME))
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .synchronous(SqliteSynchronous::Normal)
            .busy_timeout(Duration::from_secs(5))
            .foreign_keys(true);

        let pool = SqlitePoolOptions::new()
            .max_connections(4)
            .acquire_timeout(Duration::from_secs(30))
            .connect_with(options)
            .await?;

        let index = Self { root, pool };
        index.migrate().await?;
        Ok(index)
    }

    async fn migrate(&self) -> Result<(), EventLogError> {
        let existing: i64 = sqlx::query_scalar("PRAGMA user_version")
            .fetch_one(&self.pool)
            .await?;
        if existing > INDEX_SCHEMA_VERSION {
            return Err(EventLogError::Io(std::io::Error::other(format!(
                "session index schema {existing} is newer than supported {INDEX_SCHEMA_VERSION}"
            ))));
        }
        if existing == INDEX_SCHEMA_VERSION {
            return Ok(());
        }
        sqlx::query(
            "\
CREATE TABLE IF NOT EXISTS sessions (
    session_id TEXT PRIMARY KEY NOT NULL,
    agent_id TEXT NOT NULL,
    started_at_ms INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL,
    last_seq INTEGER,
    event_count INTEGER NOT NULL DEFAULT 0,
    status TEXT NOT NULL,
    session_dir TEXT NOT NULL
)",
        )
        .execute(&self.pool)
        .await?;
        sqlx::query(
            "CREATE INDEX IF NOT EXISTS sessions_updated_at \
             ON sessions(updated_at_ms DESC)",
        )
        .execute(&self.pool)
        .await?;
        sqlx::query("PRAGMA user_version = 1")
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Inserts or updates a session row.
    pub async fn upsert(&self, record: &SessionRecord) -> Result<(), EventLogError> {
        sqlx::query(UPSERT_SQL)
            .bind(&record.session_id)
            .bind(&record.agent_id)
            .bind(record.started_at_ms)
            .bind(record.updated_at_ms)
            .bind(record.last_seq.map(to_i64))
            .bind(to_i64(record.event_count))
            .bind(record.status.as_str())
            .bind(&record.session_dir)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Marks a session finished and records its final counters.
    pub async fn finish(
        &self,
        session_id: &str,
        status: SessionStatus,
        last_seq: Option<u64>,
        event_count: u64,
    ) -> Result<(), EventLogError> {
        sqlx::query(
            "UPDATE sessions SET status = ?, last_seq = ?, event_count = ?, updated_at_ms = ? \
             WHERE session_id = ?",
        )
        .bind(status.as_str())
        .bind(last_seq.map(to_i64))
        .bind(to_i64(event_count))
        .bind(unix_time_ms())
        .bind(session_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Deletes a session record from the index database.
    pub async fn delete(&self, session_id: &str) -> Result<bool, EventLogError> {
        let result = sqlx::query("DELETE FROM sessions WHERE session_id = ?")
            .bind(session_id)
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected() > 0)
    }

    /// Looks up one session.
    pub async fn get(&self, session_id: &str) -> Result<Option<SessionRecord>, EventLogError> {
        let row = sqlx::query(
            "SELECT session_id, agent_id, started_at_ms, updated_at_ms, \
             last_seq, event_count, status, session_dir \
             FROM sessions WHERE session_id = ?",
        )
        .bind(session_id)
        .fetch_optional(&self.pool)
        .await?;
        row.as_ref()
            .map(row_to_record)
            .transpose()
            .map_err(Into::into)
    }

    /// Most recently updated sessions first.
    pub async fn list_recent(&self, limit: u32) -> Result<Vec<SessionRecord>, EventLogError> {
        let rows = sqlx::query(
            "SELECT session_id, agent_id, started_at_ms, updated_at_ms, \
             last_seq, event_count, status, session_dir \
             FROM sessions ORDER BY updated_at_ms DESC LIMIT ?",
        )
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(row_to_record)
            .collect::<Result<_, _>>()
            .map_err(Into::into)
    }

    /// Closes the pool, checkpointing the WAL.
    pub async fn close(self) {
        self.pool.close().await;
    }
}

enum IndexCommand {
    Upsert(Box<SessionRecord>),
    Finish {
        session_id: String,
        status: SessionStatus,
        last_seq: Option<u64>,
        event_count: u64,
    },
    Shutdown,
}

/// Background index writer used by the engine tap.
///
/// Updates are fire-and-forget: the writer owns a dedicated thread and a
/// current-thread Tokio runtime, so callers never block on SQLite. Dropping the
/// writer (or calling [`Self::shutdown`]) flushes queued updates and joins.
pub struct IndexWriter {
    sender: Sender<IndexCommand>,
    join: Option<JoinHandle<()>>,
}

impl IndexWriter {
    /// Spawns the writer. The database is opened on its thread. The session waits a moment, so that
    /// a list right after the start has it, and then starts without: on a busy disk opening once
    /// took more than three minutes.
    pub fn spawn(root: impl AsRef<Path>) -> Result<Self, EventLogError> {
        let root = root.as_ref().to_path_buf();
        let (sender, receiver) = mpsc::channel();
        let (tried, first_try) = mpsc::channel();
        let join = std::thread::Builder::new()
            .name("ram-events-index".to_string())
            .spawn(move || run_index_thread(&root, &receiver, &tried))?;
        let _ = first_try.recv_timeout(WAIT_FOR_INDEX);
        Ok(Self {
            sender,
            join: Some(join),
        })
    }

    /// Queues an insert/update. Never blocks.
    pub fn upsert(&self, record: SessionRecord) {
        let _ = self.sender.send(IndexCommand::Upsert(Box::new(record)));
    }

    /// Queues a session completion. Never blocks.
    pub fn finish(
        &self,
        session_id: impl Into<String>,
        status: SessionStatus,
        last_seq: Option<u64>,
        event_count: u64,
    ) {
        let _ = self.sender.send(IndexCommand::Finish {
            session_id: session_id.into(),
            status,
            last_seq,
            event_count,
        });
    }

    /// Flushes queued work and joins the thread.
    pub fn shutdown(mut self) {
        self.stop();
    }

    fn stop(&mut self) {
        if let Some(join) = self.join.take() {
            let _ = self.sender.send(IndexCommand::Shutdown);
            let _ = join.join();
        }
    }
}

impl Drop for IndexWriter {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Opens the index, trying again until it opens or the session ends. Updates that come meanwhile
/// are kept in `waiting`. `None` when the session ended first or the index cannot be used.
fn open_patiently(
    runtime: &tokio::runtime::Runtime,
    root: &Path,
    receiver: &Receiver<IndexCommand>,
    waiting: &mut Vec<IndexCommand>,
    tried: &Sender<()>,
) -> Option<SessionIndex> {
    let mut told = false;
    loop {
        let opened = runtime.block_on(SessionIndex::open(root));
        let _ = tried.send(());
        let err = match opened {
            Ok(index) => return Some(index),
            Err(err) => err,
        };
        if !told {
            crate::notice!("the list of sessions cannot be opened, the session goes on: {err}");
            told = true;
        }
        if !matches!(err, EventLogError::Index(_)) {
            return None;
        }
        let next_try = std::time::Instant::now() + REOPEN_AFTER;
        loop {
            let left = next_try.saturating_duration_since(std::time::Instant::now());
            match receiver.recv_timeout(left) {
                Ok(IndexCommand::Shutdown) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return None;
                }
                Ok(command) => waiting.push(command),
                Err(mpsc::RecvTimeoutError::Timeout) => break,
            }
        }
    }
}

fn run_index_thread(root: &Path, receiver: &Receiver<IndexCommand>, tried: &Sender<()>) {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(err) => {
            crate::notice!("the list of sessions cannot be opened, the session goes on: {err}");
            return;
        }
    };
    let mut waiting = Vec::new();
    let Some(index) = open_patiently(&runtime, root, receiver, &mut waiting, tried) else {
        return;
    };

    for command in waiting.into_iter().chain(receiver) {
        let result = match command {
            IndexCommand::Upsert(record) => runtime.block_on(index.upsert(&record)),
            IndexCommand::Finish {
                session_id,
                status,
                last_seq,
                event_count,
            } => runtime.block_on(index.finish(&session_id, status, last_seq, event_count)),
            IndexCommand::Shutdown => break,
        };
        if let Err(err) = result {
            // The index is auxiliary; the segment log stays authoritative.
            crate::notice!("session index update failed: {err}");
        }
    }
    runtime.block_on(index.close());
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    /// Several `ramharness` processes may share one session root (two
    /// terminals, or parallel Harness Lab runs). A live run of three at once
    /// on a fresh root failed with "database is locked" (2026-12-16).
    #[test]
    fn concurrent_opens_and_writes_on_a_fresh_root_succeed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let threads: Vec<_> = (0..6)
            .map(|n| {
                let root = dir.path().to_path_buf();
                std::thread::spawn(move || {
                    let runtime = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .expect("runtime");
                    runtime.block_on(async move {
                        let index = SessionIndex::open(&root).await?;
                        for step in 0..20 {
                            let id = format!("thread-{n}");
                            let mut record = SessionRecord::started(&id, "ramharness", "dir");
                            record.event_count = step;
                            index.upsert(&record).await?;
                            index
                                .finish(&id, SessionStatus::Open, Some(step), step)
                                .await?;
                        }
                        index.close().await;
                        Ok::<(), EventLogError>(())
                    })
                })
            })
            .collect();
        for thread in threads {
            thread.join().expect("thread").expect("open and write");
        }
    }

    #[tokio::test]
    async fn upsert_get_finish_and_list() {
        let dir = tempfile::tempdir().expect("tempdir");
        let index = SessionIndex::open(dir.path()).await.expect("open index");

        let first = SessionRecord::started("thread-1", "ramharness", "C:/sessions/thread-1");
        index.upsert(&first).await.expect("upsert first");
        let mut second = SessionRecord::started("thread-2", "ramharness", "C:/sessions/thread-2");
        second.last_seq = Some(7);
        second.event_count = 8;
        index.upsert(&second).await.expect("upsert second");

        let fetched = index.get("thread-1").await.expect("get").expect("row");
        assert_eq!(fetched.session_id, "thread-1");
        assert_eq!(fetched.status, SessionStatus::Open);
        assert_eq!(fetched.last_seq, None);

        index
            .finish("thread-2", SessionStatus::Closed, Some(7), 8)
            .await
            .expect("finish");
        let fetched = index.get("thread-2").await.expect("get").expect("row");
        assert_eq!(fetched.status, SessionStatus::Closed);
        assert_eq!(fetched.last_seq, Some(7));
        assert_eq!(fetched.event_count, 8);

        let recent = index.list_recent(10).await.expect("list");
        assert_eq!(recent.len(), 2);
        assert!(recent.iter().any(|row| row.session_id == "thread-1"));
        assert!(index.get("missing").await.expect("get missing").is_none());

        index.close().await;
    }

    #[tokio::test]
    async fn the_index_uses_wal_mode() {
        let dir = tempfile::tempdir().expect("tempdir");
        let index = SessionIndex::open(dir.path()).await.expect("open index");
        let mode: String = sqlx::query_scalar("PRAGMA journal_mode")
            .fetch_one(&index.pool)
            .await
            .expect("journal mode");
        assert_eq!(mode.to_ascii_lowercase(), "wal");
        index.close().await;
    }

    #[tokio::test]
    async fn the_writer_thread_persists_queued_updates() {
        let dir = tempfile::tempdir().expect("tempdir");
        let writer = IndexWriter::spawn(dir.path()).expect("spawn writer");
        writer.upsert(SessionRecord::started(
            "thread-w",
            "ramharness",
            "C:/sessions/thread-w",
        ));
        writer.finish("thread-w", SessionStatus::Closed, Some(0), 1);
        writer.shutdown();

        let index = SessionIndex::open(dir.path()).await.expect("open index");
        let row = index.get("thread-w").await.expect("get").expect("row");
        assert_eq!(row.status, SessionStatus::Closed);
        assert_eq!(row.event_count, 1);
        index.close().await;
    }

    /// A session once failed to start because its index did not open (2026-12-26).
    #[test]
    fn an_index_that_cannot_open_does_not_stop_the_session_and_is_tried_again() {
        let dir = tempfile::tempdir().expect("tempdir");
        // A folder where the database should be.
        let in_the_way = dir.path().join(INDEX_FILE_NAME);
        std::fs::create_dir(&in_the_way).expect("folder");
        let ends = IndexWriter::spawn(dir.path()).expect("spawn writer");
        ends.upsert(SessionRecord::started("thread-e", "ramharness", "dir"));
        ends.shutdown();

        let writer = IndexWriter::spawn(dir.path()).expect("spawn writer");
        writer.upsert(SessionRecord::started("thread-l", "ramharness", "dir"));
        std::thread::sleep(Duration::from_millis(1500));
        std::fs::remove_dir(&in_the_way).expect("remove folder");
        std::thread::sleep(REOPEN_AFTER + Duration::from_secs(2));
        writer.shutdown();

        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let row = runtime.block_on(async {
            let index = SessionIndex::open(dir.path()).await.expect("open index");
            index.get("thread-l").await.expect("get")
        });
        assert!(row.is_some());
    }
}
