//! Drive discovery from sysfs (`/sys/block`) and the mount/swap tables.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Serialize;

use crate::error::{Error, IoContext, Result};

const SYS_BLOCK: &str = "/sys/block";

/// Kernel device families that are never a sensible write target.
const SKIP_PREFIXES: &[&str] = &["loop", "ram", "zram", "sr", "fd", "dm-", "md", "nbd", "rbd"];

#[derive(Debug, Clone, Serialize)]
pub struct Partition {
    /// Kernel name, e.g. `sdb1`.
    pub name: String,
    pub mountpoint: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Disk {
    /// Kernel name, e.g. `sdb`.
    pub name: String,
    /// `/dev/sdb`.
    pub path: PathBuf,
    pub size_bytes: u64,
    pub vendor: String,
    pub model: String,
    pub removable: bool,
    pub usb: bool,
    pub read_only: bool,
    pub partitions: Vec<Partition>,
    /// Non-empty when the drive must never be written to: it holds the running
    /// system, is used as swap, or is held by LVM/RAID/encryption.
    pub protected_reasons: Vec<String>,
}

impl Disk {
    pub fn display_name(&self) -> String {
        let parts: Vec<&str> = [self.vendor.as_str(), self.model.as_str()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect();
        if parts.is_empty() {
            "Unknown drive".to_string()
        } else {
            parts.join(" ")
        }
    }

    pub fn is_removable_or_usb(&self) -> bool {
        self.removable || self.usb
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mount {
    pub source: String,
    pub target: String,
}

/// Parse `/proc/mounts`.
pub fn parse_mounts(text: &str) -> Vec<Mount> {
    text.lines()
        .filter_map(|line| {
            let mut it = line.split_whitespace();
            let source = it.next()?;
            let target = it.next()?;
            Some(Mount {
                source: unescape(source),
                target: unescape(target),
            })
        })
        .collect()
}

/// Parse `/proc/swaps` (the first line is a header).
pub fn parse_swaps(text: &str) -> Vec<String> {
    text.lines()
        .skip(1)
        .filter_map(|l| l.split_whitespace().next())
        .map(unescape)
        .collect()
}

/// `/proc/mounts` escapes space, tab, newline and backslash as `\040` and so on.
fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let is_octal = |c: u8| (b'0'..=b'7').contains(&c);
        if b[i] == b'\\' && i + 3 < b.len() && b[i + 1..i + 4].iter().all(|&c| is_octal(c)) {
            out.push((b[i + 1] - b'0') * 64 + (b[i + 2] - b'0') * 8 + (b[i + 3] - b'0'));
            i += 4;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Mount points whose loss would break the running system.
pub fn is_critical_mountpoint(mp: &str) -> bool {
    const CRITICAL: &[&str] = &[
        "/boot", "/efi", "/home", "/usr", "/var", "/etc", "/root", "/opt", "/srv", "/nix",
    ];
    if mp == "/" {
        return true;
    }
    CRITICAL
        .iter()
        .any(|c| mp == *c || mp.starts_with(&format!("{c}/")))
}

fn read_trim(path: impl AsRef<Path>) -> String {
    fs::read_to_string(path)
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

fn has_entries(path: &Path) -> bool {
    fs::read_dir(path)
        .map(|mut d| d.next().is_some())
        .unwrap_or(false)
}

fn read_disk(name: &str, mounts: &[Mount], swaps: &[String]) -> Option<Disk> {
    if SKIP_PREFIXES.iter().any(|p| name.starts_with(p)) {
        return None;
    }
    let base = Path::new(SYS_BLOCK).join(name);
    if !base.is_dir() {
        return None;
    }

    let size_bytes = read_trim(base.join("size")).parse::<u64>().unwrap_or(0) * 512;
    let removable = read_trim(base.join("removable")) == "1";
    let read_only = read_trim(base.join("ro")) == "1";
    let vendor = read_trim(base.join("device/vendor"));
    let model = read_trim(base.join("device/model"));
    let usb = fs::canonicalize(&base)
        .map(|p| p.to_string_lossy().contains("/usb"))
        .unwrap_or(false);

    let mut protected = Vec::new();
    let mut partitions = Vec::new();
    let mut held = has_entries(&base.join("holders"));

    // A filesystem written straight onto the whole drive (no partition table).
    let whole_dev = format!("/dev/{name}");
    if let Some(m) = mounts.iter().find(|m| m.source == whole_dev) {
        partitions.push(Partition {
            name: name.to_string(),
            mountpoint: Some(m.target.clone()),
        });
    }

    if let Ok(entries) = fs::read_dir(&base) {
        for entry in entries.flatten() {
            let p = entry.path();
            if !p.join("partition").exists() {
                continue;
            }
            let pname = entry.file_name().to_string_lossy().into_owned();
            let dev = format!("/dev/{pname}");
            let mountpoint = mounts
                .iter()
                .find(|m| m.source == dev)
                .map(|m| m.target.clone());
            if swaps.contains(&dev) {
                protected.push(format!("{dev} is used as swap"));
            }
            if has_entries(&p.join("holders")) {
                held = true;
            }
            partitions.push(Partition {
                name: pname,
                mountpoint,
            });
        }
    }
    partitions.sort_by(|a, b| a.name.cmp(&b.name));

    for part in &partitions {
        if let Some(mp) = &part.mountpoint {
            if is_critical_mountpoint(mp) {
                protected.push(format!(
                    "{} is mounted at {mp}, which the running system needs",
                    part.name
                ));
            }
        }
    }
    if held {
        protected.push(format!("{name} is in use by LVM, RAID or encryption"));
    }

    Some(Disk {
        name: name.to_string(),
        path: PathBuf::from(&whole_dev),
        size_bytes,
        vendor,
        model,
        removable,
        usb,
        read_only,
        partitions,
        protected_reasons: protected,
    })
}

fn load_tables() -> (Vec<Mount>, Vec<String>) {
    let mounts = fs::read_to_string("/proc/mounts")
        .map(|t| parse_mounts(&t))
        .unwrap_or_default();
    let swaps = fs::read_to_string("/proc/swaps")
        .map(|t| parse_swaps(&t))
        .unwrap_or_default();
    (mounts, swaps)
}

/// Every whole drive the kernel knows about, sorted by name.
pub fn list_disks() -> Result<Vec<Disk>> {
    let (mounts, swaps) = load_tables();
    let mut out = Vec::new();
    for entry in fs::read_dir(SYS_BLOCK).ctx("cannot read /sys/block")? {
        let entry = entry.ctx("cannot read /sys/block")?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Some(d) = read_disk(&name, &mounts, &swaps) {
            out.push(d);
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

/// A single whole drive by kernel name. `None` for partitions and unknown names.
pub fn find_disk(name: &str) -> Result<Option<Disk>> {
    let (mounts, swaps) = load_tables();
    Ok(read_disk(name, &mounts, &swaps))
}

/// `/dev/sdb` (or a symlink to it) -> `sdb`.
pub fn name_from_path(path: &Path) -> Result<String> {
    let canon = fs::canonicalize(path).ctx(format!("cannot resolve {}", path.display()))?;
    if !canon.starts_with("/dev/") {
        return Err(Error::Invalid(format!(
            "{} is not a device under /dev",
            path.display()
        )));
    }
    Ok(canon
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default())
}

/// Unmount every mounted volume on the drive. Returns the mount points released.
pub fn unmount_partitions(disk: &Disk) -> Result<Vec<String>> {
    let mut released = Vec::new();
    for part in &disk.partitions {
        if let Some(mp) = &part.mountpoint {
            let out = Command::new("umount")
                .arg(mp)
                .output()
                .ctx("cannot run umount")?;
            if !out.status.success() {
                return Err(Error::Command(format!(
                    "could not unmount {mp}: {}. Close any program using it and try again.",
                    String::from_utf8_lossy(&out.stderr).trim()
                )));
            }
            released.push(mp.clone());
        }
    }
    Ok(released)
}

/// Ask the kernel to power the drive down so it can be unplugged safely.
pub fn eject(path: &Path) -> Result<()> {
    let out = Command::new("eject")
        .arg(path)
        .output()
        .ctx("cannot run eject")?;
    if out.status.success() {
        Ok(())
    } else {
        Err(Error::Command(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_mounts_with_escapes() {
        let text = "/dev/sdb1 /media/me/My\\040Stick vfat rw 0 0\n/dev/sda2 / ext4 rw 0 0\n";
        let m = parse_mounts(text);
        assert_eq!(m[0].source, "/dev/sdb1");
        assert_eq!(m[0].target, "/media/me/My Stick");
        assert_eq!(m[1].target, "/");
    }

    #[test]
    fn parses_swaps_skipping_header() {
        let text = "Filename\tType\tSize\n/dev/sda3 partition 2097148 0 -2\n";
        assert_eq!(parse_swaps(text), vec!["/dev/sda3".to_string()]);
    }

    #[test]
    fn critical_mountpoints() {
        assert!(is_critical_mountpoint("/"));
        assert!(is_critical_mountpoint("/boot/efi"));
        assert!(is_critical_mountpoint("/home"));
        assert!(is_critical_mountpoint("/usr/lib"));
        assert!(!is_critical_mountpoint("/media/me/stick"));
        assert!(!is_critical_mountpoint("/run/media/me/stick"));
        assert!(!is_critical_mountpoint("/homework"));
    }
}
