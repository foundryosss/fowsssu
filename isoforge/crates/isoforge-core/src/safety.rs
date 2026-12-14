//! The rules that decide whether a drive may be written to.
//!
//! Kept free of I/O so every rule is unit-tested against constructed drives.

use crate::device::Disk;
use crate::error::{Error, Result};
use crate::util::human_bytes;

#[derive(Debug, Clone, Copy, Default)]
pub struct Policy {
    /// Permit internal (non-USB, non-removable) drives. Off by default.
    pub allow_internal: bool,
}

/// Returns `Ok` only if the image can be written to `disk` under `policy`.
pub fn check_target(disk: &Disk, image_size: Option<u64>, policy: &Policy) -> Result<()> {
    let path = disk.path.display();

    if disk.size_bytes == 0 {
        return Err(Error::Refused(format!("{path} reports no media")));
    }
    if let Some(reason) = disk.protected_reasons.first() {
        return Err(Error::Refused(format!(
            "{path} is protected: {reason}. Refusing to write to it."
        )));
    }
    if disk.read_only {
        return Err(Error::Refused(format!("{path} is write-protected")));
    }
    if !disk.is_removable_or_usb() && !policy.allow_internal {
        return Err(Error::Refused(format!(
            "{path} is an internal drive, not USB or removable. \
             Pass --allow-internal if you really mean it."
        )));
    }
    if let Some(size) = image_size {
        if size > disk.size_bytes {
            return Err(Error::Refused(format!(
                "the image is {} but {path} is only {}",
                human_bytes(size),
                human_bytes(disk.size_bytes)
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::Partition;
    use std::path::PathBuf;

    fn usb_stick() -> Disk {
        Disk {
            name: "sdb".into(),
            path: PathBuf::from("/dev/sdb"),
            size_bytes: 16_000_000_000,
            vendor: "SanDisk".into(),
            model: "Ultra".into(),
            removable: true,
            usb: true,
            read_only: false,
            partitions: vec![Partition {
                name: "sdb1".into(),
                mountpoint: Some("/media/me/STICK".into()),
            }],
            protected_reasons: vec![],
        }
    }

    fn strict() -> Policy {
        Policy::default()
    }

    #[test]
    fn accepts_a_plain_usb_stick() {
        assert!(check_target(&usb_stick(), Some(4_000_000_000), &strict()).is_ok());
    }

    #[test]
    fn refuses_protected_drives_even_with_allow_internal() {
        let mut d = usb_stick();
        d.protected_reasons.push("/dev/sdb1 is mounted at /".into());
        let policy = Policy {
            allow_internal: true,
        };
        assert!(matches!(
            check_target(&d, None, &policy),
            Err(Error::Refused(m)) if m.contains("protected")
        ));
    }

    #[test]
    fn refuses_internal_drives_unless_allowed() {
        let mut d = usb_stick();
        d.removable = false;
        d.usb = false;
        assert!(check_target(&d, None, &strict()).is_err());
        assert!(check_target(
            &d,
            None,
            &Policy {
                allow_internal: true
            }
        )
        .is_ok());
    }

    #[test]
    fn refuses_images_larger_than_the_drive() {
        let d = usb_stick();
        assert!(check_target(&d, Some(d.size_bytes + 1), &strict()).is_err());
        assert!(check_target(&d, Some(d.size_bytes), &strict()).is_ok());
    }

    #[test]
    fn refuses_read_only_and_empty_drives() {
        let mut ro = usb_stick();
        ro.read_only = true;
        assert!(check_target(&ro, None, &strict()).is_err());

        let mut empty = usb_stick();
        empty.size_bytes = 0;
        assert!(check_target(&empty, None, &strict()).is_err());
    }
}
