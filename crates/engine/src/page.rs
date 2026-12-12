//! §1144-1205 Parts 44-45: breaking vertical lists into pages, the page builder (`i64` totals matching 64-bit pdfTeX).
#![forbid(unsafe_code)]
#![deny(unreachable_patterns, unused_variables)]
#![allow(non_snake_case, unused_mut, unused_imports)]

use crate::access::*;
use crate::consts::*;
use crate::host::*;
use crate::raw::*;
use crate::state::*;

impl Tex {
    /// §1145
    pub fn prune_page_top(&mut self, mut p: i32, s: bool) -> i32 {
        let (mut prev_p, mut r) = (TEMP_HEAD, 0);
        self.set_link(TEMP_HEAD, p);
        while p != NULL {
            let discard = match self.ty(p) {
                HLIST_NODE | VLIST_NODE | RULE_NODE => {
                    let q = self.new_skip_param(SPLIT_TOP_SKIP_CODE);
                    self.set_link(prev_p, q); self.set_link(q, p);
                    let w = if self.width(self.temp_ptr) > self.height(p) { self.sub32(self.width(self.temp_ptr), self.height(p)) } else { 0 };
                    self.set_width(self.temp_ptr, w);
                    p = NULL; false
                }
                WHATSIT_NODE | MARK_NODE | INS_NODE => {
                    if self.ty(p) == WHATSIT_NODE && matches!(self.subtype(p), PDF_SNAPY_NODE | PDF_SNAPY_COMP_NODE) {
                        self.print_s(b"snap node being discarded"); true
                    } else { prev_p = p; p = self.link(prev_p); false }
                }
                GLUE_NODE | KERN_NODE | PENALTY_NODE => true,
                _ => self.confusion(b"pruning"),
            };
            if discard {
                let q = p; p = self.link(q);
                self.set_link(q, NULL); self.set_link(prev_p, p);
                if s {
                    if self.split_disc() == NULL { self.set_split_disc(q); } else { self.set_link(r, q); }
                    r = q;
                } else { self.flush_node_list(q); }
            }
        }
        self.link(TEMP_HEAD)
    }

