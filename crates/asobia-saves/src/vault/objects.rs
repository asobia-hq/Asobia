//! Objects: the stored contents of saved files.
//!
//! An object is one file's content, zstd-compressed, named by the BLAKE3
//! hash of the uncompressed content. The same content is stored once.
//! Objects are never changed and never deleted here. Only garbage
//! collection removes them, and only through the quarantine (`gc.rs`).

use std::io::{self, Read, Write};
use std::path::Path;

use uuid::Uuid;

use super::{DAMAGED, OBJECTS, Vault, shown_path};
use crate::error::SavesError;
use crate::fs::Fs;
use crate::hashing::{HashingReader, HashingWriter, NoteErrors};
use crate::object_id::ObjectId;

/// zstd level 3: the library default, fast with a good ratio.
const ZSTD_LEVEL: i32 = 3;

/// An object after it was stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoredObject {
    pub id: ObjectId,
    /// Uncompressed size in bytes.
    pub size: u64,
}

impl<F: Fs> Vault<F> {
    /// Stores the content read from `content` and returns its id.
    ///
    /// If the same content is already stored and intact (or stored but
    /// unreadable right now), nothing new is written. If it is stored but
    /// damaged, the fresh copy replaces it in one rename. A freshly written
    /// object is read back and checked against its hash.
    ///
    /// A [`SavesError::SourceRead`] error means `content` itself could not
    /// be read; the vault is fine.
    pub fn put_object(&self, content: &mut dyn Read) -> Result<StoredObject, SavesError> {
        let (draft, mut file) = self.new_draft()?;
        let stored = match compress_into(content, &mut file) {
            Ok(stored) => stored,
            Err(err) => {
                drop(file);
                self.drop_draft(&draft);
                return Err(err);
            }
        };

        let path = stored.id.vault_path();
        if self.has_object(stored.id)? {
            match self.check_object(stored.id) {
                Ok(()) => {
                    drop(file);
                    self.drop_draft(&draft);
                    return Ok(stored);
                }
                // The stored copy rotted. Our draft has the same content,
                // intact: `publish` below renames it over the damaged file
                // in one step, so there is no moment without the object.
                Err(SavesError::ObjectCorrupt(_)) => {}
                // Proven missing between the two calls: publish ours.
                Err(SavesError::ObjectMissing(_)) => {}
                // Cannot be read right now (locked by a scanner, offline
                // cloud placeholder). It was checked when it was written,
                // and a lock is no sign of damage, so it is used as it is.
                // `verify` checks it again later.
                Err(_) => {
                    drop(file);
                    self.drop_draft(&draft);
                    return Ok(stored);
                }
            }
        }
        if let Some(parent) = path.parent() {
            self.ensure_dir(parent)?;
        }
        self.publish(&draft, file, &path)?;

        if let Err(err) = self.check_object(stored.id) {
            // Only a proven mismatch moves the object. Any other error (a
            // locked file, a slow disk) leaves it where it is: another
            // snapshot may already point at it.
            if matches!(err, SavesError::ObjectCorrupt(_)) {
                self.move_to_damaged(stored.id)?;
            }
            return Err(err);
        }
        Ok(stored)
    }

    pub fn has_object(&self, id: ObjectId) -> Result<bool, SavesError> {
        let path = id.vault_path();
        self.fs()
            .exists(&self.dir().join(&path))
            .map_err(SavesError::io("check", shown_path(&path)))
    }

    /// Writes the original content of an object into `out` and checks it
    /// against the hash. Returns the size.
    ///
    /// `out` receives bytes before the check is finished. A caller that
    /// must never see bad data writes into a draft and keeps it only if
    /// this returns `Ok` (see `export.rs`).
    pub fn read_object(&self, id: ObjectId, out: &mut dyn Write) -> Result<u64, SavesError> {
        self.read_object_at(&id.vault_path(), id, out)
    }

