//! The systems momrom supports, identified from the DAT header.
//!
//! Every system is one row in [`System::info`]: its DAT name, its names for
//! people, the ROM folder Batocera (and Knulli) give it, whether its games
//! come on cartridges or discs, and the year it was first released. Which
//! systems are in the table follows the rule in CLAUDE.md ("Which systems
//! momrom supports"): Batocera has a folder for it, No-Intro (cartridges)
//! or Redump (discs) has a DAT for it, momrom already reads its files, no
//! keys are needed to use them, and it came out in [`NEWEST_RELEASE_YEAR`]
//! or earlier.
//!
//! Cartridge systems use No-Intro DATs. Disc-based systems use Redump DATs,
//! since No-Intro does not dump optical discs.

use std::fmt;

/// The newest year a supported system may have been first released in:
/// the year of the newest systems momrom supports, the DS and PSP. momrom
/// handles no newer systems, since their games are encrypted and protected
/// in ways momrom stays away from (see "Legal" in CLAUDE.md).
pub const NEWEST_RELEASE_YEAR: u16 = 2004;

/// A supported system. Identified from the `<name>` in a DAT header.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum System {
    Nes,
    Snes,
    MegaDrive,
    GameBoy,
    GameBoyColor,
    GameBoyAdvance,
    Nintendo64,
    Nintendo64Dd,
    NintendoDs,
    MasterSystem,
    GameGear,
    PcEngine,
    NeoGeoPocket,
    NeoGeoPocketColor,
    WonderSwan,
    WonderSwanColor,
    Sg1000,
    Sega32x,
    SuperGrafx,
    VirtualBoy,
    PokemonMini,
    Atari2600,
    Atari5200,
    Jaguar,
    ColecoVision,
    Intellivision,
    Vectrex,
    Odyssey2,
    VideopacPlus,
    Supervision,
    ChannelF,
    Astrocade,
    Vc4000,
    AdventureVision,
    CreatiVision,
    Arcadia2001,
    Pv1000,
    SuperCassetteVision,
    GamePocketComputer,
    Pico,
    SuperAcan,
    Loopy,
    Satellaview,
    SufamiTurbo,
    VSmile,
    GameCom,
    Gamate,
    GameMaster,
    MegaDuck,
    Gp32,
    PlayStation,
    PlayStation2,
    Psp,
    MegaCd,
    Saturn,
    PcEngineCd,
    PcFx,
    NeoGeoCd,
    ThreeDo,
    AmigaCd32,
    AmigaCdtv,
    CdI,
    JaguarCd,
    GameCube,
    FmTowns,
}

/// Who makes the DATs momrom accepts for a system.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DatGroup {
    /// No-Intro, for cartridge systems: Parent/Clone XML DATs.
    NoIntro,
    /// Redump, for disc-based systems. Their DATs have no parent/clone
    /// information, so momrom infers the groups from the names.
    Redump,
}

/// What a system's games come on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Media {
    /// Cartridges (and cards, tapes): one file per ROM, from No-Intro.
    Cartridge,
    /// CDs: a disc is a cue sheet and its tracks (or a CHD), so each game
    /// gets a folder of its own, and a playlist when it has several discs.
    Cd,
    /// DVDs (and UMDs, mini DVDs): a disc is mostly one `.iso` (or CHD, or
    /// CSO), so its files go straight in the system folder, with no
    /// playlist.
    Dvd,
}

/// One row of the system table, see [`System::info`].
#[derive(Debug, Clone, Copy)]
pub struct Info {
    /// The system's name as its DAT header writes it, without suffixes.
    pub dat_name: &'static str,
    /// Other names the DAT header may use: No-Intro has renamed some
    /// systems over the years.
    pub other_dat_names: &'static [&'static str],
    /// A short, human-friendly name, e.g. `SNES`.
    pub short_name: &'static str,
    /// Batocera's (and Knulli's) ROM folder name, e.g. `snes`.
    pub folder: &'static str,
    /// What the games come on.
    pub media: Media,
    /// The year the system was first released, anywhere.
    pub released: u16,
    /// Common names for `--games` lists, e.g. `Super Nintendo`.
    pub aliases: &'static [&'static str],
    /// Whether the system's BIOS files are in a DAT of their own, needed
    /// along with the main DAT: Redump's `Sony - PlayStation - BIOS
    /// Images`. momrom asks the user for that DAT too.
    pub bios_dat: bool,
    /// Whether the system's emulator reads every BIOS file in its folder
    /// below `bios/` (PCSX2 reads `bios/ps2/`), whatever the files are
    /// called. `1g1r` then copies the system's BIOS files there under their
    /// DAT names, since no file needs a name of its own (see
    /// `output::bios`).
    pub bios_folder: bool,
    /// Whether the system's emulator reads disc images as CHD. `1g1r`
    /// copies a disc found both as a CHD and uncompressed as the CHD only
    /// where it does (Dolphin, for GameCube, does not).
    pub reads_chd: bool,
    /// Extensions of game files that belong to this system alone, so a
    /// file with one says which DAT the user needs (see `guess`). Shared
    /// ones (`.bin`, `.iso`, `.chd`, `.cue`, `.rom`) never go here: only a
    /// folder named after the system tells for those. No-Intro names the
    /// ROMs of many small systems `.bin`, so they have none.
    pub extensions: &'static [&'static str],
}

