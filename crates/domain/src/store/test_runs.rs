//! Test run history, in the history database's `test_runs` table.

use std::time::Duration;

use chrono::{DateTime, Utc};
use rusqlite::{Row, params, params_from_iter};
use uuid::Uuid;

use super::history::HistoryStore;
use crate::test_suite::{
    RunHeadline, RunOutcome, RunRecordSummary, SuiteType, Tally, TestRunListing, TestRunRecord,
};

/// A history database migration. `kind` tells API runs from load runs,
/// whose summaries have their own formats.
pub(super) const CREATE_TABLE: &str = "
    CREATE TABLE test_runs (
        id          INTEGER PRIMARY KEY,
        suite_id    TEXT NOT NULL,
        kind        TEXT NOT NULL,
        started_at  INTEGER NOT NULL,
        finished_at INTEGER NOT NULL,
        outcome     TEXT NOT NULL,
        summary     TEXT NOT NULL
    );
    CREATE INDEX test_runs_suite ON test_runs(suite_id, started_at DESC);
    CREATE INDEX test_runs_started_at ON test_runs(started_at);";

/// SQLite's default limit on `?` parameters is far higher; this keeps
/// statements small.
const DELETE_CHUNK: usize = 500;

/// The columns [`RunColumns::read`] reads, first in a query.
const RUN_COLUMNS: &str = "id, suite_id, kind, started_at, finished_at, outcome";

impl HistoryStore {
    pub fn insert_test_run(&self, record: &TestRunRecord) -> anyhow::Result<TestRunListing> {
        let summary = match &record.summary {
            RunRecordSummary::Api(api) => serde_json::to_string(api)?,
            RunRecordSummary::Load(load) => serde_json::to_string(load)?,
        };
        let kind = record.summary.kind();
        self.conn.execute(
            "INSERT INTO test_runs (suite_id, kind, started_at, finished_at, outcome, summary)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                record.suite_id.to_string(),
                kind.as_str(),
                record.started_at.timestamp_millis(),
                record.finished_at.timestamp_millis(),
                record.outcome.as_str(),
                summary,
            ],
        )?;
        Ok(TestRunListing {
            id: self.conn.last_insert_rowid(),
            suite_id: record.suite_id,
            kind,
            started_at: record.started_at,
            finished_at: record.finished_at,
            outcome: record.outcome,
            headline: Some(record.summary.headline()),
            duration: Some(record.summary.duration()),
        })
    }

    /// The suite's runs, newest first. Rows that can't be decoded are
    /// skipped with a warning.
    pub fn test_runs(&self, suite_id: Uuid) -> anyhow::Result<Vec<TestRunListing>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {RUN_COLUMNS},
                    json_extract(summary, '$.tally') AS tally,
                    json_extract(summary, '$.duration_ms') AS duration_ms,
                    json_extract(summary, '$.total.requests') AS requests,
                    json_extract(summary, '$.total.requests_per_second') AS requests_per_second
             FROM test_runs WHERE suite_id = ?1
             ORDER BY started_at DESC, id DESC"
        ))?;
        let rows = stmt.query_map([suite_id.to_string()], RawListing::read)?;
        Ok(rows
            .filter_map(|row| match row {
                Ok(row) => row.into_listing(),
                Err(e) => {
                    tracing::warn!("skipping unreadable test run: {e}");
                    None
                }
            })
            .collect())
    }

    /// `None` if there's no run with this id, or it can't be decoded.
    pub fn test_run(&self, id: i64) -> anyhow::Result<Option<TestRunRecord>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {RUN_COLUMNS}, summary FROM test_runs WHERE id = ?1"
        ))?;
        let mut rows = stmt.query([id])?;
        let Some(row) = rows.next()? else {
            return Ok(None);
        };
        let Some(run) = RunColumns::read(row)?.decode() else {
            return Ok(None);
        };
        let summary: String = row.get("summary")?;
        let summary = match run.kind {
            SuiteType::Api => RunRecordSummary::Api(serde_json::from_str(&summary)?),
            SuiteType::Load => RunRecordSummary::Load(serde_json::from_str(&summary)?),
        };
        Ok(Some(TestRunRecord {
            suite_id: run.suite_id,
            started_at: run.started_at,
            finished_at: run.finished_at,
            outcome: run.outcome,
            summary,
        }))
    }

    /// Deletes the runs of these suites, for when they're deleted.
    pub fn delete_test_runs(&self, suite_ids: &[Uuid]) -> anyhow::Result<usize> {
        let mut deleted = 0;
        for chunk in suite_ids.chunks(DELETE_CHUNK) {
            let placeholders = vec!["?"; chunk.len()].join(", ");
            deleted += self.conn.execute(
                &format!("DELETE FROM test_runs WHERE suite_id IN ({placeholders})"),
                params_from_iter(chunk.iter().map(Uuid::to_string)),
            )?;
        }
        Ok(deleted)
    }

    pub fn clear_test_runs(&self) -> anyhow::Result<usize> {
        Ok(self.conn.execute("DELETE FROM test_runs", [])?)
    }

    pub fn prune_test_runs(&self, cutoff: DateTime<Utc>) -> anyhow::Result<usize> {
        Ok(self.conn.execute(
            "DELETE FROM test_runs WHERE started_at < ?1",
            [cutoff.timestamp_millis()],
        )?)
    }
}

