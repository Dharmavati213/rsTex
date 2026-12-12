//! Output stream cache: reuses unchanged deflated streams, Type 1 fonts, `/ToUnicode` CMaps, and PNG ops from the previous PDF.
#![forbid(unsafe_code)]

use crate::platform;
use rstex_fontfile as ff;
use rstex_fontfile::{CarryUse, FontDims, GlyphNames, GlyphSet};
use rstex_image::out::{ObjNo, Op};
use std::ops::Range;
use std::path::{Path, PathBuf};

const MAGIC: u64 = u64::from_le_bytes(*b"RSTXOC02");
const RACY_NS: u64 = 2_000_000_000;
const KEEP_FILES: usize = 1024;
const KEEP_AGE_S: u64 = 30 * 24 * 3600;
const STALE_TMP_S: u64 = 24 * 3600;
const SEEN_FILE: &str = "seen";
const SEEN_SLOTS: u64 = 1 << 12;
const READ_GAP: u64 = 1 << 14;
const READ_MAX: u64 = 1 << 30;
const STREAM_ENTRY: usize = 40;
const DERIVED_ENTRY: usize = 40;
const IMAGE_ENTRY: usize = 40;
const SEED_FONT: u64 = 0x7431;
const SEED_CMAP: u64 = 0x7475;
const SEED_TABLE: u64 = 0x7476;
const SEED_PNG: u64 = 0x706e67;
const SEED_PARAMS: u64 = 0x706e68;
const SEED_INDEX: u64 = 7;
const SEED_NAME: u64 = 0x6f63;
const P1: u64 = 0x9E3779B185EBCA87;
const P2: u64 = 0xC2B2AE3D27D4EB4F;
const P3: u64 = 0x165667B19E3779F9;
const P4: u64 = 0x85EBCA77C2B2AE63;
const P5: u64 = 0x27D4EB2F165667C5;

#[inline(always)]
fn h128_round(acc: u64, w: u64) -> u64 { acc.wrapping_add(w.wrapping_mul(P2)).rotate_left(31).wrapping_mul(P1) }

#[inline(always)]
fn h128_word(b: &[u8]) -> u64 { u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]) }

#[inline(always)]
fn h128_avalanche(mut h: u64) -> u64 {
    h ^= h >> 33; h = h.wrapping_mul(P2); h ^= h >> 29; h = h.wrapping_mul(P3); h ^ (h >> 32)
}

/// Zero-copy streaming 128-bit hasher matching [`hash128`] (four XXH64 lanes, 32-byte stripes).
pub struct Hash128 { a: u64, b: u64, c: u64, d: u64, buf: [u8; 32], fill: usize, len: u64 }

impl Hash128 {
    #[inline(always)]
    pub fn new(seed: u64) -> Hash128 {
        Hash128 {
            a: seed.wrapping_add(P1).wrapping_add(P2), b: seed.wrapping_add(P2),
            c: seed, d: seed.wrapping_sub(P1), buf: [0; 32], fill: 0, len: 0,
        }
    }

    #[inline(always)]
    fn stripe(&mut self, s: &[u8]) {
        self.a = h128_round(self.a, h128_word(&s[0..8]));
        self.b = h128_round(self.b, h128_word(&s[8..16]));
        self.c = h128_round(self.c, h128_word(&s[16..24]));
        self.d = h128_round(self.d, h128_word(&s[24..32]));
    }

    pub fn update(&mut self, mut bytes: &[u8]) {
        if bytes.is_empty() { return; }
        self.len += bytes.len() as u64;
        if self.fill > 0 {
            let need = 32 - self.fill;
            if bytes.len() < need {
                self.buf[self.fill..self.fill + bytes.len()].copy_from_slice(bytes);
                self.fill += bytes.len();
                return;
            }
            self.buf[self.fill..32].copy_from_slice(&bytes[..need]);
            let tmp = self.buf;
            self.stripe(&tmp);
            self.fill = 0;
            bytes = &bytes[need..];
        }
        let mut stripes = bytes.chunks_exact(32);
        for s in &mut stripes { self.stripe(s); }
        let rest = stripes.remainder();
        if !rest.is_empty() {
            self.buf[..rest.len()].copy_from_slice(rest);
            self.fill = rest.len();
        }
    }

    #[inline]
    pub fn finish(mut self) -> [u8; 16] {
        if self.fill > 0 {
            self.buf[self.fill..32].fill(0);
            let tmp = self.buf;
            self.stripe(&tmp);
        }
        let len = self.len;
        let lo = self.a.rotate_left(1).wrapping_add(self.b.rotate_left(7)).wrapping_add(self.c.rotate_left(12)).wrapping_add(self.d.rotate_left(18)) ^ len.wrapping_mul(P5);
        let hi = self.a.rotate_left(46).wrapping_mul(P4) ^ self.b.rotate_left(29).wrapping_mul(P3) ^ self.c.rotate_left(17).wrapping_mul(P1) ^ self.d.rotate_left(5).wrapping_mul(P2) ^ len;
        (((h128_avalanche(hi) as u128) << 64) | h128_avalanche(lo) as u128).to_le_bytes()
    }
}

