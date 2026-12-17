//! Where a verified BIOS file goes below `bios/` (issues #24 and #59).
//!
//! The two commands lay `bios/` out for their two purposes (Chris,
//! 2026-12-17):
//!
//! **`clean` keeps every BIOS** momrom can prove (by its checksum), in one
//! place each, in a folder for its system, `bios/<system folder>/` (Chris,
//! 2026-12-13: a tidy folder the user keeps):
//!
//! - **Under the name an emulator looks for**, when a rule below picks out
//!   exactly one entry of the user's DAT for that name: `bios/gba/gba_bios.bin`,
//!   `bios/psx/scph5501.bin`. These are libretro's names, which Batocera,
//!   Knulli, Recalbox, ROCKNIX, muOS, RetroDECK and others use too.
//! - **Otherwise under its own name from the DAT**:
//!   `bios/<system folder>/<ROM name>`, e.g. `bios/nds/...`. The file is
//!   kept, so the user never loses a BIOS they had.
//!
//! **`1g1r` lays `bios/` out as Batocera and Knulli read it**, so the
//! output can be copied onto a device as it is (see [`device_names`]). A
//! BIOS is copied only where an emulator reads it:
//!
//! - **Under the name a rule gives it, directly in `bios/`**:
//!   `bios/gba_bios.bin`, `bios/scph5501.bin`. A few emulators want a folder
//!   of their own: Dolphin reads the GameCube's boot ROM from one folder per
//!   region, `bios/GC/<region>/IPL.bin`, and both NTSC regions want the same
//!   file, so `1g1r` copies it to both (Chris, 2026-12-17).
//! - **Under its DAT name in its system's folder**, for a system whose
//!   emulator reads every file there (`bios_folder` in the system table:
//!   PCSX2 reads `bios/ps2/`).
//! - **Otherwise not at all**: no emulator would find it. It stays in the
//!   input, and `clean` keeps it.
//!
//! The rules hold only the emulators' side, from their documentation: the
//! file name, and what the file is, described as hardware (which device,
//! which part of it, which region, which version). They hold no DAT entry
//! names, checksums or other data from the DATs (Chris, 2026-12-13). Which
//! entry a rule means is worked out when momrom runs, from the user's own
//! DAT: from the names of its entries, read the way momrom reads every name
//! (the title, `(Europe)`, `(Rev 1)`), or for Redump's short BIOS names by
//! their scheme (`<console>-<version><region>`, see [`Coded`]).
//!
//! A rule never guesses. An entry with a type tag (beta, prototype, ...), an
//! alternative or bad dump, or a word the rule does not expect does not
//! match it. If no entry matches, or two match equally well, no entry gets
//! the name. A mistake can therefore only leave a file under its DAT name
//! (or, in `1g1r`, out), never put a file under a name that belongs to
//! another one.

use crate::dat::{Dat, Game, System};

/// What an emulator looks for, described from its side.
enum Rule {
    /// A file from a No-Intro DAT, named `[BIOS] <title> (<regions>) (<revision>)`.
    /// It matches an entry whose title is `device` followed by `part`
    /// (`Boot ROM`), from exactly `regions`, with exactly `revision`
    /// (`None`: no revision tag), and, if `tag` is given, with that tag
    /// (a chip's number). Emulators that check what they are given want one
    /// exact version, so the rule names it rather than taking the newest.
    /// `files` are the names below `bios/` (see [`device_names`]).
    Named {
        device: Device,
        part: &'static str,
        regions: &'static [&'static str],
        revision: Option<&'static [u32]>,
        tag: Option<&'static str>,
        files: &'static [&'static str],
    },
    /// A file from a Redump BIOS DAT, whose entries are named by a scheme
    /// rather than in words (see [`Coded`]). It matches an entry from
    /// `area` with `version`.
    Coded {
        area: Area,
        version: Version,
        files: &'static [&'static str],
    },
}

impl Rule {
    /// The names below `bios/` an emulator reads the file from: usually
    /// one plain file name, a path with folders where the emulator wants a
    /// folder of its own (`GC/USA/IPL.bin`), and more than one where it
    /// wants the same file in several places.
    fn files(&self) -> &'static [&'static str] {
        match self {
            Rule::Named { files, .. } | Rule::Coded { files, .. } => files,
        }
    }
}

