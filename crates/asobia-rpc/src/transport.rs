//! Where frames come from and go to.
//!
//! A [`Transport`] is one connection, split into a reading half
//! ([`FrameSource`]) and a writing half ([`FrameSink`]) so that one thread
//! can wait for input while others send.
//!
//! Every real transport is a byte stream: a Windows named pipe, a Unix
//! socket, a plugin's stdin and stdout. [`StreamTransport`] turns any
//! `Read` + `Write` pair into a transport with the line codec, so an OS
//! transport only has to open the stream (with the right permissions, see
//! `docs/spec/ipc.md`, "Transport"). Those live in `asobia-platform`, not
//! here: this crate stays free of OS code.
//!
//! [`loopback`] gives two connected in-memory transports for tests and for
//! a fake daemon inside the window process. It runs the same codec as a
//! pipe, so size limits and framing are tested too.

use std::io::{self, BufReader, Read, Write};
use std::sync::mpsc;

use crate::codec::{FrameError, Limits, LineReader, LineWriter};

/// The reading half of a connection.
pub trait FrameSource: Send + 'static {
    /// The next frame; `Ok(None)` once the other side has closed.
    fn recv(&mut self) -> Result<Option<String>, FrameError>;
}

/// The writing half of a connection.
pub trait FrameSink: Send + 'static {
    /// Sends one frame (without its `\n`).
    fn send(&mut self, frame: &str) -> Result<(), FrameError>;
}

/// One connection that can be split into its two halves.
pub trait Transport: Send + 'static {
    type Source: FrameSource;
    type Sink: FrameSink;
    fn split(self) -> (Self::Source, Self::Sink);
}

/// Any byte stream as a transport: the line codec over a reader and a
/// writer.
pub struct StreamTransport<R, W> {
    source: StreamSource<R>,
    sink: StreamSink<W>,
}

impl<R: Read + Send + 'static, W: Write + Send + 'static> StreamTransport<R, W> {
    pub fn new(reader: R, writer: W, limits: Limits) -> Self {
        Self {
            source: StreamSource(LineReader::new(
                BufReader::new(reader),
                limits.max_frame_bytes,
            )),
            sink: StreamSink(LineWriter::new(writer, limits.max_frame_bytes)),
        }
    }
}

impl<R: Read + Send + 'static, W: Write + Send + 'static> Transport for StreamTransport<R, W> {
    type Source = StreamSource<R>;
    type Sink = StreamSink<W>;
    fn split(self) -> (Self::Source, Self::Sink) {
        (self.source, self.sink)
    }
}

pub struct StreamSource<R>(LineReader<BufReader<R>>);

impl<R: Read + Send + 'static> FrameSource for StreamSource<R> {
    fn recv(&mut self) -> Result<Option<String>, FrameError> {
        self.0.read_frame()
    }
}

pub struct StreamSink<W>(LineWriter<W>);

impl<W: Write + Send + 'static> FrameSink for StreamSink<W> {
    fn send(&mut self, frame: &str) -> Result<(), FrameError> {
        self.0.write_frame(frame)
    }
}

/// The transport [`loopback`] returns.
pub type MemoryTransport = StreamTransport<PipeReader, PipeWriter>;

/// Two connected in-memory transports: what one side sends, the other
/// receives. Dropping one side's writer ends the other side's stream.
pub fn loopback(limits: Limits) -> (MemoryTransport, MemoryTransport) {
    let (a_writer, b_reader) = pipe();
    let (b_writer, a_reader) = pipe();
    (
        StreamTransport::new(a_reader, a_writer, limits),
        StreamTransport::new(b_reader, b_writer, limits),
    )
}

/// A one-way in-memory byte pipe.
pub fn pipe() -> (PipeWriter, PipeReader) {
    let (tx, rx) = mpsc::channel();
    (
        PipeWriter(tx),
        PipeReader {
            rx,
            chunk: Vec::new(),
            pos: 0,
        },
    )
}

/// The writing end of [`pipe`]. Each `write` sends one chunk.
pub struct PipeWriter(mpsc::Sender<Vec<u8>>);

impl Write for PipeWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0
            .send(buf.to_vec())
            .map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The reading end of [`pipe`]. Blocks until a chunk arrives; returns 0
/// (end of stream) once the writer is dropped.
pub struct PipeReader {
    rx: mpsc::Receiver<Vec<u8>>,
    chunk: Vec<u8>,
    pos: usize,
}

impl Read for PipeReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        while self.pos >= self.chunk.len() {
            match self.rx.recv() {
                Ok(chunk) => {
                    self.chunk = chunk;
                    self.pos = 0;
                }
                Err(_) => return Ok(0),
            }
        }
        let n = buf.len().min(self.chunk.len() - self.pos);
        buf[..n].copy_from_slice(&self.chunk[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_carries_frames_both_ways_and_ends_on_drop() {
        let (a, b) = loopback(Limits::default());
        let (mut a_in, mut a_out) = a.split();
        let (mut b_in, b_out) = b.split();
        a_out.send("ping").unwrap();
        assert_eq!(b_in.recv().unwrap().as_deref(), Some("ping"));
        drop(b_out);
        assert_eq!(a_in.recv().unwrap(), None);
    }

    #[test]
    fn loopback_applies_the_size_limit_at_the_sender() {
        let limits = Limits {
            max_frame_bytes: 4,
            ..Limits::default()
        };
        let (a, _b) = loopback(limits);
        let (_a_in, mut a_out) = a.split();
        assert!(matches!(
            a_out.send("12345"),
            Err(FrameError::TooLarge { .. })
        ));
    }

    #[test]
    fn writing_to_a_closed_pipe_is_an_error_not_a_panic() {
        let (mut writer, reader) = pipe();
        drop(reader);
        assert_eq!(
            writer.write(b"x").unwrap_err().kind(),
            io::ErrorKind::BrokenPipe
        );
    }
}
