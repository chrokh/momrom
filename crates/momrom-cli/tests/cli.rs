use std::path::PathBuf;
use std::process::Command;

/// The binary, with its checksum cache in a temporary folder instead of
/// the user's own cache folder.
/// The binary, with a checksum cache of its own for each test (tests run
/// in parallel, one thread each, named after the test).
fn momrom() -> Command {
    let test = std::thread::current()
        .name()
        .unwrap_or("main")
        .replace("::", "-");
    let cache =
        std::env::temp_dir().join(format!("momrom-cli-cache-{}-{test}", std::process::id()));
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_momrom"));
    cmd.env("XDG_CACHE_HOME", &cache)
        .env("HOME", &cache)
        .env("LOCALAPPDATA", &cache);
    cmd
}

#[test]
fn help_lists_both_commands() {
    let out = momrom().arg("--help").output().unwrap();
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("1g1r"));
    assert!(text.contains("clean"));
}

#[test]
fn without_dats_the_input_is_looked_at_and_its_pages_listed() {
    let dir = temp_dir("no-dats");
    let input = dir.join("in");
    std::fs::create_dir_all(input.join("psx")).unwrap();
    std::fs::write(input.join("Space Game (USA).sfc"), b"abcd").unwrap();
    std::fs::write(input.join("psx").join("Quest (USA).cue"), b"x").unwrap();
    let out = momrom()
        .arg("clean")
        .arg(&input)
        .arg(dir.join("out"))
        .env("NO_COLOR", "1")
        .output()
        .unwrap();
    assert!(!out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("needs DATs"), "{stdout}");
    assert!(stdout.contains("SNES"), "{stdout}");
    assert!(stdout.contains("1 file: in psx/"), "{stdout}");
    assert!(stdout.contains("op=daily"), "{stdout}");
    assert!(stdout.contains("redump.org/downloads"), "{stdout}");
    assert!(
        stdout.contains("🔹 Sony - PlayStation, and its BIOS DAT"),
        "{stdout}"
    );
    assert!(!stdout.contains("Portable"), "{stdout}");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("run the same command again"), "{stderr}");
    // Nothing is created without a terminal to ask on.
    assert!(!dir.join("dats").exists());
    assert!(!dir.join("out").exists());
}

#[test]
fn without_dats_and_nothing_placed_every_page_is_listed() {
    let dir = temp_dir("no-dats-unplaced");
    let input = dir.join("in");
    std::fs::create_dir_all(&input).unwrap();
    std::fs::write(input.join("notes.txt"), b"x").unwrap();
    let out = momrom()
        .arg("clean")
        .arg(&input)
        .arg(dir.join("out"))
        .env("NO_COLOR", "1")
        .output()
        .unwrap();
    assert!(!out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("op=daily"), "{stdout}");
    assert!(
        stdout.contains("❓ Sony - PlayStation Portable"),
        "{stdout}"
    );
    assert!(stdout.contains("Sony - PlayStation Portable"), "{stdout}");
}

#[test]
fn files_not_recognized_for_a_system_without_a_dat_are_pointed_out() {
    let dir = temp_dir("missing-system");
    let input = dir.join("in");
    std::fs::create_dir_all(&input).unwrap();
    std::fs::write(input.join("Space Game (USA).sfc"), b"abcd").unwrap();
    std::fs::write(input.join("Old Game (Japan).sg"), b"efgh").unwrap();
    std::fs::create_dir_all(input.join("PSX")).unwrap();
    std::fs::write(input.join("PSX").join("Disc Game (USA).bin"), b"ijkl").unwrap();
    std::fs::write(input.join("Other Disc (USA).iso"), b"mnop").unwrap();
    std::fs::create_dir_all(dir.join("dats")).unwrap();
    std::fs::write(dir.join("dats").join("snes.dat"), matching_dat()).unwrap();
    let out = momrom()
        .args(["clean", "--report-only"])
        .arg(&input)
        .arg(dir.join("out"))
        .env("NO_COLOR", "1")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{stdout}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(stdout.contains("no DAT for"), "{stdout}");
    assert!(stdout.contains("SG-1000"), "{stdout}");
    assert!(stdout.contains("1 file: .sg"), "{stdout}");
    assert!(!stdout.contains(".sfc"), "{stdout}");
    // What the extension shows, what only a folder name suggests, and the
    // disc-based systems that can't be told apart by name are kept apart.
    let needed = stdout.find("Very likely needed (").unwrap();
    let probable = stdout.find("Probably needed").unwrap();
    let discs = stdout
        .find("Maybe needed (momrom can't tell which system some of your files are for):")
        .unwrap();
    assert!(
        stdout[discs..]
            .contains("1 disc image (.iso) could be for any of these disc-based systems"),
        "{stdout}"
    );
    assert!(needed < probable && probable < discs, "{stdout}");
    assert!(stdout[probable..discs].contains("PlayStation"), "{stdout}");
    assert!(stdout[discs..].contains("PSP"), "{stdout}");
    assert!(stdout[discs..].contains("❓ PSP"), "{stdout}");
    // The .sg file already brings No-Intro's pack, so cartridges get no line.
    assert!(!stdout.contains("Cartridge systems"), "{stdout}");
    assert!(
        stdout.contains("❓ Sony - PlayStation Portable"),
        "{stdout}"
    );
    // On Redump's page, the DATs that are needed come first.
    let needed = stdout
        .find("🔹 Sony - PlayStation, and its BIOS DAT")
        .unwrap();
    let first_maybe = stdout.find("❓ Sony - PlayStation Portable").unwrap();
    assert!(needed < first_maybe, "{stdout}");
    assert!(stdout.contains("run the same command again"), "{stdout}");
}