/// The hardware a BIOS belongs to, as the title of a No-Intro entry names
/// it.
#[derive(Clone, Copy)]
enum Device {
    /// A system from the table, by any of its names (short name, aliases,
    /// the device in its DAT names), with or without the DAT's maker in
    /// front: `Nintendo Game Boy`, `Sega CD`, `Magnavox Odyssey2`.
    System(System),
    /// A product that is not a system of its own (an add-on, a console
    /// model), by its name, and the system whose games need it.
    Product(&'static str, System),
}

/// Where a console was sold, as Redump's short BIOS names say it: by
/// region, or by TV standard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Area {
    America,
    Europe,
    Japan,
    Pal,
    Ntsc,
}

/// Which version of a coded BIOS a rule wants.
enum Version {
    /// Exactly this one, written as Redump writes it without the point:
    /// `30` is version 3.0. For emulators that accept only one version.
    /// An entry for one board revision (`gc-ntsc-12-001`) is not it.
    Is(u32),
    /// This version from this board revision (`gc-ntsc-12-101`: version
    /// 1.2 from board 101), where Redump lists the version once per board.
    OnBoard(u32, u16),
}

use Version::{Is, OnBoard};

/// A named rule with no part, tag or revision, from `regions`.
const fn named(
    device: Device,
    regions: &'static [&'static str],
    files: &'static [&'static str],
) -> Rule {
    Rule::Named {
        device,
        part: "",
        regions,
        revision: None,
        tag: None,
        files,
    }
}

