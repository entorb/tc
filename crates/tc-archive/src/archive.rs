//! Read-only archive browsing: zip (incl. `.jar`, `.apk`, office `.docx`/`.xlsx`/`.pptx`/`.odt`/`.ods`/`.odp`),
//! tar (plain, gz, bz2, xz, zst), 7z, rar, cab, deb, rpm and single `.gz`, `.bz2`, `.xz`, `.zst`, `.lz4`, `.br` files.
//!
//! The entry list is read once; file data is only streamed out on demand. Entry names are
//! sanitized when listed (absolute paths and `..` are dropped), only regular files and
//! directories are ever written, so extraction cannot leave its target (zip-slip).

use std::collections::HashMap;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::ops;
use crate::{Error, Result, io_err};
pub use tempfile::TempDir;
use zeroize::Zeroize;

mod age;
mod cab;
mod deb;
#[cfg(test)]
mod golden;
mod lz4;
mod pack;
mod rar;
mod rpm;
mod sevenz;
mod zstd;
pub use age::{AgeIdentities, validate_pub_file};
pub use pack::{PackOptions, pack};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    None,
    Gz,
    Bz2,
    Xz,
    Zst,
    Lz4,
    Br,
}

/// Supported archive kinds; a new backend (SSH, FTP) would add its own listing and extraction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Zip,
    Tar(Codec),
    /// One compressed file.
    Single(Codec),
    /// `tar` compressed with `Codec` (gz or xz), then age-encrypted.
    TarAge(Codec),
    /// One raw file, age-encrypted without tar or compression wrapper.
    SingleAge,
    Rar,
    SevenZ,
    Cab,
    Deb,
    Rpm,
}

/// Archive name endings, longest first where one ends another (`.tar.gz` before `.gz`).
const SUFFIXES: [(&str, Format); 33] = [
    (".tar.gz.age", Format::TarAge(Codec::Gz)),
    (".tar.xz.age", Format::TarAge(Codec::Xz)),
    (".age", Format::SingleAge),
    (".zip", Format::Zip),
    (".tar.gz", Format::Tar(Codec::Gz)),
    (".tgz", Format::Tar(Codec::Gz)),
    (".tar.bz2", Format::Tar(Codec::Bz2)),
    (".tbz2", Format::Tar(Codec::Bz2)),
    (".tbz", Format::Tar(Codec::Bz2)),
    (".tar.xz", Format::Tar(Codec::Xz)),
    (".txz", Format::Tar(Codec::Xz)),
    (".tar.zst", Format::Tar(Codec::Zst)),
    (".tzst", Format::Tar(Codec::Zst)),
    (".zst", Format::Single(Codec::Zst)),
    (".tar", Format::Tar(Codec::None)),
    (".gz", Format::Single(Codec::Gz)),
    (".bz2", Format::Single(Codec::Bz2)),
    (".xz", Format::Single(Codec::Xz)),
    (".lz4", Format::Single(Codec::Lz4)),
    (".br", Format::Single(Codec::Br)),
    (".rar", Format::Rar),
    (".7z", Format::SevenZ),
    (".cab", Format::Cab),
    (".deb", Format::Deb),
    (".rpm", Format::Rpm),
    (".jar", Format::Zip),
    (".apk", Format::Zip),
    (".docx", Format::Zip),
    (".xlsx", Format::Zip),
    (".pptx", Format::Zip),
    (".odt", Format::Zip),
    (".ods", Format::Zip),
    (".odp", Format::Zip),
];

/// ZIP-based office suffixes (without dot): colored as archives, browsed with Right; Enter
/// still opens the desktop application. Legacy `.doc`/`.xls`/`.ppt` are OLE, not zip.
pub const OFFICE_ZIP_EXTS: [&str; 6] = ["docx", "xlsx", "pptx", "odt", "ods", "odp"];

/// Whether `path` has a ZIP-based office extension (`.docx` etc.).
pub fn is_office_zip(path: &Path) -> bool {
    path.extension()
        .and_then(std::ffi::OsStr::to_str)
        .is_some_and(|e| OFFICE_ZIP_EXTS.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

impl Format {
    /// By file name extension.
    pub fn detect(name: &Path) -> Option<Self> {
        split(name).map(|(_, f)| f)
    }

    /// File name without its archive ending (`a.tar.gz` gives `a`); `None` when no archive.
    pub fn stem(name: &Path) -> Option<String> {
        split(name).map(|(stem, _)| stem)
    }

    /// Whether the archive is age-encrypted (`.tar.gz.age`, `.tar.xz.age`, `.age`).
    pub fn is_age(self) -> bool {
        matches!(self, Format::TarAge(_) | Format::SingleAge)
    }

    /// Whether `pack` can create archives of this format (the rest are read-only).
    pub const fn can_pack(self) -> bool {
        match self {
            Format::Zip | Format::SingleAge | Format::SevenZ => true,
            Format::Tar(c) | Format::Single(c) | Format::TarAge(c) => {
                matches!(c, Codec::None | Codec::Gz | Codec::Bz2 | Codec::Xz)
            }
            Format::Rar | Format::Cab | Format::Deb | Format::Rpm => false,
        }
    }

    /// Whether `pack` can encrypt archives of this format with a password (`zip` AES-256, `7z` AES-256).
    pub const fn can_pack_password(self) -> bool {
        matches!(self, Format::Zip | Format::SevenZ)
    }
}

fn split(name: &Path) -> Option<(String, Format)> {
    let n = name.file_name()?.to_string_lossy();
    let lower = n.to_lowercase();
    let (suffix, f) = SUFFIXES.iter().find(|(s, _)| lower.ends_with(s))?;
    // the ending is ASCII, so it is as long in the original name
    let stem = n.get(..n.len().checked_sub(suffix.len())?)?;
    Some((stem.to_owned(), *f))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ItemSource {
    Main,
    Control,
}

#[derive(Debug)]
pub struct Item {
    /// Sanitized, `/` separated, no leading or trailing slash.
    pub path: String,
    /// Position in the archive, used to find the entry again when extracting.
    index: usize,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub is_dir: bool,
    /// Symlink or hard link: listed, never extracted.
    pub link: bool,
    /// Which stream of a multi-part archive (`.deb`) holds it.
    src: ItemSource,
}

struct ArchivePassword(Vec<u8>);

impl Drop for ArchivePassword {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl fmt::Debug for ArchivePassword {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

/// Entry of an archive directory listing (`Archive::list`).
#[derive(Debug, Clone)]
pub struct Entry {
    pub name: std::ffi::OsString,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
}

#[derive(Debug)]
pub struct Archive {
    pub file: PathBuf,
    format: Format,
    pub items: Vec<Item>,
    identities: Option<Arc<AgeIdentities>>,
    password: Option<Arc<ArchivePassword>>,
}

fn err(e: impl ToString) -> Error {
    Error::Archive(e.to_string())
}

/// Listing metadata ceilings: retained items and aggregate path bytes.
pub(super) const MAX_LIST_ITEMS: usize = 500_000;
pub(super) const MAX_LIST_NAME_BYTES: usize = 128 * 1024 * 1024;

/// Rejects growing a listing past the item-count or aggregate-name-byte budget.
pub(super) fn check_list_budget(count: usize, name_bytes: usize) -> Result<()> {
    if count >= MAX_LIST_ITEMS || name_bytes > MAX_LIST_NAME_BYTES {
        return Err(err("archive entry list exceeds metadata budget"));
    }
    Ok(())
}

/// Counts compressed bytes read, as listing progress.
struct Counting<'a, R>(R, &'a AtomicU64);

impl<R: Read> Read for Counting<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.0.read(buf)?;
        self.1.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }
}

impl<R: Seek> Seek for Counting<'_, R> {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.0.seek(pos)
    }
}

