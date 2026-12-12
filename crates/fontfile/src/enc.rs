//! `load_enc_file` (writet1.c) and `/Differences` (writeenc.c).

use crate::cstr::*;
use crate::{CodeSet, FontError, GlyphNames};

type R<T> = Result<T, FontError>;
const ENC_BUF_SIZE: usize = 0x1000;
const WRITET1_C: &str = "../../../texk/web2c/pdftexdir/writet1.c";

pub(crate) fn append_char_to_buf(c: &mut i32, p: usize, buf: &mut [u8], file: &str, line: u32) -> R<usize> {
    if *c == 9 { *c = 32; }
    if *c == 13 || *c == -1 { *c = 10; }
    if *c != 32 || (p > 0 && buf[p - 1] != 32) {
        if p + 1 > buf.len() { return Err(FontError::overflow(file, line)); }
        buf[p] = *c as u8;
        return Ok(p + 1);
    }
    Ok(p)
}

pub(crate) fn append_eol(mut p: usize, buf: &mut [u8], file: &str, line: u32) -> R<usize> {
    if p + 2 > buf.len() { return Err(FontError::overflow(file, line)); }
    if p > 1 && buf[p - 1] != 10 { buf[p] = 10; p += 1; }
    if p > 2 && buf[p - 2] == 32 { buf[p - 2] = 10; p -= 1; }
    buf[p] = 0;
    Ok(p)
}

struct Enc<'a> { data: &'a [u8], pos: usize, eof: bool, line: Vec<u8> }

impl Enc<'_> {
    #[inline] fn getchar(&mut self) -> i32 {
        match self.data.get(self.pos) { Some(&c) => { self.pos += 1; c as i32 } None => { self.eof = true; -1 } }
    }
    fn getline(&mut self) -> R<()> {
        loop {
            if self.eof { return Err(FontError::new(b"unexpected end of file")); }
            let mut p = 0;
            loop {
                let mut c = self.getchar();
                p = append_char_to_buf(&mut c, p, &mut self.line, WRITET1_C, 223)?;
                if c == 10 { break; }
            }
            p = append_eol(p, &mut self.line, WRITET1_C, 225)?;
            if p >= 2 && self.line[0] != b'%' { return Ok(()); }
        }
    }
    fn quoted(&self) -> &[u8] {
        let l = cstr(&self.line, 0);
        l.strip_suffix(b"\n").unwrap_or(l)
    }
}

pub fn load_enc_file(data: &[u8]) -> R<GlyphNames> {
    let (mut e, mut names) = (Enc { data, pos: 0, eof: false, line: vec![0; ENC_BUF_SIZE] }, GlyphNames::new());
    e.getline()?;
    let Some(mut r) = (if e.line[0] == b'/' { strchr(&e.line, 0, b'[') } else { None }) else {
        return Err(FontError::new(&[b"invalid encoding vector (a name or `[' missing): `", e.quoted(), b"'"].concat()));
    };
    let mut names_count = 0;
    r += 1;
    if at(&e.line, r) == b' ' { r += 1; }
    loop {
        while at(&e.line, r) == b'/' {
            r += 1;
            let start = r;
            while r < e.line.len() && !matches!(at(&e.line, r), b' ' | 10 | b']' | b'/') { r += 1; }
            let name = cstr(&e.line[..r], start);
            if at(&e.line, r) == b' ' { r += 1; }
            if names_count > 255 { return Err(FontError::new(b"encoding vector contains more than 256 names")); }
            if name != b".notdef" { names.set(names_count, name); }
            names_count += 1;
        }
        if !matches!(at(&e.line, r), 10 | b'%') {
            if str_prefix(&e.line, r, b"] def") { return Ok(names); }
            return Err(FontError::new(&[b"invalid encoding vector: a name or `] def' expected: `", e.quoted(), b"'"].concat()));
        }
        e.getline()?;
        r = 0;
    }
}

pub fn write_enc_differences(names: &GlyphNames, tx_codes: &CodeSet, out: &mut Vec<u8>) {
    let mut i_old = -2i32;
    for i in 0..256 {
        if !tx_codes.contains(i) { continue; }
        if i as i32 != i_old + 1 {
            if i_old != -2 { out.push(b' '); }
            push_i64(out, i as i64);
        }
        out.push(b'/'); out.extend_from_slice(names.name(i));
        i_old = i as i32;
    }
}
