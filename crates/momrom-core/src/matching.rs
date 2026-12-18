//! Mapping scanned files to DAT entries.
//!
//! A file is *verified* when its SHA1 (or CRC32 + size when the DAT lacks
//! SHA1) matches a DAT entry. Files with a copier header were hashed both
//! with and without it, and either can match. Duplicates are resolved
//! deterministically and the rest are listed. BIOS entries are their own
//! category. Unidentified files are only reported, never copied.
//!
//! Build an [`Index`] from the DATs first: its [`Index::could_match`] can be
//! given to the scanner as [`crate::scan::ScanOptions::candidate`], so files
//! that cannot match anything are not read at all.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;

use crate::dat::{Dat, DumpStatus, GameId};
use crate::scan::{self, HeaderKind, ScanReport, ScannedFile, Source};

/// One `<rom>` in one of the loaded DATs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RomRef {
    /// Index into the DATs the [`Index`] was built from.
    pub dat: usize,
    pub game: GameId,
    /// Index into [`crate::dat::Game::roms`].
    pub rom: usize,
}

/// Index of a file in [`ScanReport::files`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FileId(pub usize);

/// Lookup tables over the ROMs in a set of DATs.
#[derive(Debug, Default)]
pub struct Index {
    by_sha1: HashMap<[u8; 20], Vec<RomRef>>,
    /// ROMs without a SHA1 in the DAT, which are verified by CRC32 + size.
    by_crc_only: HashMap<(u64, u32), Vec<RomRef>>,
    /// Size and CRC32 of every ROM, for the quick candidate test.
    crcs: HashSet<(u64, u32)>,
    sizes: HashSet<u64>,
    /// Sizes of ROMs whose files can come in another byte order (Nintendo
    /// 64), so a stored CRC32 cannot rule them out.
    reorderable_sizes: HashSet<u64>,
}

impl Index {
    /// Index every ROM in `dats`. ROMs marked `nodump`, and ROMs with
    /// neither SHA1 nor CRC32, cannot be matched and are left out.
    pub fn new(dats: &[Dat]) -> Index {
        let mut index = Index::default();
        for (d, dat) in dats.iter().enumerate() {
            for (g, game) in dat.games.iter().enumerate() {
                for (r, rom) in game.roms.iter().enumerate() {
                    if rom.status == DumpStatus::NoDump {
                        continue;
                    }
                    let at = RomRef {
                        dat: d,
                        game: GameId(g),
                        rom: r,
                    };
                    match (rom.sha1, rom.crc32) {
                        (Some(sha1), _) => index.by_sha1.entry(sha1).or_default().push(at),
                        (None, Some(crc)) => index
                            .by_crc_only
                            .entry((rom.size, crc))
                            .or_default()
                            .push(at),
                        (None, None) => continue,
                    }
                    if let Some(crc) = rom.crc32 {
                        index.crcs.insert((rom.size, crc));
                    }
                    index.sizes.insert(rom.size);
                    if dat.system == crate::dat::System::Nintendo64 {
                        index.reorderable_sizes.insert(rom.size);
                    }
                }
            }
        }
        index
    }

    /// Whether a file with this size (and stored CRC32, if known) could
    /// match a ROM, with or without a copier header (`.smd` included), or in
    /// another byte order (Nintendo 64).
    /// Meant for [`crate::scan::ScanOptions::candidate`].
    pub fn could_match(&self, size: u64, crc32: Option<u32>) -> bool {
        match crc32 {
            // The stored CRC32 covers the whole file, header included, so
            // a headered file can only be ruled out by its size.
            Some(crc) if self.crcs.contains(&(size, crc)) => true,
            // A Nintendo 64 file in another byte order has another CRC32.
            Some(_) if self.reorderable_sizes.contains(&size) => true,
            Some(_) => scan::possible_rom_sizes(size)
                .skip(1)
                .any(|s| self.sizes.contains(&s)),
            None => scan::possible_rom_sizes(size).any(|s| self.sizes.contains(&s)),
        }
    }