impl System {
    /// Every supported system.
    pub const ALL: [System; 65] = [
        System::Nes,
        System::Snes,
        System::MegaDrive,
        System::GameBoy,
        System::GameBoyColor,
        System::GameBoyAdvance,
        System::Nintendo64,
        System::Nintendo64Dd,
        System::NintendoDs,
        System::MasterSystem,
        System::GameGear,
        System::PcEngine,
        System::NeoGeoPocket,
        System::NeoGeoPocketColor,
        System::WonderSwan,
        System::WonderSwanColor,
        System::Sg1000,
        System::Sega32x,
        System::SuperGrafx,
        System::VirtualBoy,
        System::PokemonMini,
        System::Atari2600,
        System::Atari5200,
        System::Jaguar,
        System::ColecoVision,
        System::Intellivision,
        System::Vectrex,
        System::Odyssey2,
        System::VideopacPlus,
        System::Supervision,
        System::ChannelF,
        System::Astrocade,
        System::Vc4000,
        System::AdventureVision,
        System::CreatiVision,
        System::Arcadia2001,
        System::Pv1000,
        System::SuperCassetteVision,
        System::GamePocketComputer,
        System::Pico,
        System::SuperAcan,
        System::Loopy,
        System::Satellaview,
        System::SufamiTurbo,
        System::VSmile,
        System::GameCom,
        System::Gamate,
        System::GameMaster,
        System::MegaDuck,
        System::Gp32,
        System::PlayStation,
        System::PlayStation2,
        System::Psp,
        System::MegaCd,
        System::Saturn,
        System::PcEngineCd,
        System::PcFx,
        System::NeoGeoCd,
        System::ThreeDo,
        System::AmigaCd32,
        System::AmigaCdtv,
        System::CdI,
        System::JaguarCd,
        System::GameCube,
        System::FmTowns,
    ];

