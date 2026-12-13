//! The window itself: a `tao` window with a `wry` web view (WebView2), set up for one
//! sign-in and nothing else.
//!
//! | What | How |
//! |---|---|
//! | the page | the recipe's `window_url`, with its user agent |
//! | the title | "Asobia · <store> · <host of the page shown>", so the player sees where they type |
//! | the profile | WebView2's data in `--data` (a folder of this sign-in, deleted by the daemon after) |
//! | SmartScreen | on (wry turns it off unless the browser's switches are given: they are, without that one) |
//! | developer tools | off |
//! | downloads | refused |
//! | permissions (camera, microphone, place, notifications) | refused |
//! | a new window (`window.open`, `target=_blank`) | not opened: the address loads in this view, by the same rules, but a redirect with a code from it is dropped |
//! | every navigation of the page | only `https`; the recipe's redirect is caught as it starts and never loaded, and taken only while the view shows one of the store's own pages (`asobia_signin::navigation_from`) |
//! | a redirect dropped (another site's page asked for it) | the store's page loads again, once: a player signed in there gets a redirect from the store's own page |
//! | the JSON page | its text is read only when the page's own address is the recipe's page, checked when the text comes back too |
//! | caught | the line once, exit 0; closed: exit 2; no WebView2 or no window: exit 3 |
//!
//! The window opens centered and comes to the front: the player asked for it a moment ago.

use std::cell::RefCell;
use std::io::Write;
use std::rc::Rc;

use asobia_signin::catch::{catch_from_page, is_page};
use asobia_signin::program::code_line;
use asobia_signin::{Args, Asker, Code, Navigation, Recipe, exit, navigation_from};
use tao::dpi::{LogicalSize, PhysicalPosition};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::platform::run_return::EventLoopExtRunReturn;
use tao::window::{Window, WindowBuilder};
use wry::{
    NewWindowResponse, PageLoadEvent, PermissionResponse, WebContext, WebView, WebViewBuilder,
    WebViewBuilderExtWindows,
};

/// The window's size when it opens, in logical pixels.
const SIZE: (f64, f64) = (520.0, 720.0);

/// The smallest the player may make it.
const MIN_SIZE: (f64, f64) = (360.0, 480.0);

/// WebView2's switches. Given at all, they replace wry's own, which also turn SmartScreen
/// off (`msSmartScreenProtection`): the player types a password here and any `https` site
/// may load, so SmartScreen's warnings stay. The two kept turn off Edge's mini menu on
/// selected text and its PDF viewer's.
const BROWSER_ARGS: &str = "--disable-features=msWebOOUI,msPdfOOUI";

/// Reads the page's own address and its text, together (one document), at most
/// `catch::PAGE_MAX_BYTES` of text. WebView2 hands the result back as JSON.
const READ_PAGE: &str = "(function () { var b = document.body; \
    return [String(location.href), b ? String(b.innerText).slice(0, 65536) : '']; })()";

/// What the web view's handlers tell the window's loop. They run inside WebView2's events
/// and cannot reach the window or the view themselves.
enum Note {
    /// The recipe's redirect, with its code, from one of the store's own pages.
    Caught(Code),
    /// The recipe's redirect, asked for by a page that is not the store's: dropped.
    Elsewhere,
    /// A new window was asked for: this address, to load here by the same rules.
    Open(String),
    /// A page started or finished loading at this address.
    Loaded(PageLoadEvent, String),
    /// The JSON page's address and text, as WebView2 returned them (JSON).
    Page(String),
}

/// Opens the window and runs it until a code is caught or the player closes it; the exit
/// code (`asobia_signin::exit`).
pub fn run(args: &Args) -> i32 {
    let recipe = args.recipe;
    let mut event_loop = EventLoopBuilder::<Note>::with_user_event().build();
    let Ok(window) = WindowBuilder::new()
        .with_title(title(recipe, None))
        .with_inner_size(LogicalSize::new(SIZE.0, SIZE.1))
        .with_min_inner_size(LogicalSize::new(MIN_SIZE.0, MIN_SIZE.1))
        .with_visible(false)
        .build(&event_loop)
    else {
        return exit::UNAVAILABLE;
    };
    center(&window);
    let mut context = WebContext::new(Some(args.data.clone()));
    let proxy = event_loop.create_proxy();
    // Without the WebView2 runtime the view cannot be made: no window (it was never shown),
    // and the daemon offers the browser way.
    let Ok(webview) = web_view(recipe, &mut context, &window, &proxy) else {
        return exit::UNAVAILABLE;
    };
    window.set_visible(true);
    window.set_focus();

    let mut done = false;
    // Whether the store's page was loaded again after a redirect was dropped (once only).
    let mut reloaded = false;
    event_loop.run_return(|event, _, flow| {
        *flow = ControlFlow::Wait;
        if done {
            return;
        }
        let caught = match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                done = true;
                *flow = ControlFlow::ExitWithCode(exit::CLOSED);
                return;
            }
            Event::UserEvent(Note::Caught(code)) => Some(code),
            // A social sign-in may end on its own site and redirect from there: the store's
            // page again, where a player who is signed in gets a redirect from the store.
            Event::UserEvent(Note::Elsewhere) => {
                if !reloaded {
                    reloaded = true;
                    let _ = webview.load_url(recipe.window_url);
                }
                None
            }
            // A new window never gives a code: any frame may ask for one.
            Event::UserEvent(Note::Open(url)) => {
                if navigation_from(recipe, Asker::NewWindow, &url) == Navigation::Load {
                    let _ = webview.load_url(&url);
                }
                None
            }
            Event::UserEvent(Note::Loaded(state, url)) => {
                window.set_title(&title(recipe, host(&url).as_deref()));
                if matches!(state, PageLoadEvent::Finished) && is_page(recipe, &url) {
                    read_page(&webview, proxy.clone());
                }
                None
            }
            Event::UserEvent(Note::Page(result)) => page_code(recipe, &webview, &result),
            _ => None,
        };
        if let Some(code) = caught {
            done = true;
            *flow = ControlFlow::ExitWithCode(print(&code));
        }
    })
}