    /// The ROMs that `hashes` verifies.
    fn lookup(&self, hashes: &scan::Hashes) -> impl Iterator<Item = RomRef> + '_ {
        let by_sha1 = self.by_sha1.get(&hashes.sha1).into_iter().flatten();
        let by_crc = self
            .by_crc_only
            .get(&(hashes.size, hashes.crc32))
            .into_iter()
            .flatten();
        by_sha1.chain(by_crc).copied()
    }
}

/// One file that verifies a ROM.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileMatch {
    pub file: FileId,
    /// The copier header that had to be skipped for the file to match, if
    /// any. The file itself is never changed; a copy keeps the header.
    pub header: Option<HeaderKind>,
}

/// A ROM of a game that was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RomMatch {
    /// Index into [`crate::dat::Game::roms`].
    pub rom: usize,
    /// The file to use.
    pub chosen: FileMatch,
    /// Other files with the same ROM, in preference order.
    pub duplicates: Vec<FileMatch>,
}

/// A game (one version, i.e. one `<game>` in a DAT) with at least one of
/// its ROMs found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundGame {
    /// Index into the DATs the [`Index`] was built from.
    pub dat: usize,
    pub game: GameId,
    /// Found ROMs, in DAT order.
    pub roms: Vec<RomMatch>,
    /// ROMs of the game that were not found (indexes into
    /// [`crate::dat::Game::roms`]). `nodump` ROMs are never missing.
    ///
    /// In the cartridge DATs momrom supports, the ROMs of one game are
    /// alternatives, not parts: e.g. No-Intro lists `Ball Game (USA)`
    /// with and without its EXP chip. Any one of them is the whole game, so
    /// a found game is complete even if some of these are missing.
    ///
    /// On disc-based systems the files of a game are parts instead (a cue
    /// sheet and its tracks, on every disc), and these are the missing
    /// parts; see [`FoundGame::incomplete`].
    pub missing_variants: Vec<usize>,
    /// ROMs with no file that momrom writes itself instead: cue sheets
    /// checked against the DAT (see [`crate::dat::Rom::generated`]). Only
    /// on disc-based systems.
    pub generated: Vec<usize>,
    /// On a disc-based system, whether a part of the game is missing, so it
    /// cannot be played. Always `false` on cartridge systems.
    pub incomplete: bool,
}

/// A file that matches nothing in the DATs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unknown {
    pub source: Source,
    pub size: u64,
    /// The file's CRC32, if known: computed when the file was read, or
    /// taken from the archive's directory. `None` for a loose file that was
    /// not read.
    pub crc32: Option<u32>,
    /// Whether the file was read and hashed. Files whose size (and stored
    /// CRC32) cannot match anything in the DATs are not read.
    pub read: bool,
}

/// The result of [`match_files`].
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct MatchReport {
    /// Games that are not BIOS, in DAT order.
    pub games: Vec<FoundGame>,
    /// BIOS entries, in DAT order. They skip 1G1R selection.
    pub bios: Vec<FoundGame>,
    /// Files that match nothing, in scan order.
    pub unknown: Vec<Unknown>,
    /// Files that verify only tracks of discs whose data track was not
    /// found, in scan order. Audio tracks are often the same on many discs
    /// (every version of a game, or a standard warning track), so such a
    /// track alone does not make a disc found.
    pub without_data_track: Vec<FileId>,
}

impl MatchReport {
    /// Games and BIOS entries together, in DAT order.
    pub fn all(&self) -> impl Iterator<Item = &FoundGame> {
        self.games.iter().chain(&self.bios)
    }

    /// How many files were not used because another copy of the same ROM
    /// was picked.
    pub fn duplicate_count(&self) -> usize {
        self.all()
            .flat_map(|g| &g.roms)
            .map(|r| r.duplicates.len())
            .sum()
    }
}

