//! The permission check: every host call a plugin makes passes here before
//! it reaches the real host.
//!
//! | Call | Needs |
//! |---|---|
//! | `os` | nothing (the host says it in `initialize` anyway) |
//! | `known_dir` | [`Permission::KnownDirs`] |
//! | `read_registry` | [`Permission::ReadRegistry`] for exactly that hive, key and value |
//! | `stat`, `list_dir`, `read_file` | [`Permission::ReadStoreFolders`] (any local path), or a [`Permission::ReadFolders`] root the path is in |
//!
//! A refused call answers [`HostError::NotAllowed`] without touching the
//! real host. The guard counts refusals by call, so the caller can log
//! them (never the path: it may hold the user's name).
//!
//! The real host's own rules (local absolute paths only, no links on
//! Windows, only regular files, limits counted while reading) still hold
//! behind the guard: the guard only narrows, it never widens.

use std::sync::Mutex;

use asobia_api::{
    DirEntry, FsStat, HostApi, HostError, HostOs, HostPath, KnownDir, Permission, RegistryKey,
    RegistryValue,
};

/// The most bytes one `read_file` may ask for through the guard, whatever
/// the plugin asks. The daemon holds a file answer whole while it goes out,
/// so this bounds its memory per plugin. Steam's biggest files are its
/// appinfo: the shards of today are at most 64 MiB each, the old single
/// file is about 6 MiB in a library of a few hundred games (the provider
/// inside the daemon allows it 512 MiB; through a plugin a bigger one is
/// `too_large`, an issue of the scan).
pub const MAX_READ_BYTES: u64 = 128 * 1024 * 1024;

/// The most entries one `list_dir` may ask for through the guard (the
/// Steam provider's own biggest listing is `userdata/`, 200 000).
pub const MAX_LIST_ENTRIES: u32 = 200_000;

/// What the granted permissions allow, resolved once per plugin start.
#[derive(Debug, Clone, Default)]
pub struct Grants {
    known_dirs: bool,
    registry: Vec<RegistryKey>,
    any_local_path: bool,
    /// Comparison keys ([`HostPath::comparison_key`]) of the
    /// [`Permission::ReadFolders`] roots that could be resolved.
    roots: Vec<String>,
}

impl Grants {
    /// Resolves `permissions` on `host`: a root under a known folder the
    /// host cannot name is left out (nothing is allowed there).
    pub fn resolve(permissions: &[Permission], host: &dyn HostApi) -> Self {
        let os = host.os();
        let mut grants = Grants::default();
        for permission in permissions {
            match permission {
                Permission::KnownDirs => grants.known_dirs = true,
                Permission::ReadRegistry { key } => grants.registry.push(key.clone()),
                Permission::ReadStoreFolders => grants.any_local_path = true,
                Permission::ReadFolders { roots } => {
                    for root in roots {
                        if let Some(key) = resolve_root(host, os, root.known, &root.path) {
                            grants.roots.push(key);
                        }
                    }
                }
            }
        }
        grants
    }

    fn allows_path(&self, os: HostOs, path: &HostPath) -> bool {
        if !path.is_local_absolute(os) || names_a_stream(os, path) {
            // The real host would refuse it too; refusing here keeps a
            // `..` from ever reaching the prefix check below.
            return false;
        }
        if self.any_local_path {
            return true;
        }
        let key = path.comparison_key(os);
        self.roots.iter().any(|root| is_inside(&key, root))
    }
}

fn resolve_root(host: &dyn HostApi, os: HostOs, known: KnownDir, rel: &str) -> Option<String> {
    if rel
        .split('/')
        .any(|part| part == ".." || part.contains('\\'))
    {
        return None;
    }
    let base = host.known_dir(known).ok()?;
    let root = base.join(rel);
    root.is_local_absolute(os).then(|| root.comparison_key(os))
}

/// Whether a Windows path names an alternate data stream (`file:stream`)
/// or anything else with a `:` after the drive: never a plain file.
fn names_a_stream(os: HostOs, path: &HostPath) -> bool {
    os == HostOs::Windows
        && path
            .as_str()
            .get(2..)
            .is_some_and(|rest| rest.contains(':'))
}

/// Whether `key` is `root` or below it; both are comparison keys (`/`
/// separators, no trailing one except the root `/`).
fn is_inside(key: &str, root: &str) -> bool {
    if key == root {
        return true;
    }
    let root = root.trim_end_matches('/');
    key.strip_prefix(root)
        .is_some_and(|rest| rest.starts_with('/'))
}

/// Which kind of host call was refused, for the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Refused {
    KnownDir,
    Registry,
    Path,
}

