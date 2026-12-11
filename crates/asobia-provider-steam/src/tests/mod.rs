//! Provider tests on a fake computer.
//!
//! The fake Steam is built from small hand-made files in
//! `tests/fixtures/windows/` (never copies of real ones) plus an
//! `appinfo.vdf` written by `appinfo::writer` (or the same apps as v42
//! shards, [`windows_host_with_shards`]). It holds, on purpose:
//!
//! | What | Where |
//! |---|---|
//! | Steam folder, library 0 | `C:\Program Files (x86)\Steam` (registry spells it in lower case with `/`) |
//! | library 1 | `D:\SteamLibrary` |
//! | library 2, not plugged in | `E:\Unplugged`, lists apps 50 and 60 |
//! | game 10, installed, with pictures and Steam Cloud | library 0 (which lists it), and a leftover manifest in library 1 without a game folder |
//! | redistributables 228980 (type `Config`) | library 0 |
//! | game 20 with a Cyrillic name | library 1 |
//! | tool 40, updating (`StateFlags` 1026) | library 1 |
//! | manifest 98 with `installdir` `..\..\Windows` | library 0 |
//! | manifest 99 cut off in the middle | library 0 |
//! | DLC 30 of game 20 | appinfo only |
//! | game 70, tool 80: not installed, played on account 1002 | pictures, account 1002's `localconfig.vdf` |
//! | app 90: in 1002's `localconfig.vdf` without play time, unknown to appinfo | |
//! | accounts 1001 (folder, play time), 1002 (folder, most recent, play time), 1003 (login only) | |

mod hostile;
mod install_folder_tests;
mod launch_tests;
mod loop_test;
mod scan_tests;

use std::path::Path;

use asobia_api::fake_host::FakeHost;
use asobia_api::{HostOs, KnownDir, RegistryValue};

use crate::appinfo::writer::{
    Node, Record, app, file, shards, with_cloud, with_common, with_parent,
};
use crate::locate::steam_path_key;

pub(crate) const STEAM: &str = r"C:\Program Files (x86)\Steam";
pub(crate) const LIBRARY_D: &str = r"D:\SteamLibrary";

/// The fake Windows computer with the fake Steam.
pub(crate) fn windows_host() -> FakeHost {
    let mut host = FakeHost::new(HostOs::Windows);
    host.set_known_dir(KnownDir::ProgramFilesX86, r"C:\Program Files (x86)");
    host.set_known_dir(KnownDir::ProgramFiles, r"C:\Program Files");
    host.set_registry(
        &steam_path_key(),
        RegistryValue::String("c:/program files (x86)/steam".into()),
    );
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/windows");
    load_tree(&mut host, &fixtures.join("steam"), STEAM);
    load_tree(&mut host, &fixtures.join("library-d"), LIBRARY_D);
    host.add_file(&format!(r"{STEAM}\appcache\appinfo.vdf"), appinfo_file(41));
    host
}

/// The apps of the fake appinfo: kinds for everything the fixtures
/// mention.
pub(crate) fn appinfo_records() -> Vec<Record> {
    vec![
        with_art(with_cloud(app(10, "Game Ten (appinfo)", "Game"), 100_000)),
        app(20, "Game Twenty (appinfo)", "game"),
        with_parent(app(30, "Twenty Soundtrack", "DLC"), Node::Str("20".into())),
        app(40, "Proton Something", "Tool"),
        app(50, "Game Fifty", "Game"),
        app(70, "Game Seventy", "Game"),
        app(80, "Some SDK", "Tool"),
        app(228_980, "Steamworks Common Redistributables", "Config"),
    ]
}

/// Game Ten's store art: a hashed cover, a logo set at the centre with its
/// box as text and as a number, the community icon.
fn with_art(record: Record) -> Record {
    let one = |file: &str| {
        Node::Obj(vec![(
            "image".into(),
            Node::Obj(vec![("english".into(), Node::Str(file.into()))]),
        )])
    };
    let mut logo = one("logo.png");
    if let Node::Obj(pairs) = &mut logo {
        pairs.push((
            "logo_position".into(),
            Node::Obj(vec![
                ("pinned_position".into(), Node::Str("CenterCenter".into())),
                ("width_pct".into(), Node::Str("44.5".into())),
                ("height_pct".into(), Node::I32(60)),
            ]),
        ));
    }
    with_common(
        record,
        vec![
            (
                "library_assets_full",
                Node::Obj(vec![
                    (
                        "library_capsule".into(),
                        one("0123456789abcdef0123456789abcdef01234567/library_600x900.jpg"),
                    ),
                    ("library_logo".into(), logo),
                ]),
            ),
            (
                "icon",
                Node::Str("f568912870a4684f9ec76277a1a404dda6bab213".into()),
            ),
        ],
    )
}

/// The fake appinfo as the single file, version 40 or 41.
pub(crate) fn appinfo_file(version: u32) -> Vec<u8> {
    file(version, &appinfo_records())
}

/// The fake Windows computer with the same appinfo as v42 shards in
/// `appcache\appinfo\` instead of `appinfo.vdf`.
pub(crate) fn windows_host_with_shards() -> FakeHost {
    let mut host = windows_host();
    host.remove(&format!(r"{STEAM}\appcache\appinfo.vdf"));
    for (name, bytes) in shards(&appinfo_records()) {
        host.add_file(&format!(r"{STEAM}\appcache\appinfo\{name}"), bytes);
    }
    host
}

/// Copies a fixture folder into the fake host under `to`.
fn load_tree(host: &mut FakeHost, from: &Path, to: &str) {
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().into_string().unwrap();
        let target = format!(r"{to}\{name}");
        if entry.file_type().unwrap().is_dir() {
            host.add_dir(&target);
            load_tree(host, &entry.path(), &target);
        } else if name != ".keep" {
            host.add_file(&target, std::fs::read(entry.path()).unwrap());
        }
    }
}
