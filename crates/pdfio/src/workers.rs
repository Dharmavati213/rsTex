//! Parallel worker pool for deflating whole PDF and SyncTeX streams.

use crate::flate::{Deflater, gzip_member};
use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};

const MAX_QUEUED_BYTES: usize = 64 << 20;
const MAX_SPARE: usize = 16;
const ZLIB: usize = 0;
const GZIP: usize = 1;

struct Job { kind: usize, slot: usize, input: Vec<u8>, level: i32 }

#[derive(Default)]
struct State {
    queue: VecDeque<Job>,
    queued_bytes: usize,
    done: [Vec<Option<Vec<u8>>>; 2],
    unfinished: [usize; 2],
    spare: Vec<Vec<u8>>,
    idle: usize,
    closing: bool,
    lost: bool,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    work: Condvar,
    slot_done: Condvar,
}

#[derive(Default)]
pub struct Hands {
    deflater: Option<Deflater>,
    scratch: Vec<u8>,
}

impl Hands {
    fn deflate(&mut self, job: &Job) -> Vec<u8> {
        if job.kind == GZIP {
            self.scratch.clear();
            gzip_member(&mut self.deflater, &job.input, job.level, &mut self.scratch);
            self.scratch.as_slice().to_vec()
        } else {
            self.zlib(&job.input, job.level)
        }
    }

    pub fn zlib(&mut self, input: &[u8], level: i32) -> Vec<u8> {
        self.scratch.clear();
        Deflater::whole(&mut self.deflater, input, level, &mut self.scratch);
        self.scratch.as_slice().to_vec()
    }
}

impl Shared {
    fn finished(&self, job: Job, out: Vec<u8>) {
        let Job { kind, slot, mut input, .. } = job;
        let mut s = self.state.lock().expect("no thread panics holding this");
        s.done[kind][slot] = Some(out);
        s.unfinished[kind] -= 1;
        if s.spare.len() < MAX_SPARE { input.clear(); s.spare.push(input); }
        drop(s);
        self.slot_done.notify_one();
    }
}

fn worker(shared: Arc<Shared>) {
    let mut hands = Hands::default();
    loop {
        let job = {
            let mut s = shared.state.lock().expect("no thread panics holding this");
            loop {
                if s.closing { return; }
                if let Some(job) = s.queue.pop_front() { s.queued_bytes -= job.input.len(); break job; }
                s.idle += 1;
                s = shared.work.wait(s).expect("no thread panics holding this");
                s.idle -= 1;
            }
        };
        let out = hands.deflate(&job);
        shared.finished(job, out);
    }
}

pub struct Promise { shared: Arc<Shared>, slot: usize, kept: bool }

impl Promise {
    pub fn keep(mut self, out: Vec<u8>) {
        self.kept = true;
        let mut s = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        s.done[ZLIB][self.slot] = Some(out);
        s.unfinished[ZLIB] -= 1;
        drop(s);
        self.shared.slot_done.notify_one();
    }
}

impl Drop for Promise {
    fn drop(&mut self) {
        if !self.kept {
            self.shared.state.lock().unwrap_or_else(|e| e.into_inner()).lost = true;
            self.shared.slot_done.notify_one();
        }
    }
}

pub struct DeflatePool {
    shared: Arc<Shared>,
    threads: usize,
    max_threads: usize,
    hands: Hands,
}

impl DeflatePool {
    pub fn new(max_threads: usize) -> Option<DeflatePool> {
        let mut pool = DeflatePool { shared: Arc::default(), threads: 0, max_threads, hands: Hands::default() };
        (max_threads > 0 && pool.start_thread()).then_some(pool)
    }

    fn start_thread(&mut self) -> bool {
        let shared = Arc::clone(&self.shared);
        let started = std::thread::Builder::new().name("deflate".into()).spawn(move || worker(shared)).is_ok();
        self.threads += started as usize;
        started
    }

    pub fn input_buffer(&mut self) -> Vec<u8> {
        self.shared.state.lock().expect("no thread panics holding this").spare.pop().unwrap_or_default()
    }

    pub fn submit(&mut self, input: Vec<u8>, level: i32) { self.hand_over(ZLIB, input, level); }
    pub fn submit_gzip(&mut self, input: Vec<u8>, level: i32) { self.hand_over(GZIP, input, level); }

