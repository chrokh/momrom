//! A quick guess at which systems an input folder holds games for, to tell
//! the user which DATs to download (issue #48).
//!
//! Nothing is read but names: folder names, file names, and the names in
//! the directories of zip, 7z and rar archives. A file counts for a system
//! when its extension belongs to that system alone (`.sfc`, `.gba`), or
//! when it lies in a folder named after the system (`snes/`, `psx/`,
//! `Genesis/`). Other files, such as `.bin` or `.iso` in a folder with no
//! such name, are counted as not placed.
//!
//! The guess only decides which download pages to suggest, never what a
//! file is: matching still needs the checksum from the DAT.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use crate::dat::System;
use crate::game_list::system_from_name;
use crate::scan::{Cache, archive_names, is_os_clutter};

/// What [`systems_in`] found.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Guess {
    /// The systems found, in [`System`] order.
    pub systems: Vec<Found>,
    /// Files that look like games but could not be placed, by extension
    /// (`bin` -> 37). An archive that could not be listed counts under its
    /// own extension.
    pub unplaced: BTreeMap<String, usize>,
}

/// One system that the input seems to hold games for, and why.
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

/// Guess which systems `root` (a folder, or a single file) holds games for.
/// Folders are walked recursively; linked folders are not followed, and
/// folders and archives that cannot be read are passed over.
pub fn systems_in(root: &Path) -> Guess {
    systems_in_with(root, None, |_| {})
}

/// [`systems_in`], taking the names in archives from the checksum `cache`
/// where it knows the archive as it is now, so they are not opened again,
/// and calling `on_file` with each file on disk as it is looked at, for a
/// progress line.
pub fn systems_in_with(
    root: &Path,
    cache: Option<&Cache>,
    mut on_file: impl FnMut(&Path),
) -> Guess {
    let mut tally = Tally {
        cache,
        ..Tally::default()
    };
    // The root's own name counts too: `momrom ... ~/roms/snes out`.
    let folder = root
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| system_from_name(n).map(|s| (s, n.to_string())));
    if root.is_dir() {
        walk(root, folder, &mut tally, &mut on_file);
    } else {
        on_file(root);
        tally.file(root, folder.as_ref());
    }
    tally.into_guess()
}

#[derive(Default)]
struct Tally<'a> {
    cache: Option<&'a Cache>,
    by_extension: BTreeMap<System, BTreeMap<String, usize>>,
    by_folder: BTreeMap<System, BTreeMap<String, usize>>,
    unplaced: BTreeMap<String, usize>,
}

impl Tally<'_> {
    fn file(&mut self, path: &Path, folder: Option<&(System, String)>) {
        let cached = self
            .cache
            .zip(fs::metadata(path).ok())
            .and_then(|(cache, meta)| cache.archive_names(path, &meta));
        if let Some(names) = cached.or_else(|| archive_names(path)) {
            for name in names {
                let file = name.rsplit(['/', '\\']).next().unwrap_or(&name);
                self.name(file, folder);
            }
            return;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            return;
        };
        let is_archive = matches!(extension(name).as_deref(), Some("zip" | "7z" | "rar"));
        if is_archive {
            // An archive that could not be listed.
            match folder {
                Some((system, folder)) => self.placed_by_folder(*system, folder),
                None => {
                    *self
                        .unplaced
                        .entry(extension(name).unwrap_or_default())
                        .or_default() += 1
                }
            }
            return;
        }
        self.name(name, folder);
    }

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

fn walk(
    dir: &Path,
    folder: Option<(System, String)>,
    tally: &mut Tally<'_>,
    on_file: &mut impl FnMut(&Path),
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        let Ok(link) = fs::symlink_metadata(&path) else {
            continue;
        };
        if link.is_symlink() && path.is_dir() {
            continue;
        }
        if path.is_dir() {
            // The nearest folder named after a system decides.
            let own = path
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| system_from_name(n).map(|s| (s, n.to_string())));
            walk(&path, own.or_else(|| folder.clone()), tally, on_file);
        } else if path.is_file() {
            on_file(&path);
            tally.file(&path, folder.as_ref());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("momrom-guess-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn touch(path: &Path) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, b"x").unwrap();
    }

    #[test]
    fn guesses_from_extensions_folders_and_archives() {
        let dir = temp_dir("mixed");
        touch(&dir.join("Quest (USA).sfc"));
        touch(&dir.join("old/Quest (Europe).SMC"));
        touch(&dir.join("PS1/Quest (USA)/Quest (USA).cue"));
        touch(&dir.join("PS1/Quest (USA)/Quest (USA).bin"));
        touch(&dir.join("misc/Racer.bin"));
        touch(&dir.join("misc/notes.txt"));
        touch(&dir.join(".DS_Store"));
        {
            use std::io::Write;
            let mut zip = zip::ZipWriter::new(fs::File::create(dir.join("pocket.zip")).unwrap());
            for name in ["Racer (World).gba", "sub/Racer (Japan).gba"] {
                zip.start_file(name, zip::write::SimpleFileOptions::default())
                    .unwrap();
                zip.write_all(b"x").unwrap();
            }
            zip.finish().unwrap();
        }
        fs::write(dir.join("broken.7z"), b"not a 7z").unwrap();

        let guess = systems_in(&dir);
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
        assert_eq!(guess.unplaced.get("bin"), Some(&1));
        assert_eq!(guess.unplaced.get("7z"), Some(&1));
        assert_eq!(guess.unplaced.get("txt"), None);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_nearest_folder_decides_and_the_root_counts() {
        let dir = temp_dir("nested").join("snes");
        touch(&dir.join("a.bin"));
        touch(&dir.join("psx/b.bin"));
        let guess = systems_in(&dir);
        let systems: Vec<System> = guess.systems.iter().map(|f| f.system).collect();
        assert_eq!(systems, [System::Snes, System::PlayStation]);
        fs::remove_dir_all(dir.parent().unwrap()).unwrap();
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
        let dir = temp_dir("ext-wins");
        touch(&dir.join("snes/Pocket (USA).gba"));
        let guess = systems_in(&dir);
        assert_eq!(guess.systems.len(), 1);
        assert_eq!(guess.systems[0].system, System::GameBoyAdvance);
        fs::remove_dir_all(&dir).unwrap();
    }
}
