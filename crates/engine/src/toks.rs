//! §311-318 Part 20: contiguous `i32` token heap (`[hdr=(rc<<8)|class][t0..tn][0]`), LIFO builder `tb`, and transient stack `tx`.
#![forbid(unsafe_code)]
#![deny(unreachable_patterns, unused_variables)]
#![allow(non_snake_case, unused_mut, unused_imports)]

use crate::access::*;
use crate::consts::*;
use crate::host::*;
use crate::raw::*;
use crate::state::*;

crate::pod_struct! {
    pub struct Vars {
        #[cfg(feature = "tight_heap")]
        pub tight_limit: i32,
    }
}

pub const TOKS_FIRST_FREE: i32 = OMIT_TEMPLATE + 4;
const ANY_USER_OUTER: i32 = OMIT_TEMPLATE + 3;
const _: () = assert!(ANY_USER_OUTER > NULL_LIST && ANY_USER_OUTER < TOKS_FIRST_FREE);
const _: () = assert!(NULL_LIST > 255);
const _: () = assert!(NULL_LIST as usize > BUF_CAP);
pub const EXACT_CLASSES: usize = 65;
pub const ARG_CLEAN: i32 = 1 << 28;
pub const NUM_CLASSES: usize = 256;
const TOKS_SHOW_ROOM: usize = 256;
const _: () = assert!(TOKS_SHOW_ROOM >= 3);
const TOKS_LIMIT: usize = TOKS_CAP - TOKS_SHOW_ROOM;
#[cfg(feature = "tight_heap")]
const TIGHT_CELLS: i32 = 400_000;
pub(crate) const TOK_MARK: i32 = i32::MIN;

pub const CLASS_CAP: [i32; NUM_CLASSES] = {
    let (mut t, mut c) = ([0i32; NUM_CLASSES], 0);
    while c < EXACT_CLASSES { t[c] = c as i32; c += 1; }
    while c < NUM_CLASSES {
        let prev = t[c - 1] as i64;
        let next = prev + prev / 8 + 1;
        t[c] = if next > TOKS_CAP as i64 { TOKS_CAP as i32 } else { next as i32 };
        c += 1;
    }
    t
};

#[inline(always)]
pub fn class_for(n: i32) -> usize { if (n as usize) < EXACT_CLASSES { n as usize } else { class_for_large(n) } }

#[cold]
fn class_for_large(n: i32) -> usize {
    let (mut lo, mut hi) = (EXACT_CLASSES, NUM_CLASSES - 1);
    while lo < hi {
        let mid = (lo + hi) / 2;
        if CLASS_CAP[mid] >= n { hi = mid; } else { lo = mid + 1; }
    }
    lo
}

impl Tex {
    pub fn toks_init(&mut self) {
        (self.toks[NULL_LIST], self.toks[NULL_LIST + 1]) = (0, 0);
        (self.toks[OMIT_TEMPLATE], self.toks[OMIT_TEMPLATE + 1], self.toks[OMIT_TEMPLATE + 2]) = (1, END_TEMPLATE_TOKEN, 0);
        (self.toks_top, self.tb_ptr, self.tx_ptr, self.tb_def_mark, self.tb_match_mark, self.tb_align_mark) = (TOKS_FIRST_FREE, 0, 0, 0, 0, 0);
        for c in 0..NUM_CLASSES { self.tok_free[c as i32] = 0; }
    }

    #[inline(always)]
    fn tok_alloc_class(&mut self, c: usize) -> i32 {
        let p = self.tok_free[c as i32];
        if p != 0 {
            self.tok_free[c as i32] = self.toks[p + 1];
            self.toks[p] = c as i32;
            p
        } else { self.tok_bump(c, CLASS_CAP[c], false) }
    }

    #[cold]
    #[inline(never)]
    fn tok_bump(&mut self, c: usize, n: i32, moved: bool) -> i32 {
        let (p, cells) = (self.toks_top, CLASS_CAP[c] + 2);
        if cells as i64 + p as i64 > self.v_webmem.toks_watch as i64 { return self.web_bump(c, n, moved); }
        self.toks_top = p + cells;
        self.toks[p] = c as i32;
        p
    }

