//! Reading entries from zip and 7z archives.

use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use super::{ArchiveFormat, ProblemReason, Scanner, Source, hash};

pub(super) fn scan_zip(s: &mut Scanner<'_>, path: &Path) {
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
        match hash::hash_reader(&mut entry, size) {
            Ok(h) => s.found(
                Source::Archived {
                    archive: path.to_path_buf(),
                    format: ArchiveFormat::Zip,
                    entry: name,
                },
                h,
            ),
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

pub(super) fn scan_7z(s: &mut Scanner<'_>, path: &Path) {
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
    let mut current: Option<String> = None;
    let result = reader.for_each_entries(|entry, data| {
        if entry.is_directory() {
            return Ok(true);
        }
        let name = entry.name().to_string();
        current = Some(name.clone());
        let h = hash::hash_reader(data, entry.size())?;
        s.found(
            Source::Archived {
                archive: path.to_path_buf(),
                format: ArchiveFormat::SevenZip,
                entry: name,
            },
            h,
        );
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
