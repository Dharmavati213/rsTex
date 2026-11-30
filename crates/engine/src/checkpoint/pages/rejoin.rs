//! A rejoin, DESIGN.md section 7.  A run that resumed from a record because a file changed past it runs the pages the change is on, and some pages later it is again in a state that the last run was in
//! at one of its records: the same image, but for the places of things in the PDF, and the same files as far as they are still to be read.  What the last run did from that record on is then what this run
//! would do, so the last run's later records hold for this run too, with those places moved.  They are written to the chain again as such, and the job runs again in this process, from the chain's last record.
//!
//! **What has to be the same** for the record of the last run and this run at the same page boundary:
//! - the image, in every byte that either has written since the record this run resumed from, apart from what a restore refreshes (the clock's fields, `resumed`) and from byte offsets into the PDF, which are
//!   `pdf_gone`, `pdf_stream_length_offset` and the offset of an object that is not in an object stream, and which may only differ past what the two runs have of the PDF in common;
//! - what a record says of the host: the files open, each with the same bytes left to read, by a hash that every record holds for that; the streams open, each as long and with as much waiting; SyncTeX's file;
//!   the PDF's name; `native_held`; the files written and closed since;
//! - not the `info` half of a one-word node that is free.  `get_avail` hands such a node out with that half as its last life left it, and nothing reads it before it is set: each caller sets it, or makes
//!   the node the head of a list, whose `info` nothing asks for.  The feature `stale_audit` holds that against the test suites: with it `get_avail` leaves a mark there, and a read of the mark ends the run.
//!   What the last life left is the text of the page that was edited, so without this a letter put right could not rejoin until the node had been used again, which for one deep in the list is never;
//! - not what the PDF's two buffers and the table of the object stream under way hold past where they are filled to: each byte and entry there is written before it is read;
//! - not `pdf_stream_length` and `pdf_last_byte`, which nothing reads outside a stream before `pdf_begin_stream` has set them, and which are left as the last stream settled had them, so by where records were taken;
//! - what each run saw of the world since the record they have in common, entry by entry, but for the files that TeX itself read through a slot.  All that TeX makes of such a file is in the image; what the
//!   rest of the program reads may wait in Host, as a picture does from `\\pdfximage` to the page it is on;
//! - the world, for everything the last run observed from that record on: each lookup, variable, stat and read of its later records is asked again, as `pages_look` asks them.
//!
//! **Why the places may differ.**  Nothing TeX can see depends on where in the file an object begins: `pdf_offset` is read to set an object's offset, to take the length of a stream as a difference, and to write
//! the cross-reference table, and the table is written after the last record, by the run itself, from the offsets as they then are.  So the later records hold with each offset that the last run set after the
//! record moved by the difference of the two files' lengths there, and each offset it did not set as this run has it.
//!
//! A record that cannot be shown to be the same is passed by, and the run goes on as it would have.  `RSTEX_NO_REJOIN` turns this off, and `RSTEX_REJOIN_FORCE` takes a record without looking at the
//! state, for `tests/corpus/snapshot/pages.py rejoin`, which has to see that such a run differs.

use super::*;
use std::collections::HashSet;

/// How the PDF that the last run left lies to the one the chain describes after a rejoin: what lay at `from` or after is `by` further on, and what lay before `common` is where it was.
#[derive(Default, Clone, Copy)]
pub(super) struct Moved {
    pub by: i64,
    pub from: u64,
    pub common: u64,
}

/// After so many records of the last run that were not this run's state, no more are looked at: fewer in a run that has no word of an earlier rejoin.
const MOST_FAILURES: u32 = 6;
const MOST_FAILURES_AT_FIRST: u32 = 3;
/// A run that has word of an earlier rejoin takes a record at each page for so many pages past the record it resumed from, or past the first record that its files are the last run's again.
pub(super) const DENSE_PAGES: i32 = 8;
/// What the later records added to the streams is held in memory while the run goes on: no more than this.
const MOST_HELD: u64 = 256 << 20;

/// The records of the last run past the one this run resumed from.
pub(super) struct Rejoin {
    tail: Vec<Rec>,
    /// What each of them added to the files of the chain other than the image: `(file, bytes)`.
    parts: Vec<Vec<(u32, Vec<u8>)>>,
    /// The last run's version of each page of the image that any record had, as of the last record folded in: where it is in the chain's image file, and how long.
    old: HashMap<usize, (u64, usize)>,
    /// The pages that the records folded in from `tail` hold.
    touched: HashSet<usize>,
    /// `tail[..at]` are folded in.
    at: usize,
    /// How long the PDF was at the record this run resumed from: the two runs have that much of it in common.
    pdf_len: u64,
    /// `native_held` as the last run had it at the last record folded in, and as this run has it.
    held: Option<Vec<u8>>,
    new_held: Option<Vec<u8>>,
    /// The files written and closed since the record this run resumed from, by the last run and by this one.
    closed: Vec<Vec<u8>>,
    new_closed: Vec<Vec<u8>>,
    /// What the records folded in added to each stream the run writes, by its name.
    bytes: HashMap<Vec<u8>, Vec<u8>>,
    /// What the last run saw of the world in the records folded in, and this run in its own, but for the files that TeX read through a slot: `Rec::seen`.
    seen: Vec<Observation>,
    new_seen: Vec<Observation>,
    failures: u32,
    /// The run has come past what changed: the files it has open have the same bytes left as the last run's had at some record.  Before that a record of the last run is no failure, only too early.
    pub(super) past: bool,
    /// The page it was first seen to be past it, 0 if at the record it resumed from.
    pub(super) past_at: i32,
}

