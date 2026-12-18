//! Planning and writing the output folder.
//!
//! Layout, like Batocera's and Knulli's `userdata` folder: games in
//! `<out>/roms/<system>/<DAT name>.<ext>` (e.g. `roms/snes/`), BIOS files in
//! `<out>/bios/` (`clean`: every one, in a folder per system; `1g1r`: only
//! where an emulator reads them, see [`bios`]), and (`clean` only) input
//! files whose content is not in the output in `<out>/leftovers/` (see
//! [`plan_leftovers`]). All naming decisions live here, so export profiles
//! can be added later without touching the rest of the engine.
//!
//! Rules: the output folder must not be inside the input folder (or the
//! other way around), and it must be empty, not exist, or hold an earlier
//! run of the same plan (see [`check_output`]). Files are always plain
//! copies, nothing in the output is ever deleted or replaced (except
//! momrom's own reports), and with `--report-only` the reports are the only
//! files written.
//!
//! Use it in these steps:
//!
//! 1. [`check_folders`], before any other work, also with `--report-only`.
//! 2. [`plan_clean`] or [`plan_1g1r`]: what would be copied where, and which
//!    versions were filtered out. Nothing is written.
//! 3. For `clean`, optionally [`plan_leftovers`]: add the input files that
//!    go to `leftovers/`.
//! 4. [`check_output`]: whether the output folder fits the plan, and which
//!    planned files an earlier run already wrote, also with `--report-only`.
//! 5. [`space`]: whether the output's disk has room for the rest of the
//!    plan, also with `--report-only`. With `--report-only`, only
//!    [`write_reports`] follows.
//! 6. [`write`]: perform the plan. It checks the folders again first, skips
//!    what is already there, and stops at the first copy that does not fit
//!    on the disk. Then [`write_reports`].
//! 7. [`outcomes`] and [`write_reports`]: what happened to every DAT entry
//!    and to every input file, written as CSV files ([`REPORTS`]) in the
//!    root of the output folder.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};

use sha1::Digest as _;

use crate::dat::{Dat, Game, GameId, Rom, System};
use crate::matching::{FileId, FoundGame, MatchReport};
use crate::scan::{self, HeaderKind, ProblemReason, ScanReport, Source};
use crate::select::{Exclusion, Filter, GroupChoice};

mod bios;
mod leftovers;
mod report;
mod resume;

pub use bios::{device_names, is_drive_firmware, standard_name};
pub use resume::{Existing, Misfit, MisfitFile, check_output};

pub use leftovers::{Kept, LeftoverCopy, LeftoverFailure, SkippedLeftover, plan_leftovers};

/// The extension of the files that follow a disc: LibCrypt subchannel
/// data, which emulators need next to the disc, under the disc's name.
pub const FOLLOWER_EXTENSION: &str = "sbi";
pub use report::{
    BIOS_REPORT, CUE_NOT_WRITTEN, DIFFERS, FILES_REPORT, Failure, GAMES_REPORT, INCOMPLETE_REPORT,
    NO_STANDARD_NAME, NOT_FOUND, NOT_NEEDED, Outcome, REPORTS, Status, Totals, outcomes,
    write_reports,
};

/// The root folder for games, with one folder per system.
pub const ROMS_FOLDER: &str = "roms";
/// The root folder for BIOS files: in `clean` with one folder per system,
/// under the names emulators look for or under their DAT names (see
/// [`standard_name`]); in `1g1r` where emulators read them (see
/// [`device_names`]).
pub const BIOS_FOLDER: &str = "bios";
/// The root folder for input files whose content is not in the output.
pub const LEFTOVERS_FOLDER: &str = "leftovers";

/// Why the input and output folders cannot be used. Checked before any
/// other work.
#[derive(Debug, thiserror::Error)]
pub enum FolderError {
    #[error("cannot read {}: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("the output {} is a file, not a folder. Choose a new folder.", path.display())]
    NotAFolder { path: PathBuf },
    /// The output folder holds files that this run would not write, or
    /// with other content, so it is not an earlier run of the same plan.
    #[error(
        "the output folder {} holds {} that this run would not write, so it cannot continue there. momrom never overwrites or deletes files other than its own reports; choose a new folder, or move {} out of this one.",
        path.display(),
        if files.len() == 1 { "a file".to_string() } else { format!("{} files", files.len()) },
        if files.len() == 1 { "it" } else { "them" }
    )]
    DoesNotFit {
        path: PathBuf,
        files: Vec<MisfitFile>,
    },
    #[error(
        "the input and output are the same folder ({}). momrom never changes your files; choose a new, empty output folder.",
        path.display()
    )]
    Same { path: PathBuf },
    #[error(
        "the output folder {} is inside the input folder {}, so a later run would scan its own copies. Choose an output folder outside the input.",
        output.display(),
        input.display()
    )]
    OutputInsideInput { input: PathBuf, output: PathBuf },
    #[error(
        "the input folder {} is inside the output folder {}. Choose an output folder that is not around the input.",
        input.display(),
        output.display()
    )]
    InputInsideOutput { input: PathBuf, output: PathBuf },
    /// The disk filled up while writing. Copying stopped there; what was
    /// copied stays, and the copy that did not fit was removed.
    #[error(
        "the disk with the output folder {} is full. Copying stopped after {copied} file(s); free up space and run the same command again to continue.",
        path.display()
    )]
    DiskFull { path: PathBuf, copied: usize },
}

/// Check that `output` can be written to, before reading DATs or scanning.
///
/// - `output` must be a folder or not exist. Whether what it holds fits the
///   run is checked once the plan is made, by [`check_output`].
/// - Neither folder may be inside the other, compared after resolving links
///   and `..`, so a later run never scans its own copies.
///
/// Nothing is created or changed.
pub fn check_folders(input: &Path, output: &Path) -> Result<(), FolderError> {
    let io_err = |path: &Path| {
        let path = path.to_path_buf();
        move |source| FolderError::Io { path, source }
    };
    let input_real = fs::canonicalize(input).map_err(io_err(input))?;
    let output_real = resolve(output).map_err(io_err(output))?;

    if input_real == output_real {
        return Err(FolderError::Same { path: input_real });
    }
    if output_real.starts_with(&input_real) {
        return Err(FolderError::OutputInsideInput {
            input: input_real,
            output: output_real,
        });
    }
    if input_real.starts_with(&output_real) {
        return Err(FolderError::InputInsideOutput {
            input: input_real,
            output: output_real,
        });
    }

    match fs::metadata(output) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(io_err(output)(e)),
        Ok(meta) if !meta.is_dir() => Err(FolderError::NotAFolder {
            path: output.to_path_buf(),
        }),
        Ok(_) => Ok(()),
    }
}

