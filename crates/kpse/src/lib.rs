//! Pure-Rust kpathsea subset: `texmf.cnf`, `ls-R` index, search paths, `kpse_find_file`, and `mktexpk`.
#![deny(unsafe_code)]

mod cachefile;
mod cnf;
mod db;
mod dirstore;
mod expand;
mod fontmap;
mod format;
mod glyph;
mod index;
pub mod names;
mod search;
mod sys;
mod tree;

pub use cachefile::{CachedFile, Corrupt, hash64, make_cached_file};
pub use format::*;
pub use glyph::{GlyphFile, bitmap_tolerance, find_glyph, magstep_fix, maketex_option, set_make_tex_discard_errors, set_program_enabled};
pub use search::listed_racy_ns;
pub use sys::{Stamp, cache_dir, create_private, file_stamp, fs_keeps_dir_stamps, may_write_file_of, now_ns, open_private, open_private_to_update, publish_path, write_stderr};
pub use tree::{Tree, TreeSource, discover, from_tree_dirs};

use names::*;
use search::{DirElt, Elt};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

pub(crate) struct FormatState { pub(crate) path: Vec<u8>, pub(crate) elts: Vec<Elt> }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum DbState { NotLoaded, Loading, Ready }

#[derive(Clone, Debug)]
pub struct Config {
    pub program_name: Vec<u8>,
    pub invocation_name: Vec<u8>,
    pub engine: Option<Vec<u8>>,
    pub process_env: bool,
    pub vars: Vec<(Vec<u8>, Vec<u8>)>,
    pub tree: Option<Tree>,
    pub db_casefold: bool,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            program_name: b"pdftex".to_vec(), invocation_name: b"rstex".to_vec(), engine: Some(b"pdftex".to_vec()),
            process_env: true, vars: Vec::new(), tree: None, db_casefold: cfg!(target_os = "macos"),
        }
    }
}

pub struct Kpse {
    pub(crate) program_name: Vec<u8>,
    invocation_name: Vec<u8>,
    pub(crate) process_env: bool,
    local: Vec<(Vec<u8>, Vec<u8>)>,
    pub(crate) tree: Tree,
    pub(crate) cnf: HashMap<Vec<u8>, Vec<u8>>,
    pub(crate) cnf_read: bool,
    pub(crate) doing_cnf_init: bool,
    pub(crate) followup_search: bool,
    pub(crate) expansions: Vec<(Vec<u8>, bool)>,
    pub(crate) formats: Vec<Option<Arc<FormatState>>>,
    pub(crate) override_paths: Vec<Option<Vec<u8>>>,
    pub(crate) index: Option<index::Index>,
    pub(crate) index_used: bool,
    pub(crate) index_path: Option<std::path::PathBuf>,
    pub(crate) index_racy_ns: u64,
    pub(crate) env_log: std::cell::RefCell<Option<Vec<(Vec<u8>, Option<Vec<u8>>)>>>,
    pub(crate) db_state: DbState,
    pub(crate) db_gen: u64,
    pub(crate) db_added: Vec<(Vec<u8>, Vec<u8>)>,
    pub(crate) alias: Option<HashMap<Vec<u8>, Vec<Vec<u8>>>>,
    pub(crate) elt_cache: HashMap<Vec<u8>, usize>,
    pub(crate) dir_lists: Vec<Vec<DirElt>>,
    pub(crate) map: Option<HashMap<Vec<u8>, Vec<Vec<u8>>>>,
    pub(crate) map_files: Vec<Vec<u8>>,
    pub(crate) casefold_memo: Option<bool>,
    pub(crate) try_std_ext_memo: Option<bool>,
    pub(crate) nlink_for_leaf_memo: Option<bool>,
    pub(crate) db_casefold: bool,
    pub(crate) recorded: Vec<Vec<u8>>,
    pub(crate) dir_scans: u64,
    pub(crate) disk_looks: u64,
    pub(crate) listed_dirs: HashMap<Vec<u8>, search::ListedDir>,
    pub(crate) known: search::Known,
    pub(crate) list_filters: Vec<search::ListFilter>,
    pub(crate) moment_held: u32,
    pub(crate) lookup_gen: u64,
    pub(crate) lookup_cache_key: (u64, u64),
    pub(crate) lookup_cache: HashMap<(i32, Vec<u8>, bool, bool), Vec<Vec<u8>>>,
    pub(crate) db_dir_cache_gen: u64,
    pub(crate) db_dir_cache: HashMap<Vec<u8>, Vec<u32>>,
    warnings: Vec<Vec<u8>>,
    said: usize,
    pub(crate) make: Vec<glyph::MakeInfo>,
    pub(crate) make_tex_discard_errors: bool,
    pub(crate) missfont: Option<std::fs::File>,
    pub(crate) fallback_resolutions: Option<Vec<u32>>,
}

