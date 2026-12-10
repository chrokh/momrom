use std::process::Command;

fn momrom() -> Command {
    Command::new(env!("CARGO_BIN_EXE_momrom"))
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
fn dat_is_required() {
    let out = momrom().args(["clean", "in", "out"]).output().unwrap();
    assert!(!out.status.success());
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
    let out = momrom()
        .args(["clean", "--dat", "does-not-exist.xml", "in", "out"])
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

/// Run `momrom clean` on a small synthetic input and return stdout.
fn clean_scan(name: &str, extra: &[&str]) -> (String, std::path::PathBuf) {
    clean_scan_with(name, DAT, extra)
}

fn clean_scan_with(name: &str, dat: &str, extra: &[&str]) -> (String, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("momrom-cli-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let input = dir.join("in");
    std::fs::create_dir_all(input.join("sub")).unwrap();
    std::fs::write(dir.join("snes.dat"), dat).unwrap();
    std::fs::write(input.join("sub").join("Space Game (USA).sfc"), b"abcd").unwrap();
    std::fs::write(input.join("broken.zip"), b"not a zip").unwrap();

    let out = momrom()
        .arg("clean")
        .args(extra)
        .arg("--dat")
        .arg(dir.join("snes.dat"))
        .arg(&input)
        .arg(dir.join("out"))
        .env("NO_COLOR", "1")
        .output()
        .unwrap();
    (String::from_utf8_lossy(&out.stdout).into_owned(), input)
}

#[test]
fn scanning_only_prints_counts_and_never_changes_input() {
    let (text, input) = clean_scan("scan", &[]);
    assert!(!text.contains("Space Game (USA).sfc"), "{text}");
    assert!(!text.contains("broken.zip"), "{text}");
    assert!(text.contains("1 file found"), "{text}");
    assert!(text.contains("1 file could not be read"), "{text}");
    assert!(text.contains("--verbose"), "{text}");
    assert_eq!(
        std::fs::read(input.join("sub").join("Space Game (USA).sfc")).unwrap(),
        b"abcd"
    );
}

#[test]
fn verbose_scanning_lists_files_that_could_not_be_read() {
    let (text, _) = clean_scan_with("scan-verbose", &matching_dat(), &["--verbose"]);
    // Files that were read fine are not listed.
    assert!(!text.contains("Space Game (USA).sfc"), "{text}");
    assert!(text.contains("1 file found"), "{text}");
    assert!(text.contains("1 file could not be read"), "{text}");
    assert_eq!(text.matches("broken.zip").count(), 1, "{text}");
    assert!(
        text.contains("broken.zip  damaged or unsupported zip archive"),
        "{text}"
    );
}

#[test]
fn matching_reports_games_and_unknown_files() {
    // `abcd` has CRC32 ed82cd11. Without a SHA1 in the DAT, CRC32 + size
    // verifies it.
    let dat = DAT.replace(r#"size="4" crc="00000000""#, r#"size="4" crc="ed82cd11""#);
    let (text, _) = clean_scan_with("match", &dat, &[]);
    assert!(text.contains("Matching"), "{text}");
    assert!(text.contains("1 of 1 game"), "{text}");
    assert!(text.contains("1 version"), "{text}");
    assert!(text.contains("1 file identified"), "{text}");
    assert!(!text.contains("not recognized"), "{text}");
    // Results are games, not files.
    assert!(!text.contains("Space Game (USA).sfc"), "{text}");
}

#[test]
fn unknown_files_are_listed_only_with_verbose() {
    let (text, _) = clean_scan("unknown", &[]);
    assert!(text.contains("1 file not recognized"), "{text}");
    assert!(!text.contains("Space Game (USA).sfc"), "{text}");

    let (text, _) = clean_scan("unknown-verbose", &["-v"]);
    assert!(text.contains("1 file not recognized"), "{text}");
    assert!(text.contains("Space Game (USA).sfc"), "{text}");
}
