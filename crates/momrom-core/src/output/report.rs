//! What happened to every DAT entry, and the CSV reports written next to
//! the copies: [`GAMES_REPORT`] and [`BIOS_REPORT`] (from the DATs' side),
//! [`FILES_REPORT`] (one row per input file) and [`INCOMPLETE_REPORT`].

use std::collections::{BTreeMap, BTreeSet};
use std::fs::OpenOptions;
use std::io::{self, BufWriter, Write as _};
use std::path::{Path, PathBuf};

use super::{Kept, Plan, WriteReport, bios, folder_of, system_folder};
use crate::TrafficLight;
use crate::dat::{Dat, ExcludableType, GameId};
use crate::matching::{FileId, FoundGame, MatchReport};
use crate::scan::{ScanReport, Source};
use crate::select::{Criterion, Exclusion, GroupChoice};

// Every cell in the reports holds one value. Reasons are fixed strings,
// so they are easy to filter and count; names of games and files are
// never part of a reason, and the system's own error text goes in a
// separate `detail` column.

/// 1g1r, lost to better version: ranked the same as the chosen version, so the DAT
/// order (parent first) decided.
pub const TIE: &str = "same rank (DAT order decided)";
/// 1g1r, other ROM copied: the ROMs of a game are variants (e.g. with and
/// without a chip), and the first one in the DAT was copied.
pub const FIRST_ROM_PREFERRED: &str = "first ROM in DAT preferred";
/// The same ROM in its other form (Nintendo DS, decrypted and encrypted
/// DATs read together) was copied.
pub const OTHER_FORM_COPIED: &str = "other form copied";
/// Files report status: the file is in the collection (`roms/` or `bios/`).
pub const TAKEN: &str = "taken";
/// Files report status: the file is not in the collection, for the reason
/// given (also when it could not be read or copied). In `clean` it may be
/// in `leftovers/`; the output column says.
pub const SKIPPED: &str = "skipped";

/// Taken: the file verified a ROM and was copied into the collection.
pub const VERIFIED: &str = "verified";
/// Skipped: a cue sheet of a disc that was copied as a CHD, which holds
/// what the cue sheet says.
pub const IN_CHD: &str = "disc copied as CHD";

/// Skipped: a duplicate of a ROM; another file with the same content was
/// copied.
pub const DUPLICATE: &str = "duplicate";
/// Skipped: the file is not in any DAT. (Whether it was read at
/// all shows in the CRC32 column.)
pub const NOT_IN_DATS: &str = "not in DATs";
/// Like [`NOT_IN_DATS`], for a run with a game list (`1g1r --games`): the
/// file is not a ROM of a game on the list.
pub const NOT_ON_LIST: &str = "not on game list";
/// Skipped: the file is a track of a disc, but the disc's data track was not
/// found, so the disc does not count as found (see
/// [`crate::matching::MatchReport::without_data_track`]).
pub const DATA_TRACK_MISSING: &str = "data track missing";
/// Taken: not in any DAT, but copied with a disc because it has the same
/// name as one of its files (a `.sbi` file).
pub const FOLLOWS_DISC: &str = "follows disc";

/// 1g1r, lost to better version: why this version lost to the chosen one, by the
/// criterion that decided.
pub fn lost_on(c: Criterion) -> &'static str {
    match c {
        Criterion::Original => "re-release",
        Criterion::Region => "worse region",
        Criterion::Languages => "worse languages",
        Criterion::Revision => "older revision",
        Criterion::GoodDump => "bad dump",
        Criterion::NoAlt => "alt dump",
        Criterion::Complete => "incomplete",
    }
}

/// The name of the group of every game in `dats`: its parent's name, or
/// for a Redump DAT the title its versions share.
fn group_names(dats: &[Dat]) -> BTreeMap<(usize, GameId), &str> {
    let mut names = BTreeMap::new();
    for (d, dat) in dats.iter().enumerate() {
        for group in &dat.groups {
            for &m in &group.members {
                names.insert((d, m), group.name.as_str());
            }
        }
    }
    names
}

/// The report on every DAT entry, in the root of the output folder.
pub const GAMES_REPORT: &str = "momrom-games.csv";