    fn hand_over(&mut self, kind: usize, input: Vec<u8>, level: i32) {
        let mut s = self.shared.state.lock().expect("no thread panics holding this");
        let slot = s.done[kind].len();
        s.done[kind].push(None);
        s.unfinished[kind] += 1;
        s.queued_bytes += input.len();
        s.queue.push_back(Job { kind, slot, input, level });
        let (idle, queued, too_long) = (s.idle, s.queue.len(), s.queued_bytes > MAX_QUEUED_BYTES);
        drop(s);
        if idle > 0 {
            self.shared.work.notify_one();
        } else if self.threads < self.max_threads && (self.threads < 2 || queued >= 2) {
            self.start_thread();
        }
        if too_long { self.help(); }
    }

    pub fn promise(&mut self) -> Promise {
        let mut s = self.shared.state.lock().expect("no thread panics holding this");
        let slot = s.done[ZLIB].len();
        s.done[ZLIB].push(None);
        s.unfinished[ZLIB] += 1;
        Promise { shared: Arc::clone(&self.shared), slot, kept: false }
    }

    fn help(&mut self) -> bool {
        let job = {
            let mut s = self.shared.state.lock().expect("no thread panics holding this");
            let Some(job) = s.queue.pop_front() else { return false };
            s.queued_bytes -= job.input.len();
            job
        };
        let out = self.hands.deflate(&job);
        self.shared.finished(job, out);
        true
    }

    pub fn finish_all(&mut self) -> Vec<Vec<u8>> { self.finish(ZLIB) }
    pub fn finish_gzip(&mut self) -> Vec<Vec<u8>> { self.finish(GZIP) }

    fn finish(&mut self, kind: usize) -> Vec<Vec<u8>> {
        while self.help() {}
        let mut s = self.shared.state.lock().expect("no thread panics holding this");
        while s.unfinished[kind] > 0 {
            assert!(!s.lost, "a thread that had promised a stream is gone");
            s = self.shared.slot_done.wait(s).expect("no thread panics holding this");
        }
        core::mem::take(&mut s.done[kind]).into_iter().map(|d| d.expect("all are done")).collect()
    }
}

impl Drop for DeflatePool {
    fn drop(&mut self) {
        self.shared.state.lock().expect("no thread panics holding this").closing = true;
        self.shared.work.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flate::{LEVEL_CONTENT, LEVEL_FONTFILE, LEVEL_SYNCTEX, inflate};

    fn sample(seed: u64, len: usize) -> Vec<u8> {
        let (mut x, mut v) = (seed.wrapping_mul(0x9E3779B97F4A7C15) | 1, Vec::with_capacity(len));
        while v.len() < len {
            x ^= x << 13; x ^= x >> 7; x ^= x << 17;
            let word = b"BT /F12 9.9626 Tf 72 720 Td [(hello)-333(world)]TJ ET\n";
            v.extend_from_slice(&word[(x % word.len() as u64) as usize..]);
            v.push((x >> 40) as u8);
        }
        v.truncate(len);
        v
    }

    #[test]
    fn pool_order_reproducibility_and_kinds() {
        assert!(DeflatePool::new(0).is_none());
        let inputs: Vec<(Vec<u8>, i32)> = (0..64u64)
            .map(|i| (sample(i + 1, (i as usize * 977) % 40_000), if i % 7 == 0 { LEVEL_FONTFILE } else { LEVEL_CONTENT }))
            .collect();
        let mut pool = DeflatePool::new(2).expect("threads");
        assert!(pool.finish_all().is_empty());
        for (input, level) in &inputs {
            let mut b = pool.input_buffer();
            b.extend_from_slice(input);
            pool.submit(b, *level);
            pool.submit_gzip(input.clone(), LEVEL_SYNCTEX);
        }
        let members = pool.finish_gzip();
        let streams = pool.finish_all();
        let mut one = None;
        for (((input, level), z), gz) in inputs.iter().zip(&streams).zip(&members) {
            let (mut whole, mut here, mut back) = (Vec::new(), Vec::new(), Vec::new());
            Deflater::new(*level).finish(input, &mut whole);
            gzip_member(&mut one, input, LEVEL_SYNCTEX, &mut here);
            assert_eq!(z, &whole);
            assert_eq!(gz, &here);
            inflate(z, &mut back).expect("valid");
            assert_eq!(&back, input);
        }
    }

    #[test]
    fn long_queue_gets_help() {
        let mut pool = DeflatePool::new(1).expect("a thread");
        let big = vec![7u8; 8 << 20];
        for _ in 0..10 { pool.submit(big.clone(), LEVEL_FONTFILE); }
        let got = pool.finish_all();
        assert_eq!(got.len(), 10);
        assert!(got.iter().all(|z| *z == got[0]));
    }
}
