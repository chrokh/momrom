//! Hashing a stream in a single read, with copier header detection.

use std::fmt;
use std::io::{self, Read};

use sha1::{Digest, Sha1};

/// Size, CRC32 and SHA1 of some bytes.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Hashes {
    pub size: u64,
    pub crc32: u32,
    pub sha1: [u8; 20],
}

impl fmt::Debug for Hashes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sha1: String = self.sha1.iter().map(|b| format!("{b:02x}")).collect();
        write!(
            f,
            "Hashes {{ size: {}, crc32: {:08x}, sha1: {sha1} }}",
            self.size, self.crc32
        )
    }
}

/// A copier header that is skipped when hashing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HeaderKind {
    /// NES iNES header: 16 bytes starting with `NES<EOF>`.
    Ines,
    /// SNES copier header: 512 bytes, detected when size % 1024 == 512.
    SnesCopier,
    /// Mega Drive `.smd` (Super Magic Drive): a 512-byte header with
    /// `0xAA 0xBB` at offset 8, then the ROM interleaved in 16 KiB blocks.
    /// Its hashes are those of the header skipped *and* the blocks
    /// de-interleaved, which is what the DAT lists.
    Smd,
    /// Nintendo 64 in byte-swapped order (`.v64`): every pair of bytes is
    /// swapped. No header is skipped; its hashes are those of the bytes put
    /// back in big-endian (`.z64`) order, which is what the DAT lists.
    N64ByteSwapped,
    /// Nintendo 64 in little-endian order (`.n64`): every 4 bytes are
    /// reversed. Hashed like [`HeaderKind::N64ByteSwapped`].
    N64LittleEndian,
    /// An ECM file (`.bin.ecm`): a disc image with its error codes left out.
    /// Its hashes are those of the decoded image, which is what the DAT
    /// lists. Unlike the others, a copy is the decoded image, since
    /// emulators cannot read ECM.
    Ecm,
}

impl HeaderKind {
    /// The header's size in bytes (0 for a byte order).
    pub fn size(self) -> usize {
        match self {
            HeaderKind::Ines => 16,
            HeaderKind::SnesCopier | HeaderKind::Smd => 512,
            HeaderKind::N64ByteSwapped | HeaderKind::N64LittleEndian | HeaderKind::Ecm => 0,
        }
    }
}

/// The first 4 bytes of a Nintendo 64 ROM in big-endian (`.z64`) order.
const N64_MAGIC: [u8; 4] = [0x80, 0x37, 0x12, 0x40];

/// Hashes Nintendo 64 data in another byte order as big-endian data.
struct N64Hasher {
    little_endian: bool,
    pending: Vec<u8>,
    inner: Hasher,
}

impl N64Hasher {
    fn new(kind: HeaderKind) -> N64Hasher {
        N64Hasher {
            little_endian: kind == HeaderKind::N64LittleEndian,
            pending: Vec::new(),
            inner: Hasher::default(),
        }
    }

    fn update(&mut self, mut data: &[u8]) {
        if !self.pending.is_empty() {
            let take = (4 - self.pending.len()).min(data.len());
            self.pending.extend_from_slice(&data[..take]);
            data = &data[take..];
            if self.pending.len() < 4 {
                return;
            }
            let word = std::mem::take(&mut self.pending);
            self.put(&word);
        }
        let whole = data.len() / 4 * 4;
        self.put(&data[..whole]);
        self.pending.extend_from_slice(&data[whole..]);
    }

    /// Reorder whole 4-byte words and hash them.
    fn put(&mut self, words: &[u8]) {
        let mut out = words.to_vec();
        let (words, _) = out.as_chunks_mut::<4>();
        for w in words {
            if self.little_endian {
                w.reverse();
            } else {
                w.swap(0, 1);
                w.swap(2, 3);
            }
        }
        self.inner.update(&out);
    }

