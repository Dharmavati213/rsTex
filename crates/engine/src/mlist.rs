//! §875-943 Parts 35-36: subroutines for math mode, typesetting math formulas.
//! Uses 32-bit wrapping arithmetic matching pdfTeX (`var_delimiter`'s `w` is `i64` to guarantee termination).
#![forbid(unsafe_code)]
#![deny(unreachable_patterns, unused_variables)]
#![allow(non_snake_case, unused_mut, unused_imports)]

use crate::access::*;
use crate::consts::*;
use crate::host::*;
use crate::raw::*;
use crate::state::*;

#[inline(always)]
fn half32(x: i32) -> i32 {
    if x & 1 != 0 { x.wrapping_add(1) / 2 } else { x / 2 }
}

#[inline(always)]
fn abs_times_4_div_5(x: i32) -> i32 {
    (x.unsigned_abs().wrapping_mul(4) / 5) as i32
}

impl Tex {
    /// §875
    pub fn print_size(&mut self, s: i32) {
        self.print_esc_s(if s == TEXT_SIZE { b"textfont" } else if s == SCRIPT_SIZE { b"scriptfont" } else { b"scriptscriptfont" });
    }

    /// §879
    #[inline]
    fn mlist_set_cur_size_and_mu(&mut self) {
        self.cur_size = if self.cur_style < SCRIPT_STYLE { TEXT_SIZE } else { 16 * ((self.cur_style - TEXT_STYLE) / 2) };
        self.cur_mu = self.x_over_n(self.math_quad(self.cur_size), 18);
    }

    /// §880
    pub fn fraction_rule(&mut self, t: i32) -> i32 {
        let p = self.new_rule();
        self.set_height(p, t);
        self.set_depth(p, 0);
        p
    }

    /// §881
    pub fn overbar(&mut self, b: i32, k: i32, t: i32) -> i32 {
        let mut p = self.new_kern(k);
        self.set_link(p, b);
        let q = self.fraction_rule(t);
        self.set_link(q, p);
        p = self.new_kern(t);
        self.set_link(p, q);
        self.vpack_natural(p)
    }

