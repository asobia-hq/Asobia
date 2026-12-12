//! `settings.get` and `settings.set` (protocol 1.2, feature `settings`):
//! the user's settings, owned by the daemon and kept in its database.
//!
//! Only the keys of [`SETTINGS`] exist. Each has a type, a default and,
//! for a choice, its allowed values; a client never invents a key, and a
//! value that does not fit its key is refused. The daemon stores only
//! values that passed [`check`], and reads a stored value through
//! [`Spec::read`] again, so a value an older or broken writer left behind
//! reads as the default.
//!
//! | Key | Type | Default | Used by |
//! |---|---|---|---|
//! | `ui.theme` | `"system"`, `"light"`, `"dark"` | `"system"` | the window |
//! | `ui.color_source` | `"cover"`, `"custom"` | `"cover"` | the window: the colours of the game you look at, or its own seed |
//! | `ui.color_seed` | `#rrggbb` | `#1e50a2` | the window: the seed of `"custom"` |
//! | `ui.reduce_motion` | bool | `false` | the window (on top of the system's setting) |
//! | `ui.language` | `"system"`, `"en"`, `"ru"`, `"zh_CN"`, `"es"`, `"pt_BR"`, `"de"`, `"fr"`, `"ja"`, `"ko"` | `"system"` | the window |
//! | `library.show_not_installed` | bool | `true` | the window's library |
//! | `library.hidden_accounts` | account keys | `[]` | the window's library: games only these accounts have are hidden; they and their hours are left out of a game's total and ledger |
//! | `trailers.play` | bool | `true` | the window |
//! | `trailers.sound` | bool | `false` | the window (trailers are silent for now) |
//! | `trailers.volume` | whole number 0 to 100 | `100` | the window: the media viewer's trailer volume, in percent, kept from one trailer and one run to the next |
//! | `trailers.muted` | bool | `false` | the window: the media viewer's trailer sound switched off |
//! | `trailers.download` | bool | `true` | the daemon: off, `game.trailer` asks the network for nothing |
//! | `trailers.quality` | `"480"`, `"720"`, `"1080"` | `"720"` | the daemon (1.10): the tallest trailer picture taken, for the hero, the cards and the mosaic, and where the media viewer starts |
//! | `play.quiet_steam` | bool | `true` | the daemon: while a game runs, Steam's helper processes run in efficiency mode |
//! | `installs.download` | bool | `true` | the daemon: off, Asobia's own downloads of games go nowhere online (D11): a running one stops, a new one waits (`install.network_off`) |
//!
//! A value an older version stored under a name a key no longer has is read
//! as the name it became: `ui.color_source` `"brand"` (the launcher has no
//! brand colour of its own) reads as `"custom"`, and the seed's default is
//! that old brand colour, so nobody's window changes colour on the update.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::error::{RpcError, codes, looks_like_method_name};
use crate::method::Method;

/// Every value of some keys, or of all of them.
pub struct SettingsGet;

impl Method for SettingsGet {
    const NAME: &'static str = "settings.get";
    type Params = SettingsGetParams;
    type Result = SettingsGetResult;
}

/// Sets one key; the answer carries the value as stored.
pub struct SettingsSet;

