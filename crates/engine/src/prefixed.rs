//! §1386-1476 Part 49: mode-independent processing.
//! DROPPED §1427 (compile-time capacities) and §1402 MLTeX `\charsubdef`.
#![forbid(unsafe_code)]
#![deny(unreachable_patterns, unused_variables)]
#![allow(non_snake_case, unused_mut, unused_imports)]

use crate::access::*;
use crate::consts::*;
use crate::host::*;
use crate::raw::*;
use crate::state::*;

impl Tex {
    /// §430 Get the next non-blank non-relax non-call token.
    #[inline(always)]
    fn prefixed_next_non_blank_non_relax(&mut self) {
        loop {
            self.get_x_token();
            if self.cur_cmd != SPACER && self.cur_cmd != RELAX { break; }
        }
    }

    /// §75 Initialize print `selector` from `interaction`.
    #[inline(always)]
    fn prefixed_init_selector(&mut self) {
        self.selector = if self.interaction == BATCH_MODE { NO_PRINT } else { TERM_ONLY };
    }

    /// §1932 Adjust `selector` based on `show_stream`.
    #[inline(always)]
    fn prefixed_adjust_selector_for_show_stream(&mut self) {
        let s = self.show_stream();
        if s >= 0 && s < NO_PRINT && self.write_open[s] { self.selector = s; }
    }

    /// §1389
    pub fn prefixed_command(&mut self) {
        let mut a = 0;
        while self.cur_cmd == PREFIX {
            if a & self.cur_chr == 0 { a += self.cur_chr; }
            self.prefixed_next_non_blank_non_relax();
            if self.cur_cmd <= MAX_NON_PREFIXED_COMMAND {
                self.print_err_s(b"You can't use a prefix with `");
                self.print_cmd_chr(self.cur_cmd, self.cur_chr);
                self.print_char(b'\'' as i32);
                self.help(&[b"I'll pretend you didn't say \\long or \\outer or \\global."]);
                if self.eTeX_ex() {
                    self.set_help_line(0, b"I'll pretend you didn't say \\long or \\outer or \\global or \\protected.");
                }
                self.back_error();
                return;
            }
            if self.tracing_commands() > 2 && self.eTeX_ex() { self.show_cur_cmd_chr(); }
        }
        let j = if a >= 8 { a -= 8; PROTECTED_TOKEN } else { 0 };
        if self.cur_cmd != DEF && (a % 4 != 0 || j != 0) {
            self.print_err_s(b"You can't use `");
            self.print_esc_s(b"long");
            self.print_s(b"' or `");
            self.print_esc_s(b"outer");
            self.help(&[b"I'll pretend you didn't say \\long or \\outer here."]);
            if self.eTeX_ex() {
                self.set_help_line(0, b"I'll pretend you didn't say \\long or \\outer or \\protected here.");
                self.print_s(b"' or `");
                self.print_esc_s(b"protected");
            }
            self.print_s(b"' with `");
            self.print_cmd_chr(self.cur_cmd, self.cur_chr);
            self.print_char(b'\'' as i32);
            self.error();
        }
        if self.global_defs() != 0 {
            if self.global_defs() < 0 { if a >= 4 { a -= 4; } }
            else if a < 4 { a += 4; }
        }
        match self.cur_cmd {
            DEF => {
                if odd(self.cur_chr) && a < 4 && self.global_defs() >= 0 { a += 4; }
                let e = self.cur_chr >= 2;
                self.get_r_token();
                let p = self.cur_cs;
                self.v_image.ck.edef = e;
                self.scan_toks_prefixed(true, e, j);
                self.define(a, p, CALL + (a % 4), self.def_ref);
            }
            LET => {
                let n = self.cur_chr;
                self.get_r_token();
                let p = self.cur_cs;
                if n == NORMAL {
                    loop { self.get_token(); if self.cur_cmd != SPACER { break; } }
                    if self.cur_tok == OTHER_TOKEN + b'=' as i32 {
                        self.get_token();
                        if self.cur_cmd == SPACER { self.get_token(); }
                    }
                } else {
                    self.get_token();
                    let q = self.cur_tok;
                    self.get_token();
                    self.back_input();
                    self.cur_tok = q;
                    self.back_input();
                }
                if self.cur_cmd >= CALL {
                    self.add_token_ref(self.cur_chr);
                } else if (self.cur_cmd == REGISTER || self.cur_cmd == TOKS_REGISTER)
                    && (self.cur_chr < MEM_BOT || self.cur_chr > LO_MEM_STAT_MAX)
                {
                    self.add_sa_ref(self.cur_chr);
                }
                self.define(a, p, self.cur_cmd, self.cur_chr);
            }
            _ => if !self.prefixed_other(a) { return; },
        }
        if self.v_image.ck.pending != 0 { self.checkpoint_after_prefixed(); }
        if self.after_token != 0 {
            self.cur_tok = self.after_token;
            self.back_input();
            self.after_token = 0;
        }
    }

