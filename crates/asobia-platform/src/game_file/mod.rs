//! A file the user hands the window as a game (dropped on it, or picked
//! with the + button): what it is, and what Asobia can say about it before
//! it is added.
//!
//! ```text
//! path ──> .exe ────────────────────────────> Program (title, icon)
//!      ──> .lnk  ── target (lnk.rs) ──> .exe ─> Program (+ its arguments)
//!                                  ──> steam.exe -applaunch <id> ─> SteamGame
//!      ──> .url  ── steam://rungameid/<id> ──> SteamGame
//!      ──> anything else ──> Refusal
//! ```
//!
//! | Module | What it reads |
//! |---|---|
//! | `lnk` | a shell link (`.lnk`, MS-SHLLINK): target, arguments, working folder |
//! | `url_file` | an Internet shortcut (`.url`): its `URL=` line |
//! | `pe` | a program's resources: version strings and icons |
//! | `icon` | an icon picture as PNG, and its main colour |
//! | `args` | a Windows command line split into arguments |
//!
//! Every file here is untrusted: the user may drop anything, and a
//! shortcut or a program from the internet may be built to break a
//! reader. Every read is bounded ([`MAX_SHORTCUT_BYTES`],
//! [`pe::MAX_RESOURCE_BYTES`]), every offset is checked, and a part that
//! does not parse is left out (no title from the version, no icon) rather
//! than guessed at. Paths go through [`LocalHost`]'s rules: local drives
//! only, no link or junction on the way, so nothing here makes Windows
//! reach a network share. A shortcut's working folder is kept only when it
//! is such a folder, and no path may name an alternate data stream.
//!
//! Nothing is started or opened besides reading: a program is never run,
//! a link never followed.

mod args;
mod icon;
mod lnk;
mod pe;
mod url_file;

#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
#[cfg(test)]
mod tests;

use std::path::Path;

use asobia_api::{EntryKind, HostApi, HostError, HostOs, HostPath};

use crate::LocalHost;

pub use args::split_command_line;
pub use icon::IconImage;

/// The most bytes of a `.lnk` or `.url` file that are read (real ones are a
/// few kilobytes).
pub const MAX_SHORTCUT_BYTES: u64 = 1024 * 1024;

/// What a file turned out to be.
#[derive(Debug, Clone, PartialEq)]
pub enum GameFile {
    /// A program to add as a game.
    Program(Program),
    /// A Steam game (a `.url` with `steam://rungameid/<id>`, or a shortcut
    /// to Steam that starts one): Steam's games come from Steam.
    SteamGame { appid: u32 },
}

/// A program, with what was found out about it.
#[derive(Debug, Clone, PartialEq)]
pub struct Program {
    /// The program, absolute (the shortcut's target for a shortcut).
    pub exe: String,
    /// The shortcut's arguments; none for a program given itself.
    pub args: Vec<String>,
    /// The shortcut's working folder, when it names one.
    pub working_dir: Option<String>,
    /// It came from a shortcut.
    pub from_shortcut: bool,
    /// A title to suggest: the program's product name or description, else
    /// its folder's name, else its own name. Never empty.
    pub title: String,
    /// The program's icon, when it has one that reads.
    pub icon: Option<IconImage>,
}

/// Why a file is not something Asobia can add. Never holds a path.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    /// Not a program, a shortcut or a Steam link: `ext` is the file's
    /// extension when it is a short plain one (`zip`, `bat`), lower case.
    #[error("not a program, a shortcut or a Steam link")]
    Unsupported { ext: Option<String> },
    /// The file (or the shortcut's target) is not there.
    #[error("the file is not there")]
    NotFound,
    /// A shortcut that does not say where it leads in a way Asobia reads
    /// (an installer's "advertised" shortcut, a damaged file).
    #[error("the shortcut does not say where it leads")]
    BrokenShortcut,
    /// It says `.exe`, but it is not a Windows program.
    #[error("not a Windows program")]
    NotAProgram,
    /// A `.url` that is not a Steam game: a web page, another launcher.
    #[error("a link that is not a Steam game")]
    OtherLink,
    /// On a network share, behind a link or a junction, a device: Asobia
    /// only takes files on this computer's own drives.
    #[error("not a file on this computer's own drives")]
    NotLocal,
    /// It could not be read (no permission, a disk error).
    #[error("the file could not be read")]
    Unreadable,
}

