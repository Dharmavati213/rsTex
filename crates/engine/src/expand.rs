//! §388-413 Part 25: expanding the next token, before macro_call.
//!
//! Token lists are stored in `toks`, not `mem`.
#![forbid(unsafe_code)]
#![deny(unreachable_patterns, unused_variables)]
#![allow(non_snake_case, unused_mut, unused_imports)]

use crate::access::*;
use crate::consts::*;
use crate::host::*;
use crate::raw::*;
use crate::state::*;

/// The conditionals with a bit here scan no number, with or without what they then skip.  `\unless` gets to
/// `conditional` by `expand_saving` only.
const COND_NO_NUMBER: u32 = 1 << IF_CHAR_CODE
    | 1 << IF_CAT_CODE
    | 1 << IF_VMODE_CODE
    | 1 << IF_HMODE_CODE
    | 1 << IF_MMODE_CODE
    | 1 << IF_INNER_CODE
    | 1 << IFX_CODE
    | 1 << IF_TRUE_CODE
    | 1 << IF_FALSE_CODE
    | 1 << IF_DEF_CODE
    | 1 << IF_CS_CODE
    | 1 << IF_IN_CSNAME_CODE;

/// Whether all four tokens are letters or others, the 0x200 from `LETTER_TOKEN` on, which `expand_tx_chars` takes.  Two go in
/// a u64 to be tested at once.  The low one's difference borrows from the high one's only when the low one is below the
/// range, and then the low one has bits outside 0x1ff of its own.  This is arithmetic on integers, not a view of memory, so it
/// is the same on every target, and x86 makes one load of each pair.
#[inline(always)]
fn four_letters_or_others(c0: i32, c1: i32, c2: i32, c3: i32) -> bool {
    const LO: u64 = LETTER_TOKEN as u64 | (LETTER_TOKEN as u64) << 32;
    const OUT: u64 = !(0x1ff | 0x1ff << 32);
    const _: () = assert!(LETTER_TOKEN == LETTER * 256 && OTHER_CHAR == LETTER + 1);
    let a = c0 as u32 as u64 | (c1 as u32 as u64) << 32;
    let b = c2 as u32 as u64 | (c3 as u32 as u64) << 32;
    (a.wrapping_sub(LO) | b.wrapping_sub(LO)) & OUT == 0
}

impl Tex {
    /// §388.  What follows the macro's case and the `match` is WEB's procedure, in `expand_saving`.
    /// The commands taken here scan no number, so they leave `cur_val`, `cur_val_level`, `radix` and
    /// `cur_order` alone, and the backups are not needed.
    pub fn expand(&mut self) {
        if self.cur_cmd >= CALL && self.cur_cmd < END_TEMPLATE {
            // §390.  macro_call does not come back to expand, so the count is only tested.
            if self.expand_depth_count + 1 >= self.expand_depth {
                self.expand_depth_reached(self.expand_depth_count + 1);
            }
            self.macro_call_expand();
            return;
        }
        self.expand_depth_count += 1;
        if self.expand_depth_count >= self.expand_depth {
            self.expand_depth_reached(self.expand_depth_count);
        }
        if self.tracing_commands() <= 1 {
            match self.cur_cmd {
                EXPAND_AFTER if self.cur_chr == 0 => {
                    self.expand_after();
                    self.expand_depth_count -= 1;
                    return;
                }
                NO_EXPAND if self.cur_chr == 0 => {
                    self.expand_no_expand();
                    self.expand_depth_count -= 1;
                    return;
                }
                IF_TEST if COND_NO_NUMBER >> self.cur_chr & 1 != 0 => {
                    self.conditional();
                    self.expand_depth_count -= 1;
                    return;
                }
                FI_OR_ELSE => {
                    self.expand_fi_or_else();
                    self.expand_depth_count -= 1;
                    return;
                }
                CS_NAME => {
                    self.expand_cs_name();
                    self.expand_depth_count -= 1;
                    return;
                }
                _ => {}
            }
        }
        self.expand_saving();
        self.expand_depth_count -= 1;
    }

