//! §989-1067 Parts 38-39: breaking paragraphs into lines.
//! Running widths (`active_width`, `cur_active_width`, `break_width`, `background`, `disc_width`,
//! `shortfall`, `g`, `best_pl_short`, `best_pl_glue`) are `i64`. DROPPED §1119 (in `hyph.rs`).
#![forbid(unsafe_code)]
#![deny(unreachable_patterns, unused_variables)]
#![allow(non_snake_case, unused_mut, unused_imports)]

use crate::access::*;
use crate::consts::*;
use crate::host::*;
use crate::raw::*;
use crate::state::*;

macro_rules! do_all_eight {
    ($adjust:expr; |$k:ident| $body:expr) => {{
        for $k in 1..7 { $body; }
        if $adjust { for $k in 7..9 { $body; } }
    }};
    ($t:ident, |$k:ident| $body:expr) => {{
        for $k in 1..7 { $body; }
        if $t.pdf_adjust_spacing() > 1 { for $k in 7..9 { $body; } }
    }};
}

macro_rules! do_one_seven_eight {
    ($adjust:expr; |$k:ident| $body:expr) => {{
        { let $k = 1; $body; }
        if $adjust { for $k in 7..9 { $body; } }
    }};
    ($t:ident, |$k:ident| $body:expr) => {{
        { let $k = 1; $body; }
        if $t.pdf_adjust_spacing() > 1 { for $k in 7..9 { $body; } }
    }};
}

#[derive(Clone, Copy)]
enum RightProt { Uninit, Fixed(i32, i32), DiscPre(i32), PerLeft(i32) }

impl Tex {
    /// §991
    pub fn line_break(&mut self, d: bool) {
        self.pack_clear_left_prot();
        self.pack_begin_line = self.mode_line();
        self.linebreak_prepare();
        self.linebreak_find_breaks();
        self.post_line_break(d);
        self.linebreak_clean_up();
        self.pack_begin_line = 0;
    }

    /// §992, §1003, §1010, §1024
    fn linebreak_prepare(&mut self) {
        self.set_link(TEMP_HEAD, self.link(self.head()));
        if self.is_char_node(self.tail()) || self.ty(self.tail()) != GLUE_NODE {
            let p = self.new_penalty(INF_PENALTY);
            self.tail_append(p);
        } else {
            let t = self.tail();
            self.set_ty(t, PENALTY_NODE);
            self.delete_glue_ref(self.glue_ptr(t));
            self.flush_node_list(self.leader_ptr(t));
            self.set_penalty(t, INF_PENALTY);
        }
        let p = self.new_param_glue(PAR_FILL_SKIP_CODE);
        self.set_link(self.tail(), p);
        self.last_line_fill = self.link(self.tail());
        self.init_cur_lang = self.prev_graf() % 0o200000;
        self.init_l_hyf = self.prev_graf() / 0o20000000;
        self.init_r_hyf = (self.prev_graf() / 0o200000) % 0o100;
        self.pop_nest();
        // §1003
        self.no_shrink_error_yet = true;
        if self.shrink_order(self.left_skip()) != NORMAL && self.shrink(self.left_skip()) != 0 {
            let v = self.finite_shrink(self.left_skip());
            self.set_left_skip(v);
        }
        if self.shrink_order(self.right_skip()) != NORMAL && self.shrink(self.right_skip()) != 0 {
            let v = self.finite_shrink(self.right_skip());
            self.set_right_skip(v);
        }
        let (q, r) = (self.left_skip(), self.right_skip());
        self.background[1] = self.width(q) as i64 + self.width(r) as i64;
        for k in 2..=5 { self.background[k] = 0; }
        let o = 2 + self.stretch_order(q);
        self.background[o] = self.stretch(q) as i64;
        let o = 2 + self.stretch_order(r);
        self.background[o] += self.stretch(r) as i64;
        self.background[6] = self.shrink(q) as i64 + self.shrink(r) as i64;
        if self.pdf_adjust_spacing() > 1 {
            self.background[7] = 0; self.background[8] = 0;
            self.max_stretch_ratio = -1; self.max_shrink_ratio = -1;
            self.cur_font_step = -1; self.prev_char_p = NULL;
        }
        // §1843
        self.do_last_line_fit = false;
        self.active_node_size = ACTIVE_NODE_SIZE_NORMAL;
        if self.last_line_fit() > 0 {
            let q = self.glue_ptr(self.last_line_fill);
            if self.stretch(q) > 0 && self.stretch_order(q) > NORMAL
                && self.background[3] == 0 && self.background[4] == 0 && self.background[5] == 0
            {
                self.do_last_line_fit = true;
                self.active_node_size = ACTIVE_NODE_SIZE_EXTENDED;
                self.fill_width.0 = [0; 3];
                let o = self.stretch_order(q) - 1;
                self.fill_width[o] = self.stretch(q);
            }
        }
        // §1010
        self.minimum_demerits = AWFUL_BAD as i64;
        self.minimal_demerits.0 = [AWFUL_BAD as i64; 4];
        // §1024
        if self.par_shape_ptr() == NULL {
            if self.hang_indent() == 0 {
                self.last_special_line = 0;
                self.second_width = self.hsize();
                self.second_indent = 0;
            } else {
                self.last_special_line = abs(self.hang_after());
                if self.hang_after() < 0 {
                    self.first_width = self.hsize().wrapping_sub(abs(self.hang_indent()));
                    self.first_indent = self.hang_indent().max(0);
                    self.second_width = self.hsize();
                    self.second_indent = 0;
                } else {
                    self.first_width = self.hsize();
                    self.first_indent = 0;
                    self.second_width = self.hsize().wrapping_sub(abs(self.hang_indent()));
                    self.second_indent = self.hang_indent().max(0);
                }
            }
        } else {
            self.last_special_line = self.info(self.par_shape_ptr()) - 1;
            self.second_width = self.mem[self.par_shape_ptr() + 2 * (self.last_special_line + 1)].sc();
            self.second_indent = self.mem[self.par_shape_ptr() + 2 * self.last_special_line + 1].sc();
        }
        self.easy_line = if self.looseness() == 0 { self.last_special_line } else { MAX_HALFWORD };
    }

    /// §1041
    fn linebreak_clean_up(&mut self) {
        let active_sz = self.active_node_size;
        let mut q = self.link(ACTIVE);
        while q != LAST_ACTIVE {
            let next = self.mem[q].rh();
            self.cur_p = next;
            self.free_node_leaf(q, if self.mem[q].b0() == DELTA_NODE { DELTA_NODE_SIZE } else { active_sz });
            q = next;
        }
        q = self.passive;
        while q != NULL {
            let next = self.mem[q].rh();
            self.cur_p = next;
            self.free_node_leaf(q, PASSIVE_NODE_SIZE);
            q = next;
        }
    }