pub fn hash128(data: &[u8], seed: u64) -> u128 {
    let mut h = Hash128::new(seed);
    h.update(data);
    u128::from_le_bytes(h.finish())
}

/// CPU features selecting zlib-rs code paths so shared cache directories never mix outputs.
fn cpu_fingerprint() -> u64 {
    #[cfg(target_arch = "x86_64")]
    {
        (std::arch::is_x86_feature_detected!("avx2") as u64)
            | (std::arch::is_x86_feature_detected!("avx512f") as u64) << 1
            | (std::arch::is_x86_feature_detected!("pclmulqdq") as u64) << 2
            | (std::arch::is_x86_feature_detected!("sse4.2") as u64) << 3
            | (std::arch::is_x86_feature_detected!("avx512vl") as u64) << 4
    }
    #[cfg(not(target_arch = "x86_64"))]
    { 0 }
}

pub fn sum64(data: &[u8]) -> u64 { crate::checkpoint::xxh64(data, 0x4f43) }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Loc { pub off: u64, pub len: u64, pub sum: u64 }

#[derive(Clone, Copy, Default)]
struct New { key: u128, loc: Loc }

/// What `write_t1` leaves, serialized in the index.
pub struct FontHit {
    pub lengths: (i32, i32, i32),
    pub tag: Option<[u8; 6]>,
    pub fontname: Vec<u8>,
    pub dims: FontDims,
    pub gl: GlyphSet,
    pub builtin: Option<GlyphNames>,
    pub carry: CarryUse,
}

struct Reader<'a> { b: &'a [u8], at: usize }

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.b.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(s)
    }
    fn u64(&mut self) -> Option<u64> { Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?)) }
    fn u128(&mut self) -> Option<u128> { Some(u128::from_le_bytes(self.take(16)?.try_into().ok()?)) }
    fn i64(&mut self) -> Option<i64> { Some(self.u64()? as i64) }
    fn vec(&mut self) -> Option<&'a [u8]> { let n = self.u64()? as usize; self.take(n) }
    fn range(&mut self) -> Option<Range<usize>> {
        let n = self.u64()? as usize;
        let at = self.at;
        self.take(n)?;
        Some(at..at + n)
    }
    fn count(&mut self, size: usize) -> Option<usize> {
        let n = self.u64()? as usize;
        (n <= (self.b.len() - self.at) / size).then_some(n)
    }
    fn opt_i64(&mut self) -> Option<Option<i64>> {
        let has = self.u64()?;
        let v = self.i64()?;
        Some((has != 0).then_some(v))
    }
}

fn put_u64(o: &mut Vec<u8>, x: u64) { o.extend_from_slice(&x.to_le_bytes()); }
fn put_vec(o: &mut Vec<u8>, s: &[u8]) { put_u64(o, s.len() as u64); o.extend_from_slice(s); }
fn put_opt_i64(o: &mut Vec<u8>, x: Option<i64>) { put_u64(o, x.is_some() as u64); put_u64(o, x.unwrap_or(0) as u64); }

impl FontHit {
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut o = Vec::with_capacity(4096);
        for l in [self.lengths.0, self.lengths.1, self.lengths.2] { put_u64(&mut o, l as u32 as u64); }
        put_u64(&mut o, self.tag.is_some() as u64);
        o.extend_from_slice(&self.tag.unwrap_or([0; 6]));
        put_vec(&mut o, &self.fontname);
        for p in &self.dims { put_u64(&mut o, p.val as u32 as u64 | (p.set as u64) << 32); }
        put_u64(&mut o, self.gl.len() as u64);
        for g in self.gl.iter() { put_vec(&mut o, g); }
        match &self.builtin {
            Some(n) => {
                put_u64(&mut o, 1);
                for c in 0..256 {
                    if n.is_notdef(c) { put_u64(&mut o, u64::MAX); } else { put_vec(&mut o, n.name(c)); }
                }
            }
            None => put_u64(&mut o, 0),
        }
        put_opt_i64(&mut o, self.carry.last_arg_in);
        put_opt_i64(&mut o, self.carry.last_arg_out);
        put_opt_i64(&mut o, self.carry.fontname_offset);
        put_u64(&mut o, self.carry.stack_ptr as u64);
        put_u64(&mut o, self.carry.cc.len() as u64);
        for v in &self.carry.cc { put_u64(&mut o, *v as u64); }
        o
    }

    pub fn from_bytes(b: &[u8]) -> Option<FontHit> {
        let mut r = Reader { b, at: 0 };
        let lengths = (r.u64()? as u32 as i32, r.u64()? as u32 as i32, r.u64()? as u32 as i32);
        let has_tag = r.u64()? != 0;
        let t = r.take(6)?;
        let tag = has_tag.then(|| [t[0], t[1], t[2], t[3], t[4], t[5]]);
        let fontname = r.vec()?.to_vec();
        let mut dims = ff::new_font_dims();
        for p in &mut dims { let x = r.u64()?; p.val = x as u32 as i32; p.set = (x >> 32) != 0; }
        let mut gl = GlyphSet::new();
        for _ in 0..r.u64()? { gl.insert(r.vec()?); }
        let builtin = if r.u64()? != 0 {
            let mut n = GlyphNames::new();
            for c in 0..256 {
                let save = r.at;
                if r.u64()? != u64::MAX { r.at = save; n.set(c, r.vec()?); }
            }
            Some(n)
        } else { None };
        let (last_arg_in, last_arg_out, fontname_offset, stack_ptr) = (r.opt_i64()?, r.opt_i64()?, r.opt_i64()?, r.u64()? as usize);
        let mut cc = Vec::new();
        for _ in 0..r.count(8)? { cc.push(r.i64()?); }
        Some(FontHit {
            lengths, tag, fontname, dims, gl, builtin,
            carry: CarryUse { reusable: true, last_arg_in, last_arg_out, fontname_offset, stack_ptr, cc, last_arg_used: last_arg_in.is_some(), cc_in: Vec::new() },
        })
    }
}