impl Method for SettingsSet {
    const NAME: &'static str = "settings.set";
    type Params = SettingsSetParams;
    type Result = SettingsSetResult;
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingsGetParams {
    /// The keys wanted; empty (or missing) for all of [`SETTINGS`]. An
    /// unknown key is `settings.unknown_key`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SettingsGetResult {
    /// Key to value: the stored value, or the key's default when nothing
    /// (or nothing valid) is stored. Every key asked for is there.
    pub values: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SettingsSetParams {
    pub key: String,
    pub value: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SettingsSetResult {
    /// The value as stored (in its canonical form: account keys sorted,
    /// without repeats).
    pub value: Value,
}

/// The keys, as constants for the code that reads them.
pub mod keys {
    pub const THEME: &str = "ui.theme";
    pub const COLOR_SOURCE: &str = "ui.color_source";
    pub const COLOR_SEED: &str = "ui.color_seed";
    pub const REDUCE_MOTION: &str = "ui.reduce_motion";
    pub const LANGUAGE: &str = "ui.language";
    pub const SHOW_NOT_INSTALLED: &str = "library.show_not_installed";
    pub const HIDDEN_ACCOUNTS: &str = "library.hidden_accounts";
    pub const TRAILERS_PLAY: &str = "trailers.play";
    pub const TRAILERS_SOUND: &str = "trailers.sound";
    pub const TRAILERS_VOLUME: &str = "trailers.volume";
    pub const TRAILERS_MUTED: &str = "trailers.muted";
    pub const TRAILERS_DOWNLOAD: &str = "trailers.download";
    pub const TRAILERS_QUALITY: &str = "trailers.quality";
    pub const PLAY_QUIET_STEAM: &str = "play.quiet_steam";
    pub const INSTALLS_DOWNLOAD: &str = "installs.download";
}

/// The type of a key, with its default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Bool {
        default: bool,
    },
    /// One of `values`.
    Choice {
        values: &'static [&'static str],
        default: &'static str,
        /// Values an older version stored, read as the ones this one has:
        /// (the old name, the name it became). Still refused by `set`.
        legacy: &'static [(&'static str, &'static str)],
    },
    /// A colour seed, `#rrggbb`, the window builds its scheme from.
    Seed {
        default: &'static str,
    },
    /// A whole number from 0 to 100.
    Percent {
        default: u8,
    },
    /// A list of store account keys (`GameAccount::key`), at most
    /// [`MAX_ACCOUNT_KEYS`]; empty by default.
    AccountKeys,
}

/// One key of the allowlist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spec {
    pub key: &'static str,
    pub kind: Kind,
}

/// The most account keys one list holds (a game lists at most 16
/// accounts; a computer has a handful).
pub const MAX_ACCOUNT_KEYS: usize = 64;

/// The allowlist: every key there is, in the order a settings page shows
/// them. See the module docs for what each one does.
pub const SETTINGS: &[Spec] = &[
    Spec {
        key: keys::THEME,
        kind: Kind::Choice {
            values: &["system", "light", "dark"],
            default: "system",
            legacy: &[],
        },
    },
    Spec {
        key: keys::COLOR_SOURCE,
        kind: Kind::Choice {
            values: &["cover", "custom"],
            default: "cover",
            legacy: &[("brand", "custom")],
        },
    },
    Spec {
        // The old brand colour, so a colour source stored as "brand" reads
        // the same through "custom".
        key: keys::COLOR_SEED,
        kind: Kind::Seed { default: "#1e50a2" },
    },
    Spec {
        key: keys::REDUCE_MOTION,
        kind: Kind::Bool { default: false },
    },
    Spec {
        key: keys::LANGUAGE,
        kind: Kind::Choice {
            // Qt locale names, as the window names its translation files; the window's
            // own list (`client/src/main.rs`, `LANGUAGES`) must hold the same codes.
            values: &[
                "system", "en", "ru", "zh_CN", "es", "pt_BR", "de", "fr", "ja", "ko",
            ],
            default: "system",
            legacy: &[],
        },
    },
    Spec {
        key: keys::SHOW_NOT_INSTALLED,
        kind: Kind::Bool { default: true },
    },
    Spec {
        key: keys::HIDDEN_ACCOUNTS,
        kind: Kind::AccountKeys,
    },
    Spec {
        key: keys::TRAILERS_PLAY,
        kind: Kind::Bool { default: true },
    },
    Spec {
        key: keys::TRAILERS_SOUND,
        kind: Kind::Bool { default: false },
    },
    Spec {
        key: keys::TRAILERS_VOLUME,
        kind: Kind::Percent { default: 100 },
    },
    Spec {
        key: keys::TRAILERS_MUTED,
        kind: Kind::Bool { default: false },
    },
    Spec {
        key: keys::TRAILERS_DOWNLOAD,
        kind: Kind::Bool { default: true },
    },
    Spec {
        key: keys::TRAILERS_QUALITY,
        kind: Kind::Choice {
            values: &["480", "720", "1080"],
            default: "720",
            legacy: &[],
        },
    },
    Spec {
        key: keys::PLAY_QUIET_STEAM,
        kind: Kind::Bool { default: true },
    },
    Spec {
        key: keys::INSTALLS_DOWNLOAD,
        kind: Kind::Bool { default: true },
    },
];

