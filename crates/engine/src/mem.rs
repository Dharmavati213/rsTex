//! §128-150 Parts 8-9: packed data, dynamic memory allocation; §180-190 Part 11: memory layout.
//!
//! The allocator is literal: `get_node` and `free_node` fix every node address, and those show in
//! the statistics of `\tracingstats` and of `\dump`.  The one change is the contract's: `is_char_node(p)`
//! is `p >= MEM_SPLIT`, a compile-time boundary, so lo memory may grow only up to `MEM_SPLIT` and hi
//! memory down only to it.  `hi_mem_min` and `lo_mem_max` keep their meaning as the two water marks,
//! but neither is compared with the other any more.
//!
//! `print_word`, `check_mem` and `search_mem` are `debug` code in WEB, not compiled in the oracle.  They
//! are here since WEB declares them; nothing in a release run calls them.  tex.ch declares
//! `free` and `was_free` with ten elements, to be allocated by whoever turns `debug` on, so `check_mem`
//! keeps its own in `HVars` and the two fields of `Tex` stay unused.
//!
//! DROPPED §703: a section of `forward` declarations, which tangle prints after search_mem.  All procedures are methods of `Tex`.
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
        /// The free nodes of each size below `SIZED`, through `link`, the last one freed first: `Tex::free_node`.
        pub sized: A<i32, SIZED_LISTS>,
    }
}

/// A node of fewer words than this goes on a list of its size when it is freed, and comes off it when one of that size is wanted.  Every node of a list but a box is one: glue, kerns and
/// penalties are 4 words, a condition 2, a box 9.
pub const SIZED: i32 = 16;
const SIZED_LISTS: usize = SIZED as usize;

impl Tex {
    /// §138
    pub fn get_avail(&mut self) -> i32 {
        let mut p = self.avail;
        if p != NULL {
            self.avail = self.link(self.avail);
        } else if self.mem_end < MEM_MAX {
            self.mem_end += 1;
            p = self.mem_end;
        } else if self.v_webmem.fine != 0 {
            // `mem_end` is `mem_top`, which is `MEM_MAX` here, so every new cell comes from below `hi_mem_min`, and this is where `webmem.rs` sees one.
            p = self.web_cell();
        } else {
            self.hi_mem_min -= 1;
            p = self.hi_mem_min;
            if self.hi_mem_min < MEM_SPLIT {
                self.runaway();
                self.overflow(b"main memory size", self.main_memory_size());
            }
            if p & 0xFFFF == 0 {
                self.web_cells_grew();
            }
        }
        self.set_link(p, NULL);
        #[cfg(any(feature = "stale_audit", feature = "stale_marks"))]
        self.mem[p].set_lh(crate::raw::STALE);
        self.dyn_used += 1;
        p
    }

    /// §141
    /// One-word mem lists only (§764, §765, §1274); token lists use toks.rs's flush_list.
    pub fn mem_flush_list(&mut self, p: i32) {
        if p != NULL {
            let mem = &mut self.mem;
            let mut r = p;
            let mut q: i32;
            let mut count = 0;
            loop {
                q = r;
                r = mem[r].rh();
                count += 1;
                if r == NULL {
                    break;
                }
            }
            mem[q].set_rh(self.avail);
            self.avail = p;
            self.dyn_used -= count;
        }
    }

    /// §143.  Inlineable so constant-size callers fold directly to the `sized[s]` pop; the ring search stays out of line.
    #[inline]
    pub fn get_node(&mut self, s: i32) -> i32 {
        self.get_node_leaf(s)
    }

    /// §143 fast path: pop a node of size `s` from `v_mem.sized[s]` when available, otherwise fall back out of line to `ring_node_leaf`.
    #[inline(always)]
    pub fn get_node_leaf(&mut self, s: i32) -> i32 {
        // A node of this size that was freed, if there is one: the last freed, which is the one most likely still in the cache.  This is not §143, which takes the node from the ring
        // wherever it is: where a node lies is then another place than pdfTeX's, which shows in how far `lo_mem_max` grows and in what a read of a word that nothing set finds.
        if (s as u32) < SIZED as u32 {
            let p = self.v_mem.sized[s];
            if p != NULL {
                self.v_mem.sized[s] = self.mem[p].rh();
                return self.get_node_found(p, s);
            }
        }
        self.ring_node_leaf(s)
    }

