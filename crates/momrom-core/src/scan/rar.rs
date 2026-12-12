//! Reading entries from RAR archives, every version from RAR 1.3 to RAR 7,
//! with the pure-Rust `rars` crate (reading only).
//!
//! `rars` decodes on the calling thread and writes each entry to a writer it
//! asks for, while hashing and copying read from a reader. So the decoding
//! runs on a thread of its own and hands the data over in chunks: one pass
//! through the archive, also when it is solid (where every entry depends on
//! the ones before it), and nothing is held in memory whole.
//!
//! An entry only counts once `rars` has checked it against the checksum the
//! archive stores (it flushes the writer then) and it had the size the
//! archive states.

use std::collections::{BTreeSet, HashSet};
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};

use rars::{
    Archive, ArchiveFamily, ArchiveMember, ArchiveReadOptions, ArchiveReader, ErrorKind,
    ExtractionDecision, ExtractionErrorAction,
};

use super::{ArchiveFormat, Collected, ProblemReason, Source, UnreadFile, hash};

/// Data is handed over in chunks of this size, a few at a time.
const CHUNK: usize = 64 * 1024;
const CHUNKS_IN_FLIGHT: usize = 16;

/// The largest dictionary a RAR 5 or RAR 7 entry may ask for. RAR 7 allows
/// up to 64 GiB, and the decoder needs that much memory, so a hostile or
/// unusual archive could exhaust it. WinRAR's own default is far smaller.
const MAX_DICTIONARY: u64 = 1 << 30;

fn options() -> ArchiveReadOptions<'static> {
    ArchiveReadOptions::new()
        .with_max_rar50_dictionary_bytes(MAX_DICTIONARY)
        // Skipping an entry of a solid archive means decoding it anyway,
        // since the entries after it need its data.
        .with_solid_skip_budget(u64::MAX)
}

fn reason(e: &rars::Error) -> ProblemReason {
    // momrom is built without RAR decryption, so an encrypted archive needs
    // a feature it lacks rather than a password.
    if let rars::Error::FeatureDisabled { feature } = e.root_cause()
        && feature.contains("encrypt")
    {
        return ProblemReason::Encrypted;
    }
    match e.kind() {
        ErrorKind::PasswordRequired | ErrorKind::BadPassword => ProblemReason::Encrypted,
        ErrorKind::Io => ProblemReason::Io(e.to_string()),
        _ => bad(e.to_string()),
    }
}

fn bad(message: impl Into<String>) -> ProblemReason {
    ProblemReason::BadArchive {
        format: ArchiveFormat::Rar,
        message: message.into(),
    }
}

fn open(path: &Path) -> Result<Archive, ProblemReason> {
    ArchiveReader::read_path_with_options(path, options()).map_err(|e| reason(&e))
}

/// The entry's name, with `/` between folders. RAR 1.x to 4.x archives made
/// on Windows use `\`. Names that are not valid text are shown lossily.
fn name_of(member: &ArchiveMember) -> String {
    let name = member
        .decoded_name(None)
        .map(|n| String::from_utf8_lossy(&n).into_owned())
        .unwrap_or_else(|_| member.meta.name_lossy());
    match member.meta.family {
        ArchiveFamily::Rar50Plus => name,
        _ => name.replace('\\', "/"),
    }
}

/// An entry as the archive's headers describe it.
struct Entry {
    name: String,
    size: u64,
    /// `None` for RAR 1.3/1.4 (a 16-bit checksum) and RAR 5 entries that
    /// store only a BLAKE2sp hash.
    crc32: Option<u32>,
    encrypted: bool,
    /// Continues from or into another volume of a multi-volume archive.
    split: bool,
}

/// The files in the archive, in archive order. Directories and links are
/// left out: links are never followed.
fn entries(archive: &Archive) -> Vec<Entry> {
    archive
        .members()
        .filter(|m| !m.meta.is_directory && !m.meta.is_redirection)
        .map(|m| Entry {
            name: name_of(&m),
            size: m.meta.unpacked_size,
            crc32: m.crc32(),
            encrypted: m.meta.is_encrypted,
            split: m.meta.is_split_before || m.meta.is_split_after,
        })
        .collect()
}

fn split_reason() -> ProblemReason {
    bad("split across the volumes of a multi-volume archive, which momrom cannot read yet")
}

enum Message {
    Start {
        name: String,
        size: u64,
    },
    Data(Vec<u8>),
    /// The entry passed its checksum.
    Verified,
    /// The entry could not be decoded.
    Failed {
        name: String,
        reason: ProblemReason,
    },
    /// The archive could not be read any further.
    Fatal(ProblemReason),
}

/// Where `rars` writes an entry: the data goes to the reading side in chunks.
struct ChunkWriter {
    tx: SyncSender<Message>,
    pending: Vec<u8>,
    verified: bool,
}

impl ChunkWriter {
    fn send(&mut self, m: Message) -> io::Result<()> {
        self.tx
            .send(m)
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "reader stopped"))
    }
}

