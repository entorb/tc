//! age encryption support: recipient / identity files and streaming decryption.
//!
//! Only classic X25519 and post-quantum (ML-KEM) native age keys are accepted; unencrypted
//! key files only. Error messages name line numbers, never line contents, so a private key
//! pasted into a `.pub` field never leaks into logs or error reports.

use std::fmt;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read};
use std::path::Path;

use super::err;
use crate::{Result, io_err, ops};

/// Upper bound for a key file read (keys are a few hundred bytes each).
const KEY_FILE_LIMIT: u64 = 1024 * 1024;
/// Upper bound for raw bytes read by the inline header precheck.
const HEADER_CHECK_LIMIT: u64 = 4 * 1024 * 1024;

fn open_key_file(path: &Path) -> Result<File> {
    if !fs::metadata(path).map_err(io_err(path))?.is_file() {
        return Err(io_err(path)(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        )));
    }
    ops::open_regular(path).map_err(io_err(path))
}

// classic X25519 recipients are supported deliberately alongside post-quantum ones
#[allow(deprecated)]
fn recipient_line(line: &str) -> Option<Box<dyn ::age::Recipient + Send>> {
    if let Ok(r) = line.parse::<::age::x25519::Recipient>() {
        return Some(Box::new(r));
    }
    line.parse::<::age::pq::Recipient>()
        .ok()
        .map(|r| Box::new(r) as Box<dyn ::age::Recipient + Send>)
}

/// Bounded full read of a key file; refuses oversized files instead of truncating away later keys.
fn read_key_bytes(path: &Path) -> Result<Vec<u8>> {
    let mut buf = Vec::new();
    open_key_file(path)?
        .take(KEY_FILE_LIMIT + 1)
        .read_to_end(&mut buf)
        .map_err(io_err(path))?;
    if buf.len() as u64 > KEY_FILE_LIMIT {
        return Err(err(format!(
            "{}: key file too large (limit 1 MiB)",
            path.display()
        )));
    }
    Ok(buf)
}

/// Parses `age1...` / `age1pq...` lines, skipping `#` comments and blank lines.
pub(super) fn read_recipients(path: &Path) -> Result<Vec<Box<dyn ::age::Recipient + Send>>> {
    let buf = read_key_bytes(path)?;
    let mut out: Vec<Box<dyn ::age::Recipient + Send>> = Vec::new();
    for (idx, line) in BufReader::new(buf.as_slice()).lines().enumerate() {
        let line = line.map_err(io_err(path))?;
        let line = line.trim_end_matches('\r');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        match recipient_line(line) {
            Some(r) => out.push(r),
            None => {
                return Err(err(format!(
                    "{}: public key file contains non-recipient data on line {}",
                    path.display(),
                    idx + 1
                )));
            }
        }
    }
    if out.is_empty() {
        return Err(err(format!(
            "{}: no recipients in public key file",
            path.display()
        )));
    }
    Ok(out)
}

/// Checks that `path` is a readable public key file with at least one supported recipient.
pub fn validate_pub_file(path: &Path) -> Result<()> {
    read_recipients(path).map(|_| ())
}

/// Identity keys for decrypting `.age` archives (kept in memory, never written anywhere).
pub struct AgeIdentities(Vec<Box<dyn ::age::Identity + Send + Sync>>);

impl fmt::Debug for AgeIdentities {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AgeIdentities(<redacted>)")
    }
}

impl AgeIdentities {
    /// Loads unencrypted `AGE-SECRET-KEY-1...` / `AGE-SECRET-KEY-PQ-...` lines from `path`.
    pub fn from_file(path: &Path) -> Result<Self> {
        let buf = read_key_bytes(path)?;
        let ids = ::age::IdentityFile::from_buffer(BufReader::new(buf.as_slice()))
            .and_then(|file| {
                file.into_identities()
                    .map_err(|e| io::Error::other(e.to_string()))
            })
            .map_err(io_err(path))?;
        if ids.is_empty() {
            return Err(err(format!(
                "{}: no identities in key file",
                path.display()
            )));
        }
        Ok(Self(ids))
    }

