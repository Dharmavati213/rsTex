//! writepng.c + libpng 1.6.59 subset for `read_png_info` and `write_png`.

use crate::out::{ObjNo, Op, SlotAlloc, Writer};
use crate::{Fail, IMAGE_COLOR_B, IMAGE_COLOR_C, IMAGE_COLOR_I};
use zlib_rs::{Inflate, InflateFlush, Status};

const COLOR_GRAY: u8 = 0;
const COLOR_RGB: u8 = 2;
const COLOR_PALETTE: u8 = 3;
const COLOR_GRAY_ALPHA: u8 = 4;
const COLOR_RGB_ALPHA: u8 = 6;
const MASK_COLOR: u8 = 2;
const MASK_ALPHA: u8 = 4;

const FP_1: i32 = 100000;
const GAMMA_THRESHOLD_FIXED: i32 = 5000;
const GAMMA_SRGB_INVERSE: i32 = 45455;
const LIB_GAMMA_MIN: i32 = 1000;
const LIB_GAMMA_MAX: i32 = 10000000;
const MAX_GAMMA_8: u32 = 11;
const USER_WIDTH_MAX: u32 = 1000000;
const USER_HEIGHT_MAX: u32 = 1000000;
const USER_CHUNK_MALLOC_MAX: u32 = 8000000;
const IDAT_READ_SIZE: usize = 8192;
const LZ77_MIN: u32 = 11;

const HAVE_IHDR: u32 = 0x01;
const HAVE_PLTE: u32 = 0x02;
const HAVE_IDAT: u32 = 0x04;
const AFTER_IDAT: u32 = 0x08;
const H_COL: u32 = HAVE_PLTE | HAVE_IDAT;

const fn chunk(n: &[u8; 4]) -> u32 { u32::from_be_bytes(*n) }
const C_IHDR: u32 = chunk(b"IHDR"); const C_PLTE: u32 = chunk(b"PLTE"); const C_IDAT: u32 = chunk(b"IDAT");
const C_IEND: u32 = chunk(b"IEND"); const C_TRNS: u32 = chunk(b"tRNS"); const C_CHRM: u32 = chunk(b"cHRM");
const C_GAMA: u32 = chunk(b"gAMA"); const C_ICCP: u32 = chunk(b"iCCP"); const C_SBIT: u32 = chunk(b"sBIT");
const C_SRGB: u32 = chunk(b"sRGB"); const C_CICP: u32 = chunk(b"cICP"); const C_MDCV: u32 = chunk(b"mDCV");
const C_EXIF: u32 = chunk(b"eXIf"); const C_CLLI: u32 = chunk(b"cLLI"); const C_TEXT: u32 = chunk(b"tEXt");
const C_ZTXT: u32 = chunk(b"zTXt"); const C_ITXT: u32 = chunk(b"iTXt"); const C_BKGD: u32 = chunk(b"bKGD");
const C_HIST: u32 = chunk(b"hIST"); const C_PHYS: u32 = chunk(b"pHYs"); const C_SPLT: u32 = chunk(b"sPLT");
const C_TIME: u32 = chunk(b"tIME"); const C_OFFS: u32 = chunk(b"oFFs"); const C_PCAL: u32 = chunk(b"pCAL");
const C_SCAL: u32 = chunk(b"sCAL");

const V_CHRM: u32 = 1 << 0; const V_ICCP: u32 = 1 << 1; const V_SBIT: u32 = 1 << 2; const V_SRGB: u32 = 1 << 3;
const V_BKGD: u32 = 1 << 4; const V_HIST: u32 = 1 << 5; const V_TRNS: u32 = 1 << 6; const V_SPLT: u32 = 1 << 7;
const V_GAMA: u32 = 1 << 8; const V_PHYS: u32 = 1 << 9;
const SEEN_TRNS: u32 = 1 << 0;
const SEEN_BKGD: u32 = 1 << 10;

fn png_error() -> Fail { Fail::new("libpng: internal error") }
fn u32_be(b: &[u8]) -> u32 { u32::from_be_bytes(b[..4].try_into().unwrap()) }
fn u16_be(b: &[u8]) -> u16 { u16::from_be_bytes(b[..2].try_into().unwrap()) }

fn rowbytes(pixel_depth: u32, width: u32) -> usize {
    if pixel_depth >= 8 { width as usize * (pixel_depth >> 3) as usize }
    else { (width as usize * pixel_depth as usize + 7) >> 3 }
}

#[derive(Clone, Debug, Default)]
pub struct PngInfo {
    pub width: u32, pub height: u32, pub x_res: i32, pub y_res: i32, pub img_color: i32, pub bit_depth: u8,
    color_type: u8, interlace_type: u8, pixel_depth: u32, channels: u32, valid: u32,
    gamma: i32, chunk_gamma: i32, palette: Vec<[u8; 3]>, trans_alpha: Vec<u8>, num_trans: u32,
    trans_gray: u16, trans_rgb: [u16; 3], sig_gray: u8, sig_rgb: [u8; 3], idat_data: usize, idat_size: u32,
}

impl PngInfo {
    pub fn wants_page_group(&self, pdf_major: i32, pdf_minor: i32) -> bool {
        (pdf_major > 1 || pdf_minor >= 4) && matches!(self.color_type, COLOR_GRAY_ALPHA | COLOR_RGB_ALPHA)
    }
}

struct Input<'a> { d: &'a [u8], pos: usize, crc: u32, chunk_name: u32 }

impl<'a> Input<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Fail> {
        if n > self.d.len() - self.pos.min(self.d.len()) { return Err(png_error()); }
        let s = &self.d[self.pos..self.pos + n]; self.pos += n; Ok(s)
    }
    fn crc_read(&mut self, n: usize) -> Result<&'a [u8], Fail> {
        let s = self.take(n)?; self.crc = zlib_rs::crc32::crc32(self.crc, s); Ok(s)
    }
    fn read_chunk_header(&mut self) -> Result<u32, Fail> {
        let b = self.take(8)?;
        let (length, name) = (u32_be(b), u32_be(&b[4..]));
        if length > 0x7fffffff { return Err(png_error()); }
        self.chunk_name = name;
        self.crc = zlib_rs::crc32::crc32(0, &name.to_be_bytes());
        if !check_chunk_name(name) { return Err(png_error()); }
        Ok(length)
    }
    fn crc_error_after(&mut self, skip: usize) -> Result<bool, Fail> {
        let s = self.take(skip)?; self.crc = zlib_rs::crc32::crc32(self.crc, s);
        Ok(u32_be(self.take(4)?) != self.crc)
    }
    fn crc_finish(&mut self, skip: usize) -> Result<bool, Fail> {
        let bad = self.crc_error_after(skip)?;
        if bad && !ancillary(self.chunk_name) { return Err(png_error()); }
        Ok(bad)
    }
    fn crc_finish_ancillary(&mut self, skip: usize) -> Result<(), Fail> { self.crc_error_after(skip)?; Ok(()) }
}

fn ancillary(name: u32) -> bool { name & 0x20000000 != 0 }

fn check_chunk_name(name: u32) -> bool {
    let mut n = name & !u32::from_be_bytes([32, 32, 0, 32]);
    let mut t = (n & !0x1f1f1f1fu32) ^ 0x40404040;
    n = n.wrapping_sub(u32::from_be_bytes([65, 65, 65, 65]));
    t |= n;
    n = n.wrapping_sub(u32::from_be_bytes([25, 25, 25, 26]));
    (t | !n) & 0xe0e0e0e0 == 0
}

struct IncInflate<'a> { input: &'a [u8], z: Inflate, used: usize, ended: bool }

