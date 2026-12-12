//! The legendary program on this computer: where it lies, whether it is the pinned one,
//! and how a download becomes it.
//!
//! ```text
//! <data>/tools/legendary/
//!   0.21.1/legendary.exe   the pinned program, checked (size and SHA-256) before every run
//!   tmp/                   its TEMP: PyInstaller unpacks itself here (`_MEI*`), cleared of
//!                          what earlier runs left when the daemon starts
//!   probe/                 the configuration folder of `-V`, which needs no account
//! ```
//!
//! A download is written to a draft beside the program while its SHA-256 is counted;
//! only a draft of the pinned size and hash is renamed into place. A program that does
//! not match is never run ([`ToolState::Bad`]): the next sign-in downloads it again.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::pin::Pin;

/// What the program is like now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolState {
    /// Nothing is pinned for this computer's system.
    Unsupported,
    /// Not downloaded yet.
    Missing,
    /// There, and the pinned one.
    Ready,
    /// There, but not the pinned one: it never runs.
    Bad,
}

/// Why the program cannot run, or a download did not become it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolError {
    Unsupported,
    Missing,
    Bad,
    /// The disk refused (a full disk, a folder that cannot be written).
    Io,
    /// The download failed; the network's machine key.
    Download(String),
}

impl ToolError {
    pub fn key(&self) -> &str {
        match self {
            Self::Unsupported => "unsupported",
            Self::Missing => "missing",
            Self::Bad => "bad",
            Self::Io => "io",
            Self::Download(key) => key,
        }
    }
}

/// See the module docs.
pub struct Tool {
    dir: PathBuf,
    program: Option<PathBuf>,
    pin: Option<Pin>,
}

impl Tool {
    /// The program of `pin` under `<data>/tools/legendary`; `None`: nothing pinned for
    /// this system.
    pub fn new(data_dir: &Path, pin: Option<Pin>) -> Self {
        let dir = data_dir.join("tools").join("legendary");
        let program = pin
            .as_ref()
            .map(|p| dir.join(&p.version).join("legendary.exe"));
        Self { dir, program, pin }
    }

    /// A program somewhere else, checked against `pin` all the same (tests: the fake
    /// legendary).
    pub fn at(data_dir: &Path, program: PathBuf, pin: Pin) -> Self {
        Self {
            dir: data_dir.join("tools").join("legendary"),
            program: Some(program),
            pin: Some(pin),
        }
    }

    pub fn pin(&self) -> Option<&Pin> {
        self.pin.as_ref()
    }

    /// Where the program is or would be, unchecked; `None`: nothing pinned.
    pub fn program(&self) -> Option<&Path> {
        self.program.as_deref()
    }

    pub fn state(&self) -> ToolState {
        match self.verified() {
            Ok(_) => ToolState::Ready,
            Err(ToolError::Unsupported) => ToolState::Unsupported,
            Err(ToolError::Missing) => ToolState::Missing,
            Err(_) => ToolState::Bad,
        }
    }

    /// The program, once it proved to be the pinned one (size and SHA-256, read again
    /// now).
    pub fn verified(&self) -> Result<PathBuf, ToolError> {
        let (Some(program), Some(pin)) = (&self.program, &self.pin) else {
            return Err(ToolError::Unsupported);
        };
        let meta = match std::fs::symlink_metadata(program) {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(ToolError::Missing),
            Err(_) => return Err(ToolError::Io),
        };
        if !meta.is_file() || meta.len() != pin.size {
            return Err(ToolError::Bad);
        }
        let file = std::fs::File::open(program).map_err(|_| ToolError::Io)?;
        match sha256_of(file) {
            Ok((hash, len)) if len == pin.size && hash == pin.sha256 => Ok(program.clone()),
            Ok(_) => Err(ToolError::Bad),
            Err(_) => Err(ToolError::Io),
        }
    }

    /// Downloads the program: `download` writes the body to the sink it is given and
    /// returns its length, or the network's machine key. Only a body of the pinned size
    /// and SHA-256 becomes the program; anything else is thrown away ([`ToolError::Bad`]).
    pub fn install(
        &self,
        download: &mut dyn FnMut(&mut dyn Write) -> Result<u64, String>,
    ) -> Result<PathBuf, ToolError> {
        let (Some(program), Some(pin)) = (&self.program, &self.pin) else {
            return Err(ToolError::Unsupported);
        };
        let folder = program.parent().ok_or(ToolError::Io)?;
        std::fs::create_dir_all(folder).map_err(|_| ToolError::Io)?;
        let mut draft_name = program.as_os_str().to_owned();
        draft_name.push(".part");
        let draft = PathBuf::from(draft_name);
        let file = std::fs::File::create(&draft).map_err(|_| ToolError::Io)?;
        let mut sink = Counting {
            file,
            hash: Sha256::new(),
            len: 0,
            max: pin.size,
        };
        let result = download(&mut sink);
        let Counting {
            file, hash, len, ..
        } = sink;
        let synced = file.sync_all();
        drop(file);
        let fail = |e: ToolError| {
            let _ = std::fs::remove_file(&draft);
            Err(e)
        };
        if let Err(key) = result {
            return fail(ToolError::Download(key));
        }
        if synced.is_err() {
            return fail(ToolError::Io);
        }
        if len != pin.size || hex(&hash.finalize()) != pin.sha256 {
            return fail(ToolError::Bad);
        }
        if std::fs::rename(&draft, program).is_err() {
            return fail(ToolError::Io);
        }
        Ok(program.clone())
    }

