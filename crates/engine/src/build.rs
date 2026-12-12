//! §1233-1313 Part 47: building boxes and lists.
#![forbid(unsafe_code)]
#![deny(unreachable_patterns, unused_variables)]
#![allow(non_snake_case, unused_mut, unused_imports)]

use crate::access::*;
use crate::consts::*;
use crate::host::*;
use crate::raw::*;
use crate::state::*;

impl Tex {
    /// §1238
    pub fn append_glue(&mut self) {
        let s = self.cur_chr;
        match s {
            FIL_CODE => self.cur_val = FIL_GLUE,
            FILL_CODE => self.cur_val = FILL_GLUE,
            SS_CODE => self.cur_val = SS_GLUE,
            FIL_NEG_CODE => self.cur_val = FIL_NEG_GLUE,
            SKIP_CODE => self.scan_glue(GLUE_VAL),
            MSKIP_CODE => self.scan_glue(MU_VAL),
            _ => {}
        }
        let p = self.new_glue(self.cur_val);
        self.tail_append(p);
        if s >= SKIP_CODE {
            self.set_glue_ref_count(self.cur_val, self.glue_ref_count(self.cur_val) - 1);
            if s > SKIP_CODE { self.set_subtype(self.tail(), MU_GLUE); }
        }
    }

    /// §1239
    pub fn append_kern(&mut self) {
        let s = self.cur_chr;
        self.scan_dimen(s == MU_GLUE, false, false);
        let p = self.new_kern(self.cur_val);
        self.tail_append(p);
        self.set_subtype(self.tail(), s);
    }

    /// §1242
    #[cold]
    pub fn off_save(&mut self) {
        if self.cur_group == BOTTOM_LEVEL {
            self.print_err_s(b"Extra ");
            self.print_cmd_chr(self.cur_cmd, self.cur_chr);
            self.help(&[b"Things are pretty mixed up, but I think the worst is over."]);
            self.error();
        } else {
            self.back_input();
            self.print_err_s(b"Missing ");
            let p = match self.cur_group {
                SEMI_SIMPLE_GROUP => { self.print_esc_s(b"endgroup"); self.tok_one(CS_TOKEN_FLAG + FROZEN_END_GROUP) }
                MATH_SHIFT_GROUP => { self.print_char(b'$' as i32); self.tok_one(MATH_SHIFT_TOKEN + b'$' as i32) }
                MATH_LEFT_GROUP => {
                    self.print_esc_s(b"right.");
                    self.tok_two(CS_TOKEN_FLAG + FROZEN_RIGHT, OTHER_TOKEN + b'.' as i32)
                }
                _ => { self.print_char(b'}' as i32); self.tok_one(RIGHT_BRACE_TOKEN + b'}' as i32) }
            };
            self.print_s(b" inserted");
            self.ins_list(p);
            self.help(&[
                b"I've inserted something that you may have forgotten.",
                b"(See the <inserted text> above.)",
                b"With luck, this will get me unwedged. But if you",
                b"really didn't forget anything, try typing `2' now; then",
                b"my insertion and my current dilemma will both disappear.",
            ]);
            self.error();
        }
    }

    fn build_insert_par_token(&mut self) {
        self.back_input();
        self.cur_tok = self.par_token;
        self.back_input();
        self.set_token_type(INSERTED);
    }

