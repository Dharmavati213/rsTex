//! §944-988 Part 37: alignment (templates in `self.toks`, alignment lists in `mem`).
#![forbid(unsafe_code)]
#![deny(unreachable_patterns, unused_variables)]
#![allow(non_snake_case, unused_mut, unused_imports)]

use crate::access::*;
use crate::consts::*;
use crate::host::*;
use crate::raw::*;
use crate::state::*;

impl Tex {
    /// §948
    pub fn push_alignment(&mut self) {
        let p = self.get_node(ALIGN_STACK_NODE_SIZE);
        self.set_link(p, self.align_ptr); self.set_info(p, self.cur_align);
        self.set_llink(p, self.preamble()); self.set_rlink(p, self.cur_span);
        let (v2, v3) = (self.cur_loop, self.align_state);
        self.mem[p + 2].set_int(v2); self.mem[p + 3].set_int(v3);
        self.set_info(p + 4, self.cur_head); self.set_link(p + 4, self.cur_tail);
        self.set_info(p + 5, self.cur_pre_head); self.set_link(p + 5, self.cur_pre_tail);
        self.align_ptr = p;
        self.cur_head = self.get_avail();
        self.cur_pre_head = self.get_avail();
    }

    /// §948
    pub fn pop_alignment(&mut self) {
        self.free_avail(self.cur_head); self.free_avail(self.cur_pre_head);
        let p = self.align_ptr;
        (self.cur_tail, self.cur_head, self.cur_pre_tail, self.cur_pre_head) =
            (self.link(p + 4), self.info(p + 4), self.link(p + 5), self.info(p + 5));
        (self.align_state, self.cur_loop, self.cur_span) = (self.mem[p + 3].int(), self.mem[p + 2].int(), self.rlink(p));
        self.set_preamble(self.llink(p));
        (self.cur_align, self.align_ptr) = (self.info(p), self.link(p));
        self.free_node(p, ALIGN_STACK_NODE_SIZE);
    }

    /// §950
    pub fn init_align(&mut self) {
        let save_cs_ptr = self.cur_cs;
        self.push_alignment();
        self.align_state = -1000000;
        if self.mode() == MMODE && (self.tail() != self.head() || self.incompleat_noad() != NULL) {
            self.print_err_s(b"Improper "); self.print_esc_s(b"halign"); self.print_s(b" inside $$'s");
            self.help(&[
                b"Displays can use special alignments (like \\eqalignno)",
                b"only if nothing but the alignment itself is between $$'s.",
                b"So I've deleted the formulas that preceded this alignment.",
            ]);
            self.error(); self.flush_math();
        }
        self.push_nest();
        if self.mode() == MMODE {
            self.set_mode(-VMODE);
            let v = self.nest[self.nest_ptr - 2].aux_field.sc();
            self.set_prev_depth(v);
        } else if self.mode() > 0 { self.set_mode(-self.mode()); }
        self.scan_spec(ALIGN_GROUP, false);
        self.set_preamble(NULL);
        (self.cur_align, self.cur_loop, self.scanner_status, self.warning_index, self.align_state) =
            (ALIGN_HEAD, NULL, ALIGNING, save_cs_ptr, -1000000);
        loop {
            let g = self.new_param_glue(TAB_SKIP_CODE);
            self.set_link(self.cur_align, g); self.cur_align = g;
            if self.cur_cmd == CAR_RET { break; }
            let m = self.tb_mark();
            self.tb_align_mark = m;
            loop {
                self.get_preamble_token();
                if self.cur_cmd == MAC_PARAM { break; }
                if self.cur_cmd <= CAR_RET && self.cur_cmd >= TAB_MARK && self.align_state == -1000000 {
                    if self.tb_len(m) == 0 && self.cur_loop == NULL && self.cur_cmd == TAB_MARK {
                        self.cur_loop = self.cur_align;
                    } else {
                        self.print_err_s(b"Missing # inserted in alignment preamble");
                        self.help(&[
                            b"There should be exactly one # between &'s, when an",
                            b"\\halign or \\valign is being set up. In this case you had",
                            b"none, so I've put one in; maybe that will work.",
                        ]);
                        self.back_error(); break;
                    }
                } else if self.cur_cmd != SPACER || self.tb_len(m) != 0 { self.tb_push(self.cur_tok); }
            }
            let n = self.new_null_box();
            self.set_link(self.cur_align, n); self.cur_align = n;
            self.set_info(self.cur_align, END_SPAN); self.set_width(self.cur_align, NULL_FLAG);
            let u = self.tb_commit(m); self.set_u_part(self.cur_align, u);
            let m = self.tb_mark();
            self.tb_align_mark = m;
            loop {
                self.get_preamble_token();
                if self.cur_cmd <= CAR_RET && self.cur_cmd >= TAB_MARK && self.align_state == -1000000 { break; }
                if self.cur_cmd == MAC_PARAM {
                    self.print_err_s(b"Only one # is allowed per tab");
                    self.help(&[
                        b"There should be exactly one # between &'s, when an",
                        b"\\halign or \\valign is being set up. In this case you had",
                        b"more than one, so I'm ignoring all but the first.",
                    ]);
                    self.error(); continue;
                }
                self.tb_push(self.cur_tok);
            }
            self.tb_push(END_TEMPLATE_TOKEN);
            let v = self.tb_commit(m); self.set_v_part(self.cur_align, v);
        }
        self.scanner_status = NORMAL;
        self.new_save_level(ALIGN_GROUP);
        if self.every_cr() != NULL { self.begin_token_list(self.every_cr(), EVERY_CR_TEXT); }
        self.align_peek();
    }