/// A host that lets a plugin do only what it was granted.
pub struct GuardedHost<'a> {
    inner: &'a dyn HostApi,
    grants: &'a Grants,
    refused: Mutex<Vec<Refused>>,
}

impl<'a> GuardedHost<'a> {
    pub fn new(inner: &'a dyn HostApi, grants: &'a Grants) -> Self {
        Self {
            inner,
            grants,
            refused: Mutex::new(Vec::new()),
        }
    }

    /// The calls refused so far, by kind, with their counts.
    pub fn refusals(&self) -> Vec<(Refused, usize)> {
        let Ok(list) = self.refused.lock() else {
            return Vec::new();
        };
        let mut counts: Vec<(Refused, usize)> = Vec::new();
        for kind in list.iter() {
            match counts.iter_mut().find(|(k, _)| k == kind) {
                Some((_, n)) => *n += 1,
                None => counts.push((*kind, 1)),
            }
        }
        counts.sort();
        counts
    }

    fn refuse<T>(&self, kind: Refused) -> Result<T, HostError> {
        if let Ok(mut list) = self.refused.lock() {
            // A plugin asking in a loop must not grow the list without end.
            if list.len() < 10_000 {
                list.push(kind);
            }
        }
        Err(HostError::NotAllowed)
    }

    fn check_path(&self, path: &HostPath) -> Result<(), HostError> {
        if self.grants.allows_path(self.inner.os(), path) {
            Ok(())
        } else {
            self.refuse(Refused::Path)
        }
    }
}

