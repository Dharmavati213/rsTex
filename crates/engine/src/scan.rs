//! §428-489 Part 26: basic scanning subroutines.
#![forbid(unsafe_code)]
#![deny(unreachable_patterns, unused_variables)]
#![allow(non_snake_case, unused_mut, unused_imports)]

use crate::access::*;
use crate::consts::*;
use crate::host::*;
use crate::raw::*;
use crate::state::*;

const TIME_LOC: i32 = INT_BASE + TIME_CODE;
const YEAR_LOC: i32 = INT_BASE + YEAR_CODE;

impl Tex {
    /// §429
    pub fn scan_left_brace(&mut self) {
        loop { self.get_x_token(); if self.cur_cmd != SPACER && self.cur_cmd != RELAX { break; } }
        if self.cur_cmd != LEFT_BRACE {
            self.print_err_s(b"Missing { inserted");
            self.help(&[
                b"A left brace was mandatory here, so I've put one in.",
                b"You might want to delete and/or insert some corrections",
                b"so that I will find a matching right brace soon.",
                b"(If you're confused by all this, try typing `I}' now.)",
            ]);
            self.back_error();
            self.cur_tok = LEFT_BRACE_TOKEN + b'{' as i32;
            self.cur_cmd = LEFT_BRACE;
            self.cur_chr = b'{' as i32;
            self.align_state += 1;
        }
    }

    /// §431
    pub fn scan_optional_equals(&mut self) {
        loop { self.get_x_token(); if self.cur_cmd != SPACER { break; } }
        if self.cur_tok != OTHER_TOKEN + b'=' as i32 { self.back_input(); }
    }

    /// §433
    pub fn scan_keyword(&mut self, s: &[u8]) -> bool {
        let c0 = s[0] as i32;
        let c0_upper = c0 - b'a' as i32 + b'A' as i32;
        if self.state() == TOKEN_LIST && self.token_type() == BACKED_UP && self.interrupt == 0 {
            let (p, l) = (self.start(), self.loc());
            if l == p + 1 && self.toks[p] == 1 && self.toks[l + 1] == 0
                && !self.rec_at_list_end(self.input_stack[self.input_ptr - 1])
            {
                let t = self.toks[l];
                if t < CS_TOKEN_FLAG {
                    let (cmd, chr) = (t >> 8, t & 255);
                    if (((cmd - MAC_PARAM) as u32 <= (OTHER_CHAR - MAC_PARAM) as u32 && cmd != SPACER && cmd != IGNORE)
                        || (cmd >= LEFT_BRACE && cmd <= MATH_SHIFT))
                        && chr != c0 && chr != c0_upper
                    {
                        self.cur_cmd = cmd; self.cur_chr = chr; self.cur_tok = t;
                        return false;
                    }
                } else {
                    let cs = t - CS_TOKEN_FLAG;
                    let w = self.eqtb[cs];
                    let cmd = w.b0();
                    if cs != 0 && cmd <= MAX_COMMAND && cmd != SPACER && (cmd < TAB_MARK || cmd > CAR_RET) {
                        self.cur_cmd = cmd; self.cur_chr = w.rh(); self.cur_tok = t;
                        return false;
                    }
                }
            }
        }
        let save_cur_cs = self.cur_cs;
        loop {
            self.get_x_token();
            if self.cur_cs == 0 && (self.cur_chr == c0 || self.cur_chr == c0_upper) { break; }
            if self.cur_cmd != SPACER {
                self.back_input();
                self.cur_cs = save_cur_cs;
                return false;
            }
        }
        if s.len() == 1 && self.tx_ptr < self.tx_limit { return true; }
        let m = self.tx_mark();
        self.tx_push(self.cur_tok);
        let mut k = 1;
        while k < s.len() {
            self.get_x_token();
            let c = s[k] as i32;
            if self.cur_cs == 0 && (self.cur_chr == c || self.cur_chr == c - b'a' as i32 + b'A' as i32) {
                self.tx_push(self.cur_tok);
                k += 1;
            } else {
                self.back_input();
                let p = self.tx_commit(m);
                self.back_list(p);
                self.cur_cs = save_cur_cs;
                return false;
            }
        }
        self.tx_discard(m);
        true
    }

    /// §434
    #[cold]
    pub fn mu_error(&mut self) {
        self.print_err_s(b"Incompatible glue units");
        self.help(&[b"I'm going to assume that 1mu=1pt when they're mixed."]);
        self.error();
    }

    /// §439 fast path for common commands.
    pub fn scan_something_internal(&mut self, level: i32, negative: bool) {
        let m = self.cur_chr;
        match self.cur_cmd {
            ASSIGN_DIMEN => self.scanned_result(self.eqtb[m].sc(), DIMEN_VAL),
            ASSIGN_INT if m < TIME_LOC || m > YEAR_LOC => self.scanned_result(self.eqtb[m].int(), INT_VAL),
            CHAR_GIVEN | MATH_GIVEN => self.scanned_result(m, INT_VAL),
            _ => { self.scan_internal_others(level, negative); return; }
        }
        if self.cur_val_level > level { self.cur_val_level = level; }
        if negative { self.cur_val = self.cur_val.wrapping_neg(); }
    }