impl Refusal {
    /// The machine key of the protocol (`docs/spec/ipc.md`).
    pub fn key(&self) -> &'static str {
        match self {
            Self::Unsupported { .. } => "add.unsupported_file",
            Self::NotFound => "add.not_found",
            Self::BrokenShortcut => "add.broken_shortcut",
            Self::NotAProgram => "add.not_a_program",
            Self::OtherLink => "add.other_link",
            Self::NotLocal => "add.not_local",
            Self::Unreadable => "add.unreadable",
        }
    }
}

fn refusal(error: HostError) -> Refusal {
    match error {
        HostError::NotFound => Refusal::NotFound,
        HostError::InvalidPath => Refusal::NotLocal,
        _ => Refusal::Unreadable,
    }
}

/// Looks at a file the user handed over. Reads it (and a shortcut's
/// target) within the limits above; starts nothing.
pub fn inspect(path: &str) -> Result<GameFile, Refusal> {
    inspect_with(&LocalHost::new(), path)
}

fn inspect_with(host: &LocalHost, path: &str) -> Result<GameFile, Refusal> {
    let given = HostPath::new(path);
    if !plain_local(host, path) {
        return Err(Refusal::NotLocal);
    }
    match extension(path).as_deref() {
        Some("exe") => program(host, path, Vec::new(), None, false).map(GameFile::Program),
        Some("lnk") => {
            let bytes = host
                .read_file(&given, MAX_SHORTCUT_BYTES)
                .map_err(refusal)?;
            let link = lnk::parse(&bytes).ok_or(Refusal::BrokenShortcut)?;
            let folder = Path::new(path).parent().and_then(Path::to_str);
            let target = link.target(folder).ok_or(Refusal::BrokenShortcut)?;
            let args = split_command_line(link.arguments.as_deref().unwrap_or(""));
            if let Some(appid) = steam_launch(&target, &args) {
                return Ok(GameFile::SteamGame { appid });
            }
            match extension(&target).as_deref() {
                Some("exe") => {}
                // A shortcut to a shortcut, a script, a document: not a program.
                ext => {
                    return Err(Refusal::Unsupported {
                        ext: ext.map(str::to_owned),
                    });
                }
            }
            // A folder elsewhere (a share, a mapped network drive, a link)
            // is left out: the game then starts in its own folder.
            let working_dir = link
                .working_dir
                .as_deref()
                .map(lnk::expand_variables)
                .filter(|d| local_folder(host, d));
            program(host, &target, args, working_dir, true).map(GameFile::Program)
        }
        Some("url") => {
            let bytes = host
                .read_file(&given, MAX_SHORTCUT_BYTES)
                .map_err(refusal)?;
            match url_file::steam_app(&bytes) {
                Some(appid) => Ok(GameFile::SteamGame { appid }),
                None => Err(Refusal::OtherLink),
            }
        }
        ext => {
            // A folder dropped on the window says "not a game" too.
            Err(Refusal::Unsupported {
                ext: ext.map(str::to_owned),
            })
        }
    }
}

/// The program at `exe`, if it is one: its title and icon.
fn program(
    host: &LocalHost,
    exe: &str,
    args: Vec<String>,
    working_dir: Option<String>,
    from_shortcut: bool,
) -> Result<Program, Refusal> {
    let path = HostPath::new(exe);
    if !plain_local(host, exe) {
        return Err(Refusal::NotLocal);
    }
    match host.stat(&path).map_err(refusal)?.kind {
        EntryKind::File => {}
        _ => return Err(Refusal::NotAProgram),
    }
    let mut file = host.open_file(&path).map_err(refusal)?;
    let resources = pe::read(&mut file).ok_or(Refusal::NotAProgram)?;
    let title = suggest_title(
        exe,
        resources.product_name.as_deref(),
        resources.file_description.as_deref(),
    );
    let icon = resources.icon.and_then(|entry| icon::image(&entry));
    Ok(Program {
        exe: exe.to_owned(),
        args,
        working_dir,
        from_shortcut,
        title,
        icon,
    })
}

