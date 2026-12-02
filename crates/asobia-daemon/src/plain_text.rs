//! Plain text out of the store's HTML (`game.about`).
//!
//! Steam sends descriptions and requirements as HTML. The window shows
//! plain text only, so the daemon takes everything else away: tags (and the
//! text of `script` and `style`), comments, links, control characters and
//! the characters that turn text around or hide in it (bidi controls,
//! invisible format characters). What comes out has no tag of the store's
//! markup, no URL that was a tag's attribute, and only `\n` as a control
//! character.
//!
//! It is plain text, not text without `<`: a `<` the store wrote as text
//! (`&lt;`, or a `<` that starts no tag) stays the character `<`, so a text
//! can still read like markup ("RAM < 4 GB" must survive, and so does
//! `&lt;img src=...&gt;`). The window shows it as plain text, never as
//! rich text (its `M3Text` is `Text.PlainText`, and the smoke test checks
//! every text of the tabs): that, not this module, is what keeps such a
//! text from loading anything.
//!
//! The functions are pure and bounded: the work stops once enough text is
//! there, whatever the input, and every result is cut to a length given by
//! the caller on a character boundary.

/// Longest text of a description or of one requirements block, in characters.
pub const MAX_TEXT_CHARS: usize = 2000;
/// Most items of a list (developers, genres, ...), and the longest item.
pub const MAX_LIST_ITEMS: usize = 10;
pub const MAX_ITEM_CHARS: usize = 100;

/// Tags that end a line, opening or closing.
const LINE_BREAKS: &[&str] = &["br", "div", "li", "ul", "ol", "tr", "table", "hr", "pre"];
/// Tags that leave a blank line, opening or closing.
const PARAGRAPH_BREAKS: &[&str] = &[
    "p",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "blockquote",
    "section",
    "article",
];

/// The text of `html` as plain text of at most `max_chars` characters:
/// line breaks where the markup had them, blank lines collapsed to one,
/// entities decoded once (`&amp;lt;` is `&lt;`, never `<`).
pub fn html_to_text(html: &str, max_chars: usize) -> String {
    // Enough that the cleaning below can still shrink it to `max_chars`.
    let budget = max_chars.saturating_mul(8).max(64);
    let stripped = strip_tags(html, budget);
    let decoded = decode_entities(&stripped);
    cut(&tidy(&decoded), max_chars)
}

/// Text that is already plain (read back from the cache), cleaned of control
/// and bidi characters and cut to `max_chars`; no tag is looked for.
pub fn tidy_bounded(text: &str, max_chars: usize) -> String {
    cut(&tidy(text), max_chars)
}

/// `text` (a name or a date) made safe and one line, at most `max_chars`
/// long; `None` when nothing is left.
pub fn one_line(text: &str, max_chars: usize) -> Option<String> {
    let text = html_to_text(text, max_chars.saturating_mul(2));
    // One space between words, also where a blank line was.
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let line = cut(&line, max_chars);
    (!line.is_empty()).then_some(line)
}

/// The items of a list as short plain lines, at most [`MAX_LIST_ITEMS`],
/// those that are empty after cleaning left out.
pub fn clean_list<'a>(items: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    items
        .into_iter()
        .filter_map(|item| one_line(item, MAX_ITEM_CHARS))
        .take(MAX_LIST_ITEMS)
        .collect()
}

/// A requirements block as plain "Label: value" lines. Steam starts one with
/// a heading line ("Minimum:" in the player's language): a first line that
/// is only a short label ending in a colon is dropped.
pub fn requirements_text(html: &str) -> Option<String> {
    let text = html_to_text(html, MAX_TEXT_CHARS + 200);
    let (first, rest) = text.split_once('\n').unwrap_or((text.as_str(), ""));
    let first = first.trim();
    let heading = first.ends_with(':')
        && first.chars().count() <= 40
        && first.matches(':').count() == 1
        && !rest.is_empty();
    let body = if heading { rest.trim() } else { text.trim() };
    let body = cut(body, MAX_TEXT_CHARS);
    (!body.is_empty()).then_some(body)
}

