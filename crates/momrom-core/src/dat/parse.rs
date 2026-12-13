//! Low-level Logiqx XML reading. Produces a [`RawDat`] without any
//! validation beyond the XML structure itself.

use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};

use super::{DatError, DumpStatus, Rom};

#[derive(Debug, Default)]
pub(super) struct RawDat {
    pub name: String,
    pub version: Option<String>,
    pub homepage: Option<String>,
    pub url: Option<String>,
    /// ClrMamePro DATs say who made them here, not in a homepage.
    pub author: Option<String>,
    pub games: Vec<RawGame>,
}

#[derive(Debug, Default)]
pub(super) struct RawGame {
    pub name: String,
    pub id: Option<String>,
    pub cloneof: Option<String>,
    pub cloneofid: Option<String>,
    pub isbios: bool,
    pub category: Option<String>,
    pub roms: Vec<Rom>,
}

/// Which text element we are currently inside.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    None,
    HeaderName,
    HeaderVersion,
    HeaderHomepage,
    HeaderUrl,
    GameCategory,
}

pub(super) fn parse_xml(xml: &str) -> Result<RawDat, DatError> {
    let mut reader = Reader::from_str(xml);
    // Real-world DATs sometimes contain a bare `&` (e.g. in a header URL or
    // a title). Other tools accept that, so we do too.
    reader.config_mut().allow_dangling_amp = true;
    let mut dat = RawDat::default();
    let mut seen_datafile = false;
    let mut seen_header = false;
    let mut in_header = false;
    let mut game: Option<RawGame> = None;
    let mut field = Field::None;
    let mut text = String::new();

    loop {
        let event = reader
            .read_event()
            .map_err(|e| DatError::Xml(format!("at byte {}: {e}", reader.error_position())))?;
        match event {
            Event::Start(e) => {
                let tag = e.local_name();
                match tag.as_ref() {
                    "datafile" => seen_datafile = true,
                    "header" if seen_datafile && game.is_none() => {
                        seen_header = true;
                        in_header = true;
                    }
                    "game" | "machine" => game = Some(read_game(&e)?),
                    "rom" => push_rom(&mut game, &e)?,
                    "name" if in_header => field = Field::HeaderName,
                    "version" if in_header => field = Field::HeaderVersion,
                    "homepage" if in_header => field = Field::HeaderHomepage,
                    "url" if in_header => field = Field::HeaderUrl,
                    "category" if game.is_some() => field = Field::GameCategory,
                    _ => {}
                }
                text.clear();
            }
            Event::Empty(e) => match e.local_name().as_ref() {
                "rom" => push_rom(&mut game, &e)?,
                "game" | "machine" => dat.games.push(read_game(&e)?),
                _ => {}
            },
            Event::Text(t) => {
                if field != Field::None {
                    text.push_str(&t.xml10_content());
                }
            }
            Event::CData(t) => {
                if field != Field::None {
                    text.push_str(&t);
                }
            }
            Event::GeneralRef(r) => {
                if field != Field::None {
                    let entity = format!("&{};", r.xml10_content());
                    let resolved = quick_xml::escape::unescape(&entity)
                        .map_err(|e| DatError::Xml(e.to_string()))?;
                    text.push_str(&resolved);
                }
            }
            Event::End(e) => {
                let value = text.trim().to_string();
                match field {
                    Field::HeaderName => dat.name = value,
                    Field::HeaderVersion => dat.version = Some(value),
                    Field::HeaderHomepage => dat.homepage = Some(value),
                    Field::HeaderUrl => dat.url = Some(value),
                    Field::GameCategory => {
                        if let Some(g) = game.as_mut() {
                            g.category = Some(value);
                        }
                    }
                    Field::None => {}
                }
                field = Field::None;
                text.clear();
                match e.local_name().as_ref() {
                    "header" => in_header = false,
                    "game" | "machine" => {
                        if let Some(g) = game.take() {
                            dat.games.push(g);
                        }
                    }
                    _ => {}
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }

    if !seen_datafile || !seen_header {
        return Err(DatError::NotLogiqx);
    }
    Ok(dat)
}

fn attr(e: &BytesStart<'_>, key: &str) -> Result<Option<String>, DatError> {
    for a in e.attributes() {
        let a = a.map_err(|err| DatError::Xml(err.to_string()))?;
        if a.key.local_name().as_ref() == key {
            let v = match a.normalized_value(XmlVersion::Implicit1_0) {
                Ok(v) => v.into_owned(),
                Err(_) => lenient_unescape(&a.value),
            };
            return Ok(Some(v));
        }
    }
    Ok(None)
}

fn read_game(e: &BytesStart<'_>) -> Result<RawGame, DatError> {
    let name = attr(e, "name")?
        .ok_or_else(|| DatError::Xml("a <game> has no name attribute".to_string()))?;
    Ok(RawGame {
        name,
        id: attr(e, "id")?,
        cloneof: attr(e, "cloneof")?.filter(|s| !s.is_empty()),
        cloneofid: attr(e, "cloneofid")?.filter(|s| !s.is_empty()),
        isbios: attr(e, "isbios")?.is_some_and(|v| v.eq_ignore_ascii_case("yes")),
        category: None,
        roms: Vec::new(),
    })
}

fn push_rom(game: &mut Option<RawGame>, e: &BytesStart<'_>) -> Result<(), DatError> {
    let Some(game) = game.as_mut() else {
        return Ok(());
    };
    let invalid = |reason: String| DatError::InvalidRom {
        game: game.name.clone(),
        reason,
    };

    let name = attr(e, "name")?.ok_or_else(|| invalid("missing name".into()))?;
    let status = match attr(e, "status")?.as_deref() {
        None | Some("") | Some("good") => DumpStatus::Good,
        Some("verified") => DumpStatus::Verified,
        Some("baddump") => DumpStatus::BadDump,
        Some("nodump") => DumpStatus::NoDump,
        Some(other) => return Err(invalid(format!("unknown status `{other}`"))),
    };
    let size = match attr(e, "size")? {
        Some(s) => s
            .parse::<u64>()
            .map_err(|_| invalid(format!("size `{s}` is not a number")))?,
        None if status == DumpStatus::NoDump => 0,
        None => return Err(invalid(format!("`{name}` has no size"))),
    };
    let crc32 = match attr(e, "crc")? {
        Some(s) => Some(
            u32::from_str_radix(&s, 16).map_err(|_| invalid(format!("crc `{s}` is not hex")))?,
        ),
        None => None,
    };
    let sha1 = match attr(e, "sha1")? {
        Some(s) => Some(parse_sha1(&s).ok_or_else(|| invalid(format!("sha1 `{s}` is invalid")))?),
        None => None,
    };

    let md5 = attr(e, "md5")?.and_then(|s| parse_hex(&s));
    let rom = Rom {
        name,
        size,
        crc32,
        sha1,
        md5,
        status,
        generated: None,
        other_form_of: None,
    };
    game.roms.push(rom);
    Ok(())
}

pub(super) fn parse_sha1(s: &str) -> Option<[u8; 20]> {
    parse_hex(s)
}

/// `N` bytes written as `2 * N` hex digits.
pub(super) fn parse_hex<const N: usize>(s: &str) -> Option<[u8; N]> {
    if s.len() != 2 * N || !s.is_ascii() {
        return None;
    }
    let mut out = [0u8; N];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

/// Resolve the entity references that are valid and keep any bare `&` as is.
/// Used for attribute values that strict XML rejects, e.g. `name="Tom & Jerry"`.
fn lenient_unescape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        let resolved = rest.find(';').filter(|&semi| semi <= 12).and_then(|semi| {
            quick_xml::escape::unescape(&rest[..=semi])
                .ok()
                .map(|s| (s.into_owned(), semi + 1))
        });
        match resolved {
            Some((text, len)) => {
                out.push_str(&text);
                rest = &rest[len..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lenient_unescape_keeps_bare_ampersands() {
        assert_eq!(lenient_unescape("Tom & Jerry"), "Tom & Jerry");
        assert_eq!(lenient_unescape("A &amp; B & C"), "A & B & C");
        assert_eq!(lenient_unescape("&#65;&"), "A&");
        assert_eq!(lenient_unescape("&nonsense;"), "&nonsense;");
    }
}
