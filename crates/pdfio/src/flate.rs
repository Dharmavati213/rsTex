//! Deflate and inflate via `zlib-rs` with the zlib wrapper for PDF `/FlateDecode`.
use zlib_rs::{Deflate, DeflateFlush, Inflate, InflateFlush, Status};

pub const LEVEL_CONTENT: i32 = 1;
pub const LEVEL_FONTFILE: i32 = 1;
pub const LEVEL_SYNCTEX: i32 = 1;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stream { Content, FontFile }

pub fn level_for(pdf_compress_level: i32, stream: Stream) -> Option<i32> {
    (pdf_compress_level > 0).then_some(match stream {
        Stream::Content => LEVEL_CONTENT,
        Stream::FontFile => LEVEL_FONTFILE,
    })
}

const WINDOW_BITS: u8 = 15;
const OUT_STEP: usize = 32768;

#[inline]
pub(crate) fn initial_out_step(input_len: usize) -> usize {
    if input_len >= OUT_STEP { OUT_STEP } else { zlib_rs::compress_bound(input_len).clamp(512, OUT_STEP) }
}

pub fn deflate(input: &[u8], level: i32, out: &mut Vec<u8>) {
    let start = out.len();
    out.resize(start + zlib_rs::compress_bound(input.len()), 0);
    let (compressed, rc) = zlib_rs::compress_slice(&mut out[start..], input, zlib_rs::DeflateConfig::new(level));
    assert!(rc == zlib_rs::ReturnCode::Ok, "zlib-rs: compress failed");
    let n = compressed.len();
    out.truncate(start + n);
}

