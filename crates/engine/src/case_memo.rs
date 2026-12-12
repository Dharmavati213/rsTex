//! Expansion memo for `\expanded` inside a macro body (`expanded_code` followed by `{`):
//! records reads, closure, and cond/expr node ops on first/second call and replays identical calls
//! whenever all recorded reads/closures hold and stack/memory capacities allow.
#![forbid(unsafe_code)]
#![allow(non_snake_case, unused_mut, unused_imports)]

use crate::access::*;
use crate::consts::*;
use crate::host::*;
use crate::raw::*;
use crate::state::*;

pub const CASE_MEMO_INTERRUPT: i32 = -1;
pub const MODE_OFF: i32 = 0;
pub const MODE_ON: i32 = 1;
pub const MODE_CHECK: i32 = 2;

const ENTRIES: usize = 128;
const SLOTS: usize = 256;
const _: () = assert!(SLOTS.is_power_of_two() && SLOTS >= 2 * ENTRIES);
const ARENA: usize = crate::state::CM_ARENA_CAP;
const OPS: usize = crate::state::CM_OPS_CAP;
const KEY_CAP: i32 = 4096;
const EXPR_CAP: usize = 64;
const SEEN: usize = 256;
const RECORDINGS_PER_REPLAY: i32 = 4;
const BODY_CACHE: usize = 1024;
const NEVER: usize = 1024;
const SITES: usize = 64;
const WORK_MIN: i32 = 12;
const SMALL_MAX: i32 = 16;
const RECORD_COST: i32 = 64;
const PAGE_CREDIT: i32 = 128;
const CREDIT_MAX: i32 = 1 << 20;
const VARIANTS_MAX: i32 = 4;
const ANY_BODY: i32 = -1;
const ANY_PROTECTED: i32 = -2;

const OP_COND_PUSH: u8 = 0;
const OP_COND_POP: u8 = 1;
const OP_EXPR_PUSH: u8 = 2;
const OP_EXPR_PUSH_LINKED: u8 = 3;
const OP_EXPR_POP: u8 = 4;

pub const RD_EQTB: i32 = 0;
pub const RD_MEM: i32 = 1;
pub const RD_FONT: i32 = 2;
pub const RD_EQTB_LIST: i32 = 3;
pub const RD_MEM_LIST: i32 = 4;
pub const RD_MODE: i32 = 5;
pub const RD_HYPHEN_CHAR: i32 = 6;
pub const RD_SKEW_CHAR: i32 = 7;
pub const RD_PAR_TOKEN: i32 = 8;
pub const RD_TEXT: i32 = 9;
pub const RD_IFX: i32 = 10;

const H_KEY: i32 = 0;
const H_RES: i32 = 1;
const H_CL: i32 = 2;
const H_RD: i32 = 3;
const H_NM: i32 = 4;
const H_NM_CELLS: i32 = 5;
const H_EX: i32 = 6;
const H_OP_AT: i32 = 7;
const H_OP_N: i32 = 8;
const H_LOC: i32 = 9;
const H_ALIGN: i32 = 10;
const H_CMD: i32 = 11;
const H_CHR: i32 = 12;
const H_CS: i32 = 13;
const H_TOK: i32 = 14;
const H_IN: i32 = 15;
const H_PARAM: i32 = 16;
const H_BUF: i32 = 17;
const H_EXP: i32 = 18;
const H_POOL: i32 = 19;
const H_STR: i32 = 20;
const H_MEM: i32 = 21;
const H_FD: i32 = 22;
const H_HH: i32 = 23;
const H_TABS: i32 = 24;
const H_ALIGN0: i32 = 25;
const H_WORK: i32 = 26;
const H_SIZE: i32 = 27;

crate::pod_struct! {
    pub struct Vars {
        pub mode: i32,
        pub rec: i32,
        pub stats: A<i32, 16>,
        pub credit: i32,
        pub pages: i32,
        pub live: i32,
        pub e_hash: A<i32, ENTRIES>,
        pub e_at: A<i32, ENTRIES>,
        pub e_idx: A<i32, SLOTS>,
        pub seen: A<i32, SEEN>,
        pub never: A<i32, NEVER>,
        pub site_h: A<i32, SITES>,
        pub site_rec: A<i32, SITES>,
        pub site_rep: A<i32, SITES>,
        pub site_small: A<i32, SITES>,
        pub top: i32,
        pub ops_top: i32,
    }
}

#[derive(Default)]
pub struct Rec {
    pub abort: Option<&'static str>,
    pub check: Option<i32>,
    pub key_cells: Vec<i32>,
    pub keys: Vec<i32>,
    pub key_hash: i32,
    pub site: i32,
    pub levels: i32,
    pub block: i32,
    pub loc0: i32,
    pub in0: i32,
    pub floor: i32,
    pub param0: i32,
    pub cond0: i32,
    pub var0: i32,
    pub errors0: i32,
    pub history0: i32,
    pub interaction0: i32,
    pub first0: i32,
    pub pool0: i32,
    pub str0: i32,
    pub tb0: i32,
    pub tx0: i32,
    pub hash0: i32,
    pub fmem0: i32,
    pub save0: i32,
    pub nest0: i32,
    pub level0: i32,
    pub align0: i32,
    pub obs0: usize,
    pub term0: u64,
    pub offsets0: (i32, i32),
    pub cur_ptr0: i32,
    pub exp0: i32,
    pub saved_in: i32,
    pub saved_param: i32,
    pub saved_buf: i32,
    pub real_expand_depth: i32,
    pub peak_exp: i32,
    pub peak_pool: i32,
    pub peak_str: i32,
    pub peak_mem: i64,
    pub bodies: Vec<i32>,
    pub body_seen: Vec<i32>,
    pub held: Vec<i64>,
    pub extra_cs: Vec<i32>,
    pub strict: Vec<i32>,
    pub lists: Vec<i32>,
    pub reads: Vec<(i32, i32, i32)>,
    pub names: Vec<Vec<u8>>,
    pub ops: Vec<u8>,
    pub expr: Vec<(i32, i32)>,
    pub expr_stack: Vec<i32>,
    pub cond_depth: i32,
    pub fd_read: bool,
    pub tab: bool,
}

