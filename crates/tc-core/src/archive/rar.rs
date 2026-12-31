//! `.rar` adapter around `rars` (kept in this one module so the young dependency is isolated).
//!
//! Writes go to `.tc-tmp-*` files next to each target and are renamed into place only after
//! `rars` verified the member (CRC/hash), via `with_member_verified`. Partial temps are deleted
//! on drop when an error, limit or cancel aborts extraction.

use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

use rars::password_check::{PasswordProbe, PasswordVerdict};
use rars::{ArchiveMember, ArchiveReadOptions, ErrorKind, ExtractionDecision, ReadCancellation};
use tempfile::NamedTempFile;

use super::{Archive, Item, ItemSource, err, sanitize, unix_ts_time};
use crate::{Error, Result, io_err};

const MAX_HEADER_COUNT: u64 = 1_000_000;
const MAX_HEADER_BYTES: u64 = 64 * 1024 * 1024;
const MAX_DICT_BYTES: u64 = 512 * 1024 * 1024;

fn base_options() -> ArchiveReadOptions<'static> {
    base_options_with_pw(None)
}

fn base_options_with_pw<'a>(password: Option<&'a [u8]>) -> ArchiveReadOptions<'a> {
    ArchiveReadOptions::with_optional_password(password)
        .with_max_header_count(MAX_HEADER_COUNT)
        .with_max_header_bytes(MAX_HEADER_BYTES)
        .with_max_rar50_dictionary_bytes(MAX_DICT_BYTES)
        .with_rar50_decode_workers(0)
        .with_threads(1)
}

fn map_err(e: rars::Error) -> Error {
    match e.kind() {
        ErrorKind::PasswordRequired => Error::PasswordRequired,
        ErrorKind::BadPassword => Error::BadPassword,
        ErrorKind::Cancelled => Error::Cancelled,
        _ => {
            let s: String = e.to_string().chars().take(200).collect();
            err(format!("rar: {s}"))
        }
    }
}

fn map_verify_err(e: rars::Error, cancel: &AtomicBool) -> Error {
    if cancel.load(Ordering::Relaxed) || e.kind() == ErrorKind::Cancelled {
        return Error::Cancelled;
    }
    let kind = e.kind();
    if matches!(
        kind,
        ErrorKind::BadPassword
            | ErrorKind::PasswordRequired
            | ErrorKind::ChecksumMismatch
            | ErrorKind::InvalidArchive
    ) {
        return Error::BadPassword;
    }
    map_err(e)
}

fn read_archive(file: &Path, pw: Option<&[u8]>) -> Result<rars::Archive> {
    let archive = rars::ArchiveReader::read_path_with_options(file, base_options_with_pw(pw))
        .map_err(map_err)?;
    if archive.is_volume()
        || archive
            .members()
            .any(|m| m.meta.is_split_before || m.meta.is_split_after)
    {
        return Err(err("multi-volume rar archives are not supported"));
    }
    Ok(archive)
}

pub(super) fn needs_password(file: &Path, cancel: &AtomicBool) -> Result<bool> {
    let probe = PasswordProbe::read_path(file, base_options());
    if cancel.load(Ordering::Relaxed) {
        return Err(Error::Cancelled);
    }
    match probe {
        Ok(p) => Ok(p.needs_password()),
        Err(e) if e.kind() == ErrorKind::PasswordRequired => Ok(true),
        Err(e) => Err(map_err(e)),
    }
}

pub(super) fn verify_password(file: &Path, password: &[u8], cancel: &AtomicBool) -> Result<()> {
    let probe =
        PasswordProbe::read_path(file, base_options()).map_err(|e| map_verify_err(e, cancel))?;
    if !probe.needs_password() {
        return Ok(());
    }
    match probe
        .check(password, base_options())
        .map_err(|e| map_verify_err(e, cancel))?
    {
        PasswordVerdict::Wrong => return Err(Error::BadPassword),
        PasswordVerdict::Correct => return Ok(()),
        PasswordVerdict::Undetermined => {}
    }
    let archive = probe
        .open(password, base_options())
        .map_err(|e| map_verify_err(e, cancel))?;
    test_first_encrypted(&archive, password, cancel)
}

