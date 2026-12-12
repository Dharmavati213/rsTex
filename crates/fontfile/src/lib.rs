//! Type 1/TrueType/OpenType/PK font programs, encodings, map lines, subfonts, and ToUnicode; stateless.
#![forbid(unsafe_code)]

mod cstr;
mod enc;
mod map;
mod outline;
mod pk;
mod subfont;
mod t1;
mod tounicode;
mod ttf;

pub use cstr::atan;
pub use enc::{load_enc_file, write_enc_differences};
pub use map::{
    F_OTF, F_PK, F_STDT1FONT, F_SUBFONT, F_SUBSETTED, F_TRUETYPE, F_TYPE1, FmEntry, FmMode, FmScan, MapItem,
    MapType, fm_read_line, fm_scan_line, process_map_item,
};
pub use outline::{OutlineSeg, T1Outlines};
pub use pk::{CharDesc, pgc_font_scale, pgc_glyph_preamble, pgc_print_g, pk_read_char};
pub use subfont::{Sfd, Subfont, read_sfd, subfont_parts};
pub use t1::{CarryUse, DecryptRun, T1Carry, T1Input, T1Output, decrypt_run, write_t1};
pub use tounicode::{GlyphUnicodeMap, SealedGlyphMap, write_tounicode};
pub use ttf::{TtfCmapCache, TtfInput, TtfOutput, write_otf, write_ttf};

pub const ASCENT_CODE: usize = 0;
pub const CAPHEIGHT_CODE: usize = 1;
pub const DESCENT_CODE: usize = 2;
pub const ITALIC_ANGLE_CODE: usize = 3;
pub const STEMV_CODE: usize = 4;
pub const XHEIGHT_CODE: usize = 5;
pub const FONTBBOX1_CODE: usize = 6;
pub const FONTBBOX2_CODE: usize = 7;
pub const FONTBBOX3_CODE: usize = 8;
pub const FONTBBOX4_CODE: usize = 9;
pub(crate) const FONTNAME_CODE: usize = 10;
const GEN_KEY_NUM: usize = XHEIGHT_CODE + 1;
pub const INT_KEYS_NUM: usize = FONTBBOX4_CODE + 1;
pub(crate) const FONT_KEYS_NUM: usize = FONTNAME_CODE + 1;

const PDF_NAMES: [&[u8]; FONT_KEYS_NUM] = [
    b"Ascent", b"CapHeight", b"Descent", b"ItalicAngle", b"StemV", b"XHeight", b"FontBBox", b"", b"", b"", b"FontName",
];
pub(crate) const T1_NAMES: [&[u8]; FONT_KEYS_NUM] = [
    b"Ascender", b"CapHeight", b"Descender", b"ItalicAngle", b"StdVW", b"XHeight", b"FontBBox", b"", b"", b"", b"FontName",
];

pub const FD_FLAGS_NOT_SET_IN_MAPLINE: i32 = -1;
const FD_FLAGS_DEFAULT_EMBED: i32 = 4;
const FD_FLAGS_DEFAULT_NON_EMBED: i32 = 0x22;
const PRINTF_BUF_SIZE: usize = 1024;

pub(crate) fn truncate_message(mut m: Vec<u8>) -> Vec<u8> { m.truncate(PRINTF_BUF_SIZE - 1); m }

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontError {
    pub message: Vec<u8>,
    pub assertion: bool,
    pub exit: bool,
    pub warnings: Vec<Vec<u8>>,
}

impl FontError {
    pub(crate) fn new(msg: &[u8]) -> FontError {
        FontError { message: msg[..msg.len().min(PRINTF_BUF_SIZE - 1)].to_vec(), assertion: false, exit: false, warnings: Vec::new() }
    }
    pub(crate) fn overflow(file: &str, line: u32) -> FontError {
        FontError { message: format!("buffer overflow at file {file}, line {line}").into_bytes(), assertion: false, exit: false, warnings: Vec::new() }
    }
    pub(crate) fn assertion(file: &str, line: u32, func: &str, expr: &str) -> FontError {
        FontError { message: format!("{file}:{line}: {func}: Assertion `{expr}' failed.").into_bytes(), assertion: true, exit: false, warnings: Vec::new() }
    }
    pub(crate) fn xmalloc(size: u64) -> FontError {
        FontError { message: format!("fatal: memory exhausted (xmalloc of {size} bytes).\n").into_bytes(), assertion: false, exit: true, warnings: Vec::new() }
    }
}

