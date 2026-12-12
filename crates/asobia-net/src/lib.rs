//! The network module: the only code of Asobia that speaks HTTP.
//!
//! What it does, and nothing more: an HTTPS `GET` to a host on a list the
//! caller pins, with a timeout and a size limit, and a rate limit the caller
//! keeps per service. No other workspace crate may depend on an HTTP or TLS
//! crate (`cargo xtask check-deps`), so every request of the program goes
//! through here.
//!
//! | Rule | Value |
//! |---|---|
//! | scheme | `https` only; plain `http` is never sent |
//! | host | exactly one of the hosts the [`HttpsUrl`] was made for, no port, no user part |
//! | redirects | none followed (a 3xx is an error), but in [`Fetch::get_into_redirected`]: one, to an `https` URL on hosts the caller pins for it ([`redirect_target`]) |
//! | connect | at most [`CONNECT_TIMEOUT`] |
//! | whole request | at most [`REQUEST_TIMEOUT`], body included; a streamed body ([`Fetch::get_into`]) at most [`STREAM_TIMEOUT`] and on average at least [`MIN_BODY_RATE`] after [`BODY_RATE_GRACE`] (the answer still within [`REQUEST_TIMEOUT`]) |
//! | body | at most the caller's limit, refused beyond (`net.too_large`) |
//! | certificates | the system's own verifier (`rustls-platform-verifier`), TLS 1.2 and 1.3 by rustls with *ring* |
//! | proxy | none: always a direct connection, whatever `ALL_PROXY`, `HTTPS_PROXY` or `HTTP_PROXY` say (a proxy the module honours only in part would leak; a system-wide VPN is the way to hide the address) |
//! | headers sent | a fixed `User-Agent` (`Asobia/<version>`), `Accept: */*`; no cookies, no keys; a conditional request ([`Fetch::get_into_if_changed`]) also `If-None-Match` and `If-Modified-Since`, with the values the same server gave before (visible ASCII only, at most [`MAX_VALIDATOR_CHARS`]) |
//! | large conditional body | at most [`LARGE_STREAM_TIMEOUT`], at [`MIN_BODY_RATE`] on average after [`BODY_RATE_GRACE`] |
//!
//! Errors carry machine keys only ([`NetError::key`]); none holds a URL, so
//! an error that reaches a log names no game and no address.
//!
//! The daemon uses it through [`Fetch`], so its tests run on a fake and never
//! touch the network.

#![forbid(unsafe_code)]

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The longest URL this module sends.
pub const MAX_URL_CHARS: usize = 2048;

/// How long connecting may take (name lookup included).
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// How long a whole request may take, the body included.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// What a request can end in, as a machine key ([`NetError::key`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NetError {
    /// The URL is not one this module sends (not https, another host).
    #[error("net.refused_url")]
    RefusedUrl,
    /// The host could not be found or reached.
    #[error("net.unreachable")]
    Unreachable,
    /// The connect or the whole request took too long.
    #[error("net.timeout")]
    Timeout,
    /// The server answered with a status other than 200.
    #[error("net.status")]
    Status(u16),
    /// The body was larger than the caller's limit.
    #[error("net.too_large")]
    TooLarge,
    /// TLS failed: a certificate the system does not trust, a broken
    /// handshake.
    #[error("net.tls")]
    Tls,
    /// Anything else on the way (a broken connection, a malformed answer).
    #[error("net.failed")]
    Failed,
    /// The caller's own `sink` failed to take the body (a full disk, a closed
    /// file): the fault is this computer's, not the source's.
    #[error("net.sink")]
    Sink,
    /// The caller's own network switch refused the request, or was turned off (or off and on
    /// again) while it ran: nothing failed at the source, so it is never remembered as a
    /// failure, and what came is thrown away.
    #[error("net.switched_off")]
    SwitchedOff,
}

impl NetError {
    pub fn key(&self) -> &'static str {
        match self {
            Self::RefusedUrl => "net.refused_url",
            Self::Unreachable => "net.unreachable",
            Self::Timeout => "net.timeout",
            Self::Status(_) => "net.status",
            Self::TooLarge => "net.too_large",
            Self::Tls => "net.tls",
            Self::Failed => "net.failed",
            Self::Sink => "net.sink",
            Self::SwitchedOff => "net.switched_off",
        }
    }
}

/// An `https:` URL on one of a few pinned hosts. Made only by
/// [`HttpsUrl::new`], which checks it, so a request can never go elsewhere.
#[derive(Clone, PartialEq, Eq)]
pub struct HttpsUrl(String);

/// Never prints the URL (it may name a game).
impl std::fmt::Debug for HttpsUrl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "HttpsUrl({} chars)", self.0.chars().count())
    }
}

