//! §414-427 Part 25: macro_call.
//!
//! Token lists live in `toks`, not `mem`.
#![forbid(unsafe_code)]
#![deny(unreachable_patterns, unused_variables)]
#![allow(non_snake_case, unused_mut, unused_imports)]

use crate::access::*;
use crate::consts::*;
use crate::host::*;
use crate::raw::*;
use crate::state::*;

crate::pod_struct! {
    /// POD state private to this module.  Add fields here, not to state.rs.
    pub struct Vars {
        /// `r` where `capture_delimited` has been called, for the stop in its cold path: as an argument there it costs this routine's hot lines their registers.
        pub delimiter: i32,
    }
}

impl Tex {
    /// §415
    ///
    /// r, s, t, u, v are positions in `toks`: a walk `link(x)` is `x + 1`, and `s=null` is `s == NULL`,
    /// which no position equals.  WEB's p, q and rbrace_ptr are gone: the argument in flight is the
    /// top of the builder, from `mark`.
    ///
    /// The loop over the parameters does only what a capture loop that reads the whole argument needs, and leaves every other case to
    /// `macrocall_param`, out of line: with §418's literal loop inlined here, its positions and copies of tokens were set up and saved
    /// at each parameter, about 25 instructions, before a capture that needs none of them.
    #[inline(always)]
    pub fn macro_call(&mut self) {
        self.macro_call_expand();
    }

    /// §415 entry from `expand.rs`, enabling zero-allocation skips of unused combinator arguments and empty-body macros.
    pub(crate) fn macro_call_expand(&mut self) {
        self.macro_call_inner();
    }

    /// §415 entry from `get_x_token_rest`: expands the macro and, when the next token to be read is
    /// an `OUT_PARAM` (`#k`) of a `MACRO` level, enters `#k` directly so `get_next_leaf` hits on the first try.
    #[inline(always)]
    pub(crate) fn macro_call_for_x_token(&mut self) {
        self.macro_call_expand();
        if self.state() == TOKEN_LIST && self.token_type() == MACRO && self.interrupt == 0 {
            let l = self.loc();
            let t0 = self.toks[l];
            if ((t0 - OUT_PARAM_TOKEN) as u32) < 256 {
                let p = self.param_stack[self.param_start() + (t0 & 255) - 1];
                if p != NULL {
                    self.set_loc(l + 1);
                    self.begin_parameter_list(p);
                } else if self.input_ptr <= self.max_in_stack {
                    self.set_loc(l + 1);
                }
            }
        }
    }

    /// Cold parameter-stack high-water mark / overflow check for empty-body parameterized macros.
    #[cold]
    #[inline(never)]
    fn macrocall_empty_param_peak(&mut self, n: i32) {
        while self.at_list_end() && self.token_type() != V_TEMPLATE && self.token_type() != OUTPUT_TEXT {
            self.end_token_list();
        }
        if self.param_ptr + n > self.max_param_stack {
            self.max_param_stack = self.param_ptr + n;
            if self.max_param_stack > self.param_size {
                for m in 0..n {
                    self.arg_release(self.pstack[m]);
                }
                self.overflow(b"parameter stack size", self.param_size);
            }
        }
    }

    /// §427 diagnostic display for `\tracingmacros > 0`, out of line to keep `macro_call` lean.
    #[cold]
    #[inline(never)]
    fn macrocall_trace(&mut self, cs: i32, ref_count: i32) {
        self.begin_diagnostic();
        if self.tracing_stack_levels() > 0 {
            if self.input_ptr < self.tracing_stack_levels() {
                let mut v = self.input_ptr;
                self.print_ln();
                self.print_char(b'~' as i32);
                while v > 0 {
                    self.print_char(b'.' as i32);
                    v -= 1;
                }
                self.print_cs(cs);
                self.token_show(ref_count);
            } else {
                self.print_char(b'~' as i32);
                self.print_char(b'~' as i32);
                self.print_cs(cs);
            }
        } else {
            self.print_ln();
            self.print_cs(cs);
            self.token_show(ref_count);
        }
        self.end_diagnostic(false);
    }

