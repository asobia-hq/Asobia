//! Every call and answer makes the trip through a JSON-RPC line and back.

use asobia_api::wire::{HostCall, HostReply, ProviderCall, ProviderReply};
use asobia_api::{
    AppKind, ClientCursor, ClientNews, CloudInfo, CopyFlags, CopyRecord, DirEntry, EntryKind,
    ExternalId, FsStat, HealthState, HostError, HostOs, HostPath, InstallState, KnownDir,
    LaunchExpectations, LaunchPlan, LaunchStep, ProviderError, ProviderHealth, RegistryHive,
    RegistryKey, RegistryValue, SaveRoots, ScanRequest, TrackingHint,
};
use asobia_rpc::message::{Message, Request, RequestId, Response};
use proptest::prelude::*;
use serde_json::Value;

use super::*;

fn copy() -> CopyRecord {
    CopyRecord {
        external_id: ExternalId("10".into()),
        account: None,
        title: Some("Ten".into()),
        kind: AppKind::Game,
        install: InstallState::NotInstalled,
        save_roots: SaveRoots::default(),
        local_assets: Vec::new(),
        remote_assets: Vec::new(),
        store_page: None,
        store_art: None,
        cloud: CloudInfo::default(),
        flags: CopyFlags::default(),
    }
}

/// A request goes out as a line and comes back as the same call.
fn provider_trip(call: &ProviderCall) -> ProviderCall {
    let (method, params) = provider_request(call).unwrap();
    let line = Message::Request(Request {
        id: RequestId::Number(1),
        method: method.into(),
        params,
    })
    .to_line();
    let Message::Request(back) = Message::parse(&line).unwrap() else {
        panic!("not a request")
    };
    provider_call(&back.method, &back.params).unwrap()
}

fn result_trip(value: Value) -> Value {
    let line = Message::Response(Response {
        id: Some(RequestId::Number(1)),
        outcome: Ok(value),
    })
    .to_line();
    let Message::Response(back) = Message::parse(&line).unwrap() else {
        panic!("not a response")
    };
    back.outcome.unwrap()
}

#[test]
fn every_provider_call_survives_the_trip() {
    let calls = [
        ProviderCall::Health,
        ProviderCall::Accounts,
        ProviderCall::Scan(ScanRequest {
            include_not_installed: true,
        }),
        ProviderCall::Playtime,
        ProviderCall::LaunchPlan(Box::new(copy())),
        ProviderCall::LaunchNews {
            copy: Box::new(copy()),
            since: Some(ClientCursor(u64::MAX)),
        },
        ProviderCall::LaunchNews {
            copy: Box::new(copy()),
            since: None,
        },
        ProviderCall::ChangeStamp,
    ];
    for call in calls {
        assert_eq!(provider_trip(&call), call);
    }
    assert!(provider_request(&ProviderCall::Descriptor).is_none());
}

#[test]
fn provider_answers_survive_the_trip() {
    let health = ProviderHealth {
        state: HealthState::Degraded,
        issues: Vec::new(),
    };
    let plan = LaunchPlan {
        steps: vec![LaunchStep::ClientCommand {
            client: HostPath::new(r"C:\Steam\steam.exe"),
            args: vec!["-silent".into(), "steam://rungameid/10".into()],
        }],
        tracking: TrackingHint::InstallDir {
            dirs: vec![HostPath::new(r"C:\Steam\steamapps\common\Ten")],
            exclude: Vec::new(),
        },
        expect: LaunchExpectations {
            start_timeout_secs: 300,
            client_may_prompt: true,
        },
    };
    let pairs = [
        (ProviderCall::Health, ProviderReply::Health(health)),
        (
            ProviderCall::LaunchPlan(Box::new(copy())),
            ProviderReply::LaunchPlan(plan),
        ),
        (
            ProviderCall::LaunchNews {
                copy: Box::new(copy()),
                since: None,
            },
            ProviderReply::LaunchNews(ClientNews {
                cursor: ClientCursor(7),
                said: None,
            }),
        ),
        (
            ProviderCall::ChangeStamp,
            ProviderReply::ChangeStamp(u64::MAX),
        ),
    ];
    for (call, reply) in pairs {
        let back = provider_reply(&call, result_trip(provider_result(&reply))).unwrap();
        assert_eq!(back, reply);
    }
    // An answer of another call's shape is refused, not guessed at.
    assert_eq!(
        provider_reply(&ProviderCall::ChangeStamp, Value::from(5)),
        Err(WireError::BadResult)
    );
}

