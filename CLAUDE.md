# CLAUDE.md

Guidance for working in this repository. Read it in full before changing anything.

## What momrom is

momrom builds **1G1R (One Game, One ROM) collections from the files the user actually has**.

Existing tools (igir, Retool, ClrMamePro, RomVault, RomSieve) are technical, and most of them apply 1G1R rules to the DAT instead of to the user's files. If the user prefers Europe over USA but only has the USA version, those tools may leave the game out. momrom picks the best version *among the files found*, and reports every game with a traffic light.

- An open-source engine, `momrom-core`, a Rust library, plus a thin CLI, `momrom-cli`, which builds the binary `momrom`. License: MPL-2.0.
- Keep the library API usable from other front ends: return structured results, and never print from `momrom-core`.

### Principle: rescue what can be proven

momrom takes the user's files as they are and recognizes everything it can **prove** is a ROM from the DAT: under any name, in an archive, with a copier header, interleaved (`.smd`), in another byte order, as a CHD or ECM, and against any form of the DAT (issue #21). The proof is always the checksum (SHA1 where the DAT has one), never a name or a guess. Where something has to be produced (cue sheets, decoded ECM images), momrom only writes it if the result is byte-identical to what the DAT lists. When the evidence is ambiguous, momrom does not guess: it reports the file and leaves it out, so a mistake never costs the user data or puts a wrong file in the collection. New features should follow this: widen what can be recognized when it can be proven, and say clearly what could not.

## Hard rules

