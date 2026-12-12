//! §290-310 Part 19: saving and restoring equivalents.
#![forbid(unsafe_code)]
#![deny(unreachable_patterns, unused_variables)]
#![allow(non_snake_case, unused_mut, unused_imports)]

use crate::access::*;
use crate::consts::*;
use crate::host::*;
use crate::raw::*;
use crate::state::*;

// §290 declares e-TeX's procedures for tracing and input, which are in etex.rs.
impl Tex {
    /// §296
    pub fn new_save_level(&mut self, c: i32) {
        self.check_full_save_stack();
        let mut sp = self.save_ptr;
        if self.eTeX_ex() {
            self.save_stack[sp].set_int(self.line);
            sp += 1;
        }
        self.save_stack[sp] = Word::hb(self.cur_boundary, LEVEL_BOUNDARY, self.cur_group);
        if self.cur_level == WEB_MAX_QUARTERWORD {
            // quit if |(cur_level+1)| is too big to be stored in |eqtb|
            self.save_ptr = sp;
            self.overflow(b"grouping levels", WEB_MAX_QUARTERWORD);
        }
        self.cur_boundary = sp;
        self.cur_group = c;
        if self.tracing_groups() > 0 {
            self.save_ptr = sp;
            self.group_trace(false);
        }
        self.cur_level += 1;
        self.save_ptr = sp + 1;
    }

    /// §297
    pub fn eq_destroy(&mut self, w: Word) {
        self.eq_destroy_fast(w);
    }

    /// §297 fast path: inlines macro refcount release and common no-op types, outlining rarer ones.
    #[inline(always)]
    fn eq_destroy_fast(&mut self, w: Word) {
        let t = self.eq_type_field(w);
        if ((t - CALL) as u32) <= (LONG_OUTER_CALL - CALL) as u32 {
            self.delete_token_ref(self.equiv_field(w));
        } else if ((t - GLUE_REF) as u32) <= (BOX_REF - GLUE_REF) as u32
            || t == TOKS_REGISTER
            || t == REGISTER
            || t >= crate::checkpoint::CK_ARMED
        {
            self.eq_destroy_slow(w, t);
        }
    }

    /// §297 slow path for glue/shape/box/sa/checkpoint-armed equivalents.
    #[cold]
    #[inline(never)]
    fn eq_destroy_slow(&mut self, w: Word, t: i32) {
        match t {
            GLUE_REF => self.delete_glue_ref(self.equiv_field(w)),
            SHAPE_REF => {
                let q = self.equiv_field(w); // we need to free a \parshape block
                if q != NULL {
                    self.free_node(q, self.info(q) + self.info(q) + 1); // such a block is 2n+1 words long, where n=info(q)
                }
            }
            BOX_REF => self.flush_node_list(self.equiv_field(w)),
            // §1834
            TOKS_REGISTER | REGISTER => {
                let e = self.equiv_field(w);
                if e < MEM_BOT || e > LO_MEM_STAT_MAX {
                    self.delete_sa_ref(e);
                }
            }
            _ => self.checkpoint_eq_destroy(w),
        }
    }

    /// §298
    pub fn eq_save(&mut self, p: i32, l: i32) {
        self.check_full_save_stack();
        let mut sp = self.save_ptr;
        let ty = if l == LEVEL_ZERO {
            RESTORE_ZERO
        } else {
            self.save_stack[sp] = self.eqtb[p];
            sp += 1;
            RESTORE_OLD_VALUE
        };
        self.save_stack[sp] = Word::hb(p, ty, l);
        self.save_ptr = sp + 1;
    }

