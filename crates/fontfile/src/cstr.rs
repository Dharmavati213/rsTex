//! C-string helpers, glibc `sscanf`/`%g`, and platform-independent `atan`.

#[inline] pub(crate) fn at(buf: &[u8], i: usize) -> u8 { buf.get(i).copied().unwrap_or(0) }

#[inline]
pub(crate) fn strlen(buf: &[u8], start: usize) -> usize {
    let mut i = start;
    while i < buf.len() && buf[i] != 0 { i += 1; }
    i - start
}

#[inline]
pub(crate) fn cstr(buf: &[u8], start: usize) -> &[u8] {
    if start >= buf.len() { &[] } else { &buf[start..start + strlen(buf, start)] }
}

#[inline]
pub(crate) fn str_prefix(buf: &[u8], start: usize, s: &[u8]) -> bool { start <= buf.len() && buf[start..].starts_with(s) }

pub(crate) fn strchr(buf: &[u8], start: usize, c: u8) -> Option<usize> {
    let mut i = start;
    while i < buf.len() && buf[i] != 0 { if buf[i] == c { return Some(i); } i += 1; }
    None
}

fn find_byte(s: &[u8], mut i: usize, b: u8) -> usize {
    const LO: u64 = 0x0101_0101_0101_0101;
    const HI: u64 = 0x8080_8080_8080_8080;
    let f = LO * b as u64;
    while i + 8 <= s.len() {
        let w = u64::from_le_bytes(s[i..i + 8].try_into().expect("eight bytes")) ^ f;
        let m = w.wrapping_sub(LO) & !w & HI;
        if m != 0 { return i + (m.trailing_zeros() / 8) as usize; }
        i += 8;
    }
    while i < s.len() && s[i] != b { i += 1; }
    i
}

pub(crate) fn strstr(buf: &[u8], start: usize, pat: &[u8]) -> Option<usize> {
    let s = buf.get(start..).unwrap_or(&[]);
    let s = &s[..find_byte(s, 0, 0)];
    if pat.is_empty() { return Some(start); }
    if s.len() < pat.len() { return None; }
    let (first, last, mut i) = (pat[0], s.len() - pat.len(), 0);
    loop {
        i = find_byte(s, i, first);
        if i > last { return None; }
        if (pat.len() < 2 || s[i + 1] == pat[1]) && &s[i..i + pat.len()] == pat { return Some(start + i); }
        i += 1;
    }
}

pub(crate) fn str_suffix(buf: &[u8], begin: usize, end: usize, s: &[u8]) -> bool {
    if end == 0 { return false; }
    let mut s1 = end as isize - 1;
    if at(buf, s1 as usize) == 10 { s1 -= 1; }
    let mut s2 = s.len() as isize - 1;
    while s1 >= begin as isize && s2 >= 0 {
        if at(buf, s1 as usize) != s[s2 as usize] { return false; }
        s1 -= 1; s2 -= 1;
    }
    s2 < 0
}

pub(crate) fn ascii_ieq(s: &[u8], t: &[u8]) -> bool { s.len() == t.len() && s.iter().zip(t).all(|(a, b)| a.eq_ignore_ascii_case(b)) }
#[inline] pub(crate) fn is_space(c: u8) -> bool { c == b' ' || (9..=13).contains(&c) }
#[inline] pub(crate) fn ftoi(f: f32) -> i32 { if f.is_nan() || !(-2147483648.0..2147483648.0).contains(&f) { i32::MIN } else { f as i32 } }
#[inline] pub(crate) fn dtol(d: f64) -> i64 { if d.is_nan() || !(-9223372036854775808.0..9223372036854775808.0).contains(&d) { i64::MIN } else { d as i64 } }

pub(crate) fn zround(r: f64) -> i64 {
    if r > 2147483647.0 { 2147483647 } else if r < -2147483647.0 { -2147483647 }
    else if r >= 0.0 { dtol(r + 0.5) } else { dtol(r - 0.5) }
}

pub(crate) use rstex_pdfio::write_int as push_i64;

