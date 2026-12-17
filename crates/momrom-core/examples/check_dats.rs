//! Check real No-Intro and Redump DATs on the developer's machine.
//!
//! ```sh
//! cargo run -p momrom-core --example check_dats -- ~/dats
//! cargo run -p momrom-core --example check_dats -- --details ~/dats
//! cargo run -p momrom-core --example check_dats -- --details --all ~/dats
//! cargo run -p momrom-core --example check_dats -- --bios ~/dats
//! cargo run -p momrom-core --example check_dats -- --bios-list <list> ~/dats
//! ```
//!
//! `--bios` lists where `1g1r` would copy each BIOS entry, as Batocera and
//! Knulli read `bios/` (issue #59): under an emulator's name, under its own
//! name in the folder of a system whose emulator reads the whole folder, or
//! not at all. `--bios-list <file>` also compares that with a front end's
//! list of BIOS files and their MD5s, which the developer downloads (e.g.
//! Batocera's `batocera-systems`): any text with blocks `{ ... }` that each
//! hold a `"file": "bios/<path>"` and one or more MD5s. A BIOS that a rule
//! names but the list puts elsewhere is a problem. The list is only read,
//! never stored.
//!
//! The argument is a No-Intro P/C XML DAT or a Redump DAT, or a folder of them. Prints
//! one line per DAT, and with `--details` also the notes and the most common
//! unrecognized name tags (`--all`: every one). Exits with an error if a DAT is rejected or its
//! groups are inconsistent.
//! No ROMs are needed. DATs are never committed to the repo.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::ExitCode;

use anstream::{eprintln, println};
use anstyle::{AnsiColor, Style};
use momrom_core::dat::{self, Dat, DatWarning};

/// How many unrecognized tags to list per DAT.
const TAG_LIMIT: usize = 40;

const BOLD: Style = Style::new().bold();
const DIM: Style = Style::new().dimmed();
const OK: Style = AnsiColor::Green.on_default().bold();
const WARN: Style = AnsiColor::Yellow.on_default().bold();
const ERROR: Style = AnsiColor::Red.on_default().bold();
const INFO: Style = AnsiColor::Cyan.on_default().bold();

fn paint(style: Style, text: impl std::fmt::Display) -> String {
    format!("{style}{text}{style:#}")
}

