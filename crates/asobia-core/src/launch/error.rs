//! Why a launch failed, as stable codes in the 3xxx range of the protocol
//! (`docs/spec/ipc.md`: 3xxx is launch).

use asobia_api::{ClientRefusal, ProviderError};
use uuid::Uuid;

/// Why a launch ended in `failed`. Messages come from ports and never hold
/// a path.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LaunchError {
    /// The game runs already, or another launch of it holds its lock.
    #[error("the game is already running")]
    AlreadyRunning,
    /// The provider gave no plan.
    #[error("the provider has no way to launch this game: {cause}")]
    NoPlan { cause: ProviderError },
    /// The plan has a step or a tracking kind this build cannot run, or
    /// not exactly one step.
    #[error("the launch plan is not one this version can run")]
    UnsupportedPlan,
    /// The plan names a path the core will not run or watch: not a local
    /// absolute path (a network share, a device path, a relative or
    /// drive-relative path), a drive root as a program or a folder to
    /// watch, or folder tracking with no usable folder. `what` says which
    /// part (`exe`, `cwd`, `client`, `tracking dir`).
    #[error("the launch plan names a path that cannot be used: {what}")]
    PlanInvalid { what: &'static str },
    /// What the plan was admitted from changed between the check and the start (the
    /// store's files now name another command or folder). `what` says which part.
    /// Nothing was started; planning again is safe.
    #[error("the game's launch changed while it was being prepared: {what}")]
    PlanChanged { what: &'static str },
    /// A check before the launch could not be made (the process list, the
    /// launch lock).
    #[error("could not check the game before launching: {message}")]
    Preflight { message: String },
    /// Asobia does not know where the game keeps its saves, and launching
    /// without a snapshot was not asked for.
    #[error("the save folders of this game are unknown; launch without a snapshot to go on")]
    UnknownSavePaths,
    /// The "before" snapshot would be, or is, incomplete. A snapshot that
    /// was written anyway is kept and named.
    #[error("the snapshot before the launch is incomplete")]
    PreSnapshotIncomplete { snapshot: Option<Uuid> },
    /// The "before" snapshot failed. Nothing was started.
    #[error("the snapshot before the launch failed: {message}")]
    PreSnapshotFailed { message: String },
    /// The session could not be opened. Nothing was started.
    #[error("the play session could not be recorded: {message}")]
    SessionStore { message: String },
    /// The step failed to start.
    #[error("the game could not be started: {message}")]
    SpawnFailed { message: String },
    /// The program asks for administrator rights.
    #[error("the game asks for administrator rights")]
    NeedsElevation,
    /// The store client was asked, but no game process showed up in time.
    /// `client_started`: the client said it started the game (it may run
    /// from outside its folders, or have closed at once).
    #[error("the game did not show up")]
    GameNotSeen { client_started: bool },
    /// The store client said it will not start the game (the account
    /// signed in to it does not own it, say). Nothing was started.
    #[error("the store client refused to start the game")]
    StoreRefused { reason: ClientRefusal },
    /// Looking at processes kept failing; the game may still run.
    #[error("lost track of the game")]
    TrackingLost,
    /// The "after" snapshot failed. The game's files are as it left them,
    /// and the "before" snapshot is intact.
    #[error("the snapshot after the session failed: {message}")]
    PostSnapshotFailed { message: String },
}

impl LaunchError {
    /// The numeric code for the protocol's error object.
    pub fn code(&self) -> i32 {
        match self {
            LaunchError::AlreadyRunning => 3001,
            LaunchError::NoPlan { .. } => 3002,
            LaunchError::UnsupportedPlan => 3003,
            LaunchError::Preflight { .. } => 3004,
            LaunchError::UnknownSavePaths => 3005,
            LaunchError::PreSnapshotIncomplete { .. } => 3006,
            LaunchError::PreSnapshotFailed { .. } => 3007,
            LaunchError::SessionStore { .. } => 3008,
            LaunchError::SpawnFailed { .. } => 3009,
            LaunchError::NeedsElevation => 3010,
            LaunchError::GameNotSeen { .. } => 3011,
            LaunchError::TrackingLost => 3012,
            LaunchError::PostSnapshotFailed { .. } => 3013,
            LaunchError::PlanInvalid { .. } => 3014,
            LaunchError::StoreRefused { .. } => 3018,
            LaunchError::PlanChanged { .. } => 3019,
        }
    }

    /// The stable machine key, also the translation key.
    pub fn key(&self) -> &'static str {
        match self {
            LaunchError::AlreadyRunning => "launch.already_running",
            LaunchError::NoPlan { .. } => "launch.no_plan",
            LaunchError::UnsupportedPlan => "launch.unsupported_plan",
            LaunchError::Preflight { .. } => "launch.preflight_failed",
            LaunchError::UnknownSavePaths => "launch.unknown_save_paths",
            LaunchError::PreSnapshotIncomplete { .. } => "launch.pre_snapshot_incomplete",
            LaunchError::PreSnapshotFailed { .. } => "launch.pre_snapshot_failed",
            LaunchError::SessionStore { .. } => "launch.session_store_failed",
            LaunchError::SpawnFailed { .. } => "launch.spawn_failed",
            LaunchError::NeedsElevation => "launch.needs_elevation",
            LaunchError::GameNotSeen { .. } => "launch.game_not_seen",
            LaunchError::TrackingLost => "launch.tracking_lost",
            LaunchError::PostSnapshotFailed { .. } => "launch.post_snapshot_failed",
            LaunchError::PlanInvalid { .. } => "launch.plan_invalid",
            LaunchError::StoreRefused { .. } => "launch.store_refused",
            LaunchError::PlanChanged { .. } => "launch.plan_changed",
        }
    }

    /// Whether the game may have been started when this error happened.
    /// Every error before the step ran means nothing was started.
    pub fn game_was_started(&self) -> bool {
        matches!(
            self,
            LaunchError::GameNotSeen { .. }
                | LaunchError::TrackingLost
                | LaunchError::PostSnapshotFailed { .. }
        )
    }
}