/// The rules for each system, in no particular order. Each name below
/// `bios/` appears once, in all systems' rules together, since `1g1r` puts
/// them side by side. The versions are those the emulators' documentation names
/// (and Batocera checks); `check_dats --bios-list` compares them with a
/// front end's list.
fn rules(system: System) -> Vec<Rule> {
    use Area::*;
    use Device::{Product, System as Sys};
    use Rule::{Coded as C, Named as N};
    const WORLD: &[&str] = &["World"];
    match system {
        System::GameBoy => vec![N {
            device: Sys(System::GameBoy),
            part: "Boot ROM",
            regions: WORLD,
            revision: Some(&[1]),
            tag: None,
            files: &["gb_bios.bin"],
        }],
        System::GameBoyColor => vec![N {
            device: Sys(System::GameBoyColor),
            part: "Boot ROM",
            regions: WORLD,
            revision: Some(&[1]),
            tag: None,
            files: &["gbc_bios.bin"],
        }],
        System::GameBoyAdvance => vec![N {
            device: Sys(System::GameBoyAdvance),
            part: "Boot ROM",
            regions: WORLD,
            revision: None,
            tag: None,
            files: &["gba_bios.bin"],
        }],
        // melonDS boots a game the way the console does with both of the
        // console's boot ROMs. A firmware image is optional (melonDS builds
        // its own), and the DATs list many, so none is named `firmware.bin`.
        System::NintendoDs => vec![
            N {
                device: Sys(System::NintendoDs),
                part: "ARM7 Boot ROM",
                regions: WORLD,
                revision: None,
                tag: None,
                files: &["bios7.bin"],
            },
            N {
                device: Sys(System::NintendoDs),
                part: "ARM9 Boot ROM",
                regions: WORLD,
                revision: None,
                tag: None,
                files: &["bios9.bin"],
            },
        ],
        System::Nintendo64Dd => vec![N {
            device: Sys(System::Nintendo64Dd),
            part: "IPL",
            regions: &["Japan"],
            revision: Some(&[1, 2]),
            tag: None,
            files: &["64DD_IPL.bin"],
        }],
        // The CD add-on's BIOS files are in the cartridge console's DAT.
        // Genesis Plus GX wants one per region; the American one is from
        // the second model.
        System::MegaDrive => vec![
            named(Sys(System::MegaCd), &["Europe"], &["bios_CD_E.bin"]),
            N {
                device: Sys(System::MegaCd),
                part: "2",
                regions: &["USA"],
                revision: Some(&[1]),
                tag: None,
                files: &["bios_CD_U.bin"],
            },
            N {
                device: Sys(System::MegaCd),
                part: "",
                regions: &["Japan"],
                revision: Some(&[5]),
                tag: None,
                files: &["bios_CD_J.bin"],
            },
        ],
        // The CD add-on's system card, version 3.0, for CD games.
        System::PcEngine => vec![N {
            device: Product("Super CD-ROM System", System::PcEngineCd),
            part: "",
            regions: &["Japan"],
            revision: Some(&[3, 0]),
            tag: None,
            files: &["syscard3.pce"],
        }],
        System::Atari5200 => vec![named(Sys(System::Atari5200), &["USA"], &["5200.rom"])],
        // blueMSX, Batocera's emulator for it, reads the BIOS from its own
        // machine folder. (So `clean` keeps it under its DAT name.)
        System::ColecoVision => vec![named(
            Sys(System::ColecoVision),
            &["USA", "Europe"],
            &["Machines/COL - ColecoVision/coleco.rom"],
        )],
        System::Intellivision => vec![
            N {
                device: Sys(System::Intellivision),
                part: "Executive ROM",
                regions: WORLD,
                revision: None,
                tag: None,
                files: &["exec.bin"],
            },
            N {
                device: Sys(System::Intellivision),
                part: "Graphic ROM",
                regions: WORLD,
                revision: None,
                tag: None,
                files: &["grom.bin"],
            },
        ],
        System::Odyssey2 => vec![
            named(Sys(System::Odyssey2), &["USA", "Europe"], &["o2rom.bin"]),
            named(
                Product("Philips C52", System::Odyssey2),
                &["France"],
                &["c52.bin"],
            ),
        ],
        System::VideopacPlus => vec![
            named(Sys(System::VideopacPlus), &["Europe"], &["g7400.bin"]),
            named(
                Product("Brandt Jopac", System::VideopacPlus),
                &["France"],
                &["jopac.bin"],
            ),
        ],
        // The console's chips, named by their part numbers.
        System::ChannelF => vec![
            N {
                device: Sys(System::ChannelF),
                part: "",
                regions: &["USA"],
                revision: None,
                tag: Some("SL31253"),
                files: &["sl31253.bin"],
            },
            N {
                device: Sys(System::ChannelF),
                part: "",
                regions: &["USA"],
                revision: None,
                tag: Some("SL31254"),
                files: &["sl31254.bin"],
            },
            N {
                device: Sys(System::ChannelF),
                part: "",
                regions: &["USA"],
                revision: None,
                tag: Some("SL90025"),
                files: &["sl90025.bin"],
            },
        ],
        // The 1.6.6 firmware from 2003, as a file of its own.
        System::Gp32 => vec![N {
            device: Sys(System::Gp32),
            part: "",
            regions: &["Europe"],
            revision: Some(&[1, 6, 6]),
            tag: Some("2003-05-21"),
            files: &["gp32166m.bin"],
        }],
        System::SuperCassetteVision => vec![named(
            Sys(System::SuperCassetteVision),
            &["Japan", "France"],
            &["upd7801g.s01"],
        )],
        // The names are those of a console model sold with that version.
        // Beetle PSX accepts only version 3.0 of each region.
        System::PlayStation => vec![
            C {
                area: Japan,
                version: Is(30),
                files: &["scph5500.bin"],
            },
            C {
                area: America,
                version: Is(30),
                files: &["scph5501.bin"],
            },
            C {
                area: Europe,
                version: Is(30),
                files: &["scph5502.bin"],
            },
            C {
                area: America,
                version: Is(22),
                files: &["scph1001.bin"],
            },
            C {
                area: America,
                version: Is(41),
                files: &["scph7001.bin"],
            },
            C {
                area: America,
                version: Is(45),
                files: &["scph101.bin"],
            },
        ],
        // Dolphin reads the console's boot ROM (IPL) from one folder per
        // region, as Batocera and Knulli lay it out. It accepts every
        // retail version; the rules name the one Batocera checks: 1.2,
        // and for NTSC the one from the later board (DOL-101). Both NTSC
        // regions read the same file, so it goes to both folders.
        // A name with folders is never a name in `clean`'s tidy layout (see
        // [`standard_name`]), so there GameCube's BIOS files keep their DAT
        // names in `bios/gamecube/`.
        System::GameCube => vec![
            C {
                area: Ntsc,
                version: OnBoard(12, 101),
                files: &["GC/USA/IPL.bin", "GC/JAP/IPL.bin"],
            },
            C {
                area: Pal,
                version: Is(12),
                files: &["GC/EUR/IPL.bin"],
            },
        ],
        _ => vec![],
    }
}