pub fn stored(input: &[u8], out: &mut Vec<u8>) {
    out.reserve(input.len() + input.len() / 65535 * 5 + 11);
    out.extend_from_slice(&[0x78, 0x01]);
    let mut chunks = input.chunks(65535).peekable();
    if chunks.peek().is_none() { out.extend_from_slice(&[1, 0, 0, 0xff, 0xff]); }
    while let Some(c) = chunks.next() {
        out.push(u8::from(chunks.peek().is_none()));
        out.extend_from_slice(&(c.len() as u16).to_le_bytes());
        out.extend_from_slice(&(!(c.len() as u16)).to_le_bytes());
        out.extend_from_slice(c);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for c in input.chunks(5552) {
        for &x in c { a += u32::from(x); b += a; }
        a %= 65521;
        b %= 65521;
    }
    out.extend_from_slice(&((b << 16) | a).to_be_bytes());
}

pub fn deflate_small(input: &[u8], level: i32, out: &mut Vec<u8>) {
    let start = out.len();
    out.resize(start + zlib_rs::compress_bound(input.len()) + 64, 0);
    let window_bits = (usize::BITS - input.len().leading_zeros()).clamp(9, WINDOW_BITS as u32) as i32;
    let config = zlib_rs::DeflateConfig { window_bits, mem_level: 5, ..zlib_rs::DeflateConfig::new(level) };
    let (compressed, rc) = zlib_rs::compress_slice(&mut out[start..], input, config);
    assert!(rc == zlib_rs::ReturnCode::Ok, "zlib-rs: compress failed");
    let n = compressed.len();
    out.truncate(start + n);
}

pub struct Deflater {
    inner: Deflate,
    level: i32,
    used: bool,
    ended: bool,
}

impl Deflater {
    pub fn new(level: i32) -> Deflater {
        Deflater { inner: Deflate::new(level, true, WINDOW_BITS), level, used: false, ended: false }
    }

    pub fn level(&self) -> i32 { self.level }

    pub fn reset(&mut self, level: i32) {
        if self.used { self.inner.reset(); self.used = false; }
        if level != self.level {
            assert!(matches!(self.inner.set_level(level), Ok(Status::Ok)), "zlib-rs: a level on a clear state");
            self.level = level;
        }
        self.ended = false;
    }

    pub fn write(&mut self, input: &[u8], out: &mut Vec<u8>) { self.run(input, out, DeflateFlush::NoFlush); }

    pub fn whole(slot: &mut Option<Deflater>, input: &[u8], level: i32, out: &mut Vec<u8>) {
        let d = slot.get_or_insert_with(|| Deflater::new(level));
        if d.level() != level { d.reset(level); }
        d.finish(input, out);
    }

    pub fn finish(&mut self, input: &[u8], out: &mut Vec<u8>) {
        self.run(input, out, DeflateFlush::Finish);
        self.ended = true;
    }

    fn run(&mut self, input: &[u8], out: &mut Vec<u8>, flush: DeflateFlush) {
        if self.ended { self.inner.reset(); self.ended = false; }
        self.used = true;
        let (mut consumed, mut step) = (0, initial_out_step(input.len()));
        loop {
            let at = out.len();
            out.resize(at + step, 0);
            let (in0, out0) = (self.inner.total_in(), self.inner.total_out());
            let status = self.inner.compress(&input[consumed..], &mut out[at..], flush);
            let produced = (self.inner.total_out() - out0) as usize;
            consumed += (self.inner.total_in() - in0) as usize;
            out.truncate(at + produced);
            let status = status.unwrap_or_else(|e| panic!("zlib-rs: deflate failed: {}", e.as_str()));
            match flush {
                DeflateFlush::Finish if status == Status::StreamEnd => return,
                DeflateFlush::Finish => {}
                _ if consumed == input.len() && produced < step => return,
                _ => {}
            }
            step = OUT_STEP;
        }
    }
}

const GZIP_START: [u8; 8] = [0x1f, 0x8b, 8, 0, 0, 0, 0, 0];
const GZIP_OS: u8 = 3;

pub fn gzip_member(slot: &mut Option<Deflater>, input: &[u8], level: i32, out: &mut Vec<u8>) {
    let start = out.len();
    out.extend_from_slice(&GZIP_START);
    Deflater::whole(slot, input, level, out);
    out[start + 8] = if level < 2 { 4 } else { 0 };
    out[start + 9] = GZIP_OS;
    out.truncate(out.len() - 4);
    out.extend_from_slice(&zlib_rs::crc32::crc32(0, input).to_le_bytes());
    out.extend_from_slice(&(input.len() as u32).to_le_bytes());
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum InflateError { NeedDict, Data, Truncated }

impl std::fmt::Display for InflateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            InflateError::NeedDict => "the stream needs a preset dictionary",
            InflateError::Data => "invalid compressed data",
            InflateError::Truncated => "compressed data ended early",
        })
    }
}
impl std::error::Error for InflateError {}

pub fn inflate(input: &[u8], out: &mut Vec<u8>) -> Result<usize, InflateError> {
    let mut z = Inflater::new();
    let consumed = z.push(input, out)?;
    if z.finished() { Ok(consumed) } else { Err(InflateError::Truncated) }
}

pub struct Inflater {
    inner: Inflate,
    finished: bool,
}

impl Default for Inflater {
    fn default() -> Inflater { Inflater::new() }
}

impl Inflater {
    pub fn new() -> Inflater { Inflater { inner: Inflate::new(true, WINDOW_BITS), finished: false } }
    pub fn finished(&self) -> bool { self.finished }

