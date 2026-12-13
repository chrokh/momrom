//! Reading CD and DVD images in CHD files (MAME's Compressed Hunks of
//! Data).
//!
//! A DVD image (`chdman createdvd`, e.g. a PSP disc) is simple: 2048-byte
//! sectors, nothing else, so its one entry is the `.iso` it was made from,
//! named after the CHD (`Quest (Europe).chd › Quest (Europe).iso`). The rest
//! of this is about CD images.
//!
//! A CHD holds a whole disc: every track, and what a cue sheet would say
//! about them. Redump's DATs list the tracks as `.bin` files, so each track
//! is decompressed and hashed as the `.bin` file it would be, and becomes
//! an entry of the CHD (`Track 01.bin`). The CHD itself is what is copied,
//! as it is, so its own hashes are kept too.
//!
//! The track list is in the CHD's metadata (`CHT2`, or the older `CHTR`):
//! `TRACK:2 TYPE:AUDIO SUBTYPE:NONE FRAMES:7 PREGAP:2 PGTYPE:VAUDIO ...`.
//! Each frame is 2352 bytes of sector data and 96 bytes of subcode, and
//! each track is padded to a multiple of 4 frames. `FRAMES` counts what the
//! track's file held, including a pregap stored in it (`PGTYPE` starting
//! with `V`). Audio is stored with its bytes swapped in pairs, so it is
//! swapped back.

use std::fs::File;
use std::io::{BufReader, Read, Seek};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

use chd::Chd;
use chd::metadata::{KnownMetadata, Metadata};

use super::cache::CachedEntry;
use super::hash::{Hashed, Hasher};
use super::{ArchiveFormat, Collected, ProblemReason, Source, UnreadFile};

const SECTOR: usize = 2352;
const FRAME: usize = SECTOR + 96;
/// Tracks start on a multiple of this many frames.
const TRACK_PADDING: u64 = 4;
/// The largest hunk momrom reads: a sanity limit against damaged files.
const MAX_HUNK: u32 = 1 << 20;

/// One track of a CD image in a CHD.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Track {
    pub number: u32,
    pub audio: bool,
    /// Frames of the track, as its file held them.
    pub frames: u64,
    /// Bytes of each frame that belong to the track's file: 2352 for raw
    /// tracks, fewer for tracks stored without sync and error codes.
    pub data: usize,
}

impl Track {
    /// The size of the track's file.
    pub fn size(&self) -> u64 {
        self.frames * self.data as u64
    }

    /// The entry name the track gets: `Track 01.bin`.
    pub fn entry(&self) -> String {
        format!("Track {:02}.bin", self.number)
    }
}

fn bad(message: impl Into<String>) -> ProblemReason {
    ProblemReason::BadArchive {
        format: ArchiveFormat::Chd,
        message: message.into(),
    }
}

fn chd_error(e: chd::Error) -> ProblemReason {
    match e {
        chd::Error::RequiresParent => {
            bad("it holds only the changes to another CHD, which momrom cannot read")
        }
        e => bad(e.to_string()),
    }
}

/// The tracks of the CD image in `chd`, in order.
pub(super) fn tracks<F: Read + Seek>(chd: &mut Chd<F>) -> Result<Vec<Track>, ProblemReason> {
    let header = chd.header();
    if header.unit_bytes() != FRAME as u32
        || header.hunk_size() == 0
        || header.hunk_size() > MAX_HUNK
        || !header.hunk_size().is_multiple_of(FRAME as u32)
    {
        return Err(bad("not a CD image"));
    }
    let logical_bytes = header.logical_bytes();
    let metadata: Vec<Metadata> = chd.metadata_refs().try_into().map_err(chd_error)?;
    let mut tracks = Vec::new();
    for m in &metadata {
        let tag = m.metatag;
        if tag == KnownMetadata::GdRomTrack as u32 || tag == KnownMetadata::GdRomOld as u32 {
            return Err(bad("a GD-ROM image, which momrom does not read"));
        }
        if tag != KnownMetadata::CdRomTrack2 as u32 && tag != KnownMetadata::CdRomTrack as u32 {
            continue;
        }
        let text = String::from_utf8_lossy(&m.value);
        tracks.push(
            parse_track(text.trim_end_matches('\0'))
                .ok_or_else(|| bad("its track list cannot be read"))?,
        );
    }
    if tracks.is_empty() {
        return Err(bad("not a CD image"));
    }
    tracks.sort_by_key(|t| t.number);
    let frames: u64 = tracks
        .iter()
        .map(|t| t.frames.div_ceil(TRACK_PADDING) * TRACK_PADDING)
        .sum();
    if frames * FRAME as u64 > logical_bytes {
        return Err(bad("its tracks are larger than the image"));
    }
    Ok(tracks)
}

