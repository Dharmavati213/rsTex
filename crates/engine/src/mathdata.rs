//! §856-874 Part 34: data structures for math mode.
//!
//! The noads themselves are in `access.rs`; here are their constructors and the routines that display them.
//! `show_node_list`, in `show.rs`, holds the cases of the noads.
#![forbid(unsafe_code)]
#![deny(unreachable_patterns, unused_variables)]
#![allow(non_snake_case, unused_mut, unused_imports)]

use crate::access::*;
use crate::consts::*;
use crate::host::*;
use crate::raw::*;
use crate::state::*;

impl Tex {
    /// §862
    pub fn new_noad(&mut self) -> i32 {
        let p = self.get_node(NOAD_SIZE);
        self.set_ty(p, ORD_NOAD);
        self.set_subtype(p, NORMAL);
        let e = self.empty_field;
        let n = self.nucleus(p);
        self.mem[n] = e;
        let n = self.subscr(p);
        self.mem[n] = e;
        let n = self.supscr(p);
        self.mem[n] = e;
        p
    }

    /// §864
    pub fn new_style(&mut self, s: i32) -> i32 {
        let p = self.get_node(STYLE_NODE_SIZE);
        self.set_ty(p, STYLE_NODE);
        self.set_subtype(p, s);
        // The width and depth are not used.
        self.set_width(p, 0);
        self.set_depth(p, 0);
        p
    }

    /// §865
    pub fn new_choice(&mut self) -> i32 {
        let p = self.get_node(STYLE_NODE_SIZE);
        self.set_ty(p, CHOICE_NODE);
        self.set_subtype(p, 0);
        self.set_display_mlist(p, NULL);
        self.set_text_mlist(p, NULL);
        self.set_script_mlist(p, NULL);
        self.set_script_script_mlist(p, NULL);
        p
    }

    /// §867
    pub fn print_fam_and_char(&mut self, p: i32) {
        self.print_esc_s(b"fam");
        self.print_int(self.fam(p));
        self.print_char(b' ' as i32);
        self.print(self.character(p));
    }

    /// §867
    pub fn print_delimiter(&mut self, p: i32) {
        let mut a = self.small_fam(p) * 256 + self.small_char(p);
        a = a * 0x1000 + self.large_fam(p) * 256 + self.large_char(p);
        if a < 0 {
            self.print_int(a); // this should never happen
        } else {
            self.print_hex(a);
        }
    }

    /// §868
    pub fn print_subsidiary_data(&mut self, p: i32, c: i32) {
        if self.cur_length() >= self.depth_threshold {
            if self.math_type(p) != EMPTY {
                self.print_s(b" []");
            }
        } else {
            self.append_char(c); // include c in the recursion history
            self.temp_ptr = p; // prepare for show_info if recursion is needed
            match self.math_type(p) {
                MATH_CHAR => {
                    self.print_ln();
                    self.print_current_string();
                    self.print_fam_and_char(p);
                }
                SUB_BOX => self.show_info(), // recursive call
                SUB_MLIST => {
                    if self.info(p) == NULL {
                        self.print_ln();
                        self.print_current_string();
                        self.print_s(b"{}");
                    } else {
                        self.show_info(); // recursive call
                    }
                }
                _ => {} // empty
            }
            self.flush_char(); // remove c from the recursion history
        }
    }

    /// §869
    pub fn show_info(&mut self) {
        self.show_node_list(self.info(self.temp_ptr));
    }

    /// §870
    pub fn print_style(&mut self, c: i32) {
        match c / 2 {
            0 => self.print_esc_s(b"displaystyle"),
            1 => self.print_esc_s(b"textstyle"),
            2 => self.print_esc_s(b"scriptstyle"),
            3 => self.print_esc_s(b"scriptscriptstyle"),
            _ => self.print_s(b"Unknown style!"),
        }
    }
}
