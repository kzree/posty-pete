use std::{
    io::{Read as _, Write as _},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::mpsc as std_mpsc,
    thread,
};

use futures::{StreamExt as _, executor::block_on};

use super::*;
use crate::{
    collection::SavedRequest,
    http::{ClientConfig, ProxyConfig},
    request::{Auth, KeyValue},
    send_error,
    store::test_support::TempDir,
    test_suite::ExtractSource,
};

fn row(key: &str, value: &str) -> KeyValue {
    KeyValue {
        enabled: true,
        key: key.into(),
        value: value.into(),
    }
}

fn client() -> reqwest::Client {
    http::client(&ClientConfig {
        timeout: Some(Duration::from_secs(10)),
        max_redirects: None,
        verify_tls: true,
        proxy: ProxyConfig::Off,
        user_agent: None,
    })
    .unwrap()
}

fn json(body: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    )
}

const OK: &str = "HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok";

/// What the server saw: each request's head, and `CLOSED` when a
/// connection it didn't answer was closed.
const CLOSED: &str = "closed";

/// A loopback server answering each request with `reply(path)`; `None`
/// leaves the connection open without answering.
fn serve(
    reply: impl Fn(&str) -> Option<String> + Send + Sync + 'static,
) -> (SocketAddr, std_mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, rx) = std_mpsc::channel();
    let reply = Arc::new(reply);
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { return };
            let (tx, reply) = (tx.clone(), reply.clone());
            thread::spawn(move || answer(stream, &*reply, &tx));
        }
    });
    (addr, rx)
}

fn answer(
    mut stream: TcpStream,
    reply: &dyn Fn(&str) -> Option<String>,
    tx: &std_mpsc::Sender<String>,
) {
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let mut head = Vec::new();
    let mut buf = [0; 4096];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        match stream.read(&mut buf) {
            Ok(0) | Err(_) => return,
            Ok(n) => head.extend_from_slice(&buf[..n]),
        }
    }
    let head = String::from_utf8_lossy(&head).into_owned();
    let path = head.split_whitespace().nth(1).unwrap_or("").to_owned();
    let _ = tx.send(head);
    match reply(&path) {
        Some(response) => {
            let _ = stream.write_all(response.as_bytes());
        }
        None => {
            while let Ok(1..) = stream.read(&mut buf) {}
            let _ = tx.send(CLOSED.into());
        }
    }
}

/// A collection holding a GET request per path, and their refs.
fn collection(addr: SocketAddr, paths: &[&str]) -> (Collection, Vec<RequestRef>) {
    let mut collection = Collection::new("API");
    collection.variables = vec![row("base", &format!("http://{addr}"))];
    let refs = paths
        .iter()
        .map(|path| {
            let request = Request {
                url: format!("{{{{base}}}}{path}"),
                auth: Auth::Inherit,
                ..Request::default()
            };
            let saved = SavedRequest::new(format!("GET {path}"), request);
            let request_ref = RequestRef {
                collection_id: collection.id,
                request_id: saved.id,
            };
            collection
                .items
                .push(crate::collection::Item::Request(saved));
            request_ref
        })
        .collect();
    (collection, refs)
}

fn context(collection: Collection) -> RunContext {
    RunContext {
        collections: vec![Arc::new(collection)],
        ..RunContext::default()
    }
}

fn suite(steps: Vec<Step>) -> ApiSuite {
    ApiSuite {
        steps,
        ..ApiSuite::default()
    }
}

fn run_all(suite: ApiSuite, context: RunContext) -> Vec<RunEvent> {
    let (handle, events) = spawn_api_run(client(), suite, context);
    let events = block_on(events.collect());
    drop(handle);
    events
}

fn results(events: &[RunEvent]) -> Vec<&StepResult> {
    events
        .iter()
        .filter_map(|event| match event {
            RunEvent::StepFinished(result) => Some(result),
            _ => None,
        })
        .collect()
}

