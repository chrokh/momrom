//! A hand-picked list of games for `1g1r --games`: build a small collection,
//! e.g. 20 to 50 games for a handheld, instead of the whole library.
//!
//! The list is a text file with one game per line, written as its title
//! without tags (`Quest`). `#` starts a comment line. A line can name the
//! system first, `snes/Quest`; the text before the first `/` counts as a
//! system only if it is a name momrom knows (see [`system_from_name`]),
//! otherwise the whole line is the title.
//!
//! A line picks every game group (a parent and its clones) with a version
//! whose title is the same as the line's. The comparison ignores case,
//! spaces and punctuation, an article written first or last (`The Quest`,
//! `Quest, The`) and tags pasted along with the title (`Quest (USA)`). It is
//! never a search for part of a name: `Quest` does not pick `Quest
//! Collection` or `2 Games in 1 - Quest + Ball Game`, which are games of
//! their own in the DATs. A line that matches nothing stops the run, with
//! suggestions; momrom never guesses.
//!
//! BIOS entries are kept whatever the list says, so a handheld still gets
//! the BIOS files its games need.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;

use crate::dat::{Dat, Game, GameId, Group, NameTags, System};

/// One line of a game list that names a game.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The line number in the file, from 1.
    pub line: usize,
    /// The line as written, trimmed.
    pub text: String,
    /// The system named before a `/`, if any.
    pub system: Option<System>,
    /// What names the game: the line without the system.
    pub title: String,
    /// The text before the first `/` when it is not a known system, e.g.
    /// `snse` in `snse/Quest`. Only used to suggest a system if the line
    /// matches nothing.
    pub not_a_system: Option<String>,
}

/// A parsed game list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GameList {
    pub entries: Vec<Entry>,
}

impl GameList {
    /// Parse a game list. Empty lines and lines starting with `#` are
    /// skipped.
    pub fn parse(text: &str) -> GameList {
        let mut entries = Vec::new();
        for (i, raw) in text.lines().enumerate() {
            let line = raw.trim().trim_start_matches('\u{feff}').trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (system, title, not_a_system) = match line.split_once('/') {
                Some((before, after)) => match system_from_name(before) {
                    Some(system) => (Some(system), after.trim().to_string(), None),
                    None => (None, line.to_string(), Some(before.trim().to_string())),
                },
                None => (None, line.to_string(), None),
            };
            entries.push(Entry {
                line: i + 1,
                text: line.to_string(),
                system,
                title,
                not_a_system,
            });
        }
        GameList { entries }
    }
}

/// Names momrom accepts for a system in a game list, besides its folder
/// name, its DAT name and its short name. Compared ignoring case, spaces
/// and punctuation.
const SYSTEM_ALIASES: &[(System, &[&str])] = &[
    (
        System::Nes,
        &["Nintendo Entertainment System", "Famicom", "FC"],
    ),
    (
        System::Snes,
        &["Super Nintendo", "Super NES", "Super Famicom", "SFC"],
    ),
    (
        System::MegaDrive,
        &[
            "Genesis",
            "Sega Genesis",
            "Sega Mega Drive",
            "MD",
            "Mega Drive - Genesis",
        ],
    ),
    (System::GameBoy, &["GB", "Gameboy"]),
    (
        System::GameBoyColor,
        &["GBC", "Gameboy Color", "Game Boy Colour", "Gameboy Colour"],
    ),
    (System::GameBoyAdvance, &["GBA", "Gameboy Advance"]),
    (System::Nintendo64, &["N64"]),
    (System::NintendoDs, &["DS", "NDS"]),
    (
        System::PlayStation,
        &[
            "PSX",
            "PS1",
            "PS",
            "PSOne",
            "PlayStation 1",
            "Sony PlayStation",
        ],
    ),
];

