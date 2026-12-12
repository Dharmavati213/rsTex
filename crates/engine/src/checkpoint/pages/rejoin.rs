//! Page-record rejoin: detects when a resumed run converges back to a previous run's state
//! (exact or up to heap/mem isomorphism via `iso.rs`), re-emits the remaining records with adjusted
//! PDF/SyncTeX offsets, and restarts in-process from the chain tail.

use super::*;
use std::collections::HashSet;

#[derive(Default, Clone, Copy)]
pub(super) struct Moved { pub by: i64, pub from: u64, pub common: u64 }

const MOST_FAILURES: u32 = 6;
const MOST_FAILURES_AT_FIRST: u32 = 3;
const MOST_LOOKS: u32 = 24;
pub(super) const DENSE_PAGES: i32 = 8;
const LEAST_LEFT: u64 = 8;
const LEAST_AHEAD: u64 = 6;
const MOST_HELD: u64 = 256 << 20;

type Carried = (Vec<u8>, Vec<Rec>, Vec<Vec<(u32, Vec<u8>)>>);
static CARRIED: std::sync::Mutex<Option<Carried>> = std::sync::Mutex::new(None);

pub(super) fn carried_tail(dir: &[u8]) -> Option<Vec<Rec>> {
    let mut held = CARRIED.lock().unwrap_or_else(|e| e.into_inner());
    match held.as_mut() {
        Some(c) if c.0 == dir && c.1.len() == c.2.len() && !c.1.is_empty() => Some(core::mem::take(&mut c.1)),
        _ => { *held = None; None }
    }
}

fn carried_parts(dir: &[u8], records: usize) -> Option<Vec<Vec<(u32, Vec<u8>)>>> {
    let c = CARRIED.lock().unwrap_or_else(|e| e.into_inner()).take()?;
    (c.0 == dir && c.1.is_empty() && c.2.len() == records).then_some(c.2)
}

pub(super) fn carried_drop() { *CARRIED.lock().unwrap_or_else(|e| e.into_inner()) = None; }

pub(super) struct Rejoin {
    tail: Vec<Rec>,
    parts: Vec<Vec<(u32, Vec<u8>)>>,
    old: HashMap<usize, (u64, usize)>,
    touched: HashSet<usize>,
    at: usize,
    pdf_len: u64,
    held: Option<Vec<u8>>,
    new_held: Option<Vec<u8>>,
    closed: Vec<Vec<u8>>,
    new_closed: Vec<Vec<u8>>,
    bytes: HashMap<Vec<u8>, Vec<u8>>,
    seen: Vec<Observation>,
    new_seen: Vec<Observation>,
    failures: u32,
    pub(super) past: bool,
    pub(super) past_at: i32,
    moved_pages: Option<iso::OldPages>,
    ahead: bool,
    for_good: bool,
    long: bool,
    looks: u32,
}

impl Rejoin {
    pub(super) fn new(dir: &[u8], tail: Vec<Rec>, overlay: &[OverPage], pdf_len: u64, held: Option<Vec<u8>>, past: bool) -> Option<Rejoin> {
        let mut files: HashMap<u32, std::fs::File> = HashMap::new();
        let (mut parts, mut total) = (Vec::with_capacity(tail.len()), 0u64);
        let carried = carried_parts(dir, tail.len());
        for rec in tail.iter().filter(|_| carried.is_none()) {
            let mut v = Vec::new();
            for &(file, at, n, sum) in &rec.parts {
                if file == F_IMAGE || file == F_INDEX { continue; }
                total += n;
                if total > MOST_HELD { return None; }
                if let std::collections::hash_map::Entry::Vacant(e) = files.entry(file) {
                    e.insert(rstex_kpse::open_private(&file_in(dir, file))?);
                }
                let mut bytes = vec![0u8; n as usize];
                if !platform::read_exact_at(&files[&file], at, &mut bytes) || image_sum(&bytes, 0) != sum { return None; }
                v.push((file, bytes));
            }
            parts.push(v);
        }
        let parts = carried.unwrap_or(parts);
        let old = overlay.iter().map(|o| (o.img, (o.at, o.n))).collect();
        Some(Rejoin {
            tail, parts, old, touched: HashSet::new(), at: 0, pdf_len, new_held: held.clone(), held,
            closed: Vec::new(), new_closed: Vec::new(), bytes: HashMap::new(), seen: Vec::new(), new_seen: Vec::new(),
            failures: 0, past, past_at: 0, moved_pages: None, ahead: false, for_good: false, long: false, looks: 0,
        })
    }

    pub(super) fn records_left(&self) -> &[Rec] { &self.tail[self.at..] }
    pub(super) fn image_runs(&self) -> impl Iterator<Item = (u64, u64)> + '_ { self.tail.iter().flat_map(|r| r.extents.iter()).map(|e| (e.1, e.2)) }

    fn fold(&mut self) {
        let rec = &self.tail[self.at];
        for &(img, at, n) in &rec.extents {
            let mut x = 0;
            while x < n {
                let e = (PAGE as u64).min(n - x);
                self.old.insert((img + x) as usize, (at + x, e as usize));
                self.touched.insert((img + x) as usize);
                x += e;
            }
        }
        if let Some(h) = &rec.held { self.held = Some(h.clone()); }
        self.closed.extend(rec.closed.iter().map(|c| path_norm(&c.0).to_vec()));
        self.seen.extend(rec.seen().cloned());
        let streams = rec.closed.iter().map(|c| (&c.0, c.1)).chain(rec.outs.iter().map(|o| (&o.1, o.2)));
        for (path, id) in streams {
            for (_, b) in self.parts[self.at].iter().filter(|p| p.0 == F_STREAM + id) {
                self.bytes.entry(path_norm(path).to_vec()).or_default().extend_from_slice(b);
            }
        }
        self.at += 1;
    }
}