    /// §1389 assignments other than `\def` and `\let`. False for §1430 exit without §1447.
    #[inline(never)]
    fn prefixed_other(&mut self, a: i32) -> bool {
        'done: {
            match self.cur_cmd {
                SET_FONT => self.define(a, CUR_FONT_LOC, DATA, self.cur_chr),
                SHORTHAND_DEF => {
                    let n = self.cur_chr;
                    self.get_r_token();
                    let p = self.cur_cs;
                    self.define(a, p, RELAX, 256);
                    self.scan_optional_equals();
                    match n {
                        CHAR_DEF_CODE => { self.scan_char_num(); self.define(a, p, CHAR_GIVEN, self.cur_val); }
                        MATH_CHAR_DEF_CODE => { self.scan_fifteen_bit_int(); self.define(a, p, MATH_GIVEN, self.cur_val); }
                        _ => {
                            self.scan_register_num();
                            if self.cur_val > 255 {
                                let mut j = n - COUNT_DEF_CODE;
                                if j > MU_VAL { j = TOK_VAL; }
                                self.find_sa_element(j, self.cur_val, true);
                                self.add_sa_ref(self.cur_ptr);
                                let cmd = if j == TOK_VAL { TOKS_REGISTER } else { REGISTER };
                                self.define(a, p, cmd, self.cur_ptr);
                            } else {
                                match n {
                                    COUNT_DEF_CODE => self.define(a, p, ASSIGN_INT, COUNT_BASE + self.cur_val),
                                    DIMEN_DEF_CODE => self.define(a, p, ASSIGN_DIMEN, SCALED_BASE + self.cur_val),
                                    SKIP_DEF_CODE => self.define(a, p, ASSIGN_GLUE, SKIP_BASE + self.cur_val),
                                    MU_SKIP_DEF_CODE => self.define(a, p, ASSIGN_MU_GLUE, MU_SKIP_BASE + self.cur_val),
                                    TOKS_DEF_CODE => self.define(a, p, ASSIGN_TOKS, TOKS_BASE + self.cur_val),
                                    _ => {}
                                }
                            }
                        }
                    }
                }
                READ_TO_CS => {
                    let j = self.cur_chr;
                    self.scan_int();
                    let n = self.cur_val;
                    if !self.scan_keyword(b"to") {
                        self.print_err_s(b"Missing `to' inserted");
                        self.help(&[
                            b"You should have said `\\read<number> to \\cs'.",
                            b"I'm going to look for the \\cs now.",
                        ]);
                        self.error();
                    }
                    self.get_r_token();
                    let p = self.cur_cs;
                    self.read_toks(n, p, j);
                    self.define(a, p, CALL, self.cur_val);
                }
                TOKS_REGISTER | ASSIGN_TOKS => {
                    let mut q = self.cur_cs;
                    let mut e = false;
                    if self.cur_cmd == TOKS_REGISTER {
                        if self.cur_chr == MEM_BOT {
                            self.scan_register_num();
                            if self.cur_val > 255 {
                                self.find_sa_element(TOK_VAL, self.cur_val, true);
                                self.cur_chr = self.cur_ptr;
                                e = true;
                            } else {
                                self.cur_chr = TOKS_BASE + self.cur_val;
                            }
                        } else {
                            e = true;
                        }
                    }
                    let p = self.cur_chr;
                    self.scan_optional_equals();
                    self.prefixed_next_non_blank_non_relax();
                    if self.cur_cmd != LEFT_BRACE && (self.cur_cmd == TOKS_REGISTER || self.cur_cmd == ASSIGN_TOKS) {
                        q = if self.cur_cmd == TOKS_REGISTER {
                            if self.cur_chr == MEM_BOT {
                                self.scan_register_num();
                                if self.cur_val < 256 {
                                    self.equiv(TOKS_BASE + self.cur_val)
                                } else {
                                    self.find_sa_element(TOK_VAL, self.cur_val, false);
                                    if self.cur_ptr == NULL { NULL } else { self.sa_ptr(self.cur_ptr) }
                                }
                            } else {
                                self.sa_ptr(self.cur_chr)
                            }
                        } else {
                            self.equiv(self.cur_chr)
                        };
                        if q == NULL {
                            self.sa_define(a, e, p, NULL, p, UNDEFINED_CS, NULL);
                        } else {
                            self.add_token_ref(q);
                            self.sa_define(a, e, p, q, p, CALL, q);
                        }
                        break 'done;
                    }
                    self.back_input();
                    self.cur_cs = q;
                    self.scan_toks(false, false);
                    if self.tok_is_empty(self.def_ref) {
                        self.sa_define(a, e, p, NULL, p, UNDEFINED_CS, NULL);
                        self.flush_ref(self.def_ref);
                    } else {
                        if p == OUTPUT_ROUTINE_LOC && !e {
                            let d = self.tok_append(self.def_ref, RIGHT_BRACE_TOKEN + b'}' as i32);
                            self.def_ref = self.tok_prepend(d, LEFT_BRACE_TOKEN + b'{' as i32);
                        }
                        self.sa_define(a, e, p, self.def_ref, p, CALL, self.def_ref);
                    }
                }
                ASSIGN_INT => {
                    let p = self.cur_chr;
                    self.checkpoint_date_assigned(p);
                    self.scan_optional_equals();
                    self.scan_int();
                    self.word_define(a, p, self.cur_val);
                }
                ASSIGN_DIMEN => {
                    let p = self.cur_chr;
                    self.scan_optional_equals();
                    self.scan_normal_dimen();
                    self.word_define(a, p, self.cur_val);
                }
                ASSIGN_GLUE | ASSIGN_MU_GLUE => {
                    let (p, n) = (self.cur_chr, self.cur_cmd);
                    self.scan_optional_equals();
                    self.scan_glue(if n == ASSIGN_MU_GLUE { MU_VAL } else { GLUE_VAL });
                    self.trap_zero_glue();
                    self.define(a, p, GLUE_REF, self.cur_val);
                }
                DEF_CODE => {
                    let n = match self.cur_chr {
                        CAT_CODE_BASE => MAX_CHAR_CODE,
                        MATH_CODE_BASE => 0o100000,
                        SF_CODE_BASE => 0o77777,
                        DEL_CODE_BASE => 0o77777777,
                        _ => 255,
                    };
                    let mut p = self.cur_chr;
                    self.scan_char_num();
                    p += self.cur_val;
                    self.scan_optional_equals();
                    self.scan_int();
                    if (self.cur_val < 0 && p < DEL_CODE_BASE) || self.cur_val > n {
                        self.print_err_s(b"Invalid code (");
                        self.print_int(self.cur_val);
                        self.print_s(if p < DEL_CODE_BASE { b"), should be in the range 0.." } else { b"), should be at most " });
                        self.print_int(n);
                        self.help(&[b"I'm going to use 0 instead of that illegal code value."]);
                        self.error();
                        self.cur_val = 0;
                    }
                    if p < DEL_CODE_BASE { self.define(a, p, DATA, self.cur_val); }
                    else { self.word_define(a, p, self.cur_val); }
                }
                DEF_FAMILY => {
                    let mut p = self.cur_chr;
                    self.scan_four_bit_int();
                    p += self.cur_val;
                    self.scan_optional_equals();
                    self.scan_font_ident();
                    self.define(a, p, DATA, self.cur_val);
                }
                REGISTER | ADVANCE | MULTIPLY | DIVIDE => self.do_register_command(a),
                SET_BOX => {
                    self.scan_register_num();
                    let n = (if a >= 4 { GLOBAL_BOX_FLAG } else { BOX_FLAG }) + self.cur_val;
                    self.scan_optional_equals();
                    if self.set_box_allowed {
                        self.scan_box(n);
                    } else {
                        self.print_err_s(b"Improper ");
                        self.print_esc_s(b"setbox");
                        self.help(&[
                            b"Sorry, \\setbox is not allowed after \\halign in a display,",
                            b"or between \\accent and an accented character.",
                        ]);
                        self.error();
                    }
                }
                SET_AUX => self.alter_aux(),
                SET_PREV_GRAF => self.alter_prev_graf(),
                SET_PAGE_DIMEN => self.alter_page_so_far(),
                SET_PAGE_INT => self.alter_integer(),
                SET_BOX_DIMEN => self.alter_box_dimen(),
                SET_SHAPE => {
                    let q = self.cur_chr;
                    self.scan_optional_equals();
                    self.scan_int();
                    let n = self.cur_val;
                    let p = if n <= 0 {
                        NULL
                    } else if q > PAR_SHAPE_LOC {
                        let k = self.cur_val / 2 + 1;
                        let p = self.get_node((2 * k as i64 + 1).min(i32::MAX as i64) as i32);
                        self.set_info(p, k);
                        self.mem[p + 1].set_int(n);
                        for j in (p + 2)..=(p + n + 1) { self.scan_int(); self.mem[j].set_int(self.cur_val); }
                        if !odd(n) { self.mem[p + n + 2].set_int(0); }
                        p
                    } else {
                        let p = self.get_node((2 * n as i64 + 1).min(i32::MAX as i64) as i32);
                        self.set_info(p, n);
                        for j in 1..=n {
                            self.scan_normal_dimen();
                            self.mem[p + 2 * j - 1].set_sc(self.cur_val);
                            self.scan_normal_dimen();
                            self.mem[p + 2 * j].set_sc(self.cur_val);
                        }
                        p
                    };
                    self.define(a, q, SHAPE_REF, p);
                }
                HYPH_DATA => {
                    if self.cur_chr == 1 {
                        if self.ini_version { self.new_patterns(); break 'done; }
                        self.print_err_s(b"Patterns can be loaded only by INITEX");
                        self.help(&[]);
                        self.error();
                        loop { self.get_token(); if self.cur_cmd == RIGHT_BRACE { break; } }
                        return false;
                    } else {
                        self.new_hyph_exceptions();
                        break 'done;
                    }
                }
                ASSIGN_FONT_DIMEN => {
                    self.find_font_dimen(true);
                    let k = self.cur_val;
                    self.scan_optional_equals();
                    self.scan_normal_dimen();
                    self.font_info[k].set_sc(self.cur_val);
                }
                ASSIGN_FONT_INT => {
                    let n = self.cur_chr;
                    self.scan_font_ident();
                    let f = self.cur_val;
                    if n == NO_LIG_CODE {
                        self.set_no_ligatures(f);
                    } else if n < LP_CODE_BASE {
                        self.scan_optional_equals();
                        self.scan_int();
                        if n == 0 { self.hyphen_char[f] = self.cur_val; } else { self.skew_char[f] = self.cur_val; }
                    } else {
                        self.scan_char_num();
                        let p = self.cur_val;
                        self.scan_optional_equals();
                        self.scan_int();
                        match n {
                            LP_CODE_BASE => self.set_lp_code(f, p, self.cur_val),
                            RP_CODE_BASE => self.set_rp_code(f, p, self.cur_val),
                            EF_CODE_BASE => self.set_ef_code(f, p, self.cur_val),
                            TAG_CODE => self.set_tag_code(f, p, self.cur_val),
                            KN_BS_CODE_BASE => self.set_kn_bs_code(f, p, self.cur_val),
                            ST_BS_CODE_BASE => self.set_st_bs_code(f, p, self.cur_val),
                            SH_BS_CODE_BASE => self.set_sh_bs_code(f, p, self.cur_val),
                            KN_BC_CODE_BASE => self.set_kn_bc_code(f, p, self.cur_val),
                            KN_AC_CODE_BASE => self.set_kn_ac_code(f, p, self.cur_val),
                            _ => {}
                        }
                    }
                }
                DEF_FONT => self.new_font(a),
                LETTERSPACE_FONT => self.new_letterspaced_font(a),
                PDF_COPY_FONT => self.make_font_copy(a),
                SET_INTERACTION => self.new_interaction(),
                _ => self.confusion(b"prefix"),
            }
        }
        true
    }

