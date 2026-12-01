//! Pictures made ahead (DESIGN.md section 9): a PNG's `write_png` on another thread from `\pdfximage` on, taken at
//! `write_image`.
//!
//! `write_png` is a function of the file's bytes, of `read_png_info`'s answer, of `PngParams`, and of where its slots
//! start, which a list of operations can be moved by (`outcache::rebase_ops`).  The parameters are the `fixed_` ones,
//! which `check_pdfversion` has fixed before `\pdfximage` reads the file, and the image's colour space.  So it can run as
//! soon as the file is read.  `write_image` uses what was made only if the bytes are the same `Arc` and the parameters
//! the same values, and otherwise calls `write_png` as it always did.  It also calls it for a job that no thread has
//! begun, and for one that ended in anything but a list: an error, then, is the one that call gives, where it gives it.
//!
//! A job has two parts.  The first is `write_png`, and `write_image` waits for one that a thread is in.  The second
//! deflates the streams of the list at the level `write_zip` would use, each with its body taken out of the list: what
//! comes out of a stream depends on its bytes and its level alone.  Nothing waits for the second part: `write_zip`
//! takes back a body that no thread has begun, takes the bytes if they are there, and otherwise gives the thread a slot
//! of the deflate workers' to fill, as if a worker had the stream.  A body is taken out only if it is the stream's one
//! piece and long enough to go to the compressor without passing through `pdf_buf` ([`Job::min_body`]), so that the
//! buffer holds what it would have held.
//!
//! A thread does a job's second part right after its first, so a decoded image is held for as long as its deflate takes
//! and no longer.  A job that waits behind that for a thread is no loss: `write_image` then makes it itself, as it would
//! have.  The threads hold nothing that needs an orderly end, so a process may exit with them running, and nothing here
//! is joined.  A ticket that is dropped takes its job with it: one not begun never runs, and one that is running is not
//! followed by its second part.
//!
//! Nothing here is seen by TeX: no file is opened, nothing printed, nothing allocated in `mem`.
#![forbid(unsafe_code)]
#![deny(unreachable_patterns, unused_variables)]

use rstex_image::out::{Op, SlotAlloc};
use rstex_image::png::{self, PngInfo, PngOutput, PngParams};
use rstex_pdfio::workers::{Hands, Promise};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

/// Images whose decoded bytes may be more than this are left to `write_image`, so that a header that asks for more than
/// memory holds fails where it does without this.
pub const MAX_ONE: usize = 256 << 20;
/// What all the jobs not yet taken may stand for.
pub const BUDGET: usize = 512 << 20;
/// An image smaller than this takes less to make than a thread takes to wake.
pub const MIN_ONE: usize = 1 << 16;
/// At most this many threads.
pub const MAX_THREADS: usize = 4;

/// A lock that a panic elsewhere does not take away: what it guards is whole between any two statements here.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn wait<'a, T>(c: &Condvar, g: MutexGuard<'a, T>) -> MutexGuard<'a, T> {
    c.wait(g).unwrap_or_else(|e| e.into_inner())
}

/// One stream of a job's list, with its body taken out of the list.
pub struct StreamCell {
    state: Mutex<StreamState>,
    done: Condvar,
    /// The length of the body.
    pub input_len: usize,
    level: i32,
}

enum StreamState {
    /// Its body, which no thread has begun.
    Waiting(Vec<u8>),
    /// A thread is deflating it.
    Running,
    /// Deflated.
    Done(Vec<u8>),
    /// A thread is deflating it, and has this slot to fill.
    Promised(Promise),
    /// The engine has what there was.
    Gone,
    /// The thread that was deflating it panicked, in a build that unwinds.
    Failed,
}

impl StreamCell {
    fn new(body: Vec<u8>, level: i32) -> StreamCell {
        StreamCell { input_len: body.len(), level, state: Mutex::new(StreamState::Waiting(body)), done: Condvar::new() }
    }

    /// The body, if no thread has begun to deflate it: it is then the engine's to deflate, as any stream's is.
    pub fn take_body(&self) -> Option<Vec<u8>> {
        let mut s = lock(&self.state);
        match core::mem::replace(&mut *s, StreamState::Gone) {
            StreamState::Waiting(b) => Some(b),
            other => {
                *s = other;
                None
            }
        }
    }