impl HttpsUrl {
    /// `raw` if it is `https://<host>/<rest>` with `<host>` exactly one of
    /// `hosts` (ASCII, compared without case) and made of letters, digits,
    /// dots and hyphens only (so never a port or a user part, whatever the
    /// list holds), and `<rest>` only visible ASCII without
    /// `\ " < > ^ ` { | }` and without a fragment; at most
    /// [`MAX_URL_CHARS`]. Anything else is `None`.
    pub fn new(raw: &str, hosts: &[&str]) -> Option<HttpsUrl> {
        if raw.len() > MAX_URL_CHARS || !raw.is_ascii() {
            return None;
        }
        let rest = raw
            .get(..8)
            .filter(|scheme| scheme.eq_ignore_ascii_case("https://"))
            .map(|_| &raw[8..])?;
        let (host, path) = rest.split_at(rest.find('/')?);
        let plain_host = !host.is_empty()
            && host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
        if !plain_host || is_ipv4_host(host) || !hosts.iter().any(|h| h.eq_ignore_ascii_case(host))
        {
            return None;
        }
        let plain = |b: u8| {
            b.is_ascii_graphic()
                && !matches!(
                    b,
                    b'\\' | b'"' | b'<' | b'>' | b'^' | b'`' | b'{' | b'|' | b'}' | b'#'
                )
        };
        path.bytes().all(plain).then(|| HttpsUrl(raw.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The host, as written.
    pub fn host(&self) -> &str {
        let rest = &self.0[8..];
        &rest[..rest.find('/').unwrap_or(rest.len())]
    }

    /// The path without the query.
    pub fn path(&self) -> &str {
        let rest = &self.0[8 + self.host().len()..];
        rest.split('?').next().unwrap_or(rest)
    }

    /// A reference from a document at this URL (a playlist's line), made
    /// absolute and checked again with [`HttpsUrl::new`] against `hosts`:
    ///
    /// - `https://...` stands for itself;
    /// - `/path` is on this URL's host;
    /// - `name/more?q` is next to this URL's last path part (its query is
    ///   not inherited).
    ///
    /// Refused: any other scheme (`http:`, `file:`, `data:`), a reference
    /// that starts with `//` (another host in disguise), a `.` or `..` part,
    /// a backslash, an empty part, a fragment.
    pub fn join(&self, reference: &str, hosts: &[&str]) -> Option<HttpsUrl> {
        let lower = reference.to_ascii_lowercase();
        let absolute = if lower.starts_with("https://") {
            reference.to_owned()
        } else if reference.starts_with("//") || reference.contains(':') {
            // A scheme of its own, or a host of its own.
            return None;
        } else if reference.starts_with('/') {
            format!("https://{}{}", self.host(), reference)
        } else {
            let dir = &self.path()[..self.path().rfind('/').map_or(0, |i| i + 1)];
            format!("https://{}{}{}", self.host(), dir, reference)
        };
        let url = HttpsUrl::new(&absolute, hosts)?;
        let clean = url
            .path()
            .split('/')
            .skip(1)
            .all(|part| !part.is_empty() && part != "." && part != "..");
        clean.then_some(url)
    }
}

/// Whether `host` is written as an IPv4 address, in any of the ways the URL standard reads
/// one: every dot-separated part a number (decimal, octal with a leading `0`, or `0x` and hex
/// digits), a single trailing dot ignored. `0x7f.0x1`, `1.0x1`, `127.1`, `0x7f000001` and
/// `017700000001` are all 127.0.0.1. A name with a number-looking label among names
/// (`images.0xface`, `a.123`) is not one. The one check of the daemon for "an address is not
/// a host" (`HttpsUrl::new`, and the media hosts a plugin's manifest names).
pub fn is_ipv4_host(host: &str) -> bool {
    let host = host.strip_suffix('.').unwrap_or(host);
    !host.is_empty() && host.split('.').all(is_ipv4_number)
}

/// One part of an IPv4 address: `0x` and hex digits (none is 0), or decimal digits (octal
/// when they start with a 0). Anything else (a letter among them) is a name's.
fn is_ipv4_number(part: &str) -> bool {
    if let Some(hex) = part.strip_prefix("0x").or_else(|| part.strip_prefix("0X")) {
        return hex.bytes().all(|b| b.is_ascii_hexdigit());
    }
    // Decimal, or octal when it starts with a 0: digits either way. A part that has an 8 or
    // a 9 after a leading 0 is no address in the standard, but a host of digits only is
    // never a name, so it counts too.
    !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit())
}

/// Whether an answer's `Content-Length` already says the body is over `max_bytes`:
/// refused before a byte of it is read.
fn declared_too_large(content_length: Option<u64>, max_bytes: u64) -> bool {
    content_length.is_some_and(|declared| declared > max_bytes)
}

/// An HTTPS `GET` with a body limit. The daemon holds an `Arc<dyn Fetch>`:
/// [`HttpsClient`] for real, a fake in tests.
pub trait Fetch: Send + Sync {
    /// The body of a `200` answer to `url`, at most `max_bytes` long.
    fn get(&self, url: &HttpsUrl, max_bytes: u64) -> Result<Vec<u8>, NetError>;

    /// The body of a `200` answer to `url` written to `sink` as it arrives,
    /// in pieces of at most [`CHUNK_BYTES`], so a large body is never held
    /// in memory whole. More than `max_bytes` ends it with
    /// [`NetError::TooLarge`] (what came before is in `sink`; the caller
    /// throws it away). A `sink` that fails ends it with
    /// [`NetError::Sink`]: the fault is the caller's computer, not the
    /// source (a full disk must not be remembered as a bad source). Returns the number of bytes written.
    ///
    /// The default goes through [`Fetch::get`] (fakes in tests).
    fn get_into(
        &self,
        url: &HttpsUrl,
        max_bytes: u64,
        sink: &mut dyn std::io::Write,
    ) -> Result<u64, NetError> {
        let body = self.get(url, max_bytes)?;
        if body.len() as u64 > max_bytes {
            return Err(NetError::TooLarge);
        }
        for chunk in body.chunks(CHUNK_BYTES) {
            sink.write_all(chunk).map_err(|_| NetError::Sink)?;
        }
        Ok(body.len() as u64)
    }

    /// [`Fetch::get_into`] asking first whether the body changed since the copy
    /// `known` describes: a `304` is [`Freshness::NotModified`] (nothing written),
    /// a `200` streams the body and returns the server's new validators (cleaned).
    /// A large body: up to [`LARGE_STREAM_TIMEOUT`] at [`MIN_BODY_RATE`].
    ///
    /// The default sends no validators and always downloads (fakes in tests).
    fn get_into_if_changed(
        &self,
        url: &HttpsUrl,
        max_bytes: u64,
        known: &Validators,
        sink: &mut dyn std::io::Write,
    ) -> Result<Freshness, NetError> {
        let _ = known;
        let bytes = self.get_into(url, max_bytes, sink)?;
        Ok(Freshness::Changed {
            bytes,
            validators: Validators::default(),
        })
    }

    /// [`Fetch::get_into`] of a large body behind **one** redirect, as a release
    /// download is (its host answers with the address of the file on another host): a
    /// `301`, `302`, `303`, `307` or `308` whose `Location` is an `https` URL on one of
    /// `redirect_hosts` ([`redirect_target`]) is followed once, and that answer must be a
    /// `200`. Any other redirect, or a second one, is [`NetError::RefusedUrl`]. A `200`
    /// right away is taken as well. The body: up to [`LARGE_STREAM_TIMEOUT`] at
    /// [`MIN_BODY_RATE`].
    ///
    /// The default ignores `redirect_hosts` and goes through [`Fetch::get_into`] (fakes in
    /// tests).
    fn get_into_redirected(
        &self,
        url: &HttpsUrl,
        redirect_hosts: &[&str],
        max_bytes: u64,
        sink: &mut dyn std::io::Write,
    ) -> Result<u64, NetError> {
        let _ = redirect_hosts;
        self.get_into(url, max_bytes, sink)
    }
}

/// Where a redirect answer may lead: `location` when `status` is a redirect and it is an
/// `https` URL on one of `hosts` (checked as [`HttpsUrl::new`]). A relative `location`, one
/// on another host or with a port, and any status that is no redirect are
/// [`NetError::RefusedUrl`].
pub fn redirect_target(
    status: u16,
    location: Option<&str>,
    hosts: &[&str],
) -> Result<HttpsUrl, NetError> {
    if !matches!(status, 301 | 302 | 303 | 307 | 308) {
        return Err(NetError::Status(status));
    }
    location
        .and_then(|l| HttpsUrl::new(l, hosts))
        .ok_or(NetError::RefusedUrl)
}

/// What a cached copy of a body is known by, sent back to ask "changed since?"
/// (`If-None-Match`, `If-Modified-Since`). Both come from a server's answer, so
/// both are checked before they are kept or sent ([`Validators::clean`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Validators {
    pub etag: Option<String>,
    pub last_modified: Option<String>,
}

/// The longest validator kept or sent.
pub const MAX_VALIDATOR_CHARS: usize = 256;

impl Validators {
    /// Only values of visible ASCII and spaces, at most [`MAX_VALIDATOR_CHARS`]:
    /// a header value from a server never brings a line break into a request.
    pub fn clean(self) -> Validators {
        let ok = |v: &String| {
            !v.is_empty()
                && v.len() <= MAX_VALIDATOR_CHARS
                && v.bytes().all(|b| b == b' ' || b.is_ascii_graphic())
        };
        Validators {
            etag: self.etag.filter(ok),
            last_modified: self.last_modified.filter(ok),
        }
    }
}

/// The answer to a conditional request ([`Fetch::get_into_if_changed`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Freshness {
    /// `304`: the cached copy is current; nothing was written to the sink.
    NotModified,
    /// `200`: the new body went to the sink.
    Changed { bytes: u64, validators: Validators },
}

