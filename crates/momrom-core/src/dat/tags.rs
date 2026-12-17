//! Parsing the tags in No-Intro game names.
//!
//! No-Intro names follow a fixed convention:
//! `Title (Regions) (Languages) (Revision) (Status/Type...) [b]`, e.g.
//! `Space Station (Japan, USA) (En,Ja)` or `Star Pilot 2 (USA) (Proto 2)`.
//!
//! The first parenthesized group is always the region list. Other groups are
//! recognized by their shape. Unrecognized groups are kept in
//! [`NameTags::other`] so nothing is silently lost.

use std::fmt;
use std::str::FromStr;

/// Types of releases that are excluded by default. `--include` turns them
/// back on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ExcludableType {
    Demo,
    Sample,
    Kiosk,
    Promo,
    Beta,
    Proto,
    Program,
    Test,
    EnhancementChip,
    /// Unofficial releases: pirate copies (`(Pirate)` in No-Intro names).
    Unofficial,
    /// A game on a disc-based system with a part missing (a track, a cue
    /// sheet or a disc), so it cannot be played. Not a tag in the name:
    /// it depends on the files found.
    Incomplete,
}

impl ExcludableType {
    /// Every excludable type. All of them are excluded by default.
    pub const ALL: [ExcludableType; 11] = [
        ExcludableType::Demo,
        ExcludableType::Sample,
        ExcludableType::Kiosk,
        ExcludableType::Promo,
        ExcludableType::Beta,
        ExcludableType::Proto,
        ExcludableType::Program,
        ExcludableType::Test,
        ExcludableType::EnhancementChip,
        ExcludableType::Unofficial,
        ExcludableType::Incomplete,
    ];

    /// The name used on the command line, e.g. `enhancement-chip`.
    pub fn flag_name(self) -> &'static str {
        match self {
            ExcludableType::Demo => "demo",
            ExcludableType::Sample => "sample",
            ExcludableType::Kiosk => "kiosk",
            ExcludableType::Promo => "promo",
            ExcludableType::Beta => "beta",
            ExcludableType::Proto => "proto",
            ExcludableType::Program => "program",
            ExcludableType::Test => "test",
            ExcludableType::EnhancementChip => "enhancement-chip",
            ExcludableType::Unofficial => "unofficial",
            ExcludableType::Incomplete => "incomplete",
        }
    }
}

impl fmt::Display for ExcludableType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.flag_name())
    }
}

/// Error for an unknown `--include` value.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
    "unknown type `{0}` (expected one of: demo, sample, kiosk, promo, beta, proto, program, test, enhancement-chip, unofficial, incomplete)"
)]
pub struct UnknownType(pub String);

impl FromStr for ExcludableType {
    type Err = UnknownType;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let wanted = s.trim().to_ascii_lowercase().replace([' ', '_'], "-");
        ExcludableType::ALL
            .into_iter()
            .find(|t| t.flag_name() == wanted)
            .ok_or_else(|| UnknownType(s.to_string()))
    }
}

/// A revision or version, comparable so that the highest wins.
///
/// `(Rev 1)` -> `[1]`, `(Rev A)` -> `[1]`, `(v1.10)` -> `[1, 10]`.
/// A game without a revision tag compares lower than any revision.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Revision(pub Vec<u32>);

impl Revision {
    /// `1`, `A`, `1.1`, `2.00`, and versions with letters after the last
    /// number, such as `1.11B` or `1.00AI`. Each letter counts as one more
    /// part (`A` = 1), so `1.11B` is `1.11.2`.
    fn parse(s: &str) -> Option<Revision> {
        let mut out = Vec::new();
        let parts: Vec<&str> = s.split('.').collect();
        for (i, p) in parts.iter().enumerate() {
            let letter = |b: u8| u32::from(b - b'A') + 1;
            if let Ok(n) = p.parse::<u32>() {
                out.push(n);
            } else if p.len() == 1 && p.as_bytes()[0].is_ascii_uppercase() {
                out.push(letter(p.as_bytes()[0]));
            } else if i == parts.len() - 1 {
                let digits = p.trim_end_matches(|c: char| c.is_ascii_uppercase());
                let letters = &p[digits.len()..];
                if digits.is_empty() || letters.is_empty() {
                    return None;
                }
                out.push(digits.parse().ok()?);
                out.extend(letters.bytes().map(letter));
            } else {
                return None;
            }
        }
        (!out.is_empty()).then_some(Revision(out))
    }
}

