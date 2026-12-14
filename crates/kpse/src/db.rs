//! `ls-R` database loading and lookup (`db.c`).
use crate::cachefile::Corrupt;
use crate::index::hash_name;
use crate::names::*;
use crate::{Kpse, format, sys};
use std::collections::HashMap;
use std::io::Read;

#[derive(Clone, Copy)]
pub(crate) struct Entry { pub(crate) off: u32, pub(crate) len: u32, pub(crate) dir: u32, pub(crate) hash: u32 }

#[derive(Default)]
pub(crate) struct Db {
    pub(crate) text: Vec<u8>,
    pub(crate) dirs: Vec<Vec<u8>>,
    pub(crate) entries: Vec<Entry>,
    pub(crate) dir_list: Vec<Vec<u8>>,
    pub(crate) files: Vec<Vec<u8>>,
    pub(crate) usable: bool,
}

fn find_nl(data: &[u8]) -> usize {
    const ONES: u64 = 0x0101_0101_0101_0101;
    const HIGHS: u64 = 0x8080_8080_8080_8080;
    const NLS: u64 = ONES * (b'\n' as u64);
    let mut chunks = data.chunks_exact(8);
    let mut at = 0;
    for w in &mut chunks {
        let x = u64::from_le_bytes(w.try_into().unwrap()) ^ NLS;
        let z = x.wrapping_sub(ONES) & !x & HIGHS;
        if z != 0 { return at + (z.trailing_zeros() / 8) as usize; }
        at += 8;
    }
    at + chunks.remainder().iter().position(|&c| c == b'\n').unwrap_or(chunks.remainder().len())
}

fn ignore_dir_p(dirname: &[u8]) -> bool {
    (1..dirname.len()).any(|p| dirname[p] == b'.' && is_dir_sep_ch(dirname[p - 1]) && at(dirname, p + 1) != 0 && !is_dir_sep_ch(at(dirname, p + 1)))
}

impl Db {
    #[inline]
    fn push_entry(&mut self, off: usize, len: usize, dir: u32) {
        let hash = hash_name(&self.text[off..off + len]);
        self.entries.push(Entry { off: off as u32, len: len as u32, dir, hash });
    }

    fn build(&mut self, start: usize, top_dir: &[u8]) -> u32 {
        let region = &self.text[start..];
        if region.iter().any(|&c| c == 0 || c == b'\r') {
            let clean = read_lines(region);
            self.text.truncate(start);
            for l in clean { self.text.extend_from_slice(&l); self.text.push(b'\n'); }
        }
        if DOSISH { self.text[start..].make_ascii_lowercase(); }
        let end = self.text.len();
        self.entries.reserve((end - start) / 16);
        let (mut file_count, mut cur_dir, mut p) = (0, None, start);
        while p < end {
            let nl = p + find_nl(&self.text[p..end]);
            let len = nl - p;
            let (a, b) = (self.text[p], if len > 1 { self.text[p + 1] } else { 0 });
            if len > 0 && self.text[nl - 1] == b':' && absolute_p(&self.text[p..nl], true) {
                let line = &self.text[p..nl];
                if ignore_dir_p(line) {
                    cur_dir = None;
                } else {
                    let mut d = Vec::with_capacity(top_dir.len() + len);
                    if a == b'.' { d.extend_from_slice(top_dir); d.extend_from_slice(&line[2.min(len - 1)..len - 1]); }
                    else { d.extend_from_slice(&line[..len - 1]); }
                    d.push(b'/');
                    self.dirs.push(d);
                    cur_dir = Some(self.dirs.len() as u32 - 1);
                }
            } else if let Some(dir) = cur_dir {
                if len > 0 && !(a == b'.' && (len == 1 || (b == b'.' && len == 2))) {
                    self.push_entry(p, len, dir);
                    file_count += 1;
                }
            }
            p = nl + 1;
        }
        file_count
    }

