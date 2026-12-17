//! 1G1R selection among the files the user actually has.
//!
//! Opinionated defaults. The user chooses regions and languages (both
//! required by `1g1r`, best first), which excluded types to include again,
//! and optionally the ranking order (`--priority`):
//!
//! 1. Drop versions of excluded types (default: Demo, Sample, Kiosk, Promo,
//!    Beta, Proto, Program, Test, Enhancement Chip, Unofficial).
//! 2. Drop versions with none of the listed regions, or none of the listed
//!    languages (see [`languages_of`]).
//! 3. Rank the rest by [`DEFAULT_PRIORITY`], or the user's `--priority`:
//!    original release before re-release, then region order, then language
//!    order, then highest revision, then good dump before bad dump, then
//!    regular dump before `(Alt)`.
//!
//! Traffic lights: see [`crate::TrafficLight`].

use std::cmp::Ordering;
use std::collections::HashMap;
use std::fmt;
use std::str::FromStr;

use crate::TrafficLight;
use crate::dat::{Dat, DumpStatus, ExcludableType, Game, GameId};
use crate::matching::{FoundGame, MatchReport};

/// A ranking criterion. Within a game group, versions are compared on each
/// criterion in priority order; the first criterion that differs decides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Criterion {
    /// Original release before re-release (Virtual Console, collections, ...).
    Original,
    /// Earlier in the `--regions` list first.
    Region,
    /// The listed languages a version has, compared one by one in
    /// `--languages` order.
    Languages,
    /// Highest revision first.
    Revision,
    /// Good dump before bad dump.
    GoodDump,
    /// Regular dump before `(Alt)`.
    NoAlt,
    /// All parts found before a part missing (disc-based systems, with
    /// `--include incomplete`). Always first, so it is not in
    /// [`DEFAULT_PRIORITY`] and cannot be given to `--priority`.
    Complete,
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
            Criterion::Complete => "complete",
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
    /// Allowed languages, as No-Intro codes such as `En` (see
    /// [`resolve_languages`]). `None` allows every language.
    pub languages: Option<Vec<String>>,
}

/// Why a version was filtered out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Exclusion {
    /// Its type is excluded by default and not in `--include`, e.g. a beta.
    Type(ExcludableType),
    /// None of its regions is in `--regions`.
    Region,
    /// None of its languages is in `--languages`.
    Language,
    /// A BIOS entry for a system that `1g1r` copies no game of.
    NoGamesOfSystem,
    /// A BIOS entry that `1g1r` does not copy because no emulator would
    /// find it: no rule gives it a name an emulator looks for, and its
    /// system's emulator does not read every file in its folder (see
    /// `output::bios`).
    NoStandardName,
}

impl Filter {
    /// `None` if the version is allowed, otherwise the first reason it is
    /// not. A version is allowed in a region if any of its regions is in the
    /// list, e.g. `(Japan, USA)` with `--regions USA`. BIOS entries are never
    /// filtered; callers handle them separately.
    pub fn check(&self, game: &Game) -> Option<Exclusion> {
        self.check_names(game)
    }

    /// Like [`Filter::check`], for a version that was found: a version with
    /// a part missing ([`FoundGame::incomplete`]) is left out too, unless
    /// `incomplete` is in `--include`.
    pub fn check_found(&self, game: &Game, found: &FoundGame) -> Option<Exclusion> {
        self.check_names(game).or_else(|| {
            (found.incomplete && !self.include.contains(&ExcludableType::Incomplete))
                .then_some(Exclusion::Type(ExcludableType::Incomplete))
        })
    }

    fn check_names(&self, game: &Game) -> Option<Exclusion> {
        if let Some(t) = game.tags.types.iter().find(|t| !self.include.contains(t)) {
            return Some(Exclusion::Type(*t));
        }
        if let Some(regions) = &self.regions
            && !game.tags.regions.iter().any(|r| regions.contains(r))
        {
            return Some(Exclusion::Region);
        }
        if let Some(allowed) = &self.languages
            && let Some(languages) = languages_of(game)
            && !languages
                .iter()
                .any(|l| allowed.iter().any(|a| language_matches(a, l)))
        {
            return Some(Exclusion::Language);
        }
        None
    }
}