struct OldDerived { key: u128, stream: u128, blob: Range<usize> }
struct OldImage { key: u128, slots: u32, needs_page_group: bool, ops: Range<usize> }

enum OldSource {
    Read { read: Vec<u8>, parts: Vec<(u64, u64, usize)> },
    Mapped(platform::FileView),
}

struct Old {
    index: Vec<u8>,
    source: OldSource,
    streams: Vec<(u128, Loc)>,
    derived: Vec<OldDerived>,
    images: Vec<OldImage>,
    size: u64,
    behind: Vec<(u128, Loc)>,
}

impl Old {
    fn stream(&self, key: u128) -> Option<Loc> { self.streams.binary_search_by(|e| e.0.cmp(&key)).ok().map(|i| self.streams[i].1) }
    fn is_behind(&self, key: u128) -> bool { self.behind.binary_search_by(|e| e.0.cmp(&key)).is_ok() }
    fn read_len(&self) -> usize { match &self.source { OldSource::Read { read, .. } => read.len(), OldSource::Mapped(_) => 0 } }

    fn bytes_at(&self, loc: Loc) -> Option<&[u8]> {
        match &self.source {
            OldSource::Read { read, parts } => {
                let (off, _, at) = parts[parts.partition_point(|p| p.0 <= loc.off).checked_sub(1)?];
                let from = at + (loc.off - off) as usize;
                read.get(from..from.checked_add(loc.len as usize)?)
            }
            OldSource::Mapped(view) => {
                let (off, len) = (usize::try_from(loc.off).ok()?, usize::try_from(loc.len).ok()?);
                view.as_slice().get(off..off.checked_add(len)?)
            }
        }
    }

    fn bytes_of(&self, loc: Loc) -> Option<&[u8]> { self.bytes_at(loc).filter(|s| sum64(s) == loc.sum) }
}

struct Taken { key: u128, loc: Loc, derived: Option<(u128, Vec<u8>)> }

#[derive(Default, Clone, Copy)]
pub struct Stats {
    pub streams: u64, pub hits: u64, pub bytes_in: u64, pub hit_in: u64, pub bytes_out: u64,
    pub fonts: u64, pub font_hits: u64, pub sum_failures: u64, pub cmaps: u64, pub cmap_hits: u64, pub behind: u64,
}

#[derive(Default)]
pub struct HVars {
    pub literal: bool,
    asked: bool,
    allowed: bool,
    active: bool,
    index_path: Option<PathBuf>,
    pdf_path: Vec<u8>,
    abs_path: Vec<u8>,
    had_index: bool,
    old: Option<Old>,
    new: Vec<New>,
    new_derived: Vec<(u128, usize, Vec<u8>)>,
    settled: usize,
    cur: Option<usize>,
    taken: Option<Taken>,
    image_streams: Vec<(u128, Loc)>,
    image_mode: Option<(u128, u32)>,
    new_images: Vec<(u128, Vec<u8>, usize, u32, bool, usize)>,
    derived_to_keep: Option<(u128, Vec<u8>, usize)>,
    table_identity: Option<(usize, u128)>,
    pub kind: u8,
    pub stats: Stats,
}

fn domain_key(input: &[u8], level: i32) -> u128 { hash128(input, level as u64) }
fn image_stream_key(image: u128, n: u32) -> u128 { image ^ (n as u128).wrapping_mul(0x9E37_79B9_7F4A_7C15_F39C_C060_5CED_C835) }
pub fn table_hash(sealed: &[u8]) -> u128 { hash128(sealed, SEED_TABLE + 1) }

