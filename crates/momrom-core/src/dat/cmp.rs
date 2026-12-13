//! Reading DATs in ClrMamePro's text format, which Redump uses for its BIOS
//! DATs:
//!
//! ```text
//! clrmamepro (
//!     name "Sony - PlayStation - BIOS Images"
//!     author "redump.org"
//! )
//! game (
//!     name "boot-1"
//!     rom ( name boot-1.bin size 524288 crc 0123abcd sha1 ... )
//! )
//! ```
//!
//! Tokens are separated by whitespace; `(` and `)` stand alone, and a value
//! with spaces is in double quotes. Produces the same [`RawDat`] as the XML
//! reader.

use super::parse::{RawDat, RawGame, parse_hex, parse_sha1};
use super::{DatError, DumpStatus, Rom};

/// Whether `text` looks like a ClrMamePro DAT: its first word is
/// `clrmamepro`.
pub(super) fn is_cmp(text: &str) -> bool {
    text.trim_start_matches('\u{feff}')
        .split_whitespace()
        .next()
        .is_some_and(|w| w.eq_ignore_ascii_case("clrmamepro"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Open,
    Close,
    Word(String),
}

fn tokens(text: &str) -> Result<Vec<Token>, DatError> {
    let mut out = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
        } else if c == '"' {
            chars.next();
            let mut word = String::new();
            loop {
                match chars.next() {
                    Some('"') => break,
                    Some('\\') if chars.peek() == Some(&'"') => {
                        word.push('"');
                        chars.next();
                    }
                    Some(c) => word.push(c),
                    None => return Err(DatError::NotLogiqx),
                }
            }
            out.push(Token::Word(word));
        } else {
            let mut word = String::new();
            while let Some(&c) = chars.peek() {
                if c.is_whitespace() {
                    break;
                }
                word.push(c);
                chars.next();
            }
            out.push(match word.as_str() {
                "(" => Token::Open,
                ")" => Token::Close,
                _ => Token::Word(word),
            });
        }
    }
    Ok(out)
}

/// A parsed `( key value key ( ... ) )` block: its entries in order.
#[derive(Debug, Default)]
struct Block {
    entries: Vec<(String, Value)>,
}

#[derive(Debug)]
enum Value {
    Text(String),
    Block(Block),
}

impl Block {
    fn text(&self, key: &str) -> Option<&str> {
        self.entries.iter().find_map(|(k, v)| match v {
            Value::Text(t) if k.eq_ignore_ascii_case(key) => Some(t.as_str()),
            _ => None,
        })
    }

    fn blocks<'a>(&'a self, key: &'a str) -> impl Iterator<Item = &'a Block> + 'a {
        self.entries.iter().filter_map(move |(k, v)| match v {
            Value::Block(b) if k.eq_ignore_ascii_case(key) => Some(b),
            _ => None,
        })
    }
}

/// Read a block's contents up to its `)`. `pos` is just after the `(`.
fn block(tokens: &[Token], pos: &mut usize, depth: usize) -> Result<Block, DatError> {
    if depth > 8 {
        return Err(DatError::NotLogiqx);
    }
    let mut out = Block::default();
    loop {
        let key = match tokens.get(*pos) {
            Some(Token::Close) => {
                *pos += 1;
                return Ok(out);
            }
            Some(Token::Word(w)) => w.clone(),
            Some(Token::Open) | None => return Err(DatError::NotLogiqx),
        };
        *pos += 1;
        let value = match tokens.get(*pos) {
            Some(Token::Open) => {
                *pos += 1;
                Value::Block(block(tokens, pos, depth + 1)?)
            }
            Some(Token::Word(w)) => {
                *pos += 1;
                Value::Text(w.clone())
            }
            // A key with no value, e.g. a bare flag.
            Some(Token::Close) | None => Value::Text(String::new()),
        };
        out.entries.push((key, value));
    }
}

