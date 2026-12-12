//! Reading CSO and ZSO files: disc images (mostly PSP `.iso` files)
//! compressed block by block.
//!
//! Both start with a 24-byte header, little-endian:
//!
//! | offset | size | field                                   |
//! |--------|------|-----------------------------------------|
//! | 0      | 4    | `CISO` (CSO) or `ZISO` (ZSO)            |
//! | 4      | 4    | header size (not used: often wrong)     |
//! | 8      | 8    | size of the image                       |
//! | 16     | 4    | block size                              |
//! | 20     | 1    | version                                 |
//! | 21     | 1    | index shift                             |
//!
//! Then an index of one `u32` per block, plus one for the end: the low 31
//! bits shifted left by the index shift are where the block starts, and
//! the next entry is where it ends (blocks may be padded). The top bit says
//! how the block is stored:
//!
//! - CSO version 0 and 1: set means stored as it is, clear means raw
//!   deflate.
//! - CSO version 2: a block whose stored size is at least the block size is
//!   stored as it is; otherwise set means LZ4, clear means raw deflate.
//! - ZSO: set means stored as it is, clear means LZ4.
//!
//! Written from that description of the format. Blocks are stored in
//! order, so the file is read front to back, with no seeking, and nothing
//! is held in memory but the index and one block.

use std::io::{self, Read};

/// A CSO file's first bytes.
pub(super) const CSO_MAGIC: [u8; 4] = *b"CISO";
/// A ZSO file's first bytes.
pub(super) const ZSO_MAGIC: [u8; 4] = *b"ZISO";
const HEADER: usize = 24;
/// Sanity limits against damaged files.
const MAX_BLOCK: u32 = 1 << 20;
const MAX_BLOCKS: u64 = 1 << 25;

/// Which of the two formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Cso,
    Zso,
}

impl Kind {
    pub fn of(head: &[u8]) -> Option<Kind> {
        if head.starts_with(&CSO_MAGIC) {
            Some(Kind::Cso)
        } else if head.starts_with(&ZSO_MAGIC) {
            Some(Kind::Zso)
        } else {
            None
        }
    }
}

/// Whether a file named `name` is a CSO or ZSO file, by its extension.
pub(super) fn is_ciso_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".cso") || lower.ends_with(".zso")
}

/// The size of the image, from the first 24 bytes of the file. `None` if
/// they are not a CSO or ZSO header.
pub(super) fn image_size(head: &[u8]) -> Option<u64> {
    Kind::of(head)?;
    Some(u64::from_le_bytes(head.get(8..16)?.try_into().ok()?))
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("damaged CSO or ZSO file: {message}"),
    )
}