/// One track from its metadata text.
fn parse_track(text: &str) -> Option<Track> {
    let field = |key: &str| {
        text.split_whitespace()
            .find_map(|part| part.strip_prefix(key)?.strip_prefix(':'))
    };
    let data = match field("TYPE")? {
        "MODE1" | "MODE2_FORM1" => 2048,
        "MODE2_FORM2" => 2324,
        "MODE2" | "MODE2_FORM_MIX" => 2336,
        "MODE1_RAW" | "MODE2_RAW" | "AUDIO" => SECTOR,
        _ => return None,
    };
    Some(Track {
        number: field("TRACK")?.parse().ok()?,
        audio: field("TYPE")? == "AUDIO",
        frames: field("FRAMES")?.parse().ok()?,
        data,
    })
}

/// Decompress the image and hash each track as its file would be.
pub(super) fn hash_tracks<F: Read + Seek>(
    chd: &mut Chd<F>,
    tracks: &[Track],
) -> Result<Vec<super::Hashes>, ProblemReason> {
    let hunk_size = chd.header().hunk_size() as usize;
    let hunk_count = chd.header().hunk_count();
    let per_hunk = (hunk_size / FRAME) as u64;
    let mut hunk = vec![0u8; hunk_size];
    let mut compressed = Vec::new();
    let mut loaded: Option<u32> = None;
    let mut start = 0u64;
    let mut out = Vec::with_capacity(tracks.len());
    let mut swapped = [0u8; SECTOR];
    for track in tracks {
        let mut h = Hasher::default();
        for f in 0..track.frames {
            let at = start + f;
            let n = u32::try_from(at / per_hunk).map_err(|_| bad("damaged"))?;
            if n >= hunk_count {
                return Err(bad("its tracks are larger than the image"));
            }
            if loaded != Some(n) {
                chd.hunk(n)
                    .and_then(|mut x| x.read_hunk_in(&mut compressed, &mut hunk))
                    .map_err(chd_error)?;
                loaded = Some(n);
            }
            let offset = (at % per_hunk) as usize * FRAME;
            let data = &hunk[offset..offset + track.data];
            if track.audio {
                for (to, from) in swapped
                    .as_chunks_mut::<2>()
                    .0
                    .iter_mut()
                    .zip(data.as_chunks::<2>().0)
                {
                    to[0] = from[1];
                    to[1] = from[0];
                }
                h.update(&swapped[..data.len()]);
            } else {
                h.update(data);
            }
        }
        out.push(h.finish());
        start += track.frames.div_ceil(TRACK_PADDING) * TRACK_PADDING;
    }
    Ok(out)
}

/// Scan a CHD file: each track becomes an entry, judged by its size before
/// anything is decompressed. If any track could match, the whole image is
/// decompressed and every track is hashed, and the CHD's own hashes are
/// kept for copying it.
pub(super) fn scan_chd(s: &mut Collected, path: &Path) {
    // A damaged file must not take the scan down, whatever the decoder does.
    let result = catch_unwind(AssertUnwindSafe(|| read(s, path)));
    match result {
        Ok(Ok(())) => {}
        Ok(Err(reason)) => s.problem(path, None, reason),
        Err(_) => s.problem(path, None, bad("damaged")),
    }
}

fn open(path: &Path) -> Result<BufReader<File>, ProblemReason> {
    File::open(path)
        .map(BufReader::new)
        .map_err(|e| ProblemReason::Io(e.to_string()))
}

