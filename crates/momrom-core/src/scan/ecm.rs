//! Decoding ECM (Error Code Modeler) files: `.bin.ecm`.
//!
//! An ECM file is a disc image with the parts of each sector that can be
//! computed left out: the sync pattern, and the error detection (EDC) and
//! correction (ECC) codes. Decoding computes them again, so the result is
//! byte-identical to the original image. Written from the format's
//! description; no code is taken from the original tools.
//!
//! The file starts with `ECM\0`, then holds records. Each record starts
//! with a type (2 bits) and a count (5 bits, continued in 7-bit groups
//! while the high bit is set), and holds `count` items of that type:
//!
//! - `0`: plain bytes, copied as they are.
//! - `1`: Mode 1 sectors: 3 address bytes and 2048 data bytes become a
//!   2352-byte sector.
//! - `2`: Mode 2 Form 1 sectors without sync and header: a 4-byte
//!   subheader and 2048 data bytes become 2336 bytes.
//! - `3`: Mode 2 Form 2 sectors without sync and header: a 4-byte
//!   subheader and 2324 data bytes become 2336 bytes.
//!
//! A count of `0xFFFFFFFF` (stored as one less) ends the records, and is
//! followed by the EDC of everything decoded, which is checked.

use std::io::{self, Read};

/// The first four bytes of an ECM file.
pub(crate) const MAGIC: [u8; 4] = *b"ECM\0";

/// Whether `name` (a file name or archive entry) is an ECM file by its
/// extension. Such files are always read, since their size says nothing
/// about the size of the image they hold.
pub(crate) fn is_ecm_name(name: &str) -> bool {
    name.len() > 4 && name[name.len() - 4..].eq_ignore_ascii_case(".ecm")
}

const SECTOR: usize = 2352;
const SYNC: [u8; 12] = [
    0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0,
];

fn invalid(message: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("not a valid ECM file: {message}"),
    )
}

/// Decode an ECM stream that starts after the magic bytes. `out` gets the
/// decoded image, in order, in pieces of at most one sector.
pub(crate) fn decode(
    r: &mut dyn Read,
    out: &mut dyn FnMut(&[u8]) -> io::Result<()>,
) -> io::Result<()> {
    let tables = Tables::new();
    let mut edc = 0u32;
    let mut sector = [0u8; SECTOR];
    loop {
        let (kind, count) = record_header(r)?;
        let Some(count) = count else { break };
        if kind == 0 {
            let mut left = count;
            while left > 0 {
                let n = left.min(SECTOR as u64) as usize;
                r.read_exact(&mut sector[..n]).map_err(eof)?;
                edc = edc_update(edc, &sector[..n]);
                out(&sector[..n])?;
                left -= n as u64;
            }
            continue;
        }
        for _ in 0..count {
            sector.fill(0);
            sector[..12].copy_from_slice(&SYNC);
            let data = match kind {
                1 => {
                    sector[0x0F] = 1;
                    r.read_exact(&mut sector[0x0C..0x0F]).map_err(eof)?;
                    r.read_exact(&mut sector[0x10..0x810]).map_err(eof)?;
                    mode1(&tables, &mut sector);
                    &sector[..]
                }
                2 => {
                    sector[0x0F] = 2;
                    r.read_exact(&mut sector[0x14..0x818]).map_err(eof)?;
                    duplicate_subheader(&mut sector);
                    mode2_form1(&tables, &mut sector);
                    &sector[0x10..]
                }
                _ => {
                    sector[0x0F] = 2;
                    r.read_exact(&mut sector[0x14..0x92C]).map_err(eof)?;
                    duplicate_subheader(&mut sector);
                    mode2_form2(&mut sector);
                    &sector[0x10..]
                }
            };
            edc = edc_update(edc, data);
            out(data)?;
        }
    }
    let mut stored = [0u8; 4];
    r.read_exact(&mut stored).map_err(eof)?;
    if u32::from_le_bytes(stored) != edc {
        return Err(invalid("the checksum at the end does not match"));
    }
    Ok(())
}

fn eof(e: io::Error) -> io::Error {
    if e.kind() == io::ErrorKind::UnexpectedEof {
        invalid("it ends too early")
    } else {
        e
    }
}

/// A record's type and count, or `None` for the count at the end.
fn record_header(r: &mut dyn Read) -> io::Result<(u8, Option<u64>)> {
    let mut byte = [0u8; 1];
    r.read_exact(&mut byte).map_err(eof)?;
    let mut c = byte[0];
    let kind = c & 3;
    let mut count = u64::from((c >> 2) & 0x1F);
    let mut bits = 5;
    while c & 0x80 != 0 {
        if bits > 32 {
            return Err(invalid("a record count is too long"));
        }
        r.read_exact(&mut byte).map_err(eof)?;
        c = byte[0];
        count |= u64::from(c & 0x7F) << bits;
        bits += 7;
    }
    if count == 0xFFFF_FFFF {
        return Ok((kind, None));
    }
    if count >= 0x8000_0000 {
        return Err(invalid("a record count is too large"));
    }
    Ok((kind, Some(count + 1)))
}

