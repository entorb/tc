//! `.cab` reader for None, MSZIP and LZX folders, decoding each folder in one pass.
//!
//! Written for tc because `cab`'s public reader decompresses blocks 0..offset from scratch on
//! every `read_file` call (quadratic on multi-file folders) and looks entries up by name.
//! MSZIP dictionary scheme and checksum/layout notes follow rust-cab (MIT, M. Steele) and MS-MCI.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use flate2::{Decompress, FlushDecompress};
use lzxd::{Lzxd, WindowSize};
use tempfile::NamedTempFile;

use super::{Archive, Item, ItemSource, dos_fields_time, err, sanitize};
use crate::{Error, Result, io_err, ops};

const FLAG_PREV_CABINET: u16 = 0x1;
const FLAG_NEXT_CABINET: u16 = 0x2;
const FLAG_RESERVE_PRESENT: u16 = 0x4;
const MAX_BLOCK_UNCOMP: usize = 32768;
const MAX_NAME_BYTES: usize = 4096;

#[derive(Clone, Copy, Debug)]
enum Method {
    None,
    MsZip,
    Lzx(WindowSize),
}

#[derive(Debug)]
struct Folder {
    data_off: u64,
    blocks: usize,
    method: Method,
}

struct CabEntry {
    folder: usize,
    offset: u64,
    size: u64,
    modified: Option<std::time::SystemTime>,
    path: Option<String>,
}

fn u16_at(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([b[i], b[i + 1]])
}

fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

fn lzx_window(bits: u16) -> Result<WindowSize> {
    Ok(match bits {
        15 => WindowSize::KB32,
        16 => WindowSize::KB64,
        17 => WindowSize::KB128,
        18 => WindowSize::KB256,
        19 => WindowSize::KB512,
        20 => WindowSize::MB1,
        21 => WindowSize::MB2,
        22 => WindowSize::MB4,
        23 => WindowSize::MB8,
        24 => WindowSize::MB16,
        25 => WindowSize::MB32,
        _ => return Err(err(format!("invalid CAB LZX window size {bits}"))),
    })
}

/// CAB `CSum` accumulator (XOR of 32-bit LE words, MS-MCI fold for tail bytes; rust-cab MIT).
struct CabChecksum {
    value: u32,
    rem: u32,
    shift: u32,
}

impl CabChecksum {
    fn new() -> Self {
        Self {
            value: 0,
            rem: 0,
            shift: 0,
        }
    }

    fn update(&mut self, data: &[u8]) {
        for &b in data {
            self.rem |= u32::from(b) << self.shift;
            self.shift += 8;
            if self.shift == 32 {
                self.value ^= self.rem;
                self.rem = 0;
                self.shift = 0;
            }
        }
    }

    fn value(self) -> u32 {
        let r = self.rem;
        match self.shift {
            0 => self.value,
            8 => self.value ^ r,
            16 => self.value ^ (r >> 8) ^ ((r & 0xff) << 8),
            _ => self.value ^ (r >> 16) ^ (r & 0xff00) ^ ((r & 0xff) << 16),
        }
    }
}

/// Nonzero `csum` covers CFDATA reserve bytes plus data and is XORed with both size fields;
/// zero `csum` means the writer omitted the checksum.
fn check_block_csum(
    csum: u32,
    reserve: &[u8],
    raw: &[u8],
    cb_data: u16,
    cb_uncomp: u16,
) -> Result<()> {
    if csum == 0 {
        return Ok(());
    }
    let mut ck = CabChecksum::new();
    ck.update(reserve);
    ck.update(raw);
    let got = ck.value() ^ (u32::from(cb_data) | (u32::from(cb_uncomp) << 16));
    if got != csum {
        return Err(err("CAB block checksum mismatch"));
    }
    Ok(())
}

fn method_of(type_compress: u16) -> Result<Method> {
    match type_compress & 0x000f {
        0 => Ok(Method::None),
        1 => Ok(Method::MsZip),
        3 => lzx_window((type_compress >> 8) & 0x1f).map(Method::Lzx),
        2 => Err(err("CAB Quantum compression is not supported")),
        other => Err(err(format!("unsupported CAB compression type {other}"))),
    }
}

