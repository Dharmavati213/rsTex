//! `pkin.c` PK font reader and `.pgc` helpers (`writet3.c`).

use crate::FontError;
use crate::cstr::{Scan, push_g};

#[derive(Clone, Debug, Default)]
pub struct CharDesc {
    pub charcode: i32, pub cwidth: i32, pub cheight: i32, pub xoff: i32, pub yoff: i32,
    pub xescape: i32, pub raster: Vec<i32>,
}

#[derive(Clone, Copy, PartialEq)]
enum RealFunc { PkPackedNum, Rest }

const GPOWER: [i32; 17] = [0, 1, 3, 7, 15, 31, 63, 127, 255, 511, 1023, 2047, 4095, 8191, 16383, 32767, 65535];

fn gpower(k: i32) -> Result<i32, FontError> {
    usize::try_from(k).ok().and_then(|k| GPOWER.get(k).copied())
        .ok_or_else(|| FontError::new(b"error while unpacking; more bits than required"))
}

struct Pk<'a, 'b> {
    data: &'a [u8], pos: &'b mut usize, inputbyte: i32, flagbyte: i32, bitweight: i32,
    dynf: i32, repeatcount: i32, realfunc: RealFunc, pk_remainder: i64,
}

impl Pk<'_, '_> {
    fn pkbyte(&mut self) -> Result<i32, FontError> {
        match self.data.get(*self.pos) {
            Some(&b) => { *self.pos += 1; Ok(b as i32) }
            None => Err(FontError::new(b"unexpected eof in pk file")),
        }
    }
    fn pkduo(&mut self) -> Result<i32, FontError> {
        let mut i = self.pkbyte()?;
        if i > 127 { i -= 256; }
        Ok(i * 256 + self.pkbyte()?)
    }
    fn pktrio(&mut self) -> Result<i32, FontError> { Ok(self.pkduo()? * 256 + self.pkbyte()?) }
    fn pkquad(&mut self) -> Result<i32, FontError> { Ok(self.pktrio()?.wrapping_mul(256).wrapping_add(self.pkbyte()?)) }

    fn getnyb(&mut self) -> Result<i32, FontError> {
        if self.bitweight == 0 {
            self.bitweight = 16; self.inputbyte = self.pkbyte()?; Ok(self.inputbyte >> 4)
        } else { self.bitweight = 0; Ok(self.inputbyte & 15) }
    }

    fn getbit(&mut self) -> Result<bool, FontError> {
        self.bitweight >>= 1;
        if self.bitweight == 0 { self.inputbyte = self.pkbyte()?; self.bitweight = 128; }
        Ok(self.inputbyte & self.bitweight != 0)
    }

    fn real(&mut self) -> Result<i32, FontError> {
        match self.realfunc { RealFunc::PkPackedNum => self.pkpackednum(), RealFunc::Rest => self.rest() }
    }

    fn pkpackednum(&mut self) -> Result<i32, FontError> {
        let mut i = self.getnyb()?;
        if i == 0 {
            let mut j;
            loop { j = self.getnyb()?; i += 1; if j != 0 { break; } }
            if i > 3 { self.handlehuge(i, j) }
            else {
                for _ in 0..i { j = j * 16 + self.getnyb()?; }
                Ok(j - 15 + (13 - self.dynf) * 16 + self.dynf)
            }
        } else if i <= self.dynf { Ok(i) }
        else if i < 14 { Ok((i - self.dynf - 1) * 16 + self.getnyb()? + self.dynf + 1) }
        else {
            self.repeatcount = if i == 14 { self.pkpackednum()? } else { 1 };
            self.real()
        }
    }

    fn rest(&mut self) -> Result<i32, FontError> {
        if self.pk_remainder < 0 { self.pk_remainder = -self.pk_remainder; Ok(0) }
        else if self.pk_remainder > 4000 { self.pk_remainder = 4000 - self.pk_remainder; Ok(4000) }
        else if self.pk_remainder > 0 {
            let i = self.pk_remainder as i32;
            self.pk_remainder = 0; self.realfunc = RealFunc::PkPackedNum; Ok(i)
        } else { Err(FontError::new(b"shouldn't happen")) }
    }

    fn handlehuge(&mut self, i: i32, k: i32) -> Result<i32, FontError> {
        let mut j = k as i64;
        for _ in 0..i { j = (j << 4) + self.getnyb()? as i64; }
        self.pk_remainder = j - 15 + ((13 - self.dynf) * 16 + self.dynf) as i64;
        self.realfunc = RealFunc::Rest;
        self.rest()
    }