#[test]
fn without_dat_the_dats_folder_next_to_the_input_is_used() {
    let dir = temp_dir("dats-next-to-input");
    let input = dir.join("in");
    std::fs::create_dir_all(&input).unwrap();
    std::fs::write(input.join("Space Game (USA).sfc"), b"abcd").unwrap();
    std::fs::create_dir_all(dir.join("dats")).unwrap();
    std::fs::write(dir.join("dats").join("snes.dat"), matching_dat()).unwrap();
    let out = momrom()
        .args(["clean", "--report-only"])
        .arg(&input)
        .arg(dir.join("out"))
        .env("NO_COLOR", "1")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{stdout}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(stdout.contains("dats"), "{stdout}");
    assert!(stdout.contains("✓  SNES"), "{stdout}");
    assert!(!stdout.contains("without a DAT"), "{stdout}");
}

#[test]
fn unknown_include_type_is_rejected() {
    let out = momrom()
        .args(["clean", "--dat", "x", "--include", "pirate", "in", "out"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("pirate"));
}

#[test]
fn missing_dat_gives_readable_error() {
    let dir = temp_dir("missing-dat");
    std::fs::create_dir_all(dir.join("in")).unwrap();
    let out = momrom()
        .args(["clean", "--dat", "does-not-exist.xml"])
        .arg(dir.join("in"))
        .arg(dir.join("out"))
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("does-not-exist.xml"));
}

#[test]
fn priority_is_validated() {
    let out = momrom()
        .args(["1g1r", "--dat", "x", "--priority", "parent", "in", "out"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("parent"));

    let out = momrom()
        .args([
            "1g1r",
            "--dat",
            "x",
            "--priority",
            "region,region",
            "in",
            "out",
        ])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("more than once"));
}

#[test]
fn clean_has_no_priority_flag() {
    let out = momrom()
        .args(["clean", "--dat", "x", "--priority", "region", "in", "out"])
        .output()
        .unwrap();
    assert!(!out.status.success());
}

/// A minimal synthetic SNES P/C DAT.
const DAT: &str = r#"<?xml version="1.0"?>
<datafile>
	<header>
		<name>Nintendo - Super Nintendo Entertainment System (Parent-Clone)</name>
		<homepage>No-Intro</homepage>
	</header>
	<game name="Space Game (USA)" id="0001">
		<rom name="Space Game (USA).sfc" size="4" crc="00000000"/>
	</game>
	<game name="Space Game (Europe)" id="0002" cloneofid="0001">
		<rom name="Space Game (Europe).sfc" size="4" crc="00000001"/>
	</game>
</datafile>
"#;