/// The real path of `path`, which may not exist yet: the longest existing
/// ancestor is resolved, and the rest is added without following anything.
pub(crate) fn resolve(path: &Path) -> io::Result<PathBuf> {
    let absolute = std::path::absolute(path)?;
    let mut rest = Vec::new();
    let mut existing = absolute.as_path();
    loop {
        match fs::canonicalize(existing) {
            Ok(mut real) => {
                for c in rest.iter().rev() {
                    match c {
                        Component::ParentDir => {
                            real.pop();
                        }
                        Component::Normal(name) => real.push(name),
                        _ => {}
                    }
                }
                return Ok(real);
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let Some(parent) = existing.parent() else {
                    return Err(e);
                };
                rest.extend(existing.components().next_back());
                existing = parent;
            }
            Err(e) => return Err(e),
        }
    }
}

/// One file to copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedCopy {
    /// The scanned file it is copied from.
    pub file: FileId,
    /// Where the file is read from.
    pub source: Source,
    /// Size, CRC32 and SHA1 of the source when it was scanned (or as the
    /// checksum cache remembers it). The data is checked against them
    /// before it is written, so a file that changed since is not copied.
    pub size: u64,
    pub crc32: u32,
    pub sha1: [u8; 20],
    /// Where it goes, relative to the output folder.
    pub dest: PathBuf,
    /// Index into the DATs the plan was made from.
    pub dat: usize,
    pub game: GameId,
    /// Index into [`crate::dat::Game::roms`].
    pub rom: usize,
    /// What is written: the file as it is, or what it holds.
    pub kind: CopyKind,
}

/// What a [`PlannedCopy`] writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyKind {
    /// The file, byte for byte.
    AsIs,
    /// The disc image an ECM file holds, decoded, since emulators cannot
    /// read ECM. The size and hashes of the copy are those of the image,
    /// which the DAT lists, so it is checked like any other copy.
    EcmImage,
    /// The disc image a ZSO file holds, decoded, since front ends do not
    /// all read ZSO. Checked like [`CopyKind::EcmImage`].
    ZsoImage,
}

/// A found version that the filter left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExcludedGame {
    pub dat: usize,
    pub game: GameId,
    pub reason: Exclusion,
}

/// A ROM that could not be given a place in the output. With real No-Intro
/// DATs this should not happen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedRom {
    pub dat: usize,
    pub game: GameId,
    pub rom: usize,
    pub reason: SkipReason,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SkipReason {
    /// The DAT name is not a plain file name, e.g. it contains `/`.
    #[error("the name in the DAT is not a safe file name")]
    UnsafeName,
    /// Another ROM already goes to the same place (names compared without
    /// regard to case, for case-insensitive file systems).
    #[error("another file already goes to {}", .0.display())]
    NameTaken(PathBuf),
}

impl SkipReason {
    /// A short fixed string for reports; see [`ProblemReason::kind`].
    pub fn kind(&self) -> &'static str {
        match self {
            SkipReason::UnsafeName => "unsafe name",
            SkipReason::NameTaken(_) => "name taken",
        }
    }
}

/// A found version that `1g1r` did not pick, because another version of
/// the same game ranks higher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotChosen {
    pub dat: usize,
    pub game: GameId,
    /// The version that was picked instead.
    pub chosen: GameId,
}

/// A file momrom writes itself rather than copies: a cue sheet checked
/// against the DAT, or a playlist (`.m3u`) for a game on several discs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneratedFile {
    /// Where it goes, relative to the output folder.
    pub dest: PathBuf,
    pub content: Vec<u8>,
    /// Index into the DATs the plan was made from.
    pub dat: usize,
    pub game: GameId,
    /// The ROM it stands for (a cue sheet), or `None` for a playlist.
    pub rom: Option<usize>,
}

/// A file momrom could not write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneratedFailure {
    pub file: GeneratedFile,
    pub error: CopyError,
}

/// What [`write`] would do. Made by [`plan_clean`] or [`plan_1g1r`].
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Plan {
    /// Files to copy, in DAT order, games before BIOS.
    pub copies: Vec<PlannedCopy>,
    /// Files momrom writes itself: cue sheets and playlists, in DAT order.
    pub generated: Vec<GeneratedFile>,
    /// Input files that are not in the DATs but go with a disc that is
    /// copied: a `.sbi` file with the same name as a file of the disc. They
    /// are copied as they are, under the disc's name.
    pub followers: Vec<LeftoverCopy>,
    /// Found versions that were filtered out, in DAT order.
    pub excluded: Vec<ExcludedGame>,
    /// Found versions that lost to a better one (`1g1r` only).
    pub not_chosen: Vec<NotChosen>,
    /// ROMs that were found but cannot be placed.
    pub skipped: Vec<SkippedRom>,
    /// Input files to copy to [`LEFTOVERS_FOLDER`], sorted by destination.
    /// Empty unless [`plan_leftovers`] added them.
    pub leftovers: Vec<LeftoverCopy>,
    /// Input files that should go to [`LEFTOVERS_FOLDER`] but cannot.
    pub leftovers_skipped: Vec<SkippedLeftover>,
    /// The plan was made from DATs cut down to a game list (`1g1r
    /// --games`, see [`crate::game_list`]), so a file that matches nothing
    /// may be a ROM of a game that is not on the list: the reports say
    /// [`report::NOT_ON_LIST`] instead of [`report::NOT_IN_DATS`].
    pub game_list: bool,
}

impl Plan {
    /// Total bytes to copy.
    pub fn bytes(&self) -> u64 {
        let mut dests = HashSet::new();
        self.copies
            .iter()
            .filter(|c| dests.insert(&c.dest))
            .map(|c| c.size)
            .sum()
    }

    /// Number of files to copy. The tracks of a CHD are one file.
    pub fn files(&self) -> usize {
        self.copies
            .iter()
            .map(|c| &c.dest)
            .collect::<HashSet<_>>()
            .len()
    }

    /// Total bytes to copy to [`LEFTOVERS_FOLDER`].
    pub fn leftovers_bytes(&self) -> u64 {
        self.leftovers.iter().map(|c| c.size).sum()
    }
}

/// Plan `clean`: every found ROM of every allowed version, and every found
/// BIOS. BIOS entries are never filtered.
///
/// `dats`, `scan` and `matched` must belong together, as passed to
/// [`crate::matching::match_files`]. Every found ROM of a game is copied;
/// the ROMs of a game are alternatives (see
/// [`FoundGame::missing_variants`]), so any one of them is enough.
pub fn plan_clean(dats: &[Dat], scan: &ScanReport, matched: &MatchReport, filter: &Filter) -> Plan {
    let mut plan = Plan::default();
    let mut taken = HashSet::new();
    let followers = Followers::new(matched);
    let mut add_game = |plan: &mut Plan, found: &FoundGame, one_variant: bool| {
        let layout = Layout::Keep;
        add_game(
            plan,
            &mut taken,
            dats,
            scan,
            &followers,
            found,
            one_variant,
            layout,
        );
    };
    for found in &matched.games {
        let game = dats[found.dat].game(found.game);
        if let Some(reason) = filter.check_found(game, found) {
            plan.excluded.push(ExcludedGame {
                dat: found.dat,
                game: found.game,
                reason,
            });
            continue;
        }
        add_game(&mut plan, found, false);
    }
    add_bios(&mut plan, &mut add_game, dats, matched, None);
    plan
}