/// Drops tags, comments and the text of `script` and `style`. Stops once
/// `budget` bytes of text are collected. A tag that never closes drops the
/// rest of the input; a `<` that cannot start a tag stays as text.
fn strip_tags(html: &str, budget: usize) -> String {
    let mut out = String::new();
    let mut rest = html;
    while out.len() < budget {
        let Some(lt) = rest.find('<') else {
            push_bounded(&mut out, rest, budget);
            break;
        };
        push_bounded(&mut out, &rest[..lt], budget);
        let after = &rest[lt + 1..];
        let starts_tag = after
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || matches!(c, '/' | '!' | '?'));
        if !starts_tag {
            out.push('<');
            rest = after;
            continue;
        }
        if let Some(comment) = after.strip_prefix("!--") {
            match comment.find("-->") {
                Some(end) => rest = &comment[end + 3..],
                None => break,
            }
            continue;
        }
        let Some(end) = tag_end(after) else {
            break;
        };
        let (closing, name) = tag_name(&after[..end]);
        rest = &after[end + 1..];
        if !closing && (name == "script" || name == "style") {
            // Its text is code, not words: skip to the closing tag.
            let Some(at) = find_end_tag(rest, &name) else {
                break;
            };
            let from_closer = &rest[at..];
            match tag_end(from_closer) {
                Some(end) => rest = &from_closer[end + 1..],
                None => break,
            }
            continue;
        }
        if PARAGRAPH_BREAKS.contains(&name.as_str()) {
            break_to(&mut out, 2);
        } else if LINE_BREAKS.contains(&name.as_str()) {
            break_to(&mut out, 1);
        } else if name == "td" || name == "th" {
            out.push(' ');
        }
    }
    out
}

/// Ends `out` with at least `lines` line breaks, so that a break after a
/// break (`</p><p>`, `<br></li>`) adds nothing.
fn break_to(out: &mut String, lines: usize) {
    let have = out
        .bytes()
        .rev()
        .take(lines)
        .take_while(|b| *b == b'\n')
        .count();
    for _ in have..lines {
        out.push('\n');
    }
}

/// Adds `text` to `out` up to `budget` bytes in all, on a character boundary.
fn push_bounded(out: &mut String, text: &str, budget: usize) {
    let room = budget.saturating_sub(out.len());
    let mut end = text.len().min(room);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    out.push_str(&text[..end]);
}

/// The index of the `>` that ends the tag whose text (after `<`) is
/// `tag`, not counting one inside a quoted attribute value. Read the way
/// HTML reads it: a value is quoted only when its first character after
/// `=` (and spaces) is a quote; an unquoted value runs to a space or `>`,
/// quotes in it are only characters (Codex review, 02.12.2026: `a=="`
/// opened a quote there and let the next attribute's URL out as text).
fn tag_end(tag: &str) -> Option<usize> {
    enum At {
        /// Names, spaces, `/` between attributes.
        Between,
        /// Right after `=`, before the value.
        ValueStart,
        Quoted(u8),
        Unquoted,
    }
    let mut at = At::Between;
    for (i, b) in tag.bytes().enumerate() {
        at = match at {
            At::Quoted(q) => {
                if b == q {
                    At::Between
                } else {
                    At::Quoted(q)
                }
            }
            _ if b == b'>' => return Some(i),
            At::Between => {
                if b == b'=' {
                    At::ValueStart
                } else {
                    At::Between
                }
            }
            At::ValueStart => match b {
                b'"' | b'\'' => At::Quoted(b),
                b if b.is_ascii_whitespace() => At::ValueStart,
                _ => At::Unquoted,
            },
            At::Unquoted => {
                if b.is_ascii_whitespace() {
                    At::Between
                } else {
                    At::Unquoted
                }
            }
        };
    }
    None
}

