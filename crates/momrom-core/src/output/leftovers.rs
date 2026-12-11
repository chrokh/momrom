//! Input files whose content is not in the output, copied to
//! [`LEFTOVERS_FOLDER`] so that nothing from the input is left behind.
//!
//! Only `clean` does this, so that the input can be deleted afterwards.
//!
//! - Every loose file and archive entry whose content is not in the
//!   collection goes here: files that were not recognized, could not be
//!   read, or were filtered out. Duplicates don't, because their content is
//!   already in the output.
//! - Each file keeps its path relative to the input folder.
//! - Archives are unpacked, and only the entries that are not in the output
//!   are copied, into a folder named after the archive (`games/mix.zip`
//!   becomes `leftovers/games/mix/`). If that name is taken by something in
//!   the input, or by another archive with the same name, the archive's
//!   full name is used instead (`leftovers/games/mix.zip/`).
//! - An archive that could not be read completely (damaged or password
//!   protected) is copied whole, as it is.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use super::{CopyError, LEFTOVERS_FOLDER, Plan, SkipReason, safe_name};
use crate::matching::{FileId, MatchReport};
use crate::scan::{self, ArchiveFormat, ScanReport, Source};

/// Where a copy to [`LEFTOVERS_FOLDER`] comes from.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kept {
    /// A file on disk copied as it is: a loose file, or an archive that
    /// could not be read completely.
    File(PathBuf),
    /// One entry of an archive, unpacked.
    Entry {
        archive: PathBuf,
        format: ArchiveFormat,
        entry: String,
    },
}

/// One file to copy to [`LEFTOVERS_FOLDER`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftoverCopy {
    pub from: Kept,
    /// Where it goes, relative to the output folder.
    pub dest: PathBuf,
    /// The size as it was found, for progress and totals.
    pub size: u64,
}

/// A file that should go to [`LEFTOVERS_FOLDER`] but cannot be given a place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedLeftover {
    pub from: Kept,
    pub reason: SkipReason,
}

/// A copy to [`LEFTOVERS_FOLDER`] that failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftoverFailure {
    pub copy: LeftoverCopy,
    pub error: CopyError,
}