/// The report on every input file, in the root of the output folder.
pub const FILES_REPORT: &str = "momrom-files.csv";

/// Why a part of an incomplete version is missing, in [`INCOMPLETE_REPORT`]:
/// an input file has the part's name, but other content (another dump, or
/// a cue sheet edited by hand or for other track names).
pub const DIFFERS: &str = "differs";
/// Why a part of an incomplete version is missing: it is a cue sheet that
/// momrom cannot write itself, because the DAT's holds something momrom
/// does not reproduce (see [`crate::dat::Rom::generated`]), and no input file
/// has its name. The user needs Redump's own cue sheet.
pub const CUE_NOT_WRITTEN: &str = "cue sheet not written";
/// Why a part of an incomplete version is missing: no input file has its
/// name or its content. Also a cue sheet momrom could write, once a file of
/// its disc is found.
pub const NOT_FOUND: &str = "not found";

/// The report on what is missing from incomplete versions of disc games:
/// one row per missing file, in the root of the output folder.
pub const INCOMPLETE_REPORT: &str = "momrom-incomplete.csv";

/// The report on every BIOS entry of the DATs, in the root of the output
/// folder: the counterpart of [`GAMES_REPORT`] for BIOS files.
pub const BIOS_REPORT: &str = "momrom-bios.csv";

/// BIOS report status (`1g1r`): the BIOS is for a system the run copies
/// no game of, so it is not copied, found or not.
pub const NOT_NEEDED: &str = "not needed";

/// BIOS report status and files report reason (`1g1r`): no emulator would
/// find the BIOS, so it is not copied (see [`super::bios`]). `clean`
/// keeps it.
pub const NO_STANDARD_NAME: &str = "no standard name";

/// Every report, in the order [`write_reports`] writes them.
pub const REPORTS: [&str; 4] = [GAMES_REPORT, BIOS_REPORT, FILES_REPORT, INCOMPLETE_REPORT];

/// What happened to one DAT entry (one version of a game).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// The ROMs that were found are in the collection: copied, or with
    /// `--report-only`, planned.
    /// Any one ROM of a game is the whole game; see
    /// [`Outcome::missing_variants`].
    Copied,
    /// Found, but a filter left it out.
    LeftOut(Exclusion),
    /// Found, but `1g1r` picked this other version of the game instead.
    NotChosen(GameId),
    /// Found, but could not be copied.
    Failed(Failure),
    /// Not found.
    Missing,
}

/// Why a copy failed: a fixed `kind` for reports (see
/// [`crate::scan::ProblemReason::kind`]) and the full message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub kind: &'static str,
    pub message: String,
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

/// One DAT entry and what happened to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub dat: usize,
    pub game: GameId,
    pub status: Status,
    /// Where its files went, relative to the output folder.
    pub dests: Vec<PathBuf>,
    /// The files they were copied from, or the files that were found for
    /// an entry that was not copied.
    pub sources: Vec<Source>,
    /// The same files, as indexes into the scan. For a copied entry,
    /// `files[i]` was copied to `dests[i]`.
    pub files: Vec<FileId>,
    /// For a found entry, its other ROMs that were not found (indexes into
    /// [`crate::dat::Game::roms`]). These are alternative variants, e.g.
    /// without an extra chip, so the game is complete without them. On a
    /// disc-based system they are missing parts instead.
    pub missing_variants: Vec<usize>,
    /// Files momrom wrote for the entry itself (cue sheets and the
    /// playlist), relative to the output folder.
    pub generated: Vec<PathBuf>,
}

/// Counts of [`Outcome`]s by status.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Totals {
    pub copied: usize,
    pub left_out: usize,
    pub not_chosen: usize,
    pub failed: usize,
    pub missing: usize,
}

impl Totals {
    pub fn of<'a>(outcomes: impl IntoIterator<Item = &'a Outcome>) -> Totals {
        let mut t = Totals::default();
        for o in outcomes {
            match o.status {
                Status::Copied => t.copied += 1,
                Status::LeftOut(_) => t.left_out += 1,
                Status::NotChosen(_) => t.not_chosen += 1,
                Status::Failed(_) => t.failed += 1,
                Status::Missing => t.missing += 1,
            }
        }
        t
    }
}

