//! One install manifest, `Manifests/<hash>.item`: plain JSON the Epic
//! launcher writes for every install (games, DLC, engine installs,
//! Unreal Engine plugins, Fab assets).
//!
//! The file is read through `serde_json::Value` and every field is picked
//! out with its type checked, so a field of the wrong type is a missing
//! field and never an error. Only two things make a manifest unusable: it
//! is not a JSON object, or its `AppName` or `InstallLocation` cannot be
//! trusted.
//!
//! Fields used (names as the launcher writes them; format checked against
//! legendary's `models/egl.py` and one real file in December 2026):
//!
//! | Field | Used as |
//! |---|---|
//! | `AppName` | the game's id (`external_id`); also goes into the launch URL, so strictly checked |
//! | `DisplayName` | title |
//! | `AppVersionString` | build |
//! | `InstallLocation` | the install folder |
//! | `InstallSize` | size on disk |
//! | `LaunchExecutable` | the program, relative to the folder (not needed to launch: the launcher starts it) |
//! | `CatalogNamespace`, `CatalogItemId` | the other two parts of the launch URL |
//! | `MainGameAppName` | empty for a base game; the base game's `AppName` for DLC |
//! | `AppCategories`, `CompatibleApps`, `bIsFab` | what kind of thing it is |
//! | `bIsIncompleteInstall`, `bNeedsValidation` | not ready to play |

use asobia_api::{AppKind, HostOs, HostPath};
use serde_json::{Map, Value};

use crate::limits::{MAX_ID_CHARS, MAX_LIST_ENTRIES, MAX_TEXT_CHARS};
use crate::names::{is_epic_id, is_format_char, is_safe_folder_path, is_safe_relative_path};

/// One installed entry of the Epic launcher, as read from its manifest and
/// checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledGame {
    /// `AppName`: the id inside Epic. Checked to be safe in a URL.
    pub app_name: String,
    /// `DisplayName`, cleaned of control characters.
    pub title: Option<String>,
    /// `AppVersionString`.
    pub version: Option<String>,
    /// `InstallLocation`: a checked local absolute path. Whether the folder
    /// exists is the scan's business.
    pub install_location: HostPath,
    /// `LaunchExecutable`, relative to the install folder, if it is a safe
    /// path. The launcher starts the program itself; this is kept for
    /// showing and for a later launch without the launcher.
    pub launch_executable: Option<String>,
    /// `CatalogNamespace`, if it is a valid id.
    pub catalog_namespace: Option<String>,
    /// `CatalogItemId`, if it is a valid id.
    pub catalog_item_id: Option<String>,
    /// For DLC: the `AppName` of the game it belongs to.
    pub main_game: Option<String>,
    pub kind: AppKind,
    /// `bIsIncompleteInstall` or `bNeedsValidation`: files are downloading,
    /// updating or broken.
    pub incomplete: bool,
    pub size_bytes: Option<u64>,
}

/// Why a manifest gave nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ItemError {
    /// Not JSON, or not an object.
    Malformed,
    /// `AppName` missing or not a plain id.
    BadAppName,
    /// `InstallLocation` missing.
    NoInstallLocation,
    /// `InstallLocation` is a network share, a device, a relative path or
    /// has odd parts.
    RefusedInstallLocation,
}

/// Reads a manifest. `os` is the system of the host: paths must be local
/// and absolute there.
pub(crate) fn parse_item(bytes: &[u8], os: HostOs) -> Result<InstalledGame, ItemError> {
    // Windows programs sometimes write a byte-order mark.
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let value: Value = serde_json::from_slice(bytes).map_err(|_| ItemError::Malformed)?;
    let Value::Object(object) = value else {
        return Err(ItemError::Malformed);
    };

    let app_name = text_of(&object, "AppName").ok_or(ItemError::BadAppName)?;
    if !is_epic_id(app_name) {
        return Err(ItemError::BadAppName);
    }
    let location = text_of(&object, "InstallLocation")
        .filter(|l| !l.is_empty())
        .ok_or(ItemError::NoInstallLocation)?;
    let install_location = HostPath::new(location);
    if !is_safe_folder_path(&install_location, os) {
        return Err(ItemError::RefusedInstallLocation);
    }

    let categories = string_list(&object, "AppCategories");
    let compatible = string_list(&object, "CompatibleApps");
    let main_game = text_of(&object, "MainGameAppName")
        .filter(|name| !name.is_empty())
        .map(str::to_owned);
    let kind = classify(
        app_name,
        main_game.as_deref(),
        &categories,
        &compatible,
        bool_of(&object, "bIsFab"),
    );

    Ok(InstalledGame {
        app_name: app_name.to_owned(),
        title: text_of(&object, "DisplayName").and_then(clean_text),
        version: text_of(&object, "AppVersionString").and_then(clean_text),
        install_location,
        launch_executable: text_of(&object, "LaunchExecutable")
            .filter(|exe| is_safe_relative_path(exe))
            .map(str::to_owned),
        catalog_namespace: id_of(&object, "CatalogNamespace"),
        catalog_item_id: id_of(&object, "CatalogItemId"),
        main_game: main_game.filter(|name| is_epic_id(name)),
        kind,
        incomplete: bool_of(&object, "bIsIncompleteInstall")
            || bool_of(&object, "bNeedsValidation"),
        size_bytes: object.get("InstallSize").and_then(Value::as_u64),
    })
}

