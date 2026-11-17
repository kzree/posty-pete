use std::{path::Path, time::Duration};

use chrono::{DateTime, Utc};
use rusqlite::{Connection, Row, params};

use crate::{
    history::{HistoryRecord, HistoryRequest, HistorySummary, Outcome},
    request::HttpMethod,
};

/// Run in order on databases whose `user_version` is below their position + 1.
const MIGRATIONS: &[&str] = &[
    "ALTER TABLE history ADD COLUMN omitted_body_size INTEGER;",
    super::test_runs::CREATE_TABLE,
];

pub struct HistoryStore {
    pub(super) conn: Connection,
}

impl HistoryStore {
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }

        Self::init(Connection::open(path)?)
    }

    #[cfg(test)]
    pub fn open_in_memory() -> anyhow::Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> anyhow::Result<Self> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             CREATE TABLE IF NOT EXISTS history (
                 id         INTEGER PRIMARY KEY,
                 sent_at    INTEGER NOT NULL,
                 method     TEXT NOT NULL,
                 url        TEXT NOT NULL,
                 status     INTEGER,
                 elapsed_ms INTEGER,
                 request    TEXT NOT NULL
             );
             CREATE INDEX IF NOT EXISTS history_sent_at ON history(sent_at DESC);",
        )?;
        migrate(&conn)?;
        Ok(Self { conn })
    }

    pub fn get(&self, id: i64) -> anyhow::Result<Option<HistoryRequest>> {
        let mut stmt = self
            .conn
            .prepare("SELECT request, omitted_body_size FROM history WHERE id = ?1")?;
        let mut rows = stmt.query([id])?;
        let Some(row) = rows.next()? else {
            return Ok(None);
        };
        let request_json: String = row.get(0)?;
        let omitted_body_size: Option<i64> = row.get(1)?;
        Ok(Some(HistoryRequest {
            request: serde_json::from_str(&request_json)?,
            omitted_body_size: omitted_body_size.map(|size| size.max(0) as u64),
        }))
    }

    pub fn insert(&self, record: &HistoryRecord) -> anyhow::Result<HistorySummary> {
        let HistoryRequest {
            request,
            omitted_body_size,
        } = &record.request;
        let (status, elapsed_ms) = match record.outcome {
            Some(outcome) => (
                Some(outcome.status),
                Some(i64::try_from(outcome.elapsed.as_millis()).unwrap_or(i64::MAX)),
            ),
            None => (None, None),
        };
        self.conn.execute(
            "INSERT INTO history
                 (sent_at, method, url, status, elapsed_ms, request, omitted_body_size)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                record.sent_at.timestamp_millis(),
                request.method.as_str(),
                request.url,
                status,
                elapsed_ms,
                serde_json::to_string(request)?,
                omitted_body_size.map(|size| i64::try_from(size).unwrap_or(i64::MAX)),
            ],
        )?;

        Ok(HistorySummary {
            id: self.conn.last_insert_rowid(),
            sent_at: record.sent_at,
            method: request.method,
            url: request.url.clone(),
            outcome: record.outcome,
        })
    }

    /// Newest first. Rows that can't be decoded are skipped with a warning.
    pub fn since(&self, cutoff: DateTime<Utc>) -> anyhow::Result<Vec<HistorySummary>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, sent_at, method, url, status, elapsed_ms FROM history
             WHERE sent_at >= ?1
             ORDER BY sent_at DESC, id DESC",
        )?;
        let rows = stmt.query_map([cutoff.timestamp_millis()], RawRow::read)?;

        Ok(rows
            .filter_map(|row| match row {
                Ok(row) => row.into_summary(),
                Err(e) => {
                    tracing::warn!("skipping unreadable history row: {e}");
                    None
                }
            })
            .collect())
    }

    /// Returns `false` if there was no entry with this id.
    pub fn delete(&self, id: i64) -> anyhow::Result<bool> {
        Ok(self
            .conn
            .execute("DELETE FROM history WHERE id = ?1", [id])?
            > 0)
    }

    pub fn clear(&self) -> anyhow::Result<usize> {
        Ok(self.conn.execute("DELETE FROM history", [])?)
    }

    /// Drops entries and test runs older than `cutoff` and loads the
    /// remaining entries. A failed prune is only logged.
    pub fn prune_and_load(&self, cutoff: DateTime<Utc>) -> anyhow::Result<Vec<HistorySummary>> {
        if let Err(e) = self.prune(cutoff) {
            tracing::warn!("failed to prune history: {e:#}");
        }
        if let Err(e) = self.prune_test_runs(cutoff) {
            tracing::warn!("failed to prune test runs: {e:#}");
        }
        self.since(cutoff)
    }

    pub fn prune(&self, cutoff: DateTime<Utc>) -> anyhow::Result<usize> {
        Ok(self.conn.execute(
            "DELETE FROM history WHERE sent_at < ?1",
            [cutoff.timestamp_millis()],
        )?)
    }
}

