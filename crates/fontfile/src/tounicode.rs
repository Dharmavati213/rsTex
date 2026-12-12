//! `tounicode.c`: `\pdfglyphtounicode` and `/ToUnicode` CMap.

use crate::cstr::*;
use crate::{FontError, GlyphNames};

const UNI_UNDEF: i64 = -1;
const UNI_STRING: i64 = -2;
const UNI_EXTRA_STRING: i64 = -3;
const SMALL_BUF_SIZE: usize = 256;
const PRINTF_BUF_SIZE: usize = 1024;
const TOUNICODE_C: &str = "../../../texk/web2c/pdftexdir/tounicode.c";

#[inline] fn is_xdigit(c: u8) -> bool { c.is_ascii_digit() || (b'A'..=b'F').contains(&c) }

#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
struct GuEntry { name_off: u32, name_len: u32, code: i32, seq_off: u32, seq_len: u32, order: u32 }

#[derive(Clone, Default, Debug)]
pub struct GlyphUnicodeMap { entries: Vec<GuEntry>, pool: Vec<u8>, sealed: bool, any: bool }

impl GlyphUnicodeMap {
    pub fn new() -> GlyphUnicodeMap { GlyphUnicodeMap { entries: Vec::new(), pool: Vec::new(), sealed: true, any: false } }
    pub fn exists(&self) -> bool { self.any }

    pub fn to_bytes(&mut self) -> Vec<u8> {
        self.seal();
        let mut out = Vec::with_capacity(4 + self.entries.len() * 24 + self.pool.len());
        out.extend_from_slice(&(self.entries.len() as u32).to_le_bytes());
        for e in &self.entries {
            for x in [e.name_off, e.name_len, e.code as u32, e.seq_off, e.seq_len, e.order] {
                out.extend_from_slice(&x.to_le_bytes());
            }
        }
        out.extend_from_slice(&self.pool);
        out
    }

    pub fn deftounicode(&mut self, glyph: &[u8], unistr: &[u8]) -> Result<Option<Vec<u8>>, FontError> {
        if glyph.len() >= SMALL_BUF_SIZE {
            return Err(FontError::assertion(TOUNICODE_C, 72, "deftounicode", "strlen(p) < SMALL_BUF_SIZE"));
        }
        let mut p = unistr;
        while p.first() == Some(&b' ') { p = &p[1..]; }
        let mut l = p.len();
        while l > 0 && p[l - 1] == b' ' { l -= 1; }
        let mut valid_unistr = 1;
        for &c in &p[..l] {
            if c == b' ' { valid_unistr = 2; }
            else if !is_xdigit(c) { valid_unistr = 0; break; }
        }
        if l == 0 || valid_unistr == 0 || glyph.is_empty() || glyph == b".notdef" {
            return Ok(Some(crate::truncate_message([b"ToUnicode: invalid parameter(s): `", glyph, b"' => `", p, b"'"].concat())));
        }
        self.any = true;
        let name_off = self.pool.len() as u32;
        self.pool.extend_from_slice(glyph);
        let mut e = GuEntry { name_off, name_len: glyph.len() as u32, code: 0, seq_off: 0, seq_len: 0, order: self.entries.len() as u32 };
        let mut warning = None;
        if valid_unistr == 2 {
            e.seq_off = self.pool.len() as u32;
            for &c in p { if c != b' ' { self.pool.push(c); } }
            e.seq_len = self.pool.len() as u32 - e.seq_off;
            e.code = UNI_STRING as i32;
        } else {
            let mut v = 0u64;
            for &c in &p[..l] {
                let d = (c as char).to_digit(16).expect("checked above") as u64;
                v = v.checked_mul(16).and_then(|x| x.checked_add(d)).unwrap_or(u64::MAX);
            }
            let v = v.min(core::ffi::c_ulong::MAX as u64);
            if v > 0x10FFFF {
                let mut m = b"ToUnicode: value out of range [0,10FFFF]: ".to_vec();
                push_hex(&mut m, v, 0);
                warning = Some(crate::truncate_message(m));
                e.code = UNI_UNDEF as i32;
            } else { e.code = v as i32; }
        }
        self.sealed = false;
        self.entries.push(e);
        Ok(warning)
    }

