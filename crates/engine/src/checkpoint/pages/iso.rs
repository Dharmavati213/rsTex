//! Two states that differ only in where things lie, DESIGN.md section 7.  After an edit that makes a page hold a node more or a token less, `get_node`, `get_avail` and the token heap hand out other
//! places from then on, for good: the state a later page boundary finds is the last run's in all that TeX can tell, and in few of its bytes.  This is the test for that: a walk of both states at once,
//! from every place outside `mem` and the token heap that holds a pointer into them, which pairs each node and each token list of this run with one of the last run's and compares what the two hold.
//!
//! **What makes the answer safe.**  The walk is told nothing it does not check:
//! - a place it has no type for is compared as bytes, by `rejoin.rs`, so a pointer nobody has listed stops the rejoin when its two values differ;
//! - and when they are equal, the node or list it points to must not be one the walk has paired with another place.  A one-word node and a token list have numbers that hardly anything else
//!   comes to, so every word outside the typed places that holds the number of one that moved stops the rejoin too ([`Trace::collisions`]).  A node of more words has a small number, which any
//!   count may be: against a pointer to one that nobody listed stand the list of TeX's own variables in [`Trace::variables`], and that no module of this crate keeps a node of its own;
//! - every node and every block that is in use is either reached or in no list at all, [`Trace::account`]: what was seen and what is in no list add up to `var_used` and `dyn_used`, which the
//!   two runs have the same, and a word in no list that both runs have at one place holds the same in both.  So a root that is missing from the list, with all that hangs on it, shows as words
//!   in no list, and stops the rejoin where the two runs have them at one place and they differ; where they have them at other places the variable that owns them has two values;
//! - a kind of node, a group or a mode that the walk has no table for stops it.
//!
//! **Halves that hold nothing.**  `set_sc` and `set_int` write half a word, and many a node has words that nothing writes at all: there the other half is what the node's last life left, which is
//! another node's in the other run.  Each table below says of every half whether it is compared, followed or passed by.  The feature `stale_marks` holds the tables against the engine: with it
//! `get_node` leaves a mark in every half it does not set, and [`Tex::pages_iso_audit`], which `RSTEX_ISO_AUDIT` runs at every record, walks the state against itself and says of each half that is
//! compared and holds the mark, and of each that is passed by and does not.
//!
//! **What the run goes on from.**  The last run's state, as it was: `rejoin.rs` writes the pages that differ as that run had them.  It is a state TeX was in, so nothing in it has to be put right; what
//! it leaves other than a run from the start would is where `mem` and the heap were filled to, which the log's line on the words of memory shows.

use super::*;
use std::collections::HashSet;
use crate::toks::{CLASS_CAP, NUM_CLASSES, TOKS_FIRST_FREE};
use std::hash::{BuildHasherDefault, Hasher};

const MEM: usize = core::mem::offset_of!(Tex, mem);
const TOKS: usize = core::mem::offset_of!(Tex, toks);
const EQTB: usize = core::mem::offset_of!(Tex, eqtb);

macro_rules! at {
    ($($f:tt)+) => { core::mem::offset_of!(Tex, $($f)+) };
}

/// A hash for numbers of places, which are spread well enough for a multiplication to do.
#[derive(Default)]
pub(super) struct PlaceHasher(u64);

impl Hasher for PlaceHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ b as u64).wrapping_mul(0x100_0000_01B3);
        }
    }
    fn write_i32(&mut self, v: i32) {
        self.0 = (v as u32 as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(29);
    }
    fn write_usize(&mut self, v: usize) {
        self.0 = (v as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(29);
    }
}

type Places = HashMap<i32, i32, BuildHasherDefault<PlaceHasher>>;

/// The pages of the image that the last run had otherwise than this run has them now.
pub(super) struct OldPages {
    table: Vec<u32>,
    pages: Vec<u8>,
}

impl OldPages {
    pub(super) fn new(limit: usize) -> OldPages {
        OldPages { table: vec![0; limit / PAGE + 1], pages: Vec::new() }
    }

    /// The page at `at`, a multiple of `PAGE`.
    pub(super) fn put(&mut self, at: usize, bytes: &[u8]) {
        let i = self.pages.len() / PAGE;
        self.pages.extend_from_slice(bytes);
        self.pages.resize((i + 1) * PAGE, 0);
        self.table[at / PAGE] = i as u32 + 1;
    }

    pub(super) fn page(&self, at: usize) -> Option<&[u8]> {
        match self.table[at / PAGE] {
            0 => None,
            i => Some(&self.pages[(i as usize - 1) * PAGE..i as usize * PAGE]),
        }
    }

    pub(super) fn places(&self) -> impl Iterator<Item = usize> + '_ {
        self.table.iter().enumerate().filter(|e| *e.1 != 0).map(|(k, _)| k * PAGE)
    }
}

/// One of the two states: this run's, or with `old` the last run's.
#[derive(Clone, Copy)]
struct Img<'a> {
    tex: &'a Tex,
    old: Option<&'a OldPages>,
}

impl Img<'_> {
    /// The four bytes at a multiple of four.
    #[inline(always)]
    fn at(&self, abs: usize) -> i32 {
        if let Some(o) = self.old {
            let t = o.table[abs / PAGE];
            if t != 0 {
                let i = (t as usize - 1) * PAGE + (abs & (PAGE - 1));
                return i32::from_le_bytes([o.pages[i], o.pages[i + 1], o.pages[i + 2], o.pages[i + 3]]);
            }
        }
        let b = crate::raw::image_bytes(self.tex, abs, 4);
        i32::from_le_bytes([b[0], b[1], b[2], b[3]])
    }
    /// `link(p)`, and what `.sc` and `.int` read.
    #[inline(always)]
    fn rh(&self, p: i32) -> i32 {
        self.at(MEM + 8 * p as usize)
    }
    /// `info(p)`: `type` above `subtype`.
    #[inline(always)]
    fn lh(&self, p: i32) -> i32 {
        self.at(MEM + 8 * p as usize + 4)
    }
    #[inline(always)]
    fn tok(&self, i: i32) -> i32 {
        self.at(TOKS + 4 * i as usize)
    }
    /// Whether any byte of the range is on a page that the last run had otherwise.
    fn other(&self, from: usize, to: usize) -> bool {
        match self.old {
            None => false,
            Some(o) => (from / PAGE..=(to.max(from + 1) - 1) / PAGE).any(|p| o.table[p] != 0),
        }
    }
}

/// What a pointer points to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum K {
    /// A list of nodes through `link`: boxes, glue, characters and the rest of what a list holds.
    List,
    /// A one-word node whose `info` nothing sets, and the list behind it: the head of a list in the making.
    Head,
    /// A list of one-word nodes whose `info` is a number.
    Ones,
    /// One character node, as a margin kern holds.
    Char,
    /// A glue specification, which counts its references.
    Glue,
    /// A token list: a block of the heap.
    Tok,
    /// A PDF action, which counts its references.
    Action,
    /// What `\parshape` or one of e-TeX's arrays of penalties holds.
    Shape,
    /// The stack of conditions.
    Cond,
    /// An index node of a sparse array, so many levels down.
    SaIndex(u8),
    /// An element of a sparse array.
    SaElem,
    /// The saved elements of a sparse array, of one level.
    SaChain,
    /// A node that something else owns: by the end the walk has to have paired the two.
    Alias,
}

/// What half a word holds.
#[derive(Clone, Copy)]
enum H {
    /// Something to compare.
    D,
    /// Nothing: no code reads it before writing it.
    U,
    /// Nothing, though something may have set it: what a node of another kind left when its type was changed in place, or what a routine wrote for its own use and reads no more.
    X,
    /// A pointer.
    P(K),
}
use H::{D, P, U, X};

/// A word that `.sc` or `.int` writes.
const SC: (H, H) = (D, U);
const UU: (H, H) = (U, U);
const DD: (H, H) = (D, D);

