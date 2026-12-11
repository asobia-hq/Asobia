//! `FakeHost`: a `HostApi` with files, folders and registry values in
//! memory, for provider tests. Only built with the `fake-host` feature.
//!
//! It behaves like a real host where providers can tell the difference:
//! Windows names compare without letter case and with either separator,
//! limits are enforced, links are followed by `stat` and reads but shown
//! as links in listings, and the registry exists only on Windows.

use std::collections::{BTreeMap, BTreeSet};

use crate::host::{
    DirEntry, EntryKind, FsStat, HostApi, HostError, HostOs, KnownDir, RegistryKey, RegistryValue,
};
use crate::path::HostPath;

/// Links pointing at links are followed at most this many times.
const MAX_LINK_HOPS: usize = 8;

#[derive(Debug, Clone)]
enum Node {
    File(Vec<u8>),
    Dir,
    /// A link to another path (stored as given).
    Link(String),
}

#[derive(Debug, Clone)]
struct Entry {
    /// The last part of the path, spelled as it was added.
    name: String,
    node: Node,
}

/// An in-memory computer for tests.
#[derive(Debug, Clone)]
pub struct FakeHost {
    os: HostOs,
    /// Keyed by [`FakeHost::key`].
    entries: BTreeMap<String, Entry>,
    known: BTreeMap<KnownDir, HostPath>,
    registry: BTreeMap<(String, String, String), RegistryValue>,
    /// Keys of paths that refuse access.
    denied: BTreeSet<String>,
    /// The last change of a path, in seconds since the Unix epoch, where a
    /// test set one ([`FakeHost::touch`]); none elsewhere.
    times: BTreeMap<String, i64>,
}

impl FakeHost {
    pub fn new(os: HostOs) -> Self {
        Self {
            os,
            entries: BTreeMap::new(),
            known: BTreeMap::new(),
            registry: BTreeMap::new(),
            denied: BTreeSet::new(),
            times: BTreeMap::new(),
        }
    }

    /// Sets the last change `stat` reports for `path` (the path as found,
    /// after links): seconds since the Unix epoch.
    pub fn touch(&mut self, path: &str, modified_unix: i64) {
        self.times.insert(self.key(path), modified_unix);
    }

    /// Adds a file (and its parent folders).
    pub fn add_file(&mut self, path: &str, bytes: impl Into<Vec<u8>>) {
        self.add(path, Node::File(bytes.into()));
    }

    /// Adds an empty folder (and its parents).
    pub fn add_dir(&mut self, path: &str) {
        self.add(path, Node::Dir);
    }

    /// Adds a link at `path` that points to `target`.
    pub fn add_link(&mut self, path: &str, target: &str) {
        self.add(path, Node::Link(target.to_owned()));
    }

    /// Makes every access to `path` fail with `AccessDenied`. A listing of
    /// its folder still shows it, as a real system does. Creates `path`
    /// as a folder if it does not exist yet.
    pub fn deny(&mut self, path: &str) {
        let key = self.key(path);
        if !self.entries.contains_key(&key) {
            self.add_dir(path);
        }
        self.denied.insert(key);
    }

    /// Removes a path and everything below it.
    pub fn remove(&mut self, path: &str) {
        let key = self.key(path);
        let below = format!("{key}/");
        self.entries
            .retain(|k, _| k != &key && !k.starts_with(&below));
    }

    pub fn set_known_dir(&mut self, which: KnownDir, path: &str) {
        self.known.insert(which, HostPath::new(path));
    }

    pub fn set_registry(&mut self, key: &RegistryKey, value: RegistryValue) {
        self.registry.insert(self.registry_key(key), value);
    }

    /// The lookup key of a path: `/` between parts, no trailing one, and
    /// on Windows no letter case (see [`HostPath::comparison_key`]).
    fn key(&self, path: &str) -> String {
        HostPath::new(path).comparison_key(self.os)
    }