impl Write for ChunkWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.pending.extend_from_slice(buf);
        if self.pending.len() >= CHUNK {
            let chunk = std::mem::take(&mut self.pending);
            self.send(Message::Data(chunk))?;
        }
        Ok(buf.len())
    }

    /// `rars` flushes an entry's writer once, after all its data was written
    /// and its checksum passed.
    fn flush(&mut self) -> io::Result<()> {
        if self.verified {
            return Ok(());
        }
        self.verified = true;
        if !self.pending.is_empty() {
            let chunk = std::mem::take(&mut self.pending);
            self.send(Message::Data(chunk))?;
        }
        self.send(Message::Verified)
    }
}

/// How the data of one entry ended.
enum End {
    Message(Message),
    /// The decoding thread is done.
    Closed,
}

/// The data of one entry, as it arrives. Reading it to the end gives an
/// error, not the end of the data, unless the entry passed its checksum and
/// had the size the archive states, so a damaged entry is never mistaken
/// for a whole one.
struct ChunkReader<'a> {
    rx: &'a Receiver<Message>,
    size: u64,
    chunk: Vec<u8>,
    pos: usize,
    read: u64,
    end: Option<End>,
}

impl ChunkReader<'_> {
    /// Why the entry is not whole, once it has ended; `None` if it is.
    fn problem(&self) -> Option<ProblemReason> {
        match &self.end {
            Some(End::Message(Message::Verified)) if self.read == self.size => None,
            Some(End::Message(Message::Verified)) => Some(bad(format!(
                "holds {} bytes, but the archive says {}",
                self.read, self.size
            ))),
            Some(End::Message(Message::Failed { reason, .. } | Message::Fatal(reason))) => {
                Some(reason.clone())
            }
            _ => Some(bad("the entry ended early")),
        }
    }

    /// Read what is left of the entry, so the next one can start.
    fn finish(mut self) -> (Result<(), ProblemReason>, Option<End>) {
        let mut sink = vec![0u8; CHUNK];
        while matches!(self.read(&mut sink), Ok(n) if n > 0) {}
        let result = self.problem().map_or(Ok(()), Err);
        (result, self.end)
    }
}

impl Read for ChunkReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        while self.pos == self.chunk.len() {
            if self.end.is_some() {
                return match self.problem() {
                    None => Ok(0),
                    Some(reason) => Err(io::Error::new(io::ErrorKind::InvalidData, reason)),
                };
            }
            match self.rx.recv() {
                Ok(Message::Data(chunk)) => {
                    self.chunk = chunk;
                    self.pos = 0;
                }
                Ok(other) => self.end = Some(End::Message(other)),
                Err(_) => self.end = Some(End::Closed),
            }
        }
        let n = buf.len().min(self.chunk.len() - self.pos);
        buf[..n].copy_from_slice(&self.chunk[self.pos..self.pos + n]);
        self.pos += n;
        self.read += n as u64;
        Ok(n)
    }
}

/// What [`stream`] returns: each decoded entry's outcome, in archive order,
/// and the error that stopped the archive part-way, if one did.
type Streamed<T> = (
    Vec<(String, Result<T, ProblemReason>)>,
    Option<ProblemReason>,
);

/// Decode the entries named in `wanted` in one pass and give each one's
/// size and data to `each`, which may read as much of it as it wants (the
/// data gives an error at its end if the entry is damaged). Returns, in
/// archive order, what `each` returned for every entry that was decoded
/// and checked, or why it failed; and the error that stopped the archive
/// part-way, if one did. Entries of the same name are all passed.
fn stream<T>(
    archive: &Archive,
    wanted: &HashSet<String>,
    mut each: impl FnMut(&str, u64, &mut dyn Read) -> T,
) -> Streamed<T> {
    let (tx, rx) = sync_channel::<Message>(CHUNKS_IN_FLIGHT);
    let mut results = Vec::new();
    let mut fatal = None;
    std::thread::scope(|scope| {
        scope.spawn(move || {
            let error_tx = tx.clone();
            let result = archive.extract_with_control_and_errors(
                options(),
                |member| {
                    let name = name_of(member);
                    if member.meta.is_directory
                        || member.meta.is_redirection
                        || !wanted.contains(&name)
                    {
                        return Ok(ExtractionDecision::Skip);
                    }
                    let size = member.meta.unpacked_size;
                    if tx.send(Message::Start { name, size }).is_err() {
                        return Ok(ExtractionDecision::Stop);
                    }
                    Ok(ExtractionDecision::Extract(Box::new(ChunkWriter {
                        tx: tx.clone(),
                        pending: Vec::new(),
                        verified: false,
                    })))
                },
                |member, e| {
                    let _ = error_tx.send(Message::Failed {
                        name: name_of(member),
                        reason: reason(e),
                    });
                    Ok(ExtractionErrorAction::Continue)
                },
            );
            if let Err(e) = result {
                let _ = error_tx.send(Message::Fatal(reason(&e)));
            }
        });

        let mut next = rx.recv().ok();
        while let Some(message) = next.take() {
            match message {
                Message::Start { name, size } => {
                    let mut reader = ChunkReader {
                        rx: &rx,
                        size,
                        chunk: Vec::new(),
                        pos: 0,
                        read: 0,
                        end: None,
                    };
                    let value = each(&name, size, &mut reader);
                    let (result, end) = reader.finish();
                    match end {
                        Some(End::Message(Message::Fatal(reason))) => fatal = Some(reason),
                        Some(End::Message(start @ Message::Start { .. })) => next = Some(start),
                        _ => {}
                    }
                    results.push((name, result.map(|()| value)));
                }
                // An entry that failed before any of it was decoded.
                Message::Failed { name, reason } => results.push((name, Err(reason))),
                Message::Fatal(reason) => fatal = Some(reason),
                Message::Data(_) | Message::Verified => {}
            }
            if next.is_none() {
                next = rx.recv().ok();
            }
        }
    });
    (results, fatal)
}