/// What the walk found, for `rejoin.rs`.
pub(super) struct Iso {
    /// The places outside `mem` and the token heap where the two runs differ and may: a pointer that was followed, or a half that holds nothing.
    pub typed: HashSet<usize, BuildHasherDefault<PlaceHasher>>,
    /// Ranges of the image that hold nothing: the stale tops of the stacks, and what says where memory is free.
    pub dead: Vec<(usize, usize)>,
    /// Words of nodes, one-word nodes, cells of the heap, places that are not the same in both.
    pub seen: (i64, i64, i64, usize),
    /// Under `stale_marks`: what the tables say that the marks do not.
    pub notes: Vec<(String, u32)>,
}

type R = Result<(), String>;

struct Trace<'a> {
    tex: &'a Tex,
    n: Img<'a>,
    o: Img<'a>,
    audit: bool,
    fwd: Places,
    back: Places,
    tfwd: Places,
    tback: Places,
    work: Vec<(K, i32, i32)>,
    aliases: Vec<(i32, i32)>,
    typed: HashSet<usize, BuildHasherDefault<PlaceHasher>>,
    dead: Vec<(usize, usize)>,
    lo_words: i64,
    /// Each node of more words than one that was seen, and its size.
    lo_seen: Vec<(i32, i32)>,
    /// The nodes in the order the walk came to them, and from which of its starting points each stretch came: for a message.
    order: Vec<i32>,
    stretches: Vec<(usize, &'static str)>,
    /// What of `mem` is in use and in no list: runs of words, and one-word nodes.
    unseen: (Vec<(i32, i32)>, Vec<i32>),
    hi_nodes: i64,
    tok_cells: i64,
    /// `lo_mem_max`, `hi_mem_min` and `toks_top` of each.
    lim_n: (i32, i32, i32),
    lim_o: (i32, i32, i32),
    notes: HashMap<String, u32>,
    /// What stopped the walk will stop it at every later record.
    for_good: bool,
    /// The walk has come to `eqtb`.
    long: bool,
}

fn differ(what: &str) -> String {
    format!("the two runs differ in {what}")
}

