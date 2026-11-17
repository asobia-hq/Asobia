//! The JSON-RPC 2.0 messages and how one line of text becomes one of them.
//!
//! A line is first parsed into a plain JSON value and then classified by
//! hand. That keeps every rule visible in one place ([`Message::parse`])
//! and lets the server answer a broken request with its own id when the id
//! itself was fine.

use serde_json::{Map, Value, json};

use crate::error::{ErrorObject, RpcError, codes};
use crate::method::{Event, EventEnvelope};

pub const JSONRPC_VERSION: &str = "2.0";

/// The deepest JSON a message may be, counting the message object itself:
/// one less than the recursion limit of `serde_json` (128). Deeper is
/// `rpc.parse_error`, so
/// hostile input cannot overflow the stack.
pub const MAX_JSON_DEPTH: usize = 127;

/// A request id: an integer or a string, chosen by the caller.
///
/// - An integer is any whole number from `i64::MIN` to `u64::MAX`.
/// - A string has at most [`MAX_TEXT_ID_BYTES`] bytes.
/// - `1` and `"1"` are different ids.
/// - JSON-RPC also allows fractions and `null`; Asobia refuses both.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum RequestId {
    /// Always within `i64::MIN..=u64::MAX` (see [`RequestId::number`]).
    Number(i128),
    Text(String),
}

/// The longest string id, in bytes. A longer one is `rpc.invalid_request`
/// and answered with id `null` (never echoed back).
pub const MAX_TEXT_ID_BYTES: usize = 128;

impl RequestId {
    /// A numeric id, `None` outside `i64::MIN..=u64::MAX`.
    pub fn number(n: i128) -> Option<Self> {
        (i128::from(i64::MIN)..=i128::from(u64::MAX))
            .contains(&n)
            .then_some(Self::Number(n))
    }

    pub(crate) fn to_json(&self) -> Value {
        match self {
            Self::Number(n) => match (i64::try_from(*n), u64::try_from(*n)) {
                (Ok(signed), _) => Value::from(signed),
                (_, Ok(unsigned)) => Value::from(unsigned),
                // Unreachable for ids made by `number` or `from_json`.
                _ => Value::Null,
            },
            Self::Text(s) => Value::from(s.as_str()),
        }
    }

    pub(crate) fn from_json(value: &Value) -> Option<Self> {
        match value {
            Value::Number(n) => n
                .as_i64()
                .map(i128::from)
                .or_else(|| n.as_u64().map(i128::from))
                .map(Self::Number),
            Value::String(s) if s.len() <= MAX_TEXT_ID_BYTES => Some(Self::Text(s.clone())),
            _ => None,
        }
    }
}

impl std::fmt::Display for RequestId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Number(n) => write!(f, "{n}"),
            Self::Text(s) => write!(f, "{s:?}"),
        }
    }
}

/// A call that expects an answer.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub id: RequestId,
    pub method: String,
    /// Always an object on the wire, `{}` when the method takes nothing.
    pub params: Map<String, Value>,
}

/// A one-way message: no id, no answer. Events from the daemon and
/// `rpc.cancel` from the client are notifications.
#[derive(Debug, Clone, PartialEq)]
pub struct Notification {
    pub method: String,
    pub params: Map<String, Value>,
}

impl Notification {
    /// Reads this notification as event `E`. `None` when it is another
    /// event; `Some(Err)` when it is `E` but has the wrong shape.
    pub fn event<E: Event>(&self) -> Option<Result<EventEnvelope<E::Payload>, serde_json::Error>> {
        (self.method == E::NAME).then(|| serde_json::from_value(Value::Object(self.params.clone())))
    }
}

/// The answer to a request.
#[derive(Debug, Clone, PartialEq)]
pub struct Response {
    /// `None` (JSON `null`) only when the request's id could not be read.
    pub id: Option<RequestId>,
    pub outcome: Result<Value, RpcError>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    Request(Request),
    Notification(Notification),
    Response(Response),
}

/// Why a line is not a valid message, with the id to answer to when the
/// line had a readable one.
#[derive(Debug, Clone, PartialEq)]
pub struct Invalid {
    pub id: Option<RequestId>,
    pub error: RpcError,
}