/// Every entry of every DAT, in DAT order, with what happened to it.
/// `written` is the result of [`super::write`], or `None` with `--report-only`.
/// Entries that were found but not copied (left out by a filter, say)
/// still list the files that were found for them.
pub fn outcomes(
    dats: &[Dat],
    scan: &ScanReport,
    matched: &MatchReport,
    plan: &Plan,
    written: Option<&WriteReport>,
) -> Vec<Outcome> {
    type Key = (usize, GameId);
    let found: BTreeMap<Key, &FoundGame> = matched.all().map(|g| ((g.dat, g.game), g)).collect();
    let mut copies: BTreeMap<Key, Vec<&super::PlannedCopy>> = BTreeMap::new();
    for c in &plan.copies {
        copies.entry((c.dat, c.game)).or_default().push(c);
    }
    let mut problems: BTreeMap<Key, Failure> = BTreeMap::new();
    for s in &plan.skipped {
        problems.entry((s.dat, s.game)).or_insert_with(|| Failure {
            kind: s.reason.kind(),
            message: s.reason.to_string(),
        });
    }
    for f in written.iter().flat_map(|w| &w.failed) {
        problems
            .entry((f.copy.dat, f.copy.game))
            .or_insert_with(|| Failure {
                kind: f.error.kind(),
                message: f.error.to_string(),
            });
    }
    for f in written.iter().flat_map(|w| &w.generated_failed) {
        problems
            .entry((f.file.dat, f.file.game))
            .or_insert_with(|| Failure {
                kind: f.error.kind(),
                message: f.error.to_string(),
            });
    }
    let mut generated: BTreeMap<Key, Vec<PathBuf>> = BTreeMap::new();
    for g in &plan.generated {
        generated
            .entry((g.dat, g.game))
            .or_default()
            .push(g.dest.clone());
    }
    let left_out: BTreeMap<Key, &Exclusion> = plan
        .excluded
        .iter()
        .map(|e| ((e.dat, e.game), &e.reason))
        .collect();
    let not_chosen: BTreeMap<Key, GameId> = plan
        .not_chosen
        .iter()
        .map(|n| ((n.dat, n.game), n.chosen))
        .collect();

    let mut out = Vec::new();
    for (d, dat) in dats.iter().enumerate() {
        for g in 0..dat.games.len() {
            let key = (d, GameId(g));
            let these = copies.get(&key).map(Vec::as_slice).unwrap_or_default();
            let files: Vec<FileId> = if these.is_empty() {
                found
                    .get(&key)
                    .map_or_else(Vec::new, |f| f.roms.iter().map(|r| r.chosen.file).collect())
            } else {
                these.iter().map(|c| c.file).collect()
            };
            let status = if let Some(reason) = left_out.get(&key) {
                Status::LeftOut((*reason).clone())
            } else if let Some(chosen) = not_chosen.get(&key) {
                Status::NotChosen(*chosen)
            } else if let Some(error) = problems.get(&key) {
                Status::Failed(error.clone())
            } else if found.contains_key(&key) {
                Status::Copied
            } else {
                Status::Missing
            };
            out.push(Outcome {
                dat: d,
                game: GameId(g),
                status,
                dests: these.iter().map(|c| c.dest.clone()).collect(),
                files: files.clone(),
                sources: files
                    .iter()
                    .map(|f| scan.files[f.0].source.clone())
                    .collect(),
                missing_variants: found
                    .get(&key)
                    .map_or_else(Vec::new, |f| f.missing_variants.clone()),
                generated: generated.remove(&key).unwrap_or_default(),
            });
        }
    }
    out
}

