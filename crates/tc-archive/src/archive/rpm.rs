//! `.rpm` reader: lead + signature + main header offsets, payload codec sniffed by magic,
//! and a streaming `cpio` `newc` (`070701`) / `crc` (`070702`) parser that drains unread
//! entry data on advance. Avoids the `rpm` crate (which pulls C `liblzma` and PGP deps).

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use super::{
    Archive, Codec, Counting, Item, ItemSource, check_list_budget, decode, err, sanitize,
    unix_time, write_file,
};
use crate::{Error, Result, io_err};

const CPIO_HDR_LEN: usize = 110;
const MAX_CPIO_NAME: u64 = 1024 * 1024;
/// Raw cpio records cap so ordinal `index` stays bounded even for skipped special files.
const MAX_CPIO_RECORDS: usize = 2_000_000;

fn be_u32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

fn read_exact_msg<R: Read>(r: &mut R, buf: &mut [u8], what: &str) -> Result<()> {
    r.read_exact(buf).map_err(|e| {
        if e.kind() == io::ErrorKind::UnexpectedEof {
            err(format!("truncated rpm {what}"))
        } else {
            err(format!("rpm {what}: {e}"))
        }
    })
}

fn header_section_end(intro: &[u8; 16], after_intro: u64, file_len: u64) -> Result<u64> {
    if intro[0..3] != [0x8e, 0xad, 0xe8] {
        return Err(err("invalid rpm header magic"));
    }
    let nindex = u64::from(be_u32(&intro[8..12]));
    let hsize = u64::from(be_u32(&intro[12..16]));
    let size = nindex
        .checked_mul(16)
        .and_then(|v| v.checked_add(hsize))
        .ok_or_else(|| err("rpm header size overflow"))?;
    let end = after_intro
        .checked_add(size)
        .ok_or_else(|| err("rpm header size overflow"))?;
    if end > file_len {
        return Err(err("rpm header extends past end of file"));
    }
    Ok(end)
}

fn payload_offset(f: &mut File) -> Result<u64> {
    let file_len = f.metadata().map_err(io_err("rpm"))?.len();
    f.seek(SeekFrom::Start(0)).map_err(io_err("rpm"))?;
    let mut lead = [0u8; 96];
    read_exact_msg(f, &mut lead, "lead")?;
    if lead[0..4] != [0xed, 0xab, 0xee, 0xdb] {
        return Err(err("not an rpm file (bad lead magic)"));
    }
    let mut sig_intro = [0u8; 16];
    read_exact_msg(f, &mut sig_intro, "signature header")?;
    let sig_end = header_section_end(&sig_intro, 96 + 16, file_len)?;
    let main_off = (sig_end + 7) & !7;
    f.seek(SeekFrom::Start(main_off)).map_err(io_err("rpm"))?;
    let mut main_intro = [0u8; 16];
    read_exact_msg(f, &mut main_intro, "main header")?;
    header_section_end(&main_intro, main_off + 16, file_len)
}

fn sniff_codec<R: BufRead>(r: &mut R) -> Result<Codec> {
    let b = r.fill_buf().map_err(|e| err(format!("rpm payload: {e}")))?;
    if b.starts_with(&[0x1f, 0x8b]) {
        Ok(Codec::Gz)
    } else if b.starts_with(&[0xfd, 0x37, 0x7a, 0x58, 0x5a, 0x00]) {
        Ok(Codec::Xz)
    } else if b.starts_with(&[0x28, 0xb5, 0x2f, 0xfd]) {
        Ok(Codec::Zst)
    } else if b.starts_with(b"BZh") {
        Ok(Codec::Bz2)
    } else if b.starts_with(&[0x04, 0x22, 0x4d, 0x18]) {
        Ok(Codec::Lz4)
    } else if b.starts_with(b"070701") || b.starts_with(b"070702") {
        Ok(Codec::None)
    } else {
        Err(err(format!(
            "unsupported rpm payload compression (magic {:02x?})",
            b.get(..b.len().min(4)).unwrap_or(b)
        )))
    }
}

struct CpioEntry {
    name: Vec<u8>,
    mode: u32,
    nlink: u32,
    mtime: u64,
    size: u64,
}

impl CpioEntry {
    fn is_dir(&self) -> bool {
        self.mode & 0o170000 == 0o040000
    }

