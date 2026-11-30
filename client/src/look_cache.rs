//! The window's own copy of how it looked last time: the theme, the colour
//! source and its seed, less motion and the language. The daemon owns these
//! settings (`settings.get`); its answer comes a moment after the window
//! opens (or seconds later, when the daemon has to start), so without a copy
//! the first frames would show the defaults and then change. The window
//! reads the copy before its first frame (the language even before QML
//! loads), and writes it whenever these values change. The daemon's values
//! still win once they arrive.
//!
//! Where: `window-look.json` in the Asobia data folder (`ASOBIA_DATA_DIR`), with the real
//! daemon only; `ASOBIA_LOOK_CACHE=<file>` names another file (tests). With the fake daemon
//! (smoke test, development) there is no copy unless that variable is set, so tests never
//! touch the real data folder. The file holds only these keys, each read through its own
//! rule in the protocol's allowlist (so a value an older window kept under an old name, like
//! the colour source "brand", reads as the one it reads as now); anything else in it is
//! ignored.

use std::path::PathBuf;

use asobia_rpc::methods::settings::{self, keys};
use serde_json::{Map, Value};

/// The keys kept.
pub const KEYS: [&str; 5] = [
    keys::THEME,
    keys::COLOR_SOURCE,
    keys::COLOR_SEED,
    keys::REDUCE_MOTION,
    keys::LANGUAGE,
];

const FILE_NAME: &str = "window-look.json";
const MAX_BYTES: u64 = 4096;

fn path() -> Option<PathBuf> {
    if let Some(file) = std::env::var_os("ASOBIA_LOOK_CACHE").filter(|f| !f.is_empty()) {
        return Some(PathBuf::from(file)).filter(|p| p.is_absolute());
    }
    if crate::daemon_link::uses_fake_daemon() {
        return None;
    }
    crate::daemon_link::data_dir().map(|dir| dir.join(FILE_NAME))
}

/// The kept values that still fit their keys (an empty object for none).
pub fn read() -> Value {
    Value::Object(path().map(|p| read_from(&p)).unwrap_or_default())
}

fn read_from(path: &std::path::Path) -> Map<String, Value> {
    let Ok(file) = std::fs::File::open(path) else {
        return Map::new();
    };
    let mut bytes = Vec::new();
    if std::io::Read::read_to_end(&mut std::io::Read::take(file, MAX_BYTES + 1), &mut bytes)
        .is_err()
        || bytes.len() as u64 > MAX_BYTES
    {
        return Map::new();
    }
    let Ok(Value::Object(stored)) = serde_json::from_slice::<Value>(&bytes) else {
        return Map::new();
    };
    KEYS.iter()
        .filter_map(|key| {
            let spec = settings::spec(key)?;
            let stored = stored.get(*key)?;
            // Read through the key's own rule: a value that no longer fits
            // (or was kept under an old name by an older window) comes back
            // as the value it reads as now.
            Some(((*key).to_owned(), spec.read(Some(stored))))
        })
        .collect()
}

/// Keeps the values of `look` that are among [`KEYS`] and fit them. Failing to write is
/// only logged: the next start shows the defaults for a moment.
pub fn write(look: &Map<String, Value>) {
    if let Some(path) = path() {
        write_to(&path, look);
    }
}

fn write_to(path: &std::path::Path, look: &Map<String, Value>) {
    let kept: Map<String, Value> = KEYS
        .iter()
        .filter_map(|key| {
            let value = settings::check(key, look.get(*key)?).ok()?;
            Some(((*key).to_owned(), value))
        })
        .collect();
    if kept.is_empty() || read_from(path) == kept {
        return;
    }
    let text = Value::Object(kept).to_string();
    let draft = path.with_extension("json.draft");
    let written = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&draft, text.as_bytes()))
        .and_then(|()| std::fs::rename(&draft, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&draft);
        crate::log("look: the window's copy of its appearance could not be written");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn keeps_only_the_look_keys_and_reads_values_their_keys_rule() {
        let dir = std::env::temp_dir().join(format!("asobia-look-test-{}", std::process::id()));
        let file = dir.join(FILE_NAME);
        let look = json!({
            "ui.theme": "light",
            "ui.language": "ru",
            "ui.reduce_motion": "yes",
            "trailers.download": false,
            "ui.color_source": "custom",
            "ui.color_seed": "#7A2FA0"
        });
        let Value::Object(look) = look else {
            panic!("an object")
        };
        write_to(&file, &look);
        let back = read_from(&file);
        assert_eq!(
            Value::Object(back),
            json!({"ui.theme": "light", "ui.language": "ru", "ui.color_source": "custom",
                  "ui.color_seed": "#7a2fa0"})
        );
        // A look kept by an older window: the colour source's old name reads
        // as the one it became, with the seed's default (the old brand one).
        std::fs::write(
            &file,
            br#"{"ui.theme": "light", "ui.color_source": "brand"}"#,
        )
        .unwrap();
        assert_eq!(
            Value::Object(read_from(&file)),
            json!({"ui.theme": "light", "ui.color_source": "custom"})
        );
        // A file changed by hand: what does not fit a key reads as its default.
        std::fs::write(
            &file,
            br#"{"ui.theme": "<b>x</b>", "ui.language": "en", "ui.color_seed": "blue"}"#,
        )
        .unwrap();
        assert_eq!(
            Value::Object(read_from(&file)),
            json!({"ui.theme": "system", "ui.language": "en", "ui.color_seed": "#1e50a2"})
        );
        std::fs::write(&file, vec![b' '; 5000]).unwrap();
        assert!(read_from(&file).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