/// Where `path` lands when `inner` is extracted to `dest`; `None` when it is outside `inner`.
fn target_in(path: &str, inner: &str, dest: &Path) -> Option<PathBuf> {
    if path == inner {
        Some(dest.to_owned())
    } else {
        Some(dest.join(path.strip_prefix(inner)?.strip_prefix('/')?))
    }
}

/// `None` for names that are empty, absolute or climb out with `..`.
fn sanitize(raw: &[u8]) -> Option<String> {
    let s = String::from_utf8_lossy(raw);
    // on Windows `\` separates too: `a\b` must not stay one name inside `a`'s directory
    let s = if cfg!(windows) {
        s.replace('\\', "/")
    } else {
        s.into_owned()
    };
    if s.starts_with('/') || s.contains('\0') {
        return None;
    }
    let mut parts = Vec::new();
    for c in s.split('/') {
        match c {
            "" | "." => {}
            ".." => return None,
            c => parts.push(c),
        }
    }
    let p = parts.join("/");
    let ok = !p.is_empty()
        && Path::new(&p)
            .components()
            .all(|c| matches!(c, Component::Normal(_)));
    ok.then_some(p)
}

/// Zip stores local time without zone; shown as if UTC.
// shortcut: zone ignored, upgrade if mtimes off by hours matter
fn dos_time(d: zip::DateTime) -> Option<SystemTime> {
    let (y, m, day) = (
        i64::from(d.year()),
        i64::from(d.month()),
        i64::from(d.day()),
    );
    let y = if m <= 2 { y - 1 } else { y };
    let (era, yoe) = (y.div_euclid(400), y.rem_euclid(400));
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + day - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    let secs = days * 86_400
        + i64::from(d.hour()) * 3600
        + i64::from(d.minute()) * 60
        + i64::from(d.second());
    UNIX_EPOCH.checked_add(Duration::from_secs(u64::try_from(secs).ok()?))
}

fn unix_time(secs: u64) -> Option<SystemTime> {
    UNIX_EPOCH.checked_add(Duration::from_secs(secs))
}

/// DOS date and time bitfields (as in CAB).
fn dos_fields_time(date: u16, time: u16) -> Option<SystemTime> {
    let year = ((date >> 9) & 0x7f) + 1980;
    let d = zip::DateTime::from_date_and_time(
        year,
        ((date >> 5) & 0x0f) as u8,
        (date & 0x1f) as u8,
        ((time >> 11) & 0x1f) as u8,
        ((time >> 5) & 0x3f) as u8,
        ((time & 0x1f) * 2) as u8,
    )
    .ok()?;
    dos_time(d)
}

fn unix_ts_time(secs: i64, nanos: u32) -> Option<SystemTime> {
    if secs >= 0 {
        UNIX_EPOCH.checked_add(Duration::new(secs as u64, nanos))
    } else {
        UNIX_EPOCH
            .checked_sub(Duration::from_secs(secs.unsigned_abs()))?
            .checked_add(Duration::from_nanos(u64::from(nanos)))
    }
}

fn copy_capped(
    r: &mut impl Read,
    w: &mut impl Write,
    limit: u64,
    progress: &AtomicU64,
    cancel: &AtomicBool,
) -> Result<()> {
    let mut buf = vec![0; 64 * 1024];
    let mut total = 0u64;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        let n = r.read(&mut buf).map_err(err)?;
        if n == 0 {
            return Ok(());
        }
        total += n as u64;
        if total > limit {
            return Err(err("entry too large"));
        }
        w.write_all(&buf[..n]).map_err(err)?;
        progress.fetch_add(n as u64, Ordering::Relaxed);
    }
}

