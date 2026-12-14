//! §274-289 Part 18: the hash table.
//!
//! Open-addressed hash table (not literal WEB chaining).  `id_lookup` searches
//! `hash_tab` by open addressing with linear probing.  An entry is `(hash32 << 32) | p`, 0 when empty;
//! `p` is never 0.  There is no `next`.  A new control sequence takes the next `eqtb` location above
//! `EQTB_SIZE`.  Nothing is ever deleted, and the table doubles at half full, rehashing from the
//! stored `hash32` without touching a name.  `id_lookup` answers as WEB's does; only the location it
//! gives differs, and that shows nowhere but in statistics.
//!
//! `prim_lookup` keeps its chained table as written.
#![forbid(unsafe_code)]
#![deny(unreachable_patterns, unused_variables)]
#![allow(non_snake_case, unused_mut, unused_imports)]

use crate::access::*;
use crate::consts::*;
use crate::host::*;
use crate::raw::*;
use crate::state::*;

/// `hash_tab_size` at the first use, in slots.  A format holds the size it grew to.
const HASH_TAB_FIRST_SIZE: i32 = 1 << 14;

// Every location of `eqtb` could be a control sequence and the table would still be at most half
// full, so it never has to grow past its capacity and a search always ends at an empty slot.
const _: () = assert!(EQTB_CAP * 2 <= HASH_TAB_CAP);
const _: () = assert!(HASH_TAB_CAP.is_power_of_two() && HASH_TAB_FIRST_SIZE as usize <= HASH_TAB_CAP);

#[inline(always)]
fn hash_mix(x: u64) -> u64 {
    let m = x as u128 * 0x9E37_79B9_7F4A_7C15_u128;
    m as u64 ^ (m >> 64) as u64
}

/// §280 Compute the hash code |h|: a word at a time, with the last word overlapping the one before.
#[inline(always)]
pub fn hash_name(s: &[u8]) -> u32 {
    let mut h = s.len() as u64;
    let last = if let Some(w) = s.last_chunk::<8>() {
        let mut r = s;
        while let Some((x, rest)) = r.split_first_chunk::<8>() {
            if rest.is_empty() {
                break;
            }
            h = hash_mix(h ^ u64::from_le_bytes(*x));
            r = rest;
        }
        u64::from_le_bytes(*w)
    } else if let (Some(a), Some(b)) = (s.first_chunk::<4>(), s.last_chunk::<4>()) {
        u32::from_le_bytes(*a) as u64 | (u32::from_le_bytes(*b) as u64) << 32
    } else if let (Some(&a), Some(&b)) = (s.first(), s.last()) {
        // one to three bytes
        a as u64 | (s[s.len() / 2] as u64) << 8 | (b as u64) << 16
    } else {
        0
    };
    hash_mix(h ^ last) as u32
}

/// `a=b`, for what is nearly always a match: a word at a time, without the call of `==` on slices,
/// which would make `id_lookup` save registers on every search.
#[inline(always)]
fn hash_same_name(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    if let (Some(la), Some(lb)) = (a.last_chunk::<8>(), b.last_chunk::<8>()) {
        for (x, y) in a.chunks_exact(8).zip(b.chunks_exact(8)) {
            let (x, y): ([u8; 8], [u8; 8]) = (x.try_into().unwrap(), y.try_into().unwrap());
            if u64::from_le_bytes(x) != u64::from_le_bytes(y) {
                return false;
            }
        }
        u64::from_le_bytes(*la) == u64::from_le_bytes(*lb)
    } else if let (Some(fa), Some(fb), Some(la), Some(lb)) = (a.first_chunk::<4>(), b.first_chunk::<4>(), a.last_chunk::<4>(), b.last_chunk::<4>()) {
        u32::from_le_bytes(*fa) == u32::from_le_bytes(*fb) && u32::from_le_bytes(*la) == u32::from_le_bytes(*lb)
    } else {
        // at most three bytes
        a.iter().zip(b).all(|(x, y)| x == y)
    }
}

impl Tex {
    /// §278
    /// Open addressing in hash_tab; run-time control sequences are sequential above EQTB_SIZE.
    pub fn id_lookup(&mut self, j: i32, l: i32) -> i32 {
        if self.hash_tab_size == 0 {
            self.hash_tab_size = HASH_TAB_FIRST_SIZE;
        }
        #[cfg(feature = "commute-probe")]
        {
            let copy = self.buffer.range(j, j + l).to_vec();
            self.probe_lookup(&copy);
        }
        let name = self.buffer.range(j, j + l);
        let h = hash_name(name);
        let mask = self.hash_tab_size - 1;
        let mut i = h as i32 & mask;
        loop {
            let e = self.hash_tab[i];
            if e == 0 {
                break;
            }
            if (e >> 32) as u32 == h {
                let p = e as u32 as i32;
                let s = self.text(p);
                if hash_same_name(self.str_pool.range(self.str_start[s], self.str_start[s + 1]), name) {
                    return p;
                }
            }
            i = (i + 1) & mask;
        }
        if self.no_new_control_sequence {
            return UNDEFINED_CONTROL_SEQUENCE;
        }
        self.hash_new_cs(j, l, h)
    }