/// Match scanned files against the DATs the index was built from.
///
/// `dats` must be the same DATs, in the same order, as given to
/// [`Index::new`]. A file can verify several ROMs (the same dump listed in
/// more than one game), and is then used for each of them.
///
/// When several files verify the same ROM, one is chosen: an exact file
/// before one with a copier header (a CSO first, see [`DiscForm`]), then a
/// loose file before one in an archive, then an archive before a CHD, then
/// the shortest path. A disc is taken whole from one CHD that holds every
/// track (see [`DiscForm`]), or when its tracks cannot all be found
/// elsewhere. Remaining ties are broken by path, so
/// the result never depends on scan order.
pub fn match_files(dats: &[Dat], index: &Index, scan: &ScanReport) -> MatchReport {
    match_files_with(dats, index, scan, DiscForm::default())
}

/// Which form of a disc image to take when the same disc was found both
/// compressed in a form emulators read (a CHD, a CSO) and uncompressed
/// (its `.bin` tracks and cue sheet, an `.iso`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DiscForm {
    /// The compressed form, for a device (`1g1r`): smaller, and it holds
    /// the same tracks, verified against the DAT.
    #[default]
    Compressed,
    /// The uncompressed form, for the archive (`clean`): exactly the files
    /// the DAT lists, from which the compressed form can be made again.
    Uncompressed,
}

/// [`match_files`], choosing between the forms of a disc image as `form`
/// says.
pub fn match_files_with(
    dats: &[Dat],
    index: &Index,
    scan: &ScanReport,
    form: DiscForm,
) -> MatchReport {
    let mut found: BTreeMap<RomRef, Vec<FileMatch>> = BTreeMap::new();
    let mut unknown = Vec::new();

    for (i, file) in scan.files.iter().enumerate() {
        let id = FileId(i);
        let mut hits: Vec<(RomRef, Option<HeaderKind>)> =
            index.lookup(&file.hashes).map(|r| (r, None)).collect();
        for h in &file.headerless {
            hits.extend(index.lookup(&h.hashes).map(|r| (r, Some(h.header))));
        }
        if hits.is_empty() {
            unknown.push(Unknown {
                source: file.source.clone(),
                size: file.hashes.size,
                crc32: Some(file.hashes.crc32),
                read: true,
            });
        }
        for (rom, header) in hits {
            let files = found.entry(rom).or_default();
            if !files.iter().any(|f| f.file == id) {
                files.push(FileMatch { file: id, header });
            }
        }
    }
    for f in &scan.unread {
        unknown.push(Unknown {
            source: f.source.clone(),
            size: f.size,
            crc32: f.crc32,
            read: false,
        });
    }

    // Group found ROMs by game. BTreeMap order is DAT order.
    let mut by_game: BTreeMap<(usize, GameId), Vec<RomMatch>> = BTreeMap::new();
    for (rom, mut files) in found {
        let form = form_for(&dats[rom.dat], form);
        files.sort_by_cached_key(|f| preference(&scan.files[f.file.0], f.header, form));
        let chosen = files.remove(0);
        by_game
            .entry((rom.dat, rom.game))
            .or_default()
            .push(RomMatch {
                rom: rom.rom,
                chosen,
                duplicates: files,
            });
    }

    let mut report = MatchReport {
        unknown,
        ..MatchReport::default()
    };
    // Files whose matches were dropped because their disc's data track was
    // not found.
    let mut dropped: BTreeSet<FileId> = BTreeSet::new();
    for ((dat, game), mut roms) in by_game {
        let g = dats[dat].game(game);
        if dats[dat].system.is_disc() {
            for d in &g.discs {
                take_whole_chd(g, d, &mut roms, scan, form_for(&dats[dat], form));
            }
            // A disc counts as found only if its data track was: the other
            // tracks may be shared with other discs.
            let found_discs: Vec<bool> = g
                .discs
                .iter()
                .map(|d| data_track(g, d).is_none_or(|t| roms.iter().any(|m| m.rom == t)))
                .collect();
            roms.retain(|m| {
                let keep = g
                    .discs
                    .iter()
                    .position(|d| d.roms.contains(&m.rom))
                    .is_none_or(|i| found_discs[i]);
                if !keep {
                    dropped.insert(m.chosen.file);
                    dropped.extend(m.duplicates.iter().map(|d| d.file));
                }
                keep
            });
            if roms.is_empty() {
                continue;
            }
        }
        let (generated, missing_variants): (Vec<usize>, Vec<usize>) = (0..g.roms.len())
            .filter(|&r| g.roms[r].status != DumpStatus::NoDump)
            .filter(|&r| roms.iter().all(|m| m.rom != r))
            .partition(|&r| {
                // A cue sheet is only written for a disc that was found.
                let disc_found = g
                    .discs
                    .iter()
                    .find(|d| d.roms.contains(&r))
                    .is_some_and(|d| roms.iter().any(|m| d.roms.contains(&m.rom)));
                dats[dat].system.is_disc() && g.roms[r].generated.is_some() && disc_found
            });
        // A disc whose tracks all come from one CHD needs no cue sheet: the
        // CHD holds what it would say, and is copied whole.
        let in_chd = |r: usize| {
            g.discs.iter().any(|d| {
                d.roms.contains(&r)
                    && is_cue(&g.roms[r].name)
                    && chd_of_disc(g, d, &roms, scan).is_some()
            })
        };
        let missing_variants: Vec<usize> = missing_variants
            .into_iter()
            .filter(|&r| !in_chd(r))
            .collect();
        let generated: Vec<usize> = generated.into_iter().filter(|&r| !in_chd(r)).collect();
        let incomplete = dats[dat].system.is_disc() && !missing_variants.is_empty();
        let found = FoundGame {
            dat,
            game,
            roms,
            missing_variants,
            generated,
            incomplete,
        };
        if g.is_bios {
            report.bios.push(found);
        } else {
            report.games.push(found);
        }
    }
    let used: BTreeSet<FileId> = report
        .all()
        .flat_map(|g| &g.roms)
        .flat_map(|r| std::iter::once(&r.chosen).chain(&r.duplicates))
        .map(|f| f.file)
        .collect();
    report.without_data_track = dropped.difference(&used).copied().collect();
    report
}