/// The web view, with every rule of the module docs.
fn web_view(
    recipe: &'static Recipe,
    context: &mut WebContext,
    window: &Window,
    proxy: &EventLoopProxy<Note>,
) -> wry::Result<WebView> {
    let (for_nav, for_new, for_load) = (proxy.clone(), proxy.clone(), proxy.clone());
    // The address of the page the view shows (as its content starts loading), for who asks
    // a navigation. Both handlers run on this thread, one event at a time.
    let shown = Rc::new(RefCell::new(String::new()));
    let shown_by_load = Rc::clone(&shown);
    WebViewBuilder::new_with_web_context(context)
        .with_url(recipe.window_url)
        .with_user_agent(recipe.user_agent)
        .with_additional_browser_args(BROWSER_ARGS)
        .with_devtools(false)
        .with_download_started_handler(|_, _| false)
        .with_permission_handler(|_| PermissionResponse::Deny)
        .with_new_window_req_handler(move |url, _| {
            let _ = for_new.send_event(Note::Open(url));
            NewWindowResponse::Deny
        })
        .with_navigation_handler(move |url| {
            let from = shown.borrow().clone();
            match navigation_from(recipe, Asker::Page(&from), &url) {
                Navigation::Load => true,
                Navigation::Caught(code) => {
                    let _ = for_nav.send_event(Note::Caught(code));
                    false
                }
                Navigation::Elsewhere => {
                    let _ = for_nav.send_event(Note::Elsewhere);
                    false
                }
                Navigation::Refuse => false,
            }
        })
        .with_on_page_load_handler(move |state, url| {
            shown_by_load.replace(url.clone());
            let _ = for_load.send_event(Note::Loaded(state, url));
        })
        .build(window)
}

/// Asks the page for its address and text; the answer comes back as [`Note::Page`].
fn read_page(webview: &WebView, proxy: EventLoopProxy<Note>) {
    let _ = webview.evaluate_script_with_callback(READ_PAGE, move |result| {
        let _ = proxy.send_event(Note::Page(result));
    });
}

/// The code on the JSON page, when the text came from the recipe's page and the view still
/// shows that page.
fn page_code(recipe: &Recipe, webview: &WebView, result: &str) -> Option<Code> {
    let (href, text): (String, String) = serde_json::from_str(result).ok()?;
    let now = webview.url().ok()?;
    if !is_page(recipe, &href) || !is_page(recipe, &now) {
        return None;
    }
    catch_from_page(recipe, &href, &text)
}

/// Writes the code's line on standard output; the exit code.
fn print(code: &Code) -> i32 {
    let mut out = std::io::stdout().lock();
    match writeln!(out, "{}", code_line(code)).and_then(|()| out.flush()) {
        Ok(()) => exit::CAUGHT,
        Err(_) => exit::FAILED,
    }
}

/// "Asobia · <store>", and " · <host>" once a page shows.
fn title(recipe: &Recipe, host: Option<&str>) -> String {
    match host {
        Some(host) => format!("Asobia \u{b7} {} \u{b7} {host}", recipe.store),
        None => format!("Asobia \u{b7} {}", recipe.store),
    }
}

/// The host of an address, if it has one.
fn host(url: &str) -> Option<String> {
    url::Url::parse(url).ok()?.host_str().map(str::to_owned)
}

/// Puts the window in the middle of its screen (the primary one when it has none yet).
fn center(window: &Window) {
    let Some(monitor) = window
        .current_monitor()
        .or_else(|| window.primary_monitor())
    else {
        return;
    };
    let (screen, at, size) = (monitor.size(), monitor.position(), window.outer_size());
    let x = at.x + (i64::from(screen.width) - i64::from(size.width)).max(0) as i32 / 2;
    let y = at.y + (i64::from(screen.height) - i64::from(size.height)).max(0) as i32 / 2;
    window.set_outer_position(PhysicalPosition::new(x, y));
}
