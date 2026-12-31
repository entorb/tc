//! `.deb` reader: a small `ar` walker over `data.tar*` and `control.tar*`.
//!
//! Data entries sit at the panel root; control entries appear under `DEBIAN/`. `Item::src`
//! records which tar stream holds each entry so viewing one never decompresses the other,
//! and unpacking passes the right stream for every wanted entry.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use super::{
    Archive, Codec, Counting, Item, ItemSource, check_list_budget, decode, err, extract_tar_into,
    tar_item,
};
use crate::{Error, Result, io_err};

const AR_MAGIC: &[u8; 8] = b"!<arch>\n";
const MAX_LONG_NAMES: u64 = 16 * 1024 * 1024;
/// One ar member name ceiling (BSD `#1/` or GNU long-name entry) before allocating.
const MAX_AR_NAME: u64 = 64 * 1024;
/// Outer ar member count and aggregate name bytes budget (a deb has only a few members).
const MAX_AR_MEMBERS: usize = 4096;
/// Raw tar records per stream, far below `CONTROL_INDEX_BASE` so item namespaces never meet.
const MAX_TAR_RECORDS: usize = 2_000_000;
/// Index base for control.tar items so Item.index stays unique across both tar streams.
const CONTROL_INDEX_BASE: usize = 1 << 30;

struct ArMember {
    name: Vec<u8>,
    data_off: u64,
    data_size: u64,
}

fn parse_dec(b: &[u8]) -> Option<u64> {
    std::str::from_utf8(b).ok()?.trim().parse().ok()
}

fn long_name_at(table: &[u8], off: u64) -> Result<Vec<u8>> {
    let start = usize::try_from(off).map_err(|_| err("ar long-name offset out of range"))?;
    if start >= table.len() {
        return Err(err("ar long-name offset out of range"));
    }
    let rest = &table[start..];
    let end = rest.iter().position(|b| *b == b'\n').unwrap_or(rest.len());
    let mut slice = &rest[..end];
    if slice.last() == Some(&b'/') {
        slice = &slice[..slice.len() - 1];
    }
    if slice.len() as u64 > MAX_AR_NAME {
        return Err(err("ar long name too long"));
    }
    Ok(slice.to_vec())
}

fn plain_name(raw_id: &[u8]) -> Vec<u8> {
    let id = raw_id.trim_ascii_end();
    id.strip_suffix(b"/").unwrap_or(id).to_vec()
}

fn ar_members(file: &File) -> Result<Vec<ArMember>> {
    let file_len = file.metadata().map_err(io_err("deb"))?.len();
    let mut f = file;
    f.seek(SeekFrom::Start(0)).map_err(io_err("deb"))?;
    let mut magic = [0u8; 8];
    f.read_exact(&mut magic)
        .map_err(|e| err(format!("deb ar magic: {e}")))?;
    if &magic != AR_MAGIC {
        return Err(err("not a deb (ar) archive"));
    }
    let mut pos = 8u64;
    let mut long_names: Vec<u8> = Vec::new();
    let mut out = Vec::new();
    let mut name_bytes = 0usize;
    while pos.checked_add(60).is_some_and(|end| end <= file_len) {
        f.seek(SeekFrom::Start(pos)).map_err(io_err("deb"))?;
        let mut hdr = [0u8; 60];
        f.read_exact(&mut hdr)
            .map_err(|e| err(format!("ar header: {e}")))?;
        if &hdr[58..60] != b"`\n" {
            return Err(err("invalid ar member header"));
        }
        let size = parse_dec(&hdr[48..58]).ok_or_else(|| err("bad ar member size"))?;
        let data_off = pos + 60;
        if data_off.checked_add(size).is_none_or(|end| end > file_len) {
            return Err(err("ar member extends past end of file"));
        }
        let id = &hdr[0..16];
        let id_trim = id.trim_ascii_end();
        let next_pos = data_off + ((size + 1) & !1);
        if id_trim == b"//" {
            if size > MAX_LONG_NAMES {
                return Err(err("ar long-name table too large"));
            }
            let mut buf = vec![0u8; size as usize];
            f.seek(SeekFrom::Start(data_off)).map_err(io_err("deb"))?;
            f.read_exact(&mut buf)
                .map_err(|e| err(format!("ar names: {e}")))?;
            long_names = buf;
            pos = next_pos;
            continue;
        }
        if id_trim != b"/" {
            let (name, m_off, m_size) =
                member_name_and_data(id_trim, size, data_off, f, &long_names)?;
            name_bytes += name.len();
            if out.len() >= MAX_AR_MEMBERS || name_bytes as u64 > MAX_LONG_NAMES {
                return Err(err("ar member metadata exceeds budget"));
            }
            out.push(ArMember {
                name,
                data_off: m_off,
                data_size: m_size,
            });
        }
        pos = next_pos;
    }
    Ok(out)
}