    /// §1246
    pub fn handle_right_brace(&mut self) {
        match self.cur_group {
            SIMPLE_GROUP => self.unsave(),
            BOTTOM_LEVEL => {
                self.print_err_s(b"Too many }'s");
                self.help(&[
                    b"You've closed more groups than you opened.",
                    b"Such booboos are generally harmless, so keep going.",
                ]);
                self.error();
            }
            SEMI_SIMPLE_GROUP | MATH_SHIFT_GROUP | MATH_LEFT_GROUP => self.extra_right_brace(),
            HBOX_GROUP => self.package(0),
            ADJUSTED_HBOX_GROUP => {
                self.adjust_tail = ADJUST_HEAD;
                self.pre_adjust_tail = PRE_ADJUST_HEAD;
                self.package(0);
            }
            VBOX_GROUP | VTOP_GROUP => {
                if self.partoken_context() > 0 && self.mode() == HMODE {
                    self.build_insert_par_token();
                } else {
                    let c = if self.cur_group == VTOP_GROUP { VTOP_CODE } else { 0 };
                    self.end_graf();
                    self.package(c);
                }
            }
            // §1278
            INSERT_GROUP => {
                if self.partoken_context() > 1 && self.mode() == HMODE {
                    self.build_insert_par_token();
                } else {
                    self.end_graf();
                    let q = self.split_top_skip();
                    self.add_glue_ref(q);
                    let (d, f) = (self.split_max_depth(), self.floating_penalty());
                    self.unsave();
                    self.save_ptr -= 2;
                    let p = self.vpack_natural(self.link(self.head()));
                    self.pop_nest();
                    if self.saved(0) < 255 {
                        let g = self.get_node(INS_NODE_SIZE);
                        self.tail_append(g);
                        self.set_ty(self.tail(), INS_NODE);
                        self.set_subtype(self.tail(), self.saved(0));
                        let v = self.add32(self.height(p), self.depth(p));
                        self.set_height(self.tail(), v);
                        self.set_ins_ptr(self.tail(), self.list_ptr(p));
                        self.set_split_top_ptr(self.tail(), q);
                        self.set_depth(self.tail(), d);
                        self.set_float_cost(self.tail(), f);
                    } else {
                        let g = self.get_node(SMALL_NODE_SIZE);
                        self.tail_append(g);
                        self.set_ty(self.tail(), ADJUST_NODE);
                        self.set_adjust_pre(self.tail(), self.saved(1));
                        self.set_adjust_ptr(self.tail(), self.list_ptr(p));
                        self.delete_glue_ref(q);
                    }
                    self.free_node(p, BOX_NODE_SIZE);
                    if self.nest_ptr == 0 { self.build_page(); }
                }
            }
            // §1203
            OUTPUT_GROUP => {
                if self.partoken_context() > 1 && self.mode() == HMODE {
                    self.build_insert_par_token();
                } else {
                    while self.at_list_end() && self.token_type() == BACKED_UP { self.end_token_list(); }
                    if !self.at_list_end() || self.token_type() != OUTPUT_TEXT {
                        self.print_err_s(b"Unbalanced output routine");
                        self.help(&[
                            b"Your sneaky output routine has problematic {'s and/or }'s.",
                            b"I can't handle that very well; good luck.",
                        ]);
                        self.error();
                        loop {
                            self.get_token();
                            if self.at_list_end() { break; }
                        }
                    }
                    self.output_can_end = true;
                    self.end_token_list();
                    self.output_can_end = false;
                    self.end_graf();
                    self.unsave();
                    self.output_active = false;
                    self.insert_penalties = 0;
                    if self.box_reg(255) != NULL {
                        self.print_err_s(b"Output routine didn't use all of ");
                        self.print_esc_s(b"box");
                        self.print_int(255);
                        self.help(&[
                            b"Your \\output commands should empty \\box255,",
                            b"e.g., by saying `\\shipout\\box255'.",
                            b"Proceed; I'll discard its present contents.",
                        ]);
                        self.box_error(255);
                    }
                    if self.tail() != self.head() {
                        self.set_link(self.page_tail, self.link(self.head()));
                        self.page_tail = self.tail();
                    }
                    if self.link(PAGE_HEAD) != NULL {
                        if self.link(CONTRIB_HEAD) == NULL { self.set_contrib_tail(self.page_tail); }
                        self.set_link(self.page_tail, self.link(CONTRIB_HEAD));
                        self.set_link(CONTRIB_HEAD, self.link(PAGE_HEAD));
                        self.set_link(PAGE_HEAD, NULL);
                        self.page_tail = PAGE_HEAD;
                    }
                    self.flush_node_list(self.page_disc());
                    self.set_page_disc(NULL);
                    self.pop_nest();
                    self.build_page();
                }
            }
            DISC_GROUP => self.build_discretionary(),
            ALIGN_GROUP => {
                self.back_input();
                self.cur_tok = CS_TOKEN_FLAG + FROZEN_CR;
                self.print_err_s(b"Missing ");
                self.print_esc_s(b"cr");
                self.print_s(b" inserted");
                self.help(&[b"I'm guessing that you meant to end an alignment here."]);
                self.ins_error();
            }
            NO_ALIGN_GROUP => {
                if self.partoken_context() > 1 && self.mode() == HMODE {
                    self.build_insert_par_token();
                } else {
                    self.end_graf();
                    self.unsave();
                    self.align_peek();
                }
            }
            VCENTER_GROUP => {
                if self.partoken_context() > 0 && self.mode() == HMODE {
                    self.build_insert_par_token();
                } else {
                    self.end_graf();
                    self.unsave();
                    self.save_ptr -= 2;
                    let p = self.vpack(self.link(self.head()), self.saved(1), self.saved(0));
                    self.pop_nest();
                    let n = self.new_noad();
                    self.tail_append(n);
                    self.set_ty(self.tail(), VCENTER_NOAD);
                    self.set_math_type(self.nucleus(self.tail()), SUB_BOX);
                    self.set_info(self.nucleus(self.tail()), p);
                }
            }
            MATH_CHOICE_GROUP => self.build_choices(),
            MATH_GROUP => {
                self.unsave();
                self.save_ptr -= 1;
                self.set_math_type(self.saved(0), SUB_MLIST);
                let p = self.fin_mlist(NULL);
                self.set_info(self.saved(0), p);
                if p != NULL && self.link(p) == NULL {
                    if self.ty(p) == ORD_NOAD {
                        if self.math_type(self.subscr(p)) == EMPTY && self.math_type(self.supscr(p)) == EMPTY {
                            let (s, n) = (self.saved(0), self.nucleus(p));
                            self.mem[s] = self.mem[n];
                            self.free_node(p, NOAD_SIZE);
                        }
                    } else if self.ty(p) == ACCENT_NOAD
                        && self.saved(0) == self.nucleus(self.tail())
                        && self.ty(self.tail()) == ORD_NOAD
                    {
                        let mut q = self.head();
                        while self.link(q) != self.tail() { q = self.link(q); }
                        self.set_link(q, p);
                        self.free_node(self.tail(), NOAD_SIZE);
                        self.set_tail(p);
                    }
                }
            }
            _ => self.confusion(b"rightbrace"),
        }
    }

