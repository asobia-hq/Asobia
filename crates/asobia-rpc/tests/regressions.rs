//! Regression tests for the first red-team review of the protocol crate.
//! Each test names the finding it guards; each failed on the first version.

#![expect(clippy::unwrap_used, reason = "test helpers, a panic fails the test")]

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Barrier, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use asobia_rpc::codec::{FrameError, Limits};
use asobia_rpc::methods::GameId;
use asobia_rpc::methods::events::{GameStateChanged, GameStateEvent};
use asobia_rpc::methods::jobs::{JobId, JobTicket};
use asobia_rpc::methods::library::{LibraryList, LibraryListParams, LibraryListResult, PlayState};
use asobia_rpc::methods::saves::{SavesSnapshot, SnapshotParams};
use asobia_rpc::{
    CallError, Client, FrameSink, FrameSource, Method, NoParams, Router, RpcError, Server,
    ServerInfo, Transport, loopback,
};
use serde_json::{Value, json};

const WAIT: Duration = Duration::from_secs(5);

const HELLO: &str = r#"{"jsonrpc":"2.0","id":0,"method":"core.hello","params":{"client":{"name":"raw","version":"0"},"protocol":{"major":1,"minor":0}}}"#;

fn info() -> ServerInfo {
    ServerInfo {
        name: "t".into(),
        version: "0".into(),
        features: vec![],
    }
}

fn quiet() -> asobia_rpc::LogFn {
    Arc::new(|_| {})
}

fn lib_router() -> Router {
    Router::new().method::<LibraryList, _>(|_, ctx| {
        Ok(LibraryListResult {
            games: vec![],
            state_seq: ctx.events().state_seq(),
            next_cursor: None,
        })
    })
}

/// Serves `router` on a loopback; returns the raw client side and the
/// server thread.
fn serve_raw(
    router: Router,
    limits: Limits,
) -> (
    impl FrameSource,
    impl FrameSink,
    thread::JoinHandle<Result<(), FrameError>>,
) {
    let (server_side, client_side) = loopback(limits);
    let conn = Server::new(router, info())
        .with_limits(limits)
        .with_log(quiet())
        .connection(server_side);
    let handle = thread::spawn(move || conn.run());
    let (source, sink) = client_side.split();
    (source, sink, handle)
}

fn next(source: &mut impl FrameSource) -> Value {
    serde_json::from_str(&source.recv().unwrap().unwrap()).unwrap()
}

fn wait_finished<T>(handle: &thread::JoinHandle<T>, within: Duration) -> bool {
    let start = Instant::now();
    while !handle.is_finished() && start.elapsed() < within {
        thread::sleep(Duration::from_millis(5));
    }
    handle.is_finished()
}

// ----- 1: peer data in a thread name panicked the reader -----------------------

