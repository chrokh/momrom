//! A guess at which systems the files momrom did not recognize are for, to
//! tell the user which DATs they may be missing (issue #48).
//!
//! A file counts for a system, first match wins:
//!
//! 1. when its extension belongs to that system alone (`.sfc`, `.gba`);
//! 2. for a disc image whose extension many systems share (`.bin`, `.iso`,
//!    `.img`, `.ecm`, a CHD's tracks), when its first sectors carry a mark
//!    of that system alone, such as its volume header (issue #52, see
//!    [`content`]). The content beats the folder name. Files of
//!    the same disc go with it: the audio tracks and the cue sheet next to
//!    a data track (same folder or archive, same name without
//!    `(Track NN)`), and every track of a CHD;
//! 3. when the nearest folder above it is named after the system (`snes/`,
//!    `psx/`, `Genesis/`).
//!
//! Other files with a shared extension are counted as not placed.
//!
//! The guess only decides which download pages to suggest, never what a
//! file is: matching still needs the checksum from the DAT.

mod content;
mod read;

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use crate::dat::System;
use crate::game_list::system_from_folder_name;
use crate::scan::{ArchiveFormat, Source, is_os_clutter};

/// What [`systems_of`] found.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Guess {
    /// The systems found, in [`System`] order.
    pub systems: Vec<Found>,
    /// Files that look like games but could not be placed, by extension
    /// (`bin` -> 37).
    pub unplaced: BTreeMap<String, usize>,
}

/// One system that the files seem to be for, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub system: System,
    /// Files placed by their extension, by extension (`sfc` -> 412).
    pub by_extension: BTreeMap<String, usize>,
    /// Files placed by their content, or with a disc that was, by
    /// extension (`bin` -> 12).
    pub by_content: BTreeMap<String, usize>,
    /// Files placed by the folder they are in, by folder name (`psx` -> 37).
    pub by_folder: BTreeMap<String, usize>,
}

impl Found {
    /// How many files were placed for this system.
    pub fn files(&self) -> usize {
        self.by_extension.values().sum::<usize>()
            + self.by_content.values().sum::<usize>()
            + self.by_folder.values().sum::<usize>()
    }

    /// Whether any file was placed by what it is (its extension or its
    /// content), not only by the folder it is in.
    pub fn is_sure(&self) -> bool {
        !self.by_extension.is_empty() || !self.by_content.is_empty()
    }
}

impl Guess {
    pub fn has(&self, system: System) -> bool {
        self.systems.iter().any(|f| f.system == system)
    }
}

/// The extensions that belong to `system` alone. `.bin`, `.iso`, `.chd`,
/// `.cue` and `.rom` are used by many systems, so they are never here (see
/// [`SHARED_EXTENSIONS`]).
///
/// They are a column of the system table ([`crate::dat::Info::extensions`]).
pub fn extensions(system: System) -> &'static [&'static str] {
    system.info().extensions
}

/// The system an extension belongs to alone, if any.
fn system_of(ext: &str) -> Option<System> {
    System::ALL
        .into_iter()
        .find(|&s| extensions(s).contains(&ext))
}

/// Extensions of game files that many systems use. They count for a system
/// only in a folder named after it, and are reported as not placed
/// otherwise.
const SHARED_EXTENSIONS: &[&str] = &["bin", "iso", "chd", "cue", "rom", "img", "ecm"];

/// Shared extensions of disc images, whose content is read (see
/// [`content`]).
const DISC_IMAGE_EXTENSIONS: &[&str] = &["bin", "iso", "chd", "img", "ecm"];

/// Guess which systems `files`, found under the input folder `root`, are
/// for. Only folders below `root`, `root`'s own name (`momrom ...
/// ~/roms/snes out`) and folders inside archives count, so the folders
/// around the input say nothing. Files with a shared extension are read:
/// a few sectors each (see [`content`]), on all cores.
pub fn systems_of<'a>(root: &Path, files: impl IntoIterator<Item = &'a Source>) -> Guess {
    let files: Vec<&Source> = files.into_iter().collect();
    let named: Vec<Option<Named>> = files.iter().map(|s| Named::of(root, s)).collect();
    // Only disc images with a shared extension are read: a file whose
    // extension belongs to one system needs no reading, a cue sheet is
    // text, and telling cartridge systems apart changes nothing, since
    // No-Intro's daily pack has all their DATs in one zip.
    let to_read: Vec<usize> = named
        .iter()
        .enumerate()
        .filter(|(_, n)| {
            n.as_ref()
                .is_some_and(|n| DISC_IMAGE_EXTENSIONS.contains(&n.ext.as_str()))
        })
        .map(|(i, _)| i)
        .collect();
    let read: Vec<&Source> = to_read.iter().map(|&i| files[i]).collect();
    let mut content: Vec<Option<System>> = vec![None; files.len()];
    for (&i, system) in to_read.iter().zip(read::systems(&read)) {
        content[i] = system;
    }
    systems_with(&named, &content)
}

