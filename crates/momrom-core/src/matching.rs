//! Mapping scanned files to DAT entries.
//!
//! A file is *verified* when its SHA1 (or CRC32 + size when the DAT lacks
//! SHA1) matches a DAT entry. Duplicates are resolved deterministically
//! (loose before archived, then shortest path), and the rest are listed.
//! Unidentified files are only reported, never copied.

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "not implemented yet (M3)"]
    fn prefers_loose_file_over_archived_duplicate() {}
}
