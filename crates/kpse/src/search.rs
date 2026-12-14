//! Path search, element expansion, and directory listing caches (`pathsearch.c`, `elt-dirs.c`, `tex-file.c`).
use crate::db::readable_file;
use crate::expand::cnf_p;
use crate::format::{self, DefaultPath, FormatDef};
use crate::names::*;
use crate::{FormatState, Kpse, sys};
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicU8, AtomicUsize, Ordering};

const ELT_UNCACHED: usize = usize::MAX;
const ELT_EMPTY: usize = usize::MAX - 1;
const NAME_LIMIT: usize = 255;
const FILTER_FROM: usize = 4;

pub(crate) struct Elt {
    pub(crate) text: Vec<u8>,
    pub(crate) disk: bool,
    dir_list_id: AtomicUsize,
    cache_gen: AtomicU64,
    db_rel: AtomicU8,
    db_gen: AtomicU64,
}

impl Clone for Elt {
    fn clone(&self) -> Self {
        Elt {
            text: self.text.clone(), disk: self.disk,
            dir_list_id: AtomicUsize::new(ELT_UNCACHED), cache_gen: AtomicU64::new(0),
            db_rel: AtomicU8::new(0), db_gen: AtomicU64::new(0),
        }
    }
}
impl std::fmt::Debug for Elt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.debug_struct("Elt").field("text", &self.text).field("disk", &self.disk).finish() }
}

#[derive(Clone, Debug)]
pub(crate) struct DirElt { pub(crate) dir: Vec<u8>, moved: bool, known: u32 }

pub(crate) fn split_elts(path: &[u8]) -> Vec<Elt> {
    path_elements(path).into_iter().map(|e| {
        let (e, disk) = match e.strip_prefix(b"!!") { Some(rest) => (rest, false), None => (e, true) };
        let mut text = e.to_vec();
        normalize_path(&mut text);
        Elt {
            text, disk,
            dir_list_id: AtomicUsize::new(ELT_UNCACHED), cache_gen: AtomicU64::new(0),
            db_rel: AtomicU8::new(0), db_gen: AtomicU64::new(0),
        }
    }).collect()
}

fn float(dirs: &mut [DirElt], mover: usize) {
    if dirs[mover].moved { return; }
    let unmoved = dirs.iter().position(|d| !d.moved).unwrap_or(mover);
    dirs[unmoved..=mover].rotate_right(1);
    dirs[unmoved].moved = true;
}

fn dir_list_add(out: &mut Vec<DirElt>, dir: &[u8], known: &mut Known) {
    let mut d = dir.to_vec();
    let last = at(dir, dir.len().wrapping_sub(1));
    if !(is_dir_sep_ch(last) || is_device_sep_g::<DOSISH>(last)) { d.push(b'/'); }
    let known = known.id(&d);
    out.push(DirElt { dir: d, moved: false, known });
}

fn expand_elt(out: &mut Vec<DirElt>, elt: &[u8], mut dir: usize, leaf: bool, scans: &mut u64, known: &mut Known) {
    while at(elt, dir) != 0 {
        if is_dir_sep_ch(at(elt, dir)) && is_dir_sep_ch(at(elt, dir + 1)) {
            if !sys::observing() && known.is_under_missing_prefix(&elt[..dir]) { return; }
            let mut post = dir + 1;
            while is_dir_sep_ch(at(elt, post)) { post += 1; }
            do_subdir(out, elt, dir + 1, &elt[post..], leaf, scans, known, None);
            return;
        }
        dir += 1;
    }
    if !sys::observing() && known.is_under_missing_prefix(elt) { return; }
    if sys::is_dir(elt) { dir_list_add(out, elt, known); }
    else if !sys::observing() { known.note_missing_dir(elt); }
}

#[allow(clippy::too_many_arguments)]
fn do_subdir(out: &mut Vec<DirElt>, elt: &[u8], elt_length: usize, post: &[u8], leaf: bool, scans: &mut u64, known: &mut Known, stamp: Option<sys::Stamp>) {
    let mut name = elt[..elt_length].to_vec();
    if !sys::observing() && known.is_under_missing_prefix(&name) { return; }
    let learning = known.learns();
    let id = if learning { known.id(&name) } else { 0 };
    let stamp = match stamp { Some(s) => s, None if learning => sys::file_stamp(&stat_path(&name)), None => [0; 5] };
    let have = learning && known.listed_by(id, stamp);
    let mut whole = true;
    let list = if have {
        known.take_list(id)
    } else {
        *scans += 1;
        let Ok(rd) = sys::read_dir(&name) else {
            if !sys::observing() { known.note_missing_dir(&name); }
            return;
        };
        let mut list = Listing::default();
        for e in rd {
            match e {
                Ok(e) => { let fname = e.file_name(); list.push(&sys::os_bytes_cow(&fname), sys::entry_kind(&e)); }
                Err(_) => whole = false,
            }
        }
        list
    };
    if post.is_empty() { dir_list_add(out, &name, known); }
    else { name.extend_from_slice(post); expand_elt(out, &name, elt_length, leaf, scans, known); name.truncate(elt_length); }
    for (file, kind) in list.entries() {
        if file.first() == Some(&b'.') || kind == sys::ENTRY_OTHER { continue; }
        name.extend_from_slice(file);
        if kind == sys::ENTRY_ASK && !sys::is_dir(&name) { name.truncate(elt_length); continue; }
        name.push(b'/');
        let potential_len = name.len();
        let (child, links) = if !leaf { (None, 0) }
            else if learning {
                let child = known.id(&name);
                let seen = known.seen_now(child).unwrap_or_else(|| { let s = sys::dir_stamp_nlink(&name[..potential_len - 1]); known.saw(child, s); s });
                (Some(seen.0), seen.1)
            } else { let (s, n) = sys::dir_stamp_nlink(&name[..potential_len - 1]); (Some(s), n) };
        if !post.is_empty() { name.extend_from_slice(post); expand_elt(out, &name, potential_len, leaf, scans, known); name.truncate(potential_len); }
        if !leaf || links != 2 { do_subdir(out, &name, potential_len, post, leaf, scans, known, child); }
        else if post.is_empty() { dir_list_add(out, &name, known); }
        name.truncate(elt_length);
    }
    if have { known.put_list(id, list); } else if learning && whole { known.learn(id, stamp, list); }
}

