//! The games the user adds by hand: the games file of the data folder
//! (`games.json`, shared with the command line; its format is
//! `asobia_provider_manual::games_file`), read through the manual provider
//! into the store like Steam's games; and the window's `library.inspect`
//! and `library.add` (protocol 1.5).
//!
//! ```text
//! library.inspect {path} ─> asobia_platform::game_file::inspect
//!     program: title, icon ─> icons/<hash>.png in the data folder
//!     Steam link: its app, and whether the library has it
//! library.add {path, title, guess?} ─> inspect again ─> games.json (one writer at a time)
//!     guess (the user said yes to "Is it X?"): its Steam app and the manifest's name
//!     ─> sync: ManualProvider::scan ─> asobia.db (with those as the game's external ids,
//!        and the pictures Steam's library has for that app) ─> Library::refresh
//! ```
//!
//! The file is read whole and written whole through a draft that gets its
//! name once it is synced, so a crash leaves the old file or the new one.
//! The command line writes it the same way; two writers at once each write
//! a whole file, and the later one wins (`docs/cli.md`).
//!
//! Icons are content-named PNG files (`icons/<hash>.png`): inspecting the
//! same program again writes nothing new (it only sets the file's time to
//! now). An icon no game names any more is removed at the next start once
//! it was last written or shown a day ago (a window may still show a sheet
//! with it meanwhile).
//!
//! No path goes into the log or an error; the paths in the games file are
//! local data.

use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use asobia_api::{
    AccountsReport, AssetKind, CopyRecord, HostApi, HostPath, LaunchPlan, LibraryProvider,
    ProviderDescriptor, ProviderError, ProviderHealth, ProviderId, ScanReport, ScanRequest,
};
use asobia_platform::game_file::{self, GameFile, Program, Refusal};
use asobia_provider_manual::games_file::{
    GAMES_FILE, GameEntry, GamesFile, GamesFileError, ICONS_DIR, LaunchEntry, is_store_key,
};
use asobia_provider_manual::{MANUAL_PROVIDER_ID, ManualProvider};
use asobia_rpc::RpcError;
use asobia_rpc::error::codes;
use asobia_rpc::methods::GameId;
use asobia_rpc::methods::add::{
    AddParams, AddResult, FileKind, InspectResult, MAX_ADD_ARGS, MAX_ADD_TITLE_CHARS,
};
use asobia_saves::GameKey;
use asobia_store::{Game, Store, StoreError};
use jiff::Timestamp;

use crate::library::{Library, SyncSummary};
use crate::log::Log;

/// How old an icon no game names must be before a start removes it.
const ICON_KEEP: Duration = Duration::from_secs(24 * 60 * 60);

/// The games file of one data folder, and the one door that writes it.
pub struct ManualGames {
    data_dir: PathBuf,
    store: Store,
    host: Arc<dyn HostApi>,
    /// One `library.add` at a time: read, change and write the file.
    writing: Mutex<()>,
}

/// Why the games file could not be used. Never holds a path.
#[derive(Debug, thiserror::Error)]
pub enum FileError {
    #[error("{0}")]
    Format(GamesFileError),
    #[error("the games file could not be read or written: {0:?}")]
    Io(io::ErrorKind),
}

/// Why a sync of the games file did not happen.
#[derive(Debug, thiserror::Error)]
pub enum ManualSyncError {
    #[error("{0}")]
    File(FileError),
    #[error("{}", .0.key())]
    Provider(ProviderError),
    #[error("{}", .0.key())]
    Store(StoreError),
}

impl ManualSyncError {
    pub fn key(&self) -> &'static str {
        match self {
            Self::File(FileError::Format(_)) => "manual.games_file_damaged",
            Self::File(FileError::Io(_)) => "manual.games_file_io",
            Self::Provider(e) => e.key(),
            Self::Store(e) => e.key(),
        }
    }
}

impl ManualGames {
    pub fn new(data_dir: &Path, store: Store, host: Arc<dyn HostApi>) -> Self {
        Self {
            data_dir: data_dir.to_owned(),
            store,
            host,
            writing: Mutex::new(()),
        }
    }