/// How long a large conditional download ([`Fetch::get_into_if_changed`]) may
/// take at most, as long as it keeps [`MIN_BODY_RATE`].
pub const LARGE_STREAM_TIMEOUT: Duration = Duration::from_secs(600);

/// The most bytes [`Fetch::get_into`] holds at once.
pub const CHUNK_BYTES: usize = 64 * 1024;

/// How long one streamed body ([`Fetch::get_into`]) may take at most; a slow
/// link gets that long as long as it keeps [`MIN_BODY_RATE`].
pub const STREAM_TIMEOUT: Duration = Duration::from_secs(120);

/// The slowest a streamed body may arrive on average, after
/// [`BODY_RATE_GRACE`]: slower is [`NetError::Timeout`].
pub const MIN_BODY_RATE: u64 = 16 * 1024;

/// How long a streamed body may be slow before its rate counts.
pub const BODY_RATE_GRACE: Duration = Duration::from_secs(10);

/// Copies `body` to `sink` in pieces of [`CHUNK_BYTES`], at most `max_bytes`
/// in all: one byte more is [`NetError::TooLarge`]. Slower than
/// [`MIN_BODY_RATE`] on average once `elapsed()` passed [`BODY_RATE_GRACE`]
/// is [`NetError::Timeout`].
fn copy_capped(
    body: &mut dyn std::io::Read,
    max_bytes: u64,
    sink: &mut dyn std::io::Write,
    elapsed: &dyn Fn() -> Duration,
) -> Result<u64, NetError> {
    let mut buffer = vec![0u8; CHUNK_BYTES];
    let mut total = 0u64;
    loop {
        let n = match body.read(&mut buffer) {
            Ok(0) => return Ok(total),
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(error_of(ureq::Error::from(e))),
        };
        total = total.saturating_add(n as u64);
        if total > max_bytes {
            return Err(NetError::TooLarge);
        }
        let chunk = buffer.get(..n).ok_or(NetError::Failed)?;
        sink.write_all(chunk).map_err(|_| NetError::Sink)?;
        let time = elapsed();
        if time > BODY_RATE_GRACE && (total as f64) < MIN_BODY_RATE as f64 * time.as_secs_f64() {
            return Err(NetError::Timeout);
        }
    }
}

