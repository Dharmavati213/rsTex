//! `mapfile.c`: map-line parser and validation.

use crate::cstr::*;
use crate::enc::append_char_to_buf;
use crate::{FD_FLAGS_NOT_SET_IN_MAPLINE, FontError};

type R<T> = Result<T, FontError>;
const FM_BUF_SIZE: usize = 1024;
const MAPFILE_C: &str = "../../../texk/web2c/pdftexdir/mapfile.c";

const F_INCLUDED: u16 = 0x01;
pub const F_SUBSETTED: u16 = 0x02;
pub const F_STDT1FONT: u16 = 0x04;
pub const F_SUBFONT: u16 = 0x08;
pub const F_TYPE1: u16 = 0x10;
pub const F_TRUETYPE: u16 = 0x20;
pub const F_OTF: u16 = 0x40;
pub const F_PK: u16 = 0x80;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FmEntry<'a> {
    pub tfm_name: &'a [u8], pub ps_name: Option<&'a [u8]>, pub fd_flags: i32,
    pub slant: i64, pub extend: i64, pub encname: Option<&'a [u8]>,
    pub ff_name: Option<&'a [u8]>, pub ty: u16, pub pid: i16, pub eid: i16,
}

impl FmEntry<'_> {
    pub fn is_included(&self) -> bool { self.ty & F_INCLUDED != 0 }
    pub fn is_subsetted(&self) -> bool { self.ty & F_SUBSETTED != 0 }
    pub fn is_std_t1font(&self) -> bool { self.ty & F_STDT1FONT != 0 }
    pub fn is_type1(&self) -> bool { self.ty & F_TYPE1 != 0 }
    pub fn is_truetype(&self) -> bool { self.ty & F_TRUETYPE != 0 }
    pub fn is_opentype(&self) -> bool { self.ty & F_OTF != 0 }
    fn is_pk(&self) -> bool { self.ty & F_PK != 0 }
    fn is_reencoded(&self) -> bool { self.encname.is_some() }
    fn is_fontfile(&self) -> bool { self.ff_name.is_some() }
    pub fn is_t1fontfile(&self) -> bool { self.is_fontfile() && self.is_type1() }
    pub fn is_builtin(&self) -> bool { !self.is_fontfile() }
}

#[derive(Debug)]
pub struct FmScan<'a> { pub entry: Option<FmEntry<'a>>, pub warnings: Vec<Vec<u8>> }

pub(crate) fn check_std_t1font(s: &[u8]) -> i32 {
    const NAMES: [&[u8]; 14] = [
        b"Courier", b"Courier-Bold", b"Courier-Oblique", b"Courier-BoldOblique",
        b"Helvetica", b"Helvetica-Bold", b"Helvetica-Oblique", b"Helvetica-BoldOblique",
        b"Symbol", b"Times-Roman", b"Times-Bold", b"Times-Italic", b"Times-BoldItalic", b"ZapfDingbats",
    ];
    const INDEX: [i32; 22] = [-1, -1, -1, -1, -1, -1, 8, 0, -1, 4, 10, 9, -1, -1, 5, 2, 12, 6, -1, 3, -1, 7];
    let n = s.len();
    if n > 21 { return -1; }
    let k = if n == 12 {
        match s[0] { b'C' => 1, b'T' => 11, b'Z' => 13, _ => return -1 }
    } else { INDEX[n] };
    if k > -1 && NAMES[k as usize] == s { k } else { -1 }
}

pub fn fm_read_line<'b>(data: &[u8], pos: &mut usize, buf: &'b mut [u8]) -> R<Option<&'b [u8]>> {
    if *pos >= data.len() { return Ok(None); }
    let (mut p, lim) = (0, buf.len().min(FM_BUF_SIZE));
    loop {
        let mut c = match data.get(*pos) { Some(&b) => { *pos += 1; b as i32 } None => -1 };
        p = append_char_to_buf(&mut c, p, &mut buf[..lim], MAPFILE_C, 440)?;
        if c == 10 { break; }
    }
    Ok(Some(&buf[..p - 1]))
}

fn read_field(line: &[u8], r: &mut usize, src_line: u32) -> R<(usize, usize)> {
    let start = *r;
    while !matches!(at(line, *r), b' ' | b'<' | b'"' | 0) {
        if *r - start + 1 > FM_BUF_SIZE { return Err(FontError::overflow(MAPFILE_C, src_line)); }
        *r += 1;
    }
    let end = *r;
    if at(line, *r) == b' ' { *r += 1; }
    Ok((start, end))
}

fn fm_float_param(d: f32) -> i64 {
    let d = (d as f64 * 1000.0) as f32;
    dtol(if d > 0.0 { d as f64 + 0.5 } else { d as f64 - 0.5 })
}