/// [`DAT`], with the USA version matching the input file `abcd`. Its CRC32
/// is ed82cd11, and without a SHA1 in the DAT, CRC32 + size verifies it.
fn matching_dat() -> String {
    DAT.replace(r#"size="4" crc="00000000""#, r#"size="4" crc="ed82cd11""#)
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("momrom-cli-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Run `momrom clean` on a small synthetic input and return stdout.
fn clean_scan(name: &str, extra: &[&str]) -> (String, PathBuf) {
    clean_scan_with(name, DAT, extra)
}

fn clean_scan_with(name: &str, dat: &str, extra: &[&str]) -> (String, PathBuf) {
    let run = clean_run(name, dat, extra);
    (run.stdout, run.dir.join("in"))
}

struct Run {
    stdout: String,
    stderr: String,
    success: bool,
    dir: PathBuf,
}

/// Run `momrom clean` on `<dir>/in` (one matching-or-not file and a broken
/// zip) into `<dir>/out`.
fn clean_run(name: &str, dat: &str, extra: &[&str]) -> Run {
    run_command("clean", name, dat, extra)
}

/// Run `command` (`clean` or `1g1r`) on a small synthetic input: the USA
/// version of [`DAT`]'s game, and a damaged zip.
fn run_command(command: &str, name: &str, dat: &str, extra: &[&str]) -> Run {
    let dir = temp_dir(name);
    let input = dir.join("in");
    std::fs::create_dir_all(input.join("sub")).unwrap();
    std::fs::write(dir.join("snes.dat"), dat).unwrap();
    std::fs::write(input.join("sub").join("Space Game (USA).sfc"), b"abcd").unwrap();
    std::fs::write(input.join("broken.zip"), b"not a zip").unwrap();

    let out = momrom()
        .arg(command)
        .args(extra)
        .arg("--dat")
        .arg(dir.join("snes.dat"))
        .arg(&input)
        .arg(dir.join("out"))
        .env("NO_COLOR", "1")
        .output()
        .unwrap();
    Run {
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        success: out.status.success(),
        dir,
    }
}

#[test]
fn scanning_lists_only_files_that_could_not_be_read() {
    let (text, input) = clean_scan("scan", &[]);
    // Files that were read fine are not listed.
    assert!(!text.contains("Space Game (USA).sfc"), "{text}");
    assert!(text.contains("1 file found"), "{text}");
    assert!(text.contains("1 file could not be read:"), "{text}");
    // Files that could not be read are always listed, with the system's
    // error text, which the reports do not hold.
    assert_eq!(text.matches("broken.zip").count(), 1, "{text}");
    assert!(
        text.contains("broken.zip\n       damaged or unsupported zip archive"),
        "{text}"
    );
    assert_eq!(
        std::fs::read(input.join("sub").join("Space Game (USA).sfc")).unwrap(),
        b"abcd"
    );
}

#[test]
fn there_is_no_verbose_flag() {
    for flag in ["--verbose", "-v"] {
        let run = clean_run(&format!("no-verbose{flag}"), DAT, &[flag]);
        assert!(!run.success, "{flag}: {}", run.stdout);
    }
}

#[test]
fn matching_reports_games_and_unknown_files() {
    // `abcd` has CRC32 ed82cd11. Without a SHA1 in the DAT, CRC32 + size
    // verifies it.
    let dat = DAT.replace(r#"size="4" crc="00000000""#, r#"size="4" crc="ed82cd11""#);
    let (text, _) = clean_scan_with("match", &dat, &[]);
    assert!(text.contains("MATCHING"), "{text}");
    assert!(text.contains("1 of 1 game"), "{text}");
    assert!(text.contains("1 file identified"), "{text}");
    assert!(!text.contains("not recognized"), "{text}");
    // Results are games, not files.
    assert!(!text.contains("Space Game (USA).sfc"), "{text}");
}

#[test]
fn unknown_files_are_counted_not_listed() {
    let (text, _) = clean_scan("leftovers", &[]);
    assert!(text.contains("1 file not recognized"), "{text}");
    assert!(text.contains("see momrom-files.csv"), "{text}");
    assert!(!text.contains("Space Game (USA).sfc"), "{text}");
}

const SNES: &str = "roms/snes";

#[test]
fn clean_copies_verified_files_with_dat_names() {
    let run = clean_run("copy", &matching_dat(), &[]);
    assert!(run.success, "{}{}", run.stdout, run.stderr);
    assert!(run.stdout.contains("1 file copied"), "{}", run.stdout);
    // The terminal gets totals; every DAT entry goes to the report.
    assert!(
        run.stdout
            .contains("SNES   1 game copied   0 filtered out   0 missing"),
        "{}",
        run.stdout
    );
    assert!(
        !run.stdout.contains("Space Game (Europe)"),
        "{}",
        run.stdout
    );
    assert!(run.stdout.contains("momrom-games.csv"), "{}", run.stdout);
    assert!(run.stdout.contains("momrom-files.csv"), "{}", run.stdout);
    let files = std::fs::read_to_string(run.dir.join("out").join("momrom-files.csv")).unwrap();
    // Leftovers are only copied when asked for.
    assert!(
        files.contains("broken.zip,,,skipped,damaged archive,,,\n"),
        "{files}"
    );
    assert!(
        run.stdout.contains("1 other file is not in the output.")
            && run
                .stdout
                .contains("run the same command again with --copy-leftovers"),
        "{}",
        run.stdout
    );
    assert!(!run.dir.join("out").join("leftovers").exists());
    let report = std::fs::read_to_string(run.dir.join("out").join("momrom-games.csv")).unwrap();
    let lines: Vec<_> = report.lines().collect();
    assert_eq!(lines[0], "system,game,group,status,output,source");
    assert!(
        lines[1].starts_with("snes,Space Game (USA),Space Game (USA),taken,roms"),
        "{report}"
    );
    assert_eq!(
        lines[2],
        "snes,Space Game (Europe),Space Game (USA),missing,,"
    );
    // Nothing is incomplete, but the report is there, so no earlier one is
    // ever left behind.
    assert_eq!(
        std::fs::read_to_string(run.dir.join("out").join("momrom-incomplete.csv")).unwrap(),
        "system,game,file,size,crc32,reason\n"
    );
    let copy = run.dir.join("out").join(SNES).join("Space Game (USA).sfc");
    assert_eq!(std::fs::read(copy).unwrap(), b"abcd");
    // The input is untouched.
    assert_eq!(
        std::fs::read(run.dir.join("in/sub/Space Game (USA).sfc")).unwrap(),
        b"abcd"
    );
}

#[test]
fn leftovers_copies_everything_else() {
    let run = clean_run("leftovers", &matching_dat(), &["--copy-leftovers"]);
    assert!(run.success, "{}{}", run.stdout, run.stderr);
    // The damaged zip is copied whole to leftovers/, so nothing is left behind.
    let files = std::fs::read_to_string(run.dir.join("out").join("momrom-files.csv")).unwrap();
    assert!(
        files.contains(&format!(
            "broken.zip,,,skipped,damaged archive,,,{}",
            std::path::Path::new("leftovers")
                .join("broken.zip")
                .display()
        )),
        "{files}"
    );
    assert!(
        run.stdout.contains("1 other file copied to leftovers/"),
        "{}",
        run.stdout
    );
    assert!(
        run.stdout
            .contains("Every input file is now in the output."),
        "{}",
        run.stdout
    );
    assert_eq!(
        std::fs::read(run.dir.join("out").join("leftovers").join("broken.zip")).unwrap(),
        b"not a zip"
    );
}

/// Names in the input can hold anything: control characters are escaped in
/// the terminal, and a cell that would start a formula is defused in the
/// reports. Windows does not allow control characters in names.
#[cfg(unix)]
#[test]
fn hostile_names_are_escaped_in_the_terminal_and_the_reports() {
    let dir = temp_dir("hostile-names");
    let input = dir.join("in");
    std::fs::create_dir_all(&input).unwrap();
    std::fs::write(dir.join("snes.dat"), matching_dat()).unwrap();
    // A damaged zip, so its name is listed in the terminal.
    std::fs::write(input.join("=HYPERLINK(1)\x1b]0;title\x07.zip"), b"wxyz").unwrap();
    let out = momrom()
        .args(["clean", "--dat"])
        .arg(dir.join("snes.dat"))
        .arg(&input)
        .arg(dir.join("out"))
        .env("NO_COLOR", "1")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}");
    assert!(!stdout.contains(['\x1b', '\x07']), "{stdout:?}");
    assert!(
        stdout.contains(r"=HYPERLINK(1)\u{1b}]0;title\u{7}.zip"),
        "{stdout}"
    );
    let files = std::fs::read_to_string(dir.join("out").join("momrom-files.csv")).unwrap();
    assert!(
        files.contains("\n'=HYPERLINK(1)\x1b]0;title\x07.zip,,,skipped,"),
        "{files:?}"
    );
}

#[test]
fn report_only_writes_only_the_reports() {
    let run = clean_run("report-only", &matching_dat(), &["--report-only"]);
    assert!(run.success, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout.contains("1 file would be copied"),
        "{}",
        run.stdout
    );
    assert!(
        run.stdout
            .contains("SNES   1 game to copy   0 filtered out   0 missing"),
        "{}",
        run.stdout
    );
    assert!(
        run.stdout.contains("Report only: nothing was copied."),
        "{}",
        run.stdout
    );
    // The reports, and nothing else.
    let out = run.dir.join("out");
    let mut names: Vec<String> = std::fs::read_dir(&out)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "momrom-bios.csv",
            "momrom-files.csv",
            "momrom-games.csv",
            "momrom-incomplete.csv"
        ]
    );
    // They describe the plan, as a real run's would.
    let games = std::fs::read_to_string(out.join("momrom-games.csv")).unwrap();
    assert!(
        games.contains("snes,Space Game (USA),Space Game (USA),taken,roms"),
        "{games}"
    );

    // The same command without the flag fits the folder and copies.
    let real = momrom()
        .arg("clean")
        .arg("--dat")
        .arg(run.dir.join("snes.dat"))
        .arg(run.dir.join("in"))
        .arg(&out)
        .env("NO_COLOR", "1")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&real.stdout);
    assert!(real.status.success(), "{stdout}");
    assert!(stdout.contains("1 file copied"), "{stdout}");
    assert!(!stdout.contains("Report only"), "{stdout}");
    assert_eq!(
        std::fs::read_to_string(out.join("momrom-games.csv")).unwrap(),
        games
    );
}

