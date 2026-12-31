//! Concatenated LZ4 frame reader around `lz4_flex::frame::FrameDecoder`.
//!
//! `lz4_flex` resets its frame state at an EndMark and returns `Ok(0)` for that read, then
//! starts the next frame on the following `read`. Plain `Read` consumers stop at the first
//! `Ok(0)` (treat it as EOF), so this wrapper bridges the inter-frame gap and only reports
//! `Ok(0)` when a frame really ended. `lz4_flex` 0.14 also returns `Ok(0)` for an incomplete
//! frame header (magic only) or a partial block-size header, so `Ok(0)` is checked against
//! the exact bytes a clean EndMark or legacy EOF consumes.

use std::io::{self, BufRead, Read};

use lz4_flex::frame::FrameDecoder;

const LEGACY_MAGIC: u32 = 0x184C_2102;
const FLG_DICT_ID: u8 = 0x01;
const FLG_CONTENT_CHECKSUM: u8 = 0x04;
const FLG_CONTENT_SIZE: u8 = 0x08;
/// Largest LZ4 header: magic (4) + FLG/BD (2) + content size (8) + dict id (4) + HC (1).
const MAX_HEADER: usize = 19;

/// Counts compressed bytes pulled out of `R` by `FrameDecoder` (which only calls `Read::read`).
/// `replay` holds a header already read from `inner` for lookahead; serving it through `Count`
/// keeps `bytes` equal to what `FrameDecoder` actually consumed.
struct Count<R> {
    inner: R,
    replay: [u8; MAX_HEADER],
    pos: usize,
    len: usize,
    bytes: u64,
}

impl<R: Read> Read for Count<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.pos < self.len {
            let n = (self.len - self.pos).min(buf.len());
            buf[..n].copy_from_slice(&self.replay[self.pos..self.pos + n]);
            self.pos += n;
            self.bytes += n as u64;
            return Ok(n);
        }
        let n = self.inner.read(buf)?;
        self.bytes += n as u64;
        Ok(n)
    }
}

pub(super) struct Lz4Multi<R: BufRead> {
    dec: FrameDecoder<Count<R>>,
    /// Inside a frame whose EndMark (or legacy EOF) has not been consumed yet.
    in_frame: bool,
    ck: bool,
    legacy: bool,
}

impl<R: BufRead> Lz4Multi<R> {
    pub(super) fn new(r: R) -> Self {
        Self {
            dec: FrameDecoder::new(Count {
                inner: r,
                replay: [0; MAX_HEADER],
                pos: 0,
                len: 0,
                bytes: 0,
            }),
            in_frame: false,
            ck: false,
            legacy: false,
        }
    }

    fn truncated() -> io::Error {
        io::Error::new(io::ErrorKind::UnexpectedEof, "truncated lz4 frame")
    }

    /// Reads `buf` in full from `R`, looping across short `BufRead` fills. `Ok(false)` only on
    /// clean EOF before the first byte when `clean_eof_ok`; EOF partway is truncation.
    fn read_hdr(&mut self, buf: &mut [u8], clean_eof_ok: bool) -> io::Result<bool> {
        let mut done = 0;
        while done < buf.len() {
            let n = self.dec.get_mut().inner.read(&mut buf[done..])?;
            if n == 0 {
                if done == 0 && clean_eof_ok {
                    return Ok(false);
                }
                return Err(Self::truncated());
            }
            done += n;
        }
        Ok(true)
    }

    /// Reads the next frame's exact header into `Count::replay` (bounded lookahead, never a
    /// single `fill_buf` slice, which can be short before end of input). `None` on clean EOF.
    fn fill_header(&mut self) -> io::Result<Option<(u64, bool, bool)>> {
        let mut hdr = [0u8; MAX_HEADER];
        if !self.read_hdr(&mut hdr[..4], true)? {
            return Ok(None);
        }
        let magic = u32::from_le_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]);
        let legacy = magic == LEGACY_MAGIC;
        let (h, ck) = if legacy {
            (4, false)
        } else {
            self.read_hdr(&mut hdr[4..7], false)?;
            let flg = hdr[4];
            let mut h = 7;
            if flg & FLG_CONTENT_SIZE != 0 {
                h += 8;
            }
            if flg & FLG_DICT_ID != 0 {
                h += 4;
            }
            self.read_hdr(&mut hdr[7..h], false)?;
            (h, flg & FLG_CONTENT_CHECKSUM != 0)
        };
        let c = self.dec.get_mut();
        c.replay[..h].copy_from_slice(&hdr[..h]);
        c.pos = 0;
        c.len = h;
        Ok(Some((h as u64, ck, legacy)))
    }

    /// Whether an `Ok(0)` from `FrameDecoder::read` consumed exactly a clean frame ending.
    /// `hdr` is the current frame's header byte length when `Ok(0)` may include that header.
    fn clean_zero(&self, used: u64, hdr: u64) -> bool {
        let end_mark = 4 + if self.ck { 4 } else { 0 };
        if self.legacy {
            // Legacy frames have no EndMark: EOF right at a block boundary (`used` adds 0
            // partial block-size bytes after header/blocks) ends the frame.
            return used == hdr;
        }
        used == hdr + end_mark
    }
}

