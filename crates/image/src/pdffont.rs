//! xpdf font encoding extraction (`GfxFont::getFontType`, `Gfx8BitFont`, `FoFiIdentifier`, `FoFiType1`, `FoFiType1C`).

use crate::enc_tables::*;
use crate::pdf::{Dict, Doc, Object};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum FontType {
    Unknown, Type1, Type1C, Type1COT, Type3, TrueType, TrueTypeOT,
    CidType0, CidType0C, CidType0COT, CidType2, CidType2OT,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum FoFiId { Type1Pfa, Type1Pfb, Cff8Bit, CffCid, TrueType, TrueTypeCollection, OpenTypeCff8Bit, OpenTypeCffCid, Unknown }

struct Rd<'a>(&'a [u8]);

impl Rd<'_> {
    fn byte(&self, pos: i64) -> i32 { if pos < 0 || pos as usize >= self.0.len() { -1 } else { self.0[pos as usize] as i32 } }
    fn u16be(&self, pos: i64) -> Option<i32> {
        if pos < 0 || pos > i32::MAX as i64 - 1 || pos as usize + 2 > self.0.len() { return None; }
        let p = pos as usize;
        Some(((self.0[p] as i32) << 8) | self.0[p + 1] as i32)
    }
    fn u32le(&self, pos: i64) -> Option<u32> {
        if pos < 0 || pos as usize + 4 > self.0.len() { return None; }
        let p = pos as usize;
        Some(u32::from_le_bytes(self.0[p..p + 4].try_into().unwrap()))
    }
    fn uvar_be(&self, pos: i64, size: i32) -> Option<u32> {
        if pos < 0 || !(1..=4).contains(&size) || pos as usize + size as usize > self.0.len() { return None; }
        Some((0..size as usize).fold(0u32, |v, i| (v << 8) | self.0[pos as usize + i] as u32))
    }
    fn cmp(&self, pos: usize, s: &[u8]) -> bool { self.0.len() >= pos + s.len() && &self.0[pos..pos + s.len()] == s }
}

fn identify(d: &[u8]) -> FoFiId {
    let r = Rd(d);
    if r.cmp(0, b"%!PS-AdobeFont-1") || r.cmp(0, b"%!FontType1") { return FoFiId::Type1Pfa; }
    if r.byte(0) == 0x80 && r.byte(1) == 0x01
        && let Some(n) = r.u32le(2)
        && ((n >= 16 && r.cmp(6, b"%!PS-AdobeFont-1")) || (n >= 11 && r.cmp(6, b"%!FontType1")))
    {
        return FoFiId::Type1Pfb;
    }
    if r.cmp(0, b"\0\x01\0\0") || r.cmp(0, b"true") { return FoFiId::TrueType; }
    if r.cmp(0, b"ttcf") { return FoFiId::TrueTypeCollection; }
    if r.cmp(0, b"OTTO") { return identify_open_type(&r); }
    if r.byte(0) == 1 && r.byte(1) == 0 { return identify_cff(&r, 0); }
    if r.byte(1) == 1 && r.byte(2) == 0 { return identify_cff(&r, 1); }
    FoFiId::Unknown
}

fn identify_open_type(r: &Rd<'_>) -> FoFiId {
    let Some(n) = r.u16be(4) else { return FoFiId::Unknown; };
    for i in 0..n as usize {
        if r.cmp(12 + i * 16, b"CFF ") {
            if let Some(off) = r.uvar_be(12 + i as i64 * 16 + 8, 4) && off < i32::MAX as u32 {
                return match identify_cff(r, off as i64) {
                    FoFiId::Cff8Bit => FoFiId::OpenTypeCff8Bit,
                    FoFiId::CffCid => FoFiId::OpenTypeCffCid,
                    t => t,
                };
            }
            return FoFiId::Unknown;
        }
    }
    FoFiId::Unknown
}

