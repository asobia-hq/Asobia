//! Tests of decision D27, the one exception to invariant 12: Steam Cloud's
//! folder of the game (`<root>/userdata/<account>/<appid>/remote`) is
//! restored like any save folder, but only when the caller says Steam is
//! closed; while Steam runs, its files wait and everything else is
//! restored. The rest of `<root>` is never touched.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use super::tests::Fixture;
use super::*;
use crate::fs::StdFs;
use crate::manifest::SnapshotKind;
use crate::rules::{SaveRule, Var};
use crate::scan::{ScanOptions, scan};
use crate::test_support::CrashingFs;

/// The Steam Cloud rule of `steam_cloud.rs`, as the daemon gets it.
const REMOTE: &str = crate::steam_cloud::REMOTE_RULE;

/// A game with saves in `<home>/Game` and in Steam Cloud's folder of app 10,
/// account 1001, under a Steam folder of its own.
struct Cloud {
    fx: Fixture,
    steam: tempfile::TempDir,
    places: Placeholders,
}

impl Cloud {
    fn new() -> Self {
        let fx = Fixture::new();
        let steam = tempfile::tempdir().unwrap();
        let mut places = fx.places.clone();
        places
            .set_folder(Anchor::Root, steam.path().to_path_buf())
            .unwrap();
        places.add_value(Var::StoreUserId, "1001").unwrap();
        places.add_value(Var::StoreGameId, "10").unwrap();
        Self { fx, steam, places }
    }

    /// A path in the Steam folder.
    fn steam_path(&self, rel: &str) -> PathBuf {
        let mut path = self.steam.path().to_path_buf();
        path.extend(rel.split('/'));
        path
    }

