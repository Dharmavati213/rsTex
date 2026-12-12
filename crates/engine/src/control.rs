//! §1206-1232 Part 46: the chief executive (`main_control`).
#![forbid(unsafe_code)]
#![deny(unreachable_patterns, unused_variables)]
#![allow(non_snake_case, unused_mut, unused_imports)]

use crate::access::*;
use crate::consts::*;
use crate::host::*;
use crate::raw::*;
use crate::state::*;

#[derive(Clone, Copy)]
enum HStep { Move, Move1, Move2, Lookahead, LigLoop, LigLoop1, LigLoop2Matched, Wrapup }

impl Tex {
    /// §1207
    pub fn main_control(&mut self) {
        if self.every_job() != NULL && !self.v_image.ck.resumed {
            self.begin_token_list(self.every_job(), EVERY_JOB_TEXT);
        }
        let mut reswitch = self.pages_fetch_done();
        loop {
            if !reswitch {
                self.v_image.ck.at_big_switch = true;
                self.get_x_token();
                self.v_image.ck.at_big_switch = false;
            }
            if self.interrupt != 0 && self.OK_to_interrupt {
                self.back_input();
                self.check_interrupt();
                reswitch = false;
                continue;
            }
            if self.tracing_commands() > 0 { self.show_cur_cmd_chr(); }
            reswitch = false;
            match (abs(self.mode()), self.cur_cmd) {
                (HMODE, LETTER) | (HMODE, OTHER_CHAR) | (HMODE, CHAR_GIVEN) => {
                    reswitch = self.main_control_hmode_chars();
                }
                (HMODE, CHAR_NUM) => {
                    self.scan_char_num();
                    self.cur_chr = self.cur_val;
                    reswitch = self.main_control_hmode_chars();
                }
                (HMODE, NO_BOUNDARY) => {
                    self.get_x_token();
                    if matches!(self.cur_cmd, LETTER | OTHER_CHAR | CHAR_GIVEN | CHAR_NUM) {
                        self.cancel_boundary = true;
                    }
                    reswitch = true;
                }
                (HMODE, SPACER) => {
                    if self.space_factor() == 1000 || self.pdf_adjust_interword_glue() > 0 {
                        self.control_append_normal_space();
                    } else {
                        self.app_space();
                    }
                }
                (HMODE, EX_SPACE) | (MMODE, EX_SPACE) => self.control_append_normal_space(),
                (_, RELAX) | (VMODE, SPACER) | (MMODE, SPACER) | (MMODE, NO_BOUNDARY) => {}
                (_, IGNORE_SPACES) => {
                    if self.cur_chr == 0 {
                        loop { self.get_x_token(); if self.cur_cmd != SPACER { break; } }
                        reswitch = true;
                    } else {
                        let t = self.scanner_status;
                        self.scanner_status = NORMAL;
                        self.get_next();
                        self.scanner_status = t;
                        self.cur_cs = self.prim_lookup(if self.cur_cs < HASH_BASE { self.cur_cs - SINGLE_BASE } else { self.text(self.cur_cs) });
                        if self.cur_cs != UNDEFINED_PRIMITIVE {
                            self.cur_cmd = self.prim_eq_type(self.cur_cs);
                            self.cur_chr = self.prim_equiv(self.cur_cs);
                            self.cur_tok = CS_TOKEN_FLAG + PRIM_EQTB_BASE + self.cur_cs;
                            reswitch = true;
                        }
                    }
                }
                (VMODE, STOP) => {
                    if self.its_all_over() {
                        if self.host.checkpoint.page.active { self.pages_at_end(); }
                        return;
                    }
                }
                (VMODE, VMOVE) | (HMODE, HMOVE) | (MMODE, HMOVE) | (_, LAST_ITEM) | (VMODE, VADJUST)
                | (VMODE, ITAL_CORR) | (VMODE, EQ_NO) | (HMODE, EQ_NO) | (_, MAC_PARAM) => self.report_illegal_case(),
                (VMODE | HMODE, SUP_MARK | SUB_MARK | MATH_CHAR_NUM | MATH_GIVEN | MATH_COMP | DELIM_NUM
                    | LEFT_RIGHT | ABOVE | RADICAL | MATH_STYLE | MATH_CHOICE | VCENTER | NON_SCRIPT
                    | MKERN | LIMIT_SWITCH | MSKIP | MATH_ACCENT)
                | (MMODE, ENDV | PAR_END | STOP | VSKIP | UN_VBOX | VALIGN | HRULE) => self.insert_dollar_sign(),
                (VMODE, HRULE) | (HMODE, VRULE) | (MMODE, VRULE) => {
                    let p = self.scan_rule_spec();
                    self.tail_append(p);
                    if abs(self.mode()) == VMODE { self.set_prev_depth(self.pdf_ignored_dimen()); }
                    else if abs(self.mode()) == HMODE { self.set_space_factor(1000); }
                }
                (VMODE, VSKIP) | (HMODE, HSKIP) | (MMODE, HSKIP) | (MMODE, MSKIP) => self.append_glue(),
                (_, KERN) | (MMODE, MKERN) => self.append_kern(),
                (VMODE, LEFT_BRACE) | (HMODE, LEFT_BRACE) => self.new_save_level(SIMPLE_GROUP),
                (_, BEGIN_GROUP) => self.new_save_level(SEMI_SIMPLE_GROUP),
                (_, END_GROUP) => if self.cur_group == SEMI_SIMPLE_GROUP { self.unsave(); } else { self.off_save(); },
                (_, RIGHT_BRACE) => {
                    self.handle_right_brace();
                    if self.v_image.ck.page_due { self.pages_take(); }
                }
                (VMODE, HMOVE) | (HMODE, VMOVE) | (MMODE, VMOVE) => {
                    let t = self.cur_chr;
                    self.scan_normal_dimen();
                    self.scan_box(if t == 0 { self.cur_val } else { self.cur_val.wrapping_neg() });
                }
                (_, LEADER_SHIP) => {
                    self.scan_box(LEADER_FLAG - A_LEADERS + self.cur_chr);
                    if self.v_image.ck.page_due { self.pages_take(); }
                }
                (_, MAKE_BOX) => self.begin_box(0),
                (VMODE, START_PAR) => self.new_graf(self.cur_chr > 0),
                (VMODE, LETTER | OTHER_CHAR | CHAR_NUM | CHAR_GIVEN | MATH_SHIFT | UN_HBOX | VRULE
                    | ACCENT | DISCRETIONARY | HSKIP | VALIGN | EX_SPACE | NO_BOUNDARY) => {
                    self.back_input();
                    self.new_graf(true);
                }
                (HMODE | MMODE, START_PAR) => if self.cur_chr != 2 { self.indent_in_hmode(); },
                (VMODE, PAR_END) => {
                    self.normal_paragraph();
                    if self.mode() > 0 { self.build_page(); }
                }
                (HMODE, PAR_END) => {
                    if self.align_state < 0 { self.off_save(); }
                    self.end_graf();
                    if self.mode() == VMODE { self.build_page(); }
                }
                (HMODE, STOP | VSKIP | HRULE | UN_VBOX | HALIGN) => self.head_for_vmode(),
                (_, INSERT) | (HMODE | MMODE, VADJUST) => self.begin_insert_or_adjust(),
                (_, MARK) => self.make_mark(),
                (_, BREAK_PENALTY) => self.append_penalty(),
                (_, REMOVE_ITEM) => self.delete_last(),
                (VMODE, UN_VBOX) | (HMODE | MMODE, UN_HBOX) => self.unpackage(),
                (HMODE, ITAL_CORR) => self.append_italic_correction(),
                (MMODE, ITAL_CORR) => { let p = self.new_kern(0); self.tail_append(p); }
                (HMODE | MMODE, DISCRETIONARY) => self.append_discretionary(),
                (HMODE, ACCENT) => self.make_accent(),
                (_, CAR_RET | TAB_MARK) => self.align_error(),
                (_, NO_ALIGN) => self.no_align_error(),
                (_, OMIT) => self.omit_error(),
                (VMODE, HALIGN) => self.init_align(),
                (HMODE, VALIGN) => {
                    if self.cur_chr > 0 {
                        if self.eTeX_enabled(self.TeXXeT_en(), self.cur_cmd, self.cur_chr) {
                            let p = self.new_math(0, self.cur_chr);
                            self.tail_append(p);
                        }
                    } else {
                        self.init_align();
                    }
                }
                (MMODE, HALIGN) => {
                    if self.privileged() {
                        if self.cur_group == MATH_SHIFT_GROUP { self.init_align(); } else { self.off_save(); }
                    }
                }
                (VMODE | HMODE, ENDV) => {
                    if self.partoken_context() > 1 && self.mode() == HMODE {
                        self.back_input();
                        self.cur_tok = self.par_token;
                        self.back_input();
                        self.set_token_type(INSERTED);
                    } else {
                        self.do_endv();
                    }
                }
                (_, END_CS_NAME) => self.cs_error(),
                (HMODE, MATH_SHIFT) => self.init_math(),
                (MMODE, EQ_NO) => {
                    if self.privileged() {
                        if self.cur_group == MATH_SHIFT_GROUP { self.start_eq_no(); } else { self.off_save(); }
                    }
                }
                (MMODE, LEFT_BRACE) => {
                    let p = self.new_noad();
                    self.tail_append(p);
                    self.back_input();
                    self.scan_math(self.nucleus(self.tail()));
                }
                (MMODE, LETTER | OTHER_CHAR | CHAR_GIVEN) => self.set_math_char(self.math_code(self.cur_chr)),
                (MMODE, CHAR_NUM) => {
                    self.scan_char_num();
                    self.cur_chr = self.cur_val;
                    self.set_math_char(self.math_code(self.cur_chr));
                }
                (MMODE, MATH_CHAR_NUM) => { self.scan_fifteen_bit_int(); self.set_math_char(self.cur_val); }
                (MMODE, MATH_GIVEN) => self.set_math_char(self.cur_chr),
                (MMODE, DELIM_NUM) => { self.scan_twenty_seven_bit_int(); self.set_math_char(self.cur_val / 0o10000); }
                (MMODE, MATH_COMP) => {
                    let p = self.new_noad();
                    self.tail_append(p);
                    self.set_ty(self.tail(), self.cur_chr);
                    self.scan_math(self.nucleus(self.tail()));
                }
                (MMODE, LIMIT_SWITCH) => self.math_limit_switch(),
                (MMODE, RADICAL) => self.math_radical(),
                (MMODE, ACCENT | MATH_ACCENT) => self.math_ac(),
                (MMODE, VCENTER) => {
                    self.scan_spec(VCENTER_GROUP, false);
                    self.normal_paragraph();
                    self.push_nest();
                    self.set_mode(-VMODE);
                    self.set_prev_depth(self.pdf_ignored_dimen());
                    if self.every_vbox() != NULL { self.begin_token_list(self.every_vbox(), EVERY_VBOX_TEXT); }
                }
                (MMODE, MATH_STYLE) => { let p = self.new_style(self.cur_chr); self.tail_append(p); }
                (MMODE, NON_SCRIPT) => {
                    let p = self.new_glue(ZERO_GLUE);
                    self.tail_append(p);
                    self.set_subtype(self.tail(), COND_MATH_GLUE);
                }
                (MMODE, MATH_CHOICE) => self.append_choices(),
                (MMODE, SUB_MARK | SUP_MARK) => self.sub_sup(),
                (MMODE, ABOVE) => self.math_fraction(),
                (MMODE, LEFT_RIGHT) => self.math_left_right(),
                (MMODE, MATH_SHIFT) => if self.cur_group == MATH_SHIFT_GROUP { self.after_math(); } else { self.off_save(); },
                (_, TOKS_REGISTER | ASSIGN_TOKS | ASSIGN_INT | ASSIGN_DIMEN | ASSIGN_GLUE | ASSIGN_MU_GLUE
                    | ASSIGN_FONT_DIMEN | ASSIGN_FONT_INT | SET_AUX | SET_PREV_GRAF | SET_PAGE_DIMEN
                    | SET_PAGE_INT | SET_BOX_DIMEN | SET_SHAPE | DEF_CODE | DEF_FAMILY | SET_FONT
                    | DEF_FONT | LETTERSPACE_FONT | PDF_COPY_FONT | REGISTER | ADVANCE | MULTIPLY
                    | DIVIDE | PREFIX | LET | SHORTHAND_DEF | READ_TO_CS | DEF | SET_BOX
                    | HYPH_DATA | SET_INTERACTION) => self.prefixed_command(),
                (_, AFTER_ASSIGNMENT) => { self.get_token(); self.after_token = self.cur_tok; }
                (_, AFTER_GROUP) => { self.get_token(); self.save_for_after(self.cur_tok); }
                (_, PARTOKEN_NAME) => {
                    self.get_token();
                    if self.cur_cs > 0 { self.par_loc = self.cur_cs; self.par_token = self.cur_tok; }
                }
                (_, IN_STREAM) => self.open_or_close_in(),
                (_, MESSAGE) => self.issue_message(),
                (_, CASE_SHIFT) => self.shift_case(),
                (_, XRAY) => self.show_whatever(),
                (_, EXTENSION) => self.do_extension(),
                _ => {}
            }
        }
    }