/// Write the reports into `output`, replacing those of an earlier run of the
/// same plan, and return their paths, in the order of [`REPORTS`]. The
/// folder is created if needed.
///
/// The reports describe the plan, so they read the same after a real run
/// and with `--report-only` (`written` is then [`WriteReport::default`]):
/// only copies that failed differ.
///
/// - [`GAMES_REPORT`]: for `clean` (`choices` is `None`), one row per DAT
///   entry that is not a BIOS, in DAT order. For `1g1r`, one row per game group with its
///   traffic light, in DAT order: the game is the chosen version; if none
///   was chosen (orange, red), the best version the filters and ranking
///   allow, or the group's parent if none is allowed. Columns: system, game, group,
///   status, output, source. A game
///   with several files gets one row per file.
/// - [`BIOS_REPORT`]: in both commands, one row per BIOS entry, in DAT
///   order. Columns: system (the one the BIOS is for, see
///   [`bios::system_of`]), bios, status ([`TAKEN`], `missing`, `failed`,
///   or in `1g1r` [`NOT_NEEDED`] and [`NO_STANDARD_NAME`]), emulator name
///   (the name an emulator looks for, when a rule picks the entry, also
///   when it is missing: in `clean` [`bios::standard_name`], in `1g1r` the
///   path below `bios/`, [`bios::device_names`]), output, source. A BIOS
///   with several files, or that `1g1r` puts in several places, gets one
///   row per file.
/// - [`FILES_REPORT`]: one row per input file (loose file or archive entry)
///   and game, sorted by path. Columns: file, size, crc32, status, reason,
///   system, game, output. The status is [`TAKEN`] (in the collection) or
///   [`SKIPPED`] (not in it; maybe in `leftovers/`), and the reason says why, e.g. `verified`, `duplicate`, `beta`, `worse region`,
///   `not in DATs` or `damaged archive`.
/// - [`INCOMPLETE_REPORT`]: one row per file that an incomplete version of a
///   disc game lacks, in DAT order. Columns: system, game, file, size,
///   crc32 (from the DAT) and reason: [`DIFFERS`], [`CUE_NOT_WRITTEN`] or
///   [`NOT_FOUND`]. Written even when it has no rows.
///
/// Every cell holds one value.
///
/// Paths of input files are relative to `input`. For a file copied to
/// [`super::LEFTOVERS_FOLDER`], the output column says where it went.
#[allow(clippy::too_many_arguments)]
pub fn write_reports(
    output: &Path,
    input: &Path,
    dats: &[Dat],
    scan: &ScanReport,
    matched: &MatchReport,
    outcomes: &[Outcome],
    choices: Option<&[GroupChoice]>,
    plan: &Plan,
    written: &WriteReport,
) -> io::Result<[PathBuf; 4]> {
    std::fs::create_dir_all(output)?;
    // Where each file copied to leftovers/ went.
    let failed: BTreeSet<&Path> = written
        .leftovers_failed
        .iter()
        .map(|f| f.copy.dest.as_path())
        .collect();
    let kept: BTreeMap<&Kept, String> = plan
        .leftovers
        .iter()
        .filter(|c| !failed.contains(c.dest.as_path()))
        .map(|c| (&c.from, c.dest.to_string_lossy().into_owned()))
        .collect();
    // Files that followed a disc, and the copies of them that failed.
    let follower_failed: BTreeMap<&Kept, &'static str> = written
        .followers_failed
        .iter()
        .map(|f| (&f.copy.from, f.error.kind()))
        .collect();
    let followers: BTreeMap<&Kept, String> = plan
        .followers
        .iter()
        .map(|c| (&c.from, c.dest.to_string_lossy().into_owned()))
        .collect();
    let kept_dest = |s: &Source| -> String {
        let (own, whole) = match s {
            Source::Loose { path } => (Kept::File(path.clone()), None),
            Source::Archived {
                archive,
                format,
                entry,
            } => (
                Kept::Entry {
                    archive: archive.clone(),
                    format: *format,
                    entry: entry.clone(),
                },
                Some(Kept::File(archive.clone())),
            ),
        };
        kept.get(&own)
            .or_else(|| whole.as_ref().and_then(|w| kept.get(w)))
            .cloned()
            .unwrap_or_default()
    };
    let shown = |p: &Path| {
        p.strip_prefix(input)
            .unwrap_or(p)
            .to_string_lossy()
            .into_owned()
    };
    let source = |s: &Source| match s {
        Source::Loose { path } => shown(path),
        Source::Archived { archive, entry, .. } => format!("{} › {entry}", shown(archive)),
    };

    let games = output.join(GAMES_REPORT);
    let mut csv = Csv::create(&games)?;
    let groups = group_names(dats);
    let group_name = |d: usize, g: GameId| groups.get(&(d, g)).copied().unwrap_or("");
    let by_game: BTreeMap<(usize, GameId), &Outcome> =
        outcomes.iter().map(|o| ((o.dat, o.game), o)).collect();
    // One row per copied (or found) file, so every cell holds one value;
    // one row with no file when there is none.
    let files_of = |o: Option<&Outcome>| -> Vec<(String, String)> {
        let Some(o) = o else {
            return vec![Default::default()];
        };
        let copied = matches!(o.status, Status::Copied);
        let mut rows: Vec<(String, String)> = o
            .sources
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let dest = o.dests.get(i).filter(|_| copied);
                (
                    dest.map(|d| d.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    source(s),
                )
            })
            .collect();
        // Files momrom wrote itself have no source.
        if copied {
            rows.extend(
                o.generated
                    .iter()
                    .map(|d| (d.to_string_lossy().into_owned(), String::new())),
            );
        }
        if rows.is_empty() {
            vec![Default::default()]
        } else {
            rows
        }
    };
    if let Some(choices) = choices {
        csv.row(&["system", "game", "group", "status", "output", "source"])?;
        for c in choices {
            let dat = &dats[c.dat];
            let outcome = c.chosen.and_then(|g| by_game.get(&(c.dat, g)).copied());
            let status = match (outcome.map(|o| &o.status), c.light) {
                // A copy that failed overrides the light.
                (Some(Status::Failed(_)), _) => "copy failed",
                (_, TrafficLight::Green) => "best match",
                (_, TrafficLight::Yellow) => "alternative match",
                (_, TrafficLight::Orange) => "only filtered out found",
                (_, TrafficLight::Red) => "not found",
            };
            // Without a chosen version, the best one the user's flags allow
            // (the one to look for), not the DAT's parent or first version.
            let shown = c.chosen.or(c.better.first().copied()).unwrap_or(c.parent);
            let game = &dat.game(shown).name;
            let group = group_name(c.dat, c.parent);
            for (output, source) in files_of(outcome) {
                csv.row(&[system_folder(dat), game, group, status, &output, &source])?;
            }
        }
    } else {
        csv.row(&["system", "game", "group", "status", "output", "source"])?;
        // BIOS entries have a report of their own.
        for o in outcomes
            .iter()
            .filter(|o| !dats[o.dat].game(o.game).is_bios)
        {
            let dat = &dats[o.dat];
            let status = match &o.status {
                Status::Copied => TAKEN,
                Status::LeftOut(Exclusion::Type(ExcludableType::Incomplete)) => "incomplete",
                Status::LeftOut(_) => "filtered out",
                Status::NotChosen(_) => "lost to better version",
                Status::Failed(_) => "failed",
                Status::Missing => "missing",
            };
            for (output, source) in files_of(Some(o)) {
                csv.row(&[
                    system_folder(dat),
                    &dat.game(o.game).name,
                    group_name(o.dat, o.game),
                    status,
                    &output,
                    &source,
                ])?;
            }
        }
    }
    csv.finish()?;

    // Every BIOS entry, found or not, so the user sees which BIOS files
    // they lack, and under which name an emulator looks for each.
    let bios_report = output.join(BIOS_REPORT);
    let mut csv = Csv::create(&bios_report)?;
    csv.row(&[
        "system",
        "bios",
        "status",
        "emulator name",
        "output",
        "source",
    ])?;
    for o in outcomes {
        let dat = &dats[o.dat];
        let game = dat.game(o.game);
        if !game.is_bios {
            continue;
        }
        let status = match &o.status {
            Status::Copied => TAKEN,
            Status::LeftOut(Exclusion::NoGamesOfSystem) => NOT_NEEDED,
            Status::LeftOut(Exclusion::NoStandardName) => NO_STANDARD_NAME,
            Status::LeftOut(_) => "filtered out",
            Status::NotChosen(_) => "lost to better version",
            Status::Failed(_) => "failed",
            Status::Missing => "missing",
        };
        let system = folder_of(bios::system_of(dat, game));
        // `clean` names a BIOS in its system's folder; `1g1r` puts it
        // where an emulator reads it, maybe in several places, each a row.
        let names: Vec<&str> = if choices.is_some() {
            bios::device_names(dat, game).to_vec()
        } else {
            bios::standard_name(dat, game).into_iter().collect()
        };
        let rows = files_of(Some(o));
        if names.len() > 1 && rows.iter().all(|(output, _)| output.is_empty()) {
            // Not copied: one row for each place an emulator reads it.
            let source = &rows[0].1;
            for named in &names {
                csv.row(&[system, &game.name, status, named, "", source])?;
            }
            continue;
        }
        for (output, source) in rows {
            let below = output
                .strip_prefix(super::BIOS_FOLDER)
                .map(|p| p.trim_start_matches(['/', '\\']).replace('\\', "/"));
            let named = names
                .iter()
                .find(|n| below.as_deref() == Some(**n))
                .or(names.first())
                .copied()
                .unwrap_or("");
            csv.row(&[system, &game.name, status, named, &output, &source])?;
        }
    }
    csv.finish()?;

    let mut rows: Vec<FileRow> = file_rows(dats, scan, matched, outcomes, choices)
        .into_iter()
        .map(|r| {
            let src = &scan.files[r.file.0].source;
            let output = if r.row.output.is_empty() {
                kept_dest(src)
            } else {
                r.row.output
            };
            FileRow {
                file: source(src),
                output,
                ..r.row
            }
        })
        .collect();
    for u in &matched.unknown {
        let own = match &u.source {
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
        let (status, reason, output) = match (followers.get(&own), follower_failed.get(&own)) {
            (Some(_), Some(kind)) => (SKIPPED, kind.to_string(), String::new()),
            (Some(dest), None) => (TAKEN, FOLLOWS_DISC.to_string(), dest.clone()),
            (None, _) => (
                SKIPPED,
                if plan.game_list {
                    NOT_ON_LIST
                } else {
                    NOT_IN_DATS
                }
                .to_string(),
                kept_dest(&u.source),
            ),
        };
        rows.push(FileRow {
            file: source(&u.source),
            size: u.size.to_string(),
            crc32: u.crc32.map(|c| format!("{c:08x}")).unwrap_or_default(),
            status,
            reason,
            output,
            ..FileRow::default()
        });
    }
    for &f in &matched.without_data_track {
        let file = &scan.files[f.0];
        rows.push(FileRow {
            file: source(&file.source),
            size: file.hashes.size.to_string(),
            crc32: format!("{:08x}", file.hashes.crc32),
            status: SKIPPED,
            reason: DATA_TRACK_MISSING.to_string(),
            output: kept_dest(&file.source),
            ..FileRow::default()
        });
    }
    for p in &scan.problems {
        let mut file = shown(&p.path);
        if let Some(entry) = &p.entry {
            file = format!("{file} › {entry}");
        }
        rows.push(FileRow {
            file,
            status: SKIPPED,
            reason: p.reason.kind().to_string(),
            output: kept
                .get(&Kept::File(p.path.clone()))
                .cloned()
                .unwrap_or_default(),
            ..FileRow::default()
        });
    }
    rows.sort_by(|a, b| a.file.cmp(&b.file));

    let files = output.join(FILES_REPORT);
    let mut csv = Csv::create(&files)?;
    csv.row(&[
        "file", "size", "crc32", "status", "reason", "system", "game", "output",
    ])?;
    for r in &rows {
        csv.row(&[
            &r.file, &r.size, &r.crc32, r.status, &r.reason, &r.system, &r.game, &r.output,
        ])?;
    }
    csv.finish()?;

    // What each incomplete version of a disc game lacks, so the user knows
    // which file to look for. Written even when empty, so a run into a
    // folder with an earlier report never leaves an old list behind.
    let incomplete = output.join(INCOMPLETE_REPORT);
    let mut csv = Csv::create(&incomplete)?;
    csv.row(&["system", "game", "file", "size", "crc32", "reason"])?;
    // Names of every input file, to tell a part with the wrong content
    // from one that is not there at all.
    let names: BTreeSet<String> = scan
        .files
        .iter()
        .map(|f| &f.source)
        .chain(scan.unread.iter().map(|u| &u.source))
        .map(|s| s.file_name().to_lowercase())
        .collect();
    for g in matched.games.iter().filter(|g| g.incomplete) {
        let dat = &dats[g.dat];
        let game = dat.game(g.game);
        for &r in &g.missing_variants {
            let rom = &game.roms[r];
            let name = rom.name.rsplit(['/', '\\']).next().unwrap_or(&rom.name);
            let reason = if names.contains(&name.to_lowercase()) {
                DIFFERS
            } else if rom.generated.is_none() && name.to_ascii_lowercase().ends_with(".cue") {
                CUE_NOT_WRITTEN
            } else {
                NOT_FOUND
            };
            csv.row(&[
                system_folder(dat),
                &game.name,
                &rom.name,
                &rom.size.to_string(),
                &rom.crc32.map(|c| format!("{c:08x}")).unwrap_or_default(),
                reason,
            ])?;
        }
    }
    csv.finish()?;
    Ok([games, bios_report, files, incomplete])
}