    /// The system's row in the table.
    #[rustfmt::skip]
    pub fn info(self) -> Info {
        match self {
            System::Nes => Info { dat_name: "Nintendo - Nintendo Entertainment System", other_dat_names: &[], short_name: "NES", folder: "nes", media: Media::Cartridge, released: 1983, aliases: &["Nintendo Entertainment System", "Famicom", "FC"], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &["nes", "unh"] },
            System::Snes => Info { dat_name: "Nintendo - Super Nintendo Entertainment System", other_dat_names: &[], short_name: "SNES", folder: "snes", media: Media::Cartridge, released: 1990, aliases: &["Super Nintendo", "Super NES", "Super Famicom", "SFC"], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &["sfc", "smc", "swc", "fig"] },
            System::MegaDrive => Info { dat_name: "Sega - Mega Drive - Genesis", other_dat_names: &[], short_name: "Mega Drive", folder: "megadrive", media: Media::Cartridge, released: 1988, aliases: &["Genesis", "Sega Genesis", "Sega Mega Drive", "MD", "Mega Drive - Genesis"], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &["md", "gen", "smd"] },
            System::GameBoy => Info { dat_name: "Nintendo - Game Boy", other_dat_names: &[], short_name: "Game Boy", folder: "gb", media: Media::Cartridge, released: 1989, aliases: &["GB", "Gameboy"], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &["gb"] },
            System::GameBoyColor => Info { dat_name: "Nintendo - Game Boy Color", other_dat_names: &[], short_name: "Game Boy Color", folder: "gbc", media: Media::Cartridge, released: 1998, aliases: &["GBC", "Gameboy Color", "Game Boy Colour", "Gameboy Colour"], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &["gbc"] },
            System::GameBoyAdvance => Info { dat_name: "Nintendo - Game Boy Advance", other_dat_names: &[], short_name: "Game Boy Advance", folder: "gba", media: Media::Cartridge, released: 2001, aliases: &["GBA", "Gameboy Advance"], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &["gba"] },
            System::Nintendo64 => Info { dat_name: "Nintendo - Nintendo 64", other_dat_names: &[], short_name: "Nintendo 64", folder: "n64", media: Media::Cartridge, released: 1996, aliases: &["N64"], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &["z64", "v64", "n64"] },
            System::Nintendo64Dd => Info { dat_name: "Nintendo - Nintendo 64DD", other_dat_names: &[], short_name: "64DD", folder: "n64dd", media: Media::Cartridge, released: 1999, aliases: &["N64DD", "Nintendo 64DD"], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &["ndd"] },
            System::NintendoDs => Info { dat_name: "Nintendo - Nintendo DS", other_dat_names: &[], short_name: "Nintendo DS", folder: "nds", media: Media::Cartridge, released: 2004, aliases: &["DS", "NDS"], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &["nds"] },
            System::MasterSystem => Info { dat_name: "Sega - Master System - Mark III", other_dat_names: &[], short_name: "Master System", folder: "mastersystem", media: Media::Cartridge, released: 1985, aliases: &["SMS", "Sega Master System", "Mark III"], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &["sms"] },
            System::GameGear => Info { dat_name: "Sega - Game Gear", other_dat_names: &[], short_name: "Game Gear", folder: "gamegear", media: Media::Cartridge, released: 1990, aliases: &["GG", "Sega Game Gear"], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &["gg"] },
            System::PcEngine => Info { dat_name: "NEC - PC Engine - TurboGrafx-16", other_dat_names: &[], short_name: "PC Engine", folder: "pcengine", media: Media::Cartridge, released: 1987, aliases: &["TurboGrafx-16", "TurboGrafx", "TG16", "PCE"], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &["pce"] },
            System::NeoGeoPocket => Info { dat_name: "SNK - NeoGeo Pocket", other_dat_names: &[], short_name: "Neo Geo Pocket", folder: "ngp", media: Media::Cartridge, released: 1998, aliases: &["NeoGeo Pocket"], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &["ngp"] },
            System::NeoGeoPocketColor => Info { dat_name: "SNK - NeoGeo Pocket Color", other_dat_names: &[], short_name: "Neo Geo Pocket Color", folder: "ngpc", media: Media::Cartridge, released: 1999, aliases: &["NeoGeo Pocket Color"], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &["ngc"] },
            System::WonderSwan => Info { dat_name: "Bandai - WonderSwan", other_dat_names: &[], short_name: "WonderSwan", folder: "wswan", media: Media::Cartridge, released: 1999, aliases: &[], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &["ws"] },
            System::WonderSwanColor => Info { dat_name: "Bandai - WonderSwan Color", other_dat_names: &[], short_name: "WonderSwan Color", folder: "wswanc", media: Media::Cartridge, released: 2000, aliases: &[], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &["wsc"] },
            System::Sg1000 => Info { dat_name: "Sega - SG-1000", other_dat_names: &["Sega - SG-1000 - SC-3000"], short_name: "SG-1000", folder: "sg1000", media: Media::Cartridge, released: 1983, aliases: &[], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &["sg"] },
            System::Sega32x => Info { dat_name: "Sega - 32X", other_dat_names: &[], short_name: "32X", folder: "sega32x", media: Media::Cartridge, released: 1994, aliases: &["Sega 32X"], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &["32x"] },
            System::SuperGrafx => Info { dat_name: "NEC - PC Engine SuperGrafx", other_dat_names: &[], short_name: "SuperGrafx", folder: "supergrafx", media: Media::Cartridge, released: 1989, aliases: &[], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &["sgx"] },
            System::VirtualBoy => Info { dat_name: "Nintendo - Virtual Boy", other_dat_names: &[], short_name: "Virtual Boy", folder: "virtualboy", media: Media::Cartridge, released: 1995, aliases: &["VB"], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &["vb"] },
            System::PokemonMini => Info { dat_name: "Nintendo - Pokemon Mini", other_dat_names: &["Nintendo - Pok\u{e9}mon Mini"], short_name: "Pokémon Mini", folder: "pokemini", media: Media::Cartridge, released: 2001, aliases: &[], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &["min"] },
            System::Atari2600 => Info { dat_name: "Atari - 2600", other_dat_names: &["Atari - Atari 2600"], short_name: "Atari 2600", folder: "atari2600", media: Media::Cartridge, released: 1977, aliases: &[], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &["a26"] },
            System::Atari5200 => Info { dat_name: "Atari - 5200", other_dat_names: &["Atari - Atari 5200"], short_name: "Atari 5200", folder: "atari5200", media: Media::Cartridge, released: 1982, aliases: &[], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &["a52"] },
            System::Jaguar => Info { dat_name: "Atari - Jaguar", other_dat_names: &["Atari - Atari Jaguar"], short_name: "Jaguar", folder: "jaguar", media: Media::Cartridge, released: 1993, aliases: &["Atari Jaguar"], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &["j64"] },
            System::ColecoVision => Info { dat_name: "Coleco - ColecoVision", other_dat_names: &[], short_name: "ColecoVision", folder: "colecovision", media: Media::Cartridge, released: 1982, aliases: &["Coleco"], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &["col"] },
            System::Intellivision => Info { dat_name: "Mattel - Intellivision", other_dat_names: &[], short_name: "Intellivision", folder: "intellivision", media: Media::Cartridge, released: 1979, aliases: &[], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &["int"] },
            System::Vectrex => Info { dat_name: "GCE - Vectrex", other_dat_names: &[], short_name: "Vectrex", folder: "vectrex", media: Media::Cartridge, released: 1982, aliases: &[], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &["vec"] },
            System::Odyssey2 => Info { dat_name: "Magnavox - Odyssey2", other_dat_names: &["Magnavox - Odyssey 2", "Magnavox - Odyssey^2"], short_name: "Odyssey²", folder: "odyssey2", media: Media::Cartridge, released: 1978, aliases: &[], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &[] },
            System::VideopacPlus => Info { dat_name: "Philips - Videopac+", other_dat_names: &[], short_name: "Videopac+", folder: "videopacplus", media: Media::Cartridge, released: 1983, aliases: &["Videopac Plus"], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &[] },
            System::Supervision => Info { dat_name: "Watara - Supervision", other_dat_names: &[], short_name: "Supervision", folder: "supervision", media: Media::Cartridge, released: 1992, aliases: &[], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &["sv"] },
            System::ChannelF => Info { dat_name: "Fairchild - Channel F", other_dat_names: &[], short_name: "Channel F", folder: "channelf", media: Media::Cartridge, released: 1976, aliases: &["Fairchild Channel F"], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &["chf"] },
            System::Astrocade => Info { dat_name: "Bally - Astrocade", other_dat_names: &[], short_name: "Astrocade", folder: "astrocade", media: Media::Cartridge, released: 1978, aliases: &["Bally Astrocade"], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &[] },
            System::Vc4000 => Info { dat_name: "Interton - VC 4000", other_dat_names: &[], short_name: "VC 4000", folder: "vc4000", media: Media::Cartridge, released: 1978, aliases: &[], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &[] },
            System::AdventureVision => Info { dat_name: "Entex - Adventure Vision", other_dat_names: &[], short_name: "Adventure Vision", folder: "advision", media: Media::Cartridge, released: 1982, aliases: &[], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &[] },
            System::CreatiVision => Info { dat_name: "VTech - CreatiVision", other_dat_names: &[], short_name: "CreatiVision", folder: "crvision", media: Media::Cartridge, released: 1981, aliases: &[], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &[] },
            System::Arcadia2001 => Info { dat_name: "Emerson - Arcadia 2001", other_dat_names: &[], short_name: "Arcadia 2001", folder: "arcadia", media: Media::Cartridge, released: 1982, aliases: &[], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &[] },
            System::Pv1000 => Info { dat_name: "Casio - PV-1000", other_dat_names: &[], short_name: "PV-1000", folder: "pv1000", media: Media::Cartridge, released: 1983, aliases: &[], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &[] },
            System::SuperCassetteVision => Info { dat_name: "Epoch - Super Cassette Vision", other_dat_names: &[], short_name: "Super Cassette Vision", folder: "scv", media: Media::Cartridge, released: 1984, aliases: &["SCV"], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &[] },
            System::GamePocketComputer => Info { dat_name: "Epoch - Game Pocket Computer", other_dat_names: &[], short_name: "Game Pocket Computer", folder: "gamepock", media: Media::Cartridge, released: 1984, aliases: &[], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &[] },
            System::Pico => Info { dat_name: "Sega - PICO", other_dat_names: &[], short_name: "Pico", folder: "pico", media: Media::Cartridge, released: 1993, aliases: &["Sega Pico"], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &[] },
            System::SuperAcan => Info { dat_name: "Funtech - Super Acan", other_dat_names: &[], short_name: "Super A'can", folder: "supracan", media: Media::Cartridge, released: 1995, aliases: &[], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &[] },
            System::Loopy => Info { dat_name: "Casio - Loopy", other_dat_names: &[], short_name: "Loopy", folder: "loopy", media: Media::Cartridge, released: 1995, aliases: &["Casio Loopy"], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &[] },
            System::Satellaview => Info { dat_name: "Nintendo - Satellaview", other_dat_names: &[], short_name: "Satellaview", folder: "satellaview", media: Media::Cartridge, released: 1995, aliases: &["BS-X"], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &["bs"] },
            System::SufamiTurbo => Info { dat_name: "Nintendo - Sufami Turbo", other_dat_names: &[], short_name: "Sufami Turbo", folder: "sufami", media: Media::Cartridge, released: 1996, aliases: &[], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &[] },
            System::VSmile => Info { dat_name: "VTech - V.Smile", other_dat_names: &[], short_name: "V.Smile", folder: "vsmile", media: Media::Cartridge, released: 2004, aliases: &[], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &[] },
            System::GameCom => Info { dat_name: "Tiger - Game.com", other_dat_names: &[], short_name: "Game.com", folder: "gamecom", media: Media::Cartridge, released: 1997, aliases: &[], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &["tgc"] },
            System::Gamate => Info { dat_name: "Bit Corporation - Gamate", other_dat_names: &[], short_name: "Gamate", folder: "gamate", media: Media::Cartridge, released: 1990, aliases: &[], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &[] },
            System::GameMaster => Info { dat_name: "Hartung - Game Master", other_dat_names: &[], short_name: "Game Master", folder: "gmaster", media: Media::Cartridge, released: 1990, aliases: &[], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &[] },
            System::MegaDuck => Info { dat_name: "Welback - Mega Duck", other_dat_names: &[], short_name: "Mega Duck", folder: "megaduck", media: Media::Cartridge, released: 1993, aliases: &["Cougar Boy"], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &[] },
            System::Gp32 => Info { dat_name: "GamePark - GP32", other_dat_names: &[], short_name: "GP32", folder: "gp32", media: Media::Cartridge, released: 2001, aliases: &[], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &[] },
            System::PlayStation => Info { dat_name: "Sony - PlayStation", other_dat_names: &[], short_name: "PlayStation", folder: "psx", media: Media::Cd, released: 1994, aliases: &["PSX", "PS1", "PS", "PSOne", "PlayStation 1", "Sony PlayStation"], bios_dat: true, bios_folder: false, reads_chd: true, extensions: &["sbi"] },
            System::PlayStation2 => Info { dat_name: "Sony - PlayStation 2", other_dat_names: &[], short_name: "PlayStation 2", folder: "ps2", media: Media::Dvd, released: 2000, aliases: &["PS2", "Sony PlayStation 2"], bios_dat: true, bios_folder: true, reads_chd: true, extensions: &[] },
            System::Psp => Info { dat_name: "Sony - PlayStation Portable", other_dat_names: &[], short_name: "PSP", folder: "psp", media: Media::Dvd, released: 2004, aliases: &["PlayStation Portable"], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &["cso", "zso"] },
            System::MegaCd => Info { dat_name: "Sega - Mega CD & Sega CD", other_dat_names: &[], short_name: "Mega-CD", folder: "megacd", media: Media::Cd, released: 1991, aliases: &["Mega CD", "Sega CD", "SegaCD"], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &[] },
            System::Saturn => Info { dat_name: "Sega - Saturn", other_dat_names: &[], short_name: "Saturn", folder: "saturn", media: Media::Cd, released: 1994, aliases: &["Sega Saturn"], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &[] },
            System::PcEngineCd => Info { dat_name: "NEC - PC Engine CD & TurboGrafx CD", other_dat_names: &[], short_name: "PC Engine CD", folder: "pcenginecd", media: Media::Cd, released: 1988, aliases: &["TurboGrafx CD", "TurboGrafx-CD", "PCE CD"], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &[] },
            System::PcFx => Info { dat_name: "NEC - PC-FX & PC-FXGA", other_dat_names: &[], short_name: "PC-FX", folder: "pcfx", media: Media::Cd, released: 1994, aliases: &[], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &[] },
            System::NeoGeoCd => Info { dat_name: "SNK - Neo Geo CD", other_dat_names: &[], short_name: "Neo Geo CD", folder: "neogeocd", media: Media::Cd, released: 1994, aliases: &["NeoGeo CD"], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &[] },
            System::ThreeDo => Info { dat_name: "Panasonic - 3DO Interactive Multiplayer", other_dat_names: &[], short_name: "3DO", folder: "3do", media: Media::Cd, released: 1993, aliases: &["Panasonic 3DO"], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &[] },
            System::AmigaCd32 => Info { dat_name: "Commodore - Amiga CD32", other_dat_names: &[], short_name: "Amiga CD32", folder: "amigacd32", media: Media::Cd, released: 1993, aliases: &["CD32"], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &[] },
            System::AmigaCdtv => Info { dat_name: "Commodore - Amiga CDTV", other_dat_names: &[], short_name: "Amiga CDTV", folder: "amigacdtv", media: Media::Cd, released: 1991, aliases: &["CDTV"], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &[] },
            System::CdI => Info { dat_name: "Philips - CD-i", other_dat_names: &[], short_name: "CD-i", folder: "cdi", media: Media::Cd, released: 1991, aliases: &["Philips CD-i"], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &[] },
            System::JaguarCd => Info { dat_name: "Atari - Jaguar CD Interactive Multimedia System", other_dat_names: &[], short_name: "Jaguar CD", folder: "jaguarcd", media: Media::Cd, released: 1995, aliases: &["Atari Jaguar CD"], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &[] },
            System::GameCube => Info { dat_name: "Nintendo - GameCube", other_dat_names: &[], short_name: "GameCube", folder: "gamecube", media: Media::Dvd, released: 2001, aliases: &["GC", "NGC", "Nintendo GameCube"], bios_dat: true, bios_folder: false, reads_chd: false, extensions: &["gcm"] },
            System::FmTowns => Info { dat_name: "Fujitsu - FM-Towns", other_dat_names: &["Fujitsu - FM Towns", "Fujitsu - FM Towns series", "Fujitsu - FM-Towns series"], short_name: "FM Towns", folder: "fmtowns", media: Media::Cd, released: 1989, aliases: &["FM-Towns", "FM Towns Marty", "Fujitsu FM Towns"], bios_dat: false, bios_folder: false, reads_chd: true, extensions: &[] },
        }
    }

