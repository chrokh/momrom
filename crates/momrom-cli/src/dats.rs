//! The DATs: reading them, and helping the user get the ones they lack
//! (issue #48). momrom never downloads a DAT: it opens the download pages
//! and the DAT folder, and the user downloads and moves the files.

use std::io::{self, BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anstream::{eprintln, print, println};
use momrom_core::dat::{self, DatError, DatsNeeded, Loaded, Needed, System};
use momrom_core::guess::{self, Guess};
use momrom_core::matching::MatchReport;

use crate::ui::{self, BOLD, DIM, ERROR, INFO, OK, WARN, paint};

/// The DATs read, and the folder they came from, if it is a folder the
/// user can put more DATs in.
pub struct Dats {
    pub loaded: Loaded,
    folder: Option<PathBuf>,
    /// The user chose to go on without the missing DATs: this run does not
    /// ask again, also when it starts over with DATs they added.
    declined: std::cell::Cell<bool>,
}

fn interactive() -> bool {
    io::stdin().is_terminal() && io::stdout().is_terminal()
}

/// Read the DATs. A DAT folder with none yet is not an error: see
/// [`first_run`]. `None` after an error has been printed.
pub fn load(given: Option<&Path>, input: &Path, output: &Path) -> Option<Dats> {
    let interactive = interactive();
    let path = match given {
        Some(p) => p.to_path_buf(),
        None => choose_folder(input, output, interactive)?,
    };
    // A folder may be empty for now, or not there yet: the user can fill
    // it below.
    let is_folder = path.is_dir() || (given.is_none() && !path.exists());
    let loaded = match read(&path, is_folder) {
        Ok(loaded) => loaded,
        Err(e) => {
            eprintln!("{} {}", paint(ERROR, "❌ error:"), ui::safe(e));
            return None;
        }
    };
    print_dats(&path, &loaded);

    // A folder with no DATs yet is the first run: the caller looks at the
    // input first, then calls `first_run`.
    if loaded.dats.is_empty() && !is_folder {
        eprintln!(
            "{} {}",
            paint(ERROR, "❌ error:"),
            ui::safe(DatError::NoDatsFound { dir: path })
        );
        return None;
    }
    Some(Dats {
        loaded,
        folder: is_folder.then_some(path),
        declined: std::cell::Cell::new(false),
    })
}

/// The first run, with no DATs: the input has been scanned (nothing could
/// be recognized, so only names were looked at). Say which systems it
/// seems to hold and, on a terminal, offer the download pages and wait for
/// DATs. Returns the DATs once there are some; `None` after telling the
/// user to run the same command again.
pub fn first_run(dats: &Dats, input: &Path, matched: &MatchReport) -> Option<Loaded> {
    let guess = guess_systems(input, matched);
    let offer = Offer::new(&guess, &[]);
    println!();
    println!("{}", ui::heading("📥", "DATs needed", None));
    println!(
        "  {}",
        paint(BOLD, "momrom needs DATs to recognize your games.")
    );
    println!("  {}", paint(DIM, WHY_DATS));
    if !offer.every {
        println!();
        println!("  {GUESSED}");
        print_offer(&guess, &offer);
    }
    let folder = dats.folder.as_deref()?;
    if interactive() {
        if !folder.is_dir() {
            return None;
        }
        let loaded = guide(
            folder,
            &offer,
            Loaded {
                dats: Vec::new(),
                skipped: Vec::new(),
                unused_in_zips: 0,
            },
            Wait::ForAny,
            &dats.declined,
        );
        if !loaded.dats.is_empty() {
            return Some(loaded);
        }
        println!(
            "  Stopped. Run the same command again once the DATs are in {}.",
            paint(BOLD, ui::safe(folder.display()))
        );
        return None;
    } else {
        println!();
        print_pages(&offer);
    }
    eprintln!(
        "{} no DATs to work with yet. Download them into {}, then run the same command again.",
        paint(ERROR, "❌ error:"),
        ui::safe(folder.display())
    );
    None
}

/// The DATs to offer, from a guess, in three kinds (see [`Tier`]).
#[derive(Clone)]
struct Offer {
    needed: DatsNeeded,
    /// Systems that only folder names point to.
    probable: Vec<System>,
    /// Disc-based systems offered only because disc images can't be told
    /// apart by name: every one without a DAT that nothing else points to.
    maybe: Vec<System>,
    /// Files that could be cartridge dumps (`.bin`, `.rom`) could not be
    /// placed, no cartridge DAT is offered otherwise, and some cartridge
    /// system has no DAT: No-Intro's daily pack is offered as one line,
    /// since it holds every cartridge DAT. Not waited for.
    maybe_cartridges: bool,
    /// Nothing was placed at all (the first run): every page is offered.
    every: bool,
    /// Cartridge systems the files point to whose DAT is not in the user's
    /// No-Intro pack: downloading the pack again would not help, so they
    /// are only mentioned, not offered or waited for.
    not_in_pack: Vec<System>,
}

/// How sure momrom is that a DAT is needed.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tier {
    /// Files have an extension or content that only this system uses (or
    /// the system's main DAT is there and its BIOS DAT is not).
    Sure,
    /// Only the names of the folders files are in point to it.
    Probable,
    /// A disc-based system: only if the user has games for it.
    Maybe,
}