fn read_exact_at<R: Read>(r: &mut R, buf: &mut [u8]) -> Result<()> {
    r.read_exact(buf).map_err(|e| {
        if e.kind() == io::ErrorKind::UnexpectedEof {
            err("truncated CAB file")
        } else {
            err(e)
        }
    })
}

fn skip<R: Seek>(r: &mut R, n: u64) -> Result<()> {
    r.seek(SeekFrom::Current(n as i64)).map(|_| ()).map_err(err)
}

fn read_name<R: io::BufRead>(r: &mut R) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let mut b = [0u8; 1];
        r.read_exact(&mut b)
            .map_err(|e| err(format!("CAB name: {e}")))?;
        if b[0] == 0 {
            return Ok(out);
        }
        if out.len() >= MAX_NAME_BYTES {
            return Err(err("CAB file name too long"));
        }
        out.push(b[0]);
    }
}

fn parse_cab(file: &File) -> Result<(u8, Vec<Folder>, Vec<CabEntry>)> {
    let mut r = BufReader::new(file);
    let mut hdr = [0u8; 36];
    read_exact_at(&mut r, &mut hdr)?;
    if &hdr[0..4] != b"MSCF" {
        return Err(err("not a CAB file (bad MSCF signature)"));
    }
    let coff_files = u64::from(u32_at(&hdr, 16));
    let c_folders = u16_at(&hdr, 26);
    let c_files = u16_at(&hdr, 28);
    let flags = u16_at(&hdr, 30);
    if flags & (FLAG_PREV_CABINET | FLAG_NEXT_CABINET) != 0 {
        return Err(err("multi-cabinet CAB files are not supported"));
    }
    let mut folder_reserve = 0u8;
    let mut data_reserve = 0u8;
    let mut folder_table = 36u64;
    if flags & FLAG_RESERVE_PRESENT != 0 {
        r.seek(SeekFrom::Start(36)).map_err(err)?;
        let mut rs = [0u8; 4];
        read_exact_at(&mut r, &mut rs)?;
        let cb_header = u16_at(&rs, 0) as u64;
        folder_reserve = rs[2];
        data_reserve = rs[3];
        folder_table = 40 + cb_header;
    }
    // `data_reserve` applies to CFDATA blocks (skipped in extract_folder); folder table
    // entries carry `folder_reserve` bytes each.
    r.seek(SeekFrom::Start(folder_table)).map_err(err)?;
    let mut folders = Vec::with_capacity(c_folders as usize);
    for _ in 0..c_folders {
        let mut fb = [0u8; 8];
        read_exact_at(&mut r, &mut fb)?;
        skip(&mut r, u64::from(folder_reserve))?;
        folders.push(Folder {
            data_off: u64::from(u32_at(&fb, 0)),
            blocks: u16_at(&fb, 4) as usize,
            method: method_of(u16_at(&fb, 6))?,
        });
    }
    r.seek(SeekFrom::Start(coff_files)).map_err(err)?;
    let mut entries = Vec::with_capacity(c_files as usize);
    for _ in 0..c_files {
        let mut eb = [0u8; 16];
        read_exact_at(&mut r, &mut eb)?;
        let name = read_name(&mut r)?;
        let folder = usize::from(u16_at(&eb, 8));
        if folder >= 0xfffd {
            return Err(err("multi-cabinet CAB files are not supported"));
        }
        if folder >= folders.len() {
            return Err(err("CAB entry folder index out of range"));
        }
        // CAB names are Windows paths: `\` separates directories on every OS.
        let norm: Vec<u8> = name
            .iter()
            .map(|b| if *b == b'\\' { b'/' } else { *b })
            .collect();
        entries.push(CabEntry {
            folder,
            offset: u64::from(u32_at(&eb, 4)),
            size: u64::from(u32_at(&eb, 0)),
            modified: dos_fields_time(u16_at(&eb, 10), u16_at(&eb, 12)),
            path: sanitize(&norm),
        });
    }
    Ok((data_reserve, folders, entries))
}

