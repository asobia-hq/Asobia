//! Where a game's saves are, in the layers of `docs/spec/save-paths.md`
//! ("Where a game's rules come from"):
//!
//! | Source | From | Kept |
//! |---|---|---|
//! | `user` | the database's `save_config`, else the games file | read at each ask (`launch/home.rs`) |
//! | `steam_cloud` | the last Steam scan's `ufs` setup of each app | here, in memory, replaced by each scan |
//! | `ludusavi` | the manifest downloaded on this computer (`ludusavi.rs`) | its index file (`ludusavi_index.rs`), read a game at a time |
//!
//! Rules of the user's are used alone. Otherwise the two guessed layers are
//! joined: every rule of both, once, Steam Cloud's first, each with the layers
//! that gave it. A guessed rule that takes a whole known folder is dropped.
//! Nothing here touches the disk or the network.

use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

use asobia_api::{CloudInfo, HostOs, StoreUserId};
use asobia_provider_steam::STEAM_PROVIDER_ID;
use asobia_saves::ludusavi::{Os, Store};
use asobia_saves::steam_cloud::{self, LeftOutReason};
use asobia_saves::{Exclusion, SaveRule};

use crate::ludusavi_index::ManifestIndex;

/// Which layer a rule came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Source {
    User,
    SteamCloud,
    Ludusavi,
}

impl Source {
    /// The word the protocol uses (`saves.locations`).
    pub fn word(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::SteamCloud => "steam_cloud",
            Self::Ludusavi => "ludusavi",
        }
    }
}

/// One rule and every layer that gave it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocatedRule {
    pub rule: SaveRule,
    pub sources: Vec<Source>,
}

/// Where a game's saves are.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Located {
    pub rules: Vec<LocatedRule>,
    pub exclusions: Vec<Exclusion>,
    /// The values of `<game>` (the manifest's install folder names).
    pub game_values: Vec<String>,
    /// Steam Cloud lists files that gave no rule (`steam_cloud::CloudRules::is_partial`).
    pub steam_partial: bool,
    /// Guessed rules dropped because they took a whole known folder or walked
    /// one deep (`SaveRule::walks_shared_folder`).
    pub whole_folders_dropped: usize,
}

impl Located {
    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// The rules alone, in order.
    pub fn save_rules(&self) -> Vec<SaveRule> {
        self.rules.iter().map(|r| r.rule.clone()).collect()
    }

    fn add(&mut self, rule: SaveRule, source: Source) {
        if rule.takes_whole_folder() || rule.walks_shared_folder() {
            self.whole_folders_dropped += 1;
            return;
        }
        match self
            .rules
            .iter_mut()
            .find(|r| r.rule.as_str() == rule.as_str())
        {
            Some(found) => {
                if !found.sources.contains(&source) {
                    found.sources.push(source);
                }
            }
            None => self.rules.push(LocatedRule {
                rule,
                sources: vec![source],
            }),
        }
    }
}

/// Where the ludusavi manifest is, for the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManifestState {
    /// Not read yet (the daemon just started, or it is being downloaded).
    Loading,
    Ready,
    /// No copy on this computer and none could be downloaded.
    Unavailable,
}

impl ManifestState {
    pub fn word(self) -> &'static str {
        match self {
            Self::Loading => "loading",
            Self::Ready => "ready",
            Self::Unavailable => "unavailable",
        }
    }
}

/// The guessed layers, shared by the launcher and the protocol methods.
pub struct SaveSources {
    os: Os,
    cloud: RwLock<BTreeMap<String, CloudInfo>>,
    user_ids: RwLock<Vec<StoreUserId>>,
    manifest: RwLock<(ManifestState, Option<Arc<ManifestIndex>>)>,
}

impl SaveSources {
    pub fn new(host: HostOs) -> Self {
        let os = match host {
            HostOs::Windows => Os::Windows,
            HostOs::Linux => Os::Linux,
            HostOs::MacOs => Os::Mac,
        };
        Self {
            os,
            cloud: RwLock::new(BTreeMap::new()),
            user_ids: RwLock::new(Vec::new()),
            manifest: RwLock::new((ManifestState::Loading, None)),
        }
    }

    /// The Steam Cloud setup of every app of the last scan, by app id.
    pub fn set_steam_cloud(&self, cloud: BTreeMap<String, CloudInfo>) {
        match self.cloud.write() {
            Ok(mut kept) => *kept = cloud,
            Err(poisoned) => *poisoned.into_inner() = cloud,
        }
    }

