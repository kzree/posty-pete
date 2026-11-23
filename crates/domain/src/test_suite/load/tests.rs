use std::{
    io::{Read as _, Write as _},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use futures::{StreamExt as _, executor::block_on};

use super::*;
use crate::{
    collection::{Collection, Item, SavedRequest},
    http::{self, ClientConfig, ProxyConfig},
    request::{Auth, KeyValue, Request},
    test_suite::{
        LoadModel, LoadTest, RequestRef, RunContext, RunDuration, Thresholds,
        test_support::{load_endpoint, load_limits},
    },
};

const BODY: &str = "hello";

/// Keeps every sample and note it gets.
#[derive(Default)]
struct RecordingSink {
    samples: Mutex<Vec<LoadSample>>,
    notes: Mutex<Vec<LoadNote>>,
}

impl RecordingSink {
    fn samples(&self) -> Vec<LoadSample> {
        self.samples.lock().unwrap().clone()
    }

    fn notes(&self) -> Vec<LoadNote> {
        self.notes.lock().unwrap().clone()
    }
}

impl LoadSink for RecordingSink {
    fn record(&self, sample: LoadSample) {
        self.samples.lock().unwrap().push(sample);
    }

    fn note(&self, note: LoadNote) {
        self.notes.lock().unwrap().push(note);
    }
}

struct Reply {
    status: u16,
    delay: Duration,
}

fn ok() -> Reply {
    Reply {
        status: 200,
        delay: Duration::ZERO,
    }
}

fn slow(delay: Duration) -> Reply {
    Reply { delay, ..ok() }
}

/// A keep-alive loopback server answering each request with `reply(path)`
/// and a [`BODY`].
struct Server {
    addr: SocketAddr,
    state: Arc<ServerState>,
}

struct ServerState {
    reply: Box<dyn Fn(&str) -> Reply + Send + Sync>,
    connections: AtomicUsize,
    active: AtomicUsize,
    max_active: AtomicUsize,
    heads: Mutex<Vec<String>>,
}

impl Server {
    fn start(reply: impl Fn(&str) -> Reply + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let state = Arc::new(ServerState {
            reply: Box::new(reply),
            connections: AtomicUsize::new(0),
            active: AtomicUsize::new(0),
            max_active: AtomicUsize::new(0),
            heads: Mutex::new(Vec::new()),
        });
        let accepting = state.clone();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { return };
                accepting.connections.fetch_add(1, Ordering::SeqCst);
                let state = accepting.clone();
                thread::spawn(move || state.answer(stream));
            }
        });
        Self { addr, state }
    }

    fn connections(&self) -> usize {
        self.state.connections.load(Ordering::SeqCst)
    }

    fn max_active(&self) -> usize {
        self.state.max_active.load(Ordering::SeqCst)
    }

    fn first_head(&self) -> String {
        self.state.heads.lock().unwrap()[0].clone()
    }
}