    fn walk(&mut self, top: &[u8]) -> u32 {
        let mut top_dir = top.to_vec();
        if top_dir.last() != Some(&b'/') { top_dir.push(b'/'); }
        let (mut stack, mut file_count) = (vec![top_dir.clone()], 0);
        while let Some(dir) = stack.pop() {
            let Ok(rd) = sys::read_dir(&dir) else { continue };
            let mut names: Vec<_> = rd.flatten().map(|e| (sys::os_bytes(&e.file_name()), sys::entry_is_dir(&e))).collect();
            names.sort();
            let dir_key = if DOSISH { [&dir[..top_dir.len()], &dir[top_dir.len()..].to_ascii_lowercase()].concat() } else { dir.clone() };
            self.dirs.push(dir_key);
            let id = self.dirs.len() as u32 - 1;
            let mut subdirs = Vec::new();
            for (name, is_dir) in names {
                if is_dir {
                    if name.first() != Some(&b'.') { subdirs.push([&dir[..], &name[..], b"/"].concat()); }
                } else {
                    let off = self.text.len();
                    let key = if DOSISH { name.to_ascii_lowercase() } else { name };
                    self.text.extend_from_slice(&key);
                    self.text.push(b'\n');
                    self.push_entry(off, key.len(), id);
                    file_count += 1;
                }
            }
            stack.extend(subdirs.into_iter().rev());
        }
        if file_count > 0 { self.dir_list.push(top_dir); self.usable = true; }
        file_count
    }
}

pub(crate) fn elt_in_db(db_dir: &[u8], path_elt: &[u8]) -> bool {
    !db_dir.is_empty() && path_elt.len() >= db_dir.len() && db_dir.iter().zip(path_elt).all(|(&a, &b)| file_char_eq(a, b))
}

pub(crate) fn match_elt(filename: &[u8], path_elt: &[u8]) -> bool { match_from(filename, 0, path_elt, 0) }

fn match_from(filename: &[u8], f0: usize, path_elt: &[u8], p0: usize) -> bool {
    let (mut f, mut p, mut matched) = (f0, p0, false);
    while at(filename, f) != 0 && at(path_elt, p) != 0 {
        if file_char_eq(at(filename, f), at(path_elt, p)) {
        } else if is_dir_sep_ch(at(path_elt, p)) && f0 < f && p > 0 && is_dir_sep_ch(path_elt[p - 1]) {
            while is_dir_sep_ch(at(path_elt, p)) { p += 1; }
            if at(path_elt, p) == 0 { matched = true; break; }
            while !matched && at(filename, f) != 0 {
                if is_dir_sep_ch(filename[f - 1]) && file_char_eq(at(filename, f), at(path_elt, p)) {
                    matched = match_from(filename, f, path_elt, p);
                }
                f += 1;
            }
            break;
        } else { break; }
        f += 1;
        p += 1;
    }
    if !matched && at(path_elt, p) == 0 {
        if is_dir_sep_ch(at(filename, f)) { f += 1; }
        if f0 == f || is_dir_sep_ch(filename[f - 1]) {
            while at(filename, f) != 0 && !is_dir_sep_ch(at(filename, f)) { f += 1; }
            matched = at(filename, f) == 0;
        }
    }
    matched
}

pub(crate) fn alias_parse(table: &mut HashMap<Vec<u8>, Vec<Vec<u8>>>, text: &[u8]) {
    for line in read_lines(text) {
        if line.is_empty() || matches!(line[0], b'%' | b'#') { continue; }
        let mut r = 0;
        while is_space(at(&line, r)) { r += 1; }
        let mut a = r;
        while at(&line, a) != 0 && !is_space(at(&line, a)) { a += 1; }
        let mut s = (a + 1).min(line.len());
        while is_space(at(&line, s)) { s += 1; }
        let (real, alias) = (&line[r..a], &line[s..]);
        if !real.is_empty() && !alias.is_empty() { table.entry(fold_key(alias)).or_default().push(real.to_vec()); }
    }
}

pub(crate) struct DbNameCand {
    sub: Vec<u8>,
    base: Vec<u8>,
    ctry: Vec<u8>,
    dir_ids: Vec<u32>,
    added_dirs: Vec<usize>,
}