pub(super) fn parse_cmp(text: &str) -> Result<RawDat, DatError> {
    let tokens = tokens(text.trim_start_matches('\u{feff}'))?;
    // The top level: `name ( ... )` blocks.
    let mut pos = 0;
    let mut top = Block::default();
    while pos < tokens.len() {
        let Some(Token::Word(key)) = tokens.get(pos) else {
            return Err(DatError::NotLogiqx);
        };
        if tokens.get(pos + 1) != Some(&Token::Open) {
            return Err(DatError::NotLogiqx);
        }
        pos += 2;
        let b = block(&tokens, &mut pos, 0)?;
        top.entries.push((key.clone(), Value::Block(b)));
    }

    let header = top.blocks("clrmamepro").next().ok_or(DatError::NotLogiqx)?;
    let mut dat = RawDat {
        name: header.text("name").unwrap_or_default().to_string(),
        version: header.text("version").map(str::to_string),
        homepage: header.text("homepage").map(str::to_string),
        url: header.text("url").map(str::to_string),
        author: header.text("author").map(str::to_string),
        games: Vec::new(),
    };
    for (key, value) in &top.entries {
        let Value::Block(g) = value else { continue };
        if !(key.eq_ignore_ascii_case("game") || key.eq_ignore_ascii_case("machine")) {
            continue;
        }
        let name = g
            .text("name")
            .ok_or_else(|| DatError::Xml("a game has no name".to_string()))?;
        let mut game = RawGame {
            name: name.to_string(),
            cloneof: g
                .text("cloneof")
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            category: g.text("category").map(str::to_string),
            ..RawGame::default()
        };
        for r in g.blocks("rom") {
            game.roms.push(rom(&game.name, r)?);
        }
        dat.games.push(game);
    }
    Ok(dat)
}

fn rom(game: &str, r: &Block) -> Result<Rom, DatError> {
    let invalid = |reason: String| DatError::InvalidRom {
        game: game.to_string(),
        reason,
    };
    let name = r
        .text("name")
        .ok_or_else(|| invalid("missing name".into()))?;
    let status = match r.text("status").or_else(|| r.text("flags")) {
        None | Some("") | Some("good") => DumpStatus::Good,
        Some("verified") => DumpStatus::Verified,
        Some("baddump") => DumpStatus::BadDump,
        Some("nodump") => DumpStatus::NoDump,
        Some(other) => return Err(invalid(format!("unknown status `{other}`"))),
    };
    let size = match r.text("size") {
        Some(s) => s
            .parse::<u64>()
            .map_err(|_| invalid(format!("size `{s}` is not a number")))?,
        None if status == DumpStatus::NoDump => 0,
        None => return Err(invalid(format!("`{name}` has no size"))),
    };
    let crc32 = match r.text("crc") {
        Some(s) => {
            Some(u32::from_str_radix(s, 16).map_err(|_| invalid(format!("crc `{s}` is not hex")))?)
        }
        None => None,
    };
    let sha1 = match r.text("sha1") {
        Some(s) => Some(parse_sha1(s).ok_or_else(|| invalid(format!("sha1 `{s}` is invalid")))?),
        None => None,
    };
    Ok(Rom {
        name: name.to_string(),
        size,
        crc32,
        sha1,
        md5: r.text("md5").and_then(parse_hex),
        status,
        generated: None,
        other_form_of: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_header_games_and_roms() {
        let text = "clrmamepro (\n\tname \"Sony - PlayStation - BIOS Images\"\n\tdescription \"x (1)\"\n\tauthor \"Someone & redump.org\"\n)\n\ngame (\n\tname \"boot-1\"\n\tdescription \"Boot (Version 1.0)\"\n\trom ( name boot-1(v).bin size 4 crc ed82cd11 md5 0 sha1 81fe8bfe87576c3ecb22426f8e57847382917acf )\n)\n";
        assert!(is_cmp(text));
        let dat = parse_cmp(text).unwrap();
        assert_eq!(dat.name, "Sony - PlayStation - BIOS Images");
        assert_eq!(dat.author.as_deref(), Some("Someone & redump.org"));
        assert_eq!(dat.games.len(), 1);
        assert_eq!(dat.games[0].name, "boot-1");
        let rom = &dat.games[0].roms[0];
        assert_eq!(rom.name, "boot-1(v).bin");
        assert_eq!(rom.size, 4);
        assert_eq!(rom.crc32, Some(0xed82cd11));
        assert!(rom.sha1.is_some());
    }

    #[test]
    fn broken_files_are_not_dats() {
        assert!(!is_cmp("<?xml version=\"1.0\"?>"));
        assert!(parse_cmp("clrmamepro ( name \"x\"").is_err());
        assert!(parse_cmp("clrmamepro ( name \"x ) game").is_err());
        assert!(parse_cmp("game ( name x )").is_err());
    }
}
