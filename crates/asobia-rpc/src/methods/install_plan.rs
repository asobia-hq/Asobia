//! The Download dialog's questions (draft, feature `install_plan`): what a download of a game
//! would take and where it could go, then the download from that answer. Only the window's
//! fake daemon answers them so far; a daemon without the feature leaves the window's
//! Download as it was (`game.install`, the engine's own folder).
//!
//! ```text
//! installs.plan {game, disk?, pick_folder?} -> InstallPlan   (pick_folder: the daemon asks
//!                                              the user for a folder in its own dialog; the
//!                                              window never sees a path it could pass back)
//! installs.start {game, plan}               -> {job}         (the plan's token: the disk and
//!                                              the folder the plan named; a plan the daemon
//!                                              no longer holds is `rpc.invalid_params`)
//! ```
//!
//! A download started again (`game.install` after it waited for the network switch,
//! `installs.plan` without a disk) goes on on the disk and in the folder of the game's last
//! download, where what was downloaded stays.
//!
//! Sizes count only what the download takes now (what is downloaded already is left out).
//! A disk without room for the game is listed, not chosen. A folder the daemon will not
//! install into says why in `folder_refused`, and the plan cannot start then.

use serde::{Deserialize, Serialize};

use super::GameId;
use super::installs::InstallStarted;
use crate::method::Method;

/// The hello feature of these two methods.
pub const FEATURE: &str = "install_plan";

/// What a download of a game takes and where it could go. Errors: `library.unknown_game`,
/// `library.not_installable`, `install.game_busy`.
pub struct InstallsPlan;

impl Method for InstallsPlan {
    const NAME: &'static str = "installs.plan";
    type Params = PlanParams;
    type Result = InstallPlan;
}

/// Starts the download a plan described. Errors: those of `game.install`, and
/// `rpc.invalid_params` for a plan the daemon no longer holds (plan again).
pub struct InstallsStart;

impl Method for InstallsStart {
    const NAME: &'static str = "installs.start";
    type Params = StartParams;
    type Result = InstallStarted;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanParams {
    pub game: GameId,
    /// The disk the user chose (`PlanDisk::id`); missing: the daemon's choice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk: Option<String>,
    /// Ask the user for a folder first (the daemon's own folder dialog). Cancelled there:
    /// the plan as it was.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pick_folder: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartParams {
    pub game: GameId,
    /// `InstallPlan::plan`.
    pub plan: String,
}

/// One disk the game could go to.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanDisk {
    /// Stable for the plan: the drive letter on Windows ("D").
    pub id: String,
    /// The volume's own name, as its owner named it ("" for none).
    #[serde(default)]
    pub name: String,
    pub free_bytes: u64,
    pub total_bytes: u64,
}

/// Where the saves of the game will be known from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanSaves {
    /// Known already: a copy before every launch.
    Known,
    /// Found once the game is on the disk.
    #[default]
    Later,
    /// Anything a newer daemon says.
    #[serde(other)]
    Unknown,
}

/// The daemon's answer to `installs.plan`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallPlan {
    /// The token `installs.start` takes: this plan, as the daemon holds it.
    pub plan: String,
    /// What is downloaded; `None` while the store did not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_bytes: Option<u64>,
    /// What the game takes on the disk once installed; `None` while not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_bytes: Option<u64>,
    /// Every disk the game could go to, the system's first.
    #[serde(default)]
    pub disks: Vec<PlanDisk>,
    /// The disk this plan installs to (`PlanDisk::id`).
    pub disk: String,
    /// The game's folder from the disk's root, with `\` between names ("Games\Zinnia
    /// Falls"): for the user to read, never a path the window uses.
    pub folder: String,
    /// Why the daemon will not install into the folder (a short word: `system`, `store`,
    /// `asobia`, `not_writable`); `None` when it will.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder_refused: Option<String>,
    /// Whether the daemon can ask the user for another folder (`pick_folder`).
    #[serde(default)]
    pub can_pick_folder: bool,
    #[serde(default)]
    pub saves: PlanSaves,
    /// The game needs parts of Windows installed with it (Windows may ask the user).
    #[serde(default)]
    pub windows_parts: bool,
    /// The names of the store accounts it downloads from, when two or more own it (the
    /// first one is used).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accounts: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_plan_reads_with_what_a_newer_daemon_adds_and_without_what_it_leaves_out() {
        let plan: InstallPlan = serde_json::from_value(json!({
            "plan": "p1", "disk": "D", "folder": "Games\\X", "saves": "somewhere_new",
            "future_field": 1
        }))
        .unwrap();
        assert_eq!(plan.saves, PlanSaves::Unknown);
        assert!(plan.disks.is_empty() && plan.download_bytes.is_none());
        assert!(!plan.windows_parts && !plan.can_pick_folder);
        let params = PlanParams {
            game: GameId("epic-x".into()),
            disk: None,
            pick_folder: false,
        };
        assert_eq!(
            serde_json::to_value(&params).unwrap(),
            json!({"game": "epic-x"})
        );
    }
}