### Safety
- **Never modify input files.** No moves, renames, deletes or in-place edits, by default or otherwise.
- **Never alter file contents.** Copier headers (SNES 512 bytes, NES iNES 16 bytes) are skipped when *hashing*, but the copy is byte-identical to the source.
- Output is **always plain copies**: no hard links, no symlinks, no moves. The only files momrom writes itself are the reports, playlists (`.m3u`), cue sheets whose checksum matches the DAT (see Discs) and images decoded from ECM files, which are checked against the DAT too. momrom never writes a file that stands for a ROM unless it is byte-identical to what the DAT lists. Copies are streamed, never held in memory whole (a disc image can be 700 MB): each is hashed while it is written and checked against the size, CRC32 and SHA1 from the scan when it is done, and a copy that does not match, or fails part-way, is removed again. That removal of a file momrom just created is the only delete momrom ever does.
- The output folder must be **empty, not exist, or fit the run** (issue #35). Running the same command again into the same folder continues it: an interrupted run, or a finished one after files were added to the input. This is not a sync: nothing is ever replaced or deleted.
  - Once the plan is made, and **before anything is written**, also with `--dry-run`, `output::check_output` compares the plan with the folder. Every planned file must be missing, or already there with exactly the planned content (size, CRC32 and SHA1 for copies; the bytes for cue sheets and playlists; the source's content for leftovers and `.sbi` files). Nothing else may be there. Anything that does not fit (`not part of this run`, `differs from the file this run would write`, `not a regular file`) stops the run before writing, with the whole list and a clear message ("momrom never overwrites or deletes files; choose a new folder, or move them out of this one"). A copy cut short by a power cut is such a file; the user removes it.
  - Files that are already there are left as they are and count as copied, so the reports describe the whole plan: running the same command again gives the same folder and the same reports (idempotent). Files are hashed on all cores, with a progress line.
  - momrom's reports are the **only** files it replaces: they are written under a temporary name (`momrom-games.csv.part`) and then renamed over the old ones.
  - `write` checks again that the folder holds nothing but what `check_output` found (names only), so it never writes into a folder that was not checked.
  - **OS clutter** is ignored anywhere in the folder: `.DS_Store`, `Thumbs.db`, `desktop.ini` (matched case-insensitively) and macOS `._*` files. momrom leaves them untouched and writes next to them.
  - A folder that does not exist is created. A path that is a file is refused before reading DATs.
- The output folder must **not be inside the input folder, and the input folder must not be inside the output folder**. Otherwise a later run would scan its own copies. Compare canonicalized paths and abort before doing any work.
- **No sync mode.** momrom never deletes or replaces files in an existing output folder, even when a new priority order would pick a different file: the old file then does not fit the plan, and the run stops. To change the result, run again into a new or empty folder. This was decided because deleting files safely would need a manifest of what momrom wrote, and mistakes would destroy user data (compare `rsync --delete` accidents). See issue #4 for the parked idea.
- `--dry-run` writes nothing in the output folder. (It may update the checksum cache, which lives outside it.)
- **Disk space:** before copying, also with `--dry-run`, momrom compares the room the copies need with what is free on the output's disk (`output::space`, via `fs4`). A real run that would not fit stops before writing anything; a dry run says a real run would stop. On macOS the free space leaves out "purgeable" space, which Finder counts as available but the system may not free in time. Files an earlier run already wrote are not counted. If the disk still fills up while copying, `write` stops at the first copy that does not fit (`disk full`), removes that copy, and returns an error instead of trying every remaining file; running the same command again continues.

### Legal
- momrom must **never download, link to, or bundle** ROMs, BIOS files or DATs.
- The user downloads DATs themselves. momrom may tell them exactly which DAT they need and link to **No-Intro's or Redump's DAT download page**, but must not fetch it.
- **No DATs, ROMs, BIOS files, clone lists or other third-party metadata in the repo**, not even in tests. Test data is synthetic, generated by the tests.

### Licensing
- `momrom-core` and `momrom-cli` are MPL-2.0.
- **No GPL, LGPL or AGPL dependencies.** `cargo-deny` (see `deny.toml`) enforces this in CI. Only add a license to the allow list if it is permissive or MPL-2.0.
- Prefer pure-Rust dependencies, and avoid C dependencies where a reasonable Rust alternative exists.

## Product decisions (v0.1)

- **Systems:** NES, SNES, Mega Drive, Game Boy, Game Boy Color, Game Boy Advance, Nintendo 64, and the disc-based PlayStation.
- **DATs:** cartridge systems take **only No-Intro Parent/Clone XML**; disc-based systems take **only Redump DATs** (No-Intro does not dump discs). A DAT from the wrong group for its system is rejected with a link to the right download page. Reject anything else, including DATs without `cloneofid`/`cloneof` information, with a clear message telling the user which DAT to download. Grouping comes from the DAT alone, and we trust it to be correct. No Retool clone lists. Opinionated: we only accept DATs we know contain everything we need.
  - No-Intro publishes NES and Nintendo 64 in more than one **form** (issue #21), and momrom takes **any of them** (`dat::DatForm`), since it recognizes files in every form. At most one DAT per system, so two forms of one system are refused like any two DATs for a system ("Keep only one of them").
    - NES: **headerless** (`Plain`) or **headered** (`Headered`, checksums include the iNES header). With the headered DAT only files with a header can match (their own hashes); the terminal says so, and that the headerless DAT recognizes both.
    - Nintendo 64: **BigEndian** (`Plain`) or **ByteSwapped** (checksums of `.v64` data). Every Nintendo 64 file is also hashed in byte-swapped order (`HeaderKind::N64AsByteSwapped`; a `.v64` file's own hashes already are), so any byte order matches either DAT. The 64DD DAT is a separate, unsupported system.
  - Redump DATs have no parent/clone information, so the groups are **inferred from the names**, like igir does (own rules, no code from igir, which is GPL): versions are one game when their names are the same without the tags momrom recognizes (regions, languages, revisions, types, re-release markers such as `(Greatest Hits)`, `(EDC)`, discs). A tag momrom does not know keeps versions apart, so a mistake copies a game too many rather than losing one. The group's name is that shared title. No Retool clone lists.
- **Input:** loose files, zip, 7z and rar, and for disc images CHD and ECM.
  - **rar** (every version, RAR 1.3 to RAR 7, also solid): read with the pure-Rust `rars` crate (Apache-2.0), with `default-features = false`, so no RAR writer, decryption or threads are built in. unRAR's own code is not used: its license is not open source. Whether `rars` was written without unRAR's source is not documented; this is tracked in an issue, and the fallback is `rar-reader` (BSD-2, a port of libarchive). The archive is decoded in one pass on a thread of its own and handed over in chunks, so a solid archive is not decoded once per entry. An entry counts only once `rars` has checked its checksum and it has the size the headers state; truncated archives and damaged headers are reported. Dictionaries above 1 GiB (RAR 7 allows 64 GiB) are refused. Multi-volume archives, encrypted archives and links inside archives are not read.
  - **CHD** (`.chd`, a whole disc compressed with MAME's format): each track is decompressed and hashed as the `.bin` file Redump lists, and becomes an entry of the CHD (`game.chd › Track 01.bin`). The layout comes from the CHD's track metadata: tracks are padded to 4 frames, `FRAMES` includes a pregap stored in the file (`PGTYPE:V...`), and audio is stored byte-swapped. A disc whose tracks all come from one CHD needs no cue sheet, and the CHD is copied whole (see Output). Track hashes were checked against files that `chdman createcd` was given. CHDs that need a parent CHD, GD-ROMs and damaged files are reported and skipped; a panic in the decoder is caught.
  - **ECM** (`.bin.ecm`, a disc image with its sync and error codes left out): decoded while scanning, written from the format's description (the ECM tools are GPL), and hashed as the image. A copy is the decoded image, checked against the DAT like any copy, since emulators cannot read ECM. ECM inside zip, 7z or rar works too.
  - Folders are walked recursively in a stable (sorted) order. Linked folders are not followed. Archives inside archives are not opened.
  - OS clutter (`.DS_Store`, `Thumbs.db`, `desktop.ini`, macOS `._*` files) is skipped silently.
  - Files that cannot be read (damaged or password-protected archives, I/O errors) are reported and skipped; the scan goes on.
  - The folder is walked first, then files on disk are read in parallel, one thread per CPU core. Results are always returned in walk order.
- **Identification:** CRC32 and SHA1 computed in a single read. A file is *verified* when SHA1 matches (or CRC32 + size if the DAT has no SHA1). Matching CRC32 and size alone is not enough when the DAT has a SHA1.
  - **Fast path, like igir:** the DATs are read before scanning. Files that cannot match anything are not read: archive entries are judged by the size and CRC32 stored in the zip/7z directory or the rar headers (nothing is decompressed), loose files by size, CHD tracks by the sizes in the CHD's metadata (a CHD with no possible match is not decompressed). ECM files are always read, since their size says nothing about the image. Sizes that could hide a copier header (`.smd` included) are judged by the size without it. Archive entries with the size of a Nintendo 64 ROM are always read, because a file in another byte order has another CRC32. A 7z with no possible match is not decompressed at all; otherwise the whole 7z is decompressed (solid blocks), but only candidates are hashed. A rar is read the same way: entries that cannot match are skipped without decoding, except in a solid rar, where they are decoded (the entries after them need them) but not hashed. Skipped files are reported as not recognized.
  - One file can verify the same ROM in several games or DATs, and is then used for each.
- **Headers:** SNES copier headers (size % 1024 == 512) and NES iNES headers (`NES\x1A`) are detected, and such files are hashed both with and without the header, so matching can use either. The copy is unchanged.
- **Mega Drive `.smd`** (interleaved, issue #2): a 512-byte header with `0xAA 0xBB` at offset 8, then 16 KiB blocks with the odd bytes in the first half and the even bytes in the second. Such files are also hashed with the header skipped and the blocks de-interleaved in memory, so they match the DAT. The copy is the unchanged `.smd`, named after the DAT entry with the extension `.smd`. SNES copier headers can carry the same marker, so a file that fits both rules gets both headerless hashes, and the DATs decide.
- **Nintendo 64 byte orders:** the first four bytes tell the order: `80 37 12 40` is big-endian (`.z64`, as in the DAT), `37 80 40 12` byte-swapped (`.v64`) and `40 12 37 80` little-endian (`.n64`). Swapped and little-endian files are also hashed after putting them in big-endian order in memory, and big-endian and little-endian files in byte-swapped order, for the ByteSwapped DAT. The copy is unchanged and its extension follows its byte order (`.z64`, `.v64`, `.n64`, from `scan::n64_order`), which Knulli supports, whatever the DAT's names say.
- **Discs** (issue #19): in a Redump DAT each disc is its own `<game>` (`Quest (USA) (Disc 1)`); momrom joins the discs of a version into one game (`Quest (USA)`), in disc order. The files of a disc (a `.cue` and its `.bin` tracks, or one `.iso`) are **parts**: every one is needed, on every disc.
  - A disc counts as **found only if its data track was**: its first file that is not a cue sheet, in DAT order. Audio tracks are often byte-identical on many discs (every version of a game, a standard warning track on hundreds of discs), so one such track would otherwise make every disc that has it look found but incomplete. A file that only verifies tracks of discs that were not found is reported as `data track missing`, and `clean --copy-leftovers` puts it in `leftovers/` (`MatchReport::without_data_track`).
  - A version with a part missing is **incomplete**. It is filtered out like an excluded type (`incomplete` in reports, orange in `1g1r`) unless `--include incomplete`, in both commands. With it, `1g1r` always ranks a complete version above an incomplete one, whatever `--priority` says, and a chosen incomplete version is yellow.
  - **Cue sheets momrom writes:** when the user has no cue sheet that matches the DAT (e.g. renamed tracks), momrom writes Redump's layout itself, trying the data track mode, audio pregaps and line endings, and keeps only a cue sheet whose checksum matches the DAT (`dat::cue`). Discs whose cue sheets hold anything else need the user's own copy. A cue sheet is only written for a disc with at least one file found.
  - **`.sbi` files** (LibCrypt protection data) are not in the DATs, but emulators need them next to the disc under its name. A `.sbi` with the same name (and folder or archive) as a file of a copied disc follows it, unchanged, as `<disc name>.sbi` (`follows disc`).
- **Several ROMs in one cartridge game are variants, not parts.** In the cartridge DATs we support, a `<game>` with more than one ROM lists alternatives, e.g. `Ball Game (USA)` with and without its EXP chip. Any one of them is the whole game, so a game is found as soon as one ROM is; the others are reported as variants not found. `clean` copies every found variant, side by side, with no game folder. `1g1r` copies only one: the first found variant in DAT order (the others are `other ROM copied`, `first ROM in DAT preferred`). This differs from igir, which treats the ROMs of a game as parts and needs all of them. Discs are parts (see Discs).
- **BIOS** entries (`isbios`) are their own category (issue #24). They skip 1G1R selection. Emulators look for BIOS files in one flat folder under fixed names, libretro's (`gba_bios.bin`, `scph5501.bin`), which Batocera, Knulli, Recalbox and others use too, so a verified BIOS is copied as `bios/<standard name>`, in both commands. The names come from a table momrom keeps itself (`output::bios`), keyed by the DAT entry's exact name, from the cores' documentation: no names or checksums copied from other projects' lists. The content is verified against the DAT like any copy. A BIOS entry with no standard name (cheat cartridges, rare add-ons) is not copied: no emulator looks for it. It is left out as `no standard name`, and `clean --copy-leftovers` puts it in `leftovers/`.
  - Redump keeps a system's BIOS files in a DAT of their own (`Sony - PlayStation - BIOS Images`), in ClrMamePro's text format rather than XML (`dat::cmp` reads it). It is read along with the system's main DAT, and its entries are BIOS entries. Its entry names are short (`ps-30a`: version 3.0, America); the table maps them to the console model names (`scph5501.bin`).
- **Duplicates:** pick one source deterministically (an exact file before one with a copier header or in ECM, then loose before archived (a CHD counts as archived), then shortest path, then path order), and list the others.
- **Leftovers go to `leftovers/` with `clean --copy-leftovers`** (issue #15). It is opt-in, so copying arbitrary files from the input is something the user asks for. `clean`'s purpose is that the user can delete the input folder afterwards; `1g1r` builds a curated collection and never copies leftovers.
  - `clean --copy-leftovers` copies every input file whose content is not in the output: not recognized, could not be read, or filtered out. Duplicates don't go, since their content is in the output. The run then says so ("Every input file is now in the output."). Without the flag, `clean` says how many files are not in the output, and that running the same command again with `--copy-leftovers` would add them (the folder fits that run, see Safety).
  - Each file keeps its path relative to the input. Archives are unpacked, and only the entries not in the output are copied (a CHD is never unpacked: one that is not in the output is copied whole), into a folder named after the archive (`sub/mix.zip` → `leftovers/sub/mix/`); if that name is taken in the input or by another archive with the same stem, the full archive name is used (`leftovers/sub/mix.zip/`). Entry names that are not plain paths (`../`) are skipped and reported. An archive that could not be read completely is copied whole, as it is.
  - These are not ROMs, so they are streamed and not checked against hashes. Same rules otherwise: new plain files, never overwrite.
  - The input may hold hostile files, so: only regular files are read or copied (pipes, devices and sockets are reported as `not a regular file`, since reading one can block or never end); a copy stops at the size the scan saw or the archive states (`larger than expected`), so a small archive can never fill the disk; names Windows reserves (`CON`, `NUL`, `COM1`, ...) are unsafe names.
- **Checksum cache** (issue #1): `checksums.bin` in the platform cache folder (`$XDG_CACHE_HOME/momrom` or `~/.cache/momrom`, macOS `~/Library/Caches/momrom`, Windows `%LOCALAPPDATA%\momrom`). Keyed by absolute path and a stamp: size and mtime, plus ctime, inode and device on Unix. Any change means the file is read again. Archives store all entries; if an entry that was skipped becomes a candidate, the archive is read again. Files with problems are not cached; files under the scanned folder that are gone are forgotten. Saved every 30 seconds while scanning, so an interrupted scan keeps what it read, and again when the scan is done. Saved atomically; a damaged cache is ignored. Copies are still checked against size, CRC32 and SHA1, so a stale cache can never produce a wrong copy. `--no-cache` turns it off.

### Commands
```
momrom 1g1r  --dat <file|dir> --regions Europe,USA,World  --languages Sv,En  [--include beta,demo] [--priority region] [--games <file>] [--dry-run] [--no-cache] [--verbose] <in> <out>
momrom clean --dat <file|dir> [--regions ...]              [--languages ...]  [--include ...]       [--dry-run] [--no-cache] [--copy-leftovers] [--verbose] <in> <out>
```
- Flags only, with no config file. (The game list of `--games` is input, like the DATs, not settings.)
- Both commands use the same default exclusions: Demo, Sample, Kiosk, Promo, Beta, Proto, Program, Test, Enhancement Chip, Unofficial and Incomplete (discs with a part missing). `--include` turns them back on. Name-tag variants map onto these: `Auto Demo`, `Tech Demo`, `Trade Demo` and `Taikenban`, `Trial Version`, `Trial Edition`, `Otameshi-ban` and `Yokokuban` (Japanese trial and preview versions) are Demo, `Shotenban` and `Tentou Jitsuenban` (shop versions) are Kiosk, `Possible Proto` and `Debug` are Proto, and `(Pirate)` is Unofficial.
- **The word "pirate" never appears in the interface.** Pirate copies are called *unofficial* (`--include unofficial`), following igir, which only filters them under an umbrella term.
- `(Unl)`, unlicensed games that were sold in stores, are **included** by default. igir also treats them as real releases.
- `(Aftermarket)`, games made after the console's commercial life (homebrew, often sold on new cartridges), are **included** by default, like igir. There is no flag to exclude them in v0.1.
- **Re-releases** are versions of the same game, not a separate type. They include `(Virtual Console)`, `(Switch Online)`, `(Evercade)`, `(Classic Mini)`, ROMs taken from collections (`... Collection`) and similar, from a fixed list in `dat::tags`. They are ranked below original releases (see Selection).
- `--regions` is both an **allow-list and a priority order** in `1g1r`, and **required** there: which regions come first is personal (a Swedish user wants Europe before USA), so there is no default to guess wrong. Without it (or without `--languages`), `1g1r` stops after reading the DATs and before scanning, with an example and every region (and language) in the user's DATs. Unknown regions and languages are also caught before scanning. In `clean` it is an optional filter that is off by default.
- `--languages` (issue #3) works like `--regions`: in `1g1r` it is **required** and both an **allow-list and a priority order**, because one region often has several versions in different languages (`(Europe) (En,Fr,De)`, `(Europe) (Fr,De)`). In `clean` it is an optional filter that is off by default. A version passes if any of its languages is listed. The `languages` criterion compares the listed languages a version has, best first, one by one: the best listed language decides, and if that is the same, the next one does (with `Sv,En,De`, `(Sv,En)` beats `(Sv,De)`, which beats `(Sv)`). Unlisted languages never count, so `(Sv)` and `(Sv,Fr,De)` rank the same. Versions with no listed or an unknown language come last. Without language tags, the language comes from the region with a fixed table in `select` (USA, Europe, World, UK and Australia are En, Japan is Ja, Germany is De, ...). Regions with no single language (Canada, Belgium, Switzerland, Scandinavia, Asia, ...) give an unknown language, and such versions are never filtered out by language. Versions filtered out by language count as left out (orange). Codes are checked against the languages in the DATs, ignoring case. A base code covers its variants: `En` matches `En`, `En-GB` and `En-US`, and ranks them the same, while `En-GB` matches only `En-GB` (so `En-GB,En` puts British English first). Lists of languages shown to the user give each base code with its variants in parentheses, e.g. `En (En-GB, En-US)`.

### Selection (`1g1r`), opinionated defaults
1. Drop excluded types.
2. Drop versions with none of the listed regions, or none of the listed languages.
3. Rank by the priority order. The default is: original release before re-release, then region order, then language order, then highest revision, then good dump before bad dump, then regular dump before `(Alt)`.

Example: with only the Virtual Console version, the game is yellow (copied, but the original would be better). With the original, it is green.

Details (`select::select`):
- A version with several regions ranks by its best one, e.g. `(Japan, USA)` counts as USA.
- Versions that rank the same go to the earlier one in the group (the parent first). Such ties are noted in `momrom-files.csv` (`same rank (DAT order decided)`), so it shows how often the DAT order decides. A missing version only makes a game yellow if it ranks *strictly* higher.
- Versions whose ROMs are all `nodump` can never be found, so they never count as better.
- Groups with no allowed version at all (only betas, only regions the user did not ask for) are left out unless something was found for them (then orange). Nobody is missing a game they did not want.
- BIOS entries are not part of 1G1R; every found BIOS with a standard name is copied, as in `clean`.

- **Game list** (`1g1r --games <file>`, not `clean`): a small collection, e.g. 20 to 50 games for a handheld (`game_list`). A text file, one title per line, `#` comment lines. `system/Title` limits a line to one system; the text before the first `/` counts as a system only if momrom knows the name (folder name `snes`, DAT name, short name, or a fixed alias such as `Super Nintendo`, `Genesis`, `PS1`, ignoring case and punctuation), otherwise the whole line is the title. A line picks every group with a version whose title is the same, comparing letters and digits only, ignoring case, an English article first or last (`The X`, `X, The`) and pasted tags (`Quest (USA)`). **Never a search for part of a name**: a compilation is a group of its own and is picked only by its own title. A line without a system picks the game on every system; a line that matches several groups picks all of them (a game too many rather than one lost). Lines that match nothing, name a system without a DAT, or an unknown system stop the run before scanning, all at once, with up to three suggestions (titles a few typos away, then titles beginning the same way), and an unknown system gets the closest system name. momrom never picks a suggestion and never rewrites the list.
  - The DATs are cut down to the picked groups plus every BIOS entry (`game_list::retain`) right after the regions and languages are checked, so the fast path skips other games' files and everything after works unchanged. A picked group with no allowed version and nothing found is red, not left out (`select::select_listed`): the user asked for it. Files that match nothing are reported as `not on game list` instead of `not in DATs` (`Plan::game_list`), since they may be ROMs of other games.
  - Resume (#35) gives the right behavior by itself: adding lines and running again into the same folder copies only the new games; removing one makes the folder not fit, and the run stops.

The ranking order can be changed with `--priority` (`1g1r` only). It takes a partial list: the listed criteria come first, in the given order, and the rest keep the default order. Criteria: `original`, `region`, `languages`, `revision`, `good-dump`, `no-alt`. For example, `--priority region` ranks region above original vs. re-release. Duplicates are an error.

This is not igir's `--prefer-*`. There, each flag turns a criterion on and the order between criteria is fixed. Here all criteria are always on and the user changes the order, so the flag is named differently on purpose.

### Traffic lights (four colors)
- 🟢 **Green:** the best allowed version was found. It is copied.
- 🟡 **Yellow:** an allowed version was found, but a higher-priority one is missing. The best one we have is copied.
- 🟠 **Orange:** only filtered-out versions were found (excluded region or type). Nothing is copied.
- 🔴 **Red:** no version of the game was found.

### Output
- Layout, like Knulli's `userdata` folder, with three root folders: `<out>/roms/<system>/<DAT name>.<ext>` (uncompressed), `<out>/bios/<standard name>` (flat, see BIOS) and (`clean --copy-leftovers` only) `<out>/leftovers/...`, plus the reports in `<out>`. The copy keeps the file's own format as long as Knulli supports it, and the extension follows that format: a copy with an iNES header always gets `.nes`, even where the headerless DAT says otherwise (e.g. `.unh`), an `.smd` copy gets `.smd`, and a Nintendo 64 copy gets `.z64`, `.v64` or `.n64` by its byte order, so emulators read it correctly. System folders use Knulli's ROM folder names: `nes`, `snes`, `megadrive`, `gb`, `gbc`, `gba`, `n64`, `psx`. A disc game gets a folder of its own, `roms/psx/<game>/`, holding every file of every disc (and `.sbi` files); a disc found as a CHD is that one file, `<disc name>.chd`, copied as it is, with no cue sheet; a game on several discs also gets `roms/psx/<game>.m3u` next to it, listing each disc's cue sheet (or CHD, or only file) in order, as Knulli expects. Only complete games get a playlist. BIOS files get the names emulators look for (see BIOS).
- All naming lives in `momrom-core::output`, so export profiles (RomM, handhelds) can be added later. No profiles in v0.1.
- Terminal output is a summary: while scanning, one progress line that is redrawn in place (only on a terminal), then how many files were read and how many could not be read. With `--verbose` (`-v`, both commands), the files that could not be read are listed below the counts, with the reason. Files that were read fine are never listed one by one. After matching, one line per system with games found (BIOS counted separately), then counts of identified files, duplicates and files not recognized; `--verbose` lists those, sorted. Then totals per system (`1g1r`: a color summary). Copy failures are always listed. Everything from outside momrom that is printed (paths, entry and game names, error messages) goes through `ui::safe`, which escapes control characters and text-direction characters, so a file name can never move the cursor or rewrite the terminal.
- **Reports:** a real run writes three CSV files in the root of the output folder (`output::REPORTS`), always all three, even with no rows, so a run into an earlier run's folder never leaves an old one behind. `--dry-run` writes none. **Every cell holds exactly one value**: where something has several values, the row is repeated instead.
  - `momrom-games.csv`, from the DAT's side, in DAT order, one row per copied (or found) file of each game, or one row with no file when there is none. There is no reason column: the status says what happened, and why a file was filtered out or lost to a better version is in `momrom-files.csv`.
    - `clean`: one row per DAT entry. Columns: system, game, group, status (`copied`, `filtered out`, `incomplete`, `failed`, `missing`), output, source. What an incomplete version lacks is in `momrom-incomplete.csv`. A missing variant of a cartridge game is not shown: any one variant is the whole game.
    - `1g1r`: one row per game group, with its traffic light spelled out as the status: `best match copied` (green), `alternative match copied` (yellow), `only filtered out found` (orange), `not found` (red), or `copy failed`. The game is the chosen version (or the parent if none). Columns: system, game, group, status, output, source. Only one variant of a cartridge game is copied, so it never has more than one row; a disc game has one row per file.
    - `group` is the group's name: the parent's name, or for a Redump DAT the shared title. Files momrom wrote itself (cue sheets, playlists) have rows with an empty source.
  - `momrom-files.csv`, from the user's side: one row per input file (loose file or archive entry) and game, sorted by path, so every file appears at least once and a file used for several games once per game. Columns: file, size, crc32, status, reason, system, game, output. The status says where the file went, and is always one of two:
    - `taken`: it is in the collection (`roms/` or `bios/`). Reason: `verified`, or `follows disc` for a `.sbi` file copied with its disc.
    - `skipped`: it is not. With `clean --copy-leftovers`, `output` then says where in `leftovers/` it went (empty if nowhere, e.g. a duplicate). Reason:
      - filtered out (the version may not be included at all): `region not wanted`, `language not wanted`, or the type, e.g. `beta`, `demo`, `incomplete`; for a BIOS, `no standard name`
      - lost to a better version (`1g1r`), by the criterion on which it lost: `incomplete`, `re-release`, `worse region`, `worse languages`, `older revision`, `bad dump`, `alt dump`, or `same rank (DAT order decided)`
      - another variant of the same version was copied (`1g1r`): `first ROM in DAT preferred`
      - same content as a file that was copied: `duplicate`
      - not recognized: `not in DATs` (an empty `crc32` means it was not read, because no ROM in the DATs has its size); with `--games`, `not on game list`
      - a track of a disc whose data track was not found: `data track missing` (see Discs)
      - could not be read: `read error`, `damaged archive`, `password protected`, `not a regular file`
      - could not be copied: `unsafe name`, `name taken`, `read error`, `damaged archive`, `password protected`, `file changed`, `already exists`, `larger than expected`, `not a regular file`, `write error`, `disk full`
  - `momrom-incomplete.csv`: one row per file that an incomplete version of a disc game lacks (every found version with a part missing, chosen or not), in DAT order. Columns: system, game, file, size, crc32 (from the DAT, so the user knows what to look for) and reason: `differs` (an input file has the part's name but other content), `cue sheet not written` (a cue sheet momrom cannot write itself and no input file has its name: the user needs Redump's own, see Discs) or `not found` (also a cue sheet momrom could write once a file of its disc is found).
  - Names come from the input and the DATs, so a cell that a spreadsheet would read as a formula (starting with `=`, `+`, `-`, `@`, a tab or a carriage return) gets a `'` in front (`csv_cell`).
  - Reasons are **fixed strings** (constants and `lost_on` in `output::report`, `kind()` on the error types), so they are easy to filter and count. They never contain game or file names or commas. The system's own error text is shown in the terminal (`--verbose` for files that could not be read), not in the reports.
- The library returns structured data.

## Workspace

```
crates/momrom-core   library: dat, scan, matching, select, output
crates/momrom-cli    binary `momrom` (clap). Thin: parse flags, call core, print.
```

- Edition 2024. MSRV 1.95 (latest stable minus two), checked in CI.
- `unsafe_code` is forbidden.
- CI (`.github/workflows/ci.yml`) runs on pull requests, pushes to `main` and manual runs, not on every branch push. One Linux job runs fmt, clippy (`-D warnings`), tests, cargo-deny and MSRV. macOS and Windows run the tests too. Do not widen the triggers without asking.
- Release (`release.yml`): when `main` gets a version in `Cargo.toml` that has no `v<version>` tag yet, it builds unsigned binaries for Linux x86_64, Windows x86_64 and macOS arm64 + x86_64, and creates the tag and a GitHub release. So a release is a PR that bumps the version; merging it releases. Pushing a `v*` tag by hand also works.

## Git workflow

- **Every change goes to `main` through a pull request**, also the maintainer's. No direct pushes to `main`.
- **Squash merge.** One PR becomes one commit on `main`, so the PR title and description must read well as a commit message, e.g. "Add zip and 7z scanning".
- **Small PRs:** one milestone or less per PR, so the squashed commit stays meaningful and easy to revert. A large feature that only makes sense whole (e.g. disc support: `clean`, `1g1r` and playlists) may be one PR, with one commit per step so it can be reviewed.
- CI must be green before merging.

## Testing

- Unit and integration tests use **synthetic** ROMs (made-up bytes) and small P/C DATs written by the tests, with checksums computed from those bytes. Realistic No-Intro-style names are fine, but the content must be made up.
- Checks against real DATs use an example program that takes the DAT file or folder as an argument: `cargo run -p momrom-core --example check_dats -- ~/dats`. It prints one line per DAT; `--details` adds notes (e.g. missing parents) and unrecognized name tags. It exits non-zero on problems. It needs no ROMs and only runs on a developer's machine. CI only compiles it.

Before committing, run `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` and `cargo deny check`.

## Milestones

- [x] M0: skeleton, docs, deny, CI
- [x] M1: DAT parsing and P/C validation, and name-tag parsing (region, type, revision, BIOS)
- [x] M2: scanning: loose, zip, 7z, hashing, SNES/NES headers, `.smd` detection
- [x] M3: matching: verified, duplicates, unknown, BIOS
- [x] M4: `clean`: copying, empty-output rule, `--dry-run`, filters
- [x] M5: `1g1r`: selection and traffic lights
- [x] M6: v0.1: README polish, first release (real DATs were checked by hand with `check_dats` and real ROMs)
- [x] M7: disc-based systems (#19): PlayStation from Redump DATs, discs as parts, cue sheets, playlists, `.sbi` files.
- [x] M8: compressed disc images: CHD and ECM. More disc systems later.

## README tone

English, friendly and concrete. Explain the problem with an example and lead with the traffic light. Compare respectfully with igir and Retool. Do not cite specific igir issues.