impl<'a> Trace<'a> {
    fn new(tex: &'a Tex, old: Option<&'a OldPages>) -> Trace<'a> {
        let (n, o) = (Img { tex, old: None }, Img { tex, old });
        let lim = |i: &Img| (i.at(at!(lo_mem_max)), i.at(at!(hi_mem_min)), i.at(at!(toks_top)));
        Trace {
            tex,
            n,
            o,
            audit: old.is_none(),
            fwd: Places::default(),
            back: Places::default(),
            tfwd: Places::default(),
            tback: Places::default(),
            work: Vec::new(),
            aliases: Vec::new(),
            typed: HashSet::default(),
            dead: Vec::new(),
            lo_words: 0,
            lo_seen: Vec::new(),
            order: Vec::new(),
            stretches: Vec::new(),
            unseen: (Vec::new(), Vec::new()),
            hi_nodes: 0,
            tok_cells: 0,
            lim_n: lim(&n),
            lim_o: lim(&o),
            notes: HashMap::new(),
            for_good: false,
            long: false,
        }
    }

    /// A node of this run that the walk has seen, of so many words.
    fn lo(&mut self, a: i32, size: i64) {
        self.lo_words += size;
        self.lo_seen.push((a, size as i32));
    }

    /// The words of `mem` below `MEM_SPLIT` that are in use in one of the states and that the walk has not seen there: `(first, how many)`, in order.
    fn unseen_lo(&self, old: bool) -> Result<Vec<(i32, i32)>, String> {
        let (img, lim) = if old { (self.o, self.lim_o) } else { (self.n, self.lim_n) };
        let mut known: Vec<(i32, i32)> = if old { self.lo_seen.iter().map(|&(a, size)| (self.fwd[&a], size)).collect() } else { self.lo_seen.clone() };
        let rover = img.at(at!(rover));
        let mut p = rover;
        loop {
            if p <= LO_MEM_STAT_MAX || p >= lim.0 || known.len() > lim.0 as usize + 2 {
                return Err("the ring of free nodes is broken".to_string());
            }
            known.push((p, img.lh(p)));
            p = img.rh(p + 1);
            if p == rover {
                break;
            }
        }
        // And the free nodes of each size, `Tex::free_node`.
        for size in 1..crate::mem::SIZED {
            let mut p = img.at(at!(v_mem.sized) + 4 * size as usize);
            while p != NULL {
                if p <= LO_MEM_STAT_MAX || p >= lim.0 || known.len() > lim.0 as usize + 2 {
                    return Err("a list of free nodes is broken".to_string());
                }
                known.push((p, size));
                p = img.rh(p);
            }
        }
        known.sort_unstable();
        let mut gaps = Vec::new();
        let mut at = LO_MEM_STAT_MAX + 1;
        // §164: the word at `lo_mem_max` ends the memory.
        for &(a, size) in known.iter().chain([(lim.0, 1)].iter()) {
            if a < at || size <= 0 {
                return Err(format!("the node at {a} is in use twice, or in use and free: it was come to from {}", if old { "?" } else { self.whence(a) }));
            }
            if a > at {
                gaps.push((at, a - at));
            }
            at = a + size;
        }
        Ok(gaps)
    }

    /// The one-word nodes that are in use in one of the states and that the walk has not seen there, in order.
    fn unseen_hi(&self, old: bool) -> Result<Vec<i32>, String> {
        let (img, lim) = if old { (self.o, self.lim_o) } else { (self.n, self.lim_n) };
        let words = (HI_MEM_STAT_MIN - lim.1).max(0) as usize;
        let mut state = vec![0u8; words];
        let mut p = img.at(at!(avail));
        let mut free = 0;
        while p != NULL {
            if p < lim.1 || p >= HI_MEM_STAT_MIN || state[(p - lim.1) as usize] != 0 {
                return Err("the list of free one-word nodes is broken".to_string());
            }
            state[(p - lim.1) as usize] = 1;
            free += 1;
            p = img.rh(p);
        }
        let _ = free;
        for (&a, &b) in self.fwd.iter() {
            let p = if old { b } else { a };
            if p >= MEM_SPLIT && p < HI_MEM_STAT_MIN {
                if state[(p - lim.1) as usize] != 0 {
                    return Err(format!("the one-word node {p} is in use and free: it was come to from {}", self.whence(a)));
                }
                state[(p - lim.1) as usize] = 2;
            }
        }
        Ok(state.iter().enumerate().filter(|e| *e.1 == 0).map(|e| lim.1 + e.0 as i32).collect())
    }

    /// The blocks of the token heap that are in use in one of the states and that the walk has not seen there, in order, and the cells that are free.
    fn unseen_toks(&self, old: bool) -> Result<Vec<i32>, String> {
        let (img, lim) = if old { (self.o, self.lim_o) } else { (self.n, self.lim_n) };
        let mut free: HashSet<i32, BuildHasherDefault<PlaceHasher>> = HashSet::default();
        for c in 0..NUM_CLASSES {
            let mut p = img.at(at!(tok_free) + 4 * c);
            while p != 0 {
                if p < TOKS_FIRST_FREE || p >= lim.2 || !free.insert(p) {
                    return Err("the token heap's free lists are broken".to_string());
                }
                p = img.tok(p + 1);
            }
        }
        let mut out = Vec::new();
        let mut p = TOKS_FIRST_FREE;
        let mut seen = 0;
        while p < lim.2 {
            let size = CLASS_CAP[(img.tok(p) & 0xFF) as usize] + 2;
            let walked = if old { self.tback.contains_key(&p) || self.tfwd.get(&p) == Some(&p) } else { self.tfwd.contains_key(&p) };
            match (free.contains(&p), walked) {
                (true, true) => return Err(format!("the token list {p} is in use and free")),
                (false, false) => out.push(p),
                (false, true) => seen += 1,
                _ => {}
            }
            p += size;
        }
        if p != lim.2 || seen != self.tfwd.len() {
            return Err("the token heap is not what its blocks say".to_string());
        }
        Ok(out)
    }

    /// What has been put by is walked now, and is `what`'s.
    fn from(&mut self, what: &'static str) -> R {
        self.drain()?;
        self.stretches.push((self.order.len(), what));
        Ok(())
    }

    /// From which starting point the walk came to a node of this run.
    fn whence(&self, a: i32) -> &'static str {
        match self.order.iter().position(|&x| x == a) {
            Some(i) => self.stretches.iter().find(|s| s.0 > i).map_or("the last of them", |s| s.1),
            None => "none",
        }
    }

    fn note(&mut self, s: String) {
        *self.notes.entry(s).or_insert(0) += 1;
    }

    /// A half that is compared holds the mark, or one that is passed by does not.
    #[inline(always)]
    fn marked(&mut self, what: &str, k: i32, upper: bool, x: i32, compared: bool) {
        #[cfg(feature = "stale_marks")]
        if self.audit && (x == crate::raw::STALE) == compared {
            let half = if upper { "upper" } else { "lower" };
            self.note(format!("{what}, word {k} {half}: {}", if compared { "compared, and nothing set it" } else { "passed by, and something set it" }));
        }
        #[cfg(not(feature = "stale_marks"))]
        let _ = (what, k, upper, x, compared);
    }

    /// A pointer whose half holds the mark was never set.
    #[inline(always)]
    fn unset(&mut self, what: &str, k: i32, upper: bool, x: i32) -> bool {
        #[cfg(feature = "stale_marks")]
        if self.audit && x == crate::raw::STALE {
            let half = if upper { "upper" } else { "lower" };
            self.note(format!("{what}, word {k} {half}: a pointer, and nothing set it"));
            return true;
        }
        let _ = (what, k, upper, x);
        false
    }

    /// The two nodes are one from here on.  `false` if they already were.
    fn map_mem(&mut self, a: i32, b: i32) -> Result<bool, String> {
        let fixed = |p: i32| p <= LO_MEM_STAT_MAX || p >= HI_MEM_STAT_MIN;
        if (fixed(a) || fixed(b)) && a != b {
            return Err(differ("which of the fixed nodes a pointer names"));
        }
        let within = |p: i32, lim: (i32, i32, i32)| (p >= 0 && p < lim.0) || (p >= lim.1 && p <= MEM_MAX);
        if !within(a, self.lim_n) || !within(b, self.lim_o) || (a >= MEM_SPLIT) != (b >= MEM_SPLIT) {
            return Err(format!("a pointer into mem is out of it: {a} and {b}"));
        }
        let new = pair(&mut self.fwd, &mut self.back, a, b).map_err(|_| differ(&format!("which nodes are one and the same: {a} and {b}")))?;
        if new {
            self.order.push(a);
        }
        Ok(new)
    }

    /// Words `1..` of the two nodes, each half as `sh` says.
    fn words(&mut self, what: &str, a: i32, b: i32, sh: &[(H, H)]) -> R {
        let size = sh.len() as i32 + 1;
        if a + size > self.lim_n.0 + 1 || b + size > self.lim_o.0 + 1 {
            return Err(format!("{what} runs out of mem"));
        }
        for (i, &(lower, upper)) in sh.iter().enumerate() {
            let k = i as i32 + 1;
            for (h, up) in [(lower, false), (upper, true)] {
                let (x, y) = if up { (self.n.lh(a + k), self.o.lh(b + k)) } else { (self.n.rh(a + k), self.o.rh(b + k)) };
                match h {
                    D => {
                        if x != y {
                            return Err(differ(&format!("{what}, word {k}{}", if up { ", upper half" } else { "" })));
                        }
                        self.marked(what, k, up, x, true);
                    }
                    U => self.marked(what, k, up, x, false),
                    X => {}
                    P(kind) => {
                        if !self.unset(what, k, up, x) {
                            self.ptr(kind, x, y)?;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// A pointer of each run, of one kind.
    fn ptr(&mut self, k: K, a: i32, b: i32) -> R {
        match k {
            K::Tok => self.tok(a, b),
            K::Glue => self.glue(a, b),
            K::Alias => {
                if a != NULL || b != NULL {
                    self.aliases.push((a, b));
                }
                Ok(())
            }
            _ => {
                if a == NULL && b == NULL {
                    return Ok(());
                }
                if a == NULL || b == NULL {
                    return Err(differ("whether a pointer is null"));
                }
                self.work.push((k, a, b));
                Ok(())
            }
        }
    }

    /// A pointer at a place outside `mem` and the heap.
    fn root(&mut self, k: K, place: usize) -> R {
        let (a, b) = (self.n.at(place), self.o.at(place));
        if a != b {
            self.typed.insert(place);
        }
        self.ptr(k, a, b)
    }

    fn drain(&mut self) -> R {
        while let Some((k, a, b)) = self.work.pop() {
            match k {
                K::List => self.list(a, b)?,
                K::Head => {
                    if self.map_mem(a, b)? {
                        if a < MEM_SPLIT {
                            return Err("the head of a list is no one-word node".to_string());
                        }
                        let (x, y) = (self.n.lh(a), self.o.lh(b));
                        if a < HI_MEM_STAT_MIN {
                            self.hi_nodes += 1;
                            self.marked("the head of a list", 0, true, x, false);
                        }
                        let _ = y;
                        self.list(self.n.rh(a), self.o.rh(b))?;
                    }
                }
                K::Ones => {
                    let (mut a, mut b) = (a, b);
                    while a != NULL || b != NULL {
                        if a == NULL || b == NULL {
                            return Err(differ("how long a list of numbers is"));
                        }
                        if !self.map_mem(a, b)? {
                            break;
                        }
                        if a < MEM_SPLIT {
                            return Err("a list of numbers holds a node of more words".to_string());
                        }
                        let (x, y) = (self.n.lh(a), self.o.lh(b));
                        if x != y {
                            return Err(differ("a list of numbers"));
                        }
                        self.marked("a list of numbers", 0, true, x, true);
                        self.hi_nodes += 1;
                        (a, b) = (self.n.rh(a), self.o.rh(b));
                    }
                }
                K::Char => {
                    if self.map_mem(a, b)? {
                        if a < MEM_SPLIT {
                            return Err("a margin kern's character is no one-word node".to_string());
                        }
                        if self.n.lh(a) != self.o.lh(b) {
                            return Err(differ("a margin kern's character"));
                        }
                        self.hi_nodes += 1;
                    }
                }
                K::Action => self.action(a, b)?,
                K::Shape => {
                    if self.map_mem(a, b)? {
                        let (x, y) = (self.n.lh(a), self.o.lh(b));
                        if x != y || !(0..1 << 20).contains(&x) {
                            return Err(differ("how long a \\parshape is"));
                        }
                        let sh = vec![SC; 2 * x as usize];
                        self.words("a \\parshape", a, b, &sh)?;
                        self.lo(a, 2 * x as i64 + 1);
                    }
                }
                K::Cond => {
                    let (mut a, mut b) = (a, b);
                    while a != NULL || b != NULL {
                        if a == NULL || b == NULL {
                            return Err(differ("how many conditions are open"));
                        }
                        if !self.map_mem(a, b)? {
                            break;
                        }
                        if self.n.lh(a) != self.o.lh(b) {
                            return Err(differ("a condition"));
                        }
                        self.words("a condition", a, b, &[SC])?;
                        self.lo(a, IF_NODE_SIZE as i64);
                        (a, b) = (self.n.rh(a), self.o.rh(b));
                    }
                }
                K::SaIndex(depth) => {
                    if self.map_mem(a, b)? {
                        if self.n.lh(a) != self.o.lh(b) {
                            return Err(differ("an index node of a sparse array"));
                        }
                        let child = if depth < 3 { K::SaIndex(depth + 1) } else { K::SaElem };
                        self.words("an index node of a sparse array", a, b, &[(P(child), P(child)); INDEX_NODE_SIZE as usize - 1])?;
                        self.aliases.push((self.n.rh(a), self.o.rh(b)));
                        self.lo(a, INDEX_NODE_SIZE as i64);
                    }
                }
                K::SaElem => {
                    if self.map_mem(a, b)? {
                        let (x, y) = (self.n.lh(a), self.o.lh(b));
                        if x != y {
                            return Err(differ("an element of a sparse array"));
                        }
                        let i = (x >> 16) & 0xFFFF;
                        let sh: &[(H, H)] = if i < DIMEN_VAL_LIMIT {
                            &[DD, SC]
                        } else if i < MU_VAL_LIMIT {
                            &[(P(K::Glue), D)]
                        } else if i < BOX_VAL_LIMIT {
                            &[(P(K::List), D)]
                        } else if i < TOK_VAL_LIMIT {
                            &[(P(K::Tok), D)]
                        } else {
                            &[(P(K::Tok), P(K::Tok)), (P(K::Tok), P(K::Tok)), (D, P(K::Tok))]
                        };
                        self.words("an element of a sparse array", a, b, sh)?;
                        self.aliases.push((self.n.rh(a), self.o.rh(b)));
                        self.lo(a, sh.len() as i64 + 1);
                    }
                }
                K::SaChain => {
                    let (mut a, mut b) = (a, b);
                    while a != NULL || b != NULL {
                        if a == NULL || b == NULL {
                            return Err(differ("how many elements of a sparse array are saved"));
                        }
                        if !self.map_mem(a, b)? {
                            break;
                        }
                        let (x, y) = (self.n.lh(a), self.o.lh(b));
                        if x != y {
                            return Err(differ("a saved element of a sparse array"));
                        }
                        let i = (x >> 16) & 0xFFFF;
                        let sh: &[(H, H)] = if i < DIMEN_VAL_LIMIT {
                            &[(D, P(K::Alias)), SC]
                        } else if i < MU_VAL_LIMIT {
                            &[(P(K::Glue), P(K::Alias))]
                        } else if i < BOX_VAL_LIMIT {
                            &[(P(K::List), P(K::Alias))]
                        } else if i < TOK_VAL_LIMIT {
                            &[(P(K::Tok), P(K::Alias))]
                        } else if i == TOK_VAL_LIMIT {
                            &[(D, P(K::Alias))]
                        } else {
                            return Err("a saved element of a sparse array of no kind".to_string());
                        };
                        self.words("a saved element of a sparse array", a, b, sh)?;
                        self.lo(a, sh.len() as i64 + 1);
                        (a, b) = (self.n.rh(a), self.o.rh(b));
                    }
                }
                K::Glue | K::Tok | K::Alias => unreachable!(),
            }
        }
        Ok(())
    }

    fn list(&mut self, a: i32, b: i32) -> R {
        let (mut a, mut b) = (a, b);
        loop {
            if a == NULL || b == NULL {
                return if a == b { Ok(()) } else { Err(differ("how long a list is")) };
            }
            if !self.map_mem(a, b)? {
                return Ok(());
            }
            if a >= MEM_SPLIT {
                let (x, y) = (self.n.lh(a), self.o.lh(b));
                if x != y {
                    return Err(differ("a character"));
                }
                self.marked("a character", 0, true, x, true);
                self.hi_nodes += 1;
            } else {
                let size = self.node(a, b)?;
                self.lo(a, size);
            }
            (a, b) = (self.n.rh(a), self.o.rh(b));
        }
    }

    /// A node of a list, but for its `link`.  Its size.
    fn node(&mut self, a: i32, b: i32) -> Result<i64, String> {
        let (x, y) = (self.n.lh(a), self.o.lh(b));
        if x != y {
            return Err(differ("what kind of node a list holds"));
        }
        let (t, s) = ((x >> 16) & 0xFFFF, x & 0xFFFF);
        let list = P(K::List);
        let tok = P(K::Tok);
        let conditional: Vec<(H, H)>;
        let (what, sh): (&str, &[(H, H)]) = match t {
            HLIST_NODE | VLIST_NODE => ("a box", &[SC, SC, SC, SC, (list, D), DD, SC, SC]),
            RULE_NODE => ("a rule", &[SC, SC, SC, SC, SC]),
            INS_NODE => ("an insertion", &[SC, SC, SC, (P(K::Glue), list)]),
            MARK_NODE => ("a mark", &[(tok, D)]),
            ADJUST_NODE => ("an adjustment", &[(list, U)]),
            LIGATURE_NODE => ("a ligature", &[(list, D)]),
            DISC_NODE => ("a discretionary", &[(list, list)]),
            MATH_NODE => ("a math node", &[SC, SC, SC]),
            KERN_NODE => ("a kern", &[SC, SC, SC]),
            // §816 makes a penalty of the glue that ends a paragraph, where it lies, and the pointer to the glue's specification stays in the upper half.
            PENALTY_NODE => ("a penalty", &[(D, X), SC, SC]),
            GLUE_NODE => ("glue", &[(list, P(K::Glue)), SC, SC]),
            MARGIN_KERN_NODE => ("a margin kern", &[SC, (U, P(K::Char))]),
            WHATSIT_NODE => match s {
                OPEN_NODE => ("\\openout", &[DD, DD]),
                WRITE_NODE => ("\\write", &[(tok, D)]),
                SPECIAL_NODE | LATESPECIAL_NODE => ("\\special", &[(tok, D)]),
                CLOSE_NODE => ("\\closeout", &[DD]),
                LANGUAGE_NODE => ("a language node", &[DD]),
                PDF_LITERAL_NODE | PDF_LATELITERAL_NODE => ("\\pdfliteral", &[(tok, D)]),
                PDF_COLORSTACK_NODE => {
                    let (c, d) = (self.n.lh(a + 1), self.o.lh(b + 1));
                    if c != d {
                        return Err(differ("\\pdfcolorstack"));
                    }
                    if c <= COLORSTACK_DATA { ("\\pdfcolorstack", &[DD, (tok, U)]) } else { ("\\pdfcolorstack", &[DD]) }
                }
                PDF_SETMATRIX_NODE => ("\\pdfsetmatrix", &[(tok, U)]),
                PDF_SAVE_NODE | PDF_RESTORE_NODE => ("\\pdfsave", &[UU]),
                PDF_REFOBJ_NODE => ("\\pdfrefobj", &[(U, D)]),
                PDF_REFXFORM_NODE | PDF_REFXIMAGE_NODE => ("\\pdfrefxform", &[SC, SC, SC, DD]),
                PDF_ANNOT_NODE => ("\\pdfannot", &[SC, SC, SC, UU, (D, tok), SC]),
                PDF_START_LINK_NODE => ("\\pdfstartlink", &[SC, SC, SC, UU, (P(K::Action), tok), SC]),
                PDF_END_LINK_NODE => ("\\pdfendlink", &[UU]),
                PDF_DEST_NODE => {
                    let (c, d) = (self.n.lh(a + 5), self.o.lh(b + 5));
                    if c != d {
                        return Err(differ("\\pdfdest"));
                    }
                    // §1565 sets a size only for `fitr`; `do_dest` writes the rectangle it works out into these words and the next, and reads the size from them before
                    // (PORTING.md section 15, "The rectangle of a destination that has none").
                    let size = if (c >> 16) & 0xFFFF == PDF_DEST_FITR { (D, X) } else { (X, X) };
                    conditional = vec![size, size, size, (X, X), (if c & 0xFFFF > 0 { tok } else { D }, D), DD];
                    ("\\pdfdest", &conditional)
                }
                PDF_SAVE_POS_NODE | PDF_SNAP_REF_POINT_NODE | PDF_INTERWORD_SPACE_ON_NODE | PDF_INTERWORD_SPACE_OFF_NODE | PDF_FAKE_SPACE_NODE | PDF_RUNNING_LINK_OFF_NODE
                | PDF_RUNNING_LINK_ON_NODE => ("a whatsit of two words", &[UU]),
                _ => return Err(format!("a whatsit of kind {s}")),
            },
            _ => return Err(format!("a node of type {t}")),
        };
        self.words(what, a, b, sh)?;
        Ok(sh.len() as i64 + 1)
    }

    fn glue(&mut self, a: i32, b: i32) -> R {
        if a == NULL || b == NULL {
            return if a == b { Ok(()) } else { Err(differ("whether there is glue")) };
        }
        if !self.map_mem(a, b)? {
            return Ok(());
        }
        if a >= MEM_SPLIT {
            return Err("glue is a one-word node".to_string());
        }
        if self.n.rh(a) != self.o.rh(b) || self.n.lh(a) != self.o.lh(b) {
            return Err(differ("glue, its orders or how many use it"));
        }
        // INITEX's five were never a node of `get_node`'s.
        let sc = if a > LO_MEM_STAT_MAX { SC } else { (D, X) };
        self.words("a glue specification", a, b, &[sc, sc, sc])?;
        if a > LO_MEM_STAT_MAX {
            self.lo(a, GLUE_SPEC_SIZE as i64);
        }
        Ok(())
    }

    fn action(&mut self, a: i32, b: i32) -> R {
        if !self.map_mem(a, b)? {
            return Ok(());
        }
        // §1554: a user action has a type and its tokens, and no word of the rest but what `get_node` and the first two lines of `scan_action` set.
        let (x, y) = (self.n.lh(a), self.o.lh(b));
        let ty = (x >> 16) & 0xFFFF;
        if ty != (y >> 16) & 0xFFFF || (ty != PDF_ACTION_USER && x != y) {
            return Err(differ("a PDF action"));
        }
        let named = x & 0xFFFF;
        let tok = P(K::Tok);
        let (id, sh): (H, [(H, H); 3]) = if ty == PDF_ACTION_USER {
            (D, [(U, tok), (D, tok), (D, U)])
        } else {
            let id = if ty != PDF_ACTION_PAGE && named & 1 == 1 { tok } else { D };
            (id, [(D, tok), (D, if ty == PDF_ACTION_PAGE { tok } else { U }), (if named & 2 == 2 { tok } else { D }, U)])
        };
        let (p, q) = (self.n.rh(a), self.o.rh(b));
        match id {
            D => {
                if p != q {
                    return Err(differ("a PDF action's number"));
                }
                self.marked("a PDF action", 0, false, p, true);
            }
            U => self.marked("a PDF action", 0, false, p, false),
            X => {}
            P(k) => self.ptr(k, p, q)?,
        }
        self.words("a PDF action", a, b, &sh)?;
        self.lo(a, PDF_ACTION_SIZE as i64);
        Ok(())
    }

    fn tok(&mut self, a: i32, b: i32) -> R {
        if a == NULL || b == NULL {
            return if a == b { Ok(()) } else { Err(differ("whether there is a token list")) };
        }
        if a < TOKS_FIRST_FREE || b < TOKS_FIRST_FREE {
            return if a == b && a >= NULL_LIST { Ok(()) } else { Err(differ("which of the fixed token lists a pointer names")) };
        }
        if a >= self.lim_n.2 || b >= self.lim_o.2 {
            return Err(format!("a token list is out of the heap: {a} and {b}"));
        }
        if !pair(&mut self.tfwd, &mut self.tback, a, b).map_err(|_| differ(&format!("which token lists are one and the same: {a} and {b}")))? {
            return Ok(());
        }
        let (x, y) = (self.n.tok(a), self.o.tok(b));
        if x != y || x < 0 {
            return Err(differ("a token list's class or how many use it"));
        }
        let cap = CLASS_CAP[(x & 0xFF) as usize];
        self.tok_cells += cap as i64 + 2;
        if a + cap + 2 > self.lim_n.2 || b + cap + 2 > self.lim_o.2 {
            return Err("a token list runs out of the heap".to_string());
        }
        if a == b && !self.o.other(TOKS + 4 * a as usize, TOKS + 4 * (a + cap + 2) as usize) {
            return Ok(());
        }
        for k in 1..=cap + 1 {
            let (x, y) = (self.n.tok(a + k), self.o.tok(b + k));
            if x != y {
                return Err(differ("a token list"));
            }
            if x == 0 {
                break;
            }
        }
        Ok(())
    }

    /// One word of `eqtb`, in the table or saved: its equivalent is at `place`, and its type is `t`.
    fn eq_word(&mut self, t: i32, place: usize) -> R {
        match t & !crate::native::ARMED_BITS {
            CALL | LONG_CALL | OUTER_CALL | LONG_OUTER_CALL => self.root(K::Tok, place),
            GLUE_REF => self.root(K::Glue, place),
            SHAPE_REF => self.root(K::Shape, place),
            BOX_REF => self.root(K::List, place),
            // §1834: a register above 255 is an element of a sparse array.
            REGISTER | TOKS_REGISTER => {
                let a = self.n.at(place);
                if a < MEM_BOT || a > LO_MEM_STAT_MAX { self.root(K::Alias, place) } else { Ok(()) }
            }
            _ => Ok(()),
        }
    }

    fn eqtb(&mut self) -> R {
        let top = EQTB_SIZE + self.tex.hash_high;
        let mut i = 1;
        while i <= top {
            if i == INT_BASE {
                i = EQTB_SIZE + 1;
                continue;
            }
            let place = EQTB + 8 * i as usize;
            let (x, y) = (self.n.at(place + 4), self.o.at(place + 4));
            if x != y {
                return Err(differ(&format!("the type or level of the equivalent {i}")));
            }
            self.eq_word((x >> 16) & 0xFFFF, place)?;
            i += 1;
        }
        Ok(())
    }

    fn save_stack(&mut self) -> R {
        let base = at!(save_stack);
        let sp = self.tex.save_ptr;
        let etex = self.tex.eTeX_ex();
        let mut group = self.tex.cur_group;
        let mut p = sp - 1;
        while p >= 0 {
            let place = base + 8 * p as usize;
            let (x, y) = (self.n.at(place + 4), self.o.at(place + 4));
            if x != y {
                return Err(differ("the save stack"));
            }
            match (x >> 16) & 0xFFFF {
                RESTORE_OLD_VALUE => {
                    if p == 0 {
                        return Err("the save stack ends in the middle of an entry".to_string());
                    }
                    let (i, j) = (self.n.at(place), self.o.at(place));
                    if i != j {
                        return Err(differ("the save stack"));
                    }
                    if i < INT_BASE || i > EQTB_SIZE {
                        let (x, y) = (self.n.at(place - 4), self.o.at(place - 4));
                        if x != y {
                            return Err(differ("the save stack"));
                        }
                        self.eq_word((x >> 16) & 0xFFFF, place - 8)?;
                    }
                    p -= 2;
                }
                RESTORE_ZERO | INSERT_TOKEN => p -= 1,
                RESTORE_SA => {
                    self.root(K::SaChain, place)?;
                    p -= 1;
                }
                LEVEL_BOUNDARY => {
                    // A group that keeps words of its own under its boundary has them where nothing here can tell them from the entries of the group around it.  These keep none: §1138's
                    // `push_math` saves nothing, and a display that ends in an alignment is still open when §1206 lets the page builder run.
                    if !matches!(group, BOTTOM_LEVEL | SIMPLE_GROUP | SEMI_SIMPLE_GROUP | OUTPUT_GROUP | MATH_SHIFT_GROUP) {
                        return Err(format!("a group of kind {group} is open"));
                    }
                    group = x & 0xFFFF;
                    p -= 1;
                    if etex {
                        // §1415's line, which `set_saved` writes half of.
                        if p < 0 {
                            return Err("the save stack ends in the middle of an entry".to_string());
                        }
                        self.typed.insert(base + 8 * p as usize + 4);
                        p -= 1;
                    }
                }
                _ => return Err("an entry of the save stack of no kind".to_string()),
            }
        }
        self.dead.push((base + 8 * sp as usize, base + 8 * (sp as usize + 8)));
        Ok(())
    }

    fn nest(&mut self) -> R {
        let size = core::mem::size_of::<crate::state::ListStateRecord>();
        let top = self.tex.nest_ptr;
        for level in 0..=top {
            let place = if level == top { at!(cur_list) } else { at!(nest) + level as usize * size };
            let mode = self.n.at(place + core::mem::offset_of!(crate::state::ListStateRecord, mode_field));
            if mode != self.o.at(place + core::mem::offset_of!(crate::state::ListStateRecord, mode_field)) {
                return Err(differ("a mode"));
            }
            // In a vertical list `aux` is `prev_depth`, half a word.  In a paragraph, which a display has broken off where the page came, it is the space factor and the language, and
            // `eTeX_aux` is the stack of directions that §1517 put by.  In a formula `aux` is a pointer.
            let rec = |name: usize| place + name;
            self.root(K::Head, rec(core::mem::offset_of!(crate::state::ListStateRecord, head_field)))?;
            self.root(K::Alias, rec(core::mem::offset_of!(crate::state::ListStateRecord, tail_field)))?;
            if mode.abs() == VMODE {
                self.typed.insert(rec(core::mem::offset_of!(crate::state::ListStateRecord, aux_field)) + 4);
            } else if mode.abs() == HMODE {
                self.root(K::Ones, rec(core::mem::offset_of!(crate::state::ListStateRecord, eTeX_aux_field)))?;
            } else {
                // A formula: `aux` is the fraction under way, §1185.  In a display `eTeX_aux` is the box that §1145 made of the line before it, for §1199 and §1205 to copy, and in a
                // formula in text the `\left` that is open, §1191.  With no fraction and no `\left`, what the list holds is walked like any other, and a noad in it stops the walk.
                let (aux, e) = (rec(core::mem::offset_of!(crate::state::ListStateRecord, aux_field)), rec(core::mem::offset_of!(crate::state::ListStateRecord, eTeX_aux_field)));
                if self.n.at(aux) != NULL || self.o.at(aux) != NULL {
                    return Err("a fraction is open".to_string());
                }
                if mode == MMODE {
                    self.root(K::List, e)?;
                } else if self.n.at(e) != NULL || self.o.at(e) != NULL {
                    return Err("a \\left is open".to_string());
                }
                self.typed.insert(aux + 4);
            }
        }
        self.dead.push((at!(nest) + top as usize * size, at!(nest) + (top as usize + 1) * size));
        Ok(())
    }

    fn input(&mut self) -> R {
        use crate::state::InStateRecord as I;
        let size = core::mem::size_of::<I>();
        let top = self.tex.input_ptr;
        for level in 0..=top {
            let place = if level == top { at!(cur_input) } else { at!(input_stack) + level as usize * size };
            let state = place + core::mem::offset_of!(I, state_field);
            if self.n.at(state) != self.o.at(state) {
                return Err(differ("what the input stack reads"));
            }
            if self.n.at(state) != TOKEN_LIST {
                continue;
            }
            let (start, loc) = (place + core::mem::offset_of!(I, start_field), place + core::mem::offset_of!(I, loc_field));
            let (sa, sb, la, lb) = (self.n.at(start), self.o.at(start), self.n.at(loc), self.o.at(loc));
            self.root(K::Tok, start)?;
            if (la == NULL) != (lb == NULL) || (la != NULL && la - sa != lb - sb) {
                return Err(differ("how far a token list is read"));
            }
            if la != lb {
                self.typed.insert(loc);
            }
        }
        self.dead.push((at!(input_stack) + top as usize * size, at!(input_stack) + (top as usize + 1) * size));
        let params = self.tex.param_ptr;
        for i in 0..params {
            self.root(K::Tok, at!(param_stack) + 4 * i as usize)?;
        }
        self.dead.push((at!(param_stack) + 4 * params as usize, at!(param_stack) + 4 * (params as usize + 1)));
        Ok(())
    }

    /// The pointers that TeX's variables hold, and what of them holds nothing where a record is taken: in the big switch, between two commands of the output routine.
    fn variables(&mut self) -> R {
        self.root(K::Cond, at!(cond_ptr))?;
        self.from("the conditions")?;
        for i in 0..5 {
            self.root(K::Tok, at!(cur_mark) + 4 * i)?;
        }
        for i in 0..7 {
            self.root(K::SaIndex(0), at!(sa_root) + 4 * i)?;
        }
        self.root(K::SaChain, at!(sa_chain))?;
        // §1771: for each file that is open, the condition that was innermost when it was opened, which `file_warning` and §362 hold against `cond_ptr` where the file ends.
        let open = self.tex.in_open.max(0) as usize;
        for k in 1..=open {
            self.root(K::Alias, at!(if_stack) + 4 * k)?;
        }
        self.dead.push((at!(if_stack) + 4 * (open + 1), at!(if_stack) + core::mem::size_of_val(&self.tex.if_stack)));
        self.from("the marks and the sparse arrays")?;
        self.root(K::Ones, at!(LR_ptr))?;
        // §1552: a rule that `scan_alt_rule` makes once and keeps.
        self.root(K::List, at!(alt_rule))?;
        self.from("LR_ptr and alt_rule")?;
        if self.tex.pseudo_files != NULL || self.o.at(at!(pseudo_files)) != NULL {
            return Err("\\scantokens is being read".to_string());
        }
        if self.tex.align_ptr != NULL || self.o.at(at!(align_ptr)) != NULL || self.tex.cur_align != NULL || self.o.at(at!(cur_align)) != NULL {
            return Err("an alignment is open".to_string());
        }
        // §1017: `last_glue` is `max_halfword` or a specification it holds a reference to.
        let (g, h) = (self.tex.last_glue, self.o.at(at!(last_glue)));
        if g != MAX_HALFWORD || h != MAX_HALFWORD {
            if g == MAX_HALFWORD || h == MAX_HALFWORD {
                return Err(differ("\\lastskip"));
            }
            self.root(K::Glue, at!(last_glue))?;
        }
        // §1017 and §1018 leave the page empty, and build_page does not run while the output routine does.
        if self.n.rh(PAGE_INS_HEAD) != PAGE_INS_HEAD || self.o.rh(PAGE_INS_HEAD) != PAGE_INS_HEAD {
            return Err("an insertion is on the page".to_string());
        }
        self.work.push((K::Head, PAGE_HEAD, PAGE_HEAD));
        self.root(K::Alias, at!(page_tail))?;
        self.from("the page")?;
        self.root(K::List, at!(disc_ptr) + 4 * LAST_BOX_CODE as usize)?;
        self.root(K::List, at!(disc_ptr) + 4 * VSPLIT_CODE as usize)?;
        self.from("the discards")?;
        // §1681: `tail_page_disc` is read only where `page_disc` is not null.
        if self.tex.disc_ptr[LAST_BOX_CODE] != NULL {
            self.root(K::Alias, at!(disc_ptr) + 4 * COPY_CODE as usize)?;
        } else {
            self.typed.insert(at!(disc_ptr) + 4 * COPY_CODE as usize);
        }
        // The lists of what a page or a form uses are let go where its shipping ends, and each is set to null where the next begins (`pdf_ship_out`, `pdf_begin_page`) before anything
        // reads it: between two pages they name nodes that are free.
        for list in [at!(pdf_font_list), at!(pdf_obj_list), at!(pdf_xform_list), at!(pdf_ximage_list), at!(pdf_annot_list), at!(pdf_link_list), at!(pdf_dest_list), at!(pdf_bead_list)] {
            self.typed.insert(list);
        }
        for toks in [at!(pdf_info_toks), at!(pdf_catalog_toks), at!(pdf_names_toks), at!(pdf_trailer_toks), at!(pdf_trailer_id_toks)] {
            self.root(K::Tok, toks)?;
        }
        if self.tex.pdf_link_stack_ptr != 0 || self.o.at(at!(pdf_link_stack_ptr)) != 0 {
            return Err("a link goes over the page".to_string());
        }
        self.dead.push((at!(pdf_link_stack), at!(pdf_link_stack) + core::mem::size_of_val(&self.tex.pdf_link_stack)));
        for f in 0..=self.tex.font_ptr {
            self.root(K::Glue, at!(font_glue) + 4 * f as usize)?;
        }
        self.from("the fonts' glue")?;
        for h in 0..=self.tex.hyph_size.min(crate::state::HYPH_CAP as i32 - 1) {
            self.root(K::Ones, at!(hyph_list) + 4 * h as usize)?;
        }
        self.from("the hyphenation exceptions")?;
        for spec in [ZERO_GLUE, FIL_GLUE, FILL_GLUE, SS_GLUE, FIL_NEG_GLUE] {
            self.glue(spec, spec)?;
        }
        // Pointers that one routine sets and reads while it runs, and none of those is running between two commands of the big switch: the line breaker and the hyphenator, `hpack`, the
        // inner loop for characters, an alignment (none is open, above), `mlist_to_hlist`, `begin_box` with `box_end`, `scan_toks` with whoever asked, e-TeX's `find_sa_element`, and `hlist_out` with `vlist_out`,
        // whose `g` is the glue specification in hand.
        for place in [
            at!(temp_ptr), at!(cur_box), at!(def_ref), at!(cur_ptr), at!(g),
            at!(just_box), at!(passive), at!(printed_node), at!(cur_p), at!(prev_p), at!(first_p), at!(prev_char_p), at!(next_char_p), at!(prev_legal), at!(prev_prev_legal),
            at!(rejected_cur_p), at!(best_bet), at!(last_leftmost_char), at!(last_rightmost_char), at!(last_line_fill),
            at!(ha), at!(hb), at!(init_list), at!(cur_q), at!(lig_stack), at!(main_p), at!(save_tail), at!(prev_tail),
            at!(adjust_tail), at!(pre_adjust_tail), at!(cur_mlist), at!(cur_span), at!(cur_loop), at!(cur_head), at!(cur_tail), at!(cur_pre_head), at!(cur_pre_tail),
        ] {
            self.typed.insert(place);
        }
        self.dead.push((at!(best_place), at!(best_place) + core::mem::size_of_val(&self.tex.best_place)));
        // §388: the arguments of the macro that `macro_call` is scanning.  And pdfTeX's stack of the boxes that `find_protchar_left` and `find_protchar_right` are inside.
        self.dead.push((at!(pstack), at!(pstack) + core::mem::size_of_val(&self.tex.pstack)));
        // Each of the two sets the level to 0 where it begins.
        self.typed.insert(at!(hlist_stack_level));
        self.dead.push((at!(hlist_stack), at!(hlist_stack) + core::mem::size_of_val(&self.tex.hlist_stack)));
        // §1005 sets `best_page_break` before §1012 hands it to `fire_up`, and a page begins with `least_page_cost` at `awful_bad`, so that the first box or insertion sets it anew.
        self.typed.insert(at!(best_page_break));
        // Where memory is free and how far it has been filled: the last run's own, which the run goes on with.
        for (place, n) in [(at!(avail), 4), (at!(rover), 4), (at!(hi_mem_min), 4), (at!(lo_mem_max), 4), (at!(toks_top), 4), (at!(tok_free), 4 * 256), (at!(v_mem.sized), 4 * crate::mem::SIZED as usize)] {
            self.dead.push((place, place + n));
        }
        Ok(())
    }

    fn walk(&mut self, passed: Option<&dyn Fn(usize) -> bool>) -> R {
        self.variables()?;
        // The lists under way first: what an edit leaves other than it was is most often there, in the rest of a paragraph that goes over the page.
        self.nest()?;
        self.from("the lists under way")?;
        self.input()?;
        self.from("the input stack")?;
        self.save_stack()?;
        self.from("the save stack")?;
        // Every place outside `mem`, the heap and `eqtb` that can be typed has been by now: one that differs and is not is why this record does not hold, and `eqtb` need not be walked to say so.
        if let (Some(passed), Some(old)) = (passed, self.o.old) {
            let (mem, toks, eqtb) = ((MEM, MEM + 8 * crate::state::MEM_CAP), (TOKS, TOKS + 4 * crate::state::TOKS_CAP), (EQTB, EQTB + 8 * crate::state::EQTB_CAP));
            for at in old.places().filter(|&at| ![mem, toks, eqtb].iter().any(|r| at + PAGE > r.0 && at < r.1)) {
                for place in (at..at + PAGE).step_by(4) {
                    if place + 4 <= core::mem::offset_of!(Tex, host) && self.n.at(place) != self.o.at(place) && !self.typed.contains(&place) && !self.dead.iter().any(|&(a, b)| place >= a && place < b) && !passed(place) {
                        let section = POD_SECTIONS.iter().rev().find(|s| s.offset <= place);
                        return Err(format!("in {} at {}", section.map_or("?", |s| s.name), place - section.map_or(0, |s| s.offset)));
                    }
                }
            }
        }
        self.long = true;
        self.eqtb()?;
        self.from("eqtb")?;
        self.aliases_hold()?;
        self.account()?;
        self.collisions()
    }

    fn aliases_hold(&mut self) -> R {
        for &(a, b) in &self.aliases {
            if a == NULL || b == NULL {
                if a != b {
                    return Err(differ("whether a pointer to a node of some list is null"));
                }
            } else if self.fwd.get(&a) != Some(&b) {
                return Err(differ(&format!("which node of a list a pointer names: {a} and {b}")));
            }
        }
        Ok(())
    }

    /// Everything in use has been seen, or is in no list.  WEB leaves some things in use for good, like the positions of a hyphenation exception given twice (§940) and a glue specification for each
    /// tikz-cd diagram, and a memo outside TeX's own variables holds on to token lists.  Such a word that is in use at the same place in both runs has to hold the same there, and is looked through
    /// with the rest for the numbers of places that moved.  One that is in use in one run only is nothing a variable can name in both: a variable that owns it has another value in the other run,
    /// and `rejoin.rs` compares every variable that is not listed here.  How many there are is in `var_used` and `dyn_used`, which are compared too.
    fn account(&mut self) -> R {
        let (lo_n, lo_o) = (self.unseen_lo(false)?, self.unseen_lo(true)?);
        let total = |g: &[(i32, i32)]| g.iter().map(|g| g.1 as i64).sum::<i64>();
        let (words, words_o) = (total(&lo_n), total(&lo_o));
        // The words that both have, in order of place.
        let mut both_lo: Vec<(i32, i32)> = Vec::new();
        let (mut i, mut j) = (0, 0);
        while i < lo_n.len() && j < lo_o.len() {
            let (a, b) = (lo_n[i], lo_o[j]);
            let (from, to) = (a.0.max(b.0), (a.0 + a.1).min(b.0 + b.1));
            if from < to {
                both_lo.push((from, to - from));
            }
            if a.0 + a.1 < b.0 + b.1 { i += 1 } else { j += 1 }
        }
        for &(at, n) in &both_lo {
            for p in at..at + n {
                if self.n.rh(p) != self.o.rh(p) || self.n.lh(p) != self.o.lh(p) {
                    self.for_good = true;
                    return Err(differ(&format!("the word {p} of a node that nothing points to")));
                }
            }
        }
        let fixed = LO_MEM_STAT_MAX as i64 + 1;
        if self.lo_words + words + fixed != self.tex.var_used as i64 || self.lo_words + words_o + fixed != self.o.at(at!(var_used)) as i64 {
            return Err(format!("{} words of nodes are in use, {} were seen and {} are in no list", self.tex.var_used, self.lo_words, words));
        }
        let (hi_n, hi_o) = (self.unseen_hi(false)?, self.unseen_hi(true)?);
        let both_hi: Vec<i32> = hi_n.iter().copied().filter(|p| hi_o.binary_search(p).is_ok()).collect();
        for &p in &both_hi {
            if self.n.rh(p) != self.o.rh(p) || self.n.lh(p) != self.o.lh(p) {
                self.for_good = true;
                    return Err(differ(&format!("the one-word node {p} that nothing points to")));
            }
        }
        let fixed = HI_MEM_STAT_USAGE as i64;
        if self.hi_nodes + hi_n.len() as i64 + fixed != self.tex.dyn_used as i64 || self.hi_nodes + hi_o.len() as i64 + fixed != self.o.at(at!(dyn_used)) as i64 {
            return Err(format!("{} one-word nodes are in use, {} were seen and {} are in no list", self.tex.dyn_used, self.hi_nodes, hi_n.len()));
        }
        let (toks_n, toks_o) = (self.unseen_toks(false)?, self.unseen_toks(true)?);
        for &p in toks_n.iter().filter(|p| toks_o.binary_search(p).is_ok()) {
            let cap = CLASS_CAP[(self.n.tok(p) & 0xFF) as usize];
            if self.o.other(TOKS + 4 * p as usize, TOKS + 4 * (p + cap + 2) as usize) {
                for k in 0..=cap + 1 {
                    let (x, y) = (self.n.tok(p + k), self.o.tok(p + k));
                    if x != y {
                        self.for_good = true;
                    return Err(differ(&format!("the token list {p} that nothing points to")));
                    }
                    if k > 0 && x == 0 {
                        break;
                    }
                }
            }
        }
        if self.audit && (words != 0 || !hi_n.is_empty() || !toks_n.is_empty()) {
            let m = format!("in use and in no list: {words} words of nodes, {} one-word nodes, {} token lists", hi_n.len(), toks_n.len());
            self.note(m);
        }
        self.unseen = (both_lo, both_hi);
        Ok(())
    }

    /// No word that the walk had no type for holds the number of a node or a list that is at another place in the other run.
    fn collisions(&mut self) -> R {
        let mut moved: HashSet<i32, BuildHasherDefault<PlaceHasher>> = HashSet::default();
        // A one-word node or a token list has a number that hardly anything else comes to.  A node of more words has a small one, which any count may be: for those there is no such test, and what
        // stands against a pointer nobody listed is the list of TeX's own variables above and that no module of this crate keeps a node of its own.
        for (a, b) in self.fwd.iter().chain(self.tfwd.iter()) {
            if a != b {
                for x in [*a, *b] {
                    if x >= MEM_SPLIT {
                        moved.insert(x);
                    }
                }
            }
        }
        if moved.is_empty() {
            return Ok(());
        }
        let t = self.tex;
        let size = |n: i32, each: usize| (n.max(0) as usize) * each;
        let ranges = [
            ("the variables", 0, EQTB),
            ("eqtb", EQTB, EQTB + 8 * INT_BASE as usize),
            ("eqtb", EQTB + 8 * (EQTB_SIZE as usize + 1), EQTB + 8 * (EQTB_SIZE + t.hash_high + 1) as usize),
            ("the save stack", at!(save_stack), at!(save_stack) + size(t.save_ptr, 8)),
            ("the lists under way", at!(nest), at!(nest) + size(t.nest_ptr, core::mem::size_of::<crate::state::ListStateRecord>())),
            ("the input stack", at!(input_stack), at!(input_stack) + size(t.input_ptr, core::mem::size_of::<crate::state::InStateRecord>())),
            ("the parameters", at!(param_stack), at!(param_stack) + size(t.param_ptr, 4)),
            ("pdf_mem", at!(pdf_mem), at!(pdf_mem) + size(t.pdf_mem_ptr, 4)),
            ("the objects", at!(obj_tab), at!(obj_tab) + size(t.obj_ptr + 1, core::mem::size_of::<crate::state::ObjEntry>())),
            ("the hyphenation exceptions", at!(hyph_list), at!(hyph_list) + size(t.hyph_size + 1, 4)),
            ("the fonts' glue", at!(font_glue), at!(font_glue) + size(t.font_ptr + 1, 4)),
            ("the memo of expansions", at!(cm_arena), at!(cm_arena) + size(t.v_image.cm.top, 4)),
            ("the arena", at!(arena), at!(arena) + size(t.arena_top, 8)),
        ];
        for p in self.unseen.0.iter().flat_map(|&(at, n)| at..at + n).chain(self.unseen.1.iter().copied()) {
            for x in [self.n.rh(p), self.n.lh(p)] {
                if moved.contains(&x) {
                    return Err(format!("the word {p} of a node in no list holds the number {x}, which is a place that moved"));
                }
            }
        }
        for (what, from, to) in ranges {
            let mut p = from;
            while p < to {
                let x = self.n.at(p);
                if moved.contains(&x) && !self.typed.contains(&p) && !self.dead.iter().any(|&(a, b)| p >= a && p < b) {
                    return Err(format!("{what} hold the number {x} at {}, which is a place that moved, and nothing says what it is there", p - from));
                }
                p += 4;
            }
        }
        Ok(())
    }
}

/// `a` of this run is `b` of the last run.  `Ok(false)` if it already was, `Err` if either is paired with another.
fn pair(fwd: &mut Places, back: &mut Places, a: i32, b: i32) -> Result<bool, ()> {
    if let Some(&x) = fwd.get(&a) {
        return if x == b { Ok(false) } else { Err(()) };
    }
    if back.contains_key(&b) || (a != b && fwd.get(&b) == Some(&b)) {
        return Err(());
    }
    if a != b {
        back.insert(b, a);
    }
    fwd.insert(a, b);
    Ok(true)
}

impl Tex {
    /// Is this run's state, where a record has just been taken, the last run's at its record, but for where things lie in `mem` and in the token heap?  `old` holds the pages that run had otherwise;
    /// with none the state is walked against itself, which says whether the walk knows all of it.
    ///
    /// With the reason why not comes whether it is one for good, as words in no list that the two runs have at one place and that differ are there at every later record too, and whether the
    /// walk had come to its long part, `eqtb` and all the token lists.
    ///
    /// `passed` says of a place outside `mem` and the heap that it may differ whatever is found here.  With it, a variable that differs and may not stops the walk before the long part of it.
    pub(super) fn pages_iso(&self, old: Option<&OldPages>, passed: Option<&dyn Fn(usize) -> bool>) -> Result<Iso, (String, bool, bool)> {
        let mut t = Trace::new(self, old);
        if let Err(why) = t.walk(passed) {
            return Err((why, t.for_good, t.long));
        }
        let moved = t.fwd.iter().chain(t.tfwd.iter()).filter(|(a, b)| a != b).count();
        let mut notes: Vec<(String, u32)> = t.notes.into_iter().collect();
        notes.sort();
        Ok(Iso { typed: t.typed, dead: t.dead, seen: (t.lo_words, t.hi_nodes, t.tok_cells, moved), notes })
    }

    /// `RSTEX_ISO_AUDIT`: the state at a record, walked against itself.
    pub(super) fn pages_iso_audit(&mut self) {
        match self.pages_iso(None, None) {
            Ok(iso) => {
                let m = format!("iso: audit at page {}: {} words of nodes, {} one-word nodes, {} cells of the token heap", self.total_pages, iso.seen.0, iso.seen.1, iso.seen.2);
                self.checkpoint_say(&m);
                for (note, n) in &iso.notes {
                    self.checkpoint_say(&format!("iso: note: {note} ({n})"));
                }
            }
            Err((why, ..)) => {
                let m = format!("iso: audit fails at page {}: {}", self.total_pages, why);
                self.checkpoint_say(&m);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_of_one_run_is_one_place_of_the_other() {
        let (mut fwd, mut back) = (Places::default(), Places::default());
        assert_eq!(pair(&mut fwd, &mut back, 5, 9), Ok(true));
        assert_eq!(pair(&mut fwd, &mut back, 5, 9), Ok(false), "seen before, the same way");
        assert_eq!(pair(&mut fwd, &mut back, 5, 8), Err(()), "two places for one");
        assert_eq!(pair(&mut fwd, &mut back, 6, 9), Err(()), "one place for two");
        assert_eq!(pair(&mut fwd, &mut back, 9, 9), Err(()), "9 of the last run is 5 of this");
        assert_eq!(pair(&mut fwd, &mut back, 7, 7), Ok(true));
        assert_eq!(pair(&mut fwd, &mut back, 4, 7), Err(()), "7 is where it was");
        assert_eq!(pair(&mut fwd, &mut back, 9, 5), Ok(true), "two that changed places");
        assert_eq!(pair(&mut fwd, &mut back, 9, 5), Ok(false));
    }

    #[test]
    fn the_pages_the_last_run_had_otherwise() {
        let mut old = OldPages::new(5 * PAGE);
        assert!(old.page(2 * PAGE).is_none());
        old.put(2 * PAGE, &[7u8; PAGE]);
        old.put(4 * PAGE, &[1, 2, 3]);
        assert_eq!(old.places().collect::<Vec<_>>(), vec![2 * PAGE, 4 * PAGE]);
        assert_eq!(old.page(2 * PAGE).map(|p| (p.len(), p[9])), Some((PAGE, 7)));
        let last = old.page(4 * PAGE).unwrap();
        assert_eq!((&last[..4], last.len()), (&[1u8, 2, 3, 0][..], PAGE), "a page cut short by the image's end is filled out");
        assert!(old.page(0).is_none() && old.page(3 * PAGE).is_none());
    }
}