/// Stream `r` into a new file at `target` (never overwrites); a failure removes the partial file.
fn write_file(
    mut r: impl Read,
    target: &Path,
    modified: Option<SystemTime>,
    limit: u64,
    progress: &AtomicU64,
    cancel: &AtomicBool,
) -> Result<()> {
    if let Some(dir) = target.parent() {
        fs::create_dir_all(dir).map_err(io_err(dir))?;
    }
    let mut f = File::create_new(target).map_err(io_err(target))?;
    let res = copy_capped(&mut r, &mut f, limit, progress, cancel);
    if res.is_err() {
        drop(f);
        let _ = fs::remove_file(target);
    } else if let Some(t) = modified {
        let _ = f.set_modified(t);
    }
    res
}

fn map_zip_err(e: zip::result::ZipError) -> Error {
    match e {
        zip::result::ZipError::InvalidPassword => Error::BadPassword,
        zip::result::ZipError::UnsupportedArchive(m)
            if m == zip::result::ZipError::PASSWORD_REQUIRED =>
        {
            Error::PasswordRequired
        }
        other => err(other),
    }
}

fn open_zip(file: &Path) -> Result<zip::ZipArchive<BufReader<File>>> {
    let f = ops::open_regular(file).map_err(io_err(file))?;
    zip::ZipArchive::new(BufReader::new(f)).map_err(map_zip_err)
}

fn zip_needs_password(file: &Path, cancel: &AtomicBool) -> Result<bool> {
    let mut z = open_zip(file)?;
    for i in 0..z.len() {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        if z.by_index_raw(i).map_err(map_zip_err)?.encrypted() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Streams up to `limit` bytes to EOF (when entry fits), where Crc32Reader / AES HMAC runs;
/// a failure here is a wrong password or corrupt payload, reported as BadPassword for retry.
fn verify_zip_stream(r: &mut impl Read, limit: u64, cancel: &AtomicBool) -> Result<()> {
    let mut buf = [0u8; 64 * 1024];
    let mut left = limit;
    while left > 0 {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        let max = usize::try_from(left).unwrap_or(buf.len()).min(buf.len());
        match r.read(&mut buf[..max]) {
            Ok(0) => break,
            Ok(n) => left -= n as u64,
            Err(_) => {
                return Err(if cancel.load(Ordering::Relaxed) {
                    Error::Cancelled
                } else {
                    Error::BadPassword
                });
            }
        }
    }
    Ok(())
}

fn verify_zip_password(file: &Path, password: &[u8], cancel: &AtomicBool) -> Result<()> {
    const VERIFY_ENTRIES: usize = 32;
    const VERIFY_CAP: u64 = 8 * 1024 * 1024;
    let mut z = open_zip(file)?;
    let mut enc = Vec::new();
    for i in 0..z.len() {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        let e = z.by_index_raw(i).map_err(map_zip_err)?;
        if e.encrypted() {
            enc.push((i, e.is_dir(), e.size()));
        }
    }
    if enc.is_empty() {
        return Ok(());
    }
    // ZipCrypto header byte has a 1/256 false-positive chance; opening several entries plus
    // reading the smallest file entry to EOF (CRC32 / HMAC check) catches wrong passwords.
    for &(i, _, _) in enc.iter().take(VERIFY_ENTRIES) {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        drop(z.by_index_decrypt(i, password).map_err(map_zip_err)?);
    }
    let best = enc
        .iter()
        .filter(|(_, dir, _)| !dir)
        .min_by_key(|(_, _, size)| *size)
        .or_else(|| enc.iter().min_by_key(|(_, _, size)| *size))
        .map(|(i, _, _)| *i);
    if let Some(i) = best {
        let mut r = z.by_index_decrypt(i, password).map_err(map_zip_err)?;
        verify_zip_stream(&mut r, VERIFY_CAP, cancel)?;
    }
    Ok(())
}

fn extract_zip(
    a: &Archive,
    files: &HashMap<usize, (PathBuf, &Item)>,
    limit: u64,
    progress: &AtomicU64,
    cancel: &AtomicBool,
) -> Result<()> {
    let mut z = open_zip(&a.file)?;
    let pw = a.password.as_deref().map(|p| p.0.as_slice());
    let mut order: Vec<_> = files.keys().copied().collect();
    order.sort_unstable();
    for i in order {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        // zip discards `password` for unencrypted entries, so mixed zips work in one pass.
        let mut r = match pw {
            Some(pw) => z.by_index_decrypt(i, pw).map_err(map_zip_err)?,
            None => z.by_index(i).map_err(map_zip_err)?,
        };
        let (target, it) = &files[&i];
        write_file(&mut r, target, it.modified, limit, progress, cancel)?;
    }
    Ok(())
}

fn decode<'a>(codec: Codec, f: BufReader<impl Read + 'a>) -> Box<dyn Read + 'a> {
    match codec {
        Codec::None => Box::new(f),
        Codec::Gz => Box::new(flate2::bufread::MultiGzDecoder::new(f)),
        Codec::Bz2 => Box::new(bzip2::bufread::MultiBzDecoder::new(f)),
        Codec::Xz => Box::new(lzma_rust2::XzReader::new(f, true)),
        Codec::Zst => Box::new(zstd::MultiZstd::new(f)),
        Codec::Lz4 => Box::new(lz4::Lz4Multi::new(f)),
        Codec::Br => Box::new(brotli::Decompressor::new(f, 4096)),
    }
}

fn tar_item(
    h: &tar::Header,
    t: tar::EntryType,
    name: &[u8],
    index: usize,
    src: ItemSource,
    prefix: &str,
) -> Option<Item> {
    let link = t.is_symlink() || t.is_hard_link();
    // pax headers, devices etc. are not shown
    if !(t.is_dir() || t.is_file() || link) {
        return None;
    }
    let path = sanitize(name)?;
    Some(Item {
        path: format!("{prefix}{path}"),
        index,
        size: h.size().unwrap_or(0),
        modified: h.mtime().ok().and_then(unix_time),
        is_dir: t.is_dir(),
        link,
        src,
    })
}

