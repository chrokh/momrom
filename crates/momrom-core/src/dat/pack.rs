//! DATs inside zip files.
//!
//! Dat-o-Matic and Redump hand out DATs as zip files, and No-Intro's daily
//! pack holds every one of No-Intro's DATs in one zip. momrom reads them as
//! they are downloaded, so the user does not have to unpack anything.

use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};

use super::{Dat, DatError, System};

/// The largest DAT momrom reads from a zip. No-Intro's largest DATs are a
/// few tens of MB; the limit keeps a hostile zip from filling the memory.
const MAX_DAT_SIZE: u64 = 512 << 20;

/// What a zip holds for momrom.
pub(super) struct ZipDats {
    /// Each DAT read, with the path it is shown as (`pack.zip/entry.dat`).
    pub dats: Vec<(PathBuf, Result<Dat, DatError>)>,
    /// DATs that were not read: other systems, and other sets of a
    /// supported system (e.g. `(Multiboot)`).
    pub unused: usize,
}

/// Read the DATs in a zip. Only entries whose name begins with the DAT name
/// of a supported system, and has no tags other than the ones momrom knows
/// (see [`is_main_set`]), are read; other entries are counted as unused.
pub(super) fn read_zip(path: &Path) -> Result<ZipDats, DatError> {
    let bad = |message: String| DatError::Zip {
        path: path.to_path_buf(),
        message,
    };
    let file = File::open(path).map_err(|source| DatError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let mut zip = zip::ZipArchive::new(BufReader::new(file)).map_err(|e| bad(e.to_string()))?;
    let mut out = ZipDats {
        dats: Vec::new(),
        unused: 0,
    };
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| bad(e.to_string()))?;
        if entry.is_dir() {
            continue;
        }
        let name = match entry.name() {
            Ok(n) => n.into_owned(),
            Err(_) => String::from_utf8_lossy(entry.name_raw()).into_owned(),
        };
        let Some(stem) = dat_stem(&name) else {
            continue;
        };
        if !is_main_set(stem) {
            out.unused += 1;
            continue;
        }
        let shown = path.join(&name);
        if entry.size() > MAX_DAT_SIZE {
            out.dats.push((
                shown,
                Err(DatError::Xml(format!(
                    "larger than {} MB",
                    MAX_DAT_SIZE >> 20
                ))),
            ));
            continue;
        }
        let mut bytes = Vec::with_capacity(entry.size() as usize);
        (&mut entry)
            .take(MAX_DAT_SIZE)
            .read_to_end(&mut bytes)
            .map_err(|e| bad(e.to_string()))?;
        let text = String::from_utf8_lossy(&bytes);
        let dat = Dat::parse_str(&text).map(|mut dat| {
            dat.source = Some(shown.clone());
            dat
        });
        out.dats.push((shown, dat));
    }
    Ok(out)
}

/// The file name of a `.dat` or `.xml` entry without its folders and
/// extension, e.g. `No-Intro/Nintendo - Game Boy (20261201).dat` ->
/// `Nintendo - Game Boy (20261201)`. `None` for other files.
fn dat_stem(name: &str) -> Option<&str> {
    let file = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let (stem, ext) = file.rsplit_once('.')?;
    (ext.eq_ignore_ascii_case("dat") || ext.eq_ignore_ascii_case("xml")).then_some(stem)
}

/// Whether a DAT file name is the main DAT of a supported system: it begins
/// with the system's DAT name, and the tags after it are only ones momrom
/// knows (the form, `(Parent-Clone)`, dates and numbers). A pack also holds
/// other sets under the same name, e.g. `Nintendo - Game Boy Advance
/// (Multiboot)`, and the DAT header alone would not tell them apart.
pub(super) fn is_main_set(stem: &str) -> bool {
    System::ALL.into_iter().any(|s| {
        s.dat_names()
            .iter()
            .filter_map(|n| strip_prefix_ignore_case(stem, n))
            .any(only_known_tags)
    })
}

