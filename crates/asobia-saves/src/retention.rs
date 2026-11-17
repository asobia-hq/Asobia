//! Retention: which snapshots of a game are still worth keeping.
//!
//! [`decide`] is a pure function: the facts of one game's snapshots and a
//! [`RetentionPolicy`] in, a [`Verdict`] for each snapshot out. It never
//! reads the clock; `now` is passed in. [`Vault::apply_retention`] runs it
//! for every game and moves dropped manifests into the quarantine. It
//! never deletes a manifest (invariant 8, and the rules in
//! `docs/spec/retention-and-gc.md`).
//!
//! The rules, in the order their reasons are reported:
//!
//! | Reason | Kept when |
//! |---|---|
//! | `UnfinishedRestore` | a pending or abandoned restore journal names it (set by [`Vault::plan_retention`], not by [`decide`]) |
//! | `Pinned` | the snapshot has a pin |
//! | `Manual` | the user took it by hand |
//! | `UnknownKind` | its kind comes from a newer Asobia |
//! | `FutureDated` | it is dated after `now` (a clock was wrong somewhere) |
//! | `RecentPreRestore` | a `pre_restore` younger than `pre_restore_days` |
//! | `Newest` | the newest snapshot of the game, of any kind |
//! | `NewestComplete` | the newest complete snapshot |
//! | `LastPreRestore` | one of the `keep_pre_restore` newest `pre_restore` snapshots, and always the newest |
//! | `LastN` | one of the `keep_last` newest automatic snapshots |
//! | `Daily` | the best automatic one of its UTC day, `daily_days` back |
//! | `Weekly` | the best automatic one of its week, `weekly_weeks` back |

use std::collections::BTreeMap;

use jiff::Timestamp;
use uuid::Uuid;

use crate::error::SavesError;
use crate::fs::Fs;
use crate::manifest::SnapshotKind;
use crate::names::GameKey;
use crate::vault::{ManifestRef, TrashBatch, Vault};

const SECONDS_PER_DAY: i64 = 86_400;

/// How many snapshots to keep. The defaults are decision D17 of the plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetentionPolicy {
    /// The newest automatic snapshots of a game kept no matter how old.
    pub keep_last: usize,
    /// The best snapshot of each UTC day is kept for this many days
    /// (today included).
    pub daily_days: u32,
    /// The best snapshot of each week (Monday to Sunday, UTC) is kept for
    /// this many weeks (this week included).
    pub weekly_weeks: u32,
    /// `pre_restore` snapshots younger than this many days are kept.
    pub pre_restore_days: u32,
    /// The newest `pre_restore` snapshots kept whatever their age. A floor
    /// under `pre_restore_days`: with the clock set far ahead, every
    /// `pre_restore` would look old, and the way back from the last
    /// restores would be dropped. Never fewer than 1: a value of 0 still
    /// keeps the newest one, so "undo the last restore" always works.
    pub keep_pre_restore: usize,
}

impl Default for RetentionPolicy {
    fn default() -> Self {
        Self {
            keep_last: 10,
            daily_days: 14,
            weekly_weeks: 8,
            pre_restore_days: 30,
            keep_pre_restore: 3,
        }
    }
}

/// What retention needs to know about one snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SnapshotFacts {
    pub created_at: Timestamp,
    pub kind: SnapshotKind,
    pub complete: bool,
    pub pinned: bool,
}

/// Why a snapshot is kept. When several reasons apply, the first in this
/// list is reported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeepReason {
    /// An unfinished restore names it (as its target or its `pre_restore`
    /// snapshot): a pending journal, or an abandoned one the user has not
    /// forgotten yet. Set by [`Vault::plan_retention`], which reads the
    /// journals; [`decide`] never gives it.
    UnfinishedRestore,
    Pinned,
    Manual,
    UnknownKind,
    FutureDated,
    RecentPreRestore,
    Newest,
    NewestComplete,
    LastPreRestore,
    LastN,
    Daily,
    Weekly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Keep(KeepReason),
    Drop,
}

/// Decides, for each snapshot of one game, whether to keep it. The result
/// is in the same order as `snapshots`.
///
/// Snapshots with the same `created_at` are told apart by their position:
/// a later one counts as newer. [`Vault::plan_retention`] passes them in
/// file name order, which is time order.
pub fn decide(
    snapshots: &[SnapshotFacts],
    policy: &RetentionPolicy,
    now: Timestamp,
) -> Vec<Verdict> {
    let mut reasons: Vec<Option<KeepReason>> = snapshots
        .iter()
        .map(|s| protection(s, policy, now))
        .collect();
    // The first reason given to a snapshot wins; later ones are ignored.
    let mut keep = |index: usize, reason| {
        reasons[index].get_or_insert(reason);
    };

    let by_age = newest_first(snapshots);
    if let Some(&newest) = by_age.first() {
        keep(newest, KeepReason::Newest);
    }
    if let Some(&complete) = by_age.iter().find(|&&i| snapshots[i].complete) {
        keep(complete, KeepReason::NewestComplete);
    }
    let pre_restore = by_age
        .iter()
        .filter(|&&i| snapshots[i].kind == SnapshotKind::PreRestore);
    // At least one, whatever the policy: "undo the last restore" is never
    // switched off.
    for &index in pre_restore.take(policy.keep_pre_restore.max(1)) {
        keep(index, KeepReason::LastPreRestore);
    }

    let automatic: Vec<usize> = by_age
        .into_iter()
        .filter(|&i| is_automatic(snapshots[i].kind))
        .collect();
    for &index in automatic.iter().take(policy.keep_last) {
        keep(index, KeepReason::LastN);
    }
    let days = Buckets {
        of: day_number,
        current: day_number(now),
        window: policy.daily_days,
    };
    for index in days.best_of_each(snapshots, &automatic) {
        keep(index, KeepReason::Daily);
    }
    let weeks = Buckets {
        of: week_number,
        current: week_number(now),
        window: policy.weekly_weeks,
    };
    for index in weeks.best_of_each(snapshots, &automatic) {
        keep(index, KeepReason::Weekly);
    }

    reasons
        .into_iter()
        .map(|reason| reason.map_or(Verdict::Drop, Verdict::Keep))
        .collect()
}