/// The real client: `ureq` with rustls, under the rules of the module docs.
pub struct HttpsClient {
    agent: ureq::Agent,
    /// The same rules, for streamed bodies: [`STREAM_TIMEOUT`] in all (an
    /// answer must still start within [`REQUEST_TIMEOUT`]).
    stream_agent: ureq::Agent,
    /// The same, for large conditional downloads: [`LARGE_STREAM_TIMEOUT`].
    large_agent: ureq::Agent,
}

impl Default for HttpsClient {
    fn default() -> Self {
        Self::new()
    }
}

impl HttpsClient {
    pub fn new() -> Self {
        Self {
            agent: Self::agent(REQUEST_TIMEOUT),
            stream_agent: Self::agent(STREAM_TIMEOUT),
            large_agent: Self::agent(LARGE_STREAM_TIMEOUT),
        }
    }

    fn agent(whole: Duration) -> ureq::Agent {
        use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
        let tls = TlsConfig::builder()
            .provider(TlsProvider::Rustls)
            .root_certs(RootCerts::PlatformVerifier)
            .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .build();
        let config = ureq::Agent::config_builder()
            .https_only(true)
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_connect(Some(CONNECT_TIMEOUT))
            .timeout_recv_response(Some(REQUEST_TIMEOUT))
            .timeout_global(Some(whole))
            .max_response_header_size(64 * 1024)
            .user_agent(concat!("Asobia/", env!("CARGO_PKG_VERSION")))
            .accept("*/*")
            .save_redirect_history(false)
            // Always direct: see the module docs, "proxy".
            .proxy(None)
            .tls_config(tls)
            .build();
        config.into()
    }
}

