//! Reading entries from zip and 7z archives.

use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use super::{ArchiveFormat, Collected, ProblemReason, Source, UnreadFile, hash};

pub(super) fn scan_zip(s: &mut Collected, path: &Path) {
    let bad = |e: zip::result::ZipError| match e {
        zip::result::ZipError::Io(e) => io_reason(e, ArchiveFormat::Zip),
        e => ProblemReason::BadArchive {
            format: ArchiveFormat::Zip,
            message: e.to_string(),
        },
    };
    let file = match File::open(path) {
        Ok(f) => f,
        Err(e) => return s.problem(path, None, ProblemReason::Io(e.to_string())),
    };
    let mut zip = match zip::ZipArchive::new(BufReader::new(file)) {
        Ok(z) => z,
        Err(e) => return s.problem(path, None, bad(e)),
    };
    for i in 0..zip.len() {
        let index_name = zip
            .name_for_index(i)
            .and_then(Result::ok)
            .map(|n| n.into_owned());
        let mut entry = match zip.by_index(i) {
            Ok(entry) => entry,
            Err(e) => {
                let name = index_name;
                let reason = if e.to_string().to_ascii_lowercase().contains("password") {
                    ProblemReason::Encrypted
                } else {
                    bad(e)
                };
                s.problem(path, name, reason);
                continue;
            }
        };
        if entry.is_dir() {
            continue;
        }
        // Names that are not valid in the zip's text encoding are shown lossily.
        let name = match entry.name() {
            Ok(n) => n.into_owned(),
            Err(_) => String::from_utf8_lossy(entry.name_raw()).into_owned(),
        };
        if entry.encrypted() {
            s.problem(path, Some(name), ProblemReason::Encrypted);
            continue;
        }
        let size = entry.size();
        let source = Source::Archived {
            archive: path.to_path_buf(),
            format: ArchiveFormat::Zip,
            entry: name.clone(),
        };
        // The size and CRC32 come from the zip's directory, so nothing is
        // decompressed for entries that cannot match.
        let crc32 = entry.crc32();
        if !s.is_candidate(&name, size, Some(crc32)) {
            s.skip(UnreadFile {
                source,
                size,
                crc32: Some(crc32),
            });
            continue;
        }
        match hash::hash_reader(&mut entry, size) {
            Ok(h) => s.found(source, h),
            // A wrong CRC or broken compressed data shows up as a read error.
            Err(e) => s.problem(
                path,
                Some(name),
                ProblemReason::BadArchive {
                    format: ArchiveFormat::Zip,
                    message: e.to_string(),
                },
            ),
        }
    }
}

pub(super) fn scan_7z(s: &mut Collected, path: &Path) {
    use sevenz_rust2::{ArchiveReader, Error, Password};

    let reason = |e: Error| match e {
        Error::PasswordRequired | Error::MaybeBadPassword(_) => ProblemReason::Encrypted,
        Error::Io(e, _) | Error::FileOpen(e, _) => io_reason(e, ArchiveFormat::SevenZip),
        e => ProblemReason::BadArchive {
            format: ArchiveFormat::SevenZip,
            message: e.to_string(),
        },
    };
    let mut reader = match ArchiveReader::open(path, Password::empty()) {
        Ok(r) => r,
        Err(e) => return s.problem(path, None, reason(e)),
    };
    let stored = |e: &sevenz_rust2::ArchiveEntry| (e.size, e.has_crc.then_some(e.crc as u32));
    let files = || reader.archive().files.iter().filter(|e| !e.is_directory());
    // Decide from the archive's directory. If nothing in it can match,
    // nothing is decompressed. Otherwise the archive is decompressed (entries
    // in a solid block depend on each other), but only candidates are hashed.
    if !files().any(|e| {
        let (size, crc) = stored(e);
        s.is_candidate(e.name(), size, crc)
    }) {
        let unread: Vec<UnreadFile> = files()
            .map(|e| {
                let (size, crc32) = stored(e);
                UnreadFile {
                    source: Source::Archived {
                        archive: path.to_path_buf(),
                        format: ArchiveFormat::SevenZip,
                        entry: e.name().to_string(),
                    },
                    size,
                    crc32,
                }
            })
            .collect();
        for u in unread {
            s.skip(u);
        }
        return;
    }
    let mut current: Option<String> = None;
    let result = reader.for_each_entries(|entry, data| {
        if entry.is_directory() {
            return Ok(true);
        }
        let name = entry.name().to_string();
        let source = Source::Archived {
            archive: path.to_path_buf(),
            format: ArchiveFormat::SevenZip,
            entry: name.clone(),
        };
        let (size, crc32) = stored(entry);
        current = Some(name.clone());
        if !s.is_candidate(&name, size, crc32) {
            // The reader still decompresses and checks the data.
            s.skip(UnreadFile {
                source,
                size,
                crc32,
            });
            return Ok(true);
        }
        let h = hash::hash_reader(data, entry.size())?;
        s.found(source, h);
        current = None;
        Ok(true)
    });
    if let Err(e) = result {
        s.problem(path, current, reason(e));
    }
}

