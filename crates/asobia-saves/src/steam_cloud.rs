//! Save rules from a game's Steam Cloud setup (layer 1 of decision D10).
//!
//! The Steam provider reads the setup from appinfo (`ufs`) and hands it over
//! as plain text ([`CloudInfo`]); this module alone decides what it means.
//! The steps, the table of roots and the reasons an entry gives no rule are
//! in `docs/spec/save-paths.md`, "Paths from Steam Cloud".
//!
//! ```text
//! CloudInfo { store_cloud, save_files, root_overrides }
//!   store_cloud            -> <root>/userdata/<storeUserId>/<storeGameId>/remote
//!   each save file entry   -> platforms? -> override? -> root -> path -> pattern -> SaveRule
//! ```
//!
//! Nothing is dropped silently: an entry that gives no rule is listed in
//! [`CloudRules::left_out`] with its reason.

use asobia_api::{CloudInfo, CloudRootOverride, CloudSaveFile};

use crate::ludusavi::Os;
use crate::rules::{RuleError, SaveRule};

/// The rule for Steam's own storage API: every cloud game may keep files
/// there.
pub const REMOTE_RULE: &str = "<root>/userdata/<storeUserId>/<storeGameId>/remote";

/// What one app's Steam Cloud setup gives.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CloudRules {
    /// The rules, each once, in the order of the entries (the storage API
    /// folder first).
    pub rules: Vec<SaveRule>,
    /// Entries that gave no rule, with the reason.
    pub left_out: Vec<LeftOut>,
}

impl CloudRules {
    /// True when some entry that applies here could not become a rule: the
    /// Steam layer does not know all the files Steam syncs.
    pub fn is_partial(&self) -> bool {
        self.left_out.iter().any(|l| l.reason.is_failure())
    }
}

/// A Steam Cloud entry that gave no rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftOut {
    /// The entry's position in `save_files` (`None`: the whole list).
    pub entry: Option<usize>,
    pub reason: LeftOutReason,
}

/// Why an entry gave no rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LeftOutReason {
    /// The entry is for other systems only. Not a failure.
    OtherPlatform,
    /// A root we have no folder for (`SteamCloudDocuments`, a new name).
    UnknownRoot,
    /// A `{...}` variable other than the two Steam ids.
    UnknownVariable,
    /// The text is not a rule we can scan (`..`, a drive letter).
    BadRule(RuleError),
    /// The rule would take a whole known folder (`<base>`).
    WholeFolder,
    /// The app lists more entries than the provider reads: none are known.
    TooManyEntries,
}

impl LeftOutReason {
    /// A machine word for logs and the window.
    pub fn key(&self) -> &'static str {
        match self {
            Self::OtherPlatform => "other_platform",
            Self::UnknownRoot => "unknown_root",
            Self::UnknownVariable => "unknown_variable",
            Self::BadRule(_) => "bad_rule",
            Self::WholeFolder => "whole_folder",
            Self::TooManyEntries => "too_many_entries",
        }
    }

    /// True when files Steam syncs here are left without a rule.
    pub fn is_failure(&self) -> bool {
        !matches!(self, Self::OtherPlatform)
    }
}

/// The rules of one app's Steam Cloud setup on a computer running `os`.
pub fn rules_for(cloud: &CloudInfo, os: &Os) -> CloudRules {
    let mut out = CloudRules::default();
    if cloud.store_cloud == Some(true)
        && let Ok(rule) = SaveRule::parse(REMOTE_RULE)
    {
        out.rules.push(rule);
    }
    if cloud.too_many_entries {
        out.left_out.push(LeftOut {
            entry: None,
            reason: LeftOutReason::TooManyEntries,
        });
    }
    for (i, file) in cloud.save_files.iter().enumerate() {
        match entry_rule(file, &cloud.root_overrides, os) {
            Ok(rule) => {
                if !out.rules.iter().any(|r| r.as_str() == rule.as_str()) {
                    out.rules.push(rule);
                }
            }
            Err(reason) => out.left_out.push(LeftOut {
                entry: Some(i),
                reason,
            }),
        }
    }
    out
}

