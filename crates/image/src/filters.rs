//! xpdf's stream decoders (Stream.cc), eager whole-stream decoding.

use crate::enc_tables::{FLATE_FIXED_DIST, FLATE_FIXED_LIT};

const DECOMPRESSION_BOMB_SIZE: u64 = 50_000_000;
const DECOMPRESSION_BOMB_RATIO: u64 = 200;
const GFX_COLOR_MAX_COMPS: i32 = 32;

fn is_c_space(c: i32) -> bool { matches!(c, 0x20 | 0x09..=0x0d) }
pub(crate) fn lexer_is_space(c: i32) -> bool { matches!(c, 0 | 9 | 10 | 12 | 13 | 32) }

fn getc_slice(s: &[u8], pos: &mut usize) -> i32 {
    if *pos < s.len() { let c = s[*pos] as i32; *pos += 1; c } else { -1 }
}

pub(crate) fn predict(input: &[u8], predictor: i32, width: i32, n_comps: i32, n_bits: i32) -> Option<Vec<u8>> {
    let n_vals = width.wrapping_mul(n_comps);
    let pix_bytes = (n_comps.wrapping_mul(n_bits).wrapping_add(7)) >> 3;
    let row_bytes = ((n_vals.wrapping_mul(n_bits).wrapping_add(7)) >> 3).wrapping_add(pix_bytes);
    if width <= 0 || n_comps <= 0 || n_bits <= 0 || n_comps > GFX_COLOR_MAX_COMPS || n_bits > 16
        || width >= i32::MAX / n_comps || n_vals >= (i32::MAX - 7) / n_bits
    {
        return None;
    }
    let (pix_bytes, row_bytes) = (pix_bytes as usize, row_bytes as usize);
    let (mut pred_line, mut out, mut pos) = (vec![0u8; row_bytes], Vec::with_capacity(input.len()), 0usize);
    let mut up_left = [0u8; GFX_COLOR_MAX_COMPS as usize * 2 + 1];
    loop {
        let cur_pred = if predictor >= 10 {
            if pos >= input.len() { return Some(out); }
            let p = input[pos] as i32 + 10; pos += 1; p
        } else { predictor };
        up_left[..=pix_bytes].fill(0);
        for i in pix_bytes..row_bytes {
            up_left.copy_within(0..pix_bytes, 1);
            up_left[0] = pred_line[i];
            if pos >= input.len() {
                if i > pix_bytes { break; }
                return Some(out);
            }
            let c = input[pos] as i32; pos += 1;
            let (left, up) = (pred_line[i - pix_bytes] as i32, pred_line[i] as i32);
            pred_line[i] = match cur_pred {
                11 => left + c,
                12 => up + c,
                13 => ((left + up) >> 1) + c,
                14 => {
                    let ul = up_left[pix_bytes] as i32;
                    let p = left + up - ul;
                    let (pa, pb, pc) = ((p - left).abs(), (p - up).abs(), (p - ul).abs());
                    (if pa <= pb && pa <= pc { left } else if pb <= pc { up } else { ul }) + c
                }
                _ => c,
            } as u8;
        }
        if predictor == 2 {
            let nc = n_comps as usize;
            if n_bits == 8 {
                for i in pix_bytes..row_bytes { pred_line[i] = pred_line[i].wrapping_add(pred_line[i - nc]); }
            } else if n_bits == 16 {
                for i in (pix_bytes..row_bytes).step_by(2) {
                    let c = ((pred_line[i] as i32 + pred_line[i - 2 * nc] as i32) << 8)
                        + pred_line[i + 1] as i32 + pred_line[i + 1 - 2 * nc] as i32;
                    (pred_line[i], pred_line[i + 1]) = ((c >> 8) as u8, c as u8);
                }
            } else {
                up_left[..nc].fill(0);
                let bit_mask = (1u64 << n_bits) - 1;
                let (mut in_buf, mut out_buf, mut in_bits, mut out_bits) = (0u64, 0u64, 0i32, 0i32);
                let (mut j, mut k) = (pix_bytes, pix_bytes);
                for _ in 0..width {
                    for u in &mut up_left[..nc] {
                        if in_bits < n_bits {
                            in_buf = (in_buf << 8) | (pred_line[j] as u64 & 0xff); j += 1; in_bits += 8;
                        }
                        *u = (((*u as u64).wrapping_add(in_buf >> (in_bits - n_bits))) & bit_mask) as u8;
                        in_bits -= n_bits;
                        out_buf = (out_buf << n_bits) | *u as u64;
                        out_bits += n_bits;
                        if out_bits >= 8 { pred_line[k] = (out_buf >> (out_bits - 8)) as u8; k += 1; out_bits -= 8; }
                    }
                }
                if out_bits > 0 {
                    pred_line[k] = ((out_buf << (8 - out_bits)) + (in_buf & ((1u64 << (8 - out_bits)) - 1))) as u8;
                }
            }
        }
        out.extend_from_slice(&pred_line[pix_bytes..row_bytes]);
    }
}

