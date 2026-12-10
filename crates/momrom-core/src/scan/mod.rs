//! Walking the input folder and hashing every file.
//!
//! - Loose files, zip and 7z archives. Folders are walked recursively, in a
//!   stable order. Archives inside archives are not opened.
//! - CRC32 and SHA1 are computed in a single read.
//! - Known copier headers (SNES 512 bytes, NES iNES 16 bytes) are detected,
//!   and the file is hashed both with and without the header, so matching can
//!   use either. The file itself is never changed.
//! - Files that look like interleaved Mega Drive `.smd` are flagged so the
//!   user gets a hint (issue #2).
//!
//! Nothing is printed. Progress is reported through a callback, and the
//! result is returned as data.

mod archive;
mod hash;
#[cfg(test)]
mod tests;

use std::fmt;
use std::fs::{self, File};
use std::io::{self, BufReader};
use std::path::{Path, PathBuf};

pub use hash::{Hashes, HeaderKind};

/// One file found in the input, loose or inside an archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScannedFile {
    pub source: Source,
    /// Hashes of the whole file.
    pub hashes: Hashes,
    /// Hashes without a detected copier header, if the file seems to have one.
    pub headerless: Option<Headerless>,
    /// The file looks like an interleaved Mega Drive `.smd`, which momrom
    /// does not support yet (issue #2).
    pub looks_like_smd: bool,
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

    /// The file name, e.g. `Super Metroid (USA).sfc`, also inside an archive.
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
}

impl ArchiveFormat {
    fn from_path(path: &Path) -> Option<ArchiveFormat> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "zip" => Some(ArchiveFormat::Zip),
            "7z" => Some(ArchiveFormat::SevenZip),
            _ => None,
        }
    }
}

impl fmt::Display for ArchiveFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ArchiveFormat::Zip => "zip",
            ArchiveFormat::SevenZip => "7z",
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
}

/// Reported to the callback while scanning.
#[derive(Debug, Clone, Copy)]
pub enum ScanEvent<'a> {
    /// A file was hashed.
    File(&'a ScannedFile),
    /// Something could not be read. It is skipped.
    Problem(&'a ScanProblem),
}

/// Everything found by [`scan`], in the order it was found.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ScanReport {
    pub files: Vec<ScannedFile>,
    pub problems: Vec<ScanProblem>,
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
fn is_os_clutter(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    // `._name`: macOS metadata on drives that are not formatted for macOS.
    matches!(lower.as_str(), ".ds_store" | "thumbs.db" | "desktop.ini") || name.starts_with("._")
}

/// Scan a folder (recursively), a single file or a single archive.
///
/// `on_event` is called for every hashed file and every problem, as they
/// happen, so a front end can show progress. Files that cannot be read are
/// reported as problems and skipped. Only a missing or unreadable `root` is
/// an error. Input files are opened read-only and never changed.
pub fn scan(root: &Path, mut on_event: impl FnMut(ScanEvent<'_>)) -> Result<ScanReport, ScanError> {
    let meta = fs::metadata(root).map_err(|source| ScanError::Io {
        path: root.to_path_buf(),
        source,
    })?;
    let mut scanner = Scanner {
        report: ScanReport::default(),
        on_event: &mut on_event,
    };
    if meta.is_dir() {
        // An unreadable root folder is an error, not a problem.
        fs::read_dir(root).map_err(|source| ScanError::Io {
            path: root.to_path_buf(),
            source,
        })?;
        scanner.walk(root);
    } else {
        scanner.file(root, meta.len());
    }
    Ok(scanner.report)
}

struct Scanner<'a> {
    report: ScanReport,
    on_event: &'a mut dyn FnMut(ScanEvent<'_>),
}

impl Scanner<'_> {
    fn walk(&mut self, dir: &Path) {
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(e) => return self.problem(dir, None, ProblemReason::Io(e.to_string())),
        };
        let mut paths = Vec::new();
        for entry in entries {
            match entry {
                Ok(entry) => paths.push(entry.path()),
                Err(e) => self.problem(dir, None, ProblemReason::Io(e.to_string())),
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
                Ok(meta) if meta.is_dir() => self.walk(&path),
                Ok(meta) => self.file(&path, meta.len()),
                Err(e) => self.problem(&path, None, ProblemReason::Io(e.to_string())),
            }
        }
    }

    fn file(&mut self, path: &Path, size: u64) {
        if let Some(format) = ArchiveFormat::from_path(path) {
            return match format {
                ArchiveFormat::Zip => archive::scan_zip(self, path),
                ArchiveFormat::SevenZip => archive::scan_7z(self, path),
            };
        }
        let result = File::open(path).and_then(|f| hash::hash_reader(&mut BufReader::new(f), size));
        match result {
            Ok(h) => self.found(
                Source::Loose {
                    path: path.to_path_buf(),
                },
                h,
            ),
            Err(e) => self.problem(path, None, ProblemReason::Io(e.to_string())),
        }
    }

    fn found(&mut self, source: Source, h: hash::Hashed) {
        self.report.files.push(ScannedFile {
            source,
            hashes: h.hashes,
            headerless: h.headerless,
            looks_like_smd: h.looks_like_smd,
        });
        let file = self.report.files.last().expect("just pushed");
        (self.on_event)(ScanEvent::File(file));
    }

    fn problem(&mut self, path: &Path, entry: Option<String>, reason: ProblemReason) {
        self.report.problems.push(ScanProblem {
            path: path.to_path_buf(),
            entry,
            reason,
        });
        let problem = self.report.problems.last().expect("just pushed");
        (self.on_event)(ScanEvent::Problem(problem));
    }
}