/// Everything momrom reads from a No-Intro game name.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NameTags {
    /// The title without any tags, e.g. `Space Station`.
    pub title: String,
    /// Regions in the order No-Intro lists them, e.g. `["Japan", "USA"]`.
    pub regions: Vec<String>,
    /// Language codes, e.g. `["En", "Ja"]`. Empty when No-Intro omits them.
    pub languages: Vec<String>,
    /// `(Rev 1)`, `(Rev A)` or `(v1.1)`. `None` for the original release.
    pub revision: Option<Revision>,
    /// Types found in the name, e.g. `Beta` and `Proto`.
    pub types: Vec<ExcludableType>,
    /// An alternative dump of the same release: `(Alt)` or `(Alt 2)`.
    /// Ranked below a regular dump when everything else is equal.
    pub alt: bool,
    /// Unlicensed but sold in stores: `(Unl)`. Included by default; only
    /// recorded so it is not reported as an unrecognized tag.
    pub unlicensed: bool,
    /// Made for the console after its commercial life, e.g. homebrew sold on
    /// new cartridges: `(Aftermarket)`. Included by default, like igir.
    pub aftermarket: bool,
    /// A later re-release of the game, e.g. `(Virtual Console)`,
    /// `(Switch Online)` or a ROM taken from a collection. Ranked below an
    /// original release, but still a valid version of the game.
    pub rerelease: bool,
    /// The name is marked as a bad dump (`[b]`).
    pub bad_dump: bool,
    /// The name starts with `[BIOS]`.
    pub bios_prefix: bool,
    /// One disc of a game on several discs: `(Disc 1)`, `(Disc 2)`, ...
    /// Holds what follows `Disc `, e.g. `1` or `A`.
    pub disc: Option<String>,
    /// Known tags that do not affect selection: features such as
    /// `SGB Enhanced` and build dates such as `1993-04-11`.
    pub features: Vec<String>,
    /// Parenthesized groups that were not recognized.
    pub other: Vec<String>,
}