impl ServerState {
    fn answer(&self, mut stream: TcpStream) {
        let mut pending = Vec::new();
        let mut buf = [0; 4096];
        loop {
            let end = loop {
                if let Some(i) = pending.windows(4).position(|w| w == b"\r\n\r\n") {
                    break i + 4;
                }
                match stream.read(&mut buf) {
                    Ok(0) | Err(_) => return,
                    Ok(n) => pending.extend_from_slice(&buf[..n]),
                }
            };
            let head = String::from_utf8_lossy(&pending[..end]).into_owned();
            pending.drain(..end);
            let path = head.split_whitespace().nth(1).unwrap_or("").to_owned();
            self.heads.lock().unwrap().push(head);
            let active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
            self.max_active.fetch_max(active, Ordering::SeqCst);
            let reply = (self.reply)(&path);
            thread::sleep(reply.delay);
            let response = format!(
                "HTTP/1.1 {} X\r\ncontent-length: {}\r\n\r\n{BODY}",
                reply.status,
                BODY.len()
            );
            self.active.fetch_sub(1, Ordering::SeqCst);
            if stream.write_all(response.as_bytes()).is_err() {
                return;
            }
        }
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

/// A collection with a bearer token, holding a GET request per path that
/// inherits it, and their refs.
fn collection(addr: SocketAddr, paths: &[&str]) -> (RunContext, Vec<RequestRef>) {
    let mut collection = Collection::new("API");
    collection.variables = vec![KeyValue {
        enabled: true,
        key: "base".into(),
        value: format!("http://{addr}"),
    }];
    collection.auth = Auth::Bearer {
        token: "secret".into(),
    };
    let refs = paths
        .iter()
        .map(|path| {
            let request = Request {
                url: format!("{{{{base}}}}{path}"),
                auth: Auth::Inherit,
                ..Request::default()
            };
            let saved = SavedRequest::new(format!("GET {path}"), request);
            let reference = RequestRef {
                collection_id: collection.id,
                request_id: saved.id,
            };
            collection.items.push(Item::Request(saved));
            reference
        })
        .collect();
    let context = RunContext {
        collections: vec![Arc::new(collection)],
        ..RunContext::default()
    };
    (context, refs)
}

/// A test of `weights` endpoints, until stopped.
fn load_test(refs: &[RequestRef], weights: &[u32], load: LoadModel) -> LoadTest {
    LoadTest {
        endpoints: refs
            .iter()
            .zip(weights)
            .map(|(r, w)| load_endpoint(*r, *w))
            .collect(),
        load,
        duration: RunDuration::Indefinite,
        ..LoadTest::default()
    }
}

fn plan(test: &LoadTest, context: &RunContext, limits: LoadLimits) -> LoadPlan {
    LoadPlan::prepare(client(), test, context, limits).unwrap()
}

/// Runs `plan` for `duration`.
fn run_for(mut plan: LoadPlan, duration: Duration) -> (Vec<LoadSample>, Vec<LoadNote>, LoadEnd) {
    plan.duration = Some(duration);
    let sink = Arc::new(RecordingSink::default());
    let (_handle, end) = spawn_load_run(plan, sink.clone());
    let end = block_on(end).unwrap();
    (sink.samples(), sink.notes(), end)
}

fn count(samples: &[LoadSample], endpoint: usize) -> usize {
    samples.iter().filter(|s| s.endpoint == endpoint).count()
}

#[test]
fn virtual_users_send_back_to_back_over_reused_connections() {
    let server = Server::start(|_| ok());
    let (context, refs) = collection(server.addr, &["/a"]);
    let test = load_test(&refs, &[1], LoadModel::VirtualUsers(3));
    let plan = plan(&test, &context, load_limits(10, 100));
    let endpoint = &plan.endpoints()[0];
    assert_eq!(endpoint.name, "GET /a");
    assert_eq!(endpoint.host, server.addr.to_string());
    let info = LoadRunInfo::new(&plan);
    assert_eq!(info.endpoints[0].method, crate::request::HttpMethod::Get);
    assert_eq!(info.hosts(), [server.addr.to_string()]);
    assert_eq!(info.load, LoadModel::VirtualUsers(3));
    assert_eq!(info.thresholds, test.thresholds);
    assert_eq!(info.endpoints[0].request, test.endpoints[0].request);

    let (samples, notes, end) = run_for(plan, Duration::from_millis(300));

    assert!(!end.cancelled);
    assert!(end.elapsed >= Duration::from_millis(300), "{end:?}");
    assert!(samples.len() > 5, "{}", samples.len());
    assert!(samples.iter().all(|s| s.outcome == SampleOutcome::Ok));
    assert!(samples.iter().all(|s| s.bytes == BODY.len() as u64));
    assert!(notes.is_empty(), "{notes:?}");
    // hyper may open a spare connection before a finished one is back in
    // the pool, so reuse shows as far fewer connections than requests.
    assert!(server.max_active() <= 3, "{}", server.max_active());
    assert!(server.connections() <= 6, "{}", server.connections());
    let head = server.first_head().to_lowercase();
    assert!(head.starts_with("get /a "), "{head}");
    assert!(head.contains("authorization: bearer secret"), "{head}");
}

#[test]
fn endpoints_get_requests_by_weight() {
    let server = Server::start(|_| ok());
    let (context, refs) = collection(server.addr, &["/a", "/b"]);
    let test = load_test(&refs, &[3, 1], LoadModel::VirtualUsers(2));

    let (samples, _, _) = run_for(
        plan(&test, &context, load_limits(10, 100)),
        Duration::from_millis(300),
    );

    let (a, b) = (count(&samples, 0), count(&samples, 1));
    // Picks are exact per cycle of 4; up to 2 are cut off in flight.
    assert!(b >= 3, "{a} / {b}");
    assert!(a.abs_diff(3 * b) <= 9, "{a} / {b}");
}

#[test]
fn the_run_info_keeps_requests_weights_and_thresholds_from_the_plan() {
    let addr: SocketAddr = "127.0.0.1:9".parse().unwrap();
    let (context, refs) = collection(addr, &["/a", "/b"]);
    let mut test = load_test(&refs, &[0, 2], LoadModel::VirtualUsers(1));
    let own = Thresholds {
        warning_ms: Some(800),
        danger_ms: None,
    };
    test.endpoints[1].thresholds = Some(own);
    test.thresholds = Thresholds {
        warning_ms: Some(100),
        danger_ms: Some(500),
    };

    let info = LoadRunInfo::new(&plan(&test, &context, load_limits(10, 100)));

    assert_eq!(info.thresholds, test.thresholds);
    let kept: Vec<_> = info
        .endpoints
        .iter()
        .map(|e| (e.request, e.weight, e.thresholds))
        .collect();
    assert_eq!(kept, [(refs[0], 1, None), (refs[1], 2, Some(own))]);
    assert_eq!(
        info.endpoints[0].thresholds(info.thresholds),
        test.thresholds
    );
    assert_eq!(
        info.endpoints[1].thresholds(info.thresholds),
        own.or(test.thresholds)
    );
}

#[test]
fn requests_per_second_starts_requests_at_the_target_rate() {
    let server = Server::start(|_| ok());
    let (context, refs) = collection(server.addr, &["/a", "/b"]);
    let test = load_test(&refs, &[1, 1], LoadModel::RequestsPerSecond(50));

    let (samples, notes, end) = run_for(
        plan(&test, &context, load_limits(10, 100)),
        Duration::from_millis(600),
    );

    assert!(!end.cancelled);
    // 50/s over 0.6 s, the first at once: 31. A stall only lowers it.
    assert!((15..=36).contains(&samples.len()), "{}", samples.len());
    assert!(count(&samples, 0).abs_diff(count(&samples, 1)) <= 1);
    assert!(notes.is_empty(), "{notes:?}");
}

#[test]
fn a_rate_held_back_by_the_users_cap_is_noted_with_the_achieved_rate() {
    let server = Server::start(|_| slow(Duration::from_millis(100)));
    let (context, refs) = collection(server.addr, &["/slow"]);
    let test = load_test(&refs, &[1], LoadModel::RequestsPerSecond(100));
    let mut plan = plan(&test, &context, load_limits(2, 1000));
    plan.rate_window = Duration::from_millis(200);

    let (samples, notes, _) = run_for(plan, Duration::from_millis(700));

    assert!(server.max_active() <= 2, "{}", server.max_active());
    assert!(samples.len() <= 16, "{}", samples.len());
    let lagging: Vec<u32> = notes
        .iter()
        .map(|note| match note {
            LoadNote::CantReachTargetRate {
                target: 100,
                achieved,
            } => *achieved,
            other => panic!("{other:?}"),
        })
        .collect();
    assert!(!lagging.is_empty());
    assert!(
        lagging.iter().all(|achieved| *achieved <= 30),
        "{lagging:?}"
    );
}

#[test]
fn load_over_the_caps_is_clamped() {
    let server = Server::start(|_| ok());
    let (context, refs) = collection(server.addr, &["/a"]);
    let users = load_test(&refs, &[1], LoadModel::VirtualUsers(5));
    let plan = plan(&users, &context, load_limits(2, 100));
    let clamped = Clamped {
        requested: 5,
        cap: 2,
    };
    assert_eq!(plan.load(), LoadModel::VirtualUsers(2));
    assert_eq!(plan.clamped(), Some(clamped));

    let (_, notes, _) = run_for(plan, Duration::from_millis(100));
    assert!(notes.is_empty(), "{notes:?}");
    assert!(server.max_active() <= 2, "{}", server.max_active());

    let rate = load_test(&refs, &[1], LoadModel::RequestsPerSecond(1000));
    let plan = self::plan(&rate, &context, load_limits(2, 20));
    assert_eq!(plan.load(), LoadModel::RequestsPerSecond(20));
    assert_eq!(
        plan.clamped(),
        Some(Clamped {
            requested: 1000,
            cap: 20
        })
    );
    let within = load_test(&refs, &[1], LoadModel::RequestsPerSecond(20));
    assert_eq!(
        self::plan(&within, &context, load_limits(2, 20)).clamped(),
        None
    );
}

#[test]
fn caps_are_per_kind_and_at_least_one() {
    let limits = load_limits(2, 20);
    assert_eq!(limits.cap_for(LoadModel::VirtualUsers(2)), (2, None));
    assert_eq!(
        limits.cap_for(LoadModel::RequestsPerSecond(21)),
        (
            20,
            Some(Clamped {
                requested: 21,
                cap: 20
            })
        )
    );
    assert_eq!(
        load_limits(0, 0).cap_for(LoadModel::VirtualUsers(1)),
        (1, None)
    );
}

#[test]
fn cancelling_stops_at_once_and_aborts_requests_in_flight() {
    let server = Server::start(|_| slow(Duration::from_secs(5)));
    let (context, refs) = collection(server.addr, &["/hang"]);
    for load in [LoadModel::VirtualUsers(2), LoadModel::RequestsPerSecond(20)] {
        let test = load_test(&refs, &[1], load);
        let sink = Arc::new(RecordingSink::default());
        let (handle, end) =
            spawn_load_run(plan(&test, &context, load_limits(2, 100)), sink.clone());
        thread::sleep(Duration::from_millis(150));
        let stopped = Instant::now();
        handle.cancel();
        let end = block_on(end).unwrap();

        assert!(end.cancelled);
        assert!(stopped.elapsed() < Duration::from_secs(2));
        assert!(sink.samples().is_empty(), "{:?}", sink.samples());
    }
}

#[test]
fn dropping_the_handle_stops_the_run() {
    let server = Server::start(|_| ok());
    let (context, refs) = collection(server.addr, &["/a"]);
    let test = load_test(&refs, &[1], LoadModel::VirtualUsers(1));
    let sink = Arc::new(RecordingSink::default());
    let (handle, end) = spawn_load_run(plan(&test, &context, load_limits(2, 100)), sink.clone());
    thread::sleep(Duration::from_millis(50));
    drop(handle);

    assert!(block_on(end).unwrap().cancelled);
    let reported = sink.samples().len();
    thread::sleep(Duration::from_millis(50));
    assert_eq!(sink.samples().len(), reported);
}

#[test]
fn a_slow_endpoint_times_out_with_the_tests_timeout() {
    let server = Server::start(|path| match path {
        "/slow" => slow(Duration::from_secs(2)),
        _ => ok(),
    });
    let (context, refs) = collection(server.addr, &["/slow", "/fast"]);
    let mut test = load_test(&refs, &[1, 1], LoadModel::VirtualUsers(2));
    test.timeout_ms = Some(100);
    let plan = plan(&test, &context, load_limits(10, 100));
    assert_eq!(plan.timeout(), Some(Duration::from_millis(100)));

    let (samples, _, _) = run_for(plan, Duration::from_millis(500));

    let slow: Vec<_> = samples.iter().filter(|s| s.endpoint == 0).collect();
    assert!(!slow.is_empty());
    for sample in slow {
        assert_eq!(sample.outcome, SampleOutcome::Timeout);
        assert!(sample.elapsed >= Duration::from_millis(100), "{sample:?}");
        assert!(sample.elapsed < Duration::from_millis(1500), "{sample:?}");
    }
    assert!(
        samples
            .iter()
            .filter(|s| s.endpoint == 1)
            .all(|s| s.outcome == SampleOutcome::Ok)
    );
}

#[test]
fn a_load_test_sends_snapshots_and_a_last_one_with_every_sample() {
    let server = Server::start(|path| match path {
        "/slow" => slow(Duration::from_secs(2)),
        _ => ok(),
    });
    let (context, refs) = collection(server.addr, &["/slow", "/fast"]);
    let mut test = load_test(&refs, &[1, 1], LoadModel::VirtualUsers(2));
    test.timeout_ms = Some(100);
    let mut plan = plan(&test, &context, load_limits(10, 100));
    plan.duration = Some(Duration::from_millis(500));
    let starting = LoadSnapshot::starting(&plan);

    let (_handle, snapshots) = report::spawn_load_test_every(plan, Duration::from_millis(100));
    let snapshots: Vec<_> = block_on(snapshots.collect());

    let (last, live) = snapshots.split_last().unwrap();
    assert!(!live.is_empty());
    assert!(live.iter().all(|s| s.end.is_none()));
    assert!(!last.end.unwrap().cancelled);
    let ids = |s: &LoadSnapshot| s.endpoints.iter().map(|e| e.id).collect::<Vec<_>>();
    assert_eq!(ids(last), ids(&starting));
    assert_eq!(ids(last), [test.endpoints[0].id, test.endpoints[1].id]);
    let (slow, fast) = (&last.endpoints[0].stats, &last.endpoints[1].stats);
    assert!(
        slow.requests > 0 && slow.timeouts == slow.requests,
        "{slow:?}"
    );
    assert!(slow.timing_out);
    assert!(
        fast.requests > 0 && fast.timeouts == 0 && !fast.timing_out,
        "{fast:?}"
    );
    assert!(slow.latency.unwrap().p95 >= Duration::from_millis(100));
    assert_eq!(last.total.requests, slow.requests + fast.requests);
    assert_eq!(last.total.timeouts, slow.timeouts);
}

#[test]
fn without_its_own_timeout_a_test_uses_the_settings_timeout() {
    let addr: SocketAddr = "127.0.0.1:9".parse().unwrap();
    let (context, refs) = collection(addr, &["/a"]);
    let mut test = load_test(&refs, &[1], LoadModel::VirtualUsers(1));
    let limits = load_limits(1, 1);
    assert_eq!(plan(&test, &context, limits).timeout(), limits.timeout);
    test.timeout_ms = Some(0);
    assert_eq!(plan(&test, &context, limits).timeout(), limits.timeout);
}

#[test]
fn non_2xx_and_connection_errors_are_their_own_outcomes() {
    let server = Server::start(|_| Reply {
        status: 503,
        ..ok()
    });
    let closed = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let (unavailable_context, unavailable) = collection(server.addr, &["/a"]);
    let (closed_context, refused) = collection(closed, &["/a"]);
    let cases = [
        (
            unavailable_context,
            unavailable,
            SampleOutcome::NonSuccess(503),
        ),
        (closed_context, refused, SampleOutcome::ConnectionError),
    ];
    for (context, refs, outcome) in cases {
        let test = load_test(&refs, &[1], LoadModel::RequestsPerSecond(50));
        let (samples, _, _) = run_for(
            plan(&test, &context, load_limits(2, 100)),
            Duration::from_millis(300),
        );
        assert!(!samples.is_empty());
        assert!(samples.iter().all(|s| s.outcome == outcome), "{samples:?}");
    }
}

#[test]
fn a_test_that_cant_run_fails_to_start() {
    let addr: SocketAddr = "127.0.0.1:9".parse().unwrap();
    let (context, refs) = collection(addr, &["/a"]);
    let prepare = |test: &LoadTest| {
        LoadPlan::prepare(client(), test, &context, load_limits(10, 10)).unwrap_err()
    };
    let users = LoadModel::VirtualUsers(1);

    assert_eq!(
        prepare(&load_test(&[], &[], users)),
        LoadStartError::NoEndpoints
    );
    let deleted = [crate::test_suite::test_support::request_ref(); 2];
    let missing = load_test(&[refs[0], deleted[0], deleted[1]], &[1, 1, 1], users);
    let error = prepare(&missing);
    assert_eq!(
        error,
        LoadStartError::MissingRequests(vec![missing.endpoints[1].id, missing.endpoints[2].id])
    );
    assert_eq!(
        error.to_string(),
        "2 endpoints' requests were deleted. Remove them or pick other requests."
    );
    for load in [LoadModel::VirtualUsers(0), LoadModel::RequestsPerSecond(0)] {
        assert_eq!(
            prepare(&load_test(&refs, &[1], load)),
            LoadStartError::NoLoad(load)
        );
    }
    let mut no_time = load_test(&refs, &[1], users);
    no_time.duration = RunDuration::Fixed(0);
    assert_eq!(prepare(&no_time), LoadStartError::NoDuration);
}

#[test]
fn a_request_that_cant_be_built_fails_to_start() {
    let mut collection = Collection::new("API");
    let request = Request {
        url: "http://127.0.0.1:9/".into(),
        headers: vec![KeyValue {
            enabled: true,
            key: "bad header".into(),
            value: "x".into(),
        }],
        ..Request::default()
    };
    let saved = SavedRequest::new("Bad", request);
    let reference = RequestRef {
        collection_id: collection.id,
        request_id: saved.id,
    };
    collection.items.push(Item::Request(saved));
    let context = RunContext {
        collections: vec![Arc::new(collection)],
        ..RunContext::default()
    };
    let test = load_test(&[reference], &[1], LoadModel::VirtualUsers(1));

    let error = LoadPlan::prepare(client(), &test, &context, load_limits(1, 1)).unwrap_err();

    let LoadStartError::InvalidRequest { name, message, .. } = &error else {
        panic!("{error:?}");
    };
    assert_eq!(name, "Bad");
    assert!(message.contains("invalid header name"), "{message}");
}

#[test]
fn a_lock_poisoned_by_a_panic_still_locks() {
    let mutex = Arc::new(Mutex::new(1));
    let poisoner = mutex.clone();
    let panicked = thread::spawn(move || {
        let _guard = poisoner.lock().unwrap();
        panic!("poison the lock");
    })
    .join();

    assert!(panicked.is_err());
    assert!(mutex.is_poisoned());
    *lock(&mutex) += 1;
    assert_eq!(*lock(&mutex), 2);
}