    /// §299.  Without tracing, the new value goes in first and `eq_destroy` is the last thing done, which
    /// frees what it had not been reading, so that this keeps nothing across a call.
    pub fn eq_define(&mut self, p: i32, t: i32, e: i32) {
        self.note_outer_meaning(t);
        if self.tracing_assigns() > 0 {
            self.save_eq_define_tracing(p, t, e);
            return;
        }
        let w = self.eqtb[p];
        // A self-assignment leaves an armed control sequence as it is: crate::checkpoint, crate::native.
        if self.equiv_field(w) == e && self.eTeX_ex() && self.eq_type_field(w) & !crate::native::ARMED_BITS == t {
            self.eq_destroy_fast(w);
            return;
        }
        let l = self.eq_level_field(w);
        self.eqtb[p] = Word::hb(e, t, self.cur_level);
        self.eq_flags_update(p, t);
        if l == self.cur_level {
            self.eq_destroy_fast(w);
        } else if self.cur_level > LEVEL_ONE {
            // eq_save, with the old value
            self.check_full_save_stack();
            let mut sp = self.save_ptr;
            let ty = if l == LEVEL_ZERO {
                RESTORE_ZERO
            } else {
                self.save_stack[sp] = w;
                sp += 1;
                RESTORE_OLD_VALUE
            };
            self.save_stack[sp] = Word::hb(p, ty, l);
            self.save_ptr = sp + 1;
        }
    }

    /// §299 as WEB has it.
    #[cold]
    #[inline(never)]
    fn save_eq_define_tracing(&mut self, p: i32, t: i32, e: i32) {
        if self.eTeX_ex() && self.eq_type(p) & !crate::native::ARMED_BITS == t && self.equiv(p) == e {
            self.assign_trace(p, b"reassigning");
            self.eq_destroy(self.eqtb[p]);
            return;
        }
        self.assign_trace(p, b"changing");
        if self.eq_level(p) == self.cur_level {
            self.eq_destroy(self.eqtb[p]);
        } else if self.cur_level > LEVEL_ONE {
            self.eq_save(p, self.eq_level(p));
        }
        self.eqtb[p] = Word::hb(e, t, self.cur_level);
        self.eq_flags_update(p, t);
        self.assign_trace(p, b"into");
    }

    /// §300
    pub fn eq_word_define(&mut self, p: i32, w: i32) {
        if self.tracing_assigns() > 0 {
            self.save_eq_word_define_tracing(p, w);
            return;
        }
        if self.eTeX_ex() && self.eqtb[p].int() == w {
            return;
        }
        let l = self.xeq_level[p];
        if l != self.cur_level {
            self.eq_save(p, l);
            self.xeq_level[p] = self.cur_level;
        }
        self.eqtb[p].set_int(w);
        if p == INT_BASE + TRACING_ASSIGNS_CODE && w > 0 {
            self.restore_trace(p, b"into");
        }
    }

    /// §300 when `\tracingassigns > 0`.
    #[cold]
    #[inline(never)]
    fn save_eq_word_define_tracing(&mut self, p: i32, w: i32) {
        if self.eTeX_ex() && self.eqtb[p].int() == w {
            self.restore_trace(p, b"reassigning");
            return;
        }
        self.restore_trace(p, b"changing");
        if self.xeq_level[p] != self.cur_level {
            self.eq_save(p, self.xeq_level[p]);
            self.xeq_level[p] = self.cur_level;
        }
        self.eqtb[p].set_int(w);
        self.assign_trace(p, b"into");
    }

    /// §301
    pub fn geq_define(&mut self, p: i32, t: i32, e: i32) {
        self.note_outer_meaning(t);
        if self.tracing_assigns() > 0 {
            self.save_geq_define_tracing(p, t, e);
            return;
        }
        let w = self.eqtb[p];
        self.eqtb[p] = Word::hb(e, t, LEVEL_ONE);
        self.eq_flags_update(p, t);
        self.eq_destroy_fast(w);
    }

    /// §301 when `\tracingassigns > 0`.
    #[cold]
    #[inline(never)]
    fn save_geq_define_tracing(&mut self, p: i32, t: i32, e: i32) {
        self.restore_trace(p, b"globally changing");
        self.eq_destroy(self.eqtb[p]);
        self.eqtb[p] = Word::hb(e, t, LEVEL_ONE);
        self.eq_flags_update(p, t);
        self.restore_trace(p, b"into");
    }

    /// §301
    pub fn geq_word_define(&mut self, p: i32, w: i32) {
        if self.tracing_assigns() > 0 {
            self.save_geq_word_define_tracing(p, w);
            return;
        }
        self.eqtb[p].set_int(w);
        self.xeq_level[p] = LEVEL_ONE;
        if p == INT_BASE + TRACING_ASSIGNS_CODE && w > 0 {
            self.restore_trace(p, b"into");
        }
    }

