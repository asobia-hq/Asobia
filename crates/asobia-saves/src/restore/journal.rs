//! The restore journal: the full list of steps, written before the first
//! live file is touched. The format is in `docs/spec/restore.md`, "The
//! journal"; the vault stores it as `restores/<op>.json`.
//!
//! The journal holds no absolute paths: roots in placeholder form, paths
//! relative. Recovery turns them into folders again with the placeholders.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::manifest::RootInfo;
use crate::names::{GameKey, RelPath, RootToken};
use crate::object_id::ObjectId;

/// The journal format this code writes and reads.
pub(crate) const JOURNAL_FORMAT: u32 = 1;

/// How far a restore got. Each state is written before the work it
/// allows starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum State {
    /// Work folders are being filled. No live file was touched.
    Staging,
    /// Live files may be changed. A crash here is rolled back.
    Swapping,
    /// A rollback put the live files back; only clean-up is left. Written
    /// before the work folders are cleared, so that a crash during that
    /// clean-up is not mistaken for a root folder that moved.
    RolledBack,
    /// The result was checked and is final. Only clean-up is left.
    Committed,
    /// Every file to delete is deleted; only the empty work folders are
    /// left to remove. Written before they are removed, so that in the
    /// states above a missing work folder always means "moved or deleted
    /// by someone else".
    Cleared,
}

/// One change to the live files. Its position in the journal (`n`) names
/// its work files: `stage/<n>` and `old/<n>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub(crate) enum Step {
    /// Create a folder a restored file needs.
    MakeDir { root: RootToken, path: RelPath },
    /// Move a current file (not in the snapshot) to `old/<n>`.
    Remove {
        root: RootToken,
        live: RelPath,
        old: ObjectId,
    },
    /// Move the current file to `old/<n>`, then `stage/<n>` into place.
    /// `live` is the name on disk now, `path` the snapshot's; they differ
    /// at most in letter case.
    Replace {
        root: RootToken,
        live: RelPath,
        path: RelPath,
        old: ObjectId,
        new: ObjectId,
    },
    /// Move `stage/<n>` into a place where nothing is now.
    Add {
        root: RootToken,
        path: RelPath,
        new: ObjectId,
    },
}

impl Step {
    pub(crate) fn root(&self) -> &RootToken {
        match self {
            Step::MakeDir { root, .. }
            | Step::Remove { root, .. }
            | Step::Replace { root, .. }
            | Step::Add { root, .. } => root,
        }
    }

    /// The snapshot's content this step puts in place, if any.
    pub(crate) fn new_object(&self) -> Option<ObjectId> {
        match self {
            Step::Replace { new, .. } | Step::Add { new, .. } => Some(*new),
            Step::MakeDir { .. } | Step::Remove { .. } => None,
        }
    }

    /// The current file this step moves out of the way, and its content.
    pub(crate) fn old_file(&self) -> Option<(&RelPath, ObjectId)> {
        match self {
            Step::Replace { live, old, .. } | Step::Remove { live, old, .. } => Some((live, *old)),
            Step::MakeDir { .. } | Step::Add { .. } => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Journal {
    pub(crate) format: u32,
    pub(crate) op: Uuid,
    pub(crate) game: GameKey,
    /// The snapshot being restored.
    pub(crate) target: Uuid,
    /// The snapshot that undoes this restore.
    pub(crate) pre_restore: Uuid,
    pub(crate) state: State,
    /// The roots that have steps, in placeholder form. Each has a work
    /// folder.
    pub(crate) roots: BTreeMap<RootToken, RootInfo>,
    pub(crate) steps: Vec<Step>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The journal is part of the vault format: these names must not
    /// change by accident.
    #[test]
    fn json_names_match_the_spec() {
        let root = RootToken::new("winAppData").unwrap();
        let journal = Journal {
            format: JOURNAL_FORMAT,
            op: Uuid::from_u128(1),
            game: GameKey::new("steam-1").unwrap(),
            target: Uuid::from_u128(2),
            pre_restore: Uuid::from_u128(3),
            state: State::Swapping,
            roots: BTreeMap::from([(
                root.clone(),
                RootInfo {
                    resolved: "<winAppData>".into(),
                },
            )]),
            steps: vec![
                Step::MakeDir {
                    root: root.clone(),
                    path: RelPath::new("Game").unwrap(),
                },
                Step::Add {
                    root,
                    path: RelPath::new("Game/a.sav").unwrap(),
                    new: ObjectId::of(b"a"),
                },
            ],
        };
        let text = serde_json::to_string(&journal).unwrap();
        for needle in [
            r#""state":"swapping""#,
            r#""action":"make_dir""#,
            r#""action":"add""#,
            r#""new":"b3:"#,
        ] {
            assert!(text.contains(needle), "{needle} in {text}");
        }
        let back: Journal = serde_json::from_str(&text).unwrap();
        assert_eq!(back, journal);
        assert!(
            serde_json::from_str::<Journal>(&text.replace("swapping", "later")).is_err(),
            "an unknown state is never guessed"
        );
    }
}