impl Kpse {
    pub fn new(mut cfg: Config) -> Kpse {
        #[cfg(feature = "prof")]
        let tree_time = prof::begin(&prof::TREE);
        let tree = match cfg.tree.take() {
            Some(t) => t,
            None if cfg.process_env => tree::discover(&|name| cfg.vars.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone()).or_else(|| sys::getenv(name))),
            None => tree::discover(&|name| cfg.vars.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone())),
        };
        #[cfg(feature = "prof")]
        drop(tree_time);
        let mut local = Vec::with_capacity(8 + cfg.vars.len());
        for (k, v) in [
            (&b"SELFAUTOLOC"[..], &tree.selfauto[0]), (b"SELFAUTODIR", &tree.selfauto[1]),
            (b"SELFAUTOPARENT", &tree.selfauto[2]), (b"SELFAUTOGRANDPARENT", &tree.selfauto[3]),
            (b"progname", &cfg.program_name),
        ] {
            local.push((k.to_vec(), v.clone()));
        }
        if let Some(e) = &cfg.engine { local.push((b"engine".to_vec(), e.clone())); }
        local.extend(tree.vars.iter().cloned());
        local.append(&mut cfg.vars);
        Kpse {
            program_name: cfg.program_name, invocation_name: cfg.invocation_name, process_env: cfg.process_env,
            local, tree, cnf: HashMap::new(), cnf_read: false, doing_cnf_init: false,
            followup_search: false, expansions: Vec::new(), formats: vec![None; KPSE_LAST_FORMAT as usize],
            override_paths: vec![None; KPSE_LAST_FORMAT as usize], index: None, index_used: false, index_path: None,
            index_racy_ns: 2_000_000_000, env_log: std::cell::RefCell::new(None), db_state: DbState::NotLoaded, db_gen: 1,
            db_added: Vec::new(), alias: None, elt_cache: HashMap::new(), dir_lists: Vec::new(), map: None,
            map_files: Vec::new(), casefold_memo: None, try_std_ext_memo: None, nlink_for_leaf_memo: None, db_casefold: cfg.db_casefold,
            recorded: Vec::new(), dir_scans: 0, disk_looks: 0, listed_dirs: HashMap::new(),
            known: search::Known::new(cfg.process_env), list_filters: Vec::new(), moment_held: 0,
            lookup_gen: 1, lookup_cache_key: (0, 0), lookup_cache: HashMap::new(),
            db_dir_cache_gen: 0, db_dir_cache: HashMap::new(), warnings: Vec::new(),
            said: 0, make: vec![glyph::MakeInfo::default(); KPSE_LAST_FORMAT as usize], make_tex_discard_errors: false,
            missfont: None, fallback_resolutions: None,
        }
    }

    pub fn disk_looks(&self) -> u64 { self.disk_looks }
    pub fn keep_dirs(&mut self) { self.known.save(); }
    pub fn set_dir_store(&mut self, file: Option<std::path::PathBuf>) { self.known.set_store(file); }
    pub fn set_dir_store_age(&mut self, ns: u64) { self.known.settled_ns = ns; }
    pub fn set_dir_lists(&mut self, on: bool) { self.known.off = !on; }
    pub fn set_dir_holding(&mut self, on: bool) { self.known.no_hold = !on; }
    pub fn held_dirs(&self) -> usize { self.known.held }
    pub fn dir_scans(&self) -> u64 { self.dir_scans }
    pub fn index_was_used(&self) -> bool { self.index_used }
    pub fn set_index_racy_window(&mut self, ns: u64) { self.index_racy_ns = ns; }
    pub(crate) fn clear_warnings(&mut self) { self.warnings.clear(); self.said = 0; }
    pub(crate) fn warnings_len(&self) -> usize { self.warnings.len() }
    pub(crate) fn said(&self) -> usize { self.said }
    pub(crate) fn warnings_since(&self, n: usize) -> Vec<Vec<u8>> { self.warnings[n.min(self.warnings.len())..].to_vec() }
    pub(crate) fn unsay_warnings_since(&mut self, n: usize) { self.warnings.truncate(n); }
    pub fn take_warnings(&mut self) -> Vec<Vec<u8>> { std::mem::take(&mut self.warnings) }
    pub fn take_recorded(&mut self) -> Vec<Vec<u8>> { std::mem::take(&mut self.recorded) }
    pub(crate) fn ensure_cnf(&mut self) { let _ = self.cnf_get(b""); }
    pub fn child_env(&self) -> Vec<(Vec<u8>, Vec<u8>)> { self.local.clone() }
    pub fn set_invocation_name(&mut self, name: &[u8]) { self.invocation_name = name.to_vec(); }
    pub fn invocation_name(&self) -> &[u8] { &self.invocation_name }
    pub fn program_name(&self) -> &[u8] { &self.program_name }
    pub fn format_path(&mut self, format: i32) -> Option<Vec<u8>> { self.init_format(format).map(|s| s.path.clone()) }
    pub fn in_name_ok(&mut self, _name: &[u8]) -> bool { true }
    pub fn in_name_ok_extended(&mut self, _name: &[u8]) -> bool { true }
    pub fn out_name_ok_silent(&mut self, name: &[u8]) -> bool { self.out_name_ok_1(name, true, false) }
    pub fn out_name_ok(&mut self, name: &[u8]) -> bool { self.out_name_ok_1(name, false, false) }
    pub fn out_name_ok_silent_extended(&mut self, name: &[u8]) -> bool { self.out_name_ok_1(name, true, true) }

    pub(crate) fn getenv(&self, name: &[u8]) -> Option<Vec<u8>> {
        let v = self.getenv_now(name);
        if let Some(log) = self.env_log.borrow_mut().as_mut() {
            if !log.iter().any(|(k, _)| k == name) { log.push((name.to_vec(), v.clone())); }
        }
        v
    }

    pub(crate) fn local_sorted(&self) -> Vec<(&[u8], &[u8])> {
        let mut entries: Vec<(&[u8], &[u8])> = Vec::with_capacity(self.local.len());
        for (k, v) in self.local.iter().rev() {
            if !entries.iter().any(|(ek, _)| file_str_eq(ek, k)) {
                entries.push((k.as_slice(), v.as_slice()));
            }
        }
        entries.sort_unstable_by(|a, b| a.0.cmp(b.0));
        entries
    }

    pub(crate) fn getenv_now(&self, name: &[u8]) -> Option<Vec<u8>> {
        if let Some((_, v)) = self.local.iter().rev().find(|(k, _)| file_str_eq(k, name)) { return Some(v.clone()); }
        if !self.process_env { return None; }
        sys::getenv(name)
    }

    pub(crate) fn getenv_nonempty_into(&self, name: &[u8], out: &mut Vec<u8>) -> bool {
        if let Some((_, v)) = self.local.iter().rev().find(|(k, _)| file_str_eq(k, name)) {
            if v.is_empty() { return false; }
            out.extend_from_slice(v);
            return true;
        }
        if !self.process_env { return false; }
        sys::getenv(name).filter(|v| !v.is_empty()).is_some_and(|v| { out.extend_from_slice(&v); true })
    }

    pub fn write_var_values(&mut self, names: &[&[u8]], out: &mut Vec<u8>) {
        let mut scratch = Vec::new();
        for &name in names {
            scratch.clear();
            if self.var_value_into(name, &mut scratch) {
                out.push(1);
                out.extend_from_slice(&(scratch.len() as u64).to_le_bytes());
                out.extend_from_slice(&scratch);
            } else { out.push(0); }
        }
    }

    pub(crate) fn warn(&mut self, msg: &[u8]) { self.say(&[b"warning: ", msg, b".\n"].concat()); }
    pub(crate) fn say(&mut self, msg: &[u8]) { self.said += 1; if self.warnings.len() < 64 { self.warnings.push(msg.to_vec()); } }

    pub fn forget_recorded(&mut self, recorded: &[Vec<u8>]) -> bool {
        if !recorded.iter().all(|r| self.map_files.contains(r)) { return false; }
        self.map = None;
        self.map_files.clear();
        true
    }

    pub fn set_var(&mut self, var: &[u8], value: &[u8]) {
        match self.local.iter_mut().find(|(k, _)| k == var) {
            Some(e) if e.1 == value => return,
            Some(e) => e.1 = value.to_vec(),
            None => self.local.push((var.to_vec(), value.to_vec())),
        }
        self.casefold_memo = None;
        self.try_std_ext_memo = None;
        self.nlink_for_leaf_memo = None;
        self.lookup_gen += 1;
    }

    pub fn cnf_line_env_progname(&mut self, line: &[u8]) {
        if let Err(msg) = self.do_line(line, true) { self.warn(&[b"command line (kpathsea): ", msg.as_bytes(), b" in argument: ", line].concat()); }
        self.casefold_memo = None;
        self.try_std_ext_memo = None;
        self.nlink_for_leaf_memo = None;
        self.lookup_gen += 1;
    }

    pub fn set_program_name(&mut self, progname: &[u8]) {
        if self.program_name == progname { return; }
        self.program_name = progname.to_vec();
        self.set_var(b"progname", progname);
        self.casefold_memo = None;
        self.try_std_ext_memo = None;
        self.nlink_for_leaf_memo = None;
        self.lookup_gen += 1;
        for (i, f) in self.formats.iter_mut().enumerate() {
            if i as i32 != KPSE_CNF_FORMAT && i as i32 != KPSE_DB_FORMAT { *f = None; }
        }
    }

    pub fn init_prog(&mut self, prefix: &[u8], dpi: u32, mode: Option<&[u8]>) {
        self.init_prog_makepk(prefix);
        let (fonts, headers) = (self.getenv(&[prefix, b"FONTS"].concat()), self.getenv(&[prefix, b"HEADERS"].concat()));
        self.init_fallback_resolutions(&[prefix, b"SIZES"].concat());
        self.set_var(b"MAKETEX_BASE_DPI", dpi.to_string().as_bytes());
        self.set_var(b"MAKETEX_MODE", mode.unwrap_or(b"/"));
        for f in [KPSE_PK_FORMAT, KPSE_GF_FORMAT, KPSE_ANY_GLYPH_FORMAT, KPSE_TFM_FORMAT] { self.override_paths[f as usize] = fonts.clone(); }
        self.override_paths[KPSE_TEX_PS_HEADER_FORMAT as usize] = headers;
        self.lookup_gen += 1;
    }

    fn out_name_ok_1(&mut self, name: &[u8], silent: bool, extended: bool) -> bool {
        if DOSISH && self.executable_filep(name, silent) { return false; }
        let (ok, choice) = self.out_name_check(name, extended);
        if !ok && !silent {
            sys::write_stderr(&[
                &b"\n"[..], &self.invocation_name, b": Not writing to ", name, b" (openout_any = ", &choice, b"; ",
                if extended { &b""[..] } else { &b"no "[..] }, b"extended check).\n",
            ].concat());
        }
        ok
    }

    fn out_name_check(&mut self, fname: &[u8], extended: bool) -> (bool, Vec<u8>) {
        let open_choice = self.var_value(b"openout_any").unwrap_or_else(|| b"p".to_vec());
        let c = at(&open_choice, 0);
        if matches!(c, b'a' | b'y' | b'1') { return (true, open_choice); }
        let expanded = self.expand(fname);
        if !DOSISH {
            let mut q = 0;
            while let Some(i) = fname[q..].iter().position(|&ch| ch == b'.') {
                let d = q + i;
                if (d == 0 || is_dir_sep(fname[d - 1]))
                    && !is_dir_sep(at(fname, d + 1))
                    && !(at(fname, d + 1) == b'.' && is_dir_sep(at(fname, d + 2)))
                    && !(extended && absolute_p(&expanded, false))
                { return (false, open_choice); }
                q = d + 1;
            }
        }
        if matches!(c, b'r' | b'n' | b'0') { return (true, open_choice); }
        if absolute_p(&expanded, false) {
            let ok = abs_fname_ok(&expanded, self.getenv(b"TEXMF_OUTPUT_DIRECTORY").as_deref())
                || abs_fname_ok(&expanded, self.var_value(b"TEXMFOUTPUT").as_deref())
                || (extended && (abs_fname_ok(&expanded, self.var_value(b"TEXMFVAR").as_deref()) || abs_fname_ok(&expanded, self.var_value(b"TEXMFSYSVAR").as_deref())));
            if !ok { return (false, open_choice); }
        }
        if at(fname, 0) == b'.' && at(fname, 1) == b'.' && is_dir_sep(at(fname, 2)) { return (false, open_choice); }
        let mut i = 0;
        while let Some(j) = fname[i..].windows(2).position(|w| w == b"..") {
            let d = i + j;
            if is_dir_sep(at(fname, d + 2)) && d > 0 && is_dir_sep(fname[d - 1]) { return (false, open_choice); }
            i = d + 2;
        }
        (true, open_choice)
    }

    fn executable_filep(&mut self, fname: &[u8], silent: bool) -> bool {
        const EXE_SUFFIXES: &[u8] = b".com;.exe;.bat;.cmd;.vbs;.vbe;.js;.jse;.wsf;.wsh;.ws;.tcl;.py;.pyw";
        if at(self.var_value(b"openout_any").as_deref().unwrap_or(b""), 0) != b'p' { return false; }
        let tail = fname.rsplit(|&c| c == b'/' || c == b'\\').next().unwrap_or(fname);
        let mut base = tail.to_ascii_lowercase();
        while base.last().is_some_and(|&c| matches!(c, b'.' | b' ' | b'\t')) { base.pop(); }
        let Some(dot) = base.iter().rposition(|&c| c == b'.') else { return false };
        let ext = &base[dot..];
        let list = self.getenv(b"PATHEXT").map(|v| v.to_ascii_lowercase()).unwrap_or_else(|| EXE_SUFFIXES.to_vec());
        let forbidden = ext == b".dll" || list.split(|&c| c == b';').any(|s| s == ext);
        if forbidden && !silent { sys::write_stderr(&[&b"\n"[..], fname, b": Forbidden to open for writing\n"].concat()); }
        forbidden
    }

    pub fn setup_bound_var(&mut self, var_name: &[u8], dflt: i32) -> i32 {
        let Some(expansion) = self.var_value(var_name) else { return dflt };
        let conf_val = atoi(&expansion);
        if conf_val < 0 || (conf_val == 0 && dflt > 0) {
            self.say(&[&self.invocation_name[..], b": Bad value (", conf_val.to_string().as_bytes(), b") in environment or texmf.cnf for ", var_name, b", keeping ", dflt.to_string().as_bytes(), b".\n"].concat());
            dflt
        } else { conf_val }
    }
}