/// The language No-Intro implies for a region when a name has no language
/// tags, e.g. `Space Station (USA)` is English. Regions with more than one
/// main language (Canada, Belgium, Switzerland, Scandinavia, Asia, ...) are
/// not listed.
const IMPLIED_LANGUAGES: &[(&str, &str)] = &[
    ("World", "En"),
    ("Europe", "En"),
    ("USA", "En"),
    ("UK", "En"),
    ("United Kingdom", "En"),
    ("Ireland", "En"),
    ("Australia", "En"),
    ("New Zealand", "En"),
    ("Japan", "Ja"),
    ("Korea", "Ko"),
    ("China", "Zh"),
    ("Taiwan", "Zh"),
    ("Hong Kong", "Zh"),
    ("Brazil", "Pt"),
    ("Portugal", "Pt"),
    ("France", "Fr"),
    ("Germany", "De"),
    ("Austria", "De"),
    ("Italy", "It"),
    ("Spain", "Es"),
    ("Mexico", "Es"),
    ("Latin America", "Es"),
    ("Argentina", "Es"),
    ("Chile", "Es"),
    ("Colombia", "Es"),
    ("Peru", "Es"),
    ("Netherlands", "Nl"),
    ("Sweden", "Sv"),
    ("Norway", "No"),
    ("Denmark", "Da"),
    ("Finland", "Fi"),
    ("Poland", "Pl"),
    ("Czech", "Cs"),
    ("Hungary", "Hu"),
    ("Greece", "El"),
    ("Russia", "Ru"),
    ("Turkey", "Tr"),
];

/// A version's languages: its language tags, or, without tags, the
/// languages its regions imply. `None` when that is unknown (a region with
/// no single implied language); such versions are never filtered out by
/// language.
pub fn languages_of(game: &Game) -> Option<Vec<String>> {
    if !game.tags.languages.is_empty() {
        return Some(game.tags.languages.clone());
    }
    let mut out: Vec<String> = Vec::new();
    for region in &game.tags.regions {
        let (_, lang) = IMPLIED_LANGUAGES.iter().find(|(r, _)| r == region)?;
        if !out.iter().any(|l| l == lang) {
            out.push(lang.to_string());
        }
    }
    (!out.is_empty()).then_some(out)
}

/// Error when a `--languages` entry is not a language in any loaded DAT.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown language `{given}`. Languages in your DATs: {}", known.join(", "))]
pub struct UnknownLanguage {
    pub given: String,
    pub known: Vec<String>,
}

/// Every language in the DATs, tagged or implied by the region, sorted,
/// as base codes only: `En-GB` and `En-US` are listed as `En`, since `En`
/// covers them (see [`language_matches`]).
pub fn languages_in(dats: &[Dat]) -> std::collections::BTreeSet<String> {
    all_languages_in(dats)
        .iter()
        .map(|l| base_language(l).to_string())
        .collect()
}

/// The languages in the DATs for showing to the user: base codes, each
/// with its variants in parentheses, e.g. `De`, `En (En-GB, En-US)`.
pub fn language_list(dats: &[Dat]) -> Vec<String> {
    let all = all_languages_in(dats);
    languages_in(dats)
        .into_iter()
        .map(|base| {
            let variants: Vec<&str> = all
                .iter()
                .filter(|l| l.as_str() != base && base_language(l) == base)
                .map(String::as_str)
                .collect();
            if variants.is_empty() {
                base
            } else {
                format!("{base} ({})", variants.join(", "))
            }
        })
        .collect()
}

/// Every language code in the DATs, variants such as `En-GB` included.
fn all_languages_in(dats: &[Dat]) -> std::collections::BTreeSet<String> {
    dats.iter()
        .flat_map(|d| &d.games)
        .filter_map(languages_of)
        .flatten()
        .collect()
}

