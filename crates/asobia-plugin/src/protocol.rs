//! The plugin protocol as data: method names, the handshake, how each
//! provider call and host call becomes a JSON-RPC request and back, and
//! how errors travel. Both sides use these functions, so the wire form is
//! written down once (`docs/spec/plugins.md` shows the same).
//!
//! Every function that reads from the wire answers with an error instead
//! of guessing: an answer of the wrong shape is a protocol error.

use asobia_api::wire::{HostCall, HostReply, ProviderCall, ProviderReply};
use asobia_api::{
    ClientCursor, CopyRecord, DirEntry, FsStat, HostError, HostOs, KnownDir, Permission,
    ProviderDescriptor, ProviderError, RegistryKey, RegistryValue, ScanRequest,
};
use asobia_rpc::RpcError;
use asobia_rpc::error::Code;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// The protocol version this build speaks. A plugin with another major
/// version is refused at the handshake; a newer minor is fine (it may only
/// add things).
pub const PROTOCOL: ProtocolVersion = ProtocolVersion { major: 1, minor: 2 };

/// A version of the plugin protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtocolVersion {
    pub major: u32,
    pub minor: u32,
}

/// Method names. The host calls `initialize`, `shutdown` and `provider.*`;
/// the plugin calls `host.*`, and only while it serves a call of the host.
pub mod methods {
    pub const INITIALIZE: &str = "initialize";
    pub const SHUTDOWN: &str = "shutdown";

    pub const PROVIDER_HEALTH: &str = "provider.health";
    pub const PROVIDER_ACCOUNTS: &str = "provider.accounts";
    pub const PROVIDER_SCAN: &str = "provider.scan";
    pub const PROVIDER_PLAYTIME: &str = "provider.playtime";
    pub const PROVIDER_LAUNCH_PLAN: &str = "provider.launch_plan";
    pub const PROVIDER_LAUNCH_NEWS: &str = "provider.launch_news";
    pub const PROVIDER_CHANGE_STAMP: &str = "provider.change_stamp";

    pub const HOST_KNOWN_DIR: &str = "host.known_dir";
    pub const HOST_STAT: &str = "host.stat";
    pub const HOST_LIST_DIR: &str = "host.list_dir";
    pub const HOST_READ_FILE: &str = "host.read_file";
    pub const HOST_READ_REGISTRY: &str = "host.read_registry";
}

/// Error codes of the plugin protocol, besides JSON-RPC's own and the
/// provider errors (4001 to 4005, [`ProviderError::code`]). The 5xxx range
/// was set aside for plugins in `docs/spec/ipc.md`.
pub mod codes {
    use asobia_rpc::error::Code;

    /// A host call failed; `params.error` is the host's error kind
    /// (`not_found`, `not_allowed`, ...).
    pub const HOST_ERROR: Code = Code {
        code: 5001,
        kind: "plugin.host_error",
        retryable: false,
    };
    /// A call came before `initialize`.
    pub const NOT_INITIALIZED: Code = Code {
        code: 5002,
        kind: "plugin.not_initialized",
        retryable: false,
    };
    /// The two sides speak different major versions.
    pub const VERSION_MISMATCH: Code = Code {
        code: 5003,
        kind: "plugin.version_mismatch",
        retryable: false,
    };
    /// The plugin cannot start with what `initialize` gave it (settings it
    /// does not understand, a permission it needs that was not granted).
    pub const REFUSED: Code = Code {
        code: 5004,
        kind: "plugin.refused",
        retryable: false,
    };
    /// The answer would be longer than the line limit; it was not sent.
    pub const RESULT_TOO_LARGE: Code = Code {
        code: 5005,
        kind: "plugin.result_too_large",
        retryable: false,
    };

    pub const ALL: &[Code] = &[
        HOST_ERROR,
        NOT_INITIALIZED,
        VERSION_MISMATCH,
        REFUSED,
        RESULT_TOO_LARGE,
    ];
}

/// Who the host is, in `initialize`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostInfo {
    pub name: String,
    pub version: String,
    pub os: HostOs,
}

/// `initialize`: the host's half of the handshake.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InitializeParams {
    pub protocol: ProtocolVersion,
    pub host: HostInfo,
    /// The id the host knows the plugin by; the plugin's descriptor must
    /// carry the same.
    pub plugin_id: String,
    /// What the host lets the plugin do. Every host call is checked
    /// against this list; asking for more is refused with `not_allowed`.
    pub granted: Vec<Permission>,
    /// The provider's own settings (Steam: `steam_dir`), as an object.
    pub settings: Map<String, Value>,
}

/// The plugin's half of the handshake.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InitializeResult {
    pub protocol: ProtocolVersion,
    pub descriptor: ProviderDescriptor,
}

