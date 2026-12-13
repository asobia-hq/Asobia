//! Where a code is found: in an address the window is about to load ([`navigation`],
//! [`catch_from_url`]), in the text of the recipe's JSON page ([`catch_from_page`]), and in
//! what the player pasted on the browser way ([`code_from_paste`]).
//!
//! **Addresses are compared exactly**, after the `url` crate read them as a browser does:
//!
//! | Check | Why |
//! |---|---|
//! | `https` only | an `http`, `file`, `data` or `javascript` page never loads, and a code never comes from one |
//! | no user name or password in the address | `https://www.epicgames.com@evil.example/` is a page of `evil.example` |
//! | the host equal to the recipe's, whole | `www.epicgames.com.evil.example` and `localhost.evil.example` are other hosts |
//! | the default port only | `https://localhost:8443/launcher/authorized` is someone's own server |
//! | the code in the query, exactly once | a code in the `#fragment`, or two `code=` words (even the same one twice), is no code |
//! | a catch host (`localhost`) and loopback addresses never load | the code must never reach a program listening there |
//!
//! **Who asks decides too** ([`navigation_from`]). A page anywhere (a link's page, a frame on
//! the store's page) could send the window to the redirect with a code of its own: Asobia
//! would then sign in to someone else's account. So a redirect is taken only when the page
//! the window shows navigates itself and is one of the store's own ([`Recipe::origins`]);
//! from any other page, and from a new window (`window.open`, `target=_blank`), it is
//! dropped, never loaded.
//!
//! **Texts** (a page, a paste) are read leniently, since a browser's copy of a JSON page
//! may carry its own words around it ("Pretty-print", a tree view's `key: value` lines):
//!
//! 1. the recipe's JSON field followed by a code (`"authorizationCode": "<code>"`, or
//!    `authorizationCode: "<code>"`);
//! 2. else a recipe's redirect address written in it (`https://localhost/launcher/authorized?code=<code>`);
//! 3. else (a paste only) the whole text, trimmed and without quotes, is the code.
//!
//! The first of these that finds anything decides: one code, however often it is written,
//! is the code; two different codes are none (the player pastes again).

use url::{Host, Url};

use crate::code::Code;
use crate::recipe::{JsonPage, Recipe, Redirect};

/// The longest paste read (the daemon refuses a longer one before it gets here).
pub const PASTE_MAX_BYTES: usize = 4 * 1024;

/// The longest page text read; a longer one is read up to here.
pub const PAGE_MAX_BYTES: usize = 64 * 1024;

/// What the window does with an address it is about to load.
#[derive(Debug, PartialEq, Eq)]
pub enum Navigation {
    /// An `https` page: it loads. Social sign-ins (Google, Apple, Steam, Xbox, PlayStation
    /// and others) go through their own hosts, so any `https` host may load.
    Load,
    /// The recipe's redirect with a code: never loaded; the code is the sign-in's.
    Caught(Code),
    /// Never loaded: not `https`, an address with a user name, a loopback address, or an
    /// address on a catch host that is not a whole catch (a redirect that says no, a port).
    Refuse,
    /// The recipe's redirect with a code, asked for by a page that is not the store's own
    /// or by a new window ([`navigation_from`]): never loaded, and the code is dropped.
    Elsewhere,
}

/// Who asks the window to go to an address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asker<'a> {
    /// The page the view shows, navigating itself (a link, a script, a server's redirect):
    /// its address, "" before the first page showed.
    Page(&'a str),
    /// A new window asked for (`window.open`, `target=_blank`) by any frame, the frames of
    /// other sites on the store's page too.
    NewWindow,
}

/// What the window does with `url`, asked for by `asker`: [`navigation`], except that a
/// redirect with a code is taken only from one of the store's own pages
/// ([`Navigation::Elsewhere`] otherwise); see the module docs.
pub fn navigation_from(recipe: &Recipe, asker: Asker<'_>, url: &str) -> Navigation {
    match navigation(recipe, url) {
        Navigation::Caught(code) => match asker {
            Asker::Page(shown) if is_origin(recipe, shown) => Navigation::Caught(code),
            Asker::Page(_) | Asker::NewWindow => Navigation::Elsewhere,
        },
        other => other,
    }
}