#[test]
fn every_host_call_and_answer_survives_the_trip() {
    let key = RegistryKey {
        hive: RegistryHive::CurrentUser,
        path: r"Software\Valve\Steam".into(),
        value: "SteamPath".into(),
    };
    let pairs = [
        (
            HostCall::KnownDir {
                which: KnownDir::ProgramFilesX86,
            },
            HostReply::KnownDir(HostPath::new(r"C:\Program Files (x86)")),
        ),
        (
            HostCall::Stat {
                path: HostPath::new("/srv/games/steam"),
            },
            HostReply::Stat(FsStat {
                kind: EntryKind::Dir,
                size: 0,
                modified_unix: Some(-5),
                modified_nanos: Some(7),
            }),
        ),
        (
            HostCall::ListDir {
                dir: HostPath::new("/x"),
                max_entries: 2,
            },
            HostReply::ListDir(vec![
                DirEntry {
                    name: "a".into(),
                    kind: EntryKind::Link,
                },
                DirEntry {
                    name: "b \"quoted\"".into(),
                    kind: EntryKind::File,
                },
            ]),
        ),
        (
            HostCall::ReadFile {
                path: HostPath::new("/x/f"),
                max_bytes: 4,
            },
            HostReply::ReadFile(vec![0, 255, 10, 13]),
        ),
        (
            HostCall::ReadRegistry { key: key.clone() },
            HostReply::ReadRegistry(Some(RegistryValue::U64(u64::MAX))),
        ),
        (
            HostCall::ReadRegistry { key },
            HostReply::ReadRegistry(None),
        ),
    ];
    for (call, reply) in pairs {
        let (method, params) = host_request(&call).unwrap();
        assert_eq!(host_call(method, &params).unwrap(), call);
        let back = host_reply(&call, result_trip(host_result(&reply))).unwrap();
        assert_eq!(back, reply);
    }
    assert!(host_request(&HostCall::Os).is_none());
}

#[test]
fn a_host_answer_over_the_callers_own_limit_is_refused() {
    let read = HostCall::ReadFile {
        path: HostPath::new("/f"),
        max_bytes: 2,
    };
    assert_eq!(
        host_reply(&read, host_result(&HostReply::ReadFile(vec![1, 2, 3]))),
        Err(WireError::BadResult)
    );
    assert_eq!(
        host_reply(&read, Value::String("not base64!".into())),
        Err(WireError::BadResult)
    );
    let list = HostCall::ListDir {
        dir: HostPath::new("/d"),
        max_entries: 0,
    };
    let one = HostReply::ListDir(vec![DirEntry {
        name: "a".into(),
        kind: EntryKind::File,
    }]);
    assert_eq!(
        host_reply(&list, host_result(&one)),
        Err(WireError::BadResult)
    );
}