/// A read error inside an archive. Running out of data means the archive is
/// truncated or not really an archive, not that the disk failed.
fn io_reason(e: std::io::Error, format: ArchiveFormat) -> ProblemReason {
    if e.kind() == std::io::ErrorKind::UnexpectedEof {
        ProblemReason::BadArchive {
            format,
            message: "the file ends too early".to_string(),
        }
    } else {
        ProblemReason::Io(e.to_string())
    }
}

/// Read the named entries of an archive into memory, for copying. Entries
/// that are not in the archive are left out of the result. ROMs for the
/// supported systems are small, so holding them in memory is fine.
pub(crate) fn read_entries(
    path: &Path,
    format: ArchiveFormat,
    wanted: &std::collections::BTreeSet<&str>,
) -> Result<std::collections::BTreeMap<String, Vec<u8>>, ProblemReason> {
    match format {
        ArchiveFormat::Zip => read_zip_entries(path, wanted),
        ArchiveFormat::SevenZip => read_7z_entries(path, wanted),
        ArchiveFormat::Chd => Err(not_unpacked()),
    }
}

fn read_zip_entries(
    path: &Path,
    wanted: &std::collections::BTreeSet<&str>,
) -> Result<std::collections::BTreeMap<String, Vec<u8>>, ProblemReason> {
    use std::io::Read;

    let bad = |e: zip::result::ZipError| match e {
        zip::result::ZipError::Io(e) => io_reason(e, ArchiveFormat::Zip),
        e => ProblemReason::BadArchive {
            format: ArchiveFormat::Zip,
            message: e.to_string(),
        },
    };
    let file = File::open(path).map_err(|e| ProblemReason::Io(e.to_string()))?;
    let mut zip = zip::ZipArchive::new(BufReader::new(file)).map_err(bad)?;
    let mut out = std::collections::BTreeMap::new();
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(bad)?;
        // Same naming as when scanning, so the names line up.
        let name = match entry.name() {
            Ok(n) => n.into_owned(),
            Err(_) => String::from_utf8_lossy(entry.name_raw()).into_owned(),
        };
        if entry.is_dir() || !wanted.contains(name.as_str()) || out.contains_key(&name) {
            continue;
        }
        let mut data = Vec::with_capacity(usize::try_from(entry.size()).unwrap_or(0));
        entry
            .read_to_end(&mut data)
            .map_err(|e| ProblemReason::BadArchive {
                format: ArchiveFormat::Zip,
                message: e.to_string(),
            })?;
        out.insert(name, data);
    }
    Ok(out)
}