/// What a Redump BIOS name says: `ps-30a` is version 3.0 for America,
/// `ps2-0230e-20080220` version 2.30 for Europe from that date, `gc-pal-12`
/// version 1.2 for PAL consoles, `gc-ntsc-12-101` version 1.2 for NTSC
/// consoles with board 101. A name with anything else in it (a DVD drive's
/// firmware, a development unit) is `None`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Coded {
    pub area: Area,
    pub version: u32,
    /// The board revision, for a version Redump lists once per board.
    pub board: Option<u16>,
}

impl Coded {
    pub fn parse(name: &str) -> Option<Coded> {
        let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        let console = |s: &str| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        };
        let date = |s: &str| s.len() == 8 && digits(s);
        let parts: Vec<&str> = name.split('-').collect();
        let board = match parts.as_slice() {
            [_, "pal" | "ntsc", _, board] if board.len() == 3 && digits(board) => {
                Some(board.parse().ok()?)
            }
            _ => None,
        };
        let parts = if board.is_some() {
            &parts[..3]
        } else {
            &parts[..]
        };
        let (area, version) = match parts {
            // `<console>-<TV standard>-<version>`, maybe followed by a
            // board revision.
            [c, standard, version] if console(c) && (*standard == "pal" || *standard == "ntsc") => {
                let area = if *standard == "pal" {
                    Area::Pal
                } else {
                    Area::Ntsc
                };
                (area, *version)
            }
            // `<console>-<version><region>`, maybe followed by a date.
            [c, code] | [c, code, _] if console(c) && parts.get(2).is_none_or(|d| date(d)) => {
                let (version, region) = code.split_at(code.len().checked_sub(1)?);
                let area = match region {
                    "a" => Area::America,
                    "e" => Area::Europe,
                    "j" => Area::Japan,
                    _ => return None,
                };
                (area, version)
            }
            _ => return None,
        };
        if !digits(version) {
            return None;
        }
        Some(Coded {
            area,
            version: version.parse().ok()?,
            board,
        })
    }
}

/// Whether the Redump BIOS entry `game` is the firmware of the console's
/// disc drive rather than the console's BIOS: `ps2-dvd-302e`,
/// `gc-nr-dvd-20010608`. No emulator reads it, even one that reads every
/// file in its folder.
pub fn is_drive_firmware(game: &Game) -> bool {
    let mut parts = game.name.split('-').skip(1);
    match parts.next() {
        Some("dvd") => true,
        Some("nr") => parts.next() == Some("dvd"),
        _ => false,
    }
}

/// Whether `game` may be picked by a rule at all: an ordinary release, with
/// no type tag (beta, prototype, ...), alternative or bad dump, and no tag
/// momrom does not know but `tag`.
fn plain(game: &Game, tag: Option<&str>) -> bool {
    let t = &game.tags;
    let unknown_ok = match tag {
        None => t.other.is_empty(),
        Some(tag) => t.other.iter().all(|o| o == tag),
    };
    t.types.is_empty()
        && !t.alt
        && !t.bad_dump
        && !t.unlicensed
        && !t.aftermarket
        && !t.rerelease
        && unknown_ok
}

/// Whether `game`'s tags hold `tag`.
fn has_tag(game: &Game, tag: &str) -> bool {
    game.tags
        .other
        .iter()
        .chain(&game.tags.features)
        .any(|t| t == tag)
}

