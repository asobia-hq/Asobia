//! The token scrubber: every line legendary prints passes through it before Asobia keeps,
//! parses or shows any of it. It hides what could sign someone in, or name the account:
//!
//! - the value after `-AUTH_PASSWORD=`, `-epicovt=` and `-epicsandboxid`-like launch
//!   arguments that carry a code (`-AUTH_PASSWORD`, `-epicovt`);
//! - Epic's tokens (`eg1~...`) and JSON web tokens (`eyJ...` with two dots);
//! - the value of a key that names a secret (`access_token`, `refresh_token`,
//!   `exchange_code`, `authorizationCode`, `code`, `password`, `sid`, `token`, ...), as
//!   `"key": "value"`, `key=value` or `key: value`; for a display name, a cookie or an
//!   authorization header the rest of the line (they hold spaces or several values);
//! - the name after "logged in as";
//! - the folder of a user in a path (the one after the users folder of Windows or macOS,
//!   or the home folder of Linux);
//! - every run of 32 or more hex digits (authorization codes, account ids).
//!
//! JSON stays JSON: a value inside a JSON string is hidden only up to that string's end,
//! escaped quotes are stepped over, and a hidden value that was not a string becomes the
//! string `"[hidden]"`.
//!
//! The scrubber is not the only fence: legendary's output never reaches a log (only the
//! command, its exit code and its time do), and no command runs with `-v`.

/// What a hidden value becomes.
pub const HIDDEN: &str = "[hidden]";

/// Keys whose values are hidden, compared without case.
const SECRET_KEYS: &[&str] = &[
    "access_token",
    "refresh_token",
    "exchange_code",
    "exchangecode",
    "authorizationcode",
    "authorization_code",
    "auth_code",
    "code",
    "password",
    "sid",
    "token",
    "id_token",
    "device_secret",
    "secret",
    "displayname",
    "display_name",
    "account_id",
    "accountid",
    "email",
    "cookie",
    "authorization",
];

/// Secret keys whose value runs on past spaces: to the end of the line, or of the JSON
/// string or object it is in.
const LINE_KEYS: &[&str] = &["displayname", "display_name", "cookie", "authorization"];

/// Launch arguments whose values are hidden (compared without case).
const SECRET_ARGS: &[&str] = &["-auth_password=", "-epicovt=", "-auth_login="];

/// `line` with every secret hidden; see the module docs.
pub fn scrub(line: &str) -> String {
    let mut text = hide_args(line);
    text = hide_tokens(&text, "eg1~");
    text = hide_jwts(&text);
    text = hide_keys(&text);
    text = hide_logged_in_as(&text);
    text = hide_user_folders(&text);
    hide_hex_runs(&text)
}

fn is_token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '~' | '+' | '/' | '=' | '%')
}

/// The end (byte index) of the value that starts at `from`: up to whitespace, a quote,
/// a comma or a closing bracket.
fn value_end(text: &str, from: usize) -> usize {
    text[from..]
        .char_indices()
        .find(|(_, c)| c.is_whitespace() || matches!(c, '"' | '\'' | ',' | '}' | ']' | ')' | ';'))
        .map_or(text.len(), |(i, _)| from + i)
}

/// The next place, at `from` or after, where one of a few words stands in a line (already
/// lowercased). Each word's next place is kept and looked for again only once the search
/// passed it, so a whole line costs one pass per word however many matches it holds (a
/// `list --json` answer is one line of several megabytes). `from` only grows.
struct Finder<'a> {
    lower: &'a str,
    words: &'a [&'a str],
    /// Only whole words (not inside a longer name).
    whole: bool,
    /// Per word: where it stands next, `None` once nowhere any more.
    next: Vec<Option<usize>>,
}