/// The spec of `key`, `None` for a key that does not exist.
pub fn spec(key: &str) -> Option<&'static Spec> {
    SETTINGS.iter().find(|s| s.key == key)
}

/// The spec of `key`, or `settings.unknown_key` (with the key only when it
/// looks like one, so raw input is never echoed).
pub fn known(key: &str) -> Result<&'static Spec, RpcError> {
    spec(key).ok_or_else(|| {
        let err = RpcError::new(codes::UNKNOWN_SETTING);
        if looks_like_method_name(key) {
            err.with("key", key)
        } else {
            err
        }
    })
}

/// `value` in its canonical form when it fits `key`; `settings.unknown_key`
/// or `settings.invalid_value` (with the key) otherwise.
pub fn check(key: &str, value: &Value) -> Result<Value, RpcError> {
    let spec = known(key)?;
    spec.canonical(value)
        .ok_or_else(|| RpcError::new(codes::INVALID_SETTING).with("key", spec.key))
}

impl Spec {
    /// The default value.
    pub fn default_value(&self) -> Value {
        match self.kind {
            Kind::Bool { default } => Value::Bool(default),
            Kind::Choice { default, .. } => Value::String(default.to_owned()),
            Kind::Seed { default } => Value::String(default.to_owned()),
            Kind::Percent { default } => Value::from(default),
            Kind::AccountKeys => Value::Array(Vec::new()),
        }
    }

    /// `value` in its canonical form, `None` when it does not fit.
    pub fn canonical(&self, value: &Value) -> Option<Value> {
        match (self.kind, value) {
            (Kind::Bool { .. }, Value::Bool(b)) => Some(Value::Bool(*b)),
            (Kind::Choice { values, .. }, Value::String(s)) if values.contains(&s.as_str()) => {
                Some(Value::String(s.clone()))
            }
            (Kind::Seed { .. }, Value::String(s)) => {
                // `#` and six hex digits, nothing else; lowercase, so one
                // colour has one form.
                let hex = s.strip_prefix('#')?;
                if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return None;
                }
                Some(Value::String(format!("#{}", hex.to_ascii_lowercase())))
            }
            // A whole number (`50`, also written `50.0`), nothing else.
            (Kind::Percent { .. }, Value::Number(n)) => {
                let f = n.as_f64()?;
                (f.fract() == 0.0 && (0.0..=100.0).contains(&f)).then(|| Value::from(f as u8))
            }
            (Kind::AccountKeys, Value::Array(items)) if items.len() <= MAX_ACCOUNT_KEYS => {
                let mut keys = items
                    .iter()
                    .map(|v| v.as_str().filter(|s| is_account_key(s)).map(str::to_owned))
                    .collect::<Option<Vec<String>>>()?;
                keys.sort_unstable();
                keys.dedup();
                Some(Value::Array(keys.into_iter().map(Value::String).collect()))
            }
            _ => None,
        }
    }

    /// What a stored value reads as: itself when it still fits, else the
    /// default (also for nothing stored). A value an older version stored
    /// under a name the key no longer has is read as the name it became.
    pub fn read(&self, stored: Option<&Value>) -> Value {
        stored
            .map(|v| match self.kind {
                Kind::Choice { legacy, .. } => match v
                    .as_str()
                    .and_then(|s| legacy.iter().find(|(from, _)| *from == s))
                {
                    Some((_, to)) => Value::String((*to).to_owned()),
                    None => v.clone(),
                },
                _ => v.clone(),
            })
            .and_then(|v| self.canonical(&v))
            .unwrap_or_else(|| self.default_value())
    }
}

