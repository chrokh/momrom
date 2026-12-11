//! Tests with synthetic ROMs and small synthetic P/C DATs.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use sha1::Digest;

use super::*;
use crate::scan::{ArchiveFormat, Hashes, Headerless, ScanOptions, UnreadFile};

/// Made-up ROM bytes.
fn rom(len: usize, seed: u8) -> Vec<u8> {
    (0..len)
        .map(|i| (i as u8).wrapping_mul(37).wrapping_add(seed))
        .collect()
}

fn hashes(data: &[u8]) -> Hashes {
    Hashes {
        size: data.len() as u64,
        crc32: crc32fast::hash(data),
        sha1: sha1::Sha1::digest(data).into(),
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A `<rom>` line for `data`. Without `sha1`, only size and CRC32 are given.
fn rom_xml(name: &str, data: &[u8], sha1: bool) -> String {
    let h = hashes(data);
    let sha1 = if sha1 {
        format!(r#" sha1="{}""#, hex(&h.sha1))
    } else {
        String::new()
    };
    format!(
        r#"<rom name="{name}" size="{}" crc="{:08x}"{sha1}/>"#,
        h.size, h.crc32
    )
}

fn game_xml(id: &str, clone_of: Option<&str>, name: &str, extra: &str, roms: &[String]) -> String {
    let clone = clone_of
        .map(|c| format!(r#" cloneofid="{c}""#))
        .unwrap_or_default();
    format!(
        r#"<game name="{name}" id="{id}"{clone}{extra}><description>{name}</description>{}</game>"#,
        roms.join("")
    )
}

/// A DAT with `games`, followed by a parent/clone pair that no test file
/// matches (a DAT without clones is rejected).
fn dat(system: &str, games: &[String]) -> Dat {
    let filler = rom(3, 255);
    let mut games = games.to_vec();
    games.push(game_xml(
        "9998",
        None,
        "Filler (USA)",
        "",
        &[rom_xml("f.bin", &filler, true)],
    ));
    games.push(game_xml(
        "9999",
        Some("9998"),
        "Filler (Europe)",
        "",
        &[rom_xml("f.bin", &filler, true)],
    ));
    Dat::parse_str(&format!(
        r#"<?xml version="1.0"?>
<datafile>
	<header>
		<name>{system} (Parent-Clone)</name>
		<homepage>No-Intro</homepage>
	</header>
	{}
</datafile>"#,
        games.join("\n")
    ))
    .unwrap()
}

fn loose(path: &str, data: &[u8]) -> ScannedFile {
    ScannedFile {
        source: Source::Loose {
            path: PathBuf::from(path),
        },
        hashes: hashes(data),
        headerless: Vec::new(),
        container: None,
    }
}

fn archived(archive: &str, entry: &str, data: &[u8]) -> ScannedFile {
    ScannedFile {
        source: Source::Archived {
            archive: PathBuf::from(archive),
            format: ArchiveFormat::Zip,
            entry: entry.to_string(),
        },
        ..loose("", data)
    }
}

fn run(dats: &[Dat], files: Vec<ScannedFile>) -> MatchReport {
    let report = ScanReport {
        files,
        ..ScanReport::default()
    };
    match_files(dats, &Index::new(dats), &report)
}

const SNES: &str = "Nintendo - Super Nintendo Entertainment System";
const NES: &str = "Nintendo - Nintendo Entertainment System";
const MEGA_DRIVE: &str = "Sega - Mega Drive - Genesis";

#[test]
fn verifies_by_sha1_and_reports_unknown_files() {
    let usa = rom(4096, 1);
    let eur = rom(4096, 2);
    let d = dat(
        SNES,
        &[
            game_xml(
                "1",
                None,
                "Space Game (USA)",
                "",
                &[rom_xml("a.sfc", &usa, true)],
            ),
            game_xml(
                "2",
                Some("1"),
                "Space Game (Europe)",
                "",
                &[rom_xml("b.sfc", &eur, true)],
            ),
        ],
    );
    let other = rom(4096, 3);
    let r = run(
        &[d],
        vec![loose("in/usa.sfc", &usa), loose("in/notes.sfc", &other)],
    );
    assert_eq!(r.games.len(), 1);
    assert_eq!(r.games[0].game, GameId(0));
    assert!(r.games[0].missing_variants.is_empty());
    assert_eq!(r.games[0].roms[0].chosen.file, FileId(0));
    assert_eq!(r.games[0].roms[0].chosen.header, None);
    assert_eq!(r.unknown.len(), 1);
    assert_eq!(r.unknown[0].source.file_name(), "notes.sfc");
}

#[test]
fn same_crc_and_size_but_other_sha1_is_not_verified() {
    let data = rom(1024, 1);
    let d = dat(
        SNES,
        &[game_xml(
            "1",
            None,
            "Game (USA)",
            "",
            &[rom_xml("a.sfc", &data, true)],
        )],
    );
    let mut fake = loose("in/fake.sfc", &data);
    fake.hashes.sha1 = [0; 20];
    let r = run(&[d], vec![fake]);
    assert!(r.games.is_empty());
    assert_eq!(r.unknown.len(), 1);
}

#[test]
fn verifies_by_crc32_and_size_when_the_dat_has_no_sha1() {
    let data = rom(2048, 4);
    let d = dat(
        SNES,
        &[game_xml(
            "1",
            None,
            "Game (USA)",
            "",
            &[rom_xml("a.sfc", &data, false)],
        )],
    );
    let r = run(&[d], vec![loose("in/a.sfc", &data)]);
    assert_eq!(r.games.len(), 1);
    assert!(r.unknown.is_empty());
}

#[test]
fn matches_files_with_a_copier_header() {
    let data = rom(8192, 5);
    let mut headered = vec![0u8; 512];
    headered.extend(&data);
    let d = dat(
        SNES,
        &[game_xml(
            "1",
            None,
            "Game (USA)",
            "",
            &[rom_xml("a.sfc", &data, true)],
        )],
    );
    let mut f = loose("in/a.smc", &headered);
    f.headerless = vec![Headerless {
        header: HeaderKind::SnesCopier,
        hashes: hashes(&data),
    }];
    let r = run(&[d], vec![f]);
    assert_eq!(r.games.len(), 1);
    assert_eq!(
        r.games[0].roms[0].chosen.header,
        Some(HeaderKind::SnesCopier)
    );
}

#[test]
fn a_header_lookalike_still_matches_on_the_whole_file() {
    // A ROM whose size triggers the SNES rule, but which has no header.
    let data = rom(1024 + 512, 6);
    let d = dat(
        SNES,
        &[game_xml(
            "1",
            None,
            "Game (USA)",
            "",
            &[rom_xml("a.sfc", &data, true)],
        )],
    );
    let mut f = loose("in/a.sfc", &data);
    f.headerless = vec![Headerless {
        header: HeaderKind::SnesCopier,
        hashes: hashes(&data[512..]),
    }];
    let r = run(&[d], vec![f]);
    assert_eq!(r.games[0].roms[0].chosen.header, None);
}

#[test]
fn prefers_loose_file_over_archived_duplicate() {
    let data = rom(1024, 7);
    let d = dat(
        SNES,
        &[game_xml(
            "1",
            None,
            "Game (USA)",
            "",
            &[rom_xml("a.sfc", &data, true)],
        )],
    );
    let r = run(
        &[d],
        vec![
            archived("in/a.zip", "a.sfc", &data),
            loose("in/some/very/deep/folder/a.sfc", &data),
            loose("in/b/a.sfc", &data),
        ],
    );
    let m = &r.games[0].roms[0];
    assert_eq!(m.chosen.file, FileId(2));
    let dups: Vec<_> = m.duplicates.iter().map(|f| f.file).collect();
    assert_eq!(dups, [FileId(1), FileId(0)]);
    assert_eq!(r.duplicate_count(), 2);
    assert!(r.unknown.is_empty());
}

#[test]
fn prefers_exact_file_over_headered_duplicate() {
    let data = rom(2048, 8);
    let mut headered = b"NES\x1a".to_vec();
    headered.extend([0u8; 12]);
    headered.extend(&data);
    let d = dat(
        NES,
        &[game_xml(
            "1",
            None,
            "Game (USA)",
            "",
            &[rom_xml("a.nes", &data, true)],
        )],
    );
    let mut h = loose("in/a.nes", &headered);
    h.headerless = vec![Headerless {
        header: HeaderKind::Ines,
        hashes: hashes(&data),
    }];
    let r = run(&[d], vec![h, loose("in/long/folder/name/b.nes", &data)]);
    let m = &r.games[0].roms[0];
    assert_eq!(m.chosen.file, FileId(1));
    assert_eq!(m.duplicates[0].header, Some(HeaderKind::Ines));
}

#[test]
fn duplicate_choice_does_not_depend_on_scan_order() {
    let data = rom(1024, 9);
    let d = [dat(
        SNES,
        &[game_xml(
            "1",
            None,
            "Game (USA)",
            "",
            &[rom_xml("a.sfc", &data, true)],
        )],
    )];
    let a = run(
        &d,
        vec![loose("in/x/a.sfc", &data), loose("in/y/a.sfc", &data)],
    );
    let b = run(
        &d,
        vec![loose("in/y/a.sfc", &data), loose("in/x/a.sfc", &data)],
    );
    assert_eq!(a.games[0].roms[0].chosen.file, FileId(0));
    assert_eq!(b.games[0].roms[0].chosen.file, FileId(1));
}

#[test]
fn bios_is_its_own_category() {
    let bios = rom(512, 10);
    let game = rom(1024, 11);
    let d = dat(
        SNES,
        &[
            game_xml(
                "1",
                None,
                "[BIOS] Add-On (Japan)",
                r#" isbios="yes""#,
                &[rom_xml("b.bin", &bios, true)],
            ),
            game_xml(
                "2",
                None,
                "Game (Japan)",
                "",
                &[rom_xml("g.sfc", &game, true)],
            ),
        ],
    );
    let r = run(
        &[d],
        vec![loose("in/b.bin", &bios), loose("in/g.sfc", &game)],
    );
    assert_eq!(r.bios.len(), 1);
    assert_eq!(r.bios[0].game, GameId(0));
    assert_eq!(r.games.len(), 1);
    assert_eq!(r.games[0].game, GameId(1));
    assert_eq!(r.all().count(), 2);
}

#[test]
fn games_with_several_roms_list_the_variants_not_found() {
    let a = rom(1024, 12);
    let b = rom(1024, 13);
    let d = dat(
        SNES,
        &[game_xml(
            "1",
            None,
            "Game (USA)",
            "",
            &[rom_xml("a.bin", &a, true), rom_xml("b.bin", &b, true)],
        )],
    );
    let r = run(&[d], vec![loose("in/a.bin", &a)]);
    assert_eq!(r.games[0].missing_variants, [1]);
}

#[test]
fn one_file_can_verify_the_same_rom_in_several_dats() {
    let data = rom(1024, 14);
    let gb = dat(
        "Nintendo - Game Boy",
        &[game_xml(
            "1",
            None,
            "Game (World)",
            "",
            &[rom_xml("a.gb", &data, true)],
        )],
    );
    let gbc = dat(
        "Nintendo - Game Boy Color",
        &[game_xml(
            "1",
            None,
            "Game (World)",
            "",
            &[rom_xml("a.gb", &data, true)],
        )],
    );
    let r = run(&[gb, gbc], vec![loose("in/a.gb", &data)]);
    let dats: Vec<_> = r.games.iter().map(|g| g.dat).collect();
    assert_eq!(dats, [0, 1]);
}

#[test]
fn smd_files_match_on_their_de_interleaved_hashes() {
    let data = rom(16384 * 2, 2);
    let d = dat(
        MEGA_DRIVE,
        &[game_xml(
            "1",
            None,
            "Game (USA)",
            "",
            &[rom_xml("Game (USA).md", &data, true)],
        )],
    );
    // What the scanner reports for an .smd holding `data`; the whole-file
    // hashes do not matter here.
    let mut smd = loose("in/a.smd", &rom(16384 * 2 + 512, 3));
    smd.headerless = vec![
        Headerless {
            header: HeaderKind::SnesCopier,
            hashes: hashes(&rom(16384 * 2, 4)),
        },
        Headerless {
            header: HeaderKind::Smd,
            hashes: hashes(&data),
        },
    ];
    let r = run(&[d], vec![smd]);
    assert!(r.unknown.is_empty());
    assert_eq!(r.games[0].roms[0].chosen.header, Some(HeaderKind::Smd));
}

#[test]
fn unread_files_are_unknown() {
    let d = dat(
        SNES,
        &[game_xml(
            "1",
            None,
            "Game (USA)",
            "",
            &[rom_xml("a.sfc", &rom(1024, 1), true)],
        )],
    );
    let report = ScanReport {
        files: vec![loose("in/b.sfc", &rom(1024, 2))],
        unread: vec![UnreadFile {
            source: Source::Loose {
                path: PathBuf::from("in/movie.mkv"),
            },
            size: 99,
            crc32: None,
        }],
        ..ScanReport::default()
    };
    let r = match_files(
        std::slice::from_ref(&d),
        &Index::new(std::slice::from_ref(&d)),
        &report,
    );
    assert_eq!(r.unknown.len(), 2);
    assert!(r.unknown[0].read);
    assert!(!r.unknown[1].read);
}

#[test]
fn candidate_test_allows_matches_and_headers() {
    let data = rom(4096, 15);
    let h = hashes(&data);
    let d = [dat(
        SNES,
        &[game_xml(
            "1",
            None,
            "Game (USA)",
            "",
            &[rom_xml("a.sfc", &data, true)],
        )],
    )];
    let index = Index::new(&d);
    assert!(index.could_match(4096, Some(h.crc32)));
    assert!(!index.could_match(4096, Some(h.crc32 ^ 1)));
    assert!(index.could_match(4096, None));
    assert!(!index.could_match(5000, None));
    // With a copier header the stored CRC32 is of the whole file.
    assert!(index.could_match(4096 + 512, Some(12345)));
    assert!(index.could_match(4096 + 16, Some(12345)));
    // An .smd header is 512 bytes, so sizes are judged like the SNES rule.
    assert!(!index.could_match(16384 + 512, Some(1)));

    // Nintendo 64 files can be in another byte order, which changes the
    // stored CRC32, so only the size can rule them out.
    let n64 = [dat(
        "Nintendo - Nintendo 64 (BigEndian) (Parent-Clone)",
        &[game_xml(
            "1",
            None,
            "Game (USA)",
            "",
            &[rom_xml("a.z64", &data, true)],
        )],
    )];
    let index = Index::new(&n64);
    assert!(index.could_match(4096, Some(h.crc32 ^ 1)));
    assert!(!index.could_match(8192, Some(1)));
}

// --- Together with the scanner ---------------------------------------------

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("momrom-match-{}-{name}", std::process::id()));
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

#[test]
fn scanner_skips_archive_entries_that_cannot_match() {
    let dir = temp_dir("fast-path");
    let game = rom(4096, 20);
    let snes = rom(8192, 21);
    let mut headered = vec![0u8; 512];
    headered.extend(&snes);
    let junk = rom(4096, 22);
    write_zip(
        &dir.join("mixed.zip"),
        &[
            ("Game (USA).sfc", &game),
            ("readme.txt", &junk),
            ("Other (USA).smc", &headered),
        ],
    );
    write_7z(&dir.join("junk.7z"), &[("a.txt", &junk)]);
    write_7z(
        &dir.join("game.7z"),
        &[("Game (USA).sfc", &game), ("b.txt", &junk)],
    );
    fs::write(dir.join("notes.txt"), b"hello").unwrap();

    let d = [dat(
        SNES,
        &[
            game_xml(
                "1",
                None,
                "Game (USA)",
                "",
                &[rom_xml("a.sfc", &game, true)],
            ),
            game_xml(
                "2",
                None,
                "Other (USA)",
                "",
                &[rom_xml("b.sfc", &snes, true)],
            ),
        ],
    )];
    let index = Index::new(&d);
    let could = |size, crc| index.could_match(size, crc);
    let options = ScanOptions {
        threads: 2,
        candidate: Some(&could),
    };
    let scan = crate::scan::scan_with(&dir, &options, |_| {}).unwrap();
    let read: Vec<_> = scan.files.iter().map(|f| f.source.file_name()).collect();
    assert_eq!(
        read,
        ["Game (USA).sfc", "Game (USA).sfc", "Other (USA).smc"]
    );
    let unread: Vec<_> = scan.unread.iter().map(|f| f.source.file_name()).collect();
    assert_eq!(unread, ["b.txt", "a.txt", "readme.txt", "notes.txt"]);
    assert!(scan.problems.is_empty());

    let r = match_files(&d, &index, &scan);
    assert_eq!(r.games.len(), 2);
    assert_eq!(r.duplicate_count(), 1);
    assert_eq!(r.unknown.len(), 4);
}
