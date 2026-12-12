//! The systems momrom supports, identified from the DAT header.
//!
//! Cartridge systems use No-Intro DATs. Disc-based systems use Redump DATs,
//! since No-Intro does not dump optical discs.

use std::fmt;

/// A supported system. Identified from the `<name>` in a DAT header.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum System {
    Nes,
    Snes,
    MegaDrive,
    GameBoy,
    GameBoyColor,
    GameBoyAdvance,
    Nintendo64,
    NintendoDs,
    MasterSystem,
    GameGear,
    PcEngine,
    NeoGeoPocket,
    NeoGeoPocketColor,
    WonderSwan,
    WonderSwanColor,
    Sg1000,
    Sega32x,
    SuperGrafx,
    VirtualBoy,
    PokemonMini,
    Atari2600,
    Atari5200,
    ColecoVision,
    Intellivision,
    Vectrex,
    Odyssey2,
    Supervision,
    PlayStation,
    Psp,
}

/// Who makes the DATs momrom accepts for a system.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DatGroup {
    /// No-Intro, for cartridge systems: Parent/Clone XML DATs.
    NoIntro,
    /// Redump, for disc-based systems. Their DATs have no parent/clone
    /// information, so momrom infers the groups from the names.
    Redump,
}

impl System {
    /// Every supported system.
    pub const ALL: [System; 29] = [
        System::Nes,
        System::Snes,
        System::MegaDrive,
        System::GameBoy,
        System::GameBoyColor,
        System::GameBoyAdvance,
        System::Nintendo64,
        System::NintendoDs,
        System::MasterSystem,
        System::GameGear,
        System::PcEngine,
        System::NeoGeoPocket,
        System::NeoGeoPocketColor,
        System::WonderSwan,
        System::WonderSwanColor,
        System::Sg1000,
        System::Sega32x,
        System::SuperGrafx,
        System::VirtualBoy,
        System::PokemonMini,
        System::Atari2600,
        System::Atari5200,
        System::ColecoVision,
        System::Intellivision,
        System::Vectrex,
        System::Odyssey2,
        System::Supervision,
        System::PlayStation,
        System::Psp,
    ];

