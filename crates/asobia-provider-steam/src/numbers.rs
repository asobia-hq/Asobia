//! Strict reading of ids from Steam's files and folder names.
//!
//! `str::parse` accepts `+7` and a later `trim` accepts ` 7 `, so
//! `appmanifest_+7.acf` and `appmanifest_7.acf` would be the same app. An
//! id here is only plain ASCII digits, without a leading zero, and not 0:
//! one id has exactly one spelling.

/// An app id or account id: `1`..=`4294967295`, digits only.
pub(crate) fn parse_id(text: &str) -> Option<u32> {
    parse_u64(text)
        .and_then(|n| u32::try_from(n).ok())
        .filter(|&n| n != 0)
}

/// A whole number written by Steam: digits only, no sign, no leading zero
/// (except `0` itself).
pub(crate) fn parse_u64(text: &str) -> Option<u64> {
    let canonical = !text.is_empty()
        && text.bytes().all(|b| b.is_ascii_digit())
        && (text == "0" || !text.starts_with('0'));
    if canonical { text.parse().ok() } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_spelling_per_id() {
        assert_eq!(parse_id("7"), Some(7));
        assert_eq!(parse_id("4294967295"), Some(u32::MAX));
        for bad in [
            "",
            "0",
            "+7",
            "-7",
            " 7",
            "7 ",
            "07",
            "7x",
            "4294967296",
            "७",
        ] {
            assert_eq!(parse_id(bad), None, "{bad:?}");
        }
        assert_eq!(parse_u64("0"), Some(0));
        assert_eq!(parse_u64("00"), None);
    }
}
