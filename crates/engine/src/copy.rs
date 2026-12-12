//! §217-224 Parts 13-14: destroying and copying boxes.
//!
//! Token lists held by nodes are headers in `toks`: `add_token_ref` and `delete_token_ref` are in
//! toks.rs, and nothing here reads them.  Glue specifications, char nodes, `margin_char` and the
//! copy's temporary head stay in `mem`.
//!
//! DROPPED §218: delete_token_ref is in toks.rs; token_ref_count is in the toks header.
#![forbid(unsafe_code)]
#![deny(unreachable_patterns, unused_variables)]
#![allow(non_snake_case, unused_mut, unused_imports)]

use crate::access::*;
use crate::consts::*;
use crate::host::*;
use crate::raw::*;
use crate::state::*;

/// Math, glue, kern and penalty nodes, whose codes are 9 to 12.
#[inline(always)]
const fn is_medium_node(t: i32) -> bool {
    (t - MATH_NODE) as u32 <= (PENALTY_NODE - MATH_NODE) as u32
}

/// `x` if `c`, otherwise `y`, with no branch.
#[inline(always)]
const fn pick(c: bool, x: i32, y: i32) -> i32 {
    let m = -(c as i32);
    (x & m) | (y & !m)
}

impl Tex {
    /// §219
    pub fn delete_glue_ref(&mut self, p: i32) {
        self.fast_delete_glue_ref(p);
    }