    fn is_link(&self) -> bool {
        let kind = self.mode & 0o170000;
        kind == 0o120000 || (kind == 0o100000 && self.nlink > 1 && self.size == 0)
    }

    fn is_regular(&self) -> bool {
        self.mode & 0o170000 == 0o100000
    }

    fn is_symlink(&self) -> bool {
        self.mode & 0o170000 == 0o120000
    }
}

/// Iterator-style `newc`/`crc` reader; `next_entry` skips any unread bytes of the previous entry.
struct CpioReader<'a> {
    inner: Box<dyn Read + 'a>,
    cancel: &'a AtomicBool,
    remaining: u64,
    pad: u64,
    done: bool,
    crc: bool,
    csum_want: u32,
    csum_got: u32,
}

impl<'a> CpioReader<'a> {
    fn new(inner: Box<dyn Read + 'a>, cancel: &'a AtomicBool) -> Self {
        Self {
            inner,
            cancel,
            remaining: 0,
            pad: 0,
            done: false,
            crc: false,
            csum_want: 0,
            csum_got: 0,
        }
    }

    fn skip_bytes(&mut self, n: u64) -> Result<()> {
        let copied = io::copy(&mut (&mut self.inner).take(n), &mut io::sink()).map_err(err)?;
        if copied != n {
            return Err(err("truncated cpio entry data"));
        }
        Ok(())
    }

    /// Cancellable bounded drain of unread data of the previous entry (never treats early EOF as end).
    fn drain_remaining(&mut self) -> Result<()> {
        let mut buf = [0u8; 64 * 1024];
        while self.remaining > 0 {
            if self.cancel.load(Ordering::Relaxed) {
                return Err(Error::Cancelled);
            }
            let want = (buf.len() as u64).min(self.remaining) as usize;
            let n = self.inner.read(&mut buf[..want]).map_err(err)?;
            if n == 0 {
                return Err(err("truncated cpio entry data"));
            }
            self.remaining -= n as u64;
        }
        Ok(())
    }

    fn read_hdr(&mut self) -> Result<Option<[u8; CPIO_HDR_LEN]>> {
        let mut hdr = [0u8; CPIO_HDR_LEN];
        let mut filled = 0;
        while filled < CPIO_HDR_LEN {
            let n = self
                .inner
                .read(&mut hdr[filled..])
                .map_err(|e| err(format!("cpio header: {e}")))?;
            if n == 0 {
                if filled == 0 {
                    self.done = true;
                    return Ok(None);
                }
                return Err(err("truncated cpio header"));
            }
            filled += n;
        }
        Ok(Some(hdr))
    }

    fn next_entry(&mut self) -> Result<Option<CpioEntry>> {
        if self.done {
            return Ok(None);
        }
        self.drain_remaining()?;
        self.skip_bytes(self.pad)?;
        self.remaining = 0;
        self.pad = 0;
        let Some(hdr) = self.read_hdr()? else {
            return Ok(None);
        };
        if &hdr[0..6] != b"070701" && &hdr[0..6] != b"070702" {
            return Err(err("bad cpio newc magic"));
        }
        let field = |k: usize| -> Result<u64> {
            let s = std::str::from_utf8(&hdr[6 + 8 * k..6 + 8 * (k + 1)])
                .map_err(|_| err("non-ascii cpio hex field"))?;
            u64::from_str_radix(s, 16).map_err(|_| err("bad hex in cpio header"))
        };
        let mode = field(1)? as u32;
        let nlink = field(4)? as u32;
        let mtime = field(5)?;
        let size = field(6)?;
        let namesize = field(11)?;
        self.crc = &hdr[0..6] == b"070702";
        self.csum_want = field(12)? as u32;
        self.csum_got = 0;
        if !(2..=MAX_CPIO_NAME).contains(&namesize) {
            return Err(err("cpio entry name size out of range"));
        }
        let mut name = vec![0u8; namesize as usize];
        read_exact_msg(&mut self.inner, &mut name, "cpio name")?;
        if name.pop() != Some(0) {
            return Err(err("cpio name not NUL-terminated"));
        }
        let hdr_pad = (4 - ((CPIO_HDR_LEN as u64 + namesize) % 4)) % 4;
        self.skip_bytes(hdr_pad)?;
        self.remaining = size;
        self.pad = (4 - size % 4) % 4;
        if name == b"TRAILER!!!" {
            self.done = true;
            self.remaining = 0;
            self.pad = 0;
            return Ok(None);
        }
        Ok(Some(CpioEntry {
            name,
            mode,
            nlink,
            mtime,
            size,
        }))
    }
}