fn read_7z_entries(
    path: &Path,
    wanted: &std::collections::BTreeSet<&str>,
) -> Result<std::collections::BTreeMap<String, Vec<u8>>, ProblemReason> {
    use sevenz_rust2::{ArchiveReader, Error, Password};

    let reason = |e: Error| match e {
        Error::PasswordRequired | Error::MaybeBadPassword(_) => ProblemReason::Encrypted,
        Error::Io(e, _) | Error::FileOpen(e, _) => io_reason(e, ArchiveFormat::SevenZip),
        e => ProblemReason::BadArchive {
            format: ArchiveFormat::SevenZip,
            message: e.to_string(),
        },
    };
    let mut reader = ArchiveReader::open(path, Password::empty()).map_err(reason)?;
    let mut out = std::collections::BTreeMap::new();
    reader
        .for_each_entries(|entry, data| {
            let name = entry.name();
            if !entry.is_directory() && wanted.contains(name) && !out.contains_key(name) {
                let mut buf = Vec::with_capacity(usize::try_from(entry.size()).unwrap_or(0));
                data.read_to_end(&mut buf)?;
                out.insert(name.to_string(), buf);
            }
            // Always go on: the reader then checks each entry's CRC32.
            Ok(true)
        })
        .map_err(reason)?;
    Ok(out)
}

/// Stream the named entries of an archive to `each`, one at a time, so
/// large entries are never held in memory. Entries that are not in the
/// archive are never passed. `each` may read as much of the data as it
/// wants.
pub(crate) fn extract_entries(
    path: &Path,
    format: ArchiveFormat,
    wanted: &std::collections::BTreeSet<&str>,
    mut each: impl FnMut(&str, &mut dyn std::io::Read),
) -> Result<(), ProblemReason> {
    match format {
        ArchiveFormat::Zip => {
            let bad = |e: zip::result::ZipError| match e {
                zip::result::ZipError::Io(e) => io_reason(e, ArchiveFormat::Zip),
                e => ProblemReason::BadArchive {
                    format: ArchiveFormat::Zip,
                    message: e.to_string(),
                },
            };
            let file = File::open(path).map_err(|e| ProblemReason::Io(e.to_string()))?;
            let mut zip = zip::ZipArchive::new(BufReader::new(file)).map_err(bad)?;
            let mut done = std::collections::BTreeSet::new();
            for i in 0..zip.len() {
                let mut entry = zip.by_index(i).map_err(bad)?;
                // Same naming as when scanning, so the names line up.
                let name = match entry.name() {
                    Ok(n) => n.into_owned(),
                    Err(_) => String::from_utf8_lossy(entry.name_raw()).into_owned(),
                };
                if entry.is_dir() || !wanted.contains(name.as_str()) || !done.insert(name.clone()) {
                    continue;
                }
                each(&name, &mut entry);
            }
            Ok(())
        }
        ArchiveFormat::SevenZip => {
            use sevenz_rust2::{ArchiveReader, Error, Password};

            let reason = |e: Error| match e {
                Error::PasswordRequired | Error::MaybeBadPassword(_) => ProblemReason::Encrypted,
                Error::Io(e, _) | Error::FileOpen(e, _) => io_reason(e, ArchiveFormat::SevenZip),
                e => ProblemReason::BadArchive {
                    format: ArchiveFormat::SevenZip,
                    message: e.to_string(),
                },
            };
            let mut reader = ArchiveReader::open(path, Password::empty()).map_err(reason)?;
            let mut done = std::collections::BTreeSet::new();
            reader
                .for_each_entries(|entry, data| {
                    let name = entry.name();
                    if !entry.is_directory()
                        && wanted.contains(name)
                        && done.insert(name.to_string())
                    {
                        each(name, data);
                    }
                    Ok(true)
                })
                .map_err(reason)
        }
        ArchiveFormat::Chd => Err(not_unpacked()),
    }
}

/// CHD files are always copied whole, never unpacked.
fn not_unpacked() -> ProblemReason {
    ProblemReason::BadArchive {
        format: ArchiveFormat::Chd,
        message: "CHD files are copied whole, not unpacked".to_string(),
    }
}