fn absolute(path: &[u8]) -> Option<Vec<u8>> {
    if platform::is_absolute(path) { return Some(path.to_vec()); }
    let mut abs = platform::path_to_bytes(&std::env::current_dir().ok()?);
    abs.push(b'/');
    abs.extend_from_slice(path);
    Some(abs)
}

fn seen_before(dir: &Path, hash: u64) -> bool {
    if platform::env_var(b"RSTEX_CHECKPOINT_POLICY").as_deref() == Some(b"always") { return true; }
    let path = dir.join(SEEN_FILE);
    let (at, word) = ((hash % SEEN_SLOTS) * 8, hash | 1);
    let mut b = [0; 8];
    if rstex_kpse::open_private(&path).is_some_and(|f| platform::read_exact_at(&f, at, &mut b)) && u64::from_le_bytes(b) == word { return true; }
    let opened = rstex_kpse::open_private_to_update(&path).or_else(|| { let _ = std::fs::create_dir_all(dir); rstex_kpse::open_private_to_update(&path) });
    if let Some(mut f) = opened {
        use std::io::{Seek, Write};
        let _ = (|| -> std::io::Result<()> {
            if f.metadata()?.len() != SEEN_SLOTS * 8 { f.set_len(SEEN_SLOTS * 8)?; }
            f.seek(std::io::SeekFrom::Start(at))?;
            f.write_all(&word.to_le_bytes())
        })();
    }
    false
}

fn read_parts(path: &[u8], streams: &[(u128, Loc)]) -> Option<(Vec<u8>, Vec<(u64, u64, usize)>)> {
    let mut locs: Vec<(u64, u64)> = streams.iter().map(|(_, l)| (l.off, l.len)).collect();
    locs.sort_unstable();
    let mut parts: Vec<(u64, u64, usize)> = Vec::new();
    for (off, len) in locs {
        match parts.last_mut() {
            Some((o, l, _)) if off <= *o + *l + READ_GAP => *l = (*l).max(off + len - *o),
            _ => parts.push((off, len, 0)),
        }
    }
    let mut total = 0;
    for p in &mut parts { p.2 = total as usize; total += p.1; }
    if total > READ_MAX { return None; }
    let mut read = Vec::new();
    read.try_reserve_exact(total as usize).ok()?;
    if total > 0 {
        read.resize(total as usize, 0);
        let f = std::fs::File::open(platform::path_from_bytes(path)).ok()?;
        for &(off, len, at) in &parts {
            if !platform::read_exact_at(&f, off, &mut read[at..at + len as usize]) { return None; }
        }
    }
    Some((read, parts))
}

fn load(b: Vec<u8>, abs: &[u8], path: &[u8], resume_at: u64, can_map: bool) -> Option<Old> {
    if b.len() < 16 || crate::checkpoint::xxh64(&b[..b.len() - 8], SEED_INDEX) != u64::from_le_bytes(b[b.len() - 8..].try_into().ok()?) {
        return None;
    }
    let mut r = Reader { b: &b[..b.len() - 8], at: 0 };
    if r.u64()? != MAGIC || r.vec()? != crate::image::FMT_BUILD_ID.as_bytes() || r.u64()? != cpu_fingerprint() || r.vec()? != abs {
        return None;
    }
    let size = r.u64()?;
    let p = platform::path_from_bytes(path);
    let md = std::fs::metadata(&p).ok()?;
    if !md.is_file() || md.len() != size { return None; }
    let n = r.count(STREAM_ENTRY)?;
    let mut streams = Vec::with_capacity(n);
    for _ in 0..n {
        let (key, loc) = (r.u128()?, Loc { off: r.u64()?, len: r.u64()?, sum: r.u64()? });
        if loc.off.checked_add(loc.len)? > size { return None; }
        streams.push((key, loc));
    }
    let m = r.count(DERIVED_ENTRY)?;
    let mut derived = Vec::with_capacity(m);
    for _ in 0..m { derived.push(OldDerived { key: r.u128()?, stream: r.u128()?, blob: r.range()? }); }
    let k = r.count(IMAGE_ENTRY)?;
    let mut images = Vec::with_capacity(k);
    for _ in 0..k { images.push(OldImage { key: r.u128()?, slots: r.u64()? as u32, needs_page_group: r.u64()? != 0, ops: r.range()? }); }
    let (behind, streams): (Vec<_>, Vec<_>) = streams.into_iter().partition(|(_, l)| l.off + l.len <= resume_at);
    let mapped = if can_map && !platform::DOSISH && size > 0 && !streams.is_empty()
        && std::fs::symlink_metadata(&p).ok().is_some_and(|sm| platform::replaceable(&sm))
    {
        std::fs::File::open(&p).ok().and_then(|f| usize::try_from(size).ok().and_then(|sz| platform::FileView::new(&f, sz))).map(OldSource::Mapped)
    } else { None };
    let source = match mapped {
        Some(s) => s,
        None => { let (read, parts) = read_parts(path, &streams)?; OldSource::Read { read, parts } }
    };
    Some(Old { index: b, source, streams, derived, images, size, behind })
}