    fn scan_internal_others(&mut self, level: i32, negative: bool) {
        use crate::case_memo::{RD_EQTB, RD_EQTB_LIST, RD_MEM, RD_MEM_LIST};
        'restart: loop {
            let mut m = self.cur_chr;
            if self.v_image.cm.rec != 0 { self.case_memo_internal(); }
            match self.cur_cmd {
                DEF_CODE => {
                    self.scan_char_num();
                    if self.v_image.cm.rec != 0 { self.case_memo_read(RD_EQTB, m + self.cur_val); }
                    let v = if m == MATH_CODE_BASE { self.math_code(self.cur_val) }
                        else if m < MATH_CODE_BASE { self.equiv(m + self.cur_val) }
                        else { self.eqtb[m + self.cur_val].int() };
                    self.scanned_result(v, INT_VAL);
                }
                TOKS_REGISTER | ASSIGN_TOKS | DEF_FAMILY | SET_FONT | DEF_FONT | LETTERSPACE_FONT | PDF_COPY_FONT => {
                    if level != TOK_VAL {
                        self.print_err_s(b"Missing number, treated as zero");
                        self.help(&[
                            b"A number should have been here; I inserted `0'.",
                            b"(If you can't figure out why I needed to see a number,",
                            b"look up `weird error' in the index to The TeXbook.)",
                        ]);
                        self.back_error();
                        self.scanned_result(0, DIMEN_VAL);
                    } else if self.cur_cmd <= ASSIGN_TOKS {
                        if self.cur_cmd < ASSIGN_TOKS {
                            if m == MEM_BOT {
                                self.scan_register_num();
                                if self.v_image.cm.rec != 0 {
                                    if self.cur_val < 256 { self.case_memo_read(RD_EQTB_LIST, TOKS_BASE + self.cur_val); }
                                    else { self.cm_abort("a register past 255"); }
                                }
                                if self.cur_val < 256 {
                                    self.cur_val = self.equiv(TOKS_BASE + self.cur_val);
                                } else {
                                    self.find_sa_element(TOK_VAL, self.cur_val, false);
                                    self.cur_val = if self.cur_ptr == NULL { NULL } else { self.sa_ptr(self.cur_ptr) };
                                }
                            } else {
                                if self.v_image.cm.rec != 0 { self.case_memo_read(RD_MEM_LIST, m + 1); }
                                self.cur_val = self.sa_ptr(m);
                            }
                        } else {
                            if self.v_image.cm.rec != 0 { self.case_memo_read(RD_EQTB_LIST, m); }
                            self.cur_val = self.equiv(m);
                        }
                        self.cur_val_level = TOK_VAL;
                    } else {
                        self.back_input();
                        self.scan_font_ident();
                        self.scanned_result(FONT_ID_BASE + self.cur_val, IDENT_VAL);
                    }
                }
                ASSIGN_INT => {
                    if m >= TIME_LOC && m <= YEAR_LOC { self.scan_date_read(m); }
                    self.scanned_result(self.eqtb[m].int(), INT_VAL);
                }
                ASSIGN_DIMEN => self.scanned_result(self.eqtb[m].sc(), DIMEN_VAL),
                ASSIGN_GLUE => self.scanned_result(self.equiv(m), GLUE_VAL),
                ASSIGN_MU_GLUE => self.scanned_result(self.equiv(m), MU_VAL),
                SET_AUX => {
                    if abs(self.mode()) != m {
                        self.print_err_s(b"Improper ");
                        self.print_cmd_chr(SET_AUX, m);
                        self.help(&[
                            b"You can refer to \\spacefactor only in horizontal mode;",
                            b"you can refer to \\prevdepth only in vertical mode; and",
                            b"neither of these is meaningful inside \\write. So",
                            b"I'm forgetting what you said and using zero instead.",
                        ]);
                        self.error();
                        self.scanned_result(0, if level != TOK_VAL { DIMEN_VAL } else { INT_VAL });
                    } else if m == VMODE {
                        self.scanned_result(self.prev_depth(), DIMEN_VAL);
                    } else {
                        self.scanned_result(self.space_factor(), INT_VAL);
                    }
                }
                SET_PREV_GRAF => {
                    if self.mode() == 0 {
                        self.scanned_result(0, INT_VAL);
                    } else {
                        self.nest[self.nest_ptr] = self.cur_list;
                        let mut p = self.nest_ptr;
                        while abs(self.nest[p].mode_field) != VMODE { p -= 1; }
                        self.scanned_result(self.nest[p].pg_field, INT_VAL);
                    }
                }
                SET_PAGE_INT => {
                    self.cur_val = if m == 0 { self.dead_cycles } else if m == 2 { self.interaction } else { self.store32(self.insert_penalties) };
                    self.cur_val_level = INT_VAL;
                }
                SET_PAGE_DIMEN => {
                    self.cur_val = if self.page_contents == EMPTY && !self.output_active {
                        if m == 0 { MAX_DIMEN } else { 0 }
                    } else {
                        self.store32(self.page_so_far[m])
                    };
                    self.cur_val_level = DIMEN_VAL;
                }
                SET_SHAPE => {
                    if m > PAR_SHAPE_LOC {
                        self.scan_int();
                        if self.equiv(m) == NULL || self.cur_val < 0 {
                            self.cur_val = 0;
                        } else {
                            let eqm = self.equiv(m);
                            if self.cur_val > self.penalty(eqm) { self.cur_val = self.penalty(eqm); }
                            self.cur_val = self.penalty(eqm + self.cur_val);
                        }
                    } else {
                        self.cur_val = if self.par_shape_ptr() == NULL { 0 } else { self.info(self.par_shape_ptr()) };
                    }
                    self.cur_val_level = INT_VAL;
                }
                SET_BOX_DIMEN => {
                    self.scan_register_num();
                    let q = self.fetch_box();
                    self.cur_val = if q == NULL { 0 } else { self.mem[q + m].sc() };
                    self.cur_val_level = DIMEN_VAL;
                }
                CHAR_GIVEN | MATH_GIVEN => self.scanned_result(self.cur_chr, INT_VAL),
                ASSIGN_FONT_DIMEN => {
                    self.find_font_dimen(false);
                    if self.v_image.cm.rec != 0 { self.case_memo_fontdimen(); }
                    let k = self.fmem_ptr;
                    self.font_info[k].set_sc(0);
                    self.scanned_result(self.font_info[self.cur_val].sc(), DIMEN_VAL);
                }
                ASSIGN_FONT_INT => {
                    self.scan_font_ident();
                    if self.v_image.cm.rec != 0 && m <= 1 {
                        self.case_memo_read(if m == 0 { crate::case_memo::RD_HYPHEN_CHAR } else { crate::case_memo::RD_SKEW_CHAR }, self.cur_val);
                    }
                    if m == 0 { self.scanned_result(self.hyphen_char[self.cur_val], INT_VAL); }
                    else if m == 1 { self.scanned_result(self.skew_char[self.cur_val], INT_VAL); }
                    else if m == NO_LIG_CODE { let v = self.test_no_ligatures(self.cur_val); self.scanned_result(v, INT_VAL); }
                    else {
                        let n = self.cur_val;
                        self.scan_char_num();
                        let k = self.cur_val;
                        let v = match m {
                            LP_CODE_BASE => Some(self.get_lp_code(n, k)),
                            RP_CODE_BASE => Some(self.get_rp_code(n, k)),
                            EF_CODE_BASE => Some(self.get_ef_code(n, k)),
                            TAG_CODE => Some(self.get_tag_code(n, k)),
                            KN_BS_CODE_BASE => Some(self.get_kn_bs_code(n, k)),
                            ST_BS_CODE_BASE => Some(self.get_st_bs_code(n, k)),
                            SH_BS_CODE_BASE => Some(self.get_sh_bs_code(n, k)),
                            KN_BC_CODE_BASE => Some(self.get_kn_bc_code(n, k)),
                            KN_AC_CODE_BASE => Some(self.get_kn_ac_code(n, k)),
                            _ => None,
                        };
                        if let Some(v) = v { self.scanned_result(v, INT_VAL); }
                    }
                }
                REGISTER => {
                    if m < MEM_BOT || m > LO_MEM_STAT_MAX {
                        self.cur_val_level = self.sa_type(m);
                        if self.v_image.cm.rec != 0 {
                            if self.cur_val_level < GLUE_VAL { self.case_memo_read(RD_MEM, m + 2); }
                            else { self.cm_abort("a glue"); }
                        }
                        self.cur_val = if self.cur_val_level < GLUE_VAL { self.sa_int(m) } else { self.sa_ptr(m) };
                    } else {
                        self.scan_register_num();
                        self.cur_val_level = m - MEM_BOT;
                        if self.v_image.cm.rec != 0 {
                            if self.cur_val > 255 || self.cur_val_level >= GLUE_VAL { self.cm_abort("a register past 255, or a glue"); }
                            else if self.cur_val_level == INT_VAL { self.case_memo_read(RD_EQTB, COUNT_BASE + self.cur_val); }
                            else { self.case_memo_read(RD_EQTB, SCALED_BASE + self.cur_val); }
                        }
                        if self.cur_val > 255 {
                            self.find_sa_element(self.cur_val_level, self.cur_val, false);
                            self.cur_val = if self.cur_ptr == NULL {
                                if self.cur_val_level < GLUE_VAL { 0 } else { ZERO_GLUE }
                            } else if self.cur_val_level < GLUE_VAL {
                                self.sa_int(self.cur_ptr)
                            } else {
                                self.sa_ptr(self.cur_ptr)
                            };
                        } else {
                            match self.cur_val_level {
                                INT_VAL => self.cur_val = self.count(self.cur_val),
                                DIMEN_VAL => self.cur_val = self.dimen(self.cur_val),
                                GLUE_VAL => self.cur_val = self.skip(self.cur_val),
                                MU_VAL => self.cur_val = self.mu_skip(self.cur_val),
                                _ => {}
                            }
                        }
                    }
                }
                LAST_ITEM => {
                    if m >= INPUT_LINE_NO_CODE {
                        if m >= ETEX_GLUE {
                            if m < ETEX_MU {
                                if m == MU_TO_GLUE_CODE { self.scan_mu_glue(); }
                                self.cur_val_level = GLUE_VAL;
                            } else if m < ETEX_EXPR {
                                if m == GLUE_TO_MU_CODE { self.scan_normal_glue(); }
                                self.cur_val_level = MU_VAL;
                            } else {
                                self.cur_val_level = m - ETEX_EXPR + INT_VAL;
                                self.scan_expr();
                            }
                            while self.cur_val_level > level {
                                if self.cur_val_level == GLUE_VAL {
                                    m = self.cur_val; self.cur_val = self.width(m); self.delete_glue_ref(m);
                                } else if self.cur_val_level == MU_VAL {
                                    self.mu_error();
                                }
                                self.cur_val_level -= 1;
                            }
                            if negative {
                                if self.cur_val_level >= GLUE_VAL {
                                    m = self.cur_val; self.cur_val = self.new_spec(m);
                                    self.delete_glue_ref(m); self.scan_negate_glue();
                                } else {
                                    self.cur_val = self.cur_val.wrapping_neg();
                                }
                            }
                            return;
                        } else if m >= ETEX_DIM {
                            match m {
                                FONT_CHAR_WD_CODE | FONT_CHAR_HT_CODE | FONT_CHAR_DP_CODE | FONT_CHAR_IC_CODE => {
                                    self.scan_font_ident();
                                    let q = self.cur_val;
                                    self.scan_char_num();
                                    if self.font_bc[q] <= self.cur_val && self.font_ec[q] >= self.cur_val {
                                        let i = self.char_info(q, self.cur_val);
                                        self.cur_val = match m {
                                            FONT_CHAR_WD_CODE => self.char_width(q, i),
                                            FONT_CHAR_HT_CODE => self.char_height(q, self.height_depth(i)),
                                            FONT_CHAR_DP_CODE => self.char_depth(q, self.height_depth(i)),
                                            FONT_CHAR_IC_CODE => self.char_italic(q, i),
                                            _ => self.cur_val,
                                        };
                                    } else {
                                        self.cur_val = 0;
                                    }
                                }
                                PAR_SHAPE_LENGTH_CODE | PAR_SHAPE_INDENT_CODE | PAR_SHAPE_DIMEN_CODE => {
                                    let mut q = self.cur_chr - PAR_SHAPE_LENGTH_CODE;
                                    self.scan_int();
                                    if self.par_shape_ptr() == NULL || self.cur_val <= 0 {
                                        self.cur_val = 0;
                                    } else {
                                        if q == 2 { q = self.cur_val % 2; self.cur_val = ((self.cur_val as i64 + q as i64) / 2) as i32; }
                                        let ps = self.par_shape_ptr();
                                        if self.cur_val > self.info(ps) { self.cur_val = self.info(ps); }
                                        self.cur_val = self.mem[ps + 2 * self.cur_val - q].sc();
                                    }
                                    self.cur_val_level = DIMEN_VAL;
                                }
                                GLUE_STRETCH_CODE | GLUE_SHRINK_CODE => {
                                    self.scan_normal_glue();
                                    let q = self.cur_val;
                                    self.cur_val = if m == GLUE_STRETCH_CODE { self.stretch(q) } else { self.shrink(q) };
                                    self.delete_glue_ref(q);
                                }
                                _ => {}
                            }
                            self.cur_val_level = DIMEN_VAL;
                        } else {
                            match m {
                                INPUT_LINE_NO_CODE => self.cur_val = self.line,
                                BADNESS_CODE => self.cur_val = self.last_badness,
                                PDFTEX_VERSION_CODE => self.cur_val = PDFTEX_VERSION,
                                PDF_LAST_OBJ_CODE => self.cur_val = self.pdf_last_obj,
                                PDF_LAST_XFORM_CODE => self.cur_val = self.pdf_last_xform,
                                PDF_LAST_XIMAGE_CODE => self.cur_val = self.pdf_last_ximage,
                                PDF_LAST_XIMAGE_PAGES_CODE => self.cur_val = self.pdf_last_ximage_pages,
                                PDF_LAST_ANNOT_CODE => self.cur_val = self.pdf_last_annot,
                                PDF_LAST_X_POS_CODE => self.cur_val = self.pdf_last_x_pos,
                                PDF_LAST_Y_POS_CODE => self.cur_val = self.pdf_last_y_pos,
                                PDF_RETVAL_CODE => self.cur_val = self.pdf_retval,
                                PDF_LAST_XIMAGE_COLORDEPTH_CODE => self.cur_val = self.pdf_last_ximage_colordepth,
                                ELAPSED_TIME_CODE => { self.scan_volatile_read(); self.cur_val = self.get_microinterval(); }
                                RANDOM_SEED_CODE => { self.scan_volatile_read(); self.cur_val = self.random_seed; }
                                PDF_SHELL_ESCAPE_CODE => self.cur_val = if self.shellenabledp != 0 { if self.restrictedshell != 0 { 2 } else { 1 } } else { 0 },
                                PDF_LAST_LINK_CODE => self.cur_val = self.pdf_last_link,
                                ETEX_VERSION_CODE => self.cur_val = ETEX_VERSION,
                                CURRENT_GROUP_LEVEL_CODE => self.cur_val = self.cur_level - LEVEL_ONE,
                                CURRENT_GROUP_TYPE_CODE => self.cur_val = self.cur_group,
                                CURRENT_IF_LEVEL_CODE => {
                                    let mut q = self.cond_ptr;
                                    self.cur_val = 0;
                                    while q != NULL { self.cur_val += 1; q = self.link(q); }
                                }
                                CURRENT_IF_TYPE_CODE => {
                                    self.cur_val = if self.cond_ptr == NULL { 0 }
                                        else if self.cur_if < UNLESS_CODE { self.cur_if + 1 }
                                        else { -(self.cur_if - UNLESS_CODE + 1) };
                                }
                                CURRENT_IF_BRANCH_CODE => {
                                    self.cur_val = if self.if_limit == OR_CODE || self.if_limit == ELSE_CODE { 1 }
                                        else if self.if_limit == FI_CODE { -1 } else { 0 };
                                }
                                GLUE_STRETCH_ORDER_CODE | GLUE_SHRINK_ORDER_CODE => {
                                    self.scan_normal_glue();
                                    let q = self.cur_val;
                                    self.cur_val = if m == GLUE_STRETCH_ORDER_CODE { self.stretch_order(q) } else { self.shrink_order(q) };
                                    self.delete_glue_ref(q);
                                }
                                _ => {}
                            }
                            self.cur_val_level = INT_VAL;
                        }
                    } else {
                        self.cur_val = if self.cur_chr == GLUE_VAL { ZERO_GLUE } else { 0 };
                        let tx = self.scan_find_effective_tail();
                        if self.cur_chr == LAST_NODE_TYPE_CODE {
                            self.cur_val_level = INT_VAL;
                            if tx == self.head() || self.mode() == 0 { self.cur_val = -1; }
                        } else {
                            self.cur_val_level = self.cur_chr;
                        }
                        if !self.is_char_node(tx) && self.mode() != 0 {
                            match self.cur_chr {
                                INT_VAL => if self.ty(tx) == PENALTY_NODE { self.cur_val = self.penalty(tx); },
                                DIMEN_VAL => if self.ty(tx) == KERN_NODE { self.cur_val = self.width(tx); },
                                GLUE_VAL => if self.ty(tx) == GLUE_NODE {
                                    self.cur_val = self.glue_ptr(tx);
                                    if self.subtype(tx) == MU_GLUE { self.cur_val_level = MU_VAL; }
                                },
                                LAST_NODE_TYPE_CODE => self.cur_val = if self.ty(tx) <= UNSET_NODE { self.ty(tx) + 1 } else { UNSET_NODE + 2 },
                                _ => {}
                            }
                        } else if self.mode() == VMODE && tx == self.head() {
                            match self.cur_chr {
                                INT_VAL => self.cur_val = self.last_penalty,
                                DIMEN_VAL => self.cur_val = self.last_kern,
                                GLUE_VAL => if self.last_glue != MAX_HALFWORD { self.cur_val = self.last_glue; },
                                LAST_NODE_TYPE_CODE => self.cur_val = self.last_node_type,
                                _ => {}
                            }
                        }
                    }
                }
                IGNORE_SPACES => if self.cur_chr == 1 { self.scan_reset_primitive(); continue 'restart; },
                _ => self.scan_cannot_use_after_the(level),
            }
            break;
        }
        while self.cur_val_level > level {
            if self.cur_val_level == GLUE_VAL { self.cur_val = self.width(self.cur_val); }
            else if self.cur_val_level == MU_VAL { self.mu_error(); }
            self.cur_val_level -= 1;
        }
        if negative {
            if self.cur_val_level >= GLUE_VAL { self.cur_val = self.new_spec(self.cur_val); self.scan_negate_glue(); }
            else { self.cur_val = self.cur_val.wrapping_neg(); }
        } else if self.cur_val_level >= GLUE_VAL && self.cur_val_level <= MU_VAL {
            self.add_glue_ref(self.cur_val);
        }
    }

