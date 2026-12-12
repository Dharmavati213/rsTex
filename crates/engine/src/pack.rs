//! §816-855 Part 33: packaging.
#![forbid(unsafe_code)]
#![deny(unreachable_patterns, unused_variables)]
#![allow(non_snake_case, unused_mut, unused_imports)]

use crate::access::*;
use crate::consts::*;
use crate::host::*;
use crate::raw::*;
use crate::state::*;

const SUBST_MEMO_SIZE: usize = 1 << 10;
const CHAR_EX_MEMO_SIZE: usize = 1 << 11;
pub(crate) const LEFT_PROT_SIZE: usize = 256;
pub(crate) const HYPH_CACHE_SIZE: usize = 1024;

#[derive(Clone, Copy, Default)]
pub(crate) struct LeftProtEntry {
    pub(crate) epoch: u32,
    pub(crate) l_key: i32,
    pub(crate) pw: i32,
    pub(crate) leftmost: i32,
}

#[derive(Clone, Copy)]
pub(crate) struct HyphCacheEntry {
    pub(crate) trie_max: i32,
    pub(crate) hyph_count: i32,
    pub(crate) epoch: u32,
    pub(crate) cur_lang: u16,
    pub(crate) l_hyf: u8,
    pub(crate) r_hyf: u8,
    pub(crate) hn: u8,
    pub(crate) found: bool,
    pub(crate) hyf: [u8; 64],
    pub(crate) word: [u8; 64],
}

impl Default for HyphCacheEntry {
    fn default() -> Self {
        Self { trie_max: 0, hyph_count: 0, epoch: 0, cur_lang: 0, l_hyf: 0, r_hyf: 0, hn: 0, found: false, hyf: [0; 64], word: [0; 64] }
    }
}

#[derive(Default)]
pub(crate) struct HVars {
    pub(crate) left_prot_gen: u32,
    pub(crate) left_prot: Vec<LeftProtEntry>,
    pub(crate) hyph_epoch: u32,
    pub(crate) hyph: Vec<HyphCacheEntry>,
}

crate::pod_struct! {
    /// POD state private to this module.
    pub struct Vars {
        pub subst_memo: A<u64, SUBST_MEMO_SIZE>,
        pub char_ex_memo: A<u64, { 2 * CHAR_EX_MEMO_SIZE }>,
        pub char_ex_epoch: u32,
        pub word_wrapped: bool,
    }
}

/// §108 `badness` in 64-bit `integer`.
#[inline(always)]
pub(crate) fn pack_badness(t: i64, s: i64) -> i32 {
    if t == 0 { return 0; }
    if s <= 0 { return INF_BAD; }
    let r = if t <= 7230584 {
        if s < 1663497 && t * 297 >= s * 1291 { return INF_BAD; }
        (t * 297) / s
    } else if s >= 1663497 {
        let q = s / 297;
        if t >= q.saturating_mul(1291) { return INF_BAD; }
        t / q
    } else {
        return INF_BAD;
    };
    if r > 1290 { INF_BAD }
    else if r >= 0 { ((r * r * r + 0o400000) >> 18) as i32 }
    else { ((r * r * r + 0o400000) / 0o1000000) as i32 }
}

#[inline(always)]
fn pack_glue_order(t: &A<i64, 4>) -> i32 {
    if t[FILLL] != 0 { FILLL } else if t[FILL] != 0 { FILL } else if t[FIL] != 0 { FIL } else { NORMAL }
}

impl Tex {
    /// §817
    pub fn scan_spec(&mut self, c: i32, three_codes: bool) {
        let s = if three_codes { self.saved(0) } else { 0 };
        let spec_code;
        'found: {
            if self.scan_keyword(b"to") { spec_code = EXACTLY; }
            else if self.scan_keyword(b"spread") { spec_code = ADDITIONAL; }
            else { spec_code = ADDITIONAL; self.cur_val = 0; break 'found; }
            self.scan_normal_dimen();
        }
        if three_codes { self.set_saved(0, s); self.save_ptr += 1; }
        self.set_saved(0, spec_code);
        self.set_saved(1, self.cur_val);
        self.save_ptr += 2;
        self.new_save_level(c);
        self.scan_left_brace();
    }

    /// §823
    pub fn check_expand_pars(&mut self, f: i32) -> bool {
        if self.pdf_font_step[f] == 0 || (self.pdf_font_stretch[f] == NULL_FONT && self.pdf_font_shrink[f] == NULL_FONT) {
            return false;
        }
        if self.cur_font_step < 0 { self.cur_font_step = self.pdf_font_step[f]; }
        else if self.cur_font_step != self.pdf_font_step[f] {
            self.pdf_error(b"font expansion", b"using fonts with different step of expansion in one paragraph is not allowed");
        }
        let k = self.pdf_font_stretch[f];
        if k != NULL_FONT {
            if self.max_stretch_ratio < 0 { self.max_stretch_ratio = self.pdf_font_expand_ratio[k]; }
            else if self.max_stretch_ratio != self.pdf_font_expand_ratio[k] {
                self.pdf_error(b"font expansion", b"using fonts with different limit of expansion in one paragraph is not allowed");
            }
        }
        let k = self.pdf_font_shrink[f];
        if k != NULL_FONT {
            if self.max_shrink_ratio < 0 { self.max_shrink_ratio = -self.pdf_font_expand_ratio[k]; }
            else if self.max_shrink_ratio != -self.pdf_font_expand_ratio[k] {
                self.pdf_error(b"font expansion", b"using fonts with different limit of expansion in one paragraph is not allowed");
            }
        }
        true
    }