/// [`systems_of`], with the systems that the files' content points to
/// already known.
fn systems_with(named: &[Option<Named>], content: &[Option<System>]) -> Guess {
    // The system of each disc that a file was placed by its content, or
    // `None` where two of its files disagree.
    let mut discs: HashMap<&str, Option<System>> = HashMap::new();
    for (n, system) in named.iter().zip(content) {
        if let (Some(n), Some(system)) = (n, system) {
            let seen = discs.entry(&n.disc).or_insert(Some(*system));
            if *seen != Some(*system) {
                *seen = None;
            }
        }
    }
    let mut tally = Tally::default();
    for (n, system) in named.iter().zip(content) {
        let Some(n) = n else { continue };
        let system = system.or_else(|| discs.get(n.disc.as_str()).copied().flatten());
        tally.file(n, system);
    }
    tally.into_guess()
}

/// What the guess needs to know about a file's name.
struct Named {
    /// Lowercased: `bin`.
    ext: String,
    /// The nearest folder named after a system, and its name.
    folder: Option<(System, String)>,
    /// The disc the file seems to belong to: the folder (or archive) it is
    /// in and its name without the extension and `(Track NN)`. A CHD is
    /// one disc.
    disc: String,
}

impl Named {
    fn of(root: &Path, source: &Source) -> Option<Named> {
        let root_name = root.file_name().and_then(|n| n.to_str());
        let path = source.path();
        let below = path.strip_prefix(root).unwrap_or(path);
        let mut folders: Vec<&str> = root_name.into_iter().collect();
        if let Some(parent) = below.parent() {
            folders.extend(parent.iter().filter_map(|c| c.to_str()));
        }
        let (name, container) = match source {
            Source::Loose { .. } => (
                path.file_name().and_then(|n| n.to_str())?,
                path.parent().unwrap_or(path).to_string_lossy().into_owned(),
            ),
            Source::Archived { entry, format, .. } => {
                let mut parts: Vec<&str> = entry.split(['/', '\\']).collect();
                let name = parts.pop()?;
                folders.extend(&parts);
                let mut container = path.to_string_lossy().into_owned();
                if *format != ArchiveFormat::Chd {
                    container.push('/');
                    container.push_str(&parts.join("/"));
                }
                (name, container)
            }
        };
        if is_os_clutter(name) {
            return None;
        }
        let ext = extension(name)?;
        let disc = match source {
            Source::Archived {
                format: ArchiveFormat::Chd,
                ..
            } => container,
            _ => format!("{container}\0{}", disc_title(name)),
        };
        // The nearest folder named after a system decides.
        let folder = folders
            .iter()
            .rev()
            .find_map(|f| system_from_folder_name(f).map(|s| (s, f.to_string())));
        Some(Named { ext, folder, disc })
    }
}

/// `Quest (USA) (Track 02).bin` -> `quest (usa)`, `Quest (USA).bin.ecm`
/// -> `quest (usa)`.
fn disc_title(name: &str) -> String {
    let mut title = name.to_ascii_lowercase();
    if title.ends_with(".ecm") {
        title.truncate(title.len() - 4);
    }
    if let Some((stem, _)) = title.rsplit_once('.') {
        title.truncate(stem.len());
    }
    if let Some(at) = title.rfind(" (track ")
        && title.ends_with(')')
        && title[at + 8..title.len() - 1]
            .bytes()
            .all(|b| b.is_ascii_digit())
    {
        title.truncate(at);
    }
    title
}

#[derive(Default)]
struct Tally {
    by_extension: BTreeMap<System, BTreeMap<String, usize>>,
    by_content: BTreeMap<System, BTreeMap<String, usize>>,
    by_folder: BTreeMap<System, BTreeMap<String, usize>>,
    unplaced: BTreeMap<String, usize>,
}

