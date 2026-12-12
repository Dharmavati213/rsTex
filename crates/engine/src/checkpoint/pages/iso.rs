//! Structural state isomorphism across different heap/mem addresses for page-record rejoin.
//! Walks both states from all roots outside `mem` and the token heap, pairing nodes and token lists.
//! Supports `--features stale_marks` + `RSTEX_ISO_AUDIT` to validate every half-word table entry.

use super::*;
use crate::toks::{CLASS_CAP, NUM_CLASSES, TOKS_FIRST_FREE};
use std::collections::HashSet;
use std::hash::{BuildHasherDefault, Hasher};

const MEM: usize = core::mem::offset_of!(Tex, mem);
const TOKS: usize = core::mem::offset_of!(Tex, toks);
const EQTB: usize = core::mem::offset_of!(Tex, eqtb);

macro_rules! at { ($($f:tt)+) => { core::mem::offset_of!(Tex, $($f)+) }; }

#[derive(Default)]
pub(super) struct PlaceHasher(u64);

impl Hasher for PlaceHasher {
    fn finish(&self) -> u64 { self.0 }
    fn write(&mut self, bytes: &[u8]) { for &b in bytes { self.0 = (self.0 ^ b as u64).wrapping_mul(0x100_0000_01B3); } }
    fn write_i32(&mut self, v: i32) { self.0 = (v as u32 as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(29); }
    fn write_usize(&mut self, v: usize) { self.0 = (v as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(29); }
}

type Places = HashMap<i32, i32, BuildHasherDefault<PlaceHasher>>;

pub(super) struct OldPages { table: Vec<u32>, pages: Vec<u8> }

impl OldPages {
    pub(super) fn new(limit: usize) -> OldPages { OldPages { table: vec![0; limit / PAGE + 1], pages: Vec::new() } }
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

#[derive(Clone, Copy)]
struct Img<'a> { tex: &'a Tex, old: Option<&'a OldPages> }

impl Img<'_> {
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
    #[inline(always)]
    fn rh(&self, p: i32) -> i32 { self.at(MEM + 8 * p as usize) }
    #[inline(always)]
    fn lh(&self, p: i32) -> i32 { self.at(MEM + 8 * p as usize + 4) }
    #[inline(always)]
    fn tok(&self, i: i32) -> i32 { self.at(TOKS + 4 * i as usize) }
    fn other(&self, from: usize, to: usize) -> bool {
        self.old.is_some_and(|o| (from / PAGE..=(to.max(from + 1) - 1) / PAGE).any(|p| o.table[p] != 0))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum K { List, Head, Ones, Char, Glue, Tok, Action, Shape, Cond, SaIndex(u8), SaElem, SaChain, Alias }

#[derive(Clone, Copy)]
enum H { D, U, X, P(K) }
use H::{D, P, U, X};

const SC: (H, H) = (D, U);
const UU: (H, H) = (U, U);
const DD: (H, H) = (D, D);

pub(super) struct Iso {
    pub typed: HashSet<usize, BuildHasherDefault<PlaceHasher>>,
    pub dead: Vec<(usize, usize)>,
    pub seen: (i64, i64, i64, usize),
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
    lo_seen: Vec<(i32, i32)>,
    order: Vec<i32>,
    stretches: Vec<(usize, &'static str)>,
    unseen: (Vec<(i32, i32)>, Vec<i32>),
    hi_nodes: i64,
    tok_cells: i64,
    lim_n: (i32, i32, i32),
    lim_o: (i32, i32, i32),
    notes: HashMap<String, u32>,
    for_good: bool,
    long: bool,
}

fn differ(what: &str) -> String { format!("the two runs differ in {what}") }

impl<'a> Trace<'a> {
    fn new(tex: &'a Tex, old: Option<&'a OldPages>) -> Trace<'a> {
        let (n, o) = (Img { tex, old: None }, Img { tex, old });
        let lim = |i: &Img| (i.at(at!(lo_mem_max)), i.at(at!(hi_mem_min)), i.at(at!(toks_top)));
        Trace {
            tex, n, o, audit: old.is_none(),
            fwd: Places::default(), back: Places::default(), tfwd: Places::default(), tback: Places::default(),
            work: Vec::new(), aliases: Vec::new(), typed: HashSet::default(), dead: Vec::new(),
            lo_words: 0, lo_seen: Vec::new(), order: Vec::new(), stretches: Vec::new(),
            unseen: (Vec::new(), Vec::new()), hi_nodes: 0, tok_cells: 0,
            lim_n: lim(&n), lim_o: lim(&o), notes: HashMap::new(), for_good: false, long: false,
        }
    }

    fn lo(&mut self, a: i32, size: i64) { self.lo_words += size; self.lo_seen.push((a, size as i32)); }

    fn unseen_lo(&self, old: bool) -> Result<Vec<(i32, i32)>, String> {
        let (img, lim) = if old { (self.o, self.lim_o) } else { (self.n, self.lim_n) };
        let mut known: Vec<(i32, i32)> = if old { self.lo_seen.iter().map(|&(a, s)| (self.fwd[&a], s)).collect() } else { self.lo_seen.clone() };
        let rover = img.at(at!(rover));
        let mut p = rover;
        loop {
            if p <= LO_MEM_STAT_MAX || p >= lim.0 || known.len() > lim.0 as usize + 2 { return Err("the ring of free nodes is broken".to_string()); }
            known.push((p, img.lh(p)));
            p = img.rh(p + 1);
            if p == rover { break; }
        }
        for size in 1..crate::mem::SIZED {
            let mut p = img.at(at!(v_mem.sized) + 4 * size as usize);
            while p != NULL {
                if p <= LO_MEM_STAT_MAX || p >= lim.0 || known.len() > lim.0 as usize + 2 { return Err("a list of free nodes is broken".to_string()); }
                known.push((p, size));
                p = img.rh(p);
            }
        }
        known.sort_unstable();
        let (mut gaps, mut at) = (Vec::new(), LO_MEM_STAT_MAX + 1);
        for &(a, size) in known.iter().chain([(lim.0, 1)].iter()) {
            if a < at || size <= 0 {
                return Err(format!("the node at {a} is in use twice, or in use and free: it was come to from {}", if old { "?" } else { self.whence(a) }));
            }
            if a > at { gaps.push((at, a - at)); }
            at = a + size;
        }
        Ok(gaps)
    }

    fn unseen_hi(&self, old: bool) -> Result<Vec<i32>, String> {
        let (img, lim) = if old { (self.o, self.lim_o) } else { (self.n, self.lim_n) };
        let mut state = vec![0u8; (HI_MEM_STAT_MIN - lim.1).max(0) as usize];
        let mut p = img.at(at!(avail));
        while p != NULL {
            if p < lim.1 || p >= HI_MEM_STAT_MIN || state[(p - lim.1) as usize] != 0 {
                return Err("the list of free one-word nodes is broken".to_string());
            }
            state[(p - lim.1) as usize] = 1;
            p = img.rh(p);
        }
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

    fn unseen_toks(&self, old: bool) -> Result<Vec<i32>, String> {
        let (img, lim) = if old { (self.o, self.lim_o) } else { (self.n, self.lim_n) };
        let mut free: HashSet<i32, BuildHasherDefault<PlaceHasher>> = HashSet::default();
        for c in 0..NUM_CLASSES {
            let mut p = img.at(at!(tok_free) + 4 * c);
            while p != 0 {
                if p < TOKS_FIRST_FREE || p >= lim.2 || !free.insert(p) { return Err("the token heap's free lists are broken".to_string()); }
                p = img.tok(p + 1);
            }
        }
        let (mut out, mut p, mut seen) = (Vec::new(), TOKS_FIRST_FREE, 0);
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
        if p != lim.2 || seen != self.tfwd.len() { return Err("the token heap is not what its blocks say".to_string()); }
        Ok(out)
    }

    fn from(&mut self, what: &'static str) -> R { self.drain()?; self.stretches.push((self.order.len(), what)); Ok(()) }

    fn whence(&self, a: i32) -> &'static str {
        match self.order.iter().position(|&x| x == a) {
            Some(i) => self.stretches.iter().find(|s| s.0 > i).map_or("the last of them", |s| s.1),
            None => "none",
        }
    }

    fn note(&mut self, s: String) { *self.notes.entry(s).or_insert(0) += 1; }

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

    fn map_mem(&mut self, a: i32, b: i32) -> Result<bool, String> {
        let fixed = |p: i32| p <= LO_MEM_STAT_MAX || p >= HI_MEM_STAT_MIN;
        if (fixed(a) || fixed(b)) && a != b { return Err(differ("which of the fixed nodes a pointer names")); }
        let within = |p: i32, lim: (i32, i32, i32)| (p >= 0 && p < lim.0) || (p >= lim.1 && p <= MEM_MAX);
        if !within(a, self.lim_n) || !within(b, self.lim_o) || (a >= MEM_SPLIT) != (b >= MEM_SPLIT) {
            return Err(format!("a pointer into mem is out of it: {a} and {b}"));
        }
        let new = pair(&mut self.fwd, &mut self.back, a, b).map_err(|_| differ(&format!("which nodes are one and the same: {a} and {b}")))?;
        if new { self.order.push(a); }
        Ok(new)
    }

    fn words(&mut self, what: &str, a: i32, b: i32, sh: &[(H, H)]) -> R {
        let size = sh.len() as i32 + 1;
        if a + size > self.lim_n.0 + 1 || b + size > self.lim_o.0 + 1 { return Err(format!("{what} runs out of mem")); }
        for (i, &(lower, upper)) in sh.iter().enumerate() {
            let k = i as i32 + 1;
            for (h, up) in [(lower, false), (upper, true)] {
                let (x, y) = if up { (self.n.lh(a + k), self.o.lh(b + k)) } else { (self.n.rh(a + k), self.o.rh(b + k)) };
                match h {
                    D => {
                        if x != y { return Err(differ(&format!("{what}, word {k}{}", if up { ", upper half" } else { "" }))); }
                        self.marked(what, k, up, x, true);
                    }
                    U => self.marked(what, k, up, x, false),
                    X => {}
                    P(kind) => if !self.unset(what, k, up, x) { self.ptr(kind, x, y)?; }
                }
            }
        }
        Ok(())
    }

    fn ptr(&mut self, k: K, a: i32, b: i32) -> R {
        match k {
            K::Tok => self.tok(a, b),
            K::Glue => self.glue(a, b),
            K::Alias => { if a != NULL || b != NULL { self.aliases.push((a, b)); } Ok(()) }
            _ => {
                if a == NULL && b == NULL { return Ok(()); }
                if a == NULL || b == NULL { return Err(differ("whether a pointer is null")); }
                self.work.push((k, a, b));
                Ok(())
            }
        }
    }

    fn root(&mut self, k: K, place: usize) -> R {
        let (a, b) = (self.n.at(place), self.o.at(place));
        if a != b { self.typed.insert(place); }
        self.ptr(k, a, b)
    }

    fn drain(&mut self) -> R {
        while let Some((k, a, b)) = self.work.pop() {
            match k {
                K::List => self.list(a, b)?,
                K::Head => if self.map_mem(a, b)? {
                    if a < MEM_SPLIT { return Err("the head of a list is no one-word node".to_string()); }
                    let x = self.n.lh(a);
                    if a < HI_MEM_STAT_MIN { self.hi_nodes += 1; self.marked("the head of a list", 0, true, x, false); }
                    self.list(self.n.rh(a), self.o.rh(b))?;
                },
                K::Ones => {
                    let (mut a, mut b) = (a, b);
                    while a != NULL || b != NULL {
                        if a == NULL || b == NULL { return Err(differ("how long a list of numbers is")); }
                        if !self.map_mem(a, b)? { break; }
                        if a < MEM_SPLIT { return Err("a list of numbers holds a node of more words".to_string()); }
                        let (x, y) = (self.n.lh(a), self.o.lh(b));
                        if x != y { return Err(differ("a list of numbers")); }
                        self.marked("a list of numbers", 0, true, x, true);
                        self.hi_nodes += 1;
                        (a, b) = (self.n.rh(a), self.o.rh(b));
                    }
                }
                K::Char => if self.map_mem(a, b)? {
                    if a < MEM_SPLIT { return Err("a margin kern's character is no one-word node".to_string()); }
                    if self.n.lh(a) != self.o.lh(b) { return Err(differ("a margin kern's character")); }
                    self.hi_nodes += 1;
                },
                K::Action => self.action(a, b)?,
                K::Shape => if self.map_mem(a, b)? {
                    let (x, y) = (self.n.lh(a), self.o.lh(b));
                    if x != y || !(0..1 << 20).contains(&x) { return Err(differ("how long a \\parshape is")); }
                    let sh = vec![SC; 2 * x as usize];
                    self.words("a \\parshape", a, b, &sh)?;
                    self.lo(a, 2 * x as i64 + 1);
                },
                K::Cond => {
                    let (mut a, mut b) = (a, b);
                    while a != NULL || b != NULL {
                        if a == NULL || b == NULL { return Err(differ("how many conditions are open")); }
                        if !self.map_mem(a, b)? { break; }
                        if self.n.lh(a) != self.o.lh(b) { return Err(differ("a condition")); }
                        self.words("a condition", a, b, &[SC])?;
                        self.lo(a, IF_NODE_SIZE as i64);
                        (a, b) = (self.n.rh(a), self.o.rh(b));
                    }
                }
                K::SaIndex(depth) => if self.map_mem(a, b)? {
                    if self.n.lh(a) != self.o.lh(b) { return Err(differ("an index node of a sparse array")); }
                    let child = if depth < 3 { K::SaIndex(depth + 1) } else { K::SaElem };
                    self.words("an index node of a sparse array", a, b, &[(P(child), P(child)); INDEX_NODE_SIZE as usize - 1])?;
                    self.aliases.push((self.n.rh(a), self.o.rh(b)));
                    self.lo(a, INDEX_NODE_SIZE as i64);
                },
                K::SaElem => if self.map_mem(a, b)? {
                    let (x, y) = (self.n.lh(a), self.o.lh(b));
                    if x != y { return Err(differ("an element of a sparse array")); }
                    let i = (x >> 16) & 0xFFFF;
                    let sh: &[(H, H)] = if i < DIMEN_VAL_LIMIT { &[DD, SC] }
                        else if i < MU_VAL_LIMIT { &[(P(K::Glue), D)] }
                        else if i < BOX_VAL_LIMIT { &[(P(K::List), D)] }
                        else if i < TOK_VAL_LIMIT { &[(P(K::Tok), D)] }
                        else { &[(P(K::Tok), P(K::Tok)), (P(K::Tok), P(K::Tok)), (D, P(K::Tok))] };
                    self.words("an element of a sparse array", a, b, sh)?;
                    self.aliases.push((self.n.rh(a), self.o.rh(b)));
                    self.lo(a, sh.len() as i64 + 1);
                },
                K::SaChain => {
                    let (mut a, mut b) = (a, b);
                    while a != NULL || b != NULL {
                        if a == NULL || b == NULL { return Err(differ("how many elements of a sparse array are saved")); }
                        if !self.map_mem(a, b)? { break; }
                        let (x, y) = (self.n.lh(a), self.o.lh(b));
                        if x != y { return Err(differ("a saved element of a sparse array")); }
                        let i = (x >> 16) & 0xFFFF;
                        let sh: &[(H, H)] = if i < DIMEN_VAL_LIMIT { &[(D, P(K::Alias)), SC] }
                            else if i < MU_VAL_LIMIT { &[(P(K::Glue), P(K::Alias))] }
                            else if i < BOX_VAL_LIMIT { &[(P(K::List), P(K::Alias))] }
                            else if i < TOK_VAL_LIMIT { &[(P(K::Tok), P(K::Alias))] }
                            else if i == TOK_VAL_LIMIT { &[(D, P(K::Alias))] }
                            else { return Err("a saved element of a sparse array of no kind".to_string()); };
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
            if a == NULL || b == NULL { return if a == b { Ok(()) } else { Err(differ("how long a list is")) }; }
            if !self.map_mem(a, b)? { return Ok(()); }
            if a >= MEM_SPLIT {
                let (x, y) = (self.n.lh(a), self.o.lh(b));
                if x != y { return Err(differ("a character")); }
                self.marked("a character", 0, true, x, true);
                self.hi_nodes += 1;
            } else {
                let size = self.node(a, b)?;
                self.lo(a, size);
            }
            (a, b) = (self.n.rh(a), self.o.rh(b));
        }
    }

    fn node(&mut self, a: i32, b: i32) -> Result<i64, String> {
        let (x, y) = (self.n.lh(a), self.o.lh(b));
        if x != y { return Err(differ("what kind of node a list holds")); }
        let ((t, s), list, tok) = (((x >> 16) & 0xFFFF, x & 0xFFFF), P(K::List), P(K::Tok));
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
                    if c != d { return Err(differ("\\pdfcolorstack")); }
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
                    if c != d { return Err(differ("\\pdfdest")); }
                    let size = if (c >> 16) & 0xFFFF == PDF_DEST_FITR { (D, X) } else { (X, X) };
                    conditional = vec![size, size, size, (X, X), (if c & 0xFFFF > 0 { tok } else { D }, D), DD];
                    ("\\pdfdest", &conditional)
                }
                PDF_SAVE_POS_NODE | PDF_SNAP_REF_POINT_NODE | PDF_INTERWORD_SPACE_ON_NODE | PDF_INTERWORD_SPACE_OFF_NODE | PDF_FAKE_SPACE_NODE
                | PDF_RUNNING_LINK_OFF_NODE | PDF_RUNNING_LINK_ON_NODE => ("a whatsit of two words", &[UU]),
                _ => return Err(format!("a whatsit of kind {s}")),
            },
            _ => return Err(format!("a node of type {t}")),
        };
        self.words(what, a, b, sh)?;
        Ok(sh.len() as i64 + 1)
    }

    fn glue(&mut self, a: i32, b: i32) -> R {
        if a == NULL || b == NULL { return if a == b { Ok(()) } else { Err(differ("whether there is glue")) }; }
        if !self.map_mem(a, b)? { return Ok(()); }
        if a >= MEM_SPLIT { return Err("glue is a one-word node".to_string()); }
        if self.n.rh(a) != self.o.rh(b) || self.n.lh(a) != self.o.lh(b) { return Err(differ("glue, its orders or how many use it")); }
        let sc = if a > LO_MEM_STAT_MAX { SC } else { (D, X) };
        self.words("a glue specification", a, b, &[sc, sc, sc])?;
        if a > LO_MEM_STAT_MAX { self.lo(a, GLUE_SPEC_SIZE as i64); }
        Ok(())
    }

    fn action(&mut self, a: i32, b: i32) -> R {
        if !self.map_mem(a, b)? { return Ok(()); }
        let (x, y) = (self.n.lh(a), self.o.lh(b));
        let ty = (x >> 16) & 0xFFFF;
        if ty != (y >> 16) & 0xFFFF || (ty != PDF_ACTION_USER && x != y) { return Err(differ("a PDF action")); }
        let (named, tok) = (x & 0xFFFF, P(K::Tok));
        let (id, sh): (H, [(H, H); 3]) = if ty == PDF_ACTION_USER {
            (D, [(U, tok), (D, tok), (D, U)])
        } else {
            let id = if ty != PDF_ACTION_PAGE && named & 1 == 1 { tok } else { D };
            (id, [(D, tok), (D, if ty == PDF_ACTION_PAGE { tok } else { U }), (if named & 2 == 2 { tok } else { D }, U)])
        };
        let (p, q) = (self.n.rh(a), self.o.rh(b));
        match id {
            D => { if p != q { return Err(differ("a PDF action's number")); } self.marked("a PDF action", 0, false, p, true); }
            U => self.marked("a PDF action", 0, false, p, false),
            X => {}
            P(k) => self.ptr(k, p, q)?,
        }
        self.words("a PDF action", a, b, &sh)?;
        self.lo(a, PDF_ACTION_SIZE as i64);
        Ok(())
    }

    fn tok(&mut self, a: i32, b: i32) -> R {
        if a == NULL || b == NULL { return if a == b { Ok(()) } else { Err(differ("whether there is a token list")) }; }
        if a < TOKS_FIRST_FREE || b < TOKS_FIRST_FREE {
            return if a == b && a >= NULL_LIST { Ok(()) } else { Err(differ("which of the fixed token lists a pointer names")) };
        }
        if a >= self.lim_n.2 || b >= self.lim_o.2 { return Err(format!("a token list is out of the heap: {a} and {b}")); }
        if !pair(&mut self.tfwd, &mut self.tback, a, b).map_err(|_| differ(&format!("which token lists are one and the same: {a} and {b}")))? {
            return Ok(());
        }
        let (x, y) = (self.n.tok(a), self.o.tok(b));
        if x != y || x < 0 { return Err(differ("a token list's class or how many use it")); }
        let cap = CLASS_CAP[(x & 0xFF) as usize];
        self.tok_cells += cap as i64 + 2;
        if a + cap + 2 > self.lim_n.2 || b + cap + 2 > self.lim_o.2 { return Err("a token list runs out of the heap".to_string()); }
        if a == b && !self.o.other(TOKS + 4 * a as usize, TOKS + 4 * (a + cap + 2) as usize) { return Ok(()); }
        for k in 1..=cap + 1 {
            let (x, y) = (self.n.tok(a + k), self.o.tok(b + k));
            if x != y { return Err(differ("a token list")); }
            if x == 0 { break; }
        }
        Ok(())
    }

    fn eq_word(&mut self, t: i32, place: usize) -> R {
        match t & !crate::native::ARMED_BITS {
            CALL | LONG_CALL | OUTER_CALL | LONG_OUTER_CALL => self.root(K::Tok, place),
            GLUE_REF => self.root(K::Glue, place),
            SHAPE_REF => self.root(K::Shape, place),
            BOX_REF => self.root(K::List, place),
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
            if i == INT_BASE { i = EQTB_SIZE + 1; continue; }
            let place = EQTB + 8 * i as usize;
            let (x, y) = (self.n.at(place + 4), self.o.at(place + 4));
            if x != y { return Err(differ(&format!("the type or level of the equivalent {i}"))); }
            self.eq_word((x >> 16) & 0xFFFF, place)?;
            i += 1;
        }
        Ok(())
    }

    fn save_stack(&mut self) -> R {
        let (base, sp, etex) = (at!(save_stack), self.tex.save_ptr, self.tex.eTeX_ex());
        let (mut group, mut p) = (self.tex.cur_group, sp - 1);
        while p >= 0 {
            let place = base + 8 * p as usize;
            let (x, y) = (self.n.at(place + 4), self.o.at(place + 4));
            if x != y { return Err(differ("the save stack")); }
            match (x >> 16) & 0xFFFF {
                RESTORE_OLD_VALUE => {
                    if p == 0 { return Err("the save stack ends in the middle of an entry".to_string()); }
                    let (i, j) = (self.n.at(place), self.o.at(place));
                    if i != j { return Err(differ("the save stack")); }
                    if i < INT_BASE || i > EQTB_SIZE {
                        let (x, y) = (self.n.at(place - 4), self.o.at(place - 4));
                        if x != y { return Err(differ("the save stack")); }
                        self.eq_word((x >> 16) & 0xFFFF, place - 8)?;
                    }
                    p -= 2;
                }
                RESTORE_ZERO | INSERT_TOKEN => p -= 1,
                RESTORE_SA => { self.root(K::SaChain, place)?; p -= 1; }
                LEVEL_BOUNDARY => {
                    if !matches!(group, BOTTOM_LEVEL | SIMPLE_GROUP | SEMI_SIMPLE_GROUP | OUTPUT_GROUP | MATH_SHIFT_GROUP) {
                        return Err(format!("a group of kind {group} is open"));
                    }
                    group = x & 0xFFFF;
                    p -= 1;
                    if etex {
                        if p < 0 { return Err("the save stack ends in the middle of an entry".to_string()); }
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
        use crate::state::ListStateRecord as L;
        let (size, top) = (core::mem::size_of::<L>(), self.tex.nest_ptr);
        for level in 0..=top {
            let place = if level == top { at!(cur_list) } else { at!(nest) + level as usize * size };
            let mode = self.n.at(place + core::mem::offset_of!(L, mode_field));
            if mode != self.o.at(place + core::mem::offset_of!(L, mode_field)) { return Err(differ("a mode")); }
            self.root(K::Head, place + core::mem::offset_of!(L, head_field))?;
            self.root(K::Alias, place + core::mem::offset_of!(L, tail_field))?;
            if mode.abs() == VMODE {
                self.typed.insert(place + core::mem::offset_of!(L, aux_field) + 4);
            } else if mode.abs() == HMODE {
                self.root(K::Ones, place + core::mem::offset_of!(L, eTeX_aux_field))?;
            } else {
                let (aux, e) = (place + core::mem::offset_of!(L, aux_field), place + core::mem::offset_of!(L, eTeX_aux_field));
                if self.n.at(aux) != NULL || self.o.at(aux) != NULL { return Err("a fraction is open".to_string()); }
                if mode == MMODE { self.root(K::List, e)?; } else if self.n.at(e) != NULL || self.o.at(e) != NULL { return Err("a \\left is open".to_string()); }
                self.typed.insert(aux + 4);
            }
        }
        self.dead.push((at!(nest) + top as usize * size, at!(nest) + (top as usize + 1) * size));
        Ok(())
    }

    fn input(&mut self) -> R {
        use crate::state::InStateRecord as I;
        let (size, top) = (core::mem::size_of::<I>(), self.tex.input_ptr);
        for level in 0..=top {
            let place = if level == top { at!(cur_input) } else { at!(input_stack) + level as usize * size };
            let state = place + core::mem::offset_of!(I, state_field);
            if self.n.at(state) != self.o.at(state) { return Err(differ("what the input stack reads")); }
            if self.n.at(state) != TOKEN_LIST { continue; }
            let (start, loc) = (place + core::mem::offset_of!(I, start_field), place + core::mem::offset_of!(I, loc_field));
            let (sa, sb, la, lb) = (self.n.at(start), self.o.at(start), self.n.at(loc), self.o.at(loc));
            self.root(K::Tok, start)?;
            if (la == NULL) != (lb == NULL) || (la != NULL && la - sa != lb - sb) { return Err(differ("how far a token list is read")); }
            if la != lb { self.typed.insert(loc); }
        }
        self.dead.push((at!(input_stack) + top as usize * size, at!(input_stack) + (top as usize + 1) * size));
        let params = self.tex.param_ptr;
        for i in 0..params { self.root(K::Tok, at!(param_stack) + 4 * i as usize)?; }
        self.dead.push((at!(param_stack) + 4 * params as usize, at!(param_stack) + 4 * (params as usize + 1)));
        Ok(())
    }

    fn variables(&mut self) -> R {
        self.root(K::Cond, at!(cond_ptr))?;
        self.from("the conditions")?;
        for i in 0..5 { self.root(K::Tok, at!(cur_mark) + 4 * i)?; }
        for i in 0..7 { self.root(K::SaIndex(0), at!(sa_root) + 4 * i)?; }
        self.root(K::SaChain, at!(sa_chain))?;
        let open = self.tex.in_open.max(0) as usize;
        for k in 1..=open { self.root(K::Alias, at!(if_stack) + 4 * k)?; }
        self.dead.push((at!(if_stack) + 4 * (open + 1), at!(if_stack) + core::mem::size_of_val(&self.tex.if_stack)));
        self.from("the marks and the sparse arrays")?;
        self.root(K::Ones, at!(LR_ptr))?;
        self.root(K::List, at!(alt_rule))?;
        self.from("LR_ptr and alt_rule")?;
        if self.tex.pseudo_files != NULL || self.o.at(at!(pseudo_files)) != NULL { return Err("\\scantokens is being read".to_string()); }
        if self.tex.align_ptr != NULL || self.o.at(at!(align_ptr)) != NULL || self.tex.cur_align != NULL || self.o.at(at!(cur_align)) != NULL {
            return Err("an alignment is open".to_string());
        }
        let (g, h) = (self.tex.last_glue, self.o.at(at!(last_glue)));
        if g != MAX_HALFWORD || h != MAX_HALFWORD {
            if g == MAX_HALFWORD || h == MAX_HALFWORD { return Err(differ("\\lastskip")); }
            self.root(K::Glue, at!(last_glue))?;
        }
        if self.n.rh(PAGE_INS_HEAD) != PAGE_INS_HEAD || self.o.rh(PAGE_INS_HEAD) != PAGE_INS_HEAD {
            return Err("an insertion is on the page".to_string());
        }
        self.work.push((K::Head, PAGE_HEAD, PAGE_HEAD));
        self.root(K::Alias, at!(page_tail))?;
        self.from("the page")?;
        self.root(K::List, at!(disc_ptr) + 4 * LAST_BOX_CODE as usize)?;
        self.root(K::List, at!(disc_ptr) + 4 * VSPLIT_CODE as usize)?;
        self.from("the discards")?;
        if self.tex.disc_ptr[LAST_BOX_CODE] != NULL {
            self.root(K::Alias, at!(disc_ptr) + 4 * COPY_CODE as usize)?;
        } else {
            self.typed.insert(at!(disc_ptr) + 4 * COPY_CODE as usize);
        }
        for list in [at!(pdf_font_list), at!(pdf_obj_list), at!(pdf_xform_list), at!(pdf_ximage_list), at!(pdf_annot_list), at!(pdf_link_list), at!(pdf_dest_list), at!(pdf_bead_list)] {
            self.typed.insert(list);
        }
        for toks in [at!(pdf_info_toks), at!(pdf_catalog_toks), at!(pdf_names_toks), at!(pdf_trailer_toks), at!(pdf_trailer_id_toks)] {
            self.root(K::Tok, toks)?;
        }
        if self.tex.pdf_link_stack_ptr != 0 || self.o.at(at!(pdf_link_stack_ptr)) != 0 { return Err("a link goes over the page".to_string()); }
        self.dead.push((at!(pdf_link_stack), at!(pdf_link_stack) + core::mem::size_of_val(&self.tex.pdf_link_stack)));
        for f in 0..=self.tex.font_ptr { self.root(K::Glue, at!(font_glue) + 4 * f as usize)?; }
        self.from("the fonts' glue")?;
        for h in 0..=self.tex.hyph_size.min(crate::state::HYPH_CAP as i32 - 1) { self.root(K::Ones, at!(hyph_list) + 4 * h as usize)?; }
        self.from("the hyphenation exceptions")?;
        for spec in [ZERO_GLUE, FIL_GLUE, FILL_GLUE, SS_GLUE, FIL_NEG_GLUE] { self.glue(spec, spec)?; }
        for place in [
            at!(temp_ptr), at!(cur_box), at!(def_ref), at!(cur_ptr), at!(g),
            at!(just_box), at!(passive), at!(printed_node), at!(cur_p), at!(prev_p), at!(first_p), at!(prev_char_p),
            at!(best_bet), at!(last_leftmost_char), at!(last_rightmost_char), at!(last_line_fill),
            at!(ha), at!(hb), at!(init_list), at!(cur_q), at!(lig_stack), at!(main_p), at!(save_tail), at!(prev_tail),
            at!(adjust_tail), at!(pre_adjust_tail), at!(cur_mlist), at!(cur_span), at!(cur_loop), at!(cur_head), at!(cur_tail), at!(cur_pre_head), at!(cur_pre_tail),
            at!(hlist_stack_level), at!(best_page_break),
        ] {
            self.typed.insert(place);
        }
        self.dead.push((at!(best_place), at!(best_place) + core::mem::size_of_val(&self.tex.best_place)));
        self.dead.push((at!(pstack), at!(pstack) + core::mem::size_of_val(&self.tex.pstack)));
        self.dead.push((at!(hlist_stack), at!(hlist_stack) + core::mem::size_of_val(&self.tex.hlist_stack)));
        for (place, n) in [(at!(avail), 4), (at!(rover), 4), (at!(hi_mem_min), 4), (at!(lo_mem_max), 4), (at!(toks_top), 4), (at!(tok_free), 4 * 256), (at!(v_mem.sized), 4 * crate::mem::SIZED as usize)] {
            self.dead.push((place, place + n));
        }
        Ok(())
    }

    fn walk(&mut self, passed: Option<&dyn Fn(usize) -> bool>) -> R {
        self.variables()?;
        self.nest()?; self.from("the lists under way")?;
        self.input()?; self.from("the input stack")?;
        self.save_stack()?; self.from("the save stack")?;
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
        self.eqtb()?; self.from("eqtb")?;
        self.aliases_hold()?;
        self.account()?;
        self.collisions()
    }

    fn aliases_hold(&mut self) -> R {
        for &(a, b) in &self.aliases {
            if a == NULL || b == NULL {
                if a != b { return Err(differ("whether a pointer to a node of some list is null")); }
            } else if self.fwd.get(&a) != Some(&b) {
                return Err(differ(&format!("which node of a list a pointer names: {a} and {b}")));
            }
        }
        Ok(())
    }

    fn account(&mut self) -> R {
        let (lo_n, lo_o) = (self.unseen_lo(false)?, self.unseen_lo(true)?);
        let total = |g: &[(i32, i32)]| g.iter().map(|g| g.1 as i64).sum::<i64>();
        let (words, words_o) = (total(&lo_n), total(&lo_o));
        let (mut both_lo, mut i, mut j) = (Vec::new(), 0, 0);
        while i < lo_n.len() && j < lo_o.len() {
            let (a, b) = (lo_n[i], lo_o[j]);
            let (from, to) = (a.0.max(b.0), (a.0 + a.1).min(b.0 + b.1));
            if from < to { both_lo.push((from, to - from)); }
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
                    if x != y { self.for_good = true; return Err(differ(&format!("the token list {p} that nothing points to"))); }
                    if k > 0 && x == 0 { break; }
                }
            }
        }
        if self.audit && (words != 0 || !hi_n.is_empty() || !toks_n.is_empty()) {
            self.note(format!("in use and in no list: {words} words of nodes, {} one-word nodes, {} token lists", hi_n.len(), toks_n.len()));
        }
        self.unseen = (both_lo, both_hi);
        Ok(())
    }

    fn collisions(&mut self) -> R {
        let mut moved: HashSet<i32, BuildHasherDefault<PlaceHasher>> = HashSet::default();
        let (mut min_moved, mut max_moved) = (i32::MAX, i32::MIN);
        for (a, b) in self.fwd.iter().chain(self.tfwd.iter()) {
            if a != b {
                for x in [*a, *b] {
                    if x >= MEM_SPLIT {
                        moved.insert(x);
                        min_moved = min_moved.min(x);
                        max_moved = max_moved.max(x);
                    }
                }
            }
        }
        if moved.is_empty() { return Ok(()); }
        let span = max_moved.wrapping_sub(min_moved) as u32;
        if self.dead.len() > 1 {
            self.dead.sort_unstable_by_key(|&(a, b)| (a, b));
            let mut w = 0usize;
            for i in 1..self.dead.len() {
                let (a, b) = self.dead[i];
                if a <= self.dead[w].1 { self.dead[w].1 = self.dead[w].1.max(b); } else { w += 1; self.dead[w] = (a, b); }
            }
            self.dead.truncate(w + 1);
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
                if (x.wrapping_sub(min_moved) as u32) <= span && moved.contains(&x) {
                    return Err(format!("the word {p} of a node in no list holds the number {x}, which is a place that moved"));
                }
            }
        }
        let is_dead = |dead: &[(usize, usize)], p: usize| -> bool {
            let idx = dead.partition_point(|&(a, _)| a <= p);
            idx > 0 && p < dead[idx - 1].1
        };
        for (what, from, to) in ranges {
            let mut p = from;
            while p < to {
                let x = self.n.at(p);
                if (x.wrapping_sub(min_moved) as u32) <= span && moved.contains(&x) && !self.typed.contains(&p) && !is_dead(&self.dead, p) {
                    return Err(format!("{what} hold the number {x} at {}, which is a place that moved, and nothing says what it is there", p - from));
                }
                p += 4;
            }
        }
        Ok(())
    }
}

fn pair(fwd: &mut Places, back: &mut Places, a: i32, b: i32) -> Result<bool, ()> {
    if let Some(&x) = fwd.get(&a) { return if x == b { Ok(false) } else { Err(()) }; }
    if back.contains_key(&b) || (a != b && fwd.get(&b) == Some(&b)) { return Err(()); }
    if a != b { back.insert(b, a); }
    fwd.insert(a, b);
    Ok(true)
}

impl Tex {
    pub(super) fn pages_iso(&self, old: Option<&OldPages>, passed: Option<&dyn Fn(usize) -> bool>) -> Result<Iso, (String, bool, bool)> {
        let mut t = Trace::new(self, old);
        if let Err(why) = t.walk(passed) { return Err((why, t.for_good, t.long)); }
        let moved = t.fwd.iter().chain(t.tfwd.iter()).filter(|(a, b)| a != b).count();
        let mut notes: Vec<(String, u32)> = t.notes.into_iter().collect();
        notes.sort();
        Ok(Iso { typed: t.typed, dead: t.dead, seen: (t.lo_words, t.hi_nodes, t.tok_cells, moved), notes })
    }

    pub(super) fn pages_iso_audit(&mut self) {
        match self.pages_iso(None, None) {
            Ok(iso) => {
                self.checkpoint_say(&format!("iso: audit at page {}: {} words of nodes, {} one-word nodes, {} cells of the token heap", self.total_pages, iso.seen.0, iso.seen.1, iso.seen.2));
                for (note, n) in &iso.notes { self.checkpoint_say(&format!("iso: note: {note} ({n})")); }
            }
            Err((why, ..)) => self.checkpoint_say(&format!("iso: audit fails at page {}: {}", self.total_pages, why)),
        }
    }
}
