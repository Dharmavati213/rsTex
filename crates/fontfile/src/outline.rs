//! Type 1 glyph outline interpreter for `commute` SVG output.

use crate::t1::STANDARD_GLYPH_NAMES;

#[derive(Copy, Clone, Debug, PartialEq)]
pub enum OutlineSeg { Move(f64, f64), Line(f64, f64), Curve(f64, f64, f64, f64, f64, f64), Close }

const C1: u16 = 52845;
const C2: u16 = 22719;
const EEXEC_KEY: u16 = 55665;
const CS_KEY: u16 = 4330;
const MAX_CALLS: u32 = 16;
const STACK: usize = 48;

fn decrypt_into(data: &[u8], key: u16, skip: usize, dst: &mut [u8]) {
    let (mut r, skip) = (key, skip.min(data.len()));
    for &c in &data[..skip] { r = (u16::from(c).wrapping_add(r)).wrapping_mul(C1).wrapping_add(C2); }
    for (d, &c) in dst.iter_mut().zip(&data[skip..]) {
        *d = c ^ (r >> 8) as u8;
        r = (u16::from(c).wrapping_add(r)).wrapping_mul(C1).wrapping_add(C2);
    }
}

fn decrypt(data: &[u8], key: u16, skip: usize, out: &mut Vec<u8>) {
    let (n, at) = (data.len().saturating_sub(skip), out.len());
    out.resize(at + n, 0);
    decrypt_into(data, key, skip, &mut out[at..]);
}

fn is_white(c: u8) -> bool { matches!(c, b' ' | b'\t' | b'\r' | b'\n' | 0 | 12) }
fn find(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    hay.get(from..)?.windows(needle.len()).position(|w| w == needle).map(|i| i + from)
}

fn token<'a>(b: &'a [u8], i: &mut usize) -> &'a [u8] {
    while *i < b.len() && is_white(b[*i]) { *i += 1; }
    let s = *i;
    if s >= b.len() { return &[]; }
    *i += 1;
    if matches!(b[s], b'[' | b']' | b'{' | b'}') { return &b[s..s + 1]; }
    while *i < b.len() && !is_white(b[*i]) && !matches!(b[*i], b'/' | b'[' | b']' | b'{' | b'}') { *i += 1; }
    &b[s..*i]
}

fn int_of(t: &[u8]) -> Option<i64> { std::str::from_utf8(t).ok()?.parse().ok() }
fn real_of(t: &[u8]) -> Option<f64> { std::str::from_utf8(t).ok()?.parse().ok() }

fn split(file: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    if file.first() == Some(&0x80) {
        let (mut clear, mut enc, mut i) = (Vec::new(), Vec::new(), 0);
        while let Some(&0x80) = file.get(i) {
            let kind = *file.get(i + 1)?;
            if kind == 3 { break; }
            let n = u32::from_le_bytes(file.get(i + 2..i + 6)?.try_into().ok()?) as usize;
            let seg = file.get(i + 6..i + 6 + n)?;
            if kind == 1 && enc.is_empty() { clear.extend_from_slice(seg); }
            else if kind == 2 { enc.extend_from_slice(seg); }
            i += 6 + n;
        }
        return Some((clear, enc));
    }
    let at = find(file, b"eexec", 0)? + 5;
    let clear = file[..at].to_vec();
    let mut i = at;
    while i < file.len() && is_white(file[i]) { i += 1; }
    let rest = &file[i..];
    if !(rest.len() >= 4 && rest[..4].iter().all(u8::is_ascii_hexdigit)) { return Some((clear, rest.to_vec())); }
    let (mut enc, mut high) = (Vec::with_capacity(rest.len() / 2), None);
    for &c in rest {
        let v = match c {
            b'0'..=b'9' => c - b'0', b'a'..=b'f' => c - b'a' + 10, b'A'..=b'F' => c - b'A' + 10,
            _ if is_white(c) => continue, _ => break,
        };
        match high.take() { None => high = Some(v), Some(h) => enc.push(h << 4 | v) }
    }
    Some((clear, enc))
}

