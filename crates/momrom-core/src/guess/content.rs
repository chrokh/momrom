//! Telling a file's system from its first bytes (issue #52), for files
//! whose extension many systems share (`.bin`, `.iso`, a CHD's tracks).
//!
//! Only fixed marks that a format carries at a fixed place are used: a
//! disc's first sectors and its ISO 9660 volume and root folder, a
//! cartridge header. A file with none of them, or with marks that do not
//! point to one system, gives `None`. Like the guess from names, this
//! only decides which DAT is suggested, never what a file is.
//!
//! What is checked, by the system it points to:
//!
//! - Mega-CD: sector 0 starts with `SEGADISCSYSTEM`.
//! - Saturn: sector 0 starts with `SEGA SEGASATURN`.
//! - PC-FX: sector 0 starts with `PC-FX:Hu_CD-ROM`.
//! - 3DO: sector 0 starts with the Opera volume label (`01`, five `5A`,
//!   `01`).
//! - PC Engine CD: sector 1 holds `PC Engine CD-ROM SYSTEM` at offset 32.
//! - CD-i: sector 16 is a CD-i disc label (`01`, `CD-I `).
//! - ISO 9660 discs (the volume descriptor in sector 16): `PSP GAME` as
//!   the system is the PSP; `PLAYSTATION` is the PlayStation when the root
//!   folder's `SYSTEM.CNF` boots with `BOOT` (or there is only a
//!   `PSX.EXE`), and the PlayStation 2 when it boots with `BOOT2`; an
//!   `IPL.TXT` in the root folder is the Neo Geo CD.
//! - GameCube: the disc header's magic word `C2 33 9F 3D` at `0x1C`.
//! - Nintendo 64: its first word, `80 37 12 40`, in any of the three
//!   byte orders.
//! - NES: an iNES header (`NES\x1A`).
//! - Mega Drive, 32X and Pico: the system name at `0x100` (`SEGA MEGA
//!   DRIVE`, `SEGA GENESIS`, `SEGA 32X`, `SEGA PICO`), also after a
//!   512-byte copier header.
//! - Master System and Game Gear: `TMR SEGA` at `0x7FF0`, `0x3FF0` or
//!   `0x1FF0`, and the region code after it (3 and 4 are the Master
//!   System, 5 to 7 the Game Gear).
//!
//! A disc image is read as 2048-byte sectors (`.iso`), or as raw
//! 2352-byte sectors when it starts with a sync pattern (`.bin`), with the
//! data after the sector header (Mode 1 or Mode 2 Form 1).
//!
//! Left out on purpose: marks that are another company's logo (Game Boy,
//! Game Boy Advance, Nintendo DS), which would have to be stored in
//! momrom to compare, and discs whose mark momrom could not confirm from
//! the format's description (Amiga CD32 and CDTV, Jaguar CD). Those
//! files stay where their names put them.

use std::io;

use crate::dat::System;

/// A file that can be read at any offset. Reading past what is there
/// gives fewer bytes (or none), like a short file.
pub(crate) trait ReadAt {
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> io::Result<usize>;
}

/// Fill `buf` from `offset`. `false` if the file ends first or cannot be
/// read.
fn read_full(r: &mut dyn ReadAt, offset: u64, buf: &mut [u8]) -> bool {
    let mut done = 0;
    while done < buf.len() {
        match r.read_at(offset + done as u64, &mut buf[done..]) {
            Ok(0) => return false,
            Ok(n) => done += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return false,
        }
    }
    true
}

const SECTOR: usize = 2048;
const RAW_SECTOR: u64 = 2352;
const SYNC: [u8; 12] = [
    0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0,
];
/// The most of a folder or file on a disc that is read: a root folder or
/// `SYSTEM.CNF` is much smaller.
const MOST_SECTORS: u32 = 32;

/// How a disc image stores its 2048 data bytes per sector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Layout {
    /// Bytes per sector in the file.
    pub stride: u64,
    /// Where the data starts in each sector.
    pub offset: u64,
}

impl Layout {
    /// Plain 2048-byte sectors (`.iso`).
    pub const COOKED: Layout = Layout {
        stride: SECTOR as u64,
        offset: 0,
    };

    /// The layout of a file from its first 16 bytes: raw sectors start
    /// with the sync pattern, and the mode byte says where the data is.
    fn of(r: &mut dyn ReadAt) -> Layout {
        let mut head = [0u8; 16];
        if read_full(r, 0, &mut head) && head[..12] == SYNC {
            let offset = if head[15] == 2 { 24 } else { 16 };
            return Layout {
                stride: RAW_SECTOR,
                offset,
            };
        }
        Layout::COOKED
    }
}