impl Offer {
    fn new(guess: &Guess, dats: &[dat::Dat]) -> Offer {
        let found: Vec<System> = guess.systems.iter().map(|f| f.system).collect();
        let probable: Vec<System> = guess
            .systems
            .iter()
            .filter(|f| !f.is_sure())
            .map(|f| f.system)
            .collect();
        // A system with a DAT but not its BIOS DAT needs that one too,
        // whatever the files say.
        let mut systems: Vec<System> = found
            .iter()
            .copied()
            .chain(dats.iter().map(|d| d.system))
            .collect();
        let unplaced_discs = guess
            .unplaced
            .keys()
            .any(|e| DISC_EXTENSIONS.contains(&e.as_str()));
        let every = dats.is_empty() && found.is_empty();
        let mut maybe = Vec::new();
        if unplaced_discs || every {
            maybe = System::ALL
                .into_iter()
                .filter(|s| s.dat_group() == dat::DatGroup::Redump)
                .filter(|s| !found.contains(s) && !dats.iter().any(|d| d.system == *s))
                .collect();
            systems.extend(&maybe);
        }
        if every {
            systems = System::ALL.to_vec();
        }
        let mut needed = dat::needed(systems, dats);
        let not_in_pack = take_not_in_pack(&mut needed, dats);
        let unplaced_cartridges = guess
            .unplaced
            .keys()
            .any(|e| CARTRIDGE_EXTENSIONS.contains(&e.as_str()));
        let cartridge_dat_missing = cartridge_dat_missing(dats);
        Offer {
            maybe_cartridges: unplaced_cartridges
                && cartridge_dat_missing
                && needed.no_intro.is_empty(),
            needed,
            probable,
            maybe,
            every,
            not_in_pack,
        }
    }

    fn tier(&self, system: System) -> Tier {
        if self.maybe.contains(&system) {
            Tier::Maybe
        } else if self.probable.contains(&system) {
            Tier::Probable
        } else {
            Tier::Sure
        }
    }

    fn is_maybe(&self, system: System) -> bool {
        self.tier(system) == Tier::Maybe
    }
}

/// Extensions of disc images (see `guess`): unplaced, they could be for
/// any disc-based system.
const DISC_EXTENSIONS: &[&str] = &["bin", "cue", "iso", "chd", "img", "ecm"];

/// Extensions of cartridge dumps that many systems share: unplaced, they
/// could be for any cartridge system.
const CARTRIDGE_EXTENSIONS: &[&str] = &["bin", "rom"];

/// `412 files (.bin, .iso) could be for any system...`
fn print_unplaced(guess: &Guess) {
    if guess.unplaced.is_empty() {
        return;
    }
    let files: usize = guess.unplaced.values().sum();
    let exts: Vec<String> = guess.unplaced.keys().map(|e| format!(".{e}")).collect();
    println!(
        "  {}",
        paint(
            DIM,
            format!(
                "{} ({}) could be for any system. In a folder named after their system (e.g. psx/), momrom can tell which DAT they need.",
                ui::plural(files, "file", "files"),
                ui::safe(exts.join(", "))
            )
        )
    );
}

const GUESSED: &str = "momrom guessed which DATs you need from the names of your files (their file types and folders) and, for disc images with a file type that many systems share, from their first sectors.";

const WHY_DATS: &str = "momrom recognizes a game by its checksum, so it needs each system's DAT: a list of every known game and its checksums.";

