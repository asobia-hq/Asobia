//! Reading one line from a plugin without building a JSON tree.
//!
//! The window's protocol (`asobia-rpc`) parses a line into a
//! `serde_json::Value` first; for a plugin that costs many times the line
//! (each value is a node of its own). Here the envelope is read with its
//! parts left as raw text slices of the line, and only the part that is
//! needed is read, straight into its own type. Unknown members are refused
//! (`deny_unknown_fields`), so a plugin cannot pad a message with data the
//! daemon would carry.

use std::borrow::Cow;

use asobia_rpc::message::{MAX_TEXT_ID_BYTES, RequestId};
use asobia_rpc::{ErrorObject, RpcError};
use serde::Deserialize;
use serde_json::value::RawValue;

/// The longest request (host call) or error answer a plugin may send. A
/// host call names a path and a limit: a few hundred bytes.
pub const MAX_SMALL_LINE: usize = 64 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope<'a> {
    #[serde(borrow)]
    jsonrpc: Cow<'a, str>,
    #[serde(default, borrow)]
    id: Option<&'a RawValue>,
    #[serde(default, borrow)]
    method: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    params: Option<&'a RawValue>,
    #[serde(default, borrow)]
    result: Option<&'a RawValue>,
    #[serde(default, borrow)]
    error: Option<&'a RawValue>,
}

/// One line from a plugin, its parts still slices of the line.
pub(super) enum Incoming<'a> {
    /// The answer to a request of the daemon.
    Answer {
        id: RequestId,
        outcome: Result<&'a RawValue, RpcError>,
    },
    /// A host call.
    Request {
        id: RequestId,
        method: Cow<'a, str>,
        params: Option<&'a RawValue>,
    },
    /// The protocol has none from plugins yet; ignored.
    Notification,
}

/// Reads `line`. `Err` for anything that is not a message of this
/// protocol: the plugin is then stopped.
pub(super) fn parse(line: &str) -> Result<Incoming<'_>, ()> {
    let envelope: Envelope<'_> = serde_json::from_str(line).map_err(|_| ())?;
    if envelope.jsonrpc != "2.0" {
        return Err(());
    }
    let id = envelope.id.map(read_id).transpose()?;
    if let Some(method) = envelope.method {
        if envelope.result.is_some() || envelope.error.is_some() {
            return Err(());
        }
        return Ok(match id {
            Some(id) => Incoming::Request {
                id,
                method,
                params: envelope.params,
            },
            None => Incoming::Notification,
        });
    }
    let id = id.ok_or(())?;
    if envelope.params.is_some() {
        return Err(());
    }
    let outcome = match (envelope.result, envelope.error) {
        (Some(result), None) => Ok(result),
        (None, Some(error)) => {
            // An error is small; a big one is a plugin playing games.
            if line.len() > MAX_SMALL_LINE {
                return Err(());
            }
            let error: ErrorObject = serde_json::from_str(error.get()).map_err(|_| ())?;
            Err(RpcError::from(error))
        }
        _ => return Err(()),
    };
    Ok(Incoming::Answer { id, outcome })
}

/// An id: a whole number, or a short text.
fn read_id(raw: &RawValue) -> Result<RequestId, ()> {
    if let Ok(n) = serde_json::from_str::<i64>(raw.get()) {
        return Ok(RequestId::Number(i128::from(n)));
    }
    if let Ok(n) = serde_json::from_str::<u64>(raw.get()) {
        return Ok(RequestId::Number(i128::from(n)));
    }
    match serde_json::from_str::<String>(raw.get()) {
        Ok(text) if text.len() <= MAX_TEXT_ID_BYTES => Ok(RequestId::Text(text)),
        _ => Err(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_three_shapes_and_what_is_refused() {
        let Ok(Incoming::Answer { id, outcome }) =
            parse(r#"{"jsonrpc":"2.0","id":3,"result":{"stamp":1}}"#)
        else {
            panic!("not an answer")
        };
        assert_eq!(id, RequestId::Number(3));
        assert_eq!(outcome.map(RawValue::get), Ok(r#"{"stamp":1}"#));
        assert!(matches!(
            parse(r#"{"jsonrpc":"2.0","id":"h1","method":"host.stat","params":{"path":"/x"}}"#),
            Ok(Incoming::Request { .. })
        ));
        assert!(matches!(
            parse(r#"{"jsonrpc":"2.0","method":"tick"}"#),
            Ok(Incoming::Notification)
        ));
        let Ok(Incoming::Answer { outcome, .. }) = parse(
            r#"{"jsonrpc":"2.0","id":3,"error":{"code":4001,"message":"provider.store_not_found"}}"#,
        ) else {
            panic!("not an answer")
        };
        assert_eq!(outcome.map(|_| ()).map_err(|e| e.code), Err(4001));
        for bad in [
            "not json",
            "[]",
            r#"{"jsonrpc":"1.0","id":1,"result":1}"#,
            r#"{"jsonrpc":"2.0","id":1,"result":1,"pad":[0,0,0]}"#,
            r#"{"jsonrpc":"2.0","id":1,"result":1,"error":{"code":1,"message":"x"}}"#,
            r#"{"jsonrpc":"2.0","result":1}"#,
            r#"{"jsonrpc":"2.0","id":1.5,"result":1}"#,
            r#"{"jsonrpc":"2.0","id":[1],"result":1}"#,
            r#"{"jsonrpc":"2.0","id":1,"method":"host.stat","result":1}"#,
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        let long_id = format!(
            r#"{{"jsonrpc":"2.0","id":"{}","result":1}}"#,
            "i".repeat(129)
        );
        assert!(parse(&long_id).is_err());
    }
}