#[test]
fn filters_leave_out_versions() {
    let dat = matching_dat().replace("Space Game (USA)", "Space Game (USA) (Beta)");
    let run = clean_run("filter", &dat, &[]);
    assert!(run.success, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout
            .contains("SNES   0 games copied   1 filtered out   0 missing"),
        "{}",
        run.stdout
    );
    assert!(run.stdout.contains("0 files copied"), "{}", run.stdout);

    let run = clean_run("filter-include", &dat, &["--include", "beta"]);
    assert!(run.stdout.contains("1 file copied"), "{}", run.stdout);

    let run = clean_run("filter-region", &matching_dat(), &["--regions", "europe"]);
    assert!(
        run.stdout
            .contains("SNES   0 games copied   1 filtered out   0 missing"),
        "{}",
        run.stdout
    );
    assert!(run.stdout.contains("0 files copied"), "{}", run.stdout);

    // Languages are a filter too: the USA version is English.
    let dat = matching_dat().replace("Space Game (Europe)", "Space Game (Europe) (Fr,De)");
    let run = clean_run("filter-language", &dat, &["--languages", "fr"]);
    assert!(
        run.stdout
            .contains("SNES   0 games copied   1 filtered out   0 missing"),
        "{}",
        run.stdout
    );
    let run = clean_run(
        "filter-language-ok",
        &matching_dat(),
        &["--languages", "en"],
    );
    assert!(run.stdout.contains("1 file copied"), "{}", run.stdout);

    let run = clean_run("filter-bad-region", &matching_dat(), &["--regions", "Mars"]);
    assert!(!run.success);
    assert!(
        run.stderr.contains("unknown region `Mars`"),
        "{}",
        run.stderr
    );
}