fn exclusion_reason(e: &Exclusion) -> &'static str {
    match e {
        Exclusion::Type(t) => t.flag_name(),
        Exclusion::Region => "region not wanted",
        Exclusion::Language => "language not wanted",
        Exclusion::NoGamesOfSystem => "no game of system copied",
        Exclusion::NoStandardName => NO_STANDARD_NAME,
    }
}

/// One row of the files report.
#[derive(Default)]
struct FileRow {
    file: String,
    size: String,
    crc32: String,
    status: &'static str,
    system: String,
    game: String,
    reason: String,
    output: String,
}

/// A files-report row for a scanned file that matched something.
struct MatchedRow {
    file: FileId,
    row: FileRow,
}

/// What happened to each scanned file that verified at least one ROM: one
/// row per file and game, so a file used for several games (or DATs) gets
/// several rows.
fn file_rows(
    dats: &[Dat],
    scan: &ScanReport,
    matched: &MatchReport,
    outcomes: &[Outcome],
    choices: Option<&[GroupChoice]>,
) -> Vec<MatchedRow> {
    let lost: BTreeMap<(usize, GameId), &'static str> = choices
        .unwrap_or_default()
        .iter()
        .flat_map(|c| {
            c.not_chosen
                .iter()
                .zip(&c.decided_by)
                .map(|(&g, d)| ((c.dat, g), d.map_or(TIE, lost_on)))
        })
        .collect();
    let by_game: BTreeMap<(usize, GameId), &Outcome> =
        outcomes.iter().map(|o| ((o.dat, o.game), o)).collect();
    let mut seen: BTreeSet<(FileId, usize, GameId)> = BTreeSet::new();
    let mut rows = Vec::new();
    let mut push = |file: FileId,
                    dat: usize,
                    game: GameId,
                    status: &'static str,
                    reason: &str,
                    output: Option<&PathBuf>| {
        if !seen.insert((file, dat, game)) {
            return;
        }
        let hashes = scan.files[file.0].hashes;
        rows.push(MatchedRow {
            file,
            row: FileRow {
                file: String::new(),
                size: hashes.size.to_string(),
                crc32: format!("{:08x}", hashes.crc32),
                status,
                system: system_folder(&dats[dat]).to_string(),
                game: dats[dat].game(game).name.clone(),
                reason: reason.to_string(),
                output: output
                    .map(|o| o.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            },
        });
    };
    for g in matched.all() {
        let outcome = by_game.get(&(g.dat, g.game));
        let dests: BTreeMap<FileId, &PathBuf> = outcome
            .map(|o| o.files.iter().copied().zip(&o.dests).collect())
            .unwrap_or_default();
        for r in &g.roms {
            let file = r.chosen.file;
            match outcome.map(|o| &o.status) {
                Some(Status::LeftOut(e)) => {
                    push(file, g.dat, g.game, SKIPPED, exclusion_reason(e), None)
                }
                Some(Status::NotChosen(_)) => {
                    let reason = lost.get(&(g.dat, g.game)).copied().unwrap_or(TIE);
                    push(file, g.dat, g.game, SKIPPED, reason, None)
                }
                Some(Status::Failed(f)) => push(file, g.dat, g.game, SKIPPED, f.kind, None),
                _ => match dests.get(&file) {
                    Some(dest) => push(file, g.dat, g.game, TAKEN, VERIFIED, Some(dest)),
                    None => {
                        let game = dats[g.dat].game(g.game);
                        let in_chd = game.discs.iter().any(|d| {
                            d.roms.contains(&r.rom)
                                && crate::matching::chd_of_disc(game, d, &g.roms, scan).is_some()
                        });
                        let reason = if in_chd {
                            IN_CHD
                        } else if game.roms[r.rom].other_form_of.is_some()
                            || game.roms.iter().any(|x| x.other_form_of == Some(r.rom))
                        {
                            OTHER_FORM_COPIED
                        } else {
                            FIRST_ROM_PREFERRED
                        };
                        push(file, g.dat, g.game, SKIPPED, reason, None)
                    }
                },
            }
        }
    }
    // Duplicates after every real use, so a file that is used for a
    // game is never listed as a duplicate of the same game.
    for g in matched.all() {
        let outcome = by_game.get(&(g.dat, g.game));
        let dests: BTreeMap<FileId, &PathBuf> = outcome
            .map(|o| o.files.iter().copied().zip(&o.dests).collect())
            .unwrap_or_default();
        for r in &g.roms {
            for d in &r.duplicates {
                // `clean` copies a disc both uncompressed and as a CHD.
                match dests.get(&d.file) {
                    Some(dest) => push(d.file, g.dat, g.game, TAKEN, VERIFIED, Some(dest)),
                    None => push(d.file, g.dat, g.game, SKIPPED, DUPLICATE, None),
                }
            }
        }
    }
    rows
}

/// A report. It is written under a temporary name first, which then
/// replaces the report of an earlier run of the same plan, if there is one
/// (see [`super::check_output`]). These two files are the only ones momrom
/// ever replaces.
struct Csv {
    out: BufWriter<std::fs::File>,
    partial: PathBuf,
    path: PathBuf,
}

impl Csv {
    fn create(path: &Path) -> io::Result<Csv> {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let partial = path.with_file_name(super::resume::partial_name(&name));
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&partial)?;
        Ok(Csv {
            out: BufWriter::new(file),
            partial,
            path: path.to_path_buf(),
        })
    }

    fn row(&mut self, cells: &[&str]) -> io::Result<()> {
        let line: Vec<String> = cells.iter().map(|c| csv_cell(c)).collect();
        writeln!(self.out, "{}", line.join(","))
    }

    fn finish(self) -> io::Result<()> {
        self.out
            .into_inner()
            .map_err(|e| e.into_error())?
            .sync_all()?;
        std::fs::rename(&self.partial, &self.path)
    }
}

