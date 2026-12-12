//! Numbers as pdfTeX writes them.

pub fn write_int(out: &mut Vec<u8>, n: i64) {
    let (mut buf, mut k, mut m) = ([0u8; 20], 20, n.unsigned_abs());
    loop {
        k -= 1;
        buf[k] = b'0' + (m % 10) as u8;
        m /= 10;
        if m == 0 { break; }
    }
    if n < 0 { out.push(b'-'); }
    out.extend_from_slice(&buf[k..]);
}

const HEX_UPPER: &[u8; 16] = b"0123456789ABCDEF";

pub fn write_hex(out: &mut Vec<u8>, bytes: &[u8]) {
    out.reserve(2 * bytes.len());
    for &b in bytes {
        out.push(HEX_UPPER[(b >> 4) as usize]);
        out.push(HEX_UPPER[(b & 15) as usize]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ints_and_hex() {
        let s = |f: fn(&mut Vec<u8>)| { let mut v = Vec::new(); f(&mut v); String::from_utf8_lossy(&v).into_owned() };
        for (n, t) in [(0i64, "0"), (7, "7"), (-7, "-7"), (10, "10"), (1234567890123, "1234567890123"), (i64::MIN, "-9223372036854775808"), (i64::MAX, "9223372036854775807"), (-100000000, "-100000000"), (-100000001, "-100000001")] {
            let mut v = Vec::new();
            write_int(&mut v, n);
            assert_eq!(String::from_utf8_lossy(&v), t);
        }
        assert_eq!(s(|o| write_hex(o, &[0, 0x0f, 0xab, 0xff])), "000FABFF");
        assert_eq!(s(|o| write_hex(o, &[])), "");
    }
}