    /// A control sequence by its name, `undefined_control_sequence` if the table has no such name: `id_lookup` that can create nothing and needs no `buffer`.
    pub fn find_cs(&self, name: &[u8]) -> i32 {
        match name.len() {
            0 => return NULL_CS,
            1 => return SINGLE_BASE + name[0] as i32,
            _ => {}
        }
        if self.hash_tab_size == 0 {
            return UNDEFINED_CONTROL_SEQUENCE;
        }
        let h = hash_name(name);
        let mask = self.hash_tab_size - 1;
        let mut i = h as i32 & mask;
        loop {
            let e = self.hash_tab[i];
            if e == 0 {
                return UNDEFINED_CONTROL_SEQUENCE;
            }
            if (e >> 32) as u32 == h {
                let p = e as u32 as i32;
                let s = self.text(p);
                if hash_same_name(self.str_pool.range(self.str_start[s], self.str_start[s + 1]), name) {
                    return p;
                }
            }
            i = (i + 1) & mask;
        }
    }

    pub(crate) fn intern_cs_bytes(&mut self, name: &[u8]) -> i32 {
        match name.len() {
            0 => return NULL_CS,
            1 => return SINGLE_BASE + name[0] as i32,
            _ => {}
        }
        if self.hash_tab_size == 0 {
            self.hash_tab_size = HASH_TAB_FIRST_SIZE;
        }
        let h = hash_name(name);
        let mask = self.hash_tab_size - 1;
        let mut i = h as i32 & mask;
        loop {
            let e = self.hash_tab[i];
            if e == 0 {
                break;
            }
            if (e >> 32) as u32 == h {
                let p = e as u32 as i32;
                let s = self.text(p);
                if hash_same_name(self.str_pool.range(self.str_start[s], self.str_start[s + 1]), name) {
                    return p;
                }
            }
            i = (i + 1) & mask;
        }
        let p = EQTB_SIZE + 1 + self.hash_high;
        let full = crate::main::ORACLE_HASH_SIZE + self.hash_extra;
        if self.cs_count >= full || p > self.eqtb_top {
            self.overflow(b"hash size", full);
        }
        self.hash_high += 1;
        self.eqtb[p] = Word::hb(NULL, UNDEFINED_CS, LEVEL_ZERO);
        self.eq_flags_update(p, UNDEFINED_CS);
        let w = ((p as u32 >> 6) + 1) as i32;
        if w > self.cs_bits_words {
            self.cs_bits_words = w;
        }
        self.hash_tab_insert(h, p);
        let len = name.len() as i32;
        self.str_room(len);
        let d = self.cur_length();
        while self.pool_ptr > self.str_start[self.str_ptr] {
            self.pool_ptr -= 1;
            let c = self.str_pool.at(self.pool_ptr);
            self.str_pool.put(self.pool_ptr + len, c);
        }
        for &c in name {
            self.append_char(c as i32);
        }
        let s = self.make_string();
        self.set_text(p, s);
        self.pool_ptr += d;
        self.cs_count += 1;
        p
    }

    /// §279 Insert a new control sequence, and return where it went.
    ///
    /// `id_lookup` runs while a string is in progress, since `scan_file_name` calls `get_x_token`
    /// between `more_name` calls.  So the move of the current string is as written.
    #[cold]
    #[inline(never)]
    fn hash_new_cs(&mut self, j: i32, l: i32, h: u32) -> i32 {
        let p = EQTB_SIZE + 1 + self.hash_high;
        // §279: the oracle's table has its 15000 places and `hash_extra`, and each new name takes one, wherever it comes.  So it is full after that many.
        let full = crate::main::ORACLE_HASH_SIZE + self.hash_extra;
        if self.cs_count >= full || p > self.eqtb_top {
            self.overflow(b"hash size", full);
        }
        self.hash_high += 1;
        // §240's value: region 2 stops at EQTB_SIZE, so nothing else has set this entry.
        self.eqtb[p] = Word::hb(NULL, UNDEFINED_CS, LEVEL_ZERO);
        self.eq_flags_update(p, UNDEFINED_CS);
        let w = ((p as u32 >> 6) + 1) as i32;
        if w > self.cs_bits_words {
            self.cs_bits_words = w;
        }
        self.hash_tab_insert(h, p);
        self.str_room(l);
        let d = self.cur_length();
        while self.pool_ptr > self.str_start[self.str_ptr] {
            self.pool_ptr -= 1;
            let c = self.str_pool.at(self.pool_ptr);
            self.str_pool.put(self.pool_ptr + l, c);
        } // move current string up to make room for another
        for k in j..j + l {
            let c = self.buffer.at(k);
            self.append_char(c);
        }
        let s = self.make_string();
        self.set_text(p, s);
        self.pool_ptr += d;
        self.cs_count += 1;
        p
    }