    /// Allocate a char node `(f, c)` with `link = NULL` in a single 8-byte store.
    #[inline(always)]
    fn control_alloc_char_node(&mut self, f: i32, c: i32) -> i32 {
        let p = self.avail;
        let q = if p != NULL {
            self.avail = self.mem[p].rh();
            self.dyn_used += 1;
            p
        } else {
            self.get_avail()
        };
        self.mem[q] = Word::hb(NULL, f, c);
        q
    }

    /// §1215 slow fallback for `MainLoopLookahead`.
    #[inline(never)]
    fn control_lookahead_slow(&mut self, bchar: &mut i32) -> bool {
        if self.get_next_leaf() == 0 { self.get_next_slow(); }
        if self.cur_cmd == LETTER || self.cur_cmd == OTHER_CHAR || self.cur_cmd == CHAR_GIVEN { return true; }
        self.x_token();
        if self.cur_cmd == LETTER || self.cur_cmd == OTHER_CHAR || self.cur_cmd == CHAR_GIVEN { return true; }
        if self.cur_cmd == CHAR_NUM { self.scan_char_num(); self.cur_chr = self.cur_val; return true; }
        if self.cur_cmd == NO_BOUNDARY { *bchar = NON_CHAR; }
        false
    }

    /// §1219 Append a normal inter-word space to the current list.
    #[inline(always)]
    fn control_append_normal_space(&mut self) {
        if self.space_skip() == ZERO_GLUE {
            let mut q = self.font_glue[self.cur_font()];
            if q == NULL { self.control_find_space_glue(); q = self.main_p; } else { self.main_p = q; }
            let p = self.get_node_leaf(MEDIUM_NODE_SIZE);
            self.mem[p] = Word::hb(NULL, GLUE_NODE, NORMAL);
            self.mem[p + 1] = Word::hh(NULL, q);
            self.set_glue_ref_count(q, self.glue_ref_count(q) + 1);
            self.temp_ptr = p;
        } else {
            self.temp_ptr = self.new_param_glue(SPACE_SKIP_CODE);
        }
        if self.pdf_adjust_interword_glue() > 0 { self.adjust_interword_glue(self.tail(), self.temp_ptr); }
        let t = self.tail();
        self.mem[t].set_rh(self.temp_ptr);
        self.set_tail(self.temp_ptr);
    }

