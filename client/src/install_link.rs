//! Asobia's own downloads (protocol 1.15, feature `installs`), without Qt: the queue's
//! methods and its event, as the window needs them (`docs/spec/install.md`, "The window").
//!
//! ```text
//! load -> list(link): every job, and the state_seq it was taken at (tried again a few
//!         times; a listing that never comes lets the news through over what was known)
//! events thread: install.changed -> news(): (seq, JobRow); applied when seq > the list's
//!         (`Jobs`: only the newest listing asked for applies); events dropped -> list again
//! Download -> daemon_link::install: {job} for a job of the queue, {} for Steam's dialog
//! menu, page -> update / repair / uninstall(policy); pause / resume / cancel(job)
//! Download dialog (draft, feature `install_plan`) -> plan(game, disk?, pick?) -> its JSON;
//!         Download in it -> start(game, plan token) -> the job
//! ```
//!
//! Every word it passes on is a short machine word the window translates, never text from
//! the daemon; the window gets the jobs as one JSON array ([`to_json`]).

use asobia_rpc::Notification;
use asobia_rpc::error::looks_like_method_name;
use asobia_rpc::method::NoParams;
use asobia_rpc::methods::install_plan::{
    self, InstallPlan, InstallsPlan, InstallsStart, PlanParams, PlanSaves, StartParams,
};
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

/// Whether the daemon answers the Download dialog's questions (`installs.plan`, draft).
pub fn can_plan(link: &Link) -> bool {
    can_queue(link) && supports_since(link, INSTALLS_MINOR, install_plan::FEATURE)
}

/// `installs.plan`: what a download of `game` takes and where it could go, as the JSON the
/// dialog reads (see [`plan_json`]). `disk` "" for the daemon's choice.
pub fn plan(link: &Link, game: &str, disk: &str, pick_folder: bool) -> Result<String, LinkError> {
    let params = PlanParams {
        game: GameId(game.to_owned()),
        disk: (!disk.is_empty()).then(|| disk.to_owned()),
        pick_folder,
    };
    // The daemon's folder dialog waits for the user inside the call: longer than a call's
    // usual wait, so a user who looks around for a while does not meet a timeout.
    let wait = if pick_folder {
        PICK_FOLDER_WAIT
    } else {
        asobia_rpc::client::DEFAULT_TIMEOUT
    };
    let plan = link
        .client
        .start::<InstallsPlan>(&params)
        .and_then(|pending| pending.wait(wait))
        .map_err(LinkError::Call)?;
    Ok(plan_json(&plan))
}

/// How long `installs.plan` with `pick_folder` waits: the user picks a folder meanwhile.
const PICK_FOLDER_WAIT: std::time::Duration = std::time::Duration::from_secs(15 * 60);

/// `installs.start`: the download the plan (its token) described. The job's id.
pub fn start(link: &Link, game: &str, plan: &str) -> Result<String, LinkError> {
    let started = link
        .client
        .call::<InstallsStart>(&StartParams {
            game: GameId(game.to_owned()),
            plan: plan.to_owned(),
        })
        .map_err(LinkError::Call)?;
    Ok(started.job.map(|j| j.0).unwrap_or_default())
}

/// The most disks the dialog lists (a computer has a handful; more is a broken daemon).
pub const MAX_DISKS: usize = 26;