impl Fetch for HttpsClient {
    fn get(&self, url: &HttpsUrl, max_bytes: u64) -> Result<Vec<u8>, NetError> {
        let mut response = self.agent.get(url.as_str()).call().map_err(error_of)?;
        let status = response.status().as_u16();
        if status != 200 {
            return Err(NetError::Status(status));
        }
        if declared_too_large(response.body().content_length(), max_bytes) {
            return Err(NetError::TooLarge);
        }
        response
            .body_mut()
            .with_config()
            .limit(max_bytes)
            .read_to_vec()
            .map_err(error_of)
    }

    fn get_into(
        &self,
        url: &HttpsUrl,
        max_bytes: u64,
        sink: &mut dyn std::io::Write,
    ) -> Result<u64, NetError> {
        let started = Instant::now();
        let mut response = self
            .stream_agent
            .get(url.as_str())
            .call()
            .map_err(error_of)?;
        let status = response.status().as_u16();
        if status != 200 {
            return Err(NetError::Status(status));
        }
        // A body that says it is too large is refused before it is read.
        if declared_too_large(response.body().content_length(), max_bytes) {
            return Err(NetError::TooLarge);
        }
        // ureq's own limit stays as a second fence (one byte over it is an error).
        let mut body = response
            .body_mut()
            .with_config()
            .limit(max_bytes.saturating_add(1))
            .reader();
        copy_capped(&mut body, max_bytes, sink, &|| started.elapsed())
    }

    fn get_into_if_changed(
        &self,
        url: &HttpsUrl,
        max_bytes: u64,
        known: &Validators,
        sink: &mut dyn std::io::Write,
    ) -> Result<Freshness, NetError> {
        let started = Instant::now();
        let known = known.clone().clean();
        let mut request = self.large_agent.get(url.as_str());
        if let Some(etag) = &known.etag {
            request = request.header("If-None-Match", etag.as_str());
        }
        if let Some(date) = &known.last_modified {
            request = request.header("If-Modified-Since", date.as_str());
        }
        let mut response = request.call().map_err(error_of)?;
        match response.status().as_u16() {
            304 => return Ok(Freshness::NotModified),
            200 => {}
            status => return Err(NetError::Status(status)),
        }
        if declared_too_large(response.body().content_length(), max_bytes) {
            return Err(NetError::TooLarge);
        }
        let header = |name: &str| {
            response
                .headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned)
        };
        let validators = Validators {
            etag: header("etag"),
            last_modified: header("last-modified"),
        }
        .clean();
        let mut body = response
            .body_mut()
            .with_config()
            .limit(max_bytes.saturating_add(1))
            .reader();
        let bytes = copy_capped(&mut body, max_bytes, sink, &|| started.elapsed())?;
        Ok(Freshness::Changed { bytes, validators })
    }

    fn get_into_redirected(
        &self,
        url: &HttpsUrl,
        redirect_hosts: &[&str],
        max_bytes: u64,
        sink: &mut dyn std::io::Write,
    ) -> Result<u64, NetError> {
        let started = Instant::now();
        let response = self
            .large_agent
            .get(url.as_str())
            .call()
            .map_err(error_of)?;
        let status = response.status().as_u16();
        if status == 200 {
            return self.large_body(response, max_bytes, sink, started);
        }
        let location = response
            .headers()
            .get("location")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let next = redirect_target(status, location.as_deref(), redirect_hosts)?;
        drop(response);
        let response = self
            .large_agent
            .get(next.as_str())
            .call()
            .map_err(error_of)?;
        match response.status().as_u16() {
            200 => self.large_body(response, max_bytes, sink, started),
            // A second redirect is never followed.
            301 | 302 | 303 | 307 | 308 => Err(NetError::RefusedUrl),
            status => Err(NetError::Status(status)),
        }
    }
}

impl HttpsClient {
    /// One `GET` with [`LARGE_STREAM_TIMEOUT`]: a `200` streams the body to `sink`.
    fn large_body(
        &self,
        mut response: ureq::http::Response<ureq::Body>,
        max_bytes: u64,
        sink: &mut dyn std::io::Write,
        started: Instant,
    ) -> Result<u64, NetError> {
        if declared_too_large(response.body().content_length(), max_bytes) {
            return Err(NetError::TooLarge);
        }
        let mut body = response
            .body_mut()
            .with_config()
            .limit(max_bytes.saturating_add(1))
            .reader();
        copy_capped(&mut body, max_bytes, sink, &|| started.elapsed())
    }
}

