//! Test suites: API test suites (ordered steps with checks) and load tests
//! (weighted endpoints under load), standalone or tied to a collection.

use std::{path::PathBuf, sync::Arc};

use serde::{Deserialize, Deserializer, Serialize};
use uuid::Uuid;

use crate::collection::{Collection, SavedRequest};

mod api;
mod edit;
mod format;
mod load;
mod references;
mod run_record;
mod runner;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;

pub use api::*;
pub use edit::{
    add_check, add_endpoint, add_extraction, add_step, create, delete, delete_for_collection,
    detach_orphans, duplicate, duplicate_step, find, modify, modify_step, move_endpoint, move_step,
    remove_check, remove_endpoint, remove_extraction, remove_step, rename, rename_step, set_check,
    set_endpoint_request, set_endpoint_thresholds, set_endpoint_weight, set_extraction,
    set_load_model, set_load_thresholds, set_load_timeout, set_options, set_run_duration,
    set_step_enabled, set_step_request,
};
pub use format::{MAX_RESULT_CHARS, clock_text, duration_text, length_text, load_text, load_unit};
pub use load::{
    Clamped, EndpointStats, Latency, LatencyLevels, LoadEnd, LoadLimits, LoadNotes, LoadPlan,
    LoadProgress, LoadRow, LoadRunInfo, LoadRunRecord, LoadSnapshot, LoadSnapshots, LoadStartError,
    LoadStats, PlannedEndpoint, RateShortfall, RunEndpoint, StoredEndpoint, StoredLatency,
    StoredLoadStats, ThresholdLevel, spawn_load_test,
};
pub use references::{BrokenReference, ReferenceProblem, references};
pub use run_record::{
    ApiRunRecord, MAX_STORED_ITERATIONS, RunHeadline, RunOutcome, RunRecordSummary,
    StoredStepResult, TestRunListing, TestRunRecord,
};
pub use runner::{EnvironmentOverride, RunContext, RunHandle};