    /// §393 `\noexpand` fast path.
    #[inline]
    fn expand_no_expand(&mut self) {
        let save_scanner_status = self.scanner_status;
        self.scanner_status = NORMAL;
        self.get_token();
        self.scanner_status = save_scanner_status;
        let t = self.cur_tok;
        if t >= CS_TOKEN_FLAG && t != END_WRITE_TOKEN && self.v_webmem.fine == 0 {
            while self.at_list_end() && self.token_type() != V_TEMPLATE && self.token_type() != OUTPUT_TEXT {
                self.end_token_list();
            }
            let p = self.tok_two(CS_TOKEN_FLAG + FROZEN_DONT_EXPAND, t);
            self.push_input();
            self.set_state(TOKEN_LIST);
            self.set_start(p);
            self.set_token_type(BACKED_UP);
            self.set_loc(p + 1);
        } else {
            self.back_input();
            if t >= CS_TOKEN_FLAG && t != END_WRITE_TOKEN {
                self.back_prepend(CS_TOKEN_FLAG + FROZEN_DONT_EXPAND);
            }
        }
    }

    /// §392
    #[inline]
    fn expand_after(&mut self) {
        self.get_token();
        let t = self.cur_tok;
        self.get_token();
        if self.cur_cmd > MAX_COMMAND {
            if self.cur_cmd == FI_OR_ELSE
                && self.cur_chr == FI_CODE
                && self.if_limit >= FI_CODE
                && self.tracing_commands() <= 1
                && self.tracing_ifs() <= 0
                && self.expand_depth_count + 1 < self.expand_depth
            {
                self.cond_pop();
            } else {
                self.expand();
            }
        } else {
            self.back_input();
        }
        self.cur_tok = t;
        self.back_input();
    }

    /// §398 up to `eq_define(cur_cs, RELAX, 256)`, before backing up `cur_cs`.
    #[inline]
    fn expand_cs_name_body(&mut self) {
        let m = self.tx_mark();
        let b = self.csname_depth;
        self.csname_depth = b + 1; // and r:=get_avail, the head of §398's list: `webmem.rs` counts it by this
        loop {
            self.expand_tx_chars();
            self.get_x_token();
            if self.cur_cs == 0 {
                self.tx_push(self.cur_tok);
            }
            if self.cur_cs != 0 {
                break;
            }
        }
        if self.cur_cmd != END_CS_NAME {
            // §399
            self.print_err_s(b"Missing ");
            self.print_esc_s(b"endcsname");
            self.print_s(b" inserted");
            self.help(&[
                b"The control sequence marked <to be read again> should",
                b"not appear between \\csname and \\endcsname.",
            ]);
            self.back_error();
        }
        self.csname_depth = b;
        // §400
        self.cur_cs = self.expand_tx_lookup(m, true);
        self.tx_discard(m);
        if self.v_image.cm.rec != 0 {
            self.case_memo_csname();
        }
        if self.eq_type(self.cur_cs) == UNDEFINED_CS {
            self.eq_define(self.cur_cs, RELAX, 256);
        }
    }

    /// §398.  The characters go on the tx stack: see Tex::tx_mark.
    #[inline]
    fn expand_cs_name(&mut self) {
        self.expand_cs_name_body();
        self.cur_tok = self.cur_cs + CS_TOKEN_FLAG;
        self.back_input();
    }