    /// After `take_body` said no: the stream is this slot of the deflate workers', filled now if the bytes are made
    /// and by the thread when they are if not.
    pub fn promised(&self, p: Promise) {
        let mut s = lock(&self.state);
        match core::mem::replace(&mut *s, StreamState::Gone) {
            StreamState::Running => *s = StreamState::Promised(p),
            StreamState::Done(b) => {
                drop(s);
                p.keep(b);
            }
            // `p` goes unkept, and whoever waits for its slot hears of it.
            StreamState::Failed => *s = StreamState::Failed,
            _ => unreachable!("a stream is claimed once, after its body was not to be had"),
        }
    }

    /// After `take_body` said no, with no deflate workers: the bytes, when the thread has made them.  It has begun.
    pub fn bytes(&self) -> Vec<u8> {
        let mut s = lock(&self.state);
        while matches!(*s, StreamState::Running) {
            s = wait(&self.done, s);
        }
        match core::mem::replace(&mut *s, StreamState::Gone) {
            StreamState::Done(b) => b,
            StreamState::Failed => panic!("the thread that was deflating a picture's stream is gone"),
            _ => unreachable!("a stream is claimed once, after its body was not to be had"),
        }
    }

    /// On a thread of the pool: deflates the body, unless the engine has taken it.
    fn deflate(&self, hands: &mut Hands) {
        let body = {
            let mut s = lock(&self.state);
            match core::mem::replace(&mut *s, StreamState::Running) {
                StreamState::Waiting(b) => b,
                other => {
                    *s = other;
                    return;
                }
            }
        };
        // If the deflater panics in a build that unwinds, nobody waits for this stream for ever.
        struct Watch<'a>(&'a StreamCell, bool);
        impl Drop for Watch<'_> {
            fn drop(&mut self) {
                if self.1 {
                    // A promise in there is dropped unkept, which its pool hears of.
                    *lock(&self.0.state) = StreamState::Failed;
                    self.0.done.notify_all();
                }
            }
        }
        let mut watch = Watch(self, true);
        let z = hands.zlib(&body, self.level);
        drop(body);
        watch.1 = false;
        let mut s = lock(&self.state);
        match core::mem::replace(&mut *s, StreamState::Gone) {
            StreamState::Running => {
                *s = StreamState::Done(z);
                drop(s);
                self.done.notify_all();
            }
            StreamState::Promised(p) => {
                drop(s);
                p.keep(z);
            }
            _ => unreachable!("only this thread ends what it began"),
        }
    }
}

/// What a job's first part made.
pub struct Made {
    /// `write_png`'s answer, with the bodies of `streams` taken out of its list.
    pub out: PngOutput,
    /// Slots the list uses, from 0.
    pub slots: u32,
    /// For each `Op::BeginStream` of the list, in order: the stream, if its body was taken out.  Empty if none was.
    pub streams: Vec<Option<Arc<StreamCell>>>,
}

struct Job {
    info: PngInfo,
    data: Arc<Vec<u8>>,
    params: PngParams,
    /// The level its streams are deflated at, or 0 for a job with no second part.
    level: i32,
    /// A body is taken out of the list if it is one piece of at least this many bytes: `pdf_buf_size`, from which on
    /// `pdfout_bytes_owned` hands a piece to the compressor whole.  A shorter one goes through `pdf_buf` and stays there
    /// until something overwrites it, and an image keeps the buffer (state.rs, the prefix), so it must go that way.
    min_body: usize,
    #[cfg(test)]
    panics: bool,
}

enum State {
    Queued(Box<Job>),
    /// A thread is in its first part.
    Running,
    Done(Made),
    /// The engine has it, or has dropped it.
    Taken,
    /// `write_png` gave an error there, or panicked: the engine calls it again, and has what that call gives.
    Failed,
}

struct Cell {
    state: Mutex<State>,
    done: Condvar,
    /// The ticket was dropped.
    cancelled: AtomicBool,
}

/// The engine's hold on a job.  Dropped, it takes the job with it.
pub struct Ticket {
    cell: Arc<Cell>,
    /// The file's bytes as `read_image` had them, and the parameters and level the job was given.
    pub data: Arc<Vec<u8>>,
    pub key: [i32; 7],
    pub level: i32,
    /// What it stands for in the pool's count, and the count.
    bytes: usize,
    held: Arc<AtomicUsize>,
    taken: bool,
}

