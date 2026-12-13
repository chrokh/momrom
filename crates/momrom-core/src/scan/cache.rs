//! A checksum cache, so files that have not changed are not read again.
//!
//! - One entry per file on disk (loose file or archive), keyed by its
//!   absolute path. An entry is used only if the file's size, modification
//!   time and, on Unix, change time, inode and device are all unchanged.
//!   The change time cannot be set back by tools such as `touch`, so a
//!   rewritten file is noticed even if its modification time is restored.
//! - An archive's entry lists every file inside it, with the size and CRC32
//!   from the archive's directory, and the hashes of those that were read.
//!   If a file inside that now could match something was not read last
//!   time, the whole archive is read again.
//! - Files with a read problem are never cached, so they are tried again.
//! - The cache lives in the platform's cache folder, never next to the
//!   user's files. A damaged or unknown cache file is ignored.
//!
//! The cache is never trusted for the copy itself: copying checks the
//! actual bytes against the size, CRC32 and SHA1 before writing.

use std::collections::HashMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use super::Headerless;
use super::hash::{Hashed, Hashes, HeaderKind};

/// Bumped whenever the file format or the meaning of the hashes changes.
const MAGIC: &[u8] = b"momrom checksum cache v6\n";

/// Checksums of files that were read in earlier runs.
#[derive(Debug, Default)]
pub struct Cache {
    files: HashMap<String, CachedFile>,
}

/// Identifies one version of a file on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Stamp {
    size: u64,
    mtime_secs: i64,
    mtime_nanos: u32,
    ctime_secs: i64,
    ctime_nanos: u32,
    inode: u64,
    device: u64,
}

impl Stamp {
    /// `None` if the file system does not give a modification time.
    pub(super) fn of(meta: &fs::Metadata) -> Option<Stamp> {
        let since = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
        let mut stamp = Stamp {
            size: meta.len(),
            mtime_secs: i64::try_from(since.as_secs()).ok()?,
            mtime_nanos: since.subsec_nanos(),
            ctime_secs: 0,
            ctime_nanos: 0,
            inode: 0,
            device: 0,
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            stamp.ctime_secs = meta.ctime();
            stamp.ctime_nanos = u32::try_from(meta.ctime_nsec()).unwrap_or(0);
            stamp.inode = meta.ino();
            stamp.device = meta.dev();
        }
        Some(stamp)
    }
}

/// What is known about one file on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct CachedFile {
    pub stamp: Stamp,
    pub archive: bool,
    /// For a loose file, one entry with an empty name.
    pub entries: Vec<CachedEntry>,
}

/// One loose file or archive entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct CachedEntry {
    pub name: String,
    pub size: u64,
    /// From the archive's directory, or the computed CRC32 once read.
    pub crc32: Option<u32>,
    /// `None` if the file was not read.
    pub hashed: Option<Hashed>,
}

/// Where and how often [`scan_cached`](super::scan_cached) saves the cache
/// while scanning.
#[derive(Debug, Clone, Copy)]
pub struct CacheSaving<'a> {
    pub path: &'a Path,
    /// Least time between two saves while scanning.
    pub every: std::time::Duration,
}

impl<'a> CacheSaving<'a> {
    /// Save to `path` every 30 seconds while scanning.
    pub fn new(path: &'a Path) -> Self {
        CacheSaving {
            path,
            every: std::time::Duration::from_secs(30),
        }
    }
}

impl Cache {
    /// The cache file in the platform's cache folder:
    /// `$XDG_CACHE_HOME/momrom` or `~/.cache/momrom` on Linux,
    /// `~/Library/Caches/momrom` on macOS and `%LOCALAPPDATA%\momrom` on
    /// Windows. `None` if that folder cannot be found.
    pub fn default_path() -> Option<PathBuf> {
        let env = |name| {
            std::env::var_os(name)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let dir = if cfg!(windows) {
            env("LOCALAPPDATA")?
        } else if cfg!(target_os = "macos") {
            env("HOME")?.join("Library").join("Caches")
        } else {
            env("XDG_CACHE_HOME").or_else(|| env("HOME").map(|h| h.join(".cache")))?
        };
        Some(dir.join("momrom").join("checksums.bin"))
    }

    /// Load a cache file. A missing file gives an empty cache. A damaged
    /// file, or one written by another version of momrom, also gives an
    /// empty cache: it is only a cache.
    pub fn load(path: &Path) -> io::Result<Cache> {
        let data = match fs::read(path) {
            Ok(data) => data,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Cache::default()),
            Err(e) => return Err(e),
        };
        Ok(decode(&data).unwrap_or_default())
    }