    /// The system's name as its DAT header writes it, without suffixes such
    /// as `(Parent-Clone)` or `(Headered)`.
    pub fn dat_name(self) -> &'static str {
        self.info().dat_name
    }

    /// Every DAT header name accepted for this system: [`System::dat_name`]
    /// first, then other spellings.
    pub fn dat_names(self) -> Vec<&'static str> {
        let i = self.info();
        let mut names = vec![i.dat_name];
        names.extend(i.other_dat_names);
        names
    }

    /// Whether the system's BIOS files are in a DAT of their own, see
    /// [`Info::bios_dat`].
    pub fn has_bios_dat(self) -> bool {
        self.info().bios_dat
    }

    /// Who makes the DATs momrom accepts for this system.
    pub fn dat_group(self) -> DatGroup {
        if self.is_disc() {
            DatGroup::Redump
        } else {
            DatGroup::NoIntro
        }
    }

    /// What the system's games come on.
    pub fn media(self) -> Media {
        self.info().media
    }

    /// Whether the system's games come on discs. The files of a disc (a
    /// `.cue` and its `.bin` tracks) are parts, and every one is needed,
    /// while the ROMs of a cartridge game are alternatives.
    pub fn is_disc(self) -> bool {
        self.media() != Media::Cartridge
    }

    /// Whether each game of this disc-based system gets a folder of its
    /// own. A CD is a cue sheet and several tracks, so its files go in a
    /// folder named after the game. A DVD is mostly one `.iso`, so it goes
    /// straight in the system folder, as emulators expect.
    pub fn has_game_folders(self) -> bool {
        self.media() == Media::Cd
    }

    /// A short, human-friendly name, e.g. `SNES`.
    pub fn short_name(self) -> &'static str {
        self.info().short_name
    }

    /// Identify a system from a DAT header name. Trailing parenthesized
    /// suffixes are ignored, e.g. `Nintendo - Nintendo Entertainment System
    /// (Headered) (Parent-Clone)` is NES, except those that name another
    /// set of files under the system's name, such as `Nintendo - Nintendo
    /// DS (Download Play)`: those are not supported.
    pub fn from_header_name(name: &str) -> Option<System> {
        let base = strip_paren_suffixes(name);
        if name[base.len()..]
            .split(['(', ')'])
            .map(str::trim)
            .any(|suffix| OTHER_SETS.iter().any(|s| s.eq_ignore_ascii_case(suffix)))
        {
            return None;
        }
        System::ALL.into_iter().find(|s| {
            s.dat_name().eq_ignore_ascii_case(base)
                || s.info()
                    .other_dat_names
                    .iter()
                    .any(|n| n.eq_ignore_ascii_case(base))
        })
    }
}