fn member_name_and_data(
    id: &[u8],
    size: u64,
    data_off: u64,
    mut f: &File,
    long_names: &[u8],
) -> Result<(Vec<u8>, u64, u64)> {
    if let Some(rest) = id.strip_prefix(b"#1/") {
        let nlen = parse_dec(rest).ok_or_else(|| err("bad BSD ar extended name size"))?;
        if nlen > size || nlen > MAX_AR_NAME {
            return Err(err("BSD ar extended name size out of range"));
        }
        let n = usize::try_from(nlen).map_err(|_| err("BSD ar extended name size out of range"))?;
        let mut name = vec![0u8; n];
        f.seek(SeekFrom::Start(data_off)).map_err(io_err("deb"))?;
        f.read_exact(&mut name)
            .map_err(|e| err(format!("ar name: {e}")))?;
        return Ok((name, data_off + nlen, size - nlen));
    }
    if let Some(off_str) = id.strip_prefix(b"/")
        && !off_str.is_empty()
        && off_str.iter().all(u8::is_ascii_digit)
    {
        let off = parse_dec(off_str).ok_or_else(|| err("bad GNU ar long-name ref"))?;
        return Ok((long_name_at(long_names, off)?, data_off, size));
    }
    Ok((plain_name(id), data_off, size))
}

fn tar_codec(name: &[u8], prefix: &str) -> Option<Codec> {
    let s = std::str::from_utf8(name).ok()?;
    if s == prefix {
        return Some(Codec::None);
    }
    let rest = s.strip_prefix(prefix)?.strip_prefix('.')?;
    match rest {
        "gz" => Some(Codec::Gz),
        "bz2" => Some(Codec::Bz2),
        "xz" => Some(Codec::Xz),
        "zst" => Some(Codec::Zst),
        "lz4" => Some(Codec::Lz4),
        _ => None,
    }
}

struct DebLayout {
    members: Vec<ArMember>,
    data: (usize, Codec),
    control: Option<(usize, Codec)>,
}

fn find_member(members: &[ArMember], prefix: &str) -> Option<(usize, Codec)> {
    members
        .iter()
        .enumerate()
        .find_map(|(i, m)| tar_codec(&m.name, prefix).map(|c| (i, c)))
}

fn layout(file: &File) -> Result<DebLayout> {
    let members = ar_members(file)?;
    let (di, dc) = find_member(&members, "data.tar")
        .ok_or_else(|| err("deb archive has no data.tar member"))?;
    let control = find_member(&members, "control.tar");
    Ok(DebLayout {
        members,
        data: (di, dc),
        control,
    })
}

fn member_stream<'a>(
    path: &Path,
    m: &ArMember,
    codec: Codec,
    progress: &'a AtomicU64,
) -> Result<Box<dyn Read + 'a>> {
    let mut f = File::open(path).map_err(io_err(path))?;
    f.seek(SeekFrom::Start(m.data_off)).map_err(io_err(path))?;
    Ok(decode(
        codec,
        BufReader::new(Counting(f.take(m.data_size), progress)),
    ))
}

fn list_tar_stream(
    stream: Box<dyn Read + '_>,
    src: ItemSource,
    prefix: &str,
    index_base: usize,
    cancel: &AtomicBool,
) -> Result<Vec<Item>> {
    let mut items = Vec::new();
    let mut name_bytes = 0usize;
    let mut tar = tar::Archive::new(stream);
    for (index, e) in tar.entries().map_err(err)?.enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        if index >= MAX_TAR_RECORDS {
            return Err(err("deb tar stream exceeds entry budget"));
        }
        let e = e.map_err(err)?;
        let it = tar_item(
            e.header(),
            e.header().entry_type(),
            &e.path_bytes(),
            index_base + index,
            src,
            prefix,
        );
        if let Some(it) = it {
            name_bytes += it.path.len();
            check_list_budget(items.len(), name_bytes)?;
            items.push(it);
        }
    }
    Ok(items)
}

