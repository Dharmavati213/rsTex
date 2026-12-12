//! §151-179 Part 10: data structures for boxes and their friends.
//!
//! The field macros of this part are in access.rs; what is here is the node constructors, in WEB's
//! order of stores.  A node's words other than those stored here keep what the allocator left in
//! them, as in WEB: see `get_node` for the two SyncTeX words of a node of 4 words or more.
#![forbid(unsafe_code)]
#![deny(unreachable_patterns, unused_variables)]
#![allow(non_snake_case, unused_mut, unused_imports)]

use crate::access::*;
use crate::consts::*;
use crate::host::*;
use crate::raw::*;
use crate::state::*;

impl Tex {
    /// §154
    pub fn new_null_box(&mut self) -> i32 {
        let p = self.get_node(BOX_NODE_SIZE);
        self.set_ty(p, HLIST_NODE);
        self.set_subtype(p, MIN_QUARTERWORD);
        self.set_width(p, 0);
        self.set_depth(p, 0);
        self.set_height(p, 0);
        self.set_shift_amount(p, 0);
        self.set_list_ptr(p, NULL);
        self.set_glue_sign(p, NORMAL);
        self.set_glue_order(p, NORMAL);
        self.set_glue_set(p, 0.0);
        p
    }

    /// §157
    pub fn new_rule(&mut self) -> i32 {
        let p = self.get_node(RULE_NODE_SIZE);
        self.set_ty(p, RULE_NODE);
        self.set_subtype(p, 0); // the subtype is not used
        self.set_width(p, NULL_FLAG);
        self.set_depth(p, NULL_FLAG);
        self.set_height(p, NULL_FLAG);
        p
    }

    /// §162
    pub fn new_ligature(&mut self, f: i32, c: i32, q: i32) -> i32 {
        let p = self.get_node(SMALL_NODE_SIZE);
        self.set_ty(p, LIGATURE_NODE);
        let lc = self.lig_char(p);
        self.set_font(lc, f);
        self.set_character(lc, c);
        self.set_lig_ptr(p, q);
        self.set_subtype(p, 0);
        p
    }

    /// §162
    pub fn new_lig_item(&mut self, c: i32) -> i32 {
        let p = self.get_node(SMALL_NODE_SIZE);
        self.set_character(p, c);
        self.set_lig_ptr(p, NULL);
        p
    }

    /// §163
    pub fn new_disc(&mut self) -> i32 {
        let p = self.get_node(SMALL_NODE_SIZE);
        self.set_ty(p, DISC_NODE);
        self.set_replace_count(p, 0);
        self.set_pre_break(p, NULL);
        self.set_post_break(p, NULL);
        p
    }

    /// §165
    pub fn new_math(&mut self, w: i32, s: i32) -> i32 {
        let p = self.get_node(MEDIUM_NODE_SIZE);
        self.set_ty(p, MATH_NODE);
        self.set_subtype(p, s);
        self.set_width(p, w);
        p
    }

    /// §169
    pub fn new_spec(&mut self, p: i32) -> i32 {
        let q = self.get_node(GLUE_SPEC_SIZE);
        self.mem[q] = self.mem[p];
        self.set_glue_ref_count(q, NULL);
        self.set_width(q, self.width(p));
        self.set_stretch(q, self.stretch(p));
        self.set_shrink(q, self.shrink(p));
        q
    }

    /// §170
    pub fn new_param_glue(&mut self, n: i32) -> i32 {
        let p = self.get_node(MEDIUM_NODE_SIZE);
        self.set_ty(p, GLUE_NODE);
        self.set_subtype(p, n + 1);
        self.set_leader_ptr(p, NULL);
        // §242 Current mem equivalent of glue parameter number n
        let q = self.glue_par(n);
        self.set_glue_ptr(p, q);
        self.set_glue_ref_count(q, self.glue_ref_count(q) + 1);
        p
    }

    /// §171
    pub fn new_glue(&mut self, q: i32) -> i32 {
        let p = self.get_node(MEDIUM_NODE_SIZE);
        self.set_ty(p, GLUE_NODE);
        self.set_subtype(p, NORMAL);
        self.set_leader_ptr(p, NULL);
        self.set_glue_ptr(p, q);
        self.set_glue_ref_count(q, self.glue_ref_count(q) + 1);
        p
    }

    /// §172
    pub fn new_skip_param(&mut self, n: i32) -> i32 {
        // §242
        let g = self.glue_par(n);
        self.temp_ptr = self.new_spec(g);
        let p = self.new_glue(self.temp_ptr);
        self.set_glue_ref_count(self.temp_ptr, NULL);
        self.set_subtype(p, n + 1);
        p
    }

    /// §174
    pub fn new_kern(&mut self, w: i32) -> i32 {
        let p = self.get_node(MEDIUM_NODE_SIZE);
        self.set_ty(p, KERN_NODE);
        self.set_subtype(p, NORMAL);
        self.set_width(p, w);
        p
    }

    /// §176
    pub fn new_penalty(&mut self, m: i32) -> i32 {
        let p = self.get_node(MEDIUM_NODE_SIZE);
        self.set_ty(p, PENALTY_NODE);
        self.set_subtype(p, 0); // the subtype is not used
        self.set_penalty(p, m);
        p
    }
}
