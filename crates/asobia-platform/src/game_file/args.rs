//! A Windows command line (a shortcut's arguments) split into arguments
//! the way the C runtime splits `argv`, so a game started with them gets
//! what its shortcut gave it:
//!
//! - spaces and tabs separate arguments outside quotes;
//! - `"` starts and ends a quoted part; `""` inside quotes is one `"`;
//! - `2n` backslashes before a `"` are `n` backslashes and the quote is
//!   special, `2n + 1` are `n` backslashes and a plain `"`;
//! - backslashes not before a `"` are themselves.

/// The most arguments kept from one command line.
const MAX_ARGS: usize = 256;

/// Splits `line` into arguments (see the module docs).
pub fn split_command_line(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut in_arg = false;
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                let mut slashes = 1;
                while chars.peek() == Some(&'\\') {
                    chars.next();
                    slashes += 1;
                }
                in_arg = true;
                if chars.peek() == Some(&'"') {
                    current.extend(std::iter::repeat_n('\\', slashes / 2));
                    if slashes % 2 == 1 {
                        chars.next();
                        current.push('"');
                    }
                } else {
                    current.extend(std::iter::repeat_n('\\', slashes));
                }
            }
            '"' => {
                in_arg = true;
                if quoted && chars.peek() == Some(&'"') {
                    chars.next();
                    current.push('"');
                } else {
                    quoted = !quoted;
                }
            }
            ' ' | '\t' if !quoted => {
                if in_arg {
                    out.push(std::mem::take(&mut current));
                    in_arg = false;
                    if out.len() >= MAX_ARGS {
                        return out;
                    }
                }
            }
            c => {
                in_arg = true;
                current.push(c);
            }
        }
    }
    if in_arg {
        out.push(current);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_split_as_the_c_runtime_splits_them() {
        let cases: &[(&str, &[&str])] = &[
            ("", &[]),
            ("   ", &[]),
            ("-windowed -w 1280", &["-windowed", "-w", "1280"]),
            (r#""a b" c"#, &["a b", "c"]),
            (
                r#"-path "C:\Games\My Game\""#,
                &["-path", r#"C:\Games\My Game""#],
            ),
            (
                r#"-path "C:\Games\My Game\\""#,
                &["-path", r"C:\Games\My Game\"],
            ),
            (r#"a\\\"b"#, &[r#"a\"b"#]),
            (r"a\\b", &[r"a\\b"]),
            (r#""say ""hi""" x"#, &[r#"say "hi""#, "x"]),
            (r#""""#, &[""]),
            ("a\tb", &["a", "b"]),
        ];
        for (line, want) in cases {
            assert_eq!(split_command_line(line), *want, "{line:?}");
        }
        assert_eq!(split_command_line(&"x ".repeat(1000)).len(), MAX_ARGS);
    }
}