impl Rec {
    pub(super) fn encode(&self) -> Vec<u8> {
        let mut r = Vec::with_capacity(1 << 12);
        put_u64(&mut r, self.page); put_u64(&mut r, self.kind); put_u64(&mut r, self.log_len);
        put_u64(&mut r, self.obs.len() as u64);
        for o in &self.obs { o.encode(&mut r); }
        put_u64(&mut r, self.date_key as u64);
        put_u64(&mut r, self.inputs.len() as u64);
        for x in &self.inputs {
            put_u64(&mut r, x.slot as u64); put_bytes(&mut r, &x.path);
            put_u64(&mut r, x.pos); put_u64(&mut r, x.obs); put_u64(&mut r, x.hash); put_u64(&mut r, x.rest);
        }
        put_u64(&mut r, self.closed.len() as u64);
        for (path, id, len) in &self.closed { put_bytes(&mut r, path); put_u64(&mut r, *id as u64); put_u64(&mut r, *len); }
        put_u64(&mut r, self.outs.len() as u64);
        for (k, p, id, len, total, waiting) in &self.outs {
            put_u64(&mut r, *k as u64); put_bytes(&mut r, p); put_u64(&mut r, *id as u64);
            put_u64(&mut r, *len); put_u64(&mut r, *total); put_u64(&mut r, *waiting);
        }
        put_u64(&mut r, self.term_len); put_u64(&mut r, self.recorder_len);
        put_u64(&mut r, self.synctex_len); put_u64(&mut r, self.synctex_waiting);
        put_opt(&mut r, self.synctex_name.as_deref()); put_opt(&mut r, self.synctex_text.as_deref());
        put_opt(&mut r, self.synctex_root.as_deref()); put_opt(&mut r, self.pdf.as_deref());
        put_u64(&mut r, self.pdf_len);
        put_u64(&mut r, self.rebased.len() as u64);
        for &(i, h) in &self.rebased { put_u64(&mut r, i); put_u64(&mut r, h); }
        put_u64(&mut r, self.extents.len() as u64);
        for &(x, y, z) in &self.extents { put_u64(&mut r, x); put_u64(&mut r, y); put_u64(&mut r, z); }
        put_opt(&mut r, self.full_name.as_deref());
        put_u64(&mut r, self.sums.len() as u64);
        for s in &self.sums { put_u64(&mut r, *s); }
        put_opt(&mut r, self.held.as_deref());
        put_u64(&mut r, self.slot_reads.len() as u64);
        for i in &self.slot_reads { put_u64(&mut r, *i); }
        r
    }

    fn seen(&self) -> impl Iterator<Item = &Observation> + '_ {
        let first = self.log_len - self.obs.len() as u64;
        self.obs.iter().enumerate().filter(move |(i, _)| !self.slot_reads.contains(&(first + *i as u64))).map(|(_, o)| o)
    }
}

struct View<'a> { base: &'a Base, over: &'a HashMap<usize, (u64, usize)> }

impl View<'_> {
    fn page(&self, at: usize, len: usize, buf: &mut [u8; PAGE]) {
        buf[..len].fill(0);
        if let Some(&(place, n)) = self.over.get(&at) {
            let n = n.min(len);
            buf[..n].copy_from_slice(&self.base.chain.as_slice()[place as usize..place as usize + n]);
            return;
        }
        let k = self.base.spans.partition_point(|s| s.1 <= at);
        for &(a, b, f) in &self.base.spans[k..] {
            if a >= at + len { break; }
            let (x, y) = (a.max(at), b.min(at + len));
            let from = f as usize + (x - a);
            buf[x - at..y - at].copy_from_slice(&self.base.ck.as_slice()[from..from + (y - x)]);
        }
    }

    fn read(&self, at: usize, out: &mut [u8]) {
        let (mut buf, mut done) = ([0u8; PAGE], 0);
        while done < out.len() {
            let p = (at + done) & !(PAGE - 1);
            let off = at + done - p;
            let n = (PAGE - off).min(out.len() - done);
            self.page(p, PAGE, &mut buf);
            out[done..done + n].copy_from_slice(&buf[off..off + n]);
            done += n;
        }
    }

    fn i64_at(&self, at: usize) -> i64 { let mut b = [0u8; 8]; self.read(at, &mut b); i64::from_le_bytes(b) }
    fn i32_at(&self, at: usize) -> i32 { let mut b = [0u8; 4]; self.read(at, &mut b); i32::from_le_bytes(b) }
}

const OBJ: usize = core::mem::size_of::<crate::state::ObjEntry>();
const OBJ_INT2: usize = core::mem::offset_of!(crate::state::ObjEntry, int2);
const OBJ_INT3: usize = core::mem::offset_of!(crate::state::ObjEntry, int3);
const OBJ_INT4: usize = core::mem::offset_of!(crate::state::ObjEntry, int4);

fn obj_tab_range() -> (usize, usize) {
    let a = core::mem::offset_of!(Tex, obj_tab);
    (a, a + core::mem::size_of::<A<crate::state::ObjEntry, { crate::state::OBJ_TAB_CAP }>>())
}

fn pdf_places() -> [usize; 2] { [core::mem::offset_of!(Tex, pdf_gone), core::mem::offset_of!(Tex, pdf_stream_length_offset)] }

fn synctex_counts() -> [(usize, usize); 3] {
    [(core::mem::offset_of!(Tex, v_image.sync.count), 4), (core::mem::offset_of!(Tex, v_image.sync.anchor_at), 8), (core::mem::offset_of!(Tex, v_image.sync.text_base), 8)]
}

fn synctex_node() -> usize { core::mem::offset_of!(Tex, v_image.sync.node) }

fn may_differ(abs: usize) -> bool {
    pdf_places().iter().any(|&p| abs >= p && abs < p + 8)
        || refreshed().iter().chain(synctex_counts().iter()).any(|&(p, n)| abs >= p && abs < p + n)
        || (abs >= synctex_node() && abs < synctex_node() + 4)
}

fn chars_used(t: &Tex) -> (usize, usize) {
    let a = core::mem::offset_of!(Tex, pdf_char_used);
    (a, a + core::mem::size_of_val(&t.pdf_char_used))
}

