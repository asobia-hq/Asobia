//! Other systems: quiet processes exist only on Windows (EcoQoS).

use super::quiet::{QuietBackup, QuietError, QuietTarget};

pub(super) fn find(_exe_name: &str) -> Result<Vec<QuietTarget>, QuietError> {
    Err(QuietError::NotSupported)
}

pub(super) fn quiet(_target: &QuietTarget) -> Result<QuietBackup, QuietError> {
    Err(QuietError::NotSupported)
}

pub(super) fn restore(_target: &QuietTarget, _backup: &QuietBackup) -> Result<(), QuietError> {
    Err(QuietError::NotSupported)
}

pub(super) fn is_same(_target: &QuietTarget) -> bool {
    false
}