/// `En` for `En-GB`; the code itself if it has no variant.
fn base_language(code: &str) -> &str {
    code.split_once('-').map_or(code, |(base, _)| base)
}

/// Whether a listed language covers a version's language: `En` covers
/// `En`, `En-GB` and `En-US`; `En-GB` covers only `En-GB`.
pub fn language_matches(listed: &str, language: &str) -> bool {
    listed == language || (!listed.contains('-') && base_language(language) == listed)
}

/// Check user-given language codes against the languages in the DATs
/// (tagged or implied), ignoring case, and return them spelled as No-Intro
/// spells them (`en` -> `En`). A base code such as `En` and a variant such
/// as `En-GB` are both accepted.
pub fn resolve_languages(given: &[String], dats: &[Dat]) -> Result<Vec<String>, UnknownLanguage> {
    let all = all_languages_in(dats);
    let bases = languages_in(dats);
    given
        .iter()
        .map(|g| {
            bases
                .iter()
                .chain(&all)
                .find(|k| k.eq_ignore_ascii_case(g.trim()))
                .cloned()
                .ok_or_else(|| UnknownLanguage {
                    given: g.clone(),
                    known: language_list(dats),
                })
        })
        .collect()
}

/// How versions are ranked: the full criterion order (see
/// [`priority_order`]) and the regions and languages in priority order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ranking {
    pub order: Vec<Criterion>,
    /// Regions, best first, spelled as the DATs spell them. A version with
    /// several regions ranks by its best one.
    pub regions: Vec<String>,
    /// Languages, best first, as No-Intro codes. A language counts at the
    /// first entry that covers it (see [`language_matches`]). See
    /// `language_key` for how versions compare.
    pub languages: Vec<String>,
}

impl Ranking {
    /// Compare two versions: `Less` means `a` ranks higher. `Equal` means
    /// no criterion tells them apart.
    pub fn compare(&self, a: &Game, b: &Game) -> Ordering {
        self.order
            .iter()
            .map(|&c| self.compare_on(c, a, b))
            .find(|o| o.is_ne())
            .unwrap_or(Ordering::Equal)
    }

    /// The criterion that tells `a` and `b` apart (the first one, in
    /// priority order, on which they differ), or `None` if they rank the
    /// same.
    pub fn decided_by(&self, a: &Game, b: &Game) -> Option<Criterion> {
        self.order
            .iter()
            .copied()
            .find(|&c| self.compare_on(c, a, b).is_ne())
    }

