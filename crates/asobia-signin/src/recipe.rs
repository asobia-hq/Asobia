//! The closed table of **recipes**: one row per store whose program signs in with a code
//! from a web page. A recipe says which page the window opens, as which browser, and where
//! the code shows up. There is no other way to make one: the window program and the daemon
//! name a recipe by its id ([`find`]), never by an address.
//!
//! | Recipe | Store's program | The window opens | The code is caught | Code |
//! |---|---|---|---|---|
//! | `epic` | legendary (`auth --code <code>`) | Epic's sign-in page, as Epic's launcher (`EpicGamesLauncher` in the user agent) | the redirect to `https://localhost/launcher/authorized?code=<code>` (never loaded), or the JSON page `https://www.epicgames.com/id/api/redirect` (its `authorizationCode`) | 32 hex digits |
//!
//! **The next rows** (written down, not added: each needs its own check of the store's
//! flow before it goes in):
//!
//! | Recipe | Store's program | The window would open | The code would be caught |
//! |---|---|---|---|
//! | `gog` | gogdl (`auth --code <code>`) | a fixed address: `https://auth.gog.com/auth?client_id=46899977096215655&redirect_uri=https://embed.gog.com/on_login_success?origin=client&response_type=code&layout=client2` (GOG Galaxy's own client, as Heroic does) | the redirect to `https://embed.gog.com/on_login_success?code=<code>` |
//! | `amazon` | nile (`register --code <code>`, with the verifier nile made) | an address nile makes for each sign-in (`auth --login --non-interactive`: PKCE, so it holds its own verifier); the recipe would take the start address from the daemon | the redirect to `https://www.amazon.com/?openid.oa2.authorization_code=<code>` (Amazon's page itself, so the catch would be the query word, not the host) |
//!
//! **Epic's facts** (checked 13.12.2026 by reading the sources, never by signing in):
//!
//! - The window opens `https://www.epicgames.com/id/login?responseType=code` with the user
//!   agent `Mozilla/5.0 (Windows NT 10.0; Win64; x64) EpicGamesLauncher`: what Heroic
//!   Games Launcher's sign-in window does today (`src/frontend/screens/WebView/index.tsx`
//!   in its repository). With that user agent Epic ends the sign-in with a redirect to
//!   `https://localhost/launcher/authorized?code=<code>`; Heroic reads `code` there.
//! - The browser way opens the address `https://legendary.gl/epiclogin` redirects to
//!   (checked: a 302 to Epic's login with `redirectUrl` pointing at
//!   `https://www.epicgames.com/id/api/redirect?clientId=34a02cf8f4414e29b15921876da36f9a&responseType=code`).
//!   After the sign-in Epic shows that JSON page, whose `authorizationCode` legendary asks
//!   for (`legendary/cli.py`, `auth`); the author saw it on 12.12.2026.
//! - Either page may come in the window: both are caught.

use crate::code::CodeFormat;

/// A redirect that carries the code in its query: `https://<host><path>?<param>=<code>`.
/// The window never loads it (it is caught as the navigation starts), and never loads any
/// other address on its host either.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Redirect {
    /// The exact host, lowercase.
    pub host: &'static str,
    /// The exact path.
    pub path: &'static str,
    /// The query word whose value is the code. Exactly one of it must be there.
    pub param: &'static str,
}

/// A page that shows the code as JSON: `https://<host><path>` (any query), whose `field`
/// is the code. The window reads the text of a page only when its address is this one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JsonPage {
    /// The exact host, lowercase.
    pub host: &'static str,
    /// The exact path.
    pub path: &'static str,
    /// The JSON field that holds the code.
    pub field: &'static str,
}

/// One store's way to a code; see the module docs.
#[derive(Debug, PartialEq, Eq)]
pub struct Recipe {
    /// The id the daemon and the window program name it by.
    pub id: &'static str,
    /// The store's name, for the window's title.
    pub store: &'static str,
    /// The page Asobia's sign-in window opens.
    pub window_url: &'static str,
    /// The page the browser way opens in the system browser (the store then shows the
    /// code for the player to paste).
    pub browser_url: &'static str,
    /// The window's user agent: the store's sign-in may need it to look like its own
    /// launcher.
    pub user_agent: &'static str,
    /// The shape of the store's code.
    pub code: CodeFormat,
    /// The redirects that carry the code.
    pub redirects: &'static [Redirect],
    /// The pages that show the code as JSON.
    pub pages: &'static [JsonPage],
}

/// Epic Games, for legendary.
pub const EPIC: Recipe = Recipe {
    id: "epic",
    store: "Epic Games",
    window_url: "https://www.epicgames.com/id/login?responseType=code",
    browser_url: "https://www.epicgames.com/id/login?redirectUrl=https%3A%2F%2Fwww.epicgames.com%2Fid%2Fapi%2Fredirect%3FclientId%3D34a02cf8f4414e29b15921876da36f9a%26responseType%3Dcode",
    // Heroic Games Launcher's (src/frontend/screens/WebView/index.tsx, `epicUserAgent`).
    user_agent: "Mozilla/5.0 (Windows NT 10.0; Win64; x64) EpicGamesLauncher",
    code: CodeFormat::Hex32,
    redirects: &[Redirect {
        host: "localhost",
        path: "/launcher/authorized",
        param: "code",
    }],
    pages: &[JsonPage {
        host: "www.epicgames.com",
        path: "/id/api/redirect",
        field: "authorizationCode",
    }],
};

/// Every recipe.
pub const RECIPES: &[&Recipe] = &[&EPIC];

/// The recipe named `id`, if there is one.
pub fn find(id: &str) -> Option<&'static Recipe> {
    RECIPES.iter().copied().find(|r| r.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_has_epic_only_and_every_address_is_https() {
        assert_eq!(RECIPES.iter().map(|r| r.id).collect::<Vec<_>>(), ["epic"]);
        assert_eq!(find("epic"), Some(&EPIC));
        assert_eq!(find("Epic"), None);
        assert_eq!(find("gog"), None);
        for recipe in RECIPES {
            for url in [recipe.window_url, recipe.browser_url] {
                let parsed = url::Url::parse(url).unwrap_or_else(|e| panic!("{url}: {e}"));
                assert_eq!(parsed.scheme(), "https", "{url}");
            }
            assert!(recipe.user_agent.contains("EpicGamesLauncher"));
            for r in recipe.redirects {
                assert_eq!(r.host, r.host.to_ascii_lowercase());
                assert!(r.path.starts_with('/'));
            }
            for p in recipe.pages {
                assert_eq!(p.host, p.host.to_ascii_lowercase());
                assert!(p.path.starts_with('/'));
            }
        }
    }

    #[test]
    fn the_browser_way_lands_on_the_json_page_of_the_recipe() {
        // The browser address carries the JSON page as its `redirectUrl`.
        let url = url::Url::parse(EPIC.browser_url).unwrap_or_else(|e| panic!("{e}"));
        let target = url
            .query_pairs()
            .find(|(k, _)| k == "redirectUrl")
            .map(|(_, v)| v.into_owned())
            .unwrap_or_default();
        let target = url::Url::parse(&target).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(target.host_str(), Some(EPIC.pages[0].host));
        assert_eq!(target.path(), EPIC.pages[0].path);
        assert!(
            target
                .query_pairs()
                .any(|(k, v)| k == "clientId" && v == "34a02cf8f4414e29b15921876da36f9a")
        );
    }
}