#[test]
fn the_same_run_continues_and_a_folder_that_does_not_fit_is_refused() {
    let first = clean_run("again", &matching_dat(), &[]);
    assert!(first.success, "{}{}", first.stdout, first.stderr);
    let (input, output) = (first.dir.join("in"), first.dir.join("out"));
    let again = |extra: &[&str]| {
        let out = momrom()
            .arg("clean")
            .args(extra)
            .arg("--dat")
            .arg(first.dir.join("snes.dat"))
            .arg(&input)
            .arg(&output)
            .env("NO_COLOR", "1")
            .output()
            .unwrap();
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };
    let report = std::fs::read(output.join("momrom-games.csv")).unwrap();

    // Running the same command again copies nothing and gives the same
    // reports.
    for extra in [&["--report-only"][..], &[][..]] {
        let (ok, stdout, stderr) = again(extra);
        assert!(ok, "{stdout}{stderr}");
        assert!(
            stdout.contains("1 file (4 B) already in the output from an earlier run"),
            "{stdout}"
        );
        assert!(stdout.contains("0 files"), "{stdout}");
    }
    assert_eq!(
        std::fs::read(output.join("momrom-games.csv")).unwrap(),
        report
    );

    // A file this run would not write: refused before writing, also with
    // --report-only, and left alone.
    std::fs::write(output.join("keep.txt"), b"mine").unwrap();
    for extra in [&["--report-only"][..], &[][..]] {
        let (ok, stdout, stderr) = again(extra);
        assert!(!ok, "{stdout}");
        assert!(
            stderr.contains("never overwrites or deletes files"),
            "{stderr}"
        );
        assert!(
            stderr.contains("keep.txt\n       not part of this run"),
            "{stderr}"
        );
    }
    assert_eq!(std::fs::read(output.join("keep.txt")).unwrap(), b"mine");
}

#[test]
fn output_folder_is_checked_before_anything_else() {
    let dir = temp_dir("nested");
    let input = dir.join("in");
    std::fs::create_dir_all(&input).unwrap();
    let out = momrom()
        .args(["clean", "--dat", "does-not-exist.xml"])
        .arg(&input)
        .arg(input.join("out"))
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("inside the input folder"));
    assert!(!input.join("out").exists());
}