fn hex_val(c: i32) -> Option<i32> {
    match c as u8 {
        b'0'..=b'9' if c >= 0 => Some(c - b'0' as i32),
        b'A'..=b'F' if c >= 0 => Some(c - b'A' as i32 + 10),
        b'a'..=b'f' if c >= 0 => Some(c - b'a' as i32 + 10),
        _ => None,
    }
}

pub(crate) fn ascii_hex(input: &[u8]) -> Vec<u8> {
    let (mut out, mut pos, mut eof) = (Vec::with_capacity(input.len() / 2), 0usize, false);
    let next_ns = |p: &mut usize| loop { let c = getc_slice(input, p); if !is_c_space(c) { break c; } };
    while !eof {
        let c1 = next_ns(&mut pos);
        if c1 == b'>' as i32 { break; }
        let mut c2 = next_ns(&mut pos);
        if c2 == b'>' as i32 { eof = true; c2 = b'0' as i32; }
        let mut x = match hex_val(c1) { Some(v) => v << 4, None => { if c1 == -1 { eof = true; } 0 } };
        match hex_val(c2) { Some(v) => x += v, None if c2 == -1 => { eof = true; x = 0; } _ => {} }
        out.push((x & 0xff) as u8);
    }
    out
}

pub(crate) fn ascii85(input: &[u8]) -> Vec<u8> {
    let (mut out, mut pos, mut index, mut n, mut eof) = (Vec::with_capacity(input.len() * 4 / 5), 0usize, 0, 0, false);
    let (mut c, mut b) = ([0i32; 5], [0u8; 4]);
    let next_ns = |p: &mut usize| loop { let v = getc_slice(input, p); if !lexer_is_space(v) { break v; } };
    loop {
        if index >= n {
            if eof { return out; }
            index = 0;
            c[0] = next_ns(&mut pos);
            if c[0] == b'~' as i32 || c[0] == -1 { return out; }
            if c[0] == b'z' as i32 { b = [0; 4]; n = 4; }
            else {
                let mut k = 1;
                while k < 5 {
                    c[k] = next_ns(&mut pos);
                    if c[k] == b'~' as i32 || c[k] == -1 { break; }
                    k += 1;
                }
                n = k - 1;
                if k < 5 && (c[k] == b'~' as i32 || c[k] == -1) {
                    c[k + 1..].fill(0x21 + 84);
                    eof = true;
                }
                let mut t = c.iter().fold(0u64, |acc, &e| acc.wrapping_mul(85).wrapping_add((e - 0x21) as i64 as u64));
                for k in (0..4).rev() { b[k] = (t & 0xff) as u8; t >>= 8; }
            }
        }
        out.push(b[index.min(3)]);
        index += 1;
    }
}

