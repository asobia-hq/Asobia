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
//! | redirects | none followed (a 3xx is an error) |
//! | connect | at most [`CONNECT_TIMEOUT`] |
//! | whole request | at most [`REQUEST_TIMEOUT`], body included |
//! | body | at most the caller's limit, refused beyond (`net.too_large`) |
//! | certificates | the system's own verifier (`rustls-platform-verifier`), TLS 1.2 and 1.3 by rustls with *ring* |
//! | headers sent | a fixed `User-Agent` (`Asobia/<version>`), `Accept`; no cookies, no keys |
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
    /// `hosts` (ASCII, compared without case), no port and no user part, and
    /// `<rest>` only visible ASCII without `\ " < > ^ ` { | }` and without a
    /// fragment; at most [`MAX_URL_CHARS`]. Anything else is `None`.
    pub fn new(raw: &str, hosts: &[&str]) -> Option<HttpsUrl> {
        if raw.len() > MAX_URL_CHARS || !raw.is_ascii() {
            return None;
        }
        let rest = raw
            .get(..8)
            .filter(|scheme| scheme.eq_ignore_ascii_case("https://"))
            .map(|_| &raw[8..])?;
        let (host, path) = rest.split_at(rest.find('/')?);
        if !hosts.iter().any(|h| h.eq_ignore_ascii_case(host)) {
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
}

/// An HTTPS `GET` with a body limit. The daemon holds an `Arc<dyn Fetch>`:
/// [`HttpsClient`] for real, a fake in tests.
pub trait Fetch: Send + Sync {
    /// The body of a `200` answer to `url`, at most `max_bytes` long.
    fn get(&self, url: &HttpsUrl, max_bytes: u64) -> Result<Vec<u8>, NetError>;
}

/// The real client: `ureq` with rustls, under the rules of the module docs.
pub struct HttpsClient {
    agent: ureq::Agent,
}

impl Default for HttpsClient {
    fn default() -> Self {
        Self::new()
    }
}

impl HttpsClient {
    pub fn new() -> Self {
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
            .timeout_global(Some(REQUEST_TIMEOUT))
            .max_response_header_size(64 * 1024)
            .user_agent(concat!("Asobia/", env!("CARGO_PKG_VERSION")))
            .accept("application/json")
            .save_redirect_history(false)
            .tls_config(tls)
            .build();
        Self {
            agent: config.into(),
        }
    }
}

impl Fetch for HttpsClient {
    fn get(&self, url: &HttpsUrl, max_bytes: u64) -> Result<Vec<u8>, NetError> {
        let mut response = self.agent.get(url.as_str()).call().map_err(error_of)?;
        let status = response.status().as_u16();
        if status != 200 {
            return Err(NetError::Status(status));
        }
        response
            .body_mut()
            .with_config()
            .limit(max_bytes)
            .read_to_vec()
            .map_err(error_of)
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
    fn errors_are_keys_without_text() {
        assert_eq!(NetError::Status(503).key(), "net.status");
        assert_eq!(NetError::Timeout.to_string(), "net.timeout");
    }

    /// The real client against nothing: an address that refuses at once.
    /// No request leaves the computer.
    #[test]
    fn a_refused_connection_is_unreachable_not_a_panic() {
        let client = HttpsClient::new();
        let url = HttpsUrl::new("https://127.0.0.1/x", &["127.0.0.1"]).unwrap();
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