    /// §823
    pub fn char_stretch(&mut self, f: i32, c: i32) -> i32 {
        let (k, ef) = (self.pdf_font_stretch[f], self.get_ef_code(f, c));
        if k != NULL_FONT && ef > 0 {
            let dw = self.char_width(k, self.char_info(k, c)) - self.char_width(f, self.char_info(f, c));
            if dw > 0 { return self.round_xn_over_d(dw, ef, 1000); }
        }
        0
    }

    /// §823
    pub fn char_shrink(&mut self, f: i32, c: i32) -> i32 {
        let (k, ef) = (self.pdf_font_shrink[f], self.get_ef_code(f, c));
        if k != NULL_FONT && ef > 0 {
            let dw = self.char_width(f, self.char_info(f, c)) - self.char_width(k, self.char_info(k, c));
            if dw > 0 { return self.round_xn_over_d(dw, ef, 1000); }
        }
        0
    }

    #[inline]
    pub(crate) fn pack_char_expansion(&mut self, f: i32, c: i32) -> (i32, i32) {
        let key = ((self.v_pack.char_ex_epoch as u64 + 1) << 32) | ((f as u64) << 8) | c as u64;
        let slot = 2 * ((f.wrapping_mul(43) + c) as usize & (CHAR_EX_MEMO_SIZE - 1)) as i32;
        if self.v_pack.char_ex_memo[slot] == key {
            let w = self.v_pack.char_ex_memo[slot + 1];
            return ((w >> 32) as i32, w as i32);
        }
        let (st, sh) = (self.char_stretch(f, c), self.char_shrink(f, c));
        if !self.arith_error {
            self.v_pack.char_ex_memo[slot] = key;
            self.v_pack.char_ex_memo[slot + 1] = ((st as u32 as u64) << 32) | sh as u32 as u64;
        }
        (st, sh)
    }

    #[inline]
    pub(crate) fn pack_clear_left_prot(&mut self) {
        let p = &mut self.host.hv.pdfout.pack;
        p.left_prot_gen = p.left_prot_gen.wrapping_add(1);
        if p.left_prot_gen == 0 { p.left_prot.fill(LeftProtEntry::default()); p.left_prot_gen = 1; }
    }

    #[inline]
    pub(crate) fn pack_bump_hyph_epoch(&mut self) {
        self.host.hv.pdfout.pack.hyph_epoch = self.host.hv.pdfout.pack.hyph_epoch.wrapping_add(1);
    }

    /// §823
    pub fn get_kern(&mut self, f: i32, lc: i32, rc: i32) -> i32 {
        let i = self.char_info(f, lc);
        if self.char_tag(i) != LIG_TAG { return 0; }
        let mut k = self.lig_kern_start(f, i);
        let mut j = self.font_info[k].qqqq();
        if self.skip_byte(j) > STOP_FLAG { k = self.lig_kern_restart(f, j); j = self.font_info[k].qqqq(); }
        loop {
            if self.next_char(j) == rc && self.skip_byte(j) <= STOP_FLAG && self.op_byte(j) >= KERN_FLAG {
                return self.char_kern(f, j);
            }
            if self.skip_byte(j) == 0 { k += 1; }
            else { if self.skip_byte(j) >= STOP_FLAG { return 0; } k += self.skip_byte(j) + 1; }
            j = self.font_info[k].qqqq();
        }
    }

    #[inline(always)]
    fn pack_kern_pair(&self, p: i32) -> Option<(i32, i32, i32)> {
        if self.prev_char_p == NULL || self.link(self.prev_char_p) != p || self.link(p) == NULL { return None; }
        let (mut l, mut r) = (self.prev_char_p, self.link(p));
        if !self.is_char_node(l) { if self.ty(l) == LIGATURE_NODE { l = self.lig_char(l); } else { return None; } }
        if !self.is_char_node(r) { if self.ty(r) == LIGATURE_NODE { r = self.lig_char(r); } else { return None; } }
        let f = self.font(l);
        if f != self.font(r) { return None; }
        Some((f, self.character(l), self.character(r)))
    }

    /// Combined `(kern_stretch(p), kern_shrink(p))`.
    #[inline]
    pub(crate) fn pack_kern_expansion(&mut self, p: i32) -> (i32, i32) {
        let Some((f, lc, rc)) = self.pack_kern_pair(p) else { return (0, 0); };
        let (f_st, f_sh) = (self.pdf_font_stretch[f], self.pdf_font_shrink[f]);
        if f_st == NULL_FONT && f_sh == NULL_FONT { return (0, 0); }
        let (ef, wp) = (self.get_ef_code(f, lc), self.width(p));
        let st = if f_st != NULL_FONT { let d = self.get_kern(f_st, lc, rc); self.round_xn_over_d(d - wp, ef, 1000) } else { 0 };
        let sh = if f_sh != NULL_FONT { let d = self.get_kern(f_sh, lc, rc); self.round_xn_over_d(wp - d, ef, 1000) } else { 0 };
        (st, sh)
    }

