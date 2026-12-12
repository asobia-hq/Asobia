//! Steam's art for the gaps: which names are taken, which addresses are built, what is
//! queued, and (through a Steam scan into the library) what reaches the network and the page.

use std::sync::atomic::{AtomicBool, Ordering};

use asobia_api::fake_host::FakeHost;
use asobia_api::{
    AccountsReport, AppKind, CloudInfo, CopyFlags, CopyRecord, ExternalId, HostApi, HostOs,
    InstallState, LibraryProvider, LocalAsset, ProviderDescriptor, ProviderError, ProviderHealth,
    ProviderId, SaveRoots, ScanReport, ScanRequest,
};
use asobia_net::HttpsUrl;
use asobia_store::Store;

use super::*;
use crate::library::sync_store;
use crate::store_media::STEAM_STORE_HOSTS;
use crate::store_media::tests::{jpeg, setup, wait_for};

const HASH: &str = "5925343a8312ea07f234d48170963aafae4158bf";
const ICON: &str = "f568912870a4684f9ec76277a1a404dda6bab213";

fn full_art() -> StoreArt {
    StoreArt {
        cover: Some("library_600x900.jpg".into()),
        hero: Some(format!("{HASH}/library_hero.jpg")),
        logo: Some("logo.png".into()),
        icon: Some(ICON.into()),
        client_icon: Some(ICON.into()),
        logo_position: Some(LogoPosition {
            pin: LogoPin::CenterCenter,
            width_pct: Some(40),
            height_pct: Some(100),
        }),
    }
}

fn urls(wants: &[Want]) -> Vec<(AssetKind, &str)> {
    wants.iter().map(|w| (w.kind, w.url.as_str())).collect()
}

#[test]
fn every_kind_the_librarycache_lacks_is_asked_at_steams_own_address() {
    let found = found("steam-220", "220", &full_art(), &[]).unwrap();
    let (wants, complete) = wants(&[found]);
    assert!(complete.is_empty());
    assert_eq!(
        urls(&wants),
        [
            (
                AssetKind::Cover,
                "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/220/library_600x900.jpg"
            ),
            (
                AssetKind::Icon,
                "https://cdn.cloudflare.steamstatic.com/steamcommunity/public/images/apps/220/f568912870a4684f9ec76277a1a404dda6bab213.jpg"
            ),
            (
                AssetKind::Logo,
                "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/220/logo.png"
            ),
            (
                AssetKind::Hero,
                "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/220/5925343a8312ea07f234d48170963aafae4158bf/library_hero.jpg"
            ),
        ],
        "covers first, as the media plan asks them; the program's ICO never"
    );
    assert!(wants.iter().all(|w| w.game == "steam-220"));
    for want in &wants {
        assert!(
            HttpsUrl::new(&want.url, STEAM_STORE_HOSTS).is_some(),
            "{}",
            want.url
        );
    }
}

#[test]
fn only_the_gaps_are_asked_and_a_game_without_any_lets_go_of_its_wants() {
    let some = found(
        "steam-1",
        "1",
        &full_art(),
        &[AssetKind::Cover, AssetKind::Icon, AssetKind::Header],
    )
    .unwrap();
    let none = found(
        "steam-2",
        "2",
        &full_art(),
        &[
            AssetKind::Cover,
            AssetKind::Icon,
            AssetKind::Logo,
            AssetKind::Hero,
        ],
    )
    .unwrap();
    let (wants, complete) = wants(&[some, none]);
    assert_eq!(
        wants.iter().map(|w| w.kind).collect::<Vec<_>>(),
        [AssetKind::Logo, AssetKind::Hero]
    );
    assert_eq!(complete, ["steam-2"]);
}