/// The reasons that protect one snapshot by itself, whatever the others
/// are.
fn protection(s: &SnapshotFacts, policy: &RetentionPolicy, now: Timestamp) -> Option<KeepReason> {
    if s.pinned {
        return Some(KeepReason::Pinned);
    }
    match s.kind {
        SnapshotKind::Manual => Some(KeepReason::Manual),
        SnapshotKind::Unknown => Some(KeepReason::UnknownKind),
        // Every one, not only the best of its future day: the day buckets
        // would keep one per day, but "later than now" means we cannot
        // judge its age at all.
        _ if s.created_at > now => Some(KeepReason::FutureDated),
        SnapshotKind::PreRestore
            if age_in_seconds(s.created_at, now)
                < i64::from(policy.pre_restore_days) * SECONDS_PER_DAY =>
        {
            Some(KeepReason::RecentPreRestore)
        }
        _ => None,
    }
}

/// Automatic snapshots are the ones Asobia took by itself. Manual ones
/// belong to the user; unknown kinds are not ours to judge.
fn is_automatic(kind: SnapshotKind) -> bool {
    match kind {
        SnapshotKind::PreLaunch
        | SnapshotKind::PostExit
        | SnapshotKind::PreRestore
        | SnapshotKind::ExternalChange
        | SnapshotKind::Baseline => true,
        SnapshotKind::Manual | SnapshotKind::Unknown => false,
    }
}

/// Positions of `snapshots`, newest first. Equal times: the later position
/// is newer.
fn newest_first(snapshots: &[SnapshotFacts]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..snapshots.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse((snapshots[i].created_at, i)));
    order
}

/// Negative for a snapshot dated in the future.
fn age_in_seconds(created_at: Timestamp, now: Timestamp) -> i64 {
    now.as_second() - created_at.as_second()
}

/// The UTC day, counted from 1970-01-01.
fn day_number(t: Timestamp) -> i64 {
    t.as_second().div_euclid(SECONDS_PER_DAY)
}

/// The week, counted from the Monday before 1970-01-01. That day was a
/// Thursday, so shifting by 3 days makes every week start on a Monday.
fn week_number(t: Timestamp) -> i64 {
    (day_number(t) + 3).div_euclid(7)
}

/// Calendar buckets (days or weeks) and how far back they are kept.
struct Buckets<B: Fn(Timestamp) -> i64> {
    /// The bucket a time falls in.
    of: B,
    /// The bucket `now` falls in.
    current: i64,
    /// Buckets less than this many back from `current` are kept. Future
    /// buckets count as recent.
    window: u32,
}

impl<B: Fn(Timestamp) -> i64> Buckets<B> {
    /// For each bucket in the window, the best of `candidates` in it: the
    /// newest complete one, or the newest one if none is complete.
    /// `candidates` must be newest first.
    fn best_of_each(&self, snapshots: &[SnapshotFacts], candidates: &[usize]) -> Vec<usize> {
        let mut best: BTreeMap<i64, usize> = BTreeMap::new();
        for &index in candidates {
            let bucket = (self.of)(snapshots[index].created_at);
            if self.current - bucket >= i64::from(self.window) {
                continue;
            }
            let chosen = best.entry(bucket).or_insert(index);
            // Newest first: the first complete one met is the newest one.
            if !snapshots[*chosen].complete && snapshots[index].complete {
                *chosen = index;
            }
        }
        best.into_values().collect()
    }
}

// ----- applying retention to the vault ------------------------------------

/// What retention keeps and drops, over the whole vault.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RetentionPlan {
    pub keep: Vec<(ManifestRef, KeepReason)>,
    pub drop: Vec<ManifestRef>,
    /// Games left out as a whole: nothing of them is dropped.
    pub skipped_games: Vec<SkippedGame>,
}

/// A game retention did not touch, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedGame {
    pub game: GameKey,
    pub reason: String,
}

