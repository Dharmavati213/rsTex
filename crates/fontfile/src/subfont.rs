//! `subfont.c`: `.sfd` files and `tfm@sfd@` map-line form.

use crate::FontError;
use crate::cstr::*;
use crate::enc::{append_char_to_buf, append_eol};

type R<T> = Result<T, FontError>;
const SFD_BUF_SIZE: usize = 256;
const SUBFONT_C: &str = "../../../texk/web2c/pdftexdir/subfont.c";

#[derive(Clone)]
pub struct Subfont { pub infix: Vec<u8>, pub charcodes: Box<[i64; 256]> }

#[derive(Clone, Default)]
pub struct Sfd { pub subfonts: Vec<Subfont> }

struct Reader<'a> { data: &'a [u8], pos: usize, eof: bool, line: [u8; SFD_BUF_SIZE] }

impl Reader<'_> {
    fn getline(&mut self, expect_eof: bool) -> R<()> {
        loop {
            if self.eof { return if expect_eof { Ok(()) } else { Err(FontError::new(b"unexpected end of file")) }; }
            let mut p = 0;
            loop {
                let mut c = match self.data.get(self.pos) { Some(&b) => { self.pos += 1; b as i32 } None => { self.eof = true; -1 } };
                p = append_char_to_buf(&mut c, p, &mut self.line, SUBFONT_C, 95)?;
                if c == 10 { break; }
            }
            p = append_eol(p, &mut self.line, SUBFONT_C, 97)?;
            if p >= 2 && self.line[0] != b'#' { return Ok(()); }
        }
    }
}

fn invalid(what: &[u8], rest: &[u8]) -> FontError { FontError::new(&[what, rest].concat()) }

pub fn read_sfd(data: &[u8]) -> R<Sfd> {
    let (mut rd, mut list) = (Reader { data, pos: 0, eof: false, line: [0; SFD_BUF_SIZE] }, Vec::new());
    while !rd.eof {
        rd.getline(true)?;
        if rd.line[0] == 10 { break; }
        let mut codes = Box::new([-1i64; 256]);
        let mut sc = Scan::new(&rd.line, 0);
        let word = sc.word(usize::MAX);
        sc.skip_ws();
        let infix = word.map_or_else(Vec::new, |(a, b)| rd.line[a..b].to_vec());
        let (mut p, mut k) = (sc.i, 0i64);
        loop {
            match at(&rd.line, p) {
                b'\\' => { rd.getline(false)?; p = 0; continue; }
                0 => break,
                _ => {}
            }
            let mut sc = Scan::new(&rd.line, p);
            let Some(mut i) = sc.int(0, usize::MAX) else { return Err(invalid(b"invalid token:\n", cstr(&rd.line, p))); };
            sc.skip_ws(); p = sc.i;
            match at(&rd.line, p) {
                b':' => { k = i; p += 1; }
                b'_' => {
                    let mut sc = Scan::new(&rd.line, p + 1);
                    let Some(j) = sc.int(0, usize::MAX) else { return Err(invalid(b"invalid token:\n", cstr(&rd.line, p))); };
                    sc.skip_ws();
                    if i > j || k + (j - i) > 255 || k < 0 { return Err(invalid(b"invalid range:\n", cstr(&rd.line, p))); }
                    while i <= j { codes[k as usize] = i; k += 1; i += 1; }
                    p = sc.i;
                }
                _ => {
                    if !(0..256).contains(&k) { return Err(invalid(b"invalid range:\n", cstr(&rd.line, p))); }
                    codes[k as usize] = i; k += 1;
                }
            }
        }
        list.push(Subfont { infix, charcodes: codes });
    }
    list.reverse();
    Ok(Sfd { subfonts: list })
}

pub fn subfont_parts(tfm_name: &[u8]) -> Option<(&[u8], &[u8])> {
    let q = tfm_name.iter().position(|&c| c == b'@')?;
    let r = q + 1 + tfm_name[q + 1..].iter().position(|&c| c == b'@')?;
    (q != 0 && r > q + 1 && r == tfm_name.len() - 1).then_some((&tfm_name[..q], &tfm_name[q + 1..r]))
}