pub(crate) fn lzw(input: &[u8], early: i32) -> Vec<u8> {
    #[derive(Clone, Copy, Default)]
    struct Entry { length: i32, head: i32, tail: u8 }
    let (mut table, mut seq_buf) = (vec![Entry::default(); 4097], vec![0u8; 4097]);
    let (mut out, mut pos, mut in_buf, mut in_bits) = (Vec::with_capacity(input.len() * 2), 0usize, 0u32, 0i32);
    let (mut next_code, mut next_bits, mut seq_len, mut first) = (258i32, 9i32, 0i32, true);
    let (mut new_char, mut prev_code, mut total_in, mut total_out) = (0i32, 0i32, 0u64, 0u64);
    loop {
        while in_bits < next_bits {
            if pos >= input.len() { return out; }
            in_buf = (in_buf << 8) | input[pos] as u32; pos += 1; in_bits += 8; total_in += 1;
        }
        let code = ((in_buf >> (in_bits - next_bits)) & ((1u32 << next_bits) - 1)) as i32;
        in_bits -= next_bits;
        if code == 257 { return out; }
        if code == 256 { (next_code, next_bits, seq_len, first) = (258, 9, 0, true); continue; }
        if next_code >= 4097 { (next_code, next_bits, seq_len, first) = (258, 9, 0, true); }
        let next_length = seq_len + 1;
        if code < 256 { seq_buf[0] = code as u8; seq_len = 1; }
        else if code < next_code {
            seq_len = table[code as usize].length;
            let mut j = code;
            for i in (1..seq_len).rev() { seq_buf[i as usize] = table[j as usize].tail; j = table[j as usize].head; }
            seq_buf[0] = j as u8;
        } else if code == next_code { seq_buf[seq_len as usize] = new_char as u8; seq_len += 1; }
        else { return out; }
        new_char = seq_buf[0] as i32;
        if first { first = false; }
        else {
            table[next_code as usize] = Entry { length: next_length, head: prev_code, tail: new_char as u8 };
            next_code += 1;
            match next_code + early { 512 => next_bits = 10, 1024 => next_bits = 11, 2048 => next_bits = 12, _ => {} }
        }
        prev_code = code;
        total_out += seq_len as u64;
        if total_out > DECOMPRESSION_BOMB_SIZE && total_in < total_out / DECOMPRESSION_BOMB_RATIO { return out; }
        out.extend_from_slice(&seq_buf[..seq_len as usize]);
    }
}

pub(crate) fn run_length(input: &[u8]) -> Vec<u8> {
    let (mut out, mut pos) = (Vec::with_capacity(input.len()), 0usize);
    let getc = |p: &mut usize| if *p < input.len() { let c = input[*p]; *p += 1; c } else { 0xff };
    while pos < input.len() {
        let c = input[pos] as i32; pos += 1;
        if c == 0x80 { break; }
        if c < 0x80 { for _ in 0..=c { out.push(getc(&mut pos)); } }
        else { let v = getc(&mut pos); out.resize(out.len() + (0x101 - c) as usize, v); }
    }
    out
}

const FLATE_WINDOW: i32 = 32768;
const CODE_LEN_CODE_MAP: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
const LENGTH_DECODE: [(i32, i32); 31] = [
    (0, 3), (0, 4), (0, 5), (0, 6), (0, 7), (0, 8), (0, 9), (0, 10), (1, 11), (1, 13), (1, 15), (1, 17), (2, 19), (2, 23),
    (2, 27), (2, 31), (3, 35), (3, 43), (3, 51), (3, 59), (4, 67), (4, 83), (4, 99), (4, 115), (5, 131), (5, 163), (5, 195),
    (5, 227), (0, 258), (0, 258), (0, 258),
];
const DIST_DECODE: [(i32, i32); 30] = [
    (0, 1), (0, 2), (0, 3), (0, 4), (1, 5), (1, 7), (2, 9), (2, 13), (3, 17), (3, 25), (4, 33), (4, 49), (5, 65), (5, 97),
    (6, 129), (6, 193), (7, 257), (7, 385), (8, 513), (8, 769), (9, 1025), (9, 1537), (10, 2049), (10, 3073), (11, 4097),
    (11, 6145), (12, 8193), (12, 12289), (13, 16385), (13, 24577),
];