/// The hashes of the CHD file itself, which is what is copied. Kept in
/// the cache as an entry with no name.
fn hash_whole(s: &mut Collected, path: &Path) -> Result<super::Hashes, ProblemReason> {
    let mut h = Hasher::default();
    let mut file = open(path)?;
    let mut buf = vec![0u8; 1 << 16];
    loop {
        match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => h.update(&buf[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(ProblemReason::Io(e.to_string())),
        }
    }
    let whole = h.finish();
    s.entries.push(CachedEntry {
        name: String::new(),
        size: whole.size,
        crc32: Some(whole.crc32),
        hashed: Some(Hashed {
            hashes: whole,
            headerless: Vec::new(),
        }),
    });
    Ok(whole)
}

/// The sector size of a DVD image (`chdman createdvd`), such as a PSP
/// disc.
const DVD_SECTOR: u32 = 2048;

/// The entry name of the image in a DVD CHD: the CHD's name with `.iso`,
/// the form Redump lists (`Quest (Europe).chd` -> `Quest (Europe).iso`).
fn dvd_entry(path: &Path) -> String {
    let stem = path.file_stem().map(|s| s.to_string_lossy());
    format!("{}.iso", stem.as_deref().unwrap_or("image"))
}

/// Scan a DVD image: one entry, the `.iso` it holds, judged by its size
/// before anything is decompressed.
fn read_dvd<F: Read + Seek>(
    s: &mut Collected,
    path: &Path,
    chd: &mut Chd<F>,
) -> Result<(), ProblemReason> {
    let header = chd.header();
    let hunk_size = header.hunk_size();
    let hunk_count = header.hunk_count();
    let size = header.logical_bytes();
    if hunk_size == 0
        || hunk_size > MAX_HUNK
        || !hunk_size.is_multiple_of(DVD_SECTOR)
        || u64::from(hunk_count) * u64::from(hunk_size) < size
    {
        return Err(bad("damaged"));
    }
    let entry = dvd_entry(path);
    let source = Source::Archived {
        archive: path.to_path_buf(),
        format: ArchiveFormat::Chd,
        entry: entry.clone(),
    };
    if !s.is_candidate(&entry, size, None) {
        s.skip(UnreadFile {
            source,
            size,
            crc32: None,
        });
        return Ok(());
    }
    let mut h = Hasher::default();
    let mut hunk = vec![0u8; hunk_size as usize];
    let mut compressed = Vec::new();
    let mut left = size;
    for n in 0..hunk_count {
        if left == 0 {
            break;
        }
        chd.hunk(n)
            .and_then(|mut x| x.read_hunk_in(&mut compressed, &mut hunk))
            .map_err(chd_error)?;
        let take = left.min(u64::from(hunk_size)) as usize;
        h.update(&hunk[..take]);
        left -= take as u64;
    }
    let image = h.finish();
    let whole = hash_whole(s, path)?;
    s.found_in_container(
        source,
        Hashed {
            hashes: image,
            headerless: Vec::new(),
        },
        whole,
    );
    Ok(())
}

fn read(s: &mut Collected, path: &Path) -> Result<(), ProblemReason> {
    let mut chd = Chd::open(open(path)?, None).map_err(chd_error)?;
    if chd.header().unit_bytes() == DVD_SECTOR {
        return read_dvd(s, path, &mut chd);
    }
    let tracks = tracks(&mut chd)?;
    let source = |t: &Track| Source::Archived {
        archive: path.to_path_buf(),
        format: ArchiveFormat::Chd,
        entry: t.entry(),
    };
    if !tracks
        .iter()
        .any(|t| s.is_candidate(&t.entry(), t.size(), None))
    {
        for t in &tracks {
            s.skip(UnreadFile {
                source: source(t),
                size: t.size(),
                crc32: None,
            });
        }
        return Ok(());
    }

    let hashes = hash_tracks(&mut chd, &tracks)?;
    let whole = hash_whole(s, path)?;
    for (t, h) in tracks.iter().zip(hashes) {
        s.found_in_container(
            source(t),
            Hashed {
                hashes: h,
                headerless: Vec::new(),
            },
            whole,
        );
    }
    Ok(())
}

/// One entry of a CHD (a data track of a CD image, or the image of a DVD),
/// read at any offset as its file would be, decompressing only the hunks
/// that are asked for. For guessing a system from the start of a disc
/// image (`guess`); scanning reads the whole image with `hash_tracks`.
pub(crate) struct EntryReader {
    chd: Chd<BufReader<File>>,
    /// The entry's first unit (frame, or DVD sector) in the image.
    start: u64,
    /// Units in the entry.
    units: u64,
    /// Bytes of each unit that belong to the entry's file.
    data: usize,
    /// Bytes of each unit as stored: a CD frame with its subcode, or a
    /// DVD sector.
    unit: usize,
    hunk: Vec<u8>,
    compressed: Vec<u8>,
    loaded: Option<u32>,
}

impl EntryReader {
    /// Open the entry `entry` (as the scan names it) of the CHD at `path`.
    /// `None` for an audio track, an entry the CHD does not have, or a
    /// file that cannot be read.
    pub(crate) fn open(path: &Path, entry: &str) -> Option<EntryReader> {
        let mut chd = Chd::open(open(path).ok()?, None).ok()?;
        let header = chd.header();
        let hunk_size = header.hunk_size();
        if hunk_size == 0 || hunk_size > MAX_HUNK {
            return None;
        }
        let (start, units, data, unit) = if header.unit_bytes() == DVD_SECTOR {
            if entry != dvd_entry(path) || !hunk_size.is_multiple_of(DVD_SECTOR) {
                return None;
            }
            let units = header.logical_bytes() / u64::from(DVD_SECTOR);
            (0, units, DVD_SECTOR as usize, DVD_SECTOR as usize)
        } else {
            let tracks = tracks(&mut chd).ok()?;
            let mut start = 0u64;
            let mut found = None;
            for t in &tracks {
                if t.entry() == entry {
                    found = Some((start, t));
                    break;
                }
                start += t.frames.div_ceil(TRACK_PADDING) * TRACK_PADDING;
            }
            let (start, track) = found?;
            if track.audio {
                return None;
            }
            (start, track.frames, track.data, FRAME)
        };
        Some(EntryReader {
            chd,
            start,
            units,
            data,
            unit,
            hunk: vec![0u8; hunk_size as usize],
            compressed: Vec::new(),
            loaded: None,
        })
    }

    /// Bytes of each sector in the entry's file: 2352 for raw tracks, 2048
    /// for a DVD or a track stored without sync and error codes, and so on.
    pub(crate) fn sector_size(&self) -> usize {
        self.data
    }

    /// Read at `offset` of the entry's file, up to the end of one unit.
    /// `Ok(0)` at the end of the entry.
    pub(crate) fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        let invalid = |m: &str| std::io::Error::new(std::io::ErrorKind::InvalidData, m.to_string());
        let unit = offset / self.data as u64;
        if unit >= self.units || buf.is_empty() {
            return Ok(0);
        }
        let per_hunk = (self.hunk.len() / self.unit) as u64;
        let at = self.start + unit;
        let n = u32::try_from(at / per_hunk).map_err(|_| invalid("damaged"))?;
        if n >= self.chd.header().hunk_count() {
            return Err(invalid("its tracks are larger than the image"));
        }
        if self.loaded != Some(n) {
            self.loaded = None;
            self.chd
                .hunk(n)
                .and_then(|mut x| x.read_hunk_in(&mut self.compressed, &mut self.hunk))
                .map_err(|e| invalid(&e.to_string()))?;
            self.loaded = Some(n);
        }
        let within = (offset % self.data as u64) as usize;
        let begin = (at % per_hunk) as usize * self.unit + within;
        let take = (self.data - within).min(buf.len());
        buf[..take].copy_from_slice(&self.hunk[begin..begin + take]);
        Ok(take)
    }
}

