//! Multi-frame `.zst` stream reader on top of `ruzstd::decoding::FrameDecoder`
//! (`StreamingDecoder` in ruzstd stops after a single frame and skips nothing).

use std::io::{self, BufRead, BufReader, Read};

use ruzstd::decoding::errors::{FrameDecoderError, ReadFrameHeaderError};
use ruzstd::decoding::{BlockDecodingStrategy, FrameDecoder};

pub(super) struct MultiZstd<R: Read> {
    r: BufReader<R>,
    dec: FrameDecoder,
    started: bool,
    eof: bool,
}

impl<R: Read> MultiZstd<R> {
    pub(super) fn new(r: BufReader<R>) -> Self {
        Self {
            r,
            dec: FrameDecoder::new(),
            started: false,
            eof: false,
        }
    }

    fn skip_bytes(&mut self, mut n: u64) -> io::Result<()> {
        let mut buf = [0u8; 8192];
        while n > 0 {
            let want = n.min(buf.len() as u64) as usize;
            let got = self.r.read(&mut buf[..want])?;
            if got == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "truncated zstd skippable frame",
                ));
            }
            n -= got as u64;
        }
        Ok(())
    }

    fn start_frame(&mut self) -> io::Result<()> {
        loop {
            match self.dec.reset(&mut self.r) {
                Ok(()) => {
                    self.started = true;
                    return Ok(());
                }
                Err(FrameDecoderError::ReadFrameHeaderError(ReadFrameHeaderError::SkipFrame {
                    length,
                    ..
                })) => {
                    self.skip_bytes(u64::from(length))?;
                    // RFC 8878 skippable frames may be last in the stream: EOF after one is clean.
                    if self.r.fill_buf()?.is_empty() {
                        self.eof = true;
                        return Ok(());
                    }
                }
                Err(e) => return Err(io::Error::other(e)),
            }
        }
    }

    fn check_sum(&self) -> io::Result<()> {
        if let Some(expected) = self.dec.get_checksum_from_data()
            && self.dec.get_calculated_checksum() != Some(expected)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "zstd frame checksum mismatch",
            ));
        }
        Ok(())
    }
}