#[test]
fn a_name_in_any_other_shape_than_steams_is_dropped_and_builds_no_address() {
    for bad in [
        "../library_600x900.jpg",
        "/library_600x900.jpg",
        "https://evil.test/a.jpg",
        "//evil.test/a.jpg",
        "notahash/library_600x900.jpg",
        "5925343A8312EA07F234D48170963AAFAE4158BF/library_hero.jpg",
        "5925343a8312ea07f234d48170963aafae4158bf/sub/library_hero.jpg",
        "library hero.jpg",
        "library_hero.jpg?x=1",
        "library_hero.jpg#x",
        "library_hero.webp",
        "library_hero.JPG",
        "icon.ico",
        ".jpg",
        "a@evil.test.jpg",
        "",
    ] {
        let art = StoreArt {
            cover: Some(bad.into()),
            hero: Some(bad.into()),
            logo: Some(bad.into()),
            icon: Some(bad.into()),
            ..StoreArt::default()
        };
        // Nothing is left: the game needs nothing from Steam's hosts.
        let kept = found("steam-1", "1", &art, &[]).unwrap();
        assert_eq!(kept.art, StoreArt::default(), "{bad:?}");
        assert_eq!(wants(&[kept]).0, [], "{bad:?}");
    }
    let long = format!("{}.png", "a".repeat(MAX_FILE_STEM + 1));
    assert_eq!(
        sane(&StoreArt {
            logo: Some(long),
            ..StoreArt::default()
        }),
        StoreArt::default()
    );
    for bad_hash in [
        "F568912870A4684F9EC76277A1A404DDA6BAB213",
        "f568912870a4684f9ec76277a1a404dda6bab21",
        "f568912870a4684f9ec76277a1a404dda6bab2133",
        "../../../../../../../../../../../../../xx",
    ] {
        let art = StoreArt {
            icon: Some(bad_hash.into()),
            ..StoreArt::default()
        };
        assert_eq!(sane(&art).icon, None, "{bad_hash:?}");
    }
}

#[test]
fn an_app_id_that_is_not_digits_gives_nothing() {
    for app in ["", "22a", "../1", "1/2", "-1", "123456789012345678901"] {
        assert_eq!(found("steam-x", app, &full_art(), &[]), None, "{app:?}");
    }
}

#[test]
fn the_logos_place_is_kept_by_game_without_an_unknown_pin_or_odd_percents() {
    let mut odd = full_art();
    odd.logo_position = Some(LogoPosition {
        pin: LogoPin::BottomCenter,
        width_pct: Some(0),
        height_pct: Some(60_000),
    });
    let mut unknown = full_art();
    unknown.logo_position = Some(LogoPosition {
        pin: LogoPin::Unknown,
        width_pct: Some(50),
        height_pct: Some(50),
    });
    let found = [
        found("steam-1", "1", &full_art(), &[]).unwrap(),
        found("steam-2", "2", &odd, &[]).unwrap(),
        found("steam-3", "3", &unknown, &[]).unwrap(),
    ];
    let places = logo_positions(&found);
    assert_eq!(places.len(), 2);
    assert_eq!(
        places["steam-1"],
        wire::LogoPosition {
            pin: wire::LogoPin::CenterCenter,
            width_pct: Some(40),
            height_pct: Some(100),
        }
    );
    assert_eq!(
        places["steam-2"],
        wire::LogoPosition {
            pin: wire::LogoPin::BottomCenter,
            width_pct: None,
            height_pct: None,
        }
    );
}

// ---- through a Steam scan into the library -----------------------------------------------

const STEAM: &str = r"C:\Steam";

/// A Steam provider that gives [`two_games`] until a test hands it other copies.
struct ArtSteam {
    copies: std::sync::Mutex<Vec<CopyRecord>>,
    incomplete: AtomicBool,
}

impl ArtSteam {
    fn new() -> Self {
        Self {
            copies: std::sync::Mutex::new(two_games()),
            incomplete: AtomicBool::new(false),
        }
    }
}

/// Game 10 with its cover in `librarycache` and the rest of its art named by appinfo; game
/// 20 with every picture of its own.
fn two_games() -> Vec<CopyRecord> {
    vec![
        steam_copy(
            "10",
            &[(AssetKind::Cover, "library_600x900.jpg")],
            full_art(),
        ),
        steam_copy(
            "20",
            &[
                (AssetKind::Cover, "library_600x900.jpg"),
                (AssetKind::Logo, "logo.png"),
                (AssetKind::Hero, "library_hero.jpg"),
                (AssetKind::Icon, &format!("{ICON}.jpg")),
            ],
            full_art(),
        ),
    ]
}

