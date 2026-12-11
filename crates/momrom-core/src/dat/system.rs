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
    MasterSystem,
    GameGear,
    PcEngine,
    NeoGeoPocket,
    NeoGeoPocketColor,
    WonderSwan,
    WonderSwanColor,
    PlayStation,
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
    pub const ALL: [System; 15] = [
        System::Nes,
        System::Snes,
        System::MegaDrive,
        System::GameBoy,
        System::GameBoyColor,
        System::GameBoyAdvance,
        System::Nintendo64,
        System::MasterSystem,
        System::GameGear,
        System::PcEngine,
        System::NeoGeoPocket,
        System::NeoGeoPocketColor,
        System::WonderSwan,
        System::WonderSwanColor,
        System::PlayStation,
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
            System::MasterSystem => "Sega - Master System - Mark III",
            System::GameGear => "Sega - Game Gear",
            System::PcEngine => "NEC - PC Engine - TurboGrafx-16",
            System::NeoGeoPocket => "SNK - NeoGeo Pocket",
            System::NeoGeoPocketColor => "SNK - NeoGeo Pocket Color",
            System::WonderSwan => "Bandai - WonderSwan",
            System::WonderSwanColor => "Bandai - WonderSwan Color",
            System::PlayStation => "Sony - PlayStation",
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

    /// Whether the system's games come on discs. The files of a disc (a
    /// `.cue` and its `.bin` tracks) are parts, and every one is needed,
    /// while the ROMs of a cartridge game are alternatives.
    pub fn is_disc(self) -> bool {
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
            System::MasterSystem => "Master System",
            System::GameGear => "Game Gear",
            System::PcEngine => "PC Engine",
            System::NeoGeoPocket => "Neo Geo Pocket",
            System::NeoGeoPocketColor => "Neo Geo Pocket Color",
            System::WonderSwan => "WonderSwan",
            System::WonderSwanColor => "WonderSwan Color",
            System::PlayStation => "PlayStation",
        }
    }

    /// Identify a system from a DAT header name. Trailing parenthesized
    /// suffixes are ignored, e.g. `Nintendo - Nintendo Entertainment System
    /// (Headered) (Parent-Clone)` is NES.
    pub fn from_header_name(name: &str) -> Option<System> {
        let base = strip_paren_suffixes(name);
        System::ALL
            .into_iter()
            .find(|s| s.dat_name().eq_ignore_ascii_case(base))
    }
}

impl fmt::Display for System {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.dat_name())
    }
}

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
        ] {
            assert_eq!(System::from_header_name(name), Some(system), "{name}");
            assert_eq!(system.dat_group(), DatGroup::NoIntro);
        }
        assert_eq!(System::from_header_name("NEC - PC Engine SuperGrafx"), None);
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
    }
}
