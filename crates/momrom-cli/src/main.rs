//! `momrom`: a thin command-line layer over `momrom-core`.

mod dats;
mod ui;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anstream::{eprintln, println};
use clap::{Args, Parser, Subcommand};
use momrom_core::TrafficLight;
use momrom_core::dat::{self, Dat, ExcludableType};
use momrom_core::game_list::{self, GameList};
use momrom_core::matching::{self, FileMatch, Index, MatchReport};
use momrom_core::output::{self, Plan, Status, Totals, WriteEvent};
use momrom_core::scan::{
    self, Cache, ScanError, ScanEvent, ScanOptions, ScanProblem, ScanReport, Source,
};
use momrom_core::select::{self, Criterion, Filter, GroupChoice, Ranking};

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
    /// Copy every verified file into a clean folder. Every region and
    /// language is kept unless you filter with --regions or --languages;
    /// demos, betas and the like are left out unless you --include them.
    /// With --copy-leftovers, everything else goes to leftovers/, so you can
    /// delete the input after.
    Clean(CleanArgs),
    /// Check the DATs without copying anything: which are used, which are
    /// skipped and why, and which seem to be missing for the files in the
    /// input. On a terminal, offers to open the download pages and waits
    /// for the DATs.
    Dats(DatsArgs),
}

#[derive(Debug, Args)]
struct DatsArgs {
    /// A No-Intro Parent/Clone XML DAT (cartridges) or Redump DAT (discs),
    /// or a folder of them; zip files as downloaded work too. Without it,
    /// momrom uses the folder `dats` next to the input folder.
    #[arg(long, value_name = "FILE|DIR")]
    dat: Option<PathBuf>,

    /// Read every file again instead of using the checksum cache, and leave
    /// the cache as it is.
    #[arg(long)]
    no_cache: bool,

    /// List the files behind each count, e.g. which were not recognized.
    #[arg(long, short)]
    verbose: bool,

    /// Folder with your messy ROM and BIOS files. Never modified.
    input: PathBuf,
}

#[derive(Debug, Args)]
struct CleanArgs {
    #[command(flatten)]
    common: CommonArgs,

    /// Also copy every input file whose content is not in the collection
    /// (unknown files, betas, ...) to leftovers/ in the output folder, so
    /// the input can be deleted afterwards.
    #[arg(long)]
    copy_leftovers: bool,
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

    /// Only these games: a text file with one title per line, e.g. `Quest`,
    /// or `snes/Quest` for one system. For a small collection, e.g. for a
    /// handheld. Titles must match whole, ignoring case and punctuation;
    /// lines that match nothing stop the run, with suggestions.
    #[arg(long, value_name = "FILE")]
    games: Option<PathBuf>,
}

#[derive(Debug, Args)]
struct CommonArgs {
    /// A No-Intro Parent/Clone XML DAT (cartridges) or Redump DAT (discs),
    /// or a folder of them; zip files as downloaded work too. Without it,
    /// momrom uses the folder `dats` next to the input folder, and offers to
    /// open the download pages for the DATs your input needs.
    #[arg(long, value_name = "FILE|DIR")]
    dat: Option<PathBuf>,

    /// Regions to allow, best first, e.g. `Europe,USA,World`. Required by
    /// `1g1r`, which also ranks by this order. In `clean`, a filter that is
    /// off unless given.
    #[arg(long, value_delimiter = ',', value_name = "LIST")]
    regions: Option<Vec<String>>,

    /// Languages to allow, best first, e.g. `Sv,En`. Required by `1g1r`,
    /// which also ranks by this order. In `clean`, a filter that is off
    /// unless given. A version without language tags gets the language its
    /// region implies (USA is En, Japan is Ja, ...).
    #[arg(long, value_delimiter = ',', value_name = "LIST")]
    languages: Option<Vec<String>>,

    /// Types to include again that are excluded by default
    /// (e.g. beta,demo,proto).
    #[arg(long, value_delimiter = ',', value_name = "LIST")]
    include: Vec<ExcludableType>,

    /// Show what would be copied without writing anything to the output
    /// folder.
    #[arg(long)]
    dry_run: bool,