    /// Whether the store says Steam app `app` is played only with others
    /// (`CloudInfo::online_only`, from its categories).
    pub fn online_only(&self, app: &str) -> bool {
        let cloud = match self.cloud.read() {
            Ok(cloud) => cloud,
            Err(poisoned) => poisoned.into_inner(),
        };
        cloud.get(app).is_some_and(|c| c.online_only)
    }

    /// The `<storeUserId>` values of the last Steam scan.
    pub fn set_steam_user_ids(&self, ids: Vec<StoreUserId>) {
        match self.user_ids.write() {
            Ok(mut kept) => *kept = ids,
            Err(poisoned) => *poisoned.into_inner() = ids,
        }
    }

    /// The `<storeUserId>` values for a game of `provider` (only Steam has any).
    pub fn store_user_ids(&self, provider: &str) -> Vec<String> {
        if provider != STEAM_PROVIDER_ID {
            return Vec::new();
        }
        let ids = match self.user_ids.read() {
            Ok(kept) => kept.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        };
        ids.into_iter().map(|id| id.value).collect()
    }

    pub fn set_manifest(&self, manifest: Arc<ManifestIndex>) {
        self.put_manifest((ManifestState::Ready, Some(manifest)));
    }

    /// No manifest can be had now (keeps one already read).
    pub fn manifest_unavailable(&self) {
        let kept = self.manifest();
        if kept.is_none() {
            self.put_manifest((ManifestState::Unavailable, None));
        }
    }

    fn put_manifest(&self, value: (ManifestState, Option<Arc<ManifestIndex>>)) {
        match self.manifest.write() {
            Ok(mut kept) => *kept = value,
            Err(poisoned) => *poisoned.into_inner() = value,
        }
    }

    pub fn manifest(&self) -> Option<Arc<ManifestIndex>> {
        match self.manifest.read() {
            Ok(kept) => kept.1.clone(),
            Err(poisoned) => poisoned.into_inner().1.clone(),
        }
    }

    pub fn manifest_state(&self) -> ManifestState {
        match self.manifest.read() {
            Ok(kept) => kept.0,
            Err(poisoned) => poisoned.into_inner().0,
        }
    }

    fn cloud_of(&self, appid: &str) -> Option<CloudInfo> {
        match self.cloud.read() {
            Ok(kept) => kept.get(appid).cloned(),
            Err(poisoned) => poisoned.into_inner().get(appid).cloned(),
        }
    }

    /// The guessed rules of a Steam game (`steam_app`: its app id), the two
    /// layers joined. Empty when neither knows the game.
    pub fn guessed(&self, steam_app: Option<&str>) -> Located {
        let mut located = Located::default();
        let Some(appid) = steam_app else {
            return located;
        };
        if let Some(cloud) = self.cloud_of(appid) {
            let rules = steam_cloud::rules_for(&cloud, &self.os);
            located.steam_partial = rules.is_partial();
            located.whole_folders_dropped += rules
                .left_out
                .iter()
                .filter(|l| l.reason == LeftOutReason::WholeFolder)
                .count();
            for rule in rules.rules {
                located.add(rule, Source::SteamCloud);
            }
        }
        if let (Some(manifest), Ok(id)) = (self.manifest(), appid.parse::<u64>()) {
            for entry in &manifest.games_by_steam_id(id) {
                self.add_entry(&mut located, entry, Some(&Store::Steam));
            }
        }
        located
    }

    /// The guessed rules of a game added by hand that the user said is a known game (the
    /// window's "Is it X?"): the manifest's rules for its Steam app id (`steam_app`), else
    /// for the manifest's name of it (`known_as`, loosely), those that apply without a
    /// store. Never Steam Cloud's: the game does not run from Steam. Empty when the user
    /// said nothing or the manifest does not know the game (yet).
    pub fn guessed_by_hand(&self, steam_app: Option<&str>, known_as: Option<&str>) -> Located {
        let mut located = Located::default();
        let Some(manifest) = self.manifest() else {
            return located;
        };
        let by_id = steam_app
            .and_then(|app| app.parse::<u64>().ok())
            .map(|id| manifest.games_by_steam_id(id))
            .unwrap_or_default();
        let entries = if by_id.is_empty() {
            known_as
                .map(|name| manifest.games_by_loose_name(name))
                .unwrap_or_default()
        } else {
            by_id
        };
        for entry in &entries {
            self.add_entry(&mut located, entry, None);
        }
        located
    }