    /// §1039
    fn linebreak_find_breaks(&mut self) {
        let adjust = self.pdf_adjust_spacing() > 1;
        self.threshold = self.pretolerance();
        if self.threshold >= 0 {
            if self.tracing_paragraphs() > 0 { self.begin_diagnostic(); self.print_nl_s(b"@firstpass"); }
            self.second_pass = false;
            self.final_pass = false;
        } else {
            self.threshold = self.tolerance();
            self.second_pass = true;
            self.final_pass = self.emergency_stretch() <= 0;
            if self.tracing_paragraphs() > 0 { self.begin_diagnostic(); }
        }
        'done: loop {
            self.pack_clear_left_prot();
            if self.threshold > INF_BAD { self.threshold = INF_BAD; }
            if self.second_pass {
                if self.trie_not_ready { self.init_trie(); }
                self.cur_lang = self.init_cur_lang;
                self.l_hyf = self.init_l_hyf;
                self.r_hyf = self.init_r_hyf;
                self.set_hyph_index();
            }
            let q = self.get_node_leaf(self.active_node_size);
            let (mut last_f, mut cb, mut wb, mut last_exp) = (-1, 0, 0, false);
            self.set_ty(q, UNHYPHENATED);
            self.set_fitness(q, DECENT_FIT);
            self.set_link(q, LAST_ACTIVE);
            self.set_break_node(q, NULL);
            self.set_line_number(q, self.prev_graf() + 1);
            self.linebreak_set_total_demerits(q, 0);
            self.set_link(ACTIVE, q);
            if self.do_last_line_fit {
                self.linebreak_set_active_short(q, 0);
                self.linebreak_set_active_glue(q, 0);
            }
            do_all_eight!(adjust; |k| self.active_width[k] = self.background[k]);
            self.passive = NULL;
            self.printed_node = TEMP_HEAD;
            self.pass_number = 0;
            self.font_in_short_display = NULL_FONT;
            self.cur_p = self.link(TEMP_HEAD);
            self.auto_breaking = true;
            self.prev_p = self.cur_p;
            self.prev_char_p = NULL;
            self.first_p = self.cur_p;
            while self.cur_p != NULL && self.link(ACTIVE) != LAST_ACTIVE {
                if self.is_char_node(self.cur_p) {
                    self.prev_p = self.cur_p;
                    let mut act_width = self.active_width[1];
                    let mut p = self.cur_p;
                    if !adjust {
                        let (mem, font_info) = (&self.mem, &self.font_info);
                        let mut node = mem[p];
                        loop {
                            let cf = node.b0();
                            if cf != last_f { last_f = cf; cb = self.char_base[cf]; wb = self.width_base[cf]; }
                            let (fcb, fwb) = (cb, wb);
                            loop {
                                let w_idx = font_info[fcb + node.b1()].q0();
                                act_width += font_info[fwb + w_idx].sc() as i64;
                                p = node.rh();
                                if p < MEM_SPLIT { break; }
                                node = mem[p];
                                if node.b0() != cf { break; }
                            }
                            if p < MEM_SPLIT { break; }
                        }
                        self.cur_p = p;
                    } else {
                        let (mut act_st, mut act_sh, mut exp_p) = (self.active_width[7], self.active_width[8], NULL);
                        loop {
                            let node = self.mem[p];
                            let f = node.b0();
                            if f != last_f {
                                last_f = f; cb = self.char_base[f]; wb = self.width_base[f];
                                last_exp = self.check_expand_pars(f);
                            }
                            let cc = node.b1();
                            let w_idx = self.font_info[cb + cc].q0();
                            act_width += self.font_info[wb + w_idx].sc() as i64;
                            if last_exp {
                                exp_p = p;
                                let (st, sh) = self.pack_char_expansion(f, cc);
                                act_st += st as i64; act_sh += sh as i64;
                            }
                            p = node.rh();
                            if p < MEM_SPLIT { break; }
                        }
                        if exp_p != NULL { self.prev_char_p = exp_p; }
                        self.cur_p = p;
                        self.active_width[7] = act_st;
                        self.active_width[8] = act_sh;
                    }
                    self.active_width[1] = act_width;
                }
                'done5: {
                    match self.ty(self.cur_p) {
                        HLIST_NODE | VLIST_NODE | RULE_NODE => self.active_width[1] += self.width(self.cur_p) as i64,
                        WHATSIT_NODE => {
                            self.adv_past(self.cur_p);
                            if self.subtype(self.cur_p) == PDF_REFXFORM_NODE || self.subtype(self.cur_p) == PDF_REFXIMAGE_NODE {
                                self.active_width[1] += self.pdf_width(self.cur_p) as i64;
                            }
                        }
                        GLUE_NODE => {
                            if self.auto_breaking
                                && (self.is_char_node(self.prev_p)
                                    || self.precedes_break(self.prev_p)
                                    || (self.ty(self.prev_p) == KERN_NODE && self.subtype(self.prev_p) != EXPLICIT))
                            {
                                self.try_break(0, UNHYPHENATED);
                            }
                            let g = self.glue_ptr(self.cur_p);
                            if self.shrink_order(g) != NORMAL && self.shrink(g) != 0 {
                                let v = self.finite_shrink(g);
                                self.set_glue_ptr(self.cur_p, v);
                            }
                            let q = self.glue_ptr(self.cur_p);
                            self.active_width[1] += self.width(q) as i64;
                            let o = 2 + self.stretch_order(q);
                            self.active_width[o] += self.stretch(q) as i64;
                            self.active_width[6] += self.shrink(q) as i64;
                            if self.second_pass && self.auto_breaking {
                                let mut prev_s = self.cur_p;
                                let mut s = self.link(prev_s);
                                if s != NULL {
                                    'done1: {
                                        'done2: loop {
                                            'cont: {
                                                let c;
                                                if self.is_char_node(s) {
                                                    c = self.character(s); self.hf = self.font(s);
                                                } else if self.ty(s) == LIGATURE_NODE {
                                                    if self.lig_ptr(s) == NULL { break 'cont; }
                                                    let q = self.lig_ptr(s);
                                                    c = self.character(q); self.hf = self.font(q);
                                                } else if (self.ty(s) == KERN_NODE && self.subtype(s) == NORMAL)
                                                    || (self.ty(s) == MATH_NODE && self.subtype(s) >= L_CODE)
                                                {
                                                    break 'cont;
                                                } else if self.ty(s) == WHATSIT_NODE {
                                                    if self.subtype(s) == LANGUAGE_NODE {
                                                        self.cur_lang = self.what_lang(s);
                                                        self.l_hyf = self.what_lhm(s);
                                                        self.r_hyf = self.what_rhm(s);
                                                        self.set_hyph_index();
                                                    }
                                                    break 'cont;
                                                } else {
                                                    break 'done1;
                                                }
                                                self.set_hc0_lc_code(c);
                                                if self.hc[0] != 0 {
                                                    if self.hc[0] == c || self.uc_hyph() > 0 { break 'done2; } else { break 'done1; }
                                                }
                                            }
                                            prev_s = s;
                                            s = self.link(prev_s);
                                        }
                                        self.hyf_char = self.hyphen_char[self.hf];
                                        if !(0..=255).contains(&self.hyf_char) { break 'done1; }
                                        self.ha = prev_s;
                                        if self.l_hyf + self.r_hyf > 63 { break 'done1; }
                                        self.hn = 0;
                                        'done3: loop {
                                            if self.is_char_node(s) {
                                                if self.font(s) != self.hf { break 'done3; }
                                                let c = self.character(s);
                                                self.hyf_bchar = c;
                                                self.set_hc0_lc_code(c);
                                                if self.hc[0] == 0 || self.hn == 63 { break 'done3; }
                                                self.hb = s;
                                                self.hn += 1;
                                                self.hu[self.hn] = c;
                                                self.hc[self.hn] = self.hc[0];
                                                self.hyf_bchar = NON_CHAR;
                                            } else if self.ty(s) == LIGATURE_NODE {
                                                if self.font(self.lig_char(s)) != self.hf { break 'done3; }
                                                let mut j = self.hn;
                                                let mut q = self.lig_ptr(s);
                                                if q > NULL { self.hyf_bchar = self.character(q); }
                                                while q > NULL {
                                                    let c = self.character(q);
                                                    self.set_hc0_lc_code(c);
                                                    if self.hc[0] == 0 || j == 63 { break 'done3; }
                                                    j += 1;
                                                    self.hu[j] = c;
                                                    self.hc[j] = self.hc[0];
                                                    q = self.link(q);
                                                }
                                                self.hb = s;
                                                self.hn = j;
                                                self.hyf_bchar = if odd(self.subtype(s)) { self.font_bchar[self.hf] } else { NON_CHAR };
                                            } else if self.ty(s) == KERN_NODE && self.subtype(s) == NORMAL {
                                                self.hb = s;
                                                self.hyf_bchar = self.font_bchar[self.hf];
                                            } else {
                                                break 'done3;
                                            }
                                            s = self.link(s);
                                        }
                                        if self.hn < self.l_hyf + self.r_hyf { break 'done1; }
                                        'done4: loop {
                                            if !self.is_char_node(s) {
                                                match self.ty(s) {
                                                    LIGATURE_NODE => {}
                                                    KERN_NODE => if self.subtype(s) != NORMAL { break 'done4; },
                                                    WHATSIT_NODE | GLUE_NODE | PENALTY_NODE | INS_NODE | ADJUST_NODE | MARK_NODE => break 'done4,
                                                    MATH_NODE => if self.subtype(s) >= L_CODE { break 'done4; } else { break 'done1; },
                                                    _ => break 'done1,
                                                }
                                            }
                                            s = self.link(s);
                                        }
                                        self.hyphenate();
                                        self.pack_clear_left_prot();
                                    }
                                }
                            }
                        }
                        KERN_NODE => {
                            if self.subtype(self.cur_p) == EXPLICIT {
                                self.linebreak_kern_break();
                            } else {
                                self.active_width[1] += self.width(self.cur_p) as i64;
                                if adjust && self.subtype(self.cur_p) == NORMAL {
                                    let (st, sh) = self.pack_kern_expansion(self.cur_p);
                                    self.active_width[7] += st as i64;
                                    self.active_width[8] += sh as i64;
                                }
                            }
                        }
                        LIGATURE_NODE => {
                            let lc = self.lig_char(self.cur_p);
                            let (f, cc) = (self.font(lc), self.character(lc));
                            self.active_width[1] += self.char_width(f, self.char_info(f, cc)) as i64;
                            if adjust && self.check_expand_pars(f) {
                                self.prev_char_p = self.cur_p;
                                let (st, sh) = self.pack_char_expansion(f, cc);
                                self.active_width[7] += st as i64;
                                self.active_width[8] += sh as i64;
                            }
                        }
                        DISC_NODE => {
                            let mut s = self.pre_break(self.cur_p);
                            do_one_seven_eight!(self, |k| self.disc_width[k] = 0);
                            if s == NULL {
                                self.try_break(self.ex_hyphen_penalty(), HYPHENATED);
                            } else {
                                loop {
                                    let (w, st, sh) = self.linebreak_item_widths(s, b"disc3");
                                    self.disc_width[1] += w as i64; self.disc_width[7] += st as i64; self.disc_width[8] += sh as i64;
                                    s = self.link(s);
                                    if s == NULL { break; }
                                }
                                do_one_seven_eight!(self, |k| self.active_width[k] += self.disc_width[k]);
                                self.try_break(self.hyphen_penalty(), HYPHENATED);
                                do_one_seven_eight!(self, |k| self.active_width[k] -= self.disc_width[k]);
                            }
                            let mut r = self.replace_count(self.cur_p);
                            s = self.link(self.cur_p);
                            while r > 0 {
                                let (w, st, sh) = self.linebreak_item_widths(s, b"disc4");
                                self.active_width[1] += w as i64; self.active_width[7] += st as i64; self.active_width[8] += sh as i64;
                                r -= 1; s = self.link(s);
                            }
                            self.prev_p = self.cur_p;
                            self.cur_p = s;
                            break 'done5;
                        }
                        MATH_NODE => {
                            if self.subtype(self.cur_p) < L_CODE { self.auto_breaking = odd(self.subtype(self.cur_p)); }
                            self.linebreak_kern_break();
                        }
                        PENALTY_NODE => self.try_break(self.penalty(self.cur_p), UNHYPHENATED),
                        MARK_NODE | INS_NODE | ADJUST_NODE => {}
                        _ => self.confusion(b"paragraph"),
                    }
                    self.prev_p = self.cur_p;
                    self.cur_p = self.link(self.cur_p);
                }
            }
            if self.cur_p == NULL {
                self.try_break(EJECT_PENALTY, HYPHENATED);
                if self.link(ACTIVE) != LAST_ACTIVE {
                    let mut r = self.link(ACTIVE);
                    self.fewest_demerits = AWFUL_BAD as i64;
                    loop {
                        if self.ty(r) != DELTA_NODE && self.linebreak_total_demerits(r) < self.fewest_demerits {
                            self.fewest_demerits = self.linebreak_total_demerits(r);
                            self.best_bet = r;
                        }
                        r = self.link(r);
                        if r == LAST_ACTIVE { break; }
                    }
                    self.best_line = self.line_number(self.best_bet);
                    if self.looseness() == 0 { break 'done; }
                    r = self.link(ACTIVE);
                    self.actual_looseness = 0;
                    loop {
                        if self.ty(r) != DELTA_NODE {
                            self.line_diff = self.line_number(r) - self.best_line;
                            if (self.line_diff < self.actual_looseness && self.looseness() <= self.line_diff)
                                || (self.line_diff > self.actual_looseness && self.looseness() >= self.line_diff)
                            {
                                self.best_bet = r;
                                self.actual_looseness = self.line_diff;
                                self.fewest_demerits = self.linebreak_total_demerits(r);
                            } else if self.line_diff == self.actual_looseness
                                && self.linebreak_total_demerits(r) < self.fewest_demerits
                            {
                                self.best_bet = r;
                                self.fewest_demerits = self.linebreak_total_demerits(r);
                            }
                        }
                        r = self.link(r);
                        if r == LAST_ACTIVE { break; }
                    }
                    self.best_line = self.line_number(self.best_bet);
                    if self.actual_looseness == self.looseness() || self.final_pass { break 'done; }
                }
            }
            self.linebreak_clean_up();
            if !self.second_pass {
                if self.tracing_paragraphs() > 0 { self.print_nl_s(b"@secondpass"); }
                self.threshold = self.tolerance();
                self.second_pass = true;
                self.final_pass = self.emergency_stretch() <= 0;
            } else {
                if self.tracing_paragraphs() > 0 { self.print_nl_s(b"@emergencypass"); }
                self.background[2] += self.emergency_stretch() as i64;
                self.final_pass = true;
            }
        }
        if self.tracing_paragraphs() > 0 { self.end_diagnostic(true); self.normalize_selector(); }
        if self.do_last_line_fit {
            if self.linebreak_active_short(self.best_bet) == 0 {
                self.do_last_line_fit = false;
            } else {
                let q = self.new_spec(self.glue_ptr(self.last_line_fill));
                self.delete_glue_ref(self.glue_ptr(self.last_line_fill));
                let w = self.width(q) as i64 + self.linebreak_active_short(self.best_bet) - self.linebreak_active_glue(self.best_bet);
                let v = self.store32(w);
                self.set_width(q, v);
                self.set_stretch(q, 0);
                self.set_glue_ptr(self.last_line_fill, q);
            }
        }
    }

    #[inline] fn linebreak_total_demerits(&self, p: i32) -> i64 { self.mem[p + 2].raw() as i64 }
    #[inline] fn linebreak_set_total_demerits(&mut self, p: i32, v: i64) { self.mem[p + 2] = Word::from_raw(v as u64); }
    #[inline] fn linebreak_active_short(&self, p: i32) -> i64 { self.mem[p + 3].raw() as i64 }
    #[inline] fn linebreak_set_active_short(&mut self, p: i32, v: i64) { self.mem[p + 3] = Word::from_raw(v as u64); }
    #[inline] fn linebreak_active_glue(&self, p: i32) -> i64 { self.mem[p + 4].raw() as i64 }
    #[inline] fn linebreak_set_active_glue(&mut self, p: i32, v: i64) { self.mem[p + 4] = Word::from_raw(v as u64); }

    #[inline(always)]
    fn linebreak_delta(&self, r: i32, k: i32) -> i64 {
        if self.subtype(r) == 0 { self.mem[r + k].sc() as i64 } else { self.mem[r + k].raw() as i64 }
    }

    fn linebreak_set_delta(&mut self, q: i32, v: &[i64; 9]) {
        let last = if self.pdf_adjust_spacing() > 1 { 8 } else { 6 };
        let wide = v[1..=last].iter().any(|&x| x != x as i32 as i64);
        self.set_subtype(q, wide as i32);
        for k in 1..=last {
            if wide { self.mem[q + k as i32] = Word::from_raw(v[k] as u64); }
            else { self.mem[q + k as i32].set_sc(v[k] as i32); }
        }
    }

    #[inline(always)]
    fn linebreak_kern_break(&mut self) {
        if !self.is_char_node(self.link(self.cur_p)) && self.auto_breaking && self.ty(self.link(self.cur_p)) == GLUE_NODE {
            self.try_break(0, UNHYPHENATED);
        }
        self.active_width[1] += self.width(self.cur_p) as i64;
    }

    fn linebreak_item_widths(&mut self, s: i32, disc: &[u8]) -> (i32, i32, i32) {
        let (mut st, mut sh) = (0, 0);
        let w = if self.is_char_node(s) {
            let (f, c) = (self.font(s), self.character(s));
            let w = self.char_width(f, self.char_info(f, c));
            if self.pdf_adjust_spacing() > 1 && self.check_expand_pars(f) { self.prev_char_p = s; (st, sh) = self.pack_char_expansion(f, c); }
            w
        } else {
            match self.ty(s) {
                LIGATURE_NODE => {
                    let lc = self.lig_char(s);
                    let (f, c) = (self.font(lc), self.character(lc));
                    let w = self.char_width(f, self.char_info(f, c));
                    if self.pdf_adjust_spacing() > 1 && self.check_expand_pars(f) { self.prev_char_p = s; (st, sh) = self.pack_char_expansion(f, c); }
                    w
                }
                HLIST_NODE | VLIST_NODE | RULE_NODE | KERN_NODE => {
                    if self.ty(s) == KERN_NODE && self.pdf_adjust_spacing() > 1 && self.subtype(s) == NORMAL {
                        (st, sh) = self.pack_kern_expansion(s);
                    }
                    self.width(s)
                }
                _ => self.confusion(disc),
            }
        };
        (w, st, sh)
    }

    /// §1002
    pub fn finite_shrink(&mut self, p: i32) -> i32 {
        if self.no_shrink_error_yet {
            self.no_shrink_error_yet = false;
            if self.tracing_paragraphs() > 0 { self.end_diagnostic(true); }
            self.print_err_s(b"Infinite glue shrinkage found in a paragraph");
            self.help(&[
                b"The paragraph just ended includes some glue that has",
                b"infinite shrinkability, e.g., `\\hskip 0pt minus 1fil'.",
                b"Such glue doesn't belong there---it allows a paragraph",
                b"of any length to fit on one line. But it's safe to proceed,",
                b"since the offensive shrinkability has been made finite.",
            ]);
            self.error();
            if self.tracing_paragraphs() > 0 { self.begin_diagnostic(); }
        }
        let q = self.new_spec(p);
        self.set_shrink_order(q, NORMAL);
        self.delete_glue_ref(p);
        q
    }

    /// §1005
    pub fn push_node(&mut self, p: i32) {
        if self.hlist_stack_level > MAX_HLIST_STACK { self.pdf_error(b"push_node", b"stack overflow"); }
        self.hlist_stack[self.hlist_stack_level] = p;
        self.hlist_stack_level += 1;
    }

    /// §1005
    pub fn pop_node(&mut self) -> i32 {
        self.hlist_stack_level -= 1;
        if self.hlist_stack_level < 0 { self.pdf_error(b"pop_node", b"stack underflow (internal error)"); }
        self.hlist_stack[self.hlist_stack_level]
    }

    /// §1005
    pub fn find_protchar_left(&mut self, mut l: i32, d: bool) -> i32 {
        if self.link(l) != NULL && self.ty(l) == HLIST_NODE
            && self.width(l) == 0 && self.height(l) == 0 && self.depth(l) == 0 && self.list_ptr(l) == NULL
        {
            l = self.link(l);
        } else if d {
            while self.link(l) != NULL && !(self.is_char_node(l) || self.non_discardable(l)) { l = self.link(l); }
        }
        self.hlist_stack_level = 0;
        let mut run = true;
        loop {
            let t = l;
            while run && self.ty(l) == HLIST_NODE && self.list_ptr(l) != NULL { self.push_node(l); l = self.list_ptr(l); }
            while run && self.cp_skipable(l) {
                while self.link(l) == NULL && self.hlist_stack_level > 0 { l = self.pop_node(); }
                if self.link(l) != NULL { l = self.link(l); }
                else if self.hlist_stack_level == 0 { run = false; }
            }
            if t == l { break; }
        }
        l
    }

    /// §1005
    pub fn find_protchar_right(&mut self, mut l: i32, mut r: i32) -> i32 {
        if r == NULL { return NULL; }
        self.hlist_stack_level = 0;
        let mut run = true;
        loop {
            let t = r;
            while run && self.ty(r) == HLIST_NODE && self.list_ptr(r) != NULL {
                self.push_node(l); self.push_node(r);
                l = self.list_ptr(r); r = l;
                while self.link(r) != NULL { r = self.link(r); }
            }
            while run && self.cp_skipable(r) {
                while r == l && self.hlist_stack_level > 0 { r = self.pop_node(); l = self.pop_node(); }
                if r != l && r != NULL { r = self.prev_rightmost(l, r); }
                else if r == l && self.hlist_stack_level == 0 { run = false; }
            }
            if t == r { break; }
        }
        r
    }

    #[inline]
    fn linebreak_left_pw_cached(&mut self, l_key: i32) -> i32 {
        let epoch = self.host.hv.pdfout.pack.left_prot_gen;
        let slot = ((l_key as u32).wrapping_mul(0x9E37_79B1) >> (32 - crate::pack::LEFT_PROT_SIZE.trailing_zeros())) as usize;
        if epoch != 0 && !self.host.hv.pdfout.pack.left_prot.is_empty() {
            let e = self.host.hv.pdfout.pack.left_prot[slot];
            if e.epoch == epoch && e.l_key == l_key {
                self.last_leftmost_char = e.leftmost;
                return e.pw;
            }
        }
        let mut l = l_key;
        'done: {
            if l != NULL && !self.is_char_node(l) && self.ty(l) == DISC_NODE {
                if self.post_break(l) != NULL { l = self.post_break(l); break 'done; }
                let mut n = self.replace_count(l);
                l = self.link(l);
                while n > 0 { if self.link(l) != NULL { l = self.link(l); } n -= 1; }
            }
            l = self.find_protchar_left(l, true);
        }
        let prev_arith = self.arith_error;
        let a = self.left_pw(l);
        if self.arith_error == prev_arith {
            let p = &mut self.host.hv.pdfout.pack;
            if p.left_prot_gen == 0 { p.left_prot_gen = 1; }
            if p.left_prot.is_empty() { p.left_prot.resize(crate::pack::LEFT_PROT_SIZE, crate::pack::LeftProtEntry::default()); }
            p.left_prot[slot] = crate::pack::LeftProtEntry { epoch: p.left_prot_gen, l_key, pw: a, leftmost: self.last_leftmost_char };
        }
        a
    }

    #[inline]
    fn linebreak_margin_kern_var_zero(&mut self, p: i32) -> bool {
        if p == NULL { return true; }
        let (f, c) = (self.font(p), self.character(p));
        if self.get_lp_code(f, c) != 0 { return false; }
        match (self.pack_subst_known(f, c, 1000), self.pack_subst_known(f, c, -1000)) {
            (Some(k1), Some(k2)) => self.get_lp_code(k1, c) == 0 && self.get_lp_code(k2, c) == 0,
            _ => false,
        }
    }

    fn linebreak_cal_margin_kern_var(&mut self, cp: i32, p: i32, stretch: &mut i32, shrink: &mut i32) {
        if self.linebreak_margin_kern_var_zero(p) { return; }
        self.set_character(cp, self.character(p));
        self.set_font(cp, self.font(p));
        self.do_subst_font(cp, 1000);
        if self.font(cp) != self.font(p) { *stretch = *stretch + self.left_pw(p) - self.left_pw(cp); }
        self.set_font(cp, self.font(p));
        self.do_subst_font(cp, -1000);
        if self.font(cp) != self.font(p) { *shrink = *shrink + self.left_pw(cp) - self.left_pw(p); }
    }

    #[inline(never)]
    fn linebreak_total_pw_cached(&mut self, r: i32, right_prot: &mut RightProt) -> i32 {
        let l_key = if self.break_node(r) == NULL { self.first_p } else { self.cur_break(self.break_node(r)) };
        if matches!(*right_prot, RightProt::Uninit) {
            let p_cur = self.cur_p;
            if p_cur != NULL && !self.is_char_node(p_cur) && self.ty(p_cur) == DISC_NODE && self.pre_break(p_cur) != NULL {
                let mut rr = self.pre_break(p_cur);
                while self.link(rr) != NULL { rr = self.link(rr); }
                let prev_arith = self.arith_error;
                let pw = self.right_pw(rr);
                *right_prot = if self.arith_error == prev_arith { RightProt::Fixed(pw, self.last_rightmost_char) } else { RightProt::DiscPre(rr) };
            } else {
                let ri = self.prev_rightmost(self.prev_p, p_cur);
                if ri == NULL || (!self.cp_skipable(ri) && self.ty(ri) != HLIST_NODE) {
                    let prev_arith = self.arith_error;
                    let pw = self.right_pw(ri);
                    *right_prot = if self.arith_error == prev_arith { RightProt::Fixed(pw, self.last_rightmost_char) } else { RightProt::PerLeft(ri) };
                } else {
                    *right_prot = RightProt::PerLeft(ri);
                }
            }
        }
        let a = self.linebreak_left_pw_cached(l_key);
        let b = match *right_prot {
            RightProt::Fixed(pw, rm) => { self.last_rightmost_char = rm; pw }
            RightProt::DiscPre(rr) => self.right_pw(rr),
            RightProt::PerLeft(ri) => { let rr = self.find_protchar_right(l_key, ri); self.right_pw(rr) }
            RightProt::Uninit => unreachable!(),
        };
        a + b
    }

    #[inline(never)]
    fn linebreak_margin_kern_vars(&mut self) -> (i32, i32) {
        let (mut stretch, mut shrink) = (0, 0);
        let (lp, rp) = (self.last_leftmost_char, self.last_rightmost_char);
        if !(cfg!(not(any(feature = "stale_audit", feature = "stale_marks")))
            && self.avail != NULL
            && self.linebreak_margin_kern_var_zero(lp)
            && self.linebreak_margin_kern_var_zero(rp))
        {
            let cp = self.fast_get_avail();
            if lp != NULL { self.linebreak_cal_margin_kern_var(cp, lp, &mut stretch, &mut shrink); }
            if rp != NULL { self.linebreak_cal_margin_kern_var(cp, rp, &mut stretch, &mut shrink); }
            self.free_avail(cp);
        }
        (stretch, shrink)
    }

    /// §1005
    pub fn try_break(&mut self, pi: i32, break_type: i32) {
        if self.pdf_protrude_chars() > 1 { self.try_break_inner::<true>(pi, break_type); }
        else { self.try_break_inner::<false>(pi, break_type); }
    }

    fn try_break_inner<const PROTRUDE: bool>(&mut self, mut pi: i32, break_type: i32) {
        'exit: {
            if abs(pi) >= INF_PENALTY {
                if pi > 0 { break 'exit; } else { pi = EJECT_PENALTY; }
            }
            let adjust = self.pdf_adjust_spacing() > 1;
            let (easy_line, last_special_line) = (self.easy_line, self.last_special_line);
            let (second_width, first_width) = (self.second_width, self.first_width);
            let (threshold, final_pass, do_last_line_fit) = (self.threshold, self.final_pass, self.do_last_line_fit);
            let (active_node_size, tracing) = (self.active_node_size, self.tracing_paragraphs() > 0);
            let (line_penalty, adj_demerits) = (self.line_penalty() as i64, self.adj_demerits() as i64);
            let (mut min_demerits, mut right_prot) = (self.minimum_demerits, RightProt::Uninit);
            let (mut no_break_yet, mut prev_r, mut old_l, mut prev_prev_r, mut line_width) = (true, ACTIVE, 0, NULL, 0);
            let mut caw = [0i64; 9];
            caw[1] = self.active_width[1]; caw[2] = self.active_width[2]; caw[3] = self.active_width[3];
            caw[4] = self.active_width[4]; caw[5] = self.active_width[5]; caw[6] = self.active_width[6];
            if adjust { caw[7] = self.active_width[7]; caw[8] = self.active_width[8]; }
            'cont: loop {
                let mut r = self.mem[prev_r].rh();
                let rw0 = self.mem[r];
                let r_ty = rw0.b0();
                if r_ty == DELTA_NODE {
                    let mem = &self.mem;
                    if rw0.b1() == 0 {
                        caw[1] += mem[r + 1].sc() as i64; caw[2] += mem[r + 2].sc() as i64; caw[3] += mem[r + 3].sc() as i64;
                        caw[4] += mem[r + 4].sc() as i64; caw[5] += mem[r + 5].sc() as i64; caw[6] += mem[r + 6].sc() as i64;
                        if adjust { caw[7] += mem[r + 7].sc() as i64; caw[8] += mem[r + 8].sc() as i64; }
                    } else {
                        caw[1] += mem[r + 1].raw() as i64; caw[2] += mem[r + 2].raw() as i64; caw[3] += mem[r + 3].raw() as i64;
                        caw[4] += mem[r + 4].raw() as i64; caw[5] += mem[r + 5].raw() as i64; caw[6] += mem[r + 6].raw() as i64;
                        if adjust { caw[7] += mem[r + 7].raw() as i64; caw[8] += mem[r + 8].raw() as i64; }
                    }
                    prev_prev_r = prev_r; prev_r = r;
                    continue 'cont;
                }
                let rw1 = self.mem[r + 1];
                let (l, r_break, r_fit, r_link) = (rw1.lh(), rw1.rh(), rw0.b1(), rw0.rh());
                if l > old_l {
                    if min_demerits < AWFUL_BAD as i64 && (old_l != easy_line || r == LAST_ACTIVE) {
                        if no_break_yet {
                            no_break_yet = false;
                            do_all_eight!(adjust; |k| self.break_width[k] = self.background[k]);
                            let mut s = self.cur_p;
                            if break_type > UNHYPHENATED && self.cur_p != NULL {
                                let (mut t, mut v) = (self.replace_count(self.cur_p), self.cur_p);
                                s = self.post_break(self.cur_p);
                                while t > 0 {
                                    t -= 1; v = self.link(v);
                                    let (w, st, sh) = self.linebreak_item_widths(v, b"disc1");
                                    self.break_width[1] -= w as i64; self.break_width[7] -= st as i64; self.break_width[8] -= sh as i64;
                                }
                                while s != NULL {
                                    let (w, st, sh) = self.linebreak_item_widths(s, b"disc2");
                                    self.break_width[1] += w as i64; self.break_width[7] += st as i64; self.break_width[8] += sh as i64;
                                    s = self.link(s);
                                }
                                do_one_seven_eight!(adjust; |k| self.break_width[k] += self.disc_width[k]);
                                if self.post_break(self.cur_p) == NULL { s = self.link(v); }
                            }
                            while s != NULL {
                                if self.is_char_node(s) { break; }
                                match self.ty(s) {
                                    GLUE_NODE => {
                                        let v = self.glue_ptr(s);
                                        self.break_width[1] -= self.width(v) as i64;
                                        let o = 2 + self.stretch_order(v);
                                        self.break_width[o] -= self.stretch(v) as i64;
                                        self.break_width[6] -= self.shrink(v) as i64;
                                    }
                                    PENALTY_NODE => {}
                                    MATH_NODE => self.break_width[1] -= self.width(s) as i64,
                                    KERN_NODE => if self.subtype(s) != EXPLICIT { break; } else { self.break_width[1] -= self.width(s) as i64; },
                                    _ => break,
                                }
                                s = self.link(s);
                            }
                        }
                        if self.ty(prev_r) == DELTA_NODE {
                            let mut v = [0i64; 9];
                            do_all_eight!(adjust; |k| v[k as usize] = self.linebreak_delta(prev_r, k) - caw[k as usize] + self.break_width[k]);
                            self.linebreak_set_delta(prev_r, &v);
                        } else if prev_r == ACTIVE {
                            do_all_eight!(adjust; |k| self.active_width[k] = self.break_width[k]);
                        } else {
                            let q = self.get_node_leaf(DELTA_NODE_SIZE);
                            self.set_link(q, r);
                            self.set_ty(q, DELTA_NODE);
                            let mut v = [0i64; 9];
                            do_all_eight!(adjust; |k| v[k as usize] = self.break_width[k] - caw[k as usize]);
                            self.linebreak_set_delta(q, &v);
                            self.set_link(prev_r, q);
                            prev_prev_r = prev_r; prev_r = q;
                        }
                        min_demerits = if adj_demerits.abs() >= AWFUL_BAD as i64 - min_demerits { AWFUL_BAD as i64 - 1 }
                            else { min_demerits + adj_demerits.abs() };
                        for fit_class in VERY_LOOSE_FIT..=TIGHT_FIT {
                            if self.minimal_demerits[fit_class] <= min_demerits {
                                let mut q = self.get_node_leaf(PASSIVE_NODE_SIZE);
                                self.set_link(q, self.passive);
                                self.passive = q;
                                self.set_cur_break(q, self.cur_p);
                                self.pass_number += 1;
                                self.set_serial(q, self.pass_number);
                                self.set_prev_break(q, self.best_place[fit_class]);
                                q = self.get_node_leaf(active_node_size);
                                self.set_break_node(q, self.passive);
                                self.set_line_number(q, self.best_pl_line[fit_class] + 1);
                                self.set_fitness(q, fit_class);
                                self.set_ty(q, break_type);
                                self.linebreak_set_total_demerits(q, self.minimal_demerits[fit_class]);
                                if do_last_line_fit {
                                    self.linebreak_set_active_short(q, self.best_pl_short[fit_class]);
                                    self.linebreak_set_active_glue(q, self.best_pl_glue[fit_class]);
                                }
                                self.set_link(q, r);
                                self.set_link(prev_r, q);
                                prev_r = q;
                                if tracing {
                                    self.print_nl_s(b"@@"); self.print_int(self.serial(self.passive));
                                    self.print_s(b": line "); self.print_int(self.line_number(q) - 1);
                                    self.print_char(b'.' as i32); self.print_int(fit_class);
                                    if break_type == HYPHENATED { self.print_char(b'-' as i32); }
                                    self.print_s(b" t="); self.print_int(self.linebreak_total_demerits(q));
                                    if do_last_line_fit {
                                        self.print_s(b" s="); self.print_scaled(self.linebreak_active_short(q));
                                        self.print_s(if self.cur_p == NULL { b" a=" } else { b" g=" });
                                        self.print_scaled(self.linebreak_active_glue(q));
                                    }
                                    self.print_s(b" -> @@");
                                    if self.prev_break(self.passive) == NULL { self.print_char(b'0' as i32); }
                                    else { self.print_int(self.serial(self.prev_break(self.passive))); }
                                }
                            }
                            self.minimal_demerits[fit_class] = AWFUL_BAD as i64;
                        }
                        min_demerits = AWFUL_BAD as i64;
                        if r != LAST_ACTIVE {
                            let q = self.get_node_leaf(DELTA_NODE_SIZE);
                            self.set_link(q, r);
                            self.set_ty(q, DELTA_NODE);
                            let mut v = [0i64; 9];
                            do_all_eight!(adjust; |k| v[k as usize] = caw[k as usize] - self.break_width[k]);
                            self.linebreak_set_delta(q, &v);
                            self.set_link(prev_r, q);
                            prev_prev_r = prev_r; prev_r = q;
                        }
                    }
                    if r == LAST_ACTIVE {
                        self.minimum_demerits = min_demerits;
                        do_all_eight!(adjust; |k| self.cur_active_width[k] = caw[k as usize]);
                        break 'exit;
                    }
                    if l > easy_line {
                        line_width = second_width; old_l = MAX_HALFWORD - 1;
                    } else {
                        old_l = l;
                        line_width = if l > last_special_line { second_width }
                            else if self.par_shape_ptr() == NULL { first_width }
                            else { self.mem[self.par_shape_ptr() + 2 * l].sc() };
                    }
                }
                let mut artificial_demerits = false;
                if self.v_pack.word_wrapped { for k in 1..=6 { caw[k] = self.held(caw[k]); } }
                let mut shortfall = self.held(line_width as i64 - caw[1]);
                if PROTRUDE { shortfall += self.linebreak_total_pw_cached(r, &mut right_prot) as i64; }
                if adjust && shortfall != 0 {
                    let (ms, mk) = if PROTRUDE { self.linebreak_margin_kern_vars() } else { (0, 0) };
                    let (st, sh) = (caw[7] + ms as i64, caw[8] + mk as i64);
                    if shortfall > 0 && st > 0 {
                        shortfall = if st > shortfall { (st / (self.max_stretch_ratio / self.cur_font_step) as i64) / 2 } else { shortfall - st };
                    } else if shortfall < 0 && sh > 0 {
                        shortfall = if sh > -shortfall { -(sh / (self.max_shrink_ratio / self.cur_font_step) as i64) / 2 } else { shortfall + sh };
                    }
                }
                let mut g = 0i64;
                let (b, fit_class);
                let node_r_stays_active;
                'deactivate: {
                    'found: {
                        if shortfall > 0 {
                            if (caw[3] | caw[4] | caw[5]) != 0 {
                                if do_last_line_fit {
                                    if self.cur_p == NULL {
                                        'not_found: {
                                            let (active_short, active_glue) = (self.linebreak_active_short(r), self.linebreak_active_glue(r));
                                            if active_short == 0 || active_glue <= 0
                                                || caw[3] != self.fill_width[0] as i64
                                                || caw[4] != self.fill_width[1] as i64
                                                || caw[5] != self.fill_width[2] as i64
                                            { break 'not_found; }
                                            g = if active_short > 0 { caw[2] } else { caw[6] };
                                            if g <= 0 { break 'not_found; }
                                            self.arith_error = false;
                                            g = self.fract(g, active_short, active_glue, MAX_DIMEN) as i64;
                                            if self.last_line_fit() < 1000 { g = self.fract(g, self.last_line_fit(), 1000, MAX_DIMEN) as i64; }
                                            if self.arith_error { g = if active_short > 0 { MAX_DIMEN as i64 } else { -(MAX_DIMEN as i64) }; }
                                            if g > 0 {
                                                if g > shortfall { g = shortfall; }
                                                if g > 7230584 && caw[2] < 1663497 { b = INF_BAD; fit_class = VERY_LOOSE_FIT; break 'found; }
                                                b = crate::pack::pack_badness(g, caw[2]);
                                                fit_class = if b > 99 { VERY_LOOSE_FIT } else if b > 12 { LOOSE_FIT } else { DECENT_FIT };
                                                break 'found;
                                            } else if g < 0 {
                                                if -g > caw[6] { g = -caw[6]; }
                                                b = crate::pack::pack_badness(-g, caw[6]);
                                                fit_class = if b > 12 { TIGHT_FIT } else { DECENT_FIT };
                                                break 'found;
                                            }
                                        }
                                    }
                                    shortfall = 0;
                                }
                                b = 0; fit_class = DECENT_FIT;
                            } else if shortfall > 7230584 && caw[2] < 1663497 {
                                if pi != EJECT_PENALTY && threshold < INF_BAD { prev_r = r; continue 'cont; }
                                b = INF_BAD; fit_class = VERY_LOOSE_FIT;
                            } else {
                                b = crate::pack::pack_badness(shortfall, caw[2]);
                                if b > threshold && pi != EJECT_PENALTY { prev_r = r; continue 'cont; }
                                fit_class = if b > 99 { VERY_LOOSE_FIT } else if b > 12 { LOOSE_FIT } else { DECENT_FIT };
                            }
                        } else {
                            b = if -shortfall > caw[6] { INF_BAD + 1 } else { crate::pack::pack_badness(-shortfall, caw[6]) };
                            fit_class = if b > 12 { TIGHT_FIT } else { DECENT_FIT };
                        }
                        if do_last_line_fit {
                            if self.cur_p == NULL { shortfall = 0; }
                            g = if shortfall > 0 { caw[2] } else if shortfall < 0 { caw[6] } else { 0 };
                        }
                    }
                    if b > INF_BAD || pi == EJECT_PENALTY {
                        if final_pass && min_demerits == AWFUL_BAD as i64 && r_link == LAST_ACTIVE && prev_r == ACTIVE {
                            artificial_demerits = true;
                        } else if b > threshold {
                            break 'deactivate;
                        }
                        node_r_stays_active = false;
                    } else {
                        prev_r = r;
                        if b > threshold { continue 'cont; }
                        node_r_stays_active = true;
                    }
                    let mut d: i64 = if artificial_demerits {
                        0
                    } else {
                        let d0 = line_penalty + b as i64;
                        let mut d = if d0.abs() >= 10000 { 100000000 } else { d0 * d0 };
                        if pi > 0 { d += (pi * pi) as i64; } else if pi < 0 && pi > EJECT_PENALTY { d -= (pi * pi) as i64; }
                        if break_type == HYPHENATED && r_ty == HYPHENATED {
                            d += if self.cur_p != NULL { self.double_hyphen_demerits() } else { self.final_hyphen_demerits() } as i64;
                        }
                        if abs(fit_class - r_fit) > 1 { d += adj_demerits; }
                        d
                    };
                    if tracing {
                        if self.printed_node != self.cur_p {
                            self.print_nl_s(b"");
                            if self.cur_p == NULL {
                                self.short_display(self.link(self.printed_node));
                            } else {
                                let save_link = self.link(self.cur_p);
                                self.set_link(self.cur_p, NULL);
                                self.print_nl_s(b"");
                                self.short_display(self.link(self.printed_node));
                                self.set_link(self.cur_p, save_link);
                            }
                            self.printed_node = self.cur_p;
                        }
                        self.print_nl(b'@' as i32);
                        if self.cur_p == NULL { self.print_esc_s(b"par"); }
                        else if self.ty(self.cur_p) != GLUE_NODE {
                            self.print_esc_s(match self.ty(self.cur_p) {
                                PENALTY_NODE => b"penalty", DISC_NODE => b"discretionary", KERN_NODE => b"kern", _ => b"math",
                            });
                        }
                        self.print_s(b" via @@");
                        if r_break == NULL { self.print_char(b'0' as i32); } else { self.print_int(self.serial(r_break)); }
                        self.print_s(b" b=");
                        if b > INF_BAD { self.print_char(b'*' as i32); } else { self.print_int(b); }
                        self.print_s(b" p="); self.print_int(pi);
                        self.print_s(b" d=");
                        if artificial_demerits { self.print_char(b'*' as i32); } else { self.print_int(d); }
                    }
                    d += self.linebreak_total_demerits(r);
                    if d <= self.minimal_demerits[fit_class] {
                        self.minimal_demerits[fit_class] = d;
                        self.best_place[fit_class] = r_break;
                        self.best_pl_line[fit_class] = l;
                        if do_last_line_fit {
                            self.best_pl_short[fit_class] = shortfall;
                            self.best_pl_glue[fit_class] = g;
                        }
                        if d < min_demerits { min_demerits = d; }
                    }
                    if node_r_stays_active { continue 'cont; }
                }
                // §1036 deactivate
                self.set_link(prev_r, r_link);
                self.free_node_leaf(r, active_node_size);
                if prev_r == ACTIVE {
                    r = self.link(ACTIVE);
                    if self.ty(r) == DELTA_NODE {
                        do_all_eight!(adjust; |k| self.active_width[k] += self.linebreak_delta(r, k));
                        do_all_eight!(adjust; |k| caw[k as usize] = self.active_width[k]);
                        self.set_link(ACTIVE, self.link(r));
                        self.free_node_leaf(r, DELTA_NODE_SIZE);
                    }
                } else if self.ty(prev_r) == DELTA_NODE {
                    r = self.link(prev_r);
                    if r == LAST_ACTIVE {
                        do_all_eight!(adjust; |k| caw[k as usize] -= self.linebreak_delta(prev_r, k));
                        self.set_link(prev_prev_r, LAST_ACTIVE);
                        self.free_node_leaf(prev_r, DELTA_NODE_SIZE);
                        prev_r = prev_prev_r;
                    } else if self.ty(r) == DELTA_NODE {
                        do_all_eight!(adjust; |k| caw[k as usize] += self.linebreak_delta(r, k));
                        let mut v = [0i64; 9];
                        do_all_eight!(adjust; |k| v[k as usize] = self.linebreak_delta(prev_r, k) + self.linebreak_delta(r, k));
                        self.linebreak_set_delta(prev_r, &v);
                        self.set_link(prev_r, self.link(r));
                        self.free_node_leaf(r, DELTA_NODE_SIZE);
                    }
                }
            }
        }
        if self.cur_p == self.printed_node && self.cur_p != NULL && self.ty(self.cur_p) == DISC_NODE {
            for _ in 0..self.replace_count(self.cur_p) { self.printed_node = self.link(self.printed_node); }
        }
    }

    fn linebreak_adjust_LR(&mut self, q: i32, mut LR_ptr: i32) -> i32 {
        if self.end_LR(q) {
            if LR_ptr != NULL && self.info(LR_ptr) == self.end_LR_type(q) {
                self.temp_ptr = LR_ptr;
                LR_ptr = self.link(self.temp_ptr);
                self.free_avail(self.temp_ptr);
            }
        } else {
            self.temp_ptr = self.get_avail();
            self.set_info(self.temp_ptr, self.end_LR_type(q));
            self.set_link(self.temp_ptr, LR_ptr);
            LR_ptr = self.temp_ptr;
        }
        LR_ptr
    }

    /// §1053
    pub fn post_line_break(&mut self, d: bool) {
        let mut LR_ptr = self.LR_save();
        let mut q = self.break_node(self.best_bet);
        self.cur_p = NULL;
        loop {
            let r = q;
            q = self.prev_break(q);
            self.set_next_break(r, self.cur_p);
            self.cur_p = r;
            if q == NULL { break; }
        }
        let mut cur_line = self.prev_graf() + 1;
        loop {
            if self.TeXXeT_en() {
                q = self.link(TEMP_HEAD);
                if LR_ptr != NULL {
                    self.temp_ptr = LR_ptr;
                    let mut r = q;
                    loop {
                        let s = self.new_math(0, self.begin_LR_type(self.info(self.temp_ptr)));
                        self.set_link(s, r);
                        r = s;
                        self.temp_ptr = self.link(self.temp_ptr);
                        if self.temp_ptr == NULL { break; }
                    }
                    self.set_link(TEMP_HEAD, r);
                }
                while q != self.cur_break(self.cur_p) {
                    if !self.is_char_node(q) && self.ty(q) == MATH_NODE { LR_ptr = self.linebreak_adjust_LR(q, LR_ptr); }
                    q = self.link(q);
                }
            }
            q = self.cur_break(self.cur_p);
            let (mut disc_break, mut post_disc_break, mut glue_break) = (false, false, false);
            if q != NULL {
                if self.ty(q) == GLUE_NODE {
                    self.delete_glue_ref(self.glue_ptr(q));
                    self.set_glue_ptr(q, self.right_skip());
                    self.set_subtype(q, RIGHT_SKIP_CODE + 1);
                    self.add_glue_ref(self.right_skip());
                    glue_break = true;
                } else if self.ty(q) == DISC_NODE {
                    let mut t = self.replace_count(q);
                    let mut r = if t == 0 {
                        self.link(q)
                    } else {
                        let mut r = q;
                        while t > 1 { r = self.link(r); t -= 1; }
                        let s = self.link(r);
                        let next = self.link(s);
                        self.set_link(s, NULL);
                        self.flush_node_list(self.link(q));
                        self.set_replace_count(q, 0);
                        next
                    };
                    if self.post_break(q) != NULL {
                        let mut s = self.post_break(q);
                        while self.link(s) != NULL { s = self.link(s); }
                        self.set_link(s, r);
                        r = self.post_break(q);
                        self.set_post_break(q, NULL);
                        post_disc_break = true;
                    }
                    if self.pre_break(q) != NULL {
                        let mut s = self.pre_break(q);
                        self.set_link(q, s);
                        while self.link(s) != NULL { s = self.link(s); }
                        self.set_pre_break(q, NULL);
                        q = s;
                    }
                    self.set_link(q, r);
                    disc_break = true;
                } else if self.ty(q) == KERN_NODE {
                    self.set_width(q, 0);
                } else if self.ty(q) == MATH_NODE {
                    self.set_width(q, 0);
                    if self.TeXXeT_en() { LR_ptr = self.linebreak_adjust_LR(q, LR_ptr); }
                }
            } else {
                q = TEMP_HEAD;
                while self.link(q) != NULL { q = self.link(q); }
            }
            if self.pdf_protrude_chars() > 0 {
                let (p, ptmp) = if disc_break && (self.is_char_node(q) || self.ty(q) != DISC_NODE) {
                    (q, q)
                } else {
                    let ptmp = self.prev_rightmost(self.link(TEMP_HEAD), q);
                    (self.find_protchar_right(self.link(TEMP_HEAD), ptmp), ptmp)
                };
                let w = self.right_pw(p);
                if w != 0 {
                    let k = self.new_margin_kern(-w, self.last_rightmost_char, RIGHT_SIDE);
                    self.set_link(k, self.link(ptmp));
                    self.set_link(ptmp, k);
                    if ptmp == q { q = self.link(q); }
                }
            }
            if !glue_break {
                let r = self.new_param_glue(RIGHT_SKIP_CODE);
                self.set_link(r, self.link(q));
                self.set_link(q, r);
                q = r;
            }
            if self.TeXXeT_en() && LR_ptr != NULL {
                let (mut s, mut r) = (TEMP_HEAD, self.link(TEMP_HEAD));
                while r != q { s = r; r = self.link(s); }
                r = LR_ptr;
                while r != NULL {
                    self.temp_ptr = self.new_math(0, self.info(r));
                    self.set_link(s, self.temp_ptr);
                    s = self.temp_ptr;
                    r = self.link(r);
                }
                self.set_link(s, q);
            }
            let r = self.link(q);
            self.set_link(q, NULL);
            q = self.link(TEMP_HEAD);
            self.set_link(TEMP_HEAD, r);
            if self.pdf_protrude_chars() > 0 {
                let p = self.find_protchar_left(q, false);
                let w = self.left_pw(p);
                if w != 0 {
                    let k = self.new_margin_kern(-w, self.last_leftmost_char, LEFT_SIDE);
                    self.set_link(k, q);
                    q = k;
                }
            }
            if self.left_skip() != ZERO_GLUE {
                let r = self.new_param_glue(LEFT_SKIP_CODE);
                self.set_link(r, q);
                q = r;
            }
            let (cur_width, cur_indent) = if cur_line > self.last_special_line {
                (self.second_width, self.second_indent)
            } else if self.par_shape_ptr() == NULL {
                (self.first_width, self.first_indent)
            } else {
                let ps = self.par_shape_ptr();
                (self.mem[ps + 2 * cur_line].sc(), self.mem[ps + 2 * cur_line - 1].sc())
            };
            self.adjust_tail = ADJUST_HEAD;
            self.pre_adjust_tail = PRE_ADJUST_HEAD;
            self.just_box = self.hpack(q, cur_width, if self.pdf_adjust_spacing() > 0 { CAL_EXPAND_RATIO } else { EXACTLY });
            self.set_shift_amount(self.just_box, cur_indent);
            let ign = self.pdf_ignored_dimen();
            if self.pdf_each_line_height() != ign { self.set_height(self.just_box, self.pdf_each_line_height()); }
            if self.pdf_each_line_depth() != ign { self.set_depth(self.just_box, self.pdf_each_line_depth()); }
            if self.pdf_first_line_height() != ign && cur_line == self.prev_graf() + 1 {
                self.set_height(self.just_box, self.pdf_first_line_height());
            }
            if self.pdf_last_line_depth() != ign && cur_line + 1 == self.best_line {
                self.set_depth(self.just_box, self.pdf_last_line_depth());
            }
            if PRE_ADJUST_HEAD != self.pre_adjust_tail { self.append_list(PRE_ADJUST_HEAD, self.pre_adjust_tail); }
            self.pre_adjust_tail = NULL;
            self.append_to_vlist(self.just_box);
            if ADJUST_HEAD != self.adjust_tail { self.append_list(ADJUST_HEAD, self.adjust_tail); }
            self.adjust_tail = NULL;
            if cur_line + 1 != self.best_line {
                let q = self.inter_line_penalties_ptr();
                let mut pen = if q != NULL { self.penalty(q + cur_line.min(self.penalty(q))) } else { self.inter_line_penalty() };
                let q = self.club_penalties_ptr();
                if q != NULL {
                    pen = pen.wrapping_add(self.penalty(q + (cur_line - self.prev_graf()).min(self.penalty(q))));
                } else if cur_line == self.prev_graf() + 1 {
                    pen = pen.wrapping_add(self.club_penalty());
                }
                let q = if d { self.display_widow_penalties_ptr() } else { self.widow_penalties_ptr() };
                if q != NULL {
                    pen = pen.wrapping_add(self.penalty(q + (self.best_line - cur_line - 1).min(self.penalty(q))));
                } else if cur_line + 2 == self.best_line {
                    pen = pen.wrapping_add(if d { self.display_widow_penalty() } else { self.widow_penalty() });
                }
                if disc_break { pen = pen.wrapping_add(self.broken_penalty()); }
                if pen != 0 { let r = self.new_penalty(pen); self.set_link(self.tail(), r); self.set_tail(r); }
            }
            cur_line += 1;
            self.cur_p = self.next_break(self.cur_p);
            if self.cur_p != NULL && !post_disc_break {
                let mut r = TEMP_HEAD;
                loop {
                    q = self.link(r);
                    if q == self.cur_break(self.cur_p) || self.is_char_node(q) || self.non_discardable(q)
                        || (self.ty(q) == KERN_NODE && self.subtype(q) != EXPLICIT)
                    { break; }
                    r = q;
                    if self.ty(q) == MATH_NODE && self.TeXXeT_en() { LR_ptr = self.linebreak_adjust_LR(q, LR_ptr); }
                }
                if r != TEMP_HEAD {
                    self.set_link(r, NULL);
                    self.flush_node_list(self.link(TEMP_HEAD));
                    self.set_link(TEMP_HEAD, q);
                }
            }
            if self.cur_p == NULL { break; }
        }
        if cur_line != self.best_line || self.link(TEMP_HEAD) != NULL { self.confusion(b"line breaking"); }
        self.set_prev_graf(self.best_line - 1);
        self.set_LR_save(LR_ptr);
    }
}
