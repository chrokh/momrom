//! What happened to every DAT entry, and the two CSV reports written next
//! to the copies: [`GAMES_REPORT`] (one row per DAT entry) and
//! [`FILES_REPORT`] (one row per input file).

use std::collections::{BTreeMap, BTreeSet};
use std::fs::OpenOptions;
use std::io::{self, BufWriter, Write as _};
use std::path::{Path, PathBuf};

use super::{Plan, WriteReport, system_folder};
use crate::TrafficLight;
use crate::dat::{Dat, GameId};
use crate::matching::{FileId, FoundGame, MatchReport};
use crate::scan::{ScanReport, Source};
use crate::select::{Exclusion, GroupChoice};

/// The report on every DAT entry, in the root of the output folder.
pub const GAMES_REPORT: &str = "momrom-games.csv";

/// The report on every input file, in the root of the output folder.
pub const FILES_REPORT: &str = "momrom-files.csv";

/// What happened to one DAT entry (one version of a game).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// The ROMs that were found were copied (or, in a dry run, would be).
    /// Any one ROM of a game is the whole game; see
    /// [`Outcome::missing_variants`].
    Copied,
    /// Found, but a filter left it out.
    LeftOut(Exclusion),
    /// Found, but `1g1r` picked this other version of the game instead.
    NotChosen(GameId),
    /// Found, but could not be copied.
    Failed(String),
    /// Not found.
    Missing,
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
    /// without an extra chip, so the game is complete without them.
    pub missing_variants: Vec<usize>,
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
/// `written` is the result of [`super::write`], or `None` for a dry run.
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
    let mut problems: BTreeMap<Key, String> = BTreeMap::new();
    for s in &plan.skipped {
        problems
            .entry((s.dat, s.game))
            .or_insert_with(|| s.reason.to_string());
    }
    for f in written.iter().flat_map(|w| &w.failed) {
        problems
            .entry((f.copy.dat, f.copy.game))
            .or_insert_with(|| f.error.to_string());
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
            });
        }
    }
    out
}