    /// §882
    pub fn var_delimiter(&mut self, d: i32, s: i32, v: i32) -> i32 {
        let (mut f, mut c, mut w, mut q, mut large_attempt) = (NULL_FONT, 0, 0i64, FourQuarters::default(), false);
        let (mut z, mut x) = (self.small_fam(d), self.small_char(d));
        'found: loop {
            if z != 0 || x != MIN_QUARTERWORD {
                z = z + s + 16;
                loop {
                    z -= 16;
                    let g = self.fam_fnt(z);
                    if g != NULL_FONT {
                        let mut y = x;
                        if y >= self.font_bc[g] && y <= self.font_ec[g] {
                            loop {
                                q = self.orig_char_info(g, y);
                                if !self.char_exists(q) { break; }
                                if self.char_tag(q) == EXT_TAG { f = g; c = y; break 'found; }
                                let hd = self.height_depth(q);
                                let u = self.char_height(g, hd).wrapping_add(self.char_depth(g, hd));
                                if u as i64 > w {
                                    f = g; c = y; w = u as i64;
                                    if u >= v { break 'found; }
                                }
                                if self.char_tag(q) != LIST_TAG { break; }
                                y = self.rem_byte(q);
                            }
                        }
                    }
                    if z < 16 { break; }
                }
            }
            if large_attempt { break 'found; }
            large_attempt = true;
            z = self.large_fam(d);
            x = self.large_char(d);
        }
        let b = if f != NULL_FONT {
            if self.char_tag(q) == EXT_TAG {
                let b = self.new_null_box();
                self.set_ty(b, VLIST_NODE);
                let r = self.font_info[self.exten_base[f] + self.rem_byte(q)].qqqq();
                c = self.ext_rep(r);
                let u = self.height_plus_depth(f, c) as i64;
                w = 0;
                q = self.char_info(f, c);
                self.set_width(b, self.char_width(f, q).wrapping_add(self.char_italic(f, q)));
                for part in [self.ext_bot(r), self.ext_mid(r), self.ext_top(r)] {
                    if part != MIN_QUARTERWORD { w += self.height_plus_depth(f, part) as i64; }
                }
                let mut n = 0;
                if u > 0 {
                    while w < v as i64 {
                        w += u; n += 1;
                        if self.ext_mid(r) != MIN_QUARTERWORD { w += u; }
                    }
                }
                c = self.ext_bot(r);
                if c != MIN_QUARTERWORD { self.stack_into_box(b, f, c); }
                c = self.ext_rep(r);
                for _ in 1..=n { self.stack_into_box(b, f, c); }
                c = self.ext_mid(r);
                if c != MIN_QUARTERWORD {
                    self.stack_into_box(b, f, c);
                    c = self.ext_rep(r);
                    for _ in 1..=n { self.stack_into_box(b, f, c); }
                }
                c = self.ext_top(r);
                if c != MIN_QUARTERWORD { self.stack_into_box(b, f, c); }
                self.set_depth(b, wrap32(w - self.height(b) as i64));
                b
            } else {
                self.char_box(f, c)
            }
        } else {
            let b = self.new_null_box();
            self.set_width(b, self.null_delimiter_space());
            b
        };
        let h = half32(self.height(b).wrapping_sub(self.depth(b)));
        self.set_shift_amount(b, h.wrapping_sub(self.axis_height(s)));
        b
    }

    /// §885
    pub fn char_box(&mut self, f: i32, c: i32) -> i32 {
        let q = self.char_info(f, c);
        let hd = self.height_depth(q);
        let b = self.new_null_box();
        self.set_width(b, self.char_width(f, q).wrapping_add(self.char_italic(f, q)));
        self.set_height(b, self.char_height(f, hd));
        self.set_depth(b, self.char_depth(f, hd));
        let p = self.get_avail();
        self.set_character(p, c);
        self.set_font(p, f);
        self.set_list_ptr(b, p);
        b
    }

    /// §887
    pub fn stack_into_box(&mut self, b: i32, f: i32, c: i32) {
        let p = self.char_box(f, c);
        self.set_link(p, self.list_ptr(b));
        self.set_list_ptr(b, p);
        self.set_height(b, self.height(p));
    }

    /// §888
    pub fn height_plus_depth(&mut self, f: i32, c: i32) -> i32 {
        let q = self.char_info(f, c);
        let hd = self.height_depth(q);
        self.char_height(f, hd).wrapping_add(self.char_depth(f, hd))
    }

    /// §891
    pub fn rebox(&mut self, mut b: i32, w: i32) -> i32 {
        if self.width(b) != w && self.list_ptr(b) != NULL {
            if self.ty(b) == VLIST_NODE { b = self.hpack_natural(b); }
            let mut p = self.list_ptr(b);
            if self.is_char_node(p) && self.link(p) == NULL {
                let f = self.font(p);
                let v = self.char_width(f, self.char_info(f, self.character(p)));
                if v != self.width(b) {
                    let k = self.new_kern(self.width(b).wrapping_sub(v));
                    self.set_link(p, k);
                }
            }
            self.free_node(b, BOX_NODE_SIZE);
            b = self.new_glue(SS_GLUE);
            self.set_link(b, p);
            while self.link(p) != NULL { p = self.link(p); }
            let g = self.new_glue(SS_GLUE);
            self.set_link(p, g);
            self.hpack(b, w, EXACTLY)
        } else {
            self.set_width(b, w);
            b
        }
    }

    #[inline]
    fn mu_split(&mut self, m: i32) -> (i32, i32) {
        if m >= 0 { (m >> 16, m & 0xffff) }
        else {
            let mut n = self.x_over_n(m, 65536);
            let mut f = self.remainder;
            if f < 0 { n -= 1; f += 65536; }
            (n, f)
        }
    }

    #[inline]
    fn mu_mult(&mut self, n: i32, f: i32, x: i32) -> i32 {
        let y = self.xn_over_d(x, f, 65536);
        self.nx_plus_y(n, x, y)
    }

    /// §892
    pub fn math_glue(&mut self, g: i32, m: i32) -> i32 {
        let (n, f) = self.mu_split(m);
        let p = self.get_node(GLUE_SPEC_SIZE);
        let wg = self.width(g);
        let v = if wg == 0 { 0 } else { self.mu_mult(n, f, wg) };
        self.set_width(p, v);
        let (so, st) = (self.stretch_order(g), self.stretch(g));
        self.set_stretch_order(p, so);
        let v = if so == NORMAL { if st == 0 { 0 } else { self.mu_mult(n, f, st) } } else { st };
        self.set_stretch(p, v);
        let (sho, sh) = (self.shrink_order(g), self.shrink(g));
        self.set_shrink_order(p, sho);
        let v = if sho == NORMAL { if sh == 0 { 0 } else { self.mu_mult(n, f, sh) } } else { sh };
        self.set_shrink(p, v);
        p
    }

    /// §893
    pub fn math_kern(&mut self, p: i32, m: i32) {
        if self.subtype(p) == MU_GLUE {
            let (n, f) = self.mu_split(m);
            let wp = self.width(p);
            let v = if wp == 0 { 0 } else { self.mu_mult(n, f, wp) };
            self.set_width(p, v);
            self.set_subtype(p, EXPLICIT);
        }
    }

    /// §894
    pub fn flush_math(&mut self) {
        self.flush_node_list(self.link(self.head()));
        self.flush_node_list(self.incompleat_noad());
        self.set_link(self.head(), NULL);
        self.set_tail(self.head());
        self.set_incompleat_noad(NULL);
    }

    /// §896
    pub fn clean_box(&mut self, p: i32, s: i32) -> i32 {
        let mut q;
        'found: {
            match self.math_type(p) {
                MATH_CHAR => {
                    self.cur_mlist = self.new_noad();
                    let n = self.nucleus(self.cur_mlist);
                    self.mem[n] = self.mem[p];
                }
                SUB_BOX => { q = self.info(p); break 'found; }
                SUB_MLIST => self.cur_mlist = self.info(p),
                _ => { q = self.new_null_box(); break 'found; }
            }
            let save_style = self.cur_style;
            self.cur_style = s;
            self.mlist_penalties = false;
            self.mlist_to_hlist();
            q = self.link(TEMP_HEAD);
            self.cur_style = save_style;
            self.mlist_set_cur_size_and_mu();
        }
        let x = if !self.is_char_node(q) && q != NULL && self.link(q) == NULL && self.ty(q) <= VLIST_NODE && self.shift_amount(q) == 0 {
            q
        } else {
            self.hpack_natural(q)
        };
        q = self.list_ptr(x);
        if self.is_char_node(q) {
            let r = self.link(q);
            if r != NULL && self.link(r) == NULL && !self.is_char_node(r) && self.ty(r) == KERN_NODE {
                self.free_node(r, MEDIUM_NODE_SIZE);
                self.set_link(q, NULL);
            }
        }
        x
    }

    /// §898
    pub fn fetch(&mut self, a: i32) {
        self.cur_c = self.character(a);
        self.cur_f = self.fam_fnt(self.fam(a) + self.cur_size);
        if self.cur_f == NULL_FONT {
            self.print_err_s(b"");
            self.print_size(self.cur_size);
            self.print_char(b' ' as i32);
            self.print_int(self.fam(a));
            self.print_s(b" is undefined (character ");
            self.print(self.cur_c);
            self.print_char(b')' as i32);
            self.help(&[
                b"Somewhere in the math formula just ended, you used the",
                b"stated character from an undefined font family. For example,",
                b"plain TeX doesn't allow \\it or \\sl in subscripts. Proceed,",
                b"and I'll try to forget that I needed that character.",
            ]);
            self.error();
            self.cur_i = self.null_character;
            self.set_math_type(a, EMPTY);
        } else {
            self.cur_i = if self.cur_c >= self.font_bc[self.cur_f] && self.cur_c <= self.font_ec[self.cur_f] {
                self.orig_char_info(self.cur_f, self.cur_c)
            } else {
                self.null_character
            };
            if !self.char_exists(self.cur_i) {
                self.char_warning(self.cur_f, self.cur_c);
                self.set_math_type(a, EMPTY);
                self.cur_i = self.null_character;
            }
        }
    }

    /// §902
    pub fn mlist_to_hlist(&mut self) {
        let (mlist, penalties, style) = (self.cur_mlist, self.mlist_penalties, self.cur_style);
        let (mut q, mut r, mut r_type, mut p, mut max_h, mut max_d) = (mlist, NULL, OP_NOAD, NULL, 0, 0);
        self.mlist_set_cur_size_and_mu();
        while q != NULL {
            'done_with_node: {
                'done_with_noad: {
                    'check_dimensions: {
                        let mut delta;
                        loop {
                            delta = 0;
                            match self.ty(q) {
                                BIN_NOAD => match r_type {
                                    BIN_NOAD | OP_NOAD | REL_NOAD | OPEN_NOAD | PUNCT_NOAD | LEFT_NOAD => {
                                        self.set_ty(q, ORD_NOAD);
                                        continue;
                                    }
                                    _ => {}
                                },
                                REL_NOAD | CLOSE_NOAD | PUNCT_NOAD | RIGHT_NOAD => {
                                    if r_type == BIN_NOAD { self.set_ty(r, ORD_NOAD); }
                                    if self.ty(q) == RIGHT_NOAD { break 'done_with_noad; }
                                }
                                LEFT_NOAD => break 'done_with_noad,
                                FRACTION_NOAD => { self.make_fraction(q); break 'check_dimensions; }
                                OP_NOAD => {
                                    delta = self.make_op(q);
                                    if self.subtype(q) == LIMITS { break 'check_dimensions; }
                                }
                                ORD_NOAD => self.make_ord(q),
                                OPEN_NOAD | INNER_NOAD => {}
                                RADICAL_NOAD => self.make_radical(q),
                                OVER_NOAD => self.make_over(q),
                                UNDER_NOAD => self.make_under(q),
                                ACCENT_NOAD => self.make_math_accent(q),
                                VCENTER_NOAD => self.make_vcenter(q),
                                STYLE_NODE => {
                                    self.cur_style = self.subtype(q);
                                    self.mlist_set_cur_size_and_mu();
                                    break 'done_with_node;
                                }
                                CHOICE_NODE => {
                                    match self.cur_style / 2 {
                                        0 => { p = self.display_mlist(q); self.set_display_mlist(q, NULL); }
                                        1 => { p = self.text_mlist(q); self.set_text_mlist(q, NULL); }
                                        2 => { p = self.script_mlist(q); self.set_script_mlist(q, NULL); }
                                        3 => { p = self.script_script_mlist(q); self.set_script_script_mlist(q, NULL); }
                                        _ => {}
                                    }
                                    self.flush_node_list(self.display_mlist(q));
                                    self.flush_node_list(self.text_mlist(q));
                                    self.flush_node_list(self.script_mlist(q));
                                    self.flush_node_list(self.script_script_mlist(q));
                                    self.set_ty(q, STYLE_NODE);
                                    self.set_subtype(q, self.cur_style);
                                    self.set_width(q, 0);
                                    self.set_depth(q, 0);
                                    if p != NULL {
                                        let z = self.link(q);
                                        self.set_link(q, p);
                                        while self.link(p) != NULL { p = self.link(p); }
                                        self.set_link(p, z);
                                    }
                                    break 'done_with_node;
                                }
                                INS_NODE | MARK_NODE | ADJUST_NODE | WHATSIT_NODE | PENALTY_NODE | DISC_NODE => break 'done_with_node,
                                RULE_NODE => {
                                    max_h = max_h.max(self.height(q));
                                    max_d = max_d.max(self.depth(q));
                                    break 'done_with_node;
                                }
                                GLUE_NODE => {
                                    if self.subtype(q) == MU_GLUE {
                                        let x = self.glue_ptr(q);
                                        let y = self.math_glue(x, self.cur_mu);
                                        self.delete_glue_ref(x);
                                        self.set_glue_ptr(q, y);
                                        self.set_subtype(q, NORMAL);
                                    } else if self.cur_size != TEXT_SIZE && self.subtype(q) == COND_MATH_GLUE {
                                        p = self.link(q);
                                        if p != NULL && (self.ty(p) == GLUE_NODE || self.ty(p) == KERN_NODE) {
                                            self.set_link(q, self.link(p));
                                            self.set_link(p, NULL);
                                            self.flush_node_list(p);
                                        }
                                    }
                                    break 'done_with_node;
                                }
                                KERN_NODE => { self.math_kern(q, self.cur_mu); break 'done_with_node; }
                                _ => self.confusion(b"mlist1"),
                            }
                            break;
                        }
                        match self.math_type(self.nucleus(q)) {
                            MATH_CHAR | MATH_TEXT_CHAR => {
                                self.fetch(self.nucleus(q));
                                if self.char_exists(self.cur_i) {
                                    delta = self.char_italic(self.cur_f, self.cur_i);
                                    p = self.new_character(self.cur_f, self.cur_c);
                                    if self.math_type(self.nucleus(q)) == MATH_TEXT_CHAR && self.space(self.cur_f) != 0 { delta = 0; }
                                    if self.math_type(self.subscr(q)) == EMPTY && delta != 0 {
                                        let k = self.new_kern(delta);
                                        self.set_link(p, k);
                                        delta = 0;
                                    }
                                } else {
                                    p = NULL;
                                }
                            }
                            EMPTY => p = NULL,
                            SUB_BOX => p = self.info(self.nucleus(q)),
                            SUB_MLIST => {
                                self.cur_mlist = self.info(self.nucleus(q));
                                let save_style = self.cur_style;
                                self.mlist_penalties = false;
                                self.mlist_to_hlist();
                                self.cur_style = save_style;
                                self.mlist_set_cur_size_and_mu();
                                p = self.hpack_natural(self.link(TEMP_HEAD));
                            }
                            _ => self.confusion(b"mlist2"),
                        }
                        self.set_new_hlist(q, p);
                        if self.math_type(self.subscr(q)) == EMPTY && self.math_type(self.supscr(q)) == EMPTY { break 'check_dimensions; }
                        self.make_scripts(q, delta);
                    }
                    let nh = self.new_hlist(q);
                    if cfg!(not(feature = "stale_marks"))
                        && !self.TeXXeT_en()
                        && self.adjust_tail == NULL
                        && self.pre_adjust_tail == NULL
                        && self.v_mem.sized[BOX_NODE_SIZE] != NULL
                        && (nh == NULL
                            || (self.link(nh) == NULL
                                && (self.is_char_node(nh) || self.ty(nh) == HLIST_NODE || self.ty(nh) == VLIST_NODE)))
                    {
                        self.last_badness = 0;
                        if nh != NULL {
                            if self.is_char_node(nh) {
                                let f = self.font(nh);
                                let hd = self.height_depth(self.char_info(f, self.character(nh)));
                                max_h = max_h.max(self.char_height(f, hd));
                                max_d = max_d.max(self.char_depth(f, hd));
                            } else {
                                let s = self.shift_amount(nh);
                                max_h = max_h.max(self.sub32(self.height(nh), s));
                                max_d = max_d.max(self.add32(self.depth(nh), s));
                            }
                        }
                    } else {
                        let z = self.hpack_natural(nh);
                        max_h = max_h.max(self.height(z));
                        max_d = max_d.max(self.depth(z));
                        self.free_node(z, BOX_NODE_SIZE);
                    }
                }
                r = q;
                r_type = self.ty(r);
                if r_type == RIGHT_NOAD {
                    r_type = LEFT_NOAD;
                    self.cur_style = style;
                    self.mlist_set_cur_size_and_mu();
                }
            }
            q = self.link(q);
        }
        if r_type == BIN_NOAD { self.set_ty(r, ORD_NOAD); }
        // §936 Second pass
        p = TEMP_HEAD;
        self.set_link(p, NULL);
        q = mlist;
        r_type = 0;
        self.cur_style = style;
        self.mlist_set_cur_size_and_mu();
        while q != NULL {
            'done: {
                let mut s = NOAD_SIZE;
                'delete_q: {
                    let (mut t, mut pen) = (ORD_NOAD, INF_PENALTY);
                    match self.ty(q) {
                        OP_NOAD | OPEN_NOAD | CLOSE_NOAD | PUNCT_NOAD | INNER_NOAD => t = self.ty(q),
                        BIN_NOAD => { t = BIN_NOAD; pen = self.bin_op_penalty(); }
                        REL_NOAD => { t = REL_NOAD; pen = self.rel_penalty(); }
                        ORD_NOAD | VCENTER_NOAD | OVER_NOAD | UNDER_NOAD => {}
                        RADICAL_NOAD => s = RADICAL_NOAD_SIZE,
                        ACCENT_NOAD => s = ACCENT_NOAD_SIZE,
                        FRACTION_NOAD => s = FRACTION_NOAD_SIZE,
                        LEFT_NOAD | RIGHT_NOAD => t = self.make_left_right(q, style, max_d, max_h),
                        STYLE_NODE => {
                            self.cur_style = self.subtype(q);
                            s = STYLE_NODE_SIZE;
                            self.mlist_set_cur_size_and_mu();
                            break 'delete_q;
                        }
                        WHATSIT_NODE | PENALTY_NODE | RULE_NODE | DISC_NODE | ADJUST_NODE | INS_NODE | MARK_NODE
                        | GLUE_NODE | KERN_NODE => {
                            self.set_link(p, q);
                            p = q;
                            q = self.link(q);
                            self.set_link(p, NULL);
                            break 'done;
                        }
                        _ => self.confusion(b"mlist3"),
                    }
                    if r_type > 0 {
                        let x = match MATH_SPACING[(r_type * 8 + t - 9 * ORD_NOAD) as usize] {
                            b'0' => 0,
                            b'1' => if self.cur_style < SCRIPT_STYLE { THIN_MU_SKIP_CODE } else { 0 },
                            b'2' => THIN_MU_SKIP_CODE,
                            b'3' => if self.cur_style < SCRIPT_STYLE { MED_MU_SKIP_CODE } else { 0 },
                            b'4' => if self.cur_style < SCRIPT_STYLE { THICK_MU_SKIP_CODE } else { 0 },
                            _ => self.confusion(b"mlist4"),
                        };
                        if x != 0 {
                            let y = self.math_glue(self.glue_par(x), self.cur_mu);
                            let z = self.new_glue(y);
                            self.set_glue_ref_count(y, NULL);
                            self.set_link(p, z);
                            p = z;
                            self.set_subtype(z, x + 1);
                        }
                    }
                    if self.new_hlist(q) != NULL {
                        self.set_link(p, self.new_hlist(q));
                        loop { p = self.link(p); if self.link(p) == NULL { break; } }
                    }
                    if penalties && self.link(q) != NULL && pen < INF_PENALTY {
                        r_type = self.ty(self.link(q));
                        if r_type != PENALTY_NODE && r_type != REL_NOAD {
                            let z = self.new_penalty(pen);
                            self.set_link(p, z);
                            p = z;
                        }
                    }
                    if self.ty(q) == RIGHT_NOAD { t = OPEN_NOAD; }
                    r_type = t;
                }
                r = q;
                q = self.link(q);
                self.free_node(r, s);
            }
        }
    }

    /// §910
    pub fn make_over(&mut self, q: i32) {
        let b = self.clean_box(self.nucleus(q), self.cramped_style(self.cur_style));
        let t = self.default_rule_thickness();
        let v = self.overbar(b, t.wrapping_mul(3), t);
        self.set_info(self.nucleus(q), v);
        self.set_math_type(self.nucleus(q), SUB_BOX);
    }

    /// §911
    pub fn make_under(&mut self, q: i32) {
        let x = self.clean_box(self.nucleus(q), self.cur_style);
        let t = self.default_rule_thickness();
        let p = self.new_kern(t.wrapping_mul(3));
        self.set_link(x, p);
        let r = self.fraction_rule(t);
        self.set_link(p, r);
        let y = self.vpack_natural(x);
        let delta = self.height(y).wrapping_add(self.depth(y)).wrapping_add(t);
        self.set_height(y, self.height(x));
        self.set_depth(y, delta.wrapping_sub(self.height(y)));
        self.set_info(self.nucleus(q), y);
        self.set_math_type(self.nucleus(q), SUB_BOX);
    }

    /// §912
    pub fn make_vcenter(&mut self, q: i32) {
        let v = self.info(self.nucleus(q));
        if self.ty(v) != VLIST_NODE { self.confusion(b"vcenter"); }
        let delta = self.height(v).wrapping_add(self.depth(v));
        self.set_height(v, self.axis_height(self.cur_size).wrapping_add(half32(delta)));
        self.set_depth(v, delta.wrapping_sub(self.height(v)));
    }

    /// §913
    pub fn make_radical(&mut self, q: i32) {
        let x = self.clean_box(self.nucleus(q), self.cramped_style(self.cur_style));
        let t = self.default_rule_thickness();
        let mut clr = if self.cur_style < TEXT_STYLE {
            t.wrapping_add(abs(self.math_x_height(self.cur_size)) / 4)
        } else {
            t.wrapping_add(abs(t) / 4)
        };
        let (hx, dx) = (self.height(x), self.depth(x));
        let y = self.var_delimiter(self.left_delimiter(q), self.cur_size, hx.wrapping_add(dx).wrapping_add(clr).wrapping_add(t));
        let delta = self.depth(y).wrapping_sub(hx.wrapping_add(dx).wrapping_add(clr));
        if delta > 0 { clr = clr.wrapping_add(half32(delta)); }
        self.set_shift_amount(y, hx.wrapping_add(clr).wrapping_neg());
        let o = self.overbar(x, clr, self.height(y));
        self.set_link(y, o);
        let h = self.hpack_natural(y);
        self.set_info(self.nucleus(q), h);
        self.set_math_type(self.nucleus(q), SUB_BOX);
    }

    /// §914
    pub fn make_math_accent(&mut self, q: i32) {
        self.fetch(self.accent_chr(q));
        if self.char_exists(self.cur_i) {
            let (mut i, mut c, f, mut s) = (self.cur_i, self.cur_c, self.cur_f, 0);
            if self.math_type(self.nucleus(q)) == MATH_CHAR {
                self.fetch(self.nucleus(q));
                if self.char_tag(self.cur_i) == LIG_TAG {
                    let mut a = self.lig_kern_start(self.cur_f, self.cur_i);
                    self.cur_i = self.font_info[a].qqqq();
                    if self.skip_byte(self.cur_i) > STOP_FLAG {
                        a = self.lig_kern_restart(self.cur_f, self.cur_i);
                        self.cur_i = self.font_info[a].qqqq();
                    }
                    loop {
                        if self.next_char(self.cur_i) == self.skew_char[self.cur_f] {
                            if self.op_byte(self.cur_i) >= KERN_FLAG && self.skip_byte(self.cur_i) <= STOP_FLAG {
                                s = self.char_kern(self.cur_f, self.cur_i);
                            }
                            break;
                        }
                        if self.skip_byte(self.cur_i) >= STOP_FLAG { break; }
                        a += self.skip_byte(self.cur_i) + 1;
                        self.cur_i = self.font_info[a].qqqq();
                    }
                }
            }
            let mut x = self.clean_box(self.nucleus(q), self.cramped_style(self.cur_style));
            let (w, mut h) = (self.width(x), self.height(x));
            while self.char_tag(i) == LIST_TAG {
                let y = self.rem_byte(i);
                i = self.orig_char_info(f, y);
                if !self.char_exists(i) || self.char_width(f, i) > w { break; }
                c = y;
            }
            let mut delta = h.min(self.x_height(f));
            if (self.math_type(self.supscr(q)) != EMPTY || self.math_type(self.subscr(q)) != EMPTY)
                && self.math_type(self.nucleus(q)) == MATH_CHAR
            {
                self.flush_node_list(x);
                x = self.new_noad();
                let (nx, nq) = (self.nucleus(x), self.nucleus(q));
                let (px, sq) = (self.supscr(x), self.supscr(q));
                let (bx, bq) = (self.subscr(x), self.subscr(q));
                self.mem[nx] = self.mem[nq];
                self.mem[px] = self.mem[sq];
                self.mem[bx] = self.mem[bq];
                self.mem[sq] = self.empty_field;
                self.mem[bq] = self.empty_field;
                self.set_math_type(nq, SUB_MLIST);
                self.set_info(nq, x);
                x = self.clean_box(nq, self.cur_style);
                delta = delta.wrapping_add(self.height(x)).wrapping_sub(h);
                h = self.height(x);
            }
            let mut y = self.char_box(f, c);
            self.set_shift_amount(y, s.wrapping_add(half32(w.wrapping_sub(self.width(y)))));
            self.set_width(y, 0);
            let mut p = self.new_kern(delta.wrapping_neg());
            self.set_link(p, x);
            self.set_link(y, p);
            y = self.vpack_natural(y);
            self.set_width(y, self.width(x));
            if self.height(y) < h {
                p = self.new_kern(h.wrapping_sub(self.height(y)));
                self.set_link(p, self.list_ptr(y));
                self.set_list_ptr(y, p);
                self.set_height(y, h);
            }
            self.set_info(self.nucleus(q), y);
            self.set_math_type(self.nucleus(q), SUB_BOX);
        }
    }

    /// §919
    pub fn make_fraction(&mut self, q: i32) {
        if self.thickness(q) == DEFAULT_CODE { self.set_thickness(q, self.default_rule_thickness()); }
        let mut x = self.clean_box(self.numerator(q), self.num_style(self.cur_style));
        let mut z = self.clean_box(self.denominator(q), self.denom_style(self.cur_style));
        if self.width(x) < self.width(z) { x = self.rebox(x, self.width(z)); }
        else { z = self.rebox(z, self.width(x)); }
        let (mut shift_up, mut shift_down) = if self.cur_style < TEXT_STYLE {
            (self.num1(self.cur_size), self.denom1(self.cur_size))
        } else {
            (if self.thickness(q) != 0 { self.num2(self.cur_size) } else { self.num3(self.cur_size) }, self.denom2(self.cur_size))
        };
        let (t, axis, dx, hz) = (self.thickness(q), self.axis_height(self.cur_size), self.depth(x), self.height(z));
        let delta;
        if t == 0 {
            let drt = self.default_rule_thickness();
            let clr = if self.cur_style < TEXT_STYLE { drt.wrapping_mul(7) } else { drt.wrapping_mul(3) };
            delta = half32(clr.wrapping_sub(shift_up.wrapping_sub(dx).wrapping_sub(hz.wrapping_sub(shift_down))));
            if delta > 0 { shift_up = shift_up.wrapping_add(delta); shift_down = shift_down.wrapping_add(delta); }
        } else {
            let clr = if self.cur_style < TEXT_STYLE { t.wrapping_mul(3) } else { t };
            delta = half32(t);
            let delta1 = clr.wrapping_sub(shift_up.wrapping_sub(dx).wrapping_sub(axis.wrapping_add(delta)));
            let delta2 = clr.wrapping_sub(axis.wrapping_sub(delta).wrapping_sub(hz.wrapping_sub(shift_down)));
            if delta1 > 0 { shift_up = shift_up.wrapping_add(delta1); }
            if delta2 > 0 { shift_down = shift_down.wrapping_add(delta2); }
        }
        let v = self.new_null_box();
        self.set_ty(v, VLIST_NODE);
        self.set_height(v, shift_up.wrapping_add(self.height(x)));
        self.set_depth(v, self.depth(z).wrapping_add(shift_down));
        self.set_width(v, self.width(x));
        let mut p;
        if t == 0 {
            p = self.new_kern(shift_up.wrapping_sub(dx).wrapping_sub(hz.wrapping_sub(shift_down)));
            self.set_link(p, z);
        } else {
            let y = self.fraction_rule(self.thickness(q));
            p = self.new_kern(axis.wrapping_sub(delta).wrapping_sub(hz.wrapping_sub(shift_down)));
            self.set_link(y, p);
            self.set_link(p, z);
            p = self.new_kern(shift_up.wrapping_sub(dx).wrapping_sub(axis.wrapping_add(delta)));
            self.set_link(p, y);
        }
        self.set_link(x, p);
        self.set_list_ptr(v, x);
        let d = if self.cur_style < TEXT_STYLE { self.delim1(self.cur_size) } else { self.delim2(self.cur_size) };
        x = self.var_delimiter(self.left_delimiter(q), self.cur_size, d);
        self.set_link(x, v);
        z = self.var_delimiter(self.right_delimiter(q), self.cur_size, d);
        self.set_link(v, z);
        let h = self.hpack_natural(x);
        self.set_new_hlist(q, h);
    }

    /// §925
    pub fn make_op(&mut self, q: i32) -> i32 {
        if self.subtype(q) == NORMAL && self.cur_style < TEXT_STYLE { self.set_subtype(q, LIMITS); }
        let delta = if self.math_type(self.nucleus(q)) == MATH_CHAR {
            self.fetch(self.nucleus(q));
            if self.cur_style < TEXT_STYLE && self.char_tag(self.cur_i) == LIST_TAG {
                let c = self.rem_byte(self.cur_i);
                let i = self.orig_char_info(self.cur_f, c);
                if self.char_exists(i) { self.cur_c = c; self.cur_i = i; self.set_character(self.nucleus(q), c); }
            }
            let d = self.char_italic(self.cur_f, self.cur_i);
            let x = self.clean_box(self.nucleus(q), self.cur_style);
            if self.math_type(self.subscr(q)) != EMPTY && self.subtype(q) != LIMITS {
                self.set_width(x, self.width(x).wrapping_sub(d));
            }
            let h = half32(self.height(x).wrapping_sub(self.depth(x)));
            self.set_shift_amount(x, h.wrapping_sub(self.axis_height(self.cur_size)));
            self.set_math_type(self.nucleus(q), SUB_BOX);
            self.set_info(self.nucleus(q), x);
            d
        } else { 0 };
        if self.subtype(q) == LIMITS {
            let mut x = self.clean_box(self.supscr(q), self.sup_style(self.cur_style));
            let mut y = self.clean_box(self.nucleus(q), self.cur_style);
            let mut z = self.clean_box(self.subscr(q), self.sub_style(self.cur_style));
            let v = self.new_null_box();
            self.set_ty(v, VLIST_NODE);
            let wv = self.width(y).max(self.width(x)).max(self.width(z));
            self.set_width(v, wv);
            x = self.rebox(x, wv);
            y = self.rebox(y, wv);
            z = self.rebox(z, wv);
            let h = half32(delta);
            self.set_shift_amount(x, h);
            self.set_shift_amount(z, h.wrapping_neg());
            self.set_height(v, self.height(y));
            self.set_depth(v, self.depth(y));
            let spacing5 = self.big_op_spacing5();
            if self.math_type(self.supscr(q)) == EMPTY {
                self.free_node(x, BOX_NODE_SIZE);
                self.set_list_ptr(v, y);
            } else {
                let shift_up = self.big_op_spacing3().wrapping_sub(self.depth(x)).max(self.big_op_spacing1());
                let mut p = self.new_kern(shift_up);
                self.set_link(p, y);
                self.set_link(x, p);
                p = self.new_kern(spacing5);
                self.set_link(p, x);
                self.set_list_ptr(v, p);
                let hv = self.height(v).wrapping_add(spacing5).wrapping_add(self.height(x)).wrapping_add(self.depth(x)).wrapping_add(shift_up);
                self.set_height(v, hv);
            }
            if self.math_type(self.subscr(q)) == EMPTY {
                self.free_node(z, BOX_NODE_SIZE);
            } else {
                let shift_down = self.big_op_spacing4().wrapping_sub(self.height(z)).max(self.big_op_spacing2());
                let mut p = self.new_kern(shift_down);
                self.set_link(y, p);
                self.set_link(p, z);
                p = self.new_kern(spacing5);
                self.set_link(z, p);
                let dv = self.depth(v).wrapping_add(spacing5).wrapping_add(self.height(z)).wrapping_add(self.depth(z)).wrapping_add(shift_down);
                self.set_depth(v, dv);
            }
            self.set_new_hlist(q, v);
        }
        delta
    }

    /// §928
    pub fn make_ord(&mut self, q: i32) {
        loop {
            if self.math_type(self.subscr(q)) != EMPTY || self.math_type(self.supscr(q)) != EMPTY || self.math_type(self.nucleus(q)) != MATH_CHAR {
                return;
            }
            let mut p = self.link(q);
            if p == NULL || self.ty(p) < ORD_NOAD || self.ty(p) > PUNCT_NOAD
                || self.math_type(self.nucleus(p)) != MATH_CHAR
                || self.fam(self.nucleus(p)) != self.fam(self.nucleus(q))
            {
                return;
            }
            self.set_math_type(self.nucleus(q), MATH_TEXT_CHAR);
            self.fetch(self.nucleus(q));
            if self.char_tag(self.cur_i) != LIG_TAG { return; }
            let mut a = self.lig_kern_start(self.cur_f, self.cur_i);
            self.cur_c = self.character(self.nucleus(p));
            self.cur_i = self.font_info[a].qqqq();
            if self.skip_byte(self.cur_i) > STOP_FLAG {
                a = self.lig_kern_restart(self.cur_f, self.cur_i);
                self.cur_i = self.font_info[a].qqqq();
            }
            loop {
                if self.next_char(self.cur_i) == self.cur_c && self.skip_byte(self.cur_i) <= STOP_FLAG {
                    if self.op_byte(self.cur_i) >= KERN_FLAG {
                        p = self.new_kern(self.char_kern(self.cur_f, self.cur_i));
                        self.set_link(p, self.link(q));
                        self.set_link(q, p);
                        return;
                    } else {
                        self.check_interrupt();
                        match self.op_byte(self.cur_i) {
                            1 | 5 => self.set_character(self.nucleus(q), self.rem_byte(self.cur_i)),
                            2 | 6 => self.set_character(self.nucleus(p), self.rem_byte(self.cur_i)),
                            3 | 7 | 11 => {
                                let r = self.new_noad();
                                self.set_character(self.nucleus(r), self.rem_byte(self.cur_i));
                                self.set_fam(self.nucleus(r), self.fam(self.nucleus(q)));
                                self.set_link(q, r);
                                self.set_link(r, p);
                                self.set_math_type(self.nucleus(r), if self.op_byte(self.cur_i) < 11 { MATH_CHAR } else { MATH_TEXT_CHAR });
                            }
                            _ => {
                                self.set_link(q, self.link(p));
                                self.set_character(self.nucleus(q), self.rem_byte(self.cur_i));
                                let (bq, bp) = (self.subscr(q), self.subscr(p));
                                let (sq, sp) = (self.supscr(q), self.supscr(p));
                                self.mem[bq] = self.mem[bp];
                                self.mem[sq] = self.mem[sp];
                                self.free_node(p, NOAD_SIZE);
                            }
                        }
                        if self.op_byte(self.cur_i) > 3 { return; }
                        self.set_math_type(self.nucleus(q), MATH_CHAR);
                        break;
                    }
                }
                if self.skip_byte(self.cur_i) >= STOP_FLAG { return; }
                a += self.skip_byte(self.cur_i) + 1;
                self.cur_i = self.font_info[a].qqqq();
            }
        }
    }

    /// §932
    pub fn make_scripts(&mut self, q: i32, delta: i32) {
        let mut p = self.new_hlist(q);
        let (mut shift_up, mut shift_down) = if self.is_char_node(p) {
            (0, 0)
        } else {
            let z = self.hpack_natural(p);
            let t = if self.cur_style < SCRIPT_STYLE { SCRIPT_SIZE } else { SCRIPT_SCRIPT_SIZE };
            let r = (self.height(z).wrapping_sub(self.sup_drop(t)), self.depth(z).wrapping_add(self.sub_drop(t)));
            self.free_node(z, BOX_NODE_SIZE);
            r
        };
        let mut x;
        if self.math_type(self.supscr(q)) == EMPTY {
            x = self.clean_box(self.subscr(q), self.sub_style(self.cur_style));
            self.set_width(x, self.width(x).wrapping_add(self.script_space()));
            shift_down = shift_down.max(self.sub1(self.cur_size));
            let clr = self.height(x).wrapping_sub(abs_times_4_div_5(self.math_x_height(self.cur_size)));
            shift_down = shift_down.max(clr);
            self.set_shift_amount(x, shift_down);
        } else {
            x = self.clean_box(self.supscr(q), self.sup_style(self.cur_style));
            self.set_width(x, self.width(x).wrapping_add(self.script_space()));
            let clr = if odd(self.cur_style) { self.sup3(self.cur_size) }
                else if self.cur_style < TEXT_STYLE { self.sup1(self.cur_size) }
                else { self.sup2(self.cur_size) };
            shift_up = shift_up.max(clr).max(self.depth(x).wrapping_add(abs(self.math_x_height(self.cur_size)) / 4));
            if self.math_type(self.subscr(q)) == EMPTY {
                self.set_shift_amount(x, shift_up.wrapping_neg());
            } else {
                let y = self.clean_box(self.subscr(q), self.sub_style(self.cur_style));
                self.set_width(y, self.width(y).wrapping_add(self.script_space()));
                shift_down = shift_down.max(self.sub2(self.cur_size));
                let (dx, hy) = (self.depth(x), self.height(y));
                let clr = self.default_rule_thickness().wrapping_mul(4).wrapping_sub(shift_up.wrapping_sub(dx).wrapping_sub(hy.wrapping_sub(shift_down)));
                if clr > 0 {
                    shift_down = shift_down.wrapping_add(clr);
                    let clr2 = abs_times_4_div_5(self.math_x_height(self.cur_size)).wrapping_sub(shift_up.wrapping_sub(dx));
                    if clr2 > 0 { shift_up = shift_up.wrapping_add(clr2); shift_down = shift_down.wrapping_sub(clr2); }
                }
                self.set_shift_amount(x, delta);
                p = self.new_kern(shift_up.wrapping_sub(dx).wrapping_sub(hy.wrapping_sub(shift_down)));
                self.set_link(x, p);
                self.set_link(p, y);
                x = self.vpack_natural(x);
                self.set_shift_amount(x, shift_down);
            }
        }
        if self.new_hlist(q) == NULL {
            self.set_new_hlist(q, x);
        } else {
            p = self.new_hlist(q);
            while self.link(p) != NULL { p = self.link(p); }
            self.set_link(p, x);
        }
    }

    /// §938
    pub fn make_left_right(&mut self, q: i32, style: i32, max_d: i32, max_h: i32) -> i32 {
        self.cur_style = style;
        self.mlist_set_cur_size_and_mu();
        let delta2 = max_d.wrapping_add(self.axis_height(self.cur_size));
        let delta1 = max_h.wrapping_add(max_d).wrapping_sub(delta2).max(delta2);
        let delta = ((delta1 / 500).wrapping_mul(self.delimiter_factor()))
            .max(delta1.wrapping_add(delta1).wrapping_sub(self.delimiter_shortfall()));
        let v = self.var_delimiter(self.delimiter(q), self.cur_size, delta);
        self.set_new_hlist(q, v);
        self.ty(q) - (LEFT_NOAD - OPEN_NOAD)
    }
}