/// `1234567` -> `1,234,567`.
fn count(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn main() -> ExitCode {
    let mut details = false;
    let mut all = false;
    let mut path = None;
    let mut bios = false;
    let mut bios_list = None;
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--bios" {
            bios = true;
        } else if arg == "--bios-list" {
            bios = true;
            let Some(file) = args.next() else {
                path = None;
                break;
            };
            bios_list = Some(PathBuf::from(file));
        } else if arg == "--details" {
            details = true;
        } else if arg == "--all" {
            details = true;
            all = true;
        } else if path.is_none() {
            path = Some(PathBuf::from(arg));
        } else {
            path = None;
            break;
        }
    }
    let Some(path) = path else {
        eprintln!(
            "usage: check_dats [--details] [--all] [--bios] [--bios-list <file>] <DAT file or folder>"
        );
        return ExitCode::FAILURE;
    };

    // The BIOS list is read first, so a missing or wrong file stops the
    // run before anything else is printed.
    let list = match bios_list.as_deref().map(std::fs::read_to_string) {
        None => None,
        Some(Ok(text)) => {
            let list = md5_list(&text);
            if list.is_empty() {
                eprintln!(
                    "{} The BIOS list holds no `\"file\": \"bios/...\"` entries with an MD5. Is it the right file?",
                    paint(ERROR, "✗")
                );
                return ExitCode::FAILURE;
            }
            Some(list)
        }
        Some(Err(e)) => {
            let file = bios_list.as_deref().unwrap_or(std::path::Path::new(""));
            eprintln!(
                "{} cannot read the BIOS list {}: {e}",
                paint(ERROR, "✗"),
                file.display()
            );
            return ExitCode::FAILURE;
        }
    };
    println!(
        "{} {}  {}",
        paint(BOLD, "Checking DATs in"),
        paint(BOLD, path.display()),
        paint(DIM, "(only the DATs are read, no ROMs)")
    );
    println!();

    let loaded = match dat::load(&path) {
        Ok(loaded) => loaded,
        Err(e) => {
            eprintln!(
                "{} cannot read the DATs in {}: {e}",
                paint(ERROR, "✗"),
                path.display()
            );
            return ExitCode::FAILURE;
        }
    };
    let dats = loaded.dats;

    // One line per system: games, versions, notes; then its DAT files,
    // one per line (a BIOS DAT or the other Nintendo DS DAT can be read
    // along with the main one).
    let name_width = dats
        .iter()
        .map(|d| d.system.short_name().len())
        .max()
        .unwrap_or(0);
    let games_width = dats
        .iter()
        .map(|d| count(d.groups.len()).len())
        .max()
        .unwrap_or(0);
    let versions_width = dats
        .iter()
        .map(|d| count(d.games.len()).len())
        .max()
        .unwrap_or(0);
    let mut problems = Vec::new();
    for d in &dats {
        // Pad before painting: color codes would break `{:width$}`.
        let mut line = format!(
            "  {} {}  {:>games_width$} games  {:>versions_width$} versions",
            paint(OK, "✓"),
            paint(BOLD, format!("{:name_width$}", d.system.short_name())),
            count(d.groups.len()),
            count(d.games.len()),
        );
        if !d.warnings.is_empty() {
            line.push_str(&format!(
                "  {}",
                paint(WARN, format!("⚠ {}", plural(d.warnings.len(), "note")))
            ));
        }
        println!("{line}");
        for file in file_names(d) {
            println!("      {}", paint(DIM, file));
        }
        if d.system.is_disc() {
            // How many cue sheets momrom can write itself, so the user's own
            // cue sheets are not needed.
            let is_cue = |r: &&dat::Rom| r.name.to_ascii_lowercase().ends_with(".cue");
            let cues = d.games.iter().flat_map(|g| &g.roms).filter(is_cue);
            let (total, written) = cues.fold((0, 0), |(t, w), r| {
                (t + 1, w + usize::from(r.generated.is_some()))
            });
            println!(
                "      {}",
                paint(
                    DIM,
                    format!(
                        "{} of {} cue sheets can be written",
                        count(written),
                        count(total)
                    )
                )
            );
        }
        for p in check_groups(d) {
            problems.push(format!("{}: {p}", d.system.short_name()));
        }
    }
    for s in &loaded.skipped {
        let file = s.path.file_name().unwrap_or_default().to_string_lossy();
        println!(
            "  {} {}  {}",
            paint(DIM, "✗"),
            paint(DIM, file),
            paint(DIM, format!("skipped: {}", s.short_reason()))
        );
    }
    println!();

    if details {
        for d in &dats {
            print_details(d, all);
        }
    }
    if bios {
        for d in &dats {
            problems.extend(print_bios(d, list.as_ref()));
        }
    }

    for p in &problems {
        println!("{} {p}", paint(ERROR, "✗"));
    }
    if problems.is_empty() {
        println!(
            "{}",
            paint(
                OK,
                format!(
                    "✓ {} ready to use.",
                    plural(dats.iter().map(|d| file_names(d).len()).sum(), "DAT")
                )
            )
        );
        if dats.iter().any(|d| !d.warnings.is_empty()) {
            println!(
                "{}",
                paint(
                    DIM,
                    "  ⚠ notes are small gaps in No-Intro's data that momrom works around."
                )
            );
        }
        if !details {
            println!(
                "{}",
                paint(
                    DIM,
                    "  Run with --details to see the notes and unrecognized name tags."
                )
            );
        }
        ExitCode::SUCCESS
    } else {
        println!("{}", paint(ERROR, "✗ Problems found"));
        ExitCode::FAILURE
    }
}