#[test]
fn a_second_run_uses_the_checksum_cache() {
    let dat = matching_dat();
    // --no-cache reads everything and stores what it read.
    let first = clean_run("cache-1", &dat, &["--report-only", "--no-cache"]);
    assert!(
        !first.stdout.contains("unchanged since the last run"),
        "{}",
        first.stdout
    );
    // Same input folder again (clean_run recreates it, so rescan in place).
    let input = first.dir.join("in");
    let again = |extra: &[&str]| {
        let out = momrom()
            .arg("clean")
            .args(extra)
            .args(["--report-only", "--dat"])
            .arg(first.dir.join("snes.dat"))
            .arg(&input)
            .arg(first.dir.join("out"))
            .env("NO_COLOR", "1")
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let text = again(&[]);
    assert!(
        text.contains("1 from the cache (unchanged since the last run)"),
        "{text}"
    );
    let text = again(&["--no-cache"]);
    assert!(!text.contains("unchanged since the last run"), "{text}");
    // Its fresh checksums are used by the next run.
    let text = again(&[]);
    assert!(
        text.contains("1 from the cache (unchanged since the last run)"),
        "{text}"
    );
}

#[test]
fn one_game_one_rom_copies_the_best_version_with_a_traffic_light() {
    let dat = matching_dat();
    let run = run_command(
        "1g1r",
        "1g1r-green",
        &dat,
        &["--regions", "usa,europe", "--languages", "en"],
    );
    assert!(run.success, "{}\n{}", run.stdout, run.stderr);
    assert!(run.stdout.contains("🟢 1"), "{}", run.stdout);
    let out = run.dir.join("out");
    assert_eq!(
        std::fs::read(out.join(SNES).join("Space Game (USA).sfc")).unwrap(),
        b"abcd"
    );
    // Only clean copies leftovers; the damaged zip stays behind.
    assert!(!out.join("leftovers").exists());
    assert!(!run.stdout.contains("leftovers/"), "{}", run.stdout);
    let games = std::fs::read_to_string(out.join("momrom-games.csv")).unwrap();
    let lines: Vec<_> = games.lines().collect();
    assert_eq!(lines.len(), 2, "{games}");
    assert!(
        lines[1].starts_with("snes,Space Game (USA),Space Game (USA),best match,"),
        "{games}"
    );

    // Europe first: the USA version is still copied, but Europe is missing.
    let run = run_command(
        "1g1r",
        "1g1r-yellow",
        &dat,
        &["--regions", "europe,usa", "--languages", "en"],
    );
    assert!(run.stdout.contains("🟡 1"), "{}", run.stdout);
    let games = std::fs::read_to_string(run.dir.join("out").join("momrom-games.csv")).unwrap();
    assert!(
        games.contains("snes,Space Game (USA),Space Game (USA),alternative match,"),
        "{games}"
    );

    // Only Europe allowed: found but left out.
    let run = run_command(
        "1g1r",
        "1g1r-orange",
        &dat,
        &["--regions", "europe", "--languages", "en", "--report-only"],
    );
    assert!(run.stdout.contains("🟠 1"), "{}", run.stdout);
    assert!(!run.dir.join("out").join("snes").exists());
}

#[test]
fn languages_filter_versions_and_unknown_ones_are_rejected() {
    let dat = matching_dat();
    // The USA version is English (implied by its region).
    let run = run_command(
        "1g1r",
        "lang-en",
        &dat,
        &["--regions", "usa", "--languages", "en", "--report-only"],
    );
    assert!(run.stdout.contains("🟢 1"), "{}", run.stdout);
    let run = run_command(
        "clean",
        "lang-xx",
        &dat,
        &["--languages", "xx", "--report-only"],
    );
    assert!(!run.success);
    assert!(
        run.stderr.contains("unknown language `xx`"),
        "{}",
        run.stderr
    );
}

#[test]
fn one_game_one_rom_needs_regions_and_languages() {
    let run = run_command("1g1r", "1g1r-no-regions", &matching_dat(), &[]);
    assert!(!run.success);
    assert!(
        run.stderr.contains("1g1r needs the regions and languages"),
        "{}",
        run.stderr
    );
    assert!(run.stderr.contains("--regions") && run.stderr.contains("--languages"));
    // The error lists what the DATs contain.
    assert!(
        run.stderr
            .contains("Regions in your DATs:\n    Europe   USA"),
        "{}",
        run.stderr
    );
    assert!(
        run.stderr.contains("Languages in your DATs:\n    En"),
        "{}",
        run.stderr
    );
    // Nothing was done: not even the output folder was created.
    assert!(!run.dir.join("out").exists());

    // Only what is missing is asked for.
    let run = run_command(
        "1g1r",
        "1g1r-no-languages",
        &matching_dat(),
        &["--regions", "usa"],
    );
    assert!(!run.success);
    assert!(
        run.stderr
            .contains("1g1r needs the languages you want, best first, e.g. --languages Sv,En"),
        "{}",
        run.stderr
    );
    assert!(
        !run.stderr.contains("Regions in your DATs"),
        "{}",
        run.stderr
    );
    let run = run_command(
        "1g1r",
        "1g1r-only-languages",
        &matching_dat(),
        &["--languages", "en"],
    );
    assert!(
        run.stderr.contains(
            "1g1r needs the regions you want, best first, e.g. --regions Europe,USA,World"
        ),
        "{}",
        run.stderr
    );
    assert!(
        !run.stderr.contains("Languages in your DATs"),
        "{}",
        run.stderr
    );
}

/// A Redump DAT with one PlayStation game on one disc: a cue sheet and a
/// track. The track is `abcd`; the cue sheet is the one momrom writes for
/// it, so the input needs no cue sheet.
const PS1_DAT: &str = r#"<?xml version="1.0"?>
<datafile>
	<header>
		<name>Sony - PlayStation</name>
		<homepage>redump.org</homepage>
		<url>http://redump.org/</url>
	</header>
	<game name="Disc Game (USA)">
		<rom name="Disc Game (USA).cue" size="81" crc="004baa99"/>
		<rom name="Disc Game (USA).bin" size="4" crc="ed82cd11"/>
	</game>
</datafile>
"#;

#[test]
fn discs_get_a_game_folder_and_a_cue_sheet_that_matches_the_dat() {
    let dir = temp_dir("ps1");
    let input = dir.join("in");
    std::fs::create_dir_all(&input).unwrap();
    std::fs::write(dir.join("ps1.dat"), PS1_DAT).unwrap();
    std::fs::write(input.join("my disc.bin"), b"abcd").unwrap();
    let out = momrom()
        .args(["clean", "--no-cache", "--dat"])
        .arg(dir.join("ps1.dat"))
        .arg(&input)
        .arg(dir.join("out"))
        .env("NO_COLOR", "1")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}");
    assert!(
        stdout.contains("1 file written by momrom (cue sheets that match the DAT, and playlists)"),
        "{stdout}"
    );
    let folder = dir.join("out").join("roms/psx/Disc Game (USA)");
    assert_eq!(
        std::fs::read(folder.join("Disc Game (USA).bin")).unwrap(),
        b"abcd"
    );
    assert_eq!(
        std::fs::read_to_string(folder.join("Disc Game (USA).cue")).unwrap(),
        "FILE \"Disc Game (USA).bin\" BINARY\r\n  TRACK 01 MODE2/2352\r\n    INDEX 01 00:00:00\r\n"
    );
}

