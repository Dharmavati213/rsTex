//! `texfonts.map` font name alias lookup (`fontmap.c`).
use crate::Kpse;
use crate::format::KPSE_FONTMAP_FORMAT;
use crate::names::*;
use crate::sys;
use std::collections::HashMap;

fn token(s: &[u8]) -> &[u8] {
    let mut p = 0;
    while is_space(at(s, p)) { p += 1; }
    let start = p;
    while at(s, p) != 0 && !is_space(at(s, p)) { p += 1; }
    &s[start.min(s.len())..p.min(s.len())]
}

impl Kpse {
    fn map_file_parse(&mut self, map: &mut HashMap<Vec<u8>, Vec<Vec<u8>>>, path: &[u8], map_path: &[u8], depth: u32) {
        if depth > 64 { return; }
        let Ok(text) = std::fs::read(&*sys::path_of(path)) else { return };
        self.recorded.push(path.to_vec());
        self.map_files.push(path.to_vec());
        for (lineno, mut line) in read_lines(&text).into_iter().enumerate() {
            if let Some(c) = line.iter().rposition(|&c| c == b'%').or_else(|| line.windows(2).position(|w| w == b"@c")) {
                line.truncate(c);
            }
            let mut l = 0;
            while is_space(at(&line, l)) { l += 1; }
            let rest = &line[l.min(line.len())..];
            let filename = token(rest);
            let alias = token(&rest[filename.len()..]);
            if filename == b"include" {
                match self.path_search(map_path, alias, false) {
                    Some(inc) => self.map_file_parse(map, &inc, map_path, depth + 1),
                    None => self.warn(&[b"kpathsea: ", path, b":", (lineno + 1).to_string().as_bytes(), b": Can't find fontname include file `", alias, b"'"].concat()),
                }
            } else {
                map.entry(fold_key(alias)).or_default().push(filename.to_vec());
            }
        }
    }

    fn read_all_maps(&mut self) {
        let Some(st) = self.init_format(KPSE_FONTMAP_FORMAT) else { return };
        let files = self.all_path_search_str(&st.path, b"texfonts.map");
        let mut map = HashMap::new();
        for f in &files { self.map_file_parse(&mut map, f, &st.path, 0); }
        self.map = Some(map);
    }

    pub fn ensure_fontmap_silent(&mut self) {
        if self.map.is_none() {
            let prev = self.recorded.len();
            self.read_all_maps();
            self.recorded.truncate(prev);
        }
    }

    pub(crate) fn fontmap_lookup(&mut self, key: &[u8]) -> Option<Vec<Vec<u8>>> {
        if self.map.is_none() { self.read_all_maps(); }
        let map = self.map.as_ref()?;
        let suffix = find_suffix(key);
        let ret = map.get(&fold_key(key)).or_else(|| suffix.and_then(|_| map.get(&fold_key(remove_suffix(key)))))?;
        Some(match suffix { Some(s) => ret.iter().map(|e| extend_filename(e, s)).collect(), None => ret.clone() })
    }
}