fn identify_cff(r: &Rd<'_>, start: i64) -> FoFiId {
    if r.byte(start) != 1 || r.byte(start + 1) != 0 { return FoFiId::Unknown; }
    let (hdr, off0) = (r.byte(start + 2), r.byte(start + 3));
    if hdr < 0 || !(1..=4).contains(&off0) { return FoFiId::Unknown; }
    let mut pos = start + hdr as i64;
    let Some(n) = r.u16be(pos) else { return FoFiId::Unknown; };
    if n == 0 { pos += 2; }
    else {
        let off1 = r.byte(pos + 2);
        if !(1..=4).contains(&off1) { return FoFiId::Unknown; }
        let Some(offset1) = r.uvar_be(pos + 3 + n as i64 * off1 as i64, off1) else { return FoFiId::Unknown; };
        if offset1 > i32::MAX as u32 { return FoFiId::Unknown; }
        pos += 3 + (n as i64 + 1) * off1 as i64 + offset1 as i64 - 1;
    }
    if pos < 0 { return FoFiId::Unknown; }
    let Some(n) = r.u16be(pos).filter(|&n| n >= 1) else { return FoFiId::Unknown; };
    let off1 = r.byte(pos + 2);
    if !(1..=4).contains(&off1) { return FoFiId::Unknown; }
    let (Some(off0), Some(off2)) = (r.uvar_be(pos + 3, off1), r.uvar_be(pos + 3 + off1 as i64, off1))
        else { return FoFiId::Unknown; };
    if off0 > i32::MAX as u32 || off2 > i32::MAX as u32 || off0 > off2 { return FoFiId::Unknown; }
    let base = pos + 3 + (n as i64 + 1) * off1 as i64 - 1;
    let (mut p, end) = (base + off0 as i64, base + off2 as i64);
    while p >= 0 && p < end {
        p += match r.byte(p) { 0x1c => 3, 0x1d => 5, 0xf7..=0xfe => 2, 0x20..=0xf6 => 1, _ => break };
    }
    if p + 1 < end && r.byte(p) == 12 && r.byte(p + 1) == 30 { FoFiId::CffCid } else { FoFiId::Cff8Bit }
}

fn get_font_type(doc: &mut Doc, font_dict: &Dict) -> (FontType, Option<(i32, i32)>) {
    let subtype = doc.lookup(font_dict, b"Subtype");
    let (mut expected, mut is_type0) = (FontType::Unknown, false);
    if subtype.is_name(b"Type1") || subtype.is_name(b"MMType1") { expected = FontType::Type1; }
    else if subtype.is_name(b"Type1C") { expected = FontType::Type1C; }
    else if subtype.is_name(b"Type3") { expected = FontType::Type3; }
    else if subtype.is_name(b"TrueType") { expected = FontType::TrueType; }
    else if subtype.is_name(b"Type0") { is_type0 = true; }
    let mut font_dict2 = None;
    if let Object::Array(a) = doc.lookup(font_dict, b"DescendantFonts") && !a.is_empty()
        && let Object::Dict(d2) = doc.array_get(&a, 0)
    {
        let st = doc.lookup(&d2, b"Subtype");
        if is_type0 && st.is_name(b"CIDFontType0") { expected = FontType::CidType0; }
        else if is_type0 && st.is_name(b"CIDFontType2") { expected = FontType::CidType2; }
        font_dict2 = Some(d2);
    }
    let mut emb = None;
    let fd = match &font_dict2 { Some(d) => doc.lookup(d, b"FontDescriptor"), None => doc.lookup(font_dict, b"FontDescriptor") };
    if let Object::Dict(fd) = fd {
        if let Object::Ref(n, g) = fd.get_nf(b"FontFile3") {
            emb = Some((n, g));
            if let Object::Stream(s) = doc.fetch(n, g, 0) {
                let st = doc.lookup(&s.dict, b"Subtype");
                if st.is_name(b"Type1") && expected != FontType::Type1 {
                    expected = if is_type0 { FontType::CidType0 } else { FontType::Type1 };
                } else if st.is_name(b"Type1C") {
                    if expected == FontType::Type1 { expected = FontType::Type1C; }
                    else if expected != FontType::Type1C { expected = if is_type0 { FontType::CidType0C } else { FontType::Type1C }; }
                } else if st.is_name(b"TrueType") && expected != FontType::TrueType {
                    expected = if is_type0 { FontType::CidType2 } else { FontType::TrueType };
                } else if st.is_name(b"CIDFontType0C") {
                    expected = if expected == FontType::CidType0 || is_type0 { FontType::CidType0C } else { FontType::Type1C };
                } else if st.is_name(b"OpenType") {
                    expected = match expected {
                        FontType::TrueType => FontType::TrueTypeOT,
                        FontType::Type1 => FontType::Type1COT,
                        FontType::CidType0 => FontType::CidType0COT,
                        FontType::CidType2 => FontType::CidType2OT,
                        x => x,
                    };
                }
            }
        }
        if emb.is_none() && let Object::Ref(n, g) = fd.get_nf(b"FontFile2") {
            emb = Some((n, g));
            if is_type0 { expected = FontType::CidType2; }
        }
        if emb.is_none() && let Object::Ref(n, g) = fd.get_nf(b"FontFile") { emb = Some((n, g)); }
    }
    let mut t = FontType::Unknown;
    if let Some((n, g)) = emb && let Object::Stream(s) = doc.fetch(n, g, 0) {
        let d = doc.decode_stream(&s, 0);
        t = match identify(&d.data) {
            FoFiId::Type1Pfa | FoFiId::Type1Pfb => FontType::Type1,
            FoFiId::Cff8Bit => if is_type0 { FontType::CidType0C } else { FontType::Type1C },
            FoFiId::CffCid => FontType::CidType0C,
            FoFiId::TrueType | FoFiId::TrueTypeCollection => if is_type0 { FontType::CidType2 } else { FontType::TrueType },
            FoFiId::OpenTypeCff8Bit => if is_type0 { FontType::CidType0COT } else { FontType::Type1COT },
            FoFiId::OpenTypeCffCid => FontType::CidType0COT,
            FoFiId::Unknown => FontType::Unknown,
        };
    }
    if t == FontType::Unknown { (expected, None) } else { (t, emb) }
}

