//! Page records: incremental state snapshots at page boundaries (`HASH.pg` alongside `HASH.ck`)
//! so a run can resume mid-document after edits further on.
#![allow(clippy::too_many_arguments)]

use super::*;
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};

mod iso;
mod rejoin;

const PAGE: usize = 4096;
const F_INDEX: u32 = 0;
const F_IMAGE: u32 = 1;
const F_PDF: u32 = 2;
const F_TERM: u32 = 3;
const F_RECORDER: u32 = 4;
const F_SYNCTEX: u32 = 5;
const F_STREAM: u32 = 100;
const CHAIN_MAGIC: u64 = 0x3347_5052_5845_5453; // "STEXRPG3"
const REST_BLOCK: usize = 16 * 1024;
const REST_CACHE_MIN: usize = 64 * 1024;
const LOCK_FILE: &[u8] = b"/lock";
const LENGTH_FILE: &[u8] = b"/length";
const REJOINED_FILE: &[u8] = b"/rejoined";
const KEPT_PDF: &[u8] = b"/kept.pdf";
const MIN_SPACING: i32 = 4;
const MOST_RECORDS: i32 = 64;
const AT_SWITCH: u64 = 0;
const AT_FETCH: u64 = 1;
const AT_END: u64 = 2;
const CHAIN_BOUND: u64 = CACHE_BOUND / 4;
const GROWTH_TO_PRUNE: u64 = 16 << 20;

fn is_immutable_trie(name: &str) -> bool {
    matches!(name, "trie_trl" | "trie_tro" | "trie_trc" | "hyf_distance" | "hyf_num" | "hyf_next")
}

/// Deterministic EOF-anchored 16 KiB block suffix hash of `slice`, invariant under earlier edits.
pub(super) fn rest_hash(slice: &[u8]) -> u64 {
    let (k, rem) = (slice.len() / REST_BLOCK, slice.len() % REST_BLOCK);
    let mut h = 0u64;
    for i in 1..=k {
        let end = slice.len() - (i - 1) * REST_BLOCK;
        h = xxh64(&slice[end - REST_BLOCK..end], h);
    }
    xxh64(&slice[..rem], h)
}

#[derive(Default)]
pub struct PageHost {
    pub(crate) active: bool,
    spacing: i32,
    hash: bool,
    bound: u64,
    last_page: i32,
    pages_known: i32,
    pub(crate) resumed: bool,
    pub(crate) resumed_at: i32,
    at_fetch: bool,
    pub(crate) at_end: bool,
    document_body: i32,
    start: Option<Box<WriterStart>>,
    writer: Option<Box<PageWriter>>,
    verify: Option<Verify>,
    lock: Option<std::fs::File>,
    length_for: Option<Vec<u8>>,
    rejoin: Option<Box<rejoin::Rejoin>>,
    restart: Option<Box<dyn FnOnce(u64, (i64, u64, u64), bool)>>,
    no_rejoin: bool,
    hopped: bool,
    dense: bool,
    dir: Option<Vec<u8>>,
    moved: rejoin::Moved,
}

impl PageHost {
    pub(super) fn verifying(&self) -> bool { self.verify.is_some() }
}

#[derive(Default)]
struct Verify { records: Vec<(i32, Vec<u64>)>, checked: u32, differ: u32 }

struct Job {
    buf: platform::HugeBuf,
    parts: Vec<(u32, usize, usize)>,
    record: Vec<u8>,
    image: Vec<(usize, usize, u64)>,
    page_sums: Option<Vec<u8>>,
}

struct WriterStart {
    dir: Vec<u8>,
    cache: Vec<u8>,
    tag: u64,
    obs_base: u64,
    head_open: Vec<(u64, u64)>,
    ck: std::fs::File,
    spans: Vec<(usize, usize, u64)>,
    high: Vec<(usize, usize)>,
    pdf_sent: u64,
    hashed_to: Vec<(i32, u64, u64)>,
    log_sent: usize,
    go_on: Option<GoOn>,
    tail: Vec<Rec>,
}

struct GoOn {
    records: u32,
    index_end: u64,
    live: Vec<(u64, u64)>,
    term_len: u64,
    pdf_stream_len: u64,
    recorder_len: u64,
    synctex_len: u64,
    stream_lens: Vec<(u32, u64)>,
    next_stream: u32,
    open_streams: Vec<(Vec<u8>, u32, u64)>,
    overlay: Vec<OverPage>,
    rebased: Vec<(u64, u64)>,
    tail: Vec<Rec>,
    pdf_len: u64,
    held: Option<Vec<u8>>,
}

#[derive(Clone, Copy)]
struct OverPage { img: usize, at: u64, n: usize, sum: u64 }

struct Base {
    ck: platform::FileView,
    spans: Vec<(usize, usize, u64)>,
    span_at: usize,
    chain_file: std::fs::File,
    chain: platform::HugeBuf,
    chain_len: u64,
    overlay: Vec<OverPage>,
    overlay_at: usize,
    next: Vec<OverPage>,
}

impl Base {
    fn see_chain(&mut self, len: u64) -> bool {
        if len <= self.chain_len { return true; }
        if len > self.chain.as_slice().len() as u64 || !self.load(self.chain_len, len, true) { return false; }
        self.chain_len = len;
        true
    }

    fn refresh(&mut self, from: u64, to: u64) -> bool {
        let to = to.min(self.chain_len);
        from >= to || self.load(from, to, false)
    }

    fn load(&mut self, from: u64, to: u64, all_at_once: bool) -> bool {
        let size = platform::page_size() as u64;
        let (a, b) = (from & !(size - 1), to);
        let n = (b - a) as usize;
        let whole = (n as u64).next_multiple_of(size) as usize;
        let room = self.chain.as_slice().len() - a as usize;
        if platform::env_var(b"RSTEX_PAGE_NO_MAP").is_none() && whole <= room {
            let p = self.chain.as_mut_slice()[a as usize..a as usize + whole].as_mut_ptr();
            if platform::map_file_private(&self.chain_file, a, p, whole) {
                if all_at_once { platform::populate_read(p, whole); }
                return true;
            }
        }
        let dst = &mut self.chain.as_mut_slice()[a as usize..b as usize];
        platform::commit_range(dst.as_mut_ptr(), n) && platform::read_exact_at(&self.chain_file, a, dst)
    }

    fn rewind(&mut self) { self.span_at = 0; self.overlay_at = 0; self.next.clear(); }

    fn version<'a>(&'a mut self, at: usize, len: usize, buf: &'a mut [u8; PAGE]) -> (&'a [u8], bool) {
        while self.overlay.get(self.overlay_at).is_some_and(|o| o.img < at) {
            self.next.push(self.overlay[self.overlay_at]);
            self.overlay_at += 1;
        }
        if let Some(o) = self.overlay.get(self.overlay_at) {
            if o.img == at { let x = o.at as usize; return (&self.chain.as_slice()[x..x + len], true); }
        }
        while self.spans.get(self.span_at).is_some_and(|s| s.1 <= at) { self.span_at += 1; }
        match self.spans.get(self.span_at) {
            Some(&(a, b, f)) if a <= at && at + len <= b => { let x = f as usize + (at - a); (&self.ck.as_slice()[x..x + len], false) }
            Some(&(a, _, _)) if a >= at + len => (&ZERO[..len], false),
            None => (&ZERO[..len], false),
            _ => {
                buf[..len].fill(0);
                for &(a, b, f) in &self.spans[self.span_at..] {
                    if a >= at + len { break; }
                    let (x, y) = (a.max(at), b.min(at + len));
                    let from = f as usize + (x - a);
                    buf[x - at..y - at].copy_from_slice(&self.ck.as_slice()[from..from + (y - x)]);
                }
                (&buf[..len], false)
            }
        }
    }

    fn settle(&mut self, in_chain: bool, new: Option<OverPage>) {
        if in_chain {
            let o = self.overlay[self.overlay_at];
            self.overlay_at += 1;
            self.next.push(new.unwrap_or(o));
        } else if let Some(o) = new {
            self.next.push(o);
        }
    }

    fn end_of_walk(&mut self) {
        self.next.extend_from_slice(&self.overlay[self.overlay_at..]);
        core::mem::swap(&mut self.overlay, &mut self.next);
    }
}

static ZERO: [u8; PAGE] = [0; PAGE];

struct Outgoing { buf: platform::HugeBuf, len: usize, full: bool }

impl Outgoing {
    fn push(&mut self, s: &[u8]) {
        let e = self.len + s.len();
        match self.buf.as_mut_slice().get_mut(self.len..e) {
            Some(d) => { d.copy_from_slice(s); self.len = e; }
            None => self.full = true,
        }
    }
}

struct PageWriter {
    cache: Vec<u8>,
    base: Base,
    buf: Option<platform::HugeBuf>,
    high: Vec<(usize, usize)>,
    log_sent: usize,
    streams: Vec<(Vec<u8>, u32, u64)>,
    next_stream: u32,
    pdf_sent: u64,
    image_len: u64,
    free: std::collections::BTreeMap<u64, u64>,
    filling: (u64, u64),
    rewritten: Vec<(u64, u64)>,
    term_len: u64,
    recorder_len: u64,
    synctex_len: u64,
    records: u32,
    hashed_to: Vec<(i32, u64, u64)>,
    rest_cache: HashMap<(i32, u64, usize), Vec<u64>>,
    rebased: Vec<(u64, u64)>,
    size: u64,
    size_before: u64,
    tx: Option<Sender<Job>>,
    back: Receiver<(platform::HugeBuf, bool)>,
    worker: Option<std::thread::JoinHandle<()>>,
    pages_changed: u64,
    pages_compared: u64,
    extents: u64,
    per_section: Vec<u64>,
    compared_per_section: Vec<u64>,
    last_record: Vec<u8>,
    new_pages: Vec<usize>,
    tracking: bool,
    new_bytes: HashMap<Vec<u8>, Vec<u8>>,
}

impl PageWriter {
    fn rest_hash_for(&mut self, slot: i32, obs: u64, f: &InFile) -> u64 {
        let (data, pos) = (&f.data, f.pos);
        if data.len() < REST_CACHE_MIN || f.more.is_some() { return rest_hash(&data[pos..]); }
        let blocks = self.rest_cache.entry((slot, obs, data.len())).or_insert_with(|| {
            let total = data.len() / REST_BLOCK;
            let (mut v, mut h) = (Vec::with_capacity(total + 1), 0u64);
            v.push(0);
            for i in 1..=total {
                let end = data.len() - (i - 1) * REST_BLOCK;
                h = xxh64(&data[end - REST_BLOCK..end], h);
                v.push(h);
            }
            v
        });
        let slice = &data[pos..];
        xxh64(&slice[..slice.len() % REST_BLOCK], blocks[slice.len() / REST_BLOCK])
    }