    fn compare_on(&self, c: Criterion, a: &Game, b: &Game) -> Ordering {
        match c {
            // `false` sorts first.
            Criterion::Original => a.tags.rerelease.cmp(&b.tags.rerelease),
            Criterion::Region => self.region_rank(a).cmp(&self.region_rank(b)),
            Criterion::Languages => self.language_key(a).cmp(&self.language_key(b)),
            Criterion::Revision => b.tags.revision.cmp(&a.tags.revision),
            Criterion::GoodDump => a.is_bad_dump().cmp(&b.is_bad_dump()),
            Criterion::NoAlt => a.tags.alt.cmp(&b.tags.alt),
            // Depends on the files found, not on the names: see `select`.
            Criterion::Complete => Ordering::Equal,
        }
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

    /// Smaller ranks higher: the positions of the version's listed
    /// languages, best first, compared one by one. The best listed language
    /// decides; if that is the same, the next one does, and so on, so
    /// `(Sv,En)` ranks above `(Sv)` and `(Sv,De)` when the list is
    /// `Sv,En,De`. Languages that are not listed never count, so `(Sv)` and
    /// `(Sv,Fr,De)` rank the same. Versions with no listed language (or an
    /// unknown one) come last.
    fn language_key(&self, game: &Game) -> Vec<usize> {
        let missing = self.languages.len();
        let mut positions: Vec<usize> = languages_of(game)
            .unwrap_or_default()
            .iter()
            .filter_map(|l| self.languages.iter().position(|x| language_matches(x, l)))
            .collect();
        positions.sort_unstable();
        positions.dedup();
        // Pad, so that having the next listed language beats not having it.
        positions.resize(missing, missing);
        positions
    }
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
    /// For each version in `not_chosen`, the criterion on which it lost to
    /// `chosen`. `None` means it ranked the same, so the earlier one in the
    /// group (the parent first) was picked.
    pub decided_by: Vec<Option<Criterion>>,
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
    select_groups(dats, matched, filter, ranking, false)
}

/// Like [`select`], for DATs cut down to a game list (`1g1r --games`):
/// every group is the user's own pick, so a group with no allowed version
/// and nothing found is not left out but red, and the user sees it.
pub fn select_listed(
    dats: &[Dat],
    matched: &MatchReport,
    filter: &Filter,
    ranking: &Ranking,
) -> Vec<GroupChoice> {
    select_groups(dats, matched, filter, ranking, true)
}

fn select_groups(
    dats: &[Dat],
    matched: &MatchReport,
    filter: &Filter,
    ranking: &Ranking,
    keep_every_group: bool,
) -> Vec<GroupChoice> {
    let found: HashMap<(usize, GameId), &FoundGame> =
        matched.games.iter().map(|g| ((g.dat, g.game), g)).collect();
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
            let is_found = |g: &GameId| found.contains_key(&(d, *g));
            let incomplete = |g: &GameId| found.get(&(d, *g)).is_some_and(|f| f.incomplete);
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
                .filter_map(|&g| {
                    let f = found.get(&(d, g))?;
                    filter.check_found(dat.game(g), f).map(|e| (g, e))
                })
                .collect();
            let mut found_allowed: Vec<GameId> = allowed
                .iter()
                .copied()
                .filter(|g| is_found(g) && left_out.iter().all(|(l, _)| l != g))
                .collect();
            rank(&mut found_allowed);
            // A complete version always ranks above one with a part missing
            // (only found with `--include incomplete`), whatever the order.
            found_allowed.sort_by_key(|g| incomplete(g));

            let (light, chosen, better, not_chosen, decided_by) = match found_allowed.split_first()
            {
                Some((&chosen, rest)) => {
                    // A chosen version with a part missing is itself better
                    // when complete, so it is listed too.
                    let better: Vec<GameId> = allowed
                        .iter()
                        .copied()
                        .filter(|&g| {
                            ranking.compare(dat.game(g), dat.game(chosen)) == Ordering::Less
                                || (g == chosen && incomplete(&g))
                        })
                        .collect();
                    let light = if better.is_empty() {
                        TrafficLight::Green
                    } else {
                        TrafficLight::Yellow
                    };
                    let decided_by = rest
                        .iter()
                        .map(|&g| {
                            if incomplete(&g) && !incomplete(&chosen) {
                                Some(Criterion::Complete)
                            } else {
                                ranking.decided_by(dat.game(g), dat.game(chosen))
                            }
                        })
                        .collect();
                    (light, Some(chosen), better, rest.to_vec(), decided_by)
                }
                None if !left_out.is_empty() => (
                    TrafficLight::Orange,
                    None,
                    allowed.clone(),
                    Vec::new(),
                    Vec::new(),
                ),
                None if !allowed.is_empty() || keep_every_group => (
                    TrafficLight::Red,
                    None,
                    allowed.clone(),
                    Vec::new(),
                    Vec::new(),
                ),
                None => continue,
            };
            out.push(GroupChoice {
                dat: d,
                parent: group.parent,
                light,
                chosen,
                better,
                not_chosen,
                decided_by,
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
            discs: Vec::new(),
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
                    generated: Vec::new(),
                    incomplete: false,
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
        let regions: Vec<String> = ["USA", "World", "Europe"].map(String::from).to_vec();
        let filter = Filter {
            regions: Some(regions.clone()),
            include: Vec::new(),
            languages: None,
        };
        let ranking = Ranking {
            order: priority_order(priority).unwrap(),
            regions,
            languages: ["En", "Fr", "De"].map(String::from).to_vec(),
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
        assert_eq!(c.decided_by, [Some(Criterion::Region)]);
    }

    #[test]
    fn versions_that_rank_the_same_are_listed_as_tied() {
        let d = pc_dat(&[
            ("1", None, "Beta Game (USA)"),
            ("2", Some("1"), "Beta Game (USA) (Alt 1)"),
            ("3", Some("1"), "Beta Game (USA, Europe)"),
        ]);
        let c = &default_choice(
            &d,
            &[
                "Beta Game (USA)",
                "Beta Game (USA) (Alt 1)",
                "Beta Game (USA, Europe)",
            ],
        )[0];
        assert_eq!(name(&d, c.chosen), Some("Beta Game (USA)"));
        // (USA, Europe) ranks as USA: the same as the parent, so DAT order
        // decided. The (Alt 1) ranks lower, so it is not tied.
        assert_eq!(c.not_chosen, [GameId(2), GameId(1)]);
        assert_eq!(c.decided_by, [None, Some(Criterion::NoAlt)]);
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

    // --- Languages -----------------------------------------------------------

    #[test]
    fn languages_come_from_tags_or_from_the_region() {
        let langs = |name: &str| languages_of(&game(name));
        assert_eq!(
            langs("A (Europe) (Fr,De)"),
            Some(vec!["Fr".into(), "De".into()])
        );
        assert_eq!(langs("A (USA)"), Some(vec!["En".into()]));
        assert_eq!(
            langs("A (Japan, USA)"),
            Some(vec!["Ja".into(), "En".into()])
        );
        assert_eq!(langs("A (USA, Europe)"), Some(vec!["En".into()]));
        // No single language for Canada: unknown.
        assert_eq!(langs("A (Canada)"), None);
        assert_eq!(langs("A (USA, Canada)"), None);
    }

    #[test]
    fn the_language_filter_keeps_versions_with_a_listed_language() {
        let filter = Filter {
            languages: Some(vec!["En".to_string(), "Sv".to_string()]),
            ..Filter::default()
        };
        assert_eq!(filter.check(&game("A (Europe)")), None);
        assert_eq!(filter.check(&game("A (Europe) (En,Fr,De)")), None);
        assert_eq!(filter.check(&game("A (Sweden)")), None);
        assert_eq!(
            filter.check(&game("A (Europe) (Fr,De)")),
            Some(Exclusion::Language)
        );
        assert_eq!(filter.check(&game("A (Japan)")), Some(Exclusion::Language));
        // Unknown languages are never filtered out.
        assert_eq!(filter.check(&game("A (Canada)")), None);
    }

    #[test]
    fn languages_are_resolved_against_the_dats() {
        let d = pc_dat(&[
            ("1", None, "Alpha (Europe) (En,Fr)"),
            ("2", Some("1"), "Alpha (Japan)"),
        ]);
        let given = ["en".to_string(), "JA".to_string(), "fr".to_string()];
        assert_eq!(
            resolve_languages(&given, std::slice::from_ref(&d)).unwrap(),
            ["En", "Ja", "Fr"]
        );
        let err = resolve_languages(&["sv".to_string()], std::slice::from_ref(&d)).unwrap_err();
        assert_eq!(err.known, ["En", "Fr", "Ja"]);
    }

    #[test]
    fn a_base_language_covers_its_variants() {
        let d = pc_dat(&[
            ("1", None, "Alpha (USA) (En-US)"),
            ("2", Some("1"), "Alpha (Europe) (En-GB,Fr)"),
            ("3", Some("1"), "Alpha (Spain) (Es-ES)"),
        ]);
        let dats = std::slice::from_ref(&d);
        // The base code covers the variants.
        assert_eq!(
            languages_in(dats).into_iter().collect::<Vec<_>>(),
            ["En", "Es", "Fr"]
        );
        // Both a base code and a variant are accepted.
        assert_eq!(
            resolve_languages(&["en".to_string(), "en-gb".to_string()], dats).unwrap(),
            ["En", "En-GB"]
        );
        let err = resolve_languages(&["en-au".to_string()], dats).unwrap_err();
        assert_eq!(err.known, ["En (En-GB, En-US)", "Es (Es-ES)", "Fr"]);

        assert!(language_matches("En", "En-GB"));
        assert!(language_matches("En", "En"));
        assert!(language_matches("En-GB", "En-GB"));
        assert!(!language_matches("En-GB", "En-US"));
        assert!(!language_matches("En-GB", "En"));

        // `En` allows and ranks every English variant the same.
        let ranking = Ranking {
            order: DEFAULT_PRIORITY.to_vec(),
            regions: vec!["USA".to_string(), "Europe".to_string()],
            languages: vec!["En".to_string()],
        };
        assert_eq!(
            ranking.decided_by(&game("A (USA) (En-US)"), &game("A (USA) (En-GB)")),
            None
        );
        // `En-GB,En`: British English first, then any other English.
        let ranking = Ranking {
            languages: vec!["En-GB".to_string(), "En".to_string()],
            ..ranking
        };
        assert_eq!(
            ranking.compare(&game("A (USA) (En-GB)"), &game("A (USA) (En-US)")),
            Ordering::Less
        );
        let filter = Filter {
            regions: None,
            include: Vec::new(),
            languages: Some(vec!["En".to_string()]),
        };
        assert_eq!(
            filter.check(&game("A (Spain) (Es-ES)")),
            Some(Exclusion::Language)
        );
        assert_eq!(filter.check(&game("A (Europe) (En-GB,Fr)")), None);
    }

    #[test]
    fn a_game_found_only_in_other_languages_is_orange() {
        let d = pc_dat(&[
            ("1", None, "Alpha (Europe) (En,Fr,De)"),
            ("2", Some("1"), "Alpha (Europe) (Fr,De)"),
        ]);
        let regions = vec!["Europe".to_string()];
        let filter = Filter {
            regions: Some(regions.clone()),
            include: Vec::new(),
            languages: Some(vec!["En".to_string()]),
        };
        let ranking = Ranking {
            order: DEFAULT_PRIORITY.to_vec(),
            regions,
            languages: vec!["En".to_string()],
        };
        let c = &select(
            std::slice::from_ref(&d),
            &found(&d, &["Alpha (Europe) (Fr,De)"]),
            &filter,
            &ranking,
        )[0];
        assert_eq!(c.light, TrafficLight::Orange);
        assert_eq!(c.left_out, [(GameId(1), Exclusion::Language)]);
    }

    #[test]
    fn listed_languages_rank_one_by_one() {
        let ranking = Ranking {
            order: DEFAULT_PRIORITY.to_vec(),
            regions: vec!["Europe".to_string()],
            languages: vec!["Sv".to_string(), "En".to_string(), "De".to_string()],
        };
        let mut names = vec![
            "A (Europe) (Fr,De)",
            "A (Europe) (En,Fr,De)",
            "A (Europe) (Sv,De)",
            "A (Europe) (En,Fr)",
            "A (Europe) (Sv,Fr)",
            "A (Europe) (En,Sv)",
            "A (Europe) (Sv)",
        ];
        names.sort_by(|a, b| ranking.compare(&game(a), &game(b)));
        assert_eq!(
            names,
            [
                // Swedish first; then the next listed language decides.
                "A (Europe) (En,Sv)",
                "A (Europe) (Sv,De)",
                // Unlisted languages do not count: these two tie, DAT order.
                "A (Europe) (Sv,Fr)",
                "A (Europe) (Sv)",
                // Then English, with German before without.
                "A (Europe) (En,Fr,De)",
                "A (Europe) (En,Fr)",
                "A (Europe) (Fr,De)",
            ]
        );
        assert_eq!(
            ranking.compare(&game("A (Europe) (Sv)"), &game("A (Europe) (Sv,Fr,Es)")),
            Ordering::Equal
        );
        // An implied language counts like a tag.
        assert_eq!(
            ranking.compare(&game("A (Europe)"), &game("A (Europe) (Fr,De)")),
            Ordering::Less
        );
    }
}