impl<'a> Finder<'a> {
    fn new(lower: &'a str, words: &'a [&'a str], whole: bool) -> Self {
        let mut finder = Self {
            lower,
            words,
            whole,
            next: Vec::new(),
        };
        finder.next = words.iter().map(|w| finder.find(w, 0)).collect();
        finder
    }

    fn find(&self, word: &str, mut from: usize) -> Option<usize> {
        let is_name = |c: char| c.is_ascii_alphanumeric() || c == '_';
        loop {
            let at = from + self.lower.get(from..)?.find(word)?;
            let end = at + word.len();
            let alone = !self.whole
                || (self.lower[..at]
                    .chars()
                    .next_back()
                    .is_none_or(|c| !is_name(c))
                    && self.lower[end..].chars().next().is_none_or(|c| !is_name(c)));
            if alone {
                return Some(at);
            }
            from = end;
        }
    }

    /// The first word at `from` or after: where it starts and how long it is.
    fn next(&mut self, from: usize) -> Option<(usize, usize)> {
        for i in 0..self.words.len() {
            if self.next[i].is_some_and(|at| at < from) {
                self.next[i] = self.find(self.words[i], from);
            }
        }
        self.next
            .iter()
            .zip(self.words)
            .filter_map(|(at, w)| at.map(|at| (at, w.len())))
            .min()
    }
}

fn hide_args(line: &str) -> String {
    let lower = line.to_ascii_lowercase();
    let mut finder = Finder::new(&lower, SECRET_ARGS, false);
    let mut out = String::with_capacity(line.len());
    let mut copied = 0;
    let mut from = 0;
    while let Some((at, len)) = finder.next(from) {
        let start = at + len;
        let end = value_end(line, start);
        if end > start {
            out.push_str(&line[copied..start]);
            out.push_str(HIDDEN);
            copied = end;
        }
        // Never into the middle of a character: `start` is right after an ASCII word, and
        // `end` at a character's start.
        from = end.max(start);
    }
    out.push_str(&line[copied..]);
    out
}

fn hide_tokens(line: &str, prefix: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(at) = rest.find(prefix) {
        out.push_str(&rest[..at]);
        let after = &rest[at..];
        let end = after
            .char_indices()
            .find(|(_, c)| !is_token_char(*c))
            .map_or(after.len(), |(i, _)| i);
        out.push_str(HIDDEN);
        rest = &after[end.max(prefix.len())..];
    }
    out.push_str(rest);
    out
}

fn hide_jwts(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(at) = rest.find("eyJ") {
        out.push_str(&rest[..at]);
        let after = &rest[at..];
        let end = after
            .char_indices()
            .find(|(_, c)| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '=')))
            .map_or(after.len(), |(i, _)| i);
        let candidate = &after[..end];
        if candidate.matches('.').count() >= 2 && candidate.len() > 20 {
            out.push_str(HIDDEN);
            rest = &after[end..];
        } else {
            out.push_str("eyJ");
            rest = &after[3..];
        }
    }
    out.push_str(rest);
    out
}

/// `key` (as a whole word, without case) followed by `"`, `:` or `=`, then its value. In
/// JSON (the key in quotes) a value that is not a string (a number, `null`, an object, a
/// list) becomes the string `"[hidden]"`, so the JSON stays JSON. A key inside the text
/// of a JSON string (`"description": "the code: X"`) hides only up to that string's end.
fn hide_keys(line: &str) -> String {
    let lower = line.to_ascii_lowercase();
    let mut finder = Finder::new(&lower, SECRET_KEYS, true);
    let bytes = line.as_bytes();
    let mut strings = Strings::default();
    let mut out = String::with_capacity(line.len());
    let mut copied = 0;
    let mut from = 0;
    while let Some((at, len)) = finder.next(from) {
        let whole_line = LINE_KEYS.contains(&&lower[at..at + len]);
        // After the key: an optional closing quote, spaces, `:` or `=`, spaces, then the
        // value.
        let mut i = at + len;
        let in_quotes = matches!(bytes.get(i), Some(b'"' | b'\''));
        // In a JSON string, and not as the whole of it (a key of its own): the value stays
        // inside that string.
        let key_of_its_own = at > 0 && bytes[at - 1] == b'"' && bytes.get(i) == Some(&b'"');
        let within = strings.inside_at(bytes, at) && !key_of_its_own;
        if in_quotes {
            i += 1;
        }
        while bytes.get(i) == Some(&b' ') {
            i += 1;
        }
        if !matches!(bytes.get(i), Some(b':' | b'=')) {
            from = at + len;
            continue;
        }
        i += 1;
        while bytes.get(i) == Some(&b' ') {
            i += 1;
        }
        let (start, end, with) = if within {
            match (bytes.get(i), bytes.get(i + 1)) {
                // The string ends here: no value.
                (Some(b'"'), _) => (i, i, HIDDEN),
                // An escaped quote: the value is what it quotes.
                (Some(b'\\'), Some(b'"')) => {
                    let start = i + 2;
                    (start, string_text_end(bytes, start, false), HIDDEN)
                }
                _ => (i, string_text_end(bytes, i, !whole_line), HIDDEN),
            }
        } else {
            match bytes.get(i) {
                Some(&quote @ (b'"' | b'\'')) => {
                    let start = i + 1;
                    (start, quoted_end(bytes, start, quote), HIDDEN)
                }
                Some(b'{' | b'[') if in_quotes => (i, json_value_end(bytes, i), QUOTED_HIDDEN),
                _ if in_quotes => (i, value_end(line, i), QUOTED_HIDDEN),
                _ if whole_line => (i, line_value_end(bytes, i), HIDDEN),
                _ => (i, value_end(line, i), HIDDEN),
            }
        };
        if end > start {
            out.push_str(&line[copied..start]);
            out.push_str(with);
            copied = end;
        }
        from = end.max(at + len);
    }
    out.push_str(&line[copied..]);
    out
}

