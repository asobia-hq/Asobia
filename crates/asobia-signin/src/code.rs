//! [`Code`]: a sign-in code a store's page gave, checked against the recipe's format when
//! it is made. It is a secret for a minute or two (whoever has it can sign in as the player
//! once), so it is never printed: its `Debug` says only that it is hidden, it has no
//! `Display` and no serde. [`Code::as_str`] is for the two places that must hand it on.

/// The shape of a store's code. Every recipe names one; a text of any other shape is not a
/// code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodeFormat {
    /// 32 hex digits (Epic's `authorizationCode`). Lowercase and uppercase are both taken
    /// and kept as they came.
    Hex32,
}

impl CodeFormat {
    /// Whether `text`, whole, has this shape.
    pub fn fits(self, text: &str) -> bool {
        match self {
            Self::Hex32 => text.len() == 32 && text.bytes().all(|b| b.is_ascii_hexdigit()),
        }
    }

    /// The longest code of this shape, in bytes.
    pub fn max_len(self) -> usize {
        match self {
            Self::Hex32 => 32,
        }
    }

    /// Whether `byte` can be part of a code of this shape (the scanner of pasted text uses
    /// it to find where a code ends).
    pub(crate) fn is_code_byte(self, byte: u8) -> bool {
        match self {
            Self::Hex32 => byte.is_ascii_hexdigit(),
        }
    }
}

/// A checked sign-in code; see the module docs. A clone is wiped when it goes too.
#[derive(Clone, PartialEq, Eq)]
pub struct Code(pub(crate) String);

impl Code {
    /// `text` as a code of `format`, or `None` when it has another shape. Nothing is
    /// trimmed or changed: the callers find the code in what they read first.
    pub fn new(format: CodeFormat, text: &str) -> Option<Self> {
        format.fits(text).then(|| Self(text.to_owned()))
    }

    /// The code itself. Only for handing it on: to the store's program as its argument
    /// (`legendary auth --code <code>`), and on the window program's one line to the
    /// daemon ([`crate::program::code_line`]). Never for a log, a file, a message or the
    /// window's state.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

// Not derived: the code is a secret.
impl std::fmt::Debug for Code {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Code(<hidden>)")
    }
}

/// Overwrites the code's bytes when it goes. Best effort only: copies made on the way (the
/// store program's argument list, the line read from the window program) are not wiped.
impl Drop for Code {
    fn drop(&mut self) {
        let mut bytes = std::mem::take(&mut self.0).into_bytes();
        bytes.iter_mut().for_each(|b| *b = 0);
        std::hint::black_box(&bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_32_hex_digits_are_an_epic_code() {
        let good = "0123456789abcdefABCDEF0123456789";
        assert_eq!(
            Code::new(CodeFormat::Hex32, good).map(|c| c.as_str().to_owned()),
            Some(good.to_owned())
        );
        for bad in [
            "",
            "0123456789abcdef0123456789abcde",
            "0123456789abcdef0123456789abcdef0",
            "0123456789abcdef0123456789abcdeg",
            " 0123456789abcdef0123456789abcdef",
            "--code=0123456789abcdef0123456789",
            "0123456789abcdef\u{0}123456789abcdef",
        ] {
            assert!(Code::new(CodeFormat::Hex32, bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn a_code_never_prints() {
        let code = Code::new(CodeFormat::Hex32, "0123456789abcdef0123456789abcdef")
            .unwrap_or_else(|| panic!("a code"));
        let shown = format!("{code:?} {:?}", Some(&code));
        assert!(!shown.contains("0123456789abcdef"), "{shown}");
        assert!(shown.contains("hidden"));
    }
}