/// [`guess::systems_of`] with a progress line: it reads the start of
/// disc images, which takes a while for a large collection.
fn guess_systems(input: &Path, matched: &MatchReport) -> guess::Guess {
    let mut progress = ui::ProgressLine::new();
    if !matched.unknown.is_empty() {
        progress.show(&format!(
            "  Looking at the {} not recognized to guess which DATs are missing...",
            ui::plural(matched.unknown.len(), "file", "files")
        ));
    }
    let guess = guess::systems_of(input, matched.unknown.iter().map(|u| &u.source));
    progress.clear();
    guess
}

/// After matching: if files that were not recognized seem to be for
/// systems with no DAT, say so and, on a terminal, offer to open the
/// download pages. Returns the DATs read again when the user added some,
/// so the run can start over with them (nothing has been written yet).
pub fn missing(dats: &Dats, input: &Path, matched: &MatchReport) -> Option<Loaded> {
    if dats.declined.get() {
        return None;
    }
    let guess = guess_systems(input, matched);
    let offer = Offer::new(&guess, &dats.loaded.dats);
    if offer.needed.is_empty() && !offer.maybe_cartridges {
        print_not_in_pack(&offer);
        return None;
    }
    println!();
    println!("{}", ui::heading("📥", "Missing DATs", None));
    println!(
        "  {}",
        paint(
            WARN,
            format!(
                "❗ {} not recognized. Some may be games for systems you have no DAT for.",
                ui::plural(matched.unknown.len(), "file was", "files were")
            )
        )
    );
    println!("  {}", paint(DIM, WHY_DATS));
    println!();
    println!("  {GUESSED}");
    print_offer(&guess, &offer);
    let folder = dats.folder.as_deref().filter(|f| f.is_dir());
    match folder {
        Some(folder) if interactive() => {
            let before = dat_files(&dats.loaded);
            let loaded = guide(
                folder,
                &offer,
                Loaded {
                    dats: dats.loaded.dats.clone(),
                    skipped: Vec::new(),
                    unused_in_zips: 0,
                },
                Wait::ForAll,
                &dats.declined,
            );
            if dat_files(&loaded) > before {
                println!(
                    "  {}",
                    paint(
                        BOLD,
                        "Starting over with the new DATs. Nothing was copied yet."
                    )
                );
                println!();
                return Some(loaded);
            }
            println!("  Going on without them.");
        }
        _ => {
            println!();
            print_pages(&offer);
            match folder {
                Some(f) => println!(
                    "  {}",
                    paint(
                        DIM,
                        format!(
                            "Put them in the DAT folder ({}), then run the same command again.",
                            ui::safe(f.display())
                        )
                    )
                ),
                None => println!(
                    "  {}",
                    paint(DIM, "Add them, then run the same command again.")
                ),
            }
        }
    }
    None
}

/// The DAT folder when `--dat` is not given: `dats` next to the input. If
/// it is not there yet, on a terminal, ask (with that path filled in) and
/// create it; otherwise use it as it is (it may not exist). `None` after an
/// error has been printed.
fn choose_folder(input: &Path, output: &Path, interactive: bool) -> Option<PathBuf> {
    let error = |e: &dyn std::fmt::Display| {
        eprintln!("{} {}", paint(ERROR, "❌ error:"), ui::safe(e));
    };
    let Some(suggested) = dat::default_dir(input) else {
        error(&"the input folder has no folder around it for the DATs; give one with --dat");
        return None;
    };
    let mut path = suggested.clone();
    if interactive {
        // Also when the folder is there: the user confirms which DATs
        // momrom uses.
        let question = if suggested.is_dir() {
            println!(
                "{}",
                paint(
                    BOLD,
                    format!(
                        "Found a DAT folder (DATs are the lists of games momrom checks your files against): {}",
                        ui::safe(suggested.display())
                    )
                )
            );
            "  Which DAT folder should momrom use?"
        } else {
            println!(
                "{}",
                paint(
                    BOLD,
                    "momrom needs a folder for DATs, the lists of games it checks your files against."
                )
            );
            "  Where should momrom keep them?"
        };
        let answer = prompt_raw(&format!("{question} [{}] ", ui::safe(suggested.display())));
        if let Some(typed) = answer.filter(|a| !a.is_empty()) {
            path = expand_home(&typed);
        }
        println!();
    }
    if let Err(e) = dat::check_dir(&path, input, output) {
        error(&e);
        return None;
    }
    if interactive
        && !path.is_dir()
        && let Err(e) = std::fs::create_dir_all(&path)
    {
        error(&format!(
            "could not create the DAT folder {}: {e}",
            path.display()
        ));
        return None;
    }
    if interactive && path != suggested {
        println!(
            "  {}",
            paint(
                DIM,
                format!(
                    "Next time, add --dat {} to skip this question.",
                    ui::safe(path.display())
                )
            )
        );
        println!();
    }
    Some(path)
}