impl Ticket {
    /// What the job made, waiting for a thread that is in its first part.  `None` if no thread has begun it, or it came
    /// to nothing there: the caller then calls `write_png` itself, as if there had been no job.
    pub fn take(mut self) -> Option<Made> {
        self.taken = true;
        let mut s = lock(&self.cell.state);
        loop {
            match core::mem::replace(&mut *s, State::Taken) {
                State::Queued(_) | State::Failed => return None,
                State::Running => {
                    *s = State::Running;
                    s = wait(&self.cell.done, s);
                }
                State::Done(made) => return Some(made),
                State::Taken => unreachable!("a ticket is taken once"),
            }
        }
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        self.held.fetch_sub(self.bytes, Ordering::Relaxed);
        if self.taken {
            return;
        }
        // Before the lock: a thread that ends the first part looks at this under the lock, and so either sees it or
        // leaves `Done` for the lines below.
        self.cell.cancelled.store(true, Ordering::SeqCst);
        let mut s = lock(&self.cell.state);
        if matches!(*s, State::Queued(_) | State::Done(_) | State::Failed) {
            let old = core::mem::replace(&mut *s, State::Taken);
            drop(s);
            drop(old);
        }
    }
}

#[derive(Default)]
struct Queue {
    jobs: VecDeque<Arc<Cell>>,
    /// Threads waiting for work.
    idle: usize,
    closing: bool,
}

#[derive(Default)]
struct Shared {
    queue: Mutex<Queue>,
    work: Condvar,
}

/// Threads for the jobs, started as the queue asks for them.
pub struct Pool {
    shared: Arc<Shared>,
    threads: usize,
    max_threads: usize,
    /// Bytes the tickets out stand for, at most [`BUDGET`].
    held: Arc<AtomicUsize>,
}

thread_local! {
    /// On a thread of the pool, the job whose first part it is in.
    static FIRST_PART: RefCell<Option<Arc<Cell>>> = const { RefCell::new(None) };
}

/// For the panic hook of a program built with `panic = "abort"`, before it says anything.  A panic in `write_png` on a
/// thread of the pool must do no more than the same panic in `write_image` would: nothing at all if the image is never
/// written, and otherwise its message and the end of the process when `write_image` comes to it.  So the job is marked as
/// one that came to nothing, which makes `write_image` call `write_png` itself, and this thread stops here for good, the
/// hook unreturned.  On any other thread, and in a second part, which is the deflate workers' own code, this returns.
pub fn panic_on_a_picture_thread() {
    let cell = FIRST_PART.try_with(|c| c.try_borrow_mut().ok().and_then(|mut c| c.take())).ok().flatten();
    if let Some(cell) = cell {
        *lock(&cell.state) = State::Failed;
        cell.done.notify_all();
        loop {
            std::thread::park();
        }
    }
}

/// The first part: `None` for an error, which is `write_image`'s to find again.
fn first_part(job: &Job) -> Option<Made> {
    #[cfg(test)]
    assert!(!job.panics, "a test asked for this");
    let mut slots = SlotAlloc::default();
    let mut out = png::write_png(&job.info, &job.data, &job.params, &mut slots).ok()?;
    let streams = if job.level > 0 { take_bodies(&mut out.ops, job.min_body, job.level) } else { Vec::new() };
    Some(Made { out, slots: slots.len() as u32, streams })
}

/// Takes out of `ops` the body of each stream that is one piece of `min_body` bytes or more, leaving its
/// `Op::BeginStream` and `Op::EndStream` side by side.  The answer has an entry for each `Op::BeginStream`, or none at all.
fn take_bodies(ops: &mut Vec<Op>, min_body: usize, level: i32) -> Vec<Option<Arc<StreamCell>>> {
    let mut streams = Vec::new();
    let mut any = false;
    let mut i = 0;
    while i < ops.len() {
        if matches!(ops[i], Op::BeginStream) {
            let whole = i + 2 < ops.len() && matches!(&ops[i + 1], Op::Puts(b) if b.len() >= min_body) && matches!(ops[i + 2], Op::EndStream);
            if whole {
                let Op::Puts(body) = ops.remove(i + 1) else { unreachable!() };
                streams.push(Some(Arc::new(StreamCell::new(body, level))));
                any = true;
            } else {
                streams.push(None);
            }
        }
        i += 1;
    }
    if any { streams } else { Vec::new() }
}