fn steam_copy(id: &str, local: &[(AssetKind, &str)], art: StoreArt) -> CopyRecord {
    CopyRecord {
        external_id: ExternalId(id.into()),
        account: None,
        title: Some(format!("Game {id}")),
        kind: AppKind::Game,
        install: InstallState::NotInstalled,
        save_roots: SaveRoots::default(),
        local_assets: local
            .iter()
            .map(|(kind, file)| LocalAsset {
                kind: *kind,
                language: None,
                high_res: false,
                path: asobia_api::HostPath::new(format!(
                    r"{STEAM}\appcache\librarycache\{id}\{file}"
                )),
            })
            .collect(),
        remote_assets: Vec::new(),
        store_page: None,
        store_art: Some(art),
        cloud: CloudInfo::default(),
        flags: CopyFlags::default(),
    }
}

impl LibraryProvider for ArtSteam {
    fn descriptor(&self) -> ProviderDescriptor {
        ProviderDescriptor {
            id: ProviderId("steam".into()),
            capabilities: Vec::new(),
            permissions: Vec::new(),
        }
    }

    fn health(&self, _: &dyn HostApi) -> ProviderHealth {
        ProviderHealth::from_issues(Vec::new())
    }

    fn accounts(&self, _: &dyn HostApi) -> Result<AccountsReport, ProviderError> {
        Ok(AccountsReport {
            accounts: Vec::new(),
            health: ProviderHealth::from_issues(Vec::new()),
        })
    }

    fn scan(&self, _: &dyn HostApi, _: &ScanRequest) -> Result<ScanReport, ProviderError> {
        Ok(ScanReport {
            copies: self.copies.lock().unwrap().clone(),
            accounts: Vec::new(),
            store_user_ids: Vec::new(),
            accounts_left_out: Vec::new(),
            health: ProviderHealth::from_issues(Vec::new()),
            incomplete: self.incomplete.load(Ordering::Acquire),
            not_installed_incomplete: false,
            not_installed_kept: Vec::new(),
        })
    }
}

fn steam_host() -> FakeHost {
    let mut host = FakeHost::new(HostOs::Windows);
    for (id, file) in [
        ("10", "library_600x900.jpg".to_owned()),
        ("20", "library_600x900.jpg".to_owned()),
        ("20", "logo.png".to_owned()),
        ("20", "library_hero.jpg".to_owned()),
        ("20", format!("{ICON}.jpg")),
    ] {
        host.add_file(
            &format!(r"{STEAM}\appcache\librarycache\{id}\{file}"),
            jpeg(40),
        );
    }
    host
}

const TEN: &str = "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/10/";
const TEN_ICON: &str = "https://cdn.cloudflare.steamstatic.com/steamcommunity/public/images/apps/10/f568912870a4684f9ec76277a1a404dda6bab213.jpg";

/// A library on `s`'s store media after one scan of [`ArtSteam`], its art handed over.
fn scanned(s: &crate::store_media::tests::Setup) -> Arc<Library> {
    Scanned::new(s).library
}

/// A library, its database and the Steam it scans, for scans one after the other.
struct Scanned {
    library: Arc<Library>,
    store: Store,
    host: FakeHost,
    steam: ArtSteam,
}

impl Scanned {
    /// After one scan of [`two_games`].
    fn new(s: &crate::store_media::tests::Setup) -> Self {
        let host = steam_host();
        let store = Store::open(&s.dir.path().join("asobia.db")).unwrap();
        let library = Arc::new(Library::new(store.clone(), Arc::new(host.clone())));
        library.set_store_media(Arc::clone(&s.media));
        let scanned = Self {
            library,
            store,
            host,
            steam: ArtSteam::new(),
        };
        let art = scanned.scan(two_games(), false);
        assert_eq!(art.found.len(), 2, "both games' art is kept");
        scanned
    }

