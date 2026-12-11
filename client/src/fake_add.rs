//! The fake daemon's `library.inspect` and `library.add` (protocol 1.5): made-up answers by
//! the path's text alone, so the smoke test can walk the window through adding a game without
//! a file on disk. It reads nothing and starts nothing.
//!
//! | Path | Answer |
//! |---|---|
//! | `...\<Folder>\<name>.exe` | a program titled `<Folder>` (the platform's title rules), with the icon `ASOBIA_FAKE_COVERS\starfall-icon.png` when that folder is set |
//! | `...\<name>.lnk` | the same, from a shortcut (to `C:\Games\<name>\<name>.exe`) |
//! | `...\<name>.url` | the Steam game Lantern Tide (`steam-900001`), in the library |
//! | a path with `missing` in it | `add.not_found` |
//! | anything else | `add.unsupported_file` with its extension |
//!
//! `library.identify` (1.6) guesses by the path's text too: `Starfall` gives two guesses
//! (the store's "Starfall: Remastered" first), `Ember Tide` three (the manifest's "Ember
//! Tide", Steam app 900078, first), anything else none.
//!
//! Games added stay for the life of the process (every fake daemon of it lists them), as
//! `local-<title>` games of the provider `manual`. Adding the same path twice is
//! `add.already_added`. A game added with a guess that has a Steam app gets the fake cover
//! `ASOBIA_FAKE_COVERS\orbit.jpg` (as Steam's pictures of that app).

use std::sync::Mutex;

use asobia_platform::game_file::suggest_title;
use asobia_rpc::RpcError;
use asobia_rpc::error::codes;
use asobia_rpc::methods::GameId;
use asobia_rpc::methods::add::{
    AddParams, AddResult, FileKind, IdentifyCandidate, IdentifyResult, InspectParams,
    InspectResult, LibraryAdd, LibraryIdentify, LibraryInspect, MAX_ADD_TITLE_CHARS,
};
use asobia_rpc::methods::library::{GameSummary, PlayState, Protection};
use asobia_rpc::{CallContext, Router};

/// The icon's colour: a warm amber, like the picture `smoke.ps1` draws.
pub const FAKE_ICON_COLOUR: &str = "#e39b2f";

/// The Steam game a fake `.url` names.
const STEAM_GAME: &str = "steam-900001";

/// The games added in this process, with the path each came from.
fn added() -> &'static Mutex<Vec<(String, GameSummary)>> {
    static ADDED: std::sync::OnceLock<Mutex<Vec<(String, GameSummary)>>> =
        std::sync::OnceLock::new();
    ADDED.get_or_init(|| Mutex::new(Vec::new()))
}

/// The made-up library with the games added since: what `library.list` and `game.get` see.
pub fn with_added(base: &[GameSummary]) -> Vec<GameSummary> {
    let mut all = base.to_vec();
    let added = added().lock().unwrap_or_else(|p| p.into_inner());
    all.extend(added.iter().map(|(_, g)| g.clone()));
    all
}

/// How many games were added (the library's version moves with it, so cursors expire).
pub fn added_count() -> u64 {
    added().lock().unwrap_or_else(|p| p.into_inner()).len() as u64
}

/// Registers the three methods.
pub fn methods(router: Router) -> Router {
    router
        .method::<LibraryInspect, _>(|params: InspectParams, _: &CallContext| inspect(&params.path))
        .method::<LibraryAdd, _>(|params: AddParams, _: &CallContext| add(&params))
        .method::<LibraryIdentify, _>(|params: InspectParams, _: &CallContext| {
            identify(&params.path)
        })
}

/// The made-up guesses of a path (see the module docs).
fn identify(path: &str) -> Result<IdentifyResult, RpcError> {
    let found = inspect(path)?;
    let guess = |title: &str, app: Option<&str>, source: &str, rules: u32| IdentifyCandidate {
        title: title.to_owned(),
        steam_app: app.map(str::to_owned),
        source: source.to_owned(),
        save_rules: rules,
    };
    let candidates = if found.kind != FileKind::Program {
        Vec::new()
    } else if path.contains("Starfall") {
        vec![
            guess("Starfall: Remastered", Some("900077"), "steam_store", 0),
            guess("Starfall", None, "ludusavi_name", 2),
        ]
    } else if path.contains("Ember Tide") {
        vec![
            guess("Ember Tide", Some("900078"), "ludusavi_folder", 1),
            guess("Ember Tide: Director's Cut", None, "ludusavi_name", 1),
            guess("Ember", None, "ludusavi_name", 0),
        ]
    } else {
        Vec::new()
    };
    Ok(IdentifyResult { candidates })
}

fn extension(path: &str) -> String {
    crate::add_game::extension(path)
}

fn cover() -> Option<String> {
    let folder = std::env::var_os("ASOBIA_FAKE_COVERS").filter(|f| !f.is_empty())?;
    let path = std::path::Path::new(&folder).join("orbit.jpg");
    Some(path.to_string_lossy().into_owned())
}

fn icon() -> Option<String> {
    let folder = std::env::var_os("ASOBIA_FAKE_COVERS").filter(|f| !f.is_empty())?;
    let path = std::path::Path::new(&folder).join("starfall-icon.png");
    Some(path.to_string_lossy().into_owned())
}

