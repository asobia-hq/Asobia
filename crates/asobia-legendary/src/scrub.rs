//! The token scrubber: every line legendary prints passes through it before Asobia keeps,
//! parses or shows any of it. It hides what could sign someone in, or name the account:
//!
//! - the value after `-AUTH_PASSWORD=`, `-epicovt=` and `-epicsandboxid`-like launch
//!   arguments that carry a code (`-AUTH_PASSWORD`, `-epicovt`);
//! - Epic's tokens (`eg1~...`) and JSON web tokens (`eyJ...` with two dots);
//! - the value of a key that names a secret (`access_token`, `refresh_token`,
//!   `exchange_code`, `authorizationCode`, `code`, `password`, `sid`, `token`, ...), as
//!   `"key": "value"`, `key=value` or `key: value`;
//! - every run of 32 or more hex digits (authorization codes, account ids).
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
    "account_id",
    "accountid",
    "email",
];

/// Launch arguments whose values are hidden (compared without case).
const SECRET_ARGS: &[&str] = &["-auth_password=", "-epicovt=", "-auth_login="];

/// `line` with every secret hidden; see the module docs.
pub fn scrub(line: &str) -> String {
    let mut text = hide_args(line);
    text = hide_tokens(&text, "eg1~");
    text = hide_jwts(&text);
    text = hide_keys(&text);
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

fn hide_args(line: &str) -> String {
    let mut out = line.to_owned();
    for arg in SECRET_ARGS {
        let mut from = 0;
        loop {
            let lower = out.to_ascii_lowercase();
            let Some(at) = lower[from..].find(arg).map(|i| from + i) else {
                break;
            };
            let start = at + arg.len();
            let end = value_end(&out, start);
            if end > start {
                out.replace_range(start..end, HIDDEN);
            }
            from = start + HIDDEN.len().min(out.len() - start);
        }
    }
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

/// `key` (as a whole word, without case) followed by `"`, `:` or `=`, then its value.
fn hide_keys(line: &str) -> String {
    let mut out = line.to_owned();
    let mut from = 0;
    while from < out.len() {
        let lower = out.to_ascii_lowercase();
        let found = SECRET_KEYS
            .iter()
            .filter_map(|key| {
                let mut search = from;
                while let Some(i) = lower[search..].find(key).map(|i| search + i) {
                    let before = lower[..i].chars().next_back();
                    let after = lower[i + key.len()..].chars().next();
                    let word_start =
                        before.is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '_'));
                    let word_end = after.is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '_'));
                    if word_start && word_end {
                        return Some((i, key.len()));
                    }
                    search = i + key.len();
                }
                None
            })
            .min();
        let Some((at, len)) = found else {
            break;
        };
        // After the key: an optional closing quote, spaces, `:` or `=`, spaces, an optional
        // opening quote, then the value.
        let bytes = out.as_bytes();
        let mut i = at + len;
        if bytes.get(i) == Some(&b'"') || bytes.get(i) == Some(&b'\'') {
            i += 1;
        }
        while bytes.get(i) == Some(&b' ') {
            i += 1;
        }
        if !matches!(bytes.get(i), Some(b':') | Some(b'=')) {
            from = at + len;
            continue;
        }
        i += 1;
        while bytes.get(i) == Some(&b' ') {
            i += 1;
        }
        let quoted = matches!(bytes.get(i), Some(b'"') | Some(b'\''));
        if quoted {
            i += 1;
        }
        let end = if quoted {
            let quote = bytes.get(i - 1).copied().unwrap_or(b'"');
            out[i..]
                .bytes()
                .position(|b| b == quote)
                .map_or(out.len(), |p| i + p)
        } else {
            value_end(&out, i)
        };
        if end > i && &out[i..end] != HIDDEN {
            out.replace_range(i..end, HIDDEN);
            from = i + HIDDEN.len();
        } else {
            from = end.max(at + len);
        }
    }
    out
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
        ] {
            let _ = scrub(line);
        }
    }
}