/// Write a CD image as a CHD file, for tests: each track is raw data
/// (`MODE2_RAW`) or audio, as its `.bin` file would hold it.
#[cfg(test)]
pub(crate) fn write_test_chd(path: &Path, tracks: &[(bool, &[u8])]) {
    use chd::write::{ChdWriteOptions, ChdWriter};
    use std::io::Write;

    let mut w = ChdWriter::new(File::create(path).unwrap(), ChdWriteOptions::cd()).unwrap();
    for (i, (audio, data)) in tracks.iter().enumerate() {
        let meta = format!(
            "TRACK:{} TYPE:{} SUBTYPE:NONE FRAMES:{} PREGAP:0 PGTYPE:MODE1 PGSUB:NONE POSTGAP:0",
            i + 1,
            if *audio { "AUDIO" } else { "MODE2_RAW" },
            data.len() / SECTOR
        );
        let meta = std::ffi::CString::new(meta).unwrap();
        w.add_metadata(KnownMetadata::CdRomTrack2, meta.as_c_str(), true)
            .unwrap();
    }
    for (audio, data) in tracks {
        let frames = data.len() / SECTOR;
        for sector in data.as_chunks::<SECTOR>().0 {
            let mut frame = [0u8; FRAME];
            frame[..SECTOR].copy_from_slice(sector);
            if *audio {
                for pair in frame[..SECTOR].as_chunks_mut::<2>().0 {
                    pair.swap(0, 1);
                }
            }
            w.write_all(&frame).unwrap();
        }
        let padding = (frames as u64).div_ceil(TRACK_PADDING) * TRACK_PADDING - frames as u64;
        for _ in 0..padding {
            w.write_all(&[0u8; FRAME]).unwrap();
        }
    }
    w.finish().unwrap();
}