/// Streams tar entries listed in `files` (by raw tar entry ordinal) into their targets.
fn extract_tar_into(
    stream: Box<dyn Read + '_>,
    files: &HashMap<usize, (PathBuf, &Item)>,
    limit: u64,
    progress: &AtomicU64,
    cancel: &AtomicBool,
) -> Result<()> {
    if files.is_empty() {
        return Ok(());
    }
    let mut left = files.len();
    let mut tar = tar::Archive::new(stream);
    for (i, e) in tar.entries().map_err(err)?.enumerate() {
        if left == 0 {
            break;
        }
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        let mut e = e.map_err(err)?;
        if let Some(f) = files.get(&i) {
            write_file(&mut e, &f.0, f.1.modified, limit, progress, cancel)?;
            left -= 1;
        }
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(Error::Cancelled);
    }
    Ok(())
}

impl Archive {
    fn stream<'a>(&self, codec: Codec, p: &'a AtomicU64) -> Result<Box<dyn Read + 'a>> {
        if self.format.is_age() {
            let ids = self
                .identities
                .as_ref()
                .ok_or_else(|| err("identity key required"))?;
            let f = Counting(
                ops::open_regular(&self.file).map_err(io_err(&self.file))?,
                p,
            );
            let plain = ids.decrypt_stream(f)?;
            return Ok(decode(codec, BufReader::new(plain)));
        }
        let f = Counting(File::open(&self.file).map_err(io_err(&self.file))?, p);
        Ok(decode(codec, BufReader::new(f)))
    }

    /// Read the entry list; `progress` counts compressed bytes read (tar, xz).
    pub fn open(file: &Path, progress: &AtomicU64, cancel: &AtomicBool) -> Result<Self> {
        Self::open_with_keys(file, None, None, progress, cancel)
    }

    /// Like [`Archive::open`], decrypting `.age` archives with `identities`.
    pub fn open_with_age(
        file: &Path,
        identities: Option<Arc<AgeIdentities>>,
        progress: &AtomicU64,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        Self::open_with_keys(file, identities, None, progress, cancel)
    }

    /// Like [`Archive::open`], with `identities` for `.age` and a UTF-8 `password` for
    /// password-protected `.zip` / `.rar` / `.7z`. The password is kept in memory only (wiped
    /// on drop), reused for later extraction of entries from this archive, and redacted from `Debug`.
    pub fn open_with_keys(
        file: &Path,
        identities: Option<Arc<AgeIdentities>>,
        password: Option<Vec<u8>>,
        progress: &AtomicU64,
        cancel: &AtomicBool,
    ) -> Result<Self> {
        let format = Format::detect(file).ok_or_else(|| err("unknown archive type"))?;
        if format.is_age() && identities.is_none() {
            return Err(err("identity key required"));
        }
        let password = password.map(|p| Arc::new(ArchivePassword(p)));
        let mut a = Self {
            file: file.to_owned(),
            format,
            items: Vec::new(),
            identities,
            password,
        };
        a.items = a.list_items(progress, cancel)?;
        Ok(a)
    }

    /// Whether `.zip`, `.rar` or `.7z` `file` needs a password to open or to read some entries.
    pub fn needs_password(file: &Path, cancel: &AtomicBool) -> Result<bool> {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        match Format::detect(file) {
            Some(Format::Zip) => zip_needs_password(file, cancel),
            Some(Format::SevenZ) => sevenz::needs_password(file, cancel),
            Some(Format::Rar) => rar::needs_password(file, cancel),
            _ => Ok(false),
        }
    }

    /// Checks a password for `.zip`, `.rar` or `.7z` `file` (bounded work: headers plus at most
    /// part of one encrypted member). Returns `Error::BadPassword` when it does not fit.
    pub fn verify_password(file: &Path, password: &[u8], cancel: &AtomicBool) -> Result<()> {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        match Format::detect(file) {
            Some(Format::Zip) => verify_zip_password(file, password, cancel),
            Some(Format::SevenZ) => sevenz::verify_password(file, password, cancel),
            Some(Format::Rar) => rar::verify_password(file, password, cancel),
            _ => Ok(()),
        }
    }

    fn list_items(&self, progress: &AtomicU64, cancel: &AtomicBool) -> Result<Vec<Item>> {
        match self.format {
            Format::Zip => self.list_zip(),
            Format::Tar(c) | Format::TarAge(c) => self.list_tar(c, progress, cancel),
            Format::Single(_) | Format::SingleAge => self.list_single(),
            Format::SevenZ => sevenz::list(self, progress, cancel),
            Format::Rar => rar::list(self, progress, cancel),
            Format::Cab => cab::list(self, progress, cancel),
            Format::Deb => deb::list(self, progress, cancel),
            Format::Rpm => rpm::list(self, progress, cancel),
        }
    }

    fn list_single(&self) -> Result<Vec<Item>> {
        let name = self.file.file_stem().unwrap_or_default().to_string_lossy();
        let path = sanitize(name.as_bytes()).ok_or_else(|| err("bad file name"))?;
        let modified = fs::metadata(&self.file).and_then(|m| m.modified()).ok();
        // size inside is unknown without decompressing everything
        Ok(vec![Item {
            path,
            index: 0,
            size: 0,
            modified,
            is_dir: false,
            link: false,
            src: ItemSource::Main,
        }])
    }

    fn list_zip(&self) -> Result<Vec<Item>> {
        let mut z = open_zip(&self.file)?;
        let mut items = Vec::with_capacity(z.len());
        for index in 0..z.len() {
            let e = z.by_index_raw(index).map_err(err)?;
            if let Some(path) = sanitize(e.name_raw()) {
                items.push(Item {
                    path,
                    index,
                    size: e.size(),
                    modified: e.last_modified().and_then(dos_time),
                    is_dir: e.is_dir(),
                    link: e.is_symlink(),
                    src: ItemSource::Main,
                });
            }
        }
        Ok(items)
    }

    // shortcut: tar.gz and tar.xz must decompress the whole stream to list, upgrade with a cache if reopening is slow
    fn list_tar(&self, c: Codec, progress: &AtomicU64, cancel: &AtomicBool) -> Result<Vec<Item>> {
        let mut items = Vec::new();
        let mut tar = tar::Archive::new(self.stream(c, progress)?);
        for (index, e) in tar.entries().map_err(err)?.enumerate() {
            if cancel.load(Ordering::Relaxed) {
                return Err(Error::Cancelled);
            }
            let e = e.map_err(err)?;
            let item = tar_item(
                e.header(),
                e.header().entry_type(),
                &e.path_bytes(),
                index,
                ItemSource::Main,
                "",
            );
            items.extend(item);
        }
        Ok(items)
    }

    /// Directory `sub` (`""` = root) as panel entries, unsorted, without "..".
    /// Directories missing as entries of their own are made up from the paths below them.
    pub fn list(&self, sub: &str) -> Vec<Entry> {
        let mut map: HashMap<&str, Entry> = HashMap::new();
        for it in &self.items {
            let rest = match sub {
                "" => it.path.as_str(),
                _ => match it.path.strip_prefix(sub).and_then(|r| r.strip_prefix('/')) {
                    Some(r) => r,
                    None => continue,
                },
            };
            let (name, nested) = rest
                .split_once('/')
                .map_or((rest, false), |(n, _)| (n, true));
            let dir = nested || it.is_dir;
            let e = map.entry(name).or_insert_with(|| Entry {
                name: name.into(),
                is_dir: dir,
                is_symlink: !dir && it.link,
                size: if dir { 0 } else { it.size },
                modified: it.modified,
            });
            if dir && !nested {
                e.modified = it.modified;
            }
        }
        map.into_values().collect()
    }

    /// In-archive path of a panel path below the archive file, e.g. `x.zip/a/b` gives `a/b`.
    pub fn inner_of(&self, path: &Path) -> Option<String> {
        let rel = path.strip_prefix(&self.file).ok()?;
        let parts: Vec<_> = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy())
            .collect();
        Some(parts.join("/"))
    }

    /// Write the entry `inner` (file, or directory with everything below) to `dest`, which must
    /// not exist yet. Files bigger than `limit` fail; `progress` counts bytes written.
    pub fn extract(
        &self,
        inner: &str,
        dest: &Path,
        limit: u64,
        progress: &AtomicU64,
        cancel: &AtomicBool,
    ) -> Result<()> {
        self.extract_tree(
            &[(inner.to_owned(), dest.to_owned())],
            limit,
            progress,
            cancel,
        )
    }

    /// Write every `(inner, dest)` pair in one pass over the archive. Each `inner` must be in
    /// the archive, checked before anything is written.
    fn extract_tree(
        &self,
        roots: &[(String, PathBuf)],
        limit: u64,
        progress: &AtomicU64,
        cancel: &AtomicBool,
    ) -> Result<()> {
        let mut files: HashMap<usize, (PathBuf, &Item)> = HashMap::new();
        let mut dirs = Vec::new();
        let mut found = vec![false; roots.len()];
        for it in &self.items {
            let hit = roots
                .iter()
                .enumerate()
                .find_map(|(n, (inner, dest))| Some((n, target_in(&it.path, inner, dest)?)));
            let Some((n, target)) = hit else { continue };
            found[n] = true;
            if it.is_dir {
                dirs.push(target);
            } else if !it.link {
                files.insert(it.index, (target, it));
            } else if it.path == roots[n].0 {
                return Err(err("links are not extracted"));
            }
        }
        if let Some(n) = found.iter().position(|f| !f) {
            return Err(err(format!("{}: not in archive", roots[n].0)));
        }
        for d in &dirs {
            fs::create_dir_all(d).map_err(io_err(d))?;
        }
        self.extract_from_map(&files, limit, progress, cancel)
    }

    fn extract_from_map(
        &self,
        files: &HashMap<usize, (PathBuf, &Item)>,
        limit: u64,
        progress: &AtomicU64,
        cancel: &AtomicBool,
    ) -> Result<()> {
        let put = |r: &mut dyn Read, (target, it): &(PathBuf, &Item)| {
            write_file(r, target, it.modified, limit, progress, cancel)
        };
        let sink = AtomicU64::new(0);
        match self.format {
            Format::Zip => extract_zip(self, files, limit, progress, cancel)?,
            Format::Tar(c) | Format::TarAge(c) => {
                extract_tar_into(self.stream(c, &sink)?, files, limit, progress, cancel)?;
            }
            Format::Single(c) => {
                let mut r = self.stream(c, &sink)?;
                if let Some(f) = files.get(&0) {
                    put(&mut r, f)?;
                }
            }
            Format::SingleAge => {
                let mut r = self.stream(Codec::None, &sink)?;
                if let Some(f) = files.get(&0) {
                    put(&mut r, f)?;
                }
            }
            Format::SevenZ => sevenz::extract(self, files, limit, progress, cancel)?,
            Format::Rar => rar::extract(self, files, limit, progress, cancel)?,
            Format::Cab => cab::extract(self, files, limit, progress, cancel)?,
            Format::Deb => deb::extract(self, files, limit, progress, cancel)?,
            Format::Rpm => rpm::extract(self, files, limit, progress, cancel)?,
        }
        Ok(())
    }

    /// Extract one entry into a fresh temp dir; returns the dir (delete on drop) and the file in it.
    pub fn extract_temp(
        &self,
        inner: &str,
        limit: u64,
        progress: &AtomicU64,
        cancel: &AtomicBool,
    ) -> Result<(TempDir, PathBuf)> {
        let tmp = tempfile::tempdir().map_err(err)?;
        let name = inner.rsplit('/').next().unwrap_or(inner);
        let file = tmp.path().join(name);
        self.extract(inner, &file, limit, progress, cancel)?;
        Ok((tmp, file))
    }

    /// Extract the panel paths `srcs` into one temp dir, each keeping its name; returns the
    /// extracted paths in the same order.
    pub fn extract_all(
        &self,
        srcs: &[PathBuf],
        cancel: &AtomicBool,
    ) -> Result<(TempDir, Vec<PathBuf>)> {
        let tmp = tempfile::tempdir().map_err(err)?;
        let progress = AtomicU64::new(0);
        let mut out = Vec::new();
        for (n, src) in srcs.iter().enumerate() {
            let inner = self.inner_of(src).ok_or_else(|| err("not in archive"))?;
            let name = src.file_name().ok_or_else(|| err("no name"))?;
            let dest = tmp.path().join(n.to_string()).join(name);
            self.extract(&inner, &dest, u64::MAX, &progress, cancel)?;
            out.push(dest);
        }
        Ok((tmp, out))
    }

    /// Everything into the directory `dest` (made if missing). Refuses before writing anything
    /// when a top-level name already exists there; `progress` counts bytes written.
    pub fn unpack(&self, dest: &Path, progress: &AtomicU64, cancel: &AtomicBool) -> Result<()> {
        let top = self.list("");
        if let Some(e) = top
            .iter()
            .find(|e| fs::symlink_metadata(dest.join(&e.name)).is_ok())
        {
            let name = dest.join(&e.name);
            return Err(err(format!("{} exists", name.display())));
        }
        fs::create_dir_all(dest).map_err(io_err(dest))?;
        // links are listed but never written
        let roots: Vec<_> = top
            .iter()
            .filter(|e| !e.is_symlink)
            .map(|e| (e.name.to_string_lossy().into_owned(), dest.join(&e.name)))
            .collect();
        self.extract_tree(&roots, u64::MAX, progress, cancel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_budget_caps_counts_and_name_bytes() {
        assert!(check_list_budget(0, 0).is_ok());
        assert!(check_list_budget(MAX_LIST_ITEMS - 1, MAX_LIST_NAME_BYTES).is_ok());
        assert!(check_list_budget(MAX_LIST_ITEMS, 0).is_err());
        assert!(check_list_budget(1, MAX_LIST_NAME_BYTES + 1).is_err());
    }

    fn no() -> (AtomicU64, AtomicBool) {
        (AtomicU64::new(0), AtomicBool::new(false))
    }

    fn open(p: &Path) -> Archive {
        let (a, b) = no();
        Archive::open(p, &a, &b).unwrap()
    }

    fn names(a: &Archive, sub: &str) -> Vec<String> {
        let mut v: Vec<_> = a
            .list(sub)
            .iter()
            .map(|e| {
                format!(
                    "{}{}",
                    e.name.to_string_lossy(),
                    if e.is_dir { "/" } else { "" }
                )
            })
            .collect();
        v.sort();
        v
    }

    /// Raw tar bytes with a normal tree, a zip-slip name, an absolute name and a non-UTF-8 name.
    fn tar_bytes() -> Vec<u8> {
        let mut b = tar::Builder::new(Vec::new());
        let mut add = |name: &[u8], data: &[u8]| {
            let mut h = tar::Header::new_gnu();
            h.set_size(data.len() as u64);
            h.set_mtime(1_700_000_000);
            h.set_mode(0o644);
            // raw name bytes: set_path would refuse `..`
            h.as_old_mut().name[..name.len()].copy_from_slice(name);
            h.set_cksum();
            b.append(&h, data).unwrap();
        };
        add(b"top.txt", b"top");
        add(b"d/e/deep.txt", b"deep");
        add(b"../evil", b"x");
        add(b"/abs", b"x");
        add(b"bad\xff.txt", b"raw");
        b.into_inner().unwrap()
    }

    fn check(a: &Archive) {
        assert_eq!(names(a, ""), ["bad\u{fffd}.txt", "d/", "top.txt"]);
        assert_eq!(names(a, "d"), ["e/"]); // d itself is implied
        assert_eq!(names(a, "d/e"), ["deep.txt"]);
        let top = a
            .list("")
            .into_iter()
            .find(|e| e.name == "top.txt")
            .unwrap();
        assert_eq!((top.size, top.modified), (3, unix_time(1_700_000_000)));
        let tmp = tempfile::tempdir().unwrap();
        let (p, c) = no();
        let out = tmp.path().join("out");
        a.extract("d", &out, u64::MAX, &p, &c).unwrap();
        assert_eq!(fs::read(out.join("e/deep.txt")).unwrap(), b"deep");
        let (_t, f) = a.extract_temp("top.txt", 10, &p, &c).unwrap();
        assert_eq!(fs::read(f).unwrap(), b"top");
        assert!(a.extract_temp("top.txt", 2, &p, &c).is_err()); // over the cap
        assert!(a.extract("../evil", &out, u64::MAX, &p, &c).is_err());
        assert!(!tmp.path().join("evil").exists());
    }

    #[test]
    fn tar_plain_gz_and_xz() {
        let tmp = tempfile::tempdir().unwrap();
        let raw = tar_bytes();
        let plain = tmp.path().join("a.tar");
        fs::write(&plain, &raw).unwrap();
        check(&open(&plain));

        let gz = tmp.path().join("a.tgz");
        let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        e.write_all(&raw).unwrap();
        fs::write(&gz, e.finish().unwrap()).unwrap();
        check(&open(&gz));

        let bz = tmp.path().join("a.tar.bz2");
        let mut e = bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::fast());
        e.write_all(&raw).unwrap();
        fs::write(&bz, e.finish().unwrap()).unwrap();
        check(&open(&bz));

        let xz = tmp.path().join("a.tar.xz");
        let mut w =
            lzma_rust2::XzWriter::new(Vec::new(), lzma_rust2::XzOptions::with_preset(1)).unwrap();
        w.write_all(&raw).unwrap();
        fs::write(&xz, w.finish().unwrap()).unwrap();
        check(&open(&xz));
    }

    #[test]
    fn plain_single_files() {
        let tmp = tempfile::tempdir().unwrap();
        let data = b"hello";
        let mut xz =
            lzma_rust2::XzWriter::new(Vec::new(), lzma_rust2::XzOptions::with_preset(1)).unwrap();
        xz.write_all(data).unwrap();
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(data).unwrap();
        let mut bz = bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::fast());
        bz.write_all(data).unwrap();
        let files = [
            ("log.txt.xz", xz.finish().unwrap()),
            ("log.txt.gz", gz.finish().unwrap()),
            ("log.txt.bz2", bz.finish().unwrap()),
        ];
        for (name, bytes) in files {
            let p = tmp.path().join(name);
            fs::write(&p, bytes).unwrap();
            let a = open(&p);
            assert_eq!(names(&a, ""), ["log.txt"]);
            let (p, c) = no();
            let (_t, f) = a.extract_temp("log.txt", u64::MAX, &p, &c).unwrap();
            assert_eq!(fs::read(f).unwrap(), data, "{name}");
        }
    }

    #[test]
    fn zip_with_slip_names() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("a.zip");
        let mut z = zip::ZipWriter::new(File::create(&p).unwrap());
        let o = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored)
            .last_modified_time(zip::DateTime::from_date_and_time(2024, 1, 1, 0, 0, 0).unwrap());
        for (n, d) in [
            ("top.txt", "top"),
            ("d/e/deep.txt", "deep"),
            ("../evil", "x"),
            ("/abs", "x"),
        ] {
            z.start_file(n, o).unwrap();
            z.write_all(d.as_bytes()).unwrap();
        }
        z.add_directory("empty/", o).unwrap();
        z.finish().unwrap();
        let a = open(&p);
        assert_eq!(names(&a, ""), ["d/", "empty/", "top.txt"]);
        assert_eq!(names(&a, "d/e"), ["deep.txt"]);
        let top = a
            .list("")
            .into_iter()
            .find(|e| e.name == "top.txt")
            .unwrap();
        assert_eq!(top.modified, unix_time(1_704_067_200));
        let (pr, c) = no();
        let (_t, f) = a.extract_temp("d/e/deep.txt", u64::MAX, &pr, &c).unwrap();
        assert_eq!(fs::read(f).unwrap(), b"deep");
        let out = tmp.path().join("out");
        a.extract("empty", &out, u64::MAX, &pr, &c).unwrap();
        assert!(out.is_dir());
        assert_eq!(a.inner_of(&p.join("d/e")).as_deref(), Some("d/e"));
    }

    #[test]
    fn sanitize_rules() {
        assert_eq!(sanitize(b"./a//b/").as_deref(), Some("a/b"));
        let back = sanitize(br"a\b");
        assert_eq!(
            back.as_deref(),
            Some(if cfg!(windows) { "a/b" } else { r"a\b" })
        );
        for bad in [&b"../x"[..], b"a/../x", b"/etc/x", b"", b"./", b"a\0b"] {
            assert_eq!(sanitize(bad), None);
        }
    }

    #[test]
    fn detect() {
        let d = |n: &str| Format::detect(Path::new(n));
        assert_eq!(d("A.TAR.GZ"), Some(Format::Tar(Codec::Gz)));
        assert_eq!(d("x.txz"), Some(Format::Tar(Codec::Xz)));
        assert_eq!(d("x.tar.bz2"), Some(Format::Tar(Codec::Bz2)));
        assert_eq!(d("x.xz"), Some(Format::Single(Codec::Xz)));
        assert_eq!(d("x.gz"), Some(Format::Single(Codec::Gz)));
        assert_eq!(d("x.bz2"), Some(Format::Single(Codec::Bz2)));
        assert_eq!(d("x.txt"), None);
        let s = |n: &str| Format::stem(Path::new(n));
        assert_eq!(s("Logs.TAR.GZ").as_deref(), Some("Logs"));
        assert_eq!(s("a.b.zip").as_deref(), Some("a.b"));
        assert_eq!(s("x.txt.xz").as_deref(), Some("x.txt"));
        assert_eq!(s("x.txt"), None);
    }
}