#[test]
fn errors_keep_their_codes_and_kinds() {
    for error in [
        ProviderError::StoreNotFound,
        ProviderError::Host {
            cause: HostError::AccessDenied,
        },
        ProviderError::Unsupported,
        ProviderError::Protocol,
        ProviderError::NotLaunchable,
    ] {
        let rpc = provider_error(&error);
        assert_eq!(rpc.code, i64::from(error.code()));
        assert_eq!(rpc.kind, error.key());
        let line = Message::Response(Response {
            id: Some(RequestId::Number(3)),
            outcome: Err(rpc),
        })
        .to_line();
        let Message::Response(back) = Message::parse(&line).unwrap() else {
            panic!()
        };
        assert_eq!(provider_error_from(&back.outcome.unwrap_err()), error);
    }
    for error in [
        HostError::NotFound,
        HostError::NotAllowed,
        HostError::TooLarge,
    ] {
        assert_eq!(host_error_from(&host_error(error)), error);
    }
    // Anything else is a protocol error, never a guess.
    let odd = RpcError::new(asobia_rpc::error::codes::INTERNAL);
    assert_eq!(provider_error_from(&odd), ProviderError::Protocol);
    assert_eq!(host_error_from(&odd), HostError::Protocol);
    // A code that does not match the error it carries is not believed.
    let mut lying = provider_error(&ProviderError::StoreNotFound);
    lying.code = 4005;
    assert_eq!(provider_error_from(&lying), ProviderError::Protocol);
}

#[test]
fn plugin_codes_are_in_the_plugin_range_and_unique() {
    let mut seen = Vec::new();
    for code in codes::ALL {
        assert!((5000..6000).contains(&code.code), "{}", code.kind);
        assert!(code.kind.starts_with("plugin."));
        assert!(!seen.contains(&code.code));
        seen.push(code.code);
    }
}

#[test]
fn the_handshake_reads_back() {
    let params = InitializeParams {
        protocol: PROTOCOL,
        host: HostInfo {
            name: "asobia-daemon".into(),
            version: "0.1.0".into(),
            os: HostOs::Windows,
        },
        plugin_id: "steam".into(),
        granted: vec![asobia_api::Permission::KnownDirs],
        settings: [("steam_dir".to_owned(), Value::from(r"D:\Steam"))]
            .into_iter()
            .collect(),
    };
    let text = serde_json::to_string(&params).unwrap();
    assert!(text.contains(r#""protocol":{"major":1,"minor":1}"#));
    assert_eq!(
        serde_json::from_str::<InitializeParams>(&text).unwrap(),
        params
    );
}

proptest! {
    /// The streamed answer to `host.read_file` is exactly the line the
    /// plain one would be, and reads back to the same bytes.
    #[test]
    fn a_streamed_file_answer_is_the_plain_one(bytes in proptest::collection::vec(any::<u8>(), 0..2000), id in 0u64..1_000_000) {
        let id = RequestId::Number(i128::from(id));
        let mut streamed = Vec::new();
        crate::host::write_file_answer(&mut streamed, &id, &bytes).unwrap();
        let plain = Message::Response(Response {
            id: Some(id),
            outcome: Ok(host_result(&HostReply::ReadFile(bytes.clone()))),
        })
        .to_line() + "\n";
        let streamed = String::from_utf8(streamed).unwrap();
        prop_assert_eq!(&Message::parse(streamed.trim_end()).unwrap(), &Message::parse(plain.trim_end()).unwrap());
        let Message::Response(r) = Message::parse(streamed.trim_end()).unwrap() else { panic!() };
        let call = HostCall::ReadFile { path: HostPath::new("/f"), max_bytes: 2000 };
        prop_assert_eq!(host_reply(&call, r.outcome.unwrap()).unwrap(), HostReply::ReadFile(bytes));
    }

    /// Whatever params a plugin or a host sends, reading them never panics.
    #[test]
    fn odd_params_never_panic(method in "(provider|host)\\.[a-z_]{0,12}", value in any::<i64>(), text in ".{0,20}") {
        let params: serde_json::Map<String, Value> = [
            ("path".to_owned(), Value::from(value)),
            ("copy".to_owned(), Value::from(text.clone())),
            ("which".to_owned(), Value::from(text)),
        ].into_iter().collect();
        let _ = provider_call(&method, &params);
        let _ = host_call(&method, &params);
    }
}
