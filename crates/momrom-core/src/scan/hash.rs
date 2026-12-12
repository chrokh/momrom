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
    /// A Nintendo 64 file in big-endian or little-endian order, hashed as
    /// if it were in byte-swapped (`.v64`) order, which is what No-Intro's
    /// `(ByteSwapped)` DAT lists (issue #21). The file's own order is in
    /// its other hashes; see [`n64_order`].
    N64AsByteSwapped,
    /// An ECM file (`.bin.ecm`): a disc image with its error codes left out.
    /// Its hashes are those of the decoded image, which is what the DAT
    /// lists. Unlike the others, a copy is the decoded image, since
    /// emulators cannot read ECM.
    Ecm,
    /// A CSO file (`.cso`): a disc image compressed in blocks, mostly for
    /// the PSP. Its hashes are those of the image, which is what the DAT
    /// lists. The copy is the unchanged `.cso`, which emulators read.
    Cso,
    /// A ZSO file (`.zso`): like CSO, with LZ4. Its hashes are those of the
    /// image. Like ECM, a copy is the decoded image, since emulators and
    /// front ends do not all read ZSO.
    Zso,
}

impl HeaderKind {
    /// The header's size in bytes (0 for a byte order).
    pub fn size(self) -> usize {
        match self {
            HeaderKind::Ines => 16,
            HeaderKind::SnesCopier | HeaderKind::Smd => 512,
            HeaderKind::N64ByteSwapped
            | HeaderKind::N64LittleEndian
            | HeaderKind::N64AsByteSwapped
            | HeaderKind::Ecm
            | HeaderKind::Cso
            | HeaderKind::Zso => 0,
        }
    }
}

/// The first 4 bytes of a Nintendo 64 ROM in big-endian (`.z64`) order.
const N64_MAGIC: [u8; 4] = [0x80, 0x37, 0x12, 0x40];

/// The byte order of a Nintendo 64 file, from the hashes it got: the kind
/// of its big-endian hashes ([`HeaderKind::N64ByteSwapped`] or
/// [`HeaderKind::N64LittleEndian`]), or `None` for a file that is already
/// big-endian (or not a Nintendo 64 file).
pub fn n64_order(headerless: &[super::Headerless]) -> Option<HeaderKind> {
    headerless
        .iter()
        .map(|h| h.header)
        .find(|k| matches!(k, HeaderKind::N64ByteSwapped | HeaderKind::N64LittleEndian))
}

/// How the bytes of each 4-byte word are moved.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reorder {
    /// `b a d c`: between big-endian and byte-swapped.
    SwapPairs,
    /// `d c b a`: between big-endian and little-endian.
    Reverse,
    /// `c d a b`: from little-endian to byte-swapped.
    SwapHalves,
}

/// Hashes Nintendo 64 data as if it were in another byte order.
struct N64Hasher {
    reorder: Reorder,
    pending: Vec<u8>,
    inner: Hasher,
}

