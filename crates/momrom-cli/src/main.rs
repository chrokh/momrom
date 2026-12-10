//! `momrom`: a thin command-line layer over `momrom-core`.

mod ui;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anstream::{eprintln, println};
use clap::{Args, Parser, Subcommand};
use momrom_core::dat::{self, Dat, ExcludableType, GameId, Loaded};
use momrom_core::matching::{self, FileMatch, Index, MatchReport};
use momrom_core::output::{self, Plan, WriteEvent};
use momrom_core::scan::{self, ScanError, ScanEvent, ScanOptions, ScanProblem, ScanReport, Source};
use momrom_core::select::{self, Criterion, Exclusion, Filter};

use ui::{BOLD, DIM, ERROR, INFO, OK, WARN, paint};

/// Sort your ROMs and build a clean 1G1R collection from the files you have.
#[derive(Debug, Parser)]
#[command(name = "momrom", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Build a 1G1R collection: one copy per game, chosen among the files
    /// you actually have.
    #[command(name = "1g1r")]
    OneGameOneRom(OneGameOneRomArgs),
    /// Copy every verified file into a clean folder.
    Clean(CommonArgs),
}

#[derive(Debug, Args)]
struct OneGameOneRomArgs {
    #[command(flatten)]
    common: CommonArgs,

    /// Ranking criteria to put first, in order; the rest keep the default
    /// order (original, region, languages, revision, good-dump, no-alt).
    /// E.g. `--priority region` ranks region above original vs. re-release.
    #[arg(long, value_delimiter = ',', value_name = "LIST")]
    priority: Vec<Criterion>,
}

#[derive(Debug, Args)]
struct CommonArgs {
    /// No-Intro Parent/Clone XML DAT file, or a folder of them.
    #[arg(long, value_name = "FILE|DIR")]
    dat: PathBuf,

    /// Regions to allow, in priority order. In `clean`, a filter that is off
    /// unless given.
    #[arg(long, value_delimiter = ',', value_name = "LIST")]
    regions: Option<Vec<String>>,

    /// Types to include again that are excluded by default
    /// (e.g. beta,demo,proto).
    #[arg(long, value_delimiter = ',', value_name = "LIST")]
    include: Vec<ExcludableType>,

    /// Show what would be copied without writing anything.
    #[arg(long)]
    dry_run: bool,

    /// List the files behind each count, e.g. which could not be read and
    /// why.
    #[arg(long, short)]
    verbose: bool,

    /// Folder with your messy ROM and BIOS files. Never modified.
    input: PathBuf,

    /// Output folder. Must be empty or not exist.
    output: PathBuf,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let (name, args) = match &cli.command {
        Command::OneGameOneRom(a) => {
            if let Err(e) = select::priority_order(&a.priority) {
                eprintln!("{} {e}", paint(ERROR, "✗ error:"));
                return ExitCode::FAILURE;
            }
            ("1g1r", &a.common)
        }
        Command::Clean(args) => ("clean", args),
    };

    println!("{}", paint(BOLD, format!("momrom {name}")));
    println!();

    // Before anything else, also with --dry-run, so the user learns early
    // that a real run would stop.
    if let Err(e) = output::check_folders(&args.input, &args.output) {
        eprintln!("{} {e}", paint(ERROR, "✗ error:"));
        return ExitCode::FAILURE;
    }

    let loaded = match dat::load(&args.dat) {
        Ok(loaded) => loaded,
        Err(e) => {
            eprintln!("{} {e}", paint(ERROR, "✗ error:"));
            return ExitCode::FAILURE;
        }
    };
    print_dats(&args.dat, &loaded);

    let regions = match &args.regions {
        None => None,
        Some(regions) => match dat::resolve_regions(regions, &loaded.dats) {
            Ok(r) => Some(r),
            Err(e) => {
                eprintln!("{} {e}", paint(ERROR, "✗ error:"));
                return ExitCode::FAILURE;
            }
        },
    };