/// One save file entry as a rule (the steps of the spec, in order).
fn entry_rule(
    file: &CloudSaveFile,
    overrides: &[CloudRootOverride],
    os: &Os,
) -> Result<SaveRule, LeftOutReason> {
    if !on_this_platform(&file.platforms, os) {
        return Err(LeftOutReason::OtherPlatform);
    }
    let mut root = file.root.as_str();
    let mut path = file.path.clone();
    let mut added = String::new();
    if let Some(over) = overrides
        .iter()
        .find(|o| o.root.eq_ignore_ascii_case(root) && override_applies(o, os))
    {
        if let Some(instead) = over.use_instead.as_deref().filter(|s| !s.is_empty()) {
            root = instead;
        }
        added = over.add_path.clone().unwrap_or_default();
        for (find, replace) in &over.path_transforms {
            if !find.is_empty() {
                path = path.replacen(find.as_str(), replace, 1);
            }
        }
    }
    let start = root_start(root).ok_or(LeftOutReason::UnknownRoot)?;
    let mut parts = vec![start.to_owned()];
    for piece in [added.as_str(), path.as_str()] {
        let piece = variables(piece)?;
        parts.extend(clean_parts(&piece));
    }
    let pattern = file.pattern.trim();
    if !(pattern.is_empty() || pattern == "*") {
        if file.recursive {
            parts.push("**".to_owned());
        }
        parts.extend(clean_parts(&variables(pattern)?));
    }
    // The entry's own parts must name something: a root such as
    // `<home>/Saved Games` is a known folder of every game too.
    let names_nothing = parts[1..]
        .iter()
        .all(|p| p.chars().all(|c| matches!(c, '*' | '?' | '.')));
    let rule = SaveRule::parse(&parts.join("/")).map_err(LeftOutReason::BadRule)?;
    if names_nothing || rule.takes_whole_folder() || rule.walks_shared_folder() {
        return Err(LeftOutReason::WholeFolder);
    }
    Ok(rule)
}

/// Steam's name for this computer's system.
fn steam_os(os: &Os) -> Option<&'static str> {
    match os {
        Os::Windows => Some("windows"),
        Os::Linux => Some("linux"),
        Os::Mac => Some("macos"),
        Os::Dos | Os::Other(_) => None,
    }
}

/// No list: every platform. Otherwise `all` or this system's name.
fn on_this_platform(platforms: &[String], os: &Os) -> bool {
    platforms.is_empty()
        || platforms.iter().any(|p| {
            p.eq_ignore_ascii_case("all") || steam_os(os).is_some_and(|s| p.eq_ignore_ascii_case(s))
        })
}

/// `oscompare` `=` (or none): on that system; `<>`: on every other one.
/// Anything else never applies.
fn override_applies(over: &CloudRootOverride, os: &Os) -> bool {
    let Some(here) = steam_os(os) else {
        return false;
    };
    let named = over.os.as_deref().unwrap_or_default();
    let same = named.eq_ignore_ascii_case(here);
    match over.os_compare.as_deref().map(str::trim) {
        None | Some("" | "=") => same,
        Some("<>" | "!=") => !named.is_empty() && !same,
        Some(_) => false,
    }
}

/// The start of a rule for one of Steam's roots (the spec's table).
fn root_start(root: &str) -> Option<&'static str> {
    const ROOTS: &[(&str, &str)] = &[
        ("gameinstall", "<base>"),
        ("WinMyDocuments", "<winDocuments>"),
        ("WinAppDataLocal", "<winLocalAppData>"),
        ("WinAppDataLocalLow", "<winLocalAppDataLow>"),
        ("WinAppDataRoaming", "<winAppData>"),
        ("WinSavedGames", "<home>/Saved Games"),
        ("WindowsHome", "<home>"),
        ("LinuxHome", "<home>"),
        ("MacHome", "<home>"),
        ("LinuxXdgDataHome", "<xdgData>"),
        ("LinuxXdgConfigHome", "<xdgConfig>"),
        ("MacAppSupport", "<home>/Library/Application Support"),
        ("MacDocuments", "<home>/Documents"),
    ];
    ROOTS
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(root.trim()))
        .map(|&(_, start)| start)
}

