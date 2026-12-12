//! writejpg.c: `read_jpg_info` and `write_jpg`.

use crate::out::{Op, SlotAlloc, Writer};
use crate::{Fail, IMAGE_COLOR_B, IMAGE_COLOR_C};

const JPG_GRAY: i32 = 1;
const JPG_RGB: i32 = 3;
const JPG_CMYK: i32 = 4;

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct JpgInfo {
    pub width: i32,
    pub height: i32,
    pub x_res: i32,
    pub y_res: i32,
    pub img_color: i32,
    pub bits_per_component: i32,
    color_space: i32,
    length: usize,
}

struct File<'a> { d: &'a [u8], pos: u64, eof: bool }

impl File<'_> {
    fn getc(&mut self) -> i32 {
        if self.pos < self.d.len() as u64 {
            let c = self.d[self.pos as usize];
            self.pos += 1;
            c as i32
        } else { self.eof = true; -1 }
    }
    fn seek_set(&mut self, p: u64) { self.pos = p; self.eof = false; }
    fn seek_cur(&mut self, d: u64) { self.pos = self.pos.saturating_add(d); self.eof = false; }
    fn read2bytes(&mut self) -> u32 { (self.getc().wrapping_shl(8)).wrapping_add(self.getc()) as u32 }
    fn get_unsigned_pair(&mut self) -> u16 { ((self.getc() as u8 as u16) << 8) | self.getc() as u8 as u16 }
}

fn read_exif_bytes(b: &[u8], p: &mut i64, n: i32, bigendian: bool) -> u32 {
    let at = |i: i64| if i >= 0 && (i as usize) < b.len() { b[i as usize] as u32 } else { 0 };
    let (mut rval, base, n64) = (0u32, *p, n as i64);
    for i in 0..n64 {
        let off = if bigendian { base + i } else { base + n64 - 1 - i };
        rval = (rval << 8).wrapping_add(at(off));
    }
    *p += n64;
    rval
}

fn read_app1_exif(f: &mut File<'_>, length: u16) -> (i32, i32) {
    let mut buf = vec![0u8; length as usize];
    for slot in &mut buf {
        let c = f.getc();
        if c < 0 { break; }
        *slot = c as u8;
    }
    let q = buf.iter().position(|&c| c != 0).unwrap_or(buf.len());
    let th = q as i64;
    let at = |i: i64| if i >= 0 && (i as usize) < buf.len() { buf[i as usize] } else { 0 };
    let be = match (at(th), at(th + 1)) { (b'M', b'M') => true, (b'I', b'I') => false, _ => return (0, 0) };
    let (mut xres, mut yres, mut unit) = (72.0f64, 72.0f64, 1.0f64);
    let (mut val, mut num, mut den) = (0i32, 0i32, 0i32);
    let mut p = th + 2;
    if read_exif_bytes(&buf, &mut p, 2, be) as i32 != 42 { return (0, 0); }
    p = th + read_exif_bytes(&buf, &mut p, 4, be) as i32 as i64;
    let nf = read_exif_bytes(&buf, &mut p, 2, be) as i32;
    for _ in 0..nf {
        let tag = read_exif_bytes(&buf, &mut p, 2, be) as i32;
        let ty = read_exif_bytes(&buf, &mut p, 2, be) as i32;
        read_exif_bytes(&buf, &mut p, 4, be);
        match ty {
            1 | 7 => { val = at(p) as i32; p += 4; }
            3 => { val = read_exif_bytes(&buf, &mut p, 2, be) as i32; p += 2; }
            4 | 9 => val = read_exif_bytes(&buf, &mut p, 4, be) as i32,
            5 | 10 => {
                val = read_exif_bytes(&buf, &mut p, 4, be) as i32;
                let mut rp = th + val as i64;
                num = read_exif_bytes(&buf, &mut rp, 4, be) as i32;
                den = read_exif_bytes(&buf, &mut rp, 4, be) as i32;
            }
            _ => p += 4,
        }
        match tag {
            282 if den != 0 => xres = num.wrapping_div(den) as f64,
            283 if den != 0 => yres = num.wrapping_div(den) as f64,
            296 => match val { 2 => unit = 1.0, 3 => unit = 2.54, _ => {} }
            _ => {}
        }
    }
    ((xres * unit) as i32, (yres * unit) as i32)
}

