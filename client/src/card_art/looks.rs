//! The looks of drawn cards, kept for good: which pattern and palette a game got the first
//! time, and what the comparison of its cover said (`portrait.rs`).
//!
//! Where: `card-looks.json` in the Asobia data folder, with the real daemon only;
//! `ASOBIA_CARD_LOOKS=<file>` names another file (tests). Its own small file and not the
//! daemon's database: that one may be deleted and built again, and a look must outlive it.
//!
//! Two windows may be open, each with its own copy in memory: the file is read again before
//! looks are picked and before it is written, and a look in it always wins.
//!
//! A damaged file is put aside (`card-looks.json.damaged`) and a new one started. A file that
//! cannot be read now or is from a newer window is left alone: the looks of that run are then
//! not kept. A single entry this window does not know (a newer one's pattern) stays as it is.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use super::{Palette, Pattern, portrait};

const FILE_NAME: &str = "card-looks.json";
const VERSION: u64 = 1;
/// Room for tens of thousands of games.
const MAX_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Look {
    pub pattern: Pattern,
    pub palette: Palette,
    /// What the details inside the pattern are rolled from (which things, which shapes).
    pub dice: u32,
}

/// Where the looks are kept, `None` for nowhere.
pub fn file() -> Option<PathBuf> {
    if let Some(file) = std::env::var_os("ASOBIA_CARD_LOOKS").filter(|f| !f.is_empty()) {
        return Some(PathBuf::from(file)).filter(|p| p.is_absolute());
    }
    if crate::daemon_link::uses_fake_daemon() {
        return None;
    }
    crate::daemon_link::data_dir().map(|dir| dir.join(FILE_NAME))
}

/// What the comparison of a game's cover said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    /// The two pictures as they were then (`portrait::stamp`).
    pub cover: String,
    pub wide: String,
    pub made_up: bool,
}

/// The looks and verdicts known, and the file they are in.
#[derive(Debug, Default)]
pub struct Looks {
    file: Option<PathBuf>,
    /// By game id, as the file has them: `{"pattern": "p2", "palette": "orange", "dice": 7}`.
    games: BTreeMap<String, Value>,
    /// By game id.
    covers: BTreeMap<String, Verdict>,
    changed: bool,
}

impl Looks {
    pub fn open(file: Option<PathBuf>) -> Self {
        Self {
            file,
            ..Self::default()
        }
    }

    /// Takes in what the file has now, another window's looks too. Says whether the file may
    /// be written.
    pub fn read_again(&mut self) -> bool {
        let Some(path) = self.file.as_deref() else {
            return false;
        };
        match read(path) {
            Ok((games, covers)) => {
                self.games.extend(games);
                for (id, verdict) in covers {
                    self.covers.entry(id).or_insert(verdict);
                }
                true
            }
            Err(why) => {
                crate::log(&format!("cards: the kept looks cannot be read ({why})"));
                why == DAMAGED && std::fs::rename(path, path.with_extension("json.damaged")).is_ok()
            }
        }
    }

    /// The look a game got, if it has one this window knows.
    pub fn of(&self, id: &str) -> Option<Look> {
        let entry = self.games.get(id)?;
        let code = |key: &str| entry.get(key).and_then(Value::as_str);
        Some(Look {
            pattern: Pattern::by_code(code("pattern")?)?,
            palette: Palette::by_code(code("palette")?)?,
            dice: u32::try_from(entry.get("dice")?.as_u64()?).ok()?,
        })
    }

    /// Keeps the first look of a game. A game that has one, even one this window does not
    /// know, keeps it.
    pub fn keep(&mut self, id: &str, look: Look) {
        if !self.games.contains_key(id) {
            let entry = json!({
                "pattern": look.pattern.code(),
                "palette": look.palette.code(),
                "dice": look.dice,
            });
            self.games.insert(id.to_owned(), entry);
            self.changed = true;
        }
    }

    /// Whether a game's cover was found to be made up, if its pictures are still the same. A
    /// wide picture that is gone changes nothing about the cover.
    pub fn is_made_up(&self, id: &str, cover: &str, wide: Option<&str>) -> Option<bool> {
        let known = self.covers.get(id)?;
        (known.cover == cover && wide.is_none_or(|wide| known.wide == wide))
            .then_some(known.made_up)
    }

    pub fn judge(&mut self, id: &str, verdict: Verdict) {
        self.covers.insert(id.to_owned(), verdict);
        self.changed = true;
    }

    /// Writes the file when something changed, through a draft: a crash leaves the old one.
    /// A failed write is tried again with the next listing.
    pub fn save(&mut self) {
        if !self.changed || !self.read_again() {
            return;
        }
        let Some(path) = self.file.as_deref() else {
            return;
        };
        let covers: Map<String, Value> = self
            .covers
            .iter()
            .map(|(id, v)| {
                let entry = json!({
                    "method": portrait::METHOD,
                    "cover": v.cover,
                    "wide": v.wide,
                    "made_up": v.made_up,
                });
                (id.clone(), entry)
            })
            .collect();
        let text = json!({"version": VERSION, "games": self.games, "covers": covers}).to_string();
        // Each window its own draft.
        let draft = path.with_extension(format!("json.draft-{}", std::process::id()));
        let written = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| write_synced(&draft, text.as_bytes()))
            .and_then(|()| std::fs::rename(&draft, path));
        match written {
            Ok(()) => self.changed = false,
            Err(_) => {
                let _ = std::fs::remove_file(&draft);
                crate::log("cards: the looks could not be kept");
            }
        }
    }
}

