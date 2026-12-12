//! Which DATs the user still needs, and where to get them (issue #48).
//!
//! momrom never downloads a DAT. It tells the user which ones are missing
//! for the systems their input seems to hold, and which pages to open:
//! No-Intro's daily pack has every cartridge DAT in one zip, and Redump's
//! download page has a link per disc-based system.

use std::path::{Path, PathBuf};

use super::{Dat, DatGroup, System};

/// No-Intro's daily pack: every No-Intro DAT in one zip. The user picks
/// the type "P/C", then Request, then Download.
pub const NO_INTRO_DAILY_URL: &str =
    "https://datomatic.no-intro.org/index.php?page=download&op=daily";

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

/// The DAT folder momrom suggests when `--dat` is not given: `dats` next
/// to the input folder (`~/roms` -> `~/dats`), where the user sees it and
/// the next run finds it again without a setting. `None` if the input has
/// no parent folder.
pub fn default_dir(input: &Path) -> Option<PathBuf> {
    let input = std::fs::canonicalize(input).ok()?;
    Some(input.parent()?.join("dats"))
}

/// Why a folder cannot hold the DATs.
#[derive(Debug, thiserror::Error)]
pub enum DatFolderError {
    #[error("the DAT folder {} cannot be inside the input folder {}: momrom would read the DATs as ROMs. Give another one with --dat", dats.display(), input.display())]
    InsideInput { dats: PathBuf, input: PathBuf },
    #[error("the DAT folder {} cannot be inside the output folder {}. Give another one with --dat", dats.display(), output.display())]
    InsideOutput { dats: PathBuf, output: PathBuf },
    #[error("could not read {}: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

/// Check that a DAT folder momrom would create or use is neither the input
/// or output folder nor inside one of them. `momrom dats` has no output
/// folder.
pub fn check_dir(dats: &Path, input: &Path, output: Option<&Path>) -> Result<(), DatFolderError> {
    let real = |p: &Path| {
        crate::output::resolve(p).map_err(|source| DatFolderError::Io {
            path: p.to_path_buf(),
            source,
        })
    };
    let (dats_real, input_real) = (real(dats)?, real(input)?);
    if dats_real.starts_with(&input_real) {
        return Err(DatFolderError::InsideInput {
            dats: dats_real,
            input: input_real,
        });
    }
    if let Some(output) = output {
        let output_real = real(output)?;
        if dats_real.starts_with(&output_real) {
            return Err(DatFolderError::InsideOutput {
                dats: dats_real,
                output: output_real,
            });
        }
    }
    Ok(())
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
            also_read: Vec::new(),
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
    fn the_dat_folder_goes_next_to_the_input_and_never_inside_it_or_the_output() {
        let dir = std::env::temp_dir().join(format!("momrom-datdir-{}", std::process::id()));
        let input = dir.join("roms");
        std::fs::create_dir_all(&input).unwrap();
        let dats = default_dir(&input).unwrap();
        assert_eq!(dats, std::fs::canonicalize(&dir).unwrap().join("dats"));
        assert!(check_dir(&dats, &input, Some(&dir.join("out"))).is_ok());
        assert!(matches!(
            check_dir(&input.join("dats"), &input, Some(&dir.join("out"))),
            Err(DatFolderError::InsideInput { .. })
        ));
        assert!(matches!(
            check_dir(&dats, &input, Some(&dats)),
            Err(DatFolderError::InsideOutput { .. })
        ));
        // `momrom dats` has no output folder.
        assert!(check_dir(&dats, &input, None).is_ok());
        assert!(matches!(
            check_dir(&input.join("dats"), &input, None),
            Err(DatFolderError::InsideInput { .. })
        ));
        std::fs::remove_dir_all(&dir).unwrap();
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