fn memos(t: &Tex) -> [(usize, usize); 3] {
    [
        (core::mem::offset_of!(Tex, v_pack.subst_memo), core::mem::size_of_val(&t.v_pack.subst_memo)),
        (core::mem::offset_of!(Tex, v_pack.char_ex_memo), core::mem::size_of_val(&t.v_pack.char_ex_memo)),
        (core::mem::offset_of!(Tex, v_pdfout.adv_memo), core::mem::size_of_val(&t.v_pdfout.adv_memo)),
    ]
}

fn refreshed() -> [(usize, usize); 7] {
    [
        (core::mem::offset_of!(Tex, pdf_stream_length), 8), (core::mem::offset_of!(Tex, microseconds), 4),
        (core::mem::offset_of!(Tex, random_seed), 4), (core::mem::offset_of!(Tex, epochseconds), 4),
        (core::mem::offset_of!(Tex, j_random), 4), (core::mem::offset_of!(Tex, randoms), 4 * 55),
        (core::mem::offset_of!(Tex, v_image.ck.resumed), 1),
    ]
}

impl Tex {
    pub fn pages_rejoin_set_restart(&mut self, again: Box<dyn FnOnce(u64, (i64, u64, u64), bool)>) { self.host.checkpoint.page.restart = Some(again); }

    pub fn pages_rejoin_second(&mut self, moved: (i64, u64, u64), before: bool) {
        let p = &mut self.host.checkpoint.page;
        p.no_rejoin = !before;
        p.hopped = true;
        p.moved = Moved { by: moved.0, from: moved.1, common: moved.2 };
    }

    pub(super) fn pages_rejoin_wanted(&self) -> bool {
        let p = &self.host.checkpoint.page;
        !p.no_rejoin && p.restart.is_some() && !self.host.world.done_once
            && platform::env_var(b"RSTEX_NO_REJOIN").is_none() && platform::env_var(b"RSTEX_RESUME").is_none()
    }

    pub(super) fn pages_rejoin_try(&mut self) {
        let Some(mut rj) = self.host.checkpoint.page.rejoin.take() else { return };
        let Some(mut w) = self.host.checkpoint.page.writer.take() else { return };
        let Some(mine) = rec_decode(&w.last_record, &[], &[]) else { self.host.checkpoint.page.writer = Some(w); return; };
        if let Some(h) = &mine.held { rj.new_held = Some(h.clone()); }
        rj.new_closed.extend(mine.closed.iter().map(|c| path_norm(&c.0).to_vec()));
        rj.new_seen.extend(mine.seen().cloned());
        while rj.at < rj.tail.len() && (rj.tail[rj.at].page < mine.page || (rj.tail[rj.at].page == mine.page && rj.tail[rj.at].kind == AT_FETCH && mine.kind == AT_SWITCH)) {
            rj.fold();
        }
        if rj.at >= rj.tail.len() {
            w.given_up(&rj);
            self.host.checkpoint.page.writer = Some(w);
            self.checkpoint_say("pages: rejoin: no record of the last run is left");
            self.pages_rejoin_note(false);
            return;
        }
        if rj.tail[rj.at].page != mine.page || rj.tail[rj.at].kind != mine.kind || mine.kind == AT_END {
            self.host.checkpoint.page.writer = Some(w);
            self.host.checkpoint.page.rejoin = Some(rj);
            return;
        }
        if rj.tail.last().is_some_and(|last| last.page < mine.page + LEAST_LEFT) {
            w.given_up(&rj);
            self.host.checkpoint.page.writer = Some(w);
            self.checkpoint_say("pages: rejoin: the document is nearly at its end");
            return;
        }
        let j = rj.at;
        rj.fold();
        let same = self.pages_rejoin_same(&mut rj, &mut w, j, &mine);
        if let Err((_, true)) = &same {
            self.checkpoint_say("pages: rejoin: kpathsea has read something the recorder would not then show");
            self.host.checkpoint.page.writer = Some(w);
            self.pages_rejoin_restart(Moved::default(), false);
            return;
        }
        match same {
            Ok(moved) => {
                let ahead = rj.ahead;
                let n = self.pages_rejoin_emit(&mut rj, &mut w, j, &mine, moved);
                let m = if ahead {
                    format!("pages: rejoin at page {}, before what changed: the job goes on from the last of {} later records that holds", mine.page, n)
                } else {
                    format!("pages: rejoin at page {}: {} of {} later records hold, the PDF's places moved by {}", mine.page, n, rj.tail.len() - j - 1, moved.by)
                };
                self.checkpoint_say(&m);
                self.host.checkpoint.page.writer = Some(w);
                if !ahead { self.pages_rejoin_note(true); }
                self.pages_rejoin_restart(moved, ahead);
            }
            Err((why, _)) => {
                self.checkpoint_say(&format!("pages: rejoin: not at page {}: {}", mine.page, why));
                rj.failures += (rj.past && rj.long) as u32;
                rj.looks += (rj.past && !rj.long) as u32;
                self.host.checkpoint.page.writer = Some(w);
                let most = if self.host.checkpoint.page.dense { MOST_FAILURES } else { MOST_FAILURES_AT_FIRST };
                if rj.failures < most && rj.looks < MOST_LOOKS && rj.at < rj.tail.len() && !rj.for_good {
                    self.host.checkpoint.page.rejoin = Some(rj);
                } else if let Some(w) = &mut self.host.checkpoint.page.writer {
                    w.given_up(&rj);
                    self.pages_rejoin_note(false);
                }
            }
        }
    }