    /// §1247
    #[cold]
    pub fn extra_right_brace(&mut self) {
        self.print_err_s(b"Extra }, or forgotten ");
        match self.cur_group {
            SEMI_SIMPLE_GROUP => self.print_esc_s(b"endgroup"),
            MATH_SHIFT_GROUP => self.print_char(b'$' as i32),
            MATH_LEFT_GROUP => self.print_esc_s(b"right"),
            _ => {}
        }
        self.help(&[
            b"I've deleted a group-closing symbol because it seems to be",
            b"spurious, as in `$x}$'. But perhaps the } is legitimate and",
            b"you forgot something else, as in `\\hbox{$x}'. In such cases",
            b"the way to recover is to insert both the forgotten and the",
            b"deleted material, e.g., by typing `I$}'.",
        ]);
        self.error();
        self.align_state += 1;
    }

    /// §1248
    pub fn normal_paragraph(&mut self) {
        if self.looseness() != 0 { self.eq_word_define(INT_BASE + LOOSENESS_CODE, 0); }
        if self.hang_indent() != 0 { self.eq_word_define(DIMEN_BASE + HANG_INDENT_CODE, 0); }
        if self.hang_after() != 1 { self.eq_word_define(INT_BASE + HANG_AFTER_CODE, 1); }
        if self.par_shape_ptr() != NULL { self.eq_define(PAR_SHAPE_LOC, SHAPE_REF, NULL); }
        if self.inter_line_penalties_ptr() != NULL { self.eq_define(INTER_LINE_PENALTIES_LOC, SHAPE_REF, NULL); }
    }

    /// §1253
    pub fn box_end(&mut self, box_context: i32) {
        if box_context < BOX_FLAG {
            if self.cur_box != NULL {
                self.set_shift_amount(self.cur_box, box_context);
                if abs(self.mode()) == VMODE {
                    if self.pre_adjust_tail != NULL {
                        if PRE_ADJUST_HEAD != self.pre_adjust_tail { self.append_list(PRE_ADJUST_HEAD, self.pre_adjust_tail); }
                        self.pre_adjust_tail = NULL;
                    }
                    self.append_to_vlist(self.cur_box);
                    if self.adjust_tail != NULL {
                        if ADJUST_HEAD != self.adjust_tail { self.append_list(ADJUST_HEAD, self.adjust_tail); }
                        self.adjust_tail = NULL;
                    }
                    if self.mode() > 0 { self.build_page(); }
                } else {
                    if abs(self.mode()) == HMODE {
                        self.set_space_factor(1000);
                    } else {
                        let p = self.new_noad();
                        self.set_math_type(self.nucleus(p), SUB_BOX);
                        self.set_info(self.nucleus(p), self.cur_box);
                        self.cur_box = p;
                    }
                    self.set_link(self.tail(), self.cur_box);
                    self.set_tail(self.cur_box);
                }
            }
        } else if box_context < SHIP_OUT_FLAG {
            let a = if box_context < GLOBAL_BOX_FLAG {
                self.cur_val = box_context - BOX_FLAG; 0
            } else {
                self.cur_val = box_context - GLOBAL_BOX_FLAG; 4
            };
            if self.cur_val < 256 { self.define(a, BOX_BASE + self.cur_val, BOX_REF, self.cur_box); }
            else { self.sa_def_box(a); }
        } else if self.cur_box != NULL {
            if box_context > SHIP_OUT_FLAG {
                loop {
                    self.get_x_token();
                    if self.cur_cmd != SPACER && self.cur_cmd != RELAX { break; }
                }
                if (self.cur_cmd == HSKIP && abs(self.mode()) != VMODE)
                    || (self.cur_cmd == VSKIP && abs(self.mode()) == VMODE)
                {
                    self.append_glue();
                    self.set_subtype(self.tail(), box_context - (LEADER_FLAG - A_LEADERS));
                    self.set_leader_ptr(self.tail(), self.cur_box);
                } else {
                    self.print_err_s(b"Leaders not followed by proper glue");
                    self.help(&[
                        b"You should say `\\leaders <box or rule><hskip or vskip>'.",
                        b"I found the <box or rule>, but there's no suitable",
                        b"<hskip or vskip>, so I'm ignoring these leaders.",
                    ]);
                    self.back_error();
                    self.flush_node_list(self.cur_box);
                }
            } else {
                self.ship_out(self.cur_box);
            }
        }
    }