#[cfg(test)]
mod extra_format_tests {
    use super::*;

    fn no() -> (AtomicU64, AtomicBool) {
        (AtomicU64::new(0), AtomicBool::new(false))
    }

    #[test]
    fn new_suffix_detection_stem_and_can_pack() {
        let d = |n: &str| Format::detect(Path::new(n));
        assert_eq!(d("x.rar"), Some(Format::Rar));
        assert_eq!(d("x.7Z"), Some(Format::SevenZ));
        assert_eq!(d("x.TAR.ZST"), Some(Format::Tar(Codec::Zst)));
        assert_eq!(d("x.tzst"), Some(Format::Tar(Codec::Zst)));
        assert_eq!(d("x.zst"), Some(Format::Single(Codec::Zst)));
        assert_eq!(d("x.lz4"), Some(Format::Single(Codec::Lz4)));
        assert_eq!(d("x.br"), Some(Format::Single(Codec::Br)));
        assert_eq!(d("x.cab"), Some(Format::Cab));
        assert_eq!(d("x.deb"), Some(Format::Deb));
        assert_eq!(d("x.rpm"), Some(Format::Rpm));
        assert_eq!(d("x.jar"), Some(Format::Zip));
        assert_eq!(d("x.apk"), Some(Format::Zip));
        for ext in OFFICE_ZIP_EXTS {
            let name = format!("Report.{ext}");
            assert_eq!(d(&name), Some(Format::Zip), "{name}");
            assert!(is_office_zip(Path::new(&name)), "{name}");
        }
        assert!(!is_office_zip(Path::new("a.doc")));
        assert!(!is_office_zip(Path::new("a.xls")));
        assert!(!is_office_zip(Path::new("a.zip")));
        let s = |n: &str| Format::stem(Path::new(n));
        assert_eq!(s("a.tar.zst").as_deref(), Some("a"));
        assert_eq!(s("a.tzst").as_deref(), Some("a"));
        assert_eq!(s("app.apk").as_deref(), Some("app"));

        for ok in [
            Format::Zip,
            Format::SevenZ,
            Format::Tar(Codec::None),
            Format::Tar(Codec::Gz),
            Format::Tar(Codec::Bz2),
            Format::Tar(Codec::Xz),
            Format::Single(Codec::Gz),
            Format::TarAge(Codec::Xz),
            Format::SingleAge,
        ] {
            assert!(ok.can_pack(), "{ok:?} should pack");
        }
        for ro in [
            Format::Rar,
            Format::Cab,
            Format::Deb,
            Format::Rpm,
            Format::Tar(Codec::Zst),
            Format::Single(Codec::Zst),
            Format::Tar(Codec::Lz4),
            Format::Single(Codec::Lz4),
            Format::Tar(Codec::Br),
            Format::Single(Codec::Br),
            Format::TarAge(Codec::Zst),
        ] {
            assert!(!ro.can_pack(), "{ro:?} must not pack");
        }
    }