    /// §1211-1218 Append character `cur_chr` and following characters to the current hlist.
    fn main_control_hmode_chars(&mut self) -> bool {
        self.adjust_space_factor();
        self.save_tail = NULL;
        let main_f = self.cur_font();
        self.main_f = main_f;
        let mut bchar = self.font_bchar[main_f];
        let false_bchar = self.font_false_bchar[main_f];
        self.bchar = bchar;
        self.false_bchar = false_bchar;
        let (bc, ec, cb) = (self.font_bc[main_f], self.font_ec[main_f], self.char_base[main_f]);
        let (lkb, kb) = (self.lig_kern_base[main_f], self.kern_base[main_f]);
        let (hyph_char, bchar_lbl) = (self.hyphen_char[main_f], self.bchar_label[main_f]);
        if self.mode() > 0 && self.language() != self.clang() { self.fix_language(); }
        let (mut cur_l, mut cur_r) = (self.cur_chr, self.cur_r);
        let mut lig_stack = self.control_alloc_char_node(main_f, cur_l);
        let (mut cur_q, mut main_i) = (self.tail(), self.main_i);
        let auto_kern_active = (self.pdf_append_kern() > 0 && self.pdf_font_kn_ac_base[main_f] != 0)
            || (self.pdf_prepend_kern() > 0 && self.pdf_font_kn_bc_base[main_f] != 0);
        let mut step = HStep::Move2;
        if auto_kern_active {
            let tmp_k1 = self.get_auto_kern(main_f, NON_CHAR, cur_l);
            if tmp_k1 != NULL {
                self.cur_l = cur_l; self.cur_q = cur_q; self.lig_stack = lig_stack;
                self.control_append_auto_kern(tmp_k1);
                step = HStep::Move;
            }
        }
        if matches!(step, HStep::Move2) {
            let k0 = if self.cancel_boundary { self.cancel_boundary = false; NON_ADDRESS } else { bchar_lbl };
            self.main_k = k0;
            if k0 != NON_ADDRESS { cur_r = cur_l; cur_l = NON_CHAR; step = HStep::LigLoop1; }
        }
        loop {
            match step {
                HStep::Move2 => {
                    loop {
                        let cc = self.cur_chr;
                        if cc > ec || cc < bc {
                            self.bchar = bchar; self.cur_l = cur_l; self.cur_r = cur_r;
                            self.cur_q = cur_q; self.lig_stack = lig_stack; self.main_i = main_i;
                            self.char_warning(main_f, cc);
                            self.free_avail(lig_stack);
                            return false;
                        }
                        main_i = self.font_info[cb + cur_l].qqqq();
                        if main_i.b0 <= MIN_QUARTERWORD {
                            self.bchar = bchar; self.cur_l = cur_l; self.cur_r = cur_r;
                            self.cur_q = cur_q; self.lig_stack = lig_stack; self.main_i = main_i;
                            self.char_warning(main_f, cc);
                            self.free_avail(lig_stack);
                            return false;
                        }
                        let t = self.tail();
                        self.mem[t].set_rh(lig_stack);
                        self.set_tail(lig_stack);
                        // §1215 MainLoopLookahead
                        let got_char = if self.state() == TOKEN_LIST {
                            let l = self.loc();
                            let tok = self.toks[l];
                            if ((tok - LETTER * 256) as u32) < ((OTHER_CHAR + 1 - LETTER) * 256) as u32 {
                                self.set_loc(l + 1); self.cur_cs = 0; self.cur_cmd = tok >> 8; self.cur_chr = tok & 255;
                                true
                            } else if (tok >> 8) == SPACER {
                                self.set_loc(l + 1); self.cur_cs = 0; self.cur_cmd = SPACER; self.cur_chr = tok & 255; self.cur_tok = tok;
                                false
                            } else {
                                self.control_lookahead_slow(&mut bchar)
                            }
                        } else {
                            let l = self.loc();
                            if l <= self.limit() {
                                let c = self.buffer.at(l);
                                let cat = self.cat_code(c);
                                if ((cat - LETTER) as u32) <= (OTHER_CHAR - LETTER) as u32 {
                                    self.set_loc(l + 1); self.cur_cs = 0; self.cur_cmd = cat; self.cur_chr = c; self.set_state(MID_LINE);
                                    true
                                } else if cat == SPACER && self.state() == MID_LINE {
                                    self.set_loc(l + 1); self.cur_cs = 0; self.cur_cmd = SPACER;
                                    self.cur_chr = b' ' as i32; self.cur_tok = SPACE_TOKEN; self.set_state(SKIP_BLANKS);
                                    false
                                } else {
                                    self.control_lookahead_slow(&mut bchar)
                                }
                            } else {
                                self.control_lookahead_slow(&mut bchar)
                            }
                        };
                        if got_char {
                            self.adjust_space_factor();
                            let next_c = self.cur_chr;
                            lig_stack = self.control_alloc_char_node(main_f, next_c);
                            cur_r = if next_c == false_bchar { NON_CHAR } else { next_c };
                            if !auto_kern_active && !self.ligature_present && !self.ins_disc && cur_l != hyph_char {
                                if (main_i.b2 & 3) != LIG_TAG || cur_r == NON_CHAR {
                                    cur_q = self.tail(); cur_l = next_c; continue;
                                }
                                let font_info = &self.font_info;
                                let mut k = lkb + main_i.b3;
                                let mut j = font_info[k].qqqq();
                                if j.b0 > STOP_FLAG {
                                    k = lkb + 256 * j.b2 + j.b3 + 32768 - KERN_BASE_OFFSET;
                                    j = font_info[k].qqqq();
                                }
                                let matched = loop {
                                    if j.b1 == cur_r && j.b0 <= STOP_FLAG { break true; }
                                    if j.b0 == 0 { k += 1; } else { if j.b0 >= STOP_FLAG { break false; } k += j.b0 + 1; }
                                    j = font_info[k].qqqq();
                                };
                                self.main_k = k; self.main_j = j;
                                if !matched { cur_q = self.tail(); cur_l = next_c; continue; }
                                if j.b2 >= KERN_FLAG {
                                    let kn = self.new_kern(self.font_info[kb + 256 * j.b2 + j.b3].sc());
                                    self.tail_append(kn);
                                    cur_q = self.tail(); cur_l = next_c; continue;
                                }
                                step = HStep::LigLoop2Matched;
                                break;
                            }
                            step = HStep::LigLoop;
                            break;
                        } else {
                            cur_r = bchar;
                            lig_stack = NULL;
                            if !auto_kern_active && !self.ligature_present && !self.ins_disc && cur_l != hyph_char {
                                if (main_i.b2 & 3) != LIG_TAG || cur_r == NON_CHAR {
                                    self.bchar = bchar; self.cur_l = cur_l; self.cur_r = cur_r;
                                    self.cur_q = cur_q; self.lig_stack = NULL; self.main_i = main_i;
                                    return true;
                                }
                                let font_info = &self.font_info;
                                let mut k = lkb + main_i.b3;
                                let mut j = font_info[k].qqqq();
                                if j.b0 > STOP_FLAG {
                                    k = lkb + 256 * j.b2 + j.b3 + 32768 - KERN_BASE_OFFSET;
                                    j = font_info[k].qqqq();
                                }
                                let matched = loop {
                                    if j.b1 == cur_r && j.b0 <= STOP_FLAG { break true; }
                                    if j.b0 == 0 { k += 1; } else { if j.b0 >= STOP_FLAG { break false; } k += j.b0 + 1; }
                                    j = font_info[k].qqqq();
                                };
                                self.main_k = k; self.main_j = j;
                                if !matched {
                                    self.bchar = bchar; self.cur_l = cur_l; self.cur_r = cur_r;
                                    self.cur_q = cur_q; self.lig_stack = NULL; self.main_i = main_i;
                                    return true;
                                }
                                if j.b2 >= KERN_FLAG {
                                    let kn = self.new_kern(self.font_info[kb + 256 * j.b2 + j.b3].sc());
                                    self.tail_append(kn);
                                    self.bchar = bchar; self.cur_l = cur_l; self.cur_r = cur_r;
                                    self.cur_q = cur_q; self.lig_stack = NULL; self.main_i = main_i;
                                    return true;
                                }
                                step = HStep::LigLoop2Matched;
                                break;
                            }
                            step = HStep::LigLoop;
                            break;
                        }
                    }
                }
                HStep::Lookahead => {
                    if self.control_lookahead_slow(&mut bchar) {
                        self.adjust_space_factor();
                        let next_c = self.cur_chr;
                        lig_stack = self.control_alloc_char_node(main_f, next_c);
                        cur_r = if next_c == false_bchar { NON_CHAR } else { next_c };
                    } else {
                        cur_r = bchar; lig_stack = NULL;
                    }
                    step = HStep::LigLoop;
                }
                HStep::Wrapup => {
                    if self.ligature_present || self.ins_disc || (cur_l < NON_CHAR && cur_l == hyph_char) {
                        self.bchar = bchar; self.cur_l = cur_l; self.cur_r = cur_r;
                        self.cur_q = cur_q; self.lig_stack = lig_stack; self.main_i = main_i;
                        self.wrapup(self.rt_hit);
                    }
                    step = HStep::Move;
                }
                HStep::Move => {
                    if lig_stack == NULL {
                        self.bchar = bchar; self.cur_l = cur_l; self.cur_r = cur_r;
                        self.cur_q = cur_q; self.lig_stack = NULL; self.main_i = main_i;
                        return true;
                    }
                    cur_q = self.tail();
                    cur_l = self.mem[lig_stack].b1();
                    step = HStep::Move1;
                }
                HStep::Move1 => {
                    if lig_stack >= MEM_SPLIT {
                        step = HStep::Move2;
                    } else {
                        let mp = self.lig_ptr(lig_stack);
                        self.main_p = mp;
                        if mp > NULL { self.tail_append(mp); }
                        self.temp_ptr = lig_stack;
                        lig_stack = self.link(lig_stack);
                        self.free_node_leaf(self.temp_ptr, SMALL_NODE_SIZE);
                        main_i = self.font_info[cb + cur_l].qqqq();
                        self.ligature_present = true;
                        if lig_stack == NULL {
                            if mp > NULL { step = HStep::Lookahead; continue; }
                            cur_r = bchar;
                        } else {
                            cur_r = self.mem[lig_stack].b1();
                        }
                        step = HStep::LigLoop;
                    }
                }
                HStep::LigLoop => {
                    if auto_kern_active {
                        let tmp_k1 = self.get_auto_kern(main_f, cur_l, cur_r);
                        if tmp_k1 != NULL {
                            self.bchar = bchar; self.cur_l = cur_l; self.cur_r = cur_r;
                            self.cur_q = cur_q; self.lig_stack = lig_stack; self.main_i = main_i;
                            self.control_append_auto_kern(tmp_k1);
                            step = HStep::Move;
                            continue;
                        }
                    }
                    if (main_i.b2 & 3) != LIG_TAG || cur_r == NON_CHAR { step = HStep::Wrapup; continue; }
                    let mut k = lkb + main_i.b3;
                    let j0 = self.font_info[k].qqqq();
                    if j0.b0 > STOP_FLAG { k = lkb + 256 * j0.b2 + j0.b3 + 32768 - KERN_BASE_OFFSET; }
                    self.main_k = k;
                    step = HStep::LigLoop1;
                }
                HStep::LigLoop1 => {
                    let font_info = &self.font_info;
                    let mut k = self.main_k;
                    let mut j = font_info[k].qqqq();
                    let matched = loop {
                        if j.b1 == cur_r && j.b0 <= STOP_FLAG { break true; }
                        if j.b0 == 0 { k += 1; } else { if j.b0 >= STOP_FLAG { break false; } k += j.b0 + 1; }
                        j = font_info[k].qqqq();
                    };
                    self.main_k = k; self.main_j = j;
                    step = if matched { HStep::LigLoop2Matched } else { HStep::Wrapup };
                }
                HStep::LigLoop2Matched => {
                    let j = self.main_j;
                    let op = j.b2;
                    if op >= KERN_FLAG {
                        self.bchar = bchar; self.cur_l = cur_l; self.cur_r = cur_r;
                        self.cur_q = cur_q; self.lig_stack = lig_stack; self.main_i = main_i;
                        self.wrapup(self.rt_hit);
                        let kn = self.new_kern(self.font_info[kb + 256 * op + j.b3].sc());
                        self.tail_append(kn);
                        step = HStep::Move;
                        continue;
                    }
                    if cur_l == NON_CHAR { self.lft_hit = true; } else if lig_stack == NULL { self.rt_hit = true; }
                    self.check_interrupt();
                    match op {
                        1 | 5 => { cur_l = j.b3; main_i = self.font_info[cb + cur_l].qqqq(); self.ligature_present = true; }
                        2 | 6 => {
                            cur_r = j.b3;
                            if lig_stack == NULL {
                                lig_stack = self.new_lig_item(cur_r); bchar = NON_CHAR;
                            } else if lig_stack >= MEM_SPLIT {
                                self.main_p = lig_stack;
                                lig_stack = self.new_lig_item(cur_r);
                                self.set_lig_ptr(lig_stack, self.main_p);
                            } else {
                                self.set_character(lig_stack, cur_r);
                            }
                        }
                        3 => {
                            cur_r = j.b3;
                            self.main_p = lig_stack;
                            lig_stack = self.new_lig_item(cur_r);
                            self.set_link(lig_stack, self.main_p);
                        }
                        7 | 11 => {
                            self.bchar = bchar; self.cur_l = cur_l; self.cur_r = cur_r;
                            self.cur_q = cur_q; self.lig_stack = lig_stack; self.main_i = main_i;
                            self.wrapup(false);
                            cur_q = self.tail(); cur_l = j.b3;
                            main_i = self.font_info[cb + cur_l].qqqq();
                            self.ligature_present = true;
                        }
                        _ => {
                            cur_l = j.b3; self.ligature_present = true;
                            step = if lig_stack == NULL { HStep::Wrapup } else { HStep::Move1 };
                            continue;
                        }
                    }
                    if op > 4 && op != 7 { step = HStep::Wrapup; continue; }
                    if cur_l < NON_CHAR { step = HStep::LigLoop; continue; }
                    self.main_k = bchar_lbl;
                    step = HStep::LigLoop1;
                }
            }
        }
    }

