//! The names Knulli expects BIOS files to have (issue #24).
//!
//! Knulli, like Batocera, looks for BIOS files directly in `bios/`, under
//! fixed names, and does not look in subfolders for the systems momrom
//! supports. The DATs name BIOS entries differently (`[BIOS] Game Boy
//! Advance Boot ROM (World)`), so this table maps a DAT entry to the name Knulli
//! looks for. It is written for momrom, from Knulli's documentation of
//! which files each system needs: no names or checksums are copied from
//! other projects' lists. The content is still verified against the DAT
//! like every copy, so the table only decides the name.
//!
//! A BIOS entry that is not in the table keeps its DAT name, in
//! `bios/<system>/`, so it is never lost.

use crate::dat::System;

/// `(system, DAT entry name, Knulli's file name)`. The entry name is
/// compared exactly, as the DAT spells it.
const KNULLI_NAMES: &[(System, &str, &str)] = &[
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
    // Sega CD games are not supported yet, but their BIOS files are in the
    // Mega Drive DAT, and Knulli runs them.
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
];

/// The file name Knulli expects for the BIOS entry `game` of `system`, if
/// Knulli uses it.
pub fn knulli_name(system: System, game: &str) -> Option<&'static str> {
    KNULLI_NAMES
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
        for (system, game, name) in KNULLI_NAMES {
            assert!(names.insert(*name), "{name} is listed twice");
            assert!(entries.insert((*system, *game)), "{game} is listed twice");
            assert!(super::super::safe_name(name).is_some(), "{name}");
            assert!(game.starts_with("[BIOS]") || system.is_disc(), "{game}");
        }
    }
}
