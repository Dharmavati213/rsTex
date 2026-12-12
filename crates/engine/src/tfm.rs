//! §565-609 Part 30: font metric data.
//!
//! `getc` gives -1 past the end of the file, as C does, and nothing here checks for that until §602: a
//! short file reads as what the -1s make of the fields.  `tfm_temp` keeps the -1, while `a`, `b`, `c` and
//! `d` are `eight_bits`, `unsigned char` in the oracle's C, so there it is 255: that is the `& 255` below.
#![forbid(unsafe_code)]
#![deny(unreachable_patterns, unused_variables)]
#![allow(non_snake_case, unused_mut, unused_imports)]

use crate::access::*;
use crate::consts::*;
use crate::host::*;
use crate::raw::*;
use crate::state::*;

impl Tex {
    /// §590 `fget`
    #[inline(always)]
    fn fget(&mut self) { self.tfm_temp = self.getc(TFM_FILE); }
    /// §590 `store_four_quarters`, up to its assignment: `a`, `b`, `c`, `d` are in the result.
    #[inline(always)]
    fn tfm_four_quarters(&mut self) -> FourQuarters {
        if let Slot::In(i) = &mut self.host.files[TFM_FILE as usize] {
            if let Some(bytes) = i.data.get(i.pos..i.pos + 4) {
                let (b0, b1, b2, b3) = (bytes[0] as i32, bytes[1] as i32, bytes[2] as i32, bytes[3] as i32);
                i.pos += 4;
                self.tfm_temp = b3;
                return FourQuarters { b0, b1, b2, b3 };
            }
        }
        self.tfm_four_quarters_slow()
    }

    #[cold]
    #[inline(never)]
    fn tfm_four_quarters_slow(&mut self) -> FourQuarters {
        self.fget(); let b0 = self.tfm_temp & 255;
        self.fget(); let b1 = self.tfm_temp & 255;
        self.fget(); let b2 = self.tfm_temp & 255;
        self.fget(); let b3 = self.tfm_temp & 255;
        FourQuarters { b0, b1, b2, b3 }
    }

    /// §571 `store_scaled`, up to its assignment: `None` is `abort`.
    #[inline(always)]
    fn tfm_scaled(&mut self, z: i32, alpha: i32, beta: i32) -> Option<i32> {
        let q = self.tfm_four_quarters();
        let (a, b, c, d) = (q.b0, q.b1, q.b2, q.b3);
        let sw = if z >= 0 && beta > 0 && (beta & (beta - 1)) == 0 {
            (((((d * z) >> 8) + c * z) >> 8) + b * z) >> beta.trailing_zeros()
        } else { (((d * z) / 0o400 + c * z) / 0o400 + b * z) / beta };
        if a == 0 { Some(sw) } else if a == 255 { Some(sw - alpha) } else { None }
    }

    /// Decode `slice` (4 bytes per TFM fix_word) into `font_info[start..]`. Returns `false` on malformed `a`.
    #[inline]
    fn tfm_decode_scaled(font_info: &mut A<Word, FONT_MEM_CAP>, start: i32, slice: &[u8], z: i32, alpha: i32, beta: i32) -> bool {
        if slice.is_empty() { return true; } let mut k = start; if z >= 0 && beta > 0 && (beta & (beta - 1)) == 0 {
            let beta_shift = beta.trailing_zeros();
            for chunk in slice.chunks_exact(4) {
                let (a, b, c, d) = (chunk[0] as i32, chunk[1] as i32, chunk[2] as i32, chunk[3] as i32);
                let sw = (((((d * z) >> 8) + c * z) >> 8) + b * z) >> beta_shift;
                let val = if a == 0 { sw } else if a == 255 { sw - alpha } else { return false };
                font_info[k].set_sc(val);
                k += 1;
            }
        } else {
            for chunk in slice.chunks_exact(4) {
                let (a, b, c, d) = (chunk[0] as i32, chunk[1] as i32, chunk[2] as i32, chunk[3] as i32);
                let sw = (((d * z) / 0o400 + c * z) / 0o400 + b * z) / beta;
                let val = if a == 0 { sw } else if a == 255 { sw - alpha } else { return false };
                font_info[k].set_sc(val);
                k += 1;
            }
        }
        true
    }

