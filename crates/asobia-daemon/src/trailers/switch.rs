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

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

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
}
