//! The names emulators look for BIOS files under (issue #24).
//!
//! libretro's cores (RetroArch) look for BIOS files directly in one system
//! folder, under fixed names, and the front ends built on them (Batocera,
//! Knulli, Recalbox, ROCKNIX, muOS, RetroDECK and others) use the same flat
//! `bios/` folder and names. The DATs name BIOS entries differently
//! (`[BIOS] Nintendo Game Boy Advance Boot ROM (World)`), so this table maps
//! a DAT entry to its standard name (`gba_bios.bin`). It is written for
//! momrom, from the cores' documentation of which files they need: no names
//! or checksums are copied from other projects' lists. The content is still
//! verified against the DAT like every copy, so the table only decides the
//! name.
//!
//! A few emulators look in a folder of their own instead: PCSX2 (PlayStation
//! 2) and Dolphin (GameCube, one folder per region). For those the name is
//! the path Batocera and Knulli use below `bios/`, with `/` between folders
//! (`GC/EUR/IPL.bin`), as Chris decided on 2026-12-13.

use crate::dat::System;

/// `(system, DAT entry name, standard file name)`. The entry name is
/// compared exactly, as the DAT spells it. The file name may start with
/// folders, separated by `/`.
const STANDARD_NAMES: &[(System, &str, &str)] = &[
    (
        System::GameBoy,
        "[BIOS] Nintendo Game Boy Boot ROM (World) (Rev 1)",
        "gb_bios.bin",
    ),
    (
        System::GameBoyColor,
        "[BIOS] Nintendo Game Boy Color Boot ROM (World) (Rev 1)",
        "gbc_bios.bin",
    ),
    (
        System::GameBoyAdvance,
        "[BIOS] Nintendo Game Boy Advance Boot ROM (World)",
        "gba_bios.bin",
    ),
    // melonDS boots a game the way the console does only with both of the
    // console's boot ROMs. A firmware image is optional (melonDS builds its
    // own), and the DATs list many, so none is given the one name
    // `firmware.bin`.
    (
        System::NintendoDs,
        "[BIOS] Nintendo DS ARM7 Boot ROM (World)",
        "bios7.bin",
    ),
    (
        System::NintendoDs,
        "[BIOS] Nintendo DS ARM9 Boot ROM (World)",
        "bios9.bin",
    ),
    // Sega CD games are not supported yet, but their BIOS files are in the
    // Mega Drive DAT, and emulators need them.
    (
        System::MegaDrive,
        "[BIOS] Mega-CD (Europe)",
        "bios_CD_E.bin",
    ),
    (System::MegaDrive, "[BIOS] Sega CD (USA)", "bios_CD_U.bin"),
    (
        System::MegaDrive,
        "[BIOS] Mega-CD (Japan) (Rev C)",
        "bios_CD_J.bin",
    ),
    // Redump's BIOS DAT names its entries after the BIOS version
    // (`ps-30a`: version 3.0, America); the standard names are those of a
    // console model with that version.
    (System::PlayStation, "ps-22a", "scph1001.bin"),
    (System::PlayStation, "ps-30j", "scph5500.bin"),
    (System::PlayStation, "ps-30a", "scph5501.bin"),
    (System::PlayStation, "ps-30e", "scph5502.bin"),
    (System::PlayStation, "ps-41a", "scph7001.bin"),
    (System::PlayStation, "psone-45a", "scph101.bin"),
    // PCSX2 reads any BIOS in its own folder and lets the user pick one;
    // Batocera and Knulli look for these, under Redump's own names, in
    // `bios/ps2/`. The DVD player ROMs in the same DAT are not a BIOS
    // PCSX2 boots, so they have no name.
    (
        System::PlayStation2,
        "ps2-0230a-20080220",
        "ps2/ps2-0230a-20080220.bin",
    ),
    (
        System::PlayStation2,
        "ps2-0230e-20080220",
        "ps2/ps2-0230e-20080220.bin",
    ),
    (
        System::PlayStation2,
        "ps2-0250e-20100415",
        "ps2/ps2-0250e-20100415.bin",
    ),
    (
        System::PlayStation2,
        "ps2-0230j-20080220",
        "ps2/ps2-0230j-20080220.bin",
    ),
    // Dolphin looks for the console's boot ROM (IPL) in one folder per
    // region, which Batocera and Knulli keep as `bios/GC/<region>/`. Each
    // path can hold one file, so each gets the newest retail version for
    // it: NTSC 1.2 (two board revisions) for USA and Japan, PAL 1.2 for
    // Europe. The DVD drive firmware and development units have no name.
    (System::GameCube, "gc-ntsc-12-001", "GC/USA/IPL.bin"),
    (System::GameCube, "gc-ntsc-12-101", "GC/JAP/IPL.bin"),
    (System::GameCube, "gc-pal-12", "GC/EUR/IPL.bin"),
];