    /// Write the cache to `path`, replacing it as a whole: it is written to
    /// a temporary file next to it first, so a crash never leaves half a
    /// cache. Creates the folder if needed.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        self.save_with(&[], path)
    }

    /// Like [`Cache::save`], as if `extra` had been added to the cache
    /// first. Used to save while scanning, when the cache itself is still
    /// being read by the scanning threads.
    pub(super) fn save_with(&self, extra: &[(String, CachedFile)], path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension(format!("tmp{}", std::process::id()));
        let result = (|| {
            let mut f = fs::File::create(&tmp)?;
            f.write_all(&self.encode(extra))?;
            f.sync_all()?;
            fs::rename(&tmp, path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        result
    }

    /// Number of files on disk (loose files and archives) in the cache.
    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    pub(super) fn get(&self, key: &str) -> Option<&CachedFile> {
        self.files.get(key)
    }

    /// Forget every file under `root`, so the next scan of it reads them
    /// all again and stores fresh checksums. Files elsewhere are kept. Used
    /// when the user does not trust the cache (`--no-cache`): saving while
    /// scanning then never writes the old entries back, so an interrupted
    /// scan leaves no stale checksum behind.
    pub fn forget(&mut self, root: &Path) {
        let Some(root) = key_of(root) else {
            self.files.clear();
            return;
        };
        self.files
            .retain(|k, _| !Path::new(k).starts_with(Path::new(&root)));
    }

    /// Store what one scan of `root` found, and forget files under `root`
    /// that are gone or could not be read.
    pub(super) fn update(&mut self, root: &Path, found: Vec<(String, CachedFile)>) {
        let seen: std::collections::HashSet<&str> = found.iter().map(|(k, _)| k.as_str()).collect();
        let root = key_of(root);
        self.files.retain(|k, _| {
            seen.contains(k.as_str())
                || !root
                    .as_deref()
                    .is_some_and(|r| Path::new(k).starts_with(Path::new(r)))
        });
        self.files.extend(found);
    }

    fn encode(&self, extra: &[(String, CachedFile)]) -> Vec<u8> {
        let mut files: std::collections::BTreeMap<&str, &CachedFile> =
            self.files.iter().map(|(k, f)| (k.as_str(), f)).collect();
        files.extend(extra.iter().map(|(k, f)| (k.as_str(), f)));
        let mut w = Vec::new();
        w.extend_from_slice(MAGIC);
        put_u64(&mut w, files.len() as u64);
        for (key, f) in files {
            put_str(&mut w, key);
            let s = f.stamp;
            put_u64(&mut w, s.size);
            put_u64(&mut w, s.mtime_secs as u64);
            put_u32(&mut w, s.mtime_nanos);
            put_u64(&mut w, s.ctime_secs as u64);
            put_u32(&mut w, s.ctime_nanos);
            put_u64(&mut w, s.inode);
            put_u64(&mut w, s.device);
            w.push(u8::from(f.archive));
            put_u64(&mut w, f.entries.len() as u64);
            for e in &f.entries {
                put_str(&mut w, &e.name);
                put_u64(&mut w, e.size);
                match e.crc32 {
                    Some(c) => {
                        w.push(1);
                        put_u32(&mut w, c);
                    }
                    None => w.push(0),
                }
                match &e.hashed {
                    None => w.push(0),
                    Some(h) => {
                        w.push(1);
                        put_hashes(&mut w, &h.hashes);
                        w.push(h.headerless.len() as u8);
                        for hl in &h.headerless {
                            w.push(match hl.header {
                                HeaderKind::Ines => 1,
                                HeaderKind::SnesCopier => 2,
                                HeaderKind::Smd => 3,
                                HeaderKind::N64ByteSwapped => 4,
                                HeaderKind::N64LittleEndian => 5,
                                HeaderKind::Ecm => 6,
                                HeaderKind::N64AsByteSwapped => 7,
                                HeaderKind::Cso => 8,
                                HeaderKind::Zso => 9,
                            });
                            put_hashes(&mut w, &hl.hashes);
                        }
                    }
                }
            }
        }
        w
    }
}

/// The cache key of a file: its absolute path, if it is valid text.
pub(super) fn key_of(path: &Path) -> Option<String> {
    std::path::absolute(path).ok()?.to_str().map(str::to_string)
}

fn put_u32(w: &mut Vec<u8>, v: u32) {
    w.extend_from_slice(&v.to_le_bytes());
}

fn put_u64(w: &mut Vec<u8>, v: u64) {
    w.extend_from_slice(&v.to_le_bytes());
}

fn put_str(w: &mut Vec<u8>, s: &str) {
    put_u64(w, s.len() as u64);
    w.extend_from_slice(s.as_bytes());
}

fn put_hashes(w: &mut Vec<u8>, h: &Hashes) {
    put_u64(w, h.size);
    put_u32(w, h.crc32);
    w.extend_from_slice(&h.sha1);
}

/// Reads the cache format. Every read checks the remaining length.
struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn bytes(&mut self, n: usize) -> Option<&[u8]> {
        if self.0.len() < n {
            return None;
        }
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        Some(head)
    }
    fn u8(&mut self) -> Option<u8> {
        self.bytes(1).map(|b| b[0])
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.bytes(4)?.try_into().ok()?))
    }
    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.bytes(8)?.try_into().ok()?))
    }
    fn len(&mut self) -> Option<usize> {
        let n = usize::try_from(self.u64()?).ok()?;
        // A count can never be larger than the bytes left.
        (n <= self.0.len()).then_some(n)
    }
    fn str(&mut self) -> Option<String> {
        let n = self.len()?;
        String::from_utf8(self.bytes(n)?.to_vec()).ok()
    }
    fn hashes(&mut self) -> Option<Hashes> {
        Some(Hashes {
            size: self.u64()?,
            crc32: self.u32()?,
            sha1: self.bytes(20)?.try_into().ok()?,
        })
    }
}