impl Rejoin {
    /// Takes in hand what the later records added to the streams, which are about to be cut.  Their pages of the image stay in its file, where no other page may go while this stands.
    pub(super) fn new(dir: &[u8], tail: Vec<Rec>, overlay: &[OverPage], pdf_len: u64, held: Option<Vec<u8>>, past: bool) -> Option<Rejoin> {
        let mut files: HashMap<u32, std::fs::File> = HashMap::new();
        let mut parts = Vec::with_capacity(tail.len());
        let mut total = 0u64;
        for rec in &tail {
            let mut v = Vec::new();
            for &(file, at, n, sum) in &rec.parts {
                if file == F_IMAGE || file == F_INDEX {
                    continue;
                }
                total += n;
                if total > MOST_HELD {
                    return None;
                }
                if let std::collections::hash_map::Entry::Vacant(e) = files.entry(file) {
                    e.insert(rstex_kpse::open_private(&file_in(dir, file))?);
                }
                let mut bytes = vec![0u8; n as usize];
                if !platform::read_exact_at(&files[&file], at, &mut bytes) || image_sum(&bytes, 0) != sum {
                    return None;
                }
                v.push((file, bytes));
            }
            parts.push(v);
        }
        let old = overlay.iter().map(|o| (o.img, (o.at, o.n))).collect();
        Some(Rejoin { tail, parts, old, touched: HashSet::new(), at: 0, pdf_len, new_held: held.clone(), held, closed: Vec::new(), new_closed: Vec::new(), bytes: HashMap::new(), seen: Vec::new(), new_seen: Vec::new(), failures: 0, past, past_at: 0 })
    }

    /// The records not yet come to.
    pub(super) fn records_left(&self) -> &[Rec] {
        &self.tail[self.at..]
    }

    /// `(place, bytes)` of every run of pages that these records hold in the image file.
    pub(super) fn image_runs(&self) -> impl Iterator<Item = (u64, u64)> + '_ {
        self.tail.iter().flat_map(|r| r.extents.iter()).map(|e| (e.1, e.2))
    }

    /// The next record of the last run counts from here on.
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
        if let Some(h) = &rec.held {
            self.held = Some(h.clone());
        }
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
    /// As `pages_record` writes one, and `rec_decode` reads it.
    pub(super) fn encode(&self) -> Vec<u8> {
        let mut r = Vec::with_capacity(1 << 12);
        put_u64(&mut r, self.page);
        put_u64(&mut r, self.kind);
        put_u64(&mut r, self.log_len);
        put_u64(&mut r, self.obs.len() as u64);
        for o in &self.obs {
            o.encode(&mut r);
        }
        put_u64(&mut r, self.date_key as u64);
        put_u64(&mut r, self.inputs.len() as u64);
        for x in &self.inputs {
            put_u64(&mut r, x.slot as u64);
            put_bytes(&mut r, &x.path);
            put_u64(&mut r, x.pos);
            put_u64(&mut r, x.obs);
            put_u64(&mut r, x.hash);
            put_u64(&mut r, x.rest);
        }
        put_u64(&mut r, self.closed.len() as u64);
        for (path, id, len) in &self.closed {
            put_bytes(&mut r, path);
            put_u64(&mut r, *id as u64);
            put_u64(&mut r, *len);
        }
        put_u64(&mut r, self.outs.len() as u64);
        for (k, p, id, len, total, waiting) in &self.outs {
            put_u64(&mut r, *k as u64);
            put_bytes(&mut r, p);
            put_u64(&mut r, *id as u64);
            put_u64(&mut r, *len);
            put_u64(&mut r, *total);
            put_u64(&mut r, *waiting);
        }
        put_u64(&mut r, self.term_len);
        put_u64(&mut r, self.recorder_len);
        put_u64(&mut r, self.synctex_len);
        put_u64(&mut r, self.synctex_waiting);
        put_opt(&mut r, self.synctex_name.as_deref());
        put_opt(&mut r, self.synctex_text.as_deref());
        put_opt(&mut r, self.synctex_root.as_deref());
        put_opt(&mut r, self.pdf.as_deref());
        put_u64(&mut r, self.pdf_len);
        put_u64(&mut r, self.rebased.len() as u64);
        for &(i, h) in &self.rebased {
            put_u64(&mut r, i);
            put_u64(&mut r, h);
        }
        put_u64(&mut r, self.extents.len() as u64);
        for &(x, y, z) in &self.extents {
            put_u64(&mut r, x);
            put_u64(&mut r, y);
            put_u64(&mut r, z);
        }
        put_opt(&mut r, self.full_name.as_deref());
        put_u64(&mut r, self.sums.len() as u64);
        for s in &self.sums {
            put_u64(&mut r, *s);
        }
        put_opt(&mut r, self.held.as_deref());
        put_u64(&mut r, self.slot_reads.len() as u64);
        for i in &self.slot_reads {
            put_u64(&mut r, *i);
        }
        r
    }

    /// What this record saw of the world other than through a slot of TeX's own.
    fn seen(&self) -> impl Iterator<Item = &Observation> + '_ {
        let first = self.log_len - self.obs.len() as u64;
        self.obs.iter().enumerate().filter(move |(i, _)| !self.slot_reads.contains(&(first + *i as u64))).map(|(_, o)| o)
    }
}

