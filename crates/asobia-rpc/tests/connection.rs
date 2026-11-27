//! A real server and a real client over the in-memory loopback: the whole
//! path of `docs/spec/ipc.md`, including hostile lines.

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test helpers, a panic fails the test"
)]

use std::sync::{Arc, Barrier, mpsc};
use std::thread;
use std::time::Duration;

use asobia_rpc::codec::Limits;
use asobia_rpc::error::codes;
use asobia_rpc::methods::events::{JobProgress, JobProgressEvent, JobState};
use asobia_rpc::methods::jobs::{JobId, JobTicket};
use asobia_rpc::methods::library::{
    GameDetails, GameGet, LibraryList, LibraryListParams, LibraryListResult,
};
use asobia_rpc::methods::saves::{SavesSnapshot, SnapshotParams};
use asobia_rpc::methods::{GameId, GameRef};
use std::io::Write;

use asobia_rpc::transport::{FrameSink, FrameSource, MemoryTransport, PipeWriter, pipe};
use asobia_rpc::{
    CallError, Client, Router, RpcError, Server, ServerInfo, StreamTransport, Transport, loopback,
};
use serde_json::{Value, json};

const WAIT: Duration = Duration::from_secs(5);

fn info() -> ServerInfo {
    ServerInfo {
        name: "test-daemon".into(),
        version: "0.0.0".into(),
        features: vec!["saves".into()],
    }
}

/// Serves `router` on one end of a loopback; returns the other end.
fn serve(router: Router, limits: Limits) -> MemoryTransport {
    let (server_side, client_side) = loopback(limits);
    let connection = Server::new(router, info())
        .with_limits(limits)
        .connection(server_side);
    thread::spawn(move || connection.run());
    client_side
}

fn greeted_client(router: Router) -> (Client, asobia_rpc::EventStream) {
    let (client, events) = Client::new(serve(router, Limits::default())).unwrap();
    client.hello("test", "0.0.0").unwrap();
    (client, events)
}

fn rpc_kind(err: CallError) -> String {
    match err {
        CallError::Rpc(e) => e.kind,
        other => panic!("expected an rpc error, got {other:?}"),
    }
}

/// Sends raw lines and reads raw answers, for input no client would send.
struct RawPeer {
    source: <MemoryTransport as Transport>::Source,
    sink: <MemoryTransport as Transport>::Sink,
}

impl RawPeer {
    fn new(router: Router, limits: Limits) -> Self {
        let (source, sink) = serve(router, limits).split();
        Self { source, sink }
    }

    fn send(&mut self, line: &str) {
        self.sink.send(line).unwrap();
    }

    fn recv(&mut self) -> Value {
        let line = self.source.recv().unwrap().expect("server closed");
        serde_json::from_str(&line).unwrap()
    }