    /// §1393
    pub fn get_r_token(&mut self) {
        loop {
            loop { self.get_token(); if self.cur_tok != SPACE_TOKEN { break; } }
            if self.cur_cs == 0 || self.cur_cs > self.eqtb_top
                || (self.cur_cs > FROZEN_CONTROL_SEQUENCE && self.cur_cs <= EQTB_SIZE)
            {
                self.get_r_token_missing_cs();
                continue;
            }
            break;
        }
    }

    #[cold]
    #[inline(never)]
    fn get_r_token_missing_cs(&mut self) {
        self.print_err_s(b"Missing control sequence inserted");
        self.help(&[
            b"Please don't say `\\def cs{...}', say `\\def\\cs{...}'.",
            b"I've inserted an inaccessible control sequence so that your",
            b"definition will be completed without mixing me up too badly.",
            b"You can recover graciously from this error, if you're",
            b"careful; see exercise 27.2 in The TeXbook.",
        ]);
        if self.cur_cs == 0 { self.back_input(); }
        self.cur_tok = CS_TOKEN_FLAG + FROZEN_PROTECTION;
        self.ins_error();
    }

    /// §1407
    pub fn trap_zero_glue(&mut self) {
        if self.width(self.cur_val) == 0 && self.stretch(self.cur_val) == 0 && self.shrink(self.cur_val) == 0 {
            self.add_glue_ref(ZERO_GLUE);
            self.delete_glue_ref(self.cur_val);
            self.cur_val = ZERO_GLUE;
        }
    }