    /// What separates names here: on Linux and macOS `\` is an ordinary
    /// character of a name.
    fn separators(&self) -> &'static [char] {
        match self.os {
            HostOs::Windows => &['/', '\\'],
            HostOs::Linux | HostOs::MacOs => &['/'],
        }
    }

    fn last_part<'p>(&self, path: &'p str) -> &'p str {
        path.trim_end_matches(self.separators())
            .rsplit(self.separators())
            .next()
            .unwrap_or("")
    }

    fn registry_key(&self, key: &RegistryKey) -> (String, String, String) {
        (
            format!("{:?}", key.hive),
            key.path.to_lowercase(),
            key.value.to_lowercase(),
        )
    }

    fn add(&mut self, path: &str, node: Node) {
        let key = self.key(path);
        self.add_parents(&key, path);
        let name = self.last_part(path).to_owned();
        self.entries.insert(key, Entry { name, node });
    }

    fn add_parents(&mut self, key: &str, path: &str) {
        let key_parts: Vec<&str> = key.split('/').collect();
        let path_parts: Vec<&str> = path
            .split(self.separators())
            .filter(|p| !p.is_empty() && *p != ".")
            .collect();
        // The first part may be empty (a Unix path starts with `/`).
        let skip = key_parts.len().saturating_sub(path_parts.len());
        for depth in 1..key_parts.len() {
            let parent_key = key_parts[..depth].join("/");
            if parent_key.is_empty() || self.entries.contains_key(&parent_key) {
                continue;
            }
            let name = depth
                .checked_sub(skip + 1)
                .and_then(|i| path_parts.get(i))
                .copied()
                .unwrap_or("")
                .to_owned();
            self.entries.insert(
                parent_key,
                Entry {
                    name,
                    node: Node::Dir,
                },
            );
        }
    }

    /// Finds the node at `path`, following links anywhere on the way.
    /// Like a real host, a path that is not local and absolute is refused
    /// before anything is looked up (see the rules on [`HostApi`]).
    fn resolve(&self, path: &str) -> Result<(String, &Node), HostError> {
        if !HostPath::new(path).is_local_absolute(self.os) {
            return Err(HostError::InvalidPath);
        }
        let full = self.key(path);
        let mut hops = 0;
        let mut current = String::new();
        for (i, part) in full.split('/').enumerate() {
            current = if i == 0 {
                part.to_owned()
            } else {
                format!("{current}/{part}")
            };
            if current.is_empty() {
                continue; // the empty first part of a Unix path
            }
            loop {
                if self.denied.contains(&current) {
                    return Err(HostError::AccessDenied);
                }
                let entry = self.entries.get(&current).ok_or(HostError::NotFound)?;
                match &entry.node {
                    Node::Link(target) => {
                        hops += 1;
                        if hops > MAX_LINK_HOPS {
                            return Err(HostError::Io);
                        }
                        current = self.key(target);
                    }
                    Node::File(_) | Node::Dir => break,
                }
            }
        }
        let entry = self.entries.get(&current).ok_or(HostError::NotFound)?;
        Ok((current, &entry.node))
    }
}

impl HostApi for FakeHost {
    fn os(&self) -> HostOs {
        self.os
    }

    fn known_dir(&self, which: KnownDir) -> Result<HostPath, HostError> {
        self.known
            .get(&which)
            .cloned()
            .ok_or(HostError::NotSupported)
    }

    fn stat(&self, path: &HostPath) -> Result<FsStat, HostError> {
        let (key, node) = self.resolve(path.as_str())?;
        let (kind, size) = match node {
            Node::File(bytes) => (EntryKind::File, bytes.len() as u64),
            _ => (EntryKind::Dir, 0),
        };
        Ok(FsStat {
            kind,
            size,
            modified_unix: self.times.get(&key).copied(),
            modified_nanos: None,
        })
    }