/// Whether the title `title` names `device` followed by `part`.
fn names_device(dat: &Dat, title: &str, device: Device, part: &str) -> bool {
    let eq = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    let with_part = |name: &str| {
        if part.is_empty() {
            name.to_string()
        } else {
            format!("{name} {part}")
        }
    };
    match device {
        Device::Product(name, _) => eq(title, &with_part(name)),
        Device::System(device) => {
            let info = device.info();
            let maker = dat.system.info().dat_name.split(" - ").next().unwrap_or("");
            // The device as its DAT names call it: `Magnavox - Odyssey2`.
            let in_dat_names = std::iter::once(info.dat_name)
                .chain(info.other_dat_names.iter().copied())
                .filter_map(|n| n.split_once(" - ").map(|(_, rest)| rest));
            let mut names = std::iter::once(info.short_name)
                .chain(info.aliases.iter().copied())
                .chain(in_dat_names);
            names.any(|name| {
                let full = with_part(name);
                eq(title, &full)
                    || title
                        .strip_prefix(maker)
                        .and_then(|t| t.strip_prefix(' '))
                        .is_some_and(|t| eq(t, &full))
            })
        }
    }
}

/// The BIOS entries of `dat` that `rule` picks out, and how good each is
/// (higher is better).
fn candidates<'d>(dat: &'d Dat, rule: &Rule) -> Vec<(&'d Game, Vec<u32>)> {
    let bios = dat.games.iter().filter(|g| g.is_bios);
    match rule {
        Rule::Named {
            device,
            part,
            regions,
            revision,
            tag,
            ..
        } => bios
            .filter(|g| plain(g, *tag) && tag.is_none_or(|t| has_tag(g, t)))
            .filter(|g| names_device(dat, &g.tags.title, *device, part))
            .filter(|g| g.tags.regions == *regions)
            .filter(|g| g.tags.revision.as_ref().map(|r| r.0.as_slice()) == *revision)
            .map(|g| (g, Vec::new()))
            .collect(),
        Rule::Coded { area, version, .. } => bios
            .filter(|g| plain(g, None))
            .filter_map(|g| Some((g, Coded::parse(&g.name)?)))
            .filter(|(_, c)| {
                c.area == *area
                    && match version {
                        Is(v) => c.version == *v && c.board.is_none(),
                        OnBoard(v, b) => c.version == *v && c.board == Some(*b),
                    }
            })
            .map(|(g, c)| (g, vec![c.version]))
            .collect(),
    }
}

/// The one entry `rule` picks: the best candidate, if no other is as good.
fn pick<'d>(dat: &'d Dat, rule: &Rule) -> Option<&'d Game> {
    let found = candidates(dat, rule);
    let best = found.iter().map(|(_, rank)| rank).max()?;
    let mut top = found.iter().filter(|(_, rank)| rank == best);
    let (game, _) = top.next()?;
    top.next().is_none().then_some(*game)
}

/// The name an emulator looks for the BIOS entry `game` of `dat` under, if
/// a rule picks it and gives it one plain file name. `clean` copies it to
/// `bios/<system folder>/<name>`.
pub fn standard_name(dat: &Dat, game: &Game) -> Option<&'static str> {
    match picked_by(dat, game)?.files() {
        [name] if !name.contains('/') => Some(name),
        _ => None,
    }
}

/// Where `1g1r` copies the BIOS entry `game` of `dat`: the names below
/// `bios/` the rule that picks it gives (`gba_bios.bin`,
/// `GC/USA/IPL.bin`), in the layout Batocera and Knulli read. Empty if no
/// rule picks it.
pub fn device_names(dat: &Dat, game: &Game) -> &'static [&'static str] {
    picked_by(dat, game).map_or(&[], |rule| rule.files())
}

/// The system whose games need the BIOS entry `game` of `dat`: the device
/// of the rule that picks it (a CD add-on's BIOS in a cartridge system's
/// DAT is for the CD system), otherwise the DAT's own system.
pub fn system_of(dat: &Dat, game: &Game) -> System {
    match picked_by(dat, game) {
        Some(Rule::Named {
            device: Device::System(system) | Device::Product(_, system),
            ..
        }) => system,
        _ => dat.system,
    }
}