impl<'a> IncInflate<'a> {
    fn new(input: &'a [u8]) -> Self { IncInflate { input, z: Inflate::new(true, 15), used: 0, ended: false } }
    fn read(&mut self, dst: &mut [u8]) -> usize {
        let mut got = 0;
        while !self.ended && got < dst.len() {
            let (i0, o0) = (self.z.total_in(), self.z.total_out());
            let r = self.z.decompress(&self.input[self.used..], &mut dst[got..], InflateFlush::SyncFlush);
            self.used += (self.z.total_in() - i0) as usize;
            got += (self.z.total_out() - o0) as usize;
            match r {
                Ok(Status::Ok) if self.z.total_in() != i0 || self.z.total_out() != o0 => {}
                _ => { self.ended = true; break; }
            }
        }
        got
    }
}

fn icc_check_header(len: u32, p: &[u8], color_type: u8) -> bool {
    let u = |i: usize| u32_be(&p[i..]);
    if !(132..=USER_CHUNK_MALLOC_MAX).contains(&len) || u(0) != len || (p[8] > 3 && len & 3 != 0) { return false; }
    let tc = u(128);
    if tc > 357913930 || len < 132 + 12 * tc || u(64) >= 0xffff || u(36) != 0x61637370 { return false; }
    match u(16) {
        0x52474220 if color_type & MASK_COLOR != 0 => {}
        0x47524159 if color_type & MASK_COLOR == 0 => {}
        _ => return false,
    }
    !matches!(u(12), 0x61627374 | 0x6c696e6b) && matches!(u(20), 0x58595a20 | 0x4c616220)
}

fn handle_iccp(inp: &mut Input<'_>, length: u32, color_type: u8) -> Result<bool, Fail> {
    let (read_len, chunk_start) = (length.min(81) as usize, inp.pos);
    let keyword = inp.crc_read(read_len)?;
    let rest = length - read_len as u32;
    if rest < LZ77_MIN { inp.crc_finish(rest as usize)?; return Ok(false); }
    let kw_len = keyword.iter().take(80).position(|&c| c == 0).unwrap_or(read_len.min(80));
    let ok = (|| -> bool {
        if !(1..=79).contains(&kw_len) || kw_len + 1 >= read_len || keyword[kw_len + 1] != 0 { return false; }
        let (start, avail) = (inp.pos, rest as usize);
        if avail > inp.d.len() - start.min(inp.d.len()) { return false; }
        let mut inc = IncInflate::new(&inp.d[chunk_start + kw_len + 2..start + avail]);
        let mut hdr = [0u8; 132];
        if inc.read(&mut hdr) != 132 { return false; }
        let plen = u32_be(&hdr);
        if !icc_check_header(plen, &hdr, color_type) { return false; }
        let tc = u32_be(&hdr[128..]) as usize;
        let tlen = 12 * tc;
        let mut table = vec![0u8; tlen];
        if inc.read(&mut table) != tlen { return false; }
        for t in 0..tc {
            let (s, l) = (u32_be(&table[12 * t + 4..]), u32_be(&table[12 * t + 8..]));
            if s > plen || l > plen - s { return false; }
        }
        let (mut rem, mut scratch) = (plen as usize - 132 - tlen, [0u8; 4096]);
        while rem > 0 {
            let want = rem.min(scratch.len());
            let got = inc.read(&mut scratch[..want]);
            if got < want { return false; }
            rem -= got;
        }
        true
    })();
    inp.crc_finish_ancillary(rest as usize)?;
    Ok(ok)
}

pub fn read_png_info(data: &[u8]) -> Result<PngInfo, Fail> {
    let mut inp = Input { d: data, pos: 0, crc: 0, chunk_name: 0 };
    if inp.take(8)? != b"\x89PNG\r\n\x1a\n" { return Err(png_error()); }
    let (mut info, mut mode, mut seen_cicp, mut seen) = (PngInfo::default(), 0u32, false, 0u32);
    loop {
        let length = inp.read_chunk_header()?;
        let name = inp.chunk_name;
        if name == C_IDAT {
            if mode & HAVE_IHDR == 0 || (info.color_type == COLOR_PALETTE && mode & HAVE_PLTE == 0) { return Err(png_error()); }
            info.idat_data = inp.pos; info.idat_size = length;
            break;
        }
        // (before, after, multiple, min_len, max_len, seen_bit)
        let rule: Option<(u32, u32, bool, u32, u32, u32)> = match name {
            C_IHDR => Some((HAVE_IHDR, 0, false, 13, 13, 0)),
            C_PLTE => Some((0, HAVE_IHDR, true, 0, u32::MAX, 0)),
            C_IEND => Some((0, AFTER_IDAT, false, 0, u32::MAX, 1 << 17)),
            C_TRNS => Some((HAVE_IDAT, HAVE_IHDR, false, 0, 256, 1 << 0)),
            C_CHRM => Some((H_COL, HAVE_IHDR, false, 32, 32, 1 << 1)),
            C_GAMA => Some((H_COL, HAVE_IHDR, false, 4, 4, 1 << 2)),
            C_ICCP => Some((H_COL, HAVE_IHDR, false, 3 + LZ77_MIN, u32::MAX, 1 << 3)),
            C_SBIT => Some((H_COL, HAVE_IHDR, false, 1, 4, 1 << 4)),
            C_SRGB => Some((H_COL, HAVE_IHDR, false, 1, 1, 1 << 5)),
            C_CICP => Some((H_COL, HAVE_IHDR, false, 4, 4, 1 << 6)),
            C_MDCV => Some((H_COL, HAVE_IHDR, false, 24, 24, 1 << 7)),
            C_EXIF => Some((0, HAVE_IHDR, false, 4, USER_CHUNK_MALLOC_MAX, 1 << 8)),
            C_CLLI => Some((H_COL, HAVE_IHDR, false, 8, 8, 1 << 9)),
            C_TEXT => Some((0, HAVE_IHDR, true, 2, u32::MAX, 0)),
            C_ZTXT => Some((0, HAVE_IHDR, true, 3 + LZ77_MIN, USER_CHUNK_MALLOC_MAX, 0)),
            C_ITXT => Some((0, HAVE_IHDR, true, 6, u32::MAX, 0)),
            C_BKGD => Some((HAVE_IDAT, HAVE_IHDR, false, 1, 6, 1 << 10)),
            C_HIST => Some((HAVE_IDAT, HAVE_PLTE, false, 0, 1024, 1 << 11)),
            C_PHYS => Some((HAVE_IDAT, HAVE_IHDR, false, 9, 9, 1 << 12)),
            C_SPLT => Some((HAVE_IDAT, HAVE_IHDR, true, 3, u32::MAX, 0)),
            C_TIME => Some((0, HAVE_IHDR, false, 7, 7, 1 << 13)),
            C_OFFS => Some((HAVE_IDAT, HAVE_IHDR, false, 9, 9, 1 << 14)),
            C_PCAL => Some((HAVE_IDAT, HAVE_IHDR, false, 14, u32::MAX, 1 << 15)),
            C_SCAL => Some((HAVE_IDAT, HAVE_IHDR, false, 4, USER_CHUNK_MALLOC_MAX, 1 << 16)),
            _ => None,
        };
        if name != C_IHDR && mode & HAVE_IHDR == 0 && rule.is_some() { return Err(png_error()); }
        let Some((before, after, multiple, min_len, max_len, bit)) = rule else {
            inp.crc_finish_ancillary(length as usize)?;
            if !ancillary(name) { return Err(png_error()); }
            continue;
        };
        if mode & before != 0 || mode & after != after || (!multiple && seen & bit != 0) || length < min_len || length > max_len {
            if !ancillary(name) { return Err(png_error()); }
            inp.crc_finish(length as usize)?;
            continue;
        }
        let handled = match name {
            C_IHDR => { mode |= HAVE_IHDR; handle_ihdr(&mut inp, &mut info)?; true }
            C_PLTE => handle_plte(&mut inp, &mut info, length, &mut mode, seen)?,
            C_IEND => { mode |= AFTER_IDAT; inp.crc_finish_ancillary(length as usize)?; true }
            C_TRNS => handle_trns(&mut inp, &mut info, length, mode)?,
            C_BKGD => handle_bkgd(&mut inp, &mut info, length, mode)?,
            C_HIST => handle_hist(&mut inp, &mut info, length)?,
            C_SBIT => handle_sbit(&mut inp, &mut info, length)?,
            C_GAMA => {
                let b = inp.crc_read(4)?;
                let g = u32_be(b);
                if inp.crc_finish(0)? || g > 0x7fffffff { false }
                else {
                    info.gamma = g as i32; info.valid |= V_GAMA;
                    if info.chunk_gamma == 0 { info.chunk_gamma = g as i32; }
                    true
                }
            }
            C_CHRM => {
                let b = inp.crc_read(32)?;
                if inp.crc_finish(0)? || b.chunks(4).any(|c| u32_be(c) == 0x80000000) { false }
                else { info.valid |= V_CHRM; true }
            }
            C_SRGB => {
                let b = inp.crc_read(1)?;
                if inp.crc_finish(0)? || b[0] > 3 { false }
                else {
                    info.valid |= V_SRGB;
                    if !seen_cicp || info.chunk_gamma == 0 { info.chunk_gamma = GAMMA_SRGB_INVERSE; }
                    true
                }
            }
            C_ICCP => { let ok = handle_iccp(&mut inp, length, info.color_type)?; if ok { info.valid |= V_ICCP; } ok }
            C_SPLT => handle_splt(&mut inp, &mut info, length)?,
            C_PHYS => {
                let b = inp.crc_read(9)?;
                if inp.crc_finish(0)? { false }
                else {
                    info.valid |= V_PHYS;
                    let (x, y) = if b[8] == 1 { (u32_be(b), u32_be(&b[4..])) } else { (0, 0) };
                    info.x_res = crate::zround(0.0254 * x as f64); info.y_res = crate::zround(0.0254 * y as f64);
                    true
                }
            }
            C_CICP => { let ok = !inp.crc_finish(length as usize)?; if ok { seen_cicp = true; } ok }
            _ => !inp.crc_finish(length as usize)?,
        };
        if handled { seen |= bit; }
    }
    info.img_color = match info.color_type {
        COLOR_PALETTE => IMAGE_COLOR_C | IMAGE_COLOR_I,
        COLOR_GRAY | COLOR_GRAY_ALPHA => IMAGE_COLOR_B,
        _ => IMAGE_COLOR_C,
    };
    Ok(info)
}

fn handle_ihdr(inp: &mut Input<'_>, info: &mut PngInfo) -> Result<(), Fail> {
    let b = inp.crc_read(13)?; inp.crc_finish(0)?;
    let (width, height) = (u32_be(b), u32_be(&b[4..]));
    let (bd, ct, comp, filt, interlace) = (b[8], b[9], b[10], b[11], b[12]);
    if width == 0 || width > USER_WIDTH_MAX || height == 0 || height > USER_HEIGHT_MAX
        || !matches!(bd, 1 | 2 | 4 | 8 | 16) || !matches!(ct, 0 | 2 | 3 | 4 | 6)
        || (ct == COLOR_PALETTE && bd > 8)
        || (matches!(ct, COLOR_RGB | COLOR_GRAY_ALPHA | COLOR_RGB_ALPHA) && bd < 8)
        || interlace >= 2 || comp != 0 || filt != 0
    {
        return Err(png_error());
    }
    info.width = width; info.height = height; info.bit_depth = bd; info.color_type = ct; info.interlace_type = interlace;
    info.channels = match ct { COLOR_RGB => 3, COLOR_GRAY_ALPHA => 2, COLOR_RGB_ALPHA => 4, _ => 1 };
    info.pixel_depth = bd as u32 * info.channels;
    Ok(())
}

fn handle_plte(inp: &mut Input<'_>, info: &mut PngInfo, length: u32, mode: &mut u32, seen: u32) -> Result<bool, Fail> {
    let pal = info.color_type == COLOR_PALETTE;
    let bad = *mode & H_COL != 0 || info.color_type & MASK_COLOR == 0 || length > 768 || length % 3 != 0
        || (!pal && seen & (SEEN_TRNS | SEEN_BKGD) != 0);
    if bad {
        if pal { inp.crc_finish(length as usize)?; return Err(png_error()); }
        inp.crc_finish_ancillary(length as usize)?; return Ok(false);
    }
    let max = if pal { 1u32 << info.bit_depth } else { 256 };
    let num = (length / 3).min(max);
    let b = inp.crc_read(num as usize * 3)?;
    let skip = (length - 3 * num) as usize;
    if pal { inp.crc_finish(skip)?; } else { inp.crc_finish_ancillary(skip)?; }
    *mode |= HAVE_PLTE;
    if num == 0 { return Err(png_error()); }
    info.palette = b.chunks(3).map(|c| [c[0], c[1], c[2]]).collect();
    Ok(true)
}

fn handle_trns(inp: &mut Input<'_>, info: &mut PngInfo, length: u32, mode: u32) -> Result<bool, Fail> {
    let (mut readbuf, mut gray, mut rgb) = (Vec::new(), info.trans_gray, info.trans_rgb);
    let num_trans = match info.color_type {
        COLOR_GRAY if length == 2 => { gray = u16_be(inp.crc_read(2)?); 1 }
        COLOR_RGB if length == 6 => {
            let b = inp.crc_read(6)?;
            rgb = [u16_be(b), u16_be(&b[2..]), u16_be(&b[4..])]; 1
        }
        COLOR_PALETTE if mode & HAVE_PLTE != 0 && length > 0 && length <= 256 && length <= info.palette.len() as u32 => {
            readbuf = inp.crc_read(length as usize)?.to_vec(); length
        }
        _ => { inp.crc_finish(length as usize)?; return Ok(false); }
    };
    if inp.crc_finish(0)? { info.num_trans = 0; return Ok(false); }
    info.num_trans = num_trans; info.trans_gray = gray; info.trans_rgb = rgb; info.trans_alpha = readbuf;
    info.valid |= V_TRNS;
    Ok(true)
}

fn handle_bkgd(inp: &mut Input<'_>, info: &mut PngInfo, length: u32, mode: u32) -> Result<bool, Fail> {
    let truelen = if info.color_type == COLOR_PALETTE {
        if mode & HAVE_PLTE == 0 { inp.crc_finish(length as usize)?; return Ok(false); }
        1
    } else if info.color_type & MASK_COLOR != 0 { 6 } else { 2 };
    if length != truelen { inp.crc_finish(length as usize)?; return Ok(false); }
    let b = inp.crc_read(truelen as usize)?;
    if inp.crc_finish(0)? { return Ok(false); }
    if info.color_type == COLOR_PALETTE {
        if !info.palette.is_empty() && b[0] as usize >= info.palette.len() { return Ok(false); }
    } else if info.color_type & MASK_COLOR == 0 {
        if info.bit_depth <= 8 && (b[0] != 0 || (b[1] as u32) >= (1u32 << info.bit_depth)) { return Ok(false); }
    } else if info.bit_depth <= 8 && (b[0] != 0 || b[2] != 0 || b[4] != 0) { return Ok(false); }
    info.valid |= V_BKGD;
    Ok(true)
}

fn handle_hist(inp: &mut Input<'_>, info: &mut PngInfo, length: u32) -> Result<bool, Fail> {
    let num = length / 2;
    let bad = length != num * 2 || num != info.palette.len() as u32 || num > 256;
    if inp.crc_finish(length as usize)? || bad { return Ok(false); }
    if !info.palette.is_empty() { info.valid |= V_HIST; }
    Ok(true)
}

fn handle_sbit(inp: &mut Input<'_>, info: &mut PngInfo, length: u32) -> Result<bool, Fail> {
    let (truelen, sd) = if info.color_type == COLOR_PALETTE { (3, 8) } else { (info.channels, info.bit_depth) };
    if length != truelen { inp.crc_finish(length as usize)?; return Ok(false); }
    let mut buf = [sd; 4];
    buf[..truelen as usize].copy_from_slice(inp.crc_read(truelen as usize)?);
    if inp.crc_finish(0)? || buf[..truelen as usize].iter().any(|&v| v == 0 || v > sd) { return Ok(false); }
    if info.color_type & MASK_COLOR != 0 { info.sig_rgb = [buf[0], buf[1], buf[2]]; }
    else { info.sig_gray = buf[0]; info.sig_rgb = [buf[0]; 3]; }
    info.valid |= V_SBIT;
    Ok(true)
}

fn handle_splt(inp: &mut Input<'_>, info: &mut PngInfo, length: u32) -> Result<bool, Fail> {
    let buf = inp.crc_read(length as usize)?;
    if inp.crc_finish(0)? { return Ok(false); }
    let entry_start = buf.iter().position(|&c| c == 0).unwrap_or(buf.len()) + 1;
    if length < 2 || entry_start > length as usize - 2 { return Ok(false); }
    let entry_size = if buf[entry_start] == 8 { 6 } else { 10 };
    let data_len = length as usize - (entry_start + 1);
    if data_len == 0 || data_len % entry_size != 0 { return Ok(false); }
    info.valid |= V_SPLT;
    Ok(true)
}

// Double-double pow: platform-independent rounding.
#[derive(Clone, Copy)]
struct Dd(f64, f64);
fn two_sum(a: f64, b: f64) -> Dd { let s = a + b; let v = s - a; Dd(s, (a - (s - v)) + (b - v)) }
fn split(a: f64) -> (f64, f64) { let t = 134217729.0 * a; let hi = t - (t - a); (hi, a - hi) }
fn two_prod(a: f64, b: f64) -> Dd {
    let (p, (ah, al), (bh, bl)) = (a * b, split(a), split(b));
    Dd(p, ((ah * bh - p) + ah * bl + al * bh) + al * bl)
}
fn dd_add(a: Dd, b: Dd) -> Dd {
    let (s, t) = (two_sum(a.0, b.0), two_sum(a.1, b.1));
    let v = two_sum(s.0, s.1 + t.0); two_sum(v.0, v.1 + t.1)
}
fn dd_neg(a: Dd) -> Dd { Dd(-a.0, -a.1) }
fn dd_mul(a: Dd, b: Dd) -> Dd { let p = two_prod(a.0, b.0); two_sum(p.0, p.1 + (a.0 * b.1 + a.1 * b.0)) }
fn dd_div(a: Dd, b: Dd) -> Dd {
    let q1 = a.0 / b.0; let r = dd_add(a, dd_neg(dd_mul(b, Dd(q1, 0.0))));
    let q2 = r.0 / b.0; let r2 = dd_add(r, dd_neg(dd_mul(b, Dd(q2, 0.0))));
    dd_add(two_sum(q1, q2), Dd(r2.0 / b.0, 0.0))
}
const LN2: Dd = Dd(std::f64::consts::LN_2, 2.3190468138462996e-17);

fn dd_exp(x: Dd) -> (Dd, i32) {
    let k = (x.0 / LN2.0 + if x.0 >= 0.0 { 0.5 } else { -0.5 }) as i32;
    let r = dd_add(x, dd_neg(dd_mul(LN2, Dd(k as f64, 0.0))));
    let m = Dd(r.0 / 512.0, r.1 / 512.0);
    let (mut term, mut sum) = (m, m);
    for n in 2..14 { term = dd_div(dd_mul(term, m), Dd(n as f64, 0.0)); sum = dd_add(sum, term); }
    for _ in 0..9 { sum = dd_mul(sum, dd_add(Dd(2.0, 0.0), sum)); }
    (dd_add(Dd(1.0, 0.0), sum), k)
}

fn scale2(mut r: f64, mut e: i32) -> f64 {
    while e > 1000 { r *= f64::from_bits(((1000 + 1023) as u64) << 52); e -= 1000; }
    while e < -1000 { r *= f64::from_bits(((-1000 + 1023) as u64) << 52); e += 1000; }
    r * f64::from_bits(((e + 1023) as u64) << 52)
}

fn dd_ln(x: f64) -> Dd {
    let bits = x.to_bits();
    let (mut e, mut f) = (((bits >> 52) & 0x7ff) as i32 - 1023, f64::from_bits((bits & !(0x7ffu64 << 52)) | (1023u64 << 52)));
    if e == -1023 {
        let b2 = (x * 18014398509481984.0).to_bits();
        e = ((b2 >> 52) & 0x7ff) as i32 - 1023 - 54;
        f = f64::from_bits((b2 & !(0x7ffu64 << 52)) | (1023u64 << 52));
    }
    let z = (f - 1.0) / (f + 1.0);
    let z2 = z * z;
    let mut y = Dd(e as f64 * LN2.0 + 2.0 * z * (1.0 + z2 / 3.0 + z2 * z2 / 5.0 + z2 * z2 * z2 / 7.0), 0.0);
    for _ in 0..4 {
        let (ex, k) = dd_exp(y);
        let exv = Dd(scale2(ex.0, k), scale2(ex.1, k));
        let q = dd_div(dd_add(Dd(x, 0.0), dd_neg(exv)), dd_add(Dd(x, 0.0), exv));
        y = dd_add(y, Dd(2.0 * q.0, 2.0 * q.1));
    }
    y
}

fn pow(x: f64, y: f64) -> f64 {
    if x == 1.0 || y == 0.0 { return 1.0; }
    if x == 0.0 { return if y > 0.0 { 0.0 } else { f64::INFINITY }; }
    let p = dd_mul(dd_ln(x), Dd(y, 0.0));
    if p.0 < -800.0 { return 0.0; }
    let (ex, k) = dd_exp(p);
    scale2(two_sum(ex.0, ex.1).0, k)
}

fn gamma_significant(g: i32) -> bool { g < FP_1 - GAMMA_THRESHOLD_FIXED || g > FP_1 + GAMMA_THRESHOLD_FIXED }
fn fit_i32(r: f64) -> Option<i32> { (-2147483648.0..=2147483647.0).contains(&r).then_some(r as i32) }
fn reciprocal(a: i32) -> i32 { fit_i32((1e10 / a as f64 + 0.5).floor()).unwrap_or(0) }
fn reciprocal2(a: i32, b: i32) -> i32 {
    if a != 0 && b != 0 { fit_i32(((1e15 / a as f64) / b as f64 + 0.5).floor()).unwrap_or(0) } else { 0 }
}
fn gamma_threshold(screen: i32, file: i32) -> bool {
    if screen == 0 || file == 0 { return gamma_significant(0); }
    fit_i32(((screen as f64 * file as f64) / FP_1 as f64 + 0.5).floor()).map_or(true, gamma_significant)
}
fn rounded_pow(scale: f64, x: f64, y: f64) -> f64 {
    let est = scale * x.powf(y) + 0.5;
    let f = est.floor();
    if est - f > 1e-6 && f + 1.0 - est > 1e-6 { f } else { (scale * pow(x, y) + 0.5).floor() }
}
fn gamma_8bit_correct(v: u32, g: i32) -> u8 {
    if v > 0 && v < 255 { rounded_pow(255.0, v as f64 / 255.0, g as f64 * 0.00001) as u8 } else { (v & 0xff) as u8 }
}
fn gamma_16bit_correct(v: u32, g: i32) -> u16 {
    if v > 0 && v < 65535 { rounded_pow(65535.0, v as f64 / 65535.0, g as f64 * 0.00001) as u16 } else { v as u16 }
}
fn build_8bit_table(g: i32) -> Vec<u8> {
    if gamma_significant(g) { (0..256).map(|i| gamma_8bit_correct(i, g)).collect() } else { (0..256).map(|i| i as u8).collect() }
}
fn build_16bit_table(shift: u32, g: i32) -> Vec<u16> {
    let (num, max, max_by_2) = (1u32 << (8 - shift), (1u32 << (16 - shift)) - 1, 1u32 << (15 - shift));
    let (fmax, sig, mut t) = (1.0 / max as f64, gamma_significant(g), vec![0u16; (1usize << (8 - shift)) * 256]);
    for i in 0..num {
        for j in 0..256u32 {
            let mut ig = (j << (8 - shift)) + i;
            t[i as usize * 256 + j as usize] = if sig {
                rounded_pow(65535.0, ig as f64 * fmax, g as f64 * 0.00001) as u16
            } else { if shift != 0 { ig = (ig * 65535 + max_by_2) / max; } ig as u16 };
        }
    }
    t
}
fn build_16to8_table(shift: u32, g: i32) -> Vec<u16> {
    let (num, max) = (1u32 << (8 - shift), (1u32 << (16 - shift)) - 1);
    let (mut t, mut last) = (vec![0u16; num as usize * 256], 0u32);
    let put = |t: &mut Vec<u16>, last: u32, out: u16| {
        t[(last & (0xff >> shift)) as usize * 256 + (last >> (8 - shift)) as usize] = out;
    };
    for i in 0..255u32 {
        let out = (i * 257) as u16;
        let bound = (gamma_16bit_correct(out as u32 + 128, g) as u32 * max + 32768) / 65535 + 1;
        while last < bound { put(&mut t, last, out); last += 1; }
    }
    while last < (num << 8) { put(&mut t, last, 65535); last += 1; }
    t
}
fn convert_gamma_value(mut g: f64) -> Result<i32, Fail> {
    if g > 0.0 && g < 128.0 { g *= FP_1 as f64; }
    fit_i32((g + 0.5).floor()).ok_or_else(png_error)
}
fn translate_gamma_flags(g: i32, is_screen: bool) -> i32 {
    if g == -1 || g == -FP_1 { return if is_screen { 220000 } else { GAMMA_SRGB_INVERSE }; }
    if g == -2 || g == FP_1 / -2 { return if is_screen { 151724 } else { 65909 }; }
    g
}

#[derive(Default)]
struct Transforms {
    expand: bool, expand_trns: bool, strip_alpha: bool, chop_16: bool, gamma: bool,
    gamma_table: Vec<u8>, gamma_16_table: Vec<u16>, gamma_shift: u32,
}

#[derive(Clone, Copy)]
struct RowInfo { width: u32, color_type: u8, bit_depth: u8, channels: u8, pixel_depth: u8, rowbytes: usize }

struct Idat<'a> { inp: Input<'a>, idat_size: u32, z: Inflate, zin: &'a [u8], zin_pos: usize, zstream_ended: bool }

struct Rows<'a> {
    idat: Idat<'a>, row_buf: Vec<u8>, prev_row: Vec<u8>, kernels: Kernels, t: Transforms,
    palette: Vec<[u8; 3]>, trans_alpha: Vec<u8>, num_trans: u32, trans_gray: u16, trans_rgb: [u16; 3],
    file_color_type: u8, file_bit_depth: u8, file_channels: u8, file_pixel_depth: u8,
}