    /// §450 `find_effective_tail_eTeX`
    fn build_find_effective_tail(&self) -> i32 {
        let mut tx = self.tail();
        if !self.is_char_node(tx) && self.ty(tx) == MATH_NODE && self.subtype(tx) == END_M_CODE {
            let mut r = self.head();
            let mut q;
            loop {
                q = r;
                r = self.link(q);
                if r == tx { break; }
            }
            tx = q;
        }
        tx
    }

    /// §1258 `fetch_effective_tail_eTeX(#)`. False if `tx` is inside a discretionary's replacement.
    fn build_fetch_effective_tail(&mut self, tx: i32) -> bool {
        let (mut q, mut p) = (self.head(), NULL);
        let (mut r, mut fm);
        loop {
            r = p; p = q; fm = false;
            if !self.is_char_node(q) {
                if self.ty(q) == DISC_NODE {
                    for _ in 1..=self.replace_count(q) { p = self.link(p); }
                    if p == tx { return false; }
                } else if self.ty(q) == MATH_NODE && self.subtype(q) == BEGIN_M_CODE {
                    fm = true;
                }
            }
            q = self.link(p);
            if q == tx { break; }
        }
        q = self.link(tx);
        self.set_link(p, q);
        self.set_link(tx, NULL);
        if q == NULL {
            if fm { self.confusion(b"tail1"); } else { self.set_tail(p); }
        } else if fm {
            self.set_tail(r);
            self.set_link(r, NULL);
            self.flush_node_list(p);
        }
        true
    }

    /// Fast path for `\setbox N=\copy N` when the old box would just be freed in place.
    fn box_copied_onto_itself(&mut self, box_context: i32) -> bool {
        if !(BOX_FLAG..SHIP_OUT_FLAG).contains(&box_context) || self.cur_val >= 256 || self.tracing_assigns() > 0 {
            return false;
        }
        let global = box_context >= GLOBAL_BOX_FLAG;
        let p = BOX_BASE + self.cur_val;
        if box_context - (if global { GLOBAL_BOX_FLAG } else { BOX_FLAG }) != self.cur_val { return false; }
        if global { self.set_eq_level(p, LEVEL_ONE); }
        else if self.eq_level(p) != self.cur_level { return false; }
        self.cur_box = self.box_reg(self.cur_val);
        true
    }

    /// §1257
    pub fn begin_box(&mut self, box_context: i32) {
        match self.cur_chr {
            BOX_CODE => {
                self.scan_register_num();
                self.cur_box = self.fetch_box();
                self.change_box(NULL);
            }
            COPY_CODE => {
                self.scan_register_num();
                let q = self.fetch_box();
                if q != NULL && self.box_copied_onto_itself(box_context) { return; }
                self.cur_box = self.copy_node_list(q);
            }
            LAST_BOX_CODE => {
                self.cur_box = NULL;
                if abs(self.mode()) == MMODE {
                    self.you_cant();
                    self.help(&[b"Sorry; this \\lastbox will be void."]);
                    self.error();
                } else if self.mode() == VMODE && self.head() == self.tail() {
                    self.you_cant();
                    self.help(&[
                        b"Sorry...I usually can't take things from the current page.",
                        b"This \\lastbox will therefore be void.",
                    ]);
                    self.error();
                } else {
                    let tx = self.build_find_effective_tail();
                    if !self.is_char_node(tx) && (self.ty(tx) == HLIST_NODE || self.ty(tx) == VLIST_NODE)
                        && self.build_fetch_effective_tail(tx)
                    {
                        self.cur_box = tx;
                        self.set_shift_amount(self.cur_box, 0);
                    }
                }
            }
            VSPLIT_CODE => {
                self.scan_register_num();
                let n = self.cur_val;
                if !self.scan_keyword(b"to") {
                    self.print_err_s(b"Missing `to' inserted");
                    self.help(&[
                        b"I'm working on `\\vsplit<box number> to <dimen>';",
                        b"will look for the <dimen> next.",
                    ]);
                    self.error();
                }
                self.scan_normal_dimen();
                self.cur_box = self.vsplit(n, self.cur_val);
            }
            _ => {
                let mut k = self.cur_chr - VTOP_CODE;
                self.set_saved(0, box_context);
                if k == HMODE {
                    let grp = if box_context < BOX_FLAG && abs(self.mode()) == VMODE { ADJUSTED_HBOX_GROUP } else { HBOX_GROUP };
                    self.scan_spec(grp, true);
                } else {
                    if k == VMODE { self.scan_spec(VBOX_GROUP, true); }
                    else { self.scan_spec(VTOP_GROUP, true); k = VMODE; }
                    self.normal_paragraph();
                }
                self.push_nest();
                self.set_mode(-k);
                if k == VMODE {
                    self.set_prev_depth(self.pdf_ignored_dimen());
                    if self.every_vbox() != NULL { self.begin_token_list(self.every_vbox(), EVERY_VBOX_TEXT); }
                } else {
                    self.set_space_factor(1000);
                    if self.every_hbox() != NULL { self.begin_token_list(self.every_hbox(), EVERY_HBOX_TEXT); }
                }
                return;
            }
        }
        self.box_end(box_context);
    }

