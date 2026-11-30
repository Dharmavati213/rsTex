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
//! **Up to where things lie.**  A word more on a page is some nodes more, and from then on `mem` and the token heap hand out other places: the state at a later page boundary is the last run's
//! in all TeX can tell, and not in its bytes.  Where the bytes differ, `iso.rs` pairs every node and token list of this run with one of the last run's, and the record holds if all that then
//! differs is a pointer to one of those or something that holds nothing.  The next record that goes out carries the pages as the last run had them, so the chain goes on from that run's state,
//! which is one TeX was in: only how far memory was ever filled is then the last run's, and the log's line on the words of memory with it.  The log itself may be of another length at the record, by
//! a warning more or less on a box of the page that changed, and the later records count it from there.
//!
//! **Before what changed.**  A run may be where the last run was while the change is still ahead of both: an included file of another size fails every record from its `\\input` on, since LaTeX
//! asks the size, and the run has come from before the file to a record at which each file is read as far as it was and only what is left of one differs.  The later records then hold as far
//! as the last that had not read to the change.  Those are written to the chain again and the job runs again: it holds each record against the files as they are, as any run does, goes on
//! from the last, and may come to a rejoin of its own past the change, for which the records past it are handed to it in memory as they were.
//!
//! **The run that follows** is one run of the document with this one: what this one was told of the world when it held the checkpoint and the chain against it, the stat of a file, the sum
//! of all of it, where kpathsea found a name, the next is told again without asking, `checkpoint::Told`; and the last PDF, which is put aside while a new one stands in its place, comes back
//! by its name and is not read or written for that.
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
/// And after so many that were not, however little it took to see that: an object stream still open, a variable that differs.
const MOST_LOOKS: u32 = 24;
/// A run that has word of an earlier rejoin takes a record at each page for so many pages past the record it resumed from, or past the first record that its files are the last run's again.
pub(super) const DENSE_PAGES: i32 = 8;
/// With fewer pages than this left in the last run's records, the run goes on to the end as it is: taking those records and running again from the last costs a restore, which is what so many
/// pages cost to set.
const LEAST_LEFT: u64 = 8;
/// A run that is where the last run was, at a record before what changed, takes that run's records up to the change and goes on from the last of them, if that is at least so many pages on:
/// it costs a restore.
const LEAST_AHEAD: u64 = 6;
/// What the later records added to the streams is held in memory while the run goes on: no more than this.
const MOST_HELD: u64 = 256 << 20;

/// The last run's records past the change, with what they added to the streams, on their way from a run that stopped before the change to the run that follows it in this process: the
/// chain's directory, the records, and for each its parts.  They are not written to the chain again in between, which would be most of the PDF twice over.
type Carried = (Vec<u8>, Vec<Rec>, Vec<Vec<(u32, Vec<u8>)>>);
static CARRIED: std::sync::Mutex<Option<Carried>> = std::sync::Mutex::new(None);

/// The records that the run before this one in this process put by for it, if the chain is the one and ends where that run left it.
pub(super) fn carried_tail(dir: &[u8]) -> Option<Vec<Rec>> {
    let mut held = CARRIED.lock().unwrap_or_else(|e| e.into_inner());
    match held.as_mut() {
        Some(c) if c.0 == dir && c.1.len() == c.2.len() && !c.1.is_empty() => Some(core::mem::take(&mut c.1)),
        _ => {
            *held = None;
            None
        }
    }
}

/// And their parts, for as many records.
fn carried_parts(dir: &[u8], records: usize) -> Option<Vec<Vec<(u32, Vec<u8>)>>> {
    let c = CARRIED.lock().unwrap_or_else(|e| e.into_inner()).take()?;
    (c.0 == dir && c.1.is_empty() && c.2.len() == records).then_some(c.2)
}