    /// Read every file again instead of using the checksum cache, and leave
    /// the cache as it is.
    #[arg(long)]
    no_cache: bool,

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
    let (name, args, order, leftovers, games) = match &cli.command {
        Command::OneGameOneRom(a) => match select::priority_order(&a.priority) {
            Ok(order) => ("1g1r", &a.common, Some(order), false, a.games.as_deref()),
            Err(e) => {
                eprintln!("{} {}", paint(ERROR, "✗ error:"), ui::safe(e));
                return ExitCode::FAILURE;
            }
        },
        Command::Clean(a) => ("clean", &a.common, None, a.copy_leftovers, None),
        Command::Dats(a) => return check_dats(a),
    };
    println!("{}", paint(BOLD, format!("momrom {name}")));
    println!();

    // Before anything else, also with --dry-run, so the user learns early
    // that a real run would stop.
    if let Err(e) = output::check_folders(&args.input, &args.output) {
        eprintln!("{} {}", paint(ERROR, "✗ error:"), ui::safe(e));
        return ExitCode::FAILURE;
    }

    let Some(mut dats) = dats::load(args.dat.as_deref(), &args.input, Some(&args.output)) else {
        return ExitCode::FAILURE;
    };
    // The user may add DATs after the scan (see `dats::missing`); the run
    // then starts over from here, before anything is written.
    loop {
        let mut loaded = dat::Loaded {
            dats: dats.loaded.dats.clone(),
            skipped: Vec::new(),
            unused_in_zips: 0,
        };

        // The first run, with no DATs yet: look at the input (names only,
        // since nothing can be recognized), so the pages offered fit it.
        if loaded.dats.is_empty() {
            let index = Index::new(&[]);
            println!();
            let report = match scan_input(&args.input, &index, args.verbose, !args.no_cache) {
                Ok(report) => report,
                Err(e) => {
                    eprintln!("{} {}", paint(ERROR, "✗ error:"), ui::safe(e));
                    return ExitCode::FAILURE;
                }
            };
            let matched = matching::match_files(&[], &index, &report);
            match dats::first_run(&dats, &args.input, &matched) {
                Some(new) => {
                    dats.loaded = new;
                    continue;
                }
                None => return ExitCode::FAILURE,
            }
        }

        // 1g1r ranks by region and language, and which come first is the
        // user's call: there are no defaults. Checked once the DATs are read,
        // so the error can list what they contain, but before scanning.
        if order.is_some() && (args.regions.is_none() || args.languages.is_none()) {
            let list = |set: std::collections::BTreeSet<String>| {
                set.into_iter().collect::<Vec<_>>().join(", ")
            };
            let (what, example, known) = match (&args.regions, &args.languages) {
                (None, None) => (
                    "the regions and languages",
                    "--regions Europe,USA,World --languages Sv,En",
                    vec![
                        ("Regions", list(dat::regions_in(&loaded.dats))),
                        ("Languages", select::language_list(&loaded.dats).join(", ")),
                    ],
                ),
                (None, _) => (
                    "the regions",
                    "--regions Europe,USA,World",
                    vec![("Regions", list(dat::regions_in(&loaded.dats)))],
                ),
                _ => (
                    "the languages",
                    "--languages Sv,En",
                    vec![("Languages", select::language_list(&loaded.dats).join(", "))],
                ),
            };
            eprintln!(
                "{} 1g1r needs {what} you want, best first, e.g. {example}",
                paint(ERROR, "✗ error:")
            );
            for (name, values) in known {
                eprintln!("  {name} in your DATs: {}", ui::safe(values));
            }
            return ExitCode::FAILURE;
        }

        let regions = match &args.regions {
            None => None,
            Some(regions) => match dat::resolve_regions(regions, &loaded.dats) {
                Ok(r) => Some(r),
                Err(e) => {
                    eprintln!("{} {}", paint(ERROR, "✗ error:"), ui::safe(e));
                    return ExitCode::FAILURE;
                }
            },
        };

        let languages = match &args.languages {
            None => None,
            Some(given) => match select::resolve_languages(given, &loaded.dats) {
                Ok(l) => Some(l),
                Err(e) => {
                    eprintln!("{} {}", paint(ERROR, "✗ error:"), ui::safe(e));
                    return ExitCode::FAILURE;
                }
            },
        };
        // 1g1r --games: cut the DATs down to the games on the list, before
        // scanning, so only files that can be one of them are read.
        if let Some(path) = games {
            match pick_games(path, &loaded.dats) {
                Some(dats) => loaded.dats = dats,
                None => return ExitCode::FAILURE,
            }
        }

        let index = Index::new(&loaded.dats);
        println!();
        let report = match scan_input(&args.input, &index, args.verbose, !args.no_cache) {
            Ok(report) => report,
            Err(e) => {
                eprintln!("{} {}", paint(ERROR, "✗ error:"), ui::safe(e));
                return ExitCode::FAILURE;
            }
        };

        let matched = matching::match_files(&loaded.dats, &index, &report);
        println!();
        print_matches(&args.input, &loaded.dats, &report, &matched, args.verbose);
        if let Some(new) = dats::missing(&dats, &args.input, &matched, dats::Then::Copy) {
            dats.loaded = new;
            continue;
        }

        let filter = Filter {
            regions,
            include: args.include.clone(),
            languages,
        };
        let (mut plan, choices) = match order {
            Some(order) => {
                let ranking = Ranking {
                    order,
                    regions: filter.regions.clone().unwrap_or_default(),
                    languages: filter.languages.clone().unwrap_or_default(),
                };
                let choices = if games.is_some() {
                    select::select_listed(&loaded.dats, &matched, &filter, &ranking)
                } else {
                    select::select(&loaded.dats, &matched, &filter, &ranking)
                };
                let plan = output::plan_1g1r(&loaded.dats, &report, &matched, &choices);
                (plan, Some(choices))
            }
            None => (
                output::plan_clean(&loaded.dats, &report, &matched, &filter),
                None,
            ),
        };
        plan.game_list = games.is_some();
        // clean --copy-leftovers: what is not in the collection goes to leftovers/,
        // so the input can be deleted. Without it, only count what is left behind.
        let mut left_behind = 0;
        if choices.is_none() {
            output::plan_leftovers(&mut plan, &args.input, &report, &matched);
            if !leftovers {
                left_behind = plan.leftovers.len() + plan.leftovers_skipped.len();
                plan.leftovers.clear();
                plan.leftovers_skipped.clear();
            }
        }
        println!();
        return copy_files(
            args,
            left_behind,
            &loaded.dats,
            &report,
            &matched,
            &plan,
            choices.as_deref(),
        );
    }
}