/// Plan `1g1r` from [`crate::select::select`]: one found ROM of each
/// chosen version (the first in the DAT, since the ROMs of a game are
/// variants), and the found BIOS files an emulator reads, where it reads
/// them (see [`add_bios`]), so the output can be copied onto a device as it
/// is.
///
/// `dats`, `scan` and `matched` must belong together, as for
/// [`plan_clean`], and `choices` must come from the same `matched`.
pub fn plan_1g1r(
    dats: &[Dat],
    scan: &ScanReport,
    matched: &MatchReport,
    choices: &[GroupChoice],
) -> Plan {
    let found: BTreeMap<(usize, GameId), &FoundGame> =
        matched.games.iter().map(|g| ((g.dat, g.game), g)).collect();
    let mut plan = Plan::default();
    let mut taken = HashSet::new();
    let followers = Followers::new(matched);
    let mut add_game = |plan: &mut Plan, found: &FoundGame, one_variant: bool| {
        let layout = Layout::Device;
        add_game(
            plan,
            &mut taken,
            dats,
            scan,
            &followers,
            found,
            one_variant,
            layout,
        );
    };
    let mut excluded = Vec::new();
    let mut not_chosen = Vec::new();
    let mut systems = HashSet::new();
    for c in choices {
        if let Some(chosen) = c.chosen
            && let Some(f) = found.get(&(c.dat, chosen))
        {
            add_game(&mut plan, f, true);
            systems.insert(dats[c.dat].system);
        }
        excluded.extend(c.left_out.iter().map(|(game, reason)| ExcludedGame {
            dat: c.dat,
            game: *game,
            reason: reason.clone(),
        }));
        if let Some(chosen) = c.chosen {
            not_chosen.extend(c.not_chosen.iter().map(|&game| NotChosen {
                dat: c.dat,
                game,
                chosen,
            }));
        }
    }
    add_bios(&mut plan, &mut add_game, dats, matched, Some(&systems));
    excluded.append(&mut plan.excluded);
    excluded.sort_by_key(|e| (e.dat, e.game));
    not_chosen.sort_by_key(|n| (n.dat, n.game));
    plan.excluded = excluded;
    plan.not_chosen = not_chosen;
    plan
}

/// How `bios/` is laid out (see [`bios`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Layout {
    /// `clean`: every BIOS, in a folder for its system.
    Keep,
    /// `1g1r`: only where an emulator reads it, as Batocera and Knulli lay
    /// `bios/` out.
    Device,
}

/// Plan the found BIOS entries (see [`bios`]). `clean` copies every one
/// (`systems` is `None`), in its system's folder. `1g1r` copies those for
/// the `systems` it copies games of (see [`bios::system_of`]), and leaves
/// the others out ([`Exclusion::NoGamesOfSystem`]); of those, it copies
/// only the ones an emulator reads (see [`device_bios_paths`]) and leaves
/// the rest out too ([`Exclusion::NoStandardName`]). Regions, languages and
/// types never filter a BIOS.
fn add_bios(
    plan: &mut Plan,
    add_game: &mut impl FnMut(&mut Plan, &FoundGame, bool),
    dats: &[Dat],
    matched: &MatchReport,
    systems: Option<&HashSet<System>>,
) {
    for found in &matched.bios {
        let dat = &dats[found.dat];
        let game = dat.game(found.game);
        let reason = match systems {
            None => None,
            Some(s) if !s.contains(&bios::system_of(dat, game)) => Some(Exclusion::NoGamesOfSystem),
            Some(_) if !emulator_reads(dat, game) => Some(Exclusion::NoStandardName),
            Some(_) => None,
        };
        match reason {
            None => add_game(plan, found, false),
            Some(reason) => plan.excluded.push(ExcludedGame {
                dat: found.dat,
                game: found.game,
                reason,
            }),
        }
    }
}

/// Whether an emulator reads the BIOS entry `game` of `dat` from where
/// `1g1r` would put it: a rule gives it a name, or its system's emulator
/// reads every file in its folder (but never a disc drive's firmware).
fn emulator_reads(dat: &Dat, game: &Game) -> bool {
    !device_names(dat, game).is_empty() || in_bios_folder(dat, game)
}

/// Whether `1g1r` copies the BIOS entry `game` of `dat`, which no rule
/// names, into its system's folder, because the system's emulator reads
/// every console BIOS there.
fn in_bios_folder(dat: &Dat, game: &Game) -> bool {
    bios::system_of(dat, game).info().bios_folder && !bios::is_drive_firmware(game)
}

/// Where `1g1r` copies a ROM of the BIOS entry `game`, relative to the
/// output folder, as Batocera and Knulli read `bios/`: under each name a
/// rule gives it (`bios/gba_bios.bin`, `bios/GC/USA/IPL.bin`), otherwise,
/// for a system whose emulator reads its whole folder, under its own name
/// there (`bios/ps2/<ROM name>`). Empty if an emulator would not read it
/// anywhere; `None` if a name is not a plain file name.
fn device_bios_paths(dat: &Dat, game: &Game, rom: &Rom) -> Option<Vec<PathBuf>> {
    let names = device_names(dat, game);
    if !names.is_empty() {
        return names
            .iter()
            .map(|name| {
                let mut path = PathBuf::from(BIOS_FOLDER);
                for part in name.split('/') {
                    path.push(safe_name(part)?);
                }
                Some(path)
            })
            .collect();
    }
    let system = bios::system_of(dat, game);
    if !in_bios_folder(dat, game) {
        return Some(Vec::new());
    }
    let path = Path::new(BIOS_FOLDER)
        .join(folder_of(system))
        .join(safe_name(&rom.name)?);
    Some(vec![path])
}

/// Input files that may follow a disc (see [`Plan::followers`]): every
/// unrecognized `.sbi` file, by its name without the extension.
struct Followers {
    by_stem: BTreeMap<String, (Kept, u64)>,
}

impl Followers {
    fn new(matched: &MatchReport) -> Followers {
        let mut by_stem = BTreeMap::new();
        for u in &matched.unknown {
            let (stem, ext) = stem_key(&u.source);
            if ext.eq_ignore_ascii_case(FOLLOWER_EXTENSION) {
                let kept = match &u.source {
                    Source::Loose { path } => Kept::File(path.clone()),
                    Source::Archived {
                        archive,
                        format,
                        entry,
                    } => Kept::Entry {
                        archive: archive.clone(),
                        format: *format,
                        entry: entry.clone(),
                    },
                };
                by_stem.entry(stem).or_insert((kept, u.size));
            }
        }
        Followers { by_stem }
    }