impl Message {
    /// Classifies one line. Never panics, whatever the input.
    ///
    /// Rules (see `docs/spec/ipc.md`, "Messages"):
    /// - the line is one JSON object (batches, that is arrays, are refused);
    /// - `"jsonrpc": "2.0"`;
    /// - `method` (a string) makes it a request (with `id`) or a
    ///   notification (without);
    /// - `id` is an integer or a string; `params` is an object or missing;
    /// - otherwise exactly one of `result` and `error` makes it a response.
    pub fn parse(line: &str) -> Result<Self, Invalid> {
        let value: Value = serde_json::from_str(line).map_err(|_| Invalid {
            id: None,
            error: RpcError::new(codes::PARSE_ERROR),
        })?;
        let Value::Object(mut obj) = value else {
            return Err(invalid(None, "not_an_object"));
        };
        let id_field = obj.remove("id");
        let id = id_field.as_ref().and_then(RequestId::from_json);

        if obj.get("jsonrpc").and_then(Value::as_str) != Some(JSONRPC_VERSION) {
            return Err(invalid(id, "jsonrpc_version"));
        }

        if let Some(method) = obj.remove("method") {
            let Value::String(method) = method else {
                return Err(invalid(id, "method_not_a_string"));
            };
            let params = match obj.remove("params") {
                None => Map::new(),
                Some(Value::Object(params)) => params,
                Some(_) => return Err(invalid(id, "params_not_an_object")),
            };
            return match (id_field, id) {
                (None, _) => Ok(Self::Notification(Notification { method, params })),
                (Some(_), Some(id)) => Ok(Self::Request(Request { id, method, params })),
                (Some(_), None) => Err(invalid(None, "bad_id")),
            };
        }

        let outcome = match (obj.remove("result"), obj.remove("error")) {
            (Some(result), None) => Ok(result),
            (None, Some(error)) => {
                let error: ErrorObject = serde_json::from_value(error)
                    .map_err(|_| invalid(id.clone(), "bad_error_object"))?;
                Err(RpcError::from(error))
            }
            _ => return Err(invalid(id, "neither_request_nor_response")),
        };
        match id_field {
            Some(Value::Null) => Ok(Self::Response(Response { id: None, outcome })),
            Some(_) if id.is_some() => Ok(Self::Response(Response { id, outcome })),
            _ => Err(invalid(None, "bad_id")),
        }
    }

    /// The message as one line of compact JSON, without the trailing `\n`.
    /// Compact JSON never contains a raw line break, so the line is a frame.
    pub fn to_line(&self) -> String {
        let mut obj = Map::new();
        obj.insert("jsonrpc".into(), JSONRPC_VERSION.into());
        match self {
            Self::Request(r) => {
                obj.insert("id".into(), r.id.to_json());
                obj.insert("method".into(), r.method.as_str().into());
                obj.insert("params".into(), Value::Object(r.params.clone()));
            }
            Self::Notification(n) => {
                obj.insert("method".into(), n.method.as_str().into());
                obj.insert("params".into(), Value::Object(n.params.clone()));
            }
            Self::Response(r) => {
                let id = r.id.as_ref().map_or(Value::Null, RequestId::to_json);
                obj.insert("id".into(), id);
                match &r.outcome {
                    Ok(result) => obj.insert("result".into(), result.clone()),
                    Err(err) => obj.insert("error".into(), error_json(err)),
                };
            }
        }
        Value::Object(obj).to_string()
    }
}

/// The wire form of [`RpcError`], the same as its `Serialize` impl but
/// without a `Result`: building a `Value` by hand cannot fail.
fn error_json(err: &RpcError) -> Value {
    json!({
        "code": err.code,
        "message": err.kind,
        "data": {"kind": err.kind, "retryable": err.retryable, "params": Value::Object(err.params.clone())},
    })
}