    /// One more scan, of `copies` (`incomplete`: a library or a manifest not read), its art
    /// handed over as the daemon does (`serve.rs`).
    fn scan(&self, copies: Vec<CopyRecord>, incomplete: bool) -> ArtScan {
        *self.steam.copies.lock().unwrap() = copies;
        self.steam.incomplete.store(incomplete, Ordering::Release);
        let summary = sync_store(&self.store, &self.steam, &self.host).unwrap();
        self.library.refresh().unwrap();
        hand_to_library(&self.library, &summary.steam_art);
        summary.steam_art
    }
}

/// What `steam-store` holds for `game`.
fn held(s: &crate::store_media::tests::Setup, game: &str) -> usize {
    s.media
        .queued(STEAM_STORE_OWNER)
        .iter()
        .filter(|w| w.game == game)
        .count()
}

#[test]
fn a_steam_scan_fills_only_the_gaps_from_steams_hosts_and_the_page_gets_the_logos_place() {
    let s = setup();
    s.cdn.put(&format!("{TEN}logo.png"), jpeg(61));
    s.cdn
        .put(&format!("{TEN}{HASH}/library_hero.jpg"), jpeg(62));
    s.cdn.put(TEN_ICON, jpeg(63));
    let library = scanned(&s);
    let ten = GameIdOf::ten();
    wait_for("game 10's logo", || {
        library.details(&ten).is_ok_and(|d| d.logo.is_some())
    });
    wait_for("the pass to end", || {
        s.media.begin(STEAM_STORE_OWNER).is_some()
    });
    let mut asked = s.cdn.asked();
    asked.sort();
    let mut expected = vec![
        format!("{TEN}logo.png"),
        format!("{TEN}{HASH}/library_hero.jpg"),
        TEN_ICON.to_owned(),
    ];
    expected.sort();
    assert_eq!(
        asked, expected,
        "the cover game 10 has, and game 20 whole, are never asked"
    );
    for url in &asked {
        assert!(HttpsUrl::new(url, STEAM_STORE_HOSTS).is_some(), "{url}");
    }
    library.refresh().unwrap();
    let details = library.details(&ten).unwrap();
    assert_eq!(std::fs::read(details.logo.unwrap()).unwrap(), jpeg(61));
    assert_eq!(std::fs::read(details.hero.unwrap()).unwrap(), jpeg(62));
    assert_eq!(
        details.logo_position,
        Some(wire::LogoPosition {
            pin: wire::LogoPin::CenterCenter,
            width_pct: Some(40),
            height_pct: Some(100),
        })
    );
    let listed = library
        .view()
        .games
        .iter()
        .find(|g| g.id == ten)
        .cloned()
        .unwrap();
    assert!(
        listed.cover.unwrap().contains("librarycache"),
        "its own cover still wins"
    );
    assert_eq!(std::fs::read(listed.icon.unwrap()).unwrap(), jpeg(63));
    // Game 20 shows its own logo, with Steam's place for it.
    let twenty = GameIdOf::twenty();
    let details = library.details(&twenty).unwrap();
    assert!(details.logo.unwrap().contains("librarycache"));
    assert!(details.logo_position.is_some());
}

#[test]
fn the_switch_off_or_a_running_game_means_zero_requests_from_a_steam_scan() {
    for stop in ["switch", "game"] {
        let s = setup();
        s.cdn.put(&format!("{TEN}logo.png"), jpeg(61));
        let playing = Arc::new(AtomicBool::new(false));
        match stop {
            "switch" => s.online.store(false, Ordering::Release),
            _ => {
                playing.store(true, Ordering::Release);
                let flag = Arc::clone(&playing);
                s.media
                    .set_busy(Arc::new(move || flag.load(Ordering::Acquire)));
            }
        }
        let library = scanned(&s);
        wait_for("the pass to end", || {
            s.media.begin(STEAM_STORE_OWNER).is_some()
        });
        assert!(s.cdn.asked().is_empty(), "{stop}: {:?}", s.cdn.asked());
        assert!(
            library.details(&GameIdOf::ten()).unwrap().logo.is_none(),
            "{stop}"
        );
        // The wants are still held: once pictures may be asked for, they come.
        s.online.store(true, Ordering::Release);
        playing.store(false, Ordering::Release);
        library.resume_store_media();
        wait_for("game 10's logo after", || {
            library
                .details(&GameIdOf::ten())
                .is_ok_and(|d| d.logo.is_some())
        });
    }
}