    /// Bulk-read `start..end` scaled TFM words from `TFM_FILE` (used by slow path).
    #[inline]
    fn tfm_read_scaled_range(&mut self, start: i32, end: i32, z: i32, alpha: i32, beta: i32) -> bool {
        let count = (end - start) as usize;
        if count == 0 { return true; } if let Slot::In(i) = &mut self.host.files[TFM_FILE as usize] {
            let byte_len = count * 4;
            if let Some(slice) = i.data.get(i.pos..i.pos + byte_len) {
                if !Self::tfm_decode_scaled(&mut self.font_info, start, slice, z, alpha, beta) { return false; }
                self.tfm_temp = slice[byte_len - 1] as i32;
                i.pos += byte_len;
                return true;
            }
        }
        for k in start..end {
            let Some(sw) = self.tfm_scaled(z, alpha, beta) else { return false };
            self.font_info[k].set_sc(sw);
        }
        true
    }

    /// §587 `start_font_error_message`
    fn start_font_error_message(&mut self, u: i32, nom: i32, aire: i32, s: i32) {
        self.print_err_s(b"Font ");
        self.sprint_cs(u);
        self.print_char(b'=' as i32);
        self.print_file_name(nom, aire, S_EMPTY);
        if s >= 0 {
            self.print_s(b" at ");
            self.print_scaled(s);
            self.print_s(b"pt");
        } else if s != -1000 { self.print_s(b" scaled "); self.print_int((s as i64).wrapping_neg()); }
    }

    #[cold]
    fn font_room_error(&mut self, u: i32, nom: i32, aire: i32, s: i32) {
        self.start_font_error_message(u, nom, aire, s);
        self.print_s(b" not loaded: Not enough room left");
        self.help(&[
            b"I'm afraid I won't be able to make use of this font,",
            b"because my memory for character-size data is too small.",
            b"If you're really stuck, ask a wizard to enlarge me.",
            b"Or maybe try `I\\font<same font id>=<name of loaded font>'.",
        ]);
        self.error();
    }

    /// §592 Check room and initialize font base pointers. Returns `Ok((f, lf_alloc))` or `Err(room_err)`.
    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    fn tfm_setup_bases(&mut self, lf: i32, lh: i32, bc: i32, ec: i32, nw: i32, nh: i32, nd: i32, ni: i32, nl: i32, nk: i32, ne: i32, np: i32, u: i32, nom: i32, aire: i32, s: i32) -> Result<(i32, i32), bool> {
        let mut lf = lf - 6 - lh;
        if np < 7 { lf += 7 - np; } if self.font_ptr == self.font_max || self.fmem_ptr + lf > self.font_mem_size {
            self.font_room_error(u, nom, aire, s);
            return Err(true);
        }
        let f = self.font_ptr + 1;
        self.pdf_font_attr[f] = S_EMPTY;
        self.char_base[f] = self.fmem_ptr - bc;
        self.width_base[f] = self.char_base[f] + ec + 1;
        self.height_base[f] = self.width_base[f] + nw;
        self.depth_base[f] = self.height_base[f] + nh;
        self.italic_base[f] = self.depth_base[f] + nd;
        self.lig_kern_base[f] = self.italic_base[f] + ni;
        self.kern_base[f] = self.lig_kern_base[f] + nl - KERN_BASE_OFFSET;
        self.exten_base[f] = self.kern_base[f] + KERN_BASE_OFFSET + nk;
        self.param_base[f] = self.exten_base[f] + ne;
        Ok((f, lf))
    }

    /// §594 Apply `s` scaling to design size `z` and store `font_dsize`/`font_size`.
    #[inline(always)]
    fn tfm_apply_scale(&mut self, f: i32, mut z: i32, u: i32, nom: i32, aire: i32, s: i32) -> i32 {
        self.font_dsize[f] = z;
        if s != -1000 {
            if s >= 0 {
                z = s;
            } else {
                self.save_arith_error = self.arith_error;
                let sw = z;
                z = self.xn_over_d(z, s.wrapping_neg(), 1000);
                if self.arith_error || z >= 0o1000000000 {
                    self.start_font_error_message(u, nom, aire, s);
                    self.print_s(b" scaled to 2048pt or higher");
                    self.help(&[b"I will ignore the scaling factor."]);
                    self.error();
                    z = sw;
                }
                self.arith_error = self.save_arith_error;
            }
        }
        self.font_size[f] = z;
        z
    }