    #[inline(always)]
    fn macro_call_inner(&mut self) {
        #[cfg(feature = "commute-probe")]
        self.probe_call();
        crate::prof_macro_call!(self);
        let cs = self.cur_cs;
        let ref_count = self.cur_chr;
        let mut r = ref_count + 1;
        let mut n = 0;
        if self.tracing_macros() > 0 {
            self.macrocall_trace(cs, ref_count);
        }
        if self.toks[r] == PROTECTED_TOKEN {
            r += 1;
        }
        if self.toks[r] == END_MATCH_TOKEN {
            // A native macro takes no parameters, so it costs the others nothing: crate::native_font.
            if cs == self.v_image.pf.cs && self.native_pickup() {
                return;
            }
            // Empty 0-arg macro: skip pushing and immediately popping an exhausted MACRO level.
            if self.toks[r + 1] == 0
                && self.tracing_macros() <= 0
                && self.v_webmem.fine == 0
                && self.interrupt == 0
                && self.input_ptr <= self.max_in_stack
            {
                return;
            }
        } else {
            // §417
            let save_scanner_status = self.scanner_status;
            let save_warning_index = self.warning_index;
            self.warning_index = cs;
            self.scanner_status = MATCHING;
            self.long_state = self.eq_type(cs);
            if self.long_state >= OUTER_CALL {
                // Where an armed macro comes too: crate::checkpoint.
                self.long_state &= !crate::native::ARMED_BITS;
                if self.long_state >= OUTER_CALL {
                    self.long_state -= 2;
                }
            }
            // O(1) zero-loop check for the dominant 1..4-arg undelimited combinators
            // (`\@gobble*`, `\@firstoftwo`, `\@secondoftwo`, `\use_none:n*`, `\use_i:nn*`, ...)
            // so unused arguments can be skipped in place without allocating.
            #[cfg(not(feature = "slow_capture"))]
            let used_mask: u32 = if ((self.toks[r] - MATCH_TOKEN) as u32) <= 255
                && self.tracing_macros() <= 0
                && self.tracing_stats() <= 1
                && self.v_webmem.fine == 0
                && self.interrupt == 0
                && self.state() == TOKEN_LIST
            {
                let t1 = self.toks[r + 1];
                if t1 == END_MATCH_TOKEN {
                    if self.toks[r + 2] == 0 { 0 } else { u32::MAX }
                } else if ((t1 - MATCH_TOKEN) as u32) <= 255 {
                    let t2 = self.toks[r + 2];
                    if t2 == END_MATCH_TOKEN {
                        let b0 = self.toks[r + 3];
                        if b0 == 0 {
                            0
                        } else {
                            let k = (b0 - (OUT_PARAM_TOKEN + 1)) as u32;
                            if k <= 1 && self.toks[r + 4] == 0 { 1u32 << k } else { u32::MAX }
                        }
                    } else if ((t2 - MATCH_TOKEN) as u32) <= 255 {
                        let t3 = self.toks[r + 3];
                        if t3 == END_MATCH_TOKEN {
                            let b0 = self.toks[r + 4];
                            if b0 == 0 {
                                0
                            } else {
                                let k = (b0 - (OUT_PARAM_TOKEN + 1)) as u32;
                                if k <= 2 && self.toks[r + 5] == 0 { 1u32 << k } else { u32::MAX }
                            }
                        } else if ((t3 - MATCH_TOKEN) as u32) <= 255 && self.toks[r + 4] == END_MATCH_TOKEN {
                            let b0 = self.toks[r + 5];
                            if b0 == 0 {
                                0
                            } else {
                                let k = (b0 - (OUT_PARAM_TOKEN + 1)) as u32;
                                if k <= 3 && self.toks[r + 6] == 0 { 1u32 << k } else { u32::MAX }
                            }
                        } else {
                            u32::MAX
                        }
                    } else {
                        u32::MAX
                    }
                } else {
                    u32::MAX
                }
            } else {
                u32::MAX
            };
            loop {
                // link(temp_head):=null
                let mark = self.tb_mark();
                self.tb_match_mark = mark;
                // What the capture below gave, for `macrocall_param`: none tried is as one that read nothing.
                let mut tried = (0, 0);
                // §418's first pass, `r=s`, where it is a capture.  Most arguments are read whole here.
                #[cfg(not(feature = "slow_capture"))]
                {
                    let t = self.toks[r];
                    if ((t - MATCH_TOKEN) as u32) <= 255 && self.state() == TOKEN_LIST {
                        // §417's s, and r:=s, which a delimited capture moves past the delimiter when it is done.
                        let mut q = r + 1;
                        let mut m = 0;
                        let c = if (used_mask >> n) & 1 == 0 {
                            self.capture_skip_undelimited(n)
                        } else {
                            self.macrocall_capture::<true>(&mut q, n, mark, &mut m)
                        };
                        if c == crate::capture::CAPTURE_DONE {
                            // found: and §426 for an argument a loop has put in pstack[n]
                            r = q;
                            n += 1;
                            if self.tracing_macros() > 0 {
                                self.macrocall_show_arg(t - MATCH_TOKEN, n);
                            }
                            if self.toks[r] == END_MATCH_TOKEN {
                                self.capture_leave();
                                break;
                            }
                            continue;
                        }
                        tried = (c, m);
                    }
                }
                let x = self.macrocall_param(r, n, mark, tried);
                if x < 0 {
                    self.scanner_status = save_scanner_status;
                    self.warning_index = save_warning_index;
                    return;
                }
                r = (x >> 32) as i32;
                n = x as i32;
                // now toks[r] is a token whose command code is either match or end_match
                if self.toks[r] == END_MATCH_TOKEN {
                    break;
                }
            }
            self.scanner_status = save_scanner_status;
            self.warning_index = save_warning_index;
            if self.ini_version
                && cs == self.host.hv.expl3.watch_cs
                && self.expl3_handle_intercept(cs, n)
            {
                return;
            }
            // Empty-body macro with parameters, or single-parameter selector (`#k` alone) whose selected argument is empty:
            // check parameter stack high-water mark / overflow, release args, and skip pushing an empty MACRO level.
            if self.tracing_macros() <= 0 && self.v_webmem.fine == 0 && self.interrupt == 0 {
                let body0 = self.toks[r + 1];
                let empty_result = if body0 == 0 {
                    self.input_ptr <= self.max_in_stack
                } else {
                    let k = (body0 - (OUT_PARAM_TOKEN + 1)) as u32;
                    k < (n as u32)
                        && self.toks[r + 2] == 0
                        && self.pstack[k as i32] == NULL
                        && self.input_ptr + 1 <= self.max_in_stack
                };
                if empty_result {
                    if n > 0 {
                        if self.param_ptr + n > self.max_param_stack {
                            self.macrocall_empty_param_peak(n);
                        }
                        for m in 0..n {
                            self.arg_release(self.pstack[m]);
                        }
                    }
                    return;
                }
            }
        }
        // §416: in-place tail-call replacement when the current level is an exhausted MACRO with no interrupt and a non-empty level below.
        if self.at_list_end()
            && self.token_type() == MACRO
            && self.interrupt == 0
            && self.input_ptr > 0
            && !self.rec_at_list_end(self.input_stack[self.input_ptr - 1])
        {
            let old = self.start();
            if old != ref_count {
                self.delete_token_ref(old);
                self.add_token_ref(ref_count);
                self.set_start(ref_count);
            }
            while self.param_ptr > self.param_start() {
                self.param_ptr -= 1;
                self.arg_release(self.param_stack[self.param_ptr]);
            }
            self.set_name(cs);
            self.set_loc(r + 1);
        } else {
            while self.at_list_end() && self.token_type() != V_TEMPLATE && self.token_type() != OUTPUT_TEXT {
                self.end_token_list();
            }
            self.begin_macro_list(ref_count);
            self.set_name(cs);
            self.set_loc(r + 1);
        }
        if n > 0 {
            if self.param_ptr + n > self.max_param_stack {
                self.max_param_stack = self.param_ptr + n;
                if self.max_param_stack > self.param_size {
                    self.overflow(b"parameter stack size", self.param_size);
                }
            }
            for m in 0..n {
                self.param_stack[self.param_ptr + m] = self.pstack[m];
            }
            self.param_ptr += n;
        }
    }