#[derive(Default)]
pub struct HVars {
    pub r: Rec,
    pub key: Vec<i32>,
    pub reasons: Vec<(&'static str, u32)>,
}

struct Entry { cells: Vec<i32>, ops: Vec<u8>, refs: Vec<i32> }

#[inline]
fn key_hash(toks: &[i32]) -> i32 {
    let mut h = 0x811c_9dc5u32;
    for &t in toks { h = (h ^ t as u32).wrapping_mul(0x0100_0193); }
    (h | 1) as i32
}

impl Tex {
    #[inline(never)]
    pub fn case_memo_expanded(&mut self) -> bool {
        if self.state() != TOKEN_LIST || self.token_type() != MACRO { return false; }
        let (b, loc) = (self.start(), self.loc());
        let t = self.toks[loc];
        if t < LEFT_BRACE_TOKEN || t >= LEFT_BRACE_LIMIT { return false; }
        let ps = self.param_start();
        let np = self.param_ptr - ps;
        if !(0..=9).contains(&np) { return false; }
        self.v_image.cm.stats[0] += 1;
        {
            let pages = self.total_pages;
            let v = &mut self.v_image.cm;
            if pages != v.pages {
                v.credit = (v.credit as i64 + (pages - v.pages).max(0) as i64 * PAGE_CREDIT as i64).min(CREDIT_MAX as i64) as i32;
                v.pages = pages;
            }
            if v.mode == MODE_ON && v.live == 0 && v.credit < RECORD_COST { v.stats[15] += 1; return false; }
        }
        let sh = ((b as u32).wrapping_mul(0x9e37_79b9) ^ ((loc - b) as u32).wrapping_mul(0x85eb_ca6b)) | 1;
        let site = (sh >> 1) as i32 % SITES as i32;
        {
            let v = &mut self.v_image.cm;
            if v.site_h[site] != sh as i32 {
                (v.site_h[site], v.site_rec[site], v.site_rep[site], v.site_small[site]) = (sh as i32, 0, 0, 0);
            } else if v.mode != MODE_CHECK && v.site_small[site] >= SMALL_MAX && v.site_rep[site] * 4 < v.site_small[site] {
                v.stats[14] += 1; return false;
            }
        }
        if !self.cm_context() { self.v_image.cm.stats[4] += 1; return false; }
        let mut key = std::mem::take(&mut self.host.hv.case_memo.key);
        key.clear();
        key.extend_from_slice(&[b, loc - b, np]);
        let mut whole = true;
        for k in 0..np {
            let p = self.param_stack[ps + k];
            if p == NULL {
                key.push(0);
            } else {
                let n = self.tok_len(p);
                if key.len() as i32 + 1 + n > KEY_CAP { whole = false; break; }
                key.push(n);
                key.extend_from_slice(self.toks.range(p + 1, p + 1 + n));
            }
        }
        let done = whole && { let h = key_hash(&key); self.cm_look(&key, h, site) };
        self.host.hv.case_memo.key = key;
        done
    }

    fn cm_look(&mut self, key: &[i32], h: i32, site: i32) -> bool {
        let n = key.len() as i32;
        if self.v_image.cm.never[(h as u32 >> 1) as i32 % NEVER as i32] == h {
            self.v_image.cm.stats[11] += 1; return false;
        }
        let (mut variants, mut s) = (0, ((h as u32) >> 1) as usize & (SLOTS - 1));
        loop {
            let v = self.v_image.cm.e_idx[s as i32];
            if v == 0 { break; }
            let k = v - 1;
            if self.v_image.cm.e_hash[k] == h {
                let at = self.v_image.cm.e_at[k];
                if self.cm_arena[at + H_KEY] == n && self.cm_arena.range(at + H_SIZE, at + H_SIZE + n) == key {
                    if self.cm_arena[at + H_TABS] != 0 && self.cm_arena[at + H_ALIGN0] != self.align_state {
                        s = (s + 1) & (SLOTS - 1); continue;
                    }
                    if self.cm_holds(at) {
                        if !self.cm_room(at) { self.v_image.cm.stats[7] += 1; return false; }
                        if self.v_image.cm.mode == MODE_CHECK {
                            self.cm_record(key, h, site, Some(k));
                        } else {
                            self.cm_replay(at);
                            let work = self.cm_arena[at + H_WORK];
                            let v = &mut self.v_image.cm;
                            v.stats[1] += 1; v.site_rep[site] += 1;
                            v.credit = (v.credit as i64 + work as i64).min(CREDIT_MAX as i64) as i32;
                        }
                        return true;
                    }
                    self.v_image.cm.stats[5] += 1;
                    variants += 1;
                }
            }
            s = (s + 1) & (SLOTS - 1);
        }
        if variants >= VARIANTS_MAX { self.v_image.cm.stats[13] += 1; return false; }
        if !self.cm_worth_recording(h, site) { self.v_image.cm.stats[8] += 1; return false; }
        self.cm_record(key, h, site, None);
        true
    }

    fn cm_worth_recording(&mut self, h: i32, site: i32) -> bool {
        let v = &mut self.v_image.cm;
        if v.mode == MODE_CHECK { return true; }
        let slot = (h as u32 >> 1) as i32 % SEEN as i32;
        if v.credit < RECORD_COST && v.mode == MODE_ON { v.seen[slot] = h; return false; }
        if v.seen[slot] == h { v.seen[slot] = 0; return true; }
        if v.site_rep[site] as i64 * RECORDINGS_PER_REPLAY as i64 >= v.site_rec[site] as i64 { return true; }
        v.seen[slot] = h;
        false
    }

    fn cm_never(&mut self, h: i32) { self.v_image.cm.never[(h as u32 >> 1) as i32 % NEVER as i32] = h; }