    /// The guessed rules of a game of a store that keeps no save locations on this
    /// computer (Epic): the manifest's entry for its title, else for its install folder's
    /// name, both compared loosely, with the rules that apply here and in `store`. Taken
    /// only when the lookup gives exactly one entry: a store's title is the game's own
    /// name, but a folder name or a short title may fit several games, and a wrong guess
    /// would copy (and on a restore, write) another game's files. Empty otherwise, or
    /// before the manifest is read.
    pub fn guessed_by_store(
        &self,
        title: &str,
        install_folder: Option<&str>,
        store: &Store,
    ) -> Located {
        let mut located = Located::default();
        let Some(manifest) = self.manifest() else {
            return located;
        };
        let one = |entries: Vec<asobia_saves::ludusavi::GameEntry>| {
            let mut entries = entries;
            (entries.len() == 1).then(|| entries.remove(0))
        };
        let entry = one(manifest.games_by_loose_name(title)).or_else(|| {
            install_folder
                .filter(|folder| !folder.trim().is_empty())
                .and_then(|folder| one(manifest.games_by_install_dir(folder)))
        });
        if let Some(entry) = entry {
            self.add_entry(&mut located, &entry, Some(store));
        }
        located
    }

    /// The manifest's rules of `entry` that apply here (and in `store`), with the values of
    /// `<game>` when any rule was taken.
    fn add_entry(
        &self,
        located: &mut Located,
        entry: &asobia_saves::ludusavi::GameEntry,
        store: Option<&Store>,
    ) {
        let mut used = false;
        for file in entry.files.iter().filter(|f| f.applies_on(&self.os, store)) {
            located.add(file.rule.clone(), Source::Ludusavi);
            used = true;
        }
        if used {
            for value in entry.game_placeholder_values() {
                if !located.game_values.iter().any(|v| v == value) {
                    located.game_values.push(value.to_owned());
                }
            }
        }
    }
}

/// Rules of the user's, as a [`Located`] (one source, their exclusions).
pub fn from_user(rules: Vec<SaveRule>, exclusions: Vec<Exclusion>) -> Located {
    Located {
        rules: rules
            .into_iter()
            .map(|rule| LocatedRule {
                rule,
                sources: vec![Source::User],
            })
            .collect(),
        exclusions,
        ..Located::default()
    }
}

#[cfg(test)]
mod tests {
    use asobia_api::CloudSaveFile;

    use super::*;

    fn cloud_with(root: &str, path: &str) -> CloudInfo {
        CloudInfo {
            store_cloud: Some(true),
            save_files: vec![CloudSaveFile {
                root: root.into(),
                path: path.into(),
                pattern: "*".into(),
                ..CloudSaveFile::default()
            }],
            ..CloudInfo::default()
        }
    }

    const MANIFEST: &str = "\
Some Game:
  files:
    <winDocuments>/My Games/Some Game: {tags: [save]}
    <base>/save: {}
    <home>/.local/somegame: {when: [{os: linux}]}
    <base>: {}
  installDir:
    SomeGame: {}
  steam:
    id: 10
";

    fn sources() -> SaveSources {
        let sources = SaveSources::new(HostOs::Windows);
        sources.set_steam_cloud(BTreeMap::from([(
            "10".to_owned(),
            cloud_with("WinMyDocuments", "My Games/Some Game"),
        )]));
        sources
    }

    #[test]
    fn steam_cloud_alone_before_the_manifest_is_in() {
        let sources = sources();
        assert_eq!(sources.manifest_state(), ManifestState::Loading);
        let located = sources.guessed(Some("10"));
        let texts: Vec<&str> = located.rules.iter().map(|r| r.rule.as_str()).collect();
        assert_eq!(
            texts,
            [
                steam_cloud::REMOTE_RULE,
                "<winDocuments>/My Games/Some Game"
            ]
        );
        assert!(
            located
                .rules
                .iter()
                .all(|r| r.sources == [Source::SteamCloud])
        );
        assert!(sources.guessed(Some("11")).is_empty());
        assert!(sources.guessed(None).is_empty());
    }