    /// The follower next to `source` with the same name, if there is one.
    /// `game.bin.ecm` counts as `game.bin`.
    fn of(&self, source: &Source) -> Option<&(Kept, u64)> {
        let (mut stem, ext) = stem_key(source);
        if ext.eq_ignore_ascii_case("ecm")
            && let Some((inner, e)) = stem.rsplit_once('.')
            && !e.contains(['/', '\\', '\0'])
        {
            stem = inner.to_string();
        }
        self.by_stem.get(&stem)
    }
}

/// Where a file is, without its extension and in lower case, and the
/// extension: `dir/Game.bin` -> (`dir/game`, `bin`). For an archive entry,
/// the archive and the entry name.
fn stem_key(source: &Source) -> (String, String) {
    let split = |name: &str| match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && !ext.contains(['/', '\\']) => {
            (stem.to_string(), ext.to_string())
        }
        _ => (name.to_string(), String::new()),
    };
    match source {
        // A CHD is one file on disk, whichever track this is.
        Source::Loose { path }
        | Source::Archived {
            archive: path,
            format: scan::ArchiveFormat::Chd,
            ..
        } => {
            let (stem, ext) = split(&path.to_string_lossy());
            (stem.to_lowercase(), ext)
        }
        Source::Archived { archive, entry, .. } => {
            let (stem, ext) = split(entry);
            (
                format!("{}\0{}", archive.to_string_lossy(), stem).to_lowercase(),
                ext,
            )
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn add_game(
    plan: &mut Plan,
    taken: &mut HashSet<String>,
    dats: &[Dat],
    scan: &ScanReport,
    followers: &Followers,
    found: &FoundGame,
    one_variant: bool,
    layout: Layout,
) {
    let dat = &dats[found.dat];
    let game = dat.game(found.game);
    // The ROMs of a cartridge game are variants, and any one is the whole
    // game. 1g1r keeps one: the first in the DAT. The files of a disc game
    // are parts, and all of them are copied.
    let one_variant = one_variant && !dat.system.is_disc();
    let first = found.roms.iter().map(|m| m.rom).min();
    // Discs whose tracks all come from one CHD: the CHD is copied whole, as
    // `<disc name>.chd`, and each track's copy is that file.
    let mut in_chd: BTreeMap<usize, (PathBuf, PathBuf)> = BTreeMap::new();
    for disc in &game.discs {
        let (Some(chd), Some(folder), Some(name)) = (
            crate::matching::chd_of_disc(game, disc, &found.roms, scan),
            game_folder(dat, game),
            safe_name(&disc.name),
        ) else {
            continue;
        };
        let dest = folder.join(format!("{name}.chd"));
        for r in disc.roms.clone() {
            in_chd.insert(r, (chd.to_path_buf(), dest.clone()));
        }
    }
    // Where each ROM of the game went, for the playlist.
    let mut placed: BTreeMap<usize, PathBuf> = BTreeMap::new();
    for m in &found.roms {
        if one_variant && Some(m.rom) != first {
            continue;
        }
        // The same ROM in another form (Nintendo DS, both DATs): only one
        // form is copied, the one the DAT this was read along with lists.
        if game.roms[m.rom]
            .other_form_of
            .is_some_and(|of| found.roms.iter().any(|f| f.rom == of))
        {
            continue;
        }
        let skip = |reason| SkippedRom {
            dat: found.dat,
            game: found.game,
            rom: m.rom,
            reason,
        };
        let file = &scan.files[m.chosen.file.0];
        if let (Some((chd, dest)), Some(whole)) = (in_chd.get(&m.rom), file.container) {
            // Every track goes to the same file, which is written once.
            let first_track = !placed.values().any(|p| p == dest);
            if first_track && !taken.insert(dest.to_string_lossy().to_lowercase()) {
                plan.skipped.push(skip(SkipReason::NameTaken(dest.clone())));
                continue;
            }
            placed.insert(m.rom, dest.clone());
            plan.copies.push(PlannedCopy {
                file: m.chosen.file,
                source: Source::Loose { path: chd.clone() },
                size: whole.size,
                crc32: whole.crc32,
                sha1: whole.sha1,
                dest: dest.clone(),
                dat: found.dat,
                game: found.game,
                rom: m.rom,
                kind: CopyKind::AsIs,
            });
            continue;
        }
        // A cue sheet of a disc copied as a CHD is not needed: the CHD
        // holds what it says, and an emulator would list both.
        if in_chd.contains_key(&m.rom) {
            continue;
        }
        let format = file_format(dat, file, m.chosen.header);
        let dests = if game.is_bios && layout == Layout::Device {
            device_bios_paths(dat, game, &game.roms[m.rom])
        } else {
            rom_path(dat, game, &game.roms[m.rom], format).map(|d| vec![d])
        };
        let Some(dests) = dests else {
            plan.skipped.push(skip(SkipReason::UnsafeName));
            continue;
        };
        // An ECM or ZSO file is copied as the image it holds.
        let decoded = |k| {
            file.headerless
                .iter()
                .find(|h| h.header == k && m.chosen.header == Some(k))
        };
        let (kind, hashes) = match (decoded(HeaderKind::Ecm), decoded(HeaderKind::Zso)) {
            (Some(h), _) => (CopyKind::EcmImage, h.hashes),
            (_, Some(h)) => (CopyKind::ZsoImage, h.hashes),
            _ => (CopyKind::AsIs, file.hashes),
        };
        // A BIOS can go to more than one place in `1g1r`, where emulators
        // want the same file in several folders.
        for dest in dests {
            if !taken.insert(dest.to_string_lossy().to_lowercase()) {
                plan.skipped.push(skip(SkipReason::NameTaken(dest)));
                continue;
            }
            placed.insert(m.rom, dest.clone());
            plan.copies.push(PlannedCopy {
                file: m.chosen.file,
                source: file.source.clone(),
                size: hashes.size,
                crc32: hashes.crc32,
                sha1: hashes.sha1,
                dest,
                dat: found.dat,
                game: found.game,
                rom: m.rom,
                kind,
            });
        }
    }
    if !dat.system.is_disc() {
        return;
    }
    // `clean` keeps a disc found both uncompressed and in a compressed form
    // emulators read both ways: the uncompressed files, chosen above, and
    // next to them a CSO, as `<disc name>.cso`, and a CHD, whole, as
    // `<disc name>.chd`.
    if layout == Layout::Keep {
        for m in &found.roms {
            if m.chosen.header == Some(HeaderKind::Cso) {
                continue;
            }
            let Some(cso) = m
                .duplicates
                .iter()
                .find(|f| f.header == Some(HeaderKind::Cso))
            else {
                continue;
            };
            let file = &scan.files[cso.file.0];
            let Some(dest) = rom_path(dat, game, &game.roms[m.rom], Some(HeaderKind::Cso)) else {
                continue;
            };
            if !taken.insert(dest.to_string_lossy().to_lowercase()) {
                continue;
            }
            plan.copies.push(PlannedCopy {
                file: cso.file,
                source: file.source.clone(),
                size: file.hashes.size,
                crc32: file.hashes.crc32,
                sha1: file.hashes.sha1,
                dest,
                dat: found.dat,
                game: found.game,
                rom: m.rom,
                kind: CopyKind::AsIs,
            });
        }
        for disc in &game.discs {
            if disc.roms.clone().any(|r| in_chd.contains_key(&r)) {
                continue;
            }
            let (Some((chd, entries)), Some(folder), Some(name)) = (
                crate::matching::whole_chd(game, disc, &found.roms, scan),
                game_folder(dat, game),
                safe_name(&disc.name),
            ) else {
                continue;
            };
            let dest = folder.join(format!("{name}.chd"));
            if !taken.insert(dest.to_string_lossy().to_lowercase()) {
                continue;
            }
            for (rom, f) in entries {
                let Some(whole) = scan.files[f.file.0].container else {
                    continue;
                };
                plan.copies.push(PlannedCopy {
                    file: f.file,
                    source: Source::Loose {
                        path: chd.to_path_buf(),
                    },
                    size: whole.size,
                    crc32: whole.crc32,
                    sha1: whole.sha1,
                    dest: dest.clone(),
                    dat: found.dat,
                    game: found.game,
                    rom,
                    kind: CopyKind::AsIs,
                });
            }
        }
    }

    // Cue sheets momrom writes itself, because the user has none that
    // matches the DAT.
    for &r in &found.generated {
        let rom = &game.roms[r];
        let Some(content) = &rom.generated else {
            continue;
        };
        let skip = |reason| SkippedRom {
            dat: found.dat,
            game: found.game,
            rom: r,
            reason,
        };
        let Some(dest) = rom_path(dat, game, rom, None) else {
            plan.skipped.push(skip(SkipReason::UnsafeName));
            continue;
        };
        if !taken.insert(dest.to_string_lossy().to_lowercase()) {
            plan.skipped.push(skip(SkipReason::NameTaken(dest)));
            continue;
        }
        placed.insert(r, dest.clone());
        plan.generated.push(GeneratedFile {
            dest,
            content: content.clone(),
            dat: found.dat,
            game: found.game,
            rom: Some(r),
        });
    }

    // A `.sbi` file next to a file of a disc goes with it, under the
    // disc's name, since emulators look for it there. It holds LibCrypt
    // data, a PlayStation copy protection.
    let discs = if dat.system == System::PlayStation {
        &game.discs[..]
    } else {
        &[]
    };
    for disc in discs {
        let follower = found
            .roms
            .iter()
            .filter(|m| disc.roms.contains(&m.rom) && placed.contains_key(&m.rom))
            .find_map(|m| followers.of(&scan.files[m.chosen.file.0].source));
        let (Some((from, size)), Some(dest)) = (follower, game_folder(dat, game)) else {
            continue;
        };
        let Some(name) = safe_name(&disc.name) else {
            continue;
        };
        let dest = dest.join(format!("{name}.{FOLLOWER_EXTENSION}"));
        if taken.insert(dest.to_string_lossy().to_lowercase()) {
            plan.followers.push(LeftoverCopy {
                from: from.clone(),
                dest,
                size: *size,
            });
        }
    }

    // A game on several discs gets a playlist inside its folder, listing
    // the discs in order: the cue sheet of each, or its only file. Systems
    // without game folders get none: their emulators do not change discs
    // from a playlist.
    if game.discs.len() < 2 || found.incomplete || !dat.system.has_game_folders() {
        return;
    }
    let mut lines = String::new();
    for disc in &game.discs {
        let main = disc
            .roms
            .clone()
            .find(|&r| game.roms[r].name.to_ascii_lowercase().ends_with(".cue"))
            .or_else(|| (disc.roms.len() == 1).then_some(disc.roms.start));
        // A disc copied as a CHD is that one file.
        let chd = disc
            .roms
            .clone()
            .find_map(|r| in_chd.get(&r).map(|(_, d)| d))
            .filter(|d| placed.values().any(|p| p == *d));
        let Some(file) = chd.or_else(|| main.and_then(|r| placed.get(&r))) else {
            return;
        };
        // The playlist sits in the game folder next to the discs, so
        // each line is a plain file name: Batocera then shows the game
        // once, without its discs (a playlist one level up shows both).
        let Some(name) = file.file_name() else {
            return;
        };
        lines.push_str(&format!("{}\n", name.to_string_lossy()));
    }
    let Some(folder) = game_folder(dat, game) else {
        return;
    };
    let Some(game_name) = folder.file_name() else {
        return;
    };
    let mut file_name = game_name.to_os_string();
    file_name.push(".m3u");
    let dest = folder.join(file_name);
    if taken.insert(dest.to_string_lossy().to_lowercase()) {
        plan.generated.push(GeneratedFile {
            dest,
            content: lines.into_bytes(),
            dat: found.dat,
            game: found.game,
            rom: None,
        });
    }
}

/// The folder of a game on a disc-based system:
/// `roms/<system>/<game name>`, or the system folder itself for a system
/// whose discs are one file each (`roms/psp`, see
/// [`System::has_game_folders`]). `None` if the name is not a safe file
/// name.
fn game_folder(dat: &Dat, game: &Game) -> Option<PathBuf> {
    let system = Path::new(ROMS_FOLDER).join(system_folder(dat));
    if !dat.system.has_game_folders() {
        return Some(system);
    }
    let name = safe_name(&game.name)?;
    Some(system.join(name))
}

/// The format of a file, for [`rom_path`]: the copier header or byte order
/// the file has, whichever hashes matched the DAT. A file with an iNES
/// header matches the `(Headered)` NES DAT with its own hashes, and a
/// Nintendo 64 file can match the `(ByteSwapped)` DAT in any byte order
/// (issue #21), so the match alone does not say.
fn file_format(
    dat: &Dat,
    file: &crate::scan::ScannedFile,
    matched: Option<HeaderKind>,
) -> Option<HeaderKind> {
    let has = |k: HeaderKind| file.headerless.iter().any(|h| h.header == k);
    match dat.system {
        System::Nintendo64 => crate::scan::n64_order(&file.headerless),
        System::Nes if matched.is_none() && has(HeaderKind::Ines) => Some(HeaderKind::Ines),
        _ => matched,
    }
}

/// Where a ROM goes, relative to the output folder: `roms/<system>/<ROM name>`.
/// A BIOS entry goes, as `clean` lays it out, in its system's folder below
/// `bios/` (`1g1r` puts it where emulators read it, see [`device_names`]), under the name emulators
/// look for when a rule picks it (`bios/gba/gba_bios.bin`, see
/// [`standard_name`]), and otherwise under its own name,
/// `bios/<system>/<ROM name>`. The ROMs of a cartridge
/// game are alternatives, so they go side by side without a game folder.
/// The files of a disc game are parts, so they go in a folder named after
/// the game: `roms/<system>/<game name>/<ROM name>`. A PSP disc is one
/// file, so it needs no folder: `roms/psp/<ROM name>`.
///
/// `header` is the copier header of the file being copied, if it has one.
/// The content is never changed, so the extension follows the file's real
/// format: a file with an iNES header always gets `.nes`, even where the
/// DAT names the headerless ROM otherwise (e.g. `.unh`), and an interleaved
/// Mega Drive file gets `.smd`, so emulators read it correctly. A Nintendo
/// 64 file gets the extension of its byte order (`.z64` when `header` is
/// `None`).
///
/// `None` if a name from the DAT is not a plain file name.
pub fn rom_path(dat: &Dat, game: &Game, rom: &Rom, header: Option<HeaderKind>) -> Option<PathBuf> {
    let root = if game.is_bios {
        BIOS_FOLDER
    } else {
        ROMS_FOLDER
    };
    let mut path = Path::new(root).join(system_folder(dat));
    if dat.system.is_disc() && !game.is_bios {
        path = game_folder(dat, game)?;
    }
    if game.is_bios
        && let Some(standard) = standard_name(dat, game)
    {
        path.push(safe_name(standard)?);
        return Some(path);
    }
    let name = safe_name(&rom.name)?;
    let name = match header {
        Some(HeaderKind::Ines) => with_extension(name, "nes"),
        Some(HeaderKind::Smd) => with_extension(name, "smd"),
        Some(HeaderKind::N64ByteSwapped) => with_extension(name, "v64"),
        Some(HeaderKind::N64LittleEndian) => with_extension(name, "n64"),
        Some(HeaderKind::Cso) => with_extension(name, "cso"),
        None if dat.system == System::Nintendo64 => with_extension(name, "z64"),
        _ => name.to_string(),
    };
    path.push(name);
    Some(path)
}

/// `name` with its extension set to `ext`. An extension already equal to
/// `ext` (case-insensitively) is kept. Only a short alphanumeric ending
/// counts as an extension, so `A (Rev 1.1)` gets `.nes` added.
fn with_extension(name: &str, ext: &str) -> String {
    let is_ext =
        |e: &str| (1..=4).contains(&e.len()) && e.chars().all(|c| c.is_ascii_alphanumeric());
    match name.rsplit_once('.') {
        Some((_, e)) if e.eq_ignore_ascii_case(ext) => name.to_string(),
        Some((stem, e)) if !stem.is_empty() && is_ext(e) => format!("{stem}.{ext}"),
        _ => format!("{name}.{ext}"),
    }
}

/// The folder for a system, named as Knulli (and Batocera) name their ROM
/// folders, e.g. `snes` or `megadrive`.
pub fn system_folder(dat: &Dat) -> &'static str {
    folder_of(dat.system)
}

/// The folder a system's games go in, under `roms/`: Batocera's (and
/// Knulli's) name, from the system table.
pub fn folder_of(system: System) -> &'static str {
    system.info().folder
}

