//! Running the same command again into a folder momrom already wrote to.
//!
//! A run that was interrupted (a full disk, a closed laptop) can be
//! continued by running it again, and a finished run can be run again after
//! files were added to the input. This is never a sync: nothing in the
//! output is replaced or deleted. Before anything is written, the plan is
//! compared with what the output folder holds ([`check_output`]):
//!
//! - every planned file is either missing, or already there with exactly
//!   the planned content (size, CRC32 and SHA1 for copies, the bytes for
//!   files momrom writes itself, the source's content for leftovers);
//! - nothing else is in the folder, apart from OS clutter and momrom's own
//!   two reports, which are the one thing momrom replaces.
//!
//! If anything does not fit, the run stops before it writes anything, and
//! lists what does not fit. Files that are already there count as copied,
//! so the reports describe the whole plan, however many times the run was
//! interrupted: running the same command again gives the same result.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;

use sha1::Digest as _;

use super::{
    FILES_REPORT, FolderError, GAMES_REPORT, GeneratedFile, Kept, LeftoverCopy, Plan, PlannedCopy,
};
use crate::scan::{self, ArchiveFormat};

/// What the output folder already holds of a plan, from an earlier run.
/// Made by [`check_output`]; the default holds nothing, for a folder that
/// is empty or does not exist.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Existing {
    /// Planned files that are already there, relative to the output folder.
    done: BTreeSet<PathBuf>,
    bytes: u64,
}

impl Existing {
    /// Number of planned files that are already in the output.
    pub fn files(&self) -> usize {
        self.done.len()
    }

    /// Their total size.
    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    /// Whether the planned file at `dest` (relative to the output folder) is
    /// already there.
    pub fn contains(&self, dest: &Path) -> bool {
        self.done.contains(dest)
    }
}

/// Why a file in the output folder does not fit the plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Misfit {
    /// The plan has no file here: it is from another run, or not from
    /// momrom at all.
    NotInPlan,
    /// The plan has a file here, but with other content, e.g. a copy cut
    /// short when the computer lost power.
    Differs,
    /// Not a regular file (a folder, link, pipe, ...) where the plan has
    /// a file, or something that is not a regular file or a folder.
    NotAFile,
}

impl Misfit {
    /// A short fixed string, for the terminal.
    pub fn kind(&self) -> &'static str {
        match self {
            Misfit::NotInPlan => "not part of this run",
            Misfit::Differs => "differs from the file this run would write",
            Misfit::NotAFile => "not a regular file",
        }
    }
}

/// A file in the output folder that does not fit the plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MisfitFile {
    /// Relative to the output folder.
    pub path: PathBuf,
    pub misfit: Misfit,
}

/// The temporary name a report is written under before it replaces the
/// report itself. Left behind only if a run stops while writing reports.
pub(super) fn partial_name(report: &str) -> String {
    format!("{report}.part")
}

/// Whether `rel` is one of momrom's reports (or its temporary name), which
/// a run replaces.
fn is_report(rel: &Path) -> bool {
    let mut parts = rel.components();
    let (Some(only), None) = (parts.next(), parts.next()) else {
        return false;
    };
    let name = only.as_os_str();
    [GAMES_REPORT, FILES_REPORT]
        .iter()
        .any(|r| name == *r || name == partial_name(r).as_str())
}

/// What the plan puts at a path.
enum Planned<'a> {
    Copy(&'a PlannedCopy),
    Generated(&'a GeneratedFile),
    Leftover(&'a LeftoverCopy),
}

impl Planned<'_> {
    fn size(&self) -> u64 {
        match self {
            Planned::Copy(c) => c.size,
            Planned::Generated(g) => g.content.len() as u64,
            Planned::Leftover(l) => l.size,
        }
    }
}

fn planned(plan: &Plan) -> BTreeMap<&Path, Planned<'_>> {
    let mut map = BTreeMap::new();
    for c in &plan.copies {
        // The tracks of a CHD share one destination: the CHD itself.
        map.entry(c.dest.as_path()).or_insert(Planned::Copy(c));
    }
    for g in &plan.generated {
        map.insert(g.dest.as_path(), Planned::Generated(g));
    }
    for l in plan.followers.iter().chain(&plan.leftovers) {
        map.insert(l.dest.as_path(), Planned::Leftover(l));
    }
    map
}

/// What the walk of the output folder found at a path.
enum Found {
    File(u64),
    Folder,
    Other,
}

