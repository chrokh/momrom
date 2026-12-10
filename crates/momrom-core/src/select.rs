//! 1G1R selection among the files the user actually has.
//!
//! Opinionated defaults. The user chooses regions, which excluded types to
//! include again, and optionally the ranking order (`--priority`):
//!
//! 1. Drop versions of excluded types (default: Demo, Sample, Kiosk, Promo,
//!    Beta, Proto, Program, Test, Enhancement Chip, Unofficial).
//! 2. Drop versions whose region is not in the region list
//!    (default `USA,World,Europe`).
//! 3. Rank the rest by [`DEFAULT_PRIORITY`], or the user's `--priority`:
//!    original release before re-release, then region order, then most
//!    languages, then highest revision, then good dump before bad dump, then
//!    regular dump before `(Alt)`.
//!
//! Traffic lights: see [`crate::TrafficLight`].

use std::cmp::Ordering;
use std::collections::HashSet;
use std::fmt;
use std::str::FromStr;

use crate::TrafficLight;
use crate::dat::{Dat, DumpStatus, ExcludableType, Game, GameId};
use crate::matching::MatchReport;

/// Regions used by `1g1r` when the user gives no `--regions`. Both an
/// allow-list and a priority order.
pub const DEFAULT_REGIONS: &[&str] = &["USA", "World", "Europe"];

/// A ranking criterion. Within a game group, versions are compared on each
/// criterion in priority order; the first criterion that differs decides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Criterion {
    /// Original release before re-release (Virtual Console, collections, ...).
    Original,
    /// Earlier in the `--regions` list first.
    Region,
    /// More languages first.
    Languages,
    /// Highest revision first.
    Revision,
    /// Good dump before bad dump.
    GoodDump,
    /// Regular dump before `(Alt)`.
    NoAlt,
}

/// The ranking order used when the user gives no `--priority`.
pub const DEFAULT_PRIORITY: [Criterion; 6] = [
    Criterion::Original,
    Criterion::Region,
    Criterion::Languages,
    Criterion::Revision,
    Criterion::GoodDump,
    Criterion::NoAlt,
];

impl Criterion {
    /// The name used on the command line, e.g. `good-dump`.
    pub fn flag_name(self) -> &'static str {
        match self {
            Criterion::Original => "original",
            Criterion::Region => "region",
            Criterion::Languages => "languages",
            Criterion::Revision => "revision",
            Criterion::GoodDump => "good-dump",
            Criterion::NoAlt => "no-alt",
        }
    }
}

impl fmt::Display for Criterion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.flag_name())
    }
}

/// Error for an unknown `--priority` value.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
    "unknown priority `{0}` (expected one of: original, region, languages, revision, good-dump, no-alt)"
)]
pub struct UnknownCriterion(pub String);

impl FromStr for Criterion {
    type Err = UnknownCriterion;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let wanted = s.trim().to_ascii_lowercase().replace([' ', '_'], "-");
        DEFAULT_PRIORITY
            .into_iter()
            .find(|c| c.flag_name() == wanted)
            .ok_or_else(|| UnknownCriterion(s.to_string()))
    }
}

/// Error when `--priority` names the same criterion twice.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("`{0}` is listed more than once in --priority")]
pub struct DuplicateCriterion(pub Criterion);

/// The full ranking order from a partial user list: the listed criteria
/// first, in the given order, then the rest in default order.
///
/// `[Region]` -> `[Region, Original, Languages, Revision, GoodDump, NoAlt]`.
pub fn priority_order(first: &[Criterion]) -> Result<Vec<Criterion>, DuplicateCriterion> {
    let mut order = Vec::with_capacity(DEFAULT_PRIORITY.len());
    for &c in first {
        if order.contains(&c) {
            return Err(DuplicateCriterion(c));
        }
        order.push(c);
    }
    for c in DEFAULT_PRIORITY {
        if !order.contains(&c) {
            order.push(c);
        }
    }
    Ok(order)
}

