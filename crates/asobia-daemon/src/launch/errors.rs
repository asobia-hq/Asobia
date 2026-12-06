//! A launch's error as the protocol carries it: the pipeline's `LaunchError` (3001 to
//! 3014 and 3018, the same numbers and keys) and the two provider causes the window
//! words on their own (3015 not launchable, 3016 store not found). Params carry machine values
//! only, never a port's message (it is text for people, and the daemon sends none).

use asobia_api::{ClientRefusal, ProviderError};
use asobia_core::launch::LaunchError;
use asobia_launch_host::Gap;
use asobia_rpc::RpcError;
use asobia_rpc::error::codes;

/// `gap`: what the refused "before" snapshot would have missed (for
/// `launch.pre_snapshot_incomplete`).
pub fn rpc_error(error: &LaunchError, gap: Option<Gap>) -> RpcError {
    match error {
        LaunchError::AlreadyRunning => RpcError::new(codes::LAUNCH_ALREADY_RUNNING),
        LaunchError::NoPlan {
            cause: ProviderError::NotLaunchable,
        } => RpcError::new(codes::LAUNCH_NOT_LAUNCHABLE),
        LaunchError::NoPlan {
            cause: ProviderError::StoreNotFound,
        } => RpcError::new(codes::LAUNCH_STORE_NOT_FOUND),
        LaunchError::NoPlan { cause } => {
            RpcError::new(codes::LAUNCH_NO_PLAN).with("cause", cause.key())
        }
        LaunchError::UnsupportedPlan => RpcError::new(codes::LAUNCH_UNSUPPORTED_PLAN),
        LaunchError::PlanInvalid { what } => {
            RpcError::new(codes::LAUNCH_PLAN_INVALID).with("what", *what)
        }
        LaunchError::PlanChanged { what } => {
            RpcError::new(codes::LAUNCH_PLAN_CHANGED).with("what", *what)
        }
        LaunchError::Preflight { .. } => RpcError::new(codes::LAUNCH_PREFLIGHT_FAILED),
        LaunchError::UnknownSavePaths => RpcError::new(codes::LAUNCH_UNKNOWN_SAVE_PATHS),
        LaunchError::PreSnapshotIncomplete { snapshot } => {
            let gap = gap.unwrap_or_default();
            let error = RpcError::new(codes::LAUNCH_PRE_SNAPSHOT_INCOMPLETE)
                .with("missing", gap.missing)
                .with("too_many", gap.too_many);
            match snapshot {
                Some(id) => error.with("snapshot", id.to_string()),
                None => error,
            }
        }
        LaunchError::PreSnapshotFailed { .. } => RpcError::new(codes::LAUNCH_PRE_SNAPSHOT_FAILED),
        LaunchError::SessionStore { .. } => RpcError::new(codes::LAUNCH_SESSION_STORE_FAILED),
        LaunchError::SpawnFailed { .. } => RpcError::new(codes::LAUNCH_SPAWN_FAILED),
        LaunchError::NeedsElevation => RpcError::new(codes::LAUNCH_NEEDS_ELEVATION),
        LaunchError::GameNotSeen { client_started } => {
            RpcError::new(codes::LAUNCH_GAME_NOT_SEEN).with("client_started", *client_started)
        }
        LaunchError::StoreRefused { reason } => {
            RpcError::new(codes::LAUNCH_STORE_REFUSED).with("reason", refusal_word(*reason))
        }
        LaunchError::TrackingLost => RpcError::new(codes::LAUNCH_TRACKING_LOST),
        LaunchError::PostSnapshotFailed { .. } => RpcError::new(codes::LAUNCH_POST_SNAPSHOT_FAILED),
    }
}

/// The protocol's word for why the store's client refused (`launch.store_refused`).
fn refusal_word(reason: ClientRefusal) -> &'static str {
    match reason {
        ClientRefusal::NotOwned => "not_owned",
        ClientRefusal::NotInstalled => "not_installed",
        _ => "other",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every error of the pipeline, one of each.
    fn all() -> Vec<LaunchError> {
        let message = || "m".to_owned();
        vec![
            LaunchError::AlreadyRunning,
            LaunchError::NoPlan {
                cause: ProviderError::Unsupported,
            },
            LaunchError::UnsupportedPlan,
            LaunchError::PlanInvalid { what: "exe" },
            LaunchError::PlanChanged { what: "command" },
            LaunchError::Preflight { message: message() },
            LaunchError::UnknownSavePaths,
            LaunchError::PreSnapshotIncomplete { snapshot: None },
            LaunchError::PreSnapshotFailed { message: message() },
            LaunchError::SessionStore { message: message() },
            LaunchError::SpawnFailed { message: message() },
            LaunchError::NeedsElevation,
            LaunchError::GameNotSeen {
                client_started: true,
            },
            LaunchError::TrackingLost,
            LaunchError::PostSnapshotFailed { message: message() },
            LaunchError::StoreRefused {
                reason: ClientRefusal::NotOwned,
            },
        ]
    }

    #[test]
    fn the_pipelines_codes_and_keys_are_the_protocols() {
        for error in all() {
            let rpc = rpc_error(&error, None);
            assert_eq!(rpc.code, i64::from(error.code()), "{error:?}");
            assert_eq!(rpc.kind, error.key(), "{error:?}");
            assert!(
                codes::ALL
                    .iter()
                    .any(|c| c.code == rpc.code && c.kind == rpc.kind),
                "{error:?} is in the protocol's table"
            );
            // A port's message is text for people: it never travels.
            assert!(!rpc.params.values().any(|v| v == "m"), "{error:?}");
        }
    }

    #[test]
    fn two_provider_causes_get_codes_of_their_own() {
        let not_launchable = LaunchError::NoPlan {
            cause: ProviderError::NotLaunchable,
        };
        assert_eq!(
            rpc_error(&not_launchable, None).kind,
            "launch.not_launchable"
        );
        let no_store = LaunchError::NoPlan {
            cause: ProviderError::StoreNotFound,
        };
        assert_eq!(rpc_error(&no_store, None).kind, "launch.store_not_found");
        let other = rpc_error(
            &LaunchError::NoPlan {
                cause: ProviderError::Protocol,
            },
            None,
        );
        assert_eq!(
            (other.code, other.params["cause"].as_str()),
            (3002, Some("provider.protocol"))
        );
        let gap = Gap {
            missing: 3,
            too_many: false,
        };
        let incomplete = rpc_error(
            &LaunchError::PreSnapshotIncomplete { snapshot: None },
            Some(gap),
        );
        assert_eq!(incomplete.params["missing"], 3);
        assert_eq!(incomplete.params["too_many"], false);
        let refused = rpc_error(
            &LaunchError::StoreRefused {
                reason: ClientRefusal::NotOwned,
            },
            None,
        );
        assert_eq!(refused.params["reason"], "not_owned");
        let unseen = rpc_error(
            &LaunchError::GameNotSeen {
                client_started: true,
            },
            None,
        );
        assert_eq!(unseen.params["client_started"], true);
    }
}