/// A game list for `1g1r --games`, in a folder of its own.
fn game_list(name: &str, text: &str) -> PathBuf {
    let dir = temp_dir(&format!("{name}-list"));
    let path = dir.join("handheld.txt");
    std::fs::write(&path, text).unwrap();
    path
}

/// [`matching_dat`] plus a game only released in Japan.
fn dat_with_japan_only_game() -> String {
    matching_dat().replace(
        "</datafile>",
        r#"	<game name="Other Game (Japan)" id="0003">
		<rom name="Other Game (Japan).sfc" size="8" crc="00000002"/>
	</game>
</datafile>"#,
    )
}

#[test]
fn a_game_list_picks_only_the_games_on_it() {
    let dat = dat_with_japan_only_game();
    let list = game_list("games-both", "# handheld\nspace game\nsnes/Other Game\n");
    let run = run_command(
        "1g1r",
        "games-both",
        &dat,
        &[
            "--regions",
            "usa",
            "--languages",
            "en",
            "--games",
            list.to_str().unwrap(),
        ],
    );
    assert!(run.success, "{}\n{}", run.stdout, run.stderr);
    assert!(
        run.stdout.contains("2 games picked by 2 lines"),
        "{}",
        run.stdout
    );
    // Other Game has no allowed version, but it is on the list: red.
    assert!(
        run.stdout.contains("🟢 1   🟡 0   🟠 0   🔴 1"),
        "{}",
        run.stdout
    );
    let games = std::fs::read_to_string(run.dir.join("out").join("momrom-games.csv")).unwrap();
    assert!(
        games.contains("snes,Space Game (USA),Space Game (USA),best match,"),
        "{games}"
    );
    assert!(
        games.contains("snes,Other Game (Japan),Other Game (Japan),not found,"),
        "{games}"
    );

    // A list without Space Game: its file is not on the list.
    let list = game_list("games-other", "Other Game\n");
    let run = run_command(
        "1g1r",
        "games-other",
        &dat,
        &[
            "--regions",
            "usa",
            "--languages",
            "en",
            "--games",
            list.to_str().unwrap(),
        ],
    );
    assert!(run.success, "{}\n{}", run.stdout, run.stderr);
    let out = run.dir.join("out");
    assert!(!out.join(SNES).join("Space Game (USA).sfc").exists());
    let files = std::fs::read_to_string(out.join("momrom-files.csv")).unwrap();
    assert!(files.contains(",skipped,not on game list,"), "{files}");
    let games = std::fs::read_to_string(out.join("momrom-games.csv")).unwrap();
    assert!(!games.contains("Space Game"), "{games}");
}