impl Idat<'_> {
    fn read_idat_data(&mut self, mut output: Option<&mut [u8]>) -> Result<(), Fail> {
        let (check_only, mut filled, mut tmp) = (output.is_none(), 0usize, [0u8; 1024]);
        let mut avail_out = output.as_ref().map_or(0, |o| o.len());
        loop {
            if self.zin_pos == self.zin.len() {
                while self.idat_size == 0 {
                    self.inp.crc_finish(0)?;
                    self.idat_size = self.inp.read_chunk_header()?;
                    if self.inp.chunk_name != C_IDAT { return Err(png_error()); }
                }
                let avail_in = (self.idat_size as usize).min(IDAT_READ_SIZE);
                self.zin = self.inp.crc_read(avail_in)?;
                self.idat_size -= avail_in as u32; self.zin_pos = 0;
            }
            let (i0, o0) = (self.z.total_in(), self.z.total_out());
            let out = match output.as_deref_mut() { Some(o) => &mut o[filled..], None => &mut tmp[..] };
            let ret = self.z.decompress(&self.zin[self.zin_pos..], out, InflateFlush::NoFlush);
            self.zin_pos += (self.z.total_in() - i0) as usize;
            let produced = (self.z.total_out() - o0) as usize;
            if check_only { avail_out += produced; } else { filled += produced; avail_out -= produced; }
            match ret {
                Ok(Status::StreamEnd) => { self.zstream_ended = true; break; }
                Ok(Status::Ok) => {}
                _ => return if check_only { Ok(()) } else { Err(png_error()) },
            }
            if avail_out == 0 { break; }
        }
        if !check_only && avail_out > 0 { return Err(png_error()); }
        Ok(())
    }

    fn finish_idat(&mut self) -> Result<(), Fail> {
        if !self.zstream_ended { self.read_idat_data(None)?; self.zstream_ended = true; }
        self.inp.crc_finish(self.idat_size as usize)?;
        Ok(())
    }
}