    fn scan_negate_glue(&mut self) {
        let q = self.cur_val;
        self.set_width(q, self.width(q).wrapping_neg());
        self.set_stretch(q, self.stretch(q).wrapping_neg());
        self.set_shrink(q, self.shrink(q).wrapping_neg());
    }

    #[inline]
    fn scan_find_effective_tail(&mut self) -> i32 {
        let mut tx = self.tail();
        if !self.is_char_node(tx) && self.ty(tx) == MATH_NODE && self.subtype(tx) == END_M_CODE {
            let mut r = self.head();
            let mut q;
            loop { q = r; r = self.link(q); if r == tx { break; } }
            tx = q;
        }
        tx
    }

    fn scan_reset_primitive(&mut self) {
        self.get_token();
        self.cur_cs = self.prim_lookup(if self.cur_cs < HASH_BASE { self.cur_cs - SINGLE_BASE } else { self.text(self.cur_cs) });
        if self.cur_cs != UNDEFINED_PRIMITIVE {
            self.cur_cmd = self.prim_eq_type(self.cur_cs);
            self.cur_chr = self.prim_equiv(self.cur_cs);
            self.cur_cs += PRIM_EQTB_BASE;
            self.cur_tok = CS_TOKEN_FLAG + self.cur_cs;
        } else {
            self.cur_cmd = RELAX; self.cur_chr = 0;
            self.cur_tok = CS_TOKEN_FLAG + FROZEN_RELAX; self.cur_cs = FROZEN_RELAX;
        }
    }