/// `~/dats` -> `/Users/me/dats`. Other paths as typed.
fn expand_home(typed: &str) -> PathBuf {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    match (typed.strip_prefix("~/").or(typed.strip_prefix("~\\")), home) {
        (Some(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ if typed == "~" => std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default(),
        _ => PathBuf::from(typed),
    }
}

/// [`dat::load`], where a folder with no DATs, or none yet, is not an error
/// yet.
fn read(path: &Path, is_folder: bool) -> Result<Loaded, DatError> {
    if is_folder && !path.exists() {
        return Ok(Loaded {
            dats: Vec::new(),
            skipped: Vec::new(),
            unused_in_zips: 0,
        });
    }
    match dat::load(path) {
        Err(DatError::NoDatsFound { .. }) if is_folder => Ok(Loaded {
            dats: Vec::new(),
            skipped: Vec::new(),
            unused_in_zips: 0,
        }),
        other => other,
    }
}

fn needed_name(n: &Needed) -> String {
    if n.bios {
        format!("{} BIOS", n.system.short_name())
    } else {
        n.system.short_name().to_string()
    }
}

/// `412 files: .sfc, .smc`, `12 files: .bin, .cue (by content)` or
/// `37 files in PS1/`.
fn why(guess: &Guess, system: System) -> String {
    let Some(found) = guess.systems.iter().find(|f| f.system == system) else {
        return String::new();
    };
    let mut parts: Vec<String> = found.by_extension.keys().map(|e| format!(".{e}")).collect();
    if !found.by_content.is_empty() {
        let exts: Vec<String> = found.by_content.keys().map(|e| format!(".{e}")).collect();
        parts.push(format!("{} (by content)", exts.join(", ")));
    }
    parts.extend(found.by_folder.keys().map(|f| format!("in {f}/")));
    format!(
        "{}: {}",
        ui::plural(found.files(), "file", "files"),
        ui::safe(parts.join(", "))
    )
}

/// The DATs offered, in up to three parts: those the files' extensions
/// show are needed, those only folder names point to, and the disc-based
/// systems momrom cannot tell apart by name.
fn print_offer(guess: &Guess, offer: &Offer) {
    let width = offer
        .needed
        .all()
        .map(|n| needed_name(n).len())
        .max()
        .unwrap_or(0);
    let line = |n: &Needed, color: anstyle::Style, mark: &str| {
        let why = if n.bios {
            format!("along with the {} DAT", n.system.short_name())
        } else {
            why(guess, n.system)
        };
        if why.is_empty() {
            println!("    {} {}", paint(color, mark), paint(BOLD, needed_name(n)));
        } else {
            println!(
                "    {} {}  {}",
                paint(color, mark),
                paint(BOLD, format!("{:<width$}", needed_name(n))),
                paint(DIM, why)
            );
        }
    };
    let of = |tier: Tier| -> Vec<&Needed> {
        offer
            .needed
            .all()
            .filter(|n| offer.tier(n.system) == tier)
            .collect()
    };
    let sure = of(Tier::Sure);
    if !sure.is_empty() {
        println!();
        println!(
            "  Very likely needed (some of your files have a file type or content that only these systems use):"
        );
        for n in sure {
            line(n, INFO, "🔹");
        }
    }
    let probable = of(Tier::Probable);
    if !probable.is_empty() {
        println!();
        println!(
            "  Probably needed (some of your files are in folders named after these systems):"
        );
        for n in probable {
            line(n, INFO, "🔹");
        }
    }
    let unplaced: usize = guess.unplaced.values().sum();
    let maybe = of(Tier::Maybe);
    if !maybe.is_empty() || offer.maybe_cartridges {
        println!();
        println!("  Maybe needed (momrom can't tell which system some of your files are for):");
        // `412 disc images (.bin, .iso)`, from the unplaced files with
        // these extensions.
        let files = |exts: &[&str], one: &str, many: &str| -> Option<String> {
            let found: Vec<(&String, &usize)> = guess
                .unplaced
                .iter()
                .filter(|(e, _)| exts.contains(&e.as_str()))
                .collect();
            let n: usize = found.iter().map(|(_, n)| **n).sum();
            let names: Vec<String> = found.iter().map(|(e, _)| format!(".{e}")).collect();
            (n > 0).then(|| {
                format!(
                    "{} ({})",
                    ui::plural(n, one, many),
                    ui::safe(names.join(", "))
                )
            })
        };
        if !maybe.is_empty() {
            let text = match files(DISC_EXTENSIONS, "disc image", "disc images") {
                Some(what) => format!(
                    "{what} could be for any of these disc-based systems. Redump has one DAT per system: download only those for the systems you have games for."
                ),
                None => "Redump has one DAT per disc-based system: download only those for the systems you have games for.".to_string(),
            };
            println!("    {}", paint(DIM, text));
            for n in maybe {
                line(n, DIM, "❓");
            }
        }
        if offer.maybe_cartridges {
            let n: usize = guess
                .unplaced
                .iter()
                .filter(|(e, _)| CARTRIDGE_EXTENSIONS.contains(&e.as_str()))
                .map(|(_, n)| n)
                .sum();
            let what = files(CARTRIDGE_EXTENSIONS, "file", "files")
                .unwrap_or_else(|| "Some files".to_string());
            let dumps = if n == 1 {
                "a cartridge dump"
            } else {
                "cartridge dumps"
            };
            println!(
                "    {}",
                paint(
                    DIM,
                    format!(
                        "{what} could be {dumps}. No-Intro's daily pack has the DATs of every cartridge system in one zip."
                    )
                )
            );
            println!(
                "    {} {}",
                paint(DIM, "❓"),
                paint(BOLD, CARTRIDGE_SYSTEMS)
            );
        }
    } else if unplaced > 0 {
        println!();
        print_unplaced(guess);
    }
    print_not_in_pack(offer);
}

/// The line that stands for every cartridge system in the "maybe" part.
const CARTRIDGE_SYSTEMS: &str = "Cartridge systems";

/// Print `text`, then read a line, lowercased. `None` at the end of the
/// input.
fn prompt(text: &str) -> Option<String> {
    prompt_raw(text).map(|a| a.to_ascii_lowercase())
}

/// Print `text`, then read a line, trimmed. `None` at the end of the input.
fn prompt_raw(text: &str) -> Option<String> {
    print!("{text}");
    let _ = io::stdout().flush();
    let mut line = String::new();
    match io::stdin().lock().read_line(&mut line) {
        Ok(0) | Err(_) => None,
        Ok(_) => Some(line.trim().to_string()),
    }
}

/// What [`guide`] waits for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Wait {
    /// Any DAT at all: the first run.
    ForAny,
    /// Every DAT in the list.
    ForAll,
}

/// A download page, and what to do on it.
struct Page {
    title: String,
    url: &'static str,
    /// What to do there, one line each, indented as they are printed.
    steps: Vec<String>,
}

/// The pages to open, and what to do on each.
fn pages(offer: &Offer) -> Vec<Page> {
    let needed = &offer.needed;
    let mut pages = Vec::new();
    if !needed.no_intro.is_empty() || offer.maybe_cartridges {
        // The systems were listed above; the page needs no list of them.
        let title = "No-Intro: one zip with the DATs of every cartridge system".to_string();
        let mut steps = Vec::new();
        if needed.no_intro.is_empty() {
            steps.push("Only if you have cartridge games.".to_string());
        }
        steps.push("You only need this one zip for all cartridge systems.".to_string());
        steps.push("Accept the terms if the site asks.".to_string());
        steps.push("Choose the type \"P/C\", press \"Request\", then \"Download\".".to_string());
        pages.push(Page {
            title,
            url: dat::NO_INTRO_DAILY_URL,
            steps,
        });
    }
    if !needed.redump.is_empty() {
        // One line per system: `Sony - PlayStation, and its BIOS DAT`.
        let mut systems: Vec<(System, bool, bool)> = Vec::new();
        for n in &needed.redump {
            match systems.iter_mut().find(|(s, _, _)| *s == n.system) {
                Some(entry) if n.bios => entry.2 = true,
                Some(entry) => entry.1 = true,
                None => systems.push((n.system, !n.bios, n.bios)),
            }
        }
        let line = |&(system, main, bios): &(System, bool, bool), mark: &str| {
            let what = match (main, bios) {
                (true, true) => format!("{}, and its BIOS DAT", system.dat_name()),
                (false, true) => format!("{}: only its BIOS DAT", system.dat_name()),
                _ => system.dat_name().to_string(),
            };
            format!("  {mark} {what}")
        };
        let (maybe, sure): (Vec<_>, Vec<_>) =
            systems.iter().partition(|(s, _, _)| offer.is_maybe(*s));
        let mut steps = Vec::new();
        if !sure.is_empty() {
            steps.push("Download the DAT of each of these systems:".to_string());
            steps.extend(sure.iter().map(|s| line(s, "🔹")));
        }
        if !maybe.is_empty() {
            steps.push(if sure.is_empty() {
                "If you have games for any of these systems, download their DATs:".to_string()
            } else {
                "If you have games for any of these systems, download their DATs too:".to_string()
            });
            steps.extend(maybe.iter().map(|s| line(s, "❓")));
        }
        pages.push(Page {
            title: "Redump: one DAT per disc-based system".to_string(),
            url: dat::REDUMP_DOWNLOAD_URL,
            steps,
        });
    }
    // A page that is only for users who have such games comes last.
    if needed.no_intro.is_empty() && offer.maybe_cartridges && pages.len() == 2 {
        pages.swap(0, 1);
    }
    pages
}

/// A page: its title (`1. ...` or `Step 1 of 2: ...`), its address and
/// what to do there.
fn print_page(heading: &str, page: &Page) {
    println!("  {}", paint(BOLD, format!("{heading}{}", page.title)));
    println!("     {}", paint(INFO, page.url));
    for step in &page.steps {
        println!("     {step}");
    }
}

fn print_pages(offer: &Offer) {
    println!("  Download them here:");
    for (i, page) in pages(offer).iter().enumerate() {
        print_page(&format!("{}. ", i + 1), page);
    }
}

/// The steps: each page with what to download there, then where to put
/// the files.
fn print_steps(path: &Path, pages: &[Page]) {
    for (i, page) in pages.iter().enumerate() {
        println!();
        let heading = if pages.len() > 1 {
            format!("Step {} of {}: ", i + 1, pages.len())
        } else {
            String::new()
        };
        print_page(&heading, page);
    }
    println!();
    println!(
        "  Then put the downloaded files in {}. Zip files can stay zipped.",
        paint(BOLD, ui::safe(path.display()))
    );
    println!();
}

/// Whether No-Intro's daily pack is there: a zip from which No-Intro DATs
/// of more than one system were read (a single DAT downloaded from
/// Dat-o-Matic comes in a zip too). The pack holds every cartridge DAT
/// No-Intro has.
fn has_pack(dats: &[dat::Dat]) -> bool {
    let zip_of = |d: &dat::Dat| {
        d.source.as_deref().and_then(|p| {
            p.ancestors()
                .skip(1)
                .find(|a| a.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")))
                .map(Path::to_path_buf)
        })
    };
    let mut zips: Vec<(PathBuf, System)> = dats
        .iter()
        .filter(|d| d.system.dat_group() == dat::DatGroup::NoIntro)
        .filter_map(|d| zip_of(d).map(|z| (z, d.system)))
        .collect();
    zips.sort();
    zips.dedup();
    zips.windows(2).any(|w| w[0].0 == w[1].0)
}

/// Whether some cartridge system may still lack its DAT: never once the
/// pack is there (downloading it again gives nothing new).
fn cartridge_dat_missing(dats: &[dat::Dat]) -> bool {
    !has_pack(dats)
        && System::ALL
            .into_iter()
            .filter(|s| s.dat_group() == dat::DatGroup::NoIntro)
            .any(|s| !dats.iter().any(|d| d.system == s))
}

/// With the pack there, the cartridge DATs still needed are not in it:
/// take them out of what is offered.
fn take_not_in_pack(needed: &mut DatsNeeded, dats: &[dat::Dat]) -> Vec<System> {
    if !has_pack(dats) {
        return Vec::new();
    }
    let mut systems: Vec<System> = needed.no_intro.drain(..).map(|n| n.system).collect();
    systems.dedup();
    systems
}

/// Says which systems have no DAT in the user's No-Intro zip.
fn print_not_in_pack(offer: &Offer) {
    if offer.not_in_pack.is_empty() {
        return;
    }
    let names: Vec<&str> = offer.not_in_pack.iter().map(|s| s.short_name()).collect();
    println!();
    println!(
        "  {}",
        paint(
            WARN,
            format!(
                "❗ Your No-Intro zip has no DAT momrom can use for {}, so their games can't be recognized.",
                names.join(", ")
            )
        )
    );
}

/// What is left of `offer` once `dats` are there: the steps shown again
/// when DATs are still missing.
fn rest_of(offer: &Offer, dats: &[dat::Dat]) -> Offer {
    let systems: Vec<System> = offer.needed.all().map(|n| n.system).collect();
    let cartridge_dat_missing = cartridge_dat_missing(dats);
    let mut needed = dat::needed(systems, dats);
    let not_in_pack = take_not_in_pack(&mut needed, dats);
    Offer {
        not_in_pack,
        maybe_cartridges: offer.maybe_cartridges
            && cartridge_dat_missing
            && needed.no_intro.is_empty(),
        needed,
        ..offer.clone()
    }
}

/// Show the pages one at a time, offering to open each in the browser,
/// then the DAT folder; then wait for the user, read the folder again and
/// say what is still missing, until nothing is or the user goes on
/// without it. The user may also add DATs without opening anything.
fn guide(
    path: &Path,
    offer: &Offer,
    mut loaded: Loaded,
    wait: Wait,
    declined: &std::cell::Cell<bool>,
) -> Loaded {
    let pages = pages(offer);
    println!();
    if pages.len() > 1 {
        // At most two: No-Intro's daily pack and Redump's page.
        println!("  The DATs you need are on two websites. Below are the two steps: the address");
        println!("  of each download page and what to download there. Afterwards momrom can");
        println!("  open both pages and the DAT folder for you.");
    } else {
        println!("  The DATs you need are on one website. Below is the address of its download");
        println!("  page and what to download there. Afterwards momrom can open the page and");
        println!("  the DAT folder for you.");
    }
    println!("  {}", paint(DIM, "momrom never downloads DATs itself."));
    print_steps(path, &pages);
    let question = if pages.len() > 1 {
        "  Open both download pages and the DAT folder? [Y/n] "
    } else {
        "  Open the download page and the DAT folder? [Y/n] "
    };
    let answer = prompt(question);
    if answer.is_some() && !matches!(answer.as_deref(), Some("n" | "no")) {
        for page in &pages {
            open(page.url.as_ref(), false);
        }
        open(path.as_os_str(), true);
    }
    // Only the DATs that the files point to are waited for, not "maybe".
    let systems: Vec<System> = offer
        .needed
        .all()
        .map(|n| n.system)
        .filter(|&s| !offer.is_maybe(s))
        .collect();
    loop {
        // Going on needs some DATs; quitting is Ctrl-C, as anywhere.
        let first = wait == Wait::ForAny;
        let can_continue = !first || !loaded.dats.is_empty();
        let keys = if can_continue {
            " (c = continue without them)"
        } else {
            ""
        };
        let answer = prompt(&format!(
            "  Press Enter when you have put all necessary DATs in the DAT folder ({}){keys} ",
            ui::safe(path.display()),
        ));
        let go_on = can_continue && matches!(answer.as_deref(), Some("c" | "continue"));
        if answer.is_none() || go_on {
            declined.set(true);
            println!();
            return loaded;
        }
        println!();
        match read(path, true) {
            Ok(new) => loaded = new,
            Err(e) => {
                eprintln!("{} {}", paint(ERROR, "❌"), ui::safe(e));
                continue;
            }
        }
        print_dats(path, &loaded);
        if first && loaded.dats.is_empty() {
            println!("  {}", paint(WARN, "❗ No DATs there yet."));
            continue;
        }
        let still = dat::needed(systems.iter().copied(), &loaded.dats);
        if still.is_empty() {
            println!("  {}", paint(OK, "✓  Every DAT your input needs is there."));
            println!();
            return loaded;
        }
        let names: Vec<String> = still.all().map(needed_name).collect();
        println!(
            "  {}",
            paint(WARN, format!("❗ Still missing: {}", names.join(", ")))
        );
        println!();
        println!("  {}", paint(BOLD, "What is left to do:"));
        print_steps(path, &self::pages(&rest_of(offer, &loaded.dats)));
    }
}

/// Open a web page or folder with the system's default program. Failures
/// are ignored: the link and the path are printed anyway.
fn open(target: &std::ffi::OsStr, folder: bool) {
    let mut command = if cfg!(target_os = "macos") {
        let mut c = Command::new("open");
        c.arg(target);
        c
    } else if cfg!(windows) && folder {
        let mut c = Command::new("explorer");
        c.arg(target);
        c
    } else if cfg!(windows) {
        // `start` would need quoting for the `&` in URLs; this does not.
        let mut c = Command::new("rundll32");
        c.arg("url.dll,FileProtocolHandler").arg(target);
        c
    } else {
        let mut c = Command::new("xdg-open");
        c.arg(target);
        c
    };
    let _ = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

/// List the DATs read from `path`.
fn print_dats(path: &Path, loaded: &Loaded) {
    println!(
        "{}",
        ui::heading("📚", "DATs", Some(&ui::safe(path.display())))
    );

    let width = loaded
        .dats
        .iter()
        .map(|d| d.system.short_name().chars().count())
        .max()
        .unwrap_or(0);
    let rows: Vec<Vec<Option<ui::Cell>>> = loaded
        .dats
        .iter()
        .map(|d| {
            vec![
                Some(ui::Cell::counted(d.groups.len(), "game", "games")),
                Some(ui::Cell::counted(d.games.len(), "version", "versions")),
            ]
        })
        .collect();
    for (d, counts) in loaded.dats.iter().zip(ui::columns(&rows)) {
        let mut files: Vec<String> = d
            .source
            .iter()
            .chain(&d.also_read)
            .filter_map(|p| p.file_name())
            .map(|f| ui::safe(f.to_string_lossy()))
            .collect();
        // DATs from one zip all name the zip.
        files.dedup();
        let file = files.join(" + ");
        let mut line = format!(
            "  {} {}   {counts}   {}",
            paint(OK, "✓ "),
            paint(BOLD, format!("{:<width$}", d.system.short_name())),
            paint(DIM, file),
        );
        if !d.warnings.is_empty() {
            let notes = ui::plural(d.warnings.len(), "note", "notes");
            line.push_str(&format!("  {}", paint(WARN, format!("❗ {notes}"))));
        }
        println!("{line}");
    }
    if loaded.dats.iter().any(|d| !d.warnings.is_empty()) {
        println!(
            "  {}",
            paint(
                DIM,
                "❗ notes are small gaps in No-Intro's data that momrom works around."
            )
        );
    }
    // The headered NES DAT's checksums include the iNES header, so files
    // without one cannot match it.
    if let Some(d) = loaded
        .dats
        .iter()
        .find(|d| d.form == dat::DatForm::Headered)
    {
        println!(
            "  {}",
            paint(
                WARN,
                format!(
                    "❗ {}: this is the headered DAT, so files without a header are not recognized. The headerless DAT recognizes both.",
                    d.system.short_name()
                )
            )
        );
    }
    // momrom never decrypts anything, so each Nintendo DS DAT recognizes
    // only files in its own form; both together recognize both.
    if let Some(d) = loaded
        .dats
        .iter()
        .find(|d| d.form == dat::DatForm::Encrypted)
    {
        println!(
            "  {}",
            paint(
                WARN,
                format!(
                    "❗ {}: this is the encrypted DAT, so only encrypted files are recognized. Most collections are decrypted: put the decrypted DAT next to it to recognize those too.",
                    d.system.short_name()
                )
            )
        );
    }

    if loaded.dats.is_empty() {
        println!("  {}", paint(DIM, "No DATs yet."));
    }
    if loaded.unused_in_zips > 0 {
        println!(
            "  {} {}",
            paint(DIM, "🔹"),
            paint(
                DIM,
                format!(
                    "{} in zip files not used (other systems, or other sets of files)",
                    ui::plural(loaded.unused_in_zips, "other DAT", "other DATs")
                )
            )
        );
    }
    if !loaded.skipped.is_empty() {
        println!();
        println!(
            "  {} {}",
            paint(DIM, "❌"),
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
                .map(|f| ui::safe(f.to_string_lossy()))
                .unwrap_or_default();
            println!(
                "     {}\n       {}",
                file,
                paint(DIM, ui::safe(s.short_reason()))
            );
        }
    }
}

/// How many DAT files the loaded DATs came from: a system's BIOS DAT is read
/// into its main DAT, but it is a file of its own.
fn dat_files(loaded: &Loaded) -> usize {
    loaded.dats.iter().map(|d| 1 + d.also_read.len()).sum()
}
