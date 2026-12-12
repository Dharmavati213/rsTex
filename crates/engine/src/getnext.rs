//! §354-387 Part 24: getting the next token.
//!
//! Token lists live in `toks`, not `mem`.  `get_next` is split into `get_next_leaf`, `get_next_hot`, and `get_next_literal`.
#![forbid(unsafe_code)]
#![deny(unreachable_patterns, unused_variables)]
#![allow(non_snake_case, unused_mut, unused_imports)]

use crate::access::*;
use crate::consts::*;
use crate::host::*;
use crate::raw::*;
use crate::state::*;

/// The first character token that `get_next_leaf` takes with no more ado, mac_param's.  Below it are the braces, math_shift,
/// tab_mark, out_param, and 0, the end of a list.
const CHAR_LEAF_FIRST: i32 = MAC_PARAM * 256;

/// Marks a branch unlikely, and so keeps LLVM from merging its test with the one before into two `setcc`s and an `or`.
#[cold]
#[inline]
fn cold() {}

impl Tex {
    /// §358
    #[cold]
    pub fn check_outer_validity(&mut self) {
        if self.v_image.cm.rec != 0 {
            self.cm_abort("an outer or armed name");
        }
        // An armed control sequence, which comes this way though it is not outer: crate::checkpoint.
        if self.cur_cmd >= crate::checkpoint::CK_ARMED {
            self.checkpoint_trap();
            if self.cur_cmd < OUTER_CALL {
                return;
            }
        }
        if self.scanner_status != NORMAL {
            self.deletions_allowed = false;
            // §359
            if self.cur_cs != 0 {
                if self.state() == TOKEN_LIST || self.name() < 1 || self.name() > 17 {
                    let p = self.tok_one(CS_TOKEN_FLAG + self.cur_cs);
                    self.back_list(p);
                }
                self.cur_cmd = SPACER;
                self.cur_chr = b' ' as i32;
            }
            if self.scanner_status > SKIPPING {
                // §360
                self.runaway();
                if self.cur_cs == 0 {
                    self.print_err_s(b"File ended");
                } else {
                    self.cur_cs = 0;
                    self.print_err_s(b"Forbidden control sequence found");
                }
                // §361
                let p = match self.scanner_status {
                    DEFINING => {
                        self.print_s(b" while scanning definition");
                        self.tok_one(RIGHT_BRACE_TOKEN + b'}' as i32)
                    }
                    MATCHING => {
                        self.print_s(b" while scanning use");
                        self.long_state = OUTER_CALL;
                        self.tok_one(self.par_token)
                    }
                    ALIGNING => {
                        self.print_s(b" while scanning preamble");
                        self.align_state = -1000000;
                        self.tok_two(CS_TOKEN_FLAG + FROZEN_CR, RIGHT_BRACE_TOKEN + b'}' as i32)
                    }
                    _ /* ABSORBING */ => {
                        self.print_s(b" while scanning text");
                        self.tok_one(RIGHT_BRACE_TOKEN + b'}' as i32)
                    }
                };
                self.ins_list(p);
                self.print_s(b" of ");
                self.sprint_cs(self.warning_index);
                self.help(&[
                    b"I suspect you have forgotten a `}', causing me",
                    b"to read past where you wanted me to stop.",
                    b"I'll try to recover; but if the error is serious,",
                    b"you'd better type `E' or `X' now and fix your file.",
                ]);
                self.error();
            } else {
                self.print_err_s(b"Incomplete ");
                self.print_cmd_chr(IF_TEST, self.cur_if);
                self.print_s(b"; all text was ignored after line ");
                self.print_int(self.skip_line);
                self.help(&[
                    b"A forbidden control sequence occurred in skipped text.",
                    b"This kind of error happens when you say `\\if...' and forget",
                    b"the matching `\\fi'. I've inserted a `\\fi'; this might work.",
                ]);
                if self.cur_cs != 0 {
                    self.cur_cs = 0;
                } else {
                    self.set_help_line(2, b"The file ended while I was skipping conditional text.");
                }
                self.cur_tok = CS_TOKEN_FLAG + FROZEN_FI;
                self.ins_error();
            }
            self.deletions_allowed = true;
        }
    }