fn read_emb_font_file(doc: &mut Doc, emb: (i32, i32)) -> Option<Vec<u8>> {
    match doc.fetch(emb.0, emb.1, 0) { Object::Stream(s) => Some(doc.decode_stream(&s, 0).data), _ => None }
}

const BASE14_OTHERS: &[&str] = &[
    "Arial", "Arial,Bold", "Arial,BoldItalic", "Arial,Italic", "Arial-Bold", "Arial-BoldItalic", "Arial-BoldItalicMT",
    "Arial-BoldMT", "Arial-Italic", "Arial-ItalicMT", "ArialMT", "Courier", "Courier,Bold", "Courier,BoldItalic",
    "Courier,Italic", "Courier-Bold", "Courier-BoldOblique", "Courier-Oblique", "CourierNew", "CourierNew,Bold",
    "CourierNew,BoldItalic", "CourierNew,Italic", "CourierNew-Bold", "CourierNew-BoldItalic", "CourierNew-Italic",
    "CourierNewPS-BoldItalicMT", "CourierNewPS-BoldMT", "CourierNewPS-ItalicMT", "CourierNewPSMT", "Helvetica",
    "Helvetica,Bold", "Helvetica,BoldItalic", "Helvetica,Italic", "Helvetica-Bold", "Helvetica-BoldItalic",
    "Helvetica-BoldOblique", "Helvetica-Italic", "Helvetica-Oblique", "Times-Bold", "Times-BoldItalic", "Times-Italic",
    "Times-Roman", "TimesNewRoman", "TimesNewRoman,Bold", "TimesNewRoman,BoldItalic", "TimesNewRoman,Italic",
    "TimesNewRoman-Bold", "TimesNewRoman-BoldItalic", "TimesNewRoman-Italic", "TimesNewRomanPS", "TimesNewRomanPS-Bold",
    "TimesNewRomanPS-BoldItalic", "TimesNewRomanPS-BoldItalicMT", "TimesNewRomanPS-BoldMT", "TimesNewRomanPS-Italic",
    "TimesNewRomanPS-ItalicMT", "TimesNewRomanPSMT", "TimesNewRomanPSMT,Bold", "TimesNewRomanPSMT,BoldItalic",
    "TimesNewRomanPSMT,Italic",
];

