//! §727-815 Part 32f: PDF shipping out, colour/`\pdfsave`/`\pdfsetmatrix` stacks, job id, `/ID`, dates.
#![forbid(unsafe_code)]
#![deny(unreachable_patterns, unused_variables)]
#![allow(non_snake_case, unused_mut, unused_imports)]

use crate::access::*;
use crate::consts::*;
use crate::host::*;
use crate::platform;
use crate::raw::*;
use crate::state::*;

crate::pod_struct! {
    pub struct ColStack {
        pub page_stack: PodVec<i32>,
        pub form_stack: PodVec<i32>,
        pub page_current: i32,
        pub form_current: i32,
        pub form_init: i32,
        pub literal_mode: i32,
        pub page_start: bool,
        pub filler: [u8; 3],
    }
}

crate::pod_struct! {
    pub struct ColStr { pub start: i32, pub len: i32, pub next: i32 }
}

crate::pod_struct! {
    pub struct MatrixEntry { pub a: f64, pub b: f64, pub c: f64, pub d: f64, pub e: f64, pub f: f64 }
}

crate::pod_struct! {
    pub struct PosEntry { pub pos_h: i32, pub pos_v: i32, pub matrix_stack: i32 }
}

crate::pod_struct! {
    /// POD state private to this module (not dumped in formats).
    pub struct Vars {
        pub page_mode: bool,
        pub colstacks: PodVec<ColStack>,
        pub col_strs: PodVec<ColStr>,
        pub col_chars: PodVec<u8>,
        pub col_hash: A<i32, 64>,
        pub col_default: i32,
        pub matrix_stack: PodVec<MatrixEntry>,
        pub pos_stack: PodVec<PosEntry>,
        pub job_id_string: PodVec<u8>,
        pub start_time_str: A<u8, 30>,
        pub start_time_len: i32,
    }
}

const MAX_COLORSTACKS: i32 = 32768;
const COLOR_DEFAULT: &[u8] = b"0 g 0 G";
pub(crate) const KPSE_SRC_COMPILE: i32 = 1;
const OBJ_FILE: FileId = POOL_FILE;

fn pdfship_c_str(s: &[u8]) -> &[u8] { s.iter().position(|&c| c == 0).map_or(s, |n| &s[..n]) }
fn pdfship_is_space(c: u8) -> bool { c == b' ' || (9..=13).contains(&c) }

fn pdfship_ldexp(mut x: f64, e: i64) -> f64 {
    let mut e = e.clamp(-100_000, 100_000);
    while e > 1000 { x *= 2f64.powi(1000); e -= 1000; }
    while e < -1000 { x *= 2f64.powi(-1000); e += 1000; }
    x * 2f64.powi(e as i32)
}

fn pdfship_strtod(b: &[u8]) -> Option<f64> {
    let (neg, b) = match b.first() {
        Some(b'-') => (true, &b[1..]),
        Some(b'+') => (false, &b[1..]),
        _ => (false, b),
    };
    let signed = |x: f64| if neg { -x } else { x };
    if b.len() >= 3 && b[0].eq_ignore_ascii_case(&b'n') { return Some(signed(f64::NAN)); }
    if b.len() >= 3 && b[0].eq_ignore_ascii_case(&b'i') { return Some(signed(f64::INFINITY)); }
    if b.len() >= 2 && b[0] == b'0' && b[1].eq_ignore_ascii_case(&b'x') {
        let (mut i, mut m, mut exp, mut sticky, mut dot, mut any) = (2, 0u64, 0i64, false, false, false);
        while i < b.len() {
            if b[i] == b'.' && !dot { dot = true; }
            else if let Some(d) = (b[i] as char).to_digit(16) {
                any = true;
                if m >> 60 == 0 { m = m * 16 + d as u64; if dot { exp -= 4; } }
                else { sticky |= d != 0; if !dot { exp += 4; } }
            } else { break; }
            i += 1;
        }
        if !any { return Some(signed(0.0)); }
        if i < b.len() && b[i].eq_ignore_ascii_case(&b'p') {
            let mut j = i + 1;
            let eneg = j < b.len() && b[j] == b'-';
            if j < b.len() && (b[j] == b'-' || b[j] == b'+') { j += 1; }
            if j < b.len() && b[j].is_ascii_digit() {
                let mut e = 0i64;
                while j < b.len() && b[j].is_ascii_digit() { e = (e * 10 + (b[j] - b'0') as i64).min(1_000_000); j += 1; }
                exp += if eneg { -e } else { e };
            }
        }
        if sticky { m |= 1; }
        return Some(signed(pdfship_ldexp(m as f64, exp)));
    }
    let (mut i, mut digits) = (0, 0);
    while i < b.len() && b[i].is_ascii_digit() { i += 1; digits += 1; }
    if i < b.len() && b[i] == b'.' {
        i += 1;
        while i < b.len() && b[i].is_ascii_digit() { i += 1; digits += 1; }
    }
    if digits == 0 { return None; }
    if i < b.len() && b[i].eq_ignore_ascii_case(&b'e') {
        let mut j = i + 1;
        if j < b.len() && (b[j] == b'-' || b[j] == b'+') { j += 1; }
        if j < b.len() && b[j].is_ascii_digit() {
            while j < b.len() && b[j].is_ascii_digit() { j += 1; }
            i = j;
        }
    }
    core::str::from_utf8(&b[..i]).ok()?.parse::<f64>().ok().map(signed)
}

fn pdfship_scan_lf(s: &[u8], mut i: usize) -> Option<(f64, usize)> {
    let n = s.len();
    while i < n && pdfship_is_space(s[i]) { i += 1; }
    if i >= n { return None; }
    let start = i;
    let mut got_sign = 0;
    if s[i] == b'-' || s[i] == b'+' {
        got_sign = 1;
        i += 1;
        if i >= n { return None; }
    }
    let lower = |k: usize| if k < n { s[k].to_ascii_lowercase() } else { 0 };
    if lower(i) == b'n' {
        if lower(i + 1) != b'a' || lower(i + 2) != b'n' { return None; }
        i += 3;
        if i < n && s[i] == b'(' {
            i += 1;
            loop {
                if i >= n { return None; }
                let c = s[i];
                i += 1;
                if c == b')' { break; }
                if !c.is_ascii_alphanumeric() && c != b'_' { return None; }
            }
        }
        return pdfship_strtod(&s[start..i]).map(|x| (x, i));
    }
    if lower(i) == b'i' {
        if lower(i + 1) != b'n' || lower(i + 2) != b'f' { return None; }
        i += 3;
        if lower(i) == b'i' {
            if [b'n', b'i', b't', b'y'].iter().enumerate().any(|(k, &ch)| lower(i + 1 + k) != ch) { return None; }
            i += 5;
        }
        return pdfship_strtod(&s[start..i]).map(|x| (x, i));
    }
    let (mut exp_char, mut hexa, mut got_digit, mut got_dot, mut got_e) = (b'e', false, false, false, false);
    if s[i] == b'0' {
        i += 1;
        if lower(i) == b'x' { hexa = true; exp_char = b'p'; i += 1; } else { got_digit = true; }
    }
    while i < n {
        let c = s[i];
        if c.is_ascii_digit() || (!got_e && hexa && c.is_ascii_hexdigit()) { got_digit = true; }
        else if got_e && s[i - 1].to_ascii_lowercase() == exp_char && (c == b'-' || c == b'+') {}
        else if got_digit && !got_e && c.to_ascii_lowercase() == exp_char { got_e = true; got_dot = true; }
        else if !got_dot && c == b'.' { got_dot = true; }
        else { break; }
        i += 1;
    }
    if i - start == got_sign || (hexa && !got_digit) || (got_e && !s[i - 1].is_ascii_digit()) { return None; }
    pdfship_strtod(&s[start..i]).map(|x| (x, i))
}

fn pdfship_scan_matrix(s: &[u8]) -> Option<[f64; 4]> {
    let (mut x, mut i) = ([0.0; 4], 0);
    for v in &mut x { (*v, i) = pdfship_scan_lf(s, i)?; }
    while i < s.len() && pdfship_is_space(s[i]) { i += 1; }
    (i >= s.len()).then_some(x)
}

fn pdfship_make_pdf_time(t: i64, utc: bool) -> Vec<u8> {
    let (lt, gmt) = (platform::broken_time(t, utc), platform::broken_time(t, true));
    let mut s = format!("D:{}{:02}{:02}{:02}{:02}{:02}", lt.year, lt.month, lt.day, lt.hour, lt.minute, lt.second.min(59));
    let mut off = 60 * (lt.hour - gmt.hour) + lt.minute - gmt.minute;
    if lt.year != gmt.year { off += if lt.year > gmt.year { 1440 } else { -1440 }; }
    else if (lt.month, lt.day) != (gmt.month, gmt.day) { off += if (lt.month, lt.day) > (gmt.month, gmt.day) { 1440 } else { -1440 }; }
    if off == 0 { s.push('Z'); }
    else { let h = off / 60; s.push_str(&format!("{:+03}'{:02}'", h, (off - h * 60).abs())); }
    s.into_bytes()
}

fn pdfship_precision(out: &mut Vec<u8>, n: i32, prec: usize) {
    if n < 0 { out.push(b'-'); }
    out.extend_from_slice(format!("{:0prec$}", (n as i64).abs()).as_bytes());
}

fn pdfship_job_id(year: i32, month: i32, day: i32, time: i32, name: &[u8], format: &[u8], version: &[u8]) -> Vec<u8> {
    let mut s = Vec::new();
    for &(v, p, sep) in &[(year, 4, b'/'), (month, 2, b'/'), (day, 2, b' '), (time / 60, 2, b':'), (time % 60, 2, 0)] {
        pdfship_precision(&mut s, v, p);
        if sep != 0 { s.push(sep); }
    }
    for (sep, part) in [(b" ", name), (b" ", format), (b" ", BANNER), (b"", version), (b" ", KPATHSEA_VERSION_STRING)] as [(&[u8], &[u8]); 5] {
        s.extend_from_slice(sep);
        s.extend_from_slice(part);
    }
    s
}

fn pdfship_crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 { crc = (crc >> 1) ^ (0xEDB88320 & (crc & 1).wrapping_neg()); }
    }
    !crc
}

fn pdfship_resname_prefix(job_id: &[u8]) -> [u8; 6] {
    const NAME_STR: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
    let (mut crc, mut prefix) = (pdfship_crc32(job_id) as usize, [0u8; 6]);
    for c in &mut prefix { *c = NAME_STR[crc % NAME_STR.len()]; crc /= NAME_STR.len(); }
    prefix
}

fn pdfship_id_hex(parts: &[&[u8]]) -> Vec<u8> {
    let mut m = rstex_pdfio::Md5::new();
    for p in parts { m.update(p); }
    let mut h = Vec::with_capacity(32);
    rstex_pdfio::write_hex(&mut h, &m.finish());
    h
}

impl Tex {
    /// §1618-1619: expand write tokens into `def_ref`.
    fn pdfship_expand_write_toks(&mut self, p: i32) {
        let q = self.tok_two(RIGHT_BRACE_TOKEN + b'}' as i32, END_WRITE_TOKEN);
        self.ins_list(q);
        self.begin_token_list(self.write_tokens(p), WRITE_TEXT);
        let q = self.tok_one(LEFT_BRACE_TOKEN + b'{' as i32);
        self.ins_list(q);
        let old_mode = self.mode();
        self.set_mode(0);
        self.cur_cs = self.write_loc;
        self.scan_toks(false, true);
        self.set_mode(old_mode);
        self.get_token();
        if self.cur_tok != END_WRITE_TOKEN {
            self.print_err_s(b"Unbalanced write command");
            self.help(&[b"On this page there's a \\write with fewer real {'s than }'s.", b"I can't handle that very well; good luck."]);
            self.error();
            loop { self.get_token(); if self.cur_tok == END_WRITE_TOKEN { break; } }
        }
        self.end_token_list();
    }