    /// Like [`Vault::read_object`], for a copy of object `id` stored at
    /// `path` (relative to the vault), such as a copy in the quarantine.
    pub(crate) fn read_object_at(
        &self,
        path: &Path,
        id: ObjectId,
        out: &mut dyn Write,
    ) -> Result<u64, SavesError> {
        let file = match self.fs().open(&self.dir().join(path)) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Err(SavesError::ObjectMissing(id));
            }
            Err(e) => return Err(SavesError::io("open", shown_path(path))(e)),
        };
        // Reading the object file (disk problem), decompressing (damaged
        // object) and writing to `out` can each fail. The adapters remember
        // which side failed.
        let mut disk = NoteErrors::new(file);
        let mut hashing = HashingWriter::new(out);
        let copied = zstd::Decoder::new(&mut disk)
            .and_then(|mut decoder| io::copy(&mut decoder, &mut hashing));
        if let Some(e) = disk.error.take() {
            return Err(SavesError::io("read", shown_path(path))(e));
        }
        if let Some(e) = hashing.error.take() {
            return Err(SavesError::OutputWrite(e));
        }
        if copied.is_err() {
            return Err(SavesError::ObjectCorrupt(id));
        }
        let (hash, size) = hashing.finish();
        if ObjectId::from_hash(hash) != id {
            return Err(SavesError::ObjectCorrupt(id));
        }
        Ok(size)
    }

    /// Checks one object without keeping its content.
    pub fn check_object(&self, id: ObjectId) -> Result<(), SavesError> {
        self.read_object(id, &mut io::sink()).map(|_| ())
    }

    /// Moves a damaged object to `damaged/<hex>-<new id>`, out of the way of
    /// new snapshots but kept for a human to look at. Nothing clears
    /// `damaged/` automatically.
    fn move_to_damaged(&self, id: ObjectId) -> Result<(), SavesError> {
        let from = id.vault_path();
        let to = std::path::Path::new(DAMAGED).join(format!("{}-{}", id.to_hex(), Uuid::now_v7()));
        self.ensure_dir(std::path::Path::new(DAMAGED))?;
        self.fs()
            .rename(&self.dir().join(&from), &self.dir().join(&to))
            .map_err(SavesError::io("move damaged object", shown_path(&from)))
    }
}

// ----- added for garbage collection: listing stored objects ---------------

impl<F: Fs> Vault<F> {
    /// Every object stored under `root` (relative to the vault; empty for
    /// the vault itself, `trash/<batch>` for a quarantine batch), found by
    /// listing `<root>/objects/`. A file counts only when its folder and
    /// name together are exactly an object path (`<2 hex>/<62 hex>`);
    /// anything else is not ours and is left out. A link among the
    /// `<2 hex>` folders is not a folder ([`crate::fs::DirItem::is_dir`])
    /// and is never entered. `<root>/objects` itself is listed as given;
    /// the quarantine checks that it is a real folder before calling this.
    pub(crate) fn objects_in(&self, root: &Path) -> Result<Vec<ObjectId>, SavesError> {
        let base = root.join(OBJECTS);
        let list = |path: &Path| {
            self.fs()
                .list_dir(&self.dir().join(path))
                .map_err(SavesError::io("list", shown_path(path)))
        };
        let mut found = Vec::new();
        for folder in list(&base)?.into_iter().filter(|i| i.is_dir) {
            let files = list(&base.join(&folder.name))?;
            found.extend(
                files
                    .into_iter()
                    .filter(|i| !i.is_dir)
                    .filter_map(|i| object_at(&folder.name, &i.name)),
            );
        }
        Ok(found)
    }
}

/// The object whose path is `<folder>/<file>` under `objects/`, if these
/// names are exactly that. The round trip through [`ObjectId::vault_path`]
/// rules out every other spelling.
fn object_at(folder: &str, file: &str) -> Option<ObjectId> {
    let id = ObjectId::parse(&format!("b3:{folder}{file}")).ok()?;
    let expected = Path::new(OBJECTS).join(folder).join(file);
    (id.vault_path() == expected).then_some(id)
}

