use std::fmt;
use std::io;

#[derive(Debug)]
pub enum Error {
    /// An I/O operation failed; `context` says what was being attempted.
    Io { context: String, source: io::Error },
    /// The safety policy refused the drive or the image.
    Refused(String),
    /// Bad input from the user (wrong kind of path, malformed checksum, ...).
    Invalid(String),
    /// A checksum did not match.
    Checksum {
        what: &'static str,
        expected: String,
        actual: String,
    },
    /// An external helper (umount, eject) failed.
    Command(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io { context, source } => write!(f, "{context}: {source}"),
            Error::Refused(m) | Error::Invalid(m) | Error::Command(m) => f.write_str(m),
            Error::Checksum {
                what,
                expected,
                actual,
            } => write!(
                f,
                "{what} checksum mismatch (expected {expected}, got {actual})"
            ),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

/// Attach a human-readable context to an `io::Result`.
pub trait IoContext<T> {
    fn ctx(self, context: impl Into<String>) -> Result<T>;
}

impl<T> IoContext<T> for io::Result<T> {
    fn ctx(self, context: impl Into<String>) -> Result<T> {
        self.map_err(|source| Error::Io {
            context: context.into(),
            source,
        })
    }
}