fn decode(data: &[u8]) -> Option<Cache> {
    let mut r = Reader(data.strip_prefix(MAGIC)?);
    let count = r.len()?;
    let mut files = HashMap::with_capacity(count);
    for _ in 0..count {
        let key = r.str()?;
        let stamp = Stamp {
            size: r.u64()?,
            mtime_secs: r.u64()? as i64,
            mtime_nanos: r.u32()?,
            ctime_secs: r.u64()? as i64,
            ctime_nanos: r.u32()?,
            inode: r.u64()?,
            device: r.u64()?,
        };
        let archive = r.u8()? == 1;
        let n = r.len()?;
        let mut entries = Vec::with_capacity(n);
        for _ in 0..n {
            let name = r.str()?;
            let size = r.u64()?;
            let crc32 = match r.u8()? {
                0 => None,
                _ => Some(r.u32()?),
            };
            let hashed = match r.u8()? {
                0 => None,
                _ => {
                    let hashes = r.hashes()?;
                    let mut headerless = Vec::new();
                    for _ in 0..r.u8()? {
                        headerless.push(Headerless {
                            header: match r.u8()? {
                                1 => HeaderKind::Ines,
                                2 => HeaderKind::SnesCopier,
                                3 => HeaderKind::Smd,
                                4 => HeaderKind::N64ByteSwapped,
                                5 => HeaderKind::N64LittleEndian,
                                6 => HeaderKind::Ecm,
                                7 => HeaderKind::N64AsByteSwapped,
                                8 => HeaderKind::Cso,
                                9 => HeaderKind::Zso,
                                _ => return None,
                            },
                            hashes: r.hashes()?,
                        });
                    }
                    Some(Hashed { hashes, headerless })
                }
            };
            entries.push(CachedEntry {
                name,
                size,
                crc32,
                hashed,
            });
        }
        files.insert(
            key,
            CachedFile {
                stamp,
                archive,
                entries,
            },
        );
    }
    r.0.is_empty().then_some(Cache { files })
}