    #[cold]
    fn scan_cannot_use_after_the(&mut self, level: i32) {
        self.print_err_s(b"You can't use `");
        self.print_cmd_chr(self.cur_cmd, self.cur_chr);
        self.print_s(b"' after ");
        self.print_esc_s(b"the");
        self.help(&[b"I'm forgetting what you said and using zero instead."]);
        self.error();
        self.scanned_result(0, if level != TOK_VAL { DIMEN_VAL } else { INT_VAL });
    }

    #[cold]
    fn scan_date_read(&mut self, m: i32) { self.checkpoint_date_read(m); }

    #[cold]
    fn scan_volatile_read(&mut self) {
        self.host.world.mark_taint_because(Taint::Hard, "\\pdfelapsedtime or \\pdfrandomseed was read");
    }

    fn scan_bounded_int(&mut self, max: i32, err: &[u8], help: &'static [u8]) {
        self.scan_int();
        if self.cur_val < 0 || self.cur_val > max {
            self.print_err_s(err);
            self.help(&[help, b"I changed this one to zero."]);
            self.int_error(self.cur_val);
            self.cur_val = 0;
        }
    }

    /// §459
    pub fn scan_eight_bit_int(&mut self) {
        self.scan_bounded_int(255, b"Bad register code", b"A register number must be between 0 and 255.");
    }