    /// What `get_x_token` and the store would do with the letters and other characters that come next in
    /// the current token list, in `\csname` and `\ifcsname`.  For these get_next only sets `cur_cmd`,
    /// `cur_chr` and `cur_cs`, which the `get_x_token` after this sets again.  Also drains `OUT_PARAM`
    /// (`#n`) inline when its argument consists solely of letters/others and pushing its level would not
    /// raise `max_in_stack`.
    #[inline(always)]
    pub fn expand_tx_chars(&mut self) {
        if self.state() == TOKEN_LIST {
            let mut l = self.loc();
            let mut i = self.tx_ptr;
            let last = self.tx_limit - 4;
            loop {
                // Four at a time while all four are letters or others and none of them comes to `tx_limit`: the loop below would
                // take each of them.  A list ends with a 0, which stops this, and up to three cells after it are read and not used,
                // which are inside `toks`: every block ends at least `TOKS_SHOW_ROOM` cells below its end.  Past `toks_top` such a
                // read can be the first touch of a page, a fault: a few dozen in a document, which cost less than a bound there.
                while i <= last {
                    if !four_letters_or_others(self.toks[l], self.toks[l + 1], self.toks[l + 2], self.toks[l + 3]) {
                        break;
                    }
                    self.tx.copy_cells_from(i, &self.toks, l, 4);
                    i += 4;
                    l += 4;
                }
                loop {
                    let t = self.toks[l];
                    if ((t >> 8) - LETTER) as u32 > (OTHER_CHAR - LETTER) as u32 {
                        break;
                    }
                    if i >= self.tx_limit {
                        // get_x_token and tx_push will see to this one.
                        self.tx_ptr = i;
                        self.set_loc(l);
                        return;
                    }
                    self.tx[i] = t;
                    i += 1;
                    l += 1;
                }
                let t = self.toks[l];
                if ((t - OUT_PARAM_TOKEN) as u32) < 256
                    && self.token_type() == MACRO
                    && self.input_ptr <= self.max_in_stack
                    && self.interrupt == 0
                {
                    let p = self.param_stack[self.param_start() + (t & 255) - 1];
                    let mut pl = p + 1;
                    while i <= last {
                        if !four_letters_or_others(self.toks[pl], self.toks[pl + 1], self.toks[pl + 2], self.toks[pl + 3]) {
                            break;
                        }
                        self.tx.copy_cells_from(i, &self.toks, pl, 4);
                        i += 4;
                        pl += 4;
                    }
                    loop {
                        let pt = self.toks[pl];
                        if ((pt >> 8) - LETTER) as u32 > (OTHER_CHAR - LETTER) as u32 {
                            break;
                        }
                        if i >= self.tx_limit {
                            self.tx_ptr = i;
                            self.set_loc(l + 1);
                            self.begin_parameter_list(p);
                            self.set_loc(pl);
                            return;
                        }
                        self.tx[i] = pt;
                        i += 1;
                        pl += 1;
                    }
                    if self.toks[pl] == 0 {
                        l += 1;
                        continue;
                    }
                    self.tx_ptr = i;
                    self.set_loc(l + 1);
                    self.begin_parameter_list(p);
                    self.set_loc(pl);
                    return;
                }
                break;
            }
            self.tx_ptr = i;
            self.set_loc(l);
        }
    }

    /// §400, §1768: look up `tx[m..tx_ptr]` as a control sequence name, updating `max_buf_stack`
    /// identically to `expand_tx_to_buffer`.  Uses a stack `[u8; 256]` lookup via `find_cs` on hash
    /// hits when `len <= 256` and not recording `case_memo`, falling back to `self.buffer` + `id_lookup`
    /// on a miss (when `create`), `len > 256`, or `case_memo` recording.
    #[inline]
    pub(crate) fn expand_tx_lookup(&mut self, m: i32, create: bool) -> i32 {
        let len = self.tx_ptr - m;
        let j = self.first + len;
        if j > self.max_buf_stack && len > 0 {
            if j >= self.buf_size && self.first < self.buf_size && self.max_buf_stack < self.buf_size {
                self.max_buf_stack = self.buf_size;
                self.overflow(b"buffer size", self.buf_size);
            }
            self.max_buf_stack = j;
        }
        if len == 0 {
            return NULL_CS;
        }
        if len == 1 {
            return SINGLE_BASE + (self.tx[m] & 255);
        }
        #[cfg(not(feature = "commute-probe"))]
        if len <= 256 && self.v_image.cm.rec == 0 {
            let mut buf = [0u8; 256];
            let n = len as usize;
            for (b, &t) in buf[..n].iter_mut().zip(self.tx.range(m, self.tx_ptr)) {
                *b = t as u8;
            }
            let cs = self.find_cs(&buf[..n]);
            if cs != UNDEFINED_CONTROL_SEQUENCE || !create {
                return cs;
            }
            self.buffer.range_mut(self.first, j).copy_from_slice(&buf[..n]);
            self.no_new_control_sequence = false;
            let cs = self.id_lookup(self.first, len);
            self.no_new_control_sequence = true;
            return cs;
        }
        for (b, &t) in self.buffer.range_mut(self.first, j).iter_mut().zip(self.tx.range(m, self.tx_ptr)) {
            *b = t as u8;
        }
        if create {
            self.no_new_control_sequence = false;
            let cs = self.id_lookup(self.first, len);
            self.no_new_control_sequence = true;
            cs
        } else {
            self.id_lookup(self.first, len)
        }
    }

