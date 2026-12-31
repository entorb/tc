//! `.7z` adapter for `sevenz-rust2`. Reopens from disk in each worker; nothing non-`Send` is kept.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Seek};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sevenz_rust2::{ArchiveEntry, ArchiveReader, EntryDecision, NtTime, Password};

use super::{Archive, Counting, Item, ItemSource, err, sanitize, write_file};
use crate::{Error, Result, io_err};

/// Header and per-decoder dictionary memory ceiling (KiB).
const MEM_LIMIT_KB: usize = 512 * 1024;
/// Max bytes read from one encrypted member when checking a password before unpacking.
const VERIFY_CAP: u64 = 8 * 1024 * 1024;
const TICKS_PER_SEC: u64 = 10_000_000;
const FILETIME_UNIX_DIFF_SECS: u64 = 11_644_473_600;

fn make_password(pw: Option<&[u8]>) -> Password {
    match pw {
        None => Password::empty(),
        Some(b) => match std::str::from_utf8(b) {
            Ok(s) => Password::new(s),
            Err(_) => Password::from_raw(b),
        },
    }
}

fn open_reader<R: Read + Seek>(src: R, pw: Password) -> Result<ArchiveReader<R>> {
    let mut r =
        ArchiveReader::new_with_memory_limit(src, pw, MEM_LIMIT_KB).map_err(map_open_err)?;
    r.set_thread_count(1);
    Ok(r)
}

fn open_file<'a>(
    a: &Archive,
    progress: Option<&'a AtomicU64>,
) -> Result<ArchiveReader<Box<dyn ReadSeek + 'a>>> {
    let f = File::open(&a.file).map_err(io_err(&a.file))?;
    let src: Box<dyn ReadSeek + 'a> = match progress {
        Some(p) => Box::new(Counting(f, p)),
        None => Box::new(f),
    };
    open_reader(
        src,
        make_password(a.password.as_deref().map(|p| p.0.as_slice())),
    )
}

trait ReadSeek: Read + Seek {}
impl<T: Read + Seek> ReadSeek for T {}

fn map_open_err(e: sevenz_rust2::Error) -> Error {
    match e {
        sevenz_rust2::Error::PasswordRequired => Error::PasswordRequired,
        sevenz_rust2::Error::MaybeBadPassword(_) => Error::BadPassword,
        other => err(format!("7z: {other}")),
    }
}

fn map_verify_err(e: sevenz_rust2::Error, cancel: &AtomicBool) -> Error {
    if cancel.load(Ordering::Relaxed) {
        return Error::Cancelled;
    }
    match e {
        sevenz_rust2::Error::PasswordRequired
        | sevenz_rust2::Error::MaybeBadPassword(_)
        | sevenz_rust2::Error::ChecksumVerificationFailed => Error::BadPassword,
        sevenz_rust2::Error::Io(ref io_e, _)
            if io_e
                .get_ref()
                .and_then(|inner| inner.downcast_ref::<sevenz_rust2::Error>())
                .is_some_and(|inner| {
                    matches!(inner, sevenz_rust2::Error::ChecksumVerificationFailed)
                }) =>
        {
            Error::BadPassword
        }
        other => map_open_err(other),
    }
}

fn filetime(t: NtTime) -> Option<SystemTime> {
    let ft = u64::from(t);
    let secs = ft / TICKS_PER_SEC;
    let nanos = ((ft % TICKS_PER_SEC) as u32) * 100;
    if secs >= FILETIME_UNIX_DIFF_SECS {
        UNIX_EPOCH.checked_add(Duration::new(secs - FILETIME_UNIX_DIFF_SECS, nanos))
    } else {
        UNIX_EPOCH
            .checked_sub(Duration::new(FILETIME_UNIX_DIFF_SECS - secs, 0))?
            .checked_add(Duration::from_nanos(u64::from(nanos)))
    }
}