fn finished(events: &[RunEvent]) -> &RunSummary {
    match events.last() {
        Some(RunEvent::Finished(summary)) => summary,
        other => panic!("not finished: {other:?}"),
    }
}

fn heads(rx: &std_mpsc::Receiver<String>) -> Vec<String> {
    rx.try_iter().collect()
}

fn requested(head: &str) -> &str {
    head.split_whitespace().nth(1).unwrap()
}

#[test]
fn steps_run_in_order_and_disabled_ones_are_skipped() {
    let (addr, seen) = serve(|_| Some(OK.into()));
    let (collection, refs) = collection(addr, &["/a", "/b", "/c"]);
    let mut steps: Vec<Step> = refs.into_iter().map(Step::new).collect();
    steps[1].enabled = false;
    steps[2].name = Some("Third".into());
    let ids: Vec<Uuid> = steps.iter().map(|s| s.id).collect();

    let events = run_all(suite(steps), context(collection));

    assert!(matches!(
        events[0],
        RunEvent::Started {
            steps: 3,
            iterations: 1
        }
    ));
    let started: Vec<usize> = events
        .iter()
        .filter_map(|event| match event {
            RunEvent::StepStarted { index, .. } => Some(*index),
            _ => None,
        })
        .collect();
    assert_eq!(started, [0, 2]);
    let results = results(&events);
    let summary: Vec<_> = results
        .iter()
        .map(|r| (r.index, r.step_id, r.name.as_str(), r.state))
        .collect();
    assert_eq!(
        summary,
        [
            (0, ids[0], "GET /a", StepState::Passed),
            (1, ids[1], "GET /b", StepState::Skipped),
            (2, ids[2], "Third", StepState::Passed),
        ]
    );
    assert_eq!(results[0].response.as_ref().unwrap().status, 200);
    assert!(results[1].response.is_none());
    let summary = finished(&events);
    assert_eq!((summary.passed, summary.failed, summary.skipped), (2, 0, 1));
    let paths: Vec<String> = heads(&seen)
        .iter()
        .map(|h| requested(h).to_owned())
        .collect();
    assert_eq!(paths, ["/a", "/c"]);
}

