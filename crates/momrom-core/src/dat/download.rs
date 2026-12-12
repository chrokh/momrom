//! Which DATs the user still needs, and where to get them (issue #48).
//!
//! momrom never downloads a DAT. It tells the user which ones are missing
//! for the systems their input seems to hold, and which pages to open:
//! No-Intro's daily pack has every cartridge DAT in one zip, and Redump's
//! download page has a link per disc-based system.

use std::path::PathBuf;

use super::{Dat, DatGroup, System};

/// No-Intro's daily pack: every No-Intro DAT in one zip. The user picks
/// "P/C XML", then Request, then Download.
pub const NO_INTRO_DAILY_URL: &str =
    "https://datomatic.no-intro.org/index.php?page=download&op=daily&s=64";

/// A DAT the user needs and does not have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Needed {
    pub system: System,
    /// The system's BIOS DAT (see [`System::has_bios_dat`]) rather than its
    /// main DAT.
    pub bios: bool,
}

/// What the user needs to download, by site.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DatsNeeded {
    /// Cartridge systems: all in No-Intro's daily pack
    /// ([`NO_INTRO_DAILY_URL`]).
    pub no_intro: Vec<Needed>,
    /// Disc-based systems: one link each on Redump's download page
    /// ([`super::REDUMP_DOWNLOAD_URL`]).
    pub redump: Vec<Needed>,
}

impl DatsNeeded {
    pub fn is_empty(&self) -> bool {
        self.no_intro.is_empty() && self.redump.is_empty()
    }

    /// Every DAT needed, cartridge systems first.
    pub fn all(&self) -> impl Iterator<Item = &Needed> {
        self.no_intro.iter().chain(&self.redump)
    }
}

/// The DATs missing for `systems`, given the DATs loaded. A disc-based
/// system with a BIOS DAT needs both.
pub fn needed(systems: impl IntoIterator<Item = System>, dats: &[Dat]) -> DatsNeeded {
    let mut out = DatsNeeded::default();
    let mut systems: Vec<System> = systems.into_iter().collect();
    systems.sort();
    systems.dedup();
    for system in systems {
        let loaded: Vec<&Dat> = dats.iter().filter(|d| d.system == system).collect();
        let has_main = loaded.iter().any(|d| !d.bios_only);
        let has_bios = loaded.iter().any(|d| d.with_bios_dat);
        let list = match system.dat_group() {
            DatGroup::NoIntro => &mut out.no_intro,
            DatGroup::Redump => &mut out.redump,
        };
        if !has_main {
            list.push(Needed {
                system,
                bios: false,
            });
        }
        if system.has_bios_dat() && !has_bios {
            list.push(Needed { system, bios: true });
        }
    }
    out
}

/// The DAT folder momrom uses when `--dat` is not given, in the platform's
/// data folder: `$XDG_DATA_HOME/momrom/dats` or `~/.local/share/momrom/dats`
/// on Linux, `~/Library/Application Support/momrom/dats` on macOS and
/// `%APPDATA%\momrom\dats` on Windows. Not the cache folder: the DATs are
/// the user's downloads, and a cache may be deleted at any time. `None` if
/// that folder cannot be found.
pub fn default_dir() -> Option<PathBuf> {
    let env = |name| {
        std::env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let dir = if cfg!(windows) {
        env("APPDATA")?
    } else if cfg!(target_os = "macos") {
        env("HOME")?.join("Library").join("Application Support")
    } else {
        env("XDG_DATA_HOME").or_else(|| env("HOME").map(|h| h.join(".local").join("share")))?
    };
    Some(dir.join("momrom").join("dats"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dat(system: System, bios_only: bool, with_bios_dat: bool) -> Dat {
        Dat {
            system,
            header_name: system.dat_name().to_string(),
            version: None,
            source: None,
            games: Vec::new(),
            groups: Vec::new(),
            warnings: Vec::new(),
            bios_only,
            with_bios_dat,
            form: Default::default(),
        }
    }

    #[test]
    fn lists_what_is_missing_by_site() {
        let dats = [
            dat(System::Snes, false, false),
            dat(System::PlayStation, false, false),
        ];
        let got = needed(
            [
                System::Snes,
                System::Psp,
                System::GameBoy,
                System::PlayStation,
            ],
            &dats,
        );
        assert_eq!(
            got.no_intro,
            [Needed {
                system: System::GameBoy,
                bios: false
            }]
        );
        assert_eq!(
            got.redump,
            [
                Needed {
                    system: System::PlayStation,
                    bios: true
                },
                Needed {
                    system: System::Psp,
                    bios: false
                },
            ]
        );
    }

    #[test]
    fn a_bios_dat_alone_still_needs_the_main_dat() {
        let got = needed(
            [System::PlayStation],
            &[dat(System::PlayStation, true, true)],
        );
        assert_eq!(
            got.redump,
            [Needed {
                system: System::PlayStation,
                bios: false
            }]
        );
        let none = needed(
            [System::PlayStation],
            &[dat(System::PlayStation, false, true)],
        );
        assert!(none.is_empty());
    }
}