fn is_link(e: &ArchiveEntry) -> bool {
    e.has_windows_attributes && (e.windows_attributes >> 16) & 0o170000 == 0o120000
}

/// Drains an unselected entry in bounded reads so cancellation is observed during the drain.
/// Returning `EntryDecision::Continue` afterwards leaves nothing unread for the library to drain.
fn drain_unselected(input: &mut dyn Read, cancel: &AtomicBool) -> Result<()> {
    let mut buf = [0u8; 64 * 1024];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        let n = input
            .read(&mut buf)
            .map_err(|e| err(format!("7z skip: {e}")))?;
        if n == 0 {
            return Ok(());
        }
    }
}

pub(super) fn needs_password(file: &Path, cancel: &AtomicBool) -> Result<bool> {
    if cancel.load(Ordering::Relaxed) {
        return Err(Error::Cancelled);
    }
    let r = open_reader(File::open(file).map_err(io_err(file))?, Password::empty());
    let r = match r {
        Ok(r) => r,
        Err(Error::PasswordRequired) => return Ok(true),
        Err(e) => return Err(e),
    };
    let arc = r.archive();
    Ok((0..arc.files.len()).any(|i| arc.is_file_encrypted(i)))
}

pub(super) fn verify_password(file: &Path, password: &[u8], cancel: &AtomicBool) -> Result<()> {
    let f = File::open(file).map_err(io_err(file))?;
    let mut r =
        ArchiveReader::new_with_memory_limit(f, make_password(Some(password)), MEM_LIMIT_KB)
            .map_err(|e| map_verify_err(e, cancel))?;
    r.set_thread_count(1);
    let arc = r.archive();
    let target =
        (0..arc.files.len()).find(|&i| arc.files[i].has_stream && arc.is_file_encrypted(i));
    let Some(target_idx) = target else {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        return Ok(());
    };
    let target_ptr = &arc.files[target_idx] as *const ArchiveEntry as usize;
    let target_size = arc.files[target_idx].size;
    let mut target_seen = false;
    let mut target_done = false;
    let res = r.for_each_entries_with_decision(|entry, input| {
        if cancel.load(Ordering::Relaxed) || target_done {
            return Ok(EntryDecision::Stop);
        }
        if (entry as *const ArchiveEntry as usize) != target_ptr {
            return Ok(EntryDecision::Continue);
        }
        target_seen = true;
        let n = io::copy(&mut input.take(VERIFY_CAP), &mut io::sink())?;
        target_done = true;
        // Continuing after the whole entry makes the library verify its CRC too.
        Ok(if n == target_size {
            EntryDecision::Continue
        } else {
            EntryDecision::Stop
        })
    });
    if cancel.load(Ordering::Relaxed) {
        return Err(Error::Cancelled);
    }
    res.map_err(|e| map_verify_err(e, cancel))?;
    if !target_seen {
        return Err(err("encrypted 7z entry not found during password check"));
    }
    Ok(())
}

pub(super) fn list(a: &Archive, progress: &AtomicU64, cancel: &AtomicBool) -> Result<Vec<Item>> {
    if cancel.load(Ordering::Relaxed) {
        return Err(Error::Cancelled);
    }
    let r = open_file(a, Some(progress))?;
    if cancel.load(Ordering::Relaxed) {
        return Err(Error::Cancelled);
    }
    let mut items = Vec::new();
    for (index, e) in r.archive().files.iter().enumerate() {
        if e.is_anti_item {
            continue;
        }
        let Some(path) = sanitize(e.name.as_bytes()) else {
            continue;
        };
        items.push(Item {
            path,
            index,
            size: e.size,
            modified: if e.has_last_modified_date {
                filetime(e.last_modified_date)
            } else {
                None
            },
            is_dir: e.is_directory,
            link: is_link(e),
            src: ItemSource::Main,
        });
    }
    Ok(items)
}