/// Reads only the current entry's data bytes (`Ok(0)` at its end); `next_entry` drains the rest.
/// Early EOF or a `070702` checksum mismatch fails so `write_file` never publishes a bad target.
impl Read for CpioReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.remaining == 0 || buf.is_empty() {
            return Ok(0);
        }
        let want = (buf.len() as u64).min(self.remaining) as usize;
        let n = self.inner.read(&mut buf[..want])?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "truncated cpio entry data",
            ));
        }
        self.remaining -= n as u64;
        if self.crc {
            self.csum_got = buf[..n]
                .iter()
                .fold(self.csum_got, |acc, &b| acc.wrapping_add(u32::from(b)));
            if self.remaining == 0 && self.csum_got != self.csum_want {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "cpio data checksum mismatch",
                ));
            }
        }
        Ok(n)
    }
}

fn payload_reader<'a>(path: &Path, progress: &'a AtomicU64) -> Result<Box<dyn Read + 'a>> {
    let mut f = File::open(path).map_err(io_err(path))?;
    let off = payload_offset(&mut f)?;
    f.seek(SeekFrom::Start(off)).map_err(io_err(path))?;
    let mut br = BufReader::new(Counting(f, progress));
    let codec = sniff_codec(&mut br)?;
    Ok(decode(codec, br))
}

fn entry_item(e: &CpioEntry, index: usize) -> Option<Item> {
    if !(e.is_dir() || e.is_regular() || e.is_symlink()) {
        // devices, FIFOs, sockets are neither listed nor extracted
        return None;
    }
    let path = sanitize(&e.name)?;
    Some(Item {
        path,
        index,
        size: e.size,
        modified: unix_time(e.mtime),
        is_dir: e.is_dir(),
        link: e.is_link(),
        src: ItemSource::Main,
    })
}

