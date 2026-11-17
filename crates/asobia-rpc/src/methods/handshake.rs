//! `core.hello`: the handshake. It must be the first request of every
//! connection; the server answers anything else first with
//! `protocol.hello_required`.

use serde::{Deserialize, Serialize};

use crate::method::Method;

pub struct Hello;

impl Method for Hello {
    const NAME: &'static str = "core.hello";
    type Params = HelloParams;
    type Result = HelloResult;
}

/// A protocol version. Same major: compatible (a newer minor only adds).
/// Different major: the server refuses with `protocol.version_mismatch`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtocolVersion {
    pub major: u32,
    pub minor: u32,
}

/// Who is on the other end: a program name and its version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerInfo {
    /// Such as `asobia-ui`, `asobia-cli`, `asobia-daemon`.
    pub name: String,
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HelloParams {
    pub client: PeerInfo,
    pub protocol: ProtocolVersion,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HelloResult {
    /// The server's own version; the minor may differ from the client's.
    pub protocol: ProtocolVersion,
    pub server: PeerInfo,
    /// Optional parts this daemon has, such as `saves`. A client hides what
    /// is missing instead of calling it.
    #[serde(default)]
    pub features: Vec<String>,
}
