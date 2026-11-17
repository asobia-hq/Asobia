//! `asobia` command line. Wires the core, storage, platform and built-in
//! providers together in one process.

#![forbid(unsafe_code)]

mod ludusavi_cmd;
mod saves_cmd;

use std::process::ExitCode;

const USAGE: &str = "usage:
  asobia --version
  asobia saves scan <rule>...   show what save rules find here, read-only
                                (example: asobia saves scan \"<winAppData>/Game\")
  asobia saves ludusavi-stats <manifest.yaml>
                                count what a downloaded ludusavi manifest holds";

fn main() -> ExitCode {
    // `args_os`: `args` panics on an argument that is not valid Unicode.
    let raw: Vec<_> = std::env::args_os().skip(1).collect();
    let Some(args) = raw
        .iter()
        .map(|a| a.to_str())
        .collect::<Option<Vec<&str>>>()
    else {
        eprintln!("arguments must be valid Unicode\n{USAGE}");
        return ExitCode::from(2);
    };
    match args.as_slice() {
        [] | ["--version"] => {
            println!("asobia {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        ["saves", "scan", rules @ ..] if !rules.is_empty() => saves_cmd::scan(rules),
        ["saves", "ludusavi-stats", file] => ludusavi_cmd::stats(file),
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}
