//! Small stream adapters used when storing and reading objects.
//!
//! Copying through zstd can fail on either side, and the two sides mean
//! very different things: a failed read of a game file is "skip this file",
//! a failed decompression is "the object is damaged", a failed write is a
//! disk problem. Each adapter remembers the error of the side it wraps, so
//! the caller can tell them apart after the copy.

use std::io::{self, Read, Write};

/// Reads from `inner`, hashing everything that passes. Remembers a read
/// error of `inner`.
pub(crate) struct HashingReader<'a> {
    inner: &'a mut dyn Read,
    hasher: blake3::Hasher,
    size: u64,
    pub(crate) error: Option<io::Error>,
}

impl<'a> HashingReader<'a> {
    pub(crate) fn new(inner: &'a mut dyn Read) -> Self {
        Self {
            inner,
            hasher: blake3::Hasher::new(),
            size: 0,
            error: None,
        }
    }

    /// The hash and size of everything read so far.
    pub(crate) fn finish(self) -> (blake3::Hash, u64) {
        (self.hasher.finalize(), self.size)
    }
}

impl Read for HashingReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self.inner.read(buf) {
            Ok(n) => {
                self.hasher.update(&buf[..n]);
                self.size += n as u64;
                Ok(n)
            }
            Err(e) => Err(remember(&mut self.error, e)),
        }
    }
}

/// Writes to `inner`, hashing everything that passes. Remembers a write
/// error of `inner`.
pub(crate) struct HashingWriter<'a> {
    inner: &'a mut dyn Write,
    hasher: blake3::Hasher,
    size: u64,
    pub(crate) error: Option<io::Error>,
}

impl<'a> HashingWriter<'a> {
    pub(crate) fn new(inner: &'a mut dyn Write) -> Self {
        Self {
            inner,
            hasher: blake3::Hasher::new(),
            size: 0,
            error: None,
        }
    }

    /// The hash and size of everything written so far.
    pub(crate) fn finish(self) -> (blake3::Hash, u64) {
        (self.hasher.finalize(), self.size)
    }
}

impl Write for HashingWriter<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self
            .inner
            .write(buf)
            .map_err(|e| remember(&mut self.error, e))?;
        self.hasher.update(&buf[..n]);
        self.size += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush().map_err(|e| remember(&mut self.error, e))
    }
}

/// Reads from `inner` and remembers its read error.
pub(crate) struct NoteErrors<R> {
    inner: R,
    pub(crate) error: Option<io::Error>,
}

impl<R> NoteErrors<R> {
    pub(crate) fn new(inner: R) -> Self {
        Self { inner, error: None }
    }
}

impl<R: Read> Read for NoteErrors<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.inner
            .read(buf)
            .map_err(|e| remember(&mut self.error, e))
    }
}

/// Keeps the original error in `slot` and hands back a stand-in of the
/// same kind for the copy loop. `Interrupted` is not kept: the copy loop
/// retries it by itself.
fn remember(slot: &mut Option<io::Error>, e: io::Error) -> io::Error {
    let kind = e.kind();
    if kind != io::ErrorKind::Interrupted && slot.is_none() {
        *slot = Some(e);
    }
    io::Error::new(kind, "see the remembered error")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remember_keeps_the_first_real_error_and_skips_interrupted() {
        let mut slot = None;
        let stand_in = remember(&mut slot, io::Error::from(io::ErrorKind::Interrupted));
        assert_eq!(stand_in.kind(), io::ErrorKind::Interrupted);
        assert!(slot.is_none(), "Interrupted is retried, not kept");

        remember(
            &mut slot,
            io::Error::new(io::ErrorKind::PermissionDenied, "first"),
        );
        remember(&mut slot, io::Error::new(io::ErrorKind::NotFound, "second"));
        assert_eq!(
            slot.map(|e| e.kind()),
            Some(io::ErrorKind::PermissionDenied)
        );
    }
}