/// Write a DVD image as a CHD file, for tests.
#[cfg(test)]
pub(crate) fn write_test_dvd_chd(path: &Path, image: &[u8]) {
    use chd::write::{ChdWriteOptions, ChdWriter};
    use std::io::Write;

    let mut w = ChdWriter::new(File::create(path).unwrap(), ChdWriteOptions::dvd()).unwrap();
    w.write_all(image).unwrap();
    w.finish().unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::{Cache, Candidate, ScanOptions, scan, scan_cached};

    fn data(sectors: usize, seed: u32) -> Vec<u8> {
        (0..sectors * SECTOR)
            .map(|i| ((i as u32).wrapping_mul(2654435761) ^ seed) as u8)
            .collect()
    }

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("momrom-chd-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn each_track_is_hashed_as_its_bin_file() {
        let dir = temp_dir("tracks");
        let (t1, t2, t3) = (data(5, 1), data(7, 2), data(3, 3));
        let path = dir.join("game.chd");
        write_test_chd(&path, &[(false, &t1), (true, &t2), (true, &t3)]);
        let report = scan(&dir, |_| {}).unwrap();
        assert!(report.problems.is_empty(), "{:?}", report.problems);
        let whole = std::fs::read(&path).unwrap();
        assert_eq!(report.files.len(), 3);
        for (i, (f, t)) in report.files.iter().zip([&t1, &t2, &t3]).enumerate() {
            assert_eq!(f.hashes.size, t.len() as u64);
            assert_eq!(f.hashes.crc32, crc32fast::hash(t));
            assert_eq!(f.source.file_name(), format!("Track {:02}.bin", i + 1));
            assert_eq!(f.container.unwrap().crc32, crc32fast::hash(&whole));
            assert_eq!(f.container.unwrap().size, whole.len() as u64);
        }

        // From the cache, with the same result.
        let mut cache = Cache::default();
        let options = ScanOptions {
            threads: 1,
            candidate: None,
        };
        let first = scan_cached(&dir, &options, &mut cache, None, |_| {}).unwrap();
        let again = scan_cached(&dir, &options, &mut cache, None, |_| {}).unwrap();
        assert_eq!(again.from_cache, 3);
        assert_eq!(again.files, first.files);
        assert_eq!(first.files, report.files);
    }

    #[test]
    fn a_chd_whose_tracks_cannot_match_is_not_decompressed() {
        let dir = temp_dir("unread");
        write_test_chd(&dir.join("game.chd"), &[(false, &data(4, 1))]);
        let never: Candidate<'_> = &|_, _| false;
        let options = ScanOptions {
            threads: 1,
            candidate: Some(never),
        };
        let report = crate::scan::scan_with(&dir, &options, |_| {}).unwrap();
        assert!(report.files.is_empty());
        assert_eq!(report.unread.len(), 1);
        assert_eq!(report.unread[0].size, 4 * SECTOR as u64);
    }

    #[test]
    fn damaged_chd_files_are_problems() {
        let dir = temp_dir("damaged");
        let path = dir.join("game.chd");
        write_test_chd(&path, &[(false, &data(16, 1))]);
        let whole = std::fs::read(&path).unwrap();
        std::fs::write(&path, &whole[..whole.len() / 2]).unwrap();
        std::fs::write(dir.join("junk.chd"), b"not a chd at all").unwrap();
        let report = scan(&dir, |_| {}).unwrap();
        assert!(report.files.is_empty(), "{:?}", report.files);
        assert_eq!(report.problems.len(), 2, "{:?}", report.problems);
        for p in &report.problems {
            assert_eq!(p.reason.kind(), "damaged archive");
        }
    }

    #[test]
    fn track_metadata_is_parsed() {
        let t = parse_track(
            "TRACK:2 TYPE:AUDIO SUBTYPE:NONE FRAMES:7 PREGAP:2 PGTYPE:VAUDIO PGSUB:NONE POSTGAP:0",
        )
        .unwrap();
        assert_eq!(
            t,
            Track {
                number: 2,
                audio: true,
                frames: 7,
                data: 2352
            }
        );
        assert_eq!(t.size(), 7 * 2352);
        assert_eq!(t.entry(), "Track 02.bin");
        // The older form, without pregap fields.
        let t = parse_track("TRACK:1 TYPE:MODE1 SUBTYPE:NONE FRAMES:10").unwrap();
        assert_eq!((t.data, t.audio), (2048, false));
        assert!(parse_track("TRACK:1 TYPE:SOMETHING FRAMES:10").is_none());
        assert!(parse_track("TYPE:AUDIO FRAMES:10").is_none());
    }
}