    /// §460
    pub fn scan_char_num(&mut self) {
        self.scan_bounded_int(255, b"Bad character code", b"A character number must be between 0 and 255.");
    }

    /// §461
    pub fn scan_four_bit_int(&mut self) {
        self.scan_bounded_int(15, b"Bad number", b"Since I expected to read a number between 0 and 15,");
    }

    /// §462
    pub fn scan_fifteen_bit_int(&mut self) {
        self.scan_bounded_int(0o77777, b"Bad mathchar", b"A mathchar number must be between 0 and 32767.");
    }

    /// §463
    pub fn scan_twenty_seven_bit_int(&mut self) {
        self.scan_bounded_int(0o777777777, b"Bad delimiter code", b"A numeric delimiter code must be between 0 and 2^{27}-1.");
    }

    #[inline(always)]
    fn scan_sign(&mut self) -> bool {
        let mut negative = false;
        loop {
            loop { self.get_x_token(); if self.cur_cmd != SPACER { break; } }
            if self.cur_tok == OTHER_TOKEN + b'-' as i32 { negative = !negative; self.cur_tok = OTHER_TOKEN + b'+' as i32; }
            if self.cur_tok != OTHER_TOKEN + b'+' as i32 { break; }
        }
        negative
    }

    #[inline(always)]
    fn scan_optional_space(&mut self) {
        self.get_x_token();
        if self.cur_cmd != SPACER { self.back_input(); }
    }

    /// §466
    pub fn scan_int(&mut self) { self.scan_int_general::<false>(); }

    #[inline]
    pub fn scan_int_keeping_next(&mut self) { self.scan_int_general::<true>(); }