/// Write both reports into `output`, as new files, and return their paths
/// (games first).
///
/// - [`GAMES_REPORT`]: for `clean` (`choices` is `None`), one row per DAT
///   entry, in DAT order. For `1g1r`, one row per game group with its
///   traffic light, in DAT order: the game is the chosen version, or the
///   group's parent if none was chosen. Columns: system, game, status,
///   reason, output, source.
/// - [`FILES_REPORT`]: one row per input file (loose file or archive entry),
///   sorted by path. Columns: file, size, crc32, status, system, game,
///   reason, output. The status is `copied`, `failed`, `left out`,
///   `not chosen`, `extra copy`, `not recognized` or `could not be read`. A file used for
///   several games lists them all in one row.
///
/// Paths of input files are relative to `input`.
pub fn write_reports(
    output: &Path,
    input: &Path,
    dats: &[Dat],
    scan: &ScanReport,
    matched: &MatchReport,
    outcomes: &[Outcome],
    choices: Option<&[GroupChoice]>,
) -> io::Result<[PathBuf; 2]> {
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
    csv.row(&["system", "game", "status", "reason", "output", "source"])?;
    let by_game: BTreeMap<(usize, GameId), &Outcome> =
        outcomes.iter().map(|o| ((o.dat, o.game), o)).collect();
    for c in choices.unwrap_or_default() {
        let dat = &dats[c.dat];
        let name = |g: GameId| dat.game(g).name.clone();
        let names = |list: &mut dyn Iterator<Item = String>| list.collect::<Vec<_>>().join(" | ");
        let outcome = c.chosen.and_then(|g| by_game.get(&(c.dat, g)));
        let (status, reason) = match c.light {
            TrafficLight::Green => ("green", String::new()),
            TrafficLight::Yellow => (
                "yellow",
                format!(
                    "better version not found: {}",
                    names(&mut c.better.iter().map(|&g| name(g)))
                ),
            ),
            TrafficLight::Orange => (
                "orange",
                format!(
                    "only left out versions found: {}",
                    names(
                        &mut c
                            .left_out
                            .iter()
                            .map(|(g, e)| { format!("{} ({})", name(*g), exclusion_reason(e)) })
                    )
                ),
            ),
            TrafficLight::Red => ("red", String::new()),
        };
        // Note versions that ranked the same, so it shows how often the
        // DAT order had to decide.
        let reason = if c.tied.is_empty() {
            reason
        } else {
            let tie = format!(
                "same rank as {}, picked by DAT order",
                names(&mut c.tied.iter().map(|&g| name(g)))
            );
            if reason.is_empty() {
                tie
            } else {
                format!("{reason}; {tie}")
            }
        };
        // A copy that failed overrides the light.
        let (status, reason) = match outcome.map(|o| &o.status) {
            Some(Status::Failed(e)) => ("failed", e.clone()),
            _ => (status, reason),
        };
        let dests: Vec<_> = outcome
            .iter()
            .flat_map(|o| &o.dests)
            .map(|d| d.to_string_lossy())
            .collect();
        let sources: Vec<String> = match outcome {
            Some(o) => o.sources.iter().map(source).collect(),
            None => c
                .left_out
                .iter()
                .filter_map(|(g, _)| by_game.get(&(c.dat, *g)))
                .flat_map(|o| o.sources.iter().map(source))
                .collect(),
        };
        csv.row(&[
            system_folder(dat),
            &name(c.chosen.unwrap_or(c.parent)),
            status,
            &reason,
            &dests.join(" | "),
            &sources.join(" | "),
        ])?;
    }
    for o in outcomes.iter().filter(|_| choices.is_none()) {
        let dat = &dats[o.dat];
        let (status, reason) = match &o.status {
            Status::Copied if o.missing_variants.is_empty() => ("copied", String::new()),
            Status::Copied => {
                let roms = &dat.game(o.game).roms;
                let names: Vec<_> = o
                    .missing_variants
                    .iter()
                    .map(|&r| roms[r].name.as_str())
                    .collect();
                (
                    "copied",
                    format!("variant not found: {}", names.join(" | ")),
                )
            }
            Status::LeftOut(e) => ("left out", exclusion_reason(e).to_string()),
            Status::NotChosen(g) => ("not chosen", format!("{} was chosen", dat.game(*g).name)),
            Status::Failed(e) => ("failed", e.clone()),
            Status::Missing => ("missing", String::new()),
        };
        let dests: Vec<_> = o.dests.iter().map(|d| d.to_string_lossy()).collect();
        let sources: Vec<_> = o.sources.iter().map(source).collect();
        csv.row(&[
            system_folder(dat),
            &dat.game(o.game).name,
            status,
            &reason,
            &dests.join(" | "),
            &sources.join(" | "),
        ])?;
    }
    csv.finish()?;

    let mut rows: Vec<FileRow> = file_rows(dats, scan, matched, outcomes, choices, &source)
        .into_iter()
        .map(|r| FileRow {
            file: source(&scan.files[r.file.0].source),
            ..r.row
        })
        .collect();
    for u in &matched.unknown {
        let reason = if u.read {
            "matches nothing in the DATs"
        } else {
            "not read: no ROM in the DATs has this size"
        };
        rows.push(FileRow {
            file: source(&u.source),
            size: u.size.to_string(),
            crc32: u.crc32.map(|c| format!("{c:08x}")).unwrap_or_default(),
            status: "not recognized",
            reason: reason.to_string(),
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
            status: "could not be read",
            reason: p.reason.to_string(),
            ..FileRow::default()
        });
    }
    rows.sort_by(|a, b| a.file.cmp(&b.file));

    let files = output.join(FILES_REPORT);
    let mut csv = Csv::create(&files)?;
    csv.row(&[
        "file", "size", "crc32", "status", "system", "game", "reason", "output",
    ])?;
    for r in &rows {
        csv.row(&[
            &r.file, &r.size, &r.crc32, r.status, &r.system, &r.game, &r.reason, &r.output,
        ])?;
    }
    csv.finish()?;
    Ok([games, files])
}

