//! Asobia's own sign-in window, for stores whose program signs in with a code from a web
//! page (`docs/spec/sign-in-window.md`). legendary is the first: Asobia catches the code
//! Epic's page gives and runs `legendary auth --code <code>`. gogdl and nile would be next
//! rows of the same table ([`recipe`]).
//!
//! Two ways to get the code, both ending in the daemon's memory, then the store program's
//! argument list (never a log, a file or the window's state):
//!
//! ```text
//! the window way:  the daemon starts asobia-signin.exe --recipe epic --data <folder>
//!                  -> the store's page in a WebView2 window of its own
//!                  -> the redirect (never loaded, taken only from the store's own page)
//!                     or the JSON page: catch::navigation_from, catch::catch_from_page
//!                  -> one line {"code":"..."} -> exit 0
//! the browser way: the system browser at Recipe::browser_url -> the store shows the code
//!                  -> the player pastes it into Asobia -> catch::code_from_paste
//! ```
//!
//! This library knows no OS and opens nothing: the window program
//! (`src/bin/asobia-signin/`, Windows only, feature `window`) and the daemon use it.
//!
//! # Map of the crate
//!
//! | Module | What it holds |
//! |---|---|
//! | [`recipe`] | the closed table of recipes: the store, its pages, its user agent, where the code shows up |
//! | [`code`] | [`Code`]: a checked code that never prints |
//! | [`catch`] | where a code is found: an address, the JSON page, a paste |
//! | [`program`] | the window program's arguments, its one line and its exit codes |
//! | [`fake`] | a fake window for tests, as a program and inside a test |

#![forbid(unsafe_code)]

pub mod catch;
pub mod code;
pub mod fake;
pub mod program;
pub mod recipe;

pub use catch::{
    Asker, Navigation, catch_from_page, catch_from_url, code_from_paste, navigation,
    navigation_from,
};
pub use code::{Code, CodeFormat};
pub use program::{Args, exit};
pub use recipe::{EPIC, RECIPES, Recipe};