/// A local absolute path that names a file itself: on Windows no colon
/// past the drive's, which would name an alternate data stream of a file
/// (`notes.txt:game.exe`), a program hidden inside another file.
fn plain_local(host: &LocalHost, path: &str) -> bool {
    plain_local_on(host.os(), path)
}

fn plain_local_on(os: HostOs, path: &str) -> bool {
    HostPath::new(path).is_local_absolute(os)
        && (os != HostOs::Windows || !path.get(2..).is_some_and(|rest| rest.contains(':')))
}

/// The policy of `add.not_local` for any caller (a game's folder too): a path on this
/// computer's own drives, absolute, without `..`, never a network share (`\server\share`),
/// a device or verbatim path (`\?\`, `\.\`), and on Windows no colon past the drive's.
/// A pure check of the text: nothing is touched on disk or the network.
pub fn is_plain_local_path(path: &str) -> bool {
    plain_local_on(crate::host_os(), path)
}

/// A shortcut's working folder Asobia may start a game in: a folder that is
/// there, on a local drive, with no link or junction on the way.
fn local_folder(host: &LocalHost, dir: &str) -> bool {
    plain_local(host, dir)
        && host
            .stat(&HostPath::new(dir))
            .is_ok_and(|stat| stat.kind == EntryKind::Dir)
}

/// The extension of a path's last part, lower case, when it is a short
/// plain one (letters and digits, at most 8): `exe`, `lnk`, `zip`.
fn extension(path: &str) -> Option<String> {
    let name = path.rsplit(['/', '\\']).next()?;
    let (stem, ext) = name.rsplit_once('.')?;
    let plain = !stem.is_empty()
        && !ext.is_empty()
        && ext.len() <= 8
        && ext.bytes().all(|b| b.is_ascii_alphanumeric());
    plain.then(|| ext.to_ascii_lowercase())
}

/// A shortcut to Steam that starts a game: `steam.exe -applaunch <id>` or
/// `steam.exe steam://rungameid/<id>`.
fn steam_launch(target: &str, args: &[String]) -> Option<u32> {
    let name = target.rsplit(['/', '\\']).next()?;
    if !name.eq_ignore_ascii_case("steam.exe") {
        return None;
    }
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg.eq_ignore_ascii_case("-applaunch") {
            return args.next().and_then(|id| url_file::strict_appid(id));
        }
        if let Some(id) = url_file::steam_link_appid(arg) {
            return Some(id);
        }
    }
    None
}

/// Text in the system's ANSI code page (old shortcuts store paths so).
#[cfg(windows)]
mod ansi {
    use windows_sys::Win32::Globalization::{CP_ACP, MB_ERR_INVALID_CHARS, MultiByteToWideChar};

    pub(super) fn decode(bytes: &[u8]) -> Option<String> {
        let len = i32::try_from(bytes.len()).ok()?;
        if len == 0 {
            return Some(String::new());
        }
        // SAFETY: `bytes` is valid for `len` bytes; a null output asks for
        // the length only.
        let need = unsafe {
            MultiByteToWideChar(
                CP_ACP,
                MB_ERR_INVALID_CHARS,
                bytes.as_ptr(),
                len,
                std::ptr::null_mut(),
                0,
            )
        };
        let mut wide = vec![0u16; usize::try_from(need).ok().filter(|&n| n > 0)?];
        // SAFETY: `wide` has room for the `need` units asked for above.
        let got = unsafe {
            MultiByteToWideChar(
                CP_ACP,
                MB_ERR_INVALID_CHARS,
                bytes.as_ptr(),
                len,
                wide.as_mut_ptr(),
                need,
            )
        };
        wide.truncate(usize::try_from(got).ok()?);
        String::from_utf16(&wide).ok()
    }
}