#[derive(Default)]
struct HuffTab { codes: Vec<(u16, u16)>, max_len: i32 }

struct Flate<'a> { input: &'a [u8], pos: usize, code_buf: u64, code_size: i32, total_in: u64 }

impl Flate<'_> {
    fn getc(&mut self) -> i32 { getc_slice(self.input, &mut self.pos) }

    fn huffman(&mut self, codes: &[(u16, u16)], max_len: i32) -> i32 {
        while self.code_size < max_len {
            let c = self.getc();
            if c < 0 { break; }
            self.code_buf |= (c as u64) << self.code_size; self.code_size += 8; self.total_in += 1;
        }
        let (len, val) = codes[(self.code_buf & ((1u64 << max_len) - 1)) as usize];
        if self.code_size == 0 || self.code_size < len as i32 || len == 0 { return -1; }
        self.code_buf >>= len; self.code_size -= len as i32;
        val as i32
    }

    fn bits(&mut self, bits: i32) -> i32 {
        while self.code_size < bits {
            let c = self.getc();
            if c < 0 { return -1; }
            self.code_buf |= (c as u64) << self.code_size; self.code_size += 8; self.total_in += 1;
        }
        let c = (self.code_buf & ((1u64 << bits) - 1)) as i32;
        self.code_buf >>= bits; self.code_size -= bits;
        c
    }

    fn read_dynamic_codes(&mut self, lit: &mut HuffTab, dist: &mut HuffTab) -> bool {
        let (nl, nd, nc) = (self.bits(5), self.bits(5), self.bits(4));
        if nl < 0 || nd < 0 || nc < 0 { return false; }
        let (num_lit, num_dist, num_clen) = (nl + 257, nd + 1, nc + 4);
        if num_lit > 288 || num_dist > 30 || num_clen > 19 { return false; }
        let mut clen = [0i32; 19];
        for i in 0..num_clen as usize {
            let v = self.bits(3);
            if v == -1 { return false; }
            clen[CODE_LEN_CODE_MAP[i]] = v;
        }
        let clen_tab = comp_huffman_codes(&clen);
        let total = (num_lit + num_dist) as usize;
        let (mut lengths, mut len, mut i) = (vec![0i32; total], 0, 0usize);
        while i < total {
            let code = self.huffman(&clen_tab.codes, clen_tab.max_len);
            if code == -1 { return false; }
            if (16..=18).contains(&code) {
                let (nb, base) = match code { 16 => (2, 3), 17 => (3, 3), _ => (7, 11) };
                let r = self.bits(nb);
                if r == -1 { return false; }
                let r = r as usize + base;
                if i + r > total { return false; }
                if code == 16 { lengths[i..i + r].fill(len); } else { len = 0; }
                i += r;
            } else { len = code; lengths[i] = code; i += 1; }
        }
        *lit = comp_huffman_codes(&lengths[..num_lit as usize]);
        *dist = comp_huffman_codes(&lengths[num_lit as usize..]);
        true
    }
}

fn comp_huffman_codes(lengths: &[i32]) -> HuffTab {
    let max_len = lengths.iter().copied().max().unwrap_or(0).max(0);
    let tab_size = 1usize << max_len;
    let (mut codes, mut code, mut skip) = (vec![(0u16, 0u16); tab_size], 0u32, 2usize);
    for len in 1..=max_len {
        for (val, &l) in lengths.iter().enumerate() {
            if l == len {
                let (mut code2, mut t) = (0u32, code);
                for _ in 0..len { code2 = (code2 << 1) | (t & 1); t >>= 1; }
                for i in (code2 as usize..tab_size).step_by(skip) { codes[i] = (len as u16, val as u16); }
                code += 1;
            }
        }
        code <<= 1; skip <<= 1;
    }
    HuffTab { codes, max_len }
}