pub fn listed_racy_ns(changed: u64) -> u64 { if changed % 1_000_000_000 == 0 { 2_000_000_000 } else { 20_000_000 } }

pub(crate) struct ListedDir { stamp: sys::Stamp, instant: u64, racy: bool, text: Vec<u8>, ends: Vec<u32>, folds: Vec<u64>, odd: bool }

impl ListedDir {
    fn entries(&self) -> impl Iterator<Item = &[u8]> {
        let mut from = 0;
        self.ends.iter().map(move |&to| { let s = &self.text[from..to as usize]; from = to as usize; s })
    }
    fn lacks_plain(&self, name: &[u8]) -> bool {
        !self.odd && !name.contains(&b'/') && name != b"." && name != b".."
            && plain_component(name).is_some_and(|f| self.folds.binary_search(&f).is_err())
    }
}

#[derive(Default)]
pub(crate) struct Listing {
    pub(crate) text: Vec<u8>,
    pub(crate) ends: Vec<u32>,
    pub(crate) kinds: Vec<u8>,
    pub(crate) folds: Vec<u64>,
    pub(crate) odd: bool,
}

fn fold_hash(name: &[u8]) -> u64 {
    let mut low = [0u8; NAME_LIMIT];
    let low = &mut low[..name.len()];
    low.copy_from_slice(name);
    low.make_ascii_lowercase();
    crate::cachefile::hash64(low)
}

impl Listing {
    fn push(&mut self, name: &[u8], kind: u8) {
        self.text.extend_from_slice(name);
        self.ends.push(self.text.len() as u32);
        self.kinds.push(kind);
        if name.len() > NAME_LIMIT || !name.is_ascii() { self.odd = true; }
        else if !self.odd { self.folds.push(fold_hash(name)); }
    }
    fn finish(&mut self) { if self.odd { self.folds = Vec::new(); } self.folds.sort_unstable(); }
    fn entries(&self) -> impl Iterator<Item = (&[u8], u8)> {
        let mut from = 0;
        self.ends.iter().zip(&self.kinds).map(move |(&to, &kind)| { let n = &self.text[from..to as usize]; from = to as usize; (n, kind) })
    }
}

fn plain_component(name: &[u8]) -> Option<u64> {
    let first = &name[..name.iter().position(|&c| c == b'/').unwrap_or(name.len())];
    if first.is_empty() || first.len() > NAME_LIMIT || first.ends_with(b".") || !first.iter().all(|&c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'+' | b'.')) {
        return None;
    }
    Some(fold_hash(first))
}

fn stat_path(dir: &[u8]) -> Vec<u8> { xdirname(&[dir, b"x"].concat()) }

struct KnownDir {
    path: Vec<u8>,
    stamp: sys::Stamp,
    instant: u64,
    kept: bool,
    refused: bool,
    young_until: u64,
    version: u64,
    list: Listing,
    stored: Option<crate::dirstore::Stored>,
    from_store: bool,
    seen: (sys::Stamp, u64),
    seen_instant: u64,
    path_looks: u32,
    held: Option<Held>,
}

struct Held { dir: sys::HeldDir, parent: u32, parent_version: u64 }

#[derive(Default)]
pub(crate) struct Known {
    dirs: Vec<KnownDir>,
    by_path: HashMap<Vec<u8>, u32>,
    pub(crate) instant: u64,
    elt_gen: u64,
    versions: u64,
    clock: u64,
    clock_instant: u64,
    pub(crate) off: bool,
    store_path: Option<std::path::PathBuf>,
    store: Option<crate::dirstore::Store>,
    store_opened: bool,
    pub(crate) settled_ns: u64,
    pub(crate) held: usize,
    held_limit: Option<usize>,
    pub(crate) no_hold: bool,
    mounts: Option<sys::MountWatch>,
    mounts_instant: u64,
    missing_prefixes: Vec<(Vec<u8>, u64)>,
}

#[derive(Default)]
pub(crate) struct ListFilter { instant: u64, ready: bool, versions: u64, folds: Vec<u64> }

impl Known {
    pub(crate) fn new(shared: bool) -> Known {
        let off = sys::getenv(b"RSTEX_KPSE_NO_LISTS").is_some();
        let store_path = (shared && !off && cfg!(target_os = "linux")).then(|| sys::cache_dir().map(|d| d.join(crate::dirstore::FILE))).flatten();
        Known { instant: 1, elt_gen: 1, off, store_path, settled_ns: crate::dirstore::SETTLED_NS, no_hold: sys::getenv(b"RSTEX_KPSE_NO_HOLD").is_some(), ..Default::default() }
    }

    pub(crate) fn set_store(&mut self, file: Option<std::path::PathBuf>) { self.store_path = file; self.store = None; self.store_opened = false; }
    fn store(&mut self) -> Option<&crate::dirstore::Store> {
        if !self.store_opened { self.store_opened = true; self.store = self.store_path.as_deref().and_then(crate::dirstore::Store::open); }
        self.store.as_ref()
    }
    fn learns(&self) -> bool { cfg!(unix) && !self.off && !sys::observing() }

    fn id(&mut self, dir: &[u8]) -> u32 {
        if let Some(&id) = self.by_path.get(dir) { return id; }
        let (id, path) = (self.dirs.len() as u32, stat_path(dir));
        let stored = if path.first() == Some(&b'/') && self.learns() { self.store().and_then(|s| s.find(&path)) } else { None };
        self.dirs.push(KnownDir {
            path, stamp: [0; 5], instant: 0, kept: false, refused: false, young_until: 0, version: 0,
            list: Listing::default(), stored, from_store: false, seen: ([0; 5], 0), seen_instant: 0, path_looks: 0, held: None,
        });
        self.by_path.insert(dir.to_vec(), id);
        id
    }

    fn is_under_missing_prefix(&self, path: &[u8]) -> bool {
        let p = trim_dir(path);
        if p.is_empty() || !p.starts_with(b"/") || p == b"/" { return false; }
        let instant = self.instant;
        self.missing_prefixes.iter().any(|(pfx, inst)| {
            *inst == instant && (p == pfx.as_slice() || (p.starts_with(pfx) && p.get(pfx.len()) == Some(&b'/')))
        })
    }