/// Which versions are allowed, before any ranking. Used by both `clean`
/// and `1g1r`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Filter {
    /// Allowed regions, spelled as the DATs spell them (see
    /// [`crate::dat::resolve_regions`]). `None` allows every region.
    pub regions: Option<Vec<String>>,
    /// Types to include again that are excluded by default.
    pub include: Vec<ExcludableType>,
}

/// Why a version was filtered out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Exclusion {
    /// Its type is excluded by default and not in `--include`, e.g. a beta.
    Type(ExcludableType),
    /// None of its regions is in `--regions`.
    Region,
}

impl Filter {
    /// `None` if the version is allowed, otherwise the first reason it is
    /// not. A version is allowed in a region if any of its regions is in the
    /// list, e.g. `(Japan, USA)` with `--regions USA`. BIOS entries are never
    /// filtered; callers handle them separately.
    pub fn check(&self, game: &Game) -> Option<Exclusion> {
        if let Some(t) = game.tags.types.iter().find(|t| !self.include.contains(t)) {
            return Some(Exclusion::Type(*t));
        }
        if let Some(regions) = &self.regions
            && !game.tags.regions.iter().any(|r| regions.contains(r))
        {
            return Some(Exclusion::Region);
        }
        None
    }
}

/// How versions are ranked: the full criterion order (see
/// [`priority_order`]) and the regions in priority order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ranking {
    pub order: Vec<Criterion>,
    /// Regions, best first, spelled as the DATs spell them. A version with
    /// several regions ranks by its best one.
    pub regions: Vec<String>,
}

impl Ranking {
    /// Compare two versions: `Less` means `a` ranks higher. `Equal` means
    /// no criterion tells them apart.
    pub fn compare(&self, a: &Game, b: &Game) -> Ordering {
        for c in &self.order {
            let o = match c {
                // `false` sorts first.
                Criterion::Original => a.tags.rerelease.cmp(&b.tags.rerelease),
                Criterion::Region => self.region_rank(a).cmp(&self.region_rank(b)),
                Criterion::Languages => languages(b).cmp(&languages(a)),
                Criterion::Revision => b.tags.revision.cmp(&a.tags.revision),
                Criterion::GoodDump => a.is_bad_dump().cmp(&b.is_bad_dump()),
                Criterion::NoAlt => a.tags.alt.cmp(&b.tags.alt),
            };
            if o != Ordering::Equal {
                return o;
            }
        }
        Ordering::Equal
    }

    /// Position of the version's best region in the list; versions with no
    /// listed region come last.
    fn region_rank(&self, game: &Game) -> usize {
        game.tags
            .regions
            .iter()
            .filter_map(|r| self.regions.iter().position(|x| x == r))
            .min()
            .unwrap_or(self.regions.len())
    }
}

/// How many languages a version has. No-Intro leaves them out when the
/// region implies one, so none counts as one.
fn languages(game: &Game) -> usize {
    game.tags.languages.len().max(1)
}

/// The 1G1R result for one game group (a parent and its clones).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupChoice {
    /// Index into the DATs.
    pub dat: usize,
    /// The group's parent, which names the game.
    pub parent: GameId,
    pub light: TrafficLight,
    /// The version to copy: the best allowed version found. Set for green
    /// and yellow.
    pub chosen: Option<GameId>,
    /// Allowed versions that rank higher than `chosen` but were not found,
    /// best first. Not empty exactly when the light is yellow. For orange
    /// and red: every allowed version of the game, best first.
    pub better: Vec<GameId>,
    /// Allowed versions that were found but rank below `chosen`, in rank
    /// order. They are not copied.
    pub not_chosen: Vec<GameId>,
    /// Versions that were found but filtered out, with why, in DAT order.
    pub left_out: Vec<(GameId, Exclusion)>,
}

