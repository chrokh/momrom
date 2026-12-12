//! Walking the input folder and hashing every file.
//!
//! - Loose files, zip, 7z and RAR archives. Folders are walked recursively, in a
//!   stable order. Archives inside archives are not opened.
//! - CRC32 and SHA1 are computed in a single read.
//! - Known copier headers (SNES 512 bytes, NES iNES 16 bytes) are detected,
//!   and the file is hashed both with and without the header, so matching can
//!   use either. Interleaved Mega Drive `.smd` files are also hashed as the
//!   plain ROM they hold. The file itself is never changed.
//!
//! - Files on disk are read in parallel.
//! - Optionally, a [`ScanOptions::candidate`] test skips files that cannot
//!   match anything: for archive entries it uses the size and CRC32 stored
//!   in the archive's directory, so they are not even decompressed. Such
//!   files are listed in [`ScanReport::unread`].
//!
//! Nothing is printed. Progress is reported through a callback, and the
//! result is returned as data.

mod archive;
mod cache;
mod chd;
mod ciso;
mod ecm;
mod hash;
mod rar;
#[cfg(test)]
mod tests;

use std::fmt;
use std::fs::{self, File};
use std::io::{self, BufReader, Read};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::Instant;

pub(crate) use archive::extract_entries as extract_archive_entries;
pub use cache::{Cache, CacheSaving};
pub use hash::{Hashes, HeaderKind, n64_order};

#[cfg(test)]
pub(crate) use chd::{write_test_chd, write_test_dvd_chd};

/// Builds ECM files for tests.
#[cfg(test)]
pub(crate) fn ecm_builder() -> ecm::build::Builder {
    ecm::build::Builder::new()
}

/// Decode the ECM file in `r`, passing the disc image it holds to `out`
/// piece by piece. An error if it is not a valid ECM file.
pub(crate) fn decode_ecm(
    r: &mut dyn std::io::Read,
    out: &mut dyn FnMut(&[u8]) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let mut magic = [0u8; 4];
    r.read_exact(&mut magic)?;
    if magic != ecm::MAGIC {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "not an ECM file",
        ));
    }
    ecm::decode(r, out)
}

/// Decode the CSO or ZSO file in `r`, passing the disc image it holds to
/// `out` piece by piece. An error if it is not a valid file.
pub(crate) fn decode_ciso(
    r: &mut dyn std::io::Read,
    out: &mut dyn FnMut(&[u8]) -> std::io::Result<()>,
) -> std::io::Result<()> {
    ciso::decode(r, out)
}

/// Builds CSO and ZSO files for tests.
#[cfg(test)]
pub(crate) use ciso::build as ciso_build;

use cache::{CachedEntry, CachedFile, Stamp};

/// One file found in the input, loose or inside an archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScannedFile {
    pub source: Source,
    /// Hashes of the whole file.
    pub hashes: Hashes,
    /// Hashes without a detected copier header (and, for `.smd`, with the
    /// data de-interleaved), one per header the file seems to have. Usually
    /// none or one.
    pub headerless: Vec<Headerless>,
    /// For a track in a CHD file, the hashes of the whole CHD, which is
    /// what is copied. `None` for every other file.
    pub container: Option<Hashes>,
}

/// A file that was found but not read, because the
/// [`ScanOptions::candidate`] test said it cannot match anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnreadFile {
    pub source: Source,
    pub size: u64,
    /// The CRC32 stored in the archive, if any. `None` for loose files.
    pub crc32: Option<u32>,
}

/// Hashes of a file with its copier header skipped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Headerless {
    pub header: HeaderKind,
    pub hashes: Hashes,
}

/// Where a scanned file is.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Source {
    Loose {
        path: PathBuf,
    },
    Archived {
        archive: PathBuf,
        format: ArchiveFormat,
        /// The entry's path inside the archive, with `/` separators.
        entry: String,
    },
}

impl Source {
    /// The file on disk: the loose file itself, or the archive.
    pub fn path(&self) -> &Path {
        match self {
            Source::Loose { path } => path,
            Source::Archived { archive, .. } => archive,
        }
    }

    pub fn is_archived(&self) -> bool {
        matches!(self, Source::Archived { .. })
    }