pub(super) fn list(a: &Archive, _progress: &AtomicU64, cancel: &AtomicBool) -> Result<Vec<Item>> {
    if cancel.load(Ordering::Relaxed) {
        return Err(Error::Cancelled);
    }
    let f = ops::open_regular(&a.file).map_err(io_err(&a.file))?;
    let (_, _folders, entries) = parse_cab(&f)?;
    let mut items = Vec::new();
    for (index, e) in entries.into_iter().enumerate() {
        let Some(path) = e.path else { continue };
        items.push(Item {
            path,
            index,
            size: e.size,
            modified: e.modified,
            is_dir: false,
            link: false,
            src: ItemSource::Main,
        });
    }
    Ok(items)
}

/// MSZIP block decoder with rolling 32 KiB dictionary (MS-MCI scheme, as in rust-cab).
struct MsZip {
    dec: Decompress,
    dict: Vec<u8>,
    dict_in: Vec<u8>,
    scratch: Vec<u8>,
}

impl MsZip {
    fn new() -> Self {
        Self {
            dec: Decompress::new(false),
            dict: Vec::new(),
            dict_in: Vec::new(),
            scratch: vec![0u8; MAX_BLOCK_UNCOMP],
        }
    }

    fn decompress_block(&mut self, data: &[u8], uncomp: usize) -> Result<Vec<u8>> {
        if data.len() < 2 || data[0] != b'C' || data[1] != b'K' {
            return Err(err("MSZIP block has invalid CK signature"));
        }
        self.dec.reset(false);
        if !self.dict.is_empty() {
            let len = self.dict.len() as u16;
            let dict_len = self.dict.len();
            self.dict_in.clear();
            self.dict_in.push(0);
            self.dict_in.extend_from_slice(&len.to_le_bytes());
            self.dict_in.extend_from_slice(&(!len).to_le_bytes());
            self.dict_in.extend_from_slice(&self.dict);
            let before = self.dec.total_out();
            self.dec
                .decompress(
                    &self.dict_in,
                    &mut self.scratch[..dict_len],
                    FlushDecompress::Sync,
                )
                .map_err(|e| err(format!("MSZIP dictionary seed failed: {e}")))?;
            if (self.dec.total_out() - before) as usize != dict_len {
                return Err(err("MSZIP dictionary seed failed"));
            }
        }
        // Copy decoded block out of scratch, then feed it back as dictionary tail.
        let mut out = vec![0u8; uncomp];
        let before = self.dec.total_out();
        self.dec
            .decompress(&data[2..], &mut out, FlushDecompress::Finish)
            .map_err(|e| err(format!("MSZIP decode failed: {e}")))?;
        if (self.dec.total_out() - before) as usize != uncomp {
            return Err(err("MSZIP block uncompressed size mismatch"));
        }
        if out.len() >= MAX_BLOCK_UNCOMP {
            self.dict.clear();
            self.dict
                .extend_from_slice(&out[out.len() - MAX_BLOCK_UNCOMP..]);
        } else {
            let total = self.dict.len() + out.len();
            if total > MAX_BLOCK_UNCOMP {
                self.dict.drain(..total - MAX_BLOCK_UNCOMP);
            }
            self.dict.extend_from_slice(&out);
        }
        Ok(out)
    }
}

enum FolderDecoder {
    None,
    MsZip(Box<MsZip>),
    Lzx(Box<Lzxd>),
}

impl FolderDecoder {
    fn new(m: Method) -> Self {
        match m {
            Method::None => Self::None,
            Method::MsZip => Self::MsZip(Box::new(MsZip::new())),
            Method::Lzx(w) => Self::Lzx(Box::new(Lzxd::new(w))),
        }
    }

    fn block(&mut self, raw: &[u8], uncomp: usize) -> Result<Vec<u8>> {
        match self {
            Self::None => {
                if raw.len() != uncomp {
                    return Err(err("CAB uncompressed block size mismatch"));
                }
                Ok(raw.to_vec())
            }
            Self::MsZip(m) => m.decompress_block(raw, uncomp),
            Self::Lzx(lz) => lz
                .decompress_next(raw, uncomp)
                .map(<[u8]>::to_vec)
                .map_err(|e| err(format!("LZX decode failed: {e:?}"))),
        }
    }
}

