//! Pack files and directories into a new archive (zip, 7z, tar, tar.gz / bz2 / xz, or one `.gz`,
//! `.bz2`, `.xz` file); the format is `PackOptions::format` (the target name should carry its
//! suffix). Written to a `.tc-tmp-*` file next to the target, renamed into place only when
//! complete; never replaces a file. Optional password encrypts zip or 7z with AES-256.

use std::fs::{self, File};
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::SystemTime;

use super::age::read_recipients;
use super::{Codec, Format, err};
use crate::ops::is_special;
use crate::{Error, Result, io_err};

/// One thing to store: where it is on disk and its `/`-separated name in the archive.
struct Item {
    path: PathBuf,
    name: String,
    meta: fs::Metadata,
}

/// Counts bytes read and stops on cancel.
struct Feed<'a, R> {
    r: R,
    progress: &'a AtomicU64,
    cancel: &'a AtomicBool,
}

impl<R: Read> Read for Feed<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(io::Error::other("cancelled"));
        }
        let n = self.r.read(buf)?;
        self.progress.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }
}

/// What to pack and how to compress it. `level`: zip `0` stores, `1..=9` deflate; 7z LZMA2 preset
/// `0..=9`; gzip `0..=9`; bzip2 `1..=9`; xz preset `0..=9` (`extreme` adds `-e`); ignored for
/// uncompressed tar and `Format::SingleAge`. `age_pub` is the recipient key file for the age formats.
/// `password` encrypts `zip` (AES-256) or `7z` (AES-256 content and header); never logged or printed.
#[derive(Clone, PartialEq, Eq)]
pub struct PackOptions {
    pub format: Format,
    pub level: u32,
    pub extreme: bool,
    pub age_pub: Option<PathBuf>,
    pub password: Option<Vec<u8>>,
}

impl Default for PackOptions {
    fn default() -> Self {
        Self {
            format: Format::Zip,
            level: 6,
            extreme: false,
            age_pub: None,
            password: None,
        }
    }
}

impl std::fmt::Debug for PackOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PackOptions")
            .field("format", &self.format)
            .field("level", &self.level)
            .field("extreme", &self.extreme)
            .field("age_pub", &self.age_pub)
            .field("password", &self.password.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

/// Compressing writer for a tar or a single file.
enum Enc<W: Write> {
    None(W),
    Gz(flate2::write::GzEncoder<W>),
    Bz2(bzip2::write::BzEncoder<W>),
    Xz(Box<lzma_rust2::XzWriter<W>>),
}

/// liblzma `-e` settings on top of `level` (dict_size and lc/lp/pb stay at the preset's).
fn xz_options(level: u32, extreme: bool) -> lzma_rust2::XzOptions {
    let mut o = lzma_rust2::XzOptions::with_preset(level);
    if extreme {
        o.lzma_options.mode = lzma_rust2::EncodeMode::Normal;
        o.lzma_options.mf = lzma_rust2::MfType::Bt4;
        if level == 3 || level == 5 {
            o.lzma_options.nice_len = 192;
            o.lzma_options.depth_limit = 0;
        } else {
            o.lzma_options.nice_len = 273;
            o.lzma_options.depth_limit = 512;
        }
    }
    o
}

fn level_valid(format: Format, level: u32) -> bool {
    let codec = match format {
        Format::Zip | Format::SevenZ => return level <= 9,
        Format::SingleAge => return true,
        Format::Rar | Format::Cab | Format::Deb | Format::Rpm => return false,
        Format::Tar(c) | Format::Single(c) | Format::TarAge(c) => c,
    };
    match codec {
        Codec::None => true,
        Codec::Gz | Codec::Xz => level <= 9,
        Codec::Bz2 => bzip2::Compression::try_new(level).is_some(),
        Codec::Zst | Codec::Lz4 | Codec::Br => false,
    }
}

impl<W: Write> Enc<W> {
    fn new(c: Codec, w: W, opts: &PackOptions) -> Result<Self> {
        Ok(match c {
            Codec::None => Self::None(w),
            Codec::Gz => Self::Gz(flate2::write::GzEncoder::new(
                w,
                flate2::Compression::new(opts.level),
            )),
            Codec::Bz2 => {
                let level = bzip2::Compression::try_new(opts.level)
                    .ok_or_else(|| err("bzip2 level must be 1..=9"))?;
                Self::Bz2(bzip2::write::BzEncoder::new(w, level))
            }
            Codec::Xz => Self::Xz(Box::new(
                lzma_rust2::XzWriter::new(w, xz_options(opts.level, opts.extreme)).map_err(err)?,
            )),
            Codec::Zst | Codec::Lz4 | Codec::Br => {
                return Err(err("compression codec is read-only"));
            }
        })
    }

    fn finish(self) -> Result<W> {
        match self {
            Self::None(w) => Ok(w),
            Self::Gz(e) => e.finish().map_err(err),
            Self::Bz2(e) => e.finish().map_err(err),
            Self::Xz(e) => e.finish().map_err(err),
        }
    }
}

impl<W: Write> Write for Enc<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Self::None(w) => w.write(buf),
            Self::Gz(e) => e.write(buf),
            Self::Bz2(e) => e.write(buf),
            Self::Xz(e) => e.write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::None(w) => w.flush(),
            Self::Gz(e) => e.flush(),
            Self::Bz2(e) => e.flush(),
            Self::Xz(e) => e.flush(),
        }
    }
}