    /// §823
    pub fn kern_stretch(&mut self, p: i32) -> i32 {
        let Some((f, lc, rc)) = self.pack_kern_pair(p) else { return 0; };
        let fs = self.pdf_font_stretch[f];
        if fs == NULL_FONT { return 0; }
        let (d, ef) = (self.get_kern(fs, lc, rc), self.get_ef_code(f, lc));
        self.round_xn_over_d(d - self.width(p), ef, 1000)
    }

    /// §823
    pub fn kern_shrink(&mut self, p: i32) -> i32 {
        let Some((f, lc, rc)) = self.pack_kern_pair(p) else { return 0; };
        let fs = self.pdf_font_shrink[f];
        if fs == NULL_FONT { return 0; }
        let (d, ef) = (self.get_kern(fs, lc, rc), self.get_ef_code(f, lc));
        self.round_xn_over_d(self.width(p) - d, ef, 1000)
    }

    /// §823
    pub fn do_subst_font(&mut self, p: i32, ex_ratio: i32) {
        if !self.is_char_node(p) && self.ty(p) == DISC_NODE {
            for mut r in [self.pre_break(p), self.post_break(p)] {
                while r != NULL {
                    if self.is_char_node(r) || self.ty(r) == LIGATURE_NODE { self.do_subst_font(r, ex_ratio); }
                    r = self.link(r);
                }
            }
            return;
        }
        let mut r = if self.is_char_node(p) { p }
            else if self.ty(p) == LIGATURE_NODE { self.lig_char(p) }
            else { self.pdf_error(b"font expansion", b"invalid node type") };
        let f = self.font(r);
        let ef = self.get_ef_code(f, self.character(r));
        if ef == 0 { return; }
        let k = if (self.pdf_font_stretch[f] != NULL_FONT && ex_ratio > 0) || (self.pdf_font_shrink[f] != NULL_FONT && ex_ratio < 0) {
            self.pack_subst_expanded(f, ex_ratio * ef)
        } else { f };
        if k != f {
            self.set_font(r, k);
            if !self.is_char_node(p) {
                r = self.lig_ptr(p);
                while r != NULL { self.set_font(r, k); r = self.link(r); }
            }
        }
    }

    #[inline(always)]
    fn pack_subst_slot(f: i32, x: i32) -> (i32, u64) {
        let key = ((x as u32 as u64) << 32) | ((f as u64) << 16);
        let slot = ((((x as u32) ^ ((f as u32) << 20)).wrapping_mul(0x9E3779B1)) >> (32 - SUBST_MEMO_SIZE.trailing_zeros())) as i32;
        (slot, key)
    }

    pub(crate) fn pack_subst_known(&self, f: i32, c: i32, ex_ratio: i32) -> Option<i32> {
        let ef = self.pdf_font_ef_base[f];
        let ef = if ef == 0 { 1000 } else { self.pdf_mem[ef + c] };
        if ef == 0 || (if ex_ratio > 0 { self.pdf_font_stretch[f] } else { self.pdf_font_shrink[f] }) == NULL_FONT {
            return Some(f);
        }
        let (slot, key) = Tex::pack_subst_slot(f, ex_ratio * ef);
        let w = self.v_pack.subst_memo[slot];
        if w & !0xffff == key { Some((w & 0xffff) as i32) } else { None }
    }

    #[inline]
    fn pack_subst_expanded(&mut self, f: i32, x: i32) -> i32 {
        let (slot, key) = Tex::pack_subst_slot(f, x);
        let w = self.v_pack.subst_memo[slot];
        if w & !0xffff == key { return (w & 0xffff) as i32; }
        let limit = if x > 0 { self.pdf_font_expand_ratio[self.pdf_font_stretch[f]] }
            else { -self.pdf_font_expand_ratio[self.pdf_font_shrink[f]] };
        let e = self.ext_xn_over_d(x, limit, 1000000);
        let k = self.expand_font(f, e);
        if k != NULL_FONT && abs(x) <= 1000000 && abs(limit) <= 1000 { self.v_pack.subst_memo[slot] = key | k as u64; }
        k
    }

    pub(crate) fn pack_forget_subst_memo(&mut self) {
        self.v_pack.subst_memo.0.fill(0);
        self.v_pack.char_ex_epoch += 1;
    }

    /// §823
    pub fn char_pw(&mut self, mut p: i32, side: i32) -> i32 {
        if side == LEFT_SIDE { self.last_leftmost_char = NULL; } else { self.last_rightmost_char = NULL; }
        if p == NULL { return 0; }
        if !self.is_char_node(p) {
            if self.ty(p) == LIGATURE_NODE { p = self.lig_char(p); } else { return 0; }
        }
        let f = self.font(p);
        let c = if side == LEFT_SIDE { self.last_leftmost_char = p; self.get_lp_code(f, self.character(p)) }
            else { self.last_rightmost_char = p; self.get_rp_code(f, self.character(p)) };
        if c == 0 { 0 } else { self.round_xn_over_d(self.quad(f), c, 1000) }
    }