    fn pdfship_emit_toks_literal(&mut self, p: i32, is_late: bool, direct_toks: i32, mode: i32, warn: bool) {
        let old_setting = self.selector;
        let h = if is_late { self.pdfship_expand_write_toks(p); self.def_ref } else { direct_toks };
        self.selector = NEW_STRING;
        self.show_token_list(h + 1, NULL, self.pool_size - self.pool_ptr);
        self.selector = old_setting;
        let s = self.make_string();
        self.literal(s, mode, warn);
        self.flush_str(s);
        if is_late { self.flush_ref(self.def_ref); }
    }

    /// §727
    pub fn pdf_out_literal(&mut self, p: i32) {
        self.pdfship_emit_toks_literal(p, self.subtype(p) == PDF_LATELITERAL_NODE, self.pdf_literal_data(p), self.pdf_literal_mode(p), false);
    }

    /// §727
    pub fn pdf_out_colorstack(&mut self, p: i32) {
        let (cmd, stack_no) = (self.pdf_colorstack_cmd(p), self.pdf_colorstack_stack(p));
        if stack_no >= self.colorstackused() {
            self.print_nl_s(b""); self.print_s(b"Color stack "); self.print_int(stack_no);
            self.print_s(b" is not initialized for use!"); self.print_nl_s(b"");
            return;
        }
        let literal_mode = match cmd {
            COLORSTACK_SET | COLORSTACK_PUSH => {
                let old_setting = self.selector;
                self.selector = NEW_STRING;
                self.show_token_list(self.pdf_colorstack_data(p) + 1, NULL, self.pool_size - self.pool_ptr);
                self.selector = old_setting;
                let s = self.make_string();
                let mode = if cmd == COLORSTACK_SET { self.colorstackset(stack_no, s) } else { self.colorstackpush(stack_no, s) };
                if self.length(s) > 0 { self.literal(s, mode, false); }
                self.flush_str(s);
                return;
            }
            COLORSTACK_POP => self.colorstackpop(stack_no),
            COLORSTACK_CURRENT => self.colorstackcurrent(stack_no),
            _ => self.confusion(b"pdfcolorstack"),
        };
        if self.cur_length() > 0 {
            let s = self.make_string();
            self.literal(s, literal_mode, false);
            self.flush_str(s);
        }
    }

    /// §727
    pub fn pdf_out_colorstack_startpage(&mut self) {
        for i in 0..self.colorstackused() {
            if self.colorstackskippagestart(i) == 0 {
                let literal_mode = self.colorstackcurrent(i);
                if self.cur_length() > 0 {
                    let s = self.make_string();
                    self.literal(s, literal_mode, false);
                    self.flush_str(s);
                }
            }
        }
    }

    /// §727
    pub fn pdf_out_setmatrix(&mut self, p: i32) {
        let old_setting = self.selector;
        self.selector = NEW_STRING;
        self.show_token_list(self.pdf_setmatrix_data(p) + 1, NULL, self.pool_size - self.pool_ptr);
        self.selector = old_setting;
        self.str_room(7);
        self.str_pool.put(self.pool_ptr, 0);
        if self.pdfsetmatrix(self.str_start[self.str_ptr], self.cur_h, self.cur_page_height - self.cur_v) == 1 {
            self.str_room(7);
            for &c in b" 0 0 cm" { self.append_char(c as i32); }
            let s = self.make_string();
            self.literal(s, SET_ORIGIN, false);
            self.flush_str(s);
        } else {
            self.pdf_error(b"\\pdfsetmatrix", b"Unrecognized format.");
        }
    }

    /// §727
    pub fn pdf_out_save(&mut self, _p: i32) {
        self.checkpdfsave(self.cur_h, self.cur_v);
        self.literal(b'q' as i32, SET_ORIGIN, false);
    }

    /// §727
    pub fn pdf_out_restore(&mut self, _p: i32) {
        self.checkpdfrestore(self.cur_h, self.cur_v);
        self.literal(b'Q' as i32, SET_ORIGIN, false);
    }

    /// §727
    pub fn pdf_special(&mut self, p: i32) {
        self.pdfship_emit_toks_literal(p, self.subtype(p) == LATESPECIAL_NODE, self.write_tokens(p), SCAN_SPECIAL, true);
    }

    /// §727
    pub fn pdf_print_toks_ln(&mut self, p: i32) {
        let s = self.tokens_to_string(p);
        if self.length(s) > 0 { self.pdf_print_ln(s); }
        self.flush_str(s);
    }

    fn pdfship_save_pos(&mut self) {
        self.pdf_last_x_pos = self.cur_h;
        self.pdf_last_y_pos = if self.is_shipping_page { self.cur_page_height - self.cur_v } else { self.pdf_xform_height + self.pdf_xform_depth - self.cur_v };
    }

    fn pdfship_common_whatsit(&mut self, p: i32) -> bool {
        match self.subtype(p) {
            PDF_LITERAL_NODE | PDF_LATELITERAL_NODE => self.pdf_out_literal(p),
            PDF_COLORSTACK_NODE => self.pdf_out_colorstack(p),
            PDF_SETMATRIX_NODE => self.pdf_out_setmatrix(p),
            PDF_SAVE_NODE => self.pdf_out_save(p),
            PDF_RESTORE_NODE => self.pdf_out_restore(p),
            PDF_REFOBJ_NODE => self.pdf_obj_list = self.append_ptr(self.pdf_obj_list, self.pdf_obj_objnum(p)),
            PDF_SAVE_POS_NODE => self.pdfship_save_pos(),
            SPECIAL_NODE | LATESPECIAL_NODE => self.pdf_special(p),
            PDF_SNAP_REF_POINT_NODE => { self.pdf_snapx_refpos = self.cur_h; self.pdf_snapy_refpos = self.cur_v; }
            PDF_INTERWORD_SPACE_ON_NODE => self.gen_faked_interword_space = true,
            PDF_INTERWORD_SPACE_OFF_NODE => self.gen_faked_interword_space = false,
            PDF_FAKE_SPACE_NODE => self.pdf_insert_fake_space(),
            PDF_RUNNING_LINK_OFF_NODE => self.gen_running_link = false,
            PDF_RUNNING_LINK_ON_NODE => self.gen_running_link = true,
            _ => return false,
        }
        true
    }

    fn pdfship_leader_pos(&mut self, p: i32, mut pos: i32, origin: i32, span: i32, unit: i32) -> (i32, i32) {
        let mut lx = 0;
        if self.subtype(p) == A_LEADERS {
            let save = pos;
            pos = origin.wrapping_add(unit.wrapping_mul(pos.wrapping_sub(origin) / unit));
            if pos < save { pos = pos.wrapping_add(unit); }
        } else {
            self.lq = span / unit;
            self.lr = span % unit;
            if self.subtype(p) == C_LEADERS {
                pos = pos.wrapping_add(self.lr / 2);
            } else {
                lx = self.lr / (self.lq + 1);
                pos = pos.wrapping_add(self.lr.wrapping_sub(self.lq.wrapping_sub(1).wrapping_mul(lx)) / 2);
            }
        }
        (pos, lx)
    }

