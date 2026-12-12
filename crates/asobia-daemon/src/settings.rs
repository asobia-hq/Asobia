//! `settings.get` and `settings.set`: the user's settings in the database
//! (`setting` table), checked against the allowlist of the protocol
//! (`asobia_rpc::methods::settings::SETTINGS`).
//!
//! The daemon acts on three of them itself ([`Settings::apply`]): `trailers.download`,
//! the network switch of the trailer lookup, `installs.download`, the network switch of
//! Asobia's own game downloads ([`Settings::games_switch`], read by the install engines
//! that go online), and `play.quiet_steam`, whether Steam's helpers are kept quiet while
//! a game runs. The others belong to the window; the daemon only keeps them.
//!
//! **Both network switches fail closed.** Storing a value and acting on it happen
//! under one lock, so two changes at once can never leave the database
//! saying off and the network on (red team). Off is acted on even when it
//! cannot be stored; on only once it is stored. At start, a value that
//! cannot be read, or one that is not a bool, is off.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use asobia_rpc::RpcError;
use asobia_rpc::error::codes;
use asobia_rpc::methods::settings::{self, SETTINGS, keys};
use asobia_store::Store;
use jiff::Timestamp;
use serde_json::{Map, Value};

use crate::log::Log;
use crate::quiet::QuietSteam;
use crate::trailers::Trailers;
use crate::trailers::hls::Quality;

/// The stored network switch of trailers and store pictures: on when nothing is stored (the
/// default, D11), off when what is stored is not a bool or cannot be read (fail closed).
/// The daemon reads it **before the first scan**, so nothing goes out meanwhile.
pub fn stored_downloads_on(store: &Store, log: &Log) -> bool {
    stored_switch_on(store, log, keys::TRAILERS_DOWNLOAD)
}

/// A stored network switch (`trailers.download`, `installs.download`): on when nothing is
/// stored, off when what is stored is not a bool or cannot be read.
fn stored_switch_on(store: &Store, log: &Log, key: &str) -> bool {
    match store.read(|r| r.setting::<Value>(key)) {
        Ok(None) => true,
        Ok(Some(Value::Bool(on))) => on,
        Ok(Some(_)) => {
            log.line(&format!("settings: the stored switch {key} is not a bool"));
            false
        }
        Err(e) => {
            log.line(&format!("settings: cannot read them: {}", e.key()));
            false
        }
    }
}

pub struct Settings {
    store: Store,
    trailers: Arc<Trailers>,
    quiet: Arc<QuietSteam>,
    log: Arc<Log>,
    /// `installs.download`: while off, no game download goes online (D11).
    games: Arc<AtomicBool>,
    /// Held while a value is stored and acted on.
    writing: Mutex<()>,
}

impl Settings {
    pub fn new(
        store: Store,
        trailers: Arc<Trailers>,
        quiet: Arc<QuietSteam>,
        log: Arc<Log>,
    ) -> Self {
        Self {
            store,
            trailers,
            quiet,
            log,
            games: Arc::new(AtomicBool::new(true)),
            writing: Mutex::new(()),
        }
    }

