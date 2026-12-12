//! §1314-1385 Part 48: building math lists (uses `i64` locals in §1324/§1377 to match 64-bit pdfTeX).
#![forbid(unsafe_code)]
#![deny(unreachable_patterns, unused_variables)]
#![allow(non_snake_case, unused_mut, unused_imports)]

use crate::access::*;
use crate::consts::*;
use crate::host::*;
use crate::raw::*;
use crate::state::*;

#[inline]
fn mathbuild_half(x: i64) -> i64 { if x & 1 != 0 { (x + 1) / 2 } else { x / 2 } }

impl Tex {
    /// §1314
    pub fn push_math(&mut self, c: i32) {
        self.push_nest(); self.set_mode(-MMODE); self.set_incompleat_noad(NULL); self.new_save_level(c);
    }

    /// §1317
    fn mathbuild_go_into_ordinary_math(&mut self) {
        self.push_math(MATH_SHIFT_GROUP);
        self.eq_word_define(INT_BASE + CUR_FAM_CODE, -1);
        if self.every_math() != NULL { self.begin_token_list(self.every_math(), EVERY_MATH_TEXT); }
    }

    fn lr_dir_before_display(&self) -> i32 {
        if self.LR_save() == NULL { 0 } else if self.info(self.LR_save()) >= R_CODE { -1 } else { 1 }
    }

