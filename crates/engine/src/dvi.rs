//! §610-671 Parts 31-32: device-independent file format, shipping pages out.
#![forbid(unsafe_code)]
#![deny(unreachable_patterns, unused_variables)]
#![allow(non_snake_case, unused_mut, unused_imports)]

use crate::access::*;
use crate::consts::*;
use crate::host::*;
use crate::raw::*;
use crate::state::*;

impl Tex {
    /// §625
    pub fn dvi_swap(&mut self) {
        if self.dvi_ptr > 0x7FFFFFFF - self.dvi_offset { self.cur_s = -2; self.fatal_error(b"dvi length exceeds \"7FFFFFFF"); }
        if self.dvi_limit == self.dvi_buf_size {
            self.write_dvi(0, self.half_buf - 1);
            self.dvi_limit = self.half_buf; self.dvi_offset += self.dvi_buf_size; self.dvi_ptr = 0;
        } else {
            self.write_dvi(self.half_buf, self.dvi_buf_size - 1);
            self.dvi_limit = self.dvi_buf_size;
        }
        self.dvi_gone += self.half_buf;
    }

    /// §627
    pub fn dvi_four(&mut self, mut x: i32) {
        if x >= 0 { self.dvi_out(x / 0o100000000); }
        else { x += 0o10000000000; x += 0o10000000000; self.dvi_out((x / 0o100000000) + 128); }
        x %= 0o100000000; self.dvi_out(x / 0o200000);
        x %= 0o200000; self.dvi_out(x / 0o400); self.dvi_out(x % 0o400);
    }

    /// §628
    pub fn dvi_pop(&mut self, l: i32) {
        if l == self.dvi_offset + self.dvi_ptr && self.dvi_ptr > 0 { self.dvi_ptr -= 1; } else { self.dvi_out(POP); }
    }

    /// §629
    pub fn dvi_font_def(&mut self, f: i32) {
        if f <= 256 + FONT_BASE { self.dvi_out(FNT_DEF1); self.dvi_out(f - FONT_BASE - 1); }
        else { self.dvi_out(FNT_DEF1 + 1); self.dvi_out((f - FONT_BASE - 1) / 0o400); self.dvi_out((f - FONT_BASE - 1) % 0o400); }
        let c = self.font_check[f];
        for b in [c.b0, c.b1, c.b2, c.b3] { self.dvi_out(b); }
        self.dvi_four(self.font_size[f]); self.dvi_four(self.font_dsize[f]);
        self.dvi_out(self.length(self.font_area[f])); self.dvi_out(self.length(self.font_name[f]));
        for k in self.str_start[self.font_area[f]]..self.str_start[self.font_area[f] + 1] { self.dvi_out(self.str_pool.at(k)); }
        for k in self.str_start[self.font_name[f]]..self.str_start[self.font_name[f] + 1] { self.dvi_out(self.str_pool.at(k)); }
    }

    fn dvi_patch_move(&mut self, p: i32, delta: i32, state: i32) {
        let mut k = self.location(p) - self.dvi_offset;
        if k < 0 { k += self.dvi_buf_size; }
        self.dvi_buf.put(k, self.dvi_buf.at(k) + delta);
        self.set_info(p, state);
    }