pub struct T1Outlines {
    clear: Vec<u8>, private: Vec<u8>, len_iv: usize, encrypted: bool,
    subrs: Vec<(u32, u32)>, glyphs: Vec<((u32, u32), (u32, u32))>,
    encoding: [(u32, u32); 256], standard_encoding: bool, pub font_matrix: [f64; 6],
}

impl T1Outlines {
    pub fn parse(file: &[u8]) -> Option<T1Outlines> {
        let (clear, enc) = split(file)?;
        let mut private = Vec::with_capacity(enc.len().saturating_sub(4));
        decrypt(&enc, EEXEC_KEY, 4, &mut private);
        let font_matrix = Self::read_matrix(&clear).unwrap_or([0.001, 0.0, 0.0, 0.001, 0.0, 0.0]);
        let mut f = T1Outlines {
            clear, private, len_iv: 4, encrypted: true, subrs: Vec::new(), glyphs: Vec::with_capacity(256),
            encoding: [(0, 0); 256], standard_encoding: false, font_matrix,
        };
        f.read_encoding();
        f.read_private()?;
        Some(f)
    }

    fn read_matrix(clear: &[u8]) -> Option<[f64; 6]> {
        let mut i = find(clear, b"/FontMatrix", 0)? + 11;
        if token(clear, &mut i) != b"[" { return None; }
        let mut m = [0.0; 6];
        for v in &mut m { *v = real_of(token(clear, &mut i))?; }
        Some(m)
    }

    fn read_encoding(&mut self) {
        let clear = &self.clear;
        let Some(at) = find(clear, b"/Encoding", 0) else { return; };
        let mut i = at + 9;
        if token(clear, &mut i) == b"StandardEncoding" { self.standard_encoding = true; return; }
        loop {
            let t = token(clear, &mut i);
            if t.is_empty() || t == b"def" || t == b"readonly" { return; }
            if t != b"dup" { continue; }
            let Some(code) = int_of(token(clear, &mut i)) else { continue; };
            let name = token(clear, &mut i);
            if (0..256).contains(&code) && name.first() == Some(&b'/') {
                self.encoding[code as usize] = ((i - name.len() + 1) as u32, i as u32);
            }
        }
    }

    fn read_private(&mut self) -> Option<()> {
        let (b, mut i) = (core::mem::take(&mut self.private), 0);
        loop {
            let t = token(&b, &mut i);
            if t.is_empty() { return None; }
            if t == b"/CharStrings" { break; }
            if t == b"/lenIV" {
                match int_of(token(&b, &mut i)) {
                    Some(n) if n < 0 => self.encrypted = false,
                    Some(n) => self.len_iv = n as usize,
                    None => {}
                }
            } else if t == b"/Subrs" {
                let n = int_of(token(&b, &mut i))?;
                self.subrs.resize(n.clamp(0, 65535) as usize, (0, 0));
                loop {
                    let at = i;
                    let t = token(&b, &mut i);
                    if t.is_empty() || matches!(t, b"ND" | b"|-" | b"def") { break; }
                    if t.first() == Some(&b'/') { i = at; break; }
                    if t != b"dup" { continue; }
                    let (k, len) = (int_of(token(&b, &mut i))? as usize, int_of(token(&b, &mut i))? as usize);
                    token(&b, &mut i);
                    let s = i + 1; i = s + len;
                    if i > b.len() { return None; }
                    if let Some(r) = self.subrs.get_mut(k) { *r = (s as u32, i as u32); }
                }
            }
        }
        loop { let t = token(&b, &mut i); if t.is_empty() || t == b"begin" { break; } }
        loop {
            while i < b.len() && is_white(b[i]) { i += 1; }
            let at_name = i;
            if token(&b, &mut i).first() != Some(&b'/') { break; }
            let name = (at_name as u32 + 1, i as u32);
            let len = int_of(token(&b, &mut i))? as usize;
            token(&b, &mut i);
            let s = i + 1; i = s + len;
            if i > b.len() { return None; }
            self.glyphs.push((name, (s as u32, i as u32)));
            token(&b, &mut i);
            let save = i;
            if token(&b, &mut i) != b"def" { i = save; }
        }
        self.private = b;
        Some(())
    }

