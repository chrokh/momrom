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
            eprintln!("{} {}", paint(ERROR, "✗ error:"), ui::safe(e));
            return None;
        }
    };
    print_dats(&path, &loaded);

    // A folder with no DATs yet is the first run: the caller looks at the
    // input first, then calls `first_run`.
    if loaded.dats.is_empty() && !is_folder {
        eprintln!(
            "{} {}",
            paint(ERROR, "✗ error:"),
            ui::safe(DatError::NoDatsFound { dir: path })
        );
        return None;
    }
    Some(Dats {
        loaded,
        folder: is_folder.then_some(path),
    })
}

/// The first run, with no DATs: the input has been scanned (nothing could
/// be recognized, so only names were looked at). Say which systems it
/// seems to hold and, on a terminal, offer the download pages and wait for
/// DATs. Returns the DATs once there are some; `None` after telling the
/// user to run the same command again.
pub fn first_run(dats: &Dats, input: &Path, matched: &MatchReport) -> Option<Loaded> {
    let guess = guess::systems_of(input, matched.unknown.iter().map(|u| &u.source));
    let mut systems: Vec<System> = guess.systems.iter().map(|f| f.system).collect();
    let discs_placed = systems
        .iter()
        .any(|s| s.dat_group() == dat::DatGroup::Redump);
    // Disc images that no folder places could be for any disc-based system.
    let unplaced_discs = guess
        .unplaced
        .keys()
        .any(|e| DISC_EXTENSIONS.contains(&e.as_str()));
    if unplaced_discs {
        systems.extend(
            System::ALL
                .into_iter()
                .filter(|s| s.dat_group() == dat::DatGroup::Redump),
        );
    }
    // Nothing placed at all: offer everything.
    let (needed, which) = if systems.is_empty() {
        (dat::needed(System::ALL, &[]), Pages::Every)
    } else {
        let which = if unplaced_discs && !discs_placed {
            Pages::NeededMaybeDiscs
        } else {
            Pages::Needed
        };
        (dat::needed(systems, &[]), which)
    };
    println!();
    println!(
        "{}",
        paint(BOLD, "momrom needs DATs to recognize your games.")
    );
    println!("  {}", paint(DIM, WHY_DATS));
    print_guess(&guess);
    let folder = dats.folder.as_deref()?;
    if interactive() {
        if !folder.is_dir() {
            return None;
        }
        let open = ask_to_open();
        let loaded = guide(
            folder,
            &needed,
            which,
            Loaded {
                dats: Vec::new(),
                skipped: Vec::new(),
                unused_in_zips: 0,
            },
            Wait::ForAny,
            open,
        );
        if !loaded.dats.is_empty() {
            return Some(loaded);
        }
    } else {
        println!();
        print_pages(&needed, which);
    }
    eprintln!(
        "{} no DATs to work with yet. Download them into {}, then run the same command again.",
        paint(ERROR, "✗ error:"),
        ui::safe(folder.display())
    );
    None
}

/// Extensions of disc images (see `guess`): unplaced, they could be for
/// any disc-based system.
const DISC_EXTENSIONS: &[&str] = &["bin", "cue", "iso", "chd", "img", "ecm"];

/// What the first run found in the input, system by system.
fn print_guess(guess: &Guess) {
    if guess.systems.is_empty() && guess.unplaced.is_empty() {
        return;
    }
    println!();
    println!("  Your input seems to have games for:");
    let width = guess
        .systems
        .iter()
        .map(|f| f.system.short_name().len())
        .max()
        .unwrap_or(0);
    for found in &guess.systems {
        println!(
            "  {} {}  {}",
            paint(INFO, "•"),
            paint(BOLD, format!("{:<width$}", found.system.short_name())),
            paint(DIM, why(guess, found.system))
        );
    }
    print_unplaced(guess);
}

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

const WHY_DATS: &str = "momrom recognizes a game by its checksum, so it needs each system's DAT: a list of every known game and its checksums.";