    /// §729
    pub fn pdf_hlist_out(&mut self) {
        let (mut cur_g, mut cur_glue) = (0i32, 0.0f64);
        let this_box = self.temp_ptr;
        let (g_order, g_sign) = (self.glue_order(this_box), self.glue_sign(this_box));
        let mut p = self.list_ptr(this_box);
        self.cur_s += 1;
        let base_line = self.cur_v;
        let mut prev_p = this_box + LIST_OFFSET;
        if self.eTeX_ex() {
            self.put_LR(BEFORE);
            if self.box_lr(this_box) == DLIST {
                if self.cur_dir == RIGHT_TO_LEFT {
                    self.cur_dir = LEFT_TO_RIGHT;
                    self.cur_h = self.cur_h.wrapping_sub(self.width(this_box));
                } else {
                    self.set_box_lr(this_box, 0);
                }
            }
            if self.cur_dir == RIGHT_TO_LEFT && self.box_lr(this_box) != REVERSED {
                let save_h = self.cur_h;
                self.temp_ptr = p;
                p = self.new_kern(0);
                self.set_sync_tag(p + MEDIUM_NODE_SIZE, 0);
                self.set_link(prev_p, p);
                self.cur_h = 0;
                let r = self.reverse(this_box, NULL, &mut cur_g, &mut cur_glue);
                self.set_link(p, r);
                self.set_width(p, self.cur_h.wrapping_neg());
                self.cur_h = save_h;
                self.set_box_lr(this_box, REVERSED);
            }
        }
        let mut left_edge = self.cur_h;
        for i in 1..=self.pdf_link_stack_ptr {
            debug_assert!(self.is_running(self.pdf_width(self.pdf_link_stack[i].link_node)));
            if self.pdf_link_stack[i].nesting_level == self.cur_s && self.gen_running_link {
                self.append_link(this_box, left_edge, base_line, i);
            }
        }
        self.synctex_hlist(this_box);
        while p != NULL {
            'reswitch: loop {
                if self.is_char_node(p) {
                    loop {
                        let f = self.font(p);
                        // Batched emission for steady-state same-font text runs.
                        if self.pdf_doing_string && self.pdf_doing_text && f == self.pdf_f
                            && !self.gen_faked_interword_space && !self.pdf_os_mode && !self.pdf_buf_is_os
                            && self.pdf_font_type[f] == REAL_FONT_TYPE && self.isscalable(f)
                            && abs(self.cur_v.wrapping_sub(self.pdf_v)) < self.min_bp_val
                        {
                            let (tm_a, m) = (self.get_font_auto_expand_ratio(f), self.pdf_font_size[f]);
                            let t = (1000 + tm_a) as i64;
                            if tm_a == self.pdf_cur_Tm_a && m > 0 && m < MAX_INTEGER / 10 && (tm_a == 0 || t > 0) {
                                let (magic, shift) = if tm_a == 0 { self.host.hv.pdfout.div_magic(m) } else { (0, 0) };
                                let (bc, ec, char_base, width_base) = (self.font_bc[f], self.font_ec[f], self.char_base[f], self.width_base[f]);
                                let (pdf_buf_limit, tj_start_h) = (self.pdf_buf_size - 12, self.pdf_tj_start_h);
                                let key_hi = ((tm_a as u32 as u64) << 32) | ((f as u64 + 1) << 8);
                                let (f_mul_43, no_arith_err, synctex_off, etex_ex) = (f.wrapping_mul(43), !self.arith_error, self.synctex() == 0, self.eTeX_ex());
                                let glue_set = self.glue_set(this_box);
                                let (mut cur_h, mut pdf_delta_h, mut pdf_ptr) = (self.cur_h, self.pdf_delta_h, self.pdf_ptr);
                                let (mut emitted, mut last_c, mut last_s, mut last_s_out, mut last_scaled_out) =
                                    (false, self.c, self.adv_char_width_s, self.adv_char_width_s_out, self.scaled_out);
                                let (mut last_g, mut last_p): (Option<(i32, i32)>, i32) = (None, 0);
                                let buf = self.pdf_op_buf.as_mut_slice();
                                let char_used = self.pdf_char_used[f].as_mut_slice();
                                let adv_memo = self.v_pdfout.adv_memo.as_mut_slice();
                                let (font_info, mem) = (&self.font_info, &mut self.mem);
                                loop {
                                    let (node, next_p, is_lig) = if p >= MEM_SPLIT {
                                        let n = mem[p];
                                        (n, n.rh(), false)
                                    } else if synctex_off && p != NULL {
                                        let n = mem[p];
                                        let ty = n.b0();
                                        if ty == GLUE_NODE && n.b1() < A_LEADERS {
                                            let g = mem[p + 1].lh();
                                            let converted = (g_sign == STRETCHING && mem[g].b0() == g_order)
                                                || (g_sign == SHRINKING && mem[g].b1() == g_order);
                                            if etex_ex && converted && mem[g].rh() == NULL { break; }
                                            let mut rw = mem[g + WIDTH_OFFSET].sc().wrapping_sub(cur_g);
                                            if converted {
                                                if g_sign == STRETCHING { cur_glue += mem[g + 2].sc() as f64; }
                                                else { cur_glue -= mem[g + 3].sc() as f64; }
                                                cur_g = round(vet_glue(glue_set * cur_glue));
                                            }
                                            rw = rw.wrapping_add(cur_g);
                                            if etex_ex && converted {
                                                let rc = mem[g].rh();
                                                mem[g].set_rh(rc - 1);
                                                mem[p].set_b0(KERN_NODE);
                                                mem[p + WIDTH_OFFSET].set_sc(rw);
                                            }
                                            cur_h = cur_h.wrapping_add(rw);
                                            last_g = Some((g, rw));
                                            last_p = p;
                                            p = n.rh();
                                            continue;
                                        } else if ty == KERN_NODE {
                                            cur_h = cur_h.wrapping_add(mem[p + WIDTH_OFFSET].sc());
                                            last_p = p;
                                            p = n.rh();
                                            continue;
                                        } else if ty == LIGATURE_NODE {
                                            let lw = mem[p + 1];
                                            if lw.b0() != f { break; }
                                            (lw, n.rh(), true)
                                        } else { break; }
                                    } else { break; };
                                    if node.b0() != f { break; }
                                    let c = node.b1();
                                    if c < bc || c > ec { break; }
                                    let ci = font_info[char_base + c].qqqq();
                                    if ci.b0 <= MIN_QUARTERWORD || pdf_ptr > pdf_buf_limit { break; }
                                    let dx = cur_h.wrapping_sub(tj_start_h.wrapping_add(pdf_delta_h));
                                    let x = (dx as i64).abs();
                                    let small = if tm_a == 0 { 2000 * x < m as i64 } else { 2000 * (x * 1000 + t) < m as i64 * t };
                                    let tj_adj = if small {
                                        None
                                    } else if tm_a == 0 && dx != i32::MIN {
                                        let (neg, ua) = (dx < 0, dx.unsigned_abs() as u64);
                                        let prod = ua * 1000;
                                        let mut q = ((prod as u128 * magic as u128) >> shift) as u64;
                                        let mut r = (prod - q * m as u64) as i32;
                                        if 2 * r >= m { q += 1; r -= m; }
                                        if q >= 0o100000 { break; }
                                        let s_out = wrap32(if neg { -(ua as i64 - (r / 1_000) as i64) } else { ua as i64 - (r / 1_000) as i64 });
                                        Some((neg, q as u32, s_out))
                                    } else { break; };
                                    let w = font_info[width_base + ci.b0].sc();
                                    let key = key_hi | c as u64;
                                    let slot = 2 * ((f_mul_43 + c) as usize & (crate::pdfout::ADV_MEMO_SIZE - 1));
                                    let (s, s_out, miss_scaled_out) = if adv_memo[slot] == key {
                                        let v = adv_memo[slot + 1];
                                        ((v >> 32) as i32, v as i32, None)
                                    } else if tm_a == 0 && w != i32::MIN {
                                        let (wneg, wa) = (w < 0, w.unsigned_abs() as u64);
                                        let prod = wa * 10_000;
                                        let mut q = ((prod as u128 * magic as u128) >> shift) as u64;
                                        let mut r = (prod - q * m as u64) as i32;
                                        if 2 * r >= m { q += 1; r -= m; }
                                        let s = wrap32(if wneg { -(q as i64) } else { q as i64 });
                                        let s_out = wrap32(if wneg { -(wa as i64 - (r / 10_000) as i64) } else { wa as i64 - (r / 10_000) as i64 });
                                        if no_arith_err {
                                            adv_memo[slot] = key;
                                            adv_memo[slot + 1] = ((s as u32 as u64) << 32) | s_out as u32 as u64;
                                        }
                                        (s, s_out, Some(s_out))
                                    } else { break; };
                                    if is_lig { mem[LIG_TRICK] = node; mem[LIG_TRICK].set_rh(next_p); }
                                    if let Some((neg, q_abs, tj_s_out)) = tj_adj {
                                        let mut pu = pdf_ptr as usize;
                                        buf[pu] = b')'; pu += 1;
                                        if !neg { buf[pu] = b'-'; pu += 1; }
                                        pu += crate::pdfout::pdfout_write_u32_5(&mut buf[pu..], q_abs);
                                        buf[pu] = b'(';
                                        pdf_ptr = (pu + 1) as i32;
                                        pdf_delta_h = pdf_delta_h.wrapping_add(tj_s_out);
                                        last_scaled_out = tj_s_out;
                                    } else { last_scaled_out = 0; }
                                    if let Some(ms) = miss_scaled_out { last_scaled_out = ms; }
                                    let cu = c as usize;
                                    char_used[cu >> 3] |= 1u8 << (cu & 7);
                                    let pu = pdf_ptr as usize;
                                    if c <= 32 || c == 92 || c == 40 || c == 41 || c > 127 {
                                        buf[pu] = b'\\';
                                        buf[pu + 1] = b'0' + ((c >> 6) & 7) as u8;
                                        buf[pu + 2] = b'0' + ((c >> 3) & 7) as u8;
                                        buf[pu + 3] = b'0' + (c & 7) as u8;
                                        pdf_ptr += 4;
                                    } else { buf[pu] = c as u8; pdf_ptr += 1; }
                                    pdf_delta_h = pdf_delta_h.wrapping_add(s_out);
                                    cur_h = cur_h.wrapping_add(w);
                                    emitted = true;
                                    last_c = c; last_s = s; last_s_out = s_out; last_p = p;
                                    p = next_p;
                                }
                                if emitted {
                                    self.f = f; self.c = last_c; self.cur_h = cur_h;
                                    self.pdf_delta_h = pdf_delta_h; self.pdf_ptr = pdf_ptr;
                                    self.adv_char_width_s = last_s; self.adv_char_width_s_out = last_s_out;
                                    self.scaled_out = last_scaled_out;
                                    if let Some((g, rw)) = last_g { self.g = g; self.rule_wd = rw; }
                                    prev_p = if last_p == LIG_TRICK { self.mem[prev_p].rh() } else { last_p };
                                    if !self.is_char_node(p) { break; }
                                    if self.font(p) != f { continue; }
                                }
                            }
                        }
                        let c = self.character(p);
                        self.f = f; self.c = c;
                        if self.font_bc[f] <= c && c <= self.font_ec[f] {
                            let ci = self.orig_char_info(f, c);
                            if self.char_exists(ci) {
                                self.output_one_char(f, c);
                                self.cur_h = self.cur_h.wrapping_add(self.char_width(f, ci));
                            }
                        }
                        prev_p = self.link(prev_p);
                        p = self.link(p);
                        if !self.is_char_node(p) { break; }
                    }
                    self.synctex_current();
                    break 'reswitch;
                }
                'next_p: {
                    'move_past: {
                        'fin_rule: {
                            match self.ty(p) {
                                HLIST_NODE | VLIST_NODE => {
                                    if self.list_ptr(p) == NULL {
                                        if self.ty(p) == VLIST_NODE { self.synctex_void_vlist(p, this_box); }
                                        else { self.synctex_void_hlist(p, this_box); }
                                        self.cur_h = self.cur_h.wrapping_add(self.width(p));
                                    } else {
                                        self.cur_v = base_line.wrapping_add(self.shift_amount(p));
                                        self.temp_ptr = p;
                                        let edge = self.cur_h.wrapping_add(self.width(p));
                                        if self.cur_dir == RIGHT_TO_LEFT { self.cur_h = edge; }
                                        if self.ty(p) == VLIST_NODE { self.pdf_vlist_out(); } else { self.pdf_hlist_out(); }
                                        self.cur_h = edge;
                                        self.cur_v = base_line;
                                    }
                                }
                                RULE_NODE => {
                                    self.rule_ht = self.height(p); self.rule_dp = self.depth(p); self.rule_wd = self.width(p);
                                    break 'fin_rule;
                                }
                                WHATSIT_NODE if !self.pdfship_common_whatsit(p) => match self.subtype(p) {
                                    PDF_REFXFORM_NODE => {
                                        self.cur_v = base_line;
                                        let edge = self.cur_h;
                                        self.out_form(p);
                                        self.cur_h = edge.wrapping_add(self.pdf_width(p));
                                        self.cur_v = base_line;
                                    }
                                    PDF_REFXIMAGE_NODE => {
                                        self.cur_v = base_line.wrapping_add(self.pdf_depth(p));
                                        let edge = self.cur_h;
                                        self.out_image(p);
                                        self.cur_h = edge.wrapping_add(self.pdf_width(p));
                                        self.cur_v = base_line;
                                    }
                                    PDF_ANNOT_NODE => self.do_annot(p, this_box, left_edge, base_line),
                                    PDF_START_LINK_NODE => self.do_link(p, this_box, left_edge, base_line),
                                    PDF_END_LINK_NODE => self.end_link(),
                                    PDF_DEST_NODE => self.do_dest(p, this_box, left_edge, base_line),
                                    PDF_THREAD_NODE => self.do_thread(p, this_box, left_edge, base_line),
                                    PDF_START_THREAD_NODE => self.pdf_error(b"ext4", b"\\pdfstartthread ended up in hlist"),
                                    PDF_END_THREAD_NODE => self.pdf_error(b"ext4", b"\\pdfendthread ended up in hlist"),
                                    PDF_SNAPY_COMP_NODE | PDF_SNAPY_NODE => {}
                                    _ => self.out_what(p),
                                },
                                GLUE_NODE => {
                                    self.round_glue(p, this_box, g_sign, g_order, &mut cur_g, &mut cur_glue);
                                    if self.eTeX_ex() {
                                        let g = self.g;
                                        if (g_sign == STRETCHING && self.stretch_order(g) == g_order)
                                            || (g_sign == SHRINKING && self.shrink_order(g) == g_order)
                                        {
                                            self.fast_delete_glue_ref(g);
                                            if self.subtype(p) < A_LEADERS {
                                                self.set_ty(p, KERN_NODE);
                                                self.set_width(p, self.rule_wd);
                                            } else {
                                                let ng = self.get_node(GLUE_SPEC_SIZE);
                                                self.g = ng;
                                                self.set_stretch_order(ng, FILLL + 1); self.set_shrink_order(ng, FILLL + 1);
                                                self.set_width(ng, self.rule_wd); self.set_stretch(ng, 0); self.set_shrink(ng, 0);
                                                self.set_glue_ptr(p, ng);
                                            }
                                        }
                                    }
                                    if self.subtype(p) >= A_LEADERS {
                                        let leader_box = self.leader_ptr(p);
                                        if self.ty(leader_box) == RULE_NODE {
                                            self.rule_ht = self.height(leader_box); self.rule_dp = self.depth(leader_box);
                                            break 'fin_rule;
                                        }
                                        let leader_wd = self.width(leader_box);
                                        if leader_wd > 0 && self.rule_wd > 0 {
                                            self.rule_wd = self.rule_wd.wrapping_add(10);
                                            if self.cur_dir == RIGHT_TO_LEFT { self.cur_h = self.cur_h.wrapping_sub(10); }
                                            let edge = self.cur_h.wrapping_add(self.rule_wd);
                                            let (pos, lx) = self.pdfship_leader_pos(p, self.cur_h, left_edge, self.rule_wd, leader_wd);
                                            self.cur_h = pos;
                                            while self.cur_h.wrapping_add(leader_wd) <= edge {
                                                self.cur_v = base_line.wrapping_add(self.shift_amount(leader_box));
                                                let save_h = self.cur_h;
                                                self.temp_ptr = leader_box;
                                                if self.cur_dir == RIGHT_TO_LEFT { self.cur_h = self.cur_h.wrapping_add(leader_wd); }
                                                let outer = self.doing_leaders;
                                                self.doing_leaders = true;
                                                if self.ty(leader_box) == VLIST_NODE { self.pdf_vlist_out(); } else { self.pdf_hlist_out(); }
                                                self.doing_leaders = outer;
                                                self.cur_v = base_line;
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
                                                self.temp_ptr = self.link(p);
                                                self.rule_wd = self.width(p);
                                                self.free_node(p, MEDIUM_NODE_SIZE);
                                                self.cur_dir = self.reflected();
                                                p = self.new_edge(self.cur_dir, self.rule_wd);
                                                self.set_link(prev_p, p);
                                                self.cur_h = self.cur_h.wrapping_sub(left_edge).wrapping_add(self.rule_wd);
                                                let e = self.new_edge(self.reflected(), 0);
                                                let r = self.reverse(this_box, e, &mut cur_g, &mut cur_glue);
                                                self.set_link(p, r);
                                                self.set_edge_dist(p, self.cur_h);
                                                self.cur_dir = self.reflected();
                                                self.cur_h = save_h;
                                                continue 'reswitch;
                                            }
                                        }
                                        self.set_ty(p, KERN_NODE);
                                    }
                                    self.cur_h = self.cur_h.wrapping_add(self.width(p));
                                }
                                LIGATURE_NODE => {
                                    self.mem[LIG_TRICK] = self.mem[self.lig_char(p)];
                                    self.set_link(LIG_TRICK, self.link(p));
                                    p = LIG_TRICK;
                                    continue 'reswitch;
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
                            self.cur_v = base_line.wrapping_add(self.rule_dp);
                            self.pdf_set_rule(self.cur_h, self.cur_v, self.rule_wd, self.rule_ht);
                            self.cur_v = base_line;
                        }
                    }
                    self.cur_h = self.cur_h.wrapping_add(self.rule_wd);
                    self.synctex_horizontal_rule_or_glue(p, this_box);
                }
                prev_p = p;
                p = self.link(p);
                break 'reswitch;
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
        self.cur_s -= 1;
    }