pub fn read_jpg_info(data: &[u8], pdf_major: i32, pdf_minor: i32) -> Result<JpgInfo, Fail> {
    let mut info = JpgInfo { length: data.len(), ..JpgInfo::default() };
    let mut f = File { d: data, pos: 0, eof: false };
    let (mut x_res, mut y_res) = (0i64, 0i64);
    if f.read2bytes() != 0xFFD8 { return Err(Fail::new("reading JPEG image failed (no JPEG header found)")); }
    let appmk = f.read2bytes() as u16;
    if appmk == 0xFFE0 {
        let _ = f.read2bytes();
        if b"JFIF\0".iter().all(|&b| f.getc() == b as i32) {
            let _ = f.read2bytes();
            let units = f.getc();
            x_res = f.read2bytes() as i64;
            y_res = f.read2bytes() as i64;
            match units {
                1 => {}
                2 => { x_res = (x_res as f64 * 2.54) as i64; y_res = (y_res as f64 * 2.54) as i64; }
                _ => { x_res = 0; y_res = 0; }
            }
        }
        if x_res == 0 && y_res != 0 { x_res = y_res; }
        if y_res == 0 && x_res != 0 { y_res = x_res; }
    } else if appmk == 0xFFE1 {
        let (mut xx, mut yy) = (0, 0);
        let length = f.get_unsigned_pair().wrapping_sub(2);
        if length > 5 {
            let mut sig = [0u8; 5];
            for slot in &mut sig {
                let c = f.getc();
                if c < 0 {
                    info.x_res = x_res.min(i32::MAX as i64) as i32;
                    info.y_res = y_res.min(i32::MAX as i64) as i32;
                    return Ok(info);
                }
                *slot = c as u8;
            }
            if &sig == b"Exif\0" { (xx, yy) = read_app1_exif(&mut f, length - 5); }
        }
        (x_res, y_res) = (xx as i64, yy as i64);
    }
    info.x_res = x_res.min(i32::MAX as i64) as i32;
    info.y_res = y_res.min(i32::MAX as i64) as i32;
    f.seek_set(0);
    loop {
        if f.eof { return Err(Fail::new("reading JPEG image failed (premature file end)")); }
        if f.getc() != 0xFF { return Err(Fail::new("reading JPEG image failed (no marker found)")); }
        match f.getc() {
            0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf => return Err(Fail::new("unsupported type of compression")),
            m @ 0xc0..=0xc3 => {
                if m == 0xc2 && pdf_major == 1 && pdf_minor <= 2 {
                    return Err(Fail::new("cannot use progressive DCT with PDF-1.2"));
                }
                let _ = f.read2bytes();
                info.bits_per_component = (f.getc() as u8) as i32;
                info.height = f.read2bytes() as i32;
                info.width = f.read2bytes() as i32;
                info.color_space = f.getc();
                info.img_color = match info.color_space {
                    JPG_GRAY => IMAGE_COLOR_B,
                    JPG_RGB | JPG_CMYK => IMAGE_COLOR_C,
                    n => return Err(Fail::msg(format!("Unsupported color space {n}").into_bytes())),
                };
                return Ok(info);
            }
            0xd8 | 0xd9 | 0x01 | 0xd0..=0xd7 => {}
            _ => { let n = f.read2bytes().wrapping_sub(2); f.seek_cur(n as u64); }
        }
    }
}

pub fn write_jpg(info: &JpgInfo, colorspace_ref: i32, slots: &mut SlotAlloc) -> Result<Vec<Op>, Fail> {
    let mut w = Writer::new(slots);
    w.puts(b"/Type /XObject\n/Subtype /Image\n");
    w.printf(format_args!(
        "/Width {}\n/Height {}\n/BitsPerComponent {}\n/Length {}\n",
        info.width, info.height, info.bits_per_component, info.length as i32
    ));
    w.puts(b"/ColorSpace ");
    if colorspace_ref != 0 { w.printf(format_args!("{colorspace_ref} 0 R\n")); }
    else {
        match info.color_space {
            JPG_GRAY => w.puts(b"/DeviceGray\n"),
            JPG_RGB => w.puts(b"/DeviceRGB\n"),
            JPG_CMYK => w.puts(b"/DeviceCMYK\n/Decode [1 0 1 0 1 0 1 0]\n"),
            n => return Err(Fail::msg(format!("Unsupported color space {n}").into_bytes())),
        }
    }
    w.puts(b"/Filter /DCTDecode\n>>\nstream\n");
    w.copy_input(0, info.length);
    w.op(Op::EndStream);
    Ok(w.ops)
}