pub(super) fn list(a: &Archive, progress: &AtomicU64, cancel: &AtomicBool) -> Result<Vec<Item>> {
    let f = File::open(&a.file).map_err(io_err(&a.file))?;
    let lay = layout(&f)?;
    let sink = AtomicU64::new(0);
    let (di, dc) = lay.data;
    let mut items = list_tar_stream(
        member_stream(&a.file, &lay.members[di], dc, &sink)?,
        ItemSource::Main,
        "",
        0,
        cancel,
    )?;
    if let Some((ci, cc)) = lay.control {
        items.extend(list_tar_stream(
            member_stream(&a.file, &lay.members[ci], cc, &sink)?,
            ItemSource::Control,
            "DEBIAN/",
            CONTROL_INDEX_BASE,
            cancel,
        )?);
    }
    progress.fetch_add(
        f.metadata().map(|m| m.len()).unwrap_or(0),
        Ordering::Relaxed,
    );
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
    let f = File::open(&a.file).map_err(io_err(&a.file))?;
    let lay = layout(&f)?;
    let sink = AtomicU64::new(0);
    let mut main_files = HashMap::new();
    let mut ctrl_files = HashMap::new();
    for (&k, v) in files {
        let target = &v.0;
        let it = v.1;
        if it.src == ItemSource::Main {
            main_files.insert(k, (target.clone(), it));
        } else {
            ctrl_files.insert(k - CONTROL_INDEX_BASE, (target.clone(), it));
        }
    }
    if !main_files.is_empty() {
        let (di, dc) = lay.data;
        let s = member_stream(&a.file, &lay.members[di], dc, &sink)?;
        extract_tar_into(s, &main_files, limit, progress, cancel)?;
    }
    if !ctrl_files.is_empty() {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        let (ci, cc) = lay
            .control
            .ok_or_else(|| err("deb has no control.tar member"))?;
        let s = member_stream(&a.file, &lay.members[ci], cc, &sink)?;
        extract_tar_into(s, &ctrl_files, limit, progress, cancel)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Archive, AtomicBool, AtomicU64, File, Path, ar_members};
    use std::fs;
    use std::io::Write;

    fn push_ar_raw(out: &mut Vec<u8>, id: &str, data: &[u8]) {
        let mut hdr = [b' '; 60];
        let idb = id.as_bytes();
        let n = idb.len().min(16);
        hdr[..n].copy_from_slice(&idb[..n]);
        for r in [16..28, 28..34, 34..40, 40..48] {
            hdr[r].fill(b'0');
        }
        let ss = format!("{:<10}", data.len());
        hdr[48..58].copy_from_slice(ss.as_bytes());
        hdr[58] = b'`';
        hdr[59] = b'\n';
        out.extend_from_slice(&hdr);
        out.extend_from_slice(data);
        if data.len() % 2 == 1 {
            out.push(b'\n');
        }
    }

    fn tar_of(entries: &[(&str, tar::EntryType, &[u8])]) -> Vec<u8> {
        let mut b = tar::Builder::new(Vec::new());
        for (name, kind, data) in entries {
            let mut h = tar::Header::new_gnu();
            h.set_entry_type(*kind);
            h.set_mode(0o644);
            h.set_mtime(1_700_000_000);
            if *kind == tar::EntryType::Symlink {
                h.set_size(0);
                h.set_link_name("hello").unwrap();
                h.set_cksum();
                h.set_path(name).unwrap_or_else(|_| {
                    h.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
                    h.set_cksum();
                });
                b.append(&h, &[][..]).unwrap();
                continue;
            }
            h.set_size(data.len() as u64);
            if name.starts_with("../") {
                h.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
            } else {
                h.set_path(name).unwrap();
            }
            h.set_cksum();
            b.append(&h, *data).unwrap();
        }
        b.into_inner().unwrap()
    }

    fn gz(data: &[u8]) -> Vec<u8> {
        let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        e.write_all(data).unwrap();
        e.finish().unwrap()
    }

    fn xz(data: &[u8]) -> Vec<u8> {
        let mut w =
            lzma_rust2::XzWriter::new(Vec::new(), lzma_rust2::XzOptions::with_preset(1)).unwrap();
        w.write_all(data).unwrap();
        w.finish().unwrap()
    }

    #[test]
    fn gnu_and_bsd_ar_names_resolve() {
        let tmp = tempfile::tempdir().unwrap();
        let mut ar = b"!<arch>\n".to_vec();
        let names_tab = b"data.tar.xz/\n";
        push_ar_raw(&mut ar, "/", b"12345"); // odd-size symbol table + pad
        push_ar_raw(&mut ar, "//", names_tab);
        push_ar_raw(&mut ar, "/0", b"DT");
        let bsd_id = format!("#1/{}", "control.tar.gz".len());
        let mut bsd_payload = b"control.tar.gz".to_vec();
        bsd_payload.extend_from_slice(b"CT");
        push_ar_raw(&mut ar, &bsd_id, &bsd_payload);
        push_ar_raw(&mut ar, "plain/", b"PLAIN");
        let p = tmp.path().join("names.deb");
        fs::write(&p, &ar).unwrap();
        let members = ar_members(&File::open(&p).unwrap()).unwrap();
        assert_eq!(members.len(), 3);
        assert_eq!(members[0].name, b"data.tar.xz");
        assert_eq!(members[0].data_size, 2);
        assert_eq!(
            &fs::read(&p).unwrap()[members[0].data_off as usize..][..2],
            b"DT"
        );
        assert_eq!(members[1].name, b"control.tar.gz");
        assert_eq!(members[1].data_size, 2);
        assert_eq!(members[2].name, b"plain");
        assert_eq!(members[2].data_size, 5);
    }

    fn build_deb(p: &Path, bsd_names: bool, data_codec: &str) -> (usize, usize) {
        let data_raw = tar_of(&[
            (
                "./usr/bin/hello",
                tar::EntryType::Regular,
                b"#!/bin/sh\necho hi\n",
            ),
            (
                "usr/share/doc/readme",
                tar::EntryType::Regular,
                b"readme text",
            ),
            ("../evil", tar::EntryType::Regular, b"evil"),
        ]);
        let data_comp = match data_codec {
            "zst" => ruzstd::encoding::compress_to_vec(
                &data_raw[..],
                ruzstd::encoding::CompressionLevel::Fastest,
            ),
            "lz4" => {
                let mut e = lz4_flex::frame::FrameEncoder::new(Vec::new());
                e.write_all(&data_raw).unwrap();
                e.finish().unwrap()
            }
            _ => xz(&data_raw),
        };
        let ctrl_raw = tar_of(&[
            (
                "./control",
                tar::EntryType::Regular,
                b"Package: demo\nVersion: 1.0\n",
            ),
            (
                "./md5sums",
                tar::EntryType::Regular,
                b"abc  usr/bin/hello\n",
            ),
        ]);
        let ctrl_comp = gz(&ctrl_raw);
        let dname = format!("data.tar.{data_codec}");
        let cname = "control.tar.gz";
        let mut out = b"!<arch>\n".to_vec();
        if bsd_names {
            let mut d = dname.as_bytes().to_vec();
            d.extend_from_slice(&data_comp);
            push_ar_raw(&mut out, &format!("#1/{}", dname.len()), &d);
            let mut c = cname.as_bytes().to_vec();
            c.extend_from_slice(&ctrl_comp);
            push_ar_raw(&mut out, &format!("#1/{}", cname.len()), &c);
        } else {
            push_ar_raw(&mut out, "debian-binary", b"2.0\n");
            push_ar_raw(&mut out, &dname, &data_comp);
            push_ar_raw(&mut out, cname, &ctrl_comp);
        }
        fs::write(p, &out).unwrap();
        // locate data member span for corruption test
        let f = File::open(p).unwrap();
        let ms = ar_members(&f).unwrap();
        let dm = ms.iter().find(|m| m.name.starts_with(b"data.tar")).unwrap();
        (dm.data_off as usize, dm.data_size as usize)
    }

    #[test]
    fn deb_list_unpack_and_control_routing() {
        for bsd in [false, true] {
            for dc in ["xz", "zst", "lz4"] {
                let tmp = tempfile::tempdir().unwrap();
                let p = tmp.path().join("pkg.deb");
                build_deb(&p, bsd, dc);
                let a = Archive::open(&p, &AtomicU64::new(0), &AtomicBool::new(false)).unwrap();
                let root: Vec<String> = a
                    .list("")
                    .iter()
                    .map(|e| e.name.to_string_lossy().into_owned())
                    .collect();
                assert!(root.contains(&"usr".into()), "{root:?}");
                assert!(root.contains(&"DEBIAN".into()), "{root:?}");
                let debian: Vec<String> = a
                    .list("DEBIAN")
                    .iter()
                    .map(|e| e.name.to_string_lossy().into_owned())
                    .collect();
                assert!(debian.contains(&"control".into()) && debian.contains(&"md5sums".into()));
                // Distinct indexes across both tars (both start at raw ordinal 0).
                let mut idxs: Vec<usize> = a.items.iter().map(|i| i.index).collect();
                idxs.sort_unstable();
                idxs.dedup();
                assert_eq!(idxs.len(), a.items.len(), "item indexes collide");
                assert!(a.items.iter().any(|i| i.index == 0));
                assert!(a.items.iter().any(|i| i.index == super::CONTROL_INDEX_BASE));

                // control view works and routes only to control stream even if data stream corrupted in place
                let (doff, dsize) = build_deb(&tmp.path().join("other.deb"), bsd, dc);
                let _ = (doff, dsize);
                let ms = ar_members(&File::open(&p).unwrap()).unwrap();
                let dm = ms.iter().find(|m| m.name.starts_with(b"data.tar")).unwrap();
                let mut f = fs::OpenOptions::new().write(true).open(&p).unwrap();
                use std::io::Seek;
                f.seek(std::io::SeekFrom::Start(dm.data_off)).unwrap();
                f.write_all(&vec![0u8; dm.data_size as usize]).unwrap();
                drop(f);

                let (_t, cf) = a
                    .extract_temp(
                        "DEBIAN/control",
                        u64::MAX,
                        &AtomicU64::new(0),
                        &AtomicBool::new(false),
                    )
                    .unwrap();
                assert_eq!(fs::read(cf).unwrap(), b"Package: demo\nVersion: 1.0\n");
                // data entry now fails because its tar stream is zeroed
                assert!(
                    a.extract_temp(
                        "usr/bin/hello",
                        u64::MAX,
                        &AtomicU64::new(0),
                        &AtomicBool::new(false)
                    )
                    .is_err()
                );
            }
        }

        // clean archive unpack and collision precheck
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("clean.deb");
        build_deb(&p, false, "zst");
        let a = Archive::open(&p, &AtomicU64::new(0), &AtomicBool::new(false)).unwrap();
        let out = tmp.path().join("unpacked");
        a.unpack(&out, &AtomicU64::new(0), &AtomicBool::new(false))
            .unwrap();
        assert_eq!(
            fs::read(out.join("usr/bin/hello")).unwrap(),
            b"#!/bin/sh\necho hi\n"
        );
        assert_eq!(
            fs::read(out.join("DEBIAN/control")).unwrap(),
            b"Package: demo\nVersion: 1.0\n"
        );
        assert!(!tmp.path().join("evil").exists());

        let dest2 = tmp.path().join("conflict");
        fs::create_dir_all(dest2.join("DEBIAN")).unwrap();
        assert!(
            a.unpack(&dest2, &AtomicU64::new(0), &AtomicBool::new(false))
                .is_err()
        );
        assert!(
            !dest2.join("usr").exists(),
            "unpack wrote before precheck refused"
        );
    }

    #[test]
    fn bsd_name_ceiling_and_ar_member_budget_bound_allocations() {
        use super::MAX_AR_MEMBERS;
        let tmp = tempfile::tempdir().unwrap();

        // Sparse member claiming a 1 GiB BSD extended name (`nlen <= size` passes, name too long).
        let p = tmp.path().join("sparse-name.deb");
        let nlen: u64 = 1 << 30;
        let size = nlen + 16;
        let mut hdr = [b' '; 60];
        let id = format!("#1/{nlen}");
        hdr[..id.len()].copy_from_slice(id.as_bytes());
        for r in [16..28, 28..34, 34..40, 40..48] {
            hdr[r].fill(b'0');
        }
        let ss = format!("{size:<10}");
        hdr[48..58].copy_from_slice(ss.as_bytes());
        hdr[58] = b'`';
        hdr[59] = b'\n';
        {
            let mut out = b"!<arch>\n".to_vec();
            out.extend_from_slice(&hdr);
            fs::write(&p, &out).unwrap();
            let f = fs::OpenOptions::new().write(true).open(&p).unwrap();
            f.set_len(8 + 60 + size).unwrap();
        }
        assert!(ar_members(&File::open(&p).unwrap()).is_err());

        // Many empty members hit the ar member-count budget.
        let mut ar = b"!<arch>\n".to_vec();
        for i in 0..=MAX_AR_MEMBERS {
            push_ar_raw(&mut ar, &format!("m{i}"), b"");
        }
        fs::write(&p, &ar).unwrap();
        assert!(ar_members(&File::open(&p).unwrap()).is_err());
    }
}