    fn icons_dir(&self) -> PathBuf {
        self.data_dir.join(ICONS_DIR)
    }

    /// The games file; none yet is an empty one.
    pub fn load(&self) -> Result<GamesFile, FileError> {
        match fs::read(self.data_dir.join(GAMES_FILE)) {
            Ok(bytes) => GamesFile::from_json(&bytes).map_err(FileError::Format),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(GamesFile::default()),
            Err(e) => Err(FileError::Io(e.kind())),
        }
    }

    fn save(&self, file: &GamesFile) -> Result<(), FileError> {
        replace(&self.data_dir, GAMES_FILE, &file.to_json()).map_err(|e| FileError::Io(e.kind()))
    }

    /// The manual provider of the games `file` has, their icons in the icons folder.
    fn provider_of(&self, file: &GamesFile) -> ManualProvider {
        let icons = self.icons_dir();
        ManualProvider::new(file.manual_games(|name| {
            plain_file_name(name)
                .then(|| icons.join(name).to_str().map(HostPath::new))
                .flatten()
        }))
    }

    /// The manual provider of the games file as it is now (empty when it cannot be read).
    pub fn provider(&self) -> ManualProvider {
        self.load()
            .map(|file| self.provider_of(&file))
            .unwrap_or_default()
    }

    /// Reads the games file through the manual provider into the store
    /// (games, their copies; copies of games no longer in the file are
    /// marked removed), and hands the games' colours to the library.
    /// Read-only towards the games: the provider only looks at the paths.
    pub fn sync(&self, library: &Library) -> Result<SyncSummary, ManualSyncError> {
        // A damaged file keeps what the store has: nothing is removed.
        let file = self.load().map_err(ManualSyncError::File)?;
        let report = self
            .provider_of(&file)
            .scan(self.host.as_ref(), &ScanRequest::default())
            .map_err(ManualSyncError::Provider)?;
        let titles: HashMap<String, String> = file
            .games
            .iter()
            .map(|(key, entry)| (key.clone(), entry.title.clone()))
            .collect();
        // What the user said each game is (the window's "Is it X?"): its external ids.
        let said: HashMap<String, Vec<(&'static str, String)>> = file
            .games
            .iter()
            .map(|(key, entry)| (key.clone(), entry.external_ids()))
            .collect();
        let now = Timestamp::now();
        // Entries under a store's key that say how they start are refused (left out of
        // the manual games, `games_file::STORE_KEY_PREFIXES`): counted as skipped.
        let refused = file
            .games
            .iter()
            .filter(|(key, entry)| is_store_key(key) && entry.launch.is_some())
            .count();
        let mut summary = SyncSummary {
            issues: report.health.issues.len(),
            health: Some(report.health.state),
            skipped: refused,
            ..SyncSummary::default()
        };
        let summary = self
            .store
            .write(move |w| {
                let provider = ProviderId(MANUAL_PROVIDER_ID.to_owned());
                for copy in &report.copies {
                    let Ok(key) = GameKey::new(copy.external_id.0.clone()) else {
                        summary.skipped += 1;
                        continue;
                    };
                    let title = titles
                        .get(key.as_str())
                        .map(|t| t.trim())
                        .filter(|t| !t.is_empty())
                        .map_or_else(|| key.as_str().to_owned(), str::to_owned);
                    let mut game = match w.reader().game(&key)? {
                        Some(mut game) => {
                            if !game.title_by_user {
                                game.title = title;
                            }
                            game
                        }
                        None => Game::new(key.clone(), title, now),
                    };
                    let ids = said.get(key.as_str()).cloned().unwrap_or_default();
                    for (namespace, id) in &ids {
                        game.ext.insert((*namespace).to_owned(), id.clone());
                    }
                    let copy = with_steam_art(&w.reader(), copy, &ids)?;
                    let copy = &copy;
                    if let Err(e) = w.put_game(&game) {
                        if skippable(&e) {
                            summary.skipped += 1;
                            continue;
                        }
                        return Err(e);
                    }
                    match w.put_copy(&key, &provider, copy, now) {
                        Ok(_) => summary.games += 1,
                        Err(e) if skippable(&e) => summary.skipped += 1,
                        Err(e) => return Err(e),
                    }
                }
                summary.removed = w.mark_unseen_copies_removed(&provider, now, now)?;
                Ok(summary)
            })
            .map_err(ManualSyncError::Store)?;
        library.set_seeds(
            file.games
                .iter()
                .filter_map(|(key, e)| {
                    Some((key.clone(), e.color.clone().filter(|c| is_colour(c))?))
                })
                .collect(),
        );
        Ok(summary)
    }

    /// Removes the icons no game names any more, once they are a day old.
    /// Returns how many went.
    pub fn prune_icons(&self) -> usize {
        // Not while `library.add` names an icon: it could be the one going.
        let _one = self.writing.lock().unwrap_or_else(|p| p.into_inner());
        let Ok(file) = self.load() else {
            return 0;
        };
        let named: Vec<&str> = file
            .games
            .values()
            .filter_map(|e| e.icon.as_deref())
            .collect();
        let Ok(entries) = fs::read_dir(self.icons_dir()) else {
            return 0;
        };
        let now = SystemTime::now();
        let mut removed = 0;
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let old = entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| now.duration_since(t).ok())
                .is_some_and(|age| age >= ICON_KEEP);
            if plain_file_name(name)
                && !named.contains(&name)
                && old
                && fs::remove_file(entry.path()).is_ok()
            {
                removed += 1;
            }
        }
        removed
    }

    /// `library.inspect`: what a file the user gave is.
    pub fn inspect(
        &self,
        library: &Library,
        path: &str,
        log: &Log,
    ) -> Result<InspectResult, RpcError> {
        match game_file::inspect(path).map_err(refused)? {
            GameFile::SteamGame { appid } => Ok(InspectResult {
                kind: FileKind::Steam,
                title: None,
                file_name: None,
                from_shortcut: false,
                icon: None,
                seed_color: None,
                steam_app: Some(appid.to_string()),
                in_library: steam_in_library(library, appid),
            }),
            GameFile::Program(program) => {
                let file = self.load().map_err(|e| file_failed(&e, log))?;
                let in_library = file
                    .game_with_program(&program.exe, &program.args, self.host.os())
                    .map(|key| GameId(key.to_owned()))
                    .or_else(|| library.steam_game_holding(&program.exe));
                let icon = self.keep_icon(&program, log);
                Ok(InspectResult {
                    kind: FileKind::Program,
                    title: Some(program.title.clone()),
                    file_name: program.exe.rsplit(['/', '\\']).next().map(str::to_owned),
                    from_shortcut: program.from_shortcut,
                    icon: icon.as_ref().map(|(_, path)| path.clone()),
                    seed_color: accent_of(&program),
                    steam_app: None,
                    in_library,
                })
            }
        }
    }

    /// `library.add`: adds the program `params.path` is (or leads to).
    pub fn add(
        &self,
        library: &Library,
        params: &AddParams,
        log: &Log,
    ) -> Result<AddResult, RpcError> {
        let title = params.title.trim();
        if title.is_empty()
            || title.chars().count() > MAX_ADD_TITLE_CHARS
            || title.chars().any(char::is_control)
        {
            return Err(RpcError::new(codes::INVALID_PARAMS));
        }
        // A NUL would only fail the launch later, far from the cause.
        if params
            .args
            .as_ref()
            .is_some_and(|args| args.len() > MAX_ADD_ARGS || args.iter().any(|a| a.contains('\0')))
        {
            return Err(RpcError::new(codes::INVALID_PARAMS));
        }
        let said = said_is(params.guess.as_ref())?;
        let program = match game_file::inspect(&params.path).map_err(refused)? {
            GameFile::Program(program) => program,
            GameFile::SteamGame { .. } => return Err(RpcError::new(codes::ADD_STEAM_GAME)),
        };
        let args = params.args.clone().unwrap_or_else(|| program.args.clone());
        // Every key the library knows, removed games' too: a new game never
        // takes over a key that still has a row, save rules or copies.
        let known: HashSet<String> = self
            .store
            .read(|r| {
                Ok(r.games()?
                    .into_iter()
                    .map(|g| g.key.as_str().to_owned())
                    .collect())
            })
            .map_err(|_| RpcError::new(codes::LIBRARY_NOT_SAVED))?;
        let key = {
            let _one = self.writing.lock().unwrap_or_else(|p| p.into_inner());
            let mut file = self.load().map_err(|e| file_failed(&e, log))?;
            if let Some(key) = file.game_with_program(&program.exe, &args, self.host.os()) {
                return Err(RpcError::new(codes::ADD_ALREADY_ADDED).with("game", key.to_owned()));
            }
            let key = file.new_key(title, |key| known.contains(key));
            let icon = self.keep_icon(&program, log).map(|(name, _)| name);
            let folder = Path::new(&program.exe).parent().and_then(Path::to_str);
            let cwd = program
                .working_dir
                .clone()
                .filter(|dir| Path::new(dir).is_absolute() && Some(dir.as_str()) != folder);
            let mut entry = GameEntry::titled(title);
            entry.launch = Some(LaunchEntry {
                exe: program.exe.clone(),
                args,
                cwd,
                install_dir: None,
            });
            entry.color = icon.as_ref().and(accent_of(&program));
            entry.icon = icon;
            (entry.steam_app, entry.known_as) = said;
            file.games.insert(key.clone(), entry);
            self.save(&file).map_err(|e| file_failed(&e, log))?;
            key
        };
        log.line("a game was added by hand");
        match self.sync(library) {
            Ok(s) => log.line(&format!(
                "games added by hand: {} games, {} skipped",
                s.games, s.skipped
            )),
            Err(e) => log.line(&format!(
                "games added by hand: the sync failed: {}",
                e.key()
            )),
        }
        if let Err(e) = library.refresh() {
            log.line(&format!("cannot read the library: {}", e.key()));
        }
        library
            .view()
            .games
            .iter()
            .find(|g| g.id.0 == key)
            .cloned()
            .map(|game| AddResult { game })
            .ok_or_else(RpcError::internal)
    }

    /// `game.remove` (protocol 1.6): removes a game added by hand. Its entry
    /// goes from the games file, and the game's row is marked hidden, so a
    /// game whose copies of the saves keep it in the library leaves the list
    /// too. The copies themselves stay. A game of a store is refused
    /// (`library.not_manual`): it comes from the store.
    pub fn remove(&self, library: &Library, id: &GameId, log: &Log) -> Result<(), RpcError> {
        let listed = library
            .view()
            .games
            .iter()
            .find(|g| &g.id == id)
            .cloned()
            .ok_or_else(|| RpcError::new(codes::UNKNOWN_GAME))?;
        if listed.provider != MANUAL_PROVIDER_ID {
            return Err(RpcError::new(codes::NOT_MANUAL));
        }
        let key = GameKey::new(id.0.clone()).map_err(|_| RpcError::new(codes::UNKNOWN_GAME))?;
        {
            // One removal at a time, like `library.add`.
            let _one = self.writing.lock().unwrap_or_else(|p| p.into_inner());
            let mut file = self.load().map_err(|e| file_failed(&e, log))?;
            // No entry (the file changed under the daemon): nothing to take
            // out, the hidden flag below still removes it from the library.
            file.games.remove(key.as_str());
            self.save(&file).map_err(|e| file_failed(&e, log))?;
        }
        self.store
            .write(move |w| w.set_hidden(&key, true))
            .map_err(|_| RpcError::new(codes::LIBRARY_NOT_SAVED))?;
        log.line("a game added by hand was removed");
        // The sync marks the copy removed (the file no longer names it).
        match self.sync(library) {
            Ok(s) => log.line(&format!(
                "games added by hand: {} games, {} skipped",
                s.games, s.skipped
            )),
            Err(e) => log.line(&format!(
                "games added by hand: the sync failed: {}",
                e.key()
            )),
        }
        let _ = library.refresh();
        Ok(())
    }

    /// Writes the program's icon into the icons folder (once: the name is
    /// its content's hash); its file name and absolute path. An icon that is
    /// there already gets its time set to now: it is in use again, and an
    /// old one would be pruned under the sheet that shows it.
    fn keep_icon(&self, program: &Program, log: &Log) -> Option<(String, String)> {
        let icon = program.icon.as_ref()?;
        let hash = blake3::hash(&icon.png);
        let name = format!("{}.png", &hash.to_hex()[..32]);
        let dir = self.icons_dir();
        let path = dir.join(&name);
        let reused = path.is_file()
            && OpenOptions::new()
                .write(true)
                .open(&path)
                .and_then(|f| f.set_modified(SystemTime::now()))
                .is_ok();
        if !reused && let Err(e) = replace(&dir, &name, &icon.png) {
            log.line(&format!("an icon could not be kept: {:?}", e.kind()));
            return None;
        }
        Some((name, path.to_str()?.to_owned()))
    }
}

