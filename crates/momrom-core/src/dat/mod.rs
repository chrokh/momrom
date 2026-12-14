//! Parsing and validation of No-Intro Parent/Clone XML DATs and Redump DATs.
//!
//! Cartridge systems need a No-Intro P/C XML DAT. A DAT without
//! parent/clone information is rejected with a message telling the user
//! exactly which file to download. Disc-based systems need a Redump DAT.
//! DATs are never bundled or downloaded by momrom.
//!
//! Grouping comes from the DAT alone: a [`Group`] is a parent and its
//! clones. Redump DATs have no parent/clone information, so their groups
//! are inferred from the names (see [`group_key`]).
//!
//! In a Redump DAT, each disc of a game is its own `<game>`, e.g. `Quest
//! (USA) (Disc 1)`. momrom joins them into one [`Game`] (`Quest (USA)`),
//! with one [`Disc`] each, since a version of a game is all its discs.

mod cmp;
pub(crate) mod cue;
mod download;
mod pack;
mod parse;
mod system;
mod tags;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub use download::{
    DatFolderError, DatsNeeded, NO_INTRO_DAILY_URL, Needed, check_dir, default_dir, needed,
};
pub use system::{DatGroup, Info, Media, NEWEST_RELEASE_YEAR, System};
pub use tags::{ExcludableType, NameTags, Revision, UnknownType};

/// Where users download No-Intro DATs. momrom only ever *tells* the user
/// about this page; it never fetches anything from it.
pub const NO_INTRO_DOWNLOAD_URL: &str = "https://datomatic.no-intro.org/index.php?page=download";

/// Where users download Redump DATs, for disc-based systems. As with
/// No-Intro, momrom only ever *tells* the user about this page.
pub const REDUMP_DOWNLOAD_URL: &str = "http://redump.org/downloads/";

/// A parsed and validated No-Intro Parent/Clone DAT.
#[derive(Debug, Clone)]
pub struct Dat {
    pub system: System,
    /// The `<name>` from the DAT header, as written.
    pub header_name: String,
    /// The `<version>` from the DAT header, if any.
    pub version: Option<String>,
    /// The file the DAT was read from, if it was read from a file.
    pub source: Option<PathBuf>,
    /// Other DAT files read along with this one: the system's BIOS DAT, or
    /// the Nintendo DS DAT of the other form.
    pub also_read: Vec<PathBuf>,
    pub games: Vec<Game>,
    /// Parent/clone groups. Every game is in exactly one group.
    pub groups: Vec<Group>,
    /// Problems that did not stop parsing.
    pub warnings: Vec<DatWarning>,
    /// A DAT of BIOS files only, such as Redump's `Sony - PlayStation -
    /// BIOS Images`. It goes with the system's main DAT (see [`load`]).
    pub bios_only: bool,
    /// Whether the system's BIOS DAT was read along with this one (see
    /// [`System::has_bios_dat`]), or this is that DAT.
    pub with_bios_dat: bool,
    /// Which form of the files the DAT's checksums describe.
    pub form: DatForm,
}

/// Which form of the files a DAT's checksums describe. No-Intro publishes
/// some systems as more than one DAT, one per form (issue #21). momrom
/// recognizes files in every form, so it takes any of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DatForm {
    /// The plain ROM: headerless NES, big-endian Nintendo 64, decrypted
    /// Nintendo DS, and every other DAT.
    #[default]
    Plain,
    /// NES with the iNES header included (`(Headered)`). Only files that
    /// have a header can match it.
    Headered,
    /// Nintendo 64 in byte-swapped (`.v64`) order (`(ByteSwapped)`).
    ByteSwapped,
    /// Nintendo DS as it is stored on the cartridge, with its secure area
    /// encrypted (`(Encrypted)`). Only encrypted files can match it: momrom
    /// never decrypts or encrypts anything, so a file is recognized only in
    /// the form it is in.
    Encrypted,
    /// Nintendo DS from both DATs, read together, so a file in either form
    /// is recognized. The encrypted ROMs are added to the decrypted DAT's
    /// games (see [`Rom::other_form_of`]).
    DecryptedAndEncrypted,
}

/// Index of a game in [`Dat::games`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GameId(pub usize);

