//! `writet1.c`: Type 1 fonts (PFA and PFB, whole or subsetted).

use crate::cstr::*;
use crate::{CodeSet, FontDims, FontError, GlyphNames, GlyphSet, make_subset_tag_round};
use crate::{FONTBBOX1_CODE, FONTNAME_CODE, ITALIC_ANGLE_CODE, STEMV_CODE};

type R<T> = Result<T, FontError>;

const WRITET1_C: &str = "../../../texk/web2c/pdftexdir/writet1.c";
const NOTDEF: &[u8] = b".notdef";
const T1_BUF_SIZE: usize = 0x10;
const EEXEC_STR: &[u8; 17] = b"currentfile eexec";
const EEXEC_LEN: i32 = EEXEC_STR.len() as i32;
const NAME_NOTDEF: u32 = u32::MAX;
const CC_STACK_SIZE: usize = 256;
const CS_MARK_DEPTH: u32 = 1000;
const CS_TOKEN_PAIRS: [&[u8]; 8] =
    [b" RD", b"NP", b" -|", b"|", b" RD", b"noaccess put", b" -|", b"noaccess put"];

pub(crate) const STANDARD_GLYPH_NAMES: [&[u8]; 256] = {
    const N: &[u8] = b"";
    [
        N, N, N, N, N, N, N, N, N, N, N, N, N, N, N, N, N, N, N, N, N, N, N, N, N, N, N, N, N, N, N, N,
        b"space", b"exclam", b"quotedbl", b"numbersign", b"dollar", b"percent", b"ampersand", b"quoteright",
        b"parenleft", b"parenright", b"asterisk", b"plus", b"comma", b"hyphen", b"period", b"slash",
        b"zero", b"one", b"two", b"three", b"four", b"five", b"six", b"seven", b"eight", b"nine", b"colon",
        b"semicolon", b"less", b"equal", b"greater", b"question", b"at", b"A", b"B", b"C", b"D", b"E", b"F",
        b"G", b"H", b"I", b"J", b"K", b"L", b"M", b"N", b"O", b"P", b"Q", b"R", b"S", b"T", b"U", b"V", b"W",
        b"X", b"Y", b"Z", b"bracketleft", b"backslash", b"bracketright", b"asciicircum", b"underscore",
        b"quoteleft", b"a", b"b", b"c", b"d", b"e", b"f", b"g", b"h", b"i", b"j", b"k", b"l", b"m", b"n", b"o",
        b"p", b"q", b"r", b"s", b"t", b"u", b"v", b"w", b"x", b"y", b"z", b"braceleft", b"bar", b"braceright",
        b"asciitilde", N, N, N, N, N, N, N, N, N, N, N, N, N, N, N, N, N, N, N, N, N, N, N, N, N, N, N, N, N,
        N, N, N, N, N, b"exclamdown", b"cent", b"sterling", b"fraction", b"yen", b"florin", b"section",
        b"currency", b"quotesingle", b"quotedblleft", b"guillemotleft", b"guilsinglleft", b"guilsinglright",
        b"fi", b"fl", N, b"endash", b"dagger", b"daggerdbl", b"periodcentered", N, b"paragraph", b"bullet",
        b"quotesinglbase", b"quotedblbase", b"quotedblright", b"guillemotright", b"ellipsis", b"perthousand",
        N, b"questiondown", N, b"grave", b"acute", b"circumflex", b"tilde", b"macron", b"breve", b"dotaccent",
        b"dieresis", N, b"ring", b"cedilla", N, b"hungarumlaut", b"ogonek", b"caron", b"emdash", N, N, N, N,
        N, N, N, N, N, N, N, N, N, N, N, N, b"AE", N, b"ordfeminine", N, N, N, N, b"Lslash", b"Oslash", b"OE",
        b"ordmasculine", N, N, N, N, N, b"ae", N, N, N, b"dotlessi", N, N, b"lslash", b"oslash", b"oe",
        b"germandbls", N, N, N, N,
    ]
};

const CS_CALLSUBR: usize = 10;
const CS_RETURN: usize = 11;
const CS_ESCAPE: usize = 12;
const CS_1BYTE_MAX: usize = 32;
const CS_SEAC: usize = CS_1BYTE_MAX + 6;
const CS_DIV: usize = CS_1BYTE_MAX + 12;
const CS_CALLOTHERSUBR: usize = CS_1BYTE_MAX + 16;
const CS_POP: usize = CS_1BYTE_MAX + 17;
const CS_MAX: usize = CS_1BYTE_MAX + 34;

#[derive(Copy, Clone)]
struct CcEntry { nargs: u8, bottom: bool, clear: bool, valid: bool }

const CC_TAB: [CcEntry; CS_MAX] = {
    let mut t = [CcEntry { nargs: 0, bottom: false, clear: false, valid: false }; CS_MAX];
    const SPEC: [(usize, u8, bool, bool); 25] = [
        (1, 2, true, true), (3, 2, true, true), (4, 1, true, true), (5, 2, true, true),
        (6, 1, true, true), (7, 1, true, true), (8, 6, true, true), (9, 0, false, true),
        (CS_CALLSUBR, 1, false, false), (CS_RETURN, 0, false, false), (13, 2, true, true),
        (14, 0, false, true), (21, 2, true, true), (22, 1, true, true), (30, 4, true, true),
        (31, 4, true, true), (CS_1BYTE_MAX, 0, false, true), (CS_1BYTE_MAX + 1, 6, true, true),
        (CS_1BYTE_MAX + 2, 6, true, true), (CS_SEAC, 5, true, true), (CS_1BYTE_MAX + 7, 4, true, true),
        (CS_DIV, 2, false, false), (CS_CALLOTHERSUBR, 0, false, false), (CS_POP, 0, false, false),
        (CS_1BYTE_MAX + 33, 2, true, true),
    ];
    let mut i = 0;
    while i < SPEC.len() {
        let (k, nargs, bottom, clear) = SPEC[i];
        t[k] = CcEntry { nargs, bottom, clear, valid: true };
        i += 1;
    }
    t
};

enum Run { Raw(u8), Blank, Eol, Next }

#[derive(Copy, Clone)]
struct CsEntry { name_off: u32, name_len: u32, data: u32, len: u16, cslen: u16, used: bool, valid: bool }

const CS_EMPTY: CsEntry = CsEntry { name_off: 0, name_len: 0, data: 0, len: 0, cslen: 0, used: false, valid: false };

/// The C statics that outlive one font.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct T1Carry {
    last_arg_other_subr3: i64,
    cc_stack: [i64; CC_STACK_SIZE],
    stack_ptr: usize,
    fontname_offset: i64,
}

impl Default for T1Carry {
    fn default() -> T1Carry {
        T1Carry { last_arg_other_subr3: 3, cc_stack: [0; CC_STACK_SIZE], stack_ptr: 0, fontname_offset: 0 }
    }
}

/// How a font used [`T1Carry`], for caching [`write_t1`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CarryUse {
    pub reusable: bool,
    pub last_arg_in: Option<i64>,
    pub last_arg_out: Option<i64>,
    pub fontname_offset: Option<i64>,
    pub stack_ptr: usize,
    pub cc: Vec<i64>,
    pub last_arg_used: bool,
    pub cc_in: Vec<u16>,
}

impl T1Carry {
    pub fn fits(&self, u: &CarryUse) -> bool {
        self.stack_ptr == 0 && u.reusable && u.last_arg_in.is_none_or(|v| v == self.last_arg_other_subr3)
            && u.stack_ptr <= CC_STACK_SIZE && u.cc.len() <= CC_STACK_SIZE
    }

    pub fn fits_exact(&self, u: &CarryUse) -> bool {
        self.stack_ptr == 0 && u.reusable && (!u.last_arg_used || u.last_arg_in.is_none_or(|v| v == self.last_arg_other_subr3))
            && u.stack_ptr <= CC_STACK_SIZE && u.cc.len() <= CC_STACK_SIZE
    }

    pub fn rebase(&self, u: &mut CarryUse) {
        let found = self.last_arg_other_subr3;
        if u.last_arg_in.is_some() { u.last_arg_in = Some(found); }
        for &i in &u.cc_in { if let Some(c) = u.cc.get_mut(i as usize) { *c = found; } }
    }