    #[test]
    fn the_layers_join_and_each_rule_names_its_sources() {
        let sources = sources();
        sources.set_manifest(Arc::new(ManifestIndex::for_tests(MANIFEST)));
        let located = sources.guessed(Some("10"));
        let found: Vec<(&str, &[Source])> = located
            .rules
            .iter()
            .map(|r| (r.rule.as_str(), r.sources.as_slice()))
            .collect();
        assert_eq!(
            found,
            [
                (steam_cloud::REMOTE_RULE, &[Source::SteamCloud][..]),
                (
                    "<winDocuments>/My Games/Some Game",
                    &[Source::SteamCloud, Source::Ludusavi][..]
                ),
                ("<base>/save", &[Source::Ludusavi][..]),
            ],
            "the Linux rule is not for Windows, and `<base>` alone is dropped"
        );
        assert_eq!(located.whole_folders_dropped, 1);
        assert_eq!(located.game_values, ["SomeGame"]);
        // Steam Cloud gone (not in the last scan): the manifest alone.
        sources.set_steam_cloud(BTreeMap::new());
        assert_eq!(sources.guessed(Some("10")).rules.len(), 2);
        // A manifest once read stays, even when a later download fails.
        sources.manifest_unavailable();
        assert_eq!(sources.manifest_state(), ManifestState::Ready);
    }

    /// A game added by hand that the user said is "Some Game": the manifest's rules for it
    /// that need no store, never Steam Cloud's; by app id, else by the manifest's name.
    #[test]
    fn a_game_added_by_hand_gets_the_manifests_rules_once_the_user_says_what_it_is() {
        let sources = sources();
        assert!(
            sources.guessed_by_hand(Some("10"), None).is_empty(),
            "no manifest yet"
        );
        sources.set_manifest(Arc::new(ManifestIndex::for_tests(MANIFEST)));
        let texts = |located: &Located| -> Vec<String> {
            located
                .rules
                .iter()
                .map(|r| r.rule.as_str().to_owned())
                .collect()
        };
        let by_id = sources.guessed_by_hand(Some("10"), None);
        assert_eq!(
            texts(&by_id),
            ["<winDocuments>/My Games/Some Game", "<base>/save"]
        );
        assert!(by_id.rules.iter().all(|r| r.sources == [Source::Ludusavi]));
        assert_eq!(by_id.game_values, ["SomeGame"]);
        assert_eq!(
            texts(&sources.guessed_by_hand(None, Some("some game"))),
            texts(&by_id)
        );
        assert!(sources.guessed_by_hand(Some("11"), None).is_empty());
        assert!(sources.guessed_by_hand(None, None).is_empty());
    }

    /// An Epic game: the manifest's entry for its title, else its install folder's name,
    /// only when exactly one entry fits; rules for Epic or for any store, never Steam's.
    #[test]
    fn a_stores_game_gets_the_one_entry_its_title_or_folder_names() {
        const TWO: &str = "\
Some Game:
  files:
    <winDocuments>/My Games/Some Game: {}
    <base>/epic-only: {when: [{store: epic}]}
    <base>/steam-only: {when: [{store: steam}]}
  installDir:
    SomeGame: {}
Twin One:
  files:
    <base>/a: {}
  installDir:
    Twin: {}
Twin Two:
  files:
    <base>/b: {}
  installDir:
    Twin: {}
";
        let sources = SaveSources::new(HostOs::Windows);
        let epic = Store::Epic;
        assert!(
            sources
                .guessed_by_store("Some Game", Some("SomeGame"), &epic)
                .is_empty(),
            "no manifest yet"
        );
        sources.set_manifest(Arc::new(ManifestIndex::for_tests(TWO)));
        let texts = |located: &Located| -> Vec<String> {
            located
                .rules
                .iter()
                .map(|r| r.rule.as_str().to_owned())
                .collect()
        };
        let expected = ["<winDocuments>/My Games/Some Game", "<base>/epic-only"];
        assert_eq!(
            texts(&sources.guessed_by_store("SOME GAME", None, &epic)),
            expected
        );
        // A title the manifest does not know: the folder's name.
        let by_folder = sources.guessed_by_store("Some Game: Deluxe", Some("SomeGame"), &epic);
        assert_eq!(texts(&by_folder), expected);
        assert_eq!(by_folder.game_values, ["SomeGame"]);
        // A folder two entries install into: no guess.
        assert!(
            sources
                .guessed_by_store("Unknown", Some("Twin"), &epic)
                .is_empty()
        );
        assert!(sources.guessed_by_store("Unknown", None, &epic).is_empty());
    }

    #[test]
    fn no_manifest_at_all_is_said() {
        let sources = SaveSources::new(HostOs::Windows);
        sources.manifest_unavailable();
        assert_eq!(sources.manifest_state(), ManifestState::Unavailable);
    }
}