struct OpenTmp {
    tmp: NamedTempFile,
    target: PathBuf,
    modified: Option<std::time::SystemTime>,
    written: u64,
}

impl OpenTmp {
    fn write(&mut self, data: &[u8], limit: u64, progress: &AtomicU64) -> Result<()> {
        if self.written + data.len() as u64 > limit {
            return Err(err("entry too large"));
        }
        self.tmp
            .as_file_mut()
            .write_all(data)
            .map_err(io_err(&self.target))?;
        self.written += data.len() as u64;
        progress.fetch_add(data.len() as u64, Ordering::Relaxed);
        Ok(())
    }

    fn finish(self) -> Result<()> {
        let f = self
            .tmp
            .persist_noclobber(&self.target)
            .map_err(|e| io_err(&self.target)(e.error))?;
        if let Some(t) = self.modified {
            let _ = f.set_modified(t);
        }
        Ok(())
    }
}

struct Wanted {
    offset: u64,
    size: u64,
    target: PathBuf,
    modified: Option<std::time::SystemTime>,
}

struct FolderSink<'a> {
    targets: Vec<Wanted>,
    next: usize,
    pos: u64,
    cur: Option<OpenTmp>,
    limit: u64,
    progress: &'a AtomicU64,
    cancel: &'a AtomicBool,
}

impl<'a> FolderSink<'a> {
    fn new(
        targets: Vec<Wanted>,
        limit: u64,
        progress: &'a AtomicU64,
        cancel: &'a AtomicBool,
    ) -> Self {
        Self {
            targets,
            next: 0,
            pos: 0,
            cur: None,
            limit,
            progress,
            cancel,
        }
    }

    fn all_done(&self) -> bool {
        self.next >= self.targets.len()
    }

    fn open_cur(&mut self) -> Result<()> {
        if self.cur.is_some() {
            return Ok(());
        }
        let t = &self.targets[self.next];
        let dir = t.target.parent().unwrap_or_else(|| Path::new("."));
        std::fs::create_dir_all(dir).map_err(io_err(dir))?;
        let tmp = tempfile::Builder::new()
            .prefix(".tc-tmp-")
            .tempfile_in(dir)
            .map_err(io_err(dir))?;
        self.cur = Some(OpenTmp {
            tmp,
            target: t.target.clone(),
            modified: t.modified,
            written: 0,
        });
        Ok(())
    }

    fn finish_cur(&mut self) -> Result<()> {
        if let Some(cur) = self.cur.take() {
            cur.finish()?;
        }
        Ok(())
    }

    /// Drain zero-sized (or completed) targets at the current position; return `false` when
    /// a non-empty target is still pending.
    fn settle_ready(&mut self) -> Result<bool> {
        while self.next < self.targets.len() {
            if self.cancel.load(Ordering::Relaxed) {
                return Err(Error::Cancelled);
            }
            let t = &self.targets[self.next];
            if t.offset + t.size <= self.pos {
                if self.cur.is_none() && t.size == 0 {
                    self.open_cur()?;
                }
                self.finish_cur()?;
                self.next += 1;
                continue;
            }
            break;
        }
        Ok(self.all_done())
    }

    fn feed(&mut self, mut chunk: &[u8]) -> Result<()> {
        while !chunk.is_empty() {
            if self.settle_ready()? {
                return Ok(());
            }
            let t_off = self.targets[self.next].offset;
            if self.pos < t_off {
                let skip = (t_off - self.pos).min(chunk.len() as u64) as usize;
                self.pos += skip as u64;
                chunk = &chunk[skip..];
                continue;
            }
            self.open_cur()?;
            let t_end = t_off + self.targets[self.next].size;
            let n = (t_end - self.pos).min(chunk.len() as u64) as usize;
            if let Some(cur) = self.cur.as_mut() {
                cur.write(&chunk[..n], self.limit, self.progress)?;
            }
            self.pos += n as u64;
            chunk = &chunk[n..];
            if self.pos == t_end {
                self.finish_cur()?;
                self.next += 1;
            }
        }
        Ok(())
    }

