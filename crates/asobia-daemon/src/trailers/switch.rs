//! The network switch of the store downloads (`trailers.download`), as one word.
//!
//! The word holds whether the switch is on (its lowest bit) and how many times it has been
//! turned (the rest), so a reader sees one consistent state, never "on" from before a turn
//! and the count from after it. An operation that downloads takes a [`Token`] (the word,
//! while on) and publishes what it brought (a rename into a cache, a cache entry) only
//! through [`Switch::publish`], which runs under the same lock as every turn: a turn waits
//! for a publication under way, and a publication after a turn (off, or off and on again)
//! is refused. One token is taken for a whole operation (a trailer's every piece, a page and
//! its parsing), so a turn between two of its requests is seen too.
//!
//! [`Bound`] is a fetch held to one operation's token: each of its requests is let out only
//! while the switch is still at that token, and its streamed body is cut at the first piece
//! after a turn. An operation that does work of its own between its look at the token and
//! a request (a draft on disk, a piece checked) sends its requests through it, so a turn
//! meanwhile (off and on again) never lets an old operation's request out under the new
//! state (Codex review 3). The same check right before a request is all a gate can do: a
//! turn between it and the request leaving gets the body cut at its first piece.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use asobia_net::{Fetch, Freshness, HttpsUrl, NetError, Validators};

/// The state an operation started in. Equal only while the switch stayed on, untouched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Token(u64);

/// See the module docs.
#[derive(Debug)]
pub struct Switch {
    word: AtomicU64,
    /// Held by every turn and every publication.
    turning: Mutex<()>,
}

impl Default for Switch {
    fn default() -> Self {
        Self::new(true)
    }
}

impl Switch {
    pub fn new(on: bool) -> Self {
        Self {
            word: AtomicU64::new(u64::from(on)),
            turning: Mutex::new(()),
        }
    }

    pub fn on(&self) -> bool {
        self.word.load(Ordering::Acquire) & 1 == 1
    }

    /// The token of an operation starting now; `None` while the switch is off.
    pub fn token(&self) -> Option<Token> {
        let word = self.word.load(Ordering::Acquire);
        (word & 1 == 1).then_some(Token(word))
    }

    /// The state now, on or off: whether it moved since is [`Switch::moved_since`].
    pub fn state(&self) -> Token {
        Token(self.word.load(Ordering::Acquire))
    }

    /// Whether the switch is still on and untouched since `token`.
    pub fn still(&self, token: Token) -> bool {
        token.0 & 1 == 1 && self.word.load(Ordering::Acquire) == token.0
    }

    /// Whether the switch was turned (or is off) since `state`.
    pub fn moved_since(&self, state: Token) -> bool {
        self.word.load(Ordering::Acquire) != state.0 || state.0 & 1 == 0
    }

    /// Runs `publish` when the switch is still on and untouched since `token`, under the lock
    /// every turn takes; `None` (and nothing run) otherwise.
    pub fn publish<T>(&self, token: Token, publish: impl FnOnce() -> T) -> Option<T> {
        let _turning = self.turning.lock().unwrap_or_else(|p| p.into_inner());
        self.still(token).then(publish)
    }

    /// Turns the switch; true when it changed. Waits for a publication under way.
    pub fn set(&self, on: bool) -> bool {
        let _turning = self.turning.lock().unwrap_or_else(|p| p.into_inner());
        let word = self.word.load(Ordering::Acquire);
        if (word & 1 == 1) == on {
            return false;
        }
        // The count moves on (by 2, past the flag), the flag is the new one.
        let next = (word & !1).wrapping_add(2) | u64::from(on);
        self.word.store(next, Ordering::Release);
        true
    }
}

/// A fetch whose every request belongs to the operation that began with `token`.
pub struct Bound<'a> {
    inner: &'a dyn Fetch,
    switch: &'a Switch,
    token: Token,
}

impl<'a> Bound<'a> {
    pub fn new(inner: &'a dyn Fetch, switch: &'a Switch, token: Token) -> Self {
        Self {
            inner,
            switch,
            token,
        }
    }

    /// Refused once the switch was turned since the token.
    fn open(&self) -> Result<(), NetError> {
        if self.switch.still(self.token) {
            Ok(())
        } else {
            Err(NetError::SwitchedOff)
        }
    }

    /// The request's result, unless the switch moved meanwhile.
    fn settle<T>(&self, result: Result<T, NetError>) -> Result<T, NetError> {
        self.open().and(result)
    }

    fn cut<'s>(&'s self, sink: &'s mut dyn std::io::Write) -> Switched<'s> {
        Switched {
            sink,
            switch: self.switch,
            token: self.token,
        }
    }
}

impl Fetch for Bound<'_> {
    // Buffered: not cut (the inner fetcher's whole-request deadline holds), thrown away.
    fn get(&self, url: &HttpsUrl, max_bytes: u64) -> Result<Vec<u8>, NetError> {
        self.open()?;
        let result = self.inner.get(url, max_bytes);
        self.settle(result)
    }

    fn get_into(
        &self,
        url: &HttpsUrl,
        max_bytes: u64,
        sink: &mut dyn std::io::Write,
    ) -> Result<u64, NetError> {
        self.open()?;
        let result = self.inner.get_into(url, max_bytes, &mut self.cut(sink));
        self.settle(result)
    }

    fn get_into_if_changed(
        &self,
        url: &HttpsUrl,
        max_bytes: u64,
        known: &Validators,
        sink: &mut dyn std::io::Write,
    ) -> Result<Freshness, NetError> {
        self.open()?;
        let result = self
            .inner
            .get_into_if_changed(url, max_bytes, known, &mut self.cut(sink));
        self.settle(result)
    }

    fn get_into_redirected(
        &self,
        url: &HttpsUrl,
        redirect_hosts: &[&str],
        max_bytes: u64,
        sink: &mut dyn std::io::Write,
    ) -> Result<u64, NetError> {
        self.open()?;
        let result =
            self.inner
                .get_into_redirected(url, redirect_hosts, max_bytes, &mut self.cut(sink));
        self.settle(result)
    }
}