/// Where the line is in or out of a JSON string, followed forwards only (the places asked
/// only grow), so a long line costs one pass.
#[derive(Default)]
struct Strings {
    pos: usize,
    inside: bool,
    escaped: bool,
}

impl Strings {
    fn inside_at(&mut self, bytes: &[u8], at: usize) -> bool {
        while self.pos < at && self.pos < bytes.len() {
            let b = bytes[self.pos];
            if self.inside {
                match (self.escaped, b) {
                    (true, _) => self.escaped = false,
                    (false, b'\\') => self.escaped = true,
                    (false, b'"') => self.inside = false,
                    _ => {}
                }
            } else if b == b'"' {
                self.inside = true;
            }
            self.pos += 1;
        }
        self.inside
    }
}

/// The end (byte index) of a quoted value that starts at `from`: its closing `quote`, a
/// `"` escaped with a backslash stepped over.
fn quoted_end(bytes: &[u8], from: usize, quote: u8) -> usize {
    let mut escaped = false;
    for (i, &b) in bytes.iter().enumerate().skip(from) {
        match (escaped, b) {
            (true, _) => escaped = false,
            (false, b'\\') if quote == b'"' => escaped = true,
            (false, b) if b == quote => return i,
            _ => {}
        }
    }
    bytes.len()
}

/// The end (byte index) of a value inside the text of a JSON string, starting at `from`:
/// at the string's end or an escape, and when `short` also at whitespace and the
/// punctuation that ends a plain value.
fn string_text_end(bytes: &[u8], from: usize, short: bool) -> usize {
    bytes
        .iter()
        .enumerate()
        .skip(from)
        .find(|&(_, &b)| {
            matches!(b, b'"' | b'\\')
                || (short
                    && (b.is_ascii_whitespace()
                        || matches!(b, b'\'' | b',' | b'}' | b']' | b')' | b';')))
        })
        .map_or(bytes.len(), |(i, _)| i)
}

/// The end (byte index) of a value that runs on past spaces: the end of the line, or a
/// quote, a closing brace or bracket.
fn line_value_end(bytes: &[u8], from: usize) -> usize {
    bytes
        .iter()
        .enumerate()
        .skip(from)
        .find(|&(_, &b)| matches!(b, b'"' | b'}' | b']' | b'\n' | b'\r'))
        .map_or(bytes.len(), |(i, _)| i)
}

/// The name after "logged in as" (legendary: `Successfully logged in as "<name>"`): the
/// quoted text, else the rest of the line.
fn hide_logged_in_as(line: &str) -> String {
    const PHRASE: &str = "logged in as ";
    let lower = line.to_ascii_lowercase();
    let bytes = line.as_bytes();
    let mut out = String::with_capacity(line.len());
    let mut copied = 0;
    let mut from = 0;
    while let Some(found) = lower.get(from..).and_then(|rest| rest.find(PHRASE)) {
        let at = from + found + PHRASE.len();
        let (start, end) = match bytes.get(at) {
            Some(&quote @ (b'"' | b'\'')) => (at + 1, quoted_end(bytes, at + 1, quote)),
            _ => (at, line_value_end(bytes, at)),
        };
        if end > start {
            out.push_str(&line[copied..start]);
            out.push_str(HIDDEN);
            copied = end;
        }
        from = end.max(at);
    }
    out.push_str(&line[copied..]);
    out
}