pub fn fm_scan_line(line: &[u8]) -> R<FmScan<'_>> {
    let mut warnings = Vec::new();
    match fm_scan_body(line, &mut warnings) {
        Ok(entry) => Ok(FmScan { entry, warnings }),
        Err(mut e) => { e.warnings = warnings; Err(e) }
    }
}

fn fm_scan_body<'a>(line: &'a [u8], warnings: &mut Vec<Vec<u8>>) -> R<Option<FmEntry<'a>>> {
    if matches!(at(line, 0), 0 | 10 | b'*' | b'#' | b';' | b'%') { return Ok(None); }
    let mut fm = FmEntry {
        tfm_name: &[], ps_name: None, fd_flags: FD_FLAGS_NOT_SET_IN_MAPLINE,
        slant: 0, extend: 0, encname: None, ff_name: None, ty: 0, pid: -1, eid: -1,
    };
    let (mut r, mut tfm_null, mut u, mut v) = (0, true, 0u8, 0u8);
    'done: {
        let (a, b) = read_field(line, &mut r, 455)?;
        if b > a { fm.tfm_name = &line[a..b]; tfm_null = false; }
        if at(line, r) == 0 { break 'done; }
        tfm_null = false;
        if !at(line, r).is_ascii_digit() {
            let (a, b) = read_field(line, &mut r, 460)?;
            if b > a { fm.ps_name = Some(&line[a..b]); }
            if at(line, r) == 0 { break 'done; }
        }
        if at(line, r).is_ascii_digit() {
            let mut s = r;
            while at(line, s).is_ascii_digit() { s += 1; }
            if matches!(at(line, s), b' ' | b'"' | b'<' | 0) {
                fm.fd_flags = Scan::new(line, r).int(10, usize::MAX).unwrap_or(0) as i32;
                r = s;
            }
        }
        loop {
            if at(line, r) == b' ' { r += 1; }
            match at(line, r) {
                0 => break 'done,
                b'"' => {
                    r += 1; u = 0; v = 0;
                    loop {
                        if at(line, r) == b' ' { r += 1; }
                        let mut sc = Scan::new(line, r);
                        if let Some(d) = sc.float() {
                            sc.skip_ws();
                            let mut s = sc.i;
                            if s > 0 && matches!(at(line, s - 1), b'E' | b'e') { s -= 1; }
                            if str_prefix(line, s, b"SlantFont") { fm.slant = fm_float_param(d); r = s + 9; }
                            else if str_prefix(line, s, b"ExtendFont") {
                                fm.extend = fm_float_param(d);
                                if fm.extend == 1000 { fm.extend = 0; }
                                r = s + 10;
                            } else {
                                r = s;
                                while !matches!(at(line, r), b' ' | b'"' | 0) { r += 1; }
                                warn_entry(warnings, &[
                                    b"invalid entry for `", fm.tfm_name, b"': unknown name `",
                                    &line[s.min(line.len())..r.min(line.len())], b"' ignored",
                                ]);
                            }
                        } else {
                            while !matches!(at(line, r), b' ' | b'"' | 0) { r += 1; }
                        }
                        if at(line, r) != b' ' { break; }
                    }
                    if at(line, r) == b'"' { r += 1; continue; }
                    warn_entry(warnings, &[b"invalid entry for `", fm.tfm_name, b"': closing quote missing"]);
                    return Ok(None);
                }
                b'P' => {
                    let mut sc = Scan::new(line, r);
                    if sc.lit(b"PidEid=")
                        && let Some(a) = sc.int(0, usize::MAX)
                        && sc.lit(b", ")
                        && let Some(b) = sc.int(0, usize::MAX)
                    {
                        sc.skip_ws();
                        fm.pid = a as i32 as i16; fm.eid = b as i32 as i16; r = sc.i;
                        continue;
                    }
                }
                _ => {}
            }
            let (mut a, mut b) = (0u8, 0u8);
            if at(line, r) == b'<' {
                a = b'<'; r += 1;
                if matches!(at(line, r), b'<' | b'[') { b = at(line, r); r += 1; }
            }
            let (fa, fb) = read_field(line, &mut r, 531)?;
            let field = &line[fa..fb];
            if field.len() > 4 && ascii_ieq(&field[field.len() - 4..], b".enc") {
                fm.encname = Some(field); u = 0; v = 0;
            } else if !field.is_empty() {
                if a == b'<' || u == b'<' {
                    fm.ty |= F_INCLUDED;
                    if (a == b'<' && b == 0) || (a == 0 && v == 0) { fm.ty |= F_SUBSETTED; }
                }
                fm.ff_name = Some(field);
                if at(line, r) == 0 { break 'done; }
                u = 0; v = 0;
            } else { u = a; v = b; }
        }
    }
    if let Some(ps) = fm.ps_name && check_std_t1font(ps) >= 0 { fm.ty |= F_STDT1FONT; }
    fm.ty |= match fm.ff_name {
        Some(ff) if ff.len() > 3 => {
            let ext = &ff[ff.len() - 4..];
            if ascii_ieq(ext, b".ttf") || ascii_ieq(ext, b".ttc") { F_TRUETYPE }
            else if ascii_ieq(ext, b".otf") { F_OTF }
            else { F_TYPE1 }
        }
        _ => if fm.ps_name.is_none() { F_PK } else { F_TYPE1 },
    };
    if tfm_null { return Err(FontError::assertion(MAPFILE_C, 286, "check_fm_entry", "fm->tfm_name")); }
    if check_fm_entry(&mut fm, warnings) != 0 { return Ok(None); }
    Ok(Some(fm))
}

fn warn_entry(w: &mut Vec<Vec<u8>>, parts: &[&[u8]]) { w.push(crate::truncate_message(parts.concat())); }
fn g_thousandths(v: i64) -> Vec<u8> { let mut b = Vec::new(); push_g(&mut b, v as f64 / 1000.0); b }

fn check_fm_entry(fm: &mut FmEntry<'_>, w: &mut Vec<Vec<u8>>) -> i32 {
    let mut a = 0;
    if fm.is_fontfile() && !fm.is_included() {
        warn_entry(w, &[b"ambiguous entry for `", fm.tfm_name, b"': font file present but not included, will be treated as font file not present"]);
        fm.ff_name = None;
    }
    if fm.tfm_name.is_empty() { warn_entry(w, &[b"invalid map entry: tfm missing"]); a += 1; }
    if fm.is_truetype() && fm.is_reencoded() && !fm.is_subsetted() {
        warn_entry(w, &[b"invalid entry for `", fm.tfm_name, b"': only subsetted TrueType fonts can be reencoded"]); a += 2;
    }
    if (fm.slant != 0 || fm.extend != 0) && (fm.tfm_name.is_empty() || !(fm.is_t1fontfile() && fm.is_included())) {
        warn_entry(w, &[b"invalid entry for `", fm.tfm_name, b"': SlantFont/ExtendFont can be used only with embedded Type1 fonts"]); a += 4;
    }
    if (fm.slant as i32).wrapping_abs() > 1000 {
        warn_entry(w, &[b"invalid entry for `", fm.tfm_name, b"': SlantFont value too big: ", &g_thousandths(fm.slant)]); a += 8;
    }
    if (fm.extend as i32).wrapping_abs() > 2000 {
        warn_entry(w, &[b"invalid entry for `", fm.tfm_name, b"': ExtendFont value too big: ", &g_thousandths(fm.extend)]); a += 16;
    }
    if fm.pid != -1 && !(fm.is_truetype() && fm.is_subsetted() && !fm.is_reencoded()) {
        warn_entry(w, &[b"invalid entry for `", fm.tfm_name, b"': PidEid can be used only with subsetted non-reencoded TrueType fonts"]); a += 32;
    }
    if let (Some(ff), true) = (fm.ff_name, fm.is_pk()) {
        warn_entry(w, &[b"invalid entry for `", fm.tfm_name, b"': FontFile cannot be specified for bitmap PK font: ", ff]); a += 64;
    }
    if let (Some(ps), true) = (fm.ps_name, fm.is_pk()) {
        warn_entry(w, &[b"invalid entry for `", fm.tfm_name, b"': PsName cannot be specified for bitmap PK font: ", ps]); a += 128;
    }
    a
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum FmMode { DupIgnore, Replace, Delete }

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum MapType { MapFile, MapLine }

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct MapItem<'a> { pub mode: FmMode, pub flush_default: bool, pub item: &'a [u8] }

pub fn process_map_item(s: &[u8], ty: MapType) -> MapItem<'_> {
    let mut i = usize::from(at(s, 0) == b' ');
    let mut flush_default = false;
    let mode = match at(s, i) {
        b'+' => { i += 1; FmMode::DupIgnore }
        b'=' => { i += 1; FmMode::Replace }
        b'-' => { i += 1; FmMode::Delete }
        _ => { flush_default = true; FmMode::DupIgnore }
    };
    if at(s, i) == b' ' { i += 1; }
    let start = i.min(s.len());
    let mut p = start;
    match ty {
        MapType::MapFile => while at(s, p) != 0 && at(s, p) != b' ' { p += 1; },
        MapType::MapLine => while at(s, p) != 0 { p += 1; },
    }
    MapItem { mode, flush_default, item: &s[start..p] }
}