/// The data track of a disc: its first file that is not a cue sheet, in
/// DAT order, unless it was never dumped.
fn data_track(game: &crate::dat::Game, disc: &crate::dat::Disc) -> Option<usize> {
    disc.roms
        .clone()
        .find(|&r| !is_cue(&game.roms[r].name))
        .filter(|&r| game.roms[r].status != DumpStatus::NoDump)
}

/// Whether a file name is a cue sheet's.
fn is_cue(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".cue")
}

/// The CHD file that every track of `disc` (every file but its cue sheet)
/// was chosen from, if there is one.
pub(crate) fn chd_of_disc<'a>(
    game: &crate::dat::Game,
    disc: &crate::dat::Disc,
    roms: &[RomMatch],
    scan: &'a ScanReport,
) -> Option<&'a Path> {
    let mut chd = None;
    for r in disc.roms.clone().filter(|&r| !is_cue(&game.roms[r].name)) {
        if game.roms[r].status == DumpStatus::NoDump {
            continue;
        }
        let m = roms.iter().find(|m| m.rom == r)?;
        let Source::Archived {
            archive,
            format: scan::ArchiveFormat::Chd,
            ..
        } = &scan.files[m.chosen.file.0].source
        else {
            return None;
        };
        if chd.is_some_and(|c| c != archive.as_path()) {
            return None;
        }
        chd = Some(archive.as_path());
    }
    chd
}

/// The form to take for a DAT's system: uncompressed where its emulator
/// does not read CHD.
fn form_for(dat: &Dat, form: DiscForm) -> DiscForm {
    if dat.system.info().reads_chd {
        form
    } else {
        DiscForm::Uncompressed
    }
}