/// The [`RUN_COLUMNS`] of a `test_runs` row, as stored.
struct RunColumns {
    id: i64,
    suite_id: String,
    kind: String,
    started_at: i64,
    finished_at: i64,
    outcome: String,
}

/// [`RunColumns`] decoded.
struct Run {
    id: i64,
    suite_id: Uuid,
    kind: SuiteType,
    started_at: DateTime<Utc>,
    finished_at: DateTime<Utc>,
    outcome: RunOutcome,
}

impl RunColumns {
    fn read(row: &Row) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get("id")?,
            suite_id: row.get("suite_id")?,
            kind: row.get("kind")?,
            started_at: row.get("started_at")?,
            finished_at: row.get("finished_at")?,
            outcome: row.get("outcome")?,
        })
    }

    /// `None`, with a warning, if a column doesn't decode.
    fn decode(self) -> Option<Run> {
        let id = self.id;
        let decoded = (|| {
            Some(Run {
                id,
                suite_id: Uuid::parse_str(&self.suite_id).ok()?,
                kind: SuiteType::parse(&self.kind)?,
                started_at: DateTime::from_timestamp_millis(self.started_at)?,
                finished_at: DateTime::from_timestamp_millis(self.finished_at)?,
                outcome: RunOutcome::parse(&self.outcome)?,
            })
        })();
        if decoded.is_none() {
            tracing::warn!(id, "skipping undecodable test run");
        }
        decoded
    }
}

/// A row of [`HistoryStore::test_runs`]: the run, plus what the summary
/// says for the list: an API run's tally JSON, the duration, and a load
/// run's total requests and rate.
struct RawListing {
    run: RunColumns,
    tally: Option<String>,
    duration_ms: Option<i64>,
    requests: Option<i64>,
    requests_per_second: Option<f64>,
}

impl RawListing {
    fn read(row: &Row) -> rusqlite::Result<Self> {
        Ok(Self {
            run: RunColumns::read(row)?,
            tally: row.get("tally")?,
            duration_ms: row.get("duration_ms")?,
            requests: row.get("requests")?,
            requests_per_second: row.get("requests_per_second")?,
        })
    }

    fn into_listing(self) -> Option<TestRunListing> {
        let run = self.run.decode()?;
        let headline = match run.kind {
            SuiteType::Api => self
                .tally
                .as_deref()
                .and_then(|json| serde_json::from_str::<Tally>(json).ok())
                .map(RunHeadline::Api),
            SuiteType::Load => self.requests.zip(self.requests_per_second).map(
                |(requests, requests_per_second)| RunHeadline::Load {
                    requests: requests.max(0) as u64,
                    requests_per_second,
                },
            ),
        };
        Some(TestRunListing {
            id: run.id,
            suite_id: run.suite_id,
            kind: run.kind,
            started_at: run.started_at,
            finished_at: run.finished_at,
            outcome: run.outcome,
            headline,
            duration: self
                .duration_ms
                .map(|ms| Duration::from_millis(ms.max(0) as u64)),
        })
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeDelta;
    use rusqlite::Connection;

    use super::*;
    use crate::{
        history::{HistoryRecord, HistoryRequest, retention_cutoff},
        request::Request,
        store::test_support::TempDir,
        test_suite::{
            StepState,
            test_support::{
                API_RUN_RECORD_V1, LOAD_RUN_RECORD_V1, api_run_record, load_run_record,
                stored_result, tally,
            },
        },
    };

    fn at(rfc3339: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(rfc3339).unwrap().to_utc()
    }

    fn run(suite_id: Uuid, started_at: DateTime<Utc>) -> TestRunRecord {
        let step_id = Uuid::new_v4();
        let login = stored_result(step_id, "Login", StepState::Passed);
        api_run_record(suite_id, started_at, vec![step_id], vec![vec![login]])
    }

    fn started(store: &HistoryStore, suite_id: Uuid) -> Vec<DateTime<Utc>> {
        store
            .test_runs(suite_id)
            .unwrap()
            .into_iter()
            .map(|run| run.started_at)
            .collect()
    }

    #[test]
    fn insert_and_read_back() {
        let store = HistoryStore::open_in_memory().unwrap();
        let suite = Uuid::new_v4();
        let record = run(suite, at("2026-11-17T12:00:00Z"));
        let inserted = store.insert_test_run(&record).unwrap();

        let listed = store.test_runs(suite).unwrap();
        assert_eq!(listed, vec![inserted.clone()]);
        assert_eq!(listed[0].kind, SuiteType::Api);
        assert_eq!(listed[0].outcome, RunOutcome::Failed);
        assert_eq!(listed[0].headline, Some(RunHeadline::Api(tally(1, 1, 0))));
        assert_eq!(listed[0].duration, Some(Duration::from_millis(800)));
        assert_eq!(store.test_run(inserted.id).unwrap(), Some(record));
        assert_eq!(store.test_run(inserted.id + 1).unwrap(), None);
    }

    #[test]
    fn runs_saved_in_the_first_format_still_load() {
        let store = HistoryStore::open_in_memory().unwrap();
        let suite = Uuid::new_v4();
        store
            .conn
            .execute(
                "INSERT INTO test_runs (suite_id, kind, started_at, finished_at, outcome, summary)
                 VALUES (?1, 'api', 1763380800000, 1763380802000, 'failed', ?2)",
                params![suite.to_string(), API_RUN_RECORD_V1],
            )
            .unwrap();

        let listed = store.test_runs(suite).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].kind, SuiteType::Api);
        assert_eq!(listed[0].outcome, RunOutcome::Failed);
        assert_eq!(listed[0].headline, Some(RunHeadline::Api(tally(2, 3, 1))));
        assert_eq!(listed[0].duration, Some(Duration::from_millis(1234)));