    fn note_missing_dir(&mut self, path: &[u8]) {
        let p = trim_dir(path);
        if !p.starts_with(b"/") || p.len() <= 1 || self.is_under_missing_prefix(p) { return; }
        if !sys::path_missing(p) { return; }
        let mut top = p;
        let mut steps = 0;
        while steps < 8 {
            let Some(slash) = top.iter().rposition(|&c| c == b'/') else { break };
            if slash == 0 { break; }
            let parent = &top[..slash];
            if !sys::path_missing(parent) { break; }
            top = parent;
            steps += 1;
        }
        let instant = self.instant;
        self.missing_prefixes.retain(|(_, inst)| *inst == instant);
        self.missing_prefixes.push((top.to_vec(), instant));
    }

    fn dir_missing(&self, id: u32) -> bool {
        let d = &self.dirs[id as usize];
        (d.instant == self.instant && d.refused && d.stamp[0] == 0)
            || (!sys::observing() && self.is_under_missing_prefix(&d.path))
    }
    fn seen_now(&self, id: u32) -> Option<(sys::Stamp, u64)> { let d = &self.dirs[id as usize]; (d.seen_instant == self.instant).then_some(d.seen) }
    fn saw(&mut self, id: u32, seen: (sys::Stamp, u64)) { let d = &mut self.dirs[id as usize]; d.seen = seen; d.seen_instant = self.instant; }
    fn take_list(&mut self, id: u32) -> Listing { std::mem::take(&mut self.dirs[id as usize].list) }
    fn put_list(&mut self, id: u32, list: Listing) { self.dirs[id as usize].list = list; }
    fn now(&mut self) -> u64 { if self.clock_instant != self.instant { self.clock = sys::now_ns(); self.clock_instant = self.instant; } self.clock }
    fn answers(&self, id: u32) -> bool { !self.dirs[id as usize].list.odd }
    fn has(&self, id: u32, fold: u64) -> bool { self.dirs[id as usize].list.folds.binary_search(&fold).is_ok() }

    fn load_stored(&mut self, id: u32, stamp: sys::Stamp) -> bool {
        let Some(s) = self.dirs[id as usize].stored.filter(|s| !s.elsewhere && s.stamp == stamp && stamp[0] != 0) else { return false };
        let Some(list) = self.store.as_ref().and_then(|store| store.listing(&s)) else { self.dirs[id as usize].stored = None; return false; };
        self.versions += 1;
        let d = &mut self.dirs[id as usize];
        (d.list, d.stamp, d.instant, d.kept, d.refused, d.young_until, d.version, d.from_store) = (list, stamp, self.instant, true, false, 0, self.versions, true);
        true
    }

    pub(crate) fn save(&mut self) {
        let Some(to) = self.store_path.clone() else { return };
        let (now, settled_ns) = (sys::now_ns(), self.settled_ns);
        let news = |d: &KnownDir| d.kept && !d.from_store && d.path.first() == Some(&b'/') && d.stamp[2].max(d.stamp[3]).saturating_add(settled_ns) <= now;
        if !self.dirs.iter().any(news) { return; }
        let mut fresh = Vec::new();
        for d in self.dirs.iter_mut().filter(|d| news(d)) {
            let list = crate::dirstore::place_is_trusted(&d.path).then_some(&d.list);
            fresh.push((d.path.clone(), crate::dirstore::record(&d.path, &d.stamp, list)));
            d.from_store = true;
        }
        let gone: std::collections::HashSet<&[u8]> = self.dirs.iter().filter(|d| d.stored.is_some() && d.instant != 0 && !d.from_store).map(|d| &d.path[..]).collect();
        let replaced: std::collections::HashSet<&[u8]> = fresh.iter().map(|f| &f.0[..]).collect();
        if !self.store_opened { self.store_opened = true; self.store = crate::dirstore::Store::open(&to); }
        crate::dirstore::publish(&to, &fresh, self.store.as_ref(), &|p| gone.contains(p) || replaced.contains(p));
    }

    fn listed_by(&mut self, id: u32, stamp: sys::Stamp) -> bool {
        let d = &mut self.dirs[id as usize];
        if d.kept && d.stamp == stamp { d.instant = self.instant; return true; }
        self.load_stored(id, stamp)
    }

    fn learn(&mut self, id: u32, stamp: sys::Stamp, mut list: Listing) {
        let (now, changed) = (self.now(), stamp[2].max(stamp[3]));
        if stamp[0] == 0 || changed + listed_racy_ns(changed) > now { return; }
        list.finish();
        self.versions += 1;
        let d = &mut self.dirs[id as usize];
        (d.stamp, d.instant, d.kept, d.refused, d.young_until, d.version, d.list) = (stamp, self.instant, true, false, 0, self.versions, list);
        d.from_store = d.stored.is_some_and(|s| s.elsewhere && s.stamp == stamp);
    }

    fn usable(&mut self, id: u32, scans: &mut u64, looks: &mut u64) -> bool {
        let instant = self.instant;
        let d = &mut self.dirs[id as usize];
        if d.instant == instant { return d.kept; }
        if !d.kept && d.young_until != 0 {
            let young_until = d.young_until;
            let now = self.now();
            self.dirs[id as usize].instant = instant;
            if now < young_until { return false; }
        } else { d.instant = instant; }
        if !sys::observing() && self.is_under_missing_prefix(&self.dirs[id as usize].path) {
            let d = &mut self.dirs[id as usize];
            (d.kept, d.refused, d.stamp) = (false, true, [0; 5]);
            return false;
        }
        *looks += 1;
        let stamp = self.stamp_now(id);
        let d = &mut self.dirs[id as usize];
        if stamp == d.stamp && (d.kept || d.refused) { return d.kept; }
        if self.load_stored(id, stamp) { return true; }
        let now = if stamp[0] != 0 { self.now() } else { 0 };
        self.versions += 1;
        let d = &mut self.dirs[id as usize];
        (d.version, d.kept, d.refused, d.young_until, d.stamp, d.list, d.from_store) = (self.versions, false, false, 0, stamp, Listing::default(), false);
        if stamp[0] == 0 {
            d.refused = true;
            if !sys::observing() {
                let p = d.path.clone();
                self.note_missing_dir(&p);
            }
            return false;
        }
        let changed = stamp[2].max(stamp[3]);
        let until = changed + listed_racy_ns(changed);
        if until > now { d.young_until = until; return false; }
        *scans += 1;
        let mut whole = true;
        match sys::read_dir(&d.path) {
            Ok(rd) => for e in rd { match e { Ok(e) => { let f = e.file_name(); d.list.push(&sys::os_bytes_cow(&f), sys::entry_kind(&e)); } Err(_) => whole = false } },
            Err(_) => whole = false,
        }
        if !whole { d.list = Listing::default(); d.refused = true; return false; }
        d.list.finish();
        d.kept = true;
        d.from_store = d.stored.is_some_and(|s| s.elsewhere && s.stamp == stamp);
        true
    }