    fn hello(&mut self) {
        self.send(r#"{"jsonrpc":"2.0","id":0,"method":"core.hello","params":{"client":{"name":"raw","version":"0"},"protocol":{"major":1,"minor":0}}}"#);
        assert!(self.recv().get("result").is_some());
    }
}

fn library_router() -> Router {
    Router::new().method::<LibraryList, _>(|_, _| {
        Ok(LibraryListResult {
            games: vec![],
            state_seq: 41,
            next_cursor: None,
        })
    })
}

#[test]
fn hello_then_call_round_trip() {
    let (client, events) = Client::new(serve(library_router(), Limits::default())).unwrap();
    let hello = client.hello("test", "0.0.0").unwrap();
    assert_eq!(hello.server.name, "test-daemon");
    assert_eq!(hello.protocol.major, 1);
    assert_eq!(hello.features, ["saves"]);
    let list = client
        .call::<LibraryList>(&LibraryListParams::default())
        .unwrap();
    assert_eq!(list.state_seq, 41);
    assert!(events.try_iter().next().is_none());
}

#[test]
fn calls_before_hello_are_refused() {
    let (client, _events) = Client::new(serve(library_router(), Limits::default())).unwrap();
    let err = client
        .call::<LibraryList>(&LibraryListParams::default())
        .unwrap_err();
    assert_eq!(rpc_kind(err), "protocol.hello_required");
    client.hello("test", "0").unwrap();
    assert_eq!(
        rpc_kind(client.hello("test", "0").unwrap_err()),
        "protocol.hello_repeated"
    );
}

#[test]
fn another_major_version_is_refused() {
    let mut peer = RawPeer::new(library_router(), Limits::default());
    peer.send(r#"{"jsonrpc":"2.0","id":1,"method":"core.hello","params":{"client":{"name":"x","version":"9"},"protocol":{"major":2,"minor":0}}}"#);
    let answer = peer.recv();
    assert_eq!(answer["id"], 1);
    assert_eq!(answer["error"]["code"], 1002);
    assert_eq!(
        answer["error"]["data"]["params"],
        json!({"server_major": 1, "client_major": 2})
    );
}

#[test]
fn unknown_method_and_bad_params() {
    let (client, _events) = greeted_client(library_router());
    let err = client
        .call::<GameGet>(&GameRef {
            game: GameId("g".into()),
        })
        .unwrap_err();
    assert_eq!(rpc_kind(err), "rpc.method_not_found");

    let mut peer = RawPeer::new(library_router(), Limits::default());
    peer.hello();
    peer.send(r#"{"jsonrpc":"2.0","id":5,"method":"library.list","params":"oops"}"#);
    let answer = peer.recv();
    assert_eq!(answer["id"], 5);
    assert_eq!(answer["error"]["data"]["kind"], "rpc.invalid_request");
}

#[test]
fn malformed_lines_get_errors_and_the_connection_survives() {
    let mut peer = RawPeer::new(library_router(), Limits::default());
    peer.hello();
    for line in ["{not json", "[1,2]", r#"{"jsonrpc":"2.0"}"#, "\u{0}\u{1}"] {
        peer.send(line);
        let answer = peer.recv();
        assert_eq!(answer["id"], Value::Null, "{line}");
        assert!(answer["error"]["code"].as_i64().unwrap() < 0, "{line}");
    }
    // Responses and unknown notifications get no answer at all.
    peer.send(r#"{"jsonrpc":"2.0","id":77,"result":1}"#);
    peer.send(r#"{"jsonrpc":"2.0","method":"no.such.event","params":{}}"#);
    peer.send(r#"{"jsonrpc":"2.0","id":6,"method":"library.list"}"#);
    let answer = peer.recv();
    assert_eq!(answer["id"], 6);
    assert_eq!(answer["result"]["state_seq"], 41);
}

/// A server on a raw byte pipe: the test writes any bytes, even ones the
/// `&str` API cannot carry, and reads the answers as frames. The frame
/// limit is the transport's (`StreamTransport::new`).
fn byte_server(limits: Limits) -> (PipeWriter, impl FrameSource) {
    let (to_server, server_reads) = pipe();
    let (server_writes, from_server) = pipe();
    let server_side = StreamTransport::new(server_reads, server_writes, limits);
    let connection = Server::new(library_router(), info()).connection(server_side);
    thread::spawn(move || connection.run());
    let (source, _sink) = StreamTransport::new(from_server, std::io::sink(), limits).split();
    (to_server, source)
}

fn next_answer(source: &mut impl FrameSource) -> Value {
    serde_json::from_str(&source.recv().unwrap().unwrap()).unwrap()
}

#[test]
fn oversize_lines_are_dropped_and_reported() {
    let limits = Limits {
        max_frame_bytes: 256,
        ..Limits::default()
    };
    let (mut to_server, mut source) = byte_server(limits);
    to_server.write_all(&[b'x'; 10_000]).unwrap();
    to_server.write_all(b"\n").unwrap();
    let answer = next_answer(&mut source);
    assert_eq!(answer["error"]["data"]["kind"], "protocol.frame_too_large");
    assert_eq!(answer["error"]["data"]["params"]["limit"], 256);

    // The next line is read normally.
    to_server
        .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"library.list\"}\n")
        .unwrap();
    let answer = next_answer(&mut source);
    assert_eq!(answer["id"], 1);
    assert_eq!(answer["error"]["data"]["kind"], "protocol.hello_required");
}

#[test]
fn non_utf8_lines_are_answered_with_a_parse_error() {
    let (mut to_server, mut source) = byte_server(Limits::default());
    to_server.write_all(b"\xff\xfe\xfd\n").unwrap();
    assert_eq!(
        next_answer(&mut source)["error"]["data"]["kind"],
        "rpc.parse_error"
    );
}

#[test]
fn answers_may_come_out_of_order() {
    // The first call waits until the second one has been answered.
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let release_rx = Arc::new(std::sync::Mutex::new(release_rx));
    let router = Router::new()
        .method::<GameGet, _>(move |_, _| {
            let _ = release_rx.lock().unwrap().recv_timeout(WAIT);
            Err(RpcError::new(codes::UNKNOWN_GAME))
        })
        .method::<LibraryList, _>(|_, _| {
            Ok(LibraryListResult {
                games: vec![],
                state_seq: 7,
                next_cursor: None,
            })
        });
    let (client, _events) = greeted_client(router);

    let slow = client
        .start::<GameGet>(&GameRef {
            game: GameId("g".into()),
        })
        .unwrap();
    let fast = client
        .start::<LibraryList>(&LibraryListParams::default())
        .unwrap();
    assert_eq!(fast.wait(WAIT).unwrap().state_seq, 7);
    release_tx.send(()).unwrap();
    assert_eq!(
        rpc_kind(slow.wait(WAIT).unwrap_err()),
        "library.unknown_game"
    );
}

#[test]
fn the_client_matches_answers_sent_in_reverse_order() {
    // A hand-written server that answers two requests last-first.
    let (server_side, client_side) = loopback(Limits::default());
    let (mut source, mut sink) = server_side.split();
    thread::spawn(move || {
        let mut ids = Vec::new();
        while ids.len() < 3 {
            let line = source.recv().unwrap().unwrap();
            let msg: Value = serde_json::from_str(&line).unwrap();
            ids.push((msg["id"].clone(), msg["method"].clone()));
        }
        for (id, method) in ids.into_iter().rev() {
            let result = match method.as_str() {
                Some("core.hello") => {
                    json!({"protocol":{"major":1,"minor":0},"server":{"name":"s","version":"0"}})
                }
                _ => json!({"games": [], "state_seq": id}),
            };
            sink.send(&json!({"jsonrpc":"2.0","id":id,"result":result}).to_string())
                .unwrap();
        }
    });
    let (client, _events) = Client::new(client_side).unwrap();
    let hello = client
        .start::<asobia_rpc::methods::handshake::Hello>(
            &asobia_rpc::methods::handshake::HelloParams {
                client: asobia_rpc::methods::handshake::PeerInfo {
                    name: "c".into(),
                    version: "0".into(),
                },
                protocol: asobia_rpc::methods::PROTOCOL_VERSION,
            },
        )
        .unwrap();
    let first = client
        .start::<LibraryList>(&LibraryListParams::default())
        .unwrap();
    let second = client
        .start::<LibraryList>(&LibraryListParams::default())
        .unwrap();
    let first_id: i128 = match first.id() {
        asobia_rpc::RequestId::Number(n) => *n,
        other => panic!("{other:?}"),
    };
    assert_eq!(second.wait(WAIT).unwrap().state_seq, (first_id + 1) as u64);
    assert_eq!(first.wait(WAIT).unwrap().state_seq, first_id as u64);
    hello.wait(WAIT).unwrap();
}

#[test]
fn events_flow_only_after_hello() {
    use asobia_rpc::methods::events::{GameStateChanged, GameStateEvent};
    use asobia_rpc::methods::library::PlayState;

    let (server_side, client_side) = loopback(Limits::default());
    let server = Server::new(library_router(), info());
    let bus = server.events();
    let connection = server.connection(server_side);
    thread::spawn(move || connection.run());
    let (client, events) = Client::new(client_side).unwrap();
    let state = |game: &str| GameStateChanged {
        game: GameId(game.into()),
        state: PlayState::Running,
        session: None,
        since: jiff::Timestamp::UNIX_EPOCH,
        playtime_s: None,
        last_played: None,
        copy: None,
    };

    assert_eq!(bus.emit::<GameStateEvent>(state("early")).unwrap(), 1);
    client.hello("test", "0").unwrap();
    assert_eq!(bus.emit::<GameStateEvent>(state("late")).unwrap(), 2);

    let note = events.recv_timeout(WAIT).unwrap();
    let event = note.event::<GameStateEvent>().unwrap().unwrap();
    assert_eq!((event.seq, event.payload.game.0.as_str()), (2, "late"));
    assert!(events.recv_timeout(Duration::from_millis(50)).is_err());
}

#[test]
fn events_arrive_as_typed_notifications() {
    let router = Router::new().method::<SavesSnapshot, _>(move |params: SnapshotParams, ctx| {
        let job = JobId("job-1".into());
        for (state, done) in [(JobState::Running, 1), (JobState::Done, 2)] {
            let progress = JobProgress {
                job: job.clone(),
                operation: "saves.snapshot".into(),
                game: Some(params.game.clone()),
                state,
                done,
                total: Some(2),
                result: None,
                error: None,
            };
            ctx.events().emit::<JobProgressEvent>(progress).unwrap();
        }
        Ok(JobTicket { job })
    });
    let (client, events) = greeted_client(router);
    let ticket = client
        .call::<SavesSnapshot>(&SnapshotParams {
            game: GameId("local-x".into()),
            label: None,
        })
        .unwrap();
    assert_eq!(ticket.job.0, "job-1");

    let mut seen = Vec::new();
    while seen.len() < 2 {
        let note = events.recv_timeout(WAIT).unwrap();
        let event = note
            .event::<JobProgressEvent>()
            .expect("a job.progress")
            .unwrap();
        seen.push((event.seq, event.payload.state));
    }
    // The bus numbers events from 1, in the order they were emitted.
    assert_eq!(seen, [(1, JobState::Running), (2, JobState::Done)]);
}

#[test]
fn a_handler_that_stops_on_cancel_answers_cancelled() {
    let started = Arc::new(Barrier::new(2));
    let started_in_handler = Arc::clone(&started);
    let router = Router::new().method::<LibraryList, _>(move |_, ctx| {
        started_in_handler.wait();
        while !ctx.is_cancelled() {
            thread::sleep(Duration::from_millis(2));
        }
        Err(RpcError::cancelled())
    });
    let (client, _events) = greeted_client(router);
    let call = client
        .start::<LibraryList>(&LibraryListParams::default())
        .unwrap();
    started.wait();
    call.cancel();
    assert_eq!(rpc_kind(call.wait(WAIT).unwrap_err()), "rpc.cancelled");
}

#[test]
fn a_timed_out_call_is_cancelled_on_the_server() {
    let (saw_cancel_tx, saw_cancel_rx) = mpsc::channel::<()>();
    let saw_cancel_tx = std::sync::Mutex::new(saw_cancel_tx);
    let router = Router::new().method::<LibraryList, _>(move |_, ctx| {
        let start = std::time::Instant::now();
        while !ctx.is_cancelled() {
            if start.elapsed() > WAIT {
                return Err(RpcError::internal());
            }
            thread::sleep(Duration::from_millis(2));
        }
        saw_cancel_tx.lock().unwrap().send(()).unwrap();
        Err(RpcError::cancelled())
    });
    let (client, _events) = greeted_client(router);
    let call = client
        .start::<LibraryList>(&LibraryListParams::default())
        .unwrap();
    let err = call.wait(Duration::from_millis(50)).unwrap_err();
    assert!(matches!(err, CallError::Timeout(_)));
    // The worker really saw the cancel the timeout sent.
    saw_cancel_rx.recv_timeout(WAIT).unwrap();
    // The connection still works.
    let err = client
        .call::<GameGet>(&GameRef {
            game: GameId("g".into()),
        })
        .unwrap_err();
    assert_eq!(rpc_kind(err), "rpc.method_not_found");
}

#[test]
fn too_many_running_requests_get_busy() {
    let gate = Arc::new(Barrier::new(2));
    let gate_in_handler = Arc::clone(&gate);
    let router = Router::new().method::<LibraryList, _>(move |_, _| {
        gate_in_handler.wait();
        Ok(LibraryListResult {
            games: vec![],
            state_seq: 0,
            next_cursor: None,
        })
    });
    let limits = Limits {
        max_in_flight: 1,
        ..Limits::default()
    };
    let (client, _events) = Client::new(serve(router, limits)).unwrap();
    client.hello("test", "0").unwrap();
    let first = client
        .start::<LibraryList>(&LibraryListParams::default())
        .unwrap();
    let err = client
        .call::<LibraryList>(&LibraryListParams::default())
        .unwrap_err();
    match err {
        CallError::Rpc(e) => {
            assert_eq!(e.kind, "protocol.busy");
            assert!(e.retryable);
        }
        other => panic!("{other:?}"),
    }
    gate.wait();
    first.wait(WAIT).unwrap();
}

#[test]
fn a_panicking_handler_answers_internal_and_the_server_lives_on() {
    let router = Router::new()
        .method::<GameGet, _>(|_, _| -> Result<GameDetails, RpcError> { panic!("handler bug") })
        .method::<LibraryList, _>(|_, _| {
            Ok(LibraryListResult {
                games: vec![],
                state_seq: 3,
                next_cursor: None,
            })
        });
    let (client, _events) = greeted_client(router);
    let err = client
        .call::<GameGet>(&GameRef {
            game: GameId("g".into()),
        })
        .unwrap_err();
    assert_eq!(rpc_kind(err), "rpc.internal");
    assert_eq!(
        client
            .call::<LibraryList>(&LibraryListParams::default())
            .unwrap()
            .state_seq,
        3
    );
}

#[test]
fn a_closed_connection_wakes_waiters_and_refuses_new_calls() {
    let (server_side, client_side) = loopback(Limits::default());
    let (client, events) = Client::new(client_side).unwrap();
    let call = client
        .start::<LibraryList>(&LibraryListParams::default())
        .unwrap();
    drop(server_side);
    assert!(matches!(call.wait(WAIT), Err(CallError::Disconnected)));
    assert!(client.is_closed());
    assert!(matches!(
        client.call::<LibraryList>(&LibraryListParams::default()),
        Err(CallError::Disconnected)
    ));
    assert!(events.recv_timeout(WAIT).is_err());
}

#[test]
fn a_server_answer_with_the_wrong_shape_is_a_decode_error() {
    let (server_side, client_side) = loopback(Limits::default());
    let (mut source, mut sink) = server_side.split();
    thread::spawn(move || {
        let line = source.recv().unwrap().unwrap();
        let msg: Value = serde_json::from_str(&line).unwrap();
        sink.send(&json!({"jsonrpc":"2.0","id":msg["id"],"result":{"games":"nope"}}).to_string())
            .unwrap();
    });
    let (client, _events) = Client::new(client_side).unwrap();
    let err = client
        .call::<LibraryList>(&LibraryListParams::default())
        .unwrap_err();
    assert!(matches!(err, CallError::Decode(_)), "{err:?}");
}
