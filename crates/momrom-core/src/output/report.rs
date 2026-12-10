//! What happened to every DAT entry, and the CSV report written next to the
//! copies.

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::{self, BufWriter, Write as _};
use std::path::{Path, PathBuf};

use super::{Plan, WriteReport, system_folder};
use crate::dat::{Dat, GameId};
use crate::matching::{FoundGame, MatchReport};
use crate::scan::{ScanReport, Source};
use crate::select::Exclusion;

/// The report's file name, in the root of the output folder.
pub const REPORT_FILE: &str = "momrom-report.csv";

/// What happened to one DAT entry (one version of a game).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// Every ROM was copied (or, in a dry run, would be).
    Copied,
    /// The ROMs that were found were copied, but some are missing.
    Partly { missing: usize, total: usize },
    /// Found, but a filter left it out.
    LeftOut(Exclusion),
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
}

/// Counts of [`Outcome`]s by status.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Totals {
    pub copied: usize,
    pub partly: usize,
    pub left_out: usize,
    pub failed: usize,
    pub missing: usize,
}

impl Totals {
    pub fn of<'a>(outcomes: impl IntoIterator<Item = &'a Outcome>) -> Totals {
        let mut t = Totals::default();
        for o in outcomes {
            match o.status {
                Status::Copied => t.copied += 1,
                Status::Partly { .. } => t.partly += 1,
                Status::LeftOut(_) => t.left_out += 1,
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

    let mut out = Vec::new();
    for (d, dat) in dats.iter().enumerate() {
        for g in 0..dat.games.len() {
            let key = (d, GameId(g));
            let these = copies.get(&key).map(Vec::as_slice).unwrap_or_default();
            let status = if let Some(reason) = left_out.get(&key) {
                Status::LeftOut((*reason).clone())
            } else if let Some(error) = problems.get(&key) {
                Status::Failed(error.clone())
            } else if let Some(f) = found.get(&key) {
                if f.is_complete() {
                    Status::Copied
                } else {
                    Status::Partly {
                        missing: f.missing.len(),
                        total: f.missing.len() + f.roms.len(),
                    }
                }
            } else {
                Status::Missing
            };
            out.push(Outcome {
                dat: d,
                game: GameId(g),
                status,
                dests: these.iter().map(|c| c.dest.clone()).collect(),
                sources: if these.is_empty() {
                    found.get(&key).map_or_else(Vec::new, |f| {
                        f.roms
                            .iter()
                            .map(|r| scan.files[r.chosen.file.0].source.clone())
                            .collect()
                    })
                } else {
                    these.iter().map(|c| c.source.clone()).collect()
                },
            });
        }
    }
    out
}

/// Write [`REPORT_FILE`] into `output`, as a new file. One row per DAT
/// entry, in DAT order, then rows for extra copies, files that were not
/// recognized and files that could not be read. Source paths are relative
/// to `input`. Returns the report's path.
pub fn write_report(
    output: &Path,
    input: &Path,
    dats: &[Dat],
    scan: &ScanReport,
    matched: &MatchReport,
    outcomes: &[Outcome],
) -> io::Result<PathBuf> {
    let path = output.join(REPORT_FILE);
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    let mut w = BufWriter::new(file);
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
    let mut row = |cells: [&str; 6]| -> io::Result<()> {
        let line: Vec<String> = cells.iter().map(|c| csv_cell(c)).collect();
        writeln!(w, "{}", line.join(","))
    };

    row(["system", "game", "status", "reason", "output", "source"])?;
    for o in outcomes {
        let dat = &dats[o.dat];
        let (status, reason) = match &o.status {
            Status::Copied => ("copied", String::new()),
            Status::Partly { missing, total } => (
                "partly copied",
                format!("{missing} of {total} files missing"),
            ),
            Status::LeftOut(Exclusion::Type(t)) => ("left out", t.flag_name().to_string()),
            Status::LeftOut(Exclusion::Region) => ("left out", "region".to_string()),
            Status::Failed(e) => ("failed", e.clone()),
            Status::Missing => ("missing", String::new()),
        };
        let dests: Vec<_> = o.dests.iter().map(|d| d.to_string_lossy()).collect();
        let sources: Vec<_> = o.sources.iter().map(source).collect();
        row([
            system_folder(dat),
            &dat.game(o.game).name,
            status,
            &reason,
            &dests.join(" | "),
            &sources.join(" | "),
        ])?;
    }
    for g in matched.all() {
        let dat = &dats[g.dat];
        for r in &g.roms {
            for d in &r.duplicates {
                let from = source(&scan.files[d.file.0].source);
                row([
                    system_folder(dat),
                    &dat.game(g.game).name,
                    "extra copy",
                    "another file was used",
                    "",
                    &from,
                ])?;
            }
        }
    }
    for u in &matched.unknown {
        let reason = if u.looks_like_smd {
            "looks like an interleaved Mega Drive .smd, not supported yet"
        } else {
            ""
        };
        row(["", "", "not recognized", reason, "", &source(&u.source)])?;
    }
    for p in &scan.problems {
        let mut from = shown(&p.path);
        if let Some(entry) = &p.entry {
            from = format!("{from} › {entry}");
        }
        row([
            "",
            "",
            "could not be read",
            &p.reason.to_string(),
            "",
            &from,
        ])?;
    }
    w.flush()?;
    w.into_inner().map_err(|e| e.into_error())?.sync_all()?;
    Ok(path)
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