/// After matching: if files that were not recognized seem to be for
/// systems with no DAT, say so and, on a terminal, offer to open the
/// download pages. Returns the DATs read again when the user added some,
/// so the run can start over with them (nothing has been written yet).
pub fn missing(dats: &Dats, input: &Path, matched: &MatchReport) -> Option<Loaded> {
    let guess = guess::systems_of(input, matched.unknown.iter().map(|u| &u.source));
    // A system with a DAT but not its BIOS DAT needs that one too, whatever
    // the files say.
    let systems = guess
        .systems
        .iter()
        .map(|f| f.system)
        .chain(dats.loaded.dats.iter().map(|d| d.system));
    let needed = dat::needed(systems, &dats.loaded.dats);
    if needed.is_empty() {
        return None;
    }
    println!();
    print_needed(&guess, &needed);
    let folder = dats.folder.as_deref().filter(|f| f.is_dir());
    match folder {
        Some(folder) if interactive() => {
            let open = ask_to_open();
            let before = dat_files(&dats.loaded);
            let loaded = guide(
                folder,
                &needed,
                Pages::Needed,
                Loaded {
                    dats: dats.loaded.dats.clone(),
                    skipped: Vec::new(),
                    unused_in_zips: 0,
                },
                Wait::ForAll,
                open,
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
            print_pages(&needed, Pages::Needed);
            match folder {
                Some(f) => println!(
                    "  {}",
                    paint(
                        DIM,
                        format!(
                            "Put them in {}, then run the same command again.",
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
        eprintln!("{} {}", paint(ERROR, "✗ error:"), ui::safe(e));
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

/// `412 files: .sfc, .smc` or `37 files in PS1/`.
fn why(guess: &Guess, system: System) -> String {
    let Some(found) = guess.systems.iter().find(|f| f.system == system) else {
        return String::new();
    };
    let mut parts: Vec<String> = found.by_extension.keys().map(|e| format!(".{e}")).collect();
    parts.extend(found.by_folder.keys().map(|f| format!("in {f}/")));
    format!(
        "{}: {}",
        ui::plural(found.files(), "file", "files"),
        ui::safe(parts.join(", "))
    )
}

fn print_needed(guess: &Guess, needed: &DatsNeeded) {
    let count = needed.all().count();
    println!(
        "{}",
        paint(
            WARN,
            format!(
                "⚠ Files momrom did not recognize seem to be for systems without a DAT ({} missing):",
                ui::count(count)
            )
        )
    );
    println!("  {}", paint(DIM, WHY_DATS));
    let width = needed
        .all()
        .map(|n| needed_name(n).len())
        .max()
        .unwrap_or(0);
    for n in needed.all() {
        let why = if n.bios {
            "needed along with its main DAT".to_string()
        } else {
            why(guess, n.system)
        };
        println!(
            "  {} {}  {}",
            paint(WARN, "✗"),
            paint(BOLD, format!("{:<width$}", needed_name(n))),
            paint(DIM, why)
        );
    }
    print_unplaced(guess);
}

/// `Open the download pages? [Y/n]`. Anything but `n`/`no` is yes.
fn ask_to_open() -> bool {
    println!(
        "  {}",
        paint(
            DIM,
            "momrom never downloads DATs itself, but it can open the download pages for you."
        )
    );
    let answer = prompt("  Open the download pages? [Y/n] ");
    !matches!(answer.as_deref(), Some("n" | "no"))
}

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

/// Which pages to show: every DAT momrom can use (the first run, when the
/// systems are not known yet), or the ones found missing.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pages {
    Every,
    Needed,
    /// The ones found missing, where the disc-based systems come only from
    /// disc images that no folder places, so they may not be needed.
    NeededMaybeDiscs,
}

/// What [`guide`] waits for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Wait {
    /// Any DAT at all: the first run.
    ForAny,
    /// Every DAT in the list.
    ForAll,
}

/// The pages to open, and what to do on each.
fn pages(needed: &DatsNeeded, which: Pages) -> Vec<(String, &'static str, Vec<String>)> {
    let mut pages = Vec::new();
    if !needed.no_intro.is_empty() {
        let title = match which {
            Pages::Every => "No-Intro, every cartridge DAT in one zip".to_string(),
            Pages::Needed | Pages::NeededMaybeDiscs => {
                let systems: Vec<String> = needed.no_intro.iter().map(needed_name).collect();
                format!(
                    "No-Intro, every cartridge DAT in one zip ({})",
                    systems.join(", ")
                )
            }
        };
        pages.push((
            title,
            dat::NO_INTRO_DAILY_URL,
            vec![
                "Accept the terms if the site asks.".to_string(),
                "Choose the type \"P/C\", press \"Request\", then \"Download\".".to_string(),
            ],
        ));
    }
    if !needed.redump.is_empty() {
        let mut steps: Vec<String> = needed
            .redump
            .iter()
            .map(|n| {
                if n.bios {
                    format!("Download the BIOS DAT for {}.", n.system.dat_name())
                } else {
                    format!("Download the DAT for {}.", n.system.dat_name())
                }
            })
            .collect();
        if matches!(which, Pages::Every | Pages::NeededMaybeDiscs) {
            steps.insert(0, "Only if you have disc-based games:".to_string());
        }
        pages.push((
            "Redump, one DAT per disc-based system".to_string(),
            dat::REDUMP_DOWNLOAD_URL,
            steps,
        ));
    }
    pages
}

fn print_pages(needed: &DatsNeeded, which: Pages) {
    println!("  Download them here:");
    for (i, (what, url, steps)) in pages(needed, which).iter().enumerate() {
        println!("  {}. {}", i + 1, paint(BOLD, what));
        println!("     {}", paint(INFO, url));
        for step in steps {
            println!("     {step}");
        }
    }
}

/// Open the pages and the DAT folder, then wait for the user, read the
/// folder again and say what is still missing, until nothing is or the
/// user goes on without it.
/// With `open_pages`, the pages and the folder are opened; otherwise they
/// are only printed, and the user may still add DATs while momrom waits.
fn guide(
    path: &Path,
    needed: &DatsNeeded,
    which: Pages,
    mut loaded: Loaded,
    wait: Wait,
    open_pages: bool,
) -> Loaded {
    println!();
    print_pages(needed, which);
    if open_pages {
        for (_, url, _) in pages(needed, which) {
            open(url.as_ref(), false);
            // A browser that is just starting may take only the first of
            // two pages opened at once.
            std::thread::sleep(std::time::Duration::from_millis(700));
        }
        open(path.as_os_str(), true);
    }
    println!();
    println!(
        "  Put the downloaded files in {}{}. Zip files can stay zipped.",
        paint(BOLD, ui::safe(path.display())),
        if open_pages { " (opened for you)" } else { "" }
    );
    let systems: Vec<System> = needed.all().map(|n| n.system).collect();
    loop {
        let answer = prompt(match wait {
            Wait::ForAny => "  Press Enter when they are there (s = stop) ",
            Wait::ForAll => "  Press Enter when they are there (s = go on without them) ",
        });
        if matches!(answer.as_deref(), None | Some("s" | "skip")) {
            println!();
            return loaded;
        }
        println!();
        match read(path, true) {
            Ok(new) => loaded = new,
            Err(e) => {
                eprintln!("{} {}", paint(ERROR, "✗"), ui::safe(e));
                continue;
            }
        }
        print_dats(path, &loaded);
        if wait == Wait::ForAny {
            if loaded.dats.is_empty() {
                println!("  {}", paint(WARN, "⚠ No DATs there yet."));
                continue;
            }
            println!();
            return loaded;
        }
        let still = dat::needed(systems.iter().copied(), &loaded.dats);
        if still.is_empty() {
            println!("  {}", paint(OK, "✓ Every DAT your input needs is there."));
            println!();
            return loaded;
        }
        let names: Vec<String> = still.all().map(needed_name).collect();
        println!(
            "  {}",
            paint(WARN, format!("⚠ Still missing: {}", names.join(", ")))
        );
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
        "{}  {}",
        paint(BOLD, "📚 DATs"),
        paint(DIM, ui::safe(path.display()))
    );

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
            .map(|f| ui::safe(f.to_string_lossy()))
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
                    "⚠ {}: this is the headered DAT, so files without a header are not recognized. The headerless DAT recognizes both.",
                    d.system.short_name()
                )
            )
        );
    }

    if loaded.dats.is_empty() {
        println!("  {}", paint(DIM, "No DATs yet."));
    }
    if !loaded.dats.is_empty() {
        println!(
            "  {}",
            paint(
                DIM,
                format!(
                    "Using {} for the systems momrom supports. Other DATs are not used.",
                    ui::plural(dat_files(loaded), "DAT", "DATs")
                )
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
                .map(|f| ui::safe(f.to_string_lossy()))
                .unwrap_or_default();
            println!("    {}  {}", file, paint(DIM, ui::safe(s.short_reason())));
        }
    }
}

/// How many DAT files the loaded DATs came from: a system's BIOS DAT is read
/// into its main DAT, but it is a file of its own.
fn dat_files(loaded: &Loaded) -> usize {
    loaded
        .dats
        .iter()
        .map(|d| 1 + usize::from(d.with_bios_dat && !d.bios_only))
        .sum()
}
