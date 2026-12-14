//! Streams an image onto a drive and reads it back to prove the write.
//!
//! The SHA-256 of the bytes as they go out is compared with a SHA-256 of
//! what comes back off the drive after the kernel cache has been dropped.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
use std::os::unix::io::AsRawFd;
use std::path::Path;
use std::time::Instant;

use sha2::{Digest, Sha256};

use crate::error::{Error, IoContext, Result};
use crate::event::{Event, Phase};
use crate::source::{self, read_up_to, ImageInfo};
use crate::util::{to_hex, CHUNK};

// Linux block-device ioctls (from <linux/fs.h>).
const BLKGETSIZE64: libc::c_ulong = 0x8008_1272;
const BLKFLUSHBUF: libc::c_ulong = 0x1261;

#[derive(Debug, Clone)]
pub struct WriteOptions {
    /// Read the drive back and compare hashes.
    pub verify: bool,
    /// Flush to the device every this many bytes so progress reflects real
    /// progress, not the page cache.
    pub fsync_every: u64,
}

impl Default for WriteOptions {
    fn default() -> Self {
        Self {
            verify: true,
            fsync_every: 256 << 20,
        }
    }
}

#[derive(Debug, Clone)]
pub struct WriteOutcome {
    pub bytes: u64,
    pub sha256: String,
    pub verified: bool,
}

/// Write `info` (decompressing as needed) to `target`.
pub fn write_image(
    info: &ImageInfo,
    target: &Path,
    opts: &WriteOptions,
    emit: &mut dyn FnMut(Event),
) -> Result<WriteOutcome> {
    let is_block = fs::metadata(target)
        .ctx(format!("cannot access {}", target.display()))?
        .file_type()
        .is_block_device();

    // O_EXCL on a block device fails if anything else holds it (a mounted
    // partition, udisks, a running formatter), so nothing can change the
    // drive underneath us while we write.
    let mut out = OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_EXCL)
        .open(target)
        .ctx(format!("cannot open {} for writing", target.display()))?;

    let capacity = if is_block {
        Some(block_size(&out)?)
    } else {
        None
    };
    if let (Some(size), Some(cap)) = (info.raw_size, capacity) {
        if size > cap {
            return Err(Error::Refused(format!(
                "the image ({} bytes) is larger than the drive ({cap} bytes)",
                size
            )));
        }
    }

    let total = info.raw_size.unwrap_or(0);
    let mut src = source::open_decoded(info)?;
    let mut buf = vec![0u8; CHUNK];
    let mut hasher = Sha256::new();
    let mut written = 0u64;
    let mut synced = 0u64;
    let started = Instant::now();
    let mut last_report = started;

    emit(Event::Phase {
        phase: Phase::Writing,
    });
    loop {
        let n = read_up_to(src.as_mut(), &mut buf).ctx("reading image")?;
        if n == 0 {
            break;
        }
        if let Some(cap) = capacity {
            if written + n as u64 > cap {
                return Err(Error::Refused(format!(
                    "the image is larger than {} (it does not fit)",
                    target.display()
                )));
            }
        }
        hasher.update(&buf[..n]);
        out.write_all(&buf[..n])
            .ctx(format!("writing to {}", target.display()))?;
        written += n as u64;

        if written - synced >= opts.fsync_every {
            out.sync_data().ctx("flushing data to the drive")?;
            synced = written;
        }
        if last_report.elapsed().as_millis() >= 200 {
            last_report = Instant::now();
            emit(Event::progress(Phase::Writing, written, total, started));
        }
    }
    emit(Event::progress(Phase::Writing, written, total, started));

    out.sync_all().ctx("flushing data to the drive")?;
    if is_block {
        flush_buffers(&out);
    }
    drop(out);

    let sha256 = to_hex(hasher.finalize().as_slice());
    let verified = if opts.verify {
        verify_readback(target, written, &sha256, emit)?;
        true
    } else {
        false
    };

    Ok(WriteOutcome {
        bytes: written,
        sha256,
        verified,
    })
}

fn verify_readback(
    target: &Path,
    len: u64,
    expected: &str,
    emit: &mut dyn FnMut(Event),
) -> Result<()> {
    emit(Event::Phase {
        phase: Phase::Verifying,
    });
    let mut dev = File::open(target).ctx(format!("cannot reopen {}", target.display()))?;
    // Drop cached pages for this file so the read really goes to the device.
    unsafe {
        libc::posix_fadvise(dev.as_raw_fd(), 0, 0, libc::POSIX_FADV_DONTNEED);
    }

    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; CHUNK];
    let mut remaining = len;
    let mut done = 0u64;
    let started = Instant::now();
    let mut last_report = started;

    while remaining > 0 {
        let want = remaining.min(CHUNK as u64) as usize;
        let n = read_up_to(&mut dev, &mut buf[..want]).ctx("reading back from the drive")?;
        if n == 0 {
            return Err(Error::Invalid(
                "the drive ended early during verification".into(),
            ));
        }
        hasher.update(&buf[..n]);
        remaining -= n as u64;
        done += n as u64;
        if last_report.elapsed().as_millis() >= 200 {
            last_report = Instant::now();
            emit(Event::progress(Phase::Verifying, done, len, started));
        }
    }
    emit(Event::progress(Phase::Verifying, done, len, started));

    let actual = to_hex(hasher.finalize().as_slice());
    if actual != expected {
        return Err(Error::Checksum {
            what: "read-back of the drive",
            expected: expected.to_string(),
            actual,
        });
    }
    Ok(())
}

fn block_size(f: &File) -> Result<u64> {
    let mut size: u64 = 0;
    let rc = unsafe { libc::ioctl(f.as_raw_fd(), BLKGETSIZE64 as _, &mut size as *mut u64) };
    if rc != 0 {
        return Err(Error::Io {
            context: "cannot read drive size".into(),
            source: std::io::Error::last_os_error(),
        });
    }
    Ok(size)
}

fn flush_buffers(f: &File) {
    // Best effort: invalidates the block-layer cache so verification reads the medium.
    unsafe {
        libc::ioctl(f.as_raw_fd(), BLKFLUSHBUF as _);
    }
}
