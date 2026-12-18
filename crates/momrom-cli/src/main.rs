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
use momrom_core::matching::{self, Index, MatchReport};
use momrom_core::output::{self, Plan, Status, WriteEvent};
use momrom_core::scan::{self, Cache, ScanError, ScanEvent, ScanOptions, ScanProblem, ScanReport};
use momrom_core::select::{self, Criterion, Exclusion, Filter, GroupChoice, Ranking};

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

    /// When a disc is found both as a CHD or CSO and as its uncompressed
    /// files (bin/cue, iso), copy the uncompressed files. By default the
    /// CHD or CSO is copied, which is smaller.
    #[arg(long)]
    prefer_uncompressed: bool,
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

    /// Write only the reports, so you can look at them first: nothing is
    /// copied. Run the same command without it to copy.
    #[arg(long)]
    report_only: bool,

    /// Read every file again instead of trusting the checksum cache, and
    /// store the fresh checksums in it. Use it if you think the cache is
    /// wrong.
    #[arg(long)]
    no_cache: bool,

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
                eprintln!("{} {}", ui::error_mark(), ui::safe(e));
                return ExitCode::FAILURE;
            }
        },
        Command::Clean(a) => ("clean", &a.common, None, a.copy_leftovers, None),
    };
    // A disc found both compressed and uncompressed: `clean` keeps the
    // files the DAT lists, `1g1r` the compressed form devices read unless
    // asked otherwise.
    let form = match &cli.command {
        Command::OneGameOneRom(a) if !a.prefer_uncompressed => matching::DiscForm::Compressed,
        _ => matching::DiscForm::Uncompressed,
    };
    println!("{}", paint(BOLD, format!("MOMROM {}", name.to_uppercase())));
    println!();

    // Before anything else, also with --report-only, so the user learns early
    // that a real run would stop.
    if let Err(e) = output::check_folders(&args.input, &args.output) {
        eprintln!("{} {}", ui::error_mark(), ui::safe(e));
        return ExitCode::FAILURE;
    }

    let Some(mut dats) = dats::load(args.dat.as_deref(), &args.input, &args.output) else {
        return ExitCode::FAILURE;
    };
    // With --no-cache the first scan forgets what the cache knows about the
    // input and reads everything again. A scan after the run starts over
    // uses what that scan stored.
    let mut refresh_cache = args.no_cache;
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
            let report = match scan_input(&args.input, &index, refresh_cache) {
                Ok(report) => {
                    refresh_cache = false;
                    report
                }
                Err(e) => {
                    eprintln!("{} {}", ui::error_mark(), ui::safe(e));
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
            let list =
                |set: std::collections::BTreeSet<String>| set.into_iter().collect::<Vec<_>>();
            let (what, example, known) = match (&args.regions, &args.languages) {
                (None, None) => (
                    "the regions and languages",
                    "--regions Europe,USA,World --languages Sv,En",
                    vec![
                        ("Regions", list(dat::regions_in(&loaded.dats))),
                        ("Languages", select::language_list(&loaded.dats)),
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
                    vec![("Languages", select::language_list(&loaded.dats))],
                ),
            };
            eprintln!(
                "{} 1g1r needs {what} you want, best first, e.g. {example}",
                ui::error_mark()
            );
            for (name, values) in known {
                let values: Vec<String> = values.iter().map(ui::safe).collect();
                eprintln!();
                eprintln!("  {}", paint(BOLD, format!("{name} in your DATs:")));
                for line in ui::grid(&values, 4) {
                    eprintln!("{line}");
                }
            }
            return ExitCode::FAILURE;
        }

        let regions = match &args.regions {
            None => None,
            Some(regions) => match dat::resolve_regions(regions, &loaded.dats) {
                Ok(r) => Some(r),
                Err(e) => {
                    eprintln!("{} {}", ui::error_mark(), ui::safe(e));
                    return ExitCode::FAILURE;
                }
            },
        };

        let languages = match &args.languages {
            None => None,
            Some(given) => match select::resolve_languages(given, &loaded.dats) {
                Ok(l) => Some(l),
                Err(e) => {
                    eprintln!("{} {}", ui::error_mark(), ui::safe(e));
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
        let report = match scan_input(&args.input, &index, refresh_cache) {
            Ok(report) => {
                refresh_cache = false;
                report
            }
            Err(e) => {
                eprintln!("{} {}", ui::error_mark(), ui::safe(e));
                return ExitCode::FAILURE;
            }
        };

        let mut progress = ui::ProgressLine::new();
        progress.show("  Matching the files against the DATs...");
        let matched = matching::match_files_with(&loaded.dats, &index, &report, form);
        progress.clear();
        println!();
        print_matches(&loaded.dats, &matched);
        if let Some(new) = dats::missing(&dats, &args.input, &matched) {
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

/// Copy (or, with --report-only, only plan), then print totals per system.
/// What happened to each DAT entry, and which files were not recognized, go
/// to the reports in the output folder, also with --report-only.
fn copy_files(
    args: &CommonArgs,
    left_behind: usize,
    dats: &[Dat],
    scan: &ScanReport,
    matched: &MatchReport,
    plan: &Plan,
    choices: Option<&[GroupChoice]>,
) -> ExitCode {
    let mut detail = ui::safe(args.output.display());
    if args.report_only {
        detail.push_str("  (report only: nothing is copied)");
    }
    println!("{}", ui::heading("📦", "Copying", Some(&detail)));

    // Whether the output folder fits this run: empty, or an earlier run of
    // the same plan that can be continued. Before anything is written, also
    // with --report-only.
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
            eprintln!("{} {}", ui::error_mark(), ui::safe(&e));
            if let output::FolderError::DoesNotFit { files, .. } = &e {
                for f in files {
                    eprintln!(
                        "     {}\n       {}",
                        ui::safe(f.path.display()),
                        paint(DIM, f.misfit.kind())
                    );
                }
            }
            return ExitCode::FAILURE;
        }
    };
    if existing.files() > 0 {
        println!(
            "  {} {} ({}) already in the output from an earlier run",
            paint(OK, "✓ "),
            ui::plural(existing.files(), "file", "files"),
            ui::bytes(existing.bytes()),
        );
    }

    // Room on the disk, before anything is written, also with --report-only.
    match output::space(plan, &args.output, &existing) {
        Ok(space) if !space.fits() => {
            let message = format!(
                "the copies need {}, but the disk with the output folder has {} free. Free up space or choose a folder on another disk.",
                ui::bytes(space.needed),
                ui::bytes(space.available)
            );
            if args.report_only {
                println!("  {} A real run would stop: {message}", paint(WARN, "❗"));
            } else {
                eprintln!("{} {message}", ui::error_mark());
                return ExitCode::FAILURE;
            }
        }
        Ok(_) => {}
        // Not knowing is no reason to stop; a full disk still stops the copying.
        Err(e) => println!(
            "  {} could not check the free space: {}",
            paint(WARN, "❗"),
            ui::safe(e)
        ),
    }

    let written = if args.report_only {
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
                eprintln!("{} {}", ui::error_mark(), ui::safe(e));
                return ExitCode::FAILURE;
            }
        }
    };
    let outcomes = output::outcomes(dats, scan, matched, plan, written.as_ref());

    print_totals(dats, &outcomes, choices, args.report_only);
    println!();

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
    let verb = if args.report_only {
        "would be copied"
    } else {
        "copied"
    };
    println!(
        "  {} {} {verb} ({})",
        paint(OK, "✓ "),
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
        let verb = if args.report_only {
            "would be written"
        } else {
            "written"
        };
        println!(
            "  {} {} {verb} by momrom (cue sheets that match the DAT, and playlists)",
            paint(OK, "✓ "),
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
            paint(OK, "✓ "),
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
            paint(OK, "✓ "),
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
        eprintln!(
            "  {} {} could not be copied:",
            paint(ERROR, "❌"),
            ui::plural(failed.len(), "game", "games")
        );
        for (game, error) in &failed {
            eprintln!(
                "     {}\n       {}",
                ui::safe(game),
                paint(DIM, ui::safe(error))
            );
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
        eprintln!(
            "  {} {} could not be copied with their discs:",
            paint(ERROR, "❌"),
            ui::plural(followers_failed.len(), "file", "files")
        );
        for (name, error) in &followers_failed {
            eprintln!("     {name}\n       {}", paint(DIM, ui::safe(error)));
        }
    }
    if !not_kept.is_empty() {
        eprintln!(
            "  {} {} could not be copied to {leftovers_folder}:",
            paint(ERROR, "❌"),
            ui::plural(not_kept.len(), "file", "files")
        );
        for (name, error) in &not_kept {
            eprintln!("     {name}\n       {}", paint(DIM, ui::safe(error)));
        }
    }

    // Whether the input could be deleted now (clean only).
    if left_behind > 0 {
        println!(
            "  {} {} not in the output.",
            paint(WARN, "❗"),
            ui::plural(left_behind, "other file is", "other files are"),
        );
        println!("     To copy them too, run the same command again with --copy-leftovers.");
    } else if choices.is_none()
        && failed.is_empty()
        && not_kept.is_empty()
        && followers_failed.is_empty()
    {
        let state = if args.report_only {
            "would be"
        } else {
            "is now"
        };
        println!(
            "  {} Every input file {state} in the output.",
            paint(OK, "✓ ")
        );
    }

    let planned = output::WriteReport::default();
    match output::write_reports(
        &args.output,
        &args.input,
        dats,
        scan,
        matched,
        &outcomes,
        choices,
        plan,
        written.as_ref().unwrap_or(&planned),
    ) {
        Ok(paths) => {
            println!();
            println!(
                "{}",
                ui::heading("📄", "Reports", Some(&ui::safe(args.output.display())))
            );
            for name in paths.iter().filter_map(|p| p.file_name()) {
                println!("  {}", ui::safe(name.to_string_lossy()));
            }
            if args.report_only {
                println!();
                println!(
                    "{} {}",
                    paint(WARN, "❗"),
                    paint(
                        BOLD,
                        "Report only: nothing was copied. Run the same command without --report-only to copy."
                    )
                );
            }
        }
        Err(e) => {
            eprintln!(
                "{} could not write the reports: {}",
                ui::error_mark(),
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

/// One line per system: in `1g1r` its traffic lights, in `clean` its
/// games by what happened to them, both with the BIOS files copied. With
/// more than one system, a line with the totals follows.
fn print_totals(
    dats: &[Dat],
    outcomes: &[output::Outcome],
    choices: Option<&[GroupChoice]>,
    report_only: bool,
) {
    use std::collections::HashMap;
    let status: HashMap<(usize, dat::GameId), &Status> = outcomes
        .iter()
        .map(|o| ((o.dat, o.game), &o.status))
        .collect();
    // BIOS files found per system: copied, and (in 1g1r, for a system it
    // copies no game of) left out.
    let bios_count = |want: fn(&Status) -> bool| -> Vec<usize> {
        (0..dats.len())
            .map(|i| {
                outcomes
                    .iter()
                    .filter(|o| o.dat == i && dats[i].game(o.game).is_bios && want(&o.status))
                    .count()
            })
            .collect()
    };
    let bios = bios_count(|s| matches!(s, Status::Copied));
    let bios_skipped = bios_count(|s| {
        matches!(s, Status::LeftOut(_) | Status::NotChosen(_))
            && !matches!(s, Status::LeftOut(Exclusion::NoStandardName))
    });
    // 1g1r leaves out the BIOS files no emulator would find.
    let unnamed: usize = bios_count(|s| matches!(s, Status::LeftOut(Exclusion::NoStandardName)))
        .iter()
        .sum();
    let any_bios = bios.iter().chain(&bios_skipped).any(|&n| n > 0);
    let any_skipped = bios_skipped.iter().any(|&n| n > 0);
    let copied = if report_only { "to copy" } else { "copied" };

    // Per system: the numbers of each column, then the BIOS count.
    let mut numbers: Vec<Vec<usize>> = Vec::new();
    let columns: Vec<(&str, &str, anstyle::Style)> = match choices {
        Some(choices) => {
            let lights = [
                (TrafficLight::Green, "🟢", OK),
                (TrafficLight::Yellow, "🟡", WARN),
                (TrafficLight::Orange, "🟠", WARN),
                (TrafficLight::Red, "🔴", ERROR),
            ];
            for i in 0..dats.len() {
                numbers.push(
                    lights
                        .iter()
                        .map(|(light, _, _)| {
                            choices
                                .iter()
                                .filter(|c| c.dat == i && c.light == *light)
                                .count()
                        })
                        .collect(),
                );
            }
            lights
                .iter()
                .map(|(_, dot, style)| (*dot, "", *style))
                .collect()
        }
        None => {
            let mut any_failed = false;
            for (i, d) in dats.iter().enumerate() {
                // A game counts once: copied if any version was, otherwise
                // failed, filtered out or missing.
                let mut n = [0; 4];
                for group in d.groups.iter().filter(|g| !d.game(g.parent).is_bios) {
                    let of = |want: fn(&Status) -> bool| {
                        group
                            .members
                            .iter()
                            .any(|g| status.get(&(i, *g)).is_some_and(|s| want(s)))
                    };
                    let k = if of(|s| matches!(s, Status::Copied)) {
                        0
                    } else if of(|s| matches!(s, Status::Failed(_))) {
                        1
                    } else if of(|s| matches!(s, Status::LeftOut(_))) {
                        2
                    } else {
                        3
                    };
                    n[k] += 1;
                }
                any_failed |= n[1] > 0;
                numbers.push(n.to_vec());
            }
            let mut all = vec![
                ("", copied, OK),
                ("", "failed", ERROR),
                ("", "filtered out", WARN),
                ("", "missing", DIM),
            ];
            if !any_failed {
                all.remove(1);
                for n in &mut numbers {
                    n.remove(1);
                }
            }
            all
        }
    };
    let mut names: Vec<String> = dats
        .iter()
        .map(|d| d.system.short_name().to_string())
        .collect();
    let mut bios = bios;
    let mut bios_skipped = bios_skipped;
    if dats.len() > 1 {
        let width = numbers[0].len();
        numbers.push(
            (0..width)
                .map(|c| numbers.iter().map(|n| n[c]).sum())
                .collect(),
        );
        names.push("TOTAL".to_string());
        bios.push(bios.iter().sum());
        bios_skipped.push(bios_skipped.iter().sum());
    }
    let rows: Vec<Vec<Option<ui::Cell>>> =
        numbers
            .iter()
            .zip(bios.iter().zip(&bios_skipped))
            .map(|(n, (&b, &skipped))| {
                let mut row: Vec<Option<ui::Cell>> = n
                    .iter()
                    .zip(&columns)
                    .enumerate()
                    .map(|(c, (&n, &(mark, label, style)))| {
                        let label = if c == 0 && choices.is_none() {
                            format!("{} {label}", if n == 1 { "game" } else { "games" })
                        } else {
                            label.to_string()
                        };
                        Some(ui::Cell {
                            mark: mark.to_string(),
                            mark_style: anstyle::Style::new(),
                            n,
                            label,
                            style,
                        })
                    })
                    .collect();
                if any_bios {
                    let found = b + skipped > 0 || unnamed > 0;
                    let label = format!("BIOS {copied}");
                    row.push(found.then(|| ui::Cell::counted(b, &label, &label)));
                    if any_skipped {
                        row.push(found.then(|| {
                            ui::Cell::counted(skipped, "BIOS not needed", "BIOS not needed")
                        }));
                    }
                }
                row
            })
            .collect();
    let width = names.iter().map(|n| n.chars().count()).max().unwrap_or(0);
    let lines = ui::columns(&rows);
    let total_at = (dats.len() > 1).then_some(dats.len());
    for (i, (name, line)) in names.iter().zip(lines).enumerate() {
        if Some(i) == total_at {
            println!("  {}", paint(DIM, "─".repeat(width)));
        }
        println!(
            "  {}   {}",
            paint(BOLD, format!("{name:<width$}")),
            line.trim_end()
        );
    }
    if unnamed > 0 {
        println!();
        let not = if report_only { "would not be" } else { "not" };
        let them = if unnamed == 1 { "it" } else { "them" };
        println!(
            "  {} {} BIOS {not} copied: no emulator looks for {them} by name. `clean` keeps every one.",
            paint(WARN, "❗"),
            ui::count(unnamed),
        );
    }
    if choices.is_some() {
        println!();
        let is = if report_only { "would be" } else { "is" };
        for line in [
            format!("🟢 the best version {is} copied"),
            format!("🟡 the best version you have {is} copied (a better one is missing)"),
            format!("🟠 nothing {is} copied (only versions you left out were found)"),
            format!("🔴 nothing {is} copied (no version was found)"),
        ] {
            println!("  {}", paint(DIM, line));
        }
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

/// A file bound for leftovers/, for display.
fn kept_name(input: &Path, from: &output::Kept) -> String {
    match from {
        output::Kept::File(path) => shown(input, path),
        output::Kept::Entry { archive, entry, .. } => {
            format!("{} › {}", shown(input, archive), ui::safe(entry))
        }
    }
}

/// Report what was found per system, as games, then counts of duplicates
/// and files not recognized. Which files they are is in `momrom-files.csv`.
fn print_matches(dats: &[Dat], matched: &MatchReport) {
    println!("{}", ui::heading("🎮", "Matching", None));
    let width = dats
        .iter()
        .map(|d| d.system.short_name().chars().count())
        .max()
        .unwrap_or(0);
    let mut names = Vec::new();
    let mut rows = Vec::new();
    let totals: Vec<usize> = dats
        .iter()
        .map(|d| {
            d.groups
                .iter()
                .filter(|grp| !d.game(grp.parent).is_bios)
                .count()
        })
        .collect();
    let total_width = totals
        .iter()
        .map(|t| ui::count(*t).len())
        .max()
        .unwrap_or(0);
    let any_bios = !matched.bios.is_empty();
    for (i, d) in dats.iter().enumerate() {
        let groups: std::collections::BTreeSet<_> = matched
            .games
            .iter()
            .filter(|g| g.dat == i)
            .filter_map(|g| d.group_of(g.game).map(|grp| grp.parent))
            .collect();
        let bios = matched.bios.iter().filter(|g| g.dat == i).count();
        let total = totals[i];
        let word = if total == 1 { "game" } else { "games" };
        let mut row = vec![Some(
            ui::Cell::counted(groups.len(), "", "")
                .with_label(format!("of {:>total_width$} {word}", ui::count(total))),
        )];
        if any_bios {
            row.push((bios > 0).then(|| ui::Cell::counted(bios, "BIOS found", "BIOS found")));
        }
        rows.push(row);
        names.push((
            groups.is_empty(),
            format!("{:<width$}", d.system.short_name()),
        ));
    }
    for ((none, name), line) in names.into_iter().zip(ui::columns(&rows)) {
        println!(
            "  {} {}   {}",
            paint(if none { DIM } else { OK }, "✓ "),
            paint(BOLD, name),
            line.trim_end()
        );
    }

    let identified: std::collections::BTreeSet<_> = matched
        .all()
        .flat_map(|g| &g.roms)
        .map(|r| r.chosen.file)
        .collect();
    let mut lines = vec![(
        Some(ui::Cell::line(
            "✓",
            OK,
            identified.len(),
            "file identified",
            "files identified",
        )),
        false,
    )];
    let duplicates = matched.duplicate_count();
    if duplicates > 0 {
        lines.push((
            Some(ui::Cell::line(
                "🔹",
                INFO,
                duplicates,
                "duplicate",
                "duplicates",
            )),
            true,
        ));
    }
    // Tracks of discs whose data track was not found: such a track is
    // often the same on many discs, so it alone does not make a disc found.
    let strays = matched.without_data_track.len();
    if strays > 0 {
        lines.push((
            Some(ui::Cell::line(
                "❓",
                WARN,
                strays,
                "track of discs whose data track was not found",
                "tracks of discs whose data track was not found",
            )),
            true,
        ));
    }
    let unknown = matched.unknown.len();
    if unknown > 0 {
        lines.push((
            Some(ui::Cell::line(
                "❓",
                WARN,
                unknown,
                "file not recognized",
                "files not recognized",
            )),
            true,
        ));
    }
    let hints: Vec<bool> = lines.iter().map(|(_, h)| *h).collect();
    let rows: Vec<Vec<Option<ui::Cell>>> = lines.into_iter().map(|(c, _)| vec![c]).collect();
    println!();
    for (line, hint) in ui::columns(&rows).into_iter().zip(hints) {
        if hint {
            println!("  {line}   {}", paint(DIM, "see momrom-files.csv"));
        } else {
            println!("  {}", line.trim_end());
        }
    }
}

/// Scan the input. A terminal gets one progress line that is redrawn in
/// place. Then how many files were found, and which ones could not be
/// read, and why: the reports only hold a fixed reason. Files that
/// cannot match anything in the DATs are not read at all. With
/// `refresh_cache`, what the cache knows about the input is forgotten
/// first, so every file is read again and the cache gets fresh checksums.
fn scan_input(input: &Path, index: &Index, refresh_cache: bool) -> Result<ScanReport, ScanError> {
    println!(
        "{}",
        ui::heading("🔍", "Scanning", Some(&ui::safe(input.display())))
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
    let cache_path = Cache::default_path();
    let mut cache = cache_path.as_deref().map(|p| {
        let mut cache = Cache::load(p).unwrap_or_else(|e| {
            println!(
                "  {} could not read the checksum cache {}: {}",
                paint(WARN, "❗"),
                ui::safe(p.display()),
                ui::safe(e)
            );
            Cache::default()
        });
        if refresh_cache {
            cache.forget(input);
        }
        cache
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
            paint(WARN, "❗"),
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
    println!("  {} {summary}", paint(OK, "✓ "));
    // Files whose size (or stored CRC32) no DAT has are not read at all;
    // only those that could match are hashed, or taken from the cache.
    if !report.unread.is_empty() || report.from_cache > 0 {
        let mut checked = ui::count(report.files.len()) + " checked";
        if report.from_cache > 0 {
            checked.push_str(&format!(
                "   {}",
                paint(
                    DIM,
                    format!(
                        "{} from the cache (unchanged since the last run)",
                        ui::count(report.from_cache)
                    )
                )
            ));
        }
        let skipped = format!(
            "{} skipped   {}",
            ui::count(report.unread.len()),
            paint(DIM, "no DAT has a file of this size")
        );
        let width = ui::count(report.files.len())
            .len()
            .max(ui::count(report.unread.len()).len());
        for line in [checked, skipped] {
            let pad = width - line.find(' ').unwrap_or(0);
            println!("     {}{line}", " ".repeat(pad));
        }
    }
    if !report.problems.is_empty() {
        println!(
            "  {} {} could not be read:",
            paint(WARN, "❗"),
            ui::plural(report.problems.len(), "file", "files")
        );
        for p in &report.problems {
            println!(
                "     {}\n       {}",
                problem_name(input, p),
                paint(DIM, ui::safe(&p.reason))
            );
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
        "{}",
        ui::heading("📋", "Game list", Some(&ui::safe(path.display())))
    );
    let text = match std::fs::read(path) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(e) => {
            eprintln!(
                "{} could not read the game list: {}",
                ui::error_mark(),
                ui::safe(e)
            );
            return None;
        }
    };
    let list = GameList::parse(&text);
    if list.entries.is_empty() {
        eprintln!(
            "{} the game list names no games. Write one title per line, e.g. `Quest`, or `snes/Quest` for one system.",
            ui::error_mark()
        );
        return None;
    }
    match game_list::resolve(&list, dats) {
        Ok(picked) => {
            println!(
                "  {} {} picked by {}",
                paint(OK, "✓ "),
                ui::plural(picked.len(), "game", "games"),
                ui::plural(list.entries.len(), "line", "lines"),
            );
            Some(game_list::retain(dats, &picked))
        }
        Err(e) => {
            eprintln!("{} {}", ui::error_mark(), ui::safe(&e));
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
