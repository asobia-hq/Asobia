//! The text KeyValues format (`.vdf`, `.acf`): a hand-written parser.
//!
//! ```text
//! "AppState"
//! {
//!     "appid"   "10"
//!     "name"    "Some \"Game\""
//! }
//! ```
//!
//! Why our own parser and not the `keyvalues-parser` crate (0.2.4,
//! MIT OR Apache-2.0): these files are user-writable and may be garbage,
//! and that crate does not fit that. It is built on `pest`, its recursion
//! has no depth limit of its own (deep nesting can exhaust the stack),
//! it calls `unwrap` inside, and it needs valid UTF-8 text. What we need is small:
//! about 150 lines with a depth limit, typed errors and lossy UTF-8.
//!
//! The format, as Steam writes it:
//! - tokens are quoted strings, bare words, `{` and `}`;
//! - `//` starts a comment to the end of the line;
//! - in quoted strings `\\`, `\"`, `\n` and `\t` are escapes; any other
//!   backslash stays as it is (a hand-edited `C:\Games` survives);
//! - a bare word in brackets after a value (`[$WIN32]`) is a condition;
//!   we ignore it;
//! - the top level is a list of pairs, usually one.

use crate::kv::Kv;
use crate::limits::MAX_VDF_DEPTH;

/// Why a text VDF file was refused. The whole file is refused: a cut-off
/// file may be missing exactly the entries that matter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VdfError {
    /// The file ends inside a string or an object.
    Truncated,
    /// A `{` or `}` where it cannot be.
    Unexpected,
    /// Objects nested deeper than [`MAX_VDF_DEPTH`].
    TooDeep,
}

/// Parses a whole file into an object holding its top-level pairs.
pub(crate) fn parse(bytes: &[u8]) -> Result<Kv, VdfError> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let mut tokens = Tokens { src: bytes, pos: 0 };
    let pairs = parse_pairs(&mut tokens, 0)?;
    Ok(Kv::Obj(pairs))
}

/// Reads pairs until the closing `}` (or the end of the file at depth 0).
fn parse_pairs(tokens: &mut Tokens<'_>, depth: usize) -> Result<Vec<(String, Kv)>, VdfError> {
    let at_top = depth == 0;
    let mut pairs = Vec::new();
    loop {
        let key = match tokens.next()? {
            None if at_top => return Ok(pairs),
            None => return Err(VdfError::Truncated),
            Some(Token::Close) if at_top => return Err(VdfError::Unexpected),
            Some(Token::Close) => return Ok(pairs),
            Some(Token::Open) => return Err(VdfError::Unexpected),
            Some(Token::Word {
                text,
                quoted: false,
            }) if text.starts_with('[') => continue,
            Some(Token::Word { text, .. }) => text,
        };
        let value = match tokens.next()? {
            None => return Err(VdfError::Truncated),
            Some(Token::Close) => return Err(VdfError::Unexpected),
            Some(Token::Open) => {
                if depth + 1 > MAX_VDF_DEPTH {
                    return Err(VdfError::TooDeep);
                }
                Kv::Obj(parse_pairs(tokens, depth + 1)?)
            }
            Some(Token::Word { text, .. }) => Kv::Str(text),
        };
        pairs.push((key, value));
    }
}

#[derive(Debug, PartialEq)]
enum Token {
    Open,
    Close,
    Word { text: String, quoted: bool },
}

struct Tokens<'a> {
    src: &'a [u8],
    pos: usize,
}

