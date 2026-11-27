//! Guessing what a game added by hand is (protocol 1.6, `library.identify`; a prototype):
//! from the program's title (its version info, else its folder or file name) and the names
//! of the folders it sits in, which game of the ludusavi manifest or the Steam store it may be.
//!
//! ```text
//! clues: the suggested title, up to four folder names up (generic ones like Binaries left out)
//!   1. ludusavi, by install folder: a folder's name is an entry's installDir   ("ludusavi_folder")
//!   2. ludusavi, by name: the title or a folder's name is an entry's name        ("ludusavi_name")
//!   3. only when the manifest knows nothing: the Steam store's search for the title, through
//!      asobia-net, rate-limited; an answer whose name matches loosely           ("steam_store")
//! ```
//!
//! Names compare loosely (`asobia_saves::ludusavi::loose_key`). The result is only a guess:
//! the window asks "Is it X?" and nothing is applied until a person says yes. The store is
//! never asked with a title made of the path (a folder's or the program's own name, when it has
//! no version info), and never with one holding the user's own folder name (the profile folder
//! is named after the user), so no personal name leaves the computer.

use asobia_net::{Fetch, HttpsUrl, RateLimit};
use asobia_saves::LudusaviManifest;
use asobia_saves::ludusavi::{Os, Store, loose_key};
use serde::Deserialize;

use crate::trailers::store::STORE_HOST;

/// The most candidates one guess gives.
pub const MAX_CANDIDATES: usize = 3;

/// The largest store search answer read.
const MAX_SEARCH_BYTES: u64 = 256 * 1024;

/// Folder names that never name a game (as `suggest_title` skips them), plus the roots
/// games are installed under.
const GENERIC: &[&str] = &[
    "bin",
    "binaries",
    "win64",
    "win32",
    "x64",
    "x86",
    "game",
    "games",
    "common",
    "steamapps",
    "program files",
    "program files x86",
    "launcher",
    "release",
    "retail",
    "windows",
    "windowsnoeditor",
    "data",
    "app",
    "apps",
];

/// What is known about the program.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Clues {
    /// The title the window suggests (`game_file::suggest_title`).
    pub title: String,
    /// Folder names from the program's folder up, nearest first, generic ones left out.
    pub folders: Vec<String>,
}

impl Clues {
    /// The clues of a program at `exe` with the suggested `title`.
    pub fn of(exe: &str, title: &str) -> Clues {
        let mut parts: Vec<&str> = exe.split(['/', '\\']).filter(|p| !p.is_empty()).collect();
        parts.pop();
        let folders = parts
            .iter()
            .rev()
            .take_while(|p| !p.ends_with(':'))
            .take(4)
            .filter(|p| !GENERIC.contains(&loose_key(p).as_str()))
            .map(|p| (*p).to_owned())
            .collect();
        Clues {
            title: title.to_owned(),
            folders,
        }
    }
}

/// Where a guess came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    LudusaviFolder,
    LudusaviName,
    SteamStore,
}

impl Source {
    pub fn word(self) -> &'static str {
        match self {
            Self::LudusaviFolder => "ludusavi_folder",
            Self::LudusaviName => "ludusavi_name",
            Self::SteamStore => "steam_store",
        }
    }
}

/// One guess.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub title: String,
    pub steam_app: Option<u64>,
    pub source: Source,
    /// The manifest's rules for it that apply on this system (0 for a store guess).
    pub save_rules: usize,
}

/// The manifest's guesses, best first: install folders (nearest first), then names.
pub fn from_manifest(manifest: &LudusaviManifest, clues: &Clues, os: &Os) -> Vec<Candidate> {
    let mut out: Vec<Candidate> = Vec::new();
    let mut add = |entry: &asobia_saves::ludusavi::GameEntry, source: Source| {
        let title = asobia_platform::game_file::clean_title(&entry.name);
        if out.len() >= MAX_CANDIDATES || out.iter().any(|c| c.title == title) {
            return;
        }
        out.push(Candidate {
            title,
            steam_app: entry.steam_ids.first().copied(),
            source,
            save_rules: entry
                .files
                .iter()
                .filter(|f| f.applies_on(os, None) || f.applies_on(os, Some(&Store::Steam)))
                .count(),
        });
    };
    for folder in &clues.folders {
        for entry in manifest.games_by_install_dir(folder) {
            add(entry, Source::LudusaviFolder);
        }
    }
    for name in std::iter::once(&clues.title).chain(&clues.folders) {
        for entry in manifest.games_by_loose_name(name) {
            add(entry, Source::LudusaviName);
        }
    }
    out
}