/// `{64BitSteamID}` and `{Steam3AccountID}` become `<storeUserId>`; any other
/// `{...}` refuses the entry. A `<` or `>` of the store's own text is left
/// for [`SaveRule::parse`] to refuse.
fn variables(text: &str) -> Result<String, LeftOutReason> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open..];
        let close = after.find('}').ok_or(LeftOutReason::UnknownVariable)?;
        let name = &after[1..close];
        if name.eq_ignore_ascii_case("64BitSteamID") || name.eq_ignore_ascii_case("Steam3AccountID")
        {
            out.push_str("<storeUserId>");
        } else {
            return Err(LeftOutReason::UnknownVariable);
        }
        rest = &after[close + 1..];
    }
    if rest.contains('}') {
        return Err(LeftOutReason::UnknownVariable);
    }
    out.push_str(rest);
    Ok(out)
}

/// The parts of a path written with `/` or `\`, without empty ones.
fn clean_parts(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(['/', '\\'])
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(root: &str, path: &str, pattern: &str) -> CloudSaveFile {
        CloudSaveFile {
            root: root.into(),
            path: path.into(),
            pattern: pattern.into(),
            ..CloudSaveFile::default()
        }
    }

    fn cloud(files: Vec<CloudSaveFile>) -> CloudInfo {
        CloudInfo {
            store_cloud: Some(true),
            save_files: files,
            ..CloudInfo::default()
        }
    }

    fn texts(rules: &CloudRules) -> Vec<&str> {
        rules.rules.iter().map(SaveRule::as_str).collect()
    }

    fn one(entry: CloudSaveFile) -> Result<String, LeftOutReason> {
        entry_rule(&entry, &[], &Os::Windows).map(|r| r.as_str().to_owned())
    }

    #[test]
    fn a_cloud_game_gets_the_storage_api_folder_first() {
        let rules = rules_for(&cloud(vec![]), &Os::Windows);
        assert_eq!(texts(&rules), [REMOTE_RULE]);
        assert!(!rules.is_partial());
        // No cloud, or not known: nothing.
        for store_cloud in [Some(false), None] {
            let info = CloudInfo {
                store_cloud,
                ..CloudInfo::default()
            };
            assert!(rules_for(&info, &Os::Windows).rules.is_empty());
        }
    }

    #[test]
    fn every_windows_root_has_its_placeholder() {
        let cases = [
            ("gameinstall", "<base>/saves/*.sav"),
            ("WinMyDocuments", "<winDocuments>/saves/*.sav"),
            ("winappdatalocal", "<winLocalAppData>/saves/*.sav"),
            ("WinAppDataLocalLow", "<winLocalAppDataLow>/saves/*.sav"),
            ("WinAppDataRoaming", "<winAppData>/saves/*.sav"),
            ("WinSavedGames", "<home>/Saved Games/saves/*.sav"),
            ("WindowsHome", "<home>/saves/*.sav"),
        ];
        for (root, want) in cases {
            assert_eq!(
                one(file(root, "saves", "*.sav")).as_deref(),
                Ok(want),
                "{root}"
            );
        }
        for root in ["SteamCloudDocuments", "Somewhere", ""] {
            assert_eq!(
                one(file(root, "saves", "*.sav")),
                Err(LeftOutReason::UnknownRoot)
            );
        }
    }

    #[test]
    fn paths_are_cleaned_and_steam_ids_become_the_user_id() {
        assert_eq!(
            one(file(
                "WinAppDataLocalLow",
                "\\Studio\\\\Game/{64BitSteamID}/",
                "*"
            ))
            .as_deref(),
            Ok("<winLocalAppDataLow>/Studio/Game/<storeUserId>")
        );
        assert_eq!(
            one(file("WinMyDocuments", "G/{steam3accountid}", "*.sav")).as_deref(),
            Ok("<winDocuments>/G/<storeUserId>/*.sav")
        );
        for bad in ["G/{username}", "G/{64BitSteamID", "G/}"] {
            assert_eq!(
                one(file("WinMyDocuments", bad, "*")),
                Err(LeftOutReason::UnknownVariable),
                "{bad}"
            );
        }
    }

    #[test]
    fn the_pattern_joins_the_path() {
        let mut deep = file("gameinstall", "saves", "*.sav");
        deep.recursive = true;
        assert_eq!(one(deep).as_deref(), Ok("<base>/saves/**/*.sav"));
        // `*` and an empty pattern take the folder; recursive changes nothing.
        let mut all = file("gameinstall", "saves", "*");
        all.recursive = true;
        assert_eq!(one(all).as_deref(), Ok("<base>/saves"));
        assert_eq!(
            one(file("gameinstall", "saves", "")).as_deref(),
            Ok("<base>/saves")
        );
        // No path: the pattern sits right in the root.
        assert_eq!(
            one(file("WinAppDataLocal", "", "game.cfg")).as_deref(),
            Ok("<winLocalAppData>/game.cfg")
        );
    }

    #[test]
    fn a_whole_known_folder_is_never_a_guessed_rule() {
        for entry in [
            file("gameinstall", "", "*"),
            file("WinMyDocuments", "/", ""),
            {
                let mut f = file("WinAppDataLocal", "", "*");
                f.recursive = true;
                f
            },
        ] {
            assert_eq!(one(entry), Err(LeftOutReason::WholeFolder));
        }
        // A pattern with a name of its own is fine, even at the top.
        assert!(one(file("gameinstall", "", "*.sav")).is_ok());
    }

    /// Red team: `*.*` is every file, and `<home>/Saved Games` (or Application
    /// Support, Documents on a Mac) is every game's folder. Such an entry would
    /// copy, and a restore put back or remove, other programs' files.
    #[test]
    fn every_file_of_a_shared_folder_is_a_whole_folder_too() {
        let recursive = |root: &str, path: &str, pattern: &str| {
            let mut f = file(root, path, pattern);
            f.recursive = true;
            f
        };
        for entry in [
            recursive("WindowsHome", "", "*.*"),
            recursive("gameinstall", "/", "*.*"),
            file("WinAppDataRoaming", "", "*.*"),
            file("WinSavedGames", "", "*"),
            recursive("WinSavedGames", "", "*.*"),
            recursive("MacAppSupport", "", "*"),
            file("MacDocuments", "/", "?*.*"),
        ] {
            assert_eq!(
                entry_rule(&entry, &[], &Os::Windows).map(|r| r.as_str().to_owned()),
                Err(LeftOutReason::WholeFolder),
                "{entry:?}"
            );
        }
        // A kind of file walked deep through a shared folder takes every
        // game's files there (author's decision 27.11.2026): dropped too.
        assert_eq!(
            one(recursive("WindowsHome", "", "*.sav")),
            Err(LeftOutReason::WholeFolder)
        );
        // A folder of its own is fine, walked deep or not.
        assert!(one(file("WinSavedGames", "Studio", "*.*")).is_ok());
        assert!(one(recursive("WindowsHome", "Studio", "*.sav")).is_ok());
    }

    #[test]
    fn rules_the_saves_engine_refuses_are_kept_with_the_reason() {
        for path in ["../Other", "C:/Saves", "a|b"] {
            assert!(
                matches!(
                    one(file("WinMyDocuments", path, "*")),
                    Err(LeftOutReason::BadRule(_))
                ),
                "{path}"
            );
        }
    }

    #[test]
    fn platforms_filter_entries() {
        let mut mac = file("MacAppSupport", "G", "*");
        mac.platforms = vec!["MacOS".into()];
        assert_eq!(one(mac.clone()), Err(LeftOutReason::OtherPlatform));
        assert_eq!(
            entry_rule(&mac, &[], &Os::Mac).map(|r| r.as_str().to_owned()),
            Ok("<home>/Library/Application Support/G".to_owned())
        );
        for platforms in [
            vec!["windows".into()],
            vec!["Linux".into(), "All".into()],
            vec![],
        ] {
            let mut f = file("WinMyDocuments", "G", "*");
            f.platforms = platforms;
            assert!(one(f).is_ok());
        }
        // Leaving an entry of another system out is not a gap.
        let rules = rules_for(&cloud(vec![mac]), &Os::Windows);
        assert_eq!(rules.left_out.len(), 1);
        assert!(!rules.is_partial());
    }

    #[test]
    fn an_override_for_this_system_moves_the_root() {
        let entry = file("MacAppSupport", "Studio/Game", "*.sav");
        let over = CloudRootOverride {
            root: "macappsupport".into(),
            os: Some("Windows".into()),
            os_compare: Some("=".into()),
            use_instead: Some("WinAppDataLocalLow".into()),
            add_path: Some("Extra\\Folder".into()),
            path_transforms: vec![
                ("Studio".into(), "studio".into()),
                (String::new(), "ignored".into()),
            ],
        };
        let rule = entry_rule(&entry, std::slice::from_ref(&over), &Os::Windows).unwrap();
        assert_eq!(
            rule.as_str(),
            "<winLocalAppDataLow>/Extra/Folder/studio/Game/*.sav"
        );
        // The override is for Windows: on Linux the entry keeps its root.
        let other = entry_rule(&entry, std::slice::from_ref(&over), &Os::Linux).unwrap();
        assert_eq!(
            other.as_str(),
            "<home>/Library/Application Support/Studio/Game/*.sav"
        );
    }

    #[test]
    fn override_comparisons() {
        let over = |os: &str, compare: Option<&str>| CloudRootOverride {
            root: "gameinstall".into(),
            os: Some(os.into()),
            os_compare: compare.map(str::to_owned),
            use_instead: Some("WinSavedGames".into()),
            ..CloudRootOverride::default()
        };
        let entry = file("gameinstall", "G", "*");
        let root_on_windows = |o: CloudRootOverride| {
            entry_rule(&entry, &[o], &Os::Windows)
                .map(|r| r.as_str().to_owned())
                .unwrap()
        };
        assert_eq!(
            root_on_windows(over("Windows", None)),
            "<home>/Saved Games/G"
        );
        assert_eq!(
            root_on_windows(over("windows", Some("="))),
            "<home>/Saved Games/G"
        );
        assert_eq!(
            root_on_windows(over("MacOS", Some("<>"))),
            "<home>/Saved Games/G"
        );
        assert_eq!(root_on_windows(over("Windows", Some("<>"))), "<base>/G");
        assert_eq!(root_on_windows(over("MacOS", Some("="))), "<base>/G");
        assert_eq!(root_on_windows(over("Windows", Some("~"))), "<base>/G");
    }

    #[test]
    fn rules_are_kept_once_and_gaps_are_reported() {
        let mut info = cloud(vec![
            file("WinMyDocuments", "G", "*"),
            file("WinMyDocuments", "G\\", ""),
            file("SteamCloudDocuments", "G", "*"),
        ]);
        let rules = rules_for(&info, &Os::Windows);
        assert_eq!(texts(&rules), [REMOTE_RULE, "<winDocuments>/G"]);
        assert_eq!(
            rules.left_out,
            [LeftOut {
                entry: Some(2),
                reason: LeftOutReason::UnknownRoot
            }]
        );
        assert!(rules.is_partial());
        info.save_files.clear();
        info.too_many_entries = true;
        let rules = rules_for(&info, &Os::Windows);
        assert_eq!(texts(&rules), [REMOTE_RULE]);
        assert!(rules.is_partial());
        assert_eq!(rules.left_out[0].reason.key(), "too_many_entries");
    }
}