    fn stamp_now(&mut self, id: u32) -> sys::Stamp {
        let instant = self.instant;
        if self.dirs[id as usize].held.is_some() && self.mounts_instant != instant {
            self.mounts_instant = instant;
            if !self.mounts.as_ref().is_some_and(|w| !sys::mounts_changed(w)) {
                for d in self.dirs.iter_mut().filter(|d| d.held.is_some()) { d.held = None; d.path_looks = 1; }
                self.held = 0;
            }
        }
        if let Some(h) = &self.dirs[id as usize].held {
            let p = &self.dirs[h.parent as usize];
            if p.version != h.parent_version {
                let d = &mut self.dirs[id as usize];
                d.held = None;
                d.path_looks = 1;
                self.held -= 1;
            } else if p.instant == instant && p.kept { return sys::held_stamp(&h.dir); }
        }
        let d = &mut self.dirs[id as usize];
        d.path_looks = d.path_looks.saturating_add(1);
        if d.held.is_none() && d.kept && (d.path_looks == 2 || d.path_looks % 64 == 0) {
            if let Some(stamp) = self.hold(id) { return stamp; }
        }
        sys::file_stamp(&self.dirs[id as usize].path)
    }

    fn hold(&mut self, id: u32) -> Option<sys::Stamp> {
        if self.no_hold || self.held >= *self.held_limit.get_or_insert_with(sys::held_dirs_limit) { return None; }
        if self.mounts.is_none() {
            self.mounts = sys::watch_mounts();
            if self.mounts.is_none() { self.no_hold = true; return None; }
        }
        let d = &self.dirs[id as usize];
        let cut = d.path.iter().rposition(|&c| c == b'/')?;
        let name = &d.path[cut + 1..];
        let &parent = self.by_path.get(&d.path[..=cut])?;
        let p = &self.dirs[parent as usize];
        if name.is_empty() || p.instant != self.instant || !p.kept || p.path != d.path[..cut] || !p.list.entries().any(|(n, kind)| kind == sys::ENTRY_DIR && n == name) {
            return None;
        }
        let dir = sys::hold_dir(&d.path)?;
        let stamp = sys::held_stamp(&dir);
        if stamp[0] == 0 { return None; }
        if stamp == d.stamp {
            let parent_version = p.version;
            self.dirs[id as usize].held = Some(Held { dir, parent, parent_version });
            self.held += 1;
        }
        Some(stamp)
    }

    fn casefold_find(&self, id: u32, base: &[u8]) -> Option<Vec<u8>> {
        let d = &self.dirs[id as usize];
        for (entry, _) in d.list.entries() {
            if entry.eq_ignore_ascii_case(base) {
                let mut ret = [&d.path[..], b"/", entry].concat();
                if readable_file(&mut ret) { return Some(ret); }
            }
        }
        None
    }

    fn lacks(&mut self, dirs: &[DirElt], filter: &mut ListFilter, folds: &[u64], scans: &mut u64, looks: &mut u64) -> bool {
        if filter.instant != self.instant {
            filter.instant = self.instant;
            filter.ready = dirs.iter().all(|d| self.usable(d.known, scans, looks) && self.answers(d.known));
        }
        if !filter.ready { return false; }
        if dirs.len() < FILTER_FROM { return !dirs.iter().any(|d| folds.iter().any(|&f| self.has(d.known, f))); }
        let versions = dirs.iter().fold(0u64, |a, d| a.wrapping_add(self.dirs[d.known as usize].version));
        if filter.versions != versions || filter.folds.is_empty() {
            filter.versions = versions;
            filter.folds.clear();
            for d in dirs { filter.folds.extend_from_slice(&self.dirs[d.known as usize].list.folds); }
            filter.folds.sort_unstable();
            filter.folds.dedup();
        }
        !folds.iter().any(|f| filter.folds.binary_search(f).is_ok())
    }

    pub(crate) fn invalidate_dirs(&mut self, dirs: &[&[u8]]) {
        if dirs.is_empty() { return; }
        self.instant += 1;
        self.elt_gen += 1;
        self.missing_prefixes.clear();
        for d in &mut self.dirs {
            if dirs.iter().any(|dir| path_matches_dir(&d.path, dir)) {
                self.versions += 1;
                (d.version, d.instant, d.kept, d.refused, d.young_until, d.stamp, d.list, d.from_store, d.seen_instant) = (self.versions, 0, false, false, 0, [0; 5], Listing::default(), false, 0);
                if d.held.take().is_some() { self.held = self.held.saturating_sub(1); }
            }
        }
    }
}

fn trim_dir(mut p: &[u8]) -> &[u8] {
    while let Some(rest) = p.strip_prefix(b"./") { p = rest; }
    while p.len() > 1 && p.last() == Some(&b'/') { p = &p[..p.len() - 1]; }
    if p == b"." { b"" } else { p }
}

fn path_matches_dir(path: &[u8], dir: &[u8]) -> bool {
    let (d, p) = (trim_dir(dir), trim_dir(path));
    if d.is_empty() { return !p.starts_with(b"/") && !name_begins_with_device_g::<DOSISH>(p); }
    if d == b"/" { return p.starts_with(b"/"); }
    file_str_eq(p, d) || (p.len() > d.len() && is_dir_sep(p[d.len()]) && file_str_eq(&p[..d.len()], d))
}