impl<R: BufRead> Read for Lz4Multi<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            let hdr = if self.in_frame {
                0
            } else {
                let Some((h, ck, legacy)) = self.fill_header()? else {
                    return Ok(0);
                };
                self.ck = ck;
                self.legacy = legacy;
                h
            };
            let before = self.dec.get_ref().bytes;
            let n = self.dec.read(buf)?;
            if n > 0 {
                self.in_frame = true;
                return Ok(n);
            }
            let used = self.dec.get_ref().bytes - before;
            if !self.clean_zero(used, hdr) {
                return Err(Self::truncated());
            }
            self.in_frame = false;
            if self.legacy {
                return Ok(0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Lz4Multi;
    use std::io::{Cursor, Read, Write};

    fn frame_opts(data: &[u8], checksum: bool, legacy: bool) -> Vec<u8> {
        let mut opts = lz4_flex::frame::FrameInfo::default();
        opts.content_checksum = checksum;
        opts.legacy_frame = legacy;
        let mut e = lz4_flex::frame::FrameEncoder::with_frame_info(opts, Vec::new());
        e.write_all(data).unwrap();
        e.finish().unwrap()
    }

    fn frame(data: &[u8], checksum: bool) -> Vec<u8> {
        frame_opts(data, checksum, false)
    }

    fn decode_all(bytes: &[u8]) -> std::io::Result<Vec<u8>> {
        let mut r = Lz4Multi::new(Cursor::new(bytes));
        let mut out = Vec::new();
        r.read_to_end(&mut out)?;
        Ok(out)
    }

    #[test]
    fn single_and_concatenated_frames_decode_and_empty_stream_is_clean_eof() {
        assert_eq!(decode_all(&[]).unwrap(), b"");
        for ck in [false, true] {
            let a = frame(b"first frame body", ck);
            let b = frame(b" and second", ck);
            let mut both = a.clone();
            both.extend_from_slice(&b);
            assert_eq!(decode_all(&a).unwrap(), b"first frame body");
            assert_eq!(decode_all(&both).unwrap(), b"first frame body and second");
            // Empty frame between two non-empty frames (EndMark consumed without emitting bytes).
            let empty = frame(b"", ck);
            let mut with_empty = a.clone();
            with_empty.extend_from_slice(&empty);
            with_empty.extend_from_slice(&b);
            assert_eq!(
                decode_all(&with_empty).unwrap(),
                b"first frame body and second"
            );
        }
    }

    #[test]
    fn truncated_next_magic_partial_block_header_and_missing_endmark_fail() {
        let good = frame(b"payload", true);
        // Complete frame followed by only the next frame's 4-byte magic (`04 22 4d 18`).
        let mut magic_only = good.clone();
        magic_only.extend_from_slice(&[0x04, 0x22, 0x4d, 0x18]);
        assert!(decode_all(&magic_only).is_err());

        // Magic plus part of FLG/BD/HC.
        for tail in 1..=3 {
            let mut cut = good.clone();
            cut.extend_from_slice(&[0x04, 0x22, 0x4d, 0x18, 0x64, 0x40, 0x9f][..4 + tail]);
            assert!(decode_all(&cut).is_err(), "partial header tail {tail}");
        }

        // Every proper prefix of a modern frame (partial header, partial block header,
        // missing EndMark, missing checksum) must fail rather than end cleanly.
        for ck in [false, true] {
            let full = frame(b"payload body with enough bytes", ck);
            for len in 1..full.len() {
                assert!(
                    decode_all(&full[..len]).is_err(),
                    "prefix {len}/{} (ck={ck}) must fail",
                    full.len()
                );
            }
            assert_eq!(
                decode_all(&full).unwrap(),
                b"payload body with enough bytes"
            );
        }
    }

    #[test]
    fn tiny_bufread_capacity_reassembles_headers_across_refills() {
        use std::io::BufReader;

        // content_size widens header to 15 bytes; dict_id not set (lz4_flex refuses dicts).
        let sized = |data: &[u8], checksum: bool| {
            let mut o = lz4_flex::frame::FrameInfo::default();
            o.content_checksum = checksum;
            o.content_size = Some(data.len() as u64);
            let mut e = lz4_flex::frame::FrameEncoder::with_frame_info(o, Vec::new());
            e.write_all(data).unwrap();
            e.finish().unwrap()
        };

        for ck in [false, true] {
            let mut bytes = frame(b"first body", ck);
            bytes.extend_from_slice(&frame(b"", ck)); // empty frame between non-empty ones
            bytes.extend_from_slice(&frame(b" and second body", !ck));
            bytes.extend_from_slice(&sized(b"size!", ck));
            for cap in 1..=8 {
                let r = BufReader::with_capacity(cap, Cursor::new(&bytes));
                let mut out = Vec::new();
                Lz4Multi::new(r).read_to_end(&mut out).unwrap_or_else(|e| {
                    panic!("capacity {cap} ck={ck} failed: {e}");
                });
                assert_eq!(out, b"first body and second bodysize!", "cap {cap} ck={ck}");
            }
        }
    }

    #[test]
    fn legacy_frame_ends_cleanly_at_block_boundary_eof() {
        let data = b"legacy block body";
        let legacy = frame_opts(data, false, true);
        assert_eq!(decode_all(&legacy).unwrap(), data);
        // Partial next block-size field (2 bytes) is truncation, not clean legacy EOF.
        let mut cut = legacy;
        cut.extend_from_slice(&[1, 0]);
        assert!(decode_all(&cut).is_err());
    }
}