    #[inline]
    fn cm_context(&mut self) -> bool {
        self.tracing_macros() <= 0 && self.tracing_commands() <= 1 && self.tracing_ifs() <= 0 && self.tracing_nesting() <= 0
            && self.interrupt == 0 && !self.arith_error && self.csname_depth == 0
            && self.v_webmem.fine == 0 && self.max_buf_stack < self.buf_size && self.first < self.buf_size
    }

    #[inline]
    fn cm_parts(&self, at: i32) -> (i32, i32, i32, i32, i32) {
        let a = &self.cm_arena;
        let res = at + H_SIZE + a[at + H_KEY];
        let cl = res + a[at + H_RES];
        let rd = cl + 3 * a[at + H_CL];
        let nm = rd + 3 * a[at + H_RD];
        (res, cl, rd, nm, nm + a[at + H_NM_CELLS])
    }

    #[inline]
    fn cm_value(&self, kind: i32, loc: i32) -> i32 {
        match kind {
            RD_EQTB | RD_EQTB_LIST => self.eqtb[loc].rh(),
            RD_MEM | RD_MEM_LIST => self.mem[loc].rh(),
            RD_FONT => self.font_info[loc].sc(),
            RD_HYPHEN_CHAR => self.hyphen_char[loc],
            RD_SKEW_CHAR => self.skew_char[loc],
            RD_PAR_TOKEN => self.par_token,
            RD_TEXT => self.text(loc),
            _ => self.mode(),
        }
    }

    #[inline(never)]
    fn cm_same_body(&self, eq_type: i32, new: i32, old: i32) -> bool {
        let t = eq_type & !crate::native::ARMED_BITS;
        t >= CALL && t < END_TEMPLATE && new != NULL && old != NULL && self.cm_tok_eq(new, old)
    }

    fn cm_tok_eq(&self, new: i32, old: i32) -> bool {
        let mut i = 1;
        loop {
            let x = self.toks[new + i];
            if x != self.toks[old + i] { return false; }
            if x == 0 { return true; }
            i += 1;
        }
    }

    fn cm_holds(&mut self, at: i32) -> bool {
        let (_, cl, rd, nm, _) = self.cm_parts(at);
        let a = &self.cm_arena;
        for i in 0..a[at + H_CL] {
            let p = cl + 3 * i;
            let (w, want) = (self.eqtb[a[p]], a[p + 2]);
            let same = if want <= ANY_BODY {
                w.rh() != NULL && (self.toks[w.rh() + 1] == PROTECTED_TOKEN) == (want == ANY_PROTECTED)
            } else { w.rh() == want || self.cm_same_body(w.b0(), w.rh(), want) };
            if w.b0() != a[p + 1] || !same { return false; }
        }
        for i in 0..a[at + H_RD] {
            let p = rd + 3 * i;
            if a[p] == RD_IFX {
                let (x, y) = (self.eqtb[a[p + 1]].rh(), self.eqtb[a[p + 2] >> 1].rh());
                if (x == y || (x != NULL && y != NULL && self.cm_tok_eq(x, y))) as i32 != a[p + 2] & 1 { return false; }
            } else if self.cm_value(a[p], a[p + 1]) != a[p + 2] { return false; }
        }
        if a[at + H_NM] > 0 && a[at + H_HH] != self.hash_high {
            let mut p = nm;
            for _ in 0..a[at + H_NM] {
                let len = a[p];
                let mut name = [0u8; 256];
                for j in 0..len { name[j as usize] = (a[p + 1 + j / 4] >> (8 * (j % 4))) as u8; }
                if self.find_cs(&name[..len as usize]) != UNDEFINED_CONTROL_SEQUENCE { return false; }
                p += 1 + (len + 3) / 4;
            }
            let hh = self.hash_high;
            self.cm_arena[at + H_HH] = hh;
        }
        true
    }

    fn cm_room(&self, at: i32) -> bool {
        let a = &self.cm_arena;
        let (up_in, up_buf) = (a[at + H_IN], a[at + H_BUF]);
        (up_in < 0 || self.input_ptr + up_in < self.stack_size)
            && self.param_ptr + a[at + H_PARAM] <= self.param_size
            && (up_buf < 0 || self.first + up_buf < self.buf_size)
            && self.expand_depth_count + a[at + H_EXP] < self.expand_depth
            && self.pool_ptr as i64 + a[at + H_POOL] as i64 + 2 <= self.pool_size as i64
            && self.str_ptr + a[at + H_STR] < self.max_strings
            && self.web_room_for(a[at + H_MEM] as i64)
    }

    fn cm_replay(&mut self, at: i32) {
        let (res, _, _, _, ex) = self.cm_parts(at);
        let (op_at, op_n) = (self.cm_arena[at + H_OP_AT], self.cm_arena[at + H_OP_N]);
        let (mut stack, mut d, mut x) = ([0i32; EXPR_CAP], 0, ex);
        for k in op_at..op_at + op_n {
            match self.cm_ops[k] {
                OP_COND_PUSH => {
                    let p = self.get_node_leaf(IF_NODE_SIZE);
                    self.set_link(p, self.cond_ptr);
                    self.cond_ptr = p;
                }
                OP_COND_POP => {
                    if self.if_stack[self.in_open] == self.cond_ptr { self.if_warning(); }
                    let p = self.cond_ptr;
                    self.cond_ptr = self.link(p);
                    self.free_node(p, IF_NODE_SIZE);
                }
                OP_EXPR_PUSH | OP_EXPR_PUSH_LINKED => {
                    let q = self.get_node(EXPR_NODE_SIZE);
                    self.set_link(q, if self.cm_ops[k] == OP_EXPR_PUSH { NULL } else { stack[d - 1] });
                    let (t, n) = (self.cm_arena[x], self.cm_arena[x + 1]);
                    self.set_expr_t_field(q, t); self.set_expr_n_field(q, n);
                    x += 2; stack[d] = q; d += 1;
                }
                _ => { d -= 1; self.free_node(stack[d], EXPR_NODE_SIZE); }
            }
        }
        let a = &self.cm_arena;
        let (up_in, up_param, up_buf) = (a[at + H_IN], a[at + H_PARAM], a[at + H_BUF]);
        if up_in >= 0 { self.max_in_stack = self.max_in_stack.max(self.input_ptr + up_in); }
        self.max_param_stack = self.max_param_stack.max(self.param_ptr + up_param);
        if up_buf >= 0 { self.max_buf_stack = self.max_buf_stack.max(self.first + up_buf); }
        if a[at + H_FD] != 0 { let k = self.fmem_ptr; self.font_info[k].set_sc(0); }
        self.web_head();
        let n = self.cm_arena[at + H_RES];
        let p = self.tok_alloc(n);
        if n > 0 { self.toks.copy_cells_from(p + 1, &self.cm_arena, res, n); }
        self.toks[p + 1 + n] = 0;
        self.def_ref = p;
        let a = &self.cm_arena;
        let (cmd, chr, cs, tok, align, loc) = (a[at + H_CMD], a[at + H_CHR], a[at + H_CS], a[at + H_TOK], a[at + H_ALIGN], a[at + H_LOC]);
        (self.cur_cmd, self.cur_chr, self.cur_cs, self.cur_tok) = (cmd, chr, cs, tok);
        self.align_state += align;
        self.set_loc(self.loc() + loc);
    }