/// A sink that refuses the next piece of body once the switch moved since `token`.
struct Switched<'a> {
    sink: &'a mut dyn std::io::Write,
    switch: &'a Switch,
    token: Token,
}

impl std::io::Write for Switched<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if !self.switch.still(self.token) {
            return Err(std::io::Error::other("the network switch is off"));
        }
        self.sink.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.sink.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_holds_only_while_the_switch_is_untouched() {
        let switch = Switch::new(true);
        let token = switch.token().unwrap();
        assert!(switch.still(token));
        assert_eq!(switch.publish(token, || 7), Some(7));
        assert!(!switch.set(true), "already on");
        assert!(switch.set(false));
        assert!(switch.token().is_none() && !switch.on());
        assert!(switch.set(true));
        // Off and on again: an older token is spent.
        assert!(!switch.still(token));
        assert_eq!(switch.publish(token, || 7), None);
        let state = switch.state();
        assert!(!switch.moved_since(state));
        switch.set(false);
        assert!(switch.moved_since(state));
        assert!(switch.moved_since(switch.state()), "off counts as moved");
    }

    #[test]
    fn a_turn_waits_for_a_publication_under_way() {
        let switch = std::sync::Arc::new(Switch::new(true));
        let token = switch.token().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let publisher = {
            let switch = std::sync::Arc::clone(&switch);
            std::thread::spawn(move || {
                switch.publish(token, || {
                    tx.send(()).unwrap();
                    std::thread::sleep(std::time::Duration::from_millis(200));
                    switch.on()
                })
            })
        };
        rx.recv().unwrap();
        let started = std::time::Instant::now();
        assert!(switch.set(false));
        assert!(started.elapsed() >= std::time::Duration::from_millis(150));
        // It published while on.
        assert_eq!(publisher.join().unwrap(), Some(true));
    }

    /// Counts requests; its body is `abc`.
    #[derive(Default)]
    struct Counts(std::sync::atomic::AtomicUsize);

    impl Fetch for Counts {
        fn get(&self, _: &HttpsUrl, _: u64) -> Result<Vec<u8>, NetError> {
            self.0.fetch_add(1, Ordering::AcqRel);
            Ok(b"abc".to_vec())
        }
    }

    fn url() -> HttpsUrl {
        HttpsUrl::new("https://video.example.com/a.m4s", &["video.example.com"]).unwrap()
    }

    /// Codex review 3: an operation's request goes out under the token the operation began
    /// with, never under the state the switch came to since (off and on again).
    #[test]
    fn a_bound_request_never_goes_out_after_a_turn_even_with_the_switch_on_again() {
        let switch = Switch::new(true);
        let inner = Counts::default();
        let token = switch.token().unwrap();
        let bound = Bound::new(&inner, &switch, token);
        assert_eq!(bound.get(&url(), 10), Ok(b"abc".to_vec()));
        let mut out = Vec::new();
        assert_eq!(bound.get_into(&url(), 10, &mut out), Ok(3));
        assert_eq!(out, b"abc");
        assert_eq!(inner.0.load(Ordering::Acquire), 2);
        switch.set(false);
        switch.set(true);
        assert!(switch.on());
        assert_eq!(bound.get(&url(), 10), Err(NetError::SwitchedOff));
        assert_eq!(
            bound.get_into(&url(), 10, &mut Vec::new()),
            Err(NetError::SwitchedOff)
        );
        assert_eq!(inner.0.load(Ordering::Acquire), 2, "nothing more went out");
    }

    /// A turn while a bound request's body comes: the body is cut at its next piece and the
    /// request is refused as switched off.
    #[test]
    fn a_bound_body_is_cut_at_its_next_piece_after_a_turn() {
        struct Turns<'a>(&'a Switch);
        impl Fetch for Turns<'_> {
            fn get(&self, _: &HttpsUrl, _: u64) -> Result<Vec<u8>, NetError> {
                Ok(b"abc".to_vec())
            }

            fn get_into(
                &self,
                _: &HttpsUrl,
                _: u64,
                sink: &mut dyn std::io::Write,
            ) -> Result<u64, NetError> {
                sink.write_all(b"ab").map_err(|_| NetError::Failed)?;
                self.0.set(false);
                self.0.set(true);
                sink.write_all(b"c").map_err(|_| NetError::Failed)?;
                Ok(3)
            }
        }
        let switch = Switch::new(true);
        let inner = Turns(&switch);
        let bound = Bound::new(&inner, &switch, switch.token().unwrap());
        let mut out = Vec::new();
        assert_eq!(
            bound.get_into(&url(), 10, &mut out),
            Err(NetError::SwitchedOff)
        );
        assert_eq!(out, b"ab");
    }
}