pub(crate) fn push_hex(out: &mut Vec<u8>, mut v: u64, width: usize) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let (mut d, mut i) = ([0u8; 16], 16);
    while v != 0 { i -= 1; d[i] = HEX[(v & 15) as usize]; v >>= 4; }
    for _ in (16 - i)..width { out.push(b'0'); }
    out.extend_from_slice(&d[i..]);
}

pub(crate) struct Scan<'a> { s: &'a [u8], pub i: usize }

impl<'a> Scan<'a> {
    pub fn new(s: &'a [u8], start: usize) -> Scan<'a> { Scan { s, i: start } }
    #[inline] fn peek(&self) -> u8 { at(self.s, self.i) }
    pub fn skip_ws(&mut self) { while is_space(self.peek()) { self.i += 1; } }

    pub fn lit(&mut self, pat: &[u8]) -> bool {
        for &p in pat {
            if p == b' ' { self.skip_ws(); }
            else if self.peek() == p { self.i += 1; }
            else { return false; }
        }
        true
    }

    pub fn int(&mut self, mut base: u32, mut width: usize) -> Option<i64> {
        self.skip_ws();
        let (mut neg, mut got_any) = (false, false);
        if width > 0 && matches!(self.peek(), b'-' | b'+') { neg = self.peek() == b'-'; self.i += 1; width -= 1; }
        if width > 0 && self.peek() == b'0' {
            got_any = true; self.i += 1; width -= 1;
            let c = self.peek().to_ascii_lowercase();
            if width > 0 && c == b'x' && (base == 0 || base == 16) { base = 16; self.i += 1; width -= 1; }
            else if width > 0 && c == b'b' && base == 0 { base = 2; self.i += 1; width -= 1; }
            else if base == 0 { base = 8; }
        }
        if base == 0 { base = 10; }
        let (mut v, mut over) = (0i64, false);
        while width > 0 {
            let d = match self.peek() {
                c @ b'0'..=b'9' => (c - b'0') as u32, c @ b'a'..=b'f' => (c - b'a') as u32 + 10,
                c @ b'A'..=b'F' => (c - b'A') as u32 + 10, _ => 99,
            };
            if d >= base { break; }
            got_any = true;
            match v.checked_mul(base as i64).and_then(|x| x.checked_add(d as i64)) {
                Some(x) => v = x, None => { over = true; v = i64::MAX; }
            }
            self.i += 1; width -= 1;
        }
        if !got_any { return None; }
        Some(if over { if neg { i64::MIN } else { i64::MAX } } else if neg { -v } else { v })
    }

    pub fn word(&mut self, width: usize) -> Option<(usize, usize)> {
        self.skip_ws();
        let start = self.i;
        while self.i - start < width && self.peek() != 0 && !is_space(self.peek()) { self.i += 1; }
        (self.i != start).then_some((start, self.i))
    }

    pub fn float(&mut self) -> Option<f32> {
        self.skip_ws();
        let c0 = self.peek();
        if (b'1'..=b'9').contains(&c0) {
            let (s, i, mut j, mut v) = (self.s, self.i, self.i, 0u32);
            while j < s.len() && j - i < 7 && s[j].is_ascii_digit() { v = v * 10 + (s[j] - b'0') as u32; j += 1; }
            if !matches!(at(s, j), b'0'..=b'9' | b'.' | b'e' | b'E') { self.i = j; return Some(v as f32); }
        }
        let (start, mut got_sign) = (self.i, 0);
        if c0 == 0 { return None; }
        if matches!(c0, b'-' | b'+') { got_sign = 1; self.i += 1; if self.peek() == 0 { return None; } }
        let neg = c0 == b'-';
        let c = self.peek().to_ascii_lowercase();
        if c == b'n' {
            for &p in b"nan" { if self.peek().to_ascii_lowercase() != p { return None; } self.i += 1; }
            return Some(if neg { -f32::NAN } else { f32::NAN });
        }
        if c == b'i' {
            for &p in b"inf" { if self.peek().to_ascii_lowercase() != p { return None; } self.i += 1; }
            if self.peek().to_ascii_lowercase() == b'i' {
                for &p in b"inity" { if self.peek().to_ascii_lowercase() != p { return None; } self.i += 1; }
            }
            return Some(if neg { f32::NEG_INFINITY } else { f32::INFINITY });
        }
        let (mut hexa, mut exp_char, mut got_digit, mut got_dot, mut got_e) = (false, b'e', false, false, false);
        if c == b'0' {
            self.i += 1;
            if self.peek().to_ascii_lowercase() == b'x' { hexa = true; exp_char = b'p'; self.i += 1; }
            else { got_digit = true; }
        }
        loop {
            let c = self.peek();
            if c == 0 { break; }
            let last = if self.i > 0 { self.s[self.i - 1].to_ascii_lowercase() } else { 0 };
            if c.is_ascii_digit() || (!got_e && hexa && c.is_ascii_hexdigit()) { got_digit = true; }
            else if got_e && self.i > start && last == exp_char && matches!(c, b'-' | b'+') {}
            else if got_digit && !got_e && c.to_ascii_lowercase() == exp_char { got_e = true; got_dot = true; }
            else if !got_dot && c == b'.' { got_dot = true; }
            else { break; }
            self.i += 1;
        }
        let col = &self.s[start..self.i];
        if col.len() == got_sign || (hexa && col.len() == 2 + got_sign) { return None; }
        if got_e {
            let last = col[col.len() - 1].to_ascii_lowercase();
            if last == exp_char || (matches!(last, b'+' | b'-') && col.len() >= 2 && col[col.len() - 2].to_ascii_lowercase() == exp_char) {
                return None;
            }
        }
        strtof(col)
    }
}

fn strtof(s: &[u8]) -> Option<f32> {
    let (neg, body) = match s[0] { b'-' => (true, 1), b'+' => (false, 1), _ => (false, 0) };
    if s.len() >= body + 2 && matches!(s[body + 1], b'x' | b'X') {
        return strtof_hex(&s[body + 2..]).map(|v| if neg { -v } else { v });
    }
    if s.len() > body && s.len() - body <= 7 && s[body..].iter().all(u8::is_ascii_digit) {
        let v = s[body..].iter().fold(0u32, |v, &c| v * 10 + (c - b'0') as u32) as f32;
        return Some(if neg { -v } else { v });
    }
    if !s[body..].iter().any(u8::is_ascii_digit) { return None; }
    core::str::from_utf8(s).ok()?.parse::<f32>().ok()
}

fn strtof_hex(s: &[u8]) -> Option<f32> {
    let (mut m, mut sticky, mut e, mut i, mut dot, mut any) = (0u64, false, 0i64, 0, false, false);
    while i < s.len() {
        let c = s[i];
        if c == b'.' && !dot { dot = true; }
        else if let Some(d) = (c as char).to_digit(16) {
            any = true;
            if m >> 60 == 0 { m = (m << 4) | d as u64; if dot { e -= 4; } }
            else { if d != 0 { sticky = true; } if !dot { e += 4; } }
        } else { break; }
        i += 1;
    }
    if !any { return Some(0.0); }
    if matches!(s.get(i), Some(b'p' | b'P')) {
        let (mut j, mut eneg) = (i + 1, false);
        if matches!(s.get(j), Some(b'+' | b'-')) { eneg = s[j] == b'-'; j += 1; }
        let (mut x, mut digits) = (0i64, false);
        while j < s.len() && s[j].is_ascii_digit() {
            digits = true; x = (x * 10 + (s[j] - b'0') as i64).min(1 << 40); j += 1;
        }
        if digits { e += if eneg { -x } else { x }; }
    }
    if m == 0 { return Some(0.0); }
    let shift = (64 - m.leading_zeros() as i64 - 24).max(-149 - e);
    if shift > 0 {
        if shift >= 64 {
            let r = u64::from(shift == 64 && (m >> 63) != 0 && (m << 1 != 0 || sticky));
            return Some(scale(r, e + shift));
        }
        let (rem, half, mut r) = (m & ((1u64 << shift) - 1), 1u64 << (shift - 1), m >> shift);
        if rem > half || (rem == half && (sticky || r & 1 == 1)) { r += 1; }
        Some(scale(r, e + shift))
    } else { Some(scale(m, e)) }
}

fn scale(r: u64, e: i64) -> f32 {
    if r == 0 || e < -300 { 0.0 } else if e > 300 { f32::INFINITY } else { (r as f64 * 2f64.powi(e as i32)) as f32 }
}

pub(crate) fn push_g(out: &mut Vec<u8>, x: f64) {
    if x.is_nan() { out.extend_from_slice(if x.is_sign_negative() { b"-nan" } else { b"nan" }); return; }
    if x.is_infinite() { out.extend_from_slice(if x < 0.0 { b"-inf" } else { b"inf" }); return; }
    if x == 0.0 { out.extend_from_slice(if x.is_sign_negative() { b"-0" } else { b"0" }); return; }
    let sci = format!("{x:.5e}");
    let (mant, ex) = sci.split_once('e').expect("{:e} prints an exponent");
    let ex: i32 = ex.parse().expect("{:e} prints a decimal exponent");
    if !(-4..6).contains(&ex) {
        out.extend_from_slice(strip_zeros(mant).as_bytes());
        out.push(b'e'); out.push(if ex < 0 { b'-' } else { b'+' });
        let a = ex.unsigned_abs() as i64;
        if a < 10 { out.push(b'0'); }
        push_i64(out, a);
    } else {
        out.extend_from_slice(strip_zeros(&format!("{:.*}", (5 - ex) as usize, x)).as_bytes());
    }
}

fn strip_zeros(s: &str) -> &str { if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.') } else { s } }

pub fn atan(x: f64) -> f64 {
    const ATANHI: [f64; 4] = [4.63647609000806093515e-01, 7.85398163397448278999e-01, 9.82793723247329054082e-01, 1.57079632679489655800e+00];
    const ATANLO: [f64; 4] = [2.26987774529616870924e-17, 3.06161699786838301793e-17, 1.39033110312309984516e-17, 6.12323399573676603587e-17];
    const AT: [f64; 11] = [
        3.33333333333329318027e-01, -1.99999999998764832476e-01, 1.42857142725034663711e-01, -1.11111104054623557880e-01,
        9.09088713343650656196e-02, -7.69187620504482999495e-02, 6.66107313738753120669e-02, -5.83357013379057348645e-02,
        4.97687799461593236017e-02, -3.65315727442169155270e-02, 1.62858201153657823623e-02,
    ];
    let bits = x.to_bits();
    let (hx, lx) = ((bits >> 32) as u32, bits as u32);
    let (ix, neg) = (hx & 0x7fff_ffff, (hx >> 31) != 0);
    if ix >= 0x4410_0000 {
        if ix > 0x7ff0_0000 || (ix == 0x7ff0_0000 && lx != 0) { return x + x; }
        let r = ATANHI[3] + ATANLO[3];
        return if neg { -r } else { r };
    }
    let (mut z, id) = if ix < 0x3fdc_0000 {
        if ix < 0x3e40_0000 { return x; }
        (x, -1i32)
    } else {
        let a = x.abs();
        if ix < 0x3fe6_0000 { ((2.0 * a - 1.0) / (2.0 + a), 0) }
        else if ix < 0x3ff3_0000 { ((a - 1.0) / (a + 1.0), 1) }
        else if ix < 0x4003_8000 { ((a - 1.5) / (1.0 + 1.5 * a), 2) }
        else { (-1.0 / a, 3) }
    };
    let w0 = z * z;
    let w = w0 * w0;
    let s1 = w0 * (AT[0] + w * (AT[2] + w * (AT[4] + w * (AT[6] + w * (AT[8] + w * AT[10])))));
    let s2 = w * (AT[1] + w * (AT[3] + w * (AT[5] + w * (AT[7] + w * AT[9]))));
    if id < 0 { return z - z * (s1 + s2); }
    z = ATANHI[id as usize] - (z * (s1 + s2) - ATANLO[id as usize] - z);
    if neg { -z } else { z }
}