#[test]
fn a_game_list_with_unknown_titles_stops_before_scanning() {
    let list = game_list("games-typo", "Spcae Game\nsnse/Space Game\n");
    let run = run_command(
        "1g1r",
        "games-typo",
        &matching_dat(),
        &[
            "--regions",
            "usa",
            "--languages",
            "en",
            "--games",
            list.to_str().unwrap(),
        ],
    );
    assert!(!run.success);
    assert!(
        run.stderr
            .contains("2 lines of the game list match no game"),
        "{}",
        run.stderr
    );
    assert!(
        run.stderr
            .contains("line 1: Spcae Game  did you mean: `snes/Space Game`"),
        "{}",
        run.stderr
    );
    assert!(
        run.stderr
            .contains("line 2: snse/Space Game  unknown system, did you mean `snes`?"),
        "{}",
        run.stderr
    );
    assert!(!run.stdout.contains("Scanning"), "{}", run.stdout);
    assert!(
        !run.dir.join("out").exists()
            || std::fs::read_dir(run.dir.join("out"))
                .unwrap()
                .next()
                .is_none()
    );
}

#[test]
fn clean_has_no_games_flag() {
    let out = momrom()
        .args(["clean", "--dat", "x", "--games", "list.txt", "in", "out"])
        .output()
        .unwrap();
    assert!(!out.status.success());
}

#[test]
fn cartridge_dumps_that_cannot_be_placed_get_one_line() {
    let dir = temp_dir("unplaced-cartridges");
    let input = dir.join("in");
    std::fs::create_dir_all(&input).unwrap();
    std::fs::write(input.join("Space Game (USA).sfc"), b"abcd").unwrap();
    std::fs::write(input.join("Odd Game.rom"), b"efgh").unwrap();
    std::fs::create_dir_all(dir.join("dats")).unwrap();
    std::fs::write(dir.join("dats").join("snes.dat"), matching_dat()).unwrap();
    let out = momrom()
        .args(["clean", "--report-only"])
        .arg(&input)
        .arg(dir.join("out"))
        .env("NO_COLOR", "1")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let maybe = stdout
        .find("1 file (.rom) could be a cartridge dump.")
        .unwrap_or_else(|| panic!("{stdout}"));
    assert!(stdout[maybe..].contains("❓ Cartridge systems"), "{stdout}");
    assert!(
        stdout.contains("Only if you have cartridge games."),
        "{stdout}"
    );
    // A .rom is no disc image.
    assert!(!stdout.contains("Redump"), "{stdout}");
}

/// No-Intro's daily pack: a zip with the DATs of several systems.
fn write_pack(path: &std::path::Path, dats: &[(&str, String)]) {
    use std::io::Write;
    let file = std::fs::File::create(path).unwrap();
    let mut zip = zip::ZipWriter::new(file);
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, text) in dats {
        zip.start_file(format!("Pack/No-Intro/{name}"), options)
            .unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap();
}

#[test]
fn with_the_pack_there_it_is_not_offered_again() {
    let dir = temp_dir("pack-there");
    let input = dir.join("in");
    std::fs::create_dir_all(&input).unwrap();
    // A file for a system with no DAT in the pack, and one that could be
    // any cartridge dump.
    std::fs::write(input.join("Old Game (Japan).sg"), b"efgh").unwrap();
    std::fs::write(input.join("Thing.rom"), b"ijkl").unwrap();
    std::fs::create_dir_all(dir.join("dats")).unwrap();
    let nes = DAT.replace(
        "Nintendo - Super Nintendo Entertainment System",
        "Nintendo - Nintendo Entertainment System (Headerless)",
    );
    write_pack(
        &dir.join("dats").join("No-Intro Love Pack (PC).zip"),
        &[
            (
                "Nintendo - Super Nintendo Entertainment System (Parent-Clone).dat",
                DAT.to_string(),
            ),
            (
                "Nintendo - Nintendo Entertainment System (Headerless) (Parent-Clone).dat",
                nes,
            ),
        ],
    );
    let out = momrom()
        .args(["clean", "--report-only"])
        .arg(&input)
        .arg(dir.join("out"))
        .env("NO_COLOR", "1")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{stdout}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(stdout.contains("✓  NES "), "{stdout}");
    assert!(stdout.contains("✓  SNES "), "{stdout}");
    assert!(!stdout.contains("op=daily"), "{stdout}");
    assert!(!stdout.contains("Cartridge systems"), "{stdout}");
    assert!(
        stdout.contains("Your No-Intro zip has no DAT momrom can use for SG-1000"),
        "{stdout}"
    );
}