    #[cold]
    #[inline(never)]
    fn cm_record(&mut self, key: &[i32], h: i32, site: i32, check: Option<i32>) {
        let (b, ps) = (self.start(), self.param_start());
        let keys: Vec<i32> = (ps..self.param_ptr).map(|k| self.param_stack[k]).filter(|&p| p != NULL).collect();
        self.v_image.cm.site_rec[site] += 1;
        self.host.hv.case_memo.r = Rec {
            check, key_cells: key.to_vec(), keys, key_hash: h, site, bodies: vec![b], block: b,
            loc0: self.loc(), in0: self.input_ptr, floor: ps, param0: self.param_ptr, cond0: self.cond_ptr,
            var0: self.var_used, errors0: self.error_count, history0: self.history, interaction0: self.interaction,
            first0: self.first, pool0: self.pool_ptr, str0: self.str_ptr, tb0: self.tb_ptr, tx0: self.tx_ptr,
            hash0: self.hash_high, fmem0: self.fmem_ptr, save0: self.save_ptr, nest0: self.nest_ptr,
            level0: self.cur_level, align0: self.align_state, obs0: self.host.world.log.len(),
            term0: self.host.world.term_written, offsets0: (self.file_offset, self.term_offset),
            cur_ptr0: self.cur_ptr, exp0: self.expand_depth_count, saved_in: self.max_in_stack,
            saved_param: self.max_param_stack, saved_buf: self.max_buf_stack, real_expand_depth: self.expand_depth,
            body_seen: vec![0; BODY_CACHE], ..Rec::default()
        };
        (self.max_in_stack, self.max_param_stack, self.max_buf_stack, self.expand_depth) =
            (self.input_ptr - 1, self.param_ptr, self.first, self.expand_depth_count + 1);
        self.v_image.cm.rec = 1;
        self.interrupt = CASE_MEMO_INTERRUPT;
        self.scan_pdf_ext_toks();
        if self.v_image.cm.rec == 0 {
            if let Some(k) = check { self.cm_check_failed(k, "an error"); }
            return;
        }
        self.cm_event(false, 0);
        let up = self.cm_unlower();
        if let Some(why) = self.cm_end_check() { self.cm_abort(why); }
        let r = std::mem::take(&mut self.host.hv.case_memo.r);
        if check.is_none() { let v = &mut self.v_image.cm; v.credit = (v.credit - RECORD_COST - r.levels / 4).max(0); }
        if r.abort.is_none() && check.is_none() && r.levels < WORK_MIN && self.v_image.cm.mode != MODE_CHECK {
            self.v_image.cm.stats[12] += 1;
            self.v_image.cm.site_small[r.site] += 1;
            self.cm_never(r.key_hash);
            self.host.hv.case_memo.r = r;
            return;
        }
        let made = match r.abort { Some(why) => Err(why), None => self.cm_entry(&r, up) };
        match (made, check) {
            (Err(why), Some(k)) => self.cm_check_failed(k, why),
            (Err(why), None) => { self.cm_note_reason(why); self.v_image.cm.stats[3] += 1; self.cm_never(r.key_hash); }
            (Ok(e), Some(k)) => match self.cm_compare(k, &e) { Some(why) => self.cm_check_failed(k, why), None => self.v_image.cm.stats[9] += 1 },
            (Ok(e), None) => { self.cm_store(e, r.key_hash); self.v_image.cm.stats[2] += 1; }
        }
    }

    fn cm_unlower(&mut self) -> (i32, i32, i32) {
        self.v_image.cm.rec = 0;
        if self.interrupt == CASE_MEMO_INTERRUPT { self.interrupt = 0; }
        let r = &self.host.hv.case_memo.r;
        let up_in = if self.max_in_stack >= r.in0 { self.max_in_stack - r.in0 } else { -1 };
        let up_param = self.max_param_stack - r.param0;
        let up_buf = if self.max_buf_stack > r.first0 { self.max_buf_stack - r.first0 } else { -1 };
        self.max_in_stack = self.max_in_stack.max(r.saved_in);
        self.max_param_stack = self.max_param_stack.max(r.saved_param);
        self.max_buf_stack = if up_buf >= 0 { self.max_buf_stack.max(r.saved_buf) } else { r.saved_buf };
        self.expand_depth = r.real_expand_depth;
        (up_in, up_param, up_buf)
    }

    #[cold]
    #[inline(never)]
    pub fn case_memo_on_error(&mut self) {
        if self.v_image.cm.rec != 0 {
            self.cm_unlower();
            if self.host.hv.case_memo.r.check.is_none() {
                self.cm_note_reason("an error");
                self.v_image.cm.stats[3] += 1;
                let h = self.host.hv.case_memo.r.key_hash;
                self.cm_never(h);
            }
        }
    }

