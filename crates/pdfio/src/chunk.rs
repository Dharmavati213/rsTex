//! Chunked PDF output buffer with in-memory patching and no seek-back.

const CHUNK: usize = 1 << 20;
const INITIAL_CHUNK: usize = 512;
const SHRINK_THRESHOLD: usize = 64 << 10;
const MAX_IOVEC: usize = 1024;

#[derive(Default)]
pub struct ChunkWriter {
    chunks: Vec<Vec<u8>>,
    starts: Vec<u64>,
    total: u64,
    writable: bool,
}

impl ChunkWriter {
    pub fn new() -> ChunkWriter { ChunkWriter::default() }

    #[inline]
    pub fn offset(&self) -> i64 { self.total as i64 }

    #[inline]
    fn room(&mut self, need: usize) -> &mut Vec<u8> {
        let fits = self.writable && self.chunks.last().is_some_and(|c| c.len().saturating_add(need) <= CHUNK);
        if fits {
            let c = self.chunks.last_mut().expect("just checked");
            let target = c.len() + need;
            if target > c.capacity() {
                c.reserve_exact(target.next_power_of_two().min(CHUNK) - c.len());
            }
            return c;
        }
        self.starts.push(self.total);
        let cap = if need >= CHUNK { need } else { need.max(INITIAL_CHUNK).next_power_of_two().min(CHUNK) };
        self.chunks.push(Vec::with_capacity(cap));
        self.writable = need < CHUNK;
        self.chunks.last_mut().expect("just made sure")
    }

    #[inline]
    pub fn write(&mut self, s: &[u8]) {
        if s.is_empty() { return; }
        self.room(s.len()).extend_from_slice(s);
        self.total += s.len() as u64;
    }

    pub fn push_chunk(&mut self, chunk: Vec<u8>) {
        if chunk.is_empty() { return; }
        self.starts.push(self.total);
        self.total += chunk.len() as u64;
        self.chunks.push(chunk);
        self.writable = false;
    }

    pub fn reserve_chunk(&mut self) -> usize {
        if let Some(c) = self.chunks.last_mut() {
            if c.capacity() >= SHRINK_THRESHOLD && c.capacity() > c.len().saturating_mul(2) {
                c.shrink_to_fit();
            }
        }
        self.writable = false;
        self.starts.push(self.total);
        self.chunks.push(Vec::new());
        self.chunks.len() - 1
    }

    pub fn fill_reserved(&mut self, filled: impl IntoIterator<Item = (usize, Vec<u8>)>) {
        for (place, chunk) in filled {
            debug_assert!(self.chunks[place].is_empty());
            self.chunks[place] = chunk;
        }
        let mut at = 0;
        for (start, chunk) in self.starts.iter_mut().zip(&self.chunks) {
            *start = at;
            at += chunk.len() as u64;
        }
        self.total = at;
    }

    pub fn patch(&mut self, offset: u64, s: &[u8]) {
        assert!(offset + s.len() as u64 <= self.total, "patch at {offset} of {} bytes past the end {}", s.len(), self.total);
        if s.is_empty() { return; }
        let mut i = self.starts.partition_point(|&st| st <= offset) - 1;
        let mut at = (offset - self.starts[i]) as usize;
        let mut rest = s;
        while !rest.is_empty() {
            let c = &mut self.chunks[i];
            let take = rest.len().min(c.len() - at);
            c[at..at + take].copy_from_slice(&rest[..take]);
            rest = &rest[take..];
            i += 1;
            at = 0;
        }
    }

    pub fn write_to<W: std::io::Write>(&self, w: &mut W) -> std::io::Result<()> {
        use std::io::{Error, ErrorKind, IoSlice};
        for group in self.chunks.chunks(MAX_IOVEC) {
            let mut slices: Vec<IoSlice> = group.iter().map(|c| IoSlice::new(c)).collect();
            let mut rest = &mut slices[..];
            IoSlice::advance_slices(&mut rest, 0);
            while !rest.is_empty() {
                match w.write_vectored(rest) {
                    Ok(0) => return Err(Error::from(ErrorKind::WriteZero)),
                    Ok(n) => IoSlice::advance_slices(&mut rest, n),
                    Err(e) if e.kind() == ErrorKind::Interrupted => {}
                    Err(e) => return Err(e),
                }
            }
        }
        Ok(())
    }

