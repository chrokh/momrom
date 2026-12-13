<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/momrom-dark.svg">
    <img src="assets/momrom.svg" width="160" alt="momrom logo: four game cartridges fanned out, red, orange, yellow and a green one with a check mark in front">
  </picture>
</p>

# momrom

**Sort your ROMs and build a clean 1G1R collection from the files you actually have.**

## The problem

You have a messy folder of ROMs: loose files, zips, 7z and rar archives and duplicates collected over the years, with names like `plumber3 (fixed).nes` and `space_game_final.zip`. momrom helps with two things.

### Clean up everything you have

You want to keep every game, just tidy: each file checked against the DAT file (the official list of known dumps), unpacked, named properly and sorted by system, without duplicates. `momrom clean` does that. With `--copy-leftovers`, everything it can't place goes to its own folder too, so you can delete the messy folder afterwards without losing anything.

### One good copy of each game

You want a smaller collection with *one good copy of each game* ("1G1R", One Game One ROM).

Say you prefer European releases, then American ones. Most tools pick the "best" version by looking at the DAT file. The DAT says the European release is best, but you only have the American one, so the game may end up missing from your collection.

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
# Keep every verified file, just cleaned up and properly named:
momrom clean --dat ~/dats ~/messy-roms ~/clean-roms

# Or one copy per game, picked from what you have:
momrom 1g1r --dat ~/dats --regions Europe,USA,World --languages Sv,En ~/messy-roms ~/collection
```

- **Identifies files by checksum**, not by filename, inside zip, 7z and rar archives and compressed disc images (CHD, ECM, CSO, ZSO) too.
- **Uses No-Intro Parent/Clone DATs for cartridges and Redump DATs for discs.** You download them yourself. momrom tells you which ones you need.
- **Opinionated, with few options.** Demos, betas, prototypes and the like are left out unless you ask for them with `--include`.
- **You say which regions and languages you want, best first.** `1g1r` has no hidden defaults for them: `--regions Europe,USA,World --languages Sv,En` keeps only those releases, prefers European ones, and among several European versions picks the one in Swedish, then English.
- **`clean` keeps everything by default.** Every region and language is copied; `--regions` and `--languages` only filter, they don't rank. Demos, betas and the like are still left out unless you `--include` them.
- **`clean --copy-leftovers` leaves nothing behind.** Everything that doesn't go into the collection is copied to its own `leftovers/` folder, so afterwards you can delete your messy folder.
- **Supported systems:** 64 of them, every system on [Batocera's list](https://wiki.batocera.org/systems) that came out in 2004 or earlier, has a No-Intro or Redump DAT, and whose files momrom can read and check as they are. Cartridges: NES, SNES, Mega Drive, Master System, Game Gear, SG-1000, 32X, PC Engine, SuperGrafx, Game Boy, Game Boy Color, Game Boy Advance, Nintendo 64, 64DD, Nintendo DS, Virtual Boy, Pokémon Mini, Neo Geo Pocket (Color), WonderSwan (Color), Atari 2600, 5200 and Jaguar, ColecoVision, Intellivision, Vectrex, Odyssey², Videopac+, Supervision, Channel F, Astrocade, VC 4000, Adventure Vision, CreatiVision, Arcadia 2001, PV-1000, Super Cassette Vision, Game Pocket Computer, Pico, Super A'can, Loopy, Satellaview, Sufami Turbo, V.Smile, Game.com, Gamate, Game Master, Mega Duck and GP32. Discs: PlayStation, PlayStation 2, PSP, Mega-CD, Saturn, PC Engine CD, PC-FX, Neo Geo CD, 3DO, Amiga CD32, Amiga CDTV, CD-i, Jaguar CD and GameCube. Newer systems are left out on purpose: their games are encrypted, and momrom never deals with keys.

## Getting started

1. **Install momrom.** Download the archive for your computer from the [releases page](https://github.com/chrokh/momrom/releases), unpack it, and put `momrom` somewhere on your `PATH`. Or [build it from source](#building-from-source).
   - On macOS the binary is not signed, so the first run is blocked. Run `xattr -d com.apple.quarantine momrom` once, or allow it under System Settings → Privacy & Security.
2. **Get the DATs.** momrom needs a DAT for each system: a list of every known game with its checksums. Cartridge systems use No-Intro's Parent/Clone XML DATs, disc-based systems (PlayStation, Saturn, GameCube and the others on discs) use Redump's. You download them yourself, and momrom helps: run it without `--dat`, and the first time it looks at the names in your folder (and, for disc images with a file type many systems share such as `.bin` and `.iso`, at their first sectors), tells you which systems it found, and offers to open their download pages and a folder for the DATs, `dats` next to your ROM folder (`~/roms` gets `~/dats`; it asks first, and you can pick another). No-Intro's daily pack has every cartridge DAT in one zip (choose the type "P/C", then Request and Download); on Redump's page you download the DAT for each disc-based system. Drop the files in the folder, zipped as they are, and press Enter. Later, if files momrom did not recognize look like games for a system you have no DAT for (by their names, e.g. `.sg` or a `psx/` folder, or by their content, e.g. a disc's volume header), it says so and offers the pages again. It keeps apart what it knows (a file type only one system uses, or content only one system has) from what it guesses (a folder name), and for disc images it can't place, it reminds you of the disc-based systems you may want DATs for. This only decides which DATs it suggests; a file is still recognized only by its checksum. For NES, Nintendo 64 and Nintendo DS, No-Intro has more than one DAT, and momrom takes any of them; the daily pack picks the best by itself. For NES the headerless one is best: with the headered one, only files that have a header are recognized. For Nintendo DS, the decrypted DAT recognizes decrypted files (the usual kind) and the encrypted DAT encrypted ones. momrom never decrypts anything, so it can't turn one kind into the other, but if you have both kinds, use both DATs: momrom reads them together (also from the daily pack) and copies one file per game. If you pick the wrong one, momrom tells you which one it needs. You can also keep DATs in a folder of your own and pass it with `--dat ~/dats`.
3. **Try a dry run.** Add `--dry-run` to see what would happen without copying anything:

   ```sh
   momrom 1g1r --regions Europe,USA,World --languages En --dry-run ~/messy-roms ~/collection
   ```

   If you leave out `--regions` or `--languages`, momrom lists every region and language in your DATs, so you can pick.

   The first run reads every file that could be a game in your DATs, which can take a while for a big collection. (Files that can't be, judged by their size, or by the checksum stored in the zip, 7z or rar, are skipped without being read.) momrom remembers the checksums, so later runs only read files that are new or changed and are much faster. A dry run counts too, so the real run after it is quick.
4. **Run it for real** by dropping `--dry-run`. Run `momrom 1g1r --help` for every option.

## What you get

```
collection/
├── roms/snes/Space Station (Japan, USA).sfc
├── roms/gba/...
├── roms/psx/Quest (Europe).m3u
├── roms/psx/Quest (Europe)/Quest (Europe) (Disc 1).cue, .bin, ...
├── roms/psp/Quest (Europe).iso
├── bios/gba_bios.bin, scph5501.bin, ...
├── leftovers/        clean --copy-leftovers only: everything else, with its original folders
├── momrom-games.csv
├── momrom-files.csv
└── momrom-incomplete.csv
```

`roms/` and `bios/` match the folders of handhelds such as Knulli.

## BIOS files

Some systems need a BIOS file, and emulators look for it in one `bios/` folder under a fixed name, such as `gba_bios.bin` for the Game Boy Advance or `scph5501.bin` for the PlayStation. These are the names libretro's cores (RetroArch) use, and front ends such as Batocera, Knulli, Recalbox and ROCKNIX use them too.

momrom recognizes BIOS files in your folder by their checksum, like games, whatever they are called. It then copies each one under the name emulators look for. The DATs list more BIOS files than any emulator asks for (cheat cartridges, boot ROMs of rare add-ons, ...), and those don't go in `bios/`: `momrom-files.csv` lists them as `no standard name`, and `clean --copy-leftovers` puts them in `leftovers/`.

For PlayStation BIOS files, add Redump's BIOS DAT (`Sony - PlayStation - BIOS Images`) next to the main one. momrom reads it along with the main DAT.

## A handful of games for a handheld

Sometimes you don't want the whole library, just the 30 games you will actually play on the go. Write them in a text file, one title per line, and give it to `1g1r` with `--games`:

```text
# handheld.txt
Quest
The Legend of Rocks
snes/Ball Game
```

```sh
momrom 1g1r --dat ~/dats --regions Europe,USA,World --languages Sv,En --games handheld.txt ~/roms ~/handheld
```

momrom picks the best version of each game among your files, exactly as without a list, and leaves everything else out. The reports only list the games on your list, so a game you don't have shows up as `not found`.

- **Write the title without tags.** Case, punctuation and an article written first or last (`The Legend of Rocks`, `Legend of Rocks, The`) don't matter, and `Quest (USA)` works too. A version sold under another title, such as a Japanese one, counts as the same game.
- **Whole titles only.** `Quest` never picks `Quest Collection` or `2 Games in 1 - Quest + Ball Game`: those are games of their own, and come along only if you write their title.
- **A system is optional.** A line without one picks the game on every system you have a DAT for. `snes/Ball Game` picks only the SNES one. momrom knows each system by its folder name (`snes`), its DAT name, and common names such as `Super Nintendo`, `Genesis` or `PS1`.
- **Typos stop the run, with suggestions,** before your files are read. momrom never guesses, and it never changes your list.
- **BIOS files still come along**, so the handheld has what its games need.
- **Adding games later is easy.** Add lines and run the same command into the same folder: only the new games are copied. Removing a line makes the run stop, since momrom never deletes anything; use a new folder then.

## Disc games

PlayStation games come as a `.cue` sheet and one or more `.bin` tracks per disc, and a game can have several discs. momrom treats them a little differently from cartridges:

- **Every file is needed.** A disc with a track missing can't be played, so it is left out (and listed as `incomplete`) unless you add `--include incomplete`. `1g1r` always prefers a complete version.
- **Each game gets its own folder**, and a game on several discs also gets a playlist (`.m3u`), so it shows up once in Knulli and can switch discs.
- **Missing or renamed cue sheets are fine.** A cue sheet only lists the track files by name, so momrom writes Redump's cue sheet itself, but only if it matches the checksum in the DAT exactly.
- **CHD files work as they are.** momrom reads the tracks inside a `.chd` and checks each against the DAT. A disc found as a CHD is copied as that one file, with no cue sheet, since the CHD holds everything the emulator needs.
- **ECM files are unpacked.** A `.bin.ecm` is a track with its error correction data stripped out to save space. No emulator can read it, so momrom rebuilds the original `.bin`, checks it against the DAT and copies that. You no longer need to run `unecm` first.
- **`.sbi` files come along.** Some European games need a small `.sbi` file next to the disc, with the same name. If yours has the same name as the disc's files, momrom copies it with the disc, under the new name.
- **PSP games are one `.iso` each.** They go straight into `roms/psp/`, with no folder of their own and no playlist, since PPSSPP reads the `.iso` directly. Compressed images work too: a `.cso` or a `.chd` is checked against the DAT by the `.iso` inside it and copied as it is, since PPSSPP reads both. A `.zso` is unpacked to the `.iso`, since not every front end reads it.
- **Groups come from the names.** Redump DATs don't say which releases are the same game, so momrom groups them by title, ignoring regions, languages, revisions and the like (`group` in the reports). A game sold under different titles in different regions counts as two games.

`clean --copy-leftovers` puts every file in `leftovers/` whose content isn't in the collection: unknown files, files that couldn't be read, and versions you filtered out (betas, other regions). Archives are unpacked, and only what isn't already in `roms/` or `bios/` is copied. The run ends with "Every input file is now in the output." `1g1r` builds a curated collection, so it has no `leftovers/`.

## Reports

The terminal only shows a summary. A real run also writes three spreadsheets (CSV files) into the output folder, so you can see exactly what happened:

- **`momrom-games.csv`** lists every game in your DATs: whether it was copied, which file it came from, and where it went. In `1g1r` the status is the traffic light spelled out, so you can filter for `not found` to see what you are missing.
- **`momrom-files.csv`** lists every file you gave momrom: `taken` into the collection or `skipped`, why (a duplicate, a beta, a worse region, not in your DATs, ...), and where it went, `leftovers/` included.
- **`momrom-incomplete.csv`** lists, for every disc game you have only part of, each file that is missing, with its size and CRC32 from the DAT, so you know what to look for, and why: `not found` (nothing with that name or content), `differs` (you have a file with that name, but it is another dump) or `cue sheet not written` (all you lack is Redump's own cue sheet, which momrom cannot write for this disc).

Every cell holds one value, so the files sort and filter well in any spreadsheet program.

## How momrom treats your files

- **momrom rescues what it can prove.** It recognizes your files whatever their name, archive, copier header, byte order or compression, and whichever of No-Intro's DAT variants you have, as long as the checksum proves which ROM a file is. Anything it has to write itself (a cue sheet, a decoded ECM or ZSO image) must match the DAT byte for byte. When it cannot prove something, it doesn't guess: it tells you, and leaves the file out.
- **momrom never gets around copy protection.** It doesn't decrypt anything, not even with keys or BIOS files you have. An encrypted file is recognized as it is, against a DAT of encrypted files, and copied unchanged.
- Your original files are **never** modified, moved or deleted.
- File contents are never altered. Copies are byte-for-byte identical.
- Copies keep their own format. A headered NES file stays a `.nes`, an interleaved Mega Drive file stays an `.smd`, a byte-swapped Nintendo 64 file stays a `.v64`, and a CHD or CSO stays a CHD or CSO. momrom recognizes them by checksum anyway, but never converts them. The exceptions are ECM, which no emulator reads, and ZSO, which not every front end reads: momrom writes the decoded image, and only if it matches the DAT.
- Files found in zip, 7z and rar archives are unpacked, so each copy is the plain ROM.
- momrom only writes copies, into a new or empty output folder, or one where it can pick up an earlier run (see below). The only files it writes itself are the reports, playlists for games on several discs, and cue sheets and decoded ECM and ZSO images that match the DAT byte for byte.
- Copies are plain files: no hard links, symlinks or moves, so your collection keeps working even if you delete the originals.
- **A run that stopped can be continued.** If the disk filled up or your laptop went to sleep, run the same command again into the same folder. Before writing anything, momrom works out what the whole run would write and compares it with what is in the folder. Files that are already there with exactly the right content are kept, and only the rest is copied. The same works after you add files to the input. The reports then cover everything, as if the run had never stopped.
- If anything in the folder doesn't fit, momrom stops before writing and lists what doesn't fit. That could be a file from somewhere else, a copy cut short, or a file this run would not write (say, after changing `--regions`). momrom never overwrites or deletes a file to make room. Its own reports are the only files it replaces.
- There is no sync mode. To get a different result, such as other regions first, run it into a new folder.
- The only thing momrom writes outside the output folder is a checksum cache, so the next run doesn't have to read every file again. It lives in your user cache folder (for example `~/.cache/momrom`), and `--no-cache` turns it off.
- `--dry-run` shows what would happen without writing anything to the output folder.

## What momrom does not do

- momrom never connects to the internet.
- momrom never downloads, links to or bundles ROMs, BIOS files or DAT files. You bring your own files and your own DATs. It can open the DAT download pages for you, but the download is yours, and it never looks in your download folder.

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
