//! The launch plan on the fake Steam. Nothing is ever started: the plan is
//! plain data.

use asobia_api::fake_host::FakeHost;
use asobia_api::loopback::LoopbackProvider;
use asobia_api::{
    CopyRecord, ExternalId, HostOs, HostPath, InstallState, LaunchStep, LibraryProvider,
    ProviderError, ScanRequest, TrackingHint,
};

use super::{STEAM, windows_host};
use crate::SteamProvider;

fn host_with_client() -> FakeHost {
    let mut host = windows_host();
    host.add_file(&format!(r"{STEAM}\steam.exe"), b"MZ".to_vec());
    host
}

fn copy_of(host: &FakeHost, id: &str) -> CopyRecord {
    SteamProvider::default()
        .scan(host, &ScanRequest::default())
        .unwrap()
        .copies
        .into_iter()
        .find(|c| c.external_id.0 == id)
        .unwrap_or_else(|| panic!("no copy {id}"))
}

#[test]
fn an_installed_game_is_started_by_steam_and_followed_by_its_folder() {
    let host = host_with_client();
    let ten = copy_of(&host, "10");
    let plan = SteamProvider::default().launch_plan(&host, &ten).unwrap();
    let [LaunchStep::ClientCommand { client, args }] = plan.steps.as_slice() else {
        panic!("not one client command: {:?}", plan.steps);
    };
    // The registry spells the Steam folder in lower case.
    assert_eq!(
        client.comparison_key(HostOs::Windows),
        HostPath::new(format!(r"{STEAM}\steam.exe")).comparison_key(HostOs::Windows)
    );
    assert_eq!(args, &["-silent", "steam://rungameid/10"]);
    let InstallState::Installed(install) = &ten.install else {
        panic!("game 10 is installed in the fixtures");
    };
    assert_eq!(
        plan.tracking,
        TrackingHint::InstallDir {
            dirs: vec![install.dir.clone()],
            exclude: Vec::new(),
        }
    );
    assert!(plan.expect.client_may_prompt);
    assert!(plan.expect.start_timeout_secs >= 60);
}

#[test]
fn what_cannot_be_launched_is_refused() {
    let host = host_with_client();
    let steam = SteamProvider::default();
    // Updating (StateFlags 1026): Steam would update, not start.
    let updating = copy_of(&host, "40");
    assert_eq!(
        steam.launch_plan(&host, &updating),
        Err(ProviderError::NotLaunchable)
    );
    // An id that is not one strict Steam id never reaches Steam's command
    // line, whatever else it says.
    let ten = copy_of(&host, "10");
    for odd in ["10 -shutdown", "+10", "010", "0", "", "10/../20", "x"] {
        let mut copy = ten.clone();
        copy.external_id = ExternalId(odd.to_owned());
        assert_eq!(
            steam.launch_plan(&host, &copy),
            Err(ProviderError::NotLaunchable),
            "{odd:?}"
        );
    }
    // An install folder that is not a local path is never handed over.
    let mut shared = ten.clone();
    if let InstallState::Installed(install) = &mut shared.install {
        install.dir = HostPath::new(r"\\server\share\Game");
    }
    assert_eq!(
        steam.launch_plan(&host, &shared),
        Err(ProviderError::NotLaunchable)
    );
}

#[test]
fn without_the_steam_program_there_is_no_plan() {
    let host = windows_host();
    let ten = copy_of(&host, "10");
    assert_eq!(
        SteamProvider::default().launch_plan(&host, &ten),
        Err(ProviderError::StoreNotFound)
    );
    let nowhere = FakeHost::new(HostOs::Windows);
    assert_eq!(
        SteamProvider::default().launch_plan(&nowhere, &ten),
        Err(ProviderError::StoreNotFound)
    );
}

#[test]
fn the_plan_is_the_same_through_json() {
    let host = host_with_client();
    let looped = LoopbackProvider::new(SteamProvider::default());
    for id in ["10", "40"] {
        let copy = copy_of(&host, id);
        assert_eq!(
            SteamProvider::default().launch_plan(&host, &copy),
            looped.launch_plan(&host, &copy),
            "{id}"
        );
    }
    assert!(looped.launch_plan(&host, &copy_of(&host, "10")).is_ok());
}
