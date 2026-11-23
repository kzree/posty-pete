//! Getting a load test ready to run: requests resolved once, load clamped
//! to the caps.

use std::{fmt, time::Duration};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    http,
    request::{HttpMethod, Request},
    settings::RequestSettings,
    test_suite::{
        LoadModel, LoadTest, RequestRef, RunContext, RunDuration, RunVariables, Thresholds,
    },
};

/// How often the requests-per-second scheduler compares the achieved rate
/// with the target.
const RATE_WINDOW: Duration = Duration::from_secs(1);

/// What the Requests settings allow a load test.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoadLimits {
    pub max_virtual_users: u32,
    pub max_requests_per_second: u32,
    /// Used when the test has no timeout of its own; `None` means none.
    pub timeout: Option<Duration>,
}

impl LoadLimits {
    pub fn from_settings(settings: &RequestSettings) -> Self {
        Self {
            max_virtual_users: settings.load_max_virtual_users(),
            max_requests_per_second: settings.load_max_requests_per_second(),
            timeout: settings.timeout(),
        }
    }

    /// The cap for `load`'s kind (at least 1), and how it's clamped if it
    /// asks for more.
    pub fn cap_for(&self, load: LoadModel) -> (u32, Option<Clamped>) {
        let cap = if load.is_users() {
            self.max_virtual_users
        } else {
            self.max_requests_per_second
        }
        .max(1);
        let requested = load.amount();
        (cap, (requested > cap).then_some(Clamped { requested, cap }))
    }
}

/// The test asked for more users or requests per second than the settings
/// allow, so it runs at the cap.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Clamped {
    pub requested: u32,
    pub cap: u32,
}

/// Why a load test can't start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadStartError {
    NoEndpoints,
    /// These endpoints' saved requests were deleted.
    MissingRequests(Vec<Uuid>),
    InvalidRequest {
        endpoint_id: Uuid,
        name: String,
        message: String,
    },
    /// Zero virtual users or requests per second.
    NoLoad(LoadModel),
    /// A fixed duration of 0 seconds.
    NoDuration,
}

impl fmt::Display for LoadStartError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoEndpoints => f.write_str("Add an endpoint to run the load test."),
            Self::MissingRequests(ids) if ids.len() == 1 => {
                f.write_str("An endpoint's request was deleted. Remove it or pick another request.")
            }
            Self::MissingRequests(ids) => write!(
                f,
                "{} endpoints' requests were deleted. Remove them or pick other requests.",
                ids.len()
            ),
            Self::InvalidRequest { name, message, .. } => {
                write!(f, "“{name}” can't be sent: {message}")
            }
            Self::NoLoad(LoadModel::VirtualUsers(_)) => f.write_str("Set at least 1 virtual user."),
            Self::NoLoad(LoadModel::RequestsPerSecond(_)) => {
                f.write_str("Set at least 1 request per second.")
            }
            Self::NoDuration => f.write_str("Set a duration of at least 1 second."),
        }
    }
}

impl std::error::Error for LoadStartError {}

/// A load test ready to run, as it was when prepared.
#[derive(Debug)]
pub struct LoadPlan {
    pub(super) client: reqwest::Client,
    pub(super) endpoints: Vec<PlannedEndpoint>,
    pub(super) load: LoadModel,
    pub(super) clamped: Option<Clamped>,
    pub(super) duration: Option<Duration>,
    pub(super) timeout: Option<Duration>,
    /// The test's; endpoints may override them.
    pub(super) thresholds: Thresholds,
    /// Requests in flight at once with requests per second: the users cap.
    pub(super) max_in_flight: u32,
    pub(super) rate_window: Duration,
}

#[derive(Debug)]
pub struct PlannedEndpoint {
    pub id: Uuid,
    /// The saved request's name.
    pub name: String,
    pub method: HttpMethod,
    /// Where requests go, `host` or `host:port`.
    pub host: String,
    pub request: RequestRef,
    /// At least 1.
    pub weight: u32,
    /// Overrides on top of the test's.
    pub thresholds: Option<Thresholds>,
    template: Template,
}

#[derive(Debug)]
enum Template {
    /// Cloned for each request.
    Cloned(reqwest::Request),
    /// Its body is a stream (multipart), so it's built for each request.
    Rebuilt(Request),
}