    fn unpack(&mut self, cd: &mut CharDesc) -> Result<(), FontError> {
        let wordwidth = ((cd.cwidth as i64 + 15) / 16) as i16;
        let i = (2 * cd.cheight as i64 * wordwidth as i64).max(2);
        let total = cd.cheight as i64 * wordwidth as i64;
        cd.raster.clear();
        if usize::try_from(2 * i).map_or(true, |n| cd.raster.try_reserve_exact(n).is_err()) {
            return Err(FontError::xmalloc(i as u64 * 8));
        }
        let put = |word: i32, r: &mut Vec<i32>| -> Result<(), FontError> {
            if r.len() as i64 > total { return Err(FontError::new(b"error while unpacking; more bits than required")); }
            r.push(word); Ok(())
        };
        self.realfunc = RealFunc::PkPackedNum;
        self.dynf = self.flagbyte / 16;
        let mut turnon = self.flagbyte & 8 != 0;
        self.bitweight = 0;
        if self.dynf == 14 {
            for _ in 1..=cd.cheight {
                let (mut word, mut ww) = (0, 32768);
                for _ in 1..=cd.cwidth {
                    if self.getbit()? { word += ww; }
                    ww >>= 1;
                    if ww == 0 { put(word, &mut cd.raster)?; word = 0; ww = 32768; }
                }
                if ww != 32768 { put(word, &mut cd.raster)?; }
            }
        } else {
            let (mut rowsleft, mut hbit, mut ww, mut word) = (cd.cheight as i16, cd.cwidth as i16, 16, 0);
            self.repeatcount = 0;
            while rowsleft > 0 {
                let mut count = self.real()?;
                while count != 0 {
                    if count < ww && count < hbit as i32 {
                        if turnon { word += gpower(ww)? - gpower(ww - count)?; }
                        hbit = (hbit as i32 - count) as i16; ww -= count; count = 0;
                    } else if count >= hbit as i32 && hbit as i32 <= ww {
                        if turnon { word += gpower(ww)? - gpower(ww - hbit as i32)?; }
                        put(word, &mut cd.raster)?;
                        for _ in 1..=self.repeatcount {
                            for _ in 1..=wordwidth {
                                let n = cd.raster.len();
                                let w = if n >= wordwidth as usize { cd.raster[n - wordwidth as usize] } else { 0 };
                                put(w, &mut cd.raster)?;
                            }
                        }
                        rowsleft = (rowsleft as i32 - (self.repeatcount + 1)) as i16;
                        self.repeatcount = 0; word = 0; ww = 16; count -= hbit as i32; hbit = cd.cwidth as i16;
                    } else {
                        if turnon { word += gpower(ww)?; }
                        put(word, &mut cd.raster)?;
                        word = 0; count -= ww; hbit = (hbit as i32 - ww) as i16; ww = 16;
                    }
                }
                turnon = !turnon;
            }
            if rowsleft != 0 || hbit as i32 != cd.cwidth {
                return Err(FontError::new(b"error while unpacking; more bits than required"));
            }
            if (cd.raster.len() as i64) < total { cd.raster.resize(total as usize, 0); }
        }
        Ok(())
    }
}

pub fn pk_read_char(data: &[u8], pos: &mut usize, check_preamble: bool, cd: &mut CharDesc) -> Result<bool, FontError> {
    let mut p = Pk {
        data, pos, inputbyte: 0, flagbyte: 0, bitweight: 0, dynf: 0,
        repeatcount: 0, realfunc: RealFunc::PkPackedNum, pk_remainder: 0,
    };
    if check_preamble {
        if p.pkbyte()? != 247 { return Err(FontError::new(b"bad pk file, expected pre")); }
        if p.pkbyte()? != 89 { return Err(FontError::new(b"bad version of pk file")); }
        for _ in 0..p.pkbyte()? { p.pkbyte()?; }
        for _ in 0..4 { p.pkquad()?; }
    }
    loop {
        p.flagbyte = p.pkbyte()?;
        if p.flagbyte == 245 { return Ok(false); }
        if p.flagbyte < 240 {
            let length = match p.flagbyte & 7 {
                0..=3 => {
                    let l = ((p.flagbyte & 7) * 256 + p.pkbyte()? - 3) as i64;
                    cd.charcode = p.pkbyte()?; p.pktrio()?;
                    cd.xescape = p.pkbyte()?; cd.cwidth = p.pkbyte()?; cd.cheight = p.pkbyte()?;
                    cd.xoff = p.pkbyte()?; cd.yoff = p.pkbyte()?;
                    if cd.xoff > 127 { cd.xoff -= 256; }
                    if cd.yoff > 127 { cd.yoff -= 256; }
                    l
                }
                4..=6 => {
                    let l = (p.flagbyte & 3) as i64 * 65536 + p.pkbyte()? as i64 * 256 + p.pkbyte()? as i64 - 4;
                    cd.charcode = p.pkbyte()?; p.pktrio()?;
                    cd.xescape = p.pkduo()?; cd.cwidth = p.pkduo()?; cd.cheight = p.pkduo()?;
                    cd.xoff = p.pkduo()?; cd.yoff = p.pkduo()?;
                    l
                }
                _ => {
                    let l = p.pkquad()? as i64 - 9;
                    cd.charcode = p.pkquad()?; p.pkquad()?; cd.xescape = p.pkquad()?; p.pkquad()?;
                    cd.cwidth = p.pkquad()?; cd.cheight = p.pkquad()?; cd.xoff = p.pkquad()?; cd.yoff = p.pkquad()?;
                    l
                }
            };
            if length <= 0 { return Err(FontError::new(format!("packet length ({length}) too small").as_bytes())); }
            p.unpack(cd)?;
            return Ok(true);
        }
        match p.flagbyte {
            240..=243 => {
                let mut k = 0i64;
                if p.flagbyte == 243 { k = p.pkbyte()? as i64; if k > 127 { k -= 256; } }
                if p.flagbyte >= 242 { k = k * 256 + p.pkbyte()? as i64; }
                if p.flagbyte >= 241 { k = k * 256 + p.pkbyte()? as i64; }
                k = k * 256 + p.pkbyte()? as i64;
                for _ in 0..k { p.pkbyte()?; }
            }
            244 => { p.pkquad()?; }
            246 => {}
            _ => return Err(FontError::new(format!("unexpected command ({})", p.flagbyte).as_bytes())),
        }
    }
}

pub fn pgc_glyph_preamble(line: &[u8]) -> Option<[i32; 8]> {
    let (mut s, mut out) = (Scan::new(line, 0), [0; 8]);
    for x in &mut out { *x = s.int(0, usize::MAX)? as i32; }
    Some(out)
}

pub fn pgc_font_scale(line: &[u8]) -> Option<f32> { Scan::new(line, 0).float() }

pub fn pgc_print_g(x: f32) -> Vec<u8> { let mut b = Vec::new(); push_g(&mut b, x as f64); b }
