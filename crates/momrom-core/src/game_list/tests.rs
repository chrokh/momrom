//! Tests with small synthetic DATs. No real DAT content is used.

use super::*;

fn dat(system: &str, games: &[(&str, Option<&str>, &str)]) -> Dat {
    let games: String = games
        .iter()
        .map(|(id, clone_of, name)| {
            let clone = clone_of
                .map(|c| format!(r#" cloneofid="{c}""#))
                .unwrap_or_default();
            let bios = if name.starts_with("[BIOS]") {
                r#" isbios="yes""#
            } else {
                ""
            };
            format!(
                r#"<game name="{name}" id="{id}"{clone}{bios}>
		<description>{name}</description>
		<rom name="{name}.bin" size="1024" crc="0badf00d" sha1="0123456789abcdef0123456789abcdef01234567"/>
	</game>"#
            )
        })
        .collect();
    let xml = format!(
        r#"<?xml version="1.0"?>
<datafile>
	<header><name>{system}</name><description>{system}</description><version>1</version><homepage>No-Intro</homepage><url>https://www.no-intro.org</url></header>
	{games}
</datafile>"#
    );
    Dat::parse_str(&xml).unwrap()
}

fn snes() -> Dat {
    dat(
        "Nintendo - Super Nintendo Entertainment System",
        &[
            ("0001", None, "Quest (USA)"),
            ("0002", Some("0001"), "Quest (Europe)"),
            ("0003", Some("0001"), "Kuesuto (Japan)"),
            ("0004", None, "Quest Collection (USA)"),
            ("0005", None, "2 Games in 1 - Quest + Ball Game (Europe)"),
            ("0006", None, "Legend of Rocks, The (USA)"),
            ("0007", None, "Ball Game (USA)"),
            ("0008", None, "[BIOS] Add-On (Japan)"),
        ],
    )
}

fn gba() -> Dat {
    dat(
        "Nintendo - Game Boy Advance",
        &[
            ("0001", None, "Quest (Europe)"),
            ("0002", None, "Space Race (USA)"),
            ("0003", Some("0002"), "Space Race (Japan)"),
        ],
    )
}

/// The names of the picked groups' parents, per DAT.
fn picked_names(dats: &[Dat], picked: &Picked) -> Vec<Vec<String>> {
    dats.iter()
        .zip(&picked.groups)
        .map(|(d, set)| {
            set.iter()
                .map(|&g| d.game(d.groups[g].parent).name.clone())
                .collect()
        })
        .collect()
}

fn pick(text: &str, dats: &[Dat]) -> Vec<Vec<String>> {
    let picked = resolve(&GameList::parse(text), dats).unwrap();
    picked_names(dats, &picked)
}

#[test]
fn parses_lines_comments_and_systems() {
    let list = GameList::parse(
        "# my handheld\n\n  Quest  \nsnes/Ball Game\nSuper Nintendo / Space Race\nAB/CD\n",
    );
    let e = &list.entries;
    assert_eq!(e.len(), 4);
    assert_eq!(
        (e[0].line, e[0].title.as_str(), e[0].system),
        (3, "Quest", None)
    );
    assert_eq!(
        (e[1].title.as_str(), e[1].system),
        ("Ball Game", Some(System::Snes))
    );
    assert_eq!(
        (e[2].title.as_str(), e[2].system),
        ("Space Race", Some(System::Snes))
    );
    // Not a system: the whole line is the title.
    assert_eq!((e[3].title.as_str(), e[3].system), ("AB/CD", None));
    assert_eq!(e[3].not_a_system.as_deref(), Some("AB"));
}

#[test]
fn knows_systems_by_folder_dat_name_and_alias() {
    for name in [
        "snes",
        "SNES",
        "Super Nintendo",
        "super-nintendo",
        "Nintendo - Super Nintendo Entertainment System",
        "SFC",
    ] {
        assert_eq!(system_from_name(name), Some(System::Snes), "{name}");
    }
    assert_eq!(system_from_name("genesis"), Some(System::MegaDrive));
    assert_eq!(system_from_name("Mega Drive"), Some(System::MegaDrive));
    assert_eq!(system_from_name("PS1"), Some(System::PlayStation));
    assert_eq!(system_from_name("psx"), Some(System::PlayStation));
    assert_eq!(system_from_name("GBC"), Some(System::GameBoyColor));
    assert_eq!(system_from_name("Game Boy"), Some(System::GameBoy));
    assert_eq!(system_from_name("nintendo"), None);
    assert_eq!(system_from_name(""), None);
}

#[test]
fn a_title_picks_the_whole_group_and_never_a_collection() {
    let dats = [snes()];
    assert_eq!(pick("Quest", &dats), [vec!["Quest (USA)".to_string()]]);
}

#[test]
fn a_clone_with_another_title_picks_its_group() {
    let dats = [snes()];
    assert_eq!(pick("kuesuto", &dats), [vec!["Quest (USA)".to_string()]]);
}

#[test]
fn a_collection_is_picked_only_by_its_own_title() {
    let dats = [snes()];
    assert_eq!(
        pick("2 Games in 1 - Quest + Ball Game", &dats),
        [vec![
            "2 Games in 1 - Quest + Ball Game (Europe)".to_string()
        ]]
    );
}

#[test]
fn case_punctuation_articles_and_tags_are_ignored() {
    let dats = [snes()];
    let want = [vec!["Legend of Rocks, The (USA)".to_string()]];
    for line in [
        "The Legend of Rocks",
        "legend of rocks, the",
        "Legend of Rocks",
        "LEGEND OF ROCKS (USA)",
        "Legend-of-Rocks",
    ] {
        assert_eq!(pick(line, &dats), want, "{line}");
    }
    assert_eq!(
        pick("2 games in 1: quest + ball game", &dats),
        [vec![
            "2 Games in 1 - Quest + Ball Game (Europe)".to_string()
        ]]
    );
}

#[test]
fn a_line_without_system_picks_every_system_and_with_one_only_that() {
    let dats = [snes(), gba()];
    assert_eq!(
        pick("Quest", &dats),
        [
            vec!["Quest (USA)".to_string()],
            vec!["Quest (Europe)".to_string()]
        ]
    );
    assert_eq!(
        pick("gba/Quest", &dats),
        [vec![], vec!["Quest (Europe)".to_string()]]
    );
}

#[test]
fn lines_that_match_nothing_stop_with_suggestions() {
    let dats = [snes(), gba()];
    let err = resolve(
        &GameList::parse("Qeust\nsnes/Space Race\nsnse/Ball Game\nBall Game\nQuest II"),
        &dats,
    )
    .unwrap_err();
    let lines: Vec<usize> = err.0.iter().map(|u| u.entry.line).collect();
    assert_eq!(lines, [1, 2, 3, 5]);

    let Problem::NotFound { suggestions, .. } = &err.0[0].problem else {
        panic!("{:?}", err.0[0]);
    };
    assert_eq!(suggestions[..2], ["gba/Quest", "snes/Quest"]);

    // Space Race is on another system: no suggestion within SNES.
    assert!(
        matches!(&err.0[1].problem, Problem::NotFound { suggestions, system: None } if suggestions.is_empty())
    );

    let Problem::NotFound {
        suggestions,
        system,
    } = &err.0[2].problem
    else {
        panic!("{:?}", err.0[2]);
    };
    assert_eq!(*system, Some("snes"));
    assert_eq!(suggestions, &["snes/Ball Game"]);

    // Close, or beginning the same way, but never picked by itself.
    let Problem::NotFound { suggestions, .. } = &err.0[3].problem else {
        panic!("{:?}", err.0[3]);
    };
    assert!(
        suggestions.contains(&"snes/Quest".to_string()),
        "{suggestions:?}"
    );
    assert!(err.to_string().contains("4 lines"));
}

#[test]
fn a_system_without_a_dat_is_reported() {
    let err = resolve(&GameList::parse("n64/Quest"), &[snes()]).unwrap_err();
    assert_eq!(err.0[0].problem, Problem::NoDat(System::Nintendo64));
    assert_eq!(
        err.0[0].problem.to_string(),
        "no DAT for Nintendo 64 was given"
    );
}

#[test]
fn retain_keeps_picked_groups_and_every_bios() {
    let dats = [snes()];
    let picked = resolve(&GameList::parse("Ball Game\nQuest"), &dats).unwrap();
    assert_eq!(picked.len(), 2);
    let kept = retain(&dats, &picked);
    let d = &kept[0];
    let names: Vec<&str> = d.games.iter().map(|g| g.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "Quest (USA)",
            "Quest (Europe)",
            "Kuesuto (Japan)",
            "Ball Game (USA)",
            "[BIOS] Add-On (Japan)"
        ]
    );
    // Ids are renumbered consistently.
    assert_eq!(d.games[1].parent, Some(GameId(0)));
    assert_eq!(d.games[2].parent, Some(GameId(0)));
    assert_eq!(d.groups.len(), 3);
    for group in &d.groups {
        for &m in &group.members {
            assert!(m.0 < d.games.len());
        }
        assert!(group.members.contains(&group.parent));
    }
    assert_eq!(d.group_of(GameId(3)).unwrap().name, "Ball Game (USA)");
}