/// The shape of a store account key: `<provider>-<10 hex digits>`, the
/// provider `a-z`, `0-9` and `_`, 1 to 32 characters.
pub fn is_account_key(key: &str) -> bool {
    let Some((provider, hash)) = key.rsplit_once('-') else {
        return false;
    };
    (1..=32).contains(&provider.len())
        && provider
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        && hash.len() == 10
        && hash
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn every_key_is_unique_and_its_default_fits() {
        for (i, s) in SETTINGS.iter().enumerate() {
            assert!(
                SETTINGS[i + 1..].iter().all(|o| o.key != s.key),
                "{}",
                s.key
            );
            assert!(looks_like_method_name(s.key), "{}", s.key);
            assert_eq!(
                s.canonical(&s.default_value()),
                Some(s.default_value()),
                "{}",
                s.key
            );
            if let Kind::Choice {
                values, default, ..
            } = s.kind
            {
                assert!(values.contains(&default), "{}", s.key);
            }
        }
    }

    #[test]
    fn the_trailer_quality_takes_three_values_and_agrees_with_the_param() {
        use crate::methods::library::TrailerQuality;
        let Kind::Choice {
            values, default, ..
        } = spec(keys::TRAILERS_QUALITY).unwrap().kind
        else {
            panic!("a choice");
        };
        assert_eq!(values, TrailerQuality::TAGS);
        assert_eq!(default, TrailerQuality::DEFAULT.tag());
        for ok in ["480", "720", "1080"] {
            assert_eq!(check("trailers.quality", &json!(ok)).unwrap(), json!(ok));
        }
        for bad in [
            json!("4k"),
            json!("1440"),
            json!(720),
            json!(true),
            json!(""),
        ] {
            let err = check("trailers.quality", &bad).unwrap_err();
            assert_eq!(err.kind, "settings.invalid_value", "{bad}");
        }
        // A broken stored value reads as the default.
        let spec = spec(keys::TRAILERS_QUALITY).unwrap();
        assert_eq!(spec.read(Some(&json!("2160"))), json!("720"));
        assert_eq!(spec.read(None), json!("720"));
    }

    #[test]
    fn the_trailer_volume_is_a_whole_percent() {
        for (ok, stored) in [
            (json!(0), json!(0)),
            (json!(35), json!(35)),
            (json!(100), json!(100)),
            (json!(60.0), json!(60)),
        ] {
            assert_eq!(check("trailers.volume", &ok).unwrap(), stored, "{ok}");
        }
        for bad in [
            json!(-1),
            json!(101),
            json!(33.5),
            json!("50"),
            json!(true),
            json!(null),
            json!(1e300),
        ] {
            let err = check("trailers.volume", &bad).unwrap_err();
            assert_eq!(err.kind, "settings.invalid_value", "{bad}");
        }
        let spec = spec(keys::TRAILERS_VOLUME).unwrap();
        assert_eq!(spec.read(None), json!(100));
        assert_eq!(spec.read(Some(&json!(250))), json!(100));
        assert_eq!(check("trailers.muted", &json!(true)).unwrap(), json!(true));
        assert!(check("trailers.muted", &json!(1)).is_err());
    }

    #[test]
    fn values_must_fit_their_key() {
        assert_eq!(check("ui.theme", &json!("dark")).unwrap(), json!("dark"));
        assert_eq!(
            check("trailers.download", &json!(false)).unwrap(),
            json!(false)
        );
        assert_eq!(
            check("play.quiet_steam", &json!(false)).unwrap(),
            json!(false)
        );
        assert!(check("play.quiet_steam", &json!("yes")).is_err());
        // Every language of the window's first wave is a value; the codes are Qt locale names.
        for lang in ["en", "ru", "zh_CN", "es", "pt_BR", "de", "fr", "ja", "ko"] {
            assert_eq!(check("ui.language", &json!(lang)).unwrap(), json!(lang));
        }
        for (key, bad) in [
            ("ui.theme", json!("purple")),
            ("ui.theme", json!(true)),
            ("ui.reduce_motion", json!("yes")),
            ("ui.reduce_motion", json!(1)),
            ("ui.language", json!("RU")),
            ("ui.language", json!("pseudo")),
            ("ui.language", json!("zh-CN")),
            // The colour source's own old name: kept in the database by an
            // older version, but no longer one to store.
            ("ui.color_source", json!("brand")),
            ("ui.color_seed", json!("blue")),
            ("ui.color_seed", json!("1e50a2")),
            ("ui.color_seed", json!("#1e50a")),
            ("ui.color_seed", json!("#1e50a2f")),
            ("ui.color_seed", json!("#801e50a2")),
            ("library.hidden_accounts", json!("steam-0123456789")),
            ("library.hidden_accounts", json!(["steam-012345678"])),
            ("library.hidden_accounts", json!(["Steam-0123456789"])),
            ("library.hidden_accounts", json!(["steam-012345678A"])),
            ("library.hidden_accounts", json!([1])),
        ] {
            let err = check(key, &bad).unwrap_err();
            assert_eq!(err.kind, "settings.invalid_value", "{key} {bad}");
            assert_eq!(err.params["key"], key);
        }
        let too_many: Vec<String> = (0..=MAX_ACCOUNT_KEYS)
            .map(|i| format!("steam-{i:010x}"))
            .collect();
        assert!(check("library.hidden_accounts", &json!(too_many)).is_err());
    }

    #[test]
    fn account_lists_are_sorted_without_repeats() {
        let v = check(
            "library.hidden_accounts",
            &json!(["steam-ffffffffff", "steam-0123456789", "steam-ffffffffff"]),
        )
        .unwrap();
        assert_eq!(v, json!(["steam-0123456789", "steam-ffffffffff"]));
    }

    #[test]
    fn unknown_keys_are_refused_and_odd_ones_not_echoed() {
        let err = check("ui.wallpaper", &json!(true)).unwrap_err();
        assert_eq!(err.kind, "settings.unknown_key");
        assert_eq!(err.params["key"], "ui.wallpaper");
        let odd = ["C:", "\\", "x"].concat();
        assert!(check(&odd, &json!(true)).unwrap_err().params.is_empty());
    }

    #[test]
    fn a_stored_value_that_no_longer_fits_reads_as_the_default() {
        let theme = spec("ui.theme").unwrap();
        assert_eq!(theme.read(None), json!("system"));
        assert_eq!(theme.read(Some(&json!("light"))), json!("light"));
        assert_eq!(theme.read(Some(&json!("sepia"))), json!("system"));
        assert_eq!(theme.read(Some(&json!(null))), json!("system"));
    }

    /// The migration: a colour source stored as "brand" (before the launcher
    /// stopped having a brand colour of its own) reads as "custom" with the
    /// old brand seed, so nobody's window changes colour.
    #[test]
    fn a_stored_brand_reads_as_custom_with_the_brand_seed() {
        let source = spec(keys::COLOR_SOURCE).unwrap();
        assert_eq!(source.read(Some(&json!("brand"))), json!("custom"));
        assert_eq!(source.read(Some(&json!("cover"))), json!("cover"));
        assert_eq!(source.read(Some(&json!("custom"))), json!("custom"));
        // A name nothing ever stored is still just broken.
        assert_eq!(source.read(Some(&json!("plaid"))), json!("cover"));
        // The seed's default is the old brand colour, so the read "custom"
        // wears the colours the window had.
        let seed = spec(keys::COLOR_SEED).unwrap();
        assert_eq!(seed.read(None), json!("#1e50a2"));
        // Writing the old name is refused: only reads migrate.
        assert!(check(keys::COLOR_SOURCE, &json!("brand")).is_err());
        assert_eq!(
            check(keys::COLOR_SOURCE, &json!("custom")).unwrap(),
            json!("custom")
        );
    }

    #[test]
    fn seeds_are_stored_in_one_form() {
        assert_eq!(
            check(keys::COLOR_SEED, &json!("#1e50a2")).unwrap(),
            json!("#1e50a2")
        );
        assert_eq!(
            check(keys::COLOR_SEED, &json!("#7A2FA0")).unwrap(),
            json!("#7a2fa0")
        );
        let seed = spec(keys::COLOR_SEED).unwrap();
        assert_eq!(seed.read(Some(&json!("#7A2FA0"))), json!("#7a2fa0"));
        assert_eq!(seed.read(Some(&json!("#nope"))), json!("#1e50a2"));
    }

    #[test]
    fn get_params_default_to_every_key() {
        let p: SettingsGetParams = serde_json::from_value(json!({})).unwrap();
        assert!(p.keys.is_empty());
        assert_eq!(serde_json::to_value(&p).unwrap(), json!({}));
    }
}