impl fmt::Display for System {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.dat_name())
    }
}

/// DAT header suffixes that name a set of files other than the system's
/// games, e.g. `Nintendo - Nintendo DS (Download Play)` (games sent to a
/// console without a cartridge) or `Nintendo - Game Boy Advance (Video)`.
const OTHER_SETS: &[&str] = &[
    "Download Play",
    "Multiboot",
    "e-Reader",
    "Play-Yan",
    "Video",
];

/// `"Foo (A) (B)"` -> `"Foo"`.
fn strip_paren_suffixes(mut s: &str) -> &str {
    loop {
        s = s.trim_end();
        if s.ends_with(')')
            && let Some(open) = s.rfind(" (")
        {
            s = &s[..open];
            continue;
        }
        return s;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifies_plain_and_suffixed_names() {
        assert_eq!(
            System::from_header_name("Nintendo - Super Nintendo Entertainment System"),
            Some(System::Snes)
        );
        assert_eq!(
            System::from_header_name(
                "Nintendo - Nintendo Entertainment System (Headered) (Parent-Clone)"
            ),
            Some(System::Nes)
        );
        assert_eq!(
            System::from_header_name("Sega - Mega Drive - Genesis (Parent-Clone)"),
            Some(System::MegaDrive)
        );
    }

    #[test]
    fn does_not_confuse_game_boy_variants() {
        assert_eq!(
            System::from_header_name("Nintendo - Game Boy"),
            Some(System::GameBoy)
        );
        assert_eq!(
            System::from_header_name("Nintendo - Game Boy Color"),
            Some(System::GameBoyColor)
        );
    }

    #[test]
    fn identifies_the_newer_cartridge_systems() {
        for (name, system) in [
            (
                "Sega - Master System - Mark III (Parent-Clone)",
                System::MasterSystem,
            ),
            ("Sega - Game Gear (Parent-Clone)", System::GameGear),
            (
                "NEC - PC Engine - TurboGrafx-16 (Parent-Clone)",
                System::PcEngine,
            ),
            ("SNK - NeoGeo Pocket (Parent-Clone)", System::NeoGeoPocket),
            (
                "SNK - NeoGeo Pocket Color (Parent-Clone)",
                System::NeoGeoPocketColor,
            ),
            ("Bandai - WonderSwan (Parent-Clone)", System::WonderSwan),
            (
                "Bandai - WonderSwan Color (Parent-Clone)",
                System::WonderSwanColor,
            ),
            ("Sega - SG-1000 (Parent-Clone)", System::Sg1000),
            ("Sega - 32X (Parent-Clone)", System::Sega32x),
            (
                "NEC - PC Engine SuperGrafx (Parent-Clone)",
                System::SuperGrafx,
            ),
            ("Nintendo - Virtual Boy (Parent-Clone)", System::VirtualBoy),
            (
                "Nintendo - Pokemon Mini (Parent-Clone)",
                System::PokemonMini,
            ),
            ("Atari - 2600 (Parent-Clone)", System::Atari2600),
            ("Atari - 5200 (Parent-Clone)", System::Atari5200),
            ("Coleco - ColecoVision (Parent-Clone)", System::ColecoVision),
            (
                "Mattel - Intellivision (Parent-Clone)",
                System::Intellivision,
            ),
            ("GCE - Vectrex (Parent-Clone)", System::Vectrex),
            ("Magnavox - Odyssey2 (Parent-Clone)", System::Odyssey2),
            ("Watara - Supervision (Parent-Clone)", System::Supervision),
            ("Atari - Atari 2600 (Parent-Clone)", System::Atari2600),
            ("Sega - SG-1000 - SC-3000 (Parent-Clone)", System::Sg1000),
            ("Magnavox - Odyssey 2 (Parent-Clone)", System::Odyssey2),
        ] {
            assert_eq!(System::from_header_name(name), Some(system), "{name}");
            assert_eq!(system.dat_group(), DatGroup::NoIntro);
        }
        assert_eq!(
            System::from_header_name("NEC - PC Engine CD & TurboGrafx CD"),
            Some(System::PcEngineCd)
        );
        assert_eq!(System::PcEngineCd.dat_group(), DatGroup::Redump);
    }

    #[test]
    fn rejects_unsupported_systems() {
        assert_eq!(
            System::from_header_name("Nintendo - Nintendo 64 (BigEndian) (Parent-Clone)"),
            Some(System::Nintendo64)
        );
        assert_eq!(
            System::from_header_name("Nintendo - Nintendo 64DD"),
            Some(System::Nintendo64Dd)
        );
        assert_eq!(
            System::from_header_name("Sony - PlayStation"),
            Some(System::PlayStation)
        );
        assert_eq!(
            System::from_header_name("Sony - PlayStation 2"),
            Some(System::PlayStation2)
        );
        for newer in [
            "Sony - PlayStation 3",
            "Sony - PlayStation Vita",
            "Nintendo - Wii",
            "Nintendo - Wii U",
            "Nintendo - Nintendo 3DS",
            "Microsoft - Xbox 360",
            "Sega - Dreamcast",
            "Microsoft - Xbox",
            "Atari - 7800",
            "Atari - Lynx",
            "Nintendo - Family Computer Disk System",
        ] {
            assert_eq!(System::from_header_name(newer), None, "{newer}");
        }
        assert_eq!(
            System::from_header_name("Sony - PlayStation Portable"),
            Some(System::Psp)
        );
    }

    #[test]
    fn every_system_is_old_enough() {
        for s in System::ALL {
            let year = s.info().released;
            assert!(
                (1970..=NEWEST_RELEASE_YEAR).contains(&year),
                "{s}: released {year}"
            );
        }
    }

    #[test]
    fn every_name_in_the_table_is_unique() {
        let squash = |n: &str| {
            n.chars()
                .filter(|c| c.is_alphanumeric())
                .flat_map(char::to_lowercase)
                .collect::<String>()
        };
        let mut seen = std::collections::HashMap::new();
        for s in System::ALL {
            let i = s.info();
            let mut names = vec![i.dat_name, i.short_name, i.folder];
            names.extend(i.other_dat_names);
            names.extend(i.aliases);
            for n in names {
                if let Some(other) = seen.insert(squash(n), s) {
                    assert_eq!(other, s, "`{n}` names both {other} and {s}");
                }
            }
        }
    }

    #[test]
    fn every_system_is_found_by_its_dat_names() {
        for s in System::ALL {
            let i = s.info();
            for n in std::iter::once(i.dat_name).chain(i.other_dat_names.iter().copied()) {
                assert_eq!(System::from_header_name(n), Some(s), "{n}");
                let suffixed = format!("{n} (Parent-Clone)");
                assert_eq!(System::from_header_name(&suffixed), Some(s));
            }
        }
    }

    #[test]
    fn discs_on_cds_get_game_folders() {
        assert!(System::PlayStation.has_game_folders());
        assert!(System::Saturn.has_game_folders());
        assert!(!System::Psp.has_game_folders());
        assert!(!System::PlayStation2.has_game_folders());
        assert!(!System::Snes.is_disc());
        assert_eq!(System::GameCube.dat_group(), DatGroup::Redump);
    }

    #[test]
    fn identifies_both_ds_forms_but_not_other_sets() {
        for name in [
            "Nintendo - Nintendo DS (Decrypted) (Parent-Clone)",
            "Nintendo - Nintendo DS (Encrypted) (Parent-Clone)",
            "Nintendo - Nintendo DS",
        ] {
            assert_eq!(System::from_header_name(name), Some(System::NintendoDs));
        }
        assert_eq!(
            System::from_header_name("Nintendo - Nintendo DSi (Decrypted)"),
            None
        );
        assert_eq!(
            System::from_header_name("Nintendo - Nintendo DS (Download Play) (Parent-Clone)"),
            None
        );
        assert_eq!(
            System::from_header_name("Nintendo - Game Boy Advance (Multiboot) (Parent-Clone)"),
            None
        );
    }
}