fn migrate(conn: &Connection) -> anyhow::Result<()> {
    let version: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    for (index, sql) in MIGRATIONS.iter().enumerate() {
        let target = index as i64 + 1;
        if version >= target {
            continue;
        }
        let tx = conn.unchecked_transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", target)?;
        tx.commit()?;
    }
    Ok(())
}

struct RawRow {
    id: i64,
    sent_at: i64,
    method: String,
    url: String,
    status: Option<i64>,
    elapsed_ms: Option<i64>,
}

impl RawRow {
    fn read(row: &Row) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            sent_at: row.get(1)?,
            method: row.get(2)?,
            url: row.get(3)?,
            status: row.get(4)?,
            elapsed_ms: row.get(5)?,
        })
    }

    fn into_summary(self) -> Option<HistorySummary> {
        let id = self.id;
        let Some(sent_at) = DateTime::from_timestamp_millis(self.sent_at) else {
            tracing::warn!(id, "skipping history row with invalid timestamp");
            return None;
        };
        let Some(method) = HttpMethod::parse(&self.method) else {
            tracing::warn!(
                id,
                method = self.method,
                "skipping history row with unknown method"
            );
            return None;
        };
        let outcome = match (self.status, self.elapsed_ms) {
            (None, _) => None,
            (Some(status), elapsed_ms) => {
                let Ok(status) = u16::try_from(status) else {
                    tracing::warn!(id, status, "skipping history row with invalid status");
                    return None;
                };
                let elapsed_ms = elapsed_ms.unwrap_or(0).max(0) as u64;
                Some(Outcome {
                    status,
                    elapsed: Duration::from_millis(elapsed_ms),
                })
            }
        };
        Some(HistorySummary {
            id,
            sent_at,
            method,
            url: self.url,
            outcome,
        })
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeDelta;

    use super::*;
    use crate::{
        history::MAX_STORED_BODY_SIZE,
        history::retention_cutoff,
        request::{Auth, Body, KeyValue, RawKind, Request},
        store::test_support::TempDir,
    };

    fn record(sent_at: DateTime<Utc>, url: &str, outcome: Option<Outcome>) -> HistoryRecord {
        HistoryRecord {
            sent_at,
            request: HistoryRequest::capped(&Request {
                method: HttpMethod::Get,
                url: url.into(),
                params: Vec::new(),
                headers: Vec::new(),
                body: Default::default(),
                auth: Default::default(),
            }),
            outcome,
        }
    }

    fn ok(sent_at: DateTime<Utc>, url: &str) -> HistoryRecord {
        let outcome = Outcome {
            status: 200,
            elapsed: Duration::ZERO,
        };
        record(sent_at, url, Some(outcome))
    }

    fn at(rfc3339: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(rfc3339).unwrap().to_utc()
    }

    fn insert_raw(store: &HistoryStore, sent_at: i64, method: &str, status: &str) {
        store
            .conn
            .execute(
                &format!(
                    "INSERT INTO history (sent_at, method, url, status, request)
                     VALUES (?1, '{method}', 'bad', {status}, '{{}}')"
                ),
                [sent_at],
            )
            .unwrap();
    }

    #[test]
    fn insert_and_read_back() {
        let store = HistoryStore::open_in_memory().unwrap();
        let sent_at = at("2026-11-10T12:00:00Z");
        let outcome = Outcome {
            status: 201,
            elapsed: Duration::from_millis(42),
        };
        let inserted = store
            .insert(&record(sent_at, "https://a.test", Some(outcome)))
            .unwrap();

        let entries = store.since(DateTime::UNIX_EPOCH).unwrap();
        assert_eq!(entries.len(), 1);
        let entry = &entries[0];
        assert_eq!(entry.id, inserted.id);
        assert_eq!(entry.sent_at, sent_at);
        assert_eq!(entry.method, HttpMethod::Get);
        assert_eq!(entry.url, "https://a.test");
        assert_eq!(entry.outcome, Some(outcome));
    }

    #[test]
    fn get_returns_the_full_request() {
        let store = HistoryStore::open_in_memory().unwrap();
        let mut sent = ok(at("2026-11-10T12:00:00Z"), "https://a.test");
        sent.request.request.method = HttpMethod::Post;
        sent.request.request.headers = vec![KeyValue {
            enabled: false,
            key: "X-Trace".into(),
            value: "1".into(),
        }];
        sent.request.request.body = Body::Raw {
            kind: RawKind::Json,
            text: r#"{"a":1}"#.into(),
        };
        sent.request.request.auth = Auth::Bearer {
            token: "secret".into(),
        };
        let id = store.insert(&sent).unwrap().id;

        let entry = store.get(id).unwrap().unwrap();
        assert_eq!(entry.omitted_body_size, None);
        let request = entry.request;
        assert_eq!(request.method, HttpMethod::Post);
        assert_eq!(request.url, "https://a.test");
        assert!(matches!(
            request.headers.as_slice(),
            [KeyValue { enabled: false, key, value }] if key == "X-Trace" && value == "1"
        ));
        assert!(matches!(
            &request.body,
            Body::Raw { kind: RawKind::Json, text } if text == r#"{"a":1}"#
        ));
        assert!(matches!(&request.auth, Auth::Bearer { token } if token == "secret"));
    }

    #[test]
    fn get_unknown_id_is_none() {
        let store = HistoryStore::open_in_memory().unwrap();
        assert!(store.get(42).unwrap().is_none());
    }

    #[test]
    fn failed_request_has_no_outcome() {
        let store = HistoryStore::open_in_memory().unwrap();
        store
            .insert(&record(at("2026-11-10T12:00:00Z"), "https://a.test", None))
            .unwrap();

        let entry = &store.since(DateTime::UNIX_EPOCH).unwrap()[0];
        assert_eq!(entry.outcome, None);
    }

    #[test]
    fn since_returns_newest_first_and_respects_cutoff() {
        let store = HistoryStore::open_in_memory().unwrap();
        for (time, url) in [
            ("2026-11-08T12:00:00Z", "old"),
            ("2026-11-10T09:00:00Z", "b"),
            ("2026-11-10T10:00:00Z", "c"),
            ("2026-11-09T12:00:00Z", "a"),
        ] {
            store.insert(&ok(at(time), url)).unwrap();
        }

        let urls: Vec<_> = store
            .since(at("2026-11-09T00:00:00Z"))
            .unwrap()
            .into_iter()
            .map(|e| e.url)
            .collect();
        assert_eq!(urls, ["c", "b", "a"]);
    }

    #[test]
    fn prune_removes_entries_before_cutoff() {
        let store = HistoryStore::open_in_memory().unwrap();
        let now = at("2026-11-10T12:00:00Z");
        store
            .insert(&ok(now - TimeDelta::days(13), "keep"))
            .unwrap();
        store
            .insert(&ok(now - TimeDelta::days(15), "drop"))
            .unwrap();

        assert_eq!(store.prune(retention_cutoff(&now, 14)).unwrap(), 1);
        let entries = store.since(DateTime::UNIX_EPOCH).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].url, "keep");
    }

    #[test]
    fn prune_and_load_prunes_then_loads() {
        let store = HistoryStore::open_in_memory().unwrap();
        let now = at("2026-11-10T12:00:00Z");
        store.insert(&ok(now - TimeDelta::days(1), "keep")).unwrap();
        store
            .insert(&ok(now - TimeDelta::days(15), "drop"))
            .unwrap();

        let entries = store.prune_and_load(retention_cutoff(&now, 14)).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].url, "keep");
        assert_eq!(store.since(DateTime::UNIX_EPOCH).unwrap().len(), 1);
    }

    #[test]
    fn failed_load_is_reported_and_recording_still_works() {
        let dir = TempDir::new();
        let path = dir.path().join("history.db");
        let now = at("2026-11-10T12:00:00Z");
        HistoryStore::open(&path)
            .unwrap()
            .insert(&ok(now, "older"))
            .unwrap();
        // Loading selects `id`, recording doesn't.
        Connection::open(&path)
            .unwrap()
            .execute_batch("ALTER TABLE history RENAME COLUMN id TO entry_id")
            .unwrap();

        let store = HistoryStore::open(&path).unwrap();
        assert!(store.prune_and_load(retention_cutoff(&now, 14)).is_err());
        store.insert(&ok(now, "new")).unwrap();
    }

    #[test]
    fn delete_removes_only_that_entry() {
        let store = HistoryStore::open_in_memory().unwrap();
        let keep = store
            .insert(&ok(at("2026-11-10T11:00:00Z"), "keep"))
            .unwrap();
        let drop = store
            .insert(&ok(at("2026-11-10T12:00:00Z"), "drop"))
            .unwrap();

        assert!(store.delete(drop.id).unwrap());
        let entries = store.since(DateTime::UNIX_EPOCH).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].id, keep.id);
    }

    #[test]
    fn delete_unknown_id_is_false() {
        let store = HistoryStore::open_in_memory().unwrap();
        assert!(!store.delete(42).unwrap());
    }

    #[test]
    fn clear_removes_everything() {
        let store = HistoryStore::open_in_memory().unwrap();
        store.insert(&ok(at("2026-11-09T12:00:00Z"), "a")).unwrap();
        store.insert(&ok(at("2026-11-10T12:00:00Z"), "b")).unwrap();

        assert_eq!(store.clear().unwrap(), 2);
        assert!(store.since(DateTime::UNIX_EPOCH).unwrap().is_empty());
    }

    #[test]
    fn undecodable_rows_are_skipped() {
        let store = HistoryStore::open_in_memory().unwrap();
        let sent_at = at("2026-11-10T12:00:00Z");
        store.insert(&ok(sent_at, "ok")).unwrap();
        let later = sent_at.timestamp_millis() + 1;
        insert_raw(&store, later, "GET", "70000");
        insert_raw(&store, later, "GET", "'not a number'");
        insert_raw(&store, later, "BREW", "200");

        let entries = store.since(DateTime::UNIX_EPOCH).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].url, "ok");
    }

    #[test]
    fn bodies_over_the_cap_are_not_stored() {
        let store = HistoryStore::open_in_memory().unwrap();
        let request = Request {
            method: HttpMethod::Post,
            url: "https://a.test".into(),
            auth: Auth::Bearer {
                token: "secret".into(),
            },
            body: Body::Raw {
                kind: RawKind::Json,
                text: "x".repeat(MAX_STORED_BODY_SIZE as usize + 1).into(),
            },
            ..Request::default()
        };
        let mut sent = ok(at("2026-11-10T12:00:00Z"), "https://a.test");
        sent.request = HistoryRequest::capped(&request);
        let id = store.insert(&sent).unwrap().id;

        let entry = store.get(id).unwrap().unwrap();
        assert_eq!(entry.omitted_body_size, Some(MAX_STORED_BODY_SIZE + 1));
        assert_eq!(
            entry.request,
            Request {
                body: Body::Raw {
                    kind: RawKind::Json,
                    text: Default::default(),
                },
                ..request
            }
        );
    }

    #[test]
    fn rows_from_before_the_body_cap_still_load() {
        let dir = TempDir::new();
        std::fs::create_dir_all(dir.path()).unwrap();
        let path = dir.path().join("history.db");
        let old = Connection::open(&path).unwrap();
        old.execute_batch(
            r#"CREATE TABLE history (
                   id         INTEGER PRIMARY KEY,
                   sent_at    INTEGER NOT NULL,
                   method     TEXT NOT NULL,
                   url        TEXT NOT NULL,
                   status     INTEGER,
                   elapsed_ms INTEGER,
                   request    TEXT NOT NULL
               );
               INSERT INTO history (id, sent_at, method, url, status, elapsed_ms, request)
               VALUES (7, 1762776000000, 'POST', 'https://a.test', 200, 5,
                   '{"method": "Post", "url": "https://a.test", "params": [], "headers": [],
                     "body": {"Raw": {"kind": "Text", "text": "hi"}}, "auth": "None"}');"#,
        )
        .unwrap();
        drop(old);

        let store = HistoryStore::open(&path).unwrap();
        let entry = store.get(7).unwrap().unwrap();
        assert_eq!(entry.omitted_body_size, None);
        assert_eq!(
            entry.request.body,
            Body::Raw {
                kind: RawKind::Text,
                text: "hi".into(),
            }
        );
        assert_eq!(store.since(DateTime::UNIX_EPOCH).unwrap().len(), 1);
        store
            .insert(&ok(at("2026-11-10T12:00:00Z"), "new"))
            .unwrap();
        drop(store);

        // Reopening doesn't run the migration again.
        let store = HistoryStore::open(&path).unwrap();
        assert_eq!(store.since(DateTime::UNIX_EPOCH).unwrap().len(), 2);
    }
}