impl Tokens<'_> {
    fn peek(&self) -> Option<u8> {
        self.src.get(self.pos).copied()
    }

    /// Skips whitespace and `//` comments.
    fn skip_blank(&mut self) {
        while let Some(c) = self.peek() {
            if c.is_ascii_whitespace() {
                self.pos += 1;
            } else if self.src.get(self.pos..self.pos + 2) == Some(b"//") {
                while self.peek().is_some_and(|c| c != b'\n') {
                    self.pos += 1;
                }
            } else {
                break;
            }
        }
    }

    fn next(&mut self) -> Result<Option<Token>, VdfError> {
        self.skip_blank();
        let Some(c) = self.peek() else {
            return Ok(None);
        };
        self.pos += 1;
        Ok(Some(match c {
            b'{' => Token::Open,
            b'}' => Token::Close,
            b'"' => Token::Word {
                text: self.quoted()?,
                quoted: true,
            },
            _ => {
                self.pos -= 1;
                Token::Word {
                    text: self.bare(),
                    quoted: false,
                }
            }
        }))
    }

    /// The rest of a quoted string; the opening quote is already read.
    fn quoted(&mut self) -> Result<String, VdfError> {
        let mut out = Vec::new();
        loop {
            let c = self.peek().ok_or(VdfError::Truncated)?;
            self.pos += 1;
            match c {
                b'"' => break,
                b'\\' => {
                    let e = self.peek().ok_or(VdfError::Truncated)?;
                    self.pos += 1;
                    match e {
                        b'\\' | b'"' => out.push(e),
                        b'n' => out.push(b'\n'),
                        b't' => out.push(b'\t'),
                        other => out.extend([b'\\', other]),
                    }
                }
                other => out.push(other),
            }
        }
        Ok(String::from_utf8_lossy(&out).into_owned())
    }

    /// A bare word: up to whitespace, a brace or a quote.
    fn bare(&mut self) -> String {
        let start = self.pos;
        while self
            .peek()
            .is_some_and(|c| !c.is_ascii_whitespace() && !matches!(c, b'{' | b'}' | b'"'))
        {
            self.pos += 1;
        }
        String::from_utf8_lossy(&self.src[start..self.pos]).into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(kv: Option<&Kv>) -> Option<&str> {
        kv.and_then(Kv::as_str)
    }

    #[test]
    fn reads_a_manifest_with_comments_escapes_and_conditions() {
        let text = br#""AppState" { "appid" "42" // comment
            "name" "Some \"Game\"" [$WIN32]
            "path" "D:\\Lib\\x" "raw" "C:\Games"
            bare word
            "UserConfig" { "language" "english" } }"#;
        let root = parse(text).unwrap();
        let state = root.get("appstate").unwrap();
        assert_eq!(s(state.get("appid")), Some("42"));
        assert_eq!(s(state.get("name")), Some("Some \"Game\""));
        assert_eq!(s(state.get("path")), Some(r"D:\Lib\x"));
        assert_eq!(s(state.get("raw")), Some(r"C:\Games"));
        assert_eq!(s(state.get("bare")), Some("word"));
        assert_eq!(
            s(state.get_path(&["userconfig", "LANGUAGE"])),
            Some("english")
        );
    }

    #[test]
    fn bom_and_empty_files_are_fine() {
        assert_eq!(
            parse(b"\xEF\xBB\xBF\"a\" \"b\""),
            Ok(Kv::Obj(vec![("a".into(), Kv::Str("b".into()))]))
        );
        assert_eq!(parse(b""), Ok(Kv::Obj(Vec::new())));
        assert_eq!(parse(b"  // only a comment"), Ok(Kv::Obj(Vec::new())));
    }

    #[test]
    fn invalid_utf8_is_read_lossily() {
        let root = parse(b"\"name\" \"a\xFFb\"").unwrap();
        assert_eq!(s(root.get("name")), Some("a\u{FFFD}b"));
    }

    #[test]
    fn broken_files_are_refused_with_a_reason() {
        assert_eq!(parse(br#""a" { "b" "c" "#), Err(VdfError::Truncated));
        assert_eq!(parse(br#""a" "unterminated"#), Err(VdfError::Truncated));
        assert_eq!(parse(br#""a" "x\"#), Err(VdfError::Truncated));
        assert_eq!(parse(br#""a""#), Err(VdfError::Truncated));
        assert_eq!(parse(b"}"), Err(VdfError::Unexpected));
        assert_eq!(parse(b"{ }"), Err(VdfError::Unexpected));
        assert_eq!(parse(br#""a" }"#), Err(VdfError::Unexpected));
    }

    #[test]
    fn deep_nesting_is_refused_without_overflowing_the_stack() {
        let deep = "\"k\" {".repeat(1_000_000);
        assert_eq!(parse(deep.as_bytes()), Err(VdfError::TooDeep));
        let ok = format!(
            "{}{}",
            "\"k\" {".repeat(MAX_VDF_DEPTH),
            "}".repeat(MAX_VDF_DEPTH)
        );
        assert!(parse(ok.as_bytes()).is_ok());
    }
}