/// Add to `plan` the input files that go to [`LEFTOVERS_FOLDER`]: see the
/// module docs. `plan` must already hold the ROM copies, and `input` is the
/// folder that was scanned.
pub fn plan_leftovers(plan: &mut Plan, input: &Path, scan: &ScanReport, matched: &MatchReport) {
    // Files that stay out: every copied file, and every duplicate of a ROM
    // whose chosen file is copied, since their content is in the output.
    let mut in_output: HashSet<FileId> = plan.copies.iter().map(|c| c.file).collect();
    for g in matched.all() {
        for r in &g.roms {
            if in_output.contains(&r.chosen.file) {
                in_output.extend(r.duplicates.iter().map(|d| d.file));
            }
        }
    }

    // Archives that could not be read completely are copied whole.
    let mut whole: BTreeSet<&Path> = BTreeSet::new();
    let mut loose_problems: BTreeSet<&Path> = BTreeSet::new();
    for p in &scan.problems {
        if p.entry.is_some() || ArchiveFormat::from_path(&p.path).is_some() {
            whole.insert(&p.path);
        } else {
            loose_problems.insert(&p.path);
        }
    }

    // CHD files are never unpacked: one that is copied is in the output
    // whole, and one that is not goes to leftovers whole.
    let copied_whole: BTreeSet<&Path> = plan
        .copies
        .iter()
        .filter(|c| ArchiveFormat::from_path(c.source.path()) == Some(ArchiveFormat::Chd))
        .map(|c| c.source.path())
        .collect();

    let mut wanted: BTreeMap<Kept, u64> = BTreeMap::new();
    let left = scan
        .files
        .iter()
        .enumerate()
        .filter(|(i, _)| !in_output.contains(&FileId(*i)))
        .map(|(_, f)| (&f.source, f.hashes.size))
        .chain(scan.unread.iter().map(|u| (&u.source, u.size)));
    for (source, size) in left {
        match source {
            Source::Loose { path } => {
                wanted.insert(Kept::File(path.clone()), size);
            }
            Source::Archived { archive, .. } if whole.contains(archive.as_path()) => {}
            Source::Archived {
                archive,
                format: ArchiveFormat::Chd,
                ..
            } => {
                if !copied_whole.contains(archive.as_path()) {
                    let size = fs::metadata(archive).map(|m| m.len()).unwrap_or(0);
                    wanted.insert(Kept::File(archive.clone()), size);
                }
            }
            Source::Archived {
                archive,
                format,
                entry,
            } => {
                wanted.insert(
                    Kept::Entry {
                        archive: archive.clone(),
                        format: *format,
                        entry: entry.clone(),
                    },
                    size,
                );
            }
        }
    }
    for path in whole.into_iter().chain(loose_problems) {
        let size = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        wanted.insert(Kept::File(path.to_path_buf()), size);
    }
    // Files that follow a disc are in the output already.
    for f in &plan.followers {
        wanted.remove(&f.from);
    }

    // Archives that are unpacked, by folder and lower-case name without the
    // extension, to find two archives that would share a folder.
    let mut stems: HashMap<(PathBuf, String), usize> = HashMap::new();
    let unpacked: BTreeSet<PathBuf> = wanted
        .keys()
        .filter_map(|k| match k {
            Kept::Entry { archive, .. } => Some(archive.clone()),
            Kept::File(_) => None,
        })
        .collect();
    for archive in &unpacked {
        if let Some(stem) = archive.file_stem() {
            let key = (
                archive.parent().unwrap_or(Path::new("")).to_path_buf(),
                stem.to_string_lossy().to_lowercase(),
            );
            *stems.entry(key).or_default() += 1;
        }
    }
    let mut folders: HashMap<PathBuf, PathBuf> = HashMap::new();
    for archive in unpacked {
        let parent = archive.parent().unwrap_or(Path::new("")).to_path_buf();
        let stem = archive
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned());
        let name = match stem {
            Some(stem)
                if !stem.is_empty()
                    && stems[&(parent.clone(), stem.to_lowercase())] == 1
                    && fs::symlink_metadata(parent.join(&stem)).is_err() =>
            {
                stem
            }
            _ => archive
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
        };
        let folder = relative(input, &parent).join(name);
        folders.insert(archive, folder);
    }

    let mut taken: HashSet<String> = HashSet::new();
    let root = Path::new(LEFTOVERS_FOLDER);
    for (from, size) in wanted {
        let dest = match &from {
            Kept::File(path) => Some(root.join(relative(input, path))),
            Kept::Entry { archive, entry, .. } => {
                entry_path(entry).map(|e| root.join(&folders[archive]).join(e))
            }
        };
        let Some(dest) = dest else {
            plan.leftovers_skipped.push(SkippedLeftover {
                from,
                reason: SkipReason::UnsafeName,
            });
            continue;
        };
        if !taken.insert(dest.to_string_lossy().to_lowercase()) {
            plan.leftovers_skipped.push(SkippedLeftover {
                from,
                reason: SkipReason::NameTaken(dest),
            });
            continue;
        }
        plan.leftovers.push(LeftoverCopy { from, dest, size });
    }
}

/// `path` relative to `input`, or just its file name if it is not inside.
fn relative(input: &Path, path: &Path) -> PathBuf {
    match path.strip_prefix(input) {
        Ok(rel) => rel.to_path_buf(),
        Err(_) => path.file_name().map(PathBuf::from).unwrap_or_default(),
    }
}

/// An entry name from an archive as a relative path, if every part of it is
/// a plain file name. `\` counts as a separator too, as some tools write it.
fn entry_path(entry: &str) -> Option<PathBuf> {
    let mut path = PathBuf::new();
    for part in entry.split(['/', '\\']) {
        if part.is_empty() || part == "." {
            continue;
        }
        path.push(safe_name(part)?);
    }
    (!path.as_os_str().is_empty()).then_some(path)
}