    fn finish(&mut self, trace: bool) {
        self.tx = None;
        if let Some(w) = self.worker.take() { let _ = w.join(); }
        if trace {
            let mut s = format!(
                "rstex: checkpoint: pages: {} records, {} pages of the image compared, {} changed, {} extents, image {} bytes, chain {} bytes\n",
                self.records, self.pages_compared, self.pages_changed, self.extents, self.image_len, self.size
            );
            for (k, n) in self.per_section.iter().enumerate() {
                if *n > 0 || self.compared_per_section[k] > 0 {
                    s.push_str(&format!("rstex: checkpoint: pages: section {} changed {} compared {}\n", POD_SECTIONS[k].name, n, self.compared_per_section[k]));
                }
            }
            platform::write_stderr(s.as_bytes());
        }
        if self.size >= self.size_before + GROWTH_TO_PRUNE || self.size_before == 0 { cache_prune(&self.cache, CACHE_BOUND); }
    }

    fn slot(&mut self) -> u64 {
        let page = PAGE as u64;
        if self.filling.1 == 0 {
            if let Some((a, n)) = self.free.iter().max_by_key(|&(&a, &n)| (n, core::cmp::Reverse(a))).map(|(&a, &n)| (a, n)) {
                self.free.remove(&a);
                self.filling = (a, n);
            }
        }
        if self.filling.1 == 0 {
            let a = self.image_len;
            self.image_len += page;
            self.size += page;
            return a;
        }
        let a = self.filling.0;
        self.filling = (a + page, self.filling.1 - page);
        match self.rewritten.last_mut() {
            Some(l) if l.1 == a => l.1 += page,
            _ => self.rewritten.push((a, a + page)),
        }
        a
    }

    fn give_back(&mut self, runs: impl Iterator<Item = (u64, u64)>) {
        let mut all: Vec<(u64, u64)> = self.free.iter().map(|(&a, &n)| (a, n)).chain(runs.map(|(a, n)| (a, n.next_multiple_of(PAGE as u64)))).collect();
        if self.filling.1 > 0 { all.push(self.filling); self.filling = (0, 0); }
        self.free = free_runs(&mut all);
    }

    fn stream_add(&mut self, path: &[u8], n: u64, closing: bool) -> (u32, u64) {
        let k = match self.streams.iter().position(|s| s.0 == path) {
            Some(k) => k,
            None => { self.streams.push((path.to_vec(), self.next_stream, 0)); self.next_stream += 1; self.streams.len() - 1 }
        };
        self.streams[k].2 += n;
        let r = (self.streams[k].1, self.streams[k].2);
        if closing { self.streams.remove(k); }
        r
    }
}

impl HostState {
    pub(crate) fn pages_finish(&mut self) {
        let trace = self.trace;
        if let Some(mut w) = self.page.writer.take() { w.finish(trace); }
        if let Some(v) = self.page.verify.take() {
            if trace { platform::write_stderr(format!("rstex: checkpoint: verify: {} pages checked, {} differ\n", v.checked, v.differ).as_bytes()); }
        }
    }

    pub(crate) fn page_lock_off(&mut self) { self.page.lock = None; }
}

pub(super) fn page_dir(key: &Key) -> Vec<u8> {
    let mut d = key.path.clone();
    d.truncate(d.len() - 3);
    d.extend_from_slice(b".pg");
    d
}

fn file_in(dir: &[u8], id: u32) -> std::path::PathBuf { platform::path_from_bytes(&[dir, format!("/f{id}").as_bytes()].concat()) }

fn chain_lock(dir: &[u8], make: bool) -> Option<std::fs::File> {
    let path = platform::path_from_bytes(&[dir, LOCK_FILE].concat());
    let f = if make {
        let mut b = std::fs::DirBuilder::new();
        platform::dir_builder_private(&mut b);
        b.recursive(true).create(platform::path_from_bytes(dir)).ok()?;
        rstex_kpse::open_private_to_update(&path)?
    } else { rstex_kpse::open_private(&path)? };
    f.try_lock().ok()?;
    std::fs::metadata(&path).ok()?;
    Some(f)
}

fn chain_wipe(dir: &[u8]) { chain_wipe_but(dir, None); }

