use std::path::PathBuf;

use uuid::Uuid;

use super::json_dir::JsonDir;
use crate::test_suite::TestSuite;

/// One `<uuid>.json` file per test suite in `dir`.
pub struct TestSuiteStore {
    dir: JsonDir,
}

impl TestSuiteStore {
    pub fn new(dir: PathBuf) -> anyhow::Result<Self> {
        Ok(Self {
            dir: JsonDir::new(dir)?,
        })
    }

    /// Sorted by name, case-insensitively. Each file loads on its own, so an
    /// unreadable one is skipped with a warning.
    pub fn load_all(&self) -> anyhow::Result<Vec<TestSuite>> {
        let mut suites: Vec<TestSuite> = self.dir.load_all()?;
        suites.sort_by_cached_key(|suite| suite.name.to_lowercase());
        Ok(suites)
    }

    pub fn save(&self, suite: &TestSuite) -> anyhow::Result<()> {
        self.dir.save(suite.id, suite)
    }

    pub fn delete(&self, id: Uuid) -> anyhow::Result<()> {
        self.dir.delete(id)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::{
        store::test_support::{TempDir, file_names},
        test_suite::{LoadEndpoint, LoadTest, RequestRef, Step, SuiteKind, SuiteType},
    };

    fn setup() -> (TempDir, TestSuiteStore) {
        let dir = TempDir::new();
        let store = TestSuiteStore::new(dir.path().to_path_buf()).unwrap();
        (dir, store)
    }

    fn request_ref() -> RequestRef {
        RequestRef {
            collection_id: Uuid::new_v4(),
            request_id: Uuid::new_v4(),
        }
    }

    fn api_suite(name: &str) -> TestSuite {
        let mut suite = TestSuite::new(name, Some(Uuid::new_v4()), SuiteKind::new(SuiteType::Api));
        if let SuiteKind::Api(api) = &mut suite.kind {
            api.steps.push(Step::new(request_ref()));
            api.options.repeat = 3;
        }
        suite
    }

    fn load_test(name: &str) -> TestSuite {
        let mut endpoint = LoadEndpoint::new(request_ref());
        endpoint.weight = 4;
        let load = LoadTest {
            endpoints: vec![endpoint],
            ..LoadTest::default()
        };
        TestSuite::new(name, None, SuiteKind::Load(load))
    }

    #[test]
    fn save_then_load_round_trips() {
        let (dir, store) = setup();
        let api = api_suite("Smoke");
        let load = load_test("Checkout load");
        store.save(&api).unwrap();
        store.save(&load).unwrap();

        let mut expected = vec![format!("{}.json", api.id), format!("{}.json", load.id)];
        expected.sort();
        assert_eq!(file_names(dir.path()), expected);
        assert_eq!(store.load_all().unwrap(), [load, api]);
    }

    #[test]
    fn load_all_sorts_by_name_case_insensitively() {
        let (_dir, store) = setup();
        for name in ["smoke", "Auth", "load"] {
            store.save(&api_suite(name)).unwrap();
        }
        let loaded = store.load_all().unwrap();
        let names: Vec<_> = loaded.iter().map(|suite| suite.name.as_str()).collect();
        assert_eq!(names, ["Auth", "load", "smoke"]);
    }

    #[test]
    fn a_corrupt_file_is_skipped_and_kept() {
        let (dir, store) = setup();
        let valid = api_suite("Smoke");
        store.save(&valid).unwrap();
        let corrupt = dir.path().join(format!("{}.json", Uuid::new_v4()));
        fs::write(&corrupt, "{ not json").unwrap();
        let unknown_check = dir.path().join(format!("{}.json", Uuid::new_v4()));
        let json = serde_json::json!({
            "id": Uuid::new_v4(),
            "name": "From a newer version",
            "kind": {"type": "api", "steps": [{
                "id": Uuid::new_v4(),
                "request": request_ref(),
                "checks": [{"Status": 200}],
            }]},
        });
        fs::write(&unknown_check, json.to_string()).unwrap();

        assert_eq!(store.load_all().unwrap(), [valid]);
        assert!(corrupt.exists());
        assert!(unknown_check.exists());
    }

    #[test]
    fn delete_removes_file_and_ignores_unknown_id() {
        let (dir, store) = setup();
        let suite = api_suite("Smoke");
        store.save(&suite).unwrap();

        store.delete(suite.id).unwrap();
        assert!(file_names(dir.path()).is_empty());
        store.delete(Uuid::new_v4()).unwrap();
    }
}
