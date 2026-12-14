//! §1068-1143 Parts 40-43: hyphenation.
#![forbid(unsafe_code)]
#![deny(unreachable_patterns, unused_variables)]
#![allow(non_snake_case, unused_mut, unused_imports)]

use crate::access::*;
use crate::consts::*;
use crate::host::*;
use crate::raw::*;
use crate::state::*;

const L2_CACHE_LEN: usize = 2048;

pub struct HVars {
    cached_lang: i32,
    cached_lang_node: i32,
    trie_ptr_seen: i32,
    level1: [i32; 256],
    level2: Vec<(i32, i32, i32)>,
}

impl Default for HVars {
    fn default() -> Self {
        Self {
            cached_lang: -1,
            cached_lang_node: 0,
            trie_ptr_seen: 0,
            level1: [0; 256],
            level2: Vec::new(),
        }
    }
}

impl HVars {
    fn clear(&mut self) {
        self.cached_lang = -1;
        self.cached_lang_node = 0;
        self.trie_ptr_seen = 0;
        self.level1 = [0; 256];
        if !self.level2.is_empty() {
            self.level2.fill((0, 0, 0));
        }
    }
}

impl Tex {
    /// §1072
    pub fn hyphenate(&mut self) {
        let (mut i, mut j, mut l): (i32, i32, i32);
        let (mut q, mut r, mut s): (i32, i32, i32);
        let (mut major_tail, mut minor_tail): (i32, i32);
        let mut c = 0;
        let (mut c_loc, mut r_count, mut hyf_node): (i32, i32, i32);
        if !self.hyph_find_hyphens() { return; }
        'found1: {
            for k in self.l_hyf..=self.hn - self.r_hyf {
                if odd(self.hyf[k]) { break 'found1; }
            }
            return;
        }
        q = self.link(self.hb);
        self.set_link(self.hb, NULL);
        r = self.link(self.ha);
        self.set_link(self.ha, NULL);
        let bchar = self.hyf_bchar;
        'common_ending: {
            'found2: {
                if self.is_char_node(self.ha) {
                    if self.font(self.ha) != self.hf { break 'found2; }
                    self.init_list = self.ha;
                    self.init_lig = false;
                    self.hu[0] = self.character(self.ha);
                } else if self.ty(self.ha) == LIGATURE_NODE {
                    if self.font(self.lig_char(self.ha)) != self.hf { break 'found2; }
                    self.init_list = self.lig_ptr(self.ha);
                    self.init_lig = true;
                    self.init_lft = self.subtype(self.ha) > 1;
                    self.hu[0] = self.character(self.lig_char(self.ha));
                    if self.init_list == NULL && self.init_lft {
                        self.hu[0] = 256;
                        self.init_lig = false;
                    }
                    self.free_node(self.ha, SMALL_NODE_SIZE);
                } else {
                    if !self.is_char_node(r) && self.ty(r) == LIGATURE_NODE && self.subtype(r) > 1 { break 'found2; }
                    j = 1;
                    s = self.ha;
                    self.init_list = NULL;
                    break 'common_ending;
                }
                s = self.cur_p;
                while self.link(s) != self.ha { s = self.link(s); }
                j = 0;
                break 'common_ending;
            }
            s = self.ha;
            j = 0;
            self.hu[0] = 256;
            self.init_lig = false;
            self.init_list = NULL;
        }
        self.flush_node_list(r);
        // §1090 Reconstitute nodes with discretionary hyphens
        loop {
            l = j;
            j = self.reconstitute(j, self.hn, bchar, self.hyf_char) + 1;
            if self.hyphen_passed == 0 {
                self.set_link(s, self.link(HOLD_HEAD));
                while self.link(s) > NULL { s = self.link(s); }
                if odd(self.hyf[j - 1]) {
                    l = j;
                    self.hyphen_passed = j - 1;
                    self.set_link(HOLD_HEAD, NULL);
                }
            }
            if self.hyphen_passed > 0 {
                loop {
                    r = self.get_node(SMALL_NODE_SIZE);
                    self.set_link(r, self.link(HOLD_HEAD));
                    self.set_ty(r, DISC_NODE);
                    major_tail = r;
                    r_count = 0;
                    while self.link(major_tail) > NULL { major_tail = self.link(major_tail); r_count += 1; }
                    i = self.hyphen_passed;
                    self.hyf[i] = 0;
                    // §1092 pre_break(r)
                    minor_tail = NULL;
                    self.set_pre_break(r, NULL);
                    hyf_node = self.new_character(self.hf, self.hyf_char);
                    if hyf_node != NULL {
                        i += 1;
                        c = self.hu[i];
                        self.hu[i] = self.hyf_char;
                        self.free_avail(hyf_node);
                    }
                    while l <= i {
                        l = self.reconstitute(l, i, self.font_bchar[self.hf], NON_CHAR) + 1;
                        if self.link(HOLD_HEAD) > NULL {
                            if minor_tail == NULL { self.set_pre_break(r, self.link(HOLD_HEAD)); }
                            else { self.set_link(minor_tail, self.link(HOLD_HEAD)); }
                            minor_tail = self.link(HOLD_HEAD);
                            while self.link(minor_tail) > NULL { minor_tail = self.link(minor_tail); }
                        }
                    }
                    if hyf_node != NULL { self.hu[i] = c; l = i; }
                    // §1093 post_break(r)
                    minor_tail = NULL;
                    self.set_post_break(r, NULL);
                    c_loc = 0;
                    if self.bchar_label[self.hf] != NON_ADDRESS {
                        l -= 1; c = self.hu[l]; c_loc = l; self.hu[l] = 256;
                    }
                    while l < j {
                        loop {
                            l = self.reconstitute(l, self.hn, bchar, NON_CHAR) + 1;
                            if c_loc > 0 { self.hu[c_loc] = c; c_loc = 0; }
                            if self.link(HOLD_HEAD) > NULL {
                                if minor_tail == NULL { self.set_post_break(r, self.link(HOLD_HEAD)); }
                                else { self.set_link(minor_tail, self.link(HOLD_HEAD)); }
                                minor_tail = self.link(HOLD_HEAD);
                                while self.link(minor_tail) > NULL { minor_tail = self.link(minor_tail); }
                            }
                            if l >= j { break; }
                        }
                        while l > j {
                            j = self.reconstitute(j, self.hn, bchar, NON_CHAR) + 1;
                            self.set_link(major_tail, self.link(HOLD_HEAD));
                            while self.link(major_tail) > NULL { major_tail = self.link(major_tail); r_count += 1; }
                        }
                    }
                    if r_count > 127 {
                        self.set_link(s, self.link(r));
                        self.set_link(r, NULL);
                        self.flush_node_list(r);
                    } else {
                        self.set_link(s, r);
                        self.set_replace_count(r, r_count);
                    }
                    s = major_tail;
                    self.hyphen_passed = j - 1;
                    self.set_link(HOLD_HEAD, NULL);
                    if !odd(self.hyf[j - 1]) { break; }
                }
            }
            if j > self.hn { break; }
        }
        self.set_link(s, q);
        self.mem_flush_list(self.init_list);
    }

    #[inline(always)]
    fn hyph_cache_store(&mut self, slot: usize, word_u8: &[u8], hyf_u8: Option<&[u8]>) {
        let p = &mut self.host.hv.pdfout.pack;
        if p.hyph.is_empty() {
            p.hyph.resize(crate::pack::HYPH_CACHE_SIZE, crate::pack::HyphCacheEntry::default());
        }
        let e = &mut p.hyph[slot];
        e.trie_max = self.trie_max;
        e.hyph_count = self.hyph_count;
        e.epoch = p.hyph_epoch;
        e.cur_lang = self.cur_lang as u16;
        e.l_hyf = self.l_hyf as u8;
        e.r_hyf = self.r_hyf as u8;
        e.hn = self.hn as u8;
        e.found = hyf_u8.is_some();
        if let Some(hyf) = hyf_u8 { e.hyf[..hyf.len()].copy_from_slice(hyf); }
        e.word[..word_u8.len()].copy_from_slice(word_u8);
    }

    /// §1100 Find hyphen locations for the word in hc. False means WEB's `return`.
    fn hyph_find_hyphens(&mut self) -> bool {
        let (hn, cur_lang, l_hyf, r_hyf) = (self.hn, self.cur_lang, self.l_hyf, self.r_hyf);
        let cacheable = (1..=63).contains(&hn) && (0..=255).contains(&cur_lang) && (0..=63).contains(&l_hyf) && (0..=63).contains(&r_hyf);
        let hnu = hn.max(0) as usize;
        let (mut word_u16, mut word_u8, mut all_byte) = ([0u16; 66], [0u8; 64], cacheable);
        let mut hash: u64 = ((cur_lang as u64) << 16) | ((l_hyf as u64) << 8) | (r_hyf as u64);
        hash = hash.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (hn as u64);
        if cacheable {
            for j in 1..=hnu {
                let c = self.hc[j as i32];
                if (c as u32) > 255 { all_byte = false; break; }
                word_u16[j] = c as u16;
                word_u8[j - 1] = c as u8;
                hash = (hash ^ (c as u64)).wrapping_mul(0x100_0000_01B3);
            }
        }
        let slot = ((hash ^ (hash >> 32)) as usize) & (crate::pack::HYPH_CACHE_SIZE - 1);
        let (trie_max, hyph_count, epoch) = (self.trie_max, self.hyph_count, self.host.hv.pdfout.pack.hyph_epoch);
        if all_byte && !self.host.hv.pdfout.pack.hyph.is_empty() {
            let e = &self.host.hv.pdfout.pack.hyph[slot];
            if e.hn == hn as u8 && e.cur_lang == cur_lang as u16 && e.l_hyf == l_hyf as u8 && e.r_hyf == r_hyf as u8
                && e.trie_max == trie_max && e.hyph_count == hyph_count && e.epoch == epoch
                && e.word[..hnu] == word_u8[..hnu]
            {
                if !e.found {
                    for j in 0..=hn { self.hyf[j] = 0; }
                    return false;
                }
                for j in 0..=hnu { self.hyf[j as i32] = e.hyf[j] as i32; }
                return true;
            }
        }
        if !all_byte {
            for j in 0..=hn { self.hyf[j] = 0; }
            'found_slow: {
                if hyph_count > 0 {
                    let mut h = self.hc[1];
                    self.hn += 1;
                    self.hc[self.hn] = cur_lang;
                    for j in 2..=self.hn { h = (h + h + self.hc[j]) % HYPH_PRIME; }
                    loop {
                        let k = self.hyph_word[h];
                        if k == 0 { break; }
                        'done: {
                            if self.length(k) == self.hn {
                                let (mut j, mut u) = (1, self.str_start[k]);
                                loop {
                                    if self.str_pool.at(u) != self.hc[j] { break 'done; }
                                    j += 1; u += 1;
                                    if j > self.hn { break; }
                                }
                                let mut s = self.hyph_list[h];
                                while s != NULL { let k = self.info(s); self.hyf[k] = 1; s = self.link(s); }
                                self.hn -= 1;
                                break 'found_slow;
                            }
                        }
                        h = self.hyph_link[h];
                        if h == 0 { break; }
                        h -= 1;
                    }
                    self.hn -= 1;
                }
                if self.trie_char(cur_lang + 1) != cur_lang { return false; }
                self.hc[0] = 0;
                self.hc[hn + 1] = 0;
                self.hc[hn + 2] = 256;
                let (lang_root, op_base) = (self.trie_link(cur_lang + 1), self.op_start[cur_lang]);
                for j in 0..=hn - r_hyf + 1 {
                    let (mut z, mut l) = (lang_root + self.hc[j], j);
                    while self.hc[l] == self.trie_char(z) {
                        let op = self.trie_op(z);
                        if op != MIN_TRIE_OP {
                            let mut v = op;
                            loop {
                                v += op_base;
                                let i = l - self.hyf_distance[v];
                                if self.hyf_num[v] > self.hyf[i] { self.hyf[i] = self.hyf_num[v]; }
                                v = self.hyf_next[v];
                                if v == MIN_TRIE_OP { break; }
                            }
                        }
                        l += 1;
                        z = self.trie_link(z) + self.hc[l];
                    }
                }
            }
            for j in 0..l_hyf { self.hyf[j] = 0; }
            for j in 0..r_hyf { self.hyf[hn - j] = 0; }
            return true;
        }
        // Fast stack-buffered path for normal words (1 <= hn <= 63, byte chars).
        let (mut hyf, mut found_exc) = ([0i32; 65], false);
        if hyph_count > 0 {
            let mut h = word_u16[1] as i32;
            for j in 2..=hnu {
                h = h + h + word_u16[j] as i32;
                if h >= HYPH_PRIME { h -= HYPH_PRIME; if h >= HYPH_PRIME { h -= HYPH_PRIME; } }
            }
            h = h + h + cur_lang;
            if h >= HYPH_PRIME { h -= HYPH_PRIME; if h >= HYPH_PRIME { h -= HYPH_PRIME; } }
            let target_len = hn + 1;
            loop {
                let k = self.hyph_word[h];
                if k == 0 { break; }
                if self.length(k) == target_len {
                    let u = self.str_start[k];
                    if self.str_pool.range(u, u + hn) == &word_u8[..hnu] && self.str_pool.at(u + hn) == cur_lang {
                        let mut s = self.hyph_list[h];
                        while s != NULL { hyf[self.info(s) as usize] = 1; s = self.link(s); }
                        found_exc = true;
                        break;
                    }
                }
                h = self.hyph_link[h];
                if h == 0 { break; }
                h -= 1;
            }
        }
        if !found_exc {
            if self.trie_char(cur_lang + 1) != cur_lang {
                for j in 0..=hn { self.hyf[j] = 0; }
                self.hyph_cache_store(slot, &word_u8[..hnu], None);
                return false;
            }
            word_u16[0] = 0;
            word_u16[hnu + 1] = 0;
            word_u16[hnu + 2] = 256;
            let (lang_root, op_base) = (self.trie_link(cur_lang + 1), self.op_start[cur_lang]);
            let (trie_trl, trie_trc, trie_tro) = (&self.trie_trl, &self.trie_trc, &self.trie_tro);
            let (hyf_distance, hyf_num, hyf_next) = (&self.hyf_distance, &self.hyf_num, &self.hyf_next);
            let j_end = hn - r_hyf + 1;
            if j_end >= 0 {
                for j in 0..=j_end as usize {
                    let (mut z, mut l) = (lang_root + word_u16[j] as i32, j);
                    while word_u16[l] as i32 == trie_trc.at(z) {
                        let op = trie_tro[z];
                        if op != MIN_TRIE_OP {
                            let mut v = op;
                            loop {
                                v += op_base;
                                let i = (l as i32 - hyf_distance[v]) as usize;
                                let num = hyf_num[v];
                                if num > hyf[i] { hyf[i] = num; }
                                v = hyf_next[v];
                                if v == MIN_TRIE_OP { break; }
                            }
                        }
                        l += 1;
                        z = trie_trl[z] + word_u16[l] as i32;
                    }
                }
            }
        }
        for j in 0..l_hyf as usize { hyf[j] = 0; }
        for j in 0..r_hyf as usize { if j <= hnu { hyf[hnu - j] = 0; } }
        let (mut hyf_u8, mut fits_u8) = ([0u8; 64], true);
        for j in 0..=hnu {
            let v = hyf[j];
            self.hyf[j as i32] = v;
            if (v as u32) <= 255 { hyf_u8[j] = v as u8; } else { fits_u8 = false; }
        }
        if fits_u8 { self.hyph_cache_store(slot, &word_u8[..hnu], Some(&hyf_u8[..=hnu])); }
        true
    }

