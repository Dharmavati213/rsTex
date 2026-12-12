//! Zero-alloc deterministic number printing matching TeX/PGF/pdfTeX.

#[inline]
fn to_sp(x: f64) -> i64 {
    ((x * 65536.0 + if x < 0.0 { -0.5 } else { 0.5 }) as i64).clamp(-(1i64 << 46), 1i64 << 46)
}

/// TeX `print_scaled` (§103).
pub(crate) fn print_scaled(out: &mut Vec<u8>, sp: i64) {
    let mut buf = [0u8; 24];
    let neg = sp < 0;
    let mut s = if neg { -sp } else { sp };
    let mut v = (s >> 16) as u64;
    let mut start = 16;
    loop {
        start -= 1;
        buf[start] = b'0' + (v % 10) as u8;
        v /= 10;
        if v == 0 { break; }
    }
    if neg { start -= 1; buf[start] = b'-'; }
    buf[16] = b'.';
    let mut end = 17;
    const UNITY: i64 = 65536;
    s = 10 * (s % UNITY) + 5;
    let mut delta: i64 = 10;
    loop {
        if delta > UNITY { s += 0o100000 - 50000; }
        buf[end] = b'0' + (s / UNITY) as u8;
        end += 1;
        s = 10 * (s % UNITY);
        delta *= 10;
        if s <= delta { break; }
    }
    out.extend_from_slice(&buf[start..end]);
}

fn print_uint(out: &mut Vec<u8>, mut v: u64) {
    let mut tmp = [0u8; 20];
    let mut n = tmp.len();
    loop {
        n -= 1;
        tmp[n] = b'0' + (v % 10) as u8;
        v /= 10;
        if v == 0 { break; }
    }
    out.extend_from_slice(&tmp[n..]);
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum BpRule {
    /// PGF before 3.1.12: `0.99627 * x`.
    #[default]
    Factor,
    /// PGF 3.1.12+: `(2*x +/- 1) * 400 / 803`.
    Exact,
}

impl BpRule {
    pub fn of_version(version: &[u8]) -> BpRule {
        let mut parts = version.split(|&c| c == b'.').map(|p| {
            p.iter().take_while(|c| c.is_ascii_digit()).fold(0u32, |n, &c| n.saturating_mul(10).saturating_add((c - b'0') as u32))
        });
        let have = (parts.next().unwrap_or(0), parts.next().unwrap_or(0), parts.next().unwrap_or(0));
        if have >= (3, 1, 12) { BpRule::Exact } else { BpRule::Factor }
    }

    #[inline]
    pub fn apply(self, sp: i64) -> i64 {
        match self {
            BpRule::Factor => (sp * 65292) / 65536,
            BpRule::Exact => {
                let twice = if sp < 0 { -2 * sp + 1 } else { 2 * sp + 1 };
                let q = (twice * 2 * 400 + 803) / (2 * 803);
                if sp < 0 { -q } else { q }
            }
        }
    }
}

#[inline] pub(crate) fn pgf_bp(out: &mut Vec<u8>, rule: BpRule, pt: f64) { print_scaled(out, rule.apply(to_sp(pt))); }
#[inline] pub(crate) fn pgf_num(out: &mut Vec<u8>, v: f64) { print_scaled(out, to_sp(v)); }

pub(crate) fn print_milli(out: &mut Vec<u8>, q: i64) {
    if q < 0 { out.push(b'-'); }
    let a = q.unsigned_abs();
    print_uint(out, a / 1000);
    let mut f = a % 1000;
    if f != 0 {
        out.push(b'.');
        let mut div = 100;
        while f != 0 { out.push(b'0' + (f / div) as u8); f %= div; div /= 10; }
    }
}

pub(crate) fn fixed(out: &mut Vec<u8>, v: f64, digits: u32) {
    let scale = 10i64.pow(digits.min(9));
    let scaled = ((v * scale as f64 + if v < 0.0 { -0.5 } else { 0.5 }) as i64).clamp(-(1i64 << 60), 1i64 << 60);
    if scaled < 0 { out.push(b'-'); }
    let abs = scaled.unsigned_abs();
    print_uint(out, abs / scale as u64);
    let mut frac = abs % scale as u64;
    if frac != 0 {
        out.push(b'.');
        let mut div = scale as u64 / 10;
        while frac != 0 && div != 0 { out.push(b'0' + (frac / div) as u8); frac %= div; div /= 10; }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fmt(f: impl FnOnce(&mut Vec<u8>)) -> String { let mut o = Vec::new(); f(&mut o); String::from_utf8(o).unwrap() }

    #[test]
    fn scaled_bp_and_fixed() {
        for (sp, s) in [(0, "0.0"), (65536, "1.0"), (-65536, "-1.0"), (32768, "0.5"), (1, "0.00002"), (26214, "0.4"), (1073741823, "16383.99998")] {
            assert_eq!(fmt(|o| print_scaled(o, sp)), s);
        }
        for (pt, s) in [(0.39998, "0.39848"), (0.4, "0.3985"), (0.0, "0.0"), (0.8, "0.79701"), (1.0, "0.99628")] {
            assert_eq!(fmt(|o| pgf_bp(o, BpRule::Factor, pt)), s);
        }
        for (sp, s) in [
            (0, "0.0"), (1, "0.00002"), (-1, "-0.00002"), (2, "0.00003"), (26214, "0.39851"),
            (32768, "0.49814"), (65536, "0.99628"), (-65536, "-0.99628"), (12345, "0.18767"),
            (100000, "1.52019"), (805306, "12.2421"), (170393, "2.59029"), (1073741823, "16322.78954"), (-1073741823, "-16322.78954"),
        ] {
            assert_eq!(fmt(|o| print_scaled(o, BpRule::Exact.apply(sp))), s);
        }
        for v in [&b"3.1.12"[..], b"3.1.13", b"3.2", b"3.2.0a", b"4.0.0", b"3.1.12a", b"10.0"] {
            assert_eq!(BpRule::of_version(v), BpRule::Exact);
        }
        for v in [&b"3.1.11a"[..], b"3.1.11", b"3.1.10", b"3.1", b"3.0.1a", b"2.10", b""] {
            assert_eq!(BpRule::of_version(v), BpRule::Factor);
        }
        for (v, d, s) in [(0.5, 3, "0.5"), (1.0, 3, "1"), (-2.652, 3, "-2.652"), (0.0, 3, "0"), (0.30000000000000004, 5, "0.3"), (0.08, 5, "0.08")] {
            assert_eq!(fmt(|o| fixed(o, v, d)), s);
        }
        for v in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e300, -1e300] {
            let mut o = Vec::new();
            pgf_bp(&mut o, BpRule::Factor, v); pgf_bp(&mut o, BpRule::Exact, v); pgf_num(&mut o, v); fixed(&mut o, v, 3);
        }
    }
}
