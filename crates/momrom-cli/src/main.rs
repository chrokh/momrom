//! `momrom`: a thin command-line layer over `momrom-core`.

mod ui;

use std::path::PathBuf;
use std::process::ExitCode;

use anstream::{eprintln, println};
use clap::{Args, Parser, Subcommand};
use momrom_core::dat::{self, ExcludableType, Loaded};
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
    println!(
        "{} Scanning your files is not implemented yet.",
        paint(INFO, "ℹ")
    );
    ExitCode::FAILURE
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
        println!(
            "  {} {}  {:>13}  {:>14}  {}",
            paint(OK, "✓"),
            paint(BOLD, format!("{:<width$}", d.system.short_name())),
            ui::plural(d.games.len(), "game", "games"),
            ui::plural(d.groups.len(), "group", "groups"),
            paint(DIM, file),
        );
        for w in &d.warnings {
            println!("    {} {w}", paint(WARN, "⚠"));
        }
    }

    if !loaded.skipped.is_empty() {
        println!();
        println!(
            "  {} {}",
            paint(DIM, "–"),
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