/// Whether `url` is a page of the store's own ([`Recipe::origins`]): `https`, no user name,
/// the whole host one of them, the default port.
pub fn is_origin(recipe: &Recipe, url: &str) -> bool {
    https(url).is_some_and(|parsed| {
        parsed.port().is_none()
            && parsed
                .host_str()
                .is_some_and(|host| recipe.origins.contains(&host))
    })
}

/// What the window does with `url` by the address alone; see [`Navigation`]. The window asks
/// [`navigation_from`], which also looks at who asked.
pub fn navigation(recipe: &Recipe, url: &str) -> Navigation {
    let Some(parsed) = https(url) else {
        return Navigation::Refuse;
    };
    let on_catch_host = recipe
        .redirects
        .iter()
        .any(|r| parsed.host_str() == Some(r.host));
    if on_catch_host {
        return match catch_parsed(recipe, &parsed) {
            Some(code) => Navigation::Caught(code),
            None => Navigation::Refuse,
        };
    }
    let loopback = match parsed.host() {
        Some(Host::Ipv4(ip)) => ip.is_loopback() || ip.is_unspecified(),
        Some(Host::Ipv6(ip)) => ip.is_loopback() || ip.is_unspecified(),
        Some(Host::Domain(name)) => name == "localhost" || name.ends_with(".localhost"),
        None => true,
    };
    if loopback {
        Navigation::Refuse
    } else {
        Navigation::Load
    }
}

/// The code in `url` when it is one of the recipe's redirects; see the module docs.
pub fn catch_from_url(recipe: &Recipe, url: &str) -> Option<Code> {
    catch_parsed(recipe, &https(url)?)
}

/// Whether `url` is one of the recipe's JSON pages: only then does the window read a
/// page's text.
pub fn is_page(recipe: &Recipe, url: &str) -> bool {
    https(url).is_some_and(|parsed| page_of(recipe, &parsed).is_some())
}

/// The code on the recipe's JSON page: `url` must be the page's address, `text` its text.
/// Only the page's field and the redirect address are read (never a bare code).
pub fn catch_from_page(recipe: &Recipe, url: &str, text: &str) -> Option<Code> {
    let parsed = https(url)?;
    let page = page_of(recipe, &parsed)?;
    let text = cut(text, PAGE_MAX_BYTES);
    let text = text.replace("\\/", "/");
    one(field_codes(recipe, page, &text)).or_else(|| one(redirect_codes(recipe, &text)))
}

/// The code in what the player pasted: the code alone, the store's whole JSON page, or
/// the redirect address; see the module docs. `None` for a text longer than
/// [`PASTE_MAX_BYTES`].
pub fn code_from_paste(recipe: &Recipe, text: &str) -> Option<Code> {
    if text.len() > PASTE_MAX_BYTES {
        return None;
    }
    let text = text.replace("\\/", "/");
    let fields = recipe
        .pages
        .iter()
        .flat_map(|page| field_codes(recipe, page, &text))
        .collect();
    one(fields)
        .or_else(|| one(redirect_codes(recipe, &text)))
        .or_else(|| {
            let bare = text.trim().trim_matches(|c| c == '"' || c == '\'').trim();
            Code::new(recipe.code, bare)
        })
}

// ----- inside -------------------------------------------------------------------------

/// `url` read as a browser does, when it is `https` with no user name or password.
fn https(url: &str) -> Option<Url> {
    let parsed = Url::parse(url).ok()?;
    let plain = parsed.scheme() == "https"
        && parsed.username().is_empty()
        && parsed.password().is_none()
        && parsed.host().is_some();
    plain.then_some(parsed)
}

/// The redirect `parsed` is, when it is one whole (host, default port, path).
fn redirect_of<'r>(recipe: &'r Recipe, parsed: &Url) -> Option<&'r Redirect> {
    recipe.redirects.iter().find(|r| {
        parsed.host_str() == Some(r.host) && parsed.port().is_none() && parsed.path() == r.path
    })
}

