//! Exercises the real block-device path (O_EXCL, BLKGETSIZE64, cache flush,
//! read-back verification) against a spare loop device.
//!
//! This destroys the device's contents, so it is ignored by default:
//!
//! ```sh
//! sudo ISOFORGE_TEST_DEVICE=/dev/loop0 \
//!     cargo test -p isoforge-core --test loop_device -- --ignored
//! ```

use std::fs;
use std::io::Write;

use isoforge_core::source;
use isoforge_core::util::to_hex;
use isoforge_core::writer::{self, WriteOptions};
use isoforge_core::Event;
use sha2::{Digest, Sha256};

#[test]
#[ignore = "destructive: needs root and ISOFORGE_TEST_DEVICE=/dev/loopN"]
fn writes_and_verifies_a_real_block_device() {
    let Ok(dev) = std::env::var("ISOFORGE_TEST_DEVICE") else {
        eprintln!("ISOFORGE_TEST_DEVICE not set; skipping");
        return;
    };

    let dir = tempfile::TempDir::new().unwrap();
    let img = dir.path().join("test.img");
    let mut data = vec![0u8; 5 * 1024 * 1024 + 777];
    for (i, b) in data.iter_mut().enumerate() {
        *b = (i.wrapping_mul(2_654_435_761) >> 13) as u8;
    }
    fs::File::create(&img).unwrap().write_all(&data).unwrap();
    let expected = to_hex(Sha256::digest(&data).as_slice());

    let info = source::inspect(&img).unwrap();
    let mut verified_seen = false;
    let outcome = writer::write_image(
        &info,
        std::path::Path::new(&dev),
        &WriteOptions::default(),
        &mut |e| {
            if let Event::Phase { phase } = e {
                verified_seen |= phase == isoforge_core::Phase::Verifying;
            }
        },
    )
    .expect("write to block device failed");

    assert_eq!(outcome.sha256, expected);
    assert!(outcome.verified);
    assert!(verified_seen, "verification phase should have run");

    // Independent check: read the device back with plain std I/O.
    let back = fs::read(&dev).unwrap();
    assert_eq!(&back[..data.len()], &data[..]);
}