fn casefold_readable_file_in(dir: &[u8], base: &[u8], listed: &mut HashMap<Vec<u8>, ListedDir>, scans: &mut u64, instant: u64) -> Option<Vec<u8>> {
    sys::note(dir);
    if !(instant != 0 && listed.get(dir).is_some_and(|l| l.instant == instant)) {
        let stamp = sys::file_stamp(dir);
        if stamp[0] == 0 { return None; }
        let valid = listed.get_mut(dir).is_some_and(|l| !l.racy && l.stamp == stamp && { l.instant = instant; true });
        if !valid {
            *scans += 1;
            let rd = sys::read_dir(dir).ok()?;
            let changed = stamp[2].max(stamp[3]);
            let racy = changed + listed_racy_ns(changed) > sys::now_ns();
            let entry = match listed.get_mut(dir) {
                Some(l) => { (l.stamp, l.instant, l.racy, l.odd) = (stamp, instant, racy, false); l.text.clear(); l.ends.clear(); l.folds.clear(); l }
                None => listed.entry(dir.to_vec()).or_insert_with(|| ListedDir { stamp, instant, racy, text: Vec::new(), ends: Vec::new(), folds: Vec::new(), odd: false }),
            };
            for e in rd.flatten() {
                let f = e.file_name();
                let bytes = sys::os_bytes_cow(&f);
                entry.text.extend_from_slice(&bytes);
                entry.ends.push(entry.text.len() as u32);
                if bytes.len() > NAME_LIMIT || !bytes.is_ascii() { entry.odd = true; }
                else if !entry.odd { entry.folds.push(fold_hash(&bytes)); }
            }
            if entry.odd { entry.folds.clear(); } else { entry.folds.sort_unstable(); }
        }
    }
    let dir_list = listed.get(dir)?;
    if dir_list.lacks_plain(base) { return None; }
    for entry in dir_list.entries() {
        if entry.eq_ignore_ascii_case(base) {
            let mut ret = [dir, b"/", entry].concat();
            if readable_file(&mut ret) { return Some(ret); }
        }
    }
    None
}

fn casefold_readable_file(name: &[u8], listed: &mut HashMap<Vec<u8>, ListedDir>, scans: &mut u64, instant: u64) -> Option<Vec<u8>> {
    casefold_readable_file_in(&xdirname(name), xbasename(name), listed, scans, instant)
}

fn populate_listed_instant(dir: &[u8], listed: &mut HashMap<Vec<u8>, ListedDir>, scans: &mut u64, instant: u64) {
    if listed.get(dir).is_some_and(|l| l.instant == instant) { return; }
    let (mut whole, mut odd) = (true, false);
    let entry = match listed.get_mut(dir) {
        Some(l) => { (l.instant, l.racy, l.odd) = (instant, true, false); l.text.clear(); l.ends.clear(); l.folds.clear(); l }
        None => listed.entry(dir.to_vec()).or_insert_with(|| ListedDir { stamp: [0; 5], instant, racy: true, text: Vec::new(), ends: Vec::new(), folds: Vec::new(), odd: false }),
    };
    if let Ok(rd) = sys::read_dir(dir) {
        *scans += 1;
        for e in rd {
            match e {
                Ok(e) => {
                    let f = e.file_name();
                    let bytes = sys::os_bytes_cow(&f);
                    entry.text.extend_from_slice(&bytes);
                    entry.ends.push(entry.text.len() as u32);
                    if bytes.len() > NAME_LIMIT || !bytes.is_ascii() { odd = true; }
                    else if !odd { entry.folds.push(fold_hash(&bytes)); }
                }
                Err(_) => { whole = false; }
            }
        }
        if !whole || odd { entry.odd = true; entry.folds.clear(); }
        else { entry.folds.sort_unstable(); }
    } else {
        entry.odd = true;
        entry.folds.clear();
    }
}

#[allow(clippy::too_many_arguments)]
fn dir_list_search_list(
    dirs: &mut [DirElt], names: &[Vec<u8>], all: bool, casefold: bool, listed: &mut HashMap<Vec<u8>, ListedDir>,
    scans: &mut u64, looks: &mut u64, instant: u64, amortize: bool, mut known: Option<&mut Known>,
) -> Vec<Vec<u8>> {
    let (mut ret, mut plain_inline, mut plain_overflow) = (Vec::new(), [None; 4], Vec::new());
    let plain: &[Option<u64>] = if known.is_some() {
        if names.len() <= plain_inline.len() {
            for (slot, n) in plain_inline.iter_mut().zip(names) { *slot = plain_component(n); }
            &plain_inline[..names.len()]
        } else { plain_overflow.extend(names.iter().map(|n| plain_component(n))); &plain_overflow[..] }
    } else { &[] };
    let mut scratch = Vec::with_capacity(128);
    for i in 0..dirs.len() {
        let id = dirs[i].known;
        let listed_here = known.as_mut().is_some_and(|k| k.usable(id, scans, looks));
        if !listed_here && known.as_ref().is_some_and(|k| k.dir_missing(id)) {
            continue;
        }
        if !listed_here && amortize && instant != 0 {
            if let Some(k) = known.as_ref() {
                populate_listed_instant(&k.dirs[id as usize].path, listed, scans, instant);
            }
        }
        let answers = listed_here && known.as_ref().is_some_and(|k| k.answers(id));
        for (n, name) in names.iter().enumerate() {
            if absolute_p(name, true) { continue; }
            if answers && plain[n].is_some_and(|f| !known.as_ref().is_some_and(|k| k.has(id, f))) { continue; }
            if !listed_here && instant != 0 {
                if let Some(k) = known.as_ref() {
                    if let Some(f) = plain[n] {
                        if let Some(l) = listed.get(&k.dirs[id as usize].path) {
                            if l.instant == instant && !l.odd && l.folds.binary_search(&f).is_err() {
                                continue;
                            }
                        }
                    }
                }
            }
            let found = if casefold {
                match &known {
                    Some(k) if listed_here && !name.contains(&b'/') => k.casefold_find(id, name),
                    Some(k) if !name.contains(&b'/') => { *looks += 1; casefold_readable_file_in(&k.dirs[id as usize].path, name, listed, scans, instant) }
                    _ => {
                        *looks += 1;
                        scratch.clear(); scratch.extend_from_slice(&dirs[i].dir); scratch.extend_from_slice(name);
                        casefold_readable_file(&scratch, listed, scans, instant)
                    }
                }
            } else {
                *looks += 1;
                scratch.clear(); scratch.extend_from_slice(&dirs[i].dir); scratch.extend_from_slice(name);
                readable_file(&mut scratch).then(|| std::mem::take(&mut scratch))
            };
            if let Some(f) = found { ret.push(f); float(dirs, i); if !all { return ret; } }
        }
    }
    ret
}

