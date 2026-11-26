//! The computer's known folders as the save engine's placeholders (`<winAppData>`,
//! `<home>`, ...), for scans and restores. See `docs/spec/save-paths.md`.

use asobia_platform::KnownFolders;
use asobia_saves::{Anchor, NameCase, Placeholders};

/// The known folders of this computer, as placeholders.
pub fn this_computer() -> Placeholders {
    from_known_folders(&asobia_platform::known_folders())
}

/// The known folders as placeholders. A folder the OS has but cannot find now is marked
/// unavailable, so rules starting there make a snapshot incomplete instead of looking
/// like "no saves".
pub fn from_known_folders(known: &KnownFolders) -> Placeholders {
    let case = if known.names_ignore_case {
        NameCase::Insensitive
    } else {
        NameCase::Sensitive
    };
    let mut places = Placeholders::new(case);
    for name in known.missing() {
        if let Some(anchor) = Anchor::from_name(name) {
            places.set_unavailable(anchor);
        }
    }
    for (name, dir) in known.by_placeholder_name() {
        if let (Some(anchor), Some(dir)) = (Anchor::from_name(name), dir) {
            // The platform hands out only absolute paths, so this cannot
            // fail; if it ever did, rules using the folder would show up
            // as unresolved, which is the right outcome.
            let _ = places.set_folder(anchor, dir.clone());
        }
    }
    places
}
