//! Helpers shared by the tests of this crate: sample data and a file
//! system that "crashes" after a set number of operations.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::io::{self, Read, Write};
use std::path::Path;
use std::rc::Rc;

use uuid::Uuid;

use crate::fs::{DirItem, EntryMeta, Fs, Moved, NewFile, SaveDirItem, StdFs};
use crate::manifest::{Entry, GameInfo, RootInfo, SnapshotKind, SnapshotManifest};
use crate::names::{GameKey, RelPath, RootToken};
use crate::object_id::ObjectId;
use crate::writer::NewSnapshot;

pub fn game() -> GameInfo {
    GameInfo {
        key: GameKey::new("steam-1245620").unwrap(),
        title: "Example Game".into(),
        ext: BTreeMap::from([("steam".into(), "1245620".into())]),
    }
}

pub fn app_data() -> RootToken {
    RootToken::new("winAppData").unwrap()
}

pub fn new_snapshot() -> NewSnapshot {
    NewSnapshot {
        game: game(),
        device: Uuid::from_u128(0xd1a9),
        created_at: "2026-11-16T18:02:55Z".parse().unwrap(),
        kind: SnapshotKind::PreLaunch,
        session: None,
        parent: None,
        label: None,
        context: BTreeMap::from([("provider".into(), "steam".into())]),
        roots: BTreeMap::from([(
            app_data(),
            RootInfo {
                resolved: "<winAppData>".into(),
            },
        )]),
    }
}

pub fn sample_manifest() -> SnapshotManifest {
    let s = new_snapshot();
    SnapshotManifest {
        format: crate::manifest::MANIFEST_FORMAT,
        id: Uuid::from_u128(0x0193_a5e2),
        game: s.game,
        device: s.device,
        created_at: s.created_at,
        kind: s.kind,
        session: s.session,
        parent: s.parent,
        label: s.label,
        context: s.context,
        roots: s.roots,
        entries: vec![Entry {
            root: app_data(),
            path: RelPath::new("Game/save1.sav").unwrap(),
            object: ObjectId::of(b"save one"),
            size: 8,
            mtime_ns: Some(1_763_316_123_000_000_000),
        }],
        skipped: vec![],
        complete: true,
        rules: None,
        exclusions: None,
    }
}

/// A file system that works like [`StdFs`] for `budget` operations and then
/// fails every operation, as if the process had been killed at that point.
/// Every call counts, reads included, and so does every `write` on a file.
#[derive(Clone)]
pub struct CrashingFs {
    left: Rc<Cell<usize>>,
}

impl CrashingFs {
    pub fn new(budget: usize) -> Self {
        Self {
            left: Rc::new(Cell::new(budget)),
        }
    }

    fn spend(&self) -> io::Result<()> {
        spend(&self.left)
    }
}

fn spend(left: &Cell<usize>) -> io::Result<()> {
    match left.get() {
        0 => Err(io::Error::other("simulated crash")),
        n => {
            left.set(n - 1);
            Ok(())
        }
    }
}

pub struct CrashingFile {
    inner: std::fs::File,
    left: Rc<Cell<usize>>,
}

impl Write for CrashingFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        spend(&self.left)?;
        self.inner.write(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

impl NewFile for CrashingFile {
    fn sync(&mut self) -> io::Result<()> {
        spend(&self.left)?;
        self.inner.sync_all()
    }
}

pub struct CrashingReader {
    inner: std::fs::File,
    left: Rc<Cell<usize>>,
}

impl Read for CrashingReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        spend(&self.left)?;
        self.inner.read(buf)
    }
}

impl Fs for CrashingFs {
    type File = CrashingFile;
    type Reader = CrashingReader;
    type Lock = std::fs::File;

    fn create_dir_all(&self, path: &Path) -> io::Result<()> {
        self.spend()?;
        StdFs.create_dir_all(path)
    }
    fn create_new(&self, path: &Path) -> io::Result<CrashingFile> {
        self.spend()?;
        Ok(CrashingFile {
            inner: StdFs.create_new(path)?,
            left: self.left.clone(),
        })
    }
    fn open(&self, path: &Path) -> io::Result<CrashingReader> {
        self.spend()?;
        Ok(CrashingReader {
            inner: StdFs.open(path)?,
            left: self.left.clone(),
        })
    }
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.spend()?;
        StdFs.rename(from, to)
    }
    fn exists(&self, path: &Path) -> io::Result<bool> {
        self.spend()?;
        StdFs.exists(path)
    }
    fn list_dir(&self, path: &Path) -> io::Result<Vec<DirItem>> {
        self.spend()?;
        StdFs.list_dir(path)
    }
    fn remove_file(&self, path: &Path) -> io::Result<()> {
        self.spend()?;
        StdFs.remove_file(path)
    }
    fn sync_dir(&self, path: &Path) -> io::Result<()> {
        self.spend()?;
        StdFs.sync_dir(path)
    }
    fn lock_exclusive(&self, path: &Path) -> io::Result<std::fs::File> {
        self.spend()?;
        StdFs.lock_exclusive(path)
    }
    fn list_save_dir(&self, path: &Path) -> io::Result<Vec<SaveDirItem>> {
        self.spend()?;
        StdFs.list_save_dir(path)
    }
    fn metadata(&self, path: &Path) -> io::Result<EntryMeta> {
        self.spend()?;
        StdFs.metadata(path)
    }
    fn canonical(&self, path: &Path) -> io::Result<std::path::PathBuf> {
        self.spend()?;
        StdFs.canonical(path)
    }
    fn remove_dir(&self, path: &Path) -> io::Result<()> {
        self.spend()?;
        StdFs.remove_dir(path)
    }
    /// Two steps, like the real move, so a crash can fall between the
    /// hard link and the removal of the old name. Test folders always
    /// support hard links, so there is no fallback here.
    fn move_no_replace(&self, from: &Path, to: &Path) -> io::Result<Moved> {
        self.spend()?;
        std::fs::hard_link(from, to)?;
        self.spend()?;
        std::fs::remove_file(from)?;
        Ok(Moved::Linked)
    }
}

/// Makes `link` a link to the folder `target`, without admin rights: a
/// symbolic link on Linux, a junction on Windows.
///
/// No child process on Linux: a process started while another test holds
/// a vault inherits its lock file for a moment (that is how `flock` works
/// across `fork`), and that test's next open would see "the vault is in
/// use". Windows does not pass handles on unless asked, and has no other
/// way to make a junction without admin rights.
pub fn link_folder(target: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    {
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .unwrap();
        assert!(made.status.success(), "could not make a junction");
    }
}