    pub(crate) fn tok_bump_real(&mut self, c: usize) -> i32 {
        let (p, cells) = (self.toks_top, CLASS_CAP[c] + 2);
        if cells as i64 + p as i64 > self.toks_limit() { return self.tok_reclaim(c); }
        self.toks_top = p + cells;
        self.toks[p] = c as i32;
        p
    }

    #[cold]
    #[inline(never)]
    fn tok_reclaim(&mut self, c: usize) -> i32 {
        let p = self.tok_try_reclaim(c);
        if p == 0 { self.tok_overflow(); }
        p
    }

    #[cold]
    #[inline(never)]
    fn tok_try_reclaim(&mut self, c: usize) -> i32 {
        self.web_before_reclaim();
        let p = self.tok_reclaim_block(c);
        self.web_after_reclaim(p);
        p
    }

    fn tok_reclaim_block(&mut self, c: usize) -> i32 {
        if let Some(p) = self.tok_split(c) { return p; }
        self.tok_coalesce();
        let (p, cells) = (self.toks_top, CLASS_CAP[c] + 2);
        if cells as i64 + p as i64 <= self.toks_limit() { self.toks_top = p + cells; self.toks[p] = c as i32; return p; }
        let p = self.tok_free[c as i32];
        if p != 0 { self.tok_free[c as i32] = self.toks[p + 1]; self.toks[p] = c as i32; return p; }
        self.tok_split(c).unwrap_or(0)
    }

    fn tok_split(&mut self, c: usize) -> Option<i32> {
        let cells = CLASS_CAP[c] + 2;
        for d in c + 1..NUM_CLASSES {
            let p = self.tok_free[d as i32];
            if p != 0 {
                self.tok_free[d as i32] = self.toks[p + 1];
                let rest = CLASS_CAP[d] + 2 - cells;
                if rest == 1 { self.toks[p] = d as i32; } else { self.toks[p] = c as i32; self.tok_free_run(p + cells, rest); }
                return Some(p);
            }
        }
        None
    }

    fn tok_free_run(&mut self, mut p: i32, mut n: i32) {
        while n > 0 {
            let mut d = class_for(n - 2);
            if CLASS_CAP[d] + 2 > n { d -= 1; }
            if n - (CLASS_CAP[d] + 2) == 1 { d -= 1; }
            self.toks[p] = d as i32;
            self.toks[p + 1] = self.tok_free[d as i32];
            self.tok_free[d as i32] = p;
            p += CLASS_CAP[d] + 2;
            n -= CLASS_CAP[d] + 2;
        }
    }