/// A version of the image as one of the two runs has it at a record: the pages in `over`, and under them the checkpoint's.
struct View<'a> {
    base: &'a Base,
    over: &'a HashMap<usize, (u64, usize)>,
}

impl View<'_> {
    /// The page at `at`, a multiple of `PAGE`, as far as `len` bytes of it.
    fn page(&self, at: usize, len: usize, buf: &mut [u8; PAGE]) {
        buf[..len].fill(0);
        if let Some(&(place, n)) = self.over.get(&at) {
            let n = n.min(len);
            buf[..n].copy_from_slice(&self.base.chain.as_slice()[place as usize..place as usize + n]);
            return;
        }
        let k = self.base.spans.partition_point(|s| s.1 <= at);
        for &(a, b, f) in &self.base.spans[k..] {
            if a >= at + len {
                break;
            }
            let (x, y) = (a.max(at), b.min(at + len));
            let from = f as usize + (x - a);
            buf[x - at..y - at].copy_from_slice(&self.base.ck.as_slice()[from..from + (y - x)]);
        }
    }

    /// `out.len()` bytes at any place of the image.
    fn read(&self, at: usize, out: &mut [u8]) {
        let mut buf = [0u8; PAGE];
        let mut done = 0;
        while done < out.len() {
            let p = (at + done) & !(PAGE - 1);
            let off = at + done - p;
            let n = (PAGE - off).min(out.len() - done);
            self.page(p, PAGE, &mut buf);
            out[done..done + n].copy_from_slice(&buf[off..off + n]);
            done += n;
        }
    }

    fn i64_at(&self, at: usize) -> i64 {
        let mut b = [0u8; 8];
        self.read(at, &mut b);
        i64::from_le_bytes(b)
    }

    fn i32_at(&self, at: usize) -> i32 {
        let mut b = [0u8; 4];
        self.read(at, &mut b);
        i32::from_le_bytes(b)
    }
}

const OBJ: usize = core::mem::size_of::<crate::state::ObjEntry>();
const OBJ_INT2: usize = core::mem::offset_of!(crate::state::ObjEntry, int2);
const OBJ_INT3: usize = core::mem::offset_of!(crate::state::ObjEntry, int3);

fn obj_tab_range() -> (usize, usize) {
    let a = core::mem::offset_of!(Tex, obj_tab);
    (a, a + core::mem::size_of::<A<crate::state::ObjEntry, { crate::state::OBJ_TAB_CAP }>>())
}

/// The fields outside `obj_tab` that hold a byte offset into the PDF.
fn pdf_places() -> [usize; 2] {
    [core::mem::offset_of!(Tex, pdf_gone), core::mem::offset_of!(Tex, pdf_stream_length_offset)]
}

/// The fields a restore sets itself, or that a run has from the clock and only a hard taint lets it use: `(place, bytes)`.  And `pdf_stream_length`, which between two streams is what the last one
/// to be settled left there, so that it goes by where the records were taken: `pdf_begin_stream` sets it before anything reads it, and no record is taken inside a stream.  And `pdf_last_byte`, which
/// is left in the same way and which nothing reads at all: pdfTeX's `writezip.c` did, and `pdf_end_stream` here puts the line end without asking.
fn refreshed() -> [(usize, usize); 8] {
    [
        (core::mem::offset_of!(Tex, pdf_stream_length), 8),
        (core::mem::offset_of!(Tex, pdf_last_byte), 4),
        (core::mem::offset_of!(Tex, microseconds), 4),
        (core::mem::offset_of!(Tex, random_seed), 4),
        (core::mem::offset_of!(Tex, epochseconds), 4),
        (core::mem::offset_of!(Tex, j_random), 4),
        (core::mem::offset_of!(Tex, randoms), 4 * 55),
        (core::mem::offset_of!(Tex, v_image.ck.resumed), 1),
    ]
}

impl Tex {
    /// The driver's: how the job runs again in this process, given what the terminal has had and how the PDF has moved.
    pub fn pages_rejoin_set_restart(&mut self, again: Box<dyn FnOnce(u64, (i64, u64, u64))>) {
        self.host.checkpoint.page.restart = Some(again);
    }