/// `srcs` (files, directories with all below, symlinks as links; devices, FIFOs and sockets
/// skipped) into the new archive `target` in `opts.format` (the caller names `target` with the
/// matching suffix; the format is never read back from the name), each under its own name.
/// Compression level is checked before any file is created; see [`PackOptions`] for its range.
/// `progress` counts bytes read.
pub fn pack(
    srcs: &[PathBuf],
    target: &Path,
    opts: PackOptions,
    progress: &AtomicU64,
    cancel: &AtomicBool,
) -> Result<()> {
    if !opts.format.can_pack() {
        return Err(err("format is read-only: unpack only"));
    }
    if !level_valid(opts.format, opts.level) {
        return Err(err(format!(
            "compression level out of range: {}",
            opts.level
        )));
    }
    if let Some(pw) = &opts.password {
        if !opts.format.can_pack_password() {
            return Err(err("password encryption is supported for zip and 7z only"));
        }
        if pw.is_empty() {
            return Err(err("password must not be empty"));
        }
    }
    if fs::symlink_metadata(target).is_ok() {
        return Err(err(format!("{} exists", target.display())));
    }
    let recipients = if opts.format.is_age() {
        match &opts.age_pub {
            Some(p) => read_recipients(p)?,
            None => return Err(err("public key file required")),
        }
    } else {
        Vec::new()
    };
    let dir = match target.parent() {
        Some(d) if !d.as_os_str().is_empty() => d,
        _ => Path::new("."),
    };
    let tmp = tempfile::Builder::new()
        .prefix(".tc-tmp-")
        .tempfile_in(dir)
        .map_err(io_err(dir))?;
    let skip = fs::canonicalize(tmp.path()).unwrap_or_else(|_| tmp.path().to_owned());
    let mut items = Vec::new();
    for src in srcs {
        let name = src
            .file_name()
            .ok_or_else(|| err(format!("{}: no name", src.display())))?;
        let name = utf8_name(name, src)?;
        walk(src, name.to_owned(), &skip, &mut items, cancel)?;
    }
    let out = || -> Result<BufWriter<File>> {
        Ok(BufWriter::new(
            tmp.as_file().try_clone().map_err(io_err(tmp.path()))?,
        ))
    };
    let res = match opts.format {
        Format::Zip => write_zip(
            &items,
            out()?,
            opts.level,
            opts.password.as_deref(),
            progress,
            cancel,
        ),
        Format::SevenZ => write_sevenz(
            &items,
            out()?,
            opts.level,
            opts.password.as_deref(),
            progress,
            cancel,
        ),
        Format::Tar(c) => {
            write_tar(&items, Enc::new(c, out()?, &opts)?, progress, cancel).map(|_| ())
        }
        Format::TarAge(c) => write_tar_age(&items, out()?, c, &opts, &recipients, progress, cancel),
        Format::Single(c) => match items.as_slice() {
            [one] if one.meta.is_file() => {
                write_single(one, Enc::new(c, out()?, &opts)?, progress, cancel).map(|_| ())
            }
            _ => Err(err(
                "compresses one file only: use .tar.gz etc. for several",
            )),
        },
        Format::SingleAge => match items.as_slice() {
            [one] if one.meta.is_file() => {
                write_single_age(one, out()?, &recipients, progress, cancel)
            }
            _ => Err(err("age single-file format packs one regular file only")),
        },
        Format::Rar | Format::Cab | Format::Deb | Format::Rpm => {
            Err(err("format is read-only: unpack only"))
        }
    };
    if cancel.load(Ordering::Relaxed) {
        return Err(Error::Cancelled);
    }
    res?;
    tmp.persist_noclobber(target)
        .map_err(|e| err(format!("{}: {}", target.display(), e.error)))?;
    Ok(())
}

/// Archive names are UTF-8: other names are refused before anything is written.
fn utf8_name<'a>(name: &'a std::ffi::OsStr, path: &Path) -> Result<&'a str> {
    name.to_str()
        .ok_or_else(|| err(format!("{}: name is not UTF-8", path.display())))
}

/// `path` and, for a directory, everything below it (symlinks not followed).
fn walk(
    path: &Path,
    name: String,
    skip: &Path,
    items: &mut Vec<Item>,
    cancel: &AtomicBool,
) -> Result<()> {
    if cancel.load(Ordering::Relaxed) {
        return Err(Error::Cancelled);
    }
    let meta = fs::symlink_metadata(path).map_err(io_err(path))?;
    if is_special(&meta) || fs::canonicalize(path).is_ok_and(|p| p == skip) {
        return Ok(());
    }
    let is_dir = meta.is_dir();
    items.push(Item {
        path: path.to_owned(),
        name: name.clone(),
        meta,
    });
    if is_dir {
        let mut children: Vec<_> = fs::read_dir(path)
            .map_err(io_err(path))?
            .collect::<io::Result<_>>()
            .map_err(io_err(path))?;
        children.sort_by_key(fs::DirEntry::file_name);
        for c in children {
            let raw = c.file_name();
            let child = format!("{name}/{}", utf8_name(&raw, &c.path())?);
            walk(&c.path(), child, skip, items, cancel)?;
        }
    }
    Ok(())
}

fn feed<'a>(
    path: &Path,
    progress: &'a AtomicU64,
    cancel: &'a AtomicBool,
) -> Result<Feed<'a, File>> {
    let r = crate::ops::open_regular(path).map_err(io_err(path))?;
    Ok(Feed {
        r,
        progress,
        cancel,
    })
}

/// Yields exactly `left` bytes; a file that grew or shrank fails the read.
struct Exact<R> {
    r: R,
    left: u64,
}

impl<R: Read> Read for Exact<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.left == 0 {
            let mut probe = [0u8; 1];
            return match self.r.read(&mut probe)? {
                0 => Ok(0),
                _ => Err(io::Error::other("file grew while packing")),
            };
        }
        let max = buf
            .len()
            .min(usize::try_from(self.left).unwrap_or(usize::MAX));
        let n = self.r.read(&mut buf[..max])?;
        if n == 0 {
            return Err(io::Error::other("file shrank while packing"));
        }
        self.left -= n as u64;
        Ok(n)
    }
}

