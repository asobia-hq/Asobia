//! Where things are: the Asobia data folder, the vault, the known folders
//! of this computer, and this device's id. See `docs/cli.md`, "Where
//! things live".

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use asobia_platform::KnownFolders;
use asobia_saves::{Anchor, NameCase, Placeholders, Vault};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::args::Args;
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
}

impl Setup {
    /// Reads `--data`, `--vault`, `--folder` and their environment
    /// variables, and asks the OS for the known folders.
    pub fn from_args(args: &Args) -> Result<Setup, Fail> {
        let data_dir = match chosen(args.value("--data"), DATA_ENV)? {
            Some(dir) => dir,
            None => asobia_platform::asobia_data_dir().ok_or_else(|| {
                Fail::error("this computer does not say where its local app data is; use --data")
            })?,
        };
        let vault_dir = match chosen(args.value("--vault"), VAULT_ENV)? {
            Some(dir) => dir,
            None => data_dir.join(VAULT_FOLDER),
        };
        let mut places = placeholders(&asobia_platform::known_folders());
        for text in args.values("--folder") {
            let (anchor, dir) = folder_override(text)?;
            places
                .set_folder(anchor, dir)
                .map_err(|_| Fail::Usage(format!("--folder {}: not a folder", anchor.name())))?;
        }
        Ok(Setup {
            data_dir,
            vault_dir,
            places,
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

    /// Opens the vault, which must exist already.
    pub fn open_vault(&self) -> Result<Vault, Fail> {
        if !self.vault_dir.join(VAULT_MARKER).is_file() {
            return Err(Fail::error(format!(
                "there is no vault in {} yet; `asobia saves snapshot` makes one",
                self.shown(&self.vault_dir)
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
        let path = self.data_dir.join(DEVICE_FILE);
        if let Some(id) = read_device(&path)? {
            return Ok(id);
        }
        let id = Uuid::now_v7();
        match write_new_device(&self.data_dir, &path, id) {
            Ok(()) => Ok(id),
            // Another run made it a moment ago: use that one.
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => read_device(&path)?
                .ok_or_else(|| Fail::error(format!("{DEVICE_FILE} vanished while being read"))),
            Err(e) => Err(Fail::error(format!(
                "writing {DEVICE_FILE} failed: {}",
                describe(&e)
            ))),
        }
    }

    /// This device's id if it has one already; never makes one.
    pub fn existing_device_id(&self) -> Result<Option<Uuid>, Fail> {
        read_device(&self.data_dir.join(DEVICE_FILE))
    }
}

#[derive(Serialize, Deserialize)]
struct Device {
    id: Uuid,
}

fn read_device(path: &Path) -> Result<Option<Uuid>, Fail> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(Fail::error(format!(
                "reading {DEVICE_FILE} failed: {}",
                describe(&e)
            )));
        }
    };
    let device: Device = serde_json::from_slice(&bytes).map_err(|e| {
        Fail::error(format!(
            "{DEVICE_FILE} in the data folder is damaged ({e}); move it away to get a new device id"
        ))
    })?;
    Ok(Some(device.id))
}

/// Writes the device file only if there is none: two runs at once must
/// not end up with two ids.
fn write_new_device(data_dir: &Path, path: &Path, id: Uuid) -> io::Result<()> {
    fs::create_dir_all(data_dir)?;
    let text = serde_json::to_vec(&Device { id }).map_err(io::Error::other)?;
    let mut file: File = OpenOptions::new().write(true).create_new(true).open(path)?;
    file.write_all(&text)?;
    file.sync_all()
}

/// A folder from an option or, failing that, an environment variable.
/// Empty values count as not given. Relative folders are taken from the
/// current folder.
fn chosen(option: Option<&str>, env: &str) -> Result<Option<PathBuf>, Fail> {
    let given = match option {
        Some(text) => Some(PathBuf::from(text)),
        None => std::env::var_os(env).map(PathBuf::from),
    };
    match given.filter(|dir| !dir.as_os_str().is_empty()) {
        Some(dir) => std::path::absolute(&dir).map(Some).map_err(|e| {
            Fail::Usage(format!(
                "the folder from an option or {env}: {}",
                describe(&e)
            ))
        }),
        None => Ok(None),
    }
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
    let dir = std::path::absolute(dir).map_err(|e| Fail::Usage(describe(&e)))?;
    Ok((anchor, dir))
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
