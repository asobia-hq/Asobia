//! What the window program (`asobia-signin.exe`) and the daemon that starts it agree on:
//! its arguments, its one line on standard output, and its exit codes.
//!
//! ```text
//! asobia-signin --recipe <id> --data <folder>
//!   caught:              prints {"code":"<code>"} once on standard output, exit 0
//!   closed by the player: exit 2
//!   no WebView2, or the window or its web view could not be made: exit 3
//!   bad arguments:        exit 4
//!   anything else (the line could not be written): exit 1
//! ```
//!
//! `--data` is a folder the daemon made for this one sign-in (WebView2 keeps its profile
//! there: cookies, cache) and deletes when the program ended. The program has no console
//! (the Windows subsystem): its standard output is the pipe the daemon gave it.

use std::ffi::OsString;
use std::path::PathBuf;

use crate::code::Code;
use crate::recipe::{self, Recipe};

/// The window program's exit codes.
pub mod exit {
    /// A code was caught and its line written.
    pub const CAUGHT: i32 = 0;
    /// Something else went wrong (the line could not be written).
    pub const FAILED: i32 = 1;
    /// The player closed the window.
    pub const CLOSED: i32 = 2;
    /// The window cannot open here: no WebView2, the window or its web view could not be
    /// made, or not Windows.
    pub const UNAVAILABLE: i32 = 3;
    /// The arguments were not `--recipe <id> --data <absolute folder>`.
    pub const BAD_ARGS: i32 = 4;
}

/// The longest line the daemon reads from the program.
pub const LINE_MAX_BYTES: usize = 256;

/// The program's line for `code`, without the line end: `{"code":"<code>"}`.
pub fn code_line(code: &Code) -> String {
    serde_json::json!({ "code": code.as_str() }).to_string()
}

/// The code in a line the program wrote: exactly `{"code":"<code>"}` (a line end allowed),
/// of the recipe's shape. Anything else is no code.
pub fn read_code_line(recipe: &Recipe, line: &str) -> Option<Code> {
    let line = line.trim_end_matches(['\r', '\n']);
    if line.len() > LINE_MAX_BYTES {
        return None;
    }
    let serde_json::Value::Object(map) = serde_json::from_str(line).ok()? else {
        return None;
    };
    if map.len() != 1 {
        return None;
    }
    Code::new(recipe.code, map.get("code")?.as_str()?)
}

/// The program's arguments: which recipe, and the folder for the web view's data.
#[derive(PartialEq, Eq)]
pub struct Args {
    pub recipe: &'static Recipe,
    /// An absolute folder, made by the daemon for this sign-in.
    pub data: PathBuf,
}

// Not derived: the folder holds the user's name.
impl std::fmt::Debug for Args {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Args")
            .field("recipe", &self.recipe.id)
            .finish_non_exhaustive()
    }
}

impl Args {
    /// Reads `--recipe <id> --data <folder>` (in either order, each once, nothing else).
    /// `None` for anything else: an unknown recipe, a relative folder, a word too many.
    pub fn parse(args: impl IntoIterator<Item = OsString>) -> Option<Self> {
        let mut recipe = None;
        let mut data = None;
        let mut args = args.into_iter();
        while let Some(flag) = args.next() {
            let value = args.next()?;
            match flag.to_str()? {
                "--recipe" if recipe.is_none() => recipe = Some(recipe::find(value.to_str()?)?),
                "--data" if data.is_none() => data = Some(PathBuf::from(value)),
                _ => return None,
            }
        }
        let data = data.filter(|d| d.is_absolute())?;
        Some(Self {
            recipe: recipe?,
            data,
        })
    }

    /// The arguments that [`Args::parse`] reads back.
    pub fn to_args(&self) -> Vec<OsString> {
        vec![
            "--recipe".into(),
            self.recipe.id.into(),
            "--data".into(),
            self.data.clone().into_os_string(),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recipe::EPIC;

    const CODE: &str = "0123456789abcdef0123456789abcdef";

    fn code() -> Code {
        Code::new(EPIC.code, CODE).unwrap_or_else(|| panic!("a code"))
    }

    #[test]
    fn the_line_says_the_code_and_nothing_else() {
        let line = code_line(&code());
        assert_eq!(line, format!(r#"{{"code":"{CODE}"}}"#));
        assert_eq!(read_code_line(&EPIC, &format!("{line}\r\n")), Some(code()));
        for bad in [
            String::new(),
            "{}".to_owned(),
            format!(r#"{{"code":"{CODE}","x":1}}"#),
            format!(r#"{{"code":"{CODE}0"}}"#),
            format!(r#"["{CODE}"]"#),
            CODE.to_owned(),
            format!(r#"{{"code":"{CODE}"{}}}"#, " ".repeat(LINE_MAX_BYTES)),
        ] {
            assert_eq!(read_code_line(&EPIC, &bad), None, "{bad}");
        }
    }

    #[test]
    fn the_arguments_go_there_and_back() {
        let data = std::env::temp_dir().join("signin-run");
        let args = Args {
            recipe: &EPIC,
            data: data.clone(),
        };
        assert_eq!(Args::parse(args.to_args()), Some(args));
        let swapped: Vec<OsString> = vec![
            "--data".into(),
            data.clone().into(),
            "--recipe".into(),
            "epic".into(),
        ];
        assert!(Args::parse(swapped).is_some());
        let shown = format!(
            "{:?}",
            Args::parse(
                Args {
                    recipe: &EPIC,
                    data: data.clone()
                }
                .to_args()
            )
        );
        assert!(!shown.contains("signin-run"), "{shown}");
    }

    #[test]
    fn bad_arguments_are_refused() {
        let data: OsString = std::env::temp_dir().join("x").into();
        let cases: Vec<Vec<OsString>> = vec![
            vec![],
            vec!["--recipe".into(), "epic".into()],
            vec!["--data".into(), data.clone()],
            vec![
                "--recipe".into(),
                "gog".into(),
                "--data".into(),
                data.clone(),
            ],
            vec![
                "--recipe".into(),
                "epic".into(),
                "--data".into(),
                "relative".into(),
            ],
            vec![
                "--recipe".into(),
                "epic".into(),
                "--data".into(),
                data.clone(),
                "--x".into(),
                "y".into(),
            ],
            vec![
                "--recipe".into(),
                "epic".into(),
                "--recipe".into(),
                "epic".into(),
                "--data".into(),
                data.clone(),
            ],
            vec!["--recipe".into(), "epic".into(), "--data".into()],
        ];
        for case in cases {
            assert_eq!(Args::parse(case.clone()), None, "{case:?}");
        }
    }
}
