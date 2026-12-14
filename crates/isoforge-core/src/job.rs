//! The complete write job, split into two steps so a user can review it first:
//!
//! 1. [`preflight`] inspects the image and the target and changes nothing.
//! 2. [`execute`] checks the image checksum, unmounts the drive, writes,
//!    verifies, and ejects.

use std::fs;
use std::os::unix::fs::FileTypeExt;
use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::device::{self, Disk};
use crate::error::{Error, IoContext, Result};
use crate::event::{Event, Phase};
use crate::safety::{self, Policy};
use crate::sidecar;
use crate::source::{self, ImageInfo};
use crate::writer::{self, WriteOptions, WriteOutcome};

#[derive(Debug, Clone)]
pub struct Options {
    pub verify: bool,
    pub eject: bool,
    pub allow_internal: bool,
    /// Test-only: allow the target to be an ordinary file.
    pub allow_regular_file: bool,
    /// Explicit expected SHA-256. When `None`, a sidecar checksum file is used if present.
    pub expected_sha256: Option<String>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            verify: true,
            eject: true,
            allow_internal: false,
            allow_regular_file: false,
            expected_sha256: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Plan {
    pub image: ImageInfo,
    pub target: PathBuf,
    /// Set when the target is a whole drive.
    pub disk: Option<Disk>,
    pub expected_sha256: Option<String>,
    pub checksum_source: Option<PathBuf>,
    pub options: Options,
}

/// Validate everything without touching the target.
pub fn preflight(image: &Path, target: &Path, options: Options) -> Result<Plan> {
    let info = source::inspect(image)?;

    let (expected_sha256, checksum_source) = match options.expected_sha256.as_deref() {
        Some(h) => (Some(sidecar::normalize_sha256(h)?), None),
        None => match sidecar::find_for_image(image)? {
            Some((h, p)) => (Some(h), Some(p)),
            None => (None, None),
        },
    };

    let meta = fs::metadata(target).ctx(format!("cannot access {}", target.display()))?;
    let disk = if meta.file_type().is_block_device() {
        let name = device::name_from_path(target)?;
        let disk = device::find_disk(&name)?.ok_or_else(|| {
            Error::Refused(format!(
                "{} is not a whole drive. Partitions can't be written to; \
                 use the drive itself, e.g. /dev/sdb.",
                target.display()
            ))
        })?;
        safety::check_target(
            &disk,
            info.raw_size,
            &Policy {
                allow_internal: options.allow_internal,
            },
        )?;
        Some(disk)
    } else if meta.is_file() {
        if !options.allow_regular_file {
            return Err(Error::Refused(format!(
                "{} is a regular file, not a drive. Pass --allow-regular-file to write to a file (for testing).",
                target.display()
            )));
        }
        None
    } else {
        return Err(Error::Refused(format!(
            "{} is not a drive",
            target.display()
        )));
    };

    Ok(Plan {
        image: info,
        target: target.to_path_buf(),
        disk,
        expected_sha256,
        checksum_source,
        options,
    })
}

/// Carry out a plan. Emits progress through `emit` and returns the outcome.
pub fn execute(plan: &Plan, emit: &mut dyn FnMut(Event)) -> Result<WriteOutcome> {
    let started = Instant::now();

    if let Some(expected) = &plan.expected_sha256 {
        if let Some(src) = &plan.checksum_source {
            emit(Event::Log {
                message: format!("Checksum from {}", src.display()),
            });
        }
        emit(Event::Phase {
            phase: Phase::Checking,
        });
        let total = plan.image.raw_size.unwrap_or(0);
        let check_started = Instant::now();
        let actual = source::hash_source(&plan.image, &mut |done| {
            emit(Event::progress(Phase::Checking, done, total, check_started));
        })?;
        if actual != *expected {
            return Err(Error::Checksum {
                what: "image",
                expected: expected.clone(),
                actual,
            });
        }
        emit(Event::Log {
            message: "Image checksum matches. Safe to write.".into(),
        });
    }

    if let Some(disk) = &plan.disk {
        emit(Event::Phase {
            phase: Phase::Unmounting,
        });
        for mp in device::unmount_partitions(disk)? {
            emit(Event::Log {
                message: format!("Unmounted {mp}"),
            });
        }
        // Re-check after unmounting: the drive may have changed since preflight.
        let fresh = device::find_disk(&disk.name)?
            .ok_or_else(|| Error::Refused(format!("{} disappeared", disk.path.display())))?;
        safety::check_target(
            &fresh,
            plan.image.raw_size,
            &Policy {
                allow_internal: plan.options.allow_internal,
            },
        )?;
    }

    let outcome = writer::write_image(
        &plan.image,
        &plan.target,
        &WriteOptions {
            verify: plan.options.verify,
            ..WriteOptions::default()
        },
        emit,
    )?;

    if plan.options.eject && plan.disk.is_some() {
        emit(Event::Phase {
            phase: Phase::Ejecting,
        });
        match device::eject(&plan.target) {
            Ok(()) => emit(Event::Log {
                message: "Drive ejected. It is safe to unplug.".into(),
            }),
            Err(e) => emit(Event::Log {
                message: format!(
                    "Could not eject ({e}). Wait for the light to stop before unplugging."
                ),
            }),
        }
    }

    emit(Event::Done {
        bytes: outcome.bytes,
        sha256: outcome.sha256.clone(),
        verified: outcome.verified,
        seconds: started.elapsed().as_secs_f64(),
    });
    Ok(outcome)
}

/// Preflight and execute in one call.
pub fn run(
    image: &Path,
    target: &Path,
    options: Options,
    emit: &mut dyn FnMut(Event),
) -> Result<WriteOutcome> {
    let plan = preflight(image, target, options)?;
    execute(&plan, emit)
}