impl Kpse {
    pub(crate) fn find_unique_db_files(&mut self) -> Vec<Vec<u8>> {
        let Some(st) = self.init_format(format::KPSE_DB_FORMAT) else { return Vec::new() };
        let names = [b"ls-r".to_vec(), b"ls-R".to_vec()];
        let db_files = self.path_search_list_generic(&st.elts, &names, true, true);
        db_files.iter().enumerate()
            .filter(|(i, p1)| !db_files.get(i + 1).is_some_and(|p2| p1.eq_ignore_ascii_case(p2) && sys::same_file(p1, p2)))
            .map(|(_, p)| p.clone()).collect()
    }

    pub(crate) fn init_db_from_files(&mut self, unique: &[Vec<u8>]) -> Db {
        #[cfg(feature = "prof")]
        let _p = crate::prof::begin(&crate::prof::DB);
        let mut db = Db::default();
        for file in unique {
            sys::note(file);
            let Ok(mut f) = std::fs::File::open(&*sys::path_of(file)) else { continue };
            let start = db.text.len();
            #[cfg(feature = "prof")]
            let read_time = crate::prof::begin(&crate::prof::DB_READ);
            if f.read_to_end(&mut db.text).is_err() { db.text.truncate(start); continue; }
            #[cfg(feature = "prof")]
            drop(read_time);
            let top_dir = file[..file.len() - 4].to_vec();
            #[cfg(feature = "prof")]
            let build_time = crate::prof::begin(&crate::prof::DB_BUILD);
            let count = db.build(start, &top_dir);
            #[cfg(feature = "prof")]
            drop(build_time);
            if count == 0 {
                self.warn(&[b"kpathsea: ", &file[..], b": No usable entries in ls-R"].concat());
                self.warn(b"kpathsea: See the manual for how to generate ls-R");
            } else {
                db.dir_list.push(top_dir);
                db.files.push(file.to_vec());
                db.usable = true;
            }
        }
        for root in self.tree.walk_roots.clone() { db.walk(&root); }
        db
    }

    pub(crate) fn init_aliases(&mut self) -> Vec<Vec<u8>> {
        let path = self.init_format(format::KPSE_DB_FORMAT).map(|st| st.path.clone()).unwrap_or_default();
        let (mut table, mut any) = (HashMap::new(), false);
        for file in self.all_path_search_str(&path, b"aliases") {
            if let Ok(text) = sys::read_file(&file) { alias_parse(&mut table, &text); any = true; }
        }
        let mut keys: Vec<_> = table.keys().collect();
        keys.sort();
        let mut pairs = Vec::new();
        for k in keys { for v in &table[k] { pairs.push(k.clone()); pairs.push(v.clone()); } }
        self.alias = any.then_some(table);
        pairs
    }

    pub fn in_database_tree(&self, path: &[u8]) -> bool { self.index.as_ref().is_some_and(|ix| ix.in_database_tree(path)) }
    pub fn db_roots(&self) -> &[Vec<u8>] { self.index.as_ref().map_or(&[], |ix| ix.db_roots()) }
    pub fn database_files(&mut self) -> Vec<Vec<u8>> { self.ensure_db(); self.index.as_ref().map_or_else(Vec::new, |ix| ix.database_files()) }
    pub(crate) fn ensure_db(&mut self) { if self.db_state == crate::DbState::NotLoaded { self.ensure_cnf(); } }
    pub(crate) fn db_usable(&self) -> bool { self.index.as_ref().is_some_and(|ix| ix.usable) }
    pub(crate) fn db_relevant(&self, path_elt: &[u8]) -> bool { self.index.as_ref().is_some_and(|ix| ix.relevant(path_elt)) }

    pub(crate) fn db_insert(&mut self, fname: &[u8]) {
        let base = xbasename(fname);
        self.db_added.push((fold_key(&fname[..fname.len() - base.len()]), fold_key(base)));
        self.lookup_gen += 1;
    }

