//! The loop test (architecture plan, section 10.2): the provider run
//! directly and through JSON must give the same answers, so nothing the
//! Epic provider does is out of reach for a plugin.

use asobia_api::fake_host::FakeHost;
use asobia_api::loopback::LoopbackProvider;
use asobia_api::{LibraryProvider, ScanRequest};

use super::{LAUNCHER, windows_host};
use crate::EpicProvider;

fn assert_same_answers(host: &FakeHost) {
    let direct = EpicProvider::default();
    let looped = LoopbackProvider::new(EpicProvider::default());
    assert_eq!(direct.descriptor(), looped.descriptor());
    assert_eq!(direct.health(host), looped.health(host));
    assert_eq!(direct.accounts(host), looped.accounts(host));
    for include_not_installed in [false, true] {
        let request = ScanRequest {
            include_not_installed,
        };
        assert_eq!(direct.scan(host, &request), looped.scan(host, &request));
    }
    if let Ok(report) = direct.scan(host, &ScanRequest::default()) {
        for copy in &report.copies {
            assert_eq!(
                direct.launch_plan(host, copy),
                looped.launch_plan(host, copy)
            );
        }
    }
}

#[test]
fn the_fake_epic_gives_the_same_answers_through_json() {
    let host = windows_host();
    assert_same_answers(&host);
    // Make sure the loop compared something real, not two empty answers.
    let looped = LoopbackProvider::new(EpicProvider::default());
    let report = looped.scan(&host, &ScanRequest::default()).unwrap();
    assert_eq!(report.copies.len(), 3);
    let game = &report.copies[0];
    let plan = looped.launch_plan(&host, game).unwrap();
    assert!(format!("{plan:?}").contains("com.epicgames.launcher"));
}

#[test]
fn the_same_when_things_are_missing_or_broken() {
    let mut host = windows_host();
    host.remove(LAUNCHER);
    host.remove(r"D:\Games\Thing");
    assert_same_answers(&host);
    let empty = FakeHost::new(asobia_api::HostOs::Windows);
    assert_same_answers(&empty);
}