    /// §1212 `pack_lig(#)`
    fn pack_lig(&mut self, z: bool) {
        self.main_p = self.new_ligature(self.main_f, self.cur_l, self.link(self.cur_q));
        if self.lft_hit { self.set_subtype(self.main_p, 2); self.lft_hit = false; }
        if z && self.lig_stack == NULL { self.set_subtype(self.main_p, self.subtype(self.main_p) + 1); self.rt_hit = false; }
        let tmp_k2 = if self.pdf_prepend_kern() > 0 && self.pdf_font_kn_bc_base[self.main_f] != 0 {
            self.get_auto_kern(self.main_f, NON_CHAR, self.cur_l)
        } else { NULL };
        if tmp_k2 == NULL { self.set_link(self.cur_q, self.main_p); }
        else { self.set_link(self.cur_q, tmp_k2); self.set_link(tmp_k2, self.main_p); }
        self.set_tail(self.main_p);
        self.ligature_present = false;
    }

    /// §1212 `wrapup(#)`
    fn wrapup(&mut self, z: bool) {
        if self.cur_l < NON_CHAR {
            if self.link(self.cur_q) > NULL && self.character(self.tail()) == self.hyphen_char[self.main_f] { self.ins_disc = true; }
            if self.ligature_present { self.pack_lig(z); }
            if self.ins_disc {
                self.ins_disc = false;
                if self.mode() > 0 { let d = self.new_disc(); self.tail_append(d); }
            }
        }
    }