    fn alias_list(&self, name: &[u8]) -> &[Vec<u8>] {
        let Some(t) = &self.alias else { return &[] };
        if !DOSISH { t.get(name).map_or(&[], Vec::as_slice) } else { t.get(&fold_key(name)).map_or(&[], Vec::as_slice) }
    }

    fn db_hits(&self, name: &[u8], path: &[u8], all: bool, ret: &mut Vec<Vec<u8>>, fresh_per_alias: bool) -> Result<bool, Corrupt> {
        let Some(ix) = &self.index else { return Ok(false) };
        let (extra, mut done, mut dirs) = (self.alias_list(name), false, Vec::new());
        for ctry in std::iter::once(name).chain(extra.iter().map(Vec::as_slice)) {
            if done { break; }
            if fresh_per_alias { ret.clear(); }
            dirs.clear();
            if !DOSISH { ix.dirs_of(ctry, &mut dirs)?; } else { ix.dirs_of(&fold_key(ctry), &mut dirs)?; }
            let mut try_dir = |dir: &[u8]| -> bool {
                let mut db_file = [dir, ctry].concat();
                if match_elt(&db_file, path) {
                    let found = if readable_file(&mut db_file) { Some(db_file) } else {
                        extra.iter().find_map(|a| { let mut atry = [dir, a.as_slice()].concat(); readable_file(&mut atry).then_some(atry) })
                    };
                    if let Some(f) = found { ret.push(f); if !all { return true; } }
                }
                false
            };
            for &d in &dirs { if try_dir(ix.dir(d)?) { done = true; break; } }
            if !done && !self.db_added.is_empty() {
                for (d, n) in &self.db_added { if file_str_eq(n, ctry) && try_dir(d) { done = true; break; } }
            }
        }
        Ok(done)
    }

    pub(crate) fn db_search(&mut self, name: &[u8], orig_path_elt: &[u8], all: bool) -> Option<Vec<Vec<u8>>> {
        self.ensure_db();
        if self.db_state != crate::DbState::Ready || !self.db_usable() { return None; }
        let (path, name): (Vec<u8>, &[u8]) = match name.iter().rposition(|&c| c == b'/') {
            Some(i) if i != 0 => ([orig_path_elt, b"/", &name[..i]].concat(), &name[i + 1..]),
            _ => (orig_path_elt.to_vec(), name),
        };
        if !self.db_relevant(&path) { return None; }
        let mut ret = Vec::new();
        if self.db_hits(name, &path, all, &mut ret, true).is_err() {
            self.index_rebuild(); ret.clear(); let _ = self.db_hits(name, &path, all, &mut ret, true);
        }
        Some(ret)
    }

    #[allow(dead_code)]
    pub(crate) fn db_search_list(&mut self, names: &[Vec<u8>], path_elt: &[u8], all: bool) -> Option<Vec<Vec<u8>>> {
        self.ensure_db();
        if self.db_state != crate::DbState::Ready || !self.db_usable() || !self.db_relevant(path_elt) { return None; }
        let mut ret = Vec::new();
        if self.db_list_hits(names, path_elt, all, &mut ret).is_err() {
            self.index_rebuild(); ret.clear(); let _ = self.db_list_hits(names, path_elt, all, &mut ret);
        }
        if ret.is_empty() && self.db_casefold && self.casefold_on() && self.db_list_folded(names, path_elt, all, &mut ret).is_err() {
            self.index_rebuild(); ret.clear(); let _ = self.db_list_folded(names, path_elt, all, &mut ret);
        }
        Some(ret)
    }

    pub(crate) fn db_prepare_list(&mut self, names: &[Vec<u8>]) -> Option<Vec<DbNameCand>> {
        self.ensure_db();
        if self.db_state != crate::DbState::Ready || !self.db_usable() { return None; }
        if self.db_dir_cache_gen != self.db_gen {
            self.db_dir_cache.clear();
            self.db_dir_cache_gen = self.db_gen;
        }
        let mut out = Vec::new();
        if self.db_collect_cands(names, &mut out).is_err() {
            self.index_rebuild();
            self.db_dir_cache.clear();
            self.db_dir_cache_gen = self.db_gen;
            out.clear();
            let _ = self.db_collect_cands(names, &mut out);
        }
        Some(out)
    }