/// Every name momrom accepts for `system` in a game list: its output folder
/// name first (`snes`), then its DAT name, short name and aliases.
pub fn system_names(system: System) -> Vec<&'static str> {
    let mut names = vec![
        crate::output::folder_of(system),
        system.dat_name(),
        system.short_name(),
    ];
    if let Some((_, aliases)) = SYSTEM_ALIASES.iter().find(|(s, _)| *s == system) {
        names.extend(aliases.iter().copied());
    }
    names
}

/// The system a name in a game list stands for, ignoring case, spaces and
/// punctuation: the output folder name (`snes`), the DAT name (`Nintendo -
/// Super Nintendo Entertainment System`), the short name (`SNES`) or a
/// common alias (`Super Nintendo`, `Genesis`, `PS1`).
pub fn system_from_name(name: &str) -> Option<System> {
    let wanted = squash(name);
    if wanted.is_empty() {
        return None;
    }
    System::ALL
        .into_iter()
        .find(|&s| system_names(s).iter().any(|n| squash(n) == wanted))
}

/// The system a folder is named after, more strictly than
/// [`system_from_name`]: spaces, `-`, `_` and `.` count as one separator
/// rather than nothing, so an alphabetical folder such as `P - S` is not
/// the short name `PS`. Case is ignored.
pub(crate) fn system_from_folder_name(name: &str) -> Option<System> {
    let wanted = words(name);
    if wanted.is_empty() {
        return None;
    }
    System::ALL
        .into_iter()
        .find(|&s| system_names(s).iter().any(|n| words(n) == wanted))
}

/// Lower case, with runs of spaces and `-_.` made one space.
fn words(s: &str) -> String {
    s.split(|c: char| c.is_whitespace() || matches!(c, '-' | '_' | '.'))
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

/// The closest system name to `name`, for a suggestion.
fn closest_system(name: &str) -> Option<&'static str> {
    let wanted = squash(name);
    System::ALL
        .into_iter()
        .flat_map(|s| {
            let folder = crate::output::folder_of(s);
            system_names(s).into_iter().map(move |n| (n, folder))
        })
        .map(|(n, folder)| (distance(&squash(n), &wanted), folder))
        .filter(|&(d, _)| d <= 2)
        .min_by_key(|&(d, _)| d)
        .map(|(_, folder)| folder)
}

/// Lower case, letters and digits only.
fn squash(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// What two titles are compared by: lower case, letters and digits only,
/// without an English article written first (`The Quest`) or last
/// (`Quest, The`, as No-Intro writes it).
fn title_key(title: &str) -> String {
    let t = title.trim();
    let lower = t.to_lowercase();
    let t = if let Some(rest) = lower.strip_suffix(", the") {
        rest.to_string()
    } else if let Some(rest) = lower.strip_prefix("the ") {
        rest.to_string()
    } else {
        lower
    };
    squash(&t)
}

/// The keys a line can match: the line as written, and the line without
/// tags, in case the user pasted a full name such as `Quest (USA)`.
fn line_keys(title: &str) -> Vec<String> {
    let mut keys = vec![title_key(title)];
    let stripped = title_key(&NameTags::parse(title).title);
    if !keys.contains(&stripped) {
        keys.push(stripped);
    }
    keys.retain(|k| !k.is_empty());
    keys
}

/// The game groups a list picked, per DAT.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Picked {
    /// For each DAT (by index), the indexes into [`Dat::groups`] picked.
    pub groups: Vec<BTreeSet<usize>>,
}

impl Picked {
    /// Number of game groups picked.
    pub fn len(&self) -> usize {
        self.groups.iter().map(BTreeSet::len).sum()
    }

    /// Whether nothing was picked.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Why a line of the list picked nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// No game has this title. `suggestions` are close titles, written as
    /// lines that would pick them (`snes/Quest - The Return`), best first.
    NotFound {
        suggestions: Vec<String>,
        /// The text before `/` was not a known system; the closest system
        /// folder name, if one is close.
        system: Option<&'static str>,
    },
    /// The line names a system the DATs given do not cover.
    NoDat(System),
}

/// A line of the list that picked nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unresolved {
    pub entry: Entry,
    pub problem: Problem,
}