    /// The system's name as its DAT header writes it, without suffixes such
    /// as `(Parent-Clone)` or `(Headered)`.
    pub fn dat_name(self) -> &'static str {
        match self {
            System::Nes => "Nintendo - Nintendo Entertainment System",
            System::Snes => "Nintendo - Super Nintendo Entertainment System",
            System::MegaDrive => "Sega - Mega Drive - Genesis",
            System::GameBoy => "Nintendo - Game Boy",
            System::GameBoyColor => "Nintendo - Game Boy Color",
            System::GameBoyAdvance => "Nintendo - Game Boy Advance",
            System::Nintendo64 => "Nintendo - Nintendo 64",
            System::NintendoDs => "Nintendo - Nintendo DS",
            System::MasterSystem => "Sega - Master System - Mark III",
            System::GameGear => "Sega - Game Gear",
            System::PcEngine => "NEC - PC Engine - TurboGrafx-16",
            System::NeoGeoPocket => "SNK - NeoGeo Pocket",
            System::NeoGeoPocketColor => "SNK - NeoGeo Pocket Color",
            System::WonderSwan => "Bandai - WonderSwan",
            System::WonderSwanColor => "Bandai - WonderSwan Color",
            System::Sg1000 => "Sega - SG-1000",
            System::Sega32x => "Sega - 32X",
            System::SuperGrafx => "NEC - PC Engine SuperGrafx",
            System::VirtualBoy => "Nintendo - Virtual Boy",
            System::PokemonMini => "Nintendo - Pokemon Mini",
            System::Atari2600 => "Atari - 2600",
            System::Atari5200 => "Atari - 5200",
            System::ColecoVision => "Coleco - ColecoVision",
            System::Intellivision => "Mattel - Intellivision",
            System::Vectrex => "GCE - Vectrex",
            System::Odyssey2 => "Magnavox - Odyssey2",
            System::Supervision => "Watara - Supervision",
            System::PlayStation => "Sony - PlayStation",
            System::Psp => "Sony - PlayStation Portable",
        }
    }

    /// Every DAT header name accepted for this system: [`System::dat_name`]
    /// first, then other spellings.
    pub fn dat_names(self) -> Vec<&'static str> {
        let mut names = vec![self.dat_name()];
        names.extend(self.other_dat_names());
        names
    }

    /// Other names the DAT header may use for this system: No-Intro has
    /// renamed some systems over the years.
    fn other_dat_names(self) -> &'static [&'static str] {
        match self {
            System::Atari2600 => &["Atari - Atari 2600"],
            System::Atari5200 => &["Atari - Atari 5200"],
            System::Odyssey2 => &["Magnavox - Odyssey 2", "Magnavox - Odyssey^2"],
            System::PokemonMini => &["Nintendo - Pok\u{e9}mon Mini"],
            System::Sg1000 => &["Sega - SG-1000 - SC-3000"],
            _ => &[],
        }
    }

    /// Who makes the DATs momrom accepts for this system.
    pub fn dat_group(self) -> DatGroup {
        if self.is_disc() {
            DatGroup::Redump
        } else {
            DatGroup::NoIntro
        }
    }

    /// Whether the system's BIOS files are in a DAT of their own, which is
    /// needed along with the main DAT: Redump's `Sony - PlayStation - BIOS
    /// Images`. momrom asks the user for that DAT too. A `match` with no
    /// catch-all, so a new system needs a decision here.
    pub fn has_bios_dat(self) -> bool {
        match self {
            System::PlayStation => true,
            System::Nes
            | System::Snes
            | System::MegaDrive
            | System::GameBoy
            | System::GameBoyColor
            | System::GameBoyAdvance
            | System::Nintendo64
            | System::MasterSystem
            | System::GameGear
            | System::PcEngine
            | System::NeoGeoPocket
            | System::NeoGeoPocketColor
            | System::WonderSwan
            | System::WonderSwanColor
            | System::Sg1000
            | System::Sega32x
            | System::SuperGrafx
            | System::VirtualBoy
            | System::PokemonMini
            | System::Atari2600
            | System::Atari5200
            | System::ColecoVision
            | System::Intellivision
            | System::Vectrex
            | System::Odyssey2
            | System::Supervision
            | System::NintendoDs
            | System::Psp => false,
        }
    }

    /// Whether the system's games come on discs. The files of a disc (a
    /// `.cue` and its `.bin` tracks) are parts, and every one is needed,
    /// while the ROMs of a cartridge game are alternatives.
    pub fn is_disc(self) -> bool {
        matches!(self, System::PlayStation | System::Psp)
    }

    /// Whether each game of this disc-based system gets a folder of its
    /// own. A PlayStation disc is a cue sheet and several tracks, so its
    /// files go in a folder named after the game. A PSP disc is one `.iso`,
    /// so it goes straight in the system folder, as emulators expect.
    pub fn has_game_folders(self) -> bool {
        matches!(self, System::PlayStation)
    }

    /// A short, human-friendly name, e.g. `SNES`.
    pub fn short_name(self) -> &'static str {
        match self {
            System::Nes => "NES",
            System::Snes => "SNES",
            System::MegaDrive => "Mega Drive",
            System::GameBoy => "Game Boy",
            System::GameBoyColor => "Game Boy Color",
            System::GameBoyAdvance => "Game Boy Advance",
            System::Nintendo64 => "Nintendo 64",
            System::NintendoDs => "Nintendo DS",
            System::MasterSystem => "Master System",
            System::GameGear => "Game Gear",
            System::PcEngine => "PC Engine",
            System::NeoGeoPocket => "Neo Geo Pocket",
            System::NeoGeoPocketColor => "Neo Geo Pocket Color",
            System::WonderSwan => "WonderSwan",
            System::WonderSwanColor => "WonderSwan Color",
            System::Sg1000 => "SG-1000",
            System::Sega32x => "32X",
            System::SuperGrafx => "SuperGrafx",
            System::VirtualBoy => "Virtual Boy",
            System::PokemonMini => "Pokémon Mini",
            System::Atari2600 => "Atari 2600",
            System::Atari5200 => "Atari 5200",
            System::ColecoVision => "ColecoVision",
            System::Intellivision => "Intellivision",
            System::Vectrex => "Vectrex",
            System::Odyssey2 => "Odyssey²",
            System::Supervision => "Supervision",
            System::PlayStation => "PlayStation",
            System::Psp => "PSP",
        }
    }

    /// Identify a system from a DAT header name. Trailing parenthesized
    /// suffixes are ignored, e.g. `Nintendo - Nintendo Entertainment System
    /// (Headered) (Parent-Clone)` is NES, except those that name another
    /// set of files under the system's name, such as `Nintendo - Nintendo
    /// DS (Download Play)`: those are not supported.
    pub fn from_header_name(name: &str) -> Option<System> {
        let base = strip_paren_suffixes(name);
        if name[base.len()..]
            .split(['(', ')'])
            .map(str::trim)
            .any(|suffix| OTHER_SETS.iter().any(|s| s.eq_ignore_ascii_case(suffix)))
        {
            return None;
        }
        System::ALL.into_iter().find(|s| {
            s.dat_name().eq_ignore_ascii_case(base)
                || s.other_dat_names()
                    .iter()
                    .any(|n| n.eq_ignore_ascii_case(base))
        })
    }
}

impl fmt::Display for System {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.dat_name())
    }
}

/// DAT header suffixes that name a set of files other than the system's
/// games, e.g. `Nintendo - Nintendo DS (Download Play)` (games sent to a
/// console without a cartridge) or `Nintendo - Game Boy Advance (Video)`.
const OTHER_SETS: &[&str] = &[
    "Download Play",
    "Multiboot",
    "e-Reader",
    "Play-Yan",
    "Video",
];