impl LoadPlan {
    /// Resolves every endpoint's request like an API step (environment,
    /// inherited auth; no run variables) and clamps the load to `limits`.
    /// `client` is the settings' client; requests share its connections.
    pub fn prepare(
        client: reqwest::Client,
        test: &LoadTest,
        context: &RunContext,
        limits: LoadLimits,
    ) -> Result<Self, LoadStartError> {
        if test.endpoints.is_empty() {
            return Err(LoadStartError::NoEndpoints);
        }
        let (load, clamped) = clamp(test.load, limits)?;
        let duration = match test.duration {
            RunDuration::Fixed(0) => return Err(LoadStartError::NoDuration),
            RunDuration::Fixed(secs) => Some(Duration::from_secs(secs.into())),
            RunDuration::Indefinite => None,
        };
        let timeout = match test.timeout_ms {
            Some(ms) if ms > 0 => Some(Duration::from_millis(ms.into())),
            _ => limits.timeout,
        };
        let no_variables = RunVariables::new();
        let mut missing = Vec::new();
        let mut endpoints = Vec::with_capacity(test.endpoints.len());
        for endpoint in &test.endpoints {
            let Some((name, request)) = context.resolve(endpoint.request, &no_variables) else {
                missing.push(endpoint.id);
                continue;
            };
            let invalid = |message: String| LoadStartError::InvalidRequest {
                endpoint_id: endpoint.id,
                name: name.to_owned(),
                message,
            };
            let mut built = http::build_request(&client, request.clone())
                .map_err(|error| invalid(format!("{error:#}")))?;
            *built.timeout_mut() = timeout;
            let url = built.url();
            let host = match (url.host_str(), url.port()) {
                (Some(host), Some(port)) => format!("{host}:{port}"),
                (Some(host), None) => host.to_owned(),
                (None, _) => return Err(invalid("the URL has no host".into())),
            };
            let method = request.method;
            let template = match built.try_clone() {
                Some(_) => Template::Cloned(built),
                None => Template::Rebuilt(request),
            };
            endpoints.push(PlannedEndpoint {
                id: endpoint.id,
                name: name.to_owned(),
                method,
                host,
                request: endpoint.request,
                weight: endpoint.weight.max(1),
                thresholds: endpoint.thresholds,
                template,
            });
        }
        if !missing.is_empty() {
            return Err(LoadStartError::MissingRequests(missing));
        }
        Ok(Self {
            client,
            endpoints,
            load,
            clamped,
            duration,
            timeout,
            thresholds: test.thresholds,
            max_in_flight: limits.max_virtual_users.max(1),
            rate_window: RATE_WINDOW,
        })
    }

    /// In the test's order; samples refer to them by index.
    pub fn endpoints(&self) -> &[PlannedEndpoint] {
        &self.endpoints
    }

    /// The load it runs with, after clamping.
    pub fn load(&self) -> LoadModel {
        self.load
    }

    pub fn clamped(&self) -> Option<Clamped> {
        self.clamped
    }

    /// `None`: until stopped.
    pub fn duration(&self) -> Option<Duration> {
        self.duration
    }

    /// Each request's, from the test or the Requests setting.
    pub fn timeout(&self) -> Option<Duration> {
        self.timeout
    }

    /// The test's, for the total and endpoints without overrides.
    pub fn thresholds(&self) -> Thresholds {
        self.thresholds
    }
}

impl PlannedEndpoint {
    /// A fresh copy of the resolved request.
    pub(super) fn request(
        &self,
        client: &reqwest::Client,
        timeout: Option<Duration>,
    ) -> anyhow::Result<reqwest::Request> {
        match &self.template {
            Template::Cloned(request) => Ok(request
                .try_clone()
                .expect("the template was cloned when prepared")),
            Template::Rebuilt(request) => {
                let mut built = http::build_request(client, request.clone())?;
                *built.timeout_mut() = timeout;
                Ok(built)
            }
        }
    }
}

fn clamp(
    load: LoadModel,
    limits: LoadLimits,
) -> Result<(LoadModel, Option<Clamped>), LoadStartError> {
    if load.amount() == 0 {
        return Err(LoadStartError::NoLoad(load));
    }
    let (cap, clamped) = limits.cap_for(load);
    Ok(match clamped {
        Some(clamped) => (load.with_amount(cap), Some(clamped)),
        None => (load, None),
    })
}