/// Decode the CSO or ZSO file in `r`, from its first byte, passing the
/// image to `out` block by block. An [`io::ErrorKind::InvalidData`] error
/// if it is not a valid file. Nothing after the last block is read.
pub(crate) fn decode(
    r: &mut dyn Read,
    out: &mut dyn FnMut(&[u8]) -> io::Result<()>,
) -> io::Result<()> {
    let mut header = [0u8; HEADER];
    r.read_exact(&mut header)?;
    let kind = Kind::of(&header).ok_or_else(|| invalid("no CSO or ZSO header"))?;
    let size = u64::from_le_bytes(header[8..16].try_into().unwrap());
    let block = u32::from_le_bytes(header[16..20].try_into().unwrap());
    let version = header[20];
    let shift = header[21];
    if block == 0 || block > MAX_BLOCK || shift > 31 || (kind == Kind::Cso && version > 2) {
        return Err(invalid("unknown header"));
    }
    let blocks = size.div_ceil(u64::from(block));
    if blocks > MAX_BLOCKS {
        return Err(invalid("too large"));
    }
    // Read as it comes, so a damaged size cannot make momrom set aside
    // memory for an index the file does not have.
    let want = (blocks + 1) * 4;
    let mut index = Vec::new();
    (&mut *r).take(want).read_to_end(&mut index)?;
    if index.len() as u64 != want {
        return Err(invalid("cut short"));
    }
    let index: Vec<u32> = index
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| u32::from_le_bytes(*b))
        .collect();
    let at = |entry: u32| u64::from(entry & 0x7fff_ffff) << shift;

    let block = block as usize;
    let mut pos = (HEADER + index.len() * 4) as u64;
    let mut raw = Vec::new();
    let mut image = vec![0u8; block];
    let mut inflate = flate2::Decompress::new(false);
    for (i, pair) in index.windows(2).enumerate() {
        let (start, end) = (at(pair[0]), at(pair[1]));
        if start < pos || end < start {
            return Err(invalid("blocks out of order"));
        }
        let stored = end - start;
        // A block is at most its data plus padding, or a little more than
        // the block size where compressing did not help.
        if stored > 2 * block as u64 + (1u64 << shift) {
            return Err(invalid("a block is too large"));
        }
        io::copy(&mut (&mut *r).take(start - pos), &mut io::sink())?;
        raw.resize(stored as usize, 0);
        r.read_exact(&mut raw)?;
        pos = end;

        let len = (size - i as u64 * block as u64).min(block as u64) as usize;
        let flag = pair[0] & 0x8000_0000 != 0;
        let how = match kind {
            Kind::Cso if version == 2 && stored >= block as u64 => Stored::Plain,
            Kind::Cso if version == 2 && flag => Stored::Lz4,
            Kind::Cso | Kind::Zso if flag => Stored::Plain,
            Kind::Cso => Stored::Deflate,
            Kind::Zso => Stored::Lz4,
        };
        let data = match how {
            Stored::Plain => raw
                .get(..len)
                .ok_or_else(|| invalid("a block is cut short"))?,
            Stored::Deflate => {
                inflate.reset(false);
                inflate
                    .decompress(&raw, &mut image[..len], flate2::FlushDecompress::Finish)
                    .map_err(|_| invalid("a block does not decompress"))?;
                if inflate.total_out() != len as u64 {
                    return Err(invalid("a block does not decompress"));
                }
                &image[..len]
            }
            Stored::Lz4 => {
                lz4_block(&raw, &mut image[..len])?;
                &image[..len]
            }
        };
        out(data)?;
    }
    Ok(())
}

enum Stored {
    Plain,
    Deflate,
    Lz4,
}

/// Decode an LZ4 block into `out`, which must be filled exactly. Decoding
/// stops once it is, so padding after the block is ignored.
fn lz4_block(input: &[u8], out: &mut [u8]) -> io::Result<()> {
    let bad = || invalid("a block does not decompress");
    let mut i = 0;
    let mut o = 0;
    let length = |i: &mut usize, mut n: usize| -> io::Result<usize> {
        if n == 15 {
            loop {
                let b = *input.get(*i).ok_or_else(bad)?;
                *i += 1;
                n += usize::from(b);
                if b != 255 {
                    break;
                }
            }
        }
        Ok(n)
    };
    loop {
        let token = *input.get(i).ok_or_else(bad)?;
        i += 1;
        let literals = length(&mut i, usize::from(token >> 4))?;
        let from = input.get(i..i + literals).ok_or_else(bad)?;
        out.get_mut(o..o + literals)
            .ok_or_else(bad)?
            .copy_from_slice(from);
        i += literals;
        o += literals;
        if o == out.len() {
            return Ok(());
        }
        let offset = usize::from(u16::from_le_bytes(
            input.get(i..i + 2).ok_or_else(bad)?.try_into().unwrap(),
        ));
        i += 2;
        let matched = length(&mut i, usize::from(token & 15))? + 4;
        if offset == 0 || offset > o || o + matched > out.len() {
            return Err(bad());
        }
        // The match may overlap what it copies, so byte by byte.
        for k in 0..matched {
            out[o + k] = out[o + k - offset];
        }
        o += matched;
    }
}

/// Builds CSO and ZSO files, for tests.
#[cfg(test)]
pub(crate) mod build {
    use super::*;
    use std::io::Write;

    /// How the blocks of a test file are stored.
    #[derive(Clone, Copy, PartialEq, Eq)]
    pub enum Format {
        /// CSO version 1: deflate, and stored blocks.
        CsoV1,
        /// CSO version 2: deflate, LZ4, and stored blocks.
        CsoV2,
        /// ZSO: LZ4, and stored blocks.
        Zso,
    }