impl Rows<'_> {
    fn read_row(&mut self, iwidth: u32) -> Result<RowInfo, Fail> {
        let mut ri = RowInfo {
            width: iwidth, color_type: self.file_color_type, bit_depth: self.file_bit_depth,
            channels: self.file_channels, pixel_depth: self.file_pixel_depth,
            rowbytes: rowbytes(self.file_pixel_depth as u32, iwidth),
        };
        let n = ri.rowbytes + 1;
        self.row_buf[0] = 255;
        self.idat.read_idat_data(Some(&mut self.row_buf[..n]))?;
        let filter = self.row_buf[0];
        if filter > 0 {
            if filter >= 5 { return Err(png_error()); }
            (self.kernels.unfilter)(&mut self.row_buf[..n], &self.prev_row[..n], ((ri.pixel_depth as usize) + 7) >> 3);
        }
        self.prev_row[..n].copy_from_slice(&self.row_buf[..n]);
        self.do_read_transformations(&mut ri);
        Ok(ri)
    }

    fn group_buffer(&self, width: u32, height: u32) -> Option<Vec<u8>> {
        let alpha = matches!(self.file_color_type, COLOR_RGB_ALPHA | COLOR_GRAY_ALPHA);
        if self.file_pixel_depth < 8 || self.t.expand || (self.t.strip_alpha && alpha)
            || (self.t.gamma && self.file_color_type != COLOR_PALETTE) || self.t.chop_16
        {
            return None;
        }
        let stride = rowbytes(self.file_pixel_depth as u32, width) + 1;
        let group = ((512 << 10) / stride).clamp(1, 32).min(height as usize);
        let mut buf = Vec::new();
        buf.try_reserve_exact(stride * (group + 1)).ok()?;
        buf.resize(stride * (group + 1), 0);
        Some(buf)
    }

    fn read_plain_rows(&mut self, width: u32, height: u32, mut buf: Vec<u8>, sink: &mut impl RowSink) -> Result<(), Fail> {
        let stride = rowbytes(self.file_pixel_depth as u32, width) + 1;
        let (group, bpp, h, mut y) = (buf.len() / stride - 1, self.file_pixel_depth as usize >> 3, height as usize, 0);
        while y < h {
            let n = (h - y).min(group);
            for k in 1..=n {
                let slot = &mut buf[k * stride..(k + 1) * stride];
                slot[0] = 255;
                self.idat.read_idat_data(Some(slot))?;
                if slot[0] >= 5 { return Err(png_error()); }
                sink.reserve(y + k - 1)?;
            }
            let (above, rows) = buf.split_at_mut(stride);
            (self.kernels.unfilter)(&mut rows[..n * stride], above, bpp);
            for row in rows[..n * stride].chunks_exact(stride) { sink.take(&row[1..]); }
            buf.copy_within(n * stride..(n + 1) * stride, 0);
            y += n;
        }
        Ok(())
    }

    fn do_read_transformations(&mut self, ri: &mut RowInfo) {
        let row = &mut self.row_buf[1..];
        if self.t.expand {
            if ri.color_type == COLOR_PALETTE { do_expand_palette(ri, row, &self.palette, &self.trans_alpha, self.num_trans); }
            else { do_expand(ri, row, (self.num_trans != 0 && self.t.expand_trns).then_some((self.trans_gray, self.trans_rgb))); }
        }
        if self.t.strip_alpha && matches!(ri.color_type, COLOR_RGB_ALPHA | COLOR_GRAY_ALPHA) { do_strip_channel(ri, row); }
        if self.t.gamma && self.file_color_type != COLOR_PALETTE { do_gamma(ri, row, &self.t); }
        if self.t.chop_16 { do_chop(ri, row); }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Kernels {
    pub unfilter: fn(rows: &mut [u8], prev: &[u8], bpp: usize),
    pub split: fn(row: &[u8], color: &mut [u8], alpha: &mut [u8], rgb: bool, wide: bool),
}

impl Kernels { pub const PLAIN: Kernels = Kernels { unfilter: unfilter_rows, split: split_row }; }

pub fn unfilter_rows(rows: &mut [u8], prev: &[u8], bpp: usize) {
    let mut above = prev;
    for row in rows.chunks_exact_mut(prev.len()) {
        match bpp {
            1 => filter_row::<1>(row, above), 2 => filter_row::<2>(row, above), 3 => filter_row::<3>(row, above),
            4 => filter_row::<4>(row, above), 6 => filter_row::<6>(row, above), _ => filter_row::<8>(row, above),
        }
        above = row;
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
pub fn unfilter_rows_avx2(rows: &mut [u8], prev: &[u8], bpp: usize) {
    let (stride, height, mut above, mut rest) = (prev.len(), band::height(bpp), prev, rows);
    while rest.len() >= stride {
        if height > 0 && rest.len() >= height * stride && (0..height).all(|k| rest[k * stride] == 4) {
            let (rows, tail) = std::mem::take(&mut rest).split_at_mut(height * stride);
            match bpp {
                1 => band::paeth_1(rows, above), 2 => band::paeth_2(rows, above),
                3 => band::paeth_wide::<3>(rows, above), _ => band::paeth_wide::<4>(rows, above),
            }
            let rows: &[u8] = rows;
            above = &rows[(height - 1) * stride..];
            rest = tail;
        } else {
            let (row, tail) = std::mem::take(&mut rest).split_at_mut(stride);
            match bpp {
                1 => filter_row_avx2::<1>(row, above), 2 => filter_row_avx2::<2>(row, above),
                3 => filter_row_avx2::<3>(row, above), 4 => filter_row_avx2::<4>(row, above),
                6 => filter_row_avx2::<6>(row, above), _ => filter_row_avx2::<8>(row, above),
            }
            above = row; rest = tail;
        }
    }
}

#[inline(never)]
fn filter_row<const BPP: usize>(row: &mut [u8], prev: &[u8]) { filter_row_in::<BPP>(row, prev) }

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[inline(never)]
fn filter_row_avx2<const BPP: usize>(row: &mut [u8], prev: &[u8]) { filter_row_in::<BPP>(row, prev) }

#[inline(always)]
fn filter_row_in<const BPP: usize>(row: &mut [u8], prev: &[u8]) {
    let (filter, row, prev) = (row[0], &mut row[1..], &prev[1..]);
    match filter {
        0 => {}
        2 => for (r, p) in row.iter_mut().zip(prev) { *r = r.wrapping_add(*p); },
        _ => filter_lanes::<BPP>(row, prev, filter),
    }
}

#[inline(always)]
fn filter_lanes<const BPP: usize>(row: &mut [u8], prev: &[u8], filter: u8) {
    let (mut a, mut c) = ([0i16; BPP], [0i16; BPP]);
    match filter {
        1 => for r in row.chunks_exact_mut(BPP) {
            for i in 0..BPP { let v = (r[i] as i16 + a[i]) & 0xff; r[i] = v as u8; a[i] = v; }
        },
        3 => for (r, p) in row.chunks_exact_mut(BPP).zip(prev.chunks_exact(BPP)) {
            for i in 0..BPP { let v = (r[i] as i16 + (p[i] as i16 + a[i]) / 2) & 0xff; r[i] = v as u8; a[i] = v; }
        },
        _ => for (r, p) in row.chunks_exact_mut(BPP).zip(prev.chunks_exact(BPP)) {
            for i in 0..BPP {
                let b = p[i] as i16;
                let v = (r[i] as i16 + paeth(a[i], b, c[i])) & 0xff;
                r[i] = v as u8; a[i] = v; c[i] = b;
            }
        },
    }
}

#[inline(always)]
fn paeth(a: i16, b: i16, c: i16) -> i16 {
    let (thresh, lo, hi) = (c * 3 - (a + b), a.min(b), a.max(b));
    let t0 = if hi <= thresh { lo } else { c };
    if thresh <= lo { hi } else { t0 }
}

#[cfg(target_arch = "x86_64")]
mod band {
    use core::arch::x86_64::*;

    pub(super) fn height(bpp: usize) -> usize { match bpp { 1 => 8, 2 | 3 | 4 => 4, _ => 0 } }

    #[allow(clippy::type_complexity)]
    fn rows<'a, const BPP: usize, const K: usize>(band: &'a mut [u8], above: &'a [u8]) -> ([&'a mut [[u8; BPP]]; K], &'a [[u8; BPP]]) {
        let mut it = band.chunks_exact_mut(above.len());
        (std::array::from_fn(|_| it.next().unwrap()[1..].as_chunks_mut().0), above[1..].as_chunks().0)
    }

    #[target_feature(enable = "avx2")] #[inline]
    fn step(a: __m128i, b: __m128i, c: __m128i, x: __m128i) -> __m128i {
        let thresh = _mm_sub_epi16(_mm_add_epi16(c, _mm_add_epi16(c, c)), _mm_add_epi16(a, b));
        let (lo, hi) = (_mm_min_epi16(a, b), _mm_max_epi16(a, b));
        let t0 = _mm_blendv_epi8(lo, c, _mm_cmpgt_epi16(hi, thresh));
        let pred = _mm_blendv_epi8(hi, t0, _mm_cmpgt_epi16(thresh, lo));
        _mm_and_si128(_mm_add_epi16(x, pred), _mm_set1_epi16(0xff))
    }

    #[target_feature(enable = "avx2")] #[inline]
    fn step_wide(a: __m256i, b: __m256i, c: __m256i, x: __m256i) -> __m256i {
        let thresh = _mm256_sub_epi16(_mm256_add_epi16(c, _mm256_add_epi16(c, c)), _mm256_add_epi16(a, b));
        let (lo, hi) = (_mm256_min_epi16(a, b), _mm256_max_epi16(a, b));
        let t0 = _mm256_blendv_epi8(lo, c, _mm256_cmpgt_epi16(hi, thresh));
        let pred = _mm256_blendv_epi8(hi, t0, _mm256_cmpgt_epi16(thresh, lo));
        _mm256_and_si256(_mm256_add_epi16(x, pred), _mm256_set1_epi16(0xff))
    }

    #[target_feature(enable = "avx2")] #[inline]
    fn above<const BPP: usize>(out: __m128i, top: [u8; BPP]) -> __m128i {
        let mut t = 0i32;
        for (i, &v) in top.iter().enumerate() { t |= (v as i32) << (16 * i); }
        let below = if BPP == 1 { _mm_slli_si128::<2>(out) } else { _mm_slli_si128::<4>(out) };
        _mm_or_si128(below, _mm_cvtsi32_si128(t))
    }

    #[target_feature(enable = "avx2")] #[inline]
    fn above_wide(out: __m256i, top: [u8; 4]) -> __m256i {
        let up = _mm256_permute4x64_epi64::<0b10_01_00_00>(out);
        _mm256_blend_epi32::<0b0000_0011>(up, _mm256_cvtepu8_epi16(_mm_cvtsi32_si128(i32::from_le_bytes(top))))
    }

    #[target_feature(enable = "avx2")] #[inline]
    fn edge<const BPP: usize, const K: usize>(rows: &mut [&mut [[u8; BPP]]; K], top: &[[u8; BPP]], t: usize, out: &mut __m128i, c: &mut __m128i) {
        let (w, mut x) = (top.len(), [0u8; 8]);
        for (k, row) in rows.iter().enumerate() { if t >= k && t - k < w { x[k * BPP..][..BPP].copy_from_slice(&row[t - k]); } }
        let b = above::<BPP>(*out, if t < w { top[t] } else { [0; BPP] });
        *out = step(*out, b, *c, _mm_cvtepu8_epi16(_mm_cvtsi64_si128(i64::from_le_bytes(x))));
        *c = b;
        let got = _mm_cvtsi128_si64(_mm_packus_epi16(*out, *out)).to_le_bytes();
        for (k, row) in rows.iter_mut().enumerate() { if t >= k && t - k < w { row[t - k].copy_from_slice(&got[k * BPP..][..BPP]); } }
    }

    #[target_feature(enable = "avx2")] #[inline]
    fn edge_wide<const BPP: usize>(rows: &mut [&mut [[u8; BPP]]; 4], top: &[[u8; BPP]], t: usize, out: &mut __m256i, c: &mut __m256i) {
        let (w, mut x, mut top_px) = (top.len(), [0u8; 16], [0u8; 4]);
        for (k, row) in rows.iter().enumerate() { if t >= k && t - k < w { x[k * 4..][..BPP].copy_from_slice(&row[t - k]); } }
        if t < w { top_px[..BPP].copy_from_slice(&top[t]); }
        let b = above_wide(*out, top_px);
        let (lo, hi) = (i64::from_le_bytes(x[..8].try_into().unwrap()), i64::from_le_bytes(x[8..].try_into().unwrap()));
        *out = step_wide(*out, b, *c, _mm256_cvtepu8_epi16(_mm_set_epi64x(hi, lo)));
        *c = b;
        let (got, mut out_b) = (packed_wide(*out), [0u8; 16]);
        out_b[..8].copy_from_slice(&_mm_cvtsi128_si64(got).to_le_bytes());
        out_b[8..].copy_from_slice(&_mm_extract_epi64::<1>(got).to_le_bytes());
        for (k, row) in rows.iter_mut().enumerate() { if t >= k && t - k < w { row[t - k].copy_from_slice(&out_b[k * 4..][..BPP]); } }
    }

    #[inline(always)] fn load_px<const BPP: usize>(p: [u8; BPP]) -> i32 { let mut b = [0u8; 4]; b[..BPP].copy_from_slice(&p); i32::from_le_bytes(b) }
    #[inline(always)] fn store_px<const BPP: usize>(v: i32) -> [u8; BPP] { let b = v.to_le_bytes(); std::array::from_fn(|i| b[i]) }
    #[target_feature(enable = "avx2")] #[inline]
    fn packed_wide(out: __m256i) -> __m128i {
        _mm256_castsi256_si128(_mm256_permute4x64_epi64::<0b00_00_10_00>(_mm256_packus_epi16(out, out)))
    }

    #[target_feature(enable = "avx2")]
    pub(super) fn paeth_1(band: &mut [u8], above_band: &[u8]) {
        const K: usize = 8;
        let (mut rows, top) = rows::<1, K>(band, above_band);
        let (w, mut out, mut c) = (top.len(), _mm_setzero_si128(), _mm_setzero_si128());
        for t in 0..K - 1 { edge(&mut rows, top, t, &mut out, &mut c); }
        if w > K - 1 {
            let (m, mut k) = (w - (K - 1), 0);
            let [r0, r1, r2, r3, r4, r5, r6, r7] = rows.each_mut().map(|r| { k += 1; &mut r[K - k..][..m] });
            let top = &top[K - 1..][..m];
            for j in 0..m {
                let x = _mm_cvtsi32_si128(r0[j][0] as i32);
                let x = _mm_insert_epi8::<1>(x, r1[j][0] as i32); let x = _mm_insert_epi8::<2>(x, r2[j][0] as i32);
                let x = _mm_insert_epi8::<3>(x, r3[j][0] as i32); let x = _mm_insert_epi8::<4>(x, r4[j][0] as i32);
                let x = _mm_insert_epi8::<5>(x, r5[j][0] as i32); let x = _mm_insert_epi8::<6>(x, r6[j][0] as i32);
                let x = _mm_insert_epi8::<7>(x, r7[j][0] as i32);
                let b = above::<1>(out, top[j]);
                out = step(out, b, c, _mm_cvtepu8_epi16(x)); c = b;
                let p = _mm_packus_epi16(out, out);
                r0[j][0] = _mm_extract_epi8::<0>(p) as u8; r1[j][0] = _mm_extract_epi8::<1>(p) as u8;
                r2[j][0] = _mm_extract_epi8::<2>(p) as u8; r3[j][0] = _mm_extract_epi8::<3>(p) as u8;
                r4[j][0] = _mm_extract_epi8::<4>(p) as u8; r5[j][0] = _mm_extract_epi8::<5>(p) as u8;
                r6[j][0] = _mm_extract_epi8::<6>(p) as u8; r7[j][0] = _mm_extract_epi8::<7>(p) as u8;
            }
        }
        for t in w.max(K - 1)..w + K - 1 { edge(&mut rows, top, t, &mut out, &mut c); }
    }

    #[target_feature(enable = "avx2")]
    pub(super) fn paeth_2(band: &mut [u8], above_band: &[u8]) {
        const K: usize = 4;
        let (mut rows, top) = rows::<2, K>(band, above_band);
        let (w, mut out, mut c) = (top.len(), _mm_setzero_si128(), _mm_setzero_si128());
        for t in 0..K - 1 { edge(&mut rows, top, t, &mut out, &mut c); }
        if w > K - 1 {
            let (m, mut k) = (w - (K - 1), 0);
            let [r0, r1, r2, r3] = rows.each_mut().map(|r| { k += 1; &mut r[K - k..][..m] });
            let top = &top[K - 1..][..m];
            for j in 0..m {
                let x = _mm_cvtsi32_si128(u16::from_le_bytes(r0[j]) as i32);
                let x = _mm_insert_epi16::<1>(x, u16::from_le_bytes(r1[j]) as i32);
                let x = _mm_insert_epi16::<2>(x, u16::from_le_bytes(r2[j]) as i32);
                let x = _mm_insert_epi16::<3>(x, u16::from_le_bytes(r3[j]) as i32);
                let b = above::<2>(out, top[j]);
                out = step(out, b, c, _mm_cvtepu8_epi16(x)); c = b;
                let p = _mm_packus_epi16(out, out);
                r0[j] = (_mm_extract_epi16::<0>(p) as u16).to_le_bytes();
                r1[j] = (_mm_extract_epi16::<1>(p) as u16).to_le_bytes();
                r2[j] = (_mm_extract_epi16::<2>(p) as u16).to_le_bytes();
                r3[j] = (_mm_extract_epi16::<3>(p) as u16).to_le_bytes();
            }
        }
        for t in w.max(K - 1)..w + K - 1 { edge(&mut rows, top, t, &mut out, &mut c); }
    }

    #[target_feature(enable = "avx2")]
    pub(super) fn paeth_wide<const BPP: usize>(band: &mut [u8], above_band: &[u8]) {
        const K: usize = 4;
        let (mut rows, top) = rows::<BPP, K>(band, above_band);
        let (w, mut out, mut c) = (top.len(), _mm256_setzero_si256(), _mm256_setzero_si256());
        for t in 0..K - 1 { edge_wide(&mut rows, top, t, &mut out, &mut c); }
        if w > K - 1 {
            let (m, mut k) = (w - (K - 1), 0);
            let [r0, r1, r2, r3] = rows.each_mut().map(|r| { k += 1; &mut r[K - k..][..m] });
            let top = &top[K - 1..][..m];
            for j in 0..m {
                let x = _mm_cvtsi32_si128(load_px(r0[j]));
                let x = _mm_insert_epi32::<1>(x, load_px(r1[j]));
                let x = _mm_insert_epi32::<2>(x, load_px(r2[j]));
                let x = _mm_insert_epi32::<3>(x, load_px(r3[j]));
                let mut top_px = [0u8; 4]; top_px[..BPP].copy_from_slice(&top[j]);
                let b = above_wide(out, top_px);
                out = step_wide(out, b, c, _mm256_cvtepu8_epi16(x)); c = b;
                let p = packed_wide(out);
                r0[j] = store_px(_mm_cvtsi128_si32(p)); r1[j] = store_px(_mm_extract_epi32::<1>(p));
                r2[j] = store_px(_mm_extract_epi32::<2>(p)); r3[j] = store_px(_mm_extract_epi32::<3>(p));
            }
        }
        for t in w.max(K - 1)..w + K - 1 { edge_wide(&mut rows, top, t, &mut out, &mut c); }
    }
}

fn do_expand_palette(ri: &mut RowInfo, row: &mut [u8], palette: &[[u8; 3]], trans: &[u8], num_trans: u32) {
    let w = ri.width as usize;
    let color = |i: usize, c: usize| palette.get(i).map_or(0, |p| p[c]);
    if ri.bit_depth < 8 {
        let (depth, mask) = (ri.bit_depth as usize, (1u8 << ri.bit_depth) - 1);
        for i in (0..w).rev() { let bit = i * depth; row[i] = (row[bit >> 3] >> (8 - depth - (bit & 7))) & mask; }
        ri.bit_depth = 8; ri.pixel_depth = 8; ri.rowbytes = w;
    }
    if num_trans > 0 {
        for i in (0..w).rev() {
            let s = row[i] as usize;
            row[4 * i + 3] = if s >= num_trans as usize { 0xff } else { trans.get(s).copied().unwrap_or(0xff) };
            row[4 * i + 2] = color(s, 2); row[4 * i + 1] = color(s, 1); row[4 * i] = color(s, 0);
        }
        ri.pixel_depth = 32; ri.rowbytes = w * 4; ri.color_type = COLOR_RGB_ALPHA; ri.channels = 4;
    } else {
        for i in (0..w).rev() {
            let s = row[i] as usize;
            row[3 * i + 2] = color(s, 2); row[3 * i + 1] = color(s, 1); row[3 * i] = color(s, 0);
        }
        ri.pixel_depth = 24; ri.rowbytes = w * 3; ri.color_type = COLOR_RGB; ri.channels = 3;
    }
}

fn do_expand(ri: &mut RowInfo, row: &mut [u8], trans: Option<(u16, [u16; 3])>) {
    let w = ri.width as usize;
    if ri.color_type == COLOR_GRAY {
        let mut gray = trans.map_or(0, |t| t.0) as u32;
        if ri.bit_depth < 8 {
            let depth = ri.bit_depth as usize;
            let (mask, factor): (u8, u32) = match depth { 1 => (1, 0xff), 2 => (3, 0x55), _ => (15, 0x11) };
            gray = (gray & mask as u32) * factor;
            for i in (0..w).rev() {
                let bit = i * depth;
                row[i] = (((row[bit >> 3] >> (8 - depth - (bit & 7))) & mask) as u32 * factor) as u8;
            }
            ri.bit_depth = 8; ri.pixel_depth = 8; ri.rowbytes = w;
        }
        if trans.is_some() {
            if ri.bit_depth == 8 {
                let g = gray as u8;
                for i in (0..w).rev() { let s = row[i]; row[2 * i + 1] = if s == g { 0 } else { 0xff }; row[2 * i] = s; }
            } else if ri.bit_depth == 16 {
                let (gh, gl) = ((gray >> 8) as u8, gray as u8);
                for i in (0..w).rev() {
                    let (h, l) = (row[2 * i], row[2 * i + 1]);
                    let a = if h == gh && l == gl { 0 } else { 0xff };
                    row[4 * i..4 * i + 4].copy_from_slice(&[h, l, a, a]);
                }
            }
            ri.color_type = COLOR_GRAY_ALPHA; ri.channels = 2; ri.pixel_depth = ri.bit_depth << 1;
            ri.rowbytes = rowbytes(ri.pixel_depth as u32, ri.width);
        }
    } else if ri.color_type == COLOR_RGB && let Some((_, rgb)) = trans {
        if ri.bit_depth == 8 {
            let (r, g, b) = (rgb[0] as u8, rgb[1] as u8, rgb[2] as u8);
            for i in (0..w).rev() {
                let (s0, s1, s2) = (row[3 * i], row[3 * i + 1], row[3 * i + 2]);
                row[4 * i..4 * i + 4].copy_from_slice(&[s0, s1, s2, if s0 == r && s1 == g && s2 == b { 0 } else { 0xff }]);
            }
        } else if ri.bit_depth == 16 {
            let key = [(rgb[0] >> 8) as u8, rgb[0] as u8, (rgb[1] >> 8) as u8, rgb[1] as u8, (rgb[2] >> 8) as u8, rgb[2] as u8];
            for i in (0..w).rev() {
                let px: [u8; 6] = row[6 * i..6 * i + 6].try_into().unwrap();
                let a = if px == key { 0 } else { 0xff };
                row[8 * i + 6] = a; row[8 * i + 7] = a;
                row[8 * i..8 * i + 6].copy_from_slice(&px);
            }
        }
        ri.color_type = COLOR_RGB_ALPHA; ri.channels = 4; ri.pixel_depth = ri.bit_depth << 2;
        ri.rowbytes = rowbytes(ri.pixel_depth as u32, ri.width);
    }
}

fn do_strip_channel(ri: &mut RowInfo, row: &mut [u8]) {
    let (w, bytes) = (ri.width as usize, (ri.bit_depth / 8) as usize);
    let (keep, total) = ((ri.channels as usize - 1) * bytes, ri.channels as usize * bytes);
    for i in 1..w { row.copy_within(i * total..i * total + keep, i * keep); }
    ri.pixel_depth = (keep * 8) as u8; ri.channels -= 1; ri.color_type &= !MASK_ALPHA; ri.rowbytes = w * keep;
}

fn do_gamma(ri: &RowInfo, row: &mut [u8], t: &Transforms) {
    let (w, gt, shift) = (ri.width as usize, &t.gamma_table, t.gamma_shift);
    let g16 = |hi: u8, lo: u8| t.gamma_16_table[((lo as usize) >> shift) * 256 + hi as usize];
    if (ri.bit_depth == 16 && t.gamma_16_table.is_empty()) || (ri.bit_depth <= 8 && gt.is_empty()) { return; }
    let map16 = |slice: &mut [u8]| for s in slice.chunks_exact_mut(2) { let v = g16(s[0], s[1]); s[0] = (v >> 8) as u8; s[1] = v as u8; };
    match (ri.color_type, ri.bit_depth) {
        (COLOR_RGB, 8) => for b in &mut row[..w * 3] { *b = gt[*b as usize]; },
        (COLOR_RGB, _) => map16(&mut row[..w * 6]),
        (COLOR_RGB_ALPHA, 8) => for p in row[..w * 4].chunks_exact_mut(4) { for c in &mut p[..3] { *c = gt[*c as usize]; } },
        (COLOR_RGB_ALPHA, _) => for p in row[..w * 8].chunks_exact_mut(8) { map16(&mut p[..6]); },
        (COLOR_GRAY_ALPHA, 8) => for p in row[..w * 2].chunks_exact_mut(2) { p[0] = gt[p[0] as usize]; },
        (COLOR_GRAY_ALPHA, _) => for p in row[..w * 4].chunks_exact_mut(4) { map16(&mut p[..2]); },
        (COLOR_GRAY, 2) => {
            let at = |v: i32| gt[v as usize] as i32;
            for sp in 0..w.div_ceil(4) {
                let s = row[sp] as i32;
                let (a, b, c, d) = (s & 0xc0, s & 0x30, s & 0x0c, s & 0x03);
                row[sp] = ((at(a | (a >> 2) | (a >> 4) | (a >> 6)) & 0xc0)
                    | ((at((b << 2) | b | (b >> 2) | (b >> 4)) >> 2) & 0x30)
                    | ((at((c << 4) | (c << 2) | c | (c >> 2)) >> 4) & 0x0c)
                    | (at((d << 6) | (d << 4) | (d << 2) | d) >> 6)) as u8;
            }
        }
        (COLOR_GRAY, 4) => {
            let at = |v: i32| gt[v as usize] as i32;
            for sp in 0..w.div_ceil(2) {
                let (msb, lsb) = (row[sp] as i32 & 0xf0, row[sp] as i32 & 0x0f);
                row[sp] = ((at(msb | (msb >> 4)) & 0xf0) | (at((lsb << 4) | lsb) >> 4)) as u8;
            }
        }
        (COLOR_GRAY, 8) => for b in &mut row[..w] { *b = gt[*b as usize]; },
        (COLOR_GRAY, 16) => map16(&mut row[..w * 2]),
        _ => {}
    }
}

fn do_chop(ri: &mut RowInfo, row: &mut [u8]) {
    if ri.bit_depth == 16 {
        for i in 0..ri.rowbytes / 2 { row[i] = row[2 * i]; }
        ri.bit_depth = 8; ri.pixel_depth = 8 * ri.channels; ri.rowbytes = ri.width as usize * ri.channels as usize;
    }
}

#[derive(Clone, Copy, Debug)]
pub struct PngParams {
    pub pdf_major: i32, pub pdf_minor: i32, pub image_hicolor: i32, pub image_apply_gamma: i32,
    pub gamma: i32, pub image_gamma: i32, pub colorspace_ref: i32, pub kernels: Kernels,
}

#[derive(Clone, Debug)]
pub struct PngOutput { pub ops: Vec<Op>, pub needs_page_group: bool }

pub fn png_page_group_object(transparent_page_group: i32, compress_level: i32) -> Vec<Op> {
    let mut s = Vec::new();
    if compress_level == 0 { s.extend_from_slice(b"%PTEX Group needed for transparent pngs\n"); }
    s.extend_from_slice(b"<</Type/Group /S/Transparency /CS/DeviceRGB /I true>>\n");
    vec![Op::BeginObj { obj: ObjNo::Known(transparent_page_group), level: 2 }, Op::Puts(s), Op::EndObj]
}

fn spng_getint(d: &[u8], pos: &mut i64) -> Result<i32, Fail> {
    if *pos < 0 || *pos as u64 + 4 > d.len() as u64 { return Err(Fail::new("writepng: reading chunk type failed")); }
    let p = *pos as usize; *pos += 4;
    Ok(i32::from_be_bytes(d[p..p + 4].try_into().unwrap()))
}

fn seek_rel(pos: &mut i64, delta: i64) -> Result<(), Fail> {
    if *pos + delta < 0 { return Err(Fail::new("writepng: fseek in PNG file failed")); }
    *pos += delta; Ok(())
}

fn copy_png(w: &mut Writer<'_>, d: &[u8], width: u32, color_type: u8, bit_depth: u8) -> Result<(), Fail> {
    const IDAT: i32 = 0x49444154;
    const IEND: i32 = 0x49454E44;
    let (mut streamlength, mut pos, mut guard) = (0i32, 8i64, 0u64);
    loop {
        guard += 1;
        if guard > d.len() as u64 + 16 { return Err(Fail::new("writepng: reading chunk type failed")); }
        let (len, ty) = (spng_getint(d, &mut pos)?, spng_getint(d, &mut pos)?);
        if ty == IEND { break; }
        if ty == IDAT { streamlength = streamlength.wrapping_add(len); }
        seek_rel(&mut pos, len as i64 + 4)?;
    }
    w.printf(format_args!(
        "/Length {}\n/Filter/FlateDecode\n/DecodeParms<</Colors {}/Columns {}/BitsPerComponent {}/Predictor 10>>\n>>\nstream\n",
        streamlength, if color_type == COLOR_RGB { 3 } else { 1 }, width as i32, bit_depth as i32
    ));
    let (mut pos, mut idat) = (8i64, 0);
    loop {
        let (len, ty) = (spng_getint(d, &mut pos)?, spng_getint(d, &mut pos)?);
        match ty {
            IDAT => {
                if idat == 2 { return Err(Fail::new("writepng: IDAT chunk sequence broken")); }
                idat = 1;
                if len > 0 { w.copy_input(pos as usize, len as usize); pos += len as i64; }
                seek_rel(&mut pos, 4)?;
            }
            IEND => { w.op(Op::EndStream); break; }
            _ => { if idat == 1 { idat = 2; } seek_rel(&mut pos, len as i64 + 4)?; }
        }
    }
    Ok(())
}

pub fn write_png(info: &PngInfo, data: &[u8], p: &PngParams, slots: &mut SlotAlloc) -> Result<PngOutput, Fail> {
    let (mut w, mut png_copy) = (Writer::new(slots), true);
    let (pdf_major, pdf_minor) = (p.pdf_major, p.pdf_minor);
    let hicolor = if pdf_major == 1 && pdf_minor < 5 { 0 } else { p.image_hicolor };
    w.puts(b"/Type /XObject\n/Subtype /Image\n");

    let mut t = Transforms::default();
    if info.valid & V_TRNS != 0 && info.num_trans != 0 { t.expand = true; t.expand_trns = true; png_copy = false; }
    if pdf_major == 1 && pdf_minor < 4 && info.color_type & MASK_ALPHA != 0 { t.strip_alpha = true; png_copy = false; }
    if info.bit_depth == 16 && hicolor == 0 { t.chop_16 = true; png_copy = false; }
    let int_file_gamma = if info.valid & V_GAMA != 0 { info.gamma } else { 0 };
    let (mut set_file_gamma, mut set_screen_gamma) = (0, 0);
    if p.image_apply_gamma != 0 {
        let file = if info.valid & V_GAMA != 0 { info.gamma as f64 * 0.00001 } else { 1000.0 / p.image_gamma as f64 };
        let scrn = translate_gamma_flags(convert_gamma_value(p.gamma as f64 / 1000.0)?, true);
        let file = translate_gamma_flags(convert_gamma_value(file)?, false);
        if file <= 0 || scrn <= 0 { return Err(png_error()); }
        if (LIB_GAMMA_MIN..=LIB_GAMMA_MAX).contains(&file) && (LIB_GAMMA_MIN..=LIB_GAMMA_MAX).contains(&scrn) {
            (set_file_gamma, set_screen_gamma) = (file, scrn);
        }
        png_copy = false;
    }

    let mut palette = info.palette.clone();
    {
        let mut fg = if set_file_gamma != 0 { set_file_gamma } else { info.chunk_gamma };
        if fg == 0 && set_screen_gamma != 0 { fg = reciprocal(set_screen_gamma); }
        let (mut sg, mut gc) = (set_screen_gamma, false);
        if fg > 0 { if sg > 0 { gc = gamma_threshold(fg, sg); } else { sg = reciprocal(fg); } }
        else { fg = FP_1; sg = FP_1; }
        t.gamma = gc;
        if t.strip_alpha { t.expand_trns = false; }
        if t.gamma {
            let corr = if sg > 0 { reciprocal2(sg, fg) } else { FP_1 };
            if info.bit_depth <= 8 { t.gamma_table = build_8bit_table(corr); }
            else {
                let sb = if info.color_type & MASK_COLOR != 0 {
                    info.sig_rgb[0].max(info.sig_rgb[1]).max(info.sig_rgb[2])
                } else { info.sig_gray } as u32;
                let mut shift = if sb > 0 && sb < 16 { 16 - sb } else { 0 };
                if t.chop_16 && shift < 16 - MAX_GAMMA_8 { shift = 16 - MAX_GAMMA_8; }
                shift = shift.min(8);
                t.gamma_shift = shift;
                t.gamma_16_table = if t.chop_16 { build_16to8_table(shift, reciprocal(corr)) } else { build_16bit_table(shift, corr) };
            }
            if info.color_type == COLOR_PALETTE {
                for c in &mut palette { *c = c.map(|v| t.gamma_table[v as usize]); }
                t.gamma = false;
            }
        }
    }

    let (mut color_type, mut bit_depth) = (info.color_type, info.bit_depth);
    if t.expand {
        if color_type == COLOR_PALETTE {
            color_type = if info.num_trans > 0 { COLOR_RGB_ALPHA } else { COLOR_RGB }; bit_depth = 8;
        } else {
            if info.num_trans != 0 && t.expand_trns { color_type |= MASK_ALPHA; }
            if bit_depth < 8 { bit_depth = 8; }
        }
    }
    if bit_depth == 16 && t.chop_16 { bit_depth = 8; }
    if t.strip_alpha { color_type &= !MASK_ALPHA; }
    let channels = if color_type != COLOR_PALETTE && color_type & MASK_COLOR != 0 { 3 } else { 1 }
        + u32::from(color_type & MASK_ALPHA != 0);
    let out_depth = channels * bit_depth as u32;

    w.printf(format_args!("/Width {}\n/Height {}\n/BitsPerComponent {}\n", info.width as i32, info.height as i32, bit_depth as i32));
    w.puts(b"/ColorSpace ");
    let put_cs = |w: &mut Writer<'_>, rgb: bool| {
        if p.colorspace_ref != 0 { w.printf(format_args!("{} 0 R\n", p.colorspace_ref)); }
        else { w.puts(if rgb { b"/DeviceRGB\n" } else { b"/DeviceGray\n" }); }
    };

    let copy_ok = png_copy && (pdf_major > 1 || pdf_minor > 1) && info.interlace_type == 0
        && matches!(color_type, COLOR_GRAY | COLOR_RGB) && p.image_apply_gamma == 0
        && (info.valid & V_GAMA == 0 || int_file_gamma == FP_1)
        && info.valid & (V_CHRM | V_ICCP | V_SBIT | V_SRGB | V_BKGD | V_HIST | V_TRNS | V_SPLT) == 0;
    let mut needs_page_group = false;
    if copy_ok {
        put_cs(&mut w, color_type != COLOR_GRAY);
        w.op(Op::TexPrint(b" (PNG copy)".to_vec()));
        copy_png(&mut w, data, info.width, color_type, bit_depth)?;
    } else {
        let max_row = rowbytes(64, (info.width + 7) & !7) + 9;
        let mut r = Rows {
            idat: Idat {
                inp: Input { d: data, pos: info.idat_data, crc: zlib_rs::crc32::crc32(0, &C_IDAT.to_be_bytes()), chunk_name: C_IDAT },
                idat_size: info.idat_size, z: Inflate::new(true, 15), zin: &[], zin_pos: 0, zstream_ended: false,
            },
            row_buf: vec![0u8; max_row], prev_row: vec![0u8; max_row], kernels: p.kernels, t,
            palette: palette.clone(), trans_alpha: info.trans_alpha.clone(), num_trans: info.num_trans,
            trans_gray: info.trans_gray, trans_rgb: info.trans_rgb,
            file_color_type: info.color_type, file_bit_depth: info.bit_depth,
            file_channels: info.channels as u8, file_pixel_depth: info.pixel_depth as u8,
        };
        match color_type {
            COLOR_PALETTE => {
                let pal_obj = w.new_obj();
                if p.colorspace_ref != 0 { w.printf(format_args!("{} 0 R\n", p.colorspace_ref)); }
                else {
                    w.printf(format_args!("[/Indexed /DeviceRGB {} ", palette.len() as i32 - 1));
                    w.num(pal_obj); w.puts(b" 0 R]\n");
                }
                w.op(Op::BeginStream); w.raw(read_image(&mut r, info, out_depth)?); w.op(Op::EndStream);
                w.op(Op::BeginDict { obj: ObjNo::Slot(pal_obj), level: 0 }); w.op(Op::BeginStream);
                let mut pal = Vec::with_capacity(palette.len() * 3);
                for c in &palette { pal.extend_from_slice(c); }
                w.raw(pal); w.op(Op::EndStream);
            }
            COLOR_GRAY | COLOR_RGB => {
                put_cs(&mut w, color_type != COLOR_GRAY);
                w.op(Op::BeginStream); w.raw(read_image(&mut r, info, out_depth)?); w.op(Op::EndStream);
            }
            _ => {
                let (device_rgb, with_alpha) = (color_type == COLOR_RGB_ALPHA, pdf_minor >= 4 || pdf_major > 1);
                put_cs(&mut w, device_rgb);
                if with_alpha {
                    let smask_obj = w.new_obj();
                    w.puts(b"/SMask "); w.num(smask_obj); w.puts(b" 0 R\n");
                    let smask_size = rowbytes(out_depth, info.width) / if device_rgb { 4 } else { 2 } * info.height as usize;
                    let mut smask = Vec::new();
                    if smask.try_reserve_exact(smask_size).is_err() { return Err(Fail::xmalloc(smask_size)); }
                    w.op(Op::BeginStream);
                    let px = if info.interlace_type == 0 {
                        read_image_split(&mut r, info, out_depth, device_rgb, bit_depth == 16, &mut smask)?
                    } else {
                        let image = read_image(&mut r, info, out_depth)?;
                        split_alpha(image, device_rgb, bit_depth == 16, &mut smask)
                    };
                    w.raw(px); w.op(Op::EndStream); w.op(Op::Flush);
                    w.op(Op::BeginDict { obj: ObjNo::Slot(smask_obj), level: 0 });
                    w.puts(b"/Type /XObject\n/Subtype /Image\n");
                    w.printf(format_args!(
                        "/Width {}\n/Height {}\n/BitsPerComponent {}\n",
                        info.width as i32, info.height as i32, if bit_depth == 16 { 8 } else { bit_depth as i32 }
                    ));
                    w.puts(b"/ColorSpace /DeviceGray\n");
                    w.op(Op::BeginStream); w.raw(smask); w.op(Op::EndStream);
                    needs_page_group = true;
                } else {
                    w.op(Op::BeginStream); w.raw(read_image(&mut r, info, out_depth)?); w.op(Op::EndStream);
                }
            }
        }
    }
    w.op(Op::Flush);
    Ok(PngOutput { ops: w.ops, needs_page_group })
}