impl<F: Fs> Vault<F> {
    /// Works out what [`Vault::apply_retention`] would do, without
    /// touching anything.
    ///
    /// A game is skipped as a whole when any of its manifests, its pins or
    /// its restore journals (pending or abandoned) cannot be read: a
    /// manifest we cannot read could be the only good snapshot, or a
    /// pinned one, and a journal could name any snapshot.
    ///
    /// Snapshots an unfinished restore names are kept before any rule of
    /// [`decide`] is asked ([`KeepReason::UnfinishedRestore`]).
    pub fn plan_retention(
        &self,
        policy: &RetentionPolicy,
        now: Timestamp,
    ) -> Result<RetentionPlan, SavesError> {
        let mut plan = RetentionPlan::default();
        for (game, refs) in group_by_game(self.list_manifests()?) {
            let read = self
                .facts_of(&game, &refs)
                .and_then(|facts| Ok((facts, self.snapshots_held_by_restores(&game)?)));
            let ((ids, facts), held) = match read {
                Ok(read) => read,
                Err(err) => {
                    plan.skipped_games.push(SkippedGame {
                        game,
                        reason: err.to_string(),
                    });
                    continue;
                }
            };
            let verdicts = decide(&facts, policy, now);
            for ((manifest_ref, id), verdict) in refs.into_iter().zip(ids).zip(verdicts) {
                let verdict = if held.contains(&id) {
                    Verdict::Keep(KeepReason::UnfinishedRestore)
                } else {
                    verdict
                };
                match verdict {
                    Verdict::Keep(reason) => plan.keep.push((manifest_ref, reason)),
                    Verdict::Drop => plan.drop.push(manifest_ref),
                }
            }
        }
        Ok(plan)
    }

    /// Applies the retention policy: every dropped manifest is moved into
    /// one quarantine batch dated `now`, where it waits
    /// [`crate::vault::QUARANTINE_DAYS`] before garbage collection deletes
    /// it. Nothing is deleted here. Returns the plan that was carried out.
    ///
    /// The objects of dropped snapshots stay in `objects/` until the next
    /// [`Vault::collect_garbage`].
    ///
    /// Takes `&mut self` so that no snapshot can be written at the same
    /// time (see [`Vault::collect_garbage`]). A crash part way leaves some
    /// manifests moved and the rest in place; running it again finishes
    /// the job without dropping more (`decide` keeps everything it kept
    /// before).
    pub fn apply_retention(
        &mut self,
        policy: &RetentionPolicy,
        now: Timestamp,
    ) -> Result<RetentionPlan, SavesError> {
        let plan = self.plan_retention(policy, now)?;
        let batch = TrashBatch::new(now);
        for manifest_ref in &plan.drop {
            self.move_to_trash(&batch, &manifest_ref.vault_path())?;
        }
        Ok(plan)
    }

    /// The ids and facts of one game's snapshots, in the order of `refs`.
    fn facts_of(
        &self,
        game: &GameKey,
        refs: &[ManifestRef],
    ) -> Result<(Vec<Uuid>, Vec<SnapshotFacts>), SavesError> {
        let pinned = self.pinned_snapshots(game)?;
        refs.iter()
            .map(|manifest_ref| {
                let manifest = self.read_manifest(manifest_ref)?;
                let facts = SnapshotFacts {
                    created_at: manifest.created_at,
                    kind: manifest.kind,
                    complete: manifest.complete,
                    pinned: pinned.contains(&manifest_ref.file_name),
                };
                Ok((manifest.id, facts))
            })
            .collect()
    }
}

