//! End-to-end tests of the write pipeline, using ordinary files as targets.
//! Real drives go through the same code; only the drive-specific safety
//! checks (sysfs, mounts) are exercised by unit tests instead.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use isoforge_core::job::{self, Options};
use isoforge_core::source::{self, Compression};
use isoforge_core::{Error, Event};
use sha2::{Digest, Sha256};
use tempfile::TempDir;

const IMAGE_LEN: usize = 3 * 1024 * 1024 + 12345;
const TARGET_LEN: usize = 8 * 1024 * 1024;

/// Deterministic, incompressible-ish bytes with an ISO 9660 signature and a boot signature.
fn make_image() -> Vec<u8> {
    let mut data = vec![0u8; IMAGE_LEN];
    let mut x: u32 = 0x1234_5678;
    for b in data.iter_mut() {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        *b = x as u8;
    }
    data[0x8001..0x8006].copy_from_slice(b"CD001");
    data[510] = 0x55;
    data[511] = 0xAA;
    data
}

fn sha256_hex(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn write_file(path: &Path, bytes: &[u8]) {
    let mut f = File::create(path).unwrap();
    f.write_all(bytes).unwrap();
}

/// A pre-filled target so we can tell whether anything was written to it.
fn make_target(dir: &Path) -> PathBuf {
    let p = dir.join("target.img");
    write_file(&p, &vec![0xAAu8; TARGET_LEN]);
    p
}

fn test_options(expected: Option<String>) -> Options {
    Options {
        verify: true,
        eject: false,
        allow_internal: false,
        allow_regular_file: true,
        expected_sha256: expected,
    }
}

fn compress(kind: Compression, raw: &[u8]) -> Vec<u8> {
    use std::io::Write as _;
    match kind {
        Compression::Raw => raw.to_vec(),
        Compression::Gzip => {
            let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
            e.write_all(raw).unwrap();
            e.finish().unwrap()
        }
        Compression::Xz => {
            let mut e = xz2::write::XzEncoder::new(Vec::new(), 1);
            e.write_all(raw).unwrap();
            e.finish().unwrap()
        }
        Compression::Bzip2 => {
            let mut e = bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::fast());
            e.write_all(raw).unwrap();
            e.finish().unwrap()
        }
        Compression::Zstd => zstd::stream::encode_all(raw, 1).unwrap(),
    }
}

#[test]
fn detects_format_from_content_not_extension() {
    let dir = TempDir::new().unwrap();
    // An xz stream misleadingly named .iso must still be recognised.
    let path = dir.path().join("misnamed.iso");
    write_file(&path, &compress(Compression::Xz, &make_image()));
    let info = source::inspect(&path).unwrap();
    assert_eq!(info.compression, Compression::Xz);
    assert_eq!(info.raw_size, None);
}

#[test]
fn inspect_recognises_hybrid_iso() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("ubuntu.iso");
    write_file(&path, &make_image());
    let info = source::inspect(&path).unwrap();
    assert_eq!(info.compression, Compression::Raw);
    assert!(info.iso9660);
    assert!(info.hybrid_mbr);
    assert_eq!(info.raw_size, Some(IMAGE_LEN as u64));
}

#[test]
fn writes_and_verifies_every_supported_format() {
    let raw = make_image();
    for kind in [
        Compression::Raw,
        Compression::Gzip,
        Compression::Xz,
        Compression::Bzip2,
        Compression::Zstd,
    ] {
        let dir = TempDir::new().unwrap();
        let img = dir.path().join("image.iso.bin");
        write_file(&img, &compress(kind, &raw));
        let target = make_target(dir.path());

        let mut events: Vec<Event> = Vec::new();
        let outcome = job::run(&img, &target, test_options(None), &mut |e| events.push(e))
            .unwrap_or_else(|e| panic!("{kind:?} failed: {e}"));

        assert_eq!(outcome.bytes, IMAGE_LEN as u64, "{kind:?} byte count");
        assert_eq!(outcome.sha256, sha256_hex(&raw), "{kind:?} hash");
        assert!(outcome.verified, "{kind:?} should be verified");

        let on_disk = fs::read(&target).unwrap();
        assert_eq!(&on_disk[..IMAGE_LEN], &raw[..], "{kind:?} contents");
        // Bytes past the image are untouched.
        assert!(on_disk[IMAGE_LEN..].iter().all(|&b| b == 0xAA));

        assert!(events
            .iter()
            .any(|e| matches!(e, Event::Done { verified: true, .. })));
    }
}

#[test]
fn sidecar_checksum_is_found_and_matches() {
    let dir = TempDir::new().unwrap();
    let raw = make_image();
    let img = dir.path().join("distro.iso");
    write_file(&img, &raw);
    write_file(
        &dir.path().join("distro.iso.sha256"),
        format!("{}  distro.iso\n", sha256_hex(&raw)).as_bytes(),
    );
    let target = make_target(dir.path());

    let mut logs = Vec::new();
    job::run(&img, &target, test_options(None), &mut |e| {
        if let Event::Log { message } = e {
            logs.push(message);
        }
    })
    .unwrap();
    assert!(logs.iter().any(|m| m.starts_with("Checksum from")));
    assert!(logs.iter().any(|m| m.contains("matches")));
}

#[test]
fn bad_checksum_stops_before_the_drive_is_touched() {
    let dir = TempDir::new().unwrap();
    let raw = make_image();
    let img = dir.path().join("distro.iso");
    write_file(&img, &raw);
    let target = make_target(dir.path());
    let before = fs::read(&target).unwrap();

    let wrong = "0".repeat(64);
    let err = job::run(&img, &target, test_options(Some(wrong)), &mut |_| {}).unwrap_err();
    assert!(
        matches!(err, Error::Checksum { what: "image", .. }),
        "got {err}"
    );

    assert_eq!(
        fs::read(&target).unwrap(),
        before,
        "target must be untouched"
    );
}

#[test]
fn explicit_checksum_for_compressed_image_is_checked_on_decompressed_bytes() {
    let dir = TempDir::new().unwrap();
    let raw = make_image();
    let img = dir.path().join("distro.iso.xz");
    write_file(&img, &compress(Compression::Xz, &raw));
    let target = make_target(dir.path());

    // The published hash is of the uncompressed ISO, which is what users copy.
    job::run(
        &img,
        &target,
        test_options(Some(sha256_hex(&raw))),
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(&fs::read(&target).unwrap()[..IMAGE_LEN], &raw[..]);
}

#[test]
fn refuses_plain_files_unless_test_mode() {
    let dir = TempDir::new().unwrap();
    let img = dir.path().join("a.iso");
    write_file(&img, &make_image());
    let target = make_target(dir.path());

    let mut opts = test_options(None);
    opts.allow_regular_file = false;
    let err = job::preflight(&img, &target, opts).unwrap_err();
    assert!(matches!(err, Error::Refused(_)), "got {err}");
}

#[test]
fn empty_image_is_rejected() {
    let dir = TempDir::new().unwrap();
    let img = dir.path().join("empty.iso");
    write_file(&img, &[]);
    assert!(matches!(source::inspect(&img), Err(Error::Invalid(_))));
}

#[test]
fn file_targets_skip_the_drive_size_gate() {
    let dir = TempDir::new().unwrap();
    let img = dir.path().join("big.iso");
    write_file(&img, &make_image());
    // Regular files grow, so the size gate only applies to block devices;
    // this asserts the preflight still succeeds for a file target.
    let target = dir.path().join("small.img");
    write_file(&target, &[0u8; 16]);
    assert!(job::preflight(&img, &target, test_options(None)).is_ok());
}