    fn append_charnode_to_t(&mut self, t: i32, c: i32) -> i32 {
        let a = self.get_avail();
        self.set_link(t, a);
        self.set_font(a, self.hf);
        self.set_character(a, c);
        a
    }

    fn set_cur_r(&mut self, j: i32, n: i32, bchar: i32, hchar: i32) -> i32 {
        self.cur_r = if j < n { self.hu[j + 1] } else { bchar };
        if odd(self.hyf[j]) { hchar } else { NON_CHAR }
    }

    fn wrap_lig(&mut self, b: bool, t: &mut i32) {
        if self.ligature_present {
            let p = self.new_ligature(self.hf, self.cur_l, self.link(self.cur_q));
            if self.lft_hit { self.set_subtype(p, 2); self.lft_hit = false; }
            if b && self.lig_stack == NULL { self.set_subtype(p, self.subtype(p) + 1); self.rt_hit = false; }
            self.set_link(self.cur_q, p);
            *t = p;
            self.ligature_present = false;
        }
    }

    fn pop_lig_stack(&mut self, t: &mut i32, j: &mut i32, n: i32, bchar: i32, hchar: i32, cur_rh: &mut i32) {
        if self.lig_ptr(self.lig_stack) > NULL {
            self.set_link(*t, self.lig_ptr(self.lig_stack));
            *t = self.link(*t);
            *j += 1;
        }
        let p = self.lig_stack;
        self.lig_stack = self.link(p);
        self.free_node(p, SMALL_NODE_SIZE);
        if self.lig_stack == NULL { *cur_rh = self.set_cur_r(*j, n, bchar, hchar); }
        else { self.cur_r = self.character(self.lig_stack); }
    }