/// `"Foo (A) (B)"` -> `"Foo"`.
fn strip_paren_suffixes(mut s: &str) -> &str {
    loop {
        s = s.trim_end();
        if s.ends_with(')')
            && let Some(open) = s.rfind(" (")
        {
            s = &s[..open];
            continue;
        }
        return s;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifies_plain_and_suffixed_names() {
        assert_eq!(
            System::from_header_name("Nintendo - Super Nintendo Entertainment System"),
            Some(System::Snes)
        );
        assert_eq!(
            System::from_header_name(
                "Nintendo - Nintendo Entertainment System (Headered) (Parent-Clone)"
            ),
            Some(System::Nes)
        );
        assert_eq!(
            System::from_header_name("Sega - Mega Drive - Genesis (Parent-Clone)"),
            Some(System::MegaDrive)
        );
    }

    #[test]
    fn does_not_confuse_game_boy_variants() {
        assert_eq!(
            System::from_header_name("Nintendo - Game Boy"),
            Some(System::GameBoy)
        );
        assert_eq!(
            System::from_header_name("Nintendo - Game Boy Color"),
            Some(System::GameBoyColor)
        );
    }

    #[test]
    fn identifies_the_newer_cartridge_systems() {
        for (name, system) in [
            (
                "Sega - Master System - Mark III (Parent-Clone)",
                System::MasterSystem,
            ),
            ("Sega - Game Gear (Parent-Clone)", System::GameGear),
            (
                "NEC - PC Engine - TurboGrafx-16 (Parent-Clone)",
                System::PcEngine,
            ),
            ("SNK - NeoGeo Pocket (Parent-Clone)", System::NeoGeoPocket),
            (
                "SNK - NeoGeo Pocket Color (Parent-Clone)",
                System::NeoGeoPocketColor,
            ),
            ("Bandai - WonderSwan (Parent-Clone)", System::WonderSwan),
            (
                "Bandai - WonderSwan Color (Parent-Clone)",
                System::WonderSwanColor,
            ),
            ("Sega - SG-1000 (Parent-Clone)", System::Sg1000),
            ("Sega - 32X (Parent-Clone)", System::Sega32x),
            (
                "NEC - PC Engine SuperGrafx (Parent-Clone)",
                System::SuperGrafx,
            ),
            ("Nintendo - Virtual Boy (Parent-Clone)", System::VirtualBoy),
            (
                "Nintendo - Pokemon Mini (Parent-Clone)",
                System::PokemonMini,
            ),
            ("Atari - 2600 (Parent-Clone)", System::Atari2600),
            ("Atari - 5200 (Parent-Clone)", System::Atari5200),
            ("Coleco - ColecoVision (Parent-Clone)", System::ColecoVision),
            (
                "Mattel - Intellivision (Parent-Clone)",
                System::Intellivision,
            ),
            ("GCE - Vectrex (Parent-Clone)", System::Vectrex),
            ("Magnavox - Odyssey2 (Parent-Clone)", System::Odyssey2),
            ("Watara - Supervision (Parent-Clone)", System::Supervision),
            ("Atari - Atari 2600 (Parent-Clone)", System::Atari2600),
            ("Sega - SG-1000 - SC-3000 (Parent-Clone)", System::Sg1000),
            ("Magnavox - Odyssey 2 (Parent-Clone)", System::Odyssey2),
        ] {
            assert_eq!(System::from_header_name(name), Some(system), "{name}");
            assert_eq!(system.dat_group(), DatGroup::NoIntro);
        }
        assert_eq!(
            System::from_header_name("NEC - PC Engine CD & TurboGrafx CD"),
            None
        );
    }

    #[test]
    fn rejects_unsupported_systems() {
        assert_eq!(
            System::from_header_name("Nintendo - Nintendo 64 (BigEndian) (Parent-Clone)"),
            Some(System::Nintendo64)
        );
        assert_eq!(System::from_header_name("Nintendo - Nintendo 64DD"), None);
        assert_eq!(
            System::from_header_name("Sony - PlayStation"),
            Some(System::PlayStation)
        );
        assert_eq!(System::from_header_name("Sony - PlayStation 2"), None);
        assert_eq!(
            System::from_header_name("Sony - PlayStation Portable"),
            Some(System::Psp)
        );
    }

    #[test]
    fn identifies_both_ds_forms_but_not_other_sets() {
        for name in [
            "Nintendo - Nintendo DS (Decrypted) (Parent-Clone)",
            "Nintendo - Nintendo DS (Encrypted) (Parent-Clone)",
            "Nintendo - Nintendo DS",
        ] {
            assert_eq!(System::from_header_name(name), Some(System::NintendoDs));
        }
        assert_eq!(
            System::from_header_name("Nintendo - Nintendo DSi (Decrypted)"),
            None
        );
        assert_eq!(
            System::from_header_name("Nintendo - Nintendo DS (Download Play) (Parent-Clone)"),
            None
        );
        assert_eq!(
            System::from_header_name("Nintendo - Game Boy Advance (Multiboot) (Parent-Clone)"),
            None
        );
    }
}