    /// §1217
    fn control_append_auto_kern(&mut self, tmp_k1: i32) {
        self.wrapup(self.rt_hit);
        self.save_tail = self.tail();
        let t = self.tail();
        if !self.is_char_node(t) && self.ty(t) == DISC_NODE && self.replace_count(t) == 0
            && self.pre_break(t) == NULL && self.post_break(t) == NULL && self.link(self.prev_tail) == t
        {
            self.insert_before_tail(tmp_k1);
        } else {
            self.tail_append(tmp_k1);
        }
    }

    /// §1220
    fn control_find_space_glue(&mut self) {
        self.main_p = self.font_glue[self.cur_font()];
        if self.main_p == NULL {
            self.main_p = self.new_spec(ZERO_GLUE);
            self.main_k = self.param_base[self.cur_font()] + SPACE_CODE;
            self.set_width(self.main_p, self.font_info[self.main_k].sc());
            self.set_stretch(self.main_p, self.font_info[self.main_k + 1].sc());
            self.set_shrink(self.main_p, self.font_info[self.main_k + 2].sc());
            let f = self.cur_font();
            self.font_glue[f] = self.main_p;
        }
    }

    /// §1221
    pub fn app_space(&mut self) {
        let q = if self.space_factor() >= 2000 && self.xspace_skip() != ZERO_GLUE {
            self.new_param_glue(XSPACE_SKIP_CODE)
        } else {
            if self.space_skip() != ZERO_GLUE { self.main_p = self.space_skip(); } else { self.control_find_space_glue(); }
            self.main_p = self.new_spec(self.main_p);
            if self.space_factor() >= 2000 {
                let v = self.add32(self.width(self.main_p), self.extra_space(self.cur_font()));
                self.set_width(self.main_p, v);
            }
            let s = self.xn_over_d(self.stretch(self.main_p), self.space_factor(), 1000);
            self.set_stretch(self.main_p, s);
            let s = self.xn_over_d(self.shrink(self.main_p), 1000, self.space_factor());
            self.set_shrink(self.main_p, s);
            let q = self.new_glue(self.main_p);
            self.set_glue_ref_count(self.main_p, NULL);
            q
        };
        self.set_link(self.tail(), q);
        self.set_tail(q);
    }

