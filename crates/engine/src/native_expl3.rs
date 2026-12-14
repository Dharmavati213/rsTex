#![forbid(unsafe_code)]
#![deny(unreachable_patterns, unused_variables)]
#![allow(non_snake_case, unused_imports)]

use std::collections::HashMap;

use crate::access::*;
use crate::consts::*;
use crate::host::*;
use crate::raw::*;
use crate::state::*;

const BLOCK_SIZE: usize = 64;
const NUM_CODEPOINTS: u32 = 0x11_0000;
const NUM_INDEX_BLOCKS: usize = (NUM_CODEPOINTS as usize) / BLOCK_SIZE; // 17408

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Stage {
    #[default]
    Idle,
    WaitIorMap,
    WaitFinalize,
}

#[derive(Default)]
pub struct HVars {
    pub watch_cs: i32,
    stage: Stage,
    state: Option<Expl3CodepointState>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum PropKind {
    Category = 0,
    Grapheme = 1,
    Lowercase = 2,
    Uppercase = 3,
    Wordbreak = 4,
}

impl PropKind {
    fn from_bytes(b: &[u8]) -> Option<Self> {
        match b {
            b"category" => Some(Self::Category),
            b"grapheme" => Some(Self::Grapheme),
            b"lowercase" => Some(Self::Lowercase),
            b"uppercase" => Some(Self::Uppercase),
            b"wordbreak" => Some(Self::Wordbreak),
            _ => None,
        }
    }

    fn name(self) -> &'static [u8] {
        match self {
            Self::Category => b"category",
            Self::Grapheme => b"grapheme",
            Self::Lowercase => b"lowercase",
            Self::Uppercase => b"uppercase",
            Self::Wordbreak => b"wordbreak",
        }
    }
}

struct PropAccum {
    kind: PropKind,
    index_font: i32,
    default_val: i32,
    next_cp: u32,
    pos: usize,
    cur_block: [i32; BLOCK_SIZE],
    cur_len: usize,
    block_map: HashMap<[i32; BLOCK_SIZE], i32>,
    blocks: Vec<[i32; BLOCK_SIZE]>,
    finalized: bool,
}

impl PropAccum {
    fn new(kind: PropKind, index_font: i32, default_val: i32) -> Self {
        Self {
            kind,
            index_font,
            default_val,
            next_cp: 0,
            pos: 0,
            cur_block: [0; BLOCK_SIZE],
            cur_len: 0,
            block_map: HashMap::with_capacity(512),
            blocks: Vec::with_capacity(512),
            finalized: false,
        }
    }

    #[inline]
    fn save_blocks(&mut self, count: usize, font_info: &mut A<Word, FONT_MEM_CAP>, param_base: i32) -> Option<i32> {
        let mut created = None;
        let id = if let Some(&existing) = self.block_map.get(&self.cur_block) {
            existing
        } else {
            let new_id = (self.blocks.len() + 1) as i32;
            self.blocks.push(self.cur_block);
            self.block_map.insert(self.cur_block, new_id);
            created = Some(new_id);
            new_id
        };
        debug_assert!(self.pos + count <= NUM_INDEX_BLOCKS);
        let base = param_base + 1 + self.pos as i32;
        for i in 0..(count as i32) {
            font_info[base + i].set_sc(id);
        }
        self.pos += count;
        self.cur_len = 0;
        created
    }

    #[inline]
    fn push_one(&mut self, val: i32, font_info: &mut A<Word, FONT_MEM_CAP>, param_base: i32) -> Option<i32> {
        self.cur_block[self.cur_len] = val;
        self.cur_len += 1;
        let created = if self.cur_len == BLOCK_SIZE {
            self.save_blocks(1, font_info, param_base)
        } else {
            None
        };
        self.next_cp += 1;
        created
    }

    #[inline]
    fn fill_to(&mut self, target_cp: u32, val: i32, font_info: &mut A<Word, FONT_MEM_CAP>, param_base: i32) -> [Option<i32>; 2] {
        let mut created = [None, None];
        let mut ci = 0;
        if target_cp <= self.next_cp {
            return created;
        }
        let mut rem = (target_cp - self.next_cp) as usize;
        if self.cur_len > 0 {
            let take = rem.min(BLOCK_SIZE - self.cur_len);
            self.cur_block[self.cur_len..self.cur_len + take].fill(val);
            self.cur_len += take;
            rem -= take;
            if self.cur_len == BLOCK_SIZE {
                if let Some(id) = self.save_blocks(1, font_info, param_base) {
                    created[ci] = Some(id);
                    ci += 1;
                }
            }
        }
        let full = rem / BLOCK_SIZE;
        let tail = rem % BLOCK_SIZE;
        if full > 0 {
            self.cur_block = [val; BLOCK_SIZE];
            if let Some(id) = self.save_blocks(full, font_info, param_base) {
                created[ci] = Some(id);
            }
        }
        if tail > 0 {
            self.cur_block[..tail].fill(val);
            self.cur_len = tail;
        }
        self.next_cp = target_cp;
        created
    }
}

struct Expl3CodepointState {
    stream: i32,
    ior_get_cs: i32,
    auxi_w_cs: i32,
    tmpa_tl_cs: i32,
    ior_cs: i32,
    finalize_cs: i32,
    intarray_font_eq: i32,
    props: [PropAccum; 5],
    categories: HashMap<Vec<u8>, i32>,
    grapheme_ranges: HashMap<u32, (Option<u32>, i32)>,
    wordbreak_ranges: HashMap<u32, (Option<u32>, i32)>,
}

