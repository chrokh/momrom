//! Where a verified BIOS file goes below `bios/` (issues #24 and #59).
//!
//! Every BIOS entry momrom can prove (by its checksum) is copied, to exactly
//! one place:
//!
//! - **Under the name an emulator looks for**, when a rule below picks out
//!   exactly one entry of the user's DAT for that name: `bios/gba_bios.bin`,
//!   `bios/scph5501.bin`, `bios/GC/EUR/IPL.bin`. libretro's cores look for
//!   BIOS files in one folder under fixed names, and the front ends built on
//!   them (Batocera, Knulli, Recalbox, ROCKNIX, muOS, RetroDECK and others)
//!   use the same `bios/` folder and names; a few emulators look in a folder
//!   of their own (Dolphin: one per region), written with `/`.
//! - **Otherwise under its own name from the DAT, in a folder for its
//!   system**: `bios/<system folder>/<ROM name>`, e.g. `bios/nds/...`. The
//!   file is kept, so the user never loses a BIOS they had, and an emulator
//!   that takes any file in its folder finds it there: PCSX2 reads every
//!   BIOS in `bios/ps2/`, so PlayStation 2 needs no rule at all.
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
//! the name, and every one goes to its system folder instead. A mistake can
//! therefore only put the right file under its DAT name, never a file under
//! a name that belongs to another one.

use crate::dat::{Dat, Game, System};

/// What an emulator looks for, described from its side.
enum Rule {
    /// A file from a No-Intro DAT, named `[BIOS] <title> (<region>) (Rev
    /// N)`. It matches an entry whose title is a name of `device` (its
    /// short name or an alias in the system table, with or without the
    /// DAT's maker in front, `Nintendo`), followed by `part` (`Boot ROM`),
    /// from `region` if one is given. Of the matches, the newest revision
    /// wins.
    Named {
        device: System,
        part: &'static str,
        region: Option<&'static str>,
        file: &'static str,
    },
    /// A file from a Redump BIOS DAT, whose entries are named by a scheme
    /// rather than in words (see [`Coded`]). It matches an entry from
    /// `area` with `version`, or the newest one from `area`.
    Coded {
        area: Area,
        version: Version,
        file: &'static str,
    },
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
    Is(u32),
    /// The newest one.
    Newest,
}

use Version::{Is, Newest};

/// The rules for each system, in no particular order. Each file name
/// appears once.
fn rules(system: System) -> &'static [Rule] {
    use Area::*;
    use Rule::{Coded as C, Named as N};
    match system {
        System::GameBoy => &[N {
            device: System::GameBoy,
            part: "Boot ROM",
            region: None,
            file: "gb_bios.bin",
        }],
        System::GameBoyColor => &[N {
            device: System::GameBoyColor,
            part: "Boot ROM",
            region: None,
            file: "gbc_bios.bin",
        }],
        System::GameBoyAdvance => &[N {
            device: System::GameBoyAdvance,
            part: "Boot ROM",
            region: None,
            file: "gba_bios.bin",
        }],
        // melonDS boots a game the way the console does with both of the
        // console's boot ROMs. A firmware image is optional (melonDS builds
        // its own), and the DATs list many, so none is named `firmware.bin`.
        System::NintendoDs => &[
            N {
                device: System::NintendoDs,
                part: "ARM7 Boot ROM",
                region: None,
                file: "bios7.bin",
            },
            N {
                device: System::NintendoDs,
                part: "ARM9 Boot ROM",
                region: None,
                file: "bios9.bin",
            },
        ],
        // The CD add-on's BIOS files are in the cartridge console's DAT.
        // Genesis Plus GX wants one per region.
        System::MegaDrive => &[
            N {
                device: System::MegaCd,
                part: "",
                region: Some("Europe"),
                file: "bios_CD_E.bin",
            },
            N {
                device: System::MegaCd,
                part: "",
                region: Some("USA"),
                file: "bios_CD_U.bin",
            },
            N {
                device: System::MegaCd,
                part: "",
                region: Some("Japan"),
                file: "bios_CD_J.bin",
            },
        ],
        // The names are those of a console model sold with that version.
        // Beetle PSX accepts only version 3.0 of each region.
        System::PlayStation => &[
            C {
                area: Japan,
                version: Is(30),
                file: "scph5500.bin",
            },
            C {
                area: America,
                version: Is(30),
                file: "scph5501.bin",
            },
            C {
                area: Europe,
                version: Is(30),
                file: "scph5502.bin",
            },
            C {
                area: America,
                version: Is(22),
                file: "scph1001.bin",
            },
            C {
                area: America,
                version: Is(41),
                file: "scph7001.bin",
            },
            C {
                area: America,
                version: Is(45),
                file: "scph101.bin",
            },
        ],
        // Dolphin looks for the console's boot ROM (IPL) in one folder per
        // region, which Batocera and Knulli keep as `bios/GC/<region>/`.
        // NTSC consoles (USA and JAP) exist in two board revisions of the
        // same version that the names do not tell apart, so they get no
        // rule (Chris, 2026-12-13); Dolphin starts games without an IPL.
        System::GameCube => &[C {
            area: Pal,
            version: Newest,
            file: "GC/EUR/IPL.bin",
        }],
        _ => &[],
    }
}