    /// §1316
    pub fn init_math(&mut self) {
        self.get_token();
        if self.cur_cmd == MATH_SHIFT && self.mode() > 0 {
            let (mut j, mut w, x) = (NULL, -(MAX_DIMEN as i64), 0);
            let _ = x;
            let x;
            if self.head() == self.tail() {
                self.pop_nest();
                x = self.lr_dir_before_display();
            } else {
                self.line_break(true);
                let mut p;
                if self.eTeX_ex() {
                    j = if self.right_skip() == ZERO_GLUE { self.new_kern(0) } else { self.new_param_glue(RIGHT_SKIP_CODE) };
                    p = if self.left_skip() == ZERO_GLUE { self.new_kern(0) } else { self.new_param_glue(LEFT_SKIP_CODE) };
                    self.set_link(p, j);
                    j = self.new_null_box();
                    self.set_width(j, self.width(self.just_box)); self.set_shift_amount(j, self.shift_amount(self.just_box));
                    self.set_list_ptr(j, p); self.set_glue_order(j, self.glue_order(self.just_box));
                    self.set_glue_sign(j, self.glue_sign(self.just_box)); self.set_glue_set(j, self.glue_set(self.just_box));
                }
                let mut v = self.shift_amount(self.just_box) as i64;
                x = self.lr_dir_before_display();
                if x >= 0 {
                    p = self.list_ptr(self.just_box); self.set_link(TEMP_HEAD, NULL);
                } else {
                    v = -v - self.width(self.just_box) as i64;
                    p = self.new_math(0, BEGIN_L_CODE); self.set_link(TEMP_HEAD, p);
                    let e = self.new_math(0, END_L_CODE);
                    self.just_copy(self.list_ptr(self.just_box), p, e);
                    self.cur_dir = RIGHT_TO_LEFT;
                }
                v += 2 * self.quad(self.cur_font()) as i64;
                if self.TeXXeT_en() { self.put_LR(BEFORE); }
                'done: {
                    while p != NULL {
                        let (mut d, mut found); found = false;
                        loop {
                            if self.is_char_node(p) {
                                let f = self.font(p);
                                d = self.char_width(f, self.char_info(f, self.character(p)));
                                found = true; break;
                            }
                            match self.ty(p) {
                                HLIST_NODE | VLIST_NODE | RULE_NODE => { d = self.width(p); found = true; }
                                LIGATURE_NODE => {
                                    self.mem[LIG_TRICK] = self.mem[self.lig_char(p)];
                                    self.set_link(LIG_TRICK, self.link(p)); p = LIG_TRICK; continue;
                                }
                                MARGIN_KERN_NODE | KERN_NODE => d = self.width(p),
                                MATH_NODE => {
                                    d = self.width(p);
                                    if self.TeXXeT_en() {
                                        if self.end_LR(p) {
                                            if self.info(self.LR_ptr) == self.end_LR_type(p) { self.pop_LR(); }
                                            else if self.subtype(p) > L_CODE { w = MAX_DIMEN as i64; break 'done; }
                                        } else {
                                            self.push_LR(p);
                                            if self.LR_dir(p) != self.cur_dir { self.just_reverse(p); p = TEMP_HEAD; }
                                        }
                                    } else if self.subtype(p) >= L_CODE { w = MAX_DIMEN as i64; break 'done; }
                                }
                                EDGE_NODE => { d = self.width(p); self.cur_dir = self.subtype(p); }
                                GLUE_NODE => {
                                    let q = self.glue_ptr(p); d = self.width(q);
                                    if self.glue_sign(self.just_box) == STRETCHING {
                                        if self.glue_order(self.just_box) == self.stretch_order(q) && self.stretch(q) != 0 { v = MAX_DIMEN as i64; }
                                    } else if self.glue_sign(self.just_box) == SHRINKING {
                                        if self.glue_order(self.just_box) == self.shrink_order(q) && self.shrink(q) != 0 { v = MAX_DIMEN as i64; }
                                    }
                                    if self.subtype(p) >= A_LEADERS { found = true; }
                                }
                                WHATSIT_NODE => d = if self.subtype(p) == PDF_REFXFORM_NODE || self.subtype(p) == PDF_REFXIMAGE_NODE { self.pdf_width(p) } else { 0 },
                                _ => d = 0,
                            }
                            break;
                        }
                        v = self.held(v);
                        if found {
                            if v < MAX_DIMEN as i64 { v = self.held(v + d as i64); w = v; } else { w = MAX_DIMEN as i64; break 'done; }
                        } else if v < MAX_DIMEN as i64 { v = self.held(v + d as i64); }
                        p = self.link(p);
                    }
                }
                if self.TeXXeT_en() {
                    while self.LR_ptr != NULL { self.pop_LR(); }
                    if self.LR_problems != 0 { w = MAX_DIMEN as i64; self.LR_problems = 0; }
                }
                self.cur_dir = LEFT_TO_RIGHT;
                self.flush_node_list(self.link(TEMP_HEAD));
            }
            let pg = self.prev_graf() as i64;
            let (l, s) = if self.par_shape_ptr() == NULL {
                let a = self.hang_after() as i64;
                if self.hang_indent() != 0 && ((a >= 0 && pg + 2 > a) || pg + 1 < -a) {
                    (self.hsize().wrapping_sub(abs(self.hang_indent())), if self.hang_indent() > 0 { self.hang_indent() } else { 0 })
                } else { (self.hsize(), 0) }
            } else {
                let n = self.info(self.par_shape_ptr());
                let p = self.par_shape_ptr() + 2 * if pg + 2 >= n as i64 { n } else { self.prev_graf() + 2 };
                (self.mem[p].sc(), self.mem[p - 1].sc())
            };
            self.push_math(MATH_SHIFT_GROUP); self.set_mode(MMODE);
            self.eq_word_define(INT_BASE + CUR_FAM_CODE, -1);
            let v = self.store32(w);
            self.eq_word_define(DIMEN_BASE + PRE_DISPLAY_SIZE_CODE, v);
            self.set_LR_box(j);
            if self.eTeX_ex() { self.eq_word_define(INT_BASE + PRE_DISPLAY_DIRECTION_CODE, x); }
            self.eq_word_define(DIMEN_BASE + DISPLAY_WIDTH_CODE, l);
            self.eq_word_define(DIMEN_BASE + DISPLAY_INDENT_CODE, s);
            if self.every_display() != NULL { self.begin_token_list(self.every_display(), EVERY_DISPLAY_TEXT); }
            if self.nest_ptr == 1 { self.build_page(); }
        } else {
            self.back_input(); self.mathbuild_go_into_ordinary_math();
        }
    }

    /// §1320
    pub fn start_eq_no(&mut self) {
        self.set_saved(0, self.cur_chr); self.save_ptr += 1; self.mathbuild_go_into_ordinary_math();
    }

    /// §1330
    fn mathbuild_treat_as_active(&mut self) {
        self.cur_cs = self.cur_chr + ACTIVE_BASE;
        self.cur_cmd = self.eq_type(self.cur_cs); self.cur_chr = self.equiv(self.cur_cs);
        self.x_token(); self.back_input();
    }

    /// §1329
    pub fn scan_math(&mut self, p: i32) {
        let mut c;
        'restart: loop {
            loop { self.get_x_token(); if self.cur_cmd != SPACER && self.cur_cmd != RELAX { break; } }
            loop {
                match self.cur_cmd {
                    LETTER | OTHER_CHAR | CHAR_GIVEN => {
                        c = self.math_code(self.cur_chr);
                        if c == 0o100000 { self.mathbuild_treat_as_active(); continue 'restart; }
                    }
                    CHAR_NUM => { self.scan_char_num(); self.cur_chr = self.cur_val; self.cur_cmd = CHAR_GIVEN; continue; }
                    MATH_CHAR_NUM => { self.scan_fifteen_bit_int(); c = self.cur_val; }
                    MATH_GIVEN => c = self.cur_chr,
                    DELIM_NUM => { self.scan_twenty_seven_bit_int(); c = self.cur_val / 0o10000; }
                    _ => {
                        self.back_input(); self.scan_left_brace();
                        self.set_saved(0, p); self.save_ptr += 1; self.push_math(MATH_GROUP);
                        return;
                    }
                }
                break 'restart;
            }
        }
        self.set_math_type(p, MATH_CHAR); self.set_character(p, c % 256);
        self.set_fam(p, if c >= VAR_CODE && self.fam_in_range() { self.cur_fam() } else { (c / 256) % 16 });
    }

    /// §1333
    pub fn set_math_char(&mut self, c: i32) {
        if c >= 0o100000 {
            self.mathbuild_treat_as_active();
        } else {
            let p = self.new_noad(); let n = self.nucleus(p);
            self.set_math_type(n, MATH_CHAR); self.set_character(n, c % 256); self.set_fam(n, (c / 256) % 16);
            if c >= VAR_CODE {
                if self.fam_in_range() { self.set_fam(n, self.cur_fam()); }
                self.set_ty(p, ORD_NOAD);
            } else { self.set_ty(p, ORD_NOAD + (c / 0o10000)); }
            self.set_link(self.tail(), p); self.set_tail(p);
        }
    }

    /// §1337
    pub fn math_limit_switch(&mut self) {
        if self.head() != self.tail() && self.ty(self.tail()) == OP_NOAD { self.set_subtype(self.tail(), self.cur_chr); return; }
        self.print_err_s(b"Limit controls must follow a math operator");
        self.help(&[b"I'm ignoring this misplaced \\limits or \\nolimits command."]);
        self.error();
    }

    /// §1338
    pub fn scan_delimiter(&mut self, p: i32, r: bool) {
        if r {
            self.scan_twenty_seven_bit_int();
        } else {
            loop { self.get_x_token(); if self.cur_cmd != SPACER && self.cur_cmd != RELAX { break; } }
            match self.cur_cmd {
                LETTER | OTHER_CHAR => self.cur_val = self.del_code(self.cur_chr),
                DELIM_NUM => self.scan_twenty_seven_bit_int(),
                _ => self.cur_val = -1,
            }
        }
        if self.cur_val < 0 {
            self.print_err_s(b"Missing delimiter (. inserted)");
            self.help(&[
                b"I was expecting to see something like `(' or `\\{' or",
                b"`\\}' here. If you typed, e.g., `{' instead of `\\{', you",
                b"should probably delete the `{' by typing `1' now, so that",
                b"braces don't get unbalanced. Otherwise just proceed.",
                b"Acceptable delimiters are characters whose \\delcode is",
                b"nonnegative, or you can use `\\delimiter <delimiter code>'.",
            ]);
            self.back_error(); self.cur_val = 0;
        }
        self.set_small_fam(p, (self.cur_val / 0o4000000) % 16); self.set_small_char(p, (self.cur_val / 0o10000) % 256);
        self.set_large_fam(p, (self.cur_val / 256) % 16); self.set_large_char(p, self.cur_val % 256);
    }

    fn alloc_noad(&mut self, size: i32, ty: i32) -> i32 {
        let n = self.get_node(size); self.tail_append(n);
        let t = self.tail(); self.set_ty(t, ty); self.set_subtype(t, NORMAL);
        for f in [self.nucleus(t), self.subscr(t), self.supscr(t)] { self.mem[f] = self.empty_field; }
        t
    }

    /// §1341
    pub fn math_radical(&mut self) {
        let t = self.alloc_noad(RADICAL_NOAD_SIZE, RADICAL_NOAD);
        self.scan_delimiter(self.left_delimiter(t), true);
        self.scan_math(self.nucleus(self.tail()));
    }

    /// §1343
    pub fn math_ac(&mut self) {
        if self.cur_cmd == ACCENT {
            self.print_err_s(b"Please use "); self.print_esc_s(b"mathaccent"); self.print_s(b" for accents in math mode");
            self.help(&[
                b"I'm changing \\accent to \\mathaccent here; wish me luck.",
                b"(Accents are not the same in formulas as they are in text.)",
            ]);
            self.error();
        }
        let t = self.alloc_noad(ACCENT_NOAD_SIZE, ACCENT_NOAD);
        let ac = self.accent_chr(t);
        self.set_math_type(ac, MATH_CHAR); self.scan_fifteen_bit_int();
        self.set_character(ac, self.cur_val % 256);
        self.set_fam(ac, if self.cur_val >= VAR_CODE && self.fam_in_range() { self.cur_fam() } else { (self.cur_val / 256) % 16 });
        self.scan_math(self.nucleus(self.tail()));
    }

    /// §1350
    pub fn append_choices(&mut self) {
        let n = self.new_choice(); self.tail_append(n);
        self.save_ptr += 1; self.set_saved(-1, 0);
        self.push_math(MATH_CHOICE_GROUP); self.scan_left_brace();
    }

    /// §1352
    pub fn build_choices(&mut self) {
        self.unsave();
        let p = self.fin_mlist(NULL);
        match self.saved(-1) {
            0 => self.set_display_mlist(self.tail(), p),
            1 => self.set_text_mlist(self.tail(), p),
            2 => self.set_script_mlist(self.tail(), p),
            3 => { self.set_script_script_mlist(self.tail(), p); self.save_ptr -= 1; return; }
            _ => {}
        }
        self.set_saved(-1, self.saved(-1) + 1);
        self.push_math(MATH_CHOICE_GROUP); self.scan_left_brace();
    }

    /// §1354
    pub fn sub_sup(&mut self) {
        let (mut t, mut p) = (EMPTY, NULL);
        if self.tail() != self.head() && self.scripts_allowed(self.tail()) {
            p = self.supscr(self.tail()) + self.cur_cmd - SUP_MARK;
            t = self.math_type(p);
        }
        if p == NULL || t != EMPTY {
            let n = self.new_noad(); self.tail_append(n);
            p = self.supscr(self.tail()) + self.cur_cmd - SUP_MARK;
            if t != EMPTY {
                if self.cur_cmd == SUP_MARK {
                    self.print_err_s(b"Double superscript"); self.help(&[b"I treat `x^1^2' essentially like `x^1{}^2'."]);
                } else {
                    self.print_err_s(b"Double subscript"); self.help(&[b"I treat `x_1_2' essentially like `x_1{}_2'."]);
                }
                self.error();
            }
        }
        self.scan_math(p);
    }

    /// §1359
    pub fn math_fraction(&mut self) {
        let c = self.cur_chr;
        if self.incompleat_noad() != NULL {
            if c >= DELIMITED_CODE { self.scan_delimiter(GARBAGE, false); self.scan_delimiter(GARBAGE, false); }
            if c % DELIMITED_CODE == ABOVE_CODE { self.scan_normal_dimen(); }
            self.print_err_s(b"Ambiguous; you need another { and }");
            self.help(&[
                b"I'm ignoring this fraction specification, since I don't",
                b"know whether a construction like `x \\over y \\over z'",
                b"means `{x \\over y} \\over z' or `x \\over {y \\over z}'.",
            ]);
            self.error();
        } else {
            let f = self.get_node(FRACTION_NOAD_SIZE);
            self.set_incompleat_noad(f); self.set_ty(f, FRACTION_NOAD); self.set_subtype(f, NORMAL);
            let n = self.numerator(f); self.set_math_type(n, SUB_MLIST); self.set_info(n, self.link(self.head()));
            let d = self.denominator(f); self.mem[d] = self.empty_field;
            let nd = self.null_delimiter;
            let (ld, rd) = (self.left_delimiter(f), self.right_delimiter(f));
            self.mem[ld].set_qqqq(nd); self.mem[rd].set_qqqq(nd);
            self.set_link(self.head(), NULL); self.set_tail(self.head());
            if c >= DELIMITED_CODE { self.scan_delimiter(ld, false); self.scan_delimiter(rd, false); }
            match c % DELIMITED_CODE {
                ABOVE_CODE => { self.scan_normal_dimen(); self.set_thickness(f, self.cur_val); }
                OVER_CODE => self.set_thickness(f, DEFAULT_CODE),
                ATOP_CODE => self.set_thickness(f, 0),
                _ => {}
            }
        }
    }

    /// §1362
    pub fn fin_mlist(&mut self, p: i32) -> i32 {
        let f = self.incompleat_noad();
        let q = if f != NULL {
            let d = self.denominator(f); self.set_math_type(d, SUB_MLIST); self.set_info(d, self.link(self.head()));
            if p == NULL { f } else {
                let q = self.info(self.numerator(f));
                if self.ty(q) != LEFT_NOAD || self.delim_ptr() == NULL { self.confusion(b"right"); }
                self.set_info(self.numerator(f), self.link(self.delim_ptr()));
                self.set_link(self.delim_ptr(), f); self.set_link(f, p);
                q
            }
        } else { self.set_link(self.tail(), p); self.link(self.head()) };
        self.pop_nest();
        q
    }

    /// §1369
    pub fn math_left_right(&mut self) {
        let t = self.cur_chr;
        if t != LEFT_NOAD && self.cur_group != MATH_LEFT_GROUP {
            if self.cur_group == MATH_SHIFT_GROUP {
                self.scan_delimiter(GARBAGE, false); self.print_err_s(b"Extra ");
                if t == MIDDLE_NOAD {
                    self.print_esc_s(b"middle"); self.help(&[b"I'm ignoring a \\middle that had no matching \\left."]);
                } else {
                    self.print_esc_s(b"right"); self.help(&[b"I'm ignoring a \\right that had no matching \\left."]);
                }
                self.error();
            } else { self.off_save(); }
        } else {
            let p = self.new_noad(); self.set_ty(p, t);
            self.scan_delimiter(self.delimiter(p), false);
            if t == MIDDLE_NOAD { self.set_ty(p, RIGHT_NOAD); self.set_subtype(p, MIDDLE_NOAD); }
            let q = if t == LEFT_NOAD { p } else { let q = self.fin_mlist(p); self.unsave(); q };
            if t != RIGHT_NOAD {
                self.push_math(MATH_LEFT_GROUP); self.set_link(self.head(), q); self.set_tail(p); self.set_delim_ptr(p);
            } else {
                let n = self.new_noad(); self.tail_append(n); self.set_ty(self.tail(), INNER_NOAD);
                let n = self.nucleus(self.tail()); self.set_math_type(n, SUB_MLIST); self.set_info(n, q);
            }
        }
    }

    /// §1373
    fn mathbuild_math_fonts_missing(&mut self) -> bool {
        if [TEXT_SIZE, SCRIPT_SIZE, SCRIPT_SCRIPT_SIZE].iter().any(|&s| self.font_params[self.fam_fnt(2 + s)] < TOTAL_MATHSY_PARAMS) {
            self.print_err_s(b"Math formula deleted: Insufficient symbol fonts");
            self.help(&[
                b"Sorry, but I can't typeset math unless \\textfont 2",
                b"and \\scriptfont 2 and \\scriptscriptfont 2 have all",
                b"the \\fontdimen values needed in math symbol fonts.",
            ]);
            self.error(); self.flush_math(); true
        } else if [TEXT_SIZE, SCRIPT_SIZE, SCRIPT_SCRIPT_SIZE].iter().any(|&s| self.font_params[self.fam_fnt(3 + s)] < TOTAL_MATHEX_PARAMS) {
            self.print_err_s(b"Math formula deleted: Insufficient extension fonts");
            self.help(&[
                b"Sorry, but I can't typeset math unless \\textfont 3",
                b"and \\scriptfont 3 and \\scriptscriptfont 3 have all",
                b"the \\fontdimen values needed in math extension fonts.",
            ]);
            self.error(); self.flush_math(); true
        } else { false }
    }

    /// §1375
    fn mathbuild_check_second_dollar(&mut self) {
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

    /// §1372
    pub fn after_math(&mut self) {
        let mut j = if self.mode() == MMODE { self.LR_box() } else { NULL };
        let mut danger = self.mathbuild_math_fonts_missing();
        let (mut m, mut l, mut p) = (self.mode(), false, self.fin_mlist(NULL));
        let a = if self.mode() == -m {
            self.mathbuild_check_second_dollar();
            (self.cur_mlist, self.cur_style, self.mlist_penalties) = (p, TEXT_STYLE, false);
            self.mlist_to_hlist();
            let a = self.hpack_natural(self.link(TEMP_HEAD));
            self.set_box_lr(a, DLIST); self.unsave(); self.save_ptr -= 1;
            if self.saved(0) == 1 { l = true; }
            if self.mode() == MMODE { j = self.LR_box(); }
            danger = self.mathbuild_math_fonts_missing();
            m = self.mode(); p = self.fin_mlist(NULL);
            a
        } else { NULL };
        if m < 0 {
            let n = self.new_math(self.math_surround(), BEFORE); self.tail_append(n);
            (self.cur_mlist, self.cur_style, self.mlist_penalties) = (p, TEXT_STYLE, self.mode() > 0);
            self.mlist_to_hlist();
            self.set_link(self.tail(), self.link(TEMP_HEAD));
            while self.link(self.tail()) != NULL { self.set_tail(self.link(self.tail())); }
            let n = self.new_math(self.math_surround(), AFTER); self.tail_append(n);
            self.set_space_factor(1000); self.unsave();
        } else {
            if a == NULL { self.mathbuild_check_second_dollar(); }
            (self.cur_mlist, self.cur_style, self.mlist_penalties) = (p, DISPLAY_STYLE, false);
            self.mlist_to_hlist();
            p = self.link(TEMP_HEAD);
            (self.adjust_tail, self.pre_adjust_tail) = (ADJUST_HEAD, PRE_ADJUST_HEAD);
            let mut b = self.hpack_natural(p);
            p = self.list_ptr(b);
            let (t, pre_t) = (self.adjust_tail, self.pre_adjust_tail);
            (self.adjust_tail, self.pre_adjust_tail) = (NULL, NULL);
            let (mut w, z) = (self.width(b) as i64, self.display_width() as i64);
            let mut s = self.display_indent() as i64;
            if self.pre_display_direction() < 0 { s = -s - z; }
            let (mut e, q) = if a == NULL || danger { (0, 0) } else { let e = self.width(a) as i64; (e, e + self.math_quad(TEXT_SIZE) as i64) };
            if self.held(w + q) > z {
                if e != 0 && (self.held(w - self.total_shrink[NORMAL] + q) <= z || self.total_shrink[FIL] != 0 || self.total_shrink[FILL] != 0 || self.total_shrink[FILLL] != 0) {
                    self.free_node(b, BOX_NODE_SIZE); b = self.hpack_wide(p, self.held(z - q), EXACTLY);
                } else {
                    e = 0;
                    if w > z { self.free_node(b, BOX_NODE_SIZE); b = self.hpack_wide(p, z, EXACTLY); }
                }
                w = self.width(b) as i64;
            }
            self.set_box_lr(b, DLIST);
            let mut d = mathbuild_half(self.held(z - w));
            if e > 0 && d < self.held(2 * e) {
                d = mathbuild_half(self.held(z - w - e));
                if p != NULL && !self.is_char_node(p) && self.ty(p) == GLUE_NODE { d = 0; }
            }
            let n = self.new_penalty(self.pre_display_penalty()); self.tail_append(n);
            let (g1, mut g2) = if self.held(d + s) <= self.pre_display_size() as i64 || l {
                (ABOVE_DISPLAY_SKIP_CODE, BELOW_DISPLAY_SKIP_CODE)
            } else { (ABOVE_DISPLAY_SHORT_SKIP_CODE, BELOW_DISPLAY_SHORT_SKIP_CODE) };
            if l && e == 0 {
                self.app_display(j, a, 0);
                let n = self.new_penalty(INF_PENALTY); self.tail_append(n);
            } else { let n = self.new_param_glue(g1); self.tail_append(n); }
            if e != 0 {
                let v = self.store32(z - w - e - d); let r = self.new_kern(v);
                if l { self.set_link(a, r); self.set_link(r, b); b = a; d = 0; }
                else { self.set_link(b, r); self.set_link(r, a); }
                b = self.hpack_natural(b);
            }
            let v = self.store32(d); self.app_display(j, b, v);
            if a != NULL && e == 0 && !l {
                let n = self.new_penalty(INF_PENALTY); self.tail_append(n);
                let v = self.store32(z - self.width(a) as i64); self.app_display(j, a, v);
                g2 = 0;
            }
            if t != ADJUST_HEAD { self.set_link(self.tail(), self.link(ADJUST_HEAD)); self.set_tail(t); }
            if pre_t != PRE_ADJUST_HEAD { self.set_link(self.tail(), self.link(PRE_ADJUST_HEAD)); self.set_tail(pre_t); }
            let n = self.new_penalty(self.post_display_penalty()); self.tail_append(n);
            if g2 > 0 { let n = self.new_param_glue(g2); self.tail_append(n); }
            self.flush_node_list(j); self.resume_after_display();
        }
    }

    /// §1378
    pub fn resume_after_display(&mut self) {
        if self.cur_group != MATH_SHIFT_GROUP { self.confusion(b"display"); }
        self.unsave();
        self.set_prev_graf(self.prev_graf().wrapping_add(3));
        self.push_nest(); self.set_mode(HMODE); self.set_space_factor(1000);
        self.set_cur_lang(); self.set_clang(self.cur_lang);
        let (lh, rh) = (self.left_hyphen_min(), self.right_hyphen_min());
        let g = (self.norm_min(lh) * 0o100 + self.norm_min(rh)) * 0o200000 + self.cur_lang;
        self.set_prev_graf(g);
        self.get_x_token();
        if self.cur_cmd != SPACER { self.back_input(); }
        if self.nest_ptr == 1 { self.build_page(); }
    }
}