/// Copy `list` (the plan's leftovers or followers) into `output`, which
/// [`super::write`] has already checked. Archives are opened once each.
/// Calls `progress` after each file.
pub(super) fn write_leftovers(
    list: &[LeftoverCopy],
    output: &Path,
    mut progress: impl FnMut(&LeftoverCopy),
) -> (usize, u64, Vec<LeftoverFailure>) {
    let mut copied = 0;
    let mut bytes = 0;
    let mut failed = Vec::new();
    let mut done = |copy: &LeftoverCopy, result: Result<u64, CopyError>| {
        match result {
            Ok(n) => {
                copied += 1;
                bytes += n;
            }
            Err(error) => failed.push(LeftoverFailure {
                copy: copy.clone(),
                error,
            }),
        }
        progress(copy);
    };

    // Once the disk is full, nothing more is written.
    let mut full = false;
    let mut by_archive: BTreeMap<(&Path, ArchiveFormat), Vec<&LeftoverCopy>> = BTreeMap::new();
    for copy in list {
        match &copy.from {
            Kept::File(path) => {
                let result = if full {
                    Err(CopyError::DiskFull)
                } else {
                    open_file(path)
                        .and_then(|mut f| write_stream(&mut f, &output.join(&copy.dest), copy.size))
                };
                full |= matches!(result, Err(CopyError::DiskFull));
                done(copy, result);
            }
            Kept::Entry {
                archive, format, ..
            } => by_archive
                .entry((archive.as_path(), *format))
                .or_default()
                .push(copy),
        }
    }
    for ((archive, format), copies) in by_archive {
        let entry_of = |c: &LeftoverCopy| match &c.from {
            Kept::Entry { entry, .. } => entry.clone(),
            Kept::File(_) => String::new(),
        };
        let by_entry: BTreeMap<String, &LeftoverCopy> =
            copies.iter().map(|c| (entry_of(c), *c)).collect();
        let wanted: BTreeSet<&str> = by_entry.keys().map(String::as_str).collect();
        let mut results: BTreeMap<String, Result<u64, CopyError>> = BTreeMap::new();
        let read = if full {
            for name in &wanted {
                results.insert(name.to_string(), Err(CopyError::DiskFull));
            }
            Ok(())
        } else {
            scan::extract_archive_entries(archive, format, &wanted, |name, data| {
                let copy = by_entry[name];
                let result = if full {
                    Err(CopyError::DiskFull)
                } else {
                    write_stream(data, &output.join(&copy.dest), copy.size)
                };
                full |= matches!(result, Err(CopyError::DiskFull));
                results.insert(name.to_string(), result);
            })
        };
        for copy in copies {
            let result = match results.remove(&entry_of(copy)) {
                Some(r) => r,
                None => Err(match &read {
                    Err(e) => CopyError::Read(e.clone()),
                    Ok(()) => CopyError::Changed,
                }),
            };
            done(copy, result);
        }
    }
    (copied, bytes, failed)
}

/// Open a file on disk for copying, if it is a regular file. Pipes, devices
/// and sockets are never opened, since reading one can block forever or
/// never end.
pub(super) fn open_file(path: &Path) -> Result<File, CopyError> {
    let read_err = |e: io::Error| CopyError::Read(scan::ProblemReason::Io(e.to_string()));
    if !fs::metadata(path).map_err(read_err)?.is_file() {
        return Err(CopyError::NotAFile);
    }
    let file = File::open(path).map_err(read_err)?;
    // Checked again on the open file, in case it was swapped in between.
    if !file.metadata().map_err(read_err)?.is_file() {
        return Err(CopyError::NotAFile);
    }
    Ok(file)
}

/// Write `data` to `dest` as a new file, at most `size` bytes: data beyond
/// that (an archive that lies about an entry's size, or a file that grew)
/// is an error, so a small archive can never fill the disk. A copy that
/// fails part-way is removed again; nothing else is ever deleted.
fn write_stream(data: &mut dyn Read, dest: &Path, size: u64) -> Result<u64, CopyError> {
    let mut file = super::create_new(dest)?;
    let result = io::copy(&mut data.take(size.saturating_add(1)), &mut file)
        .map_err(CopyError::write)
        .and_then(|n| {
            if n > size {
                Err(CopyError::TooLarge)
            } else {
                file.sync_all().map(|()| n).map_err(CopyError::write)
            }
        });
    if result.is_err() {
        drop(file);
        // Only the file just created here is removed, never anything else.
        let _ = fs::remove_file(dest);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_stop_at_the_expected_size() {
        let dir =
            std::env::temp_dir().join(format!("momrom-leftovers-size-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let dest = dir.join("a.bin");
        let mut data: &[u8] = b"0123456789";
        assert_eq!(write_stream(&mut data, &dest, 10).unwrap(), 10);
        let mut data: &[u8] = b"0123456789";
        let other = dir.join("b.bin");
        assert_eq!(write_stream(&mut data, &other, 4), Err(CopyError::TooLarge));
        // A copy that fails is removed again.
        assert!(!other.exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn pipes_are_never_opened() {
        let dir =
            std::env::temp_dir().join(format!("momrom-leftovers-fifo-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let fifo = dir.join("pipe");
        let made = std::process::Command::new("mkfifo").arg(&fifo).status();
        if made.is_ok_and(|s| s.success()) {
            // Opening a pipe for reading would block forever.
            assert_eq!(open_file(&fifo).unwrap_err(), CopyError::NotAFile);
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn archive_entry_paths_must_be_plain() {
        assert_eq!(entry_path("a/b.txt"), Some(Path::new("a").join("b.txt")));
        assert_eq!(entry_path("a\\b.txt"), Some(Path::new("a").join("b.txt")));
        assert_eq!(entry_path("../evil.txt"), None);
        assert_eq!(entry_path("docs/CON.txt"), None);
        assert_eq!(entry_path("nul"), None);
        assert_eq!(entry_path("com1.log"), None);
        assert!(entry_path("console.txt").is_some());
        assert!(entry_path("COM10").is_some());
    }
}