fn chain_wipe_but(dir: &[u8], keep: Option<u32>) {
    let Ok(rd) = std::fs::read_dir(platform::path_from_bytes(dir)) else { return };
    let kept = keep.map(|id| format!("f{id}"));
    for e in rd.flatten() {
        let name = e.file_name();
        let name = name.as_encoded_bytes();
        if name != &LOCK_FILE[1..] && name != &LENGTH_FILE[1..] && name != &KEPT_PDF[1..]
            && kept.as_ref().is_none_or(|k| name != k.as_bytes()) && (keep.is_none() || name != &REJOINED_FILE[1..])
        {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

fn chain_note_length(dir: &[u8], pages: i32) {
    let Some(_lock) = chain_lock(dir, true) else { return };
    if let Some(mut f) = rstex_kpse::open_private_to_update(&platform::path_from_bytes(&[dir, LENGTH_FILE].concat())) {
        let _ = f.write_all(&(pages as u64).to_le_bytes());
    }
}

fn chain_length(dir: &[u8]) -> i32 {
    let mut b = [0u8; 8];
    let path = platform::path_from_bytes(&[dir, LENGTH_FILE].concat());
    if rstex_kpse::open_private(&path).is_some_and(|f| platform::read_exact_at(&f, 0, &mut b)) { u64::from_le_bytes(b) as i32 } else { 0 }
}

fn chain_touch(dir: &[u8]) {
    let p = file_in(dir, F_INDEX);
    let Ok(m) = std::fs::metadata(&p) else { return };
    let now = std::time::SystemTime::now();
    if m.modified().ok().and_then(|t| now.duration_since(t).ok()).is_some_and(|d| d.as_secs() > 86400) {
        if let Ok(f) = std::fs::OpenOptions::new().write(true).open(&p) { let _ = f.set_modified(now); }
    }
}

pub(super) fn chain_size(dir: &std::path::Path) -> (u64, Option<std::time::SystemTime>) {
    let total = std::fs::read_dir(dir).map_or(0, |rd| rd.flatten().map(|e| e.metadata().map_or(0, |m| m.len())).sum());
    (total, std::fs::metadata(dir.join("f0")).or_else(|_| std::fs::metadata(dir)).ok().and_then(|m| m.modified().ok()))
}

pub(super) fn chain_remove(dir: &std::path::Path) -> bool {
    let bytes = platform::path_to_bytes(dir);
    if !dir.exists() { return true; }
    let Some(lock) = chain_lock(&bytes, true) else { return false };
    chain_wipe(&bytes);
    drop(lock);
    std::fs::remove_dir_all(dir).is_ok()
}

fn frame(record: &[u8], table: &[u8], page_sums: &[u8]) -> Vec<u8> {
    let mut framed = Vec::with_capacity(record.len() + table.len() + page_sums.len() + 32);
    put_bytes(&mut framed, record);
    put_bytes(&mut framed, table);
    put_bytes(&mut framed, page_sums);
    let s = xxh64(&framed, 0);
    put_u64(&mut framed, s);
    framed
}

fn free_runs(all: &mut Vec<(u64, u64)>) -> std::collections::BTreeMap<u64, u64> {
    all.sort_unstable();
    let mut out: Vec<(u64, u64)> = Vec::with_capacity(all.len());
    for &(a, n) in all.iter() {
        match out.last_mut() {
            Some(l) if l.0 + l.1 >= a => l.1 = l.1.max(a + n - l.0),
            _ => out.push((a, n)),
        }
    }
    out.into_iter().collect()
}

fn free_slots(live: &[(u64, u64)], len: u64) -> Option<std::collections::BTreeMap<u64, u64>> {
    let page = PAGE as u64;
    if live.iter().any(|l| l.0 % page != 0) { return None; }
    let mut held: Vec<(u64, u64)> = live.iter().map(|&(a, n)| (a, n.next_multiple_of(page))).collect();
    let held = free_runs(&mut held);
    let (mut free, mut at) = (std::collections::BTreeMap::new(), 0);
    for (&a, &n) in &held {
        if a > at { free.insert(at, a - at); }
        at = at.max(a + n);
    }
    if len > at { free.insert(at, (len - at).next_multiple_of(page)); }
    Some(free)
}

fn writer_thread(dir: Vec<u8>, rx: Receiver<Job>, back: Sender<(platform::HugeBuf, bool)>) {
    let mut files: HashMap<u32, (std::fs::File, u64)> = HashMap::new();
    let mut dead = false;
    while let Ok(job) = rx.recv() {
        let (mut table, mut page_sums) = (Vec::with_capacity(1 << 10), Vec::new());
        for &(id, start, n) in &job.parts {
            if dead { break; }
            let bytes = &job.buf.as_slice()[start..start + n];
            let (at, ok) = writer_append(&dir, &mut files, id, bytes);
            dead = !ok;
            put_u64(&mut table, id as u64); put_u64(&mut table, at);
            put_u64(&mut table, n as u64); put_u64(&mut table, image_sum(bytes, 0));
        }
        let total: usize = job.image.iter().map(|r| r.1).sum();
        for &(start, n, place) in &job.image {
            if dead { break; }
            let bytes = &job.buf.as_slice()[start..start + n];
            dead = !writer_put(&dir, &mut files, F_IMAGE, place, bytes);
            if job.page_sums.is_none() {
                for page in bytes.chunks(PAGE) { put_u64(&mut page_sums, image_sum(page, 0)); }
            }
        }
        put_u64(&mut table, F_IMAGE as u64);
        put_u64(&mut table, job.image.first().map_or(0, |r| r.2));
        put_u64(&mut table, total as u64);
        put_u64(&mut table, 0);
        if let Some(given) = &job.page_sums { page_sums = given.clone(); }
        if !dead {
            let framed = frame(&job.record, &table, &page_sums);
            dead = !writer_append(&dir, &mut files, F_INDEX, &framed).1;
        }
        let _ = back.send((job.buf, !dead));
    }
}

fn writer_open<'a>(dir: &[u8], files: &'a mut HashMap<u32, (std::fs::File, u64)>, id: u32) -> Option<&'a mut (std::fs::File, u64)> {
    if let std::collections::hash_map::Entry::Vacant(v) = files.entry(id) {
        let mut f = rstex_kpse::open_private_to_update(&file_in(dir, id))?;
        let end = f.seek(std::io::SeekFrom::End(0)).ok()?;
        v.insert((f, end));
    }
    files.get_mut(&id)
}

fn writer_append(dir: &[u8], files: &mut HashMap<u32, (std::fs::File, u64)>, id: u32, bytes: &[u8]) -> (u64, bool) {
    let Some((f, end)) = writer_open(dir, files, id) else { return (0, false) };
    let at = *end;
    if !rstex_kpse::may_write_file_of(at + bytes.len() as u64) || f.write_all(bytes).is_err() { return (at, false); }
    *end += bytes.len() as u64;
    (at, true)
}

fn writer_put(dir: &[u8], files: &mut HashMap<u32, (std::fs::File, u64)>, id: u32, place: u64, bytes: &[u8]) -> bool {
    let Some((f, end)) = writer_open(dir, files, id) else { return false };
    if !rstex_kpse::may_write_file_of(place + bytes.len() as u64) || f.seek(std::io::SeekFrom::Start(place)).is_err() || f.write_all(bytes).is_err() {
        return false;
    }
    *end = (*end).max(place + bytes.len() as u64);
    true
}

fn merged_ranges(high: &[(usize, usize)], limit: usize) -> Vec<(usize, usize, usize)> {
    let mut v: Vec<(usize, usize, usize)> = high.iter().enumerate()
        .filter(|&(_, &(a, b))| a < b).map(|(k, &(a, b))| (a & !(PAGE - 1), b.next_multiple_of(PAGE).min(limit), k)).collect();
    v.sort();
    let mut out: Vec<(usize, usize, usize)> = Vec::with_capacity(v.len());
    for r in v {
        match out.last_mut() {
            Some(l) if r.0 <= l.1 => l.1 = l.1.max(r.1),
            _ => out.push(r),
        }
    }
    out
}

impl Tex {
    fn pages_wanted(&self) -> bool {
        platform::env_var(b"RSTEX_NO_PAGES").is_none() && platform::env_var(b"RSTEX_PAGE_CK").is_none_or(|v| v != b"0") && !self.session_on()
    }

    fn pages_live_ranges(&self) -> Vec<(usize, usize)> {
        POD_SECTIONS.iter().map(|s| {
            let (a, b) = if ck_section(s) { (s.live)(self) } else { (0, 0) };
            (s.offset + a * s.elem_size, s.offset + b.max(a) * s.elem_size)
        }).collect()
    }

    fn pages_ranges(&self) -> Vec<(usize, usize)> {
        let trie_ready = !self.trie_not_ready;
        POD_SECTIONS.iter().map(|s| {
            let (a, b) = if ck_section(s) && !(trie_ready && is_immutable_trie(s.name)) { (s.live)(self) } else { (0, 0) };
            let peak = match s.name {
                "save_stack" => self.max_save_stack + 8,
                "input_stack" => self.max_in_stack + 1,
                "nest" => self.max_nest_stack + 1,
                "param_stack" => self.max_param_stack + 1,
                "buffer" => self.max_buf_stack + 1,
                "pdf_os_buf" => self.pdf_os_buf_size,
                _ => 0,
            } as usize;
            (s.offset + a * s.elem_size, s.offset + b.max(a).max(peak.min(s.cap)) * s.elem_size)
        }).collect()
    }

    fn pages_state_sums(&mut self) -> Vec<u64> {
        let resumed = self.v_image.ck.resumed;
        self.v_image.ck.resumed = false;
        let saved = (self.microseconds, self.random_seed, self.epochseconds, self.j_random, self.randoms);
        (self.microseconds, self.random_seed, self.epochseconds, self.j_random, self.randoms) = (0, 0, 0, 0, A([0; 55]));
        let v = self.pages_live_ranges().iter().map(|&(a, b)| image_sum(image_bytes(self, a, b - a), 0)).collect();
        (self.microseconds, self.random_seed, self.epochseconds, self.j_random, self.randoms) = saved;
        self.v_image.ck.resumed = resumed;
        v
    }

    pub(super) fn pages_spans(meta: &Meta, image_at: u64) -> Vec<(usize, usize, u64)> {
        let (mut at, mut v) = (image_at, Vec::with_capacity(meta.spans.len()));
        for &(a, b) in &meta.spans {
            let n = (b - a) as usize;
            at += crate::image::image_padding(at, a as usize, n);
            v.push((a as usize, b as usize, at));
            at += n as u64;
        }
        v.sort();
        v
    }

    fn pages_recording_on(&mut self, log: Vec<Observation>, in_obs: Vec<(i32, usize)>, written: Vec<Vec<u8>>, open: Vec<Vec<u8>>) {
        let recorder = self.host.world.recorder_enabled;
        let w = &mut self.host.world;
        w.recording = true; w.log = log; w.slot_reads = Vec::new();
        w.in_obs = vec![usize::MAX; self.host.files.len()];
        for (slot, i) in in_obs { w.in_obs[slot as usize] = i; }
        w.written = written; w.open_outputs = open; w.closed_outputs = Vec::new();
        w.journal_recorder = recorder; w.recorder_journal_on();
        self.host.journal_outputs = true;
        self.synctex_journal_on();
        self.host.checkpoint.term_journal = Some(Vec::new());
        for s in self.host.files.iter_mut() { if let Slot::Out(o) = s { o.journal = Some(Vec::new()); } }
        let ck = self.v_image.ck;
        for cs in ck.sys_cs.0.iter().copied().chain([ck.seed_cs]) { if cs != 0 { self.checkpoint_arm_cs(cs); } }
    }

    fn pages_refusal(&mut self) -> Option<Result<String, String>> {
        if self.host.world.taint == Taint::Hard { return Some(Err(self.host.world.taint_reason.to_string())); }
        if self.pdf_output() <= 0 { return Some(Err("DVI".to_string())); }
        if self.synctex_write_failed() { return Some(Err("a write failed".to_string())); }
        if self.pdf_unique_resname() > 0 { return Some(Err("\\pdfuniqueresname".to_string())); }
        if self.v_image.cd.active { return Some(Ok("in the middle of a native diagram".to_string())); }
        if self.help_ptr != 0 || self.interrupt != 0 { return Some(Ok("in the middle of an error".to_string())); }
        if self.ext_host_state_open() { return Some(Ok("a PDF or JBIG2 file is open".to_string())); }
        if let Some(why) = self.checkpoint_clock_refusal() { return Some(Ok(why.to_string())); }
        for (k, s) in self.host.files.iter().enumerate() {
            let k = k as i32;
            let fine = match s {
                Slot::Closed => true,
                Slot::In(f) => ((READ_FILE_BASE..WRITE_FILE_BASE).contains(&k) || k >= INPUT_FILE_BASE)
                    && self.host.world.in_obs[k as usize] != usize::MAX && !self.host.world.checkpoint_is_written(&f.path),
                Slot::Fmt(_) => false,
                Slot::Out(o) => {
                    if o.has_failed_already() { return Some(Err("a write failed".to_string())); }
                    (k == LOG_FILE || (WRITE_FILE_BASE..INPUT_FILE_BASE).contains(&k)) && o.journal.is_some() && !o.is_pipe()
                }
                Slot::Pdf(_) => k == PDF_FILE && !self.pdfout_in_stream(),
            };
            if !fine { return Some(Ok(format!("file slot {k} is open"))); }
        }
        None
    }

    fn pages_start_writer(&mut self, s: Box<WriterStart>) -> Option<Box<PageWriter>> {
        let mut s = *s;
        if self.host.checkpoint.page.lock.is_none() { self.host.checkpoint.page.lock = Some(chain_lock(&s.dir, true)?); }
        let (mut image_len, mut term_len, mut recorder_len, mut synctex_len, mut records, mut next_stream, mut size_before) = (0, 0, 0, 0, 0, 0, 0);
        let (mut free, mut streams, mut rebased, mut overlay, mut tracking) = (std::collections::BTreeMap::new(), Vec::new(), Vec::new(), Vec::new(), false);
        match s.go_on {
            None => {
                let pending = (!s.tail.is_empty()).then(|| rejoin::Rejoin::new(&s.dir, core::mem::take(&mut s.tail), &[], s.pdf_sent, None, false)).flatten();
                match pending {
                    Some(r) => {
                        let live: Vec<(u64, u64)> = r.image_runs().collect();
                        image_len = live.iter().map(|l| l.0 + l.1.next_multiple_of(PAGE as u64)).max().unwrap_or(0);
                        free = free_slots(&live, image_len)?;
                        chain_wipe_but(&s.dir, Some(F_IMAGE));
                        size_before = image_len;
                        self.host.checkpoint.page.rejoin = Some(Box::new(r));
                        tracking = true;
                    }
                    None => chain_wipe(&s.dir),
                }
                let mut head = Vec::new();
                put_u64(&mut head, CHAIN_MAGIC); put_u64(&mut head, s.tag);
                put_u64(&mut head, s.obs_base); put_u64(&mut head, s.head_open.len() as u64);
                for &(i, h) in &s.head_open { put_u64(&mut head, i); put_u64(&mut head, h); }
                let mut framed = Vec::with_capacity(head.len() + 16);
                put_bytes(&mut framed, &head);
                put_u64(&mut framed, xxh64(&head, 0));
                rstex_kpse::open_private_to_update(&file_in(&s.dir, F_INDEX))?.write_all(&framed).ok()?;
            }
            Some(mut g) => {
                let tail = core::mem::take(&mut g.tail);
                if !tail.is_empty() {
                    match rejoin::Rejoin::new(&s.dir, tail, &g.overlay, g.pdf_len, g.held.take(), false) {
                        Some(r) => { g.live.extend(r.image_runs()); self.host.checkpoint.page.rejoin = Some(Box::new(r)); tracking = true; }
                        None => self.checkpoint_say("pages: the records past this one cannot be read"),
                    }
                }
                image_len = g.live.iter().map(|l| l.0 + l.1.next_multiple_of(PAGE as u64)).max().unwrap_or(0);
                free = free_slots(&g.live, image_len)?;
                let mut cuts = vec![(F_INDEX, g.index_end), (F_IMAGE, image_len), (F_PDF, g.pdf_stream_len), (F_TERM, g.term_len), (F_RECORDER, g.recorder_len), (F_SYNCTEX, g.synctex_len)];
                cuts.extend(g.stream_lens.iter().map(|&(id, n)| (F_STREAM + id, n)));
                for (id, len) in cuts {
                    if let Some(f) = rstex_kpse::open_private_to_update(&file_in(&s.dir, id)) {
                        if id != F_IMAGE || f.metadata().ok()?.len() > len { f.set_len(len).ok()?; }
                        size_before += len;
                    }
                }
                if let Ok(rd) = std::fs::read_dir(platform::path_from_bytes(&s.dir)) {
                    for e in rd.flatten() {
                        let name = e.file_name().to_string_lossy().to_string();
                        if name.strip_prefix('f').and_then(|x| x.parse::<u32>().ok()).is_some_and(|id| id >= F_STREAM + g.next_stream) {
                            let _ = std::fs::remove_file(e.path());
                        }
                    }
                }
                (term_len, recorder_len, synctex_len, records, next_stream, streams, rebased, overlay) =
                    (g.term_len, g.recorder_len, g.synctex_len, g.records, g.next_stream, g.open_streams, g.rebased, g.overlay);
            }
        }
        let ck = platform::FileView::new(&s.ck, s.ck.metadata().ok()?.len() as usize)?;
        let chain_file = rstex_kpse::open_private_to_update(&file_in(&s.dir, F_IMAGE))?;
        let bound = self.host.checkpoint.page.bound;
        let chain = platform::HugeBuf::new_small(2 * bound as usize + (2 << 20))?;
        let mut base = Base { ck, spans: s.spans, span_at: 0, chain_file, chain, chain_len: 0, overlay, overlay_at: 0, next: Vec::new() };
        if !base.see_chain(image_len) { return None; }
        let limit = core::mem::offset_of!(Tex, host);
        for &(a, b, _) in &merged_ranges(&s.high, limit) {
            let r = image_bytes(self, a, b - a);
            platform::populate_read(r.as_ptr().cast_mut(), r.len());
        }
        let buf = platform::HugeBuf::new_small(bound as usize)?;
        platform::advise_huge(buf.as_slice().as_ptr().cast_mut(), buf.as_slice().len());
        let ((tx, rx), (back_tx, back), d) = (channel(), channel(), s.dir);
        let worker = Some(std::thread::Builder::new().stack_size(1 << 18).spawn(move || writer_thread(d, rx, back_tx)).ok()?);
        Some(Box::new(PageWriter {
            cache: s.cache, base, buf: Some(buf), high: s.high, log_sent: s.log_sent, streams, next_stream,
            pdf_sent: s.pdf_sent, image_len, free, filling: (0, 0), rewritten: Vec::new(), term_len, recorder_len,
            synctex_len, records, hashed_to: s.hashed_to, rest_cache: HashMap::new(), rebased, size: size_before,
            size_before, tx: Some(tx), back, worker, pages_changed: 0, pages_compared: 0, extents: 0,
            per_section: vec![0; POD_SECTIONS.len()], compared_per_section: vec![0; POD_SECTIONS.len()],
            last_record: Vec::new(), new_pages: Vec::new(), tracking, new_bytes: HashMap::new(),
        }))
    }

    fn pages_stop(&mut self, why: &str) {
        self.checkpoint_say(&format!("pages: stop at page {}: {}", self.total_pages, why));
        let p = &mut self.host.checkpoint.page;
        p.start = None; p.active = false; p.rejoin = None;
        self.host.checkpoint.pages_finish();
        self.checkpoint_stop();
    }

    #[cold]
    #[inline(never)]
    pub fn pages_take(&mut self) {
        let _p = crate::prof_scope!("page checkpoint");
        self.v_image.ck.page_due = false;
        if self.host.checkpoint.page.verify.is_some() { self.pages_verify(); return; }
        if self.host.checkpoint.page.document_body != 0 {
            self.host.checkpoint.page.document_body = 0;
            self.checkpoint_disarm_cs(self.v_image.ck.ignore_cs);
        }
        let page = &self.host.checkpoint.page;
        let (tail, past, before) = match (&page.rejoin, &page.start) {
            (Some(r), _) => (r.records_left(), r.past.then_some(r.past_at.max(page.resumed_at)), !r.past),
            (None, Some(s)) => (s.go_on.as_ref().map_or(&s.tail[..], |g| &g.tail[..]), s.go_on.as_ref().map(|_| page.resumed_at), s.go_on.is_some()),
            _ => (&[][..], None, false),
        };
        let due = tail.iter().any(|r| r.page == self.total_pages as u64 && r.kind == AT_SWITCH);
        let near = |from: i32, pages: i32| self.total_pages <= from + pages;
        let spacing = if page.spacing > 0 { page.spacing } else { MIN_SPACING.max(self.total_pages.max(page.pages_known) / MOST_RECORDS) };
        let around = before && near(page.resumed_at, 2 * spacing + 2) && self.pages_rejoin_wanted();
        let every = if !tail.is_empty() && page.dense && (around || past.is_some_and(|from| near(from, rejoin::DENSE_PAGES))) { 1 } else { spacing };
        if !due && self.total_pages < page.last_page + every { return; }
        if self.pages_record(AT_SWITCH) {
            if platform::env_var(b"RSTEX_ISO_AUDIT").is_some() { self.pages_iso_audit(); }
            if self.host.checkpoint.page.rejoin.is_some() { self.pages_rejoin_try(); }
        }
    }

    fn pages_arm_document_end(&mut self) {
        if self.state() != TOKEN_LIST || self.token_type() != MACRO || platform::env_var(b"RSTEX_PAGE_NO_DOCUMENT_END").is_some() { return; }
        let Some(cs) = self.checkpoint_find_cs(b"ignorespaces") else { return };
        if self.eq_type(cs) != IGNORE_SPACES { return; }
        self.host.checkpoint.page.document_body = self.start();
        self.v_image.ck.ignore_cs = cs;
        self.checkpoint_arm_cs(cs);
    }

    pub(super) fn pages_ignorespaces_fetched(&mut self) {
        let body = self.host.checkpoint.page.document_body;
        if body == 0 { self.set_eq_type(self.cur_cs, self.cur_cmd); return; }
        if self.v_image.ck.at_big_switch && self.expand_depth_count == 0 && self.scanner_status == NORMAL
            && self.cur_cmd == IGNORE_SPACES && self.state() == TOKEN_LIST && self.token_type() == MACRO && self.start() == body
        {
            self.host.checkpoint.page.document_body = 0;
            self.set_eq_type(self.cur_cs, self.cur_cmd);
            let _p = crate::prof_scope!("page checkpoint");
            if self.pages_record(AT_FETCH) && self.host.checkpoint.page.rejoin.is_some() { self.pages_rejoin_try(); }
        }
    }

    pub(super) fn pages_begin_later(&mut self, tail: Vec<Rec>) {
        if let Some(s) = &mut self.host.checkpoint.page.start { s.tail = tail; }
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn pages_at_end(&mut self) {
        let page = &self.host.checkpoint.page;
        if page.verify.is_some() || page.document_body != 0 || page.last_page == 0 || (page.writer.is_none() && page.start.as_ref().is_none_or(|s| s.go_on.is_none())) {
            return;
        }
        let _p = crate::prof_scope!("page checkpoint");
        self.pages_record(AT_END);
    }

    pub(crate) fn pages_fetch_done(&mut self) -> bool {
        if !self.host.checkpoint.page.at_fetch { return false; }
        self.host.checkpoint.page.at_fetch = false;
        self.cur_tok = CS_TOKEN_FLAG + self.cur_cs;
        self.v_image.ck.at_big_switch = false;
        true
    }

    fn pages_record(&mut self, kind: u64) -> bool {
        match self.pages_refusal() {
            Some(Err(why)) => { self.pages_stop(&why); return false; }
            Some(Ok(why)) => { self.checkpoint_say(&format!("pages: skip page {}: {}", self.total_pages, why)); return false; }
            None => {}
        }
        let mut w = match self.host.checkpoint.page.writer.take() {
            Some(w) => w,
            None => {
                let Some(s) = self.host.checkpoint.page.start.take() else { return false };
                let Some(w) = self.pages_start_writer(s) else { self.pages_stop("the chain cannot be written"); return false; };
                w
            }
        };
        let buf = match w.buf.take() {
            Some(b) => b,
            None => match w.back.recv() {
                Ok((b, true)) => b,
                _ => { self.host.checkpoint.page.writer = Some(w); self.pages_stop("the chain cannot be written"); return false; }
            },
        };
        let seen = core::mem::take(&mut w.rewritten).into_iter().all(|(a, b)| w.base.refresh(a, b));
        let bound = self.host.checkpoint.page.bound;
        if w.size >= bound {
            if let Some(rj) = self.host.checkpoint.page.rejoin.take() { w.given_up(&rj); self.pages_rejoin_note(false); }
        }
        let room = w.size < bound || !w.free.is_empty() || w.filling.1 > 0;
        let (true, true, true) = (room, seen, w.base.see_chain(w.image_len)) else {
            self.host.checkpoint.page.writer = Some(w); self.pages_stop("the chain is full"); return false;
        };
        let mut out = Outgoing { buf, len: 0, full: false };
        self.host.checkpoint.page.last_page = self.total_pages;
        let synctex_waiting = self.synctex_hold();
        self.pdfout_settle_pdf();
        self.host.term_flush();
        self.host.world.recorder_flush_pending();
        let (mut parts, mut r) = (Vec::with_capacity(8), Vec::with_capacity(1 << 12));
        put_u64(&mut r, self.total_pages as u64); put_u64(&mut r, kind);
        let log_len = self.host.world.log.len();
        put_u64(&mut r, log_len as u64); put_u64(&mut r, (log_len - w.log_sent) as u64);
        for o in &self.host.world.log[w.log_sent..] { o.encode(&mut r); }
        w.log_sent = log_len;
        put_u64(&mut r, if self.v_image.ck.date_read { (self.sys_year * 10000 + self.sys_month * 100 + self.sys_day) as u64 } else { 0 });
        let (mut count, mut inputs) = (0, Vec::with_capacity(1 << 8));
        for k in 0..self.host.files.len() {
            if let Slot::In(f) = &self.host.files[k] {
                let (slot, obs) = (k as i32, self.host.world.in_obs[k] as u64);
                let from = match w.hashed_to.iter_mut().find(|h| h.0 == slot && h.1 == obs) {
                    Some(h) => core::mem::replace(&mut h.2, f.pos as u64),
                    None => { w.hashed_to.push((slot, obs, f.pos as u64)); 0 }
                };
                put_u64(&mut inputs, k as u64); put_bytes(&mut inputs, &f.path);
                put_u64(&mut inputs, f.pos as u64); put_u64(&mut inputs, obs);
                put_u64(&mut inputs, xxh64(&f.data[from as usize..f.pos], 0));
                put_u64(&mut inputs, w.rest_hash_for(slot, obs, f));
                count += 1;
            }
        }
        if self.host.checkpoint.trace && platform::env_var(b"RSTEX_PAGE_INPUTS").is_some() {
            let top = (0..self.host.files.len()).rev().find_map(|k| match &self.host.files[k] {
                Slot::In(f) if k as i32 >= INPUT_FILE_BASE => Some((f.pos, f.path.clone())),
                _ => None,
            });
            if let Some((pos, path)) = top {
                self.checkpoint_say(&format!("pages: rec {} page {} at {} {}", w.records + 1, self.total_pages, pos, String::from_utf8_lossy(&path)));
            }
        }
        put_u64(&mut r, count); r.extend_from_slice(&inputs);
        let closed = core::mem::take(&mut self.host.world.closed_outputs);
        put_u64(&mut r, closed.len() as u64);
        for (path, bytes) in closed {
            if w.tracking { w.new_bytes.entry(path_norm(&path).to_vec()).or_default().extend_from_slice(&bytes); }
            let (id, len) = w.stream_add(path_norm(&path), bytes.len() as u64, true);
            put_bytes(&mut r, &path); put_u64(&mut r, id as u64); put_u64(&mut r, len);
            parts.push((F_STREAM + id, out.len, bytes.len())); out.push(&bytes);
        }
        let mut outs: Vec<(u64, Vec<u8>, u32, u64, u64, u64)> = Vec::new();
        for k in 0..self.host.files.len() {
            if let Slot::Out(o) = &mut self.host.files[k] {
                let bytes = o.journal.as_mut().expect("the refusal looked");
                let (id, len) = w.stream_add(path_norm(&o.path), bytes.len() as u64, false);
                if w.tracking && !bytes.is_empty() { w.new_bytes.entry(path_norm(&o.path).to_vec()).or_default().extend_from_slice(bytes); }
                if !bytes.is_empty() { parts.push((F_STREAM + id, out.len, bytes.len())); out.push(bytes); bytes.clear(); }
                outs.push((k as u64, o.path.clone(), id, len, o.total, o.waiting() as u64));
            }
        }
        put_u64(&mut r, outs.len() as u64);
        for (k, p, id, len, total, waiting) in &outs {
            put_u64(&mut r, *k); put_bytes(&mut r, p); put_u64(&mut r, *id as u64);
            put_u64(&mut r, *len); put_u64(&mut r, *total); put_u64(&mut r, *waiting);
        }
        let t = self.host.checkpoint.term_journal.as_mut().expect("while recording");
        w.term_len += t.len() as u64;
        put_u64(&mut r, w.term_len);
        if !t.is_empty() { parts.push((F_TERM, out.len, t.len())); out.push(t); t.clear(); }
        if let Some(b) = self.host.world.recorder_drain_journal() {
            w.recorder_len += b.len() as u64;
            if !b.is_empty() { parts.push((F_RECORDER, out.len, b.len())); out.push(&b); }
        }
        put_u64(&mut r, w.recorder_len);
        let gained = self.synctex_drain_journal();
        if !gained.is_empty() { w.synctex_len += gained.len() as u64; parts.push((F_SYNCTEX, out.len, gained.len())); out.push(&gained); }
        put_u64(&mut r, w.synctex_len); put_u64(&mut r, synctex_waiting);
        let (sync_file, sync_root) = self.synctex_for_checkpoint();
        put_opt(&mut r, sync_file.as_ref().map(|f| &f.0[..]));
        put_opt(&mut r, sync_file.as_ref().map(|f| &f.1[..]));
        put_opt(&mut r, sync_root.as_deref());
        let mut pdf_path = None;
        if let Slot::Pdf(p) = &self.host.files[PDF_FILE as usize] {
            let total = p.offset() as u64;
            if total > w.pdf_sent { parts.push((F_PDF, out.len, (total - w.pdf_sent) as usize)); p.for_each_from(w.pdf_sent, |b| out.push(b)); }
            w.pdf_sent = total; pdf_path = Some(p.path.clone());
        }
        put_opt(&mut r, pdf_path.as_deref()); put_u64(&mut r, w.pdf_sent);
        put_u64(&mut r, w.rebased.len() as u64);
        for &(i, h) in &w.rebased { put_u64(&mut r, i); put_u64(&mut r, h); }
        w.rebased = Vec::new();
        let (limit, live) = (core::mem::offset_of!(Tex, host), self.pages_ranges());
        for (h, l) in w.high.iter_mut().zip(&live) {
            if l.0 < l.1 { *h = if h.0 < h.1 { (h.0.min(l.0), h.1.max(l.1)) } else { *l }; }
        }
        let (mut extents, mut image): (Vec<(u64, u64, u64)>, Vec<(usize, usize, u64)>) = (Vec::new(), Vec::new());
        let (trace, mut page_buf, streams_end) = (self.host.checkpoint.trace, [0u8; PAGE], out.len);
        w.base.rewind();
        for &(a, b, _) in &merged_ranges(&w.high, limit) {
            let mut at = a;
            while at < b {
                let e = (at + PAGE).min(b);
                let now = image_bytes(self, at, e - at);
                let (was, in_chain) = w.base.version(at, e - at, &mut page_buf);
                let same = now == was;
                w.pages_compared += 1;
                if trace { if let Some(k) = POD_SECTIONS.iter().rposition(|s| s.offset <= at) { w.compared_per_section[k] += 1; } }
                if same {
                    w.base.settle(in_chain, None);
                } else {
                    let place = w.slot();
                    w.base.settle(in_chain, Some(OverPage { img: at, at: place, n: e - at, sum: 0 }));
                    match (extents.last_mut(), image.last_mut()) {
                        (Some(l), Some(i)) if l.0 + l.2 == at as u64 && l.1 + l.2 == place => { l.2 += (e - at) as u64; i.1 += e - at; }
                        _ => { extents.push((at as u64, place, (e - at) as u64)); image.push((out.len, e - at, place)); }
                    }
                    out.push(now);
                    w.pages_changed += 1;
                    if w.tracking { w.new_pages.push(at); }
                    if trace { if let Some(k) = POD_SECTIONS.iter().rposition(|s| s.offset <= at) { w.per_section[k] += 1; } }
                }
                at = e;
            }
        }
        w.base.end_of_walk();
        w.extents += extents.len() as u64;
        put_u64(&mut r, extents.len() as u64);
        for &(x, y, z) in &extents { put_u64(&mut r, x); put_u64(&mut r, y); put_u64(&mut r, z); }
        put_opt(&mut r, self.host.full_name_of_file.as_deref());
        let sums = if self.host.checkpoint.page.hash { self.pages_state_sums() } else { Vec::new() };
        put_u64(&mut r, sums.len() as u64);
        for s in &sums { put_u64(&mut r, *s); }
        put_opt(&mut r, self.native_held().as_deref());
        let slot_reads = core::mem::take(&mut self.host.world.slot_reads);
        put_u64(&mut r, slot_reads.len() as u64);
        for i in slot_reads { put_u64(&mut r, i as u64); }
        if out.full {
            self.host.checkpoint.page.writer = Some(w);
            self.pages_stop("a record does not fit");
            return false;
        }
        w.size += streams_end as u64 + r.len() as u64;
        if w.tracking { w.last_record = r.clone(); }
        if let Some(tx) = &w.tx { let _ = tx.send(Job { buf: out.buf, parts, record: r, image, page_sums: None }); }
        w.records += 1;
        self.host.checkpoint.page.writer = Some(w);
        true
    }

    fn pages_verify(&mut self) {
        let page = self.total_pages;
        self.synctex_hold();
        self.pdfout_settle_pdf();
        let sums = self.pages_state_sums();
        let mut v = self.host.checkpoint.page.verify.take().expect("the caller looked");
        if let Some((_, want)) = v.records.iter().find(|r| r.0 == page) {
            v.checked += 1;
            if *want != sums {
                v.differ += 1;
                let names: Vec<&str> = (0..sums.len()).filter(|&k| want.get(k) != sums.get(k)).map(|k| POD_SECTIONS[k].name).collect();
                self.checkpoint_say(&format!("verify: page {page} differs in {names:?}"));
            }
        }
        self.host.checkpoint.page.verify = Some(v);
    }

    pub(super) fn pages_long_way_to_go(&self) -> bool {
        let p = &self.host.checkpoint.page;
        p.resumed_at >= 64 && p.pages_known - p.resumed_at >= 64
    }

    pub(super) fn pages_preamble_written(&mut self, key: &Key) {
        if self.pages_wanted() { self.host.checkpoint.page.length_for = Some(page_dir(key)); }
    }

    pub fn pages_end_of_body(&mut self) {
        self.checkpoint_closure_at_end();
        let long = self.total_pages >= MOST_RECORDS * MIN_SPACING;
        let p = &mut self.host.checkpoint.page;
        if let (Some(dir), true) = (p.length_for.take(), long) { chain_note_length(&dir, self.total_pages); }
        let p = &mut self.host.checkpoint.page;
        if p.active {
            p.active = false;
            let verifying = p.verify.is_some();
            p.start = None; p.rejoin = None;
            self.host.checkpoint.pages_finish();
            if !verifying { self.checkpoint_stop(); }
        }
    }
}

struct Input { slot: i32, path: Vec<u8>, pos: u64, obs: u64, hash: u64, rest: u64 }

pub(super) struct Rec {
    index_end: u64,
    page: u64,
    kind: u64,
    log_len: u64,
    obs: Vec<Observation>,
    date_key: i32,
    inputs: Vec<Input>,
    closed: Vec<(Vec<u8>, u32, u64)>,
    outs: Vec<(i32, Vec<u8>, u32, u64, u64, u64)>,
    term_len: u64,
    recorder_len: u64,
    synctex_len: u64,
    synctex_waiting: u64,
    synctex_name: Option<Vec<u8>>,
    synctex_text: Option<Vec<u8>>,
    synctex_root: Option<Vec<u8>>,
    pdf: Option<Vec<u8>>,
    pdf_len: u64,
    rebased: Vec<(u64, u64)>,
    extents: Vec<(u64, u64, u64)>,
    full_name: Option<Vec<u8>>,
    sums: Vec<u64>,
    parts: Vec<(u32, u64, u64, u64)>,
    page_sums: Vec<u64>,
    held: Option<Vec<u8>>,
    slot_reads: Vec<u64>,
}

fn dec_vec<'a, T>(r: &mut In<'a>, mut f: impl FnMut(&mut In<'a>) -> Option<T>) -> Option<Vec<T>> {
    let n = r.count()?;
    let mut v = Vec::with_capacity(n);
    for _ in 0..n { v.push(f(r)?); }
    Some(v)
}

fn rec_decode(b: &[u8], table: &[u8], page_sums: &[u8]) -> Option<Rec> {
    let mut r = In { b, p: 0 };
    let (page, kind) = (r.u64()?, r.u64()?);
    if kind > AT_END { return None; }
    let log_len = r.u64()?;
    let obs = dec_vec(&mut r, Observation::decode)?;
    let date_key = r.i32()?;
    let inputs = dec_vec(&mut r, |r| Some(Input { slot: r.i32()?, path: r.vec()?, pos: r.u64()?, obs: r.u64()?, hash: r.u64()?, rest: r.u64()? }))?;
    let closed = dec_vec(&mut r, |r| Some((r.vec()?, r.u64()? as u32, r.u64()?)))?;
    let outs = dec_vec(&mut r, |r| Some((r.i32()?, r.vec()?, r.u64()? as u32, r.u64()?, r.u64()?, r.u64()?)))?;
    let (term_len, recorder_len, synctex_len, synctex_waiting) = (r.u64()?, r.u64()?, r.u64()?, r.u64()?);
    let (synctex_name, synctex_text, synctex_root, pdf, pdf_len) = (r.opt()?, r.opt()?, r.opt()?, r.opt()?, r.u64()?);
    let rebased = dec_vec(&mut r, |r| Some((r.u64()?, r.u64()?)))?;
    let extents = dec_vec(&mut r, |r| Some((r.u64()?, r.u64()?, r.u64()?)))?;
    let full_name = r.opt()?;
    let sums = dec_vec(&mut r, In::u64)?;
    let held = r.opt()?;
    let slot_reads = dec_vec(&mut r, In::u64)?;
    let (mut t, mut parts) = (In { b: table, p: 0 }, Vec::with_capacity(table.len() / 32));
    while t.p < table.len() { parts.push((t.u64()? as u32, t.u64()?, t.u64()?, t.u64()?)); }
    let (mut s, mut sum_list) = (In { b: page_sums, p: 0 }, Vec::with_capacity(page_sums.len() / 8));
    while s.p < page_sums.len() { sum_list.push(s.u64()?); }
    Some(Rec {
        index_end: 0, page, kind, log_len, obs, date_key, inputs, closed, outs, term_len, recorder_len,
        synctex_len, synctex_waiting, synctex_name, synctex_text, synctex_root, pdf, pdf_len, rebased,
        extents, full_name, sums, parts, page_sums: sum_list, held, slot_reads,
    })
}

fn rec_in_bounds(x: &Rec, before: Option<&Rec>, obs_base: u64) -> bool {
    let limit = core::mem::offset_of!(Tex, host) as u64;
    let slots = 0..(INPUT_FILE_BASE as usize + MAX_IN_OPEN_CAP) as i32;
    x.log_len == before.map_or(obs_base, |b| b.log_len) + x.obs.len() as u64
        && before.is_none_or(|b| x.pdf_len >= b.pdf_len && x.synctex_len >= b.synctex_len)
        && x.inputs.iter().all(|i| slots.contains(&i.slot) && i.obs < x.log_len)
        && x.outs.iter().all(|o| slots.contains(&o.0))
        && x.extents.iter().all(|e| e.0.checked_add(e.2).is_some_and(|end| end <= limit))
}

struct Parsed { obs_base: u64, head_open: Vec<(u64, u64)>, recs: Vec<Rec> }

fn chain_parse(raw: &[u8], tag: u64) -> Option<Parsed> {
    let mut r = In { b: raw, p: 0 };
    let head = r.bytes()?;
    if r.u64()? != xxh64(head, 0) { return None; }
    let mut h = In { b: head, p: 0 };
    if h.u64()? != CHAIN_MAGIC || h.u64()? != tag { return None; }
    let obs_base = h.u64()?;
    let mut head_open = dec_vec(&mut h, |h| Some((h.u64()?, h.u64()?)))?;
    let mut recs: Vec<Rec> = Vec::new();
    while r.p < raw.len() {
        let start = r.p;
        let (Some(b), Some(table), Some(sums)) = (r.bytes(), r.bytes(), r.bytes()) else { break };
        let end = r.p;
        if r.u64() != Some(xxh64(&raw[start..end], 0)) { break; }
        let Some(mut x) = rec_decode(b, table, sums) else { break };
        if !rec_in_bounds(&x, recs.last(), obs_base) { break; }
        x.index_end = r.p as u64;
        let rebased = core::mem::take(&mut x.rebased);
        recs.push(x);
        for (i, whole) in rebased {
            if i < obs_base {
                if let Some(e) = head_open.iter_mut().find(|e| e.0 == i) { e.1 = whole; }
                continue;
            }
            for rec in recs.iter_mut().rev() {
                let first = rec.log_len - rec.obs.len() as u64;
                if i >= first {
                    if let Some(Observation::Read { hash, kind, .. }) = rec.obs.get_mut((i - first) as usize) {
                        *hash = whole; *kind = ReadKind::Project;
                    }
                    break;
                }
            }
        }
    }
    Some(Parsed { obs_base, head_open, recs })
}

pub(super) struct Chain {
    dir: Vec<u8>,
    recs: Vec<Rec>,
    obs_base: u64,
    head_open: Vec<(u64, u64)>,
    kept: Vec<(i32, Vec<u8>)>,
    overlay: Vec<OverPage>,
    recs_after: Vec<(i32, Vec<u64>)>,
    tail: Vec<Rec>,
}

enum OwnFile<'a> { Preamble(usize), Stream { prefix: &'a [u8], rec: usize, id: u32, len: u64 } }