/// Nothing is on its way.
pub(super) fn carried_drop() {
    *CARRIED.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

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
    /// The record that held did so only up to where things lie in `mem` and in the token heap, `iso.rs`: the pages of the image as the last run had them there, which the next record that goes
    /// out is to hold too, so that the chain goes on from that run's state.
    moved_pages: Option<iso::OldPages>,
    /// The record that held is one before what changed: the two runs have read their files as far, and what is left of one is not the same.  Its later records are not this run's as far
    /// as the end, but as far as the last of them that had not read to the change.
    ahead: bool,
    /// What kept the last record looked at from holding keeps every later one from it.
    for_good: bool,
    /// To see that the last record looked at did not hold took a walk of `eqtb`: such looks are counted on their own.
    long: bool,
    looks: u32,
}

impl Rejoin {
    /// Takes in hand what the later records added to the streams, which are about to be cut.  Their pages of the image stay in its file, where no other page may go while this stands.
    pub(super) fn new(dir: &[u8], tail: Vec<Rec>, overlay: &[OverPage], pdf_len: u64, held: Option<Vec<u8>>, past: bool) -> Option<Rejoin> {
        let mut files: HashMap<u32, std::fs::File> = HashMap::new();
        let mut parts = Vec::with_capacity(tail.len());
        let mut total = 0u64;
        // The run before this one in this process may have them in hand already.
        let carried = carried_parts(dir, tail.len());
        for rec in tail.iter().filter(|_| carried.is_none()) {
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
        let parts = carried.unwrap_or(parts);
        let old = overlay.iter().map(|o| (o.img, (o.at, o.n))).collect();
        Some(Rejoin { tail, parts, old, touched: HashSet::new(), at: 0, pdf_len, new_held: held.clone(), held, closed: Vec::new(), new_closed: Vec::new(), bytes: HashMap::new(), seen: Vec::new(), new_seen: Vec::new(), failures: 0, past, past_at: 0, moved_pages: None, ahead: false, for_good: false, long: false, looks: 0 })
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
const OBJ_INT4: usize = core::mem::offset_of!(crate::state::ObjEntry, int4);

fn obj_tab_range() -> (usize, usize) {
    let a = core::mem::offset_of!(Tex, obj_tab);
    (a, a + core::mem::size_of::<A<crate::state::ObjEntry, { crate::state::OBJ_TAB_CAP }>>())
}

/// The fields outside `obj_tab` that hold a byte offset into the PDF.
fn pdf_places() -> [usize; 2] {
    [core::mem::offset_of!(Tex, pdf_gone), core::mem::offset_of!(Tex, pdf_stream_length_offset)]
}

/// What SyncTeX counts as it goes: the records so far, which its postamble says, and two places in its text.  A page of another length has moved all three, and a later record of the last
/// run holds with each as much further on as it is here: `(place, bytes)`.
fn synctex_counts() -> [(usize, usize); 3] {
    [(core::mem::offset_of!(Tex, v_image.sync.count), 4), (core::mem::offset_of!(Tex, v_image.sync.anchor_at), 8), (core::mem::offset_of!(Tex, v_image.sync.text_base), 8)]
}

/// SyncTeX's last node: `synctex_hlist` and its kin set it before the recorder reads it, on each sheet, and what the last sheet left is a node that has gone.  Whether it is null is read.
fn synctex_node() -> usize {
    core::mem::offset_of!(Tex, v_image.sync.node)
}

/// A place that may differ at a rejoin for what it is, whatever the walk of `iso.rs` finds: an offset into the PDF or what SyncTeX counts, which the later records have moved; what a
/// restore sets; SyncTeX's last node.
fn may_differ(abs: usize) -> bool {
    pdf_places().iter().any(|&p| abs >= p && abs < p + 8)
        || refreshed().iter().chain(synctex_counts().iter()).any(|&(p, n)| abs >= p && abs < p + n)
        || (abs >= synctex_node() && abs < synctex_node() + 4)
}

/// `pdf_char_used`: which characters of each font have been set, of which a bit is only ever set, and which the fonts are made from at the end of the run.  A run that has set a character the
/// last run had not, in the word that was typed, may still be where that run was: the later records then hold with this run's bits added to theirs.  Not the other way about, as a bit that
/// only the last run has may be of a character that comes again later, or of one that has gone.
fn chars_used(t: &Tex) -> (usize, usize) {
    let a = core::mem::offset_of!(Tex, pdf_char_used);
    (a, a + core::mem::size_of_val(&t.pdf_char_used))
}

/// The memos of `pack.rs` and `pdfout.rs`: what a function of a font's tables gave, by what it was asked.  Which questions a run has asked goes by the characters it has set, and either
/// run's answers are right.  They may differ where the run goes on from the last run's state whole, `iso.rs`; not where it keeps its own pages beside that run's, as an entry lies across two.
fn memos(t: &Tex) -> [(usize, usize); 3] {
    [
        (core::mem::offset_of!(Tex, v_pack.subst_memo), core::mem::size_of_val(&t.v_pack.subst_memo)),
        (core::mem::offset_of!(Tex, v_pack.char_ex_memo), core::mem::size_of_val(&t.v_pack.char_ex_memo)),
        (core::mem::offset_of!(Tex, v_pdfout.adv_memo), core::mem::size_of_val(&t.v_pdfout.adv_memo)),
    ]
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
    pub fn pages_rejoin_set_restart(&mut self, again: Box<dyn FnOnce(u64, (i64, u64, u64), bool)>) {
        self.host.checkpoint.page.restart = Some(again);
    }

    /// The driver's: this is the run that follows a rejoin.  `before`: the rejoin was at a record before what changed, so this run comes to the change, and may come to a rejoin after it.
    pub fn pages_rejoin_second(&mut self, moved: (i64, u64, u64), before: bool) {
        let p = &mut self.host.checkpoint.page;
        p.no_rejoin = !before;
        p.hopped = true;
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
        if rj.tail.last().is_some_and(|last| last.page < mine.page + LEAST_LEFT) {
            let mut w = w;
            w.given_up(&rj);
            self.host.checkpoint.page.writer = Some(w);
            self.checkpoint_say("pages: rejoin: the document is nearly at its end");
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
                if !ahead {
                    self.pages_rejoin_note(true);
                }
                self.pages_rejoin_restart(moved, ahead);
            }
            Err((why, _)) => {
                let m = format!("pages: rejoin: not at page {}: {}", mine.page, why);
                self.checkpoint_say(&m);
                // A record that the change still lies ahead of is none to count.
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

    /// Is this run, at the record `mine` it has just taken, where the last run was at `tail[j]`?  If so, how the PDF has moved.
    fn pages_rejoin_same(&mut self, rj: &mut Rejoin, w: &mut PageWriter, j: usize, mine: &Rec) -> Result<Moved, (String, bool)> {
        // `RSTEX_REJOIN_FORCE` takes the record whatever the state is: the gate's negative control, as `RSTEX_RESUME_FORCE` is for a record.
        rj.moved_pages = None;
        rj.ahead = false;
        rj.long = false;
        if platform::env_var(b"RSTEX_REJOIN_FORCE").is_none() {
            self.pages_rejoin_same_state(rj, w, j, mine).map_err(|why| (why, false))?;
        }
        let old = &rj.tail[j];
        let moved = Moved { by: mine.pdf_len as i64 - old.pdf_len as i64, from: old.pdf_len, common: rj.pdf_len };
        if rj.ahead {
            // Which of the later records hold is for the run that follows to say, record by record, as any run says it of a chain.  Here only whether enough of them will.
            if moved.by != 0 || self.pages_rejoin_reach(rj, j) < mine.page + LEAST_AHEAD {
                return Err(("what is left of a file".to_string(), false));
            }
            return Ok(moved);
        }
        let holds = self.pages_rejoin_world(rj, w, j);
        // What kpathsea has read for these questions is nothing this run did.
        let recorded = rstex_kpse::take_recorded();
        let stuck = !recorded.is_empty() && !rstex_kpse::forget_recorded(&recorded) && self.host.world.recorder_enabled;
        match holds {
            Ok(()) => Ok(moved),
            Err(why) => Err((why, stuck)),
        }
    }

    /// The page of the last of the later records that had read no further than to where the files open now are still what they were: `read_part_holds`, on what the slots hold of them.
    fn pages_rejoin_reach(&self, rj: &Rejoin, j: usize) -> u64 {
        let mut at: Vec<(i32, u64)> = rj.tail[j].inputs.iter().map(|x| (x.slot, x.pos)).collect();
        let mut reach = rj.tail[j].page;
        for rec in &rj.tail[j + 1..] {
            if rec.inputs.len() != at.len() {
                break;
            }
            for (x, from) in rec.inputs.iter().zip(at.iter_mut()) {
                let holds = match self.host.files.get(x.slot as usize) {
                    Some(Slot::In(f)) if x.slot == from.0 && f.path == x.path && from.1 <= x.pos && x.pos as usize <= f.data.len() => {
                        xxh64(&f.data[from.1 as usize..x.pos as usize], 0) == x.hash && crate::checkpoint::prefix_ends_a_line(&f.data, x.pos as usize)
                    }
                    _ => false,
                };
                if !holds {
                    return reach;
                }
                from.1 = x.pos;
            }
            reach = rec.page;
        }
        reach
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
        let _p = crate::prof_scope!("rejoin: the state compared");
        let old = &rj.tail[j];
        // What the two records say of the host.
        if mine.date_key != old.date_key || mine.full_name != old.full_name || mine.pdf != old.pdf {
            return Err("the date, a name or the PDF".to_string());
        }
        if mine.inputs.len() != old.inputs.len() || mine.inputs.iter().zip(&old.inputs).any(|(a, b)| a.slot != b.slot || a.path != b.path) {
            return Err("the files open".to_string());
        }
        // What is left of each file is the same, or the change lies ahead of both runs: then each file has been read as far as the last run had read it, and the state can still be that run's.
        // An included file that has another size is such a case: LaTeX asks its size before it reads it, so no record from there on holds, and the run has come here from before the file.
        let ahead = mine.inputs.iter().zip(&old.inputs).any(|(a, b)| a.rest != b.rest);
        if ahead && (self.host.checkpoint.page.hopped || mine.inputs.iter().zip(&old.inputs).any(|(a, b)| a.pos != b.pos)) {
            return Err("what is left of a file".to_string());
        }
        if !rj.past && !ahead {
            rj.past = true;
            rj.past_at = mine.page as i32;
        }
        // The log may be of another length: a line more or less of it, on a box that is now overfull or no longer is, is nothing TeX can see.  Any other stream the run may read again.
        if mine.outs.len() != old.outs.len() || mine.outs.iter().zip(&old.outs).any(|(a, b)| a.0 != b.0 || a.1 != b.1 || (a.0 != LOG_FILE && (a.4 != b.4 || a.5 != b.5))) {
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
        // An object stream that holds an object the change gave other bytes, a link's rectangle on the page it is on, is still open: its text waits in the image, and nothing is the same until
        // it has gone out.  This is the commonest wait after an edit, and it is told before the pages are looked at.
        {
            let view = View { base: &w.base, over: &rj.old };
            for (place, now) in [
                (core::mem::offset_of!(Tex, pdf_os_cur_objnum), self.pdf_os_cur_objnum),
                (core::mem::offset_of!(Tex, pdf_os_objidx), self.pdf_os_objidx),
                (core::mem::offset_of!(Tex, pdf_ptr), self.pdf_ptr),
                (core::mem::offset_of!(Tex, pdf_os_ptr), self.pdf_os_ptr),
                (core::mem::offset_of!(Tex, pdf_op_ptr), self.pdf_op_ptr),
            ] {
                if view.i32_at(place) != now {
                    return Err("an object stream of the PDF that is still open".to_string());
                }
            }
        }
        // The image: every page that either run has written since the record they have in common.
        let mut pages: Vec<usize> = w.new_pages.iter().copied().chain(rj.touched.iter().copied()).collect();
        pages.sort_unstable();
        pages.dedup();
        let limit = core::mem::offset_of!(Tex, host);
        let view = View { base: &w.base, over: &rj.old };
        let (obj_a, obj_b) = obj_tab_range();
        let places = pdf_places();
        let used = chars_used(self);
        let mut was = [0u8; PAGE];
        let mut entries: Vec<usize> = Vec::new();
        let mem_at = core::mem::offset_of!(Tex, mem);
        let (hi_a, hi_b) = (mem_at + 8 * self.hi_mem_min as usize, mem_at + 8 * (self.mem_end as usize + 1));
        let mut cells: HashSet<i32> = HashSet::new();
        let dead = self.pages_rejoin_dead();
        // The first place that differs and may not, if any: then the two states are compared up to where things lie.
        let mut differs: Option<String> = None;
        let mut moved_pages = None;
        'pages: for &at in &pages {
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
                        differs = Some(format!("the image, in object {e}"));
                        break 'pages;
                    }
                    if entries.last() != Some(&e) {
                        entries.push(e);
                    }
                } else if may_differ(abs) || (abs >= used.0 && abs < used.1 && now[i] | was[i] == now[i]) {
                } else if dead.iter().any(|&(a, b)| abs >= a && abs < b) {
                } else if abs >= hi_a && abs < hi_b && (abs - mem_at) % 8 >= 4 {
                    // The `info` half of a one-word node: of no account if the node is free, which is looked at below.
                    cells.insert(((abs - mem_at) / 8) as i32);
                } else {
                    let name = POD_SECTIONS.iter().rev().find(|s| s.offset <= abs).map_or("?", |s| s.name);
                    differs = Some(format!("the image, in {name} at {}", abs - POD_SECTIONS.iter().rev().find(|s| s.offset <= abs).map_or(0, |s| s.offset)));
                    break 'pages;
                }
            }
        }
        if let (Some(_), true) = (&differs, ahead) {
            return Err("what is left of a file".to_string());
        }
        if let Some(why) = differs {
            // Up to where things lie: every node and token list of this run is one of the last run's that holds the same, and what else differs is a pointer to one of them or holds nothing.
            let mut other = iso::OldPages::new(limit);
            for &at in &pages {
                let len = PAGE.min(limit - at);
                view.page(at, len, &mut was);
                if image_bytes(self, at, len) != &was[..len] {
                    other.put(at, &was[..len]);
                }
            }
            // What lies in a section past what is in use there is no part of the state: a checkpoint does not hold it.  It is what a stack held when it was higher.
            let unused: Vec<(usize, usize)> = POD_SECTIONS
                .iter()
                .filter(|s| !matches!(s.name, "prefix" | "mem_lo" | "mem_hi"))
                .flat_map(|s| {
                    let (a, b) = (s.live)(self);
                    [(s.offset, s.offset + a * s.elem_size), (s.offset + b.max(a) * s.elem_size, s.offset + s.cap * s.elem_size)]
                })
                .filter(|r| r.0 < r.1)
                .collect();
            let memos = memos(self);
            let passed = |abs: usize| {
                may_differ(abs) || (abs >= obj_a && abs < obj_b) || (abs >= used.0 && abs < used.1) || dead.iter().chain(unused.iter()).any(|&(a, b)| abs >= a && abs < b) || memos.iter().any(|&(p, n)| abs >= p && abs < p + n)
            };
            let _p = crate::prof_scope!("rejoin: nodes and lists paired");
            let found = match self.pages_iso(Some(&other), Some(&passed)) {
                Ok(found) => found,
                Err((e, for_good, long)) => {
                    rj.for_good = for_good;
                    rj.long = long;
                    return Err(format!("{why}; and with nodes and lists paired, {e}"));
                }
            };
            let (toks_a, toks_b) = (core::mem::offset_of!(Tex, toks), core::mem::offset_of!(Tex, toks) + 4 * crate::state::TOKS_CAP);
            let (mem_a, mem_b) = (mem_at, mem_at + 8 * crate::state::MEM_CAP);
            entries.clear();
            cells.clear();
            let mut left: Vec<usize> = Vec::new();
            let mut aux: Vec<usize> = Vec::new();
            for at in other.places() {
                let len = PAGE.min(limit - at);
                let now = image_bytes(self, at, len);
                let was = other.page(at).unwrap_or(&[]);
                for i in (0..len).filter(|&i| now[i] != was[i]) {
                    let abs = at + i;
                    if (abs >= mem_a && abs < mem_b)
                        || (abs >= toks_a && abs < toks_b)
                        || found.typed.contains(&(abs & !3))
                        || found.dead.iter().any(|&(a, b)| abs >= a && abs < b)
                        || unused.iter().any(|&(a, b)| abs >= a && abs < b)
                    {
                    } else if abs >= obj_a && abs < obj_b {
                        let e = (abs - obj_a) / OBJ;
                        let f = (abs - obj_a) % OBJ;
                        if (OBJ_INT4..OBJ_INT4 + 4).contains(&f) {
                            if aux.last() != Some(&e) {
                                aux.push(e);
                            }
                        } else if !(OBJ_INT2..OBJ_INT2 + 8).contains(&f) {
                            return Err(format!("{why}; and with nodes and lists paired, in object {e}"));
                        } else if entries.last() != Some(&e) {
                            entries.push(e);
                        }
                    } else if may_differ(abs)
                        || dead.iter().any(|&(a, b)| abs >= a && abs < b)
                        || memos.iter().any(|&(p, n)| abs >= p && abs < p + n)
                        || (abs >= used.0 && abs < used.1 && now[i] | was[i] == now[i])
                    {
                    } else if !left.contains(&(abs & !3)) {
                        left.push(abs & !3);
                    }
                }
            }
            // `do_dest` and the three that make an annotation leave the node's place in `obj_aux`, and the node goes with its page: §1627's test for a destination given twice asks whether it is
            // null, and what else reads it does so before that page has gone out.  So it may differ once the object is written in both runs, and is null in neither.
            for &e in &aux {
                let at = obj_a + e * OBJ;
                let (a, b) = (self.obj_tab[e as i32], (view.i64_at(at + OBJ_INT2), view.i32_at(at + OBJ_INT4)));
                if a.int4 == 0 || b.1 == 0 || a.int2 < 0 || b.0 < 0 {
                    return Err(format!("{why}; and with nodes and lists paired, in what object {e} points to"));
                }
            }
            if !left.is_empty() {
                let mut m = format!("{why}; and with nodes and lists paired, in");
                for abs in left.iter().take(16) {
                    let section = POD_SECTIONS.iter().rev().find(|s| s.offset <= *abs);
                    m.push_str(&format!(" {} at {},", section.map_or("?", |s| s.name), abs - section.map_or(0, |s| s.offset)));
                }
                m.pop();
                return Err(m);
            }
            let m = format!("pages: rejoin: at page {} {} nodes and token lists lie elsewhere than in the last run, and all else is the same", mine.page, found.seen.3);
            self.checkpoint_say(&m);
            moved_pages = Some(other);
        }
        // An offset that differs is of an object that both runs wrote past what they have in common, and neither has it in an object stream.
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
        rj.moved_pages = moved_pages;
        rj.ahead = ahead;
        Ok(())
    }

    /// The world, for what the last run saw of it from `tail[j]` on.
    fn pages_rejoin_world(&mut self, rj: &Rejoin, w: &PageWriter, j: usize) -> Result<(), String> {
        let _p = crate::prof_scope!("rejoin: the world asked");
        // A file of the run's own that is read later on was read as the last run had written it: this run has to have written the same since the record the two have in common.
        let empty = Vec::new();
        let same_bytes = |path: &[u8]| rj.bytes.get(path_norm(path)).unwrap_or(&empty) == w.new_bytes.get(path_norm(path)).unwrap_or(&empty);
        let today = {
            let (_, d, m, y) = self.date_and_time();
            y * 10000 + m * 100 + d
        };
        let mut own: HashSet<Vec<u8>> = self.host.world.written.iter().map(|p| path_norm(p).to_vec()).collect();
        let recorder = self.host.world.recorder_enabled;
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
                    Observation::Lookup { name, format, must_exist, found } => crate::checkpoint::told_find(name, *format, *must_exist, recorder) == *found,
                    Observation::Env { name, value, cnf } => (if *cnf { rstex_kpse::var_value(name) } else { platform::env_var(name) }) == *value,
                    Observation::Stat { path, stat, size_only } => {
                        if own.contains(path_norm(path)) {
                            *size_only && same_bytes(path)
                        } else {
                            let now = crate::checkpoint::told_stat(path);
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
        let _p = crate::prof_scope!("rejoin: later records written");
        let old_j = &rj.tail[j];
        let obs_by = mine.log_len as i64 - old_j.log_len as i64;
        // A file open at that record has another entry of the log in this run, and may be read as far at another place.
        let files: Vec<(u64, u64, i64)> = old_j.inputs.iter().zip(&mine.inputs).map(|(a, b)| (a.obs, b.obs, b.pos as i64 - a.pos as i64)).collect();
        let (old_log, sync_by) = (old_j.log_len, mine.synctex_len as i64 - old_j.synctex_len as i64);
        let log_total = |r: &Rec| r.outs.iter().find(|o| o.0 == LOG_FILE).map_or(0, |o| o.4 as i64);
        let log_by = log_total(mine) - log_total(old_j);
        let at_j = rj.old.clone();
        let reach = if rj.ahead { self.pages_rejoin_reach(rj, j) } else { 0 };
        let (obj_a, obj_b) = obj_tab_range();
        let places = pdf_places();
        let counts = synctex_counts();
        let used = chars_used(self);
        const { assert!(OBJ % 8 == 0 && OBJ_INT2 % 8 == 0) };
        assert!(obj_a % 8 == 0 && places.iter().all(|p| p % 8 == 0));
        let mut done = 0;
        // A run that stopped before the change writes the records as far as the change, which the run that follows is to go on from the last of.  Those past it are not that run's state
        // to go on from: it has them handed to it as they are, to come back to once it is past the change.
        let last = if rj.ahead { rj.tail.iter().rposition(|r| r.page <= reach).unwrap_or(j) } else { rj.tail.len() - 1 };
        for k in j + 1..=last {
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
                // A record before what changed has another rest of its file than it had: what the slot holds from there on.
                let rest = match self.host.files.get(x.slot as usize) {
                    Some(Slot::In(f)) if old.page <= reach && f.path == x.path && x.pos as usize <= f.data.len() => xxh64(&f.data[x.pos as usize..], 0),
                    _ => x.rest,
                };
                inputs.push(Input { slot: x.slot, path: x.path.clone(), pos: (x.pos as i64 + by) as u64, obs, hash: x.hash, rest });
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
                // The log is as much longer as it was at the record, and what of it waits is worked out as for a date of another width.
                let (total, waiting) = if *slot == LOG_FILE && log_by != 0 {
                    let now = (*total as i64 + log_by) as u64;
                    (now, crate::checkpoint::log_waiting(*total as usize, *waiting as usize, now as usize) as u64)
                } else {
                    (*total, *waiting)
                };
                outs.push((*slot, path.clone(), id, len, total, waiting));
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
                    let in_places = places.iter().any(|&p| p < at + e && p + 8 > at) || counts.iter().any(|&(p, n)| p < at + e && p + n > at) || (used.0 < at + e && used.1 > at);
                    if in_obj || in_places {
                        page[..e].copy_from_slice(&w.base.chain.as_slice()[was_at as usize..was_at as usize + e]);
                        let before = page;
                        // The page as the last run had it at this record lies in the chain: its neighbours, for a field that crosses into them, are read through `rj.old`, which is one record behind for this record's own pages.
                        let (j_view, k_view) = (View { base: &w.base, over: &at_j }, View { base: &w.base, over: &rj.old });
                        // The same page as the last run had it at the record of the rejoin, taken once: a page of `obj_tab` has 170 fields.
                        let mut at_rejoin = [0u8; PAGE];
                        j_view.page(at, e, &mut at_rejoin);
                        let mut field = |p: usize, in_stream: Option<usize>, page: &mut [u8; PAGE]| {
                            // A field of eight bytes lies at a multiple of eight, so on one page.
                            let mut b = [0u8; 8];
                            b.copy_from_slice(&before[p - at..p - at + 8]);
                            let v_k = i64::from_le_bytes(b);
                            b.copy_from_slice(&at_rejoin[p - at..p - at + 8]);
                            let v_j = i64::from_le_bytes(b);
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
                        // The characters this run has set are set.
                        for p in at.max(used.0)..(at + e).min(used.1) {
                            page[p - at] |= image_bytes(self, p, 1)[0];
                        }
                        // What SyncTeX counts: as this run has it where the last run has not counted on since the record, and else as much further on as it is here.
                        for &(p, n) in counts.iter().filter(|c| c.0 >= at && c.0 + c.1 <= at + e) {
                            let number = |b: &[u8]| if n == 4 { i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as i64 } else { i64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]) };
                            let (v_k, now) = (number(&before[p - at..]), number(image_bytes(self, p, n)));
                            let v_j = number(&at_rejoin[p - at..]);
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
            // After a record that held only up to where things lie, the first to go out holds every page that the last run had otherwise, so that the chain goes on from that run's state.  Its
            // places in the PDF are this run's: none of them has been set since the record.
            if let Some(other) = rj.moved_pages.take() {
                let limit = core::mem::offset_of!(Tex, host);
                let has: HashSet<usize> = extents.iter().flat_map(|&(at, _, n)| (at as usize..(at + n) as usize).step_by(PAGE)).collect();
                for at in other.places().filter(|at| !has.contains(at)) {
                    let e = PAGE.min(limit - at);
                    page[..e].copy_from_slice(&other.page(at).unwrap_or(&[0; PAGE])[..e]);
                    let mut fields: Vec<usize> = places.iter().copied().filter(|&p| p >= at && p + 8 <= at + e).collect();
                    if at < obj_b && at + e > obj_a {
                        let first = (at.max(obj_a) - obj_a) / OBJ;
                        let last = ((at + e).min(obj_b) - 1 - obj_a) / OBJ;
                        fields.extend((first..=last).map(|entry| obj_a + entry * OBJ + OBJ_INT2).filter(|&p| p >= at && p + 8 <= at + e));
                    }
                    for p in fields {
                        page[p - at..p - at + 8].copy_from_slice(image_bytes(self, p, 8));
                    }
                    for &(p, n) in counts.iter().filter(|c| c.0 >= at && c.0 + c.1 <= at + e) {
                        page[p - at..p - at + n].copy_from_slice(image_bytes(self, p, n));
                    }
                    for p in at.max(used.0)..(at + e).min(used.1) {
                        page[p - at] |= image_bytes(self, p, 1)[0];
                    }
                    let put_at = w.slot();
                    image.push((out.len, e, put_at));
                    out.push(&page[..e]);
                    put_u64(&mut sums, image_sum(&page[..e], 0));
                    extents.push((at as u64, put_at, e as u64));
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
        if rj.ahead && done == last - j {
            if let Some(dir) = self.host.checkpoint.page.dir.clone() {
                let (tail, parts) = (rj.tail.split_off(last + 1), rj.parts.split_off(last + 1));
                *CARRIED.lock().unwrap_or_else(|e| e.into_inner()) = Some((dir, tail, parts));
            }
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
    fn pages_rejoin_restart(&mut self, moved: Moved, before: bool) {
        let Some(again) = self.host.checkpoint.page.restart.take() else { return };
        let _p = crate::prof_scope!("rejoin: the chain settled");
        self.host.term_flush();
        self.host.checkpoint.join();
        self.host.checkpoint.page_lock_off();
        self.host.world.restore_kept_outputs();
        // What this run was told of the world holds for the run that follows: `checkpoint::Told`.
        crate::checkpoint::told_again();
        let written = self.host.world.term_written;
        again(written, (moved.by, moved.from, moved.common), before);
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