/// The system `r`'s content points to, if exactly one. `layout` is the
/// disc layout when it is known from elsewhere (a CHD's track list);
/// otherwise it comes from the file's first bytes.
pub(crate) fn system_of(r: &mut dyn ReadAt, layout: Option<Layout>) -> Option<System> {
    let layout = layout.unwrap_or_else(|| Layout::of(r));
    let mut disc = Disc { r, layout };
    disc_system(&mut disc).or_else(|| cartridge_system(disc.r))
}

struct Disc<'a> {
    r: &'a mut dyn ReadAt,
    layout: Layout,
}

impl Disc<'_> {
    /// The data of sector `lba`, `None` past the end of the file.
    fn sector(&mut self, lba: u32) -> Option<Box<[u8; SECTOR]>> {
        let mut data = Box::new([0u8; SECTOR]);
        let at = u64::from(lba) * self.layout.stride + self.layout.offset;
        read_full(self.r, at, &mut data[..]).then_some(data)
    }

    /// `size` bytes from sector `lba` on, at most [`MOST_SECTORS`].
    fn extent(&mut self, lba: u32, size: u32) -> Option<Vec<u8>> {
        let size = size.min(MOST_SECTORS * SECTOR as u32) as usize;
        let mut out = Vec::with_capacity(size);
        let mut n = lba;
        while out.len() < size {
            let s = self.sector(n)?;
            let take = (size - out.len()).min(SECTOR);
            out.extend_from_slice(&s[..take]);
            n = n.checked_add(1)?;
        }
        Some(out)
    }
}

fn disc_system(disc: &mut Disc) -> Option<System> {
    let s0 = disc.sector(0)?;
    let starts = |s: &[u8], mark: &[u8]| s.starts_with(mark);
    if starts(&s0[..], b"SEGADISCSYSTEM") {
        return Some(System::MegaCd);
    }
    if starts(&s0[..], b"SEGA SEGASATURN") {
        return Some(System::Saturn);
    }
    if starts(&s0[..], b"PC-FX:Hu_CD-ROM") {
        return Some(System::PcFx);
    }
    if starts(&s0[..], &[1, 0x5A, 0x5A, 0x5A, 0x5A, 0x5A, 1]) {
        return Some(System::ThreeDo);
    }
    if let Some(s1) = disc.sector(1)
        && s1[32..].starts_with(b"PC Engine CD-ROM SYSTEM")
    {
        return Some(System::PcEngineCd);
    }
    let s16 = disc.sector(16)?;
    if s16[0] == 1 && s16[1..].starts_with(b"CD-I ") {
        return Some(System::CdI);
    }
    iso9660_system(disc)
}

/// The primary volume descriptor: the first descriptor of type 1 in
/// sectors 16 and on, before the terminator (type 255).
fn primary_volume(disc: &mut Disc) -> Option<Box<[u8; SECTOR]>> {
    for lba in 16..16 + MOST_SECTORS {
        let s = disc.sector(lba)?;
        if &s[1..6] != b"CD001" {
            return None;
        }
        match s[0] {
            1 => return Some(s),
            255 => return None,
            _ => {}
        }
    }
    None
}

fn le32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// One entry of an ISO 9660 folder.
struct Entry {
    /// Upper case, without the version (`;1`).
    name: String,
    lba: u32,
    size: u32,
}

/// The entries of the folder at `lba`, `size` bytes long.
fn folder(disc: &mut Disc, lba: u32, size: u32) -> Option<Vec<Entry>> {
    let data = disc.extent(lba, size)?;
    let mut entries = Vec::new();
    let mut at = 0usize;
    while at < data.len() {
        let len = usize::from(data[at]);
        if len == 0 {
            // Records do not cross sectors: go on with the next one.
            at = (at / SECTOR + 1) * SECTOR;
            continue;
        }
        let record = data.get(at..at + len)?;
        let name_len = usize::from(*record.get(32)?);
        let name = record.get(33..33 + name_len)?;
        let name = String::from_utf8_lossy(name).to_ascii_uppercase();
        let name = name.split(';').next().unwrap_or("").trim_end_matches('.');
        entries.push(Entry {
            name: name.to_string(),
            lba: le32(record, 2)?,
            size: le32(record, 10)?,
        });
        at += len;
    }
    Some(entries)
}