/// One `<game>` entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Game {
    pub name: String,
    /// The No-Intro `id` attribute, if present.
    pub id: Option<String>,
    /// The game's parent, or `None` if the game is a parent itself.
    pub parent: Option<GameId>,
    /// `isbios="yes"`, or a name starting with `[BIOS]`.
    pub is_bios: bool,
    /// The `<category>` element, if present (e.g. `Games`, `Demos`).
    pub category: Option<String>,
    pub tags: NameTags,
    pub roms: Vec<Rom>,
    /// The discs of a game on a disc-based system, in disc order: at least
    /// one. Empty for cartridge systems.
    pub discs: Vec<Disc>,
}

/// One disc of a game on a disc-based system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Disc {
    /// The disc's own name in the DAT, e.g. `Quest (USA) (Disc
    /// 1)`, or the game's name for a game on one disc.
    pub name: String,
    /// Its files: indexes into [`Game::roms`], in DAT order.
    pub roms: std::ops::Range<usize>,
}

impl Game {
    /// Whether any ROM in the game, or the game name, is marked as a bad dump.
    pub fn is_bad_dump(&self) -> bool {
        self.tags.bad_dump || self.roms.iter().any(|r| r.status == DumpStatus::BadDump)
    }
}

/// One `<rom>` entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rom {
    pub name: String,
    pub size: u64,
    pub crc32: Option<u32>,
    pub sha1: Option<[u8; 20]>,
    /// The MD5 the DAT gives, if any. momrom never recognizes a file by it
    /// (SHA1 or CRC32 decide); it is only kept for developer checks, such
    /// as comparing BIOS names with a front end's list (`check_dats`).
    pub md5: Option<[u8; 16]>,
    pub status: DumpStatus,
    /// Content momrom can write itself when the user has no file for this
    /// ROM: a cue sheet that was checked against the DAT (see the `cue`
    /// module). `None` for every other ROM.
    pub generated: Option<Vec<u8>>,
    /// The same ROM in another form, from a DAT of that form read along
    /// with this one ([`DatForm::DecryptedAndEncrypted`]): the index in
    /// [`Game::roms`] of the ROM it stands for. Only one form of a ROM is
    /// copied.
    pub other_form_of: Option<usize>,
}

/// The `status` attribute of a `<rom>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum DumpStatus {
    /// No status given.
    #[default]
    Good,
    /// `status="verified"`.
    Verified,
    /// `status="baddump"`.
    BadDump,
    /// `status="nodump"`: no dump exists, so there is nothing to match.
    NoDump,
}

/// A parent and its clones: the unit 1G1R picks one version from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    /// What names the group: the parent's name in a parent/clone DAT, or
    /// the title the versions share in a Redump DAT (see [`group_key`]).
    pub name: String,
    pub parent: GameId,
    /// All games in the group, parent first, then clones in DAT order.
    pub members: Vec<GameId>,
}

/// A problem in a DAT that does not stop parsing.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DatWarning {
    /// Clones whose parent is not in the DAT. They are grouped together
    /// (the first one acts as the parent), since they share a parent.
    #[error("parent `{reference}` is missing from the DAT; grouping its {} clone(s) without it: {}", games.len(), games.join(", "))]
    MissingParent {
        reference: String,
        games: Vec<String>,
    },
    #[error("`{game}` is part of a parent/clone cycle; treating it as its own parent")]
    ParentCycle { game: String },
}

/// Every supported system's short name, for messages: `NES, SNES, ... and PlayStation`.
fn supported_systems() -> String {
    let names: Vec<&str> = System::ALL.iter().map(|s| s.short_name()).collect();
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => names.join(""),
    }
}