    /// §145 for the first node of the search, `rover`, and §146 from its top.  Out of line so callers of `get_node_leaf` keep only the `sized[s]` pop in their hot path.
    #[inline(never)]
    fn ring_node_leaf(&mut self, s: i32) -> i32 {
        // §145 Try to allocate within node p and its physical successors, for p = rover
        let p = self.rover;
        debug_assert!(self.node_size(p) > 0, "§145 would merge forever after a free node of size 0");
        let mem = &mut self.mem;
        let mut q = p + mem[p].lh();
        loop {
            let w0 = mem[q];
            if w0.rh() != EMPTY_FLAG {
                break;
            }
            let w1 = mem[q + 1];
            let t = w1.rh();
            let l = w1.lh();
            mem[t + 1].set_lh(l);
            mem[l + 1].set_rh(t);
            q += w0.lh();
        }
        let r = q - s;
        if r > p + 1 {
            // §146 Allocate from the top of node p and goto found
            mem[p].set_lh(r - p);
            return self.get_node_found(r, s);
        }
        self.get_node_rest(s, p, q)
    }

    /// §143 from where `get_node_leaf` stops: node `p`, which is `rover`, is merged with its free successors up to `q`, and too
    /// small for §146.  The rest of §145 for it, §147, comes first, then §145 for the other nodes of the ring, and §144's growth
    /// and its restart, as in §143.
    #[inline(never)]
    fn get_node_rest(&mut self, s: i32, p: i32, q: i32) -> i32 {
        let mut p = p;
        let mut q = q;
        let mut r = q - s;
        let mut t: i32;
        'found: {
            if r == p && self.rlink(p) != p {
                // §147 Allocate entire node p and goto found
                self.rover = self.rlink(p);
                t = self.llink(p);
                self.set_llink(self.rover, t);
                self.set_rlink(t, self.rover);
                break 'found;
            }
            self.set_node_size(p, q - p);
            p = self.rlink(p);
            // Whether §145 is to try node p: not when the search is back at `rover` already, and always after a restart, since
            // §143's loop is a `repeat`.
            let mut more = p != self.rover;
            loop {
                if more {
                    loop {
                        // §145 Try to allocate within node p and its physical successors, and goto found if allocation was possible
                        q = p + self.node_size(p);
                        while self.is_empty(q) {
                            t = self.rlink(q);
                            if q == self.rover {
                                self.rover = t;
                            }
                            self.set_llink(t, self.llink(q));
                            self.set_rlink(self.llink(q), t);
                            q += self.node_size(q);
                        }
                        r = q - s;
                        if r > p + 1 {
                            // §146 Allocate from the top of node p and goto found
                            self.set_node_size(p, r - p);
                            self.rover = p;
                            break 'found;
                        }
                        if r == p && self.rlink(p) != p {
                            // §147 Allocate entire node p and goto found
                            self.rover = self.rlink(p);
                            t = self.llink(p);
                            self.set_llink(self.rover, t);
                            self.set_rlink(t, self.rover);
                            break 'found;
                        }
                        self.set_node_size(p, q - p);
                        p = self.rlink(p);
                        if p == self.rover {
                            break;
                        }
                    }
                }
                // No node of the ring will do.  What lies on the lists by size may, once it is in the ring and put together.
                if self.sized_to_ring() {
                    p = self.rover;
                    more = true;
                    continue;
                }
                if s == 0o10000000000 {
                    return MAX_HALFWORD;
                }
                // hi_mem_min: where `webmem.rs` says the oracle's would be, as this `mem` has no token lists in it.
                let hi = if self.lo_mem_max >= self.v_webmem.lo_watch { self.web_hi() } else { MEM_SPLIT };
                if self.lo_mem_max + 2 < hi && self.lo_mem_max + 2 <= MEM_BOT + MAX_HALFWORD {
                    // §144 Grow more variable-size memory and goto restart
                    if hi - self.lo_mem_max >= 1998 {
                        t = self.lo_mem_max + 1000;
                    } else {
                        t = self.lo_mem_max + 1 + (hi - self.lo_mem_max) / 2;
                    }
                    p = self.llink(self.rover);
                    q = self.lo_mem_max;
                    self.set_rlink(p, q);
                    self.set_llink(self.rover, q);
                    if t > MEM_BOT + MAX_HALFWORD {
                        t = MEM_BOT + MAX_HALFWORD;
                    }
                    self.set_rlink(q, self.rover);
                    self.set_llink(q, p);
                    self.set_link(q, EMPTY_FLAG);
                    self.set_node_size(q, t - self.lo_mem_max);
                    self.lo_mem_max = t;
                    self.set_link(self.lo_mem_max, NULL);
                    self.set_info(self.lo_mem_max, NULL);
                    self.rover = q;
                    if self.v_webmem.fine != 0 {
                        self.web_lo_grew();
                    }
                    // restart:
                    p = self.rover;
                    more = true;
                    continue;
                }
                self.overflow(b"main memory size", self.main_memory_size());
            }
        }
        self.get_node_found(r, s)
    }

    /// §143's `found`.
    #[inline(always)]
    fn get_node_found(&mut self, r: i32, s: i32) -> i32 {
        let mem = &mut self.mem;
        mem[r].set_rh(NULL);
        self.var_used += s;
        // Under `stale_marks` every half of a new node that `get_node` does not set holds the mark, by which `checkpoint/pages/iso.rs` tells a half that nothing has set since.
        #[cfg(feature = "stale_marks")]
        {
            mem[r].set_lh(crate::raw::STALE);
            for k in 1..s.min(1 << 16) {
                mem[r + k] = Word::hh(crate::raw::STALE, crate::raw::STALE);
            }
        }
        // §1907 Initialize bigger nodes with SyncTeX information
        if s >= MEDIUM_NODE_SIZE {
            let st = r + s - SYNCTEX_FIELD_SIZE;
            mem[st].set_int(self.cur_input.synctex_tag_field);
            mem[st + 1].set_int(self.line);
        }
        r
    }

    /// §148 fast path for callers with a constant size below `SIZED`.
    #[inline(always)]
    pub(crate) fn free_node_leaf(&mut self, p: i32, s: i32) {
        debug_assert!((s as u32) < SIZED as u32);
        self.var_used -= s;
        // Its `link` is no `empty_flag`, so §145's walk over the free nodes after one of the ring stops at it as at a node in use.
        self.mem[p].set_rh(self.v_mem.sized[s]);
        self.v_mem.sized[s] = p;
    }

    /// §148
    #[inline]
    pub fn free_node(&mut self, p: i32, s: i32) {
        if (s as u32) < SIZED as u32 {
            self.free_node_leaf(p, s);
            return;
        }
        self.var_used -= s;
        self.free_to_ring(p, s);
    }

    /// §148 itself, but for `var_used`.
    #[cold]
    #[inline(never)]
    fn free_to_ring(&mut self, p: i32, s: i32) {
        self.set_node_size(p, s);
        self.set_link(p, EMPTY_FLAG);
        let q = self.llink(self.rover);
        self.set_llink(p, q);
        self.set_rlink(p, self.rover);
        self.set_llink(self.rover, p);
        self.set_rlink(q, p);
    }

    /// Every node on a list of its size goes to the ring, where §145 can put it together with its neighbours: before memory grows, and before a format is dumped.  True if there was one.
    pub fn sized_to_ring(&mut self) -> bool {
        let mut any = false;
        for s in 1..SIZED {
            let mut p = core::mem::replace(&mut self.v_mem.sized[s], NULL);
            while p != NULL {
                let next = self.link(p);
                self.free_to_ring(p, s);
                any = true;
                p = next;
            }
        }
        any
    }

    /// §149
    pub fn sort_avail(&mut self) {
        let mut q: i32;
        let mut r: i32;
        let _ = self.get_node(0o10000000000); // merge adjacent free areas
        let mut p = self.rlink(self.rover);
        self.set_rlink(self.rover, MAX_HALFWORD);
        let old_rover = self.rover;
        while p != old_rover {
            // §150 Sort p into the list starting at rover and advance p to rlink(p)
            if p < self.rover {
                q = p;
                p = self.rlink(q);
                self.set_rlink(q, self.rover);
                self.rover = q;
            } else {
                q = self.rover;
                while self.rlink(q) < p {
                    q = self.rlink(q);
                }
                r = self.rlink(p);
                self.set_rlink(p, self.rlink(q));
                self.set_rlink(q, p);
                p = r;
            }
        }
        p = self.rover;
        while self.rlink(p) != MAX_HALFWORD {
            self.set_llink(self.rlink(p), p);
            p = self.rlink(p);
        }
        self.set_rlink(p, self.rover);
        self.set_llink(self.rover, p);
    }
}
