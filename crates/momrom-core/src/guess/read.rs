//! Reading the start of files for [`content`](super::content): loose files,
//! zip entries, a CHD's tracks and ECM images, a few sectors each, on all
//! cores. Entries of 7z and rar archives are not read: momrom decodes
//! those archives in one pass, and in a solid one, reading one entry means
//! decoding everything before it.

use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::content::{self, Layout, ReadAt};
use crate::dat::System;
use crate::scan::{ArchiveFormat, ChdEntryReader, Source, decode_ecm};

/// The most of a file that is read from the start (decoded, for an ECM
/// file or a zip entry): far more than any mark in `content` needs.
const MOST: usize = 4 << 20;

/// The system each of `files` points to by its content, in order.
pub(super) fn systems(files: &[&Source]) -> Vec<Option<System>> {
    // One job per file on disk, so each archive is opened once.
    let mut jobs: Vec<(PathBuf, Vec<usize>)> = Vec::new();
    let mut index: std::collections::HashMap<&Path, usize> = std::collections::HashMap::new();
    for (i, source) in files.iter().enumerate() {
        let path = source.path();
        let job = *index.entry(path).or_insert_with(|| {
            jobs.push((path.to_path_buf(), Vec::new()));
            jobs.len() - 1
        });
        jobs[job].1.push(i);
    }
    let out = Mutex::new(vec![None; files.len()]);
    let next = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .min(jobs.len().max(1));
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                loop {
                    let j = next.fetch_add(1, Ordering::Relaxed);
                    let Some((path, members)) = jobs.get(j) else {
                        break;
                    };
                    let sources: Vec<&Source> = members.iter().map(|&i| files[i]).collect();
                    // A damaged file must not take the run down, whatever a
                    // decoder does.
                    let found = catch_unwind(AssertUnwindSafe(|| read_file(path, &sources)))
                        .unwrap_or_else(|_| vec![None; sources.len()]);
                    let mut out = out.lock().unwrap_or_else(|e| e.into_inner());
                    for (&i, system) in members.iter().zip(found) {
                        out[i] = system;
                    }
                }
            });
        }
    });
    out.into_inner().unwrap_or_else(|e| e.into_inner())
}

/// The systems of `sources`, which are all in the file at `path`.
fn read_file(path: &Path, sources: &[&Source]) -> Vec<Option<System>> {
    let none = || vec![None; sources.len()];
    // Only regular files: reading a pipe or a device can block forever.
    if !std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file()) {
        return none();
    }
    let Some(first) = sources.first() else {
        return none();
    };
    match first {
        Source::Loose { path } => vec![loose(path)],
        Source::Archived { format, .. } => match format {
            ArchiveFormat::Zip => zip_entries(path, sources).unwrap_or_else(none),
            ArchiveFormat::Chd => sources.iter().map(|s| chd_entry(path, s)).collect(),
            ArchiveFormat::SevenZip | ArchiveFormat::Rar => none(),
        },
    }
}

fn is_ecm(name: &str) -> bool {
    name.len() > 4 && name[name.len() - 4..].eq_ignore_ascii_case(".ecm")
}

fn loose(path: &Path) -> Option<System> {
    let file = File::open(path).ok()?;
    let name = path.file_name()?.to_str()?;
    if is_ecm(name) {
        let mut image = ecm_image(&mut BufReader::new(file));
        return content::system_of(&mut image, None);
    }
    content::system_of(&mut FileAt(file), None)
}

fn zip_entries(path: &Path, sources: &[&Source]) -> Option<Vec<Option<System>>> {
    let mut zip = zip::ZipArchive::new(BufReader::new(File::open(path).ok()?)).ok()?;
    let mut out = Vec::with_capacity(sources.len());
    for source in sources {
        let Source::Archived { entry, .. } = source else {
            out.push(None);
            continue;
        };
        let system = match zip.by_name(entry) {
            Ok(mut file) if !file.encrypted() => {
                if is_ecm(entry) {
                    content::system_of(&mut ecm_image(&mut file), None)
                } else {
                    content::system_of(&mut Stream::new(&mut file), None)
                }
            }
            _ => None,
        };
        out.push(system);
    }
    Some(out)
}

fn chd_entry(path: &Path, source: &Source) -> Option<System> {
    let Source::Archived { entry, .. } = source else {
        return None;
    };
    let mut reader = ChdEntryReader::open(path, entry)?;
    let layout = match reader.sector_size() {
        2048 => Some(Layout::COOKED),
        // Mode 2 without sync and header: the subheader comes first.
        2336 => Some(Layout {
            stride: 2336,
            offset: 8,
        }),
        2352 => None,
        _ => return None,
    };
    content::system_of(&mut ChdAt(&mut reader), layout)
}

/// The start of the image an ECM file holds, at most [`MOST`] bytes.
fn ecm_image(r: &mut dyn Read) -> Prefix {
    let mut image = Vec::new();
    // Decoding stops with an error once there is enough, or at a damaged
    // part: either way, what was decoded is what there is.
    let _ = decode_ecm(r, &mut |piece| {
        let take = piece.len().min(MOST - image.len());
        image.extend_from_slice(&piece[..take]);
        if image.len() >= MOST {
            return Err(io::Error::other("enough"));
        }
        Ok(())
    });
    Prefix(image)
}

/// Copy from `data` at `offset` into `buf`, as far as `data` goes.
fn copy_from(data: &[u8], offset: u64, buf: &mut [u8]) -> usize {
    let start = usize::try_from(offset)
        .unwrap_or(usize::MAX)
        .min(data.len());
    let n = buf.len().min(data.len() - start);
    buf[..n].copy_from_slice(&data[start..start + n]);
    n
}

/// The start of a decoded image, held in memory.
struct Prefix(Vec<u8>);

impl ReadAt for Prefix {
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        Ok(copy_from(&self.0, offset, buf))
    }
}

/// A loose file, read where asked.
struct FileAt(File);

impl ReadAt for FileAt {
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        self.0.seek(SeekFrom::Start(offset))?;
        self.0.read(buf)
    }
}

struct ChdAt<'a>(&'a mut ChdEntryReader);

impl ReadAt for ChdAt<'_> {
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        self.0.read_at(offset, buf)
    }
}

/// A stream (a compressed zip entry), read from the start only as far as
/// asked, and at most [`MOST`] bytes.
struct Stream<R> {
    r: R,
    read: Vec<u8>,
    ended: bool,
}

impl<R: Read> Stream<R> {
    fn new(r: R) -> Stream<R> {
        Stream {
            r,
            read: Vec::new(),
            ended: false,
        }
    }
}

impl<R: Read> ReadAt for Stream<R> {
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        let want = usize::try_from(offset)
            .unwrap_or(usize::MAX)
            .saturating_add(buf.len())
            .min(MOST);
        let mut chunk = [0u8; 1 << 14];
        while !self.ended && self.read.len() < want {
            match self.r.read(&mut chunk) {
                Ok(0) => self.ended = true,
                Ok(n) => self.read.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => {
                    self.ended = true;
                    return Err(e);
                }
            }
        }
        Ok(copy_from(&self.read, offset, buf))
    }
}