fn write_synced(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut file = std::fs::File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

type Kept = (BTreeMap<String, Value>, BTreeMap<String, Verdict>);

const DAMAGED: &str = "damaged";

/// The file's contents; nothing when there is no file yet.
fn read(path: &Path) -> Result<Kept, &'static str> {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Kept::default()),
        Err(_) => return Err("unreadable"),
    };
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut std::io::Read::take(file, MAX_BYTES + 1), &mut bytes)
        .map_err(|_| "unreadable")?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("too_large");
    }
    let Ok(Value::Object(mut all)) = serde_json::from_slice::<Value>(&bytes) else {
        return Err(DAMAGED);
    };
    if all.get("version").and_then(Value::as_u64) != Some(VERSION) {
        return Err("version");
    }
    let mut part = |key: &str| match all.remove(key) {
        Some(Value::Object(map)) => Ok(map),
        None => Ok(Map::new()),
        Some(_) => Err(DAMAGED),
    };
    let games = part("games")?.into_iter().collect();
    let covers = part("covers")?
        .into_iter()
        .filter_map(|(id, v)| {
            let text = |key: &str| Some(v.get(key)?.as_str()?.to_owned());
            // Compared another way: compared again.
            if v.get("method")?.as_u64()? != portrait::METHOD {
                return None;
            }
            let verdict = Verdict {
                cover: text("cover")?,
                wide: text("wide")?,
                made_up: v.get("made_up")?.as_bool()?,
            };
            Some((id, verdict))
        })
        .collect();
    Ok((games, covers))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        std::env::temp_dir()
            .join(format!("asobia-looks-{}-{name}", std::process::id()))
            .join(FILE_NAME)
    }

    fn clean(file: &Path) {
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
    }

    const LOOK: Look = Look {
        pattern: Pattern::Floppies,
        palette: Palette::Pink,
        dice: 7,
    };

    const OTHER: Look = Look {
        pattern: Pattern::Hills,
        palette: Palette::Red,
        dice: 8,
    };

    /// A window that has just started.
    fn window(file: &Path) -> Looks {
        let mut looks = Looks::open(Some(file.to_owned()));
        looks.read_again();
        looks
    }

    #[test]
    fn a_look_is_kept_for_good() {
        let file = temp("kept");
        let mut looks = window(&file);
        assert_eq!(looks.of("a"), None);
        looks.keep("a", LOOK);
        looks.save();
        let mut again = window(&file);
        assert_eq!(again.of("a"), Some(LOOK));
        // A second choice changes nothing.
        again.keep("a", OTHER);
        again.save();
        assert_eq!(window(&file).of("a"), Some(LOOK));
        clean(&file);
    }

    #[test]
    fn a_verdict_holds_while_the_pictures_do() {
        let file = temp("verdict");
        let mut looks = window(&file);
        let verdict = Verdict {
            cover: "1".into(),
            wide: "2".into(),
            made_up: true,
        };
        looks.judge("a", verdict);
        looks.save();
        let looks = window(&file);
        assert_eq!(looks.is_made_up("a", "1", Some("2")), Some(true));
        assert_eq!(looks.is_made_up("a", "1", None), Some(true));
        assert_eq!(looks.is_made_up("a", "1", Some("3")), None);
        assert_eq!(looks.is_made_up("a", "4", Some("2")), None);
        clean(&file);
    }

    #[test]
    fn two_windows_end_up_with_one_look_each_game() {
        let file = temp("two");
        let (mut one, mut two) = (window(&file), window(&file));
        one.keep("a", LOOK);
        one.save();
        // The other window did not know, picked its own, and added a game too.
        two.keep("a", OTHER);
        two.keep("b", OTHER);
        two.save();
        assert_eq!(two.of("a"), Some(LOOK), "the first one kept wins");
        one.read_again();
        assert_eq!(one.of("b"), Some(OTHER));
        let third = window(&file);
        assert_eq!((third.of("a"), third.of("b")), (Some(LOOK), Some(OTHER)));
        clean(&file);
    }

    #[test]
    fn a_newer_windows_look_stays_in_the_file() {
        let file = temp("newer");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let text =
            r#"{"version":1,"games":{"a":{"pattern":"z9","palette":"red","more":1}},"covers":{}}"#;
        std::fs::write(&file, text).unwrap();
        let mut looks = window(&file);
        assert_eq!(looks.of("a"), None, "unknown here: drawn from the id");
        looks.keep("a", LOOK);
        looks.keep("b", LOOK);
        looks.save();
        let back: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(back["games"]["a"]["pattern"], "z9");
        assert_eq!(back["games"]["a"]["more"], 1);
        assert_eq!(back["games"]["b"]["pattern"], "r4");
        clean(&file);
    }

    #[test]
    fn a_newer_windows_file_is_never_written_over() {
        let file = temp("version");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let text = r#"{"version":2,"games":{}}"#;
        std::fs::write(&file, text).unwrap();
        let mut looks = window(&file);
        looks.keep("a", LOOK);
        looks.save();
        assert_eq!(looks.of("a"), Some(LOOK), "still one look within the run");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
        clean(&file);
    }

    #[test]
    fn a_damaged_file_is_put_aside_and_looks_are_kept_again() {
        let file = temp("damaged");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        for text in ["{", "[]", "", r#"{"version":1,"games":5}"#] {
            std::fs::write(&file, text).unwrap();
            let mut looks = window(&file);
            looks.keep("a", LOOK);
            looks.save();
            let aside = std::fs::read_to_string(file.with_extension("json.damaged")).unwrap();
            assert_eq!(aside, text);
            assert_eq!(window(&file).of("a"), Some(LOOK));
        }
        clean(&file);
    }

    #[test]
    fn without_a_file_looks_last_for_the_run() {
        let mut looks = Looks::open(None);
        looks.keep("a", LOOK);
        looks.save();
        assert_eq!(looks.of("a"), Some(LOOK));
    }
}