    let index = Index::new(&loaded.dats);
    println!();
    let report = match scan_input(&args.input, &index, args.verbose) {
        Ok(report) => report,
        Err(e) => {
            eprintln!("{} {e}", paint(ERROR, "✗ error:"));
            return ExitCode::FAILURE;
        }
    };

    let matched = matching::match_files(&loaded.dats, &index, &report);
    println!();
    print_matches(&args.input, &loaded.dats, &report, &matched, args.verbose);

    if name == "1g1r" {
        println!();
        println!(
            "{} 1G1R selection is not implemented yet. Use `momrom clean` to copy every verified file.",
            paint(INFO, "ℹ")
        );
        return ExitCode::FAILURE;
    }

    let filter = Filter {
        regions,
        include: args.include.clone(),
    };
    let plan = output::plan_clean(&loaded.dats, &report, &matched, &filter);
    println!();
    copy_files(args, &loaded.dats, &matched, &plan)
}

/// Copy (or, with --dry-run, only plan), then report every entry of every
/// DAT, in DAT order: copied, partly found, left out by a filter, failed or
/// missing. Then the totals.
fn copy_files(args: &CommonArgs, dats: &[Dat], matched: &MatchReport, plan: &Plan) -> ExitCode {
    let title = if args.dry_run {
        "📦 Dry run (nothing is written)"
    } else {
        "📦 Copying"
    };
    println!(
        "{}  {}",
        paint(BOLD, title),
        paint(DIM, args.output.display())
    );

    let report = if args.dry_run {
        None
    } else {
        let mut progress = ui::ProgressLine::new();
        let result = output::write(plan, &args.input, &args.output, |event| {
            let WriteEvent::Progress { copy, done, total } = event;
            progress.show(&format!(
                "  {} / {} files · {}",
                ui::count(done),
                ui::count(total),
                copy.dest.display()
            ));
        });
        progress.clear();
        match result {
            Ok(report) => Some(report),
            Err(e) => {
                eprintln!("{} {e}", paint(ERROR, "✗ error:"));
                return ExitCode::FAILURE;
            }
        }
    };

    // What happened to each DAT entry.
    type Key = (usize, GameId);
    let mut copies: BTreeMap<Key, usize> = BTreeMap::new();
    for c in &plan.copies {
        *copies.entry((c.dat, c.game)).or_default() += 1;
    }
    let mut failed: BTreeMap<Key, String> = BTreeMap::new();
    for f in report.iter().flat_map(|r| &r.failed) {
        failed
            .entry((f.copy.dat, f.copy.game))
            .or_insert_with(|| f.error.to_string());
    }
    let mut skipped: BTreeMap<Key, String> = BTreeMap::new();
    for s in &plan.skipped {
        skipped
            .entry((s.dat, s.game))
            .or_insert_with(|| s.reason.to_string());
    }
    let excluded: BTreeMap<Key, &Exclusion> = plan
        .excluded
        .iter()
        .map(|e| ((e.dat, e.game), &e.reason))
        .collect();
    let found: BTreeMap<Key, &matching::FoundGame> =
        matched.all().map(|g| ((g.dat, g.game), g)).collect();

    let copied_word = if args.dry_run { "to copy" } else { "copied" };
    let mut totals = Totals::default();
    for (d, dat) in dats.iter().enumerate() {
        println!();
        println!(
            "  {}  {}",
            paint(BOLD, output::system_folder(dat)),
            paint(DIM, dat.system.no_intro_name())
        );
        for (g, game) in dat.games.iter().enumerate() {
            let key = (d, GameId(g));
            let (mark, note) = if let Some(reason) = excluded.get(&key) {
                totals.excluded += 1;
                let why = match reason {
                    Exclusion::Type(t) => t.flag_name(),
                    Exclusion::Region => "region",
                };
                (paint(DIM, "–"), paint(DIM, format!("left out: {why}")))
            } else if let Some(error) = failed.get(&key).or(skipped.get(&key)) {
                totals.failed += 1;
                (paint(ERROR, "✗"), paint(ERROR, error))
            } else if copies.contains_key(&key) {
                let g = found[&key];
                if g.is_complete() {
                    totals.copied += 1;
                    (paint(OK, "✓"), paint(DIM, copied_word))
                } else {
                    totals.partly += 1;
                    let missing = g.missing.len();
                    let all = missing + g.roms.len();
                    (
                        paint(WARN, "◐"),
                        paint(
                            WARN,
                            format!("{copied_word}, but {missing} of {all} files are missing"),
                        ),
                    )
                }
            } else {
                totals.missing += 1;
                (paint(DIM, "·"), paint(DIM, "missing"))
            };
            println!("  {mark} {}  {note}", game.name);
        }
    }

    println!();
    let mut parts = vec![format!(
        "{} {copied_word}",
        ui::plural(totals.copied, "entry", "entries")
    )];
    if totals.partly > 0 {
        parts.push(format!("{} partly", ui::count(totals.partly)));
    }
    if totals.excluded > 0 {
        parts.push(format!("{} left out", ui::count(totals.excluded)));
    }
    if totals.failed > 0 {
        parts.push(format!("{} failed", ui::count(totals.failed)));
    }
    parts.push(format!("{} missing", ui::count(totals.missing)));
    println!("  {}", parts.join(" · "));
    let (files, bytes) = match &report {
        Some(r) => (r.copied, r.bytes),
        None => (plan.copies.len(), plan.bytes()),
    };
    let verb = if args.dry_run {
        "would be copied"
    } else {
        "copied"
    };
    println!(
        "  {} {} {verb} ({})",
        paint(OK, "✓"),
        ui::plural(files, "file", "files"),
        ui::bytes(bytes)
    );

    if totals.failed > 0 {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

/// Counts of DAT entries by outcome.
#[derive(Default)]
struct Totals {
    copied: usize,
    partly: usize,
    excluded: usize,
    failed: usize,
    missing: usize,
}

/// A path relative to the input folder, for display.
fn shown(input: &Path, path: &Path) -> String {
    path.strip_prefix(input)
        .ok()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(path)
        .display()
        .to_string()
}

/// A loose file or archive entry, for display: `sub/a.zip › Game.sfc`.
fn shown_source(input: &Path, source: &Source) -> String {
    match source {
        Source::Loose { path } => shown(input, path),
        Source::Archived { archive, entry, .. } => format!("{} › {entry}", shown(input, archive)),
    }
}

/// Report what was found per system, as games, then duplicates, unknown
/// files and incomplete games. With `verbose`, list them.
fn print_matches(
    input: &Path,
    dats: &[Dat],
    scan: &ScanReport,
    matched: &MatchReport,
    verbose: bool,
) {
    println!("{}", paint(BOLD, "🎮 Matching"));
    let width = dats
        .iter()
        .map(|d| d.system.short_name().len())
        .max()
        .unwrap_or(0);
    for (i, d) in dats.iter().enumerate() {
        let versions: Vec<_> = matched.games.iter().filter(|g| g.dat == i).collect();
        let groups: std::collections::BTreeSet<_> = versions
            .iter()
            .filter_map(|g| d.group_of(g.game).map(|grp| grp.parent))
            .collect();
        let bios = matched.bios.iter().filter(|g| g.dat == i).count();
        let total = d
            .groups
            .iter()
            .filter(|grp| !d.game(grp.parent).is_bios)
            .count();
        let mut line = format!(
            "  {} {}  {} of {} ({})",
            paint(if groups.is_empty() { DIM } else { OK }, "✓"),
            paint(BOLD, format!("{:<width$}", d.system.short_name())),
            ui::count(groups.len()),
            ui::plural(total, "game", "games"),
            ui::plural(versions.len(), "version", "versions"),
        );
        if bios > 0 {
            line.push_str(&format!(" · {bios} BIOS"));
        }
        println!("{line}");
    }

    let name = |dat: usize, game| &dats[dat].game(game).name;
    let file = |f: &FileMatch| {
        let mut text = shown_source(input, &scan.files[f.file.0].source);
        if f.header.is_some() {
            text.push_str(" (with header)");
        }
        text
    };
    let hint = |n: usize| {
        if verbose || n == 0 {
            String::new()
        } else {
            format!("  {}", paint(DIM, "(use --verbose to see which)"))
        }
    };

    let identified: std::collections::BTreeSet<_> = matched
        .all()
        .flat_map(|g| &g.roms)
        .map(|r| r.chosen.file)
        .collect();
    println!();
    println!(
        "  {} {} identified",
        paint(OK, "✓"),
        ui::plural(identified.len(), "file", "files")
    );

    let duplicates = matched.duplicate_count();
    if duplicates > 0 {
        println!(
            "  {} {} of games you already have{}",
            paint(INFO, "⧉"),
            ui::plural(duplicates, "extra copy", "extra copies"),
            hint(duplicates)
        );
        if verbose {
            for g in matched.all() {
                for r in g.roms.iter().filter(|r| !r.duplicates.is_empty()) {
                    println!("    {}", name(g.dat, g.game));
                    println!("      {} {}", paint(OK, "✓"), file(&r.chosen));
                    for d in &r.duplicates {
                        println!("      {} {}", paint(DIM, "·"), paint(DIM, file(d)));
                    }
                }
            }
        }
    }

    let incomplete: Vec<_> = matched.all().filter(|g| !g.is_complete()).collect();
    if !incomplete.is_empty() {
        println!(
            "  {} {} only partly found{}",
            paint(WARN, "⚠"),
            ui::plural(incomplete.len(), "game", "games"),
            hint(incomplete.len())
        );
        if verbose {
            for g in incomplete {
                let roms = &dats[g.dat].game(g.game).roms;
                let missing: Vec<_> = g.missing.iter().map(|&r| roms[r].name.as_str()).collect();
                println!(
                    "    {}  {}",
                    name(g.dat, g.game),
                    paint(DIM, format!("missing: {}", missing.join(", ")))
                );
            }
        }
    }

    let unknown = &matched.unknown;
    if !unknown.is_empty() {
        println!(
            "  {} {} not recognized{}",
            paint(DIM, "?"),
            ui::plural(unknown.len(), "file", "files"),
            hint(unknown.len())
        );
        if verbose {
            let mut names: Vec<_> = unknown
                .iter()
                .map(|u| (shown_source(input, &u.source), u.looks_like_smd))
                .collect();
            names.sort();
            for (name, smd) in names {
                let note = if smd { "  (.smd)" } else { "" };
                println!("    {}{}", paint(DIM, name), paint(WARN, note));
            }
        }
    }
    let smd = unknown.iter().filter(|u| u.looks_like_smd).count();
    if smd > 0 {
        println!(
            "  {} {} like interleaved Mega Drive .smd, which momrom does not support yet",
            paint(WARN, "⚠"),
            ui::plural(smd, "file looks", "files look")
        );
    }
}

/// Scan the input. A terminal gets one progress line that is redrawn in
/// place. Then how many files were found and how many could not be read;
/// with `verbose`, also which ones could not be read, and why. Files that
/// cannot match anything in the DATs are not read at all.
fn scan_input(input: &Path, index: &Index, verbose: bool) -> Result<ScanReport, ScanError> {
    println!(
        "{}  {}",
        paint(BOLD, "🔍 Scanning"),
        paint(DIM, input.display())
    );
    let shown = |path: &Path| shown(input, path);
    let mut progress = ui::ProgressLine::new();
    // Files that cannot match any DAT entry are not read.
    let could_match = |size, crc| index.could_match(size, crc);
    let options = ScanOptions {
        candidate: Some(&could_match),
        ..ScanOptions::default()
    };
    let report = scan::scan_with(input, &options, |event| match event {
        ScanEvent::Progress(p) => {
            let percent = (p.done_bytes * 100)
                .checked_div(p.total_bytes)
                .unwrap_or(100);
            progress.show(&format!(
                "  {} / {} files · {percent}% · {}",
                ui::count(p.done_files),
                ui::count(p.total_files),
                shown(p.path)
            ));
        }
        ScanEvent::Started { .. }
        | ScanEvent::File(_)
        | ScanEvent::Unread(_)
        | ScanEvent::Problem(_) => {}
    })?;
    progress.clear();

    let sources = report
        .files
        .iter()
        .map(|f| &f.source)
        .chain(report.unread.iter().map(|f| &f.source));
    let archived = sources.filter(|s| s.is_archived()).count();
    let found = report.files.len() + report.unread.len();
    let mut summary = format!("{} found", ui::plural(found, "file", "files"));
    if archived > 0 {
        summary.push_str(&format!(" ({} in archives)", ui::count(archived)));
    }
    println!("  {} {summary}", paint(OK, "✓"));
    if !report.problems.is_empty() {
        let hint = if verbose {
            String::new()
        } else {
            format!("  {}", paint(DIM, "(use --verbose to see which)"))
        };
        println!(
            "  {} {} could not be read{hint}",
            paint(WARN, "⚠"),
            ui::plural(report.problems.len(), "file", "files")
        );
        if verbose {
            for p in &report.problems {
                println!("    {}  {}", problem_name(input, p), paint(DIM, &p.reason));
            }
        }
    }
    Ok(report)
}

/// `sub/broken.zip` or `sub/pack.7z › entry.sfc`, relative to the input.
fn problem_name(input: &Path, p: &ScanProblem) -> String {
    let path = shown(input, &p.path);
    match &p.entry {
        Some(entry) => format!("{path} › {entry}"),
        None => path,
    }
}

fn print_dats(path: &std::path::Path, loaded: &Loaded) {
    println!("{}  {}", paint(BOLD, "📚 DATs"), paint(DIM, path.display()));

    let width = loaded
        .dats
        .iter()
        .map(|d| d.system.short_name().len())
        .max()
        .unwrap_or(0);
    for d in &loaded.dats {
        let file = d
            .source
            .as_deref()
            .and_then(|p| p.file_name())
            .map(|f| f.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut line = format!(
            "  {} {}  {:>13}  {:>14}  {}",
            paint(OK, "✓"),
            paint(BOLD, format!("{:<width$}", d.system.short_name())),
            ui::plural(d.groups.len(), "game", "games"),
            ui::plural(d.games.len(), "version", "versions"),
            paint(DIM, file),
        );
        if !d.warnings.is_empty() {
            let notes = ui::plural(d.warnings.len(), "note", "notes");
            line.push_str(&format!("  {}", paint(WARN, format!("⚠ {notes}"))));
        }
        println!("{line}");
    }
    if loaded.dats.iter().any(|d| !d.warnings.is_empty()) {
        println!(
            "  {}",
            paint(
                DIM,
                "⚠ notes are small gaps in No-Intro's data that momrom works around."
            )
        );
    }

    if !loaded.skipped.is_empty() {
        println!();
        println!(
            "  {} {}",
            paint(DIM, "✗"),
            paint(
                DIM,
                format!(
                    "Skipped {}:",
                    ui::plural(loaded.skipped.len(), "file", "files")
                )
            )
        );
        for s in &loaded.skipped {
            let file = s
                .path
                .file_name()
                .map(|f| f.to_string_lossy().into_owned())
                .unwrap_or_default();
            println!("    {}  {}", file, paint(DIM, s.short_reason()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }
}