/// Whether `title` may be sent to the store: not empty, and without the user's own folder
/// name (`home_name`, the last part of the profile folder) in it, alone or among other
/// words (`Kitsune`, `Kitsune Games`, `Games of Kitsune`).
pub fn may_ask_store(title: &str, home_name: Option<&str>) -> bool {
    let key = loose_key(title);
    let has_home = |home: &str| {
        let home = loose_key(home);
        !home.is_empty() && format!(" {key} ").contains(&format!(" {home} "))
    };
    !key.is_empty() && !home_name.is_some_and(has_home)
}

/// Whether `title` is only a name of the path `exe` (a folder's or the program's own,
/// without its extension): the program had no version info to name it.
pub fn title_from_path(exe: &str, title: &str) -> bool {
    let key = loose_key(title);
    exe.split(['/', '\\'])
        .map(|part| part.rsplit_once('.').map_or(part, |(stem, _)| stem))
        .chain(exe.split(['/', '\\']))
        .any(|part| !part.is_empty() && loose_key(part) == key)
}

/// The store search URL for `title`, its text percent-encoded.
pub fn search_url(title: &str) -> Option<HttpsUrl> {
    let mut term = String::new();
    for byte in title.bytes() {
        if byte.is_ascii_alphanumeric() {
            term.push(char::from(byte));
        } else {
            term.push_str(&format!("%{byte:02X}"));
        }
    }
    HttpsUrl::new(
        &format!("https://{STORE_HOST}/api/storesearch/?term={term}&l=english&cc=US"),
        &[STORE_HOST],
    )
}

#[derive(Deserialize)]
struct SearchAnswer {
    #[serde(default)]
    items: Vec<SearchItem>,
}

#[derive(Deserialize)]
struct SearchItem {
    #[serde(default)]
    id: Option<u64>,
    #[serde(default)]
    name: Option<String>,
}

/// The store's answers that match `title` loosely (a search gives near names too, which
/// are not guesses).
pub fn from_store_answer(body: &[u8], title: &str) -> Vec<Candidate> {
    let Ok(answer) = serde_json::from_slice::<SearchAnswer>(body) else {
        return Vec::new();
    };
    let want = loose_key(title);
    answer
        .items
        .into_iter()
        .filter_map(|item| {
            let (id, name) = (item.id?, item.name?);
            (loose_key(&name) == want).then(|| Candidate {
                title: asobia_platform::game_file::clean_title(&name),
                steam_app: Some(id),
                source: Source::SteamStore,
                save_rules: 0,
            })
        })
        .take(MAX_CANDIDATES)
        .collect()
}

/// The guesses for a program: the manifest's, else the store's (when allowed and the
/// rate limit has room). `Err` only says why the store was not asked; the manifest's
/// guesses never fail.
pub fn guess(
    manifest: Option<&LudusaviManifest>,
    clues: &Clues,
    os: &Os,
    store: Option<(&dyn Fetch, &RateLimit)>,
    home_name: Option<&str>,
) -> Vec<Candidate> {
    let found = manifest
        .map(|m| from_manifest(m, clues, os))
        .unwrap_or_default();
    if !found.is_empty() {
        return found;
    }
    let Some((fetch, limit)) = store else {
        return found;
    };
    if !may_ask_store(&clues.title, home_name) || !limit.try_take() {
        return found;
    }
    let Some(url) = search_url(&clues.title) else {
        return found;
    };
    match fetch.get(&url, MAX_SEARCH_BYTES) {
        Ok(body) => from_store_answer(&body, &clues.title),
        Err(_) => found,
    }
}

/// How often the store's search may be asked: a few at once, then one every 2 s.
const SEARCH_BURST: u32 = 3;
const SEARCH_EVERY: std::time::Duration = std::time::Duration::from_secs(2);