fn worker(shared: Arc<Shared>) {
    let mut hands = Hands::default();
    loop {
        let cell = {
            let mut q = lock(&shared.queue);
            loop {
                if q.closing {
                    return;
                }
                if let Some(c) = q.jobs.pop_front() {
                    break c;
                }
                q.idle += 1;
                q = wait(&shared.work, q);
                q.idle -= 1;
            }
        };
        run(&cell, &mut hands);
    }
}

/// A job, if it is still wanted: its first part, and then its second for as long as it is.
fn run(cell: &Arc<Cell>, hands: &mut Hands) {
    let job = {
        let mut s = lock(&cell.state);
        match core::mem::replace(&mut *s, State::Running) {
            State::Queued(job) => job,
            other => {
                // The engine took it first, or dropped it.
                *s = other;
                return;
            }
        }
    };
    // From here until the state is set a `take` may be waiting.  A panic that unwinds sets it as it passes; one that
    // aborts comes to `panic_on_a_picture_thread` first, if the program's hook calls that.
    struct Watch<'a>(&'a Cell, bool);
    impl Drop for Watch<'_> {
        fn drop(&mut self) {
            let _ = FIRST_PART.try_with(|c| c.try_borrow_mut().map(|mut c| c.take()));
            if self.1 {
                *lock(&self.0.state) = State::Failed;
                self.0.done.notify_all();
            }
        }
    }
    FIRST_PART.with(|c| *c.borrow_mut() = Some(Arc::clone(cell)));
    let mut watch = Watch(cell, true);
    let made = first_part(&job);
    drop(job);
    let mut streams = Vec::new();
    {
        let mut s = lock(&cell.state);
        // Dropped meanwhile: what was made goes at once, and nothing follows.
        *s = if cell.cancelled.load(Ordering::SeqCst) {
            State::Taken
        } else if let Some(made) = made {
            streams.extend(made.streams.iter().flatten().cloned());
            State::Done(made)
        } else {
            State::Failed
        };
        watch.1 = false;
    }
    drop(watch);
    cell.done.notify_all();
    for stream in streams {
        if cell.cancelled.load(Ordering::SeqCst) {
            break;
        }
        stream.deflate(hands);
    }
}

impl Pool {
    /// A pool of at most `max_threads`, none of them started.
    pub fn new(max_threads: usize) -> Pool {
        Pool { shared: Arc::default(), threads: 0, max_threads, held: Arc::default() }
    }

    /// Whether a job that stands for `bytes` may be added.
    pub fn has_room(&self, bytes: usize) -> bool {
        self.max_threads > 0 && self.held.load(Ordering::Relaxed) + bytes <= BUDGET
    }

    /// A job for `write_png(info, data, params)`, with its streams deflated at `level` if that is above 0: those whose
    /// body is one piece of `min_body` bytes or more.  `key` is `params` as the ticket shows it, and `bytes` what the job
    /// stands for in [`BUDGET`].
    #[allow(clippy::too_many_arguments)]
    pub fn submit(&mut self, info: PngInfo, data: Arc<Vec<u8>>, params: PngParams, key: [i32; 7], level: i32, min_body: usize, bytes: usize) -> Ticket {
        let job = Job {
            info,
            data: Arc::clone(&data),
            params,
            level,
            min_body,
            #[cfg(test)]
            panics: false,
        };
        self.queue(job, data, key, bytes)
    }

    fn queue(&mut self, job: Job, data: Arc<Vec<u8>>, key: [i32; 7], bytes: usize) -> Ticket {
        let level = job.level;
        let cell = Arc::new(Cell { state: Mutex::new(State::Queued(Box::new(job))), done: Condvar::new(), cancelled: AtomicBool::new(false) });
        let mut q = lock(&self.shared.queue);
        q.jobs.push_back(Arc::clone(&cell));
        let (idle, waiting) = (q.idle, q.jobs.len());
        drop(q);
        if idle > 0 {
            self.shared.work.notify_one();
        }
        // A thread that has been woken counts as idle until it runs, so the queue's length says more than `idle` does.
        if waiting > idle && self.threads < self.max_threads {
            let shared = Arc::clone(&self.shared);
            if std::thread::Builder::new().name("picture".into()).spawn(move || worker(shared)).is_ok() {
                self.threads += 1;
            }
        }
        self.held.fetch_add(bytes, Ordering::Relaxed);
        Ticket { cell, data, key, level, bytes, held: Arc::clone(&self.held), taken: false }
    }
}

