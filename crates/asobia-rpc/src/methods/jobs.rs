//! Jobs: long operations that answer with a ticket and report through
//! `job.progress` events. `jobs.cancel` asks a job to stop.

use serde::{Deserialize, Serialize};

use crate::method::{Method, NoResult};

pub struct JobsCancel;

impl Method for JobsCancel {
    const NAME: &'static str = "jobs.cancel";
    type Params = JobRef;
    /// Cancelling is a request: the job ends with state `cancelled` (or
    /// `done`, if it was too late) in a later `job.progress` event. For a
    /// `game.launch` job it stops following the game; the game is never
    /// ended by it.
    type Result = NoResult;
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct JobId(pub String);

/// The answer of a method that started a job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobTicket {
    pub job: JobId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobRef {
    pub job: JobId,
}