/// `name` if it is a single, plain file name that is valid on Windows,
/// macOS and Linux.
fn safe_name(name: &str) -> Option<&str> {
    let bad_char = |c: char| c.is_control() || r#"/\<>:"|?*"#.contains(c);
    let ok = !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains(bad_char)
        && !name.ends_with([' ', '.'])
        && !is_reserved_on_windows(name);
    ok.then_some(name)
}

/// Names Windows keeps for devices, with or without an extension:
/// `CON`, `nul.txt`, `COM1`, ...
fn is_reserved_on_windows(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    let upper = stem.to_ascii_uppercase();
    matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((upper.starts_with("COM") || upper.starts_with("LPT"))
            && upper.len() == 4
            && upper.as_bytes()[3].is_ascii_digit())
}

/// Why a file could not be copied. The rest are still copied.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CopyError {
    #[error("{0}")]
    Read(ProblemReason),
    #[error("the file has changed since it was checked")]
    Changed,
    #[error("a file with this name already exists in the output folder")]
    Exists,
    /// An archive entry held more data than the archive says, or a file
    /// grew since it was scanned. Copying stops at the expected size.
    #[error("the file is larger than expected")]
    TooLarge,
    /// Not a regular file (a pipe, device or socket), so it is not copied.
    #[error("not a regular file (a pipe, device or socket)")]
    NotAFile,
    #[error("could not write the copy: {0}")]
    Write(String),
    /// The output's disk is full. [`write`] stops at the first one.
    #[error("the disk is full")]
    DiskFull,
}