    /// §1147
    pub fn vert_break(&mut self, mut p: i32, h: i64, d: i32) -> i32 {
        let (mut prev_p, mut least_cost, mut best_place, mut prev_dp) = (p, AWFUL_BAD, NULL, 0);
        for k in 1..=6 { self.active_width[k] = 0; }
        loop {
            'not_found: {
                'update_heights: {
                    let pi = if p == NULL { EJECT_PENALTY } else {
                        match self.ty(p) {
                            HLIST_NODE | VLIST_NODE | RULE_NODE => {
                                self.active_width[1] += prev_dp as i64 + self.height(p) as i64;
                                prev_dp = self.depth(p); break 'not_found;
                            }
                            WHATSIT_NODE => {
                                if matches!(self.subtype(p), PDF_REFXFORM_NODE | PDF_REFXIMAGE_NODE) {
                                    self.active_width[1] += prev_dp as i64 + self.pdf_height(p) as i64;
                                    prev_dp = self.pdf_depth(p);
                                }
                                break 'not_found;
                            }
                            GLUE_NODE => if self.precedes_break(prev_p) { 0 } else { break 'update_heights; }
                            KERN_NODE => {
                                let t = if self.link(p) == NULL { PENALTY_NODE } else { self.ty(self.link(p)) };
                                if t == GLUE_NODE { 0 } else { break 'update_heights; }
                            }
                            PENALTY_NODE => self.penalty(p),
                            MARK_NODE | INS_NODE => break 'not_found,
                            _ => self.confusion(b"vertbreak"),
                        }
                    };
                    if pi < INF_PENALTY {
                        if self.v_pack.word_wrapped { for k in 1..=6 { self.active_width[k] = self.held(self.active_width[k]); } }
                        let h = self.held(h);
                        let mut b = if self.active_width[1] < h {
                            if self.active_width[3] != 0 || self.active_width[4] != 0 || self.active_width[5] != 0 { 0 }
                            else { crate::pack::pack_badness(self.held(h - self.active_width[1]), self.active_width[2]) }
                        } else if self.held(self.active_width[1] - h) > self.active_width[6] { AWFUL_BAD }
                        else { crate::pack::pack_badness(self.held(self.active_width[1] - h), self.active_width[6]) };
                        if b < AWFUL_BAD {
                            b = if pi <= EJECT_PENALTY { pi } else if b < INF_BAD { b + pi } else { DEPLORABLE };
                        }
                        if b <= least_cost {
                            best_place = p; least_cost = b;
                            self.best_height_plus_depth = self.held(self.active_width[1] + prev_dp as i64);
                        }
                        if b == AWFUL_BAD || pi <= EJECT_PENALTY { return best_place; }
                    }
                    if self.ty(p) < GLUE_NODE || self.ty(p) > KERN_NODE { break 'not_found; }
                }
                let q = if self.ty(p) == KERN_NODE { p } else {
                    let mut q = self.glue_ptr(p);
                    let o = 2 + self.stretch_order(q); self.active_width[o] += self.stretch(q) as i64;
                    self.active_width[6] += self.shrink(q) as i64;
                    if self.shrink_order(q) != NORMAL && self.shrink(q) != 0 {
                        let e = self.ignore_primitive_error();
                        if self.is_bit_set(e, 1) {
                            self.print_ignored_err_s(b"Infinite glue shrinkage found in box being split");
                        } else {
                            self.print_err_s(b"Infinite glue shrinkage found in box being split");
                            self.help(&[
                                b"The box you are \\vsplitting contains some infinitely",
                                b"shrinkable glue, e.g., `\\vss' or `\\vskip 0pt minus 1fil'.",
                                b"Such glue doesn't belong there; but you can safely proceed,",
                                b"since the offensive shrinkability has been made finite.",
                            ]);
                            self.error();
                        }
                        let r = self.new_spec(q); self.set_shrink_order(r, NORMAL);
                        self.delete_glue_ref(q); self.set_glue_ptr(p, r); q = r;
                    }
                    q
                };
                self.active_width[1] += prev_dp as i64 + self.width(q) as i64;
                prev_dp = 0;
            }
            if prev_dp > d { self.active_width[1] += prev_dp as i64 - d as i64; prev_dp = d; }
            prev_p = p; p = self.link(prev_p);
        }
    }

    /// §1154
    pub fn vsplit(&mut self, n: i32, h: i32) -> i32 {
        self.cur_val = n;
        let v = self.fetch_box();
        self.flush_node_list(self.split_disc()); self.set_split_disc(NULL);
        if self.sa_mark() != NULL && self.do_marks(VSPLIT_INIT, 0, self.sa_mark()) { self.set_sa_mark(NULL); }
        if self.split_first_mark() != NULL {
            self.delete_token_ref(self.split_first_mark()); self.set_split_first_mark(NULL);
            self.delete_token_ref(self.split_bot_mark()); self.set_split_bot_mark(NULL);
        }
        if v == NULL { return NULL; }
        if self.ty(v) != VLIST_NODE {
            self.print_err_s(b""); self.print_esc_s(b"vsplit"); self.print_s(b" needs a "); self.print_esc_s(b"vbox");
            self.help(&[b"The box you are trying to split is an \\hbox.", b"I can't split such a box, so I'll leave it alone."]);
            self.error(); return NULL;
        }
        let mut q = self.vert_break(self.list_ptr(v), h as i64, self.split_max_depth());
        let mut p = self.list_ptr(v);
        if p == q {
            self.set_list_ptr(v, NULL);
        } else {
            loop {
                if self.ty(p) == MARK_NODE {
                    if self.mark_class(p) != 0 {
                        self.find_sa_element(MARK_VAL, self.mark_class(p), true);
                        if self.sa_split_first_mark(self.cur_ptr) == NULL {
                            self.set_sa_split_first_mark(self.cur_ptr, self.mark_ptr(p)); self.add_token_ref(self.mark_ptr(p));
                        } else { self.delete_token_ref(self.sa_split_bot_mark(self.cur_ptr)); }
                        self.set_sa_split_bot_mark(self.cur_ptr, self.mark_ptr(p)); self.add_token_ref(self.mark_ptr(p));
                    } else if self.split_first_mark() == NULL {
                        let m = self.mark_ptr(p);
                        self.set_split_first_mark(m); self.set_split_bot_mark(m);
                        self.set_token_ref_count(m, self.token_ref_count(m) + 2);
                    } else {
                        self.delete_token_ref(self.split_bot_mark());
                        self.set_split_bot_mark(self.mark_ptr(p)); self.add_token_ref(self.split_bot_mark());
                    }
                }
                if self.link(p) == q { self.set_link(p, NULL); break; }
                p = self.link(p);
            }
        }
        q = self.prune_page_top(q, self.saving_vdiscards() > 0);
        p = self.list_ptr(v); self.free_node(v, BOX_NODE_SIZE);
        if q != NULL { q = self.vpack_natural(q); }
        self.change_box(q);
        self.vpackage(p, h, EXACTLY, self.split_max_depth())
    }

    fn print_plus(&mut self, i: i32, s: &[u8]) {
        if self.page_so_far[i] != 0 { self.print_s(b" plus "); self.print_scaled(self.page_so_far[i]); self.print_s(s); }
    }

    /// §1162
    pub fn print_totals(&mut self) {
        self.print_scaled(self.page_total());
        for (i, s) in [(2, &b""[..]), (3, b"fil"), (4, b"fill"), (5, b"filll")] { self.print_plus(i, s); }
        if self.page_shrink() != 0 { self.print_s(b" minus "); self.print_scaled(self.page_shrink()); }
    }

    /// §1164
    pub fn freeze_page_specs(&mut self, s: i32) {
        self.page_contents = s; self.set_page_goal(self.vsize() as i64);
        self.page_max_depth = self.max_depth(); self.set_page_depth(0);
        for k in 1..=6 { self.page_so_far[k] = 0; }
        self.least_page_cost = AWFUL_BAD as i64;
        if self.tracing_pages() > 0 {
            self.begin_diagnostic(); self.print_nl_s(b"%% goal height="); self.print_scaled(self.page_goal());
            self.print_s(b", max depth="); self.print_scaled(self.page_max_depth); self.end_diagnostic(false);
        }
    }

    /// §1169
    #[cold]
    pub fn box_error(&mut self, n: i32) {
        self.error(); self.begin_diagnostic();
        self.print_nl_s(b"The following box has been deleted:"); self.show_box(self.box_reg(n));
        self.end_diagnostic(true); self.flush_node_list(self.box_reg(n)); self.set_box_reg(n, NULL);
    }

    /// §1170
    pub fn ensure_vbox(&mut self, n: i32) {
        let p = self.box_reg(n);
        if p != NULL && self.ty(p) == HLIST_NODE {
            self.print_err_s(b"Insertions can only be added to a vbox");
            self.help(&[
                b"Tut tut: You're trying to \\insert into a",
                b"\\box register that now contains an \\hbox.",
                b"Proceed, and I'll discard its present contents.",
            ]);
            self.box_error(n);
        }
    }

    /// §1171
    pub fn build_page(&mut self) {
        if self.link(CONTRIB_HEAD) == NULL || self.output_active { return; }
        'repeat: loop {
            let p = self.link(CONTRIB_HEAD);
            if self.last_glue != MAX_HALFWORD { self.delete_glue_ref(self.last_glue); }
            (self.last_penalty, self.last_kern, self.last_node_type) = (0, 0, self.ty(p) + 1);
            if self.ty(p) == GLUE_NODE {
                self.last_glue = self.glue_ptr(p); self.add_glue_ref(self.last_glue);
            } else {
                self.last_glue = MAX_HALFWORD;
                if self.ty(p) == PENALTY_NODE { self.last_penalty = self.penalty(p); }
                else if self.ty(p) == KERN_NODE { self.last_kern = self.width(p); }
            }
            'done: {
                'done1: {
                    'contribute: {
                        'update_heights: {
                            let pi = match self.ty(p) {
                                HLIST_NODE | VLIST_NODE | RULE_NODE => {
                                    if self.page_contents < BOX_THERE {
                                        if self.page_contents == EMPTY { self.freeze_page_specs(BOX_THERE); } else { self.page_contents = BOX_THERE; }
                                        let q = self.new_skip_param(TOP_SKIP_CODE);
                                        let w = if self.width(self.temp_ptr) > self.height(p) { self.sub32(self.width(self.temp_ptr), self.height(p)) } else { 0 };
                                        self.set_width(self.temp_ptr, w);
                                        self.set_link(q, p); self.set_link(CONTRIB_HEAD, q);
                                        continue 'repeat;
                                    }
                                    self.set_page_total(self.page_total() + self.page_depth() + self.height(p) as i64);
                                    self.set_page_depth(self.depth(p) as i64);
                                    break 'contribute;
                                }
                                WHATSIT_NODE => {
                                    if self.page_contents < BOX_THERE && matches!(self.subtype(p), PDF_SNAPY_NODE | PDF_SNAPY_COMP_NODE) {
                                        self.print_s(b"snap node being discarded"); break 'done1;
                                    }
                                    if matches!(self.subtype(p), PDF_REFXFORM_NODE | PDF_REFXIMAGE_NODE) {
                                        self.set_page_total(self.page_total() + self.page_depth() + self.pdf_height(p) as i64);
                                        self.set_page_depth(self.pdf_depth(p) as i64);
                                    }
                                    break 'contribute;
                                }
                                GLUE_NODE => if self.page_contents < BOX_THERE { break 'done1; } else if self.precedes_break(self.page_tail) { 0 } else { break 'update_heights; }
                                KERN_NODE => if self.page_contents < BOX_THERE { break 'done1; } else if self.link(p) == NULL { return; }
                                    else if self.ty(self.link(p)) == GLUE_NODE { 0 } else { break 'update_heights; }
                                PENALTY_NODE => if self.page_contents < BOX_THERE { break 'done1; } else { self.penalty(p) }
                                MARK_NODE => break 'contribute,
                                INS_NODE => { self.page_append_insertion(p); break 'contribute; }
                                _ => self.confusion(b"page"),
                            };
                            if pi < INF_PENALTY {
                                if self.v_pack.word_wrapped { for k in 0..=7 { self.page_so_far[k] = self.held(self.page_so_far[k]); } }
                                let b = if self.page_total() < self.page_goal() {
                                    if self.page_so_far[3] != 0 || self.page_so_far[4] != 0 || self.page_so_far[5] != 0 { 0 }
                                    else { crate::pack::pack_badness(self.held(self.page_goal() - self.page_total()), self.page_so_far[2]) }
                                } else if self.held(self.page_total() - self.page_goal()) > self.page_shrink() { AWFUL_BAD }
                                else { crate::pack::pack_badness(self.held(self.page_total() - self.page_goal()), self.page_shrink()) };
                                let mut c: i64 = if b < AWFUL_BAD {
                                    if pi <= EJECT_PENALTY { pi as i64 } else if b < INF_BAD { b as i64 + pi as i64 + self.insert_penalties } else { DEPLORABLE as i64 }
                                } else { b as i64 };
                                if self.insert_penalties >= 10000 { c = AWFUL_BAD as i64; }
                                if self.tracing_pages() > 0 {
                                    self.begin_diagnostic(); self.print_nl(b'%' as i32); self.print_s(b" t="); self.print_totals();
                                    self.print_s(b" g="); self.print_scaled(self.page_goal()); self.print_s(b" b=");
                                    if b == AWFUL_BAD { self.print_char(b'*' as i32); } else { self.print_int(b); }
                                    self.print_s(b" p="); self.print_int(pi); self.print_s(b" c=");
                                    if c == AWFUL_BAD as i64 { self.print_char(b'*' as i32); } else { self.print_int(c); }
                                    if c <= self.least_page_cost { self.print_char(b'#' as i32); }
                                    self.end_diagnostic(false);
                                }
                                if c <= self.least_page_cost {
                                    (self.best_page_break, self.best_size, self.least_page_cost) = (p, self.page_goal(), c);
                                    let mut r = self.link(PAGE_INS_HEAD);
                                    while r != PAGE_INS_HEAD { self.set_best_ins_ptr(r, self.last_ins_ptr(r)); r = self.link(r); }
                                }
                                if c == AWFUL_BAD as i64 || pi <= EJECT_PENALTY {
                                    self.fire_up(p);
                                    if self.output_active { return; }
                                    break 'done;
                                }
                            }
                            if self.ty(p) < GLUE_NODE || self.ty(p) > KERN_NODE { break 'contribute; }
                        }
                        let q = if self.ty(p) == KERN_NODE { p } else {
                            let mut q = self.glue_ptr(p);
                            let o = 2 + self.stretch_order(q); self.page_so_far[o] += self.stretch(q) as i64;
                            self.set_page_shrink(self.page_shrink() + self.shrink(q) as i64);
                            if self.shrink_order(q) != NORMAL && self.shrink(q) != 0 {
                                self.print_err_s(b"Infinite glue shrinkage found on current page");
                                self.help(&[
                                    b"The page about to be output contains some infinitely",
                                    b"shrinkable glue, e.g., `\\vss' or `\\vskip 0pt minus 1fil'.",
                                    b"Such glue doesn't belong there; but you can safely proceed,",
                                    b"since the offensive shrinkability has been made finite.",
                                ]);
                                self.error();
                                let r = self.new_spec(q); self.set_shrink_order(r, NORMAL);
                                self.delete_glue_ref(q); self.set_glue_ptr(p, r); q = r;
                            }
                            q
                        };
                        self.set_page_total(self.page_total() + self.page_depth() + self.width(q) as i64);
                        self.set_page_depth(0);
                    }
                    if self.page_depth() > self.page_max_depth as i64 {
                        self.set_page_total(self.page_total() + self.page_depth() - self.page_max_depth as i64);
                        self.set_page_depth(self.page_max_depth as i64);
                    }
                    self.set_link(self.page_tail, p); self.page_tail = p;
                    self.set_link(CONTRIB_HEAD, self.link(p)); self.set_link(p, NULL);
                    break 'done;
                }
                self.set_link(CONTRIB_HEAD, self.link(p)); self.set_link(p, NULL);
                if self.saving_vdiscards() > 0 {
                    if self.page_disc() == NULL { self.set_page_disc(p); } else { self.set_link(self.tail_page_disc(), p); }
                    self.set_tail_page_disc(p);
                } else { self.flush_node_list(p); }
            }
            if self.link(CONTRIB_HEAD) == NULL { break; }
        }
        if self.nest_ptr == 0 { self.set_tail(CONTRIB_HEAD); } else { self.set_contrib_tail(CONTRIB_HEAD); }
    }

    /// §1185
    fn page_append_insertion(&mut self, p: i32) {
        if self.page_contents == EMPTY { self.freeze_page_specs(INSERTS_ONLY); }
        let (n, mut r) = (self.subtype(p), PAGE_INS_HEAD);
        while n >= self.subtype(self.link(r)) { r = self.link(r); }
        if self.subtype(r) != n {
            let mut q = self.get_node(PAGE_INS_NODE_SIZE);
            self.set_link(q, self.link(r)); self.set_link(r, q); r = q;
            self.set_subtype(r, n); self.set_ty(r, INSERTING); self.ensure_vbox(n);
            let rh = if self.box_reg(n) == NULL { 0 } else { self.add32(self.height(self.box_reg(n)), self.depth(self.box_reg(n))) };
            self.set_height(r, rh); self.set_best_ins_ptr(r, NULL);
            q = self.skip(n);
            let h = if self.count(n) == 1000 { self.height(r) as i64 } else { self.x_over_n(self.height(r), 1000) as i64 * self.count(n) as i64 };
            self.set_page_goal(self.page_goal() - h - self.width(q) as i64);
            let o = 2 + self.stretch_order(q); self.page_so_far[o] += self.stretch(q) as i64;
            self.set_page_shrink(self.page_shrink() + self.shrink(q) as i64);
            if self.shrink_order(q) != NORMAL && self.shrink(q) != 0 {
                self.print_err_s(b"Infinite glue shrinkage inserted from "); self.print_esc_s(b"skip"); self.print_int(n);
                self.help(&[
                    b"The correction glue for page breaking with insertions",
                    b"must have finite shrinkability. But you may proceed,",
                    b"since the offensive shrinkability has been made finite.",
                ]);
                self.error();
            }
        }
        if self.ty(r) == SPLIT_UP {
            self.insert_penalties += self.float_cost(p) as i64;
        } else {
            self.set_last_ins_ptr(r, p);
            let delta = self.held(self.page_goal() - self.page_total() - self.page_depth() + self.page_shrink());
            let h = if self.count(n) == 1000 { self.height(p) as i64 } else { let x = self.x_over_n(self.height(p), 1000) as i64; self.held(x * self.count(n) as i64) };
            if (h <= 0 || h <= delta) && self.held(self.height(p) as i64 + self.height(r) as i64) <= self.dimen(n) as i64 {
                self.set_page_goal(self.page_goal() - h);
                let v = self.add32(self.height(r), self.height(p)); self.set_height(r, v);
            } else {
                let mut w = if self.count(n) <= 0 { MAX_DIMEN as i64 } else {
                    let w = self.held(self.page_goal() - self.page_total() - self.page_depth());
                    if self.count(n) != 1000 { let x = self.x_over_n_wide(w, self.count(n)) * 1000; self.held(x) } else { w }
                };
                w = w.min(self.held(self.dimen(n) as i64 - self.height(r) as i64));
                let q = self.vert_break(self.ins_ptr(p), w, self.depth(p));
                let v = self.store32(self.height(r) as i64 + self.best_height_plus_depth); self.set_height(r, v);
                if self.tracing_pages() > 0 {
                    self.begin_diagnostic(); self.print_nl_s(b"% split"); self.print_int(n); self.print_s(b" to ");
                    self.print_scaled(w); self.print_char(b',' as i32); self.print_scaled(self.best_height_plus_depth);
                    self.print_s(b" p=");
                    if q == NULL { self.print_int(EJECT_PENALTY); }
                    else if self.ty(q) == PENALTY_NODE { self.print_int(self.penalty(q)); }
                    else { self.print_char(b'0' as i32); }
                    self.end_diagnostic(false);
                }
                if self.count(n) != 1000 {
                    let x = self.x_over_n_wide(self.best_height_plus_depth, 1000) * self.count(n) as i64; self.best_height_plus_depth = self.held(x);
                }
                self.set_page_goal(self.page_goal() - self.best_height_plus_depth);
                self.set_ty(r, SPLIT_UP); self.set_broken_ptr(r, q); self.set_broken_ins(r, p);
                if q == NULL { self.insert_penalties += EJECT_PENALTY as i64; }
                else if self.ty(q) == PENALTY_NODE { self.insert_penalties += self.penalty(q) as i64; }
            }
        }
    }

    /// §1189
    pub fn fire_up(&mut self, c: i32) {
        if self.ty(self.best_page_break) == PENALTY_NODE {
            self.geq_word_define(INT_BASE + OUTPUT_PENALTY_CODE, self.penalty(self.best_page_break));
            self.set_penalty(self.best_page_break, INF_PENALTY);
        } else { self.geq_word_define(INT_BASE + OUTPUT_PENALTY_CODE, INF_PENALTY); }
        if self.sa_mark() != NULL && self.do_marks(FIRE_UP_INIT, 0, self.sa_mark()) { self.set_sa_mark(NULL); }
        if self.bot_mark() != NULL {
            if self.top_mark() != NULL { self.delete_token_ref(self.top_mark()); }
            self.set_top_mark(self.bot_mark()); self.add_token_ref(self.top_mark());
            self.delete_token_ref(self.first_mark()); self.set_first_mark(NULL);
        }
        if c == self.best_page_break { self.best_page_break = NULL; }
        if self.box_reg(255) != NULL {
            self.print_err_s(b""); self.print_esc_s(b"box"); self.print_s(b"255 is not void");
            self.help(&[b"You shouldn't use \\box255 except in \\output routines.", b"Proceed, and I'll discard its present contents."]);
            self.box_error(255);
        }
        self.insert_penalties = 0;
        let save_split_top_skip = self.split_top_skip();
        if self.holding_inserts() <= 0 {
            let mut r = self.link(PAGE_INS_HEAD);
            while r != PAGE_INS_HEAD {
                if self.best_ins_ptr(r) != NULL {
                    let n = self.subtype(r); self.ensure_vbox(n);
                    if self.box_reg(n) == NULL { let b = self.new_null_box(); self.set_box_reg(n, b); }
                    let mut p = self.box_reg(n) + LIST_OFFSET;
                    while self.link(p) != NULL { p = self.link(p); }
                    self.set_last_ins_ptr(r, p);
                }
                r = self.link(r);
            }
        }
        let (mut q, mut prev_p) = (HOLD_HEAD, PAGE_HEAD);
        self.set_link(q, NULL);
        let mut p = self.link(prev_p);
        while p != self.best_page_break {
            if self.ty(p) == INS_NODE {
                if self.holding_inserts() <= 0 {
                    let mut r = self.link(PAGE_INS_HEAD);
                    while self.subtype(r) != self.subtype(p) { r = self.link(r); }
                    let mut wait = self.best_ins_ptr(r) == NULL;
                    if !wait {
                        let mut s = self.last_ins_ptr(r);
                        self.set_link(s, self.ins_ptr(p));
                        if self.best_ins_ptr(r) == p {
                            if self.ty(r) == SPLIT_UP && self.broken_ins(r) == p && self.broken_ptr(r) != NULL {
                                while self.link(s) != self.broken_ptr(r) { s = self.link(s); }
                                self.set_link(s, NULL); self.set_split_top_skip(self.split_top_ptr(p));
                                let t = self.prune_page_top(self.broken_ptr(r), false);
                                self.set_ins_ptr(p, t);
                                if self.ins_ptr(p) != NULL {
                                    self.temp_ptr = self.vpack_natural(self.ins_ptr(p));
                                    let v = self.add32(self.height(self.temp_ptr), self.depth(self.temp_ptr));
                                    self.set_height(p, v); self.free_node(self.temp_ptr, BOX_NODE_SIZE);
                                    wait = true;
                                }
                            }
                            self.set_best_ins_ptr(r, NULL);
                            let n = self.subtype(r);
                            self.temp_ptr = self.list_ptr(self.box_reg(n));
                            self.free_node(self.box_reg(n), BOX_NODE_SIZE);
                            let b = self.vpack_natural(self.temp_ptr); self.set_box_reg(n, b);
                        } else {
                            while self.link(s) != NULL { s = self.link(s); }
                            self.set_last_ins_ptr(r, s);
                        }
                    }
                    self.set_link(prev_p, self.link(p)); self.set_link(p, NULL);
                    if wait { self.set_link(q, p); q = p; self.insert_penalties += 1; }
                    else { self.delete_glue_ref(self.split_top_ptr(p)); self.free_node(p, INS_NODE_SIZE); }
                    p = prev_p;
                }
            } else if self.ty(p) == MARK_NODE {
                if self.mark_class(p) != 0 {
                    self.find_sa_element(MARK_VAL, self.mark_class(p), true);
                    if self.sa_first_mark(self.cur_ptr) == NULL { self.set_sa_first_mark(self.cur_ptr, self.mark_ptr(p)); self.add_token_ref(self.mark_ptr(p)); }
                    if self.sa_bot_mark(self.cur_ptr) != NULL { self.delete_token_ref(self.sa_bot_mark(self.cur_ptr)); }
                    self.set_sa_bot_mark(self.cur_ptr, self.mark_ptr(p)); self.add_token_ref(self.mark_ptr(p));
                } else {
                    if self.first_mark() == NULL { self.set_first_mark(self.mark_ptr(p)); self.add_token_ref(self.first_mark()); }
                    if self.bot_mark() != NULL { self.delete_token_ref(self.bot_mark()); }
                    self.set_bot_mark(self.mark_ptr(p)); self.add_token_ref(self.bot_mark());
                }
            }
            prev_p = p; p = self.link(prev_p);
        }
        self.set_split_top_skip(save_split_top_skip);
        if p != NULL {
            if self.link(CONTRIB_HEAD) == NULL {
                if self.nest_ptr == 0 { self.set_tail(self.page_tail); } else { self.set_contrib_tail(self.page_tail); }
            }
            self.set_link(self.page_tail, self.link(CONTRIB_HEAD)); self.set_link(CONTRIB_HEAD, p); self.set_link(prev_p, NULL);
        }
        let (save_vbadness, save_vfuzz) = (self.vbadness(), self.vfuzz());
        self.set_vbadness(INF_BAD); self.set_vfuzz(MAX_DIMEN);
        let b = self.vpackage_wide(self.link(PAGE_HEAD), self.best_size, EXACTLY, self.page_max_depth);
        self.set_box_reg(255, b); self.set_vbadness(save_vbadness); self.set_vfuzz(save_vfuzz);
        if self.last_glue != MAX_HALFWORD { self.delete_glue_ref(self.last_glue); }
        (self.page_contents, self.page_tail, self.last_glue, self.last_penalty, self.last_kern, self.last_node_type, self.page_max_depth) =
            (EMPTY, PAGE_HEAD, MAX_HALFWORD, 0, 0, -1, 0);
        self.set_link(PAGE_HEAD, NULL); self.set_page_depth(0);
        if q != HOLD_HEAD { self.set_link(PAGE_HEAD, self.link(HOLD_HEAD)); self.page_tail = q; }
        let mut r = self.link(PAGE_INS_HEAD);
        while r != PAGE_INS_HEAD { let next = self.link(r); self.free_node(r, PAGE_INS_NODE_SIZE); r = next; }
        self.set_link(PAGE_INS_HEAD, PAGE_INS_HEAD);
        if self.sa_mark() != NULL && self.do_marks(FIRE_UP_DONE, 0, self.sa_mark()) { self.set_sa_mark(NULL); }
        if self.top_mark() != NULL && self.first_mark() == NULL { self.set_first_mark(self.top_mark()); self.add_token_ref(self.top_mark()); }
        if self.output_routine() != NULL {
            if self.dead_cycles >= self.max_dead_cycles() {
                self.print_err_s(b"Output loop---"); self.print_int(self.dead_cycles); self.print_s(b" consecutive dead cycles");
                self.help(&[
                    b"I've concluded that your \\output is awry; it never does a",
                    b"\\shipout, so I'm shipping \\box255 out myself. Next time",
                    b"increase \\maxdeadcycles if you want me to be more patient!",
                ]);
                self.error();
            } else {
                self.output_active = true; self.dead_cycles += 1;
                self.push_nest(); self.set_mode(-VMODE); self.set_prev_depth(self.pdf_ignored_dimen());
                self.set_mode_line(-self.line); self.begin_token_list(self.output_routine(), OUTPUT_TEXT);
                self.new_save_level(OUTPUT_GROUP); self.normal_paragraph(); self.scan_left_brace();
                return;
            }
        }
        if self.link(PAGE_HEAD) != NULL {
            if self.link(CONTRIB_HEAD) == NULL {
                if self.nest_ptr == 0 { self.set_tail(self.page_tail); } else { self.set_contrib_tail(self.page_tail); }
            } else { self.set_link(self.page_tail, self.link(CONTRIB_HEAD)); }
            self.set_link(CONTRIB_HEAD, self.link(PAGE_HEAD)); self.set_link(PAGE_HEAD, NULL); self.page_tail = PAGE_HEAD;
        }
        self.flush_node_list(self.page_disc()); self.set_page_disc(NULL);
        self.ship_out(self.box_reg(255)); self.set_box_reg(255, NULL);
    }
}