/// Elsewhere there is no system code page to ask: only ASCII is read.
#[cfg(not(windows))]
mod ansi {
    pub(super) fn decode(_bytes: &[u8]) -> Option<String> {
        None
    }
}

/// The longest title suggested; longer ones are cut at a word.
pub const MAX_TITLE_CHARS: usize = 100;

/// Names a program's version info gives that are not the game's: engines,
/// launchers and wrappers.
const GENERIC_NAMES: &[&str] = &[
    "app",
    "application",
    "binaries",
    "bootstrappackagedgame",
    "client",
    "electron",
    "game",
    "game launcher",
    "godot engine",
    "launcher",
    "main",
    "microsoft windows operating system",
    "nw.js",
    "setup",
    "ue4game",
    "ue5game",
    "unity player",
    "unityplayer",
    "unreal engine",
    "unrealgame",
    "win32",
    "win64",
];

/// Words that mark a helper's name, not the game's: the anti-cheat's
/// bootstrapper a game ships as its start program ("Easy Anti-Cheat
/// Bootstrapper (EOS)"), a crash handler, an installer.
const HELPER_WORDS: &[&str] = &[
    "anti-cheat",
    "anticheat",
    "bootstrapper",
    "crash handler",
    "crashhandler",
    "installer",
    "redistributable",
    "uninstall",
];

/// A name of a program's own, not an engine's or a helper's.
fn names_the_game(title: &str) -> bool {
    let lower = title.to_lowercase();
    !title.is_empty()
        && !GENERIC_NAMES.contains(&lower.as_str())
        && !HELPER_WORDS.iter().any(|w| lower.contains(w))
}

/// Folders that do not name a game: the title is looked for one level up.
const GENERIC_FOLDERS: &[&str] = &[
    "app",
    "bin",
    "bin32",
    "bin64",
    "binaries",
    "build",
    "common",
    "game",
    "games",
    "launcher",
    "program files",
    "program files (x86)",
    "release",
    "retail",
    "shipping",
    "steamapps",
    "win32",
    "win64",
    "windows",
    "windowsnoeditor",
    "x64",
    "x86",
];

/// The title to suggest for the program at `exe`: the product name or the
/// description of its version info when they name something of its own
/// (not an engine, a launcher or a helper such as an anti-cheat's),
/// else the first folder up from it with a name of its own, else its own
/// name without `.exe`.
pub fn suggest_title(exe: &str, product: Option<&str>, description: Option<&str>) -> String {
    let named = [product, description]
        .into_iter()
        .flatten()
        .map(clean_title)
        .find(|t| names_the_game(t));
    if let Some(title) = named {
        return title;
    }
    let mut parts: Vec<&str> = exe.split(['/', '\\']).filter(|p| !p.is_empty()).collect();
    let file = parts.pop().unwrap_or("");
    // Up to four folders up; never the drive itself (`C:`).
    for folder in parts.iter().rev().take(4) {
        if folder.ends_with(':') {
            break;
        }
        let title = clean_title(folder);
        if !title.is_empty() && !GENERIC_FOLDERS.contains(&title.to_lowercase().as_str()) {
            return title;
        }
    }
    let stem = file
        .rsplit_once('.')
        .map_or(file, |(stem, _)| stem)
        .replace(['_', '-'], " ");
    let title = clean_title(&stem);
    if title.is_empty() {
        "Game".to_owned()
    } else {
        title
    }
}

/// A title as it is shown: no trademark signs or control characters,
/// single spaces, at most [`MAX_TITLE_CHARS`] (cut at a word).
pub fn clean_title(raw: &str) -> String {
    let plain: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .filter(|c| !matches!(c, '™' | '®' | '©' | '\u{feff}' | '\u{200b}'))
        .collect();
    let joined = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    if joined.chars().count() <= MAX_TITLE_CHARS {
        return joined;
    }
    let cut: String = joined.chars().take(MAX_TITLE_CHARS).collect();
    match cut.rfind(' ') {
        Some(at) if at > MAX_TITLE_CHARS / 2 => cut[..at].to_owned(),
        _ => cut,
    }
}
