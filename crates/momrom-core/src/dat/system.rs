//! The systems momrom supports, identified from the DAT header.

use std::fmt;

/// A supported system. Identified from the `<name>` in a No-Intro DAT header.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum System {
    Nes,
    Snes,
    MegaDrive,
    GameBoy,
    GameBoyColor,
    GameBoyAdvance,
    Nintendo64,
}

impl System {
    /// Every supported system.
    pub const ALL: [System; 7] = [
        System::Nes,
        System::Snes,
        System::MegaDrive,
        System::GameBoy,
        System::GameBoyColor,
        System::GameBoyAdvance,
        System::Nintendo64,
    ];

    /// The system's name as No-Intro writes it, without suffixes such as
    /// `(Parent-Clone)` or `(Headered)`.
    pub fn no_intro_name(self) -> &'static str {
        match self {
            System::Nes => "Nintendo - Nintendo Entertainment System",
            System::Snes => "Nintendo - Super Nintendo Entertainment System",
            System::MegaDrive => "Sega - Mega Drive - Genesis",
            System::GameBoy => "Nintendo - Game Boy",
            System::GameBoyColor => "Nintendo - Game Boy Color",
            System::GameBoyAdvance => "Nintendo - Game Boy Advance",
            System::Nintendo64 => "Nintendo - Nintendo 64",
        }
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
        }
    }

    /// Identify a system from a DAT header name. Trailing parenthesized
    /// suffixes are ignored, e.g. `Nintendo - Nintendo Entertainment System
    /// (Headered) (Parent-Clone)` is NES.
    pub fn from_header_name(name: &str) -> Option<System> {
        let base = strip_paren_suffixes(name);
        System::ALL
            .into_iter()
            .find(|s| s.no_intro_name().eq_ignore_ascii_case(base))
    }
}

impl fmt::Display for System {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.no_intro_name())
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
    fn rejects_unsupported_systems() {
        assert_eq!(
            System::from_header_name("Nintendo - Nintendo 64 (BigEndian) (Parent-Clone)"),
            Some(System::Nintendo64)
        );
        assert_eq!(System::from_header_name("Nintendo - Nintendo 64DD"), None);
        assert_eq!(System::from_header_name("Sony - PlayStation"), None);
    }
}
