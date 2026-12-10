//! Walking the input folder and hashing candidates.
//!
//! - Loose files, zip and 7z archives.
//! - CRC32 and SHA1 computed in a single read.
//! - Known copier headers (SNES 512 bytes, NES iNES 16 bytes) are skipped
//!   when hashing. The file itself is never changed.
//! - Files that look like Mega Drive `.smd` are flagged so the user gets a
//!   hint (see issue #2).

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "not implemented yet (M2)"]
    fn hashes_snes_rom_without_copier_header() {}
}