fn read_image(r: &mut Rows<'_>, info: &PngInfo, out_depth: u32) -> Result<Vec<u8>, Fail> {
    let (out_rowbytes, h) = (rowbytes(out_depth, info.width), info.height as usize);
    let (total, mut image) = (out_rowbytes * h, Vec::new());
    if info.interlace_type == 0 {
        let _ = image.try_reserve_exact(total);
        let used = (info.width as usize * out_depth as usize) % 8;
        let mut sink = Whole { image, out_rowbytes, keep_mask: if used == 0 { 0xff } else { !(0xffu8 >> used) } };
        read_rows(r, info, &mut sink)?;
        return Ok(sink.image);
    }
    if Vec::<u8>::new().try_reserve_exact(total).is_ok() { image = vec![0u8; total]; }
    let reach = |img: &mut Vec<u8>, end: usize| -> Result<(), Fail> {
        if img.len() < end {
            if img.try_reserve(end - img.len()).is_err() { return Err(Fail::xmalloc(end)); }
            img.resize(end, 0);
        }
        Ok(())
    };
    const PASS: [(u32, u32, u32, u32, u32); 7] = [
        (0, 8, 0, 8, 1), (4, 8, 0, 8, 5), (0, 4, 4, 8, 1), (2, 4, 0, 4, 3),
        (0, 2, 2, 4, 1), (1, 2, 0, 2, 2), (0, 1, 1, 2, 1),
    ];
    let file_row = rowbytes(info.pixel_depth, info.width);
    for (xs, xi, ys, yi, min_w) in PASS {
        r.prev_row[..file_row + 1].fill(0);
        if info.width < min_w { continue; }
        let (iwidth, mut y) = ((info.width + xi - 1 - xs) / xi, ys as usize);
        while y < h {
            let ri = r.read_row(iwidth)?;
            reach(&mut image, (y + 1) * out_rowbytes)?;
            let (dst, pd) = (&mut image[y * out_rowbytes..(y + 1) * out_rowbytes], ri.pixel_depth as usize);
            if pd >= 8 {
                let n = pd / 8;
                for i in 0..iwidth as usize {
                    let x = xs as usize + i * xi as usize;
                    dst[x * n..(x + 1) * n].copy_from_slice(&r.row_buf[1 + i * n..1 + (i + 1) * n]);
                }
            } else {
                let mask = ((1u16 << pd) - 1) as u8;
                for i in 0..iwidth as usize {
                    let (sb, db) = (i * pd, (xs as usize + i * xi as usize) * pd);
                    let v = (r.row_buf[1 + (sb >> 3)] >> (8 - pd - (sb & 7))) & mask;
                    let sh = 8 - pd - (db & 7);
                    dst[db >> 3] = (dst[db >> 3] & !(mask << sh)) | (v << sh);
                }
            }
            y += yi as usize;
        }
    }
    reach(&mut image, total)?;
    r.idat.finish_idat()?;
    Ok(image)
}