/// Compresses `content` into `out` while hashing it.
fn compress_into(content: &mut dyn Read, out: &mut dyn Write) -> Result<StoredObject, SavesError> {
    let mut source = HashingReader::new(content);
    let mut encoder =
        zstd::Encoder::new(out, ZSTD_LEVEL).map_err(SavesError::io("compress", "tmp"))?;
    let copied = io::copy(&mut source, &mut encoder);
    if let Some(e) = source.error.take() {
        return Err(SavesError::SourceRead(e));
    }
    copied
        .and_then(|_| encoder.finish().map(|_| ()))
        .map_err(SavesError::io("write draft", "tmp"))?;
    let (hash, size) = source.finish();
    Ok(StoredObject {
        id: ObjectId::from_hash(hash),
        size,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::Vault;

    fn new_vault() -> (tempfile::TempDir, Vault) {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open_or_create(dir.path()).unwrap();
        (dir, vault)
    }

    fn put(vault: &Vault, content: &[u8]) -> ObjectId {
        vault.put_object(&mut &content[..]).unwrap().id
    }

    fn drafts(dir: &std::path::Path) -> usize {
        std::fs::read_dir(dir.join("tmp")).unwrap().count()
    }

    #[test]
    fn objects_round_trip_and_are_stored_once() {
        let (dir, vault) = new_vault();
        let id = put(&vault, b"my precious save");
        assert_eq!(id, ObjectId::of(b"my precious save"));
        assert_eq!(put(&vault, b"my precious save"), id);

        let mut out = Vec::new();
        assert_eq!(vault.read_object(id, &mut out).unwrap(), 16);
        assert_eq!(out, b"my precious save");

        // The file on disk is plain zstd, so `zstd -d` gets the save back.
        let raw = std::fs::read(dir.path().join(id.vault_path())).unwrap();
        assert_eq!(zstd::decode_all(&raw[..]).unwrap(), b"my precious save");
        assert_eq!(drafts(dir.path()), 0, "no drafts are left behind");
    }

    #[test]
    fn empty_and_large_objects() {
        let (_dir, vault) = new_vault();
        let big: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
        for content in [&b""[..], &big[..]] {
            let stored = vault.put_object(&mut &content[..]).unwrap();
            assert_eq!(stored.size, content.len() as u64);
            let mut out = Vec::new();
            vault.read_object(stored.id, &mut out).unwrap();
            assert!(out == content);
        }
    }

    /// Invariant 2: a stored object never changes. Storing other content,
    /// or the same content again, leaves its bytes exactly as they were.
    #[test]
    fn stored_objects_never_change() {
        let (dir, vault) = new_vault();
        let id = put(&vault, b"first");
        let path = dir.path().join(id.vault_path());
        let before = std::fs::read(&path).unwrap();
        put(&vault, b"second");
        put(&vault, b"first");
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }

    #[test]
    fn damaged_objects_are_reported() {
        let (dir, vault) = new_vault();
        let id = put(&vault, b"will be damaged");
        let path = dir.path().join(id.vault_path());

        std::fs::write(&path, zstd::encode_all(&b"something else"[..], 3).unwrap()).unwrap();
        assert!(
            matches!(vault.check_object(id), Err(SavesError::ObjectCorrupt(_))),
            "valid zstd, wrong content"
        );

        std::fs::write(&path, b"garbage").unwrap();
        assert!(
            matches!(vault.check_object(id), Err(SavesError::ObjectCorrupt(_))),
            "not zstd at all"
        );

        std::fs::remove_file(&path).unwrap();
        assert!(matches!(
            vault.check_object(id),
            Err(SavesError::ObjectMissing(_))
        ));
    }

    /// A damaged stored copy is not reused: the fresh content replaces it.
    #[test]
    fn storing_again_heals_a_damaged_object() {
        let (dir, vault) = new_vault();
        let id = put(&vault, b"precious");
        let path = dir.path().join(id.vault_path());
        std::fs::write(&path, b"rotten").unwrap();

        assert_eq!(put(&vault, b"precious"), id);
        vault.check_object(id).unwrap();
        // The fresh copy replaced the damaged one in a single rename.
        assert_eq!(
            std::fs::read_dir(dir.path().join("damaged"))
                .unwrap()
                .count(),
            0
        );
    }

    #[test]
    fn only_exact_object_paths_are_listed() {
        let (dir, vault) = new_vault();
        let id = put(&vault, b"listed");
        let hex = id.to_hex();
        let objects = dir.path().join("objects");
        // Near misses: wrong split, extra text, not hex, a folder. (No
        // upper-case copy: on Windows it would be the real file.)
        let fakes = [
            objects.join(&hex[..3]).join(&hex[3..]),
            objects.join(&hex[..2]).join(format!("{}.part", &hex[2..])),
            objects.join("zz").join(&hex[2..]),
        ];
        for fake in &fakes {
            std::fs::create_dir_all(fake.parent().unwrap()).unwrap();
            std::fs::write(fake, b"x").unwrap();
        }
        std::fs::create_dir_all(objects.join(&hex[..2]).join("sub")).unwrap();
        assert_eq!(vault.objects_in(Path::new("")).unwrap(), vec![id]);
    }

    #[test]
    fn a_failing_source_is_told_apart_from_the_vault() {
        struct Locked;
        impl Read for Locked {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "locked by the game",
                ))
            }
        }
        let (dir, vault) = new_vault();
        let err = vault.put_object(&mut Locked).unwrap_err();
        assert!(matches!(err, SavesError::SourceRead(_)), "{err:?}");
        assert_eq!(drafts(dir.path()), 0);
    }
}