    /// §634
    pub fn movement(&mut self, mut w: i32, o: i32) {
        let q = self.get_node(MOVEMENT_NODE_SIZE);
        self.set_width(q, w); self.set_location(q, self.dvi_offset + self.dvi_ptr);
        if o == DOWN1 { self.set_link(q, self.down_ptr); self.down_ptr = q; }
        else { self.set_link(q, self.right_ptr); self.right_ptr = q; }
        let (mut p, mut mstate, mut found) = (self.link(q), NONE_SEEN, false);
        'look: while p != NULL {
            if self.width(p) == w {
                match (mstate, self.info(p)) {
                    (NONE_SEEN, YZ_OK) | (NONE_SEEN, Y_OK) | (Z_SEEN, YZ_OK) | (Z_SEEN, Y_OK) => {
                        if self.location(p) < self.dvi_gone { break 'look; }
                        self.dvi_patch_move(p, Y1 - DOWN1, Y_HERE); found = true; break 'look;
                    }
                    (NONE_SEEN, Z_OK) | (Y_SEEN, YZ_OK) | (Y_SEEN, Z_OK) => {
                        if self.location(p) < self.dvi_gone { break 'look; }
                        self.dvi_patch_move(p, Z1 - DOWN1, Z_HERE); found = true; break 'look;
                    }
                    (NONE_SEEN, Y_HERE) | (NONE_SEEN, Z_HERE) | (Y_SEEN, Z_HERE) | (Z_SEEN, Y_HERE) => { found = true; break 'look; }
                    _ => {}
                }
            } else {
                match (mstate, self.info(p)) {
                    (NONE_SEEN, Y_HERE) => mstate = Y_SEEN,
                    (NONE_SEEN, Z_HERE) => mstate = Z_SEEN,
                    (Y_SEEN, Z_HERE) | (Z_SEEN, Y_HERE) => break 'look,
                    _ => {}
                }
            }
            p = self.link(p);
        }
        if !found {
            self.set_info(q, YZ_OK);
            let abs_w = self.held((w as i64).abs());
            if abs_w >= 0o40000000 { self.dvi_out(o + 3); self.dvi_four(w); return; }
            if abs_w >= 0o100000 {
                self.dvi_out(o + 2); if w < 0 { w += 0o100000000; }
                self.dvi_out(w / 0o200000); w %= 0o200000; self.dvi_out(w / 0o400);
            } else if abs_w >= 0o200 {
                self.dvi_out(o + 1); if w < 0 { w += 0o200000; } self.dvi_out(w / 0o400);
            } else {
                self.dvi_out(o); if w < 0 { w += 0o400; }
            }
            self.dvi_out(w % 0o400);
            return;
        }
        let mut q = q;
        self.set_info(q, self.info(p));
        let (is_y, op, ok_other, ok_same) = if self.info(q) == Y_HERE { (true, Y0, Z_OK, Y_OK) } else { (false, Z0, Y_OK, Z_OK) };
        let _ = is_y;
        self.dvi_out(o + op - DOWN1);
        while self.link(q) != p {
            q = self.link(q);
            let info = self.info(q);
            if info == YZ_OK { self.set_info(q, ok_other); } else if info == ok_same { self.set_info(q, D_FIXED); }
        }
    }

    /// §642
    pub fn prune_movements(&mut self, l: i32) {
        while self.down_ptr != NULL && self.location(self.down_ptr) >= l {
            let p = self.down_ptr; self.down_ptr = self.link(p); self.free_node(p, MOVEMENT_NODE_SIZE);
        }
        while self.right_ptr != NULL && self.location(self.right_ptr) >= l {
            let p = self.right_ptr; self.right_ptr = self.link(p); self.free_node(p, MOVEMENT_NODE_SIZE);
        }
    }

    fn dvi_out_box(&mut self, p: i32) {
        if self.ty(p) == VLIST_NODE { self.vlist_out(); } else { self.hlist_out(); }
    }

    fn dvi_leader_pos(&mut self, subtype: i32, mut cur: i32, origin: i32, span: i32, unit: i32) -> (i32, i32) {
        let mut lx = 0;
        if subtype == A_LEADERS {
            let save = cur;
            cur = origin.wrapping_add(unit.wrapping_mul(cur.wrapping_sub(origin) / unit));
            if cur < save { cur = cur.wrapping_add(unit); }
        } else {
            (self.lq, self.lr) = (span / unit, span % unit);
            if subtype == C_LEADERS { cur = cur.wrapping_add(self.lr / 2); }
            else { lx = self.lr / (self.lq + 1); cur = cur.wrapping_add(self.lr.wrapping_sub(self.lq.wrapping_sub(1).wrapping_mul(lx)) / 2); }
        }
        (cur, lx)
    }

    /// §647
    pub fn hlist_out(&mut self) {
        let (mut cur_g, mut cur_glue, this_box) = (0, 0.0f64, self.temp_ptr);
        let (g_order, g_sign, mut p) = (self.glue_order(this_box), self.glue_sign(this_box), self.list_ptr(this_box));
        self.cur_s += 1;
        if self.cur_s > 0 { self.dvi_out(PUSH); }
        if self.cur_s > self.max_push { self.max_push = self.cur_s; }
        let (save_loc, base_line, mut prev_p) = (self.dvi_offset + self.dvi_ptr, self.cur_v, this_box + LIST_OFFSET);
        if self.eTeX_ex() {
            self.put_LR(BEFORE);
            if self.box_lr(this_box) == DLIST {
                if self.cur_dir == RIGHT_TO_LEFT { self.cur_dir = LEFT_TO_RIGHT; self.cur_h = self.cur_h.wrapping_sub(self.width(this_box)); }
                else { self.set_box_lr(this_box, 0); }
            }
            if self.cur_dir == RIGHT_TO_LEFT && self.box_lr(this_box) != REVERSED {
                let save_h = self.cur_h;
                self.temp_ptr = p; p = self.new_kern(0);
                self.set_sync_tag(p + MEDIUM_NODE_SIZE, 0); self.set_link(prev_p, p);
                self.cur_h = 0;
                let rv = self.reverse(this_box, NULL, &mut cur_g, &mut cur_glue);
                self.set_link(p, rv); self.set_width(p, self.cur_h.wrapping_neg());
                self.cur_h = save_h; self.set_box_lr(this_box, REVERSED);
            }
        }
        let mut left_edge = self.cur_h;
        self.synctex_hlist(this_box);
        while p != NULL {
            'reswitch: loop {
                if self.is_char_node(p) {
                    self.synch_h(); self.synch_v();
                    loop {
                        (self.f, self.c) = (self.font(p), self.character(p));
                        let (f, c) = (self.f, self.c);
                        if f != self.dvi_f {
                            if !self.font_used[f] { self.dvi_font_def(f); self.font_used[f] = true; }
                            if f <= 64 + FONT_BASE { self.dvi_out(f - FONT_BASE - 1 + FNT_NUM_0); }
                            else if f <= 256 + FONT_BASE { self.dvi_out(FNT1); self.dvi_out(f - FONT_BASE - 1); }
                            else { self.dvi_out(FNT1 + 1); self.dvi_out((f - FONT_BASE - 1) / 0o400); self.dvi_out((f - FONT_BASE - 1) % 0o400); }
                            self.dvi_f = f;
                        }
                        if self.font_ec[f] >= c && self.font_bc[f] <= c && self.char_exists(self.orig_char_info(f, c)) {
                            if c >= 128 { self.dvi_out(SET1); }
                            self.dvi_out(c);
                            self.cur_h = self.cur_h.wrapping_add(self.char_width(f, self.orig_char_info(f, c)));
                        }
                        prev_p = self.link(prev_p); p = self.link(p);
                        if !self.is_char_node(p) { break; }
                    }
                    self.synctex_current(); self.dvi_h = self.cur_h;
                } else {
                    'next_p: {
                        'move_past: {
                            'fin_rule: {
                                match self.ty(p) {
                                    HLIST_NODE | VLIST_NODE => {
                                        if self.list_ptr(p) == NULL {
                                            if self.ty(p) == VLIST_NODE { self.synctex_void_vlist(p, this_box); } else { self.synctex_void_hlist(p, this_box); }
                                            self.cur_h = self.cur_h.wrapping_add(self.width(p));
                                        } else {
                                            let (save_h, save_v, edge) = (self.dvi_h, self.dvi_v, self.cur_h.wrapping_add(self.width(p)));
                                            self.cur_v = base_line.wrapping_add(self.shift_amount(p));
                                            self.temp_ptr = p;
                                            if self.cur_dir == RIGHT_TO_LEFT { self.cur_h = edge; }
                                            self.dvi_out_box(p);
                                            (self.dvi_h, self.dvi_v, self.cur_h, self.cur_v) = (save_h, save_v, edge, base_line);
                                        }
                                    }
                                    RULE_NODE => { (self.rule_ht, self.rule_dp, self.rule_wd) = (self.height(p), self.depth(p), self.width(p)); break 'fin_rule; }
                                    WHATSIT_NODE => self.out_what(p),
                                    GLUE_NODE => {
                                        self.round_glue(p, this_box, g_sign, g_order, &mut cur_g, &mut cur_glue);
                                        if self.eTeX_ex() {
                                            let g = self.g;
                                            if (g_sign == STRETCHING && self.stretch_order(g) == g_order) || (g_sign == SHRINKING && self.shrink_order(g) == g_order) {
                                                self.fast_delete_glue_ref(g);
                                                if self.subtype(p) < A_LEADERS {
                                                    self.set_ty(p, KERN_NODE); self.set_width(p, self.rule_wd);
                                                } else {
                                                    let g = self.get_node(GLUE_SPEC_SIZE); self.g = g;
                                                    self.set_stretch_order(g, FILLL + 1); self.set_shrink_order(g, FILLL + 1);
                                                    self.set_width(g, self.rule_wd); self.set_stretch(g, 0); self.set_shrink(g, 0);
                                                    self.set_glue_ptr(p, g);
                                                }
                                            }
                                        }
                                        if self.subtype(p) >= A_LEADERS {
                                            let leader_box = self.leader_ptr(p);
                                            if self.ty(leader_box) == RULE_NODE {
                                                (self.rule_ht, self.rule_dp) = (self.height(leader_box), self.depth(leader_box));
                                                break 'fin_rule;
                                            }
                                            let leader_wd = self.width(leader_box);
                                            if leader_wd > 0 && self.rule_wd > 0 {
                                                self.rule_wd = self.rule_wd.wrapping_add(10);
                                                if self.cur_dir == RIGHT_TO_LEFT { self.cur_h = self.cur_h.wrapping_sub(10); }
                                                let edge = self.cur_h.wrapping_add(self.rule_wd);
                                                let (nh, lx) = self.dvi_leader_pos(self.subtype(p), self.cur_h, left_edge, self.rule_wd, leader_wd);
                                                self.cur_h = nh;
                                                while self.cur_h.wrapping_add(leader_wd) <= edge {
                                                    self.cur_v = base_line.wrapping_add(self.shift_amount(leader_box));
                                                    self.synch_v(); let save_v = self.dvi_v;
                                                    self.synch_h(); let save_h = self.dvi_h;
                                                    self.temp_ptr = leader_box;
                                                    if self.cur_dir == RIGHT_TO_LEFT { self.cur_h = self.cur_h.wrapping_add(leader_wd); }
                                                    let outer = self.doing_leaders; self.doing_leaders = true;
                                                    self.dvi_out_box(leader_box);
                                                    self.doing_leaders = outer;
                                                    (self.dvi_v, self.dvi_h, self.cur_v) = (save_v, save_h, base_line);
                                                    self.cur_h = save_h.wrapping_add(leader_wd).wrapping_add(lx);
                                                }
                                                self.cur_h = if self.cur_dir == RIGHT_TO_LEFT { edge } else { edge.wrapping_sub(10) };
                                                break 'next_p;
                                            }
                                        }
                                        break 'move_past;
                                    }
                                    MARGIN_KERN_NODE => self.cur_h = self.cur_h.wrapping_add(self.width(p)),
                                    KERN_NODE => { self.synctex_kern(p, this_box); self.cur_h = self.cur_h.wrapping_add(self.width(p)); }
                                    MATH_NODE => {
                                        self.synctex_math(p, this_box);
                                        if self.eTeX_ex() {
                                            if self.end_LR(p) {
                                                if self.info(self.LR_ptr) == self.end_LR_type(p) { self.pop_LR(); }
                                                else if self.subtype(p) > L_CODE { self.LR_problems += 1; }
                                            } else {
                                                self.push_LR(p);
                                                if self.LR_dir(p) != self.cur_dir {
                                                    let save_h = self.cur_h;
                                                    (self.temp_ptr, self.rule_wd) = (self.link(p), self.width(p));
                                                    self.free_node(p, MEDIUM_NODE_SIZE);
                                                    self.cur_dir = self.reflected();
                                                    p = self.new_edge(self.cur_dir, self.rule_wd);
                                                    self.set_link(prev_p, p);
                                                    self.cur_h = self.cur_h.wrapping_sub(left_edge).wrapping_add(self.rule_wd);
                                                    let e = self.new_edge(self.reflected(), 0);
                                                    let rv = self.reverse(this_box, e, &mut cur_g, &mut cur_glue);
                                                    self.set_link(p, rv); self.set_edge_dist(p, self.cur_h);
                                                    self.cur_dir = self.reflected(); self.cur_h = save_h;
                                                    continue 'reswitch;
                                                }
                                            }
                                            self.set_ty(p, KERN_NODE);
                                        }
                                        self.cur_h = self.cur_h.wrapping_add(self.width(p));
                                    }
                                    LIGATURE_NODE => {
                                        self.mem[LIG_TRICK] = self.mem[self.lig_char(p)];
                                        self.set_link(LIG_TRICK, self.link(p)); p = LIG_TRICK; continue 'reswitch;
                                    }
                                    EDGE_NODE => {
                                        self.cur_h = self.cur_h.wrapping_add(self.width(p));
                                        left_edge = self.cur_h.wrapping_add(self.edge_dist(p));
                                        self.cur_dir = self.subtype(p);
                                    }
                                    _ => {}
                                }
                                break 'next_p;
                            }
                            if self.is_running(self.rule_ht) { self.rule_ht = self.height(this_box); }
                            if self.is_running(self.rule_dp) { self.rule_dp = self.depth(this_box); }
                            self.rule_ht = self.rule_ht.wrapping_add(self.rule_dp);
                            if self.rule_ht > 0 && self.rule_wd > 0 {
                                self.synch_h(); self.cur_v = base_line.wrapping_add(self.rule_dp); self.synch_v();
                                self.dvi_out(SET_RULE); self.dvi_four(self.rule_ht); self.dvi_four(self.rule_wd);
                                self.cur_v = base_line; self.dvi_h = self.dvi_h.wrapping_add(self.rule_wd);
                            }
                        }
                        self.cur_h = self.cur_h.wrapping_add(self.rule_wd);
                        self.synctex_horizontal_rule_or_glue(p, this_box);
                    }
                    prev_p = p; p = self.link(p);
                }
                break;
            }
        }
        self.synctex_tsilh(this_box);
        if self.eTeX_ex() {
            while self.info(self.LR_ptr) != BEFORE {
                if self.info(self.LR_ptr) > L_CODE { self.LR_problems += 10000; }
                self.pop_LR();
            }
            self.pop_LR();
            if self.box_lr(this_box) == DLIST { self.cur_dir = RIGHT_TO_LEFT; }
        }
        self.prune_movements(save_loc);
        if self.cur_s > 0 { self.dvi_pop(save_loc); }
        self.cur_s -= 1;
    }

    /// §657
    pub fn vlist_out(&mut self) {
        let (mut cur_g, mut cur_glue, this_box) = (0, 0.0f64, self.temp_ptr);
        let (g_order, g_sign, mut p) = (self.glue_order(this_box), self.glue_sign(this_box), self.list_ptr(this_box));
        self.cur_s += 1;
        if self.cur_s > 0 { self.dvi_out(PUSH); }
        if self.cur_s > self.max_push { self.max_push = self.cur_s; }
        let (save_loc, left_edge) = (self.dvi_offset + self.dvi_ptr, self.cur_h);
        self.synctex_vlist(this_box);
        self.cur_v = self.cur_v.wrapping_sub(self.height(this_box));
        let top_edge = self.cur_v;
        while p != NULL {
            if self.is_char_node(p) { self.confusion(b"vlistout"); }
            'next_p: {
                'move_past: {
                    'fin_rule: {
                        match self.ty(p) {
                            HLIST_NODE | VLIST_NODE => {
                                self.cur_v = self.cur_v.wrapping_add(self.height(p));
                                if self.list_ptr(p) == NULL {
                                    if self.ty(p) == VLIST_NODE { self.synctex_void_vlist(p, this_box); } else { self.synctex_void_hlist(p, this_box); }
                                    self.cur_v = self.cur_v.wrapping_add(self.depth(p));
                                } else {
                                    self.synch_v();
                                    let (save_h, save_v) = (self.dvi_h, self.dvi_v);
                                    self.cur_h = if self.cur_dir == RIGHT_TO_LEFT { left_edge.wrapping_sub(self.shift_amount(p)) } else { left_edge.wrapping_add(self.shift_amount(p)) };
                                    self.temp_ptr = p; self.dvi_out_box(p);
                                    (self.dvi_h, self.dvi_v, self.cur_v, self.cur_h) = (save_h, save_v, save_v.wrapping_add(self.depth(p)), left_edge);
                                }
                            }
                            RULE_NODE => { (self.rule_ht, self.rule_dp, self.rule_wd) = (self.height(p), self.depth(p), self.width(p)); break 'fin_rule; }
                            WHATSIT_NODE => self.out_what(p),
                            GLUE_NODE => {
                                let g = self.glue_ptr(p); self.g = g;
                                self.rule_ht = self.width(g).wrapping_sub(cur_g);
                                if g_sign == STRETCHING && self.stretch_order(g) == g_order {
                                    cur_glue += self.stretch(g) as f64; cur_g = round(vet_glue(self.glue_set(this_box) * cur_glue));
                                } else if g_sign == SHRINKING && self.shrink_order(g) == g_order {
                                    cur_glue -= self.shrink(g) as f64; cur_g = round(vet_glue(self.glue_set(this_box) * cur_glue));
                                }
                                self.rule_ht = self.rule_ht.wrapping_add(cur_g);
                                if self.subtype(p) >= A_LEADERS {
                                    let leader_box = self.leader_ptr(p);
                                    if self.ty(leader_box) == RULE_NODE { (self.rule_wd, self.rule_dp) = (self.width(leader_box), 0); break 'fin_rule; }
                                    let leader_ht = self.height(leader_box) + self.depth(leader_box);
                                    if leader_ht > 0 && self.rule_ht > 0 {
                                        self.rule_ht = self.rule_ht.wrapping_add(10);
                                        let edge = self.cur_v.wrapping_add(self.rule_ht);
                                        let (nv, lx) = self.dvi_leader_pos(self.subtype(p), self.cur_v, top_edge, self.rule_ht, leader_ht);
                                        self.cur_v = nv;
                                        while self.cur_v.wrapping_add(leader_ht) <= edge {
                                            self.cur_h = if self.cur_dir == RIGHT_TO_LEFT { left_edge.wrapping_sub(self.shift_amount(leader_box)) } else { left_edge.wrapping_add(self.shift_amount(leader_box)) };
                                            self.synch_h(); let save_h = self.dvi_h;
                                            self.cur_v = self.cur_v.wrapping_add(self.height(leader_box));
                                            self.synch_v(); let save_v = self.dvi_v;
                                            self.temp_ptr = leader_box;
                                            let outer = self.doing_leaders; self.doing_leaders = true;
                                            self.dvi_out_box(leader_box);
                                            self.doing_leaders = outer;
                                            (self.dvi_v, self.dvi_h, self.cur_h) = (save_v, save_h, left_edge);
                                            self.cur_v = save_v.wrapping_sub(self.height(leader_box)).wrapping_add(leader_ht).wrapping_add(lx);
                                        }
                                        self.cur_v = edge.wrapping_sub(10);
                                        break 'next_p;
                                    }
                                }
                                break 'move_past;
                            }
                            KERN_NODE => self.cur_v = self.cur_v.wrapping_add(self.width(p)),
                            _ => {}
                        }
                        break 'next_p;
                    }
                    if self.is_running(self.rule_wd) { self.rule_wd = self.width(this_box); }
                    self.rule_ht = self.rule_ht.wrapping_add(self.rule_dp);
                    self.cur_v = self.cur_v.wrapping_add(self.rule_ht);
                    if self.rule_ht > 0 && self.rule_wd > 0 {
                        if self.cur_dir == RIGHT_TO_LEFT { self.cur_h = self.cur_h.wrapping_sub(self.rule_wd); }
                        self.synch_h(); self.synch_v();
                        self.dvi_out(PUT_RULE); self.dvi_four(self.rule_ht); self.dvi_four(self.rule_wd);
                        self.cur_h = left_edge;
                    }
                    break 'next_p;
                }
                self.cur_v = self.cur_v.wrapping_add(self.rule_ht);
            }
            p = self.link(p);
        }
        self.synctex_tsilv(this_box);
        self.prune_movements(save_loc);
        if self.cur_s > 0 { self.dvi_pop(save_loc); }
        self.cur_s -= 1;
    }

    /// §666
    pub fn dvi_ship_out(&mut self, p: i32) {
        self.synctex_sheet(self.mag());
        if self.tracing_output() > 0 { self.print_nl_s(b""); self.print_ln(); self.print_s(b"Completed box being shipped out"); }
        if self.term_offset > self.max_print_line - 9 { self.print_ln(); }
        else if self.term_offset > 0 || self.file_offset > 0 { self.print_char(b' ' as i32); }
        self.print_char(b'[' as i32);
        let mut j = 9;
        while self.count(j) == 0 && j > 0 { j -= 1; }
        for k in 0..=j { self.print_int(self.count(k)); if k < j { self.print_char(b'.' as i32); } }
        self.update_terminal();
        if self.tracing_output() > 0 { self.print_char(b']' as i32); self.begin_diagnostic(); self.show_box(p); self.end_diagnostic(true); }
        'done: {
            let total_v = self.held(self.height(p) as i64 + self.depth(p) as i64 + self.v_offset() as i64);
            let total_h = self.held(self.width(p) as i64 + self.h_offset() as i64);
            if self.height(p) > MAX_DIMEN || self.depth(p) > MAX_DIMEN || total_v > MAX_DIMEN as i64 || total_h > MAX_DIMEN as i64 {
                self.print_err_s(b"Huge page cannot be shipped out");
                self.help(&[
                    b"The page just created is more than 18 feet tall or",
                    b"more than 18 feet wide, so I suspect something went wrong.",
                ]);
                self.error();
                if self.tracing_output() <= 0 {
                    self.begin_diagnostic(); self.print_nl_s(b"The following box has been deleted:"); self.show_box(p); self.end_diagnostic(true);
                }
                break 'done;
            }
            if total_v > self.max_v as i64 { self.max_v = wrap32(total_v); }
            if total_h > self.max_h as i64 { self.max_h = wrap32(total_h); }
            (self.dvi_h, self.dvi_v, self.cur_h, self.dvi_f, self.cur_h_offset, self.cur_v_offset) =
                (0, 0, self.h_offset(), NULL_FONT, self.h_offset(), self.v_offset());
            self.cur_page_width = if self.pdf_page_width() != 0 { self.pdf_page_width() }
                else { wrap32(self.width(p) as i64 + 2 * self.cur_h_offset as i64 + 2 * 4736286) };
            self.cur_page_height = if self.pdf_page_height() != 0 { self.pdf_page_height() }
                else { wrap32(self.height(p) as i64 + self.depth(p) as i64 + 2 * self.cur_v_offset as i64 + 2 * 4736286) };
            self.ensure_dvi_open();
            if self.total_pages == 0 {
                self.dvi_out(PRE); self.dvi_out(ID_BYTE); self.dvi_four(25400000); self.dvi_four(473628672);
                self.prepare_mag(); self.dvi_four(self.mag());
                if let Some(comment) = self.host.output_comment.take() {
                    self.l = comment.len() as i32; self.dvi_out(self.l);
                    for &b in &comment { self.dvi_out(b as i32); }
                    self.host.output_comment = Some(comment);
                } else {
                    let old_setting = self.selector; self.selector = NEW_STRING;
                    self.print_s(b" TeX output "); self.print_int(self.year()); self.print_char(b'.' as i32);
                    self.print_two(self.month()); self.print_char(b'.' as i32); self.print_two(self.day());
                    self.print_char(b':' as i32); self.print_two(self.time() / 60); self.print_two(self.time() % 60);
                    self.selector = old_setting;
                    self.dvi_out(self.cur_length());
                    for s in self.str_start[self.str_ptr]..self.pool_ptr { self.dvi_out(self.str_pool.at(s)); }
                    self.pool_ptr = self.str_start[self.str_ptr];
                }
            }
            let page_loc = self.dvi_offset + self.dvi_ptr;
            self.dvi_out(BOP);
            for k in 0..=9 { self.dvi_four(self.count(k)); }
            self.dvi_four(self.last_bop); self.last_bop = page_loc;
            self.cur_v = self.height(p).wrapping_add(self.v_offset());
            self.temp_ptr = p; self.dvi_out_box(p);
            self.dvi_out(EOP); self.total_pages += 1; self.cur_s = -1;
        }
        if self.eTeX_ex() {
            if self.LR_problems > 0 {
                self.print_ln(); self.print_nl_s(b"\\endL or \\endR problem (");
                self.print_int(self.LR_problems / 10000); self.print_s(b" missing, ");
                self.print_int(self.LR_problems % 10000); self.print_s(b" extra");
                self.LR_problems = 0; self.print_char(b')' as i32); self.print_ln();
            }
            if self.LR_ptr != NULL || self.cur_dir != LEFT_TO_RIGHT { self.confusion(b"LR3"); }
        }
        if self.tracing_output() <= 0 { self.print_char(b']' as i32); }
        self.dead_cycles = 0; self.update_terminal();
        if self.tracing_stats() > 1 {
            self.print_nl_s(b"Memory usage before: "); self.print_int(self.var_used); self.print_char(b'&' as i32);
            let d = self.web_dyn_used(); self.print_int(d); self.print_char(b';' as i32);
        }
        self.flush_node_list(p);
        if self.tracing_stats() > 1 {
            self.print_s(b" after: "); self.print_int(self.var_used); self.print_char(b'&' as i32);
            let d = self.web_dyn_used(); self.print_int(d); self.print_s(b"; still untouched: ");
            let u = self.web_untouched(); self.print_int(u); self.print_ln();
        }
        self.synctex_teehs();
    }

    pub fn write_dvi(&mut self, a: i32, b: i32) {
        let s = self.dvi_buf.range(a, b + 1);
        match &mut self.host.files[DVI_FILE as usize] {
            Slot::Out(o) => o.bytes(s),
            Slot::Pdf(p) => p.write(s),
            _ => {}
        }
    }
}