    fn pages_rejoin_same(&mut self, rj: &mut Rejoin, w: &mut PageWriter, j: usize, mine: &Rec) -> Result<Moved, (String, bool)> {
        rj.moved_pages = None; rj.ahead = false; rj.long = false;
        if platform::env_var(b"RSTEX_REJOIN_FORCE").is_none() {
            self.pages_rejoin_same_state(rj, w, j, mine).map_err(|why| (why, false))?;
        }
        let old = &rj.tail[j];
        let moved = Moved { by: mine.pdf_len as i64 - old.pdf_len as i64, from: old.pdf_len, common: rj.pdf_len };
        if rj.ahead {
            return if moved.by != 0 || self.pages_rejoin_reach(rj, j) < mine.page + LEAST_AHEAD {
                Err(("what is left of a file".to_string(), false))
            } else { Ok(moved) };
        }
        let holds = self.pages_rejoin_world(rj, w, j);
        let recorded = rstex_kpse::take_recorded();
        let stuck = !recorded.is_empty() && !rstex_kpse::forget_recorded(&recorded) && self.host.world.recorder_enabled;
        holds.map(|()| moved).map_err(|why| (why, stuck))
    }

    fn pages_rejoin_reach(&self, rj: &Rejoin, j: usize) -> u64 {
        let mut at: Vec<(i32, u64)> = rj.tail[j].inputs.iter().map(|x| (x.slot, x.pos)).collect();
        let mut reach = rj.tail[j].page;
        for rec in &rj.tail[j + 1..] {
            if rec.inputs.len() != at.len() { break; }
            for (x, from) in rec.inputs.iter().zip(at.iter_mut()) {
                let holds = match self.host.files.get(x.slot as usize) {
                    Some(Slot::In(f)) if x.slot == from.0 && f.path == x.path && from.1 <= x.pos && x.pos as usize <= f.data.len() => {
                        xxh64(&f.data[from.1 as usize..x.pos as usize], 0) == x.hash && crate::checkpoint::prefix_ends_a_line(&f.data, x.pos as usize)
                    }
                    _ => false,
                };
                if !holds { return reach; }
                from.1 = x.pos;
            }
            reach = rec.page;
        }
        reach
    }

    fn pages_rejoin_dead(&self) -> [(usize, usize); 4] {
        let (op_fill, os_fill) = if self.pdf_os_mode { (self.pdf_op_ptr, self.pdf_ptr) } else { (self.pdf_ptr, self.pdf_os_ptr) };
        let entries = if self.pdf_os_cur_objnum == 0 { 0 } else { self.pdf_os_objidx as usize + 1 };
        let (op, os) = (core::mem::offset_of!(Tex, pdf_op_buf), core::mem::offset_of!(Tex, pdf_os_buf));
        let (num, off, n) = (core::mem::offset_of!(Tex, pdf_os_objnum), core::mem::offset_of!(Tex, pdf_os_objoff), crate::consts::PDF_OS_MAX_OBJS as usize + 1);
        [
            (op + op_fill.max(0) as usize, op + crate::consts::PDF_OP_BUF_SIZE as usize + 1),
            (os + os_fill.max(0) as usize, os + crate::state::PDF_OS_BUF_CAP),
            (num + 4 * entries.min(n), num + 4 * n),
            (off + 4 * entries.min(n), off + 4 * n),
        ]
    }

