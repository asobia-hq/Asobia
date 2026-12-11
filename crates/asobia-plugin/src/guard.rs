//! The permission check: every host call a plugin makes passes here before
//! it reaches the real host.
//!
//! | Call | Needs |
//! |---|---|
//! | `os` | nothing (the host says it in `initialize` anyway) |
//! | `known_dir` | [`Permission::KnownDirs`] |
//! | `read_registry` | [`Permission::ReadRegistry`] for exactly that hive, key and value |
//! | `stat`, `list_dir`, `read_file` | [`Permission::ReadStoreFolders`] (any local path), or a [`Permission::ReadFolders`] root the path is in (walked from the root by handle) |
//! | `stat`, `read_file` | also a [`Permission::ReadFiles`] file the path names exactly (walked from its known folder by handle; never a listing, nothing beside or below it) |
//! | `stat` alone | also [`Permission::StatPaths`] (any local path but in an [`Permission::AccountFiles`] root; no listing, no contents) |
//! | `list_dir` of its root | an [`Permission::AccountFiles`] grant: only the account folders, each under an opaque name |
//! | `stat`, `read_file` | also an [`Permission::AccountFiles`] file: `<root>/<opaque name>/<one of its files>` (walked from its known folder by handle, never a file with a second name) |
//!
//! A refused call answers [`HostError::NotAllowed`] without touching the
//! real host. The guard counts refusals by call, so the caller can log
//! them (never the path: it may hold the user's name).
//!
//! The real host's own rules (local absolute paths only, no links on
//! Windows, only regular files, limits counted while reading) still hold
//! behind the guard: the guard only narrows, it never widens.

use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use std::sync::Mutex;

use asobia_api::{
    DirEntry, EntryKind, FsStat, HostApi, HostError, HostOs, HostPath, KnownDir,
    MAX_ACCOUNT_FOLDERS, Permission, RegistryKey, RegistryValue, is_account_folder_name,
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
    /// `stat` of any local path ([`Permission::StatPaths`]).
    stat_any_path: bool,
    /// The [`Permission::ReadFolders`] roots that could be resolved.
    roots: Vec<Root>,
    /// The [`Permission::ReadFiles`] files that could be resolved: `below`
    /// leads from the known folder to the file itself.
    files: Vec<Root>,
    /// The [`Permission::AccountFiles`] grants that could be resolved.
    accounts: Vec<Accounts>,
    /// The keys of the opaque names of account folders: new at each plugin
    /// start, so a name says nothing about the id it stands for.
    opaque: RandomState,
}

/// One [`Permission::AccountFiles`] grant: its root, and the plain names of
/// the files it lets be read in each account's folder.
#[derive(Debug, Clone)]
struct Accounts {
    root: Root,
    files: Vec<String>,
}

/// The most entries of an account root looked at, the account folders among
/// them or not. More is `too_many_entries`.
const MAX_ACCOUNT_ROOT_ENTRIES: u32 = 256;

/// One granted folder: the known folder it starts from (the walk's
/// trusted start), the plain names below it, and all its names (for the
/// match in [`Grants::access`]).
#[derive(Debug, Clone)]
struct Root {
    known: HostPath,
    below: Vec<String>,
    names: Vec<String>,
}