fn read_image_split(r: &mut Rows<'_>, info: &PngInfo, out_depth: u32, rgb: bool, wide: bool, smask: &mut Vec<u8>) -> Result<Vec<u8>, Fail> {
    let (color_bytes, total) = match (rgb, wide) { (false, false) => (1, 2), (false, true) => (2, 4), (true, false) => (3, 4), (true, true) => (6, 8) };
    let out_rowbytes = rowbytes(out_depth, info.width);
    let color_row = out_rowbytes / total * color_bytes;
    let mut color = Vec::new();
    let _ = color.try_reserve_exact(color_row * info.height as usize + 1);
    let mut sink = Split { color, smask, color_row, out_rowbytes, color_bytes, total, rgb, wide, split: r.kernels.split };
    read_rows(r, info, &mut sink)?;
    let mut color = sink.color;
    color.shrink_to_fit();
    Ok(color)
}

trait RowSink { fn reserve(&mut self, y: usize) -> Result<(), Fail>; fn take(&mut self, row: &[u8]); }

fn read_rows(r: &mut Rows<'_>, info: &PngInfo, sink: &mut impl RowSink) -> Result<(), Fail> {
    if let Some(buf) = r.group_buffer(info.width, info.height) {
        r.read_plain_rows(info.width, info.height, buf, sink)?;
    } else {
        let file_row = rowbytes(info.pixel_depth, info.width);
        r.prev_row[..file_row + 1].fill(0);
        for y in 0..info.height as usize {
            let ri = r.read_row(info.width)?;
            sink.reserve(y)?;
            sink.take(&r.row_buf[1..=ri.rowbytes]);
        }
    }
    r.idat.finish_idat()
}

