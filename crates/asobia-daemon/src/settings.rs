//! `settings.get` and `settings.set`: the user's settings in the database
//! (`setting` table), checked against the allowlist of the protocol
//! (`asobia_rpc::methods::settings::SETTINGS`).
//!
//! The daemon acts on one of them itself: `trailers.download`, the network
//! switch of the trailer lookup ([`Settings::apply`]). The others belong to
//! the window; the daemon only keeps them.

use std::sync::Arc;

use asobia_rpc::RpcError;
use asobia_rpc::error::codes;
use asobia_rpc::methods::settings::{self, SETTINGS, keys};
use asobia_store::Store;
use jiff::Timestamp;
use serde_json::{Map, Value};

use crate::log::Log;
use crate::trailers::Trailers;

pub struct Settings {
    store: Store,
    trailers: Arc<Trailers>,
    log: Arc<Log>,
}

impl Settings {
    pub fn new(store: Store, trailers: Arc<Trailers>, log: Arc<Log>) -> Self {
        Self {
            store,
            trailers,
            log,
        }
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
            values.insert(spec.key.to_owned(), spec.read(stored.as_ref()));
        }
        Ok(values)
    }

    /// Checks and stores one value; answers it as stored.
    pub fn set(&self, key: &str, value: &Value) -> Result<Value, RpcError> {
        let value = settings::check(key, value)?;
        let key = key.to_owned();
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
        self.apply(&key, &value);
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
        }
    }

    /// At start: the stored values the daemon acts on.
    pub fn apply_stored(&self) {
        match self.get(&[keys::TRAILERS_DOWNLOAD.to_owned()]) {
            Ok(values) => {
                let on = values
                    .get(keys::TRAILERS_DOWNLOAD)
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                self.trailers.set_downloads(on);
                if !on {
                    self.log.line("settings: trailer downloads off");
                }
            }
            Err(e) => self
                .log
                .line(&format!("settings: cannot read them: {}", e.kind)),
        }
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
        let log = Arc::new(Log::open(dir, false));
        let store = Store::open(&dir.join("asobia.db")).unwrap();
        let trailers = Arc::new(Trailers::new(Arc::new(NoNet), Some(dir), Arc::clone(&log)));
        (Settings::new(store, Arc::clone(&trailers), log), trailers)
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

    #[test]
    fn a_stored_value_that_does_not_fit_reads_as_the_default() {
        let dir = tempfile::tempdir().unwrap();
        let (s, _) = settings(dir.path());
        s.store
            .write(|w| w.set_setting("ui.theme", &json!(42), Timestamp::now()))
            .unwrap();
        assert_eq!(s.get(&[]).unwrap()["ui.theme"], json!("system"));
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