/// The file name emulators look for the BIOS entry `game` of `system`
/// under, if it has one.
pub fn standard_name(system: System, game: &str) -> Option<&'static str> {
    STANDARD_NAMES
        .iter()
        .find(|(s, g, _)| *s == system && *g == game)
        .map(|(_, _, name)| *name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_entry_is_unique_and_a_plain_file_name() {
        let mut names = std::collections::BTreeSet::new();
        let mut entries = std::collections::BTreeSet::new();
        for (system, game, name) in STANDARD_NAMES {
            assert!(names.insert(*name), "{name} is listed twice");
            assert!(entries.insert((*system, *game)), "{game} is listed twice");
            for part in name.split('/') {
                assert!(super::super::safe_name(part).is_some(), "{name}");
            }
            assert!(game.starts_with("[BIOS]") || system.is_disc(), "{game}");
        }
    }

    #[test]
    fn nintendo_ds_boot_roms_have_names_but_firmware_does_not() {
        let ds = System::NintendoDs;
        let arm7 = "[BIOS] Nintendo DS ARM7 Boot ROM (World)";
        assert_eq!(standard_name(ds, arm7), Some("bios7.bin"));
        let arm9 = "[BIOS] Nintendo DS ARM9 Boot ROM (World)";
        assert_eq!(standard_name(ds, arm9), Some("bios9.bin"));
        let firmware = "[BIOS] Nintendo DS Firmware (World) (En,Ja,Fr,De,Es,It) (2005-12-07)";
        assert_eq!(standard_name(ds, firmware), None);
        assert_eq!(standard_name(System::GameBoyAdvance, arm7), None);
    }

    #[test]
    fn playstation_2_and_gamecube_bios_files_go_in_folders_of_their_own() {
        let ps2 = System::PlayStation2;
        assert_eq!(
            standard_name(ps2, "ps2-0230e-20080220"),
            Some("ps2/ps2-0230e-20080220.bin")
        );
        assert_eq!(standard_name(ps2, "ps2-dvd-302e"), None);
        let gc = System::GameCube;
        assert_eq!(standard_name(gc, "gc-pal-12"), Some("GC/EUR/IPL.bin"));
        assert_eq!(standard_name(gc, "gc-dvd-20020823"), None);
        assert_eq!(standard_name(ps2, "ps2-0100j-20000117"), None);

        let text = "clrmamepro (\n\tname \"Sony - PlayStation 2 - BIOS Images\"\n\tauthor \"redump.org\"\n)\ngame (\n\tname \"ps2-0230e-20080220\"\n\trom ( name ps2-0230e-20080220.bin size 4 crc 00000000 )\n)\n";
        let dat = crate::dat::Dat::parse_str(text).unwrap();
        let game = &dat.games[0];
        let path = super::super::rom_path(&dat, game, &game.roms[0], None).unwrap();
        assert_eq!(
            path,
            std::path::Path::new("bios")
                .join("ps2")
                .join("ps2-0230e-20080220.bin")
        );
    }
}