    /// `None` if the data did not end on a whole word.
    fn finish(self) -> Option<Hashes> {
        self.pending.is_empty().then(|| self.inner.finish())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Hashed {
    pub hashes: Hashes,
    pub headerless: Vec<super::Headerless>,
}

#[derive(Default)]
pub(super) struct Hasher {
    size: u64,
    crc: crc32fast::Hasher,
    sha1: Sha1,
}

impl Hasher {
    pub(super) fn update(&mut self, data: &[u8]) {
        self.size += data.len() as u64;
        self.crc.update(data);
        self.sha1.update(data);
    }

    pub(super) fn finish(self) -> Hashes {
        Hashes {
            size: self.size,
            crc32: self.crc.finalize(),
            sha1: self.sha1.finalize().into(),
        }
    }
}

/// Hashes `.smd` data as the plain ROM it holds: in each 16 KiB block, the
/// first half holds the odd bytes and the second half the even bytes.
#[derive(Default)]
struct SmdHasher {
    block: Vec<u8>,
    inner: Hasher,
}

const SMD_BLOCK: usize = 16 * 1024;

impl SmdHasher {
    fn update(&mut self, mut data: &[u8]) {
        while !data.is_empty() {
            let take = (SMD_BLOCK - self.block.len()).min(data.len());
            self.block.extend_from_slice(&data[..take]);
            data = &data[take..];
            if self.block.len() == SMD_BLOCK {
                let mut plain = [0u8; SMD_BLOCK];
                let (odd, even) = self.block.split_at(SMD_BLOCK / 2);
                for i in 0..SMD_BLOCK / 2 {
                    plain[2 * i] = even[i];
                    plain[2 * i + 1] = odd[i];
                }
                self.inner.update(&plain);
                self.block.clear();
            }
        }
    }

    /// `None` if the data did not end on a whole block.
    fn finish(self) -> Option<Hashes> {
        self.block.is_empty().then(|| self.inner.finish())
    }
}

/// Read until `buf` is full or the stream ends. Returns the bytes read.
fn read_up_to(r: &mut dyn Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match r.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

/// Hash everything `r` yields. `expected_size` is the size the file system
/// or archive reports; it is used to detect SNES copier headers and `.smd`
/// files before the whole stream has been read.
///
/// A file can get more than one headerless hash: an SNES copier header and
/// an `.smd` header both take 512 bytes and can carry the same marker, so
/// when both fit, both are computed and the DATs decide.
pub(super) fn hash_reader(r: &mut dyn Read, expected_size: u64) -> io::Result<Hashed> {
    let mut head = [0u8; 512];
    let n = read_up_to(r, &mut head)?;
    let head = &head[..n];
    if head.starts_with(&super::ecm::MAGIC) {
        return hash_ecm(head, r);
    }

    let header = if n >= 16 && head.starts_with(b"NES\x1a") {
        Some(HeaderKind::Ines)
    } else if expected_size > 512 && expected_size % 1024 == 512 {
        Some(HeaderKind::SnesCopier)
    } else {
        None
    };
    // Interleaved Mega Drive: a 512-byte header with 0xAA 0xBB at offset 8,
    // followed by 16 KiB blocks.
    let looks_like_smd =
        n == 512 && head[8] == 0xAA && head[9] == 0xBB && expected_size % SMD_BLOCK as u64 == 512;
    let mut smd = looks_like_smd.then(SmdHasher::default);
    // Nintendo 64 in another byte order than the DAT's big-endian one.
    let n64_kind = if n >= 4 && expected_size.is_multiple_of(4) {
        let swapped = [N64_MAGIC[1], N64_MAGIC[0], N64_MAGIC[3], N64_MAGIC[2]];
        let reversed = [N64_MAGIC[3], N64_MAGIC[2], N64_MAGIC[1], N64_MAGIC[0]];
        if head[..4] == swapped {
            Some(HeaderKind::N64ByteSwapped)
        } else if head[..4] == reversed {
            Some(HeaderKind::N64LittleEndian)
        } else {
            None
        }
    } else {
        None
    };
    let mut n64 = n64_kind.map(N64Hasher::new);
    if let Some(h) = &mut n64 {
        h.update(head);
    }

    let mut full = Hasher::default();
    let mut without = header.map(|_| Hasher::default());
    full.update(head);
    if let (Some(h), Some(kind)) = (&mut without, header) {
        h.update(&head[kind.size().min(n)..]);
    }

    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let k = match r.read(&mut buf) {
            Ok(0) => break,
            Ok(k) => k,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        full.update(&buf[..k]);
        if let Some(h) = &mut without {
            h.update(&buf[..k]);
        }
        if let Some(h) = &mut smd {
            h.update(&buf[..k]);
        }
        if let Some(h) = &mut n64 {
            h.update(&buf[..k]);
        }
    }

    let hashes = full.finish();
    let mut headerless = Vec::new();
    match (header, without) {
        // The SNES rule relies on the reported size. Ignore it if the
        // stream turned out to be a different length.
        (Some(HeaderKind::SnesCopier), _) if hashes.size != expected_size => {}
        (Some(kind), Some(h)) => headerless.push(super::Headerless {
            header: kind,
            hashes: h.finish(),
        }),
        _ => {}
    }
    if let Some(h) = smd.and_then(SmdHasher::finish)
        && hashes.size == expected_size
    {
        headerless.push(super::Headerless {
            header: HeaderKind::Smd,
            hashes: h,
        });
    }
    if let (Some(kind), Some(h)) = (n64_kind, n64.and_then(N64Hasher::finish)) {
        headerless.push(super::Headerless {
            header: kind,
            hashes: h,
        });
    }
    Ok(Hashed { hashes, headerless })
}

/// Hash an ECM file, and the image it holds if it decodes. A file that
/// starts like ECM but does not decode is hashed as it is.
fn hash_ecm(head: &[u8], r: &mut dyn Read) -> io::Result<Hashed> {
    /// Hashes the bytes it reads.
    struct Tee<'a> {
        inner: &'a mut dyn Read,
        hasher: &'a mut Hasher,
    }
    impl Read for Tee<'_> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let n = self.inner.read(buf)?;
            self.hasher.update(&buf[..n]);
            Ok(n)
        }
    }