    fn pages_rejoin_same_state(&mut self, rj: &mut Rejoin, w: &mut PageWriter, j: usize, mine: &Rec) -> Result<(), String> {
        let _p = crate::prof_scope!("rejoin: the state compared");
        let old = &rj.tail[j];
        if mine.date_key != old.date_key || mine.full_name != old.full_name || mine.pdf != old.pdf { return Err("the date, a name or the PDF".to_string()); }
        if mine.inputs.len() != old.inputs.len() || mine.inputs.iter().zip(&old.inputs).any(|(a, b)| a.slot != b.slot || a.path != b.path) { return Err("the files open".to_string()); }
        let ahead = mine.inputs.iter().zip(&old.inputs).any(|(a, b)| a.rest != b.rest);
        if ahead && (self.host.checkpoint.page.hopped || mine.inputs.iter().zip(&old.inputs).any(|(a, b)| a.pos != b.pos)) { return Err("what is left of a file".to_string()); }
        if !rj.past && !ahead { rj.past = true; rj.past_at = mine.page as i32; }
        if mine.outs.len() != old.outs.len() || mine.outs.iter().zip(&old.outs).any(|(a, b)| a.0 != b.0 || a.1 != b.1 || (a.0 != LOG_FILE && (a.4 != b.4 || a.5 != b.5))) {
            return Err("the streams open, or how long one is".to_string());
        }
        if mine.synctex_name != old.synctex_name || mine.synctex_text != old.synctex_text || mine.synctex_root != old.synctex_root { return Err("SyncTeX's file".to_string()); }
        let on_disk = |r: &Rec| r.synctex_len.checked_sub(r.synctex_waiting);
        if on_disk(mine) != on_disk(old) || on_disk(mine).is_none() || rj.tail[j..].iter().any(|r| on_disk(r) != on_disk(old)) { return Err("SyncTeX's file on the disk".to_string()); }
        if rj.new_held != rj.held { return Err("what the native path holds".to_string()); }
        if rj.new_closed != rj.closed { return Err("the files written and closed".to_string()); }
        let same = |a: &Observation, b: &Observation| match (a, b) {
            (Observation::Read { path, hash, prefix, .. }, Observation::Read { path: p, hash: h, prefix: x, .. }) => path == p && hash == h && prefix == x,
            _ => a == b,
        };
        if rj.new_seen.len() != rj.seen.len() || !rj.new_seen.iter().zip(&rj.seen).all(|(a, b)| same(a, b)) { return Err("what the two runs saw of the world".to_string()); }
        let by = mine.pdf_len as i64 - old.pdf_len as i64;
        if mine.pdf_len < rj.pdf_len || old.pdf_len < rj.pdf_len { return Err("the PDF is shorter than at the record".to_string()); }
        let view = View { base: &w.base, over: &rj.old };
        for (place, now) in [
            (core::mem::offset_of!(Tex, pdf_os_cur_objnum), self.pdf_os_cur_objnum), (core::mem::offset_of!(Tex, pdf_os_objidx), self.pdf_os_objidx),
            (core::mem::offset_of!(Tex, pdf_ptr), self.pdf_ptr), (core::mem::offset_of!(Tex, pdf_os_ptr), self.pdf_os_ptr), (core::mem::offset_of!(Tex, pdf_op_ptr), self.pdf_op_ptr),
        ] {
            if view.i32_at(place) != now { return Err("an object stream of the PDF that is still open".to_string()); }
        }
        let mut pages: Vec<usize> = w.new_pages.iter().copied().chain(rj.touched.iter().copied()).collect();
        pages.sort_unstable(); pages.dedup();
        let (limit, (obj_a, obj_b), places, used) = (core::mem::offset_of!(Tex, host), obj_tab_range(), pdf_places(), chars_used(self));
        let (mut was, mut entries, mem_at) = ([0u8; PAGE], Vec::new(), core::mem::offset_of!(Tex, mem));
        let (hi_a, hi_b) = (mem_at + 8 * self.hi_mem_min as usize, mem_at + 8 * (self.mem_end as usize + 1));
        let (mut cells, dead) = (HashSet::new(), self.pages_rejoin_dead());
        let (mut differs, mut moved_pages): (Option<String>, Option<iso::OldPages>) = (None, None);
        'pages: for &at in &pages {
            let len = PAGE.min(limit - at);
            let now = image_bytes(self, at, len);
            view.page(at, len, &mut was);
            if now == &was[..len] { continue; }
            for i in (0..len).filter(|&i| now[i] != was[i]) {
                let abs = at + i;
                if abs >= obj_a && abs < obj_b {
                    let (e, f) = ((abs - obj_a) / OBJ, (abs - obj_a) % OBJ);
                    if !(OBJ_INT2..OBJ_INT2 + 8).contains(&f) { differs = Some(format!("the image, in object {e}")); break 'pages; }
                    if entries.last() != Some(&e) { entries.push(e); }
                } else if may_differ(abs) || (abs >= used.0 && abs < used.1 && now[i] | was[i] == now[i]) || dead.iter().any(|&(a, b)| abs >= a && abs < b) {
                } else if abs >= hi_a && abs < hi_b && (abs - mem_at) % 8 >= 4 {
                    cells.insert(((abs - mem_at) / 8) as i32);
                } else {
                    let sec = POD_SECTIONS.iter().rev().find(|s| s.offset <= abs);
                    differs = Some(format!("the image, in {} at {}", sec.map_or("?", |s| s.name), abs - sec.map_or(0, |s| s.offset)));
                    break 'pages;
                }
            }
        }
        if let (Some(_), true) = (&differs, ahead) { return Err("what is left of a file".to_string()); }
        if let Some(why) = differs {
            let mut other = iso::OldPages::new(limit);
            for &at in &pages {
                let len = PAGE.min(limit - at);
                view.page(at, len, &mut was);
                if image_bytes(self, at, len) != &was[..len] { other.put(at, &was[..len]); }
            }
            let unused: Vec<(usize, usize)> = POD_SECTIONS.iter().filter(|s| !matches!(s.name, "prefix" | "mem_lo" | "mem_hi"))
                .flat_map(|s| { let (a, b) = (s.live)(self); [(s.offset, s.offset + a * s.elem_size), (s.offset + b.max(a) * s.elem_size, s.offset + s.cap * s.elem_size)] })
                .filter(|r| r.0 < r.1).collect();
            let memos = memos(self);
            let passed = |abs: usize| may_differ(abs) || (abs >= obj_a && abs < obj_b) || (abs >= used.0 && abs < used.1)
                || dead.iter().chain(unused.iter()).any(|&(a, b)| abs >= a && abs < b) || memos.iter().any(|&(p, n)| abs >= p && abs < p + n);
            let _p = crate::prof_scope!("rejoin: nodes and lists paired");
            let found = match self.pages_iso(Some(&other), Some(&passed)) {
                Ok(found) => found,
                Err((e, for_good, long)) => { rj.for_good = for_good; rj.long = long; return Err(format!("{why}; and with nodes and lists paired, {e}")); }
            };
            let (toks_a, toks_b) = (core::mem::offset_of!(Tex, toks), core::mem::offset_of!(Tex, toks) + 4 * crate::state::TOKS_CAP);
            let (mem_a, mem_b) = (mem_at, mem_at + 8 * crate::state::MEM_CAP);
            entries.clear(); cells.clear();
            let (mut left, mut aux) = (Vec::new(), Vec::new());
            for at in other.places() {
                let len = PAGE.min(limit - at);
                let (now, was) = (image_bytes(self, at, len), other.page(at).unwrap_or(&[]));
                for i in (0..len).filter(|&i| now[i] != was[i]) {
                    let abs = at + i;
                    if (abs >= mem_a && abs < mem_b) || (abs >= toks_a && abs < toks_b) || found.typed.contains(&(abs & !3))
                        || found.dead.iter().any(|&(a, b)| abs >= a && abs < b) || unused.iter().any(|&(a, b)| abs >= a && abs < b)
                    {
                    } else if abs >= obj_a && abs < obj_b {
                        let (e, f) = ((abs - obj_a) / OBJ, (abs - obj_a) % OBJ);
                        if (OBJ_INT4..OBJ_INT4 + 4).contains(&f) {
                            if aux.last() != Some(&e) { aux.push(e); }
                        } else if !(OBJ_INT2..OBJ_INT2 + 8).contains(&f) {
                            return Err(format!("{why}; and with nodes and lists paired, in object {e}"));
                        } else if entries.last() != Some(&e) { entries.push(e); }
                    } else if may_differ(abs) || dead.iter().any(|&(a, b)| abs >= a && abs < b) || memos.iter().any(|&(p, n)| abs >= p && abs < p + n)
                        || (abs >= used.0 && abs < used.1 && now[i] | was[i] == now[i])
                    {
                    } else if !left.contains(&(abs & !3)) { left.push(abs & !3); }
                }
            }
            for &e in &aux {
                let at = obj_a + e * OBJ;
                let (a, b) = (self.obj_tab[e as i32], (view.i64_at(at + OBJ_INT2), view.i32_at(at + OBJ_INT4)));
                if a.int4 == 0 || b.1 == 0 || a.int2 < 0 || b.0 < 0 { return Err(format!("{why}; and with nodes and lists paired, in what object {e} points to")); }
            }
            if !left.is_empty() {
                let mut m = format!("{why}; and with nodes and lists paired, in");
                for abs in left.iter().take(16) {
                    let sec = POD_SECTIONS.iter().rev().find(|s| s.offset <= *abs);
                    m.push_str(&format!(" {} at {},", sec.map_or("?", |s| s.name), abs - sec.map_or(0, |s| s.offset)));
                }
                m.pop();
                return Err(m);
            }
            self.checkpoint_say(&format!("pages: rejoin: at page {} {} nodes and token lists lie elsewhere than in the last run, and all else is the same", mine.page, found.seen.3));
            moved_pages = Some(other);
        }
        for &e in &entries {
            let at = obj_a + e * OBJ;
            let (a, b) = (self.obj_tab[e as i32].int2, view.i64_at(at + OBJ_INT2));
            if self.obj_tab[e as i32].int3 != -1 || view.i32_at(at + OBJ_INT3) != -1 || a < rj.pdf_len as i64 || b < rj.pdf_len as i64 {
                return Err(format!("the image, in the offset of object {e}"));
            }
        }
        if (self.v_image.sync.node == NULL) != (view.i32_at(synctex_node()) == NULL) || self.v_image.sync.kern_pending {
            return Err("the image, in SyncTeX's last node".to_string());
        }
        if self.pdf_gone - view.i64_at(places[0]) != by { return Err("the image, in pdf_gone".to_string()); }
        if !cells.is_empty() {
            let (mut p, mut steps) = (self.avail, 0);
            while p != NULL && !cells.is_empty() && steps <= self.mem_end { cells.remove(&p); p = self.link(p); steps += 1; }
            if let Some(p) = cells.iter().next() { return Err(format!("the image, in the one-word node {p}, which is in use")); }
        }
        rj.moved_pages = moved_pages;
        rj.ahead = ahead;
        Ok(())
    }

