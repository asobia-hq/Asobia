//! Asobia's own downloads (protocol 1.15, feature `installs`), without Qt: the queue's
//! methods and its event, as the window needs them (`docs/spec/install.md`, "The window").
//!
//! ```text
//! load -> list(link): every job, and the state_seq it was taken at
//! events thread: install.changed -> news(): (seq, JobRow); applied when seq > the list's
//! Download -> daemon_link::install: {job} for a job of the queue, {} for Steam's dialog
//! menu, page -> update / repair / uninstall(policy); pause / resume / cancel(job)
//! ```
//!
//! Every word it passes on is a short machine word the window translates, never text from
//! the daemon; the window gets the jobs as one JSON array ([`to_json`]).

use asobia_rpc::Notification;
use asobia_rpc::error::looks_like_method_name;
use asobia_rpc::method::NoParams;
use asobia_rpc::methods::installs::{
    GameRepair, GameUninstall, GameUpdate, InstallChangedEvent, InstallJob, InstallPhase,
    InstallStage, InstallVerb, InstallsCancel, InstallsList, InstallsPause, InstallsResume,
    UninstallParams,
};
use asobia_rpc::methods::jobs::{JobId, JobRef};
use asobia_rpc::methods::{GameId, GameRef};

use crate::daemon_link::{Link, LinkError, supports_since};
use crate::launch_link::policy;

/// The hello feature of Asobia's own downloads.
pub const FEATURE_INSTALLS: &str = "installs";
/// Their minor version (1.15).
pub const INSTALLS_MINOR: u32 = 15;

/// Whether the daemon has the queue.
pub fn can_queue(link: &Link) -> bool {
    supports_since(link, INSTALLS_MINOR, FEATURE_INSTALLS)
}

/// One job as the window shows it. Words are the wire's (`install`, `running`, `saves`),
/// or `unknown` for one this window does not know.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobRow {
    pub job: String,
    pub game: String,
    pub verb: &'static str,
    pub state: &'static str,
    /// `saves` or `work` while it runs; empty otherwise.
    pub stage: &'static str,
    pub done: u64,
    /// 0 when not known.
    pub total: u64,
    /// Bytes a second, 0 when not measured.
    pub rate: u64,
    /// Seconds left, -1 when not known.
    pub eta: i64,
    /// The machine key of a failure; empty otherwise.
    pub error: String,
}

impl JobRow {
    /// Over: it will not change again.
    pub fn is_final(&self) -> bool {
        matches!(self.state, "done" | "failed" | "cancelled" | "unknown")
    }

    fn of(job: &InstallJob) -> Option<Self> {
        // An id or a game id the window cannot use as a plain word is not shown.
        let plain = |s: &str| {
            !s.is_empty() && s.len() <= 200 && s.chars().all(|c| !c.is_control() && c != '"')
        };
        if !plain(&job.job.0) || !plain(&job.game.0) {
            return None;
        }
        Some(Self {
            job: job.job.0.clone(),
            game: job.game.0.clone(),
            verb: match job.verb {
                InstallVerb::Install => "install",
                InstallVerb::Update => "update",
                InstallVerb::Repair => "repair",
                InstallVerb::Uninstall => "uninstall",
                InstallVerb::Unknown => "unknown",
            },
            state: match job.state {
                InstallPhase::Queued => "queued",
                InstallPhase::Running => "running",
                InstallPhase::Paused => "paused",
                InstallPhase::Held => "held",
                InstallPhase::Done => "done",
                InstallPhase::Failed => "failed",
                InstallPhase::Cancelled => "cancelled",
                InstallPhase::Unknown => "unknown",
            },
            stage: match (job.state, job.stage) {
                (InstallPhase::Running, Some(InstallStage::Saves)) => "saves",
                (InstallPhase::Running, _) => "work",
                _ => "",
            },
            done: job.done_bytes,
            total: job.total_bytes.unwrap_or(0),
            rate: job.rate_bps.unwrap_or(0),
            eta: job.eta_s.and_then(|s| i64::try_from(s).ok()).unwrap_or(-1),
            error: job
                .error
                .as_ref()
                .map(|e| {
                    if looks_like_method_name(&e.kind) {
                        e.kind.clone()
                    } else {
                        "rpc.bad_kind".to_owned()
                    }
                })
                .unwrap_or_default(),
        })
    }
}

/// The most jobs the window keeps listed (a daemon keeps a few; more is a broken one).
pub const MAX_JOBS: usize = 64;

/// `installs.list`: the jobs, and the `state_seq` they were taken at.
pub fn list(link: &Link) -> Result<(Vec<JobRow>, u64), LinkError> {
    let result = link
        .client
        .call::<InstallsList>(&NoParams {})
        .map_err(LinkError::Call)?;
    let rows = result
        .jobs
        .iter()
        .filter_map(JobRow::of)
        .take(MAX_JOBS)
        .collect();
    Ok((rows, result.state_seq))
}

/// The news in one event: `install.changed` with its `seq`.
pub fn news(event: &Notification) -> Option<(u64, JobRow)> {
    let changed = event.event::<InstallChangedEvent>()?.ok()?;
    JobRow::of(&changed.payload).map(|row| (changed.seq, row))
}