/// `momrom dats`: read the DATs, scan the input like a run does, and say
/// which DATs seem to be missing. Copies nothing and writes no reports;
/// only the checksum cache is updated.
fn check_dats(args: &DatsArgs) -> ExitCode {
    println!("{}", paint(BOLD, "momrom dats"));
    println!();
    if !args.input.is_dir() {
        eprintln!(
            "{} the input folder {} does not exist or is not a folder",
            paint(ERROR, "✗ error:"),
            ui::safe(args.input.display())
        );
        return ExitCode::FAILURE;
    }
    let Some(mut dats) = dats::load(args.dat.as_deref(), &args.input, None) else {
        return ExitCode::FAILURE;
    };
    loop {
        let index = Index::new(&dats.loaded.dats);
        println!();
        let report = match scan_input(&args.input, &index, args.verbose, !args.no_cache) {
            Ok(report) => report,
            Err(e) => {
                eprintln!("{} {}", paint(ERROR, "✗ error:"), ui::safe(e));
                return ExitCode::FAILURE;
            }
        };
        let matched = matching::match_files(&dats.loaded.dats, &index, &report);
        // The first run: nothing can be recognized, so only names were
        // looked at. Once there are DATs, check again with them.
        if dats.loaded.dats.is_empty() {
            match dats::first_run(&dats, &args.input, &matched) {
                Some(new) => {
                    dats.loaded = new;
                    continue;
                }
                None => return ExitCode::FAILURE,
            }
        }
        println!();
        print_matches(
            &args.input,
            &dats.loaded.dats,
            &report,
            &matched,
            args.verbose,
        );
        match dats::missing(&dats, &args.input, &matched, dats::Then::Check) {
            Some(new) => dats.loaded = new,
            None => return ExitCode::SUCCESS,
        }
    }
}

