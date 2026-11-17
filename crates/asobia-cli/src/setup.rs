//! Where things are: the Asobia data folder, the vault, the known folders
//! of this computer, and this device's id. See `docs/cli.md`, "Where
//! things live".

use std::path::{Path, PathBuf};

use asobia_platform::KnownFolders;
use asobia_saves::{Anchor, NameCase, Placeholders, Vault};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::args::Args;
use crate::files;
use crate::outcome::{Fail, describe};

const VAULT_ENV: &str = "ASOBIA_VAULT";
const DATA_ENV: &str = "ASOBIA_DATA_DIR";
const VAULT_FOLDER: &str = "vault";
const DEVICE_FILE: &str = "device.json";
/// The marker every vault has (`docs/spec/vault-format.md`).
const VAULT_MARKER: &str = "VAULT";

/// The places one run of the command line works with.
pub struct Setup {
    data_dir: PathBuf,
    vault_dir: PathBuf,
    /// The known folders, with `--folder` overrides applied.
    places: Placeholders,
    /// The options and variables that moved a place away from its
    /// default, for hints (`--data`, `ASOBIA_VAULT`, ...).
    moved_by: Vec<&'static str>,
    /// `--rule` and `--exclude`, if given.
    rules_from: Vec<&'static str>,
}

impl Setup {
    /// Reads `--data`, `--vault`, `--folder` and their environment
    /// variables, and asks the OS for the known folders.
    ///
    /// Options beat variables: `--data` alone puts the vault in the data
    /// folder given, whatever `ASOBIA_VAULT` says.
    pub fn from_args(args: &Args) -> Result<Setup, Fail> {
        let mut moved_by = Vec::new();
        let data_option = option_dir(args, "--data")?;
        let vault_option = option_dir(args, "--vault")?;
        let data_dir = match (data_option, env_dir(DATA_ENV)?) {
            (Some(dir), _) => {
                moved_by.push("--data");
                dir
            }
            (None, Some(dir)) => {
                moved_by.push(DATA_ENV);
                dir
            }
            (None, None) => asobia_platform::asobia_data_dir().ok_or_else(|| {
                Fail::error("this computer does not say where its local app data is; use --data")
            })?,
        };
        let vault_dir = match vault_option {
            Some(dir) => {
                moved_by.push("--vault");
                dir
            }
            None if args.value("--data").is_some() => data_dir.join(VAULT_FOLDER),
            None => match env_dir(VAULT_ENV)? {
                Some(dir) => {
                    moved_by.push(VAULT_ENV);
                    dir
                }
                None => data_dir.join(VAULT_FOLDER),
            },
        };
        let mut places = placeholders(&asobia_platform::known_folders());
        for text in args.values("--folder") {
            let (anchor, dir) = folder_override(text)?;
            places
                .set_folder(anchor, dir)
                .map_err(|_| Fail::Usage(format!("--folder {}: not a folder", anchor.name())))?;
        }
        if !args.values("--folder").is_empty() {
            moved_by.push("--folder");
        }
        let rules_from = ["--rule", "--exclude"]
            .into_iter()
            .filter(|flag| !args.values(flag).is_empty())
            .collect();
        Ok(Setup {
            data_dir,
            vault_dir,
            places,
            moved_by,
            rules_from,
        })
    }

