//! Cue sheets that momrom can write itself.
//!
//! A Redump disc is a `.cue` and one or more `.bin` tracks, and the DAT
//! lists the checksum of the cue sheet too. A cue sheet is a short text that
//! names the track files, so a user who renamed their tracks, or made their
//! own cue sheet, has none that matches. momrom then writes Redump's cue
//! sheet itself, but only one whose checksum matches the DAT: it never
//! writes a cue sheet it cannot verify.
//!
//! Redump writes cue sheets in a fixed layout. What the DAT does not say is
//! the mode of the data track, whether the audio tracks have a pregap, and
//! the line endings, so every combination is tried, and the one that matches
//! the DAT is kept. Discs whose cue sheets hold anything else (`CATALOG`,
//! `FLAGS`, `ISRC`, a data track after the first) never match, and need the
//! user's own copy of Redump's cue sheet.

use sha1::Digest as _;

use super::Rom;

/// The cue sheet for one disc, if one of the layouts momrom knows matches
/// the cue sheet the DAT lists for it. `roms` are the disc's files, in DAT
/// order. Returns the index of the cue sheet in `roms` and its content.
pub(super) fn reconstruct(roms: &[Rom]) -> Option<(usize, Vec<u8>)> {
    let is = |r: &Rom, ext: &str| {
        r.name
            .rsplit_once('.')
            .is_some_and(|(_, e)| e.eq_ignore_ascii_case(ext))
    };
    let mut cues = roms.iter().enumerate().filter(|(_, r)| is(r, "cue"));
    let (cue_index, cue) = cues.next()?;
    if cues.next().is_some() || (cue.sha1.is_none() && cue.crc32.is_none()) {
        return None;
    }
    let tracks: Vec<&str> = roms
        .iter()
        .filter(|r| is(r, "bin"))
        .map(|r| r.name.as_str())
        .collect();
    if tracks.is_empty() || tracks.iter().any(|t| t.contains('"')) {
        return None;
    }
    for mode in ["MODE2/2352", "MODE1/2352"] {
        for pregap in [true, false] {
            for newline in ["\r\n", "\n"] {
                let text = layout(&tracks, mode, pregap, newline);
                if matches(cue, text.as_bytes()) {
                    return Some((cue_index, text.into_bytes()));
                }
            }
        }
    }
    None
}

/// A cue sheet in Redump's layout: the first track is data, the rest are
/// audio, each in its own file. With `pregap`, every audio track starts
/// with a two-second pregap (`INDEX 00`).
fn layout(tracks: &[&str], mode: &str, pregap: bool, newline: &str) -> String {
    let mut out = String::new();
    for (i, file) in tracks.iter().enumerate() {
        let number = i + 1;
        out.push_str(&format!("FILE \"{file}\" BINARY{newline}"));
        if i == 0 {
            out.push_str(&format!("  TRACK {number:02} {mode}{newline}"));
            out.push_str(&format!("    INDEX 01 00:00:00{newline}"));
        } else {
            out.push_str(&format!("  TRACK {number:02} AUDIO{newline}"));
            if pregap {
                out.push_str(&format!("    INDEX 00 00:00:00{newline}"));
                out.push_str(&format!("    INDEX 01 00:02:00{newline}"));
            } else {
                out.push_str(&format!("    INDEX 01 00:00:00{newline}"));
            }
        }
    }
    out
}

/// Whether `data` verifies `rom`, by the same rule as a scanned file: SHA1
/// when the DAT has it, otherwise CRC32 and size.
fn matches(rom: &Rom, data: &[u8]) -> bool {
    if data.len() as u64 != rom.size {
        return false;
    }
    match (rom.sha1, rom.crc32) {
        (Some(sha1), _) => <[u8; 20]>::from(sha1::Sha1::digest(data)) == sha1,
        (None, Some(crc)) => crc32fast::hash(data) == crc,
        (None, None) => false,
    }
}

/// A cue sheet in the layout momrom writes, for tests: the first track in
/// `MODE2/2352`, audio tracks with a pregap, and Windows line endings.
#[cfg(test)]
pub(crate) fn sample(tracks: &[&str]) -> String {
    layout(tracks, "MODE2/2352", true, "\r\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dat::DumpStatus;

    fn rom(name: &str, data: &[u8]) -> Rom {
        Rom {
            name: name.to_string(),
            size: data.len() as u64,
            crc32: Some(crc32fast::hash(data)),
            sha1: Some(sha1::Sha1::digest(data).into()),
            md5: None,
            status: DumpStatus::Good,
            generated: None,
            other_form_of: None,
        }
    }

    #[test]
    fn a_single_track_disc_gets_its_cue_sheet() {
        let cue =
            "FILE \"Game (USA).bin\" BINARY\r\n  TRACK 01 MODE2/2352\r\n    INDEX 01 00:00:00\r\n";
        let roms = [
            rom("Game (USA).cue", cue.as_bytes()),
            rom("Game (USA).bin", b"x"),
        ];
        let (index, content) = reconstruct(&roms).unwrap();
        assert_eq!(index, 0);
        assert_eq!(content, cue.as_bytes());
    }

    #[test]
    fn audio_tracks_without_a_pregap_and_unix_line_endings_are_tried_too() {
        let names = ["G (Track 1).bin", "G (Track 2).bin"];
        let cue = layout(&names, "MODE1/2352", false, "\n");
        let roms = [
            rom("G.cue", cue.as_bytes()),
            rom(names[0], b"a"),
            rom(names[1], b"b"),
        ];
        assert_eq!(reconstruct(&roms).unwrap().1, cue.as_bytes());
    }

    #[test]
    fn a_cue_sheet_with_anything_else_is_never_written() {
        let cue = "CATALOG 0000000000000\r\nFILE \"G.bin\" BINARY\r\n  TRACK 01 MODE2/2352\r\n    INDEX 01 00:00:00\r\n";
        let roms = [rom("G.cue", cue.as_bytes()), rom("G.bin", b"x")];
        assert_eq!(reconstruct(&roms), None);
        // No cue sheet, or no tracks: nothing to write.
        assert_eq!(reconstruct(&[rom("G.iso", b"x")]), None);
        assert_eq!(reconstruct(&[rom("G.cue", b"x")]), None);
    }
}
