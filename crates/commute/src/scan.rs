//! Zero-allocation lexical helpers over diagram source bytes.

#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub struct Span { pub start: u32, pub end: u32 }

impl Span {
    pub const EMPTY: Span = Span { start: 0, end: 0 };
    #[inline] pub(crate) fn new(start: usize, end: usize) -> Span { Span { start: start as u32, end: end.max(start) as u32 } }
    #[inline] pub fn is_empty(self) -> bool { self.end <= self.start }
    #[inline] pub fn get(self, buf: &[u8]) -> &[u8] { buf.get(self.start as usize..self.end as usize).unwrap_or(&[]) }
}

#[inline] pub(crate) fn is_ws(b: u8) -> bool { matches!(b, b' ' | b'\n' | b'\t' | b'\r') }
#[inline] pub(crate) fn is_letter(b: u8) -> bool { b.is_ascii_alphabetic() }

#[inline]
pub(crate) fn skip_ws(buf: &[u8], mut i: usize, end: usize) -> usize {
    while i < end && is_ws(buf[i]) { i += 1; }
    i
}

pub(crate) fn trim(buf: &[u8], s: Span) -> Span {
    let (mut a, mut b) = (s.start as usize, (s.end as usize).min(buf.len()));
    while a < b && is_ws(buf[a]) { a += 1; }
    while b > a && is_ws(buf[b - 1]) { b -= 1; }
    Span::new(a, b)
}

pub(crate) fn brace_end(buf: &[u8], mut i: usize, end: usize) -> Option<usize> {
    let mut depth = 0i64;
    while i < end {
        match buf[i] {
            b'\\' => { i += 2; continue; }
            b'{' => depth += 1,
            b'}' => { depth -= 1; if depth == 0 { return Some(i); } }
            _ => {}
        }
        i += 1;
    }
    None
}

pub(crate) fn bracket_end(buf: &[u8], mut i: usize, end: usize) -> Option<usize> {
    let mut depth = 0i64;
    i += 1;
    while i < end {
        match buf[i] {
            b'\\' => { i += 2; continue; }
            b'{' => depth += 1,
            b'}' => depth -= 1,
            b']' if depth == 0 => return Some(i),
            _ => {}
        }
        i += 1;
    }
    None
}

pub(crate) fn unbrace(buf: &[u8], s: Span) -> Span {
    let t = trim(buf, s);
    let (a, b) = (t.start as usize, t.end as usize);
    if a < b && buf[a] == b'{' && brace_end(buf, a, b) == Some(b - 1) {
        return trim(buf, Span::new(a + 1, b - 1));
    }
    t
}

pub(crate) struct Items<'a> { buf: &'a [u8], i: usize, end: usize }

pub(crate) fn items(buf: &[u8], s: Span) -> Items<'_> {
    Items { buf, i: s.start as usize, end: (s.end as usize).min(buf.len()) }
}

impl Iterator for Items<'_> {
    type Item = Span;
    fn next(&mut self) -> Option<Span> {
        while self.i < self.end {
            let start = self.i;
            let (mut depth, mut i) = (0i64, start);
            while i < self.end {
                match self.buf[i] {
                    b'\\' => { i += 2; continue; }
                    b'{' => depth += 1,
                    b'}' => depth -= 1,
                    b',' if depth == 0 => break,
                    _ => {}
                }
                i += 1;
            }
            let stop = i.min(self.end);
            self.i = stop + 1;
            let item = trim(self.buf, Span::new(start, stop));
            if !item.is_empty() { return Some(item); }
        }
        None
    }
}

pub(crate) fn keyval(buf: &[u8], item: Span) -> (Span, Option<Span>) {
    let (a, b) = (item.start as usize, (item.end as usize).min(buf.len()));
    let (mut depth, mut i) = (0i64, a);
    while i < b {
        match buf[i] {
            b'\\' => { i += 2; continue; }
            b'{' => depth += 1,
            b'}' => depth -= 1,
            b'=' if depth == 0 => return (trim(buf, Span::new(a, i)), Some(unbrace(buf, Span::new(i + 1, b)))),
            _ => {}
        }
        i += 1;
    }
    (trim(buf, item), None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(buf: &[u8]) -> Span { Span::new(0, buf.len()) }
    fn list(buf: &[u8]) -> Vec<&[u8]> { items(buf, s(buf)).map(|x| x.get(buf)).collect() }

    #[test]
    fn scan_helpers() {
        assert_eq!(list(b"r, ,\"{f,g}\" , a=b,"), vec![&b"r"[..], b"\"{f,g}\"", b"a=b"]);
        assert_eq!(list(b"a\\,b,c"), vec![&b"a\\,b"[..], b"c"]);
        assert!(list(b"  ").is_empty());
        let b = b"shorten >= {3pt}";
        let (k, v) = keyval(b, s(b));
        assert_eq!((k.get(b), v.unwrap().get(b)), (&b"shorten >"[..], &b"3pt"[..]));
        assert_eq!(keyval(b"{a=b}", s(b"{a=b}")).1, None);
        assert_eq!(keyval(b"to=", s(b"to=")).1.unwrap().get(b"to="), b"");
        assert_eq!((bracket_end(b"[a]b]", 0, 5), bracket_end(b"[{]}]", 0, 5), bracket_end(b"[a", 0, 2)), (Some(2), Some(4), None));
        assert_eq!((brace_end(b"{a", 0, 2), unbrace(b"{a", s(b"{a")).get(b"{a")), (None, &b"{a"[..]));
        assert_eq!(list(b"\\"), vec![&b"\\"[..]]);
        let _ = keyval(b"a\\", s(b"a\\"));
    }
}
