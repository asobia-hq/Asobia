//! The loop test (architecture plan, section 10.2): the provider run
//! directly and through JSON must give the same answers, so nothing the
//! Steam provider does is out of reach for a plugin.

use asobia_api::fake_host::FakeHost;
use asobia_api::loopback::LoopbackProvider;
use asobia_api::{HostOs, LibraryProvider, ScanRequest};

use super::{STEAM, windows_host, windows_host_with_shards};
use crate::SteamProvider;

fn assert_same_answers(host: &FakeHost) {
    let direct = SteamProvider::default();
    let looped = LoopbackProvider::new(SteamProvider::default());
    assert_eq!(direct.descriptor(), looped.descriptor());
    assert_eq!(direct.health(host), looped.health(host));
    assert_eq!(direct.accounts(host), looped.accounts(host));
    for include_not_installed in [false, true] {
        let request = ScanRequest {
            include_not_installed,
        };
        assert_eq!(direct.scan(host, &request), looped.scan(host, &request));
    }
    assert_eq!(direct.playtime(host), looped.playtime(host));
}

#[test]
fn the_fake_steam_gives_the_same_answers_through_json() {
    let host = windows_host();
    assert_same_answers(&host);
    // Make sure the loop compared something real, not two empty answers.
    let looped = LoopbackProvider::new(SteamProvider::default());
    assert_eq!(
        looped
            .scan(&host, &ScanRequest::default())
            .unwrap()
            .copies
            .len(),
        6
    );
}

#[test]
fn errors_and_broken_files_give_the_same_answers_through_json() {
    assert_same_answers(&FakeHost::new(HostOs::Windows));
    assert_same_answers(&FakeHost::new(HostOs::Linux));

    let mut broken = windows_host();
    broken.add_file(
        &format!(r"{STEAM}\appcache\appinfo.vdf"),
        b"garbage".to_vec(),
    );
    broken.add_file(
        &format!(r"{STEAM}\steamapps\libraryfolders.vdf"),
        b"}".to_vec(),
    );
    broken.deny(&format!(r"{STEAM}\userdata"));
    assert_same_answers(&broken);
}

#[test]
fn appinfo_shards_give_the_same_answers_through_json() {
    let mut host = windows_host_with_shards();
    assert_same_answers(&host);
    // A broken shard and a refused one.
    host.add_file(
        &format!(r"{STEAM}\appcache\appinfo\appinfo_00.vdf"),
        b"garbage".to_vec(),
    );
    host.deny(&format!(r"{STEAM}\appcache\appinfo\appinfo_01.vdf"));
    assert_same_answers(&host);
}