/// The JSON page `parsed` is (host, default port, path; any query).
fn page_of<'r>(recipe: &'r Recipe, parsed: &Url) -> Option<&'r JsonPage> {
    recipe.pages.iter().find(|p| {
        parsed.host_str() == Some(p.host) && parsed.port().is_none() && parsed.path() == p.path
    })
}

/// The code of a redirect: its query word, exactly once, of the recipe's shape.
fn catch_parsed(recipe: &Recipe, parsed: &Url) -> Option<Code> {
    let redirect = redirect_of(recipe, parsed)?;
    let mut values = parsed
        .query_pairs()
        .filter(|(key, _)| key == redirect.param)
        .map(|(_, value)| value);
    let value = values.next()?;
    if values.next().is_some() {
        return None;
    }
    Code::new(recipe.code, &value)
}

/// Codes written after the page's field name: `field`, then quotes, spaces, `:` or `=`,
/// then a run of code bytes exactly as long as a code.
fn field_codes(recipe: &Recipe, page: &JsonPage, text: &str) -> Vec<Code> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    for (at, _) in text.match_indices(page.field) {
        let mut i = at + page.field.len();
        while i < bytes.len()
            && matches!(
                bytes[i],
                b'"' | b'\'' | b' ' | b'\t' | b'\r' | b'\n' | b':' | b'='
            )
        {
            i += 1;
        }
        let start = i;
        while i < bytes.len() && recipe.code.is_code_byte(bytes[i]) {
            i += 1;
        }
        if let Some(code) = text
            .get(start..i)
            .and_then(|run| Code::new(recipe.code, run))
        {
            found.push(code);
        }
    }
    found
}

/// Codes in the recipe's redirect addresses written in `text`.
fn redirect_codes(recipe: &Recipe, text: &str) -> Vec<Code> {
    let mut found = Vec::new();
    for redirect in recipe.redirects {
        let start = format!("https://{}{}", redirect.host, redirect.path);
        for (at, _) in text.match_indices(&start) {
            let rest = &text[at..];
            let end = rest
                .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | ','))
                .unwrap_or(rest.len());
            if let Some(code) = catch_from_url(recipe, &rest[..end]) {
                found.push(code);
            }
        }
    }
    found
}

/// The one code in `codes`, however often it is there; none for none or for two different.
fn one(mut codes: Vec<Code>) -> Option<Code> {
    let first = codes.pop()?;
    codes.iter().all(|c| *c == first).then_some(first)
}