/// The answer of `provider.change_stamp`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StampResult {
    pub stamp: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CopyParams {
    copy: CopyRecord,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct NewsParams {
    copy: CopyRecord,
    since: Option<ClientCursor>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct KnownDirParams {
    which: KnownDir,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PathParams {
    path: asobia_api::HostPath,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ListDirParams {
    dir: asobia_api::HostPath,
    max_entries: u32,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadFileParams {
    path: asobia_api::HostPath,
    max_bytes: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RegistryParams {
    key: RegistryKey,
}

/// Why a message from the other side was not understood. Carries no input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum WireError {
    #[error("unknown method")]
    UnknownMethod,
    #[error("params of the wrong shape")]
    BadParams,
    #[error("result of the wrong shape")]
    BadResult,
}

impl WireError {
    /// The JSON-RPC error to answer a request with.
    pub fn to_rpc(self, method: &str) -> RpcError {
        match self {
            WireError::UnknownMethod => RpcError::method_not_found(method),
            WireError::BadParams | WireError::BadResult => {
                RpcError::new(asobia_rpc::error::codes::INVALID_PARAMS)
            }
        }
    }
}

fn to_object<T: Serialize>(value: &T) -> Map<String, Value> {
    match serde_json::to_value(value) {
        Ok(Value::Object(map)) => map,
        // Every params type here is a struct: always an object.
        _ => Map::new(),
    }
}

fn from_params<T: DeserializeOwned>(params: &Map<String, Value>) -> Result<T, WireError> {
    serde_json::from_value(Value::Object(params.clone())).map_err(|_| WireError::BadParams)
}

fn from_result<T: DeserializeOwned>(result: Value) -> Result<T, WireError> {
    serde_json::from_value(result).map_err(|_| WireError::BadResult)
}

// ----- provider calls: host -> plugin ----------------------------------------

/// A provider call as a method and its params. The descriptor has no
/// method: the plugin gives it once, in its answer to `initialize`.
pub fn provider_request(call: &ProviderCall) -> Option<(&'static str, Map<String, Value>)> {
    use methods::*;
    Some(match call {
        ProviderCall::Descriptor => return None,
        ProviderCall::Health => (PROVIDER_HEALTH, Map::new()),
        ProviderCall::Accounts => (PROVIDER_ACCOUNTS, Map::new()),
        ProviderCall::Scan(request) => (PROVIDER_SCAN, to_object(request)),
        ProviderCall::Playtime => (PROVIDER_PLAYTIME, Map::new()),
        ProviderCall::LaunchPlan(copy) => (
            PROVIDER_LAUNCH_PLAN,
            to_object(&CopyParams {
                copy: (**copy).clone(),
            }),
        ),
        ProviderCall::LaunchNews { copy, since } => (
            PROVIDER_LAUNCH_NEWS,
            to_object(&NewsParams {
                copy: (**copy).clone(),
                since: *since,
            }),
        ),
        ProviderCall::ChangeStamp => (PROVIDER_CHANGE_STAMP, Map::new()),
    })
}

/// A `provider.*` request back into a call. `initialize` and `shutdown`
/// are not provider calls and give `UnknownMethod` here.
pub fn provider_call(method: &str, params: &Map<String, Value>) -> Result<ProviderCall, WireError> {
    use methods::*;
    Ok(match method {
        PROVIDER_HEALTH => ProviderCall::Health,
        PROVIDER_ACCOUNTS => ProviderCall::Accounts,
        PROVIDER_SCAN => ProviderCall::Scan(from_params::<ScanRequest>(params)?),
        PROVIDER_PLAYTIME => ProviderCall::Playtime,
        PROVIDER_LAUNCH_PLAN => {
            ProviderCall::LaunchPlan(Box::new(from_params::<CopyParams>(params)?.copy))
        }
        PROVIDER_LAUNCH_NEWS => {
            let news: NewsParams = from_params(params)?;
            ProviderCall::LaunchNews {
                copy: Box::new(news.copy),
                since: news.since,
            }
        }
        PROVIDER_CHANGE_STAMP => ProviderCall::ChangeStamp,
        _ => return Err(WireError::UnknownMethod),
    })
}

/// A provider's answer as the `result` of its request.
pub fn provider_result(reply: &ProviderReply) -> Value {
    let value = match reply {
        ProviderReply::Descriptor(d) => serde_json::to_value(d),
        ProviderReply::Health(h) => serde_json::to_value(h),
        ProviderReply::Accounts(a) => serde_json::to_value(a),
        ProviderReply::Scan(s) => serde_json::to_value(s),
        ProviderReply::Playtime(p) => serde_json::to_value(p),
        ProviderReply::LaunchPlan(p) => serde_json::to_value(p),
        ProviderReply::LaunchNews(n) => serde_json::to_value(n),
        ProviderReply::ChangeStamp(stamp) => serde_json::to_value(StampResult { stamp: *stamp }),
    };
    // The contract's types always serialize (the loop test checks it).
    value.unwrap_or(Value::Null)
}

/// The `result` of a provider call, as its JSON text, straight into the
/// answer's own type: no tree in between. What the daemon uses.
pub fn provider_reply_text(call: &ProviderCall, result: &str) -> Result<ProviderReply, WireError> {
    fn read<T: DeserializeOwned>(text: &str) -> Result<T, WireError> {
        serde_json::from_str(text).map_err(|_| WireError::BadResult)
    }
    Ok(match call {
        ProviderCall::Descriptor => ProviderReply::Descriptor(read(result)?),
        ProviderCall::Health => ProviderReply::Health(read(result)?),
        ProviderCall::Accounts => ProviderReply::Accounts(read(result)?),
        ProviderCall::Scan(_) => ProviderReply::Scan(read(result)?),
        ProviderCall::Playtime => ProviderReply::Playtime(read(result)?),
        ProviderCall::LaunchPlan(_) => ProviderReply::LaunchPlan(read(result)?),
        ProviderCall::LaunchNews { .. } => ProviderReply::LaunchNews(read(result)?),
        ProviderCall::ChangeStamp => ProviderReply::ChangeStamp(read::<StampResult>(result)?.stamp),
    })
}

/// The `result` of a provider call back into the answer it stands for.
pub fn provider_reply(call: &ProviderCall, result: Value) -> Result<ProviderReply, WireError> {
    Ok(match call {
        ProviderCall::Descriptor => ProviderReply::Descriptor(from_result(result)?),
        ProviderCall::Health => ProviderReply::Health(from_result(result)?),
        ProviderCall::Accounts => ProviderReply::Accounts(from_result(result)?),
        ProviderCall::Scan(_) => ProviderReply::Scan(from_result(result)?),
        ProviderCall::Playtime => ProviderReply::Playtime(from_result(result)?),
        ProviderCall::LaunchPlan(_) => ProviderReply::LaunchPlan(from_result(result)?),
        ProviderCall::LaunchNews { .. } => ProviderReply::LaunchNews(from_result(result)?),
        ProviderCall::ChangeStamp => {
            ProviderReply::ChangeStamp(from_result::<StampResult>(result)?.stamp)
        }
    })
}

// ----- host calls: plugin -> host --------------------------------------------

/// A host call as a method and its params. `os` has no method: the host
/// says it once, in `initialize`.
pub fn host_request(call: &HostCall) -> Option<(&'static str, Map<String, Value>)> {
    use methods::*;
    Some(match call {
        HostCall::Os => return None,
        HostCall::KnownDir { which } => {
            (HOST_KNOWN_DIR, to_object(&KnownDirParams { which: *which }))
        }
        HostCall::Stat { path } => (HOST_STAT, to_object(&PathParams { path: path.clone() })),
        HostCall::ListDir { dir, max_entries } => (
            HOST_LIST_DIR,
            to_object(&ListDirParams {
                dir: dir.clone(),
                max_entries: *max_entries,
            }),
        ),
        HostCall::ReadFile { path, max_bytes } => (
            HOST_READ_FILE,
            to_object(&ReadFileParams {
                path: path.clone(),
                max_bytes: *max_bytes,
            }),
        ),
        HostCall::ReadRegistry { key } => (
            HOST_READ_REGISTRY,
            to_object(&RegistryParams { key: key.clone() }),
        ),
    })
}

/// A `host.*` request back into a call.
pub fn host_call(method: &str, params: &Map<String, Value>) -> Result<HostCall, WireError> {
    let text = serde_json::to_string(params).map_err(|_| WireError::BadParams)?;
    host_call_text(method, &text)
}

/// A `host.*` request back into a call, its params read straight from
/// their JSON text into their own type (no tree; unknown members refused).
/// What the daemon uses on a plugin's lines.
pub fn host_call_text(method: &str, params: &str) -> Result<HostCall, WireError> {
    use methods::*;
    fn read<T: DeserializeOwned>(params: &str) -> Result<T, WireError> {
        serde_json::from_str(params).map_err(|_| WireError::BadParams)
    }
    Ok(match method {
        HOST_KNOWN_DIR => HostCall::KnownDir {
            which: read::<KnownDirParams>(params)?.which,
        },
        HOST_STAT => HostCall::Stat {
            path: read::<PathParams>(params)?.path,
        },
        HOST_LIST_DIR => {
            let p: ListDirParams = read(params)?;
            HostCall::ListDir {
                dir: p.dir,
                max_entries: p.max_entries,
            }
        }
        HOST_READ_FILE => {
            let p: ReadFileParams = read(params)?;
            HostCall::ReadFile {
                path: p.path,
                max_bytes: p.max_bytes,
            }
        }
        HOST_READ_REGISTRY => HostCall::ReadRegistry {
            key: read::<RegistryParams>(params)?.key,
        },
        _ => return Err(WireError::UnknownMethod),
    })
}

/// A host's answer as the `result` of its request. File contents become one
/// base64 string; the daemon writes that one streamed instead
/// (`host::write_read_file_reply`), this is the plain form for tests and
/// other hosts.
pub fn host_result(reply: &HostReply) -> Value {
    let value = match reply {
        HostReply::Os(os) => serde_json::to_value(os),
        HostReply::KnownDir(path) => serde_json::to_value(path),
        HostReply::Stat(stat) => serde_json::to_value(stat),
        HostReply::ListDir(entries) => serde_json::to_value(entries),
        HostReply::ReadFile(bytes) => Ok(Value::String(BASE64.encode(bytes))),
        HostReply::ReadRegistry(value) => serde_json::to_value(value),
    };
    value.unwrap_or(Value::Null)
}

/// The `result` of a host call back into the answer it stands for. A file
/// longer than the call's own `max_bytes` is a broken answer.
pub fn host_reply(call: &HostCall, result: Value) -> Result<HostReply, WireError> {
    Ok(match call {
        HostCall::Os => HostReply::Os(from_result::<HostOs>(result)?),
        HostCall::KnownDir { .. } => HostReply::KnownDir(from_result(result)?),
        HostCall::Stat { .. } => HostReply::Stat(from_result::<FsStat>(result)?),
        HostCall::ListDir { max_entries, .. } => {
            let entries: Vec<DirEntry> = from_result(result)?;
            if entries.len() > *max_entries as usize {
                return Err(WireError::BadResult);
            }
            HostReply::ListDir(entries)
        }
        HostCall::ReadFile { max_bytes, .. } => {
            let Value::String(text) = result else {
                return Err(WireError::BadResult);
            };
            // Checked before decoding: a text too long for `max_bytes` is
            // refused without making the bytes.
            if text.len() as u64 > base64_len(*max_bytes) {
                return Err(WireError::BadResult);
            }
            let bytes = BASE64.decode(text).map_err(|_| WireError::BadResult)?;
            if bytes.len() as u64 > *max_bytes {
                return Err(WireError::BadResult);
            }
            HostReply::ReadFile(bytes)
        }
        HostCall::ReadRegistry { .. } => {
            HostReply::ReadRegistry(from_result::<Option<RegistryValue>>(result)?)
        }
    })
}

/// The length of the padded base64 text of `bytes` bytes.
pub fn base64_len(bytes: u64) -> u64 {
    bytes.div_ceil(3).saturating_mul(4)
}

// ----- errors ----------------------------------------------------------------

fn error_with(code: Code, kind: String, error: Value) -> RpcError {
    RpcError {
        code: code.code,
        kind,
        retryable: code.retryable,
        params: [("error".to_owned(), error)].into_iter().collect(),
    }
}

/// A provider error as the JSON-RPC error of its call: its own code and
/// key, and the error itself in `params.error`.
pub fn provider_error(error: &ProviderError) -> RpcError {
    let code = Code {
        code: i64::from(error.code()),
        kind: error.key(),
        retryable: false,
    };
    let value = serde_json::to_value(error).unwrap_or(Value::Null);
    error_with(code, error.key().to_owned(), value)
}

/// The JSON-RPC error of a provider call back into the provider's error.
/// Anything that is not one (an unknown method, a refusal, a garbled
/// error) is a protocol error.
pub fn provider_error_from(error: &RpcError) -> ProviderError {
    error
        .params
        .get("error")
        .and_then(|e| serde_json::from_value::<ProviderError>(e.clone()).ok())
        .filter(|e| i64::from(e.code()) == error.code)
        .unwrap_or(ProviderError::Protocol)
}

/// A host error as the JSON-RPC error of its call.
pub fn host_error(error: HostError) -> RpcError {
    let value = serde_json::to_value(error).unwrap_or(Value::Null);
    error_with(codes::HOST_ERROR, codes::HOST_ERROR.kind.to_owned(), value)
}

/// The JSON-RPC error of a host call back into the host's error.
pub fn host_error_from(error: &RpcError) -> HostError {
    if error.code != codes::HOST_ERROR.code {
        return HostError::Protocol;
    }
    error
        .params
        .get("error")
        .and_then(|e| serde_json::from_value::<HostError>(e.clone()).ok())
        .unwrap_or(HostError::Protocol)
}

/// The plain error of the plugin's side (`codes`) as a JSON-RPC error.
pub fn plugin_error(code: Code) -> RpcError {
    RpcError::new(code)
}

/// `{}`: the result of `shutdown`.
pub fn empty_result() -> Value {
    json!({})
}

#[cfg(test)]
mod tests;