    /// Streaming decryptor; auto-detects ASCII armor and binary age files.
    pub fn decrypt_stream<'a, R: Read + 'a>(&self, r: R) -> Result<Box<dyn Read + 'a>> {
        let decryptor = ::age::Decryptor::new(::age::armor::ArmoredReader::new(r)).map_err(err)?;
        let reader = decryptor
            .decrypt(self.0.iter().map(|i| i.as_ref() as &dyn ::age::Identity))
            .map_err(err)?;
        Ok(Box::new(reader))
    }

    /// Checks that one of our identities matches `file`'s header (and its MAC), reading at
    /// most a few MiB of ciphertext; proves key match without extracting payload.
    pub fn check_archive(&self, file: &Path) -> Result<()> {
        let f = open_key_file(file)?;
        self.decrypt_stream(f.take(HEADER_CHECK_LIMIT)).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use std::fs::{self, File};
    use std::io::{self, Read as _, Seek, SeekFrom, Write};
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

    use age::secrecy::ExposeSecret;

    use super::super::{Archive, Codec, Format, PackOptions, pack};
    use super::{AgeIdentities, KEY_FILE_LIMIT, validate_pub_file};
    use crate::Error;

    fn no() -> (AtomicU64, AtomicBool) {
        (AtomicU64::new(0), AtomicBool::new(false))
    }

    #[allow(deprecated)]
    fn x25519_keys(dir: &Path, stem: &str) -> (PathBuf, PathBuf) {
        let sk = ::age::x25519::Identity::generate();
        let sec = sk.to_string();
        let key_path = dir.join(format!("{stem}.key"));
        let pub_path = dir.join(format!("{stem}.pub"));
        fs::write(
            &key_path,
            format!(
                "# public key: {}\n{}\n",
                sk.to_public(),
                sec.expose_secret()
            ),
        )
        .unwrap();
        fs::write(&pub_path, format!("# recipient\n{}\n", sk.to_public())).unwrap();
        (key_path, pub_path)
    }

    fn pq_keys(dir: &Path, stem: &str) -> (PathBuf, PathBuf) {
        let sk = ::age::pq::Identity::generate();
        let sec = sk.to_string();
        let key_path = dir.join(format!("{stem}.key"));
        let pub_path = dir.join(format!("{stem}.pub"));
        fs::write(
            &key_path,
            format!("# post-quantum key\n{}\n", sec.expose_secret()),
        )
        .unwrap();
        fs::write(&pub_path, format!("{}\n", sk.to_public())).unwrap();
        (key_path, pub_path)
    }

    fn ids_of(key_path: &Path) -> Arc<AgeIdentities> {
        Arc::new(AgeIdentities::from_file(key_path).unwrap())
    }

    fn tree(dir: &Path) -> PathBuf {
        let d = dir.join("mydir");
        fs::create_dir_all(d.join("sub")).unwrap();
        fs::write(d.join("top.txt"), b"top secret data").unwrap();
        fs::write(d.join("sub/deep.txt"), b"deep secret data").unwrap();
        fs::create_dir(d.join("empty")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("top.txt", d.join("link")).unwrap();
        d
    }

    fn assert_tree(out: &Path) {
        assert_eq!(
            fs::read(out.join("mydir/top.txt")).unwrap(),
            b"top secret data"
        );
        assert_eq!(
            fs::read(out.join("mydir/sub/deep.txt")).unwrap(),
            b"deep secret data"
        );
        assert!(out.join("mydir/empty").is_dir());
        assert!(!out.join("mydir/link").exists()); // links listed, never extracted
    }

    fn single_opts(format: Format, pub_path: &Path) -> PackOptions {
        PackOptions {
            format,
            age_pub: Some(pub_path.to_owned()),
            ..PackOptions::default()
        }
    }

    fn no_temp_left(dir: &Path) -> bool {
        fs::read_dir(dir).unwrap().all(|e| {
            !e.unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".tc-tmp-")
        })
    }

    #[test]
    fn format_detect_stem_and_is_age() {
        for (name, fmt, stem) in [
            ("a.tar.gz.age", Format::TarAge(Codec::Gz), "a"),
            ("a.TAR.XZ.AGE", Format::TarAge(Codec::Xz), "a"),
            ("notes.txt.age", Format::SingleAge, "notes.txt"),
            ("a.tar.gz", Format::Tar(Codec::Gz), "a"),
            ("a.gz", Format::Single(Codec::Gz), "a"),
        ] {
            assert_eq!(Format::detect(Path::new(name)), Some(fmt), "{name}");
            assert_eq!(
                Format::stem(Path::new(name)).as_deref(),
                Some(stem),
                "{name}"
            );
            assert_eq!(
                fmt.is_age(),
                matches!(fmt, Format::TarAge(_) | Format::SingleAge)
            );
        }
        assert_eq!(
            Format::detect(Path::new("a.zip.age")),
            Some(Format::SingleAge)
        );
        assert_eq!(
            Format::detect(Path::new("a.tar.age")),
            Some(Format::SingleAge)
        );
    }

    #[test]
    fn tar_age_gz_and_xz_roundtrip_and_multiple_recipients() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tree(tmp.path());
        let (k1, p1) = x25519_keys(tmp.path(), "k1");
        let (k2, p2) = x25519_keys(tmp.path(), "k2");
        let (wrong_k, _) = x25519_keys(tmp.path(), "wrong");
        let multi = tmp.path().join("multi.pub");
        fs::write(
            &multi,
            format!(
                "# first\r\n{}\r\n\r\n{}\n",
                fs::read_to_string(&p1).unwrap().trim(),
                fs::read_to_string(&p2).unwrap().trim()
            ),
        )
        .unwrap();
        validate_pub_file(&multi).unwrap();

        let (p, c) = no();
        let ids1 = ids_of(&k1);
        let ids2 = ids_of(&k2);
        let wrong = ids_of(&wrong_k);

        for (ext, fmt, level, extreme) in [
            ("tar.gz.age", Format::TarAge(Codec::Gz), 6, false),
            ("tar.xz.age", Format::TarAge(Codec::Xz), 9, true),
        ] {
            let target = tmp.path().join(format!("out.{ext}"));
            let opts = PackOptions {
                format: fmt,
                level,
                extreme,
                age_pub: Some(multi.clone()),
                password: None,
            };
            pack(std::slice::from_ref(&d), &target, opts, &p, &c).unwrap();

            // ciphertext without key must fail cleanly
            assert!(Archive::open(&target, &p, &c).is_err());
            ids1.check_archive(&target).unwrap();
            ids2.check_archive(&target).unwrap();
            assert!(wrong.check_archive(&target).is_err());

            let a = Archive::open_with_age(&target, Some(ids1.clone()), &p, &c).unwrap();
            assert!(format!("{a:?}").contains("redacted"));
            let out = tmp.path().join(format!("out-{ext}"));
            a.unpack(&out, &p, &c).unwrap();
            assert_tree(&out);
            // second recipient can also open and extract single entries
            let b = Archive::open_with_age(&target, Some(ids2.clone()), &p, &c).unwrap();
            let (_t, f) = b.extract_temp("mydir/sub/deep.txt", 100, &p, &c).unwrap();
            assert_eq!(fs::read(f).unwrap(), b"deep secret data");
            // unpack again refuses top-level name, leaves source intact
            let before = fs::metadata(&target).unwrap().len();
            assert!(a.unpack(&out, &p, &c).is_err());
            assert_eq!(fs::metadata(&target).unwrap().len(), before);
            // wrong key rejected by open too
            assert!(Archive::open_with_age(&target, Some(wrong.clone()), &p, &c).is_err());
        }
    }

    #[test]
    fn pq_recipients_and_combined_identity_file() {
        let tmp = tempfile::tempdir().unwrap();
        let one = tmp.path().join("hello.txt");
        fs::write(&one, b"post quantum payload").unwrap();
        let (pk, pp) = pq_keys(tmp.path(), "pq");
        let (xk, xp) = x25519_keys(tmp.path(), "x");
        let (p, c) = no();

        let target = tmp.path().join("hello.txt.age");
        pack(
            std::slice::from_ref(&one),
            &target,
            single_opts(Format::SingleAge, &pp),
            &p,
            &c,
        )
        .unwrap();

        // identity file holding both a classic and a PQ key decrypts a PQ-only file
        let both = tmp.path().join("both.key");
        fs::copy(&xk, &both).unwrap();
        let mut f = fs::OpenOptions::new().append(true).open(&both).unwrap();
        f.write_all(fs::read_to_string(&pk).unwrap().as_bytes())
            .unwrap();
        drop(f);
        let ids = ids_of(&both);
        ids.check_archive(&target).unwrap();
        let mut plain = Vec::new();
        ids.decrypt_stream(File::open(&target).unwrap())
            .unwrap()
            .read_to_end(&mut plain)
            .unwrap();
        assert_eq!(plain, b"post quantum payload");
        // classic-only key fails on PQ archive
        assert!(ids_of(&xk).check_archive(&target).is_err());

        // classic pack works on its own
        let target2 = tmp.path().join("hello2.txt.age");
        pack(
            std::slice::from_ref(&one),
            &target2,
            single_opts(Format::SingleAge, &xp),
            &p,
            &c,
        )
        .unwrap();
        ids_of(&xk).check_archive(&target2).unwrap();
        assert!(ids_of(&pk).check_archive(&target2).is_err());
    }

    #[test]
    fn mixed_classic_and_pq_recipients_error_cleanly() {
        let tmp = tempfile::tempdir().unwrap();
        let one = tmp.path().join("one.txt");
        fs::write(&one, b"x").unwrap();
        let (_, xp) = x25519_keys(tmp.path(), "x");
        let (_, pp) = pq_keys(tmp.path(), "pq");
        let mixed = tmp.path().join("mixed.pub");
        fs::copy(&xp, &mixed).unwrap();
        let mut f = fs::OpenOptions::new().append(true).open(&mixed).unwrap();
        f.write_all(fs::read_to_string(&pp).unwrap().as_bytes())
            .unwrap();
        drop(f);
        // file parses fine (each line is a valid recipient)...
        validate_pub_file(&mixed).unwrap();
        // ...but age label rules refuse mixing them in one Encryptor; target untouched
        let target = tmp.path().join("mixed.age");
        let (p, c) = no();
        let e: Error = pack(
            std::slice::from_ref(&one),
            &target,
            single_opts(Format::SingleAge, &mixed),
            &p,
            &c,
        )
        .unwrap_err();
        assert!(!e.to_string().is_empty());
        assert!(!target.exists());
        assert!(no_temp_left(tmp.path()));
    }

    #[test]
    fn single_age_is_raw_file_not_tar_and_handles_empty() {
        let tmp = tempfile::tempdir().unwrap();
        let (key_path, pub_path) = x25519_keys(tmp.path(), "k");
        let ids = ids_of(&key_path);
        let (p, c) = no();

        let src = tmp.path().join("notes.txt");
        fs::write(&src, b"raw bytes, no tar header").unwrap();
        let target = tmp.path().join("notes.txt.age");
        pack(
            std::slice::from_ref(&src),
            &target,
            single_opts(Format::SingleAge, &pub_path),
            &p,
            &c,
        )
        .unwrap();

        // raw stream is the plain text itself (no tar / gzip wrapping)
        let mut s = String::new();
        ids.decrypt_stream(File::open(&target).unwrap())
            .unwrap()
            .read_to_string(&mut s)
            .unwrap();
        assert_eq!(s, "raw bytes, no tar header");

        let a = Archive::open_with_age(&target, Some(ids), &p, &c).unwrap();
        assert_eq!(a.items.len(), 1);
        assert_eq!(a.items[0].path, "notes.txt");
        assert_eq!(Format::stem(&target).as_deref(), Some("notes.txt"));
        let out = tmp.path().join("out");
        a.unpack(&out, &p, &c).unwrap();
        assert_eq!(
            fs::read(out.join("notes.txt")).unwrap(),
            b"raw bytes, no tar header"
        );

        // empty 0-byte file still finishes age stream with valid last chunk
        let empty = tmp.path().join("empty.bin");
        fs::write(&empty, b"").unwrap();
        let etarget = tmp.path().join("empty.bin.age");
        pack(
            std::slice::from_ref(&empty),
            &etarget,
            single_opts(Format::SingleAge, &pub_path),
            &p,
            &c,
        )
        .unwrap();
        let ea = Archive::open_with_age(&etarget, Some(ids_of(&key_path)), &p, &c).unwrap();
        let (_t, f) = ea.extract_temp("empty.bin", u64::MAX, &p, &c).unwrap();
        assert_eq!(fs::metadata(&f).unwrap().len(), 0);

        // directories / multiple files refused by SingleAge
        let d = tmp.path().join("adir");
        fs::create_dir(&d).unwrap();
        for srcs in [vec![d], vec![src.clone(), empty.clone()]] {
            let bad = tmp.path().join(format!("bad-{}.age", srcs.len()));
            assert!(
                pack(
                    &srcs,
                    &bad,
                    single_opts(Format::SingleAge, &pub_path),
                    &p,
                    &c,
                )
                .is_err()
            );
            assert!(!bad.exists());
        }
        assert!(no_temp_left(tmp.path()));
    }

    #[test]
    fn ascii_armored_age_archives_auto_detected()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir().unwrap();
        let (k, pub_path) = x25519_keys(tmp.path(), "arm");
        let (p, c) = no();
        let plain_tar_gz = tmp.path().join("src.tar.gz");
        let d = tree(tmp.path());
        pack(
            std::slice::from_ref(&d),
            &plain_tar_gz,
            PackOptions {
                format: Format::Tar(Codec::Gz),
                ..PackOptions::default()
            },
            &p,
            &c,
        )?;

        let pub_text = fs::read_to_string(&pub_path)?;
        let line = pub_text
            .lines()
            .find(|l| l.starts_with("age1"))
            .ok_or("missing age1 line")?;
        #[allow(deprecated)]
        let recipient = line.parse::<::age::x25519::Recipient>()?;
        let armored_file = tmp.path().join("armored.tar.gz.age");
        let armor_w = ::age::armor::ArmoredWriter::wrap_output(
            File::create(&armored_file)?,
            ::age::armor::Format::AsciiArmor,
        )?;
        #[allow(deprecated)]
        let enc =
            ::age::Encryptor::with_recipients([&recipient as &dyn ::age::Recipient].into_iter())?;
        let mut stream = enc.wrap_output(armor_w)?;
        let mut inner = File::open(&plain_tar_gz)?;
        io::copy(&mut inner, &mut stream)?;
        let armor_w = stream.finish()?;
        let mut f = armor_w.finish()?;
        f.flush()?;

        let head = fs::read_to_string(&armored_file)?;
        assert!(head.starts_with("-----BEGIN AGE ENCRYPTED FILE-----"));

        let ids = ids_of(&k);
        ids.check_archive(&armored_file)?;
        let a = Archive::open_with_age(&armored_file, Some(ids), &p, &c)?;
        let out = tmp.path().join("armored-out");
        a.unpack(&out, &p, &c)?;
        assert_tree(&out);
        Ok(())
    }

    fn no_leftovers_or(dir: &Path, names: &[&str]) -> bool {
        no_temp_left(dir) && names.iter().all(|n| !dir.join(n).exists())
    }

    #[test]
    fn never_overwrites_bad_pub_and_cancel_leave_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tree(tmp.path());
        let (_k, pub_path) = x25519_keys(tmp.path(), "k");
        let (p, c) = no();
        let keep = tmp.path().join("keep.tar.gz.age");
        fs::write(&keep, b"precious existing data").unwrap();
        assert!(
            pack(
                std::slice::from_ref(&d),
                &keep,
                single_opts(Format::TarAge(Codec::Gz), &pub_path),
                &p,
                &c,
            )
            .is_err()
        );
        assert_eq!(fs::read(&keep).unwrap(), b"precious existing data");

        // missing / dir / non-utf8-less pub path: fails before creating any temp or target
        for (i, bad) in [tmp.path().join("nope.pub"), tmp.path().to_owned()]
            .into_iter()
            .enumerate()
        {
            let t = tmp.path().join(format!("nokey{i}.tar.gz.age"));
            assert!(
                pack(
                    std::slice::from_ref(&d),
                    &t,
                    single_opts(Format::TarAge(Codec::Gz), &bad),
                    &p,
                    &c,
                )
                .is_err()
            );
            assert!(!t.exists());
        }

        // cancel during walk: no target, no .tc-tmp-* left
        c.store(true, Ordering::Relaxed);
        let cancelled = tmp.path().join("cancelled.tar.gz.age");
        assert!(matches!(
            pack(
                std::slice::from_ref(&d),
                &cancelled,
                single_opts(Format::TarAge(Codec::Gz), &pub_path),
                &p,
                &c,
            ),
            Err(Error::Cancelled)
        ));
        assert!(no_leftovers_or(tmp.path(), &["cancelled.tar.gz.age"]));
    }

    #[test]
    fn cancel_and_truncation_fail_cleanly_on_unpack() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tree(tmp.path());
        let (k, pub_path) = x25519_keys(tmp.path(), "k");
        // incompressible 64 KiB so the archive body extends well past the age header
        let mut state = 0x1234_5678_9abc_def0u64;
        let mut buf = vec![0u8; 65_536];
        for b in &mut buf {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            *b = (state & 0xff) as u8;
        }
        fs::write(d.join("noise.bin"), &buf).unwrap();
        let (p, c) = no();
        let target = tmp.path().join("valid.tar.gz.age");
        pack(
            std::slice::from_ref(&d),
            &target,
            single_opts(Format::TarAge(Codec::Gz), &pub_path),
            &p,
            &c,
        )
        .unwrap();
        let ids = ids_of(&k);
        let a = Archive::open_with_age(&target, Some(ids.clone()), &p, &c).unwrap();
        c.store(true, Ordering::Relaxed);
        let dest = tmp.path().join("partial-out");
        assert!(matches!(a.unpack(&dest, &p, &c), Err(Error::Cancelled)));
        assert!(!dest.join("mydir/top.txt").exists());
        c.store(false, Ordering::Relaxed);

        // corrupt header: precheck fails
        let corrupt_hdr = tmp.path().join("hdr.tar.gz.age");
        fs::copy(&target, &corrupt_hdr).unwrap();
        let mut f = fs::OpenOptions::new()
            .write(true)
            .open(&corrupt_hdr)
            .unwrap();
        f.seek(SeekFrom::Start(40)).unwrap();
        f.write_all(b"XXXXXXXXXX").unwrap();
        assert!(ids.check_archive(&corrupt_hdr).is_err());
        assert!(Archive::open_with_age(&corrupt_hdr, Some(ids.clone()), &p, &c).is_err());

        // truncated payload after intact header: precheck passes, open/unpack fails, source kept
        let len = fs::metadata(&target).unwrap().len();
        let trunc = tmp.path().join("trunc.tar.gz.age");
        fs::copy(&target, &trunc).unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(&trunc)
            .unwrap()
            .set_len(len / 2)
            .unwrap();
        ids.check_archive(&trunc).unwrap();
        assert!(Archive::open_with_age(&trunc, Some(ids), &p, &c).is_err());
        assert!(fs::metadata(&target).unwrap().len() == len);
    }

    #[test]
    fn sparse_large_streaming_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let (k, pub_path) = x25519_keys(tmp.path(), "sp");
        let sparse = tmp.path().join("big.bin");
        const SIZE: u64 = 32 * 1024 * 1024;
        {
            let mut f = File::create(&sparse).unwrap();
            f.write_all(b"HEAD").unwrap();
            f.seek(SeekFrom::Start(SIZE - 4)).unwrap();
            f.write_all(b"TAIL").unwrap();
        }
        let target = tmp.path().join("big.bin.age");
        let (p, c) = no();
        pack(
            std::slice::from_ref(&sparse),
            &target,
            single_opts(Format::SingleAge, &pub_path),
            &p,
            &c,
        )
        .unwrap();
        let a = Archive::open_with_age(&target, Some(ids_of(&k)), &p, &c).unwrap();
        let out = tmp.path().join("out");
        a.unpack(&out, &p, &c).unwrap();
        let unpacked = out.join("big.bin");
        assert_eq!(fs::metadata(&unpacked).unwrap().len(), SIZE);
        let mut f = File::open(&unpacked).unwrap();
        let mut head = [0u8; 4];
        f.read_exact(&mut head).unwrap();
        assert_eq!(&head, b"HEAD");
        f.seek(SeekFrom::Start(SIZE - 4)).unwrap();
        let mut tail = [0u8; 4];
        f.read_exact(&mut tail).unwrap();
        assert_eq!(&tail, b"TAIL");
    }

    #[test]
    fn key_errors_report_line_numbers_not_contents() {
        let tmp = tempfile::tempdir().unwrap();
        let bad_pub = tmp.path().join("bad.pub");
        fs::write(&bad_pub, b"# comment\n\nTOPSECRET_TOKEN_SHOULD_NOT_LEAK\n").unwrap();
        let e = validate_pub_file(&bad_pub).unwrap_err().to_string();
        assert!(e.contains("line 3"), "{e}");
        assert!(!e.contains("TOPSECRET_TOKEN_SHOULD_NOT_LEAK"), "{e}");

        fs::write(&bad_pub, b"# only comments\n\n").unwrap();
        assert!(validate_pub_file(&bad_pub).is_err());
        fs::write(&bad_pub, b"").unwrap();
        assert!(validate_pub_file(&bad_pub).is_err());
        assert!(validate_pub_file(&tmp.path().join("missing.pub")).is_err());
        assert!(validate_pub_file(tmp.path()).is_err());

        let bad_key = tmp.path().join("bad.key");
        fs::write(&bad_key, b"# key\nSECRET_LEAK_MARKER\n").unwrap();
        let e = AgeIdentities::from_file(&bad_key).unwrap_err().to_string();
        assert!(e.contains("line 2"), "{e}");
        assert!(!e.contains("SECRET_LEAK_MARKER"), "{e}");
        assert!(AgeIdentities::from_file(&tmp.path().join("missing.key")).is_err());
        assert!(AgeIdentities::from_file(tmp.path()).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_key_paths_work() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let tmp = tempfile::tempdir().unwrap();
        let (k, pub_path) = x25519_keys(tmp.path(), "u");
        let weird_pub = tmp.path().join(OsStr::from_bytes(b"pub-\xff.bin"));
        let weird_key = tmp.path().join(OsStr::from_bytes(b"key-\xff.bin"));
        // APFS refuses non-UTF-8 names: nothing to test there
        if fs::write(tmp.path().join(OsStr::from_bytes(b"probe-\xff")), b"x").is_err() {
            return;
        }
        fs::copy(&pub_path, &weird_pub).unwrap();
        fs::copy(&k, &weird_key).unwrap();
        validate_pub_file(&weird_pub).unwrap();
        let ids = Arc::new(AgeIdentities::from_file(&weird_key).unwrap());

        let src = tmp.path().join("data.txt");
        fs::write(&src, b"non-utf8 key path").unwrap();
        let target = tmp.path().join("data.txt.age");
        let (p, c) = no();
        pack(
            std::slice::from_ref(&src),
            &target,
            single_opts(Format::SingleAge, &weird_pub),
            &p,
            &c,
        )
        .unwrap();
        ids.check_archive(&target).unwrap();
        assert!(Archive::open(&target, &p, &c).is_err());
    }

    #[test]
    fn oversized_key_files_are_refused_not_truncated() {
        let tmp = tempfile::tempdir().unwrap();
        let (k1, p1) = x25519_keys(tmp.path(), "a");
        let (k2, p2) = x25519_keys(tmp.path(), "b");

        // positive control: two keys in one file load both identities
        let two_pub = tmp.path().join("two.pub");
        let mut pub_body = fs::read(&p1).unwrap();
        pub_body.extend_from_slice(&fs::read(&p2).unwrap());
        fs::write(&two_pub, &pub_body).unwrap();
        validate_pub_file(&two_pub).unwrap();

        let two_key = tmp.path().join("two.key");
        let mut key_body = fs::read(&k1).unwrap();
        key_body.extend_from_slice(&fs::read(&k2).unwrap());
        fs::write(&two_key, &key_body).unwrap();
        let ids = AgeIdentities::from_file(&two_key).unwrap();
        assert_eq!(ids.0.len(), 2);

        // exactly at the limit is fine when padded by a comment
        let mut at_limit = pub_body.clone();
        let pad = KEY_FILE_LIMIT as usize - at_limit.len() - 2;
        at_limit.extend_from_slice(b"#");
        at_limit.extend(std::iter::repeat_n(b'x', pad));
        at_limit.push(b'\n');
        assert_eq!(at_limit.len() as u64, KEY_FILE_LIMIT);
        fs::write(&two_pub, &at_limit).unwrap();
        validate_pub_file(&two_pub).unwrap();

        // key1 + huge comment crossing the limit + key2: never silently drop key2
        let mut over_pub = pub_body.clone();
        over_pub.extend_from_slice(b"\n#");
        over_pub.extend(std::iter::repeat_n(b'z', KEY_FILE_LIMIT as usize));
        over_pub.extend_from_slice(&fs::read(&p2).unwrap());
        fs::write(&two_pub, &over_pub).unwrap();
        let e = validate_pub_file(&two_pub).unwrap_err().to_string();
        assert!(e.contains("too large"), "{e}");

        let mut over_key = key_body.clone();
        over_key.extend_from_slice(b"\n#");
        over_key.extend(std::iter::repeat_n(b'z', KEY_FILE_LIMIT as usize));
        over_key.extend_from_slice(&fs::read(&k2).unwrap());
        fs::write(&two_key, &over_key).unwrap();
        let e = AgeIdentities::from_file(&two_key).unwrap_err().to_string();
        assert!(e.contains("too large"), "{e}");
    }

    #[cfg(unix)] // FIFOs are Unix-only; mkfifo tool works on Linux and macOS
    #[test]
    fn fifo_key_paths_are_refused_without_blocking() {
        let tmp = tempfile::tempdir().unwrap();
        let (k, _p) = x25519_keys(tmp.path(), "ok");
        let ids = AgeIdentities::from_file(&k).unwrap();
        let fifo = tmp.path().join("pipe");
        let made = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap();
        assert!(made.success());
        // each of these would block forever if a FIFO were opened for reading
        assert!(validate_pub_file(&fifo).is_err());
        assert!(AgeIdentities::from_file(&fifo).is_err());
        assert!(ids.check_archive(&fifo).is_err());
    }
}
