//! Provider tests on a fake computer.
//!
//! The fake Epic is built from small hand-made files in `tests/fixtures/`
//! (never copies of real ones, which hold names and ids of someone's
//! library). It holds, on purpose:
//!
//! | What | Where |
//! |---|---|
//! | Epic data folder | `C:\ProgramData\Epic` |
//! | game `ThingApp`, installed | `D:\Games\Thing` (folder there) |
//! | DLC `ThingDlc` of `ThingApp` | `D:\Games\Thing` |
//! | Unreal Engine plugin `UEPluginThing` | `D:\Plugins\Thing` |
//! | the launcher | `C:\Program Files\Epic Games\Launcher\Portal\Binaries\Win64\EpicGamesLauncher.exe` |
//! | `LauncherInstalled.dat` | lists `ThingApp` and `UEPluginThing` |

mod catalog_tests;
mod hostile;
mod launch_tests;
mod loop_test;
mod owned_tests;
mod scan_tests;
mod v2_tests;

use asobia_api::fake_host::FakeHost;
use asobia_api::{HostOs, KnownDir};

pub(crate) const EPIC: &str = r"C:\ProgramData\Epic";
pub(crate) const MANIFESTS: &str = r"C:\ProgramData\Epic\EpicGamesLauncher\Data\Manifests";
pub(crate) const LAUNCHER: &str =
    r"C:\Program Files\Epic Games\Launcher\Portal\Binaries\Win64\EpicGamesLauncher.exe";

const GAME_ITEM: &str = include_str!("../../tests/fixtures/A1B2C3D4.item");
const DLC_ITEM: &str = include_str!("../../tests/fixtures/E5F6A7B8.item");
const PLUGIN_ITEM: &str = include_str!("../../tests/fixtures/C9D0E1F2.item");
const INSTALLED_DAT: &str = include_str!("../../tests/fixtures/LauncherInstalled.dat");

/// The fake Windows computer with the fake Epic launcher.
pub(crate) fn windows_host() -> FakeHost {
    let mut host = FakeHost::new(HostOs::Windows);
    host.set_known_dir(KnownDir::ProgramFilesX86, r"C:\Program Files (x86)");
    host.set_known_dir(KnownDir::ProgramFiles, r"C:\Program Files");
    host.set_known_dir(KnownDir::ProgramData, r"C:\ProgramData");
    host.add_file(&format!(r"{MANIFESTS}\A1B2C3D4.item"), GAME_ITEM);
    host.add_file(&format!(r"{MANIFESTS}\E5F6A7B8.item"), DLC_ITEM);
    host.add_file(&format!(r"{MANIFESTS}\C9D0E1F2.item"), PLUGIN_ITEM);
    host.add_file(
        &format!(r"{EPIC}\UnrealEngineLauncher\LauncherInstalled.dat"),
        INSTALLED_DAT,
    );
    host.add_dir(r"D:\Games\Thing");
    host.add_dir(r"D:\Plugins\Thing");
    host.add_file(LAUNCHER, b"MZ".to_vec());
    host
}

/// The game manifest with one edit made, as JSON text.
pub(crate) fn game_item_with(edit: impl FnOnce(&mut serde_json::Value)) -> String {
    let mut value: serde_json::Value = serde_json::from_str(GAME_ITEM).unwrap();
    edit(&mut value);
    value.to_string()
}