    let mut full = Hasher::default();
    let mut image = Hasher::default();
    let decoded = {
        let mut stream = head.chain(r);
        let mut tee = Tee {
            inner: &mut stream,
            hasher: &mut full,
        };
        let mut magic = [0u8; 4];
        tee.read_exact(&mut magic)?;
        let decoded = super::ecm::decode(&mut tee, &mut |d| {
            image.update(d);
            Ok(())
        });
        // The rest of the file, after the end or after an error.
        io::copy(&mut tee, &mut io::sink())?;
        match decoded {
            Ok(()) => true,
            Err(e) if e.kind() == io::ErrorKind::InvalidData => false,
            Err(e) => return Err(e),
        }
    };
    let headerless = if decoded {
        vec![super::Headerless {
            header: HeaderKind::Ecm,
            hashes: image.finish(),
        }]
    } else {
        Vec::new()
    };
    Ok(Hashed {
        hashes: full.finish(),
        headerless,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ecm_files_are_hashed_as_the_image_they_hold() {
        let mut b = super::super::ecm::build::Builder::new();
        b.mode1([0, 2, 0], &[7u8; 2048]);
        b.raw(&[1, 2, 3]);
        let (ecm, image) = b.finish();
        let h = hash_reader(&mut &ecm[..], ecm.len() as u64).unwrap();
        let hashes = |d: &[u8]| {
            let mut h = Hasher::default();
            h.update(d);
            h.finish()
        };
        assert_eq!(h.hashes, hashes(&ecm));
        assert_eq!(h.headerless.len(), 1);
        assert_eq!(h.headerless[0].header, HeaderKind::Ecm);
        assert_eq!(h.headerless[0].hashes, hashes(&image));

        // Damaged: hashed as it is, with no image.
        let mut bad = ecm.clone();
        let last = bad.len() - 1;
        bad[last] ^= 1;
        let h = hash_reader(&mut &bad[..], bad.len() as u64).unwrap();
        assert_eq!(h.hashes, hashes(&bad));
        assert!(h.headerless.is_empty());
    }

    #[test]
    fn n64_words_are_put_in_big_endian_order_across_chunks() {
        let plain: Vec<u8> = (0..64u8).collect();
        let swapped: Vec<u8> = plain.chunks(2).flat_map(|p| [p[1], p[0]]).collect();
        let little: Vec<u8> = plain
            .chunks(4)
            .flat_map(|w| [w[3], w[2], w[1], w[0]])
            .collect();
        let mut want = Hasher::default();
        want.update(&plain);
        let want = want.finish();
        for (kind, data) in [
            (HeaderKind::N64ByteSwapped, &swapped),
            (HeaderKind::N64LittleEndian, &little),
        ] {
            // Chunks that do not end on a word.
            let mut h = N64Hasher::new(kind);
            for part in data.chunks(7) {
                h.update(part);
            }
            assert_eq!(h.finish(), Some(want));
        }
        let mut h = N64Hasher::new(HeaderKind::N64ByteSwapped);
        h.update(&swapped[..63]);
        assert_eq!(h.finish(), None);
    }
}
