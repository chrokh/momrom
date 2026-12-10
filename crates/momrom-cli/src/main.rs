//! `momrom`: a thin command-line layer over `momrom-core`.

mod ui;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anstream::{eprintln, println};
use clap::{Args, Parser, Subcommand};
use momrom_core::dat::{self, ExcludableType, Loaded};
use momrom_core::scan::{self, ScanError, ScanEvent, ScanProblem, ScanReport, Source};
use momrom_core::select::{self, Criterion};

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

    /// List every file as it is read, and every file that could not be read.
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

    let loaded = match dat::load(&args.dat) {
        Ok(loaded) => loaded,
        Err(e) => {
            eprintln!("{} {e}", paint(ERROR, "✗ error:"));
            return ExitCode::FAILURE;
        }
    };
    print_dats(&args.dat, &loaded);

    if let Some(regions) = &args.regions
        && let Err(e) = dat::resolve_regions(regions, &loaded.dats)
    {
        eprintln!("{} {e}", paint(ERROR, "✗ error:"));
        return ExitCode::FAILURE;
    }

    println!();
    if let Err(e) = scan_input(&args.input, args.verbose) {
        eprintln!("{} {e}", paint(ERROR, "✗ error:"));
        return ExitCode::FAILURE;
    }

    println!();
    println!(
        "{} Matching your files against the DATs is not implemented yet.",
        paint(INFO, "ℹ")
    );
    ExitCode::FAILURE
}

/// Scan the input. A terminal gets one progress line that is redrawn in
/// place. With `verbose`, every file and every problem is listed as it is
/// found. Then a short summary with counts.
fn scan_input(input: &Path, verbose: bool) -> Result<ScanReport, ScanError> {
    println!(
        "{}  {}",
        paint(BOLD, "🔍 Scanning"),
        paint(DIM, input.display())
    );
    let shown = |path: &Path| -> String {
        path.strip_prefix(input)
            .ok()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(path)
            .display()
            .to_string()
    };
    let mut progress = ui::ProgressLine::new();
    let report = scan::scan(input, |event| match event {
        ScanEvent::File(f) if verbose => {
            let name = match &f.source {
                Source::Loose { path } => shown(path),
                Source::Archived { archive, entry, .. } => {
                    format!("{} › {entry}", shown(archive))
                }
            };
            progress.clear();
            println!("  {} {name}", paint(DIM, "·"));
        }
        ScanEvent::Problem(p) if verbose => {
            progress.clear();
            println!("  {} {}", paint(WARN, "⚠"), problem_name(input, p));
        }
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
        ScanEvent::Started { .. } | ScanEvent::File(_) | ScanEvent::Problem(_) => {}
    })?;
    progress.clear();

    let archived = report
        .files
        .iter()
        .filter(|f| f.source.is_archived())
        .count();
    let mut summary = ui::plural(report.files.len(), "file", "files");
    if archived > 0 {
        summary.push_str(&format!(" ({} in archives)", ui::count(archived)));
    }
    if verbose {
        println!();
    }
    println!("  {} {summary} read", paint(OK, "✓"));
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
        // Gathered at the end, in walk order, so they are easy to find.
        if verbose {
            println!();
            println!("{}", paint(WARN, "⚠ Could not be read"));
            for p in &report.problems {
                println!("  {}  {}", problem_name(input, p), paint(DIM, &p.reason));
            }
        }
    }
    Ok(report)
}

/// `sub/broken.zip` or `sub/pack.7z › entry.sfc`, relative to the input.
fn problem_name(input: &Path, p: &ScanProblem) -> String {
    let path = p
        .path
        .strip_prefix(input)
        .ok()
        .filter(|rel| !rel.as_os_str().is_empty())
        .unwrap_or(&p.path)
        .display()
        .to_string();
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