/// The pictures a game added by hand takes from the Steam app the user said it is: the
/// cover, the wide art and the logo Steam keeps for that app's copies in the library
/// (`appcache/librarycache`, read by the Steam scan), when the library has them and the
/// program brought none of that kind. Nothing is downloaded.
fn with_steam_art(
    reader: &asobia_store::Reader<'_>,
    copy: &CopyRecord,
    ids: &[(&'static str, String)],
) -> Result<CopyRecord, StoreError> {
    let mut copy = copy.clone();
    let Some(app) = ids.iter().find(|(ns, _)| *ns == "steam").map(|(_, id)| id) else {
        return Ok(copy);
    };
    let Ok(steam_key) = GameKey::new(format!("steam-{app}")) else {
        return Ok(copy);
    };
    let pictures = [AssetKind::Cover, AssetKind::Hero, AssetKind::Logo];
    // Kinds the program brought itself stay its own.
    let own: Vec<AssetKind> = copy.local_assets.iter().map(|a| a.kind).collect();
    for steam_copy in reader.copies_of_game(&steam_key)? {
        for asset in steam_copy.record.local_assets {
            let there = copy.local_assets.iter().any(|a| a.path == asset.path);
            if pictures.contains(&asset.kind) && !own.contains(&asset.kind) && !there {
                copy.local_assets.push(asset);
            }
        }
    }
    Ok(copy)
}

/// What the user said the game is, from the guess they said yes to: its Steam app (digits
/// only) and, for a guess of the ludusavi manifest, its name there. A guess that is not
/// plain (a title that is empty, too long or with control characters, an app id that is
/// not a number, a source nobody sends) is `rpc.invalid_params`.
fn said_is(
    guess: Option<&asobia_rpc::methods::add::IdentifyCandidate>,
) -> Result<(Option<String>, Option<String>), RpcError> {
    let Some(guess) = guess else {
        return Ok((None, None));
    };
    let invalid = || RpcError::new(codes::INVALID_PARAMS);
    let title = guess.title.trim();
    if title.is_empty()
        || title.chars().count() > MAX_ADD_TITLE_CHARS
        || title.chars().any(char::is_control)
    {
        return Err(invalid());
    }
    let steam_app = match &guess.steam_app {
        Some(app)
            if app.is_empty() || app.len() > 10 || !app.bytes().all(|b| b.is_ascii_digit()) =>
        {
            return Err(invalid());
        }
        app => app.clone(),
    };
    let known_as = match guess.source.as_str() {
        "ludusavi_folder" | "ludusavi_name" => Some(title.to_owned()),
        "steam_store" if steam_app.is_some() => None,
        _ => return Err(invalid()),
    };
    Ok((steam_app, known_as))
}

/// The manual provider in the daemon's provider registry (`launch/providers.rs`): each
/// call asks the games file as it is now, so a game added a moment ago launches too.
pub struct ManualLaunches {
    games: Arc<ManualGames>,
}

impl ManualLaunches {
    pub fn new(games: Arc<ManualGames>) -> Self {
        Self { games }
    }
}

impl LibraryProvider for ManualLaunches {
    fn descriptor(&self) -> ProviderDescriptor {
        ManualProvider::default().descriptor()
    }

    fn health(&self, host: &dyn HostApi) -> ProviderHealth {
        self.games.provider().health(host)
    }

    fn accounts(&self, host: &dyn HostApi) -> Result<AccountsReport, ProviderError> {
        self.games.provider().accounts(host)
    }

    fn scan(&self, host: &dyn HostApi, request: &ScanRequest) -> Result<ScanReport, ProviderError> {
        self.games.provider().scan(host, request)
    }

    fn launch_plan(
        &self,
        host: &dyn HostApi,
        copy: &CopyRecord,
    ) -> Result<LaunchPlan, ProviderError> {
        self.games.provider().launch_plan(host, copy)
    }
}

/// `#rrggbb` of the program's icon, when it has a colour.
fn accent_of(program: &Program) -> Option<String> {
    let [r, g, b] = program.icon.as_ref()?.accent?;
    Some(format!("#{r:02x}{g:02x}{b:02x}"))
}

/// The library's game of a Steam app, if it shows one.
fn steam_in_library(library: &Library, appid: u32) -> Option<GameId> {
    let id = format!("steam-{appid}");
    library
        .view()
        .games
        .iter()
        .any(|g| g.id.0 == id)
        .then_some(GameId(id))
}

/// A refusal as the protocol's error.
pub fn refused(refusal: Refusal) -> RpcError {
    let code = match &refusal {
        Refusal::Unsupported { .. } => codes::ADD_UNSUPPORTED_FILE,
        Refusal::NotFound => codes::ADD_NOT_FOUND,
        Refusal::BrokenShortcut => codes::ADD_BROKEN_SHORTCUT,
        Refusal::NotAProgram => codes::ADD_NOT_A_PROGRAM,
        Refusal::OtherLink => codes::ADD_OTHER_LINK,
        Refusal::NotLocal => codes::ADD_NOT_LOCAL,
        Refusal::Unreadable => codes::ADD_UNREADABLE,
    };
    let error = RpcError::new(code);
    match refusal {
        // A short plain extension (letters and digits): never part of a path.
        Refusal::Unsupported { ext: Some(ext) } => error.with("ext", ext),
        _ => error,
    }
}

fn file_failed(error: &FileError, log: &Log) -> RpcError {
    log.line(&format!("games file: {error}"));
    RpcError::new(codes::ADD_NOT_SAVED)
}

/// A name of the icons folder: hex digits and `.png`, nothing that could
/// lead out of it.
fn plain_file_name(name: &str) -> bool {
    name.strip_suffix(".png").is_some_and(|stem| {
        !stem.is_empty() && stem.len() <= 64 && stem.bytes().all(|b| b.is_ascii_hexdigit())
    })
}

fn is_colour(text: &str) -> bool {
    text.len() == 7 && text.starts_with('#') && text[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

/// Errors that concern one entry only: it is skipped, the rest goes in.
fn skippable(error: &StoreError) -> bool {
    matches!(
        error,
        StoreError::Invalid { .. } | StoreError::NotFound { .. } | StoreError::BadExternalId
    )
}

/// Writes `name` in `dir` whole: into a draft of its own name, synced,
/// then renamed over the old file.
pub(crate) fn replace(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let draft = dir.join(format!("{name}.{}.part", uuid::Uuid::now_v7()));
    let written = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&draft)?;
        file.write_all(bytes)?;
        file.sync_all()
    })();
    let renamed = written.and_then(|()| fs::rename(&draft, dir.join(name)));
    if renamed.is_err() {
        let _ = fs::remove_file(&draft);
    }
    renamed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_names_never_lead_out_of_their_folder() {
        assert!(plain_file_name("0123456789abcdef.png"));
        for bad in [
            "../x.png",
            ".png",
            "a.png.part",
            "C:\\x.png",
            "x/y.png",
            "ab.PNG",
            "zz.png",
        ] {
            assert!(!plain_file_name(bad), "{bad}");
        }
        assert!(is_colour("#a0B1c2"));
        assert!(!is_colour("#a0b1c") && !is_colour("a0b1c2f") && !is_colour("#a0b1cz"));
    }

    #[test]
    fn refusals_carry_only_a_plain_extension() {
        let e = refused(Refusal::Unsupported {
            ext: Some("zip".into()),
        });
        assert_eq!(
            (
                e.kind.as_str(),
                e.params.get("ext").and_then(|v| v.as_str())
            ),
            ("add.unsupported_file", Some("zip"))
        );
        assert!(refused(Refusal::NotFound).params.is_empty());
    }
}