/// What a Redump BIOS name says: `ps-30a` is version 3.0 for America,
/// `ps2-0230e-20080220` version 2.30 for Europe from that date, `gc-pal-12`
/// version 1.2 for PAL consoles. A name with anything else in it (a DVD
/// drive's firmware, a development unit, a board revision) is `None`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Coded {
    pub area: Area,
    pub version: u32,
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
        let (area, version) = match parts.as_slice() {
            // `<console>-<TV standard>-<version>`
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
        })
    }
}

/// Whether `game` may be picked by a rule at all: an ordinary release, with
/// no type tag (beta, prototype, ...), alternative or bad dump, and no tag
/// momrom does not know.
fn plain(game: &Game) -> bool {
    let t = &game.tags;
    t.types.is_empty()
        && !t.alt
        && !t.bad_dump
        && !t.unlicensed
        && !t.aftermarket
        && !t.rerelease
        && t.other.is_empty()
}

/// Whether the title `title` names `device` followed by `part`, with or
/// without the DAT's maker in front.
fn names_device(dat: &Dat, title: &str, device: System, part: &str) -> bool {
    let info = device.info();
    let maker = dat.system.info().dat_name.split(" - ").next().unwrap_or("");
    let eq = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    std::iter::once(info.short_name)
        .chain(info.aliases.iter().copied())
        .any(|name| {
            let full = if part.is_empty() {
                name.to_string()
            } else {
                format!("{name} {part}")
            };
            eq(title, &full)
                || title
                    .strip_prefix(maker)
                    .and_then(|t| t.strip_prefix(' '))
                    .is_some_and(|t| eq(t, &full))
        })
}

/// The BIOS entries of `dat` that `rule` picks out, and how good each is
/// (higher is better).
fn candidates<'d>(dat: &'d Dat, rule: &Rule) -> Vec<(&'d Game, Vec<u32>)> {
    let bios = dat.games.iter().filter(|g| g.is_bios && plain(g));
    match rule {
        Rule::Named {
            device,
            part,
            region,
            ..
        } => bios
            .filter(|g| names_device(dat, &g.tags.title, *device, part))
            .filter(|g| region.is_none_or(|r| g.tags.regions == [r]))
            .map(|g| (g, g.tags.revision.clone().unwrap_or_default().0))
            .collect(),
        Rule::Coded { area, version, .. } => bios
            .filter_map(|g| Some((g, Coded::parse(&g.name)?)))
            .filter(|(_, c)| {
                c.area == *area
                    && match version {
                        Is(v) => c.version == *v,
                        Newest => true,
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

/// The name an emulator looks for the BIOS entry `game` of `dat` under,
/// below `bios/` (it may start with folders, separated by `/`), if a rule
/// picks it.
pub fn standard_name(dat: &Dat, game: &Game) -> Option<&'static str> {
    if !game.is_bios {
        return None;
    }
    rules(dat.system).iter().find_map(|rule| {
        let file = match rule {
            Rule::Named { file, .. } | Rule::Coded { file, .. } => *file,
        };
        pick(dat, rule)
            .filter(|g| g.name == game.name)
            .map(|_| file)
    })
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
        let c = |area, version| Some(Coded { area, version });
        assert_eq!(Coded::parse("ps-30a"), c(Area::America, 30));
        assert_eq!(Coded::parse("psone-45e"), c(Area::Europe, 45));
        assert_eq!(Coded::parse("ps2-0230j-20080220"), c(Area::Japan, 230));
        assert_eq!(Coded::parse("gc-pal-12"), c(Area::Pal, 12));
        assert_eq!(Coded::parse("gc-ntsc-10"), c(Area::Ntsc, 10));
        // Anything the scheme does not explain is not read.
        for name in [
            "gc-ntsc-12-001",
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
    fn a_named_rule_takes_the_newest_plain_revision_of_the_device_itself() {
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

        // The CD add-on's names come from its own row in the system table.
        let dat = no_intro(
            System::MegaDrive,
            &[
                "[BIOS] Mega-CD (Europe)",
                "[BIOS] Sega CD (USA)",
                "[BIOS] Mega-CD (Japan)",
                "[BIOS] Mega-CD (Japan) (Rev A)",
                "[BIOS] Mega-CD 2 (Europe)",
                "[BIOS] Mega-CD (Europe, Asia)",
            ],
        );
        assert_eq!(
            names(&dat),
            [
                Some("bios_CD_E.bin"),
                Some("bios_CD_U.bin"),
                None,
                Some("bios_CD_J.bin"),
                None,
                None
            ]
        );
    }

    #[test]
    fn coded_rules_take_an_exact_version_or_the_newest() {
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
        assert_eq!(
            names(&dat),
            [None, None, None, Some("GC/EUR/IPL.bin"), None, None]
        );

        // PCSX2 reads every BIOS in its folder, so it needs no rule.
        let dat = redump(System::PlayStation2, &["ps2-0230a-20080220"]);
        assert_eq!(names(&dat), [None]);
    }

    #[test]
    fn every_rule_names_one_file_with_plain_names() {
        for system in &System::ALL {
            let mut seen = std::collections::BTreeSet::new();
            for rule in rules(*system) {
                let (Rule::Named { file, .. } | Rule::Coded { file, .. }) = rule;
                assert!(seen.insert(*file), "{file} twice for {system:?}");
                for part in file.split('/') {
                    assert!(super::super::safe_name(part).is_some(), "{file}");
                }
            }
        }
    }
}