/// The byte index of the end tag `</name` in `hay` (letter case aside)
/// that really ends the element: its name followed by a space, `/`, `>` or
/// the end of the text, so `</script-x>` or `</scripts>` inside a script is
/// not its end (Codex review, 02.12.2026). Each look starts after the last
/// one, so the whole text is gone through once.
fn find_end_tag(hay: &str, name: &str) -> Option<usize> {
    let closer = format!("</{name}");
    let mut from = 0;
    while let Some(found) = find_ignoring_case(&hay[from..], &closer) {
        let at = from + found;
        let after = hay.as_bytes().get(at + closer.len());
        if after.is_none_or(|b| b.is_ascii_whitespace() || matches!(b, b'/' | b'>')) {
            return Some(at);
        }
        // `<` is ASCII: one byte on is a character boundary.
        from = at + 1;
    }
    None
}

/// `(closing, lower-case name)` of a tag's text (after `<`, before `>`).
fn tag_name(tag: &str) -> (bool, String) {
    let (closing, tag) = match tag.strip_prefix('/') {
        Some(rest) => (true, rest),
        None => (false, tag),
    };
    let name: String = tag
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    (closing, name)
}

/// The byte index of the first `needle` (ASCII) in `hay`, letter case aside.
/// Matched byte by byte, so the index is on a character boundary.
fn find_ignoring_case(hay: &str, needle: &str) -> Option<usize> {
    let (hay, needle) = (hay.as_bytes(), needle.as_bytes());
    hay.windows(needle.len())
        .position(|w| w.eq_ignore_ascii_case(needle))
}