pub(crate) fn atoi(s: &[u8]) -> i32 {
    let mut p = 0;
    while is_space(at(s, p)) { p += 1; }
    let neg = at(s, p) == b'-';
    if neg || at(s, p) == b'+' { p += 1; }
    let mut n = 0i64;
    while at(s, p).is_ascii_digit() { n = (n * 10 + (s[p] - b'0') as i64).min(1 << 40); p += 1; }
    (if neg { -n } else { n }).clamp(i32::MIN as i64, i32::MAX as i64) as i32
}

fn abs_fname_ok(fname: &[u8], checkdir: Option<&[u8]>) -> bool {
    checkdir.filter(|d| !d.is_empty()).is_some_and(|d| fname.starts_with(d) && (is_dir_sep(at(fname, d.len())) || fname.len() == d.len()))
}

static GLOBAL: Mutex<Option<Kpse>> = Mutex::new(None);

#[cfg(feature = "prof")]
pub mod prof {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    use std::time::Instant;

    pub struct Slot { name: &'static str, ns: AtomicU64, count: AtomicU64 }
    impl Slot { const fn new(name: &'static str) -> Slot { Slot { name, ns: AtomicU64::new(0), count: AtomicU64::new(0) } } }

    pub(crate) static TREE: Slot = Slot::new("kpse: find the tree");
    pub(crate) static CNF: Slot = Slot::new("kpse: texmf.cnf read and parse");
    pub(crate) static DB: Slot = Slot::new("kpse: ls-R load, all");
    pub(crate) static DB_READ: Slot = Slot::new("kpse: ls-R read");
    pub(crate) static DB_BUILD: Slot = Slot::new("kpse: ls-R index");
    pub(crate) static INDEX: Slot = Slot::new("kpse: binary index open and check");

    pub(crate) struct Guard(&'static Slot, Instant);
    pub(crate) fn begin(s: &'static Slot) -> Guard { Guard(s, Instant::now()) }
    impl Drop for Guard { fn drop(&mut self) { self.0.ns.fetch_add(self.1.elapsed().as_nanos() as u64, Relaxed); self.0.count.fetch_add(1, Relaxed); } }
    pub fn take() -> Vec<(&'static str, u64, u64)> { [&TREE, &CNF, &DB, &DB_READ, &DB_BUILD, &INDEX].iter().map(|s| (s.name, s.ns.load(Relaxed), s.count.load(Relaxed))).collect() }
}

pub fn cache_open(name: &str, key: u64) -> Option<CachedFile> { CachedFile::open(&sys::cache_dir()?.join(name), key) }
pub fn cache_publish(name: &str, bytes: &[u8]) {
    if let Some(d) = sys::cache_dir() {
        sys::publish_path(&d.join(name), bytes);
        sys::cache_prune(&d, &name[..name.rfind('-').map_or(name.len(), |k| k + 1)]);
    }
}
pub fn cache_remove(name: &str) { if let Some(d) = sys::cache_dir() { let _ = std::fs::remove_file(d.join(name)); } }

pub fn with_global<R>(f: impl FnOnce(&mut Kpse) -> R) -> R {
    let mut guard = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(|| Kpse::new(Config::default())))
}
pub fn reset_global() { keep_dirs(); *GLOBAL.lock().unwrap_or_else(|e| e.into_inner()) = None; }
pub fn reset_for_pass(dirs: &[&[u8]]) -> bool {
    let mut guard = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
    let Some(k) = guard.as_mut() else { return false };
    if !k.re_record_from_index() { return false; }
    k.invalidate_dirs(dirs);
    true
}
pub fn keep_dirs() { if let Some(k) = GLOBAL.lock().unwrap_or_else(|e| e.into_inner()).as_mut() { k.keep_dirs(); } }
pub fn invalidate_dirs(dirs: &[&[u8]]) { if let Some(k) = GLOBAL.lock().unwrap_or_else(|e| e.into_inner()).as_mut() { k.invalidate_dirs(dirs); } }

pub struct OneMoment(());
pub fn one_moment() -> OneMoment { with_global(Kpse::begin_moment); OneMoment(()) }
impl Drop for OneMoment { fn drop(&mut self) { if let Some(k) = GLOBAL.lock().unwrap_or_else(|e| e.into_inner()).as_mut() { k.end_moment(); } } }
pub fn advance_moment() { if let Some(k) = GLOBAL.lock().unwrap_or_else(|e| e.into_inner()).as_mut() { k.advance_moment(); } }
pub fn db_roots() -> Vec<Vec<u8>> { with_global(|k| k.db_roots().to_vec()) }

pub fn find_file(name: &[u8], format: i32, must_exist: bool) -> Option<Vec<u8>> { with_global(|k| k.find_file(name, format, must_exist)) }
pub fn find_file_with_warnings(name: &[u8], format: i32, must_exist: bool) -> (Option<Vec<u8>>, Vec<Vec<u8>>) {
    with_global(|k| (k.find_file(name, format, must_exist), k.take_warnings()))
}
pub fn disk_dirs(format: i32) -> Vec<Vec<u8>> { with_global(|k| k.disk_dirs(format)) }
pub fn table_stamps() -> Vec<(Vec<u8>, Stamp)> { with_global(|k| k.table_stamps()) }
pub fn invocation_name() -> Vec<u8> { with_global(|k| k.invocation_name().to_vec()) }
pub fn in_name_ok(name: &[u8]) -> bool { with_global(|k| k.in_name_ok(name)) }
pub fn out_name_ok(name: &[u8]) -> bool { with_global(|k| k.out_name_ok(name)) }
pub fn var_value(var: &[u8]) -> Option<Vec<u8>> { with_global(|k| k.var_value(var)) }
pub fn write_var_values(names: &[&[u8]], out: &mut Vec<u8>) { with_global(|k| k.write_var_values(names, out)) }
pub fn setup_bound_var(var_name: &[u8], dflt: i32) -> i32 { with_global(|k| k.setup_bound_var(var_name, dflt)) }
pub fn set_program_name(progname: &[u8]) { with_global(|k| k.set_program_name(progname)) }
pub fn set_var(var: &[u8], value: &[u8]) { with_global(|k| k.set_var(var, value)) }
pub fn child_env() -> Vec<(Vec<u8>, Vec<u8>)> { with_global(|k| k.child_env()) }
pub fn cnf_line_env_progname(line: &[u8]) { with_global(|k| k.cnf_line_env_progname(line)) }
pub fn init_prog(prefix: &[u8], dpi: u32, mode: Option<&[u8]>) { with_global(|k| k.init_prog(prefix, dpi, mode)) }
pub fn format_path(format: i32) -> Option<Vec<u8>> { with_global(|k| k.format_path(format)) }
pub fn take_recorded() -> Vec<Vec<u8>> { with_global(|k| k.take_recorded()) }
pub fn forget_recorded(recorded: &[Vec<u8>]) -> bool { with_global(|k| k.forget_recorded(recorded)) }
pub fn take_warnings() -> Vec<Vec<u8>> { with_global(|k| k.take_warnings()) }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn executable_child_env_vars_memo_and_invalidate() {
        let make = |vars: &[(&[u8], &[u8])], cnf: Option<&[u8]>| {
            let mut tree = Tree::from_selfautoloc(b"/a/bin");
            tree.cnf_default = Some(b"/nonexistent".to_vec());
            if let Some(c) = cnf { tree.builtin_cnf = Some(c.to_vec()); }
            Kpse::new(Config { process_env: false, tree: Some(tree), vars: vars.iter().map(|(k, v)| (k.to_vec(), v.to_vec())).collect(), ..Config::default() })
        };
        let mut k = make(&[(b"openout_any", b"p"), (b"PATHEXT", b".COM;.EXE;.BAT")], None);
        assert!(k.executable_filep(b"a.exe  \t", true) && k.executable_filep(b"a.dll", true) && !k.executable_filep(b"a.tex", true) && !k.executable_filep(b"a.vbs", true));
        assert!(make(&[(b"openout_any", b"p")], None).executable_filep(b"a.vbs", true));
        assert!(!make(&[(b"openout_any", b"r"), (b"PATHEXT", b".EXE")], None).executable_filep(b"a.exe", true));

        k.set_var(b"TEXMF_OUTPUT_DIRECTORY", b"out");
        assert!(k.child_env().iter().any(|(n, v)| n == b"TEXMF_OUTPUT_DIRECTORY" && v == b"out"));

        let mut kv = make(&[(b"HOME", b"/home/u"), (b"override", b"val"), (b"empty_var", b"")], Some(b"buf_size = 200000\nfoo.pdftex = $buf_size/x\nhome_dir = ~/texmf\ntry_std_extension_first = t\ntry_std_extension_first.other = f\n"));
        let names: &[&[u8]] = &[b"buf_size", b"foo", b"home_dir", b"override", b"empty_var", b"missing_var"];
        let (mut batched, mut expected) = (Vec::new(), Vec::new());
        kv.write_var_values(names, &mut batched);
        for &n in names {
            match kv.var_value(n) {
                Some(v) => { expected.push(1); expected.extend_from_slice(&(v.len() as u64).to_le_bytes()); expected.extend_from_slice(&v); }
                None => expected.push(0),
            }
        }
        assert_eq!(batched, expected);
        assert!(kv.try_std_ext_first());
        kv.set_var(b"try_std_extension_first", b"f");
        assert!(!kv.try_std_ext_first());
        kv.set_var(b"try_std_extension_first", b"");
        kv.set_program_name(b"other");
        assert!(!kv.try_std_ext_first());

        let root = std::env::temp_dir().join(format!("rstex-kpse-inv-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let out = root.join("out");
        std::fs::create_dir_all(&out).unwrap();
        let _ = std::fs::File::open(&out).and_then(|f| f.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(60)));
        let out_b = sys::os_bytes(out.as_os_str());
        let mut ki = make(&[], Some(&[b"TEXINPUTS = ", &out_b[..], b"\n"].concat()));
        ki.set_dir_store(None);
        assert!(ki.find_file(b"newfile.tex", KPSE_TEX_FORMAT, true).is_none());
        std::fs::write(out.join("newfile.tex"), b"hi").unwrap();
        ki.invalidate_dirs(&[&out_b]);
        assert!(ki.find_file(b"newfile.tex", KPSE_TEX_FORMAT, true).is_some());
        let _ = std::fs::remove_dir_all(&root);
    }
}