    fn tok_coalesce(&mut self) {
        for c in 0..NUM_CLASSES {
            let mut p = self.tok_free[c as i32];
            while p != 0 { let next = self.toks[p + 1]; self.toks[p] |= TOK_MARK; p = next; }
            self.tok_free[c as i32] = 0;
        }
        let (top, mut p, mut run) = (self.toks_top, TOKS_FIRST_FREE, 0);
        while p < top {
            let h = self.toks[p];
            if h >= 0 && run != 0 { self.tok_free_run(run, p - run); run = 0; }
            else if h < 0 && run == 0 { run = p; }
            p += CLASS_CAP[(h & 0xFF) as usize] + 2;
        }
        #[cfg(feature = "checked")]
        assert!(p == top, "a block runs over the top of the heap: {} {}", p, top);
        if run != 0 {
            self.toks.as_mut_slice()[run as usize..top as usize].fill(0);
            self.toks_top = run;
        }
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn tok_overflow(&mut self) -> ! {
        self.runaway();
        self.overflow(b"main memory size", self.main_memory_size())
    }

    #[cold]
    pub fn main_memory_size(&self) -> i32 { self.main_memory + self.extra_mem_top + self.extra_mem_bot }

    #[inline(always)]
    pub fn tok_alloc(&mut self, n: i32) -> i32 {
        if (n as usize) < EXACT_CLASSES { self.tok_alloc_class(n as usize) } else { self.tok_alloc_large(n, false) }
    }

    #[inline(always)]
    fn tok_alloc_moved(&mut self, n: i32) -> i32 {
        if (n as usize) < EXACT_CLASSES {
            let c = n as usize;
            let p = self.tok_free[c as i32];
            if p != 0 { self.tok_free[c as i32] = self.toks[p + 1]; self.toks[p] = c as i32; p } else { self.tok_bump(c, n, true) }
        } else { self.tok_alloc_large(n, true) }
    }

    #[cold]
    #[inline(never)]
    fn tok_alloc_large(&mut self, n: i32, moved: bool) -> i32 {
        let c = class_for_large(n);
        let p = self.tok_free[c as i32];
        if p == 0 { return self.tok_bump(c, n, moved); }
        let was = self.web_free_len_if_fine(p, c);
        self.tok_free[c as i32] = self.toks[p + 1];
        self.toks[p] = c as i32;
        if !self.web_large_reused(was, n, moved) { self.tok_overflow(); }
        p
    }

    #[cfg(not(feature = "tight_heap"))]
    #[inline(always)]
    pub(crate) fn toks_limit(&self) -> i64 { TOKS_LIMIT as i64 }

    #[cfg(feature = "tight_heap")]
    pub(crate) fn toks_limit(&mut self) -> i64 {
        if self.ini_version { return TOKS_LIMIT as i64; }
        if self.v_toks.tight_limit == 0 { self.v_toks.tight_limit = self.toks_top + TIGHT_CELLS; }
        self.v_toks.tight_limit as i64
    }

    #[inline(always)]
    pub fn tok_try_alloc(&mut self, n: i32) -> i32 {
        if (n as usize) >= EXACT_CLASSES { return self.tok_try_alloc_large(n); }
        let c = n as usize;
        let p = self.tok_free[c as i32];
        if p != 0 { self.tok_free[c as i32] = self.toks[p + 1]; self.toks[p] = c as i32; p } else { self.tok_try_bump(c, n) }
    }

    #[cold]
    #[inline(never)]
    fn tok_try_alloc_large(&mut self, n: i32) -> i32 {
        let c = class_for_large(n);
        let p = self.tok_free[c as i32];
        if p == 0 { return self.tok_try_bump(c, n); }
        let was = self.web_free_len_if_fine(p, c);
        self.tok_free[c as i32] = self.toks[p + 1];
        self.toks[p] = c as i32;
        if !self.web_large_reused(was, n, false) {
            self.toks[p + 1] = self.tok_free[c as i32];
            self.tok_free[c as i32] = p;
            return 0;
        }
        p
    }

    #[cold]
    #[inline(never)]
    fn tok_try_bump(&mut self, c: usize, n: i32) -> i32 {
        let (p, cells) = (self.toks_top, CLASS_CAP[c] + 2);
        if cells as i64 + p as i64 > self.v_webmem.toks_watch as i64 { return self.web_try_bump(c, n); }
        self.toks_top = p + cells;
        self.toks[p] = c as i32;
        p
    }

    pub(crate) fn tok_try_bump_real(&mut self, c: usize) -> i32 {
        let (p, cells) = (self.toks_top, CLASS_CAP[c] + 2);
        if cells as i64 + p as i64 > self.toks_limit() { return self.tok_try_reclaim(c); }
        self.toks_top = p + cells;
        self.toks[p] = c as i32;
        p
    }

    #[inline(always)]
    fn tok_release(&mut self, p: i32) {
        #[cfg(feature = "checked")]
        assert!(p >= NULL_LIST && p < self.toks_top, "tok_release of a bad block {}", p);
        let c = self.toks[p] & 0xFF;
        self.toks[p + 1] = self.tok_free[c];
        self.tok_free[c] = p;
    }

    #[inline(always)]
    pub fn flush_list(&mut self, p: i32) { if p != NULL { self.tok_release(p); } }

    #[inline(always)]
    pub fn arg_release(&mut self, p: i32) {
        if p != NULL {
            let h = self.toks[p];
            if h & 0x0FFF_FF00 == 0 { self.tok_release(p); } else { self.toks[p] = h - 256; }
        }
    }

    #[inline(always)]
    pub fn token_ref_count(&self, p: i32) -> i32 { self.toks[p] >> 8 }

    #[inline(always)]
    pub fn set_token_ref_count(&mut self, p: i32, r: i32) { self.toks[p] = (r << 8) | (self.toks[p] & 0xFF); }

    #[inline(always)]
    pub fn add_token_ref(&mut self, p: i32) {
        #[cfg(feature = "checked")]
        assert!(p != NULL, "add_token_ref of the null list");
        self.toks[p] = self.toks[p].wrapping_add(256);
    }

    #[inline(always)]
    pub fn delete_token_ref(&mut self, p: i32) {
        #[cfg(feature = "checked")]
        assert!(p != NULL, "delete_token_ref of the null list");
        if self.toks[p] < 256 { self.v_webmem.heads -= 1; self.tok_release(p); } else { self.toks[p] -= 256; }
    }

    #[inline]
    pub fn flush_ref(&mut self, p: i32) { self.v_webmem.heads -= 1; self.tok_release(p); }

    #[inline]
    pub fn drop_ref(&mut self) { self.v_webmem.heads -= 1; }

    #[inline(always)]
    pub fn tb_mark(&self) -> i32 { self.tb_ptr }

    #[inline(always)]
    pub fn tb_push(&mut self, t: i32) {
        #[cfg(feature = "checked")]
        assert!(t != 0, "the token 0 would terminate the list");
        let i = self.tb_ptr;
        if i >= self.tb_limit { return self.tb_push_past_limit(t); }
        self.tb[i] = t;
        self.tb_ptr = i + 1;
    }

    #[cold]
    #[inline(never)]
    fn tb_push_past_limit(&mut self, t: i32) {
        if !self.web_room(1) { self.tb_overflow(); }
        let i = self.tb_ptr;
        self.tb[i] = t;
        self.tb_ptr = i + 1;
    }

    #[cold]
    #[inline(never)]
    pub fn tb_overflow(&mut self) -> ! { self.runaway(); self.overflow(b"main memory size", self.main_memory_size()) }

    #[inline(always)]
    pub fn tb_len(&self, m: i32) -> i32 { self.tb_ptr - m }

    #[inline]
    fn tb_copy_out(&mut self, a: i32, b: i32) -> i32 {
        let n = b - a;
        let p = self.tok_alloc_moved(n);
        self.toks.copy_cells_from(p + 1, &self.tb, a, n);
        self.toks[p + 1 + n] = 0;
        p
    }

    #[inline(always)]
    pub fn tb_push_range(&mut self, a: i32, b: i32) {
        let n = b - a;
        if n > 0 {
            let o = self.tb_ptr;
            if o + n > self.tb_limit && !self.web_room(n) {
                let room = self.tb_limit - o;
                self.tb.copy_cells_from(o, &self.toks, a, room);
                self.tb_ptr = o + room;
                self.tb_overflow();
            }
            self.tb.copy_cells_from(o, &self.toks, a, n);
            self.tb_ptr = o + n;
        }
    }

    #[inline(always)]
    pub fn tb_put_range(&mut self, a: i32, b: i32) {
        let n = b - a;
        if n > 0 { let o = self.tb_ptr; self.tb.copy_cells_from(o, &self.toks, a, n); self.tb_ptr = o + n; }
    }

    #[inline(always)]
    pub fn tok_from_range(&mut self, a: i32, b: i32) -> i32 {
        let n = b - a;
        if n <= 0 { return NULL; }
        let p = self.tok_try_alloc(n);
        if p != 0 { self.toks.copy_cells_within(a, p + 1, n); self.toks[p + 1 + n] = 0; }
        p
    }

    #[inline(always)]
    pub fn any_user_outer(&self) -> bool { self.toks[ANY_USER_OUTER] != 0 }

    pub fn arg_share_off(&mut self) { self.toks[ANY_USER_OUTER] = 1; }

    #[inline(always)]
    pub fn note_outer_meaning(&mut self, t: i32) { if t >= OUTER_CALL && t <= DONT_EXPAND { self.toks[ANY_USER_OUTER] = 1; } }

    #[inline]
    pub fn tb_commit(&mut self, m: i32) -> i32 {
        let top = self.tb_ptr;
        let p = if top == m { NULL } else { self.tb_copy_out(m, top) };
        self.tb_ptr = m;
        p
    }

    #[inline]
    pub fn tb_commit_ref(&mut self, m: i32) -> i32 { let top = self.tb_ptr; let p = self.tb_copy_out(m, top); self.tb_ptr = m; p }

    #[inline]
    pub(crate) fn tb_commit_ref_prefix(&mut self, m: i32, prefix: i32) -> i32 {
        let top = self.tb_ptr;
        let p = if prefix == 0 {
            self.tb_copy_out(m, top)
        } else {
            let n = top - m;
            let q = self.tok_alloc_moved(n + 1);
            self.toks[q + 1] = prefix;
            self.toks.copy_cells_from(q + 2, &self.tb, m, n);
            self.toks[q + 2 + n] = 0;
            q
        };
        self.tb_ptr = m;
        p
    }

    #[inline]
    pub fn tb_commit_strip(&mut self, m: i32) -> i32 {
        let top = self.tb_ptr;
        let p = if top - m <= 2 { NULL } else { self.tb_copy_out(m + 1, top - 1) };
        self.tb_ptr = m;
        p
    }

    #[inline(always)]
    pub fn tb_discard(&mut self, m: i32) { self.tb_ptr = m; }

    pub fn tb_show(&mut self, m: i32, l: i32) {
        let top = self.toks_top;
        let n = (self.tb_ptr - m).min(TOKS_CAP as i32 - top - 1);
        self.toks.copy_cells_from(top, &self.tb, m, n);
        self.toks[top + n] = 0;
        self.toks_top = top + n + 1;
        self.show_token_list(top, NULL, l);
        self.toks_top = top;
        self.toks.as_mut_slice()[top as usize..(top + n + 1) as usize].fill(0);
    }

    pub fn tb_push_list(&mut self, p: i32) { let n = self.tok_len(p); self.tb_push_range(p + 1, p + 1 + n); }

    #[inline(always)]
    pub fn tx_mark(&self) -> i32 { self.tx_ptr }

    #[inline(always)]
    pub fn tx_push(&mut self, t: i32) {
        let i = self.tx_ptr;
        if i >= self.tx_limit { return self.tx_push_past_limit(t); }
        self.tx[i] = t;
        self.tx_ptr = i + 1;
    }

    #[cold]
    #[inline(never)]
    fn tx_push_past_limit(&mut self, t: i32) {
        if !self.web_tx_room() { self.tx_overflow(); }
        let i = self.tx_ptr;
        self.tx[i] = t;
        self.tx_ptr = i + 1;
    }

    #[cold]
    #[inline(never)]
    pub fn tx_overflow(&mut self) -> ! { self.runaway(); self.overflow(b"main memory size", self.main_memory_size()) }

    #[inline(always)]
    pub fn tx_len(&self, m: i32) -> i32 { self.tx_ptr - m }

    pub fn tx_commit(&mut self, m: i32) -> i32 {
        let top = self.tx_ptr;
        let p = if top == m { NULL } else {
            let n = top - m;
            let q = self.tok_alloc_moved(n);
            self.toks.copy_cells_from(q + 1, &self.tx, m, n);
            self.toks[q + 1 + n] = 0;
            q
        };
        self.tx_ptr = m;
        p
    }

    #[inline(always)]
    pub fn tx_discard(&mut self, m: i32) { self.tx_ptr = m; }

    #[inline(always)]
    pub fn tok_one(&mut self, t: i32) -> i32 {
        let p = self.tok_alloc_class(1);
        (self.toks[p + 1], self.toks[p + 2]) = (t, 0);
        p
    }

    #[inline(always)]
    pub fn tok_two(&mut self, t0: i32, t1: i32) -> i32 {
        let p = self.tok_alloc_class(2);
        (self.toks[p + 1], self.toks[p + 2], self.toks[p + 3]) = (t0, t1, 0);
        p
    }

    pub fn tok_len(&self, p: i32) -> i32 {
        let mut i = p + 1;
        while self.toks[i] != 0 { i += 1; }
        i - (p + 1)
    }

    #[inline(always)]
    pub fn tok_is_empty(&self, p: i32) -> bool { self.toks[p + 1] == 0 }

    pub fn tok_copy(&mut self, p: i32) -> i32 {
        if p == NULL { return NULL; }
        let n = self.tok_len(p);
        let q = self.tok_alloc(n);
        self.toks.copy_cells_within(p + 1, q + 1, n + 1);
        q
    }

    pub fn tok_prepend(&mut self, p: i32, t: i32) -> i32 {
        let n = self.tok_len(p);
        let q = self.tok_alloc_moved(n + 1);
        self.toks[q + 1] = t;
        self.toks.copy_cells_within(p + 1, q + 2, n + 1);
        self.flush_list(p);
        q
    }

    pub fn tok_append(&mut self, p: i32, t: i32) -> i32 {
        let n = self.tok_len(p);
        let q = self.tok_alloc_moved(n + 1);
        self.toks.copy_cells_within(p + 1, q + 1, n);
        (self.toks[q + 1 + n], self.toks[q + 2 + n]) = (t, 0);
        self.flush_list(p);
        q
    }

    pub fn tok_concat(&mut self, q: i32, r: i32) -> i32 {
        if q == NULL { return r; }
        self.drop_ref();
        let (nq, nr) = (self.tok_len(q), self.tok_len(r));
        let p = self.tok_alloc_moved(nq + nr);
        self.toks.copy_cells_within(q + 1, p + 1, nq);
        self.toks.copy_cells_within(r + 1, p + 1 + nq, nr + 1);
        self.flush_list(q); self.flush_list(r);
        p
    }

    pub fn back_prepend(&mut self, t: i32) {
        let (old, l) = (self.cur_input.start_field, self.cur_input.loc_field);
        let mut e = l;
        while self.toks[e] != 0 { e += 1; }
        let q = self.tok_alloc_moved(e - l + 1);
        self.toks[q + 1] = t;
        self.toks.copy_cells_within(l, q + 2, e - l + 1);
        self.flush_list(old);
        (self.cur_input.start_field, self.cur_input.loc_field) = (q, q + 1);
    }

    #[inline(always)]
    pub fn at_list_end(&self) -> bool { self.cur_input.state_field == TOKEN_LIST && self.toks[self.cur_input.loc_field] == 0 }

    #[inline]
    pub fn rec_at_list_end(&self, r: InStateRecord) -> bool { r.state_field == TOKEN_LIST && self.toks[r.loc_field] == 0 }

    /// §314
    pub fn show_token_list(&mut self, mut p: i32, q: i32, l: i32) {
        let (mut match_chr, mut n) = (b'#' as i32, b'0' as i32);
        self.tally = 0;
        let to_string = self.selector == NEW_STRING && !self.message_printing && self.str_ptr > 255;
        loop {
            if to_string { p = self.show_chars_to_string(p, q, l); }
            if !(self.toks_show_more(p) && self.tally < l) { break; }
            if p == q { self.set_trick_count(); }
            if p < 0 || p >= self.toks_top { self.print_esc_s(b"CLOBBERED."); return; }
            let t = self.toks[p];
            if t >= CS_TOKEN_FLAG {
                self.print_cs(t - CS_TOKEN_FLAG);
            } else if t < 0 {
                self.print_esc_s(b"BAD.");
            } else {
                let (m, c) = (t / 256, t % 256);
                match m {
                    LEFT_BRACE | RIGHT_BRACE | MATH_SHIFT | TAB_MARK | SUP_MARK | SUB_MARK | SPACER | LETTER | OTHER_CHAR => self.print(c),
                    MAC_PARAM => { self.print(c); self.print(c); }
                    OUT_PARAM => {
                        self.print(match_chr);
                        if c <= 9 { self.print_char(c + b'0' as i32); } else { self.print_char(b'!' as i32); return; }
                    }
                    MATCH => { match_chr = c; self.print(c); n += 1; self.print_char(n); if n > b'9' as i32 { return; } }
                    END_MATCH => if c == 0 { self.print_s(b"->"); }
                    _ => self.print_esc_s(b"BAD."),
                }
            }
            p += 1;
        }
        if self.toks_show_more(p) { self.print_esc_s(b"ETC."); }
    }

    #[inline(always)]
    fn show_chars_to_string(&mut self, mut p: i32, q: i32, l: i32) -> i32 {
        const PRINTS_C: u32 = 1 << LEFT_BRACE | 1 << RIGHT_BRACE | 1 << MATH_SHIFT | 1 << TAB_MARK
            | 1 << SUP_MARK | 1 << SUB_MARK | 1 << SPACER | 1 << LETTER | 1 << OTHER_CHAR;
        let (top, mut tally, mut k, pool_size) = (self.toks_top, self.tally, self.pool_ptr, self.pool_size);
        while p > 0 && p < top && p != q && tally < l {
            let t = self.toks[p];
            if t <= 0 || t >= CS_TOKEN_FLAG || PRINTS_C >> (t >> 8) & 1 == 0 { break; }
            if k < pool_size { self.str_pool.put(k, t & 255); k += 1; }
            tally += 1; p += 1;
        }
        (self.pool_ptr, self.tally) = (k, tally);
        p
    }

    fn toks_show_more(&self, p: i32) -> bool { p < 0 || p >= self.toks_top || self.toks[p] != 0 }

    /// §317
    pub fn token_show(&mut self, p: i32) { if p != NULL { self.show_token_list(p + 1, NULL, 10000000); } }

    /// §318
    pub fn print_meaning(&mut self) {
        self.print_cmd_chr(self.cur_cmd, self.cur_chr);
        if self.cur_cmd >= CALL {
            self.print_char(b':' as i32); self.print_ln(); self.token_show(self.cur_chr);
        } else if self.cur_cmd == TOP_BOT_MARK && self.cur_chr < MARKS_CODE {
            if self.v_image.cm.rec != 0 { self.cm_abort("a mark"); }
            self.print_char(b':' as i32); self.print_ln(); self.token_show(self.cur_mark[self.cur_chr]);
        }
    }
}

#[cfg(test)]
pub(crate) mod testkit {
    use super::*;