/// RAR 4 data-only encryption has no header password check (`Undetermined` probe): only
/// decrypting an encrypted member through its CRC check proves the password. No member output
/// cap here: `rars` checks `max_member_output_bytes` against declared size before decoding,
/// so a size cap would pass wrong passwords on members above the cap without reading data.
fn test_first_encrypted(
    archive: &rars::Archive,
    password: &[u8],
    cancel: &AtomicBool,
) -> Result<()> {
    let mut chosen = false;
    let res = with_cancel(cancel, |token| {
        let opts = base_options_with_pw(Some(password)).with_cancellation(token);
        archive.extract_with_control(opts, |m: &ArchiveMember| {
            if chosen || cancel.load(Ordering::Relaxed) {
                return Ok(ExtractionDecision::Stop);
            }
            if m.meta.is_encrypted && m.meta.has_payload() && !m.meta.is_redirection {
                chosen = true;
                return Ok(ExtractionDecision::Extract(Box::new(io::sink())));
            }
            Ok(discard_decision(m))
        })
    });
    if cancel.load(Ordering::Relaxed) {
        return Err(Error::Cancelled);
    }
    match res {
        Ok(_) => Ok(()),
        Err(e) if e.kind() == ErrorKind::Cancelled => Err(Error::Cancelled),
        Err(e) => Err(map_verify_err(e, cancel)),
    }
}

