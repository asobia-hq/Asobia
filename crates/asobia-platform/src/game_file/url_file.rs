//! An Internet shortcut (`.url`): an INI file whose `[InternetShortcut]`
//! section has a `URL=` line. Steam's desktop shortcuts are such files,
//! with `URL=steam://rungameid/<appid>`.
//!
//! Only the Steam game's id is taken from it; any other link is not a game
//! Asobia adds (a web page, another launcher's link). The link is never
//! opened.

/// The Steam app of a `.url` file's bytes (UTF-8, ASCII, or UTF-16 with
/// its byte order mark), if it names one.
pub fn steam_app(bytes: &[u8]) -> Option<u32> {
    let text = match bytes {
        [0xFF, 0xFE, rest @ ..] => {
            let units: Vec<u16> = rest
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes(*c))
                .collect();
            String::from_utf16_lossy(&units)
        }
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    };
    let mut in_section = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_section = line.eq_ignore_ascii_case("[InternetShortcut]");
            continue;
        }
        if !in_section {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim().eq_ignore_ascii_case("URL") {
            return steam_link_appid(value.trim());
        }
    }
    None
}

/// The app of `steam://rungameid/<id>` or `steam://run/<id>` (a slash or
/// nothing after the id), else `None`.
pub fn steam_link_appid(link: &str) -> Option<u32> {
    let lower = link.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("steam://rungameid/")
        .or_else(|| lower.strip_prefix("steam://run/"))?;
    strict_appid(rest.strip_suffix('/').unwrap_or(rest))
}

/// A Steam app id: ASCII digits only, no sign or leading zero, not 0,
/// fits a `u32`. (A `rungameid` of a non-Steam shortcut is a 64-bit id;
/// it is not a Steam game and is refused.)
pub fn strict_appid(text: &str) -> Option<u32> {
    let plain = !text.is_empty()
        && text.len() <= 10
        && text.bytes().all(|b| b.is_ascii_digit())
        && !text.starts_with('0');
    plain.then(|| text.parse::<u32>().ok()).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steam_shortcuts_give_their_app() {
        let steam = "[{000214A0-0000-0000-C000-000000000046}]\r\nProp3=19,0\r\n\
                     [InternetShortcut]\r\nIDList=\r\nIconIndex=0\r\n\
                     URL=steam://rungameid/1145360\r\nIconFile=C:\\Steam\\steam\\games\\x.ico\r\n";
        assert_eq!(steam_app(steam.as_bytes()), Some(1_145_360));
        let wide: Vec<u8> = [0xFF, 0xFE]
            .into_iter()
            .chain(
                "[InternetShortcut]\nURL=steam://run/570/\n"
                    .encode_utf16()
                    .flat_map(u16::to_le_bytes),
            )
            .collect();
        assert_eq!(steam_app(&wide), Some(570));
    }

    #[test]
    fn other_links_are_not_steam_games() {
        for text in [
            "[InternetShortcut]\nURL=https://example.com/\n",
            "[InternetShortcut]\nURL=com.epicgames.launcher://apps/x?action=launch\n",
            "[Other]\nURL=steam://rungameid/10\n",
            "[InternetShortcut]\nURL=steam://rungameid/12345678901234567890\n",
            "[InternetShortcut]\nURL=steam://rungameid/010\n",
            "[InternetShortcut]\nURL=steam://rungameid/10 -shutdown\n",
            "[InternetShortcut]\nURL=steam://install/10\n",
            "",
        ] {
            assert_eq!(steam_app(text.as_bytes()), None, "{text:?}");
        }
    }
}