/// Whether what follows a system's DAT name is only tags momrom knows.
/// For Redump it is ` - Datfile (...)` or ` - BIOS Images - Datfile (...)`.
fn only_known_tags(rest: &str) -> bool {
    if !(rest.is_empty() || rest.starts_with(' ')) {
        return false;
    }
    let rest = rest.trim_start();
    let rest = rest
        .strip_prefix("- BIOS Images - Datfile")
        .or_else(|| rest.strip_prefix("- Datfile"))
        .unwrap_or(rest);
    let mut tags = rest.trim();
    while !tags.is_empty() {
        let Some(inner) = tags.strip_prefix('(') else {
            return false;
        };
        let Some(end) = inner.find(')') else {
            return false;
        };
        if !is_known_tag(&inner[..end]) {
            return false;
        }
        tags = inner[end + 1..].trim_start();
    }
    true
}

fn is_known_tag(tag: &str) -> bool {
    const KNOWN: [&str; 7] = [
        "Parent-Clone",
        "Decrypted",
        "Encrypted",
        "Headered",
        "Headerless",
        "BigEndian",
        "ByteSwapped",
    ];
    // Dates, times and Redump's counts: `20261201-123456`,
    // `2026-12-01 12-34-56`, `10870`.
    let is_stamp = !tag.is_empty()
        && tag
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '-' | ' ' | '_' | ':' | '.'));
    is_stamp || KNOWN.iter().any(|k| k.eq_ignore_ascii_case(tag))
}

fn strip_prefix_ignore_case<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let head = s.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &s[prefix.len()..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn main_sets_are_told_from_other_sets() {
        for name in [
            "Nintendo - Game Boy (20261201-101010)",
            "Nintendo - Game Boy (Parent-Clone) (20261201-101010)",
            "Sega - SG-1000 - SC-3000 (Parent-Clone) (20231205-110448)",
            "Nintendo - Nintendo Entertainment System (Headered) (Parent-Clone) (20261201-101010)",
            "Nintendo - Nintendo 64 (ByteSwapped) (20261201-101010)",
            "Atari - Atari 2600 (20261201-101010)",
            "Nintendo - Nintendo DS (Decrypted) (Parent-Clone) (20261201-101010)",
            "Nintendo - Nintendo DS (Encrypted) (Parent-Clone) (20261201-101010)",
            "Sony - PlayStation - Datfile (10870) (2026-12-01 12-34-56)",
            "Sony - PlayStation - BIOS Images - Datfile (8) (2026-12-01 12-34-56)",
            "Sony - PlayStation Portable - Datfile (2000) (2026-12-01 12-34-56)",
            "Nintendo - Super Nintendo Entertainment System",
            "Nintendo - Nintendo 64DD (20261201-101010)",
            "Sony - PlayStation 2 - Datfile (12000) (2026-12-01 12-34-56)",
            "Sega - Mega CD & Sega CD - Datfile (600) (2026-12-01 12-34-56)",
        ] {
            assert!(is_main_set(name), "{name}");
        }
        for name in [
            "Nintendo - Game Boy Advance (Multiboot) (20261201-101010)",
            "Nintendo - Game Boy Advance (Video) (Parent-Clone) (20261201-101010)",
            "Sony - PlayStation 3 - Datfile (4000) (2026-12-01 12-34-56)",
            "Nintendo - Wii - Datfile (3000) (2026-12-01 12-34-56)",
            "Nintendo - Game Boy Color (Private)",
            "Unofficial - Nintendo - Game Boy",
            "._Sega - SG-1000 - SC-3000 (Parent-Clone) (20231205-110448)",
            "readme",
        ] {
            assert!(!is_main_set(name), "{name}");
        }
    }

    #[test]
    fn only_dat_and_xml_entries_count() {
        assert_eq!(
            dat_stem("No-Intro/Nintendo - Game Boy (1).dat"),
            Some("Nintendo - Game Boy (1)")
        );
        assert_eq!(dat_stem("x.XML"), Some("x"));
        assert_eq!(dat_stem("readme.txt"), None);
        assert_eq!(dat_stem("noext"), None);
    }
}