pub const NEW_API_SUITE_NAME: &str = "New API test suite";
pub const NEW_LOAD_TEST_NAME: &str = "New load test";
/// Where suites without a collection are listed.
pub const STANDALONE: &str = "Standalone";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TestSuite {
    pub id: Uuid,
    pub name: String,
    /// `None` for a standalone suite.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collection_id: Option<Uuid>,
    pub kind: SuiteKind,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum SuiteKind {
    Api(ApiSuite),
    Load(LoadTest),
}

/// Which kind of suite, without its contents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SuiteType {
    Api,
    Load,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ApiSuite {
    #[serde(default)]
    pub steps: Vec<Step>,
    #[serde(default)]
    pub options: ApiOptions,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub id: Uuid,
    /// `None` shows the request's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub request: RequestRef,
    #[serde(default)]
    pub checks: Vec<Check>,
    #[serde(default)]
    pub extract: Vec<Extraction>,
    #[serde(default = "yes")]
    pub enabled: bool,
}

/// A saved request in a collection, looked up when the suite runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RequestRef {
    pub collection_id: Uuid,
    pub request_id: Uuid,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ApiOptions {
    /// How many times the whole suite runs; 1 is once.
    #[serde(deserialize_with = "at_least_one")]
    pub repeat: u32,
    pub delay_ms: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data_file: Option<PathBuf>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoadTest {
    #[serde(default)]
    pub endpoints: Vec<LoadEndpoint>,
    #[serde(default)]
    pub load: LoadModel,
    #[serde(default)]
    pub duration: RunDuration,
    /// `None` uses the Requests setting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u32>,
    #[serde(default)]
    pub thresholds: Thresholds,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoadEndpoint {
    pub id: Uuid,
    pub request: RequestRef,
    /// Relative share of the requests; at least 1.
    #[serde(default = "one", deserialize_with = "at_least_one")]
    pub weight: u32,
    /// Overrides the test's thresholds for this endpoint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thresholds: Option<Thresholds>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LoadModel {
    VirtualUsers(u32),
    RequestsPerSecond(u32),
}

impl LoadModel {
    pub fn amount(self) -> u32 {
        match self {
            Self::VirtualUsers(n) | Self::RequestsPerSecond(n) => n,
        }
    }

    /// The same kind of load with another amount.
    pub fn with_amount(self, amount: u32) -> Self {
        match self {
            Self::VirtualUsers(_) => Self::VirtualUsers(amount),
            Self::RequestsPerSecond(_) => Self::RequestsPerSecond(amount),
        }
    }

    pub fn is_users(self) -> bool {
        matches!(self, Self::VirtualUsers(_))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RunDuration {
    /// In seconds.
    Fixed(u32),
    /// Until stopped.
    Indefinite,
}

/// Response times, in ms, above which a value is shown as a warning or danger.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Thresholds {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning_ms: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub danger_ms: Option<u32>,
}

fn yes() -> bool {
    true
}

fn one() -> u32 {
    1
}

fn at_least_one<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u32, D::Error> {
    Ok(u32::deserialize(deserializer)?.max(1))
}

impl TestSuite {
    pub fn new(name: impl Into<String>, collection_id: Option<Uuid>, kind: SuiteKind) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            collection_id,
            kind,
        }
    }

    pub fn suite_type(&self) -> SuiteType {
        self.kind.suite_type()
    }

    pub fn api(&self) -> Option<&ApiSuite> {
        match &self.kind {
            SuiteKind::Api(api) => Some(api),
            SuiteKind::Load(_) => None,
        }
    }

    pub fn api_mut(&mut self) -> Option<&mut ApiSuite> {
        match &mut self.kind {
            SuiteKind::Api(api) => Some(api),
            SuiteKind::Load(_) => None,
        }
    }

    pub fn load(&self) -> Option<&LoadTest> {
        match &self.kind {
            SuiteKind::Load(load) => Some(load),
            SuiteKind::Api(_) => None,
        }
    }

    pub fn load_mut(&mut self) -> Option<&mut LoadTest> {
        match &mut self.kind {
            SuiteKind::Load(load) => Some(load),
            SuiteKind::Api(_) => None,
        }
    }

    /// Every step's or endpoint's id and request, in order.
    pub fn requests(&self) -> Vec<(Uuid, RequestRef)> {
        match &self.kind {
            SuiteKind::Api(api) => api.steps.iter().map(|s| (s.id, s.request)).collect(),
            SuiteKind::Load(load) => load.endpoints.iter().map(|e| (e.id, e.request)).collect(),
        }
    }
}

impl SuiteKind {
    pub fn new(suite_type: SuiteType) -> Self {
        match suite_type {
            SuiteType::Api => Self::Api(ApiSuite::default()),
            SuiteType::Load => Self::Load(LoadTest::default()),
        }
    }

    pub fn suite_type(&self) -> SuiteType {
        match self {
            Self::Api(_) => SuiteType::Api,
            Self::Load(_) => SuiteType::Load,
        }
    }
}

impl SuiteType {
    pub fn new_name(self) -> &'static str {
        match self {
            Self::Api => NEW_API_SUITE_NAME,
            Self::Load => NEW_LOAD_TEST_NAME,
        }
    }

    /// How run history stores it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Api => "api",
            Self::Load => "load",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "api" => Some(Self::Api),
            "load" => Some(Self::Load),
            _ => None,
        }
    }
}

impl ApiSuite {
    pub fn step(&self, id: Uuid) -> Option<&Step> {
        self.steps.iter().find(|step| step.id == id)
    }
}

impl Step {
    pub fn new(request: RequestRef) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: None,
            request,
            checks: Vec::new(),
            extract: Vec::new(),
            enabled: true,
        }
    }
}

impl LoadEndpoint {
    pub fn new(request: RequestRef) -> Self {
        Self {
            id: Uuid::new_v4(),
            request,
            weight: 1,
            thresholds: None,
        }
    }
}

impl RequestRef {
    pub fn find<'a>(
        &self,
        collections: &'a [Arc<Collection>],
    ) -> Option<(&'a Collection, &'a SavedRequest)> {
        let collection = collections.iter().find(|c| c.id == self.collection_id)?;
        let saved = collection.find_request(self.request_id)?;
        Some((collection, saved))
    }
}