/// Pick one version per game group among the versions found, and give
/// every group a traffic light. Groups come in DAT order.
///
/// - Versions are filtered with `filter` and ranked with `ranking`; ties
///   go to the earlier version in the group (the parent first).
/// - Green: the best allowed version found is as good as any allowed
///   version in the DAT. Yellow: an allowed version that ranks higher was
///   not found. Orange: only filtered-out versions were found. Red: nothing
///   was found.
/// - BIOS entries are not part of 1G1R; see [`MatchReport::bios`].
/// - Groups that have no allowed version at all (e.g. only betas, or only
///   regions the user did not ask for) are left out unless something was
///   found for them: nobody is missing a game they did not want.
/// - Versions whose ROMs are all `nodump` cannot be found and never count
///   as better.
pub fn select(
    dats: &[Dat],
    matched: &MatchReport,
    filter: &Filter,
    ranking: &Ranking,
) -> Vec<GroupChoice> {
    let found: HashSet<(usize, GameId)> = matched.games.iter().map(|g| (g.dat, g.game)).collect();
    let mut out = Vec::new();
    for (d, dat) in dats.iter().enumerate() {
        for group in &dat.groups {
            let members: Vec<GameId> = group
                .members
                .iter()
                .copied()
                .filter(|&g| !dat.game(g).is_bios)
                .collect();
            if members.is_empty() {
                continue;
            }
            let is_found = |g: &GameId| found.contains(&(d, *g));
            let findable = |g: &GameId| {
                dat.game(*g)
                    .roms
                    .iter()
                    .any(|r| r.status != DumpStatus::NoDump)
            };
            let rank = |list: &mut Vec<GameId>| {
                // Stable: ties keep group order.
                list.sort_by(|a, b| ranking.compare(dat.game(*a), dat.game(*b)));
            };

            let mut allowed: Vec<GameId> = members
                .iter()
                .copied()
                .filter(|g| filter.check(dat.game(*g)).is_none())
                .filter(|g| findable(g) || is_found(g))
                .collect();
            rank(&mut allowed);
            let left_out: Vec<(GameId, Exclusion)> = members
                .iter()
                .filter(|g| is_found(g))
                .filter_map(|&g| filter.check(dat.game(g)).map(|e| (g, e)))
                .collect();
            let mut found_allowed: Vec<GameId> =
                allowed.iter().copied().filter(|g| is_found(g)).collect();
            rank(&mut found_allowed);

            let (light, chosen, better, not_chosen) = match found_allowed.split_first() {
                Some((&chosen, rest)) => {
                    let better: Vec<GameId> = allowed
                        .iter()
                        .copied()
                        .filter(|&g| {
                            ranking.compare(dat.game(g), dat.game(chosen)) == Ordering::Less
                        })
                        .collect();
                    let light = if better.is_empty() {
                        TrafficLight::Green
                    } else {
                        TrafficLight::Yellow
                    };
                    (light, Some(chosen), better, rest.to_vec())
                }
                None if !left_out.is_empty() => {
                    (TrafficLight::Orange, None, allowed.clone(), Vec::new())
                }
                None if !allowed.is_empty() => {
                    (TrafficLight::Red, None, allowed.clone(), Vec::new())
                }
                None => continue,
            };
            out.push(GroupChoice {
                dat: d,
                parent: group.parent,
                light,
                chosen,
                better,
                not_chosen,
                left_out,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_list_gives_default_order() {
        assert_eq!(priority_order(&[]).unwrap(), DEFAULT_PRIORITY);
    }

    #[test]
    fn listed_criteria_move_first_rest_keep_default_order() {
        assert_eq!(
            priority_order(&[Criterion::Region]).unwrap(),
            [
                Criterion::Region,
                Criterion::Original,
                Criterion::Languages,
                Criterion::Revision,
                Criterion::GoodDump,
                Criterion::NoAlt,
            ]
        );
        assert_eq!(
            priority_order(&[Criterion::Revision, Criterion::Languages]).unwrap()[..3],
            [
                Criterion::Revision,
                Criterion::Languages,
                Criterion::Original
            ]
        );
    }

    #[test]
    fn duplicates_are_rejected() {
        assert_eq!(
            priority_order(&[Criterion::Region, Criterion::Region]),
            Err(DuplicateCriterion(Criterion::Region))
        );
    }

    fn game(name: &str) -> Game {
        Game {
            name: name.to_string(),
            id: None,
            parent: None,
            is_bios: false,
            category: None,
            tags: crate::dat::NameTags::parse(name),
            roms: Vec::new(),
        }
    }

    #[test]
    fn filter_excludes_default_types_unless_included() {
        let beta = game("Space Game (USA) (Beta)");
        let filter = Filter::default();
        assert_eq!(
            filter.check(&beta),
            Some(Exclusion::Type(ExcludableType::Beta))
        );
        assert_eq!(filter.check(&game("Space Game (USA)")), None);
        assert_eq!(filter.check(&game("Space Game (USA) (Unl)")), None);

        let filter = Filter {
            include: vec![ExcludableType::Beta],
            ..Filter::default()
        };
        assert_eq!(filter.check(&beta), None);
        assert_eq!(
            filter.check(&game("Space Game (USA) (Beta) (Proto)")),
            Some(Exclusion::Type(ExcludableType::Proto))
        );
    }

    #[test]
    fn filter_allows_a_version_if_any_region_is_listed() {
        let filter = Filter {
            regions: Some(vec!["USA".to_string()]),
            ..Filter::default()
        };
        assert_eq!(filter.check(&game("Space Game (Japan, USA)")), None);
        assert_eq!(
            filter.check(&game("Space Game (Europe)")),
            Some(Exclusion::Region)
        );
        // No region filter: every region is allowed.
        assert_eq!(Filter::default().check(&game("Space Game (Japan)")), None);
    }

    #[test]
    fn criteria_parse_from_flag_names() {
        assert_eq!("good-dump".parse(), Ok(Criterion::GoodDump));
        assert_eq!("Region".parse(), Ok(Criterion::Region));
        assert!("parent".parse::<Criterion>().is_err());
    }

    // --- 1G1R selection -----------------------------------------------------

    /// A P/C DAT from `(id, parent id, name)`. Every game gets one ROM with
    /// made-up checksums; names ending in `!nodump` get a `nodump` ROM.
    fn pc_dat(games: &[(&str, Option<&str>, &str)]) -> Dat {
        let mut xml = String::new();
        for (i, (id, parent, name)) in games.iter().enumerate() {
            let (name, rom) = match name.strip_suffix("!nodump") {
                Some(n) => (
                    n,
                    r#"<rom name="x.sfc" size="4" status="nodump"/>"#.to_string(),
                ),
                None => (
                    *name,
                    format!(r#"<rom name="x.sfc" size="4" crc="{i:08x}" sha1="{i:040x}"/>"#),
                ),
            };
            let clone = parent
                .map(|p| format!(r#" cloneofid="{p}""#))
                .unwrap_or_default();
            let bios = if name.starts_with("[BIOS]") {
                r#" isbios="yes""#
            } else {
                ""
            };
            xml.push_str(&format!(
                r#"<game name="{name}" id="{id}"{clone}{bios}><description>{name}</description>{rom}</game>"#
            ));
        }
        Dat::parse_str(&format!(
            r#"<?xml version="1.0"?><datafile><header><name>Nintendo - Super Nintendo Entertainment System (Parent-Clone)</name><homepage>No-Intro</homepage></header>{xml}</datafile>"#
        ))
        .unwrap()
    }

    /// The games of `dat` with these names, as found.
    fn found(dat: &Dat, names: &[&str]) -> MatchReport {
        let mut report = MatchReport::default();
        for (i, g) in dat.games.iter().enumerate() {
            if names.contains(&g.name.as_str()) {
                let f = crate::matching::FoundGame {
                    dat: 0,
                    game: GameId(i),
                    roms: Vec::new(),
                    missing_variants: Vec::new(),
                };
                if g.is_bios {
                    report.bios.push(f);
                } else {
                    report.games.push(f);
                }
            }
        }
        report
    }

    fn default_choice(dat: &Dat, have: &[&str]) -> Vec<GroupChoice> {
        choose(dat, have, &[])
    }

    fn choose(dat: &Dat, have: &[&str], priority: &[Criterion]) -> Vec<GroupChoice> {
        let regions: Vec<String> = DEFAULT_REGIONS.iter().map(|r| r.to_string()).collect();
        let filter = Filter {
            regions: Some(regions.clone()),
            include: Vec::new(),
        };
        let ranking = Ranking {
            order: priority_order(priority).unwrap(),
            regions,
        };
        select(
            std::slice::from_ref(dat),
            &found(dat, have),
            &filter,
            &ranking,
        )
    }

    fn name(dat: &Dat, g: Option<GameId>) -> Option<&str> {
        g.map(|g| dat.game(g).name.as_str())
    }

    const ALPHA: &[(&str, Option<&str>, &str)] = &[
        ("1", None, "Alpha (USA)"),
        ("2", Some("1"), "Alpha (Europe)"),
        ("3", Some("1"), "Alpha (Japan)"),
        ("4", Some("1"), "Alpha (USA) (Beta)"),
    ];

    #[test]
    fn the_best_version_found_is_green() {
        let d = pc_dat(ALPHA);
        let c = &default_choice(&d, &["Alpha (USA)", "Alpha (Europe)"])[0];
        assert_eq!(c.light, TrafficLight::Green);
        assert_eq!(name(&d, c.chosen), Some("Alpha (USA)"));
        assert_eq!(c.not_chosen, [GameId(1)]);
        assert!(c.better.is_empty());
    }

    #[test]
    fn a_missing_better_version_makes_it_yellow() {
        let d = pc_dat(ALPHA);
        let c = &default_choice(&d, &["Alpha (Europe)", "Alpha (Japan)"])[0];
        assert_eq!(c.light, TrafficLight::Yellow);
        assert_eq!(name(&d, c.chosen), Some("Alpha (Europe)"));
        assert_eq!(c.better, [GameId(0)]);
        // Japan is not an allowed region: left out, not "not chosen".
        assert!(c.not_chosen.is_empty());
        assert_eq!(c.left_out, [(GameId(2), Exclusion::Region)]);
    }

    #[test]
    fn only_left_out_versions_is_orange_and_nothing_is_red() {
        let d = pc_dat(ALPHA);
        let c = &default_choice(&d, &["Alpha (Japan)", "Alpha (USA) (Beta)"])[0];
        assert_eq!(c.light, TrafficLight::Orange);
        assert_eq!(c.chosen, None);
        assert_eq!(
            c.left_out,
            [
                (GameId(2), Exclusion::Region),
                (GameId(3), Exclusion::Type(ExcludableType::Beta))
            ]
        );
        let c = &default_choice(&d, &[])[0];
        assert_eq!(c.light, TrafficLight::Red);
        assert_eq!(c.better, [GameId(0), GameId(1)]);
    }

    #[test]
    fn games_nobody_asked_for_are_left_out_unless_found() {
        let d = pc_dat(&[
            ("1", None, "Japan Only (Japan)"),
            ("2", None, "Beta Only (USA) (Beta)"),
            ("3", None, "[BIOS] Boot (USA)"),
            // A clone, so the DAT counts as Parent/Clone.
            ("4", Some("2"), "Beta Only (Europe) (Beta)"),
        ]);
        assert!(default_choice(&d, &["[BIOS] Boot (USA)"]).is_empty());
        let c = default_choice(&d, &["Japan Only (Japan)"]);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].light, TrafficLight::Orange);
    }

    #[test]
    fn original_releases_rank_above_re_releases_unless_region_comes_first() {
        let d = pc_dat(&[
            ("1", None, "Alpha (Europe)"),
            ("2", Some("1"), "Alpha (USA) (Virtual Console)"),
        ]);
        let have = ["Alpha (Europe)", "Alpha (USA) (Virtual Console)"];
        let c = &default_choice(&d, &have)[0];
        assert_eq!(name(&d, c.chosen), Some("Alpha (Europe)"));
        let c = &choose(&d, &have, &[Criterion::Region])[0];
        assert_eq!(name(&d, c.chosen), Some("Alpha (USA) (Virtual Console)"));

        // With only the re-release, it is copied but yellow.
        let c = &default_choice(&d, &["Alpha (USA) (Virtual Console)"])[0];
        assert_eq!(c.light, TrafficLight::Yellow);
        assert_eq!(c.better, [GameId(0)]);
    }

    #[test]
    fn languages_revision_dump_and_alt_break_ties_in_order() {
        let d = pc_dat(&[
            ("1", None, "Alpha (Europe) (En,Fr)"),
            ("2", Some("1"), "Alpha (Europe) (En,Fr,De)"),
            ("3", Some("1"), "Alpha (Europe) (En,Fr) (Rev 1)"),
            ("4", Some("1"), "Alpha (Europe) (En,Fr) (Rev 1) [b]"),
            ("5", Some("1"), "Alpha (Europe) (En,Fr) (Rev 1) (Alt)"),
        ]);
        let all: Vec<&str> = d.games.iter().map(|g| g.name.as_str()).collect();
        let pick = |have: &[&str], prio: &[Criterion]| {
            name(&d, choose(&d, have, prio)[0].chosen)
                .unwrap()
                .to_string()
        };
        assert_eq!(pick(&all, &[]), "Alpha (Europe) (En,Fr,De)");
        assert_eq!(
            pick(&all, &[Criterion::Revision]),
            "Alpha (Europe) (En,Fr) (Rev 1)"
        );
        assert_eq!(pick(&all[2..], &[]), "Alpha (Europe) (En,Fr) (Rev 1)");
        assert_eq!(pick(&all[3..], &[]), "Alpha (Europe) (En,Fr) (Rev 1) (Alt)");
        assert_eq!(
            pick(&all[3..], &[Criterion::NoAlt]),
            "Alpha (Europe) (En,Fr) (Rev 1) [b]"
        );
    }

    #[test]
    fn equal_versions_and_nodump_versions_do_not_make_it_yellow() {
        let d = pc_dat(&[
            ("1", None, "Alpha (USA)!nodump"),
            ("2", Some("1"), "Alpha (USA) (Alt)"),
            ("3", Some("1"), "Alpha (Europe)"),
            ("4", Some("1"), "Alpha (Europe) (Alt)"),
        ]);
        // The USA version has no dump, so the USA (Alt) is the best there is.
        let c = &default_choice(&d, &["Alpha (USA) (Alt)"])[0];
        assert_eq!(c.light, TrafficLight::Green);
        // Two versions that rank the same: the earlier one wins.
        let c = &default_choice(&d, &["Alpha (Europe) (Alt)", "Alpha (Europe)"])[0];
        assert_eq!(name(&d, c.chosen), Some("Alpha (Europe)"));
    }

    #[test]
    fn a_version_with_several_regions_ranks_by_its_best_one() {
        let d = pc_dat(&[
            ("1", None, "Alpha (Europe)"),
            ("2", Some("1"), "Alpha (Japan, USA)"),
        ]);
        let c = &default_choice(&d, &["Alpha (Europe)", "Alpha (Japan, USA)"])[0];
        assert_eq!(name(&d, c.chosen), Some("Alpha (Japan, USA)"));
        assert_eq!(c.light, TrafficLight::Green);
    }
}