/// How the guard lets a path through.
enum Access<'p> {
    /// Any local path (`read_store_folders`): the host's own rules.
    Plain,
    /// Only beneath this root, walked by handle (`read_folders`).
    Within(&'p HostPath, Vec<&'p str>),
    /// Exactly this file, walked from its known folder by handle with the
    /// grant's own names (`read_files`): a `stat` or a read, never a listing,
    /// and never of a file that has another name too (a hard link could make
    /// it any file of the volume; [`HostApi::read_single_file_within`]).
    File(&'p HostPath, Vec<&'p str>),
    /// The root of an account grant (`account_files`): only listed, and
    /// only its account folders, under opaque names.
    AccountRoot(&'p Accounts),
    /// One file of one account (`account_files`): the opaque name of its
    /// folder and the file's name, a granted one.
    AccountFile(&'p Accounts, &'p str, &'p str),
    Refused,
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
                Permission::StatPaths => grants.stat_any_path = true,
                Permission::ReadFolders { roots } => {
                    for root in roots {
                        if let Some(root) = resolve_root(host, os, root.known, &root.path) {
                            grants.roots.push(root);
                        }
                    }
                }
                Permission::AccountFiles { root, files } => {
                    let plain = files.iter().all(|f| is_plain_file_name(f));
                    if let Some(root) = resolve_root(host, os, root.known, &root.path)
                        .filter(|root| plain && !root.below.is_empty())
                    {
                        grants.accounts.push(Accounts {
                            root,
                            files: files.clone(),
                        });
                    }
                }
                Permission::ReadFiles { files } => {
                    for file in files {
                        // A file is a name below its known folder, never the
                        // known folder itself.
                        if let Some(file) = resolve_root(host, os, file.known, &file.path)
                            .filter(|file| !file.below.is_empty())
                        {
                            grants.files.push(file);
                        }
                    }
                }
            }
        }
        grants
    }

    /// How `path` may be reached, if at all.
    ///
    /// A `read_folders` root is matched by its names, and only to choose
    /// the root: on Windows letters compare without case for ASCII only, so
    /// a twin folder whose name differs in a letter Windows keeps apart
    /// (the Kelvin sign is not `K` to NTFS) never matches. What lies beneath
    /// is then walked by the host from the root, by handle, one plain name
    /// at a time ([`HostApi::stat_within`]): links, `..` and other spellings
    /// cannot lead out of it.
    ///
    /// A `read_files` file is matched the same way, and only when the path
    /// has exactly its names: nothing below it, and its folder is no file.
    /// The walk then uses the grant's own names, never the path's spelling.
    fn access<'p>(&'p self, os: HostOs, path: &'p HostPath) -> Access<'p> {
        if !path.is_local_absolute(os) || names_a_stream(os, path) {
            // The real host would refuse it too.
            return Access::Refused;
        }
        if self.any_local_path {
            return Access::Plain;
        }
        let parts: Vec<&str> = names(os, path).collect();
        let same = |names: &[String]| {
            names.iter().zip(&parts).all(|(a, b)| match os {
                HostOs::Windows => a.eq_ignore_ascii_case(b),
                _ => a == b,
            })
        };
        for root in &self.roots {
            if parts.len() < root.names.len() {
                continue;
            }
            if same(&root.names) {
                // The walk starts at the known folder, so the names down to
                // the granted folder are walked by handle too: a link on the
                // way to it leads nowhere.
                let rel = root
                    .below
                    .iter()
                    .map(String::as_str)
                    .chain(parts[root.names.len()..].iter().copied())
                    .collect();
                return Access::Within(&root.known, rel);
            }
        }
        for file in &self.files {
            if parts.len() == file.names.len() && same(&file.names) {
                let rel = file.below.iter().map(String::as_str).collect();
                return Access::File(&file.known, rel);
            }
        }
        for grant in &self.accounts {
            let names = &grant.root.names;
            if parts.len() < names.len() || !same(names) {
                continue;
            }
            match &parts[names.len()..] {
                [] => return Access::AccountRoot(grant),
                [folder, file] => {
                    // The file's name as granted, never the path's spelling.
                    let granted = grant.files.iter().find(|f| match os {
                        HostOs::Windows => f.eq_ignore_ascii_case(file),
                        _ => f == file,
                    });
                    if let Some(granted) = granted
                        && is_account_folder_name(folder)
                    {
                        return Access::AccountFile(grant, folder, granted);
                    }
                }
                _ => {}
            }
        }
        Access::Refused
    }

    /// Whether `path` is the root of an [`Permission::AccountFiles`] grant or
    /// lies below it, by its names: on Windows without ASCII case and without
    /// the dots and spaces Windows drops at the end of a name (`account.` is
    /// `account` to it). Such a path is never answered by `stat_paths`: only
    /// the grant's own rules reach in there, so the real name of an account
    /// folder, or what lies beside its granted files, is not even looked at.
    fn in_account_root(&self, os: HostOs, path: &HostPath) -> bool {
        let trim = |name: &str| match os {
            HostOs::Windows => name.trim_end_matches(['.', ' ']).to_owned(),
            _ => name.to_owned(),
        };
        let parts: Vec<String> = names(os, path).map(trim).collect();
        self.accounts.iter().any(|grant| {
            let root = &grant.root.names;
            parts.len() >= root.len()
                && root.iter().zip(&parts).all(|(a, b)| match os {
                    HostOs::Windows => trim(a).eq_ignore_ascii_case(b),
                    _ => a == b,
                })
        })
    }

    /// The opaque name that stands for the account folder `real` while this
    /// plugin runs: 32 lower-case hex digits, as a real one, made with keys
    /// of this start only.
    fn opaque_name(&self, real: &str) -> String {
        let one = self.opaque.hash_one(("account folder", 1u8, real));
        let two = self.opaque.hash_one(("account folder", 2u8, real));
        format!("{one:016x}{two:016x}")
    }
}