impl Kpse {
    pub(crate) fn casefold_on(&mut self) -> bool {
        if let Some(v) = self.casefold_memo { return v; }
        let r = cnf_p(self.var_value(b"texmf_casefold_search").as_deref());
        if self.cnf_read && !self.doing_cnf_init { self.casefold_memo = Some(r); }
        r
    }

    pub(crate) fn try_std_ext_first(&mut self) -> bool {
        if let Some(v) = self.try_std_ext_memo { return v; }
        let r = cnf_p(self.var_value(b"try_std_extension_first").as_deref());
        if self.cnf_read && !self.doing_cnf_init { self.try_std_ext_memo = Some(r); }
        r
    }

    pub fn invalidate_dirs(&mut self, dirs: &[&[u8]]) {
        if dirs.is_empty() { return; }
        self.known.invalidate_dirs(dirs);
        self.listed_dirs.retain(|k, _| !dirs.iter().any(|d| path_matches_dir(k, d)));
        self.elt_cache.retain(|k, _| !dirs.iter().any(|d| path_matches_dir(k, d)));
        for f in &mut self.list_filters { f.instant = 0; }
    }

    pub(crate) fn element_dirs(&mut self, elt: &[u8]) -> Option<usize> {
        if elt.is_empty() { return None; }
        if !DOSISH {
            let trimmed = if elt.starts_with(b"//") {
                let mut k = 2;
                while k < elt.len() && elt[k] == b'/' { k += 1; }
                &elt[k - 1..]
            } else { elt };
            if let Some(&id) = self.elt_cache.get(trimmed) { return Some(id); }
        }
        let mut e = elt.to_vec();
        let i = normalize_path(&mut e);
        let key = fold_key(&e);
        if let Some(&id) = self.elt_cache.get(&key) { return Some(id); }
        let leaf = !DOSISH && match self.nlink_for_leaf_memo {
            Some(v) => v,
            None => {
                let r = cnf_p(self.var_value(b"texmf_nlink_for_leaf").as_deref());
                if self.cnf_read && !self.doing_cnf_init { self.nlink_for_leaf_memo = Some(r); }
                r
            }
        };
        let mut list = Vec::new();
        expand_elt(&mut list, &e, i, leaf, &mut self.dir_scans, &mut self.known);
        let id = self.dir_lists.len();
        self.dir_lists.push(list);
        self.list_filters.push(ListFilter::default());
        self.elt_cache.insert(key, id);
        Some(id)
    }

    fn absolute_search(&mut self, name: &[u8]) -> Option<Vec<u8>> {
        let mut found = name.to_vec();
        if readable_file(&mut found) { return Some(found); }
        if !DOSISH && self.casefold_on() { return casefold_readable_file(&found, &mut self.listed_dirs, &mut self.dir_scans, self.known.instant); }
        None
    }

    fn elt_disk_search(&mut self, elt: &Elt, names: &[Vec<u8>], all: bool, found: &mut Option<Vec<Vec<u8>>>) {
        let cur_gen = self.known.elt_gen;
        let id = if elt.cache_gen.load(Ordering::Relaxed) == cur_gen {
            match elt.dir_list_id.load(Ordering::Relaxed) {
                ELT_EMPTY => return,
                ELT_UNCACHED => {
                    let Some(id) = self.element_dirs(&elt.text) else { elt.dir_list_id.store(ELT_EMPTY, Ordering::Relaxed); return; };
                    if self.dir_lists[id].is_empty() { elt.dir_list_id.store(ELT_EMPTY, Ordering::Relaxed); return; }
                    elt.dir_list_id.store(id, Ordering::Relaxed);
                    id
                }
                cached => cached,
            }
        } else {
            let Some(id) = self.element_dirs(&elt.text) else {
                elt.dir_list_id.store(ELT_EMPTY, Ordering::Relaxed);
                elt.cache_gen.store(cur_gen, Ordering::Relaxed);
                return;
            };
            let empty = self.dir_lists[id].is_empty();
            elt.dir_list_id.store(if empty { ELT_EMPTY } else { id }, Ordering::Relaxed);
            elt.cache_gen.store(cur_gen, Ordering::Relaxed);
            if empty { return; }
            id
        };
        let (by_lists, instant) = (self.known.learns(), self.known.instant);
        if by_lists {
            let (mut inline, mut n_inline, mut overflow, mut all_plain) = ([0u64; 4], 0, Vec::new(), true);
            for n in names {
                if absolute_p(n, true) { continue; }
                let Some(f) = plain_component(n) else { all_plain = false; break; };
                if overflow.is_empty() && n_inline < inline.len() { inline[n_inline] = f; n_inline += 1; }
                else { if overflow.is_empty() { overflow.extend_from_slice(&inline[..n_inline]); } overflow.push(f); }
            }
            if all_plain {
                let folds = if overflow.is_empty() { &inline[..n_inline] } else { &overflow[..] };
                if self.known.lacks(&self.dir_lists[id], &mut self.list_filters[id], folds, &mut self.dir_scans, &mut self.disk_looks) {
                    *found = Some(Vec::new());
                    return;
                }
            }
        }
        let amortize = self.moment_held > 1;
        let mut r = dir_list_search_list(&mut self.dir_lists[id], names, all, false, &mut self.listed_dirs, &mut self.dir_scans, &mut self.disk_looks, instant, amortize, by_lists.then_some(&mut self.known));
        if r.is_empty() && !DOSISH && self.casefold_on() {
            r = dir_list_search_list(&mut self.dir_lists[id], names, all, true, &mut self.listed_dirs, &mut self.dir_scans, &mut self.disk_looks, instant, amortize, by_lists.then_some(&mut self.known));
        }
        *found = Some(r);
    }

    pub(crate) fn new_instant(&mut self) { if self.moment_held == 0 { self.known.instant += 1; } }
    pub(crate) fn advance_moment(&mut self) { self.known.instant += 1; }
    pub fn begin_moment(&mut self) { self.new_instant(); self.moment_held += 1; }
    pub fn end_moment(&mut self) { self.moment_held = self.moment_held.saturating_sub(1); }

