//! Tests of `game_file` on files the tests build themselves: programs with
//! version info and icons (a minimal PE32+ with a resource section),
//! shortcuts (`.lnk` as MS-SHLLINK lays them out), Steam links, and
//! damaged copies of each.

use std::fs;
use std::path::Path;

use super::test_support::*;
use super::*;

fn write(dir: &Path, rel: &str, bytes: &[u8]) -> String {
    let path = dir.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, bytes).unwrap();
    path.to_str().unwrap().to_owned()
}

fn program_of(found: Result<GameFile, Refusal>) -> Program {
    match found {
        Ok(GameFile::Program(p)) => p,
        other => panic!("not a program: {other:?}"),
    }
}

// ---------------------------------------------------------------- programs

#[test]
fn a_program_gives_its_product_name_and_its_largest_icon() {
    let dir = tempfile::tempdir().unwrap();
    let exe = write(
        dir.path(),
        "Games/Ember/ember.exe",
        &red_game(Some("Ember™ Saga"), Some("Ember")),
    );
    let p = program_of(inspect(&exe));
    assert_eq!(p.title, "Ember Saga");
    assert_eq!(p.exe, exe);
    assert!(!p.from_shortcut && p.args.is_empty());
    let icon = p.icon.expect("an icon");
    assert_eq!((icon.width, icon.height), (48, 48));
    let [r, g, b] = icon.accent.expect("a colour");
    assert!(r > 180 && g < 60 && b < 60, "{:?}", icon.accent);
    // The PNG made here reads back with the same pixels.
    let (w, h, rgba) = icon::decode(&icon.png).unwrap();
    assert_eq!((w, h), (48, 48));
    assert_eq!(rgba[3], 0, "the border is transparent");
    assert_eq!(&rgba[(48 + 1) * 4..(48 + 1) * 4 + 4], &[200, 30, 40, 255]);
}

#[test]
fn without_a_name_of_its_own_the_title_is_the_games_folder() {
    let dir = tempfile::tempdir().unwrap();
    let unity = write(
        dir.path(),
        "Hollow Bell/Binaries/Win64/HollowBell-Win64-Shipping.exe",
        &red_game(Some("UnrealGame"), Some("BootstrapPackagedGame")),
    );
    assert_eq!(program_of(inspect(&unity)).title, "Hollow Bell");
    let plain = write(dir.path(), "Paper Comet/comet.exe", &program_bytes(&[]));
    let p = program_of(inspect(&plain));
    assert_eq!(p.title, "Paper Comet");
    assert_eq!(p.icon, None);
    assert_eq!(
        suggest_title(r"C:\bin\my_game-2.exe", None, Some("  ")),
        "my game 2"
    );
    assert_eq!(suggest_title(r"C:\x64\Game.exe", None, None), "Game");
    // A game whose start program is its anti-cheat's bootstrapper.
    assert_eq!(
        suggest_title(
            r"D:\Games\Goose Hunt\Launcher.exe",
            Some("Easy Anti-Cheat Bootstrapper (EOS)"),
            None
        ),
        "Goose Hunt"
    );
    let long = suggest_title("/g/x.exe", Some(&"word ".repeat(60)), None);
    assert!(
        long.chars().count() <= MAX_TITLE_CHARS && !long.ends_with(' '),
        "{long}"
    );
}

#[test]
fn a_palettized_icon_and_a_png_one_decode() {
    let checker = dib8(8, [255, 0, 0], [0, 0, 255]);
    let (w, h, rgba) = icon::decode(&checker).unwrap();
    assert_eq!((w, h), (8, 8));
    // Rows are stored bottom up: the top row is the last one written.
    assert_eq!(&rgba[0..4], &[0, 0, 255, 0], "top row masked out");
    assert_eq!(&rgba[8 * 4..8 * 4 + 4], &[255, 0, 0, 255]);
    // A PNG picture in a group, as 256 px icons are stored.
    let pixels: Vec<u8> = (0..64 * 64).flat_map(|_| [20u8, 160, 60, 255]).collect();
    let png = icon::encode_png(64, 64, &pixels).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let exe = write(
        dir.path(),
        "Moss/moss.exe",
        &program_bytes(&[(14, 7, group(&[(9, 64, 32, png.len())])), (3, 9, png)]),
    );
    let icon = program_of(inspect(&exe)).icon.unwrap();
    assert_eq!((icon.width, icon.height), (64, 64));
    assert_eq!(icon.accent, Some([20, 160, 60]));
}