impl<R: Read> Read for MultiZstd<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            if self.eof {
                return Ok(0);
            }
            if !self.started {
                if self.r.fill_buf()?.is_empty() {
                    self.eof = true;
                    return Ok(0);
                }
                self.start_frame()?;
                if self.eof {
                    return Ok(0);
                }
            }
            if self.dec.is_finished() && self.dec.can_collect() == 0 {
                self.check_sum()?;
                self.started = false;
                continue;
            }
            while self.dec.can_collect() == 0 && !self.dec.is_finished() {
                self.dec
                    .decode_blocks(&mut self.r, BlockDecodingStrategy::UptoBlocks(1))
                    .map_err(io::Error::other)?;
            }
            let n = self.dec.read(buf)?;
            if n > 0 {
                return Ok(n);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{BufReader, MultiZstd};
    use ruzstd::encoding::{CompressionLevel, compress_to_vec};
    use std::io::Read;

    #[test]
    fn multi_frame_and_skippable_frames_decode_in_order() {
        let d1 = b"alpha ".repeat(1000);
        let d2 = b"beta gamma ".repeat(2000);
        let d3 = b"omega".to_vec();
        let f1 = compress_to_vec(&d1[..], CompressionLevel::Fastest);
        let f2 = compress_to_vec(&d2[..], CompressionLevel::Fastest);
        let f3 = compress_to_vec(&d3[..], CompressionLevel::Fastest);
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&f1);
        // skippable frame: magic 0x184D2A50 + LE length + payload
        bytes.extend_from_slice(&0x184D_2A50u32.to_le_bytes());
        bytes.extend_from_slice(&7u32.to_le_bytes());
        bytes.extend_from_slice(b"skipme!");
        bytes.extend_from_slice(&f2);
        // zero-length skippable frame at a different magic in range
        bytes.extend_from_slice(&0x184D_2A5Fu32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&f3);
        let mut dec = MultiZstd::new(BufReader::new(&bytes[..]));
        let mut out = Vec::new();
        dec.read_to_end(&mut out).unwrap();
        let mut want = d1;
        want.extend_from_slice(&d2);
        want.extend_from_slice(&d3);
        assert_eq!(out, want);
    }

    #[test]
    fn trailing_skippable_frames_end_cleanly_but_truncation_fails() {
        let f1 = compress_to_vec(&b"frame body"[..], CompressionLevel::Fastest);
        let mut skip_only = Vec::new();
        // zero-length skippable frame, then a non-empty one
        skip_only.extend_from_slice(&0x184D_2A50u32.to_le_bytes());
        skip_only.extend_from_slice(&0u32.to_le_bytes());
        skip_only.extend_from_slice(&0x184D_2A5Fu32.to_le_bytes());
        skip_only.extend_from_slice(&5u32.to_le_bytes());
        skip_only.extend_from_slice(b"abcde");

        let mut bytes = f1.clone();
        bytes.extend_from_slice(&skip_only);
        let mut dec = MultiZstd::new(BufReader::new(&bytes[..]));
        let mut out = Vec::new();
        dec.read_to_end(&mut out).unwrap();
        assert_eq!(out, b"frame body");

        // skippable-only stream has no compressed frame and still ends cleanly
        assert!(decodes_ok(&skip_only));

        // partial next header after skippable frames still fails
        for tail in 1..4usize {
            let mut cut = bytes.clone();
            cut.extend_from_slice(&[0x28, 0xb5, 0x2f][..tail]);
            assert!(!decodes_ok(&cut), "partial header {tail} after skippable");
        }

        // truncated skippable payload still fails
        let mut cut = f1;
        cut.extend_from_slice(&skip_only);
        cut.extend_from_slice(&0x184D_2A50u32.to_le_bytes());
        cut.extend_from_slice(&10u32.to_le_bytes());
        cut.extend_from_slice(b"abc");
        assert!(!decodes_ok(&cut));
    }

    #[test]
    fn rfc8878_handcrafted_raw_block_decodes() {
        // magic, FHD=0x20 (single segment, 1-byte FCS), FCS=5, block header (5<<3)|1 (last raw)
        let mut b = vec![0x28, 0xb5, 0x2f, 0xfd, 0x20, 5, 0x29, 0x00, 0x00];
        b.extend_from_slice(b"hello");
        let mut dec = MultiZstd::new(BufReader::new(&b[..]));
        let mut out = Vec::new();
        dec.read_to_end(&mut out).unwrap();
        assert_eq!(out, b"hello");
    }

    fn decodes_ok(b: &[u8]) -> bool {
        let mut out = Vec::new();
        MultiZstd::new(BufReader::new(b))
            .read_to_end(&mut out)
            .is_ok()
    }

    #[test]
    fn truncated_next_frame_and_bad_magic_fail() {
        let f1 = compress_to_vec(&b"first frame"[..], CompressionLevel::Fastest);
        let f2 = compress_to_vec(
            &b"second frame, longer body ".repeat(50)[..],
            CompressionLevel::Fastest,
        );
        let mut partial_header = f1.clone();
        partial_header.extend_from_slice(&f2[..6]);
        assert!(!decodes_ok(&partial_header));

        let mut cut_body = f1.clone();
        cut_body.extend_from_slice(&f2[..f2.len() - 10]);
        assert!(!decodes_ok(&cut_body));

        let mut bad_magic = f1;
        bad_magic.extend_from_slice(b"XXXXmore");
        assert!(!decodes_ok(&bad_magic));
    }

    #[test]
    fn oversized_window_header_rejected() {
        // FHD = 0x00 (not single segment, 2-byte FCS), Window Descriptor = 144 -> 2^28 window
        let mut b = vec![0x28, 0xb5, 0x2f, 0xfd, 0x00, 144, 0, 0];
        b.extend_from_slice(&[0x01, 0x00, 0x00]);
        assert!(!decodes_ok(&b));
    }
}