    /// The file name, e.g. `Space Station (USA).sfc`, also inside an archive.
    pub fn file_name(&self) -> &str {
        match self {
            Source::Loose { path } => path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default(),
            Source::Archived { entry, .. } => entry.rsplit('/').next().unwrap_or(entry),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ArchiveFormat {
    Zip,
    SevenZip,
    /// Any RAR version, RAR 1.3 to RAR 7. Multi-volume archives are not
    /// read yet.
    Rar,
    /// A CD or DVD image in a CHD file. A CD image's entries are its
    /// tracks, named `Track 01.bin` and so on; a DVD image has one entry,
    /// the `.iso` it holds. It is never unpacked: it is copied whole.
    Chd,
}

impl ArchiveFormat {
    pub(crate) fn from_path(path: &Path) -> Option<ArchiveFormat> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "zip" => Some(ArchiveFormat::Zip),
            "7z" => Some(ArchiveFormat::SevenZip),
            "rar" => Some(ArchiveFormat::Rar),
            "chd" => Some(ArchiveFormat::Chd),
            _ => None,
        }
    }
}

impl fmt::Display for ArchiveFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ArchiveFormat::Zip => "zip",
            ArchiveFormat::SevenZip => "7z",
            ArchiveFormat::Rar => "rar",
            ArchiveFormat::Chd => "CHD",
        })
    }
}

/// A file, folder or archive entry that could not be read. Scanning goes on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanProblem {
    pub path: PathBuf,
    /// The entry inside an archive, if the problem is with one entry.
    pub entry: Option<String>,
    pub reason: ProblemReason,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProblemReason {
    #[error("could not be read: {0}")]
    Io(String),
    #[error("damaged or unsupported {format} archive: {message}")]
    BadArchive {
        format: ArchiveFormat,
        message: String,
    },
    #[error("password-protected, so it cannot be read")]
    Encrypted,
    /// A pipe, device or socket, not a file. It is never read, since reading
    /// one can block forever or never end.
    #[error("not a regular file (a pipe, device or socket), so it is not read")]
    NotAFile,
}

impl ProblemReason {
    /// A short fixed string for the kind of problem, for reports. The
    /// full text (with the system's own message) is the `Display` text.
    pub fn kind(&self) -> &'static str {
        match self {
            ProblemReason::Io(_) => "read error",
            ProblemReason::BadArchive { .. } => "damaged archive",
            ProblemReason::Encrypted => "password protected",
            ProblemReason::NotAFile => "not a regular file",
        }
    }
}

/// Reported to the callback while scanning.
///
/// Files on disk are read in parallel, so `File` and `Problem` events for
/// different files arrive in no particular order. The returned
/// [`ScanReport`] is always in walk order.
#[derive(Debug, Clone, Copy)]
pub enum ScanEvent<'a> {
    /// The input was walked. This many files on disk (loose files and
    /// archives) will be read, with this many bytes in total.
    Started { files: usize, bytes: u64 },
    /// A file was hashed.
    File(&'a ScannedFile),
    /// A file was skipped by the [`ScanOptions::candidate`] test.
    Unread(&'a UnreadFile),
    /// Something could not be read. It is skipped.
    Problem(&'a ScanProblem),
    /// A file on disk, loose or archive, has been read completely.
    Progress(ScanProgress<'a>),
}

/// How far the scan has come. Counts files on disk, not archive entries.
#[derive(Debug, Clone, Copy)]
pub struct ScanProgress<'a> {
    /// The file on disk that was just finished.
    pub path: &'a Path,
    pub done_files: usize,
    pub total_files: usize,
    pub done_bytes: u64,
    pub total_bytes: u64,
}

/// Everything found by [`scan`], in the order it was found.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ScanReport {
    pub files: Vec<ScannedFile>,
    /// How many of [`ScanReport::files`] came from the checksum cache
    /// instead of being read.
    pub from_cache: usize,
    /// Files skipped by the [`ScanOptions::candidate`] test.
    pub unread: Vec<UnreadFile>,
    pub problems: Vec<ScanProblem>,
    /// Why the checksum cache could not be saved, if it was asked to be
    /// saved and could not. The scan itself is not affected.
    pub cache_error: Option<String>,
}

/// Decides from a file's size, and the CRC32 stored in an archive if there
/// is one, whether the file could match anything and is worth reading.
/// See [`possible_rom_sizes`] for what to allow.
pub type Candidate<'a> = &'a (dyn Fn(u64, Option<u32>) -> bool + Sync);

/// How to scan.
#[derive(Clone, Copy)]
pub struct ScanOptions<'a> {
    /// Reading threads, at least one.
    pub threads: usize,
    /// Read only files for which this returns `true`. The rest are listed
    /// in [`ScanReport::unread`]. `None` reads everything.
    pub candidate: Option<Candidate<'a>>,
}

