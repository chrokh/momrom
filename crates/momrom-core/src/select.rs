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

use std::fmt;
use std::str::FromStr;

use crate::dat::{ExcludableType, Game};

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
}