/// `library.identify` with what it needs: the manifest (through the save sources), the
/// network and its rate limit, the user's folder name.
pub struct Identifier {
    sources: std::sync::Arc<crate::save_sources::SaveSources>,
    fetch: std::sync::Arc<dyn Fetch>,
    limit: RateLimit,
    home_name: Option<String>,
    os: Os,
}

impl Identifier {
    pub fn new(
        sources: std::sync::Arc<crate::save_sources::SaveSources>,
        fetch: std::sync::Arc<dyn Fetch>,
    ) -> Self {
        let home_name = asobia_platform::known_folders()
            .home
            .as_ref()
            .and_then(|h| h.file_name())
            .and_then(|n| n.to_str())
            .map(str::to_owned);
        let os = match asobia_platform::host_os() {
            asobia_api::HostOs::Windows => Os::Windows,
            asobia_api::HostOs::Linux => Os::Linux,
            asobia_api::HostOs::MacOs => Os::Mac,
        };
        Self {
            sources,
            fetch,
            limit: RateLimit::new(SEARCH_BURST, SEARCH_EVERY),
            home_name,
            os,
        }
    }

    /// `library.identify`: the guesses for the program `path` is (or leads to).
    pub fn identify(
        &self,
        path: &str,
    ) -> Result<asobia_rpc::methods::add::IdentifyResult, asobia_rpc::RpcError> {
        use asobia_platform::game_file::{self, GameFile};
        use asobia_rpc::methods::add::{IdentifyCandidate, IdentifyResult};
        let program = match game_file::inspect(path).map_err(crate::manual::refused)? {
            GameFile::Program(program) => program,
            // A Steam game is Steam's: nothing to guess.
            GameFile::SteamGame { .. } => return Ok(IdentifyResult::default()),
        };
        let clues = Clues::of(&program.exe, &program.title);
        let manifest = self.sources.manifest();
        // A title made of the path (no version info) may hold a person's name: the store
        // only hears titles the program itself carries (red team, 27.11.2026).
        let store = (!title_from_path(&program.exe, &program.title))
            .then_some((self.fetch.as_ref() as &dyn Fetch, &self.limit));
        let found = guess(
            manifest.as_deref(),
            &clues,
            &self.os,
            store,
            self.home_name.as_deref(),
        );
        Ok(IdentifyResult {
            candidates: found
                .into_iter()
                .map(|c| IdentifyCandidate {
                    title: c.title,
                    steam_app: c.steam_app.map(|id| id.to_string()),
                    source: c.source.word().to_owned(),
                    save_rules: u32::try_from(c.save_rules).unwrap_or(u32::MAX),
                })
                .collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use asobia_net::NetError;

    use super::*;

    const MANIFEST: &str = "\
Lantern Valley™:
  files:
    <winDocuments>/Lantern Valley: {}
    <home>/.lantern: {when: [{os: linux}]}
  installDir:
    LanternValley: {}
  steam:
    id: 1001
Quiet Orbit:
  files:
    <base>/saves: {}
";

    fn manifest() -> LudusaviManifest {
        LudusaviManifest::parse(MANIFEST.as_bytes()).unwrap()
    }

    #[test]
    fn a_title_made_of_the_path_is_never_sent_to_the_store() {
        let exe = "D:/Some Person/Games/orbit.exe";
        assert!(title_from_path(exe, "Some Person"));
        assert!(title_from_path(exe, "orbit"));
        assert!(title_from_path(
            "C:\\Games\\Quiet Orbit\\run.exe",
            "Quiet Orbit"
        ));
        assert!(!title_from_path(exe, "Quiet Orbit"));
    }

    #[test]
    fn clues_are_the_folders_up_without_generic_ones() {
        let clues = Clues::of(
            "D:\\Games\\LanternValley\\Binaries\\Win64\\Lantern-Win64-Shipping.exe",
            "Lantern",
        );
        assert_eq!(clues.folders, ["LanternValley"]);
        let shallow = Clues::of("C:/Orbit/orbit.exe", "Orbit");
        assert_eq!(shallow.folders, ["Orbit"]);
    }

    #[test]
    fn the_manifest_knows_by_install_folder_first_then_by_name() {
        let clues = Clues::of("D:/Games/LanternValley/Lantern.exe", "Quiet Orbit");
        let found = from_manifest(&manifest(), &clues, &Os::Windows);
        let what: Vec<(&str, Source, Option<u64>, usize)> = found
            .iter()
            .map(|c| (c.title.as_str(), c.source, c.steam_app, c.save_rules))
            .collect();
        assert_eq!(
            what,
            [
                ("Lantern Valley", Source::LudusaviFolder, Some(1001), 1),
                ("Quiet Orbit", Source::LudusaviName, None, 1),
            ]
        );
        let none = Clues::of("D:/Games/Other/other.exe", "Other");
        assert!(from_manifest(&manifest(), &none, &Os::Windows).is_empty());
    }

    struct Store(Result<Vec<u8>, NetError>, std::sync::Mutex<Vec<String>>);

    impl Fetch for Store {
        fn get(&self, url: &HttpsUrl, max_bytes: u64) -> Result<Vec<u8>, NetError> {
            assert_eq!(max_bytes, MAX_SEARCH_BYTES);
            self.1.lock().unwrap().push(url.as_str().to_owned());
            self.0.clone()
        }
    }

    #[test]
    fn the_store_is_asked_only_when_the_manifest_knows_nothing() {
        let body = br#"{"total":2,"items":[
            {"type":"app","name":"Starfall: Remastered","id":77},
            {"type":"app","name":"Starfall Remastered Soundtrack","id":78}]}"#;
        let store = Store(Ok(body.to_vec()), std::sync::Mutex::default());
        let limit = RateLimit::new(4, Duration::from_secs(1));
        let clues = Clues::of("D:/Games/SF/sf.exe", "Starfall Remastered");
        let found = guess(
            Some(&manifest()),
            &clues,
            &Os::Windows,
            Some((&store, &limit)),
            None,
        );
        assert_eq!(found.len(), 1, "only the loose match, not the soundtrack");
        assert_eq!(
            (found[0].title.as_str(), found[0].steam_app, found[0].source),
            ("Starfall: Remastered", Some(77), Source::SteamStore)
        );
        let asked = store.1.lock().unwrap().clone();
        assert_eq!(
            asked,
            [
                "https://store.steampowered.com/api/storesearch/?term=Starfall%20Remastered&l=english&cc=US"
            ]
        );
        // Known to the manifest: no request.
        let known = Clues::of("D:/Games/LanternValley/l.exe", "Lantern");
        guess(
            Some(&manifest()),
            &known,
            &Os::Windows,
            Some((&store, &limit)),
            None,
        );
        assert_eq!(store.1.lock().unwrap().len(), 1);
    }

    #[test]
    fn the_users_own_name_never_goes_to_the_store() {
        assert!(!may_ask_store("Kitsune", Some("kitsune")));
        assert!(!may_ask_store("™", None));
        assert!(may_ask_store("Starfall", Some("kitsune")));
        // Red team: a folder named after the user with more words (`<name> Games`,
        // `<name>'s stuff`) was a title the store got.
        for title in ["Kitsune Games", "Games of KITSUNE", "kitsune's stuff"] {
            assert!(!may_ask_store(title, Some("Kitsune")), "{title}");
        }
        assert!(
            may_ask_store("Kitsunebi", Some("Kitsune")),
            "a word of its own"
        );
        assert!(may_ask_store("Starfall", Some("")));
        let store = Store(Err(NetError::Unreachable), std::sync::Mutex::default());
        let limit = RateLimit::new(4, Duration::from_secs(1));
        // A made-up profile folder, built at run time (no whole user path in the source).
        let exe = ["C:", "Users", "Kitsune", "Desktop", "run.exe"].join("/");
        let clues = Clues::of(&exe, "Kitsune");
        let found = guess(
            None,
            &clues,
            &Os::Windows,
            Some((&store, &limit)),
            Some("Kitsune"),
        );
        assert!(found.is_empty());
        assert!(store.1.lock().unwrap().is_empty());
    }

    #[test]
    fn a_broken_store_answer_gives_nothing() {
        assert!(from_store_answer(b"<html>", "x").is_empty());
        assert!(from_store_answer(br#"{"items":[{"name":"x"}]}"#, "x").is_empty());
    }
}
