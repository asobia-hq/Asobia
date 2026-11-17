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
    // ----- added for garbage collection and restore ---------------------------
    fn remove_empty_dir(&self, path: &Path) -> io::Result<()> {
        self.spend()?;
        StdFs.remove_empty_dir(path)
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

// ----- added for retention and garbage collection ----------------------------

/// A time from its RFC 3339 text, such as `2026-11-17T09:00:00Z`.
pub fn at(text: &str) -> jiff::Timestamp {
    text.parse().unwrap()
}

/// Takes a snapshot of `files` (paths under the `winAppData` root) at
/// `created_at`, of the given kind, and returns where its manifest is.
pub fn snapshot_at<F: Fs>(
    vault: &crate::vault::Vault<F>,
    created_at: &str,
    kind: SnapshotKind,
    files: &[(&str, &[u8])],
) -> crate::vault::ManifestRef {
    let info = NewSnapshot {
        created_at: at(created_at),
        kind,
        ..new_snapshot()
    };
    let mut writer = vault.begin_snapshot(info).unwrap();
    for (path, content) in files {
        writer
            .add_file(
                &app_data(),
                RelPath::new(*path).unwrap(),
                &mut &content[..],
                None,
            )
            .unwrap();
    }
    let manifest = writer.finish().unwrap();
    crate::vault::ManifestRef {
        game: manifest.game.key.clone(),
        file_name: manifest.file_name(),
    }
}

/// Leaves an unfinished restore of `target` in the vault, as a crash in
/// the middle of a restore would: a journal in state `swapping` that names
/// `target` and `pre_restore`. Written as plain JSON, in the format of
/// `docs/spec/restore.md`, so the test does not lean on restore's code.
pub fn pending_restore(
    vault: &crate::vault::Vault,
    target: &crate::vault::ManifestRef,
    pre_restore: &crate::vault::ManifestRef,
) -> uuid::Uuid {
    let op = Uuid::from_u128(0x0e57);
    let target_id = vault.read_manifest(target).unwrap().id;
    let pre_restore_id = vault.read_manifest(pre_restore).unwrap().id;
    let folder = vault.dir().join("restores").join(target.game.as_str());
    std::fs::create_dir_all(&folder).unwrap();
    let journal = serde_json::json!({
        "format": 1,
        "op": op,
        "game": target.game.as_str(),
        "target": target_id,
        "pre_restore": pre_restore_id,
        "state": "swapping",
        "roots": {},
        "steps": [],
    });
    std::fs::write(folder.join(format!("{op}.json")), journal.to_string()).unwrap();
    op
}

/// Every file under `dir`, as paths relative to it with `/`, sorted.
pub fn files_under(dir: &Path) -> Vec<String> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(base, &path, out);
            } else {
                let rel = path.strip_prefix(base).unwrap();
                out.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

/// Copies a folder tree. Lets every crash step start from the same vault
/// without building it again.
pub fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// A callback that sees the source and target of a rename.
type RenameHook = Box<dyn FnMut(&Path, &Path)>;

/// A file system that works like [`StdFs`] and calls a hook before every
/// rename. Lets a test change the disk in the middle of an operation, the
/// way a sync tool could. It can also refuse to look at one entry.
pub struct HookFs {
    hook: std::cell::RefCell<RenameHook>,
    /// `metadata` of an entry with this name fails with "access denied".
    deny_metadata: Option<&'static str>,
}

impl HookFs {
    pub fn new(hook: impl FnMut(&Path, &Path) + 'static) -> Self {
        Self {
            hook: std::cell::RefCell::new(Box::new(hook)),
            deny_metadata: None,
        }
    }

    /// Looking at an entry named `name` fails with "access denied".
    pub fn denying_metadata_of(name: &'static str) -> Self {
        Self {
            deny_metadata: Some(name),
            ..Self::new(|_, _| {})
        }
    }
}

impl Fs for HookFs {
    type File = std::fs::File;
    type Reader = std::fs::File;
    type Lock = std::fs::File;

    fn create_dir_all(&self, path: &Path) -> io::Result<()> {
        StdFs.create_dir_all(path)
    }
    fn create_new(&self, path: &Path) -> io::Result<std::fs::File> {
        StdFs.create_new(path)
    }
    fn open(&self, path: &Path) -> io::Result<std::fs::File> {
        StdFs.open(path)
    }
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        (self.hook.borrow_mut())(from, to);
        StdFs.rename(from, to)
    }
    fn exists(&self, path: &Path) -> io::Result<bool> {
        StdFs.exists(path)
    }
    fn list_dir(&self, path: &Path) -> io::Result<Vec<DirItem>> {
        StdFs.list_dir(path)
    }
    fn remove_file(&self, path: &Path) -> io::Result<()> {
        StdFs.remove_file(path)
    }
    fn sync_dir(&self, path: &Path) -> io::Result<()> {
        StdFs.sync_dir(path)
    }
    fn lock_exclusive(&self, path: &Path) -> io::Result<std::fs::File> {
        StdFs.lock_exclusive(path)
    }
    fn list_save_dir(&self, path: &Path) -> io::Result<Vec<SaveDirItem>> {
        StdFs.list_save_dir(path)
    }
    fn metadata(&self, path: &Path) -> io::Result<EntryMeta> {
        if self
            .deny_metadata
            .is_some_and(|name| path.file_name() == Some(name.as_ref()))
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        StdFs.metadata(path)
    }
    fn canonical(&self, path: &Path) -> io::Result<std::path::PathBuf> {
        StdFs.canonical(path)
    }
    fn remove_empty_dir(&self, path: &Path) -> io::Result<()> {
        StdFs.remove_empty_dir(path)
    }
    fn move_no_replace(&self, from: &Path, to: &Path) -> io::Result<Moved> {
        StdFs.move_no_replace(from, to)
    }
}