type Enc = Vec<Option<Vec<u8>>>;

fn table_enc(t: &[Option<&'static str>; 256]) -> Enc { t.iter().map(|o| o.map(|s| s.as_bytes().to_vec())).collect() }

fn named_enc(o: &Object) -> Option<Enc> {
    if o.is_name(b"MacRomanEncoding") { Some(table_enc(&MAC_ROMAN)) }
    else if o.is_name(b"MacExpertEncoding") { Some(table_enc(&MAC_EXPERT)) }
    else if o.is_name(b"WinAnsiEncoding") { Some(table_enc(&WIN_ANSI)) }
    else { None }
}

pub(crate) struct FontEnc { pub is_cid: bool, pub names: Enc }

pub(crate) fn make_font_enc(doc: &mut Doc, font_dict: &Dict) -> FontEnc {
    let name = match doc.lookup(font_dict, b"BaseFont") {
        Object::Name(n) => Some(n.as_ref().clone()),
        Object::Str(s) => Some(s.as_ref().clone()),
        _ => None,
    };
    let (ty, emb) = get_font_type(doc, font_dict);
    if ty >= FontType::CidType0 { return FontEnc { is_cid: true, names: Vec::new() }; }
    let base14 = name.as_ref().and_then(|n| {
        let n2: Vec<u8> = n.iter().copied().filter(|&c| c != b' ').collect();
        match n2.as_slice() {
            b"Symbol" | b"Symbol,Bold" | b"Symbol,BoldItalic" | b"Symbol,Italic" => Some("Symbol"),
            b"ZapfDingbats" => Some("ZapfDingbats"),
            s if BASE14_OTHERS.iter().any(|&a| a.as_bytes() == s) => Some(""),
            _ => None,
        }
    });
    let (builtin_symbol, builtin_zapf) = (base14 == Some("Symbol"), base14 == Some("ZapfDingbats"));
    let enc_obj = doc.lookup(font_dict, b"Encoding");
    let mut base_enc = match &enc_obj {
        Object::Dict(d) => named_enc(&doc.lookup(d, b"BaseEncoding")),
        o => named_enc(o),
    };
    if (builtin_symbol || builtin_zapf) && emb.is_none() && !matches!(enc_obj, Object::Dict(_)) { base_enc = None; }
    let (mut base_from_file, mut emb_id) = (false, emb);
    if matches!(ty, FontType::Type1 | FontType::Type1C) && let Some(e) = emb_id {
        match read_emb_font_file(doc, e) {
            Some(buf) if ty == FontType::Type1 => {
                if base_enc.is_none() { base_enc = type1_encoding(&buf); base_from_file = true; }
            }
            Some(buf) => {
                if let Some(enc) = type1c_encoding(&buf) && base_enc.is_none() {
                    base_enc = enc; base_from_file = true;
                }
            }
            None => emb_id = None,
        }
    }
    let mut enc = base_enc.unwrap_or_else(|| {
        if base14.is_some() && emb_id.is_none() {
            if builtin_symbol { table_enc(&SYMBOL) } else if builtin_zapf { table_enc(&ZAPF_DINGBATS) } else { table_enc(&STANDARD) }
        } else if ty == FontType::TrueType { table_enc(&WIN_ANSI) }
        else { table_enc(&STANDARD) }
    });
    if ty == FontType::Type1C && emb_id.is_some() && base_from_file {
        for i in 0..256 { if enc[i].is_none() { enc[i] = STANDARD[i].map(|s| s.as_bytes().to_vec()); } }
    }
    if let Object::Dict(d) = &enc_obj && let Object::Array(diffs) = doc.lookup(d, b"Differences") {
        let mut code = 0i32;
        for i in 0..diffs.len() {
            match doc.array_get(&diffs, i) {
                Object::Int(c) => code = c,
                Object::Name(n) => {
                    if (0..256).contains(&code) { enc[code as usize] = Some(n.as_ref().clone()); }
                    code = code.wrapping_add(1);
                }
                _ => {}
            }
        }
    }
    FontEnc { is_cid: false, names: enc }
}

fn undo_pfb(file: &[u8]) -> Vec<u8> {
    if file.first() != Some(&0x80) { return file.to_vec(); }
    let (mut out, mut pos) = (Vec::with_capacity(file.len()), 0usize);
    while file.get(pos) == Some(&0x80) {
        let Some(&ty) = file.get(pos + 1) else { break; };
        if !(1..=2).contains(&ty) || pos + 6 > file.len() { break; }
        let n = u32::from_le_bytes(file[pos + 2..pos + 6].try_into().unwrap()) as usize;
        pos += 6;
        if n > file.len() - pos { break; }
        out.extend_from_slice(&file[pos..pos + n]);
        pos += n;
    }
    out
}

fn next_line(f: &[u8], mut l: usize) -> Option<usize> {
    while l < f.len() && f[l] != b'\n' && f[l] != b'\r' { l += 1; }
    if l < f.len() && f[l] == b'\r' { l += 1; }
    if l < f.len() && f[l] == b'\n' { l += 1; }
    (l < f.len()).then_some(l)
}

fn starts_with_at(f: &[u8], p: usize, s: &[u8]) -> bool { f.len() >= p + s.len() && &f[p..p + s.len()] == s }
fn c_str(b: &[u8]) -> &[u8] { &b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())] }