fn inspect(path: &str) -> Result<InspectResult, RpcError> {
    if path.to_lowercase().contains("missing") {
        return Err(RpcError::new(codes::ADD_NOT_FOUND));
    }
    let ext = extension(path);
    let program = |from_shortcut: bool| {
        // A shortcut `<name>.lnk` leads to `C:\Games\<name>\<name>.exe`.
        let exe = match from_shortcut {
            true => {
                let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
                let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
                format!(r"C:\Games\{stem}\{stem}.exe")
            }
            false => path.to_owned(),
        };
        let in_library = added()
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .find(|(p, _)| p == path)
            .map(|(_, g)| g.id.clone());
        InspectResult {
            kind: FileKind::Program,
            title: Some(suggest_title(&exe, None, None)),
            file_name: exe.rsplit(['/', '\\']).next().map(str::to_owned),
            from_shortcut,
            icon: icon(),
            seed_color: icon().map(|_| FAKE_ICON_COLOUR.to_owned()),
            steam_app: None,
            in_library,
        }
    };
    match ext.as_str() {
        "exe" => Ok(program(false)),
        "lnk" => Ok(program(true)),
        "url" => Ok(InspectResult {
            kind: FileKind::Steam,
            title: None,
            file_name: None,
            from_shortcut: false,
            icon: None,
            seed_color: None,
            steam_app: Some("900001".into()),
            in_library: Some(GameId(STEAM_GAME.into())),
        }),
        "" => Err(RpcError::new(codes::ADD_UNSUPPORTED_FILE)),
        _ => Err(RpcError::new(codes::ADD_UNSUPPORTED_FILE).with("ext", ext)),
    }
}

fn add(params: &AddParams) -> Result<AddResult, RpcError> {
    let title = params.title.trim();
    if title.is_empty() || title.chars().count() > MAX_ADD_TITLE_CHARS {
        return Err(RpcError::new(codes::INVALID_PARAMS));
    }
    let found = inspect(&params.path)?;
    if found.kind == FileKind::Steam {
        return Err(RpcError::new(codes::ADD_STEAM_GAME));
    }
    let mut added = added().lock().unwrap_or_else(|p| p.into_inner());
    if let Some((_, game)) = added.iter().find(|(p, _)| *p == params.path) {
        return Err(RpcError::new(codes::ADD_ALREADY_ADDED).with("game", game.id.0.clone()));
    }
    let slug: String = title
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let id = format!("local-{}-{}", slug.trim_matches('-'), added.len() + 1);
    let game = GameSummary {
        id: GameId(id),
        title: title.to_owned(),
        sort_title: title.to_lowercase(),
        provider: "manual".into(),
        provider_name: None,
        installed: true,
        playtime_s: 0,
        last_played: None,
        // Steam's pictures of the app the user said it is.
        cover: params
            .guess
            .as_ref()
            .filter(|g| g.steam_app.is_some())
            .and_then(|_| cover()),
        seed_color: found.seed_color,
        protection: Protection::UnknownPaths,
        trailer: None,
        accounts: Vec::new(),
        icon: found.icon,
        header: None,
        state: PlayState::Idle,
        hidden: false,
        install_block: None,
        installed_by: None,
    };
    added.push((params.path.clone(), game.clone()));
    Ok(AddResult { game })
}

#[cfg(test)]
mod tests {
    use super::*;

    // Only answers that change nothing: the games added are shared by the whole process, and
    // other tests list the fake library.
    #[test]
    fn answers_follow_the_paths_text() {
        let program = inspect(r"C:\Games\Ember Tide\Binaries\Win64\ember.exe").unwrap();
        assert_eq!(program.kind, FileKind::Program);
        assert_eq!(program.title.as_deref(), Some("Ember Tide"));
        assert_eq!(program.file_name.as_deref(), Some("ember.exe"));
        let shortcut = inspect(r"D:\Shortcuts\Moss Garden.lnk").unwrap();
        assert!(shortcut.from_shortcut);
        assert_eq!(shortcut.title.as_deref(), Some("Moss Garden"));
        let steam = inspect(r"D:\Shortcuts\Lantern Tide.url").unwrap();
        assert_eq!(steam.in_library, Some(GameId(STEAM_GAME.into())));
        let kind = |path: &str| inspect(path).unwrap_err();
        assert_eq!(kind(r"C:\missing\x.exe").kind, "add.not_found");
        let zip = kind(r"C:\x.zip");
        assert_eq!(
            (
                zip.kind.as_str(),
                zip.params.get("ext").and_then(|e| e.as_str())
            ),
            ("add.unsupported_file", Some("zip"))
        );
        let add_of = |path: &str, title: &str| {
            add(&AddParams {
                path: path.into(),
                title: title.into(),
                args: None,
                guess: None,
            })
            .unwrap_err()
            .kind
        };
        assert_eq!(add_of(r"C:\Games\G\g.exe", "  "), "rpc.invalid_params");
        assert_eq!(
            add_of(r"C:\Desktop\Lantern Tide.url", "Lantern"),
            "add.steam_game"
        );
    }
}