    pub(crate) fn db_elt_relevant(&self, elt: &Elt) -> bool {
        if elt.db_gen.load(Ordering::Relaxed) == self.db_gen {
            let v = elt.db_rel.load(Ordering::Relaxed);
            if v != 0 { return v == 2; }
        }
        let rel = self.db_relevant(&elt.text);
        elt.db_rel.store(if rel { 2 } else { 1 }, Ordering::Relaxed);
        elt.db_gen.store(self.db_gen, Ordering::Relaxed);
        rel
    }

    pub(crate) fn path_search_list_generic(&mut self, elts: &[Elt], names: &[Vec<u8>], must_exist: bool, all: bool) -> Vec<Vec<u8>> {
        self.new_instant();
        let (mut ret, mut all_absolute, mut finished) = (Vec::new(), true, false);
        for name in names {
            if absolute_p(name, true) {
                if let Some(f) = self.absolute_search(name) { ret.push(f); if !all { finished = true; break; } }
            } else { all_absolute = false; }
        }
        if !finished && !all_absolute {
            let db_cands = if self.followup_search { self.db_prepare_list(names) } else { None };
            for elt in elts {
                let mut found = match &db_cands {
                    Some(cands) => self.db_search_prepared(cands, names, elt, all),
                    None => None,
                };
                if elt.disk && (found.is_none() || (must_exist && found.as_ref().is_some_and(Vec::is_empty))) {
                    self.elt_disk_search(elt, names, all, &mut found);
                }
                if let Some(mut f) = found.filter(|f| !f.is_empty()) {
                    if all { ret.append(&mut f); } else { ret.push(f.swap_remove(0)); break; }
                }
            }
        }
        if ret.len() > 1 {
            let mut uniq: Vec<Vec<u8>> = Vec::with_capacity(ret.len());
            for r in ret { if !uniq.iter().any(|u| file_str_eq(u, &r)) { uniq.push(r); } }
            ret = uniq;
        }
        self.followup_search = true;
        ret
    }

    fn path_search_elts(&mut self, elts: &[Elt], name: &[u8], must_exist: bool, all: bool) -> Vec<Vec<u8>> {
        let (names, mut ret) = ([name.to_vec()], Vec::new());
        for elt in elts {
            let mut found = if self.followup_search { self.db_search(name, &elt.text, all) } else { None };
            if elt.disk && (found.is_none() || (must_exist && found.as_ref().is_some_and(Vec::is_empty))) {
                self.elt_disk_search(elt, &names, all, &mut found);
            }
            if let Some(mut f) = found.filter(|f| !f.is_empty()) {
                if all { ret.append(&mut f); } else { ret.push(f.swap_remove(0)); break; }
            }
        }
        ret
    }

    fn search(&mut self, path: &[u8], original_name: &[u8], must_exist: bool, all: bool) -> Vec<Vec<u8>> {
        self.new_instant();
        let name = self.expand(original_name);
        let ret = if absolute_p(&name, true) { self.absolute_search(&name).into_iter().collect() }
            else { let elts = split_elts(path); self.path_search_elts(&elts, &name, must_exist, all) };
        self.followup_search = true;
        ret
    }

    pub fn disk_dirs(&mut self, format: i32) -> Vec<Vec<u8>> {
        let Some(state) = self.init_format(format) else { return Vec::new() };
        let mut out = Vec::new();
        for elt in state.elts.iter().filter(|e| e.disk) {
            let start = elt.text.windows(2).position(|w| w == b"//").map_or(&elt.text[..], |k| &elt.text[..k + 1]);
            if !start.is_empty() && !out.iter().any(|d| d == start) { out.push(start.to_vec()); }
            let Some(id) = self.element_dirs(&elt.text) else { continue };
            for d in &self.dir_lists[id] { if !out.contains(&d.dir) { out.push(d.dir.clone()); } }
        }
        out
    }

    pub fn path_search(&mut self, path: &[u8], name: &[u8], must_exist: bool) -> Option<Vec<u8>> {
        self.ensure_cnf();
        self.search(path, cut_at_nul(name), must_exist, false).into_iter().next()
    }
    pub fn all_path_search(&mut self, path: &[u8], name: &[u8]) -> Vec<Vec<u8>> { self.ensure_cnf(); self.all_path_search_str(path, cut_at_nul(name)) }
    pub(crate) fn all_path_search_str(&mut self, path: &[u8], name: &[u8]) -> Vec<Vec<u8>> { self.search(path, name, true, true) }

    pub(crate) fn init_format(&mut self, format: i32) -> Option<Arc<FormatState>> {
        let def = format::format_def(format)?;
        if let Some(st) = &self.formats[format as usize] { return Some(st.clone()); }
        if format == format::KPSE_PK_FORMAT || format == format::KPSE_ANY_GLYPH_FORMAT { self.init_maketex(format); }
        if !self.cnf_read && !self.doing_cnf_init && self.override_paths[format as usize].is_none() && crate::index::is_indexed(format) {
            self.ensure_cnf();
            if let Some(st) = &self.formats[format as usize] { return Some(st.clone()); }
        }
        let indexed = if self.override_paths[format as usize].is_none() { self.index.as_ref().and_then(|ix| ix.format_path(&self.program_name, format)) } else { None };
        let mut path = match indexed { Some(p) => p.to_vec(), None => self.init_path(format, def) };
        if format == format::KPSE_DB_FORMAT { path = remove_dbonly(&path); }
        let st = Arc::new(FormatState { elts: split_elts(&path), path });
        self.formats[format as usize] = Some(st.clone());
        Some(st)
    }