struct Whole { image: Vec<u8>, out_rowbytes: usize, keep_mask: u8 }
impl RowSink for Whole {
    fn reserve(&mut self, y: usize) -> Result<(), Fail> {
        let end = (y + 1) * self.out_rowbytes;
        self.image.try_reserve(end - self.image.len()).map_err(|_| Fail::xmalloc(end))
    }
    fn take(&mut self, row: &[u8]) {
        self.image.extend_from_slice(row);
        let last = self.image.len() - 1;
        self.image[last] &= self.keep_mask;
    }
}

struct Split<'a> {
    color: Vec<u8>, smask: &'a mut Vec<u8>, color_row: usize, out_rowbytes: usize,
    color_bytes: usize, total: usize, rgb: bool, wide: bool,
    split: fn(&[u8], &mut [u8], &mut [u8], bool, bool),
}
impl RowSink for Split<'_> {
    fn reserve(&mut self, y: usize) -> Result<(), Fail> {
        self.color.try_reserve((y + 1) * self.color_row + 1 - self.color.len())
            .map_err(|_| Fail::xmalloc((y + 1) * self.out_rowbytes))
    }
    fn take(&mut self, row: &[u8]) {
        let (n, c0, a0) = (row.len() / self.total, self.color.len(), self.smask.len());
        self.color.resize(c0 + n * self.color_bytes + 1, 0);
        self.smask.resize(a0 + n, 0);
        (self.split)(row, &mut self.color[c0..], &mut self.smask[a0..], self.rgb, self.wide);
        self.color.truncate(c0 + n * self.color_bytes);
    }
}