    /// §823
    pub fn new_margin_kern(&mut self, w: i32, p: i32, side: i32) -> i32 {
        let k = self.get_node(MARGIN_KERN_NODE_SIZE);
        self.set_ty(k, MARGIN_KERN_NODE);
        self.set_subtype(k, side);
        self.set_width(k, w);
        if p == NULL { self.pdf_error(b"margin kerning", b"invalid pointer to marginal char node"); }
        let c = self.fast_get_avail();
        self.set_margin_char(k, c);
        self.set_character(c, self.character(p));
        self.set_font(c, self.font(p));
        k
    }

    #[inline(always)]
    pub fn store32(&mut self, x: i64) -> i32 {
        let w = x as i32;
        if w as i64 != x { self.v_pack.word_wrapped = true; }
        w
    }

    #[inline(always)]
    pub fn add32(&mut self, a: i32, b: i32) -> i32 {
        let (w, past) = a.overflowing_add(b);
        if past { self.v_pack.word_wrapped = true; }
        w
    }

    #[inline(always)]
    pub fn sub32(&mut self, a: i32, b: i32) -> i32 {
        let (w, past) = a.overflowing_sub(b);
        if past { self.v_pack.word_wrapped = true; }
        w
    }

    #[inline(always)]
    pub fn held(&self, x: i64) -> i64 {
        if self.v_pack.word_wrapped { x as i32 as i64 } else { x }
    }

    #[inline]
    fn glue_left_unset(&mut self, r: i32) {
        self.set_glue_order(r, NORMAL);
        self.set_glue_sign(r, NORMAL);
        self.set_glue_set(r, 0.0);
    }

    #[inline]
    pub fn hpack(&mut self, p: i32, w: i32, m: i32) -> i32 {
        self.hpack_wide(p, w as i64, m)
    }