/// What an old manifest the new launcher keeps from its import
/// (`import-scan/v1-items/<installationId>.item`, the same format) still
/// tells about an install its own list names: the title, the kind and the
/// size, which the new list does not carry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ItemHints {
    pub(crate) title: Option<String>,
    /// `None` when the manifest says nothing that tells (`Unknown`).
    pub(crate) kind: Option<AppKind>,
    pub(crate) size_bytes: Option<u64>,
}

/// The hints of an old manifest, only when its `AppName` is `app_name`: a
/// file left from another install says nothing about this one.
pub(crate) fn parse_hints(bytes: &[u8], app_name: &str) -> Option<ItemHints> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let Ok(Value::Object(object)) = serde_json::from_slice::<Value>(bytes) else {
        return None;
    };
    if text_of(&object, "AppName") != Some(app_name) {
        return None;
    }
    let main_game = text_of(&object, "MainGameAppName").filter(|name| !name.is_empty());
    let kind = classify(
        app_name,
        main_game,
        &string_list(&object, "AppCategories"),
        &string_list(&object, "CompatibleApps"),
        bool_of(&object, "bIsFab"),
    );
    Some(ItemHints {
        title: text_of(&object, "DisplayName").and_then(clean_text),
        kind: (kind != AppKind::Unknown).then_some(kind),
        size_bytes: object.get("InstallSize").and_then(Value::as_u64),
    })
}

/// What a manifest is.
///
/// - DLC: it names a main game other than itself.
/// - Fab assets (`bIsFab`): packs for engine users, nothing to play.
/// - Unreal Engine plugins and engine installs: category `plugins` or
///   `engines`, or compatible only with `UE_` engines (matched in lower
///   case, as the lists are) (Playnite filters
///   on the same two things).
/// - Games: category `games`.
/// - A bare `applications` or `software` category: an application.
/// - Anything else, or no category: unknown. The library shows only games
///   and demos, so a game with no category would not show. The spec lists
///   this as a known limit.
fn classify(
    app_name: &str,
    main_game: Option<&str>,
    categories: &[String],
    compatible: &[String],
    is_fab: bool,
) -> AppKind {
    let has = |word: &str| categories.iter().any(|c| c == word);
    if main_game.is_some_and(|main| main != app_name) {
        AppKind::Dlc
    } else if is_fab {
        AppKind::Other
    } else if has("plugins")
        || has("engines")
        || (!compatible.is_empty() && compatible.iter().all(|c| c.starts_with("ue_")))
    {
        AppKind::Tool
    } else if has("games") {
        AppKind::Game
    } else if has("applications") || has("software") {
        AppKind::Application
    } else {
        AppKind::Unknown
    }
}

/// A string field, as it is. A field of another type is not there.
fn text_of<'a>(object: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    object.get(key).and_then(Value::as_str)
}

/// A string field that is a valid id.
fn id_of(object: &Map<String, Value>, key: &str) -> Option<String> {
    text_of(object, key)
        .filter(|id| is_epic_id(id))
        .map(str::to_owned)
}

fn bool_of(object: &Map<String, Value>, key: &str) -> bool {
    object.get(key).and_then(Value::as_bool).unwrap_or(false)
}