impl HVars {
    fn allowed(&mut self) -> bool {
        if !self.asked {
            self.asked = true;
            self.allowed = !self.literal && platform::env_var(b"RSTEX_NO_OUTCACHE").is_none() && platform::env_var(b"RSTEX_NO_SNAPSHOT").is_none();
        }
        self.allowed
    }

    pub fn capture(&mut self, path: &[u8], immediate: bool, can_map: bool) { self.capture_from(path, 0, immediate, can_map); }

    pub fn capture_resumed(&mut self, path: &[u8], pdf_len: u64, (by, from, common): (i64, u64, u64), immediate: bool, can_map: bool) {
        if from == 0 {
            self.capture_from(path, pdf_len, immediate, can_map);
        } else if (pdf_len as i64) < from as i64 + by {
            self.capture_from(path, common.min(pdf_len), immediate, can_map);
        } else {
            self.capture_from(path, (pdf_len as i64 - by) as u64, immediate, can_map);
            if let Some(old) = &mut self.old {
                old.behind.retain(|(_, l)| l.off + l.len <= common || l.off >= from);
                for (_, l) in old.behind.iter_mut() {
                    if l.off >= from { l.off = (l.off as i64 + by) as u64; }
                }
            }
        }
        self.keep_behind();
    }

    pub fn drop_old(&mut self) { self.old = None; }

    fn capture_from(&mut self, path: &[u8], resume_at: u64, immediate: bool, can_map: bool) {
        self.active = false;
        self.old = None;
        if !self.allowed() { return; }
        let _p = crate::prof_scope!("outcache capture");
        let (Some(dir), Some(abs)) = (rstex_kpse::cache_dir(), absolute(path)) else { return };
        let hash = crate::checkpoint::xxh64(&abs, SEED_NAME);
        let dir = dir.join("outcache");
        let index_path = dir.join(format!("{hash:016x}.oc"));
        let mut index = Vec::new();
        self.had_index = rstex_kpse::open_private(&index_path).is_some_and(|mut f| std::io::Read::read_to_end(&mut f, &mut index).is_ok());
        if self.had_index {
            self.old = load(index, &abs, path, resume_at, can_map);
        } else if !immediate && !seen_before(&dir, hash) {
            return;
        }
        self.active = true;
        self.index_path = Some(index_path);
        self.pdf_path = path.to_vec();
        self.abs_path = abs;
    }

    fn keep_behind(&mut self) {
        let Some(old) = &self.old else { return };
        let at = |key: u128| old.behind.binary_search_by(|e| e.0.cmp(&key)).ok();
        self.new.extend(old.behind.iter().map(|&(key, loc)| New { key, loc }));
        for d in &old.derived {
            if let (Some(i), Some(blob)) = (at(d.stream), old.index.get(d.blob.clone())) {
                self.new_derived.push((d.key, i, blob.to_vec()));
            }
        }
        for e in &old.images {
            let Some(ser) = old.index.get(e.ops.clone()) else { continue };
            let count = ops_stream_count(ser);
            if count != usize::MAX && (1..=count as u32).all(|n| at(image_stream_key(e.key, n)).is_some()) {
                self.new_images.push((e.key, ser.to_vec(), 0, e.slots, e.needs_page_group, count));
            }
        }
        self.settled = self.new.len();
    }

    pub fn stream(&mut self, input: &[u8], level: i32, out: &mut Vec<u8>) -> Option<u64> {
        if !self.active { return None; }
        let _p = crate::prof_scope!("outcache stream");
        self.stats.streams += 1;
        self.stats.bytes_in += input.len() as u64;
        if let Some(t) = self.taken.take_if(|_| input.is_empty()) {
            let s = self.old.as_ref().and_then(|o| o.bytes_at(t.loc)).expect("what found it has seen these");
            out.extend_from_slice(s);
            self.stats.hits += 1;
            self.cur = Some(self.new.len());
            if let Some((key, blob)) = t.derived { self.new_derived.push((key, self.new.len(), blob)); }
            self.new.push(New { key: t.key, loc: Loc { off: 0, len: t.loc.len, sum: t.loc.sum } });
            self.stats.bytes_out += t.loc.len;
            return Some(t.loc.len);
        }
        let key = match &mut self.image_mode {
            Some((base, n)) => { *n += 1; image_stream_key(*base, *n) }
            None => domain_key(input, level),
        };
        self.cur = Some(self.new.len());
        if let Some((k, blob, _)) = self.derived_to_keep.take_if(|d| d.2 == input.len()) {
            self.new_derived.push((k, self.new.len(), blob));
        }
        if let (Some(old), None) = (&self.old, &self.image_mode) {
            if let Some(loc) = old.stream(key) {
                if let Some(s) = old.bytes_of(loc) {
                    out.extend_from_slice(s);
                    self.stats.hits += 1;
                    self.stats.hit_in += input.len() as u64;
                    self.new.push(New { key, loc: Loc { off: 0, len: loc.len, sum: loc.sum } });
                    self.stats.bytes_out += loc.len;
                    return Some(loc.len);
                }
                self.stats.sum_failures += 1;
            } else if old.is_behind(key) {
                self.stats.behind += 1;
            }
        }
        self.new.push(New { key, loc: Loc::default() });
        None
    }