impl N64Hasher {
    fn new(reorder: Reorder) -> N64Hasher {
        N64Hasher {
            reorder,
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
            match self.reorder {
                Reorder::SwapPairs => {
                    w.swap(0, 1);
                    w.swap(2, 3);
                }
                Reorder::Reverse => w.reverse(),
                Reorder::SwapHalves => {
                    w.swap(0, 2);
                    w.swap(1, 3);
                }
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
        return hash_decoded(head, r, HeaderKind::Ecm);
    }
    match super::ciso::Kind::of(head) {
        Some(super::ciso::Kind::Cso) => return hash_decoded(head, r, HeaderKind::Cso),
        Some(super::ciso::Kind::Zso) => return hash_decoded(head, r, HeaderKind::Zso),
        None => {}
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
    let mut n64 = n64_kind.map(|k| {
        N64Hasher::new(match k {
            HeaderKind::N64LittleEndian => Reorder::Reverse,
            _ => Reorder::SwapPairs,
        })
    });
    // Hashes in byte-swapped order, for the `(ByteSwapped)` DAT: from a
    // big-endian or little-endian file. A byte-swapped file's own hashes
    // already are.
    let is_big_endian = n >= 4 && expected_size.is_multiple_of(4) && head[..4] == N64_MAGIC;
    let mut as_swapped = if is_big_endian {
        Some(N64Hasher::new(Reorder::SwapPairs))
    } else if n64_kind == Some(HeaderKind::N64LittleEndian) {
        Some(N64Hasher::new(Reorder::SwapHalves))
    } else {
        None
    };
    for h in [&mut n64, &mut as_swapped].into_iter().flatten() {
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
        for h in [&mut n64, &mut as_swapped].into_iter().flatten() {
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
    if let Some(h) = as_swapped.and_then(N64Hasher::finish) {
        headerless.push(super::Headerless {
            header: HeaderKind::N64AsByteSwapped,
            hashes: h,
        });
    }
    Ok(Hashed { hashes, headerless })
}

/// Hash an ECM, CSO or ZSO file (`kind`), and the image it holds if it
/// decodes. A file that starts like one but does not decode is hashed as
/// it is.
fn hash_decoded(head: &[u8], r: &mut dyn Read, kind: HeaderKind) -> io::Result<Hashed> {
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
        let mut add = |d: &[u8]| {
            image.update(d);
            Ok(())
        };
        let decoded = if kind == HeaderKind::Ecm {
            let mut magic = [0u8; 4];
            tee.read_exact(&mut magic)?;
            super::ecm::decode(&mut tee, &mut add)
        } else {
            super::ciso::decode(&mut tee, &mut add)
        };
        // The rest of the file, after the end or after an error.
        io::copy(&mut tee, &mut io::sink())?;
        match decoded {
            Ok(()) => true,
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof
                ) =>
            {
                false
            }
            Err(e) => return Err(e),
        }
    };
    let headerless = if decoded {
        vec![super::Headerless {
            header: kind,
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
        for (reorder, data) in [(Reorder::SwapPairs, &swapped), (Reorder::Reverse, &little)] {
            // Chunks that do not end on a word.
            let mut h = N64Hasher::new(reorder);
            for part in data.chunks(7) {
                h.update(part);
            }
            assert_eq!(h.finish(), Some(want));
        }
        let mut h = N64Hasher::new(Reorder::SwapPairs);
        h.update(&swapped[..63]);
        assert_eq!(h.finish(), None);
    }

    #[test]
    fn n64_files_in_every_order_get_byte_swapped_hashes_too() {
        let hashes = |d: &[u8]| {
            let mut h = Hasher::default();
            h.update(d);
            h.finish()
        };
        let mut plain = N64_MAGIC.to_vec();
        plain.extend(4..64u8);
        let swapped: Vec<u8> = plain.chunks(2).flat_map(|p| [p[1], p[0]]).collect();
        let little: Vec<u8> = plain
            .chunks(4)
            .flat_map(|w| [w[3], w[2], w[1], w[0]])
            .collect();
        let as_swapped = |data: &[u8]| {
            let h = hash_reader(&mut &data[..], data.len() as u64).unwrap();
            let found = h
                .headerless
                .iter()
                .find(|h| h.header == HeaderKind::N64AsByteSwapped)
                .map(|h| h.hashes);
            (h, found)
        };
        // Big-endian and little-endian files get them as an extra hash.
        for data in [&plain, &little] {
            assert_eq!(as_swapped(data).1, Some(hashes(&swapped)));
        }
        // A byte-swapped file's own hashes are already in that order.
        let (h, found) = as_swapped(&swapped);
        assert_eq!(found, None);
        assert_eq!(h.hashes, hashes(&swapped));
        assert_eq!(n64_order(&h.headerless), Some(HeaderKind::N64ByteSwapped));
        assert_eq!(n64_order(&as_swapped(&plain).0.headerless), None);
        assert_eq!(
            n64_order(&as_swapped(&little).0.headerless),
            Some(HeaderKind::N64LittleEndian)
        );
    }
}
