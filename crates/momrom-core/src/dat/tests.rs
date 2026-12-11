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
fn rejects_headered_dat() {
    let header = r#"<header>
		<name>Nintendo - Nintendo Entertainment System (Headered) (Parent-Clone)</name>
		<homepage>No-Intro</homepage>
	</header>"#;
    let games = game("0001", None, "Space Game (USA)");
    let err = Dat::parse_str(&dat_xml(header, &games)).unwrap_err();
    assert!(matches!(
        err,
        DatError::Headered {
            system: System::Nes
        }
    ));
    assert!(err.to_string().contains("headerless"));
}

#[test]
fn rejects_byte_swapped_dat() {
    let header = r#"<header>
		<name>Nintendo - Nintendo 64 (ByteSwapped) (Parent-Clone)</name>
		<homepage>No-Intro</homepage>
	</header>"#;
    let games = game("0001", None, "Space Game (USA)");
    let err = Dat::parse_str(&dat_xml(header, &games)).unwrap_err();
    assert!(matches!(
        err,
        DatError::ByteSwapped {
            system: System::Nintendo64
        }
    ));
    assert!(err.to_string().contains("big-endian"));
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
		<name>Atari - 2600</name>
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
        let header = r#"<header><name>Nintendo - Virtual Boy (Parent-Clone)</name><homepage>No-Intro</homepage></header>"#;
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
    fn empty_folder_is_an_error() {
        let dir = temp_dir("empty");
        let err = load(&dir).unwrap_err();
        assert!(matches!(err, DatError::NoDatsFound { .. }));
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
