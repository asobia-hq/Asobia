//! The dispatcher: method name to handler. It knows no transport, so a
//! handler can be tested by calling [`Router::handle`] directly.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{Map, Value};

use crate::bus::EventBus;
use crate::error::{RpcError, codes};
use crate::method::Method;
use crate::methods::handshake::Hello;

type Handler = dyn Fn(Map<String, Value>, &CallContext) -> Result<Value, RpcError> + Send + Sync;

/// True for the names the protocol keeps for itself: `core.hello` (handled
/// by the [`Server`](crate::Server)) and everything starting with `rpc.`.
pub fn is_reserved(method: &str) -> bool {
    method == Hello::NAME || method.starts_with("rpc.")
}

/// The methods a server offers. Reserved names ([`is_reserved`]) are never
/// routed: registering one does nothing, and a request for one is
/// `rpc.method_not_found` (except `core.hello`, which the server answers).
#[derive(Default)]
pub struct Router {
    handlers: HashMap<&'static str, Box<Handler>>,
}

impl Router {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers the handler of method `M`. The router decodes the params
    /// (bad shape: `rpc.invalid_params`) and encodes the result.
    /// Registering a name twice replaces the first handler; a reserved name
    /// is ignored.
    pub fn method<M, F>(mut self, handler: F) -> Self
    where
        M: Method,
        F: Fn(M::Params, &CallContext) -> Result<M::Result, RpcError> + Send + Sync + 'static,
    {
        if is_reserved(M::NAME) {
            return self;
        }
        let erased = move |params: Map<String, Value>, ctx: &CallContext| {
            // The serde message is not passed on: it can quote the input.
            let params: M::Params = serde_json::from_value(Value::Object(params))
                .map_err(|_| RpcError::new(codes::INVALID_PARAMS))?;
            let result = handler(params, ctx)?;
            serde_json::to_value(result).map_err(|_| RpcError::internal())
        };
        self.handlers.insert(M::NAME, Box::new(erased));
        self
    }

    pub fn has(&self, method: &str) -> bool {
        self.handlers.contains_key(method)
    }

    /// Runs one call: finds the handler and gives it the params.
    pub fn handle(
        &self,
        method: &str,
        params: Map<String, Value>,
        ctx: &CallContext,
    ) -> Result<Value, RpcError> {
        match self.handlers.get(method) {
            Some(handler) if !is_reserved(method) => handler(params, ctx),
            _ => Err(RpcError::method_not_found(method)),
        }
    }
}

/// What a handler gets besides its params.
#[derive(Clone)]
pub struct CallContext {
    cancelled: Arc<AtomicBool>,
    events: EventBus,
}

impl CallContext {
    pub fn new(cancelled: Arc<AtomicBool>, events: EventBus) -> Self {
        Self { cancelled, events }
    }

    /// A context with its own event bus (no connections, so events go
    /// nowhere) that is never cancelled. For tests and for calling a handler
    /// outside a connection.
    pub fn detached() -> Self {
        Self::new(Arc::new(AtomicBool::new(false)), EventBus::new())
    }

    /// True once the caller cancelled this request (`rpc.cancel`) or hung
    /// up. A handler that runs for a while should check this and stop
    /// early by returning `Err(RpcError::cancelled())`. A handler that
    /// finishes anyway returns its real result: the caller gets it, so a
    /// side effect is never hidden behind `rpc.cancelled`.
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    /// The daemon's events, for example the progress of a job this call
    /// started. [`EventBus::state_seq`] is the `state_seq` for results.
    pub fn events(&self) -> &EventBus {
        &self.events
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::methods::GameRef;
    use crate::methods::library::GameGet;
    use serde_json::json;

    fn router() -> Router {
        Router::new().method::<GameGet, _>(|params: GameRef, _| {
            Err(RpcError::new(codes::UNKNOWN_GAME).with("game", params.game.0))
        })
    }

    fn call(router: &Router, method: &str, params: Value) -> Result<Value, RpcError> {
        let Value::Object(params) = params else {
            panic!("params must be an object")
        };
        router.handle(method, params, &CallContext::detached())
    }

    #[test]
    fn known_method_gets_decoded_params() {
        let err = call(&router(), "game.get", json!({"game": "local-x"})).unwrap_err();
        assert_eq!(err.kind, "library.unknown_game");
        assert_eq!(err.params["game"], "local-x");
    }

    #[test]
    fn unknown_fields_in_params_are_ignored() {
        let err = call(&router(), "game.get", json!({"game": "g", "future": 1})).unwrap_err();
        assert_eq!(err.kind, "library.unknown_game");
    }

    #[test]
    fn wrong_params_and_unknown_methods_are_typed_errors() {
        let err = call(&router(), "game.get", json!({"game": 5})).unwrap_err();
        assert_eq!(err.kind, "rpc.invalid_params");
        assert!(err.params.is_empty(), "the input is not echoed");
        let err = call(&router(), "game.got", json!({})).unwrap_err();
        assert_eq!(err.kind, "rpc.method_not_found");
    }

    #[test]
    fn reserved_names_are_never_registered_or_routed() {
        struct RpcWeird;
        impl Method for RpcWeird {
            const NAME: &'static str = "rpc.weird";
            type Params = crate::NoParams;
            type Result = crate::NoParams;
        }
        let router = Router::new().method::<RpcWeird, _>(|_, _| Ok(crate::NoParams {}));
        assert!(!router.has("rpc.weird"));
        let err = call(&router, "rpc.weird", json!({})).unwrap_err();
        assert_eq!(err.kind, "rpc.method_not_found");
        assert!(is_reserved("core.hello") && is_reserved("rpc.cancel"));
        assert!(!is_reserved("core.status") && !is_reserved("rpcx.a"));
    }

    #[test]
    fn results_are_encoded() {
        let router = Router::new()
            .method::<crate::methods::jobs::JobsCancel, _>(|_, _| Ok(crate::NoParams {}));
        assert_eq!(
            call(&router, "jobs.cancel", json!({"job": "j1"})).unwrap(),
            json!({})
        );
    }
}