fn type1_encoding(file: &[u8]) -> Option<Enc> {
    let f = undo_pfb(file);
    let (mut name, mut got_matrix, mut encoding, mut line, mut i) = (false, false, None, Some(0usize), 1);
    while i <= 100 && let Some(l) = line && (!name || encoding.is_none() || !got_matrix) {
        if !name && starts_with_at(&f, l, b"/FontName") {
            let buf = c_str(&f[l..l + 255.min(f.len() - l)]);
            if buf.len() > 9 && let Some(p) = buf[9..].iter().position(|&c| c == b'/')
                && buf[9 + p + 1..].iter().any(|&c| !matches!(c, b' ' | b'\t' | b'\n' | b'\r'))
            {
                name = true;
            }
            line = next_line(&f, l);
        } else if encoding.is_none() && starts_with_at(&f, l, b"/Encoding StandardEncoding def") {
            encoding = Some(table_enc(&STANDARD));
        } else if encoding.is_none() && starts_with_at(&f, l, b"/Encoding 256 array") {
            let (mut enc, mut cur) = (vec![None; 256], next_line(&f, l));
            for _ in 0..300 {
                let Some(ln) = cur else { break; };
                let Some(ln1) = next_line(&f, ln) else { cur = None; break; };
                let buf = c_str(&f[ln..ln + (ln1 - ln).min(255)]);
                let mut p = buf.iter().position(|&c| c != b' ' && c != b'\t').unwrap_or(buf.len());
                let ends_dup = (ln >= 4 && &f[ln - 4..ln] == b"dup\n") || (ln >= 5 && &f[ln - 5..ln - 1] == b"dup\r");
                let starts_dup = buf[p..].starts_with(b"dup");
                if ends_dup || starts_dup {
                    if starts_dup { p += 3; }
                    let at = |q: usize| buf.get(q).copied().unwrap_or(0);
                    loop {
                        while matches!(at(p), b' ' | b'\t') { p += 1; }
                        let (mut code, base) = if at(p) == b'8' && at(p + 1) == b'#' { p += 2; (0u32, 8u32) }
                            else if at(p).is_ascii_digit() { (0, 10) } else { break };
                        while at(p) >= b'0' && (at(p) as u32) < b'0' as u32 + base {
                            code = code.wrapping_mul(base).wrapping_add((at(p) - b'0') as u32); p += 1;
                        }
                        while matches!(at(p), b' ' | b'\t') { p += 1; }
                        if at(p) != b'/' { break; }
                        p += 1;
                        let mut p2 = p;
                        while !matches!(at(p2), 0 | b' ' | b'\t') { p2 += 1; }
                        if code < 256 { enc[code as usize] = Some(buf[p.min(buf.len())..p2.min(buf.len())].to_vec()); }
                        p = p2;
                        while matches!(at(p), b' ' | b'\t') { p += 1; }
                        if !buf[p.min(buf.len())..].starts_with(b"put") { break; }
                        p += 3;
                        while matches!(at(p), b' ' | b'\t') { p += 1; }
                        if !buf[p.min(buf.len())..].starts_with(b"dup") { break; }
                        p += 3;
                    }
                } else {
                    let e = buf.iter().position(|&c| c != b' ' && c != b'\t')
                        .map(|s| s + buf[s..].iter().position(|&c| c == b' ' || c == b'\t').unwrap_or(buf.len() - s));
                    let is_d = |c: u8| matches!(c, b' ' | b'\t' | b'\n' | b'\r');
                    if let Some(e) = e && e < buf.len() {
                        let rest = &buf[e + 1..];
                        if let Some(s) = rest.iter().position(|&c| !is_d(c)) {
                            let t = &rest[s..];
                            if &t[..t.iter().position(|&c| is_d(c)).unwrap_or(t.len())] == b"def" { cur = Some(ln); break; }
                        }
                    }
                }
                cur = Some(ln1);
            }
            encoding = Some(enc); line = cur;
        } else if !got_matrix && starts_with_at(&f, l, b"/FontMatrix") {
            got_matrix = true;
        } else {
            line = next_line(&f, l);
        }
        i += 1;
    }
    encoding
}