impl CopyError {
    /// A write error: [`CopyError::DiskFull`] if the disk is full.
    fn write(e: io::Error) -> CopyError {
        if e.kind() == io::ErrorKind::StorageFull {
            CopyError::DiskFull
        } else {
            CopyError::Write(e.to_string())
        }
    }

    /// A short fixed string for reports; see [`ProblemReason::kind`].
    pub fn kind(&self) -> &'static str {
        match self {
            CopyError::Read(p) => p.kind(),
            CopyError::Changed => "file changed",
            CopyError::Exists => "already exists",
            CopyError::TooLarge => "larger than expected",
            CopyError::NotAFile => "not a regular file",
            CopyError::Write(_) => "write error",
            CopyError::DiskFull => "disk full",
        }
    }
}

/// A copy that failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyFailure {
    pub copy: PlannedCopy,
    pub error: CopyError,
}

/// Reported to the callback while writing.
#[derive(Debug, Clone, Copy)]
pub enum WriteEvent<'a> {
    /// A file was copied (or failed); this many of the plan's copies are done.
    Progress {
        copy: &'a PlannedCopy,
        done: usize,
        total: usize,
    },
    /// A file was copied to [`LEFTOVERS_FOLDER`] (or failed). These come after
    /// all `Progress` events.
    Leftover {
        copy: &'a LeftoverCopy,
        done: usize,
        total: usize,
    },
}