/// The first few strings of a list field, in lower case, each cut short.
fn string_list(object: &Map<String, Value>, key: &str) -> Vec<String> {
    object
        .get(key)
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .take(MAX_LIST_ENTRIES)
                .map(|s| {
                    s.chars()
                        .take(MAX_ID_CHARS)
                        .collect::<String>()
                        .to_lowercase()
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Text for showing: no control or invisible format characters (a title
/// that says `exe.txt` right-to-left must not fool the window), trimmed,
/// cut at [`MAX_TEXT_CHARS`]. `None` if nothing is left.
pub(crate) fn clean_text(text: &str) -> Option<String> {
    let cleaned: String = text
        .chars()
        .filter(|c| !c.is_control() && !is_format_char(*c))
        .take(MAX_TEXT_CHARS)
        .collect();
    let cleaned = cleaned.trim();
    (!cleaned.is_empty()).then(|| cleaned.to_owned())
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn game_json() -> Value {
        json!({
            "FormatVersion": 0,
            "bIsIncompleteInstall": false,
            "LaunchCommand": "",
            "LaunchExecutable": "Game/Binaries/Win64/Game.exe",
            "ManifestLocation": "D:/Games/Thing/.egstore",
            "bIsApplication": true,
            "bIsExecutable": true,
            "bIsManaged": false,
            "bNeedsValidation": false,
            "bRequiresAuth": true,
            "bCanRunOffline": true,
            "AppCategories": ["games", "applications"],
            "CompatibleApps": [],
            "DisplayName": "Thing",
            "InstallationGuid": "00000000000000000000000000000001",
            "InstallLocation": r"D:\Games\Thing",
            "InstallSize": 123456,
            "MainWindowProcessName": "",
            "MandatoryAppFolderName": "Thing",
            "CatalogNamespace": "0123456789abcdef0123456789abcdef",
            "CatalogItemId": "fedcba9876543210fedcba9876543210",
            "AppName": "ThingApp",
            "AppVersionString": "1.2.3",
            "MainGameAppName": ""
        })
    }

    fn parse(value: &Value) -> Result<InstalledGame, ItemError> {
        parse_item(value.to_string().as_bytes(), HostOs::Windows)
    }

    #[test]
    fn a_real_looking_manifest_is_read() {
        let game = parse(&game_json()).unwrap();
        assert_eq!(game.app_name, "ThingApp");
        assert_eq!(game.title.as_deref(), Some("Thing"));
        assert_eq!(game.version.as_deref(), Some("1.2.3"));
        assert_eq!(game.install_location.as_str(), r"D:\Games\Thing");
        assert_eq!(
            game.launch_executable.as_deref(),
            Some("Game/Binaries/Win64/Game.exe")
        );
        assert_eq!(game.kind, AppKind::Game);
        assert!(!game.incomplete);
        assert_eq!(game.size_bytes, Some(123_456));
        assert_eq!(game.main_game, None);
        assert!(game.catalog_namespace.is_some() && game.catalog_item_id.is_some());
    }

    #[test]
    fn a_byte_order_mark_is_fine() {
        let mut bytes = b"\xEF\xBB\xBF".to_vec();
        bytes.extend(game_json().to_string().as_bytes());
        assert!(parse_item(&bytes, HostOs::Windows).is_ok());
    }

    #[test]
    fn the_kinds() {
        let kind = |edit: &dyn Fn(&mut Value)| {
            let mut value = game_json();
            edit(&mut value);
            parse(&value).unwrap().kind
        };
        assert_eq!(
            kind(&|v| {
                v["MainGameAppName"] = json!("OtherApp");
            }),
            AppKind::Dlc
        );
        assert_eq!(
            kind(&|v| {
                v["MainGameAppName"] = json!("ThingApp");
            }),
            AppKind::Game,
            "a game that names itself is not DLC"
        );
        assert_eq!(
            kind(&|v| {
                v["AppCategories"] = json!(["plugins", "plugins/engine"]);
            }),
            AppKind::Tool
        );
        assert_eq!(
            kind(&|v| {
                v["AppCategories"] = json!([]);
                v["CompatibleApps"] = json!(["UE_5.3", "UE_5.4"]);
            }),
            AppKind::Tool
        );
        assert_eq!(
            kind(&|v| {
                v["bIsFab"] = json!(true);
            }),
            AppKind::Other
        );
        assert_eq!(
            kind(&|v| {
                v["AppCategories"] = json!(["applications"]);
            }),
            AppKind::Application
        );
        assert_eq!(
            kind(&|v| {
                v["AppCategories"] = json!(["Games"]);
            }),
            AppKind::Game,
            "case does not matter"
        );
        assert_eq!(
            kind(&|v| {
                v["AppCategories"] = json!(7);
            }),
            AppKind::Unknown
        );
    }

    #[test]
    fn incomplete_installs_are_marked() {
        for key in ["bIsIncompleteInstall", "bNeedsValidation"] {
            let mut value = game_json();
            value[key] = json!(true);
            assert!(parse(&value).unwrap().incomplete, "{key}");
        }
    }

    #[test]
    fn fields_of_the_wrong_type_are_just_missing() {
        let mut value = game_json();
        value["DisplayName"] = json!(5);
        value["InstallSize"] = json!("big");
        value["bNeedsValidation"] = json!("yes");
        value["CatalogItemId"] = json!(["x"]);
        value["LaunchExecutable"] = json!(null);
        let game = parse(&value).unwrap();
        assert_eq!(game.title, None);
        assert_eq!(game.size_bytes, None);
        assert!(!game.incomplete);
        assert_eq!(game.catalog_item_id, None);
        assert_eq!(game.launch_executable, None);
    }

    #[test]
    fn untrusted_manifests_are_refused() {
        let with = |key: &str, new: Value| {
            let mut value = game_json();
            value[key] = new;
            parse(&value)
        };
        assert_eq!(with("AppName", json!("a b")), Err(ItemError::BadAppName));
        assert_eq!(with("AppName", json!("a%3Ab")), Err(ItemError::BadAppName));
        assert_eq!(with("AppName", json!(1)), Err(ItemError::BadAppName));
        assert_eq!(with("AppName", json!("")), Err(ItemError::BadAppName));
        assert_eq!(
            with("InstallLocation", json!("")),
            Err(ItemError::NoInstallLocation)
        );
        assert_eq!(
            with("InstallLocation", json!(null)),
            Err(ItemError::NoInstallLocation)
        );
        for bad in [
            r"\\attacker\share\Game",
            r"\\?\C:\Games\Thing",
            r"Games\Thing",
            r"D:\Games\..\..\Windows",
            r"D:\Games\NUL",
        ] {
            assert_eq!(
                with("InstallLocation", json!(bad)),
                Err(ItemError::RefusedInstallLocation),
                "{bad}"
            );
        }
        for bad in [
            &b"[]"[..],
            b"7",
            b"null",
            b"",
            b"{",
            b"\xff\xfe",
            b"{\"a\":",
        ] {
            assert_eq!(
                parse_item(bad, HostOs::Windows),
                Err(ItemError::Malformed),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn odd_values_are_dropped_not_trusted() {
        let mut value = game_json();
        value["LaunchExecutable"] = json!(r"..\..\Windows\notepad.exe");
        value["CatalogNamespace"] = json!("a&b");
        value["MainGameAppName"] = json!("x y");
        value["DisplayName"] = json!("  Th\u{202E}in\u{0}g  ");
        let game = parse(&value).unwrap();
        assert_eq!(game.launch_executable, None);
        assert_eq!(game.catalog_namespace, None);
        assert_eq!(game.main_game, None);
        assert_eq!(game.title.as_deref(), Some("Thing"));
    }

    #[test]
    fn a_very_long_title_is_cut() {
        let mut value = game_json();
        value["DisplayName"] = json!("x".repeat(100_000));
        let title = parse(&value).unwrap().title.unwrap();
        assert_eq!(title.chars().count(), MAX_TEXT_CHARS);
    }

    #[test]
    fn hints_come_only_from_the_manifest_of_that_app() {
        let bytes = game_json().to_string();
        let hints = parse_hints(bytes.as_bytes(), "ThingApp").unwrap();
        assert_eq!(hints.title.as_deref(), Some("Thing"));
        assert_eq!(hints.kind, Some(AppKind::Game));
        assert_eq!(hints.size_bytes, Some(123_456));
        assert_eq!(parse_hints(bytes.as_bytes(), "OtherApp"), None);
        assert_eq!(parse_hints(b"{", "ThingApp"), None);
        let mut value = game_json();
        value["AppCategories"] = json!([]);
        // An odd install location does not matter here: nothing is opened from it.
        value["InstallLocation"] = json!(r"\\attacker\share");
        let hints = parse_hints(value.to_string().as_bytes(), "ThingApp").unwrap();
        assert_eq!(hints.kind, None, "no category says nothing");
        value["MainGameAppName"] = json!("OtherApp");
        let hints = parse_hints(value.to_string().as_bytes(), "ThingApp").unwrap();
        assert_eq!(hints.kind, Some(AppKind::Dlc));
    }

    #[test]
    fn deep_nesting_does_not_overflow_the_stack() {
        let deep = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
        assert_eq!(
            parse_item(deep.as_bytes(), HostOs::Windows),
            Err(ItemError::Malformed)
        );
        let deep_in_field = format!(
            r#"{{"AppName":"a","InstallLocation":"D:\\g","X":{}{}}}"#,
            "[".repeat(100_000),
            "]".repeat(100_000)
        );
        assert_eq!(
            parse_item(deep_in_field.as_bytes(), HostOs::Windows),
            Err(ItemError::Malformed)
        );
    }
}