    #[inline]
    pub fn scan_int_from_cur_tok<const KEEP: bool>(&mut self) {
        self.radix = 10;
        self.cur_val = 0;
        self.scan_int_accumulate::<KEEP>(214748364, true);
    }

    #[inline]
    pub fn scan_int_digit_may_skip_level(&self) -> bool {
        (self.cur_tok - ZERO_TOKEN) as u32 <= 9 && self.input_ptr <= self.max_in_stack && self.scan_may_leave_out_levels()
    }

    #[inline(always)]
    fn scan_may_leave_out_levels(&self) -> bool { self.v_webmem.fine == 0 }

    #[inline(always)]
    fn scan_int_general<const KEEP: bool>(&mut self) {
        self.radix = 0;
        let negative = self.scan_sign();
        'restart: loop {
            if self.cur_tok == ALPHA_TOKEN {
                self.get_token();
                if self.cur_tok < CS_TOKEN_FLAG {
                    self.cur_val = self.cur_chr;
                    if self.cur_cmd <= RIGHT_BRACE {
                        if self.cur_cmd == RIGHT_BRACE { self.align_state += 1; } else { self.align_state -= 1; }
                    }
                } else if self.cur_tok < CS_TOKEN_FLAG + SINGLE_BASE {
                    self.cur_val = self.cur_tok - CS_TOKEN_FLAG - ACTIVE_BASE;
                } else {
                    self.cur_val = self.cur_tok - CS_TOKEN_FLAG - SINGLE_BASE;
                }
                if self.cur_val > 255 {
                    self.print_err_s(b"Improper alphabetic constant");
                    self.help(&[
                        b"A one-character control sequence belongs after a ` mark.",
                        b"So I'm essentially inserting \\0 here.",
                    ]);
                    self.cur_val = b'0' as i32;
                    self.back_error();
                } else {
                    self.scan_optional_space();
                }
            } else if self.cur_tok == CS_TOKEN_FLAG + FROZEN_PRIMITIVE {
                self.scan_reset_primitive();
                continue 'restart;
            } else if self.cur_cmd >= MIN_INTERNAL && self.cur_cmd <= MAX_INTERNAL {
                self.scan_something_internal(INT_VAL, false);
            } else {
                self.radix = 10;
                let mut m = 214748364;
                if self.cur_tok == OCTAL_TOKEN { self.radix = 8; m = 0o2000000000; self.get_x_token(); }
                else if self.cur_tok == HEX_TOKEN { self.radix = 16; m = 0o1000000000; self.get_x_token(); }
                self.cur_val = 0;
                self.scan_int_accumulate::<KEEP>(m, true);
            }
            break;
        }
        if negative { self.cur_val = self.cur_val.wrapping_neg(); }
    }

    #[inline(always)]
    fn scan_int_accumulate<const KEEP: bool>(&mut self, m: i32, mut vacuous: bool) {
        let mut OK_so_far = true;
        loop {
            let d = if self.cur_tok < ZERO_TOKEN + self.radix && self.cur_tok >= ZERO_TOKEN && self.cur_tok <= ZERO_TOKEN + 9 {
                self.cur_tok - ZERO_TOKEN
            } else if self.radix == 16 && self.cur_tok <= A_TOKEN + 5 && self.cur_tok >= A_TOKEN {
                self.cur_tok - A_TOKEN + 10
            } else if self.radix == 16 && self.cur_tok <= OTHER_A_TOKEN + 5 && self.cur_tok >= OTHER_A_TOKEN {
                self.cur_tok - OTHER_A_TOKEN + 10
            } else {
                break;
            };
            vacuous = false;
            if self.cur_val >= m && (self.cur_val > m || d > 7 || self.radix != 10) {
                if OK_so_far {
                    self.print_err_s(b"Number too big");
                    self.help(&[
                        b"I can only go up to 2147483647='17777777777=\"7FFFFFFF,",
                        b"so I'm using that number instead of yours.",
                    ]);
                    self.error();
                    self.cur_val = INFINITY;
                    OK_so_far = false;
                }
            } else {
                self.cur_val = self.cur_val * self.radix + d;
            }
            if self.radix == 10 && self.state() == TOKEN_LIST {
                let mut v = self.cur_val;
                loop {
                    let mut l = self.loc();
                    loop {
                        let d = self.toks[l] - ZERO_TOKEN;
                        if d as u32 > 9 || v >= m { break; }
                        v = v * 10 + d;
                        l += 1;
                    }
                    self.cur_val = v;
                    self.set_loc(l);
                    if KEEP && self.scan_may_leave_out_levels() {
                        if self.scan_int_next_may_stay(l) { return; }
                        if self.toks[l] == 0 && self.end_finished_list() && self.state() == TOKEN_LIST { continue; }
                    }
                    break;
                }
            }
            self.get_x_token();
        }
        if vacuous {
            self.print_err_s(b"Missing number, treated as zero");
            self.help(&[
                b"A number should have been here; I inserted `0'.",
                b"(If you can't figure out why I needed to see a number,",
                b"look up `weird error' in the index to The TeXbook.)",
            ]);
            self.back_error();
        } else if self.cur_cmd != SPACER {
            self.back_input();
        }
    }

    #[inline(always)]
    fn scan_int_next_may_stay(&mut self, l: i32) -> bool {
        let t = self.toks[l];
        if t < CS_TOKEN_FLAG {
            let c = t >> 8;
            if c == SPACER { self.set_loc(l + 1); return true; }
            (c == LETTER || c == OTHER_CHAR) && (t - ZERO_TOKEN) as u32 > 9
                && t != POINT_TOKEN && t != CONTINENTAL_POINT_TOKEN && self.input_ptr <= self.max_in_stack
        } else {
            let c = self.eq_type(t - CS_TOKEN_FLAG);
            c <= MAX_COMMAND && c != RELAX && (c < TAB_MARK || c > CAR_RET) && self.input_ptr <= self.max_in_stack
        }
    }

    #[inline]
    fn scan_coerce_glue(&mut self) {
        if self.cur_val_level >= GLUE_VAL {
            let v = self.width(self.cur_val);
            self.delete_glue_ref(self.cur_val);
            self.cur_val = v;
        }
    }

    #[inline]
    fn scan_dimen_in_pt(&mut self) -> Option<i32> {
        if self.state() != TOKEN_LIST || self.input_ptr >= self.max_in_stack || !self.scan_may_leave_out_levels() { return None; }
        let mut t = self.cur_tok;
        let is_point = |t: i32| t == POINT_TOKEN || t == CONTINENTAL_POINT_TOKEN;
        if (t - ZERO_TOKEN) as u32 > 9 && !is_point(t) { return None; }
        let (mut l, mut v) = (self.loc(), 0);
        while (t - ZERO_TOKEN) as u32 <= 9 {
            if v >= 214748364 { return None; }
            v = v * 10 + (t - ZERO_TOKEN);
            t = self.toks[l];
            l += 1;
        }
        let mut k = 0;
        if is_point(t) {
            loop {
                t = self.toks[l]; l += 1;
                let d = t - ZERO_TOKEN;
                if d as u32 > 9 { break; }
                if k < 17 { self.dig[k] = d; k += 1; }
            }
        }
        let unit_char = |t: i32, c: u8| (t >> 8 == LETTER || t >> 8 == OTHER_CHAR) && (t & 255 | 32) == c as i32;
        if !unit_char(t, b'p') || !unit_char(self.toks[l], b't') { return None; }
        self.set_loc(l + 1);
        self.cur_val = v;
        self.radix = 10;
        Some(self.round_decimals(k))
    }

    /// §474
    pub fn scan_dimen(&mut self, mu: bool, inf: bool, shortcut: bool) {
        let (mut f, mut in_pt, mut negative) = (0, false, false);
        self.arith_error = false;
        self.cur_order = NORMAL;
        'attach_sign: {
            if !shortcut {
                negative = self.scan_sign();
                if self.cur_cmd >= MIN_INTERNAL && self.cur_cmd <= MAX_INTERNAL {
                    if mu {
                        self.scan_something_internal(MU_VAL, false);
                        if self.cur_val_level != INT_VAL {
                            self.scan_coerce_glue();
                            if self.cur_val_level != MU_VAL { self.mu_error(); }
                            break 'attach_sign;
                        }
                    } else {
                        self.scan_something_internal(DIMEN_VAL, false);
                        if self.cur_val_level == DIMEN_VAL { break 'attach_sign; }
                    }
                } else if let Some(g) = if mu { None } else { self.scan_dimen_in_pt() } {
                    f = g; in_pt = true;
                } else {
                    if self.scan_int_digit_may_skip_level() {
                        self.scan_int_from_cur_tok::<false>();
                    } else {
                        self.back_input();
                        if self.cur_tok == CONTINENTAL_POINT_TOKEN { self.cur_tok = POINT_TOKEN; }
                        if self.cur_tok != POINT_TOKEN { self.scan_int(); } else { self.radix = 10; self.cur_val = 0; }
                    }
                    if self.cur_tok == CONTINENTAL_POINT_TOKEN { self.cur_tok = POINT_TOKEN; }
                    if self.radix == 10 && self.cur_tok == POINT_TOKEN {
                        let (mut k, mut p) = (0, NULL);
                        self.get_token();
                        loop {
                            self.get_x_token();
                            if self.cur_tok > ZERO_TOKEN + 9 || self.cur_tok < ZERO_TOKEN { break; }
                            if k < 17 {
                                let q = self.get_avail();
                                self.set_link(q, p);
                                self.set_info(q, self.cur_tok - ZERO_TOKEN);
                                p = q; k += 1;
                            }
                        }
                        for kk in (1..=k).rev() {
                            self.dig[kk - 1] = self.info(p);
                            let q = p; p = self.link(p); self.free_avail(q);
                        }
                        f = self.round_decimals(k);
                        if self.cur_cmd != SPACER { self.back_input(); }
                    }
                }
            }
            if self.cur_val < 0 { negative = !negative; self.cur_val = self.cur_val.wrapping_neg(); }
            'done: {
                'attach_fraction: {
                    if in_pt { break 'attach_fraction; }
                    if inf && self.scan_keyword(b"fil") {
                        self.cur_order = FIL;
                        while self.scan_keyword(b"l") {
                            if self.cur_order == FILLL {
                                self.print_err_s(b"Illegal unit of measure (");
                                self.print_s(b"replaced by filll)");
                                self.help(&[b"I dddon't go any higher than filll."]);
                                self.error();
                            } else {
                                self.cur_order += 1;
                            }
                        }
                        break 'attach_fraction;
                    }
                    let save_cur_val = self.cur_val;
                    loop { self.get_x_token(); if self.cur_cmd != SPACER { break; } }
                    'not_found: {
                        let v = if self.cur_cmd < MIN_INTERNAL || self.cur_cmd > MAX_INTERNAL {
                            self.back_input();
                            if mu { break 'not_found; }
                            let v = if self.scan_keyword(b"em") {
                                if self.v_image.cm.rec != 0 { self.case_memo_font_unit(QUAD_CODE); }
                                self.quad(self.cur_font())
                            } else if self.scan_keyword(b"ex") {
                                if self.v_image.cm.rec != 0 { self.case_memo_font_unit(X_HEIGHT_CODE); }
                                self.x_height(self.cur_font())
                            } else if self.scan_keyword(b"px") {
                                if self.v_image.cm.rec != 0 { self.case_memo_read(crate::case_memo::RD_EQTB, DIMEN_BASE + PDF_PX_DIMEN_CODE); }
                                self.pdf_px_dimen()
                            } else {
                                break 'not_found;
                            };
                            self.scan_optional_space();
                            v
                        } else {
                            if mu {
                                self.scan_something_internal(MU_VAL, false);
                                self.scan_coerce_glue();
                                if self.cur_val_level != MU_VAL { self.mu_error(); }
                            } else {
                                self.scan_something_internal(DIMEN_VAL, false);
                            }
                            self.cur_val
                        };
                        let y = self.xn_over_d(v, f, 0o200000);
                        self.cur_val = self.nx_plus_y(save_cur_val, v, y);
                        break 'attach_sign;
                    }
                    if mu {
                        if !self.scan_keyword(b"mu") {
                            self.print_err_s(b"Illegal unit of measure (");
                            self.print_s(b"mu inserted)");
                            self.help(&[
                                b"The unit of measurement in math glue must be mu.",
                                b"To recover gracefully from this error, it's best to",
                                b"delete the erroneous units; e.g., type `2' to delete",
                                b"two letters. (See Chapter 27 of The TeXbook.)",
                            ]);
                            self.error();
                        }
                        break 'attach_fraction;
                    }
                    if self.scan_keyword(b"true") {
                        if self.v_image.cm.rec != 0 { self.cm_abort("true units"); }
                        self.prepare_mag();
                        if self.mag() != 1000 {
                            self.cur_val = self.xn_over_d(self.cur_val, 1000, self.mag());
                            f = ((1000 * f as i64 + 65536 * self.remainder as i64) / self.mag() as i64) as i32;
                            self.cur_val = self.cur_val.wrapping_add(f / 0o200000);
                            f %= 0o200000;
                        }
                    }
                    if self.scan_keyword(b"pt") { break 'attach_fraction; }
                    let units: &[(&[u8], i32, i32)] = &[
                        (b"in", 7227, 100), (b"pc", 12, 1), (b"cm", 7227, 254), (b"mm", 7227, 2540),
                        (b"bp", 7227, 7200), (b"dd", 1238, 1157), (b"cc", 14856, 1157), (b"nd", 685, 642), (b"nc", 1370, 107),
                    ];
                    let mut matched = None;
                    for &(u, num, denom) in units {
                        if self.scan_keyword(u) { matched = Some((num, denom)); break; }
                    }
                    if let Some((num, denom)) = matched {
                        self.cur_val = self.xn_over_d(self.cur_val, num, denom);
                        f = (num * f + 0o200000 * self.remainder) / denom;
                        self.cur_val = self.cur_val.wrapping_add(f / 0o200000);
                        f %= 0o200000;
                    } else if self.scan_keyword(b"sp") {
                        break 'done;
                    } else {
                        self.print_err_s(b"Illegal unit of measure (");
                        self.print_s(b"pt inserted)");
                        self.help(&[
                            b"Dimensions can be in units of em, ex, in, pt, pc,",
                            b"cm, mm, dd, cc, nd, nc, bp, or sp; but yours is a new one!",
                            b"I'll assume that you meant to say pt, for printer's points.",
                            b"To recover gracefully from this error, it's best to",
                            b"delete the erroneous units; e.g., type `2' to delete",
                            b"two letters. (See Chapter 27 of The TeXbook.)",
                        ]);
                        self.error();
                    }
                }
                if self.cur_val >= 0o40000 { self.arith_error = true; } else { self.cur_val = self.cur_val * UNITY + f; }
            }
            self.scan_optional_space();
        }
        if self.cur_val == i32::MIN { self.v_pack.word_wrapped = true; }
        if self.arith_error || abs(self.cur_val) >= 0o10000000000 {
            self.print_err_s(b"Dimension too large");
            self.help(&[
                b"I can't work with sizes bigger than about 19 feet.",
                b"Continue and I'll use the largest value I can.",
            ]);
            self.error();
            self.cur_val = MAX_DIMEN;
            self.arith_error = false;
        }
        if negative { self.cur_val = self.cur_val.wrapping_neg(); }
    }

    /// §487
    pub fn scan_glue(&mut self, level: i32) {
        let mu = level == MU_VAL;
        let negative = self.scan_sign();
        if self.cur_cmd >= MIN_INTERNAL && self.cur_cmd <= MAX_INTERNAL {
            self.scan_something_internal(level, negative);
            if self.cur_val_level >= GLUE_VAL {
                if self.cur_val_level != level { self.mu_error(); }
                return;
            }
            if self.cur_val_level == INT_VAL { self.scan_dimen(mu, false, true); }
            else if level == MU_VAL { self.mu_error(); }
        } else {
            self.back_input();
            self.scan_dimen(mu, false, false);
            if negative { self.cur_val = self.cur_val.wrapping_neg(); }
        }
        let q = self.new_spec(ZERO_GLUE);
        self.set_width(q, self.cur_val);
        if self.scan_keyword(b"plus") {
            self.scan_dimen(mu, true, false);
            self.set_stretch(q, self.cur_val);
            self.set_stretch_order(q, self.cur_order);
        }
        if self.scan_keyword(b"minus") {
            self.scan_dimen(mu, true, false);
            self.set_shrink(q, self.cur_val);
            self.set_shrink_order(q, self.cur_order);
        }
        self.cur_val = q;
    }

    /// §489
    pub fn scan_rule_spec(&mut self) -> i32 {
        let q = self.new_rule();
        if self.cur_cmd == VRULE { self.set_width(q, DEFAULT_RULE); }
        else { self.set_height(q, DEFAULT_RULE); self.set_depth(q, 0); }
        loop {
            if self.scan_keyword(b"width") { self.scan_normal_dimen(); self.set_width(q, self.cur_val); }
            else if self.scan_keyword(b"height") { self.scan_normal_dimen(); self.set_height(q, self.cur_val); }
            else if self.scan_keyword(b"depth") { self.scan_normal_dimen(); self.set_depth(q, self.cur_val); }
            else { break; }
        }
        q
    }
}
