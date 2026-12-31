//! Concatenated LZ4 frame reader around `lz4_flex::frame::FrameDecoder`.
//!
//! `lz4_flex` resets its frame state at an EndMark and returns `Ok(0)` for that read, then
//! starts the next frame on the following `read`. Plain `Read` consumers stop at the first
//! `Ok(0)` (treat it as EOF), so this wrapper bridges the inter-frame gap and only reports
//! `Ok(0)` when the underlying buffer is really exhausted.

use std::io::{self, BufRead, Read};

use lz4_flex::frame::FrameDecoder;

pub(super) struct Lz4Multi<R: BufRead> {
    dec: FrameDecoder<R>,
}

impl<R: BufRead> Lz4Multi<R> {
    pub(super) fn new(r: R) -> Self {
        Self {
            dec: FrameDecoder::new(r),
        }
    }
}

impl<R: BufRead> Read for Lz4Multi<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        loop {
            let n = self.dec.read(buf)?;
            if n > 0 {
                return Ok(n);
            }
            if self.dec.get_mut().fill_buf()?.is_empty() {
                return Ok(0);
            }
        }
    }
}