    /// The program's TEMP folder.
    pub fn temp_dir(&self) -> PathBuf {
        self.dir.join("tmp")
    }

    /// The configuration folder of runs without an account (`-V`).
    pub fn probe_dir(&self) -> PathBuf {
        self.dir.join("probe")
    }

    /// Deletes what earlier runs left in its TEMP (a run's own `run-*` folder that could
    /// not go when it ended, `_MEI*` folders of older Asobias). Only while no run is on its
    /// way: the daemon calls it as it starts.
    pub fn clean_temp(&self) {
        let Ok(entries) = std::fs::read_dir(self.temp_dir()) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let ours = name.starts_with("_MEI") || name.starts_with("run-");
            let plain_dir = entry.file_type().is_ok_and(|t| t.is_dir());
            if ours && plain_dir {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    }
}

/// A sink that counts the SHA-256 and the length of what passes, and refuses more than
/// `max` bytes.
struct Counting {
    file: std::fs::File,
    hash: Sha256,
    len: u64,
    max: u64,
}

impl Write for Counting {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let len = self.len.saturating_add(buf.len() as u64);
        if len > self.max {
            return Err(std::io::Error::other("larger than the pinned program"));
        }
        let n = self.file.write(buf)?;
        self.hash.update(buf.get(..n).unwrap_or_default());
        self.len = self.len.saturating_add(n as u64);
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

/// The SHA-256 (lowercase hex) and the length of everything `r` gives.
pub fn sha256_of(mut r: impl Read) -> std::io::Result<(String, u64)> {
    let mut hash = Sha256::new();
    let mut buffer = vec![0u8; 256 * 1024];
    let mut len = 0u64;
    loop {
        let n = r.read(&mut buffer)?;
        if n == 0 {
            return Ok((hex(&hash.finalize()), len));
        }
        hash.update(buffer.get(..n).unwrap_or_default());
        len = len.saturating_add(n as u64);
    }
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::with_capacity(64), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const BODY: &[u8] = b"pretend this is legendary";

    fn pin_of(body: &[u8]) -> Pin {
        let (sha256, size) = sha256_of(body).unwrap_or_default();
        Pin {
            version: "9.9.9".into(),
            url: "https://github.com/x".into(),
            size,
            sha256,
        }
    }

    #[test]
    fn the_sha256_is_the_known_one() {
        let (hash, len) = sha256_of(&b"abc"[..]).unwrap_or_default();
        assert_eq!(
            hash,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(len, 3);
    }

    #[test]
    fn only_the_pinned_body_becomes_the_program() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let tool = Tool::new(dir.path(), Some(pin_of(BODY)));
        assert_eq!(tool.state(), ToolState::Missing);
        // Another body of the same length: thrown away.
        let other = b"pretend this is legendarz";
        let bad = tool.install(&mut |sink| {
            sink.write_all(other).map_err(|_| "net.sink".to_owned())?;
            Ok(other.len() as u64)
        });
        assert_eq!(bad, Err(ToolError::Bad));
        assert_eq!(tool.state(), ToolState::Missing);
        // A failed download: thrown away, its key kept.
        let failed = tool.install(&mut |_| Err("net.unreachable".to_owned()));
        assert_eq!(failed, Err(ToolError::Download("net.unreachable".into())));
        // A body longer than pinned is cut off by the sink.
        let long = tool.install(&mut |sink| {
            sink.write_all(&[0u8; 100])
                .map_err(|_| "net.sink".to_owned())?;
            Ok(100)
        });
        assert_eq!(long, Err(ToolError::Download("net.sink".into())));
        // The pinned body: the program.
        let program = tool
            .install(&mut |sink| {
                sink.write_all(BODY).map_err(|_| "net.sink".to_owned())?;
                Ok(BODY.len() as u64)
            })
            .unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(tool.state(), ToolState::Ready);
        assert_eq!(tool.verified(), Ok(program.clone()));
        // Changed on disk afterwards: it never runs.
        std::fs::write(&program, other).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(tool.state(), ToolState::Bad);
        assert_eq!(tool.verified(), Err(ToolError::Bad));
        let leftovers: Vec<_> = std::fs::read_dir(program.parent().unwrap_or(dir.path()))
            .map(|d| d.flatten().map(|e| e.file_name()).collect())
            .unwrap_or_default();
        assert_eq!(leftovers.len(), 1, "no draft stays: {leftovers:?}");
    }

    #[test]
    fn nothing_pinned_means_nothing_runs() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let tool = Tool::new(dir.path(), None);
        assert_eq!(tool.state(), ToolState::Unsupported);
        assert_eq!(tool.install(&mut |_| Ok(0)), Err(ToolError::Unsupported));
    }

    #[test]
    fn old_unpacked_copies_are_cleared_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let tool = Tool::new(dir.path(), None);
        let tmp = tool.temp_dir();
        for name in ["_MEI12345", "_MEI999", "keep"] {
            std::fs::create_dir_all(tmp.join(name).join("inner")).unwrap_or_else(|e| panic!("{e}"));
        }
        std::fs::write(tmp.join("_MEIfile"), b"x").unwrap_or_else(|e| panic!("{e}"));
        tool.clean_temp();
        assert!(!tmp.join("_MEI12345").exists() && !tmp.join("_MEI999").exists());
        assert!(tmp.join("keep").exists() && tmp.join("_MEIfile").exists());
    }
}