    /// §823 `hpack` with 64-bit target width.
    pub fn hpack_wide(&mut self, mut p: i32, mut w: i64, m: i32) -> i32 {
        let (mut font_stretch, mut font_shrink) = (0i64, 0i64);
        self.last_badness = 0;
        let mut r = self.get_node_leaf(BOX_NODE_SIZE);
        self.set_ty(r, HLIST_NODE);
        self.set_subtype(r, MIN_QUARTERWORD);
        self.set_shift_amount(r, 0);
        let mut q = r + LIST_OFFSET;
        self.set_link(q, p);
        if m == CAL_EXPAND_RATIO { self.prev_char_p = NULL; self.font_expand_ratio = 0; }
        let (mut h, mut d, mut x) = (0, 0, 0i64);
        self.total_stretch.0 = [0; 4];
        self.total_shrink.0 = [0; 4];
        if self.TeXXeT_en() { self.put_LR(BEFORE); }
        let (mut last_f, mut cb, mut wb, mut hb, mut db) = (-1, 0, 0, 0, 0);
        'outer: while p != NULL {
            'reswitch: loop {
                if m < CAL_EXPAND_RATIO {
                    if p >= MEM_SPLIT {
                        let mem = &self.mem;
                        let font_info = &self.font_info;
                        let mut node = mem[p];
                        loop {
                            let f = node.b0();
                            if f != last_f {
                                last_f = f;
                                cb = self.char_base[f]; wb = self.width_base[f];
                                hb = self.height_base[f]; db = self.depth_base[f];
                            }
                            let (fcb, fwb, fhb, fdb) = (cb, wb, hb, db);
                            loop {
                                let ci = font_info[fcb + node.b1()];
                                let hd = ci.q1();
                                x += font_info[fwb + ci.q0()].sc() as i64;
                                let s = font_info[fhb + (hd >> 4)].sc();
                                if s > h { h = s; }
                                let s = font_info[fdb + (hd & 15)].sc();
                                if s > d { d = s; }
                                p = node.rh();
                                if p < MEM_SPLIT { break; }
                                node = mem[p];
                                if node.b0() != f { break; }
                            }
                            if p < MEM_SPLIT { break; }
                        }
                        if p == NULL { break 'outer; }
                    }
                } else if p >= MEM_SPLIT {
                    let mut last_p = p;
                    if m == CAL_EXPAND_RATIO {
                        while p >= MEM_SPLIT {
                            last_p = p;
                            let node = self.mem[p];
                            let (f, c) = (node.b0(), node.b1());
                            if f != last_f {
                                last_f = f;
                                cb = self.char_base[f]; wb = self.width_base[f];
                                hb = self.height_base[f]; db = self.depth_base[f];
                            }
                            let (st, sh) = self.pack_char_expansion(f, c);
                            font_stretch += st as i64; font_shrink += sh as i64;
                            let ci = self.font_info[cb + c];
                            let hd = ci.q1();
                            x += self.font_info[wb + ci.q0()].sc() as i64;
                            let s = self.font_info[hb + (hd >> 4)].sc(); if s > h { h = s; }
                            let s = self.font_info[db + (hd & 15)].sc(); if s > d { d = s; }
                            p = node.rh();
                        }
                    } else if m == SUBST_EX_FONT {
                        let ex_ratio = self.font_expand_ratio;
                        while p >= MEM_SPLIT {
                            last_p = p;
                            self.do_subst_font(p, ex_ratio);
                            let node = self.mem[p];
                            let f = node.b0();
                            if f != last_f {
                                last_f = f;
                                cb = self.char_base[f]; wb = self.width_base[f];
                                hb = self.height_base[f]; db = self.depth_base[f];
                            }
                            let ci = self.font_info[cb + node.b1()];
                            let hd = ci.q1();
                            x += self.font_info[wb + ci.q0()].sc() as i64;
                            let s = self.font_info[hb + (hd >> 4)].sc(); if s > h { h = s; }
                            let s = self.font_info[db + (hd & 15)].sc(); if s > d { d = s; }
                            p = node.rh();
                        }
                    } else {
                        let (mem, font_info) = (&self.mem, &self.font_info);
                        while p >= MEM_SPLIT {
                            last_p = p;
                            let node = mem[p];
                            let f = node.b0();
                            if f != last_f {
                                last_f = f;
                                cb = self.char_base[f]; wb = self.width_base[f];
                                hb = self.height_base[f]; db = self.depth_base[f];
                            }
                            let ci = font_info[cb + node.b1()];
                            let hd = ci.q1();
                            x += font_info[wb + ci.q0()].sc() as i64;
                            let s = font_info[hb + (hd >> 4)].sc(); if s > h { h = s; }
                            let s = font_info[db + (hd & 15)].sc(); if s > d { d = s; }
                            p = node.rh();
                        }
                    }
                    self.prev_char_p = last_p;
                    if p == NULL { break 'outer; }
                }
                if p != NULL {
                    match self.ty(p) {
                        HLIST_NODE | VLIST_NODE | RULE_NODE | UNSET_NODE => {
                            x += self.width(p) as i64;
                            let s = if self.ty(p) >= RULE_NODE { 0 } else { self.shift_amount(p) };
                            let v = self.sub32(self.height(p), s); if v > h { h = v; }
                            let v = self.add32(self.depth(p), s); if v > d { d = v; }
                        }
                        INS_NODE | MARK_NODE | ADJUST_NODE => {
                            if self.adjust_tail != NULL || self.pre_adjust_tail != NULL {
                                while self.link(q) != p { q = self.link(q); }
                                if self.ty(p) == ADJUST_NODE {
                                    if self.adjust_pre(p) != 0 {
                                        if self.pre_adjust_tail == NULL { self.confusion(b"pre vadjust"); }
                                        self.set_link(self.pre_adjust_tail, self.adjust_ptr(p));
                                        while self.link(self.pre_adjust_tail) != NULL { self.pre_adjust_tail = self.link(self.pre_adjust_tail); }
                                    } else {
                                        if self.adjust_tail == NULL { self.confusion(b"pre vadjust"); }
                                        self.set_link(self.adjust_tail, self.adjust_ptr(p));
                                        while self.link(self.adjust_tail) != NULL { self.adjust_tail = self.link(self.adjust_tail); }
                                    }
                                    p = self.link(p);
                                    self.free_node(self.link(q), SMALL_NODE_SIZE);
                                } else {
                                    self.set_link(self.adjust_tail, p);
                                    self.adjust_tail = p;
                                    p = self.link(p);
                                }
                                self.set_link(q, p);
                                p = q;
                            }
                        }
                        WHATSIT_NODE => {
                            if self.subtype(p) == PDF_REFXFORM_NODE || self.subtype(p) == PDF_REFXIMAGE_NODE {
                                x += self.pdf_width(p) as i64;
                                if self.pdf_height(p) > h { h = self.pdf_height(p); }
                                if self.pdf_depth(p) > d { d = self.pdf_depth(p); }
                            }
                        }
                        GLUE_NODE => {
                            let g = self.glue_ptr(p);
                            x += self.width(g) as i64;
                            let o = self.stretch_order(g);
                            self.total_stretch[o] += self.stretch(g) as i64;
                            let o = self.shrink_order(g);
                            self.total_shrink[o] += self.shrink(g) as i64;
                            if self.subtype(p) >= A_LEADERS {
                                let g = self.leader_ptr(p);
                                if self.height(g) > h { h = self.height(g); }
                                if self.depth(g) > d { d = self.depth(g); }
                            }
                        }
                        MARGIN_KERN_NODE => {
                            if m == CAL_EXPAND_RATIO {
                                let c = self.margin_char(p);
                                let f = self.font(c);
                                self.do_subst_font(c, 1000);
                                if f != self.font(c) { font_stretch = font_stretch - self.width(p) as i64 - self.char_pw(c, self.subtype(p)) as i64; }
                                self.set_font(c, f);
                                self.do_subst_font(c, -1000);
                                if f != self.font(c) { font_shrink = font_shrink - self.width(p) as i64 - self.char_pw(c, self.subtype(p)) as i64; }
                                self.set_font(c, f);
                            } else if m == SUBST_EX_FONT {
                                let c = self.margin_char(p);
                                self.do_subst_font(c, self.font_expand_ratio);
                                let pw = self.char_pw(c, self.subtype(p));
                                self.set_width(p, -pw);
                            }
                            x += self.width(p) as i64;
                        }
                        KERN_NODE => {
                            if self.subtype(p) == NORMAL {
                                if m == CAL_EXPAND_RATIO {
                                    let (st, sh) = self.pack_kern_expansion(p);
                                    font_stretch += st as i64; font_shrink += sh as i64;
                                } else if m == SUBST_EX_FONT {
                                    let k = if self.font_expand_ratio > 0 { self.kern_stretch(p) }
                                        else if self.font_expand_ratio < 0 { self.kern_shrink(p) }
                                        else { self.pdfassert(false); 0 };
                                    if k != 0 {
                                        let (pc, nx) = (self.prev_char_p, self.link(p));
                                        let target = if self.is_char_node(nx) { Some(nx) }
                                            else if self.ty(nx) == LIGATURE_NODE { Some(self.lig_char(nx)) }
                                            else { None };
                                        if let Some(rc) = target {
                                            let v = self.get_kern(self.font(pc), self.character(pc), self.character(rc));
                                            self.set_width(p, v);
                                        }
                                    }
                                }
                            }
                            x += self.width(p) as i64;
                        }
                        MATH_NODE => {
                            x += self.width(p) as i64;
                            if self.TeXXeT_en() {
                                if self.end_LR(p) {
                                    if self.info(self.LR_ptr) == self.end_LR_type(p) { self.pop_LR(); }
                                    else { self.LR_problems += 1; self.set_ty(p, KERN_NODE); self.set_subtype(p, EXPLICIT); }
                                } else {
                                    self.push_LR(p);
                                }
                            }
                        }
                        LIGATURE_NODE => {
                            if m == SUBST_EX_FONT { self.do_subst_font(p, self.font_expand_ratio); }
                            self.mem[LIG_TRICK] = self.mem[self.lig_char(p)];
                            self.set_link(LIG_TRICK, self.link(p));
                            p = LIG_TRICK;
                            continue 'reswitch;
                        }
                        DISC_NODE => if m == SUBST_EX_FONT { self.do_subst_font(p, self.font_expand_ratio); },
                        _ => {}
                    }
                    p = self.link(p);
                }
                break;
            }
        }
        if self.adjust_tail != NULL { self.set_link(self.adjust_tail, NULL); }
        if self.pre_adjust_tail != NULL { self.set_link(self.pre_adjust_tail, NULL); }
        self.set_height(r, h);
        self.set_depth(r, d);
        let mut common_ending = 'determine: {
            if m == ADDITIONAL { w += x; }
            let v = self.store32(w);
            self.set_width(r, v);
            x = self.held(w - x);
            if self.v_pack.word_wrapped { self.pack_hold_totals(); }
            if x == 0 {
                self.glue_left_unset(r);
                break 'determine false;
            } else if x > 0 {
                let o = pack_glue_order(&self.total_stretch);
                if m == CAL_EXPAND_RATIO && o == NORMAL && font_stretch > 0 {
                    self.font_expand_ratio = self.divide_scaled(wrap32(x), wrap32(font_stretch), 3);
                    self.glue_left_unset(r);
                    break 'determine false;
                }
                self.set_glue_order(r, o);
                self.set_glue_sign(r, STRETCHING);
                if self.total_stretch[o] != 0 {
                    self.set_glue_set(r, x as f64 / self.total_stretch[o] as f64);
                } else {
                    self.set_glue_sign(r, NORMAL); self.set_glue_set(r, 0.0);
                }
                if o == NORMAL && self.list_ptr(r) != NULL {
                    self.last_badness = pack_badness(x, self.total_stretch[NORMAL]);
                    if self.last_badness > self.hbadness() {
                        self.print_ln();
                        self.print_nl_s(if self.last_badness > 100 { b"Underfull" } else { b"Loose" });
                        self.print_s(b" \\hbox (badness ");
                        self.print_int(self.last_badness);
                        break 'determine true;
                    }
                }
                break 'determine false;
            } else {
                let o = pack_glue_order(&self.total_shrink);
                if m == CAL_EXPAND_RATIO && o == NORMAL && font_shrink > 0 {
                    self.font_expand_ratio = self.divide_scaled(wrap32(x), wrap32(font_shrink), 3);
                    self.glue_left_unset(r);
                    break 'determine false;
                }
                self.set_glue_order(r, o);
                self.set_glue_sign(r, SHRINKING);
                if self.total_shrink[o] != 0 {
                    self.set_glue_set(r, self.held(-x) as f64 / self.total_shrink[o] as f64);
                } else {
                    self.set_glue_sign(r, NORMAL); self.set_glue_set(r, 0.0);
                }
                if self.total_shrink[o] < self.held(-x) && o == NORMAL && self.list_ptr(r) != NULL {
                    self.last_badness = 1000000;
                    self.set_glue_set(r, 1.0);
                    let over = self.held(-x - self.total_shrink[NORMAL]);
                    if over > self.hfuzz() as i64 || self.hbadness() < 100 {
                        if self.overfull_rule() > 0 && over > self.hfuzz() as i64 {
                            while self.link(q) != NULL { q = self.link(q); }
                            let nr = self.new_rule();
                            self.set_link(q, nr);
                            self.set_width(nr, self.overfull_rule());
                        }
                        self.print_ln();
                        self.print_nl_s(b"Overfull \\hbox (");
                        self.print_scaled(over);
                        self.print_s(b"pt too wide");
                        break 'determine true;
                    }
                } else if o == NORMAL && self.list_ptr(r) != NULL {
                    self.last_badness = pack_badness(self.held(-x), self.total_shrink[NORMAL]);
                    if self.last_badness > self.hbadness() {
                        self.print_ln();
                        self.print_nl_s(b"Tight \\hbox (badness ");
                        self.print_int(self.last_badness);
                        break 'determine true;
                    }
                }
                break 'determine false;
            }
        };
        loop {
            if common_ending {
                if self.output_active {
                    self.print_s(b") has occurred while \\output is active");
                } else {
                    if self.pack_begin_line != 0 {
                        self.print_s(if self.pack_begin_line > 0 { b") in paragraph at lines " } else { b") in alignment at lines " });
                        self.print_int(abs(self.pack_begin_line));
                        self.print_s(b"--");
                    } else {
                        self.print_s(b") detected at line ");
                    }
                    self.print_int(self.line);
                }
                self.print_ln();
                self.font_in_short_display = NULL_FONT;
                self.short_display(self.list_ptr(r));
                self.print_ln();
                self.begin_diagnostic();
                self.show_box(r);
                self.end_diagnostic(true);
            }
            if self.TeXXeT_en() {
                if self.info(self.LR_ptr) != BEFORE {
                    while self.link(q) != NULL { q = self.link(q); }
                    loop {
                        self.temp_ptr = q;
                        q = self.new_math(0, self.info(self.LR_ptr));
                        self.set_link(self.temp_ptr, q);
                        self.LR_problems += 10000;
                        self.pop_LR();
                        if self.info(self.LR_ptr) == BEFORE { break; }
                    }
                }
                if self.LR_problems > 0 {
                    self.print_ln();
                    self.print_nl_s(b"\\endL or \\endR problem (");
                    self.print_int(self.LR_problems / 10000);
                    self.print_s(b" missing, ");
                    self.print_int(self.LR_problems % 10000);
                    self.print_s(b" extra");
                    self.LR_problems = 0;
                    common_ending = true;
                    continue;
                }
                self.pop_LR();
                if self.LR_ptr != NULL { self.confusion(b"LR1"); }
            }
            break;
        }
        if m == CAL_EXPAND_RATIO && self.font_expand_ratio != 0 {
            self.font_expand_ratio = self.fix_int(self.font_expand_ratio, -1000, 1000);
            q = self.list_ptr(r);
            self.free_node(r, BOX_NODE_SIZE);
            r = self.hpack_wide(q, w, SUBST_EX_FONT);
        }
        r
    }

    #[inline]
    pub fn vpackage(&mut self, p: i32, h: i32, m: i32, l: i32) -> i32 {
        self.vpackage_wide(p, h as i64, m, l)
    }

    /// §844 `vpackage` with 64-bit target height.
    pub fn vpackage_wide(&mut self, mut p: i32, mut h: i64, m: i32, l: i32) -> i32 {
        let l = l as i64;
        self.last_badness = 0;
        let r = self.get_node_leaf(BOX_NODE_SIZE);
        self.set_ty(r, VLIST_NODE);
        self.set_subtype(r, MIN_QUARTERWORD);
        self.set_shift_amount(r, 0);
        self.set_list_ptr(r, p);
        let (mut w, mut d, mut x) = (0, 0i64, 0i64);
        self.total_stretch.0 = [0; 4];
        self.total_shrink.0 = [0; 4];
        while p != NULL {
            if self.is_char_node(p) {
                self.confusion(b"vpack");
            } else {
                let w0 = self.mem[p];
                let (t, next) = (w0.b0(), w0.rh());
                match t {
                    HLIST_NODE | VLIST_NODE | RULE_NODE | UNSET_NODE => {
                        x = x + d + self.height(p) as i64;
                        d = self.depth(p) as i64;
                        let s = if t >= RULE_NODE { 0 } else { self.shift_amount(p) };
                        let v = self.add32(self.width(p), s);
                        if v > w { w = v; }
                    }
                    WHATSIT_NODE => {
                        let sub = w0.b1();
                        if sub == PDF_REFXFORM_NODE || sub == PDF_REFXIMAGE_NODE {
                            x = x + d + self.pdf_height(p) as i64;
                            d = self.pdf_depth(p) as i64;
                            let pw = self.pdf_width(p);
                            if pw > w { w = pw; }
                        }
                    }
                    GLUE_NODE => {
                        x += d; d = 0;
                        let w1 = self.mem[p + 1];
                        let g = w1.lh();
                        let gw0 = self.mem[g];
                        x += self.width(g) as i64;
                        self.total_stretch[gw0.b0()] += self.stretch(g) as i64;
                        self.total_shrink[gw0.b1()] += self.shrink(g) as i64;
                        if w0.b1() >= A_LEADERS {
                            let lw = self.width(w1.rh());
                            if lw > w { w = lw; }
                        }
                    }
                    KERN_NODE => { x = x + d + self.width(p) as i64; d = 0; }
                    _ => {}
                }
                p = next;
            }
        }
        self.set_width(r, w);
        if d > l { x = x + d - l; d = l; }
        let v = self.store32(d);
        self.set_depth(r, v);
        let common_ending = 'determine: {
            if m == ADDITIONAL { h += x; }
            let v = self.store32(h);
            self.set_height(r, v);
            x = self.held(h - x);
            if self.v_pack.word_wrapped { self.pack_hold_totals(); }
            if x == 0 {
                self.glue_left_unset(r);
                break 'determine false;
            } else if x > 0 {
                let o = pack_glue_order(&self.total_stretch);
                self.set_glue_order(r, o);
                self.set_glue_sign(r, STRETCHING);
                if self.total_stretch[o] != 0 {
                    self.set_glue_set(r, x as f64 / self.total_stretch[o] as f64);
                } else {
                    self.set_glue_sign(r, NORMAL); self.set_glue_set(r, 0.0);
                }
                if o == NORMAL && self.list_ptr(r) != NULL {
                    self.last_badness = pack_badness(x, self.total_stretch[NORMAL]);
                    if self.last_badness > self.vbadness() {
                        self.print_ln();
                        self.print_nl_s(if self.last_badness > 100 { b"Underfull" } else { b"Loose" });
                        self.print_s(b" \\vbox (badness ");
                        self.print_int(self.last_badness);
                        break 'determine true;
                    }
                }
                break 'determine false;
            } else {
                let o = pack_glue_order(&self.total_shrink);
                self.set_glue_order(r, o);
                self.set_glue_sign(r, SHRINKING);
                if self.total_shrink[o] != 0 {
                    self.set_glue_set(r, self.held(-x) as f64 / self.total_shrink[o] as f64);
                } else {
                    self.set_glue_sign(r, NORMAL); self.set_glue_set(r, 0.0);
                }
                if self.total_shrink[o] < self.held(-x) && o == NORMAL && self.list_ptr(r) != NULL {
                    self.last_badness = 1000000;
                    self.set_glue_set(r, 1.0);
                    let over = self.held(-x - self.total_shrink[NORMAL]);
                    if over > self.vfuzz() as i64 || self.vbadness() < 100 {
                        self.print_ln();
                        self.print_nl_s(b"Overfull \\vbox (");
                        self.print_scaled(over);
                        self.print_s(b"pt too high");
                        break 'determine true;
                    }
                } else if o == NORMAL && self.list_ptr(r) != NULL {
                    self.last_badness = pack_badness(self.held(-x), self.total_shrink[NORMAL]);
                    if self.last_badness > self.vbadness() {
                        self.print_ln();
                        self.print_nl_s(b"Tight \\vbox (badness ");
                        self.print_int(self.last_badness);
                        break 'determine true;
                    }
                }
                break 'determine false;
            }
        };
        if common_ending {
            if self.output_active {
                self.print_s(b") has occurred while \\output is active");
            } else {
                if self.pack_begin_line != 0 {
                    self.print_s(b") in alignment at lines ");
                    self.print_int(abs(self.pack_begin_line));
                    self.print_s(b"--");
                } else {
                    self.print_s(b") detected at line ");
                }
                self.print_int(self.line);
                self.print_ln();
            }
            self.begin_diagnostic();
            self.show_box(r);
            self.end_diagnostic(true);
        }
        r
    }

    /// §855
    pub fn append_to_vlist(&mut self, b: i32) {
        if self.prev_depth() > self.pdf_ignored_dimen() {
            let d = self.held(self.width(self.baseline_skip()) as i64 - self.prev_depth() as i64 - self.height(b) as i64);
            let p = if d < self.line_skip_limit() as i64 {
                self.new_param_glue(LINE_SKIP_CODE)
            } else {
                let p = self.new_skip_param(BASELINE_SKIP_CODE);
                let v = self.store32(d);
                self.set_width(self.temp_ptr, v);
                p
            };
            self.set_link(self.tail(), p);
            self.set_tail(p);
        }
        self.set_link(self.tail(), b);
        self.set_tail(b);
        self.set_prev_depth(self.depth(b));
    }

    /// External: utils.c `extxnoverd`
    pub fn ext_xn_over_d(&mut self, x: i32, n: i32, d: i32) -> i32 {
        let mut r = x as f64 * n as f64 / d as f64;
        if r > f64::EPSILON { r += 0.5; } else { r -= 0.5; }
        if r >= 2147483647.0 || r <= -2147483647.0 {
            self.print_ln(); self.print_ln();
            self.print_s(b"pdfTeX warning: ");
            let name = rstex_kpse::invocation_name();
            self.print_s(&name);
            self.print_s(b": arithmetic: number too big");
            self.print_ln();
            self.v_pack.word_wrapped = true;
        }
        c_int(r)
    }

    #[cold]
    fn pack_hold_totals(&mut self) {
        for o in NORMAL..=FILLL {
            self.total_stretch[o] = self.held(self.total_stretch[o]);
            self.total_shrink[o] = self.held(self.total_shrink[o]);
        }
    }

    pub fn get_lp_code(&mut self, f: i32, c: i32) -> i32 {
        if self.pdf_font_lp_base[f] == 0 { 0 } else { self.pdf_mem[self.pdf_font_lp_base[f] + c] }
    }

    pub fn get_rp_code(&mut self, f: i32, c: i32) -> i32 {
        if self.pdf_font_rp_base[f] == 0 { 0 } else { self.pdf_mem[self.pdf_font_rp_base[f] + c] }
    }

    pub fn get_ef_code(&mut self, f: i32, c: i32) -> i32 {
        if self.pdf_font_ef_base[f] == 0 { 1000 } else { self.pdf_mem[self.pdf_font_ef_base[f] + c] }
    }
}