/// Copy (or, with --dry-run, only plan), then print totals per system.
/// What happened to each DAT entry, and which files were not recognized, go
/// to the reports in the output folder; a dry run writes nothing, so it
/// only prints the totals.
fn copy_files(
    args: &CommonArgs,
    left_behind: usize,
    dats: &[Dat],
    scan: &ScanReport,
    matched: &MatchReport,
    plan: &Plan,
    choices: Option<&[GroupChoice]>,
) -> ExitCode {
    let title = if args.dry_run {
        "📦 Dry run (nothing is written)"
    } else {
        "📦 Copying"
    };
    println!(
        "{}  {}",
        paint(BOLD, title),
        paint(DIM, ui::safe(args.output.display()))
    );

    // Whether the output folder fits this run: empty, or an earlier run of
    // the same plan that can be continued. Before anything is written, also
    // for a dry run.
    let mut progress = ui::ProgressLine::new();
    let checked = output::check_output(plan, &args.output, |done, total| {
        progress.show(&format!(
            "  Checking the output folder: {} / {} files",
            ui::count(done),
            ui::count(total)
        ));
    });
    progress.clear();
    let existing = match checked {
        Ok(existing) => existing,
        Err(e) => {
            eprintln!("{} {}", paint(ERROR, "✗ error:"), ui::safe(&e));
            if let output::FolderError::DoesNotFit { files, .. } = &e {
                const SHOWN: usize = 20;
                for f in files.iter().take(SHOWN) {
                    eprintln!(
                        "    {}  {}",
                        ui::safe(f.path.display()),
                        paint(DIM, f.misfit.kind())
                    );
                }
                if files.len() > SHOWN {
                    eprintln!("    … and {} more", ui::count(files.len() - SHOWN));
                }
            }
            return ExitCode::FAILURE;
        }
    };
    if existing.files() > 0 {
        println!(
            "  {} {} ({}) already in the output from an earlier run",
            paint(OK, "✓"),
            ui::plural(existing.files(), "file", "files"),
            ui::bytes(existing.bytes()),
        );
    }

    // Room on the disk, before anything is written, also for a dry run.
    match output::space(plan, &args.output, &existing) {
        Ok(space) if !space.fits() => {
            let message = format!(
                "the copies need {}, but the disk with the output folder has {} free. Free up space or choose a folder on another disk.",
                ui::bytes(space.needed),
                ui::bytes(space.available)
            );
            if args.dry_run {
                println!("  {} A real run would stop: {message}", paint(WARN, "⚠"));
            } else {
                eprintln!("{} {message}", paint(ERROR, "✗ error:"));
                return ExitCode::FAILURE;
            }
        }
        Ok(_) => {}
        // Not knowing is no reason to stop; a full disk still stops the copying.
        Err(e) => println!(
            "  {} could not check the free space: {}",
            paint(WARN, "⚠"),
            ui::safe(e)
        ),
    }

    let written = if args.dry_run {
        None
    } else {
        let mut progress = ui::ProgressLine::new();
        let result = output::write(plan, &args.input, &args.output, &existing, |event| {
            let (dest, done, total) = match event {
                WriteEvent::Progress { copy, done, total } => (&copy.dest, done, total),
                WriteEvent::Leftover { copy, done, total } => (&copy.dest, done, total),
            };
            progress.show(&format!(
                "  {} / {} files · {}",
                ui::count(done),
                ui::count(total),
                ui::safe(dest.display())
            ));
        });
        progress.clear();
        match result {
            Ok(report) => Some(report),
            Err(e) => {
                eprintln!("{} {}", paint(ERROR, "✗ error:"), ui::safe(e));
                return ExitCode::FAILURE;
            }
        }
    };
    let outcomes = output::outcomes(dats, scan, matched, plan, written.as_ref());

    let copied = if args.dry_run { "to copy" } else { "copied" };
    let width = dats
        .iter()
        .map(|d| output::system_folder(d).len())
        .max()
        .unwrap_or(0);
    for (i, d) in dats.iter().enumerate() {
        let system = paint(BOLD, format!("{:<width$}", output::system_folder(d)));
        if let Some(choices) = choices {
            let count = |light| {
                choices
                    .iter()
                    .filter(|c| c.dat == i && c.light == light)
                    .count()
            };
            let parts = [
                (TrafficLight::Green, "🟢", OK),
                (TrafficLight::Yellow, "🟡", WARN),
                (TrafficLight::Orange, "🟠", WARN),
                (TrafficLight::Red, "🔴", DIM),
            ]
            .map(|(light, dot, style)| format!("{dot} {}", paint(style, ui::count(count(light)))));
            println!("  {system}  {}", parts.join("  "));
            continue;
        }
        let t = Totals::of(outcomes.iter().filter(|o| o.dat == i));
        let mut parts = vec![format!("{} {copied}", ui::count(t.copied))];
        if t.left_out > 0 {
            parts.push(format!("{} filtered out", ui::count(t.left_out)));
        }
        if t.failed > 0 {
            parts.push(paint(ERROR, format!("{} failed", ui::count(t.failed))));
        }
        parts.push(format!("{} missing", ui::count(t.missing)));
        println!("  {system}  {}", parts.join(" · "));
    }
    if choices.is_some() {
        println!(
            "  {}",
            paint(
                DIM,
                "🟢 best version found · 🟡 a better version is missing · 🟠 only left-out versions · 🔴 not found"
            )
        );
    }

    let (files, bytes) = match &written {
        Some(r) => (r.copied, r.bytes),
        None => {
            let mut dests = std::collections::HashSet::new();
            plan.copies
                .iter()
                .filter(|c| !existing.contains(&c.dest) && dests.insert(&c.dest))
                .fold((0, 0), |(n, b), c| (n + 1, b + c.size))
        }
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

    let generated = written.as_ref().map_or_else(
        || {
            plan.generated
                .iter()
                .filter(|g| !existing.contains(&g.dest))
                .count()
        },
        |r| r.generated,
    );
    if generated > 0 {
        let verb = if args.dry_run {
            "would be written"
        } else {
            "written"
        };
        println!(
            "  {} {} {verb} by momrom (cue sheets that match the DAT, and playlists)",
            paint(OK, "✓"),
            ui::plural(generated, "file", "files"),
        );
    }
    let followers = written.as_ref().map_or_else(
        || {
            plan.followers
                .iter()
                .filter(|f| !existing.contains(&f.dest))
                .count()
        },
        |r| r.followers_copied,
    );
    if followers > 0 {
        println!(
            "  {} {} {verb} with their discs, under the disc's name",
            paint(OK, "✓"),
            ui::plural(followers, ".sbi file", ".sbi files"),
        );
    }

    let leftovers_folder = format!("{}/", output::LEFTOVERS_FOLDER);
    let (kept, kept_bytes) = match &written {
        Some(r) => (r.leftovers_copied, r.leftovers_bytes),
        None => plan
            .leftovers
            .iter()
            .filter(|c| !existing.contains(&c.dest))
            .fold((0, 0), |(n, b), c| (n + 1, b + c.size)),
    };
    if kept > 0 {
        println!(
            "  {} {} {verb} to {leftovers_folder} ({})",
            paint(OK, "✓"),
            ui::plural(kept, "other file", "other files"),
            ui::bytes(kept_bytes)
        );
    }

    // Problems are always shown, not only in the report.
    let failed: Vec<_> = outcomes
        .iter()
        .filter_map(|o| match &o.status {
            Status::Failed(e) => Some((dats[o.dat].game(o.game).name.as_str(), e)),
            _ => None,
        })
        .collect();
    if !failed.is_empty() {
        println!(
            "  {} {} could not be copied:",
            paint(ERROR, "✗"),
            ui::plural(failed.len(), "game", "games")
        );
        for (game, error) in &failed {
            println!("    {}  {}", ui::safe(game), paint(DIM, ui::safe(error)));
        }
    }

    let mut not_kept: Vec<(String, String)> = plan
        .leftovers_skipped
        .iter()
        .map(|s| (kept_name(&args.input, &s.from), s.reason.to_string()))
        .collect();
    not_kept.extend(
        written
            .iter()
            .flat_map(|w| &w.leftovers_failed)
            .map(|f| (kept_name(&args.input, &f.copy.from), f.error.to_string())),
    );
    let followers_failed: Vec<(String, String)> = written
        .iter()
        .flat_map(|w| &w.followers_failed)
        .map(|f| (kept_name(&args.input, &f.copy.from), f.error.to_string()))
        .collect();
    if !followers_failed.is_empty() {
        println!(
            "  {} {} could not be copied with their discs:",
            paint(ERROR, "✗"),
            ui::plural(followers_failed.len(), "file", "files")
        );
        for (name, error) in &followers_failed {
            println!("    {name}  {}", paint(DIM, ui::safe(error)));
        }
    }
    if !not_kept.is_empty() {
        println!(
            "  {} {} could not be copied to {leftovers_folder}:",
            paint(ERROR, "✗"),
            ui::plural(not_kept.len(), "file", "files")
        );
        for (name, error) in &not_kept {
            println!("    {name}  {}", paint(DIM, ui::safe(error)));
        }
    }

    // Whether the input could be deleted now (clean only).
    if left_behind > 0 {
        println!(
            "  {} {} not in the output.",
            paint(WARN, "⚠"),
            ui::plural(left_behind, "other file is", "other files are"),
        );
        println!("    To copy them too, run the same command again with --copy-leftovers.");
    } else if choices.is_none()
        && failed.is_empty()
        && not_kept.is_empty()
        && followers_failed.is_empty()
    {
        let state = if args.dry_run { "would be" } else { "is now" };
        println!(
            "  {} Every input file {state} in the output.",
            paint(OK, "✓")
        );
    }

    let Some(written) = &written else {
        return ExitCode::SUCCESS;
    };
    match output::write_reports(
        &args.output,
        &args.input,
        dats,
        scan,
        matched,
        &outcomes,
        choices,
        plan,
        written,
    ) {
        Ok(paths) => {
            for path in paths {
                println!("  📄 {}", ui::safe(path.display()));
            }
        }
        Err(e) => {
            eprintln!(
                "{} could not write the reports: {}",
                paint(ERROR, "✗ error:"),
                ui::safe(e)
            );
            return ExitCode::FAILURE;
        }
    }
    if failed.is_empty() && not_kept.is_empty() && followers_failed.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// A path relative to the input folder, for display.
fn shown(input: &Path, path: &Path) -> String {
    ui::safe(
        path.strip_prefix(input)
            .ok()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(path)
            .display(),
    )
}

/// A loose file or archive entry, for display: `sub/a.zip › Game.sfc`.
fn shown_source(input: &Path, source: &Source) -> String {
    match source {
        Source::Loose { path } => shown(input, path),
        Source::Archived { archive, entry, .. } => {
            format!("{} › {}", shown(input, archive), ui::safe(entry))
        }
    }
}

/// A file bound for leftovers/, for display.
fn kept_name(input: &Path, from: &output::Kept) -> String {
    match from {
        output::Kept::File(path) => shown(input, path),
        output::Kept::Entry { archive, entry, .. } => {
            format!("{} › {}", shown(input, archive), ui::safe(entry))
        }
    }
}

/// Report what was found per system, as games, then duplicates, unknown
/// files. With `verbose`, list them.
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

    let name = |dat: usize, game| ui::safe(&dats[dat].game(game).name);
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
            ui::plural(duplicates, "duplicate", "duplicates"),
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

    // Tracks of discs whose data track was not found: such a track is
    // often the same on many discs, so it alone does not make a disc found.
    let strays = &matched.without_data_track;
    if !strays.is_empty() {
        println!(
            "  {} {} of discs whose data track was not found",
            paint(DIM, "?"),
            ui::plural(strays.len(), "track", "tracks"),
        );
        if verbose {
            let mut names: Vec<_> = strays
                .iter()
                .map(|f| shown_source(input, &scan.files[f.0].source))
                .collect();
            names.sort();
            for name in names {
                println!("    {}", paint(DIM, name));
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
                .map(|u| shown_source(input, &u.source))
                .collect();
            names.sort();
            for name in names {
                println!("    {}", paint(DIM, name));
            }
        }
    }
}

/// Scan the input. A terminal gets one progress line that is redrawn in
/// place. Then how many files were found and how many could not be read;
/// with `verbose`, also which ones could not be read, and why. Files that
/// cannot match anything in the DATs are not read at all.
fn scan_input(
    input: &Path,
    index: &Index,
    verbose: bool,
    use_cache: bool,
) -> Result<ScanReport, ScanError> {
    println!(
        "{}  {}",
        paint(BOLD, "🔍 Scanning"),
        paint(DIM, ui::safe(input.display()))
    );
    let shown = |path: &Path| shown(input, path);
    let mut progress = ui::ProgressLine::new();
    // Files that cannot match any DAT entry are not read.
    let could_match = |size, crc| index.could_match(size, crc);
    let options = ScanOptions {
        candidate: Some(&could_match),
        ..ScanOptions::default()
    };
    // The checksum cache. It is only a cache: if it cannot be read or
    // written, everything is read as without it.
    let cache_path = use_cache.then(Cache::default_path).flatten();
    let mut cache = cache_path.as_deref().map(|p| {
        Cache::load(p).unwrap_or_else(|e| {
            println!(
                "  {} could not read the checksum cache {}: {}",
                paint(WARN, "⚠"),
                ui::safe(p.display()),
                ui::safe(e)
            );
            Cache::default()
        })
    });
    let on_event = |event: ScanEvent<'_>| match event {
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
    };
    let report = match (cache.as_mut(), &cache_path) {
        (Some(cache), Some(path)) => scan::scan_cached(
            input,
            &options,
            cache,
            Some(scan::CacheSaving::new(path)),
            on_event,
        )?,
        _ => scan::scan_with(input, &options, on_event)?,
    };
    if let (Some(e), Some(path)) = (&report.cache_error, &cache_path) {
        progress.clear();
        println!(
            "  {} could not save the checksum cache {}: {}",
            paint(WARN, "⚠"),
            ui::safe(path.display()),
            ui::safe(e)
        );
    }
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
    if report.from_cache > 0 {
        summary.push_str(&format!(
            " · {} unchanged since last time",
            ui::count(report.from_cache)
        ));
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
                println!(
                    "    {}  {}",
                    problem_name(input, p),
                    paint(DIM, ui::safe(&p.reason))
                );
            }
        }
    }
    Ok(report)
}