impl Default for ScanOptions<'_> {
    /// One thread per CPU core, and every file is read.
    fn default() -> Self {
        ScanOptions {
            threads: std::thread::available_parallelism().map_or(1, NonZeroUsize::get),
            candidate: None,
        }
    }
}

/// The sizes a file of `size` bytes could have once a copier header is
/// skipped, including `size` itself. (An `.smd` header is 512 bytes, like
/// the SNES one, so `.smd` files are covered.) A [`Candidate`] test must accept a
/// file whose size is not in the DAT if one of these sizes is.
pub fn possible_rom_sizes(size: u64) -> impl Iterator<Item = u64> {
    let snes = (size > 512 && size % 1024 == 512).then(|| size - 512);
    let ines = (size >= 16).then(|| size - 16);
    std::iter::once(size).chain(snes).chain(ines)
}

/// Errors that stop the scan before it starts.
#[derive(Debug, thiserror::Error)]
pub enum ScanError {
    #[error("cannot read {}: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

/// Files that operating systems create on their own. They are skipped.
/// The names of the files in a zip, 7z or rar archive, read from its
/// directory or headers without decompressing anything. `None` for other
/// files and archives that cannot be read.
pub(crate) fn archive_names(path: &Path) -> Option<Vec<String>> {
    match ArchiveFormat::from_path(path)? {
        ArchiveFormat::Zip => archive::zip_names(path),
        ArchiveFormat::SevenZip => archive::sevenz_names(path),
        ArchiveFormat::Rar => rar::names(path),
        ArchiveFormat::Chd => None,
    }
}

pub(crate) fn is_os_clutter(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    // `._name`: macOS metadata on drives that are not formatted for macOS.
    matches!(lower.as_str(), ".ds_store" | "thumbs.db" | "desktop.ini") || name.starts_with("._")
}

/// Scan a folder (recursively), a single file or a single archive.
///
/// The input is walked first, then files are read in parallel, one thread
/// per CPU core. `on_event` is called on the calling thread for every hashed
/// file, every problem and every finished file on disk, as they happen, so a
/// front end can show progress. Files that cannot be read are reported as
/// problems and skipped. Only a missing or unreadable `root` is an error.
/// Input files are opened read-only and never changed.
pub fn scan(root: &Path, on_event: impl FnMut(ScanEvent<'_>)) -> Result<ScanReport, ScanError> {
    scan_with(root, &ScanOptions::default(), on_event)
}

/// Like [`scan`], with a fixed number of reading threads (at least one).
pub fn scan_with_threads(
    root: &Path,
    threads: usize,
    on_event: impl FnMut(ScanEvent<'_>),
) -> Result<ScanReport, ScanError> {
    let options = ScanOptions {
        threads,
        candidate: None,
    };
    scan_with(root, &options, on_event)
}

/// Like [`scan`], with options.
pub fn scan_with(
    root: &Path,
    options: &ScanOptions<'_>,
    on_event: impl FnMut(ScanEvent<'_>),
) -> Result<ScanReport, ScanError> {
    scan_inner(root, options, None, None, on_event)
}

/// Like [`scan_with`], with a checksum cache. Files that have not changed
/// since they were cached are not read: their hashes come from the cache.
/// Afterwards the cache holds what this scan found under `root`.
///
/// With `saving`, the cache is also saved while scanning, at most once per
/// [`CacheSaving::every`], so an interrupted scan keeps what it has read
/// so far, and once more when the scan is done. A failed save is reported
/// in [`ScanReport::cache_error`]; after one, no more saves are tried
/// until the last one.
pub fn scan_cached(
    root: &Path,
    options: &ScanOptions<'_>,
    cache: &mut Cache,
    saving: Option<CacheSaving<'_>>,
    on_event: impl FnMut(ScanEvent<'_>),
) -> Result<ScanReport, ScanError> {
    scan_inner(root, options, Some(cache), saving, on_event)
}

fn scan_inner(
    root: &Path,
    options: &ScanOptions<'_>,
    cache: Option<&mut Cache>,
    saving: Option<CacheSaving<'_>>,
    mut on_event: impl FnMut(ScanEvent<'_>),
) -> Result<ScanReport, ScanError> {
    let threads = options.threads;
    let shared: Option<&Cache> = cache.as_deref();
    let candidate = options.candidate;
    let meta = fs::metadata(root).map_err(|source| ScanError::Io {
        path: root.to_path_buf(),
        source,
    })?;
    let mut items = Vec::new();
    if meta.is_dir() {
        // An unreadable root folder is an error, not a problem.
        fs::read_dir(root).map_err(|source| ScanError::Io {
            path: root.to_path_buf(),
            source,
        })?;
        walk(root, &mut items);
    } else {
        items.push(Item::File {
            path: root.to_path_buf(),
            size: meta.len(),
            stamp: Stamp::of(&meta),
        });
    }

    let (total_files, total_bytes) = items.iter().fold((0, 0), |(n, b), item| match item {
        Item::File { size, .. } => (n + 1, b + size),
        Item::Problem(_) => (n, b),
    });
    on_event(ScanEvent::Started {
        files: total_files,
        bytes: total_bytes,
    });

    // Walk problems are known already; report them first.
    let mut results: Vec<Option<Collected>> = Vec::with_capacity(items.len());
    for item in &items {
        match item {
            Item::Problem(p) => {
                on_event(ScanEvent::Problem(p));
                results.push(Some(Collected {
                    problems: vec![p.clone()],
                    ..Collected::default()
                }));
            }
            Item::File { .. } => results.push(None),
        }
    }

    // What this scan found for the cache, and when it was last saved.
    let mut fresh: Vec<(String, CachedFile)> = Vec::new();
    let mut cache_error: Option<String> = None;
    let mut last_save = Instant::now();

    let next = AtomicUsize::new(0);
    let (tx, rx) = mpsc::channel::<(usize, Collected)>();
    std::thread::scope(|s| {
        for _ in 0..threads.max(1).min(total_files.max(1)) {
            let tx = tx.clone();
            let (items, next) = (&items, &next);
            s.spawn(move || {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(item) = items.get(i) else { break };
                    if let Item::File { path, size, stamp } = item {
                        let mut c = Collected {
                            candidate,
                            cache: shared,
                            ..Collected::default()
                        };
                        c.file(path, *size, *stamp);
                        if tx.send((i, c)).is_err() {
                            break;
                        }
                    }
                }
            });
        }
        drop(tx);

        let (mut done_files, mut done_bytes) = (0, 0);
        for (i, mut c) in rx {
            fresh.extend(c.record.take());
            if let (Some(cache), Some(saving)) = (shared, &saving)
                && cache_error.is_none()
                && last_save.elapsed() >= saving.every
            {
                if let Err(e) = cache.save_with(&fresh, saving.path) {
                    cache_error = Some(e.to_string());
                }
                last_save = Instant::now();
            }
            for f in &c.files {
                on_event(ScanEvent::File(f));
            }
            for f in &c.unread {
                on_event(ScanEvent::Unread(f));
            }
            for p in &c.problems {
                on_event(ScanEvent::Problem(p));
            }
            let Item::File { path, size, .. } = &items[i] else {
                unreachable!("only files are sent")
            };
            done_files += 1;
            done_bytes += size;
            on_event(ScanEvent::Progress(ScanProgress {
                path,
                done_files,
                total_files,
                done_bytes,
                total_bytes,
            }));
            results[i] = Some(c);
        }
    });

    let mut report = ScanReport::default();
    for c in results.into_iter().flatten() {
        report.files.extend(c.files);
        report.unread.extend(c.unread);
        report.problems.extend(c.problems);
        report.from_cache += c.from_cache;
    }
    if let Some(cache) = cache {
        cache.update(root, fresh);
        if let Some(saving) = saving {
            report.cache_error = cache.save(saving.path).err().map(|e| e.to_string());
        }
    }
    Ok(report)
}

/// Something found while walking: a file to read, or a problem.
enum Item {
    File {
        path: PathBuf,
        size: u64,
        stamp: Option<Stamp>,
    },
    Problem(ScanProblem),
}

fn walk(dir: &Path, items: &mut Vec<Item>) {
    let problem = |path: &Path, e: io::Error| {
        Item::Problem(ScanProblem {
            path: path.to_path_buf(),
            entry: None,
            reason: ProblemReason::Io(e.to_string()),
        })
    };
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => return items.push(problem(dir, e)),
    };
    let mut paths = Vec::new();
    for entry in entries {
        match entry {
            Ok(entry) => paths.push(entry.path()),
            Err(e) => items.push(problem(dir, e)),
        }
    }
    paths.sort();

    for path in paths {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if is_os_clutter(name) {
            continue;
        }
        let is_symlink = fs::symlink_metadata(&path).is_ok_and(|m| m.is_symlink());
        match fs::metadata(&path) {
            // Linked folders are not followed, to avoid loops.
            Ok(meta) if meta.is_dir() && is_symlink => {}
            Ok(meta) if meta.is_dir() => walk(&path, items),
            Ok(meta) if !meta.is_file() => items.push(Item::Problem(ScanProblem {
                path,
                entry: None,
                reason: ProblemReason::NotAFile,
            })),
            Ok(meta) => items.push(Item::File {
                path,
                size: meta.len(),
                stamp: Stamp::of(&meta),
            }),
            Err(e) => items.push(problem(&path, e)),
        }
    }
}

/// What was found in one file on disk.
#[derive(Default)]
struct Collected<'a> {
    candidate: Option<Candidate<'a>>,
    cache: Option<&'a Cache>,
    files: Vec<ScannedFile>,
    unread: Vec<UnreadFile>,
    problems: Vec<ScanProblem>,
    /// Hashed files taken from the cache.
    from_cache: usize,
    /// Every loose file or archive entry seen, for the cache.
    entries: Vec<CachedEntry>,
    /// What to store in the cache for this file, if anything.
    record: Option<(String, CachedFile)>,
}

impl Collected<'_> {
    fn file(&mut self, path: &Path, size: u64, stamp: Option<Stamp>) {
        let archive = ArchiveFormat::from_path(path);
        let key = stamp.and_then(|_| cache::key_of(path));
        if let (Some(cache), Some(stamp), Some(key)) = (self.cache, stamp, &key)
            && let Some(cached) = cache.get(key)
            && cached.stamp == stamp
            && cached.archive == archive.is_some()
            && self.replay(path, archive, cached)
        {
            self.record = Some((key.clone(), cached.clone()));
            return;
        }

        self.read(path, archive, size);
        // Files with a problem are not cached, so they are tried again.
        if self.problems.is_empty()
            && let (Some(stamp), Some(key)) = (stamp, key)
        {
            let entries = std::mem::take(&mut self.entries);
            self.record = Some((
                key,
                CachedFile {
                    stamp,
                    archive: archive.is_some(),
                    entries,
                },
            ));
        }
    }

    /// Use the cache for a file that has not changed, if every entry that
    /// could match was read last time. Returns `false`, having done
    /// nothing, if the file must be read.
    fn replay(&mut self, path: &Path, archive: Option<ArchiveFormat>, cached: &CachedFile) -> bool {
        // Loose files are judged by size alone, as when they are read.
        let stored_crc = |e: &CachedEntry| if archive.is_some() { e.crc32 } else { None };
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        let name = |e: &'_ CachedEntry| -> String {
            if archive.is_some() {
                e.name.clone()
            } else {
                file_name.to_string()
            }
        };
        if cached
            .entries
            .iter()
            .any(|e| e.hashed.is_none() && self.is_candidate(&name(e), e.size, stored_crc(e)))
        {
            return false;
        }
        // A CHD's own hashes are kept as an entry with no name.
        let is_chd = archive == Some(ArchiveFormat::Chd);
        let container = cached
            .entries
            .iter()
            .find(|e| is_chd && e.name.is_empty())
            .and_then(|e| e.hashed.as_ref())
            .map(|h| h.hashes);
        for e in &cached.entries {
            if is_chd && e.name.is_empty() {
                continue;
            }
            let source = match archive {
                Some(format) => Source::Archived {
                    archive: path.to_path_buf(),
                    format,
                    entry: e.name.clone(),
                },
                None => Source::Loose {
                    path: path.to_path_buf(),
                },
            };
            match &e.hashed {
                Some(h) if self.is_candidate(&name(e), e.size, stored_crc(e)) => {
                    self.from_cache += 1;
                    self.files.push(ScannedFile {
                        source,
                        hashes: h.hashes,
                        headerless: h.headerless.clone(),
                        container,
                    });
                }
                _ => self.unread.push(UnreadFile {
                    source,
                    size: e.size,
                    crc32: if archive.is_some() { e.crc32 } else { None },
                }),
            }
        }
        true
    }

    fn read(&mut self, path: &Path, archive: Option<ArchiveFormat>, size: u64) {
        if let Some(format) = archive {
            return match format {
                ArchiveFormat::Zip => archive::scan_zip(self, path),
                ArchiveFormat::SevenZip => archive::scan_7z(self, path),
                ArchiveFormat::Rar => rar::scan_rar(self, path),
                ArchiveFormat::Chd => chd::scan_chd(self, path),
            };
        }
        let source = || Source::Loose {
            path: path.to_path_buf(),
        };
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        // A CSO or ZSO file is judged by the size of the image it holds,
        // from its header.
        let judged = if ciso::is_ciso_name(name) {
            ciso_image_size(path).unwrap_or(size)
        } else {
            size
        };
        if !self.candidate.is_none_or(|c| c(judged, None)) && !ecm::is_ecm_name(name) {
            return self.skip(UnreadFile {
                source: source(),
                size,
                crc32: None,
            });
        }
        let result = File::open(path).and_then(|f| hash::hash_reader(&mut BufReader::new(f), size));
        match result {
            Ok(h) => self.found(source(), h),
            Err(e) => self.problem(path, None, ProblemReason::Io(e.to_string())),
        }
    }

    /// A file that is not read, because it cannot match anything.
    fn skip(&mut self, file: UnreadFile) {
        self.entries.push(CachedEntry {
            name: entry_name(&file.source),
            size: file.size,
            crc32: file.crc32,
            hashed: None,
        });
        self.unread.push(file);
    }

    /// Whether a file named `name` (a loose file's name, or an archive
    /// entry) is worth reading. ECM, CSO and ZSO files always are, since
    /// their size says nothing about the size of the image they hold. (A
    /// loose CSO or ZSO file is then judged by its header, see
    /// [`Collected::read`].)
    fn is_candidate(&self, name: &str, size: u64, crc32: Option<u32>) -> bool {
        ecm::is_ecm_name(name)
            || ciso::is_ciso_name(name)
            || self.candidate.is_none_or(|c| c(size, crc32))
    }

    fn found(&mut self, source: Source, h: hash::Hashed) {
        self.entries.push(CachedEntry {
            name: entry_name(&source),
            size: h.hashes.size,
            crc32: Some(h.hashes.crc32),
            hashed: Some(h.clone()),
        });
        self.files.push(ScannedFile {
            source,
            hashes: h.hashes,
            headerless: h.headerless,
            container: None,
        });
    }

    /// Like [`Collected::found`], for a track of a CHD whose own hashes are
    /// `container`.
    fn found_in_container(&mut self, source: Source, h: hash::Hashed, container: Hashes) {
        self.found(source, h);
        if let Some(f) = self.files.last_mut() {
            f.container = Some(container);
        }
    }

    fn problem(&mut self, path: &Path, entry: Option<String>, reason: ProblemReason) {
        self.problems.push(ScanProblem {
            path: path.to_path_buf(),
            entry,
            reason,
        });
    }
}

/// The size of the image in the CSO or ZSO file at `path`, from its
/// header. `None` if it has none.
fn ciso_image_size(path: &Path) -> Option<u64> {
    let mut head = [0u8; 24];
    File::open(path).ok()?.read_exact(&mut head).ok()?;
    ciso::image_size(&head)
}

/// The name of an archive entry, or `""` for a loose file.
fn entry_name(source: &Source) -> String {
    match source {
        Source::Loose { .. } => String::new(),
        Source::Archived { entry, .. } => entry.clone(),
    }
}