    /// `image` as a file in `format`, with `block`-byte blocks and an index
    /// shift of `shift`, so blocks are padded. Blocks that do not shrink
    /// are stored as they are.
    pub fn file(image: &[u8], format: Format, block: usize, shift: u8) -> Vec<u8> {
        let blocks = image.len().div_ceil(block);
        let mut f = Vec::new();
        f.extend_from_slice(if format == Format::Zso {
            b"ZISO"
        } else {
            b"CISO"
        });
        f.extend_from_slice(&(HEADER as u32).to_le_bytes());
        f.extend_from_slice(&(image.len() as u64).to_le_bytes());
        f.extend_from_slice(&(block as u32).to_le_bytes());
        f.push(match format {
            Format::CsoV2 => 2,
            _ => 1,
        });
        f.push(shift);
        f.extend_from_slice(&[0, 0]);
        let index_at = f.len();
        f.resize(index_at + (blocks + 1) * 4, 0);
        let align = |f: &mut Vec<u8>| {
            while !f.len().is_multiple_of(1 << shift) {
                f.push(0xEE);
            }
        };
        let mut index = Vec::new();
        for (n, chunk) in image.chunks(block).enumerate() {
            align(&mut f);
            let start = (f.len() >> shift) as u32;
            let lz4 = match format {
                Format::CsoV1 => false,
                Format::CsoV2 => n % 2 == 1,
                Format::Zso => true,
            };
            let packed = if lz4 {
                lz4_flex::block::compress(chunk)
            } else {
                let mut e =
                    flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::best());
                e.write_all(chunk).unwrap();
                e.finish().unwrap()
            };
            let entry = if packed.len() < chunk.len().min(block) {
                f.extend_from_slice(&packed);
                match format {
                    Format::CsoV2 if lz4 => start | 0x8000_0000,
                    _ => start,
                }
            } else {
                f.extend_from_slice(chunk);
                // A short last block is padded to the block size, so a
                // version 2 reader sees it as stored.
                if format == Format::CsoV2 {
                    f.resize(f.len() + block - chunk.len(), 0);
                }
                match format {
                    Format::CsoV2 => start,
                    _ => start | 0x8000_0000,
                }
            };
            index.push(entry);
        }
        align(&mut f);
        index.push((f.len() >> shift) as u32);
        for (k, e) in index.iter().enumerate() {
            f[index_at + k * 4..index_at + k * 4 + 4].copy_from_slice(&e.to_le_bytes());
        }
        f
    }
}

#[cfg(test)]
mod tests {
    use super::build::{Format, file};
    use super::*;

    /// Made-up image bytes, half of them easy to compress.
    fn image(len: usize) -> Vec<u8> {
        (0..len)
            .map(|i| {
                if (i / 2048) % 2 == 0 {
                    (i / 64) as u8
                } else {
                    ((i as u32).wrapping_mul(2654435761) >> 13) as u8
                }
            })
            .collect()
    }

    fn decoded(f: &[u8]) -> io::Result<Vec<u8>> {
        let mut v = Vec::new();
        decode(&mut &f[..], &mut |d| {
            v.extend_from_slice(d);
            Ok(())
        })?;
        Ok(v)
    }

    #[test]
    fn every_format_decodes_to_the_image() {
        // A size that is not a whole number of blocks.
        let img = image(2048 * 7 + 1000);
        for format in [Format::CsoV1, Format::CsoV2, Format::Zso] {
            for shift in [0, 2, 4] {
                let f = file(&img, format, 2048, shift);
                assert!(f.len() < img.len());
                assert_eq!(decoded(&f).unwrap(), img);
                assert_eq!(image_size(&f), Some(img.len() as u64));
            }
        }
    }

    #[test]
    fn damaged_files_are_errors_not_panics() {
        let img = image(2048 * 4);
        let f = file(&img, Format::Zso, 2048, 2);
        for cut in [3, 30, f.len() / 2, f.len() - 1] {
            assert!(decoded(&f[..cut]).is_err(), "cut at {cut}");
        }
        for at in (0..f.len()).step_by(7) {
            let mut g = f.clone();
            g[at] ^= 0x5A;
            // Any outcome but a panic, and never an image of another size.
            if let Ok(v) = decoded(&g) {
                assert!(v.len() as u64 == image_size(&g).unwrap() || at < HEADER);
            }
        }
        assert!(decoded(b"CISO\0\0\0\0").is_err());
        assert!(decoded(b"not a CSO file at all, no...").is_err());
    }

    #[test]
    fn lz4_ignores_padding_after_the_block() {
        let data = image(4096);
        let mut packed = lz4_flex::block::compress(&data);
        packed.extend_from_slice(&[0, 0, 0, 0xEE]);
        let mut out = vec![0u8; data.len()];
        lz4_block(&packed, &mut out).unwrap();
        assert_eq!(out, data);
    }
}