    pub fn encoding_name(&self, code: usize) -> &[u8] {
        if self.standard_encoding { return STANDARD_GLYPH_NAMES.get(code).copied().unwrap_or(&[]); }
        let Some(&(a, b)) = self.encoding.get(code) else { return &[]; };
        &self.clear[a as usize..b as usize]
    }

    fn charstring(&self, name: &[u8]) -> Option<(usize, usize)> {
        let g = self.glyphs.iter().find(|g| &self.private[g.0.0 as usize..g.0.1 as usize] == name)?;
        Some((g.1.0 as usize, g.1.1 as usize))
    }

    pub fn glyph(&self, name: &[u8]) -> Option<Vec<OutlineSeg>> {
        let cs = self.charstring(name)?;
        let mut it = Interp {
            f: self, out: Vec::with_capacity(32), st: [0.0; STACK], n: 0, ps: Vec::new(),
            x: 0.0, y: 0.0, sbx: 0.0, ox: 0.0, oy: 0.0, flex: None, done: false,
        };
        it.run(cs, 0)?;
        Some(it.out)
    }
}

struct Interp<'a> {
    f: &'a T1Outlines, out: Vec<OutlineSeg>, st: [f64; STACK], n: usize, ps: Vec<f64>,
    x: f64, y: f64, sbx: f64, ox: f64, oy: f64, flex: Option<Vec<(f64, f64)>>, done: bool,
}