    pub fn deflated(&mut self, bytes: &[u8]) {
        if let Some(i) = self.cur {
            self.new[i].loc.len = bytes.len() as u64;
            self.new[i].loc.sum = sum64(bytes);
            self.stats.bytes_out += bytes.len() as u64;
        }
    }

    pub fn to_worker(&mut self) -> Option<usize> { self.cur.take() }

    pub fn written_at(&mut self, file_offset_after: i64) {
        if let Some(i) = self.cur.take() { self.new[i].loc.off = (file_offset_after - self.new[i].loc.len as i64) as u64; }
    }

    pub fn worker_at(&mut self, entry: Option<usize>, at: i64) {
        if let Some(i) = entry { self.new[i].loc.off = at as u64; }
    }

    pub fn settled(&mut self, made: &[(usize, u64, u64)], gained: &[(i64, i64)]) {
        if !self.active { return; }
        for &(i, len, sum) in made { self.new[i].loc.len = len; self.new[i].loc.sum = sum; }
        let mut held = made.iter().map(|m| m.0).peekable();
        for i in self.settled..self.new.len() {
            let at = self.new[i].loc.off as i64;
            let was_held = held.next_if_eq(&i).is_some();
            let k = if was_held { gained.partition_point(|g| g.0 < at) } else { gained.partition_point(|g| g.0 <= at) };
            if k > 0 { self.new[i].loc.off = (at + gained[k - 1].1) as u64; }
        }
        self.settled = self.new.len();
    }

    fn take_derived(&mut self, key: u128) -> Option<&[u8]> {
        let old = self.old.as_ref()?;
        let d = &old.derived[old.derived.binary_search_by(|e| e.key.cmp(&key)).ok()?];
        let loc = old.stream(d.stream)?;
        if old.bytes_of(loc).is_none() { self.stats.sum_failures += 1; return None; }
        let blob = old.index.get(d.blob.clone())?;
        self.taken = Some(Taken { key: d.stream, loc, derived: Some((key, blob.to_vec())) });
        Some(blob)
    }

    pub fn font_key(&mut self, parts: &[&[u8]]) -> u128 {
        let mut h = Hash128::new(SEED_FONT);
        for p in parts { h.update(&(p.len() as u64).to_le_bytes()); h.update(p); }
        u128::from_le_bytes(h.finish())
    }

    pub fn has_derived(&self) -> bool { self.old.as_ref().is_some_and(|o| !o.derived.is_empty()) }

    pub fn font_lookup(&mut self, key: u128) -> Option<FontHit> {
        let _p = crate::prof_scope!("outcache font lookup");
        let hit = FontHit::from_bytes(self.take_derived(key)?);
        if hit.is_none() { self.taken = None; }
        hit
    }

    pub fn font_refused(&mut self) { self.taken = None; }
    pub fn font_keep(&mut self, key: u128, hit: &FontHit, input: usize) { self.derived_to_keep = Some((key, hit.to_bytes(), input)); }

    pub fn cmap_key(&mut self, rest: &[u8], log: &[u8], sealed: u128) -> u128 {
        let identity = match self.table_identity {
            Some((len, h)) if len == log.len() => h,
            _ => { let h = hash128(log, SEED_TABLE); self.table_identity = Some((log.len(), h)); h }
        };
        let mut h = Hash128::new(SEED_CMAP);
        h.update(&identity.to_le_bytes());
        h.update(&sealed.to_le_bytes());
        h.update(rest);
        u128::from_le_bytes(h.finish())
    }

    pub fn cmap_lookup(&mut self, key: u128) -> bool {
        self.stats.cmaps += 1;
        let found = self.take_derived(key).is_some();
        self.stats.cmap_hits += found as u64;
        found
    }

    pub fn cmap_keep(&mut self, key: u128, input: usize) { self.derived_to_keep = Some((key, Vec::new(), input)); }
    pub fn derived_written(&mut self) { self.derived_to_keep = None; self.taken = None; }
    pub fn new_len(&self) -> usize { self.new.len() }
    pub fn image_begin(&mut self, key: u128) { self.image_mode = Some((key, 0)); }

