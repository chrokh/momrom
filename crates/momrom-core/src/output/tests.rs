//! Tests with synthetic ROMs and small synthetic P/C DATs, written to a
//! temporary folder.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use sha1::Digest;

use super::*;
use crate::dat::ExcludableType;
use crate::matching::{self, Index};

/// Made-up ROM bytes.
fn rom(len: usize, seed: u8) -> Vec<u8> {
    (0..len)
        .map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed))
        .collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn rom_xml(name: &str, data: &[u8]) -> String {
    format!(
        r#"<rom name="{name}" size="{}" crc="{:08x}" sha1="{}"/>"#,
        data.len(),
        crc32fast::hash(data),
        hex(&sha1::Sha1::digest(data))
    )
}

/// A game. `extra` goes into the `<game>` tag, e.g. ` isbios="yes"`.
fn game(id: &str, clone_of: Option<&str>, name: &str, extra: &str, roms: &[String]) -> String {
    let clone = clone_of
        .map(|c| format!(r#" cloneofid="{c}""#))
        .unwrap_or_default();
    format!(
        r#"<game name="{name}" id="{id}"{clone}{extra}><description>{name}</description>{}</game>"#,
        roms.join("")
    )
}

/// An SNES P/C DAT with `games`, plus a parent/clone pair nothing matches.
fn dat(games: &[String]) -> Dat {
    let filler = rom(3, 255);
    let mut games = games.to_vec();
    games.push(game(
        "9998",
        None,
        "Filler (USA)",
        "",
        &[rom_xml("f.sfc", &filler)],
    ));
    games.push(game(
        "9999",
        Some("9998"),
        "Filler (Europe)",
        "",
        &[rom_xml("f.sfc", &filler)],
    ));
    Dat::parse_str(&format!(
        r#"<?xml version="1.0"?>
<datafile>
	<header>
		<name>Nintendo - Super Nintendo Entertainment System (Parent-Clone)</name>
		<homepage>No-Intro</homepage>
	</header>
	{}
</datafile>"#,
        games.join("\n")
    ))
    .unwrap()
}

const SNES: &str = "roms/snes";

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("momrom-output-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_zip(path: &Path, entries: &[(&str, &[u8])]) {
    let mut zip = zip::ZipWriter::new(fs::File::create(path).unwrap());
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for (name, data) in entries {
        zip.start_file(*name, opts).unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap();
}

fn write_7z(path: &Path, entries: &[(&str, &[u8])]) {
    let mut sz = sevenz_rust2::ArchiveWriter::create(path).unwrap();
    for (name, data) in entries {
        sz.push_archive_entry(
            sevenz_rust2::ArchiveEntry::new_file(name),
            Some(std::io::Cursor::new(data.to_vec())),
        )
        .unwrap();
    }
    sz.finish().unwrap();
}

/// Scan `input`, match it against `dats` and plan `clean`.
fn plan(dats: &[Dat], input: &Path, filter: &Filter) -> (ScanReport, Plan) {
    let index = Index::new(dats);
    let scan = crate::scan::scan(input, |_| {}).unwrap();
    let matched = matching::match_files(dats, &index, &scan);
    let plan = plan_clean(dats, &scan, &matched, filter);
    (scan, plan)
}

/// Every file under `dir`, relative, sorted, with `/` separators.
fn files_in(dir: &Path) -> Vec<String> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
        for e in fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(root, &p, out);
            } else {
                let rel = p.strip_prefix(root).unwrap();
                let parts: Vec<_> = rel.iter().map(|c| c.to_string_lossy()).collect();
                out.push(parts.join("/"));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

// --- check_folders ----------------------------------------------------------

#[test]
fn output_may_be_missing_empty_or_hold_only_os_clutter() {
    let dir = temp_dir("check-ok");
    let input = dir.join("in");
    fs::create_dir_all(&input).unwrap();

    check_folders(&input, &dir.join("new").join("deeper")).unwrap();

    let empty = dir.join("empty");
    fs::create_dir_all(&empty).unwrap();
    check_folders(&input, &empty).unwrap();

    let clutter = dir.join("clutter");
    fs::create_dir_all(&clutter).unwrap();
    for name in [".DS_Store", "THUMBS.DB", "desktop.ini"] {
        fs::write(clutter.join(name), b"x").unwrap();
    }
    check_folders(&input, &clutter).unwrap();
    // Checking creates nothing.
    assert!(!dir.join("new").exists());
}

#[test]
fn output_with_files_not_in_the_plan_is_refused() {
    let dir = temp_dir("check-not-empty");
    let input = dir.join("in");
    let out = dir.join("out");
    fs::create_dir_all(&input).unwrap();
    fs::create_dir_all(out.join("sub")).unwrap();
    // OS clutter, also deeper down, does not count.
    fs::write(out.join("._Game.sfc"), b"x").unwrap();
    fs::write(out.join("sub").join(".DS_Store"), b"x").unwrap();
    // Whether the files fit is checked against the plan, later.
    check_folders(&input, &out).unwrap();
    assert_eq!(
        check_output(&Plan::default(), &out, |_, _| {}).unwrap(),
        Existing::default()
    );

    fs::write(out.join("sub").join("Game.sfc"), b"x").unwrap();
    let err = check_output(&Plan::default(), &out, |_, _| {}).unwrap_err();
    let FolderError::DoesNotFit { files, .. } = &err else {
        panic!("{err}");
    };
    assert_eq!(
        files,
        &[MisfitFile {
            path: Path::new("sub").join("Game.sfc"),
            misfit: Misfit::NotInPlan
        }]
    );
    assert!(err.to_string().contains("never overwrites or deletes"));

    fs::write(dir.join("file"), b"x").unwrap();
    let err = check_folders(&input, &dir.join("file")).unwrap_err();
    assert!(matches!(err, FolderError::NotAFolder { .. }), "{err}");
}

#[test]
fn nested_or_same_folders_are_refused() {
    let dir = temp_dir("check-nested");
    let input = dir.join("in");
    fs::create_dir_all(&input).unwrap();

    let err = check_folders(&input, &input).unwrap_err();
    assert!(matches!(err, FolderError::Same { .. }), "{err}");

    // Inside the input, even when it does not exist yet.
    let err = check_folders(&input, &input.join("new").join("out")).unwrap_err();
    assert!(
        matches!(err, FolderError::OutputInsideInput { .. }),
        "{err}"
    );

    // `..` is resolved: `in/x/../out` is inside `in`.
    let err = check_folders(&input, &input.join("x").join("..").join("out")).unwrap_err();
    assert!(
        matches!(err, FolderError::OutputInsideInput { .. }),
        "{err}"
    );

    let err = check_folders(&input, &dir).unwrap_err();
    assert!(
        matches!(err, FolderError::InputInsideOutput { .. }),
        "{err}"
    );

    // A sibling whose name starts like the input is fine.
    check_folders(&input, &dir.join("in2")).unwrap();
}

#[test]
fn missing_input_is_an_error() {
    let dir = temp_dir("check-missing-input");
    let err = check_folders(&dir.join("nope"), &dir.join("out")).unwrap_err();
    assert!(matches!(err, FolderError::Io { .. }), "{err}");
}

// --- plan_clean -------------------------------------------------------------

#[test]
fn plans_every_allowed_version_with_the_dat_names() {
    let dir = temp_dir("plan");
    let input = dir.join("in");
    fs::create_dir_all(&input).unwrap();
    let usa = rom(4096, 1);
    let eur = rom(4096, 2);
    let beta = rom(4096, 3);
    let bios = rom(1024, 4);
    let disk1 = rom(2048, 5);
    for (name, data) in [
        ("1.bin", &usa),
        ("2.bin", &eur),
        ("3.bin", &beta),
        ("4.bin", &bios),
        ("5.bin", &disk1),
    ] {
        fs::write(input.join(name), data).unwrap();
    }
    let d = [dat(&[
        game(
            "1",
            None,
            "Game (USA)",
            "",
            &[rom_xml("Game (USA).sfc", &usa)],
        ),
        game(
            "2",
            Some("1"),
            "Game (Europe)",
            "",
            &[rom_xml("Game (Europe).sfc", &eur)],
        ),
        game(
            "3",
            Some("1"),
            "Game (USA) (Beta)",
            "",
            &[rom_xml("Game (USA) (Beta).sfc", &beta)],
        ),
        game(
            "4",
            None,
            "[BIOS] Boot (Japan)",
            r#" isbios="yes""#,
            &[rom_xml("[BIOS] Boot (Japan).bin", &bios)],
        ),
        game(
            "5",
            None,
            "Two Parts (USA)",
            "",
            &[
                rom_xml("Two Parts (USA) (Part 1).bin", &disk1),
                rom_xml("Two Parts (USA) (Part 2).bin", &rom(2048, 6)),
            ],
        ),
    ])];

    let (_, p) = plan(&d, &input, &Filter::default());
    let dests: Vec<_> = p.copies.iter().map(|c| c.dest.clone()).collect();
    let sys = PathBuf::from(SNES);
    // No rule names the BIOS, so it keeps its own name in its system's
    // folder.
    assert_eq!(
        dests,
        [
            sys.join("Game (USA).sfc"),
            sys.join("Game (Europe).sfc"),
            sys.join("Two Parts (USA) (Part 1).bin"),
            Path::new("bios")
                .join("snes")
                .join("[BIOS] Boot (Japan).bin"),
        ]
    );
    assert_eq!(
        p.excluded,
        [ExcludedGame {
            dat: 0,
            game: GameId(2),
            reason: Exclusion::Type(ExcludableType::Beta)
        }]
    );
    assert!(p.skipped.is_empty());

    // Region filter; BIOS entries are never filtered by it.
    let filter = Filter {
        regions: Some(vec!["Europe".to_string()]),
        include: vec![ExcludableType::Beta],
        languages: None,
    };
    let (_, p) = plan(&d, &input, &filter);
    let names: Vec<_> = p
        .copies
        .iter()
        .map(|c| c.dest.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["Game (Europe).sfc", "[BIOS] Boot (Japan).bin"]);
    let reasons: Vec<_> = p.excluded.iter().map(|e| e.reason.clone()).collect();
    assert_eq!(
        reasons,
        [Exclusion::Region, Exclusion::Region, Exclusion::Region]
    );
}

#[test]
fn unsafe_and_clashing_names_are_skipped() {
    let dir = temp_dir("plan-unsafe");
    let input = dir.join("in");
    fs::create_dir_all(&input).unwrap();
    let a = rom(4096, 7);
    let b = rom(4096, 8);
    let c = rom(4096, 9);
    fs::write(input.join("a"), &a).unwrap();
    fs::write(input.join("b"), &b).unwrap();
    fs::write(input.join("c"), &c).unwrap();
    let d = [dat(&[
        game("1", None, "A (USA)", "", &[rom_xml("../../evil.sfc", &a)]),
        game("2", None, "B (USA)", "", &[rom_xml("Same.sfc", &b)]),
        game("3", None, "C (USA)", "", &[rom_xml("same.SFC", &c)]),
    ])];
    let (_, p) = plan(&d, &input, &Filter::default());
    assert_eq!(p.copies.len(), 1);
    assert_eq!(p.skipped.len(), 2);
    assert_eq!(p.skipped[0].reason, SkipReason::UnsafeName);
    assert!(matches!(p.skipped[1].reason, SkipReason::NameTaken(_)));
}

#[test]
fn safe_names() {
    assert_eq!(safe_name("Game (USA).sfc"), Some("Game (USA).sfc"));
    assert_eq!(
        safe_name("[BIOS] Boot (Japan).bin"),
        Some("[BIOS] Boot (Japan).bin")
    );
    for bad in [
        "",
        ".",
        "..",
        "a/b",
        r"a\b",
        "a:b",
        "a?",
        "trailing.",
        "nul\0",
    ] {
        assert_eq!(safe_name(bad), None, "{bad:?}");
    }
}

// --- write ------------------------------------------------------------------

#[test]
fn copies_loose_zip_and_7z_files_byte_for_byte() {
    let dir = temp_dir("write");
    let input = dir.join("in");
    fs::create_dir_all(input.join("sub")).unwrap();
    let loose = rom(4096, 10);
    let zipped = rom(4096, 11);
    let in_7z = rom(4096, 12);
    let snes = rom(8192, 13);
    let mut headered = vec![0xAAu8; 512];
    headered.extend(&snes);
    fs::write(input.join("sub").join("whatever.sfc"), &loose).unwrap();
    fs::write(input.join("Headered (USA).smc"), &headered).unwrap();
    write_zip(
        &input.join("pack.zip"),
        &[("x.sfc", &zipped), ("readme.txt", b"hi")],
    );
    write_7z(
        &input.join("pack.7z"),
        &[("y.sfc", &in_7z), ("z.txt", b"yo")],
    );
    let originals = files_in(&input);

    let d = [dat(&[
        game(
            "1",
            None,
            "Loose (USA)",
            "",
            &[rom_xml("Loose (USA).sfc", &loose)],
        ),
        game(
            "2",
            None,
            "Zipped (USA)",
            "",
            &[rom_xml("Zipped (USA).sfc", &zipped)],
        ),
        game(
            "3",
            None,
            "Seven (USA)",
            "",
            &[rom_xml("Seven (USA).sfc", &in_7z)],
        ),
        game(
            "4",
            None,
            "Headered (USA)",
            "",
            &[rom_xml("Headered (USA).sfc", &snes)],
        ),
    ])];
    let (_, p) = plan(&d, &input, &Filter::default());
    assert_eq!(p.copies.len(), 4);

    let out = dir.join("out");
    let mut events = 0;
    let report = write(&p, &input, &out, &Existing::default(), |event| {
        let WriteEvent::Progress { done, total, .. } = event else {
            panic!("nothing should go to leftovers/");
        };
        events += 1;
        assert_eq!(total, 4);
        assert_eq!(done, events);
    })
    .unwrap();
    assert_eq!(report.copied, 4, "{:?}", report.failed);
    assert!(report.failed.is_empty());
    assert_eq!(events, 4);

    let sys = out.join(SNES);
    assert_eq!(fs::read(sys.join("Loose (USA).sfc")).unwrap(), loose);
    assert_eq!(fs::read(sys.join("Zipped (USA).sfc")).unwrap(), zipped);
    assert_eq!(fs::read(sys.join("Seven (USA).sfc")).unwrap(), in_7z);
    // The copier header is kept: the copy is the file as it was.
    assert_eq!(fs::read(sys.join("Headered (USA).sfc")).unwrap(), headered);
    assert_eq!(files_in(&out).len(), 4);

    // The input is untouched.
    assert_eq!(files_in(&input), originals);
    assert_eq!(
        fs::read(input.join("sub").join("whatever.sfc")).unwrap(),
        loose
    );

    // A second run that was not checked against the folder is refused
    // before writing.
    let err = write(&p, &input, &out, &Existing::default(), |_| {}).unwrap_err();
    assert!(matches!(err, FolderError::DoesNotFit { .. }), "{err}");
}

#[test]
fn a_file_that_changed_since_the_scan_is_not_copied() {
    let dir = temp_dir("write-changed");
    let input = dir.join("in");
    fs::create_dir_all(&input).unwrap();
    let a = rom(4096, 14);
    let b = rom(4096, 15);
    fs::write(input.join("a.sfc"), &a).unwrap();
    fs::write(input.join("b.sfc"), &b).unwrap();
    let d = [dat(&[
        game("1", None, "A (USA)", "", &[rom_xml("A (USA).sfc", &a)]),
        game("2", None, "B (USA)", "", &[rom_xml("B (USA).sfc", &b)]),
    ])];
    let (_, p) = plan(&d, &input, &Filter::default());

    fs::write(input.join("a.sfc"), rom(4096, 99)).unwrap();
    fs::remove_file(input.join("b.sfc")).unwrap();

    let out = dir.join("out");
    let report = write(&p, &input, &out, &Existing::default(), |_| {}).unwrap();
    assert_eq!(report.copied, 0);
    assert_eq!(report.failed.len(), 2);
    assert_eq!(report.failed[0].error, CopyError::Changed);
    assert!(matches!(report.failed[1].error, CopyError::Read(_)));
    assert!(files_in(&out).is_empty());
}

#[test]
fn a_file_that_grew_or_shrank_is_removed_again() {
    let dir = temp_dir("write-grew");
    let input = dir.join("in");
    fs::create_dir_all(&input).unwrap();
    let a = rom(4096, 17);
    let b = rom(4096, 18);
    let c = rom(4096, 19);
    fs::write(input.join("a.sfc"), &a).unwrap();
    fs::write(input.join("b.sfc"), &b).unwrap();
    write_7z(&input.join("c.7z"), &[("c.sfc", &c)]);
    let d = [dat(&[
        game("1", None, "A (USA)", "", &[rom_xml("A (USA).sfc", &a)]),
        game("2", None, "B (USA)", "", &[rom_xml("B (USA).sfc", &b)]),
        game("3", None, "C (USA)", "", &[rom_xml("C (USA).sfc", &c)]),
    ])];
    let (_, p) = plan(&d, &input, &Filter::default());

    // Streamed copies are checked when they are done, and removed if they
    // do not match: one file grew, one shrank, and one archive entry
    // changed.
    fs::write(input.join("a.sfc"), [a.as_slice(), b"more"].concat()).unwrap();
    fs::write(input.join("b.sfc"), &b[..100]).unwrap();
    write_7z(&input.join("c.7z"), &[("c.sfc", &rom(4096, 98))]);

    let out = dir.join("out");
    let report = write(&p, &input, &out, &Existing::default(), |_| {}).unwrap();
    assert_eq!(report.copied, 0);
    let errors: Vec<_> = report.failed.iter().map(|f| f.error.clone()).collect();
    assert_eq!(errors, vec![CopyError::Changed; 3]);
    assert!(files_in(&out).is_empty(), "{:?}", files_in(&out));
}

#[test]
fn one_rom_used_by_two_games_is_copied_twice() {
    let dir = temp_dir("write-shared");
    let input = dir.join("in");
    fs::create_dir_all(&input).unwrap();
    let data = rom(4096, 16);
    write_zip(&input.join("one.zip"), &[("only.sfc", &data)]);
    let d = [dat(&[
        game(
            "1",
            None,
            "First (USA)",
            "",
            &[rom_xml("First (USA).sfc", &data)],
        ),
        game(
            "2",
            None,
            "Second (USA)",
            "",
            &[rom_xml("Second (USA).sfc", &data)],
        ),
    ])];
    let (_, p) = plan(&d, &input, &Filter::default());
    let out = dir.join("out");
    let report = write(&p, &input, &out, &Existing::default(), |_| {}).unwrap();
    assert_eq!(report.copied, 2);
    let sys = out.join(SNES);
    assert_eq!(fs::read(sys.join("First (USA).sfc")).unwrap(), data);
    assert_eq!(fs::read(sys.join("Second (USA).sfc")).unwrap(), data);
}

// --- outcomes and report -----------------------------------------------------

#[test]
fn every_dat_entry_gets_an_outcome_and_a_report_row() {
    let dir = temp_dir("report");
    let input = dir.join("in");
    fs::create_dir_all(&input).unwrap();
    let usa = rom(4096, 30);
    let beta = rom(4096, 31);
    let part1 = rom(2048, 32);
    fs::write(input.join("usa.sfc"), &usa).unwrap();
    fs::write(input.join("copy of usa.sfc"), &usa).unwrap();
    fs::write(input.join("beta.sfc"), &beta).unwrap();
    fs::write(input.join("part1.bin"), &part1).unwrap();
    fs::write(input.join("notes.txt"), b"hello").unwrap();
    let d = [dat(&[
        game(
            "1",
            None,
            "Game (Japan, USA)",
            "",
            &[rom_xml("Game (Japan, USA).sfc", &usa)],
        ),
        game(
            "2",
            Some("1"),
            "Game (Europe)",
            "",
            &[rom_xml("Game (Europe).sfc", &rom(4096, 33))],
        ),
        game(
            "3",
            Some("1"),
            "Game (USA) (Beta)",
            "",
            &[rom_xml("Game (USA) (Beta).sfc", &beta)],
        ),
        game(
            "4",
            None,
            "Two Parts (USA)",
            "",
            &[
                rom_xml("Two Parts (USA) (Part 1).bin", &part1),
                rom_xml("Two Parts (USA) (Part 2).bin", &rom(2048, 34)),
            ],
        ),
    ])];
    let index = Index::new(&d);
    let scan = crate::scan::scan(&input, |_| {}).unwrap();
    let matched = matching::match_files(&d, &index, &scan);
    let p = plan_clean(&d, &scan, &matched, &Filter::default());

    // A run with --report-only has outcomes too.
    let dry = outcomes(&d, &scan, &matched, &p, None);
    let out = dir.join("out");
    let written = write(&p, &input, &out, &Existing::default(), |_| {}).unwrap();
    let all = outcomes(&d, &scan, &matched, &p, Some(&written));
    assert_eq!(dry, all);

    let statuses: Vec<_> = all.iter().map(|o| o.status.clone()).collect();
    assert_eq!(
        statuses,
        [
            Status::Copied,
            Status::Missing,
            Status::LeftOut(Exclusion::Type(ExcludableType::Beta)),
            Status::Copied,
            // The two filler entries.
            Status::Missing,
            Status::Missing,
        ]
    );
    assert_eq!(all[2].sources[0].file_name(), "beta.sfc");
    assert_eq!(
        Totals::of(&all),
        Totals {
            copied: 2,
            left_out: 1,
            not_chosen: 0,
            failed: 0,
            missing: 3
        }
    );

    let [games, _, files, _] =
        write_reports(&out, &input, &d, &scan, &matched, &all, None, &p, &written).unwrap();
    assert_eq!(games, out.join(GAMES_REPORT));
    assert_eq!(files, out.join(FILES_REPORT));

    let csv = fs::read_to_string(&games).unwrap();
    let lines: Vec<_> = csv.lines().collect();
    assert_eq!(lines[0], "system,game,group,status,output,source");
    assert_eq!(
        lines[1],
        format!(
            r#"snes,"Game (Japan, USA)","Game (Japan, USA)",taken,{},usa.sfc"#,
            csv_path(&["roms", "snes", "Game (Japan, USA).sfc"])
        )
    );
    assert_eq!(
        lines[2],
        r#"snes,Game (Europe),"Game (Japan, USA)",missing,,"#
    );
    assert_eq!(
        lines[3],
        r#"snes,Game (USA) (Beta),"Game (Japan, USA)",filtered out,,beta.sfc"#
    );
    assert!(
        lines[4].starts_with("snes,Two Parts (USA),Two Parts (USA),taken,roms"),
        "{}",
        lines[4]
    );
    // One row per DAT entry, nothing else.
    assert_eq!(lines.len(), 1 + 6);

    // One row per input file, sorted by path.
    let csv = fs::read_to_string(&files).unwrap();
    let lines: Vec<_> = csv.lines().collect();
    let crc = |data: &[u8]| format!("{:08x}", crc32fast::hash(data));
    assert_eq!(
        lines,
        [
            "file,size,crc32,status,reason,system,game,output".to_string(),
            format!(
                "beta.sfc,4096,{},skipped,beta,snes,Game (USA) (Beta),",
                crc(&beta)
            ),
            format!(
                r#"copy of usa.sfc,4096,{},skipped,duplicate,snes,"Game (Japan, USA)","#,
                crc(&usa)
            ),
            // This scan reads every file (no fast path), so it has a CRC32.
            format!("notes.txt,5,{},skipped,not in DATs,,,", crc(b"hello")),
            format!(
                "part1.bin,2048,{},taken,verified,snes,Two Parts (USA),{}",
                crc(&part1),
                csv_path(&["roms", "snes", "Two Parts (USA) (Part 1).bin"])
            ),
            format!(
                r#"usa.sfc,4096,{},taken,verified,snes,"Game (Japan, USA)",{}"#,
                crc(&usa),
                csv_path(&["roms", "snes", "Game (Japan, USA).sfc"])
            ),
        ]
    );

    // The reports are the only files momrom replaces: writing them again
    // gives the same files, and leaves no temporary file behind.
    let before = files_in(&out);
    let games = fs::read(out.join(GAMES_REPORT)).unwrap();
    write_reports(&out, &input, &d, &scan, &matched, &all, None, &p, &written).unwrap();
    assert_eq!(files_in(&out), before);
    assert_eq!(fs::read(out.join(GAMES_REPORT)).unwrap(), games);
}

/// A relative path as the report writes it, quoted if needed.
fn csv_path(parts: &[&str]) -> String {
    let p: PathBuf = parts.iter().collect();
    let s = p.to_string_lossy().into_owned();
    if s.contains(',') {
        format!("\"{s}\"")
    } else {
        s
    }
}

#[test]
fn variants_go_side_by_side_and_ines_copies_are_named_nes() {
    let dir = temp_dir("variants");
    let input = dir.join("in");
    fs::create_dir_all(&input).unwrap();
    // A headerless ROM as the DAT lists it, and the user's file with an
    // iNES header in front of it.
    let plain = rom(8192, 40);
    let mut headered = b"NES\x1a".to_vec();
    headered.extend_from_slice(&[1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    headered.extend_from_slice(&plain);
    fs::write(input.join("Ball Game (USA).nes"), &headered).unwrap();
    let other = rom(8192, 41);
    let loose = rom(4096, 42);
    fs::write(input.join("Other.unh"), &loose).unwrap();
    let nes = Dat::parse_str(&format!(
        r#"<?xml version="1.0"?>
<datafile>
	<header>
		<name>Nintendo - Nintendo Entertainment System (Headerless) (Parent-Clone)</name>
		<homepage>No-Intro</homepage>
	</header>
	{}
	{}
	{}
</datafile>"#,
        game(
            "1",
            None,
            "Ball Game (USA)",
            "",
            &[
                rom_xml("Ball Game (USA).unh", &plain),
                rom_xml("Ball Game (USA) (No EXP chip).unh", &other),
            ],
        ),
        game(
            "2",
            None,
            "Other (USA)",
            "",
            &[rom_xml("Other (USA).unh", &loose)],
        ),
        game(
            "3",
            Some("2"),
            "Other (Europe)",
            "",
            &[rom_xml("Other (Europe).unh", &rom(4096, 43))],
        ),
    ))
    .unwrap();
    let d = [nes];
    let (scan, p) = plan(&d, &input, &Filter::default());
    let dests: Vec<_> = p.copies.iter().map(|c| c.dest.clone()).collect();
    let sys = PathBuf::from("roms/nes");
    assert_eq!(
        dests,
        [
            // No game folder, and `.nes` because the copy has a header.
            sys.join("Ball Game (USA).nes"),
            // No header: the DAT's name is kept.
            sys.join("Other (USA).unh"),
        ]
    );

    let index = Index::new(&d);
    let matched = matching::match_files(&d, &index, &scan);
    let all = outcomes(&d, &scan, &matched, &p, None);
    assert_eq!(all[0].status, Status::Copied);
    assert_eq!(all[0].missing_variants, [1]);
    assert_eq!(Totals::of(&all).copied, 2);

    // The copy is the user's file, header and all.
    let out = dir.join("out");
    write(&p, &input, &out, &Existing::default(), |_| {}).unwrap();
    assert_eq!(
        fs::read(out.join("roms/nes").join("Ball Game (USA).nes")).unwrap(),
        headered
    );
}

#[test]
fn extensions_are_replaced_case_insensitively() {
    assert_eq!(with_extension("A (USA).unh", "nes"), "A (USA).nes");
    assert_eq!(with_extension("A (USA).NES", "nes"), "A (USA).NES");
    assert_eq!(with_extension("A", "nes"), "A.nes");
    assert_eq!(with_extension("A (Rev 1.1)", "nes"), "A (Rev 1.1).nes");
}

#[test]
fn smd_files_are_copied_unchanged_as_smd() {
    let dir = temp_dir("smd");
    let input = dir.join("in");
    fs::create_dir_all(&input).unwrap();
    let plain = rom(16384 * 2, 50);
    let mut smd = vec![0u8; 512];
    smd[8] = 0xAA;
    smd[9] = 0xBB;
    smd[10] = 6;
    for block in plain.chunks(16384) {
        smd.extend(block.iter().skip(1).step_by(2));
        smd.extend(block.iter().step_by(2));
    }
    fs::write(input.join("space.smd"), &smd).unwrap();
    let md = Dat::parse_str(&format!(
        r#"<?xml version="1.0"?>
<datafile>
	<header>
		<name>Sega - Mega Drive - Genesis (Parent-Clone)</name>
		<homepage>No-Intro</homepage>
	</header>
	{}
	{}
</datafile>"#,
        game(
            "1",
            None,
            "Space Game (USA)",
            "",
            &[rom_xml("Space Game (USA).md", &plain)],
        ),
        game(
            "2",
            Some("1"),
            "Space Game (Europe)",
            "",
            &[rom_xml("Space Game (Europe).md", &rom(16384, 51))],
        ),
    ))
    .unwrap();
    let (_, p) = plan(&[md], &input, &Filter::default());
    let dest = PathBuf::from("roms/megadrive").join("Space Game (USA).smd");
    assert_eq!(
        p.copies.iter().map(|c| c.dest.clone()).collect::<Vec<_>>(),
        std::slice::from_ref(&dest)
    );
    let out = dir.join("out");
    write(&p, &input, &out, &Existing::default(), |_| {}).unwrap();
    assert_eq!(fs::read(out.join(dest)).unwrap(), smd);
}

/// A P/C DAT for `system`, as its No-Intro header names it, with one game
/// and a parent/clone pair nothing matches.
fn cartridge_dat(system: &str, name: &str, rom_name: &str, data: &[u8]) -> Dat {
    Dat::parse_str(&format!(
        r#"<?xml version="1.0"?>
<datafile>
	<header>
		<name>{system} (Parent-Clone)</name>
		<homepage>No-Intro</homepage>
	</header>
	{}
	{}
	{}
</datafile>"#,
        game("1", None, name, "", &[rom_xml(rom_name, data)]),
        game("2", None, "Filler (USA)", "", &[rom_xml("f", &rom(3, 255))]),
        game(
            "3",
            Some("2"),
            "Filler (Europe)",
            "",
            &[rom_xml("f", &rom(3, 255))]
        ),
    ))
    .unwrap()
}

#[test]
fn every_cartridge_system_gets_its_own_folder() {
    let dir = temp_dir("cartridges");
    let input = dir.join("in");
    fs::create_dir_all(&input).unwrap();
    let mut dats = Vec::new();
    let mut expected = Vec::new();
    // Nintendo 64 copies are named by their byte order, see its own test.
    let systems = crate::dat::System::ALL
        .into_iter()
        .filter(|s| !s.is_disc() && *s != crate::dat::System::Nintendo64);
    for (i, system) in systems.enumerate() {
        let data = rom(8192, 70 + i as u8);
        let rom_name = "Hop Game (Japan).bin";
        fs::write(input.join(format!("hop {i}.bin")), &data).unwrap();
        let d = cartridge_dat(system.dat_name(), "Hop Game (Japan)", rom_name, &data);
        assert_eq!(d.system, system);
        dats.push(d);
        expected.push(format!("roms/{}/{rom_name}", system.info().folder));
    }
    assert!(dats.len() > 40);
    let (_, p) = plan(&dats, &input, &Filter::default());
    let out = dir.join("out");
    write(&p, &input, &out, &Existing::default(), |_| {}).unwrap();
    expected.sort();
    assert_eq!(files_in(&out), expected);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_folders_are_batoceras() {
    use crate::dat::System;
    for (system, folder) in [
        (System::MasterSystem, "mastersystem"),
        (System::NeoGeoPocketColor, "ngpc"),
        (System::AdventureVision, "advision"),
        (System::CreatiVision, "crvision"),
        (System::SuperAcan, "supracan"),
        (System::GameMaster, "gmaster"),
        (System::PlayStation, "psx"),
        (System::MegaCd, "megacd"),
        (System::PcEngineCd, "pcenginecd"),
        (System::PlayStation2, "ps2"),
        (System::GameCube, "gamecube"),
    ] {
        assert_eq!(folder_of(system), folder);
    }
}

#[test]
fn every_disc_system_places_its_discs_the_same_way() {
    let dir = temp_dir("disc-systems");
    let input = dir.join("in");
    fs::create_dir_all(&input).unwrap();
    let mut dats = Vec::new();
    let mut expected = Vec::new();
    let systems = crate::dat::System::ALL.into_iter().filter(|s| s.is_disc());
    for (i, system) in systems.enumerate() {
        let seed = 10 + 2 * i as u8;
        let folder = system.info().folder;
        let header = system.dat_name().replace('&', "&amp;");
        let d = if system.has_game_folders() {
            // A CD: a cue sheet and a track per disc, in a game folder,
            // with a playlist.
            let one = disc("Duo (USA) (Disc 1)", seed);
            let two = disc("Duo (USA) (Disc 2)", seed + 1);
            for (n, (_, files)) in [&one, &two].into_iter().enumerate() {
                for (name, data) in files {
                    let ext = name.rsplit_once('.').unwrap().1;
                    fs::write(input.join(format!("{folder} {n}.{ext}")), data).unwrap();
                }
            }
            for n in [1, 2] {
                for ext in ["bin", "cue"] {
                    expected.push(format!(
                        "roms/{folder}/Duo (USA)/Duo (USA) (Disc {n}).{ext}"
                    ));
                }
            }
            expected.push(format!("roms/{folder}/Duo (USA)/Duo (USA).m3u"));
            redump_dat_for(&header, &[one, two])
        } else {
            // A DVD: one `.iso` per disc, straight in the system folder.
            let one = umd("Duo (USA) (Disc 1)", seed);
            let two = umd("Duo (USA) (Disc 2)", seed + 1);
            for (n, (_, files)) in [&one, &two].into_iter().enumerate() {
                fs::write(input.join(format!("{folder} {n}.iso")), &files[0].1).unwrap();
            }
            for n in [1, 2] {
                expected.push(format!("roms/{folder}/Duo (USA) (Disc {n}).iso"));
            }
            redump_dat_for(&header, &[one, two])
        };
        assert_eq!(d.system, system);
        assert_eq!(d.groups.len(), 1, "{system}");
        dats.push(d);
    }
    assert!(dats.len() > 10);
    let (_, p) = plan(&dats, &input, &Filter::default());
    let out = dir.join("out");
    let written = write(&p, &input, &out, &Existing::default(), |_| {}).unwrap();
    assert!(written.failed.is_empty(), "{:?}", written.failed);
    expected.sort();
    assert_eq!(files_in(&out), expected);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_pc_engine_file_with_a_copier_header_is_copied_unchanged() {
    let dir = temp_dir("pce-header");
    let input = dir.join("in");
    fs::create_dir_all(&input).unwrap();
    let plain = rom(8192, 90);
    let mut headered = vec![0u8; 512];
    headered.extend(&plain);
    fs::write(input.join("hop.pce"), &headered).unwrap();
    let pce = cartridge_dat(
        "NEC - PC Engine - TurboGrafx-16",
        "Hop Game (Japan)",
        "Hop Game (Japan).pce",
        &plain,
    );
    let (_, p) = plan(&[pce], &input, &Filter::default());
    let out = dir.join("out");
    write(&p, &input, &out, &Existing::default(), |_| {}).unwrap();
    assert_eq!(
        fs::read(out.join("roms/pcengine/Hop Game (Japan).pce")).unwrap(),
        headered
    );
}

/// A synthetic Nintendo 64 ROM in big-endian (`.z64`) order.
fn n64_rom(seed: u8) -> Vec<u8> {
    let mut r = rom(4096, seed);
    r[..4].copy_from_slice(&[0x80, 0x37, 0x12, 0x40]);
    r
}

#[test]
fn nintendo_64_files_in_any_byte_order_are_copied_unchanged() {
    let swap = |r: &[u8]| -> Vec<u8> { r.chunks(2).flat_map(|p| [p[1], p[0]]).collect() };
    let (a, b, c) = (n64_rom(80), n64_rom(81), n64_rom(82));
    let swapped = swap(&b);
    let little: Vec<u8> = c.chunks(4).flat_map(|w| [w[3], w[2], w[1], w[0]]).collect();
    // Both of No-Intro's DATs: checksums of big-endian data (named
    // `.z64`) or of byte-swapped data (named `.v64`).
    for (form, ext, as_listed) in [
        (
            "BigEndian",
            "z64",
            &(|r: &[u8]| r.to_vec()) as &dyn Fn(&[u8]) -> Vec<u8>,
        ),
        ("ByteSwapped", "v64", &swap),
    ] {
        let dir = temp_dir(&format!("n64-{form}"));
        let input = dir.join("in");
        fs::create_dir_all(&input).unwrap();
        fs::write(input.join("a.z64"), &a).unwrap();
        fs::write(input.join("b.v64"), &swapped).unwrap();
        write_zip(&input.join("c.zip"), &[("c.n64", &little)]);
        let entry = |id: &str, clone_of, name: &str, data: &[u8]| {
            game(
                id,
                clone_of,
                name,
                "",
                &[rom_xml(&format!("{name}.{ext}"), &as_listed(data))],
            )
        };
        let n64 = Dat::parse_str(&format!(
            r#"<?xml version="1.0"?>
<datafile>
	<header>
		<name>Nintendo - Nintendo 64 ({form}) (Parent-Clone)</name>
		<homepage>No-Intro</homepage>
	</header>
	{}
	{}
	{}
	{}
</datafile>"#,
            entry("1", None, "Alpha (USA)", &a),
            entry("2", None, "Beta (USA)", &b),
            entry("3", None, "Gamma (USA)", &c),
            entry("4", Some("1"), "Alpha (Japan)", &n64_rom(83)),
        ))
        .unwrap();
        let (_, p) = plan(&[n64], &input, &Filter::default());
        let dests: Vec<_> = p.copies.iter().map(|c| c.dest.clone()).collect();
        let n = PathBuf::from("roms/n64");
        // The extension follows each file's own byte order, whatever the
        // DAT's names say.
        assert_eq!(
            dests,
            [
                n.join("Alpha (USA).z64"),
                n.join("Beta (USA).v64"),
                n.join("Gamma (USA).n64"),
            ],
            "{form}"
        );
        let out = dir.join("out");
        write(&p, &input, &out, &Existing::default(), |_| {}).unwrap();
        assert_eq!(fs::read(out.join(&dests[0])).unwrap(), a);
        assert_eq!(fs::read(out.join(&dests[1])).unwrap(), swapped);
        assert_eq!(fs::read(out.join(&dests[2])).unwrap(), little);
    }
}

#[test]
fn each_nintendo_ds_dat_recognizes_files_in_its_own_form() {
    // A synthetic Nintendo DS ROM in both forms: the same bytes, except
    // for the secure area (0x4000..0x4800), which only the encrypted form
    // has encrypted. Made-up bytes stand in for both.
    let decrypted = rom(0x8000, 90);
    let mut encrypted = decrypted.clone();
    for b in &mut encrypted[0x4000..0x4800] {
        *b ^= 0x5A;
    }
    for (form, listed, other) in [
        ("Decrypted", &decrypted, &encrypted),
        ("Encrypted", &encrypted, &decrypted),
    ] {
        let dir = temp_dir(&format!("nds-{form}"));
        let input = dir.join("in");
        fs::create_dir_all(&input).unwrap();
        fs::write(input.join("listed.nds"), listed).unwrap();
        fs::write(input.join("other.nds"), other).unwrap();
        let nds = Dat::parse_str(&format!(
            r#"<?xml version="1.0"?>
<datafile>
	<header>
		<name>Nintendo - Nintendo DS ({form}) (Parent-Clone)</name>
		<homepage>No-Intro</homepage>
	</header>
	{}
	{}
</datafile>"#,
            game(
                "1",
                None,
                "Space Game (Europe)",
                "",
                &[rom_xml("Space Game (Europe).nds", listed)]
            ),
            game(
                "2",
                Some("1"),
                "Space Game (Japan)",
                "",
                &[rom_xml("Space Game (Japan).nds", &rom(0x8000, 91))]
            ),
        ))
        .unwrap();
        let d = [nds];
        let (scan, p) = plan(&d, &input, &Filter::default());
        // The file in the other form cannot be proven: turning one form
        // into the other takes a key momrom does not have.
        let matched = matching::match_files(&d, &Index::new(&d), &scan);
        assert_eq!(matched.unknown.len(), 1, "{form}");
        assert_eq!(matched.unknown[0].source.file_name(), "other.nds");
        let dest = PathBuf::from("roms/nds").join("Space Game (Europe).nds");
        assert_eq!(
            p.copies.iter().map(|c| c.dest.clone()).collect::<Vec<_>>(),
            std::slice::from_ref(&dest),
            "{form}"
        );
        let out = dir.join("out");
        write(&p, &input, &out, &Existing::default(), |_| {}).unwrap();
        assert_eq!(&fs::read(out.join(dest)).unwrap(), listed);
    }
}

#[test]
fn both_ds_dats_together_recognize_both_forms_and_copy_one() {
    // Made-up ROMs; the "encrypted" form only differs in the secure area.
    let enc = |r: &[u8]| {
        let mut e = r.to_vec();
        for b in &mut e[0x4000..0x4800] {
            *b ^= 0x5A;
        }
        e
    };
    let (alpha, beta, gamma) = (rom(0x8000, 60), rom(0x8000, 61), rom(0x8000, 62));
    let (alpha_e, beta_e) = (enc(&alpha), enc(&beta));
    let dir = temp_dir("nds-both");
    let dats = dir.join("dats");
    let input = dir.join("in");
    fs::create_dir_all(&dats).unwrap();
    fs::create_dir_all(&input).unwrap();
    for (form, a, b) in [
        ("Decrypted", &alpha, &beta),
        ("Encrypted", &alpha_e, &beta_e),
    ] {
        let entry = |id: &str, clone_of, name: &str, data: &[u8]| {
            game(
                id,
                clone_of,
                name,
                "",
                &[rom_xml(&format!("{name}.nds"), data)],
            )
        };
        fs::write(
            dats.join(format!("{form}.dat")),
            format!(
                r#"<?xml version="1.0"?>
<datafile>
	<header>
		<name>Nintendo - Nintendo DS ({form}) (Parent-Clone)</name>
		<homepage>No-Intro</homepage>
	</header>
	{}
	{}
	{}
	{}
</datafile>"#,
                entry("1", None, "Alpha (Europe)", a),
                entry("2", None, "Beta (Europe)", b),
                // No secure area: the same in both DATs.
                entry("3", None, "Gamma (Europe)", &gamma),
                entry("4", Some("3"), "Gamma (Japan)", &rom(0x8000, 63)),
            ),
        )
        .unwrap();
    }
    // Alpha only encrypted, Beta in both forms, Gamma once.
    fs::write(input.join("alpha.nds"), &alpha_e).unwrap();
    fs::write(input.join("beta.nds"), &beta).unwrap();
    fs::write(input.join("beta-encrypted.nds"), &beta_e).unwrap();
    fs::write(input.join("gamma.nds"), &gamma).unwrap();

    let d = crate::dat::load(&dats).unwrap().dats;
    assert_eq!(d.len(), 1);
    assert_eq!(d[0].form, crate::dat::DatForm::DecryptedAndEncrypted);
    assert_eq!(d[0].games.len(), 4);
    assert_eq!(d[0].groups.len(), 3);
    let roms: Vec<usize> = d[0].games.iter().map(|g| g.roms.len()).collect();
    assert_eq!(roms, [2, 2, 1, 1]);

    let index = Index::new(&d);
    let scan = crate::scan::scan(&input, |_| {}).unwrap();
    let matched = matching::match_files(&d, &index, &scan);
    assert!(matched.unknown.is_empty());
    let p = plan_clean(&d, &scan, &matched, &Filter::default());
    let n = PathBuf::from("roms/nds");
    let mut dests: Vec<_> = p.copies.iter().map(|c| c.dest.clone()).collect();
    dests.sort();
    assert_eq!(
        dests,
        [
            n.join("Alpha (Europe).nds"),
            n.join("Beta (Europe).nds"),
            n.join("Gamma (Europe).nds"),
        ]
    );
    let out = dir.join("out");
    let written = write(&p, &input, &out, &Existing::default(), |_| {}).unwrap();
    // Copies are unchanged: Alpha encrypted, Beta decrypted.
    assert_eq!(
        fs::read(out.join(n.join("Alpha (Europe).nds"))).unwrap(),
        alpha_e
    );
    assert_eq!(
        fs::read(out.join(n.join("Beta (Europe).nds"))).unwrap(),
        beta
    );
    let all = outcomes(&d, &scan, &matched, &p, Some(&written));
    write_reports(&out, &input, &d, &scan, &matched, &all, None, &p, &written).unwrap();
    let files = fs::read_to_string(out.join(FILES_REPORT)).unwrap();
    let line = files
        .lines()
        .find(|l| l.starts_with("beta-encrypted.nds,"))
        .unwrap();
    assert!(line.contains(",skipped,other form copied,"), "{line}");
}

#[test]
fn the_headered_nes_dat_recognizes_files_with_a_header() {
    let dir = temp_dir("nes-headered");
    let input = dir.join("in");
    fs::create_dir_all(&input).unwrap();
    let with_header = |plain: &[u8]| {
        let mut h = b"NES\x1a".to_vec();
        h.extend_from_slice(&[1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        h.extend_from_slice(plain);
        h
    };
    let (a, b) = (rom(8192, 50), rom(8192, 51));
    fs::write(input.join("a.nes"), with_header(&a)).unwrap();
    // No header: the headered DAT's checksums include one, so this file
    // cannot match it.
    fs::write(input.join("b.nes"), &b).unwrap();
    let nes = Dat::parse_str(&format!(
        r#"<?xml version="1.0"?>
<datafile>
	<header>
		<name>Nintendo - Nintendo Entertainment System (Headered) (Parent-Clone)</name>
		<homepage>No-Intro</homepage>
	</header>
	{}
	{}
</datafile>"#,
        game(
            "1",
            None,
            "Alpha (USA)",
            "",
            &[rom_xml("Alpha (USA).nes", &with_header(&a))]
        ),
        game(
            "2",
            Some("1"),
            "Alpha (Europe)",
            "",
            &[rom_xml("Alpha (Europe).nes", &with_header(&b))]
        ),
    ))
    .unwrap();
    let d = [nes];
    let (scan, p) = plan(&d, &input, &Filter::default());
    let dests: Vec<_> = p.copies.iter().map(|c| c.dest.clone()).collect();
    assert_eq!(dests, [PathBuf::from("roms/nes/Alpha (USA).nes")]);
    let matched = matching::match_files(&d, &Index::new(&d), &scan);
    assert_eq!(matched.unknown.len(), 1);
    assert_eq!(matched.unknown[0].source.file_name(), "b.nes");
    let out = dir.join("out");
    write(&p, &input, &out, &Existing::default(), |_| {}).unwrap();
    assert_eq!(fs::read(out.join(&dests[0])).unwrap(), with_header(&a));
}

#[test]
fn one_game_one_rom_copies_the_chosen_version_and_no_bios_an_emulator_would_not_find() {
    use crate::TrafficLight;
    use crate::select::{self, DEFAULT_PRIORITY, Ranking};

    let dir = temp_dir("1g1r");
    let input = dir.join("in");
    fs::create_dir_all(&input).unwrap();
    let rev0 = rom(4096, 60);
    let rev1 = rom(4096, 61);
    let bios = rom(2048, 62);
    // Ranks the same as Rev 1: (USA, Europe) counts as USA.
    let tie = rom(4096, 63);
    fs::write(input.join("game.sfc"), &rev0).unwrap();
    fs::write(input.join("game tie.sfc"), &tie).unwrap();
    // A second variant of the chosen version: only the first is copied.
    let chip = rom(4096, 64);
    fs::write(input.join("game chip.sfc"), &chip).unwrap();
    fs::write(input.join("game rev1.sfc"), &rev1).unwrap();
    fs::write(input.join("bios.bin"), &bios).unwrap();
    let d = [dat(&[
        game(
            "1",
            None,
            "Game (USA)",
            "",
            &[rom_xml("Game (USA).sfc", &rev0)],
        ),
        game(
            "2",
            Some("1"),
            "Game (USA) (Rev 1)",
            "",
            &[
                rom_xml("Game (USA) (Rev 1).sfc", &rev1),
                rom_xml("Game (USA) (Rev 1) (Chip).sfc", &chip),
            ],
        ),
        game(
            "4",
            Some("1"),
            "Game (USA, Europe) (Rev 1)",
            "",
            &[rom_xml("Game (USA, Europe) (Rev 1).sfc", &tie)],
        ),
        game(
            "3",
            None,
            "[BIOS] Boot (USA)",
            r#" isbios="yes""#,
            &[rom_xml("[BIOS] Boot (USA).bin", &bios)],
        ),
    ])];
    let index = Index::new(&d);
    let scan = crate::scan::scan(&input, |_| {}).unwrap();
    let matched = matching::match_files(&d, &index, &scan);
    let filter = Filter {
        regions: Some(vec!["USA".to_string()]),
        include: Vec::new(),
        languages: None,
    };
    let ranking = Ranking {
        order: DEFAULT_PRIORITY.to_vec(),
        regions: vec!["USA".to_string()],
        languages: Vec::new(),
    };
    let choices = select::select(&d, &matched, &filter, &ranking);
    // The game and the filler group (nothing found, USA: red).
    let lights: Vec<_> = choices.iter().map(|c| c.light).collect();
    assert_eq!(lights, [TrafficLight::Green, TrafficLight::Red]);

    let p = plan_1g1r(&d, &scan, &matched, &choices);
    let dests: Vec<_> = p.copies.iter().map(|c| c.dest.clone()).collect();
    // No rule names the BIOS, so no emulator would find it on a device.
    assert_eq!(dests, [PathBuf::from(SNES).join("Game (USA) (Rev 1).sfc")]);
    assert_eq!(
        p.not_chosen,
        [
            NotChosen {
                dat: 0,
                game: GameId(0),
                chosen: GameId(1)
            },
            NotChosen {
                dat: 0,
                game: GameId(2),
                chosen: GameId(1)
            }
        ]
    );

    let out = dir.join("out");
    let written = write(&p, &input, &out, &Existing::default(), |_| {}).unwrap();
    let all = outcomes(&d, &scan, &matched, &p, Some(&written));
    assert_eq!(all[0].status, Status::NotChosen(GameId(1)));
    assert_eq!(Totals::of(&all).not_chosen, 2);
    write_reports(
        &out,
        &input,
        &d,
        &scan,
        &matched,
        &all,
        Some(&choices),
        &p,
        &written,
    )
    .unwrap();

    let games = fs::read_to_string(out.join(GAMES_REPORT)).unwrap();
    let lines: Vec<_> = games.lines().collect();
    assert_eq!(
        lines[1],
        format!(
            "snes,Game (USA) (Rev 1),Game (USA),best match,{},game rev1.sfc",
            csv_path(&["roms", "snes", "Game (USA) (Rev 1).sfc"])
        )
    );
    assert_eq!(lines[2], "snes,Filler (USA),Filler (USA),not found,,");
    assert_eq!(lines.len(), 3);
    let files = fs::read_to_string(out.join(FILES_REPORT)).unwrap();
    assert!(
        files.contains("game.sfc,4096,")
            && files.contains(",skipped,older revision,snes,Game (USA),")
            && files.contains("game chip.sfc,4096,")
            && files.contains(",skipped,first ROM in DAT preferred,snes,Game (USA) (Rev 1),")
            && files.contains(
                ",skipped,same rank (DAT order decided),snes,\"Game (USA, Europe) (Rev 1)\","
            )
            && files.contains(",skipped,no standard name,snes,[BIOS] Boot (USA),\n"),
        "{files}"
    );
}

#[test]
fn a_file_used_for_several_games_gets_a_row_for_each() {
    let dir = temp_dir("several");
    let input = dir.join("in");
    fs::create_dir_all(&input).unwrap();
    let data = rom(4096, 70);
    fs::write(input.join("same.sfc"), &data).unwrap();
    let d = [dat(&[
        game(
            "1",
            None,
            "One (USA)",
            "",
            &[rom_xml("One (USA).sfc", &data)],
        ),
        game(
            "2",
            None,
            "Two (USA)",
            "",
            &[rom_xml("Two (USA).sfc", &data)],
        ),
    ])];
    let index = Index::new(&d);
    let scan = crate::scan::scan(&input, |_| {}).unwrap();
    let matched = matching::match_files(&d, &index, &scan);
    let p = plan_clean(&d, &scan, &matched, &Filter::default());
    let out = dir.join("out");
    let written = write(&p, &input, &out, &Existing::default(), |_| {}).unwrap();
    let all = outcomes(&d, &scan, &matched, &p, Some(&written));
    write_reports(&out, &input, &d, &scan, &matched, &all, None, &p, &written).unwrap();
    let files = fs::read_to_string(out.join(FILES_REPORT)).unwrap();
    let rows: Vec<_> = files
        .lines()
        .filter(|l| l.starts_with("same.sfc,"))
        .collect();
    assert_eq!(rows.len(), 2, "{files}");
    assert!(
        rows[0].contains(",taken,verified,snes,One (USA),"),
        "{files}"
    );
    assert!(
        rows[1].contains(",taken,verified,snes,Two (USA),"),
        "{files}"
    );
}

// --- leftovers/ ------------------------------------------------------------------

/// An input with a copied ROM, a duplicate, a beta, a loose unknown file,
/// an archive with a ROM and an unknown file, and a damaged archive.
fn leftovers_input(name: &str) -> (PathBuf, PathBuf, Vec<Dat>) {
    let dir = temp_dir(name);
    let input = dir.join("in");
    fs::create_dir_all(input.join("sub")).unwrap();
    let usa = rom(4096, 60);
    let europe = rom(4096, 61);
    let beta = rom(4096, 62);
    fs::write(input.join("usa.sfc"), &usa).unwrap();
    fs::write(input.join("copy of usa.sfc"), &usa).unwrap();
    fs::write(input.join("beta.sfc"), &beta).unwrap();
    fs::write(input.join("notes.txt"), b"hello").unwrap();
    write_zip(
        &input.join("sub").join("mix.zip"),
        &[
            ("Game (Europe).sfc", &europe),
            ("docs/readme.txt", b"read me"),
        ],
    );
    fs::write(input.join("broken.zip"), b"not a zip").unwrap();
    let d = vec![dat(&[
        game(
            "1",
            None,
            "Game (USA)",
            "",
            &[rom_xml("Game (USA).sfc", &usa)],
        ),
        game(
            "2",
            Some("1"),
            "Game (Europe)",
            "",
            &[rom_xml("Game (Europe).sfc", &europe)],
        ),
        game(
            "3",
            Some("1"),
            "Game (USA) (Beta)",
            "",
            &[rom_xml("Game (USA) (Beta).sfc", &beta)],
        ),
    ])];
    (dir, input, d)
}

fn plan_with_leftovers(dats: &[Dat], input: &Path) -> (ScanReport, MatchReport, Plan) {
    let index = Index::new(dats);
    let scan = crate::scan::scan(input, |_| {}).unwrap();
    let matched = matching::match_files(dats, &index, &scan);
    let mut plan = plan_clean(dats, &scan, &matched, &Filter::default());
    plan_leftovers(&mut plan, input, &scan, &matched);
    (scan, matched, plan)
}

#[test]
fn clean_copies_everything_not_in_the_collection_to_leftovers() {
    let (dir, input, d) = leftovers_input("leftovers-clean");
    let (scan, matched, p) = plan_with_leftovers(&d, &input);
    assert!(p.leftovers_skipped.is_empty(), "{:?}", p.leftovers_skipped);
    let out = dir.join("out");
    let written = write(&p, &input, &out, &Existing::default(), |_| {}).unwrap();
    assert!(
        written.leftovers_failed.is_empty(),
        "{:?}",
        written.leftovers_failed
    );
    assert_eq!(written.leftovers_copied, 4);

    // The duplicate and the copied ROMs stay out: their content is in the
    // output. The archive is unpacked, and only its unknown entry is copied.
    // The damaged archive is copied whole.
    assert_eq!(
        files_in(&out),
        [
            "leftovers/beta.sfc",
            "leftovers/broken.zip",
            "leftovers/notes.txt",
            "leftovers/sub/mix/docs/readme.txt",
            "momrom-files.csv",
            "momrom-games.csv",
            "roms/snes/Game (Europe).sfc",
            "roms/snes/Game (USA).sfc",
        ]
        .into_iter()
        .filter(|f| !f.starts_with("momrom-"))
        .collect::<Vec<_>>()
    );
    assert_eq!(
        fs::read(out.join("leftovers/sub/mix/docs/readme.txt")).unwrap(),
        b"read me"
    );
    assert_eq!(
        fs::read(out.join("leftovers/broken.zip")).unwrap(),
        b"not a zip"
    );
    // The input is untouched.
    assert_eq!(fs::read(input.join("notes.txt")).unwrap(), b"hello");

    // The files report says where each one went.
    let all = outcomes(&d, &scan, &matched, &p, Some(&written));
    write_reports(&out, &input, &d, &scan, &matched, &all, None, &p, &written).unwrap();
    let files = fs::read_to_string(out.join(FILES_REPORT)).unwrap();
    let row = |start: &str| {
        files
            .lines()
            .find(|l| l.starts_with(start))
            .unwrap_or_else(|| panic!("no row for {start}: {files}"))
            .to_string()
    };
    assert!(
        row("beta.sfc,").ends_with(&format!(
            ",skipped,beta,snes,Game (USA) (Beta),{}",
            csv_path(&["leftovers", "beta.sfc"])
        )),
        "{files}"
    );
    assert!(
        row("notes.txt,").ends_with(&csv_path(&["leftovers", "notes.txt"])),
        "{files}"
    );
    assert!(
        row("broken.zip,").ends_with(&csv_path(&["leftovers", "broken.zip"])),
        "{files}"
    );
    assert!(
        row("copy of usa.sfc,").contains(",skipped,duplicate,"),
        "{files}"
    );
    assert!(row("copy of usa.sfc,").ends_with(','), "{files}");
}

#[test]
fn archive_folders_fall_back_to_the_full_name_and_unsafe_entries_are_skipped() {
    let dir = temp_dir("leftovers-names");
    let input = dir.join("in");
    fs::create_dir_all(input.join("taken")).unwrap();
    write_zip(&input.join("pack.zip"), &[("a.txt", b"zip")]);
    write_7z(&input.join("pack.7z"), &[("a.txt", b"7z")]);
    write_zip(
        &input.join("taken.zip"),
        &[("b.txt", b"b"), ("../evil.txt", b"x")],
    );
    let d = [dat(&[])];
    let (_, _, p) = plan_with_leftovers(&d, &input);
    let dests: Vec<_> = p.leftovers.iter().map(|c| c.dest.clone()).collect();
    assert_eq!(
        dests,
        [
            PathBuf::from("leftovers/pack.7z/a.txt"),
            PathBuf::from("leftovers/pack.zip/a.txt"),
            PathBuf::from("leftovers/taken.zip/b.txt"),
        ]
    );
    assert_eq!(p.leftovers_skipped.len(), 1);
    assert_eq!(p.leftovers_skipped[0].reason, SkipReason::UnsafeName);

    let out = dir.join("out");
    let written = write(&p, &input, &out, &Existing::default(), |_| {}).unwrap();
    assert!(
        written.leftovers_failed.is_empty(),
        "{:?}",
        written.leftovers_failed
    );
    assert_eq!(
        fs::read(out.join("leftovers/pack.7z/a.txt")).unwrap(),
        b"7z"
    );
    assert_eq!(
        fs::read(out.join("leftovers/pack.zip/a.txt")).unwrap(),
        b"zip"
    );
    assert!(!dir.join("evil.txt").exists());
    fs::remove_dir_all(dir).unwrap();
}

// ----- Disc-based systems (Redump DATs) -----

/// A cue sheet for one track file, in the layout momrom can write.
fn cue_for(track: &str) -> Vec<u8> {
    crate::dat::cue::sample(&[track]).into_bytes()
}

/// A game in a Redump DAT: its name, and its files with their content.
type RedumpGame = (String, Vec<(String, Vec<u8>)>);

/// A PlayStation Redump DAT.
fn redump_dat(games: &[RedumpGame]) -> Dat {
    redump_dat_for("Sony - PlayStation", games)
}

/// A Redump DAT for the system named `system` in its header.
fn redump_dat_for(system: &str, games: &[RedumpGame]) -> Dat {
    let body: Vec<String> = games
        .iter()
        .map(|(name, roms)| {
            let roms: Vec<String> = roms.iter().map(|(n, d)| rom_xml(n, d)).collect();
            format!(
                r#"<game name="{name}"><category>Games</category><description>{name}</description>{}</game>"#,
                roms.join("")
            )
        })
        .collect();
    Dat::parse_str(&format!(
        r#"<?xml version="1.0"?><datafile><header><name>{system}</name><homepage>redump.org</homepage><url>http://redump.org/</url></header>{}</datafile>"#,
        body.join("")
    ))
    .unwrap()
}

/// One disc with a single track: its cue sheet and its `.bin`.
fn disc(name: &str, seed: u8) -> RedumpGame {
    let bin = format!("{name}.bin");
    (
        name.to_string(),
        vec![
            (format!("{name}.cue"), cue_for(&bin)),
            (bin, rom(2352 * 2, seed)),
        ],
    )
}

fn redump_two_disc_game() -> Dat {
    redump_dat(&[
        disc("Quest (Europe) (Disc 1)", 1),
        disc("Quest (Europe) (Disc 2)", 2),
        disc("Quest (USA) (Disc 1)", 3),
        disc("Quest (USA) (Disc 2)", 4),
    ])
}

#[test]
fn discs_go_in_a_game_folder_with_their_cue_sheets_and_a_playlist() {
    let d = [redump_two_disc_game()];
    let dir = temp_dir("discs");
    let input = dir.join("in");
    fs::create_dir_all(&input).unwrap();
    // Renamed tracks, no cue sheets, and a LibCrypt file for disc 1.
    fs::write(input.join("quest 1.bin"), rom(2352 * 2, 1)).unwrap();
    fs::write(input.join("quest 2.bin"), rom(2352 * 2, 2)).unwrap();
    fs::write(input.join("quest 1.SBI"), b"sbi data").unwrap();

    let (scan, p) = plan(&d, &input, &Filter::default());
    assert_eq!(p.copies.len(), 2);
    assert!(p.excluded.is_empty());
    let out = dir.join("out");
    let written = write(&p, &input, &out, &Existing::default(), |_| {}).unwrap();
    assert!(written.failed.is_empty() && written.generated_failed.is_empty());
    assert_eq!(written.generated, 3);
    assert_eq!(written.followers_copied, 1);

    let folder = "roms/psx/Quest (Europe)";
    assert_eq!(
        files_in(&out),
        [
            format!("{folder}/Quest (Europe) (Disc 1).bin"),
            format!("{folder}/Quest (Europe) (Disc 1).cue"),
            format!("{folder}/Quest (Europe) (Disc 1).sbi"),
            format!("{folder}/Quest (Europe) (Disc 2).bin"),
            format!("{folder}/Quest (Europe) (Disc 2).cue"),
            format!("{folder}/Quest (Europe).m3u"),
        ]
    );
    // The cue sheets are exactly what the DAT lists.
    assert_eq!(
        fs::read(out.join(folder).join("Quest (Europe) (Disc 1).cue")).unwrap(),
        cue_for("Quest (Europe) (Disc 1).bin")
    );
    assert_eq!(
        fs::read_to_string(out.join(format!("{folder}/Quest (Europe).m3u"))).unwrap(),
        "Quest (Europe) (Disc 1).cue\nQuest (Europe) (Disc 2).cue\n"
    );
    assert_eq!(
        fs::read(out.join(folder).join("Quest (Europe) (Disc 1).sbi")).unwrap(),
        b"sbi data"
    );

    let matched = matching::match_files(&d, &Index::new(&d), &scan);
    let all = outcomes(&d, &scan, &matched, &p, Some(&written));
    write_reports(&out, &input, &d, &scan, &matched, &all, None, &p, &written).unwrap();
    let files = fs::read_to_string(out.join(FILES_REPORT)).unwrap();
    assert!(
        files.contains(&format!(
            ",taken,follows disc,,,{}",
            csv_path(&[
                "roms",
                "psx",
                "Quest (Europe)",
                "Quest (Europe) (Disc 1).sbi"
            ])
        )),
        "{files}"
    );
    let games = fs::read_to_string(out.join(GAMES_REPORT)).unwrap();
    assert!(
        games.contains(&format!(
            "psx,Quest (Europe),Quest,taken,{},\n",
            csv_path(&["roms", "psx", "Quest (Europe)", "Quest (Europe).m3u"])
        )),
        "{games}"
    );
}

#[test]
fn the_incomplete_report_says_why_each_part_is_missing() {
    // Disc 1's cue sheet holds a line momrom does not write, so only
    // Redump's own copy can match it.
    let odd_cue = b"CATALOG 0000000000000\r\nFILE \"Quest (USA) (Disc 1).bin\" BINARY\r\n".to_vec();
    let mut disc1 = disc("Quest (USA) (Disc 1)", 3);
    disc1.1[0].1 = odd_cue;
    let d = [redump_dat(&[disc1, disc("Quest (USA) (Disc 2)", 4)])];
    let dir = temp_dir("incomplete-why");
    let input = dir.join("in");
    fs::create_dir_all(&input).unwrap();
    fs::write(input.join("usa 1.bin"), rom(2352 * 2, 3)).unwrap();
    // Disc 2's track under its own name, but another dump.
    fs::write(input.join("Quest (USA) (Disc 2).bin"), rom(2352 * 2, 9)).unwrap();

    let (scan, p) = plan(&d, &input, &Filter::default());
    let out = dir.join("out");
    let matched = matching::match_files(&d, &Index::new(&d), &scan);
    let written = write(&p, &input, &out, &Existing::default(), |_| {}).unwrap();
    let all = outcomes(&d, &scan, &matched, &p, Some(&written));
    write_reports(&out, &input, &d, &scan, &matched, &all, None, &p, &written).unwrap();
    let report = fs::read_to_string(out.join(INCOMPLETE_REPORT)).unwrap();
    let reasons: Vec<(&str, &str)> = report
        .lines()
        .skip(1)
        .map(|l| {
            let cells: Vec<&str> = l.split(',').collect();
            (cells[2], cells[5])
        })
        .collect();
    assert_eq!(
        reasons,
        [
            ("Quest (USA) (Disc 1).cue", "cue sheet not written"),
            ("Quest (USA) (Disc 2).cue", "not found"),
            ("Quest (USA) (Disc 2).bin", "differs"),
        ],
        "{report}"
    );
}

#[test]
fn a_disc_with_a_part_missing_is_left_out_unless_included() {
    let d = [redump_two_disc_game()];
    let dir = temp_dir("incomplete");
    let input = dir.join("in");
    fs::create_dir_all(&input).unwrap();
    // Only disc 1 of the USA version.
    fs::write(input.join("usa 1.bin"), rom(2352 * 2, 3)).unwrap();

    let (scan, p) = plan(&d, &input, &Filter::default());
    assert!(p.copies.is_empty() && p.generated.is_empty());
    assert_eq!(
        p.excluded[0].reason,
        Exclusion::Type(ExcludableType::Incomplete)
    );
    // The incomplete report says what is missing, file by file.
    let out = dir.join("out");
    let matched = matching::match_files(&d, &Index::new(&d), &scan);
    let written = write(&p, &input, &out, &Existing::default(), |_| {}).unwrap();
    let all = outcomes(&d, &scan, &matched, &p, Some(&written));
    write_reports(&out, &input, &d, &scan, &matched, &all, None, &p, &written).unwrap();
    let disc2 = rom(2352 * 2, 4);
    assert_eq!(
        fs::read_to_string(out.join(INCOMPLETE_REPORT)).unwrap(),
        format!(
            "system,game,file,size,crc32,reason\n\
             psx,Quest (USA),Quest (USA) (Disc 2).cue,{},{:08x},not found\n\
             psx,Quest (USA),Quest (USA) (Disc 2).bin,{},{:08x},not found\n",
            cue_for("Quest (USA) (Disc 2).bin").len(),
            crc32fast::hash(&cue_for("Quest (USA) (Disc 2).bin")),
            disc2.len(),
            crc32fast::hash(&disc2),
        )
    );

    let filter = Filter {
        include: vec![ExcludableType::Incomplete],
        ..Filter::default()
    };
    let (_, p) = plan(&d, &input, &filter);
    assert_eq!(p.copies.len(), 1);
    // The cue sheet of the disc that was found, but no playlist, since a
    // disc is missing.
    assert_eq!(p.generated.len(), 1);
    assert_eq!(
        p.generated[0].dest,
        Path::new("roms/psx/Quest (USA)/Quest (USA) (Disc 1).cue")
    );
}

#[test]
fn one_game_one_rom_takes_a_complete_version_before_an_incomplete_one() {
    use crate::TrafficLight;
    use crate::select::{self, DEFAULT_PRIORITY, Ranking};

    let d = [redump_two_disc_game()];
    let dir = temp_dir("disc-1g1r");
    let input = dir.join("in");
    fs::create_dir_all(&input).unwrap();
    // Both discs of Europe, one disc of the USA version.
    for (name, seed) in [("e1.bin", 1), ("e2.bin", 2), ("u1.bin", 3)] {
        fs::write(input.join(name), rom(2352 * 2, seed)).unwrap();
    }
    let index = Index::new(&d);
    let scan = crate::scan::scan(&input, |_| {}).unwrap();
    let matched = matching::match_files(&d, &index, &scan);
    let ranking = Ranking {
        order: DEFAULT_PRIORITY.to_vec(),
        regions: vec!["USA".to_string(), "Europe".to_string()],
        languages: Vec::new(),
    };
    let filter = Filter {
        include: vec![ExcludableType::Incomplete],
        ..Filter::default()
    };
    let choices = select::select(&d, &matched, &filter, &ranking);
    assert_eq!(choices.len(), 1);
    let c = &choices[0];
    // USA ranks higher, but only Europe is complete.
    assert_eq!(d[0].game(c.chosen.unwrap()).name, "Quest (Europe)");
    assert_eq!(c.light, TrafficLight::Yellow);
    assert_eq!(c.decided_by, [Some(select::Criterion::Complete)]);

    let p = plan_1g1r(&d, &scan, &matched, &choices);
    // Both discs of the chosen version are copied, not just one file.
    assert_eq!(p.copies.len(), 2);
    assert_eq!(p.generated.len(), 3);
}

#[test]
fn an_ecm_file_is_copied_as_the_image_it_holds() {
    let mut b = crate::scan::ecm_builder();
    b.mode2([0, 2, 0], [0, 0, 8, 0], &[3u8; 2048], false);
    b.mode2([0, 2, 1], [0, 0, 0x20, 0], &[4u8; 2324], true);
    let (ecm, image) = b.finish();
    let d = [redump_dat(&[(
        "Quest (Europe)".to_string(),
        vec![
            (
                "Quest (Europe).cue".to_string(),
                cue_for("Quest (Europe).bin"),
            ),
            ("Quest (Europe).bin".to_string(), image.clone()),
        ],
    )])];
    let dir = temp_dir("ecm");
    let input = dir.join("in");
    fs::create_dir_all(&input).unwrap();
    // Its size says nothing about the image, so it is read anyway.
    fs::write(input.join("quest.bin.ecm"), &ecm).unwrap();
    fs::write(input.join("quest.bin.sbi"), b"not this one").unwrap();
    fs::write(input.join("quest.sbi"), b"sbi data").unwrap();

    let (_, p) = plan(&d, &input, &Filter::default());
    assert_eq!(p.copies.len(), 1);
    assert_eq!(p.copies[0].kind, CopyKind::EcmImage);
    let out = dir.join("out");
    let written = write(&p, &input, &out, &Existing::default(), |_| {}).unwrap();
    assert!(written.failed.is_empty(), "{:?}", written.failed);
    let folder = out.join("roms/psx/Quest (Europe)");
    assert_eq!(fs::read(folder.join("Quest (Europe).bin")).unwrap(), image);
    assert_eq!(
        fs::read(folder.join("Quest (Europe).cue")).unwrap(),
        cue_for("Quest (Europe).bin")
    );
    assert_eq!(
        fs::read(folder.join("Quest (Europe).sbi")).unwrap(),
        b"sbi data"
    );
}

#[test]
fn a_disc_in_a_chd_is_copied_whole_without_a_cue_sheet() {
    let d = [redump_two_disc_game()];
    let dir = temp_dir("chd");
    let input = dir.join("in");
    fs::create_dir_all(&input).unwrap();
    // Both discs of Europe as CHDs, one with a LibCrypt file; the USA
    // version's first disc too, which is incomplete and so left out.
    crate::scan::write_test_chd(&input.join("q1.chd"), &[(false, &rom(2352 * 2, 1))]);
    crate::scan::write_test_chd(&input.join("q2.chd"), &[(false, &rom(2352 * 2, 2))]);
    crate::scan::write_test_chd(&input.join("usa.chd"), &[(false, &rom(2352 * 2, 3))]);
    fs::write(input.join("q1.sbi"), b"sbi data").unwrap();

    let (scan, mut p) = plan(&d, &input, &Filter::default());
    assert!(p.generated.iter().all(|g| g.rom.is_none()), "no cue sheets");
    assert_eq!(p.files(), 2);
    let matched = matching::match_files(&d, &Index::new(&d), &scan);
    leftovers::plan_leftovers(&mut p, &input, &scan, &matched);
    let out = dir.join("out");
    let written = write(&p, &input, &out, &Existing::default(), |_| {}).unwrap();
    assert!(written.failed.is_empty(), "{:?}", written.failed);
    assert_eq!(written.copied, 2);

    let folder = "roms/psx/Quest (Europe)";
    assert_eq!(
        files_in(&out),
        [
            "leftovers/usa.chd".to_string(),
            format!("{folder}/Quest (Europe) (Disc 1).chd"),
            format!("{folder}/Quest (Europe) (Disc 1).sbi"),
            format!("{folder}/Quest (Europe) (Disc 2).chd"),
            format!("{folder}/Quest (Europe).m3u"),
        ]
    );
    assert_eq!(
        fs::read(out.join(folder).join("Quest (Europe) (Disc 1).chd")).unwrap(),
        fs::read(input.join("q1.chd")).unwrap()
    );
    assert_eq!(
        fs::read_to_string(out.join(format!("{folder}/Quest (Europe).m3u"))).unwrap(),
        "Quest (Europe) (Disc 1).chd\nQuest (Europe) (Disc 2).chd\n"
    );

    let all = outcomes(&d, &scan, &matched, &p, Some(&written));
    write_reports(&out, &input, &d, &scan, &matched, &all, None, &p, &written).unwrap();
    let files = fs::read_to_string(out.join(FILES_REPORT)).unwrap();
    assert!(
        files.contains(&format!(
            "q1.chd › Track 01.bin,4704,{:08x},taken,verified,psx,Quest (Europe),{}",
            crc32fast::hash(&rom(2352 * 2, 1)),
            csv_path(&[
                "roms",
                "psx",
                "Quest (Europe)",
                "Quest (Europe) (Disc 1).chd"
            ])
        )),
        "{files}"
    );
}

#[test]
fn a_disc_copied_as_a_chd_leaves_its_cue_sheet_out() {
    let d = [redump_dat(&[disc("Quest (Europe)", 1)])];
    let dir = temp_dir("chd-cue");
    let input = dir.join("in");
    fs::create_dir_all(&input).unwrap();
    crate::scan::write_test_chd(&input.join("q.chd"), &[(false, &rom(2352 * 2, 1))]);
    fs::write(
        input.join("Quest (Europe).cue"),
        cue_for("Quest (Europe).bin"),
    )
    .unwrap();

    let (scan, p) = plan(&d, &input, &Filter::default());
    let matched = matching::match_files(&d, &Index::new(&d), &scan);
    let out = dir.join("out");
    let written = write(&p, &input, &out, &Existing::default(), |_| {}).unwrap();
    assert!(written.failed.is_empty(), "{:?}", written.failed);
    assert_eq!(
        files_in(&out),
        ["roms/psx/Quest (Europe)/Quest (Europe).chd".to_string()]
    );

    let all = outcomes(&d, &scan, &matched, &p, Some(&written));
    write_reports(&out, &input, &d, &scan, &matched, &all, None, &p, &written).unwrap();
    let files = fs::read_to_string(out.join(FILES_REPORT)).unwrap();
    assert!(
        files.lines().any(|l| l.starts_with("Quest (Europe).cue,")
            && l.ends_with(",skipped,disc copied as CHD,psx,Quest (Europe),")),
        "{files}"
    );
    let games = fs::read_to_string(out.join(GAMES_REPORT)).unwrap();
    assert!(!games.contains(".cue"), "{games}");
    assert!(games.contains(",taken,"), "{games}");
}

#[test]
fn a_disc_not_whole_outside_a_chd_is_taken_whole_from_the_chd() {
    let audio = rom(2352, 200);
    let d = [redump_dat(&[two_track_disc("Racer (Europe)", 1, &audio)])];
    let dir = temp_dir("chd-mixed");
    let input = dir.join("in");
    fs::create_dir_all(&input).unwrap();
    // The data track as a loose file, its audio track only in the CHD.
    fs::write(input.join("racer 1.bin"), rom(2352 * 2, 1)).unwrap();
    crate::scan::write_test_chd(
        &input.join("racer.chd"),
        &[(false, &rom(2352 * 2, 1)), (true, &audio)],
    );

    let (scan, p) = plan(&d, &input, &Filter::default());
    let matched = matching::match_files(&d, &Index::new(&d), &scan);
    let out = dir.join("out");
    let written = write(&p, &input, &out, &Existing::default(), |_| {}).unwrap();
    assert!(written.failed.is_empty(), "{:?}", written.failed);
    assert_eq!(
        files_in(&out),
        ["roms/psx/Racer (Europe)/Racer (Europe).chd".to_string()]
    );
    let all = outcomes(&d, &scan, &matched, &p, Some(&written));
    write_reports(&out, &input, &d, &scan, &matched, &all, None, &p, &written).unwrap();
    let files = fs::read_to_string(out.join(FILES_REPORT)).unwrap();
    assert!(
        files.contains(&format!(
            "racer 1.bin,4704,{:08x},skipped,duplicate,psx,Racer (Europe),\n",
            crc32fast::hash(&rom(2352 * 2, 1))
        )),
        "{files}"
    );
}

/// Plan a `clean` run, choosing between the forms of a disc as `form` says.
fn plan_with(
    dats: &[Dat],
    input: &Path,
    form: matching::DiscForm,
) -> (ScanReport, matching::MatchReport, Plan) {
    let scan = crate::scan::scan(input, |_| {}).unwrap();
    let matched = matching::match_files_with(dats, &Index::new(dats), &scan, form);
    let plan = plan_clean(dats, &scan, &matched, &Filter::default());
    (scan, matched, plan)
}

/// A disc as loose tracks with its cue sheet, and as a CHD.
fn disc_both_ways(name: &str) -> (Vec<Dat>, PathBuf) {
    let audio = rom(2352, 200);
    let d = vec![redump_dat(&[two_track_disc("Racer (Europe)", 1, &audio)])];
    let dir = temp_dir(name);
    let input = dir.join("in");
    fs::create_dir_all(&input).unwrap();
    fs::write(input.join("racer 1.bin"), rom(2352 * 2, 1)).unwrap();
    fs::write(input.join("racer 2.bin"), &audio).unwrap();
    let cue = &d[0].games[0].roms[0];
    assert!(cue.name.ends_with(".cue"));
    fs::write(
        input.join("racer.cue"),
        crate::dat::cue::sample(&[
            "Racer (Europe) (Track 1).bin",
            "Racer (Europe) (Track 2).bin",
        ]),
    )
    .unwrap();
    crate::scan::write_test_chd(
        &input.join("racer.chd"),
        &[(false, &rom(2352 * 2, 1)), (true, &audio)],
    );
    (d, dir)
}

#[test]
fn a_disc_found_both_as_tracks_and_as_a_chd_is_taken_from_the_chd() {
    let (d, dir) = disc_both_ways("chd-both");
    let input = dir.join("in");
    let (scan, matched, p) = plan_with(&d, &input, matching::DiscForm::Compressed);
    let out = dir.join("out");
    let written = write(&p, &input, &out, &Existing::default(), |_| {}).unwrap();
    assert!(written.failed.is_empty(), "{:?}", written.failed);
    assert_eq!(
        files_in(&out),
        ["roms/psx/Racer (Europe)/Racer (Europe).chd".to_string()]
    );
    let all = outcomes(&d, &scan, &matched, &p, Some(&written));
    write_reports(&out, &input, &d, &scan, &matched, &all, None, &p, &written).unwrap();
    let files = fs::read_to_string(out.join(FILES_REPORT)).unwrap();
    for (file, reason) in [
        ("racer 1.bin,", ",skipped,duplicate,"),
        ("racer 2.bin,", ",skipped,duplicate,"),
        ("racer.cue,", ",skipped,disc copied as CHD,"),
        ("racer.chd › Track 01.bin,", ",taken,verified,"),
    ] {
        assert!(
            files
                .lines()
                .any(|l| l.starts_with(file) && l.contains(reason)),
            "{file}{reason}\n{files}"
        );
    }
}

#[test]
fn clean_keeps_a_disc_found_both_ways_as_tracks_and_as_its_chd() {
    let (d, dir) = disc_both_ways("chd-both-clean");
    let input = dir.join("in");
    let (scan, matched, p) = plan_with(&d, &input, matching::DiscForm::Uncompressed);
    let out = dir.join("out");
    let written = write(&p, &input, &out, &Existing::default(), |_| {}).unwrap();
    assert!(written.failed.is_empty(), "{:?}", written.failed);
    let folder = "roms/psx/Racer (Europe)";
    assert_eq!(
        files_in(&out),
        [
            format!("{folder}/Racer (Europe) (Track 1).bin"),
            format!("{folder}/Racer (Europe) (Track 2).bin"),
            format!("{folder}/Racer (Europe).chd"),
            format!("{folder}/Racer (Europe).cue"),
        ]
    );
    assert_eq!(
        fs::read(out.join(folder).join("Racer (Europe).chd")).unwrap(),
        fs::read(input.join("racer.chd")).unwrap()
    );
    let all = outcomes(&d, &scan, &matched, &p, Some(&written));
    write_reports(&out, &input, &d, &scan, &matched, &all, None, &p, &written).unwrap();
    let files = fs::read_to_string(out.join(FILES_REPORT)).unwrap();
    for file in [
        "racer 1.bin,",
        "racer 2.bin,",
        "racer.cue,",
        "racer.chd › Track 01.bin,",
        "racer.chd › Track 02.bin,",
    ] {
        assert!(
            files
                .lines()
                .any(|l| l.starts_with(file) && l.contains(",taken,verified,")),
            "{file}\n{files}"
        );
    }
    assert!(!files.contains("duplicate"), "{files}");

    // Running the same command again finds the folder as it should be.
    check_output(&p, &out, |_, _| {}).unwrap();
}

#[test]
fn space_counts_every_copy_once_and_works_before_the_output_exists() {
    let dir = temp_dir("space");
    let input = dir.join("in");
    fs::create_dir_all(&input).unwrap();
    let a = rom(4096, 90);
    fs::write(input.join("a.sfc"), &a).unwrap();
    fs::write(input.join("copy of a.sfc"), &a).unwrap();
    let d = [dat(&[game(
        "1",
        None,
        "A (USA)",
        "",
        &[rom_xml("A (USA).sfc", &a)],
    )])];
    let (_, p) = plan(&d, &input, &Filter::default());
    // A folder that does not exist yet, two levels down.
    let space = space(&p, &dir.join("out").join("deeper"), &Existing::default()).unwrap();
    assert_eq!(space.needed, 4096);
    assert!(space.available > 0);
    assert!(space.fits());
    assert!(
        !Space {
            needed: 2,
            available: 1
        }
        .fits()
    );
}

#[test]
fn a_full_disk_is_its_own_error() {
    let full = CopyError::write(io::Error::from(io::ErrorKind::StorageFull));
    assert_eq!(full, CopyError::DiskFull);
    assert_eq!(full.kind(), "disk full");
    let other = CopyError::write(io::Error::other("broken"));
    assert_eq!(other.kind(), "write error");
}

#[test]
fn bios_files_go_in_a_system_folder_under_a_rule_name_or_their_dat_name() {
    let known = rom(1024, 70);
    let other = rom(1024, 71);
    let d = Dat::parse_str(&format!(
        r#"<?xml version="1.0"?>
<datafile>
	<header>
		<name>Nintendo - Game Boy Advance (Parent-Clone)</name>
		<homepage>No-Intro</homepage>
	</header>
	{}
	{}
	{}
	{}
</datafile>"#,
        game(
            "1",
            None,
            "[BIOS] Nintendo Game Boy Advance Boot ROM (World)",
            r#" isbios="yes""#,
            &[rom_xml(
                "[BIOS] Nintendo Game Boy Advance Boot ROM (World).gba",
                &known
            )],
        ),
        game(
            "2",
            None,
            "[BIOS] Unknown Adapter (Japan)",
            r#" isbios="yes""#,
            &[rom_xml("[BIOS] Unknown Adapter (Japan).gba", &other)],
        ),
        game(
            "3",
            None,
            "Filler (USA)",
            "",
            &[rom_xml("f.gba", &rom(3, 255))]
        ),
        game(
            "4",
            Some("3"),
            "Filler (Europe)",
            "",
            &[rom_xml("f.gba", &rom(3, 255))]
        ),
    ))
    .unwrap();
    let path = |i: usize| {
        let g = &d.games[i];
        rom_path(&d, g, &g.roms[0], None).unwrap()
    };
    assert_eq!(path(0), Path::new("bios").join("gba").join("gba_bios.bin"));
    assert_eq!(
        path(1),
        Path::new("bios")
            .join("gba")
            .join("[BIOS] Unknown Adapter (Japan).gba")
    );
}

#[test]
fn bios_files_from_a_redump_bios_dat_go_with_the_main_dat() {
    let dir = temp_dir("redump-bios");
    let dats = dir.join("dats");
    let input = dir.join("in");
    fs::create_dir_all(&dats).unwrap();
    fs::create_dir_all(&input).unwrap();
    let known = rom(4096, 80);
    let other = rom(4096, 81);
    let (game, files) = disc("Quest (Europe)", 5);
    let main_roms: Vec<String> = files.iter().map(|(n, d)| rom_xml(n, d)).collect();
    // Redump's BIOS DATs are in ClrMamePro's text format.
    let cmp_rom = |name: &str, data: &[u8]| {
        format!(
            "rom ( name {name} size {} crc {:08x} sha1 {} )",
            data.len(),
            crc32fast::hash(data),
            hex(&sha1::Sha1::digest(data))
        )
    };
    fs::write(
        dats.join("a.dat"),
        format!(
            "clrmamepro (\n\tname \"Sony - PlayStation - BIOS Images\"\n\tauthor \"redump.org\"\n)\n\ngame (\n\tname \"ps-30a\"\n\t{}\n)\n\ngame (\n\tname \"ps-99x\"\n\t{}\n)\n",
            cmp_rom("ps-30a.bin", &known),
            cmp_rom("ps-99x.bin", &other)
        ),
    )
    .unwrap();
    fs::write(
        dats.join("b.dat"),
        format!(
            r#"<?xml version="1.0"?><datafile><header><name>Sony - PlayStation</name><homepage>redump.org</homepage></header><game name="{game}"><category>Games</category><description>x</description>{}</game></datafile>"#,
            main_roms.join("")
        ),
    )
    .unwrap();
    let loaded = crate::dat::load(&dats).unwrap();
    assert_eq!(loaded.dats.len(), 1);
    let d = loaded.dats;
    assert!(!d[0].bios_only);
    assert_eq!(d[0].header_name, "Sony - PlayStation");
    assert_eq!(d[0].games.len(), 3);
    assert!(d[0].games[1].is_bios && d[0].games[2].is_bios && !d[0].games[0].is_bios);

    fs::write(input.join("bios.bin"), &known).unwrap();
    fs::write(input.join("other.bin"), &other).unwrap();
    for (name, data) in &files {
        fs::write(input.join(name), data).unwrap();
    }
    let (_, p) = plan(&d, &input, &Filter::default());
    let dests: Vec<_> = p.copies.iter().map(|c| c.dest.clone()).collect();
    assert_eq!(
        dests,
        [
            Path::new("roms/psx/Quest (Europe)/Quest (Europe).cue").to_path_buf(),
            Path::new("roms/psx/Quest (Europe)/Quest (Europe).bin").to_path_buf(),
            Path::new("bios/psx/scph5501.bin").to_path_buf(),
            // No rule names it, so it keeps its own name.
            Path::new("bios/psx/ps-99x.bin").to_path_buf(),
        ]
    );
    assert!(p.excluded.is_empty());
    assert!(p.generated.is_empty(), "{:?}", p.generated);
}

#[test]
fn one_game_one_rom_puts_bios_files_where_a_device_reads_them() {
    use crate::select::{self, DEFAULT_PRIORITY, Exclusion, Ranking};

    let dir = temp_dir("1g1r-device-bios");
    let dats = dir.join("dats");
    let input = dir.join("in");
    fs::create_dir_all(&dats).unwrap();
    fs::create_dir_all(&input).unwrap();
    let cmp_rom = |name: &str, data: &[u8]| {
        format!(
            "rom ( name {name} size {} crc {:08x} sha1 {} )",
            data.len(),
            crc32fast::hash(data),
            hex(&sha1::Sha1::digest(data))
        )
    };
    // Each system: a DVD game, and a BIOS DAT whose entries are named by
    // Redump's scheme.
    let systems = [
        (
            "Nintendo - GameCube",
            &["gc-ntsc-12-101", "gc-pal-12", "gc-pal-10"][..],
            90,
        ),
        (
            "Sony - PlayStation 2",
            &["ps2-0230a-20080220", "ps2-dvd-302e"][..],
            95,
        ),
    ];
    for (i, (system, bios, seed)) in systems.iter().enumerate() {
        let iso = rom(2048 * 4, *seed);
        let name = format!("Quest {i} (Europe)");
        fs::write(input.join(format!("{name}.iso")), &iso).unwrap();
        fs::write(
            dats.join(format!("{i}.dat")),
            format!(
                r#"<?xml version="1.0"?><datafile><header><name>{system}</name><homepage>redump.org</homepage></header><game name="{name}"><category>Games</category><description>x</description>{}</game></datafile>"#,
                rom_xml(&format!("{name}.iso"), &iso)
            ),
        )
        .unwrap();
        let mut text = format!(
            "clrmamepro (\n\tname \"{system} - BIOS Images\"\n\tauthor \"redump.org\"\n)\n"
        );
        for (j, b) in bios.iter().enumerate() {
            let data = rom(1024, seed + 1 + j as u8);
            fs::write(input.join(format!("{b}.bin")), &data).unwrap();
            text.push_str(&format!(
                "\ngame (\n\tname \"{b}\"\n\t{}\n)\n",
                cmp_rom(&format!("{b}.bin"), &data)
            ));
        }
        fs::write(dats.join(format!("{i}-bios.dat")), text).unwrap();
    }
    let d = crate::dat::load(&dats).unwrap().dats;
    assert_eq!(d.len(), 2);
    let index = Index::new(&d);
    let scan = crate::scan::scan(&input, |_| {}).unwrap();
    let matched = matching::match_files(&d, &index, &scan);
    let regions = vec!["Europe".to_string()];
    let filter = Filter {
        regions: Some(regions.clone()),
        include: Vec::new(),
        languages: None,
    };
    let ranking = Ranking {
        order: DEFAULT_PRIORITY.to_vec(),
        regions,
        languages: Vec::new(),
    };
    let choices = select::select(&d, &matched, &filter, &ranking);
    let p = plan_1g1r(&d, &scan, &matched, &choices);

    // The GameCube's NTSC boot ROM goes to both NTSC region folders, as
    // Dolphin reads it; PCSX2 reads every console BIOS in `bios/ps2/`, but
    // not the DVD drive's firmware. The PAL 1.0
    // boot ROM is not the version the rule names, so it is left out.
    let out = dir.join("out");
    let existing = check_output(&p, &out, |_, _| {}).unwrap();
    let written = write(&p, &input, &out, &existing, |_| {}).unwrap();
    assert_eq!(
        files_in(&out),
        [
            "bios/GC/EUR/IPL.bin",
            "bios/GC/JAP/IPL.bin",
            "bios/GC/USA/IPL.bin",
            "bios/ps2/ps2-0230a-20080220.bin",
            "roms/gamecube/Quest 0 (Europe).iso",
            "roms/ps2/Quest 1 (Europe).iso",
        ]
    );
    assert_eq!(
        fs::read(out.join("bios/GC/JAP/IPL.bin")).unwrap(),
        fs::read(input.join("gc-ntsc-12-101.bin")).unwrap()
    );
    assert_eq!(
        fs::read(out.join("bios/GC/USA/IPL.bin")).unwrap(),
        fs::read(input.join("gc-ntsc-12-101.bin")).unwrap()
    );
    assert_eq!(
        p.excluded
            .iter()
            .map(|e| (d[e.dat].game(e.game).name.as_str(), e.reason.clone()))
            .collect::<Vec<_>>(),
        [
            ("ps2-dvd-302e", Exclusion::NoStandardName),
            ("gc-pal-10", Exclusion::NoStandardName)
        ]
    );

    // Each place is a row of the BIOS report, with the path below `bios/`
    // as the emulator's name.
    let all = outcomes(&d, &scan, &matched, &p, Some(&written));
    write_reports(
        &out,
        &input,
        &d,
        &scan,
        &matched,
        &all,
        Some(&choices),
        &p,
        &written,
    )
    .unwrap();
    let bios_csv = fs::read_to_string(out.join(BIOS_REPORT)).unwrap();
    let path = |parts: &[&str]| csv_path(parts);
    assert_eq!(
        bios_csv,
        format!(
            "system,bios,status,emulator name,output,source\n\
             ps2,ps2-0230a-20080220,taken,,{},ps2-0230a-20080220.bin\n\
             ps2,ps2-dvd-302e,no standard name,,,ps2-dvd-302e.bin\n\
             gamecube,gc-ntsc-12-101,taken,GC/USA/IPL.bin,{},gc-ntsc-12-101.bin\n\
             gamecube,gc-ntsc-12-101,taken,GC/JAP/IPL.bin,{},gc-ntsc-12-101.bin\n\
             gamecube,gc-pal-12,taken,GC/EUR/IPL.bin,{},gc-pal-12.bin\n\
             gamecube,gc-pal-10,no standard name,,,gc-pal-10.bin\n",
            path(&["bios", "ps2", "ps2-0230a-20080220.bin"]),
            path(&["bios", "GC", "USA", "IPL.bin"]),
            path(&["bios", "GC", "JAP", "IPL.bin"]),
            path(&["bios", "GC", "EUR", "IPL.bin"]),
        )
    );

    // Running the same command again finds everything in place.
    let existing = check_output(&p, &out, |_, _| {}).unwrap();
    let again = write(&p, &input, &out, &existing, |_| {}).unwrap();
    assert!(again.failed.is_empty());

    // `clean` keeps every BIOS in its system's folder under its DAT name.
    let p = plan_clean(&d, &scan, &matched, &Filter::default());
    let bios: Vec<_> = p
        .copies
        .iter()
        .filter(|c| c.dest.starts_with("bios"))
        .map(|c| c.dest.clone())
        .collect();
    assert_eq!(
        bios,
        [
            Path::new("bios/ps2/ps2-0230a-20080220.bin"),
            Path::new("bios/ps2/ps2-dvd-302e.bin"),
            Path::new("bios/gamecube/gc-ntsc-12-101.bin"),
            Path::new("bios/gamecube/gc-pal-12.bin"),
            Path::new("bios/gamecube/gc-pal-10.bin"),
        ]
    );
    fs::remove_dir_all(dir).unwrap();
}

// --- running again into the same folder (#35) ------------------------------

/// Every file under `dir` with its content, for comparing two folders.
fn contents(dir: &Path) -> Vec<(String, Vec<u8>)> {
    files_in(dir)
        .into_iter()
        .map(|f| {
            let data = fs::read(dir.join(&f)).unwrap();
            (f, data)
        })
        .collect()
}

/// A whole `clean --copy-leftovers` run into `out`, checked first.
fn run_clean(d: &[Dat], input: &Path, out: &Path) -> WriteReport {
    let (scan, matched, p) = plan_with_leftovers(d, input);
    let existing = check_output(&p, out, |_, _| {}).unwrap();
    let written = write(&p, input, out, &existing, |_| {}).unwrap();
    let all = outcomes(d, &scan, &matched, &p, Some(&written));
    write_reports(out, input, d, &scan, &matched, &all, None, &p, &written).unwrap();
    written
}

#[test]
fn an_interrupted_run_continues_where_it_stopped() {
    let (dir, input, d) = leftovers_input("resume");
    let whole = dir.join("whole");
    run_clean(&d, &input, &whole);

    // A run that stopped early: no reports, a copy and a leftover missing.
    let out = dir.join("out");
    let (_, _, p) = plan_with_leftovers(&d, &input);
    write(&p, &input, &out, &Existing::default(), |_| {}).unwrap();
    fs::remove_file(out.join("roms/snes/Game (USA).sfc")).unwrap();
    fs::remove_file(out.join("leftovers/sub/mix/docs/readme.txt")).unwrap();

    let existing = check_output(&p, &out, |_, _| {}).unwrap();
    assert_eq!(existing.files(), 4);
    let rel = |s: &str| PathBuf::from_iter(s.split('/'));
    assert!(existing.contains(&rel("roms/snes/Game (Europe).sfc")));
    assert!(!existing.contains(&rel("roms/snes/Game (USA).sfc")));
    // Only what is missing needs room.
    let space = space(&p, &out, &existing).unwrap();
    assert_eq!(space.needed, 4096 + b"read me".len() as u64);

    let written = run_clean(&d, &input, &out);
    assert_eq!(written.copied, 1);
    assert_eq!(written.leftovers_copied, 1);
    assert_eq!(written.already, 4);
    // The same files and the same reports as a run that was never stopped.
    assert_eq!(contents(&out), contents(&whole));

    // Running it again changes nothing.
    let written = run_clean(&d, &input, &out);
    assert_eq!((written.copied, written.leftovers_copied), (0, 0));
    assert_eq!(written.already, 6);
    assert_eq!(contents(&out), contents(&whole));
}

#[test]
fn new_input_files_are_added_to_a_finished_run() {
    let (dir, input, d) = leftovers_input("resume-add");
    let out = dir.join("out");
    let moved = dir.join("later.sfc");
    // The first run did not have the beta yet.
    fs::rename(input.join("beta.sfc"), &moved).unwrap();
    run_clean(&d, &input, &out);
    fs::rename(&moved, input.join("beta.sfc")).unwrap();

    let written = run_clean(&d, &input, &out);
    assert_eq!(written.leftovers_copied, 1);
    let whole = dir.join("whole");
    run_clean(&d, &input, &whole);
    assert_eq!(contents(&out), contents(&whole));
}

#[test]
fn a_folder_that_does_not_fit_the_plan_is_refused_before_writing() {
    let (dir, input, d) = leftovers_input("resume-misfit");
    let out = dir.join("out");
    run_clean(&d, &input, &out);
    let (_, _, p) = plan_with_leftovers(&d, &input);
    let misfits = |out: &Path| match check_output(&p, out, |_, _| {}) {
        Err(FolderError::DoesNotFit { files, .. }) => files,
        other => panic!("{other:?}"),
    };

    // A copy cut short, a copy with other content, a leftover whose source
    // entry differs, a file from somewhere else and a folder where a file
    // belongs.
    let usa = out.join("roms/snes/Game (USA).sfc");
    fs::write(&usa, &fs::read(&usa).unwrap()[..100]).unwrap();
    let europe = out.join("roms/snes/Game (Europe).sfc");
    let mut data = fs::read(&europe).unwrap();
    data[0] ^= 1;
    fs::write(&europe, &data).unwrap();
    fs::write(out.join("leftovers/sub/mix/docs/readme.txt"), b"READ ME").unwrap();
    fs::write(out.join("roms/snes/Other (USA).sfc"), b"x").unwrap();
    fs::remove_file(out.join("leftovers/notes.txt")).unwrap();
    fs::create_dir(out.join("leftovers/notes.txt")).unwrap();
    let before = contents(&out);

    let p_ = |s: &str| PathBuf::from_iter(s.split('/'));
    let misfit = |path: &str, misfit| MisfitFile {
        path: p_(path),
        misfit,
    };
    // All of them at once, sorted by path.
    assert_eq!(
        misfits(&out),
        [
            misfit("leftovers/notes.txt", Misfit::NotAFile),
            misfit("leftovers/sub/mix/docs/readme.txt", Misfit::Differs),
            misfit("roms/snes/Game (Europe).sfc", Misfit::Differs),
            misfit("roms/snes/Game (USA).sfc", Misfit::Differs),
            misfit("roms/snes/Other (USA).sfc", Misfit::NotInPlan),
        ]
    );
    // Checking changes nothing.
    assert_eq!(contents(&out), before);
    assert_eq!(
        fs::read(&europe).unwrap(),
        data,
        "a file that does not fit is left alone"
    );
}

#[test]
fn write_refuses_files_that_were_not_checked() {
    let (dir, input, d) = leftovers_input("resume-race");
    let out = dir.join("out");
    let (_, _, p) = plan_with_leftovers(&d, &input);
    let existing = check_output(&p, &out, |_, _| {}).unwrap();
    // A file appears after the check.
    fs::create_dir_all(&out).unwrap();
    fs::write(out.join("stranger.txt"), b"x").unwrap();
    let err = write(&p, &input, &out, &existing, |_| {}).unwrap_err();
    assert!(matches!(err, FolderError::DoesNotFit { .. }), "{err}");
    assert_eq!(files_in(&out), ["stranger.txt"]);
}

#[test]
fn discs_continue_with_their_cue_sheets_playlists_and_sbi_files() {
    let d = [redump_two_disc_game()];
    let dir = temp_dir("resume-discs");
    let input = dir.join("in");
    fs::create_dir_all(&input).unwrap();
    fs::write(input.join("quest 1.bin"), rom(2352 * 2, 1)).unwrap();
    fs::write(input.join("quest 2.bin"), rom(2352 * 2, 2)).unwrap();
    fs::write(input.join("quest 1.SBI"), b"sbi data").unwrap();
    let (_, p) = plan(&d, &input, &Filter::default());

    let whole = dir.join("whole");
    write(&p, &input, &whole, &Existing::default(), |_| {}).unwrap();
    let out = dir.join("out");
    write(&p, &input, &out, &Existing::default(), |_| {}).unwrap();
    let folder = out.join("roms/psx/Quest (Europe)");
    fs::remove_file(folder.join("Quest (Europe) (Disc 2).cue")).unwrap();
    fs::remove_file(folder.join("Quest (Europe) (Disc 1).sbi")).unwrap();

    let existing = check_output(&p, &out, |_, _| {}).unwrap();
    assert_eq!(existing.files(), 4);
    let written = write(&p, &input, &out, &existing, |_| {}).unwrap();
    assert_eq!((written.copied, written.generated), (0, 1));
    assert_eq!(written.followers_copied, 1);
    assert_eq!(contents(&out), contents(&whole));

    // A playlist someone edited does not fit.
    fs::write(
        out.join("roms/psx/Quest (Europe)/Quest (Europe).m3u"),
        b"edited\n",
    )
    .unwrap();
    assert!(matches!(
        check_output(&p, &out, |_, _| {}),
        Err(FolderError::DoesNotFit { .. })
    ));
}

// --- tracks shared between discs --------------------------------------------

/// A disc with a data track and an audio track, which another disc may
/// share.
fn two_track_disc(name: &str, data: u8, audio: &[u8]) -> RedumpGame {
    let tracks = [
        format!("{name} (Track 1).bin"),
        format!("{name} (Track 2).bin"),
    ];
    let cue = crate::dat::cue::sample(&[&tracks[0], &tracks[1]]).into_bytes();
    (
        name.to_string(),
        vec![
            (format!("{name}.cue"), cue),
            (tracks[0].clone(), rom(2352 * 2, data)),
            (tracks[1].clone(), audio.to_vec()),
        ],
    )
}

#[test]
fn a_shared_audio_track_does_not_make_another_disc_found() {
    let audio = rom(2352, 200);
    let d = [redump_dat(&[
        two_track_disc("Racer (Europe)", 1, &audio),
        two_track_disc("Racer (USA)", 2, &audio),
        two_track_disc("Other Racer (Japan)", 3, &audio),
    ])];
    let dir = temp_dir("shared-track");
    let input = dir.join("in");
    fs::create_dir_all(&input).unwrap();
    fs::write(input.join("racer 1.bin"), rom(2352 * 2, 1)).unwrap();
    fs::write(input.join("racer 2.bin"), &audio).unwrap();

    let (scan, p) = plan(&d, &input, &Filter::default());
    let matched = matching::match_files(&d, &Index::new(&d), &scan);
    // Only the version whose data track was found counts as found.
    assert_eq!(matched.games.len(), 1);
    assert!(!matched.games[0].incomplete);
    assert!(matched.without_data_track.is_empty());
    let out = dir.join("out");
    let written = write(&p, &input, &out, &Existing::default(), |_| {}).unwrap();
    let all = outcomes(&d, &scan, &matched, &p, Some(&written));
    write_reports(&out, &input, &d, &scan, &matched, &all, None, &p, &written).unwrap();
    let games = fs::read_to_string(out.join(GAMES_REPORT)).unwrap();
    assert!(
        games.contains("psx,Racer (USA),Racer,missing,,\n"),
        "{games}"
    );
    assert!(
        games.contains("psx,Other Racer (Japan),Other Racer,missing,,\n"),
        "{games}"
    );
    assert!(!games.contains("incomplete"), "{games}");
    assert!(games.starts_with("system,game,group,status,output,source\n"));
}

#[test]
fn a_track_without_its_data_track_is_reported_and_kept_as_a_leftover() {
    let audio = rom(2352, 201);
    let d = [redump_dat(&[
        two_track_disc("Racer (Europe)", 1, &audio),
        two_track_disc("Racer (USA)", 2, &audio),
    ])];
    let dir = temp_dir("stray-track");
    let input = dir.join("in");
    fs::create_dir_all(&input).unwrap();
    fs::write(input.join("track 2.bin"), &audio).unwrap();

    let (scan, matched, p) = plan_with_leftovers(&d, &input);
    assert!(matched.games.is_empty());
    assert_eq!(matched.without_data_track, [crate::matching::FileId(0)]);
    assert!(p.copies.is_empty() && p.excluded.is_empty());
    let out = dir.join("out");
    let written = write(&p, &input, &out, &Existing::default(), |_| {}).unwrap();
    assert_eq!(files_in(&out), ["leftovers/track 2.bin"]);
    let all = outcomes(&d, &scan, &matched, &p, Some(&written));
    write_reports(&out, &input, &d, &scan, &matched, &all, None, &p, &written).unwrap();
    let files = fs::read_to_string(out.join(FILES_REPORT)).unwrap();
    assert!(
        files.contains(&format!(
            "track 2.bin,2352,{:08x},skipped,data track missing,,,{}\n",
            crc32fast::hash(&audio),
            csv_path(&["leftovers", "track 2.bin"])
        )),
        "{files}"
    );
    let games = fs::read_to_string(out.join(GAMES_REPORT)).unwrap();
    assert!(!games.contains("incomplete"), "{games}");
}

#[test]
fn copies_rom_entries_from_a_solid_rar_and_unpacks_its_leftovers() {
    let dir = temp_dir("write-rar");
    let input = dir.join("in");
    fs::create_dir_all(&input).unwrap();
    let a = rom(4096, 21);
    let b = rom(70_000, 22);
    let mut rar = rars::Builder::new(rars::ArchiveVersion::Rar50).solid(true);
    rar.add_bytes(b"notes.txt".to_vec(), b"hello".to_vec(), None, None)
        .unwrap();
    rar.add_bytes(b"a.sfc".to_vec(), a.clone(), None, None)
        .unwrap();
    rar.add_bytes(b"sub/b.sfc".to_vec(), b.clone(), None, None)
        .unwrap();
    rar.write_to_path(&input.join("Pack.rar"), None).unwrap();

    let d = [dat(&[
        game("1", None, "A (USA)", "", &[rom_xml("A (USA).sfc", &a)]),
        game("2", None, "B (USA)", "", &[rom_xml("B (USA).sfc", &b)]),
    ])];
    let (scan, _, p) = plan_with_leftovers(&d, &input);
    assert!(scan.problems.is_empty(), "{:?}", scan.problems);
    assert_eq!(p.copies.len(), 2);
    let dests: Vec<_> = p.leftovers.iter().map(|c| c.dest.clone()).collect();
    assert_eq!(dests, [PathBuf::from("leftovers/Pack/notes.txt")]);

    let out = dir.join("out");
    let report = write(&p, &input, &out, &Existing::default(), |_| {}).unwrap();
    assert_eq!(report.copied, 2, "{:?}", report.failed);
    assert!(
        report.leftovers_failed.is_empty(),
        "{:?}",
        report.leftovers_failed
    );
    let sys = out.join(SNES);
    assert_eq!(fs::read(sys.join("A (USA).sfc")).unwrap(), a);
    assert_eq!(fs::read(sys.join("B (USA).sfc")).unwrap(), b);
    assert_eq!(
        fs::read(out.join("leftovers/Pack/notes.txt")).unwrap(),
        b"hello"
    );
    fs::remove_dir_all(dir).unwrap();
}

// ----- PSP (Redump DATs, one `.iso` per disc) -----

/// A PSP disc: one `.iso`.
fn umd(name: &str, seed: u8) -> RedumpGame {
    (
        name.to_string(),
        vec![(format!("{name}.iso"), rom(2048 * 3, seed))],
    )
}

fn psp_dat() -> Dat {
    redump_dat_for(
        "Sony - PlayStation Portable",
        &[
            umd("Quest (Europe)", 1),
            umd("Quest (USA)", 2),
            umd("Quest (Europe) (Essentials)", 5),
            umd("Duo (USA) (Disc 1)", 3),
            umd("Duo (USA) (Disc 2)", 4),
        ],
    )
}

#[test]
fn psp_discs_go_straight_in_the_system_folder() {
    let d = [psp_dat()];
    assert_eq!(d[0].system, crate::dat::System::Psp);
    // A budget re-release is a version of the same game.
    assert_eq!(d[0].groups.len(), 2);
    let dir = temp_dir("psp");
    let input = dir.join("in");
    fs::create_dir_all(&input).unwrap();
    // Renamed, one in a zip, and a `.sbi` that is no PSP file.
    fs::write(input.join("quest eu.iso"), rom(2048 * 3, 1)).unwrap();
    fs::write(input.join("quest eu.sbi"), b"sbi data").unwrap();
    write_zip(
        &input.join("duo.zip"),
        &[
            ("duo 1.iso", &rom(2048 * 3, 3)),
            ("duo 2.iso", &rom(2048 * 3, 4)),
        ],
    );

    let (scan, p) = plan(&d, &input, &Filter::default());
    assert_eq!(p.copies.len(), 3);
    assert!(p.generated.is_empty() && p.followers.is_empty());
    let out = dir.join("out");
    let written = write(&p, &input, &out, &Existing::default(), |_| {}).unwrap();
    assert!(written.failed.is_empty(), "{:?}", written.failed);
    // No game folders and no playlist: PPSSPP reads the `.iso` itself.
    assert_eq!(
        files_in(&out),
        [
            "roms/psp/Duo (USA) (Disc 1).iso",
            "roms/psp/Duo (USA) (Disc 2).iso",
            "roms/psp/Quest (Europe).iso",
        ]
    );
    assert_eq!(
        fs::read(out.join("roms/psp/Quest (Europe).iso")).unwrap(),
        rom(2048 * 3, 1)
    );

    let matched = matching::match_files(&d, &Index::new(&d), &scan);
    let all = outcomes(&d, &scan, &matched, &p, Some(&written));
    write_reports(&out, &input, &d, &scan, &matched, &all, None, &p, &written).unwrap();
    let games = fs::read_to_string(out.join(GAMES_REPORT)).unwrap();
    assert!(
        games.contains(&format!(
            "psp,Quest (Europe),Quest,taken,{},",
            csv_path(&["roms", "psp", "Quest (Europe).iso"])
        )),
        "{games}"
    );
    assert!(games.contains("psp,Quest (USA),Quest,missing,,"), "{games}");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn psp_1g1r_prefers_the_original_over_a_budget_release() {
    use crate::TrafficLight;
    use crate::select::{self, DEFAULT_PRIORITY, Ranking};

    let d = [psp_dat()];
    let dir = temp_dir("psp-1g1r");
    let input = dir.join("in");
    fs::create_dir_all(&input).unwrap();
    fs::write(input.join("budget.iso"), rom(2048 * 3, 5)).unwrap();
    fs::write(input.join("usa.iso"), rom(2048 * 3, 2)).unwrap();
    let index = Index::new(&d);
    let scan = crate::scan::scan(&input, |_| {}).unwrap();
    let matched = matching::match_files(&d, &index, &scan);
    let ranking = Ranking {
        order: DEFAULT_PRIORITY.to_vec(),
        regions: vec!["Europe".to_string(), "USA".to_string()],
        languages: Vec::new(),
    };
    let choices = select::select(&d, &matched, &Filter::default(), &ranking);
    let quest = choices
        .iter()
        .find(|c| {
            c.chosen
                .is_some_and(|g| d[0].game(g).name.starts_with("Quest"))
        })
        .unwrap();
    // The original from the USA beats the European re-release, and the
    // European original is missing.
    assert_eq!(d[0].game(quest.chosen.unwrap()).name, "Quest (USA)");
    assert_eq!(quest.light, TrafficLight::Yellow);
    let p = plan_1g1r(&d, &scan, &matched, &choices);
    assert_eq!(p.copies.len(), 1);
    assert_eq!(p.copies[0].dest, Path::new("roms/psp/Quest (USA).iso"));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_psp_disc_found_as_iso_and_cso_is_kept_both_ways_by_clean() {
    use crate::scan::ciso_build::{Format, file};

    let image: Vec<u8> = (0..2048 * 6).map(|i| (i / 300) as u8).collect();
    let d = [redump_dat_for(
        "Sony - PlayStation Portable",
        &[(
            "Alpha (Europe)".to_string(),
            vec![("Alpha (Europe).iso".to_string(), image.clone())],
        )],
    )];
    let dir = temp_dir("psp-iso-and-cso");
    let input = dir.join("in");
    fs::create_dir_all(&input).unwrap();
    fs::write(input.join("alpha.iso"), &image).unwrap();
    fs::write(
        input.join("alpha.cso"),
        file(&image, Format::CsoV1, 2048, 2),
    )
    .unwrap();

    // `clean` keeps both.
    let (_, _, p) = plan_with(&d, &input, matching::DiscForm::Uncompressed);
    let dests: Vec<_> = p.copies.iter().map(|c| c.dest.clone()).collect();
    assert_eq!(
        dests,
        [
            PathBuf::from("roms/psp/Alpha (Europe).iso"),
            PathBuf::from("roms/psp/Alpha (Europe).cso")
        ]
    );
    let out = dir.join("out");
    let written = write(&p, &input, &out, &Existing::default(), |_| {}).unwrap();
    assert!(written.failed.is_empty(), "{:?}", written.failed);
    assert_eq!(
        fs::read(out.join("roms/psp/Alpha (Europe).cso")).unwrap(),
        fs::read(input.join("alpha.cso")).unwrap()
    );
    // `1g1r` takes the CSO, unless asked for the uncompressed form.
    let scan = crate::scan::scan(&input, |_| {}).unwrap();
    for (form, file) in [
        (matching::DiscForm::Compressed, "alpha.cso"),
        (matching::DiscForm::Uncompressed, "alpha.iso"),
    ] {
        let matched = matching::match_files_with(&d, &Index::new(&d), &scan, form);
        let chosen = matched.games[0].roms[0].chosen.file;
        assert_eq!(scan.files[chosen.0].source.file_name(), file, "{form:?}");
    }
}

#[test]
fn a_gamecube_disc_found_as_iso_and_chd_is_taken_as_the_iso() {
    // Dolphin does not read CHD, so even the compressed form is the `.iso`.
    let image: Vec<u8> = (0..2048 * 6).map(|i| (i / 300) as u8).collect();
    let d = [redump_dat_for(
        "Nintendo - GameCube",
        &[(
            "Alpha (Europe)".to_string(),
            vec![("Alpha (Europe).iso".to_string(), image.clone())],
        )],
    )];
    let dir = temp_dir("gc-iso-and-chd");
    let input = dir.join("in");
    fs::create_dir_all(&input).unwrap();
    fs::write(input.join("alpha.iso"), &image).unwrap();
    crate::scan::write_test_dvd_chd(&input.join("alpha.chd"), &image);
    let (scan, matched, _) = plan_with(&d, &input, matching::DiscForm::Compressed);
    let chosen = matched.games[0].roms[0].chosen.file;
    assert_eq!(scan.files[chosen.0].source.file_name(), "alpha.iso");
}

#[test]
fn psp_cso_and_dvd_chd_are_copied_as_they_are_and_zso_is_decoded() {
    use crate::scan::ciso_build::{Format, file};

    // Images that compress, so the files are smaller than the images.
    let image = |seed: u8| -> Vec<u8> { (0..2048 * 6).map(|i| (i / 300) as u8 ^ seed).collect() };
    let iso = |name: &str, seed: u8| -> RedumpGame {
        (name.to_string(), vec![(format!("{name}.iso"), image(seed))])
    };
    let d = [redump_dat_for(
        "Sony - PlayStation Portable",
        &[
            iso("Alpha (Europe)", 1),
            iso("Beta Quest (USA)", 2),
            iso("Gamma (Japan)", 3),
            iso("Delta (Europe)", 4),
        ],
    )];
    let dir = temp_dir("psp-compressed");
    let input = dir.join("in");
    fs::create_dir_all(&input).unwrap();
    let cso = file(&image(1), Format::CsoV1, 2048, 2);
    fs::write(input.join("alpha.cso"), &cso).unwrap();
    write_zip(
        &input.join("beta.zip"),
        &[("beta.cso", &file(&image(2), Format::CsoV2, 2048, 0))],
    );
    fs::write(
        input.join("gamma.zso"),
        file(&image(3), Format::Zso, 2048, 0),
    )
    .unwrap();
    crate::scan::write_test_dvd_chd(&input.join("delta.chd"), &image(4));
    // A CSO whose image no DAT lists is not read past its header.
    fs::write(
        input.join("other.cso"),
        file(&image(9)[..2048 * 5], Format::CsoV1, 2048, 0),
    )
    .unwrap();

    let index = Index::new(&d);
    let sizes: HashSet<u64> = d[0]
        .games
        .iter()
        .flat_map(|g| &g.roms)
        .map(|r| r.size)
        .collect();
    let candidate = |size: u64, _: Option<u32>| sizes.contains(&size);
    let scan = crate::scan::scan_with(
        &input,
        &crate::scan::ScanOptions {
            threads: 2,
            candidate: Some(&candidate),
        },
        |_| {},
    )
    .unwrap();
    assert!(scan.problems.is_empty(), "{:?}", scan.problems);
    assert_eq!(scan.unread.len(), 1);
    assert!(scan.unread[0].source.path().ends_with("other.cso"));
    let matched = matching::match_files(&d, &index, &scan);
    let p = plan_clean(&d, &scan, &matched, &Filter::default());
    assert_eq!(p.copies.len(), 4);
    let out = dir.join("out");
    let written = write(&p, &input, &out, &Existing::default(), |_| {}).unwrap();
    assert!(written.failed.is_empty(), "{:?}", written.failed);
    assert_eq!(
        files_in(&out),
        [
            "roms/psp/Alpha (Europe).cso",
            "roms/psp/Beta Quest (USA).cso",
            "roms/psp/Delta (Europe).chd",
            "roms/psp/Gamma (Japan).iso",
        ]
    );
    assert_eq!(
        fs::read(out.join("roms/psp/Alpha (Europe).cso")).unwrap(),
        cso
    );
    assert_eq!(
        fs::read(out.join("roms/psp/Delta (Europe).chd")).unwrap(),
        fs::read(input.join("delta.chd")).unwrap()
    );
    assert_eq!(
        fs::read(out.join("roms/psp/Gamma (Japan).iso")).unwrap(),
        image(3)
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn one_game_one_rom_copies_bios_files_only_for_systems_it_copies_games_of() {
    use crate::select::{self, DEFAULT_PRIORITY, Exclusion, Ranking};

    let dir = temp_dir("1g1r-bios-systems");
    let input = dir.join("in");
    fs::create_dir_all(&input).unwrap();
    let snes_game = rom(4096, 80);
    let snes_bios = rom(2048, 81);
    let gba_bios = rom(1024, 82);
    fs::write(input.join("game.sfc"), &snes_game).unwrap();
    fs::write(input.join("snes bios.bin"), &snes_bios).unwrap();
    fs::write(input.join("gba bios.bin"), &gba_bios).unwrap();
    let snes = dat(&[
        game(
            "1",
            None,
            "Game (USA)",
            "",
            &[rom_xml("Game (USA).sfc", &snes_game)],
        ),
        game(
            "2",
            None,
            "[BIOS] Boot (USA)",
            r#" isbios="yes""#,
            &[rom_xml("[BIOS] Boot (USA).bin", &snes_bios)],
        ),
    ]);
    let gba = Dat::parse_str(&format!(
        r#"<?xml version="1.0"?>
<datafile>
	<header>
		<name>Nintendo - Game Boy Advance (Parent-Clone)</name>
		<homepage>No-Intro</homepage>
	</header>
	{}
	{}
</datafile>"#,
        game(
            "1",
            None,
            "[BIOS] Nintendo Game Boy Advance Boot ROM (World)",
            r#" isbios="yes""#,
            &[rom_xml(
                "[BIOS] Nintendo Game Boy Advance Boot ROM (World).gba",
                &gba_bios
            )],
        ),
        game(
            "2",
            None,
            "Quest (USA)",
            "",
            &[rom_xml("Quest (USA).gba", &rom(4, 83))]
        ),
    ))
    .unwrap();
    let d = [snes, gba];
    let index = Index::new(&d);
    let scan = crate::scan::scan(&input, |_| {}).unwrap();
    let matched = matching::match_files(&d, &index, &scan);
    let filter = Filter {
        regions: Some(vec!["USA".to_string(), "World".to_string()]),
        include: Vec::new(),
        languages: None,
    };
    let ranking = Ranking {
        order: DEFAULT_PRIORITY.to_vec(),
        regions: vec!["USA".to_string(), "World".to_string()],
        languages: Vec::new(),
    };
    let choices = select::select(&d, &matched, &filter, &ranking);
    let p = plan_1g1r(&d, &scan, &matched, &choices);
    let dests: Vec<_> = p.copies.iter().map(|c| c.dest.clone()).collect();
    assert_eq!(dests, [PathBuf::from(SNES).join("Game (USA).sfc")]);
    let reason = |dat| {
        p.excluded
            .iter()
            .find(|e| e.dat == dat && e.game == GameId(if dat == 0 { 1 } else { 0 }))
            .map(|e| e.reason.clone())
    };
    assert_eq!(reason(0), Some(Exclusion::NoStandardName));
    assert_eq!(reason(1), Some(Exclusion::NoGamesOfSystem));
    // The BIOS report lists every BIOS entry, also the one not needed,
    // with the name an emulator looks for.
    let reports = |p: &Plan, choices: Option<&[GroupChoice]>, out: &Path| {
        let existing = check_output(p, out, |_, _| {}).unwrap();
        let written = write(p, &input, out, &existing, |_| {}).unwrap();
        let all = outcomes(&d, &scan, &matched, p, Some(&written));
        write_reports(out, &input, &d, &scan, &matched, &all, choices, p, &written).unwrap();
        (
            fs::read_to_string(out.join(BIOS_REPORT)).unwrap(),
            fs::read_to_string(out.join(GAMES_REPORT)).unwrap(),
        )
    };
    let shown = |p: PathBuf| p.to_string_lossy().into_owned();
    let snes_dest = shown(Path::new("bios").join("snes").join("[BIOS] Boot (USA).bin"));
    let gba_dest = shown(Path::new("bios").join("gba").join("gba_bios.bin"));
    let header = "system,bios,status,emulator name,output,source\n";
    let (bios_csv, _) = reports(&p, Some(&choices), &dir.join("out-1g1r"));
    assert_eq!(
        bios_csv,
        format!(
            "{header}snes,[BIOS] Boot (USA),no standard name,,,snes bios.bin\n\
             gba,[BIOS] Nintendo Game Boy Advance Boot ROM (World),not needed,gba_bios.bin,,gba bios.bin\n"
        )
    );

    // `clean` keeps every BIOS.
    let p = plan_clean(&d, &scan, &matched, &Filter::default());
    assert!(
        p.copies
            .iter()
            .any(|c| c.dest == Path::new("bios").join("gba").join("gba_bios.bin"))
    );
    let (bios_csv, games_csv) = reports(&p, None, &dir.join("out-clean"));
    assert_eq!(
        bios_csv,
        format!(
            "{header}snes,[BIOS] Boot (USA),taken,,{snes_dest},snes bios.bin\n\
             gba,[BIOS] Nintendo Game Boy Advance Boot ROM (World),taken,gba_bios.bin,{gba_dest},gba bios.bin\n"
        )
    );
    // BIOS entries are not in the games report.
    assert!(!games_csv.contains("BIOS"), "{games_csv}");
    assert!(games_csv.contains("Quest (USA)"), "{games_csv}");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_game_with_nothing_copied_shows_the_version_to_look_for() {
    use crate::TrafficLight;
    use crate::select::{self, DEFAULT_PRIORITY, Ranking};

    let dir = temp_dir("1g1r-red");
    let input = dir.join("in");
    fs::create_dir_all(&input).unwrap();
    let usa = rom(4096, 70);
    fs::write(input.join("game.sfc"), &usa).unwrap();
    let d = [dat(&[game(
        "1",
        None,
        "Game (USA)",
        "",
        &[rom_xml("Game (USA).sfc", &usa)],
    )])];
    let index = Index::new(&d);
    let scan = crate::scan::scan(&input, |_| {}).unwrap();
    let matched = matching::match_files(&d, &index, &scan);
    let europe = vec!["Europe".to_string()];
    let filter = Filter {
        regions: Some(europe.clone()),
        include: Vec::new(),
        languages: None,
    };
    let ranking = Ranking {
        order: DEFAULT_PRIORITY.to_vec(),
        regions: europe,
        languages: Vec::new(),
    };
    let choices = select::select(&d, &matched, &filter, &ranking);
    let lights: Vec<_> = choices.iter().map(|c| c.light).collect();
    assert_eq!(lights, [TrafficLight::Orange, TrafficLight::Red]);

    let p = plan_1g1r(&d, &scan, &matched, &choices);
    let out = dir.join("out");
    let written = write(&p, &input, &out, &Existing::default(), |_| {}).unwrap();
    let all = outcomes(&d, &scan, &matched, &p, Some(&written));
    write_reports(
        &out,
        &input,
        &d,
        &scan,
        &matched,
        &all,
        Some(&choices),
        &p,
        &written,
    )
    .unwrap();
    let games = fs::read_to_string(out.join(GAMES_REPORT)).unwrap();
    let lines: Vec<_> = games.lines().collect();
    // No version the user allows: the parent.
    assert_eq!(
        lines[1],
        "snes,Game (USA),Game (USA),only filtered out found,,"
    );
    // The parent is USA, but the user asked for Europe.
    assert_eq!(lines[2], "snes,Filler (Europe),Filler (USA),not found,,");
    assert_eq!(lines.len(), 3);
}