fn duplicate_subheader(sector: &mut [u8; SECTOR]) {
    sector.copy_within(0x14..0x18, 0x10);
}

/// The EDC of CD-ROM sectors: a 32-bit CRC with the reflected polynomial
/// `0xD8018001`, starting at 0 (CRC-32/CD-ROM-EDC).
pub(crate) fn edc_update(mut edc: u32, data: &[u8]) -> u32 {
    for &b in data {
        edc = (edc >> 8) ^ EDC_TABLE[((edc ^ u32::from(b)) & 0xFF) as usize];
    }
    edc
}

const EDC_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut edc = i as u32;
        let mut k = 0;
        while k < 8 {
            edc = (edc >> 1) ^ if edc & 1 != 0 { 0xD801_8001 } else { 0 };
            k += 1;
        }
        table[i] = edc;
        i += 1;
    }
    table
};

/// Multiplication tables for the ECC (Reed-Solomon over GF(2^8)).
struct Tables {
    forward: [u8; 256],
    backward: [u8; 256],
}

impl Tables {
    fn new() -> Tables {
        let mut forward = [0u8; 256];
        let mut backward = [0u8; 256];
        for i in 0..256usize {
            let f = ((i << 1) ^ if i & 0x80 != 0 { 0x11D } else { 0 }) as u8;
            forward[i] = f;
            backward[i ^ usize::from(f)] = i as u8;
        }
        Tables { forward, backward }
    }

    /// One ECC block (P or Q) over `src`, written to `dest`.
    fn block(
        &self,
        src: &[u8],
        major_count: usize,
        minor_count: usize,
        major_mult: usize,
        minor_inc: usize,
        dest: &mut [u8],
    ) {
        let size = major_count * minor_count;
        for major in 0..major_count {
            let mut index = (major >> 1) * major_mult + (major & 1);
            let (mut a, mut b) = (0u8, 0u8);
            for _ in 0..minor_count {
                let t = src[index];
                index += minor_inc;
                if index >= size {
                    index -= size;
                }
                a ^= t;
                b ^= t;
                a = self.forward[usize::from(a)];
            }
            a = self.backward[usize::from(self.forward[usize::from(a)] ^ b)];
            dest[major] = a;
            dest[major + major_count] = a ^ b;
        }
    }

    /// Write the P and Q parity of a sector. Mode 2 sectors compute it with
    /// the address bytes taken as zero.
    fn ecc(&self, sector: &mut [u8; SECTOR], zero_address: bool) {
        let address: [u8; 4] = sector[0x0C..0x10].try_into().unwrap_or_default();
        if zero_address {
            sector[0x0C..0x10].fill(0);
        }
        let (head, p) = sector.split_at_mut(0x81C);
        self.block(&head[0x0C..], 86, 24, 2, 86, &mut p[..0xAC]);
        let (head, q) = sector.split_at_mut(0x8C8);
        self.block(&head[0x0C..], 52, 43, 86, 88, &mut q[..0x68]);
        if zero_address {
            sector[0x0C..0x10].copy_from_slice(&address);
        }
    }
}

fn put_edc(sector: &mut [u8; SECTOR], range: std::ops::Range<usize>) {
    let at = range.end;
    let edc = edc_update(0, &sector[range]);
    sector[at..at + 4].copy_from_slice(&edc.to_le_bytes());
}

fn mode1(tables: &Tables, sector: &mut [u8; SECTOR]) {
    put_edc(sector, 0..0x810);
    sector[0x814..0x81C].fill(0);
    tables.ecc(sector, false);
}

fn mode2_form1(tables: &Tables, sector: &mut [u8; SECTOR]) {
    put_edc(sector, 0x10..0x818);
    tables.ecc(sector, true);
}

fn mode2_form2(sector: &mut [u8; SECTOR]) {
    put_edc(sector, 0x10..0x92C);
}

/// Builds ECM files for tests: plain bytes and sectors of each type, from
/// the data that ECM keeps. The matching image is built alongside.
#[cfg(test)]
pub(crate) mod build {
    use super::*;

    #[derive(Default)]
    pub(crate) struct Builder {
        pub ecm: Vec<u8>,
        pub image: Vec<u8>,
        edc: u32,
    }

    impl Builder {
        pub(crate) fn new() -> Builder {
            Builder {
                ecm: MAGIC.to_vec(),
                ..Builder::default()
            }
        }

        fn header(&mut self, kind: u8, count: u64) {
            let n = count - 1;
            let mut c = kind | (((n & 0x1F) as u8) << 2);
            let mut rest = n >> 5;
            if rest > 0 {
                c |= 0x80;
            }
            self.ecm.push(c);
            while rest > 0 {
                let mut b = (rest & 0x7F) as u8;
                rest >>= 7;
                if rest > 0 {
                    b |= 0x80;
                }
                self.ecm.push(b);
            }
        }

