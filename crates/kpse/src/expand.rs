//! Variable, tilde, and brace expansion (`variable.c`, `tilde.c`, `expand.c`).
use crate::Kpse;
use crate::names::*;
use crate::sys;

#[inline]
fn is_var_char(c: u8) -> bool { c.is_ascii_alphanumeric() || c == b'_' }

impl Kpse {
    fn with_qualified<R>(&self, var: &[u8], sep: u8, f: impl FnOnce(&[u8]) -> R) -> R {
        let prog = &self.program_name;
        let len = var.len() + 1 + prog.len();
        if len <= 128 {
            let mut buf = [0u8; 128];
            buf[..var.len()].copy_from_slice(var);
            buf[var.len()] = sep;
            buf[var.len() + 1..len].copy_from_slice(prog);
            f(&buf[..len])
        } else {
            let mut key = Vec::with_capacity(len);
            key.extend_from_slice(var);
            key.push(sep);
            key.extend_from_slice(prog);
            f(&key)
        }
    }

    pub(crate) fn getenv_qualified(&self, var: &[u8], sep: u8) -> Option<Vec<u8>> {
        self.with_qualified(var, sep, |k| self.getenv(k))
    }

    fn getenv_qualified_nonempty_into(&self, var: &[u8], sep: u8, out: &mut Vec<u8>) -> bool {
        self.with_qualified(var, sep, |k| self.getenv_nonempty_into(k, out))
    }

    pub fn var_value(&mut self, var: &[u8]) -> Option<Vec<u8>> {
        self.getenv_qualified(var, b'.').filter(|s| !s.is_empty())
            .or_else(|| self.getenv_qualified(var, b'_').filter(|s| !s.is_empty()))
            .or_else(|| self.getenv(var).filter(|s| !s.is_empty()))
            .or_else(|| self.cnf_get(var))
            .map(|v| self.expand_owned(v))
    }

    pub(crate) fn var_value_into(&mut self, var: &[u8], out: &mut Vec<u8>) -> bool {
        if self.env_log.borrow().is_some() {
            return match self.var_value(var) { Some(v) => { out.extend_from_slice(&v); true } None => false };
        }
        let found = self.getenv_qualified_nonempty_into(var, b'.', out)
            || self.getenv_qualified_nonempty_into(var, b'_', out)
            || self.getenv_nonempty_into(var, out)
            || (!self.doing_cnf_init && {
                if !self.cnf_read { self.cnf_read = true; self.load_tables(); }
                self.cnf_lookup(var).is_some_and(|v| { out.extend_from_slice(v); true })
            });
        if !found { return false; }
        if out.contains(&b'$') || out.first() == Some(&b'~') || (out.starts_with(b"!!") && out.get(2) == Some(&b'~')) || DOSISH {
            let expanded = self.expand(out);
            out.clear();
            out.extend_from_slice(&expanded);
        }
        true
    }

    fn expand_owned(&mut self, value: Vec<u8>) -> Vec<u8> {
        if !value.contains(&b'$') { self.tilde_expand(value) } else { self.expand(&value) }
    }

    fn set_expanding(&mut self, var: &[u8], xp: bool) {
        if let Some(e) = self.expansions.iter_mut().find(|e| e.0 == var) { e.1 = xp; }
        else { self.expansions.push((var.to_vec(), xp)); }
    }

    fn expanding_p(&self, var: &[u8]) -> bool {
        self.expansions.iter().find(|e| e.0 == var).is_some_and(|e| e.1)
    }

    fn expand_var(&mut self, out: &mut Vec<u8>, var: &[u8]) -> bool {
        if self.expanding_p(var) {
            self.warn(&[b"kpathsea: variable `", var, b"' references itself (eventually)"].concat());
            return false;
        }
        let value = self.getenv_qualified(var, b'_').filter(|s| !s.is_empty())
            .or_else(|| self.getenv(var).filter(|s| !s.is_empty()))
            .or_else(|| self.cnf_get(var));
        let Some(v) = value else { return false };
        self.set_expanding(var, true);
        let tmp = self.expand(&v);
        self.set_expanding(var, false);
        out.extend_from_slice(&tmp);
        true
    }