pub(super) fn list(a: &Archive, progress: &AtomicU64, cancel: &AtomicBool) -> Result<Vec<Item>> {
    let stream = payload_reader(&a.file, progress)?;
    let mut cpio = CpioReader::new(stream, cancel);
    let mut items = Vec::new();
    let mut name_bytes = 0usize;
    let mut index = 0usize;
    while let Some(e) = cpio.next_entry()? {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        if index >= MAX_CPIO_RECORDS {
            return Err(err("rpm cpio stream exceeds entry budget"));
        }
        if let Some(it) = entry_item(&e, index) {
            name_bytes += it.path.len();
            check_list_budget(items.len(), name_bytes)?;
            items.push(it);
        }
        index += 1;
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
    let sink = AtomicU64::new(0);
    let stream = payload_reader(&a.file, &sink)?;
    let mut cpio = CpioReader::new(stream, cancel);
    let mut left = files.len();
    let mut index = 0usize;
    while left > 0 {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        if cpio.next_entry()?.is_none() {
            break;
        }
        if let Some((target, it)) = files.get(&index) {
            write_file(&mut cpio, target, it.modified, limit, progress, cancel)?;
            left -= 1;
        }
        index += 1;
    }
    if left != 0 {
        return Err(err("rpm entry missing from payload"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Archive, AtomicBool, AtomicU64, Codec, File, Path, SeekFrom, payload_offset};
    use std::fs;
    use std::io::Seek;
    use std::io::Write;

    fn cpio_rec(magic: &[u8; 6], mode: u32, nlink: u32, name: &[u8], data: &[u8]) -> Vec<u8> {
        let fields = [
            1u32,
            mode,
            0,
            0,
            nlink,
            1_700_000_000,
            data.len() as u32,
            0,
            0,
            0,
            0,
            (name.len() + 1) as u32,
            if magic == b"070702" {
                data.iter().fold(0u32, |a, &b| a.wrapping_add(u32::from(b)))
            } else {
                0
            },
        ];
        let mut out = Vec::new();
        out.extend_from_slice(magic);
        for f in fields {
            out.extend_from_slice(format!("{f:08x}").as_bytes());
        }
        out.extend_from_slice(name);
        out.push(0);
        while out.len() % 4 != 0 {
            out.push(0);
        }
        out.extend_from_slice(data);
        while out.len() % 4 != 0 {
            out.push(0);
        }
        out
    }

    fn cpio_payload(magic: &[u8; 6]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&cpio_rec(magic, 0o040755, 1, b".", b""));
        out.extend_from_slice(&cpio_rec(magic, 0o040755, 2, b"usr", b""));
        out.extend_from_slice(&cpio_rec(magic, 0o040755, 2, b"usr/share", b""));
        out.extend_from_slice(&cpio_rec(
            magic,
            0o100644,
            1,
            b"usr/share/file.txt",
            b"abcde",
        ));
        out.extend_from_slice(&cpio_rec(magic, 0o100755, 1, b"usr/tool", b"#!/bin/true\n"));
        out.extend_from_slice(&cpio_rec(magic, 0o120777, 1, b"usr/ln", b"tool"));
        out.extend_from_slice(&cpio_rec(magic, 0o100644, 2, b"usr/hard2", b""));
        out.extend_from_slice(&cpio_rec(magic, 0o100644, 2, b"usr/hard1", b"hard!"));
        out.extend_from_slice(&cpio_rec(magic, 0o010644, 1, b"usr/fifo", b""));
        out.extend_from_slice(&cpio_rec(magic, 0o100644, 1, b"../up", b"up"));
        out.extend_from_slice(&cpio_rec(magic, 0o100644, 1, b"/abs", b"abs"));
        out.extend_from_slice(&cpio_rec(
            magic,
            0o100644,
            1,
            b"after_fifo.txt",
            b"after fifo content!",
        ));
        out.extend_from_slice(&cpio_rec(magic, 0, 1, b"TRAILER!!!", b""));
        out.extend_from_slice(b"JUNK AFTER TRAILER");
        out
    }

    fn rpm_header_section(nindex: u32, hsize: usize) -> Vec<u8> {
        let mut v = vec![0x8e, 0xad, 0xe8, 1, 0, 0, 0, 0];
        v.extend_from_slice(&nindex.to_be_bytes());
        v.extend_from_slice(&(hsize as u32).to_be_bytes());
        v.extend_from_slice(&vec![0u8; 16 * nindex as usize + hsize]);
        v
    }

    fn compress_payload(codec: Codec, raw: &[u8]) -> Vec<u8> {
        match codec {
            Codec::None => raw.to_vec(),
            Codec::Gz => {
                let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
                e.write_all(raw).unwrap();
                e.finish().unwrap()
            }
            Codec::Bz2 => {
                let mut e = bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::fast());
                e.write_all(raw).unwrap();
                e.finish().unwrap()
            }
            Codec::Xz => {
                let mut w =
                    lzma_rust2::XzWriter::new(Vec::new(), lzma_rust2::XzOptions::with_preset(1))
                        .unwrap();
                w.write_all(raw).unwrap();
                w.finish().unwrap()
            }
            Codec::Zst => {
                ruzstd::encoding::compress_to_vec(raw, ruzstd::encoding::CompressionLevel::Fastest)
            }
            Codec::Lz4 => {
                let mut e = lz4_flex::frame::FrameEncoder::new(Vec::new());
                e.write_all(raw).unwrap();
                e.finish().unwrap()
            }
            Codec::Br => unreachable!(),
        }
    }

    fn build_rpm(path: &Path, cpio: &[u8], codec: Codec) -> u64 {
        let mut out = vec![0u8; 96];
        out[0..4].copy_from_slice(&[0xed, 0xab, 0xee, 0xdb]);
        // signature header with odd hsize=5 -> forces 8-byte alignment gap
        let sig = rpm_header_section(1, 5);
        out.extend_from_slice(&sig);
        while out.len() % 8 != 0 {
            out.push(0);
        }
        let main_h = rpm_header_section(2, 7);
        out.extend_from_slice(&main_h);
        let payload_off = out.len() as u64;
        out.extend_from_slice(&compress_payload(codec, cpio));
        fs::write(path, &out).unwrap();
        let got = payload_offset(&mut File::open(path).unwrap()).unwrap();
        assert_eq!(got, payload_off);
        got
    }

    fn names(a: &Archive, sub: &str) -> Vec<String> {
        let mut v: Vec<String> = a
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

    #[test]
    fn rpm_all_payload_codecs_and_cpio_quirks() {
        for magic in [*b"070701", *b"070702"] {
            for codec in [
                Codec::None,
                Codec::Gz,
                Codec::Bz2,
                Codec::Xz,
                Codec::Zst,
                Codec::Lz4,
            ] {
                let tmp = tempfile::tempdir().unwrap();
                let p = tmp.path().join("pkg.rpm");
                build_rpm(&p, &cpio_payload(&magic), codec);
                let a = Archive::open(&p, &AtomicU64::new(0), &AtomicBool::new(false)).unwrap();
                assert_eq!(names(&a, ""), ["after_fifo.txt", "usr/"], "{codec:?}");
                assert_eq!(
                    names(&a, "usr"),
                    [
                        "hard1".to_string(),
                        "hard2".into(),
                        "ln".into(),
                        "share/".into(),
                        "tool".into()
                    ],
                    "fifo skipped from listing but index aligned ({codec:?})"
                );
                assert_eq!(names(&a, "usr/share"), ["file.txt"]);
                // find file after skipped fifo: index lookup must point at right entry
                let out = tmp.path().join("out");
                a.unpack(&out, &AtomicU64::new(0), &AtomicBool::new(false))
                    .unwrap();
                assert_eq!(
                    fs::read(out.join("after_fifo.txt")).unwrap(),
                    b"after fifo content!"
                );
                assert_eq!(fs::read(out.join("usr/share/file.txt")).unwrap(), b"abcde");
                assert_eq!(fs::read(out.join("usr/tool")).unwrap(), b"#!/bin/true\n");
                assert_eq!(fs::read(out.join("usr/hard1")).unwrap(), b"hard!");
                assert!(fs::symlink_metadata(out.join("usr/ln")).is_err());
                assert!(fs::symlink_metadata(out.join("usr/hard2")).is_err());
                assert!(fs::symlink_metadata(out.join("usr/fifo")).is_err());
                assert!(!tmp.path().join("up").exists());
                assert!(!tmp.path().join("abs").exists());

                // single-entry extraction by index after skipped specials and dirs
                let (_t, f) = a
                    .extract_temp(
                        "usr/tool",
                        u64::MAX,
                        &AtomicU64::new(0),
                        &AtomicBool::new(false),
                    )
                    .unwrap();
                assert_eq!(fs::read(f).unwrap(), b"#!/bin/true\n");
                let (_t, f) = a
                    .extract_temp(
                        "usr/share/file.txt",
                        u64::MAX,
                        &AtomicU64::new(0),
                        &AtomicBool::new(false),
                    )
                    .unwrap();
                assert_eq!(fs::read(f).unwrap(), b"abcde");
            }
        }
    }

    #[test]
    fn rpm_rejects_bad_magic_and_truncations() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("bad.rpm");
        // valid rpm then corrupt payload magic
        let poff = build_rpm(&p, &cpio_payload(b"070701"), Codec::None);
        let mut f = fs::OpenOptions::new().write(true).open(&p).unwrap();
        f.seek(SeekFrom::Start(poff)).unwrap();
        f.write_all(&[0xff, 0xee, 0xdd, 0xcc]).unwrap();
        drop(f);
        assert!(Archive::open(&p, &AtomicU64::new(0), &AtomicBool::new(false)).is_err());

        // truncated lead
        fs::write(&p, [0xed, 0xab, 0xee]).unwrap();
        assert!(Archive::open(&p, &AtomicU64::new(0), &AtomicBool::new(false)).is_err());

        // payload unknown codec
        let mut out = vec![0u8; 96];
        out[0..4].copy_from_slice(&[0xed, 0xab, 0xee, 0xdb]);
        out.extend_from_slice(&rpm_header_section(1, 5));
        while out.len() % 8 != 0 {
            out.push(0);
        }
        out.extend_from_slice(&rpm_header_section(2, 7));
        out.extend_from_slice(b"NOT_A_KNOWN_CODEC");
        fs::write(&p, &out).unwrap();
        assert!(Archive::open(&p, &AtomicU64::new(0), &AtomicBool::new(false)).is_err());
    }

    #[test]
    fn rpm_truncated_requested_entry_fails_without_publishing_target() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("trunc.rpm");
        let poff = build_rpm(&p, &cpio_payload(b"070701"), Codec::None);
        let a = Archive::open(&p, &AtomicU64::new(0), &AtomicBool::new(false)).unwrap();
        let all = fs::read(&p).unwrap();
        let rel = all[poff as usize..]
            .windows(5)
            .position(|w| w == b"abcde")
            .expect("payload marker in uncompressed rpm");
        let data_pos = poff as usize + rel;
        // Cut the file 2 bytes into the 5-byte entry: remaining > 0 but underlying read hits EOF.
        fs::OpenOptions::new()
            .write(true)
            .open(&p)
            .unwrap()
            .set_len((data_pos + 2) as u64)
            .unwrap();

        let dest = tmp.path().join("out").join("file.txt");
        assert!(
            a.extract(
                "usr/share/file.txt",
                &dest,
                u64::MAX,
                &AtomicU64::new(0),
                &AtomicBool::new(false),
            )
            .is_err()
        );
        assert!(!dest.exists(), "short target was published");
        assert!(
            a.extract_temp(
                "usr/share/file.txt",
                u64::MAX,
                &AtomicU64::new(0),
                &AtomicBool::new(false)
            )
            .is_err()
        );
    }

    #[test]
    fn rpm_070702_checksum_enforced_before_publish_and_skipped_entries_tolerated() {
        let tmp = tempfile::tempdir().unwrap();
        for magic in [*b"070702", *b"070701"] {
            let mut raw = cpio_payload(&magic);
            let pos = raw.windows(5).position(|w| w == b"abcde").unwrap();
            raw[pos + 2] = b'X'; // one changed data byte, header checksum untouched
            let p = tmp.path().join("crc.rpm");
            build_rpm(&p, &raw, Codec::None);
            let a = Archive::open(&p, &AtomicU64::new(0), &AtomicBool::new(false)).unwrap();

            let res = a.extract_temp(
                "usr/share/file.txt",
                u64::MAX,
                &AtomicU64::new(0),
                &AtomicBool::new(false),
            );
            if magic == *b"070702" {
                assert!(res.is_err(), "070702 checksum mismatch must fail");
                // An unrequested corrupt predecessor does not block later clean entries.
                let (_t, f) = a
                    .extract_temp(
                        "usr/tool",
                        u64::MAX,
                        &AtomicU64::new(0),
                        &AtomicBool::new(false),
                    )
                    .unwrap();
                assert_eq!(fs::read(f).unwrap(), b"#!/bin/true\n");
            } else {
                let (_t, f) = res.unwrap();
                assert_eq!(fs::read(f).unwrap(), b"abXde");
            }
        }
    }

    #[test]
    fn rpm_drain_checks_cancellation_between_bounded_reads() {
        use super::CpioReader;
        use crate::Error;
        use std::cell::Cell;
        use std::io::Cursor;
        use std::sync::atomic::Ordering;

        struct TripAfter<'a> {
            inner: Cursor<Vec<u8>>,
            limit: u64,
            cancel: &'a AtomicBool,
            total: &'a Cell<usize>,
        }
        impl std::io::Read for TripAfter<'_> {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                let n = self.inner.read(buf)?;
                self.total.set(self.total.get() + n);
                if self.total.get() as u64 >= self.limit {
                    self.cancel.store(true, Ordering::Relaxed);
                }
                Ok(n)
            }
        }

        let mut payload = cpio_rec(b"070701", 0o100644, 1, b"big", &vec![0x5au8; 1024 * 1024]);
        payload.extend_from_slice(&cpio_rec(b"070701", 0, 1, b"TRAILER!!!", b""));
        let cancel = AtomicBool::new(false);
        let total = Cell::new(0usize);
        let inner = TripAfter {
            inner: Cursor::new(payload),
            limit: 4096,
            cancel: &cancel,
            total: &total,
        };
        let mut cpio = CpioReader::new(Box::new(inner), &cancel);
        let first = cpio.next_entry().unwrap().unwrap();
        assert_eq!(first.name, b"big");
        assert!(matches!(cpio.next_entry(), Err(Error::Cancelled)));
        assert!(
            total.get() < 256 * 1024,
            "cancel did not stop drain promptly: {} bytes read",
            total.get()
        );
    }
}