/// Splits a list of manifests by game, keeping their order.
fn group_by_game(refs: Vec<ManifestRef>) -> BTreeMap<GameKey, Vec<ManifestRef>> {
    let mut games: BTreeMap<GameKey, Vec<ManifestRef>> = BTreeMap::new();
    for manifest_ref in refs {
        games
            .entry(manifest_ref.game.clone())
            .or_default()
            .push(manifest_ref);
    }
    games
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::test_support::{at, files_under, new_snapshot, snapshot_at};

    const NOW: &str = "2026-11-17T12:00:00Z"; // a Tuesday
    const HOUR: i64 = 3_600;

    /// A policy that keeps nothing by count or calendar, so only the
    /// protections and the safety rules are left.
    fn zero() -> RetentionPolicy {
        RetentionPolicy {
            keep_last: 0,
            daily_days: 0,
            weekly_weeks: 0,
            pre_restore_days: 0,
            keep_pre_restore: 0,
        }
    }

    fn snap(created_at: &str, kind: SnapshotKind) -> SnapshotFacts {
        SnapshotFacts {
            created_at: at(created_at),
            kind,
            complete: true,
            pinned: false,
        }
    }

    fn hours_ago(hours: i64) -> SnapshotFacts {
        SnapshotFacts {
            created_at: Timestamp::from_second(at(NOW).as_second() - hours * HOUR).unwrap(),
            kind: SnapshotKind::PreLaunch,
            complete: true,
            pinned: false,
        }
    }

    use KeepReason as R;
    use SnapshotKind::*;
    use Verdict::{Drop, Keep};

    #[test]
    fn the_only_snapshot_is_kept_whatever_the_policy() {
        let old = snap("2020-01-01T00:00:00Z", PreLaunch);
        assert_eq!(decide(&[old], &zero(), at(NOW)), [Keep(R::Newest)]);
        assert_eq!(decide(&[], &zero(), at(NOW)), []);
    }

    #[test]
    fn pinned_manual_and_unknown_snapshots_are_always_kept() {
        let pinned = SnapshotFacts {
            pinned: true,
            ..snap("2020-01-01T00:00:00Z", PreLaunch)
        };
        let manual = snap("2020-01-02T00:00:00Z", Manual);
        let unknown = snap("2020-01-03T00:00:00Z", Unknown);
        let plain = snap("2020-01-04T00:00:00Z", PostExit);
        let newest = snap(NOW, PreLaunch);
        assert_eq!(
            decide(&[pinned, manual, unknown, plain, newest], &zero(), at(NOW)),
            [
                Keep(R::Pinned),
                Keep(R::Manual),
                Keep(R::UnknownKind),
                Drop,
                Keep(R::Newest)
            ]
        );
    }

    #[test]
    fn a_pre_restore_snapshot_is_kept_for_its_days_then_judged_like_the_rest() {
        let policy = RetentionPolicy {
            pre_restore_days: 30,
            ..zero()
        };
        let young = snap("2026-10-18T12:00:01Z", PreRestore);
        let old = snap("2026-10-18T12:00:00Z", PreRestore);
        let future = snap("2026-12-01T00:00:00Z", PreRestore);
        let newest = snap("2026-12-02T00:00:00Z", PreLaunch);
        assert_eq!(
            decide(&[old, young, future, newest], &policy, at(NOW)),
            [
                Drop,
                Keep(R::RecentPreRestore),
                Keep(R::FutureDated),
                Keep(R::FutureDated)
            ]
        );
    }

    /// Red team finding 7a: the spec promised that snapshots dated in the
    /// future are kept until their time has passed; the day buckets kept
    /// only one per future day.
    #[test]
    fn every_future_dated_snapshot_is_kept() {
        let policy = RetentionPolicy {
            daily_days: 14,
            ..zero()
        };
        let facts = [
            snap("2026-11-20T08:00:00Z", PreLaunch),
            snap("2026-11-20T09:00:00Z", PreLaunch),
            snap("2026-11-20T10:00:00Z", PreLaunch),
        ];
        assert_eq!(decide(&facts, &policy, at(NOW)), [Keep(R::FutureDated); 3]);
        // Once its time has passed, it is judged like any other.
        let later = at("2026-11-21T00:00:00Z");
        assert_eq!(
            decide(&facts, &policy, later),
            [Drop, Drop, Keep(R::Newest)]
        );
    }

    /// Red team finding 7b: with the clock set far ahead, every
    /// `pre_restore` looks old; the newest few are kept anyway.
    #[test]
    fn the_newest_pre_restore_snapshots_are_kept_with_the_clock_far_ahead() {
        let policy = RetentionPolicy {
            pre_restore_days: 30,
            keep_pre_restore: 2,
            ..zero()
        };
        let facts = [
            snap("2026-11-01T00:00:00Z", PreRestore),
            snap("2026-11-02T00:00:00Z", PreRestore),
            snap("2026-11-03T00:00:00Z", PreRestore),
            snap("2026-11-04T00:00:00Z", PreLaunch),
        ];
        let far_ahead = at("2036-01-01T00:00:00Z");
        assert_eq!(
            decide(&facts, &policy, far_ahead),
            [
                Drop,
                Keep(R::LastPreRestore),
                Keep(R::LastPreRestore),
                Keep(R::Newest)
            ]
        );
        assert_eq!(RetentionPolicy::default().keep_pre_restore, 3);
    }

    /// Decision of the author: "undo the last restore" is never switched
    /// off by policy. The newest `pre_restore` snapshot is kept even with
    /// `keep_pre_restore: 0`, however old it is; older ones follow the
    /// policy.
    #[test]
    fn the_newest_pre_restore_is_kept_whatever_the_policy() {
        let facts = [
            snap("2020-01-01T00:00:00Z", PreRestore),
            snap("2020-01-02T00:00:00Z", PreRestore),
            snap("2020-01-03T00:00:00Z", PreLaunch),
        ];
        assert_eq!(
            decide(&facts, &zero(), at(NOW)),
            [Drop, Keep(R::LastPreRestore), Keep(R::Newest)]
        );
        // A larger count is still honoured.
        let two = RetentionPolicy {
            keep_pre_restore: 2,
            ..zero()
        };
        assert_eq!(
            decide(&facts, &two, at(NOW)),
            [
                Keep(R::LastPreRestore),
                Keep(R::LastPreRestore),
                Keep(R::Newest)
            ]
        );
    }

    #[test]
    fn the_newest_complete_snapshot_is_kept() {
        let incomplete = |s: SnapshotFacts| SnapshotFacts {
            complete: false,
            ..s
        };
        let facts = [
            snap("2026-11-01T00:00:00Z", PreLaunch),
            snap("2026-11-02T00:00:00Z", PreLaunch),
            incomplete(snap("2026-11-03T00:00:00Z", PreLaunch)),
            incomplete(snap("2026-11-04T00:00:00Z", PreLaunch)),
        ];
        assert_eq!(
            decide(&facts, &zero(), at(NOW)),
            [Drop, Keep(R::NewestComplete), Drop, Keep(R::Newest)]
        );
    }

    #[test]
    fn keep_last_counts_only_automatic_snapshots() {
        let policy = RetentionPolicy {
            keep_last: 2,
            ..zero()
        };
        let facts = [
            snap("2026-11-01T00:00:00Z", PreLaunch),
            snap("2026-11-02T00:00:00Z", PostExit),
            snap("2026-11-03T00:00:00Z", Baseline),
            snap("2026-11-04T00:00:00Z", Manual),
            snap("2026-11-05T00:00:00Z", Manual),
        ];
        assert_eq!(
            decide(&facts, &policy, at(NOW)),
            [
                Drop,
                Keep(R::LastN),
                Keep(R::LastN),
                Keep(R::Manual),
                Keep(R::Manual)
            ]
        );
    }

    /// The best of a day is its newest complete snapshot, and days are
    /// counted back from today (today is day 0).
    #[test]
    fn one_snapshot_per_day_prefers_a_complete_one() {
        let policy = RetentionPolicy {
            daily_days: 2,
            ..zero()
        };
        let facts = [
            snap("2026-11-15T10:00:00Z", PreLaunch), // two days back: out
            snap("2026-11-16T10:00:00Z", PreLaunch), // yesterday
            snap("2026-11-16T09:00:00Z", PreLaunch), // yesterday, older
            snap("2026-11-17T08:00:00Z", PreLaunch), // today, complete
            SnapshotFacts {
                complete: false,
                ..snap("2026-11-17T09:00:00Z", PreLaunch) // today, newer
            },
            snap("2026-11-17T11:00:00Z", Manual), // takes Newest
        ];
        assert_eq!(
            decide(&facts, &policy, at(NOW)),
            [
                Drop,
                Keep(R::Daily),
                Drop,
                Keep(R::Daily),
                Drop,
                Keep(R::Manual)
            ]
        );
    }

    #[test]
    fn weeks_start_on_monday_in_utc() {
        let sunday = at("2026-11-15T23:59:59Z");
        let monday = at("2026-11-16T00:00:00Z");
        let next_sunday = at("2026-11-22T23:59:59Z");
        assert_eq!(week_number(sunday) + 1, week_number(monday));
        assert_eq!(week_number(monday), week_number(next_sunday));
        assert_eq!(day_number(sunday) + 1, day_number(monday));
        assert_eq!(day_number(at("1970-01-01T00:00:00Z")), 0);
        assert_eq!(day_number(at("1969-12-31T23:59:59Z")), -1);

        let policy = RetentionPolicy {
            weekly_weeks: 2,
            ..zero()
        };
        let facts = [
            snap("2026-11-08T23:00:00Z", PreLaunch), // two weeks back: out
            snap("2026-11-09T00:00:00Z", PreLaunch), // last week, Monday
            snap("2026-11-15T23:00:00Z", PreLaunch), // last week, Sunday
            snap("2026-11-16T00:00:00Z", PreLaunch), // this week, Monday
            snap("2026-11-17T11:00:00Z", Manual),
        ];
        assert_eq!(
            decide(&facts, &policy, at(NOW)),
            [
                Drop,
                Drop,
                Keep(R::Weekly),
                Keep(R::Weekly),
                Keep(R::Manual)
            ]
        );
    }

    #[test]
    fn equal_times_are_ordered_by_position() {
        let a = snap("2026-11-01T00:00:00Z", PreLaunch);
        assert_eq!(decide(&[a, a], &zero(), at(NOW)), [Drop, Keep(R::Newest)]);
    }

    /// The default policy on 100 days of hourly snapshots: the 10 newest,
    /// the last hour of each of the 13 days before today, and the last
    /// hour of 5 more weeks (the two newest weeks' Sundays are already
    /// kept as days).
    #[test]
    fn the_default_policy_on_a_hundred_days_of_hourly_snapshots() {
        let facts: Vec<_> = (0..2_400).rev().map(hours_ago).collect();
        let verdicts = decide(&facts, &RetentionPolicy::default(), at(NOW));
        let count = |reason| verdicts.iter().filter(|v| **v == Keep(reason)).count();
        assert_eq!(count(R::Newest), 1);
        assert_eq!(count(R::LastN), 9);
        assert_eq!(count(R::Daily), 13);
        assert_eq!(count(R::Weekly), 5);
        assert_eq!(verdicts.iter().filter(|v| **v != Drop).count(), 28);
        // The oldest weekly one is the Sunday seven weeks back.
        let weekly: Vec<_> = facts
            .iter()
            .zip(&verdicts)
            .filter(|(_, v)| **v == Keep(R::Weekly))
            .map(|(f, _)| f.created_at)
            .collect();
        assert_eq!(weekly[0], at("2026-10-04T23:00:00Z"));
    }

    // ----- property tests: invariant 8 and the stated counts --------------

    fn any_kind() -> impl Strategy<Value = SnapshotKind> {
        prop_oneof![
            4 => Just(PreLaunch),
            2 => Just(PostExit),
            2 => Just(PreRestore),
            1 => Just(Manual),
            1 => Just(ExternalChange),
            1 => Just(Baseline),
            1 => Just(Unknown),
        ]
    }

    /// Up to 40 snapshots, between 3 days in the future and 120 days back,
    /// on whole hours so that equal times happen.
    fn any_snapshots() -> impl Strategy<Value = Vec<SnapshotFacts>> {
        let one = (
            -72i64..2_880,
            any_kind(),
            any::<bool>(),
            prop::bool::weighted(0.1),
        );
        prop::collection::vec(one, 0..40).prop_map(|items| {
            items
                .into_iter()
                .map(|(hours, kind, complete, pinned)| SnapshotFacts {
                    kind,
                    complete,
                    pinned,
                    ..hours_ago(hours)
                })
                .collect()
        })
    }

    fn any_policy() -> impl Strategy<Value = RetentionPolicy> {
        (0usize..12, 0u32..20, 0u32..10, 0u32..40, 0usize..5).prop_map(|(k, d, w, p, n)| {
            RetentionPolicy {
                keep_last: k,
                daily_days: d,
                weekly_weeks: w,
                pre_restore_days: p,
                keep_pre_restore: n,
            }
        })
    }

    /// Positions newest first, worked out here again on purpose rather
    /// than with the code under test.
    fn by_age(facts: &[SnapshotFacts]) -> Vec<usize> {
        let mut order: Vec<usize> = (0..facts.len()).collect();
        order.sort_by(|&a, &b| (facts[b].created_at, b).cmp(&(facts[a].created_at, a)));
        order
    }

    /// Checks that every bucket in the window that has automatic snapshots
    /// keeps one of them, and a complete one if it has any.
    fn check_buckets(
        facts: &[SnapshotFacts],
        kept: &[bool],
        bucket: fn(Timestamp) -> i64,
        window: u32,
    ) -> Result<(), TestCaseError> {
        let current = bucket(at(NOW));
        let mut buckets: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
        for (i, f) in facts.iter().enumerate() {
            let b = bucket(f.created_at);
            if is_automatic(f.kind) && current - b < i64::from(window) {
                buckets.entry(b).or_default().push(i);
            }
        }
        for (b, members) in buckets {
            prop_assert!(members.iter().any(|&i| kept[i]), "bucket {b} lost all");
            if members.iter().any(|&i| facts[i].complete) {
                prop_assert!(
                    members.iter().any(|&i| kept[i] && facts[i].complete),
                    "bucket {b} kept no complete snapshot"
                );
            }
        }
        Ok(())
    }

    proptest! {
        /// Invariant 8 and the counts the policy promises.
        #[test]
        fn retention_keeps_what_it_promises(facts in any_snapshots(), policy in any_policy()) {
            let now = at(NOW);
            let verdicts = decide(&facts, &policy, now);
            prop_assert_eq!(verdicts.len(), facts.len());
            let kept: Vec<bool> = verdicts.iter().map(|v| *v != Drop).collect();

            for (f, &k) in facts.iter().zip(&kept) {
                prop_assert!(!f.pinned || k, "a pinned snapshot was dropped");
                prop_assert!(f.kind != Manual || k, "a manual snapshot was dropped");
                prop_assert!(f.kind != Unknown || k, "an unknown kind was dropped");
                let recent = now.as_second() - f.created_at.as_second()
                    < i64::from(policy.pre_restore_days) * SECONDS_PER_DAY;
                prop_assert!(f.kind != PreRestore || !recent || k, "a recent pre_restore was dropped");
                prop_assert!(f.created_at <= now || k, "a future-dated snapshot was dropped");
            }
            let order = by_age(&facts);
            if let Some(&newest) = order.first() {
                prop_assert!(kept[newest], "the newest snapshot was dropped");
            }
            if let Some(&complete) = order.iter().find(|&&i| facts[i].complete) {
                prop_assert!(kept[complete], "the newest complete snapshot was dropped");
            }
            let automatic = order.iter().filter(|&&i| is_automatic(facts[i].kind));
            for &i in automatic.take(policy.keep_last) {
                prop_assert!(kept[i], "one of the last {} was dropped", policy.keep_last);
            }
            let pre_restore = order.iter().filter(|&&i| facts[i].kind == PreRestore);
            // Never fewer than one: undo of the last restore stays.
            let floor = policy.keep_pre_restore.max(1);
            for &i in pre_restore.take(floor) {
                prop_assert!(kept[i], "one of the last {} pre_restore was dropped", floor);
            }
            check_buckets(&facts, &kept, day_number, policy.daily_days)?;
            check_buckets(&facts, &kept, week_number, policy.weekly_weeks)?;
        }

        /// Running retention again on what it kept keeps all of it, so an
        /// interrupted run, run again, never drops more than one full run.
        #[test]
        fn retention_is_idempotent(facts in any_snapshots(), policy in any_policy()) {
            let now = at(NOW);
            let kept: Vec<SnapshotFacts> = facts
                .iter()
                .zip(decide(&facts, &policy, now))
                .filter(|(_, v)| *v != Drop)
                .map(|(f, _)| *f)
                .collect();
            let again = decide(&kept, &policy, now);
            prop_assert!(again.iter().all(|v| *v != Drop), "{again:?}");
        }
    }

    // ----- applying retention to a vault ------------------------------------

    fn new_vault() -> (tempfile::TempDir, Vault) {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open_or_create(dir.path()).unwrap();
        (dir, vault)
    }

    #[test]
    fn dropped_manifests_go_to_the_quarantine_and_pins_hold() {
        let (dir, mut vault) = new_vault();
        let oldest = snapshot_at(&vault, "2026-01-01T00:00:00Z", PreLaunch, &[("a", b"1")]);
        let middle = snapshot_at(&vault, "2026-02-01T00:00:00Z", PreLaunch, &[("a", b"2")]);
        let newest = snapshot_at(&vault, "2026-03-01T00:00:00Z", PreLaunch, &[("a", b"3")]);
        vault.pin(&oldest, at(NOW)).unwrap();

        let plan = vault.plan_retention(&zero(), at(NOW)).unwrap();
        assert_eq!(plan.drop, std::slice::from_ref(&middle));
        assert_eq!(
            plan.keep,
            [(oldest.clone(), R::Pinned), (newest.clone(), R::Newest)]
        );
        assert!(plan.skipped_games.is_empty());
        assert_eq!(
            vault.list_manifests().unwrap().len(),
            3,
            "planning moves nothing"
        );

        assert_eq!(vault.apply_retention(&zero(), at(NOW)).unwrap(), plan);
        assert_eq!(vault.list_manifests().unwrap(), [oldest, newest]);
        let trash = files_under(&dir.path().join("trash"));
        assert_eq!(trash.len(), 1);
        assert!(trash[0].starts_with("20261117T120000Z-"), "{trash:?}");
        assert!(trash[0].ends_with(&format!("/snapshots/{}/{}", middle.game, middle.file_name)));
        // The objects stay until garbage collection.
        assert!(vault.has_object(crate::ObjectId::of(b"2")).unwrap());
        assert!(vault.verify().unwrap().is_clean());
    }

    #[test]
    fn a_run_that_drops_nothing_leaves_no_trace() {
        let (dir, mut vault) = new_vault();
        snapshot_at(&vault, "2026-01-01T00:00:00Z", PreLaunch, &[("a", b"1")]);
        let plan = vault.apply_retention(&zero(), at(NOW)).unwrap();
        assert!(plan.drop.is_empty());
        assert!(!dir.path().join("trash").exists());
    }

    #[test]
    fn games_are_judged_separately() {
        let (_dir, mut vault) = new_vault();
        snapshot_at(&vault, "2026-01-01T00:00:00Z", PreLaunch, &[("a", b"1")]);
        let mut info = new_snapshot();
        info.game.key = GameKey::new("local-other").unwrap();
        info.created_at = at("2026-01-02T00:00:00Z");
        vault.begin_snapshot(info).unwrap().finish().unwrap();

        let plan = vault.apply_retention(&zero(), at(NOW)).unwrap();
        assert_eq!(plan.keep.len(), 2, "each game keeps its only snapshot");
        assert!(plan.drop.is_empty());
    }

    /// A manifest that cannot be read might be the only good snapshot or
    /// a pinned one, so its whole game is left alone.
    #[test]
    fn a_game_with_an_unreadable_manifest_is_skipped() {
        let (dir, mut vault) = new_vault();
        let old = snapshot_at(&vault, "2026-01-01T00:00:00Z", PreLaunch, &[("a", b"1")]);
        snapshot_at(&vault, "2026-02-01T00:00:00Z", PreLaunch, &[("a", b"2")]);
        let folder = dir.path().join("snapshots").join(old.game.as_str());
        std::fs::write(folder.join("zzz.json"), b"{ broken").unwrap();

        let plan = vault.apply_retention(&zero(), at(NOW)).unwrap();
        assert!(plan.drop.is_empty() && plan.keep.is_empty());
        assert_eq!(plan.skipped_games.len(), 1);
        assert_eq!(plan.skipped_games[0].game, old.game);
        assert!(plan.skipped_games[0].reason.contains("zzz.json"));
        assert_eq!(vault.list_manifests().unwrap().len(), 3);
    }

    // ----- unfinished restores (found when restore and GC were merged) ---------

    /// A crashed restore keeps a journal until recovery settles it. Its
    /// `pre_restore` snapshot is the way back, and recovery deletes the
    /// user's moved-away files only while the vault holds their content;
    /// so retention must not drop it, however old it is and whatever the
    /// policy. The target is kept too, so the restore can be tried again.
    #[test]
    fn an_unfinished_restore_keeps_its_snapshots() {
        let (_dir, mut vault) = new_vault();
        let target = snapshot_at(&vault, "2026-01-01T00:00:00Z", PreLaunch, &[("a", b"1")]);
        let pre_restore = snapshot_at(&vault, "2026-02-01T00:00:00Z", PreRestore, &[("a", b"2")]);
        let other = snapshot_at(&vault, "2026-02-15T00:00:00Z", PreLaunch, &[("a", b"3")]);
        let newest = snapshot_at(&vault, "2026-03-01T00:00:00Z", PreLaunch, &[("a", b"4")]);
        crate::test_support::pending_restore(&vault, &target, &pre_restore);

        let plan = vault.apply_retention(&zero(), at(NOW)).unwrap();
        assert_eq!(plan.drop, [other]);
        assert_eq!(
            plan.keep,
            [
                (target.clone(), R::UnfinishedRestore),
                (pre_restore.clone(), R::UnfinishedRestore),
                (newest.clone(), R::Newest),
            ]
        );
        assert_eq!(
            vault.list_manifests().unwrap(),
            [target, pre_restore, newest]
        );
    }

    /// Decision of the author: an abandoned restore was never finished,
    /// and its leftovers may still need the `pre_restore` snapshot. Its
    /// journal holds the target and the `pre_restore` snapshot exactly
    /// like a pending one, until the user forgets it; then the usual
    /// rules apply.
    #[test]
    fn an_abandoned_restore_keeps_its_snapshots_until_it_is_forgotten() {
        let (dir, mut vault) = new_vault();
        let target = snapshot_at(&vault, "2026-01-01T00:00:00Z", PreLaunch, &[("a", b"1")]);
        let old_pre = snapshot_at(&vault, "2026-01-15T00:00:00Z", PreRestore, &[("a", b"0")]);
        let pre_restore = snapshot_at(&vault, "2026-02-01T00:00:00Z", PreRestore, &[("a", b"2")]);
        // A later restore: its `pre_restore` is the newest one, held by
        // the floor, so the abandoned one has no rule but its journal.
        let later_pre = snapshot_at(&vault, "2026-02-10T00:00:00Z", PreRestore, &[("a", b"5")]);
        let other = snapshot_at(&vault, "2026-02-15T00:00:00Z", PreLaunch, &[("a", b"3")]);
        let newest = snapshot_at(&vault, "2026-03-01T00:00:00Z", PreLaunch, &[("a", b"4")]);
        let op = crate::test_support::pending_restore(&vault, &target, &pre_restore);
        let abandoned = vault.abandon_restore(&target.game, op).unwrap();
        assert_eq!(abandoned.op, op);
        assert!(vault.pending_restores().unwrap().is_empty());
        assert_eq!(
            vault.abandoned_restores().unwrap(),
            [crate::restore::PendingRestore {
                game: target.game.clone(),
                op
            }]
        );

        let plan = vault.plan_retention(&zero(), at(NOW)).unwrap();
        assert_eq!(plan.drop, [old_pre, other]);
        assert_eq!(
            plan.keep,
            [
                (target.clone(), R::UnfinishedRestore),
                (pre_restore.clone(), R::UnfinishedRestore),
                (later_pre.clone(), R::LastPreRestore),
                (newest.clone(), R::Newest),
            ]
        );
        vault.apply_retention(&zero(), at(NOW)).unwrap();
        assert_eq!(
            vault.list_manifests().unwrap(),
            [
                target.clone(),
                pre_restore.clone(),
                later_pre.clone(),
                newest.clone()
            ]
        );

        vault.forget_abandoned_restore(&target.game, op).unwrap();
        assert!(vault.abandoned_restores().unwrap().is_empty());
        assert!(files_under(&dir.path().join("restores")).is_empty());
        let plan = vault.apply_retention(&zero(), at(NOW)).unwrap();
        assert_eq!(plan.drop, [target, pre_restore]);
        assert_eq!(vault.list_manifests().unwrap(), [later_pre, newest]);
    }

    /// An abandoned journal that cannot be read (the usual reason to
    /// abandon one) might name any snapshot: its game is skipped, as for
    /// a pending one, until the user forgets the journal.
    #[test]
    fn a_game_with_an_unreadable_abandoned_journal_is_skipped() {
        let (dir, mut vault) = new_vault();
        let old = snapshot_at(&vault, "2026-01-01T00:00:00Z", PreLaunch, &[("a", b"1")]);
        snapshot_at(&vault, "2026-02-01T00:00:00Z", PreLaunch, &[("a", b"2")]);
        let folder = dir.path().join("restores").join(old.game.as_str());
        std::fs::create_dir_all(&folder).unwrap();
        let op = uuid::Uuid::from_u128(0x0e57);
        std::fs::write(folder.join(format!("{op}.json")), b"{ broken").unwrap();
        vault.abandon_restore(&old.game, op).unwrap();

        let plan = vault.apply_retention(&zero(), at(NOW)).unwrap();
        assert!(plan.drop.is_empty() && plan.keep.is_empty());
        assert_eq!(plan.skipped_games.len(), 1);
        assert_eq!(plan.skipped_games[0].game, old.game);
        assert!(plan.skipped_games[0].reason.contains(&op.to_string()));
        assert_eq!(vault.list_manifests().unwrap().len(), 2);

        // The way out: forgetting it lets retention judge the game again.
        vault.forget_abandoned_restore(&old.game, op).unwrap();
        let plan = vault.apply_retention(&zero(), at(NOW)).unwrap();
        assert!(plan.skipped_games.is_empty());
        assert_eq!(plan.drop, [old]);
    }

    /// A journal that cannot be read might name any snapshot of its game.
    #[test]
    fn a_game_with_an_unreadable_restore_journal_is_skipped() {
        let (dir, mut vault) = new_vault();
        let old = snapshot_at(&vault, "2026-01-01T00:00:00Z", PreLaunch, &[("a", b"1")]);
        snapshot_at(&vault, "2026-02-01T00:00:00Z", PreLaunch, &[("a", b"2")]);
        let folder = dir.path().join("restores").join(old.game.as_str());
        std::fs::create_dir_all(&folder).unwrap();
        let op = uuid::Uuid::from_u128(0x0e57);
        std::fs::write(folder.join(format!("{op}.json")), b"{ broken").unwrap();

        let plan = vault.apply_retention(&zero(), at(NOW)).unwrap();
        assert!(plan.drop.is_empty() && plan.keep.is_empty());
        assert_eq!(plan.skipped_games.len(), 1);
        assert_eq!(plan.skipped_games[0].game, old.game);
        assert_eq!(vault.list_manifests().unwrap().len(), 2);
    }

    #[test]
    fn a_game_whose_pins_cannot_be_read_is_skipped() {
        let (dir, mut vault) = new_vault();
        let old = snapshot_at(&vault, "2026-01-01T00:00:00Z", PreLaunch, &[("a", b"1")]);
        snapshot_at(&vault, "2026-02-01T00:00:00Z", PreLaunch, &[("a", b"2")]);
        // A file where the game's pin folder should be: listing it fails.
        std::fs::create_dir_all(dir.path().join("pins")).unwrap();
        std::fs::write(dir.path().join("pins").join(old.game.as_str()), b"x").unwrap();

        let plan = vault.apply_retention(&zero(), at(NOW)).unwrap();
        assert_eq!(plan.skipped_games.len(), 1);
        assert!(plan.drop.is_empty());
        assert_eq!(vault.list_manifests().unwrap().len(), 2);
    }
}