/// Lines of the list that picked nothing. The run stops before scanning.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub struct UnresolvedLines(pub Vec<Unresolved>);

impl fmt::Display for UnresolvedLines {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} of the game list match no game in the DATs. Correct them and run again; momrom does not guess.",
            if self.0.len() == 1 {
                "1 line".to_string()
            } else {
                format!("{} lines", self.0.len())
            }
        )
    }
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Problem::NoDat(system) => write!(f, "no DAT for {} was given", system.short_name()),
            Problem::NotFound {
                suggestions,
                system,
            } => {
                // The system is the mistake; titles would only distract.
                if let Some(system) = system {
                    return write!(f, "unknown system, did you mean `{system}`?");
                }
                if suggestions.is_empty() {
                    f.write_str("no game with this title")
                } else {
                    f.write_str("did you mean: ")?;
                    let quoted: Vec<String> =
                        suggestions.iter().map(|s| format!("`{s}`")).collect();
                    f.write_str(&quoted.join(", "))
                }
            }
        }
    }
}

/// How many suggestions are shown per line.
const SUGGESTIONS: usize = 3;

/// A game group, for matching: which DAT, which group, its keys and the
/// title shown in suggestions.
struct Candidate {
    dat: usize,
    group: usize,
    system: System,
    title: String,
    keys: BTreeSet<String>,
}

fn candidates(dats: &[Dat]) -> Vec<Candidate> {
    let mut out = Vec::new();
    for (d, dat) in dats.iter().enumerate() {
        if dat.bios_only {
            continue;
        }
        for (g, group) in dat.groups.iter().enumerate() {
            let games: Vec<&Game> = group
                .members
                .iter()
                .map(|&id| dat.game(id))
                .filter(|game| !game.is_bios)
                .collect();
            let Some(first) = games.first() else {
                continue;
            };
            let keys: BTreeSet<String> = games
                .iter()
                .map(|game| title_key(&game.tags.title))
                .filter(|k| !k.is_empty())
                .collect();
            let parent = dat.game(group.parent);
            let title = if parent.is_bios {
                first.tags.title.clone()
            } else {
                parent.tags.title.clone()
            };
            out.push(Candidate {
                dat: d,
                group: g,
                system: dat.system,
                title,
                keys,
            });
        }
    }
    out
}

/// Which game groups the list picks. Every line must pick at least one; if
/// any does not, all such lines are returned, with suggestions, so the user
/// can correct the list at once.
///
/// A line without a system picks the game on every system that has it. A
/// line that matches several games on one system picks all of them: a
/// mistake copies a game too many rather than losing one.
pub fn resolve(list: &GameList, dats: &[Dat]) -> Result<Picked, UnresolvedLines> {
    let all = candidates(dats);
    let mut by_key: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, c) in all.iter().enumerate() {
        for k in &c.keys {
            by_key.entry(k.as_str()).or_default().push(i);
        }
    }
    let systems: BTreeSet<System> = dats.iter().map(|d| d.system).collect();

    let mut picked = Picked {
        groups: vec![BTreeSet::new(); dats.len()],
    };
    let mut problems = Vec::new();
    for entry in &list.entries {
        if let Some(system) = entry.system
            && !systems.contains(&system)
        {
            problems.push(Unresolved {
                entry: entry.clone(),
                problem: Problem::NoDat(system),
            });
            continue;
        }
        let in_system = |c: &Candidate| entry.system.is_none_or(|s| s == c.system);
        let keys = line_keys(&entry.title);
        let hits: BTreeSet<usize> = keys
            .iter()
            .filter_map(|k| by_key.get(k.as_str()))
            .flatten()
            .copied()
            .filter(|&i| in_system(&all[i]))
            .collect();
        if hits.is_empty() {
            // `snse/Quest`: suggest titles for `Quest`, and a system.
            let (title, system) = match &entry.not_a_system {
                Some(before) => (
                    entry.title[before.len()..]
                        .trim_start()
                        .trim_start_matches('/')
                        .trim()
                        .to_string(),
                    closest_system(before),
                ),
                None => (entry.title.clone(), None),
            };
            let suggestions = suggest(&all, &title, entry.system);
            problems.push(Unresolved {
                entry: entry.clone(),
                problem: Problem::NotFound {
                    suggestions,
                    system,
                },
            });
            continue;
        }
        for i in hits {
            picked.groups[all[i].dat].insert(all[i].group);
        }
    }
    if problems.is_empty() {
        Ok(picked)
    } else {
        Err(UnresolvedLines(problems))
    }
}