        fn image(&mut self, data: &[u8]) {
            self.edc = edc_update(self.edc, data);
            self.image.extend_from_slice(data);
        }

        pub(crate) fn raw(&mut self, data: &[u8]) {
            self.header(0, data.len() as u64);
            self.ecm.extend_from_slice(data);
            self.image(data);
        }

        /// A Mode 1 sector at `address` holding `data` (2048 bytes).
        pub(crate) fn mode1(&mut self, address: [u8; 3], data: &[u8]) {
            self.header(1, 1);
            self.ecm.extend_from_slice(&address);
            self.ecm.extend_from_slice(data);
            let mut s = [0u8; SECTOR];
            s[..12].copy_from_slice(&SYNC);
            s[0x0C..0x0F].copy_from_slice(&address);
            s[0x0F] = 1;
            s[0x10..0x810].copy_from_slice(data);
            mode1(&Tables::new(), &mut s);
            self.image(&s);
        }

        /// A raw Mode 2 sector (2352 bytes) at `address`, as ECM stores it:
        /// sync and header as plain bytes, then the rest as a type 2
        /// (`form2` false, 2048 bytes of data) or type 3 (2324 bytes) item.
        pub(crate) fn mode2(
            &mut self,
            address: [u8; 3],
            subheader: [u8; 4],
            data: &[u8],
            form2: bool,
        ) {
            let mut s = [0u8; SECTOR];
            s[..12].copy_from_slice(&SYNC);
            s[0x0C..0x0F].copy_from_slice(&address);
            s[0x0F] = 2;
            s[0x10..0x14].copy_from_slice(&subheader);
            s[0x14..0x18].copy_from_slice(&subheader);
            let end = if form2 { 0x92C } else { 0x818 };
            s[0x18..end].copy_from_slice(data);
            if form2 {
                mode2_form2(&mut s);
            } else {
                mode2_form1(&Tables::new(), &mut s);
            }
            let header = s[..0x10].to_vec();
            self.raw(&header);
            self.header(if form2 { 3 } else { 2 }, 1);
            self.ecm.extend_from_slice(&s[0x14..end]);
            self.image(&s[0x10..]);
        }

        pub(crate) fn finish(mut self) -> (Vec<u8>, Vec<u8>) {
            // The end marker: type 0 with the largest count.
            self.ecm.extend_from_slice(&[0xFC, 0xFF, 0xFF, 0xFF, 0x3F]);
            self.ecm.extend_from_slice(&self.edc.to_le_bytes());
            (self.ecm, self.image)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::build::Builder;
    use super::*;

    fn decoded(ecm: &[u8]) -> io::Result<Vec<u8>> {
        assert!(ecm.starts_with(&MAGIC));
        let mut out = Vec::new();
        decode(&mut &ecm[4..], &mut |d| {
            out.extend_from_slice(d);
            Ok(())
        })?;
        Ok(out)
    }

    #[test]
    fn edc_is_crc32_cd_rom_edc() {
        // The standard check value of CRC-32/CD-ROM-EDC.
        assert_eq!(edc_update(0, b"123456789"), 0x6EC2_EDC4);
    }

    #[test]
    fn the_end_marker_decodes_as_the_end() {
        let (ecm, image) = Builder::new().finish();
        assert!(image.is_empty());
        assert_eq!(decoded(&ecm).unwrap(), image);
    }

    #[test]
    fn every_kind_of_record_decodes_to_the_image() {
        let data: Vec<u8> = (0..2324u32).map(|i| (i * 7 + 3) as u8).collect();
        let mut b = Builder::new();
        b.raw(b"some plain bytes");
        b.mode1([0x00, 0x02, 0x00], &data[..2048]);
        b.mode2([0x00, 0x02, 0x01], [0, 0, 8, 0], &data[..2048], false);
        b.mode2([0x00, 0x02, 0x02], [1, 2, 0x20, 4], &data, true);
        // A long plain record, with a count that takes several bytes.
        b.raw(&vec![0x5A; 5000]);
        let (ecm, image) = b.finish();
        assert_eq!(image.len(), 16 + 3 * 2352 + 5000);
        assert_eq!(decoded(&ecm).unwrap(), image);
    }

    #[test]
    fn a_wrong_checksum_or_a_short_file_is_an_error() {
        let mut b = Builder::new();
        b.raw(b"abc");
        let (mut ecm, _) = b.finish();
        let last = ecm.len() - 1;
        ecm[last] ^= 1;
        assert_eq!(
            decoded(&ecm).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert!(decoded(&ecm[..ecm.len() - 6]).is_err());
    }

    #[test]
    fn names_ending_in_ecm_are_ecm_files() {
        assert!(is_ecm_name("Game (Track 1).bin.ecm"));
        assert!(is_ecm_name("GAME.BIN.ECM"));
        assert!(!is_ecm_name(".ecm"));
        assert!(!is_ecm_name("game.bin"));
    }
}