    /// §958
    pub fn get_preamble_token(&mut self) {
        loop {
            self.get_token();
            while self.cur_chr == SPAN_CODE && self.cur_cmd == TAB_MARK {
                self.get_token();
                if self.cur_cmd > MAX_COMMAND { self.expand(); self.get_token(); }
            }
            if self.cur_cmd == ENDV { self.fatal_error(b"(interwoven alignment preambles are not allowed)"); }
            if self.cur_cmd == ASSIGN_GLUE && self.cur_chr == GLUE_BASE + TAB_SKIP_CODE {
                self.scan_optional_equals(); self.scan_glue(GLUE_VAL);
                if self.global_defs() > 0 { self.geq_define(GLUE_BASE + TAB_SKIP_CODE, GLUE_REF, self.cur_val); }
                else { self.eq_define(GLUE_BASE + TAB_SKIP_CODE, GLUE_REF, self.cur_val); }
                continue;
            }
            break;
        }
    }

    /// §961
    pub fn align_peek(&mut self) {
        loop {
            self.align_state = 1000000;
            loop { self.get_x_or_protected(); if self.cur_cmd != SPACER { break; } }
            if self.cur_cmd == NO_ALIGN {
                self.scan_left_brace(); self.new_save_level(NO_ALIGN_GROUP);
                if self.mode() == -VMODE { self.normal_paragraph(); }
            } else if self.cur_cmd == RIGHT_BRACE {
                self.fin_align();
            } else if self.cur_cmd == CAR_RET && self.cur_chr == CR_CR_CODE {
                continue;
            } else { self.init_row(); self.init_col(); }
            break;
        }
    }

    /// §962
    pub fn init_row(&mut self) {
        self.push_nest();
        self.set_mode((-HMODE - VMODE) - self.mode());
        if self.mode() == -HMODE { self.set_space_factor(0); } else { self.set_prev_depth(0); }
        let g = self.new_glue(self.glue_ptr(self.preamble()));
        self.tail_append(g); self.set_subtype(self.tail(), TAB_SKIP_CODE + 1);
        (self.cur_align, self.cur_tail, self.cur_pre_tail) = (self.link(self.preamble()), self.cur_head, self.cur_pre_head);
        self.init_span(self.cur_align);
    }

    /// §963
    pub fn init_span(&mut self, p: i32) {
        self.push_nest();
        if self.mode() == -HMODE { self.set_space_factor(1000); }
        else { self.set_prev_depth(self.pdf_ignored_dimen()); self.normal_paragraph(); }
        self.cur_span = p;
    }

    /// §964
    pub fn init_col(&mut self) {
        self.set_extra_info(self.cur_align, self.cur_cmd);
        if self.cur_cmd == OMIT { self.align_state = 0; }
        else { self.back_input(); self.begin_token_list(self.u_part(self.cur_align), U_TEMPLATE); }
    }

