use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use super::*;

/// A fresh, empty folder for one test.
fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("momrom-scan-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// Made-up ROM bytes.
fn rom(len: usize, seed: u8) -> Vec<u8> {
    (0..len)
        .map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed))
        .collect()
}

fn crc(data: &[u8]) -> u32 {
    crc32fast::hash(data)
}

fn sha1(data: &[u8]) -> [u8; 20] {
    use sha1::Digest;
    sha1::Sha1::digest(data).into()
}

fn expect_hashes(h: &Hashes, data: &[u8]) {
    assert_eq!(h.size, data.len() as u64);
    assert_eq!(h.crc32, crc(data));
    assert_eq!(h.sha1, sha1(data));
}

fn scan_all(root: &Path) -> ScanReport {
    scan(root, |_| {}).unwrap()
}

fn write_zip(path: &Path, entries: &[(&str, &[u8])]) {
    let mut zip = zip::ZipWriter::new(fs::File::create(path).unwrap());
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for (name, data) in entries {
        zip.start_file(*name, opts).unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap();
}

fn write_7z(path: &Path, entries: &[(&str, &[u8])]) {
    let mut sz = sevenz_rust2::ArchiveWriter::create(path).unwrap();
    for (name, data) in entries {
        sz.push_archive_entry(
            sevenz_rust2::ArchiveEntry::new_file(name),
            Some(std::io::Cursor::new(data.to_vec())),
        )
        .unwrap();
    }
    sz.finish().unwrap();
}

#[test]
fn hashes_loose_files() {
    let dir = temp_dir("loose");
    let data = rom(100_000, 1);
    fs::write(dir.join("Space Game (USA).gba"), &data).unwrap();
    let report = scan_all(&dir);
    assert!(report.problems.is_empty());
    assert_eq!(report.files.len(), 1);
    let f = &report.files[0];
    expect_hashes(&f.hashes, &data);
    assert!(f.headerless.is_empty());
    assert_eq!(f.source.file_name(), "Space Game (USA).gba");
    assert!(!f.source.is_archived());
}

#[test]
fn empty_file_is_hashed() {
    let dir = temp_dir("empty");
    fs::write(dir.join("empty.bin"), b"").unwrap();
    let report = scan_all(&dir);
    expect_hashes(&report.files[0].hashes, b"");
}

#[test]
fn hashes_snes_rom_without_copier_header() {
    let dir = temp_dir("snes");
    let body = rom(1024 * 1024, 2);
    let mut file = vec![0u8; 512];
    file.extend_from_slice(&body);
    fs::write(dir.join("Space Game (USA).smc"), &file).unwrap();

    let report = scan_all(&dir);
    let f = &report.files[0];
    expect_hashes(&f.hashes, &file);
    let [headerless] = f.headerless.as_slice() else {
        panic!("one copier header expected: {:?}", f.headerless)
    };
    assert_eq!(headerless.header, HeaderKind::SnesCopier);
    expect_hashes(&headerless.hashes, &body);
    // The file on disk is untouched.
    assert_eq!(fs::read(dir.join("Space Game (USA).smc")).unwrap(), file);
}

#[test]
fn hashes_nes_rom_without_ines_header() {
    let dir = temp_dir("nes");
    let body = rom(40 * 1024, 3);
    let mut file = b"NES\x1a".to_vec();
    file.extend_from_slice(&[2, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    file.extend_from_slice(&body);
    fs::write(dir.join("Space Game (USA).nes"), &file).unwrap();

    let f = &scan_all(&dir).files[0];
    expect_hashes(&f.hashes, &file);
    let [headerless] = f.headerless.as_slice() else {
        panic!("one iNES header expected: {:?}", f.headerless)
    };
    assert_eq!(headerless.header, HeaderKind::Ines);
    expect_hashes(&headerless.hashes, &body);
}

#[test]
fn headerless_roms_get_no_second_hash() {
    let dir = temp_dir("noheader");
    fs::write(dir.join("a.sfc"), rom(1024 * 1024, 4)).unwrap();
    fs::write(dir.join("b.nes"), rom(40 * 1024, 5)).unwrap();
    for f in scan_all(&dir).files {
        assert!(f.headerless.is_empty(), "{:?}", f.source);
    }
}

/// `plain` as an `.smd` file: a 512-byte header, then each 16 KiB block
/// with the odd bytes in its first half and the even bytes in its second.
fn interleave(plain: &[u8], swc_marker: bool) -> Vec<u8> {
    let mut file = vec![0u8; 512];
    file[0] = (plain.len() / 16384) as u8;
    file[8] = 0xAA;
    file[9] = 0xBB;
    file[10] = if swc_marker { 4 } else { 6 };
    for block in plain.chunks(16384) {
        file.extend(block.iter().skip(1).step_by(2));
        file.extend(block.iter().step_by(2));
    }
    file
}

#[test]
fn hashes_interleaved_mega_drive_files_as_the_plain_rom() {
    let dir = temp_dir("smd");
    let plain = rom(16384 * 32, 6);
    let file = interleave(&plain, false);
    fs::write(dir.join("Space Game (USA).smd"), &file).unwrap();
    // A plain Mega Drive ROM gets no extra hashes.
    fs::write(dir.join("Space Game (USA).md"), &plain).unwrap();

    let report = scan_all(&dir);
    let by_name = |n: &str| {
        report
            .files
            .iter()
            .find(|f| f.source.file_name() == n)
            .unwrap()
    };
    let smd = by_name("Space Game (USA).smd");
    expect_hashes(&smd.hashes, &file);
    // Its size also fits the SNES rule, so both are tried.
    let kinds: Vec<_> = smd.headerless.iter().map(|h| h.header).collect();
    assert_eq!(kinds, [HeaderKind::SnesCopier, HeaderKind::Smd]);
    expect_hashes(&smd.headerless[1].hashes, &plain);
    assert!(by_name("Space Game (USA).md").headerless.is_empty());
    // The file on disk is untouched.
    assert_eq!(fs::read(dir.join("Space Game (USA).smd")).unwrap(), file);
}

#[test]
fn an_snes_file_with_the_same_marker_is_also_hashed_plainly() {
    // SNES copier headers can carry 0xAA 0xBB at offset 8 too. Both
    // readings are hashed, so the SNES one still matches.
    let dir = temp_dir("swc");
    let body = rom(16384 * 4, 7);
    let mut file = interleave(&body, true)[..512].to_vec();
    file.extend_from_slice(&body);
    fs::write(dir.join("Space Game (USA).smc"), &file).unwrap();
    let f = &scan_all(&dir).files[0];
    assert_eq!(f.headerless[0].header, HeaderKind::SnesCopier);
    expect_hashes(&f.headerless[0].hashes, &body);
    assert_eq!(f.headerless[1].header, HeaderKind::Smd);
}

#[test]
fn a_cut_off_smd_gets_no_smd_hashes() {
    let dir = temp_dir("smd-short");
    let mut file = interleave(&rom(16384 * 2, 8), false);
    file.truncate(file.len() - 1024);
    fs::write(dir.join("a.smd"), &file).unwrap();
    let f = &scan_all(&dir).files[0];
    assert!(f.headerless.iter().all(|h| h.header != HeaderKind::Smd));
}

#[test]
fn reads_zip_entries() {
    let dir = temp_dir("zip");
    let a = rom(5000, 7);
    let b = rom(7000, 8);
    let zip_path = dir.join("Games.ZIP");
    write_zip(&zip_path, &[("a.gb", &a), ("sub/b.gb", &b)]);

    let report = scan_all(&dir);
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    assert_eq!(report.files.len(), 2);
    let f = &report.files[1];
    assert_eq!(
        f.source,
        Source::Archived {
            archive: zip_path.clone(),
            format: ArchiveFormat::Zip,
            entry: "sub/b.gb".to_string(),
        }
    );
    assert_eq!(f.source.file_name(), "b.gb");
    assert_eq!(f.source.path(), zip_path);
    expect_hashes(&report.files[0].hashes, &a);
    expect_hashes(&f.hashes, &b);
}

#[test]
fn reads_7z_entries_and_detects_headers_inside() {
    let dir = temp_dir("7z");
    let body = rom(2048, 9);
    let mut headered = vec![0u8; 512];
    headered.extend_from_slice(&body);
    let plain = rom(3000, 10);
    write_7z(
        &dir.join("Games.7z"),
        &[
            ("Space Game (USA).smc", &headered),
            ("Other (Japan).gba", &plain),
        ],
    );

    let report = scan_all(&dir);
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    assert_eq!(report.files.len(), 2);
    let smc = &report.files[0];
    assert_eq!(smc.source.file_name(), "Space Game (USA).smc");
    expect_hashes(&smc.hashes, &headered);
    expect_hashes(&smc.headerless[0].hashes, &body);
    expect_hashes(&report.files[1].hashes, &plain);
}

#[test]
fn broken_archives_are_problems_and_scanning_goes_on() {
    let dir = temp_dir("broken");
    fs::write(dir.join("a broken.zip"), b"this is not a zip file").unwrap();
    fs::write(dir.join("b broken.7z"), b"this is not a 7z file").unwrap();
    fs::write(dir.join("b short.7z"), b"junk").unwrap();
    fs::write(dir.join("c good.gb"), rom(100, 11)).unwrap();

    let mut events = Vec::new();
    // One thread, so events arrive in walk order.
    let report = scan_with_threads(&dir, 1, |e| match e {
        ScanEvent::File(f) => events.push(format!("file {}", f.source.file_name())),
        ScanEvent::Problem(p) => events.push(format!(
            "problem {}",
            p.path.file_name().unwrap().to_string_lossy()
        )),
        ScanEvent::Started { .. } | ScanEvent::Progress(_) | ScanEvent::Unread(_) => {}
    })
    .unwrap();
    assert_eq!(
        events,
        [
            "problem a broken.zip",
            "problem b broken.7z",
            "problem b short.7z",
            "file c good.gb"
        ]
    );
    assert_eq!(report.files.len(), 1);
    assert!(matches!(
        report.problems[0].reason,
        ProblemReason::BadArchive {
            format: ArchiveFormat::Zip,
            ..
        }
    ));
    assert!(matches!(
        report.problems[1].reason,
        ProblemReason::BadArchive {
            format: ArchiveFormat::SevenZip,
            ..
        }
    ));
}

#[test]
fn walks_subfolders_in_a_stable_order_and_skips_os_clutter() {
    let dir = temp_dir("walk");
    fs::create_dir_all(dir.join("b/inner")).unwrap();
    fs::create_dir_all(dir.join("a")).unwrap();
    fs::write(dir.join("b/inner/z.gb"), rom(10, 1)).unwrap();
    fs::write(dir.join("b/y.gb"), rom(10, 2)).unwrap();
    fs::write(dir.join("a/x.gb"), rom(10, 3)).unwrap();
    fs::write(dir.join(".DS_Store"), b"x").unwrap();
    fs::write(dir.join("a/Thumbs.db"), b"x").unwrap();
    fs::write(dir.join("a/._x.gb"), b"x").unwrap();

    let names: Vec<_> = scan_all(&dir)
        .files
        .iter()
        .map(|f| f.source.file_name().to_string())
        .collect();
    assert_eq!(names, ["x.gb", "z.gb", "y.gb"]);
}

#[test]
fn a_single_file_or_archive_can_be_scanned() {
    let dir = temp_dir("single");
    let data = rom(100, 12);
    fs::write(dir.join("one.gb"), &data).unwrap();
    write_zip(&dir.join("one.zip"), &[("inner.gb", &data)]);
    expect_hashes(&scan_all(&dir.join("one.gb")).files[0].hashes, &data);
    expect_hashes(&scan_all(&dir.join("one.zip")).files[0].hashes, &data);
}

#[test]
fn missing_root_is_an_error() {
    let dir = temp_dir("missing");
    let err = scan(&dir.join("nope"), |_| {}).unwrap_err();
    assert!(err.to_string().contains("nope"));
}

#[test]
fn password_protected_zip_entries_are_problems() {
    let dir = temp_dir("encrypted");
    let path = dir.join("secret.zip");
    let mut zip = zip::ZipWriter::new(fs::File::create(&path).unwrap());
    let opts =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    zip.start_file("a.gb", opts).unwrap();
    zip.write_all(&rom(100, 1)).unwrap();
    zip.finish().unwrap();
    // Set the "encrypted" flag in the local and central headers.
    let mut bytes = fs::read(&path).unwrap();
    for (sig, flag_offset) in [(b"PK\x03\x04", 6), (b"PK\x01\x02", 8)] {
        let pos = bytes.windows(4).position(|w| w == sig).unwrap();
        bytes[pos + flag_offset] |= 1;
    }
    fs::write(&path, bytes).unwrap();

    let report = scan_all(&dir);
    assert!(report.files.is_empty());
    assert_eq!(report.problems.len(), 1);
    assert_eq!(report.problems[0].entry.as_deref(), Some("a.gb"));
    assert_eq!(report.problems[0].reason, ProblemReason::Encrypted);
}

#[test]
fn damaged_zip_entry_is_a_problem() {
    let dir = temp_dir("crc");
    let path = dir.join("damaged.zip");
    let data = rom(1000, 1);
    let mut zip = zip::ZipWriter::new(fs::File::create(&path).unwrap());
    let opts =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    zip.start_file("a.gb", opts).unwrap();
    zip.write_all(&data).unwrap();
    zip.finish().unwrap();
    // Flip one byte of the stored data, so the CRC no longer matches.
    let mut bytes = fs::read(&path).unwrap();
    let pos = bytes.windows(8).position(|w| w == &data[100..108]).unwrap();
    bytes[pos] ^= 0xFF;
    fs::write(&path, bytes).unwrap();

    let report = scan_all(&dir);
    assert!(report.files.is_empty());
    assert_eq!(report.problems.len(), 1);
    assert!(matches!(
        report.problems[0].reason,
        ProblemReason::BadArchive { .. }
    ));
}

#[test]
fn parallel_scan_gives_the_same_report_in_walk_order() {
    let dir = temp_dir("parallel");
    for i in 0..40u8 {
        let sub = dir.join(format!("{}", i % 5));
        fs::create_dir_all(&sub).unwrap();
        fs::write(
            sub.join(format!("{i:02} game.gb")),
            rom(1000 + i as usize, i),
        )
        .unwrap();
    }
    write_zip(
        &dir.join("2").join("pack.zip"),
        &[("a.gb", &rom(10, 1)), ("b.gb", &rom(20, 2))],
    );
    fs::write(dir.join("3").join("broken.7z"), b"nope").unwrap();

    let one = scan_with_threads(&dir, 1, |_| {}).unwrap();
    let many = scan_with_threads(&dir, 8, |_| {}).unwrap();
    assert_eq!(one, many);
    assert_eq!(many.files.len(), 42);
    assert_eq!(many.problems.len(), 1);
    let mut sorted = many.files.clone();
    sorted.sort_by(|a, b| a.source.path().cmp(b.source.path()));
    assert_eq!(sorted, many.files);
}

#[test]
fn progress_counts_files_on_disk() {
    let dir = temp_dir("progress");
    fs::write(dir.join("a.gb"), rom(100, 1)).unwrap();
    write_zip(
        &dir.join("b.zip"),
        &[("x.gb", &rom(10, 2)), ("y.gb", &rom(10, 3))],
    );
    fs::write(dir.join("c.zip"), b"not a zip").unwrap();
    let total_bytes: u64 = ["a.gb", "b.zip", "c.zip"]
        .iter()
        .map(|n| fs::metadata(dir.join(n)).unwrap().len())
        .sum();

    let mut started = None;
    let mut progress = Vec::new();
    let mut files = 0;
    scan_with_threads(&dir, 2, |e| match e {
        ScanEvent::Started { files, bytes } => started = Some((files, bytes)),
        ScanEvent::Progress(p) => {
            progress.push((p.done_files, p.total_files, p.done_bytes, p.total_bytes))
        }
        ScanEvent::File(_) => files += 1,
        ScanEvent::Problem(_) | ScanEvent::Unread(_) => {}
    })
    .unwrap();

    assert_eq!(started, Some((3, total_bytes)));
    assert_eq!(files, 3);
    assert_eq!(progress.len(), 3);
    assert_eq!(progress.iter().map(|p| p.0).collect::<Vec<_>>(), [1, 2, 3]);
    assert!(progress.iter().all(|p| p.1 == 3 && p.3 == total_bytes));
    assert_eq!(progress.last().unwrap().2, total_bytes);
}

// --- Checksum cache ----------------------------------------------------------

/// Scan with `cache` and a candidate test.
fn scan_with_cache(root: &Path, cache: &mut Cache, candidate: Option<Candidate<'_>>) -> ScanReport {
    let options = ScanOptions {
        threads: 2,
        candidate,
    };
    scan_cached(root, &options, cache, None, |_| {}).unwrap()
}

/// The report without the cache counter, to compare runs.
fn without_counter(mut r: ScanReport) -> ScanReport {
    r.from_cache = 0;
    r
}

#[test]
fn unchanged_files_come_from_the_cache() {
    let dir = temp_dir("cache-hit");
    let a = rom(4096, 1);
    let b = rom(4096 + 512, 2);
    let c = rom(2048, 3);
    let d = rom(2048, 4);
    fs::write(dir.join("a.sfc"), &a).unwrap();
    fs::write(dir.join("b.smc"), &b).unwrap();
    write_zip(
        &dir.join("pack.zip"),
        &[("c.sfc", &c), ("notes.txt", b"hi")],
    );
    write_7z(&dir.join("pack.7z"), &[("d.sfc", &d)]);

    let mut cache = Cache::default();
    let first = scan_with_cache(&dir, &mut cache, None);
    assert_eq!(first.from_cache, 0);
    assert_eq!(first.files.len(), 5);
    assert_eq!(cache.len(), 4);

    // Saved and loaded again, as between two runs.
    let path = dir.join("cache").join("checksums.bin");
    cache.save(&path).unwrap();
    let mut cache = Cache::load(&path).unwrap();
    assert_eq!(cache.len(), 4);

    let second = scan_with_cache(&dir, &mut cache, None);
    assert_eq!(second.from_cache, 5);
    // The cache folder is inside the scanned folder here; ignore it.
    let mut first = without_counter(first);
    let mut second = without_counter(second);
    for r in [&mut first, &mut second] {
        r.files
            .retain(|f| !f.source.path().starts_with(dir.join("cache")));
    }
    assert_eq!(second, first);
}

#[test]
fn forgetting_a_folder_reads_it_again_and_keeps_other_folders() {
    let dir = temp_dir("cache-forget");
    let (one, two) = (dir.join("one"), dir.join("two"));
    fs::create_dir_all(&one).unwrap();
    fs::create_dir_all(&two).unwrap();
    fs::write(one.join("a.sfc"), rom(4096, 1)).unwrap();
    fs::write(two.join("b.sfc"), rom(4096, 2)).unwrap();
    let mut cache = Cache::default();
    scan_with_cache(&one, &mut cache, None);
    scan_with_cache(&two, &mut cache, None);
    assert_eq!(cache.len(), 2);

    cache.forget(&one);
    assert_eq!(cache.len(), 1);
    let r = scan_with_cache(&one, &mut cache, None);
    assert_eq!(r.from_cache, 0);
    assert_eq!(cache.len(), 2);
    // The other folder was not touched.
    assert_eq!(scan_with_cache(&two, &mut cache, None).from_cache, 1);
    // The fresh entries are used next time.
    assert_eq!(scan_with_cache(&one, &mut cache, None).from_cache, 1);
}

#[test]
fn changed_files_are_read_again() {
    let dir = temp_dir("cache-changed");
    fs::write(dir.join("a.sfc"), rom(4096, 1)).unwrap();
    fs::write(dir.join("b.sfc"), rom(4096, 2)).unwrap();
    let mut cache = Cache::default();
    scan_with_cache(&dir, &mut cache, None);

    // Another size.
    let new_a = rom(8192, 5);
    fs::write(dir.join("a.sfc"), &new_a).unwrap();
    let r = scan_with_cache(&dir, &mut cache, None);
    assert_eq!(r.from_cache, 1);
    expect_hashes(&r.files[0].hashes, &new_a);
}

#[cfg(unix)]
#[test]
fn a_rewritten_file_with_its_old_mtime_is_read_again() {
    let dir = temp_dir("cache-touch");
    let path = dir.join("a.sfc");
    fs::write(&path, rom(4096, 1)).unwrap();
    let mtime = fs::metadata(&path).unwrap().modified().unwrap();
    let mut cache = Cache::default();
    scan_with_cache(&dir, &mut cache, None);

    // Same size, and the modification time set back: the change time and
    // possibly the inode still differ.
    std::thread::sleep(std::time::Duration::from_millis(20));
    let new = rom(4096, 9);
    fs::write(&path, &new).unwrap();
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(mtime)
        .unwrap();
    let r = scan_with_cache(&dir, &mut cache, None);
    assert_eq!(r.from_cache, 0);
    expect_hashes(&r.files[0].hashes, &new);
}

#[test]
fn archives_are_read_again_when_an_unread_entry_becomes_a_candidate() {
    let dir = temp_dir("cache-candidates");
    let game = rom(4096, 1);
    let other = rom(2048, 2);
    write_zip(
        &dir.join("pack.zip"),
        &[("game.sfc", &game), ("other.sfc", &other)],
    );

    // First run: only 4096-byte files can match.
    let only_4096 = |size: u64, _: Option<u32>| size == 4096;
    let mut cache = Cache::default();
    let r = scan_with_cache(&dir, &mut cache, Some(&only_4096));
    assert_eq!(r.files.len(), 1);
    assert_eq!(r.unread.len(), 1);

    // Same DATs: everything from the cache, nothing read.
    let r = scan_with_cache(&dir, &mut cache, Some(&only_4096));
    assert_eq!(r.from_cache, 1);
    assert_eq!(r.unread.len(), 1);

    // New DATs where the other entry could match: the archive is read.
    let any = |_: u64, _: Option<u32>| true;
    let r = scan_with_cache(&dir, &mut cache, Some(&any));
    assert_eq!(r.from_cache, 0);
    assert_eq!(r.files.len(), 2);
    expect_hashes(&r.files[1].hashes, &other);

    // And now both are cached.
    let r = scan_with_cache(&dir, &mut cache, Some(&any));
    assert_eq!(r.from_cache, 2);
}

#[test]
fn problems_are_not_cached_and_gone_files_are_forgotten() {
    let dir = temp_dir("cache-problems");
    fs::write(dir.join("broken.zip"), b"not a zip").unwrap();
    fs::write(dir.join("a.sfc"), rom(4096, 1)).unwrap();
    let mut cache = Cache::default();
    let r = scan_with_cache(&dir, &mut cache, None);
    assert_eq!(r.problems.len(), 1);
    assert_eq!(cache.len(), 1);

    // Still a problem the next time: it is tried again.
    let r = scan_with_cache(&dir, &mut cache, None);
    assert_eq!(r.problems.len(), 1);

    fs::remove_file(dir.join("a.sfc")).unwrap();
    scan_with_cache(&dir, &mut cache, None);
    assert!(cache.is_empty());
}

#[test]
fn a_damaged_cache_file_is_ignored() {
    let dir = temp_dir("cache-damaged");
    let path = dir.join("checksums.bin");
    assert!(Cache::load(&path).unwrap().is_empty());
    fs::write(&path, b"momrom checksum cache v1\n\x05").unwrap();
    assert!(Cache::load(&path).unwrap().is_empty());
    fs::write(&path, b"something else").unwrap();
    assert!(Cache::load(&path).unwrap().is_empty());
}

#[test]
fn the_cache_is_saved_while_scanning() {
    let dir = temp_dir("cache-saving");
    let input = dir.join("in");
    fs::create_dir_all(&input).unwrap();
    for i in 0..4u8 {
        fs::write(input.join(format!("{i}.sfc")), rom(4096, i)).unwrap();
    }
    let path = dir.join("cache").join("checksums.bin");
    let saving = CacheSaving {
        path: &path,
        every: std::time::Duration::ZERO,
    };
    let options = ScanOptions {
        threads: 1,
        candidate: None,
    };
    // Look at the saved file while the scan is still going.
    let mut saved_during = Vec::new();
    let mut cache = Cache::default();
    let report = scan_cached(&input, &options, &mut cache, Some(saving), |e| {
        if let ScanEvent::Progress(p) = e {
            saved_during.push((p.done_files, Cache::load(&path).unwrap().len()));
        }
    })
    .unwrap();
    assert_eq!(report.cache_error, None);
    // A save happens before each progress event is sent, so after n files
    // the saved cache holds n files.
    for (done, saved) in &saved_during {
        assert_eq!(saved, done);
    }
    assert_eq!(saved_during.len(), 4);
    assert_eq!(Cache::load(&path).unwrap().len(), 4);
}

#[test]
fn a_cache_that_cannot_be_saved_is_reported() {
    let dir = temp_dir("cache-unsaved");
    let input = dir.join("in");
    fs::create_dir_all(&input).unwrap();
    fs::write(input.join("a.sfc"), rom(4096, 1)).unwrap();
    // The cache folder's place is taken by a file.
    fs::write(dir.join("blocked"), b"x").unwrap();
    let path = dir.join("blocked").join("checksums.bin");
    let mut cache = Cache::default();
    let report = scan_cached(
        &input,
        &ScanOptions::default(),
        &mut cache,
        Some(CacheSaving::new(&path)),
        |_| {},
    )
    .unwrap();
    assert!(report.cache_error.is_some());
    assert_eq!(report.files.len(), 1);
}

#[test]
fn ecm_files_are_read_whatever_their_size() {
    let dir = temp_dir("ecm-candidates");
    let mut b = ecm::build::Builder::new();
    b.mode1([0, 2, 0], &[9u8; 2048]);
    let (ecm, image) = b.finish();
    fs::write(dir.join("game.bin.ecm"), &ecm).unwrap();
    write_zip(&dir.join("zipped.zip"), &[("game.bin.ecm", &ecm)]);
    write_7z(&dir.join("packed.7z"), &[("game.bin.ecm", &ecm)]);
    fs::write(dir.join("other.bin"), b"skipped").unwrap();
    let never: Candidate<'_> = &|_, _| false;
    for round in 0..2 {
        // The second round comes from the cache.
        let mut cache = Cache::default();
        let mut report = scan_with_cache(&dir, &mut cache, Some(never));
        if round == 1 {
            report = scan_with_cache(&dir, &mut cache, Some(never));
            assert_eq!(report.from_cache, 3);
        }
        assert_eq!(report.files.len(), 3, "{report:?}");
        for f in &report.files {
            expect_hashes(&f.hashes, &ecm);
            assert_eq!(f.headerless[0].header, HeaderKind::Ecm);
            expect_hashes(&f.headerless[0].hashes, &image);
        }
        assert_eq!(report.unread.len(), 1);
    }
}

fn write_rar(path: &Path, format: rars::ArchiveVersion, solid: bool, entries: &[(&str, &[u8])]) {
    let mut rar = rars::Builder::new(format).solid(solid);
    for (name, data) in entries {
        rar.add_bytes(name.as_bytes().to_vec(), data.to_vec(), None, None)
            .unwrap();
    }
    rar.write_to_path(path, None).unwrap();
}

#[test]
fn reads_rar_entries_of_every_version_also_solid() {
    use rars::ArchiveVersion::*;
    let body = rom(2048, 9);
    let mut headered = vec![0u8; 512];
    headered.extend_from_slice(&body);
    let plain = rom(70_000, 10);
    let small = rom(3000, 11);
    for format in [Rar15, Rar20, Rar29, Rar50, Rar70] {
        for solid in [false, true] {
            let dir = temp_dir(&format!("rar-{format:?}-{solid}"));
            let path = dir.join("Games.RAR");
            write_rar(
                &path,
                format,
                solid,
                &[
                    ("Space Game (USA).smc", &headered),
                    ("sub/Other (Japan).gba", &plain),
                    ("Third (Europe).gb", &small),
                ],
            );

            let report = scan_all(&dir);
            assert!(
                report.problems.is_empty(),
                "{format:?} {solid}: {:?}",
                report.problems
            );
            assert_eq!(report.files.len(), 3, "{format:?} {solid}");
            let smc = &report.files[0];
            assert_eq!(smc.source.file_name(), "Space Game (USA).smc");
            expect_hashes(&smc.hashes, &headered);
            expect_hashes(&smc.headerless[0].hashes, &body);
            assert_eq!(
                report.files[1].source,
                Source::Archived {
                    archive: path.clone(),
                    format: ArchiveFormat::Rar,
                    entry: "sub/Other (Japan).gba".to_string(),
                }
            );
            expect_hashes(&report.files[1].hashes, &plain);
            expect_hashes(&report.files[2].hashes, &small);
        }
    }
}

#[test]
fn only_rar_entries_that_could_match_are_hashed_also_in_a_solid_archive() {
    let dir = temp_dir("rar-candidates");
    let a = rom(1000, 1);
    let b = rom(4096, 2);
    let c = rom(2000, 3);
    for (name, solid) in [("plain.rar", false), ("solid.rar", true)] {
        write_rar(
            &dir.join(name),
            rars::ArchiveVersion::Rar50,
            solid,
            &[("a.gb", &a), ("b.gb", &b), ("c.gb", &c)],
        );
    }
    let only_4096 = |size: u64, _: Option<u32>| size == 4096;
    let mut cache = Cache::default();
    let r = scan_with_cache(&dir, &mut cache, Some(&only_4096));
    assert!(r.problems.is_empty(), "{:?}", r.problems);
    assert_eq!(r.files.len(), 2);
    for f in &r.files {
        assert_eq!(f.source.file_name(), "b.gb");
        expect_hashes(&f.hashes, &b);
    }
    // The others are judged by the size and CRC32 in the headers.
    assert_eq!(r.unread.len(), 4);
    assert!(r.unread.iter().all(|u| u.crc32.is_some()));

    // Nothing can match: nothing is decompressed, and all are unread.
    let none = |_: u64, _: Option<u32>| false;
    let r = scan_with(
        &dir,
        &ScanOptions {
            threads: 1,
            candidate: Some(&none),
        },
        |_| {},
    )
    .unwrap();
    assert!(r.files.is_empty());
    assert_eq!(r.unread.len(), 6);

    // Cached like zip entries.
    let r = scan_with_cache(&dir, &mut cache, Some(&only_4096));
    assert_eq!(r.from_cache, 2);
}

#[test]
fn damaged_rar_entry_is_a_problem_and_the_others_are_read() {
    let dir = temp_dir("rar-damaged");
    let a = rom(1000, 1);
    let b = rom(1000, 2);
    let path = dir.join("damaged.rar");
    let mut rar = rars::Builder::new(rars::ArchiveVersion::Rar50).store(true);
    rar.add_bytes(b"a.gb".to_vec(), a.clone(), None, None)
        .unwrap();
    rar.add_bytes(b"b.gb".to_vec(), b.clone(), None, None)
        .unwrap();
    rar.write_to_path(&path, None).unwrap();
    // Flip one byte of a's stored data, so its CRC no longer matches.
    let mut bytes = fs::read(&path).unwrap();
    let pos = bytes.windows(8).position(|w| w == &a[100..108]).unwrap();
    bytes[pos] ^= 0xFF;
    fs::write(&path, bytes).unwrap();

    let report = scan_all(&dir);
    assert_eq!(report.problems.len(), 1, "{:?}", report.problems);
    assert_eq!(report.problems[0].entry.as_deref(), Some("a.gb"));
    assert!(matches!(
        report.problems[0].reason,
        ProblemReason::BadArchive {
            format: ArchiveFormat::Rar,
            ..
        }
    ));
    assert_eq!(report.files.len(), 1);
    expect_hashes(&report.files[0].hashes, &b);
}

#[test]
fn a_file_that_is_not_really_rar_is_a_problem() {
    let dir = temp_dir("rar-broken");
    fs::write(dir.join("broken.rar"), b"not an archive").unwrap();
    let mut whole = Vec::new();
    write_rar(
        &dir.join("a.rar"),
        rars::ArchiveVersion::Rar50,
        false,
        &[("x.gb", &rom(5000, 1))],
    );
    whole.extend(fs::read(dir.join("a.rar")).unwrap());
    fs::write(dir.join("short.rar"), &whole[..whole.len() / 2]).unwrap();
    fs::remove_file(dir.join("a.rar")).unwrap();

    let report = scan_all(&dir);
    assert!(report.files.is_empty());
    assert_eq!(report.problems.len(), 2, "{:?}", report.problems);
    for p in &report.problems {
        assert!(
            matches!(
                p.reason,
                ProblemReason::BadArchive {
                    format: ArchiveFormat::Rar,
                    ..
                }
            ),
            "{p:?}"
        );
    }
}