    /// §301 when `\tracingassigns > 0`.
    #[cold]
    #[inline(never)]
    fn save_geq_word_define_tracing(&mut self, p: i32, w: i32) {
        self.restore_trace(p, b"globally changing");
        self.eqtb[p].set_int(w);
        self.xeq_level[p] = LEVEL_ONE;
        self.assign_trace(p, b"into");
    }

    /// §302
    pub fn save_for_after(&mut self, t: i32) {
        if self.cur_level > LEVEL_ONE {
            self.check_full_save_stack();
            let sp = self.save_ptr;
            self.save_stack[sp] = Word::hb(t, INSERT_TOKEN, LEVEL_ZERO);
            self.save_ptr = sp + 1;
        }
    }

    /// §303
    pub fn unsave(&mut self) {
        let mut a = false; // have we already processed an \aftergroup?
        let mut l = 0; // saved level, if in fullword regions of eqtb
        if self.cur_level > LEVEL_ONE {
            self.cur_level -= 1;
            let mut sp = self.save_ptr;
            let mut tracing = self.tracing_restores() > 0;
            let etex = self.eTeX_ex();
            let undef = self.eqtb[UNDEFINED_CONTROL_SEQUENCE];
            let boundary_word;
            // §304 Clear off top level from |save_stack|
            loop {
                sp -= 1;
                let sw = self.save_stack[sp];
                let ty = sw.b0();
                if ty == LEVEL_BOUNDARY {
                    boundary_word = sw;
                    break; // done:
                }
                let p = sw.rh();
                if ty == INSERT_TOKEN {
                    // §348 Insert token(s) into TeX's input
                    if etex && self.v_webmem.fine == 0 && sp > 0 && self.save_stack[sp - 1].b0() == INSERT_TOKEN {
                        // Batch consecutive \aftergroup INSERT_TOKENs into a single tok_alloc block.
                        let hi = sp;
                        let mut lo = sp - 1;
                        while lo > 0 && self.save_stack[lo - 1].b0() == INSERT_TOKEN {
                            lo -= 1;
                        }
                        sp = lo;
                        self.save_ptr = sp;
                        let k = hi - lo + 1;
                        if a {
                            let old = self.cur_input.start_field;
                            let loc = self.cur_input.loc_field;
                            let mut e = loc;
                            while self.toks[e] != 0 {
                                e += 1;
                            }
                            let n = e - loc;
                            let q = self.tok_alloc(k + n);
                            for j in 0..k {
                                let tok = self.save_stack[lo + j].rh();
                                self.toks[q + 1 + j] = tok;
                                if tok < RIGHT_BRACE_LIMIT {
                                    if tok < LEFT_BRACE_LIMIT {
                                        self.align_state -= 1;
                                    } else {
                                        self.align_state += 1;
                                    }
                                }
                            }
                            self.toks.copy_cells_within(loc, q + 1 + k, n + 1);
                            self.flush_list(old);
                            self.cur_input.start_field = q;
                            self.cur_input.loc_field = q + 1;
                        } else {
                            while self.at_list_end()
                                && self.token_type() != V_TEMPLATE
                                && self.token_type() != OUTPUT_TEXT
                            {
                                self.end_token_list();
                            }
                            let q = self.tok_alloc(k);
                            for j in 0..k {
                                let tok = self.save_stack[lo + j].rh();
                                self.toks[q + 1 + j] = tok;
                                if tok < RIGHT_BRACE_LIMIT {
                                    if tok < LEFT_BRACE_LIMIT {
                                        self.align_state -= 1;
                                    } else {
                                        self.align_state += 1;
                                    }
                                }
                            }
                            self.toks[q + 1 + k] = 0;
                            self.push_input();
                            self.set_state(TOKEN_LIST);
                            self.set_start(q);
                            self.set_token_type(BACKED_UP);
                            self.set_loc(q + 1);
                            a = true;
                        }
                    } else {
                        self.save_ptr = sp;
                        let t = self.cur_tok;
                        self.cur_tok = p;
                        if a {
                            self.back_prepend(self.cur_tok);
                            if self.cur_tok < RIGHT_BRACE_LIMIT {
                                if self.cur_tok < LEFT_BRACE_LIMIT {
                                    self.align_state -= 1;
                                } else {
                                    self.align_state += 1;
                                }
                            }
                        } else {
                            self.back_input();
                            a = etex;
                        }
                        self.cur_tok = t;
                    }
                } else if ty == RESTORE_SA {
                    self.save_ptr = sp;
                    self.sa_restore();
                    self.sa_chain = p;
                    self.sa_level = sw.b1();
                } else {
                    let saved = if ty == RESTORE_OLD_VALUE {
                        l = sw.b1();
                        sp -= 1;
                        self.save_stack[sp]
                    } else {
                        undef
                    };
                    // §305 Store |saved| in |eqtb[p]|, unless |eqtb[p]| holds a global value
                    if p < INT_BASE || p > EQTB_SIZE {
                        let cur = self.eqtb[p];
                        if self.eq_level_field(cur) == LEVEL_ONE {
                            self.eq_destroy_fast(saved); // destroy the saved value
                            if tracing {
                                self.save_ptr = sp;
                                self.restore_trace(p, b"retaining");
                            }
                        } else {
                            self.eqtb[p] = saved; // restore the saved value
                            self.eq_flags_update(p, self.eq_type_field(saved));
                            self.eq_destroy_fast(cur); // destroy the current value
                            if tracing {
                                self.save_ptr = sp;
                                self.restore_trace(p, b"restoring");
                            }
                        }
                    } else if self.xeq_level[p] != LEVEL_ONE {
                        self.eqtb[p] = saved;
                        self.xeq_level[p] = l;
                        if p == INT_BASE + TRACING_RESTORES_CODE {
                            tracing = self.tracing_restores() > 0;
                        }
                        if tracing {
                            self.save_ptr = sp;
                            self.restore_trace(p, b"restoring");
                        }
                    } else if tracing {
                        self.save_ptr = sp;
                        self.restore_trace(p, b"retaining");
                    }
                }
            }
            // done:
            self.save_ptr = sp;
            if self.tracing_groups() > 0 {
                self.group_trace(true);
            }
            if self.grp_stack[self.in_open] == self.cur_boundary {
                self.group_warning(); // groups possibly not properly nested with files
            }
            self.cur_group = boundary_word.b1();
            self.cur_boundary = boundary_word.rh();
            if etex {
                self.save_ptr = sp - 1;
            }
        } else {
            self.confusion(b"curlevel"); // |unsave| is not used when |cur_group=bottom_level|
        }
    }