impl OwnFile<'_> {
    fn len(&self, meta: &Meta) -> u64 {
        match self { OwnFile::Preamble(j) => meta.closed[*j].1.len() as u64, OwnFile::Stream { prefix, len, .. } => prefix.len() as u64 + len }
    }
    fn hash(&self, meta: &Meta, dir: &[u8], recs: &[Rec]) -> Option<u64> {
        match self {
            OwnFile::Preamble(j) => Some(xxh64(&meta.closed[*j].1, 0)),
            OwnFile::Stream { prefix, rec, id, len } => {
                let mut v = prefix.to_vec();
                v.extend_from_slice(&chain_stream(dir, &recs[..=*rec], F_STREAM + *id, *len)?);
                Some(xxh64(&v, 0))
            }
        }
    }
}

pub(super) enum Found { Nothing, Records(Chain), Cold, Later(Vec<Rec>) }

fn read_answer(path: &[u8], stat: &Option<FileStat>, hash: u64, kind: ReadKind) -> (bool, Option<Vec<u8>>) {
    let p = platform::path_from_bytes(path);
    if stat.is_none() { return (checkpoint_read_holds(path, stat, hash, None, kind, &mut Vec::new()), None); }
    let now = told_stat(path);
    match kind {
        ReadKind::Format => return (now == *stat, None),
        ReadKind::Tds if platform::STAT_SEES_CONTENT && now == *stat => return (true, None),
        _ => {}
    }
    if told_whole(path) == Some(hash) { return (true, None); }
    match std::fs::read(&p) {
        Ok(data) => { let sum = xxh64(&data, 0); tell_whole(path, sum); (sum == hash, Some(data)) }
        Err(_) => (false, None),
    }
}