impl NameTags {
    /// Parse a No-Intro game name.
    pub fn parse(name: &str) -> NameTags {
        let mut tags = NameTags::default();
        let mut rest = name.trim();

        if let Some(stripped) = rest.strip_prefix("[BIOS]") {
            tags.bios_prefix = true;
            rest = stripped.trim_start();
        }

        let groups = bracket_groups(rest);

        // The region group is the first `(...)` made only of known region
        // names. Parentheses before it belong to the title, e.g.
        // `Sports Day - Football (Soccer) (Europe)`. If no group matches,
        // fall back to the first `(...)`.
        let is_paren = |g: &(usize, Group<'_>)| matches!(g.1, Group::Paren(_));
        let region_index = groups
            .iter()
            .position(|(_, g)| matches!(g, Group::Paren(s) if is_region_list(s)))
            .or_else(|| groups.iter().position(is_paren));

        let title_end = match region_index {
            Some(i) => groups[i].0,
            None => groups.first().map_or(rest.len(), |(pos, _)| *pos),
        };
        tags.title = rest[..title_end].trim().to_string();

        for (i, (_, group)) in groups.iter().enumerate() {
            if region_index.is_some_and(|r| i < r) && matches!(group, Group::Paren(_)) {
                continue; // part of the title
            }
            match *group {
                Group::Square(s) => {
                    if s == "b" {
                        tags.bad_dump = true;
                    } else {
                        tags.other.push(format!("[{s}]"));
                    }
                }
                Group::Paren(s) => {
                    if Some(i) == region_index {
                        tags.regions = s.split(',').map(|r| r.trim().to_string()).collect();
                    } else if is_language_list(s) {
                        // `En,Fr+En` (multi-game carts): union, in order.
                        for code in s.split([',', '+']) {
                            if !tags.languages.iter().any(|l| l == code) {
                                tags.languages.push(code.to_string());
                            }
                        }
                    } else if let Some(disc) = s.strip_prefix("Disc ").filter(|d| is_disc_label(d))
                    {
                        tags.disc = Some(disc.to_string());
                    } else if let Some(rev) = parse_revision(s) {
                        tags.revision = Some(rev);
                    } else if is_alt(s) {
                        tags.alt = true;
                    } else if s == "Unl" {
                        tags.unlicensed = true;
                    } else if s == "Aftermarket" {
                        tags.aftermarket = true;
                    } else if is_rerelease(s) {
                        tags.rerelease = true;
                    } else if is_feature(s) || is_build_date(s) {
                        tags.features.push(s.to_string());
                    } else {
                        let types = parse_types(s);
                        if types.is_empty() {
                            tags.other.push(s.to_string());
                        } else {
                            for t in types {
                                if !tags.types.contains(&t) {
                                    tags.types.push(t);
                                }
                            }
                        }
                    }
                }
            }
        }
        tags
    }
}

enum Group<'a> {
    Paren(&'a str),
    Square(&'a str),
}

/// Top-level `(...)` and `[...]` groups, in order, with the byte position
/// of each opening bracket.
fn bracket_groups(s: &str) -> Vec<(usize, Group<'_>)> {
    let mut groups = Vec::new();
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let (open, close) = match bytes[i] {
            b'(' => (b'(', b')'),
            b'[' => (b'[', b']'),
            _ => {
                i += 1;
                continue;
            }
        };
        let start = i + 1;
        let mut depth = 1;
        let mut j = start;
        while j < bytes.len() && depth > 0 {
            if bytes[j] == open {
                depth += 1;
            } else if bytes[j] == close {
                depth -= 1;
            }
            j += 1;
        }
        if depth > 0 {
            // Never closed, so it belongs to the title, e.g. the `(` in
            // `Game (^^; (Japan)`. Look for groups after it.
            i += 1;
            continue;
        }
        let end = j - 1;
        let inner = s[start..end].trim();
        groups.push((
            i,
            if open == b'(' {
                Group::Paren(inner)
            } else {
                Group::Square(inner)
            },
        ));
        i = j;
    }
    groups
}

/// Region names used in No-Intro names.
const REGIONS: &[&str] = &[
    "World",
    "Europe",
    "Asia",
    "USA",
    "Japan",
    "Korea",
    "China",
    "Taiwan",
    "Hong Kong",
    "Australia",
    "New Zealand",
    "Brazil",
    "Canada",
    "Mexico",
    "Latin America",
    "Argentina",
    "Chile",
    "Colombia",
    "Peru",
    "UK",
    "United Kingdom",
    "Ireland",
    "France",
    "Germany",
    "Austria",
    "Switzerland",
    "Italy",
    "Spain",
    "Portugal",
    "Netherlands",
    "Belgium",
    "Scandinavia",
    "Sweden",
    "Norway",
    "Denmark",
    "Finland",
    "Iceland",
    "Poland",
    "Czech",
    "Slovakia",
    "Hungary",
    "Greece",
    "Russia",
    "Ukraine",
    "Croatia",
    "Serbia",
    "Slovenia",
    "Romania",
    "Bulgaria",
    "Estonia",
    "Latvia",
    "Lithuania",
    "Turkey",
    "Israel",
    "India",
    "Thailand",
    "Singapore",
    "Malaysia",
    "Indonesia",
    "Philippines",
    "Vietnam",
    "South Africa",
    "United Arab Emirates",
    "Saudi Arabia",
    "Export",
    "Unknown",
];

/// `USA`, `Japan, USA`, `Europe, Brazil`.
/// Whether `s` is a region momrom knows (`USA`, `Europe`, ...).
pub fn is_region(s: &str) -> bool {
    REGIONS.contains(&s)
}

fn is_region_list(s: &str) -> bool {
    !s.is_empty() && s.split(',').all(|r| REGIONS.contains(&r.trim()))
}

/// Harmless feature and variant tags that do not affect selection, e.g.
/// `SGB Enhanced`. Kept in [`NameTags::features`] so they are not reported
/// as unrecognized.
const FEATURES: &[&str] = &[
    "SGB Enhanced",
    "CGB+SGB Enhanced",
    "GB Compatible",
    // Nintendo DS games with extras on a Nintendo DSi.
    "NDSi Enhanced",
    "Rumble Version",
    "J-Cart",
    "Lock-On",
    "NTSC",
    "PAL",
    "60 Hz",
    "Simplified",
    "Traditional",
    // Redump: the disc has error detection codes in its data sectors.
    "EDC",
];

fn is_feature(s: &str) -> bool {
    s.split(',')
        .map(str::trim)
        .all(|part| FEATURES.contains(&part))
}

/// Build dates on pre-release versions: `1993-04-11`, `1998-07-05T180056`.
fn is_build_date(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 10
        && b[..4].iter().all(u8::is_ascii_digit)
        && b[4] == b'-'
        && b[5..7].iter().all(u8::is_ascii_digit)
        && b[7] == b'-'
        && b[8..10].iter().all(u8::is_ascii_digit)
        && (b.len() == 10 || b[10] == b'T')
}

/// `En`, `En,Fr,De`, `Zh-Hant,En`, `En,Fr,De+En` (multi-game carts).
fn is_language_list(s: &str) -> bool {
    !s.is_empty()
        && s.split([',', '+']).all(|code| {
            let mut parts = code.splitn(2, '-');
            let base = parts.next().unwrap_or("");
            let base_ok = base.len() == 2
                && base.as_bytes()[0].is_ascii_uppercase()
                && base.as_bytes()[1].is_ascii_lowercase();
            // A country (`En-GB`) or a script (`Zh-Hant`), never a word
            // such as Sega's card format in `(Ep-MyCard)`.
            let suffix_ok = parts.next().is_none_or(|suf| {
                let b = suf.as_bytes();
                (b.len() == 2 && b.iter().all(u8::is_ascii_uppercase))
                    || (b.len() == 4
                        && b[0].is_ascii_uppercase()
                        && b[1..].iter().all(u8::is_ascii_lowercase))
            });
            base_ok && suffix_ok
        })
}

/// Re-release tags seen in No-Intro DATs. A group such as
/// `(Virtual Console, Switch Online)` is a re-release if any part matches.
const RERELEASES: &[&str] = &[
    "Virtual Console",
    "Switch Online",
    "Switch",
    "Evercade",
    "Steam",
    "Classic Mini",
    "Mega Drive Mini",
    "Mega Drive Mini 2",
    "Genesis Mini",
    "Genesis Mini 2",
    "Mega Drive 4",
    "Sega Channel",
    "Sega Game Toshokan",
    "NP",
    "Capcom Town",
    "Game no Kanzume Otokuyou",
    "Pokemon Box",
    "ModRetro Chromatic",
    "Retro-Bit",
    "Piko Interactive",
    "Limited Run Games",
    "Strictly Limited Games",
    "QUByte Classics",
    "Columbus Circle",
    "Super Fighter Team",
    "Disney Classic Games",
    "GOG",
    "Battle.net",
    "GameCube",
    "Sega Ages",
    "Sega Reactor",
    "Radica",
    "Ratalaika Games",
    "Toaplan Arcade Garage",
    "Super Mario All-Stars - 25th Anniversary",
    "Digital",
    "Animal Crossing",
    "e-Reader",
    "Atari Flashback",
    "Retro-Bit Generations",
    "Sega Classic",
    "Mega Drive PlayTV",
    "Gargoyles Remastered",
    "Darius Cozmic Revelation",
    "City Connection",
    "Incube8 Games",
    "Hot Mario Campaign",
    // Budget re-releases of disc games (Redump).
    "Greatest Hits",
    "Platinum",
    "Essentials",
    "The Best",
    "PlayStation the Best",
    "PlayStation the Best for Family",
    "PSone Books",
    "Long Seller",
    "Best Price",
    "Rerelease",
    "Major Wave",
    "Artdink Best Choice",
    "Best of the Best",
    "GameVillage The Best",
    "Culture Publishers",
    "Fukkokuban",
    "BPS the Choice",
    "DigiCube Best Selection",
    "Cyclone's Best",
    "Spike Library",
    "Service Price-ban",
    "Renkaban",
];

/// `Virtual Console`, `Switch Online, Classic Mini`, `3DS Virtual Console`,
/// anything with ` Collection` or starting with `Collection of ` (ROMs taken
/// from a compilation), `Sega Smash Pack 2`, `Game no Kanzume Vol. 1`.
fn is_rerelease(s: &str) -> bool {
    s.split(',').map(str::trim).any(|part| {
        RERELEASES.contains(&part)
            || part.contains("Virtual Console")
            || part.contains(" Collection")
            || part.starts_with("Collection of ")
            || part.starts_with("Sega Smash Pack")
            || part.starts_with("Game no Kanzume")
            || part.starts_with("Sonic Compilation")
            || part.starts_with("Namco Museum")
            || part.ends_with(" Collector's Series")
            // Budget lines of disc games, often with the price: `Best Wing 2800`,
            // `Honkakuha de 1300`, `Fukyuuban 1500`.
            || part.to_ascii_lowercase().ends_with(" the best")
            || part.starts_with("Value ")
            || part.starts_with("Best Wing")
            || part.starts_with("Honkakuha de ")
            || part == "Fukyuuban"
            || part.starts_with("Fukyuuban ")
    })
}

/// `1`, `12`, `A`: what follows `Disc ` in `(Disc 1)`.
fn is_disc_label(s: &str) -> bool {
    !s.is_empty()
        && (s.bytes().all(|b| b.is_ascii_digit())
            || (s.len() == 1 && s.as_bytes()[0].is_ascii_uppercase()))
}

/// `Alt`, `Alt 2`.
fn is_alt(s: &str) -> bool {
    s == "Alt"
        || s.strip_prefix("Alt ")
            .is_some_and(|n| n.chars().all(|c| c.is_ascii_digit()))
}

/// `Rev 1`, `Rev A`, `Rev 1.1`, `v1.1`.
fn parse_revision(s: &str) -> Option<Revision> {
    if let Some(r) = s.strip_prefix("Rev ") {
        return Revision::parse(r.trim());
    }
    if let Some(v) = s.strip_prefix(['v', 'V'])
        && v.starts_with(|c: char| c.is_ascii_digit())
    {
        return Revision::parse(v);
    }
    None
}

/// `Beta`, `Beta 2`, `Proto 1`, `Test Program`, `Enhancement Chip`,
/// `Beta, Proto`, `Auto Demo`, `Tech Demo`, `Trade Demo`, `Possible Proto`,
/// `Debug`, and the Japanese `Taikenban` (trial version: a demo) and
/// `Shotenban` (shop version: a kiosk demo), `Trial Version`, `Trial Edition`,
/// `Otameshi-ban` and `Otameshi Disc` (trial), `Yokokuban` (preview),
/// `Tentou Jitsuenban` (in-store demo: kiosk), `Preview` and `Playable Game
/// Preview` (a demo disc).
///
/// Every word of each comma-separated part is checked, so `Kiosk Demo` is
/// both Kiosk and Demo. A part containing any other word (apart from a
/// number or a qualifier such as `Possible`) is ignored, so a collection name
/// that happens to contain `Demo` is not mistaken for a demo.
fn parse_types(s: &str) -> Vec<ExcludableType> {
    const QUALIFIERS: [&str; 7] = [
        "Possible", "Auto", "Tech", "Trade", "Version", "Edition", "Disc",
    ];
    let mut found = Vec::new();
    for part in s.split(',') {
        let part = part.trim();
        if part == "Tentou Jitsuenban" {
            found.push(ExcludableType::Kiosk);
            continue;
        }
        if part == "Playable Game Preview" {
            found.push(ExcludableType::Demo);
            continue;
        }
        if part.starts_with("Enhancement Chip") {
            found.push(ExcludableType::EnhancementChip);
            continue;
        }
        let mut types = Vec::new();
        let mut only_types = true;
        for word in part.split_whitespace() {
            let ty = match word {
                "Demo" | "Taikenban" | "Trial" | "Otameshi" | "Otameshi-ban" | "Yokokuban"
                | "Preview" => ExcludableType::Demo,
                "Shotenban" => ExcludableType::Kiosk,
                "Sample" => ExcludableType::Sample,
                "Kiosk" => ExcludableType::Kiosk,
                "Promo" => ExcludableType::Promo,
                "Beta" => ExcludableType::Beta,
                // Debug builds are internal development builds: prototypes.
                "Proto" | "Debug" => ExcludableType::Proto,
                "Program" => ExcludableType::Program,
                "Test" => ExcludableType::Test,
                "Pirate" => ExcludableType::Unofficial,
                w if QUALIFIERS.contains(&w) => continue,
                w if w.starts_with(|c: char| c.is_ascii_digit()) => continue,
                _ => {
                    only_types = false;
                    break;
                }
            };
            types.push(ty);
        }
        if only_types {
            found.extend(types);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discs_and_redump_tags_are_recognized() {
        let t = NameTags::parse("Quest (Europe) (En,Fr) (Disc 2) (EDC)");
        assert_eq!(t.disc.as_deref(), Some("2"));
        assert!(t.other.is_empty());
        let t = NameTags::parse("Quest (USA) (Greatest Hits)");
        assert!(t.rerelease);
        // Not a disc label.
        let t = NameTags::parse("Quest (USA) (Disc Two Edition)");
        assert_eq!(t.disc, None);
    }

    #[test]
    fn plain_game() {
        let t = NameTags::parse("Space Station (Japan, USA) (En,Ja)");
        assert_eq!(t.title, "Space Station");
        assert_eq!(t.regions, ["Japan", "USA"]);
        assert_eq!(t.languages, ["En", "Ja"]);
        assert_eq!(t.revision, None);
        assert!(t.types.is_empty());
        assert!(!t.bad_dump);
    }

    #[test]
    fn game_without_language_tag() {
        let t = NameTags::parse("Earth Quest (USA)");
        assert_eq!(t.title, "Earth Quest");
        assert_eq!(t.regions, ["USA"]);
        assert!(t.languages.is_empty());
    }

    #[test]
    fn revisions_compare_highest_last() {
        let none = NameTags::parse("Game (USA)").revision;
        let rev1 = NameTags::parse("Game (USA) (Rev 1)").revision;
        let rev_a = NameTags::parse("Game (USA) (Rev A)").revision;
        let rev2 = NameTags::parse("Game (USA) (Rev 2)").revision;
        let v11 = NameTags::parse("Game (Europe) (v1.1)").revision;
        let v110 = NameTags::parse("Game (Europe) (v1.10)").revision;
        assert!(none < rev1);
        assert_eq!(rev1, rev_a);
        assert!(rev1 < rev2);
        assert!(v11 < v110);
    }

    #[test]
    fn types_are_recognized() {
        let t = NameTags::parse("Star Pilot 2 (USA) (Proto 2)");
        assert_eq!(t.types, [ExcludableType::Proto]);
        let t = NameTags::parse("Some Game (Japan) (Beta) (Demo)");
        assert_eq!(t.types, [ExcludableType::Beta, ExcludableType::Demo]);
        let t = NameTags::parse("Cart Tester (USA) (Test Program)");
        assert_eq!(t.types, [ExcludableType::Test, ExcludableType::Program]);
        let t = NameTags::parse("Some Game (USA) (Kiosk, Demo)");
        assert_eq!(t.types, [ExcludableType::Kiosk, ExcludableType::Demo]);
    }

    #[test]
    fn more_demo_and_proto_variants() {
        let t = NameTags::parse("Game (USA) (Auto Demo)");
        assert_eq!(t.types, [ExcludableType::Demo]);
        let t = NameTags::parse("Game (Japan) (Tech Demo)");
        assert_eq!(t.types, [ExcludableType::Demo]);
        let t = NameTags::parse("Game (USA) (Possible Proto)");
        assert_eq!(t.types, [ExcludableType::Proto]);
        let t = NameTags::parse("Game (USA) (Kiosk Demo)");
        assert_eq!(t.types, [ExcludableType::Kiosk, ExcludableType::Demo]);
        // Not a type: a collection name containing a type word.
        let t = NameTags::parse("Game (USA) (Demo Collection Deluxe)");
        assert!(t.types.is_empty());
    }

    #[test]
    fn pirate_is_unofficial() {
        let t = NameTags::parse("Some Game (Asia) (Unl) (Pirate)");
        assert_eq!(t.types, [ExcludableType::Unofficial]);
        assert!(t.unlicensed);
        assert!(t.other.is_empty());
        assert_eq!("unofficial".parse(), Ok(ExcludableType::Unofficial));
        assert!("pirate".parse::<ExcludableType>().is_err());
    }

    #[test]
    fn rereleases_are_flagged() {
        for name in [
            "Game (USA) (Virtual Console)",
            "Game (USA) (Virtual Console, Classic Mini, Switch Online)",
            "Game (USA) (Hero X Legacy Collection)",
            "Game (Japan) (Collection of Mana)",
            "Game (USA) (Cowabunga Collection, The)",
            "Game (USA) (Evercade)",
        ] {
            let t = NameTags::parse(name);
            assert!(t.rerelease, "{name}");
            assert!(t.other.is_empty(), "{name}: {:?}", t.other);
        }
        assert!(!NameTags::parse("Game (USA)").rerelease);
        assert!(!NameTags::parse("Game (USA) (SGB Enhanced)").rerelease);
    }

    #[test]
    fn titles_with_parentheses_keep_the_right_region() {
        let t = NameTags::parse("Sports Day - Football (Soccer) (Europe) (En,Fr,De,Es,It)");
        assert_eq!(t.title, "Sports Day - Football (Soccer)");
        assert_eq!(t.regions, ["Europe"]);
        assert_eq!(t.languages, ["En", "Fr", "De", "Es", "It"]);
        assert!(t.other.is_empty());

        let t = NameTags::parse("Wangchao (Ya Se) (Taiwan) (Unl)");
        assert_eq!(t.title, "Wangchao (Ya Se)");
        assert_eq!(t.regions, ["Taiwan"]);
        assert!(t.unlicensed);

        let t = NameTags::parse("4 Games on One Pak (Cartoon Movies) (USA)");
        assert_eq!(t.regions, ["USA"]);
        assert!(t.other.is_empty());
    }

    #[test]
    fn a_card_format_is_not_a_language() {
        let t = NameTags::parse("Game (Japan) (Ep-MyCard)");
        assert!(t.languages.is_empty());
        let t = NameTags::parse("Game (Taiwan) (Zh-Hant,En-GB)");
        assert_eq!(t.languages, ["Zh-Hant", "En-GB"]);
    }

    #[test]
    fn unknown_region_falls_back_to_first_group() {
        let t = NameTags::parse("Game (Atlantis) (En)");
        assert_eq!(t.title, "Game");
        assert_eq!(t.regions, ["Atlantis"]);
    }

    #[test]
    fn capital_v_version_and_debug_version() {
        let t = NameTags::parse("Movie Player - 2nd Version (World) (V2.00) (Unl)");
        assert_eq!(t.revision, Some(Revision(vec![2, 0])));
        let t = NameTags::parse("Monster Trainer - Rubin-Edition (Germany) (Debug Version)");
        assert_eq!(t.types, [ExcludableType::Proto]);
        let t = NameTags::parse("Hunter Advance (Unknown) (Proto) (Dark Version)");
        assert_eq!(t.types, [ExcludableType::Proto]);
        assert_eq!(t.other, ["Dark Version"]);
    }

    #[test]
    fn features_and_build_dates_are_not_unrecognized() {
        let t = NameTags::parse(
            "Island Dream DX (USA, Europe) (Rev 2) (Beta) (1999-09-04) (SGB Enhanced) (GB Compatible)",
        );
        assert!(t.other.is_empty(), "{:?}", t.other);
        assert_eq!(t.features, ["1999-09-04", "SGB Enhanced", "GB Compatible"]);
        let t =
            NameTags::parse("Island Dream DX (Japan) (Beta) (1998-07-05T180056) (GB Compatible)");
        assert!(t.other.is_empty(), "{:?}", t.other);
        let t = NameTags::parse("Balloon Ride GB (Japan) (SGB Enhanced, GB Compatible) (NP)");
        assert!(t.other.is_empty(), "{:?}", t.other);
        assert!(t.rerelease);
    }

    #[test]
    fn versions_with_letters() {
        let t = NameTags::parse("Puzzle Tower (USA) (v1.00AI) (Beta)");
        assert_eq!(t.revision, Some(Revision(vec![1, 0, 1, 9])));
        let t = NameTags::parse("Cheat Cart GB (Germany) (v1.2.2G) (Unl)");
        assert_eq!(t.revision, Some(Revision(vec![1, 2, 2, 7])));
        let t = NameTags::parse("[BIOS] Mega-CD (Japan) (v1.11B)");
        assert_eq!(t.revision, Some(Revision(vec![1, 11, 2])));
        assert!(t.other.is_empty());
        let t = NameTags::parse("Game (USA) (vX)");
        assert_eq!(t.revision, None);
    }

    #[test]
    fn aftermarket_is_recognized() {
        let t = NameTags::parse("Zero to X (World) (Demo) (Aftermarket) (Unl)");
        assert!(t.aftermarket);
        assert!(t.unlicensed);
        assert!(t.other.is_empty());
    }

    #[test]
    fn more_rereleases() {
        for name in [
            "Kart Game (Japan) (3DS Virtual Console)",
            "Star Game (USA) (Dream Collection - Special Edition)",
            "Axe Game (USA) (Rev B) (Sega Smash Pack)",
            "Comic Game (USA) (Sega Smash Pack 2)",
            "Marble Game (Japan) (Game no Kanzume Vol. 1) [b]",
            "Soccer Game (World) (En,Fr,De,Es,It) (GOG)",
            "Boxing Game (World) (GameCube)",
            "Balloon Ride (Japan) (En) (Animal Crossing)",
            "Balloon Ride (USA) (e-Reader)",
            "Eight Eyes (World) (Digital)",
            "Vampire Castle (World) (Konami Collector's Series)",
            "Digger II (USA, Europe) (Namco Museum Archives Vol 2)",
            "Hedgehog Game 2 (World) (Rev B) (Sonic Compilation ~ Sonic Classics)",
        ] {
            let t = NameTags::parse(name);
            assert!(t.rerelease, "{name}");
            assert!(t.other.is_empty(), "{name}: {:?}", t.other);
        }
    }

    #[test]
    fn redump_demos_and_budget_lines_are_recognized() {
        for (name, ty) in [
            ("Game (Japan) (Taikenban)", ExcludableType::Demo),
            ("Game (USA) (Trade Demo)", ExcludableType::Demo),
            ("Game (Japan) (Shotenban)", ExcludableType::Kiosk),
            ("Game (Japan) (Tentou Jitsuenban)", ExcludableType::Kiosk),
            ("Game (USA) (Trial Edition)", ExcludableType::Demo),
            ("Game (Japan) (Otameshi Disc)", ExcludableType::Demo),
            ("Game (Japan) (Otameshi-ban)", ExcludableType::Demo),
            ("Game (Japan) (Yokokuban)", ExcludableType::Demo),
            ("Game (USA) (Playable Game Preview)", ExcludableType::Demo),
            ("Game (Europe) (Preview)", ExcludableType::Demo),
        ] {
            let t = NameTags::parse(name);
            assert_eq!(t.types, [ty], "{name}");
            assert!(t.other.is_empty(), "{name}: {:?}", t.other);
        }
        for name in [
            "Game (Japan) (Major Wave)",
            "Game (Japan) (Best Wing 2800)",
            "Game (Japan) (Honkakuha de 1300)",
            "Game (Japan) (Fukyuuban)",
            "Game (Japan) (Fukyuuban 1500)",
            "Game (Japan) (Rerelease)",
            "Game (Japan) (Koei the Best)",
            "Game (Japan) (Value 1500)",
            "Game (Japan) (Spike Library)",
        ] {
            let t = NameTags::parse(name);
            assert!(t.rerelease, "{name}");
            assert!(t.other.is_empty(), "{name}: {:?}", t.other);
        }
    }

    #[test]
    fn debug_counts_as_proto() {
        let t = NameTags::parse("Game (USA) (Debug)");
        assert_eq!(t.types, [ExcludableType::Proto]);
    }

    #[test]
    fn alt_dumps_are_flagged() {
        assert!(NameTags::parse("Game (USA) (Alt)").alt);
        assert!(NameTags::parse("Game (USA) (Rev 1) (Alt 2)").alt);
        assert!(!NameTags::parse("Game (USA)").alt);
        assert!(!NameTags::parse("Game (USA) (Alternate Reality)").alt);
    }

    #[test]
    fn multi_game_cart_languages_are_merged() {
        let t = NameTags::parse("2 Games in 1 - A + B (Europe) (En,Fr,De+En)");
        assert_eq!(t.languages, ["En", "Fr", "De"]);
        assert!(t.other.is_empty());
    }

    #[test]
    fn bios_and_enhancement_chip() {
        let t = NameTags::parse("[BIOS] DSP1 (World) (Enhancement Chip)");
        assert!(t.bios_prefix);
        assert_eq!(t.title, "DSP1");
        assert_eq!(t.regions, ["World"]);
        assert_eq!(t.types, [ExcludableType::EnhancementChip]);
    }

    #[test]
    fn an_unclosed_bracket_belongs_to_the_title() {
        let t = NameTags::parse("Game (^^; (Japan) (Rev 1)");
        assert_eq!(t.title, "Game (^^;");
        assert_eq!(t.regions, ["Japan"]);
        assert!(t.revision.is_some());
    }

    #[test]
    fn bad_dump_and_unknown_groups() {
        let t = NameTags::parse("Some Game (USA) (Big Box Edition) [b]");
        assert!(t.bad_dump);
        assert_eq!(t.other, ["Big Box Edition"]);
    }

    #[test]
    fn region_group_is_not_mistaken_for_languages() {
        // A region list never parses as languages, even when short.
        let t = NameTags::parse("Game (UK) (En)");
        assert_eq!(t.regions, ["UK"]);
        assert_eq!(t.languages, ["En"]);
    }

    #[test]
    fn excludable_type_from_flag() {
        assert_eq!("beta".parse(), Ok(ExcludableType::Beta));
        assert_eq!(
            "Enhancement Chip".parse(),
            Ok(ExcludableType::EnhancementChip)
        );
        assert!("pirate".parse::<ExcludableType>().is_err());
    }
}
