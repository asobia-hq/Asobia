//! Reading the command line: words (the command and its arguments) and
//! `--flags`, in any order. Hand-written on purpose: the command line is
//! small, and a parser crate would be a dependency for very little.

use std::collections::BTreeSet;

use crate::outcome::Fail;

/// Flags that take a value, as `--flag value` or `--flag=value`.
const VALUE_FLAGS: &[&str] = &[
    "--vault",
    "--data",
    "--folder",
    "--rule",
    "--exclude",
    "--title",
    "--label",
    "--exe",
    "--arg",
    "--cwd",
    "--install-dir",
];

/// Value flags that may be given only once.
const SINGLE_FLAGS: &[&str] = &[
    "--vault",
    "--data",
    "--title",
    "--label",
    "--exe",
    "--cwd",
    "--install-dir",
];

/// Flags without a value.
const SWITCHES: &[&str] = &[
    "--yes",
    "--allow-incomplete",
    "--without-snapshot",
    "--apply",
    "--dry-run",
    "--version",
    "--help",
];

/// Flags every command takes: where the vault and the folders are.
const GLOBAL_FLAGS: &[&str] = &["--vault", "--data", "--folder"];

/// A parsed command line.
#[derive(Debug, Default)]
pub struct Args {
    /// Everything that is not a flag, in order: `saves restore local-x 0193`.
    pub words: Vec<String>,
    /// Value flags in the order given.
    values: Vec<(&'static str, String)>,
    switches: BTreeSet<&'static str>,
}

impl Args {
    /// Splits the arguments into words and flags. `--` ends the flags.
    pub fn parse<'a>(raw: impl IntoIterator<Item = &'a str>) -> Result<Args, Fail> {
        let mut args = Args::default();
        let mut raw = raw.into_iter();
        while let Some(arg) = raw.next() {
            if arg == "--" {
                args.words.extend(raw.by_ref().map(str::to_owned));
                break;
            }
            if !arg.starts_with("--") {
                args.words.push(arg.to_owned());
                continue;
            }
            let (name, inline) = match arg.split_once('=') {
                Some((name, value)) => (name, Some(value)),
                None => (arg, None),
            };
            if let Some(flag) = known(SWITCHES, name) {
                if inline.is_some() {
                    return Err(Fail::Usage(format!("{flag} takes no value")));
                }
                args.switches.insert(flag);
            } else if let Some(flag) = known(VALUE_FLAGS, name) {
                let value = match inline {
                    Some(value) => value,
                    None => raw
                        .next()
                        .ok_or_else(|| Fail::Usage(format!("{flag} needs a value")))?,
                };
                if SINGLE_FLAGS.contains(&flag) && args.value(flag).is_some() {
                    return Err(Fail::Usage(format!("{flag} is given twice")));
                }
                args.values.push((flag, value.to_owned()));
            } else {
                return Err(Fail::Usage(format!("unknown option {name}")));
            }
        }
        Ok(args)
    }

    /// The value of a flag given at most once.
    pub fn value(&self, flag: &str) -> Option<&str> {
        self.values
            .iter()
            .find(|(f, _)| *f == flag)
            .map(|(_, v)| v.as_str())
    }

    /// Every value of a repeatable flag, in order.
    pub fn values(&self, flag: &str) -> Vec<&str> {
        self.values
            .iter()
            .filter(|(f, _)| *f == flag)
            .map(|(_, v)| v.as_str())
            .collect()
    }

    pub fn switch(&self, flag: &str) -> bool {
        self.switches.contains(flag)
    }

    /// Refuses flags this command does not take. The global flags are
    /// always allowed.
    pub fn allow_only(&self, allowed: &[&str]) -> Result<(), Fail> {
        let given = self
            .values
            .iter()
            .map(|(flag, _)| *flag)
            .chain(self.switches.iter().copied());
        for flag in given {
            if !GLOBAL_FLAGS.contains(&flag) && !allowed.contains(&flag) {
                return Err(Fail::Usage(format!("this command does not take {flag}")));
            }
        }
        Ok(())
    }
}

fn known(list: &[&'static str], name: &str) -> Option<&'static str> {
    list.iter().copied().find(|flag| *flag == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(line: &str) -> Result<Args, Fail> {
        Args::parse(line.split(' '))
    }

    #[test]
    fn words_and_flags_mix_in_any_order() {
        let args = parse("saves --yes restore --rule=<home>/a x --rule <home>/b y").unwrap();
        assert_eq!(args.words, ["saves", "restore", "x", "y"]);
        assert_eq!(args.values("--rule"), ["<home>/a", "<home>/b"]);
        assert!(args.switch("--yes"));
        assert!(!args.switch("--apply"));
    }

    #[test]
    fn mistakes_are_usage_errors() {
        for line in [
            "saves --nope",
            "saves --rule",
            "saves --yes=1",
            "--title a --title b",
        ] {
            assert!(matches!(parse(line), Err(Fail::Usage(_))), "{line}");
        }
    }

    #[test]
    fn double_dash_ends_the_flags() {
        let args = parse("saves -- --yes").unwrap();
        assert_eq!(args.words, ["saves", "--yes"]);
        assert!(!args.switch("--yes"));
    }

    #[test]
    fn a_command_refuses_flags_it_does_not_take() {
        let args = parse("vault gc --apply --vault v").unwrap();
        assert!(args.allow_only(&["--apply"]).is_ok());
        assert!(args.allow_only(&[]).is_err());
    }
}