    /// §1225
    #[cold]
    pub fn insert_dollar_sign(&mut self) {
        self.back_input();
        self.cur_tok = MATH_SHIFT_TOKEN + b'$' as i32;
        self.print_err_s(b"Missing $ inserted");
        self.help(&[
            b"I've inserted a begin-math/end-math symbol since I think",
            b"you left one out. Proceed, with fingers crossed.",
        ]);
        self.ins_error();
    }

    /// §1227
    #[cold]
    pub fn you_cant(&mut self) {
        self.print_err_s(b"You can't use `");
        self.print_cmd_chr(self.cur_cmd, self.cur_chr);
        self.print_in_mode(self.mode());
    }

    /// §1228
    #[cold]
    pub fn report_illegal_case(&mut self) {
        self.you_cant();
        self.help(&[
            b"Sorry, but I'm not programmed to handle this case;",
            b"I'll just pretend that you didn't ask for it.",
            b"If you're in the wrong mode, you might be able to",
            b"return to the right one by typing `I}' or `I$' or `I\\par'.",
        ]);
        self.error();
    }

    /// §1229
    pub fn privileged(&mut self) -> bool {
        if self.mode() > 0 { true } else { self.report_illegal_case(); false }
    }

    /// §1232
    pub fn its_all_over(&mut self) -> bool {
        if self.privileged() {
            if PAGE_HEAD == self.page_tail && self.head() == self.tail() && self.dead_cycles == 0 { return true; }
            self.back_input();
            let p = self.new_null_box(); self.tail_append(p); self.set_width(self.tail(), self.hsize());
            let p = self.new_glue(FILL_GLUE); self.tail_append(p);
            let p = self.new_penalty(-0o10000000000); self.tail_append(p);
            self.build_page();
        }
        false
    }
}