    /// §738
    pub fn pdf_vlist_out(&mut self) {
        let (mut cur_g, mut cur_glue) = (0i32, 0.0f64);
        let this_box = self.temp_ptr;
        let (g_order, g_sign) = (self.glue_order(this_box), self.glue_sign(this_box));
        let mut p = self.list_ptr(this_box);
        self.cur_s += 1;
        let left_edge = self.cur_h;
        self.synctex_vlist(this_box);
        self.cur_v = self.cur_v.wrapping_sub(self.height(this_box));
        let top_edge = self.cur_v;
        if self.last_thread != NULL && self.is_running(self.pdf_thread_dp) && self.pdf_thread_level == self.cur_s {
            self.append_thread(this_box, left_edge, top_edge + self.height(this_box));
        }
        while p != NULL {
            if self.is_char_node(p) { self.confusion(b"pdfvlistout"); }
            'next_p: {
                'move_past: {
                    'fin_rule: {
                        match self.ty(p) {
                            HLIST_NODE | VLIST_NODE => {
                                self.cur_v = self.cur_v.wrapping_add(self.height(p));
                                if self.list_ptr(p) == NULL {
                                    if self.ty(p) == VLIST_NODE { self.synctex_void_vlist(p, this_box); }
                                    else { self.synctex_void_hlist(p, this_box); }
                                    self.cur_v = self.cur_v.wrapping_add(self.depth(p));
                                } else {
                                    let save_v = self.cur_v;
                                    self.cur_h = if self.cur_dir == RIGHT_TO_LEFT {
                                        left_edge.wrapping_sub(self.shift_amount(p))
                                    } else {
                                        left_edge.wrapping_add(self.shift_amount(p))
                                    };
                                    self.temp_ptr = p;
                                    if self.ty(p) == VLIST_NODE { self.pdf_vlist_out(); } else { self.pdf_hlist_out(); }
                                    self.cur_v = save_v.wrapping_add(self.depth(p));
                                    self.cur_h = left_edge;
                                }
                            }
                            RULE_NODE => {
                                self.rule_ht = self.height(p); self.rule_dp = self.depth(p); self.rule_wd = self.width(p);
                                break 'fin_rule;
                            }
                            WHATSIT_NODE if !self.pdfship_common_whatsit(p) => match self.subtype(p) {
                                PDF_REFXFORM_NODE => {
                                    self.cur_v = self.cur_v.wrapping_add(self.pdf_height(p));
                                    let save_v = self.cur_v;
                                    self.cur_h = left_edge;
                                    self.out_form(p);
                                    self.cur_v = save_v.wrapping_add(self.pdf_depth(p));
                                    self.cur_h = left_edge;
                                }
                                PDF_REFXIMAGE_NODE => {
                                    self.cur_v = self.cur_v.wrapping_add(self.pdf_height(p)).wrapping_add(self.pdf_depth(p));
                                    let save_v = self.cur_v;
                                    self.cur_h = left_edge;
                                    self.out_image(p);
                                    self.cur_v = save_v;
                                    self.cur_h = left_edge;
                                }
                                PDF_ANNOT_NODE => self.do_annot(p, this_box, left_edge, top_edge + self.height(this_box)),
                                PDF_START_LINK_NODE => self.pdf_error(b"ext4", b"\\pdfstartlink ended up in vlist"),
                                PDF_END_LINK_NODE => self.pdf_error(b"ext4", b"\\pdfendlink ended up in vlist"),
                                PDF_DEST_NODE => self.do_dest(p, this_box, left_edge, top_edge + self.height(this_box)),
                                PDF_THREAD_NODE | PDF_START_THREAD_NODE => self.do_thread(p, this_box, left_edge, top_edge + self.height(this_box)),
                                PDF_END_THREAD_NODE => self.end_thread(),
                                PDF_SNAPY_COMP_NODE => self.do_snapy_comp(p, this_box),
                                PDF_SNAPY_NODE => self.do_snapy(p),
                                _ => self.out_what(p),
                            },
                            GLUE_NODE => {
                                let g = self.glue_ptr(p);
                                self.g = g;
                                self.rule_ht = self.width(g).wrapping_sub(cur_g);
                                if g_sign != NORMAL {
                                    if g_sign == STRETCHING && self.stretch_order(g) == g_order {
                                        cur_glue += self.stretch(g) as f64;
                                        cur_g = round(vet_glue(self.glue_set(this_box) * cur_glue));
                                    } else if g_sign != STRETCHING && self.shrink_order(g) == g_order {
                                        cur_glue -= self.shrink(g) as f64;
                                        cur_g = round(vet_glue(self.glue_set(this_box) * cur_glue));
                                    }
                                }
                                self.rule_ht = self.rule_ht.wrapping_add(cur_g);
                                if self.subtype(p) >= A_LEADERS {
                                    let leader_box = self.leader_ptr(p);
                                    if self.ty(leader_box) == RULE_NODE {
                                        self.rule_wd = self.width(leader_box); self.rule_dp = 0;
                                        break 'fin_rule;
                                    }
                                    let leader_ht = self.height(leader_box) + self.depth(leader_box);
                                    if leader_ht > 0 && self.rule_ht > 0 {
                                        self.rule_ht = self.rule_ht.wrapping_add(10);
                                        let edge = self.cur_v.wrapping_add(self.rule_ht);
                                        let (pos, lx) = self.pdfship_leader_pos(p, self.cur_v, top_edge, self.rule_ht, leader_ht);
                                        self.cur_v = pos;
                                        while self.cur_v.wrapping_add(leader_ht) <= edge {
                                            self.cur_h = if self.cur_dir == RIGHT_TO_LEFT {
                                                left_edge.wrapping_sub(self.shift_amount(leader_box))
                                            } else {
                                                left_edge.wrapping_add(self.shift_amount(leader_box))
                                            };
                                            self.cur_v = self.cur_v.wrapping_add(self.height(leader_box));
                                            let save_v = self.cur_v;
                                            self.temp_ptr = leader_box;
                                            let outer = self.doing_leaders;
                                            self.doing_leaders = true;
                                            if self.ty(leader_box) == VLIST_NODE { self.pdf_vlist_out(); } else { self.pdf_hlist_out(); }
                                            self.doing_leaders = outer;
                                            self.cur_h = left_edge;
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
                        self.pdf_set_rule(self.cur_h, self.cur_v, self.rule_wd, self.rule_ht);
                        self.cur_h = left_edge;
                    }
                    break 'next_p;
                }
                self.cur_v = self.cur_v.wrapping_add(self.rule_ht);
            }
            p = self.link(p);
        }
        self.synctex_tsilv(this_box);
        self.cur_s -= 1;
    }

    /// §747
    pub fn fix_pdfoutput(&mut self) {
        if !self.fixed_pdfoutput_set {
            self.fixed_pdfoutput = self.pdf_output();
            self.fixed_pdfoutput_set = true;
        } else if self.fixed_pdfoutput != self.pdf_output() {
            self.pdf_error(b"setup", b"\\pdfoutput can only be changed before anything is written to the output");
        }
        if self.fixed_pdfoutput_set { self.fix_pdf_draftmode(); }
    }

    /// §748
    pub fn fix_pdf_draftmode(&mut self) {
        if !self.fixed_pdf_draftmode_set {
            self.fixed_pdf_draftmode = self.pdf_draftmode();
            self.fixed_pdf_draftmode_set = true;
        } else if self.fixed_pdf_draftmode != self.pdf_draftmode() {
            self.pdf_error(b"setup", b"\\pdfdraftmode can only be changed before anything is written to the output");
        }
        if self.fixed_pdf_draftmode_set && self.fixed_pdf_draftmode > 0 {
            self.fixed_pdf_draftmode_set = true;
            self.set_pdf_compress_level(0);
            self.fixed_pdf_objcompresslevel = 0;
        }
    }

    /// §749. Strict `<` intentionally excludes a match at the very end of `t`.
    pub fn substr_of_str(&mut self, s: &[u8], t: i32) -> bool {
        let mut k = self.str_start[t];
        'next: while k < self.str_start[t + 1] - s.len() as i32 {
            for (i, &c) in s.iter().enumerate() {
                if c as i32 != self.str_pool.at(k + i as i32) { k += 1; continue 'next; }
            }
            return true;
        }
        false
    }

    fn pdfship_print_ref_list(&mut self, mut k: i32) {
        while k != NULL {
            self.pdf_print_int(self.info(k));
            self.pdf_print_s(b" 0 R ");
            k = self.link(k);
        }
    }

    fn pdfship_print_xobj_list(&mut self, mut k: i32, prefix: &[u8], is_image: bool) {
        while k != NULL {
            self.pdf_print_s(prefix);
            self.pdf_print_int(self.obj_info(self.info(k)));
            self.pdf_print_resname_prefix();
            self.pdf_out(b' ' as i32);
            self.pdf_print_int(self.info(k));
            self.pdf_print_s(b" 0 R ");
            if is_image { self.update_image_procset(self.obj_ximage_data(self.info(k))); }
            k = self.link(k);
        }
    }

    /// §750
    pub fn pdf_ship_out(&mut self, p: i32, shipping_page: bool) {
        if self.tracing_output() > 0 {
            self.print_nl_s(b""); self.print_ln(); self.print_s(b"Completed box being shipped out");
        }
        if !self.init_pdf_output {
            self.check_pdfversion();
            self.prepare_mag();
            self.fixed_decimal_digits = self.fix_int(self.pdf_decimal_digits(), 0, 4);
            self.min_bp_val = self.divide_scaled(self.one_hundred_bp, self.ten_pow[self.fixed_decimal_digits + 2], 0);
            if self.pdf_pk_resolution() == 0 { self.set_pdf_pk_resolution(self.pk_dpi); }
            self.fixed_pk_resolution = self.fix_int(self.pdf_pk_resolution(), 72, 8000);
            self.pk_scale_factor = self.divide_scaled(72, self.fixed_pk_resolution, 5 + self.fixed_decimal_digits);
            if self.pdf_pk_mode() != NULL {
                let s = self.tokens_to_string(self.pdf_pk_mode());
                let mode = self.make_cstring(s);
                self.kpse_init_prog(b"PDFTEX", self.fixed_pk_resolution, &mode, b"");
                self.flush_string();
            } else {
                self.kpse_init_prog(b"PDFTEX", self.fixed_pk_resolution, b"", b"");
            }
            self.kpse_set_program_enabled(rstex_kpse::KPSE_PK_FORMAT, true, KPSE_SRC_COMPILE);
            self.set_job_id(self.year(), self.month(), self.day(), self.time());
            if self.pdf_unique_resname() > 0 && self.pdf_resname_prefix == 0 {
                self.pdf_resname_prefix = self.get_resname_prefix();
            }
            self.init_pdf_output = true;
        }
        self.is_shipping_page = shipping_page;
        if shipping_page {
            if self.term_offset > self.max_print_line - 9 { self.print_ln(); }
            else if self.term_offset > 0 || self.file_offset > 0 { self.print_char(b' ' as i32); }
            self.print_char(b'[' as i32);
            let mut j = 9;
            while self.count(j) == 0 && j > 0 { j -= 1; }
            for k in 0..=j {
                self.print_int(self.count(k));
                if k < j { self.print_char(b'.' as i32); }
            }
            self.update_terminal();
        }
        if self.tracing_output() > 0 {
            if shipping_page { self.print_char(b']' as i32); }
            self.begin_diagnostic(); self.show_box(p); self.end_diagnostic(true);
        }
        self.pdf_output_value = self.pdf_output();
        if shipping_page { self.synctex_sheet(self.mag()); } else { self.synctex_pdfxform(p); }
        'done: {
            let (ht, dp, wd) = (self.height(p) as i64, self.depth(p) as i64, self.width(p) as i64);
            if ht > MAX_DIMEN as i64 || dp > MAX_DIMEN as i64
                || self.held(ht + dp + self.v_offset() as i64) > MAX_DIMEN as i64
                || self.held(wd + self.h_offset() as i64) > MAX_DIMEN as i64
            {
                self.print_err_s(b"Huge page cannot be shipped out");
                self.help(&[b"The page just created is more than 18 feet tall or", b"more than 18 feet wide, so I suspect something went wrong."]);
                self.error();
                if self.tracing_output() <= 0 {
                    self.begin_diagnostic(); self.print_nl_s(b"The following box has been deleted:");
                    self.show_box(p); self.end_diagnostic(true);
                }
                break 'done;
            }
            if self.held(ht + dp + self.v_offset() as i64) > self.max_v as i64 { self.max_v = (ht + dp + self.v_offset() as i64) as i32; }
            if self.held(wd + self.h_offset() as i64) > self.max_h as i64 { self.max_h = (wd + self.h_offset() as i64) as i32; }
            self.fix_pdfoutput();
            self.temp_ptr = p;
            self.prepare_mag();
            let pdf_last_resources = self.pdf_new_objnum();
            self.pdf_page_group_val = 0;
            self.pdfship_reset_resource_lists();
            if !shipping_page {
                self.pdf_xform_width = self.width(p); self.pdf_xform_height = self.height(p); self.pdf_xform_depth = self.depth(p);
                self.pdf_begin_dict(self.pdf_cur_form, 0);
                self.pdf_last_stream = self.pdf_cur_form;
                self.cur_v = self.height(p); self.cur_h = 0;
                self.pdf_origin_h = 0; self.pdf_origin_v = self.pdf_xform_height.wrapping_add(self.pdf_xform_depth);
                self.pdf_print_ln_s(b"/Type /XObject");
                self.pdf_print_ln_s(b"/Subtype /Form");
                if self.obj_xform_attr(self.pdf_cur_form) != NULL {
                    let a = self.obj_xform_attr(self.pdf_cur_form);
                    self.pdf_print_toks_ln(a); self.delete_token_ref(a);
                    self.set_obj_xform_attr(self.pdf_cur_form, NULL);
                }
                self.pdf_print_s(b"/BBox [0 0 ");
                self.pdf_print_bp(self.pdf_xform_width);
                self.pdf_out(b' ' as i32);
                self.pdf_print_bp(self.pdf_xform_height + self.pdf_xform_depth);
                self.pdf_print_ln_s(b"]");
                self.pdf_print_ln_s(b"/FormType 1");
                self.pdf_print_ln_s(b"/Matrix [1 0 0 1 0 0]");
                self.pdf_indirect_ln(b"Resources", pdf_last_resources);
            } else {
                self.cur_h_offset = self.pdf_h_origin().wrapping_add(self.h_offset());
                self.cur_v_offset = self.pdf_v_origin().wrapping_add(self.v_offset());
                self.cur_page_width = if self.pdf_page_width() != 0 { self.pdf_page_width() } else { wrap32(wd + 2 * self.cur_h_offset as i64) };
                self.cur_page_height = if self.pdf_page_height() != 0 { self.pdf_page_height() } else { wrap32(ht + dp + 2 * self.cur_v_offset as i64) };
                self.pdf_last_page = self.get_obj(OBJ_TYPE_PAGE, self.total_pages + 1, false);
                self.set_obj_aux(self.pdf_last_page, 1);
                self.pdf_new_dict(OBJ_TYPE_OTHERS, 0, 0);
                self.pdf_last_stream = self.obj_ptr;
                self.cur_h = self.cur_h_offset;
                self.cur_v = wrap32(ht + self.cur_v_offset as i64);
                self.pdf_origin_h = 0; self.pdf_origin_v = self.cur_page_height;
                self.pdf_annot_list = NULL; self.pdf_link_list = NULL; self.pdf_dest_list = NULL; self.pdf_bead_list = NULL; self.last_thread = NULL;
            }
            self.pdf_begin_stream();
            if shipping_page {
                self.prepare_mag();
                if self.mag() != 1000 {
                    self.pdf_print_real(self.mag(), 3); self.pdf_print_s(b" 0 0 ");
                    self.pdf_print_real(self.mag(), 3); self.pdf_print_ln_s(b" 0 0 cm");
                }
            }
            self.pdfshipoutbegin(shipping_page);
            if shipping_page { self.pdf_out_colorstack_startpage(); }
            if self.ty(p) == VLIST_NODE { self.pdf_vlist_out(); } else { self.pdf_hlist_out(); }
            if shipping_page {
                self.total_pages += 1;
                if self.host.checkpoint.page.active { self.v_image.ck.page_due = true; }
            }
            self.cur_s = -1;
            self.pdf_end_text();
            self.pdfshipoutend(shipping_page);
            self.pdf_end_stream();
            if shipping_page {
                self.pdf_begin_dict(self.pdf_last_page, 1);
                self.pdf_print_ln_s(b"/Type /Page");
                self.pdf_indirect_ln(b"Contents", self.pdf_last_stream);
                self.pdf_indirect_ln(b"Resources", pdf_last_resources);
                let mut mediabox_given = false;
                if self.pdf_page_attr() != NULL {
                    let s = self.tokens_to_string(self.pdf_page_attr());
                    mediabox_given = self.substr_of_str(b"/MediaBox", s);
                    self.flush_str(s);
                }
                if !mediabox_given {
                    self.pdf_print_s(b"/MediaBox [0 0 ");
                    self.pdf_print_mag_bp(self.cur_page_width);
                    self.pdf_out(b' ' as i32);
                    self.pdf_print_mag_bp(self.cur_page_height);
                    self.pdf_print_ln_s(b"]");
                }
                if self.pdf_page_attr() != NULL { self.pdf_print_toks_ln(self.pdf_page_attr()); }
                if self.total_pages % PAGES_TREE_KIDS_MAX == 1 {
                    self.pdf_create_obj(OBJ_TYPE_PAGES, PAGES_TREE_KIDS_MAX);
                    self.pdf_last_pages = self.obj_ptr;
                }
                self.pdf_indirect_ln(b"Parent", self.pdf_last_pages);
                if self.pdf_page_group_val > 0 {
                    self.pdf_print_s(b"/Group "); self.pdf_print_int(self.pdf_page_group_val); self.pdf_print_ln_s(b" 0 R");
                }
                if self.pdf_annot_list != NULL || self.pdf_link_list != NULL {
                    self.pdf_print_s(b"/Annots [ ");
                    self.pdfship_print_ref_list(self.pdf_annot_list);
                    self.pdfship_print_ref_list(self.pdf_link_list);
                    self.pdf_print_ln_s(b"]");
                }
                if self.pdf_bead_list != NULL {
                    self.pdf_print_s(b"/B [ ");
                    self.pdfship_print_ref_list(self.pdf_bead_list);
                    self.pdf_print_ln_s(b"]");
                }
                self.pdf_end_dict();
            }
            let mut k = self.pdf_obj_list;
            while k != NULL { if !self.is_obj_written(self.info(k)) { self.pdf_write_obj(self.info(k)); } k = self.link(k); }
            let mut k = self.pdf_ximage_list;
            while k != NULL { if !self.is_obj_written(self.info(k)) { self.pdf_write_image(self.info(k)); } k = self.link(k); }
            let mut k = self.pdf_xform_list;
            while k != NULL {
                if !self.is_obj_written(self.info(k)) {
                    self.saved_pdf_cur_form = self.pdf_cur_form;
                    self.pdf_cur_form = self.info(k);
                    let saved = (self.pdf_font_list, self.pdf_obj_list, self.pdf_xform_list, self.pdf_ximage_list, self.pdf_text_procset, self.pdf_image_procset);
                    self.pdfship_reset_resource_lists();
                    self.pdf_ship_out(self.obj_xform_box(self.pdf_cur_form), false);
                    self.pdf_cur_form = self.saved_pdf_cur_form;
                    (self.pdf_font_list, self.pdf_obj_list, self.pdf_xform_list, self.pdf_ximage_list, self.pdf_text_procset, self.pdf_image_procset) = saved;
                }
                k = self.link(k);
            }
            if shipping_page {
                self.pdf_origin_h = 0; self.pdf_origin_v = self.cur_page_height;
                let mut k = self.pdf_annot_list;
                while k != NULL {
                    let i = self.obj_annot_ptr(self.info(k));
                    self.pdf_begin_dict(self.info(k), 1);
                    self.pdf_print_ln_s(b"/Type /Annot");
                    self.pdf_print_toks_ln(self.pdf_annot_data(i));
                    self.pdf_rectangle(self.pdf_left(i), self.pdf_top(i), self.pdf_right(i), self.pdf_bottom(i));
                    self.pdf_end_dict();
                    k = self.link(k);
                }
                if self.pdf_link_list != NULL {
                    let mut k = self.pdf_link_list;
                    while k != NULL {
                        let i = self.obj_annot_ptr(self.info(k));
                        let not_user = self.pdf_action_type(self.pdf_link_action(i)) != PDF_ACTION_USER;
                        self.pdf_begin_dict(self.info(k), 1);
                        self.pdf_print_ln_s(b"/Type /Annot");
                        if not_user { self.pdf_print_ln_s(b"/Subtype /Link"); }
                        if self.pdf_link_attr(i) != NULL { self.pdf_print_toks_ln(self.pdf_link_attr(i)); }
                        self.pdf_rectangle(self.pdf_left(i), self.pdf_top(i), self.pdf_right(i), self.pdf_bottom(i));
                        if not_user { self.pdf_print_s(b"/A "); }
                        self.write_action(self.pdf_link_action(i));
                        self.pdf_end_dict();
                        k = self.link(k);
                    }
                    k = self.pdf_link_list;
                    while k != NULL {
                        let i = self.obj_annot_ptr(self.info(k));
                        if self.info(i) == MAX_HALFWORD { self.flush_whatsit_node(i, PDF_START_LINK_NODE); }
                        k = self.link(k);
                    }
                }
                let mut k = self.pdf_dest_list;
                while k != NULL {
                    if self.is_obj_written(self.info(k)) {
                        self.pdf_error(b"ext5", b"destination has been already written (this shouldn't happen)");
                    }
                    let i = self.obj_dest_ptr(self.info(k));
                    let named_dict = self.pdf_dest_named_id(i) > 0 && self.pdf_dest_objnum(i) == NULL;
                    if named_dict { self.pdf_begin_dict(self.info(k), 1); self.pdf_print_s(b"/D "); }
                    else { self.pdf_begin_obj(self.info(k), 1); }
                    self.pdf_out(b'[' as i32);
                    self.pdf_print_int(if self.pdf_dest_objnum(i) == NULL { self.pdf_last_page } else { self.pdf_dest_objnum(i) });
                    self.pdf_print_s(b" 0 R ");
                    match self.pdf_dest_type(i) {
                        PDF_DEST_XYZ => {
                            self.pdf_print_s(b"/XYZ ");
                            self.pdf_print_mag_bp(self.pdf_x(self.pdf_left(i)));
                            self.pdf_out(b' ' as i32);
                            self.pdf_print_mag_bp(self.pdf_y(self.pdf_top(i)));
                            self.pdf_out(b' ' as i32);
                            let z = self.pdf_dest_xyz_zoom(i);
                            if z == PDF_ZOOM_NULL { self.pdf_print_s(b"null"); }
                            else { self.pdf_print_int(z / 1000); self.pdf_out(b'.' as i32); self.pdf_print_int(z % 1000); }
                        }
                        PDF_DEST_FIT => self.pdf_print_s(b"/Fit"),
                        PDF_DEST_FITH => { self.pdf_print_s(b"/FitH "); self.pdf_print_mag_bp(self.pdf_y(self.pdf_top(i))); }
                        PDF_DEST_FITV => { self.pdf_print_s(b"/FitV "); self.pdf_print_mag_bp(self.pdf_x(self.pdf_left(i))); }
                        PDF_DEST_FITB => self.pdf_print_s(b"/FitB"),
                        PDF_DEST_FITBH => { self.pdf_print_s(b"/FitBH "); self.pdf_print_mag_bp(self.pdf_y(self.pdf_top(i))); }
                        PDF_DEST_FITBV => { self.pdf_print_s(b"/FitBV "); self.pdf_print_mag_bp(self.pdf_x(self.pdf_left(i))); }
                        PDF_DEST_FITR => { self.pdf_print_s(b"/FitR "); self.pdf_print_rect_spec(i); }
                        _ => self.pdf_error(b"ext5", b"unknown dest type"),
                    }
                    self.pdf_print_ln_s(b"]");
                    if named_dict { self.pdf_end_dict(); } else { self.pdf_end_obj(); }
                    k = self.link(k);
                }
                let mut k = self.pdf_bead_list;
                while k != NULL {
                    self.pdf_new_obj(OBJ_TYPE_OTHERS, 0, 1);
                    self.pdf_out(b'[' as i32);
                    let i = self.obj_bead_data(self.info(k));
                    self.pdf_print_rect_spec(i);
                    if self.info(i) == MAX_HALFWORD { self.flush_whatsit_node(i, PDF_START_THREAD_NODE); }
                    self.pdf_print_ln_s(b"]");
                    self.set_obj_bead_rect(self.info(k), self.obj_ptr);
                    self.pdf_end_obj();
                    k = self.link(k);
                }
            }
            self.pdf_begin_dict(pdf_last_resources, 1);
            if shipping_page {
                if self.pdf_page_resources() != NULL { self.pdf_print_toks_ln(self.pdf_page_resources()); }
            } else if self.obj_xform_resources(self.pdf_cur_form) != NULL {
                let r = self.obj_xform_resources(self.pdf_cur_form);
                self.pdf_print_toks_ln(r); self.delete_token_ref(r);
                self.set_obj_xform_resources(self.pdf_cur_form, NULL);
            }
            if self.pdf_font_list != NULL {
                self.pdf_print_s(b"/Font << ");
                let mut k = self.pdf_font_list;
                while k != NULL {
                    self.pdf_print_s(b"/F");
                    self.set_ff(self.info(k));
                    self.pdf_print_int(self.ff);
                    self.pdf_print_resname_prefix();
                    self.pdf_out(b' ' as i32);
                    self.pdf_print_int(self.pdf_font_num[self.ff]);
                    self.pdf_print_s(b" 0 R ");
                    k = self.link(k);
                }
                self.pdf_print_ln_s(b">>");
                self.pdf_text_procset = true;
            }
            if self.pdf_xform_list != NULL || self.pdf_ximage_list != NULL {
                self.pdf_print_s(b"/XObject << ");
                self.pdfship_print_xobj_list(self.pdf_xform_list, b"/Fm", false);
                self.pdfship_print_xobj_list(self.pdf_ximage_list, b"/Im", true);
                self.pdf_print_ln_s(b">>");
            }
            if self.pdf_omit_procset() < 0 || (self.pdf_omit_procset() == 0 && self.pdf_major_version() < 2) {
                self.pdf_print_s(b"/ProcSet [ /PDF");
                if self.pdf_text_procset { self.pdf_print_s(b" /Text"); }
                if self.check_image_b(self.pdf_image_procset) { self.pdf_print_s(b" /ImageB"); }
                if self.check_image_c(self.pdf_image_procset) { self.pdf_print_s(b" /ImageC"); }
                if self.check_image_i(self.pdf_image_procset) { self.pdf_print_s(b" /ImageI"); }
                self.pdf_print_ln_s(b" ]");
            }
            self.pdf_end_dict();
            for l in [self.pdf_font_list, self.pdf_obj_list, self.pdf_xform_list, self.pdf_ximage_list] { self.mem_flush_list(l); }
            if shipping_page {
                for l in [self.pdf_annot_list, self.pdf_link_list, self.pdf_dest_list, self.pdf_bead_list] { self.mem_flush_list(l); }
            }
        }
        if shipping_page { self.synctex_teehs(); } else { self.synctex_mrofxfdp(); }
        if self.eTeX_ex() {
            if self.LR_problems > 0 {
                self.print_ln(); self.print_nl_s(b"\\endL or \\endR problem (");
                self.print_int(self.LR_problems / 10000); self.print_s(b" missing, ");
                self.print_int(self.LR_problems % 10000); self.print_s(b" extra");
                self.LR_problems = 0; self.print_char(b')' as i32); self.print_ln();
            }
            if self.LR_ptr != NULL || self.cur_dir != LEFT_TO_RIGHT { self.confusion(b"LR3"); }
        }
        if self.tracing_output() <= 0 && shipping_page { self.print_char(b']' as i32); }
        self.dead_cycles = 0;
        self.update_terminal();
        if self.tracing_stats() > 1 {
            self.print_nl_s(b"Memory usage before: "); self.print_int(self.var_used);
            self.print_char(b'&' as i32); let d = self.web_dyn_used(); self.print_int(d); self.print_char(b';' as i32);
        }
        self.flush_node_list(p);
        if self.tracing_stats() > 1 {
            self.print_s(b" after: "); self.print_int(self.var_used);
            self.print_char(b'&' as i32); let d = self.web_dyn_used(); self.print_int(d);
            self.print_s(b"; still untouched: "); let u = self.web_untouched(); self.print_int(u); self.print_ln();
        }
    }

    fn pdfship_reset_resource_lists(&mut self) {
        self.pdf_font_list = NULL; self.pdf_obj_list = NULL; self.pdf_xform_list = NULL;
        self.pdf_ximage_list = NULL; self.pdf_text_procset = false; self.pdf_image_procset = 0;
    }

    /// §772
    pub fn pdf_write_obj(&mut self, n: i32) {
        let t = self.obj_obj_data(n);
        let s = self.tokens_to_string(t);
        if t != NULL { self.delete_token_ref(t); }
        self.set_obj_obj_data(n, NULL);
        let is_stream = self.obj_obj_is_stream(n) > 0;
        if is_stream {
            self.pdf_begin_dict(n, 0);
            if self.obj_obj_stream_attr(n) != NULL {
                let a = self.obj_obj_stream_attr(n);
                self.pdf_print_toks_ln(a); self.delete_token_ref(a);
                self.set_obj_obj_stream_attr(n, NULL);
            }
            self.pdf_begin_stream();
        } else {
            self.pdf_begin_obj(n, 1);
        }
        if self.obj_obj_is_file(n) > 0 {
            self.cur_name = s; self.cur_area = S_EMPTY; self.cur_ext = S_EMPTY;
            self.pack_cur_name();
            if !self.tex_b_openin(OBJ_FILE) {
                self.print_nl_s(b"! "); self.print(s); self.print_s(b" not found.");
                self.pdf_error(b"ext5", b"cannot open file for embedding");
            }
            self.print_s(b"<<"); self.print(s);
            if !self.feof(OBJ_FILE) {
                while !self.feof(OBJ_FILE) { let c = self.getc(OBJ_FILE); self.pdf_out(c); }
                if !is_stream && self.pdf_ptr > 0 && self.pdfout_buf_at(self.pdf_ptr - 1) != 10 { self.pdf_out(10); }
            }
            self.print_s(b">>");
            self.b_close(OBJ_FILE);
        } else if is_stream { self.pdf_print(s); } else { self.pdf_print_ln(s); }
        if is_stream { self.pdf_end_stream(); } else { self.pdf_end_obj(); }
        self.flush_str(s);
    }

    /// §772
    pub fn flush_whatsit_node(&mut self, p: i32, s: i32) {
        self.set_ty(p, WHATSIT_NODE);
        self.set_subtype(p, s);
        if self.link(p) != NULL { self.pdf_error(b"flush_whatsit_node", b"link(p) is not null"); }
        self.flush_node_list(p);
    }

    /// §778
    pub fn pdf_write_image(&mut self, n: i32) {
        self.pdf_begin_dict(n, 0);
        if self.obj_ximage_attr(n) != NULL {
            let a = self.obj_ximage_attr(n);
            self.pdf_print_toks_ln(a); self.delete_token_ref(a);
            self.set_obj_ximage_attr(n, NULL);
        }
        if self.fixed_pdf_draftmode == 0 { self.write_image(self.obj_ximage_data(n)); }
        self.delete_image(self.obj_ximage_data(n));
    }

    /// §785
    pub fn pdf_print_rect_spec(&mut self, r: i32) {
        self.pdf_print_mag_bp(self.pdf_x(self.pdf_left(r))); self.pdf_out(b' ' as i32);
        self.pdf_print_mag_bp(self.pdf_y(self.pdf_bottom(r))); self.pdf_out(b' ' as i32);
        self.pdf_print_mag_bp(self.pdf_x(self.pdf_right(r))); self.pdf_out(b' ' as i32);
        self.pdf_print_mag_bp(self.pdf_y(self.pdf_top(r)));
    }

    /// §791
    pub fn ship_out(&mut self, p: i32) {
        crate::prof_phase!("first shipout");
        self.fix_pdfoutput();
        if self.pdf_output() > 0 { self.pdf_ship_out(p, true); } else { self.dvi_ship_out(p); }
        crate::prof_phase!("first shipout done");
        crate::prof_phase_last!("end of last page");
        if self.total_pages == 64 { self.image_collapse_hot(); }
    }

    fn pdfship_get_next_char(&self, mut j: i32, e: i32) -> (i32, i32) {
        let mut c = self.str_pool.at(j);
        j += 1;
        if c == 92 && j < e {
            c = self.str_pool.at(j);
            j += 1;
            if (48..=55).contains(&c) {
                c -= 48;
                if j < e && (48..=55).contains(&self.str_pool.at(j)) {
                    c = 8 * c + self.str_pool.at(j) - 48;
                    j += 1;
                    if j < e && (48..=55).contains(&self.str_pool.at(j)) && c < 32 {
                        c = 8 * c + self.str_pool.at(j) - 48;
                        j += 1;
                    }
                }
            } else {
                c = match c { 98 => 8, 102 => 12, 110 => 10, 114 => 13, 116 => 9, _ => c };
            }
        }
        (c, j)
    }

    /// §793
    pub fn str_less_str(&mut self, s1: i32, s2: i32) -> bool {
        let (mut j1, mut j2) = (self.str_start[s1], self.str_start[s2]);
        let (e1, e2) = (j1 + self.length(s1), j2 + self.length(s2));
        while j1 < e1 && j2 < e2 {
            let ((c1, n1), (c2, n2)) = (self.pdfship_get_next_char(j1, e1), self.pdfship_get_next_char(j2, e2));
            j1 = n1; j2 = n2;
            if c1 != c2 { return c1 < c2; }
        }
        j1 >= e1 && j2 < e2
    }

    /// §793
    pub fn sort_dest_names(&mut self, l: i32, r: i32) {
        let (mut i, mut j, s) = (l, r, self.dest_names[(l + r) / 2].objname);
        loop {
            while self.str_less_str(self.dest_names[i].objname, s) { i += 1; }
            while self.str_less_str(s, self.dest_names[j].objname) { j -= 1; }
            if i <= j {
                let e = self.dest_names[i];
                self.dest_names[i] = self.dest_names[j];
                self.dest_names[j] = e;
                i += 1; j -= 1;
            }
            if i > j { break; }
        }
        if l < j { self.sort_dest_names(l, j); }
        if i < r { self.sort_dest_names(i, r); }
    }

    fn pdfship_warn_missing_dest(&mut self, k: i32, tag: &[u8], prepend_nl: bool, suffix: &[u8]) {
        self.pdf_warning(tag, b"", prepend_nl, false);
        if self.obj_info(k) < 0 { self.print_s(b"name{"); self.print(-self.obj_info(k)); self.print_s(b"}"); }
        else { self.print_s(b"num"); self.print_int(self.obj_info(k)); }
        self.print_s(suffix);
        self.print_ln(); self.print_ln();
    }

    /// §795
    pub fn pdf_fix_dest(&mut self, k: i32) {
        if self.obj_dest_ptr(k) != NULL { return; }
        self.pdfship_warn_missing_dest(k, b"dest", true, b" has been referenced but does not exist, replaced by a fixed one");
        self.pdf_begin_obj(k, 1);
        self.pdf_out(b'[' as i32);
        self.pdf_print_int(self.head_tab[OBJ_TYPE_PAGE]);
        self.pdf_print_ln_s(b" 0 R /Fit]");
        self.pdf_end_obj();
    }

    /// §797
    pub fn pdf_fix_struct_dest(&mut self, k: i32) {
        if self.obj_dest_ptr(k) != NULL { return; }
        self.pdfship_warn_missing_dest(k, b"structure dest", false, b" has been referenced but does not exist");
    }

    /// §807
    pub fn pdf_print_info(&mut self) {
        self.pdf_new_dict(OBJ_TYPE_OTHERS, 0, 3);
        let (mut s, mut creator_g, mut producer_g, mut cdate_g, mut mdate_g, mut trapped_g) = (0, false, false, false, false, false);
        if self.pdf_info_toks != NULL {
            s = self.tokens_to_string(self.pdf_info_toks);
            creator_g = self.substr_of_str(b"/Creator", s);
            producer_g = self.substr_of_str(b"/Producer", s);
            cdate_g = self.substr_of_str(b"/CreationDate", s);
            mdate_g = self.substr_of_str(b"/ModDate", s);
            trapped_g = self.substr_of_str(b"/Trapped", s);
        }
        if !producer_g {
            self.pdf_print_s(b"/Producer (pdfTeX-");
            self.pdf_print_int(PDFTEX_VERSION / 100); self.pdf_out(b'.' as i32);
            self.pdf_print_int(PDFTEX_VERSION % 100); self.pdf_out(b'.' as i32);
            self.pdf_print_s(PDFTEX_REVISION); self.pdf_print_ln_s(b")");
        }
        if self.pdf_info_toks != NULL {
            if self.length(s) > 0 { self.pdf_print_ln(s); }
            self.flush_str(s);
            self.delete_token_ref(self.pdf_info_toks);
            self.pdf_info_toks = NULL;
        }
        if !creator_g { self.pdf_print_ln_s(b"/Creator (TeX)"); }
        if self.pdf_info_omit_date() == 0 {
            if !cdate_g { self.print_creation_date(); }
            if !mdate_g { self.print_mod_date(); }
        }
        if !trapped_g { self.pdf_print_ln_s(b"/Trapped /False"); }
        if self.pdf_suppress_ptex_info() % 2 == 0 {
            let key: &[u8] = if self.get_ptex_use_underscore() { b"PTEX_Fullbanner" } else { b"PTEX.Fullbanner" };
            self.pdf_str_entry_ln(key, self.pdftex_banner);
        }
        self.pdf_end_dict();
    }

    // ---- Warnings and failures (utils.c). ----

    fn pdfship_print_diag(&mut self, prefix: &[u8], msg: &[u8]) {
        self.print_s(prefix);
        let name = rstex_kpse::invocation_name();
        self.print_s(&name);
        self.print_s(b": ");
        self.print_s(msg);
        self.print_ln();
    }

    pub fn pdfship_warn(&mut self, msg: &[u8]) {
        self.print_ln(); self.print_ln();
        self.pdfship_print_diag(b"pdfTeX warning: ", msg);
    }

    pub fn pdfship_fail(&mut self, msg: &[u8]) -> ! {
        self.print_ln();
        self.pdfship_print_diag(b"!pdfTeX error: ", msg);
        self.remove_pdffile();
        self.print_s(b" ==> Fatal error occurred, no output PDF file produced!");
        self.print_ln();
        self.uexit(1)
    }

    // ---- Colour stacks (utils.c). ----

    fn pdfship_init_colorstacks(&mut self) {
        if self.v_pdfship.colstacks.len > 0 { return; }
        let mut chars = self.v_pdfship.col_chars;
        for &c in COLOR_DEFAULT { self.arena_push(&mut chars, c); }
        self.v_pdfship.col_chars = chars;
        let mut strs = self.v_pdfship.col_strs;
        self.arena_push(&mut strs, ColStr { start: 0, len: 0, next: 0 });
        self.arena_push(&mut strs, ColStr { start: 0, len: COLOR_DEFAULT.len() as i32, next: 0 });
        self.v_pdfship.col_strs = strs;
        self.v_pdfship.col_hash[pdfship_col_hash(COLOR_DEFAULT.iter().copied())] = 1;
        self.v_pdfship.col_default = 1;
        let mut stacks = self.v_pdfship.colstacks;
        self.arena_push(&mut stacks, ColStack {
            page_stack: PodVec::EMPTY, form_stack: PodVec::EMPTY, page_current: 1, form_current: 1,
            form_init: 1, literal_mode: DIRECT_ALWAYS, page_start: true, filler: [0; 3],
        });
        self.v_pdfship.colstacks = stacks;
    }

    fn pdfship_col_intern(&mut self, s: i32) -> i32 {
        let b = self.str_start[s];
        let mut n = 0;
        while n < self.length(s) && self.str_pool.at(b + n) != 0 { n += 1; }
        if n == 0 { return 0; }
        let h = pdfship_col_hash(self.str_pool.as_slice()[b as usize..(b + n) as usize].iter().copied());
        let mut k = self.v_pdfship.col_hash[h];
        while k != 0 {
            let e = self.v_pdfship.col_strs.get(&mut self.arena, k);
            if e.len == n && (0..n).all(|i| self.v_pdfship.col_chars.get(&mut self.arena, e.start + i) as i32 == self.str_pool.at(b + i)) {
                return k;
            }
            k = e.next;
        }
        let mut chars = self.v_pdfship.col_chars;
        let start = chars.len;
        for i in 0..n { let c = self.str_pool.at(b + i) as u8; self.arena_push(&mut chars, c); }
        self.v_pdfship.col_chars = chars;
        let mut strs = self.v_pdfship.col_strs;
        let k = strs.len;
        let next = self.v_pdfship.col_hash[h];
        self.arena_push(&mut strs, ColStr { start, len: n, next });
        self.v_pdfship.col_strs = strs;
        self.v_pdfship.col_hash[h] = k;
        k
    }

    fn pdfship_put_col_str(&mut self, k: i32) {
        if k == 0 { return; }
        let e = self.v_pdfship.col_strs.get(&mut self.arena, k);
        let start = self.pool_ptr;
        self.pool_ptr = start + e.len;
        if self.pool_ptr >= self.pool_size { self.pool_ptr = self.pool_size; return; }
        for i in 0..e.len {
            let c = self.v_pdfship.col_chars.get(&mut self.arena, e.start + i);
            self.str_pool.put(start + i, c as i32);
        }
    }

    pub fn colorstackused(&mut self) -> i32 { self.pdfship_init_colorstacks(); self.v_pdfship.colstacks.len }

    pub fn pdfship_new_colorstack(&mut self, s: i32, literal_mode: i32, page_start: bool) -> i32 {
        self.pdfship_init_colorstacks();
        if self.v_pdfship.colstacks.len == MAX_COLORSTACKS { return -1; }
        let k = self.pdfship_col_intern(s);
        let mut stacks = self.v_pdfship.colstacks;
        let num = stacks.len;
        self.arena_push(&mut stacks, ColStack {
            page_stack: PodVec::EMPTY, form_stack: PodVec::EMPTY, page_current: k, form_current: k,
            form_init: k, literal_mode, page_start, filler: [0; 3],
        });
        self.v_pdfship.colstacks = stacks;
        num
    }

    pub fn colorstackset(&mut self, colstack_no: i32, s: i32) -> i32 {
        let mut e = self.v_pdfship.colstacks.get(&mut self.arena, colstack_no);
        let k = self.pdfship_col_intern(s);
        if self.v_pdfship.page_mode { e.page_current = k; } else { e.form_current = k; }
        self.v_pdfship.colstacks.set(&mut self.arena, colstack_no, e);
        e.literal_mode
    }

    pub fn colorstackpush(&mut self, colstack_no: i32, s: i32) -> i32 {
        let mut e = self.v_pdfship.colstacks.get(&mut self.arena, colstack_no);
        let k = self.pdfship_col_intern(s);
        if self.v_pdfship.page_mode {
            let mut v = e.page_stack; self.arena_push(&mut v, e.page_current); e.page_stack = v; e.page_current = k;
        } else {
            let mut v = e.form_stack; self.arena_push(&mut v, e.form_current); e.form_stack = v; e.form_current = k;
        }
        self.v_pdfship.colstacks.set(&mut self.arena, colstack_no, e);
        e.literal_mode
    }

    pub fn colorstackpop(&mut self, colstack_no: i32) -> i32 {
        let mut e = self.v_pdfship.colstacks.get(&mut self.arena, colstack_no);
        let (stack, cur, kind) = if self.v_pdfship.page_mode { (&mut e.page_stack, &mut e.page_current, "page") }
            else { (&mut e.form_stack, &mut e.form_current, "form") };
        if stack.len == 0 {
            self.pdfship_warn(format!("pop empty color {kind} stack {}", colstack_no as u32).as_bytes());
            return e.literal_mode;
        }
        let k = stack.get(&mut self.arena, stack.len - 1);
        stack.len -= 1;
        *cur = k;
        self.v_pdfship.colstacks.set(&mut self.arena, colstack_no, e);
        self.pdfship_put_col_str(k);
        e.literal_mode
    }

    pub fn colorstackcurrent(&mut self, colstack_no: i32) -> i32 {
        let e = self.v_pdfship.colstacks.get(&mut self.arena, colstack_no);
        self.pdfship_put_col_str(if self.v_pdfship.page_mode { e.page_current } else { e.form_current });
        e.literal_mode
    }

    fn pdfship_colorstack_page_start(&mut self) {
        if self.v_pdfship.page_mode { return; }
        for i in 0..self.v_pdfship.colstacks.len {
            let mut e = self.v_pdfship.colstacks.get(&mut self.arena, i);
            e.form_stack.len = 0; e.form_current = e.form_init;
            self.v_pdfship.colstacks.set(&mut self.arena, i, e);
        }
    }

    pub fn colorstackskippagestart(&mut self, colstack_no: i32) -> i32 {
        let e = self.v_pdfship.colstacks.get(&mut self.arena, colstack_no);
        if !e.page_start { 1 } else if e.page_current == 0 { 0 } else if e.page_current == self.v_pdfship.col_default { 2 } else { 0 }
    }

    // ---- \pdfsave and \pdfsetmatrix stacks (utils.c). ----

    pub fn checkpdfsave(&mut self, cur_h: i32, cur_v: i32) {
        let x = PosEntry { pos_h: cur_h, pos_v: cur_v, matrix_stack: if self.v_pdfship.page_mode { self.v_pdfship.matrix_stack.len } else { 0 } };
        let mut v = self.v_pdfship.pos_stack;
        self.arena_push(&mut v, x);
        self.v_pdfship.pos_stack = v;
    }

    pub fn checkpdfrestore(&mut self, cur_h: i32, cur_v: i32) {
        if self.v_pdfship.pos_stack.len == 0 { self.pdfship_warn(b"\\pdfrestore: missing \\pdfsave"); return; }
        let x = self.v_pdfship.pos_stack.get(&mut self.arena, self.v_pdfship.pos_stack.len - 1);
        self.v_pdfship.pos_stack.len -= 1;
        let (dh, dv) = (cur_h - x.pos_h, cur_v - x.pos_v);
        if dh != 0 || dv != 0 {
            self.pdfship_warn(format!("Misplaced \\pdfrestore by ({}sp, {}sp)", dh as u32, dv as u32).as_bytes());
        }
        if self.v_pdfship.page_mode { self.v_pdfship.matrix_stack.len = x.matrix_stack; }
    }

    pub fn pdfshipoutbegin(&mut self, shipping_page: bool) {
        self.v_pdfship.pos_stack.len = 0;
        self.v_pdfship.page_mode = shipping_page;
        if shipping_page { self.pdfship_colorstack_page_start(); }
    }

    pub fn pdfshipoutend(&mut self, shipping_page: bool) {
        if self.v_pdfship.pos_stack.len > 0 {
            let which = if shipping_page { "page" } else { "form" };
            self.pdfship_fail(format!("{} unmatched \\pdfsave after {which} shipout", self.v_pdfship.pos_stack.len as u32).as_bytes());
        }
    }

    pub fn pdfsetmatrix(&mut self, in_: i32, cur_h: i32, cur_v: i32) -> i32 {
        if self.v_pdfship.page_mode {
            let Some([a, b, c, d]) = pdfship_scan_matrix(pdfship_c_str(&self.str_pool.as_slice()[in_ as usize..])) else { return 0 };
            let (e, f) = (cur_h as f64 * (1.0 - a) - cur_v as f64 * c, cur_v as f64 * (1.0 - d) - cur_h as f64 * b);
            let mut v = self.v_pdfship.matrix_stack;
            let z = if v.len > 0 {
                let y = v.get(&mut self.arena, v.len - 1);
                MatrixEntry {
                    a: a * y.a + b * y.c, b: a * y.b + b * y.d,
                    c: c * y.a + d * y.c, d: c * y.b + d * y.d,
                    e: e * y.a + f * y.c + y.e, f: e * y.b + f * y.d + y.f,
                }
            } else { MatrixEntry { a, b, c, d, e, f } };
            self.arena_push(&mut v, z);
            self.v_pdfship.matrix_stack = v;
        }
        1
    }

    pub fn pdfship_matrix_top(&mut self) -> Option<MatrixEntry> {
        let v = self.v_pdfship.matrix_stack;
        (self.v_pdfship.page_mode && v.len > 0).then(|| v.get(&mut self.arena, v.len - 1))
    }

    // ---- Job id, /ID, dates. ----

    pub fn pdfship_start_time_str(&mut self) -> ([u8; 30], usize) {
        if self.v_pdfship.start_time_len == 0 {
            let (t, utc) = self.host.world.init_start_time();
            let s = pdfship_make_pdf_time(t, utc);
            for (k, &c) in s.iter().enumerate() { self.v_pdfship.start_time_str[k as i32] = c; }
            self.v_pdfship.start_time_len = s.len() as i32;
        }
        let (mut out, n) = ([0u8; 30], self.v_pdfship.start_time_len as usize);
        out[..n].copy_from_slice(&self.v_pdfship.start_time_str.as_slice()[..n]);
        (out, n)
    }

    pub fn print_ID(&mut self, filename: i32) {
        let (time, n) = self.pdfship_start_time_str();
        let name = self.make_cstring(filename);
        let id = pdfship_id_hex(&[&time[..n], pdfship_c_str(&name)]);
        self.pdfship_print_id(&id);
    }

    pub fn print_ID_alt(&mut self, toks: i32) {
        let s = self.tokens_to_string(toks);
        let text = self.make_cstring(s);
        self.flush_str(s);
        let text = pdfship_c_str(&text);
        if !text.is_empty() { let id = pdfship_id_hex(&[text]); self.pdfship_print_id(&id); }
    }

    fn pdfship_print_id(&mut self, id: &[u8]) {
        self.pdf_print_s(b"/ID [<"); self.pdf_print_s(id); self.pdf_print_s(b"> <"); self.pdf_print_s(id); self.pdf_print_s(b">]");
    }

    pub fn set_job_id(&mut self, year: i32, month: i32, day: i32, time: i32) {
        if self.v_pdfship.job_id_string.len > 0 { return; }
        let (name, format) = (self.make_cstring(self.job_name), self.make_cstring(self.format_ident));
        let s = pdfship_job_id(year, month, day, time, pdfship_c_str(&name), pdfship_c_str(&format), VERSION_STRING);
        let mut v = self.v_pdfship.job_id_string;
        for &c in &s { self.arena_push(&mut v, c); }
        self.v_pdfship.job_id_string = v;
    }

    pub fn get_resname_prefix(&mut self) -> i32 {
        let v = self.v_pdfship.job_id_string;
        let job_id: Vec<u8> = (0..v.len).map(|i| v.get(&mut self.arena, i)).collect();
        let prefix = pdfship_resname_prefix(&job_id);
        self.str_room(prefix.len() as i32);
        for &c in &prefix { self.append_char(c as i32); }
        self.make_string()
    }

    pub fn make_cstring(&mut self, s: i32) -> Vec<u8> {
        let (b, n) = (self.str_start[s] as usize, self.length(s) as usize);
        self.str_pool.as_slice()[b..b + n].to_vec()
    }

    pub fn kpse_init_prog(&mut self, prefix: &[u8], dpi: i32, mode: &[u8], _fallback: &[u8]) {
        rstex_kpse::init_prog(prefix, dpi as u32, (!mode.is_empty()).then_some(mode));
    }

    pub fn kpse_set_program_enabled(&mut self, fmt: i32, value: bool, level: i32) { rstex_kpse::set_program_enabled(fmt, value, level); }
    pub fn libpdffinish(&mut self) {}

    pub fn remove_pdffile(&mut self) {
        if self.output_file_name != 0 && self.fixed_pdf_draftmode == 0 { self.pdf_close_and_remove(); }
    }

    pub fn garbage_warning(&mut self) {
        self.pdfship_warn(b"dangling objects discarded, no output file produced.");
        self.remove_pdffile();
    }

    fn pdfship_print_date(&mut self, key: &[u8]) {
        let (time, n) = self.pdfship_start_time_str();
        self.pdf_print_s(key); self.pdf_print_s(&time[..n]); self.pdf_print_s(b")\n");
    }

    pub fn print_creation_date(&mut self) { self.pdfship_print_date(b"/CreationDate ("); }
    pub fn print_mod_date(&mut self) { self.pdfship_print_date(b"/ModDate ("); }
    pub fn flush_jbig2_page0_objects(&mut self) { self.ext_flush_jbig2_page0(); }
}

fn pdfship_col_hash(bytes: impl Iterator<Item = u8>) -> i32 {
    let mut h = 2166136261u32;
    for c in bytes { h = (h ^ c as u32).wrapping_mul(16777619); }
    (h % 64) as i32
}