pub(crate) fn flate(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len() * 3);
    if input.len() < 2 { return out; }
    let (cmf, flg) = (input[0] as i32, input[1] as i32);
    if cmf & 0x0f != 0x08 || ((cmf << 8) + flg) % 31 != 0 || flg & 0x20 != 0 { return out; }
    let mut f = Flate { input, pos: 2, code_buf: 0, code_size: 0, total_in: 2 };
    let (mut total_out, mut end_of_block, mut eof, mut compressed, mut block_len) = (0u64, true, false, false, 0i32);
    let (mut lit, mut dist) = (HuffTab::default(), HuffTab::default());
    loop {
        if end_of_block && eof { return out; }
        if end_of_block {
            let hdr = f.bits(3);
            if hdr & 1 != 0 { eof = true; }
            let ok = match hdr >> 1 {
                0 => {
                    compressed = false;
                    let b = [f.getc(), f.getc(), f.getc(), f.getc()];
                    if b.iter().all(|&x| x >= 0) {
                        block_len = b[0] | (b[1] << 8);
                        if (b[2] | (b[3] << 8)) == (!block_len & 0xffff) {
                            f.code_buf = 0; f.code_size = 0; f.total_in += 4; true
                        } else { false }
                    } else { false }
                }
                1 => { compressed = true; lit.max_len = -1; dist.max_len = -1; true }
                2 => { compressed = true; f.read_dynamic_codes(&mut lit, &mut dist) }
                _ => false,
            };
            if !ok { return out; }
            end_of_block = false;
        }
        if compressed {
            let (lt, lm) = if lit.max_len < 0 { (&FLATE_FIXED_LIT[..], 9) } else { (&lit.codes[..], lit.max_len) };
            let (dt, dm) = if dist.max_len < 0 { (&FLATE_FIXED_DIST[..], 5) } else { (&dist.codes[..], dist.max_len) };
            loop {
                let code1 = f.huffman(lt, lm);
                if code1 < 0 { return out; }
                let remain = if code1 < 256 { out.push(code1 as u8); 1 }
                else if code1 == 256 { end_of_block = true; break; }
                else {
                    let (lbits, lfirst) = LENGTH_DECODE[(code1 - 257) as usize];
                    let extra_l = if lbits > 0 { let v = f.bits(lbits); if v < 0 { return out; } v } else { 0 };
                    let len = (lfirst + extra_l) as usize;
                    let dcode = f.huffman(dt, dm);
                    if dcode < 0 { return out; }
                    let (dbits, dfirst) = DIST_DECODE[dcode as usize];
                    let extra_d = if dbits > 0 { let v = f.bits(dbits); if v < 0 { return out; } v } else { 0 };
                    let (d, n) = ((dfirst + extra_d) as usize, out.len());
                    if d <= n && d >= len { out.extend_from_within(n - d..n - d + len); }
                    else { for k in 0..len { out.push(if n + k >= d { out[n + k - d] } else { 0 }); } }
                    len
                };
                total_out += remain as u64;
                if total_out > DECOMPRESSION_BOMB_SIZE && f.total_in < total_out / DECOMPRESSION_BOMB_RATIO {
                    out.truncate(out.len() - remain); return out;
                }
            }
        } else {
            let len = block_len.min(FLATE_WINDOW) as usize;
            let take = len.min(f.input.len() - f.pos);
            out.extend_from_slice(&f.input[f.pos..f.pos + take]);
            f.pos += take;
            if take < len { end_of_block = true; eof = true; }
            block_len -= len as i32;
            if block_len == 0 { end_of_block = true; }
            f.total_in += take as u64;
            total_out += take as u64;
            if total_out > DECOMPRESSION_BOMB_SIZE && f.total_in < total_out / DECOMPRESSION_BOMB_RATIO {
                out.truncate(out.len() - take); return out;
            }
        }
    }
}