pub fn split_row(row: &[u8], color: &mut [u8], alpha: &mut [u8], rgb: bool, wide: bool) {
    match (rgb, wide) {
        (false, false) => split_blocks::<1, 2>(row, color, alpha),
        (false, true) => split_blocks::<2, 4>(row, color, alpha),
        (true, false) => split_blocks::<3, 4>(row, color, alpha),
        (true, true) => split_blocks::<6, 8>(row, color, alpha),
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
pub fn split_row_avx2(row: &[u8], color: &mut [u8], alpha: &mut [u8], rgb: bool, wide: bool) {
    match (rgb, wide) {
        (false, false) => split_gray_avx2(row, color, alpha),
        (false, true) => split_blocks::<2, 4>(row, color, alpha),
        (true, false) => split_rgba_avx2(row, color, alpha),
        (true, true) => split_blocks::<6, 8>(row, color, alpha),
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[inline(never)]
fn split_gray_avx2(row: &[u8], color: &mut [u8], alpha: &mut [u8]) {
    for ((p, c), a) in row.as_chunks::<2>().0.iter().zip(color.iter_mut()).zip(alpha.iter_mut()) { *c = p[0]; *a = p[1]; }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[inline(never)]
fn split_rgba_avx2(row: &[u8], color: &mut [u8], alpha: &mut [u8]) {
    use core::arch::x86_64::*;
    let (px, _) = row.as_chunks::<32>();
    let order = _mm256_setr_epi8(
        0, 1, 2, 4, 5, 6, 8, 9, 10, 12, 13, 14, 3, 7, 11, 15, 0, 1, 2, 4, 5, 6, 8, 9, 10, 12, 13, 14, 3, 7, 11, 15,
    );
    let gather = _mm256_setr_epi32(0, 1, 2, 4, 5, 6, 3, 7);
    for ((s, c), a) in px.iter().zip(color.as_chunks_mut::<24>().0).zip(alpha.as_chunks_mut::<8>().0) {
        let q = |k: usize| i64::from_le_bytes(s[k * 8..][..8].try_into().unwrap());
        let v = _mm256_permutevar8x32_epi32(_mm256_shuffle_epi8(_mm256_setr_epi64x(q(0), q(1), q(2), q(3)), order), gather);
        let (lo, hi) = (_mm256_castsi256_si128(v), _mm256_extracti128_si256::<1>(v));
        c[..8].copy_from_slice(&_mm_cvtsi128_si64(lo).to_le_bytes());
        c[8..16].copy_from_slice(&_mm_extract_epi64::<1>(lo).to_le_bytes());
        c[16..].copy_from_slice(&_mm_cvtsi128_si64(hi).to_le_bytes());
        *a = _mm_extract_epi64::<1>(hi).to_le_bytes();
    }
    let done = px.len() * 8;
    split_blocks::<3, 4>(&row[done * 4..], &mut color[done * 3..], &mut alpha[done..]);
}

#[inline(always)]
fn split_blocks<const COLOR: usize, const TOTAL: usize>(row: &[u8], dc: &mut [u8], da: &mut [u8]) {
    const B: usize = 16;
    let n = row.len() / TOTAL;
    let (row, dc, da, blocks) = (&row[..n * TOTAL], &mut dc[..n * COLOR + 1], &mut da[..n], n / B);
    for k in 0..blocks {
        let (s, a) = (&row[k * B * TOTAL..(k + 1) * B * TOTAL], &mut da[k * B..(k + 1) * B]);
        for i in 0..B { a[i] = s[i * TOTAL + COLOR]; }
        let c = &mut dc[k * B * COLOR..(k + 1) * B * COLOR + 1];
        for i in 0..B {
            if COLOR == 3 && TOTAL == 4 { c[i * 3..i * 3 + 4].copy_from_slice(&s[i * 4..i * 4 + 4]); }
            else { for j in 0..COLOR { c[i * COLOR + j] = s[i * TOTAL + j]; } }
        }
    }
    for i in blocks * B..n {
        da[i] = row[i * TOTAL + COLOR];
        for j in 0..COLOR { dc[i * COLOR + j] = row[i * TOTAL + j]; }
    }
}

fn split_alpha(image: Vec<u8>, rgb: bool, wide: bool, smask: &mut Vec<u8>) -> Vec<u8> {
    match (rgb, wide) {
        (false, false) => split_pixels::<1, 2>(image, smask),
        (false, true) => split_pixels::<2, 4>(image, smask),
        (true, false) => split_pixels::<3, 4>(image, smask),
        (true, true) => split_pixels::<6, 8>(image, smask),
    }
}

fn split_pixels<const COLOR: usize, const TOTAL: usize>(mut image: Vec<u8>, smask: &mut Vec<u8>) -> Vec<u8> {
    let n = image.len() / TOTAL;
    smask.extend(image.chunks_exact(TOTAL).map(|p| p[COLOR]));
    for i in 0..n { for k in 0..COLOR { image[i * COLOR + k] = image[i * TOTAL + k]; } }
    image.truncate(n * COLOR);
    image.shrink_to_fit();
    image
}