    fn list_dir(&self, dir: &HostPath, max_entries: u32) -> Result<Vec<DirEntry>, HostError> {
        let (key, node) = self.resolve(dir.as_str())?;
        if !matches!(node, Node::Dir) {
            return Err(HostError::InvalidPath);
        }
        let prefix = format!("{key}/");
        let mut out = Vec::new();
        for (child_key, entry) in self.entries.range(prefix.clone()..) {
            let Some(rest) = child_key.strip_prefix(&prefix) else {
                break;
            };
            if rest.contains('/') {
                continue;
            }
            if out.len() as u64 >= u64::from(max_entries) {
                return Err(HostError::TooManyEntries);
            }
            let kind = match entry.node {
                Node::File(_) => EntryKind::File,
                Node::Dir => EntryKind::Dir,
                Node::Link(_) => EntryKind::Link,
            };
            out.push(DirEntry {
                name: entry.name.clone(),
                kind,
            });
        }
        Ok(out)
    }

    fn read_file(&self, path: &HostPath, max_bytes: u64) -> Result<Vec<u8>, HostError> {
        match self.resolve(path.as_str())? {
            (_, Node::File(bytes)) if bytes.len() as u64 > max_bytes => Err(HostError::TooLarge),
            (_, Node::File(bytes)) => Ok(bytes.clone()),
            _ => Err(HostError::InvalidPath),
        }
    }

    fn read_registry(&self, key: &RegistryKey) -> Result<Option<RegistryValue>, HostError> {
        if self.os != HostOs::Windows {
            return Err(HostError::NotSupported);
        }
        Ok(self.registry.get(&self.registry_key(key)).cloned())
    }
    fn stat_within(&self, root: &HostPath, rel: &[&str]) -> Result<FsStat, HostError> {
        self.stat(&self.within(root, rel)?)
    }

    fn list_dir_within(
        &self,
        root: &HostPath,
        rel: &[&str],
        max_entries: u32,
    ) -> Result<Vec<DirEntry>, HostError> {
        self.list_dir(&self.within(root, rel)?, max_entries)
    }

    fn read_file_within(
        &self,
        root: &HostPath,
        rel: &[&str],
        max_bytes: u64,
    ) -> Result<Vec<u8>, HostError> {
        self.read_file(&self.within(root, rel)?, max_bytes)
    }

    // The fake has no hard links: one name is one file.
    fn stat_single_file_within(&self, root: &HostPath, rel: &[&str]) -> Result<FsStat, HostError> {
        if rel.is_empty() {
            return Err(HostError::InvalidPath);
        }
        self.stat_within(root, rel)
    }

    fn read_single_file_within(
        &self,
        root: &HostPath,
        rel: &[&str],
        max_bytes: u64,
    ) -> Result<Vec<u8>, HostError> {
        if rel.is_empty() {
            return Err(HostError::InvalidPath);
        }
        self.read_file_within(root, rel, max_bytes)
    }
}

impl FakeHost {
    /// `rel` joined under `root`, refusing names that are not plain and any
    /// link on the way (as a real host does when it walks by handle).
    fn within(&self, root: &HostPath, rel: &[&str]) -> Result<HostPath, HostError> {
        let mut path = root.clone();
        for name in rel {
            let plain = !name.is_empty()
                && *name != "."
                && *name != ".."
                && !name.contains(['/', '\\', '\0'])
                && !(self.os == HostOs::Windows && name.contains(':'));
            if !plain {
                return Err(HostError::InvalidPath);
            }
            let entries = self.list_dir(&path, u32::MAX)?;
            if entries
                .iter()
                .any(|e| e.kind == EntryKind::Link && self.same_name(&e.name, name))
            {
                return Err(HostError::InvalidPath);
            }
            path = path.join(name);
        }
        Ok(path)
    }

