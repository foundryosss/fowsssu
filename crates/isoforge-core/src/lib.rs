//! IsoForge engine.
//!
//! * [`source`] detects what an image really is (by magic bytes, not file name)
//!   and opens it through the right decompressor.
//! * [`device`] discovers drives from sysfs and `/proc`.
//! * [`safety`] decides whether a drive may be written to at all.
//! * [`writer`] streams the image to the drive and reads it back to verify.
//! * [`job`] ties it together into the sequence used by the CLI and the GUI.

pub mod device;
pub mod error;
pub mod event;
pub mod job;
pub mod safety;
pub mod sidecar;
pub mod source;
pub mod util;
pub mod writer;

pub use error::{Error, Result};
pub use event::{Event, Phase};
