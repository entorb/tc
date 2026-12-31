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

/// Counts compressed bytes pulled out of `R` by `FrameDecoder` (which only calls `Read::read`).
struct Count<R> {
    inner: R,
    bytes: u64,
}

impl<R: Read> Read for Count<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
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
            dec: FrameDecoder::new(Count { inner: r, bytes: 0 }),
            in_frame: false,
            ck: false,
            legacy: false,
        }
    }

    fn truncated() -> io::Error {
        io::Error::new(io::ErrorKind::UnexpectedEof, "truncated lz4 frame")
    }

    /// `(header bytes, content checksum, legacy)` of the frame whose header starts at `peek`.
    fn header_shape(peek: &[u8]) -> io::Result<(u64, bool, bool)> {
        if peek.len() < 4 {
            return Err(Self::truncated());
        }
        let magic = u32::from_le_bytes([peek[0], peek[1], peek[2], peek[3]]);
        if magic == LEGACY_MAGIC {
            return Ok((4, false, true));
        }
        if peek.len() < 7 {
            return Err(Self::truncated());
        }
        let flg = peek[4];
        let mut h = 7;
        if flg & FLG_CONTENT_SIZE != 0 {
            h += 8;
        }
        if flg & FLG_DICT_ID != 0 {
            h += 4;
        }
        Ok((h, flg & FLG_CONTENT_CHECKSUM != 0, false))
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
                let peek = self.dec.get_mut().inner.fill_buf()?;
                if peek.is_empty() {
                    return Ok(0);
                }
                let (h, ck, legacy) = Self::header_shape(peek)?;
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