/// `text` up to `max` bytes, cut at a character's edge.
fn cut(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recipe::EPIC;

    const CODE: &str = "0123456789abcdef0123456789abcdef";
    const OTHER: &str = "fedcba9876543210fedcba9876543210";

    fn page(code: &str) -> String {
        format!(
            r#"{{"warning":"Do not share this code with any 3rd party service.","redirectUrl":"https://localhost/launcher/authorized?code={code}","authorizationCode":"{code}","exchangeCode":null,"sid":null}}"#
        )
    }

    fn text(code: Option<Code>) -> Option<String> {
        code.map(|c| c.as_str().to_owned())
    }

    const PAGE_URL: &str = "https://www.epicgames.com/id/api/redirect?clientId=34a02cf8f4414e29b15921876da36f9a&responseType=code";

    #[test]
    fn the_redirect_is_caught_and_never_loaded() {
        let url = format!("https://localhost/launcher/authorized?code={CODE}");
        assert_eq!(text(catch_from_url(&EPIC, &url)), Some(CODE.into()));
        match navigation(&EPIC, &url) {
            Navigation::Caught(code) => assert_eq!(code.as_str(), CODE),
            other => panic!("{other:?}"),
        }
        // Uppercase host and an explicit default port are the same address.
        let same = format!("https://LOCALHOST:443/launcher/authorized?code={CODE}&x=1");
        assert_eq!(text(catch_from_url(&EPIC, &same)), Some(CODE.into()));
    }

    #[test]
    fn hostile_addresses_give_no_code() {
        for url in [
            // http, and other schemes.
            format!("http://localhost/launcher/authorized?code={CODE}"),
            format!("file:///launcher/authorized?code={CODE}"),
            // Look-alike hosts.
            format!("https://localhost.evil.example/launcher/authorized?code={CODE}"),
            format!("https://evil.example/localhost/launcher/authorized?code={CODE}"),
            // A user name: the host is the one after the `@`.
            format!("https://localhost@evil.example/launcher/authorized?code={CODE}"),
            format!("https://u:p@localhost/launcher/authorized?code={CODE}"),
            // Another port, another path.
            format!("https://localhost:8443/launcher/authorized?code={CODE}"),
            format!("https://localhost/launcher/authorized/x?code={CODE}"),
            format!("https://localhost/Launcher/Authorized?code={CODE}"),
            // The code in the fragment, two codes, a code of another shape.
            format!("https://localhost/launcher/authorized#code={CODE}"),
            format!("https://localhost/launcher/authorized?code={CODE}&code={OTHER}"),
            format!("https://localhost/launcher/authorized?code={CODE}&code={CODE}"),
            "https://localhost/launcher/authorized?code=12345".to_owned(),
            "https://localhost/launcher/authorized?error=access_denied".to_owned(),
            "not an address".to_owned(),
        ] {
            assert_eq!(text(catch_from_url(&EPIC, &url)), None, "{url}");
        }
    }

    #[test]
    fn only_https_pages_off_the_catch_host_load() {
        for url in [
            "https://www.epicgames.com/id/login?responseType=code",
            "https://accounts.google.com/o/oauth2/auth?x=1",
            "https://steamcommunity.com/openid/login",
            // A look-alike of the catch host is just another host.
            "https://localhost.evil.example/launcher/authorized?code=0",
        ] {
            assert_eq!(navigation(&EPIC, url), Navigation::Load, "{url}");
        }
        for url in [
            "http://www.epicgames.com/id/login",
            "about:blank",
            "data:text/html,hi",
            "javascript:alert(1)",
            "file:///C:/x",
            "https://www.epicgames.com@evil.example/",
            "https://localhost/launcher/authorized?error=access_denied",
            "https://localhost:8443/launcher/authorized?code=0123456789abcdef0123456789abcdef",
            "https://localhost/",
            "https://127.0.0.1/",
            "https://[::1]/",
            "https://0.0.0.0/",
            "https://x.localhost/",
        ] {
            assert_eq!(navigation(&EPIC, url), Navigation::Refuse, "{url}");
        }
    }

    #[test]
    fn a_redirect_is_taken_only_from_the_stores_own_page() {
        let catch = format!("https://localhost/launcher/authorized?code={CODE}");
        let caught = |asker| match navigation_from(&EPIC, asker, &catch) {
            Navigation::Caught(code) => Some(code.as_str().to_owned()),
            Navigation::Elsewhere => None,
            other => panic!("{other:?}"),
        };
        for shown in [
            "https://www.epicgames.com/id/login?responseType=code",
            "https://epicgames.com/id/login",
            "https://WWW.EPICGAMES.COM:443/id/login/google",
        ] {
            assert_eq!(caught(Asker::Page(shown)), Some(CODE.into()), "{shown}");
        }
        // Another site's page (a link's page, a social sign-in), a look-alike, nothing shown
        // yet, and a new window (any frame may ask for one): the code is dropped.
        for shown in [
            "https://evil.example/",
            "https://accounts.google.com/signin",
            "https://www.epicgames.com.evil.example/id/login",
            "https://www.epicgames.com@evil.example/id/login",
            "https://store.epicgames.com/",
            "https://www.epicgames.com:8443/id/login",
            "http://www.epicgames.com/id/login",
            "about:blank",
            "",
        ] {
            assert_eq!(caught(Asker::Page(shown)), None, "{shown}");
        }
        assert_eq!(caught(Asker::NewWindow), None);
        // Every other address is as `navigation` says, whoever asks.
        for asker in [Asker::Page("https://evil.example/"), Asker::NewWindow] {
            assert_eq!(
                navigation_from(&EPIC, asker, "https://accounts.google.com/x"),
                Navigation::Load
            );
            assert_eq!(
                navigation_from(&EPIC, asker, "https://127.0.0.1/"),
                Navigation::Refuse
            );
            assert_eq!(
                navigation_from(
                    &EPIC,
                    asker,
                    "https://localhost/launcher/authorized?error=access_denied"
                ),
                Navigation::Refuse
            );
        }
    }

    #[test]
    fn the_json_page_is_read_only_at_its_own_address() {
        assert!(is_page(&EPIC, PAGE_URL));
        assert!(is_page(&EPIC, "https://www.epicgames.com/id/api/redirect"));
        assert_eq!(
            text(catch_from_page(&EPIC, PAGE_URL, &page(CODE))),
            Some(CODE.into())
        );
        // A browser's JSON view adds its own words.
        let pretty = format!("Pretty-print\n{}", page(CODE));
        assert_eq!(
            text(catch_from_page(&EPIC, PAGE_URL, &pretty)),
            Some(CODE.into())
        );
        for url in [
            "http://www.epicgames.com/id/api/redirect",
            "https://epicgames.com/id/api/redirect",
            "https://www.epicgames.com.evil.example/id/api/redirect",
            "https://www.epicgames.com@evil.example/id/api/redirect",
            "https://www.epicgames.com/id/api/redirect/",
            "https://www.epicgames.com:444/id/api/redirect",
            "https://evil.example/?u=https://www.epicgames.com/id/api/redirect",
        ] {
            assert!(!is_page(&EPIC, url), "{url}");
            assert_eq!(
                text(catch_from_page(&EPIC, url, &page(CODE))),
                None,
                "{url}"
            );
        }
        // A page is never read for a bare code.
        assert_eq!(text(catch_from_page(&EPIC, PAGE_URL, CODE)), None);
        // `authorizationCode: null` (it happened, legendary issue #720) with the redirect:
        // the redirect's code.
        let null = format!(
            r#"{{"redirectUrl":"https:\/\/localhost\/launcher\/authorized?code={CODE}","authorizationCode":null}}"#
        );
        assert_eq!(
            text(catch_from_page(&EPIC, PAGE_URL, &null)),
            Some(CODE.into())
        );
        let none = r#"{"authorizationCode":null,"redirectUrl":null}"#;
        assert_eq!(text(catch_from_page(&EPIC, PAGE_URL, none)), None);
    }

    #[test]
    fn a_paste_may_be_the_code_the_page_or_the_address() {
        for paste in [
            CODE.to_owned(),
            format!("  {CODE}\r\n"),
            format!("\"{CODE}\""),
            page(CODE),
            format!("Pretty-print\n{}\n", page(CODE)),
            // A tree view's copy (`key: value` lines).
            format!("warning: \"Do not share\"\nauthorizationCode: \"{CODE}\"\nsid: null"),
            format!("https://localhost/launcher/authorized?code={CODE}"),
            format!("{{\n  \"authorizationCode\" : \"{CODE}\"\n}}"),
        ] {
            assert_eq!(
                text(code_from_paste(&EPIC, &paste)),
                Some(CODE.into()),
                "{paste}"
            );
        }
    }

    #[test]
    fn a_paste_without_one_code_gives_none() {
        let too_long = format!("{}{}", page(CODE), " ".repeat(PASTE_MAX_BYTES));
        for paste in [
            String::new(),
            "   ".to_owned(),
            "hello".to_owned(),
            format!("{CODE}0"),
            format!("x{CODE}"),
            format!("{CODE} {OTHER}"),
            format!(r#"{{"authorizationCode":"{CODE}"}} {{"authorizationCode":"{OTHER}"}}"#),
            r#"{"authorizationCode":null}"#.to_owned(),
            format!("http://localhost/launcher/authorized?code={CODE}"),
            format!("https://localhost/launcher/authorized#code={CODE}"),
            too_long,
        ] {
            assert_eq!(text(code_from_paste(&EPIC, &paste)), None, "{paste}");
        }
    }

    #[test]
    fn odd_text_never_panics() {
        for paste in [
            "authorizationCode",
            "authorizationCode\"",
            "é".repeat(2000).as_str(),
            "https://localhost/launcher/authorized",
        ] {
            let _ = code_from_paste(&EPIC, paste);
            let _ = catch_from_page(&EPIC, PAGE_URL, paste);
        }
        let long = "é".repeat(PAGE_MAX_BYTES);
        assert_eq!(text(catch_from_page(&EPIC, PAGE_URL, &long)), None);
    }
}