/// Whether a granted account file's name is one plain name.
fn is_plain_file_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\', ':', '\0'])
}

/// The names of a path: split at its separators, without empty parts and
/// `.` (both mean nothing to the system); a drive (`C:`) is a name too.
fn names(os: HostOs, path: &HostPath) -> impl Iterator<Item = &str> {
    let separators: &[char] = if os == HostOs::Windows {
        &['/', '\\']
    } else {
        &['/']
    };
    path.as_str()
        .split(separators)
        .filter(|part| !part.is_empty() && *part != ".")
}

fn resolve_root(host: &dyn HostApi, os: HostOs, known: KnownDir, rel: &str) -> Option<Root> {
    let below: Vec<String> = rel
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .map(str::to_owned)
        .collect();
    if below
        .iter()
        .any(|part| part == ".." || part.contains(['\\', ':']))
    {
        return None;
    }
    let base = host.known_dir(known).ok()?;
    let root = base.join(rel);
    if !root.is_local_absolute(os) {
        return None;
    }
    let names = names(os, &root).map(str::to_owned).collect();
    Some(Root {
        known: base,
        below,
        names,
    })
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

    fn access<'p>(&'p self, path: &'p HostPath) -> Result<Access<'p>, HostError> {
        match self.grants.access(self.inner.os(), path) {
            Access::Refused => self.refuse(Refused::Path),
            access => Ok(access),
        }
    }

    /// The account folders of `grant`'s root, real names, sorted: folders
    /// only (no link, no file), named as an account's id. More than
    /// [`MAX_ACCOUNT_FOLDERS`] is `too_many_entries`.
    fn account_folders(&self, grant: &Accounts) -> Result<Vec<String>, HostError> {
        let below: Vec<&str> = grant.root.below.iter().map(String::as_str).collect();
        let entries = self.within(self.inner.list_dir_within(
            &grant.root.known,
            &below,
            MAX_ACCOUNT_ROOT_ENTRIES,
        ))?;
        let mut folders: Vec<String> = entries
            .into_iter()
            .filter(|e| e.kind == EntryKind::Dir && is_account_folder_name(&e.name))
            .map(|e| e.name)
            .collect();
        if folders.len() > MAX_ACCOUNT_FOLDERS {
            return Err(HostError::TooManyEntries);
        }
        folders.sort();
        Ok(folders)
    }

    /// The walk to `file` in the account folder the opaque name `folder`
    /// stands for, or `not_found` when it stands for none now.
    fn account_file<'g>(
        &self,
        grant: &'g Accounts,
        folder: &str,
        file: &'g str,
    ) -> Result<(&'g HostPath, Vec<String>), HostError> {
        let real = self
            .account_folders(grant)?
            .into_iter()
            .find(|real| self.grants.opaque_name(real) == folder)
            .ok_or(HostError::NotFound)?;
        let mut rel = grant.root.below.clone();
        rel.push(real);
        rel.push(file.to_owned());
        Ok((&grant.root.known, rel))
    }

    /// A host that cannot walk beneath a root is refused, never trusted.
    fn within<T>(&self, answer: Result<T, HostError>) -> Result<T, HostError> {
        match answer {
            Err(HostError::NotSupported) => self.refuse(Refused::Path),
            other => other,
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
        // What a path is, without listing or reading it: any local path for
        // a `stat_paths` grant, under the host's own rules. A path inside a
        // `read_folders` root is still walked from that root by handle.
        // Never in an account grant's root: there only the grant's files are answered.
        let os = self.inner.os();
        if self.grants.stat_any_path
            && let Access::Refused = self.grants.access(os, path)
            && path.is_local_absolute(os)
            && !names_a_stream(os, path)
            && !self.grants.in_account_root(os, path)
        {
            return self.inner.stat(path);
        }
        match self.access(path)? {
            Access::Within(root, rel) => self.within(self.inner.stat_within(root, &rel)),
            Access::File(root, rel) => self.within(self.inner.stat_single_file_within(root, &rel)),
            Access::AccountFile(grant, folder, file) => {
                let (root, rel) = self.account_file(grant, folder, file)?;
                let rel: Vec<&str> = rel.iter().map(String::as_str).collect();
                self.within(self.inner.stat_single_file_within(root, &rel))
            }
            // The root is only listed.
            Access::AccountRoot(_) => self.refuse(Refused::Path),
            Access::Plain | Access::Refused => self.inner.stat(path),
        }
    }

    fn list_dir(&self, dir: &HostPath, max_entries: u32) -> Result<Vec<DirEntry>, HostError> {
        let max_entries = max_entries.min(MAX_LIST_ENTRIES);
        match self.access(dir)? {
            Access::Within(root, rel) => {
                self.within(self.inner.list_dir_within(root, &rel, max_entries))
            }
            // A granted file is read, never listed.
            Access::File(..) | Access::AccountFile(..) => self.refuse(Refused::Path),
            Access::AccountRoot(grant) => {
                let folders = self.account_folders(grant)?;
                if folders.len() > max_entries as usize {
                    return Err(HostError::TooManyEntries);
                }
                Ok(folders
                    .iter()
                    .map(|real| DirEntry {
                        name: self.grants.opaque_name(real),
                        kind: EntryKind::Dir,
                    })
                    .collect())
            }
            Access::Plain | Access::Refused => self.inner.list_dir(dir, max_entries),
        }
    }

    fn read_file(&self, path: &HostPath, max_bytes: u64) -> Result<Vec<u8>, HostError> {
        // Not refused when it asks for more: the file may well be small.
        // The cap is the host's, and a bigger file is `too_large` as usual.
        let max_bytes = max_bytes.min(MAX_READ_BYTES);
        match self.access(path)? {
            Access::Within(root, rel) => {
                self.within(self.inner.read_file_within(root, &rel, max_bytes))
            }
            Access::File(root, rel) => {
                self.within(self.inner.read_single_file_within(root, &rel, max_bytes))
            }
            Access::AccountFile(grant, folder, file) => {
                let (root, rel) = self.account_file(grant, folder, file)?;
                let rel: Vec<&str> = rel.iter().map(String::as_str).collect();
                self.within(self.inner.read_single_file_within(root, &rel, max_bytes))
            }
            Access::AccountRoot(_) => self.refuse(Refused::Path),
            Access::Plain | Access::Refused => self.inner.read_file(path, max_bytes),
        }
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
    fn a_twin_folder_in_letters_windows_keeps_apart_is_not_the_root() {
        let mut host = host();
        // The Kelvin sign: `k` to Unicode lower case, another letter to NTFS.
        host.add_file(
            "C:\\Profile\\u\\\u{212A}its\\secret.txt",
            b"outside".to_vec(),
        );
        host.add_file(r"C:\Profile\u\kits\mine.txt", b"mine".to_vec());
        let grants = Grants::resolve(
            &[Permission::ReadFolders {
                roots: vec![FolderRoot {
                    known: KnownDir::Home,
                    path: "kits".into(),
                }],
            }],
            &host,
        );
        let guarded = GuardedHost::new(&host, &grants);
        assert_eq!(
            guarded
                .read_file(&path(r"C:\Profile\u\KITS\mine.txt"), 10)
                .unwrap(),
            b"mine"
        );
        assert_eq!(
            guarded.read_file(&path("C:\\Profile\\u\\\u{212A}its\\secret.txt"), 10),
            Err(HostError::NotAllowed)
        );
        assert_eq!(
            guarded.read_file(&path(r"C:\Profile\u\kits\mine.txt:stream"), 10),
            Err(HostError::NotAllowed)
        );
    }

    #[test]
    fn a_link_beneath_a_root_is_never_followed() {
        let mut host = host();
        host.add_link(r"C:\Profile\u\Games\out", r"C:\Other");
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
            guarded.read_file(&path(r"C:\Profile\u\Games\out\y.dat"), 10),
            Err(HostError::InvalidPath)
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
    fn stat_paths_answer_stat_anywhere_and_nothing_else() {
        let host = host();
        let grants = Grants::resolve(&[Permission::StatPaths], &host);
        let guarded = GuardedHost::new(&host, &grants);
        assert_eq!(guarded.stat(&path(r"C:\Other\y.dat")).unwrap().size, 1);
        assert_eq!(
            guarded.read_file(&path(r"C:\Other\y.dat"), 10),
            Err(HostError::NotAllowed)
        );
        assert_eq!(
            guarded.list_dir(&path(r"C:\Other"), 10),
            Err(HostError::NotAllowed)
        );
        for odd in [
            r"\\server\share\x",
            r"Other\y.dat",
            r"C:\Other\y.dat:stream",
        ] {
            assert_eq!(
                guarded.stat(&path(odd)),
                Err(HostError::NotAllowed),
                "{odd}"
            );
        }
        assert_eq!(guarded.refusals(), vec![(Refused::Path, 5)]);
    }

    #[test]
    fn stat_paths_keep_the_walk_by_handle_inside_a_root() {
        let mut host = host();
        host.add_link(r"C:\Profile\u\Games\out", r"C:\Other");
        let grants = Grants::resolve(
            &[
                Permission::StatPaths,
                Permission::ReadFolders {
                    roots: vec![FolderRoot {
                        known: KnownDir::Home,
                        path: "Games".into(),
                    }],
                },
            ],
            &host,
        );
        let guarded = GuardedHost::new(&host, &grants);
        // Inside the root the walk refuses the link, as without `stat_paths`.
        assert_eq!(
            guarded.stat(&path(r"C:\Profile\u\Games\out\y.dat")),
            Err(HostError::InvalidPath)
        );
        assert!(
            guarded
                .read_file(&path(r"C:\Profile\u\Games\One\save.dat"), 10)
                .is_ok()
        );
        assert_eq!(
            guarded.read_file(&path(r"C:\Other\y.dat"), 10),
            Err(HostError::NotAllowed)
        );
    }

    /// A made-up launcher folder where the install list sits next to what
    /// must never be read: a login folder, a device file, a twin of the list.
    fn launcher_host() -> FakeHost {
        let mut host = host();
        host.set_known_dir(KnownDir::LocalAppData, r"C:\Profile\u\Local");
        let data = r"C:\Profile\u\Local\launcher";
        host.add_file(&format!(r"{data}\installations.jsonl"), b"list".to_vec());
        host.add_file(
            &format!(r"{data}\installations.jsonl.evil"),
            b"twin".to_vec(),
        );
        host.add_file(&format!(r"{data}\auth\token.json"), b"secret".to_vec());
        host.add_file(&format!(r"{data}\device.json"), b"secret".to_vec());
        host
    }

    fn list_grant() -> Permission {
        Permission::ReadFiles {
            files: vec![FolderRoot {
                known: KnownDir::LocalAppData,
                path: "launcher/installations.jsonl".into(),
            }],
        }
    }

    #[test]
    fn a_file_grant_opens_exactly_that_file() {
        let host = launcher_host();
        let grants = Grants::resolve(&[list_grant()], &host);
        let guarded = GuardedHost::new(&host, &grants);
        let list = r"C:\Profile\u\Local\launcher\installations.jsonl";
        assert_eq!(guarded.read_file(&path(list), 10).unwrap(), b"list");
        assert_eq!(
            guarded
                .read_file(
                    &path(r"c:/profile/u/local/LAUNCHER/Installations.JSONL"),
                    10
                )
                .unwrap(),
            b"list",
            "Windows spells names without case; the grant's own names are walked"
        );
        assert_eq!(guarded.stat(&path(list)).unwrap().size, 4);
        // Never a listing, of the file or of its folder.
        assert_eq!(
            guarded.list_dir(&path(list), 10),
            Err(HostError::NotAllowed)
        );
        for refused in [
            r"C:\Profile\u\Local\launcher",
            r"C:\Profile\u\Local\launcher\installations.jsonl.evil",
            r"C:\Profile\u\Local\launcher\installations.jsonl\x",
            r"C:\Profile\u\Local\launcher\auth\token.json",
            r"C:\Profile\u\Local\launcher\device.json",
            r"C:\Profile\u\Local\launcher\installations.jsonl:stream",
            r"C:\Profile\u\Local\launcher\..\launcher\device.json",
            r"\\server\share\launcher\installations.jsonl",
        ] {
            assert_eq!(
                guarded.read_file(&path(refused), 10),
                Err(HostError::NotAllowed),
                "{refused}"
            );
            assert_eq!(
                guarded.stat(&path(refused)),
                Err(HostError::NotAllowed),
                "{refused}"
            );
            assert_eq!(
                guarded.list_dir(&path(refused), 10),
                Err(HostError::NotAllowed),
                "{refused}"
            );
        }
        assert_eq!(
            guarded.known_dir(KnownDir::LocalAppData),
            Err(HostError::NotAllowed),
            "known folders were not granted"
        );
    }

    #[test]
    fn a_link_in_place_of_a_granted_file_leads_nowhere() {
        let mut host = launcher_host();
        let list = r"C:\Profile\u\Local\launcher\installations.jsonl";
        host.remove(list);
        host.add_link(list, r"C:\Profile\u\Local\launcher\device.json");
        let grants = Grants::resolve(&[list_grant()], &host);
        let guarded = GuardedHost::new(&host, &grants);
        assert_eq!(
            guarded.read_file(&path(list), 10),
            Err(HostError::InvalidPath)
        );
        assert_eq!(guarded.stat(&path(list)), Err(HostError::InvalidPath));
        // A link on the way to it too.
        let mut host = launcher_host();
        host.remove(r"C:\Profile\u\Local\launcher");
        host.add_file(r"C:\Other\installations.jsonl", b"elsewhere".to_vec());
        host.add_link(r"C:\Profile\u\Local\launcher", r"C:\Other");
        let grants = Grants::resolve(&[list_grant()], &host);
        let guarded = GuardedHost::new(&host, &grants);
        assert_eq!(
            guarded.read_file(&path(list), 10),
            Err(HostError::InvalidPath)
        );
    }

    #[test]
    fn a_file_grant_that_climbs_out_or_names_the_known_folder_allows_nothing() {
        let host = launcher_host();
        for rel in [
            "",
            ".",
            "..",
            "launcher/../launcher/device.json",
            r"launcher\device.json",
        ] {
            let grants = Grants::resolve(
                &[Permission::ReadFiles {
                    files: vec![FolderRoot {
                        known: KnownDir::LocalAppData,
                        path: rel.into(),
                    }],
                }],
                &host,
            );
            let guarded = GuardedHost::new(&host, &grants);
            for asked in [
                r"C:\Profile\u\Local",
                r"C:\Profile\u\Local\launcher\device.json",
            ] {
                assert_eq!(
                    guarded.read_file(&path(asked), 10),
                    Err(HostError::NotAllowed),
                    "{rel} {asked}"
                );
            }
        }
    }

    const ID_A: &str = "0123456789abcdef0123456789abcdef";
    const ID_B: &str = "fedcba9876543210fedcba9876543210";
    const ACCOUNTS: &str = r"C:\Profile\u\Local\launcher\cache\account";

    /// Two made-up account folders, each with the files of the grant beside
    /// what must never be read, and things beside them that are no account.
    fn accounts_host() -> FakeHost {
        let mut host = launcher_host();
        for id in [ID_A, ID_B] {
            let dir = format!(r"{ACCOUNTS}\{id}");
            host.add_file(&format!(r"{dir}\library.json"), id.as_bytes().to_vec());
            host.add_file(&format!(r"{dir}\other.json"), b"secret".to_vec());
            host.add_file(&format!(r"{dir}\auth\token.json"), b"secret".to_vec());
        }
        host.add_file(&format!(r"{ACCOUNTS}\notes.txt"), b"secret".to_vec());
        host.add_file(
            &format!(r"{ACCOUNTS}\ABCDEF0123456789ABCDEF0123456789\library.json"),
            b"upper case is no account".to_vec(),
        );
        host.add_file(
            &format!(r"{ACCOUNTS}\{ID_A}0\library.json"),
            b"too long".to_vec(),
        );
        host
    }

    fn accounts_grant() -> Permission {
        Permission::AccountFiles {
            root: FolderRoot {
                known: KnownDir::LocalAppData,
                path: "launcher/cache/account".into(),
            },
            files: vec!["library.json".into()],
        }
    }

    #[test]
    fn an_account_grant_lists_only_account_folders_under_opaque_names() {
        let host = accounts_host();
        let grants = Grants::resolve(&[accounts_grant()], &host);
        let guarded = GuardedHost::new(&host, &grants);
        let listed = guarded.list_dir(&path(ACCOUNTS), 100).unwrap();
        assert_eq!(listed.len(), 2, "{listed:?}");
        let mut read = Vec::new();
        for entry in &listed {
            assert_eq!(entry.kind, EntryKind::Dir);
            assert!(is_account_folder_name(&entry.name), "{}", entry.name);
            assert!(
                entry.name != ID_A && entry.name != ID_B,
                "the real id never shows"
            );
            let file = path(&format!(r"{ACCOUNTS}\{}\library.json", entry.name));
            assert_eq!(guarded.stat(&file).unwrap().kind, EntryKind::File);
            read.push(String::from_utf8(guarded.read_file(&file, 100).unwrap()).unwrap());
        }
        read.sort();
        assert_eq!(read, [ID_A, ID_B], "each opaque name stands for one folder");
        // The same names for as long as the grants live; others at the next start.
        assert_eq!(guarded.list_dir(&path(ACCOUNTS), 100).unwrap(), listed);
        let again = Grants::resolve(&[accounts_grant()], &host);
        let other = GuardedHost::new(&host, &again).list_dir(&path(ACCOUNTS), 100);
        assert_ne!(other.unwrap(), listed);
    }

    #[test]
    fn an_account_grant_reads_nothing_else() {
        let host = accounts_host();
        let grants = Grants::resolve(&[accounts_grant()], &host);
        let guarded = GuardedHost::new(&host, &grants);
        let opaque = guarded.list_dir(&path(ACCOUNTS), 100).unwrap()[0]
            .name
            .clone();
        for refused in [
            format!(r"{ACCOUNTS}\{opaque}"),
            format!(r"{ACCOUNTS}\{opaque}\other.json"),
            format!(r"{ACCOUNTS}\{opaque}\auth\token.json"),
            format!(r"{ACCOUNTS}\{opaque}\library.json\x"),
            format!(r"{ACCOUNTS}\{opaque}\library.json:stream"),
            format!(r"{ACCOUNTS}\{opaque}\..\{opaque}\other.json"),
            format!(r"{ACCOUNTS}\notes.txt"),
            format!(r"{ACCOUNTS}\library.json"),
            format!(r"{ACCOUNTS}\ABCDEF0123456789ABCDEF0123456789\library.json"),
            r"C:\Profile\u\Local\launcher\cache".to_owned(),
            r"C:\Profile\u\Local\launcher\device.json".to_owned(),
        ] {
            assert_eq!(
                guarded.read_file(&path(&refused), 10),
                Err(HostError::NotAllowed),
                "{refused}"
            );
            assert_eq!(
                guarded.list_dir(&path(&refused), 10),
                Err(HostError::NotAllowed),
                "{refused}"
            );
        }
        // The root is listed, never read or looked at.
        assert_eq!(guarded.stat(&path(ACCOUNTS)), Err(HostError::NotAllowed));
        // The real id is no name the grant answers to: only the opaque one is.
        for id in [ID_A, ID_B] {
            assert_eq!(
                guarded.read_file(&path(&format!(r"{ACCOUNTS}\{id}\library.json")), 10),
                Err(HostError::NotFound)
            );
        }
        // An opaque name that stands for nothing.
        assert_eq!(
            guarded.read_file(
                &path(&format!(r"{ACCOUNTS}\{}\library.json", "0".repeat(32))),
                10
            ),
            Err(HostError::NotFound)
        );
    }

    #[test]
    fn a_link_in_place_of_an_account_folder_or_its_file_leads_nowhere() {
        let mut host = accounts_host();
        host.remove(&format!(r"{ACCOUNTS}\{ID_B}"));
        host.add_link(&format!(r"{ACCOUNTS}\{ID_B}"), r"C:\Other");
        host.remove(&format!(r"{ACCOUNTS}\{ID_A}\library.json"));
        host.add_link(
            &format!(r"{ACCOUNTS}\{ID_A}\library.json"),
            r"C:\Profile\u\Local\launcher\device.json",
        );
        let grants = Grants::resolve(&[accounts_grant()], &host);
        let guarded = GuardedHost::new(&host, &grants);
        let listed = guarded.list_dir(&path(ACCOUNTS), 100).unwrap();
        assert_eq!(listed.len(), 1, "a link is no account folder");
        let file = path(&format!(r"{ACCOUNTS}\{}\library.json", listed[0].name));
        assert_eq!(guarded.read_file(&file, 100), Err(HostError::InvalidPath));
        assert_eq!(guarded.stat(&file), Err(HostError::InvalidPath));
    }

    #[test]
    fn more_account_folders_than_the_limit_answer_too_many() {
        let mut host = accounts_host();
        for n in 0..MAX_ACCOUNT_FOLDERS {
            host.add_file(&format!(r"{ACCOUNTS}\{n:032x}\library.json"), b"x".to_vec());
        }
        let grants = Grants::resolve(&[accounts_grant()], &host);
        let guarded = GuardedHost::new(&host, &grants);
        assert_eq!(
            guarded.list_dir(&path(ACCOUNTS), 100),
            Err(HostError::TooManyEntries)
        );
        // A listing that asks for fewer than there are is too many as well.
        let host = accounts_host();
        let grants = Grants::resolve(&[accounts_grant()], &host);
        let guarded = GuardedHost::new(&host, &grants);
        assert_eq!(
            guarded.list_dir(&path(ACCOUNTS), 1),
            Err(HostError::TooManyEntries)
        );
    }

    /// `stat_paths` beside the grant (as in Epic's manifest) never answers in its root: the
    /// real id of an account folder, its login files or another spelling of a granted file
    /// give no kind, size or time; outside the root it answers as before.
    #[test]
    fn stat_paths_answers_nothing_in_an_account_root() {
        let host = accounts_host();
        let grants = Grants::resolve(&[accounts_grant(), Permission::StatPaths], &host);
        let guarded = GuardedHost::new(&host, &grants);
        for refused in [
            format!(r"{ACCOUNTS}\{ID_A}"),
            format!(r"{ACCOUNTS}\{ID_A}\auth\token.json"),
            format!(r"{ACCOUNTS}\{ID_A}\other.json"),
            format!(r"{ACCOUNTS}\{ID_A}\library.json."),
            format!(r"{ACCOUNTS}\{ID_A}\library.json "),
            format!(r"{ACCOUNTS}\notes.txt"),
            format!(r"{ACCOUNTS}.\{ID_A}\auth\token.json"),
            format!(r"{ACCOUNTS} \{ID_A}"),
            format!(r"C:\PROFILE\U\LOCAL\LAUNCHER\CACHE\ACCOUNT\{ID_A}\other.json"),
        ] {
            assert_eq!(
                guarded.stat(&path(&refused)),
                Err(HostError::NotAllowed),
                "{refused}"
            );
        }
        // The real id in place of an opaque one: no such account folder.
        assert_eq!(
            guarded.stat(&path(&format!(r"{ACCOUNTS}\{ID_A}\library.json"))),
            Err(HostError::NotFound)
        );
        // Outside the root `stat_paths` still answers, and a granted file through its
        // opaque name too.
        let outside = guarded.stat(&path(r"C:\Profile\u\Local\launcher\device.json"));
        assert_eq!(outside.map(|s| s.kind), Ok(EntryKind::File));
        let opaque = guarded.list_dir(&path(ACCOUNTS), 100).unwrap()[0]
            .name
            .clone();
        let granted = guarded.stat(&path(&format!(r"{ACCOUNTS}\{opaque}\library.json")));
        assert_eq!(granted.map(|s| s.kind), Ok(EntryKind::File));
    }

    #[test]
    fn an_account_grant_with_odd_names_allows_nothing() {
        let host = accounts_host();
        for (root, file) in [
            ("launcher/cache/account", "../device.json"),
            ("launcher/cache/account", r"auth\token.json"),
            ("launcher/cache/account", ""),
            ("launcher/cache/account", ".."),
            ("launcher/cache/account", "a:b"),
            ("", "library.json"),
            ("launcher/../launcher/cache/account", "library.json"),
        ] {
            let grants = Grants::resolve(
                &[Permission::AccountFiles {
                    root: FolderRoot {
                        known: KnownDir::LocalAppData,
                        path: root.into(),
                    },
                    files: vec![file.into(), "library.json".into()],
                }],
                &host,
            );
            let guarded = GuardedHost::new(&host, &grants);
            assert_eq!(
                guarded.list_dir(&path(ACCOUNTS), 100),
                Err(HostError::NotAllowed),
                "{root} {file}"
            );
        }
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
}
