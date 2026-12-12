//! Reading `texmf.cnf` (`cnf.c`).
use crate::names::*;
use crate::{Kpse, format, sys};

impl Kpse {
    pub(crate) fn cnf_get(&mut self, name: &[u8]) -> Option<Vec<u8>> {
        if self.doing_cnf_init { return None; }
        if !self.cnf_read { self.cnf_read = true; self.load_tables(); }
        self.cnf_lookup(name).map(<[u8]>::to_vec)
    }

    pub(crate) fn cnf_lookup(&self, name: &[u8]) -> Option<&[u8]> {
        let prog = &self.program_name;
        let full_len = name.len() + 1 + prog.len();
        if full_len <= 128 {
            let mut buf = [0u8; 128];
            buf[..name.len()].copy_from_slice(name);
            buf[name.len()] = b'.';
            buf[name.len() + 1..full_len].copy_from_slice(prog);
            if DOSISH { buf[..full_len].make_ascii_lowercase(); }
            return self.cnf_entry_ref(&buf[..full_len]).or_else(|| self.cnf_entry_ref(&buf[..name.len()]));
        }
        let mut key = fold_key(name);
        let base_len = key.len();
        key.push(b'.');
        key.extend_from_slice(&fold_key(prog));
        if let Some(v) = self.cnf_entry_ref(&key) { return Some(v); }
        key.truncate(base_len);
        self.cnf_entry_ref(&key)
    }

    pub fn installation_cnf_values(&self, vars: &[&[u8]], progname: &[u8]) -> Vec<Option<Vec<u8>>> {
        let mut k = Kpse::new(crate::Config { process_env: false, tree: Some(self.tree.clone()), program_name: progname.to_vec(), ..crate::Config::default() });
        k.db_state = crate::DbState::Loading;
        k.doing_cnf_init = true;
        k.read_all_cnf();
        k.doing_cnf_init = false;
        let prog = fold_key(progname);
        vars.iter().map(|var| { let key = fold_key(var); k.cnf.get(&[&key[..], b".", &prog].concat()).or_else(|| k.cnf.get(&key)).cloned() }).collect()
    }

    fn cnf_entry_ref(&self, key: &[u8]) -> Option<&[u8]> {
        match &self.index { Some(ix) => ix.cnf(key), None => self.cnf.get(key).map(Vec::as_slice) }
    }

    pub(crate) fn read_all_cnf(&mut self) {
        #[cfg(feature = "prof")]
        let _p = crate::prof::begin(&crate::prof::CNF);
        let cnf_path = self.init_format(format::KPSE_CNF_FORMAT);
        let files = match &cnf_path { Some(st) => self.all_path_search_str(&st.path.clone(), b"texmf.cnf"), None => Vec::new() };
        if files.is_empty() {
            let user_chose = self.getenv(b"TEXMFCNF").is_some_and(|v| !v.is_empty());
            match self.tree.builtin_cnf.clone().filter(|_| !user_chose) {
                Some(text) => self.parse_cnf_text(b"(builtin)", &text),
                None if self.getenv(b"KPATHSEA_WARNING").as_deref() != Some(b"0") => {
                    let path = cnf_path.map(|s| s.path.clone()).unwrap_or_default();
                    self.warn(&[b"kpathsea: configuration file texmf.cnf not found in these directories: ", &path[..]].concat());
                }
                None => {}
            }
            return;
        }
        for file in &files {
            if let Ok(text) = sys::read_file(file) {
                self.recorded.push(file.clone());
                self.parse_cnf_text(file, &text);
            }
        }
    }

    pub(crate) fn parse_cnf_text(&mut self, file: &[u8], text: &[u8]) {
        let (mut lineno, mut it) = (0, read_lines(text).into_iter());
        while let Some(mut line) = it.next() {
            lineno += 1;
            while line.last().is_some_and(|&c| is_space(c)) { line.pop(); }
            while line.last() == Some(&b'\\') {
                line.pop();
                lineno += 1;
                match it.next() {
                    Some(next) => line.extend_from_slice(&next),
                    None => self.warn(&[file, b":", lineno.to_string().as_bytes(), b": (kpathsea) Last line of file ends with \\"].concat()),
                }
            }
            if let Err(msg) = self.do_line(&line, false) {
                self.warn(&[file, b":", lineno.to_string().as_bytes(), b": (kpathsea) ", msg.as_bytes(), b" on line: ", &line[..]].concat());
            }
        }
    }

    pub(crate) fn do_line(&mut self, line_in: &[u8], env_progname: bool) -> Result<(), String> {
        let mut l = 0;
        while is_space(at(line_in, l)) { l += 1; }
        if matches!(at(line_in, l), 0 | b'%' | b'#') { return Ok(()); }
        let mut line = line_in[l..].to_vec();
        let mut value = line.len() as isize - 1;
        while value > 0 {
            if matches!(line[value as usize], b'%' | b'#') {
                value -= 1;
                while value >= 0 && is_space(line[value as usize]) { line[value as usize] = 0; value -= 1; }
            }
            value -= 1;
        }
        if let Some(nul) = line.iter().position(|&c| c == 0) { line.truncate(nul); }

        let mut p = 0;
        while at(&line, p) != 0 && !is_space(at(&line, p)) && at(&line, p) != b'=' && at(&line, p) != b'.' { p += 1; }
        if p == 0 { return Err("No cnf variable name".into()); }
        let var = &line[..p];
        while is_space(at(&line, p)) { p += 1; }
        let mut prog = None;
        if at(&line, p) == b'.' {
            p += 1;
            while is_space(at(&line, p)) { p += 1; }
            let start = p;
            while at(&line, p) != 0 && !is_space(at(&line, p)) && at(&line, p) != b'=' { p += 1; }
            let q = &line[start..p];
            if q.is_empty() { return Err("Empty program name qualifier".into()); }
            for &c in q {
                if c == b'$' || c == b'{' || c == b'}' || is_kpse_sep(c) {
                    return Err(format!("Unlikely character {} in program name", c as char));
                }
            }
            prog = Some(q);
        }
        while is_space(at(&line, p)) { p += 1; }
        if at(&line, p) == b'=' { p += 1; while is_space(at(&line, p)) { p += 1; } }
        let mut end = line.len();
        while end > p && is_space(line[end - 1]) { end -= 1; }
        if end <= p { return Err("No cnf value".into()); }
        let mut value = line[p..end].to_vec();
        if is_env_sep(b':') { for c in &mut value { if *c == b';' { *c = b':'; } } }

        if env_progname {
            let this_prog = prog.map(<[u8]>::to_vec).unwrap_or_else(|| self.program_name.clone());
            self.set_var(var, &value);
            self.set_var(&[var, b"_", &this_prog].concat(), &value);
        } else {
            let lhs = match prog { Some(q) => [var, b".", q].concat(), None => var.to_vec() };
            self.cnf.entry(fold_key(&lhs)).or_insert(value);
            self.casefold_memo = None;
            self.try_std_ext_memo = None;
        }
        Ok(())
    }
}
