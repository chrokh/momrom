//! A guess at which systems the files momrom did not recognize are for, to
//! tell the user which DATs they may be missing (issue #48).
//!
//! Nothing is read but names: the folders a file is in (on disk and inside
//! its archive) and its own name. A file counts for a system when its
//! extension belongs to that system alone (`.sfc`, `.gba`), or when the
//! nearest folder above it is named after the system (`snes/`, `psx/`,
//! `Genesis/`). Other files, such as `.bin` or `.iso` in a folder with no
//! such name, are counted as not placed.
//!
//! The guess only decides which download pages to suggest, never what a
//! file is: matching still needs the checksum from the DAT.

use std::collections::BTreeMap;
use std::path::Path;

use crate::dat::System;
use crate::game_list::system_from_folder_name;
use crate::scan::{Source, is_os_clutter};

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
    /// Files placed by the folder they are in, by folder name (`psx` -> 37).
    pub by_folder: BTreeMap<String, usize>,
}

impl Found {
    /// How many files were placed for this system.
    pub fn files(&self) -> usize {
        self.by_extension.values().sum::<usize>() + self.by_folder.values().sum::<usize>()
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
/// A `match` with no catch-all, so that adding a [`System`] does not
/// compile until its extensions are decided here.
pub fn extensions(system: System) -> &'static [&'static str] {
    match system {
        System::Nes => &["nes", "unh"],
        System::Snes => &["sfc", "smc", "swc", "fig"],
        System::MegaDrive => &["md", "gen", "smd"],
        System::GameBoy => &["gb"],
        System::GameBoyColor => &["gbc"],
        System::GameBoyAdvance => &["gba"],
        System::Nintendo64 => &["z64", "v64", "n64"],
        System::NintendoDs => &["nds"],
        System::MasterSystem => &["sms"],
        System::GameGear => &["gg"],
        System::PcEngine => &["pce"],
        System::SuperGrafx => &["sgx"],
        System::NeoGeoPocket => &["ngp"],
        System::NeoGeoPocketColor => &["ngc"],
        System::WonderSwan => &["ws"],
        System::WonderSwanColor => &["wsc"],
        System::Sg1000 => &["sg"],
        System::Sega32x => &["32x"],
        System::VirtualBoy => &["vb"],
        System::PokemonMini => &["min"],
        System::Atari2600 => &["a26"],
        System::Atari5200 => &["a52"],
        System::ColecoVision => &["col"],
        System::Intellivision => &["int"],
        System::Vectrex => &["vec"],
        // No-Intro names Odyssey² ROMs `.bin`: only a folder tells.
        System::Odyssey2 => &[],
        System::Supervision => &["sv"],
        System::PlayStation => &["sbi"],
        System::Psp => &["cso", "zso"],
    }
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

/// Guess which systems `files`, found under the input folder `root`, are
/// for. Only folders below `root`, `root`'s own name (`momrom ...
/// ~/roms/snes out`) and folders inside archives count, so the folders
/// around the input say nothing.
pub fn systems_of<'a>(root: &Path, files: impl IntoIterator<Item = &'a Source>) -> Guess {
    let root_name = root.file_name().and_then(|n| n.to_str());
    let mut tally = Tally::default();
    for source in files {
        let path = source.path();
        let below = path.strip_prefix(root).unwrap_or(path);
        let mut folders: Vec<&str> = root_name.into_iter().collect();
        if let Some(parent) = below.parent() {
            folders.extend(parent.iter().filter_map(|c| c.to_str()));
        }
        let name = match source {
            Source::Loose { .. } => path.file_name().and_then(|n| n.to_str()),
            Source::Archived { entry, .. } => {
                let mut parts: Vec<&str> = entry.split(['/', '\\']).collect();
                let name = parts.pop();
                folders.extend(parts);
                name
            }
        };
        let Some(name) = name else { continue };
        // The nearest folder named after a system decides.
        let folder = folders
            .iter()
            .rev()
            .find_map(|f| system_from_folder_name(f).map(|s| (s, f.to_string())));
        tally.name(name, folder.as_ref());
    }
    tally.into_guess()
}

#[derive(Default)]
struct Tally {
    by_extension: BTreeMap<System, BTreeMap<String, usize>>,
    by_folder: BTreeMap<System, BTreeMap<String, usize>>,
    unplaced: BTreeMap<String, usize>,
}

impl Tally {
    fn name(&mut self, name: &str, folder: Option<&(System, String)>) {
        if is_os_clutter(name) {
            return;
        }
        let Some(ext) = extension(name) else { return };
        if let Some(system) = system_of(&ext) {
            *self
                .by_extension
                .entry(system)
                .or_default()
                .entry(ext)
                .or_default() += 1;
        } else if SHARED_EXTENSIONS.contains(&ext.as_str()) {
            match folder {
                Some((system, folder)) => self.placed_by_folder(*system, folder),
                None => *self.unplaced.entry(ext).or_default() += 1,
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
                let by_extension = self.by_extension.remove(&system).unwrap_or_default();
                let by_folder = self.by_folder.remove(&system).unwrap_or_default();
                (!by_extension.is_empty() || !by_folder.is_empty()).then_some(Found {
                    system,
                    by_extension,
                    by_folder,
                })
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
    use crate::scan::ArchiveFormat;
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