    pub fn apply(&mut self, u: &CarryUse) {
        if let Some(v) = u.last_arg_out { self.last_arg_other_subr3 = v; }
        if let Some(v) = u.fontname_offset { self.fontname_offset = v; }
        self.stack_ptr = u.stack_ptr;
        self.cc_stack[..u.cc.len()].copy_from_slice(&u.cc);
    }
}

pub struct T1Input<'a> {
    pub font: &'a [u8],
    pub subsetted: bool,
    pub all_glyphs: bool,
    pub slant: i64,
    pub extend: i64,
    pub fontname: &'a [u8],
    pub tx_codes: Option<&'a CodeSet>,
    pub used_tags: &'a [[u8; 6]],
    pub decrypt: DecryptRun,
}

pub type DecryptRun = fn(src: &[u8], dst: &mut [u8], r: u16) -> u16;

pub struct T1Output {
    pub length1: i32,
    pub length2: i32,
    pub length3: i32,
    pub fontname: Vec<u8>,
    pub subset_tag: Option<[u8; 6]>,
    pub builtin_glyph_names: Option<GlyphNames>,
    pub warnings: Vec<Vec<u8>>,
    pub carry_use: CarryUse,
}

struct T1<'a> {
    inp: &'a T1Input<'a>,
    dims: &'a mut FontDims,
    gl: &'a mut GlyphSet,
    carry: &'a mut T1Carry,
    out: &'a mut Vec<u8>,
    base: usize,
    pos: usize,
    eof: bool,
    line: Vec<u8>,
    lp: usize,
    fontname: Vec<u8>,
    subset_tag: Option<[u8; 6]>,
    warnings: Vec<Vec<u8>>,
    t1_length1: i32,
    t1_length2: i32,
    t1_save_offset: i32,
    t1_dr: u16,
    t1_er: u16,
    t1_cslen: u16,
    t1_len_iv: i16,
    cs_start: usize,
    t1_pfa: bool,
    t1_cs: bool,
    t1_scan: bool,
    t1_eexec_encrypt: bool,
    t1_synthetic: bool,
    t1_in_eexec: i32,
    t1_block_length: i64,
    last_hexbyte: u8,
    enc_standard: bool,
    arena: Vec<u8>,
    cs_tab: Vec<CsEntry>,
    cs_notdef: Option<usize>,
    cs_index: Vec<u32>,
    cs_dict_start: Vec<u8>,
    cs_dict_end: Vec<u8>,
    cs_count: i32,
    cs_size: i32,
    cs_size_pos: usize,
    subr_tab: Vec<CsEntry>,
    subr_tab_null: bool,
    subr_array_start: Vec<u8>,
    subr_array_end: Vec<u8>,
    subr_max: i32,
    subr_size: i32,
    subr_size_pos: usize,
    cs_token_pair: Option<usize>,
    use_clean: bool,
    use_last_arg_in: Option<i64>,
    use_last_arg_out: Option<i64>,
    use_fontname_offset: Option<i64>,
    use_cc_hi: usize,
    use_last_arg_used: bool,
    found: [bool; CC_STACK_SIZE],
}

pub fn write_t1(inp: &T1Input<'_>, dims: &mut FontDims, gl: &mut GlyphSet, carry: &mut T1Carry, out: &mut Vec<u8>) -> R<T1Output> {
    let base = out.len();
    out.reserve(if inp.subsetted { inp.font.len() / 2 } else { inp.font.len() });
    let carry_clean = carry.stack_ptr == 0;
    let mut t = T1 {
        inp, dims, gl, carry, out, base, pos: 0, eof: false, line: vec![0; 4096], lp: 0,
        fontname: inp.fontname.to_vec(), subset_tag: None, warnings: Vec::new(),
        t1_length1: 0, t1_length2: 0, t1_save_offset: 0, t1_dr: 55665, t1_er: 55665,
        t1_cslen: 0, t1_len_iv: 4, cs_start: 0, t1_pfa: false, t1_cs: false, t1_scan: true,
        t1_eexec_encrypt: false, t1_synthetic: false, t1_in_eexec: 0, t1_block_length: 0,
        last_hexbyte: 0, enc_standard: false, arena: Vec::with_capacity(inp.font.len()),
        cs_tab: Vec::new(), cs_notdef: None, cs_index: Vec::new(), cs_dict_start: Vec::new(),
        cs_dict_end: Vec::new(), cs_count: 0, cs_size: 0, cs_size_pos: 0, subr_tab: Vec::new(),
        subr_tab_null: true, subr_array_start: Vec::new(), subr_array_end: Vec::new(),
        subr_max: 0, subr_size: 0, subr_size_pos: 0, cs_token_pair: None,
        use_clean: carry_clean, use_last_arg_in: None, use_last_arg_out: None,
        use_fontname_offset: None, use_cc_hi: 0, use_last_arg_used: false, found: [false; CC_STACK_SIZE],
    };
    t.t1_check_pfa();
    match t.run() {
        Ok(builtin) => Ok(T1Output {
            length1: t.t1_length1, length2: t.t1_length2, length3: 0,
            fontname: t.fontname, subset_tag: t.subset_tag, builtin_glyph_names: builtin, warnings: t.warnings,
            carry_use: CarryUse {
                reusable: t.use_clean && (t.use_fontname_offset.is_some() || !inp.subsetted),
                last_arg_in: t.use_last_arg_in, last_arg_out: t.use_last_arg_out,
                fontname_offset: t.use_fontname_offset, stack_ptr: t.carry.stack_ptr,
                cc: t.carry.cc_stack[..t.use_cc_hi].to_vec(), last_arg_used: t.use_last_arg_used,
                cc_in: (0..t.use_cc_hi).filter(|&i| t.found[i]).map(|i| i as u16).collect(),
            },
        }),
        Err(mut e) => { e.warnings = t.warnings; Err(e) }
    }
}

fn fail(msg: &[u8]) -> FontError { FontError::new(msg) }

#[inline]
fn cdecrypt(cipher: u8, cr: &mut u16) -> u8 {
    let plain = cipher ^ (*cr >> 8) as u8;
    *cr = (cipher as u32).wrapping_add(*cr as u32).wrapping_mul(52845).wrapping_add(22719) as u16;
    plain
}

pub fn decrypt_run(src: &[u8], dst: &mut [u8], mut r: u16) -> u16 {
    for (d, &cipher) in dst.iter_mut().zip(src) {
        *d = cipher ^ (r >> 8) as u8;
        r = (cipher as u32).wrapping_add(r as u32).wrapping_mul(52845).wrapping_add(22719) as u16;
    }
    r
}

#[inline]
fn cencrypt(plain: u8, cr: &mut u16) -> u8 {
    let cipher = plain ^ (*cr >> 8) as u8;
    *cr = (cipher as u32).wrapping_add(*cr as u32).wrapping_mul(52845).wrapping_add(22719) as u16;
    cipher
}

#[inline(always)]
fn put_raw(out: &mut Vec<u8>, encrypt: bool, er_ref: &mut u16, s: &[u8]) {
    if encrypt {
        let mut er = *er_ref;
        out.extend(s.iter().map(|&plain| {
            let cipher = plain ^ (er >> 8) as u8;
            er = (cipher as u32).wrapping_add(er as u32).wrapping_mul(52845).wrapping_add(22719) as u16;
            cipher
        }));
        *er_ref = er;
    } else {
        out.extend_from_slice(s);
    }
}

#[inline]
fn cs_hash(name: &[u8]) -> u64 {
    let mut h: u64 = 0;
    for &b in name { h = (h.rotate_left(5) ^ b as u64).wrapping_mul(0x517c_c1b7_2722_0a95); }
    h
}

fn hexval(c: u8) -> i32 {
    match c {
        b'A'..=b'F' => (c - b'A') as i32 + 10,
        b'a'..=b'f' => (c - b'a') as i32 + 10,
        b'0'..=b'9' => (c - b'0') as i32,
        _ => -1,
    }
}