/// One CSV cell. A cell that a spreadsheet would read as a formula (it
/// starts with `=`, `+`, `-`, `@`, a tab or a carriage return) gets a `'` in
/// front, so opening the report can never run a formula hidden in a file
/// name or a DAT. Then quoted when needed (RFC 4180).
fn csv_cell(s: &str) -> String {
    let s = if s.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        format!("'{s}")
    } else {
        s.to_string()
    };
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s
    }
}

#[cfg(test)]
mod tests {
    use super::csv_cell;

    #[test]
    fn csv_cells_are_quoted_when_needed() {
        assert_eq!(csv_cell("Game (USA)"), "Game (USA)");
        assert_eq!(csv_cell("Game (Japan, USA)"), "\"Game (Japan, USA)\"");
        assert_eq!(csv_cell("a \"b\""), "\"a \"\"b\"\"\"");
    }

    #[test]
    fn csv_cells_never_start_a_formula() {
        assert_eq!(csv_cell("=1+1"), "'=1+1");
        assert_eq!(csv_cell("+1"), "'+1");
        assert_eq!(csv_cell("-1.sfc"), "'-1.sfc");
        assert_eq!(csv_cell("@SUM(A1)"), "'@SUM(A1)");
        assert_eq!(csv_cell("\tx"), "'\tx");
        assert_eq!(csv_cell("\rx"), "\"'\rx\"");
        assert_eq!(
            csv_cell("=HYPERLINK(\"x\",\"y\")"),
            "\"'=HYPERLINK(\"\"x\"\",\"\"y\"\")\""
        );
        assert_eq!(csv_cell("a=b"), "a=b");
        assert_eq!(csv_cell(""), "");
    }
}