/// Zip stores local time without a zone.
fn zip_time(t: SystemTime) -> Option<zip::DateTime> {
    let d = jiff::ZonedDateTime::try_from(t).ok()?;
    let b = |v: i8| u8::try_from(v).ok();
    zip::DateTime::from_date_and_time(
        u16::try_from(d.year()).ok()?,
        b(d.month())?,
        b(d.day())?,
        b(d.hour())?,
        b(d.minute())?,
        b(d.second())?,
    )
    .ok()
}

fn write_zip(
    items: &[Item],
    out: impl Write + io::Seek,
    level: u32,
    password: Option<&[u8]>,
    progress: &AtomicU64,
    cancel: &AtomicBool,
) -> Result<()> {
    let mut z = zip::ZipWriter::new(out);
    for it in items {
        let (method, cl) = if level == 0 {
            (zip::CompressionMethod::Stored, None)
        } else {
            (zip::CompressionMethod::Deflated, Some(i64::from(level)))
        };
        let mut o = zip::write::SimpleFileOptions::default()
            .compression_method(method)
            .compression_level(cl)
            .large_file(it.meta.len() >= u64::from(u32::MAX));
        if let Some(pw) = password {
            o = o.with_aes_encryption_bytes(zip::AesMode::Aes256, pw);
        }
        if let Some(t) = it.meta.modified().ok().and_then(zip_time) {
            o = o.last_modified_time(t);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            o = o.unix_permissions(it.meta.permissions().mode() & 0o7777);
        }
        let t = it.meta.file_type();
        if t.is_symlink() {
            let to = fs::read_link(&it.path).map_err(io_err(&it.path))?;
            z.add_symlink(&it.name, to.to_string_lossy(), o)
                .map_err(err)?;
        } else if t.is_dir() {
            z.add_directory(format!("{}/", it.name), o).map_err(err)?;
        } else {
            z.start_file(&it.name, o).map_err(err)?;
            io::copy(&mut feed(&it.path, progress, cancel)?, &mut z).map_err(io_err(&it.path))?;
        }
    }
    z.finish().map_err(err)?.flush().map_err(err)
}

fn sz_err(e: sevenz_rust2::Error) -> Error {
    err(format!("7z: {e}"))
}

fn sevenz_entry(it: &Item) -> sevenz_rust2::ArchiveEntry {
    use sevenz_rust2::{ArchiveEntry, NtTime};
    let is_dir = it.meta.is_dir();
    let mut e = if is_dir {
        ArchiveEntry::new_directory(&it.name)
    } else {
        ArchiveEntry::new_file(&it.name)
    };
    if it.meta.file_type().is_symlink() {
        // symlink target text lives in the stream; never follow the link
        e.has_stream = true;
        e.is_directory = false;
    }
    if let Ok(t) = it.meta.modified()
        && let Ok(nt) = NtTime::try_from(t)
    {
        e.last_modified_date = nt;
        e.has_last_modified_date = u64::from(nt) > 0;
    }
    e.has_windows_attributes = true;
    e.windows_attributes = if is_dir { 0x10 } else { 0x20 };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = it.meta.permissions().mode();
        e.windows_attributes |= 0x8000 | ((mode & 0xFFFF) << 16);
    }
    e
}

fn write_sevenz(
    items: &[Item],
    out: impl Write + io::Seek,
    level: u32,
    password: Option<&[u8]>,
    progress: &AtomicU64,
    cancel: &AtomicBool,
) -> Result<()> {
    use sevenz_rust2::encoder_options::{AesEncoderOptions, Lzma2Options};
    let mut z = sevenz_rust2::ArchiveWriter::new(out).map_err(sz_err)?;
    let lz = Lzma2Options::from_level(level);
    // Chain order is coder order in the file: AES first, then LZMA2 (data compressed then encrypted).
    let methods = match password {
        Some(pw) => {
            let pass = match std::str::from_utf8(pw) {
                Ok(s) => sevenz_rust2::Password::new(s),
                Err(_) => sevenz_rust2::Password::from_raw(pw),
            };
            vec![AesEncoderOptions::new(pass).into(), lz.into()]
        }
        None => vec![lz.into()],
    };
    z.set_content_methods(methods);
    for it in items {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        let entry = sevenz_entry(it);
        if it.meta.is_dir() {
            z.push_archive_entry(entry, None::<io::Empty>)
                .map_err(sz_err)?;
        } else if it.meta.file_type().is_symlink() {
            let to = fs::read_link(&it.path).map_err(io_err(&it.path))?;
            let data = io::Cursor::new(to.to_string_lossy().into_owned().into_bytes());
            z.push_archive_entry(entry, Some(data)).map_err(sz_err)?;
        } else {
            // Like tar, fail if a file changed size since the scan instead of packing a partial file.
            let data = Exact {
                r: feed(&it.path, progress, cancel)?,
                left: it.meta.len(),
            };
            z.push_archive_entry(entry, Some(data)).map_err(sz_err)?;
        }
    }
    z.finish().map_err(err)?.flush().map_err(err)
}

fn write_tar<W: Write>(
    items: &[Item],
    out: Enc<W>,
    progress: &AtomicU64,
    cancel: &AtomicBool,
) -> Result<W> {
    let mut b = tar::Builder::new(out);
    b.follow_symlinks(false);
    for it in items {
        let mut h = tar::Header::new_gnu();
        h.set_metadata(&it.meta);
        let res = if it.meta.file_type().is_symlink() {
            let to = fs::read_link(&it.path).map_err(io_err(&it.path))?;
            b.append_link(&mut h, &it.name, to)
        } else if it.meta.is_dir() {
            h.set_size(0);
            b.append_data(&mut h, &it.name, io::empty())
        } else {
            // the header size is from the scan: a file that changed since must fail, not corrupt the tar
            let data = Exact {
                r: feed(&it.path, progress, cancel)?,
                left: it.meta.len(),
            };
            b.append_data(&mut h, &it.name, data)
        };
        res.map_err(io_err(&it.path))?;
    }
    let mut w = b.into_inner().map_err(err)?.finish()?;
    w.flush().map_err(err)?;
    Ok(w)
}