    pub fn var_expand(&mut self, src: &[u8]) -> Vec<u8> {
        let (mut out, mut s) = (Vec::with_capacity(src.len()), 0);
        while s < src.len() {
            if src[s] == b'$' {
                s += 1;
                let c = at(src, s);
                if is_var_char(c) {
                    let mut var_end = s + 1;
                    while is_var_char(at(src, var_end)) { var_end += 1; }
                    if !self.expand_var(&mut out, &src[s..var_end]) { out.extend_from_slice(&src[s - 1..var_end]); }
                    s = var_end - 1;
                } else if c == b'{' {
                    s += 1;
                    let mut var_end = s;
                    while at(src, var_end) != 0 && at(src, var_end) != b'}' { var_end += 1; }
                    if at(src, var_end) == 0 {
                        self.warn(&[b"kpathsea: ", src, b": No matching } for ${"].concat());
                        s = var_end - 1;
                    } else {
                        self.expand_var(&mut out, &src[s..var_end]);
                        s = var_end;
                    }
                } else {
                    let mut msg = [b"kpathsea: ", src, b": Unrecognized variable construct `$"].concat();
                    msg.extend_from_slice(&[c, b'\'']);
                    self.warn(&msg);
                    out.push(b'$');
                    if c == 0 { break; }
                    out.push(c);
                }
            } else {
                out.push(src[s]);
            }
            s += 1;
        }
        out
    }

    pub fn expand(&mut self, s: &[u8]) -> Vec<u8> {
        let var_expansion = self.var_expand(s);
        self.tilde_expand(var_expansion)
    }

    pub(crate) fn tilde_expand(&mut self, name_in: Vec<u8>) -> Vec<u8> {
        let (prefix, name): (&[u8], &[u8]) = if name_in.starts_with(b"!!") { (b"!!", &name_in[2..]) } else { (b"", &name_in[..]) };
        if at(name, 0) != b'~' { return if DOSISH { slashify(name_in) } else { name_in }; }
        let (mut c, mut home) = if at(name, 1) != 0 && !is_dir_sep(at(name, 1)) {
            let mut c = 2;
            while !is_dir_sep(at(name, c)) && at(name, c) != 0 { c += 1; }
            (c, sys::home_of_user(&name[1..c]).unwrap_or_else(|| b".".to_vec()))
        } else {
            (1, self.getenv(sys::HOME_VAR).unwrap_or_else(|| b".".to_vec()))
        };
        if is_dir_sep(at(&home, 0)) && is_dir_sep(at(&home, 1)) { home.remove(0); }
        if at(name, c) != 0 && home.last().is_some_and(|&l| is_dir_sep(l)) { c += 1; }
        let expansion = [prefix, &home[..], &name[c.min(name.len())..]].concat();
        if DOSISH { slashify(expansion) } else { expansion }
    }

    pub fn brace_expand(&mut self, path: &[u8]) -> Vec<u8> {
        let xpath = self.var_expand(path);
        let elts: Vec<Vec<u8>> = path_elements(&xpath).into_iter().map(<[u8]>::to_vec).collect();
        let mut ret = Vec::new();
        for elt in &elts {
            ret.extend_from_slice(&self.brace_expand_element(elt, 0));
            ret.push(ENV_SEP);
        }
        ret.pop();
        self.expand_kpse_dot(ret)
    }

    fn brace_expand_element(&mut self, elt: &[u8], depth: u32) -> Vec<u8> {
        let mut pos = 0;
        let expansions = self.brace_expand_list(elt, &mut pos);
        let mut ret = Vec::new();
        for e in &expansions {
            let mut x = self.expand(e);
            if x != *e {
                if depth < 64 { x = self.brace_expand_element(&x, depth + 1); }
                else { self.warn(&[b"kpathsea: ", elt, b": expansion does not end"].concat()); }
            }
            ret.extend_from_slice(&x);
            ret.push(ENV_SEP);
        }
        ret.pop();
        ret
    }