/// Why a DAT could not be used.
#[derive(Debug, thiserror::Error)]
pub enum DatError {
    #[error("could not read {}: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("{}: {source}", path.display())]
    InFile {
        path: PathBuf,
        #[source]
        source: Box<DatError>,
    },
    #[error("not a valid XML DAT: {0}")]
    Xml(String),
    #[error(
        "not a Logiqx XML DAT (no <datafile> with a <header>). Download the \"P/C XML\" DAT from No-Intro: {NO_INTRO_DOWNLOAD_URL}"
    )]
    NotLogiqx,
    #[error(
        "not a No-Intro or Redump DAT. momrom supports No-Intro \"P/C XML\" DATs for cartridge systems ({NO_INTRO_DOWNLOAD_URL}) and Redump DATs for disc-based systems ({REDUMP_DOWNLOAD_URL})"
    )]
    NotNoIntro,
    #[error(
        "this {system} DAT is not from Redump. Disc-based systems need the Redump DAT: {REDUMP_DOWNLOAD_URL}"
    )]
    NotRedump { system: System },
    #[error(
        "this {system} DAT is not from No-Intro. Download the \"P/C XML\" DAT from No-Intro: {NO_INTRO_DOWNLOAD_URL}"
    )]
    NotFromNoIntro { system: System },
    #[error(
        "`{name}` is not supported yet. Supported systems: {}",
        supported_systems()
    )]
    UnsupportedSystem { name: String },
    #[error(
        "this {system} DAT has no parent/clone information. Download the \"P/C XML\" variant from No-Intro instead: {NO_INTRO_DOWNLOAD_URL}"
    )]
    NotParentClone { system: System },
    #[error("the DAT contains no games")]
    Empty,
    #[error("invalid <rom> in `{game}`: {reason}")]
    InvalidRom { game: String, reason: String },
    #[error("found more than one DAT for {system}: {} and {}. Keep only one of them", first.display(), second.display())]
    DuplicateSystem {
        system: System,
        first: PathBuf,
        second: PathBuf,
    },
    #[error("could not read {} as a zip file: {message}", path.display())]
    Zip { path: PathBuf, message: String },
    #[error("no usable DAT files found in {}. Download the \"P/C XML\" DATs you need from No-Intro: {NO_INTRO_DOWNLOAD_URL}", dir.display())]
    NoDatsFound { dir: PathBuf },
}

impl Dat {
    /// Add the games of `bios`, a DAT of BIOS files for the same system, to
    /// this one. Whichever of the two is the main DAT names the result.
    fn add_bios(&mut self, mut other: Dat) {
        if self.bios_only {
            std::mem::swap(self, &mut other);
        }
        self.also_read.extend(other.source.take());
        self.also_read.append(&mut other.also_read);
        let offset = self.games.len();
        let shift = |id: GameId| GameId(id.0 + offset);
        for mut game in other.games {
            game.parent = game.parent.map(shift);
            self.games.push(game);
        }
        for mut group in other.groups {
            group.parent = shift(group.parent);
            group.members = group.members.into_iter().map(shift).collect();
            self.groups.push(group);
        }
        self.warnings.extend(other.warnings);
        self.with_bios_dat = true;
    }

    /// Add the ROMs of the same system's DAT in the other form (Nintendo
    /// DS, decrypted and encrypted) to this one. Games are matched by name.
    /// A ROM whose checksums are already in the game (a ROM without a
    /// secure area is the same in both forms) is not added again. A game
    /// that is only in the other DAT is added, in the group of its parent
    /// if this DAT has it.
    fn add_form(&mut self, mut other: Dat) {
        if self.form == DatForm::Encrypted {
            std::mem::swap(self, &mut other);
        }
        self.also_read.extend(other.source.take());
        self.also_read.append(&mut other.also_read);
        let mut by_name: BTreeMap<String, GameId> = self
            .games
            .iter()
            .enumerate()
            .map(|(i, g)| (g.name.clone(), GameId(i)))
            .collect();
        let names: Vec<String> = other.games.iter().map(|g| g.name.clone()).collect();
        for game in other.games {
            if let Some(&id) = by_name.get(&game.name) {
                let mine = &mut self.games[id.0];
                for rom in game.roms {
                    let same =
                        |r: &Rom| r.size == rom.size && r.sha1 == rom.sha1 && r.crc32 == rom.crc32;
                    if mine.roms.iter().any(same) {
                        continue;
                    }
                    let of = mine.roms.iter().position(|r| r.name == rom.name);
                    mine.roms.push(Rom {
                        other_form_of: of,
                        ..rom
                    });
                }
                continue;
            }
            let id = GameId(self.games.len());
            let group = game
                .parent
                .and_then(|p| by_name.get(&names[p.0]))
                .and_then(|p| self.groups.iter().position(|g| g.members.contains(p)));
            by_name.insert(game.name.clone(), id);
            let parent = match group {
                Some(g) => {
                    self.groups[g].members.push(id);
                    Some(self.groups[g].parent)
                }
                None => {
                    self.groups.push(Group {
                        name: game.name.clone(),
                        parent: id,
                        members: vec![id],
                    });
                    None
                }
            };
            self.games.push(Game { parent, ..game });
        }
        self.warnings.extend(other.warnings);
        self.form = DatForm::DecryptedAndEncrypted;
    }

