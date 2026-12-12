//! # momrom-core
//!
//! The engine behind `momrom`. It identifies ROM and BIOS files by checksum
//! against No-Intro Parent/Clone XML DATs, and builds clean collections from
//! them.
//!
//! The key idea: 1G1R ("one game, one ROM") selection happens **among the
//! files the user actually has**, not against the DAT. Every game group gets
//! a [`TrafficLight`].
//!
//! ## Pipeline
//!
//! 1. [`dat`]: parse and validate No-Intro P/C XML DATs.
//! 2. [`scan`]: walk the input folder, read loose files, zip and 7z, and
//!    hash every candidate (CRC32 + SHA1 in one pass, skipping known headers).
//! 3. [`matching`]: map scanned files to DAT entries (verified, duplicates,
//!    unknown, BIOS).
//! 4. [`select`]: filter and rank versions per game group and assign traffic
//!    lights (`1g1r` only).
//! 5. [`output`]: plan and perform copies into an empty output folder.
//!
//! Safety rules, enforced by this crate rather than by callers: input files
//! are never modified, file contents are never altered (headers included),
//! and output is always plain copies into an empty or new folder.

pub mod dat;
pub mod game_list;
pub mod guess;
pub mod matching;
pub mod output;
pub mod scan;
pub mod select;

/// Outcome of 1G1R selection for one game group (a parent and its clones).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TrafficLight {
    /// The best allowed version (according to the user's preferences) was found.
    Green,
    /// An allowed version was found, but a higher-priority one is missing.
    Yellow,
    /// Only filtered-out versions were found (excluded region or type).
    /// Nothing is copied.
    Orange,
    /// No version of the game was found.
    Red,
}

impl TrafficLight {
    /// Whether a game with this light gets a file copied to the output.
    pub fn is_copied(self) -> bool {
        matches!(self, TrafficLight::Green | TrafficLight::Yellow)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_green_and_yellow_are_copied() {
        assert!(TrafficLight::Green.is_copied());
        assert!(TrafficLight::Yellow.is_copied());
        assert!(!TrafficLight::Orange.is_copied());
        assert!(!TrafficLight::Red.is_copied());
    }
}
