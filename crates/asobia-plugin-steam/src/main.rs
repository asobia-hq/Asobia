//! `asobia-plugin-steam`: see the crate docs (`lib.rs`) and
//! `docs/spec/plugins.md`.
//!
//! A console program on purpose: the daemon starts it without a window and
//! talks to it through its standard input and output. Exit code 0 after
//! `shutdown` or the end of the input, 1 when the input broke.

#![forbid(unsafe_code)]

use std::io::{BufReader, BufWriter};

use asobia_plugin::guest::{GuestEnd, serve};

fn main() {
    // A panic message can quote data (and names a source file); nobody
    // reads the plugin's error output yet, but keep it clean anyway.
    std::panic::set_hook(Box::new(|_| {
        eprintln!("asobia-plugin-steam: a thread panicked")
    }));
    let input = BufReader::new(std::io::stdin());
    let output = BufWriter::new(std::io::stdout());
    let code = match serve(input, output, |params| {
        asobia_plugin_steam::provider(params)
    }) {
        GuestEnd::Done => 0,
        GuestEnd::Broken(_) => 1,
    };
    std::process::exit(code);
}