    /// §418-§426 for the parameter at `r`, where the loop of `macro_call` has not read all of its argument: the literal loop, with the capture
    /// loops where they apply.  `tried` is what the capture of that loop gave, `(c, m)`, from which the first pass goes on, as nothing has been read since;
    /// `(0, 0)` if it tried none, as this loop's own test would not have tried one either.  Out of line, so that its state stays out of `macro_call`'s
    /// registers.  Gives `r` for the next parameter in the high half and `n` in the low one, or -1 where §422 or §424 has ended the call.  As a pair of
    /// `i32`s the same took 0.6% more instructions on the format build, in `macro_call`'s code around the call.
    #[inline(never)]
    #[cfg_attr(feature = "slow_capture", allow(unused_variables))]
    fn macrocall_param(&mut self, mut r: i32, mut n: i32, mark: i32, tried: (i32, i32)) -> i64 {
        let mut unbalance = 0;
        let s;
        let mut m = 0;
        let mut match_chr = 0;
        if self.toks[r] > MATCH_TOKEN + 255 || self.toks[r] < MATCH_TOKEN {
            s = NULL;
        } else {
            match_chr = self.toks[r] - MATCH_TOKEN;
            s = r + 1;
            r = s;
        }
        // Whether capture.rs has put the whole argument in pstack[n].
        let mut captured = false;
        // What the first pass has instead of a capture of its own.
        #[cfg(not(feature = "slow_capture"))]
        let mut first = Some(tried);
        // §418.  `continue:` is the top of this loop, `found:` is right after it.
        'found: loop {
            #[cfg(not(feature = "slow_capture"))]
            {
                let c = match first.take() {
                    Some((c, m0)) => {
                        m = m0;
                        c
                    }
                    None if r == s && self.state() == TOKEN_LIST => self.macrocall_capture::<false>(&mut r, n, mark, &mut m),
                    None => 0,
                };
                if c == crate::capture::CAPTURE_DONE {
                    captured = true;
                    break 'found;
                }
                if c > 0 {
                    unbalance = c;
                    if !self.macrocall_group(mark, n, &mut unbalance) {
                        return -1;
                    }
                    m += 1;
                    if self.toks[r] > END_MATCH_TOKEN {
                        continue 'found;
                    }
                    if self.toks[r] < MATCH_TOKEN {
                        continue 'found;
                    }
                    break 'found;
                }
            }
            self.get_token();
            if self.cur_tok == self.toks[r] {
                // §420
                r += 1;
                if self.toks[r] >= MATCH_TOKEN && self.toks[r] <= END_MATCH_TOKEN {
                    if self.cur_tok < LEFT_BRACE_LIMIT {
                        self.align_state -= 1;
                    }
                    break 'found;
                }
                continue 'found;
            }
            // §423
            if s != r {
                if s == NULL {
                    // §424
                    self.print_err_s(b"Use of ");
                    self.sprint_cs(self.warning_index);
                    self.print_s(b" doesn't match its definition");
                    self.help(&[
                        b"If you say, e.g., `\\def\\a1{...}', then you must always",
                        b"put `1' after `\\a', since control sequence names are",
                        b"made up of letters only. The macro here has not been",
                        b"followed by the required stuff, so I'm ignoring it.",
                    ]);
                    self.error();
                    return -1;
                }
                let mut t = s;
                loop {
                    self.tb_push(self.toks[t]);
                    m += 1;
                    let mut u = t + 1;
                    let mut v = s;
                    loop {
                        if u == r {
                            if self.cur_tok != self.toks[v] {
                                break; // goto done
                            }
                            r = v + 1;
                            continue 'found;
                        }
                        if self.toks[u] != self.toks[v] {
                            break; // goto done
                        }
                        u += 1;
                        v += 1;
                    }
                    // done:
                    t += 1;
                    if t == r {
                        break;
                    }
                }
                r = s;
            }
            if self.cur_tok == self.par_token && self.long_state != LONG_CALL {
                self.macrocall_runaway_abort(mark, n, unbalance);
                return -1;
            }
            if self.cur_tok < RIGHT_BRACE_LIMIT {
                if self.cur_tok < LEFT_BRACE_LIMIT {
                    // §425
                    unbalance = 1;
                    self.tb_push(self.cur_tok);
                    if !self.macrocall_group(mark, n, &mut unbalance) {
                        return -1;
                    }
                } else {
                    // §421
                    self.back_input();
                    self.print_err_s(b"Argument of ");
                    self.sprint_cs(self.warning_index);
                    self.print_s(b" has an extra }");
                    self.help(&[
                        b"I've run across a `}' that doesn't seem to match anything.",
                        b"For example, `\\def\\a#1{...}' and `\\a}' would produce",
                        b"this error. If you simply proceed now, the `\\par' that",
                        b"I've just inserted will cause me to report a runaway",
                        b"argument that might be the root of the problem. But if",
                        b"your `}' was spurious, just type `2' and it will go away.",
                    ]);
                    self.align_state += 1;
                    self.long_state = CALL;
                    self.cur_tok = self.par_token;
                    self.ins_error();
                    continue 'found;
                }
            } else {
                // §419
                if self.cur_tok == SPACE_TOKEN
                    && self.toks[r] <= END_MATCH_TOKEN
                    && self.toks[r] >= MATCH_TOKEN
                {
                    continue 'found;
                }
                self.tb_push(self.cur_tok);
            }
            m += 1;
            if self.toks[r] > END_MATCH_TOKEN {
                continue 'found;
            }
            if self.toks[r] < MATCH_TOKEN {
                continue 'found;
            }
            break 'found;
        }
        // found:
        if s != NULL {
            // §426.  m=1 means the list is one token or one group, so a last token
            // below right_brace_limit is the group's closing brace.
            if !captured {
                self.pstack[n] = if m == 1 && self.tb[self.tb_ptr - 1] < RIGHT_BRACE_LIMIT {
                    self.tb_commit_strip(mark)
                } else {
                    self.tb_commit(mark)
                };
            }
            n += 1;
            if self.tracing_macros() > 0 {
                self.macrocall_show_arg(match_chr, n);
            }
        }
        // now toks[r] is a token whose command code is either match or end_match
        if self.toks[r] == END_MATCH_TOKEN && captured {
            self.capture_leave();
        }
        ((r as i64) << 32) | (n as u32 as i64)
    }

    /// §418's first pass, `r=s`, as a capture: of an undelimited parameter if the parameter text goes on at `s` with a match or the end_match, else
    /// of a delimited one, which moves `s` past its delimiter when it is done.  `macro_call`'s loop has it with `HERE`, the undelimited capture in
    /// line, and `macrocall_param` without: one choice for both, so that the `tried` that the first hands on is the capture the second would make.
    #[cfg(not(feature = "slow_capture"))]
    #[inline(always)]
    fn macrocall_capture<const HERE: bool>(&mut self, s: &mut i32, n: i32, mark: i32, m: &mut i32) -> i32 {
        if self.toks[*s] <= END_MATCH_TOKEN && self.toks[*s] >= MATCH_TOKEN {
            if HERE { self.capture_undelimited_here(n) } else { self.capture_undelimited(n) }
        } else {
            self.v_macrocall.delimiter = *s;
            self.capture_delimited(s, n, mark, m)
        }
    }

    /// §426's line of `\tracingmacros` for the argument `n`, with its test of `\tracingstacklevels`.
    #[cold]
    #[inline(never)]
    fn macrocall_show_arg(&mut self, match_chr: i32, n: i32) {
        if self.tracing_stack_levels() == 0 || self.input_ptr < self.tracing_stack_levels() {
            self.begin_diagnostic();
            self.print_nl(match_chr);
            self.print_int(n);
            self.print_s(b"<-");
            self.show_token_list(self.pstack[n - 1] + 1, NULL, 1000);
            self.end_diagnostic(false);
        }
    }

    /// §425's loop, with its left brace on the builder and its `unbalance` above 0.  False if §422 ended it, for the caller's `return`.
    #[inline]
    fn macrocall_group(&mut self, mark: i32, n: i32, unbalance: &mut i32) -> bool {
        loop {
            #[cfg(not(feature = "slow_capture"))]
            if self.state() == TOKEN_LIST {
                let par = if self.long_state == LONG_CALL { 0 } else { self.par_token };
                self.capture_group(unbalance, par);
                if *unbalance == 1 {
                    if let Some(t) = self.capture_right_brace() {
                        *unbalance = 0;
                        self.tb_push(t);
                        return true;
                    }
                }
            }
            self.get_token();
            if self.cur_tok == self.par_token && self.long_state != LONG_CALL {
                self.macrocall_runaway_abort(mark, n, *unbalance);
                return false;
            }
            if self.cur_tok < RIGHT_BRACE_LIMIT {
                if self.cur_tok < LEFT_BRACE_LIMIT {
                    *unbalance += 1;
                } else {
                    *unbalance -= 1;
                    if *unbalance == 0 {
                        break; // goto done1
                    }
                }
            }
            self.tb_push(self.cur_tok);
        }
        // done1: the right brace
        self.tb_push(self.cur_tok);
        true
    }

    /// §422 Report a runaway argument and abort; the caller does the `return`.  `pstack[n]`, the list
    /// in flight, has no block yet: it is the builder from `mark`, hence `0..n` where WEB has `0..n`
    /// inclusive.
    #[cold]
    #[inline(never)]
    fn macrocall_runaway_abort(&mut self, mark: i32, n: i32, unbalance: i32) {
        if self.long_state == CALL {
            self.runaway();
            self.print_err_s(b"Paragraph ended before ");
            self.sprint_cs(self.warning_index);
            self.print_s(b" was complete");
            self.help(&[
                b"I suspect you've forgotten a `}', causing me to apply this",
                b"control sequence to too much text. How can we recover?",
                b"My plan is to forget the whole thing and hope for the best.",
            ]);
            self.back_error();
        }
        self.tb_discard(mark);
        self.align_state -= unbalance;
        for m in 0..n {
            self.arg_release(self.pstack[m]);
        }
    }
}