/// A plan as the dialog reads it: `{plan, download, onDisk, disks: [{id, name, free,
/// total}], disk, folder, refused, canPick, saves, windowsParts, accounts}`; sizes -1 when
/// not known. Only plain words pass: a disk without a usable id is left out, a name or a
/// folder with control characters reads as "", a reason that is not a short word as
/// `other`.
pub fn plan_json(plan: &InstallPlan) -> String {
    let id_ok =
        |s: &str| (1..=8).contains(&s.len()) && s.chars().all(|c| c.is_ascii_alphanumeric());
    let text = |s: &str, max: usize| {
        if s.chars().count() <= max && s.chars().all(|c| !c.is_control()) {
            s.to_owned()
        } else {
            String::new()
        }
    };
    // Sizes as JSON numbers (the window's are doubles): exact up to 2^53 bytes.
    let size = |n: Option<u64>| n.map_or(-1.0, |n| n as f64);
    let disks: Vec<serde_json::Value> = plan
        .disks
        .iter()
        .filter(|d| id_ok(&d.id))
        .take(MAX_DISKS)
        .map(|d| {
            serde_json::json!({
                "id": d.id, "name": text(&d.name, 64),
                "free": d.free_bytes as f64, "total": d.total_bytes as f64,
            })
        })
        .collect();
    let refused = plan.folder_refused.as_deref().map(|w| {
        if (1..=32).contains(&w.len()) && w.chars().all(|c| c.is_ascii_lowercase() || c == '_') {
            w.to_owned()
        } else {
            "other".to_owned()
        }
    });
    let accounts: Vec<String> = plan
        .accounts
        .iter()
        .take(16)
        .map(|a| text(a, 64))
        .filter(|a| !a.is_empty())
        .collect();
    serde_json::json!({
        "plan": text(&plan.plan, 200),
        "download": size(plan.download_bytes),
        "onDisk": size(plan.disk_bytes),
        "disks": disks,
        "disk": if id_ok(&plan.disk) { plan.disk.clone() } else { String::new() },
        "folder": text(&plan.folder, 260),
        "refused": refused.unwrap_or_default(),
        "canPick": plan.can_pick_folder,
        "saves": match plan.saves {
            PlanSaves::Known => "known",
            PlanSaves::Later => "later",
            PlanSaves::Unknown => "unknown",
        },
        "windowsParts": plan.windows_parts,
        "accounts": accounts,
    })
    .to_string()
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
    /// An uninstall whose files already go: no pause, no cancel.
    pub files_going: bool,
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
            files_going: job.files_going
                && !matches!(
                    job.state,
                    InstallPhase::Done
                        | InstallPhase::Failed
                        | InstallPhase::Cancelled
                        | InstallPhase::Unknown
                ),
        })
    }
}

/// The window's copy of the queue on one connection: a listing, and the news over it.
/// Only the newest listing asked for applies (two loads in a row must not leave the older
/// one on top); news that come before it wait, and apply over it when they are newer.
#[derive(Debug, Default)]
pub struct Jobs {
    rows: Vec<JobRow>,
    /// The `state_seq` of the listing applied: only newer news apply.
    seq: u64,
    /// A listing applied (or the newest one failed for good): news apply as they come.
    listed: bool,
    /// News that came before the listing.
    early: Vec<(u64, JobRow)>,
    /// The number of the newest listing asked for.
    asked: u64,
}

impl Jobs {
    pub fn rows(&self) -> &[JobRow] {
        &self.rows
    }

    /// A new listing is asked for: news wait for it. Its number, for [`Jobs::listed`].
    pub fn ask(&mut self) -> u64 {
        self.asked = self.asked.wrapping_add(1);
        self.listed = false;
        self.asked
    }

    /// Listing `asked` came. True when it applied (the newest one asked for).
    pub fn listed(&mut self, asked: u64, rows: Vec<JobRow>, seq: u64) -> bool {
        if asked != self.asked {
            return false;
        }
        self.rows = rows;
        self.seq = seq;
        self.listed = true;
        self.apply_early();
        true
    }

    /// Listing `asked` never came (tried a few times): what was known stays, the news
    /// that waited apply over it, and the next ones as they come. True when that changed
    /// anything.
    pub fn list_failed(&mut self, asked: u64) -> bool {
        if asked != self.asked || self.listed {
            return false;
        }
        self.listed = true;
        self.apply_early();
        true
    }

    /// One `install.changed`. True when the rows changed.
    pub fn news(&mut self, seq: u64, row: JobRow) -> bool {
        if !self.listed {
            // The newest news are the ones worth keeping.
            if self.early.len() >= MAX_JOBS * 4 {
                self.early.remove(0);
            }
            self.early.push((seq, row));
            return false;
        }
        if seq <= self.seq {
            return false;
        }
        merge(&mut self.rows, row);
        true
    }

    /// A daemon without the queue: no job at all.
    pub fn clear(&mut self) {
        *self = Self {
            asked: self.asked,
            ..Self::default()
        };
    }