fn msg_i64(before: &[u8], v: i64, after: &[u8]) -> Vec<u8> {
    let mut m = before.to_vec();
    push_i64(&mut m, v);
    m.extend_from_slice(after);
    m
}

impl T1<'_> {
    fn run(&mut self) -> R<Option<GlyphNames>> {
        if !self.inp.subsetted { self.t1_include()?; return Ok(None); }
        let builtin = self.t1_subset_ascii_part()?;
        self.t1_start_eexec()?;
        self.cs_init();
        self.t1_read_subrs()?;
        self.t1_subset_charstrings()?;
        self.t1_subset_end()?;
        Ok(Some(builtin))
    }

    fn warn(&mut self, msg: Vec<u8>) { self.warnings.push(crate::truncate_message(msg)); }

    #[inline]
    fn offset(&self) -> i32 { (self.out.len() - self.base) as i32 }

    #[inline]
    fn t1_getchar(&mut self) -> i32 {
        match self.inp.font.get(self.pos) {
            Some(&c) => { self.pos += 1; c as i32 }
            None => { self.eof = true; -1 }
        }
    }

    fn t1_check_pfa(&mut self) {
        match self.inp.font.first() {
            Some(&c) => self.t1_pfa = c != 128,
            None => { self.eof = true; self.t1_pfa = true; }
        }
    }

    #[inline]
    fn t1_getbyte(&mut self) -> R<i32> {
        let mut c = self.t1_getchar();
        if self.t1_pfa { return Ok(c); }
        if self.t1_block_length == 0 {
            if c != 128 { return Err(fail(b"invalid marker")); }
            c = self.t1_getchar();
            if c == 3 {
                while !self.eof { self.t1_getchar(); }
                return Ok(-1);
            }
            let b0 = (self.t1_getchar() & 0xff) as i64;
            let b1 = (self.t1_getchar() & 0xff) as i64;
            let b2 = (self.t1_getchar() & 0xff) as i64;
            let b3 = (self.t1_getchar() & 0xff) << 24;
            self.t1_block_length = b0 | (b1 << 8) | (b2 << 16) | b3 as i64;
            c = self.t1_getchar();
        }
        self.t1_block_length -= 1;
        Ok(c)
    }

    #[inline]
    fn edecrypt(&mut self, mut cipher: u8) -> R<u8> {
        if self.t1_pfa {
            while cipher == 10 || cipher == 13 { cipher = self.t1_getbyte()? as u8; }
            let lo = self.t1_getbyte()? as u8;
            cipher = ((hexval(cipher) << 4) + hexval(lo)) as u8;
            self.last_hexbyte = cipher;
        }
        Ok(cdecrypt(cipher, &mut self.t1_dr))
    }

    #[inline]
    fn alloc_line(&mut self, n: i64) -> R<()> {
        let want = self.lp as i64 + n;
        if want as u32 as usize > self.line.len() {
            let limit = (self.line.len().max(T1_BUF_SIZE) * 2).max(want as usize);
            if limit > i32::MAX as usize { return Err(fail(b"t1_line_array exceeds size limit")); }
            self.line.resize(limit, 0);
        }
        Ok(())
    }

    #[inline] fn prefix(&self, s: &[u8]) -> bool { str_prefix(&self.line, 0, s) }
    #[inline] fn suffix(&self, s: &[u8]) -> bool { str_suffix(&self.line, 0, self.lp, s) }
    #[inline] fn t1_charstrings(&self) -> bool { strstr(&self.line, 0, b"/CharStrings").is_some() }
    #[inline] fn t1_subrs(&self) -> bool { self.prefix(b"/Subrs") }
    #[inline] fn t1_end_eexec(&self) -> bool { self.suffix(b"mark currentfile closefile") }

    fn eol(&mut self, s: usize) -> usize {
        let mut p = s + strlen(&self.line, s);
        if p - s > 1 && self.line[p - 1] != 10 {
            if p + 2 > self.line.len() { self.line.resize(p + 2, 0); }
            self.line[p] = 10;
            p += 1;
            self.line[p] = 0;
        }
        p
    }

    fn fail_line(&self, before: &[u8], after: &[u8]) -> FontError {
        let mut l = cstr(&self.line, 0);
        if l.last() == Some(&10) { l = &l[..l.len() - 1]; }
        let mut m = before.to_vec();
        m.extend_from_slice(l);
        m.extend_from_slice(after);
        FontError::new(&m)
    }

    fn t1_scan_num(&self, mut p: usize) -> R<(f32, usize)> {
        if at(&self.line, p) == b' ' { p += 1; }
        let f = Scan::new(&self.line, p).float().ok_or_else(|| self.fail_line(b"a number expected: `", b"'"))?;
        let mut r = p;
        while matches!(at(&self.line, r), b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-') { r += 1; }
        Ok((f, r))
    }

    #[inline(always)]
    fn getline_run<const EEXEC: bool>(&mut self, mut cipher: u8, eexec_scan: &mut i32) -> Run {
        let font = self.inp.font;
        let watch = self.t1_cs && self.t1_cslen == 0;
        let (mut pos, mut bl, mut dr, mut lp, mut scan) = (self.pos, self.t1_block_length, self.t1_dr, self.lp, *eexec_scan);
        let line = &mut self.line[..];
        let run = loop {
            if lp >= line.len() { break Run::Raw(cipher); }
            let mut c = if EEXEC { cdecrypt(cipher, &mut dr) } else { cipher };
            if c == 9 { c = 32; } else if c == 13 { c = 10; }
            if c != 32 || (lp > 0 && line[lp - 1] != 32) { line[lp] = c; lp += 1; }
            if !EEXEC && (0..EEXEC_LEN).contains(&scan) {
                scan = if line[scan as usize] == EEXEC_STR[scan as usize] { scan + 1 } else { -1 };
            }
            if c == 10 { break Run::Eol; }
            if watch && lp > 4 && line[lp - 1] == b' ' && (&line[lp - 4..lp] == b" RD " || &line[lp - 4..lp] == b" -| ") {
                break Run::Blank;
            }
            if bl > 0 && pos < font.len() {
                cipher = font[pos]; pos += 1; bl -= 1;
            } else {
                break Run::Next;
            }
        };
        (self.pos, self.t1_block_length, self.t1_dr, self.lp, *eexec_scan) = (pos, bl, dr, lp, scan);
        run
    }

    fn t1_getline(&mut self) -> R<()> {
        loop {
            if self.eof { return Err(fail(b"unexpected end of file")); }
            self.lp = 0;
            self.alloc_line(1)?;
            self.t1_cslen = 0;
            let mut eexec_scan: i32 = 0;
            let mut c = self.t1_getbyte()?;
            if c == -1 { return Ok(()); }
            while !self.eof {
                let mut stored = false;
                if !self.t1_pfa && self.t1_in_eexec <= 1 {
                    let run = if self.t1_in_eexec == 1 {
                        self.getline_run::<true>(c as u8, &mut eexec_scan)
                    } else {
                        self.getline_run::<false>(c as u8, &mut eexec_scan)
                    };
                    match run {
                        Run::Eol => break,
                        Run::Blank => stored = true,
                        Run::Next => { c = self.t1_getbyte()?; continue; }
                        Run::Raw(b) => c = b as i32,
                    }
                }
                if !stored {
                    if self.t1_in_eexec == 1 {
                        c = if self.t1_pfa { self.edecrypt(c as u8)? } else { cdecrypt(c as u8, &mut self.t1_dr) } as i32;
                    }
                    if self.lp >= self.line.len() { self.alloc_line(1)?; }
                    if c == 9 { c = 32; }
                    if c == 13 || c == -1 { c = 10; }
                    if c != 32 || (self.lp > 0 && self.line[self.lp - 1] != 32) {
                        self.line[self.lp] = c as u8;
                        self.lp += 1;
                    }
                    if self.t1_in_eexec == 0 && (0..EEXEC_LEN).contains(&eexec_scan) {
                        eexec_scan = if self.line[eexec_scan as usize] == EEXEC_STR[eexec_scan as usize] { eexec_scan + 1 } else { -1 };
                    }
                    if c == 10 || (self.t1_pfa && eexec_scan == EEXEC_LEN && c == 32) { break; }
                }
                if self.t1_cs && self.t1_cslen == 0 && self.lp > 4 && self.line[self.lp - 1] == b' '
                    && (self.suffix(b" RD ") || self.suffix(b" -| "))
                {
                    let mut p = self.lp as isize - 5;
                    while p >= 0 && self.line[p as usize] != b' ' { p -= 1; }
                    if p < 0 { return Err(self.fail_line(b"a number expected: `", b"'")); }
                    let mut l = ftoi(self.t1_scan_num(p as usize + 1)?.0);
                    self.t1_cslen = l as u16;
                    self.cs_start = self.lp;
                    self.alloc_line(l as i64)?;
                    if !self.t1_pfa && l > 0 && (l as i64) <= self.t1_block_length && self.pos + l as usize <= self.inp.font.len() {
                        let n = l as usize;
                        self.t1_dr = (self.inp.decrypt)(&self.inp.font[self.pos..self.pos + n], &mut self.line[self.lp..self.lp + n], self.t1_dr);
                        self.pos += n;
                        self.t1_block_length -= l as i64;
                        self.lp += n;
                        l = 0;
                    }
                    while l > 0 {
                        l -= 1;
                        let b = self.t1_getbyte()? as u8;
                        self.line[self.lp] = self.edecrypt(b)?;
                        self.lp += 1;
                    }
                }
                if self.t1_block_length > 0 && !self.t1_pfa
                    && let Some(&b) = self.inp.font.get(self.pos)
                {
                    self.pos += 1; self.t1_block_length -= 1; c = b as i32; continue;
                }
                c = self.t1_getbyte()?;
            }
            self.alloc_line(2)?;
            if self.lp > 1 && self.line[self.lp - 1] != 10 { self.line[self.lp] = 10; self.lp += 1; }
            if self.lp > 2 && self.line[self.lp - 2] == 32 { self.line[self.lp - 2] = 10; self.lp -= 1; }
            self.line[self.lp] = 0;
            if self.lp < 2 { continue; }
            if eexec_scan == EEXEC_LEN { self.t1_in_eexec = 1; }
            return Ok(());
        }
    }

    #[inline]
    fn t1_put_bytes(&mut self, s: &[u8]) { put_raw(self.out, self.t1_eexec_encrypt, &mut self.t1_er, s); }

    fn t1_putline(&mut self) {
        if self.lp > 1 { put_raw(self.out, self.t1_eexec_encrypt, &mut self.t1_er, &self.line[..self.lp]); }
    }

    fn t1_puts(&mut self, s: &[u8]) { if s.len() > 1 { self.t1_put_bytes(s); } }

    fn t1_check_block_len(&mut self, decrypt: bool) -> R<()> {
        if self.t1_block_length == 0 { return Ok(()); }
        let mut c = self.t1_getbyte()?;
        if decrypt { c = self.edecrypt(c as u8)? as i32; }
        let l = self.t1_block_length as i32;
        if !(l == 0 && (c == 10 || c == 13)) {
            return Err(FontError::new(&msg_i64(b"", l as i64 + 1, b" bytes more than expected")));
        }
        Ok(())
    }

    fn t1_start_eexec(&mut self) -> R<()> {
        self.t1_length1 = self.offset() - self.t1_save_offset;
        self.t1_save_offset = self.offset();
        if !self.t1_pfa { self.t1_check_block_len(false)?; }
        self.lp = 0;
        self.alloc_line(4)?;
        for _ in 0..4 {
            let b = self.t1_getbyte()? as u8;
            self.edecrypt(b)?;
            self.line[self.lp] = 0;
            self.lp += 1;
        }
        self.t1_eexec_encrypt = true;
        self.t1_putline();
        Ok(())
    }

    fn t1_stop_eexec(&mut self) -> R<()> {
        self.t1_length2 = self.offset() - self.t1_save_offset;
        self.t1_save_offset = self.offset();
        self.t1_eexec_encrypt = false;
        if !self.t1_pfa {
            self.t1_check_block_len(true)?;
        } else {
            let b = self.t1_getbyte()? as u8;
            let c = self.edecrypt(b)?;
            if !(c == 10 || c == 13) {
                if self.last_hexbyte == 0 { self.t1_puts(b"00"); }
                else { return Err(fail(b"unexpected data after eexec")); }
            }
        }
        self.t1_cs = false;
        self.t1_in_eexec = 2;
        Ok(())
    }

    fn t1_modify_fm(&mut self) -> R<()> {
        let mut p = strchr(&self.line, 0, b'[').or_else(|| strchr(&self.line, 0, b'{'))
            .ok_or_else(|| self.fail_line(b"FontMatrix: an array expected: `", b"'"))?;
        let c = self.line[p];
        p += 1;
        let mut r: Vec<u8> = self.line[..p].to_vec();
        let mut a = [0f32; 6];
        for v in a.iter_mut() { let (f, q) = self.t1_scan_num(p)?; *v = f; p = q; }
        if self.inp.slant != 0 {
            let s = self.inp.slant as f64 * 1E-3;
            for i in [0, 2, 4] { a[i] = (a[i] as f64 + a[i + 1] as f64 * s) as f32; }
        }
        if self.inp.extend != 0 {
            let e = self.inp.extend as f64 * 1E-3;
            for i in [0, 2, 4] { a[i] = (a[i] as f64 * e) as f32; }
        }
        for v in a { push_g(&mut r, v as f64); r.push(b' '); }
        let close = if c == b'[' { b']' } else { b'}' };
        while at(&self.line, p) != close && at(&self.line, p) != 0 { p += 1; }
        if at(&self.line, p) == 0 {
            let mut before = b"FontMatrix: cannot find the corresponding character to '".to_vec();
            before.push(c);
            before.extend_from_slice(b"': `");
            return Err(self.fail_line(&before, b"'"));
        }
        r.extend_from_slice(cstr(&self.line, p));
        self.set_line(&r);
        self.lp = self.eol(0);
        Ok(())
    }

    fn set_line(&mut self, s: &[u8]) {
        if s.len() + 3 > self.line.len() { self.line.resize(s.len() + 3, 0); }
        self.line[..s.len()].copy_from_slice(s);
        self.line[s.len()] = 0;
    }

    fn t1_modify_italic(&mut self) -> R<()> {
        if self.inp.slant == 0 { return Ok(()); }
        let p = strchr(&self.line, 0, b' ').ok_or_else(|| self.fail_line(b"a number expected: `", b"'"))?;
        let mut b: Vec<u8> = self.line[..p + 1].to_vec();
        let (f, r) = self.t1_scan_num(p + 1)?;
        let a = (f as f64 - atan(self.inp.slant as f64 * 1E-3) * (180.0 / core::f64::consts::PI)) as f32;
        push_g(&mut b, a as f64);
        b.extend_from_slice(cstr(&self.line, r));
        self.set_line(&b);
        self.lp = self.eol(0);
        self.dims[ITALIC_ANGLE_CODE].val = zround(a as f64) as i32;
        self.dims[ITALIC_ANGLE_CODE].set = true;
        Ok(())
    }

    fn t1_scan_keys(&mut self) -> R<()> {
        if self.inp.extend != 0 || self.inp.slant != 0 {
            if self.prefix(b"/FontMatrix") { return self.t1_modify_fm(); }
            if self.prefix(b"/ItalicAngle") { return self.t1_modify_italic(); }
        }
        if self.prefix(b"/FontType") {
            let i = ftoi(self.t1_scan_num(9)?.0);
            if i != 1 { return Err(FontError::new(&msg_i64(b"Type", i as i64, b" fonts unsupported by pdfTeX"))); }
            return Ok(());
        }
        let Some(k) = (0..crate::FONT_KEYS_NUM).find(|&k| !crate::T1_NAMES[k].is_empty() && str_prefix(&self.line, 1, crate::T1_NAMES[k])) else {
            return Ok(());
        };
        let mut p = crate::T1_NAMES[k].len() + 1;
        if at(&self.line, p) == b' ' { p += 1; }
        if k == FONTNAME_CODE {
            if at(&self.line, p) != b'/' { return Err(self.fail_line(b"a name expected: `", b"'")); }
            p += 1;
            let r = p;
            let mut q = p;
            while q < self.line.len() && self.line[q] != b' ' && self.line[q] != 10 { q += 1; }
            let mut name = cstr(&self.line[..q], p).to_vec();
            if self.inp.slant != 0 { name.extend_from_slice(b"-Slant_"); push_i64(&mut name, self.inp.slant as i32 as i64); }
            if self.inp.extend != 0 { name.extend_from_slice(b"-Extend_"); push_i64(&mut name, self.inp.extend as i32 as i64); }
            self.fontname = name;
            if self.inp.subsetted {
                self.carry.fontname_offset = self.offset() as i64 + r as i64;
                self.use_fontname_offset = Some(self.carry.fontname_offset);
                let tail = cstr(&self.line, q).to_vec();
                let mut l = self.line[..r].to_vec();
                l.extend_from_slice(b"ABCDEF+");
                l.extend_from_slice(&self.fontname);
                l.extend_from_slice(&tail);
                self.set_line(&l);
                self.lp = self.eol(r);
            }
            return Ok(());
        }
        if (k == STEMV_CODE || k == FONTBBOX1_CODE) && matches!(at(&self.line, p), b'[' | b'{') { p += 1; }
        if k == FONTBBOX1_CODE {
            for i in 0..4 {
                let (f, r) = self.t1_scan_num(p)?;
                self.dims[k + i].val = ftoi(f);
                self.dims[k + i].set = true;
                p = r;
            }
            return Ok(());
        }
        let (f, _) = self.t1_scan_num(p)?;
        self.dims[k].val = ftoi(f);
        self.dims[k].set = true;
        Ok(())
    }

    fn t1_scan_param(&mut self) -> R<()> {
        if !self.t1_scan || at(&self.line, 0) != b'/' { return Ok(()); }
        if self.prefix(b"/lenIV") {
            self.t1_len_iv = ftoi(self.t1_scan_num(6)?.0) as i16;
            if self.t1_len_iv < 0 { return Err(fail(b"negative value of lenIV is not supported")); }
            return Ok(());
        }
        self.t1_scan_keys()
    }

    fn t1_builtin_enc(&mut self) -> R<GlyphNames> {
        let mut names = GlyphNames::new();
        if self.suffix(b"def") {
            if let Some((a, b)) = Scan::new(&self.line, 9).word(255) {
                if &self.line[a..b] == b"StandardEncoding" {
                    self.enc_standard = true;
                    for (i, n) in STANDARD_GLYPH_NAMES.iter().enumerate() {
                        if !n.is_empty() { names.set(i, n); }
                    }
                    return Ok(names);
                }
                let mut m = b"cannot subset font (unknown predefined encoding `".to_vec();
                m.extend_from_slice(cstr(&self.line[..b], a));
                m.extend_from_slice(b"')");
                return Err(FontError::new(&m));
            }
            return Err(FontError::new(b"cannot subset font (unknown predefined encoding `')"));
        }
        self.enc_standard = false;
        if self.prefix(b"/Encoding [") || self.prefix(b"/Encoding[") {
            let mut counter = 0;
            let mut r = strchr(&self.line, 0, b'[').expect("the prefix has one") + 1;
            if at(&self.line, r) == b' ' { r += 1; }
            loop {
                while at(&self.line, r) == b'/' {
                    r += 1;
                    let start = r;
                    while r < self.line.len() && !matches!(at(&self.line, r), 32 | 10 | b']' | b'/') { r += 1; }
                    let name = cstr(&self.line[..r], start);
                    let (is_notdef, name_end) = (name == NOTDEF, start + name.len());
                    if at(&self.line, r) == b' ' { r += 1; }
                    if counter > 255 { return Err(fail(b"encoding vector contains more than 256 names")); }
                    if !is_notdef { names.set(counter, &self.line[start..name_end]); }
                    counter += 1;
                }
                if !matches!(at(&self.line, r), 10 | b'%') {
                    if str_prefix(&self.line, r, b"] def") || str_prefix(&self.line, r, b"] readonly def") { break; }
                    return Err(self.fail_line(b"a name or `] def' or `] readonly def' expected: `", b"'"));
                }
                self.t1_getline()?;
                r = 0;
            }
            return Ok(names);
        }
        let mut p = strchr(&self.line, 0, 10).ok_or_else(|| fail(b"unexpected end of file"))?;
        loop {
            if at(&self.line, p) == 10 { self.t1_getline()?; p = 0; }
            let dup1 = {
                let mut sc = Scan::new(&self.line, p);
                if sc.lit(b"dup ") { sc.int(0, usize::MAX).and_then(|i| sc.word(255).map(|w| (i as i32, w))) } else { None }
            };
            if let Some((i, word)) = dup1 && at(&self.line, word.0) == b'/' && (0..256).contains(&i) {
                let name = cstr(&self.line[..word.1], word.0 + 1);
                if name != NOTDEF { names.set(i as usize, &self.line[word.0 + 1..word.0 + 1 + name.len()]); }
                p = strstr(&self.line, p, b" put").ok_or_else(|| fail(b"invalid pfb, no put found in dup"))? + 4;
                if at(&self.line, p) == b' ' { p += 1; }
                continue;
            }
            let dup2 = {
                let mut sc = Scan::new(&self.line, p);
                if sc.lit(b"dup dup ") {
                    sc.int(0, usize::MAX).filter(|_| sc.lit(b" exch ")).and_then(|b| sc.int(0, usize::MAX).map(|a| (b as i32, a as i32)))
                } else { None }
            };
            if let Some((b, a)) = dup2 && (0..256).contains(&a) && (0..256).contains(&b) {
                names.copy(a as usize, b as usize);
                p = strstr(&self.line, p, b" get put").ok_or_else(|| fail(b"invalid pfb, no get put found in dup dup"))? + 8;
                if at(&self.line, p) == b' ' { p += 1; }
                continue;
            }
            let dup3 = {
                let mut sc = Scan::new(&self.line, p);
                if sc.lit(b"dup dup ") {
                    sc.int(0, usize::MAX).filter(|_| sc.lit(b" "))
                        .and_then(|a| sc.int(0, usize::MAX).filter(|_| sc.lit(b" getinterval "))
                            .and_then(|c| sc.int(0, usize::MAX).map(|b| (a as i32, c as i32, b as i32))))
                } else { None }
            };
            if let Some((a, c, b)) = dup3 && (0..256).contains(&a) && (0..256).contains(&b) && (0..256).contains(&c) {
                for i in 0..c {
                    if a + i < 256 && b + i < 256 { names.copy((a + i) as usize, (b + i) as usize); }
                }
                p = strstr(&self.line, p, b" putinterval").ok_or_else(|| fail(b"invalid pfb, no putinterval found in dup dup"))? + 12;
                if at(&self.line, p) == b' ' { p += 1; }
                continue;
            }
            if (p == 0 || at(&self.line, p - 1) == b' ') && cstr(&self.line, p) == b"def\n" { return Ok(names); }
            while p < self.line.len() && !matches!(at(&self.line, p), b' ' | 10) { p += 1; }
            if p >= self.line.len() { return Err(fail(b"unexpected end of file")); }
            if at(&self.line, p) == b' ' { p += 1; }
        }
    }

    fn t1_include(&mut self) -> R<()> {
        loop { self.t1_getline()?; self.t1_scan_param()?; self.t1_putline(); if self.t1_in_eexec != 0 { break; } }
        self.t1_start_eexec()?;
        loop { self.t1_getline()?; self.t1_scan_param()?; self.t1_putline(); if self.t1_charstrings() || self.t1_subrs() { break; } }
        self.t1_cs = true;
        loop { self.t1_getline()?; self.t1_putline(); if self.t1_end_eexec() { break; } }
        self.t1_stop_eexec()
    }

    #[inline]
    fn check_subr(&self, subr: i64) -> R<()> {
        if subr >= self.subr_size as i64 || subr < 0 {
            return Err(FontError::new(&msg_i64(b"Subrs array: entry index out of range (", subr as i32 as i64, b")")));
        }
        Ok(())
    }

    fn check_cs_token_pair(&self, data: usize, end: usize) -> Option<usize> {
        let d = &self.arena;
        (0..CS_TOKEN_PAIRS.len() - 1).find(|&i| d[data..end].starts_with(CS_TOKEN_PAIRS[i]) && str_suffix(d, data, end, CS_TOKEN_PAIRS[i + 1]))
    }

    fn cs_store(&mut self, is_subr: bool) -> R<()> {
        let mut p = 0;
        while p < self.line.len() && self.line[p] != b' ' { p += 1; }
        let mut slot = 0;
        if is_subr {
            let subr = ftoi(self.t1_scan_num(p + 1)?.0);
            self.check_subr(subr as i64)?;
            slot = subr as usize;
        } else if self.cs_tab.len() as i64 + 1 > self.cs_size as i64 {
            return Err(FontError::new(&msg_i64(b"CharStrings dict: more entries than dict size (", self.cs_size as i64, b")")));
        }
        let mut e = CS_EMPTY;
        if !is_subr {
            let name = cstr(&self.line[..p], 1);
            if name == NOTDEF {
                e.name_off = NAME_NOTDEF;
            } else {
                e.name_off = self.arena.len() as u32;
                e.name_len = name.len() as u32;
                let len = name.len();
                self.arena.extend_from_slice(&self.line[1..1 + len]);
            }
        }
        let (a, b) = (self.cs_start - 4, self.cs_start + self.t1_cslen as usize);
        if b > self.line.len() { return Err(fail(b"unexpected end of file")); }
        let data = self.arena.len();
        self.arena.extend_from_slice(&self.line[a..b]);
        let mut q = b;
        while q < self.line.len() && self.line[q] != 10 { q += 1; }
        self.arena.extend_from_slice(&self.line[b..q.min(self.line.len())]);
        self.arena.push(10);
        let end = self.arena.len();
        if is_subr && self.cs_token_pair.is_none() { self.cs_token_pair = self.check_cs_token_pair(data, end); }
        (e.data, e.len, e.cslen, e.valid, e.used) = (data as u32, (end - data) as u16, self.t1_cslen, true, false);
        if is_subr {
            e.used = self.subr_tab[slot].used;
            self.subr_tab[slot] = e;
        } else {
            self.cs_tab.push(e);
        }
        Ok(())
    }

    #[inline]
    fn name_of(&self, e: &CsEntry) -> &[u8] {
        if e.name_off == NAME_NOTDEF { NOTDEF } else { &self.arena[e.name_off as usize..(e.name_off + e.name_len) as usize] }
    }

    fn cs_lookup(&mut self, name: &[u8]) -> Option<usize> {
        let n = self.cs_tab.len();
        if n < 32 { return (0..n).find(|&i| self.name_of(&self.cs_tab[i]) == name); }
        if self.cs_index.is_empty() {
            let mask = (2 * n).next_power_of_two() - 1;
            let mut slots = vec![0u32; mask + 1];
            for i in 0..n {
                let key = self.name_of(&self.cs_tab[i]);
                let mut h = cs_hash(key) as usize & mask;
                loop {
                    let v = slots[h];
                    if v == 0 { slots[h] = i as u32 + 1; break; }
                    if self.name_of(&self.cs_tab[v as usize - 1]) == key { break; }
                    h = (h + 1) & mask;
                }
            }
            self.cs_index = slots;
        }
        let mask = self.cs_index.len() - 1;
        let mut h = cs_hash(name) as usize & mask;
        loop {
            let v = self.cs_index[h];
            if v == 0 { return None; }
            if self.name_of(&self.cs_tab[v as usize - 1]) == name { return Some(v as usize - 1); }
            h = (h + 1) & mask;
        }
    }

    fn cs_fail(&self, cs_name: Option<&[u8]>, subr: i32, msg: &[u8]) -> FontError {
        let mut m = match cs_name {
            None => msg_i64(b"Subr (", subr as i64, b"): "),
            Some(n) => [b"CharString (/" as &[u8], n, b"): "].concat(),
        };
        m.extend_from_slice(msg);
        FontError::new(&m)
    }

    fn stack_error(&self, n: i64) -> FontError {
        let mut m = msg_i64(b"CharString: invalid access (", n as i32 as i64, b") to stack (");
        push_i64(&mut m, self.carry.stack_ptr as i64);
        m.extend_from_slice(b" entries)");
        FontError::new(&m)
    }

    #[inline]
    fn cc_pop(&mut self, n: i64) -> R<()> {
        if n < 0 { self.use_clean = false; }
        let sp = self.carry.stack_ptr as i64 - n;
        if sp < 0 || sp > CC_STACK_SIZE as i64 { return Err(self.stack_error(n)); }
        self.carry.stack_ptr = sp as usize;
        Ok(())
    }

    #[inline]
    fn cc_top(&self, k: usize) -> i64 {
        if self.carry.stack_ptr >= k { self.carry.cc_stack[self.carry.stack_ptr - k] } else { 0 }
    }

    #[inline]
    fn cc_push(&mut self, v: i64) -> R<()> {
        if self.carry.stack_ptr >= CC_STACK_SIZE { return Err(self.stack_error(self.carry.stack_ptr as i64)); }
        self.carry.cc_stack[self.carry.stack_ptr] = v;
        self.found[self.carry.stack_ptr] = false;
        self.carry.stack_ptr += 1;
        self.use_cc_hi = self.use_cc_hi.max(self.carry.stack_ptr);
        Ok(())
    }

    #[inline]
    fn cc_look(&mut self, k: usize) {
        if self.carry.stack_ptr >= k && self.found[self.carry.stack_ptr - k] { self.use_last_arg_used = true; }
    }

    fn append_cs_return(&mut self, idx: usize) {
        let e = self.subr_tab[idx];
        let (start, cslen, new_data) = (e.data as usize, e.cslen as usize, self.arena.len());
        self.arena.extend_from_within(start..start + 4);
        let (mut dr, mut er): (u16, u16) = (4330, 4330);
        for i in 0..cslen {
            let plain = cdecrypt(self.arena[start + 4 + i], &mut dr);
            self.arena.push(cencrypt(plain, &mut er));
        }
        self.arena.push(cencrypt(CS_RETURN as u8, &mut er));
        self.arena.extend_from_within(start + 4 + cslen..start + e.len as usize);
        let e = &mut self.subr_tab[idx];
        e.data = new_data as u32;
        e.len = e.len.wrapping_add(1);
        e.cslen = e.cslen.wrapping_add(1);
    }

    fn cs_mark(&mut self, cs_name: Option<&[u8]>, subr: i32, depth: u32) -> R<()> {
        if depth > CS_MARK_DEPTH { return Err(self.cs_fail(cs_name, subr, b"subroutines nested too deeply")); }
        let idx = match cs_name {
            None => {
                self.check_subr(subr as i64)?;
                let i = subr as usize;
                if !self.subr_tab[i].valid { return Ok(()); }
                i
            }
            Some(name) => {
                let i = if let Some(i) = self.cs_notdef && name == NOTDEF {
                    i
                } else {
                    let Some(i) = self.cs_lookup(name) else {
                        self.warn([b"glyph `" as &[u8], name, b"' undefined"].concat());
                        return Ok(());
                    };
                    if self.cs_tab[i].name_off == NAME_NOTDEF { self.cs_notdef = Some(i); }
                    i
                };
                if !self.cs_tab[i].valid || self.cs_tab[i].used { return Ok(()); }
                i
            }
        };
        let e = if cs_name.is_some() { self.cs_tab[idx].used = true; self.cs_tab[idx] } else { self.subr_tab[idx].used = true; self.subr_tab[idx] };
        let (mut cr, mut cs_len, mut data, mut last_cmd) = (4330u16, e.cslen as i32, e.data as usize + 4, 0);
        macro_rules! cs_getchar {
            () => {{ let b = at(&self.arena, data); data += 1; cdecrypt(b, &mut cr) }};
        }
        for _ in 0..self.t1_len_iv { let _ = cs_getchar!(); cs_len -= 1; }
        while cs_len > 0 {
            cs_len -= 1;
            let mut b = cs_getchar!() as usize;
            if b >= 32 {
                let a = if b <= 246 {
                    b as i64 - 139
                } else if b <= 250 {
                    cs_len -= 1; (((b - 247) << 8) + 108) as i64 + cs_getchar!() as i64
                } else if b <= 254 {
                    cs_len -= 1; -(((b - 251) << 8) as i64) - 108 - cs_getchar!() as i64
                } else {
                    cs_len -= 4;
                    i32::from_be_bytes([cs_getchar!(), cs_getchar!(), cs_getchar!(), cs_getchar!()]) as i64
                };
                self.cc_push(a)?;
            } else {
                if b == CS_ESCAPE { b = cs_getchar!() as usize + CS_1BYTE_MAX; cs_len -= 1; }
                if b >= CS_MAX { return Err(self.cs_fail(cs_name, subr, &msg_i64(b"command value out of range: ", b as i64, b""))); }
                let cc = CC_TAB[b];
                if !cc.valid { return Err(self.cs_fail(cs_name, subr, &msg_i64(b"command not valid: ", b as i64, b""))); }
                if cc.bottom {
                    let n = self.carry.stack_ptr as i64;
                    if n != cc.nargs as i64 {
                        let pref = if n < cc.nargs as i64 { b"less arguments on stack (" as &[u8] } else { b"more arguments on stack (" };
                        let mut m = msg_i64(pref, n, b") than required (");
                        push_i64(&mut m, cc.nargs as i64);
                        m.push(b')');
                        return Err(self.cs_fail(cs_name, subr, &m));
                    }
                }
                last_cmd = b;
                match b {
                    CS_CALLSUBR => {
                        self.cc_look(1);
                        let a1 = self.cc_top(1);
                        self.cc_pop(1)?;
                        self.cs_mark(None, a1 as i32, depth + 1)?;
                        if a1 < 0 || a1 >= self.subr_size as i64 || !self.subr_tab[a1 as usize].valid {
                            return Err(self.cs_fail(cs_name, subr, &msg_i64(b"cannot call subr (", a1 as i32 as i64, b")")));
                        }
                    }
                    CS_DIV => { self.cc_pop(2)?; self.cc_push(0)?; }
                    CS_CALLOTHERSUBR => {
                        self.cc_look(1);
                        self.cc_look(2);
                        if self.cc_top(1) == 3 {
                            self.cc_look(3);
                            self.carry.last_arg_other_subr3 = self.cc_top(3);
                            self.use_last_arg_out = Some(self.carry.last_arg_other_subr3);
                        }
                        self.cc_pop(self.cc_top(2) + 2)?;
                    }
                    CS_POP => {
                        let v = self.carry.last_arg_other_subr3;
                        let found = self.use_last_arg_out.is_none();
                        if found && self.use_last_arg_in.is_none() { self.use_last_arg_in = Some(v); }
                        let at = self.carry.stack_ptr;
                        self.cc_push(v)?;
                        self.found[at] = found;
                    }
                    CS_SEAC => {
                        if self.found[3] || self.found[4] { self.use_last_arg_used = true; }
                        let (a1, a2) = (self.carry.cc_stack[3], self.carry.cc_stack[4]);
                        self.carry.stack_ptr = 0;
                        if !(0..256).contains(&a1) || !(0..256).contains(&a2) {
                            return Err(self.cs_fail(cs_name, subr, b"seac: character code out of range"));
                        }
                        for a in [a1, a2] {
                            let n = STANDARD_GLYPH_NAMES[a as usize];
                            let n = if n.is_empty() { NOTDEF } else { n };
                            self.cs_mark(Some(n), 0, depth + 1)?;
                            self.gl.insert(n);
                        }
                    }
                    _ => if cc.clear { self.carry.stack_ptr = 0; },
                }
            }
        }
        if cs_name.is_none() && last_cmd != CS_RETURN {
            self.warn(msg_i64(b"last command in subr `", subr as i64, b"' is not a RETURN; I will add it now but please consider fixing the font"));
            self.append_cs_return(idx);
        }
        Ok(())
    }

    fn t1_subset_ascii_part(&mut self) -> R<GlyphNames> {
        self.t1_getline()?;
        while !self.prefix(b"/Encoding") {
            self.t1_scan_param()?;
            let skip = self.prefix(b"/UniqueID") && {
                let l = strlen(&self.line, 0);
                l >= 4 && &self.line[l - 4..l - 1] == b"def"
            };
            if !skip { self.t1_putline(); }
            self.t1_getline()?;
        }
        let glyph_names = self.t1_builtin_enc()?;
        if let Some(tx) = self.inp.tx_codes {
            for c in 0..256 { if tx.contains(c) { self.gl.insert(glyph_names.name(c)); } }
        }
        let (tag, warning, round) = make_subset_tag_round(self.gl, &self.fontname, self.inp.used_tags);
        self.subset_tag = Some(tag);
        if round != 1 { self.use_clean = false; }
        if let Some(w) = warning { self.warn(w); }
        if self.carry.fontname_offset == 0 {
            return Err(FontError::assertion(WRITET1_C, 1353, "t1_subset_ascii_part", "t1_fontname_offset != 0"));
        }
        let at_off = self.base + self.carry.fontname_offset as usize;
        for (i, &b) in tag.iter().enumerate() {
            if at_off + i < self.out.len() { self.out[at_off + i] = b; }
        }
        if self.enc_standard {
            self.t1_puts(b"/Encoding StandardEncoding def\n");
        } else {
            self.t1_puts(b"/Encoding 256 array\n0 1 255 {1 index exch /.notdef put} for\n");
            let mut first: Vec<u16> = vec![u16::MAX; self.gl.len()];
            for i in 0..256 {
                if !glyph_names.is_notdef(i) && let Some(g) = self.gl.position(glyph_names.name(i)) && first[g] == u16::MAX {
                    first[g] = i as u16;
                }
            }
            let (mut j, mut l) = (0, Vec::with_capacity(64));
            for (g, &code) in first.iter().enumerate() {
                if code != u16::MAX {
                    l.clear();
                    l.extend_from_slice(b"dup ");
                    push_i64(&mut l, code as i64);
                    l.extend_from_slice(b" /");
                    l.extend_from_slice(self.gl.get(g));
                    l.extend_from_slice(b" put\n");
                    self.t1_puts(&l);
                    j += 1;
                }
            }
            if j == 0 { self.t1_puts(b"dup 0 /.notdef put\n"); }
            self.t1_puts(b"readonly def\n");
        }
        loop {
            self.t1_getline()?;
            self.t1_scan_param()?;
            if !self.prefix(b"/UniqueID") { self.t1_putline(); }
            if self.t1_in_eexec != 0 { break; }
        }
        Ok(glyph_names)
    }

    fn cs_init(&mut self) {
        self.cs_tab.clear(); self.cs_index.clear(); self.cs_dict_start.clear(); self.cs_dict_end.clear();
        (self.cs_count, self.cs_size, self.cs_size_pos, self.cs_token_pair) = (0, 0, 0, None);
        self.subr_tab.clear(); self.subr_tab_null = true; self.subr_array_start.clear(); self.subr_array_end.clear();
        (self.subr_max, self.subr_size, self.subr_size_pos) = (0, 0, 0);
    }

    fn t1_read_subrs(&mut self) -> R<()> {
        self.t1_getline()?;
        while !(self.t1_charstrings() || self.t1_subrs()) {
            self.t1_scan_param()?;
            if !self.prefix(b"/UniqueID") { self.t1_putline(); }
            self.t1_getline()?;
        }
        loop {
            self.t1_cs = true;
            self.t1_scan = false;
            if !self.t1_subrs() { return Ok(()); }
            self.subr_size_pos = 7;
            self.subr_size = ftoi(self.t1_scan_num(7)?.0);
            if self.subr_size == 0 {
                while !self.t1_charstrings() { self.t1_getline()?; }
                return Ok(());
            }
            if self.subr_size < 0 || self.subr_size as i64 > (1 << 24) {
                return Err(FontError::new(&msg_i64(b"Subrs array: entry index out of range (", self.subr_size as i64, b")")));
            }
            self.subr_tab.clear();
            self.subr_tab.resize(self.subr_size as usize, CS_EMPTY);
            self.subr_tab_null = false;
            self.subr_array_start = cstr(&self.line, 0).to_vec();
            self.t1_getline()?;
            while self.t1_cslen != 0 { self.cs_store(true)?; self.t1_getline()?; }
            for e in self.subr_tab.iter_mut().take(4) { e.used = true; }
            const POST_SUBRS_SCAN: i32 = 5;
            let mut end = Vec::new();
            let mut i = 0;
            while i < POST_SUBRS_SCAN && !self.t1_charstrings() {
                end.extend_from_slice(cstr(&self.line, 0));
                self.t1_getline()?;
                i += 1;
            }
            self.subr_array_end = end;
            if i == POST_SUBRS_SCAN {
                self.cs_init();
                self.t1_cs = false;
                self.t1_synthetic = true;
                while !(self.t1_charstrings() || self.t1_subrs()) { self.t1_getline()?; }
                continue;
            }
            return Ok(());
        }
    }

    fn flush_start_line(&mut self, start_line: &[u8], size_pos: usize, count: u32) {
        let mut l = Vec::with_capacity(start_line.len() + 12);
        let mut p = 0;
        while p < size_pos { l.push(at(start_line, p)); p += 1; }
        while at(start_line, p).is_ascii_digit() { p += 1; }
        push_i64(&mut l, count as i64);
        l.extend_from_slice(cstr(start_line, p));
        self.set_line(&l);
        self.lp = self.eol(0);
        self.t1_putline();
    }

    #[inline]
    fn put_arena(&mut self, start: usize, len: usize) {
        if len != 0 { put_raw(self.out, self.t1_eexec_encrypt, &mut self.t1_er, &self.arena[start..start + len]); }
    }

    fn t1_subr_flush(&mut self) -> R<()> {
        let count = self.subr_max + 1;
        let start = core::mem::take(&mut self.subr_array_start);
        self.flush_start_line(&start, self.subr_size_pos, count as u32);
        let mut cr: u16 = 4330;
        let mut return_cs = Vec::with_capacity(self.t1_len_iv as usize + 1);
        for _ in 0..self.t1_len_iv { return_cs.push(cencrypt(0, &mut cr)); }
        return_cs.push(cencrypt(CS_RETURN as u8, &mut cr));
        let cs_len = return_cs.len() as u16;
        let pair = self.cs_token_pair.expect("t1_subset_charstrings checks it");
        let (pair0, pair1) = (CS_TOKEN_PAIRS[pair], CS_TOKEN_PAIRS[pair + 1]);
        let n = count.max(0) as usize;
        let est: usize = self.subr_tab[..n].iter()
            .map(|e| if e.used { 18 + e.len as usize } else { 20 + cs_len as usize + pair0.len() + pair1.len() })
            .sum();
        self.out.reserve(est + self.subr_array_end.len() + 2);
        let mut l = Vec::with_capacity(64);
        for k in 0..n {
            let e = self.subr_tab[k];
            l.clear();
            l.extend_from_slice(b"dup ");
            push_i64(&mut l, k as i64);
            l.push(b' ');
            if e.used {
                push_i64(&mut l, e.cslen as i64);
                self.t1_put_bytes(&l);
                self.put_arena(e.data as usize, e.len as usize);
            } else {
                push_i64(&mut l, cs_len as i64);
                l.extend_from_slice(pair0); l.push(b' ');
                l.extend_from_slice(&return_cs); l.push(b' ');
                l.extend_from_slice(pair1); l.push(b'\n');
                self.t1_put_bytes(&l);
            }
        }
        let end = core::mem::take(&mut self.subr_array_end);
        self.set_line(cstr(&end, 0));
        self.lp = self.eol(0);
        self.t1_putline();
        Ok(())
    }

    fn t1_cs_flush(&mut self) {
        let start = core::mem::take(&mut self.cs_dict_start);
        self.flush_start_line(&start, self.cs_size_pos, self.cs_count as u32);
        let est: usize = self.cs_tab.iter().filter(|e| e.used)
            .map(|e| 12 + if e.name_off == NAME_NOTDEF { NOTDEF.len() } else { e.name_len as usize } + e.len as usize)
            .sum();
        self.out.reserve(est + self.cs_dict_end.len() + 2);
        let mut l = Vec::with_capacity(64);
        for k in 0..self.cs_tab.len() {
            let e = self.cs_tab[k];
            if e.used {
                l.clear();
                l.push(b'/');
                l.extend_from_slice(self.name_of(&e));
                l.push(b' ');
                push_i64(&mut l, e.cslen as i64);
                self.t1_put_bytes(&l);
                self.put_arena(e.data as usize, e.len as usize);
            }
        }
        let end = core::mem::take(&mut self.cs_dict_end);
        self.set_line(cstr(&end, 0));
        self.lp = self.eol(0);
        self.t1_putline();
    }

    fn t1_mark_glyphs(&mut self) -> R<()> {
        if self.t1_synthetic || self.inp.all_glyphs {
            for e in self.cs_tab.iter_mut() { if e.valid { e.used = true; } }
            if !self.subr_tab_null {
                for e in self.subr_tab.iter_mut() { if e.valid { e.used = true; } }
                self.subr_max = self.subr_size - 1;
            }
            return Ok(());
        }
        self.cs_mark(Some(NOTDEF), 0, 0)?;
        let (mut cur, mut i) = (Vec::with_capacity(64), 0);
        while i < self.gl.len() {
            cur.clear();
            cur.extend_from_slice(self.gl.get(i));
            let before = self.gl.len();
            self.cs_mark(Some(&cur), 0, 0)?;
            if self.gl.len() != before { i = self.gl.position(&cur).expect("marking only adds"); }
            i += 1;
        }
        if !self.subr_tab_null {
            self.subr_max = self.subr_tab.iter().enumerate().filter(|(_, e)| e.used).map(|(k, _)| k as i32).max().unwrap_or(-1);
        }
        Ok(())
    }

    fn t1_check_unusual_charstring(&mut self) -> R<()> {
        let p = strstr(&self.line, 0, b"/CharStrings").expect("the caller found it") + 12;
        if Scan::new(&self.line, p).int(0, usize::MAX).is_none() {
            let mut b = cstr(&self.line, 0).to_vec();
            if let Some(last) = b.last_mut() { *last = b' '; }
            self.t1_getline()?;
            b.extend_from_slice(cstr(&self.line, 0));
            self.set_line(&b);
            self.lp = self.eol(0);
        }
        Ok(())
    }

    fn t1_subset_charstrings(&mut self) -> R<()> {
        self.t1_check_unusual_charstring()?;
        self.cs_size_pos = strstr(&self.line, 0, b"/CharStrings")
            .map(|at| at + 13).ok_or_else(|| self.fail_line(b"a number expected: `", b"'"))?;
        self.cs_size = ftoi(self.t1_scan_num(self.cs_size_pos)?.0);
        self.cs_tab.clear(); self.cs_index.clear(); self.cs_notdef = None;
        self.cs_dict_start = cstr(&self.line, 0).to_vec();
        self.t1_getline()?;
        while self.t1_cslen != 0 { self.cs_store(false)?; self.t1_getline()?; }
        self.cs_dict_end = cstr(&self.line, 0).to_vec();
        self.t1_mark_glyphs()?;
        if !self.subr_tab_null {
            if self.cs_token_pair.is_none() {
                return Err(fail(b"This Type 1 font uses mismatched subroutine begin/end token pairs."));
            }
            self.t1_subr_flush()?;
        }
        self.cs_count = self.cs_tab.iter().filter(|e| e.used).count() as i32;
        self.t1_cs_flush();
        Ok(())
    }

    fn t1_subset_end(&mut self) -> R<()> {
        if self.t1_synthetic {
            while strstr(&self.line, 0, b"definefont").is_none() { self.t1_getline()?; self.t1_putline(); }
            while !self.t1_end_eexec() { self.t1_getline()?; }
            self.t1_putline();
        } else {
            while !self.t1_end_eexec() { self.t1_getline()?; self.t1_putline(); }
        }
        self.t1_stop_eexec()
    }
}