    fn db_collect_cands(&mut self, names: &[Vec<u8>], out: &mut Vec<DbNameCand>) -> Result<(), Corrupt> {
        let Some(ix) = &self.index else { return Ok(()) };
        for full in names {
            if absolute_p(full, true) { continue; }
            let (sub, base): (&[u8], &[u8]) = match full.iter().rposition(|&c| c == b'/') {
                Some(i) if i != 0 => (&full[..i], &full[i + 1..]),
                _ => (b"", &full[..]),
            };
            let extra = match &self.alias {
                Some(t) => if !DOSISH { t.get(base).map_or(&[][..], Vec::as_slice) } else { t.get(&fold_key(base)).map_or(&[][..], Vec::as_slice) },
                None => &[],
            };
            for ctry in std::iter::once(base).chain(extra.iter().map(Vec::as_slice)) {
                let dir_ids = if let Some(cached) = self.db_dir_cache.get(ctry) {
                    cached.clone()
                } else {
                    let mut ids = Vec::new();
                    if !DOSISH { ix.dirs_of(ctry, &mut ids)?; } else { ix.dirs_of(&fold_key(ctry), &mut ids)?; }
                    if self.db_dir_cache.len() < 4096 {
                        self.db_dir_cache.insert(ctry.to_vec(), ids.clone());
                    }
                    ids
                };
                let mut added_dirs = Vec::new();
                if !self.db_added.is_empty() {
                    for (idx, (_, n)) in self.db_added.iter().enumerate() {
                        if file_str_eq(n, ctry) { added_dirs.push(idx); }
                    }
                }
                if !dir_ids.is_empty() || !added_dirs.is_empty() {
                    out.push(DbNameCand {
                        sub: sub.to_vec(),
                        base: base.to_vec(),
                        ctry: ctry.to_vec(),
                        dir_ids,
                        added_dirs,
                    });
                }
            }
        }
        Ok(())
    }

    pub(crate) fn db_search_prepared(&mut self, cands: &[DbNameCand], names: &[Vec<u8>], elt: &crate::search::Elt, all: bool) -> Option<Vec<Vec<u8>>> {
        if !self.db_elt_relevant(elt) { return None; }
        let mut ret = Vec::new();
        if !cands.is_empty() {
            match self.db_search_prepared_inner(cands, elt, all, &mut ret) {
                Ok(true) => return Some(ret),
                Ok(false) => {}
                Err(Corrupt) => {
                    self.index_rebuild();
                    self.db_dir_cache.clear();
                    self.db_dir_cache_gen = self.db_gen;
                    ret.clear();
                    if let Some(rebuilt) = self.db_prepare_list(names) {
                        if self.db_search_prepared_inner(&rebuilt, elt, all, &mut ret).unwrap_or(false) {
                            return Some(ret);
                        }
                    }
                }
            }
        }
        if ret.is_empty() && self.db_casefold && self.casefold_on() && self.db_list_folded(names, &elt.text, all, &mut ret).is_err() {
            self.index_rebuild(); ret.clear(); let _ = self.db_list_folded(names, &elt.text, all, &mut ret);
        }
        Some(ret)
    }

