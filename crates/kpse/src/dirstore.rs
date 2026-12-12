//! Persistent cache of trusted on-disk directory listings (`kpse-dirs-1`).
use crate::cachefile::{CachedFile, hash64, make_cached_file, u32_at, u64_at};
use crate::search::Listing;
use crate::sys::{self, Stamp};

const LAYOUT: &[u8] = b"kpse dirs 2";
pub(crate) const FILE: &str = "kpse-dirs-1";
const FIXED: usize = 64;
const ELSEWHERE: u32 = 2;
const ODD: u32 = 1;
pub(crate) const SETTLED_NS: u64 = 3600 * 1_000_000_000;
const LIMIT: usize = 16 << 20;

fn key() -> u64 { hash64(LAYOUT) }

#[derive(Clone, Copy)]
pub(crate) struct Stored { at: usize, len: usize, pub(crate) stamp: Stamp, pub(crate) elsewhere: bool }

pub(crate) struct Store { file: CachedFile, count: usize }

impl Store {
    pub(crate) fn open(path: &std::path::Path) -> Option<Store> {
        let file = CachedFile::open(path, key())?;
        if file.front() != LAYOUT { return None; }
        let count = u64_at(file.body(0, 8).ok()?, 0)? as usize;
        file.body(8, count.checked_mul(16)?).ok()?;
        Some(Store { file, count })
    }

    fn slot(&self, i: usize) -> Option<(u64, usize)> {
        let b = self.file.body(8 + i * 16, 16).ok()?;
        Some((u64_at(b, 0)?, u64_at(b, 8)? as usize))
    }

    fn record(&self, at: usize) -> Option<(Stored, &[u8])> {
        let b = self.file.body(at, FIXED).ok()?;
        let (path_len, n, text_len, flags) = (u32_at(b, 0)? as usize, u32_at(b, 4)? as usize, u32_at(b, 8)? as usize, u32_at(b, 12)?);
        let mut stamp = [0; 5];
        for (k, s) in stamp.iter_mut().enumerate() { *s = u64_at(b, 16 + k * 8)?; }
        let folds = if flags & (ODD | ELSEWHERE) != 0 { 0 } else { n };
        let len = FIXED.checked_add(path_len)?.checked_add(n.checked_mul(5)?)?.checked_add(text_len)?.checked_add(folds.checked_mul(8)?)?;
        let path = self.file.body(at.checked_add(FIXED)?, path_len).ok()?;
        Some((Stored { at, len, stamp, elsewhere: flags & ELSEWHERE != 0 }, path))
    }

    pub(crate) fn find(&self, path: &[u8]) -> Option<Stored> {
        let (h, mut lo, mut hi) = (hash64(path), 0, self.count);
        while lo < hi {
            let mid = (lo + hi) / 2;
            if self.slot(mid)?.0 < h { lo = mid + 1 } else { hi = mid }
        }
        while lo < self.count {
            let (hash, at) = self.slot(lo)?;
            if hash != h { break; }
            let (stored, p) = self.record(at)?;
            if p == path { return Some(stored); }
            lo += 1;
        }
        None
    }

    pub(crate) fn listing(&self, s: &Stored) -> Option<Listing> {
        let b = self.file.body(s.at, s.len).ok()?;
        let (path_len, n, text_len, flags) = (u32_at(b, 0)? as usize, u32_at(b, 4)? as usize, u32_at(b, 8)? as usize, u32_at(b, 12)?);
        if flags & ELSEWHERE != 0 { return None; }
        let odd = flags & ODD != 0;
        let (mut at, mut ends, mut last) = (FIXED + path_len, Vec::with_capacity(n), 0);
        for k in 0..n {
            let e = u32_at(b, at + k * 4)?;
            if e < last || e as usize > text_len { return None; }
            last = e;
            ends.push(e);
        }
        if n > 0 && last as usize != text_len { return None; }
        at += n * 4;
        let kinds = b.get(at..at + n)?.to_vec();
        at += n;
        let text = b.get(at..at + text_len)?.to_vec();
        at += text_len;
        let mut folds = Vec::with_capacity(if odd { 0 } else { n });
        if !odd {
            for k in 0..n { folds.push(u64_at(b, at + k * 8)?); }
            if folds.windows(2).any(|w| w[0] > w[1]) { return None; }
        }
        Some(Listing { text, ends, kinds, folds, odd })
    }

    fn records(&self) -> Vec<(&[u8], &[u8])> {
        let mut out = Vec::with_capacity(self.count);
        for i in 0..self.count {
            let Some((_, at)) = self.slot(i) else { break };
            let Some((s, path)) = self.record(at) else { continue };
            if let Ok(bytes) = self.file.body(s.at, s.len) { out.push((path, bytes)); }
        }
        out
    }
}

pub(crate) fn record(path: &[u8], stamp: &Stamp, list: Option<&Listing>) -> Vec<u8> {
    let empty = Listing::default();
    let (l, mut flags) = match list { Some(l) => (l, 0), None => (&empty, ELSEWHERE) };
    if l.odd { flags |= ODD; }
    let mut out = Vec::with_capacity(FIXED + path.len() + l.ends.len() * 13 + l.text.len());
    for x in [path.len() as u32, l.ends.len() as u32, l.text.len() as u32, flags] { out.extend_from_slice(&x.to_le_bytes()); }
    for x in stamp.iter().chain([&0]) { out.extend_from_slice(&x.to_le_bytes()); }
    out.extend_from_slice(path);
    for e in &l.ends { out.extend_from_slice(&e.to_le_bytes()); }
    out.extend_from_slice(&l.kinds);
    out.extend_from_slice(&l.text);
    if !l.odd && list.is_some() { for f in &l.folds { out.extend_from_slice(&f.to_le_bytes()); } }
    out
}

pub(crate) fn publish(to: &std::path::Path, fresh: &[(Vec<u8>, Vec<u8>)], old: Option<&Store>, drop: &dyn Fn(&[u8]) -> bool) {
    let (mut all, mut size) = (Vec::new(), 0);
    for (path, bytes) in fresh {
        if size + bytes.len() > LIMIT { break; }
        size += bytes.len();
        all.push((hash64(path), bytes.as_slice()));
    }
    let kept = old.map_or(Vec::new(), |o| o.records());
    for (path, bytes) in &kept {
        if drop(path) || size + bytes.len() > LIMIT { continue; }
        size += bytes.len();
        all.push((hash64(path), *bytes));
    }
    all.sort_by_key(|r| r.0);
    let mut body = Vec::with_capacity(8 + all.len() * 16 + size);
    body.extend_from_slice(&(all.len() as u64).to_le_bytes());
    let mut at = 8 + all.len() * 16;
    for (h, bytes) in &all {
        body.extend_from_slice(&h.to_le_bytes());
        body.extend_from_slice(&(at as u64).to_le_bytes());
        at += bytes.len();
    }
    for (_, bytes) in &all { body.extend_from_slice(bytes); }
    sys::publish_path(to, &make_cached_file(key(), LAYOUT, &body));
}

pub(crate) fn place_is_trusted(path: &[u8]) -> bool { sys::fs_keeps_dir_stamps(path) }
