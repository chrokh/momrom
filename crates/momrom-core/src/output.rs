//! Planning and writing the output folder.
//!
//! Layout: `<out>/<System>/<DAT name>.<ext>`, with BIOS files in their own
//! subfolder. All naming decisions live here, so export profiles can be added
//! later without touching the rest of the engine.
//!
//! Rules: the output folder must be empty or not exist, it must not be
//! inside the input folder (or the other way around), files are always plain
//! copies, nothing in the output is ever deleted or replaced, and
//! `--dry-run` writes nothing.