/// The folder of a user in a path (the one after the users folder of Windows or macOS, or
/// the home folder of Linux; also with doubled backslashes in JSON): the name goes. The
/// roots are made from pieces, so no user path stands in the code.
fn hide_user_folders(line: &str) -> String {
    let (users, home, bs) = ("users", "home", '\\');
    let roots = [
        format!("{bs}{users}{bs}"),
        format!("/{users}/"),
        format!("/{home}/"),
    ];
    let roots: Vec<&str> = roots.iter().map(String::as_str).collect();
    let lower = line.to_ascii_lowercase();
    let mut finder = Finder::new(&lower, &roots, false);
    let bytes = line.as_bytes();
    let mut out = String::with_capacity(line.len());
    let mut copied = 0;
    let mut from = 0;
    while let Some((at, len)) = finder.next(from) {
        let mut start = at + len;
        while matches!(bytes.get(start), Some(b'\\' | b'/')) {
            start += 1;
        }
        let end = bytes
            .iter()
            .enumerate()
            .skip(start)
            .find(|&(_, &b)| matches!(b, b'\\' | b'/' | b'"' | b'\'' | b'\n' | b'\r'))
            .map_or(bytes.len(), |(i, _)| i);
        if end > start {
            out.push_str(&line[copied..start]);
            out.push_str(HIDDEN);
            copied = end;
        }
        from = end.max(at + len);
    }
    out.push_str(&line[copied..]);
    out
}

/// What a hidden JSON value that was not a string becomes.
const QUOTED_HIDDEN: &str = "\"[hidden]\"";

/// The end (byte index, after its closing bracket) of the JSON object or list that starts
/// at `from`, strings and their escapes skipped; the line's end when it does not close.
fn json_value_end(bytes: &[u8], from: usize) -> usize {
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for (i, b) in bytes.iter().enumerate().skip(from) {
        if in_string {
            match (escaped, b) {
                (true, _) => escaped = false,
                (false, b'\\') => escaped = true,
                (false, b'"') => in_string = false,
                _ => {}
            }
            continue;
        }
        match b {
            b'"' => in_string = true,
            b'{' | b'[' => depth += 1,
            b'}' | b']' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return i + 1;
                }
            }
            _ => {}
        }
    }
    bytes.len()
}

