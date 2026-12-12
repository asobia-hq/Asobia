//! Helpers shared by the tests: a store in a temp folder, sample provider
//! data, and a vault with real snapshots.
//!
//! Paths in sample data are placeholder-like text (`<library>/...`), never
//! a real user folder.

use std::collections::BTreeMap;
use std::path::PathBuf;

use asobia_api::{
    Account, AccountId, AppKind, AssetKind, CloudInfo, CopyFlags, CopyRecord, ExternalId, HostPath,
    InstallState, Installation, LocalAsset, ProviderId, RemoteAsset, SaveRoots, StorePageRef,
    StoreUserId, UserIdForm,
};
use asobia_saves::{
    GameInfo, GameKey, NewSnapshot, RelPath, RootInfo, RootToken, SkipReason, SnapshotKind,
    SnapshotManifest, Vault,
};
use asobia_store::{Store, StoreError};
use jiff::Timestamp;
use tempfile::TempDir;
use uuid::Uuid;

/// A store in its own temp folder. The folder lives as long as this.
pub struct TempStore {
    // Field order matters: the store closes before the folder goes.
    pub store: Store,
    pub dir: TempDir,
}

impl TempStore {
    pub fn new() -> TempStore {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("asobia.db")).unwrap();
        TempStore { store, dir }
    }

    pub fn db_path(&self) -> PathBuf {
        self.dir.path().join("asobia.db")
    }

    /// Runs one write and panics on failure.
    pub fn write<T: Send + 'static>(
        &self,
        f: impl FnOnce(&asobia_store::Writer<'_>) -> Result<T, StoreError> + Send + 'static,
    ) -> T {
        self.store.write(f).unwrap()
    }

    /// Runs one read and panics on failure.
    pub fn read<T>(&self, f: impl FnOnce(&asobia_store::Reader<'_>) -> Result<T, StoreError>) -> T {
        self.store.read(f).unwrap()
    }
}

pub fn at(text: &str) -> Timestamp {
    text.parse().unwrap()
}

pub fn now() -> Timestamp {
    at("2026-11-18T12:00:00Z")
}

pub fn key(text: &str) -> GameKey {
    GameKey::new(text).unwrap()
}

pub fn steam() -> ProviderId {
    ProviderId("steam".into())
}

pub fn account(id: &str) -> Account {
    Account {
        id: AccountId(id.into()),
        display_name: Some("Somebody".into()),
        most_recent: true,
        has_local_data: true,
        in_login_list: Some(true),
        avatar: None,
        store_user_ids: vec![
            StoreUserId {
                value: id.into(),
                form: UserIdForm::StoreFolder,
            },
            StoreUserId {
                value: format!("7656119{id}"),
                form: UserIdForm::StoreGlobal,
            },
        ],
    }
}

/// An installed copy with every field set.
pub fn installed_copy(app_id: &str) -> CopyRecord {
    let dir = HostPath::new(format!("<library>/steamapps/common/Game {app_id}"));
    CopyRecord {
        external_id: ExternalId(app_id.into()),
        account: None,
        title: Some(format!("Game {app_id}")),
        kind: AppKind::Game,
        install: InstallState::Installed(Installation {
            library: HostPath::new("<library>"),
            dir: dir.clone(),
            size_bytes: Some(50_000_000_000),
            build: Some("15634921".into()),
        }),
        save_roots: SaveRoots {
            root: Some(HostPath::new("<steam>")),
            base: Some(dir),
            store_game_id: Some(app_id.into()),
        },
        local_assets: vec![LocalAsset {
            kind: AssetKind::Cover,
            language: Some("russian".into()),
            high_res: true,
            path: HostPath::new("<steam>/appcache/librarycache/cover.jpg"),
        }],
        remote_assets: vec![RemoteAsset {
            kind: AssetKind::Hero,
            url: "https://cdn.example/hero.jpg".into(),
            language: None,
            width: Some(1920),
            height: Some(1080),
        }],
        store_page: Some(StorePageRef {
            namespace: "ns0001".into(),
            item_id: Some("item0001".into()),
            app_name: Some(format!("App{app_id}")),
        }),
        store_art: None,
        cloud: CloudInfo {
            store_cloud: Some(true),
            ..CloudInfo::default()
        },
        flags: CopyFlags {
            anti_cheat: Some(false),
            parent: Some(ExternalId("1".into())),
        },
    }
}

/// A copy with nothing on disk and every optional field empty.
pub fn bare_copy(app_id: &str) -> CopyRecord {
    CopyRecord {
        external_id: ExternalId(app_id.into()),
        account: None,
        title: None,
        kind: AppKind::Unknown,
        install: InstallState::NotInstalled,
        save_roots: SaveRoots::default(),
        local_assets: vec![],
        remote_assets: vec![],
        store_page: None,
        store_art: None,
        cloud: CloudInfo::default(),
        flags: CopyFlags::default(),
    }
}

pub fn game_info(key_text: &str, title: &str) -> GameInfo {
    GameInfo {
        key: key(key_text),
        title: title.into(),
        ext: BTreeMap::from([("steam".into(), key_text.trim_start_matches("steam-").into())]),
    }
}

/// A vault in a temp folder.
pub struct TempVault {
    pub vault: Vault,
    pub dir: TempDir,
}

impl TempVault {
    pub fn new() -> TempVault {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open_or_create(&dir.path().join("vault")).unwrap();
        TempVault { vault, dir }
    }

    /// Indexes a snapshot of this vault the normal way.
    pub fn record(&self, s: &TempStore, manifest: &SnapshotManifest) {
        let vault = self.vault.id();
        let manifest = manifest.clone();
        s.write(move |w| w.record_snapshot(vault, &manifest, now()));
    }

    /// Takes a real snapshot of `files` (name, content). `busy` names
    /// files recorded as skipped because another program held them.
    pub fn snapshot(
        &self,
        game: &GameInfo,
        created_at: Timestamp,
        kind: SnapshotKind,
        files: &[(&str, &[u8])],
        busy: &[&str],
    ) -> SnapshotManifest {
        let root = RootToken::new("winAppData").unwrap();
        let mut writer = self
            .vault
            .begin_snapshot(NewSnapshot {
                game: game.clone(),
                device: Uuid::from_u128(0xd1a9),
                created_at,
                kind,
                session: Some(Uuid::now_v7()),
                parent: None,
                label: Some(format!("{kind:?}")),
                context: BTreeMap::from([("provider".into(), "steam".into())]),
                roots: BTreeMap::from([(
                    root.clone(),
                    RootInfo {
                        resolved: "<winAppData>".into(),
                    },
                )]),
            })
            .unwrap();
        for (name, content) in files {
            let mut content: &[u8] = content;
            writer
                .add_file(&root, RelPath::new(*name).unwrap(), &mut content, Some(1))
                .unwrap();
        }
        for name in busy {
            writer
                .skip(&root, RelPath::new(*name).unwrap(), SkipReason::Busy)
                .unwrap();
        }
        writer.finish().unwrap()
    }
}