fn write_single<W: Write>(
    it: &Item,
    mut out: Enc<W>,
    progress: &AtomicU64,
    cancel: &AtomicBool,
) -> Result<W> {
    io::copy(&mut feed(&it.path, progress, cancel)?, &mut out).map_err(io_err(&it.path))?;
    let mut w = out.finish()?;
    w.flush().map_err(err)?;
    Ok(w)
}

type Recipients = Vec<Box<dyn ::age::Recipient + Send>>;
type AgeOut = ::age::stream::StreamWriter<BufWriter<File>>;

fn age_writer(out: BufWriter<File>, recipients: &Recipients) -> Result<AgeOut> {
    ::age::Encryptor::with_recipients(
        recipients
            .iter()
            .map(|r| r.as_ref() as &dyn ::age::Recipient),
    )
    .map_err(err)?
    .wrap_output(out)
    .map_err(err)
}

/// age `StreamWriter` drop does NOT write the final chunk: only `finish()` makes the file
/// decryptable, so finish age (and flush the inner writer) before publishing `target`.
fn write_tar_age(
    items: &[Item],
    out: BufWriter<File>,
    codec: Codec,
    opts: &PackOptions,
    recipients: &Recipients,
    progress: &AtomicU64,
    cancel: &AtomicBool,
) -> Result<()> {
    let age_w = age_writer(out, recipients)?;
    let inner = write_tar(items, Enc::new(codec, age_w, opts)?, progress, cancel)?;
    let mut out = inner.finish().map_err(err)?;
    out.flush().map_err(err)
}

fn write_single_age(
    it: &Item,
    out: BufWriter<File>,
    recipients: &Recipients,
    progress: &AtomicU64,
    cancel: &AtomicBool,
) -> Result<()> {
    let mut age_w = age_writer(out, recipients)?;
    io::copy(&mut feed(&it.path, progress, cancel)?, &mut age_w).map_err(io_err(&it.path))?;
    let mut out = age_w.finish().map_err(err)?;
    out.flush().map_err(err)
}

#[cfg(test)]
mod tests {
    use super::super::Archive;
    use super::*;

    fn no() -> (AtomicU64, AtomicBool) {
        (AtomicU64::new(0), AtomicBool::new(false))
    }

    fn opts(target: &Path) -> PackOptions {
        PackOptions {
            format: Format::detect(target).unwrap(),
            ..PackOptions::default()
        }
    }

    fn tree(root: &Path) -> PathBuf {
        let d = root.join("d");
        fs::create_dir_all(d.join("e")).unwrap();
        fs::create_dir(d.join("empty")).unwrap();
        fs::write(d.join("e/deep.txt"), "deep").unwrap();
        fs::write(d.join("top.txt"), "top").unwrap();
        d
    }