    /// The network switch of Asobia's own game downloads (`installs.download`), for the
    /// install engines that go online: on until a stored off is applied, off at once when
    /// the user turns it off.
    pub fn games_switch(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.games)
    }

    fn is_switch(key: &str) -> bool {
        key == keys::TRAILERS_DOWNLOAD || key == keys::INSTALLS_DOWNLOAD
    }

    /// The values of `wanted` (every key when empty): stored, or default.
    pub fn get(&self, wanted: &[String]) -> Result<Map<String, Value>, RpcError> {
        let specs = if wanted.is_empty() {
            SETTINGS.iter().collect::<Vec<_>>()
        } else {
            wanted
                .iter()
                .map(|k| settings::known(k))
                .collect::<Result<Vec<_>, _>>()?
        };
        let mut values = Map::new();
        for spec in specs {
            let stored = self.stored(spec.key)?;
            let broken = stored.as_ref().is_some_and(|v| spec.canonical(v).is_none());
            let value = if broken && Self::is_switch(spec.key) {
                // As the daemon acts on it: a broken switch is off.
                Value::Bool(false)
            } else {
                spec.read(stored.as_ref())
            };
            values.insert(spec.key.to_owned(), value);
        }
        Ok(values)
    }

    /// Checks and stores one value; answers it as stored.
    pub fn set(&self, key: &str, value: &Value) -> Result<Value, RpcError> {
        let value = settings::check(key, value)?;
        let key = key.to_owned();
        let _writing = self.writing.lock().unwrap_or_else(|p| p.into_inner());
        // Turning the network off never waits for the database.
        let closes = Self::is_switch(&key) && value == Value::Bool(false);
        if closes {
            self.apply(&key, &value);
        }
        let to_store = value.clone();
        let stored = {
            let key = key.clone();
            self.store
                .write(move |w| w.set_setting(&key, &to_store, Timestamp::now()))
        };
        if let Err(e) = stored {
            self.log
                .line(&format!("settings: cannot store a value: {}", e.key()));
            return Err(RpcError::new(codes::SETTING_NOT_SAVED));
        }
        if !closes {
            self.apply(&key, &value);
        }
        Ok(value)
    }

    /// What the daemon does with a value: `trailers.download` switches the
    /// trailer lookup's network on or off.
    fn apply(&self, key: &str, value: &Value) {
        if key == keys::TRAILERS_DOWNLOAD {
            let on = value.as_bool().unwrap_or(true);
            self.trailers.set_downloads(on);
            self.log.line(if on {
                "settings: trailer downloads on"
            } else {
                "settings: trailer downloads off"
            });
        } else if key == keys::TRAILERS_QUALITY {
            self.trailers.set_quality(
                value
                    .as_str()
                    .and_then(Quality::from_tag)
                    .unwrap_or(Quality::DEFAULT),
            );
        } else if key == keys::PLAY_QUIET_STEAM {
            self.quiet.set_enabled(value.as_bool().unwrap_or(true));
        } else if key == keys::INSTALLS_DOWNLOAD {
            let on = value.as_bool().unwrap_or(false);
            self.games.store(on, Ordering::Release);
            self.log.line(if on {
                "settings: game downloads on"
            } else {
                "settings: game downloads off"
            });
        }
    }

    /// At start: the stored values the daemon acts on.
    pub fn apply_stored(&self) {
        let _writing = self.writing.lock().unwrap_or_else(|p| p.into_inner());
        let on = stored_downloads_on(&self.store, &self.log);
        self.trailers.set_downloads(on);
        if !on {
            self.log.line("settings: trailer downloads off");
        }
        let games = stored_switch_on(&self.store, &self.log, keys::INSTALLS_DOWNLOAD);
        self.games.store(games, Ordering::Release);
        if !games {
            self.log.line("settings: game downloads off");
        }
        // A stored quality that is not one of the three (or nothing) is the default.
        let quality = self
            .store
            .read(|r| r.setting::<Value>(keys::TRAILERS_QUALITY))
            .ok()
            .flatten();
        self.trailers.set_quality(
            quality
                .as_ref()
                .and_then(Value::as_str)
                .and_then(Quality::from_tag)
                .unwrap_or(Quality::DEFAULT),
        );
        // Anything but a stored `false` (nothing, or a value that does not fit) is the
        // default: on.
        let quiet = self
            .store
            .read(|r| r.setting::<Value>(keys::PLAY_QUIET_STEAM))
            .ok()
            .flatten();
        self.quiet
            .set_enabled(quiet.is_none_or(|v| v.as_bool().unwrap_or(true)));
    }

    fn stored(&self, key: &str) -> Result<Option<Value>, RpcError> {
        self.store.read(|r| r.setting::<Value>(key)).or_else(|e| {
            // A value that is not JSON at all (a hand-edited database) reads as none.
            if e.key() == "store.bad_row" {
                return Ok(None);
            }
            self.log
                .line(&format!("settings: cannot read a value: {}", e.key()));
            Err(RpcError::internal())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use asobia_net::{Fetch, HttpsUrl, NetError};
    use serde_json::json;

    struct NoNet;
    impl Fetch for NoNet {
        fn get(&self, _: &HttpsUrl, _: u64) -> Result<Vec<u8>, NetError> {
            Err(NetError::Unreachable)
        }
    }

    fn settings(dir: &std::path::Path) -> (Settings, Arc<Trailers>) {
        settings_with_quiet(dir).0
    }

    fn settings_with_quiet(dir: &std::path::Path) -> ((Settings, Arc<Trailers>), Arc<QuietSteam>) {
        let log = Arc::new(Log::open(dir, false));
        let store = Store::open(&dir.join("asobia.db")).unwrap();
        let trailers = Arc::new(Trailers::new(Arc::new(NoNet), Some(dir), Arc::clone(&log)));
        let quiet = Arc::new(QuietSteam::new(
            Arc::new(crate::quiet::NoQuiet),
            Arc::clone(&log),
            true,
        ));
        let keeper = Arc::clone(&quiet);
        (
            (
                Settings::new(store, Arc::clone(&trailers), quiet, log),
                trailers,
            ),
            keeper,
        )
    }

    #[test]
    fn values_are_checked_stored_and_survive_a_new_start() {
        let dir = tempfile::tempdir().unwrap();
        let (s, _) = settings(dir.path());
        let all = s.get(&[]).unwrap();
        assert_eq!(all.len(), SETTINGS.len());
        assert_eq!(all["ui.theme"], json!("system"));
        assert_eq!(s.set("ui.theme", &json!("light")).unwrap(), json!("light"));
        assert_eq!(
            s.set("ui.theme", &json!("plaid")).unwrap_err().kind,
            "settings.invalid_value"
        );
        assert_eq!(
            s.get(&["nope.key".into()]).unwrap_err().kind,
            "settings.unknown_key"
        );
        drop(s);
        let (again, _) = settings(dir.path());
        assert_eq!(
            again.get(&["ui.theme".into()]).unwrap()["ui.theme"],
            json!("light")
        );
    }

    /// `trailers.quality` (1.10) reaches the trailers at once and again after a restart; a
    /// stored value that is not one of the three is the default, 720.
    #[test]
    fn the_trailer_quality_reaches_the_trailers_and_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let (s, trailers) = settings(dir.path());
        assert_eq!(trailers.quality(), Quality::P720);
        assert_eq!(s.get(&[]).unwrap()["trailers.quality"], json!("720"));
        assert_eq!(
            s.set("trailers.quality", &json!("1080")).unwrap(),
            json!("1080")
        );
        assert_eq!(trailers.quality(), Quality::P1080);
        assert_eq!(
            s.set("trailers.quality", &json!("4k")).unwrap_err().kind,
            "settings.invalid_value"
        );
        assert_eq!(
            trailers.quality(),
            Quality::P1080,
            "a refused value changes nothing"
        );
        drop(s);
        let (again, trailers) = settings(dir.path());
        assert_eq!(
            trailers.quality(),
            Quality::P720,
            "before the stored values are applied"
        );
        again.apply_stored();
        assert_eq!(trailers.quality(), Quality::P1080);
        again
            .store
            .write(|w| w.set_setting("trailers.quality", &json!("2160"), Timestamp::now()))
            .unwrap();
        again.apply_stored();
        assert_eq!(trailers.quality(), Quality::P720);
        assert_eq!(again.get(&[]).unwrap()["trailers.quality"], json!("720"));
    }

    #[test]
    fn the_stored_network_switch_reads_the_same_before_the_first_scan() {
        let dir = tempfile::tempdir().unwrap();
        let (s, _) = settings(dir.path());
        let log = Log::open(dir.path(), false);
        let read = || stored_downloads_on(&s.store, &log);
        assert!(read(), "nothing stored: on");
        for (value, on) in [
            (json!(false), false),
            (json!(true), true),
            (json!("no"), false),
            (json!(0), false),
        ] {
            s.store
                .write({
                    let value = value.clone();
                    move |w| w.set_setting("trailers.download", &value, Timestamp::now())
                })
                .unwrap();
            assert_eq!(read(), on, "{value}");
        }
    }

    #[test]
    fn a_stored_value_that_does_not_fit_reads_as_the_default() {
        let dir = tempfile::tempdir().unwrap();
        let (s, _) = settings(dir.path());
        s.store
            .write(|w| w.set_setting("ui.theme", &json!(42), Timestamp::now()))
            .unwrap();
        assert_eq!(s.get(&[]).unwrap()["ui.theme"], json!("system"));
    }

    /// A colour source stored as "brand" (an older version of the window) reads
    /// as "custom" with the old brand seed, so the window keeps its colours.
    #[test]
    fn a_stored_brand_reads_as_custom_with_the_brand_seed() {
        let dir = tempfile::tempdir().unwrap();
        let (s, _) = settings(dir.path());
        s.store
            .write(|w| w.set_setting("ui.color_source", &json!("brand"), Timestamp::now()))
            .unwrap();
        let all = s.get(&[]).unwrap();
        assert_eq!(all["ui.color_source"], json!("custom"));
        assert_eq!(all["ui.color_seed"], json!("#1e50a2"));
        // The seed one picks is checked, kept and read back in one form.
        assert_eq!(
            s.set("ui.color_seed", &json!("#7A2FA0")).unwrap(),
            json!("#7a2fa0")
        );
        assert_eq!(
            s.set("ui.color_seed", &json!("plaid")).unwrap_err().kind,
            "settings.invalid_value"
        );
        assert_eq!(
            s.get(&["ui.color_seed".into()]).unwrap()["ui.color_seed"],
            json!("#7a2fa0")
        );
    }

    /// Red team 4: four changes of the switch at once, many times. The database and the
    /// network must agree after every round.
    #[test]
    fn changes_at_once_leave_the_store_and_the_network_agreeing() {
        let dir = tempfile::tempdir().unwrap();
        let (s, trailers) = settings(dir.path());
        let s = Arc::new(s);
        for round in 0..400 {
            let barrier = Arc::new(std::sync::Barrier::new(4));
            let threads: Vec<_> = [false, true, false, true]
                .into_iter()
                .map(|v| {
                    let (s, barrier) = (Arc::clone(&s), Arc::clone(&barrier));
                    std::thread::spawn(move || {
                        barrier.wait();
                        s.set("trailers.download", &json!(v)).unwrap();
                    })
                })
                .collect();
            for t in threads {
                t.join().unwrap();
            }
            let stored =
                s.get(&["trailers.download".into()]).unwrap()["trailers.download"] == json!(true);
            assert_eq!(stored, trailers.downloads_on(), "round {round}");
        }
    }

    /// Fail closed: a stored switch that is not a bool starts off.
    #[test]
    fn a_broken_stored_switch_starts_off() {
        let dir = tempfile::tempdir().unwrap();
        let (s, trailers) = settings(dir.path());
        s.store
            .write(|w| w.set_setting("trailers.download", &json!("yes"), Timestamp::now()))
            .unwrap();
        s.apply_stored();
        assert!(!trailers.downloads_on());
        assert_eq!(s.get(&[]).unwrap()["trailers.download"], json!(false));
    }

    #[test]
    fn the_quiet_steam_switch_is_checked_stored_and_reaches_the_keeper() {
        let dir = tempfile::tempdir().unwrap();
        let ((s, _), keeper) = settings_with_quiet(dir.path());
        assert!(keeper.is_enabled());
        assert_eq!(s.get(&[]).unwrap()["play.quiet_steam"], json!(true));
        assert_eq!(
            s.set("play.quiet_steam", &json!("no")).unwrap_err().kind,
            "settings.invalid_value"
        );
        s.set("play.quiet_steam", &json!(false)).unwrap();
        assert!(!keeper.is_enabled());
        assert_eq!(s.get(&[]).unwrap()["play.quiet_steam"], json!(false));
        // A stored value that does not fit reads as the default.
        s.store
            .write(|w| w.set_setting("play.quiet_steam", &json!(3), Timestamp::now()))
            .unwrap();
        assert_eq!(s.get(&[]).unwrap()["play.quiet_steam"], json!(true));
        s.apply_stored();
        assert!(
            keeper.is_enabled(),
            "a value that does not fit starts as the default"
        );
    }

    /// D11: the game downloads' own switch, apart from the trailers'. On by default, off at
    /// once, kept, read back at the next start, and a stored value that is not a bool is off.
    #[test]
    fn the_game_download_switch_is_its_own_and_fails_closed() {
        let dir = tempfile::tempdir().unwrap();
        let (s, trailers) = settings(dir.path());
        let games = s.games_switch();
        assert!(games.load(Ordering::Acquire));
        assert_eq!(s.get(&[]).unwrap()["installs.download"], json!(true));
        s.set("installs.download", &json!(false)).unwrap();
        assert!(!games.load(Ordering::Acquire));
        assert!(
            trailers.downloads_on(),
            "the trailers' switch is another one"
        );
        assert_eq!(
            s.set("installs.download", &json!("off")).unwrap_err().kind,
            "settings.invalid_value"
        );
        drop(s);
        let (s, _) = settings(dir.path());
        let games = s.games_switch();
        assert!(games.load(Ordering::Acquire), "on until applied");
        s.apply_stored();
        assert!(!games.load(Ordering::Acquire));
        s.set("installs.download", &json!(true)).unwrap();
        assert!(games.load(Ordering::Acquire));
        s.store
            .write(|w| w.set_setting("installs.download", &json!(1), Timestamp::now()))
            .unwrap();
        s.apply_stored();
        assert!(!games.load(Ordering::Acquire));
        assert_eq!(s.get(&[]).unwrap()["installs.download"], json!(false));
    }

    #[test]
    fn the_network_switch_reaches_the_trailers() {
        let dir = tempfile::tempdir().unwrap();
        let (s, trailers) = settings(dir.path());
        assert!(trailers.downloads_on());
        s.set("trailers.download", &json!(false)).unwrap();
        assert!(!trailers.downloads_on());
        drop(s);
        drop(trailers);
        // A new start reads it back.
        let (s, trailers) = settings(dir.path());
        assert!(
            trailers.downloads_on(),
            "on until the stored value is applied"
        );
        s.apply_stored();
        assert!(!trailers.downloads_on());
        s.set("trailers.download", &json!(true)).unwrap();
        assert!(trailers.downloads_on());
    }
}
