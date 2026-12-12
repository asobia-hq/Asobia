//! What an install engine must do. The first real one will run legendary as a program
//! of its own; a later one is Asobia's own downloader. The window never knows which: the
//! protocol speaks of jobs, not engines (`docs/spec/install.md`, "Engines").

use crate::queue::{Failure, JobId, Stop, Target, Verb};

/// One piece of work the scheduler hands an engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Work {
    pub job: JobId,
    pub target: Target,
    pub verb: Verb,
    /// Bytes an earlier run of the same job already did (after a pause or a restart): an
    /// engine that can goes on from there, any other starts over and says so through its
    /// progress.
    pub resume_from: u64,
}

/// How an engine ended a run that did not fail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunEnd {
    Finished,
    /// It stopped because [`Control::stop`] asked it to. What it downloaded stays: the
    /// next run of the job goes on from there.
    Stopped,
}

/// The scheduler's side of a run.
pub trait Control {
    /// How far the work is: bytes done, and in all when known. Cheap: call it as often
    /// as there is news; the scheduler passes it on at a measured pace.
    fn progress(&self, done: u64, total: Option<u64>);

    /// Whether the engine must stop now (paused, cancelled, a game started, the daemon
    /// stops). An engine asks between steps, at least about once a second, and returns
    /// [`RunEnd::Stopped`] soon after.
    fn stop(&self) -> Option<Stop>;
}

/// An engine that installs, updates, repairs and removes games of some stores.
pub trait InstallEngine: Send + Sync {
    /// A stable short id, such as `legendary`: it names the owner of what it installed.
    fn id(&self) -> &str;

    /// The providers whose games it downloads, such as `epic`: their games that are not
    /// installed get Download in the window.
    fn stores(&self) -> Vec<String>;

    /// The providers it would download the games of once an account of theirs is signed
    /// in (Epic through legendary): their games say "sign in" instead of Download meanwhile.
    /// None by default.
    fn stores_after_sign_in(&self) -> Vec<String> {
        Vec::new()
    }

    /// Whether it can do `verb` for this game at all (its store, its kind).
    fn can(&self, target: &Target, verb: Verb) -> bool;

    /// The disk the game's files go to or are on: jobs of one disk take turns.
    fn disk(&self, target: &Target) -> String;

    /// The folder the files of a game it installed are in, as the engine keeps it: the
    /// daemon copies the saves from there before an uninstall (`<base>`) and checks that no
    /// program runs from it before the files change. `None`: not known (the daemon then
    /// refuses what needs it). None by default.
    fn folder(&self, _target: &Target) -> Option<std::path::PathBuf> {
        None
    }

    /// Whether it surely keeps nothing of a game it installed any more (it forgot it: a run
    /// whose end the daemon never heard, before a restart). Only when it can tell for sure
    /// (every list it keeps was read, and none names the game): a run of an update, a
    /// repair or an uninstall of the game then changes no file, it only says how the job
    /// ends. The daemon then asks neither for the game's folder nor for a copy of its saves
    /// first. False when it still keeps the game or cannot tell; false by default.
    fn forgot(&self, _target: &Target) -> bool {
        false
    }

    /// Does the work, on the scheduler's thread, until it finished, was asked to stop, or
    /// failed. A failure's kind is one of [`crate::kinds`] or a key the protocol knows.
    fn run(&self, work: &Work, control: &dyn Control) -> Result<RunEnd, Failure>;
}