    fn cm_end_check(&self) -> Option<&'static str> {
        let r = &self.host.hv.case_memo.r;
        if self.input_ptr != r.in0 || self.state() != TOKEN_LIST || self.start() != r.block || self.param_start() != r.floor || self.param_ptr != r.param0 { return Some("the input"); }
        if self.cond_ptr != r.cond0 || r.cond_depth != 0 || !r.expr_stack.is_empty() || self.var_used != r.var0 { return Some("the nodes"); }
        if self.error_count != r.errors0 || self.history != r.history0 || self.interaction != r.interaction0 || self.interrupt != 0 { return Some("an error"); }
        if self.host.world.log.len() != r.obs0 || self.host.world.term_written != r.term0 || (self.file_offset, self.term_offset) != r.offsets0 { return Some("printing or the world"); }
        if self.hash_high != r.hash0 { return Some("a name made"); }
        if self.pool_ptr != r.pool0 || self.str_ptr != r.str0 || self.fmem_ptr != r.fmem0 || self.cur_ptr != r.cur_ptr0 { return Some("strings or fonts"); }
        if self.tb_ptr != r.tb0 || self.tx_ptr != r.tx0 || self.csname_depth != 0 || self.save_ptr != r.save0 || self.nest_ptr != r.nest0 || self.cur_level != r.level0 { return Some("the stacks"); }
        if self.v_webmem.fine != 0 || self.arith_error { return Some("main memory"); }
        None
    }

    #[cold]
    pub fn cm_abort(&mut self, why: &'static str) { self.host.hv.case_memo.r.abort.get_or_insert(why); }

    fn cm_note_reason(&mut self, why: &'static str) {
        let v = &mut self.host.hv.case_memo.reasons;
        match v.iter_mut().find(|e| e.0 == why) { Some(e) => e.1 += 1, None => v.push((why, 1)) }
    }

    #[cold]
    fn cm_check_failed(&mut self, k: i32, why: &'static str) {
        self.v_image.cm.stats[10] += 1;
        let h = self.v_image.cm.e_hash[k];
        crate::platform::write_stderr(format!("case memo check: key {h:08x} differs in {why}\n").as_bytes());
        self.cm_drop(k);
    }

    fn cm_idx_remove(&mut self, k: i32, h: i32) {
        let (want, mut s) = (k + 1, ((h as u32) >> 1) as usize & (SLOTS - 1));
        loop {
            let v = self.v_image.cm.e_idx[s as i32];
            if v == 0 { return; }
            if v == want { break; }
            s = (s + 1) & (SLOTS - 1);
        }
        let mut next = (s + 1) & (SLOTS - 1);
        loop {
            let v = self.v_image.cm.e_idx[next as i32];
            if v == 0 { self.v_image.cm.e_idx[s as i32] = 0; break; }
            let home = ((self.v_image.cm.e_hash[v - 1] as u32) >> 1) as usize & (SLOTS - 1);
            if (s.wrapping_sub(home) & (SLOTS - 1)) < (next.wrapping_sub(home) & (SLOTS - 1)) {
                self.v_image.cm.e_idx[s as i32] = v;
                s = next;
            }
            next = (next + 1) & (SLOTS - 1);
        }
    }

    fn cm_drop(&mut self, k: i32) {
        let (at, h) = (self.v_image.cm.e_at[k], self.v_image.cm.e_hash[k]);
        self.cm_idx_remove(k, h);
        self.v_image.cm.e_hash[k] = 0;
        self.v_image.cm.live -= 1;
        let mut held = Vec::new();
        self.cm_entry_blocks(at, &mut held);
        for p in held { self.delete_token_ref(p); }
    }

    fn cm_entry_blocks(&self, at: i32, held: &mut Vec<i32>) {
        let (_, cl, rd, _, _) = self.cm_parts(at);
        let a = &self.cm_arena;
        held.push(a[at + H_SIZE]);
        for i in 0..a[at + H_CL] {
            let p = cl + 3 * i;
            let t = a[p + 1] & !crate::native::ARMED_BITS;
            if t >= CALL && t < END_TEMPLATE && a[p + 2] > ANY_BODY { held.push(a[p + 2]); }
        }
        for i in 0..a[at + H_RD] {
            let p = rd + 3 * i;
            if (a[p] == RD_EQTB_LIST || a[p] == RD_MEM_LIST) && a[p + 2] != NULL { held.push(a[p + 2]); }
        }
    }

    pub fn cm_held_blocks(&self, held: &mut Vec<i32>) {
        let v = &self.v_image.cm;
        for k in 0..ENTRIES as i32 { if v.e_hash[k] != 0 { self.cm_entry_blocks(v.e_at[k], held); } }
    }

    fn cm_entry(&mut self, r: &Rec, up: (i32, i32, i32)) -> Result<Entry, &'static str> {
        let (mut cs, mut tab) = (Vec::new(), r.tab);
        let add_list = |t: &Tex, p: i32, cs: &mut Vec<i32>, tab: &mut bool| {
            let mut i = p + 1;
            loop {
                let x = t.toks[i];
                if x == 0 { break; }
                if x >= CS_TOKEN_FLAG { cs.push(x - CS_TOKEN_FLAG); } else if x >> 8 == TAB_MARK { *tab = true; }
                i += 1;
            }
        };
        for &p in &r.keys { add_list(self, p, &mut cs, &mut tab); }
        let mut bodies = r.bodies.clone();
        bodies.sort_unstable(); bodies.dedup();
        for &p in &bodies { add_list(self, p, &mut cs, &mut tab); }
        for &p in &r.lists { if p != NULL { add_list(self, p, &mut cs, &mut tab); } }
        cs.extend_from_slice(&r.extra_cs);
        cs.sort_unstable(); cs.dedup();
        let mut reads = r.reads.clone();
        reads.push((RD_EQTB, INT_BASE + ESCAPE_CHAR_CODE, self.escape_char()));
        reads.push((RD_PAR_TOKEN, 0, self.par_token));
        let mut closure = Vec::with_capacity(cs.len());
        let mut strict = r.strict.clone();
        strict.sort_unstable();
        let mut refs = vec![r.block];
        for &c in &cs {
            let w = self.eqtb[c];
            let t = w.b0() & !crate::native::ARMED_BITS;
            if t >= CALL && t < END_TEMPLATE && w.rh() != NULL && bodies.binary_search(&w.rh()).is_err() && strict.binary_search(&c).is_err() {
                closure.push((c, w.b0(), if self.toks[w.rh() + 1] == PROTECTED_TOKEN { ANY_PROTECTED } else { ANY_BODY }));
                continue;
            }
            closure.push((c, w.b0(), w.rh()));
            if t == ASSIGN_INT || t == ASSIGN_DIMEN { reads.push((RD_EQTB, w.rh(), self.eqtb[w.rh()].rh())); }
            if t == TAB_MARK || t == CAR_RET { tab = true; }
            if t >= CALL && t < END_TEMPLATE { refs.push(w.rh()); }
        }
        reads.sort_unstable(); reads.dedup();
        if reads.windows(2).any(|w| w[0].0 == w[1].0 && w[0].1 == w[1].1 && w[0].0 != RD_IFX) { return Err("a place read twice"); }
        for &(kind, _, val) in &reads { if (kind == RD_EQTB_LIST || kind == RD_MEM_LIST) && val != NULL { refs.push(val); } }
        let mut names = r.names.clone();
        names.sort_unstable(); names.dedup();
        if names.iter().any(|n| n.len() > 255) { return Err("a long name"); }
        let (res_n, key_n) = (self.tok_len(self.def_ref), r.key_cells.len() as i32);
        if res_n > KEY_CAP { return Err("a long result"); }
        let nm_cells: i32 = names.iter().map(|n| 1 + (n.len() as i32 + 3) / 4).sum();
        let size = H_SIZE + key_n + res_n + 3 * closure.len() as i32 + 3 * reads.len() as i32 + nm_cells + 2 * r.expr.len() as i32;
        if size as usize > ARENA / 2 || r.ops.len() > OPS / 2 { return Err("too large"); }
        let mut cells = Vec::with_capacity(size as usize);
        cells.extend_from_slice(&[
            key_n, res_n, closure.len() as i32, reads.len() as i32, names.len() as i32, nm_cells, r.expr.len() as i32,
            0, r.ops.len() as i32, self.loc() - r.loc0, self.align_state - r.align0, self.cur_cmd, self.cur_chr,
            self.cur_cs, self.cur_tok, up.0, up.1, up.2, r.peak_exp, r.peak_pool, r.peak_str,
            (r.peak_mem.max(res_n as i64) * 2 + 4096).min(i32::MAX as i64) as i32, r.fd_read as i32,
            self.hash_high, tab as i32, if tab { r.align0 } else { 0 }, r.levels,
        ]);
        debug_assert_eq!(cells.len() as i32, H_SIZE);
        cells.extend_from_slice(&r.key_cells);
        cells.extend_from_slice(self.toks.range(self.def_ref + 1, self.def_ref + 1 + res_n));
        for &(c, b0, rh) in &closure { cells.extend_from_slice(&[c, b0, rh]); }
        for &(kind, loc, val) in &reads { cells.extend_from_slice(&[kind, loc, val]); }
        for n in &names {
            cells.push(n.len() as i32);
            for c in n.chunks(4) {
                let mut v = 0u32;
                for (j, &b) in c.iter().enumerate() { v |= (b as u32) << (8 * j); }
                cells.push(v as i32);
            }
        }
        for &(t, n) in &r.expr { cells.extend_from_slice(&[t, n]); }
        debug_assert_eq!(cells.len() as i32, size);
        Ok(Entry { cells, ops: r.ops.clone(), refs })
    }