    fn same_name(&self, a: &str, b: &str) -> bool {
        if self.os == HostOs::Windows {
            a.to_lowercase() == b.to_lowercase()
        } else {
            a == b
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(entries: &[DirEntry]) -> Vec<&str> {
        entries.iter().map(|e| e.name.as_str()).collect()
    }

    #[test]
    fn windows_paths_ignore_case_and_separator() {
        let mut host = FakeHost::new(HostOs::Windows);
        host.add_file(r"C:\Games\Steam\steamapps\a.acf", b"x".to_vec());
        let read = host.read_file(&HostPath::new("c:/games/steam/STEAMAPPS/A.ACF"), 10);
        assert_eq!(read, Ok(b"x".to_vec()));
        let list = host.list_dir(&HostPath::new("c:/games/steam"), 10);
        assert_eq!(list.as_deref().map(names), Ok(vec!["steamapps"]));
    }

    #[test]
    fn unix_paths_keep_case_and_list_only_children() {
        let mut host = FakeHost::new(HostOs::Linux);
        host.add_file("/srv/a/b/c.txt", b"1".to_vec());
        host.add_file("/srv/a/d.txt", b"2".to_vec());
        assert_eq!(
            host.read_file(&HostPath::new("/srv/A/d.txt"), 10),
            Err(HostError::NotFound)
        );
        let list = host.list_dir(&HostPath::new("/srv/a"), 10);
        assert_eq!(list.as_deref().map(names), Ok(vec!["b", "d.txt"]));
    }

    #[test]
    fn paths_that_are_not_local_are_refused() {
        let mut host = FakeHost::new(HostOs::Windows);
        for path in [
            r"\\attacker\share",
            r"\\?\C:\x",
            r"relative\x",
            r"C:\a\..\x",
        ] {
            host.add_file(&format!(r"{path}\f"), b"1".to_vec());
            let file = HostPath::new(format!(r"{path}\f"));
            assert_eq!(
                host.read_file(&file, 10),
                Err(HostError::InvalidPath),
                "{path}"
            );
            assert_eq!(host.stat(&file), Err(HostError::InvalidPath), "{path}");
            assert_eq!(
                host.list_dir(&HostPath::new(path), 10),
                Err(HostError::InvalidPath),
                "{path}"
            );
        }
    }

    #[test]
    fn on_linux_a_backslash_is_part_of_a_name() {
        let mut host = FakeHost::new(HostOs::Linux);
        host.add_file(r"/srv/a\b.txt", b"1".to_vec());
        let list = host.list_dir(&HostPath::new("/srv"), 10);
        assert_eq!(list.as_deref().map(names), Ok(vec![r"a\b.txt"]));
        assert_eq!(
            host.read_file(&HostPath::new("/srv/a/b.txt"), 10),
            Err(HostError::NotFound)
        );
    }

    #[test]
    fn limits_and_links_and_denied() {
        let mut host = FakeHost::new(HostOs::Linux);
        host.add_file("/srv/real/f", vec![0; 100]);
        host.add_link("/srv/link", "/srv/real");
        host.deny("/srv/secret");
        assert_eq!(
            host.read_file(&HostPath::new("/srv/link/f"), 100)
                .map(|b| b.len()),
            Ok(100)
        );
        assert_eq!(
            host.list_dir(&HostPath::new("/srv/link"), 10)
                .map(|l| l.len()),
            Ok(1)
        );
        assert_eq!(
            host.read_file(&HostPath::new("/srv/real/f"), 99),
            Err(HostError::TooLarge)
        );
        assert_eq!(
            host.list_dir(&HostPath::new("/srv"), 2),
            Err(HostError::TooManyEntries)
        );
        assert_eq!(
            host.stat(&HostPath::new("/srv/secret")),
            Err(HostError::AccessDenied)
        );
    }

    #[test]
    fn registry_only_on_windows() {
        let key = RegistryKey {
            hive: crate::host::RegistryHive::CurrentUser,
            path: r"Software\Valve\Steam".into(),
            value: "SteamPath".into(),
        };
        let mut win = FakeHost::new(HostOs::Windows);
        win.set_registry(&key, RegistryValue::String("c:/steam".into()));
        assert_eq!(
            win.read_registry(&key),
            Ok(Some(RegistryValue::String("c:/steam".into())))
        );
        let linux = FakeHost::new(HostOs::Linux);
        assert_eq!(linux.read_registry(&key), Err(HostError::NotSupported));
    }
}