/// Take a disc whole from one CHD that holds every track, if there is
/// one: always with [`DiscForm::Compressed`], otherwise only when its
/// tracks were not all found outside a CHD. A CHD is never unpacked, so a
/// disc that took some tracks from a CHD and others from elsewhere could
/// not be copied.
fn take_whole_chd(
    game: &crate::dat::Game,
    disc: &crate::dat::Disc,
    roms: &mut [RomMatch],
    scan: &ScanReport,
    form: DiscForm,
) {
    let chosen_in_chd = roms.iter().any(|m| {
        disc.roms.contains(&m.rom)
            && !is_cue(&game.roms[m.rom].name)
            && chd_entry(scan, &m.chosen).is_some()
    });
    if chd_of_disc(game, disc, roms, scan).is_some()
        || (form == DiscForm::Uncompressed && !chosen_in_chd)
    {
        return;
    }
    let Some((_, entries)) = whole_chd(game, disc, roms, scan) else {
        return;
    };
    for (rom, from_chd) in entries {
        let Some(m) = roms.iter_mut().find(|m| m.rom == rom) else {
            continue;
        };
        if m.chosen == from_chd {
            continue;
        }
        m.duplicates.retain(|f| *f != from_chd);
        let old = std::mem::replace(&mut m.chosen, from_chd);
        m.duplicates.insert(0, old);
    }
}

/// The CHD a file is an entry of, if any.
fn chd_entry<'a>(scan: &'a ScanReport, f: &FileMatch) -> Option<&'a Path> {
    match &scan.files[f.file.0].source {
        Source::Archived {
            archive,
            format: scan::ArchiveFormat::Chd,
            ..
        } => Some(archive.as_path()),
        _ => None,
    }
}

/// One CHD that holds every track of a disc, among all the files found for
/// them (chosen or not), and its entry for each track. The CHD is the one
/// that holds the first track best, in preference order.
pub(crate) fn whole_chd<'a>(
    game: &crate::dat::Game,
    disc: &crate::dat::Disc,
    roms: &[RomMatch],
    scan: &'a ScanReport,
) -> Option<(&'a Path, Vec<(usize, FileMatch)>)> {
    let tracks: Vec<usize> = disc
        .roms
        .clone()
        .filter(|&r| !is_cue(&game.roms[r].name) && game.roms[r].status != DumpStatus::NoDump)
        .collect();
    let files = |t: usize| {
        roms.iter()
            .filter(move |m| m.rom == t)
            .flat_map(|m| std::iter::once(&m.chosen).chain(&m.duplicates))
    };
    let first = *tracks.first()?;
    files(first)
        .filter_map(|f| chd_entry(scan, f))
        .find_map(|chd| {
            let entries: Option<Vec<(usize, FileMatch)>> = tracks
                .iter()
                .map(|&t| {
                    files(t)
                        .find(|f| chd_entry(scan, f) == Some(chd))
                        .map(|f| (t, *f))
                })
                .collect();
            entries.map(|e| (chd, e))
        })
}

/// Sort key for files that verify the same ROM. Smaller is better.
fn preference(file: &ScannedFile, header: Option<HeaderKind>, form: DiscForm) -> impl Ord {
    let (path, entry): (&Path, &str) = match &file.source {
        Source::Loose { path } => (path, ""),
        Source::Archived { archive, entry, .. } => (archive, entry),
    };
    let length = path.as_os_str().len() + entry.len();
    let in_chd = matches!(
        file.source,
        Source::Archived {
            format: scan::ArchiveFormat::Chd,
            ..
        }
    );
    // An exact file first, then one with a copier header or in another
    // form. A CSO is copied as it is, so with `DiscForm::Compressed` it
    // comes before the exact image.
    let form_rank = match (header, form) {
        (Some(HeaderKind::Cso), DiscForm::Compressed) => 0,
        (None, _) => 1,
        _ => 2,
    };
    (
        form_rank,
        file.source.is_archived(),
        // A CHD last: it is copied whole, never unpacked, so a disc is only
        // taken from it when nothing else has every track (see
        // `take_whole_chd`).
        in_chd,
        length,
        file.source.clone(),
    )
}

#[cfg(test)]
mod tests;
