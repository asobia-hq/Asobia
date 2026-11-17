//! Framing: one message per line, with a size limit.
//!
//! A frame is the bytes up to a `\n` (a `\r` before it is dropped, and
//! blank lines are skipped). JSON written compactly never contains a raw
//! line break, so the framing is unambiguous.
//!
//! The reader is built for hostile input. A line longer than the limit is
//! never held in memory: the reader drops it while it streams by, returns
//! [`FrameError::TooLarge`] and is ready for the next line. The same holds
//! for a line that is not UTF-8. Only an I/O error ends the stream.

use std::io::{self, BufRead, Write};

/// Limits of one connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The longest frame in bytes, without the `\n` (and without the `\r`
    /// of a `\r\n`). Default 16 MiB: the biggest expected answer, the
    /// library of a few thousand games, is well under 1 MiB.
    pub max_frame_bytes: usize,
    /// How many requests of one connection may run at once on the server.
    /// More get `protocol.busy` (retryable).
    pub max_in_flight: usize,
    /// How many bytes of answers and events may wait for a slow client on
    /// the server. When a frame does not fit, the server closes that
    /// connection instead of blocking or buffering without end. Default
    /// 64 MiB, so any single frame fits.
    pub max_queued_bytes: usize,
    /// How many events wait in the client's [`EventStream`](crate::EventStream)
    /// for the program to take them. More are dropped; the gap in `seq`
    /// tells the program to read the state again.
    pub max_queued_events: usize,
}