fn hide_hex_runs(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut run = String::new();
    let flush = |run: &mut String, out: &mut String| {
        if run.len() >= 32 {
            out.push_str(HIDDEN);
        } else {
            out.push_str(run);
        }
        run.clear();
    };
    for c in line.chars() {
        if c.is_ascii_hexdigit() {
            run.push(c);
        } else {
            flush(&mut run, &mut out);
            out.push(c);
        }
    }
    flush(&mut run, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_codes_tokens_and_jwts_are_hidden() {
        let cases = [
            (
                "game.exe -AUTH_LOGIN=unused -AUTH_PASSWORD=abcDEF123 -AUTH_TYPE=exchangecode",
                "abcDEF123",
            ),
            ("-epicovt=/tmp/ovt-file", "ovt-file"),
            ("[Core] INFO: refreshing eg1~a.b.c-_xyz/ok", "eg1~a.b.c"),
            (
                "bearer eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0In0.sig_nat-ure",
                "eyJhbGci",
            ),
        ];
        for (line, secret) in cases {
            let out = scrub(line);
            assert!(!out.contains(secret), "{line} -> {out}");
            assert!(out.contains(HIDDEN), "{out}");
        }
    }

    #[test]
    fn secret_keys_lose_their_values_in_every_spelling() {
        let lines = [
            r#"{"access_token": "secret-one", "expires_in": 7200}"#,
            r#"{'refresh_token':'secret-two'}"#,
            "exchange_code=secret-three&x=1",
            "authorizationCode: secret-four",
            r#"{"displayName": "Some Player"}"#,
            "?code=secret-five",
            r#""account_id":"secret-six""#,
        ];
        for line in lines {
            let out = scrub(line);
            for secret in [
                "secret-one",
                "secret-two",
                "secret-three",
                "secret-four",
                "Some Player",
                "secret-five",
                "secret-six",
            ] {
                assert!(!out.contains(secret), "{line} -> {out}");
            }
        }
        // Words that only contain a key are left alone.
        assert_eq!(
            scrub("[cli] INFO: encoded files: 3"),
            "[cli] INFO: encoded files: 3"
        );
        assert_eq!(scrub("expires_in: 7200"), "expires_in: 7200");
    }

    #[test]
    fn long_hex_runs_are_hidden_short_ones_stay() {
        let out = scrub("[cli] INFO: account 0123456789abcdef0123456789abcdef signed in");
        assert_eq!(out, format!("[cli] INFO: account {HIDDEN} signed in"));
        let progress =
            "[DLManager] INFO: = Progress: 12.34% (123/1000), Running for 00:00:10, ETA: 00:01:20";
        assert_eq!(scrub(progress), progress);
    }

    #[test]
    fn a_sign_in_code_is_hidden_however_it_is_written() {
        let code = "f00dfeedF00DFEEDf00dfeedf00dfeed";
        for line in [
            format!("[Core] INFO: Logging in with authorization code {code}"),
            format!("auth --code {code}"),
            format!("{{\"authorizationCode\": \"{code}\"}}"),
            format!("https://localhost/launcher/authorized?code={code}"),
        ] {
            let out = scrub(&line);
            assert!(!out.contains(code), "{out}");
            assert!(out.contains(HIDDEN), "{out}");
        }
    }

    #[test]
    fn plain_lines_pass_unchanged() {
        for line in [
            "[cli] INFO: Install size: 1234.56 MiB",
            "[cli] INFO: Download size: 1000.00 MiB (Compression savings: 18.9%)",
            "[DLManager] INFO:  - Downloaded: 123.45 MiB, Written: 234.56 MiB",
            "[cli] INFO: Finished installation process in 12.34 seconds.",
            "",
            "Привет, мир",
        ] {
            assert_eq!(scrub(line), line);
        }
    }

    #[test]
    fn odd_input_never_panics() {
        for line in [
            "-AUTH_PASSWORD=",
            "eg1~",
            "eyJ",
            "code=",
            "\"code\":",
            "token: \"",
            "é-AUTH_PASSWORD=é",
            "code=code=code",
            // An empty value, then letters of two bytes: the search must not land inside
            // one (the reviewer's case).
            "x -epicovt= ééééééé",
            "-AUTH_PASSWORD= ééééééé -epicovt=",
            "\"token\": {\"a\": \"é",
            "\"code\": [",
        ] {
            let _ = scrub(line);
        }
    }

    /// A secret key whose value is not a string becomes the string `"[hidden]"`: the
    /// answer stays JSON, so `list --json` can still be counted.
    #[test]
    fn json_stays_json() {
        let line = r#"[{"app_name": "A", "token": {"x": "s1", "y": [1, "}"]}, "code": null, "sid": 42, "password": true, "refresh_token": "s2"}]"#;
        let out = scrub(line);
        let parsed: serde_json::Value =
            serde_json::from_str(&out).unwrap_or_else(|e| panic!("{e}: {out}"));
        assert_eq!(parsed[0]["app_name"], "A");
        for key in ["token", "code", "sid", "password", "refresh_token"] {
            assert_eq!(parsed[0][key], HIDDEN, "{key}: {out}");
        }
        assert!(!out.contains("s1") && !out.contains("s2"), "{out}");
    }

    /// One line of several megabytes with a secret key in every entry is scrubbed in one
    /// pass, not once per match (the old way took minutes).
    #[test]
    fn a_long_line_with_many_matches_is_quick() {
        let entry = r#"{"app_name": "Game", "code": "c0de", "namespace": "n"}, "#;
        let line = format!("[{}{{}}]", entry.repeat(60_000));
        let started = std::time::Instant::now();
        let out = scrub(&line);
        assert!(!out.contains("c0de"));
        assert!(
            started.elapsed() < std::time::Duration::from_secs(5),
            "{:?}",
            started.elapsed()
        );
    }
}