    /// §536
    #[inline]
    fn expand_fi_or_else(&mut self) {
        if self.tracing_ifs() > 0 && self.tracing_commands() <= 1 {
            self.show_cur_cmd_chr();
        }
        if self.cur_chr > self.if_limit {
            if self.if_limit == IF_CODE {
                self.insert_relax();
            } else {
                self.print_err_s(b"Extra ");
                self.print_cmd_chr(FI_OR_ELSE, self.cur_chr);
                self.help(&[b"I'm ignoring this; it doesn't match any \\if."]);
                self.error();
            }
        } else {
            while self.cur_chr != FI_CODE {
                self.pass_text();
            }
            self.cond_pop(); // §522
        }
    }

    /// §388: the procedure as WEB has it.
    #[inline(never)]
    fn expand_saving(&mut self) {
        let cv_backup = self.cur_val;
        let cvl_backup = self.cur_val_level;
        let radix_backup = self.radix;
        let co_backup = self.cur_order;
        // WEB's backup_backup is gone: scan_keyword keeps its tokens on the tx stack, not in
        // link(backup_head), and that stack nests by itself.
        'reswitch: loop {
            if self.cur_cmd < CALL {
                // §391
                if self.tracing_commands() > 1 {
                    self.show_cur_cmd_chr();
                }
                match self.cur_cmd {
                    TOP_BOT_MARK => {
                        // §412
                        if self.v_image.cm.rec != 0 {
                            self.cm_abort("a mark");
                        }
                        let t = self.cur_chr % MARKS_CODE;
                        if self.cur_chr >= MARKS_CODE {
                            self.scan_register_num();
                        } else {
                            self.cur_val = 0;
                        }
                        if self.cur_val == 0 {
                            self.cur_ptr = self.cur_mark[t];
                        } else {
                            // §1824
                            self.find_sa_element(MARK_VAL, self.cur_val, false);
                            if self.cur_ptr != NULL {
                                if odd(t) {
                                    self.cur_ptr = self.link(self.cur_ptr + (t / 2) + 1);
                                } else {
                                    self.cur_ptr = self.info(self.cur_ptr + (t / 2) + 1);
                                }
                            }
                        }
                        if self.cur_ptr != NULL {
                            self.begin_token_list(self.cur_ptr, MARK_TEXT);
                        }
                    }
                    EXPAND_AFTER => {
                        if self.cur_chr == 0 {
                            self.expand_after(); // §392
                        } else {
                            // §1765
                            self.get_token();
                            if self.cur_cmd == IF_TEST && self.cur_chr != IF_CASE_CODE {
                                self.cur_chr += UNLESS_CODE;
                                continue 'reswitch;
                            }
                            self.print_err_s(b"You can't use `");
                            self.print_esc_s(b"unless");
                            self.print_s(b"' before `");
                            self.print_cmd_chr(self.cur_cmd, self.cur_chr);
                            self.print_char(b'\'' as i32);
                            self.help(&[b"Continue, and I'll forget that it ever happened."]);
                            self.back_error();
                        }
                    }
                    NO_EXPAND => {
                        if self.cur_chr == 0 {
                            self.expand_no_expand(); // §393
                        } else {
                            // §394
                            if self.v_image.cm.rec != 0 {
                                self.cm_abort("\\pdfprimitive");
                            }
                            let save_scanner_status = self.scanner_status;
                            self.scanner_status = NORMAL;
                            self.get_token();
                            self.scanner_status = save_scanner_status;
                            if self.cur_cs < HASH_BASE {
                                self.cur_cs = self.prim_lookup(self.cur_cs - SINGLE_BASE);
                            } else {
                                self.cur_cs = self.prim_lookup(self.text(self.cur_cs));
                            }
                            if self.cur_cs != UNDEFINED_PRIMITIVE {
                                let t = self.prim_eq_type(self.cur_cs);
                                if t > MAX_COMMAND {
                                    self.cur_cmd = t;
                                    self.cur_chr = self.prim_equiv(self.cur_cs);
                                    self.cur_tok = self.cur_cmd * 256 + self.cur_chr;
                                    self.cur_cs = 0;
                                    continue 'reswitch;
                                } else {
                                    self.back_input();
                                    self.back_prepend(CS_TOKEN_FLAG + FROZEN_PRIMITIVE);
                                }
                            }
                        }
                    }
                    CS_NAME => self.expand_cs_name(),
                    CONVERT => self.conv_toks(),
                    THE => self.ins_the_toks(),
                    IF_TEST => self.conditional(),
                    FI_OR_ELSE => self.expand_fi_or_else(),
                    INPUT => {
                        // §404
                        if self.v_image.cm.rec != 0 {
                            self.cm_abort("\\input");
                        }
                        if self.cur_chr == 1 {
                            self.force_eof = true;
                        } else if self.cur_chr == 2 {
                            // §1749
                            self.pseudo_start();
                        } else if self.name_in_progress {
                            self.insert_relax();
                        } else {
                            self.start_input();
                        }
                    }
                    _ => {
                        // §396
                        self.print_err_s(b"Undefined control sequence");
                        self.help(&[
                            b"The control sequence at the end of the top line",
                            b"of your error message was never \\def'ed. If you have",
                            b"misspelled it (e.g., `\\hobx'), type `I' and the correct",
                            b"spelling (e.g., `I\\hbox'). Otherwise just continue,",
                            b"and I'll forget about whatever was undefined.",
                        ]);
                        self.error();
                    }
                }
            } else if self.cur_cmd < END_TEMPLATE {
                self.macro_call_expand();
            } else {
                // §401
                if self.v_image.cm.rec != 0 {
                    self.cm_abort("a template");
                }
                self.cur_tok = CS_TOKEN_FLAG + FROZEN_ENDV;
                self.back_input();
            }
            break;
        }
        self.cur_val = cv_backup;
        self.cur_val_level = cvl_backup;
        self.radix = radix_backup;
        self.cur_order = co_backup;
    }

    /// §405
    pub fn insert_relax(&mut self) {
        if self.v_image.cm.rec != 0 {
            // A `\fi` or `\else` while a condition is evaluated: if it began before the call, which `if_limit` says, the call depends on that.
            self.case_memo_insert_relax();
        }
        self.cur_tok = CS_TOKEN_FLAG + self.cur_cs;
        self.back_input();
        self.cur_tok = CS_TOKEN_FLAG + FROZEN_RELAX;
        self.back_input();
        self.set_token_type(INSERTED);
    }

    /// §406
    pub fn get_x_token(&mut self) {
        let t = self.get_next_leaf();
        if t != 0 && self.cur_cmd <= MAX_COMMAND {
            self.cur_tok = t;
        } else {
            self.get_x_token_rest(t);
        }
    }

    /// §406 after the first `get_next_leaf`, whose result is `t`: either it did nothing, or the token it gave is expandable.
    #[inline(never)]
    fn get_x_token_rest(&mut self, t: i32) {
        if t == 0 {
            self.get_next_slow();
        }
        while self.cur_cmd > MAX_COMMAND {
            if self.cur_cmd >= CALL {
                if self.cur_cmd < END_TEMPLATE {
                    // Fast path for 0-arg empty macros and 0-arg expandable CS aliases (`\def\foo{\bar}`)
                    // without pushing/popping a MACRO input level.
                    #[cfg(not(feature = "commute-probe"))]
                    if self.cur_cmd <= LONG_CALL
                        && self.tracing_macros() <= 0
                        && self.v_webmem.fine == 0
                        && self.interrupt == 0
                        && self.input_ptr <= self.max_in_stack
                        && self.cur_cs != self.v_image.pf.cs
                    {
                        let mut r = self.cur_chr + 1;
                        if self.toks[r] == PROTECTED_TOKEN {
                            r += 1;
                        }
                        if self.toks[r] == END_MATCH_TOKEN {
                            let t0 = self.toks[r + 1];
                            if t0 == 0 {
                                crate::prof_macro_call!(self);
                                if self.get_next_leaf() == 0 {
                                    self.get_next_slow();
                                }
                                continue;
                            }
                            if t0 > CS_TOKEN_FLAG && self.toks[r + 2] == 0 {
                                let cs = t0 - CS_TOKEN_FLAG;
                                let w = self.eqtb[cs];
                                let cmd = w.b0();
                                if cmd == CALL
                                    || cmd == LONG_CALL
                                    || (self.tracing_commands() <= 1
                                        && ((cmd == EXPAND_AFTER && w.rh() == 0)
                                            || (cmd == NO_EXPAND && w.rh() == 0)
                                            || cmd == CS_NAME))
                                {
                                    crate::prof_macro_call!(self);
                                    self.cur_cs = cs;
                                    self.cur_cmd = cmd;
                                    self.cur_chr = w.rh();
                                    continue;
                                }
                            }
                        }
                    }
                    self.macro_call_for_x_token();
                } else {
                    self.cur_cs = FROZEN_ENDV;
                    self.cur_cmd = ENDV;
                    break;
                }
            } else if self.cur_cmd == EXPAND_AFTER && self.cur_chr == 0 && self.tracing_commands() <= 1 {
                self.expand_depth_count += 1;
                if self.expand_depth_count >= self.expand_depth {
                    self.expand_depth_reached(self.expand_depth_count);
                }
                self.get_token();
                let t = self.cur_tok;
                self.get_token();
                if self.cur_cmd > MAX_COMMAND {
                    if self.cur_cmd == FI_OR_ELSE
                        && self.cur_chr == FI_CODE
                        && self.if_limit >= FI_CODE
                        && self.tracing_ifs() <= 0
                        && self.expand_depth_count + 1 < self.expand_depth
                    {
                        self.cond_pop();
                    } else {
                        self.expand();
                    }
                } else {
                    self.back_input();
                }
                self.expand_depth_count -= 1;
                if t > CS_TOKEN_FLAG {
                    let cs = t - CS_TOKEN_FLAG;
                    let w = self.eqtb[cs];
                    let cmd = w.b0();
                    if self.v_webmem.fine == 0
                        && self.interrupt == 0
                        && self.input_ptr <= self.max_in_stack
                        && (self.tracing_macros() <= 0 || self.tracing_stack_levels() <= 0)
                        && (matches!(cmd, CALL | LONG_CALL | EXPAND_AFTER | NO_EXPAND | CS_NAME)
                            || (cmd == IF_TEST
                                && self.tracing_ifs() <= 0
                                && matches!(
                                    w.rh(),
                                    IFX_CODE | IF_DEF_CODE | IF_CHAR_CODE | IF_CAT_CODE | IF_TRUE_CODE | IF_FALSE_CODE | IF_CS_CODE
                                )))
                    {
                        self.cur_cs = cs;
                        self.cur_cmd = cmd;
                        self.cur_chr = w.rh();
                        continue;
                    }
                }
                self.cur_tok = t;
                self.back_input();
            } else if self.cur_cmd == FI_OR_ELSE
                && self.cur_chr == FI_CODE
                && self.if_limit >= FI_CODE
                && self.tracing_commands() <= 1
                && self.tracing_ifs() <= 0
                && self.expand_depth_count + 1 < self.expand_depth
            {
                self.cond_pop();
            } else if self.cur_cmd == CS_NAME && self.tracing_commands() <= 1 {
                self.expand_depth_count += 1;
                if self.expand_depth_count >= self.expand_depth {
                    self.expand_depth_reached(self.expand_depth_count);
                }
                self.expand_cs_name_body();
                self.expand_depth_count -= 1;
                let w = self.eqtb[self.cur_cs];
                let cmd = w.b0();
                if self.v_webmem.fine == 0
                    && self.interrupt == 0
                    && self.input_ptr <= self.max_in_stack
                    && (self.tracing_macros() <= 0 || self.tracing_stack_levels() <= 0)
                    && matches!(cmd, CALL | LONG_CALL | EXPAND_AFTER | NO_EXPAND | CS_NAME)
                {
                    self.cur_cmd = cmd;
                    self.cur_chr = w.rh();
                    continue;
                }
                self.cur_tok = self.cur_cs + CS_TOKEN_FLAG;
                self.back_input();
            } else {
                self.expand();
            }
            if self.get_next_leaf() == 0 {
                self.get_next_slow();
            }
        }
        // done:
        if self.cur_cs == 0 {
            self.cur_tok = self.cur_cmd * 256 + self.cur_chr;
        } else {
            self.cur_tok = CS_TOKEN_FLAG + self.cur_cs;
        }
    }

    /// §407
    pub fn x_token(&mut self) {
        while self.cur_cmd > MAX_COMMAND {
            self.expand();
            self.get_next();
        }
        if self.cur_cs == 0 {
            self.cur_tok = self.cur_cmd * 256 + self.cur_chr;
        } else {
            self.cur_tok = CS_TOKEN_FLAG + self.cur_cs;
        }
    }
}