impl core::fmt::Display for FontError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result { f.write_str(&String::from_utf8_lossy(&self.message)) }
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct IntParm { pub val: i32, pub set: bool }

pub type FontDims = [IntParm; FONT_KEYS_NUM];
pub fn new_font_dims() -> FontDims { [IntParm::default(); FONT_KEYS_NUM] }

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct CodeSet(pub [u8; 32]);

impl CodeSet {
    pub fn new() -> CodeSet { CodeSet([0; 32]) }
    #[inline] pub fn contains(&self, c: usize) -> bool { self.0[c / 8] & (1 << (c % 8)) != 0 }
    #[inline] pub fn insert(&mut self, c: usize) { self.0[c / 8] |= 1 << (c % 8); }
    pub fn is_empty(&self) -> bool { self.0 == [0; 32] }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GlyphSet { pool: Vec<u8>, items: Vec<(u32, u32)> }

impl GlyphSet {
    pub fn new() -> GlyphSet { GlyphSet { pool: Vec::new(), items: Vec::new() } }
    pub fn len(&self) -> usize { self.items.len() }
    #[inline] pub fn get(&self, i: usize) -> &[u8] { let (o, l) = self.items[i]; &self.pool[o as usize..(o + l) as usize] }
    pub fn position(&self, name: &[u8]) -> Option<usize> { self.search(name).ok() }
    fn search(&self, name: &[u8]) -> Result<usize, usize> {
        let pool = &self.pool;
        self.items.binary_search_by(|&(o, l)| pool[o as usize..(o + l) as usize].cmp(name))
    }
    pub fn insert(&mut self, name: &[u8]) -> bool {
        let Err(at) = self.search(name) else { return false; };
        let o = self.pool.len() as u32;
        self.pool.extend_from_slice(name);
        self.items.insert(at, (o, name.len() as u32));
        true
    }
    pub fn iter(&self) -> impl Iterator<Item = &[u8]> + '_ { (0..self.items.len()).map(move |i| self.get(i)) }
}

#[derive(Clone, Debug)]
pub struct GlyphNames { pool: Vec<u8>, spans: [(u32, u32); 256] }

const NOTDEF_SPAN: (u32, u32) = (u32::MAX, 0);
impl Default for GlyphNames { fn default() -> GlyphNames { GlyphNames::new() } }

impl GlyphNames {
    pub fn new() -> GlyphNames { GlyphNames { pool: Vec::new(), spans: [NOTDEF_SPAN; 256] } }
    #[inline] pub fn is_notdef(&self, code: usize) -> bool { self.spans[code].0 == u32::MAX }
    #[inline] pub fn name(&self, code: usize) -> &[u8] {
        let (o, l) = self.spans[code];
        if o == u32::MAX { b".notdef" } else { &self.pool[o as usize..(o + l) as usize] }
    }
    pub fn set(&mut self, code: usize, name: &[u8]) {
        let o = self.pool.len() as u32;
        self.pool.extend_from_slice(name);
        self.spans[code] = (o, name.len() as u32);
    }
    pub fn clear(&mut self, code: usize) { self.spans[code] = NOTDEF_SPAN; }
    pub(crate) fn copy(&mut self, a: usize, b: usize) {
        self.spans[b] = NOTDEF_SPAN;
        if !self.is_notdef(a) { self.spans[b] = self.spans[a]; }
    }
}

pub fn make_subset_tag(glyphs: &GlyphSet, fontname: &[u8], used: &[[u8; 6]]) -> ([u8; 6], Option<Vec<u8>>) {
    let (tag, warning, _) = make_subset_tag_round(glyphs, fontname, used);
    (tag, warning)
}