    fn cm_store(&mut self, e: Entry, h: i32) {
        let (size, ops_n) = (e.cells.len() as i32, e.ops.len() as i32);
        let mut slot = (0..ENTRIES as i32).find(|&k| self.v_image.cm.e_hash[k] == 0);
        if slot.is_none() || self.v_image.cm.top + size > ARENA as i32 || self.v_image.cm.ops_top + ops_n > OPS as i32 {
            for k in 0..ENTRIES as i32 {
                if self.v_image.cm.e_hash[k] != 0 {
                    let at = self.v_image.cm.e_at[k];
                    self.v_image.cm.e_hash[k] = 0; self.v_image.cm.live -= 1;
                    let mut held = Vec::new();
                    self.cm_entry_blocks(at, &mut held);
                    for p in held { self.delete_token_ref(p); }
                }
            }
            self.v_image.cm.e_idx = A([0; SLOTS]);
            self.v_image.cm.top = 0; self.v_image.cm.ops_top = 0; self.v_image.cm.stats[6] += 1;
            slot = Some(0);
        }
        let k = slot.unwrap_or(0);
        for &p in &e.refs { self.add_token_ref(p); }
        let (at, op_at) = (self.v_image.cm.top, self.v_image.cm.ops_top);
        for (i, &c) in e.cells.iter().enumerate() { self.cm_arena[at + i as i32] = c; }
        self.cm_arena[at + H_OP_AT] = op_at;
        for (i, &o) in e.ops.iter().enumerate() { self.cm_ops[op_at + i as i32] = o; }
        let v = &mut self.v_image.cm;
        (v.top, v.ops_top, v.e_at[k], v.e_hash[k]) = (at + size, op_at + ops_n, at, h);
        let mut s = ((h as u32) >> 1) as usize & (SLOTS - 1);
        while v.e_idx[s as i32] != 0 { s = (s + 1) & (SLOTS - 1); }
        v.e_idx[s as i32] = k + 1;
        v.live += 1;
    }