fn exclusion_reason(e: &Exclusion) -> &'static str {
    match e {
        Exclusion::Type(t) => t.flag_name(),
        Exclusion::Region => "region",
        Exclusion::Language => "language",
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

/// What happened to each scanned file that verified at least one ROM. A
/// file can play several parts (copied for one game, an extra copy for
/// another); the most important one decides its status: copied, then
/// failed, then left out, then extra copy. The games for that status are
/// listed.
fn file_rows(
    dats: &[Dat],
    scan: &ScanReport,
    matched: &MatchReport,
    outcomes: &[Outcome],
    choices: Option<&[GroupChoice]>,
    source: &dyn Fn(&Source) -> String,
) -> Vec<MatchedRow> {
    let tied: BTreeSet<(usize, GameId)> = choices
        .unwrap_or_default()
        .iter()
        .flat_map(|c| c.tied.iter().map(|&g| (c.dat, g)))
        .collect();
    // Lower is more important.
    #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
    enum Part {
        Copied,
        Failed,
        LeftOut,
        NotChosen,
        Extra,
    }
    struct Use {
        part: Part,
        dat: usize,
        game: GameId,
        reason: String,
        output: Option<PathBuf>,
    }
    let by_game: BTreeMap<(usize, GameId), &Outcome> =
        outcomes.iter().map(|o| ((o.dat, o.game), o)).collect();
    let mut uses: BTreeMap<FileId, Vec<Use>> = BTreeMap::new();
    for g in matched.all() {
        let outcome = by_game.get(&(g.dat, g.game));
        let game_status = outcome.map(|o| &o.status);
        let dests: BTreeMap<FileId, &PathBuf> = outcome
            .map(|o| o.files.iter().copied().zip(&o.dests).collect())
            .unwrap_or_default();
        for r in &g.roms {
            let chosen = &scan.files[r.chosen.file.0];
            let (part, reason) = match game_status {
                Some(Status::LeftOut(e)) => (Part::LeftOut, exclusion_reason(e).to_string()),
                Some(Status::NotChosen(c)) => (
                    Part::NotChosen,
                    if tied.contains(&(g.dat, g.game)) {
                        format!(
                            "{} was chosen (same rank, picked by DAT order)",
                            dats[g.dat].game(*c).name
                        )
                    } else {
                        format!("{} was chosen", dats[g.dat].game(*c).name)
                    },
                ),
                Some(Status::Failed(e)) => (Part::Failed, e.clone()),
                _ => (Part::Copied, String::new()),
            };
            uses.entry(r.chosen.file).or_default().push(Use {
                part,
                dat: g.dat,
                game: g.game,
                reason,
                output: (part == Part::Copied)
                    .then(|| dests.get(&r.chosen.file).map(|d| (*d).clone()))
                    .flatten(),
            });
            for d in &r.duplicates {
                uses.entry(d.file).or_default().push(Use {
                    part: Part::Extra,
                    dat: g.dat,
                    game: g.game,
                    reason: format!("{} was used", source(&chosen.source)),
                    output: None,
                });
            }
        }
    }

    uses.into_iter()
        .map(|(file, uses)| {
            let best = uses.iter().map(|u| u.part).min().unwrap_or(Part::Extra);
            let these: Vec<_> = uses.iter().filter(|u| u.part == best).collect();
            let join = |f: &dyn Fn(&Use) -> String| {
                let mut parts: Vec<String> = Vec::new();
                for u in &these {
                    let v = f(u);
                    if !v.is_empty() && !parts.contains(&v) {
                        parts.push(v);
                    }
                }
                parts.join(" | ")
            };
            let hashes = scan.files[file.0].hashes;
            MatchedRow {
                file,
                row: FileRow {
                    file: String::new(),
                    size: hashes.size.to_string(),
                    crc32: format!("{:08x}", hashes.crc32),
                    status: match best {
                        Part::Copied => "copied",
                        Part::Failed => "failed",
                        Part::LeftOut => "left out",
                        Part::NotChosen => "not chosen",
                        Part::Extra => "extra copy",
                    },
                    system: join(&|u| system_folder(&dats[u.dat]).to_string()),
                    game: join(&|u| dats[u.dat].game(u.game).name.clone()),
                    reason: join(&|u| u.reason.clone()),
                    output: join(&|u| {
                        u.output
                            .as_ref()
                            .map(|o| o.to_string_lossy().into_owned())
                            .unwrap_or_default()
                    }),
                },
            }
        })
        .collect()
}

/// A CSV file that is always created new.
struct Csv(BufWriter<std::fs::File>);

impl Csv {
    fn create(path: &Path) -> io::Result<Csv> {
        let file = OpenOptions::new().write(true).create_new(true).open(path)?;
        Ok(Csv(BufWriter::new(file)))
    }

    fn row(&mut self, cells: &[&str]) -> io::Result<()> {
        let line: Vec<String> = cells.iter().map(|c| csv_cell(c)).collect();
        writeln!(self.0, "{}", line.join(","))
    }

    fn finish(self) -> io::Result<()> {
        self.0.into_inner().map_err(|e| e.into_error())?.sync_all()
    }
}

/// A CSV cell, quoted when needed (RFC 4180).
fn csv_cell(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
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
}