    fn apply_early(&mut self) {
        for (news_seq, row) in std::mem::take(&mut self.early) {
            if news_seq > self.seq {
                merge(&mut self.rows, row);
            }
        }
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
                "eta": r.eta, "error": r.error, "going": r.files_going,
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
            files_going: false,
        }
    }

    fn row(id: &str, state: InstallPhase) -> JobRow {
        JobRow::of(&job(id, state)).unwrap()
    }

    #[test]
    fn only_the_newest_listing_asked_for_applies() {
        let mut jobs = Jobs::default();
        let first = jobs.ask();
        let second = jobs.ask();
        assert!(jobs.listed(second, vec![row("a", InstallPhase::Running)], 10));
        // A news after the newer listing: the job ended.
        assert!(jobs.news(11, row("a", InstallPhase::Done)));
        // The older listing lands late: it must not bring back the old state.
        assert!(!jobs.listed(first, vec![row("a", InstallPhase::Running)], 5));
        assert_eq!(jobs.rows()[0].state, "done");
    }

    #[test]
    fn a_listing_that_never_comes_lets_the_news_through() {
        let mut jobs = Jobs::default();
        let asked = jobs.ask();
        assert!(
            !jobs.news(3, row("a", InstallPhase::Running)),
            "waits for the listing"
        );
        assert!(jobs.rows().is_empty());
        assert!(jobs.list_failed(asked));
        assert_eq!(jobs.rows()[0].state, "running");
        assert!(jobs.news(4, row("a", InstallPhase::Done)));
        assert_eq!(jobs.rows()[0].state, "done");
        // A listing asked again later applies as usual.
        let again = jobs.ask();
        assert!(jobs.listed(again, Vec::new(), 9));
        assert!(jobs.rows().is_empty());
        assert!(
            !jobs.news(8, row("a", InstallPhase::Running)),
            "older than the listing"
        );
    }

    #[test]
    fn files_that_go_are_told_only_while_the_job_is_on_its_way() {
        let mut going = job("u", InstallPhase::Running);
        going.files_going = true;
        assert!(JobRow::of(&going).unwrap().files_going);
        going.state = InstallPhase::Done;
        assert!(!JobRow::of(&going).unwrap().files_going);
        let json: serde_json::Value =
            serde_json::from_str(&to_json(&[row("a", InstallPhase::Queued)])).unwrap();
        assert_eq!(json[0]["going"], false);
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
    fn a_plan_passes_only_plain_words_to_the_dialog() {
        use asobia_rpc::methods::install_plan::PlanDisk;
        let plan = InstallPlan {
            plan: "p-1".into(),
            download_bytes: Some(10),
            disk_bytes: None,
            disks: vec![
                PlanDisk {
                    id: "D".into(),
                    name: "Games".into(),
                    free_bytes: 5,
                    total_bytes: 9,
                },
                PlanDisk {
                    id: "C:\\".into(),
                    ..PlanDisk::default()
                },
                PlanDisk {
                    id: "E".into(),
                    name: "a\u{7}b".into(),
                    ..PlanDisk::default()
                },
            ],
            disk: "D".into(),
            folder: "Games\\Zinnia Falls".into(),
            folder_refused: Some("<b>system</b>".into()),
            can_pick_folder: true,
            saves: PlanSaves::Known,
            windows_parts: true,
            accounts: vec!["Kitsune".into(), "\u{1b}[31m".into()],
        };
        let json: serde_json::Value = serde_json::from_str(&plan_json(&plan)).unwrap();
        assert_eq!(json["download"], 10.0);
        assert_eq!(json["onDisk"], -1.0);
        assert_eq!(
            json["disks"].as_array().unwrap().len(),
            2,
            "the bad id is left out"
        );
        assert_eq!(
            json["disks"][1]["name"], "",
            "control characters read as no name"
        );
        assert_eq!(json["folder"], "Games\\Zinnia Falls");
        assert_eq!(json["refused"], "other");
        assert_eq!(json["saves"], "known");
        assert_eq!(json["accounts"], serde_json::json!(["Kitsune"]));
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