#[test]
fn a_game_whose_gaps_are_filled_by_steam_itself_lets_go_of_its_wants() {
    let s = setup();
    s.online.store(false, Ordering::Release);
    let library = scanned(&s);
    assert_eq!(
        s.media
            .queued(STEAM_STORE_OWNER)
            .iter()
            .filter(|w| w.game == "steam-10")
            .count(),
        4 - 1,
        "game 10 lacks all but its cover"
    );
    // Steam downloaded the rest meanwhile: the next scan finds them in its librarycache.
    let found = vec![
        crate::steam_art::found(
            "steam-10",
            "10",
            &full_art(),
            &[
                AssetKind::Cover,
                AssetKind::Icon,
                AssetKind::Logo,
                AssetKind::Hero,
            ],
        )
        .unwrap(),
    ];
    hand_to_library(
        &library,
        &ArtScan {
            found,
            unnamed: Vec::new(),
            whole: false,
        },
    );
    assert!(s.media.queued(STEAM_STORE_OWNER).is_empty());
}

#[test]
fn a_game_a_whole_scan_no_longer_sees_lets_go_of_its_pictures_and_its_logos_place() {
    let s = setup();
    s.online.store(false, Ordering::Release);
    let scanned = Scanned::new(&s);
    assert_eq!(held(&s, "steam-10"), 3);
    assert!(scanned.library.logo_position("steam-10").is_some());
    // Game 10 left Steam (uninstalled, or a played game no longer listed): a whole scan.
    let only_twenty: Vec<CopyRecord> = two_games().into_iter().skip(1).collect();
    scanned.scan(only_twenty.clone(), true);
    assert_eq!(
        held(&s, "steam-10"),
        3,
        "an incomplete scan says nothing of a game it did not see"
    );
    assert!(scanned.library.logo_position("steam-10").is_some());
    scanned.scan(only_twenty, false);
    assert_eq!(
        held(&s, "steam-10"),
        0,
        "{:?}",
        s.media.queued(STEAM_STORE_OWNER)
    );
    assert_eq!(scanned.library.logo_position("steam-10"), None);
    assert!(
        scanned.library.logo_position("steam-20").is_some(),
        "game 20 keeps its place"
    );
}

#[test]
fn a_game_appinfo_says_nothing_of_this_time_keeps_what_it_had() {
    let s = setup();
    s.online.store(false, Ordering::Release);
    let scanned = Scanned::new(&s);
    // Steam rewrites appinfo during the scan: no art for any game, the copies all seen.
    let no_art: Vec<CopyRecord> = two_games()
        .into_iter()
        .map(|c| CopyRecord {
            store_art: None,
            ..c
        })
        .collect();
    let art = scanned.scan(no_art, false);
    assert_eq!(art.unnamed, ["steam-10", "steam-20"]);
    assert_eq!(held(&s, "steam-10"), 3);
    assert!(
        scanned.library.logo_position("steam-10").is_some()
            && scanned.library.logo_position("steam-20").is_some(),
        "the logos stay where the store set them, in step with the pictures"
    );
}

#[test]
fn a_game_whose_every_name_is_dropped_lets_go_of_its_pictures_and_its_logos_place() {
    let s = setup();
    s.online.store(false, Ordering::Release);
    let scanned = Scanned::new(&s);
    let mut games = two_games();
    games[0].store_art = Some(StoreArt {
        cover: Some("../library_600x900.jpg".into()),
        logo: Some("https://evil.test/logo.png".into()),
        ..StoreArt::default()
    });
    let art = scanned.scan(games, false);
    assert!(art.unnamed.is_empty());
    assert_eq!(held(&s, "steam-10"), 0);
    assert_eq!(scanned.library.logo_position("steam-10"), None);
}

/// The game ids of [`ArtSteam`]'s games in the library.
struct GameIdOf;

impl GameIdOf {
    fn ten() -> asobia_rpc::methods::GameId {
        asobia_rpc::methods::GameId("steam-10".into())
    }

    fn twenty() -> asobia_rpc::methods::GameId {
        asobia_rpc::methods::GameId("steam-20".into())
    }
}
