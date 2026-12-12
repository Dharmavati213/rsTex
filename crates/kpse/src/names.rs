//! Stateless path and string helpers (`c-pathch.h`, `absolute.c`, `xdirname.c`, `xbasename.c`, `kdefault.c`, `path-elt.c`, `line.c`).

pub const DOSISH: bool = cfg!(windows);
pub const ENV_SEP: u8 = if DOSISH { b';' } else { b':' };

#[inline]
pub(crate) fn at(s: &[u8], i: usize) -> u8 { s.get(i).copied().unwrap_or(0) }
#[inline]
pub(crate) fn is_env_sep(c: u8) -> bool { c == ENV_SEP }
#[inline]
pub(crate) fn is_kpse_sep(c: u8) -> bool { if DOSISH { c == b';' } else { c == b':' || c == b';' } }
#[inline]
pub(crate) const fn is_dir_sep_g<const DOS: bool>(c: u8) -> bool { c == b'/' || (DOS && c == b'\\') }
#[inline]
pub(crate) const fn is_dir_sep(c: u8) -> bool { is_dir_sep_g::<DOSISH>(c) }
#[inline]
pub(crate) const fn is_dir_sep_ch(c: u8) -> bool { c == b'/' }
#[inline]
pub(crate) const fn is_device_sep_g<const DOS: bool>(c: u8) -> bool { DOS && c == b':' }
#[inline]
pub(crate) fn name_begins_with_device_g<const DOS: bool>(n: &[u8]) -> bool { at(n, 0) != 0 && is_device_sep_g::<DOS>(at(n, 1)) }
#[inline]
pub(crate) fn is_unc_name_g<const DOS: bool>(n: &[u8]) -> bool { DOS && n.len() >= 3 && is_dir_sep_g::<DOS>(n[0]) && is_dir_sep_g::<DOS>(n[1]) && n[2].is_ascii_alphanumeric() }
#[inline]
pub(crate) fn file_char_eq(a: u8, b: u8) -> bool { if DOSISH { a.eq_ignore_ascii_case(&b) } else { a == b } }
#[inline]
pub fn file_str_eq(a: &[u8], b: &[u8]) -> bool { if DOSISH { a.eq_ignore_ascii_case(b) } else { a == b } }
pub(crate) fn fold_key(k: &[u8]) -> Vec<u8> { if DOSISH { k.to_ascii_lowercase() } else { k.to_vec() } }
#[inline]
pub fn is_space(c: u8) -> bool { matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r') }

pub fn absolute_p_g<const DOS: bool>(f: &[u8], relative_ok: bool) -> bool {
    let (c0, c1, c2) = (at(f, 0), at(f, 1), at(f, 2));
    is_dir_sep_g::<DOS>(c0)
        || (DOS && ((c0 != 0 && is_device_sep_g::<DOS>(c1)) || (c0 == b'\\' && c1 == b'\\') || (c0 == b'/' && c1 == b'/')))
        || (relative_ok && c0 == b'.' && (is_dir_sep_g::<DOS>(c1) || (c1 == b'.' && is_dir_sep_g::<DOS>(c2))))
}
#[inline]
pub(crate) fn absolute_p(f: &[u8], relative_ok: bool) -> bool { absolute_p_g::<DOSISH>(f, relative_ok) }

pub(crate) fn normalize_path_g<const DOS: bool>(elt: &mut Vec<u8>) -> usize {
    if DOS { for c in elt.iter_mut() { if *c == b'\\' { *c = b'/'; } } }
    let ret = if name_begins_with_device_g::<DOS>(elt) { elt[0] = elt[0].to_ascii_lowercase(); 2 }
        else if is_unc_name_g::<DOS>(elt) { let mut r = 2; while at(elt, r) != 0 && !is_dir_sep_ch(at(elt, r)) { r += 1; } r }
        else { 0 };
    let mut i = ret;
    while is_dir_sep_ch(at(elt, i)) { i += 1; }
    if i > ret + 1 { elt.drain(ret + 1..i); }
    ret
}
#[inline]
pub fn normalize_path(elt: &mut Vec<u8>) -> usize { normalize_path_g::<DOSISH>(elt) }

fn unc_share_end<const DOS: bool>(name: &[u8]) -> Option<usize> {
    let mut l = 2;
    while at(name, l) != 0 && !is_dir_sep_g::<DOS>(at(name, l)) { l += 1; }
    let had = at(name, l) != 0;
    l += 1;
    if had && at(name, l) != 0 && !is_dir_sep_g::<DOS>(at(name, l)) {
        while at(name, l) != 0 && !is_dir_sep_g::<DOS>(at(name, l)) { l += 1; }
        Some(l)
    } else { None }
}

pub fn xbasename_g<const DOS: bool>(name: &[u8]) -> &[u8] {
    let mut base = if name_begins_with_device_g::<DOS>(name) { 2 }
        else if is_unc_name_g::<DOS>(name) { unc_share_end::<DOS>(name).unwrap_or(0) }
        else { 0 };
    for p in base..name.len() { if is_dir_sep_g::<DOS>(name[p]) { base = p + 1; } }
    &name[base.min(name.len())..]
}
#[inline]
pub fn xbasename(name: &[u8]) -> &[u8] { xbasename_g::<DOSISH>(name) }

pub(crate) fn xdirname_g<const DOS: bool>(name: &[u8]) -> Vec<u8> {
    let limit = if name_begins_with_device_g::<DOS>(name) { 2 }
        else if is_unc_name_g::<DOS>(name) { unc_share_end::<DOS>(name).map_or(0, |l| l - 1) }
        else { 0 };
    let mut loc = name.len();
    while loc > limit && !is_dir_sep_g::<DOS>(name[loc - 1]) { loc -= 1; }
    let mut ret = if loc == limit {
        if limit == 0 { b".".to_vec() } else if limit == 2 { vec![name[0], name[1], b'.'] } else { name.to_vec() }
    } else {
        while loc > limit + 1 && is_dir_sep_g::<DOS>(name[loc - 1]) { loc -= 1; }
        name[..loc].to_vec()
    };
    if DOS { for c in &mut ret { if *c == b'\\' { *c = b'/'; } } }
    ret
}
#[inline]
pub(crate) fn xdirname(name: &[u8]) -> Vec<u8> { xdirname_g::<DOSISH>(name) }

#[cfg(any(windows, test))]
pub(crate) fn long_path(input: &[u8], len: usize, find: &mut dyn FnMut(&[u8], bool) -> Option<Vec<u8>>) -> Option<Vec<u8>> {
    let q: Vec<u8> = input.iter().map(|&c| if c == b'/' { b'\\' } else { c }).collect();
    let (mut out, mut p) = (Vec::with_capacity(q.len()), 0);
    if q.starts_with(b"\\\\") {
        out.extend_from_slice(b"//");
        p = 2;
        for _ in 0..2 {
            while p < q.len() && q[p] != b'\\' { out.push(q[p]); p += 1; }
            out.push(b'/');
            p = (p + 1).min(q.len());
        }
    } else if q.len() >= 3 && q[0].is_ascii_alphabetic() && q[1] == b':' && q[2] == b'\\' {
        out.extend_from_slice(&[q[0], b':', b'/']);
        p = 3;
    }
    if out.len() > len { return None; }
    for at in p..q.len() {
        if q[at] != b'\\' { continue; }
        let part_begins = q[..at].iter().rposition(|&c| c == b'\\').map_or(0, |i| i + 1);
        match &q[part_begins..at] {
            b"." => out.extend_from_slice(b"./"),
            b".." => out.extend_from_slice(b"../"),
            _ => { out.extend_from_slice(&find(&q[..at], false)?); out.push(b'/'); }
        }
        if out.len() > len { return None; }
    }
    out.extend_from_slice(&find(&q, true)?);
    (out.len() <= len).then_some(out)
}

pub fn find_suffix(name: &[u8]) -> Option<&[u8]> {
    let rest = &name[name.iter().rposition(|&c| c == b'.')? + 1..];
    (!rest.iter().any(|&c| is_dir_sep(c))).then_some(rest)
}

pub fn remove_suffix(s: &[u8]) -> &[u8] {
    match find_suffix(s) { Some(suffix) => &s[..s.len() - suffix.len() - 1], None => s }
}

pub(crate) fn extend_filename(name: &[u8], default_suffix: &[u8]) -> Vec<u8> {
    let mut out = name.to_vec();
    if find_suffix(name).is_none() { out.push(b'.'); out.extend_from_slice(default_suffix); }
    out
}

pub(crate) fn expand_default(path: Option<&[u8]>, fallback: &[u8]) -> Vec<u8> {
    let Some(path) = path.filter(|p| !p.is_empty()) else { return fallback.to_vec() };
    if is_env_sep(path[0]) { return if path.len() == 1 { fallback.to_vec() } else { [fallback, path].concat() }; }
    if path[path.len() - 1] == ENV_SEP { return [path, fallback].concat(); }
    for loc in 0..path.len() - 1 {
        if is_env_sep(path[loc]) && is_env_sep(path[loc + 1]) { return [&path[..=loc], fallback, &path[loc + 1..]].concat(); }
    }
    path.to_vec()
}

pub(crate) fn path_elements(path: &[u8]) -> Vec<&[u8]> {
    let (mut out, mut start, mut level) = (Vec::new(), 0, 0i32);
    for (p, &c) in path.iter().enumerate() {
        if level == 0 && is_kpse_sep(c) { out.push(&path[start..p]); start = p + 1; }
        else if c == b'{' { level += 1; }
        else if c == b'}' { level -= 1; }
    }
    out.push(&path[start..]);
    out
}

pub fn bytes_to_wide(b: &[u8]) -> Vec<u16> {
    let cont = |i: usize, lo: u8, hi: u8| b.get(i).copied().filter(|c| (lo..=hi).contains(c)).map(|c| (c & 0x3f) as u32);
    let (mut out, mut i) = (Vec::with_capacity(b.len()), 0);
    while i < b.len() {
        let c = b[i];
        let (cp, n) = match c {
            0..=0x7f => (Some(c as u32), 1),
            0xc2..=0xdf => (cont(i + 1, 0x80, 0xbf).map(|x| (c as u32 & 0x1f) << 6 | x), 2),
            0xe0..=0xef => (cont(i + 1, if c == 0xe0 { 0xa0 } else { 0x80 }, 0xbf).zip(cont(i + 2, 0x80, 0xbf)).map(|(x, y)| (c as u32 & 0x0f) << 12 | x << 6 | y), 3),
            0xf0..=0xf4 => (cont(i + 1, if c == 0xf0 { 0x90 } else { 0x80 }, if c == 0xf4 { 0x8f } else { 0xbf }).zip(cont(i + 2, 0x80, 0xbf).zip(cont(i + 3, 0x80, 0xbf))).map(|(x, (y, z))| (c as u32 & 0x07) << 18 | x << 12 | y << 6 | z), 4),
            _ => (None, 1),
        };
        match cp {
            Some(cp) if cp >= 0x10000 => { out.extend_from_slice(&[0xd800 + ((cp - 0x10000) >> 10) as u16, 0xdc00 + ((cp - 0x10000) & 0x3ff) as u16]); i += n; }
            Some(cp) => { out.push(cp as u16); i += n; }
            None => { out.push(0xfffd); i += 1; }
        }
    }
    out
}

pub fn wide_to_bytes(w: &[u16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(w.len());
    for r in char::decode_utf16(w.iter().copied()) {
        match r {
            Ok(c) => out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes()),
            Err(e) => { let u = e.unpaired_surrogate(); out.extend_from_slice(&[0xe0 | (u >> 12) as u8, 0x80 | ((u >> 6) & 0x3f) as u8, 0x80 | (u & 0x3f) as u8]); }
        }
    }
    out
}

pub fn console_text(tail: &mut Vec<u8>, bytes: &[u8]) -> String {
    let data = [&tail[..], bytes].concat();
    tail.clear();
    let (mut out, mut rest) = (String::with_capacity(data.len()), &data[..]);
    loop {
        match std::str::from_utf8(rest) {
            Ok(s) => { out.push_str(s); return out; }
            Err(e) => {
                let (good, bad) = rest.split_at(e.valid_up_to());
                out.push_str(std::str::from_utf8(good).unwrap_or(""));
                let Some(n) = e.error_len() else { tail.extend_from_slice(bad); return out; };
                out.push('\u{fffd}');
                rest = &bad[n..];
            }
        }
    }
}

pub fn names_null_device(name: &[u8]) -> bool {
    let last = name.rsplit(|&c| c == b'/' || c == b'\\').next().unwrap_or(name);
    [&b"nul"[..], b"nul:", b"nul.tex", b"nul:.tex"].iter().any(|n| last.eq_ignore_ascii_case(n))
}

pub(crate) fn read_lines(buf: &[u8]) -> Vec<Vec<u8>> {
    let (mut out, mut line, mut i) = (Vec::new(), Vec::new(), 0);
    while i < buf.len() {
        let c = buf[i];
        i += 1;
        match c {
            b'\n' => out.push(std::mem::take(&mut line)),
            b'\r' => { if i < buf.len() && buf[i] == b'\n' { i += 1; } out.push(std::mem::take(&mut line)); }
            0 => {}
            _ => line.push(c),
        }
    }
    if !line.is_empty() { out.push(line); }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_path_utf16_console_and_null() {
        let mut find = |p: &[u8], _: bool| -> Option<Vec<u8>> {
            Some(match p {
                b"c:\\texlive" => "TeXLive", b"c:\\texlive\\progra~1" => "Program Files", b"c:\\texlive\\progra~1\\sparks.otf" => "Sparks-Bar.otf",
                b".\\d" => "Dir", b".\\d\\x.tex " => "X.tex", b"\\\\host\\share\\a" => "A", b"\\\\host\\share\\a\\b" => "B", _ => return None,
            }.as_bytes().to_vec())
        };
        let mut long = |s: &str| long_path(s.as_bytes(), 500, &mut find).map(|v| String::from_utf8(v).unwrap());
        assert_eq!(long("c:/texlive/progra~1/sparks.otf").as_deref(), Some("c:/TeXLive/Program Files/Sparks-Bar.otf"));
        assert_eq!(long("./d/x.tex ").as_deref(), Some("./Dir/X.tex"));
        assert_eq!(long("//host/share/a/b").as_deref(), Some("//host/share/A/B"));
        assert_eq!(long("c:/texlive/nosuch"), None);
        assert_eq!(long_path(b"c:/texlive", 4, &mut |_, _| Some(b"TeXLive".to_vec())), None);

        for s in ["", "plain.tex", "caf\u{e9}/\u{4e2d}\u{6587}.tex", "\u{1d11e}\u{10ffff}x"] {
            let w: Vec<u16> = s.encode_utf16().collect();
            assert_eq!((bytes_to_wide(s.as_bytes()), wide_to_bytes(&w)), (w.clone(), s.as_bytes().to_vec()));
        }
        assert_eq!(bytes_to_wide(&wide_to_bytes(&[0x41, 0xdc00, 0x42])), [0x41, 0xdc00, 0x42]);
        assert_eq!(bytes_to_wide(b"a\xe9b\xc0\x80\xf4\x90\x80\x80"), [0x61, 0xfffd, 0x62, 0xfffd, 0xfffd, 0xfffd, 0xfffd, 0xfffd, 0xfffd]);

        let mut tail = Vec::new();
        let e = "\u{20ac}".as_bytes();
        assert_eq!(console_text(&mut tail, &e[..2]), "");
        assert_eq!(console_text(&mut tail, &[&e[2..], b"\xff"].concat()), "\u{20ac}\u{fffd}");
        assert!(tail.is_empty());
        assert!(names_null_device(b"c:\\x\\Nul.TeX") && !names_null_device(b"nul/x"));
    }
}