impl Tally {
    fn file(&mut self, n: &Named, content: Option<System>) {
        let ext = n.ext.clone();
        if let Some(system) = system_of(&ext) {
            *self
                .by_extension
                .entry(system)
                .or_default()
                .entry(ext)
                .or_default() += 1;
        } else if SHARED_EXTENSIONS.contains(&ext.as_str()) {
            match (content, &n.folder) {
                (Some(system), _) => {
                    *self
                        .by_content
                        .entry(system)
                        .or_default()
                        .entry(ext)
                        .or_default() += 1;
                }
                (None, Some((system, folder))) => self.placed_by_folder(*system, folder),
                (None, None) => *self.unplaced.entry(ext).or_default() += 1,
            }
        }
    }

    fn placed_by_folder(&mut self, system: System, folder: &str) {
        *self
            .by_folder
            .entry(system)
            .or_default()
            .entry(folder.to_string())
            .or_default() += 1;
    }

    fn into_guess(mut self) -> Guess {
        let systems = System::ALL
            .into_iter()
            .filter_map(|system| {
                let found = Found {
                    system,
                    by_extension: self.by_extension.remove(&system).unwrap_or_default(),
                    by_content: self.by_content.remove(&system).unwrap_or_default(),
                    by_folder: self.by_folder.remove(&system).unwrap_or_default(),
                };
                (found.files() > 0).then_some(found)
            })
            .collect();
        Guess {
            systems,
            unplaced: self.unplaced,
        }
    }
}