    fn finish_all(mut self) -> Result<()> {
        // Targets at or before the end position that are zero-sized (or already done).
        self.settle_ready()?;
        if !self.all_done() {
            return Err(err("CAB entry extends past folder data"));
        }
        self.finish_cur()
    }
}

fn extract_folder(
    f: &mut File,
    folder: &Folder,
    data_reserve: u8,
    sink: &mut FolderSink<'_>,
) -> Result<()> {
    f.seek(SeekFrom::Start(folder.data_off))
        .map_err(io_err("cab data"))?;
    let mut dec = FolderDecoder::new(folder.method);
    for _ in 0..folder.blocks {
        if sink.all_done() {
            return Ok(());
        }
        if sink.cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        let mut hdr = [0u8; 8];
        read_exact_at(f, &mut hdr)?;
        let csum = u32_at(&hdr, 0);
        let cb_data = u16_at(&hdr, 4);
        let cb_uncomp = u16_at(&hdr, 6);
        if usize::from(cb_uncomp) > MAX_BLOCK_UNCOMP {
            return Err(err("CAB block uncompressed size exceeds 32 KiB"));
        }
        let mut reserve = vec![0u8; usize::from(data_reserve)];
        read_exact_at(f, &mut reserve)?;
        let mut raw = vec![0u8; usize::from(cb_data)];
        read_exact_at(f, &mut raw)?;
        check_block_csum(csum, &reserve, &raw, cb_data, cb_uncomp)?;
        let out = dec.block(&raw, usize::from(cb_uncomp))?;
        if out.len() != usize::from(cb_uncomp) {
            return Err(err("CAB block decoded length mismatch"));
        }
        sink.feed(&out)?;
    }
    Ok(())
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
    let mut f = ops::open_regular(&a.file).map_err(io_err(&a.file))?;
    let (data_reserve, folders, entries) = parse_cab(&f)?;
    let mut by_folder: HashMap<usize, Vec<Wanted>> = HashMap::new();
    for (&index, (target, it)) in files {
        let e = entries
            .get(index)
            .ok_or_else(|| err("CAB entry index out of range"))?;
        by_folder.entry(e.folder).or_default().push(Wanted {
            offset: e.offset,
            size: e.size,
            target: target.clone(),
            modified: it.modified,
        });
    }
    let mut order: Vec<usize> = by_folder.keys().copied().collect();
    order.sort_unstable();
    for fi in order {
        let mut list = by_folder.remove(&fi).unwrap_or_default();
        // zero-sized files share offset 0 (or next file's offset) with the following file
        list.sort_by_key(|w| (w.offset, w.size));
        for pair in list.windows(2) {
            if pair[0].offset + pair[0].size > pair[1].offset {
                return Err(err("overlapping CAB file offsets"));
            }
        }
        let folder = folders
            .get(fi)
            .ok_or_else(|| err("CAB folder index out of range"))?;
        let mut sink = FolderSink::new(list, limit, progress, cancel);
        extract_folder(&mut f, folder, data_reserve, &mut sink)?;
        sink.finish_all()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        Archive, AtomicBool, AtomicU64, File, Method, check_block_csum, parse_cab, u16_at, u32_at,
    };
    use crate::archive::golden;
    use std::collections::BTreeMap;
    use std::fs;
    use std::io::Write;

    fn open(p: &std::path::Path) -> Archive {
        Archive::open(p, &AtomicU64::new(0), &AtomicBool::new(false)).unwrap()
    }

    fn check_makecab(p: &std::path::Path, has_zero: bool) {
        let a = open(p);
        let out = p
            .parent()
            .unwrap()
            .join(format!("out_{}", p.file_name().unwrap().to_string_lossy()));
        a.unpack(&out, &AtomicU64::new(0), &AtomicBool::new(false))
            .unwrap();
        assert_eq!(fs::read(out.join("empty")).unwrap(), b"");
        assert_eq!(fs::read(out.join("dir1/file1")).unwrap(), EXPECT_FILE1);
        assert_eq!(fs::read(out.join("dir2/file2")).unwrap(), EXPECT_FILE2);
        if has_zero {
            let zero = fs::read(out.join("zero")).unwrap();
            assert_eq!(zero.len(), 33000);
            assert!(zero.iter().all(|b| *b == 0));
        } else {
            assert!(!out.join("zero").exists());
        }
        // single entry F3/F5 extraction from a multi-file folder
        let (_t, f) = a
            .extract_temp(
                "dir2/file2",
                u64::MAX,
                &AtomicU64::new(0),
                &AtomicBool::new(false),
            )
            .unwrap();
        assert_eq!(fs::read(f).unwrap(), EXPECT_FILE2);
        assert!(
            a.extract_temp(
                "dir1/file1",
                10,
                &AtomicU64::new(0),
                &AtomicBool::new(false)
            )
            .is_err()
        );
    }

    const EXPECT_FILE1: &[u8] = b"                          file 1 contents\nhello\nhello\nhello\n";
    const EXPECT_FILE2: &[u8] =
        b"                          file 2 contents\nhello\nhello\nhello\nhello\nhello\nhello\n";

    #[test]
    fn golden_makecab_store_mszip_lzx() {
        let tmp = tempfile::tempdir().unwrap();
        for (name, hex, zero) in [
            ("store.cab", golden::CAB_STORE, false),
            ("mszip.cab", golden::CAB_MSZIP, true),
            ("lzx.cab", golden::CAB_LZX, true),
        ] {
            let p = tmp.path().join(name);
            fs::write(&p, golden::unhex(hex)).unwrap();
            check_makecab(&p, zero);
        }

        // multi-cabinet flag rejected on open
        let mp = tmp.path().join("multi.p1.cab");
        fs::write(&mp, golden::unhex(golden::CAB_MULTI_P1)).unwrap();
        assert!(Archive::open(&mp, &AtomicU64::new(0), &AtomicBool::new(false)).is_err());
    }

    #[test]
    fn cab_crate_builder_roundtrip_with_reserve_and_folders() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("rt.cab");
        let mut cb = cab::CabinetBuilder::new();
        cb.set_reserve_data(vec![0xaa, 0xbb]); // header reserve (cbCFHeader = 2)
        {
            let f1 = cb.add_folder(cab::CompressionType::None);
            f1.set_reserve_data(vec![1, 2, 3]); // folder reserve (cbCFFolder = 3)
            f1.add_file("dir1/same.txt");
            f1.add_file("empty.txt");
        }
        {
            let f2 = cb.add_folder(cab::CompressionType::MsZip);
            f2.add_file("dir2/same.txt");
            f2.add_file("big.bin");
        }
        let big: Vec<u8> = (0..100_000usize).map(|i| ((i / 37) % 251) as u8).collect();
        let mut contents: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        contents.insert("dir1/same.txt".into(), b"in dir1".to_vec());
        contents.insert("empty.txt".into(), Vec::new());
        contents.insert(
            "dir2/same.txt".into(),
            b"in dir2 different content".to_vec(),
        );
        contents.insert("big.bin".into(), big.clone());
        let f = File::create(&p).unwrap();
        let mut cw = cb.build(f).unwrap();
        while let Some(mut fw) = cw.next_file().unwrap() {
            let data = contents.get(fw.file_name()).unwrap().clone();
            fw.write_all(&data).unwrap();
        }
        cw.finish().unwrap();

        let a = open(&p);
        let out = tmp.path().join("out");
        a.unpack(&out, &AtomicU64::new(0), &AtomicBool::new(false))
            .unwrap();
        assert_eq!(fs::read(out.join("dir1/same.txt")).unwrap(), b"in dir1");
        assert_eq!(
            fs::read(out.join("dir2/same.txt")).unwrap(),
            b"in dir2 different content"
        );
        assert_eq!(fs::read(out.join("empty.txt")).unwrap(), b"");
        assert_eq!(fs::read(out.join("big.bin")).unwrap(), big);
        // extraction order independence: pull big.bin first via temp then smaller entries
        let (_t, f) = a
            .extract_temp(
                "big.bin",
                u64::MAX,
                &AtomicU64::new(0),
                &AtomicBool::new(false),
            )
            .unwrap();
        assert_eq!(fs::read(f).unwrap(), big);
        let (_t, f) = a
            .extract_temp(
                "dir1/same.txt",
                u64::MAX,
                &AtomicU64::new(0),
                &AtomicBool::new(false),
            )
            .unwrap();
        assert_eq!(fs::read(f).unwrap(), b"in dir1");
    }

    #[test]
    fn bad_mszip_signature_fails_without_partial_target() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("bad.cab");
        let mut bytes = golden::unhex(golden::CAB_MSZIP);
        fs::write(&p, &bytes).unwrap();
        let f = File::open(&p).unwrap();
        let (_r, folders, _e) = parse_cab(&f).unwrap();
        let mszip_folder = folders
            .iter()
            .find(|fo| matches!(fo.method, Method::MsZip))
            .unwrap();
        // corrupt 'C' of 'CK' in first CFDATA block
        let pos = (mszip_folder.data_off + 8) as usize;
        bytes[pos] = b'X';
        fs::write(&p, &bytes).unwrap();
        let a = open(&p);
        let target = tmp.path().join("zero_out");
        assert!(
            a.extract(
                "zero",
                &target,
                u64::MAX,
                &AtomicU64::new(0),
                &AtomicBool::new(false)
            )
            .is_err()
        );
        assert!(!target.exists());
    }

    #[cfg(unix)] // FIFOs are Unix-only; mkfifo works on Linux and macOS
    #[test]
    fn cab_fifo_fails_without_blocking() {
        let tmp = tempfile::tempdir().unwrap();
        let fifo = tmp.path().join("pipe.cab");
        let ok = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap()
            .success();
        assert!(ok);
        assert!(Archive::open(&fifo, &AtomicU64::new(0), &AtomicBool::new(false)).is_err());
    }

    #[test]
    fn cab_store_checksum_catches_corruption_and_allows_zero_checksum() {
        let tmp = tempfile::tempdir().unwrap();
        let mut bytes = golden::unhex(golden::CAB_STORE);
        fs::write(tmp.path().join("orig.cab"), &bytes).unwrap();
        let orig = File::open(tmp.path().join("orig.cab")).unwrap();
        let (data_reserve, folders, _) = parse_cab(&orig).unwrap();
        assert_eq!(data_reserve, 0);
        let block_off = folders[0].data_off as usize;
        let csum = u32_at(&bytes, block_off);
        let cb_data = u16_at(&bytes, block_off + 4);
        let cb_uncomp = u16_at(&bytes, block_off + 6);
        assert_ne!(csum, 0, "makecab STORE fixture carries a checksum");

        // Unit-level: reserve bytes and both size fields participate in csum.
        let raw = &bytes[block_off + 8..block_off + 8 + usize::from(cb_data)];
        assert!(check_block_csum(csum, &[], raw, cb_data, cb_uncomp).is_ok());
        assert!(check_block_csum(csum, &[], raw, cb_data.wrapping_add(1), cb_uncomp).is_err());
        assert!(check_block_csum(csum, &[1], raw, cb_data, cb_uncomp).is_err());
        assert!(check_block_csum(0, &[9], b"anything", 8, 8).is_ok());

        // One changed STORE payload byte with unchanged checksum: extraction fails, nothing published.
        let payload_pos = block_off + 8;
        bytes[payload_pos] ^= 0x01;
        let bad = tmp.path().join("bad.cab");
        fs::write(&bad, &bytes).unwrap();
        let a = open(&bad);
        let entry = a.items.iter().find(|i| i.size > 0).unwrap();
        let target = tmp.path().join("out").join(&entry.path);
        assert!(
            a.extract(
                &entry.path,
                &target,
                u64::MAX,
                &AtomicU64::new(0),
                &AtomicBool::new(false)
            )
            .is_err()
        );
        assert!(!target.exists());

        // Same changed payload with checksum omitted (0): supported and extracts.
        bytes[block_off..block_off + 4].fill(0);
        fs::write(&bad, &bytes).unwrap();
        a.extract(
            &entry.path,
            &target,
            u64::MAX,
            &AtomicU64::new(0),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert!(target.is_file());
    }
}