    pub fn machine() -> &'static mut Tex {
        let t = Tex::alloc();
        t.toks_init();
        (t.stack_size, t.param_size, t.buf_size, t.pool_size, t.max_in_open, t.expand_depth, t.align_state) = (5000, 5000, 100000, 100000, 15, 10000, 1000000);
        (t.no_new_control_sequence, t.OK_to_interrupt, t.deletions_allowed, t.first, t.last) = (true, true, true, 1, 1);
        t.par_loc = SINGLE_BASE + b'P' as i32;
        t.par_token = CS_TOKEN_FLAG + t.par_loc;
        for k in 0..256 { t.xord[k] = k as u8; t.xchr[k] = k as u8; t.set_cat_code(k, OTHER_CHAR); }
        for k in (b'a'..=b'z').chain(b'A'..=b'Z') { t.set_cat_code(k as i32, LETTER); }
        for (c, v) in [
            (b'\\', ESCAPE), (b'%', COMMENT), (127, INVALID_CHAR), (0, IGNORE), (13, CAR_RET), (b' ', SPACER),
            (b'{', LEFT_BRACE), (b'}', RIGHT_BRACE), (b'$', MATH_SHIFT), (b'&', TAB_MARK), (b'#', MAC_PARAM),
            (b'^', SUP_MARK), (b'_', SUB_MARK), (b'~', ACTIVE_CHAR),
        ] { t.set_cat_code(c as i32, v); }
        t.set_end_line_char(-1); t.set_state(NEW_LINE); t.set_start(1); t.set_loc(1); t.set_limit(0); t.set_name(1); t.set_index(0);
        t
    }
}