/// Every entry under `output` except OS clutter, relative to it, in a
/// stable order. Links are not followed.
fn walk(output: &Path) -> Result<Vec<(PathBuf, Found)>, FolderError> {
    let io_err = |path: &Path| {
        let path = path.to_path_buf();
        move |source| FolderError::Io { path, source }
    };
    let mut found = Vec::new();
    let mut todo = vec![PathBuf::new()];
    while let Some(rel) = todo.pop() {
        let dir = output.join(&rel);
        let mut entries = Vec::new();
        for entry in fs::read_dir(&dir).map_err(io_err(&dir))? {
            let entry = entry.map_err(io_err(&dir))?;
            entries.push(entry.file_name());
        }
        entries.sort();
        for name in entries {
            if scan::is_os_clutter(&name.to_string_lossy()) {
                continue;
            }
            let rel = rel.join(&name);
            let path = output.join(&rel);
            let meta = fs::symlink_metadata(&path).map_err(io_err(&path))?;
            if meta.is_dir() {
                todo.push(rel.clone());
                found.push((rel, Found::Folder));
            } else if meta.is_file() {
                found.push((rel, Found::File(meta.len())));
            } else {
                found.push((rel, Found::Other));
            }
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(found)
}

/// Check that `output` fits `plan`, before anything is written, also for a
/// dry run: see the module docs. A folder that is empty or does not exist
/// fits any plan. Files that might be planned copies are read and hashed,
/// on all CPU cores; `progress` is called with the files checked so far and
/// how many there are.
///
/// Nothing is created or changed.
pub fn check_output(
    plan: &Plan,
    output: &Path,
    mut progress: impl FnMut(usize, usize),
) -> Result<Existing, FolderError> {
    match fs::metadata(output) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Existing::default()),
        Err(source) => {
            return Err(FolderError::Io {
                path: output.to_path_buf(),
                source,
            });
        }
        Ok(meta) if !meta.is_dir() => {
            return Err(FolderError::NotAFolder {
                path: output.to_path_buf(),
            });
        }
        Ok(_) => {}
    }
    let planned = planned(plan);
    let mut misfits = Vec::new();
    // Files whose size fits, still to be compared by content.
    let mut to_check: Vec<(&Path, &Planned)> = Vec::new();
    for (rel, found) in walk(output)? {
        let misfit = |misfit| MisfitFile {
            path: rel.clone(),
            misfit,
        };
        let entry = planned.get_key_value(rel.as_path());
        match found {
            // Folders on the way to planned files are fine, and empty ones
            // do no harm; one where a file belongs does.
            Found::Folder if entry.is_some() || is_report(&rel) => {
                misfits.push(misfit(Misfit::NotAFile));
            }
            Found::Folder => {}
            Found::Other => misfits.push(misfit(Misfit::NotAFile)),
            Found::File(_) if is_report(&rel) => {}
            Found::File(size) => match entry {
                None => misfits.push(misfit(Misfit::NotInPlan)),
                Some((_, p)) if p.size() != size => misfits.push(misfit(Misfit::Differs)),
                Some((path, p)) => to_check.push((path, p)),
            },
        }
    }
    // Compare contents, on all cores. Also when something already does not
    // fit, so the user gets the whole list at once.
    let total = to_check.len();
    let mut done = 0;
    let fits = in_parallel(
        &to_check,
        |(rel, p)| fits(output, rel, p),
        || {
            done += 1;
            progress(done, total);
        },
    );
    // Leftovers are compared with their source, and archive entries are
    // read archive by archive.
    let mut entries: BTreeMap<(&Path, ArchiveFormat), Vec<EntryToCheck>> = BTreeMap::new();
    let mut existing = Existing::default();
    for ((rel, p), fit) in to_check.iter().zip(fits) {
        match fit.map_err(|source| FolderError::Io {
            path: output.join(rel),
            source,
        })? {
            Fit::Yes => {
                existing.done.insert(rel.to_path_buf());
                existing.bytes += p.size();
            }
            Fit::No => misfits.push(MisfitFile {
                path: rel.to_path_buf(),
                misfit: Misfit::Differs,
            }),
            Fit::IfEntry {
                archive,
                format,
                entry,
                sha1,
            } => entries
                .entry((archive, format))
                .or_default()
                .push((rel, entry, sha1)),
        }
    }
    for ((archive, format), list) in entries {
        let wanted: BTreeSet<&str> = list.iter().map(|(_, e, _)| *e).collect();
        let mut hashes: BTreeMap<String, [u8; 20]> = BTreeMap::new();
        let size_of: BTreeMap<&str, u64> = list
            .iter()
            .map(|(rel, e, _)| (*e, planned[rel].size()))
            .collect();
        // An archive that cannot be read leaves its entries unmatched.
        let _ = scan::extract_archive_entries(archive, format, &wanted, |name, data| {
            if let Ok(sha1) = sha1_of(data, size_of[name]) {
                hashes.insert(name.to_string(), sha1);
            }
        });
        for (rel, entry, sha1) in list {
            if hashes.get(entry) == Some(&sha1) {
                existing.done.insert(rel.to_path_buf());
                existing.bytes += planned[rel].size();
            } else {
                misfits.push(MisfitFile {
                    path: rel.to_path_buf(),
                    misfit: Misfit::Differs,
                });
            }
        }
    }
    if !misfits.is_empty() {
        misfits.sort_by(|a, b| a.path.cmp(&b.path));
        return Err(FolderError::DoesNotFit {
            path: output.to_path_buf(),
            files: misfits,
        });
    }
    Ok(existing)
}