    /// Parse and validate a DAT from XML text.
    pub fn parse_str(xml: &str) -> Result<Dat, DatError> {
        if !cmp::is_cmp(xml) {
            return build(parse::parse_xml(xml)?);
        }
        // The text format is only accepted for Redump's BIOS DATs, which
        // come in no other format. Game DATs must be XML.
        let raw = cmp::parse_cmp(xml)?;
        if !is_bios_images(&raw.name) {
            return Err(DatError::NotLogiqx);
        }
        let dat = build(raw)?;
        if !dat.bios_only {
            return Err(DatError::NotLogiqx);
        }
        Ok(dat)
    }

    /// Parse and validate a DAT file.
    pub fn from_path(path: &Path) -> Result<Dat, DatError> {
        let text = fs::read_to_string(path).map_err(|source| DatError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        let mut dat = Dat::parse_str(&text).map_err(|e| DatError::InFile {
            path: path.to_path_buf(),
            source: Box::new(e),
        })?;
        dat.source = Some(path.to_path_buf());
        Ok(dat)
    }

    /// The group that contains `game`.
    pub fn group_of(&self, game: GameId) -> Option<&Group> {
        self.groups.iter().find(|g| g.members.contains(&game))
    }

    pub fn game(&self, id: GameId) -> &Game {
        &self.games[id.0]
    }
}

/// Every region name used in the given DATs, e.g. `Europe`, `Japan`, `USA`.
pub fn regions_in(dats: &[Dat]) -> std::collections::BTreeSet<String> {
    dats.iter()
        .flat_map(|d| &d.games)
        .flat_map(|g| &g.tags.regions)
        // A name with no region tag lends its first tag as the region
        // (`Game (v, w)`): such words are not regions to offer.
        .filter(|r| tags::is_region(r))
        .cloned()
        .collect()
}

/// Error when a `--regions` entry is not used in any loaded DAT.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown region `{given}`. Regions in your DATs: {}", known.join(", "))]
pub struct UnknownRegion {
    pub given: String,
    pub known: Vec<String>,
}

/// Check user-given regions against the regions in the DATs, ignoring case,
/// and return them spelled as the DATs spell them (`usa` -> `USA`).
pub fn resolve_regions(given: &[String], dats: &[Dat]) -> Result<Vec<String>, UnknownRegion> {
    let known = regions_in(dats);
    given
        .iter()
        .map(|g| {
            known
                .iter()
                .find(|k| k.eq_ignore_ascii_case(g.trim()))
                .cloned()
                .ok_or_else(|| UnknownRegion {
                    given: g.clone(),
                    known: known.iter().cloned().collect(),
                })
        })
        .collect()
}

/// The result of [`load`].
#[derive(Debug)]
pub struct Loaded {
    /// Valid DATs, sorted by system.
    pub dats: Vec<Dat>,
    /// Files in a folder that were skipped because they are not for momrom:
    /// not valid XML, not a Logiqx XML DAT, not from No-Intro, or for a
    /// system that is not supported yet. DATs in a zip file are skipped for
    /// any problem, so one bad DAT in a pack does not stop the others.
    pub skipped: Vec<Skipped>,
    /// DATs in zip files that were not used: No-Intro's daily pack holds
    /// every No-Intro DAT, most of them for systems momrom does not
    /// support, other sets (`(Multiboot)`) and other forms of a system.
    pub unused_in_zips: usize,
}

/// A DAT file in a folder that was skipped, and why.
#[derive(Debug)]
pub struct Skipped {
    pub path: PathBuf,
    pub reason: DatError,
}

impl Skipped {
    /// A short reason for listings, e.g. `not a No-Intro DAT`.
    /// The full explanation is in [`Skipped::reason`].
    pub fn short_reason(&self) -> String {
        match &self.reason {
            DatError::UnsupportedSystem { name } => format!("system not supported yet: {name}"),
            DatError::NotNoIntro => "not a No-Intro or Redump DAT".to_string(),
            DatError::NotLogiqx => "not an XML DAT".to_string(),
            DatError::Xml(_) => "could not be read as XML".to_string(),
            DatError::Zip { .. } => "could not be read as a zip file".to_string(),
            DatError::NotParentClone { .. } => "no parent/clone information".to_string(),
            other => other.to_string(),
        }
    }
}

/// Load one DAT file, or every `.dat`/`.xml` file in a folder (not
/// recursive). DATs inside `.zip` files are read too, as downloaded from
/// Dat-o-Matic or Redump (see [`pack`]).
///
/// A single file must be a valid DAT for a supported system. In a folder,
/// files that are not for momrom (see [`Loaded::skipped`]) are skipped, but a
/// DAT for a supported system must be valid, for example a P/C DAT and not a
/// standard one. At most one DAT per system is allowed, except that from a
/// zip that holds several forms of one system, such as No-Intro's daily
/// pack, momrom takes the plain one (headerless NES, big-endian Nintendo 64)
/// by itself.
pub fn load(path: &Path) -> Result<Loaded, DatError> {
    let meta = fs::metadata(path).map_err(|source| DatError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let is_zip = |p: &Path| has_extension(p, &["zip"]);
    if meta.is_file() && !is_zip(path) {
        return Ok(Loaded {
            dats: vec![Dat::from_path(path)?],
            skipped: Vec::new(),
            unused_in_zips: 0,
        });
    }

    let mut files = Vec::new();
    if meta.is_file() {
        files.push(path.to_path_buf());
    } else {
        let entries = fs::read_dir(path).map_err(|source| DatError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        for entry in entries {
            let entry = entry.map_err(|source| DatError::Io {
                path: path.to_path_buf(),
                source,
            })?;
            let p = entry.path();
            if has_extension(&p, &["dat", "xml", "zip"]) && p.is_file() {
                files.push(p);
            }
        }
        files.sort();
    }
    if files.is_empty() {
        return Err(DatError::NoDatsFound {
            dir: path.to_path_buf(),
        });
    }

    let mut by_system: BTreeMap<System, Dat> = BTreeMap::new();
    let mut skipped = Vec::new();
    let mut unused_in_zips = 0;
    for file in files {
        let found = if is_zip(&file) {
            match pack::read_zip(&file) {
                Ok(zip) => {
                    unused_in_zips += zip.unused;
                    let mut dats = Vec::new();
                    for (shown, dat) in zip.dats {
                        match dat {
                            Ok(dat) => dats.push(dat),
                            // A pack holds many DATs the user did not pick
                            // one by one, so one that fails (even for a
                            // supported system) is listed and the rest are
                            // still read.
                            Err(e) => skipped.push(Skipped {
                                path: shown,
                                reason: e,
                            }),
                        }
                    }
                    let (dats, other_forms) = one_form_each(dats)?;
                    unused_in_zips += other_forms;
                    dats
                }
                Err(e) if is_not_for_momrom(&e) => {
                    skipped.push(Skipped {
                        path: file,
                        reason: e,
                    });
                    continue;
                }
                Err(e) => return Err(e),
            }
        } else {
            match Dat::from_path(&file) {
                Ok(dat) => vec![dat],
                Err(DatError::InFile { source, .. }) if is_not_for_momrom(&source) => {
                    skipped.push(Skipped {
                        path: file,
                        reason: *source,
                    });
                    continue;
                }
                Err(e) => return Err(e),
            }
        };
        for dat in found {
            add(&mut by_system, dat)?;
        }
    }
    if by_system.is_empty() {
        return Err(DatError::NoDatsFound {
            dir: path.to_path_buf(),
        });
    }
    Ok(Loaded {
        dats: by_system.into_values().collect(),
        skipped,
        unused_in_zips,
    })
}

/// Add a DAT to the ones loaded: at most one per system, except that a
/// BIOS DAT goes with the system's main DAT, in either order.
fn add(by_system: &mut BTreeMap<System, Dat>, dat: Dat) -> Result<(), DatError> {
    if let Some(existing) = by_system.get_mut(&dat.system) {
        if existing.bios_only != dat.bios_only {
            existing.add_bios(dat);
            return Ok(());
        }
        // Both Nintendo DS DATs, in either order.
        if existing.system == System::NintendoDs
            && !existing.bios_only
            && matches!(
                (existing.form, dat.form),
                (DatForm::Plain, DatForm::Encrypted) | (DatForm::Encrypted, DatForm::Plain)
            )
        {
            existing.add_form(dat);
            return Ok(());
        }
        return Err(DatError::DuplicateSystem {
            system: dat.system,
            first: existing.source.clone().unwrap_or_default(),
            second: dat.source.clone().unwrap_or_default(),
        });
    }
    by_system.insert(dat.system, dat);
    Ok(())
}

/// The DATs of one zip, with one form per system: where a zip holds more
/// than one form of a system (No-Intro's daily pack has NES headered and
/// headerless, Nintendo 64 big-endian and byte-swapped), the plain form is
/// taken. Returns the DATs and how many were left out.
fn one_form_each(dats: Vec<Dat>) -> Result<(Vec<Dat>, usize), DatError> {
    let mut kept: Vec<Dat> = Vec::new();
    let mut left_out = 0;
    for dat in dats {
        let same = kept
            .iter()
            .position(|k| k.system == dat.system && k.bios_only == dat.bios_only);
        match same {
            None => kept.push(dat),
            // Both Nintendo DS DATs are used together.
            Some(i)
                if dat.system == System::NintendoDs
                    && matches!(
                        (kept[i].form, dat.form),
                        (DatForm::Plain, DatForm::Encrypted) | (DatForm::Encrypted, DatForm::Plain)
                    ) =>
            {
                kept[i].add_form(dat);
            }
            Some(i) if kept[i].form != DatForm::Plain && dat.form == DatForm::Plain => {
                kept[i] = dat;
                left_out += 1;
            }
            Some(i) if kept[i].form == DatForm::Plain && dat.form != DatForm::Plain => {
                left_out += 1;
            }
            Some(i) => {
                return Err(DatError::DuplicateSystem {
                    system: dat.system,
                    first: kept[i].source.clone().unwrap_or_default(),
                    second: dat.source.clone().unwrap_or_default(),
                });
            }
        }
    }
    Ok((kept, left_out))
}

fn has_extension(path: &Path, extensions: &[&str]) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| extensions.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// Errors that mean "this file is simply not something momrom uses", as
/// opposed to "this is the right kind of DAT but something is wrong with it".
fn is_not_for_momrom(e: &DatError) -> bool {
    matches!(
        e,
        DatError::Xml(_)
            | DatError::Zip { .. }
            | DatError::NotLogiqx
            | DatError::NotNoIntro
            | DatError::UnsupportedSystem { .. }
    )
}

/// Validate a raw parsed DAT and resolve parent/clone groups.
fn build(raw: parse::RawDat) -> Result<Dat, DatError> {
    let from = |site: &str| {
        [&raw.homepage, &raw.url, &raw.author]
            .into_iter()
            .flatten()
            .any(|s| s.to_ascii_lowercase().contains(site))
    };
    let group = if from("no-intro") {
        DatGroup::NoIntro
    } else if from("redump") {
        DatGroup::Redump
    } else {
        return Err(DatError::NotNoIntro);
    };

    // Redump keeps the BIOS files of a system in a DAT of their own.
    let bios_only = group == DatGroup::Redump && is_bios_images(&raw.name);
    let system_name = if bios_only {
        bios_images_system(&raw.name)
    } else {
        raw.name.as_str()
    };
    let system =
        System::from_header_name(system_name).ok_or_else(|| DatError::UnsupportedSystem {
            name: raw.name.clone(),
        })?;
    match (system.dat_group(), group) {
        (DatGroup::Redump, DatGroup::NoIntro) => return Err(DatError::NotRedump { system }),
        (DatGroup::NoIntro, DatGroup::Redump) => {
            return Err(DatError::NotFromNoIntro { system });
        }
        _ => {}
    }
    if group == DatGroup::Redump {
        let mut dat = build_redump(raw, system)?;
        if bios_only {
            dat.bios_only = true;
            dat.with_bios_dat = true;
            for game in &mut dat.games {
                game.is_bios = true;
            }
        }
        return Ok(dat);
    }

    let form = if raw.name.contains("(Headered)") {
        DatForm::Headered
    } else if raw.name.contains("(ByteSwapped)") {
        DatForm::ByteSwapped
    } else if raw.name.contains("(Encrypted)") {
        DatForm::Encrypted
    } else {
        DatForm::Plain
    };
    if raw.games.is_empty() {
        return Err(DatError::Empty);
    }
    // A small system can have no clones at all (every game is its own
    // parent), so a DAT whose name says it is the Parent-Clone set is taken
    // as one even without them.
    if !raw.name.contains("(Parent-Clone)")
        && !raw
            .games
            .iter()
            .any(|g| g.cloneofid.is_some() || g.cloneof.is_some())
    {
        return Err(DatError::NotParentClone { system });
    }

    let by_id: BTreeMap<&str, usize> = raw
        .games
        .iter()
        .enumerate()
        .filter_map(|(i, g)| g.id.as_deref().map(|id| (id, i)))
        .collect();
    let by_name: BTreeMap<&str, usize> = raw
        .games
        .iter()
        .enumerate()
        .map(|(i, g)| (g.name.as_str(), i))
        .collect();

    let mut warnings = Vec::new();

    // Direct parent of each game. Clones whose parent is missing are grouped
    // by the missing reference: the first such clone stands in as parent.
    let mut direct: Vec<Option<usize>> = Vec::with_capacity(raw.games.len());
    let mut missing: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (i, g) in raw.games.iter().enumerate() {
        let reference = g.cloneofid.as_deref().or(g.cloneof.as_deref());
        let parent = match reference {
            None => None,
            Some(r) => {
                let found = if g.cloneofid.is_some() {
                    by_id.get(r)
                } else {
                    by_name.get(r)
                };
                match found {
                    Some(&p) if p != i => Some(p),
                    Some(_) => None,
                    None => {
                        let orphans = missing.entry(r).or_default();
                        let stand_in = orphans.first().copied();
                        orphans.push(i);
                        stand_in
                    }
                }
            }
        };
        direct.push(parent);
    }
    for (reference, orphans) in &missing {
        warnings.push(DatWarning::MissingParent {
            reference: reference.to_string(),
            games: orphans.iter().map(|&i| raw.games[i].name.clone()).collect(),
        });
    }

    // Follow chains to the root parent, guarding against cycles.
    let mut root: Vec<usize> = Vec::with_capacity(raw.games.len());
    for (i, g) in raw.games.iter().enumerate() {
        let mut current = i;
        let mut steps = 0;
        let mut cyclic = false;
        while let Some(p) = direct[current] {
            current = p;
            steps += 1;
            if steps > raw.games.len() {
                cyclic = true;
                break;
            }
        }
        if cyclic {
            warnings.push(DatWarning::ParentCycle {
                game: g.name.clone(),
            });
            root.push(i);
        } else {
            root.push(current);
        }
    }

    let mut games = Vec::with_capacity(raw.games.len());
    for (i, g) in raw.games.into_iter().enumerate() {
        let tags = NameTags::parse(&g.name);
        let is_bios = g.isbios || tags.bios_prefix;
        let parent = (root[i] != i).then_some(GameId(root[i]));
        games.push(Game {
            name: g.name,
            id: g.id,
            parent,
            is_bios,
            category: g.category,
            tags,
            roms: g.roms,
            discs: Vec::new(),
        });
    }

    let names: Vec<String> = games.iter().map(|g: &Game| g.name.clone()).collect();
    let mut group_index: BTreeMap<usize, usize> = BTreeMap::new();
    let mut groups: Vec<Group> = Vec::new();
    for (i, &r) in root.iter().enumerate() {
        let gi = *group_index.entry(r).or_insert_with(|| {
            groups.push(Group {
                name: names[r].clone(),
                parent: GameId(r),
                members: vec![GameId(r)],
            });
            groups.len() - 1
        });
        if i != r {
            groups[gi].members.push(GameId(i));
        }
    }

    Ok(Dat {
        also_read: Vec::new(),
        system,
        header_name: raw.name,
        version: raw.version,
        source: None,
        games,
        groups,
        warnings,
        bios_only: false,
        with_bios_dat: false,
        form,
    })
}

/// Build a [`Dat`] from a Redump DAT: join the discs of each game into one
/// [`Game`], find the cue sheets momrom can write, and infer the groups from
/// the names.
fn build_redump(raw: parse::RawDat, system: System) -> Result<Dat, DatError> {
    if raw.games.is_empty() {
        return Err(DatError::Empty);
    }

    // Join discs: `Game (USA) (Disc 1)` and `(Disc 2)` become `Game (USA)`.
    let mut by_name: BTreeMap<String, usize> = BTreeMap::new();
    // Each game: its name without the disc, the first disc's raw entry, and
    // every disc's name and files.
    type Joined = (String, parse::RawGame, Vec<(String, Vec<Rom>)>);
    let mut joined: Vec<Joined> = Vec::new();
    for g in raw.games {
        let tags = NameTags::parse(&g.name);
        let name = match &tags.disc {
            Some(label) => without_group(&g.name, &format!("(Disc {label})")),
            None => g.name.clone(),
        };
        let disc = (g.name.clone(), g.roms.clone());
        match by_name.get(&name) {
            Some(&i) => {
                joined[i].1.isbios |= g.isbios;
                joined[i].2.push(disc);
            }
            None => {
                by_name.insert(name.clone(), joined.len());
                joined.push((name, g, vec![disc]));
            }
        }
    }

    let mut games = Vec::with_capacity(joined.len());
    for (name, g, mut discs) in joined {
        // Disc order: `Disc 2` before `Disc 10`.
        discs.sort_by_cached_key(|(disc_name, _)| {
            let label = NameTags::parse(disc_name).disc.unwrap_or_default();
            (label.parse::<u32>().ok(), label)
        });
        let mut roms = Vec::new();
        let mut game_discs = Vec::new();
        for (disc_name, mut disc_roms) in discs {
            if let Some((i, content)) = cue::reconstruct(&disc_roms) {
                disc_roms[i].generated = Some(content);
            }
            let start = roms.len();
            roms.extend(disc_roms);
            game_discs.push(Disc {
                name: disc_name,
                roms: start..roms.len(),
            });
        }
        let tags = NameTags::parse(&name);
        let is_bios = g.isbios || tags.bios_prefix;
        games.push(Game {
            name,
            id: g.id,
            parent: None,
            is_bios,
            category: g.category,
            tags,
            roms,
            discs: game_discs,
        });
    }

    // Groups: versions whose names are the same without regions, languages,
    // revisions and the other tags momrom knows.
    let mut groups: Vec<Group> = Vec::new();
    let mut by_key: BTreeMap<String, usize> = BTreeMap::new();
    for (i, game) in games.iter().enumerate() {
        let key = group_key(&game.tags);
        match by_key.get(&key.to_lowercase()) {
            Some(&gi) => groups[gi].members.push(GameId(i)),
            None => {
                by_key.insert(key.to_lowercase(), groups.len());
                groups.push(Group {
                    name: key,
                    parent: GameId(i),
                    members: vec![GameId(i)],
                });
            }
        }
    }
    for group in &groups {
        for &m in &group.members[1..] {
            games[m.0].parent = Some(group.parent);
        }
    }

    Ok(Dat {
        also_read: Vec::new(),
        system,
        header_name: raw.name,
        version: raw.version,
        source: None,
        games,
        groups,
        warnings: Vec::new(),
        bios_only: false,
        with_bios_dat: false,
        form: DatForm::Plain,
    })
}

/// Whether a DAT header names a DAT of BIOS files, like Redump's `Sony -
/// PlayStation - BIOS Images (2024-01-01)`.
fn is_bios_images(header: &str) -> bool {
    bios_images_system(header) != header
}

/// `Sony - PlayStation - BIOS Images (...)` -> `Sony - PlayStation`; any
/// other header as it is.
fn bios_images_system(header: &str) -> &str {
    match header.find(" - BIOS Images") {
        Some(i) => &header[..i],
        None => header,
    }
}

/// The key that groups versions of the same game in a DAT without
/// parent/clone information: the title, plus every tag momrom does not
/// recognize. Regions, languages, revisions, types, re-release markers and
/// the like are left out, so `Game (Europe) (En,Fr)` and `Game (USA) (Rev
/// 1)` are one game. A tag momrom does not know keeps versions apart, so a
/// mistake copies one game too many rather than losing one.
pub fn group_key(tags: &NameTags) -> String {
    let mut key = tags.title.clone();
    for other in &tags.other {
        key.push_str(" (");
        key.push_str(other);
        key.push(')');
    }
    key
}

/// `name` without the group `(...)` given, e.g. `A (USA) (Disc 1)` without
/// `(Disc 1)` is `A (USA)`.
fn without_group(name: &str, group: &str) -> String {
    name.replacen(group, "", 1)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests;