    pub fn push(&mut self, input: &[u8], out: &mut Vec<u8>) -> Result<usize, InflateError> {
        let mut consumed = 0;
        while !self.finished {
            let at = out.len();
            out.resize(at + OUT_STEP, 0);
            let (in0, out0) = (self.inner.total_in(), self.inner.total_out());
            let status = self.inner.decompress(&input[consumed..], &mut out[at..], InflateFlush::NoFlush);
            let produced = (self.inner.total_out() - out0) as usize;
            consumed += (self.inner.total_in() - in0) as usize;
            out.truncate(at + produced);
            match status {
                Ok(Status::StreamEnd) => self.finished = true,
                Ok(_) if consumed == input.len() && produced < OUT_STEP => break,
                Ok(_) => {}
                Err(zlib_rs::InflateError::NeedDict { .. }) => return Err(InflateError::NeedDict),
                Err(_) => return Err(InflateError::Data),
            }
        }
        Ok(consumed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(n: usize) -> Vec<u8> {
        let mut x = 0x1234_5678u32;
        (0..n)
            .map(|i| {
                x = x.wrapping_mul(2654435761).wrapping_add(i as u32);
                if i % 64 < 40 { b"BT /F1 9.9626 Tf 72 720 Td (Hello) Tj ET\n"[i % 41] } else { (x >> 24) as u8 }
            })
            .collect()
    }

    #[test]
    fn deflate_stored_small_and_inflate() {
        let long: Vec<u8> = (0..70_000u32).map(|i| (i.wrapping_mul(2654435761) >> 24) as u8).collect();
        for input in [&b""[..], b"a", b"hello hello hello hello", &long[..]] {
            for mode in [None, Some(1), Some(6)] {
                let mut z = Vec::new();
                match mode { None => stored(input, &mut z), Some(l) => deflate_small(input, l, &mut z) }
                let mut back = Vec::new();
                assert_eq!(inflate(&z, &mut back), Ok(z.len()));
                assert_eq!(back, input);
            }
        }
        for n in [0, 1, 100, 32768, 70000] {
            let input = sample(n);
            for level in [0, 1, 6, 9] {
                let mut z = Vec::new();
                deflate(&input, level, &mut z);
                let mut back = vec![9];
                assert_eq!(inflate(&z, &mut back), Ok(z.len()));
                assert_eq!(&back[1..], &input[..]);
            }
        }
        let mut out = vec![1, 2];
        deflate(&vec![b'a'; 10000], 6, &mut out);
        assert_eq!(&out[..3], &[1, 2, 0x78]);
        assert!(out.len() < 200);
    }

    #[test]
    fn streaming_deflater_inflater_and_errors() {
        let input = sample(70_000);
        let mut whole = Vec::new();
        deflate(&input, 1, &mut whole);
        let mut d = Deflater::new(1);
        let mut streamed = Vec::new();
        for (i, c) in input.chunks(4096).enumerate() {
            if (i + 1) * 4096 < input.len() { d.write(c, &mut streamed); } else { d.finish(c, &mut streamed); }
        }
        let mut inf = Inflater::new();
        let mut back = Vec::new();
        for c in streamed.chunks(13) { assert_eq!(inf.push(c, &mut back), Ok(c.len())); }
        assert!(inf.finished());
        assert_eq!(back, input);

        d.reset(6);
        assert_eq!(d.level(), 6);
        let (mut c, mut exp) = (Vec::new(), Vec::new());
        d.finish(b"third", &mut c);
        deflate(b"third", 6, &mut exp);
        assert_eq!(c, exp);
        let mut z = Vec::new();
        deflate(b"some data", 6, &mut z);
        let n = z.len();
        z.extend_from_slice(b"endstream");
        back.clear();
        assert_eq!(inflate(&z, &mut back), Ok(n));
        assert_eq!(inflate(&z[..n - 1], &mut Vec::new()), Err(InflateError::Truncated));
        assert_eq!(inflate(&[], &mut Vec::new()), Err(InflateError::Truncated));
        let mut bad = z[..n].to_vec();
        bad[n - 1] ^= 1;
        assert_eq!(inflate(&bad, &mut Vec::new()), Err(InflateError::Data));
        assert_eq!(inflate(b"not a zlib stream", &mut Vec::new()), Err(InflateError::Data));
        assert_eq!(level_for(0, Stream::Content), None);
        assert_eq!(level_for(6, Stream::Content), Some(1));
        assert_eq!(level_for(6, Stream::FontFile), Some(1));
    }
}
