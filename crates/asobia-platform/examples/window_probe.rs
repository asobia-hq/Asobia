//! The window's frame as the compositor and the shell see it: the Alt+Tab check (Windows only).
//!
//! ```text
//! cargo run --release -p asobia-platform --example window_probe -- <asobia-ui.exe> [<folder>]
//! ```
//!
//! Starts the window with the fake daemon and `ASOBIA_WINDOW_AWAY=1`: far off-screen, never
//! activated, and cloaked (the compositor keeps drawing it, the screen never shows it, even
//! maximised). Then it changes the window's size and state from outside without activating it
//! and after each step checks:
//!
//! - the sizes: the compositor's bounds of the window (`DWMWA_EXTENDED_FRAME_BOUNDS`) hold the
//!   client area with at most the 1 px border around it (our frame has no title bar), and the
//!   size a thumbnail takes from the window is the size of those bounds;
//! - the picture: a thumbnail of the window registered *before* the step, as the shell keeps
//!   them for Alt+Tab and the taskbar, shows the same picture as one registered after it. On
//!   06.12.2026 the kept one drew the new content squeezed into the box of the old size after a
//!   maximise and after a return from the taskbar at another size (the Alt+Tab bug of
//!   27.11.2026); see `refreshPicture` in `client/cpp/window_frame.cpp`.
//!
//! Exit code 0 when every check passed. With a folder, each step's two thumbnails are saved
//! there as PNG files (`<step>-kept.png`, `<step>-fresh.png`). `ASOBIA_FRAME=system` in the
//! environment checks the system frame instead (its title bar is then allowed above the client
//! area).
//!
//! What it cannot do: a real maximise (`ShowWindow` activates the window, and nothing here may
//! take the focus), so the window is maximised the way the system does it underneath (the
//! `WS_MAXIMIZE` style and the maximised rectangle); nor look at the real Alt+Tab view. The
//! window runs with the flip-model swapchain here (`QT_D3D_NO_FLIP=0`): the legacy one the
//! window asks for by default draws nothing into a cloaked or off-screen window, so its picture
//! could not be seen at all. The kept-picture bug is not the swapchain's: a plain GDI window
//! with the same frame showed it too.

#[cfg(not(windows))]
fn main() {
    eprintln!("window_probe: Windows only");
}

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    probe::main()
}

#[cfg(windows)]
mod probe {
    use std::path::{Path, PathBuf};
    use std::process::{Command, ExitCode};
    use std::thread;
    use std::time::{Duration, Instant};