pub(super) fn scan_rar(s: &mut Collected, path: &Path) {
    let archive = match open(path) {
        Ok(a) => a,
        Err(reason) => return s.problem(path, None, reason),
    };
    let source = |name: &str| Source::Archived {
        archive: path.to_path_buf(),
        format: ArchiveFormat::Rar,
        entry: name.to_string(),
    };
    let entries = entries(&archive);
    // `rars` lists what it can of a damaged archive. What it lost is a
    // problem with the archive as a whole.
    let damage = if archive.truncation().is_some_and(|t| !t.members_complete) {
        Some(bad("the file ends too early"))
    } else if !archive.header_damage().is_empty() {
        Some(bad("some of its headers are damaged"))
    } else {
        None
    };
    // The size and CRC32 come from the archive's headers, so entries that
    // cannot match are not decompressed (unless the archive is solid, where
    // they must be decoded for the entries after them, but not hashed).
    let candidate = |s: &Collected, e: &Entry| {
        !e.encrypted && !e.split && s.is_candidate(&e.name, e.size, e.crc32)
    };
    let wanted: HashSet<String> = entries
        .iter()
        .filter(|e| candidate(s, e))
        .map(|e| e.name.clone())
        .collect();
    let (mut results, fatal) = if wanted.is_empty() {
        (Vec::new(), None)
    } else {
        stream(&archive, &wanted, |_, size, data| {
            hash::hash_reader(data, size)
        })
    };
    // Report in archive order. Results come in that order too.
    results.reverse();
    let mut reported_fatal = false;
    for e in &entries {
        if e.encrypted {
            s.problem(path, Some(e.name.clone()), ProblemReason::Encrypted);
            continue;
        }
        if e.split {
            s.problem(path, Some(e.name.clone()), split_reason());
            continue;
        }
        if !wanted.contains(&e.name) {
            s.skip(UnreadFile {
                source: source(&e.name),
                size: e.size,
                crc32: e.crc32,
            });
            continue;
        }
        let outcome = match results.last() {
            Some((name, _)) if *name == e.name => results.pop().map(|(_, o)| o),
            _ => None,
        };
        match outcome {
            Some(Ok(Ok(h))) => s.found(source(&e.name), h),
            Some(Ok(Err(io))) => s.problem(path, Some(e.name.clone()), bad(io.to_string())),
            Some(Err(reason)) => {
                reported_fatal |= fatal.as_ref() == Some(&reason);
                s.problem(path, Some(e.name.clone()), reason);
            }
            // Never reached: the archive stopped before it.
            None => {
                let reason = fatal
                    .clone()
                    .unwrap_or_else(|| bad("the entry was not found"));
                reported_fatal = true;
                s.problem(path, Some(e.name.clone()), reason);
            }
        }
    }
    if let (Some(reason), false) = (fatal, reported_fatal) {
        s.problem(path, None, reason);
    }
    if let Some(reason) = damage {
        s.problem(path, None, reason);
    }
}

/// Stream the named entries of a RAR archive to `each`, one at a time, the
/// first of each name only. Like [`super::archive::extract_entries`].
pub(super) fn extract_entries(
    path: &Path,
    wanted: &BTreeSet<&str>,
    mut each: impl FnMut(&str, &mut dyn Read),
) -> Result<(), ProblemReason> {
    let archive = open(path)?;
    let wanted: HashSet<String> = wanted.iter().map(|w| w.to_string()).collect();
    let mut done = HashSet::new();
    let (_, fatal) = stream(&archive, &wanted, |name, _, data| {
        if done.insert(name.to_string()) {
            each(name, data);
        }
    });
    match fatal {
        Some(reason) => Err(reason),
        None => Ok(()),
    }
}

/// The names of the files in a rar, from its headers. `None` if the
/// archive cannot be read.
pub(crate) fn names(path: &Path) -> Option<Vec<String>> {
    let archive = open(path).ok()?;
    Some(entries(&archive).into_iter().map(|e| e.name).collect())
}