/// Up to [`SUGGESTIONS`] titles close to `title`, as lines that would pick
/// them: first those a few typos away, then those that begin with it.
fn suggest(all: &[Candidate], title: &str, system: Option<System>) -> Vec<String> {
    let keys = line_keys(title);
    let Some(wanted) = keys.first() else {
        return Vec::new();
    };
    let limit = (wanted.chars().count() / 3).max(2);
    // (score, line) -> deduplicated, best first.
    let mut scored: BTreeMap<(usize, usize, String), ()> = BTreeMap::new();
    for c in all.iter().filter(|c| system.is_none_or(|s| s == c.system)) {
        let best = c
            .keys
            .iter()
            .flat_map(|k| keys.iter().map(move |w| (k, w)))
            .map(|(k, w)| {
                let d = distance(k, w);
                if d <= limit {
                    (0, d)
                } else if k.starts_with(w.as_str()) || w.starts_with(k.as_str()) {
                    (1, k.len().abs_diff(w.len()))
                } else {
                    (2, 0)
                }
            })
            .min();
        if let Some((tier, d)) = best
            && tier < 2
        {
            let line = format!("{}/{}", crate::output::folder_of(c.system), c.title);
            scored.insert((tier, d, line), ());
        }
    }
    let mut out: Vec<String> = Vec::new();
    for (_, _, line) in scored.into_keys() {
        if !out.contains(&line) {
            out.push(line);
        }
        if out.len() == SUGGESTIONS {
            break;
        }
    }
    out
}

/// Edit distance between two strings, by characters.
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, &cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            let next = (row[j + 1] + 1).min(row[j] + 1).min(prev + cost);
            prev = row[j + 1];
            row[j + 1] = next;
        }
    }
    row[b.len()]
}

/// The DATs with only the picked game groups, and every BIOS entry. Game
/// ids are renumbered; everything else is as in the DAT, so scanning,
/// matching, selection and the reports work on the picked games alone.
/// A BIOS-only DAT is kept whole.
pub fn retain(dats: &[Dat], picked: &Picked) -> Vec<Dat> {
    dats.iter()
        .enumerate()
        .map(|(d, dat)| {
            if dat.bios_only {
                return dat.clone();
            }
            let keep_group = |g: usize| picked.groups.get(d).is_some_and(|set| set.contains(&g));
            let mut keep = vec![false; dat.games.len()];
            for (g, group) in dat.groups.iter().enumerate() {
                for &id in &group.members {
                    keep[id.0] = keep_group(g) || dat.game(id).is_bios;
                }
            }
            let mut new_id: Vec<Option<GameId>> = vec![None; dat.games.len()];
            let mut games = Vec::new();
            for (i, game) in dat.games.iter().enumerate() {
                if keep[i] {
                    new_id[i] = Some(GameId(games.len()));
                    games.push(game.clone());
                }
            }
            for game in &mut games {
                game.parent = game.parent.and_then(|p| new_id[p.0]);
            }
            let groups = dat
                .groups
                .iter()
                .filter_map(|group| {
                    let members: Vec<GameId> =
                        group.members.iter().filter_map(|m| new_id[m.0]).collect();
                    let parent = new_id[group.parent.0].or_else(|| members.first().copied())?;
                    Some(Group {
                        name: group.name.clone(),
                        parent,
                        members,
                    })
                })
                .collect();
            Dat {
                games,
                groups,
                ..dat.clone()
            }
        })
        .collect()
}

#[cfg(test)]
mod tests;