pub(crate) fn make_subset_tag_round(glyphs: &GlyphSet, fontname: &[u8], used: &[[u8; 6]]) -> ([u8; 6], Option<Vec<u8>>, i32) {
    let mut j = 0i32;
    loop {
        let mut pms = rstex_pdfio::Md5::new();
        for glyph in glyphs.iter() { pms.update(glyph); pms.update(b" "); }
        pms.update(fontname);
        pms.update(&j.to_le_bytes());
        let d = pms.finish();
        let mut a = [0i32; 6];
        a[0] = d[..13].iter().map(|&x| x as i32).sum();
        for i in 1..6 { a[i] = a[i - 1] - d[i - 1] as i32 + d[(i + 12) % 16] as i32; }
        let tag = core::array::from_fn(|i| (a[i] % 26) as u8 + b'A');
        j += 1;
        if !used.contains(&tag) {
            let warn = (j > 2).then(|| format!("\nmake_subset_tag(): subset-tag collision, resolved in round {j}.\n").into_bytes());
            return (tag, warn, j);
        }
    }
}

pub fn get_char_range(marked: &CodeSet, bc: i32, ec: i32) -> (i32, i32) {
    let (mut first, mut last) = (bc, ec);
    while first <= ec && !marked.contains(first as usize) { first += 1; }
    while last >= bc && !marked.contains(last as usize) { last -= 1; }
    if first > last || !marked.contains(first as usize) { (1, 0) } else { (first, last) }
}

pub fn mark_chars(tx: &mut CodeSet, marked: &CodeSet, first: i32, last: i32) {
    for i in first..=last { if marked.contains(i as usize) { tx.insert(i as usize); } }
}

pub fn mark_reenc_glyphs(names: &GlyphNames, marked: &CodeSet, first: i32, last: i32, gl: &mut GlyphSet) {
    for i in first..=last {
        let c = i as usize;
        if marked.contains(c) && !names.is_notdef(c) { gl.insert(names.name(c)); }
    }
}

pub fn fix_fontmetrics(p: &mut FontDims, ff_name: &[u8]) -> Option<Vec<u8>> {
    if ![FONTBBOX1_CODE, FONTBBOX2_CODE, FONTBBOX3_CODE, FONTBBOX4_CODE].iter().all(|&k| p[k].set) {
        return Some(truncate_message([b"font `", ff_name, b"' doesn't have a BoundingBox"].concat()));
    }
    for (dst, src) in [(ASCENT_CODE, FONTBBOX4_CODE), (DESCENT_CODE, FONTBBOX2_CODE), (CAPHEIGHT_CODE, FONTBBOX4_CODE)] {
        if !p[dst].set { p[dst] = IntParm { val: p[src].val, set: true }; }
    }
    None
}

pub fn write_fontmetrics(d: &FontDims, out: &mut Vec<u8>) {
    let bb = [FONTBBOX1_CODE, FONTBBOX2_CODE, FONTBBOX3_CODE, FONTBBOX4_CODE];
    if bb.iter().all(|&k| d[k].set) {
        out.extend_from_slice(b"/FontBBox [");
        for (n, k) in bb.iter().enumerate() {
            if n > 0 { out.push(b' '); }
            cstr::push_i64(out, d[*k].val as i64);
        }
        out.extend_from_slice(b"]\n");
    }
    for i in 0..GEN_KEY_NUM {
        if d[i].set {
            out.push(b'/'); out.extend_from_slice(PDF_NAMES[i]); out.push(b' ');
            cstr::push_i64(out, d[i].val as i64); out.push(b'\n');
        }
    }
}

pub fn font_descriptor_flags(
    fm_fd_flags: i32, ff_found: bool, ps_name: Option<&[u8]>, tfm_name: &[u8], is_std_t1font: bool,
) -> (i32, Option<Vec<u8>>) {
    const STD_FLAGS: [i32; 14] = [
        35, 262179, 99, 262243, 32, 262176, 96, 262240, 4, 34, 262178, 98, 262242, 4,
    ];
    if fm_fd_flags != FD_FLAGS_NOT_SET_IN_MAPLINE { return (fm_fd_flags, None); }
    if ff_found { return (FD_FLAGS_DEFAULT_EMBED, None); }
    let flags = if is_std_t1font { STD_FLAGS[map::check_std_t1font(ps_name.unwrap_or(b"")) as usize] } else { FD_FLAGS_DEFAULT_NON_EMBED };
    let mut m = [b"No flags specified for non-embedded font `", ps_name.unwrap_or(b"No name given"), b"' (", tfm_name, b") (I'm using "].concat();
    cstr::push_i64(&mut m, flags as i64);
    m.extend_from_slice(b"): fix your map entry.");
    (flags, Some(truncate_message(m)))
}