    pub fn image_key(&mut self, data: &[u8], params: &[i32]) -> Option<u128> {
        if !self.active { return None; }
        let _p = crate::prof_scope!("outcache image key");
        let mut hp = Hash128::new(SEED_PARAMS);
        for x in params { hp.update(&x.to_le_bytes()); }
        Some(hash128(data, SEED_PNG) ^ u128::from_le_bytes(hp.finish()).rotate_left(1))
    }

    pub fn image_known(&self, key: u128) -> bool {
        self.old.as_ref().is_some_and(|old| old.images.binary_search_by(|e| e.key.cmp(&key)).is_ok())
    }

    pub fn image_lookup(&mut self, key: u128) -> Option<ImageHit> {
        let old = self.old.as_ref()?;
        let e = &old.images[old.images.binary_search_by(|e| e.key.cmp(&key)).ok()?];
        let ser = old.index.get(e.ops.clone())?;
        let ops = ops_from_bytes(ser)?;
        let count = ops.iter().filter(|o| matches!(o, Op::BeginStream)).count() as u32;
        if ops.iter().any(|o| matches!(o, Op::Precompressed(i) if *i >= count)) { return None; }
        let mut streams = Vec::with_capacity(count as usize);
        for n in 1..=count {
            let k = image_stream_key(key, n);
            let Some(loc) = old.stream(k) else {
                if old.is_behind(k) { self.stats.behind += count as u64; }
                return None;
            };
            if old.bytes_of(loc).is_none() { self.stats.sum_failures += 1; return None; }
            streams.push((k, loc));
        }
        self.image_streams = streams;
        Some(ImageHit { ops, ser: ser.to_vec(), slots: e.slots, needs_page_group: e.needs_page_group })
    }

    pub fn take_stream(&mut self, i: u32) {
        let (key, loc) = self.image_streams[i as usize];
        self.taken = Some(Taken { key, loc, derived: None });
    }

    pub fn image_keep(&mut self, key: u128, ser: Vec<u8>, first: usize, slots: u32, needs_page_group: bool) {
        self.image_mode = None;
        let count = self.new.len() - first;
        self.new_images.push((key, ser, first, slots, needs_page_group, count));
    }

    pub fn on(&self) -> bool { self.active }

    pub fn publish(&mut self) {
        if !self.active { return; }
        let Some(index_path) = self.index_path.clone() else { return };
        let _p = crate::prof_scope!("outcache publish");
        let Ok(md) = std::fs::metadata(platform::path_from_bytes(&self.pdf_path)) else { return };
        if !md.is_file() { return; }
        let mut streams: Vec<(u128, Loc)> = self.new.iter().filter(|n| n.loc.len > 0).map(|n| (n.key, n.loc)).collect();
        streams.sort_unstable_by_key(|e| e.0); streams.dedup_by_key(|e| e.0);
        let mut derived: Vec<(u128, u128, &[u8])> = self.new_derived.iter().map(|(k, i, b)| (*k, self.new[*i].key, b.as_slice())).collect();
        derived.sort_unstable_by_key(|e| e.0); derived.dedup_by_key(|e| e.0);
        let mut images: Vec<_> = self.new_images.iter().filter(|m| m.5 == ops_stream_count(&m.1)).collect();
        images.sort_unstable_by_key(|m| m.0); images.dedup_by_key(|m| m.0);
        let cap = streams.len() * STREAM_ENTRY + derived.iter().map(|f| f.2.len() + DERIVED_ENTRY).sum::<usize>() + images.iter().map(|m| m.1.len() + IMAGE_ENTRY).sum::<usize>() + 256;
        let mut o = Vec::with_capacity(cap);
        put_u64(&mut o, MAGIC);
        put_vec(&mut o, crate::image::FMT_BUILD_ID.as_bytes());
        put_u64(&mut o, cpu_fingerprint());
        put_vec(&mut o, &self.abs_path);
        put_u64(&mut o, md.len());
        put_u64(&mut o, streams.len() as u64);
        for (key, loc) in &streams {
            o.extend_from_slice(&key.to_le_bytes());
            put_u64(&mut o, loc.off); put_u64(&mut o, loc.len); put_u64(&mut o, loc.sum);
        }
        put_u64(&mut o, derived.len() as u64);
        for (key, stream, blob) in &derived {
            o.extend_from_slice(&key.to_le_bytes());
            o.extend_from_slice(&stream.to_le_bytes());
            put_vec(&mut o, blob);
        }
        put_u64(&mut o, images.len() as u64);
        for (key, ser, _, slots, needs, _) in images {
            o.extend_from_slice(&key.to_le_bytes());
            put_u64(&mut o, *slots as u64); put_u64(&mut o, *needs as u64); put_vec(&mut o, ser);
        }
        let sum = crate::checkpoint::xxh64(&o, SEED_INDEX);
        put_u64(&mut o, sum);
        if self.old.as_ref().is_none_or(|old| old.index != o) { rstex_kpse::publish_path(&index_path, &o); }
        if !self.had_index && sum & 63 == 0 { prune(index_path.parent().expect("a file in outcache/")); }
        self.trace(o.len());
        self.old = None;
    }

