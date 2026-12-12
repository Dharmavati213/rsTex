//! Parallel PNG encoding: runs `write_png` on a worker thread from `\pdfximage` and collects it at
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