#[test]
fn files_that_are_not_programs_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let text = write(dir.path(), "fake.exe", b"MZ but nothing else");
    assert_eq!(inspect(&text), Err(Refusal::NotAProgram));
    let zip = write(dir.path(), "game.zip", b"PK");
    assert_eq!(
        inspect(&zip),
        Err(Refusal::Unsupported {
            ext: Some("zip".into())
        })
    );
    let folder = dir.path().join("Folder.exe");
    fs::create_dir_all(&folder).unwrap();
    assert_eq!(inspect(folder.to_str().unwrap()), Err(Refusal::NotAProgram));
    let gone = dir.path().join("gone.exe");
    assert_eq!(inspect(gone.to_str().unwrap()), Err(Refusal::NotFound));
    assert_eq!(inspect("relative/game.exe"), Err(Refusal::NotLocal));
    assert_eq!(inspect(""), Err(Refusal::NotLocal));
    let noext = write(dir.path(), "README", b"x");
    assert_eq!(inspect(&noext), Err(Refusal::Unsupported { ext: None }));
}

#[cfg(windows)]
#[test]
fn network_shares_are_never_read() {
    for path in [
        r"\\server\share\game.exe",
        r"\\?\C:\game.exe",
        r"C:\x\CON.exe",
    ] {
        assert_eq!(inspect(path), Err(Refusal::NotLocal), "{path}");
    }
}

// ---------------------------------------------------------------- shortcuts

#[test]
fn a_shortcut_gives_its_program_arguments_and_folder() {
    let dir = tempfile::tempdir().unwrap();
    let exe = write(
        dir.path(),
        "Games/Ember/ember.exe",
        &red_game(Some("Ember"), None),
    );
    let saves = dir.path().join("Saves Here");
    fs::create_dir_all(&saves).unwrap();
    let lnk = write(
        dir.path(),
        "Desktop/Ember.lnk",
        &link_bytes(&LinkSpec {
            local_path: Some(&exe),
            working_dir: saves.to_str(),
            arguments: Some(r#"-windowed -profile "Slot 2""#),
            ..NO_LINK
        }),
    );
    let p = program_of(inspect(&lnk));
    assert_eq!(p.exe, exe);
    assert_eq!(p.args, ["-windowed", "-profile", "Slot 2"]);
    assert_eq!(p.working_dir.as_deref(), saves.to_str());
    assert!(p.from_shortcut);
    assert_eq!(p.title, "Ember");
}

/// Red team: a shortcut's working folder was kept whatever it was, so a
/// game could be added that starts in a network share (or that could not
/// start at all).
#[test]
fn a_working_folder_that_is_not_a_local_folder_is_left_out() {
    let dir = tempfile::tempdir().unwrap();
    let exe = write(dir.path(), "Games/Ember/ember.exe", &red_game(None, None));
    let a_file = write(dir.path(), "notes.txt", b"not a folder");
    let gone = dir.path().join("gone");
    let mut odd = vec![
        r"\\server\share\saves".to_owned(),
        r"\\?\C:\Games".to_owned(),
        r"relative\folder".to_owned(),
        a_file,
        gone.to_str().unwrap().to_owned(),
    ];
    if cfg!(windows) {
        odd.push(r"C:\x\NUL".to_owned());
    }
    for (i, working_dir) in odd.iter().enumerate() {
        let lnk = write(
            dir.path(),
            &format!("Desktop/{i}.lnk"),
            &link_bytes(&LinkSpec {
                local_path: Some(&exe),
                working_dir: Some(working_dir),
                ..NO_LINK
            }),
        );
        assert_eq!(program_of(inspect(&lnk)).working_dir, None, "{working_dir}");
    }
}

/// Red team: a program hidden in an alternate data stream of another file
/// (`notes.txt:game.exe`) was taken as a game.
#[cfg(windows)]
#[test]
fn programs_in_alternate_data_streams_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let notes = write(dir.path(), "notes.txt", b"plain text");
    let hidden = format!("{notes}:game.exe");
    fs::write(&hidden, red_game(Some("Hidden"), None)).unwrap();
    assert_eq!(inspect(&hidden), Err(Refusal::NotLocal));
    let lnk = write(
        dir.path(),
        "Hidden.lnk",
        &link_bytes(&LinkSpec {
            local_path: Some(&hidden),
            ..NO_LINK
        }),
    );
    assert_eq!(inspect(&lnk), Err(Refusal::NotLocal));
}

#[test]
fn a_shortcut_without_link_info_uses_its_relative_path() {
    let dir = tempfile::tempdir().unwrap();
    let exe = write(dir.path(), "Games/Moss/moss.exe", &red_game(None, None));
    let lnk = write(
        dir.path(),
        "Shortcuts/Moss.lnk",
        &link_bytes(&LinkSpec {
            relative: Some(r"..\Games\Moss\moss.exe"),
            id_list: true,
            ..NO_LINK
        }),
    );
    let p = program_of(inspect(&lnk));
    assert_eq!(Path::new(&p.exe), Path::new(&exe));
    assert_eq!(p.title, "Moss");
}