/// The result of [`write`].
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct WriteReport {
    /// Number of files copied. The tracks of a CHD are one file.
    pub copied: usize,
    /// Bytes copied.
    pub bytes: u64,
    /// Copies that failed, in plan order.
    pub failed: Vec<CopyFailure>,
    /// Number of files copied to [`LEFTOVERS_FOLDER`].
    pub leftovers_copied: usize,
    /// Bytes copied to [`LEFTOVERS_FOLDER`].
    pub leftovers_bytes: u64,
    /// Copies to [`LEFTOVERS_FOLDER`] that failed.
    pub leftovers_failed: Vec<LeftoverFailure>,
    /// Number of files momrom wrote itself (cue sheets and playlists).
    pub generated: usize,
    /// Files momrom could not write.
    pub generated_failed: Vec<GeneratedFailure>,
    /// Number of files copied because they follow a disc (`.sbi`).
    pub followers_copied: usize,
    /// Followers that could not be copied.
    pub followers_failed: Vec<LeftoverFailure>,
    /// Number of planned files that an earlier run already wrote, and that
    /// were left as they are (see [`check_output`]). They count as copied.
    pub already: usize,
    /// Their total size.
    pub already_bytes: u64,
}

/// Copy the files in `plan` into `output`, which is created if needed.
///
/// `existing` is what [`check_output`] found: those files are left as they
/// are. [`check_folders`] runs first, and the folder must still hold
/// nothing but those files and momrom's reports, so this never writes into
/// a folder that was not checked. Every copy is a new, plain file: an
/// existing file is never replaced. The data is streamed, never held in memory whole, and checked
/// against the size, CRC32 and SHA1 from the scan; a copy that does not match
/// or fails part-way is removed again, so the copy is byte-identical to what
/// was verified. Nothing else is ever deleted. Archives are opened once each,
/// however many files come from them.
pub fn write(
    plan: &Plan,
    input: &Path,
    output: &Path,
    existing: &Existing,
    mut on_event: impl FnMut(WriteEvent<'_>),
) -> Result<WriteReport, FolderError> {
    check_folders(input, output)?;
    resume::still_fits(plan, output, existing)?;
    fs::create_dir_all(output).map_err(|source| FolderError::Io {
        path: output.to_path_buf(),
        source,
    })?;

    let total = plan.copies.len();
    let mut done = 0;
    let mut report = WriteReport {
        already: existing.files(),
        already_bytes: existing.bytes(),
        ..WriteReport::default()
    };
    // Files an earlier run wrote are done already.
    for copy in plan.copies.iter().filter(|c| existing.contains(&c.dest)) {
        done += 1;
        on_event(WriteEvent::Progress { copy, done, total });
    }

    // Group copies by the file on disk, keeping the order of first use.
    let mut groups: Vec<(&Path, Vec<&PlannedCopy>)> = Vec::new();
    let mut by_path: BTreeMap<&Path, usize> = BTreeMap::new();
    for copy in plan.copies.iter().filter(|c| !existing.contains(&c.dest)) {
        let path = copy.source.path();
        let i = *by_path.entry(path).or_insert_with(|| {
            groups.push((path, Vec::new()));
            groups.len() - 1
        });
        groups[i].1.push(copy);
    }

    // Copies that share a destination (the tracks of a CHD) write it once.
    let mut done_dests: BTreeMap<&Path, Result<(), CopyError>> = BTreeMap::new();
    for (path, copies) in groups {
        // Copies whose destination an earlier copy writes (the tracks of a
        // CHD) are not written again, and take that copy's result.
        let mut seen: BTreeSet<&Path> = done_dests.keys().copied().collect();
        let shared: Vec<bool> = copies.iter().map(|c| !seen.insert(&c.dest)).collect();
        let mut results = write_group(path, &copies, &shared, output);
        for (i, copy) in copies.iter().enumerate() {
            if let Some(result) = &results[i] {
                done_dests.insert(&copy.dest, result.clone());
            }
        }
        for (i, copy) in copies.into_iter().enumerate() {
            let result = match results[i].take() {
                Some(result) => {
                    if result.is_ok() {
                        report.copied += 1;
                        report.bytes += copy.size;
                    }
                    result
                }
                None => done_dests
                    .get(copy.dest.as_path())
                    .cloned()
                    .unwrap_or(Err(CopyError::Changed)),
            };
            if let Err(error) = result {
                report.failed.push(CopyFailure {
                    copy: copy.clone(),
                    error,
                });
            }
            done += 1;
            on_event(WriteEvent::Progress { copy, done, total });
        }
        if report.failed.iter().any(|f| f.error == CopyError::DiskFull) {
            return Err(disk_full(output, &report));
        }
    }

    for file in plan
        .generated
        .iter()
        .filter(|g| !existing.contains(&g.dest))
    {
        match write_new(&output.join(&file.dest), &file.content) {
            Ok(()) => report.generated += 1,
            Err(error) => report.generated_failed.push(GeneratedFailure {
                file: file.clone(),
                error,
            }),
        }
    }
    if report
        .generated_failed
        .iter()
        .any(|f| f.error == CopyError::DiskFull)
    {
        return Err(disk_full(output, &report));
    }
    let todo = |list: &[LeftoverCopy]| -> Vec<LeftoverCopy> {
        list.iter()
            .filter(|c| !existing.contains(&c.dest))
            .cloned()
            .collect()
    };
    let (copied, _, failed) = leftovers::write_leftovers(&todo(&plan.followers), output, |_| {});
    report.followers_copied = copied;
    report.followers_failed = failed;
    if report
        .followers_failed
        .iter()
        .any(|f| f.error == CopyError::DiskFull)
    {
        return Err(disk_full(output, &report));
    }

    let leftovers = todo(&plan.leftovers);
    let total = leftovers.len();
    let mut done = 0;
    let (copied, bytes, failed) = leftovers::write_leftovers(&leftovers, output, |copy| {
        done += 1;
        on_event(WriteEvent::Leftover { copy, done, total });
    });
    report.leftovers_copied = copied;
    report.leftovers_bytes = bytes;
    report.leftovers_failed = failed;
    if report
        .leftovers_failed
        .iter()
        .any(|f| f.error == CopyError::DiskFull)
    {
        return Err(disk_full(output, &report));
    }
    Ok(report)
}

fn disk_full(output: &Path, report: &WriteReport) -> FolderError {
    FolderError::DiskFull {
        path: output.to_path_buf(),
        copied: report.copied
            + report.generated
            + report.followers_copied
            + report.leftovers_copied,
    }
}

/// The room a plan needs on the output's disk, and how much is free.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Space {
    /// Bytes the copies, the files momrom writes itself and the leftovers
    /// take, not counting the reports or what an earlier run already wrote.
    pub needed: u64,
    /// Bytes free for this user on the disk the output folder is on (or
    /// would be created on). On macOS this leaves out "purgeable" space,
    /// which the system may or may not free in time.
    pub available: u64,
}

impl Space {
    pub fn fits(&self) -> bool {
        self.needed <= self.available
    }
}