pub(super) fn extract(
    a: &Archive,
    files: &HashMap<usize, (PathBuf, &Item)>,
    limit: u64,
    progress: &AtomicU64,
    cancel: &AtomicBool,
) -> Result<()> {
    if files.is_empty() {
        return Ok(());
    }
    let mut r = open_file(a, None)?;
    // Callback order differs from `files` order (streamless entries come last), so map pointers.
    let ptrs: HashMap<usize, usize> = r
        .archive()
        .files
        .iter()
        .enumerate()
        .map(|(i, e)| (e as *const ArchiveEntry as usize, i))
        .collect();
    let mut left = files.len();
    let mut failure: Option<Error> = None;
    let has_pw = a.password.as_ref().is_some_and(|p| !p.0.is_empty());
    let res = r.for_each_entries_with_decision(|entry, input| {
        if cancel.load(Ordering::Relaxed) {
            failure = Some(Error::Cancelled);
            return Ok(EntryDecision::Stop);
        }
        let idx = entry as *const ArchiveEntry as usize;
        let Some(f) = ptrs.get(&idx).and_then(|i| files.get(i)) else {
            if let Err(e) = drain_unselected(input, cancel) {
                failure = Some(e);
                return Ok(EntryDecision::Stop);
            }
            return Ok(EntryDecision::Continue);
        };
        if let Err(e) = write_file(input, &f.0, f.1.modified, limit, progress, cancel) {
            failure = Some(e);
            return Ok(EntryDecision::Stop);
        }
        left -= 1;
        Ok(if left == 0 {
            EntryDecision::Stop
        } else {
            EntryDecision::Continue
        })
    });
    if let Some(e) = failure {
        return Err(e);
    }
    if let Err(e) = res {
        return Err(match e {
            sevenz_rust2::Error::PasswordRequired => Error::PasswordRequired,
            sevenz_rust2::Error::MaybeBadPassword(_) if has_pw => Error::BadPassword,
            other => map_open_err(other),
        });
    }
    if left != 0 {
        return Err(err("7z entry missing from archive stream"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        Archive, ArchiveEntry, AtomicBool, AtomicU64, Error, File, NtTime, Path, Result,
        UNIX_EPOCH, filetime, is_link,
    };
    use crate::archive::golden;
    use sevenz_rust2::encoder_options::AesEncoderOptions;
    use sevenz_rust2::{ArchiveWriter, EncoderConfiguration, EncoderMethod, SourceReader};
    use std::fs;

    fn open_pw(p: &Path, pw: Option<&str>) -> Result<Archive> {
        Archive::open_with_keys(
            p,
            None,
            pw.map(|s| s.as_bytes().to_vec()),
            &AtomicU64::new(0),
            &AtomicBool::new(false),
        )
    }

    fn names(a: &Archive) -> Vec<String> {
        let mut v: Vec<String> = a
            .items
            .iter()
            .map(|i| format!("{}{}", i.path, if i.is_dir { "/" } else { "" }))
            .collect();
        v.sort();
        v
    }

    fn build_7z(path: &Path, solid: bool) {
        let mut w = ArchiveWriter::new(File::create(path).unwrap()).unwrap();
        w.set_content_methods(vec![EncoderConfiguration::new(EncoderMethod::LZMA2)]);
        let files: Vec<(&str, Vec<u8>)> = vec![
            ("a.txt", b"alpha payload for sevenz".repeat(40)),
            ("empty.txt", Vec::new()),
            ("d/b.txt", b"beta payload in subdir".to_vec()),
            ("ü/中文.txt", "unicode content".as_bytes().to_vec()),
        ];
        if solid {
            let entries: Vec<ArchiveEntry> = files
                .iter()
                .map(|(n, d)| {
                    let mut e = ArchiveEntry::new_file(n);
                    e.size = d.len() as u64;
                    e
                })
                .collect();
            let readers: Vec<SourceReader<std::io::Cursor<Vec<u8>>>> = files
                .iter()
                .map(|(_, d)| SourceReader::new(std::io::Cursor::new(d.clone())))
                .collect();
            w.push_archive_entries(entries, readers).unwrap();
        } else {
            for (n, d) in &files {
                let mut e = ArchiveEntry::new_file(n);
                e.size = d.len() as u64;
                w.push_archive_entry(e, Some(std::io::Cursor::new(d.clone())))
                    .unwrap();
            }
        }
        let dir = ArchiveEntry::new_directory("emptydir/");
        w.push_archive_entry(dir, None::<std::io::Cursor<Vec<u8>>>)
            .unwrap();
        w.finish().unwrap();
    }

    #[test]
    fn sevenz_unselected_drain_stops_on_cancel() {
        use super::drain_unselected;
        use std::io::Cursor;
        use std::sync::atomic::Ordering;

        struct TripReader<'a> {
            inner: Cursor<Vec<u8>>,
            cancel: &'a AtomicBool,
        }
        impl std::io::Read for TripReader<'_> {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                let n = self.inner.read(buf)?;
                if self.inner.position() >= 128 * 1024 {
                    self.cancel.store(true, Ordering::Relaxed);
                }
                Ok(n)
            }
        }

        let cancel = AtomicBool::new(false);
        let mut r = TripReader {
            inner: Cursor::new(vec![7u8; 8 * 1024 * 1024]),
            cancel: &cancel,
        };
        let res = drain_unselected(&mut r, &cancel);
        assert!(matches!(res, Err(Error::Cancelled)));
        let read = r.inner.position();
        assert!(
            read < 1024 * 1024,
            "drain read too far after cancel: {read}"
        );

        // Whole-archive extraction with cancel already set during predecessor drain.
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("c.7z");
        for solid in [false, true] {
            build_7z(&p, solid);
            let a = open_pw(&p, None).unwrap();
            let out = tmp.path().join(format!("out_{solid}"));
            let res = a.extract(
                "d/b.txt",
                &out.join("b.txt"),
                u64::MAX,
                &AtomicU64::new(0),
                &AtomicBool::new(true),
            );
            assert!(matches!(res, Err(Error::Cancelled)));
            assert!(!out.join("b.txt").exists());
        }
    }

    #[test]
    fn sevenz_solid_and_nonsolid_list_extract_unpack() {
        for solid in [false, true] {
            let tmp = tempfile::tempdir().unwrap();
            let p = tmp.path().join("t.7z");
            build_7z(&p, solid);
            assert!(!Archive::needs_password(&p, &AtomicBool::new(false)).unwrap());
            let a = open_pw(&p, None).unwrap();
            assert_eq!(
                names(&a),
                ["a.txt", "d/b.txt", "empty.txt", "emptydir/", "ü/中文.txt"]
            );
            let mut top: Vec<String> = a
                .list("")
                .iter()
                .map(|e| {
                    format!(
                        "{}{}",
                        e.name.to_string_lossy(),
                        if e.is_dir { "/" } else { "" }
                    )
                })
                .collect();
            top.sort();
            assert_eq!(top, ["a.txt", "d/", "empty.txt", "emptydir/", "ü/"]);
            // single entry from middle of solid block must match predecessor-decoded bytes
            let (_t, f) = a
                .extract_temp(
                    "d/b.txt",
                    u64::MAX,
                    &AtomicU64::new(0),
                    &AtomicBool::new(false),
                )
                .unwrap();
            assert_eq!(fs::read(&f).unwrap(), b"beta payload in subdir");
            assert_eq!(f.file_name().unwrap(), "b.txt");
            let (_t, f) = a
                .extract_temp(
                    "empty.txt",
                    u64::MAX,
                    &AtomicU64::new(0),
                    &AtomicBool::new(false),
                )
                .unwrap();
            assert_eq!(fs::read(&f).unwrap(), b"");
            assert!(
                a.extract_temp("d/b.txt", 5, &AtomicU64::new(0), &AtomicBool::new(false))
                    .is_err()
            );

            let out = tmp.path().join("out");
            a.unpack(&out, &AtomicU64::new(0), &AtomicBool::new(false))
                .unwrap();
            assert_eq!(
                fs::read(out.join("a.txt")).unwrap(),
                b"alpha payload for sevenz".repeat(40)
            );
            assert_eq!(
                fs::read(out.join("ü/中文.txt")).unwrap(),
                "unicode content".as_bytes()
            );
            assert!(out.join("empty.txt").exists());
            // existing top-level name refuses before writing
            assert!(
                a.unpack(&out, &AtomicU64::new(0), &AtomicBool::new(false))
                    .is_err()
            );

            // cancel returns Cancelled and leaves nothing half-written in fresh dest
            let cancel = AtomicBool::new(true);
            let dest2 = tmp.path().join("out2");
            assert!(matches!(
                a.unpack(&dest2, &AtomicU64::new(0), &cancel),
                Err(Error::Cancelled)
            ));
            // directories pre-created by extract_tree may exist, but no partial files remain
            for e in fs::read_dir(&dest2).into_iter().flatten().flatten() {
                assert!(e.path().is_dir(), "cancel left file entry: {:?}", e.path());
                for sub in fs::read_dir(e.path()).into_iter().flatten().flatten() {
                    assert!(
                        sub.path().is_dir(),
                        "cancel left nested file: {:?}",
                        sub.path()
                    );
                }
            }
        }
    }

    #[test]
    fn sevenz_encrypted_header_and_content_only() {
        for enc_header in [true, false] {
            let tmp = tempfile::tempdir().unwrap();
            let p = tmp.path().join("enc.7z");
            let password = sevenz_rust2::Password::new("s3cr3t-π");
            let mut w = ArchiveWriter::new(File::create(&p).unwrap()).unwrap();
            w.set_content_methods(vec![
                AesEncoderOptions::new(password.clone()).into(),
                EncoderConfiguration::new(EncoderMethod::LZMA2),
            ]);
            w.set_encrypt_header(enc_header);
            for (n, body) in [
                ("one.txt", &b"first encrypted body"[..]),
                ("sub/two.txt", &b"second body bytes"[..]),
            ] {
                w.push_archive_entry(ArchiveEntry::new_file(n), Some(std::io::Cursor::new(body)))
                    .unwrap();
            }
            w.finish().unwrap();

            assert!(Archive::needs_password(&p, &AtomicBool::new(false)).unwrap());
            assert!(
                Archive::verify_password(&p, "s3cr3t-π".as_bytes(), &AtomicBool::new(false))
                    .is_ok()
            );
            assert!(matches!(
                Archive::verify_password(&p, b"wrong", &AtomicBool::new(false)),
                Err(Error::BadPassword)
            ));

            let a = open_pw(&p, Some("s3cr3t-π")).unwrap();
            let dbg = format!("{a:?}");
            assert!(dbg.contains("<redacted>"));
            assert!(
                !dbg.contains("s3cr3t"),
                "Debug must not leak password: {dbg}"
            );
            assert!(dbg.contains("one.txt"));

            // F3/F5 style single entry extraction reuses stored password
            let (_t, f) = a
                .extract_temp(
                    "sub/two.txt",
                    u64::MAX,
                    &AtomicU64::new(0),
                    &AtomicBool::new(false),
                )
                .unwrap();
            assert_eq!(fs::read(f).unwrap(), b"second body bytes");
            let out = tmp.path().join("out");
            a.unpack(&out, &AtomicU64::new(0), &AtomicBool::new(false))
                .unwrap();
            assert_eq!(
                fs::read(out.join("one.txt")).unwrap(),
                b"first encrypted body"
            );

            // opening with wrong password fails at open when header encrypted, or at extract when clear header
            if enc_header {
                assert!(matches!(
                    open_pw(&p, Some("wrong")),
                    Err(Error::BadPassword)
                ));
            } else {
                assert!(Archive::open(&p, &AtomicU64::new(0), &AtomicBool::new(false)).is_ok());
                let no_pw = open_pw(&p, None).unwrap();
                assert!(
                    no_pw
                        .extract_temp(
                            "one.txt",
                            u64::MAX,
                            &AtomicU64::new(0),
                            &AtomicBool::new(false)
                        )
                        .is_err()
                );
            }
        }
    }

    #[test]
    fn golden_sevenzip_fixtures_decode() {
        let tmp = tempfile::tempdir().unwrap();
        let cases: Vec<(&str, Vec<u8>)> = vec![
            ("b.7z", golden::unhex(golden::SEVENZ_BZIP2)),
            ("c.7z", golden::unhex(golden::SEVENZ_COPY)),
            ("i.7z", golden::unhex(golden::SEVENZ_INTERLEAVED_EMPTY)),
        ];
        for (name, bytes) in cases {
            let p = tmp.path().join(name);
            fs::write(&p, bytes).unwrap();
            assert!(!Archive::needs_password(&p, &AtomicBool::new(false)).unwrap());
            let a = open_pw(&p, None).unwrap();
            if name == "b.7z" {
                let (_t, f) = a
                    .extract_temp(
                        "hello.txt",
                        100,
                        &AtomicU64::new(0),
                        &AtomicBool::new(false),
                    )
                    .unwrap();
                assert_eq!(fs::read(f).unwrap(), b"world\n");
            } else if name == "c.7z" {
                let (_t, f) = a
                    .extract_temp("copy.txt", 100, &AtomicU64::new(0), &AtomicBool::new(false))
                    .unwrap();
                assert_eq!(fs::read(f).unwrap(), "simple copy encoding".as_bytes());
            } else {
                // interleaved empty entry: d.txt, a.txt (empty), b.txt, c.txt in order
                let out = tmp.path().join("i_out");
                a.unpack(&out, &AtomicU64::new(0), &AtomicBool::new(false))
                    .unwrap();
                assert_eq!(fs::read(out.join("a.txt")).unwrap(), b"");
                for n in ["d.txt", "b.txt", "c.txt"] {
                    assert_eq!(fs::metadata(out.join(n)).unwrap().len(), 1000, "{n}");
                }
            }
        }

        let enc_p = tmp.path().join("enc.7z");
        fs::write(&enc_p, golden::unhex(golden::SEVENZ_ENCRYPTED)).unwrap();
        assert!(Archive::needs_password(&enc_p, &AtomicBool::new(false)).unwrap());
        assert!(Archive::verify_password(&enc_p, b"sevenz-rust", &AtomicBool::new(false)).is_ok());
        assert!(matches!(
            Archive::verify_password(&enc_p, b"bad-pw", &AtomicBool::new(false)),
            Err(Error::BadPassword)
        ));
        let a = open_pw(&enc_p, Some("sevenz-rust")).unwrap();
        let (_t, f) = a
            .extract_temp(
                "encripted/7zFormat.txt",
                10_000_000,
                &AtomicU64::new(0),
                &AtomicBool::new(false),
            )
            .unwrap();
        assert!(
            fs::read_to_string(f)
                .unwrap()
                .starts_with("7z is the new archive format, providing high compression ratio.")
        );
    }

    #[test]
    fn sevenz_symlink_and_bad_password_typed() {
        let mut e = ArchiveEntry::new_file("lnk");
        e.has_windows_attributes = true;
        e.windows_attributes = 0o120777 << 16;
        assert!(is_link(&e));
        e.windows_attributes = 0o100644 << 16;
        assert!(!is_link(&e));
        let ft = filetime(NtTime::UNIX_EPOCH).unwrap();
        assert_eq!(ft, UNIX_EPOCH);
        let before = filetime(NtTime::new(1)).unwrap(); // tick 1 is 1601-01-01
        assert!(before < UNIX_EPOCH);
    }
}