    /// §1414
    pub fn do_register_command(&mut self, a: i32) {
        let (mut l, mut s, mut w, mut e) = (0, 0, 0, false);
        let mut q = self.cur_cmd;
        let p: i32;
        'found: {
            if q != REGISTER {
                self.get_x_token();
                if self.cur_cmd >= ASSIGN_INT && self.cur_cmd <= ASSIGN_MU_GLUE {
                    l = self.cur_chr;
                    p = self.cur_cmd - ASSIGN_INT;
                    self.checkpoint_date_changed(l);
                    break 'found;
                }
                if self.cur_cmd != REGISTER {
                    self.print_err_s(b"You can't use `");
                    self.print_cmd_chr(self.cur_cmd, self.cur_chr);
                    self.print_s(b"' after ");
                    self.print_cmd_chr(q, 0);
                    self.help(&[b"I'm forgetting what you said and not changing anything."]);
                    self.error();
                    return;
                }
            }
            if self.cur_chr < MEM_BOT || self.cur_chr > LO_MEM_STAT_MAX {
                l = self.cur_chr; p = self.sa_type(l); e = true;
            } else {
                p = self.cur_chr - MEM_BOT;
                self.scan_register_num();
                if self.cur_val > 255 {
                    self.find_sa_element(p, self.cur_val, true);
                    l = self.cur_ptr; e = true;
                } else {
                    match p {
                        INT_VAL => l = self.cur_val + COUNT_BASE,
                        DIMEN_VAL => l = self.cur_val + SCALED_BASE,
                        GLUE_VAL => l = self.cur_val + SKIP_BASE,
                        MU_VAL => l = self.cur_val + MU_SKIP_BASE,
                        _ => {}
                    }
                }
            }
        }
        if p < GLUE_VAL { w = if e { self.sa_int(l) } else { self.eqtb[l].int() }; }
        else { s = if e { self.sa_ptr(l) } else { self.equiv(l) }; }
        if q == REGISTER { self.scan_optional_equals(); } else { let _ = self.scan_keyword(b"by"); }
        self.arith_error = false;
        if q < MULTIPLY {
            if p < GLUE_VAL {
                if p == INT_VAL { self.scan_int(); } else { self.scan_normal_dimen(); }
                if q == ADVANCE { self.cur_val = self.add32(self.cur_val, w); }
            } else {
                self.scan_glue(p);
                if q == ADVANCE {
                    q = self.new_spec(self.cur_val);
                    let r = s;
                    self.delete_glue_ref(self.cur_val);
                    let v = self.add32(self.width(q), self.width(r));
                    self.set_width(q, v);
                    if self.stretch(q) == 0 { self.set_stretch_order(q, NORMAL); }
                    if self.stretch_order(q) == self.stretch_order(r) {
                        let v = self.add32(self.stretch(q), self.stretch(r));
                        self.set_stretch(q, v);
                    } else if self.stretch_order(q) < self.stretch_order(r) && self.stretch(r) != 0 {
                        self.set_stretch(q, self.stretch(r));
                        self.set_stretch_order(q, self.stretch_order(r));
                    }
                    if self.shrink(q) == 0 { self.set_shrink_order(q, NORMAL); }
                    if self.shrink_order(q) == self.shrink_order(r) {
                        let v = self.add32(self.shrink(q), self.shrink(r));
                        self.set_shrink(q, v);
                    } else if self.shrink_order(q) < self.shrink_order(r) && self.shrink(r) != 0 {
                        self.set_shrink(q, self.shrink(r));
                        self.set_shrink_order(q, self.shrink_order(r));
                    }
                    self.cur_val = q;
                }
            }
        } else {
            self.scan_int();
            if p < GLUE_VAL {
                self.cur_val = if q == MULTIPLY {
                    if p == INT_VAL { self.mult_integers(w, self.cur_val) } else { self.nx_plus_y(w, self.cur_val, 0) }
                } else {
                    self.x_over_n(w, self.cur_val)
                };
            } else {
                let r = self.new_spec(s);
                let op = |t: &mut Self, x: i32| if q == MULTIPLY { t.nx_plus_y(x, t.cur_val, 0) } else { t.x_over_n(x, t.cur_val) };
                let v = op(self, self.width(s)); self.set_width(r, v);
                let v = op(self, self.stretch(s)); self.set_stretch(r, v);
                let v = op(self, self.shrink(s)); self.set_shrink(r, v);
                self.cur_val = r;
            }
        }
        if self.arith_error {
            self.print_err_s(b"Arithmetic overflow");
            self.help(&[
                b"I can't carry out that multiplication or division,",
                b"since the result is out of range.",
            ]);
            if p >= GLUE_VAL { self.delete_glue_ref(self.cur_val); }
            self.error();
            return;
        }
        if p < GLUE_VAL {
            self.sa_word_define(a, e, l, self.cur_val);
        } else {
            self.trap_zero_glue();
            self.sa_define(a, e, l, self.cur_val, l, GLUE_REF, self.cur_val);
        }
    }

    /// §1421
    pub fn alter_aux(&mut self) {
        if self.cur_chr != abs(self.mode()) {
            self.report_illegal_case();
        } else {
            let c = self.cur_chr;
            self.scan_optional_equals();
            if c == VMODE {
                self.scan_normal_dimen();
                self.set_prev_depth(self.cur_val);
            } else {
                self.scan_int();
                if self.cur_val <= 0 || self.cur_val > 32767 {
                    self.print_err_s(b"Bad space factor");
                    self.help(&[b"I allow only values in the range 1..32767 here."]);
                    self.int_error(self.cur_val);
                } else {
                    self.set_space_factor(self.cur_val);
                }
            }
        }
    }

    /// §1422
    pub fn alter_prev_graf(&mut self) {
        self.nest[self.nest_ptr] = self.cur_list;
        let mut p = self.nest_ptr;
        while abs(self.nest[p].mode_field) != VMODE { p -= 1; }
        self.scan_optional_equals();
        self.scan_int();
        if self.cur_val < 0 {
            self.print_err_s(b"Bad ");
            self.print_esc_s(b"prevgraf");
            self.help(&[b"I allow only nonnegative values here."]);
            self.int_error(self.cur_val);
        } else {
            self.nest[p].pg_field = self.cur_val;
            self.cur_list = self.nest[self.nest_ptr];
        }
    }

    /// §1423
    pub fn alter_page_so_far(&mut self) {
        let c = self.cur_chr;
        self.scan_optional_equals();
        self.scan_normal_dimen();
        self.page_so_far[c] = self.cur_val as i64;
    }

    /// §1424
    pub fn alter_integer(&mut self) {
        let c = self.cur_chr;
        self.scan_optional_equals();
        self.scan_int();
        if c == 0 {
            self.dead_cycles = self.cur_val;
        } else if c == 2 {
            if self.cur_val < BATCH_MODE || self.cur_val > ERROR_STOP_MODE {
                self.print_err_s(b"Bad interaction mode");
                self.help(&[
                    b"Modes are 0=batch, 1=nonstop, 2=scroll, and",
                    b"3=errorstop. Proceed, and I'll ignore this case.",
                ]);
                self.int_error(self.cur_val);
            } else {
                self.cur_chr = self.cur_val;
                self.new_interaction();
            }
        } else {
            self.insert_penalties = self.cur_val as i64;
        }
    }

    /// §1425
    pub fn alter_box_dimen(&mut self) {
        let c = self.cur_chr;
        self.scan_register_num();
        let b = self.fetch_box();
        self.scan_optional_equals();
        self.scan_normal_dimen();
        if b != NULL { self.mem[b + c].set_sc(self.cur_val); }
    }

    /// §1435
    pub fn new_font(&mut self, a: i32) {
        if self.job_name == 0 { self.open_log_file(); }
        self.get_r_token();
        let u = self.cur_cs;
        let t = if u >= HASH_BASE {
            self.text(u)
        } else if u >= SINGLE_BASE {
            if u == NULL_CS { S_FONT } else { u - SINGLE_BASE }
        } else {
            let old_setting = self.selector;
            self.selector = NEW_STRING;
            self.print_s(b"FONT");
            self.print(u - ACTIVE_BASE);
            self.selector = old_setting;
            self.str_room(1);
            self.make_string()
        };
        self.define(a, u, SET_FONT, NULL_FONT);
        self.scan_optional_equals();
        self.scan_file_name();
        self.name_in_progress = true;
        let s = if self.scan_keyword(b"at") {
            self.scan_normal_dimen();
            if self.cur_val <= 0 || self.cur_val >= 0o1000000000 {
                self.print_err_s(b"Improper `at' size (");
                self.print_scaled(self.cur_val);
                self.print_s(b"pt), replaced by 10pt");
                self.help(&[
                    b"I can only handle fonts at positive sizes that are",
                    b"less than 2048pt, so I've changed what you said to 10pt.",
                ]);
                self.error();
                10 * UNITY
            } else {
                self.cur_val
            }
        } else if self.scan_keyword(b"scaled") {
            self.scan_int();
            if self.cur_val <= 0 || self.cur_val > 32768 {
                self.print_err_s(b"Illegal magnification has been changed to 1000");
                self.help(&[b"The magnification ratio must be between 1 and 32768."]);
                self.int_error(self.cur_val);
                -1000
            } else {
                self.cur_val.wrapping_neg()
            }
        } else {
            -1000
        };
        self.name_in_progress = false;
        let mut f = FONT_BASE + 1;
        'common_ending: {
            let font_end = self.font_ptr;
            while f <= font_end {
                if self.str_eq_str(self.font_name[f], self.cur_name)
                    && self.str_eq_str(self.font_area[f], self.cur_area)
                    && self.pdf_font_step[f] == 0
                {
                    if s > 0 {
                        if s == self.font_size[f] { break 'common_ending; }
                    } else {
                        self.arith_error = false;
                        if self.font_size[f] == self.xn_over_d(self.font_dsize[f], s.wrapping_neg(), 1000) && !self.arith_error {
                            break 'common_ending;
                        }
                    }
                }
                f += 1;
            }
            f = self.read_font_info(u, self.cur_name, self.cur_area, s);
        }
        self.define(a, u, SET_FONT, f);
        self.eqtb[FONT_ID_BASE + f] = self.eqtb[u];
        self.eq_flags_update(FONT_ID_BASE + f, self.eq_type(u));
        self.set_font_id_text(f, t);
    }

    /// §1443
    pub fn new_interaction(&mut self) {
        self.print_ln();
        self.interaction = self.cur_chr;
        self.v_pdffont.make_tex_discard_errors = self.interaction == BATCH_MODE;
        self.prefixed_init_selector();
        if self.log_opened { self.selector += 2; }
    }

    /// §1448
    pub fn do_assignments(&mut self) {
        loop {
            self.prefixed_next_non_blank_non_relax();
            if self.cur_cmd <= MAX_NON_PREFIXED_COMMAND { return; }
            self.set_box_allowed = false;
            self.prefixed_command();
            self.set_box_allowed = true;
        }
    }

    /// §1453
    pub fn open_or_close_in(&mut self) {
        let c = self.cur_chr;
        self.scan_four_bit_int();
        let n = self.cur_val;
        if self.read_open[n] != CLOSED {
            self.a_close(read_file(n));
            self.read_open[n] = CLOSED;
        }
        if c != 0 {
            self.scan_optional_equals();
            self.scan_file_name();
            self.pack_cur_name();
            self.tex_input_type = 0;
            if self.kpse_in_name_ok() && self.a_open_in(read_file(n), KPSE_TEX_FORMAT) { self.read_open[n] = JUST_OPEN; }
        }
    }

    /// §1457
    pub fn issue_message(&mut self) {
        let c = self.cur_chr;
        self.scan_toks(false, true);
        let old_setting = self.selector;
        self.selector = NEW_STRING;
        self.message_printing = true;
        self.token_show(self.def_ref);
        self.message_printing = false;
        self.selector = old_setting;
        self.flush_ref(self.def_ref);
        self.str_room(1);
        let s = self.make_string();
        #[cfg(feature = "commute-probe")]
        {
            let text = String::from_utf8_lossy(self.str_pool.range(self.str_start[s], self.str_start[s + 1])).into_owned();
            self.probe_message(&text);
        }
        if c == 0 {
            if self.term_offset + self.length(s) > self.max_print_line - 2 { self.print_ln(); }
            else if self.term_offset > 0 || self.file_offset > 0 { self.print_char(b' ' as i32); }
            self.print(s);
            self.update_terminal();
        } else {
            if self.v_image.cd.ran { self.native_on_errmessage(s); }
            self.print_err_s(b"");
            self.print(s);
            if self.err_help() != NULL {
                self.use_err_help = true;
            } else if self.long_help_seen {
                self.help(&[b"(That was another \\errmessage.)"]);
            } else {
                if self.interaction < ERROR_STOP_MODE { self.long_help_seen = true; }
                self.help(&[
                    b"This error message was generated by an \\errmessage",
                    b"command, so I can't give any explicit help.",
                    b"Pretend that you're Hercule Poirot: Examine all clues,",
                    b"and deduce the truth by order and method.",
                ]);
            }
            self.error();
            self.use_err_help = false;
        }
        self.flush_string();
    }

    /// §1462
    #[cold]
    pub fn give_err_help(&mut self) {
        self.token_show(self.err_help());
    }

    /// §1466
    pub fn shift_case(&mut self) {
        let b = self.cur_chr;
        self.scan_toks(false, false);
        let mut p = self.def_ref + 1;
        while self.toks[p] != 0 {
            let t = self.toks[p];
            if t < CS_TOKEN_FLAG + SINGLE_BASE {
                let c = t % 256;
                if self.equiv(b + c) != 0 { self.toks[p] = t - c + self.equiv(b + c); }
            }
            p += 1;
        }
        self.drop_ref();
        self.back_list(self.def_ref);
    }

    /// §1471
    pub fn show_whatever(&mut self) {
        'common_ending: {
            match self.cur_chr {
                SHOW_LISTS_CODE => {
                    self.prefixed_adjust_selector_for_show_stream();
                    self.begin_diagnostic();
                    self.show_activities();
                }
                SHOW_BOX_CODE => {
                    self.scan_register_num();
                    let p = self.fetch_box();
                    self.prefixed_adjust_selector_for_show_stream();
                    self.begin_diagnostic();
                    self.print_nl_s(b"> \\box");
                    self.print_int(self.cur_val);
                    self.print_char(b'=' as i32);
                    if p == NULL { self.print_s(b"void"); } else { self.show_box(p); }
                }
                SHOW_CODE => {
                    self.get_token();
                    self.prefixed_adjust_selector_for_show_stream();
                    if self.interaction == ERROR_STOP_MODE { self.wake_up_terminal(); }
                    self.print_nl_s(b"> ");
                    if self.cur_cs != 0 { self.sprint_cs(self.cur_cs); self.print_char(b'=' as i32); }
                    self.print_meaning();
                    break 'common_ending;
                }
                SHOW_GROUPS => {
                    self.prefixed_adjust_selector_for_show_stream();
                    self.begin_diagnostic();
                    self.show_save_groups();
                }
                SHOW_IFS => {
                    self.prefixed_adjust_selector_for_show_stream();
                    self.begin_diagnostic();
                    self.print_nl_s(b"");
                    self.print_ln();
                    if self.cond_ptr == NULL {
                        self.print_nl_s(b"### ");
                        self.print_s(b"no active conditionals");
                    } else {
                        let (mut p, mut n) = (self.cond_ptr, 0);
                        loop { n += 1; p = self.link(p); if p == NULL { break; } }
                        let (mut p, mut t, mut l, mut m) = (self.cond_ptr, self.cur_if, self.if_line, self.if_limit);
                        loop {
                            self.print_nl_s(b"### level ");
                            self.print_int(n);
                            self.print_s(b": ");
                            self.print_cmd_chr(IF_TEST, t);
                            if m == FI_CODE { self.print_esc_s(b"else"); }
                            self.print_if_line(l);
                            n -= 1;
                            t = self.subtype(p); l = self.if_line_field(p); m = self.ty(p); p = self.link(p);
                            if p == NULL { break; }
                        }
                    }
                }
                _ => {
                    let mk = self.tb_mark();
                    self.the_toks();
                    let h = self.tb_commit(mk);
                    self.prefixed_adjust_selector_for_show_stream();
                    if self.interaction == ERROR_STOP_MODE { self.wake_up_terminal(); }
                    self.print_nl_s(b"> ");
                    self.token_show(h);
                    self.flush_list(h);
                    break 'common_ending;
                }
            }
            self.end_diagnostic(true);
            self.print_err_s(b"OK");
            if self.selector == TERM_AND_LOG && self.tracing_online() <= 0 {
                self.selector = TERM_ONLY;
                self.print_s(b" (see the transcript file)");
                self.selector = TERM_AND_LOG;
            }
        }
        if self.selector < NO_PRINT {
            self.print_ln();
            self.prefixed_init_selector();
            if self.log_opened { self.selector += 2; }
        } else {
            if self.interaction < ERROR_STOP_MODE {
                self.help(&[]);
                self.error_count -= 1;
            } else if self.tracing_online() > 0 {
                self.help(&[
                    b"This isn't an error message; I'm just \\showing something.",
                    b"Type `I\\show...' to show more (e.g., \\show\\cs,",
                    b"\\showthe\\count10, \\showbox255, \\showlists).",
                ]);
            } else {
                self.help(&[
                    b"This isn't an error message; I'm just \\showing something.",
                    b"Type `I\\show...' to show more (e.g., \\show\\cs,",
                    b"\\showthe\\count10, \\showbox255, \\showlists).",
                    b"And type `I\\tracingonline=1\\show...' to show boxes and",
                    b"lists on your terminal as well as in the transcript file.",
                ]);
            }
            self.error();
        }
    }
}