    use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, RECT, SIZE};
    use windows_sys::Win32::Graphics::Dwm::{
        DWM_THUMBNAIL_PROPERTIES, DWM_TNP_RECTDESTINATION, DWM_TNP_VISIBLE, DWMWA_CLOAKED,
        DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute, DwmQueryThumbnailSourceSize,
        DwmRegisterThumbnail, DwmUnregisterThumbnail, DwmUpdateThumbnailProperties,
    };
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, ClientToScreen, CreateCompatibleBitmap,
        CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits,
        GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromWindow, ReleaseDC,
        SelectObject,
    };
    use windows_sys::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
    use windows_sys::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, GetSystemMetricsForDpi,
        SetProcessDpiAwarenessContext,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EnumWindows, GWL_STYLE,
        GetClientRect, GetWindowLongW, GetWindowPlacement, GetWindowRect, GetWindowThreadProcessId,
        IsIconic, IsWindowVisible, MSG, PM_REMOVE, PeekMessageW, RegisterClassW, SM_CXPADDEDBORDER,
        SM_CXSIZEFRAME, SW_SHOWMINNOACTIVE, SW_SHOWNOACTIVATE, SWP_FRAMECHANGED, SWP_NOACTIVATE,
        SWP_NOMOVE, SWP_NOZORDER, SetWindowLongW, SetWindowPlacement, SetWindowPos, ShowWindow,
        TranslateMessage, WINDOWPLACEMENT, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
        WS_MAXIMIZE, WS_POPUP,
    };

    /// PrintWindow's flag for what the compositor shows (Direct3D content included).
    const PW_RENDERFULLCONTENT: PRINT_WINDOW_FLAGS = 2;
    /// The host draws thumbnails into a box this large, as Alt+Tab does into its tiles.
    const BOX: i32 = 800;
    /// How long a step is given to come to rest (the window's springs included).
    const SETTLE: Duration = Duration::from_millis(1500);
    /// Mean difference per colour channel (0 to 255) above which the kept picture is not the
    /// fresh one. Measured: 0.0 when right, 15 to 75 when squeezed.
    const PICTURE_TOLERANCE: f64 = 2.0;
    /// The compositor's bounds may stand this far outside the client area on any side (the
    /// 1 px border Windows 11 draws), never more; never inside it.
    const BORDER_TOLERANCE: i32 = 2;

    #[derive(Clone, Copy)]
    enum Step {
        /// A new size, as a program or a snap sets it.
        Size(i32, i32),
        /// To the taskbar.
        Minimize,
        /// The size it will come back at, set while it is on the taskbar.
        NormalSize(i32, i32),
        /// Back from the taskbar.
        Restore,
        /// Maximised on the main screen, the way the system does it underneath.
        Maximize,
        /// Back from maximised, to this size, off-screen again.
        Unmaximize(i32, i32),
    }

    const STEPS: &[(&str, Step)] = &[
        ("smaller", Step::Size(1100, 700)),
        ("minimised", Step::Minimize),
        ("sized-on-taskbar", Step::NormalSize(1400, 1000)),
        ("restored", Step::Restore),
        ("maximised", Step::Maximize),
        ("unmaximised", Step::Unmaximize(1500, 850)),
        ("wider", Step::Size(1900, 800)),
    ];

    pub fn main() -> ExitCode {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let Some(exe) = args.first() else {
            eprintln!("usage: window_probe <asobia-ui.exe> [<folder for the pictures>]");
            return ExitCode::FAILURE;
        };
        let folder = args.get(1).map(PathBuf::from);
        if let Some(folder) = &folder
            && let Err(e) = std::fs::create_dir_all(folder)
        {
            eprintln!("cannot make the folder for the pictures: {e}");
            return ExitCode::FAILURE;
        }
        // SAFETY: a plain process-wide call before any window of this process exists.
        unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let mut child = match Command::new(exe)
            .env("ASOBIA_WINDOW_AWAY", "1")
            .env("ASOBIA_DAEMON", "fake")
            .env("QT_D3D_NO_FLIP", "0")
            .spawn()
        {
            Ok(child) => child,
            Err(e) => {
                eprintln!("cannot start the window: {e}");
                return ExitCode::FAILURE;
            }
        };
        let passed = run(child.id(), folder.as_deref());
        let _ = child.kill();
        let _ = child.wait();
        if passed {
            println!("window probe: passed");
            ExitCode::SUCCESS
        } else {
            println!("window probe: FAILED");
            ExitCode::FAILURE
        }
    }

    fn run(pid: u32, folder: Option<&Path>) -> bool {
        let Some(window) = wait_for_window(pid, Duration::from_secs(30)) else {
            eprintln!("the window did not show up");
            return false;
        };
        let host = host_window();
        pump(Duration::from_secs(4)); // the window's first frames and the fake library
        let system_frame = std::env::var("ASOBIA_FRAME").as_deref() == Ok("system");
        let mut passed = check_sizes(host, window, "start", system_frame);
        for (name, step) in STEPS {
            // Every step may bring the window onto a screen (a restore, a maximise): only a
            // cloaked window is ever touched, so nothing shows on the screen.
            if !is_cloaked(window) {
                eprintln!("the window is not cloaked: stopping before {name}");
                passed = false;
                break;
            }
            let kept = Thumbnail::register(host, window);
            kept.show();
            pump(Duration::from_millis(300));
            act(window, *step);
            pump(SETTLE);
            // SAFETY: a plain query of a window handle.
            if unsafe { IsIconic(window) } != 0 {
                println!("{name}: on the taskbar (nothing to compare)");
                continue;
            }
            // The picture first: a thumbnail registered anew (as the size check does) brings
            // the kept ones back in shape too, and would hide the bug.
            passed &= check_picture(host, window, kept, name, folder);
            passed &= check_sizes(host, window, name, system_frame);
        }
        // SAFETY: our own window, made by host_window.
        unsafe { DestroyWindow(host) };
        passed
    }

    /// The compositor's bounds against the client area, and the thumbnail's source size.
    fn check_sizes(host: HWND, window: HWND, name: &str, system_frame: bool) -> bool {
        let client = client_on_screen(window);
        let bounds = extended_bounds(window);
        let source = Thumbnail::register(host, window).source();
        let gaps = [
            client.left - bounds.left,
            client.top - bounds.top,
            bounds.right - client.right,
            bounds.bottom - client.bottom,
        ];
        const TOP: usize = 1;
        let within = gaps.iter().enumerate().all(|(side, gap)| {
            (0..=BORDER_TOLERANCE).contains(gap) || (side == TOP && system_frame && *gap > 0)
        });
        let same_source =
            source.cx == bounds.right - bounds.left && source.cy == bounds.bottom - bounds.top;
        let ok = within && same_source;
        println!(
            "{name}: client {}, compositor {}, thumbnail source {}x{}, maximised {}: {}",
            rect_text(&client),
            rect_text(&bounds),
            source.cx,
            source.cy,
            is_maximized(window),
            if ok {
                "ok"
            } else {
                "FAIL (the sizes disagree)"
            }
        );
        ok
    }

    /// The kept thumbnail against a fresh one, both in a box of the window's present shape.
    fn check_picture(
        host: HWND,
        window: HWND,
        kept: Thumbnail,
        name: &str,
        folder: Option<&Path>,
    ) -> bool {
        kept.show();
        pump(Duration::from_millis(300));
        let old = capture(host);
        drop(kept);
        let fresh = Thumbnail::register(host, window);
        fresh.show();
        pump(Duration::from_millis(300));
        let new = capture(host);
        drop(fresh);
        if let Some(folder) = folder {
            save_png(&old, &folder.join(format!("{name}-kept.png")));
            save_png(&new, &folder.join(format!("{name}-fresh.png")));
        }
        let difference = mean_difference(&old, &new);
        let ok = difference <= PICTURE_TOLERANCE;
        println!(
            "{name}: the kept picture differs from a fresh one by {difference:.1}: {}",
            if ok {
                "ok"
            } else {
                "FAIL (the kept picture is out of shape)"
            }
        );
        ok
    }

    fn act(window: HWND, step: Step) {
        let none = std::ptr::null_mut();
        // SAFETY: plain calls on the window's handle and on local structs; none of them
        // activates the window.
        unsafe {
            match step {
                Step::Size(w, h) => {
                    SetWindowPos(
                        window,
                        none,
                        0,
                        0,
                        w,
                        h,
                        SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
                Step::Minimize => {
                    ShowWindow(window, SW_SHOWMINNOACTIVE);
                }
                Step::NormalSize(w, h) => {
                    let mut place: WINDOWPLACEMENT = std::mem::zeroed();
                    place.length = size_of::<WINDOWPLACEMENT>() as u32;
                    GetWindowPlacement(window, &mut place);
                    place.rcNormalPosition.right = place.rcNormalPosition.left + w;
                    place.rcNormalPosition.bottom = place.rcNormalPosition.top + h;
                    place.showCmd = SW_SHOWMINNOACTIVE as u32;
                    SetWindowPlacement(window, &place);
                }
                Step::Restore => {
                    ShowWindow(window, SW_SHOWNOACTIVATE);
                }
                Step::Maximize => {
                    let mut monitor: MONITORINFO = std::mem::zeroed();
                    monitor.cbSize = size_of::<MONITORINFO>() as u32;
                    GetMonitorInfoW(
                        MonitorFromWindow(window, MONITOR_DEFAULTTOPRIMARY),
                        &mut monitor,
                    );
                    // A maximised window hangs over the work area by its resize border.
                    let dpi = GetDpiForWindow(window);
                    let border = GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi)
                        + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
                    let work = monitor.rcWork;
                    let style = GetWindowLongW(window, GWL_STYLE) as u32;
                    SetWindowLongW(window, GWL_STYLE, (style | WS_MAXIMIZE) as i32);
                    SetWindowPos(
                        window,
                        none,
                        work.left - border,
                        work.top - border,
                        work.right - work.left + 2 * border,
                        work.bottom - work.top + 2 * border,
                        SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                    );
                }
                Step::Unmaximize(w, h) => {
                    let style = GetWindowLongW(window, GWL_STYLE) as u32;
                    SetWindowLongW(window, GWL_STYLE, (style & !WS_MAXIMIZE) as i32);
                    SetWindowPos(
                        window,
                        none,
                        -30008,
                        60,
                        w,
                        h,
                        SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                    );
                }
            }
        }
    }

    /// A DWM thumbnail of the window drawn into the host, unregistered when dropped.
    struct Thumbnail(isize);

    impl Thumbnail {
        fn register(host: HWND, window: HWND) -> Self {
            let mut id = 0isize;
            // SAFETY: two window handles; a failure leaves id 0, which every call below
            // refuses harmlessly.
            unsafe { DwmRegisterThumbnail(host, window, &mut id) };
            Self(id)
        }

        fn source(&self) -> SIZE {
            let mut size = SIZE { cx: 0, cy: 0 };
            // SAFETY: a thumbnail id from DwmRegisterThumbnail.
            unsafe { DwmQueryThumbnailSourceSize(self.0, &mut size) };
            size
        }

        /// Shown in a box of the window's present shape, as large as fits in BOX x BOX (what
        /// a shell does when it lays out its tile).
        fn show(&self) {
            let source = self.source();
            let (w, h) = (f64::from(source.cx.max(1)), f64::from(source.cy.max(1)));
            let scale = (f64::from(BOX) / w).min(f64::from(BOX) / h);
            let props = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_VISIBLE | DWM_TNP_RECTDESTINATION,
                rcDestination: RECT {
                    left: 0,
                    top: 0,
                    right: (w * scale) as i32,
                    bottom: (h * scale) as i32,
                },
                fVisible: 1,
                // SAFETY: a plain C struct; zero is a valid value of every other field.
                ..unsafe { std::mem::zeroed() }
            };
            // SAFETY: a thumbnail id and a filled struct.
            unsafe { DwmUpdateThumbnailProperties(self.0, &props) };
        }
    }

    impl Drop for Thumbnail {
        fn drop(&mut self) {
            // SAFETY: a thumbnail id from DwmRegisterThumbnail (0 is refused harmlessly).
            unsafe { DwmUnregisterThumbnail(self.0) };
        }
    }

    unsafe extern "system" fn host_proc(hwnd: HWND, message: u32, w: usize, l: isize) -> isize {
        // SAFETY: the system's default handling of our own window's messages.
        unsafe { DefWindowProcW(hwnd, message, w, l) }
    }

    /// A window far off-screen that shows the thumbnails: never activated, no taskbar button.
    fn host_window() -> HWND {
        let class: Vec<u16> = "AsobiaWindowProbeHost"
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let none = std::ptr::null_mut();
        // SAFETY: a window class and a window of this process, the class name alive for the
        // calls.
        unsafe {
            let wc = WNDCLASSW {
                lpfnWndProc: Some(host_proc),
                lpszClassName: class.as_ptr(),
                ..std::mem::zeroed()
            };
            RegisterClassW(&wc);
            let host = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class.as_ptr(),
                class.as_ptr(),
                WS_POPUP,
                -32000,
                200,
                BOX,
                BOX,
                none,
                none,
                none,
                std::ptr::null(),
            );
            // The first ShowWindow of a process may take the state its launcher asked for
            // (hidden); the second one is ours.
            ShowWindow(host, SW_SHOWNOACTIVATE);
            ShowWindow(host, SW_SHOWNOACTIVATE);
            host
        }
    }

    fn pump(time: Duration) {
        let end = Instant::now() + time;
        while Instant::now() < end {
            // SAFETY: the usual message loop of this thread's windows.
            unsafe {
                let mut msg: MSG = std::mem::zeroed();
                while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    struct Search {
        pid: u32,
        found: HWND,
    }

    unsafe extern "system" fn each_window(hwnd: HWND, search: LPARAM) -> i32 {
        // SAFETY: EnumWindows hands back the pointer wait_for_window gave it.
        let search = unsafe { &mut *(search as *mut Search) };
        let mut pid = 0;
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        // SAFETY: plain queries of a window handle.
        let visible = unsafe {
            GetWindowThreadProcessId(hwnd, &mut pid);
            GetWindowRect(hwnd, &mut rect);
            IsWindowVisible(hwnd) != 0
        };
        // The window, not one of Qt's small helper windows.
        if pid == search.pid && visible && rect.right - rect.left > 500 {
            search.found = hwnd;
            return 0;
        }
        1
    }

    fn wait_for_window(pid: u32, limit: Duration) -> Option<HWND> {
        let end = Instant::now() + limit;
        while Instant::now() < end {
            let mut search = Search {
                pid,
                found: std::ptr::null_mut(),
            };
            // SAFETY: the callback reads the Search only while EnumWindows runs.
            unsafe { EnumWindows(Some(each_window), &mut search as *mut Search as LPARAM) };
            if !search.found.is_null() {
                return Some(search.found);
            }
            thread::sleep(Duration::from_millis(100));
        }
        None
    }

    fn is_cloaked(window: HWND) -> bool {
        let mut cloaked = 0u32;
        // SAFETY: a DWORD attribute into a DWORD.
        unsafe {
            DwmGetWindowAttribute(window, DWMWA_CLOAKED as u32, (&raw mut cloaked).cast(), 4);
        }
        cloaked != 0
    }

    fn is_maximized(window: HWND) -> bool {
        // SAFETY: a plain query of the window's style.
        let style = unsafe { GetWindowLongW(window, GWL_STYLE) } as u32;
        style & WS_MAXIMIZE != 0
    }

    fn client_on_screen(window: HWND) -> RECT {
        let mut client = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        let mut origin = POINT { x: 0, y: 0 };
        // SAFETY: plain queries of a window handle.
        unsafe {
            GetClientRect(window, &mut client);
            ClientToScreen(window, &mut origin);
        }
        RECT {
            left: origin.x,
            top: origin.y,
            right: origin.x + client.right,
            bottom: origin.y + client.bottom,
        }
    }

    fn extended_bounds(window: HWND) -> RECT {
        let mut bounds = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        // SAFETY: a RECT attribute into a RECT.
        unsafe {
            DwmGetWindowAttribute(
                window,
                DWMWA_EXTENDED_FRAME_BOUNDS as u32,
                (&raw mut bounds).cast(),
                size_of::<RECT>() as u32,
            );
        }
        bounds
    }

    fn rect_text(r: &RECT) -> String {
        format!(
            "{},{} {}x{}",
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top
        )
    }

    /// What the compositor shows of the host (its thumbnail included), BOX x BOX, as RGBA.
    fn capture(host: HWND) -> Vec<u8> {
        let mut pixels = vec![0u8; (BOX * BOX * 4) as usize];
        // SAFETY: a memory bitmap of BOX x BOX made, drawn into, read and freed here; the
        // buffer holds BOX rows of BOX 32-bit pixels.
        unsafe {
            let screen = GetDC(std::ptr::null_mut());
            let dc = CreateCompatibleDC(screen);
            let bitmap = CreateCompatibleBitmap(screen, BOX, BOX);
            let old = SelectObject(dc, bitmap);
            PrintWindow(host, dc, PW_RENDERFULLCONTENT);
            SelectObject(dc, old);
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: BOX,
                biHeight: -BOX, // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..std::mem::zeroed()
            };
            GetDIBits(
                dc,
                bitmap,
                0,
                BOX as u32,
                pixels.as_mut_ptr().cast(),
                &mut info,
                DIB_RGB_COLORS,
            );
            DeleteObject(bitmap);
            DeleteDC(dc);
            ReleaseDC(std::ptr::null_mut(), screen);
        }
        for pixel in pixels.chunks_mut(4) {
            pixel.swap(0, 2); // BGRA to RGBA
            pixel[3] = 255;
        }
        pixels
    }

    fn mean_difference(a: &[u8], b: &[u8]) -> f64 {
        let (mut sum, mut count) = (0u64, 0u64);
        for (pa, pb) in a.chunks(4).zip(b.chunks(4)) {
            for channel in 0..3 {
                sum += u64::from(pa[channel].abs_diff(pb[channel]));
                count += 1;
            }
        }
        if count == 0 {
            0.0
        } else {
            sum as f64 / count as f64
        }
    }

    fn save_png(pixels: &[u8], path: &Path) {
        let Ok(file) = std::fs::File::create(path) else {
            eprintln!("cannot write {}", path.display());
            return;
        };
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), BOX as u32, BOX as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        if let Ok(mut writer) = encoder.write_header() {
            let _ = writer.write_image_data(pixels);
        }
    }
}