    fn seal(&mut self) {
        if self.sealed { return; }
        let pool = &self.pool;
        let name = |e: &GuEntry| &pool[e.name_off as usize..(e.name_off + e.name_len) as usize];
        self.entries.sort_unstable_by(|a, b| name(a).cmp(name(b)).then(a.order.cmp(&b.order)));
        let mut w = 0;
        for r in 0..self.entries.len() {
            let e = self.entries[r];
            if w > 0 && name(&self.entries[w - 1]) == name(&e) { self.entries[w - 1] = e; }
            else { self.entries[w] = e; w += 1; }
        }
        self.entries.truncate(w);
        for (i, e) in self.entries.iter_mut().enumerate() { e.order = i as u32; }
        self.sealed = true;
    }

    fn find(&self, name: &[u8]) -> Option<&GuEntry> {
        let pool = &self.pool;
        self.entries.binary_search_by(|e| cmp_name(&pool[e.name_off as usize..(e.name_off + e.name_len) as usize], name))
            .ok().map(|i| &self.entries[i])
    }

    fn seq(&self, e: &GuEntry) -> &[u8] { &self.pool[e.seq_off as usize..(e.seq_off + e.seq_len) as usize] }

    fn any_with_prefix(&self, p: &[u8]) -> bool {
        let pool = &self.pool;
        let name = |e: &GuEntry| &pool[e.name_off as usize..(e.name_off + e.name_len) as usize];
        let i = self.entries.partition_point(|e| name(e) < p);
        i < self.entries.len() && name(&self.entries[i]).starts_with(p)
    }
}

#[derive(Clone, Copy, Default)]
pub struct SealedGlyphMap<'a> { records: &'a [u8], pool: &'a [u8] }

impl<'a> SealedGlyphMap<'a> {
    pub fn new(b: &'a [u8]) -> SealedGlyphMap<'a> {
        if b.len() < 4 { return SealedGlyphMap::default(); }
        let n = u32::from_le_bytes(b[..4].try_into().unwrap()) as usize;
        if b.len() < 4 + n * 24 { return SealedGlyphMap::default(); }
        SealedGlyphMap { records: &b[4..4 + n * 24], pool: &b[4 + n * 24..] }
    }
    pub fn exists(&self) -> bool { !self.records.is_empty() }
    #[inline] fn word(&self, i: usize, k: usize) -> u32 {
        let at = i * 24 + k * 4;
        u32::from_le_bytes(self.records[at..at + 4].try_into().expect("four bytes"))
    }
    #[inline] fn name(&self, i: usize) -> &'a [u8] {
        let (off, len) = (self.word(i, 0) as usize, self.word(i, 1) as usize);
        &self.pool[off..off + len]
    }
    fn any_with_prefix(&self, p: &[u8]) -> bool {
        let (mut lo, mut hi) = (0, self.records.len() / 24);
        while lo < hi { let mid = lo + (hi - lo) / 2; if self.name(mid) < p { lo = mid + 1; } else { hi = mid; } }
        lo < self.records.len() / 24 && self.name(lo).starts_with(p)
    }
    fn find(&self, name: &[u8]) -> Option<(i32, &'a [u8])> {
        let (mut lo, mut hi) = (0, self.records.len() / 24);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            match cmp_name(self.name(mid), name) {
                core::cmp::Ordering::Equal => {
                    let (off, len) = (self.word(mid, 3) as usize, self.word(mid, 4) as usize);
                    return Some((self.word(mid, 2) as i32, &self.pool[off..off + len]));
                }
                core::cmp::Ordering::Less => lo = mid + 1,
                core::cmp::Ordering::Greater => hi = mid,
            }
        }
        None
    }
}