fn iso9660_system(disc: &mut Disc) -> Option<System> {
    let pvd = primary_volume(disc)?;
    let system = String::from_utf8_lossy(&pvd[8..40]);
    let system = system.trim();
    if system == "PSP GAME" {
        return Some(System::Psp);
    }
    // The root folder's record is at 156 in the descriptor.
    let root = &pvd[156..190];
    let entries = folder(disc, le32(root, 2)?, le32(root, 10)?)?;
    let file = |name: &str| entries.iter().find(|e| e.name == name);
    if system == "PLAYSTATION" {
        let Some(cnf) = file("SYSTEM.CNF") else {
            return file("PSX.EXE").map(|_| System::PlayStation);
        };
        let text = disc.extent(cnf.lba, cnf.size)?;
        return playstation_boot(&String::from_utf8_lossy(&text));
    }
    if file("IPL.TXT").is_some() {
        return Some(System::NeoGeoCd);
    }
    None
}

/// Which PlayStation a `SYSTEM.CNF` is for: `BOOT2 = ...` boots a
/// PlayStation 2 game, `BOOT = ...` a PlayStation game.
fn playstation_boot(cnf: &str) -> Option<System> {
    let keys: Vec<String> = cnf
        .lines()
        .filter_map(|l| l.split_once('='))
        .map(|(k, _)| k.trim().to_ascii_uppercase())
        .collect();
    if keys.iter().any(|k| k == "BOOT2") {
        Some(System::PlayStation2)
    } else if keys.iter().any(|k| k == "BOOT") {
        Some(System::PlayStation)
    } else {
        None
    }
}

fn cartridge_system(r: &mut dyn ReadAt) -> Option<System> {
    let mut head = [0u8; 4];
    if read_full(r, 0, &mut head) {
        // Big-endian, byte-swapped and little-endian.
        let n64 = [
            [0x80, 0x37, 0x12, 0x40],
            [0x37, 0x80, 0x40, 0x12],
            [0x40, 0x12, 0x37, 0x80],
        ];
        if n64.contains(&head) {
            return Some(System::Nintendo64);
        }
        if head == *b"NES\x1A" {
            return Some(System::Nes);
        }
    }
    let mut magic = [0u8; 4];
    if read_full(r, 0x1C, &mut magic) && magic == [0xC2, 0x33, 0x9F, 0x3D] {
        return Some(System::GameCube);
    }
    // After a 512-byte copier header, too.
    for at in [0x100, 0x300] {
        let mut name = [0u8; 16];
        if !read_full(r, at, &mut name) {
            continue;
        }
        let name: String = String::from_utf8_lossy(&name)
            .trim_start()
            .to_ascii_uppercase()
            .chars()
            .map(|c| if c == '_' || c == '-' { ' ' } else { c })
            .collect();
        if name.starts_with("SEGA 32X") {
            return Some(System::Sega32x);
        }
        if name.starts_with("SEGA PICO") {
            return Some(System::Pico);
        }
        if name.starts_with("SEGA MEGA DRIVE") || name.starts_with("SEGA GENESIS") {
            return Some(System::MegaDrive);
        }
    }
    for at in [0x7FF0, 0x3FF0, 0x1FF0] {
        let mut header = [0u8; 16];
        if read_full(r, at, &mut header) && header.starts_with(b"TMR SEGA") {
            return match header[15] >> 4 {
                3 | 4 => Some(System::MasterSystem),
                5..=7 => Some(System::GameGear),
                _ => None,
            };
        }
    }
    None
}

/// Synthetic disc images and cartridge dumps, for tests.
#[cfg(test)]
pub(crate) mod build {
    use super::{RAW_SECTOR, SECTOR, SYNC};