/// The entities Steam's text uses, and numeric ones, decoded once. An
/// unknown or broken entity stays as it was written; a number that is no
/// character (0, a surrogate, past U+10FFFF) is dropped.
fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        // An entity is short: look for its `;` only a few characters on.
        let window_end = after
            .char_indices()
            .nth(14)
            .map_or(after.len(), |(at, _)| at);
        let window = &after[..window_end];
        let decoded = window
            .find(';')
            .and_then(|semi| entity(&window[..semi]).map(|d| (d, semi)));
        match decoded {
            Some((d, semi)) => {
                if let Some(c) = d {
                    out.push(c);
                }
                rest = &after[semi + 1..];
            }
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// What one entity name stands for: `None` for one that is not known,
/// `Some(None)` for a number that is no character.
fn entity(name: &str) -> Option<Option<char>> {
    let named = match name {
        "amp" => '&',
        "quot" => '"',
        "apos" => '\'',
        "lt" => '<',
        "gt" => '>',
        "nbsp" => ' ',
        "ndash" => '\u{2013}',
        "mdash" => '\u{2014}',
        "hellip" => '\u{2026}',
        "trade" => '\u{2122}',
        "copy" => '\u{a9}',
        "reg" => '\u{ae}',
        _ => {
            let digits = name.strip_prefix('#')?;
            // `parse` and `from_str_radix` accept a sign; an entity does not.
            if digits.is_empty() || digits.starts_with(['+', '-']) {
                return None;
            }
            let number = match digits.strip_prefix(['x', 'X']) {
                Some(hex) if hex.starts_with(['+', '-']) => return None,
                Some(hex) => u32::from_str_radix(hex, 16),
                None => digits.parse::<u32>(),
            };
            return match number {
                Ok(n) => Some(char::from_u32(n).filter(|c| *c != '\0')),
                // Too big for a number, or no digits (`&#x;`).
                Err(e) if matches!(e.kind(), std::num::IntErrorKind::PosOverflow) => Some(None),
                Err(_) => None,
            };
        }
    };
    Some(Some(named))
}

/// Takes control characters (but `\n`) and bidi controls away, turns tabs,
/// no-break spaces and line separators into the plain thing, and collapses
/// runs of spaces and of blank lines.
fn tidy(text: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut line = String::new();
    let end_line = |line: &mut String, lines: &mut Vec<String>| {
        lines.push(line.trim().to_owned());
        line.clear();
    };
    for c in text.chars() {
        match c {
            '\n' | '\u{2028}' | '\u{2029}' => end_line(&mut line, &mut lines),
            ' ' | '\t' | '\u{a0}' => {
                if !line.ends_with(' ') {
                    line.push(' ');
                }
            }
            c if c.is_control() || is_hidden_mark(c) => {}
            c => line.push(c),
        }
    }
    end_line(&mut line, &mut lines);
    // At most one blank line in a row, none at the ends.
    let mut out = String::new();
    let mut blank = false;
    for l in lines {
        if l.is_empty() {
            blank = true;
            continue;
        }
        if !out.is_empty() {
            out.push_str(if blank { "\n\n" } else { "\n" });
        }
        blank = false;
        out.push_str(&l);
    }
    out
}

/// Characters that turn text around or hide in it: the bidi controls
/// (U+061C, U+200E, U+200F, U+202A to U+202E, U+2066 to U+2069), the byte
/// order mark, and the invisible format characters a player cannot see:
/// the soft hyphen, the Mongolian vowel separator, the zero-width space,
/// the word joiner and invisible operators (U+2060 to U+2064), the
/// deprecated format controls (U+206A to U+206F), the interlinear
/// annotation marks (U+FFF9 to U+FFFB) and the tag characters (U+E0000 to
/// U+E007F: text hidden in plain sight). The zero-width joiner and
/// non-joiner stay: emoji and some scripts (Persian, the Indic ones) need
/// them to be written right.
fn is_hidden_mark(c: char) -> bool {
    matches!(
        c,
        '\u{ad}'
            | '\u{61c}'
            | '\u{180e}'
            | '\u{200b}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{206f}'
            | '\u{feff}'
            | '\u{fff9}'..='\u{fffb}'
            | '\u{e0000}'..='\u{e007f}'
    )
}

/// At most `max` characters, cut on a character boundary, trailing space
/// taken off.
fn cut(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((at, _)) => text[..at].trim_end().to_owned(),
        None => text.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(html: &str) -> String {
        html_to_text(html, MAX_TEXT_CHARS)
    }

    #[test]
    fn tags_go_and_breaks_stay() {
        assert_eq!(text("<p>One</p><p>Two<br>three</p>"), "One\n\nTwo\nthree");
        assert_eq!(
            text("<ul><li><strong>OS:</strong> Windows 10</li><li>RAM: 8 GB</li></ul>"),
            "OS: Windows 10\nRAM: 8 GB"
        );
        assert_eq!(text("a <b>bold</b> <i>word</i>"), "a bold word");
    }

    #[test]
    fn script_style_and_comments_vanish_with_their_text() {
        assert_eq!(text("a<script>alert('x')</script>b"), "ab");
        assert_eq!(text("a<STYLE type=x>p{}</Style >b"), "ab");
        assert_eq!(text("a<!-- <b>hidden</b> -->b"), "ab");
        // Never closed: the rest goes with it.
        assert_eq!(text("a<script>alert(1)"), "a");
        assert_eq!(text("a<!-- never"), "a");
    }

    #[test]
    fn a_tag_that_never_closes_drops_the_rest_and_a_lone_angle_stays() {
        assert_eq!(text("before <a href=\"x\" and more words"), "before");
        assert_eq!(text("1 < 2 and 3 > 2"), "1 < 2 and 3 > 2");
        assert_eq!(text("<"), "<");
        assert_eq!(text("<<b>>"), "<>");
    }

    #[test]
    fn a_quoted_angle_bracket_does_not_end_a_tag() {
        assert_eq!(text("<a title=\"x>y\">link</a>"), "link");
        assert_eq!(
            text("<img alt='>' src=http://evil.test/x.png>after"),
            "after"
        );
    }

    #[test]
    fn quotes_count_only_where_html_counts_them() {
        // Codex review, 02.12.2026: `a=="` opened a quote and let `b`'s URL out.
        assert_eq!(
            text("<img a==\" b=\">https://example.test/\">after"),
            "after"
        );
        // Unquoted values with quotes inside, spaces around `=`.
        assert_eq!(text("<a href=x\"y title = 'a>b'>link</a>"), "link");
        assert_eq!(text("<a title= \"x>y\" >link</a>"), "link");
        // A quote that is no value's start is only a character.
        assert_eq!(text("<a \"x>y"), "y");
    }

    #[test]
    fn a_script_ends_only_at_its_own_end_tag() {
        // Codex review, 02.12.2026: `</script-x>` ended the script.
        assert_eq!(
            text("a<script>const s = \"</script-x>hidden\";</script>b"),
            "ab"
        );
        assert_eq!(text("a<script>x</scripts>y</SCRIPT >b"), "ab");
        assert_eq!(text("a<style>p{}</style/>b"), "ab");
        assert_eq!(text("a<script>x</script"), "a");
    }

    #[test]
    fn markup_that_is_only_escaped_text_stays_text_and_is_decoded_once() {
        assert_eq!(
            text("&lt;script&gt;alert(1)&lt;/script&gt;"),
            "<script>alert(1)</script>"
        );
        assert_eq!(text("&amp;lt;b&amp;gt;"), "&lt;b&gt;");
        assert_eq!(
            text("Tom &amp; Jerry &quot;x&quot; it&#39;s &#x41;&#66;"),
            "Tom & Jerry \"x\" it's AB"
        );
        assert_eq!(text("a&nbsp;&nbsp;b"), "a b");
    }

    #[test]
    fn weird_entities_are_left_or_dropped() {
        assert_eq!(text("a &unknown; b"), "a &unknown; b");
        assert_eq!(text("a & b &amp"), "a & b &amp");
        assert_eq!(text("&#0;x&#xD800;y&#x110000;z&#99999999999;"), "xyz");
        assert_eq!(text("&#-65;&#+65;&#;&#x;"), "&#-65;&#+65;&#;&#x;");
        assert_eq!(text("&&&&amp;"), "&&&&");
        assert_eq!(text("&жжжжжжжжжжжжжжж;"), "&жжжжжжжжжжжжжжж;");
    }

    #[test]
    fn control_and_bidi_characters_are_taken_out() {
        assert_eq!(text("a\u{0}b\u{7}c\u{1b}[31md\u{85}e"), "abc[31mde");
        assert_eq!(
            text("a\u{202e}b\u{2066}c\u{2069}d\u{200f}e\u{feff}"),
            "abcde"
        );
        assert_eq!(text("a\tb\r\nc\u{2028}d"), "a b\nc\nd");
        // Entities cannot smuggle them in.
        assert_eq!(text("a&#x202E;b&#8238;c&#7;d"), "abcd");
    }

    #[test]
    fn invisible_characters_go_but_the_joiners_emoji_need_stay() {
        // Red team, 02.12.2026: these passed before.
        let hidden = [
            '\u{ad}',
            '\u{180e}',
            '\u{200b}',
            '\u{2060}',
            '\u{2064}',
            '\u{206a}',
            '\u{206f}',
            '\u{fff9}',
            '\u{fffb}',
            '\u{e0001}',
            '\u{e0041}',
            '\u{e007f}',
        ];
        let input: String = hidden.iter().map(|c| format!("a{c}")).collect();
        assert_eq!(text(&input), "a".repeat(hidden.len()));
        // An entity cannot bring them back either.
        assert_eq!(text("a&#xE0041;b&#173;c&shy;d"), "abc&shy;d");
        // The zero-width joiner holds a family emoji together; the non-joiner
        // shapes Persian words.
        let family = "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}";
        assert_eq!(text(family), family);
        assert_eq!(
            text("\u{645}\u{6cc}\u{200c}\u{62e}"),
            "\u{645}\u{6cc}\u{200c}\u{62e}"
        );
    }

    #[test]
    fn a_less_than_written_as_text_stays_a_character() {
        // Plain text, not text without `<` (see the module's doc): the window
        // shows it as plain text, so these are only characters.
        assert_eq!(text("RAM &lt; 4 GB"), "RAM < 4 GB");
        assert_eq!(
            text("<<b>img src=http://evil.test/x.png>"),
            "<img src=http://evil.test/x.png>"
        );
        assert_eq!(text("&lt;img src=x&gt;"), "<img src=x>");
    }

    #[test]
    fn blank_lines_and_spaces_collapse() {
        assert_eq!(text("<p>a</p><p></p><br><br><p>b</p>"), "a\n\nb");
        assert_eq!(text("  a   b  \n\n\n\n  c  "), "a b\n\nc");
        assert_eq!(text("   "), "");
    }

    #[test]
    fn nested_and_broken_tags_do_not_confuse_it() {
        assert_eq!(
            text("<div><div><div><p><b><i>deep</i></b></p></div></div></div>"),
            "deep"
        );
        assert_eq!(text("<b><i>x</b></i></u>y"), "xy");
        assert_eq!(text("<p<p>a"), "a");
        assert_eq!(text("</>x"), "x");
        assert_eq!(text("<!DOCTYPE html>x"), "x");
        assert_eq!(text("<?xml version=\"1.0\"?>x"), "x");
    }

    #[test]
    fn the_result_is_cut_on_a_character_boundary() {
        let long = "ж".repeat(5000);
        assert_eq!(html_to_text(&long, 2000).chars().count(), 2000);
        assert_eq!(html_to_text("😀😀😀😀", 3), "😀😀😀");
        assert_eq!(html_to_text("ab cd", 3), "ab");
    }

    #[test]
    fn a_huge_hostile_input_is_cheap_and_bounded() {
        let started = std::time::Instant::now();
        assert_eq!(text(&"<b>".repeat(2_000_000)), "");
        assert!(text(&"<".repeat(3_000_000)).chars().count() <= MAX_TEXT_CHARS);
        assert_eq!(text(&"<script>x</script>".repeat(200_000)), "");
        assert_eq!(text(&"<script>".repeat(200_000)), "");
        assert_eq!(
            text(&"&amp;".repeat(2_000_000)).chars().count(),
            MAX_TEXT_CHARS
        );
        assert!(text(&"word ".repeat(1_000_000)).chars().count() <= MAX_TEXT_CHARS);
        assert!(started.elapsed() < std::time::Duration::from_secs(20));
    }

    #[test]
    fn lists_are_short_plain_lines() {
        let many: Vec<String> = (0..30).map(|i| format!("<b>Dev {i}</b>")).collect();
        let list = clean_list(many.iter().map(String::as_str));
        assert_eq!(list.len(), MAX_LIST_ITEMS);
        assert_eq!(list[0], "Dev 0");
        let long = "x".repeat(500);
        let list = clean_list(["", "  ", "<i></i>", "A\nB", long.as_str()]);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0], "A B");
        assert_eq!(list[1].chars().count(), MAX_ITEM_CHARS);
        // Red team, 02.12.2026: a blank line between paragraphs gave two spaces.
        assert_eq!(clean_list(["<p>Studio</p><p>Two</p>"]), ["Studio Two"]);
    }

    #[test]
    fn one_line_is_none_when_nothing_is_left() {
        assert_eq!(one_line("<script>x</script>", 50), None);
        assert_eq!(
            one_line("12 Nov, 2026", 50).as_deref(),
            Some("12 Nov, 2026")
        );
    }

    #[test]
    fn requirements_keep_label_lines_and_lose_the_heading() {
        let html = "<strong>Minimum:</strong><br><ul class=\"bb_ul\"><li><strong>OS *:</strong> Windows 10 64-bit<br></li><li><strong>Memory:</strong> 8 GB RAM<br></li></ul>";
        assert_eq!(
            requirements_text(html).as_deref(),
            Some("OS *: Windows 10 64-bit\nMemory: 8 GB RAM")
        );
        let ru = "<strong>Минимальные:</strong><br><ul><li>ОС: Windows 10</li></ul>";
        assert_eq!(requirements_text(ru).as_deref(), Some("ОС: Windows 10"));
        // No heading: the first line is a requirement.
        assert_eq!(
            requirements_text("<ul><li>OS: Windows</li><li>RAM: 4 GB</li></ul>").as_deref(),
            Some("OS: Windows\nRAM: 4 GB")
        );
        // A heading and nothing else stays as it is.
        assert_eq!(
            requirements_text("<strong>Minimum:</strong>").as_deref(),
            Some("Minimum:")
        );
        assert_eq!(requirements_text("<br>"), None);
    }
}