    /// §1262
    pub fn scan_box(&mut self, box_context: i32) {
        loop {
            self.get_x_token();
            if self.cur_cmd != SPACER && self.cur_cmd != RELAX { break; }
        }
        if self.cur_cmd == MAKE_BOX {
            self.begin_box(box_context);
        } else if box_context >= LEADER_FLAG && (self.cur_cmd == HRULE || self.cur_cmd == VRULE) {
            self.cur_box = self.scan_rule_spec();
            self.box_end(box_context);
        } else {
            self.print_err_s(b"A <box> was supposed to be here");
            self.help(&[
                b"I was expecting to see \\hbox or \\vbox or \\copy or \\box or",
                b"something like that. So you might find something missing in",
                b"your output. But keep trying; you can fix this later.",
            ]);
            self.back_error();
        }
    }

    /// §1264
    pub fn package(&mut self, c: i32) {
        let d = self.box_max_depth();
        self.unsave();
        self.save_ptr -= 3;
        if self.mode() == -HMODE {
            self.cur_box = self.hpack(self.link(self.head()), self.saved(2), self.saved(1));
        } else {
            self.cur_box = self.vpackage(self.link(self.head()), self.saved(2), self.saved(1), d);
            if c == VTOP_CODE {
                let p = self.list_ptr(self.cur_box);
                let h = if p != NULL && self.ty(p) <= RULE_NODE { self.height(p) } else { 0 };
                let v = self.store32(self.depth(self.cur_box) as i64 - h as i64 + self.height(self.cur_box) as i64);
                self.set_depth(self.cur_box, v);
                self.set_height(self.cur_box, h);
            }
        }
        self.pop_nest();
        self.box_end(self.saved(0));
    }

    /// §1269
    pub fn norm_min(&mut self, h: i32) -> i32 {
        if h <= 0 { 1 } else if h >= 63 { 63 } else { h }
    }

    /// §1269
    pub fn new_graf(&mut self, indented: bool) {
        self.set_prev_graf(0);
        if self.mode() == VMODE || self.head() != self.tail() {
            let p = self.new_param_glue(PAR_SKIP_CODE);
            self.tail_append(p);
        }
        self.push_nest();
        self.set_mode(HMODE);
        self.set_space_factor(1000);
        self.set_cur_lang();
        self.set_clang(self.cur_lang);
        let l = self.norm_min(self.left_hyphen_min());
        let r = self.norm_min(self.right_hyphen_min());
        self.set_prev_graf((l * 0o100 + r) * 0o200000 + self.cur_lang);
        if indented {
            let p = self.new_null_box();
            self.set_tail(p);
            self.set_link(self.head(), p);
            self.set_width(p, self.par_indent());
        }
        if self.every_par() != NULL { self.begin_token_list(self.every_par(), EVERY_PAR_TEXT); }
        if self.nest_ptr == 1 { self.build_page(); }
    }

    /// §1271
    pub fn indent_in_hmode(&mut self) {
        if self.cur_chr > 0 {
            let mut p = self.new_null_box();
            self.set_width(p, self.par_indent());
            if abs(self.mode()) == HMODE {
                self.set_space_factor(1000);
            } else {
                let q = self.new_noad();
                self.set_math_type(self.nucleus(q), SUB_BOX);
                self.set_info(self.nucleus(q), p);
                p = q;
            }
            self.tail_append(p);
        }
    }