    /// §220
    pub fn flush_node_list(&mut self, p: i32) {
        let mut p = p;
        while p != NULL {
            if p >= MEM_SPLIT {
                let mut avail = self.avail;
                let mut count = 0;
                let mem = &mut self.mem;
                while p >= MEM_SPLIT {
                    let next = mem[p].rh();
                    mem[p].set_rh(avail);
                    avail = p;
                    p = next;
                    count += 1;
                }
                self.avail = avail;
                self.dyn_used -= count;
                if p == NULL {
                    return;
                }
            }
            let w0 = self.mem[p];
            let q = w0.rh();
            'done: {
                // Branchless fast path for the most common non-character nodes to avoid branch mispredictions on mixed node lists.  A glue node takes off a
                // reference that is not the last, and any other node takes nothing off its own first word.
                let t = w0.b0();
                let is_glue = t == GLUE_NODE;
                let w1 = self.mem[p + 1];
                let g = pick(is_glue, w1.lh(), p);
                let ref_cnt = self.mem[g].rh();
                if is_medium_node(t) & (!is_glue | ((ref_cnt != NULL) & (w1.rh() == NULL))) {
                    self.mem[g].set_rh(ref_cnt - is_glue as i32);
                    self.free_node_leaf(p, MEDIUM_NODE_SIZE);
                    break 'done;
                }
                match t {
                    HLIST_NODE | VLIST_NODE | UNSET_NODE => {
                        let sub = self.list_ptr(p);
                        if sub != NULL {
                            self.flush_node_list(sub);
                        }
                        self.free_node_leaf(p, BOX_NODE_SIZE);
                        break 'done;
                    }
                    RULE_NODE => {
                        self.free_node_leaf(p, RULE_NODE_SIZE);
                        break 'done;
                    }
                    INS_NODE => {
                        let sub = self.ins_ptr(p);
                        if sub != NULL {
                            self.flush_node_list(sub);
                        }
                        self.delete_glue_ref(self.split_top_ptr(p));
                        self.free_node_leaf(p, INS_NODE_SIZE);
                        break 'done;
                    }
                    WHATSIT_NODE => {
                        // §1605 Wipe out the whatsit node p and goto done
                        match w0.b1() {
                            OPEN_NODE => self.free_node(p, OPEN_NODE_SIZE),
                            WRITE_NODE | SPECIAL_NODE | LATESPECIAL_NODE => {
                                self.delete_token_ref(self.write_tokens(p));
                                self.free_node(p, WRITE_NODE_SIZE);
                                break 'done;
                            }
                            CLOSE_NODE | LANGUAGE_NODE => self.free_node(p, SMALL_NODE_SIZE),
                            PDF_LITERAL_NODE | PDF_LATELITERAL_NODE => {
                                self.delete_token_ref(self.pdf_literal_data(p));
                                self.free_node(p, WRITE_NODE_SIZE);
                            }
                            PDF_COLORSTACK_NODE => {
                                if self.pdf_colorstack_cmd(p) <= COLORSTACK_DATA {
                                    self.delete_token_ref(self.pdf_colorstack_data(p));
                                    self.free_node(p, PDF_COLORSTACK_SETTER_NODE_SIZE);
                                } else {
                                    self.free_node(p, PDF_COLORSTACK_GETTER_NODE_SIZE);
                                }
                            }
                            PDF_SETMATRIX_NODE => {
                                self.delete_token_ref(self.pdf_setmatrix_data(p));
                                self.free_node(p, PDF_SETMATRIX_NODE_SIZE);
                            }
                            PDF_SAVE_NODE => self.free_node(p, PDF_SAVE_NODE_SIZE),
                            PDF_RESTORE_NODE => self.free_node(p, PDF_RESTORE_NODE_SIZE),
                            PDF_REFOBJ_NODE => self.free_node(p, PDF_REFOBJ_NODE_SIZE),
                            PDF_REFXFORM_NODE => self.free_node(p, PDF_REFXFORM_NODE_SIZE),
                            PDF_REFXIMAGE_NODE => self.free_node(p, PDF_REFXIMAGE_NODE_SIZE),
                            PDF_ANNOT_NODE => {
                                self.delete_token_ref(self.pdf_annot_data(p));
                                self.free_node(p, PDF_ANNOT_NODE_SIZE);
                            }
                            PDF_START_LINK_NODE => {
                                if self.pdf_link_attr(p) != NULL {
                                    self.delete_token_ref(self.pdf_link_attr(p));
                                }
                                self.delete_action_ref(self.pdf_link_action(p));
                                self.free_node(p, PDF_ANNOT_NODE_SIZE);
                            }
                            PDF_END_LINK_NODE => self.free_node(p, SMALL_NODE_SIZE),
                            PDF_DEST_NODE => {
                                if self.pdf_dest_named_id(p) > 0 {
                                    self.delete_token_ref(self.pdf_dest_id(p));
                                }
                                self.free_node(p, PDF_DEST_NODE_SIZE);
                            }
                            PDF_THREAD_NODE | PDF_START_THREAD_NODE => {
                                if self.pdf_thread_named_id(p) > 0 {
                                    self.delete_token_ref(self.pdf_thread_id(p));
                                }
                                if self.pdf_thread_attr(p) != NULL {
                                    self.delete_token_ref(self.pdf_thread_attr(p));
                                }
                                self.free_node(p, PDF_THREAD_NODE_SIZE);
                            }
                            PDF_END_THREAD_NODE => self.free_node(p, SMALL_NODE_SIZE),
                            PDF_SAVE_POS_NODE => self.free_node(p, SMALL_NODE_SIZE),
                            PDF_SNAP_REF_POINT_NODE => self.free_node(p, SMALL_NODE_SIZE),
                            PDF_SNAPY_NODE => {
                                self.delete_glue_ref(self.snap_glue_ptr(p));
                                self.free_node(p, SNAP_NODE_SIZE);
                            }
                            PDF_SNAPY_COMP_NODE => self.free_node(p, SMALL_NODE_SIZE),
                            PDF_INTERWORD_SPACE_ON_NODE => self.free_node(p, SMALL_NODE_SIZE),
                            PDF_INTERWORD_SPACE_OFF_NODE => self.free_node(p, SMALL_NODE_SIZE),
                            PDF_FAKE_SPACE_NODE => self.free_node(p, SMALL_NODE_SIZE),
                            PDF_RUNNING_LINK_OFF_NODE => self.free_node(p, SMALL_NODE_SIZE),
                            PDF_RUNNING_LINK_ON_NODE => self.free_node(p, SMALL_NODE_SIZE),
                            _ => self.confusion(b"ext3"),
                        }
                        break 'done;
                    }
                    GLUE_NODE => {
                        self.fast_delete_glue_ref(w1.lh());
                        let lp = w1.rh();
                        if lp != NULL {
                            self.flush_node_list(lp);
                        }
                        self.free_node_leaf(p, MEDIUM_NODE_SIZE);
                        break 'done;
                    }
                    KERN_NODE | MATH_NODE | PENALTY_NODE => {
                        self.free_node_leaf(p, MEDIUM_NODE_SIZE);
                        break 'done;
                    }
                    MARGIN_KERN_NODE => {
                        self.free_avail(self.margin_char(p));
                        self.free_node_leaf(p, MARGIN_KERN_NODE_SIZE);
                        break 'done;
                    }
                    LIGATURE_NODE => {
                        let sub = self.lig_ptr(p);
                        if sub != NULL {
                            self.flush_node_list(sub);
                        }
                    }
                    MARK_NODE => self.delete_token_ref(self.mark_ptr(p)),
                    DISC_NODE => {
                        let pre = self.pre_break(p);
                        if pre != NULL {
                            self.flush_node_list(pre);
                        }
                        let post = self.post_break(p);
                        if post != NULL {
                            self.flush_node_list(post);
                        }
                    }
                    ADJUST_NODE => {
                        let sub = self.adjust_ptr(p);
                        if sub != NULL {
                            self.flush_node_list(sub);
                        }
                    }
                    // §874 Cases of flush_node_list that arise in mlists only
                    STYLE_NODE => {
                        self.free_node_leaf(p, STYLE_NODE_SIZE);
                        break 'done;
                    }
                    CHOICE_NODE => {
                        self.flush_node_list(self.display_mlist(p));
                        self.flush_node_list(self.text_mlist(p));
                        self.flush_node_list(self.script_mlist(p));
                        self.flush_node_list(self.script_script_mlist(p));
                        self.free_node_leaf(p, STYLE_NODE_SIZE);
                        break 'done;
                    }
                    ORD_NOAD | OP_NOAD | BIN_NOAD | REL_NOAD | OPEN_NOAD | CLOSE_NOAD | PUNCT_NOAD | INNER_NOAD
                    | RADICAL_NOAD | OVER_NOAD | UNDER_NOAD | VCENTER_NOAD | ACCENT_NOAD => {
                        if self.math_type(self.nucleus(p)) >= SUB_BOX {
                            self.flush_node_list(self.info(self.nucleus(p)));
                        }
                        if self.math_type(self.supscr(p)) >= SUB_BOX {
                            self.flush_node_list(self.info(self.supscr(p)));
                        }
                        if self.math_type(self.subscr(p)) >= SUB_BOX {
                            self.flush_node_list(self.info(self.subscr(p)));
                        }
                        if t == RADICAL_NOAD {
                            self.free_node_leaf(p, RADICAL_NOAD_SIZE);
                        } else if t == ACCENT_NOAD {
                            self.free_node_leaf(p, ACCENT_NOAD_SIZE);
                        } else {
                            self.free_node_leaf(p, NOAD_SIZE);
                        }
                        break 'done;
                    }
                    LEFT_NOAD | RIGHT_NOAD => {
                        self.free_node_leaf(p, NOAD_SIZE);
                        break 'done;
                    }
                    FRACTION_NOAD => {
                        self.flush_node_list(self.info(self.numerator(p)));
                        self.flush_node_list(self.info(self.denominator(p)));
                        self.free_node_leaf(p, FRACTION_NOAD_SIZE);
                        break 'done;
                    }
                    _ => self.confusion(b"flushing"),
                }
                self.free_node_leaf(p, SMALL_NODE_SIZE);
            } // done:
            p = q;
        }
    }

    /// §222
    pub fn copy_node_list(&mut self, p: i32) -> i32 {
        // Fast path for empty lists (common for glue leaders and empty boxes).  `h`
        // would come off `avail` and go back as it was.
        if p == NULL && self.avail != NULL {
            return NULL;
        }
        let mut p = p;
        let h = self.get_avail();
        let mut q = h;
        let mut r: i32;
        let mut words: i32;
        while p != NULL {
            // §223 Make a copy of node p in node r
            if p >= MEM_SPLIT {
                let mut avail = self.avail;
                if avail != NULL {
                    let mut count = 0;
                    let mem = &mut self.mem;
                    while p >= MEM_SPLIT && avail != NULL {
                        let rn = avail;
                        avail = mem[rn].rh();
                        let w = mem[p];
                        mem[rn] = w;
                        mem[q].set_rh(rn);
                        q = rn;
                        p = w.rh();
                        count += 1;
                    }
                    self.avail = avail;
                    self.dyn_used += count;
                }
                while p >= MEM_SPLIT {
                    let rn = self.get_avail();
                    let w = self.mem[p];
                    self.mem[rn] = w;
                    self.mem[q].set_rh(rn);
                    q = rn;
                    p = w.rh();
                }
                if p == NULL {
                    break;
                }
            }
            words = 1; // this setting occurs in more branches than any other
            let w0 = self.mem[p];
            let t = w0.b0();
            let w1 = self.mem[p + 1];
            if is_medium_node(t) & ((t != GLUE_NODE) | ((w1.rh() == NULL) & (self.avail != NULL))) {
                // The cases of glue, kern, math and penalty nodes below, with no jump: `flush_node_list` says why.  A glue node
                // adds a reference, and any other node adds nothing to its own first word.
                r = self.get_node_leaf(MEDIUM_NODE_SIZE);
                let is_glue = t == GLUE_NODE;
                let g = pick(is_glue, w1.lh(), p);
                let mem = &mut self.mem;
                let rc = mem[g].rh();
                mem[g].set_rh(rc + is_glue as i32);
                mem[r] = w0;
                mem[r + 1] = w1;
                // §224 and §1928: the last two words of a kern, math or penalty node go over whole, and a glue node's as `int`s, which leave `lh`
                // as it was.  A line box whose glue fields were never set reads an old `lh` as its glue sign and order.
                let old = pick(is_glue, r, p);
                mem[r + 2] = Word::hh(mem[p + 2].rh(), mem[old + 2].lh());
                mem[r + 3] = Word::hh(mem[p + 3].rh(), mem[old + 3].lh());
                mem[q].set_rh(r);
                q = r;
                p = w0.rh();
                continue;
            } else {
                // §224 Case statement to copy different types and set words to the number of initial words not yet copied
                match t {
                    HLIST_NODE | VLIST_NODE | UNSET_NODE => {
                        r = self.get_node_leaf(BOX_NODE_SIZE);
                        // §1926 Copy the box SyncTeX information
                        self.set_sync_tag(r + BOX_NODE_SIZE, self.sync_tag(p + BOX_NODE_SIZE));
                        self.set_sync_line(r + BOX_NODE_SIZE, self.sync_line(p + BOX_NODE_SIZE));
                        self.mem[r + 6] = self.mem[p + 6];
                        self.mem[r + 5] = self.mem[p + 5]; // copy the last two words
                        let lp = self.list_ptr(p);
                        let c = if lp == NULL && self.avail != NULL { NULL } else { self.copy_node_list(lp) };
                        self.set_list_ptr(r, c); // this affects mem[r+5]
                        words = 5;
                    }
                    RULE_NODE => {
                        r = self.get_node(RULE_NODE_SIZE);
                        // §1927: WEB does not copy the SyncTeX information of a rule
                        words = RULE_NODE_SIZE - SYNCTEX_FIELD_SIZE;
                    }
                    INS_NODE => {
                        r = self.get_node(INS_NODE_SIZE);
                        self.mem[r + 4] = self.mem[p + 4];
                        self.add_glue_ref(self.split_top_ptr(p));
                        let c = self.copy_node_list(self.ins_ptr(p));
                        self.set_ins_ptr(r, c); // this affects mem[r+4]
                        words = INS_NODE_SIZE - 1;
                    }
                    WHATSIT_NODE => {
                        // §1604 Make a partial copy of the whatsit node p and make r point to it; set words to the number of initial words not yet copied
                        match self.subtype(p) {
                            OPEN_NODE => {
                                r = self.get_node(OPEN_NODE_SIZE);
                                words = OPEN_NODE_SIZE;
                            }
                            WRITE_NODE | SPECIAL_NODE | LATESPECIAL_NODE => {
                                r = self.get_node(WRITE_NODE_SIZE);
                                self.add_token_ref(self.write_tokens(p));
                                words = WRITE_NODE_SIZE;
                            }
                            CLOSE_NODE | LANGUAGE_NODE => {
                                r = self.get_node(SMALL_NODE_SIZE);
                                words = SMALL_NODE_SIZE;
                            }
                            PDF_LITERAL_NODE | PDF_LATELITERAL_NODE => {
                                r = self.get_node(WRITE_NODE_SIZE);
                                self.add_token_ref(self.pdf_literal_data(p));
                                words = WRITE_NODE_SIZE;
                            }
                            PDF_COLORSTACK_NODE => {
                                if self.pdf_colorstack_cmd(p) <= COLORSTACK_DATA {
                                    r = self.get_node(PDF_COLORSTACK_SETTER_NODE_SIZE);
                                    self.add_token_ref(self.pdf_colorstack_data(p));
                                    words = PDF_COLORSTACK_SETTER_NODE_SIZE;
                                } else {
                                    r = self.get_node(PDF_COLORSTACK_GETTER_NODE_SIZE);
                                    words = PDF_COLORSTACK_GETTER_NODE_SIZE;
                                }
                            }
                            PDF_SETMATRIX_NODE => {
                                r = self.get_node(PDF_SETMATRIX_NODE_SIZE);
                                self.add_token_ref(self.pdf_setmatrix_data(p));
                                words = PDF_SETMATRIX_NODE_SIZE;
                            }
                            PDF_SAVE_NODE => {
                                r = self.get_node(PDF_SAVE_NODE_SIZE);
                                words = PDF_SAVE_NODE_SIZE;
                            }
                            PDF_RESTORE_NODE => {
                                r = self.get_node(PDF_RESTORE_NODE_SIZE);
                                words = PDF_RESTORE_NODE_SIZE;
                            }
                            PDF_REFOBJ_NODE => {
                                r = self.get_node(PDF_REFOBJ_NODE_SIZE);
                                words = PDF_REFOBJ_NODE_SIZE;
                            }
                            PDF_REFXFORM_NODE => {
                                r = self.get_node(PDF_REFXFORM_NODE_SIZE);
                                words = PDF_REFXFORM_NODE_SIZE;
                            }
                            PDF_REFXIMAGE_NODE => {
                                r = self.get_node(PDF_REFXIMAGE_NODE_SIZE);
                                words = PDF_REFXIMAGE_NODE_SIZE;
                            }
                            PDF_ANNOT_NODE => {
                                r = self.get_node(PDF_ANNOT_NODE_SIZE);
                                self.add_token_ref(self.pdf_annot_data(p));
                                words = PDF_ANNOT_NODE_SIZE;
                            }
                            PDF_START_LINK_NODE => {
                                r = self.get_node(PDF_ANNOT_NODE_SIZE);
                                self.set_pdf_height(r, self.pdf_height(p));
                                self.set_pdf_depth(r, self.pdf_depth(p));
                                self.set_pdf_width(r, self.pdf_width(p));
                                self.set_pdf_link_attr(r, self.pdf_link_attr(p));
                                if self.pdf_link_attr(r) != NULL {
                                    self.add_token_ref(self.pdf_link_attr(r));
                                }
                                self.set_pdf_link_action(r, self.pdf_link_action(p));
                                self.add_action_ref(self.pdf_link_action(r));
                                self.set_pdf_link_objnum(r, self.pdf_link_objnum(p));
                            }
                            PDF_END_LINK_NODE => r = self.get_node(SMALL_NODE_SIZE),
                            PDF_DEST_NODE => {
                                r = self.get_node(PDF_DEST_NODE_SIZE);
                                if self.pdf_dest_named_id(p) > 0 {
                                    self.add_token_ref(self.pdf_dest_id(p));
                                }
                                words = PDF_DEST_NODE_SIZE;
                            }
                            PDF_THREAD_NODE | PDF_START_THREAD_NODE => {
                                r = self.get_node(PDF_THREAD_NODE_SIZE);
                                if self.pdf_thread_named_id(p) > 0 {
                                    self.add_token_ref(self.pdf_thread_id(p));
                                }
                                if self.pdf_thread_attr(p) != NULL {
                                    self.add_token_ref(self.pdf_thread_attr(p));
                                }
                                words = PDF_THREAD_NODE_SIZE;
                            }
                            PDF_END_THREAD_NODE => r = self.get_node(SMALL_NODE_SIZE),
                            PDF_SAVE_POS_NODE => r = self.get_node(SMALL_NODE_SIZE),
                            PDF_SNAP_REF_POINT_NODE => r = self.get_node(SMALL_NODE_SIZE),
                            PDF_SNAPY_NODE => {
                                self.add_glue_ref(self.snap_glue_ptr(p));
                                r = self.get_node(SNAP_NODE_SIZE);
                                words = SNAP_NODE_SIZE;
                            }
                            PDF_SNAPY_COMP_NODE => r = self.get_node(SMALL_NODE_SIZE),
                            PDF_INTERWORD_SPACE_ON_NODE => r = self.get_node(SMALL_NODE_SIZE),
                            PDF_INTERWORD_SPACE_OFF_NODE => r = self.get_node(SMALL_NODE_SIZE),
                            PDF_FAKE_SPACE_NODE => r = self.get_node(SMALL_NODE_SIZE),
                            PDF_RUNNING_LINK_OFF_NODE => r = self.get_node(SMALL_NODE_SIZE),
                            PDF_RUNNING_LINK_ON_NODE => r = self.get_node(SMALL_NODE_SIZE),
                            _ => self.confusion(b"ext2"),
                        }
                    }
                    GLUE_NODE => {
                        r = self.get_node(MEDIUM_NODE_SIZE);
                        self.add_glue_ref(self.glue_ptr(p));
                        // §1928 Copy the medium sized node SyncTeX information
                        self.set_sync_tag(r + MEDIUM_NODE_SIZE, self.sync_tag(p + MEDIUM_NODE_SIZE));
                        self.set_sync_line(r + MEDIUM_NODE_SIZE, self.sync_line(p + MEDIUM_NODE_SIZE));
                        self.set_glue_ptr(r, self.glue_ptr(p));
                        let c = self.copy_node_list(self.leader_ptr(p));
                        self.set_leader_ptr(r, c);
                    }
                    KERN_NODE | MATH_NODE | PENALTY_NODE => {
                        r = self.get_node(MEDIUM_NODE_SIZE);
                        words = MEDIUM_NODE_SIZE;
                    }
                    MARGIN_KERN_NODE => {
                        r = self.get_node(MARGIN_KERN_NODE_SIZE);
                        let c = self.fast_get_avail();
                        self.set_margin_char(r, c);
                        self.set_font(self.margin_char(r), self.font(self.margin_char(p)));
                        self.set_character(self.margin_char(r), self.character(self.margin_char(p)));
                        words = SMALL_NODE_SIZE;
                    }
                    LIGATURE_NODE => {
                        r = self.get_node(SMALL_NODE_SIZE);
                        let lc = self.lig_char(r);
                        self.mem[lc] = self.mem[self.lig_char(p)]; // copy font and character
                        let c = self.copy_node_list(self.lig_ptr(p));
                        self.set_lig_ptr(r, c);
                    }
                    DISC_NODE => {
                        r = self.get_node(SMALL_NODE_SIZE);
                        let c = self.copy_node_list(self.pre_break(p));
                        self.set_pre_break(r, c);
                        let c = self.copy_node_list(self.post_break(p));
                        self.set_post_break(r, c);
                    }
                    MARK_NODE => {
                        r = self.get_node(SMALL_NODE_SIZE);
                        self.add_token_ref(self.mark_ptr(p));
                        words = SMALL_NODE_SIZE;
                    }
                    ADJUST_NODE => {
                        r = self.get_node(SMALL_NODE_SIZE);
                        let c = self.copy_node_list(self.adjust_ptr(p));
                        self.set_adjust_ptr(r, c);
                        // words=1=small_node_size-1
                    }
                    _ => self.confusion(b"copying"),
                }
            }
            while words > 0 {
                words -= 1;
                self.mem[r + words] = self.mem[p + words];
            }
            self.set_link(q, r);
            q = r;
            p = self.link(p);
        }
        self.set_link(q, NULL);
        q = self.link(h);
        self.free_avail(h);
        q
    }
}
