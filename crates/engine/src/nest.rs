//! §229-237 Part 16: the semantic nest.
#![forbid(unsafe_code)]
#![deny(unreachable_patterns, unused_variables)]
#![allow(non_snake_case, unused_mut, unused_imports)]

use crate::access::*;
use crate::consts::*;
use crate::host::*;
use crate::raw::*;
use crate::state::*;

impl Tex {
    /// §229
    pub fn print_mode(&mut self, m: i32) {
        if m > 0 {
            match m / (MAX_COMMAND + 1) {
                0 => self.print_s(b"vertical mode"),
                1 => self.print_s(b"horizontal mode"),
                2 => self.print_s(b"display math mode"),
                _ => {}
            }
        } else if m == 0 {
            self.print_s(b"no mode");
        } else {
            match (-m) / (MAX_COMMAND + 1) {
                0 => self.print_s(b"internal vertical mode"),
                1 => self.print_s(b"restricted horizontal mode"),
                2 => self.print_s(b"math mode"),
                _ => {}
            }
        }
    }

    /// §229
    pub fn print_in_mode(&mut self, m: i32) {
        if m > 0 {
            match m / (MAX_COMMAND + 1) {
                0 => self.print_s(b"' in vertical mode"),
                1 => self.print_s(b"' in horizontal mode"),
                2 => self.print_s(b"' in display math mode"),
                _ => {}
            }
        } else if m == 0 {
            self.print_s(b"' in no mode");
        } else {
            match (-m) / (MAX_COMMAND + 1) {
                0 => self.print_s(b"' in internal vertical mode"),
                1 => self.print_s(b"' in restricted horizontal mode"),
                2 => self.print_s(b"' in math mode"),
                _ => {}
            }
        }
    }

    /// §234
    pub fn push_nest(&mut self) {
        if self.nest_ptr > self.max_nest_stack {
            self.max_nest_stack = self.nest_ptr;
            if self.nest_ptr == self.nest_size {
                self.overflow(b"semantic nest size", self.nest_size);
            }
        }
        self.nest[self.nest_ptr] = self.cur_list;
        self.nest_ptr += 1;
        let h = self.get_avail();
        self.set_head(h);
        self.set_tail(h);
        self.set_prev_graf(0);
        self.set_mode_line(self.line);
        self.set_eTeX_aux(NULL);
    }

    /// §235
    pub fn pop_nest(&mut self) {
        self.free_avail(self.head());
        self.nest_ptr -= 1;
        self.cur_list = self.nest[self.nest_ptr];
    }

    /// §236
    pub fn show_activities(&mut self) {
        self.nest[self.nest_ptr] = self.cur_list;
        self.print_nl_s(b"");
        self.print_ln();
        for p in (0..=self.nest_ptr).rev() {
            let m = self.nest[p].mode_field;
            let a = self.nest[p].aux_field;
            self.print_nl_s(b"### ");
            self.print_mode(m);
            self.print_s(b" entered at line ");
            self.print_int(abs(self.nest[p].ml_field));
            if m == HMODE && self.nest[p].pg_field != 0o40600000 {
                self.print_s(b" (language");
                self.print_int(self.nest[p].pg_field % 0o200000);
                self.print_s(b":hyphenmin");
                self.print_int(self.nest[p].pg_field / 0o20000000);
                self.print_char(b',' as i32);
                self.print_int((self.nest[p].pg_field / 0o200000) % 0o100);
                self.print_char(b')' as i32);
            }
            if self.nest[p].ml_field < 0 {
                self.print_s(b" (\\output routine)");
            }
            if p == 0 {
                // §1163 Show the status of the current page
                if PAGE_HEAD != self.page_tail {
                    self.print_nl_s(b"### current page:");
                    if self.output_active {
                        self.print_s(b" (held over for next output)");
                    }
                    self.show_box(self.link(PAGE_HEAD));
                    if self.page_contents > EMPTY {
                        self.print_nl_s(b"total height ");
                        self.print_totals();
                        self.print_nl_s(b" goal height ");
                        self.print_scaled(self.page_goal());
                        let mut r = self.link(PAGE_INS_HEAD);
                        while r != PAGE_INS_HEAD {
                            self.print_ln();
                            self.print_esc_s(b"insert");
                            let mut t = self.subtype(r);
                            self.print_int(t);
                            self.print_s(b" adds ");
                            if self.count(t) == 1000 {
                                self.print_scaled(self.height(r));
                            } else {
                                // Widen to i64: the product can exceed i32 range, and what prints is not stored.
                                let x = self.x_over_n(self.height(r), 1000);
                                self.print_scaled(self.held(x as i64 * self.count(t) as i64));
                            }
                            if self.ty(r) == SPLIT_UP {
                                let mut q = PAGE_HEAD;
                                t = 0;
                                loop {
                                    q = self.link(q);
                                    if self.ty(q) == INS_NODE && self.subtype(q) == self.subtype(r) {
                                        t += 1;
                                    }
                                    if q == self.broken_ins(r) {
                                        break;
                                    }
                                }
                                self.print_s(b", #");
                                self.print_int(t);
                                self.print_s(b" might split");
                            }
                            r = self.link(r);
                        }
                    }
                }
                if self.link(CONTRIB_HEAD) != NULL {
                    self.print_nl_s(b"### recent contributions:");
                }
            }
            self.show_box(self.link(self.nest[p].head_field));
            // §237 Show the auxiliary field, |a|
            match abs(m) / (MAX_COMMAND + 1) {
                0 => {
                    self.print_nl_s(b"prevdepth ");
                    if a.sc() <= self.pdf_ignored_dimen() {
                        self.print_s(b"ignored");
                    } else {
                        self.print_scaled(a.sc());
                    }
                    if self.nest[p].pg_field != 0 {
                        self.print_s(b", prevgraf ");
                        self.print_int(self.nest[p].pg_field);
                        if self.nest[p].pg_field != 1 {
                            self.print_s(b" lines");
                        } else {
                            self.print_s(b" line");
                        }
                    }
                }
                1 => {
                    self.print_nl_s(b"spacefactor ");
                    self.print_int(a.lh());
                    if m > 0 && a.rh() > 0 {
                        self.print_s(b", current language ");
                        self.print_int(a.rh());
                    }
                }
                2 => {
                    if a.int() != NULL {
                        self.print_s(b"this will begin denominator of:");
                        self.show_box(a.int());
                    }
                }
                _ => {} // there are no other cases
            }
        }
    }
}