    #[test]
    fn pack_read_only_formats_create_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src.txt");
        fs::write(&src, b"hello").unwrap();
        let formats = [
            Format::Rar,
            Format::Cab,
            Format::Deb,
            Format::Rpm,
            Format::Tar(Codec::Zst),
            Format::Single(Codec::Zst),
            Format::Single(Codec::Lz4),
            Format::Single(Codec::Br),
            Format::TarAge(Codec::Lz4),
        ];
        for format in formats {
            let target = tmp.path().join("out.bin");
            let (p, c) = no();
            let opts = PackOptions {
                format,
                ..PackOptions::default()
            };
            assert!(
                pack(std::slice::from_ref(&src), &target, opts, &p, &c).is_err(),
                "{format:?}"
            );
            assert!(!target.exists());
            assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1, "{format:?}");
        }
    }

    #[test]
    fn lz4_multiframe_and_br_single_streams() {
        let tmp = tempfile::tempdir().unwrap();
        let data1 = b"first frame payload ".repeat(100);
        let data2 = b"second frame payload ".repeat(120);
        let mut enc1 = lz4_flex::frame::FrameEncoder::new(Vec::new());
        enc1.write_all(&data1).unwrap();
        let f1 = enc1.finish().unwrap();
        let mut enc2 = lz4_flex::frame::FrameEncoder::new(Vec::new());
        enc2.write_all(&data2).unwrap();
        let f2 = enc2.finish().unwrap();
        let mut both = f1;
        both.extend_from_slice(&f2);
        let lz = tmp.path().join("log.txt.lz4");
        fs::write(&lz, &both).unwrap();
        let a = Archive::open(&lz, &AtomicU64::new(0), &AtomicBool::new(false)).unwrap();
        assert_eq!(a.list("")[0].name, "log.txt");
        let (_t, f) = a
            .extract_temp(
                "log.txt",
                u64::MAX,
                &AtomicU64::new(0),
                &AtomicBool::new(false),
            )
            .unwrap();
        let mut expected = data1;
        expected.extend_from_slice(&data2);
        assert_eq!(fs::read(f).unwrap(), expected);

        let plain = b"brotli stream content with repeats: abcabcabc".repeat(200);
        let mut reader = brotli::CompressorReader::new(&plain[..], 4096, 5, 22);
        let mut br_bytes = Vec::new();
        reader.read_to_end(&mut br_bytes).unwrap();
        let br_path = tmp.path().join("page.html.br");
        fs::write(&br_path, &br_bytes).unwrap();
        let a = Archive::open(&br_path, &AtomicU64::new(0), &AtomicBool::new(false)).unwrap();
        let (_t, f) = a
            .extract_temp(
                "page.html",
                u64::MAX,
                &AtomicU64::new(0),
                &AtomicBool::new(false),
            )
            .unwrap();
        assert_eq!(fs::read(f).unwrap(), plain);
        assert!(
            a.extract_temp(
                "page.html",
                100,
                &AtomicU64::new(0),
                &AtomicBool::new(false)
            )
            .is_err()
        );
    }

    #[test]
    fn tar_zst_multi_frame_archive_lists_and_unpacks() {
        let mut b = tar::Builder::new(Vec::new());
        let body = b"inside tar zst".to_vec();
        let mut h = tar::Header::new_gnu();
        h.set_size(body.len() as u64);
        h.set_mode(0o644);
        h.set_cksum();
        b.append_data(&mut h, "sub/f.txt", &body[..]).unwrap();
        let raw = b.into_inner().unwrap();
        let c1 = ruzstd::encoding::compress_to_vec(
            &raw[..raw.len() / 2],
            ruzstd::encoding::CompressionLevel::Fastest,
        );
        let c2 = ruzstd::encoding::compress_to_vec(
            &raw[raw.len() / 2..],
            ruzstd::encoding::CompressionLevel::Fastest,
        );
        let mut all = c1;
        all.extend_from_slice(&c2);
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("pkg.tar.zst");
        fs::write(&p, &all).unwrap();
        let a = Archive::open(&p, &AtomicU64::new(0), &AtomicBool::new(false)).unwrap();
        assert_eq!(a.list("sub")[0].name, "f.txt");
        let dest = tmp.path().join("out");
        a.unpack(&dest, &AtomicU64::new(0), &AtomicBool::new(false))
            .unwrap();
        assert_eq!(fs::read(dest.join("sub/f.txt")).unwrap(), body);
    }
}