struct Cff<'a> { file: &'a [u8], ok: bool }

#[derive(Clone, Copy, Default)]
struct CffIndex { pos: i32, len: i32, off_size: i32, start_pos: i32, end_pos: i32 }

impl Cff<'_> {
    fn u8_at(&mut self, pos: i32) -> i32 {
        if pos < 0 || pos as usize >= self.file.len() { self.ok = false; return 0; }
        self.file[pos as usize] as i32
    }
    fn u16be(&mut self, pos: i32) -> i32 {
        if pos < 0 || pos > i32::MAX - 1 || pos as usize + 1 >= self.file.len() { self.ok = false; return 0; }
        ((self.file[pos as usize] as i32) << 8) | self.file[pos as usize + 1] as i32
    }
    fn uvar_be(&mut self, pos: i32, size: i32) -> u32 {
        if pos < 0 || !(1..=4).contains(&size) || pos as i64 + size as i64 > self.file.len() as i64 { self.ok = false; return 0; }
        (0..size).fold(0u32, |x, i| (x << 8) | self.file[(pos + i) as usize] as u32)
    }

    fn get_index(&mut self, pos: i32) -> CffIndex {
        let mut idx = CffIndex { pos, len: self.u16be(pos), ..CffIndex::default() };
        if idx.len == 0 { idx.start_pos = pos + 2; idx.end_pos = pos + 2; }
        else {
            idx.off_size = self.u8_at(pos + 2);
            if !(1..=4).contains(&idx.off_size) { self.ok = false; return idx; }
            idx.start_pos = pos + 3 + (idx.len + 1) * idx.off_size - 1;
            if idx.start_pos < 0 || idx.start_pos as usize >= self.file.len() { self.ok = false; }
            idx.end_pos = idx.start_pos.wrapping_add(self.uvar_be(pos + 3 + idx.len * idx.off_size, idx.off_size) as i32);
            if idx.end_pos < idx.start_pos || idx.end_pos as usize > self.file.len() { self.ok = false; }
        }
        idx
    }

    fn get_index_val(&mut self, idx: &CffIndex, i: i32) -> (i32, i32) {
        if i < 0 || i >= idx.len { self.ok = false; return (0, 0); }
        let p0 = idx.start_pos.wrapping_add(self.uvar_be(idx.pos + 3 + i * idx.off_size, idx.off_size) as i32);
        let p1 = idx.start_pos.wrapping_add(self.uvar_be(idx.pos + 3 + (i + 1) * idx.off_size, idx.off_size) as i32);
        if p0 < idx.start_pos || p0 > idx.end_pos || p1 <= idx.start_pos || p1 > idx.end_pos || p1 < p0 { self.ok = false; }
        (p0, p1.wrapping_sub(p0))
    }

    fn get_op(&mut self, mut pos: i32, ops: &mut Vec<i32>) -> (i32, Option<i32>) {
        let b0 = self.u8_at(pos); pos += 1;
        let (mut val, mut oper) = (None, None);
        match b0 {
            28 => {
                let mut x = (self.u8_at(pos) << 8) | self.u8_at(pos + 1); pos += 2;
                if x & 0x8000 != 0 { x |= !0xffff; }
                val = Some(x);
            }
            29 => {
                let x = (0..4).fold(0u32, |a, k| (a << 8) | self.u8_at(pos + k) as u32);
                pos += 4; val = Some(x as i32);
            }
            30 => {
                const NYB: &[u8; 16] = b"0123456789.ee -\0";
                let mut buf = Vec::new();
                'real: while buf.len() < 64 {
                    let b1 = self.u8_at(pos); pos += 1;
                    for n in [(b1 >> 4) as usize, (b1 & 15) as usize] {
                        if n == 0xf { break 'real; }
                        buf.push(NYB[n]);
                        if buf.len() == 64 { break 'real; }
                        if n == 0xc { buf.push(b'-'); if buf.len() == 64 { break 'real; } }
                    }
                }
                val = Some(crate::pdf::atof(&buf) as i32);
            }
            32..=246 => val = Some(b0 - 139),
            247..=250 => { val = Some(((b0 - 247) << 8) + self.u8_at(pos) + 108); pos += 1; }
            251..=254 => { val = Some(-((b0 - 251) << 8) - self.u8_at(pos) - 108); pos += 1; }
            12 => { oper = Some(0x0c00 + self.u8_at(pos)); pos += 1; }
            _ => oper = Some(b0),
        }
        if let Some(v) = val && ops.len() < 49 { ops.push(v); }
        (pos, oper)
    }

    fn get_string(&mut self, sid: i32, string_idx: &CffIndex) -> Vec<u8> {
        if sid < 0 { Vec::new() }
        else if sid < 391 { FOFI_STD_STRINGS[sid as usize].unwrap_or("").as_bytes().to_vec() }
        else {
            let (p, l) = self.get_index_val(string_idx, sid - 391);
            if self.ok { c_str(&self.file[p as usize..p as usize + l.min(255) as usize]).to_vec() } else { Vec::new() }
        }
    }
}

fn type1c_encoding(file: &[u8]) -> Option<Option<Enc>> {
    let f = if !file.is_empty() && file[0] != 1 { &file[1..] } else { file };
    let mut c = Cff { file: f, ok: true };
    let hdr = c.u8_at(2);
    let name_idx = c.get_index(hdr);
    let top_idx = c.get_index(name_idx.end_pos);
    let string_idx = c.get_index(top_idx.end_pos);
    let _gsubr = c.get_index(string_idx.end_pos);
    if !c.ok { return None; }
    let _name = c.get_index_val(&name_idx, 0);
    if !c.ok { return None; }
    let (top_pos, top_len) = c.get_index_val(&top_idx, 0);
    let (mut pos, mut ops) = (top_pos, Vec::new());
    let (mut first_op, mut cs_off, mut enc_off, mut cstr_off, mut priv_sz, mut priv_off) = (-1, 0, 0, 0, 0, 0);
    while pos < top_pos.wrapping_add(top_len) {
        let (p, oper) = c.get_op(pos, &mut ops); pos = p;
        if !c.ok { break; }
        if let Some(op) = oper {
            if first_op < 0 { first_op = op; }
            let o0 = ops.first().copied().unwrap_or(0);
            match op {
                0x000f => cs_off = o0,
                0x0010 => enc_off = o0,
                0x0011 => cstr_off = o0,
                0x0012 => { priv_sz = o0; priv_off = ops.get(1).copied().unwrap_or(0); }
                _ => {}
            }
            ops.clear();
        }
    }
    if first_op != 0x0c1e && priv_off != 0 && priv_sz != 0 {
        let (mut pos, mut ops) = (priv_off, Vec::new());
        while pos < priv_off.wrapping_add(priv_sz) {
            pos = c.get_op(pos, &mut ops).0; ops.clear();
            if !c.ok { break; }
        }
    }
    if !c.ok || cstr_off <= 0 { return None; }
    let cs_idx = c.get_index(cstr_off);
    if !c.ok { return None; }
    let mut n_glyphs = cs_idx.len;
    let charset: Vec<u16> = match cs_off {
        0 => { n_glyphs = n_glyphs.min(229); CFF_ISO_ADOBE_CHARSET.to_vec() }
        1 => { n_glyphs = n_glyphs.min(166); CFF_EXPERT_CHARSET.to_vec() }
        2 => { n_glyphs = n_glyphs.min(87); CFF_EXPERT_SUBSET_CHARSET.to_vec() }
        _ => {
            let (mut cs, mut pos) = (vec![0u16; n_glyphs.max(0) as usize], cs_off);
            let fmt = c.u8_at(pos); pos += 1;
            if fmt == 0 {
                for i in 1..n_glyphs { cs[i as usize] = c.u16be(pos) as u16; pos += 2; if !c.ok { break; } }
            } else if fmt == 1 || fmt == 2 {
                let mut i = 1;
                while i < n_glyphs {
                    let mut sid = c.u16be(pos); pos += 2;
                    let n_left = if fmt == 1 { let v = c.u8_at(pos); pos += 1; v } else { let v = c.u16be(pos); pos += 2; v };
                    if !c.ok { break; }
                    for _ in 0..=n_left {
                        if i >= n_glyphs { break; }
                        cs[i as usize] = sid as u16; sid += 1; i += 1;
                    }
                }
            }
            if !c.ok { return None; }
            cs
        }
    };
    if first_op == 0x0c14 || first_op == 0x0c1e { return Some(None); }
    let enc = match enc_off {
        0 => table_enc(&STANDARD),
        1 => table_enc(&FOFI_EXPERT),
        _ => {
            let (mut e, mut pos) = (vec![None; 256], enc_off);
            let fmt = c.u8_at(pos); pos += 1;
            if !c.ok { return None; }
            if fmt & 0x7f == 0 {
                let n_codes = (1 + c.u8_at(pos)).min(n_glyphs); pos += 1;
                if !c.ok { return None; }
                for i in 1..n_codes {
                    let code = c.u8_at(pos); pos += 1;
                    if !c.ok { return None; }
                    let sid = charset.get(i as usize).copied().unwrap_or(0) as i32;
                    e[code as usize] = Some(c.get_string(sid, &string_idx));
                }
            } else if fmt & 0x7f == 1 {
                let n_ranges = c.u8_at(pos); pos += 1;
                if !c.ok { return None; }
                let mut n_codes = 1;
                for _ in 0..n_ranges {
                    let (mut code, n_left) = (c.u8_at(pos), c.u8_at(pos + 1)); pos += 2;
                    if !c.ok { return None; }
                    for _ in 0..=n_left {
                        if n_codes >= n_glyphs { break; }
                        if code < 256 {
                            let sid = charset.get(n_codes as usize).copied().unwrap_or(0) as i32;
                            e[code as usize] = Some(c.get_string(sid, &string_idx));
                        }
                        n_codes += 1; code += 1;
                    }
                }
            }
            if fmt & 0x80 != 0 {
                let n_sups = c.u8_at(pos); pos += 1;
                if !c.ok { return None; }
                for _ in 0..n_sups {
                    let code = c.u8_at(pos); pos += 1;
                    if !c.ok { return None; }
                    let sid = c.u16be(pos); pos += 2;
                    if !c.ok { return None; }
                    e[code as usize] = Some(c.get_string(sid, &string_idx));
                }
            }
            e
        }
    };
    c.ok.then_some(Some(enc))
}