    /// §1273
    pub fn head_for_vmode(&mut self) {
        if self.mode() < 0 {
            if self.cur_cmd != HRULE {
                self.off_save();
            } else {
                self.print_err_s(b"You can't use `");
                self.print_esc_s(b"hrule");
                self.print_s(b"' here except with leaders");
                self.help(&[
                    b"To put a horizontal rule in an hbox or an alignment,",
                    b"you should use \\leaders or \\hrulefill (see The TeXbook).",
                ]);
                self.error();
            }
        } else {
            self.build_insert_par_token();
        }
    }

    /// §1274
    pub fn end_graf(&mut self) {
        if self.mode() == HMODE {
            if self.head() == self.tail() { self.pop_nest(); } else { self.line_break(false); }
            if self.LR_save() != NULL {
                self.mem_flush_list(self.LR_save());
                self.set_LR_save(NULL);
            }
            self.normal_paragraph();
            self.error_count = 0;
        }
    }

    /// §1277
    pub fn begin_insert_or_adjust(&mut self) {
        if self.cur_cmd == VADJUST {
            self.cur_val = 255;
        } else {
            self.scan_eight_bit_int();
            if self.cur_val == 255 {
                self.print_err_s(b"You can't ");
                self.print_esc_s(b"insert");
                self.print_int(255);
                self.help(&[b"I'm changing to \\insert0; box 255 is special."]);
                self.error();
                self.cur_val = 0;
            }
        }
        self.set_saved(0, self.cur_val);
        let pre = i32::from(self.cur_cmd == VADJUST && self.scan_keyword(b"pre"));
        self.set_saved(1, pre);
        self.save_ptr += 2;
        self.new_save_level(INSERT_GROUP);
        self.scan_left_brace();
        self.normal_paragraph();
        self.push_nest();
        self.set_mode(-VMODE);
        self.set_prev_depth(self.pdf_ignored_dimen());
    }

    /// §1279
    pub fn make_mark(&mut self) {
        let c = if self.cur_chr == 0 { 0 } else { self.scan_register_num(); self.cur_val };
        self.scan_toks(false, true);
        let p = self.get_node(SMALL_NODE_SIZE);
        self.set_mark_class(p, c);
        self.set_ty(p, MARK_NODE);
        self.set_subtype(p, 0);
        self.set_mark_ptr(p, self.def_ref);
        self.set_link(self.tail(), p);
        self.set_tail(p);
    }

    /// §1281
    pub fn append_penalty(&mut self) {
        self.scan_int();
        let p = self.new_penalty(self.cur_val);
        self.tail_append(p);
        if self.mode() == VMODE { self.build_page(); }
    }

    /// §1283
    pub fn delete_last(&mut self) {
        if self.mode() == VMODE && self.tail() == self.head() {
            if self.cur_chr != GLUE_NODE || self.last_glue != MAX_HALFWORD {
                self.you_cant();
                self.help(&[
                    b"Sorry...I usually can't take things from the current page.",
                    b"Try `I\\vskip-\\lastskip' instead.",
                ]);
                if self.cur_chr == KERN_NODE { self.set_help_line(0, b"Try `I\\kern-\\lastkern' instead."); }
                else if self.cur_chr != GLUE_NODE { self.set_help_line(0, b"Perhaps you can make the output routine do it."); }
                self.error();
            }
        } else {
            let tx = self.build_find_effective_tail();
            if !self.is_char_node(tx) && self.ty(tx) == self.cur_chr {
                if !self.build_fetch_effective_tail(tx) { return; }
                self.flush_node_list(tx);
            }
        }
    }