    /// §1083
    pub fn reconstitute(&mut self, mut j: i32, n: i32, mut bchar: i32, mut hchar: i32) -> i32 {
        self.hyphen_passed = 0;
        let (mut t, mut w) = (HOLD_HEAD, 0);
        self.set_link(HOLD_HEAD, NULL);
        self.cur_l = self.hu[j];
        self.cur_q = t;
        if j == 0 {
            self.ligature_present = self.init_lig;
            let mut p = self.init_list;
            if self.ligature_present { self.lft_hit = self.init_lft; }
            while p > NULL { t = self.append_charnode_to_t(t, self.character(p)); p = self.link(p); }
        } else if self.cur_l < NON_CHAR {
            t = self.append_charnode_to_t(t, self.cur_l);
        }
        self.lig_stack = NULL;
        let mut cur_rh = self.set_cur_r(j, n, bchar, hchar);
        'continue_: loop {
            'done: {
                let (mut k, mut q);
                if self.cur_l == NON_CHAR {
                    k = self.bchar_label[self.hf];
                    if k == NON_ADDRESS { break 'done; }
                    q = self.font_info[k].qqqq();
                } else {
                    q = self.char_info(self.hf, self.cur_l);
                    if self.char_tag(q) != LIG_TAG { break 'done; }
                    k = self.lig_kern_start(self.hf, q);
                    q = self.font_info[k].qqqq();
                    if self.skip_byte(q) > STOP_FLAG {
                        k = self.lig_kern_restart(self.hf, q);
                        q = self.font_info[k].qqqq();
                    }
                }
                let test_char = if cur_rh < NON_CHAR { cur_rh } else { self.cur_r };
                loop {
                    if self.next_char(q) == test_char && self.skip_byte(q) <= STOP_FLAG {
                        if cur_rh < NON_CHAR {
                            self.hyphen_passed = j; hchar = NON_CHAR; cur_rh = NON_CHAR;
                            continue 'continue_;
                        }
                        if hchar < NON_CHAR && odd(self.hyf[j]) { self.hyphen_passed = j; hchar = NON_CHAR; }
                        if self.op_byte(q) < KERN_FLAG {
                            if self.cur_l == NON_CHAR { self.lft_hit = true; }
                            if j == n && self.lig_stack == NULL { self.rt_hit = true; }
                            self.check_interrupt();
                            match self.op_byte(q) {
                                1 | 5 => { self.cur_l = self.rem_byte(q); self.ligature_present = true; }
                                2 | 6 => {
                                    self.cur_r = self.rem_byte(q);
                                    if self.lig_stack > NULL {
                                        self.set_character(self.lig_stack, self.cur_r);
                                    } else {
                                        self.lig_stack = self.new_lig_item(self.cur_r);
                                        if j == n {
                                            bchar = NON_CHAR;
                                        } else {
                                            let p = self.get_avail();
                                            self.set_lig_ptr(self.lig_stack, p);
                                            self.set_character(p, self.hu[j + 1]);
                                            self.set_font(p, self.hf);
                                        }
                                    }
                                }
                                3 => {
                                    self.cur_r = self.rem_byte(q);
                                    let p = self.lig_stack;
                                    self.lig_stack = self.new_lig_item(self.cur_r);
                                    self.set_link(self.lig_stack, p);
                                }
                                7 | 11 => {
                                    self.wrap_lig(false, &mut t);
                                    self.cur_q = t;
                                    self.cur_l = self.rem_byte(q);
                                    self.ligature_present = true;
                                }
                                _ => {
                                    self.cur_l = self.rem_byte(q);
                                    self.ligature_present = true;
                                    if self.lig_stack > NULL {
                                        self.pop_lig_stack(&mut t, &mut j, n, bchar, hchar, &mut cur_rh);
                                    } else if j == n {
                                        break 'done;
                                    } else {
                                        t = self.append_charnode_to_t(t, self.cur_r);
                                        j += 1;
                                        cur_rh = self.set_cur_r(j, n, bchar, hchar);
                                    }
                                }
                            }
                            if self.op_byte(q) > 4 && self.op_byte(q) != 7 { break 'done; }
                            continue 'continue_;
                        }
                        w = self.char_kern(self.hf, q);
                        break 'done;
                    }
                    if self.skip_byte(q) >= STOP_FLAG {
                        if cur_rh == NON_CHAR { break 'done; }
                        cur_rh = NON_CHAR;
                        continue 'continue_;
                    }
                    k += self.skip_byte(q) + 1;
                    q = self.font_info[k].qqqq();
                }
            }
            self.wrap_lig(self.rt_hit, &mut t);
            if w != 0 {
                let a = self.new_kern(w);
                self.set_link(t, a);
                t = a;
                w = 0;
                self.set_sync_tag(t + MEDIUM_NODE_SIZE, 0);
            }
            if self.lig_stack > NULL {
                self.cur_q = t;
                self.cur_l = self.character(self.lig_stack);
                self.ligature_present = true;
                self.pop_lig_stack(&mut t, &mut j, n, bchar, hchar, &mut cur_rh);
                continue 'continue_;
            }
            return j;
        }
    }

    /// §1111
    pub fn new_hyph_exceptions(&mut self) {
        self.scan_left_brace();
        self.set_cur_lang();
        if self.trie_not_ready { self.hyph_index = 0; } else { self.set_hyph_index(); }
        self.hyph_enter_exceptions();
    }

    fn hyph_enter_exceptions(&mut self) {
        self.pack_bump_hyph_epoch();
        let (mut n, mut p) = (0, NULL);
        loop {
            self.get_x_token();
            'reswitch: loop {
                match self.cur_cmd {
                    LETTER | OTHER_CHAR | CHAR_GIVEN => {
                        if self.cur_chr == b'-' as i32 {
                            if n < 63 {
                                let q = self.get_avail();
                                self.set_link(q, p);
                                self.set_info(q, n);
                                p = q;
                            }
                        } else {
                            self.set_hc0_lc_code(self.cur_chr);
                            if self.hc[0] == 0 {
                                self.print_err_s(b"Not a letter");
                                self.help(&[
                                    b"Letters in \\hyphenation words must have \\lccode>0.",
                                    b"Proceed; I'll ignore the character I just read.",
                                ]);
                                self.error();
                            } else if n < 63 {
                                n += 1;
                                self.hc[n] = self.hc[0];
                            }
                        }
                    }
                    CHAR_NUM => {
                        self.scan_char_num();
                        self.cur_chr = self.cur_val;
                        self.cur_cmd = CHAR_GIVEN;
                        continue 'reswitch;
                    }
                    SPACER | RIGHT_BRACE => {
                        if n > 1 { self.hyph_enter_exception(n, p); }
                        if self.cur_cmd == RIGHT_BRACE { return; }
                        n = 0; p = NULL;
                    }
                    _ => {
                        self.print_err_s(b"Improper ");
                        self.print_esc_s(b"hyphenation");
                        self.print_s(b" will be flushed");
                        self.help(&[
                            b"Hyphenation exceptions must contain only letters",
                            b"and hyphens. But continue; I'll forgive and forget.",
                        ]);
                        self.error();
                    }
                }
                break;
            }
        }
    }

    fn hyph_enter_exception(&mut self, n: i32, p: i32) {
        let n = n + 1;
        self.hc[n] = self.cur_lang;
        self.str_room(n);
        let mut h = 0;
        for j in 1..=n {
            h = (h + h + self.hc[j]) % HYPH_PRIME;
            self.append_char(self.hc[j]);
        }
        let mut s = self.make_string();
        if self.hyph_next <= HYPH_PRIME {
            while self.hyph_next > 0 && self.hyph_word[self.hyph_next - 1] > 0 { self.hyph_next -= 1; }
        }
        if self.hyph_count == self.hyph_size || self.hyph_next == 0 {
            self.overflow(b"exception dictionary", self.hyph_size);
        }
        self.hyph_count += 1;
        'found: {
            while self.hyph_word[h] != 0 {
                'not_found: {
                    let k = self.hyph_word[h];
                    if self.length(k) != self.length(s) { break 'not_found; }
                    let (mut u, mut v) = (self.str_start[k], self.str_start[s]);
                    loop {
                        if self.str_pool.at(u) != self.str_pool.at(v) { break 'not_found; }
                        u += 1; v += 1;
                        if u == self.str_start[k + 1] { break; }
                    }
                    self.flush_string();
                    s = self.hyph_word[h];
                    self.hyph_count -= 1;
                    break 'found;
                }
                if self.hyph_link[h] == 0 {
                    self.hyph_link[h] = self.hyph_next;
                    if self.hyph_next >= self.hyph_size { self.hyph_next = HYPH_PRIME; }
                    if self.hyph_next > HYPH_PRIME { self.hyph_next += 1; }
                }
                h = self.hyph_link[h] - 1;
            }
        }
        self.hyph_word[h] = s;
        self.hyph_list[h] = p;
    }

    /// §1121
    pub fn new_trie_op(&mut self, d: i32, n: i32, v: i32) -> i32 {
        let mut h = abs(n + 313 * d + 361 * v + 1009 * self.cur_lang) % (TRIE_OP_SIZE - NEG_TRIE_OP_SIZE) + NEG_TRIE_OP_SIZE;
        loop {
            let l = self.trie_op_hash[h];
            if l == 0 {
                if self.trie_op_ptr == TRIE_OP_SIZE { self.overflow(b"pattern memory ops", TRIE_OP_SIZE); }
                let mut u = self.trie_used[self.cur_lang];
                if u == MAX_TRIE_OP { self.overflow(b"pattern memory ops per language", MAX_TRIE_OP - MIN_TRIE_OP); }
                self.trie_op_ptr += 1;
                u += 1;
                self.trie_used[self.cur_lang] = u;
                if u > self.max_op_used { self.max_op_used = u; }
                let ptr = self.trie_op_ptr;
                self.hyf_distance[ptr] = d;
                self.hyf_num[ptr] = n;
                self.hyf_next[ptr] = v;
                self.trie_op_lang[ptr] = self.cur_lang;
                self.trie_op_hash[h] = ptr;
                self.trie_op_val[ptr] = u;
                return u;
            }
            if self.hyf_distance[l] == d && self.hyf_num[l] == n && self.hyf_next[l] == v && self.trie_op_lang[l] == self.cur_lang {
                return self.trie_op_val[l];
            }
            h = if h > -TRIE_OP_SIZE { h - 1 } else { TRIE_OP_SIZE };
        }
    }

    /// §1125
    pub fn trie_node(&mut self, p: i32) -> i32 {
        let key = self.trie_c.at(p) as i64 + 1009 * self.trie_o[p] as i64
            + 2718 * self.trie_l[p] as i64 + 3142 * self.trie_r[p] as i64;
        let mut h = (key.abs() % self.trie_size as i64) as i32;
        loop {
            let q = self.trie_hash[h];
            if q == 0 { self.trie_hash[h] = p; return p; }
            if self.trie_c.at(q) == self.trie_c.at(p) && self.trie_o[q] == self.trie_o[p]
                && self.trie_l[q] == self.trie_l[p] && self.trie_r[q] == self.trie_r[p]
            { return q; }
            h = if h > 0 { h - 1 } else { self.trie_size };
        }
    }

    #[inline(always)]
    fn trie_node_fast(&mut self, p: i32, mask: usize) -> i32 {
        let tc = self.trie_c.at(p);
        let to = self.trie_o[p];
        let tl = self.trie_l[p];
        let tr = self.trie_r[p];
        let mut h = (tc as u64)
            .wrapping_mul(0x9E37_79B9_7F4A_7C15)
            .wrapping_add((to as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9))
            .wrapping_add((tl as u64).wrapping_mul(0x94D0_49BB_1331_11EB))
            .wrapping_add((tr as u64).wrapping_mul(0x517C_C1B7_2722_0A95));
        h ^= h >> 32;
        let mut idx = (h as usize) & mask;
        loop {
            let q = self.trie_hash[idx as i32];
            if q == 0 {
                self.trie_hash[idx as i32] = p;
                return p;
            }
            if self.trie_c.at(q) == tc && self.trie_o[q] == to && self.trie_l[q] == tl && self.trie_r[q] == tr {
                return q;
            }
            idx = (idx + 1) & mask;
        }
    }

    fn compress_trie_fast(&mut self, p: i32, mask: usize) -> i32 {
        if p == 0 {
            0
        } else {
            self.trie_l[p] = self.compress_trie_fast(self.trie_l[p], mask);
            self.trie_r[p] = self.compress_trie_fast(self.trie_r[p], mask);
            self.trie_node_fast(p, mask)
        }
    }

    /// §1126
    pub fn compress_trie(&mut self, p: i32) -> i32 {
        if p == 0 {
            0
        } else {
            self.trie_l[p] = self.compress_trie(self.trie_l[p]);
            self.trie_r[p] = self.compress_trie(self.trie_r[p]);
            self.trie_node(p)
        }
    }

    /// §1130
    pub fn first_fit(&mut self, p: i32) {
        let c = self.trie_c.at(p);
        let mut sibs = [0i32; 260];
        let mut nsib = 0usize;
        let mut overflow_sib = 0i32;
        let mut q = self.trie_r[p];
        while q > 0 {
            if nsib < sibs.len() {
                sibs[nsib] = self.trie_c.at(q);
                nsib += 1;
            } else {
                overflow_sib = q;
                break;
            }
            q = self.trie_r[q];
        }
        let mut z = self.trie_min[c];
        let h = 'found: loop {
            let h = z - c;
            if self.trie_max < h + 256 {
                if self.trie_size <= h + 256 { self.overflow(b"pattern memory", self.trie_size); }
                loop {
                    self.trie_max += 1;
                    self.trie_taken[self.trie_max] = false;
                    self.set_trie_link(self.trie_max, self.trie_max + 1);
                    self.set_trie_back(self.trie_max, self.trie_max - 1);
                    if self.trie_max == h + 256 { break; }
                }
            }
            'not_found: {
                if self.trie_taken[h] { break 'not_found; }
                for &sc in &sibs[..nsib] {
                    if self.trie_trl[h + sc] == 0 { break 'not_found; }
                }
                let mut oq = overflow_sib;
                while oq > 0 {
                    if self.trie_link(h + self.trie_c.at(oq)) == 0 { break 'not_found; }
                    oq = self.trie_r[oq];
                }
                break 'found h;
            }
            z = self.trie_link(z);
        };
        self.trie_taken[h] = true;
        self.trie_hash[p] = h;
        let mut q = p;
        loop {
            let z = h + self.trie_c.at(q);
            let (mut l, r) = (self.trie_back(z), self.trie_link(z));
            self.set_trie_back(r, l);
            self.set_trie_link(l, r);
            self.set_trie_link(z, 0);
            if l < 256 {
                let ll = z.min(256);
                while l < ll { self.trie_min[l] = r; l += 1; }
            }
            q = self.trie_r[q];
            if q == 0 { break; }
        }
    }

    /// §1134
    pub fn trie_pack(&mut self, mut p: i32) {
        loop {
            let q = self.trie_l[p];
            if q > 0 && self.trie_hash[q] == 0 { self.first_fit(q); self.trie_pack(q); }
            p = self.trie_r[p];
            if p == 0 { break; }
        }
    }

    /// §1136
    pub fn trie_fix(&mut self, mut p: i32) {
        let z = self.trie_hash[p];
        loop {
            let (q, c) = (self.trie_l[p], self.trie_c.at(p));
            self.set_trie_link(z + c, self.trie_hash[q]);
            self.set_trie_char(z + c, c);
            self.set_trie_op(z + c, self.trie_o[p]);
            if q > 0 { self.trie_fix(q); }
            p = self.trie_r[p];
            if p == 0 { break; }
        }
    }

    /// §1137
    pub fn new_patterns(&mut self) {
        if self.trie_not_ready {
            self.set_cur_lang();
            self.scan_left_brace();
            self.hyph_enter_patterns();
            if self.saving_hyph_codes() > 0 { self.hyph_store_codes(); }
        } else {
            self.print_err_s(b"Too late for ");
            self.print_esc_s(b"patterns");
            self.help(&[b"All patterns must be given before typesetting begins."]);
            self.error();
            let d = self.scan_toks(false, false);
            self.flush_ref(d);
        }
    }

    fn hyph_enter_patterns(&mut self) {
        self.pack_bump_hyph_epoch();
        let (mut k, mut digit_sensed) = (0, false);
        self.hyf[0] = 0;
        loop {
            if self.scanner_status == NORMAL
                && (self.state() == MID_LINE || self.state() == SKIP_BLANKS)
                && self.tracing_commands() <= 0
                && self.tracing_macros() <= 0
                && self.interrupt == 0
                && self.loc() < self.limit()
            {
                let mut loc = self.loc();
                let limit = self.limit();
                let mut st = self.state();
                while loc < limit {
                    let b = self.buffer.at(loc);
                    let cat = self.cat_code(b);
                    if cat == LETTER || cat == OTHER_CHAR {
                        if digit_sensed || b < b'0' as i32 || b > b'9' as i32 {
                            let ch = if b == b'.' as i32 {
                                0
                            } else {
                                let lc = self.lc_code(b);
                                if lc == 0 {
                                    break;
                                }
                                lc
                            };
                            if k < 63 {
                                k += 1;
                                self.hc[k] = ch;
                                self.hyf[k] = 0;
                                digit_sensed = false;
                            }
                        } else if k < 63 {
                            self.hyf[k] = b - b'0' as i32;
                            digit_sensed = true;
                        }
                        loc += 1;
                        st = MID_LINE;
                    } else if cat == SPACER {
                        if st == MID_LINE {
                            if k > 0 {
                                self.set_loc(loc + 1);
                                self.set_state(SKIP_BLANKS);
                                self.hyph_insert_pattern(k);
                                k = 0;
                            }
                            self.hyf[0] = 0;
                            digit_sensed = false;
                            st = SKIP_BLANKS;
                        }
                        loc += 1;
                    } else {
                        break;
                    }
                }
                self.set_loc(loc);
                self.set_state(st);
            }
            self.get_x_token();
            match self.cur_cmd {
                LETTER | OTHER_CHAR => {
                    if digit_sensed || self.cur_chr < b'0' as i32 || self.cur_chr > b'9' as i32 {
                        if self.cur_chr == b'.' as i32 {
                            self.cur_chr = 0;
                        } else {
                            self.cur_chr = self.lc_code(self.cur_chr);
                            if self.cur_chr == 0 {
                                self.print_err_s(b"Nonletter");
                                self.help(&[b"(See Appendix H.)"]);
                                self.error();
                            }
                        }
                        if k < 63 {
                            k += 1;
                            self.hc[k] = self.cur_chr;
                            self.hyf[k] = 0;
                            digit_sensed = false;
                        }
                    } else if k < 63 {
                        self.hyf[k] = self.cur_chr - b'0' as i32;
                        digit_sensed = true;
                    }
                }
                SPACER | RIGHT_BRACE => {
                    if k > 0 { self.hyph_insert_pattern(k); }
                    if self.cur_cmd == RIGHT_BRACE { break; }
                    k = 0; self.hyf[0] = 0; digit_sensed = false;
                }
                _ => {
                    self.print_err_s(b"Bad ");
                    self.print_esc_s(b"patterns");
                    self.help(&[b"(See Appendix H.)"]);
                    self.error();
                }
            }
        }
    }

    fn hyph_insert_pattern(&mut self, k: i32) {
        if self.hc[1] == 0 { self.hyf[0] = 0; }
        if self.hc[k] == 0 { self.hyf[k] = 0; }
        let (mut l, mut v) = (k, MIN_TRIE_OP);
        loop {
            if self.hyf[l] != 0 { v = self.new_trie_op(k - l, self.hyf[l], v); }
            if l > 0 { l -= 1; } else { break; }
        }
        if self.trie_ptr < self.host.hv.hyph.trie_ptr_seen {
            self.host.hv.hyph.clear();
        }
        let lang = self.cur_lang;
        if self.host.hv.hyph.cached_lang != lang || self.host.hv.hyph.cached_lang_node == 0 {
            let (mut q, mut p, mut first_child) = (0, self.trie_l[0], true);
            while p > 0 && lang > self.trie_c.at(p) { q = p; p = self.trie_r[q]; first_child = false; }
            if p == 0 || lang < self.trie_c.at(p) {
                p = self.hyph_insert_trie_node(q, p, first_child, lang);
            }
            self.host.hv.hyph.cached_lang = lang;
            self.host.hv.hyph.cached_lang_node = p;
            self.host.hv.hyph.level1 = [0; 256];
            let mut cnode = self.trie_l[p];
            while cnode > 0 {
                let ch = self.trie_c.at(cnode) as usize;
                if ch < 256 {
                    self.host.hv.hyph.level1[ch] = cnode;
                }
                cnode = self.trie_r[cnode];
            }
        }
        let mut q = self.host.hv.hyph.cached_lang_node;
        l += 1;
        if l <= k {
            let c = self.hc[l];
            l += 1;
            let hit = if (c as u32) < 256 { self.host.hv.hyph.level1[c as usize] } else { 0 };
            if hit != 0 {
                q = hit;
            } else {
                let (mut prev, mut p, mut first_child) = (q, self.trie_l[q], true);
                while p > 0 && c > self.trie_c.at(p) { prev = p; p = self.trie_r[prev]; first_child = false; }
                if p == 0 || c < self.trie_c.at(p) {
                    p = self.hyph_insert_trie_node(prev, p, first_child, c);
                }
                if (c as u32) < 256 {
                    self.host.hv.hyph.level1[c as usize] = p;
                }
                q = p;
            }
        }
        self.host.hv.hyph.trie_ptr_seen = self.trie_ptr;
        if self.host.hv.hyph.level2.is_empty() {
            self.host.hv.hyph.level2.resize(L2_CACHE_LEN, (0, 0, 0));
        }
        while l <= k {
            let c = self.hc[l];
            l += 1;
            let slot = (((q as u32).wrapping_mul(0x9E37_79B1) ^ (c as u32)) as usize) & (L2_CACHE_LEN - 1);
            let (pq, pc, pchild) = self.host.hv.hyph.level2[slot];
            if pq == q && pc == c && pchild != 0 {
                q = pchild;
            } else {
                let parent = q;
                let (mut p, mut first_child) = (self.trie_l[q], true);
                while p > 0 && c > self.trie_c.at(p) { q = p; p = self.trie_r[q]; first_child = false; }
                if p == 0 || c < self.trie_c.at(p) { p = self.hyph_insert_trie_node(q, p, first_child, c); }
                self.host.hv.hyph.level2[slot] = (parent, c, p);
                self.host.hv.hyph.trie_ptr_seen = self.trie_ptr;
                q = p;
            }
        }
        if self.trie_o[q] != MIN_TRIE_OP {
            self.print_err_s(b"Duplicate pattern");
            self.help(&[b"(See Appendix H.)"]);
            self.error();
        }
        self.trie_o[q] = v;
    }

    fn hyph_insert_trie_node(&mut self, q: i32, p: i32, first_child: bool, c: i32) -> i32 {
        if self.trie_ptr == self.trie_size { self.overflow(b"pattern memory", self.trie_size); }
        self.trie_ptr += 1;
        let np = self.trie_ptr;
        self.trie_r[np] = p;
        self.trie_l[np] = 0;
        if first_child { self.trie_l[q] = np; } else { self.trie_r[q] = np; }
        self.trie_c.put(np, c);
        self.trie_o[np] = MIN_TRIE_OP;
        np
    }

    /// §1855
    fn hyph_store_codes(&mut self) {
        let c = self.cur_lang;
        let (mut first_child, mut p) = (false, 0);
        let mut q;
        loop {
            q = p; p = self.trie_r[q];
            if p == 0 || c <= self.trie_c.at(p) { break; }
        }
        if p == 0 || c < self.trie_c.at(p) { p = self.hyph_insert_trie_node(q, p, first_child, c); }
        q = p;
        p = self.trie_l[q];
        first_child = true;
        for c in 0..=255 {
            if self.lc_code(c) > 0 || (c == 255 && first_child) {
                if p == 0 { p = self.hyph_insert_trie_node(q, p, first_child, c); }
                else { self.trie_c.put(p, c); }
                self.trie_o[p] = self.lc_code(c);
                q = p; p = self.trie_r[q]; first_child = false;
            }
        }
        if first_child { self.trie_l[q] = 0; } else { self.trie_r[q] = 0; }
    }

    fn clear_trie(&mut self, r: i32) {
        self.set_trie_link(r, 0);
        self.set_trie_op(r, MIN_TRIE_OP);
        self.set_trie_char(r, 0);
    }

    /// §1143
    pub fn init_trie(&mut self) {
        self.pack_bump_hyph_epoch();
        self.op_start[0] = -MIN_TRIE_OP;
        for j in 1..=255 { self.op_start[j] = self.op_start[j - 1] + self.trie_used[j - 1]; }
        for j in 1..=self.trie_op_ptr { self.trie_op_hash[j] = self.op_start[self.trie_op_lang[j]] + self.trie_op_val[j]; }
        for j in 1..=self.trie_op_ptr {
            while self.trie_op_hash[j] > j {
                let k = self.trie_op_hash[j];
                let t = self.hyf_distance[k]; self.hyf_distance[k] = self.hyf_distance[j]; self.hyf_distance[j] = t;
                let t = self.hyf_num[k]; self.hyf_num[k] = self.hyf_num[j]; self.hyf_num[j] = t;
                let t = self.hyf_next[k]; self.hyf_next[k] = self.hyf_next[j]; self.hyf_next[j] = t;
                self.trie_op_hash[j] = self.trie_op_hash[k];
                self.trie_op_hash[k] = k;
            }
        }
        self.host.hv.hyph.clear();
        let cap = ((self.trie_ptr.max(0) as usize) * 2).next_power_of_two().max(1024);
        if cap <= self.trie_size as usize {
            let mask = cap - 1;
            for p in 0..cap as i32 { self.trie_hash[p] = 0; }
            let root = self.compress_trie_fast(self.hyph_root(), mask);
            self.set_hyph_root(root);
            let root = self.compress_trie_fast(self.trie_root(), mask);
            self.set_trie_root(root);
            let clear_end = (cap as i32).max(self.trie_ptr + 1);
            for p in 0..clear_end { self.trie_hash[p] = 0; }
        } else {
            for p in 0..=self.trie_size { self.trie_hash[p] = 0; }
            let root = self.compress_trie(self.hyph_root()); self.set_hyph_root(root);
            let root = self.compress_trie(self.trie_root()); self.set_trie_root(root);
            for p in 0..=self.trie_ptr { self.trie_hash[p] = 0; }
        }
        for p in 0..=255 { self.trie_min[p] = p + 1; }
        self.set_trie_link(0, 1);
        self.trie_max = 0;
        if self.trie_root() != 0 { self.first_fit(self.trie_root()); self.trie_pack(self.trie_root()); }
        if self.hyph_root() != 0 {
            if self.trie_root() == 0 { for p in 0..=255 { self.trie_min[p] = p + 2; } }
            self.first_fit(self.hyph_root());
            self.trie_pack(self.hyph_root());
            self.hyph_start = self.trie_hash[self.hyph_root()];
        }
        if self.trie_max == 0 {
            for r in 0..=256 { self.clear_trie(r); }
            self.trie_max = 256;
        } else {
            if self.hyph_root() > 0 { self.trie_fix(self.hyph_root()); }
            if self.trie_root() > 0 { self.trie_fix(self.trie_root()); }
            let mut r = 0;
            loop {
                let s = self.trie_link(r);
                self.clear_trie(r);
                r = s;
                if r > self.trie_max { break; }
            }
        }
        self.set_trie_char(0, b'?' as i32);
        self.trie_not_ready = false;
    }
}
