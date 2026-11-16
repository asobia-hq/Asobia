//! `asobia` command line. Wires the core, storage, platform and built-in
//! providers together in one process.

#![forbid(unsafe_code)]

fn main() {
    println!("asobia {}", env!("CARGO_PKG_VERSION"));
}