    pub fn contents(&self) -> Vec<u8> { self.chunks.concat() }

    pub fn for_each_from(&self, from: u64, mut f: impl FnMut(&[u8])) {
        let first = self.starts.partition_point(|&st| st <= from).saturating_sub(1);
        for (start, c) in self.starts[first..].iter().zip(&self.chunks[first..]) {
            if start + c.len() as u64 > from {
                f(&c[from.saturating_sub(*start) as usize..]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vectored_write_and_for_each_from() {
        struct Slow(Vec<u8>, usize);
        impl std::io::Write for Slow {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                let n = b.len().min(self.1);
                self.0.extend_from_slice(&b[..n]);
                Ok(n)
            }
            fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
        }
        let mut w = ChunkWriter::new();
        let mut want = Vec::new();
        for i in 0..2 * MAX_IOVEC {
            let chunk = vec![i as u8; i % 7];
            want.extend_from_slice(&chunk);
            w.push_chunk(chunk);
            let p = w.reserve_chunk();
            w.fill_reserved([(p, Vec::new())]);
        }
        let mut slow = Slow(Vec::new(), 3);
        w.write_to(&mut slow).unwrap();
        assert_eq!(slow.0, want);
        assert_eq!(w.contents(), want);
        let mut p = ChunkWriter::new();
        p.write(b"one ");
        p.push_chunk(b"two ".to_vec());
        p.write(b"three ");
        p.push_chunk(b"four".to_vec());
        let whole = p.contents();
        for from in 0..=whole.len() {
            let mut got = Vec::new();
            p.for_each_from(from as u64, |b| got.extend_from_slice(b));
            assert_eq!(got, &whole[from..]);
        }
    }

    #[test]
    fn reserve_push_and_cross_chunk_patch() {
        let mut p = ChunkWriter::new();
        p.write(b"head ");
        let d = p.offset() as u64;
        p.write(b"   ");
        let a = p.reserve_chunk();
        assert!(p.chunks[0].capacity() < CHUNK);
        p.write(b" middle ");
        let e = p.offset() as u64;
        p.write(b"  ");
        let (b, c) = (p.reserve_chunk(), p.reserve_chunk());
        p.patch(d, b"xyz");
        p.patch(e, b"pq");
        p.patch(9, b"M");
        p.fill_reserved([(a, b"AAAA".to_vec()), (b, Vec::new()), (c, b"CC".to_vec())]);
        p.write(b" tail");
        assert_eq!(p.contents(), b"head xyzAAAA Middle pqCC tail");
        let mut q = ChunkWriter::new();
        q.write(&vec![b'a'; CHUNK]);
        q.write(&vec![b'b'; 10]);
        assert_eq!(q.chunks.len(), 2);
        q.patch(CHUNK as u64 - 2, b"WXYZ");
        assert_eq!(&q.contents()[CHUNK - 3..CHUNK + 3], b"aWXYZb");
    }

    #[test]
    #[should_panic(expected = "past the end")]
    fn patch_past_end_panics() {
        let mut p = ChunkWriter::new();
        p.write(b"abc");
        p.patch(2, b"xy");
    }

    #[test]
    fn matches_flat_buffer() {
        let mut x = 88172645463325252u64;
        let mut next = |m: u64| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; x % m };
        let (mut p, mut flat) = (ChunkWriter::new(), Vec::new());
        for step in 0..1000u64 {
            let byte = (step % 251) as u8;
            if next(3) != 0 {
                let n = if next(50) == 0 { next(1 << 19) } else { next(300) } as usize;
                let data = vec![byte; n];
                p.write(&data);
                flat.extend_from_slice(&data);
            } else if !flat.is_empty() {
                let at = next(flat.len() as u64) as usize;
                let n = (next(4000) as usize).min(flat.len() - at);
                let v = vec![byte; n];
                p.patch(at as u64, &v);
                flat[at..at + n].copy_from_slice(&v);
            }
            assert_eq!(p.offset() as usize, flat.len());
        }
        assert_eq!(p.contents(), flat);
    }
}