    fn cm_compare(&self, k: i32, e: &Entry) -> Option<&'static str> {
        let (at, a) = (self.v_image.cm.e_at[k], &self.cm_arena);
        let (res, cl, rd, nm, ex) = self.cm_parts(at);
        let size = ex + 2 * a[at + H_EX] - at;
        let parts = [(res, "the key"), (cl, "the result"), (rd, "the closure"), (nm, "the reads"), (ex, "the names"), (at + size, "the expressions")];
        for i in 0..H_SIZE {
            if i != H_OP_AT && i != H_HH && i != H_MEM && a[at + i] != e.cells[i as usize] {
                return Some(match i {
                    H_KEY | H_RES | H_CL | H_RD | H_NM | H_NM_CELLS | H_EX | H_OP_N => "the sizes",
                    H_LOC | H_ALIGN | H_CMD | H_CHR | H_CS | H_TOK => "where it ended",
                    H_TABS | H_ALIGN0 => "the alignment",
                    H_FD => "\\fontdimen",
                    _ => "the stacks' marks",
                });
            }
        }
        if size != e.cells.len() as i32 { return Some("the sizes"); }
        for i in H_SIZE..size {
            if a[at + i] != e.cells[i as usize] {
                let (old, new) = (a[at + i], e.cells[i as usize]);
                if at + i >= cl && at + i < rd && (at + i - cl) % 3 == 2 && (old <= ANY_BODY || new <= ANY_BODY || self.cm_same_body(a[at + i - 1], new, old)) {
                    continue;
                }
                return Some(parts.iter().find(|&&(end, _)| at + i < end).map_or("the expressions", |&(_, what)| what));
            }
        }
        let op_at = a[at + H_OP_AT];
        if (0..a[at + H_OP_N]).any(|i| self.cm_ops[op_at + i] != e.ops[i as usize]) { return Some("the nodes"); }
        None
    }

    #[cold]
    #[inline(never)]
    pub fn case_memo_level_ends(&mut self) {
        if self.token_type() != MACRO { return; }
        let ps = self.param_start();
        let (in0, base) = (self.host.hv.case_memo.r.in0, self.host.hv.case_memo.r.param0);
        if self.input_ptr <= in0 || ps < base { self.cm_abort("the input ended"); return; }
        self.host.hv.case_memo.r.levels += 1;
        let (b, pp, tb, tx) = (self.start(), self.param_ptr, self.tb_ptr, self.tx_ptr);
        let r = &mut self.host.hv.case_memo.r;
        let slot = ((b as u32).wrapping_mul(0x9e37_79b9) >> 22) as usize % BODY_CACHE;
        match r.body_seen.get_mut(slot) {
            Some(s) if *s == b => {}
            Some(s) => { *s = b; r.bodies.push(b); }
            None => r.bodies.push(b),
        }
        r.held.truncate((pp - base).max(0) as usize);
        let mut s = r.held.last().copied().unwrap_or(0);
        for k in base + r.held.len() as i32..pp {
            let p = self.param_stack[k];
            if p != NULL { s += crate::toks::CLASS_CAP[(self.toks[p] & 0xFF) as usize] as i64 + 1; }
            r.held.push(s);
        }
        r.peak_mem = r.peak_mem.max(s + (tb - r.tb0) as i64 + (tx - r.tx0) as i64);
        r.held.truncate((ps - base) as usize);
    }

    fn cm_event(&mut self, pushed: bool, extra: i32) {
        let (cond0, mut p, mut d) = (self.host.hv.case_memo.r.cond0, self.cond_ptr, 0);
        while p != cond0 {
            if p == NULL { self.cm_abort("a condition ended that began before"); return; }
            p = self.link(p); d += 1;
        }
        let before = if pushed { d - 1 } else { d };
        let r = &mut self.host.hv.case_memo.r;
        let pops = r.cond_depth - before;
        if before < 0 || pops < 0 { r.abort.get_or_insert("a condition ended that began before"); return; }
        for _ in 0..pops { r.ops.push(OP_COND_POP); }
        if pushed { r.ops.push(OP_COND_PUSH); }
        r.cond_depth = d;
        if self.var_used != r.var0 + IF_NODE_SIZE * d + EXPR_NODE_SIZE * r.expr_stack.len() as i32 + extra {
            self.cm_abort("a node of another kind");
        }
    }

    #[cold]
    #[inline(never)]
    pub fn case_memo_insert_relax(&mut self) {
        if self.cond_ptr == self.host.hv.case_memo.r.cond0 { self.cm_abort("a condition that began before"); }
    }

    #[cold]
    #[inline(never)]
    pub fn case_memo_cond(&mut self) {
        match self.cur_chr & (UNLESS_CODE - 1) {
            IF_VOID_CODE | IF_HBOX_CODE | IF_VBOX_CODE => self.cm_abort("a box"),
            IF_EOF_CODE => self.cm_abort("\\ifeof"),
            IF_FONT_CHAR_CODE => self.cm_abort("\\iffontchar"),
            IF_PDFPRIMITIVE_CODE => self.cm_abort("\\ifpdfprimitive"),
            IF_VMODE_CODE | IF_HMODE_CODE | IF_MMODE_CODE | IF_INNER_CODE => {
                let m = self.mode(); self.host.hv.case_memo.r.reads.push((RD_MODE, 0, m));
            }
            _ => {}
        }
        self.cm_event(true, 0);
    }

    #[cold]
    #[inline(never)]
    pub fn case_memo_expr_push(&mut self, q: i32) {
        self.cm_event(false, EXPR_NODE_SIZE);
        let (link, t, n) = (self.link(q), self.mem[q + 2].rh(), self.mem[q + 3].rh());
        let r = &mut self.host.hv.case_memo.r;
        if (link != NULL && r.expr_stack.last() != Some(&link)) || r.expr_stack.len() >= EXPR_CAP {
            r.abort.get_or_insert("an expression"); return;
        }
        r.ops.push(if link == NULL { OP_EXPR_PUSH } else { OP_EXPR_PUSH_LINKED });
        r.expr.push((t, n)); r.expr_stack.push(q);
    }

    #[cold]
    #[inline(never)]
    pub fn case_memo_expr_pop(&mut self, q: i32) {
        self.cm_event(false, 0);
        let r = &mut self.host.hv.case_memo.r;
        if r.expr_stack.pop() != Some(q) { r.abort.get_or_insert("an expression"); return; }
        r.ops.push(OP_EXPR_POP);
    }

    #[cold]
    #[inline(never)]
    pub fn case_memo_tab(&mut self) {
        if self.align_state == 0 { self.cm_abort("an & or \\cr at align_state 0"); }
        self.host.hv.case_memo.r.tab = true;
    }

    #[cold]
    #[inline(never)]
    pub fn case_memo_ifx(&mut self, n: i32, m: i32, b: bool) {
        if n == 0 || m == 0 { self.cm_abort("an \\ifx of no name"); return; }
        self.host.hv.case_memo.r.reads.push((RD_IFX, n, 2 * m + b as i32));
    }

    #[cold]
    #[inline(never)]
    pub fn case_memo_strict(&mut self, cs: i32) {
        if cs != 0 { self.host.hv.case_memo.r.strict.push(cs); }
    }

    #[cold]
    #[inline(never)]
    pub fn case_memo_read(&mut self, kind: i32, loc: i32) {
        let v = self.cm_value(kind, loc);
        let r = &mut self.host.hv.case_memo.r;
        r.reads.push((kind, loc, v));
        if kind == RD_EQTB_LIST || kind == RD_MEM_LIST { r.lists.push(v); }
    }

    #[cold]
    #[inline(never)]
    pub fn case_memo_cs_text(&mut self, p: i32) {
        if p >= FONT_ID_BASE && p < UNDEFINED_CONTROL_SEQUENCE { self.case_memo_read(RD_TEXT, p); }
    }

    #[cold]
    #[inline(never)]
    pub fn case_memo_fontdimen(&mut self) {
        self.case_memo_read(RD_FONT, self.cur_val);
        self.host.hv.case_memo.r.fd_read = true;
    }

    #[cold]
    #[inline(never)]
    pub fn case_memo_font_unit(&mut self, k: i32) {
        self.case_memo_read(RD_EQTB, CUR_FONT_LOC);
        let f = self.cur_font();
        self.case_memo_read(RD_FONT, k + self.param_base[f]);
    }

    #[cold]
    #[inline(never)]
    pub fn case_memo_csname(&mut self) {
        if self.eq_type(self.cur_cs) == UNDEFINED_CS { self.cm_abort("\\csname of an undefined name"); }
        let c = self.cur_cs;
        self.host.hv.case_memo.r.extra_cs.push(c);
    }

    #[cold]
    #[inline(never)]
    pub fn case_memo_ifcsname(&mut self, m: i32) {
        if self.cur_cs == UNDEFINED_CONTROL_SEQUENCE {
            let name = self.buffer.range(self.first, m).to_vec();
            self.host.hv.case_memo.r.names.push(name);
        } else {
            let c = self.cur_cs;
            self.host.hv.case_memo.r.extra_cs.push(c);
        }
    }

    #[cold]
    #[inline(never)]
    pub fn case_memo_strings(&mut self, made: i32) {
        let (pool, strs) = (self.pool_ptr, self.str_ptr + made);
        let r = &mut self.host.hv.case_memo.r;
        r.peak_pool = r.peak_pool.max(pool - r.pool0);
        r.peak_str = r.peak_str.max(strs - r.str0);
    }

    #[cold]
    #[inline(never)]
    pub fn expand_depth_reached(&mut self, need: i32) {
        if self.v_image.cm.rec != 0 {
            let r = &mut self.host.hv.case_memo.r;
            if need < r.real_expand_depth {
                r.peak_exp = r.peak_exp.max(need - r.exp0);
                self.expand_depth = need + 1;
                return;
            }
            self.cm_unlower();
        }
        self.overflow(b"expansion depth", self.expand_depth);
    }

    #[cold]
    #[inline(never)]
    pub fn case_memo_convert(&mut self, c: i32) {
        match c {
            NUMBER_CODE | ROMAN_NUMERAL_CODE | STRING_CODE | MEANING_CODE | EXPANDED_CODE | ETEX_REVISION_CODE | PDFTEX_REVISION_CODE
            | PDFTEX_BANNER_CODE | PDF_STRCMP_CODE | PDF_ESCAPE_STRING_CODE | PDF_ESCAPE_NAME_CODE | PDF_ESCAPE_HEX_CODE
            | PDF_UNESCAPE_HEX_CODE => {}
            _ => self.cm_abort("a convert command"),
        }
    }

    #[cold]
    #[inline(never)]
    pub fn case_memo_internal(&mut self) {
        let m = self.cur_chr;
        match self.cur_cmd {
            DEF_CODE | TOKS_REGISTER | ASSIGN_TOKS | SET_FONT | DEF_FONT | DEF_FAMILY | LETTERSPACE_FONT | PDF_COPY_FONT | CHAR_GIVEN
            | MATH_GIVEN | ASSIGN_DIMEN | ASSIGN_FONT_DIMEN | REGISTER => {}
            ASSIGN_FONT_INT if m <= 1 => {}
            LAST_ITEM if m >= ETEX_EXPR && m - ETEX_EXPR + INT_VAL <= DIMEN_VAL => {}
            ASSIGN_INT => self.cm_abort("the clock"),
            _ => self.cm_abort("an internal quantity"),
        }
    }

    pub fn cm_report(&self) -> String {
        let s = &self.v_image.cm.stats;
        let mut o = format!(
            "cm: calls {}, replayed {}, recorded {}, stopped {}, context {}, changed {}, emptied {}, no room {}, first calls {}, checked {}, check failed {}, never {}, small {}, struck {}, place left {}, asleep {}\n",
            s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7], s[8], s[9], s[10], s[11], s[12], s[13], s[14], s[15]
        );
        for (why, n) in &self.host.hv.case_memo.reasons { o += &format!("cm stopped: {why} {n}\n"); }
        o
    }
}