    /// What §260 comes to on the oracle for the names made so far, in the order they were made: its `hash_high`, the names that found the place of their §261 hash taken while
    /// `hash_extra` had room.  A format keeps this for §1486, as `hash_high` here counts every name.  Those past `hash_extra` take a free place from the top of the 15000, which can be another name's first.
    pub fn hash_oracle_high(&self) -> i32 {
        let mut taken = vec![false; crate::main::ORACLE_HASH_SIZE as usize];
        let mut hash_used = taken.len();
        let mut high = 0;
        for p in EQTB_SIZE + 1..=EQTB_SIZE + self.hash_high {
            let s = self.text(p);
            let Some((&first, rest)) = self.str_pool.range(self.str_start[s], self.str_start[s + 1]).split_first() else { continue };
            let mut h = first as i32;
            for &c in rest {
                h = h + h + c as i32;
                while h >= HASH_PRIME {
                    h -= HASH_PRIME;
                }
            }
            if !taken[h as usize] {
                taken[h as usize] = true;
            } else if high < self.hash_extra {
                high += 1;
            } else {
                while hash_used > 0 {
                    hash_used -= 1;
                    if !taken[hash_used] {
                        taken[hash_used] = true;
                        break;
                    }
                }
            }
        }
        high
    }

    /// Enters `p` under `h`, doubling the table first if that would make it more than half full.
    fn hash_tab_insert(&mut self, h: u32, p: i32) {
        if 2 * (self.hash_tab_used + 1) > self.hash_tab_size {
            self.hash_tab_grow();
        }
        let mask = self.hash_tab_size - 1;
        let mut i = h as i32 & mask;
        while self.hash_tab[i] != 0 {
            i = (i + 1) & mask;
        }
        self.hash_tab[i] = (h as u64) << 32 | p as u64;
        self.hash_tab_used += 1;
    }

    /// Doubles the table.  It takes a few milliseconds at most and happens a few times per format
    /// build, so a temporary copy of the entries is fine.
    #[cold]
    #[inline(never)]
    pub(crate) fn hash_tab_grow(&mut self) {
        let old = self.hash_tab_size;
        let entries: Vec<u64> = self.hash_tab.range(0, old).iter().copied().filter(|&e| e != 0).collect();
        self.hash_tab.range_mut(0, old).fill(0);
        self.hash_tab_size = old * 2;
        let mask = self.hash_tab_size - 1;
        for e in entries {
            let mut i = (e >> 32) as i32 & mask;
            while self.hash_tab[i] != 0 {
                i = (i + 1) & mask;
            }
            self.hash_tab[i] = e;
        }
    }