impl Limits {
    pub const DEFAULT_MAX_FRAME_BYTES: usize = 16 * 1024 * 1024;
    pub const DEFAULT_MAX_IN_FLIGHT: usize = 64;
    pub const DEFAULT_MAX_QUEUED_BYTES: usize = 64 * 1024 * 1024;
    pub const DEFAULT_MAX_QUEUED_EVENTS: usize = 1024;
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_frame_bytes: Self::DEFAULT_MAX_FRAME_BYTES,
            max_in_flight: Self::DEFAULT_MAX_IN_FLIGHT,
            max_queued_bytes: Self::DEFAULT_MAX_QUEUED_BYTES,
            max_queued_events: Self::DEFAULT_MAX_QUEUED_EVENTS,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum FrameError {
    /// The line was longer than the limit and was dropped. The stream is
    /// still usable.
    #[error("frame longer than {limit} bytes")]
    TooLarge { limit: usize },

    /// The line was not UTF-8 and was dropped. The stream is still usable.
    #[error("frame is not UTF-8")]
    NotUtf8,

    /// A frame to send contains a raw line break (a bug in the sender).
    #[error("frame to send contains a line break")]
    LineBreak,

    /// The stream ended in the middle of a line. Nothing more will come.
    #[error("stream ended in the middle of a frame")]
    Truncated,

    /// The other side is gone or the OS failed. Nothing more will come.
    #[error("transport failed: {0}")]
    Io(#[from] io::Error),
}

impl FrameError {
    /// True when the stream can still be read (the bad line was skipped).
    pub fn is_recoverable(&self) -> bool {
        matches!(self, Self::TooLarge { .. } | Self::NotUtf8)
    }
}

/// Reads frames from a buffered byte stream.
pub struct LineReader<R> {
    inner: R,
    max: usize,
    /// The current line so far (at most `max` + 1 bytes: room for a carriage return).
    line: Vec<u8>,
    /// True while dropping the rest of a line that went over `max`.
    dropping: bool,
    /// True once the stream has ended; every later read returns `None`.
    ended: bool,
}

impl<R: BufRead> LineReader<R> {
    pub fn new(inner: R, max_frame_bytes: usize) -> Self {
        Self {
            inner,
            max: max_frame_bytes,
            line: Vec::new(),
            dropping: false,
            ended: false,
        }
    }

    /// The next frame, `Ok(None)` when the stream ended cleanly.
    pub fn read_frame(&mut self) -> Result<Option<String>, FrameError> {
        loop {
            if self.ended {
                return Ok(None);
            }
            let chunk = match self.inner.fill_buf() {
                Ok(chunk) => chunk,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => {
                    self.ended = true;
                    return Err(FrameError::Io(e));
                }
            };
            if chunk.is_empty() {
                self.ended = true;
                let partial = !self.line.is_empty() || self.dropping;
                return if partial {
                    Err(FrameError::Truncated)
                } else {
                    Ok(None)
                };
            }

            let newline = chunk.iter().position(|&b| b == b'\n');
            let take = newline.unwrap_or(chunk.len());
            if !self.dropping {
                // One byte of slack for the `\r` of a `\r\n`: it is not part
                // of the frame. `finish_line` checks the real length.
                if self.line.len() + take > self.max.saturating_add(1) {
                    self.dropping = true;
                    self.line.clear();
                } else {
                    self.line.extend_from_slice(&chunk[..take]);
                }
            }
            let consumed = newline.map_or(take, |n| n + 1);
            self.inner.consume(consumed);

            if newline.is_some()
                && let Some(frame) = self.finish_line()?
            {
                return Ok(Some(frame));
            }
        }
    }

    /// Called at a `\n`: turns the collected bytes into a frame, or into
    /// the error of a dropped line. `Ok(None)` for a blank line.
    fn finish_line(&mut self) -> Result<Option<String>, FrameError> {
        if std::mem::take(&mut self.dropping) {
            return Err(FrameError::TooLarge { limit: self.max });
        }
        let mut bytes = std::mem::take(&mut self.line);
        if bytes.last() == Some(&b'\r') {
            bytes.pop();
        }
        if bytes.len() > self.max {
            return Err(FrameError::TooLarge { limit: self.max });
        }
        if bytes.iter().all(u8::is_ascii_whitespace) {
            return Ok(None);
        }
        String::from_utf8(bytes)
            .map(Some)
            .map_err(|_| FrameError::NotUtf8)
    }
}

/// Writes frames to a byte stream.
pub struct LineWriter<W> {
    inner: W,
    max: usize,
}

impl<W: Write> LineWriter<W> {
    pub fn new(inner: W, max_frame_bytes: usize) -> Self {
        Self {
            inner,
            max: max_frame_bytes,
        }
    }

    /// Writes `frame` and a `\n`, then flushes. Refuses a frame the other
    /// side would drop as too large, so the error shows up at the sender.
    pub fn write_frame(&mut self, frame: &str) -> Result<(), FrameError> {
        if frame.len() > self.max {
            return Err(FrameError::TooLarge { limit: self.max });
        }
        if frame.contains('\n') {
            return Err(FrameError::LineBreak);
        }
        self.inner.write_all(frame.as_bytes())?;
        self.inner.write_all(b"\n")?;
        self.inner.flush()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// Reads everything; recoverable errors become `Err(kind)` entries.
    fn frames(input: &[u8], max: usize) -> Vec<Result<String, String>> {
        // A tiny buffer makes lines cross many `fill_buf` chunks.
        let buf = io::BufReader::with_capacity(3, input);
        let mut reader = LineReader::new(buf, max);
        let mut out = Vec::new();
        loop {
            match reader.read_frame() {
                Ok(Some(frame)) => out.push(Ok(frame)),
                Ok(None) => return out,
                Err(e) => out.push(Err(e.to_string())),
            }
        }
    }

    #[test]
    fn lines_crlf_and_blank_lines() {
        let got = frames(b"{\"a\":1}\r\n\n  \n{\"b\":2}\n", 100);
        assert_eq!(got, [Ok("{\"a\":1}".into()), Ok("{\"b\":2}".into())]);
    }

    #[test]
    fn an_oversize_line_is_dropped_and_the_next_one_is_read() {
        let input = format!("{}\nshort\n", "x".repeat(50));
        let got = frames(input.as_bytes(), 10);
        assert_eq!(
            got,
            [Err("frame longer than 10 bytes".into()), Ok("short".into())]
        );
    }

    #[test]
    fn a_line_exactly_at_the_limit_passes() {
        let input = format!("{}\n", "y".repeat(10));
        assert_eq!(frames(input.as_bytes(), 10), [Ok("y".repeat(10))]);
    }

    #[test]
    fn crlf_exactly_at_the_limit_passes_and_one_more_byte_does_not() {
        let at_limit = format!("{}\r\n", "y".repeat(10));
        assert_eq!(frames(at_limit.as_bytes(), 10), [Ok("y".repeat(10))]);
        let over = format!("{}\r\nok\n", "y".repeat(11));
        assert_eq!(
            frames(over.as_bytes(), 10),
            [Err("frame longer than 10 bytes".into()), Ok("ok".into())]
        );
        // A lone `\r` at the end is still dropped; the bytes before it count.
        let over_lf = format!("{}\n", "y".repeat(11));
        assert_eq!(
            frames(over_lf.as_bytes(), 10),
            [Err("frame longer than 10 bytes".into())]
        );
    }

    #[test]
    fn invalid_utf8_is_dropped_and_the_next_line_is_read() {
        let got = frames(b"\xff\xfe\nok\n", 100);
        assert_eq!(got, [Err("frame is not UTF-8".into()), Ok("ok".into())]);
    }

    #[test]
    fn a_cut_off_last_line_is_reported() {
        let got = frames(b"one\ntw", 100);
        assert_eq!(
            got,
            [
                Ok("one".into()),
                Err("stream ended in the middle of a frame".into())
            ]
        );
    }

    #[test]
    fn writer_refuses_line_breaks_and_oversize_frames() {
        let mut out = Vec::new();
        let mut writer = LineWriter::new(&mut out, 5);
        assert!(matches!(
            writer.write_frame("a\nb"),
            Err(FrameError::LineBreak)
        ));
        assert!(matches!(
            writer.write_frame("123456"),
            Err(FrameError::TooLarge { limit: 5 })
        ));
        writer.write_frame("12345").unwrap();
        assert_eq!(out, b"12345\n");
    }

    proptest! {
        /// Any bytes at all: no panic, and no frame is ever over the limit.
        /// (The reader buffers at most the limit plus one byte for `\r`.)
        #[test]
        fn arbitrary_bytes_never_panic(input in proptest::collection::vec(any::<u8>(), 0..400), max in 1usize..40) {
            for frame in frames(&input, max).into_iter().flatten() {
                prop_assert!(frame.len() <= max);
                prop_assert!(!frame.contains('\n'));
            }
        }

        /// Whatever was written comes back, in order, when it fits.
        #[test]
        fn written_frames_come_back(lines in proptest::collection::vec("[^\r\n]{1,30}", 0..10)) {
            let mut out = Vec::new();
            let mut writer = LineWriter::new(&mut out, 100);
            let mut expected = Vec::new();
            for line in &lines {
                writer.write_frame(line).unwrap();
                if !line.bytes().all(|b| b.is_ascii_whitespace()) {
                    expected.push(Ok(line.clone()));
                }
            }
            prop_assert_eq!(frames(&out, 100), expected);
        }
    }
}