const EXPECTED_MACROS: &[(&[u8], u64)] = &[
    (b"__codepoint_add:nn", 0x91995ba746140ef1),
    (b"__codepoint_data_auxi:w", 0x58e3f2245817e549),
    (b"__codepoint_data_auxii:w", 0xd3a48b31a32f9687),
    (b"__codepoint_data_auxiii:w", 0x88e6fea7dc4db31b),
    (b"__codepoint_data_auxiv:w", 0x09b0da09cb0cb834),
    (b"__codepoint_data_auxv:nnnnw", 0x910210306d6711e9),
    (b"__codepoint_data_auxvi:nn", 0xb76bdcc1fe1157df),
    (b"__codepoint_data_auxvi:w", 0x1640f2bb2dbbd8d8),
    (b"__codepoint_data_category:n", 0x744f849de5f37867),
    (b"__codepoint_data_offset:nn", 0x07bc7fab9b856a7b),
    (b"__codepoint_data_property:nnnn", 0x4dcfee77644c5a69),
    (b"__codepoint_finalize_blocks:n", 0xe7429c943e3197dd),
    (b"__codepoint_finalize_blocks:nnn", 0xfa8c67ef99ab74dc),
    (b"__codepoint_finalize_blocks:nnnw", 0xa8b6429ad4abe69a),
    (b"__codepoint_finalize_blocks_aux:n", 0x8aba77824809797a),
    (b"__codepoint_range:nnn", 0x084b311776a75eae),
    (b"__codepoint_range:nnnn", 0x1a8eb8d71a69346b),
    (b"__codepoint_range:nno", 0xc7d3606cfefe79c4),
    (b"__codepoint_range:nnv", 0xeaf6d2980604365e),
    (b"__codepoint_range_aux:nnn", 0x8fc9373146853e38),
    (b"__codepoint_save_blocks:nn", 0x78f10395fd0c54ab),
    (b"ior_str_map_inline:Nn", 0x9ec15b32c32676a8),
    (b"intarray_new:cn", 0xb03bef948d366dd2),
    (b"__kernel_intarray_gset:Nnn", 0xfa32fc62960f73c6),
];

fn parse_roman(s: &[u8]) -> Option<u32> {
    if s.is_empty() {
        return Some(0);
    }
    fn val(b: u8) -> Option<u32> {
        match b {
            b'i' => Some(1),
            b'v' => Some(5),
            b'x' => Some(10),
            b'l' => Some(50),
            b'c' => Some(100),
            b'd' => Some(500),
            b'm' => Some(1000),
            _ => None,
        }
    }
    let mut total: u32 = 0;
    let mut i = 0;
    while i < s.len() {
        let v1 = val(s[i])?;
        if i + 1 < s.len() {
            let v2 = val(s[i + 1])?;
            if v1 < v2 {
                total = total.checked_add(v2 - v1)?;
                i += 2;
                continue;
            }
        }
        total = total.checked_add(v1)?;
        i += 1;
    }
    Some(total)
}

