//! Image inspection and streaming decompression.
//!
//! The format is decided from the file's first bytes, never from its name,
//! so a mislabelled `.iso` that is really xz-compressed still works.

use std::fs::{self, File};
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::error::{Error, IoContext, Result};
use crate::util::{to_hex, CHUNK};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Compression {
    Raw,
    Gzip,
    Xz,
    Bzip2,
    Zstd,
}

impl Compression {
    pub fn label(self) -> &'static str {
        match self {
            Compression::Raw => "raw",
            Compression::Gzip => "gzip",
            Compression::Xz => "xz",
            Compression::Bzip2 => "bzip2",
            Compression::Zstd => "zstd",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ImageInfo {
    pub path: PathBuf,
    pub compression: Compression,
    /// Size of the file on disk.
    pub file_size: u64,
    /// Size once decompressed. Only known for uncompressed images.
    pub raw_size: Option<u64>,
    pub iso9660: bool,
    /// Carries the 0x55AA boot signature, so it can boot from USB without tooling.
    pub hybrid_mbr: bool,
}

impl ImageInfo {
    pub fn describe(&self) -> String {
        let kind = if self.iso9660 {
            "ISO 9660"
        } else {
            "disk image"
        };
        let hybrid = if self.hybrid_mbr {
            " (hybrid, USB-bootable)"
        } else {
            ""
        };
        match self.compression {
            Compression::Raw => format!("{kind}{hybrid}"),
            c => format!("{kind}{hybrid}, {} compressed", c.label()),
        }
    }
}

/// Identify a compression format from the first bytes of a file.
pub fn detect_compression(magic: &[u8]) -> Compression {
    if magic.starts_with(&[0x1f, 0x8b]) {
        Compression::Gzip
    } else if magic.starts_with(&[0xFD, b'7', b'z', b'X', b'Z', 0x00]) {
        Compression::Xz
    } else if magic.starts_with(b"BZh") {
        Compression::Bzip2
    } else if magic.starts_with(&[0x28, 0xB5, 0x2F, 0xFD]) {
        Compression::Zstd
    } else {
        Compression::Raw
    }
}

pub fn inspect(path: &Path) -> Result<ImageInfo> {
    let meta = fs::metadata(path).ctx(format!("cannot read {}", path.display()))?;
    if !meta.is_file() {
        return Err(Error::Invalid(format!(
            "{} is not a regular file",
            path.display()
        )));
    }
    let file_size = meta.len();
    if file_size == 0 {
        return Err(Error::Invalid(format!("{} is empty", path.display())));
    }

    let mut f = File::open(path).ctx(format!("cannot open {}", path.display()))?;
    let mut magic = [0u8; 6];
    let n = read_up_to(&mut f, &mut magic).ctx("reading image header")?;
    let compression = detect_compression(&magic[..n]);

    let (iso9660, hybrid_mbr) = if compression == Compression::Raw {
        (
            [0x8001u64, 0x8801, 0x9001]
                .iter()
                .any(|&off| read_at_eq(&mut f, off, b"CD001")),
            read_at_eq(&mut f, 510, &[0x55, 0xAA]),
        )
    } else {
        (false, false)
    };

    Ok(ImageInfo {
        path: path.to_path_buf(),
        compression,
        file_size,
        raw_size: (compression == Compression::Raw).then_some(file_size),
        iso9660,
        hybrid_mbr,
    })
}

fn read_at_eq(f: &mut File, offset: u64, expected: &[u8]) -> bool {
    let mut buf = vec![0u8; expected.len()];
    f.seek(SeekFrom::Start(offset)).is_ok() && f.read_exact(&mut buf).is_ok() && buf == expected
}

/// Read until `buf` is full or end of input. Unlike `read_exact`, a short
/// count at EOF is not an error.
pub(crate) fn read_up_to(r: &mut dyn Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match r.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(filled)
}

/// Open the image as a stream of its uncompressed bytes.
pub fn open_decoded(info: &ImageInfo) -> Result<Box<dyn Read>> {
    let f = File::open(&info.path).ctx(format!("cannot open {}", info.path.display()))?;
    let r = BufReader::with_capacity(1 << 20, f);
    let reader: Box<dyn Read> = match info.compression {
        Compression::Raw => Box::new(r),
        Compression::Gzip => Box::new(flate2::bufread::MultiGzDecoder::new(r)),
        Compression::Xz => Box::new(xz2::bufread::XzDecoder::new_multi_decoder(r)),
        Compression::Bzip2 => Box::new(bzip2::bufread::MultiBzDecoder::new(r)),
        Compression::Zstd => {
            Box::new(zstd::stream::read::Decoder::with_buffer(r).ctx("starting zstd decoder")?)
        }
    };
    Ok(reader)
}

/// SHA-256 of the uncompressed image contents. `progress` receives bytes done.
pub fn hash_source(info: &ImageInfo, progress: &mut dyn FnMut(u64)) -> Result<String> {
    let mut reader = open_decoded(info)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; CHUNK];
    let mut done = 0u64;
    loop {
        let n = read_up_to(reader.as_mut(), &mut buf).ctx("reading image")?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        done += n as u64;
        progress(done);
    }
    Ok(to_hex(hasher.finalize().as_slice()))
}