/// `game.update`, `game.repair` or `game.uninstall` (`verb`); `policy_word` is the copy of
/// the saves an uninstall demands (`required`, `allow_incomplete`, `skip`). The job's id.
pub fn act(link: &Link, verb: &str, game: &str, policy_word: &str) -> Result<String, LinkError> {
    let game_ref = GameRef {
        game: GameId(game.to_owned()),
    };
    let started = match verb {
        "update" => link.client.call::<GameUpdate>(&game_ref),
        "repair" => link.client.call::<GameRepair>(&game_ref),
        _ => link.client.call::<GameUninstall>(&UninstallParams {
            game: GameId(game.to_owned()),
            pre_snapshot: policy(policy_word),
        }),
    }
    .map_err(LinkError::Call)?;
    Ok(started.job.map(|j| j.0).unwrap_or_default())
}

/// `installs.pause`, `installs.resume` or `installs.cancel` (`action`).
pub fn control(link: &Link, action: &str, job: &str) -> Result<(), LinkError> {
    let job = JobRef {
        job: JobId(job.to_owned()),
    };
    match action {
        "pause" => link.client.call::<InstallsPause>(&job),
        "resume" => link.client.call::<InstallsResume>(&job),
        _ => link.client.call::<InstallsCancel>(&job),
    }
    .map(drop)
    .map_err(LinkError::Call)
}

/// Puts `row` into `rows` in place of the job's older row, or at the end; keeps at most
/// [`MAX_JOBS`] (the oldest finished ones go first).
pub fn merge(rows: &mut Vec<JobRow>, row: JobRow) {
    match rows.iter_mut().find(|r| r.job == row.job) {
        Some(old) => *old = row,
        None => rows.push(row),
    }
    while rows.len() > MAX_JOBS {
        match rows.iter().position(JobRow::is_final) {
            Some(i) => rows.remove(i),
            None => rows.remove(0),
        };
    }
}

/// The jobs as the JSON array the window reads.
pub fn to_json(rows: &[JobRow]) -> String {
    let jobs: Vec<serde_json::Value> = rows
        .iter()
        .map(|r| {
            serde_json::json!({
                "job": r.job, "game": r.game, "verb": r.verb, "state": r.state,
                "stage": r.stage, "done": r.done, "total": r.total, "rate": r.rate,
                "eta": r.eta, "error": r.error,
            })
        })
        .collect();
    serde_json::Value::Array(jobs).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use asobia_rpc::RpcError;
    use asobia_rpc::error::codes;

    fn job(id: &str, state: InstallPhase) -> InstallJob {
        InstallJob {
            job: JobId(id.into()),
            game: GameId("epic-x".into()),
            verb: InstallVerb::Install,
            state,
            stage: Some(InstallStage::Work),
            done_bytes: 10,
            total_bytes: Some(100),
            rate_bps: Some(5),
            eta_s: Some(18),
            error: None,
        }
    }

    #[test]
    fn rows_carry_only_plain_words_and_the_stage_only_while_it_runs() {
        let row = JobRow::of(&job("j1", InstallPhase::Running)).unwrap();
        assert_eq!(
            (row.verb, row.state, row.stage, row.total, row.eta),
            ("install", "running", "work", 100, 18)
        );
        let paused = JobRow::of(&job("j1", InstallPhase::Paused)).unwrap();
        assert_eq!(paused.stage, "");
        let mut failed = job("j2", InstallPhase::Failed);
        failed.error = Some(RpcError::new(codes::INSTALL_NO_SPACE));
        assert_eq!(JobRow::of(&failed).unwrap().error, "install.no_space");
        failed.error = Some(RpcError {
            kind: "<b>odd</b>".into(),
            ..RpcError::internal()
        });
        assert_eq!(JobRow::of(&failed).unwrap().error, "rpc.bad_kind");
        let mut quoted = job("a\"b", InstallPhase::Queued);
        assert!(JobRow::of(&quoted).is_none());
        quoted.job = JobId("ok".into());
        quoted.game = GameId(String::new());
        assert!(JobRow::of(&quoted).is_none());
    }

    #[test]
    fn a_merge_replaces_the_job_and_drops_the_oldest_finished_first() {
        let mut rows = Vec::new();
        merge(
            &mut rows,
            JobRow::of(&job("a", InstallPhase::Done)).unwrap(),
        );
        for n in 0..MAX_JOBS {
            merge(
                &mut rows,
                JobRow::of(&job(&format!("r{n}"), InstallPhase::Queued)).unwrap(),
            );
        }
        assert_eq!(rows.len(), MAX_JOBS);
        assert!(rows.iter().all(|r| r.job != "a"), "the finished one went");
        merge(
            &mut rows,
            JobRow::of(&job("r0", InstallPhase::Running)).unwrap(),
        );
        assert_eq!(rows.iter().filter(|r| r.job == "r0").count(), 1);
        let json: serde_json::Value = serde_json::from_str(&to_json(&rows[..1])).unwrap();
        assert_eq!(json[0]["state"], "running");
    }
}