fn format_roman(mut n: u32) -> Vec<u8> {
    if n == 0 {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(16);
    const SYMS: &[(u32, &[u8])] = &[
        (1000, b"m"),
        (900, b"cm"),
        (500, b"d"),
        (400, b"cd"),
        (100, b"c"),
        (90, b"xc"),
        (50, b"l"),
        (40, b"xl"),
        (10, b"x"),
        (9, b"ix"),
        (5, b"v"),
        (4, b"iv"),
        (1, b"i"),
    ];
    for &(v, sym) in SYMS {
        while n >= v {
            out.extend_from_slice(sym);
            n -= v;
        }
    }
    out
}

fn codepoint_key_bytes(cp: u32, prefix: &[u8], suffix: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(prefix.len() + 4 + suffix.len());
    out.extend_from_slice(prefix);
    if cp == 0x20 {
        out.push(b' ');
    } else if cp < 0x80 {
        out.push(cp as u8);
    } else if cp < 0x800 {
        out.push((0xC0 | (cp >> 6)) as u8);
        out.push((0x80 | (cp & 0x3F)) as u8);
    } else if cp < 0x10000 {
        out.push((0xE0 | (cp >> 12)) as u8);
        out.push((0x80 | ((cp >> 6) & 0x3F)) as u8);
        out.push((0x80 | (cp & 0x3F)) as u8);
    } else {
        out.push((0xF0 | (cp >> 18)) as u8);
        out.push((0x80 | ((cp >> 12) & 0x3F)) as u8);
        out.push((0x80 | ((cp >> 6) & 0x3F)) as u8);
        out.push((0x80 | (cp & 0x3F)) as u8);
    }
    out.extend_from_slice(suffix);
    out
}

#[inline]
fn parse_ascii_hex(b: &[u8]) -> Option<u32> {
    let b = b.trim_ascii();
    if b.is_empty() {
        return None;
    }
    let mut val = 0u32;
    for &ch in b {
        let d = match ch {
            b'0'..=b'9' => ch - b'0',
            b'a'..=b'f' => ch - b'a' + 10,
            b'A'..=b'F' => ch - b'A' + 10,
            _ => return None,
        };
        val = val.checked_mul(16)?.checked_add(d as u32)?;
    }
    Some(val)
}

fn parse_ascii_i32(b: &[u8]) -> Option<i32> {
    std::str::from_utf8(b).ok()?.trim().parse::<i32>().ok()
}

#[inline]
fn line_end(data: &[u8]) -> usize {
    let mut chunks = data.chunks_exact(8);
    let mut at = 0;
    const ONES: u64 = 0x0101_0101_0101_0101;
    const HIGHS: u64 = 0x8080_8080_8080_8080;
    for w in &mut chunks {
        let w = u64::from_le_bytes(w.try_into().unwrap());
        let a = w ^ (ONES * b'\n' as u64);
        let b = w ^ (ONES * b'\r' as u64);
        let z = ((a.wrapping_sub(ONES) & !a) | (b.wrapping_sub(ONES) & !b)) & HIGHS;
        if z != 0 {
            return at + (z.trailing_zeros() / 8) as usize;
        }
        at += 8;
    }
    at + chunks.remainder().iter().position(|&b| b == b'\n' || b == b'\r').unwrap_or(chunks.remainder().len())
}

impl Tex {
    fn intern_block_clist(&mut self, kind: PropKind, id: i32) {
        let mut name = Vec::with_capacity(48);
        name.extend_from_slice(b"l__codepoint_");
        name.extend_from_slice(kind.name());
        name.extend_from_slice(b"_block_");
        let mut buf = [0u8; 16];
        let mut v = id as u32;
        let mut n = 0usize;
        if v == 0 {
            buf[0] = b'0';
            n = 1;
        } else {
            while v > 0 {
                buf[n] = b'0' + (v % 10) as u8;
                v /= 10;
                n += 1;
            }
            buf[..n].reverse();
        }
        name.extend_from_slice(&buf[..n]);
        name.extend_from_slice(b"_clist");
        self.intern_cs_bytes(&name);
    }

    #[inline]
    fn intern_block_ids(&mut self, kind: PropKind, ids: [Option<i32>; 2]) {
        if let Some(id) = ids[0] {
            self.intern_block_clist(kind, id);
        }
        if let Some(id) = ids[1] {
            self.intern_block_clist(kind, id);
        }
    }

    fn expl3_tok_bytes(&self, ptr: i32) -> Option<Vec<u8>> {
        let mut p = ptr + 1;
        if self.toks[p] == END_MATCH_TOKEN {
            p += 1;
        }
        let mut out = Vec::new();
        while self.toks[p] != 0 {
            let t = self.toks[p];
            p += 1;
            if t >= CS_TOKEN_FLAG {
                return None;
            }
            if t == SPACE_TOKEN {
                out.push(b' ');
            } else {
                let cmd = t >> 8;
                if cmd == LETTER || cmd == OTHER_CHAR {
                    out.push((t & 255) as u8);
                } else {
                    return None;
                }
            }
        }
        Some(out)
    }

    fn expl3_two_group_tok_bytes(&self, ptr: i32) -> Option<(Vec<u8>, Vec<u8>)> {
        let mut p = ptr + 1;
        if self.toks[p] == END_MATCH_TOKEN {
            p += 1;
        }
        let mut groups = [Vec::new(), Vec::new()];
        for g in 0..2 {
            let t = self.toks[p];
            if (t >> 8) != LEFT_BRACE {
                return None;
            }
            p += 1;
            while self.toks[p] != 0 {
                let tok = self.toks[p];
                p += 1;
                if tok >= CS_TOKEN_FLAG {
                    return None;
                }
                let cmd = tok >> 8;
                if cmd == RIGHT_BRACE {
                    break;
                }
                if tok == SPACE_TOKEN {
                    groups[g].push(b' ');
                } else if cmd == LETTER || cmd == OTHER_CHAR {
                    groups[g].push((tok & 255) as u8);
                } else {
                    return None;
                }
            }
        }
        if self.toks[p] != 0 {
            return None;
        }
        let [g0, g1] = groups;
        Some((g0, g1))
    }

    fn expl3_read_tl_int(&self, name: &[u8]) -> Option<i32> {
        let cs = self.find_cs(name);
        if cs == UNDEFINED_CONTROL_SEQUENCE {
            return None;
        }
        let ty = self.eq_type(cs) & !crate::native::ARMED_BITS;
        if ty < CALL || ty > LONG_OUTER_CALL {
            return None;
        }
        let bytes = self.expl3_tok_bytes(self.equiv(cs))?;
        parse_ascii_i32(&bytes)
    }

    fn expl3_read_tl_empty(&self, name: &[u8]) -> bool {
        let cs = self.find_cs(name);
        if cs == UNDEFINED_CONTROL_SEQUENCE {
            return false;
        }
        let ty = self.eq_type(cs) & !crate::native::ARMED_BITS;
        if ty < CALL || ty > LONG_OUTER_CALL {
            return false;
        }
        matches!(self.expl3_tok_bytes(self.equiv(cs)), Some(v) if v.is_empty())
    }

    pub(crate) fn expl3_on_open_in(&mut self, f: FileId, name: &[u8]) {
        if !self.ini_version || name != b"UnicodeData.txt" {
            return;
        }
        if !self.v_print.xord_identity
            || self.tracing_macros() > 0
            || self.tracing_commands() > 0
            || self.tracing_assigns() > 0
            || self.tracing_stats() > 1
            || self.global_defs() != 0
            || self.after_token != 0
            || self.interrupt != 0
        {
            return;
        }
        let stream = f - READ_FILE_BASE;
        if !(0..16).contains(&stream) {
            return;
        }
        let ior_cs = self.find_cs(b"g__codepoint_data_ior");
        if ior_cs == UNDEFINED_CONTROL_SEQUENCE || self.eq_type(ior_cs) != CHAR_GIVEN || self.equiv(ior_cs) != stream {
            return;
        }
        let block_sz_cs = self.find_cs(b"c__codepoint_block_size_int");
        if block_sz_cs == UNDEFINED_CONTROL_SEQUENCE
            || self.eq_type(block_sz_cs) != MATH_GIVEN
            || self.equiv(block_sz_cs) != BLOCK_SIZE as i32
        {
            return;
        }
        let font_int_cs = self.find_cs(b"g__intarray_font_int");
        if font_int_cs == UNDEFINED_CONTROL_SEQUENCE || self.eq_type(font_int_cs) != ASSIGN_INT {
            return;
        }
        let intarray_font_eq = self.equiv(font_int_cs);
        if self.eqtb[intarray_font_eq].int() < 0 {
            return;
        }

        // Verify all required expl3 codepoint macros match known hashes.
        for &(mname, expected_hash) in EXPECTED_MACROS {
            let cs = self.find_cs(mname);
            if cs == UNDEFINED_CONTROL_SEQUENCE {
                return;
            }
            let ty = self.eq_type(cs) & !crate::native::ARMED_BITS;
            if ty < CALL || ty > LONG_OUTER_CALL {
                return;
            }
            if self.native_macro_hash(cs, self.equiv(cs)) != expected_hash {
                return;
            }
        }

        let auxi_w_cs = self.find_cs(b"__codepoint_data_auxi:w");
        let ior_get_cs = self.find_cs(b"ior_get:NN");
        let tmpa_tl_cs = self.find_cs(b"l__codepoint_tmpa_tl");
        let ior_map_cs = self.find_cs(b"__ior_map_variable:NNNn");
        let finalize_cs = self.find_cs(b"__codepoint_finalize_blocks:n");
        if ior_get_cs == UNDEFINED_CONTROL_SEQUENCE
            || tmpa_tl_cs == UNDEFINED_CONTROL_SEQUENCE
            || ior_map_cs == UNDEFINED_CONTROL_SEQUENCE
        {
            return;
        }

        let prop_specs: [(PropKind, &[u8], &[u8], &[u8], &[u8], &[u8], &[u8]); 5] = [
            (
                PropKind::Category,
                b"g__codepoint_category_index_intarray",
                b"l__codepoint_category_default_tl",
                b"l__codepoint_category_pos_tl",
                b"l__codepoint_category_next_tl",
                b"l__codepoint_category_block_tl",
                b"l__codepoint_category_block_clist",
            ),
            (
                PropKind::Grapheme,
                b"g__codepoint_grapheme_index_intarray",
                b"l__codepoint_grapheme_default_tl",
                b"l__codepoint_grapheme_pos_tl",
                b"l__codepoint_grapheme_next_tl",
                b"l__codepoint_grapheme_block_tl",
                b"l__codepoint_grapheme_block_clist",
            ),
            (
                PropKind::Lowercase,
                b"g__codepoint_lowercase_index_intarray",
                b"l__codepoint_lowercase_default_tl",
                b"l__codepoint_lowercase_pos_tl",
                b"l__codepoint_lowercase_next_tl",
                b"l__codepoint_lowercase_block_tl",
                b"l__codepoint_lowercase_block_clist",
            ),
            (
                PropKind::Uppercase,
                b"g__codepoint_uppercase_index_intarray",
                b"l__codepoint_uppercase_default_tl",
                b"l__codepoint_uppercase_pos_tl",
                b"l__codepoint_uppercase_next_tl",
                b"l__codepoint_uppercase_block_tl",
                b"l__codepoint_uppercase_block_clist",
            ),
            (
                PropKind::Wordbreak,
                b"g__codepoint_wordbreak_index_intarray",
                b"l__codepoint_wordbreak_default_tl",
                b"l__codepoint_wordbreak_pos_tl",
                b"l__codepoint_wordbreak_next_tl",
                b"l__codepoint_wordbreak_block_tl",
                b"l__codepoint_wordbreak_block_clist",
            ),
        ];

        let mut accums = Vec::with_capacity(5);
        for &(kind, idx_name, def_name, pos_name, next_name, blk_name, clist_name) in &prop_specs {
            let idx_cs = self.find_cs(idx_name);
            if idx_cs == UNDEFINED_CONTROL_SEQUENCE || self.eq_type(idx_cs) != SET_FONT {
                return;
            }
            let font_id = self.equiv(idx_cs);
            if font_id <= NULL_FONT || font_id > self.font_ptr || self.font_params[font_id] != NUM_INDEX_BLOCKS as i32 {
                return;
            }
            let Some(def_val) = self.expl3_read_tl_int(def_name) else { return; };
            if self.expl3_read_tl_int(pos_name) != Some(0)
                || self.expl3_read_tl_int(next_name) != Some(0)
                || self.expl3_read_tl_int(blk_name) != Some(1)
                || !self.expl3_read_tl_empty(clist_name)
            {
                return;
            }
            accums.push(PropAccum::new(kind, font_id, def_val));
        }

        let mut categories = HashMap::with_capacity(40);
        let mut grapheme_ranges = HashMap::with_capacity(1024);
        let mut wordbreak_ranges = HashMap::with_capacity(1024);

        for p in (EQTB_SIZE + 1)..=(EQTB_SIZE + self.hash_high) {
            let s = self.text(p);
            let nm = self.str_pool.range(self.str_start[s], self.str_start[s + 1]);
            if !nm.starts_with(b"l__codepoint_") || !nm.ends_with(b"_tl") {
                continue;
            }
            let ty = self.eq_type(p) & !crate::native::ARMED_BITS;
            if ty < CALL || ty > LONG_OUTER_CALL {
                continue;
            }
            let ptr = self.equiv(p);
            if let Some(rest) = nm.strip_prefix(b"l__codepoint_category_") {
                let cat = &rest[..rest.len() - 3];
                if cat.len() == 2 {
                    let Some(val) = self.expl3_tok_bytes(ptr).and_then(|b| parse_ascii_i32(&b)) else {
                        return;
                    };
                    categories.insert(cat.to_vec(), val);
                }
            } else if let Some(rest) = nm.strip_prefix(b"l__codepoint_grapheme_") {
                let stem = &rest[..rest.len() - 3];
                if let Some(cp) = parse_roman(stem) {
                    if format_roman(cp) == stem {
                        let Some((g0, g1)) = self.expl3_two_group_tok_bytes(ptr) else {
                            return;
                        };
                        let end_cp = if g0.is_empty() {
                            None
                        } else {
                            let Some(v) = parse_ascii_hex(&g0) else { return; };
                            Some(v)
                        };
                        let Some(val) = parse_ascii_i32(&g1) else { return; };
                        grapheme_ranges.insert(cp, (end_cp, val));
                    }
                }
            } else if let Some(rest) = nm.strip_prefix(b"l__codepoint_wordbreak_") {
                let stem = &rest[..rest.len() - 3];
                if let Some(cp) = parse_roman(stem) {
                    if format_roman(cp) == stem {
                        let Some((g0, g1)) = self.expl3_two_group_tok_bytes(ptr) else {
                            return;
                        };
                        let end_cp = if g0.is_empty() {
                            None
                        } else {
                            let Some(v) = parse_ascii_hex(&g0) else { return; };
                            Some(v)
                        };
                        let Some(val) = parse_ascii_i32(&g1) else { return; };
                        wordbreak_ranges.insert(cp, (end_cp, val));
                    }
                }
            }
        }

        if categories.is_empty() || grapheme_ranges.is_empty() || wordbreak_ranges.is_empty() {
            return;
        }
        let Ok(props): Result<[PropAccum; 5], _> = accums.try_into() else {
            return;
        };

        self.host.hv.expl3.state = Some(Expl3CodepointState {
            stream,
            ior_get_cs,
            auxi_w_cs,
            tmpa_tl_cs,
            ior_cs,
            finalize_cs,
            intarray_font_eq,
            props,
            categories,
            grapheme_ranges,
            wordbreak_ranges,
        });
        self.host.hv.expl3.stage = Stage::WaitIorMap;
        self.host.hv.expl3.watch_cs = ior_map_cs;
    }

    pub(crate) fn expl3_handle_intercept(&mut self, _cs: i32, n: i32) -> bool {
        if self.tracing_macros() > 0
            || self.tracing_commands() > 0
            || self.tracing_assigns() > 0
            || self.global_defs() != 0
            || self.v_webmem.fine != 0
            || self.interrupt != 0
        {
            self.expl3_abort();
            return false;
        }
        let stage = self.host.hv.expl3.stage;
        match stage {
            Stage::WaitIorMap if n == 4 => self.expl3_do_ior_map(),
            Stage::WaitFinalize if n == 1 => self.expl3_do_finalize(),
            _ => {
                self.expl3_abort();
                false
            }
        }
    }

    fn expl3_abort(&mut self) {
        self.host.hv.expl3.watch_cs = 0;
        self.host.hv.expl3.stage = Stage::Idle;
        self.host.hv.expl3.state = None;
    }

    fn expl3_do_ior_map(&mut self) -> bool {
        let Some(mut st) = self.host.hv.expl3.state.take() else {
            self.expl3_abort();
            return false;
        };
        // Verify #1 == `\ior_get:NN`, #2 == `\g__codepoint_data_ior`, #3 == `\l__codepoint_tmpa_tl`,
        // and #4 invokes `__codepoint_data_auxi:w` on `\l__codepoint_tmpa_tl`.
        let p0 = self.pstack[0];
        let p1 = self.pstack[1];
        let p2 = self.pstack[2];
        let p3 = self.pstack[3];
        let is_single_cs = |toks: &A<i32, TOKS_CAP>, ptr: i32, expected_cs: i32| {
            ptr != NULL && toks[ptr + 1] == CS_TOKEN_FLAG + expected_cs && toks[ptr + 2] == 0
        };
        if !is_single_cs(&self.toks, p0, st.ior_get_cs)
            || !is_single_cs(&self.toks, p1, st.ior_cs)
            || !is_single_cs(&self.toks, p2, st.tmpa_tl_cs)
        {
            self.host.hv.expl3.state = Some(st);
            self.expl3_abort();
            return false;
        }
        if p3 == NULL {
            self.host.hv.expl3.state = Some(st);
            self.expl3_abort();
            return false;
        }
        let mut has_auxi = false;
        let mut has_tmpa = false;
        let mut q = p3 + 1;
        while self.toks[q] != 0 {
            let t = self.toks[q];
            if t == CS_TOKEN_FLAG + st.auxi_w_cs {
                has_auxi = true;
            } else if t == CS_TOKEN_FLAG + st.tmpa_tl_cs {
                has_tmpa = true;
            }
            q += 1;
        }
        if !has_auxi || !has_tmpa {
            self.host.hv.expl3.state = Some(st);
            self.expl3_abort();
            return false;
        }

        // Read all bytes of the already-opened `UnicodeData.txt` stream without mutating TeX state yet.
        let fid = read_file(st.stream);
        let raw_data = match self.host.in_file(fid) {
            Some(inf) if inf.more.is_none() && inf.pos == 0 => core::mem::take(&mut inf.data),
            _ => {
                self.host.hv.expl3.state = Some(st);
                self.expl3_abort();
                return false;
            }
        };
        macro_rules! abort_with_raw {
            () => {{
                if let Some(inf) = self.host.in_file(fid) {
                    inf.data = raw_data;
                }
                self.host.hv.expl3.state = Some(st);
                self.expl3_abort();
                return false;
            }};
        }

        // Pre-parse all lines and validate before mutating font_info / eqtb / toks.
        let mut pos = if crate::platform::DOSISH { byte_order_mark(&raw_data) } else { 0 };
        struct ParsedLine {
            cp: u32,
            is_last: bool,
            cat: i32,
            uc_off: i32,
            lc_off: i32,
            tc: Option<(u32, u32)>,
            nfd: Option<((u32, u32), (u32, u32))>,
        }
        let mut lines = Vec::with_capacity(42_000);
        while pos < raw_data.len() {
            let line_start = pos;
            let slice = &raw_data[pos..];
            let n = line_end(slice);
            let mut raw_line = &slice[..n];
            pos += n;
            if pos < raw_data.len() {
                if raw_data[pos] == b'\r' && raw_data.get(pos + 1) == Some(&b'\n') {
                    pos += 2;
                } else {
                    pos += 1;
                }
            }
            while raw_line.last() == Some(&b' ') {
                raw_line = &raw_line[..raw_line.len() - 1];
            }
            let trimmed_lead = match raw_line.iter().position(|&b| b != b' ') {
                Some(idx) => &raw_line[idx..],
                None => continue, // blank line
            };
            if trimmed_lead[0] == b'#' {
                continue;
            }
            // Split 15 `;`-delimited fields in a single scan.
            let mut f_bounds = [(0usize, 0usize); 15];
            let mut fi = 0usize;
            let mut fstart = 0usize;
            for (idx, &b) in raw_line.iter().enumerate() {
                if b == b';' {
                    if fi >= 14 {
                        abort_with_raw!();
                    }
                    f_bounds[fi] = (fstart, idx);
                    fi += 1;
                    fstart = idx + 1;
                }
            }
            if fi != 14 {
                abort_with_raw!();
            }
            f_bounds[14] = (fstart, raw_line.len());
            let field = |i: usize| -> &[u8] { &raw_line[f_bounds[i].0..f_bounds[i].1] };

            let Some(cp) = parse_ascii_hex(field(0)) else {
                abort_with_raw!();
            };
            if cp >= NUM_CODEPOINTS {
                abort_with_raw!();
            }
            let cat_key = field(2).trim_ascii();
            let Some(&cat) = st.categories.get(cat_key) else {
                abort_with_raw!();
            };
            let f12 = field(12);
            let uc_off = if f12.iter().all(|&b| b == b' ') {
                0
            } else {
                let Some(uc_cp) = parse_ascii_hex(f12) else {
                    abort_with_raw!();
                };
                (uc_cp as i64 - cp as i64) as i32
            };
            let f13 = field(13);
            let lc_off = if f13.iter().all(|&b| b == b' ') {
                0
            } else {
                let Some(lc_cp) = parse_ascii_hex(f13) else {
                    abort_with_raw!();
                };
                (lc_cp as i64 - cp as i64) as i32
            };
            let f14_raw = field(14);
            let tc_lead = f14_raw.iter().position(|&b| !b.is_ascii_whitespace()).unwrap_or(f14_raw.len());
            let tc_trail = f14_raw.iter().rposition(|&b| !b.is_ascii_whitespace()).map_or(tc_lead, |p| p + 1);
            let tc_field = &f14_raw[tc_lead..tc_trail];
            let tc_off = if tc_field.is_empty() {
                0
            } else {
                let Some(tc_cp) = parse_ascii_hex(tc_field) else {
                    abort_with_raw!();
                };
                (tc_cp as i64 - cp as i64) as i32
            };
            let tc = if uc_off != tc_off {
                let abs_s = (line_start + f_bounds[14].0 + tc_lead) as u32;
                let abs_e = (line_start + f_bounds[14].0 + tc_trail) as u32;
                Some((abs_s, abs_e))
            } else {
                None
            };

            let f5_raw = field(5);
            let f5_lead = f5_raw.iter().position(|&b| !b.is_ascii_whitespace()).unwrap_or(f5_raw.len());
            let f5 = &f5_raw[f5_lead..];
            let nfd = if !f5.is_empty() && f5[0] != b'<' {
                let f5_abs = line_start + f_bounds[5].0 + f5_lead;
                if let Some(sp) = f5.iter().position(|&b| b == b' ') {
                    let p1 = (f5_abs as u32, (f5_abs + sp) as u32);
                    let p2_raw = &f5[sp + 1..];
                    let p2 = if p2_raw.iter().all(|&b| b == b' ') {
                        (0, 0)
                    } else {
                        ((f5_abs + sp + 1) as u32, (f5_abs + f5.len()) as u32)
                    };
                    Some((p1, p2))
                } else {
                    Some(((f5_abs as u32, (f5_abs + f5.len()) as u32), (0, 0)))
                }
            } else {
                None
            };
            let is_last = field(1).windows(5).any(|w| w == b"Last>");
            lines.push(ParsedLine { cp, is_last, cat, uc_off, lc_off, tc, nfd });
        }

        // Everything parsed cleanly! Now release macrocall args and consume the stream.
        if self.param_ptr + 4 > self.max_param_stack {
            self.max_param_stack = self.param_ptr + 4;
            if self.max_param_stack > self.param_size {
                if let Some(inf) = self.host.in_file(fid) {
                    inf.data = raw_data;
                }
                self.arg_release(p0);
                self.arg_release(p1);
                self.arg_release(p2);
                self.arg_release(p3);
                self.overflow(b"parameter stack size", self.param_size);
            }
        }
        self.arg_release(p0);
        self.arg_release(p1);
        self.arg_release(p2);
        self.arg_release(p3);

        if let Some(inf) = self.host.in_file(fid) {
            inf.pos = raw_data.len();
            inf.more = None;
        }
        self.a_close(fid);
        self.read_open[st.stream] = CLOSED;

        // Now execute exact state updates (NFD/Titlecase globals + 5 property block accumulators),
        // interning CSes in exact TeX order and counting ref-counted token heads.
        let cat_pb = self.param_base[st.props[0].index_font];
        let grp_pb = self.param_base[st.props[1].index_font];
        let lc_pb = self.param_base[st.props[2].index_font];
        let uc_pb = self.param_base[st.props[3].index_font];
        let wb_pb = self.param_base[st.props[4].index_font];

        for row in lines {
            if let Some((p1, p2)) = row.nfd {
                let name = codepoint_key_bytes(row.cp, b"c__codepoint_nfd_", b"_tl");
                let cs = self.intern_cs_bytes(&name);
                self.web_head();
                let mk = self.tb_mark();
                self.tb_push(END_MATCH_TOKEN);
                self.tb_push(LEFT_BRACE_TOKEN + b'{' as i32);
                self.tb_push(OTHER_TOKEN + b'"' as i32);
                for &b in &raw_data[p1.0 as usize..p1.1 as usize] {
                    self.tb_push(if b == b' ' { SPACE_TOKEN } else { OTHER_TOKEN + b as i32 });
                }
                self.tb_push(RIGHT_BRACE_TOKEN + b'}' as i32);
                self.tb_push(LEFT_BRACE_TOKEN + b'{' as i32);
                if p2.1 > p2.0 {
                    self.tb_push(OTHER_TOKEN + b'"' as i32);
                    for &b in &raw_data[p2.0 as usize..p2.1 as usize] {
                        self.tb_push(if b == b' ' { SPACE_TOKEN } else { OTHER_TOKEN + b as i32 });
                    }
                    self.tb_push(SPACE_TOKEN);
                }
                self.tb_push(RIGHT_BRACE_TOKEN + b'}' as i32);
                let ptr = self.tb_commit_ref(mk);
                self.geq_define(cs, CALL, ptr);
            }
            if row.cp > st.props[0].next_cp {
                if row.is_last {
                    let c_ids = st.props[0].fill_to(row.cp, row.cat, &mut self.font_info, cat_pb);
                    self.intern_block_ids(PropKind::Category, c_ids);
                    let u_ids = st.props[3].fill_to(row.cp, row.uc_off, &mut self.font_info, uc_pb);
                    self.intern_block_ids(PropKind::Uppercase, u_ids);
                    let l_ids = st.props[2].fill_to(row.cp, row.lc_off, &mut self.font_info, lc_pb);
                    self.intern_block_ids(PropKind::Lowercase, l_ids);
                } else {
                    let cat_def = st.props[0].default_val;
                    let c_ids = st.props[0].fill_to(row.cp, cat_def, &mut self.font_info, cat_pb);
                    self.intern_block_ids(PropKind::Category, c_ids);
                    let u_ids = st.props[3].fill_to(row.cp, 0, &mut self.font_info, uc_pb);
                    self.intern_block_ids(PropKind::Uppercase, u_ids);
                    let l_ids = st.props[2].fill_to(row.cp, 0, &mut self.font_info, lc_pb);
                    self.intern_block_ids(PropKind::Lowercase, l_ids);
                }
            }
            if let Some(id) = st.props[0].push_one(row.cat, &mut self.font_info, cat_pb) {
                self.intern_block_clist(PropKind::Category, id);
            }
            if let Some(id) = st.props[3].push_one(row.uc_off, &mut self.font_info, uc_pb) {
                self.intern_block_clist(PropKind::Uppercase, id);
            }
            if let Some(id) = st.props[2].push_one(row.lc_off, &mut self.font_info, lc_pb) {
                self.intern_block_clist(PropKind::Lowercase, id);
            }

            if let Some(tc) = row.tc {
                let name = codepoint_key_bytes(row.cp, b"c__codepoint_titlecase_", b"_tl");
                let cs = self.intern_cs_bytes(&name);
                self.web_head();
                let mk = self.tb_mark();
                self.tb_push(END_MATCH_TOKEN);
                self.tb_push(LEFT_BRACE_TOKEN + b'{' as i32);
                self.tb_push(OTHER_TOKEN + b'"' as i32);
                for &b in &raw_data[tc.0 as usize..tc.1 as usize] {
                    self.tb_push(if b == b' ' { SPACE_TOKEN } else { OTHER_TOKEN + b as i32 });
                }
                self.tb_push(RIGHT_BRACE_TOKEN + b'}' as i32);
                self.tb_push(LEFT_BRACE_TOKEN + b'{' as i32);
                self.tb_push(RIGHT_BRACE_TOKEN + b'}' as i32);
                self.tb_push(LEFT_BRACE_TOKEN + b'{' as i32);
                self.tb_push(RIGHT_BRACE_TOKEN + b'}' as i32);
                let ptr = self.tb_commit_ref(mk);
                self.geq_define(cs, CALL, ptr);
            }

            let g_ids = Self::apply_range_prop(&st.grapheme_ranges, row.cp, &mut st.props[1], &mut self.font_info, grp_pb);
            for id in g_ids.into_iter().flatten() {
                self.intern_block_clist(PropKind::Grapheme, id);
            }
            let w_ids = Self::apply_range_prop(&st.wordbreak_ranges, row.cp, &mut st.props[4], &mut self.font_info, wb_pb);
            for id in w_ids.into_iter().flatten() {
                self.intern_block_clist(PropKind::Wordbreak, id);
            }
            if row.cp == 0xAC00 {
                for hcp in 0xAC01..=0xD7A2 {
                    let g_ids = Self::apply_range_prop(&st.grapheme_ranges, hcp, &mut st.props[1], &mut self.font_info, grp_pb);
                    for id in g_ids.into_iter().flatten() {
                        self.intern_block_clist(PropKind::Grapheme, id);
                    }
                }
            }
            let next = row.cp + 1;
            st.props[0].next_cp = next;
            st.props[2].next_cp = next;
            st.props[3].next_cp = next;
        }

        self.host.hv.expl3.watch_cs = st.finalize_cs;
        self.host.hv.expl3.stage = Stage::WaitFinalize;
        self.host.hv.expl3.state = Some(st);
        true
    }

    #[inline]
    fn apply_range_prop(
        map: &HashMap<u32, (Option<u32>, i32)>,
        cp: u32,
        prop: &mut PropAccum,
        font_info: &mut A<Word, FONT_MEM_CAP>,
        param_base: i32,
    ) -> [Option<i32>; 5] {
        let mut out = [None; 5];
        let Some(&(end_opt, val)) = map.get(&cp) else {
            return out;
        };
        let mut oi = 0;
        if cp > prop.next_cp {
            let def = prop.default_val;
            for id in prop.fill_to(cp, def, font_info, param_base).into_iter().flatten() {
                out[oi] = Some(id);
                oi += 1;
            }
        }
        if let Some(id) = prop.push_one(val, font_info, param_base) {
            out[oi] = Some(id);
            oi += 1;
        }
        prop.next_cp = cp + 1;
        if let Some(end_cp) = end_opt {
            if end_cp > prop.next_cp {
                for id in prop.fill_to(end_cp, val, font_info, param_base).into_iter().flatten() {
                    out[oi] = Some(id);
                    oi += 1;
                }
            }
            if let Some(id) = prop.push_one(val, font_info, param_base) {
                out[oi] = Some(id);
            }
            prop.next_cp = end_cp + 1;
        }
        out
    }

    fn expl3_do_finalize(&mut self) -> bool {
        let Some(mut st) = self.host.hv.expl3.state.take() else {
            self.expl3_abort();
            return false;
        };
        let p0 = self.pstack[0];
        let mut raw_arg = Vec::new();
        let mut q = p0 + 1;
        while self.toks[q] != 0 {
            let t = self.toks[q];
            q += 1;
            if t >= CS_TOKEN_FLAG {
                self.expl3_abort();
                return false;
            }
            if t == SPACE_TOKEN {
                raw_arg.push(b' ');
            } else {
                let cmd = t >> 8;
                if cmd == LETTER || cmd == OTHER_CHAR {
                    raw_arg.push((t & 255) as u8);
                } else {
                    self.expl3_abort();
                    return false;
                }
            }
        }
        let mut order = Vec::with_capacity(5);
        for part in raw_arg.split(|&b| b == b',') {
            let trimmed = part.trim_ascii();
            if trimmed.is_empty() {
                continue;
            }
            let Some(kind) = PropKind::from_bytes(trimmed) else {
                self.expl3_abort();
                return false;
            };
            let idx = kind as usize;
            if st.props[idx].finalized {
                self.expl3_abort();
                return false;
            }
            st.props[idx].finalized = true;
            order.push(idx);
        }
        if order.is_empty() {
            self.expl3_abort();
            return false;
        }

        if self.param_ptr + 1 > self.max_param_stack {
            self.max_param_stack = self.param_ptr + 1;
            if self.max_param_stack > self.param_size {
                self.arg_release(p0);
                self.overflow(b"parameter stack size", self.param_size);
            }
        }
        self.arg_release(p0);

        let mut last_pname: Option<&'static [u8]> = None;
        for idx in order {
            let kind = st.props[idx].kind;
            let idx_pb = self.param_base[st.props[idx].index_font];
            let def = st.props[idx].default_val;
            let f_ids = st.props[idx].fill_to(NUM_CODEPOINTS, def, &mut self.font_info, idx_pb);
            self.intern_block_ids(kind, f_ids);
            let prop = &mut st.props[idx];
            debug_assert_eq!(prop.cur_len, 0);
            debug_assert_eq!(prop.pos, NUM_INDEX_BLOCKS);

            let pname = prop.kind.name();
            last_pname = Some(pname);
            let g_idx_name = [b"g__codepoint_", pname, b"_index_intarray"].concat();
            let c_idx_name = [b"c__codepoint_", pname, b"_index_intarray"].concat();
            let g_blk_name = [b"g__codepoint_", pname, b"_blocks_intarray"].concat();
            let c_blk_name = [b"c__codepoint_", pname, b"_blocks_intarray"].concat();

            // \cs_gset_eq:cc {c__..._index_intarray}{g__..._index_intarray} + \cs_undefine:c
            let g_idx_cs = self.intern_cs_bytes(&g_idx_name);
            let c_idx_cs = self.intern_cs_bytes(&c_idx_name);
            self.geq_define(c_idx_cs, SET_FONT, prop.index_font);
            self.geq_define(g_idx_cs, UNDEFINED_CS, NULL);

            // Allocate `g__..._blocks_intarray` as `cmr10 at (<g__intarray_font_int + 1>)sp`
            let next_font_num = self.eqtb[st.intarray_font_eq].int() + 1;
            self.geq_word_define(st.intarray_font_eq, next_font_num);
            let g_blk_cs = self.intern_cs_bytes(&g_blk_name);
            self.geq_define(g_blk_cs, SET_FONT, NULL_FONT);
            let nom = self.font_name[prop.index_font];
            let aire = self.font_area[prop.index_font];
            let f = self.read_font_info(g_blk_cs, nom, aire, next_font_num);
            self.geq_define(g_blk_cs, SET_FONT, f);
            self.eqtb[FONT_ID_BASE + f] = self.eqtb[g_blk_cs];
            self.eq_flags_update(FONT_ID_BASE + f, SET_FONT);
            let g_blk_text = self.text(g_blk_cs);
            self.set_font_id_text(f, g_blk_text);

            let total_entries = (prop.blocks.len() * BLOCK_SIZE) as i32;
            self.hyphen_char[f] = total_entries;
            let cur_np = self.font_params[f];
            if total_entries > cur_np {
                let add = total_entries - cur_np;
                if self.fmem_ptr + add > self.font_mem_size {
                    self.overflow(b"font memory", self.font_mem_size);
                }
                self.fmem_ptr += add;
                self.font_params[f] = total_entries;
            }
            let blk_pb = self.param_base[f];
            let mut k = blk_pb + 1;
            for blk in &prop.blocks {
                for &v in blk {
                    self.font_info[k].set_sc(v);
                    k += 1;
                }
            }

            let c_blk_cs = self.intern_cs_bytes(&c_blk_name);
            self.geq_define(c_blk_cs, SET_FONT, f);
            self.geq_define(g_blk_cs, UNDEFINED_CS, NULL);
        }

        if let Some(pname) = last_pname {
            let int_map_2_cs = self.find_cs(b"__int_map_2:w");
            let exp_args_nv_cs = self.find_cs(b"exp_args:Nv");
            let finalize_nnn_cs = self.find_cs(b"__codepoint_finalize_blocks:nnn");
            if int_map_2_cs != UNDEFINED_CONTROL_SEQUENCE
                && exp_args_nv_cs != UNDEFINED_CONTROL_SEQUENCE
                && finalize_nnn_cs != UNDEFINED_CONTROL_SEQUENCE
            {
                self.web_head();
                let mk = self.tb_mark();
                self.tb_push(PROTECTED_TOKEN);
                self.tb_push(MATCH_TOKEN + b'#' as i32);
                self.tb_push(END_MATCH_TOKEN);
                self.tb_push(CS_TOKEN_FLAG + exp_args_nv_cs);
                self.tb_push(CS_TOKEN_FLAG + finalize_nnn_cs);
                self.tb_push(LEFT_BRACE_TOKEN + b'{' as i32);
                for &b in b"l__codepoint_" {
                    self.tb_push(LETTER_TOKEN + b as i32);
                }
                for &b in pname {
                    self.tb_push(LETTER_TOKEN + b as i32);
                }
                for &b in b"_block_" {
                    self.tb_push(LETTER_TOKEN + b as i32);
                }
                self.tb_push(OUT_PARAM_TOKEN + 1);
                for &b in b"_clist" {
                    self.tb_push(LETTER_TOKEN + b as i32);
                }
                self.tb_push(RIGHT_BRACE_TOKEN + b'}' as i32);
                self.tb_push(LEFT_BRACE_TOKEN + b'{' as i32);
                self.tb_push(OUT_PARAM_TOKEN + 1);
                self.tb_push(RIGHT_BRACE_TOKEN + b'}' as i32);
                self.tb_push(LEFT_BRACE_TOKEN + b'{' as i32);
                for &b in pname {
                    self.tb_push(LETTER_TOKEN + b as i32);
                }
                self.tb_push(RIGHT_BRACE_TOKEN + b'}' as i32);
                let ptr = self.tb_commit_ref(mk);
                self.geq_define(int_map_2_cs, LONG_CALL, ptr);
            }
        }

        self.expl3_abort();
        true
    }
}