    /// The driver's: this is the run that follows a rejoin.
    pub fn pages_rejoin_second(&mut self, moved: (i64, u64, u64)) {
        let p = &mut self.host.checkpoint.page;
        p.no_rejoin = true;
        p.moved = Moved { by: moved.0, from: moved.1, common: moved.2 };
    }

    pub(super) fn pages_rejoin_wanted(&self) -> bool {
        let p = &self.host.checkpoint.page;
        // Not under `RSTEX_RESUME`, which asks for a run from a record of its choosing to the end: with nothing changed that run would be back at the next record.
        !p.no_rejoin && p.restart.is_some() && !self.host.world.done_once && platform::env_var(b"RSTEX_NO_REJOIN").is_none() && platform::env_var(b"RSTEX_RESUME").is_none()
    }

    /// A record has just been taken, in a run that resumed before others that did not hold.  If one of those is of this page, and this run's state is that record's, the run ends here and the job runs again from the last of them.
    pub(super) fn pages_rejoin_try(&mut self) {
        let Some(mut rj) = self.host.checkpoint.page.rejoin.take() else { return };
        let Some(w) = self.host.checkpoint.page.writer.take() else { return };
        let Some(mine) = rec_decode(&w.last_record, &[], &[]) else {
            self.host.checkpoint.page.writer = Some(w);
            return;
        };
        if let Some(h) = &mine.held {
            rj.new_held = Some(h.clone());
        }
        rj.new_closed.extend(mine.closed.iter().map(|c| path_norm(&c.0).to_vec()));
        rj.new_seen.extend(mine.seen().cloned());
        // The records in order: the one at the end of `\\document`, those of the pages, the one at the end of the run.
        while rj.at < rj.tail.len() && (rj.tail[rj.at].page < mine.page || (rj.tail[rj.at].page == mine.page && rj.tail[rj.at].kind == AT_FETCH && mine.kind == AT_SWITCH)) {
            rj.fold();
        }
        if rj.at >= rj.tail.len() {
            let mut w = w;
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
        let j = rj.at;
        rj.fold();
        let mut w = w;
        let same = self.pages_rejoin_same(&mut rj, &mut w, j, &mine);
        if let Err((_, true)) = &same {
            // What kpathsea read for the questions cannot be taken back, and the recorder would show it at another place than a run from the start.  The job runs again from the record just taken, which costs a restore.
            self.checkpoint_say("pages: rejoin: kpathsea has read something the recorder would not then show");
            self.host.checkpoint.page.writer = Some(w);
            self.pages_rejoin_restart(Moved::default());
            return;
        }
        match same {
            Ok(moved) => {
                let n = self.pages_rejoin_emit(&mut rj, &mut w, j, &mine, moved);
                let m = format!("pages: rejoin at page {}: {} of {} later records hold, the PDF's places moved by {}", mine.page, n, rj.tail.len() - j - 1, moved.by);
                self.checkpoint_say(&m);
                self.host.checkpoint.page.writer = Some(w);
                self.pages_rejoin_note(true);
                self.pages_rejoin_restart(moved);
            }
            Err((why, _)) => {
                let m = format!("pages: rejoin: not at page {}: {}", mine.page, why);
                self.checkpoint_say(&m);
                // A record that the change still lies ahead of is none to count.
                rj.failures += rj.past as u32;
                self.host.checkpoint.page.writer = Some(w);
                let most = if self.host.checkpoint.page.dense { MOST_FAILURES } else { MOST_FAILURES_AT_FIRST };
                if rj.failures < most && rj.at < rj.tail.len() {
                    self.host.checkpoint.page.rejoin = Some(rj);
                } else if let Some(w) = &mut self.host.checkpoint.page.writer {
                    w.given_up(&rj);
                    self.pages_rejoin_note(false);
                }
            }
        }
    }

    /// Is this run, at the record `mine` it has just taken, where the last run was at `tail[j]`?  If so, how the PDF has moved.
    fn pages_rejoin_same(&mut self, rj: &mut Rejoin, w: &mut PageWriter, j: usize, mine: &Rec) -> Result<Moved, (String, bool)> {
        // `RSTEX_REJOIN_FORCE` takes the record whatever the state is: the gate's negative control, as `RSTEX_RESUME_FORCE` is for a record.
        if platform::env_var(b"RSTEX_REJOIN_FORCE").is_none() {
            self.pages_rejoin_same_state(rj, w, j, mine).map_err(|why| (why, false))?;
        }
        let old = &rj.tail[j];
        let moved = Moved { by: mine.pdf_len as i64 - old.pdf_len as i64, from: old.pdf_len, common: rj.pdf_len };
        let holds = self.pages_rejoin_world(rj, w, j);
        // What kpathsea has read for these questions is nothing this run did.
        let recorded = rstex_kpse::take_recorded();
        let stuck = !recorded.is_empty() && !rstex_kpse::forget_recorded(&recorded) && self.host.world.recorder_enabled;
        match holds {
            Ok(()) => Ok(moved),
            Err(why) => Err((why, stuck)),
        }
    }

    /// The parts of the PDF's buffers that hold nothing: past where each is filled to, where the next byte or entry is written before anything reads it.  They hold what the last object or object stream
    /// left, which for one that an edit changed is other bytes.  Where they are filled to is in the image, and has to be the same.
    fn pages_rejoin_dead(&self) -> [(usize, usize); 4] {
        let (op_fill, os_fill) = if self.pdf_os_mode { (self.pdf_op_ptr, self.pdf_ptr) } else { (self.pdf_ptr, self.pdf_os_ptr) };
        let entries = if self.pdf_os_cur_objnum == 0 { 0 } else { self.pdf_os_objidx as usize + 1 };
        let op = core::mem::offset_of!(Tex, pdf_op_buf);
        let os = core::mem::offset_of!(Tex, pdf_os_buf);
        let num = core::mem::offset_of!(Tex, pdf_os_objnum);
        let off = core::mem::offset_of!(Tex, pdf_os_objoff);
        let n = crate::consts::PDF_OS_MAX_OBJS as usize + 1;
        [
            (op + op_fill.max(0) as usize, op + crate::consts::PDF_OP_BUF_SIZE as usize + 1),
            (os + os_fill.max(0) as usize, os + crate::state::PDF_OS_BUF_CAP),
            (num + 4 * entries.min(n), num + 4 * n),
            (off + 4 * entries.min(n), off + 4 * n),
        ]
    }

    fn pages_rejoin_same_state(&mut self, rj: &mut Rejoin, w: &mut PageWriter, j: usize, mine: &Rec) -> Result<(), String> {
        let old = &rj.tail[j];
        // What the two records say of the host.
        if mine.date_key != old.date_key || mine.full_name != old.full_name || mine.pdf != old.pdf {
            return Err("the date, a name or the PDF".to_string());
        }
        if mine.inputs.len() != old.inputs.len() || mine.inputs.iter().zip(&old.inputs).any(|(a, b)| a.slot != b.slot || a.path != b.path) {
            return Err("the files open".to_string());
        }
        if mine.inputs.iter().zip(&old.inputs).any(|(a, b)| a.rest != b.rest) {
            return Err("what is left of a file".to_string());
        }
        if !rj.past {
            rj.past = true;
            rj.past_at = mine.page as i32;
        }
        if mine.outs.len() != old.outs.len() || mine.outs.iter().zip(&old.outs).any(|(a, b)| a.0 != b.0 || a.1 != b.1 || a.4 != b.4 || a.5 != b.5) {
            return Err("the streams open, or how long one is".to_string());
        }
        if mine.synctex_name != old.synctex_name || mine.synctex_text != old.synctex_text || mine.synctex_root != old.synctex_root {
            return Err("SyncTeX's file".to_string());
        }
        // SyncTeX's file may be of another length, as its members are deflated, if none of it has gone to the disk since: then what waits is longer by as much.
        let on_disk = |r: &Rec| r.synctex_len.checked_sub(r.synctex_waiting);
        if on_disk(mine) != on_disk(old) || on_disk(mine).is_none() || rj.tail[j..].iter().any(|r| on_disk(r) != on_disk(old)) {
            return Err("SyncTeX's file on the disk".to_string());
        }
        if rj.new_held != rj.held {
            return Err("what the native path holds".to_string());
        }
        if rj.new_closed != rj.closed {
            return Err("the files written and closed".to_string());
        }
        // What the rest of the program read since the record the two runs have in common, a picture or a font's file, may wait in Host for a page to come, where no image shows it: so each run has to
        // have seen the same of the world, but for what TeX read through its own slots, whose every effect is in the image.
        let same = |a: &Observation, b: &Observation| match (a, b) {
            (Observation::Read { path, hash, prefix, .. }, Observation::Read { path: p, hash: h, prefix: x, .. }) => path == p && hash == h && prefix == x,
            _ => a == b,
        };
        if rj.new_seen.len() != rj.seen.len() || !rj.new_seen.iter().zip(&rj.seen).all(|(a, b)| same(a, b)) {
            return Err("what the two runs saw of the world".to_string());
        }
        let by = mine.pdf_len as i64 - old.pdf_len as i64;
        if mine.pdf_len < rj.pdf_len || old.pdf_len < rj.pdf_len {
            return Err("the PDF is shorter than at the record".to_string());
        }
        // The image: every page that either run has written since the record they have in common.
        let mut pages: Vec<usize> = w.new_pages.iter().copied().chain(rj.touched.iter().copied()).collect();
        pages.sort_unstable();
        pages.dedup();
        let limit = core::mem::offset_of!(Tex, host);
        let view = View { base: &w.base, over: &rj.old };
        let (obj_a, obj_b) = obj_tab_range();
        let places = pdf_places();
        let fresh = refreshed();
        let mut was = [0u8; PAGE];
        let mut entries: Vec<usize> = Vec::new();
        let mem_at = core::mem::offset_of!(Tex, mem);
        let (hi_a, hi_b) = (mem_at + 8 * self.hi_mem_min as usize, mem_at + 8 * (self.mem_end as usize + 1));
        let mut cells: HashSet<i32> = HashSet::new();
        let dead = self.pages_rejoin_dead();
        for &at in &pages {
            let len = PAGE.min(limit - at);
            let now = image_bytes(self, at, len);
            view.page(at, len, &mut was);
            if now == &was[..len] {
                continue;
            }
            for i in (0..len).filter(|&i| now[i] != was[i]) {
                let abs = at + i;
                if abs >= obj_a && abs < obj_b {
                    let e = (abs - obj_a) / OBJ;
                    let f = (abs - obj_a) % OBJ;
                    if !(OBJ_INT2..OBJ_INT2 + 8).contains(&f) {
                        return Err(format!("the image, in object {e}"));
                    }
                    if entries.last() != Some(&e) {
                        entries.push(e);
                    }
                } else if places.iter().any(|&p| abs >= p && abs < p + 8) || fresh.iter().any(|&(p, n)| abs >= p && abs < p + n) {
                } else if dead.iter().any(|&(a, b)| abs >= a && abs < b) {
                } else if abs >= hi_a && abs < hi_b && (abs - mem_at) % 8 >= 4 {
                    // The `info` half of a one-word node: of no account if the node is free, which is looked at below.
                    cells.insert(((abs - mem_at) / 8) as i32);
                } else {
                    let name = POD_SECTIONS.iter().rev().find(|s| s.offset <= abs).map_or("?", |s| s.name);
                    return Err(format!("the image, in {name} at {}", abs - POD_SECTIONS.iter().rev().find(|s| s.offset <= abs).map_or(0, |s| s.offset)));
                }
            }
        }
        // An offset that differs is of an object that both runs wrote past what they have in common, and neither has it in an object stream.
        for &e in &entries {
            let at = obj_a + e * OBJ;
            let (a, b) = (self.obj_tab[e as i32].int2, view.i64_at(at + OBJ_INT2));
            if self.obj_tab[e as i32].int3 != -1 || view.i32_at(at + OBJ_INT3) != -1 || a < rj.pdf_len as i64 || b < rj.pdf_len as i64 {
                return Err(format!("the image, in the offset of object {e}"));
            }
        }
        if self.pdf_gone - view.i64_at(places[0]) != by {
            return Err("the image, in pdf_gone".to_string());
        }
        // A one-word node whose `info` differs has to be on the list of free ones, which is the same list in both runs, as every `link` is the same.
        if !cells.is_empty() {
            let mut p = self.avail;
            let mut steps = 0;
            while p != NULL && !cells.is_empty() && steps <= self.mem_end {
                cells.remove(&p);
                p = self.link(p);
                steps += 1;
            }
            if let Some(p) = cells.iter().next() {
                return Err(format!("the image, in the one-word node {p}, which is in use"));
            }
        }
        Ok(())
    }

    /// The world, for what the last run saw of it from `tail[j]` on.
    fn pages_rejoin_world(&mut self, rj: &Rejoin, w: &PageWriter, j: usize) -> Result<(), String> {
        // A file of the run's own that is read later on was read as the last run had written it: this run has to have written the same since the record the two have in common.
        let empty = Vec::new();
        let same_bytes = |path: &[u8]| rj.bytes.get(path_norm(path)).unwrap_or(&empty) == w.new_bytes.get(path_norm(path)).unwrap_or(&empty);
        let today = {
            let (_, d, m, y) = self.date_and_time();
            y * 10000 + m * 100 + d
        };
        let mut own: HashSet<Vec<u8>> = self.host.world.written.iter().map(|p| path_norm(p).to_vec()).collect();
        let _ = rstex_kpse::take_recorded();
        let mut holds = Ok(());
        'tail: for rec in &rj.tail[j + 1..] {
            if rec.date_key != 0 && rec.date_key != today {
                holds = Err("a later record read another day's date".to_string());
                break;
            }
            for o in &rec.obs {
                let same = match o {
                    Observation::Output { path } => {
                        own.insert(path_norm(path).to_vec());
                        true
                    }
                    Observation::Lookup { name, format, must_exist, found } => rstex_kpse::find_file(name, *format, *must_exist) == *found,
                    Observation::Env { name, value, cnf } => (if *cnf { rstex_kpse::var_value(name) } else { platform::env_var(name) }) == *value,
                    Observation::Stat { path, stat, size_only } => {
                        if own.contains(path_norm(path)) {
                            *size_only && same_bytes(path)
                        } else {
                            let now = platform::file_stat(path);
                            if *size_only { now.as_ref().map(|s| s.size) == stat.as_ref().map(|s| s.size) } else { now == *stat }
                        }
                    }
                    Observation::Read { path, stat, hash, kind, .. } => {
                        if own.contains(path_norm(path)) {
                            same_bytes(path)
                        } else {
                            read_answer(path, stat, *hash, *kind).0
                        }
                    }
                };
                if !same {
                    holds = Err("a later record saw something that is not so now".to_string());
                    break 'tail;
                }
            }
        }
        holds
    }