    fn init_path(&mut self, format: i32, def: &FormatDef) -> Vec<u8> {
        let prog = self.program_name.clone();
        let program_env = [&prog.to_ascii_uppercase()[..], b"INPUTS"].concat();
        let default_path = match def.default {
            DefaultPath::Nonesuch => format::DEFAULT_NONESUCH.to_vec(),
            DefaultPath::Cnf => self.tree.cnf_default.clone().unwrap_or_else(|| format::DEFAULT_TEXMFCNF.to_vec()),
            DefaultPath::TrFonts => format::DEFAULT_TRFONTS.to_vec(),
            DefaultPath::CLua => format::DEFAULT_CLUAINPUTS.to_vec(),
            DefaultPath::Program => [b".", &[ENV_SEP][..], b"$TEXMF/", &prog[..], b"//"].concat(),
        };
        let envs: Vec<&[u8]> = if def.program_envs { vec![&program_env[..]] } else { def.envs.iter().map(|s| s.as_bytes()).collect() };
        let (mut var, mut cnf_path) = (None, None);
        for env_name in envs {
            if var.is_none() {
                var = self.getenv_qualified(env_name, b'.').filter(|v| !v.is_empty())
                    .or_else(|| self.getenv_qualified(env_name, b'_').filter(|v| !v.is_empty()))
                    .or_else(|| self.getenv(env_name).filter(|v| !v.is_empty()));
            }
            if cnf_path.is_none() && format != format::KPSE_CNF_FORMAT { cnf_path = self.cnf_get(env_name); }
            if var.is_some() && cnf_path.is_some() { break; }
        }
        let mut path = default_path;
        if let Some(c) = cnf_path { path = expand_default(Some(&c), &path); }
        if let Some(mut v) = var {
            if is_env_sep(b':') { for c in &mut v { if *c == b';' { *c = b':'; } } }
            path = expand_default(Some(&v), &path);
        }
        if let Some(over) = self.override_paths[format as usize].clone() { path = expand_default(Some(&over), &path); }
        self.brace_expand(&path)
    }

    fn target_asis_name(&mut self, target: &mut Vec<Vec<u8>>, def: &FormatDef, name: &[u8], use_fontmaps: bool, has_potential_suffix: bool) {
        if has_potential_suffix || !def.suffix_search_only {
            target.push(name.to_vec());
            if use_fontmaps { if let Some(m) = self.fontmap_lookup(name) { target.extend(m); } }
        }
    }

    fn target_suffixed_names(&mut self, target: &mut Vec<Vec<u8>>, def: &FormatDef, name: &[u8], use_fontmaps: bool, has_potential_suffix: bool) {
        if has_potential_suffix || def.suffix.is_empty() { return; }
        for ext in def.suffix {
            let with_suffix = [name, ext.as_bytes()].concat();
            if use_fontmaps {
                let mapped = self.fontmap_lookup(&with_suffix);
                target.push(with_suffix);
                if let Some(m) = mapped { target.extend(m); }
            } else { target.push(with_suffix); }
        }
    }

    pub fn find_file(&mut self, name: &[u8], format: i32, must_exist: bool) -> Option<Vec<u8>> {
        self.find_file_generic(name, format, must_exist, false).into_iter().next()
    }

    pub fn find_file_generic(&mut self, const_name: &[u8], format: i32, must_exist: bool, all: bool) -> Vec<Vec<u8>> {
        let Some(def) = format::format_def(format) else {
            self.warn(format!("kpse_init_format: Unknown format {format}").as_bytes());
            return Vec::new();
        };
        let raw = cut_at_nul(const_name);
        let can_cache = self.moment_held > 0 && self.env_log.borrow().is_none();
        if can_cache {
            let cur_key = (self.known.instant, self.lookup_gen);
            if self.lookup_cache_key != cur_key {
                self.lookup_cache.clear();
                self.lookup_cache_key = cur_key;
            } else if let Some(cached) = self.lookup_cache.get(&(format, raw.to_vec(), must_exist, all)) {
                return cached.clone();
            }
        }
        let use_fontmaps = matches!(format, format::KPSE_TFM_FORMAT | format::KPSE_GF_FORMAT | format::KPSE_PK_FORMAT | format::KPSE_OFM_FORMAT);
        let Some(st) = self.init_format(format) else { return Vec::new() };
        let name: Cow<'_, [u8]> = if !DOSISH && !raw.contains(&b'$') && raw.first() != Some(&b'~') && !(raw.starts_with(b"!!") && raw.get(2) == Some(&b'~')) {
            Cow::Borrowed(raw)
        } else { Cow::Owned(self.expand(raw)) };
        let has_any_suffix = name.iter().rposition(|&c| c == b'.').is_some_and(|d| !name[d..].contains(&b'/'));
        let ends_with = |ext: &&str| { let e = ext.as_bytes(); name.len() >= e.len() && file_str_eq(e, &name[name.len() - e.len()..]) };
        let has_potential_suffix = def.suffix.iter().any(ends_with) || def.alt_suffix.iter().any(ends_with);
        let mut target = Vec::with_capacity(2);
        if has_any_suffix && !self.try_std_ext_first() {
            self.target_asis_name(&mut target, def, &name, use_fontmaps, has_potential_suffix);
            self.target_suffixed_names(&mut target, def, &name, use_fontmaps, has_potential_suffix);
        } else {
            self.target_suffixed_names(&mut target, def, &name, use_fontmaps, has_potential_suffix);
            self.target_asis_name(&mut target, def, &name, use_fontmaps, has_potential_suffix);
        }
        self.begin_moment();
        let mut ret = self.path_search_list_generic(&st.elts, &target, false, all);
        if ret.is_empty() && must_exist {
            target.clear();
            if !has_potential_suffix && def.suffix_search_only { for ext in def.suffix { target.push([&name[..], ext.as_bytes()].concat()); } }
            if has_potential_suffix || !def.suffix_search_only { target.push(name.into_owned()); }
            ret = self.path_search_list_generic(&st.elts, &target, true, all);
        }
        for found in &mut ret { if let Some(long) = sys::long_path_of(found) { *found = long; } }
        self.end_moment();
        if can_cache && self.lookup_cache_key == (self.known.instant, self.lookup_gen) && self.lookup_cache.len() < 4096 {
            self.lookup_cache.insert((format, raw.to_vec(), must_exist, all), ret.clone());
        }
        ret
    }
}

fn cut_at_nul(s: &[u8]) -> &[u8] { &s[..s.iter().position(|&c| c == 0).unwrap_or(s.len())] }

fn remove_dbonly(path: &[u8]) -> Vec<u8> {
    let (mut ret, mut new_elt, mut p) = (Vec::with_capacity(path.len()), true, 0);
    while p < path.len() {
        if new_elt && path[p] == b'!' && at(path, p + 1) == b'!' { p += 2; }
        else { new_elt = path[p] == ENV_SEP; ret.push(path[p]); p += 1; }
    }
    ret
}