    #[test]
    fn pack_every_format_and_read_back() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tree(tmp.path());
        let one = tmp.path().join("one.txt");
        fs::write(&one, "single").unwrap();
        let (p, c) = no();
        for ext in ["zip", "7z", "tar", "tar.gz", "tar.bz2", "tar.xz"] {
            let target = tmp.path().join(format!("out.{ext}"));
            pack(&[d.clone(), one.clone()], &target, opts(&target), &p, &c).unwrap();
            let a = Archive::open(&target, &p, &c).unwrap();
            let mut names: Vec<_> = a.items.iter().map(|i| i.path.clone()).collect();
            names.sort();
            assert_eq!(
                names,
                [
                    "d",
                    "d/e",
                    "d/e/deep.txt",
                    "d/empty",
                    "d/top.txt",
                    "one.txt"
                ],
                "{ext}"
            );
            let (_t, f) = a.extract_temp("d/e/deep.txt", u64::MAX, &p, &c).unwrap();
            assert_eq!(fs::read(f).unwrap(), b"deep", "{ext}");
        }
        for ext in ["gz", "bz2", "xz"] {
            let target = tmp.path().join(format!("one.txt.{ext}"));
            pack(std::slice::from_ref(&one), &target, opts(&target), &p, &c).unwrap();
            let a = Archive::open(&target, &p, &c).unwrap();
            let (_t, f) = a.extract_temp("one.txt", u64::MAX, &p, &c).unwrap();
            assert_eq!(fs::read(f).unwrap(), b"single", "{ext}");
            // a directory or several files cannot be one compressed file
            let bad = tmp.path().join(format!("d.{ext}"));
            assert!(pack(std::slice::from_ref(&d), &bad, opts(&bad), &p, &c).is_err());
            assert!(!bad.exists());
        }
    }

    #[cfg(unix)] // FIFOs are Unix-only; mkfifo tool works on Linux and macOS
    #[test]
    fn fifo_single_pack_and_feed_refused_without_blocking() {
        let tmp = tempfile::tempdir().unwrap();
        let fifo = tmp.path().join("pipe");
        let made = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap();
        assert!(made.success());
        let (p, c) = no();
        let target = tmp.path().join("pipe.gz");
        assert!(pack(std::slice::from_ref(&fifo), &target, opts(&target), &p, &c).is_err());
        assert!(!target.exists());
        assert!(feed(&fifo, &p, &c).is_err());
        for e in fs::read_dir(tmp.path()).unwrap() {
            let n = e.unwrap().file_name();
            assert!(!n.to_string_lossy().starts_with(".tc-tmp-"));
        }
    }

    #[test]
    fn unpack_writes_all_and_refuses_existing_names() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tree(tmp.path());
        let (p, c) = no();
        let target = tmp.path().join("x.tar.gz");
        pack(std::slice::from_ref(&d), &target, opts(&target), &p, &c).unwrap();
        let a = Archive::open(&target, &p, &c).unwrap();
        let out = tmp.path().join("out");
        a.unpack(&out, &p, &c).unwrap();
        assert_eq!(fs::read(out.join("d/e/deep.txt")).unwrap(), b"deep");
        assert!(out.join("d/empty").is_dir());
        fs::write(out.join("d/top.txt"), "mine").unwrap();
        assert!(a.unpack(&out, &p, &c).is_err()); // d exists: nothing written
        assert_eq!(fs::read(out.join("d/top.txt")).unwrap(), b"mine");
    }

    #[test]
    fn unpack_several_top_level_entries_in_one_pass() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tree(tmp.path());
        let one = tmp.path().join("one.txt");
        fs::write(&one, "single").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("top.txt", d.join("link")).unwrap();
        let (p, c) = no();
        for ext in ["zip", "tar.xz"] {
            let target = tmp.path().join(format!("m.{ext}"));
            pack(&[d.clone(), one.clone()], &target, opts(&target), &p, &c).unwrap();
            let out = tmp.path().join(format!("out-{ext}"));
            Archive::open(&target, &p, &c)
                .unwrap()
                .unpack(&out, &p, &c)
                .unwrap();
            assert_eq!(fs::read(out.join("one.txt")).unwrap(), b"single", "{ext}");
            assert_eq!(
                fs::read(out.join("d/e/deep.txt")).unwrap(),
                b"deep",
                "{ext}"
            );
            assert!(out.join("d/empty").is_dir(), "{ext}");
            // links are listed, never written
            assert!(fs::symlink_metadata(out.join("d/link")).is_err(), "{ext}");
        }
    }

    #[test]
    fn never_replaces_and_leaves_no_temp_on_failure() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tree(tmp.path());
        let target = tmp.path().join("x.zip");
        fs::write(&target, "mine").unwrap();
        let (p, c) = no();
        assert!(pack(std::slice::from_ref(&d), &target, opts(&target), &p, &c).is_err());
        assert_eq!(fs::read(&target).unwrap(), b"mine");
        // missing source: no archive, no temp file left
        let gone = tmp.path().join("gone");
        let y = tmp.path().join("y.tar");
        assert!(pack(&[gone], &y, opts(&y), &p, &c).is_err());
        c.store(true, Ordering::Relaxed);
        let cancelled = tmp.path().join("z.tar");
        assert!(matches!(
            pack(
                std::slice::from_ref(&d),
                &cancelled,
                opts(&cancelled),
                &p,
                &c
            ),
            Err(Error::Cancelled)
        ));
        let left: Vec<_> = fs::read_dir(tmp.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with(".tc-tmp-") || n == "y.tar" || n == "z.tar")
            .collect();
        assert!(left.is_empty(), "{left:?}");
    }

    #[test]
    fn packing_into_the_packed_dir_skips_the_archive_itself() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tree(tmp.path());
        let target = d.join("self.tar");
        let (p, c) = no();
        pack(std::slice::from_ref(&d), &target, opts(&target), &p, &c).unwrap();
        let a = Archive::open(&target, &p, &c).unwrap();
        assert!(a.items.iter().all(|i| !i.path.contains(".tc-tmp-")));
    }

    #[test]
    fn exact_reader_fails_when_length_differs() {
        let mut short = Exact {
            r: &b"ab"[..],
            left: 3,
        };
        assert!(io::copy(&mut short, &mut io::sink()).is_err());
        let mut long = Exact {
            r: &b"abcd"[..],
            left: 3,
        };
        assert!(io::copy(&mut long, &mut io::sink()).is_err());
        let mut ok = Exact {
            r: &b"abc"[..],
            left: 3,
        };
        assert_eq!(io::copy(&mut ok, &mut io::sink()).unwrap(), 3);
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_names_are_refused_before_publishing() {
        use std::os::unix::ffi::OsStrExt;
        let tmp = tempfile::tempdir().unwrap();
        let d = tree(tmp.path());
        // APFS refuses such names: nothing to test there
        if fs::write(d.join(std::ffi::OsStr::from_bytes(b"bad\xff.txt")), "x").is_err() {
            return;
        }
        let target = tmp.path().join("bad.tar");
        let (p, c) = no();
        assert!(pack(std::slice::from_ref(&d), &target, opts(&target), &p, &c).is_err());
        assert!(!target.exists());
    }

    #[test]
    fn pack_never_clobbers_target_created_after_preflight() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("note.txt");
        fs::write(&src, b"pack me").unwrap();
        let target = tmp.path().join("out.zip");
        let (p, c) = no();
        // Preflight passes (target absent), then another process creates sentinel target.
        assert!(fs::symlink_metadata(&target).is_err());
        fs::write(&target, b"sentinel bytes").unwrap();
        let res = pack(std::slice::from_ref(&src), &target, opts(&target), &p, &c);
        assert!(res.is_err());
        assert_eq!(fs::read(&target).unwrap(), b"sentinel bytes");
        for entry in fs::read_dir(tmp.path()).unwrap() {
            let name = entry.unwrap().file_name();
            assert!(
                !name.to_string_lossy().starts_with(".tc-tmp-"),
                "temp file leaked: {name:?}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_are_stored_as_links() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tree(tmp.path());
        std::os::unix::fs::symlink("top.txt", d.join("link")).unwrap();
        std::os::unix::fs::symlink("/nowhere", d.join("dangling")).unwrap();
        let (p, c) = no();
        for ext in ["zip", "tar"] {
            let target = tmp.path().join(format!("l.{ext}"));
            pack(std::slice::from_ref(&d), &target, opts(&target), &p, &c).unwrap();
            let a = Archive::open(&target, &p, &c).unwrap();
            let links: Vec<_> = a.items.iter().filter(|i| i.link).map(|i| &i.path).collect();
            assert_eq!(links.len(), 2, "{ext}");
        }
    }

    /// Pack `srcs` to `target` and unpack into a fresh directory next to it.
    fn roundtrip(srcs: &[PathBuf], target: &Path, o: PackOptions) -> PathBuf {
        let (p, c) = no();
        pack(srcs, target, o, &p, &c).unwrap();
        let out = target.parent().unwrap().join(format!(
            "{}.out",
            target.file_name().unwrap().to_string_lossy()
        ));
        Archive::open(target, &p, &c)
            .unwrap()
            .unpack(&out, &p, &c)
            .unwrap();
        out
    }

    #[test]
    fn zip_dropdown_levels_roundtrip_and_store_method() {
        use zip::CompressionMethod::{Deflated, Stored};
        let tmp = tempfile::tempdir().unwrap();
        let d = tree(tmp.path());
        let one = tmp.path().join("one.txt");
        fs::write(&one, "single").unwrap();
        for (level, method) in [(0, Stored), (1, Deflated), (6, Deflated), (9, Deflated)] {
            let target = tmp.path().join(format!("z{level}.zip"));
            let out = roundtrip(
                &[d.clone(), one.clone()],
                &target,
                PackOptions {
                    format: Format::Zip,
                    level,
                    extreme: false,
                    ..PackOptions::default()
                },
            );
            assert_eq!(fs::read(out.join("d/e/deep.txt")).unwrap(), b"deep");
            assert_eq!(fs::read(out.join("one.txt")).unwrap(), b"single");
            let f = File::open(&target).unwrap();
            let mut z = zip::ZipArchive::new(f).unwrap();
            assert_eq!(
                z.by_name("one.txt").unwrap().compression(),
                method,
                "level {level}"
            );
        }
    }

    #[test]
    fn compressed_tar_and_single_dropdown_levels_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let one = tmp.path().join("one.txt");
        let content = b"single content to compress at every level";
        fs::write(&one, content).unwrap();
        let d = tree(tmp.path());
        for (suffix, fmt) in [
            (".gz", Format::Single(Codec::Gz)),
            (".tar.gz", Format::Tar(Codec::Gz)),
        ] {
            for level in [0, 1, 6, 9] {
                let target = tmp.path().join(format!("g{level}{suffix}"));
                let srcs = if fmt == Format::Single(Codec::Gz) {
                    vec![one.clone()]
                } else {
                    vec![d.clone(), one.clone()]
                };
                let out = roundtrip(
                    &srcs,
                    &target,
                    PackOptions {
                        format: fmt,
                        level,
                        extreme: false,
                        ..PackOptions::default()
                    },
                );
                let inner = if fmt == Format::Single(Codec::Gz) {
                    format!("g{level}")
                } else {
                    "one.txt".to_owned()
                };
                assert_eq!(fs::read(out.join(inner)).unwrap(), content);
            }
        }
        for (suffix, fmt, levels) in [
            (".bz2", Format::Single(Codec::Bz2), &[1, 6, 9][..]),
            (".tar.bz2", Format::Tar(Codec::Bz2), &[1, 6, 9][..]),
            (".xz", Format::Single(Codec::Xz), &[0, 6, 9][..]),
            (".tar.xz", Format::Tar(Codec::Xz), &[0, 6, 9][..]),
        ] {
            for &level in levels {
                let target = tmp.path().join(format!("c{level}{suffix}"));
                let single = matches!(fmt, Format::Single(_));
                let srcs = if single {
                    vec![one.clone()]
                } else {
                    vec![d.clone()]
                };
                let out = roundtrip(
                    &srcs,
                    &target,
                    PackOptions {
                        format: fmt,
                        level,
                        extreme: false,
                        ..PackOptions::default()
                    },
                );
                if single {
                    assert_eq!(fs::read(out.join(format!("c{level}"))).unwrap(), content);
                } else {
                    assert_eq!(fs::read(out.join("d/e/deep.txt")).unwrap(), b"deep");
                }
            }
        }
        // xz -9e (preset 9, extreme)
        let xz_extreme = tmp.path().join("x9e.tar.xz");
        let out = roundtrip(
            std::slice::from_ref(&d),
            &xz_extreme,
            PackOptions {
                format: Format::Tar(Codec::Xz),
                level: 9,
                extreme: true,
                ..PackOptions::default()
            },
        );
        assert_eq!(fs::read(out.join("d/e/deep.txt")).unwrap(), b"deep");
        let single_xz = tmp.path().join("x9e.xz");
        let out = roundtrip(
            std::slice::from_ref(&one),
            &single_xz,
            PackOptions {
                format: Format::Single(Codec::Xz),
                level: 9,
                extreme: true,
                ..PackOptions::default()
            },
        );
        assert_eq!(fs::read(out.join("x9e")).unwrap(), content);
    }

    #[test]
    fn invalid_levels_fail_before_target_creation() {
        let tmp = tempfile::tempdir().unwrap();
        let one = tmp.path().join("one.txt");
        fs::write(&one, "x").unwrap();
        let (p, c) = no();
        for (i, (format, level)) in [
            (Format::Single(Codec::Bz2), 0),
            (Format::Tar(Codec::Bz2), 0),
            (Format::Single(Codec::Bz2), 10),
            (Format::Single(Codec::Gz), 10),
            (Format::Tar(Codec::Gz), 10),
            (Format::Single(Codec::Xz), 10),
            (Format::Tar(Codec::Xz), 10),
            (Format::Zip, 10),
        ]
        .into_iter()
        .enumerate()
        {
            let target = tmp.path().join(format!("bad{i}.zip"));
            assert!(
                pack(
                    std::slice::from_ref(&one),
                    &target,
                    PackOptions {
                        format,
                        level,
                        extreme: false,
                        ..PackOptions::default()
                    },
                    &p,
                    &c
                )
                .is_err(),
                "{format:?} level {level}"
            );
            assert!(!target.exists());
        }
        assert!(fs::read_dir(tmp.path()).unwrap().all(|e| {
            !e.unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".tc-tmp-")
        }));
    }

    #[test]
    fn format_comes_from_options_not_target_name() {
        use std::io::Read as _;
        let tmp = tempfile::tempdir().unwrap();
        let one = tmp.path().join("one.txt");
        fs::write(&one, "raw payload").unwrap();
        let target = tmp.path().join("x.tar.gz");
        let (p, c) = no();
        pack(
            std::slice::from_ref(&one),
            &target,
            PackOptions {
                format: Format::Single(Codec::Gz),
                level: 6,
                extreme: false,
                ..PackOptions::default()
            },
            &p,
            &c,
        )
        .unwrap();
        // decoded directly as one gzip stream (not tar inside gzip): no 512-byte tar header
        let mut s = String::new();
        flate2::read::GzDecoder::new(File::open(&target).unwrap())
            .read_to_string(&mut s)
            .unwrap();
        assert_eq!(s, "raw payload");
    }

    fn unhex(s: &str) -> Vec<u8> {
        let b: Vec<u8> = s.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
        (0..b.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(std::str::from_utf8(&b[i..i + 2]).unwrap(), 16).unwrap())
            .collect()
    }

    #[test]
    fn password_pack_rejects_bad_options_without_creating_files() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src.txt");
        fs::write(&src, "hello").unwrap();
        let (p, c) = no();
        assert!(Format::Zip.can_pack_password() && Format::SevenZ.can_pack_password());
        for f in [
            Format::Rar,
            Format::Tar(Codec::Gz),
            Format::Single(Codec::Xz),
            Format::SingleAge,
        ] {
            assert!(!f.can_pack_password(), "{f:?}");
        }
        let secret = b"SuperSecretPackPw".to_vec();
        let shown = format!(
            "{:?}",
            PackOptions {
                password: Some(secret.clone()),
                ..PackOptions::default()
            }
        );
        assert!(!shown.contains("SuperSecretPackPw"), "{shown}");

        let cases = [
            PackOptions {
                format: Format::Tar(Codec::Gz),
                password: Some(secret.clone()),
                ..PackOptions::default()
            },
            PackOptions {
                format: Format::Zip,
                password: Some(Vec::new()),
                ..PackOptions::default()
            },
            PackOptions {
                format: Format::SevenZ,
                password: Some(Vec::new()),
                ..PackOptions::default()
            },
            PackOptions {
                format: Format::SevenZ,
                level: 10,
                ..PackOptions::default()
            },
        ];
        for (n, o) in cases.into_iter().enumerate() {
            let target = tmp.path().join(format!("out{n}.bin"));
            assert!(pack(std::slice::from_ref(&src), &target, o, &p, &c).is_err());
            assert!(!target.exists());
        }
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1);
    }

    #[test]
    fn sevenz_pack_plain_and_password_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tree(tmp.path());
        let big: Vec<u8> = (0..200_000u32)
            .map(|i| (i.wrapping_mul(31) % 251) as u8)
            .collect();
        fs::write(d.join("e/big.bin"), &big).unwrap();
        let (p, c) = no();

        let plain = tmp.path().join("plain.7z");
        pack(std::slice::from_ref(&d), &plain, opts(&plain), &p, &c).unwrap();
        assert!(!Archive::needs_password(&plain, &c).unwrap());
        let a = Archive::open(&plain, &p, &c).unwrap();
        a.unpack(&tmp.path().join("plain-out"), &p, &c).unwrap();
        assert_eq!(
            fs::read(tmp.path().join("plain-out/d/e/big.bin")).unwrap(),
            big
        );
        assert!(tmp.path().join("plain-out/d/empty").is_dir());

        let enc = tmp.path().join("enc.7z");
        let pw = "Pässw0rd-7z-Secret";
        pack(
            std::slice::from_ref(&d),
            &enc,
            PackOptions {
                format: Format::SevenZ,
                level: 5,
                password: Some(pw.as_bytes().to_vec()),
                ..PackOptions::default()
            },
            &p,
            &c,
        )
        .unwrap();
        // header encrypted too: listing without password fails (PasswordRequired -> needs_password)
        assert!(Archive::needs_password(&enc, &c).unwrap());
        assert!(matches!(
            Archive::verify_password(&enc, b"wrong-pass", &c).unwrap_err(),
            Error::BadPassword
        ));
        Archive::verify_password(&enc, pw.as_bytes(), &c).unwrap();
        assert!(Archive::open(&enc, &p, &c).is_err());
        let a = Archive::open_with_keys(&enc, None, Some(pw.as_bytes().to_vec()), &p, &c).unwrap();
        assert!(!format!("{a:?}").contains(pw));
        a.unpack(&tmp.path().join("enc-out"), &p, &c).unwrap();
        assert_eq!(
            fs::read(tmp.path().join("enc-out/d/e/big.bin")).unwrap(),
            big
        );
        assert_eq!(
            fs::read(tmp.path().join("enc-out/d/top.txt")).unwrap(),
            b"top"
        );
        assert!(tmp.path().join("enc-out/d/empty").is_dir());
    }

    #[cfg(unix)]
    #[test]
    fn sevenz_pack_lists_symlinks_and_never_extracts_them() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path().join("d");
        fs::create_dir(&d).unwrap();
        fs::write(d.join("real.txt"), b"real").unwrap();
        std::os::unix::fs::symlink("real.txt", d.join("link")).unwrap();
        let (p, c) = no();
        for (name, password) in [("s.7z", None), ("sp.7z", Some(b"pw7".to_vec()))] {
            let target = tmp.path().join(name);
            pack(
                std::slice::from_ref(&d),
                &target,
                PackOptions {
                    format: Format::SevenZ,
                    password,
                    ..PackOptions::default()
                },
                &p,
                &c,
            )
            .unwrap();
            let a = Archive::open_with_keys(&target, None, Some(b"pw7".to_vec()), &p, &c).unwrap();
            assert!(a.list("").iter().any(|e| e.name == "d" && e.is_dir));
            let sub = a.list("d");
            let link = sub.iter().find(|e| e.name == "link").unwrap();
            assert!(link.is_symlink, "{name} should list symlink");
            let dest = tmp.path().join(format!("out-{name}"));
            a.unpack(&dest, &p, &c).unwrap();
            assert_eq!(fs::read(dest.join("d/real.txt")).unwrap(), b"real");
            assert!(fs::symlink_metadata(dest.join("d/link")).is_err());
        }
    }

    #[test]
    fn zip_aes_password_pack_and_extract() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tree(tmp.path());
        let target = tmp.path().join("enc.zip");
        let pw = "Zq9-Zip-Secret-Ä";
        let (p, c) = no();
        pack(
            std::slice::from_ref(&d),
            &target,
            PackOptions {
                format: Format::Zip,
                password: Some(pw.as_bytes().to_vec()),
                ..PackOptions::default()
            },
            &p,
            &c,
        )
        .unwrap();
        assert!(Archive::needs_password(&target, &c).unwrap());
        assert!(matches!(
            Archive::verify_password(&target, b"nope", &c).unwrap_err(),
            Error::BadPassword
        ));
        Archive::verify_password(&target, pw.as_bytes(), &c).unwrap();

        // without password listing works, extraction fails and leaves no partial file
        let a = Archive::open(&target, &p, &c).unwrap();
        assert!(
            a.extract("d/top.txt", &tmp.path().join("x.txt"), u64::MAX, &p, &c)
                .is_err()
        );
        assert!(!tmp.path().join("x.txt").exists());

        // right password unpacks all; wrong password on extract fails cleanly
        let a =
            Archive::open_with_keys(&target, None, Some(pw.as_bytes().to_vec()), &p, &c).unwrap();
        let out = tmp.path().join("out");
        a.unpack(&out, &p, &c).unwrap();
        assert_eq!(fs::read(out.join("d/top.txt")).unwrap(), b"top");
        assert_eq!(fs::read(out.join("d/e/deep.txt")).unwrap(), b"deep");
        let bad = Archive::open_with_keys(&target, None, Some(b"bad".to_vec()), &p, &c).unwrap();
        assert!(
            bad.extract("d/top.txt", &tmp.path().join("y.txt"), u64::MAX, &p, &c)
                .is_err()
        );
        assert!(!tmp.path().join("y.txt").exists());
    }

    // 155-byte classic ZipCrypto zip (Deflate, entry `secret.txt`), verified with Python zipfile.
    const ZIP_CRYPTO_HEX: &str = "504b03041400010808002150c258c3c25fbc25000000170000000a0000007365637265742e7478740e43b00cb13e5e9da766155c4ba15a782b3f60a7d89bb08d73474eb17727dbb30b7278da07504b010214001400010808002150c258c3c25fbc25000000170000000a00000000000000000000000000000000007365637265742e747874504b05060000000001000100380000004d0000000000";

    #[test]
    fn zipcrypto_fixture_verifies_and_unpacks() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("legacy.zip");
        fs::write(&file, unhex(ZIP_CRYPTO_HEX)).unwrap();
        let (p, c) = no();
        assert!(Archive::needs_password(&file, &c).unwrap());
        Archive::verify_password(&file, b"Zq9-Zip-Secret", &c).unwrap();
        assert!(matches!(
            Archive::verify_password(&file, b"definitely-wrong", &c).unwrap_err(),
            Error::BadPassword
        ));

        let a =
            Archive::open_with_keys(&file, None, Some(b"Zq9-Zip-Secret".to_vec()), &p, &c).unwrap();
        a.unpack(&tmp.path().join("ok"), &p, &c).unwrap();
        assert_eq!(
            fs::read(tmp.path().join("ok/secret.txt")).unwrap(),
            b"zip crypto secret body\n"
        );

        let bad = Archive::open_with_keys(&file, None, Some(b"definitely-wrong".to_vec()), &p, &c)
            .unwrap();
        assert!(bad.unpack(&tmp.path().join("bad"), &p, &c).is_err());
        assert!(!tmp.path().join("bad/secret.txt").exists());
    }

    #[test]
    fn zip_mixed_plain_and_aes_entries_extract_together() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("mixed.zip");
        let f = File::create(&file).unwrap();
        let mut z = zip::ZipWriter::new(f);
        z.start_file("plain.txt", zip::write::SimpleFileOptions::default())
            .unwrap();
        z.write_all(b"plain body").unwrap();
        z.start_file(
            "enc.txt",
            zip::write::SimpleFileOptions::default()
                .with_aes_encryption(zip::AesMode::Aes256, "pw123"),
        )
        .unwrap();
        z.write_all(b"encrypted body").unwrap();
        z.finish().unwrap();

        let (p, c) = no();
        assert!(Archive::needs_password(&file, &c).unwrap());
        Archive::verify_password(&file, b"pw123", &c).unwrap();
        let a = Archive::open_with_keys(&file, None, Some(b"pw123".to_vec()), &p, &c).unwrap();
        let out = tmp.path().join("out");
        a.unpack(&out, &p, &c).unwrap();
        assert_eq!(fs::read(out.join("plain.txt")).unwrap(), b"plain body");
        assert_eq!(fs::read(out.join("enc.txt")).unwrap(), b"encrypted body");
    }

    #[test]
    fn xz_extreme_options_match_liblzma_presets() {
        for level in [0, 1, 2, 3, 4, 5, 6, 7, 8, 9] {
            let plain = xz_options(level, false);
            let ext = xz_options(level, true);
            assert_eq!(ext.lzma_options.dict_size, plain.lzma_options.dict_size);
            assert_eq!(ext.lzma_options.lc, plain.lzma_options.lc);
            assert_eq!(ext.lzma_options.mode, lzma_rust2::EncodeMode::Normal);
            assert_eq!(ext.lzma_options.mf, lzma_rust2::MfType::Bt4);
            let (nice, depth) = if level == 3 || level == 5 {
                (192, 0)
            } else {
                (273, 512)
            };
            assert_eq!(ext.lzma_options.nice_len, nice, "level {level}");
            assert_eq!(ext.lzma_options.depth_limit, depth, "level {level}");
        }
    }
}