    fn db_search_prepared_inner(&self, cands: &[DbNameCand], elt: &crate::search::Elt, all: bool, ret: &mut Vec<Vec<u8>>) -> Result<bool, Corrupt> {
        let Some(ix) = &self.index else { return Ok(false) };
        let mut scratch_path = Vec::new();
        let mut scratch_file = Vec::new();
        for cand in cands {
            let path: &[u8] = if cand.sub.is_empty() {
                &elt.text
            } else {
                scratch_path.clear();
                scratch_path.extend_from_slice(&elt.text);
                scratch_path.push(b'/');
                scratch_path.extend_from_slice(&cand.sub);
                &scratch_path
            };
            let extra = self.alias_list(&cand.base);
            let mut try_dir = |dir: &[u8]| -> bool {
                scratch_file.clear();
                scratch_file.extend_from_slice(dir);
                scratch_file.extend_from_slice(&cand.ctry);
                if match_elt(&scratch_file, path) {
                    let found = if readable_file(&mut scratch_file) {
                        Some(std::mem::take(&mut scratch_file))
                    } else {
                        extra.iter().find_map(|a| {
                            let mut atry = Vec::with_capacity(dir.len() + a.len());
                            atry.extend_from_slice(dir);
                            atry.extend_from_slice(a);
                            readable_file(&mut atry).then_some(atry)
                        })
                    };
                    if let Some(f) = found {
                        ret.push(f);
                        if !all { return true; }
                    }
                }
                false
            };
            for &d in &cand.dir_ids {
                let dir = ix.dir(d)?;
                if try_dir(dir) { return Ok(true); }
            }
            for &idx in &cand.added_dirs {
                let dir = &self.db_added[idx].0;
                if try_dir(dir) { return Ok(true); }
            }
        }
        Ok(false)
    }

    fn db_list_folded(&self, names: &[Vec<u8>], path_elt: &[u8], all: bool, ret: &mut Vec<Vec<u8>>) -> Result<(), Corrupt> {
        let Some(ix) = &self.index else { return Ok(()) };
        let mut hits = Vec::new();
        for full in names {
            if absolute_p(full, true) { continue; }
            let (path, name) = match full.iter().rposition(|&c| c == b'/') {
                Some(i) if i != 0 => ([path_elt, b"/", &full[..i]].concat(), &full[i + 1..]),
                _ => (path_elt.to_vec(), &full[..]),
            };
            hits.clear();
            ix.folded_entries(&name.to_ascii_lowercase(), &mut hits)?;
            let read = hits.iter().map(|(d, actual)| Ok((ix.dir(*d)?, &actual[..])));
            let added = self.db_added.iter().filter(|(_, n)| n.eq_ignore_ascii_case(name)).map(|(d, n)| Ok((&d[..], &n[..])));
            for hit in read.chain(added) {
                let (dir, actual) = hit?;
                let mut db_file = [dir, actual].concat();
                if match_elt(&db_file, &path) && readable_file(&mut db_file) {
                    ret.push(db_file);
                    if !all { return Ok(()); }
                }
            }
        }
        Ok(())
    }

    fn db_list_hits(&self, names: &[Vec<u8>], path_elt: &[u8], all: bool, ret: &mut Vec<Vec<u8>>) -> Result<(), Corrupt> {
        for full in names {
            if absolute_p(full, true) { continue; }
            let done = match full.iter().rposition(|&c| c == b'/') {
                Some(i) if i != 0 => self.db_hits(&full[i + 1..], &[path_elt, b"/", &full[..i]].concat(), all, ret, false)?,
                _ => self.db_hits(full, path_elt, all, ret, false)?,
            };
            if done { break; }
        }
        Ok(())
    }
}

pub(crate) fn readable_file(name: &mut Vec<u8>) -> bool {
    normalize_path(name);
    match sys::readable(name) {
        sys::Readable::Yes => true,
        sys::Readable::No => false,
        sys::Readable::TooLong => { truncate_long_components(name); sys::readable(name) == sys::Readable::Yes }
    }
}

const NAME_MAX: usize = 255;

fn truncate_long_components(name: &mut Vec<u8>) {
    let (mut c_len, mut s, mut t) = (0usize, 0usize, 0usize);
    while s < name.len() {
        if c_len <= NAME_MAX { t = s; }
        let c = name[s];
        if is_dir_sep(c) || is_device_sep_g::<DOSISH>(c) {
            if c_len > NAME_MAX { name.drain(t..s); s = t; }
            c_len = 0;
        } else { c_len += 1; }
        s += 1;
    }
    if c_len > NAME_MAX { name.truncate(t); }
}