    fn brace_expand_list(&mut self, s: &[u8], text: &mut usize) -> Vec<Vec<u8>> {
        let (mut result, mut partial, mut p) = (Vec::new(), Vec::new(), *text);
        while at(s, p) != 0 && at(s, p) != b'}' {
            let c = at(s, p);
            if c == ENV_SEP || c == b',' {
                expand_append(&mut partial, &s[*text..p]);
                result.append(&mut partial);
                *text = p + 1;
            } else if c == b'{' {
                expand_append(&mut partial, &s[*text..p]);
                p += 1;
                let recurse = self.brace_expand_list(s, &mut p);
                concat_elements(&mut partial, recurse);
                if at(s, p) != b'}' {
                    self.warn(&[b"kpathsea: ", &s[*text..], b": Unmatched {"].concat());
                    p -= 1;
                }
                *text = p + 1;
            } else if c == b'$' && at(s, p + 1) == b'{' {
                p += 2;
                while at(s, p) != 0 && at(s, p) != b'}' { p += 1; }
                if at(s, p) == 0 { break; }
            }
            p += 1;
        }
        expand_append(&mut partial, &s[(*text).min(p)..p]);
        result.append(&mut partial);
        *text = p;
        result
    }

    fn expand_kpse_dot(&mut self, path: Vec<u8>) -> Vec<u8> {
        let Some(dot) = self.getenv(b"KPSE_DOT") else { return path };
        let mut ret = Vec::new();
        for elt in path_elements(&path) {
            if absolute_p(elt, false) || elt.starts_with(b"!!") {
                ret.extend_from_slice(elt);
                ret.push(ENV_SEP);
            } else if elt == b"." {
                ret.extend_from_slice(&dot);
                ret.push(ENV_SEP);
            } else if at(elt, 0) == b'.' && is_dir_sep(at(elt, 1)) {
                ret.extend_from_slice(&dot);
                ret.extend_from_slice(&elt[1..]);
                ret.push(ENV_SEP);
            } else if !elt.is_empty() {
                ret.extend_from_slice(&dot);
                ret.push(b'/');
                ret.extend_from_slice(elt);
                ret.push(ENV_SEP);
            }
        }
        ret.pop();
        ret
    }

    pub fn path_expand(&mut self, path: &[u8]) -> Vec<u8> {
        let ypath = if DOSISH { slashify(path.to_vec()) } else { path.to_vec() };
        let xpath = self.brace_expand(&ypath);
        let elts: Vec<Vec<u8>> = path_elements(&xpath).into_iter().map(<[u8]>::to_vec).collect();
        let mut ret = Vec::new();
        for elt in &elts {
            let Some(id) = self.element_dirs(elt.strip_prefix(b"!!").unwrap_or(elt)) else { continue };
            for d in &self.dir_lists[id] {
                let len = d.dir.len();
                if len == 1 || (len == 3 && name_begins_with_device_g::<DOSISH>(&d.dir) && is_dir_sep(d.dir[2])) {
                    ret.extend_from_slice(&d.dir);
                } else {
                    ret.extend_from_slice(&d.dir[..len - 1]);
                }
                ret.push(ENV_SEP);
            }
        }
        ret.pop();
        ret
    }
}

fn slashify(mut s: Vec<u8>) -> Vec<u8> {
    for c in &mut s { if *c == b'\\' { *c = b'/'; } }
    s
}

fn expand_append(partial: &mut Vec<Vec<u8>>, piece: &[u8]) { concat_elements(partial, vec![piece.to_vec()]); }

fn concat_elements(target: &mut Vec<Vec<u8>>, more: Vec<Vec<u8>>) {
    if more.is_empty() { return; }
    if target.is_empty() { *target = more; return; }
    let mut out = Vec::with_capacity(target.len() * more.len());
    for m in &more { for t in target.iter() { out.push([&t[..], &m[..]].concat()); } }
    *target = out;
}

pub(crate) fn cnf_p(s: Option<&[u8]>) -> bool {
    matches!(s, Some(v) if !v.is_empty() && v[0] != b'f' && v[0] != b'0')
}