/// `game.bin.ecm` -> `ecm`, lowercased. `None` without an extension.
fn extension(name: &str) -> Option<String> {
    let (stem, ext) = name.rsplit_once('.')?;
    (!stem.is_empty()).then(|| ext.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn loose(path: &str) -> Source {
        Source::Loose {
            path: PathBuf::from("/in").join(path),
        }
    }

    fn archived(archive: &str, entry: &str) -> Source {
        Source::Archived {
            archive: PathBuf::from("/in").join(archive),
            format: ArchiveFormat::Zip,
            entry: entry.to_string(),
        }
    }

    #[test]
    fn guesses_from_extensions_folders_and_archives() {
        let files = [
            loose("Quest (USA).sfc"),
            loose("old/Quest (Europe).SMC"),
            loose("PS1/Quest (USA)/Quest (USA).cue"),
            loose("PS1/Quest (USA)/Quest (USA).bin"),
            loose("misc/Racer.bin"),
            loose("misc/notes.txt"),
            loose("._Quest.sfc"),
            archived("pocket.zip", "Racer (World).gba"),
            archived("pocket.zip", "sub/Racer (Japan).gba"),
            archived("discs.zip", "psx/Racer (USA).bin"),
        ];
        let guess = systems_of(Path::new("/in"), &files);
        let systems: Vec<System> = guess.systems.iter().map(|f| f.system).collect();
        assert_eq!(
            systems,
            [System::Snes, System::GameBoyAdvance, System::PlayStation]
        );
        let snes = &guess.systems[0];
        assert_eq!(snes.by_extension["sfc"], 1);
        assert_eq!(snes.by_extension["smc"], 1);
        assert_eq!(guess.systems[1].files(), 2);
        assert_eq!(guess.systems[2].by_folder["PS1"], 2);
        assert_eq!(guess.systems[2].by_folder["psx"], 1);
        assert_eq!(guess.unplaced.get("bin"), Some(&1));
        assert_eq!(guess.unplaced.get("txt"), None);
    }

    #[test]
    fn the_nearest_folder_decides_and_the_root_counts() {
        let root = Path::new("/roms/snes");
        let files = [
            Source::Loose {
                path: root.join("a.bin"),
            },
            Source::Loose {
                path: root.join("psx/b.bin"),
            },
        ];
        let guess = systems_of(root, &files);
        let systems: Vec<System> = guess.systems.iter().map(|f| f.system).collect();
        assert_eq!(systems, [System::Snes, System::PlayStation]);
    }

    #[test]
    fn alphabetical_folders_are_not_system_names() {
        let guess = systems_of(
            Path::new("/in"),
            &[loose("P - S/Quest.bin"), loose("Mega_Drive/Racer.bin")],
        );
        let systems: Vec<System> = guess.systems.iter().map(|f| f.system).collect();
        assert_eq!(systems, [System::MegaDrive]);
        assert_eq!(guess.unplaced.get("bin"), Some(&1));
    }

    #[test]
    fn folders_around_the_input_do_not_count() {
        let root = Path::new("/psx/unsorted");
        let files = [Source::Loose {
            path: root.join("a.bin"),
        }];
        let guess = systems_of(root, &files);
        assert!(guess.systems.is_empty());
        assert_eq!(guess.unplaced.get("bin"), Some(&1));
    }

    #[test]
    fn no_extension_belongs_to_two_systems() {
        let mut seen = std::collections::BTreeMap::new();
        for system in System::ALL {
            for ext in extensions(system) {
                assert!(!SHARED_EXTENSIONS.contains(ext), "{ext}");
                if let Some(other) = seen.insert(*ext, system) {
                    panic!("{ext} is listed for {other:?} and {system:?}");
                }
            }
        }
    }

    #[test]
    fn an_extension_beats_the_folder() {
        let guess = systems_of(Path::new("/in"), &[loose("snes/Pocket (USA).gba")]);
        assert_eq!(guess.systems.len(), 1);
        assert_eq!(guess.systems[0].system, System::GameBoyAdvance);
    }
}

/// Reading content from real files: loose, in a zip, in a CHD, as ECM.
#[cfg(test)]
mod content_tests {
    use super::content::build;
    use super::*;
    use crate::scan::{ArchiveFormat, write_test_chd, write_test_dvd_chd};
    use std::io::Write;
    use std::path::PathBuf;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("momrom-guess-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn loose(path: PathBuf) -> Source {
        Source::Loose { path }
    }

    fn in_archive(archive: &Path, format: ArchiveFormat, entry: &str) -> Source {
        Source::Archived {
            archive: archive.to_path_buf(),
            format,
            entry: entry.to_string(),
        }
    }

    fn systems(guess: &Guess) -> Vec<(System, usize)> {
        guess
            .systems
            .iter()
            .map(|f| (f.system, f.files()))
            .collect()
    }

    fn ps1() -> Vec<u8> {
        build::raw(
            &build::iso(
                "PLAYSTATION",
                &[("SYSTEM.CNF", b"BOOT = cdrom:\\GAME.EXE;1\n")],
            ),
            2,
        )
    }

    fn audio(sectors: usize) -> Vec<u8> {
        (0..sectors * 2352).map(|i| (i * 13 % 256) as u8).collect()
    }

    #[test]
    fn loose_discs_and_their_other_files_are_placed_by_content() {
        let root = temp_dir("loose");
        let disc = root.join("Quest (USA)");
        std::fs::create_dir_all(&disc).unwrap();
        // A data track, its audio track and its cue sheet; an ISO 9660
        // image; and an audio file that belongs to no disc.
        std::fs::write(disc.join("Quest (USA) (Track 01).bin"), ps1()).unwrap();
        std::fs::write(disc.join("Quest (USA) (Track 02).bin"), audio(20)).unwrap();
        std::fs::write(disc.join("Quest (USA).cue"), "FILE ...").unwrap();
        std::fs::write(
            root.join("Racer (Europe).iso"),
            build::iso("PSP GAME", &[("UMD_DATA.BIN", b"0")]),
        )
        .unwrap();
        std::fs::write(root.join("Other (Japan).bin"), audio(20)).unwrap();
        let files = [
            loose(disc.join("Quest (USA) (Track 01).bin")),
            loose(disc.join("Quest (USA) (Track 02).bin")),
            loose(disc.join("Quest (USA).cue")),
            loose(root.join("Racer (Europe).iso")),
            loose(root.join("Other (Japan).bin")),
        ];
        let guess = systems_of(&root, &files);
        assert_eq!(
            systems(&guess),
            [(System::PlayStation, 3), (System::Psp, 1)]
        );
        let ps = &guess.systems[0];
        assert_eq!(ps.by_content["bin"], 2);
        assert_eq!(ps.by_content["cue"], 1);
        assert!(ps.is_sure());
        assert_eq!(guess.unplaced.get("bin"), Some(&1));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_content_beats_the_folder_name() {
        let root = temp_dir("folder");
        let snes = root.join("snes");
        std::fs::create_dir_all(&snes).unwrap();
        let saturn = build::with_sector(0, 0, b"SEGA SEGASATURN ");
        std::fs::write(snes.join("Racer.bin"), saturn).unwrap();
        std::fs::write(snes.join("Quest.bin"), vec![7u8; 0x8000]).unwrap();
        let files = [loose(snes.join("Racer.bin")), loose(snes.join("Quest.bin"))];
        let guess = systems_of(&root, &files);
        assert_eq!(systems(&guess), [(System::Snes, 1), (System::Saturn, 1)]);
        assert!(guess.systems[1].is_sure());
        assert!(!guess.systems[0].is_sure());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn zip_entries_chd_tracks_and_ecm_images_are_read() {
        let root = temp_dir("containers");
        // A zip with a Saturn image and an ECM PlayStation image.
        let saturn = build::raw(&build::with_sector(0, 0, b"SEGA SEGASATURN "), 1);
        let mut ecm = crate::scan::ecm_builder();
        ecm.raw(&ps1());
        let (ecm, _) = ecm.finish();
        let zip_path = root.join("discs.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file("Sat (Japan).bin", options).unwrap();
        zip.write_all(&saturn).unwrap();
        zip.start_file("sub/Quest (USA).bin.ecm", options).unwrap();
        zip.write_all(&ecm).unwrap();
        zip.finish().unwrap();
        // A CD CHD with a PC Engine CD data track after an audio track,
        // and a DVD CHD with a PlayStation 2 image.
        let pce = build::raw(&build::with_sector(1, 32, b"PC Engine CD-ROM SYSTEM"), 1);
        let cd = root.join("Hero (Japan).chd");
        write_test_chd(&cd, &[(true, &audio(8)), (false, &pce)]);
        let dvd = root.join("Drive (USA).chd");
        write_test_dvd_chd(
            &dvd,
            &build::iso("PLAYSTATION", &[("SYSTEM.CNF", b"BOOT2 = cdrom0:\\X;1\n")]),
        );
        // A 7z entry is not read.
        let seven = root.join("more.7z");
        std::fs::write(&seven, b"7z").unwrap();
        let files = [
            in_archive(&zip_path, ArchiveFormat::Zip, "Sat (Japan).bin"),
            in_archive(&zip_path, ArchiveFormat::Zip, "sub/Quest (USA).bin.ecm"),
            in_archive(&cd, ArchiveFormat::Chd, "Track 01.bin"),
            in_archive(&cd, ArchiveFormat::Chd, "Track 02.bin"),
            in_archive(&dvd, ArchiveFormat::Chd, "Drive (USA).iso"),
            in_archive(&seven, ArchiveFormat::SevenZip, "Sat (USA).bin"),
        ];
        let guess = systems_of(&root, &files);
        assert_eq!(
            systems(&guess),
            [
                (System::PlayStation, 1),
                (System::PlayStation2, 1),
                (System::Saturn, 1),
                (System::PcEngineCd, 2),
            ]
        );
        assert_eq!(guess.unplaced.get("bin"), Some(&1));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn damaged_and_odd_files_are_not_placed() {
        let root = temp_dir("damaged");
        std::fs::write(root.join("bad.chd"), b"MComprHD broken").unwrap();
        std::fs::write(root.join("bad.zip"), b"PK not a zip").unwrap();
        std::fs::write(root.join("bad.bin.ecm"), b"ECM\0\xff\xff").unwrap();
        let files = [
            in_archive(&root.join("bad.chd"), ArchiveFormat::Chd, "Track 01.bin"),
            in_archive(&root.join("bad.zip"), ArchiveFormat::Zip, "a.bin"),
            loose(root.join("bad.bin.ecm")),
            loose(root.join("gone.iso")),
        ];
        let guess = systems_of(&root, &files);
        assert!(guess.systems.is_empty());
        assert_eq!(guess.unplaced.values().sum::<usize>(), 4);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn disc_titles_drop_the_track_and_the_extension() {
        assert_eq!(disc_title("Quest (USA) (Track 02).bin"), "quest (usa)");
        assert_eq!(
            disc_title("Quest (USA) (Disc 1).cue"),
            "quest (usa) (disc 1)"
        );
        assert_eq!(disc_title("Quest (USA).bin.ecm"), "quest (usa)");
        assert_eq!(disc_title("Quest (Track X).bin"), "quest (track x)");
    }
}
