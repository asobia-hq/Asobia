//! `library.inspect` and `library.add` (protocol 1.5, feature `add_games`):
//! the user's own games, dropped on the window or picked with its + button.
//!
//! The window first asks what a file is (`library.inspect`): a program
//! (`.exe`, or a shortcut `.lnk` to one) gets a suggested title and its
//! icon; a Steam link (`.url` with `steam://rungameid/<id>`, or a shortcut
//! that starts Steam with a game) says it is a Steam game and whether the
//! library has it; anything else is refused with a reason
//! (`add.unsupported_file`, ...). Then, with the title the user kept or
//! typed, `library.add` adds the program to the games file of the data
//! folder (the same file the command line keeps) and answers the game as
//! the library lists it.
//!
//! The window sends the path the user gave; the daemon reads the file (a
//! shortcut's target too) under its host's rules: local drives only, no
//! link or junction on the way, nothing started. Answers carry no path but
//! the icon's, a picture in the daemon's data folder under the rules of
//! covers.

use serde::{Deserialize, Serialize};

use super::GameId;
use super::library::GameSummary;
use crate::method::Method;

/// What a dropped or picked file is.
pub struct LibraryInspect;

impl Method for LibraryInspect {
    const NAME: &'static str = "library.inspect";
    type Params = InspectParams;
    type Result = InspectResult;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InspectParams {
    /// The file as the user gave it: an absolute local path. The daemon
    /// never logs or echoes it.
    pub path: String,
}

/// What [`LibraryInspect`] found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InspectResult {
    pub kind: FileKind,
    /// [`FileKind::Program`]: the title to suggest (the program's product
    /// name, else its folder's name). Plain text, never empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// [`FileKind::Program`]: the program's own file name (`Game.exe`),
    /// without its folder, to show what will start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_name: Option<String>,
    /// [`FileKind::Program`]: the file given was a shortcut to it (its
    /// arguments come along).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub from_shortcut: bool,
    /// [`FileKind::Program`]: the program's icon, the absolute local path of
    /// a PNG in the daemon's data folder (the rules of covers).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// [`FileKind::Program`]: the icon's main colour, `#rrggbb`: the game's
    /// colour once added.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed_color: Option<String>,
    /// [`FileKind::Steam`]: the Steam app.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steam_app: Option<String>,
    /// The game of the library this already is: the same program added
    /// before, the Steam game of a Steam link, or the Steam game whose
    /// folder holds the program. `None`: not in the library.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_library: Option<GameId>,
}

/// What kind of file [`LibraryInspect`] was given.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileKind {
    /// A program, or a shortcut to one: it can be added.
    Program,
    /// A Steam game: Steam's games come from Steam, not from here.
    Steam,
    #[serde(other)]
    Unknown,
}

/// Adds a program as a game.
pub struct LibraryAdd;

impl Method for LibraryAdd {
    const NAME: &'static str = "library.add";
    type Params = AddParams;
    type Result = AddResult;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddParams {
    /// The file [`LibraryInspect`] was given (a program, or a shortcut to
    /// one); the daemon reads it again.
    pub path: String,
    /// The title to show: plain text, 1 to [`MAX_ADD_TITLE_CHARS`]
    /// characters once trimmed.
    pub title: String,
    /// The arguments to start it with. Missing: the shortcut's, or none. At
    /// most [`MAX_ADD_ARGS`], none with a NUL (no program could get it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<Vec<String>>,
    /// 1.6: the guess of [`LibraryIdentify`] the user said yes to (the window's "Is it
    /// X?"), as it came. The daemon keeps its Steam app and the manifest's name of it, and
    /// takes the game's pictures and save rules from them; `title` stays the title.
    /// Missing: added as it is. Only a person's yes sends it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guess: Option<IdentifyCandidate>,
}

/// The longest title [`LibraryAdd`] takes.
pub const MAX_ADD_TITLE_CHARS: usize = 200;

/// The most arguments [`LibraryAdd`] takes (as many as a shortcut gives).
pub const MAX_ADD_ARGS: usize = 256;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AddResult {
    /// The new game, as `library.list` lists it from now on.
    pub game: GameSummary,
}

/// `library.identify` (1.6, feature `identify`, a prototype): what game a program may be.
/// Params: [`InspectParams`]. Only a guess; nothing is changed.
pub struct LibraryIdentify;

impl Method for LibraryIdentify {
    const NAME: &'static str = "library.identify";
    type Params = InspectParams;
    type Result = IdentifyResult;
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdentifyResult {
    /// Best first; empty when nothing matched (or for a Steam game).
    #[serde(default)]
    pub candidates: Vec<IdentifyCandidate>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdentifyCandidate {
    /// Plain text, as the source names the game.
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steam_app: Option<String>,
    /// `ludusavi_folder`, `ludusavi_name` or `steam_store`.
    pub source: String,
    /// How many save rules the ludusavi manifest has for it here (0: none known).
    #[serde(default)]
    pub save_rules: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_inspection_carries_only_what_its_kind_has() {
        let steam = InspectResult {
            kind: FileKind::Steam,
            title: None,
            file_name: None,
            from_shortcut: false,
            icon: None,
            seed_color: None,
            steam_app: Some("570".into()),
            in_library: Some(GameId("steam-570".into())),
        };
        assert_eq!(
            serde_json::to_value(&steam).unwrap(),
            serde_json::json!({"kind": "steam", "steam_app": "570", "in_library": "steam-570"})
        );
        // A kind from a newer daemon reads as unknown.
        let newer: InspectResult = serde_json::from_str(r#"{"kind": "epic"}"#).unwrap();
        assert_eq!(newer.kind, FileKind::Unknown);
        let params: AddParams =
            serde_json::from_str(r#"{"path": "C:\\g.exe", "title": "G"}"#).unwrap();
        assert_eq!(params.args, None);
    }
}