    fn write_steam(&self, rel: &str, content: &[u8]) {
        let path = self.steam_path(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn read_steam(&self, rel: &str) -> Option<Vec<u8>> {
        fs::read(self.steam_path(rel)).ok()
    }

    fn scan_with(&self, rules: &[&str]) -> ScanReport {
        let rules: Vec<_> = rules.iter().map(|r| SaveRule::parse(r).unwrap()).collect();
        scan(&StdFs, &self.places, &rules, &ScanOptions::default())
    }

    fn scan(&self) -> ScanReport {
        self.scan_with(&["<home>/Game", REMOTE])
    }

    /// Every file in the Steam folder, by relative path.
    fn steam_files(&self) -> BTreeMap<String, Vec<u8>> {
        let mut out = BTreeMap::new();
        let mut stack = vec![self.steam.path().to_path_buf()];
        while let Some(dir) = stack.pop() {
            for item in fs::read_dir(dir).unwrap() {
                let path = item.unwrap().path();
                if path.is_dir() {
                    stack.push(path);
                } else {
                    let rel = path.strip_prefix(self.steam.path()).unwrap();
                    let rel = rel.to_string_lossy().replace('\\', "/");
                    out.insert(rel, fs::read(&path).unwrap());
                }
            }
        }
        out
    }

    /// The snapshot "then", and the files changed to "now": the game's save,
    /// one cloud file changed, one cloud file added by the game since.
    fn then_and_now(&self) -> ManifestRef {
        self.fx.set_files(&[("Game/a.sav", b"a, then")]);
        self.write_steam("userdata/1001/10/remote/cloud.dat", b"cloud, then");
        self.write_steam("userdata/1001/config/localconfig.vdf", b"steam's own");
        let target = self.fx.snapshot(&self.scan(), SnapshotKind::Manual);
        self.fx.set_files(&[("Game/a.sav", b"a, now")]);
        self.write_steam("userdata/1001/10/remote/cloud.dat", b"cloud, now");
        self.write_steam("userdata/1001/10/remote/sub/new.dat", b"new");
        target
    }

    fn plan(&self, target: &ManifestRef, client: StoreClient) -> RestorePlan {
        self.fx
            .vault()
            .plan_restore_with(target, &self.scan(), &self.places, options(client))
            .unwrap()
    }

    fn restore(&self, target: &ManifestRef, client: StoreClient) -> (RestoreSummary, ManifestRef) {
        let report = self.scan();
        let pre = self.fx.snapshot(&report, SnapshotKind::PreRestore);
        let summary = self
            .fx
            .vault()
            .restore_with(target, &pre, &report, &self.places, options(client))
            .unwrap();
        (summary, pre)
    }

    /// Names in the Steam folder that look like a restore's work folder.
    fn work_folders(&self) -> Vec<String> {
        work_folders_in(self.steam.path())
    }
}

fn work_folders_in(dir: &Path) -> Vec<String> {
    fs::read_dir(dir)
        .unwrap()
        .map(|item| item.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(WORK_PREFIX))
        .collect()
}

fn options(store_client: StoreClient) -> RestoreOptions {
    RestoreOptions { store_client }
}

fn paths(files: &[PlannedFile]) -> Vec<String> {
    let mut out: Vec<String> = files.iter().map(|f| shown(&f.root, &f.path)).collect();
    out.sort();
    out
}

/// D27: with Steam closed, the cloud folder is restored (changed file back,
/// the newer file moved out), the undo copy takes it all back, and nothing
/// else in Steam's folder changes or is left behind.
#[test]
fn d27_with_steam_closed_the_cloud_folder_is_restored_and_undo_takes_it_back() {
    let c = Cloud::new();
    let target = c.then_and_now();
    let plan = c.plan(&target, StoreClient::SteamClosed);
    assert_eq!(
        paths(&plan.replace),
        [
            "<home>/Game/a.sav",
            "<root>/userdata/1001/10/remote/cloud.dat"
        ]
    );
    assert_eq!(
        paths(&plan.remove),
        ["<root>/userdata/1001/10/remote/sub/new.dat"]
    );
    assert!(plan.client_owned.is_empty(), "{:?}", plan.client_owned);
    assert!(plan.waiting_for_client.is_empty());

    let before = c.steam_files();
    let (summary, pre) = c.restore(&target, StoreClient::SteamClosed);
    assert_eq!((summary.replaced, summary.removed), (2, 1));
    assert_eq!(summary.waiting_for_client, 0);
    assert_eq!(
        c.read_steam("userdata/1001/10/remote/cloud.dat").unwrap(),
        b"cloud, then"
    );
    assert_eq!(c.read_steam("userdata/1001/10/remote/sub/new.dat"), None);
    assert_eq!(fs::read(c.fx.path("Game/a.sav")).unwrap(), b"a, then");
    assert!(c.work_folders().is_empty(), "{:?}", c.work_folders());
    assert_eq!(
        c.read_steam("userdata/1001/config/localconfig.vdf")
            .unwrap(),
        b"steam's own"
    );

    // Undo: every file of just before, the cloud ones too.
    c.restore(&pre, StoreClient::SteamClosed);
    assert_eq!(c.steam_files(), before);
    assert_eq!(fs::read(c.fx.path("Game/a.sav")).unwrap(), b"a, now");
}

/// D27: while Steam runs, the cloud files wait (listed, untouched) and the
/// rest of the copy is restored; the summary counts what waits.
#[test]
fn d27_while_steam_runs_the_cloud_files_wait_and_the_rest_is_restored() {
    let c = Cloud::new();
    let target = c.then_and_now();
    let plan = c.plan(&target, StoreClient::SteamRunning);
    assert_eq!(paths(&plan.replace), ["<home>/Game/a.sav"]);
    assert!(plan.remove.is_empty());
    assert_eq!(
        paths(&plan.waiting_for_client),
        [
            "<root>/userdata/1001/10/remote/cloud.dat",
            "<root>/userdata/1001/10/remote/sub/new.dat"
        ]
    );
    let before = c.steam_files();
    let (summary, _) = c.restore(&target, StoreClient::SteamRunning);
    assert_eq!(summary.replaced, 1);
    assert_eq!(summary.waiting_for_client, 2);
    assert_eq!(fs::read(c.fx.path("Game/a.sav")).unwrap(), b"a, then");
    assert_eq!(c.steam_files(), before, "nothing in Steam's folder changed");
    assert!(c.work_folders().is_empty());

    // Steam closed later: the same copy again puts back only the cloud files.
    let plan = c.plan(&target, StoreClient::SteamClosed);
    assert_eq!(
        paths(&plan.replace),
        ["<root>/userdata/1001/10/remote/cloud.dat"]
    );
    let (summary, _) = c.restore(&target, StoreClient::SteamClosed);
    assert_eq!((summary.replaced, summary.removed), (1, 1));
    assert_eq!(
        c.read_steam("userdata/1001/10/remote/cloud.dat").unwrap(),
        b"cloud, then"
    );
}

/// Nothing was planned with the cloud files in mind when the caller did
/// not check Steam: `<root>` stays the store's (invariant 12 as before).
#[test]
fn d27_without_a_check_of_steam_root_stays_untouched() {
    let c = Cloud::new();
    let target = c.then_and_now();
    let plan = c.plan(&target, StoreClient::NotChecked);
    assert_eq!(
        paths(&plan.client_owned),
        ["<root>/userdata/1001/10/remote/cloud.dat"]
    );
    assert!(plan.waiting_for_client.is_empty());
    let before = c.steam_files();
    let report = c.scan();
    let pre = c.fx.snapshot(&report, SnapshotKind::PreRestore);
    // The old call is the same as "not checked".
    let summary =
        c.fx.vault()
            .restore(&target, &pre, &report, &c.places)
            .unwrap();
    assert_eq!((summary.replaced, summary.waiting_for_client), (1, 0));
    assert_eq!(c.steam_files(), before);
}

/// The exception is exactly the cloud folder of this game: Steam's other
/// files, another game's cloud folder and an account folder itself stay
/// the client's, even with Steam closed.
#[test]
fn d27_only_this_games_cloud_folder_is_ever_written() {
    let c = Cloud::new();
    let rules = [
        "<home>/Game",
        REMOTE,
        "<root>/userdata/<storeUserId>/config",
        "<root>/userdata/1001/20/remote",
        "<root>/userdata/1001/10/*.vdf",
    ];
    c.fx.set_files(&[("Game/a.sav", b"a, then")]);
    c.write_steam("userdata/1001/10/remote/cloud.dat", b"cloud, then");
    c.write_steam("userdata/1001/config/localconfig.vdf", b"config, then");
    c.write_steam("userdata/1001/20/remote/other.dat", b"other, then");
    c.write_steam("userdata/1001/10/remotecache.vdf", b"cache, then");
    let target = c.fx.snapshot(&c.scan_with(&rules), SnapshotKind::Manual);
    for (rel, now) in [
        ("userdata/1001/10/remote/cloud.dat", "cloud, now"),
        ("userdata/1001/config/localconfig.vdf", "config, now"),
        ("userdata/1001/20/remote/other.dat", "other, now"),
        ("userdata/1001/10/remotecache.vdf", "cache, now"),
    ] {
        c.write_steam(rel, now.as_bytes());
    }
    let report = c.scan_with(&rules);
    let plan =
        c.fx.vault()
            .plan_restore_with(
                &target,
                &report,
                &c.places,
                options(StoreClient::SteamClosed),
            )
            .unwrap();
    assert_eq!(
        paths(&plan.replace),
        ["<root>/userdata/1001/10/remote/cloud.dat"]
    );
    assert_eq!(
        paths(&plan.client_owned),
        [
            "<root>/userdata/1001/10/remotecache.vdf",
            "<root>/userdata/1001/20/remote/other.dat",
            "<root>/userdata/1001/config/localconfig.vdf",
        ]
    );
    let pre = c.fx.snapshot(&report, SnapshotKind::PreRestore);
    c.fx.vault()
        .restore_with(
            &target,
            &pre,
            &report,
            &c.places,
            options(StoreClient::SteamClosed),
        )
        .unwrap();
    for (rel, expected) in [
        ("userdata/1001/10/remote/cloud.dat", "cloud, then"),
        ("userdata/1001/config/localconfig.vdf", "config, now"),
        ("userdata/1001/20/remote/other.dat", "other, now"),
        ("userdata/1001/10/remotecache.vdf", "cache, now"),
    ] {
        assert_eq!(c.read_steam(rel).unwrap(), expected.as_bytes(), "{rel}");
    }
}

/// Without the game's app id (or an account id) there is no cloud folder
/// to write to, so `<root>` stays the client's.
#[test]
fn d27_without_the_ids_there_is_no_cloud_folder() {
    let c = Cloud::new();
    let target = c.then_and_now();
    let report = c.scan();
    let mut places = c.fx.places.clone();
    places
        .set_folder(Anchor::Root, c.steam.path().to_path_buf())
        .unwrap();
    places.add_value(Var::StoreUserId, "1001").unwrap();
    let plan =
        c.fx.vault()
            .plan_restore_with(&target, &report, &places, options(StoreClient::SteamClosed))
            .unwrap();
    assert!(
        plan.replace.iter().all(|f| f.root.as_str() != "root"),
        "{plan:?}"
    );
    assert_eq!(plan.client_owned.len(), 1);
}

/// On Linux Steam's folder is inside `<home>`, where its `userdata` is a
/// client folder (`CLIENT_FOLDERS`). Through `<root>` the cloud folder is
/// still restored; through `<home>` it stays refused.
#[test]
fn d27_a_steam_folder_inside_home_is_written_only_through_root() {
    let fx = Fixture::new();
    let steam = fx.path(".local/share/Steam");
    fs::create_dir_all(&steam).unwrap();
    let mut places = fx.places.clone();
    places.set_folder(Anchor::Root, steam.clone()).unwrap();
    places.add_value(Var::StoreUserId, "1001").unwrap();
    places.add_value(Var::StoreGameId, "10").unwrap();
    let scan_now = |rules: &[&str]| {
        let rules: Vec<_> = rules.iter().map(|r| SaveRule::parse(r).unwrap()).collect();
        scan(&StdFs, &places, &rules, &ScanOptions::default())
    };
    fx.write(
        ".local/share/Steam/userdata/1001/10/remote/cloud.dat",
        b"then",
    );
    let through_root = fx.snapshot(&scan_now(&[REMOTE]), SnapshotKind::Manual);
    let home_rule = "<home>/.local/share/Steam/userdata/1001/10/remote";
    let through_home = fx.snapshot(&scan_now(&[home_rule]), SnapshotKind::Manual);
    fx.write(
        ".local/share/Steam/userdata/1001/10/remote/cloud.dat",
        b"now",
    );
    let closed = options(StoreClient::SteamClosed);
    let report = scan_now(&[REMOTE]);
    let pre = fx.snapshot(&report, SnapshotKind::PreRestore);
    fx.vault()
        .restore_with(&through_root, &pre, &report, &places, closed)
        .unwrap();
    assert_eq!(
        fs::read(steam.join("userdata/1001/10/remote/cloud.dat")).unwrap(),
        b"then"
    );
    fx.write(
        ".local/share/Steam/userdata/1001/10/remote/cloud.dat",
        b"now",
    );
    let report = scan_now(&[home_rule]);
    let result = fx
        .vault()
        .plan_restore_with(&through_home, &report, &places, closed);
    assert!(
        matches!(
            result,
            Err(SavesError::RestoreRefused(Refusal::StoreClientFolder(_)))
        ),
        "{result:?}"
    );
}

/// Invariant 6 for the cloud folder: a crash at any point of a restore into
/// it leaves the old or the new state after recovery, and recovery of such
/// a journal knows `<root>` again. A journal that names other files under
/// `<root>` is never settled.
#[test]
fn d27_a_crash_in_a_cloud_restore_is_recovered_to_the_old_or_the_new_state() {
    let template = Cloud::new();
    let target = template.then_and_now();
    let now = template.steam_files();
    let mut then = now.clone();
    then.insert(
        "userdata/1001/10/remote/cloud.dat".into(),
        b"cloud, then".to_vec(),
    );
    then.remove("userdata/1001/10/remote/sub/new.dat");
    let mut step = 0;
    loop {
        let c = Cloud::new();
        // A fresh setup per crash point, made the same way.
        let target = {
            let made = c.then_and_now();
            assert_eq!(made.game, target.game);
            made
        };
        let report = c.scan();
        let pre = c.fx.snapshot(&report, SnapshotKind::PreRestore);
        let finished = Vault::open_with(CrashingFs::new(step), c.fx.vault_dir.path())
            .and_then(|vault| {
                vault.restore_with(
                    &target,
                    &pre,
                    &report,
                    &c.places,
                    options(StoreClient::SteamClosed),
                )
            })
            .is_ok();
        let vault = c.fx.vault();
        for recovered in vault.recover_restores(&c.places).unwrap() {
            assert!(recovered.outcome.is_ok(), "step {step}: {recovered:?}");
        }
        assert!(vault.pending_restores().unwrap().is_empty(), "step {step}");
        let files = c.steam_files();
        assert!(
            files == now || files == then,
            "step {step}: half restored: {files:?}"
        );
        assert!(c.work_folders().is_empty(), "step {step}");
        if finished && vault.pending_restores().unwrap().is_empty() && files == then {
            break;
        }
        step += 1;
        assert!(step < 5_000, "the restore never finished");
    }
}

/// Recovery refuses a journal whose `<root>` steps leave the cloud folder:
/// such a journal was not written by a restore, and stays for a human.
#[test]
fn d27_recovery_refuses_a_journal_that_writes_elsewhere_in_root() {
    let c = Cloud::new();
    let target = c.then_and_now();
    let report = c.scan();
    let pre = c.fx.snapshot(&report, SnapshotKind::PreRestore);
    // Crash right after the journal is written, then point its cloud steps
    // at Steam's own config.
    let mut step = 0;
    while Vault::open_with(CrashingFs::new(step), c.fx.vault_dir.path())
        .and_then(|vault| {
            vault.restore_with(
                &target,
                &pre,
                &report,
                &c.places,
                options(StoreClient::SteamClosed),
            )
        })
        .is_ok()
        || c.fx.vault().pending_restores().unwrap().is_empty()
    {
        step += 1;
        assert!(step < 5_000);
    }
    let pending = c.fx.vault().pending_restores().unwrap();
    let journal =
        c.fx.vault_dir
            .path()
            .join("restores")
            .join(pending[0].game.as_str())
            .join(format!("{}.json", pending[0].op));
    let text = fs::read_to_string(&journal).unwrap();
    let moved = text.replace("userdata/1001/10/remote", "userdata/1001/config");
    assert_ne!(moved, text);
    fs::write(&journal, moved).unwrap();
    let recovered = c.fx.vault().recover_restores(&c.places).unwrap();
    assert!(
        matches!(
            recovered[0].outcome,
            Err(SavesError::RestoreRefused(Refusal::ProtectedRoot(_)))
        ),
        "{recovered:?}"
    );
    assert_eq!(c.fx.vault().pending_restores().unwrap().len(), 1);
}

#[test]
fn d27_messages_never_show_the_steam_folder() {
    let c = Cloud::new();
    let target = c.then_and_now();
    let plan = c.plan(&target, StoreClient::SteamRunning);
    let (summary, _) = c.restore(&target, StoreClient::SteamRunning);
    let shown = format!("{plan:?} {summary:?}");
    let steam = c.steam.path().to_string_lossy().into_owned();
    assert!(!shown.contains(&steam), "{shown}");
}

/// Restore never makes Steam's own folders: when the account's folder of
/// the game (`userdata/<account>/<appid>`) is gone, its cloud files stay
/// the client's. Below it, the cloud folder itself may be made.
#[test]
fn d27_steams_folder_of_the_game_is_never_made() {
    let c = Cloud::new();
    let target = c.then_and_now();
    fs::remove_dir_all(c.steam_path("userdata/1001/10")).unwrap();
    let plan = c.plan(&target, StoreClient::SteamClosed);
    assert_eq!(
        paths(&plan.client_owned),
        ["<root>/userdata/1001/10/remote/cloud.dat"]
    );
    c.restore(&target, StoreClient::SteamClosed);
    assert!(!c.steam_path("userdata/1001/10").exists());

    fs::create_dir_all(c.steam_path("userdata/1001/10")).unwrap();
    let plan = c.plan(&target, StoreClient::SteamClosed);
    assert_eq!(
        paths(&plan.add),
        ["<root>/userdata/1001/10/remote/cloud.dat"]
    );
    c.restore(&target, StoreClient::SteamClosed);
    assert_eq!(
        c.read_steam("userdata/1001/10/remote/cloud.dat").unwrap(),
        b"cloud, then"
    );
}