    /// §1288
    pub fn unpackage(&mut self) {
        'done: {
            if self.cur_chr > COPY_CODE {
                self.set_link(self.tail(), self.disc_ptr[self.cur_chr]);
                self.disc_ptr[self.cur_chr] = NULL;
                break 'done;
            }
            let c = self.cur_chr;
            self.scan_register_num();
            let p = self.fetch_box();
            if p == NULL { return; }
            if abs(self.mode()) == MMODE
                || (abs(self.mode()) == VMODE && self.ty(p) != VLIST_NODE)
                || (abs(self.mode()) == HMODE && self.ty(p) != HLIST_NODE)
            {
                self.print_err_s(b"Incompatible list can't be unboxed");
                self.help(&[
                    b"Sorry, Pandora. (You sneaky devil.)",
                    b"I refuse to unbox an \\hbox in vertical mode or vice versa.",
                    b"And I can't open any boxes in math mode.",
                ]);
                self.error();
                return;
            }
            if c == COPY_CODE {
                let q = self.copy_node_list(self.list_ptr(p));
                self.set_link(self.tail(), q);
            } else {
                self.set_link(self.tail(), self.list_ptr(p));
                self.change_box(NULL);
                self.free_node(p, BOX_NODE_SIZE);
            }
        }
        while self.link(self.tail()) != NULL {
            let r = self.link(self.tail());
            if !self.is_char_node(r) && self.ty(r) == MARGIN_KERN_NODE {
                self.set_link(self.tail(), self.link(r));
                self.free_avail(self.margin_char(r));
                self.free_node(r, MARGIN_KERN_NODE_SIZE);
            }
            self.set_tail(self.link(self.tail()));
        }
    }

    /// §1291
    pub fn append_italic_correction(&mut self) {
        if self.tail() != self.head() {
            let p = if self.is_char_node(self.tail()) {
                self.tail()
            } else if self.ty(self.tail()) == LIGATURE_NODE {
                self.lig_char(self.tail())
            } else {
                return;
            };
            let f = self.font(p);
            let k = self.new_kern(self.char_italic(f, self.char_info(f, self.character(p))));
            self.tail_append(k);
            self.set_subtype(self.tail(), EXPLICIT);
        }
    }

    /// §1295
    pub fn append_discretionary(&mut self) {
        let d = self.new_disc();
        self.tail_append(d);
        if self.cur_chr == 1 {
            let c = self.hyphen_char[self.cur_font()];
            if (0..256).contains(&c) {
                let pre_kern = self.get_auto_kern(self.cur_font(), NON_CHAR, c);
                let app_kern = self.get_auto_kern(self.cur_font(), c, NON_CHAR);
                let c_node = self.new_character(self.cur_font(), c);
                if pre_kern == NULL {
                    self.set_pre_break(self.tail(), c_node);
                } else {
                    self.set_pre_break(self.tail(), pre_kern);
                    self.set_link(pre_kern, c_node);
                }
                if app_kern != NULL { self.set_link(c_node, app_kern); }
            }
        } else {
            self.save_ptr += 1;
            self.set_saved(-1, 0);
            self.new_save_level(DISC_GROUP);
            self.scan_left_brace();
            self.push_nest();
            self.set_mode(-HMODE);
            self.set_space_factor(1000);
        }
    }

    /// §1297
    pub fn build_discretionary(&mut self) {
        self.unsave();
        let (mut q, mut p, mut n) = (self.head(), self.link(self.head()), 0);
        while p != NULL {
            if !self.is_char_node(p) && self.ty(p) > RULE_NODE && self.ty(p) != KERN_NODE && self.ty(p) != LIGATURE_NODE {
                self.print_err_s(b"Improper discretionary list");
                self.help(&[b"Discretionary lists must contain only boxes and kerns."]);
                self.error();
                self.begin_diagnostic();
                self.print_nl_s(b"The following discretionary sublist has been deleted:");
                self.show_box(p);
                self.end_diagnostic(true);
                self.flush_node_list(p);
                self.set_link(q, NULL);
                break;
            }
            q = p;
            p = self.link(q);
            n += 1;
        }
        p = self.link(self.head());
        self.pop_nest();
        match self.saved(-1) {
            0 => self.set_pre_break(self.tail(), p),
            1 => self.set_post_break(self.tail(), p),
            2 => {
                if n > 0 && abs(self.mode()) == MMODE {
                    self.print_err_s(b"Illegal math ");
                    self.print_esc_s(b"discretionary");
                    self.help(&[
                        b"Sorry: The third part of a discretionary break must be",
                        b"empty, in math formulas. I had to delete your third part.",
                    ]);
                    self.flush_node_list(p);
                    n = 0;
                    self.error();
                } else {
                    self.set_link(self.tail(), p);
                }
                if n <= WEB_MAX_QUARTERWORD {
                    self.set_replace_count(self.tail(), n);
                } else {
                    self.print_err_s(b"Discretionary list is too long");
                    self.help(&[
                        b"Wow---I never thought anybody would tweak me here.",
                        b"You can't seriously need such a huge discretionary list?",
                    ]);
                    self.error();
                }
                if n > 0 { self.set_tail(q); }
                self.save_ptr -= 1;
                return;
            }
            _ => {}
        }
        self.set_saved(-1, self.saved(-1) + 1);
        self.new_save_level(DISC_GROUP);
        self.scan_left_brace();
        self.push_nest();
        self.set_mode(-HMODE);
        self.set_space_factor(1000);
    }

    /// §1301
    pub fn make_accent(&mut self) {
        self.scan_char_num();
        let mut f = self.cur_font();
        let mut p = self.new_character(f, self.cur_val);
        if p != NULL {
            let x = self.x_height(f);
            let s = self.slant(f) as f64 / 65536.0;
            let a = self.char_width(f, self.char_info(f, self.character(p)));
            self.do_assignments();
            let mut q = NULL;
            f = self.cur_font();
            if self.cur_cmd == LETTER || self.cur_cmd == OTHER_CHAR || self.cur_cmd == CHAR_GIVEN {
                q = self.new_character(f, self.cur_chr);
            } else if self.cur_cmd == CHAR_NUM {
                self.scan_char_num();
                q = self.new_character(f, self.cur_val);
            } else {
                self.back_input();
            }
            if q != NULL {
                let t = self.slant(f) as f64 / 65536.0;
                let i = self.char_info(f, self.character(q));
                let w = self.char_width(f, i);
                let h = self.char_height(f, self.height_depth(i));
                if h != x {
                    p = self.hpack_natural(p);
                    let v = self.sub32(x, h);
                    self.set_shift_amount(p, v);
                }
                let delta = round(self.sub32(w, a) as f64 / 2.0 + h as f64 * t - x as f64 * s);
                let r = self.new_kern(delta);
                self.set_subtype(r, ACC_KERN);
                self.set_link(self.tail(), r);
                self.set_link(r, p);
                let v = self.store32(-(a as i64) - delta as i64);
                let k = self.new_kern(v);
                self.set_tail(k);
                self.set_subtype(k, ACC_KERN);
                self.set_link(p, k);
                p = q;
            }
            self.set_link(self.tail(), p);
            self.set_tail(p);
            self.set_space_factor(1000);
        }
    }

    /// §1305
    #[cold]
    pub fn align_error(&mut self) {
        if abs(self.align_state) > 2 {
            self.print_err_s(b"Misplaced ");
            self.print_cmd_chr(self.cur_cmd, self.cur_chr);
            if self.cur_tok == TAB_TOKEN + b'&' as i32 {
                self.help(&[
                    b"I can't figure out why you would want to use a tab mark",
                    b"here. If you just want an ampersand, the remedy is",
                    b"simple: Just type `I\\&' now. But if some right brace",
                    b"up above has ended a previous alignment prematurely,",
                    b"you're probably due for more error messages, and you",
                    b"might try typing `S' now just to see what is salvageable.",
                ]);
            } else {
                self.help(&[
                    b"I can't figure out why you would want to use a tab mark",
                    b"or \\cr or \\span just now. If something like a right brace",
                    b"up above has ended a previous alignment prematurely,",
                    b"you're probably due for more error messages, and you",
                    b"might try typing `S' now just to see what is salvageable.",
                ]);
            }
            self.error();
        } else {
            self.back_input();
            if self.align_state < 0 {
                self.print_err_s(b"Missing { inserted");
                self.align_state += 1;
                self.cur_tok = LEFT_BRACE_TOKEN + b'{' as i32;
            } else {
                self.print_err_s(b"Missing } inserted");
                self.align_state -= 1;
                self.cur_tok = RIGHT_BRACE_TOKEN + b'}' as i32;
            }
            self.help(&[
                b"I've put in what seems to be necessary to fix",
                b"the current column of the current alignment.",
                b"Try to go on, since this might almost work.",
            ]);
            self.ins_error();
        }
    }

    /// §1307
    #[cold]
    pub fn no_align_error(&mut self) {
        self.print_err_s(b"Misplaced ");
        self.print_esc_s(b"noalign");
        self.help(&[
            b"I expect to see \\noalign only after the \\cr of",
            b"an alignment. Proceed, and I'll ignore this case.",
        ]);
        self.error();
    }

    /// §1307
    #[cold]
    pub fn omit_error(&mut self) {
        self.print_err_s(b"Misplaced ");
        self.print_esc_s(b"omit");
        self.help(&[
            b"I expect to see \\omit only after tab marks or the \\cr of",
            b"an alignment. Proceed, and I'll ignore this case.",
        ]);
        self.error();
    }

    /// §1309
    pub fn do_endv(&mut self) {
        self.base_ptr = self.input_ptr;
        self.input_stack[self.base_ptr] = self.cur_input;
        let mut r = self.input_stack[self.base_ptr];
        while r.index_field != V_TEMPLATE && self.rec_at_list_end(r) {
            self.base_ptr -= 1;
            r = self.input_stack[self.base_ptr];
        }
        if r.index_field != V_TEMPLATE || !self.rec_at_list_end(r) {
            self.fatal_error(b"(interwoven alignment preambles are not allowed)");
        }
        if self.cur_group == ALIGN_GROUP {
            self.end_graf();
            if self.fin_col() { self.fin_row(); }
        } else {
            self.off_save();
        }
    }

    /// §1313
    #[cold]
    pub fn cs_error(&mut self) {
        self.print_err_s(b"Extra ");
        self.print_esc_s(b"endcsname");
        self.help(&[b"I'm ignoring this, since I wasn't doing a \\csname."]);
        self.error();
    }
}