#[inline]
fn cmp_name(a: &[u8], b: &[u8]) -> core::cmp::Ordering {
    let n = a.len().min(b.len());
    let (a2, b2) = (&a[..n], &b[..n]);
    for i in 0..n { if a2[i] != b2[i] { return a2[i].cmp(&b2[i]); } }
    a.len().cmp(&b.len())
}

fn check_unicode_value(s: &[u8], multiple: bool) -> Option<i64> {
    let l = s.len();
    if l == 0 || (multiple && l % 4 != 0) || (!multiple && !(4..=6).contains(&l)) { return None; }
    let (mut code, mut group) = (0i64, 0i64);
    for (i, &c) in s.iter().enumerate() {
        if !is_xdigit(c) { return None; }
        let d = (c as char).to_digit(16).expect("checked") as i64;
        if multiple {
            group = group * 16 + d;
            if i % 4 == 3 {
                code = group; group = 0;
                if !((0..=0xD7FF).contains(&code) || (0xE000..=0xFFFF).contains(&code)) { return None; }
            }
        } else {
            code = code * 16 + d;
            if i == l - 1 && !((0..=0xD7FF).contains(&code) || (0xE000..=0x10FFFF).contains(&code)) { return None; }
        }
    }
    Some(code)
}

fn push_utf16be(out: &mut Vec<u8>, code: i64) {
    if code <= 0xFFFF { push_hex(out, code as u64, 4); }
    else {
        let v = code - 0x10000;
        push_hex(out, (v / 0x400 + 0xD800) as u64, 4);
        push_hex(out, (v % 0x400 + 0xDC00) as u64, 4);
    }
}

fn is_last_byte_valid(src_code1: i32, src_code2: i32, code: i64) -> bool {
    let low = if code <= 0xFFFF { code } else { (code - 0x10000) % 0x400 + 0xDC00 };
    (low & 0xFF) < 255 - (src_code2 - src_code1) as i64
}

#[derive(Copy, Clone)]
struct G { code: i64, seq_start: u32, seq_end: u32 }
const G_UNDEF: G = G { code: UNI_UNDEF, seq_start: 0, seq_end: 0 };

#[inline]
fn find_in<'a>(map: &'a GlyphUnicodeMap, sealed: SealedGlyphMap<'a>, name: &[u8]) -> Option<(i32, &'a [u8])> {
    map.find(name).map(|e| (e.code, map.seq(e))).or_else(|| sealed.find(name))
}