    /// §967
    pub fn fin_col(&mut self) -> bool {
        if self.cur_align == NULL { self.confusion(b"endv"); }
        let mut q = self.link(self.cur_align);
        if q == NULL { self.confusion(b"endv"); }
        if self.align_state < 500000 { self.fatal_error(b"(interwoven alignment preambles are not allowed)"); }
        let mut p = self.link(q);
        if p == NULL && self.extra_info(self.cur_align) < CR_CODE {
            if self.cur_loop != NULL {
                p = self.new_null_box();
                self.set_link(q, p); self.set_info(p, END_SPAN); self.set_width(p, NULL_FLAG);
                self.cur_loop = self.link(self.cur_loop);
                let l = self.tok_copy(self.u_part(self.cur_loop)); self.set_u_part(p, l);
                let l = self.tok_copy(self.v_part(self.cur_loop)); self.set_v_part(p, l);
                self.cur_loop = self.link(self.cur_loop);
                let g = self.new_glue(self.glue_ptr(self.cur_loop));
                self.set_link(p, g); self.set_subtype(self.link(p), TAB_SKIP_CODE + 1);
            } else {
                self.print_err_s(b"Extra alignment tab has been changed to "); self.print_esc_s(b"cr");
                self.help(&[
                    b"You have given more \\span or & marks than there were",
                    b"in the preamble to the \\halign or \\valign now in progress.",
                    b"So I'll assume that you meant to type \\cr instead.",
                ]);
                self.set_extra_info(self.cur_align, CR_CODE); self.error();
            }
        }
        if self.extra_info(self.cur_align) != SPAN_CODE {
            self.unsave(); self.new_save_level(ALIGN_GROUP);
            let (u, w) = if self.mode() == -HMODE {
                (self.adjust_tail, self.pre_adjust_tail) = (self.cur_tail, self.cur_pre_tail);
                let u = self.hpack_natural(self.link(self.head()));
                let w = self.width(u);
                (self.cur_tail, self.adjust_tail, self.cur_pre_tail, self.pre_adjust_tail) = (self.adjust_tail, NULL, self.pre_adjust_tail, NULL);
                (u, w)
            } else {
                let u = self.vpackage(self.link(self.head()), 0, ADDITIONAL, 0);
                (u, self.height(u))
            };
            let mut n = 0;
            if self.cur_span != self.cur_align {
                q = self.cur_span;
                loop { n += 1; q = self.link(self.link(q)); if q == self.cur_align { break; } }
                if n > WEB_MAX_QUARTERWORD { self.confusion(b"256 spans"); }
                q = self.cur_span;
                while self.link(self.info(q)) < n { q = self.info(q); }
                if self.link(self.info(q)) > n {
                    let s = self.get_node(SPAN_NODE_SIZE);
                    self.set_info(s, self.info(q)); self.set_link(s, n);
                    self.set_info(q, s); self.set_width(s, w);
                } else if self.width(self.info(q)) < w { self.set_width(self.info(q), w); }
            } else if w > self.width(self.cur_align) { self.set_width(self.cur_align, w); }
            self.set_ty(u, UNSET_NODE); self.set_span_count(u, n);
            let o = [FILLL, FILL, FIL].into_iter().find(|&o| self.total_stretch[o] != 0).unwrap_or(NORMAL);
            self.set_glue_order(u, o);
            let v = self.store32(self.total_stretch[o]); self.set_glue_stretch(u, v);
            let o = [FILLL, FILL, FIL].into_iter().find(|&o| self.total_shrink[o] != 0).unwrap_or(NORMAL);
            self.set_glue_sign(u, o);
            let v = self.store32(self.total_shrink[o]); self.set_glue_shrink(u, v);
            self.pop_nest();
            self.set_link(self.tail(), u); self.set_tail(u);
            let g = self.new_glue(self.glue_ptr(self.link(self.cur_align)));
            self.tail_append(g); self.set_subtype(self.tail(), TAB_SKIP_CODE + 1);
            if self.extra_info(self.cur_align) >= CR_CODE { return true; }
            self.init_span(p);
        }
        self.align_state = 1000000;
        loop { self.get_x_or_protected(); if self.cur_cmd != SPACER { break; } }
        self.cur_align = p; self.init_col();
        false
    }

    /// §975
    pub fn fin_row(&mut self) {
        let p;
        if self.mode() == -HMODE {
            p = self.hpack_natural(self.link(self.head()));
            self.pop_nest();
            if self.cur_pre_head != self.cur_pre_tail { self.append_list(self.cur_pre_head, self.cur_pre_tail); }
            self.append_to_vlist(p);
            if self.cur_head != self.cur_tail { self.append_list(self.cur_head, self.cur_tail); }
        } else {
            p = self.vpack_natural(self.link(self.head()));
            self.pop_nest();
            self.set_link(self.tail(), p); self.set_tail(p); self.set_space_factor(1000);
        }
        self.set_ty(p, UNSET_NODE); self.set_glue_stretch(p, 0);
        if self.every_cr() != NULL { self.begin_token_list(self.every_cr(), EVERY_CR_TEXT); }
        self.align_peek();
    }