    /// §599 Compute `(z', alpha, beta)` for box/kern/param scaling.
    #[inline(always)]
    fn tfm_alpha_beta(&mut self, mut z: i32) -> (i32, i32, i32) {
        let mut alpha = 16;
        if z >= 0o1000000000 { self.pdf_error(b"font", b"size is too large"); }
        while z >= 0o40000000 { z /= 2; alpha += alpha; }
        let beta = 256 / alpha;
        (z, alpha * z, beta)
    }

    /// §595-596 Validate one character info word already written to `font_info[k]`.
    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    fn tfm_check_char(&self, f: i32, k: i32, bc: i32, ec: i32, nw: i32, nh: i32, nd: i32, ni: i32, nl: i32, ne: i32, a: i32, b: i32, c: i32, mut d: i32) -> bool {
        if a >= nw || (b >> 4) >= nh || (b & 15) >= nd || (c >> 2) >= ni { return false; } match c & 3 {
            LIG_TAG => d < nl,
            EXT_TAG => d < ne,
            LIST_TAG => {
                if d < bc || d > ec { return false; } let cur = k + bc - self.fmem_ptr; while d < cur {
                    let qw = self.orig_char_info(f, d);
                    if self.char_tag(qw) != LIST_TAG { return true; }
                    d = self.rem_byte(qw);
                }
                d != cur
            }
            _ => true,
        }
    }

    #[inline(always)]
    fn tfm_char_ok(&self, f: i32, bc: i32, ec: i32, x: i32) -> bool { x >= bc && x <= ec && self.char_exists(self.orig_char_info(f, x)) }
    /// §600 Validate one lig/kern instruction at `k`.
    #[inline(always)]
    #[allow(clippy::too_many_arguments)]
    fn tfm_check_lig_kern(&self, f: i32, k: i32, lk_base: i32, bc: i32, ec: i32, nl: i32, nk: i32, bchar: &mut i32, a: i32, b: i32, c: i32, d: i32) -> bool {
        if a > 128 {
            if 256 * c + d >= nl { return false; } if a == 255 && k == lk_base { *bchar = b; } true } else {
            if b != *bchar && !self.tfm_char_ok(f, bc, ec, b) { return false; } if c < 128 {
                if !self.tfm_char_ok(f, bc, ec, d) { return false; } } else if 256 * (c - 128) + d >= nk { return false; }
            !(a < 128 && k - lk_base + a + 1 >= nl)
        }
    }

    #[inline(always)]
    fn tfm_zero_dims_ok(&self, f: i32) -> bool {
        self.font_info[self.width_base[f]].sc() == 0
            && self.font_info[self.height_base[f]].sc() == 0
            && self.font_info[self.depth_base[f]].sc() == 0
            && self.font_info[self.italic_base[f]].sc() == 0
    }

    /// §603 Final adjustments after loading TFM tables.
    fn finish_font_info(&mut self, f: i32, lf: i32, bc: i32, ec: i32, nl: i32, np: i32, bch_label: i32, bchar: i32, nom: i32, aire: i32) -> i32 {
        for k in np + 1..=7 { self.font_info[self.param_base[f] + k - 1].set_sc(0); }
        self.font_params[f] = np.max(7);
        self.hyphen_char[f] = self.default_hyphen_char();
        self.skew_char[f] = self.default_skew_char();
        self.bchar_label[f] = if bch_label < nl { bch_label + self.lig_kern_base[f] } else { NON_ADDRESS };
        self.font_bchar[f] = bchar;
        self.font_false_bchar[f] = if bchar <= ec && bchar >= bc && self.char_exists(self.orig_char_info(f, bchar)) { NON_CHAR } else { bchar };
        self.font_name[f] = nom;
        self.font_area[f] = aire;
        self.font_bc[f] = bc;
        self.font_ec[f] = ec;
        self.font_glue[f] = NULL;
        self.param_base[f] -= 1;
        self.fmem_ptr += lf;
        self.font_ptr = f;
        f
    }