impl Drop for Pool {
    /// The threads end when they have done what they are in, and what is queued is not begun.  A stream of a job the
    /// engine has taken is then the engine's to deflate, as `StreamCell::take_body` gives it back.
    fn drop(&mut self) {
        let mut q = lock(&self.shared.queue);
        q.closing = true;
        q.jobs.clear();
        drop(q);
        self.shared.work.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstex_image::png::Kernels;
    use rstex_pdfio::{DeflatePool, Deflater, LEVEL_CONTENT};

    const MIN_BODY: usize = 16384;

    fn crc32(data: &[u8]) -> u32 {
        let mut c = !0u32;
        for &b in data {
            c ^= b as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            }
        }
        !c
    }

    /// An RGBA PNG of 8 bits, which `write_png` has to decode and split into two streams: the colours, 3 bytes a pixel,
    /// and the `/SMask`, 1.
    fn rgba(w: u32, h: u32, seed: u32) -> Vec<u8> {
        fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
            out.extend_from_slice(&(data.len() as u32).to_be_bytes());
            let start = out.len();
            out.extend_from_slice(kind);
            out.extend_from_slice(data);
            let crc = crc32(&out[start..]);
            out.extend_from_slice(&crc.to_be_bytes());
        }
        let mut raw = Vec::with_capacity((h * (1 + 4 * w)) as usize);
        let mut x = seed.wrapping_mul(0x9E37_79B9) | 1;
        for y in 0..h {
            raw.push(0);
            for i in 0..w {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                raw.extend_from_slice(&[(i + y) as u8, (x >> 8) as u8 & 0xF0, (i * y) as u8, (x >> 24) as u8 | 1]);
            }
        }
        let mut z = Vec::new();
        rstex_pdfio::deflate(&raw, 6, &mut z);
        let mut ihdr = [w.to_be_bytes(), h.to_be_bytes()].concat();
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        chunk(&mut out, b"IHDR", &ihdr);
        chunk(&mut out, b"IDAT", &z);
        chunk(&mut out, b"IEND", &[]);
        out
    }

    fn params() -> (PngParams, [i32; 7]) {
        let p = PngParams { pdf_major: 1, pdf_minor: 5, image_hicolor: 1, image_apply_gamma: 0, gamma: 1000, image_gamma: 2200, colorspace_ref: 0, kernels: Kernels::PLAIN };
        (p, [1, 5, 1, 0, 1000, 2200, 0])
    }

    /// What the engine has without any of this: the list, and each stream deflated at the level of a page.
    struct Literal {
        ops: Vec<Op>,
        slots: u32,
        bodies: Vec<Vec<u8>>,
        deflated: Vec<Vec<u8>>,
    }

    fn literal(data: &[u8]) -> Literal {
        let info = png::read_png_info(data).expect("a PNG");
        let mut slots = SlotAlloc::default();
        let out = png::write_png(&info, data, &params().0, &mut slots).expect("written");
        let mut bodies = Vec::new();
        for (i, op) in out.ops.iter().enumerate() {
            if matches!(op, Op::BeginStream) {
                let Op::Puts(b) = &out.ops[i + 1] else { panic!("a stream of one piece") };
                bodies.push(b.clone());
            }
        }
        let deflated = bodies
            .iter()
            .map(|b| {
                let mut z = Vec::new();
                Deflater::new(LEVEL_CONTENT).finish(b, &mut z);
                z
            })
            .collect();
        Literal { ops: out.ops, slots: slots.len() as u32, bodies, deflated }
    }

    fn submit(pool: &mut Pool, data: &Arc<Vec<u8>>, level: i32) -> Ticket {
        let info = png::read_png_info(data).expect("a PNG");
        let (p, key) = params();
        pool.submit(info, Arc::clone(data), p, key, level, MIN_BODY, data.len())
    }

    /// How `write_zip` gets one stream of a job's.
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Way {
        /// The body was taken back.
        Body,
        /// The bytes were there or waited for, with no deflate workers.
        Bytes,
        /// A slot of the deflate workers' was promised.
        Slot,
    }

    /// The engine's side of `write_image` and `write_zip` for one image, against `want`: the list with the bodies put
    /// back is the literal list, and every stream's bytes are the literal bytes.  With `workers`, a stream whose body is
    /// not to be had becomes a promised slot there, between two streams handed over, as in a file.  Says how each stream
    /// of the job's came.
    fn engine_side(t: Ticket, data: &[u8], want: &Literal, workers: Option<&mut DeflatePool>) -> Vec<Way> {
        let Some(made) = t.take() else {
            // No thread had it: the engine calls `write_png`, which is `literal`.
            return Vec::new();
        };
        assert_eq!(made.slots, want.slots);
        let mut ops = made.out.ops;
        let mut ways = Vec::new();
        let mut cells = made.streams.into_iter();
        let mut got: Vec<Option<Vec<u8>>> = Vec::new();
        let mut slots = Vec::new();
        let mut workers = workers;
        let mut i = 0;
        let mut n = 0;
        while i < ops.len() {
            if matches!(ops[i], Op::BeginStream) {
                match cells.next().flatten() {
                    Some(cell) => {
                        assert_eq!(cell.input_len, want.bodies[n].len());
                        assert!(cell.input_len >= MIN_BODY);
                        assert!(matches!(ops[i + 1], Op::EndStream), "the body is out of the list");
                        // The list as the literal call has it, for the comparison below.
                        ops.insert(i + 1, Op::Puts(want.bodies[n].clone()));
                        if let Some(body) = cell.take_body() {
                            assert_eq!(body, want.bodies[n]);
                            ways.push(Way::Body);
                            got.push(Some(want.deflated[n].clone()));
                        } else if let Some(pool) = workers.as_deref_mut() {
                            pool.submit(b"before".to_vec(), LEVEL_CONTENT);
                            cell.promised(pool.promise());
                            pool.submit(b"after".to_vec(), LEVEL_CONTENT);
                            slots.push((got.len(), slots.len() * 3 + 1));
                            ways.push(Way::Slot);
                            got.push(None);
                        } else {
                            ways.push(Way::Bytes);
                            got.push(Some(cell.bytes()));
                        }
                    }
                    None => got.push(Some(want.deflated[n].clone())),
                }
                n += 1;
            }
            i += 1;
        }
        assert_eq!(ops, want.ops, "{} bytes of PNG", data.len());
        if let Some(pool) = workers {
            let all = pool.finish_all();
            assert_eq!(all.len(), slots.len() * 3);
            for (stream, slot) in slots {
                got[stream] = Some(all[slot].clone());
            }
        }
        for (k, z) in got.iter().enumerate() {
            assert_eq!(z.as_deref(), Some(&want.deflated[k][..]), "stream {k}");
        }
        ways
    }

    /// Gives the threads a moment, by `k`: none, a yield, or as long as a small image takes.
    fn pause(k: usize) {
        match k % 4 {
            0 => {}
            1 => std::thread::yield_now(),
            2 => {
                for _ in 0..50 {
                    std::thread::yield_now();
                }
            }
            _ => std::thread::sleep(core::time::Duration::from_micros(300 * (k % 7) as u64)),
        }
    }

    #[test]
    fn bodies_are_taken_out_by_their_length_alone() {
        // 256 by 128: colours 98304, alpha 32768, both taken out.  128 by 64: colours 24576, alpha 8192, which stays.
        // 64 by 64: 12288 and 4096, and no entry at all.
        for (w, h, taken) in [(256, 128, vec![true, true]), (128, 64, vec![true, false]), (64, 64, vec![])] {
            let data = rgba(w, h, 3);
            let want = literal(&data);
            assert_eq!(want.bodies.len(), 2);
            let mut ops = want.ops.clone();
            let cells = take_bodies(&mut ops, MIN_BODY, LEVEL_CONTENT);
            assert_eq!(cells.iter().map(|c| c.is_some()).collect::<Vec<_>>(), taken, "{w} by {h}");
            assert_eq!(ops.len(), want.ops.len() - taken.iter().filter(|t| **t).count());
            for (c, b) in cells.iter().zip(&want.bodies) {
                if let Some(c) = c {
                    assert_eq!(c.take_body().as_ref(), Some(b));
                    assert_eq!(c.take_body(), None);
                }
            }
        }
        // A stream that the list ends without having begun, as a copied PNG's is, and a body in pieces: left alone.
        let mut ops = vec![Op::Puts(vec![1; 40000]), Op::EndStream, Op::BeginStream, Op::Puts(vec![2; 20000]), Op::Puts(vec![3; 20000]), Op::EndStream, Op::BeginStream];
        let before = ops.clone();
        assert!(take_bodies(&mut ops, MIN_BODY, LEVEL_CONTENT).is_empty());
        assert_eq!(ops, before);
    }

    /// The race of `take` with the thread that begins the job, and of `take_body`, `promised` and `bytes` with the thread
    /// that deflates: whoever comes first, the engine has the literal list and the literal bytes, and waits for nothing
    /// that does not come.
    #[test]
    fn take_and_claim_against_the_threads() {
        let images: Vec<Arc<Vec<u8>>> = [(256, 128), (128, 64), (64, 64), (300, 200), (160, 110)].iter().enumerate().map(|(i, &(w, h))| Arc::new(rgba(w, h, i as u32 + 1))).collect();
        let wants: Vec<Literal> = images.iter().map(|d| literal(d)).collect();
        let mut seen = std::collections::BTreeMap::new();
        let mut made = 0;
        for round in 0..120usize {
            let threads = 1 + round % 3;
            let mut pool = Pool::new(threads);
            let mut workers = if round % 2 == 0 { DeflatePool::new(1 + round % 2) } else { None };
            let level = if round % 5 == 4 { 0 } else { LEVEL_CONTENT };
            let tickets: Vec<Ticket> = (0..images.len()).map(|i| submit(&mut pool, &images[(i + round) % images.len()], level)).collect();
            pause(round);
            for (i, t) in tickets.into_iter().enumerate() {
                let k = (i + round) % images.len();
                assert!(Arc::ptr_eq(&t.data, &images[k]));
                let ways = engine_side(t, &images[k], &wants[k], workers.as_mut());
                made += !ways.is_empty() as usize;
                for w in ways {
                    *seen.entry(format!("{w:?}")).or_insert(0usize) += 1;
                }
                pause(round / 3 + i);
            }
            assert_eq!(pool.held.load(Ordering::Relaxed), 0);
        }
        // Which way each stream came is the scheduler's choice; that jobs were made ahead at all is not.
        assert!(made > 0, "no job was ever made by a thread: {seen:?}");
    }

    /// With no thread, a job is never begun, and `take` says so at once.
    #[test]
    fn no_thread_means_the_engine_does_it() {
        let data = Arc::new(rgba(128, 64, 9));
        let mut pool = Pool::new(0);
        assert!(!pool.has_room(1));
        let t = submit(&mut pool, &data, LEVEL_CONTENT);
        assert!(t.take().is_none());
    }

    /// A ticket dropped at any moment leaves nothing behind: its job is not begun, or its result goes when the thread is
    /// done, and no second part follows.  The pool's count comes back, and the pool can be dropped with jobs in it.
    #[test]
    fn dropped_tickets_take_their_jobs_with_them() {
        let data = Arc::new(rgba(256, 128, 5));
        let want = literal(&data);
        for round in 0..60usize {
            let mut pool = Pool::new(1 + round % 2);
            let tickets: Vec<Ticket> = (0..6).map(|_| submit(&mut pool, &data, LEVEL_CONTENT)).collect();
            assert_eq!(pool.held.load(Ordering::Relaxed), 6 * data.len());
            let cells: Vec<Arc<Cell>> = tickets.iter().map(|t| Arc::clone(&t.cell)).collect();
            pause(round);
            let mut kept = None;
            for (i, t) in tickets.into_iter().enumerate() {
                if i == round % 6 {
                    kept = Some(t);
                } else {
                    drop(t);
                }
                pause(round + i);
            }
            assert_eq!(pool.held.load(Ordering::Relaxed), data.len());
            // The one that was kept is whole, whatever happened around it.
            engine_side(kept.expect("one was kept"), &data, &want, None);
            assert_eq!(pool.held.load(Ordering::Relaxed), 0);
            // A dropped job's cell holds nothing, now or once its thread is done with the first part.
            for (i, c) in cells.iter().enumerate() {
                if i == round % 6 {
                    continue;
                }
                let mut s = lock(&c.state);
                while matches!(*s, State::Running) {
                    drop(s);
                    std::thread::yield_now();
                    s = lock(&c.state);
                }
                assert!(matches!(*s, State::Taken), "job {i} of round {round}");
            }
            if round % 2 == 0 {
                // With tickets out and work queued.
                let _late = submit(&mut pool, &data, LEVEL_CONTENT);
                drop(pool);
            }
        }
    }

    /// The streams of a job that was taken outlive the pool: what no thread has begun comes back as a body, and what one
    /// has begun is finished.
    #[test]
    fn a_taken_job_outlives_the_pool() {
        let data = Arc::new(rgba(300, 200, 2));
        let want = literal(&data);
        for round in 0..40usize {
            let mut pool = Pool::new(1);
            let t = submit(&mut pool, &data, LEVEL_CONTENT);
            pause(round + 2);
            let Some(made) = t.take() else { continue };
            drop(pool);
            pause(round);
            for (n, cell) in made.streams.iter().enumerate() {
                let cell = cell.as_ref().expect("both are long");
                let z = match cell.take_body() {
                    Some(body) => {
                        assert_eq!(body, want.bodies[n]);
                        continue;
                    }
                    None => cell.bytes(),
                };
                assert_eq!(z, want.deflated[n]);
            }
        }
    }

    /// An error of `write_png` on a thread is not handed over: `take` says `None`, and the engine's own call gives it.
    #[test]
    fn an_error_is_left_to_the_engine() {
        let mut data = rgba(128, 64, 4);
        // The IDAT's zlib stream, broken after its header: the rows cannot be read.
        let at = data.windows(4).position(|w| w == b"IDAT").expect("an IDAT") + 6;
        for b in &mut data[at..at + 24] {
            *b = 0xFF;
        }
        let data = Arc::new(data);
        let info = png::read_png_info(&data).expect("the header is whole");
        let mut slots = SlotAlloc::default();
        assert!(png::write_png(&info, &data, &params().0, &mut slots).is_err());
        for round in 0..20usize {
            let mut pool = Pool::new(1);
            let t = submit(&mut pool, &data, LEVEL_CONTENT);
            pause(round + 2);
            assert!(t.take().is_none());
        }
    }

    /// A panic in the first part, in a build that unwinds: `take` does not wait for ever, and says `None`.
    #[test]
    fn a_panic_in_the_first_part_is_left_to_the_engine() {
        let data = Arc::new(rgba(128, 64, 6));
        for round in 0..10usize {
            let mut pool = Pool::new(1);
            let info = png::read_png_info(&data).expect("a PNG");
            let (p, key) = params();
            let job = Job { info, data: Arc::clone(&data), params: p, level: LEVEL_CONTENT, min_body: MIN_BODY, panics: true };
            let t = pool.queue(job, Arc::clone(&data), key, 1);
            // The thread has to have begun it: a job that is taken before that never panics, and the thread lives on.
            while matches!(*lock(&t.cell.state), State::Queued(_)) {
                std::thread::yield_now();
            }
            pause(round + 2);
            assert!(t.take().is_none());
            // The thread is gone, and a later job is the engine's.
            let t = submit(&mut pool, &data, LEVEL_CONTENT);
            pause(3);
            assert!(t.take().is_none());
        }
    }

    /// What a program built with `panic = "abort"` has instead: its hook stops the thread, and `take` says `None`.
    #[test]
    fn the_hook_stops_a_picture_thread_and_no_other() {
        // On this thread, which is no picture thread, it returns.
        panic_on_a_picture_thread();
        let cell = Arc::new(Cell { state: Mutex::new(State::Running), done: Condvar::new(), cancelled: AtomicBool::new(false) });
        let c = Arc::clone(&cell);
        std::thread::spawn(move || {
            FIRST_PART.with(|f| *f.borrow_mut() = Some(c));
            panic_on_a_picture_thread();
            unreachable!("it does not return there");
        });
        let t = Ticket { cell, data: Arc::default(), key: [0; 7], level: 0, bytes: 0, held: Arc::default(), taken: false };
        assert!(t.take().is_none());
    }
}