        let record = store.test_run(listed[0].id).unwrap().unwrap();
        let RunRecordSummary::Api(api) = &record.summary else {
            panic!("not an API run");
        };
        assert_eq!(record.started_at, at("2025-11-17T12:00:00Z"));
        assert_eq!(api.results[0].len(), 3);
        assert_eq!(api.results[0][1].status_label(), Some((404, "404".into())));
    }

    #[test]
    fn load_runs_are_listed_with_their_requests_and_read_back() {
        let store = HistoryStore::open_in_memory().unwrap();
        let suite = Uuid::new_v4();
        let api = store
            .insert_test_run(&run(suite, at("2026-11-17T11:00:00Z")))
            .unwrap();
        let record = load_run_record(suite, at("2026-11-17T12:00:00Z"));
        let inserted = store.insert_test_run(&record).unwrap();

        let listed = store.test_runs(suite).unwrap();
        assert_eq!(listed, vec![inserted.clone(), api]);
        assert_eq!(listed[0].kind, SuiteType::Load);
        assert_eq!(listed[0].outcome, RunOutcome::Finished);
        assert_eq!(
            listed[0].headline,
            Some(RunHeadline::Load {
                requests: 400,
                requests_per_second: 13.3,
            })
        );
        assert_eq!(listed[0].duration, Some(Duration::from_millis(30_012)));
        assert_eq!(store.test_run(inserted.id).unwrap(), Some(record));
    }

    #[test]
    fn load_runs_saved_in_the_first_format_still_load() {
        let store = HistoryStore::open_in_memory().unwrap();
        let suite = Uuid::new_v4();
        store
            .conn
            .execute(
                "INSERT INTO test_runs (suite_id, kind, started_at, finished_at, outcome, summary)
                 VALUES (?1, 'load', 1763380800000, 1763380830012, 'cancelled', ?2)",
                params![suite.to_string(), LOAD_RUN_RECORD_V1],
            )
            .unwrap();

        let listed = store.test_runs(suite).unwrap();
        assert_eq!(listed[0].outcome, RunOutcome::Cancelled);
        assert_eq!(
            listed[0].headline,
            Some(RunHeadline::Load {
                requests: 400,
                requests_per_second: 13.3,
            })
        );
        assert_eq!(listed[0].duration, Some(Duration::from_millis(30_012)));
        let record = store.test_run(listed[0].id).unwrap().unwrap();
        let RunRecordSummary::Load(load) = &record.summary else {
            panic!("not a load run");
        };
        assert_eq!(load.endpoints.len(), 2);
        assert_eq!(load.total.timeouts, 4);
    }

    #[test]
    fn runs_are_listed_per_suite_newest_first() {
        let store = HistoryStore::open_in_memory().unwrap();
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        let (early, late) = (at("2026-11-16T12:00:00Z"), at("2026-11-17T12:00:00Z"));
        store.insert_test_run(&run(a, early)).unwrap();
        store.insert_test_run(&run(a, late)).unwrap();
        store.insert_test_run(&run(b, early)).unwrap();

        assert_eq!(started(&store, a), vec![late, early]);
        assert_eq!(started(&store, b), vec![early]);
    }

    #[test]
    fn undecodable_runs_are_skipped() {
        let store = HistoryStore::open_in_memory().unwrap();
        let suite = Uuid::new_v4();
        store
            .insert_test_run(&run(suite, at("2026-11-17T12:00:00Z")))
            .unwrap();
        store
            .conn
            .execute(
                "INSERT INTO test_runs (suite_id, kind, started_at, finished_at, outcome, summary)
                 VALUES (?1, 'api', 0, 0, 'exploded', '{}')",
                [suite.to_string()],
            )
            .unwrap();

        assert_eq!(store.test_runs(suite).unwrap().len(), 1);
    }

    #[test]
    fn deleting_suites_deletes_only_their_runs() {
        let store = HistoryStore::open_in_memory().unwrap();
        let (a, b, keep) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let now = at("2026-11-17T12:00:00Z");
        for suite in [a, a, b, keep] {
            store.insert_test_run(&run(suite, now)).unwrap();
        }

        assert_eq!(store.delete_test_runs(&[a, b]).unwrap(), 3);
        assert!(store.test_runs(a).unwrap().is_empty());
        assert_eq!(store.test_runs(keep).unwrap().len(), 1);
        assert_eq!(store.delete_test_runs(&[]).unwrap(), 0);
    }

    #[test]
    fn prune_removes_runs_started_before_cutoff() {
        let store = HistoryStore::open_in_memory().unwrap();
        let suite = Uuid::new_v4();
        let now = at("2026-11-17T12:00:00Z");
        let keep = now - TimeDelta::days(13);
        store.insert_test_run(&run(suite, keep)).unwrap();
        store
            .insert_test_run(&run(suite, now - TimeDelta::days(15)))
            .unwrap();
        store
            .insert_test_run(&load_run_record(suite, now - TimeDelta::days(15)))
            .unwrap();

        assert_eq!(
            store.prune_test_runs(retention_cutoff(&now, 14)).unwrap(),
            2
        );
        assert_eq!(started(&store, suite), vec![keep]);
    }

    #[test]
    fn prune_and_load_prunes_test_runs_too() {
        let store = HistoryStore::open_in_memory().unwrap();
        let suite = Uuid::new_v4();
        let now = at("2026-11-17T12:00:00Z");
        store
            .insert_test_run(&run(suite, now - TimeDelta::days(15)))
            .unwrap();

        store.prune_and_load(retention_cutoff(&now, 14)).unwrap();
        assert!(store.test_runs(suite).unwrap().is_empty());
    }

    #[test]
    fn clearing_test_runs_keeps_history() {
        let store = HistoryStore::open_in_memory().unwrap();
        let now = at("2026-11-17T12:00:00Z");
        store
            .insert(&HistoryRecord {
                sent_at: now,
                request: HistoryRequest::capped(&Request::default()),
                outcome: None,
            })
            .unwrap();
        store.insert_test_run(&run(Uuid::new_v4(), now)).unwrap();
        store
            .insert_test_run(&load_run_record(Uuid::new_v4(), now))
            .unwrap();

        assert_eq!(store.clear_test_runs().unwrap(), 2);
        assert_eq!(store.since(DateTime::UNIX_EPOCH).unwrap().len(), 1);
    }

    #[test]
    fn a_database_from_before_test_runs_gets_the_table() {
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
                   request    TEXT NOT NULL,
                   omitted_body_size INTEGER
               );
               CREATE INDEX history_sent_at ON history(sent_at DESC);
               INSERT INTO history (id, sent_at, method, url, status, elapsed_ms, request)
               VALUES (7, 1762776000000, 'GET', 'https://a.test', 200, 5,
                   '{"method": "Get", "url": "https://a.test", "params": [], "headers": [],
                     "body": "None", "auth": "None"}');
               PRAGMA user_version = 1;"#,
        )
        .unwrap();
        drop(old);

        let store = HistoryStore::open(&path).unwrap();
        assert_eq!(store.since(DateTime::UNIX_EPOCH).unwrap().len(), 1);
        assert!(store.get(7).unwrap().is_some());
        let suite = Uuid::new_v4();
        store
            .insert_test_run(&run(suite, at("2026-11-17T12:00:00Z")))
            .unwrap();
        drop(store);

        let store = HistoryStore::open(&path).unwrap();
        let version: i64 = store
            .conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, 2);
        assert_eq!(store.test_runs(suite).unwrap().len(), 1);
        let elapsed = Duration::from_millis(5);
        assert_eq!(
            store.since(DateTime::UNIX_EPOCH).unwrap()[0]
                .outcome
                .unwrap()
                .elapsed,
            elapsed
        );
    }
}