    /// §363 fast path for ordinary token-list tokens: character tokens outside
    /// §364 and §381, braces, and non-outer control sequences outside §364.  The result is the token, which is §387's `cur_tok`; or 0 with nothing done, and then
    /// `get_next_slow` does it all.  There is no test of `state`: in a file level `loc` is a buffer index, and those cells of
    /// `toks` are never written, so `t` is 0 there, as at the end of a list; see `NULL_LIST` in toks.rs.
    #[inline(always)]
    pub fn get_next_leaf(&mut self) -> i32 {
        let l = self.loc();
        let t = self.toks[l];
        if t >= CS_TOKEN_FLAG {
            let cs = t - CS_TOKEN_FLAG;
            let w = self.eqtb[cs];
            let cmd = w.b0();
            // One compare for the usual meanings: from mac_param to long_call there is nothing more to do.  Below tab_mark
            // the same, unless this is the token of no control sequence, §405's, for which `cur_tok` is not `t`.
            if ((cmd - (CAR_RET + 1)) as u32) >= (OUTER_CALL - (CAR_RET + 1)) as u32 {
                cold();
                if cmd >= TAB_MARK || cs == 0 {
                    return 0;
                }
            }
            self.set_loc(l + 1);
            self.cur_cs = cs;
            self.cur_cmd = cmd;
            self.cur_chr = w.rh();
            return t;
        } else if t >= CHAR_LEAF_FIRST {
            self.set_loc(l + 1);
            self.cur_cs = 0;
            self.cur_cmd = t >> 8;
            self.cur_chr = t & 255;
            return t;
        } else if ((t - LEFT_BRACE_TOKEN) as u32) < (RIGHT_BRACE_LIMIT - LEFT_BRACE_TOKEN) as u32 {
            self.set_loc(l + 1);
            self.cur_cs = 0;
            let cmd = t >> 8;
            self.cur_cmd = cmd;
            self.cur_chr = t & 255;
            // left_brace is 1 and right_brace is 2, and which of them comes next is hard to predict.
            self.align_state += 3 - 2 * cmd;
            return t;
        }
        0
    }

    /// §363: `get_next_leaf`, and what it leaves to the whole of the procedure.
    pub fn get_next(&mut self) {
        if self.get_next_leaf() == 0 {
            self.get_next_slow();
        }
    }

    /// §363 fast fallback when the leaf returns 0, handling the two commonest `goto restart` paths of §379: the end
    /// of a list and §381.  After each the leaf is tried again.  A letter from a file is no more than this either.  The result is
    /// as the leaf's; with 0, `get_next_literal` goes on, from the top as `goto restart` does.  No calls and no loop around
    /// this, so no frame: LLVM would keep a dozen fields in registers across a loop, and save them all.  So what would need a call
    /// is left: an interrupt, which waits to the next list if it comes after this test; the rarer types of §346; and §321's
    /// overflow, which needs a higher `input_ptr` than ever before.  `cur_cs`, `cur_cmd` and `cur_chr` are not set as §379 and §381 have
    /// them on the way: with no calls nothing can see them, and they are set again in any case.
    #[inline(always)]
    fn get_next_hot(&mut self) -> i32 {
        let l = self.loc();
        if self.state() == TOKEN_LIST {
            let t = self.toks[l];
            if t == 0 {
                if !self.end_finished_list() {
                    return 0;
                }
            } else if (t >> 8) == OUT_PARAM && self.input_ptr <= self.max_in_stack {
                // §381
                self.set_loc(l + 1);
                let p = self.param_stack[self.param_start() + (t & 255) - 1];
                self.begin_parameter_list(p);
            } else {
                return 0;
            }
            self.get_next_leaf()
        } else {
            // §366 for most of the characters of a file: letters, others, mid-line spaces, and braces.
            if l <= self.limit() {
                let c = self.buffer.at(l);
                let cat = self.cat_code(c);
                if ((cat - LETTER) as u32) <= (OTHER_CHAR - LETTER) as u32 {
                    self.set_loc(l + 1);
                    self.cur_cs = 0;
                    self.cur_cmd = cat;
                    self.cur_chr = c;
                    self.set_state(MID_LINE);
                    return cat * 256 + c;
                }
                if cat == SPACER && self.state() == MID_LINE {
                    self.set_loc(l + 1);
                    self.cur_cs = 0;
                    self.cur_cmd = SPACER;
                    self.cur_chr = b' ' as i32;
                    self.set_state(SKIP_BLANKS);
                    return SPACE_TOKEN;
                }
                if ((cat - LEFT_BRACE) as u32) <= (RIGHT_BRACE - LEFT_BRACE) as u32 {
                    self.set_loc(l + 1);
                    self.cur_cs = 0;
                    self.cur_cmd = cat;
                    self.cur_chr = c;
                    self.set_state(MID_LINE);
                    self.align_state += 3 - 2 * cat;
                    return cat * 256 + c;
                }
            }
            0
        }
    }

