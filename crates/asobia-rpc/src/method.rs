//! Typed methods and events.
//!
//! A method is a zero-sized marker type that ties a name to its params and
//! result types. Both the server ([`crate::Router::method`]) and the client
//! ([`crate::Client::call`]) use the same marker, so the two sides cannot
//! disagree about a name or a shape:
//!
//! ```
//! use asobia_rpc::methods::library::LibraryList;
//! use asobia_rpc::Method;
//! assert_eq!(LibraryList::NAME, "library.list");
//! ```

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// A request the client sends and the server answers.
pub trait Method {
    /// The method name on the wire, `namespace.verb`.
    const NAME: &'static str;
    /// Always serializes to a JSON object (a struct; [`NoParams`] for none).
    type Params: Serialize + DeserializeOwned + Send + 'static;
    type Result: Serialize + DeserializeOwned + Send + 'static;
}

/// A notification the server pushes without being asked.
pub trait Event {
    /// The notification's method name on the wire, such as `job.progress`.
    const NAME: &'static str;
    /// A struct; it is sent flattened next to `seq` (see [`EventEnvelope`]).
    type Payload: Serialize + DeserializeOwned + Send + 'static;
}

/// The params of every event: the daemon's event number plus the payload's
/// own fields.
///
/// `seq` grows by one for every event of the daemon (all topics share it).
/// Answers that return state (`library.list`, ...) carry the `state_seq`
/// they were taken at; the client applies only events with a higher `seq`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventEnvelope<P> {
    pub seq: u64,
    #[serde(flatten)]
    pub payload: P,
}

/// Params of a method that takes none. On the wire: `{}` (or no `params`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoParams {}

/// Result of a method that returns nothing. On the wire: `{}`.
pub type NoResult = NoParams;