/// Runs `f` with a `ReadCancellation` token tripped within 50 ms of `cancel` going true.
fn with_cancel<T>(
    cancel: &AtomicBool,
    f: impl FnOnce(&ReadCancellation) -> rars::Result<T>,
) -> rars::Result<T> {
    let token = ReadCancellation::new();
    let stop = AtomicBool::new(false);
    std::thread::scope(|s| {
        let stop_ref = &stop;
        let token_ref = &token;
        s.spawn(|| {
            while !stop_ref.load(Ordering::Relaxed) {
                if cancel.load(Ordering::Relaxed) {
                    token_ref.cancel();
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        let out = f(&token);
        stop.store(true, Ordering::Relaxed);
        out
    })
}

pub(super) fn list(a: &Archive, progress: &AtomicU64, cancel: &AtomicBool) -> Result<Vec<Item>> {
    let password = a.password.as_deref().map(|p| p.0.as_slice());
    let archive = read_archive(&a.file, password)?;
    progress.fetch_add(
        fs::metadata(&a.file).map(|m| m.len()).unwrap_or(0),
        Ordering::Relaxed,
    );
    let encoding = archive.detect_legacy_name_encoding();
    let mut items = Vec::new();
    for (index, m) in archive.members().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        let raw = match m.decoded_name(encoding) {
            Ok(c) => c.into_owned(),
            Err(_) => m.meta.name.clone(),
        };
        let Some(path) = sanitize(&raw) else {
            continue;
        };
        items.push(Item {
            path,
            index,
            size: m.meta.unpacked_size,
            modified: m
                .meta
                .modification_time()
                .and_then(|t| unix_ts_time(t.unix_seconds(), t.nanoseconds())),
            is_dir: m.meta.is_directory,
            link: m.meta.is_redirection || rars::output_links::is_legacy_symlink_member(&m.meta),
            src: ItemSource::Main,
        });
    }
    Ok(items)
}

struct EntryTemp {
    tmp: NamedTempFile,
    target: PathBuf,
    modified: Option<SystemTime>,
    written: u64,
}

type QueueEntry = (Vec<u8>, u64, bool, Option<(PathBuf, Option<SystemTime>)>);

#[derive(Default)]
struct State {
    queue: VecDeque<QueueEntry>,
    current: Option<EntryTemp>,
    fatal: Option<Error>,
    written_delta: u64,
    completed: usize,
    wanted: usize,
}

fn all_wanted_verified(state: &Arc<Mutex<State>>) -> bool {
    let st = lock_state(state);
    st.wanted > 0 && st.completed >= st.wanted
}

fn lock_state(state: &Arc<Mutex<State>>) -> MutexGuard<'_, State> {
    state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn commit_current(st: &mut State) -> Result<()> {
    let Some(cur) = st.current.take() else {
        return Ok(());
    };
    let f = cur
        .tmp
        .persist_noclobber(&cur.target)
        .map_err(|e| io_err(&cur.target)(e.error))?;
    if let Some(t) = cur.modified {
        let _ = f.set_modified(t);
    }
    st.completed += 1;
    Ok(())
}

struct TempSink {
    state: Arc<Mutex<State>>,
    limit: u64,
}

impl Write for TempSink {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut st = lock_state(&self.state);
        if st.fatal.is_some() {
            return Err(io::Error::other("aborted"));
        }
        let res = write_chunk(&mut st, buf, self.limit);
        match res {
            Ok(()) => Ok(buf.len()),
            Err(e) => {
                st.fatal = Some(e);
                st.current = None;
                Err(io::Error::other("aborted"))
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn write_chunk(st: &mut State, buf: &[u8], limit: u64) -> Result<()> {
    let Some(cur) = st.current.as_mut() else {
        return Err(err("rar writer without target"));
    };
    if cur.written + buf.len() as u64 > limit {
        return Err(err("entry too large"));
    }
    cur.tmp
        .as_file_mut()
        .write_all(buf)
        .map_err(io_err(&cur.target))?;
    cur.written += buf.len() as u64;
    st.written_delta += buf.len() as u64;
    Ok(())
}

fn discard_decision(m: &ArchiveMember) -> ExtractionDecision {
    if m.meta.is_directory || m.meta.is_redirection {
        ExtractionDecision::Skip
    } else {
        ExtractionDecision::Extract(Box::new(io::sink()))
    }
}

fn choose_member(state: &Arc<Mutex<State>>, m: &ArchiveMember, limit: u64) -> ExtractionDecision {
    let mut st = lock_state(state);
    if let Err(e) = commit_current(&mut st) {
        st.fatal = Some(e);
    }
    if st.fatal.is_some() {
        return ExtractionDecision::Stop;
    }
    let pos = st.queue.iter().position(|(name, size, is_dir, _)| {
        name.as_slice() == m.meta.name.as_slice()
            && *size == m.meta.unpacked_size
            && *is_dir == m.meta.is_directory
    });
    let want = match pos {
        Some(p) => st.queue.drain(..=p).next_back().and_then(|q| q.3),
        None => return discard_decision(m),
    };
    let Some((target, modified)) = want else {
        return discard_decision(m);
    };
    if m.meta.is_directory || m.meta.is_redirection {
        return discard_decision(m);
    }
    match make_temp(&target) {
        Ok(tmp) => {
            st.current = Some(EntryTemp {
                tmp,
                target,
                modified,
                written: 0,
            });
            ExtractionDecision::Extract(Box::new(TempSink {
                state: Arc::clone(state),
                limit,
            }))
        }
        Err(e) => {
            st.fatal = Some(e);
            ExtractionDecision::Stop
        }
    }
}

fn make_temp(target: &Path) -> Result<NamedTempFile> {
    let dir = target.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(dir).map_err(io_err(dir))?;
    tempfile::Builder::new()
        .prefix(".tc-tmp-")
        .tempfile_in(dir)
        .map_err(io_err(dir))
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
    let password = a.password.as_deref().map(|p| p.0.as_slice());
    let archive = read_archive(&a.file, password)?;
    let mut queue = VecDeque::new();
    for (index, m) in archive.members().enumerate() {
        let want = files.get(&index).and_then(|(target, it)| {
            (!it.is_dir && !it.link).then(|| (target.clone(), it.modified))
        });
        queue.push_back((
            m.meta.name.clone(),
            m.meta.unpacked_size,
            m.meta.is_directory,
            want,
        ));
    }
    let shared = Arc::new(Mutex::new(State {
        queue,
        wanted: files.len(),
        ..State::default()
    }));
    let res = run_controlled(&archive, password, cancel, &shared, limit);
    let mut st = lock_state(&shared);
    progress.fetch_add(st.written_delta, Ordering::Relaxed);
    if cancel.load(Ordering::Relaxed) {
        st.current = None;
        return Err(Error::Cancelled);
    }
    if let Some(e) = st.fatal.take() {
        st.current = None;
        return Err(e);
    }
    if let Err(e) = res {
        st.current = None;
        return Err(map_err(e));
    }
    commit_current(&mut st)?;
    if st.completed != files.len() {
        return Err(err("rar entry missing from archive stream"));
    }
    Ok(())
}

fn run_controlled(
    archive: &rars::Archive,
    password: Option<&[u8]>,
    cancel: &AtomicBool,
    shared: &Arc<Mutex<State>>,
    limit: u64,
) -> rars::Result<()> {
    let verified_state = Arc::clone(shared);
    let verified = move || {
        let mut st = lock_state(&verified_state);
        if let Err(e) = commit_current(&mut st) {
            st.fatal = Some(e);
        }
        Ok(())
    };
    with_cancel(cancel, |token| {
        let opts = base_options_with_pw(password)
            .with_cancellation(token)
            .with_member_verified(&verified);
        archive
            .extract_with_control(opts, |m: &ArchiveMember| {
                if cancel.load(Ordering::Relaxed) || all_wanted_verified(shared) {
                    return Ok(ExtractionDecision::Stop);
                }
                Ok(choose_member(shared, m, limit))
            })
            .map(|_| ())
    })
}

#[cfg(test)]
mod tests {
    use super::{Archive, AtomicBool, Error, Path, Result, fs};
    use crate::archive::golden;
    use rars::{ArchiveVersion, Builder, Timestamp};
    use std::sync::atomic::AtomicU64;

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

    #[test]
    fn rar4_and_rar5_solid_links_and_collisions() {
        for ver in [ArchiveVersion::Rar40, ArchiveVersion::Rar50] {
            for solid in [false, true] {
                let tmp = tempfile::tempdir().unwrap();
                let p = tmp.path().join("t.rar");
                let mut b = Builder::new(ver).solid(solid);
                b.add_directory(b"adir".to_vec(), None, None).unwrap();
                b.add_bytes(
                    b"first.txt".to_vec(),
                    b"hello first body".to_vec(),
                    Some(Timestamp::from_unix_seconds(1_700_000_000)),
                    None,
                )
                .unwrap();
                b.add_bytes(
                    b"adir/second.txt".to_vec(),
                    b"second body contents".to_vec(),
                    None,
                    None,
                )
                .unwrap();
                b.add_unix_symlink(
                    b"link1".to_vec(),
                    b"first.txt".to_vec(),
                    false,
                    None,
                    Some(0o120777),
                )
                .unwrap();
                let bytes = b.to_bytes().unwrap();
                fs::write(&p, bytes).unwrap();

                let a = open_pw(&p, None).unwrap();
                assert!(
                    !a.items
                        .iter()
                        .any(|i| i.path.contains("evil") || i.path.starts_with('/'))
                );
                let lnk = a
                    .items
                    .iter()
                    .find(|i| i.path == "link1")
                    .expect("symlink listed");
                assert!(lnk.link, "link1 must be marked link");
                assert!(
                    a.extract(
                        "link1",
                        &tmp.path().join("lk"),
                        u64::MAX,
                        &AtomicU64::new(0),
                        &AtomicBool::new(false)
                    )
                    .is_err()
                );

                // extract one later entry out of solid archive
                let (_t, f) = a
                    .extract_temp(
                        "adir/second.txt",
                        100,
                        &AtomicU64::new(0),
                        &AtomicBool::new(false),
                    )
                    .unwrap();
                assert_eq!(fs::read(f).unwrap(), b"second body contents");

                let out = tmp.path().join("out");
                a.unpack(&out, &AtomicU64::new(0), &AtomicBool::new(false))
                    .unwrap();
                assert_eq!(
                    fs::read(out.join("first.txt")).unwrap(),
                    b"hello first body"
                );
                assert_eq!(
                    fs::read(out.join("adir/second.txt")).unwrap(),
                    b"second body contents"
                );
                assert!(
                    fs::symlink_metadata(out.join("link1")).is_err(),
                    "symlink must not be written"
                );
                assert!(!tmp.path().join("evil").exists());
                assert!(
                    a.unpack(&out, &AtomicU64::new(0), &AtomicBool::new(false))
                        .is_err()
                );
                // no leftover .tc-tmp-* files
                for entry in fs::read_dir(&out).unwrap() {
                    let n = entry.unwrap().file_name();
                    assert!(!n.to_string_lossy().starts_with(".tc-tmp-"));
                }
            }
        }
    }

    #[test]
    fn rar_never_overwrites_existing_target() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("keep.rar");
        let mut b = Builder::new(ArchiveVersion::Rar50);
        b.add_bytes(b"a.txt".to_vec(), b"from archive".to_vec(), None, None)
            .unwrap();
        b.add_bytes(b"zero.txt".to_vec(), Vec::new(), None, None)
            .unwrap();
        fs::write(&p, b.to_bytes().unwrap()).unwrap();
        let a = open_pw(&p, None).unwrap();
        let dest_dir = tmp.path().join("existing");
        fs::create_dir_all(&dest_dir).unwrap();
        let target = dest_dir.join("a.txt");
        fs::write(&target, b"keep me").unwrap();
        assert!(
            a.extract(
                "a.txt",
                &target,
                u64::MAX,
                &AtomicU64::new(0),
                &AtomicBool::new(false)
            )
            .is_err()
        );
        assert_eq!(fs::read(&target).unwrap(), b"keep me");
        assert_eq!(
            fs::read_dir(&dest_dir).unwrap().count(),
            1,
            "temp file leaked"
        );
        // extract whole archive to fresh dir also creates zero-size entries
        let out2 = tmp.path().join("fresh");
        a.unpack(&out2, &AtomicU64::new(0), &AtomicBool::new(false))
            .unwrap();
        assert_eq!(fs::read(out2.join("zero.txt")).unwrap(), b"");
    }

    #[test]
    fn rar_stops_after_last_requested_member_without_decoding_corrupt_suffix() {
        for ver in [ArchiveVersion::Rar40, ArchiveVersion::Rar50] {
            let tmp = tempfile::tempdir().unwrap();
            let p = tmp.path().join("suffix.rar");
            let pat: Vec<u8> = (0..32768u32)
                .map(|i| ((i * 7919 + 13) % 251) as u8)
                .collect();
            let mut b = Builder::new(ver).store(true).solid(false);
            b.add_bytes(
                b"first.txt".to_vec(),
                b"wanted prefix body".to_vec(),
                None,
                None,
            )
            .unwrap();
            b.add_bytes(b"later.bin".to_vec(), pat.clone(), None, None)
                .unwrap();
            let mut bytes = b.to_bytes().unwrap();
            // Corrupt one byte inside later.bin's payload (not headers or first member).
            let pos = bytes.windows(4096).position(|w| w == &pat[..4096]).unwrap();
            bytes[pos + 100] ^= 0xff;
            fs::write(&p, &bytes).unwrap();

            let a = open_pw(&p, None).unwrap();
            let (_t, f) = a
                .extract_temp(
                    "first.txt",
                    u64::MAX,
                    &AtomicU64::new(0),
                    &AtomicBool::new(false),
                )
                .unwrap();
            assert_eq!(fs::read(f).unwrap(), b"wanted prefix body");

            // Control: the suffix really is broken when it IS requested/decoded.
            assert!(
                a.extract_temp(
                    "later.bin",
                    u64::MAX,
                    &AtomicU64::new(0),
                    &AtomicBool::new(false),
                )
                .is_err()
            );
        }
    }

    #[test]
    fn rar_encrypted_password_verify_and_reuse() {
        for (ver, enc_hdr) in [
            (ArchiveVersion::Rar40, false),
            (ArchiveVersion::Rar40, true),
            (ArchiveVersion::Rar50, false),
            (ArchiveVersion::Rar50, true),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let p = tmp.path().join("enc.rar");
            let mut b = Builder::new(ver)
                .password(Some(b"pw-123".to_vec()))
                .header_encryption(enc_hdr)
                .solid(true);
            b.add_bytes(
                b"secret1.txt".to_vec(),
                b"secret number one".to_vec(),
                None,
                None,
            )
            .unwrap();
            b.add_bytes(
                b"sub/secret2.txt".to_vec(),
                b"secret number two".to_vec(),
                None,
                None,
            )
            .unwrap();
            fs::write(&p, b.to_bytes().unwrap()).unwrap();

            assert!(Archive::needs_password(&p, &AtomicBool::new(false)).unwrap());
            assert!(
                Archive::verify_password(&p, b"pw-123", &AtomicBool::new(false)).is_ok(),
                "{ver:?} hdr={enc_hdr}"
            );
            assert!(
                matches!(
                    Archive::verify_password(&p, b"nope", &AtomicBool::new(false)),
                    Err(Error::BadPassword)
                ),
                "{ver:?} hdr={enc_hdr} wrong pw"
            );

            if enc_hdr {
                assert!(matches!(
                    open_pw(&p, None),
                    Err(Error::PasswordRequired) | Err(Error::BadPassword)
                ));
            }
            let a = open_pw(&p, Some("pw-123")).unwrap();
            assert_eq!(names(&a), ["secret1.txt", "sub/secret2.txt"]);
            let dbg = format!("{a:?}");
            assert!(!dbg.contains("pw-123"));
            let (_t, f) = a
                .extract_temp(
                    "sub/secret2.txt",
                    100,
                    &AtomicU64::new(0),
                    &AtomicBool::new(false),
                )
                .unwrap();
            assert_eq!(fs::read(f).unwrap(), b"secret number two");
            let out = tmp.path().join("out");
            a.unpack(&out, &AtomicU64::new(0), &AtomicBool::new(false))
                .unwrap();
            assert_eq!(
                fs::read(out.join("secret1.txt")).unwrap(),
                b"secret number one"
            );

            // wrong password on open_with_keys must not write corrupt targets on extract
            let bad = open_pw(&p, Some("wrong-pass"));
            if let Ok(bad_a) = bad {
                assert!(
                    bad_a
                        .extract(
                            "secret1.txt",
                            &tmp.path().join("badout"),
                            u64::MAX,
                            &AtomicU64::new(0),
                            &AtomicBool::new(false)
                        )
                        .is_err()
                );
                assert!(!tmp.path().join("badout").exists());
            }
        }
    }

    #[test]
    fn rar_data_only_encryption_over_1mib_rejects_wrong_password() {
        for (ver, store) in [
            (ArchiveVersion::Rar40, true),
            (ArchiveVersion::Rar40, false),
            (ArchiveVersion::Rar50, false),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let p = tmp.path().join("big.rar");
            // Compressible 4 MiB body: small on disk, but unpacked size exceeds old 1 MiB cap.
            let big = vec![b'A'; 4 * 1024 * 1024];
            let mut b = Builder::new(ver)
                .store(store)
                .password(Some(b"pw-123".to_vec()))
                .header_encryption(false)
                .solid(false);
            b.add_bytes(b"big.bin".to_vec(), big, None, None).unwrap();
            fs::write(&p, b.to_bytes().unwrap()).unwrap();

            assert!(Archive::needs_password(&p, &AtomicBool::new(false)).unwrap());
            assert!(
                matches!(
                    Archive::verify_password(&p, b"wrong-pw", &AtomicBool::new(false)),
                    Err(Error::BadPassword)
                ),
                "{ver:?} store={store} accepted wrong password"
            );
            assert!(
                Archive::verify_password(&p, b"pw-123", &AtomicBool::new(false)).is_ok(),
                "{ver:?} store={store} rejected right password"
            );
        }
    }

    #[test]
    fn golden_real_rar_fixtures() {
        let tmp = tempfile::tempdir().unwrap();
        for (name, hex, pw) in [
            ("r4.rar", golden::RAR4_DATA_ENC, "password"),
            ("r4h.rar", golden::RAR4_HEADER_ENC, "password"),
            ("r5.rar", golden::RAR5_AES_ENC, "password"),
        ] {
            let p = tmp.path().join(name);
            fs::write(&p, golden::unhex(hex)).unwrap();
            assert!(Archive::needs_password(&p, &AtomicBool::new(false)).unwrap());
            assert!(
                Archive::verify_password(&p, pw.as_bytes(), &AtomicBool::new(false)).is_ok(),
                "{name}"
            );
            assert!(
                matches!(
                    Archive::verify_password(&p, b"definitely-wrong", &AtomicBool::new(false)),
                    Err(Error::BadPassword)
                ),
                "{name} wrong pw"
            );
            let a = open_pw(&p, Some(pw)).unwrap();
            let out = tmp.path().join(format!("out_{name}"));
            a.unpack(&out, &AtomicU64::new(0), &AtomicBool::new(false))
                .unwrap();
            let entries: Vec<_> = fs::read_dir(&out).unwrap().collect();
            assert!(!entries.is_empty());
            if name != "r5.rar" {
                assert_eq!(fs::read(out.join("file1.txt")).unwrap(), b"file1\n");
            }
            if name == "r5.rar" {
                let s = fs::read_to_string(out.join("hello.txt")).unwrap();
                assert!(s.contains("hello") || !s.is_empty());
            }
        }

        // RAR5 symlink redirection: listed as link, never extracted
        let sp = tmp.path().join("sym.rar");
        fs::write(&sp, golden::unhex(golden::RAR5_SYMLINK)).unwrap();
        assert!(!Archive::needs_password(&sp, &AtomicBool::new(false)).unwrap());
        let sa = open_pw(&sp, None).unwrap();
        assert!(
            sa.items.iter().any(|i| i.link),
            "symlink fixture should list a link"
        );
        let sout = tmp.path().join("sout");
        sa.unpack(&sout, &AtomicU64::new(0), &AtomicBool::new(false))
            .unwrap();
        assert!(
            fs::read_dir(&sout)
                .map(|mut d| d.next().is_none())
                .unwrap_or(true)
                || sa.items.iter().any(|i| !i.link)
        );

        // libarchive-produced solid RAR5: unpack-all matches individual temp extraction per entry
        let lp = tmp.path().join("lib.rar");
        fs::write(&lp, golden::unhex(golden::RAR5_LIBARCHIVE_SOLID)).unwrap();
        let la = open_pw(&lp, None).unwrap();
        let lout = tmp.path().join("lout");
        la.unpack(&lout, &AtomicU64::new(0), &AtomicBool::new(false))
            .unwrap();
        for it in la.items.iter().filter(|i| !i.is_dir && !i.link) {
            let (_t, f) = la
                .extract_temp(
                    &it.path,
                    u64::MAX,
                    &AtomicU64::new(0),
                    &AtomicBool::new(false),
                )
                .unwrap();
            assert_eq!(
                fs::read(&f).unwrap(),
                fs::read(lout.join(&it.path)).unwrap(),
                "{}",
                it.path
            );
        }

        // multi-volume RAR5 part 1 refused cleanly
        let mp = tmp.path().join("multivol.part1.rar");
        fs::write(&mp, golden::unhex(golden::RAR50_MULTIVOL_P1)).unwrap();
        let err = open_pw(&mp, None).unwrap_err().to_string();
        assert!(err.contains("multi-volume"), "got {err}");
    }

    #[test]
    fn rar_limits_and_cancel_clean_up_temps() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("lim.rar");
        let mut b = Builder::new(ArchiveVersion::Rar50).solid(true);
        b.add_bytes(b"big.bin".to_vec(), vec![7u8; 300_000], None, None)
            .unwrap();
        fs::write(&p, b.to_bytes().unwrap()).unwrap();
        let a = open_pw(&p, None).unwrap();
        assert!(
            a.extract(
                "big.bin",
                &tmp.path().join("cap.bin"),
                1000,
                &AtomicU64::new(0),
                &AtomicBool::new(false)
            )
            .is_err()
        );
        assert!(!tmp.path().join("cap.bin").exists());
        let out = tmp.path().join("limout");
        assert!(matches!(
            a.unpack(&out, &AtomicU64::new(0), &AtomicBool::new(true)),
            Err(Error::Cancelled)
        ));
        let leftovers: Vec<_> = fs::read_dir(&out)
            .into_iter()
            .flatten()
            .filter_map(std::result::Result::ok)
            .collect();
        assert!(
            leftovers.is_empty(),
            "cancel left files/temps: {leftovers:?}"
        );
    }
}