fn set_glyph_unicode(s: &[u8], tfmname: &[u8], tfm_names: bool, map: &GlyphUnicodeMap, sealed: SealedGlyphMap, seqs: &mut Vec<u8>) -> Result<G, FontError> {
    let mut g = G_UNDEF;
    let s = s.iter().position(|&c| c == b'.').map_or(s, |p| &s[..p]);
    if s.is_empty() { return Ok(g); }
    if s.contains(&b'_') {
        if s.len() >= SMALL_BUF_SIZE {
            return Err(FontError::assertion(TOUNICODE_C, 222, "set_glyph_unicode", "strlen(s) < sizeof(buf)"));
        }
        let start = seqs.len() as u32;
        for comp in s.split(|&c| c == b'_') {
            match set_glyph_unicode(comp, tfmname, tfm_names, map, sealed, seqs)?.code {
                UNI_UNDEF => {}
                UNI_STRING | UNI_EXTRA_STRING => if seqs.len() - start as usize >= SMALL_BUF_SIZE {
                    return Err(FontError::assertion(TOUNICODE_C, 239, "set_glyph_unicode", "strlen(buf2) + strlen(tmp.unicode_seq) < sizeof(buf2)"));
                },
                code => push_utf16be(seqs, code),
            }
        }
        return Ok(G { code: UNI_EXTRA_STRING, seq_start: start, seq_end: seqs.len() as u32 });
    }
    let found = if tfm_names {
        let (mut key, mut k) = ([0u8; SMALL_BUF_SIZE], 0);
        for part in [&b"tfm:"[..], tfmname, b"/", s] {
            let n = part.len().min(SMALL_BUF_SIZE - 1 - k);
            key[k..k + n].copy_from_slice(&part[..n]); k += n;
        }
        find_in(map, sealed, &key[..k])
    } else { None };
    if let Some((code, seq)) = found.or_else(|| find_in(map, sealed, &s[..s.len().min(SMALL_BUF_SIZE - 1)])) {
        g.code = code as i64;
        if g.code == UNI_STRING {
            g.seq_start = seqs.len() as u32; seqs.extend_from_slice(seq); g.seq_end = seqs.len() as u32;
        }
        return Ok(g);
    }
    if let Some(p2) = s.strip_prefix(b"uni") {
        if let Some(code) = check_unicode_value(p2, true) {
            if p2.len() == 4 { g.code = code; }
            else { g.code = UNI_EXTRA_STRING; g.seq_start = seqs.len() as u32; seqs.extend_from_slice(p2); g.seq_end = seqs.len() as u32; }
        }
        return Ok(g);
    }
    if let Some(rest) = s.strip_prefix(b"u") && let Some(code) = check_unicode_value(rest, false) { g.code = code; }
    Ok(g)
}

fn cmap_name(tfmname: &[u8], encname: Option<&[u8]>, warnings: &mut Vec<Vec<u8>>) -> Result<Vec<u8>, FontError> {
    let mut buf = tfmname.to_vec();
    buf.push(b'-');
    match encname {
        Some(e) => {
            if tfmname.len() + e.len() + 1 >= SMALL_BUF_SIZE {
                return Err(FontError::assertion(TOUNICODE_C, 357, "write_tounicode", "strlen(tfmname) + strlen(encname) + 1 < SMALL_BUF_SIZE"));
            }
            buf.extend_from_slice(e);
            match buf.iter().rposition(|&c| c == b'.').filter(|&p| &buf[p..] == b".enc") {
                Some(p) => buf.truncate(p),
                None => warnings.push(crate::truncate_message([b"Dubious encoding file name: `", e, b"'"].concat())),
            }
        }
        None => {
            if tfmname.len() + 8 >= SMALL_BUF_SIZE {
                return Err(FontError::assertion(TOUNICODE_C, 364, "write_tounicode", "strlen(tfmname) + strlen(builtin_suffix) + 1 < SMALL_BUF_SIZE"));
            }
            buf.extend_from_slice(b"builtin");
        }
    }
    Ok(buf)
}