    /// §281
    pub fn prim_lookup(&mut self, s: i32) -> i32 {
        let mut p;
        let mut l = 0; // WEB leaves it unset for a single character; no multi-letter name has length 0
        'found: {
            if s <= BIGGEST_CHAR {
                if s < 0 {
                    p = UNDEFINED_PRIMITIVE;
                    break 'found;
                } else {
                    p = (s % PRIM_PRIME) + PRIM_BASE; // we start searching here
                }
            } else {
                let j = self.str_start[s];
                if s == self.str_ptr {
                    l = self.cur_length();
                } else {
                    l = self.length(s);
                }
                // §283 Compute the primitive code |h|
                let mut h = self.str_pool.at(j);
                for k in j + 1..j + l {
                    h = h + h + self.str_pool.at(k);
                    while h >= PRIM_PRIME {
                        h -= PRIM_PRIME;
                    }
                }
                p = h + PRIM_BASE; // we start searching here; note that 0<=h<prim_prime
            }
            loop {
                if self.prim_text(p) > 1 + BIGGEST_CHAR {
                    // p points a multi-letter primitive
                    if self.length(self.prim_text(p) - 1) == l && self.str_eq_str(self.prim_text(p) - 1, s) {
                        break 'found;
                    }
                } else if self.prim_text(p) == 1 + s {
                    break 'found; // p points a single-letter primitive
                }
                if self.prim_next(p) == 0 {
                    if self.no_new_control_sequence {
                        p = UNDEFINED_PRIMITIVE;
                    } else {
                        // §282 Insert a new primitive after |p|, then make |p| point to it
                        if self.prim_text(p) > 0 {
                            loop {
                                if self.prim_used == PRIM_BASE {
                                    self.overflow(b"primitive size", PRIM_SIZE);
                                }
                                self.prim_used -= 1;
                                if self.prim_text(self.prim_used) == 0 {
                                    break; // search for an empty location in prim
                                }
                            }
                            self.set_prim_next(p, self.prim_used);
                            p = self.prim_used;
                        }
                        self.set_prim_text(p, s + 1);
                    }
                    break 'found;
                }
                p = self.prim_next(p);
            }
        }
        p
    }

    /// §284
    pub fn print_cs(&mut self, p: i32) {
        if p < HASH_BASE {
            // single character
            if p >= SINGLE_BASE {
                if p == NULL_CS {
                    self.print_esc_s(b"csname");
                    self.print_esc_s(b"endcsname");
                    self.print_char(b' ' as i32);
                } else {
                    self.print_esc(p - SINGLE_BASE);
                    if self.v_image.cm.rec != 0 {
                        self.case_memo_read(crate::case_memo::RD_EQTB, CAT_CODE_BASE + p - SINGLE_BASE);
                    }
                    if self.cat_code(p - SINGLE_BASE) == LETTER {
                        self.print_char(b' ' as i32);
                    }
                }
            } else if p < ACTIVE_BASE {
                self.print_esc_s(b"IMPOSSIBLE.");
            } else {
                self.print(p - ACTIVE_BASE);
            }
        } else if (p >= UNDEFINED_CONTROL_SEQUENCE && p <= EQTB_SIZE) || p > self.eqtb_top {
            self.print_esc_s(b"IMPOSSIBLE.");
        } else if self.text(p) >= self.str_ptr {
            self.print_esc_s(b"NONEXISTENT.");
        } else {
            if p >= PRIM_EQTB_BASE && p < FROZEN_NULL_FONT {
                self.print_esc(self.prim_text(p - PRIM_EQTB_BASE) - 1);
            } else {
                if self.v_image.cm.rec != 0 {
                    self.case_memo_cs_text(p);
                }
                self.print_esc(self.text(p));
            }
            self.print_char(b' ' as i32);
        }
    }

    /// §285
    pub fn sprint_cs(&mut self, p: i32) {
        if p < HASH_BASE {
            if p < SINGLE_BASE {
                self.print(p - ACTIVE_BASE);
            } else if p < NULL_CS {
                self.print_esc(p - SINGLE_BASE);
            } else {
                self.print_esc_s(b"csname");
                self.print_esc_s(b"endcsname");
            }
        } else if p >= PRIM_EQTB_BASE && p < FROZEN_NULL_FONT {
            self.print_esc(self.prim_text(p - PRIM_EQTB_BASE) - 1);
        } else {
            if self.v_image.cm.rec != 0 {
                self.case_memo_cs_text(p);
            }
            self.print_esc(self.text(p));
        }
    }

    /// §286
    /// s is the name.  A one-byte name is a single character: cur_val=s[0]+SINGLE_BASE.
    ///
    /// WEB's `flush_string; text(cur_val):=s` throws away the copy `id_lookup` made, in favour of the
    /// one in the pool file.  There is no pool file here, so that copy is the name.
    pub fn primitive(&mut self, s: &[u8], c: i32, o: i32) {
        let prim_val;
        if let [ch] = *s {
            self.cur_val = ch as i32 + SINGLE_BASE;
            prim_val = self.prim_lookup(ch as i32);
        } else {
            let l = s.len() as i32;
            // we will move s into the (possibly non-empty) buffer
            if self.first + l > self.buf_size + 1 {
                self.overflow(b"buffer size", self.buf_size);
            }
            for (k, &ch) in s.iter().enumerate() {
                self.buffer.put(self.first + k as i32, ch as i32);
            }
            self.cur_val = self.id_lookup(self.first, l); // no_new_control_sequence is false
            prim_val = self.prim_lookup(self.text(self.cur_val));
        }
        self.set_eq_level(self.cur_val, LEVEL_ONE);
        self.set_eq_type(self.cur_val, c);
        self.eq_flags_update(self.cur_val, c);
        self.set_equiv(self.cur_val, o);
        self.set_prim_eq_level(prim_val, LEVEL_ONE);
        self.set_prim_eq_type(prim_val, c);
        self.set_prim_equiv(prim_val, o);
    }
}