    fn pages_rejoin_world(&mut self, rj: &Rejoin, w: &PageWriter, j: usize) -> Result<(), String> {
        let _p = crate::prof_scope!("rejoin: the world asked");
        let empty = Vec::new();
        let same_bytes = |path: &[u8]| rj.bytes.get(path_norm(path)).unwrap_or(&empty) == w.new_bytes.get(path_norm(path)).unwrap_or(&empty);
        let (_, d, m, y) = self.date_and_time();
        let today = y * 10000 + m * 100 + d;
        let mut own: HashSet<Vec<u8>> = self.host.world.written.iter().map(|p| path_norm(p).to_vec()).collect();
        let recorder = self.host.world.recorder_enabled;
        let _ = rstex_kpse::take_recorded();
        let mut holds = Ok(());
        'tail: for rec in &rj.tail[j + 1..] {
            if rec.date_key != 0 && rec.date_key != today { holds = Err("a later record read another day's date".to_string()); break; }
            for o in &rec.obs {
                let same = match o {
                    Observation::Output { path } => { own.insert(path_norm(path).to_vec()); true }
                    Observation::Lookup { name, format, must_exist, found } => crate::checkpoint::told_find(name, *format, *must_exist, recorder) == *found,
                    Observation::Env { name, value, cnf } => (if *cnf { rstex_kpse::var_value(name) } else { platform::env_var(name) }) == *value,
                    Observation::Stat { path, stat, size_only } => if own.contains(path_norm(path)) {
                        *size_only && same_bytes(path)
                    } else {
                        let now = crate::checkpoint::told_stat(path);
                        if *size_only { now.as_ref().map(|s| s.size) == stat.as_ref().map(|s| s.size) } else { now == *stat }
                    },
                    Observation::Read { path, stat, hash, kind, .. } => if own.contains(path_norm(path)) { same_bytes(path) } else { read_answer(path, stat, *hash, *kind).0 },
                };
                if !same { holds = Err("a later record saw something that is not so now".to_string()); break 'tail; }
            }
        }
        holds
    }