/// ureq's error as a key. Its text is dropped: it can quote the URL.
fn error_of(error: ureq::Error) -> NetError {
    use ureq::Error as E;
    match error {
        E::StatusCode(status) => NetError::Status(status),
        E::Timeout(_) => NetError::Timeout,
        E::HostNotFound | E::ConnectionFailed => NetError::Unreachable,
        E::BodyExceedsLimit(_) => NetError::TooLarge,
        E::Tls(_) | E::Pem(_) | E::Rustls(_) => NetError::Tls,
        E::BadUri(_) | E::RequireHttpsOnly(_) | E::RedirectFailed | E::TooManyRedirects => {
            NetError::RefusedUrl
        }
        E::Io(e) if e.kind() == std::io::ErrorKind::TimedOut => NetError::Timeout,
        _ => NetError::Failed,
    }
}

/// A token bucket: at most `burst` requests at once, then one every
/// `every`. Not a queue: a request that finds no token is refused at once
/// (the caller answers "try later"), so nothing waits on a busy service.
pub struct RateLimit {
    burst: u32,
    every: Duration,
    state: Mutex<(f64, Instant)>,
}

impl RateLimit {
    pub fn new(burst: u32, every: Duration) -> Self {
        Self {
            burst: burst.max(1),
            every: every.max(Duration::from_millis(1)),
            state: Mutex::new((f64::from(burst.max(1)), Instant::now())),
        }
    }

    /// Takes a token if there is one now.
    pub fn try_take(&self) -> bool {
        self.try_take_at(Instant::now())
    }

