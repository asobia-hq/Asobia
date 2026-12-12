//! What the window already did with the jobs that ended (install UI plan, 3.6): which ends
//! were seen, which were taken off the pane (Dismiss, Clear finished), and which it already
//! knew of. The daemon lists the jobs of its run (the last few that ended too) and goes on
//! while the window is closed to the tray or unloaded for a game; without this copy a window
//! that starts again would tell every end it lists as new ("While you were away"), and a
//! failure that was dismissed would come back with its fix.
//!
//! Where: `window-jobs.json` in the Asobia data folder (`ASOBIA_DATA_DIR`), with the real
//! daemon only; `ASOBIA_JOBS_CACHE=<file>` names another file (tests). With the fake daemon
//! there is no copy unless that variable is set, so tests never touch the real data folder.
//! Job ids are the daemon's (UUIDs, never reused); a job the daemon no longer lists simply
//! never matches again, and each list keeps only its newest [`MAX_IDS`] ids.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

const FILE_NAME: &str = "window-jobs.json";
const MAX_BYTES: u64 = 32 * 1024;
/// The most ids each list keeps (the daemon lists its active jobs and the last 8 that ended).
pub const MAX_IDS: usize = 64;
/// The longest job id kept (the protocol's ids are shorter).
const MAX_ID_LEN: usize = 128;

fn path() -> Option<PathBuf> {
    if let Some(file) = std::env::var_os("ASOBIA_JOBS_CACHE").filter(|f| !f.is_empty()) {
        return Some(PathBuf::from(file)).filter(|p| p.is_absolute());
    }
    if crate::daemon_link::uses_fake_daemon() {
        return None;
    }
    crate::daemon_link::data_dir().map(|dir| dir.join(FILE_NAME))
}

/// The kept state as JSON: `{unseen: {id: "done"|"failed"}, cleared: [id], known: [id]}`,
/// each cleaned; empty lists when there is none.
pub fn read() -> Value {
    clean(&path().map(|p| read_from(&p)).unwrap_or(Value::Null))
}

fn read_from(path: &Path) -> Value {
    let Ok(file) = std::fs::File::open(path) else {
        return Value::Null;
    };
    let mut bytes = Vec::new();
    if std::io::Read::read_to_end(&mut std::io::Read::take(file, MAX_BYTES + 1), &mut bytes)
        .is_err()
        || bytes.len() as u64 > MAX_BYTES
    {
        return Value::Null;
    }
    serde_json::from_slice(&bytes).unwrap_or(Value::Null)
}

fn fits(id: &str) -> bool {
    !id.is_empty() && id.len() <= MAX_ID_LEN && !id.chars().any(char::is_control)
}

/// A list of ids: strings that fit, once each, the newest (last) [`MAX_IDS`].
fn ids(value: Option<&Value>) -> Vec<Value> {
    let mut out: Vec<String> = Vec::new();
    for id in value.and_then(Value::as_array).into_iter().flatten() {
        if let Some(id) = id.as_str().filter(|id| fits(id)) {
            out.retain(|kept| kept != id);
            out.push(id.to_owned());
        }
    }
    let skip = out.len().saturating_sub(MAX_IDS);
    out.into_iter().skip(skip).map(Value::String).collect()
}

/// Only what fits the shape above; anything else in the file (or the window's call) is
/// left out.
fn clean(value: &Value) -> Value {
    let mut unseen = Map::new();
    if let Some(map) = value.get("unseen").and_then(Value::as_object) {
        for (id, state) in map.iter() {
            if unseen.len() >= MAX_IDS {
                break;
            }
            if let Some(state) = state.as_str().filter(|s| *s == "done" || *s == "failed")
                && fits(id)
            {
                unseen.insert(id.clone(), Value::String(state.to_owned()));
            }
        }
    }
    json!({
        "unseen": unseen,
        "cleared": ids(value.get("cleared")),
        "known": ids(value.get("known")),
    })
}

/// Keeps the state the window gives (JSON of the shape of [`read`]). Failing to write is
/// only logged: the next start may tell an end again.
pub fn write(state: &Value) {
    if let Some(path) = path() {
        write_to(&path, state);
    }
}

fn write_to(path: &Path, state: &Value) {
    let kept = clean(state);
    if clean(&read_from(path)) == kept {
        return;
    }
    let draft = path.with_extension("json.draft");
    let written = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&draft, kept.to_string().as_bytes()))
        .and_then(|()| std::fs::rename(&draft, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&draft);
        crate::log("jobs: the window's copy of the seen downloads could not be written");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_shape_and_drops_what_does_not_fit() {
        let dir = std::env::temp_dir().join(format!("asobia-jobs-test-{}", std::process::id()));
        let file = dir.join(FILE_NAME);
        write_to(
            &file,
            &json!({
                "unseen": {"a": "done", "b": "failed", "c": "running", "": "done"},
                "cleared": ["b", 7, "b", "x\ny"],
                "known": ["a", "b"],
                "other": true
            }),
        );
        assert_eq!(
            clean(&read_from(&file)),
            json!({"unseen": {"a": "done", "b": "failed"}, "cleared": ["b"], "known": ["a", "b"]})
        );
        // Only the newest ids of a long list stay.
        let many: Vec<String> = (0..100).map(|i| format!("job-{i}")).collect();
        write_to(&file, &json!({"known": many}));
        let known = clean(&read_from(&file))["known"].clone();
        let known = known.as_array().map(Vec::len);
        assert_eq!(known, Some(MAX_IDS));
        assert_eq!(clean(&read_from(&file))["known"][0], json!("job-36"));
        // A file too large, or not JSON: nothing kept.
        std::fs::write(&file, vec![b' '; 40_000]).unwrap();
        assert_eq!(read_from(&file), Value::Null);
        std::fs::write(&file, b"not json").unwrap();
        assert_eq!(
            clean(&read_from(&file)),
            json!({"unseen": {}, "cleared": [], "known": []})
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