    /// §586
    pub fn read_font_info(&mut self, u: i32, nom: i32, aire: i32, s: i32) -> i32 {
        let _p = crate::prof_scope!("TFM load");
        let mut g = NULL_FONT;
        let mut file_opened = false;
        let name_too_long = self.length(nom) > 255 || self.length(aire) > 255;
        'done: {
            'bad_tfm: {
                if name_too_long { break 'bad_tfm; }
                self.pack_file_name(nom, aire, S_EMPTY);
                if !self.b_open_in(TFM_FILE) { break 'bad_tfm; }
                file_opened = true;
                // Fast path: regular in-memory TFM with all `lf * 4` bytes present.
                let fast_data = match &mut self.host.files[TFM_FILE as usize] {
                    Slot::In(i)
                        if i.more.is_none()
                            && i.pos == 1
                            && i.data.len() >= 24
                            && i.data[0] <= 127
                            && i.data.len() >= (u16::from_be_bytes([i.data[0], i.data[1]]) as usize) * 4 =>
                    { Some(std::mem::take(&mut i.data)) }
                    _ => None,
                };
                let res = match fast_data {
                    Some(data) => self.read_font_info_fast(&data, u, nom, aire, s),
                    None => self.read_font_info_slow(u, nom, aire, s),
                };
                match res {
                    Ok(f) => { g = f; break 'done; }
                    Err(true) => break 'done,
                    Err(false) => break 'bad_tfm,
                }
            }
            // bad_tfm: §587
            self.start_font_error_message(u, nom, aire, s);
            self.print_s(if file_opened {
                b" not loadable: Bad metric (TFM) file"
            } else if name_too_long {
                b" not loadable: Metric (TFM) file name too long"
            } else {
                b" not loadable: Metric (TFM) file not found"
            });
            self.help(&[
                b"I wasn't able to read the size data for this font,",
                b"so I will ignore the font specification.",
                b"[Wizards can fix TFM files using TFtoPL/PLtoTF.]",
                b"You might try inserting a different font spec;",
                b"e.g., type `I\\font<same font id>=<substitute font name>'.",
            ]);
            self.error();
        }
        if file_opened { self.b_close(TFM_FILE); }
        g
    }

    /// §591-603 bulk slice parser for complete in-memory TFM files.
    fn read_font_info_fast(&mut self, data: &[u8], u: i32, nom: i32, aire: i32, s: i32) -> Result<i32, bool> {
        let mut fields = [0i32; 12];
        for (idx, chunk) in data[..24].chunks_exact(2).enumerate() {
            if chunk[0] > 127 { return Err(false); }
            fields[idx] = u16::from_be_bytes([chunk[0], chunk[1]]) as i32;
        }
        let [lf, lh, mut bc, mut ec, nw, nh, nd, ni, nl, nk, ne, np] = fields;
        if bc > ec + 1 || ec > 255 { return Err(false); }
        if bc > 255 { bc = 1; ec = 0; }
        if lf != 6 + lh + (ec - bc + 1) + nw + nh + nd + ni + nl + nk + ne + np || nw == 0 || nh == 0 || nd == 0 || ni == 0 { return Err(false); }
        let (f, lf_alloc) = self.tfm_setup_bases(lf, lh, bc, ec, nw, nh, nd, ni, nl, nk, ne, np, u, nom, aire, s)?;
        if lh < 2 || data[28] > 127 { return Err(false); }
        self.font_check[f] = FourQuarters { b0: data[24] as i32, b1: data[25] as i32, b2: data[26] as i32, b3: data[27] as i32 };
        let z = (((data[28] as i32) * 0o400 + data[29] as i32) * 0o400 + data[30] as i32) * 0o20 + (data[31] as i32) / 0o20;
        if z < UNITY { return Err(false); }
        let z = self.tfm_apply_scale(f, z, u, nom, aire, s);
        let mut off = (6 + lh as usize) * 4;
        // §595 Character data
        let char_bytes = ((self.width_base[f] - self.fmem_ptr) as usize) * 4;
        let mut k = self.fmem_ptr;
        for chunk in data[off..off + char_bytes].chunks_exact(4) {
            let (a, b, c, d) = (chunk[0] as i32, chunk[1] as i32, chunk[2] as i32, chunk[3] as i32);
            self.font_info[k].set_qqqq(FourQuarters { b0: a, b1: b, b2: c, b3: d });
            if !self.tfm_check_char(f, k, bc, ec, nw, nh, nd, ni, nl, ne, a, b, c, d) { return Err(false); }
            k += 1;
        }
        off += char_bytes;
        // §598-599 Box dimensions
        let (z, alpha, beta) = self.tfm_alpha_beta(z);
        let dim_bytes = ((self.lig_kern_base[f] - self.width_base[f]) as usize) * 4;
        if !Self::tfm_decode_scaled(&mut self.font_info, self.width_base[f], &data[off..off + dim_bytes], z, alpha, beta) || !self.tfm_zero_dims_ok(f) {
            return Err(false);
        }
        off += dim_bytes;
        // §600 Ligature/kern program
        let (mut bch_label, mut bchar) = (0o77777, 256);
        if nl > 0 {
            let lk_base = self.lig_kern_base[f];
            let lk_bytes = (nl as usize) * 4;
            let (mut a, mut c, mut d) = (0, 0, 0);
            let mut k = lk_base;
            for chunk in data[off..off + lk_bytes].chunks_exact(4) {
                let b = chunk[1] as i32;
                (a, c, d) = (chunk[0] as i32, chunk[2] as i32, chunk[3] as i32);
                self.font_info[k].set_qqqq(FourQuarters { b0: a, b1: b, b2: c, b3: d });
                if !self.tfm_check_lig_kern(f, k, lk_base, bc, ec, nl, nk, &mut bchar, a, b, c, d) { return Err(false); }
                k += 1;
            }
            if a == 255 { bch_label = 256 * c + d; }
            off += lk_bytes;
        }
        let kern_bytes = (nk as usize) * 4;
        if !Self::tfm_decode_scaled(&mut self.font_info, self.kern_base[f] + KERN_BASE_OFFSET, &data[off..off + kern_bytes], z, alpha, beta) {
            return Err(false);
        }
        off += kern_bytes;
        // §601 Extensible recipes
        let ext_bytes = (ne as usize) * 4;
        let mut k = self.exten_base[f];
        for chunk in data[off..off + ext_bytes].chunks_exact(4) {
            let (a, b, c, d) = (chunk[0] as i32, chunk[1] as i32, chunk[2] as i32, chunk[3] as i32);
            self.font_info[k].set_qqqq(FourQuarters { b0: a, b1: b, b2: c, b3: d });
            if (a != 0 && !self.tfm_char_ok(f, bc, ec, a))
                || (b != 0 && !self.tfm_char_ok(f, bc, ec, b))
                || (c != 0 && !self.tfm_char_ok(f, bc, ec, c))
                || !self.tfm_char_ok(f, bc, ec, d)
            { return Err(false); }
            k += 1;
        }
        off += ext_bytes;
        // §602 Font parameters
        if np > 0 {
            self.font_info[self.param_base[f]].set_sc(i32::from_be_bytes([data[off], data[off + 1], data[off + 2], data[off + 3]]) >> 4);
            off += 4;
            if np > 1 {
                let rest = ((np - 1) as usize) * 4;
                if !Self::tfm_decode_scaled(&mut self.font_info, self.param_base[f] + 1, &data[off..off + rest], z, alpha, beta) { return Err(false); }
                off += rest;
            }
        }
        self.tfm_temp = data[off - 1] as i32;
        Ok(self.finish_font_info(f, lf_alloc, bc, ec, nl, np, bch_label, bchar, nom, aire))
    }

    /// Cold byte-by-byte fallback for truncated, malformed-size, or streaming TFM files.
    #[cold]
    #[inline(never)]
    fn read_font_info_slow(&mut self, u: i32, nom: i32, aire: i32, s: i32) -> Result<i32, bool> {
        macro_rules! r16 { () => {{ let h = self.tfm_temp; if h > 127 { return Err(false); } self.fget(); h * 0o400 + self.tfm_temp }}; }
        let lf = r16!(); self.fget(); let mut lh = r16!(); self.fget(); let mut bc = r16!(); self.fget(); let mut ec = r16!();
        if bc > ec + 1 || ec > 255 { return Err(false); }
        if bc > 255 { bc = 1; ec = 0; }
        self.fget(); let nw = r16!(); self.fget(); let nh = r16!(); self.fget(); let nd = r16!(); self.fget(); let ni = r16!();
        self.fget(); let nl = r16!(); self.fget(); let nk = r16!(); self.fget(); let ne = r16!(); self.fget(); let np = r16!();
        if lf != 6 + lh + (ec - bc + 1) + nw + nh + nd + ni + nl + nk + ne + np || nw == 0 || nh == 0 || nd == 0 || ni == 0 { return Err(false); }
        let (f, lf_alloc) = self.tfm_setup_bases(lf, lh, bc, ec, nw, nh, nd, ni, nl, nk, ne, np, u, nom, aire, s)?;
        if lh < 2 { return Err(false); }
        self.font_check[f] = self.tfm_four_quarters();
        self.fget();
        let mut z = r16!(); self.fget(); z = z * 0o400 + self.tfm_temp; self.fget(); z = z * 0o20 + self.tfm_temp / 0o20;
        if z < UNITY { return Err(false); }
        while lh > 2 { self.fget(); self.fget(); self.fget(); self.fget(); lh -= 1; }
        let z = self.tfm_apply_scale(f, z, u, nom, aire, s);
        for k in self.fmem_ptr..self.width_base[f] {
            let qw = self.tfm_four_quarters();
            self.font_info[k].set_qqqq(qw);
            if !self.tfm_check_char(f, k, bc, ec, nw, nh, nd, ni, nl, ne, qw.b0, qw.b1, qw.b2, qw.b3) { return Err(false); }
        }
        let (z, alpha, beta) = self.tfm_alpha_beta(z);
        if !self.tfm_read_scaled_range(self.width_base[f], self.lig_kern_base[f], z, alpha, beta) || !self.tfm_zero_dims_ok(f) { return Err(false); }
        let (mut bch_label, mut bchar) = (0o77777, 256);
        if nl > 0 {
            let lk_base = self.lig_kern_base[f];
            let (mut a, mut c, mut d) = (0, 0, 0);
            for k in lk_base..self.kern_base[f] + KERN_BASE_OFFSET {
                let qw = self.tfm_four_quarters();
                self.font_info[k].set_qqqq(qw);
                let b; (a, b, c, d) = (qw.b0, qw.b1, qw.b2, qw.b3);
                if !self.tfm_check_lig_kern(f, k, lk_base, bc, ec, nl, nk, &mut bchar, a, b, c, d) { return Err(false); }
            }
            if a == 255 { bch_label = 256 * c + d; }
        }
        if !self.tfm_read_scaled_range(self.kern_base[f] + KERN_BASE_OFFSET, self.exten_base[f], z, alpha, beta) { return Err(false); }
        for k in self.exten_base[f]..self.param_base[f] {
            let qw = self.tfm_four_quarters();
            self.font_info[k].set_qqqq(qw);
            let (a, b, c, d) = (qw.b0, qw.b1, qw.b2, qw.b3);
            if (a != 0 && !self.tfm_char_ok(f, bc, ec, a))
                || (b != 0 && !self.tfm_char_ok(f, bc, ec, b))
                || (c != 0 && !self.tfm_char_ok(f, bc, ec, c))
                || !self.tfm_char_ok(f, bc, ec, d)
            { return Err(false); }
        }
        for k in 1..=np {
            if k == 1 {
                self.fget();
                let mut sw = self.tfm_temp;
                if sw > 127 { sw -= 256; }
                self.fget(); sw = sw * 0o400 + self.tfm_temp;
                self.fget(); sw = sw * 0o400 + self.tfm_temp;
                self.fget();
                self.font_info[self.param_base[f]].set_sc(sw * 0o20 + self.tfm_temp / 0o20);
            } else {
                let Some(sw) = self.tfm_scaled(z, alpha, beta) else { return Err(false) };
                self.font_info[self.param_base[f] + k - 1].set_sc(sw);
            }
        }
        if self.tfm_temp < 0 { return Err(false); }
        Ok(self.finish_font_info(f, lf_alloc, bc, ec, nl, np, bch_label, bchar, nom, aire))
    }

    /// §597
    pub fn store_scaled_f(&mut self, mut sq: i32, z: i32) -> i32 {
        let (z, alpha, beta) = self.tfm_alpha_beta(z);
        let (a, b, c, d);
        if sq >= 0 {
            d = sq % 256; sq /= 256; c = sq % 256; sq /= 256; b = sq % 256; sq /= 256; a = sq % 256;
        } else { sq = (sq + 1073741824) + 1073741824; d = sq % 256; sq /= 256; c = sq % 256; sq /= 256; b = sq % 256; sq /= 256; a = (sq + 128) % 256; }
        let sw = (((d * z) / 0o400 + c * z) / 0o400 + b * z) / beta;
        if a == 0 { sw } else if a == 255 { sw - alpha } else { self.pdf_error(b"store_scaled_f", b"vf scaling") }
    }

    /// §604
    pub fn test_no_ligatures(&mut self, f: i32) -> i32 {
        for c in self.font_bc[f]..=self.font_ec[f] {
            let qw = self.orig_char_info(f, c);
            if self.char_exists(qw) && odd(self.char_tag(qw)) { return 0; }
        }
        1
    }

    /// §604
    pub fn get_tag_code(&mut self, f: i32, c: i32) -> i32 {
        if !self.is_valid_char(f, c) { return -1; } match self.char_tag(self.orig_char_info(f, c)) {
            LIG_TAG => 1,
            LIST_TAG => 2,
            EXT_TAG => 4,
            _ => 0,
        }
    }

    /// §604
    pub fn scan_font_ident(&mut self) {
        loop {
            self.get_x_token();
            if self.cur_cmd != SPACER { break; } } self.cur_val = if matches!(self.cur_cmd, DEF_FONT | LETTERSPACE_FONT | PDF_COPY_FONT) {
            if self.v_image.cm.rec != 0 { self.case_memo_read(crate::case_memo::RD_EQTB, CUR_FONT_LOC); }
            self.cur_font()
        } else if self.cur_cmd == SET_FONT {
            self.cur_chr
        } else if self.cur_cmd == DEF_FAMILY {
            let m = self.cur_chr;
            self.scan_four_bit_int();
            if self.v_image.cm.rec != 0 { self.case_memo_read(crate::case_memo::RD_EQTB, m + self.cur_val); } self.equiv(m + self.cur_val) } else {
            self.print_err_s(b"Missing font identifier");
            self.help(&[b"I was looking for a control sequence whose", b"current meaning has been defined by \\font."]);
            self.back_error();
            NULL_FONT
        };
    }

    /// §605 Sets `cur_val` to a `font_info` location.
    pub fn find_font_dimen(&mut self, writing: bool) {
        self.scan_int();
        let n = self.cur_val;
        self.scan_font_ident();
        let f = self.cur_val;
        if n <= 0 {
            self.cur_val = self.fmem_ptr;
        } else {
            if writing && n <= SPACE_SHRINK_CODE && n >= SPACE_CODE && self.font_glue[f] != NULL {
                self.delete_glue_ref(self.font_glue[f]);
                self.font_glue[f] = NULL;
            }
            if n > self.font_params[f] {
                if f < self.font_ptr {
                    self.cur_val = self.fmem_ptr;
                } else {
                    loop {
                        if self.fmem_ptr == self.font_mem_size { self.overflow(b"font memory", self.font_mem_size); }
                        self.font_info[self.fmem_ptr].set_sc(0);
                        self.fmem_ptr += 1;
                        self.font_params[f] += 1;
                        if n == self.font_params[f] { break; } } self.cur_val = self.fmem_ptr - 1; } } else { self.cur_val = n + self.param_base[f]; }
        }
        if self.cur_val == self.fmem_ptr {
            self.print_err_s(b"Font ");
            self.print_esc(self.font_id_text(f));
            self.print_s(b" has only ");
            self.print_int(self.font_params[f]);
            self.print_s(b" fontdimen parameters");
            self.help(&[b"To increase the number of font parameters, you must", b"use \\fontdimen immediately after the \\font is loaded."]);
            self.error();
        }
    }

    /// §608
    #[cold]
    pub fn char_warning(&mut self, f: i32, c: i32) {
        let tlc = self.tracing_lost_chars();
        if tlc <= 0 { return; } let old_setting = self.tracing_online(); if self.eTeX_ex() && tlc > 1 { self.set_tracing_online(1); } if tlc > 2 {
            self.print_err_s(b"Missing character: There is no ");
        } else { self.begin_diagnostic(); self.print_nl_s(b"Missing character: There is no "); }
        self.print(c);
        if tlc > 2 { self.print_s(b" ("); self.print_hex(c); self.print(b')' as i32); }
        self.print_s(b" in font ");
        self.slow_print(self.font_name[f]);
        if tlc < 3 { self.print_char(b'!' as i32); }
        self.set_tracing_online(old_setting);
        if tlc > 2 { self.help(&[]); self.error(); } else { self.end_diagnostic(false); }
    }

    /// §609
    pub fn new_character(&mut self, f: i32, c: i32) -> i32 {
        if self.font_bc[f] <= c && self.font_ec[f] >= c && self.char_exists(self.orig_char_info(f, c)) {
            let p = self.get_avail();
            self.set_font(p, f);
            self.set_character(p, c);
            return p;
        }
        self.char_warning(f, c);
        NULL
    }
}