    /// The later records of the last run, written to the chain again as this run's: each with what it added to the streams, and with its pages of the image where they lie, but for those that hold a place in the PDF.
    /// The number that went out.
    fn pages_rejoin_emit(&mut self, rj: &mut Rejoin, w: &mut PageWriter, j: usize, mine: &Rec, moved: Moved) -> usize {
        let old_j = &rj.tail[j];
        let obs_by = mine.log_len as i64 - old_j.log_len as i64;
        // A file open at that record has another entry of the log in this run, and may be read as far at another place.
        let files: Vec<(u64, u64, i64)> = old_j.inputs.iter().zip(&mine.inputs).map(|(a, b)| (a.obs, b.obs, b.pos as i64 - a.pos as i64)).collect();
        let (old_log, sync_by) = (old_j.log_len, mine.synctex_len as i64 - old_j.synctex_len as i64);
        let at_j = rj.old.clone();
        let (obj_a, obj_b) = obj_tab_range();
        let places = pdf_places();
        const { assert!(OBJ % 8 == 0 && OBJ_INT2 % 8 == 0) };
        assert!(obj_a % 8 == 0 && places.iter().all(|p| p % 8 == 0));
        let mut done = 0;
        for k in j + 1..rj.tail.len() {
            let buf = match w.buf.take() {
                Some(b) => b,
                None => match w.back.recv() {
                    Ok((b, true)) => b,
                    _ => return done,
                },
            };
            let mut out = Outgoing { buf, len: 0, full: false };
            let mut parts: Vec<(u32, usize, usize)> = Vec::with_capacity(8);
            let mut held = core::mem::take(&mut rj.parts[k]);
            let mut take = |file: u32| held.iter().position(|p| p.0 == file).map(|i| held.swap_remove(i).1).unwrap_or_default();
            let old = &rj.tail[k];
            let mut inputs = Vec::with_capacity(old.inputs.len());
            let mut fits = true;
            for x in &old.inputs {
                let (obs, by) = match files.iter().find(|f| f.0 == x.obs) {
                    Some(f) => (f.1, f.2),
                    None if x.obs >= old_log => ((x.obs as i64 + obs_by) as u64, 0),
                    None => {
                        fits = false;
                        break;
                    }
                };
                inputs.push(Input { slot: x.slot, path: x.path.clone(), pos: (x.pos as i64 + by) as u64, obs, hash: x.hash, rest: x.rest });
            }
            if !fits {
                w.buf = Some(out.buf);
                return done;
            }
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
                if !bytes.is_empty() {
                    parts.push((F_STREAM + id, out.len, bytes.len()));
                    out.push(&bytes);
                }
                outs.push((*slot, path.clone(), id, len, *total, *waiting));
            }
            for (file, len) in [(F_TERM, &mut w.term_len), (F_RECORDER, &mut w.recorder_len), (F_SYNCTEX, &mut w.synctex_len)] {
                let bytes = take(file);
                *len += bytes.len() as u64;
                if !bytes.is_empty() {
                    parts.push((file, out.len, bytes.len()));
                    out.push(&bytes);
                }
            }
            let bytes = take(F_PDF);
            let pdf_len = (old.pdf_len as i64 + moved.by) as u64;
            if w.pdf_sent + bytes.len() as u64 != pdf_len || w.synctex_len as i64 != old.synctex_len as i64 + sync_by {
                w.buf = Some(out.buf);
                return done;
            }
            if !bytes.is_empty() {
                parts.push((F_PDF, out.len, bytes.len()));
                out.push(&bytes);
            }
            // The image.  A page that holds a place in the PDF is made again: a place that the last run set after the record has moved, and one it did not set is where this run has it.
            let mut image: Vec<(usize, usize, u64)> = Vec::new();
            let streams_end = out.len;
            let mut extents: Vec<(u64, u64, u64)> = Vec::new();
            let mut sums = Vec::with_capacity(old.page_sums.len() * 8);
            let mut sum_at = 0;
            let mut page = [0u8; PAGE];
            for &(img, place, n) in &old.extents {
                let mut x = 0;
                while x < n {
                    let e = (PAGE as u64).min(n - x) as usize;
                    let (at, was_at) = ((img + x) as usize, place + x);
                    let mut sum = old.page_sums.get(sum_at).copied().unwrap_or(0);
                    sum_at += 1;
                    let mut put_at = was_at;
                    let in_obj = at < obj_b && at + e > obj_a;
                    let in_places = places.iter().any(|&p| p < at + e && p + 8 > at);
                    if in_obj || in_places {
                        page[..e].copy_from_slice(&w.base.chain.as_slice()[was_at as usize..was_at as usize + e]);
                        let before = page;
                        // The page as the last run had it at this record lies in the chain: its neighbours, for a field that crosses into them, are read through `rj.old`, which is one record behind for this record's own pages.
                        let (j_view, k_view) = (View { base: &w.base, over: &at_j }, View { base: &w.base, over: &rj.old });
                        let mut field = |p: usize, in_stream: Option<usize>, page: &mut [u8; PAGE]| {
                            // A field of eight bytes lies at a multiple of eight, so on one page.
                            let mut b = [0u8; 8];
                            b.copy_from_slice(&before[p - at..p - at + 8]);
                            let v_k = i64::from_le_bytes(b);
                            let v_j = j_view.i64_at(p);
                            let v = if v_k == v_j {
                                let mut b = [0u8; 8];
                                b.copy_from_slice(image_bytes(self, p, 8));
                                i64::from_le_bytes(b)
                            } else if in_stream.is_some_and(|q| {
                                let mut b = [0u8; 4];
                                for (i, c) in b.iter_mut().enumerate() {
                                    let q = q + i;
                                    *c = if q >= at && q < at + e { before[q - at] } else { k_byte(&k_view, old, &w.base, q) };
                                }
                                i32::from_le_bytes(b) != -1
                            }) || v_k < moved.from as i64
                            {
                                v_k
                            } else {
                                v_k + moved.by
                            };
                            page[p - at..p - at + 8].copy_from_slice(&v.to_le_bytes());
                        };
                        if in_obj {
                            let first = (at.max(obj_a) - obj_a) / OBJ;
                            let last = ((at + e).min(obj_b) - 1 - obj_a) / OBJ;
                            for entry in first..=last {
                                let p = obj_a + entry * OBJ;
                                if p + OBJ_INT2 >= at && p + OBJ_INT2 + 8 <= at + e {
                                    field(p + OBJ_INT2, Some(p + OBJ_INT3), &mut page);
                                }
                            }
                        }
                        for &p in &places {
                            if p >= at && p + 8 <= at + e {
                                field(p, None, &mut page);
                            }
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
            w.pdf_sent = pdf_len;
            let rec = Rec {
                index_end: 0,
                page: old.page,
                kind: old.kind,
                log_len: (old.log_len as i64 + obs_by) as u64,
                obs: old.obs.clone(),
                date_key: old.date_key,
                inputs,
                closed,
                outs,
                term_len: w.term_len,
                recorder_len: w.recorder_len,
                synctex_len: w.synctex_len,
                synctex_waiting: (old.synctex_waiting as i64 + sync_by) as u64,
                synctex_name: old.synctex_name.clone(),
                synctex_text: old.synctex_text.clone(),
                synctex_root: old.synctex_root.clone(),
                pdf: old.pdf.clone(),
                pdf_len,
                rebased: Vec::new(),
                extents,
                full_name: old.full_name.clone(),
                sums: Vec::new(),
                parts: Vec::new(),
                page_sums: Vec::new(),
                held: old.held.clone(),
                slot_reads: old.slot_reads.iter().map(|&i| (i as i64 + obs_by) as u64).collect(),
            };
            let r = rec.encode();
            if out.full {
                w.buf = Some(out.buf);
                return done;
            }
            w.size += streams_end as u64 + r.len() as u64;
            if let Some(tx) = &w.tx {
                let _ = tx.send(Job { buf: out.buf, parts, record: r, image, page_sums: Some(sums) });
            }
            w.records += 1;
            done += 1;
            // This record's pages count for the next one's neighbours.
            rj.at = k;
            rj.fold();
        }
        done
    }

    /// What the next run that goes on from a record of this chain is to know: whether this one came to a rejoin.
    pub(super) fn pages_rejoin_note(&mut self, came: bool) {
        let Some(dir) = self.host.checkpoint.page.dir.clone() else { return };
        let path = platform::path_from_bytes(&[&dir[..], REJOINED_FILE].concat());
        if came {
            let _ = rstex_kpse::open_private_to_update(&path);
        } else if self.host.checkpoint.page.dense {
            let _ = std::fs::remove_file(path);
        }
    }

    /// The chain is as this run leaves it.  What it has overwritten comes back, since the run that follows asks the log's questions of it, and the job runs again: that does not return.
    fn pages_rejoin_restart(&mut self, moved: Moved) {
        let Some(again) = self.host.checkpoint.page.restart.take() else { return };
        self.host.term_flush();
        self.host.checkpoint.join();
        self.host.checkpoint.page_lock_off();
        self.host.world.restore_kept_outputs();
        let written = self.host.world.term_written;
        again(written, (moved.by, moved.from, moved.common));
    }
}

/// A byte of the image as the record `rec` of the last run has it, off the page in hand: from that record's own pages if it holds the place, and else as the records before it left it.
fn k_byte(before: &View, rec: &Rec, base: &Base, q: usize) -> u8 {
    let p = q & !(PAGE - 1);
    for &(img, place, n) in &rec.extents {
        if (img as usize) <= q && q < (img + n) as usize {
            return base.chain.as_slice()[(place + (q as u64 - img)) as usize];
        }
    }
    let mut buf = [0u8; PAGE];
    before.page(p, PAGE, &mut buf);
    buf[q - p]
}

impl PageWriter {
    /// No rejoin will come.  The slots of the later records' pages are for this run's from here on.
    pub(super) fn given_up(&mut self, rj: &Rejoin) {
        self.tracking = false;
        self.new_pages = Vec::new();
        self.new_bytes = HashMap::new();
        self.last_record = Vec::new();
        self.give_back(rj.image_runs());
    }
}