    /// §306.  Not inlined, so that `assign_trace` is, in `eq_define` and its like: it is a test of `\\tracingassigns`.
    #[cold]
    #[inline(never)]
    pub fn restore_trace(&mut self, p: i32, s: &[u8]) {
        self.begin_diagnostic();
        self.print_char(b'{' as i32);
        self.print_s(s);
        self.print_char(b' ' as i32);
        self.show_eqtb(p);
        self.print_char(b'}' as i32);
        self.end_diagnostic(false);
    }

    /// §310
    pub fn prepare_mag(&mut self) {
        if self.mag_set > 0 && self.mag() != self.mag_set {
            self.print_err_s(b"Incompatible magnification (");
            self.print_int(self.mag());
            self.print_s(b");");
            self.print_nl_s(b" the previous value will be retained");
            self.help(&[
                b"I can handle only one magnification ratio per job. So I've",
                b"reverted to the magnification you used earlier on this run.",
            ]);
            self.int_error(self.mag_set);
            self.geq_word_define(INT_BASE + MAG_CODE, self.mag_set); // mag:=mag_set
        }
        if self.mag() <= 0 || self.mag() > 32768 {
            self.print_err_s(b"Illegal magnification has been changed to 1000");
            self.help(&[b"The magnification ratio must be between 1 and 32768."]);
            self.int_error(self.mag());
            self.geq_word_define(INT_BASE + MAG_CODE, 1000);
        }
        self.mag_set = self.mag();
    }
}