/// Check that what [`check_output`] found is still all the folder holds:
/// every file is a planned one it found, or a report. Only names are
/// compared; [`super::write`] runs it first, so it never writes into a
/// folder that was not checked.
pub(super) fn still_fits(
    plan: &Plan,
    output: &Path,
    existing: &Existing,
) -> Result<(), FolderError> {
    if !output.exists() {
        return Ok(());
    }
    let planned = planned(plan);
    let misfits: Vec<MisfitFile> = walk(output)?
        .into_iter()
        .filter_map(|(rel, found)| {
            let misfit = match found {
                Found::File(_) if existing.contains(&rel) || is_report(&rel) => return None,
                Found::File(_) => Misfit::NotInPlan,
                Found::Folder if planned.contains_key(rel.as_path()) || is_report(&rel) => {
                    Misfit::NotAFile
                }
                Found::Folder => return None,
                Found::Other => Misfit::NotAFile,
            };
            Some(MisfitFile { path: rel, misfit })
        })
        .collect();
    if misfits.is_empty() {
        Ok(())
    } else {
        Err(FolderError::DoesNotFit {
            path: output.to_path_buf(),
            files: misfits,
        })
    }
}

/// A leftover from an archive, the entry it came from, and the SHA1 of the
/// file in the output.
type EntryToCheck<'a> = (&'a Path, &'a str, [u8; 20]);

/// Whether a file in the output has the planned content.
enum Fit<'a> {
    Yes,
    No,
    /// A leftover from an archive: it fits if the entry has this SHA1.
    IfEntry {
        archive: &'a Path,
        format: ArchiveFormat,
        entry: &'a str,
        sha1: [u8; 20],
    },
}

fn fits<'a>(output: &Path, rel: &Path, planned: &Planned<'a>) -> io::Result<Fit<'a>> {
    let path = output.join(rel);
    let fit = |yes| if yes { Fit::Yes } else { Fit::No };
    match planned {
        Planned::Copy(c) => {
            let (crc32, sha1) = hashes_of(&mut File::open(&path)?)?;
            Ok(fit(crc32 == c.crc32 && sha1 == c.sha1))
        }
        Planned::Generated(g) => Ok(fit(fs::read(&path)? == g.content)),
        Planned::Leftover(l) => {
            let sha1 = sha1_of(&mut File::open(&path)?, l.size)?;
            match &l.from {
                Kept::File(source) => {
                    // A source that cannot be read cannot be compared.
                    let same = super::leftovers::open_file(source)
                        .ok()
                        .and_then(|mut f| sha1_of(&mut f, l.size).ok());
                    Ok(fit(same == Some(sha1)))
                }
                Kept::Entry {
                    archive,
                    format,
                    entry,
                } => Ok(Fit::IfEntry {
                    archive,
                    format: *format,
                    entry,
                    sha1,
                }),
            }
        }
    }
}

/// CRC32 and SHA1 of everything `data` holds.
fn hashes_of(data: &mut dyn Read) -> io::Result<(u32, [u8; 20])> {
    let mut crc = crc32fast::Hasher::new();
    let mut sha1 = sha1::Sha1::new();
    let mut buf = vec![0; 1 << 20];
    loop {
        match data.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                crc.update(&buf[..n]);
                sha1.update(&buf[..n]);
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok((crc.finalize(), sha1.finalize().into()))
}

/// SHA1 of at most `size` bytes of `data`, and an error if it holds more,
/// as a copy to leftovers/ stops there too.
fn sha1_of(data: &mut dyn Read, size: u64) -> io::Result<[u8; 20]> {
    let mut sha1 = sha1::Sha1::new();
    let mut data = data.take(size.saturating_add(1));
    let mut buf = vec![0; 1 << 20];
    let mut n = 0;
    loop {
        match data.read(&mut buf) {
            Ok(0) => break,
            Ok(k) => {
                sha1.update(&buf[..k]);
                n += k as u64;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    if n != size {
        return Err(io::Error::other("not the expected size"));
    }
    Ok(sha1.finalize().into())
}

/// `f` on every item, on all CPU cores; the results are in item order.
/// `progress` is called on this thread after each item.
fn in_parallel<T: Sync, R: Send>(
    items: &[T],
    f: impl Fn(&T) -> R + Sync,
    mut progress: impl FnMut(),
) -> Vec<R> {
    let threads = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(items.len().max(1));
    let next = AtomicUsize::new(0);
    let (tx, rx) = mpsc::channel::<(usize, R)>();
    let mut results: Vec<Option<R>> = items.iter().map(|_| None).collect();
    std::thread::scope(|s| {
        for _ in 0..threads {
            let tx = tx.clone();
            let (next, f) = (&next, &f);
            s.spawn(move || {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(item) = items.get(i) else { break };
                    if tx.send((i, f(item))).is_err() {
                        break;
                    }
                }
            });
        }
        drop(tx);
        for (i, r) in rx {
            results[i] = Some(r);
            progress();
        }
    });
    results
        .into_iter()
        .map(|r| r.expect("every item has a result"))
        .collect()
}