impl Default for ApiOptions {
    fn default() -> Self {
        Self {
            repeat: 1,
            delay_ms: 0,
            data_file: None,
        }
    }
}

impl Default for LoadModel {
    fn default() -> Self {
        Self::VirtualUsers(10)
    }
}

impl Default for RunDuration {
    fn default() -> Self {
        Self::Fixed(60)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{test_support::request_ref, *};

    fn round_trip(suite: &TestSuite) -> TestSuite {
        serde_json::from_str(&serde_json::to_string(suite).unwrap()).unwrap()
    }

    #[test]
    fn api_suite_round_trips() {
        let mut step = Step::new(request_ref());
        step.name = Some("Log in".into());
        step.enabled = false;
        step.extract = vec![
            Extraction::new(
                "token",
                ExtractSource::JsonPath {
                    path: "$.token".into(),
                },
            ),
            Extraction::new("code", ExtractSource::Status),
            Extraction::new("later", ExtractSource::Unknown(json!({"type": "cookie"}))),
        ];
        let suite = TestSuite::new(
            "Smoke",
            Some(Uuid::new_v4()),
            SuiteKind::Api(ApiSuite {
                steps: vec![step, Step::new(request_ref())],
                options: ApiOptions {
                    repeat: 3,
                    delay_ms: 250,
                    data_file: Some(PathBuf::from("/tmp/users.csv")),
                },
            }),
        );
        assert_eq!(round_trip(&suite), suite);
    }

    #[test]
    fn checks_in_a_suite_round_trip() {
        let mut step = Step::new(request_ref());
        step.checks = vec![
            Check::StatusClass {
                class: crate::response::StatusClass::Success,
            },
            Check::HeaderContains {
                name: "Content-Type".into(),
                value: "json".into(),
            },
            Check::JsonEquals {
                path: "$.data.id".into(),
                value: json!(42),
            },
            Check::Unknown(json!({"type": "added_later", "x": 1})),
        ];
        let suite = TestSuite::new(
            "Checks",
            None,
            SuiteKind::Api(ApiSuite {
                steps: vec![step],
                ..ApiSuite::default()
            }),
        );
        assert_eq!(round_trip(&suite), suite);
        let value = serde_json::to_value(&suite).unwrap();
        assert_eq!(
            value["kind"]["steps"][0]["checks"],
            json!([
                {"type": "status_class", "class": "2xx"},
                {"type": "header_contains", "name": "Content-Type", "value": "json"},
                {"type": "json_equals", "path": "$.data.id", "value": 42},
                {"type": "added_later", "x": 1},
            ])
        );
    }

    #[test]
    fn load_test_round_trips() {
        let mut endpoint = LoadEndpoint::new(request_ref());
        endpoint.weight = 3;
        endpoint.thresholds = Some(Thresholds {
            warning_ms: Some(100),
            danger_ms: None,
        });
        for (load, duration) in [
            (LoadModel::VirtualUsers(50), RunDuration::Fixed(30)),
            (LoadModel::RequestsPerSecond(200), RunDuration::Indefinite),
        ] {
            let suite = TestSuite::new(
                "Load",
                None,
                SuiteKind::Load(LoadTest {
                    endpoints: vec![endpoint.clone(), LoadEndpoint::new(request_ref())],
                    load,
                    duration,
                    timeout_ms: Some(5_000),
                    thresholds: Thresholds {
                        warning_ms: Some(200),
                        danger_ms: Some(500),
                    },
                }),
            );
            assert_eq!(round_trip(&suite), suite);
        }
    }

    #[test]
    fn serialized_shape() {
        let reference = request_ref();
        let mut suite = TestSuite::new("Load", None, SuiteKind::new(SuiteType::Load));
        let load = suite.load_mut().unwrap();
        load.endpoints.push(LoadEndpoint::new(reference));
        let endpoint_id = load.endpoints[0].id;
        assert_eq!(
            serde_json::to_value(&suite).unwrap(),
            json!({
                "id": suite.id,
                "name": "Load",
                "kind": {
                    "type": "load",
                    "endpoints": [{"id": endpoint_id, "request": reference, "weight": 1}],
                    "load": {"VirtualUsers": 10},
                    "duration": {"Fixed": 60},
                    "thresholds": {},
                },
            })
        );
        let api = TestSuite::new("API", None, SuiteKind::new(SuiteType::Api));
        assert_eq!(
            serde_json::to_value(&api).unwrap()["kind"],
            json!({"type": "api", "steps": [], "options": {"repeat": 1, "delay_ms": 0}})
        );
    }

    #[test]
    fn missing_fields_get_defaults() {
        let reference = request_ref();
        let id = Uuid::new_v4();
        let api: TestSuite = serde_json::from_value(json!({
            "id": id,
            "name": "API",
            "kind": {"type": "api", "steps": [{"id": id, "request": reference}]},
            "added_later": true,
        }))
        .unwrap();
        assert_eq!(api.collection_id, None);
        let SuiteKind::Api(api) = api.kind else {
            panic!("expected an API suite")
        };
        assert_eq!(api.options, ApiOptions::default());
        assert_eq!(
            api.steps,
            vec![Step {
                id,
                ..Step::new(reference)
            }]
        );

        let load: TestSuite = serde_json::from_value(json!({
            "id": id,
            "name": "Load",
            "kind": {"type": "load", "endpoints": [{"id": id, "request": reference}]},
        }))
        .unwrap();
        assert_eq!(
            load.kind,
            SuiteKind::Load(LoadTest {
                endpoints: vec![LoadEndpoint {
                    id,
                    ..LoadEndpoint::new(reference)
                }],
                ..LoadTest::default()
            })
        );
    }

    #[test]
    fn zero_weight_and_repeat_become_one() {
        let reference = request_ref();
        let endpoint: LoadEndpoint = serde_json::from_value(
            json!({"id": Uuid::new_v4(), "request": reference, "weight": 0}),
        )
        .unwrap();
        assert_eq!(endpoint.weight, 1);
        let options: ApiOptions = serde_json::from_value(json!({"repeat": 0})).unwrap();
        assert_eq!(options.repeat, 1);
    }

    #[test]
    fn requests_lists_steps_and_endpoints() {
        let (a, b) = (request_ref(), request_ref());
        let steps = vec![Step::new(a), Step::new(b)];
        let ids: Vec<_> = steps.iter().map(|s| (s.id, s.request)).collect();
        let api = TestSuite::new(
            "API",
            None,
            SuiteKind::Api(ApiSuite {
                steps,
                ..ApiSuite::default()
            }),
        );
        assert_eq!(api.requests(), ids);
        assert_eq!(api.suite_type(), SuiteType::Api);

        let endpoint = LoadEndpoint::new(a);
        let load = TestSuite::new(
            "Load",
            None,
            SuiteKind::Load(LoadTest {
                endpoints: vec![endpoint.clone()],
                ..LoadTest::default()
            }),
        );
        assert_eq!(load.requests(), vec![(endpoint.id, a)]);
        assert_eq!(load.suite_type(), SuiteType::Load);
    }

    #[test]
    fn request_ref_finds_the_saved_request() {
        let mut collection = Collection::new("API");
        let saved = SavedRequest::new("Get", Default::default());
        let request_id = saved.id;
        collection
            .items
            .push(crate::collection::Item::Request(saved));
        let collection_id = collection.id;
        let collections = vec![Arc::new(collection)];

        let found = RequestRef {
            collection_id,
            request_id,
        }
        .find(&collections)
        .unwrap();
        assert_eq!((found.0.id, found.1.id), (collection_id, request_id));
        assert!(
            RequestRef {
                collection_id: Uuid::new_v4(),
                request_id,
            }
            .find(&collections)
            .is_none()
        );
        assert!(
            RequestRef {
                collection_id,
                request_id: Uuid::new_v4(),
            }
            .find(&collections)
            .is_none()
        );
    }
}