    /// §346, §324 for the current level, a token list whose `loc` is at its end, as `get_next` ends it before it reads on.
    /// The types it ends are those of nearly every list, and false says that it has left the level alone: for one of the
    /// rarer types, or for an interrupt, which `end_token_list` would see to.  Those are for `get_next_literal`.  While `case_memo.rs`
    /// records, `interrupt` says so, and each level goes to `end_token_list`.
    #[inline(always)]
    pub fn end_finished_list(&mut self) -> bool {
        let ty = self.token_type();
        if self.interrupt != 0 {
            return false;
        }
        if ty == PARAMETER {
        } else if ty == BACKED_UP || ty == INSERTED {
            self.flush_list(self.start());
        } else if ty == MACRO {
            self.delete_token_ref(self.start());
            while self.param_ptr > self.param_start() {
                self.param_ptr -= 1;
                self.arg_release(self.param_stack[self.param_ptr]);
            }
        } else {
            return false;
        }
        self.pop_input();
        true
    }

    /// §363 when the leaf has done nothing.
    #[inline(never)]
    pub fn get_next_slow(&mut self) {
        if self.get_next_hot() == 0 {
            self.get_next_literal();
        }
    }

    /// §363, literally.
    #[inline(never)]
    fn get_next_literal(&mut self) {
        'restart: loop {
            self.cur_cs = 0;
            if self.state() != TOKEN_LIST {
                // §365
                if self.getnext_file() {
                    continue 'restart;
                }
            } else {
                // §379
                let l = self.loc();
                let t = self.toks[l];
                if t != 0 {
                    self.set_loc(l + 1);
                    if t >= CS_TOKEN_FLAG {
                        let cs = t - CS_TOKEN_FLAG;
                        self.cur_cs = cs;
                        self.cur_cmd = self.eq_type(cs);
                        self.cur_chr = self.equiv(cs);
                        if self.cur_cmd >= OUTER_CALL {
                            self.getnext_outer_or_dont_expand();
                        }
                    } else {
                        // A token is never negative here, so these are `div` and `mod` by 256.
                        self.cur_cmd = t >> 8;
                        self.cur_chr = t & 255;
                        match self.cur_cmd {
                            LEFT_BRACE => self.align_state += 1,
                            RIGHT_BRACE => self.align_state -= 1,
                            OUT_PARAM => {
                                // §381
                                let p = self.param_stack[self.param_start() + self.cur_chr - 1];
                                self.begin_token_list(p, PARAMETER);
                                continue 'restart;
                            }
                            _ => {}
                        }
                    }
                } else {
                    self.end_token_list();
                    continue 'restart;
                }
            }
            // §364
            if self.cur_cmd <= CAR_RET && self.cur_cmd >= TAB_MARK {
                if self.v_image.cm.rec != 0 {
                    self.case_memo_tab();
                }
                if self.align_state == 0 {
                    self.getnext_insert_v_template();
                    continue 'restart;
                }
            }
            return;
        }
    }

    /// §379's branch for `cur_cmd>=outer_call`, with §380.
    #[inline(never)]
    fn getnext_outer_or_dont_expand(&mut self) {
        if self.cur_cmd == DONT_EXPAND {
            // §380.  loc:=null reads as end of list, since toks[0]=0.
            self.cur_cs = self.toks[self.loc()] - CS_TOKEN_FLAG;
            self.set_loc(NULL);
            self.cur_cmd = self.eq_type(self.cur_cs);
            self.cur_chr = self.equiv(self.cur_cs);
            if self.cur_cmd > MAX_COMMAND {
                self.cur_cmd = RELAX;
                self.cur_chr = NO_EXPAND_FLAG;
            }
        } else {
            if self.cur_cs == END_WRITE && self.mode() == 0 {
                self.fatal_error(b"Unbalanced write command");
            }
            self.check_outer_validity();
        }
    }

    /// §965, which WEB uses as `goto restart` from §364: the caller restarts.
    #[inline(never)]
    fn getnext_insert_v_template(&mut self) {
        if self.scanner_status == ALIGNING || self.cur_align == NULL {
            self.fatal_error(b"(interwoven alignment preambles are not allowed)");
        }
        self.cur_cmd = self.extra_info(self.cur_align);
        self.set_extra_info(self.cur_align, self.cur_chr);
        if self.cur_cmd == OMIT {
            self.begin_token_list(OMIT_TEMPLATE, V_TEMPLATE);
        } else {
            let p = self.v_part(self.cur_align);
            self.begin_token_list(p, V_TEMPLATE);
        }
        self.align_state = 1000000;
    }

    /// §365 Input from external file.  Returns true for `goto restart`.  False is reaching the end of
    /// the module with a token; §382's `return` also gives false, since §364's test on `cur_cmd=0`
    /// then does nothing and `exit` follows.
    #[inline(never)]
    fn getnext_file(&mut self) -> bool {
        'switch: loop {
            if self.loc() <= self.limit() {
                self.cur_chr = self.buffer.at(self.loc());
                self.set_loc(self.loc() + 1);
                'reswitch: loop {
                    self.cur_cmd = self.cat_code(self.cur_chr);
                    // §366
                    match (self.state(), self.cur_cmd) {
                        // §367
                        (_, IGNORE) | (SKIP_BLANKS, SPACER) | (NEW_LINE, SPACER) => continue 'switch,
                        // §376
                        (_, ESCAPE) => {
                            'found: {
                                if self.loc() > self.limit() {
                                    self.cur_cs = NULL_CS;
                                } else {
                                    'start_cs: loop {
                                        let mut k = self.loc();
                                        self.cur_chr = self.buffer.at(k);
                                        let mut cat = self.cat_code(self.cur_chr);
                                        k += 1;
                                        if cat == LETTER {
                                            self.set_state(SKIP_BLANKS);
                                        } else if cat == SPACER {
                                            self.set_state(SKIP_BLANKS);
                                        } else {
                                            self.set_state(MID_LINE);
                                        }
                                        if cat == LETTER && k <= self.limit() {
                                            // §378
                                            loop {
                                                self.cur_chr = self.buffer.at(k);
                                                cat = self.cat_code(self.cur_chr);
                                                k += 1;
                                                if cat != LETTER || k > self.limit() {
                                                    break;
                                                }
                                            }
                                            // §377
                                            if cat == SUP_MARK && self.getnext_reduce_expanded(k) {
                                                continue 'start_cs;
                                            }
                                            if cat != LETTER {
                                                k -= 1;
                                            }
                                            if k > self.loc() + 1 {
                                                self.cur_cs = self.id_lookup(self.loc(), k - self.loc());
                                                self.set_loc(k);
                                                break 'found;
                                            }
                                        } else if cat == SUP_MARK && self.getnext_reduce_expanded(k) {
                                            continue 'start_cs;
                                        }
                                        self.cur_cs = SINGLE_BASE + self.buffer.at(self.loc());
                                        self.set_loc(self.loc() + 1);
                                        break;
                                    }
                                }
                            }
                            // found:
                            self.cur_cmd = self.eq_type(self.cur_cs);
                            self.cur_chr = self.equiv(self.cur_cs);
                            if self.cur_cmd >= OUTER_CALL {
                                self.check_outer_validity();
                            }
                        }
                        // §375
                        (_, ACTIVE_CHAR) => {
                            self.cur_cs = self.cur_chr + ACTIVE_BASE;
                            self.cur_cmd = self.eq_type(self.cur_cs);
                            self.cur_chr = self.equiv(self.cur_cs);
                            self.set_state(MID_LINE);
                            if self.cur_cmd >= OUTER_CALL {
                                self.check_outer_validity();
                            }
                        }
                        // §374
                        (_, SUP_MARK) => {
                            if self.cur_chr == self.buffer.at(self.loc()) && self.loc() < self.limit() {
                                let c = self.buffer.at(self.loc() + 1);
                                if c < 0o200 {
                                    self.set_loc(self.loc() + 2);
                                    if self.is_hex(c) && self.loc() <= self.limit() {
                                        let cc = self.buffer.at(self.loc());
                                        if self.is_hex(cc) {
                                            self.set_loc(self.loc() + 1);
                                            self.hex_to_cur_chr(c, cc);
                                            continue 'reswitch;
                                        }
                                    }
                                    if c < 0o100 {
                                        self.cur_chr = c + 0o100;
                                    } else {
                                        self.cur_chr = c - 0o100;
                                    }
                                    continue 'reswitch;
                                }
                            }
                            self.set_state(MID_LINE);
                        }
                        // §368
                        (_, INVALID_CHAR) => {
                            self.print_err_s(b"Text line contains an invalid character");
                            self.help(&[
                                b"A funny symbol that I can't read has just been input.",
                                b"Continue, and I'll forget that it ever happened.",
                            ]);
                            self.deletions_allowed = false;
                            self.error();
                            self.deletions_allowed = true;
                            return true;
                        }
                        // §369; §371
                        (MID_LINE, SPACER) => {
                            self.set_state(SKIP_BLANKS);
                            self.cur_chr = b' ' as i32;
                        }
                        // §370
                        (MID_LINE, CAR_RET) => {
                            self.set_loc(self.limit() + 1);
                            self.cur_cmd = SPACER;
                            self.cur_chr = b' ' as i32;
                        }
                        // §372
                        (SKIP_BLANKS, CAR_RET) | (_, COMMENT) => {
                            self.set_loc(self.limit() + 1);
                            continue 'switch;
                        }
                        // §373
                        (NEW_LINE, CAR_RET) => {
                            self.set_loc(self.limit() + 1);
                            self.cur_cs = self.par_loc;
                            self.cur_cmd = self.eq_type(self.cur_cs);
                            self.cur_chr = self.equiv(self.cur_cs);
                            if self.cur_cmd >= OUTER_CALL {
                                self.check_outer_validity();
                            }
                        }
                        (MID_LINE, LEFT_BRACE) => self.align_state += 1,
                        (SKIP_BLANKS, LEFT_BRACE) | (NEW_LINE, LEFT_BRACE) => {
                            self.set_state(MID_LINE);
                            self.align_state += 1;
                        }
                        (MID_LINE, RIGHT_BRACE) => self.align_state -= 1,
                        (SKIP_BLANKS, RIGHT_BRACE) | (NEW_LINE, RIGHT_BRACE) => {
                            self.set_state(MID_LINE);
                            self.align_state -= 1;
                        }
                        (SKIP_BLANKS | NEW_LINE, MATH_SHIFT | TAB_MARK | MAC_PARAM | SUB_MARK | LETTER | OTHER_CHAR) => {
                            self.set_state(MID_LINE);
                        }
                        _ => {}
                    }
                    return false;
                }
            } else {
                self.set_state(NEW_LINE);
                // §382
                if self.name() > 17 {
                    // §384
                    self.line += 1;
                    self.first = self.start();
                    if !self.force_eof {
                        if self.name() <= 19 {
                            if self.pseudo_input() {
                                self.firm_up_the_line();
                            } else if self.every_eof() != NULL && !self.eof_seen[self.index()] {
                                self.set_limit(self.first - 1);
                                let k = self.index();
                                self.eof_seen[k] = true;
                                self.begin_token_list(self.every_eof(), EVERY_EOF_TEXT);
                                return true;
                            } else {
                                self.force_eof = true;
                            }
                        } else if self.input_ln(self.cur_file(), true) {
                            self.firm_up_the_line();
                        } else if self.every_eof() != NULL && !self.eof_seen[self.index()] {
                            self.set_limit(self.first - 1);
                            let k = self.index();
                            self.eof_seen[k] = true;
                            self.begin_token_list(self.every_eof(), EVERY_EOF_TEXT);
                            return true;
                        } else {
                            self.force_eof = true;
                        }
                    }
                    if self.force_eof {
                        if self.tracing_nesting() > 0 {
                            if self.grp_stack[self.in_open] != self.cur_boundary
                                || self.if_stack[self.in_open] != self.cond_ptr
                            {
                                self.file_warning();
                            }
                        }
                        if self.name() >= 19 {
                            self.print_char(b')' as i32);
                            self.open_parens -= 1;
                            self.update_terminal();
                        }
                        self.force_eof = false;
                        self.end_file_reading();
                        self.check_outer_validity();
                        return true;
                    }
                    if self.end_line_char_inactive() {
                        self.set_limit(self.limit() - 1);
                    } else {
                        self.buffer.put(self.limit(), self.end_line_char());
                    }
                    self.first = self.limit() + 1;
                    self.set_loc(self.start());
                } else {
                    if !self.terminal_input() {
                        self.cur_cmd = 0;
                        self.cur_chr = 0;
                        return false;
                    }
                    if self.input_ptr > 0 {
                        self.end_file_reading();
                        return true;
                    }
                    if self.selector < LOG_ONLY {
                        self.open_log_file();
                    }
                    if self.interaction > NONSTOP_MODE {
                        if self.end_line_char_inactive() {
                            self.set_limit(self.limit() + 1);
                        }
                        if self.limit() == self.start() {
                            self.print_nl_s(b"(Please type a command or say `\\end')");
                        }
                        self.print_ln();
                        self.first = self.start();
                        self.prompt_input_s(b"*");
                        self.set_limit(self.last);
                        if self.end_line_char_inactive() {
                            self.set_limit(self.limit() - 1);
                        } else {
                            self.buffer.put(self.limit(), self.end_line_char());
                        }
                        self.first = self.limit() + 1;
                        self.set_loc(self.start());
                    } else {
                        self.fatal_error(b"*** (job aborted, no legal \\end found)");
                    }
                }
                self.check_interrupt();
                // goto switch
            }
        }
    }

    /// §374 `hex_to_cur_chr`.
    fn hex_to_cur_chr(&mut self, c: i32, cc: i32) {
        if c <= b'9' as i32 {
            self.cur_chr = c - b'0' as i32;
        } else {
            self.cur_chr = c - b'a' as i32 + 10;
        }
        if cc <= b'9' as i32 {
            self.cur_chr = 16 * self.cur_chr + cc - b'0' as i32;
        } else {
            self.cur_chr = 16 * self.cur_chr + cc - b'a' as i32 + 10;
        }
    }

    /// §377 If an expanded code is present, reduce it.  Returns true for `goto start_cs`.
    #[cold]
    #[inline(never)]
    fn getnext_reduce_expanded(&mut self, mut k: i32) -> bool {
        if k < self.limit() && self.buffer.at(k) == self.cur_chr {
            let c = self.buffer.at(k + 1);
            if c < 0o200 {
                let mut d = 2;
                let mut cc = 0;
                if self.is_hex(c) && k + 2 <= self.limit() {
                    cc = self.buffer.at(k + 2);
                    if self.is_hex(cc) {
                        d += 1;
                    }
                }
                if d > 2 {
                    self.hex_to_cur_chr(c, cc);
                    self.buffer.put(k - 1, self.cur_chr);
                } else if c < 0o100 {
                    self.buffer.put(k - 1, c + 0o100);
                } else {
                    self.buffer.put(k - 1, c - 0o100);
                }
                self.set_limit(self.limit() - d);
                self.first -= d;
                while k <= self.limit() {
                    let b = self.buffer.at(k + d);
                    self.buffer.put(k, b);
                    k += 1;
                }
                return true;
            }
        }
        false
    }

    /// §385
    #[inline(always)]
    pub fn firm_up_the_line(&mut self) {
        self.set_limit(self.last);
        if self.pausing() > 0 {
            self.firm_up_the_line_slow();
        }
    }

    /// §385 when `\pausing > 0`.
    #[cold]
    #[inline(never)]
    fn firm_up_the_line_slow(&mut self) {
        if self.interaction > NONSTOP_MODE {
            self.wake_up_terminal();
            self.print_ln();
            if self.start() < self.limit() {
                for k in self.start()..self.limit() {
                    self.print(self.buffer.at(k));
                }
            }
            self.first = self.limit();
            self.prompt_input_s(b"=>");
            if self.last > self.first {
                for k in self.first..self.last {
                    let b = self.buffer.at(k);
                    self.buffer.put(k + self.start() - self.first, b);
                }
                self.set_limit(self.start() + self.last - self.first);
            }
        }
    }

    /// §387.  Only §365 looks a name up, so `get_next_leaf` and `get_next_hot` can leave `no_new_control_sequence` alone.  It is true
    /// here, for it is false only during `get_token_literal`, and from there the one way back to get_token is §88, which calls
    /// `get_token_literal`.
    pub fn get_token(&mut self) {
        #[cfg(all(feature = "checked", not(test)))]
        assert!(self.no_new_control_sequence);
        let t = self.get_next_leaf();
        if t != 0 {
            self.cur_tok = t;
        } else {
            self.get_token_slow();
        }
    }

    /// §387 when the leaf has done nothing.
    #[inline(never)]
    fn get_token_slow(&mut self) {
        let t = self.get_next_hot();
        if t != 0 {
            self.cur_tok = t;
        } else {
            self.get_token_literal();
        }
    }

    /// §387, literally.
    #[inline(never)]
    pub fn get_token_literal(&mut self) {
        self.no_new_control_sequence = false;
        self.get_next_literal();
        self.no_new_control_sequence = true;
        if self.cur_cs == 0 {
            self.cur_tok = self.cur_cmd * 256 + self.cur_chr;
        } else {
            self.cur_tok = CS_TOKEN_FLAG + self.cur_cs;
        }
    }
}
