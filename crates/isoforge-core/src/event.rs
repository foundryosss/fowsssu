use std::time::Instant;

use serde::{Deserialize, Serialize};

/// The stages of a write, in the order they happen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    Checking,
    Unmounting,
    Writing,
    Verifying,
    Ejecting,
}

impl Phase {
    pub fn label(self) -> &'static str {
        match self {
            Phase::Checking => "Checking image",
            Phase::Unmounting => "Preparing drive",
            Phase::Writing => "Writing image",
            Phase::Verifying => "Verifying write",
            Phase::Ejecting => "Ejecting drive",
        }
    }
}

/// Events emitted during a job. Serialized one-per-line as JSON for the GUI.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    Phase {
        phase: Phase,
    },
    /// `total` is 0 when the size is not known (compressed images).
    Progress {
        phase: Phase,
        done: u64,
        total: u64,
        bytes_per_sec: u64,
    },
    Log {
        message: String,
    },
    Done {
        bytes: u64,
        sha256: String,
        verified: bool,
        seconds: f64,
    },
    Error {
        message: String,
    },
}

impl Event {
    pub fn progress(phase: Phase, done: u64, total: u64, started: Instant) -> Event {
        let secs = started.elapsed().as_secs_f64();
        let bytes_per_sec = if secs > 0.0 {
            (done as f64 / secs) as u64
        } else {
            0
        };
        Event::Progress {
            phase,
            done,
            total,
            bytes_per_sec,
        }
    }
}
