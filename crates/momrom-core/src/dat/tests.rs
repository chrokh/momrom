//! Tests with small synthetic DATs. No real DAT content is used.

use super::*;

const HEADER_SNES: &str = r#"<header>
		<id>49</id>
		<name>Nintendo - Super Nintendo Entertainment System</name>
		<description>Nintendo - Super Nintendo Entertainment System</description>
		<version>20260101-000000</version>
		<homepage>No-Intro</homepage>
		<url>https://www.no-intro.org</url>
	</header>"#;

fn dat_xml(header: &str, games: &str) -> String {
    format!(
        r#"<?xml version="1.0"?>
<!DOCTYPE datafile PUBLIC "-//Logiqx//DTD ROM Management Datafile//EN" "http://www.logiqx.com/Dats/datafile.dtd">
<datafile>
	{header}
	{games}
</datafile>
"#
    )
}

fn game(id: &str, clone_of: Option<&str>, name: &str) -> String {
    let clone = clone_of
        .map(|c| format!(r#" cloneofid="{c}""#))
        .unwrap_or_default();
    format!(
        r#"<game name="{name}" id="{id}"{clone}>
		<description>{name}</description>
		<rom name="{name}.sfc" size="1024" crc="0badf00d" sha1="0123456789abcdef0123456789abcdef01234567" status="verified"/>
	</game>"#
    )
}

fn names(dat: &Dat, group: &Group) -> Vec<String> {
    group
        .members
        .iter()
        .map(|&id| dat.game(id).name.clone())
        .collect()
}

#[test]
fn parses_a_parent_clone_dat() {
    let games = [
        game("0001", None, "Space Game (USA)"),
        game("0002", Some("0001"), "Space Game (Europe)"),
        game("0003", Some("0001"), "Space Game (Japan) (Rev 1)"),
        game("0004", None, "Other Game (Japan)"),
    ]
    .join("\n");
    let dat = Dat::parse_str(&dat_xml(HEADER_SNES, &games)).unwrap();

    assert_eq!(dat.system, System::Snes);
    assert_eq!(dat.version.as_deref(), Some("20260101-000000"));
    assert_eq!(dat.games.len(), 4);
    assert_eq!(dat.groups.len(), 2);
    assert_eq!(
        names(&dat, &dat.groups[0]),
        [
            "Space Game (USA)",
            "Space Game (Europe)",
            "Space Game (Japan) (Rev 1)"
        ]
    );
    assert_eq!(names(&dat, &dat.groups[1]), ["Other Game (Japan)"]);
    assert!(dat.warnings.is_empty());

    let rom = &dat.games[0].roms[0];
    assert_eq!(rom.size, 1024);
    assert_eq!(rom.crc32, Some(0x0bad_f00d));
    assert_eq!(rom.sha1.unwrap()[0], 0x01);
    assert_eq!(rom.status, DumpStatus::Verified);
}

#[test]
fn clone_listed_before_its_parent_is_grouped_correctly() {
    let games = [
        game("0002", Some("0001"), "Space Game (Europe)"),
        game("0001", None, "Space Game (USA)"),
    ]
    .join("\n");
    let dat = Dat::parse_str(&dat_xml(HEADER_SNES, &games)).unwrap();
    assert_eq!(dat.groups.len(), 1);
    assert_eq!(dat.game(dat.groups[0].parent).name, "Space Game (USA)");
    assert_eq!(dat.groups[0].members.len(), 2);
}

#[test]
fn supports_cloneof_by_name() {
    let games = r#"
	<game name="Space Game (USA)"><rom name="a.sfc" size="1" crc="00000001"/></game>
	<game name="Space Game (Europe)" cloneof="Space Game (USA)"><rom name="b.sfc" size="1" crc="00000002"/></game>"#;
    let dat = Dat::parse_str(&dat_xml(HEADER_SNES, games)).unwrap();
    assert_eq!(dat.groups.len(), 1);
}

#[test]
fn rejects_dat_without_parent_clone_info() {
    let games = [
        game("0001", None, "Space Game (USA)"),
        game("0002", None, "Space Game (Europe)"),
    ]
    .join("\n");
    let err = Dat::parse_str(&dat_xml(HEADER_SNES, &games)).unwrap_err();
    assert!(matches!(
        err,
        DatError::NotParentClone {
            system: System::Snes
        }
    ));
    assert!(err.to_string().contains(NO_INTRO_DOWNLOAD_URL));
}

#[test]
fn a_parent_clone_dat_with_no_clones_is_accepted() {
    // A small system can have only parents; the name says it is the P/C set.
    let header = HEADER_SNES.replace(
        "<name>Nintendo - Super Nintendo Entertainment System</name>",
        "<name>Nintendo - Super Nintendo Entertainment System (Parent-Clone)</name>",
    );
    let games = [
        game("0001", None, "Space Game (USA)"),
        game("0002", None, "Ball Game (USA)"),
    ]
    .join("\n");
    let dat = Dat::parse_str(&dat_xml(&header, &games)).unwrap();
    assert_eq!(dat.system, System::Snes);
    assert_eq!(dat.groups.len(), 2);
}

#[test]
fn accepts_every_form_of_a_dat() {
    for (name, system, form) in [
        (
            "Nintendo - Nintendo Entertainment System (Headerless) (Parent-Clone)",
            System::Nes,
            DatForm::Plain,
        ),
        (
            "Nintendo - Nintendo Entertainment System (Headered) (Parent-Clone)",
            System::Nes,
            DatForm::Headered,
        ),
        (
            "Nintendo - Nintendo 64 (BigEndian) (Parent-Clone)",
            System::Nintendo64,
            DatForm::Plain,
        ),
        (
            "Nintendo - Nintendo 64 (ByteSwapped) (Parent-Clone)",
            System::Nintendo64,
            DatForm::ByteSwapped,
        ),
        (
            "Nintendo - Nintendo DS (Decrypted) (Parent-Clone)",
            System::NintendoDs,
            DatForm::Plain,
        ),
        (
            "Nintendo - Nintendo DS (Encrypted) (Parent-Clone)",
            System::NintendoDs,
            DatForm::Encrypted,
        ),
    ] {
        let header = format!(
            r#"<header>
		<name>{name}</name>
		<homepage>No-Intro</homepage>
	</header>"#
        );
        let games = game("0001", None, "Space Game (USA)")
            + &game("0002", Some("0001"), "Space Game (Europe)");
        let dat = Dat::parse_str(&dat_xml(&header, &games)).unwrap();
        assert_eq!((dat.system, dat.form), (system, form), "{name}");
    }
}

#[test]
fn rejects_non_no_intro_dat() {
    let header = r#"<header>
		<name>Nintendo - Super Nintendo Entertainment System</name>
		<homepage>Some Other Group</homepage>
	</header>"#;
    let games = game("0001", None, "Space Game (USA)");
    let err = Dat::parse_str(&dat_xml(header, &games)).unwrap_err();
    assert!(matches!(err, DatError::NotNoIntro));
}

#[test]
fn rejects_unsupported_system() {
    let header = r#"<header>
		<name>Atari - Lynx</name>
		<homepage>No-Intro</homepage>
	</header>"#;
    let games = game("0001", None, "Space Game (USA)");
    let err = Dat::parse_str(&dat_xml(header, &games)).unwrap_err();
    assert!(matches!(err, DatError::UnsupportedSystem { .. }));
}

#[test]
fn rejects_non_logiqx_xml() {
    let err = Dat::parse_str("<html><body>hello</body></html>").unwrap_err();
    assert!(matches!(err, DatError::NotLogiqx));
}

#[test]
fn rejects_clrmamepro_text_dat() {
    let err = Dat::parse_str("clrmamepro (\n\tname \"Something\"\n)\n").unwrap_err();
    assert!(matches!(err, DatError::NotLogiqx | DatError::Xml(_)));
    // Game DATs must be XML, also from No-Intro or Redump; only Redump's
    // BIOS DATs are read in the text format.
    let text = |name: &str, author: &str| {
        format!(
            "clrmamepro (\n\tname \"{name}\"\n\tauthor \"{author}\"\n)\ngame (\n\tname \"a\"\n\tcloneof \"b\"\n\trom ( name a.bin size 1 crc 00000000 )\n)\n"
        )
    };
    for (name, author) in [
        (
            "Nintendo - Super Nintendo Entertainment System (Parent-Clone)",
            "No-Intro",
        ),
        ("Sony - PlayStation", "redump.org"),
        ("Sony - PlayStation - BIOS Images", "someone else"),
    ] {
        let err = Dat::parse_str(&text(name, author)).unwrap_err();
        assert!(
            matches!(err, DatError::NotLogiqx | DatError::NotNoIntro),
            "{name}: {err}"
        );
    }
    let bios = Dat::parse_str(&text("Sony - PlayStation - BIOS Images", "redump.org")).unwrap();
    assert!(bios.bios_only && bios.games[0].is_bios);
}

#[test]
fn every_system_with_a_bios_dat_reads_it() {
    let text = |name: &str| {
        format!(
            "clrmamepro (\n\tname \"{name} - BIOS Images\"\n\tauthor \"redump.org\"\n)\ngame (\n\tname \"a\"\n\trom ( name a.bin size 1 crc 00000000 )\n)\n"
        )
    };
    let with_bios: Vec<_> = System::ALL
        .into_iter()
        .filter(|s| s.has_bios_dat())
        .collect();
    assert_eq!(
        with_bios,
        [System::PlayStation, System::PlayStation2, System::GameCube]
    );
    for system in with_bios {
        let dat = Dat::parse_str(&text(system.dat_name())).unwrap();
        assert_eq!(dat.system, system);
        assert!(dat.bios_only && dat.with_bios_dat && dat.games[0].is_bios);
    }
}

#[test]
fn rejects_empty_dat() {
    let err = Dat::parse_str(&dat_xml(HEADER_SNES, "")).unwrap_err();
    assert!(matches!(err, DatError::Empty));
}

#[test]
fn dangling_parent_becomes_its_own_group_with_warning() {
    let games = [
        game("0001", None, "Space Game (USA)"),
        game("0002", Some("9999"), "Lost Game (Europe)"),
    ]
    .join("\n");
    let dat = Dat::parse_str(&dat_xml(HEADER_SNES, &games)).unwrap();
    assert_eq!(dat.groups.len(), 2);
    assert!(matches!(
        dat.warnings.as_slice(),
        [DatWarning::MissingParent { .. }]
    ));
}

#[test]
fn clones_sharing_a_missing_parent_are_grouped_together() {
    let games = [
        game("0001", None, "Other Game (USA)"),
        game("0002", Some("9999"), "Lost Game (Europe) (Proto) (Level 1)"),
        game("0003", Some("9999"), "Lost Game (Europe) (Proto) (Level 2)"),
        game("0004", Some("9999"), "Lost Game (Europe) (Proto) (Level 3)"),
    ]
    .join("\n");
    let dat = Dat::parse_str(&dat_xml(HEADER_SNES, &games)).unwrap();
    assert_eq!(dat.groups.len(), 2);
    assert_eq!(
        names(&dat, &dat.groups[1]),
        [
            "Lost Game (Europe) (Proto) (Level 1)",
            "Lost Game (Europe) (Proto) (Level 2)",
            "Lost Game (Europe) (Proto) (Level 3)",
        ]
    );
    match dat.warnings.as_slice() {
        [DatWarning::MissingParent { reference, games }] => {
            assert_eq!(reference, "9999");
            assert_eq!(games.len(), 3);
        }
        other => panic!("unexpected warnings: {other:?}"),
    }
}

#[test]
fn clone_of_clone_resolves_to_root_parent() {
    let games = [
        game("0001", None, "Space Game (USA)"),
        game("0002", Some("0001"), "Space Game (Europe)"),
        game("0003", Some("0002"), "Space Game (Germany)"),
    ]
    .join("\n");
    let dat = Dat::parse_str(&dat_xml(HEADER_SNES, &games)).unwrap();
    assert_eq!(dat.groups.len(), 1);
    assert_eq!(dat.games[2].parent, Some(GameId(0)));
}

#[test]
fn parent_cycle_is_broken_with_warning() {
    let games = [
        game("0001", None, "Anchor (USA)"),
        game("0002", Some("0003"), "Loop A (USA)"),
        game("0003", Some("0002"), "Loop B (USA)"),
    ]
    .join("\n");
    let dat = Dat::parse_str(&dat_xml(HEADER_SNES, &games)).unwrap();
    assert!(
        dat.warnings
            .iter()
            .any(|w| matches!(w, DatWarning::ParentCycle { .. }))
    );
    let total: usize = dat.groups.iter().map(|g| g.members.len()).sum();
    assert_eq!(total, dat.games.len(), "every game is in exactly one group");
}

#[test]
fn bios_is_detected_from_attribute_or_prefix() {
    let games = r#"
	<game name="[BIOS] Boot ROM (World)" id="0001" isbios="yes"><rom name="a.bin" size="1" crc="00000001"/></game>
	<game name="[BIOS] Other Boot (Japan)" id="0002"><rom name="b.bin" size="1" crc="00000002"/></game>
	<game name="Space Game (USA)" id="0003"><rom name="c.sfc" size="1" crc="00000003"/></game>
	<game name="Space Game (Europe)" id="0004" cloneofid="0003"><rom name="d.sfc" size="1" crc="00000004"/></game>"#;
    let dat = Dat::parse_str(&dat_xml(HEADER_SNES, games)).unwrap();
    assert!(dat.games[0].is_bios);
    assert!(dat.games[1].is_bios);
    assert!(!dat.games[2].is_bios);
}

#[test]
fn escaped_names_and_category_are_read() {
    let games = r#"
	<game name="Tom &amp; Friends (USA)" id="0001">
		<category>Games</category>
		<rom name="Tom &amp; Friends (USA).sfc" size="1" crc="00000001"/>
	</game>
	<game name="Tom &amp; Friends (Europe)" id="0002" cloneofid="0001">
		<rom name="x.sfc" size="1" crc="00000002" status="baddump"/>
	</game>"#;
    let dat = Dat::parse_str(&dat_xml(HEADER_SNES, games)).unwrap();
    assert_eq!(dat.games[0].name, "Tom & Friends (USA)");
    assert_eq!(dat.games[0].tags.title, "Tom & Friends");
    assert_eq!(dat.games[0].category.as_deref(), Some("Games"));
    assert!(dat.games[1].is_bad_dump());
}

#[test]
fn bare_ampersands_are_accepted_like_other_tools_do() {
    let header = r#"<header>
		<name>Nintendo - Super Nintendo Entertainment System</name>
		<author>Someone & Others</author>
		<homepage>No-Intro</homepage>
		<url>https://www.no-intro.org/?a=1&b=2</url>
	</header>"#;
    let games = r#"
	<game name="Tom & Friends (USA)" id="0001"><rom name="a.sfc" size="1" crc="00000001"/></game>
	<game name="Tom &amp; Friends (Europe)" id="0002" cloneofid="0001"><rom name="b.sfc" size="1" crc="00000002"/></game>"#;
    let dat = Dat::parse_str(&dat_xml(header, games)).unwrap();
    assert_eq!(dat.games[0].name, "Tom & Friends (USA)");
    assert_eq!(dat.games[1].name, "Tom & Friends (Europe)");
}

#[test]
fn invalid_rom_hash_is_an_error() {
    let games = r#"
	<game name="A (USA)" id="0001"><rom name="a.sfc" size="1" crc="nothex!!"/></game>
	<game name="A (Europe)" id="0002" cloneofid="0001"><rom name="b.sfc" size="1" crc="00000002"/></game>"#;
    let err = Dat::parse_str(&dat_xml(HEADER_SNES, games)).unwrap_err();
    assert!(matches!(err, DatError::InvalidRom { .. }));
}

mod loading {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("momrom-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn snes_dat() -> String {
        let games = [
            game("0001", None, "Space Game (USA)"),
            game("0002", Some("0001"), "Space Game (Europe)"),
        ]
        .join("\n");
        dat_xml(HEADER_SNES, &games)
    }

    #[test]
    fn loads_single_file_and_folder() {
        let dir = temp_dir("load");
        let file = dir.join("snes.xml");
        fs::write(&file, snes_dat()).unwrap();
        fs::write(dir.join("readme.txt"), "ignored").unwrap();

        let from_file = load(&file).unwrap().dats;
        assert_eq!(from_file.len(), 1);
        assert_eq!(from_file[0].source.as_deref(), Some(file.as_path()));

        let from_dir = load(&dir).unwrap().dats;
        assert_eq!(from_dir.len(), 1);
        assert_eq!(from_dir[0].system, System::Snes);
        fs::remove_dir_all(&dir).unwrap();
    }

    fn unsupported_dat() -> String {
        let header = r#"<header><name>Atari - Lynx (Parent-Clone)</name><homepage>No-Intro</homepage></header>"#;
        dat_xml(header, &game("0001", None, "Space Game (USA)"))
    }

    #[test]
    fn folder_skips_dats_that_are_not_for_momrom() {
        let dir = temp_dir("skip");
        fs::write(dir.join("snes.dat"), snes_dat()).unwrap();
        fs::write(dir.join("vb.dat"), unsupported_dat()).unwrap();
        fs::write(dir.join("notes.xml"), "<html></html>").unwrap();
        fs::write(
            dir.join("broken.dat"),
            "<datafile><header><name>Broken</wrong></header></datafile>",
        )
        .unwrap();

        let loaded = load(&dir).unwrap();
        assert_eq!(loaded.dats.len(), 1);
        assert_eq!(loaded.skipped.len(), 3);
        assert!(
            loaded
                .skipped
                .iter()
                .any(|s| matches!(s.reason, DatError::Xml(_)))
        );
        assert!(
            loaded
                .skipped
                .iter()
                .any(|s| matches!(s.reason, DatError::UnsupportedSystem { .. }))
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn single_unsupported_file_is_an_error() {
        let dir = temp_dir("single-unsupported");
        let file = dir.join("vb.dat");
        fs::write(&file, unsupported_dat()).unwrap();
        assert!(load(&file).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn folder_with_only_unsupported_dats_is_an_error() {
        let dir = temp_dir("only-unsupported");
        fs::write(dir.join("vb.dat"), unsupported_dat()).unwrap();
        assert!(matches!(load(&dir), Err(DatError::NoDatsFound { .. })));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn standard_dat_for_supported_system_in_folder_is_still_an_error() {
        let dir = temp_dir("standard-in-folder");
        let games = [
            game("0001", None, "Space Game (USA)"),
            game("0002", None, "Space Game (Europe)"),
        ]
        .join("\n");
        fs::write(dir.join("snes.dat"), dat_xml(HEADER_SNES, &games)).unwrap();
        let err = load(&dir).unwrap_err();
        assert!(err.to_string().contains("P/C XML"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn folder_with_two_dats_for_one_system_is_an_error() {
        let dir = temp_dir("dupe");
        fs::write(dir.join("a.dat"), snes_dat()).unwrap();
        fs::write(dir.join("b.dat"), snes_dat()).unwrap();
        let err = load(&dir).unwrap_err();
        assert!(matches!(err, DatError::DuplicateSystem { .. }));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_two_ds_dats_are_read_together_in_either_order() {
        let dir = temp_dir("nds-forms");
        let ds = |form: &str, sha1: &str, extra: &str| {
            let header = format!(
                "<header><name>Nintendo - Nintendo DS ({form}) (Parent-Clone)</name><homepage>No-Intro</homepage></header>"
            );
            let rom = |name: &str, sha1: &str| {
                format!(
                    r#"<game name="{name}" id="{name}"><description>{name}</description><rom name="{name}.nds" size="1024" crc="0badf00d" sha1="{sha1}"/></game>"#
                )
            };
            let games = rom("Space Game (Europe)", sha1)
                + &rom("Moon Game (Europe)", &"1".repeat(40))
                + extra;
            dat_xml(
                &header,
                &format!(
                    r#"{games}<game name="Clone (Japan)" id="c" cloneofid="Moon Game (Europe)"><rom name="c.nds" size="1" crc="00000001"/></game>"#
                ),
            )
        };
        // The encrypted DAT sorts first, and has a game the other lacks.
        fs::write(
            dir.join("a-encrypted.dat"),
            ds(
                "Encrypted",
                &"e".repeat(40),
                r#"<game name="Star Game (Japan)" id="s" cloneofid="Moon Game (Europe)"><rom name="s.nds" size="2" crc="00000002"/></game>"#,
            ),
        )
        .unwrap();
        fs::write(
            dir.join("b-decrypted.dat"),
            ds("Decrypted", &"d".repeat(40), ""),
        )
        .unwrap();
        let dats = load(&dir).unwrap().dats;
        assert_eq!(dats.len(), 1);
        let dat = &dats[0];
        assert_eq!(dat.form, DatForm::DecryptedAndEncrypted);
        // Both files are named, the decrypted one first.
        assert_eq!(
            dat.source.as_deref(),
            Some(dir.join("b-decrypted.dat").as_path())
        );
        assert_eq!(dat.also_read, [dir.join("a-encrypted.dat")]);
        let space = &dat.games[0];
        assert_eq!(space.roms.len(), 2);
        assert_eq!(space.roms[0].sha1, Some([0xdd; 20]));
        assert_eq!(space.roms[1].sha1, Some([0xee; 20]));
        assert_eq!(space.roms[1].other_form_of, Some(0));
        // The same in both: not added twice.
        assert_eq!(dat.games[1].roms.len(), 1);
        // A game only one DAT has joins its parent's group.
        let star = dat
            .games
            .iter()
            .position(|g| g.name == "Star Game (Japan)")
            .unwrap();
        assert_eq!(dat.games[star].parent, Some(GameId(1)));
        assert!(
            dat.groups
                .iter()
                .any(|g| g.parent == GameId(1) && g.members.contains(&GameId(star)))
        );
        // A third DS DAT is still refused.
        fs::write(
            dir.join("c-decrypted.dat"),
            ds("Decrypted", &"d".repeat(40), ""),
        )
        .unwrap();
        assert!(matches!(load(&dir), Err(DatError::DuplicateSystem { .. })));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn empty_folder_is_an_error() {
        let dir = temp_dir("empty");
        let err = load(&dir).unwrap_err();
        assert!(matches!(err, DatError::NoDatsFound { .. }));
        fs::remove_dir_all(&dir).unwrap();
    }

    fn headed(name: &str) -> String {
        let header = format!("<header><name>{name}</name><homepage>No-Intro</homepage></header>");
        let games = game("0001", None, "Space Game (USA)")
            + &game("0002", Some("0001"), "Space Game (Europe)");
        dat_xml(&header, &games)
    }

    fn write_zip(path: &Path, entries: &[(&str, String)]) {
        use std::io::Write;
        let mut zip = zip::ZipWriter::new(fs::File::create(path).unwrap());
        for (name, text) in entries {
            zip.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
    }

    #[test]
    fn reads_a_daily_pack_and_takes_one_form_per_system() {
        let dir = temp_dir("pack");
        let nes = "Nintendo - Nintendo Entertainment System";
        let n64 = "Nintendo - Nintendo 64";
        write_zip(
            &dir.join("No-Intro Love Pack (PC XML) (2026-12-12).zip"),
            &[
                (
                    "No-Intro/Nintendo - Nintendo Entertainment System (Headered) (20261212-000000).dat",
                    headed(&format!("{nes} (Headered) (Parent-Clone)")),
                ),
                (
                    "No-Intro/Nintendo - Nintendo Entertainment System (Headerless) (20261212-000000).dat",
                    headed(&format!("{nes} (Headerless) (Parent-Clone)")),
                ),
                (
                    "No-Intro/Nintendo - Nintendo 64 (ByteSwapped) (20261212-000000).dat",
                    headed(&format!("{n64} (ByteSwapped) (Parent-Clone)")),
                ),
                (
                    "No-Intro/Nintendo - Nintendo 64 (BigEndian) (20261212-000000).dat",
                    headed(&format!("{n64} (BigEndian) (Parent-Clone)")),
                ),
                (
                    "No-Intro/Nintendo - Game Boy Advance (20261212-000000).dat",
                    headed("Nintendo - Game Boy Advance (Parent-Clone)"),
                ),
                // Another set under a supported system's name: not read.
                (
                    "No-Intro/Nintendo - Game Boy Advance (Multiboot) (20261212-000000).dat",
                    headed("Nintendo - Game Boy Advance (Multiboot) (Parent-Clone)"),
                ),
                // Systems momrom does not support: not read either.
                (
                    "No-Intro/Atari - Lynx (20261212-000000).dat",
                    "not even XML".to_string(),
                ),
                ("No-Intro/readme.txt", "hello".to_string()),
            ],
        );
        let loaded = load(&dir).unwrap();
        let got: Vec<(System, DatForm)> = loaded.dats.iter().map(|d| (d.system, d.form)).collect();
        assert_eq!(
            got,
            [
                (System::Nes, DatForm::Plain),
                (System::GameBoyAdvance, DatForm::Plain),
                (System::Nintendo64, DatForm::Plain),
            ]
        );
        // The Multiboot set, Lynx, and the two other forms.
        assert_eq!(loaded.unused_in_zips, 4);
        assert!(loaded.skipped.is_empty());
        let source = loaded.dats[0].source.as_deref().unwrap();
        assert!(source.to_string_lossy().contains("(Headerless)"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn both_nintendo_ds_dats_in_a_pack_are_read_together() {
        let dir = temp_dir("pack-ds");
        let ds = "Nintendo - Nintendo DS";
        write_zip(
            &dir.join("pack.zip"),
            &[
                (
                    "No-Intro/Nintendo - Nintendo DS (Decrypted) (20261212-000000).dat",
                    headed(&format!("{ds} (Decrypted) (Parent-Clone)")),
                ),
                (
                    "No-Intro/Nintendo - Nintendo DS (Encrypted) (20261212-000000).dat",
                    headed(&format!("{ds} (Encrypted) (Parent-Clone)")),
                ),
            ],
        );
        let loaded = load(&dir).unwrap();
        assert_eq!(loaded.dats.len(), 1);
        assert_eq!(loaded.dats[0].system, System::NintendoDs);
        assert_eq!(loaded.dats[0].form, DatForm::DecryptedAndEncrypted);
        assert_eq!(loaded.dats[0].also_read.len(), 1);
        assert_eq!(loaded.unused_in_zips, 0);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_zip_is_read_alone_too() {
        let dir = temp_dir("one-zip");
        let file = dir.join("snes.zip");
        write_zip(
            &file,
            &[(
                "Nintendo - Super Nintendo Entertainment System (20261212-000000).dat",
                snes_dat(),
            )],
        );
        assert_eq!(load(&file).unwrap().dats[0].system, System::Snes);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_dat_in_a_zip_and_a_loose_one_for_the_same_system_are_two_dats() {
        let dir = temp_dir("zip-and-loose");
        write_zip(
            &dir.join("snes.zip"),
            &[(
                "Nintendo - Super Nintendo Entertainment System (1).dat",
                snes_dat(),
            )],
        );
        fs::write(dir.join("snes.dat"), snes_dat()).unwrap();
        let err = load(&dir).unwrap_err();
        assert!(matches!(err, DatError::DuplicateSystem { .. }));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_bad_dat_in_a_zip_is_skipped_and_the_others_are_read() {
        let dir = temp_dir("standard-zip");
        let games =
            game("0001", None, "Space Game (USA)") + &game("0002", None, "Space Game (Europe)");
        write_zip(
            &dir.join("pack.zip"),
            &[(
                "Nintendo - Super Nintendo Entertainment System (1).dat",
                dat_xml(HEADER_SNES, &games),
            )],
        );
        fs::write(dir.join("snes.dat"), snes_dat()).unwrap();
        let loaded = load(&dir).unwrap();
        assert_eq!(loaded.dats.len(), 1);
        assert_eq!(loaded.skipped.len(), 1);
        let skipped = &loaded.skipped[0];
        assert!(skipped.path.starts_with(dir.join("pack.zip")));
        assert!(matches!(skipped.reason, DatError::NotParentClone { .. }));
        assert_eq!(skipped.short_reason(), "no parent/clone information");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_damaged_zip_is_skipped() {
        let dir = temp_dir("bad-zip");
        fs::write(dir.join("snes.dat"), snes_dat()).unwrap();
        fs::write(dir.join("broken.zip"), "not a zip").unwrap();
        let loaded = load(&dir).unwrap();
        assert_eq!(loaded.dats.len(), 1);
        assert!(matches!(loaded.skipped[0].reason, DatError::Zip { .. }));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn invalid_file_error_names_the_file() {
        let dir = temp_dir("bad");
        let file = dir.join("bad.dat");
        let games =
            r#"<game name="A (USA)" id="1"><rom name="a.sfc" size="1" crc="nothex!!"/></game>"#;
        fs::write(&file, dat_xml(HEADER_SNES, games)).unwrap();
        let err = load(&dir).unwrap_err();
        assert!(err.to_string().contains("bad.dat"));
        fs::remove_dir_all(&dir).unwrap();
    }
}

#[test]
fn regions_are_resolved_case_insensitively_against_the_dats() {
    let games = [
        game("0001", None, "Space Game (USA)"),
        game("0002", Some("0001"), "Space Game (Europe)"),
        game("0003", Some("0001"), "Space Game (Japan, Korea)"),
    ]
    .join("\n");
    let dats = vec![Dat::parse_str(&dat_xml(HEADER_SNES, &games)).unwrap()];

    let regions = resolve_regions(&["usa".into(), "Europe".into()], &dats).unwrap();
    assert_eq!(regions, ["USA", "Europe"]);

    let err = resolve_regions(&["Eurpoe".into()], &dats).unwrap_err();
    assert_eq!(err.given, "Eurpoe");
    assert_eq!(err.known, ["Europe", "Japan", "Korea", "USA"]);
    assert!(err.to_string().contains("Regions in your DATs"));
}

const HEADER_PS1: &str = r#"<header>
		<name>Sony - PlayStation</name>
		<description>Sony - PlayStation - Datfile (3) (2026-01-01 00-00-00)</description>
		<version>2026-01-01 00-00-00</version>
		<homepage>redump.org</homepage>
		<url>http://redump.org/</url>
	</header>"#;

fn redump_game(name: &str, files: &[&str]) -> String {
    let roms: String = files
        .iter()
        .enumerate()
        .map(|(i, f)| {
            format!(
                r#"<rom name="{f}" size="{}" crc="0000000{i}" sha1="0123456789abcdef0123456789abcdef0123456{i}"/>"#,
                100 + i
            )
        })
        .collect();
    format!(
        r#"<game name="{name}"><category>Games</category><description>{name}</description>{roms}</game>"#
    )
}

#[test]
fn redump_discs_are_joined_into_one_game_in_disc_order() {
    let games = [
        redump_game("Saga (Europe) (Disc 10)", &["Saga (Europe) (Disc 10).iso"]),
        redump_game("Saga (Europe) (Disc 2)", &["Saga (Europe) (Disc 2).iso"]),
        redump_game(
            "Saga (Europe) (Disc 1)",
            &["Saga (Europe) (Disc 1).cue", "Saga (Europe) (Disc 1).bin"],
        ),
        redump_game("Other (USA)", &["Other (USA).cue", "Other (USA).bin"]),
    ];
    let dat = Dat::parse_str(&dat_xml(HEADER_PS1, &games.join("\n"))).unwrap();
    assert_eq!(dat.system, System::PlayStation);
    assert_eq!(dat.games.len(), 2);
    let saga = &dat.games[0];
    assert_eq!(saga.name, "Saga (Europe)");
    let discs: Vec<&str> = saga.discs.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(
        discs,
        [
            "Saga (Europe) (Disc 1)",
            "Saga (Europe) (Disc 2)",
            "Saga (Europe) (Disc 10)"
        ]
    );
    assert_eq!(saga.roms.len(), 4);
    assert_eq!(saga.discs[0].roms, 0..2);
    assert_eq!(
        saga.roms[saga.discs[2].roms.start].name,
        "Saga (Europe) (Disc 10).iso"
    );
    // A game on one disc has one disc too.
    assert_eq!(dat.games[1].discs.len(), 1);
}

#[test]
fn redump_groups_are_inferred_from_the_names() {
    let games = [
        redump_game("Racer (USA)", &["a.bin"]),
        redump_game("Racer (Europe) (En,Fr,De)", &["b.bin"]),
        redump_game("Racer (Japan) (Rev 1)", &["c.bin"]),
        redump_game("Racer (USA) (Greatest Hits)", &["d.bin"]),
        redump_game("Racer (USA) (Demo)", &["e.bin"]),
        // A tag momrom does not know keeps versions apart.
        redump_game("Racer (USA) (Special Mode)", &["f.bin"]),
        redump_game("Racer 2 (USA)", &["g.bin"]),
    ];
    let dat = Dat::parse_str(&dat_xml(HEADER_PS1, &games.join("\n"))).unwrap();
    let groups: Vec<(&str, Vec<String>)> = dat
        .groups
        .iter()
        .map(|g| (g.name.as_str(), names(&dat, g)))
        .collect();
    assert_eq!(groups.len(), 3);
    assert_eq!(groups[0].0, "Racer");
    assert_eq!(groups[0].1.len(), 5);
    assert_eq!(groups[1].0, "Racer (Special Mode)");
    assert_eq!(groups[2].0, "Racer 2");
    // The first version in the DAT stands in as the parent.
    assert_eq!(dat.games[1].parent, Some(GameId(0)));
    assert_eq!(dat.games[0].parent, None);
}

#[test]
fn each_system_needs_dats_from_its_own_group() {
    let ps1_from_no_intro = HEADER_PS1
        .replace("redump.org</homepage>", "No-Intro</homepage>")
        .replace("http://redump.org/", "https://www.no-intro.org");
    let err = Dat::parse_str(&dat_xml(
        &ps1_from_no_intro,
        &redump_game("A (USA)", &["a.bin"]),
    ))
    .unwrap_err();
    assert!(matches!(err, DatError::NotRedump { .. }), "{err}");
    assert!(err.to_string().contains(REDUMP_DOWNLOAD_URL));

    let snes_from_redump = HEADER_SNES
        .replace("No-Intro</homepage>", "redump.org</homepage>")
        .replace("https://www.no-intro.org", "http://redump.org/");
    let err = Dat::parse_str(&dat_xml(&snes_from_redump, &game("1", None, "A (USA)"))).unwrap_err();
    assert!(matches!(err, DatError::NotFromNoIntro { .. }), "{err}");
}
