//! Page-verified cached files in rstex's cache directory (`RSTXCCH2`).
use crate::sys::FileBytes;
use std::cell::Cell;

const MAGIC: u64 = u64::from_le_bytes(*b"RSTXCCH2");
const HEADER: usize = 48;
const CHUNK: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Corrupt;

#[inline]
pub fn hash64(s: &[u8]) -> u64 {
    const K: u64 = 0x517c_c1b7_2722_0a95;
    const K1: u64 = 0x9e37_79b9_7f4a_7c15;
    const K2: u64 = 0xbf58_476d_1ce4_e5b9;
    const K3: u64 = 0x94d0_49bb_1331_11eb;
    let (mut h0, mut rest) = (s.len() as u64, s);
    if rest.len() >= 32 {
        let (mut h1, mut h2, mut h3) = (h0 ^ K1, h0 ^ K2, h0 ^ K3);
        let mut blocks = rest.chunks_exact(32);
        for b in &mut blocks {
            h0 = (h0.rotate_left(5) ^ u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])).wrapping_mul(K);
            h1 = (h1.rotate_left(5) ^ u64::from_le_bytes([b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]])).wrapping_mul(K);
            h2 = (h2.rotate_left(5) ^ u64::from_le_bytes([b[16], b[17], b[18], b[19], b[20], b[21], b[22], b[23]])).wrapping_mul(K);
            h3 = (h3.rotate_left(5) ^ u64::from_le_bytes([b[24], b[25], b[26], b[27], b[28], b[29], b[30], b[31]])).wrapping_mul(K);
        }
        rest = blocks.remainder();
        h0 = (h0.rotate_left(5) ^ h1).wrapping_mul(K);
        h0 = (h0.rotate_left(5) ^ h2).wrapping_mul(K);
        h0 = (h0.rotate_left(5) ^ h3).wrapping_mul(K);
    }
    let mut chunks = rest.chunks_exact(8);
    for c in &mut chunks {
        h0 = (h0.rotate_left(5) ^ u64::from_le_bytes([c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]])).wrapping_mul(K);
    }
    let mut w = 0u64;
    for (i, &b) in chunks.remainder().iter().enumerate() { w |= (b as u64) << (i * 8); }
    h0 = (h0.rotate_left(5) ^ w).wrapping_mul(K);
    h0 ^ (h0 >> 29)
}

pub(crate) fn u32_at(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(i..i.checked_add(4)?)?.try_into().ok()?))
}
pub(crate) fn u64_at(b: &[u8], i: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(i..i.checked_add(8)?)?.try_into().ok()?))
}

pub fn make_cached_file(key: u64, front: &[u8], body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER + front.len() + body.len() / 512 + CHUNK + body.len());
    out.resize(HEADER, 0);
    out.extend_from_slice(front);
    for c in body.chunks(CHUNK) { out.extend_from_slice(&(hash64(c) as u32).to_le_bytes()); }
    let start = out.len().next_multiple_of(CHUNK);
    out.resize(start, 0);
    for (i, x) in [MAGIC, 0, (start + body.len()) as u64, front.len() as u64, key, start as u64].iter().enumerate() {
        out[i * 8..i * 8 + 8].copy_from_slice(&x.to_le_bytes());
    }
    let sum = hash64(&out[16..start]);
    out[8..16].copy_from_slice(&sum.to_le_bytes());
    out.extend_from_slice(body);
    out
}

enum CachedBacking {
    File {
        file: FileBytes,
        front_len: usize,
        body: usize,
        checked: Box<[Cell<u64>]>,
    },
    Parts {
        front: Vec<u8>,
        body: std::sync::Arc<Vec<u8>>,
    },
}

pub struct CachedFile(CachedBacking);

impl CachedFile {
    pub fn open(path: &std::path::Path, key: u64) -> Option<CachedFile> {
        let file = FileBytes::open(path)?;
        let modified = file.modified;
        let c = CachedFile::new(file, key)?;
        crate::sys::cache_mark_used(path, modified);
        Some(c)
    }

    pub fn from_vec(bytes: Vec<u8>, key: u64) -> Option<CachedFile> { CachedFile::new(FileBytes::from_vec(bytes), key) }