pub fn write_tounicode(
    glyph_names: &GlyphNames, tfmname: &[u8], encname: Option<&[u8]>,
    map: &mut GlyphUnicodeMap, sealed: SealedGlyphMap, out: &mut Vec<u8>,
) -> Result<Vec<Vec<u8>>, FontError> {
    let mut warnings = Vec::new();
    map.seal();
    let map = &*map;
    let name = cmap_name(tfmname, encname, &mut warnings)?;
    let mut header = [
        b"%!PS-Adobe-3.0 Resource-CMap\n%%DocumentNeededResources: ProcSet (CIDInit)\n%%IncludeResource: ProcSet (CIDInit)\n%%BeginResource: CMap (TeX-",
        name.as_slice(), b"-0)\n%%Title: (TeX-", name.as_slice(), b"-0 TeX ", name.as_slice(),
        b" 0)\n%%Version: 1.000\n%%EndComments\n/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo\n<< /Registry (TeX)\n/Ordering (",
        name.as_slice(), b")\n/Supplement 0\n>> def\n/CMapName /TeX-", name.as_slice(),
        b"-0 def\n/CMapType 2 def\n1 begincodespacerange\n<00> <FF>\nendcodespacerange\n",
    ].concat();
    header.truncate(PRINTF_BUF_SIZE - 1);
    out.extend_from_slice(&header);

    let tfm_names = if tfmname.len() + 5 >= SMALL_BUF_SIZE - 1 { true } else {
        let mut prefix = [0u8; SMALL_BUF_SIZE];
        prefix[..4].copy_from_slice(b"tfm:");
        prefix[4..4 + tfmname.len()].copy_from_slice(tfmname);
        prefix[4 + tfmname.len()] = b'/';
        let p = &prefix[..5 + tfmname.len()];
        map.any_with_prefix(p) || sealed.any_with_prefix(p)
    };
    let (mut seqs, mut gtab) = (Vec::new(), [G_UNDEF; 257]);
    for (i, g) in gtab.iter_mut().enumerate().take(256) {
        if !glyph_names.is_notdef(i) {
            *g = set_glyph_unicode(glyph_names.name(i), tfmname, tfm_names, map, sealed, &mut seqs)
                .map_err(|mut e| { e.warnings = warnings.clone(); e })?;
        }
    }
    let (mut range_size, mut i) = ([0i16; 257], 0i32);
    while i < 256 {
        let c = gtab[i as usize].code;
        if c == UNI_STRING || c == UNI_EXTRA_STRING { range_size[i as usize] = 1; i += 1; }
        else if c == UNI_UNDEF { range_size[i as usize] = 0; i += 1; }
        else {
            let j = i;
            while i < 256 && gtab[i as usize + 1].code >= 0
                && gtab[i as usize].code + 1 == gtab[i as usize + 1].code
                && is_last_byte_valid(j, i, gtab[i as usize].code)
            { i += 1; }
            i += 1;
            range_size[j as usize] = (i - j) as i16;
        }
    }
    let (mut bfrange_count, mut bfchar_count, mut i) = (0, 0, 0usize);
    while i < 256 {
        if range_size[i] == 1 { bfchar_count += 1; i += 1; }
        else if range_size[i] > 1 { bfrange_count += 1; i += range_size[i] as usize; }
        else { i += 1; }
    }
    let mut i = 0usize;
    loop {
        let sub = bfrange_count.min(100); bfrange_count -= sub;
        push_i64(out, sub as i64); out.extend_from_slice(b" beginbfrange\n");
        for _ in 0..sub {
            while range_size[i] <= 1 && i < 256 { i += 1; }
            out.push(b'<'); push_hex(out, i as u64, 2);
            out.extend_from_slice(b"> <"); push_hex(out, (i as i64 + range_size[i] as i64 - 1) as u64, 2);
            out.extend_from_slice(b"> <"); push_utf16be(out, gtab[i].code);
            out.extend_from_slice(b">\n");
            i += range_size[i] as usize;
        }
        out.extend_from_slice(b"endbfrange\n");
        if bfrange_count <= 0 { break; }
    }
    let mut i = 0usize;
    loop {
        let sub = bfchar_count.min(100); bfchar_count -= sub;
        push_i64(out, sub as i64); out.extend_from_slice(b" beginbfchar\n");
        for _ in 0..sub {
            while i < 256 {
                if range_size[i] > 1 { i += range_size[i] as usize; }
                else if range_size[i] == 0 { i += 1; }
                else { break; }
            }
            out.push(b'<'); push_hex(out, i as u64, 2); out.extend_from_slice(b"> <");
            let g = gtab[i];
            if g.code == UNI_STRING || g.code == UNI_EXTRA_STRING {
                out.extend_from_slice(&seqs[g.seq_start as usize..g.seq_end as usize]);
            } else { push_utf16be(out, g.code); }
            out.extend_from_slice(b">\n");
            i += 1;
        }
        out.extend_from_slice(b"endbfchar\n");
        if bfchar_count <= 0 { break; }
    }
    out.extend_from_slice(b"endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n%%EndResource\n%%EOF\n");
    Ok(warnings)
}
