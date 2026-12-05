//! The thread that reads a plugin's output into lines.
//!
//! Unlike the window's codec (`asobia-rpc`, which drops an oversized line
//! and goes on to the next one), this reader gives up at once: a line that
//! passes the limit ends the plugin, so there is no point in reading on to
//! its end (a plugin could keep a line going until the quiet time ran out).
//! It never holds more than the limit plus one buffer of bytes.

use std::io::{BufRead, BufReader, ErrorKind, Read};
use std::sync::mpsc::SyncSender;

/// What the reader hands over, one at a time (the channel holds one: a
/// plugin cannot pile up lines in the daemon).
pub(super) enum Frame {
    Line(String),
    /// A line passed the limit; nothing more is read.
    TooLarge,
    /// A line was not UTF-8; nothing more is read.
    NotUtf8,
    /// The output ended (or broke).
    End,
}

/// Reads `output` until it ends, a line breaks a rule, or nobody listens.
pub(super) fn read_frames(
    output: Box<dyn Read + Send>,
    max_line: usize,
    sender: &SyncSender<Frame>,
) {
    let mut reader = BufReader::with_capacity(64 * 1024, output);
    let mut line: Vec<u8> = Vec::new();
    loop {
        let chunk = match reader.fill_buf() {
            Ok(chunk) => chunk,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(_) => {
                let _ = sender.send(Frame::End);
                return;
            }
        };
        if chunk.is_empty() {
            let _ = sender.send(Frame::End);
            return;
        }
        let newline = chunk.iter().position(|&b| b == b'\n');
        let take = newline.unwrap_or(chunk.len());
        // One byte of slack for the `\r` of a `\r\n`, checked again below.
        if line.len() + take > max_line.saturating_add(1) {
            let _ = sender.send(Frame::TooLarge);
            return;
        }
        line.extend_from_slice(&chunk[..take]);
        let consumed = newline.map_or(take, |n| n + 1);
        reader.consume(consumed);
        if newline.is_none() {
            continue;
        }
        let mut bytes = std::mem::take(&mut line);
        if bytes.last() == Some(&b'\r') {
            bytes.pop();
        }
        if bytes.len() > max_line {
            let _ = sender.send(Frame::TooLarge);
            return;
        }
        if bytes.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let frame = match String::from_utf8(bytes) {
            Ok(text) => Frame::Line(text),
            Err(_) => {
                let _ = sender.send(Frame::NotUtf8);
                return;
            }
        };
        if sender.send(frame).is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    fn frames(input: &'static [u8], max: usize) -> Vec<String> {
        let (tx, rx) = mpsc::sync_channel(64);
        read_frames(Box::new(input), max, &tx);
        drop(tx);
        rx.iter()
            .map(|f| match f {
                Frame::Line(l) => l,
                Frame::TooLarge => "<too large>".into(),
                Frame::NotUtf8 => "<not utf-8>".into(),
                Frame::End => "<end>".into(),
            })
            .collect()
    }

    #[test]
    fn lines_crlf_blank_lines_and_the_end() {
        assert_eq!(
            frames(b"{\"a\":1}\r\n\n  \nb\n", 100),
            ["{\"a\":1}", "b", "<end>"]
        );
    }

    #[test]
    fn a_long_line_stops_the_reader_before_its_end() {
        // No line break at all: the reader must not wait for one.
        let long: &'static [u8] = Box::leak(vec![b'x'; 10_000].into_boxed_slice());
        assert_eq!(frames(long, 100), ["<too large>"]);
        assert_eq!(
            frames(b"1234567890\r\nok\n", 10),
            ["1234567890", "ok", "<end>"]
        );
        assert_eq!(frames(b"12345678901\nok\n", 10), ["<too large>"]);
    }

    #[test]
    fn a_line_that_is_not_utf8_stops_the_reader() {
        assert_eq!(frames(b"\xff\nok\n", 10), ["<not utf-8>"]);
    }
}