/// `rpc.invalid_request` with a short machine reason (never the input).
fn invalid(id: Option<RequestId>, reason: &str) -> Invalid {
    Invalid {
        id,
        error: RpcError::new(codes::INVALID_REQUEST).with("reason", reason),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(line: &str) -> String {
        Message::parse(line).unwrap_err().error.kind
    }

    #[test]
    fn request_notification_and_response_round_trip() {
        let mut params = Map::new();
        params.insert("game".into(), "local-x".into());
        let messages = [
            Message::Request(Request {
                id: RequestId::Number(7),
                method: "game.get".into(),
                params: params.clone(),
            }),
            Message::Request(Request {
                id: RequestId::Text("a-1".into()),
                method: "library.list".into(),
                params: Map::new(),
            }),
            Message::Notification(Notification {
                method: "job.progress".into(),
                params,
            }),
            Message::Response(Response {
                id: Some(RequestId::Number(7)),
                outcome: Ok(json!({"games": []})),
            }),
            Message::Response(Response {
                id: None,
                outcome: Err(RpcError::new(codes::PARSE_ERROR)),
            }),
        ];
        for msg in messages {
            let line = msg.to_line();
            assert!(!line.contains('\n'));
            assert_eq!(Message::parse(&line).unwrap(), msg, "{line}");
        }
    }

    #[test]
    fn missing_params_mean_an_empty_object() {
        let msg = Message::parse(r#"{"jsonrpc":"2.0","id":1,"method":"library.list"}"#).unwrap();
        let Message::Request(req) = msg else {
            panic!("not a request")
        };
        assert!(req.params.is_empty());
    }

    #[test]
    fn broken_lines_get_typed_errors() {
        assert_eq!(kind("not json"), "rpc.parse_error");
        assert_eq!(kind("[]"), "rpc.invalid_request");
        assert_eq!(
            kind(r#"[{"jsonrpc":"2.0","method":"a"}]"#),
            "rpc.invalid_request"
        );
        assert_eq!(kind(r#"{"id":1,"method":"a"}"#), "rpc.invalid_request");
        assert_eq!(
            kind(r#"{"jsonrpc":"1.0","id":1,"method":"a"}"#),
            "rpc.invalid_request"
        );
        assert_eq!(
            kind(r#"{"jsonrpc":"2.0","id":1,"method":5}"#),
            "rpc.invalid_request"
        );
        assert_eq!(
            kind(r#"{"jsonrpc":"2.0","id":1,"method":"a","params":[1]}"#),
            "rpc.invalid_request"
        );
        assert_eq!(
            kind(r#"{"jsonrpc":"2.0","id":1.5,"method":"a"}"#),
            "rpc.invalid_request"
        );
        assert_eq!(
            kind(r#"{"jsonrpc":"2.0","id":null,"method":"a"}"#),
            "rpc.invalid_request"
        );
        assert_eq!(kind(r#"{"jsonrpc":"2.0","id":1}"#), "rpc.invalid_request");
        assert_eq!(
            kind(r#"{"jsonrpc":"2.0","id":1,"result":1,"error":{}}"#),
            "rpc.invalid_request"
        );
        assert_eq!(
            kind(r#"{"jsonrpc":"2.0","id":1,"error":"x"}"#),
            "rpc.invalid_request"
        );
    }

    fn request_id(line: &str) -> Result<RequestId, Invalid> {
        match Message::parse(line)? {
            Message::Request(r) => Ok(r.id),
            other => panic!("not a request: {other:?}"),
        }
    }

    #[test]
    fn numeric_ids_cover_i64_min_to_u64_max() {
        let at = |n: &str| request_id(&format!(r#"{{"jsonrpc":"2.0","id":{n},"method":"a"}}"#));
        assert_eq!(
            at("18446744073709551615").unwrap(),
            RequestId::Number(u64::MAX.into())
        );
        assert_eq!(
            at("-9223372036854775808").unwrap(),
            RequestId::Number(i64::MIN.into())
        );
        // One past either edge is not an integer serde_json keeps exactly.
        assert_eq!(
            at("18446744073709551616").unwrap_err().error.kind,
            "rpc.invalid_request"
        );
        assert_eq!(
            at("-9223372036854775809").unwrap_err().error.kind,
            "rpc.invalid_request"
        );
        // And the edges go back out unchanged.
        for n in [i128::from(u64::MAX), i128::from(i64::MIN)] {
            let msg = Message::Request(Request {
                id: RequestId::number(n).unwrap(),
                method: "a".into(),
                params: Map::new(),
            });
            assert_eq!(request_id(&msg.to_line()).unwrap(), RequestId::Number(n));
        }
        assert_eq!(RequestId::number(i128::from(u64::MAX) + 1), None);
    }

    #[test]
    fn string_ids_are_capped_and_never_echoed() {
        let ok = "i".repeat(MAX_TEXT_ID_BYTES);
        let line = format!(r#"{{"jsonrpc":"2.0","id":"{ok}","method":"a"}}"#);
        assert_eq!(request_id(&line).unwrap(), RequestId::Text(ok));
        let long = "i".repeat(MAX_TEXT_ID_BYTES + 1);
        let err = request_id(&format!(
            r#"{{"jsonrpc":"2.0","id":"{long}","method":"a"}}"#
        ))
        .unwrap_err();
        assert_eq!(err.id, None);
        assert_eq!(err.error.kind, "rpc.invalid_request");
        // "1" and 1 are different ids.
        assert_ne!(
            request_id(r#"{"jsonrpc":"2.0","id":"1","method":"a"}"#).unwrap(),
            request_id(r#"{"jsonrpc":"2.0","id":1,"method":"a"}"#).unwrap()
        );
    }

    #[test]
    fn a_readable_id_is_kept_for_the_error_answer() {
        let err =
            Message::parse(r#"{"jsonrpc":"2.0","id":9,"method":"a","params":3}"#).unwrap_err();
        assert_eq!(err.id, Some(RequestId::Number(9)));
    }

    /// A message whose `params` hold `depth` nested arrays.
    fn nested(depth: usize) -> String {
        format!(
            r#"{{"jsonrpc":"2.0","method":"a","params":{{"x":{}{}}}}}"#,
            "[".repeat(depth),
            "]".repeat(depth)
        )
    }

    #[test]
    fn the_nesting_limit_is_exact() {
        // The message object and `params` are two levels; MAX_JSON_DEPTH counts all.
        assert!(Message::parse(&nested(MAX_JSON_DEPTH - 2)).is_ok());
        assert_eq!(kind(&nested(MAX_JSON_DEPTH - 1)), "rpc.parse_error");
    }

    #[test]
    fn deep_nesting_is_refused_without_overflowing_the_stack() {
        let line = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
        assert_eq!(kind(&line), "rpc.parse_error");
    }
}
