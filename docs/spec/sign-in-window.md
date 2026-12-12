# Asobia's sign-in window

Some stores' programs sign in with a code their web page gives: legendary
(Epic) now, gogdl (GOG) and nile (Amazon) later. Asobia shows that page in a
small window of its own, catches the code and hands it to the store's
program (`legendary auth --code <code>`, `legendary.md`). The window is not
named after a store: one program, one closed table of **recipes**, one row
per store. A second way needs no window at all: the system browser shows the
store's page and the player pastes the code into Asobia.

Why a window of Asobia's own: the pinned legendary 0.21.1 cannot open its
own sign-in window (Python 3.14 with pythonnet 3.0.5) and falls back to the
browser and its standard input; Qt's web view has no user agent setting and
is not on Qt's allowlist. Heroic signs in the same way with its own window
(the author's choice, 13.12.2026).

Code: `crates/asobia-signin` (the library: no OS, `forbid(unsafe_code)`; the
program `src/bin/asobia-signin/`, Windows only, on `wry` and `tao`), the
daemon's `crates/asobia-daemon/src/epic/window.rs`. Protocol: `ipc.md`,
1.18, feature `epic_sign_in_ways`.

```text
window way:  epic.sign_in {way: "window"} -> the daemon starts
             asobia-signin --recipe epic --data <data>/tools/signin/run-<random>
             -> Epic's page in the window -> the redirect (caught, never loaded) or
             the JSON page (read) -> {"code":"..."} on its standard output, exit 0
             -> the daemon: legendary auth --code <code>
browser way: epic.sign_in {way: "browser"} -> waiting_code {browser_url}
             -> the window opens browser_url in the system browser -> Epic shows
             the JSON page -> the player pastes it -> epic.sign_in_code {text}
             -> code_from_paste -> legendary auth --code <code>
```

## Recipes

`asobia_signin::recipe`: the store, the page the window opens, the page the
browser way opens, the user agent, the code's shape and where it shows up.
The program and the daemon name a recipe by id, never by an address.

| Recipe | Store's program | The window opens | Caught | Code |
|---|---|---|---|---|
| `epic` | legendary | `https://www.epicgames.com/id/login?responseType=code`, user agent `Mozilla/5.0 (Windows NT 10.0; Win64; x64) EpicGamesLauncher` (Heroic's) | the redirect `https://localhost/launcher/authorized?code=<code>`; the JSON page `https://www.epicgames.com/id/api/redirect` (`authorizationCode`) | 32 hex digits |

The browser way for `epic` opens what `https://legendary.gl/epiclogin`
redirects to: Epic's login with `redirectUrl` set to the JSON page
(`clientId=34a02cf8f4414e29b15921876da36f9a`, legendary's client). The
author saw that page with the code after a sign-in (12.12.2026).

**Next rows** (written down in the module docs, not added; each needs a
check of the store's flow first): `gog` (gogdl; GOG Galaxy's client, a fixed
address, the code on the redirect to `https://embed.gog.com/on_login_success`)
and `amazon` (nile; an address nile makes for each sign-in with its own PKCE
verifier, the code in `openid.oa2.authorization_code`).

## The program

`asobia-signin --recipe <id> --data <absolute folder>`

| End | Exit | Standard output |
|---|---|---|
| a code caught | 0 | `{"code":"<code>"}` once |
| closed by the player | 2 | nothing |
| no WebView2, the window or its web view could not be made, not Windows | 3 | nothing |
| bad arguments | 4 | nothing |
| the line could not be written | 1 | nothing |

It has the Windows subsystem in every build (no console ever flashes); its
standard output is the pipe the daemon hands it. That such a program's line
reaches the pipe is tested with the fake window (`fake-signin`, same
subsystem) started through the daemon's own tool process
(`crates/asobia-signin/tests/fake_program.rs`).

### The window

| What | How |
|---|---|
| size | 520 by 720 logical pixels (at least 360 by 480), centered on its screen, brought to the front (the player just asked for it) |
| title | "Asobia · Epic Games · <host of the page shown>": the player sees where they type |
| profile | WebView2's data in `--data`, a folder of this sign-in only |
| developer tools | off |
| downloads | refused |
| permissions (camera, microphone, place, notifications) | refused |
| a new window | not opened: the address loads in the same view by the same rules |
| navigation | `https` only; the recipe's redirect is caught as the navigation starts and never loaded |
| the JSON page | read only when the page's own address is the recipe's page; the address is read together with the text and checked again, with the view's address, when the text comes back |

There is no message bridge from pages to the program (no `window.ipc`): the
program asks the JSON page for its text itself (WebView2's `ExecuteScript`),
and only that page.

## Catches

`asobia_signin::catch`. Addresses are read by the `url` crate, as a browser
reads them, then compared exactly:

| Check | Why |
|---|---|
| `https` only | `http`, `file`, `data`, `javascript`, `about` never load, and never give a code |
| no user name or password in the address | `https://www.epicgames.com@evil.example/` is a page of `evil.example` |
| the whole host equal to the recipe's | `localhost.evil.example`, `www.epicgames.com.evil.example` are other hosts |
| the default port only | `https://localhost:8443/...` is someone's own server |
| the code in the query, exactly once | a code in the `#fragment` or two `code=` words is no code |
| a catch host and loopback addresses never load | the code must never reach a program listening on the player's computer |

**Social sign-ins** (Google, Apple, Steam, Xbox, PlayStation and others) go
through their own hosts, so any `https` page may load in the window: only
the catch is strict. A page there cannot reach the program (no bridge), and
the JSON page is read only at Epic's own address.

**Pasted text** (the browser way) may be the code alone, the whole JSON page
(with what a browser adds around it: "Pretty-print", a tree view's
`key: value` lines) or the redirect address. The JSON field decides first,
then a redirect address in the text, then the whole text trimmed of spaces
and quotes. One code, however often it is written, is the code; two
different codes are none (`epic.code_bad`, the player pastes again). More
than 4 KiB is refused unread.

## The daemon

`crates/asobia-daemon/src/epic/window.rs`:

- The program is `asobia-signin.exe` next to the daemon's own program;
  missing, the window way is refused at once (`epic.window_unavailable`).
- It runs in a Windows job like legendary's (32 processes for WebView2's
  own, 3 GiB, ended with the job), its outputs piped, no input. The job's
  start flags hide a console only, never a window.
- WebView2's own variables (`WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS`,
  `WEBVIEW2_BROWSER_EXECUTABLE_FOLDER`, `WEBVIEW2_USER_DATA_FOLDER` and the
  like) are removed from its environment: nobody else's settings for it
  reach the sign-in.
- **A data folder per sign-in:** `<data>/tools/signin/run-<random>`, made
  before the start, deleted after the end (tried for five seconds, while
  WebView2's processes let go), and anything left is deleted when the daemon
  starts. Epic's cookies never outlive the sign-in.
- Exit 2 is `cancelled`, 3 `epic.window_unavailable` (the dialog offers the
  browser way), any other end without a line `epic.sign_in_failed`.
  `epic.sign_in_cancel`, the network switch turning off and the daemon
  stopping end the job; ten minutes without a code is `epic.sign_in_failed`.
- The log says the window opened, caught a code or ended with its number;
  never the line, the code or a pasted text.

## Tests

- `crates/asobia-signin`: recipes, the code's shape and its hidden `Debug`,
  every catch with real-looking and hostile addresses and pages, pastes, the
  line and the arguments; the fake window as a process.
- `crates/asobia-daemon/tests/epic_accounts.rs`: both ways with the fake
  window run inside the test and the fake legendary.

## Not verified

- **The real window was never opened**, and no real sign-in was made: the
  author signs in himself first, both ways.
- That Epic's page works in WebView2 with this user agent and ends at the
  localhost redirect (Heroic's code says so for its Electron window), and
  that social sign-ins work when their new windows load in the same view
  (a page that needs `window.opener` would not).
- That the window comes to the front when the daemon starts it: Windows lets
  a background process take the foreground only in some cases; `tao` then
  tries its own trick (a synthetic Alt key press). The window may stay behind
  with a flashing taskbar button. The client could let the daemon take the
  foreground (`AllowSetForegroundWindow`) as the player presses the button.
- That WebView2's processes fit the job's 32 processes and 3 GiB, and that
  the data folder can always go within five seconds.
- The browser way's JSON page today (legendary issue #720: Epic once gave
  `authorizationCode: null`; the redirect address in the same page is read
  then).