    /// The known folders as placeholders, for scans and restores.
    pub fn places(&self) -> &Placeholders {
        &self.places
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn vault_dir(&self) -> &Path {
        &self.vault_dir
    }

    /// Folders a scan must never enter, even if a rule points there.
    pub fn never_enter(&self) -> Vec<PathBuf> {
        vec![self.vault_dir.clone(), self.data_dir.clone()]
    }

    /// A command to suggest, with a reminder of the options it needs. The
    /// options' values are not repeated: they are folders, which may hold
    /// the user's name.
    pub fn hint(&self, command: &str, needs_rules: bool) -> String {
        let mut same: Vec<&str> = self.moved_by.clone();
        if needs_rules {
            same.extend(&self.rules_from);
        }
        match same.as_slice() {
            [] => format!("`{command}`"),
            [one] => format!("`{command}` with the same {one} as this command"),
            [rest @ .., last] => format!(
                "`{command}` with the same {} and {last} as this command",
                rest.join(", ")
            ),
        }
    }

    /// A folder as it may be shown: in placeholder form
    /// (`<winLocalAppData>/Asobia/vault`) when a known folder holds it.
    /// Otherwise it is not shown at all: the path could hold the user's
    /// name.
    pub fn shown(&self, dir: &Path) -> String {
        match self.places.rule_for_folder(dir) {
            Some(rule) => rule.to_string(),
            None => "a folder outside the known folders (set by an option)".to_owned(),
        }
    }

    pub fn has_vault(&self) -> bool {
        self.vault_dir.join(VAULT_MARKER).is_file()
    }

    /// Opens the vault, which must exist already.
    pub fn open_vault(&self) -> Result<Vault, Fail> {
        if !self.has_vault() {
            return Err(Fail::error(format!(
                "there is no vault in {} yet; {} makes one",
                self.shown(&self.vault_dir),
                self.hint("asobia saves snapshot <game>", false)
            )));
        }
        Ok(Vault::open(&self.vault_dir)?)
    }

    /// Opens the vault, creating it if the folder is empty or missing.
    pub fn open_or_create_vault(&self) -> Result<Vault, Fail> {
        Ok(Vault::open_or_create(&self.vault_dir)?)
    }

    /// The id of this device, the one its snapshots carry. Made and saved
    /// in the data folder on first use.
    pub fn device_id(&self) -> Result<Uuid, Fail> {
        if let Some(id) = self.existing_device_id()? {
            return Ok(id);
        }
        let id = Uuid::now_v7();
        if files::create(&self.data_dir, DEVICE_FILE, &Device { id })? {
            return Ok(id);
        }
        // Another run made it a moment ago: use that one.
        self.existing_device_id()?
            .ok_or_else(|| Fail::error(format!("{DEVICE_FILE} vanished while being read")))
    }

    /// This device's id if it has one already; never makes one.
    pub fn existing_device_id(&self) -> Result<Option<Uuid>, Fail> {
        Ok(files::read::<Device>(&self.data_dir, DEVICE_FILE)
            .map_err(|e| {
                Fail::error(format!(
                    "{}; move it away to get a new device id",
                    e.message()
                ))
            })?
            .map(|d| d.id))
    }
}

#[derive(Serialize, Deserialize)]
struct Device {
    id: Uuid,
}

/// A folder given as an option. Empty is a mistake, not "the default".
fn option_dir(args: &Args, flag: &str) -> Result<Option<PathBuf>, Fail> {
    match args.value(flag) {
        None => Ok(None),
        Some("") => Err(Fail::Usage(format!("{flag} needs a folder"))),
        Some(text) => absolute(text, flag).map(Some),
    }
}

/// A folder from an environment variable. Empty counts as not set.
fn env_dir(var: &str) -> Result<Option<PathBuf>, Fail> {
    match std::env::var_os(var) {
        Some(value) if !value.is_empty() => absolute(value, var).map(Some),
        _ => Ok(None),
    }
}

/// Relative folders are taken from the current folder.
fn absolute(dir: impl AsRef<Path>, from: &str) -> Result<PathBuf, Fail> {
    std::path::absolute(dir.as_ref()).map_err(|e| Fail::Usage(format!("{from}: {}", describe(&e))))
}

/// `--folder winAppData=<dir>`: one known folder set by hand.
fn folder_override(text: &str) -> Result<(Anchor, PathBuf), Fail> {
    let bad = || Fail::Usage("--folder needs <name>=<folder>, such as winAppData=<folder>".into());
    let (name, dir) = text.split_once('=').ok_or_else(bad)?;
    if dir.is_empty() {
        return Err(bad());
    }
    let anchor = Anchor::from_name(name)
        .filter(|a| !matches!(a, Anchor::Root | Anchor::Base))
        .ok_or_else(|| Fail::Usage(format!("--folder: <{name}> is not a known folder")))?;
    Ok((anchor, absolute(dir, "--folder")?))
}

/// The computer's known folders as placeholders. A folder the OS has but
/// cannot find now is marked unavailable, so rules starting there make a
/// snapshot incomplete instead of looking like "no saves".
fn placeholders(known: &KnownFolders) -> Placeholders {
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