fn read_part_holds(x: &Input, data: &[u8], hashed_to: &mut HashMap<(i32, u64), usize>) -> bool {
    let (from, pos) = (hashed_to.get(&(x.slot, x.obs)).copied().unwrap_or(0), x.pos as usize);
    if pos > data.len() || from > pos || xxh64(&data[from..pos], 0) != x.hash || !prefix_ends_a_line(data, pos) { return false; }
    hashed_to.insert((x.slot, x.obs), pos);
    true
}

fn change_holds(rec: &Rec, i: u64, data: &HashMap<u64, Vec<u8>>, hashed_to: &mut HashMap<(i32, u64), usize>) -> bool {
    let mut open = rec.inputs.iter().filter(|x| x.obs == i).peekable();
    if open.peek().is_none() { return false; }
    let Some(bytes) = data.get(&i) else { return false };
    open.all(|x| read_part_holds(x, bytes, hashed_to))
}

fn chain_stream(dir: &[u8], recs: &[Rec], id: u32, n: u64) -> Option<Vec<u8>> {
    if n == 0 { return Some(Vec::new()); }
    let f = rstex_kpse::open_private(&file_in(dir, id))?;
    let mut v = vec![0u8; n as usize];
    if !platform::read_exact_at(&f, 0, &mut v) { return None; }
    let mut covered = 0;
    for rec in recs {
        for &(file, at, len, sum) in &rec.parts {
            if file == id {
                if at + len > n || image_sum(&v[at as usize..(at + len) as usize], 0) != sum { return None; }
                covered += len;
            }
        }
    }
    (covered == n).then_some(v)
}