    fn trace(&self, index_bytes: usize) {
        let s = self.stats;
        if platform::env_var(b"RSTEX_OUTCACHE_TRACE").is_some() {
            eprintln!(
                "rstex: outcache: streams {} hits {} bytes_in {} hit_in {} bytes_out {} fonts {} font_hits {} sum_failures {} cmaps {} cmap_hits {} index {} old_read {} old_size {} behind {}",
                s.streams, s.hits, s.bytes_in, s.hit_in, s.bytes_out, s.fonts, s.font_hits, s.sum_failures, s.cmaps, s.cmap_hits, index_bytes,
                self.old.as_ref().map_or(0, Old::read_len), self.old.as_ref().map_or(0, |o| o.size), s.behind,
            );
        }
    }
}

pub struct ImageHit { pub ops: Vec<Op>, pub ser: Vec<u8>, pub slots: u32, pub needs_page_group: bool }

pub fn rebase_ops(ops: &mut [Op], base: u32) {
    for op in ops {
        match op {
            Op::NewObj(s) | Op::Num(s) | Op::BeginDict { obj: ObjNo::Slot(s), .. } | Op::BeginObj { obj: ObjNo::Slot(s), .. } => *s += base,
            _ => {}
        }
    }
}

pub fn ops_to_bytes(ops: &[Op], base: u32) -> Option<Vec<u8>> {
    let mut o = Vec::with_capacity(256);
    let (mut in_stream, mut streams, mut any) = (false, 0u64, false);
    for op in ops {
        match op {
            Op::BeginStream => { in_stream = true; any = true; put_u64(&mut o, 1); put_u64(&mut o, 7); put_u64(&mut o, streams); streams += 1; }
            Op::EndStream => { if !in_stream { return None; } in_stream = false; put_u64(&mut o, 2); }
            Op::Puts(_) if in_stream => {}
            Op::Puts(b) => { put_u64(&mut o, 3); put_vec(&mut o, b); }
            Op::NewObj(s) => { put_u64(&mut o, 4); put_u64(&mut o, (*s - base) as u64); }
            Op::Num(s) => { put_u64(&mut o, 5); put_u64(&mut o, (*s - base) as u64); }
            Op::BeginDict { obj: ObjNo::Slot(s), level } => { put_u64(&mut o, 6); put_u64(&mut o, (*s - base) as u64); put_u64(&mut o, *level as u32 as u64); }
            Op::Flush => put_u64(&mut o, 8),
            Op::TexPrint(b) => { put_u64(&mut o, 9); put_vec(&mut o, b); }
            _ => return None,
        }
    }
    (any && !in_stream).then_some(o)
}

fn ops_stream_count(b: &[u8]) -> usize {
    ops_from_bytes(b).map_or(usize::MAX, |ops| ops.iter().filter(|o| matches!(o, Op::BeginStream)).count())
}

fn ops_from_bytes(b: &[u8]) -> Option<Vec<Op>> {
    let mut r = Reader { b, at: 0 };
    let mut ops = Vec::new();
    while r.at < b.len() {
        match r.u64()? {
            1 => ops.push(Op::BeginStream),
            7 => ops.push(Op::Precompressed(r.u64()? as u32)),
            2 => ops.push(Op::EndStream),
            3 => ops.push(Op::Puts(r.vec()?.to_vec())),
            4 => ops.push(Op::NewObj(r.u64()? as u32)),
            5 => ops.push(Op::Num(r.u64()? as u32)),
            6 => { let s = r.u64()? as u32; let level = r.u64()? as u32 as i32; ops.push(Op::BeginDict { obj: ObjNo::Slot(s), level }); }
            8 => ops.push(Op::Flush),
            9 => ops.push(Op::TexPrint(r.vec()?.to_vec())),
            _ => return None,
        }
    }
    Some(ops)
}

fn prune(dir: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut files = Vec::new();
    for e in rd.flatten() {
        let Ok(md) = e.metadata() else { continue };
        let age = md.modified().ok().and_then(|t| t.elapsed().ok()).map_or(0, |d| d.as_secs());
        let path = e.path();
        match path.extension() {
            Some(x) if x == "oc" => files.push((age, path)),
            Some(x) if x.as_encoded_bytes().starts_with(b"tmp") && age > STALE_TMP_S => { let _ = std::fs::remove_file(path); }
            _ => {}
        }
    }
    files.sort();
    for (age, path) in files.into_iter().skip(KEEP_FILES) {
        if age > KEEP_AGE_S { let _ = std::fs::remove_file(path); }
    }
}

pub fn stamp_settled(stamp: &rstex_kpse::Stamp) -> bool {
    platform::STAT_SEES_CONTENT && stamp[0] != 0 && stamp[2].max(stamp[3]) + RACY_NS <= rstex_kpse::now_ns()
}