#[test]
fn f1_a_nul_in_the_method_name_does_not_kill_the_connection() {
    let (mut src, mut sink, handle) = serve_raw(lib_router(), Limits::default());
    sink.send(HELLO).unwrap();
    next(&mut src);
    sink.send(r#"{"jsonrpc":"2.0","id":1,"method":"a\u0000b"}"#)
        .unwrap();
    let answer = next(&mut src);
    assert_eq!(answer["id"], 1);
    assert_eq!(answer["error"]["data"]["kind"], "rpc.method_not_found");
    assert_eq!(answer["error"]["data"]["params"], json!({}), "not echoed");
    sink.send(r#"{"jsonrpc":"2.0","id":2,"method":"library.list"}"#)
        .unwrap();
    assert!(next(&mut src)["result"].is_object());
    assert!(!handle.is_finished());
}

// ----- 2: a cancel hid the result of a handler that finished anyway ------------

#[test]
fn f2_a_late_cancel_returns_the_real_result() {
    let started = Arc::new(AtomicBool::new(false));
    let jobs_started = Arc::new(AtomicUsize::new(0));
    let (go_tx, go_rx) = mpsc::channel::<()>();
    let go_rx = Mutex::new(go_rx);
    let (s2, j2) = (Arc::clone(&started), Arc::clone(&jobs_started));
    let router = Router::new().method::<SavesSnapshot, _>(move |_p: SnapshotParams, _ctx| {
        s2.store(true, Ordering::SeqCst);
        let _ = go_rx.lock().unwrap().recv_timeout(WAIT);
        j2.fetch_add(1, Ordering::SeqCst); // the side effect happened
        Ok(JobTicket {
            job: JobId("job-42".into()),
        })
    });
    let (client, _events) = client_for(router);
    let call = client
        .start::<SavesSnapshot>(&SnapshotParams {
            game: GameId("g".into()),
            label: None,
        })
        .unwrap();
    while !started.load(Ordering::SeqCst) {
        thread::sleep(Duration::from_millis(1));
    }
    call.cancel();
    thread::sleep(Duration::from_millis(50));
    go_tx.send(()).unwrap();
    let ticket = call.wait(WAIT).unwrap();
    assert_eq!(ticket.job.0, "job-42");
    assert_eq!(jobs_started.load(Ordering::SeqCst), 1);
}

fn client_for(router: Router) -> (Client, asobia_rpc::EventStream) {
    let (server_side, client_side) = loopback(Limits::default());
    let conn = Server::new(router, info())
        .with_log(quiet())
        .connection(server_side);
    thread::spawn(move || conn.run());
    let (client, events) = Client::new(client_side).unwrap();
    client.hello("t", "0").unwrap();
    (client, events)
}

// ----- 3: answers over the frame limit vanished --------------------------------

#[test]
fn f3_an_answer_over_the_limit_becomes_result_too_large() {
    let limits = Limits {
        max_frame_bytes: 300,
        ..Limits::default()
    };
    let router = Router::new().method::<LibraryList, _>(|_, _| {
        let game = asobia_rpc::methods::library::GameSummary {
            id: GameId("x".repeat(500)),
            title: "t".into(),
            sort_title: "t".into(),
            provider: "p".into(),
            provider_name: None,
            installed: true,
            playtime_s: 0,
            last_played: None,
            cover: None,
            seed_color: None,
            protection: asobia_rpc::methods::library::Protection::Off,
            trailer: None,
            accounts: Vec::new(),
            icon: None,
            header: None,
            state: Default::default(),
            hidden: false,
            install_block: None,
            installed_by: None,
        };
        Ok(LibraryListResult {
            games: vec![game],
            state_seq: 1,
            next_cursor: None,
        })
    });
    let (server_side, client_side) = loopback(limits);
    let conn = Server::new(router, info())
        .with_limits(limits)
        .with_log(quiet())
        .connection(server_side);
    thread::spawn(move || conn.run());
    let (client, _events) = Client::new(client_side).unwrap();
    client.hello("x", "0").unwrap();
    match client
        .start::<LibraryList>(&LibraryListParams::default())
        .unwrap()
        .wait(WAIT)
    {
        Err(CallError::Rpc(e)) => {
            assert_eq!(e.kind, "protocol.result_too_large");
            assert_eq!(e.params["limit"], 300);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn f3_an_error_that_cannot_carry_its_id_is_answered_with_id_null() {
    // A 128-byte id fits in a 250-byte request, but no error echoing it fits
    // in an answer: the answer comes with id null and nothing is echoed.
    let limits = Limits {
        max_frame_bytes: 250,
        ..Limits::default()
    };
    let (mut src, mut sink, _handle) = serve_raw(lib_router(), limits);
    let id = "i".repeat(128);
    sink.send(&format!(r#"{{"jsonrpc":"2.0","id":"{id}","method":"x"}}"#))
        .unwrap();
    let answer = next(&mut src);
    assert_eq!(answer["id"], Value::Null);
    assert_eq!(answer["error"]["data"]["kind"], "protocol.result_too_large");
    sink.send(r#"{"jsonrpc":"2.0","id":7,"method":"x"}"#)
        .unwrap();
    assert_eq!(next(&mut src)["id"], 7);
}

// ----- 4: dropping the client kept the connection open -------------------------

#[test]
fn f4_dropping_the_last_client_handle_closes_the_connection() {
    let (server_side, client_side) = loopback(Limits::default());
    let conn = Server::new(lib_router(), info())
        .with_log(quiet())
        .connection(server_side);
    let handle = thread::spawn(move || conn.run());
    let (client, events) = Client::new(client_side).unwrap();
    client.hello("x", "0").unwrap();
    drop(client);
    assert!(wait_finished(&handle, WAIT), "the server is still serving");
    assert!(events.recv_timeout(WAIT).is_err());
}

#[test]
fn f4_close_fails_pending_calls_at_once() {
    // The handler would answer only after the test ends (or never runs at
    // all: the hang-up may cancel it before it starts).
    let (_release, hold) = mpsc::channel::<()>();
    let hold = Mutex::new(hold);
    let router = Router::new().method::<LibraryList, _>(move |_, _| {
        let _ = hold.lock().unwrap().recv_timeout(WAIT);
        Ok(LibraryListResult {
            games: vec![],
            state_seq: 0,
            next_cursor: None,
        })
    });
    let (client, _events) = client_for(router);
    let call = client
        .start::<LibraryList>(&LibraryListParams::default())
        .unwrap();
    let start = Instant::now();
    client.close();
    assert!(matches!(call.wait(WAIT), Err(CallError::Disconnected)));
    assert!(start.elapsed() < Duration::from_secs(1));
    assert!(client.is_closed());
    assert!(matches!(
        client.call::<LibraryList>(&LibraryListParams::default()),
        Err(CallError::Disconnected)
    ));
}

// ----- 5: no back-pressure ------------------------------------------------------

/// A sink whose writes never return until the test ends: a client that
/// stopped reading its pipe.
struct StuckSink(Arc<Mutex<mpsc::Receiver<()>>>);

impl FrameSink for StuckSink {
    fn send(&mut self, _frame: &str) -> Result<(), FrameError> {
        let _ = self.0.lock().unwrap().recv();
        Err(FrameError::Io(std::io::ErrorKind::BrokenPipe.into()))
    }
}

struct StuckTransport<S> {
    source: S,
    sink: StuckSink,
}

impl<S: FrameSource> Transport for StuckTransport<S> {
    type Source = S;
    type Sink = StuckSink;
    fn split(self) -> (S, StuckSink) {
        (self.source, self.sink)
    }
}

#[test]
fn f5_a_client_that_never_reads_is_closed_and_blocks_nobody() {
    let limits = Limits {
        max_queued_bytes: 4096,
        ..Limits::default()
    };
    let (server_side, client_side) = loopback(limits);
    let (source, _unused_sink) = server_side.split();
    let (_release, stuck) = mpsc::channel::<()>();
    let transport = StuckTransport {
        source,
        sink: StuckSink(Arc::new(Mutex::new(stuck))),
    };
    let closed_logged = Arc::new(AtomicBool::new(false));
    let logged = Arc::clone(&closed_logged);
    let server = Server::new(lib_router(), info())
        .with_limits(limits)
        .with_log(Arc::new(move |line: &str| {
            assert!(!line.contains("xyz"), "no peer data in the log");
            logged.store(true, Ordering::SeqCst);
        }));
    let bus = server.events();
    let conn = server.connection(transport);
    let handle = thread::spawn(move || conn.run());
    let (_src, mut sink) = client_side.split();
    sink.send(HELLO).unwrap();
    // Every bad line gets an answer that cannot be written.
    let start = Instant::now();
    for _ in 0..200 {
        if sink.send("xyz").is_err() {
            break;
        }
        // Events never block either.
        bus.emit::<GameStateEvent>(GameStateChanged {
            game: GameId("g".into()),
            state: PlayState::Idle,
            session: None,
            since: jiff::Timestamp::UNIX_EPOCH,
            playtime_s: None,
            last_played: None,
            copy: None,
        })
        .unwrap();
    }
    assert!(start.elapsed() < WAIT);
    assert!(
        wait_finished(&handle, WAIT),
        "the connection was not closed"
    );
    assert!(closed_logged.load(Ordering::SeqCst));
}

#[test]
fn f5_a_client_that_ignores_events_still_gets_answers() {
    let limits = Limits {
        max_queued_events: 10,
        ..Limits::default()
    };
    let (server_side, client_side) = loopback(limits);
    let server = Server::new(lib_router(), info()).with_log(quiet());
    let bus = server.events();
    let conn = server.connection(server_side);
    thread::spawn(move || conn.run());
    let (client, events) = Client::with_limits(client_side, limits).unwrap();
    client.hello("x", "0").unwrap();
    for _ in 0..500 {
        bus.emit::<GameStateEvent>(GameStateChanged {
            game: GameId("g".into()),
            state: PlayState::Idle,
            session: None,
            since: jiff::Timestamp::UNIX_EPOCH,
            playtime_s: None,
            last_played: None,
            copy: None,
        })
        .unwrap();
    }
    // The reader thread is not stuck on the full event queue.
    let list = client
        .call::<LibraryList>(&LibraryListParams::default())
        .unwrap();
    assert_eq!(list.state_seq, 500);
    let kept: Vec<u64> = events
        .try_iter()
        .map(|n| n.event::<GameStateEvent>().unwrap().unwrap().seq)
        .collect();
    assert_eq!(
        kept,
        (1..=10).collect::<Vec<u64>>(),
        "the rest is a gap in seq"
    );
}

// ----- 6: a hang-up did not cancel running handlers ----------------------------

#[test]
fn f6_a_hang_up_cancels_running_handlers() {
    let saw_cancel = Arc::new(AtomicBool::new(false));
    let started = Arc::new(Barrier::new(2));
    let (s2, st2) = (Arc::clone(&saw_cancel), Arc::clone(&started));
    let router = Router::new().method::<LibraryList, _>(move |_, ctx| {
        st2.wait();
        let start = Instant::now();
        while start.elapsed() < WAIT {
            if ctx.is_cancelled() {
                s2.store(true, Ordering::SeqCst);
                return Err(RpcError::cancelled());
            }
            thread::sleep(Duration::from_millis(5));
        }
        Ok(LibraryListResult {
            games: vec![],
            state_seq: 0,
            next_cursor: None,
        })
    });
    let (mut src, mut sink, handle) = serve_raw(router, Limits::default());
    sink.send(HELLO).unwrap();
    next(&mut src);
    sink.send(r#"{"jsonrpc":"2.0","id":1,"method":"library.list"}"#)
        .unwrap();
    started.wait();
    drop(sink);
    drop(src);
    handle.join().unwrap().unwrap();
    assert!(saw_cancel.load(Ordering::SeqCst));
}

#[test]
fn f6_run_returns_even_when_a_handler_ignores_the_cancel() {
    let started = Arc::new(Barrier::new(2));
    let st2 = Arc::clone(&started);
    let (_release, stuck) = mpsc::channel::<()>();
    let stuck = Mutex::new(stuck);
    let router = Router::new().method::<LibraryList, _>(move |_, _| {
        st2.wait();
        let _ = stuck.lock().unwrap().recv(); // never returns during the test
        Ok(LibraryListResult {
            games: vec![],
            state_seq: 0,
            next_cursor: None,
        })
    });
    let (mut src, mut sink, handle) = serve_raw(router, Limits::default());
    sink.send(HELLO).unwrap();
    next(&mut src);
    sink.send(r#"{"jsonrpc":"2.0","id":1,"method":"library.list"}"#)
        .unwrap();
    started.wait();
    drop(sink);
    drop(src);
    assert!(wait_finished(
        &handle,
        asobia_rpc::server::DETACH_AFTER + WAIT
    ));
}

// ----- 7: rpc.* handlers were routed --------------------------------------------

#[test]
fn f7_an_rpc_prefixed_method_is_not_routed() {
    struct Weird;
    impl Method for Weird {
        const NAME: &'static str = "rpc.weird";
        type Params = NoParams;
        type Result = NoParams;
    }
    let router = Router::new().method::<Weird, _>(|_, _| Ok(NoParams {}));
    let (client, _events) = client_for(router);
    match client.call::<Weird>(&NoParams {}) {
        Err(CallError::Rpc(e)) => assert_eq!(e.kind, "rpc.method_not_found"),
        other => panic!("{other:?}"),
    }
}

// ----- 8: ids above i64::MAX were refused ---------------------------------------

#[test]
fn f8_the_largest_u64_id_is_answered_with_the_same_id() {
    let (mut src, mut sink, _handle) = serve_raw(lib_router(), Limits::default());
    sink.send(HELLO).unwrap();
    next(&mut src);
    sink.send(r#"{"jsonrpc":"2.0","id":18446744073709551615,"method":"library.list"}"#)
        .unwrap();
    let answer = next(&mut src);
    assert_eq!(answer["id"], json!(u64::MAX));
    assert!(answer["result"].is_object(), "{answer}");
}

// ----- 10: an error with id null left every caller waiting 30 s -----------------

#[test]
fn f10_an_error_with_id_null_fails_the_waiting_calls_at_once() {
    let (server_side, client_side) = loopback(Limits::default());
    let (mut source, mut sink) = server_side.split();
    thread::spawn(move || {
        // Read the call, then answer as if its line had been unreadable.
        let _ = source.recv();
        sink.send(
            &json!({"jsonrpc":"2.0","id":null,"error":{"code":1003,
            "message":"protocol.frame_too_large",
            "data":{"kind":"protocol.frame_too_large","retryable":false,"params":{}}}})
            .to_string(),
        )
        .unwrap();
        // Keep the connection open.
        let _ = source.recv();
    });
    let (client, _events) = Client::new(client_side).unwrap();
    let start = Instant::now();
    match client.call::<LibraryList>(&LibraryListParams::default()) {
        Err(CallError::Rpc(e)) => assert_eq!(e.kind, "protocol.frame_too_large"),
        other => panic!("{other:?}"),
    }
    assert!(start.elapsed() < Duration::from_secs(2));
}

// ----- tests the review asked for -------------------------------------------------

#[test]
fn a_running_id_is_refused_as_duplicate() {
    let gate = Arc::new(Barrier::new(2));
    let gate2 = Arc::clone(&gate);
    let router = Router::new().method::<LibraryList, _>(move |_, _| {
        gate2.wait();
        Ok(LibraryListResult {
            games: vec![],
            state_seq: 0,
            next_cursor: None,
        })
    });
    let (mut src, mut sink, _handle) = serve_raw(router, Limits::default());
    sink.send(HELLO).unwrap();
    next(&mut src);
    sink.send(r#"{"jsonrpc":"2.0","id":"a","method":"library.list"}"#)
        .unwrap();
    sink.send(r#"{"jsonrpc":"2.0","id":"a","method":"library.list"}"#)
        .unwrap();
    let answer = next(&mut src);
    assert_eq!(answer["id"], "a");
    assert_eq!(answer["error"]["data"]["kind"], "protocol.duplicate_id");
    gate.wait();
    assert!(next(&mut src)["result"].is_object());
}

#[test]
fn ids_leave_the_running_set_so_many_sequential_calls_work() {
    let (client, _events) = client_for(lib_router());
    for _ in 0..200 {
        client
            .call::<LibraryList>(&LibraryListParams::default())
            .unwrap();
    }
}

#[test]
fn an_id_can_be_reused_after_its_answer_and_a_stale_cancel_is_ignored() {
    let (mut src, mut sink, _handle) = serve_raw(lib_router(), Limits::default());
    sink.send(HELLO).unwrap();
    next(&mut src);
    for _ in 0..50 {
        sink.send(r#"{"jsonrpc":"2.0","id":5,"method":"library.list"}"#)
            .unwrap();
        assert!(next(&mut src)["result"].is_object());
        sink.send(r#"{"jsonrpc":"2.0","method":"rpc.cancel","params":{"id":5}}"#)
            .unwrap();
    }
}

#[test]
fn the_in_flight_limit_holds_under_a_burst() {
    let running = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    let (r2, p2) = (Arc::clone(&running), Arc::clone(&peak));
    let router = Router::new().method::<LibraryList, _>(move |_, _| {
        let now = r2.fetch_add(1, Ordering::SeqCst) + 1;
        p2.fetch_max(now, Ordering::SeqCst);
        thread::sleep(Duration::from_millis(10));
        r2.fetch_sub(1, Ordering::SeqCst);
        Ok(LibraryListResult {
            games: vec![],
            state_seq: 0,
            next_cursor: None,
        })
    });
    let (mut src, mut sink, _handle) = serve_raw(router, Limits::default());
    sink.send(HELLO).unwrap();
    next(&mut src);
    for i in 1..=200 {
        sink.send(&format!(
            r#"{{"jsonrpc":"2.0","id":{i},"method":"library.list"}}"#
        ))
        .unwrap();
    }
    let mut busy = 0;
    for _ in 0..200 {
        let answer = next(&mut src);
        if answer["error"]["data"]["kind"] == "protocol.busy" {
            assert_eq!(answer["error"]["data"]["retryable"], true);
            busy += 1;
        }
    }
    assert!(peak.load(Ordering::SeqCst) <= Limits::DEFAULT_MAX_IN_FLIGHT);
    assert!(busy > 0, "a burst of 200 must hit the limit of 64");
}

#[test]
fn events_go_out_in_seq_order_even_from_many_threads() {
    let (server_side, client_side) = loopback(Limits::default());
    let server = Server::new(lib_router(), info()).with_log(quiet());
    let bus = server.events();
    let conn = server.connection(server_side);
    thread::spawn(move || conn.run());
    let (client, events) = Client::new(client_side).unwrap();
    client.hello("x", "0").unwrap();
    let threads: Vec<_> = (0..4)
        .map(|_| {
            let bus = bus.clone();
            thread::spawn(move || {
                for _ in 0..50 {
                    bus.emit::<GameStateEvent>(GameStateChanged {
                        game: GameId("g".into()),
                        state: PlayState::Idle,
                        session: None,
                        since: jiff::Timestamp::UNIX_EPOCH,
                        playtime_s: None,
                        last_played: None,
                        copy: None,
                    })
                    .unwrap();
                }
            })
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }
    let seqs: Vec<u64> = (0..200)
        .map(|_| {
            events
                .recv_timeout(WAIT)
                .unwrap()
                .event::<GameStateEvent>()
                .unwrap()
                .unwrap()
                .seq
        })
        .collect();
    assert_eq!(seqs, (1..=200).collect::<Vec<u64>>());
}

// ----- second review ---------------------------------------------------------------

fn state(game: &str) -> GameStateChanged {
    GameStateChanged {
        game: GameId(game.into()),
        state: PlayState::Idle,
        session: None,
        since: jiff::Timestamp::UNIX_EPOCH,
        playtime_s: None,
        last_played: None,
        copy: None,
    }
}

#[test]
fn n5_a_logger_that_emits_does_not_deadlock_the_bus() {
    let limits = Limits {
        max_frame_bytes: 150,
        ..Limits::default()
    };
    let (server_side, client_side) = loopback(limits);
    let slot: Arc<Mutex<Option<asobia_rpc::EventBus>>> = Arc::new(Mutex::new(None));
    let logger_slot = Arc::clone(&slot);
    let log: asobia_rpc::LogFn = Arc::new(move |_line: &str| {
        let bus = logger_slot.lock().unwrap().clone();
        if let Some(bus) = bus {
            let _ = bus.emit::<GameStateEvent>(state("log"));
        }
    });
    let server = Server::new(lib_router(), info())
        .with_limits(limits)
        .with_log(log);
    *slot.lock().unwrap() = Some(server.events());
    let conn = server.connection(server_side);
    thread::spawn(move || conn.run());
    let (client, _events) = Client::with_limits(client_side, limits).unwrap();
    client.hello("x", "0").unwrap();
    let bus = server.events();
    // Too large for the connection's frame limit: logged, and the logger emits.
    let emit = thread::spawn(move || bus.emit::<GameStateEvent>(state(&"x".repeat(300))));
    assert!(wait_finished(&emit, WAIT), "emit deadlocked");
}

#[test]
fn n2_a_daemon_that_stops_reading_blocks_neither_calls_nor_close() {
    let (server_side, client_side) = loopback(Limits::default());
    let (_server_source, _server_sink) = server_side.split();
    let (source, _unused) = client_side.split();
    let (_release, forever) = mpsc::channel::<()>();
    let transport = StuckTransport {
        source,
        sink: StuckSink(Arc::new(Mutex::new(forever))),
    };
    let (client, _events) = Client::new(transport).unwrap();
    let caller = client.clone();
    let call = thread::spawn(move || {
        caller
            .start::<LibraryList>(&LibraryListParams::default())
            .and_then(|call| call.wait(Duration::from_millis(300)))
    });
    assert!(wait_finished(&call, WAIT), "the call is stuck in the send");
    assert!(matches!(call.join().unwrap(), Err(CallError::Timeout(_))));
    let closer = client.clone();
    let close = thread::spawn(move || closer.close());
    assert!(wait_finished(&close, WAIT), "close is stuck");
    let dropper = thread::spawn(move || drop(client));
    assert!(wait_finished(&dropper, WAIT), "drop is stuck");
}

#[test]
fn n3_dropped_events_are_counted_even_at_the_end_of_a_burst() {
    for queue in [0, 1] {
        let limits = Limits {
            max_queued_events: queue,
            ..Limits::default()
        };
        let (server_side, client_side) = loopback(limits);
        let server = Server::new(lib_router(), info()).with_log(quiet());
        let bus = server.events();
        let conn = server.connection(server_side);
        thread::spawn(move || conn.run());
        let (client, events) = Client::with_limits(client_side, limits).unwrap();
        client.hello("x", "0").unwrap();
        for i in 0..3 {
            bus.emit::<GameStateEvent>(state(&format!("g{i}"))).unwrap();
        }
        // An answer after the events: by then the reader has seen all three.
        client
            .call::<LibraryList>(&LibraryListParams::default())
            .unwrap();
        let first = events.recv_timeout(WAIT).unwrap();
        assert_eq!(first.event::<GameStateEvent>().unwrap().unwrap().seq, 1);
        assert_eq!(events.missed(), 2, "queue {queue}: the two dropped events");
        assert_eq!(events.missed(), 0, "the count resets");
    }
}