impl Tex {
    pub(super) fn pages_look(&mut self, key: &Key, meta: &Meta, tag: u64, open_data: &[(i32, Vec<u8>)]) -> Found {
        if !self.pages_wanted() { return Found::Nothing; }
        let page = &mut self.host.checkpoint.page;
        page.active = true;
        page.spacing = platform::env_var(b"RSTEX_PAGE_CK").and_then(|v| String::from_utf8_lossy(&v).parse().ok()).unwrap_or(0);
        page.hash = platform::env_var(b"RSTEX_PAGE_HASH").is_some();
        page.bound = platform::env_var(b"RSTEX_PAGE_BOUND").and_then(|v| String::from_utf8_lossy(&v).parse().ok()).unwrap_or(CHAIN_BOUND);
        let most: usize = platform::env_var(b"RSTEX_RESUME").and_then(|v| String::from_utf8_lossy(&v).parse().ok()).unwrap_or(usize::MAX);
        let dir = page_dir(key);
        let Some(lock) = chain_lock(&dir, false) else { return Found::Nothing };
        self.host.checkpoint.page.lock = Some(lock);
        self.host.checkpoint.page.pages_known = chain_length(&dir);
        self.host.checkpoint.page.dir = Some(dir.clone());
        self.host.checkpoint.page.dense = std::fs::metadata(platform::path_from_bytes(&[&dir[..], REJOINED_FILE].concat())).is_ok();
        let Some(raw) = rstex_kpse::open_private(&file_in(&dir, F_INDEX)).and_then(|mut f| { let mut v = Vec::new(); f.read_to_end(&mut v).ok().map(|_| v) }) else {
            return Found::Nothing;
        };
        let Some(parsed) = chain_parse(&raw, tag) else { self.checkpoint_say("pages: another preamble's"); return Found::Nothing; };
        drop(raw);
        chain_touch(&dir);
        crate::prof_phase!("pages index read");
        let Parsed { obs_base, head_open, mut recs } = parsed;
        self.host.checkpoint.page.pages_known = self.host.checkpoint.page.pages_known.max(recs.last().map_or(0, |r| r.page as i32));
        let limit = recs.len().min(most);
        let (_, d, m, y) = self.date_and_time();
        let (today, force) = (y * 10000 + m * 100 + d, platform::env_var(b"RSTEX_RESUME_FORCE").is_some());
        let (mut data, mut changed): (HashMap<u64, Vec<u8>>, Vec<u64>) = (HashMap::new(), Vec::new());
        for (slot_data, input) in open_data.iter().zip(&meta.inputs) {
            let Some(i) = pages_read_of_input(&meta.log, input) else { return Found::Nothing };
            let Some(e) = head_open.iter().find(|e| e.0 == i as u64) else { return Found::Nothing };
            if xxh64(&slot_data.1, 0) != e.1 && !changed.contains(&(i as u64)) { changed.push(i as u64); }
            data.entry(i as u64).or_insert_with(|| slot_data.1.clone());
        }
        let mut own: Vec<(&[u8], OwnFile)> = meta.closed.iter().enumerate().map(|(j, c)| (path_norm(&c.0), OwnFile::Preamble(j))).collect();
        let mut open_at_preamble: Vec<(&[u8], &[u8])> = meta.outputs.iter().map(|o| (path_norm(&o.1), &o.2[..])).collect();
        let now_only = rstex_kpse::one_moment();
        let (mut asked, recorder) = (HashMap::new(), self.host.world.recorder_enabled);
        let (mut read, mut hashed_to, mut good, mut late_recording) = (HashMap::new(), HashMap::new(), 0, false);
        let _ = rstex_kpse::take_recorded();
        'records: for r in 0..limit {
            if !force && recs[r].date_key != 0 && recs[r].date_key != today { break; }
            let first = recs[r].log_len - recs[r].obs.len() as u64;
            let (mut holds, mut closed_at) = (changed.iter().all(|&i| change_holds(&recs[r], i, &data, &mut hashed_to)), 0);
            for (k, o) in recs[r].obs.iter().enumerate() {
                if !holds { break; }
                match o {
                    Observation::Output { path } => {
                        let n = path_norm(path);
                        let Some(c) = recs[r].closed.get(closed_at).filter(|c| path_norm(&c.0) == n) else { break 'records };
                        closed_at += 1;
                        let prefix = open_at_preamble.iter().position(|o| o.0 == n).map_or(&[][..], |j| open_at_preamble.swap_remove(j).1);
                        own.push((n, OwnFile::Stream { prefix, rec: r, id: c.1, len: c.2 }));
                    }
                    Observation::Lookup { name, format, must_exist, found } => {
                        let now = asked.entry((name.clone(), *format, *must_exist)).or_insert_with(|| told_find(name, *format, *must_exist, recorder));
                        holds = *now == *found;
                    }
                    Observation::Env { name, value, cnf } => holds = (if *cnf { rstex_kpse::var_value(name) } else { platform::env_var(name) }) == *value,
                    Observation::Stat { path, stat, size_only } => {
                        holds = match own.iter().rev().find(|e| e.0 == path_norm(path)) {
                            Some(e) if *size_only => stat.as_ref().map(|s| s.size) == Some(e.1.len(meta)),
                            _ => { let now = told_stat(path); if *size_only { now.as_ref().map(|s| s.size) == stat.as_ref().map(|s| s.size) } else { now == *stat } }
                        };
                    }
                    Observation::Read { path, stat, hash, kind, .. } => {
                        if let Some(e) = own.iter().rev().find(|e| e.0 == path_norm(path)) {
                            holds = e.1.hash(meta, &dir, &recs) == Some(*hash);
                        } else {
                            let i = first + k as u64;
                            let same = match read.get(&(path.clone(), *hash)) {
                                Some(&true) => true,
                                _ => {
                                    let (same, bytes) = read_answer(path, stat, *hash, *kind);
                                    read.insert((path.clone(), *hash), same);
                                    if let Some(b) = bytes { data.insert(i, b); }
                                    same
                                }
                            };
                            if !same { changed.push(i); holds = change_holds(&recs[r], i, &data, &mut hashed_to); }
                        }
                    }
                }
            }
            let recorded = rstex_kpse::take_recorded();
            if !holds { late_recording = !recorded.is_empty() && !rstex_kpse::forget_recorded(&recorded); break 'records; }
            good = r + 1;
        }
        drop(now_only);
        if force { good = limit; }
        crate::prof_phase!("pages log answered");
        self.checkpoint_say(&format!("pages: {} records, using {}{}", recs.len(), good, if good > 0 { format!(", page {}", recs[good - 1].page) } else { String::new() }));
        if late_recording && self.host.world.recorder_enabled {
            self.checkpoint_say("pages: kpathsea has read something the recorder would not then show");
            chain_wipe(&dir);
            self.host.checkpoint.page.active = false;
            return Found::Cold;
        }
        if good == 0 {
            if self.pages_rejoin_wanted() && !recs.is_empty() && platform::env_var(b"RSTEX_PAGE_READONLY").is_none() && platform::env_var(b"RSTEX_PAGE_VERIFY").is_none() {
                return Found::Later(recs);
            }
            return Found::Nothing;
        }
        let recs_after: Vec<(i32, Vec<u64>)> = recs[good..].iter().filter(|r| r.kind != AT_END).map(|r| (r.page as i32, r.sums.clone())).collect();
        let tail = if self.pages_rejoin_wanted() { recs.split_off(good) } else { Vec::new() };
        recs.truncate(good);
        let mut kept = Vec::new();
        for x in &recs[good - 1].inputs {
            let bytes = match data.get(&x.obs) {
                Some(b) => b.clone(),
                None => match std::fs::read(platform::path_from_bytes(&x.path)) { Ok(b) => b, Err(_) => return Found::Nothing },
            };
            if x.pos as usize > bytes.len() { return Found::Nothing; }
            kept.push((x.slot, bytes));
        }
        let limit = core::mem::offset_of!(Tex, host);
        let (mut seen, mut overlay) = (vec![0u64; limit / PAGE / 64 + 1], Vec::new());
        for rec in recs.iter().rev() {
            let mut sums = rec.page_sums.iter();
            for &(img, at, n) in &rec.extents {
                let mut x = 0;
                while x < n {
                    let (page, e) = (((img + x) as usize) / PAGE, (PAGE as u64).min(n - x));
                    let Some(&sum) = sums.next() else { return Found::Nothing };
                    if seen[page / 64] & 1 << (page % 64) == 0 {
                        seen[page / 64] |= 1 << (page % 64);
                        overlay.push(OverPage { img: (img + x) as usize, at: at + x, n: e as usize, sum });
                    }
                    x += e;
                }
            }
        }
        overlay.sort_by_key(|o| o.img);
        Found::Records(Chain { dir, recs, obs_base, head_open, kept, overlay, recs_after, tail })
    }

    pub(super) fn pages_overlay(&mut self, c: &Chain) -> bool {
        let Some(f) = rstex_kpse::open_private(&file_in(&c.dir, F_IMAGE)) else { return false };
        let (mut reads, mut bytes, mut k) = (0u64, 0u64, 0);
        while k < c.overlay.len() {
            let OverPage { img, at, mut n, .. } = c.overlay[k];
            let start = k;
            k += 1;
            while k < c.overlay.len() && c.overlay[k].img == img + n && c.overlay[k].at == at + n as u64 {
                n += c.overlay[k].n; k += 1;
            }
            let dst = image_bytes_mut(self, img, n);
            if !platform::commit_range(dst.as_mut_ptr(), n) || !platform::read_exact_at(&f, at, dst) { return false; }
            reads += 1; bytes += n as u64;
            for o in &c.overlay[start..k] {
                if image_sum(image_bytes(self, o.img, o.n), 0) != o.sum { return false; }
            }
        }
        self.eq_flags_invalidate();
        self.checkpoint_say(&format!("pages: overlay {reads} reads, {bytes} bytes"));
        true
    }

    pub(super) fn pages_damaged(&mut self, key: &Key) {
        chain_wipe(&page_dir(key));
        self.checkpoint_say("pages: a damaged chain");
        let p = &mut self.host.checkpoint.page;
        (p.active, p.start, p.resumed, p.at_fetch, p.at_end, p.resumed_at, p.verify) = (false, None, false, false, false, 0, None);
    }

    pub(super) fn pages_begin(&mut self, key: &Key, tag: u64, ck: Option<std::fs::File>, spans: Vec<(usize, usize, u64)>, log: Vec<Observation>, inputs: &[(i32, Vec<u8>, u64)], pdf_sent: u64) {
        let page = &mut self.host.checkpoint.page;
        let (true, Some(ck)) = (page.active && platform::env_var(b"RSTEX_PAGE_READONLY").is_none(), ck) else {
            page.active = false; return;
        };
        let (mut in_obs, mut head_open) = (Vec::with_capacity(inputs.len()), Vec::with_capacity(inputs.len()));
        for input in inputs {
            let Some(i) = pages_read_of_input(&log, input) else { self.host.checkpoint.page.active = false; return; };
            in_obs.push((input.0, i));
            if let Slot::In(f) = &self.host.files[input.0 as usize] {
                if !head_open.iter().any(|e: &(u64, u64)| e.0 == i as u64) { head_open.push((i as u64, xxh64(&f.data, 0))); }
            }
        }
        let obs_base = log.len() as u64;
        let open: Vec<Vec<u8>> = self.host.files.iter().enumerate()
            .filter_map(|(k, s)| match s { Slot::Out(o) if k as i32 != LOG_FILE => Some(o.path.clone()), _ => None }).collect();
        let mut written: Vec<Vec<u8>> = log.iter().filter_map(|o| match o { Observation::Output { path } => Some(path.clone()), _ => None }).collect();
        written.extend(open.iter().cloned());
        self.pages_recording_on(log, in_obs, written, open);
        self.pages_arm_document_end();
        let high = self.pages_ranges();
        self.host.checkpoint.page.start = Some(Box::new(WriterStart {
            dir: page_dir(key), cache: key.dir.clone(), tag, obs_base, head_open, ck, spans, high, pdf_sent,
            hashed_to: Vec::new(), log_sent: obs_base as usize, go_on: None, tail: Vec::new(),
        }));
    }

    pub(super) fn pages_restore_host(&mut self, key: &Key, tag: u64, mut meta: Meta, now: (i32, i32, i32, i32), mut c: Chain, ck: Option<std::fs::File>, spans: Vec<(usize, usize, u64)>) -> bool {
        let (n, last) = (c.recs.len(), c.recs.len() - 1);
        if self.host.world.pass.is_some() {
            let open: Vec<&[u8]> = c.recs.iter().flat_map(|r| r.closed.iter().map(|x| &x.0[..]))
                .chain(c.recs[last].outs.iter().map(|o| &o.1[..])).chain(meta.recorder.iter().map(|r| &r.0[..])).collect();
            self.host.world.pass_note_restored(meta.log.iter().chain(c.recs.iter().flat_map(|r| r.obs.iter())), &open, c.recs[last].pdf.as_deref());
        }
        let Some(term) = chain_stream(&c.dir, &c.recs, F_TERM, c.recs[last].term_len) else { return false };
        let mut base: HashMap<Vec<u8>, Vec<u8>> = core::mem::take(&mut meta.outputs).into_iter().map(|(_, p, b, _)| (path_norm(&p).to_vec(), b)).collect();
        let (mut stream_lens, mut next_stream, mut closed_files) = (Vec::new(), 0u32, Vec::new());
        let mut written: Vec<Vec<u8>> = meta.log.iter().filter_map(|o| match o { Observation::Output { path } => Some(path.clone()), _ => None }).collect();
        for k in 0..n {
            for (path, id, len) in &c.recs[k].closed {
                let mut whole = base.remove(path_norm(path)).unwrap_or_default();
                let Some(tail) = chain_stream(&c.dir, &c.recs[..=k], F_STREAM + *id, *len) else { return false };
                whole.extend_from_slice(&tail);
                closed_files.push((path.as_slice(), whole));
                stream_lens.push((*id, *len));
                next_stream = next_stream.max(*id + 1);
                written.push(path.clone());
            }
        }
        let ((start, end), (t, d, m, y)) = ((self.v_image.ck.log_date_start as usize, self.v_image.ck.log_date_end as usize), now);
        let (mut open_streams, mut open_paths, mut open_files) = (Vec::new(), Vec::new(), Vec::new());
        for (slot, path, id, len, total, waiting) in &c.recs[last].outs {
            let mut waiting = *waiting as usize;
            let mut bytes = base.remove(path_norm(path)).unwrap_or_default();
            let Some(tail) = chain_stream(&c.dir, &c.recs, F_STREAM + *id, *len) else { return false };
            bytes.extend_from_slice(&tail);
            stream_lens.push((*id, *len));
            next_stream = next_stream.max(*id + 1);
            open_streams.push((path_norm(path).to_vec(), *id, *len));
            if *slot == LOG_FILE {
                if start > end || end > bytes.len() { return false; }
                bytes = [&bytes[..start], &log_date(d, m, y, t), &bytes[end..]].concat();
                waiting = log_waiting(*total as usize, waiting, bytes.len());
            } else { open_paths.push(path.clone()); written.push(path.clone()); }
            open_files.push((*slot, path.as_slice(), bytes, waiting));
        }
        let recorder_len = c.recs[last].recorder_len;
        let recorder = match meta.recorder.take() {
            Some((name, mut bytes)) => {
                let Some(tail) = chain_stream(&c.dir, &c.recs, F_RECORDER, recorder_len) else { return false };
                bytes.extend_from_slice(&tail); Some((name, bytes))
            }
            None => None,
        };
        let synctex_len = c.recs[last].synctex_len;
        let Some(synctex_bytes) = chain_stream(&c.dir, &c.recs, F_SYNCTEX, synctex_len) else { return false };
        let preamble_pdf = meta.pdf.as_ref().map_or(0, |p| p.1.len() as u64);
        let Some(pdf_stream_len) = c.recs[last].pdf_len.checked_sub(preamble_pdf) else { return false };
        let Some(pdf_tail) = chain_stream(&c.dir, &c.recs, F_PDF, pdf_stream_len) else { return false };
        if let Some(held) = c.recs[..=last].iter().rev().find_map(|r| r.held.as_deref()) {
            if !self.native_held_restore(held) { return false; }
        }
        self.host.world.keep_all = false;
        if c.tail.is_empty() && self.host.checkpoint.page.hopped && last + 1 == c.recs.len() {
            c.tail = rejoin::carried_tail(&c.dir).unwrap_or_default();
        } else { rejoin::carried_drop(); }
        let rejoining = !c.tail.is_empty() && ck.is_some() && platform::env_var(b"RSTEX_PAGE_READONLY").is_none() && platform::env_var(b"RSTEX_PAGE_VERIFY").is_none();
        if !rejoining { c.tail = Vec::new(); }
        self.host.world.keep_all = rejoining;
        if self.v_image.cd.tikzcd_cs != 0 || rejoining {
            let others = open_files.iter().filter(|f| f.0 != LOG_FILE || rejoining).map(|f| f.1);
            for path in meta.closed.iter().map(|c| &c.0[..]).chain(closed_files.iter().map(|c| c.0)).chain(others) { self.host.world.keep_output(path); }
            if rejoining {
                if let Some(name) = &c.recs[last].synctex_name { self.host.world.keep_output(name); }
                if let Some((name, _)) = &recorder { self.host.world.keep_output(name); }
            }
        }
        if self.host.world.pass.is_some() {
            self.pass_journal_named();
            let others = open_files.iter().filter(|f| f.0 != LOG_FILE).map(|f| f.1);
            for path in meta.closed.iter().map(|c| &c.0[..]).chain(closed_files.iter().map(|c| c.0)).chain(others) { self.host.world.pass_keep(path); }
        }
        for (path, bytes) in &meta.closed { if std::fs::write(platform::path_from_bytes(path), bytes).is_err() { return false; } }
        for (path, whole) in &closed_files { if std::fs::write(platform::path_from_bytes(path), whole).is_err() { return false; } }
        let mut hashed_to = Vec::with_capacity(c.recs[last].inputs.len());
        for ((slot, data), x) in core::mem::take(&mut c.kept).into_iter().zip(&c.recs[last].inputs) {
            hashed_to.push((x.slot, x.obs, x.pos));
            self.host.files[slot as usize] = Slot::In(InFile { path: x.path.clone(), data, pos: x.pos as usize, more: None });
        }
        for (slot, path, bytes, waiting) in &open_files {
            let Some(o) = OutFile::restored(path, bytes, *waiting) else { return false };
            self.host.files[*slot as usize] = Slot::Out(o);
        }
        if let Some((name, bytes)) = recorder { if !self.host.world.recorder_restore(name, &bytes) { return false; } }
        let rec = &c.recs[last];
        let sync_file = rec.synctex_name.clone().map(|name| (name, rec.synctex_text.clone().unwrap_or_default()));
        if !self.synctex_restore(sync_file, rec.synctex_root.clone(), &synctex_bytes, rec.synctex_waiting) { return false; }
        drop(synctex_bytes);
        let rec = &c.recs[last];
        if let Some(path) = &rec.pdf {
            let head = meta.pdf.take().map(|p| p.1).unwrap_or_default();
            let (moved, pass) = (self.host.checkpoint.page.moved, self.host.world.pass.is_some());
            self.host.hv.outcache.capture_resumed(path, rec.pdf_len, (moved.by, moved.from, moved.common), pass, pass);
            if rejoining { self.host.world.keep_output_aside(path, &[&c.dir[..], KEPT_PDF].concat()); }
            if !self.host.world.pdf_made(path) { return false; }
            let mut p = PdfOut::reopen(path, &head);
            p.push_chunk(pdf_tail);
            self.host.files[PDF_FILE as usize] = Slot::Pdf(p);
        }
        self.host.full_name_of_file = rec.full_name.clone();
        self.host.hv.strings = Default::default();
        if self.init_pdf_output {
            let mode = if self.pdf_pk_mode() != NULL {
                let s = self.tokens_to_string(self.pdf_pk_mode());
                let m = self.make_cstring(s);
                self.flush_string(); m
            } else { Vec::new() };
            self.kpse_init_prog(b"PDFTEX", self.fixed_pk_resolution, &mode, b"");
            self.kpse_set_program_enabled(rstex_kpse::KPSE_PK_FORMAT, true, crate::pdfship::KPSE_SRC_COMPILE);
        }
        let p = &mut self.host.checkpoint.page;
        (p.resumed, p.at_fetch, p.at_end, p.resumed_at, p.last_page) = (true, rec.kind == AT_FETCH, rec.kind == AT_END, rec.page as i32, rec.page as i32);
        self.host.world.terminal_write(&meta.term);
        self.host.world.terminal_write(&term);
        if platform::env_var(b"RSTEX_PAGE_VERIFY").is_some() {
            let records = core::mem::take(&mut c.recs_after).into_iter().filter(|r| !r.1.is_empty()).collect();
            self.host.checkpoint.page.verify = Some(Verify { records, ..Default::default() });
            return true;
        }
        let (Some(ck), None) = (ck, platform::env_var(b"RSTEX_PAGE_READONLY")) else { self.host.checkpoint.page.active = false; return true; };
        let mut log = core::mem::take(&mut meta.log);
        for r in &c.recs { log.extend(r.obs.iter().cloned()); }
        let mut rebased: Vec<(u64, u64)> = Vec::new();
        for x in &c.recs[last].inputs {
            let Slot::In(f) = &self.host.files[x.slot as usize] else { continue };
            let whole = xxh64(&f.data, 0);
            let known = if x.obs < c.obs_base {
                c.head_open.iter().find(|e| e.0 == x.obs).map(|e| e.1)
            } else if let Some(Observation::Read { hash, .. }) = log.get(x.obs as usize) { Some(*hash) } else { None };
            if known != Some(whole) && !rebased.iter().any(|e| e.0 == x.obs) { rebased.push((x.obs, whole)); }
        }
        for &(i, whole) in &rebased {
            if let Some(Observation::Read { hash, kind, prefix: None, .. }) = log.get_mut(i as usize) { *hash = whole; *kind = ReadKind::Project; }
        }
        let rec = &c.recs[last];
        let in_obs: Vec<(i32, usize)> = rec.inputs.iter().map(|x| (x.slot, x.obs as usize)).collect();
        let (pdf_sent, index_end, term_len, log_sent) = (rec.pdf_len, rec.index_end, rec.term_len, log.len());
        self.pages_recording_on(log, in_obs, written, open_paths);
        let live: Vec<(u64, u64)> = c.recs.iter().flat_map(|r| r.extents.iter()).map(|e| (e.1, e.2)).collect();
        let high = self.pages_ranges();
        self.host.checkpoint.page.start = Some(Box::new(WriterStart {
            dir: c.dir, cache: key.dir.clone(), tag, obs_base: c.obs_base, head_open: Vec::new(), ck, spans, high,
            pdf_sent, hashed_to, log_sent, tail: Vec::new(),
            go_on: Some(GoOn {
                records: n as u32, index_end, live, term_len, pdf_stream_len, recorder_len, synctex_len,
                stream_lens, next_stream, open_streams, overlay: c.overlay, rebased,
                tail: core::mem::take(&mut c.tail), pdf_len: pdf_sent,
                held: c.recs[..=last].iter().rev().find_map(|r| r.held.clone()),
            }),
        }));
        true
    }
}

fn pages_read_of_input(log: &[Observation], input: &(i32, Vec<u8>, u64)) -> Option<usize> {
    log.iter().position(|o| matches!(o, Observation::Read { path: p, prefix: Some(x), .. } if *p == input.1 && *x == input.2))
}