    /// [`RateLimit::try_take`] at a given time (tests).
    pub fn try_take_at(&self, now: Instant) -> bool {
        let Ok(mut state) = self.state.lock() else {
            return false;
        };
        let (tokens, since) = *state;
        let gained = now.saturating_duration_since(since).as_secs_f64() / self.every.as_secs_f64();
        let tokens = (tokens + gained).min(f64::from(self.burst));
        if tokens >= 1.0 {
            *state = (tokens - 1.0, now.max(since));
            true
        } else {
            *state = (tokens, now.max(since));
            false
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_redirect_leads_only_to_an_https_url_on_its_pinned_hosts() {
        let hosts = ["files.example.org"];
        assert!(
            redirect_target(
                302,
                Some("https://files.example.org/a/b?sig=x%3D&t=1"),
                &hosts
            )
            .is_ok()
        );
        for status in [301, 303, 307, 308] {
            assert!(redirect_target(status, Some("https://files.example.org/a"), &hosts).is_ok());
        }
        for bad in [
            None,
            Some("/relative/path"),
            Some("http://files.example.org/a"),
            Some("https://other.example.org/a"),
            Some("https://files.example.org:8443/a"),
            Some("https://user@files.example.org/a"),
            Some("https://files.example.org.evil.example/a"),
        ] {
            assert_eq!(
                redirect_target(302, bad, &hosts),
                Err(NetError::RefusedUrl),
                "{bad:?}"
            );
        }
        assert_eq!(
            redirect_target(200, Some("https://files.example.org/a"), &hosts),
            Err(NetError::Status(200))
        );
        assert_eq!(
            redirect_target(404, Some("https://files.example.org/a"), &hosts),
            Err(NetError::Status(404))
        );
    }

    use super::*;

    const HOSTS: &[&str] = &["store.example.com", "video.example.com"];

    #[test]
    fn only_https_urls_on_the_pinned_hosts_are_made() {
        for good in [
            "https://store.example.com/api/appdetails?appids=10&filters=movies",
            "HTTPS://Video.Example.COM/t/1/hls_264_master.m3u8?t=1",
            "https://video.example.com/",
        ] {
            assert!(HttpsUrl::new(good, HOSTS).is_some(), "{good}");
        }
        for bad in [
            "http://store.example.com/api",
            "https://store.example.com",
            "https://store.example.com:8443/api",
            "https://user@store.example.com/api",
            "https://store.example.com.evil.test/api",
            "https://evil.test/store.example.com/",
            "https://evil.test?x=https://store.example.com/",
            "https://store.example.com/a b",
            "https://store.example.com/a#frag",
            "https://store.example.com/a\\b",
            "https://store.example.com/a\n",
            "https://store.example.com/ä",
            "file:///etc/passwd",
            "",
        ] {
            assert!(HttpsUrl::new(bad, HOSTS).is_none(), "{bad:?}");
        }
        let long = format!("https://store.example.com/{}", "a".repeat(MAX_URL_CHARS));
        assert!(HttpsUrl::new(&long, HOSTS).is_none());
        let url = HttpsUrl::new("https://store.example.com/secret-game", HOSTS).unwrap();
        assert!(!format!("{url:?}").contains("secret"));
    }

    #[test]
    fn a_host_written_as_an_ipv4_address_is_never_a_name_but_a_name_with_digits_is() {
        for host in [
            "0x7f.0x1",
            "1.0x1",
            "127.1",
            "0x7f000001",
            "10.0.0.1",
            "017700000001",
            "0177.0.0.1",
            "127.0.0.1.",
            "0x.0x.0x.0x",
            "999.999.999.999",
            "1.2.3.4.5",
        ] {
            assert!(is_ipv4_host(host), "{host}");
            let raw = format!("https://{host}/a.jpg");
            assert!(HttpsUrl::new(&raw, &[host]).is_none(), "{host}");
        }
        for name in [
            "cdn1.epicgames.com",
            "images.0xface",
            "a.0xyz",
            "x.0x1g",
            "a.123",
            "img.itch.zone",
            "123.example.com",
            "0x7f.example.com",
        ] {
            assert!(!is_ipv4_host(name), "{name}");
        }
        let url = HttpsUrl::new("https://images.0xface/a.jpg", &["images.0xface"]);
        assert!(url.is_some(), "a name with a hex-looking label is a name");
        assert!(HttpsUrl::new("https://cdn1.epicgames.com/a", &["cdn1.epicgames.com"]).is_some());
    }

    #[test]
    fn a_declared_length_over_the_limit_is_refused_before_the_body() {
        assert!(declared_too_large(Some(1000), 999));
        assert!(declared_too_large(Some(u64::MAX), 999));
        assert!(!declared_too_large(Some(999), 999));
        assert!(!declared_too_large(None, 999));
    }

    /// Red team L2: a pin list that itself names a port or a user part
    /// still never gives such a URL.
    #[test]
    fn a_host_with_a_port_or_a_user_is_refused_whatever_the_pins_say() {
        let odd = ["store.example.com:8443", "user@store.example.com", ""];
        for raw in [
            "https://store.example.com:8443/api",
            "https://user@store.example.com/api",
            "https:///api",
        ] {
            assert!(HttpsUrl::new(raw, &odd).is_none(), "{raw}");
        }
    }

    #[test]
    fn playlist_references_resolve_and_are_checked_again() {
        let base = HttpsUrl::new(
            "https://video.example.com/t/10/abc/hls_264_master.m3u8?t=1",
            HOSTS,
        )
        .unwrap();
        let join = |r: &str| base.join(r, HOSTS).map(|u| u.as_str().to_owned());
        assert_eq!(
            join("hls_264_0_video.m3u8").as_deref(),
            Some("https://video.example.com/t/10/abc/hls_264_0_video.m3u8")
        );
        assert_eq!(
            join("dash_h264/chunk-stream0-00001.m4s").as_deref(),
            Some("https://video.example.com/t/10/abc/dash_h264/chunk-stream0-00001.m4s")
        );
        assert_eq!(
            join("/x/y.m4s").as_deref(),
            Some("https://video.example.com/x/y.m4s")
        );
        assert_eq!(
            join("https://store.example.com/z.m4s").as_deref(),
            Some("https://store.example.com/z.m4s")
        );
        for bad in [
            "http://video.example.com/a.m4s",
            "https://evil.test/a.m4s",
            "//evil.test/a.m4s",
            "file:///C:/Windows/win.ini",
            "file://localhost/C$/x",
            "data:video/mp4;base64,AAAA",
            "../../../secret.m4s",
            "a/./b.m4s",
            "a//b.m4s",
            "a\\b.m4s",
            "a.m4s#x",
            "C:/x.m4s",
        ] {
            assert_eq!(join(bad), None, "{bad}");
        }
    }

    /// A sink that records the size of each write and can be told to fail.
    struct Sink {
        writes: Vec<usize>,
        fail: bool,
    }

    impl std::io::Write for Sink {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            if self.fail {
                return Err(std::io::Error::other("disk full"));
            }
            self.writes.push(buf.len());
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_body_streams_in_chunks_under_its_cap() {
        let body = vec![7u8; 3 * CHUNK_BYTES + 5];
        let n = body.len() as u64;
        let mut sink = Sink {
            writes: Vec::new(),
            fail: false,
        };
        let now = || Duration::ZERO;
        assert_eq!(copy_capped(&mut body.as_slice(), n, &mut sink, &now), Ok(n));
        assert!(sink.writes.iter().all(|&w| w <= CHUNK_BYTES));
        assert_eq!(sink.writes.iter().sum::<usize>() as u64, n);
        // One byte over the cap is refused, without the whole body ever held.
        let mut sink = Sink {
            writes: Vec::new(),
            fail: false,
        };
        assert_eq!(
            copy_capped(&mut body.as_slice(), n - 1, &mut sink, &now),
            Err(NetError::TooLarge)
        );
        assert!((sink.writes.iter().sum::<usize>() as u64) < n);
        let mut broken = Sink {
            writes: Vec::new(),
            fail: true,
        };
        assert_eq!(
            copy_capped(&mut body.as_slice(), n, &mut broken, &now),
            Err(NetError::Sink)
        );
    }

    /// Red team (22.11.2026, I5): a whole-download deadline failed slow links
    /// that still kept up; what counts now is the body's average rate.
    #[test]
    fn a_body_that_trickles_is_a_timeout_but_a_slow_steady_one_is_not() {
        let body = vec![7u8; 20 * CHUNK_BYTES];
        let mut sink = Sink {
            writes: Vec::new(),
            fail: false,
        };
        // Each chunk "takes" 1 s: 64 KiB/s, above the floor, for 20 s (past the grace).
        let ticks = std::cell::Cell::new(0u64);
        let steady = || {
            ticks.set(ticks.get() + 1);
            Duration::from_secs(ticks.get())
        };
        assert_eq!(
            copy_capped(&mut body.as_slice(), u64::MAX, &mut sink, &steady),
            Ok(body.len() as u64)
        );
        // 64 KiB in 30 s: about 2 KiB/s, under the floor.
        let slow = || Duration::from_secs(30);
        assert_eq!(
            copy_capped(&mut body.as_slice(), u64::MAX, &mut sink, &slow),
            Err(NetError::Timeout)
        );
        // Within the grace any rate goes.
        let early = || BODY_RATE_GRACE;
        assert!(copy_capped(&mut body.as_slice(), u64::MAX, &mut sink, &early).is_ok());
    }

    #[test]
    fn the_bucket_allows_a_burst_then_one_per_period() {
        let limit = RateLimit::new(3, Duration::from_millis(1500));
        let t0 = Instant::now();
        assert!((0..3).all(|_| limit.try_take_at(t0)));
        assert!(!limit.try_take_at(t0));
        assert!(!limit.try_take_at(t0 + Duration::from_millis(1400)));
        assert!(limit.try_take_at(t0 + Duration::from_millis(1600)));
        assert!(!limit.try_take_at(t0 + Duration::from_millis(1700)));
        // A long pause refills to the burst, not beyond.
        let later = t0 + Duration::from_secs(3600);
        assert!((0..3).all(|_| limit.try_take_at(later)));
        assert!(!limit.try_take_at(later));
    }

    #[test]
    fn validators_from_a_server_never_carry_a_line_break() {
        let clean = Validators {
            etag: Some("\"abc\"\r\nX-Evil: 1".into()),
            last_modified: Some("Wed, 26 Nov 2026 10:00:00 GMT".into()),
        }
        .clean();
        assert_eq!(clean.etag, None);
        assert_eq!(
            clean.last_modified.as_deref(),
            Some("Wed, 26 Nov 2026 10:00:00 GMT")
        );
        let long = Validators {
            etag: Some("a".repeat(MAX_VALIDATOR_CHARS + 1)),
            last_modified: Some(String::new()),
        }
        .clean();
        assert_eq!(long, Validators::default());
        let unicode = Validators {
            etag: Some("\"é\"".into()),
            last_modified: None,
        };
        assert_eq!(unicode.clean().etag, None);
    }

    #[test]
    fn errors_are_keys_without_text() {
        assert_eq!(NetError::Status(503).key(), "net.status");
        assert_eq!(NetError::Timeout.to_string(), "net.timeout");
    }

    /// Red team M1: ureq reads `ALL_PROXY`, `HTTPS_PROXY` and `HTTP_PROXY`
    /// by itself, and goes direct for a SOCKS proxy it cannot speak. The
    /// client never takes a proxy, whatever the environment says.
    #[test]
    fn the_client_never_takes_a_proxy_from_the_environment() {
        assert!(HttpsClient::new().agent.config().proxy().is_none());
        assert!(HttpsClient::new().agent.config().https_only());
        assert_eq!(HttpsClient::new().agent.config().max_redirects(), 0);
    }

    /// The real client against nothing: a local name that refuses at once (an address cannot be a host).
    /// No request leaves the computer.
    #[test]
    fn a_refused_connection_is_unreachable_not_a_panic() {
        let client = HttpsClient::new();
        let url = HttpsUrl::new("https://localhost/x", &["localhost"]).unwrap();
        let err = client.get(&url, 1024).unwrap_err();
        assert!(
            matches!(
                err,
                NetError::Unreachable | NetError::Failed | NetError::Timeout
            ),
            "{err:?}"
        );
    }
}