/// The paths below `bios/` a front end's list gives each MD5.
fn md5_list(text: &str) -> BTreeMap<String, Vec<String>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for block in text.split('{').filter_map(|b| b.split('}').next()) {
        let Some(file) = block.split("\"file\"").nth(1) else {
            continue;
        };
        let Some(path) = file.split('"').nth(1).and_then(|p| p.strip_prefix("bios/")) else {
            continue;
        };
        let words = block.split(|c: char| !c.is_ascii_hexdigit());
        for md5 in words.filter(|w| w.len() == 32) {
            out.entry(md5.to_ascii_lowercase())
                .or_default()
                .push(path.to_string());
        }
    }
    out
}

/// Print where each BIOS entry of `d` goes and, with a list, whether the
/// list agrees. Returns the problems.
fn print_bios(d: &Dat, list: Option<&BTreeMap<String, Vec<String>>>) -> Vec<String> {
    let mut problems = Vec::new();
    let entries: Vec<_> = d.games.iter().filter(|g| g.is_bios).collect();
    // Every path the list knows, for any file.
    let known: std::collections::BTreeSet<&str> = list
        .iter()
        .flat_map(|l| l.values().flatten())
        .map(String::as_str)
        .collect();
    if entries.is_empty() {
        return problems;
    }
    println!(
        "{}  {}",
        paint(BOLD, d.system.short_name()),
        paint(DIM, format!("{} BIOS entries", entries.len()))
    );
    for game in entries {
        for rom in &game.roms {
            // Where `1g1r` puts it below `bios/`, as a device reads it.
            let named = momrom_core::output::device_names(d, game);
            let places: Vec<String> = if !named.is_empty() {
                named.iter().map(|n| n.to_string()).collect()
            } else if d.system.info().bios_folder && !momrom_core::output::is_drive_firmware(game) {
                vec![format!("{}/{}", d.system.info().folder, rom.name)]
            } else {
                Vec::new()
            };
            let shown = if places.is_empty() {
                paint(DIM, "not copied by 1g1r").to_string()
            } else {
                places
                    .iter()
                    .map(|p| format!("bios/{p}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let md5: Option<String> = rom
                .md5
                .map(|m| m.iter().map(|b| format!("{b:02x}")).collect());
            let listed = list.zip(md5.as_ref()).and_then(|(l, m)| l.get(m));
            // The list may give one file several places, for several
            // emulators (a MAME zip, a machine folder): one is enough.
            let same = |paths: &Vec<String>| paths.iter().any(|p| places.contains(p));
            let taken_by_other = || named.iter().any(|n| known.contains(n));
            let (mark, note) = match (!named.is_empty(), listed) {
                (true, Some(paths)) if same(paths) => (paint(OK, "✓"), String::new()),
                (true, Some(paths)) => {
                    problems.push(format!(
                        "{}: {} goes to {shown}, the list says {}",
                        d.system.short_name(),
                        game.name,
                        paths.join(", ")
                    ));
                    (paint(ERROR, "✗"), format!("list: {}", paths.join(", ")))
                }
                (false, Some(paths)) if !same(paths) => {
                    (paint(WARN, "?"), format!("list: {}", paths.join(", ")))
                }
                (true, None) if list.is_some() && taken_by_other() => {
                    problems.push(format!(
                        "{}: {} goes to {shown}, but the list has another file under that name",
                        d.system.short_name(),
                        game.name
                    ));
                    (
                        paint(ERROR, "✗"),
                        "the list has another file under this name".to_string(),
                    )
                }
                (true, None) if list.is_some() => (paint(WARN, "?"), "not in the list".to_string()),
                (true, _) => (paint(OK, "✓"), String::new()),
                (false, _) => (paint(DIM, "·"), String::new()),
            };
            println!("  {mark} {}  →  {shown}  {}", game.name, paint(DIM, note));
        }
    }
    println!();
    problems
}

/// The DAT files read for a system, the main one first.
fn file_names(d: &Dat) -> Vec<String> {
    d.source
        .iter()
        .chain(&d.also_read)
        .filter_map(|p| p.file_name())
        .map(|f| f.to_string_lossy().into_owned())
        .collect()
}

fn plural(n: usize, word: &str) -> String {
    if n == 1 {
        format!("1 {word}")
    } else {
        format!("{} {word}s", count(n))
    }
}

fn print_details(d: &Dat, all: bool) {
    println!(
        "{}  {}",
        paint(BOLD, d.system.short_name()),
        paint(DIM, &d.header_name)
    );

    // Both sections look the same: a heading with a count, one line saying
    // what it means, then the list.
    if !d.warnings.is_empty() {
        println!();
        println!(
            "  {}",
            paint(WARN, format!("⚠ Notes ({})", count(d.warnings.len())))
        );
        println!(
            "    {}",
            paint(
                DIM,
                "Clones whose parent is missing from the DAT. momrom treats each set below as one game."
            )
        );
        println!();
        for (i, w) in d.warnings.iter().enumerate() {
            if i > 0 {
                println!();
            }
            match w {
                DatWarning::MissingParent { games, .. } => {
                    for g in games {
                        println!("    {g}");
                    }
                }
                other => println!("    {other}"),
            }
        }
    }

    // Unrecognized tags, most common first, so a misparsed name is easy to
    // spot. Search the DAT for a tag to see the games that have it.
    let mut other: BTreeMap<&str, usize> = BTreeMap::new();
    for game in &d.games {
        for o in &game.tags.other {
            *other.entry(o.as_str()).or_insert(0) += 1;
        }
    }
    let mut other: Vec<_> = other.into_iter().collect();
    other.sort_by_key(|&(tag, n)| (std::cmp::Reverse(n), tag));

    println!();
    println!(
        "  {}",
        paint(
            INFO,
            format!("? Unrecognized name tags ({})", count(other.len()))
        )
    );
    if other.is_empty() {
        println!("    {}", paint(DIM, "None."));
        println!();
        return;
    }
    println!(
        "    {}",
        paint(
            DIM,
            if d.system.is_disc() {
                "Text in parentheses that momrom does not know, with how many versions have it. Versions with such a tag are kept apart as games of their own."
            } else {
                "Text in parentheses that momrom does not use, with how many versions have it. It does not affect which version is picked."
            }
        )
    );
    println!();
    let limit = if all { other.len() } else { TAG_LIMIT };
    for (tag, n) in &other[..other.len().min(limit)] {
        println!("    {tag} {}", paint(DIM, format!("({})", count(*n))));
    }
    if other.len() > limit {
        println!(
            "    {}",
            paint(
                DIM,
                format!(
                    "… and {} more (--all lists them)",
                    count(other.len() - limit)
                )
            )
        );
    }
    println!();
}

/// Every game is in exactly one group, under its group's parent, and has a region.
fn check_groups(d: &Dat) -> Vec<String> {
    let mut problems = Vec::new();
    let mut seen = vec![0u32; d.games.len()];
    for g in &d.groups {
        if d.game(g.parent).parent.is_some() {
            problems.push(format!(
                "group parent `{}` is a clone",
                d.game(g.parent).name
            ));
        }
        for &m in &g.members {
            seen[m.0] += 1;
            if m != g.parent && d.game(m).parent != Some(g.parent) {
                problems.push(format!("`{}` is in the wrong group", d.game(m).name));
            }
        }
    }
    for (i, &n) in seen.iter().enumerate() {
        if n != 1 {
            problems.push(format!("`{}` is in {n} groups", d.games[i].name));
        }
    }
    // A DAT with no clones at all is fine when its name says it is the P/C
    // set (a small system can have only parents); `load` checks that.
    // BIOS entries skip selection, so they need no region; Redump's BIOS
    // entries have short names with none (`ps-30a`).
    for game in d.games.iter().filter(|g| !g.is_bios) {
        if game.tags.regions.is_empty() {
            problems.push(format!("no region: {}", game.name));
        }
    }
    problems
}