/// The rule that picks the BIOS entry `game` of `dat`, if any.
fn picked_by(dat: &Dat, game: &Game) -> Option<Rule> {
    if !game.is_bios {
        return None;
    }
    rules(dat.system)
        .into_iter()
        .find(|rule| pick(dat, rule).is_some_and(|g| g.name == game.name))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A No-Intro DAT for `system` with BIOS entries named `names`.
    fn no_intro(system: System, names: &[&str]) -> Dat {
        let games: String = names
            .iter()
            .enumerate()
            .map(|(i, n)| {
                format!(
                    r#"<game name="{n}" id="{i:04}" isbios="yes"><description>{n}</description><rom name="{n}.bin" size="4" crc="{i:08x}"/></game>"#
                )
            })
            .collect();
        let header = system.info().dat_name;
        Dat::parse_str(&format!(
            r#"<?xml version="1.0"?><datafile><header><name>{header} (Parent-Clone)</name><homepage>No-Intro</homepage></header>{games}</datafile>"#
        ))
        .unwrap()
    }

    /// A Redump BIOS DAT for `system` with entries named `names`.
    fn redump(system: System, names: &[&str]) -> Dat {
        let header = system.info().dat_name;
        let games: String = names
            .iter()
            .enumerate()
            .map(|(i, n)| {
                format!("game (\n\tname \"{n}\"\n\trom ( name {n}.bin size 4 crc {i:08x} )\n)\n")
            })
            .collect();
        Dat::parse_str(&format!(
            "clrmamepro (\n\tname \"{header} - BIOS Images\"\n\tauthor \"redump.org\"\n)\n{games}"
        ))
        .unwrap()
    }

    /// The name each entry of `dat` gets, in DAT order.
    fn names(dat: &Dat) -> Vec<Option<&'static str>> {
        dat.games.iter().map(|g| standard_name(dat, g)).collect()
    }

    #[test]
    fn redump_bios_names_are_read_by_their_scheme() {
        let c = |area, version| {
            Some(Coded {
                area,
                version,
                board: None,
            })
        };
        assert_eq!(Coded::parse("ps-30a"), c(Area::America, 30));
        assert_eq!(Coded::parse("psone-45e"), c(Area::Europe, 45));
        assert_eq!(Coded::parse("ps2-0230j-20080220"), c(Area::Japan, 230));
        assert_eq!(Coded::parse("gc-pal-12"), c(Area::Pal, 12));
        assert_eq!(Coded::parse("gc-ntsc-10"), c(Area::Ntsc, 10));
        assert_eq!(
            Coded::parse("gc-ntsc-12-101"),
            Some(Coded {
                area: Area::Ntsc,
                version: 12,
                board: Some(101)
            })
        );
        // Anything the scheme does not explain is not read.
        for name in [
            "gc-ntsc-12-1",
            "gc-ntsc-12-001-x",
            "ps2-dvd-302e",
            "gc-npdp-pal",
            "gc-tdev",
            "ps-30x",
            "ps-a",
            "ps-30a-1",
            "PS-30A",
            "[BIOS] Boot (Japan)",
        ] {
            assert_eq!(Coded::parse(name), None, "{name}");
        }
    }

    #[test]
    fn a_named_rule_takes_the_exact_plain_revision_of_the_device_itself() {
        let dat = no_intro(
            System::GameBoy,
            &[
                "[BIOS] Nintendo Game Boy Boot ROM (World)",
                "[BIOS] Nintendo Game Boy Boot ROM (World) (Rev 1)",
                "[BIOS] Nintendo Game Boy Boot ROM (World) (Rev 2) (Proto)",
                "[BIOS] Nintendo Super Game Boy Boot ROM (World)",
                "[BIOS] Nintendo Game Boy Color Boot ROM (World)",
            ],
        );
        assert_eq!(names(&dat), [None, Some("gb_bios.bin"), None, None, None]);

        // Without the maker in front, too.
        let dat = no_intro(
            System::GameBoyAdvance,
            &["[BIOS] Game Boy Advance Boot ROM (World)"],
        );
        assert_eq!(names(&dat), [Some("gba_bios.bin")]);
    }

    #[test]
    fn two_entries_that_fit_equally_well_get_no_name() {
        let dat = no_intro(
            System::GameBoyAdvance,
            &[
                "[BIOS] Nintendo Game Boy Advance Boot ROM (Japan)",
                "[BIOS] Nintendo Game Boy Advance Boot ROM (USA)",
            ],
        );
        assert_eq!(names(&dat), [None, None]);
    }

    #[test]
    fn parts_and_regions_pick_one_entry_each() {
        let dat = no_intro(
            System::NintendoDs,
            &[
                "[BIOS] Nintendo DS ARM7 Boot ROM (World)",
                "[BIOS] Nintendo DS ARM9 Boot ROM (World)",
                "[BIOS] Nintendo DS Firmware (World) (2005-12-07)",
            ],
        );
        assert_eq!(names(&dat), [Some("bios7.bin"), Some("bios9.bin"), None]);

        // The CD add-on's names come from its own row in the system table,
        // and each rule names the exact revision.
        let dat = no_intro(
            System::MegaDrive,
            &[
                "[BIOS] Mega-CD (Europe)",
                "[BIOS] Sega CD (USA)",
                "[BIOS] Sega CD 2 (USA) (Rev A)",
                "[BIOS] Mega-CD (Japan) (Rev E)",
                "[BIOS] Mega-CD (Japan) (Rev H)",
                "[BIOS] Mega-CD 2 (Europe)",
                "[BIOS] Mega-CD (Europe, Asia)",
            ],
        );
        assert_eq!(
            names(&dat),
            [
                Some("bios_CD_E.bin"),
                None,
                Some("bios_CD_U.bin"),
                Some("bios_CD_J.bin"),
                None,
                None,
                None
            ]
        );
    }

    #[test]
    fn products_chips_and_the_device_names_in_dat_names_are_recognized() {
        let dat = no_intro(
            System::ChannelF,
            &[
                "[BIOS] Fairchild Channel F (USA) (SL31253)",
                "[BIOS] Fairchild Channel F (USA) (SL90025)",
                "[BIOS] Fairchild Channel F (USA)",
            ],
        );
        assert_eq!(
            names(&dat),
            [Some("sl31253.bin"), Some("sl90025.bin"), None]
        );

        // `Odyssey2` is how its DAT name spells the device.
        let dat = no_intro(
            System::Odyssey2,
            &[
                "[BIOS] Magnavox Odyssey2 (USA, Europe)",
                "[BIOS] Philips C52 (France)",
                "[BIOS] Philips C52 (Germany)",
            ],
        );
        assert_eq!(names(&dat), [Some("o2rom.bin"), Some("c52.bin"), None]);

        let dat = no_intro(
            System::PcEngine,
            &[
                "[BIOS] Super CD-ROM System (Japan) (En) (v3.0)",
                "[BIOS] CD-ROM System (Japan) (En) (v2.1)",
            ],
        );
        assert_eq!(names(&dat), [Some("syscard3.pce"), None]);
    }

    #[test]
    fn a_rule_can_pick_one_build_by_its_date() {
        let dat = no_intro(
            System::Gp32,
            &[
                "[BIOS] GamePark GP32 (Europe) (v1.6.6)",
                "[BIOS] GamePark GP32 (Europe) (v1.6.6) (2003-05-21)",
                "[BIOS] GamePark GP32 (Europe) (v1.6.6) (2004-10-10)",
                "[BIOS] GamePark GP32 (Europe) (v1.6.6) (Beta)",
            ],
        );
        assert_eq!(names(&dat), [None, Some("gp32166m.bin"), None, None]);
    }

    #[test]
    fn a_disc_drives_firmware_is_told_apart_by_its_name() {
        let dat = redump(
            System::PlayStation2,
            &["ps2-dvd-302e", "ps2-0230a-20080220", "ps2-0100jd-20000117"],
        );
        let firmware: Vec<_> = dat.games.iter().map(is_drive_firmware).collect();
        assert_eq!(firmware, [true, false, false]);
        let dat = redump(System::GameCube, &["gc-nr-dvd-20010608", "gc-ntsc-10"]);
        let firmware: Vec<_> = dat.games.iter().map(is_drive_firmware).collect();
        assert_eq!(firmware, [true, false]);
    }

    #[test]
    fn a_bios_is_for_the_system_its_rule_names() {
        let systems =
            |dat: &Dat| -> Vec<System> { dat.games.iter().map(|g| system_of(dat, g)).collect() };
        // A CD add-on's BIOS in the cartridge system's DAT is for the CD
        // system; one no rule picks stays with its DAT's system.
        let dat = no_intro(
            System::MegaDrive,
            &["[BIOS] Mega-CD (Europe)", "[BIOS] Mega-CD (Europe, Asia)"],
        );
        assert_eq!(systems(&dat), [System::MegaCd, System::MegaDrive]);
        let dat = no_intro(
            System::PcEngine,
            &["[BIOS] Super CD-ROM System (Japan) (En) (v3.0)"],
        );
        assert_eq!(systems(&dat), [System::PcEngineCd]);
        let dat = no_intro(
            System::GameBoyAdvance,
            &["[BIOS] Nintendo Game Boy Advance Boot ROM (World)"],
        );
        assert_eq!(systems(&dat), [System::GameBoyAdvance]);
    }

    #[test]
    fn coded_rules_take_an_exact_version() {
        let dat = redump(
            System::PlayStation,
            &[
                "ps-22a",
                "ps-30a",
                "ps-30e",
                "ps-30j",
                "ps-41a",
                "ps-41e",
                "psone-45a",
            ],
        );
        assert_eq!(
            names(&dat),
            [
                Some("scph1001.bin"),
                Some("scph5501.bin"),
                Some("scph5502.bin"),
                Some("scph5500.bin"),
                Some("scph7001.bin"),
                None,
                Some("scph101.bin")
            ]
        );

        let dat = redump(
            System::GameCube,
            &[
                "gc-ntsc-11",
                "gc-ntsc-12-001",
                "gc-pal-10",
                "gc-pal-12",
                "gc-pal-11",
                "gc-npdp-pal",
            ],
        );
        // A name with folders is not a name in `clean`'s layout, but
        // `1g1r` copies the boot ROM to each folder that reads it.
        assert_eq!(names(&dat), [None, None, None, None, None, None]);
        let gc = dat.games.iter().map(|g| device_names(&dat, g));
        let gc: Vec<_> = gc.collect();
        let none: &[&str] = &[];
        assert_eq!(gc, [none, none, none, &["GC/EUR/IPL.bin"], none, none]);
        // NTSC 1.2 is listed once per board; the rule names board 101.
        let dat = redump(
            System::GameCube,
            &["gc-ntsc-10", "gc-ntsc-12-001", "gc-ntsc-12-101"],
        );
        let gc: Vec<_> = dat.games.iter().map(|g| device_names(&dat, g)).collect();
        assert_eq!(gc, [none, none, &["GC/USA/IPL.bin", "GC/JAP/IPL.bin"]]);

        // PCSX2 reads every BIOS in its folder, so it needs no rule.
        let dat = redump(System::PlayStation2, &["ps2-0230a-20080220"]);
        assert_eq!(names(&dat), [None]);
    }

    #[test]
    fn no_two_rules_name_the_same_file() {
        // `1g1r` puts every rule's files side by side below `bios/`, so a
        // name may appear only once, in all systems' rules together
        // (compared without regard to case, for case-insensitive file
        // systems). Each part of a name is a plain file name.
        let mut seen = std::collections::BTreeMap::new();
        for system in &System::ALL {
            for rule in &rules(*system) {
                assert!(!rule.files().is_empty(), "{system:?}");
                for file in rule.files() {
                    if let Some(other) = seen.insert(file.to_lowercase(), *system) {
                        panic!("{file} for {other:?} and {system:?}");
                    }
                    for part in file.split('/') {
                        assert!(super::super::safe_name(part).is_some(), "{file}");
                    }
                }
            }
        }
        // A plain name is not also a folder of another name.
        for name in seen.keys() {
            assert!(
                !seen
                    .keys()
                    .any(|other| other.starts_with(&format!("{name}/"))),
                "{name}"
            );
        }
    }
}
