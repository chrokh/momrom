# momrom

**Sort your ROMs and build a clean 1G1R collection from the files you actually have.**

> ⚠️ Early development. `momrom 1g1r` and `momrom clean` work, but there is no release yet.

## The problem

You have a messy folder of ROMs: loose files, zips, 7z archives and duplicates collected over the years. You want a tidy collection with *one good copy of each game* ("1G1R", One Game One ROM).

Say you prefer European releases, then American ones. Most tools pick the "best" version by looking at the DAT file, the official list of known dumps. The DAT says the European release is best, but you only have the American one, so the game may end up missing from your collection.

momrom picks the best version **among the files you actually have**, and tells you clearly how each game turned out:

| | Meaning | Copied? |
|---|---|---|
| 🟢 | You have the best version for your preferences | Yes |
| 🟡 | You have a version you allow, but a better one is missing | Yes, the best one you have |
| 🟠 | You only have versions you filtered out, such as a region you didn't pick or a beta | No |
| 🔴 | You don't have this game at all | — |

Games you would never want (only in regions you didn't pick, or only as betas and the like) are not counted as missing.

## How it works

```sh
# One copy per game, picked from what you have:
momrom 1g1r --dat ~/dats --regions Europe,USA,World --languages Sv,En ~/messy-roms ~/collection

# Or keep every verified file, just cleaned up and properly named:
momrom clean --dat ~/dats ~/messy-roms ~/clean-roms
```

- **Identifies files by checksum**, not by filename, inside zip and 7z archives too.
- **Uses No-Intro Parent/Clone DATs.** You download them yourself from No-Intro. momrom tells you which ones you need.
- **Opinionated, with few options.** Demos, betas, prototypes and the like are left out unless you ask for them with `--include`.
- **You say which regions and languages you want, best first.** `1g1r` has no hidden defaults for them: `--regions Europe,USA,World --languages Sv,En` keeps only those releases, prefers European ones, and among several European versions picks the one in Swedish, then English.
- **`clean` keeps everything by default.** Every region and language is copied; `--regions` and `--languages` only filter, they don't rank. Demos, betas and the like are still left out unless you `--include` them.
- **Supported systems (first version):** NES, SNES, Mega Drive, Game Boy, Game Boy Color, Game Boy Advance and Nintendo 64.

## How momrom treats your files

- Your original files are **never** modified, moved or deleted.
- File contents are never altered. Copies are byte-for-byte identical.
- Copies keep their own format. A headered NES file stays a `.nes`, an interleaved Mega Drive file stays an `.smd`, and a byte-swapped Nintendo 64 file stays a `.v64`. momrom recognizes them by checksum anyway, but never converts them.
- Files found in zip and 7z archives are unpacked, so each copy is the plain ROM.
- momrom only writes copies, and only into an **empty or new** output folder.
- Copies are plain files: no hard links, symlinks or moves, so your collection keeps working even if you delete the originals.
- There is no sync or update mode. momrom never changes a folder that already has files in it. To get a different result, run it again into a new folder.
- The only thing momrom writes outside the output folder is a checksum cache, so the next run doesn't have to read every file again. It lives in your user cache folder (for example `~/.cache/momrom`), and `--no-cache` turns it off.
- `--dry-run` shows what would happen without writing anything to the output folder.

## What momrom does not do

- momrom never connects to the internet.
- momrom never downloads, links to or bundles ROMs, BIOS files or DAT files. You bring your own files and your own DATs.

## How it relates to other tools

[igir](https://github.com/emmercm/igir) and [Retool](https://github.com/unexpectedpanda/retool) are excellent, powerful tools, and momrom owes a lot to the ideas behind them. If you want fine-grained control over every rule, use them.

momrom makes two different choices:

1. **The selection is based on your files, not the DAT.** A game you own is never dropped just because a version you don't have ranks higher.
2. **Opinionated defaults.** There are few knobs and a sensible default ranking (originals before re-releases, then your regions) that you can reorder with `--priority`. The traffic-light summary tells you what is missing.

## Building from source

```sh
cargo build --release
./target/release/momrom --help
```

Requires Rust 1.95 or newer.

## License

[Mozilla Public License 2.0](LICENSE).