    pub(crate) fn from_parts(front: Vec<u8>, body: std::sync::Arc<Vec<u8>>) -> CachedFile {
        CachedFile(CachedBacking::Parts { front, body })
    }

    fn new(file: FileBytes, key: u64) -> Option<CachedFile> {
        let b = file.bytes();
        if u64_at(b, 0)? != MAGIC || u64_at(b, 16)? != b.len() as u64 || u64_at(b, 32)? != key { return None; }
        let (front_len, body) = (u64_at(b, 24)? as usize, u64_at(b, 40)? as usize);
        if body > b.len() || body < HEADER || hash64(&b[16..body]) != u64_at(b, 8)? { return None; }
        let chunks = (b.len() - body).div_ceil(CHUNK);
        if HEADER.checked_add(front_len)?.checked_add(chunks * 4)? > body { return None; }
        Some(CachedFile(CachedBacking::File {
            front_len,
            body,
            checked: vec![Cell::new(0); chunks.div_ceil(64)].into_boxed_slice(),
            file,
        }))
    }

    #[inline]
    pub fn front(&self) -> &[u8] {
        match &self.0 {
            CachedBacking::File { file, front_len, .. } => &file.bytes()[HEADER..HEADER + *front_len],
            CachedBacking::Parts { front, .. } => front,
        }
    }

    #[inline]
    pub fn body_len(&self) -> usize {
        match &self.0 {
            CachedBacking::File { file, body, .. } => file.bytes().len() - *body,
            CachedBacking::Parts { body, .. } => body.len(),
        }
    }

    pub fn body(&self, at: usize, len: usize) -> Result<&[u8], Corrupt> {
        match &self.0 {
            CachedBacking::File { file, front_len, body, checked } => {
                let b = file.bytes();
                let start = body.checked_add(at).ok_or(Corrupt)?;
                let end = start.checked_add(len).filter(|&e| e <= b.len()).ok_or(Corrupt)?;
                if len > 0 {
                    for c in at / CHUNK..=(at + len - 1) / CHUNK {
                        let (word, bit) = (&checked[c / 64], 1u64 << (c % 64));
                        if word.get() & bit == 0 {
                            let from = *body + c * CHUNK;
                            if u32_at(b, HEADER + *front_len + c * 4) != Some(hash64(&b[from..(from + CHUNK).min(b.len())]) as u32) {
                                return Err(Corrupt);
                            }
                            word.set(word.get() | bit);
                        }
                    }
                }
                Ok(&b[start..end])
            }
            CachedBacking::Parts { body, .. } => {
                let end = at.checked_add(len).filter(|&e| e <= body.len()).ok_or(Corrupt)?;
                Ok(&body[at..end])
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_damage_and_hash64() {
        for n in [0, 1, 4096, 4097, 20_000] {
            let body: Vec<u8> = (0..n).map(|i| (i * 7 % 251) as u8).collect();
            let f = make_cached_file(9, b"front part", &body);
            let c = CachedFile::from_vec(f.clone(), 9).unwrap();
            assert_eq!(c.front(), b"front part");
            assert_eq!(c.body(0, n).unwrap(), &body[..]);
            assert_eq!(c.body(n, 1), Err(Corrupt));
            assert!(CachedFile::from_vec(f, 8).is_none());
        }
        let body: Vec<u8> = (0..10_000).map(|i| (i * 7 % 251) as u8).collect();
        let mut f = make_cached_file(9, b"front", &body);
        *f.last_mut().unwrap() ^= 1;
        let c = CachedFile::from_vec(f, 9).unwrap();
        assert!(c.body(0, 4096).is_ok() && c.body(8192, 1808).is_err());

        for n in [1, 8, 32, 64] {
            let base: Vec<u8> = (0..n).map(|i| (i * 13 % 251) as u8).collect();
            let mut g = base.clone();
            g[n - 1] ^= 1;
            assert_ne!(hash64(&g), hash64(&base));
        }
        let hs: Vec<u64> = [0, 8, 16, 24].iter().map(|&i| { let mut v = vec![0u8; 32]; v[i] = 1; hash64(&v) }).collect();
        for i in 0..4 { for j in i + 1..4 { assert_ne!(hs[i], hs[j]); } }
    }
}