    /// An ISO 9660 image (2048-byte sectors) with the system `system` and
    /// files in its root folder, each with its content.
    pub fn iso(system: &str, files: &[(&str, &[u8])]) -> Vec<u8> {
        let root_lba = 18u32;
        let mut next = root_lba + 1;
        let mut records = Vec::new();
        let mut contents = Vec::new();
        for (name, data) in files {
            let name = format!("{name};1");
            let len = 33 + name.len() + (1 - name.len() % 2);
            let mut r = vec![0u8; len];
            r[0] = len as u8;
            r[2..6].copy_from_slice(&next.to_le_bytes());
            r[10..14].copy_from_slice(&(data.len() as u32).to_le_bytes());
            r[32] = name.len() as u8;
            r[33..33 + name.len()].copy_from_slice(name.as_bytes());
            records.extend(r);
            contents.push((next, data.to_vec()));
            next += (data.len().div_ceil(SECTOR)).max(1) as u32;
        }
        let mut image = vec![0u8; next as usize * SECTOR];
        let pvd = &mut image[16 * SECTOR..17 * SECTOR];
        pvd[0] = 1;
        pvd[1..6].copy_from_slice(b"CD001");
        pvd[6] = 1;
        pvd[8..40].fill(b' ');
        pvd[8..8 + system.len()].copy_from_slice(system.as_bytes());
        pvd[156] = 34;
        pvd[158..162].copy_from_slice(&root_lba.to_le_bytes());
        pvd[166..170].copy_from_slice(&(SECTOR as u32).to_le_bytes());
        let end = &mut image[17 * SECTOR..18 * SECTOR];
        end[0] = 255;
        end[1..6].copy_from_slice(b"CD001");
        let root = root_lba as usize * SECTOR;
        image[root..root + records.len()].copy_from_slice(&records);
        for (lba, data) in contents {
            let at = lba as usize * SECTOR;
            image[at..at + data.len()].copy_from_slice(&data);
        }
        image
    }

    /// An image whose sector `lba` starts with `data`, and nothing else.
    pub fn with_sector(lba: usize, at: usize, data: &[u8]) -> Vec<u8> {
        let mut image = vec![0u8; (lba + 2) * SECTOR];
        let start = lba * SECTOR + at;
        image[start..start + data.len()].copy_from_slice(data);
        image
    }

    /// The same image as raw 2352-byte sectors, Mode 1 or Mode 2 Form 1,
    /// as a `.bin` track holds it. The error codes are left as zeros.
    pub fn raw(image: &[u8], mode: u8) -> Vec<u8> {
        let mut out = Vec::with_capacity(image.len() / SECTOR * RAW_SECTOR as usize);
        for data in image.chunks(SECTOR) {
            let mut sector = vec![0u8; RAW_SECTOR as usize];
            sector[..12].copy_from_slice(&SYNC);
            sector[15] = mode;
            let at = if mode == 2 { 24 } else { 16 };
            sector[at..at + data.len()].copy_from_slice(data);
            out.extend(sector);
        }
        out
    }

    /// A made-up cartridge dump of `size` bytes with `mark` at `at`.
    pub fn cartridge(size: usize, at: usize, mark: &[u8]) -> Vec<u8> {
        let mut rom: Vec<u8> = (0..size).map(|i| (i * 7 % 251) as u8).collect();
        rom[at..at + mark.len()].copy_from_slice(mark);
        rom
    }
}

#[cfg(test)]
mod tests {
    use super::build::*;
    use super::*;

