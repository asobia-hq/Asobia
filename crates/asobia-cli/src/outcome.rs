//! How a command ends, and the exit code that goes with it
//! (`docs/cli.md`, "Exit codes").

use std::error::Error;
use std::process::ExitCode;

use asobia_saves::SavesError;

/// A command that ran to its end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Done {
    /// Exit code 0.
    Ok,
    /// Done, but something is missing: exit code 3.
    Incomplete,
}

/// A command that stopped. The message is for a human and never holds an
/// absolute path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fail {
    /// The command line is wrong: exit code 2.
    Usage(String),
    /// Anything else: exit code 1.
    Error(String),
}

pub type Outcome = Result<Done, Fail>;

impl Fail {
    pub fn error(message: impl Into<String>) -> Self {
        Fail::Error(message.into())
    }

    pub fn message(&self) -> &str {
        match self {
            Fail::Usage(message) | Fail::Error(message) => message,
        }
    }
}

impl From<SavesError> for Fail {
    fn from(err: SavesError) -> Self {
        let mut message = describe(&err);
        if matches!(err, SavesError::RestorePending) {
            message.push_str(
                "; run `asobia vault recover` with the same --data, --vault and --folder options",
            );
        }
        if matches!(err, SavesError::VaultBusy) {
            message.push_str(" (another asobia command is running?)");
        }
        Fail::Error(message)
    }
}

/// An error with all its causes: `writing failed: Access is denied`. The
/// save engine keeps paths out of its errors, and errors of the OS carry
/// none.
pub fn describe(err: &dyn Error) -> String {
    let mut text = err.to_string();
    let mut source = err.source();
    while let Some(cause) = source {
        // Many errors already say their cause in their own text
        // ("restore refused: <the refusal>"); say it once.
        let cause_text = cause.to_string();
        if !text.contains(&cause_text) {
            text.push_str(": ");
            text.push_str(&cause_text);
        }
        source = cause.source();
    }
    text
}

/// Prints what went wrong and turns the outcome into an exit code.
pub fn finish(outcome: Outcome) -> ExitCode {
    match outcome {
        Ok(Done::Ok) => ExitCode::SUCCESS,
        Ok(Done::Incomplete) => ExitCode::from(3),
        Err(Fail::Usage(message)) => {
            eprintln!("{message}\nsee `asobia --help`");
            ExitCode::from(2)
        }
        Err(Fail::Error(message)) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use asobia_saves::Refusal;

    #[test]
    fn a_cause_already_in_the_text_is_not_repeated() {
        let err = SavesError::from(Refusal::ScanIncomplete);
        let text = describe(&err);
        assert_eq!(text.matches("not complete").count(), 1, "{text}");
        let io = SavesError::Io {
            op: "read",
            path: "VAULT".into(),
            source: std::io::Error::other("disk on fire"),
        };
        assert_eq!(describe(&io), "read failed on VAULT: disk on fire");
    }
}