impl HostApi for GuardedHost<'_> {
    fn os(&self) -> HostOs {
        self.inner.os()
    }

    fn known_dir(&self, which: KnownDir) -> Result<HostPath, HostError> {
        if !self.grants.known_dirs {
            return self.refuse(Refused::KnownDir);
        }
        self.inner.known_dir(which)
    }

    fn stat(&self, path: &HostPath) -> Result<FsStat, HostError> {
        self.check_path(path)?;
        self.inner.stat(path)
    }

    fn list_dir(&self, dir: &HostPath, max_entries: u32) -> Result<Vec<DirEntry>, HostError> {
        self.check_path(dir)?;
        self.inner.list_dir(dir, max_entries.min(MAX_LIST_ENTRIES))
    }

    fn read_file(&self, path: &HostPath, max_bytes: u64) -> Result<Vec<u8>, HostError> {
        self.check_path(path)?;
        if max_bytes > MAX_READ_BYTES {
            // Not refused: the file may well be small. The cap is the
            // host's, and a bigger file is `too_large` as usual.
            return self.inner.read_file(path, MAX_READ_BYTES);
        }
        self.inner.read_file(path, max_bytes)
    }

    fn read_registry(&self, key: &RegistryKey) -> Result<Option<RegistryValue>, HostError> {
        if !self.grants.registry.contains(key) {
            return self.refuse(Refused::Registry);
        }
        self.inner.read_registry(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use asobia_api::fake_host::FakeHost;
    use asobia_api::{FolderRoot, RegistryHive};

    fn steam_key() -> RegistryKey {
        RegistryKey {
            hive: RegistryHive::CurrentUser,
            path: r"Software\Valve\Steam".into(),
            value: "SteamPath".into(),
        }
    }

    fn host() -> FakeHost {
        let mut host = FakeHost::new(HostOs::Windows);
        host.set_known_dir(KnownDir::Home, r"C:\Profile\u");
        host.add_file(r"C:\Profile\u\Games\One\save.dat", b"1".to_vec());
        host.add_file(r"C:\Profile\u\GamesTwo\x.dat", b"2".to_vec());
        host.add_file(r"C:\Other\y.dat", b"3".to_vec());
        host.set_registry(&steam_key(), RegistryValue::String("c:/steam".into()));
        host
    }

    fn path(p: &str) -> HostPath {
        HostPath::new(p)
    }

    #[test]
    fn nothing_granted_means_only_os() {
        let host = host();
        let grants = Grants::resolve(&[], &host);
        let guarded = GuardedHost::new(&host, &grants);
        assert_eq!(guarded.os(), HostOs::Windows);
        assert_eq!(
            guarded.known_dir(KnownDir::Home),
            Err(HostError::NotAllowed)
        );
        assert_eq!(
            guarded.read_file(&path(r"C:\Other\y.dat"), 10),
            Err(HostError::NotAllowed)
        );
        assert_eq!(
            guarded.read_registry(&steam_key()),
            Err(HostError::NotAllowed)
        );
        assert_eq!(
            guarded.refusals(),
            vec![
                (Refused::KnownDir, 1),
                (Refused::Registry, 1),
                (Refused::Path, 1)
            ]
        );
    }

    #[test]
    fn a_registry_grant_is_for_exactly_one_value() {
        let host = host();
        let grants = Grants::resolve(&[Permission::ReadRegistry { key: steam_key() }], &host);
        let guarded = GuardedHost::new(&host, &grants);
        assert!(guarded.read_registry(&steam_key()).unwrap().is_some());
        let mut other = steam_key();
        other.value = "AutoLoginUser".into();
        assert_eq!(guarded.read_registry(&other), Err(HostError::NotAllowed));
        let mut hive = steam_key();
        hive.hive = RegistryHive::LocalMachine;
        assert_eq!(guarded.read_registry(&hive), Err(HostError::NotAllowed));
    }

    #[test]
    fn folder_roots_allow_their_folder_and_below_only() {
        let host = host();
        let grants = Grants::resolve(
            &[Permission::ReadFolders {
                roots: vec![FolderRoot {
                    known: KnownDir::Home,
                    path: "Games".into(),
                }],
            }],
            &host,
        );
        let guarded = GuardedHost::new(&host, &grants);
        assert_eq!(
            guarded
                .read_file(&path(r"c:/profile/U/games/one/save.dat"), 10)
                .unwrap(),
            b"1"
        );
        assert!(guarded.list_dir(&path(r"C:\Profile\u\Games"), 10).is_ok());
        // A sibling whose name starts the same is not inside.
        assert_eq!(
            guarded.read_file(&path(r"C:\Profile\u\GamesTwo\x.dat"), 10),
            Err(HostError::NotAllowed)
        );
        assert_eq!(
            guarded.stat(&path(r"C:\Profile\u")),
            Err(HostError::NotAllowed)
        );
        // `..` never gets to the prefix check.
        assert_eq!(
            guarded.read_file(&path(r"C:\Profile\u\Games\..\GamesTwo\x.dat"), 10),
            Err(HostError::NotAllowed)
        );
        assert_eq!(
            guarded.read_file(&path(r"\\server\share\Games\a"), 10),
            Err(HostError::NotAllowed)
        );
        // Known folders themselves were not granted.
        assert_eq!(
            guarded.known_dir(KnownDir::Home),
            Err(HostError::NotAllowed)
        );
    }

    #[test]
    fn a_root_that_climbs_out_or_cannot_be_named_allows_nothing() {
        let host = host();
        for rel in ["..", "Games/../..", r"Games\..\.."] {
            let grants = Grants::resolve(
                &[Permission::ReadFolders {
                    roots: vec![FolderRoot {
                        known: KnownDir::Home,
                        path: rel.into(),
                    }],
                }],
                &host,
            );
            let guarded = GuardedHost::new(&host, &grants);
            assert_eq!(
                guarded.read_file(&path(r"C:\Other\y.dat"), 10),
                Err(HostError::NotAllowed),
                "{rel}"
            );
        }
        // Program Files is not known on this fake computer.
        let grants = Grants::resolve(
            &[Permission::ReadFolders {
                roots: vec![FolderRoot {
                    known: KnownDir::ProgramFiles,
                    path: String::new(),
                }],
            }],
            &host,
        );
        let guarded = GuardedHost::new(&host, &grants);
        assert_eq!(
            guarded.read_file(&path(r"C:\Other\y.dat"), 10),
            Err(HostError::NotAllowed)
        );
    }

    #[test]
    fn store_folders_mean_any_local_path_within_the_host_rules() {
        let host = host();
        let grants = Grants::resolve(&[Permission::ReadStoreFolders], &host);
        let guarded = GuardedHost::new(&host, &grants);
        assert_eq!(
            guarded.read_file(&path(r"C:\Other\y.dat"), 10).unwrap(),
            b"3"
        );
        assert_eq!(
            guarded.read_file(&path(r"\\server\share\x"), 10),
            Err(HostError::NotAllowed)
        );
        assert!(guarded.refusals().len() == 1);
    }

    #[test]
    fn reads_are_capped_by_the_host_whatever_the_plugin_asks() {
        let mut host = host();
        host.add_file(r"C:\Other\big.dat", vec![0u8; 16]);
        let grants = Grants::resolve(&[Permission::ReadStoreFolders], &host);
        let guarded = GuardedHost::new(&host, &grants);
        assert_eq!(
            guarded
                .read_file(&path(r"C:\Other\big.dat"), u64::MAX)
                .unwrap()
                .len(),
            16
        );
    }

    #[test]
    fn inside_compares_whole_parts() {
        assert!(is_inside("c:/a/b", "c:/a"));
        assert!(is_inside("c:/a", "c:/a"));
        assert!(!is_inside("c:/ab", "c:/a"));
        assert!(is_inside("/x/y", "/"));
    }
}