    impl ReadAt for &[u8] {
        fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
            let start = (offset as usize).min(self.len());
            let n = buf.len().min(self.len() - start);
            buf[..n].copy_from_slice(&self[start..start + n]);
            Ok(n)
        }
    }

    fn of(bytes: &[u8]) -> Option<System> {
        let mut r: &[u8] = bytes;
        system_of(&mut r, None)
    }

    /// The image as `.iso`, as a Mode 1 `.bin` and as a Mode 2 `.bin`.
    fn every_layout(image: &[u8]) -> [Option<System>; 3] {
        [of(image), of(&raw(image, 1)), of(&raw(image, 2))]
    }

    #[test]
    fn discs_are_told_by_their_first_sectors() {
        let cases: [(Vec<u8>, System); 6] = [
            (with_sector(0, 0, b"SEGADISCSYSTEM  "), System::MegaCd),
            (with_sector(0, 0, b"SEGA SEGASATURN "), System::Saturn),
            (with_sector(0, 0, b"PC-FX:Hu_CD-ROM "), System::PcFx),
            (
                with_sector(0, 0, &[1, 0x5A, 0x5A, 0x5A, 0x5A, 0x5A, 1]),
                System::ThreeDo,
            ),
            (
                with_sector(1, 32, b"PC Engine CD-ROM SYSTEM"),
                System::PcEngineCd,
            ),
            (with_sector(16, 0, b"\x01CD-I \x01"), System::CdI),
        ];
        for (image, system) in cases {
            assert_eq!(every_layout(&image), [Some(system); 3], "{system:?}");
        }
    }

    #[test]
    fn iso9660_discs_are_told_by_their_system_and_root_folder() {
        let ps1 = iso(
            "PLAYSTATION",
            &[("SYSTEM.CNF", b"BOOT = cdrom:\\SLUS_000.01;1\r\nTCB = 4\r\n")],
        );
        let ps2 = iso(
            "PLAYSTATION",
            &[(
                "SYSTEM.CNF",
                b"BOOT2 = cdrom0:\\SLUS_200.01;1\nVER = 1.00\n",
            )],
        );
        let old = iso("PLAYSTATION", &[("PSX.EXE", b"PS-X EXE")]);
        let psp = iso("PSP GAME", &[("UMD_DATA.BIN", b"0000")]);
        let neo = iso("", &[("ABS.TXT", b"x"), ("IPL.TXT", b"PROG.PRG,0,0\r\n")]);
        assert_eq!(every_layout(&ps1), [Some(System::PlayStation); 3]);
        assert_eq!(every_layout(&ps2), [Some(System::PlayStation2); 3]);
        assert_eq!(every_layout(&old), [Some(System::PlayStation); 3]);
        assert_eq!(of(&psp), Some(System::Psp));
        assert_eq!(every_layout(&neo), [Some(System::NeoGeoCd); 3]);
    }

    #[test]
    fn discs_with_no_mark_are_not_placed() {
        // A plain data disc, an audio track, and a PlayStation disc whose
        // SYSTEM.CNF names no boot file.
        let plain = iso("", &[("README.TXT", b"hello")]);
        let audio: Vec<u8> = (0..100_000u32).map(|i| (i * 31 % 256) as u8).collect();
        let odd = iso("PLAYSTATION", &[("SYSTEM.CNF", b"TCB = 4\n")]);
        assert_eq!(every_layout(&plain), [None; 3]);
        assert_eq!(of(&audio), None);
        assert_eq!(of(&odd), None);
        assert_eq!(of(&[]), None);
    }

    #[test]
    fn damaged_folders_are_not_a_panic() {
        let mut image = iso("PLAYSTATION", &[("SYSTEM.CNF", b"BOOT = x\n")]);
        // A record longer than the folder, and a root folder far away.
        image[18 * SECTOR] = 255;
        image[16 * SECTOR + 166..16 * SECTOR + 170].copy_from_slice(&40u32.to_le_bytes());
        assert_eq!(of(&image), None);
        let mut image = iso("", &[("IPL.TXT", b"x")]);
        image[16 * SECTOR + 158..16 * SECTOR + 162].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(of(&image), None);
    }

    #[test]
    fn cartridges_are_told_by_their_headers() {
        let cases: [(Vec<u8>, System); 9] = [
            (
                cartridge(0x8000, 0, &[0x80, 0x37, 0x12, 0x40]),
                System::Nintendo64,
            ),
            (
                cartridge(0x8000, 0, &[0x37, 0x80, 0x40, 0x12]),
                System::Nintendo64,
            ),
            (cartridge(0x8000, 0, b"NES\x1A"), System::Nes),
            (
                cartridge(0x8000, 0x100, b"SEGA MEGA DRIVE "),
                System::MegaDrive,
            ),
            (
                cartridge(0x8200, 0x300, b"SEGA_GENESIS    "),
                System::MegaDrive,
            ),
            (
                cartridge(0x8000, 0x100, b"SEGA 32X        "),
                System::Sega32x,
            ),
            (cartridge(0x8000, 0x100, b"SEGA PICO       "), System::Pico),
            (
                cartridge(0x8000, 0x7FF0, b"TMR SEGA\0\0\0\0\0\0\0\x4C"),
                System::MasterSystem,
            ),
            (
                cartridge(0x4000, 0x3FF0, b"TMR SEGA\0\0\0\0\0\0\0\x6C"),
                System::GameGear,
            ),
        ];
        for (rom, system) in cases {
            assert_eq!(of(&rom), Some(system), "{system:?}");
        }
        let mut gc = vec![0u8; 0x1000];
        gc[0x1C..0x20].copy_from_slice(&[0xC2, 0x33, 0x9F, 0x3D]);
        assert_eq!(of(&gc), Some(System::GameCube));
        assert_eq!(of(&cartridge(0x8000, 0x100, b"NOT A HEADER    ")), None);
        // An unknown region code says nothing.
        assert_eq!(
            of(&cartridge(0x8000, 0x7FF0, b"TMR SEGA\0\0\0\0\0\0\0\x0C")),
            None
        );
    }

    #[test]
    fn a_mega_cd_image_is_not_a_cartridge() {
        // Mega-CD discs carry a Mega Drive header at 0x100 of sector 0.
        let mut image = with_sector(0, 0, b"SEGADISCSYSTEM  ");
        image[0x100..0x110].copy_from_slice(b"SEGA MEGA DRIVE ");
        assert_eq!(of(&image), Some(System::MegaCd));
    }
}