/// `sub/broken.zip` or `sub/pack.7z › entry.sfc`, relative to the input.
fn problem_name(input: &Path, p: &ScanProblem) -> String {
    let path = shown(input, &p.path);
    match &p.entry {
        Some(entry) => format!("{path} › {}", ui::safe(entry)),
        None => path,
    }
}

/// Read the game list and cut the DATs down to the games it picks. `None`
/// (after printing why) if the list cannot be read, names no games, or has
/// lines that match no game.
fn pick_games(path: &Path, dats: &[Dat]) -> Option<Vec<Dat>> {
    println!();
    println!(
        "{}  {}",
        paint(BOLD, "📋 Game list"),
        paint(DIM, ui::safe(path.display()))
    );
    let text = match std::fs::read(path) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(e) => {
            eprintln!(
                "{} could not read the game list: {}",
                paint(ERROR, "✗ error:"),
                ui::safe(e)
            );
            return None;
        }
    };
    let list = GameList::parse(&text);
    if list.entries.is_empty() {
        eprintln!(
            "{} the game list names no games. Write one title per line, e.g. `Quest`, or `snes/Quest` for one system.",
            paint(ERROR, "✗ error:")
        );
        return None;
    }
    match game_list::resolve(&list, dats) {
        Ok(picked) => {
            println!(
                "  {} {} picked by {}",
                paint(OK, "✓"),
                ui::plural(picked.len(), "game", "games"),
                ui::plural(list.entries.len(), "line", "lines"),
            );
            Some(game_list::retain(dats, &picked))
        }
        Err(e) => {
            eprintln!("{} {}", paint(ERROR, "✗ error:"), ui::safe(&e));
            for u in &e.0 {
                eprintln!(
                    "    line {}: {}  {}",
                    u.entry.line,
                    ui::safe(&u.entry.text),
                    paint(DIM, ui::safe(&u.problem))
                );
            }
            let names: Vec<&str> = dat::System::ALL
                .into_iter()
                .map(output::folder_of)
                .collect();
            eprintln!(
                "  Name a system before a `/`, e.g. `snes/Quest`: {}",
                names.join(", ")
            );
            None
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
