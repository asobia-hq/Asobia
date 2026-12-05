//! What the daemon writes to a plugin goes through a queue and a writer
//! thread of its own, so the daemon never blocks on a pipe the plugin does
//! not read.
//!
//! The queue holds at most [`Outbox::new`]'s `cap` bytes. A caller that
//! cannot add its line before its deadline gives up (the plugin does not
//! read: it is stopped). The writer thread may stay blocked in a write
//! until the plugin is killed; killing the plugin breaks the pipe and ends
//! it. Nobody ever waits for that thread.

use std::collections::VecDeque;
use std::io::{BufWriter, Write};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Instant;

use asobia_rpc::message::RequestId;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::write::EncoderWriter;

/// One thing to write.
pub(super) enum Outgoing {
    /// A message line, without its line break.
    Line(String),
    /// The answer to `host.read_file`: the bytes, written as base64 while
    /// they go out (the base64 text is never whole in memory).
    File { id: RequestId, bytes: Vec<u8> },
}

impl Outgoing {
    fn size(&self) -> usize {
        match self {
            Outgoing::Line(line) => line.len() + 1,
            Outgoing::File { bytes, .. } => bytes.len() + 64,
        }
    }
}

/// Why a line was not queued.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Refused {
    /// The deadline passed while the queue was full: the plugin does not
    /// read its input.
    Full,
    /// The writer is gone: the pipe broke (the plugin ended).
    Broken,
}

struct State {
    items: VecDeque<Outgoing>,
    bytes: usize,
    /// No more lines: the writer drains the queue, then closes the pipe.
    closed: bool,
    /// The pipe broke; nothing more is written.
    broken: bool,
}

struct Queue {
    state: Mutex<State>,
    changed: Condvar,
    cap: usize,
}

/// The daemon's side of a plugin's input.
pub(super) struct Outbox {
    queue: Arc<Queue>,
}

impl Outbox {
    /// Starts the writer thread on `input`. `None` if the thread cannot
    /// start.
    pub(super) fn new(input: Box<dyn Write + Send>, cap: usize, name: String) -> Option<Self> {
        let queue = Arc::new(Queue {
            state: Mutex::new(State {
                items: VecDeque::new(),
                bytes: 0,
                closed: false,
                broken: false,
            }),
            changed: Condvar::new(),
            cap,
        });
        let writer_queue = Arc::clone(&queue);
        thread::Builder::new()
            .name(name)
            .spawn(move || write_all(&writer_queue, input))
            .ok()?;
        Some(Self { queue })
    }

    /// Queues `item`, waiting for room until `deadline`. An item bigger
    /// than the whole queue goes in when the queue is empty.
    pub(super) fn push(&self, item: Outgoing, deadline: Instant) -> Result<(), Refused> {
        let size = item.size();
        let Ok(mut state) = self.queue.state.lock() else {
            return Err(Refused::Broken);
        };
        loop {
            if state.broken || state.closed {
                return Err(Refused::Broken);
            }
            if state.items.is_empty() || state.bytes + size <= self.queue.cap {
                break;
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(Refused::Full);
            }
            state = match self.queue.changed.wait_timeout(state, deadline - now) {
                Ok((state, _)) => state,
                Err(_) => return Err(Refused::Broken),
            };
        }
        state.bytes += size;
        state.items.push_back(item);
        drop(state);
        self.queue.changed.notify_all();
        Ok(())
    }

    /// No more lines: what is queued still goes out, then the pipe closes
    /// (a plugin then sees the end of its input and ends).
    pub(super) fn close(&self) {
        if let Ok(mut state) = self.queue.state.lock() {
            state.closed = true;
        }
        self.queue.changed.notify_all();
    }
}

impl Drop for Outbox {
    fn drop(&mut self) {
        self.close();
    }
}

fn write_all(queue: &Queue, input: Box<dyn Write + Send>) {
    let mut out = BufWriter::with_capacity(64 * 1024, input);
    loop {
        let item = {
            let Ok(mut state) = queue.state.lock() else {
                return;
            };
            loop {
                if let Some(item) = state.items.pop_front() {
                    break item;
                }
                if state.closed || state.broken {
                    // Dropping `out` closes the pipe.
                    return;
                }
                state = match queue.changed.wait(state) {
                    Ok(state) => state,
                    Err(_) => return,
                };
            }
        };
        let size = item.size();
        let written = match &item {
            Outgoing::Line(line) => out
                .write_all(line.as_bytes())
                .and_then(|()| out.write_all(b"\n"))
                .and_then(|()| out.flush()),
            Outgoing::File { id, bytes } => write_file_answer(&mut out, id, bytes),
        };
        drop(item);
        let Ok(mut state) = queue.state.lock() else {
            return;
        };
        state.bytes = state.bytes.saturating_sub(size);
        if written.is_err() {
            state.broken = true;
            state.items.clear();
            state.bytes = 0;
        }
        drop(state);
        queue.changed.notify_all();
        if written.is_err() {
            return;
        }
    }
}

/// `{"jsonrpc":"2.0","id":<id>,"result":"<base64>"}` and a line break.
/// The same line `protocol::host_result` would make, without holding the
/// whole base64 text.
pub fn write_file_answer(
    out: &mut impl Write,
    id: &RequestId,
    bytes: &[u8],
) -> std::io::Result<()> {
    let id = match id {
        RequestId::Number(n) => n.to_string(),
        RequestId::Text(text) => serde_json::to_string(text).map_err(std::io::Error::other)?,
    };
    write!(out, r#"{{"jsonrpc":"2.0","id":{id},"result":""#)?;
    {
        let mut encoder = EncoderWriter::new(&mut *out, &BASE64);
        encoder.write_all(bytes)?;
        encoder.finish()?;
    }
    out.write_all(b"\"}\n")?;
    out.flush()
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn a_reader_that_never_reads_makes_the_push_give_up_in_time() {
        // A pipe nobody reads: its buffer fills, the writer blocks.
        let (_reader, writer) = std::io::pipe().unwrap_or_else(|e| panic!("{e}"));
        let outbox = Outbox::new(Box::new(writer), 4096, "test writer".into())
            .unwrap_or_else(|| panic!("no thread"));
        let line = "x".repeat(1000);
        let started = Instant::now();
        let mut refused = None;
        for _ in 0..100_000 {
            let deadline = Instant::now() + Duration::from_millis(200);
            if let Err(why) = outbox.push(Outgoing::Line(line.clone()), deadline) {
                refused = Some(why);
                break;
            }
        }
        assert_eq!(refused, Some(Refused::Full));
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_broken_pipe_refuses_further_lines() {
        let (reader, writer) = std::io::pipe().unwrap_or_else(|e| panic!("{e}"));
        drop(reader);
        let outbox = Outbox::new(Box::new(writer), 4096, "test writer".into())
            .unwrap_or_else(|| panic!("no thread"));
        let deadline = Instant::now() + Duration::from_secs(2);
        let _ = outbox.push(Outgoing::Line("a".into()), deadline);
        let until = Instant::now() + Duration::from_secs(2);
        let mut last = Ok(());
        while Instant::now() < until {
            last = outbox.push(Outgoing::Line("b".into()), deadline);
            if last.is_err() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(last, Err(Refused::Broken));
    }
}