#[test]
fn shortcuts_that_say_nothing_readable_are_broken() {
    let dir = tempfile::tempdir().unwrap();
    let only_ids = write(
        dir.path(),
        "a.lnk",
        &link_bytes(&LinkSpec {
            id_list: true,
            ..NO_LINK
        }),
    );
    assert_eq!(inspect(&only_ids), Err(Refusal::BrokenShortcut));
    let unset = write(
        dir.path(),
        "b.lnk",
        &link_bytes(&LinkSpec {
            environment: Some(r"%ASOBIA_TEST_NEVER_SET_VARIABLE%\game.exe"),
            ..NO_LINK
        }),
    );
    assert_eq!(inspect(&unset), Err(Refusal::BrokenShortcut));
    let junk = write(dir.path(), "c.lnk", b"not a shortcut at all");
    assert_eq!(inspect(&junk), Err(Refusal::BrokenShortcut));
    // A shortcut to a script is not a program.
    let script = write(dir.path(), "run.bat", b"@echo off");
    let to_script = write(
        dir.path(),
        "d.lnk",
        &link_bytes(&LinkSpec {
            local_path: Some(&script),
            ..NO_LINK
        }),
    );
    assert_eq!(
        inspect(&to_script),
        Err(Refusal::Unsupported {
            ext: Some("bat".into())
        })
    );
    // A shortcut to a program that is gone.
    let gone = dir.path().join("gone.exe");
    let to_gone = write(
        dir.path(),
        "e.lnk",
        &link_bytes(&LinkSpec {
            local_path: gone.to_str(),
            ..NO_LINK
        }),
    );
    assert_eq!(inspect(&to_gone), Err(Refusal::NotFound));
}

#[test]
fn environment_targets_expand_their_variables() {
    let link = lnk::parse(&link_bytes(&LinkSpec {
        environment: Some(r"%PATH%\x.exe"),
        ..NO_LINK
    }))
    .unwrap();
    match std::env::var("PATH") {
        Ok(path) => assert_eq!(link.target(None), Some(format!(r"{path}\x.exe"))),
        Err(_) => assert_eq!(link.target(None), None),
    }
    assert_eq!(lnk::expand_variables("100% %"), "100% %");
    assert_eq!(lnk::expand_variables("%%"), "%%");
}

#[test]
fn shortcuts_and_links_to_steam_are_steam_games() {
    let dir = tempfile::tempdir().unwrap();
    let to_steam = write(
        dir.path(),
        "Hades.lnk",
        &link_bytes(&LinkSpec {
            local_path: Some(r"C:\Program Files (x86)\Steam\steam.exe"),
            arguments: Some("-applaunch 1145360"),
            ..NO_LINK
        }),
    );
    assert_eq!(
        inspect(&to_steam),
        Ok(GameFile::SteamGame { appid: 1_145_360 })
    );
    let url = write(
        dir.path(),
        "Hades.url",
        b"[InternetShortcut]\r\nURL=steam://rungameid/1145360\r\n",
    );
    assert_eq!(inspect(&url), Ok(GameFile::SteamGame { appid: 1_145_360 }));
    let web = write(
        dir.path(),
        "Site.url",
        b"[InternetShortcut]\r\nURL=https://example.com\r\n",
    );
    assert_eq!(inspect(&web), Err(Refusal::OtherLink));
}

// ---------------------------------------------------------------- hostile files

/// A small deterministic generator, so a failure repeats.
struct Noise(u64);

impl Noise {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

#[test]
fn damaged_programs_and_shortcuts_never_break_the_readers() {
    let program = red_game(Some("Ember"), Some("Ember"));
    let link = link_bytes(&LinkSpec {
        local_path: Some(r"C:\Games\x.exe"),
        working_dir: Some(r"C:\Games"),
        arguments: Some("-a -b"),
        environment: Some(r"%X%\x.exe"),
        ..NO_LINK
    });
    // Every cut of each file.
    for len in 0..program.len() {
        let _ = pe::read(&mut std::io::Cursor::new(&program[..len]));
    }
    for len in 0..link.len() {
        let _ = lnk::parse(&link[..len]);
    }
    // Random bytes changed, many times over.
    let mut noise = Noise(0x9E37_79B9_7F4A_7C15);
    for _ in 0..3000 {
        let mut p = program.clone();
        let mut l = link.clone();
        for _ in 0..(noise.next() % 8 + 1) {
            let at = (noise.next() as usize) % p.len();
            p[at] = noise.next() as u8;
            let at = (noise.next() as usize) % l.len();
            l[at] = noise.next() as u8;
        }
        if let Some(r) = pe::read(&mut std::io::Cursor::new(&p))
            && let Some(pictures) = r.icon
        {
            let _ = icon::image(&pictures);
        }
        if let Some(link) = lnk::parse(&l) {
            let _ = link.target(Some(r"C:\Links"));
        }
    }
    // Huge counts and sizes in an icon header.
    let mut huge = dib32(16, [1, 2, 3]);
    huge[4..8].copy_from_slice(&0x7FFF_FFFFu32.to_le_bytes());
    assert_eq!(icon::decode(&huge), None);
    assert_eq!(icon::decode(b"\x89PNG\r\n\x1a\nbroken"), None);
}