#[test]
fn extracted_values_win_over_the_collection_in_later_steps() {
    let (addr, seen) = serve(|path| match path {
        "/login" => Some(json(r#"{"token": "abc"}"#)),
        _ => Some(OK.into()),
    });
    let (mut collection, refs) = collection(addr, &["/login", "/me"]);
    collection.variables.push(row("token", "stale"));
    collection.auth = Auth::Bearer {
        token: "{{token}}".into(),
    };
    let mut login = Step::new(refs[0]);
    login.extract = vec![Extraction::new(
        "token",
        ExtractSource::JsonPath {
            path: "$.token".into(),
        },
    )];
    let me = Step::new(refs[1]);

    let events = run_all(suite(vec![login, me]), context(collection));

    let results = results(&events);
    assert_eq!(
        results[0].extracted,
        [ExtractedValue {
            label: "token ← $.token".into(),
            name: "token".into(),
            value: Ok("abc".into()),
        }]
    );
    let heads = heads(&seen);
    assert!(
        heads[0].contains("authorization: Bearer stale"),
        "{}",
        heads[0]
    );
    assert!(
        heads[1].contains("authorization: Bearer abc"),
        "{}",
        heads[1]
    );
    assert_eq!(
        finished(&events).variables,
        RunVariables::from([("token".into(), "abc".into())])
    );
}

#[test]
fn failing_checks_and_extractions_fail_the_step_and_the_run_continues() {
    let (addr, _) = serve(|_| Some(json(r#"{"id": 1}"#)));
    let (collection, refs) = collection(addr, &["/a", "/b", "/c"]);
    let mut failing = Step::new(refs[0]);
    failing.checks = vec![
        Check::StatusEquals { status: 201 },
        Check::JsonExists {
            path: "$.id".into(),
        },
    ];
    let mut missing = Step::new(refs[1]);
    missing.extract = vec![Extraction::new(
        "token",
        ExtractSource::JsonPath {
            path: "$.token".into(),
        },
    )];
    let mut passing = Step::new(refs[2]);
    passing.checks = vec![Check::StatusEquals { status: 200 }];

    let events = run_all(suite(vec![failing, missing, passing]), context(collection));

    let results = results(&events);
    let states: Vec<_> = results.iter().map(|r| r.state).collect();
    assert_eq!(
        states,
        [StepState::Failed, StepState::Failed, StepState::Passed]
    );
    let checks: Vec<_> = results[0]
        .checks
        .iter()
        .map(|c| (c.label.as_str(), c.result.passed, c.result.actual.as_str()))
        .collect();
    assert_eq!(checks[0], ("Status is 201", false, "200"));
    assert!(checks[1].1);
    assert!(results[1].extracted[0].value.is_err());
    let summary = finished(&events);
    assert_eq!((summary.passed, summary.failed), (1, 2));
    assert!(summary.variables.is_empty());
}

#[test]
fn a_deleted_request_fails_its_step_and_the_run_continues() {
    let (addr, _) = serve(|_| Some(OK.into()));
    let (collection, refs) = collection(addr, &["/a"]);
    let deleted = Step::new(RequestRef {
        collection_id: collection.id,
        request_id: Uuid::new_v4(),
    });

    let events = run_all(
        suite(vec![deleted, Step::new(refs[0])]),
        context(collection),
    );

    let results = results(&events);
    assert_eq!(results[0].state, StepState::Error);
    assert_eq!(results[0].name, "Deleted request");
    assert_eq!(results[0].error.as_ref().unwrap().message, DELETED_REQUEST);
    assert_eq!(results[1].state, StepState::Passed);
    let summary = finished(&events);
    assert_eq!((summary.passed, summary.failed), (1, 1));
}

#[test]
fn a_send_error_fails_its_step_with_the_error() {
    let (addr, _) = serve(|_| Some(OK.into()));
    let (mut collection, refs) = collection(addr, &["/a"]);
    let closed = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let unreachable = SavedRequest::new(
        "Unreachable",
        Request {
            url: format!("http://{closed}/"),
            ..Request::default()
        },
    );
    let unreachable_ref = RequestRef {
        collection_id: collection.id,
        request_id: unreachable.id,
    };
    collection
        .items
        .push(crate::collection::Item::Request(unreachable));

    let events = run_all(
        suite(vec![Step::new(unreachable_ref), Step::new(refs[0])]),
        context(collection),
    );

    let results = results(&events);
    assert_eq!(results[0].state, StepState::Error);
    let error = results[0].error.as_ref().unwrap();
    assert_eq!(error.hint.as_deref(), Some(send_error::REFUSED_HINT));
    assert!(results[0].response.is_none());
    assert_eq!(results[1].state, StepState::Passed);
}

#[test]
fn cancelling_aborts_the_request_in_flight_and_stops_the_run() {
    let (addr, seen) = serve(|path| (path != "/hang").then(|| OK.into()));
    let (collection, refs) = collection(addr, &["/a", "/hang", "/c"]);
    let steps = refs.into_iter().map(Step::new).collect();

    let (handle, mut events) = spawn_api_run(client(), suite(steps), context(collection));
    let mut received = Vec::new();
    while !matches!(
        received.last(),
        Some(RunEvent::StepStarted { index: 1, .. })
    ) {
        received.push(block_on(events.next()).unwrap());
    }
    let wait = || seen.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(requested(&wait()), "/a");
    assert_eq!(requested(&wait()), "/hang");

    let start = Instant::now();
    handle.cancel();
    received.extend(block_on(events.collect::<Vec<_>>()));
    assert!(start.elapsed() < Duration::from_secs(2));

    let finished: Vec<usize> = results(&received).iter().map(|r| r.index).collect();
    assert_eq!(finished, [0]);
    match received.last() {
        Some(RunEvent::Cancelled(summary)) => assert_eq!(summary.passed, 1),
        other => panic!("not cancelled: {other:?}"),
    }
    assert_eq!(seen.recv_timeout(Duration::from_secs(2)).unwrap(), CLOSED);
    assert!(seen.recv_timeout(Duration::from_millis(100)).is_err());
}

#[test]
fn checks_see_the_whole_body_and_the_preview_is_capped() {
    let body = format!("{}END", "é".repeat(PREVIEW_BODY_BYTES));
    let response = format!(
        "HTTP/1.1 200 OK\r\ncontent-type: text/plain; charset=utf-8\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    let (addr, _) = serve(move |_| Some(response.clone()));
    let (collection, refs) = collection(addr, &["/big"]);
    let mut step = Step::new(refs[0]);
    step.checks = vec![Check::BodyContains { text: "END".into() }];

    let events = run_all(suite(vec![step]), context(collection));

    let result = results(&events)[0];
    assert_eq!(result.state, StepState::Passed);
    let preview = result.response.as_ref().unwrap();
    assert!(preview.truncated);
    assert!(preview.body.len() <= PREVIEW_BODY_BYTES);
    assert!(preview.body.len() > PREVIEW_BODY_BYTES - 2);
    assert_eq!(preview.status_text, "200 OK");
    assert!(
        preview
            .headers
            .iter()
            .any(|(name, _)| name == "content-type")
    );
}

#[test]
fn json_preview_is_pretty_printed_and_not_truncated() {
    let (addr, _) = serve(|_| Some(json(r#"{"a":1}"#)));
    let (collection, refs) = collection(addr, &["/a"]);
    let events = run_all(suite(vec![Step::new(refs[0])]), context(collection));
    let preview = results(&events)[0].response.clone().unwrap();
    assert_eq!(preview.body, "{\n  \"a\": 1\n}");
    assert_eq!(preview.body_format, BodyFormat::Json);
    assert!(!preview.truncated);
}

#[test]
fn resolve_uses_the_active_environment_or_the_override_with_run_variables_on_top() {
    let mut own = Collection::new("API");
    own.variables = vec![row("host", "collection"), row("id", "1")];
    let mut staging = Environment::new("Staging");
    staging.variables = vec![row("host", "staging")];
    let mut production = Environment::new("Production");
    production.variables = vec![row("host", "production")];
    let (staging_id, production_id) = (staging.id, production.id);
    own.environments = vec![staging, production];
    let saved = SavedRequest::new(
        "Get",
        Request {
            url: "https://{{host}}/{{id}}".into(),
            ..Request::default()
        },
    );
    let reference = RequestRef {
        collection_id: own.id,
        request_id: saved.id,
    };
    own.items.push(crate::collection::Item::Request(saved));
    let own_id = own.id;
    let mut context = context(own);
    let none = RunVariables::new();
    let url = |context: &RunContext, variables: &RunVariables| {
        let (name, request) = context.resolve(reference, variables).unwrap();
        assert_eq!(name, "Get");
        request.url
    };

    assert_eq!(url(&context, &none), "https://collection/1");
    context
        .selection
        .set_active_environment(own_id, Some(staging_id));
    assert_eq!(url(&context, &none), "https://staging/1");

    context.environment = Some(EnvironmentOverride {
        collection_id: own_id,
        environment_id: Some(production_id),
    });
    assert_eq!(url(&context, &none), "https://production/1");
    context.environment = Some(EnvironmentOverride {
        collection_id: own_id,
        environment_id: None,
    });
    assert_eq!(url(&context, &none), "https://collection/1");
    context.environment = Some(EnvironmentOverride {
        collection_id: Uuid::new_v4(),
        environment_id: Some(production_id),
    });
    assert_eq!(url(&context, &none), "https://staging/1");

    let run = RunVariables::from([("host".into(), "run".into())]);
    assert_eq!(url(&context, &run), "https://run/1");

    let deleted = RequestRef {
        request_id: Uuid::new_v4(),
        ..reference
    };
    assert!(context.resolve(deleted, &none).is_none());
}

fn with_options(steps: Vec<Step>, repeat: u32, delay_ms: u32) -> ApiSuite {
    ApiSuite {
        steps,
        options: crate::test_suite::ApiOptions {
            repeat,
            delay_ms,
            data_file: None,
        },
    }
}

#[test]
fn the_delay_goes_between_enabled_steps_only() {
    let (addr, _) = serve(|_| Some(OK.into()));
    let (three, refs) = collection(addr, &["/a", "/b", "/c"]);
    let mut steps: Vec<Step> = refs.into_iter().map(Step::new).collect();
    steps[1].enabled = false;

    let events = run_all(with_options(steps, 2, 50), context(three));

    assert_eq!(results(&events).len(), 6);
    // Four enabled steps, three gaps; the skipped steps add none.
    assert!(finished(&events).duration >= Duration::from_millis(150));

    let (addr, _) = serve(|_| Some(OK.into()));
    let (single, refs) = collection(addr, &["/a"]);
    let events = run_all(
        with_options(vec![Step::new(refs[0])], 1, 10_000),
        context(single),
    );
    assert!(finished(&events).duration < Duration::from_secs(5));
}

#[test]
fn cancelling_during_the_delay_stops_the_run_at_once() {
    let (addr, seen) = serve(|_| Some(OK.into()));
    let (collection, refs) = collection(addr, &["/a", "/b"]);
    let steps = refs.into_iter().map(Step::new).collect();

    let (handle, mut events) = spawn_api_run(
        client(),
        with_options(steps, 1, 10_000),
        context(collection),
    );
    let mut received = Vec::new();
    while !matches!(received.last(), Some(RunEvent::StepFinished(_))) {
        received.push(block_on(events.next()).unwrap());
    }
    let start = Instant::now();
    handle.cancel();
    received.extend(block_on(events.collect::<Vec<_>>()));
    assert!(start.elapsed() < Duration::from_secs(2));

    assert!(matches!(received.last(), Some(RunEvent::Cancelled(_))));
    assert_eq!(results(&received).len(), 1);
    let paths: Vec<String> = heads(&seen)
        .iter()
        .map(|h| requested(h).to_owned())
        .collect();
    assert_eq!(paths, ["/a"]);
}

#[test]
fn repeat_runs_every_iteration_with_fresh_run_variables() {
    let (addr, seen) = serve(|path| match path {
        "/login" => Some(json(r#"{"token": "abc"}"#)),
        _ => Some(OK.into()),
    });
    let (mut collection, refs) = collection(addr, &["/login", "/me"]);
    collection.variables.push(row("token", "stale"));
    collection.auth = Auth::Bearer {
        token: "{{token}}".into(),
    };
    let mut login = Step::new(refs[0]);
    login.extract = vec![Extraction::new(
        "token",
        ExtractSource::JsonPath {
            path: "$.token".into(),
        },
    )];

    let events = run_all(
        with_options(vec![login, Step::new(refs[1])], 3, 0),
        context(collection),
    );

    assert!(matches!(
        events[0],
        RunEvent::Started {
            steps: 2,
            iterations: 3
        }
    ));
    let iterations: Vec<usize> = events
        .iter()
        .filter_map(|event| match event {
            RunEvent::IterationStarted { iteration, .. } => Some(*iteration),
            _ => None,
        })
        .collect();
    assert_eq!(iterations, [0, 1, 2]);
    let started: Vec<(usize, usize)> = events
        .iter()
        .filter_map(|event| match event {
            RunEvent::StepStarted {
                iteration, index, ..
            } => Some((*iteration, *index)),
            _ => None,
        })
        .collect();
    assert_eq!(started, [(0, 0), (0, 1), (1, 0), (1, 1), (2, 0), (2, 1)]);
    let finished_steps: Vec<(usize, usize)> = results(&events)
        .iter()
        .map(|r| (r.iteration, r.index))
        .collect();
    assert_eq!(finished_steps, started);

    let tokens: Vec<&str> = heads(&seen)
        .iter()
        .map(|head| {
            if head.contains("Bearer stale") {
                "stale"
            } else if head.contains("Bearer abc") {
                "abc"
            } else {
                panic!("{head}")
            }
        })
        .collect();
    assert_eq!(tokens, ["stale", "abc", "stale", "abc", "stale", "abc"]);
    let summary = finished(&events);
    assert_eq!((summary.passed, summary.failed), (6, 0));
    assert_eq!(
        summary.variables,
        RunVariables::from([("token".into(), "abc".into())])
    );
}

#[test]
fn zero_repeat_runs_once() {
    let (addr, _) = serve(|_| Some(OK.into()));
    let (collection, refs) = collection(addr, &["/a"]);
    let events = run_all(
        with_options(vec![Step::new(refs[0])], 0, 0),
        context(collection),
    );
    assert!(matches!(events[0], RunEvent::Started { iterations: 1, .. }));
    assert_eq!(finished(&events).passed, 1);
}

#[test]
fn a_single_step_uses_the_given_variables_and_returns_a_step_result() {
    let (addr, seen) = serve(|_| Some(json(r#"{"id": 7}"#)));
    let (mut collection, refs) = collection(addr, &["/a", "/me"]);
    collection.variables.push(row("token", "stale"));
    collection.auth = Auth::Bearer {
        token: "{{token}}".into(),
    };
    let mut step = Step::new(refs[1]);
    step.enabled = false;
    step.checks = vec![Check::StatusEquals { status: 200 }];
    step.extract = vec![Extraction::new(
        "id",
        ExtractSource::JsonPath {
            path: "$.id".into(),
        },
    )];
    let step_id = step.id;
    let variables = RunVariables::from([("token".into(), "kept".into())]);

    let (handle, result) =
        spawn_single_step(client(), step, 1, context(collection), variables.clone());
    let result = block_on(result).unwrap();
    drop(handle);

    assert_eq!(
        (result.iteration, result.index, result.step_id),
        (0, 1, step_id)
    );
    assert_eq!(result.name, "GET /me");
    assert_eq!(result.state, StepState::Passed);
    assert_eq!(result.extracted[0].value, Ok("7".into()));
    let head = seen.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(requested(&head), "/me");
    assert!(head.contains("authorization: Bearer kept"), "{head}");

    let mut kept = variables;
    result.set_variables(&mut kept);
    assert_eq!(kept.get("id").map(String::as_str), Some("7"));
}

#[test]
fn cancelling_a_single_step_aborts_its_request() {
    let (addr, seen) = serve(|_| None);
    let (collection, refs) = collection(addr, &["/hang"]);

    let (handle, result) = spawn_single_step(
        client(),
        Step::new(refs[0]),
        0,
        context(collection),
        RunVariables::new(),
    );
    assert_eq!(
        requested(&seen.recv_timeout(Duration::from_secs(5)).unwrap()),
        "/hang"
    );
    handle.cancel();

    assert!(block_on(result).is_err());
    assert_eq!(seen.recv_timeout(Duration::from_secs(2)).unwrap(), CLOSED);
}

fn with_data(steps: Vec<Step>, repeat: u32, data_file: std::path::PathBuf) -> ApiSuite {
    ApiSuite {
        steps,
        options: crate::test_suite::ApiOptions {
            repeat,
            delay_ms: 0,
            data_file: Some(data_file),
        },
    }
}

fn data_dir(name: &str, contents: &str) -> (TempDir, std::path::PathBuf) {
    let dir = TempDir::new();
    std::fs::create_dir_all(dir.path()).unwrap();
    let path = dir.path().join(name);
    std::fs::write(&path, contents).unwrap();
    (dir, path)
}

#[test]
fn each_data_row_is_an_iteration_between_extracted_values_and_the_environment() {
    let (addr, seen) = serve(|path| match path {
        path if path.starts_with("/login") => Some(json(r#"{"token": "extracted"}"#)),
        _ => Some(OK.into()),
    });
    let (mut collection, refs) = collection(addr, &["/login", "/me"]);
    collection.variables.extend([
        row("user", "env-user"),
        row("token", "env-token"),
        row("region", "env-region"),
    ]);
    let request = |collection: &mut Collection, index: usize| match &mut collection.items[index] {
        crate::collection::Item::Request(saved) => saved
            .request
            .url
            .push_str("?u={{user}}&t={{token}}&r={{region}}"),
        _ => unreachable!(),
    };
    request(&mut collection, 0);
    request(&mut collection, 1);
    let mut login = Step::new(refs[0]);
    login.extract = vec![Extraction::new(
        "token",
        ExtractSource::JsonPath {
            path: "$.token".into(),
        },
    )];
    let (_dir, path) = data_dir("rows.csv", "user,token\nalice,row-a\nbob,row-b\n");

    let events = run_all(
        with_data(vec![login, Step::new(refs[1])], 2, path),
        context(collection),
    );

    assert!(matches!(
        events[0],
        RunEvent::Started {
            steps: 2,
            iterations: 4
        }
    ));
    let rows: Vec<(usize, Option<usize>)> = events
        .iter()
        .filter_map(|event| match event {
            RunEvent::IterationStarted { iteration, row } => Some((*iteration, *row)),
            _ => None,
        })
        .collect();
    assert_eq!(
        rows,
        [(0, Some(0)), (1, Some(1)), (2, Some(0)), (3, Some(1))]
    );
    let urls: Vec<String> = heads(&seen)
        .iter()
        .map(|head| requested(head).to_owned())
        .collect();
    assert_eq!(
        urls,
        [
            "/login?u=alice&t=row-a&r=env-region",
            "/me?u=alice&t=extracted&r=env-region",
            "/login?u=bob&t=row-b&r=env-region",
            "/me?u=bob&t=extracted&r=env-region",
            "/login?u=alice&t=row-a&r=env-region",
            "/me?u=alice&t=extracted&r=env-region",
            "/login?u=bob&t=row-b&r=env-region",
            "/me?u=bob&t=extracted&r=env-region",
        ]
    );
    let summary = finished(&events);
    assert_eq!(summary.passed, 8);
    assert_eq!(
        summary.data_row,
        RunVariables::from([
            ("user".into(), "bob".into()),
            ("token".into(), "row-b".into())
        ])
    );
    assert_eq!(
        summary.step_variables(),
        RunVariables::from([
            ("user".into(), "bob".into()),
            ("token".into(), "extracted".into())
        ])
    );
}

#[test]
fn a_bad_data_file_fails_the_run_before_it_starts() {
    let (addr, seen) = serve(|_| Some(OK.into()));
    let (collection, refs) = collection(addr, &["/a"]);
    let (dir, ragged) = data_dir("ragged.csv", "a,b\n1,2\n3\n");

    for (path, expected) in [
        (
            ragged,
            DataFileError::RaggedRow {
                line: 3,
                values: 1,
                columns: 2,
            },
        ),
        (
            dir.path().join("missing.json"),
            DataFileError::Read(String::new()),
        ),
    ] {
        let events = run_all(
            with_data(vec![Step::new(refs[0])], 1, path),
            context(collection.clone()),
        );
        match (&events[..], expected) {
            ([RunEvent::DataFileFailed(DataFileError::Read(_))], DataFileError::Read(_)) => {}
            ([RunEvent::DataFileFailed(error)], expected) => assert_eq!(*error, expected),
            (other, _) => panic!("{other:?}"),
        }
    }
    assert!(heads(&seen).is_empty());
}