    fn pages_rejoin_emit(&mut self, rj: &mut Rejoin, w: &mut PageWriter, j: usize, mine: &Rec, moved: Moved) -> usize {
        let _p = crate::prof_scope!("rejoin: later records written");
        let old_j = &rj.tail[j];
        let obs_by = mine.log_len as i64 - old_j.log_len as i64;
        let files: Vec<(u64, u64, i64)> = old_j.inputs.iter().zip(&mine.inputs).map(|(a, b)| (a.obs, b.obs, b.pos as i64 - a.pos as i64)).collect();
        let (old_log, sync_by) = (old_j.log_len, mine.synctex_len as i64 - old_j.synctex_len as i64);
        let log_total = |r: &Rec| r.outs.iter().find(|o| o.0 == LOG_FILE).map_or(0, |o| o.4 as i64);
        let log_by = log_total(mine) - log_total(old_j);
        let at_j = rj.old.clone();
        let reach = if rj.ahead { self.pages_rejoin_reach(rj, j) } else { 0 };
        let ((obj_a, obj_b), places, counts, used) = (obj_tab_range(), pdf_places(), synctex_counts(), chars_used(self));
        const { assert!(OBJ % 8 == 0 && OBJ_INT2 % 8 == 0) };
        assert!(obj_a % 8 == 0 && places.iter().all(|p| p % 8 == 0));
        let mut done = 0;
        let last = if rj.ahead { rj.tail.iter().rposition(|r| r.page <= reach).unwrap_or(j) } else { rj.tail.len() - 1 };
        for k in j + 1..=last {
            let buf = match w.buf.take() {
                Some(b) => b,
                None => match w.back.recv() { Ok((b, true)) => b, _ => return done },
            };
            let mut out = Outgoing { buf, len: 0, full: false };
            let mut parts: Vec<(u32, usize, usize)> = Vec::with_capacity(8);
            let mut held = core::mem::take(&mut rj.parts[k]);
            let mut take = |file: u32| held.iter().position(|p| p.0 == file).map(|i| held.swap_remove(i).1).unwrap_or_default();
            let old = &rj.tail[k];
            let (mut inputs, mut fits) = (Vec::with_capacity(old.inputs.len()), true);
            for x in &old.inputs {
                let (obs, by) = match files.iter().find(|f| f.0 == x.obs) {
                    Some(f) => (f.1, f.2),
                    None if x.obs >= old_log => ((x.obs as i64 + obs_by) as u64, 0),
                    None => { fits = false; break; }
                };
                let rest = match self.host.files.get(x.slot as usize) {
                    Some(Slot::In(f)) if old.page <= reach && f.path == x.path && x.pos as usize <= f.data.len() => super::rest_hash(&f.data[x.pos as usize..]),
                    _ => x.rest,
                };
                inputs.push(Input { slot: x.slot, path: x.path.clone(), pos: (x.pos as i64 + by) as u64, obs, hash: x.hash, rest });
            }
            if !fits { w.buf = Some(out.buf); return done; }
            let mut closed = Vec::with_capacity(old.closed.len());
            for (path, id, _) in &old.closed {
                let bytes = take(F_STREAM + *id);
                let (id, len) = w.stream_add(path_norm(path), bytes.len() as u64, true);
                parts.push((F_STREAM + id, out.len, bytes.len()));
                out.push(&bytes);
                closed.push((path.clone(), id, len));
            }
            let mut outs = Vec::with_capacity(old.outs.len());
            for (slot, path, id, _, total, waiting) in &old.outs {
                let bytes = take(F_STREAM + *id);
                let (id, len) = w.stream_add(path_norm(path), bytes.len() as u64, false);
                if !bytes.is_empty() { parts.push((F_STREAM + id, out.len, bytes.len())); out.push(&bytes); }
                let (total, waiting) = if *slot == LOG_FILE && log_by != 0 {
                    let now = (*total as i64 + log_by) as u64;
                    (now, crate::checkpoint::log_waiting(*total as usize, *waiting as usize, now as usize) as u64)
                } else { (*total, *waiting) };
                outs.push((*slot, path.clone(), id, len, total, waiting));
            }
            for (file, len) in [(F_TERM, &mut w.term_len), (F_RECORDER, &mut w.recorder_len), (F_SYNCTEX, &mut w.synctex_len)] {
                let bytes = take(file);
                *len += bytes.len() as u64;
                if !bytes.is_empty() { parts.push((file, out.len, bytes.len())); out.push(&bytes); }
            }
            let bytes = take(F_PDF);
            let pdf_len = (old.pdf_len as i64 + moved.by) as u64;
            if w.pdf_sent + bytes.len() as u64 != pdf_len || w.synctex_len as i64 != old.synctex_len as i64 + sync_by {
                w.buf = Some(out.buf); return done;
            }
            if !bytes.is_empty() { parts.push((F_PDF, out.len, bytes.len())); out.push(&bytes); }
            let (mut image, streams_end, mut extents) = (Vec::new(), out.len, Vec::<(u64, u64, u64)>::new());
            let (mut sums, mut sum_at, mut page) = (Vec::with_capacity(old.page_sums.len() * 8), 0, [0u8; PAGE]);
            for &(img, place, n) in &old.extents {
                let mut x = 0;
                while x < n {
                    let e = (PAGE as u64).min(n - x) as usize;
                    let (at, was_at) = ((img + x) as usize, place + x);
                    let mut sum = old.page_sums.get(sum_at).copied().unwrap_or(0);
                    sum_at += 1;
                    let mut put_at = was_at;
                    let in_obj = at < obj_b && at + e > obj_a;
                    let in_places = places.iter().any(|&p| p < at + e && p + 8 > at) || counts.iter().any(|&(p, n)| p < at + e && p + n > at) || (used.0 < at + e && used.1 > at);
                    if in_obj || in_places {
                        page[..e].copy_from_slice(&w.base.chain.as_slice()[was_at as usize..was_at as usize + e]);
                        let before = page;
                        let (j_view, k_view) = (View { base: &w.base, over: &at_j }, View { base: &w.base, over: &rj.old });
                        let mut at_rejoin = [0u8; PAGE];
                        j_view.page(at, e, &mut at_rejoin);
                        let mut field = |p: usize, in_stream: Option<usize>, page: &mut [u8; PAGE]| {
                            let v_k = i64::from_le_bytes(before[p - at..p - at + 8].try_into().unwrap());
                            let v_j = i64::from_le_bytes(at_rejoin[p - at..p - at + 8].try_into().unwrap());
                            let v = if v_k == v_j {
                                i64::from_le_bytes(image_bytes(self, p, 8).try_into().unwrap())
                            } else if in_stream.is_some_and(|q| {
                                let mut b = [0u8; 4];
                                for (i, c) in b.iter_mut().enumerate() {
                                    let q = q + i;
                                    *c = if q >= at && q < at + e { before[q - at] } else { k_byte(&k_view, old, &w.base, q) };
                                }
                                i32::from_le_bytes(b) != -1
                            }) || v_k < moved.from as i64 { v_k } else { v_k + moved.by };
                            page[p - at..p - at + 8].copy_from_slice(&v.to_le_bytes());
                        };
                        if in_obj {
                            let (first, last) = ((at.max(obj_a) - obj_a) / OBJ, ((at + e).min(obj_b) - 1 - obj_a) / OBJ);
                            for entry in first..=last {
                                let p = obj_a + entry * OBJ;
                                if p + OBJ_INT2 >= at && p + OBJ_INT2 + 8 <= at + e { field(p + OBJ_INT2, Some(p + OBJ_INT3), &mut page); }
                            }
                        }
                        for &p in &places { if p >= at && p + 8 <= at + e { field(p, None, &mut page); } }
                        for p in at.max(used.0)..(at + e).min(used.1) { page[p - at] |= image_bytes(self, p, 1)[0]; }
                        for &(p, n) in counts.iter().filter(|c| c.0 >= at && c.0 + c.1 <= at + e) {
                            let number = |b: &[u8]| if n == 4 { i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as i64 } else { i64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]) };
                            let (v_k, now, v_j) = (number(&before[p - at..]), number(image_bytes(self, p, n)), number(&at_rejoin[p - at..]));
                            let v = if v_k == v_j { now } else { v_k + (now - v_j) };
                            page[p - at..p - at + n].copy_from_slice(&v.to_le_bytes()[..n]);
                        }
                        if page[..e] != before[..e] {
                            put_at = w.slot();
                            image.push((out.len, e, put_at));
                            out.push(&page[..e]);
                            sum = image_sum(&page[..e], 0);
                        }
                    }
                    put_u64(&mut sums, sum);
                    match extents.last_mut() {
                        Some(l) if l.0 + l.2 == at as u64 && l.1 + l.2 == put_at => l.2 += e as u64,
                        _ => extents.push((at as u64, put_at, e as u64)),
                    }
                    x += e as u64;
                }
            }
            if let Some(other) = rj.moved_pages.take() {
                let limit = core::mem::offset_of!(Tex, host);
                let has: HashSet<usize> = extents.iter().flat_map(|&(at, _, n)| (at as usize..(at + n) as usize).step_by(PAGE)).collect();
                for at in other.places().filter(|at| !has.contains(at)) {
                    let e = PAGE.min(limit - at);
                    page[..e].copy_from_slice(&other.page(at).unwrap_or(&[0; PAGE])[..e]);
                    let mut fields: Vec<usize> = places.iter().copied().filter(|&p| p >= at && p + 8 <= at + e).collect();
                    if at < obj_b && at + e > obj_a {
                        let (first, last) = ((at.max(obj_a) - obj_a) / OBJ, ((at + e).min(obj_b) - 1 - obj_a) / OBJ);
                        fields.extend((first..=last).map(|entry| obj_a + entry * OBJ + OBJ_INT2).filter(|&p| p >= at && p + 8 <= at + e));
                    }
                    for p in fields { page[p - at..p - at + 8].copy_from_slice(image_bytes(self, p, 8)); }
                    for &(p, n) in counts.iter().filter(|c| c.0 >= at && c.0 + c.1 <= at + e) { page[p - at..p - at + n].copy_from_slice(image_bytes(self, p, n)); }
                    for p in at.max(used.0)..(at + e).min(used.1) { page[p - at] |= image_bytes(self, p, 1)[0]; }
                    let put_at = w.slot();
                    image.push((out.len, e, put_at));
                    out.push(&page[..e]);
                    put_u64(&mut sums, image_sum(&page[..e], 0));
                    extents.push((at as u64, put_at, e as u64));
                }
            }
            w.pdf_sent = pdf_len;
            let rec = Rec {
                index_end: 0, page: old.page, kind: old.kind, log_len: (old.log_len as i64 + obs_by) as u64,
                obs: old.obs.clone(), date_key: old.date_key, inputs, closed, outs,
                term_len: w.term_len, recorder_len: w.recorder_len, synctex_len: w.synctex_len,
                synctex_waiting: (old.synctex_waiting as i64 + sync_by) as u64,
                synctex_name: old.synctex_name.clone(), synctex_text: old.synctex_text.clone(), synctex_root: old.synctex_root.clone(),
                pdf: old.pdf.clone(), pdf_len, rebased: Vec::new(), extents, full_name: old.full_name.clone(),
                sums: Vec::new(), parts: Vec::new(), page_sums: Vec::new(), held: old.held.clone(),
                slot_reads: old.slot_reads.iter().map(|&i| (i as i64 + obs_by) as u64).collect(),
            };
            let r = rec.encode();
            if out.full { w.buf = Some(out.buf); return done; }
            w.size += streams_end as u64 + r.len() as u64;
            if let Some(tx) = &w.tx { let _ = tx.send(Job { buf: out.buf, parts, record: r, image, page_sums: Some(sums) }); }
            w.records += 1; done += 1; rj.at = k; rj.fold();
        }
        if rj.ahead && done == last - j {
            if let Some(dir) = self.host.checkpoint.page.dir.clone() {
                let (tail, parts) = (rj.tail.split_off(last + 1), rj.parts.split_off(last + 1));
                *CARRIED.lock().unwrap_or_else(|e| e.into_inner()) = Some((dir, tail, parts));
            }
        }
        done
    }

    pub(super) fn pages_rejoin_note(&mut self, came: bool) {
        let Some(dir) = self.host.checkpoint.page.dir.clone() else { return };
        let path = platform::path_from_bytes(&[&dir[..], REJOINED_FILE].concat());
        if came { let _ = rstex_kpse::open_private_to_update(&path); }
        else if self.host.checkpoint.page.dense { let _ = std::fs::remove_file(path); }
    }

    fn pages_rejoin_restart(&mut self, moved: Moved, before: bool) {
        let Some(again) = self.host.checkpoint.page.restart.take() else { return };
        let _p = crate::prof_scope!("rejoin: the chain settled");
        self.host.term_flush();
        self.host.checkpoint.join();
        self.host.checkpoint.page_lock_off();
        self.host.world.restore_kept_outputs();
        crate::checkpoint::told_again();
        let written = self.host.world.term_written;
        again(written, (moved.by, moved.from, moved.common), before);
    }
}

fn k_byte(before: &View, rec: &Rec, base: &Base, q: usize) -> u8 {
    let p = q & !(PAGE - 1);
    for &(img, place, n) in &rec.extents {
        if (img as usize) <= q && q < (img + n) as usize { return base.chain.as_slice()[(place + (q as u64 - img)) as usize]; }
    }
    let mut buf = [0u8; PAGE];
    before.page(p, PAGE, &mut buf);
    buf[q - p]
}

impl PageWriter {
    pub(super) fn given_up(&mut self, rj: &Rejoin) {
        self.tracking = false;
        self.new_pages = Vec::new();
        self.new_bytes = HashMap::new();
        self.last_record = Vec::new();
        self.give_back(rj.image_runs());
    }
}