/// How much room `plan` needs in `output`, and how much there is. Run it
/// before [`write`], also with `--report-only`, so a run that would fill the disk
/// stops before it writes anything.
pub fn space(plan: &Plan, output: &Path, existing: &Existing) -> Result<Space, FolderError> {
    let all = plan.bytes()
        + plan.leftovers_bytes()
        + plan.followers.iter().map(|f| f.size).sum::<u64>()
        + plan
            .generated
            .iter()
            .map(|g| g.content.len() as u64)
            .sum::<u64>();
    let needed = all.saturating_sub(existing.bytes());
    // The output may not exist yet: ask about the nearest folder that does.
    let mut dir = output;
    while !dir.exists() {
        match dir.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => dir = parent,
            _ => {
                dir = Path::new(".");
                break;
            }
        }
    }
    let available = fs4::available_space(dir).map_err(|source| FolderError::Io {
        path: dir.to_path_buf(),
        source,
    })?;
    Ok(Space { needed, available })
}

/// The key a source has in [`read_group`]'s result: the entry name inside
/// an archive, or `""` for a loose file.
fn entry_of(source: &Source) -> &str {
    match source {
        Source::Loose { .. } => "",
        Source::Archived { entry, .. } => entry,
    }
}

/// Write the copies that come from one file on disk, except the `shared`
/// ones, streaming the data: a loose file is read once per copy, an archive
/// is opened once, or once more for each extra copy of the same entry (a
/// file that verifies several games). Returns the result of each copy that
/// was not shared.
fn write_group(
    path: &Path,
    copies: &[&PlannedCopy],
    shared: &[bool],
    output: &Path,
) -> Vec<Option<Result<(), CopyError>>> {
    let mut results: Vec<Option<Result<(), CopyError>>> = vec![None; copies.len()];
    let todo = (0..copies.len()).filter(|&i| !shared[i]);
    match &copies[0].source {
        Source::Loose { .. } => {
            for i in todo {
                let result = leftovers::open_file(path)
                    .and_then(|mut f| write_verified(copies[i], &mut f, output));
                let full = result == Err(CopyError::DiskFull);
                results[i] = Some(result);
                if full {
                    break;
                }
            }
        }
        Source::Archived { format, .. } => {
            // Rounds: each takes at most one copy per entry.
            let mut rounds: Vec<BTreeMap<&str, usize>> = Vec::new();
            for i in todo {
                let entry = entry_of(&copies[i].source);
                match rounds.iter_mut().find(|r| !r.contains_key(entry)) {
                    Some(round) => {
                        round.insert(entry, i);
                    }
                    None => rounds.push(BTreeMap::from([(entry, i)])),
                }
            }
            // Once the disk is full, nothing more is written.
            let mut full = false;
            for round in rounds {
                if full {
                    break;
                }
                let wanted: BTreeSet<&str> = round.keys().copied().collect();
                let read = scan::extract_archive_entries(path, *format, &wanted, |name, data| {
                    let i = round[name];
                    let result = if full {
                        Err(CopyError::DiskFull)
                    } else {
                        write_verified(copies[i], data, output)
                    };
                    full |= result == Err(CopyError::DiskFull);
                    results[i] = Some(result);
                });
                for &i in round.values() {
                    if results[i].is_none() {
                        results[i] = Some(Err(match &read {
                            Err(e) => CopyError::Read(e.clone()),
                            Ok(()) => CopyError::Changed,
                        }));
                    }
                }
            }
        }
    }
    results
}

/// Stream `data` into a new file at the copy's destination (an ECM or ZSO
/// file decoded on the way), then check it against the size, CRC32 and SHA1 from
/// the scan. A copy that does not match, or fails part-way, is removed
/// again, so what is left is byte-identical to what was verified.
fn write_verified(copy: &PlannedCopy, data: &mut dyn Read, output: &Path) -> Result<(), CopyError> {
    let dest = output.join(&copy.dest);
    let file = create_new(&dest)?;
    let mut out = Verifying {
        file,
        left: copy.size,
        crc: crc32fast::Hasher::new(),
        sha1: sha1::Sha1::new(),
        too_large: false,
    };
    let mut data = ReadErrors {
        inner: data,
        error: None,
    };
    let streamed = match copy.kind {
        CopyKind::AsIs => io::copy(&mut data, &mut out).map(|_| ()),
        CopyKind::EcmImage => scan::decode_ecm(&mut data, &mut |chunk| out.write_all(chunk)),
        CopyKind::ZsoImage => scan::decode_ciso(&mut data, &mut |chunk| out.write_all(chunk)),
    };
    let result = match streamed {
        _ if out.too_large => Err(CopyError::Changed),
        Err(e) => Err(match data.error.take() {
            Some(e) => CopyError::Read(ProblemReason::Io(e.to_string())),
            None if e.kind() == io::ErrorKind::InvalidData => CopyError::Changed,
            None => CopyError::write(e),
        }),
        Ok(()) => {
            let sha1: [u8; 20] = out.sha1.finalize().into();
            if out.left != 0 || out.crc.finalize() != copy.crc32 || sha1 != copy.sha1 {
                Err(CopyError::Changed)
            } else {
                out.file.sync_all().map_err(CopyError::write)
            }
        }
    };
    if result.is_err() {
        drop(out.file);
        // Only the file just created here is removed, never anything else.
        let _ = fs::remove_file(&dest);
    }
    result
}

/// Writes to a file while hashing, and refuses data beyond `left` bytes.
struct Verifying {
    file: File,
    left: u64,
    crc: crc32fast::Hasher,
    sha1: sha1::Sha1,
    too_large: bool,
}

impl Write for Verifying {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.len() as u64 > self.left {
            self.too_large = true;
            return Err(io::Error::other("larger than expected"));
        }
        let n = self.file.write(buf)?;
        self.crc.update(&buf[..n]);
        self.sha1.update(&buf[..n]);
        self.left -= n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

/// Keeps the error of the reader, to tell read errors from write errors.
struct ReadErrors<'a> {
    inner: &'a mut dyn Read,
    error: Option<io::Error>,
}

impl Read for ReadErrors<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.inner.read(buf).inspect_err(|e| {
            if e.kind() != io::ErrorKind::Interrupted {
                self.error = Some(io::Error::new(e.kind(), e.to_string()));
            }
        })
    }
}

/// Create `dest` as a new file, and its folder if needed. An existing file
/// is never replaced.
fn create_new(dest: &Path) -> Result<File, CopyError> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(CopyError::write)?;
    }
    match OpenOptions::new().write(true).create_new(true).open(dest) {
        Ok(f) => Ok(f),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(CopyError::Exists),
        Err(e) => Err(CopyError::write(e)),
    }
}

/// Write `data` as a new file at `dest`. An existing file is never replaced,
/// and a file that fails part-way is removed again.
fn write_new(dest: &Path, data: &[u8]) -> Result<(), CopyError> {
    let mut file = create_new(dest)?;
    let written = file.write_all(data).and_then(|()| file.sync_all());
    if let Err(e) = written {
        drop(file);
        // Only the file just created here is removed, never anything else.
        let _ = fs::remove_file(dest);
        return Err(CopyError::write(e));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