impl Interp<'_> {
    fn run(&mut self, range: (usize, usize), depth: u32) -> Option<()> {
        if depth > MAX_CALLS { return None; }
        let raw = self.f.private.get(range.0..range.1)?;
        let (mut stack_buf, mut heap_buf) = ([0u8; 256], Vec::new());
        let code: &[u8] = if self.f.encrypted {
            let n = raw.len().saturating_sub(self.f.len_iv);
            if n <= stack_buf.len() { decrypt_into(raw, CS_KEY, self.f.len_iv, &mut stack_buf[..n]); &stack_buf[..n] }
            else { decrypt(raw, CS_KEY, self.f.len_iv, &mut heap_buf); &heap_buf }
        } else { raw };
        let mut i = 0;
        while i < code.len() && !self.done {
            let c = code[i]; i += 1;
            match c {
                32..=246 => self.push(i32::from(c) as f64 - 139.0),
                247..=250 => { let b = i32::from(*code.get(i)?); i += 1; self.push(f64::from((i32::from(c) - 247) * 256 + b + 108)); }
                251..=254 => { let b = i32::from(*code.get(i)?); i += 1; self.push(f64::from(-(i32::from(c) - 251) * 256 - b - 108)); }
                255 => { let v = i32::from_be_bytes(code.get(i..i + 4)?.try_into().ok()?); i += 4; self.push(f64::from(v)); }
                4 => self.moveto(0.0, self.st[0]),
                5 => self.lineto(self.st[0], self.st[1]),
                6 => self.lineto(self.st[0], 0.0),
                7 => self.lineto(0.0, self.st[0]),
                8 => self.curveto([self.st[0], self.st[1], self.st[2], self.st[3], self.st[4], self.st[5]]),
                9 => { self.out.push(OutlineSeg::Close); self.n = 0; }
                10 => {
                    if self.n == 0 { return None; }
                    self.n -= 1;
                    let r = *self.f.subrs.get(self.st[self.n] as usize)?;
                    self.run((r.0 as usize, r.1 as usize), depth + 1)?;
                }
                11 => return Some(()),
                13 => { self.sbx = self.st[0]; self.x = self.sbx; self.y = 0.0; self.n = 0; }
                14 => { self.done = true; return Some(()); }
                21 => self.moveto(self.st[0], self.st[1]),
                22 => self.moveto(self.st[0], 0.0),
                30 => self.curveto([0.0, self.st[0], self.st[1], self.st[2], self.st[3], 0.0]),
                31 => self.curveto([self.st[0], 0.0, self.st[1], self.st[2], 0.0, self.st[3]]),
                12 => {
                    let e = *code.get(i)?; i += 1;
                    match e {
                        6 => { self.seac(depth)?; return Some(()); }
                        7 => { self.sbx = self.st[0]; self.x = self.sbx; self.y = self.st[1]; self.n = 0; }
                        12 => {
                            if self.n < 2 { return None; }
                            let v = self.st[self.n - 2] / self.st[self.n - 1];
                            self.n -= 1; self.st[self.n - 1] = v;
                        }
                        16 => self.callothersubr()?,
                        17 => { let v = self.ps.pop().unwrap_or(0.0); self.push(v); }
                        33 => { self.x = self.st[0]; self.y = self.st[1]; self.n = 0; }
                        _ => self.n = 0,
                    }
                }
                _ => self.n = 0,
            }
        }
        Some(())
    }

    #[inline] fn push(&mut self, v: f64) { if self.n < STACK { self.st[self.n] = v; self.n += 1; } }

    fn moveto(&mut self, dx: f64, dy: f64) {
        self.x += dx; self.y += dy; self.n = 0;
        if let Some(pts) = &mut self.flex { pts.push((self.x, self.y)); }
        else { self.out.push(OutlineSeg::Move(self.x + self.ox, self.y + self.oy)); }
    }

    fn lineto(&mut self, dx: f64, dy: f64) {
        self.x += dx; self.y += dy; self.n = 0;
        self.out.push(OutlineSeg::Line(self.x + self.ox, self.y + self.oy));
    }

    fn curveto(&mut self, d: [f64; 6]) {
        let (x1, y1) = (self.x + d[0], self.y + d[1]);
        let (x2, y2) = (x1 + d[2], y1 + d[3]);
        self.x = x2 + d[4]; self.y = y2 + d[5]; self.n = 0;
        self.out.push(OutlineSeg::Curve(x1 + self.ox, y1 + self.oy, x2 + self.ox, y2 + self.oy, self.x + self.ox, self.y + self.oy));
    }

    fn callothersubr(&mut self) -> Option<()> {
        if self.n < 2 { return None; }
        let (which, args) = (self.st[self.n - 1] as i32, self.st[self.n - 2] as usize);
        self.n -= 2;
        if args > self.n { return None; }
        match which {
            1 => self.flex = Some(Vec::with_capacity(7)),
            2 => {}
            0 => {
                let pts = self.flex.take()?;
                if pts.len() < 7 { return None; }
                let (ox, oy) = (self.ox, self.oy);
                for a in [&pts[1..4], &pts[4..7]] {
                    self.out.push(OutlineSeg::Curve(a[0].0 + ox, a[0].1 + oy, a[1].0 + ox, a[1].1 + oy, a[2].0 + ox, a[2].1 + oy));
                }
                self.ps.clear(); self.ps.push(self.st[self.n - 1]); self.ps.push(self.st[self.n - 2]);
            }
            _ => {
                self.ps.clear();
                for k in 0..args { self.ps.push(self.st[self.n - 1 - k]); }
            }
        }
        self.n -= args;
        Some(())
    }

    fn seac(&mut self, depth: u32) -> Option<()> {
        let (asb, adx, ady, bchar, achar) = (self.st[0], self.st[1], self.st[2], self.st[3] as usize, self.st[4] as usize);
        self.n = 0;
        let sbx = self.sbx;
        self.run(self.f.charstring(STANDARD_GLYPH_NAMES.get(bchar)?)?, depth + 1)?;
        self.done = false; self.ox = sbx + adx - asb; self.oy = ady;
        self.run(self.f.charstring(STANDARD_GLYPH_NAMES.get(achar)?)?, depth + 1)?;
        self.done = true;
        Some(())
    }
}