    /// §976
    pub fn fin_align(&mut self) {
        if self.cur_group != ALIGN_GROUP { self.confusion(b"align1"); }
        self.unsave();
        if self.cur_group != ALIGN_GROUP { self.confusion(b"align0"); }
        self.unsave();
        let o = if self.nest[self.nest_ptr - 1].mode_field == MMODE { self.display_indent() } else { 0 };
        let (mut q, mut p) = (self.link(self.preamble()), 0);
        let _ = p;
        loop {
            self.flush_list(self.u_part(q)); self.flush_list(self.v_part(q));
            p = self.link(self.link(q));
            if self.width(q) == NULL_FLAG {
                self.set_width(q, 0);
                let r = self.link(q); let s = self.glue_ptr(r);
                if s != ZERO_GLUE { self.add_glue_ref(ZERO_GLUE); self.delete_glue_ref(s); self.set_glue_ptr(r, ZERO_GLUE); }
            }
            if self.info(q) != END_SPAN {
                let t = self.width(q) as i64 + self.width(self.glue_ptr(self.link(q))) as i64;
                let (mut r, mut s, mut n) = (self.info(q), END_SPAN, 1);
                self.set_info(s, p);
                loop {
                    let v = self.store32(self.width(r) as i64 - t); self.set_width(r, v);
                    let u = self.info(r);
                    while self.link(r) > n { s = self.info(s); n = self.link(self.info(s)) + 1; }
                    if self.link(r) < n {
                        self.set_info(r, self.info(s)); self.set_info(s, r);
                        self.set_link(r, self.link(r) - 1); s = r;
                    } else {
                        if self.width(r) > self.width(self.info(s)) { self.set_width(self.info(s), self.width(r)); }
                        self.free_node(r, SPAN_NODE_SIZE);
                    }
                    r = u;
                    if r == END_SPAN { break; }
                }
            }
            self.set_ty(q, UNSET_NODE); self.set_span_count(q, 0); self.set_height(q, 0); self.set_depth(q, 0);
            self.set_glue_order(q, NORMAL); self.set_glue_sign(q, NORMAL); self.set_glue_stretch(q, 0); self.set_glue_shrink(q, 0);
            q = p;
            if q == NULL { break; }
        }
        self.save_ptr -= 2;
        self.pack_begin_line = -self.mode_line();
        if self.mode() == -VMODE {
            let rule_save = self.overfull_rule(); self.set_overfull_rule(0);
            p = self.hpack(self.preamble(), self.saved(1), self.saved(0));
            self.set_overfull_rule(rule_save);
        } else {
            q = self.link(self.preamble());
            while q != NULL { self.set_height(q, self.width(q)); self.set_width(q, 0); q = self.link(self.link(q)); }
            p = self.vpack(self.preamble(), self.saved(1), self.saved(0));
            q = self.link(self.preamble());
            while q != NULL { self.set_width(q, self.height(q)); self.set_height(q, 0); q = self.link(self.link(q)); }
        }
        self.pack_begin_line = 0;
        let (mut q, mut s) = (self.link(self.head()), self.head());
        while q != NULL {
            if !self.is_char_node(q) {
                if self.ty(q) == UNSET_NODE {
                    if self.mode() == -VMODE {
                        self.set_ty(q, HLIST_NODE); self.set_width(q, self.width(p));
                        if self.nest[self.nest_ptr - 1].mode_field == MMODE { self.set_box_lr(q, DLIST); }
                    } else { self.set_ty(q, VLIST_NODE); self.set_height(q, self.height(p)); }
                    self.set_glue_order(q, self.glue_order(p)); self.set_glue_sign(q, self.glue_sign(p));
                    self.set_glue_set(q, self.glue_set(p)); self.set_shift_amount(q, o);
                    let mut r = self.link(self.list_ptr(q));
                    s = self.link(self.list_ptr(p));
                    loop {
                        let (mut n, mut t, w, mut u) = (self.span_count(r), self.width(s) as i64, self.width(s), HOLD_HEAD);
                        self.set_box_lr(r, 0);
                        while n > 0 {
                            n -= 1; s = self.link(s);
                            let v = self.glue_ptr(s); let g = self.new_glue(v);
                            self.set_link(u, g); u = g; self.set_subtype(u, TAB_SKIP_CODE + 1);
                            t += self.width(v) as i64;
                            if self.glue_sign(p) == STRETCHING && self.stretch_order(v) == self.glue_order(p) {
                                t += round(self.glue_set(p) * self.stretch(v) as f64) as i64;
                            } else if self.glue_sign(p) == SHRINKING && self.shrink_order(v) == self.glue_order(p) {
                                t -= round(self.glue_set(p) * self.shrink(v) as f64) as i64;
                            }
                            s = self.link(s);
                            let b = self.new_null_box(); self.set_link(u, b); u = b;
                            t += self.width(s) as i64;
                            if self.mode() == -VMODE { self.set_width(u, self.width(s)); }
                            else { self.set_ty(u, VLIST_NODE); self.set_height(u, self.width(s)); }
                        }
                        if self.mode() == -VMODE {
                            self.set_height(r, self.height(q)); self.set_depth(r, self.depth(q));
                            let x = self.width(r) as i64;
                            self.align_set_unset_glue(r, t, x);
                            self.set_width(r, w); self.set_ty(r, HLIST_NODE);
                        } else {
                            self.set_width(r, self.width(q));
                            let x = self.height(r) as i64;
                            self.align_set_unset_glue(r, t, x);
                            self.set_height(r, w); self.set_ty(r, VLIST_NODE);
                        }
                        self.set_shift_amount(r, 0);
                        if u != HOLD_HEAD { self.set_link(u, self.link(r)); self.set_link(r, self.link(HOLD_HEAD)); r = u; }
                        r = self.link(self.link(r)); s = self.link(self.link(s));
                        if r == NULL { break; }
                    }
                } else if self.ty(q) == RULE_NODE {
                    if self.is_running(self.width(q)) { self.set_width(q, self.width(p)); }
                    if self.is_running(self.height(q)) { self.set_height(q, self.height(p)); }
                    if self.is_running(self.depth(q)) { self.set_depth(q, self.depth(p)); }
                    if o != 0 {
                        let r = self.link(q); self.set_link(q, NULL);
                        q = self.hpack_natural(q); self.set_shift_amount(q, o);
                        self.set_link(q, r); self.set_link(s, q);
                    }
                }
            }
            s = q; q = self.link(q);
        }
        self.flush_node_list(p); self.pop_alignment();
        let (aux_save, p, q) = (self.aux(), self.link(self.head()), self.tail());
        self.pop_nest();
        if self.mode() == MMODE {
            self.do_assignments();
            if self.cur_cmd != MATH_SHIFT {
                self.print_err_s(b"Missing $$ inserted");
                self.help(&[
                    b"Displays can use special alignments (like \\eqalignno)",
                    b"only if nothing but the alignment itself is between $$'s.",
                ]);
                self.back_error();
            } else {
                self.get_x_token();
                if self.cur_cmd != MATH_SHIFT {
                    self.print_err_s(b"Display math should end with $$");
                    self.help(&[
                        b"The `$' that I just saw supposedly matches a previous `$$'.",
                        b"So I shall assume that you typed `$$' both times.",
                    ]);
                    self.back_error();
                }
            }
            self.flush_node_list(self.LR_box()); self.pop_nest();
            let n = self.new_penalty(self.pre_display_penalty()); self.tail_append(n);
            let n = self.new_param_glue(ABOVE_DISPLAY_SKIP_CODE); self.tail_append(n);
            self.set_link(self.tail(), p);
            if p != NULL { self.set_tail(q); }
            let n = self.new_penalty(self.post_display_penalty()); self.tail_append(n);
            let n = self.new_param_glue(BELOW_DISPLAY_SKIP_CODE); self.tail_append(n);
            self.set_prev_depth(aux_save.sc());
            self.resume_after_display();
        } else {
            self.set_aux(aux_save);
            self.set_link(self.tail(), p);
            if p != NULL { self.set_tail(q); }
            if self.mode() == VMODE { self.build_page(); }
        }
    }

    fn align_set_unset_glue(&mut self, r: i32, t: i64, x: i64) {
        let t = self.held(t);
        if t == x {
            self.set_glue_sign(r, NORMAL); self.set_glue_order(r, NORMAL); self.set_glue_set(r, 0.0);
        } else if t > x {
            self.set_glue_sign(r, STRETCHING);
            self.set_glue_set(r, if self.glue_stretch(r) == 0 { 0.0 } else { self.held(t - x) as f64 / self.glue_stretch(r) as f64 });
        } else {
            self.set_glue_order(r, self.glue_sign(r)); self.set_glue_sign(r, SHRINKING);
            self.set_glue_set(r, if self.glue_shrink(r) == 0 { 0.0 }
                else if self.glue_order(r) == NORMAL && self.held(x - t) > self.glue_shrink(r) as i64 { 1.0 }
                else { self.held(x - t) as f64 / self.glue_shrink(r) as f64 });
        }
    }
}
