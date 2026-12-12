//! §672-693 Parts 32a-c: pdfTeX basic, output subroutines, page description.
//!
//! Stream bytes are held in [`HVars::held`] between `pdf_begin_stream` and `write_stream_length` so `/Length` can be
//! patched without seeking. Compressed streams wait in [`HVars::zip_in`] and are deflated in one call, or offloaded to
//! [`DeflatePool`] workers once `WORKERS_AFTER` bytes have been compressed and settled by `pdfout_settle` before xref.
#![forbid(unsafe_code)]
#![deny(unreachable_patterns, unused_variables)]
#![allow(non_snake_case, unused_mut, unused_imports)]

use crate::access::*;
use crate::consts::*;
use crate::host::*;
use crate::platform;
use crate::raw::*;
use crate::state::*;
use rstex_pdfio::{DeflatePool, Deflater, Stream, deflate_small, level_for, stored, write_int};

const WORKERS_AFTER: u64 = 1 << 17;
const MAX_WORKERS: usize = 3;
const TEN_POW: [u64; 10] = [1, 10, 100, 1_000, 10_000, 100_000, 1_000_000, 10_000_000, 100_000_000, 1_000_000_000];
const DIV_CACHE_SIZE: usize = 16;
const SYNCTEX_WEIGHT: u64 = 8;
pub(crate) const ADV_MEMO_SIZE: usize = 1 << 11;
const TF_MEMO_SIZE: usize = 1 << 5;
const _: () = assert!(TF_MEMO_SIZE.is_power_of_two() && 2 <= TF_MEMO_SIZE && TF_MEMO_SIZE <= 32);
const REAL_MAX: usize = 12;
const TF_MAX: usize = 1 + REAL_MAX + 3;

static DIGIT_PAIRS: [u8; 200] = {
    let (mut t, mut i) = ([0u8; 200], 0);
    while i < 100 {
        t[2 * i] = b'0' + (i / 10) as u8;
        t[2 * i + 1] = b'0' + (i % 10) as u8;
        i += 1;
    }
    t
};

#[inline(always)]
fn pdfout_digits(u: u64) -> usize {
    if u < 10 { 1 } else if u < 100 { 2 } else if u < 1000 { 3 } else if u < 10000 { 4 } else {
        let (mut k, mut t) = (5, 100_000u64);
        while k < 20 && u >= t { k += 1; t = t.wrapping_mul(10); }
        k
    }
}

#[inline(always)]
fn pdfout_put_digits(out: &mut [u8], mut u: u64) {
    let mut j = out.len();
    while j >= 2 {
        let r = 2 * (u % 100) as usize;
        u /= 100;
        j -= 2;
        out[j..j + 2].copy_from_slice(&DIGIT_PAIRS[r..r + 2]);
    }
    if j == 1 { out[0] = b'0' + u as u8; }
}

/// Writes decimal digits of `u` (`u < 100_000`) into `out` and returns byte count (1..=5).
#[inline(always)]
pub(crate) fn pdfout_write_u32_5(out: &mut [u8], u: u32) -> usize {
    if u < 10 {
        out[0] = b'0' + u as u8;
        1
    } else if u < 100 {
        let r = 2 * u as usize;
        out[0] = DIGIT_PAIRS[r];
        out[1] = DIGIT_PAIRS[r + 1];
        2
    } else if u < 1000 {
        let hi = (u / 100) as usize;
        let lo = 2 * (u as usize - hi * 100);
        out[0] = b'0' + hi as u8;
        out[1] = DIGIT_PAIRS[lo];
        out[2] = DIGIT_PAIRS[lo + 1];
        3
    } else if u < 10_000 {
        let (hi, lo) = (2 * (u / 100) as usize, 2 * (u % 100) as usize);
        out[0] = DIGIT_PAIRS[hi];
        out[1] = DIGIT_PAIRS[hi + 1];
        out[2] = DIGIT_PAIRS[lo];
        out[3] = DIGIT_PAIRS[lo + 1];
        4
    } else {
        let top = (u / 10_000) as usize;
        let rem = u - (top as u32) * 10_000;
        let (hi, lo) = (2 * (rem / 100) as usize, 2 * (rem % 100) as usize);
        out[0] = b'0' + top as u8;
        out[1] = DIGIT_PAIRS[hi];
        out[2] = DIGIT_PAIRS[hi + 1];
        out[3] = DIGIT_PAIRS[lo];
        out[4] = DIGIT_PAIRS[lo + 1];
        5
    }
}

/// Exact reciprocal multiplier for `p / m` (`0 <= p < 2^61`, `1 <= m < 2^28`).
#[derive(Clone, Copy, Default)]
struct DivMagic { m: i32, shift: u32, magic: u64 }

#[cold]
#[inline(never)]
fn compute_div_magic(m: i32) -> DivMagic {
    let shift = 62 + u32::BITS - (m as u32).leading_zeros();
    let magic = (((1u128 << shift) + (m as u128) - 1) / (m as u128)) as u64;
    DivMagic { m, shift, magic }
}

/// `r / ten_pow[dd]` with constant divisors for hot `dd` values.
#[inline(always)]
fn div_ten_pow(r: i32, dd: i32, ten_pow: &A<i32, 10>) -> i32 {
    match dd {
        0 => r,
        3 => r / 1_000,
        4 => r / 10_000,
        5 => r / 100_000,
        6 => r / 1_000_000,
        1 => r / 10,
        2 => r / 100,
        _ => r / ten_pow[dd],
    }
}

fn grow_cap(cur: i32, need: i32, sup: i32) -> i32 {
    let a = (0.2 * cur as f64) as i32;
    if need > cur + a { need } else if cur < sup - a { cur + a } else { sup }
}

#[derive(Clone, Copy, Default)]
struct TfMemo { font_size: i32, scaled_out: i32, len: u8, bytes: [u8; TF_MAX] }

crate::pod_struct! {
    /// POD state private to this module.
    pub struct Vars {
        /// Cached `adv_char_width` results: key `pdf_cur_Tm_a<<32 | (f+1)<<8 | c`, value `s<<32 | s_out`.
        pub adv_memo: A<u64, { 2 * ADV_MEMO_SIZE }>,
        /// Virtual font whose packet is being typeset, or 0.
        pub packet_font: i32,
    }
}

/// Non-POD state private to this module (in `self.host`).
#[derive(Default)]
pub struct HVars {
    holding: bool,
    held: Vec<u8>,
    held_start: i64,
    zip_in: Vec<u8>,
    deflater: Option<Deflater>,
    fontfile_stream: bool,
    small_files: bool,
    zip_total: u64,
    pool: Option<DeflatePool>,
    workers_asked: Option<Option<usize>>,
    serial_only: bool,
    with_workers: bool,
    pending: Vec<PendingStream>,
    worker_entry: Option<usize>,
    precompressed: Option<std::sync::Arc<crate::spec::StreamCell>>,
    tf_memo: [TfMemo; TF_MEMO_SIZE],
    div_cache: [DivMagic; DIV_CACHE_SIZE],
    pub(crate) pack: crate::pack::HVars,
}

struct PendingStream { length_field: i64, at: i64, place: usize, entry: Option<usize> }

impl Tex {
    pub(crate) fn pdfout_in_stream(&self) -> bool { self.host.hv.pdfout.holding }

    /// §673
    pub fn get_pdf_compress_level(&mut self) -> i32 { self.pdf_compress_level() }
    pub fn get_pdf_suppress_warning_page_group(&mut self) -> i32 { self.pdf_suppress_warning_page_group() }
    pub fn get_pdf_suppress_ptex_info(&mut self) -> i32 { self.pdf_suppress_ptex_info() }
    pub fn get_ptex_use_underscore(&mut self) -> bool { self.pdf_ptex_use_underscore() > 0 || self.pdf_major_version() >= 2 }
    pub fn get_x_height(&mut self, f: i32) -> i32 { self.x_height(f) }
    pub fn get_quad(&mut self, f: i32) -> i32 { self.quad(f) }
    pub fn get_slant(&mut self, f: i32) -> i32 { self.slant(f) }

    pub fn get_charwidth(&mut self, f: i32, c: i32) -> i32 {
        if self.is_valid_char(f, c) { self.char_width(f, self.orig_char_info(f, c)) } else { 0 }
    }
    pub fn get_charheight(&mut self, f: i32, c: i32) -> i32 {
        if self.is_valid_char(f, c) { self.char_height(f, self.height_depth(self.orig_char_info(f, c))) } else { 0 }
    }
    pub fn get_chardepth(&mut self, f: i32, c: i32) -> i32 {
        if self.is_valid_char(f, c) { self.char_depth(f, self.height_depth(self.orig_char_info(f, c))) } else { 0 }
    }

    /// §678
    pub fn pdf_get_mem(&mut self, s: i32) -> i32 {
        if s > SUP_PDF_MEM_SIZE - self.pdf_mem_ptr { self.overflow(b"PDF memory size (pdf_mem_size)", self.pdf_mem_size); }
        if self.pdf_mem_ptr + s > self.pdf_mem_size {
            self.pdf_mem_size = grow_cap(self.pdf_mem_size, self.pdf_mem_ptr + s, SUP_PDF_MEM_SIZE);
        }
        let result = self.pdf_mem_ptr;
        self.pdf_mem_ptr += s;
        result
    }

    /// §682
    pub fn fix_int(&mut self, val: i32, min: i32, max: i32) -> i32 { val.clamp(min, max) }

    /// §683
    pub fn check_pdfversion(&mut self) {
        if !self.pdf_version_written {
            self.pdf_version_written = true;
            if self.pdf_major_version() < 1 {
                self.print_err_s(b"pdfTeX error (invalid pdfmajorversion)");
                self.print_ln();
                self.help(&[b"The pdfmajorversion must be 1 or greater.", b"I changed this to 1."]);
                self.int_error(self.pdf_major_version());
                self.set_pdf_major_version(1);
            }
            if !(0..=9).contains(&self.pdf_minor_version()) {
                self.print_err_s(b"pdfTeX error (invalid pdfminorversion)");
                self.print_ln();
                self.help(&[b"The pdfminorversion must be between 0 and 9.", b"I changed this to 4."]);
                self.int_error(self.pdf_minor_version());
                self.set_pdf_minor_version(4);
            }
            self.fixed_pdf_major_version = self.pdf_major_version();
            self.fixed_pdf_minor_version = self.pdf_minor_version();
            self.fixed_gamma = self.fix_int(self.pdf_gamma(), 0, 1_000_000);
            self.fixed_image_gamma = self.fix_int(self.pdf_image_gamma(), 0, 1_000_000);
            self.fixed_image_hicolor = self.fix_int(self.pdf_image_hicolor(), 0, 1) != 0;
            self.fixed_image_apply_gamma = self.fix_int(self.pdf_image_apply_gamma(), 0, 1);
            self.fixed_pdf_objcompresslevel = self.fix_int(self.pdf_objcompresslevel(), 0, 3);
            self.fixed_pdf_draftmode = self.fix_int(self.pdf_draftmode(), 0, 1);
            self.fixed_inclusion_copy_font = self.fix_int(self.pdf_inclusion_copy_font(), 0, 1);
            if (self.fixed_pdf_major_version > 1 || self.fixed_pdf_minor_version >= 5) && self.fixed_pdf_objcompresslevel > 0 {
                self.pdf_os_enable = true;
            } else {
                if self.fixed_pdf_objcompresslevel > 0 {
                    self.pdf_warning(
                        b"Object streams",
                        b"\\pdfobjcompresslevel > 0 requires PDF-1.5 or greater. Object streams disabled now.",
                        true, true,
                    );
                    self.fixed_pdf_objcompresslevel = 0;
                }
                self.pdf_os_enable = false;
            }
            self.ensure_pdf_open();
            self.fix_pdfoutput();
            self.pdf_print_s(b"%PDF-");
            self.pdf_print_int(self.fixed_pdf_major_version);
            self.pdf_print(b'.' as i32);
            self.pdf_print_int_ln(self.fixed_pdf_minor_version);
            self.pdf_print(b'%' as i32);
            for b in [208, 212, 197, 216] { self.pdf_out(b); } // "PTEX" + 128
            self.pdf_print_nl();
        } else if self.fixed_pdf_minor_version != self.pdf_minor_version()
            || self.fixed_pdf_major_version != self.pdf_major_version()
        {
            self.pdf_error(b"setup", b"PDF version cannot be changed after data is written to the PDF file");
        }
    }

    /// §684
    pub fn ensure_pdf_open(&mut self) {
        if self.output_file_name != 0 { return; }
        if self.job_name == 0 { self.open_log_file(); }
        self.pack_job_name(S_DOT_PDF);
        if self.fixed_pdf_draftmode == 0 {
            while !self.b_open_out(PDF_FILE) { self.prompt_file_name(b"file name for output", S_DOT_PDF); }
        }
        self.output_file_name = self.b_make_name_string(PDF_FILE);
    }

    /// §685
    #[inline(never)]
    pub fn pdf_flush(&mut self) {
        if self.pdf_os_mode { return; }
        let saved_pdf_gone = self.pdf_gone;
        match self.zip_write_state {
            NO_ZIP if self.pdf_ptr > 0 => {
                if self.fixed_pdf_draftmode == 0 { self.write_pdf(0, self.pdf_ptr - 1); }
                self.pdf_gone += self.pdf_ptr as i64;
            }
            ZIP_WRITING if self.fixed_pdf_draftmode == 0 => self.write_zip(false),
            ZIP_FINISH => {
                if self.fixed_pdf_draftmode == 0 { self.write_zip(true); }
                self.zip_write_state = NO_ZIP;
            }
            _ => {}
        }
        self.pdf_ptr = 0;
        if saved_pdf_gone > self.pdf_gone {
            self.pdf_error(b"file size", b"File size exceeds architectural limits (pdf_gone wraps around)");
        }
    }

    /// §685
    pub fn pdf_begin_stream(&mut self) {
        if !self.host.hv.pdfout.holding {
            self.host.hv.pdfout.holding = true;
            self.host.hv.pdfout.held_start = self.pdf_gone;
        }
        self.pdf_print_ln_s(b"/Length           ");
        self.pdf_seek_write_length = true;
        self.pdf_stream_length_offset = self.pdf_offset() - 11;
        self.pdf_stream_length = 0;
        if self.pdf_compress_level() > 0 {
            self.pdf_print_ln_s(b"/Filter /FlateDecode");
            self.pdf_print_ln_s(b">>");
            self.pdf_print_ln_s(b"stream");
            self.pdf_flush();
            self.zip_write_state = ZIP_WRITING;
        } else {
            self.pdf_print_ln_s(b">>");
            self.pdf_print_ln_s(b"stream");
            self.pdf_save_offset = self.pdf_offset();
        }
    }

    /// §685
    pub fn pdf_end_stream(&mut self) {
        if self.zip_write_state == ZIP_WRITING {
            self.zip_write_state = ZIP_FINISH;
        } else {
            self.pdf_stream_length = self.pdf_offset() - self.pdf_save_offset;
        }
        self.pdf_flush();
        if self.pdf_seek_write_length { self.write_stream_length(self.pdf_stream_length, self.pdf_stream_length_offset); }
        self.pdf_seek_write_length = false;
        self.pdf_out(PDF_NEW_LINE_CHAR);
        self.pdf_print_ln_s(b"endstream");
        self.pdf_end_obj();
    }

    fn pdf_print_tag_msg(&mut self, t: &[u8], p: &[u8]) {
        if !t.is_empty() { self.print_s(b" ("); self.print_s(t); self.print_s(b")"); }
        self.print_s(b": ");
        self.print_s(p);
    }

    /// §686
    #[cold]
    pub fn pdf_error(&mut self, t: &[u8], p: &[u8]) -> ! {
        self.normalize_selector();
        self.print_err_s(b"pdfTeX error");
        self.pdf_print_tag_msg(t, p);
        self.succumb()
    }

    /// §686
    pub fn pdf_warning(&mut self, t: &[u8], p: &[u8], prepend_nl: bool, append_nl: bool) {
        if self.interaction == ERROR_STOP_MODE { self.wake_up_terminal(); }
        if prepend_nl { self.print_ln(); }
        self.print_s(b"pdfTeX warning");
        self.pdf_print_tag_msg(t, p);
        if append_nl { self.print_ln(); }
        if self.history == SPOTLESS { self.history = WARNING_ISSUED; }
    }

    /// §686
    #[inline(never)]
    pub fn pdf_os_get_os_buf(&mut self, s: i32) {
        if s > SUP_PDF_OS_BUF_SIZE - self.pdf_ptr { self.overflow(b"PDF object stream buffer", self.pdf_os_buf_size); }
        if self.pdf_ptr + s > self.pdf_os_buf_size {
            self.pdf_os_buf_size = grow_cap(self.pdf_os_buf_size, self.pdf_ptr + s, SUP_PDF_OS_BUF_SIZE);
            self.pdf_buf_is_os = true;
            self.pdf_buf_size = self.pdf_os_buf_size;
        }
    }

    /// §686
    pub fn remove_last_space(&mut self) {
        if self.pdf_ptr > 0 && self.pdfout_buf_at(self.pdf_ptr - 1) == 32 { self.pdf_ptr -= 1; }
    }

    /// §686
    pub fn pdf_print_octal(&mut self, mut n: i32) {
        let mut k = 0;
        loop {
            self.dig[k] = n % 8;
            n /= 8;
            k += 1;
            if n == 0 { break; }
        }
        if k == 1 { self.pdf_out(b'0' as i32); self.pdf_out(b'0' as i32); }
        if k == 2 { self.pdf_out(b'0' as i32); }
        while k > 0 { k -= 1; self.pdf_out(b'0' as i32 + self.dig[k]); }
    }

    /// §686
    #[inline]
    pub fn pdf_print_char(&mut self, f: i32, c: i32) {
        self.pdf_mark_char(f, c);
        if c <= 32 || c == 92 || c == 40 || c == 41 || c > 127 {
            if (0..=255).contains(&c) && self.pdf_ptr + 4 <= self.pdf_buf_size {
                let p = self.pdf_ptr as usize;
                let b = &mut self.pdf_buf_mut()[p..p + 4];
                b[0] = b'\\';
                b[1] = b'0' + ((c >> 6) & 7) as u8;
                b[2] = b'0' + ((c >> 3) & 7) as u8;
                b[3] = b'0' + (c & 7) as u8;
                self.pdf_ptr += 4;
            } else {
                self.pdf_out(92);
                self.pdf_print_octal(c);
            }
        } else {
            self.pdf_out(c);
        }
    }

    #[inline]
    fn pdf_copy_pool_range(&mut self, mut j: i32, e: i32) {
        if self.pdf_ptr + (e - j) <= self.pdf_buf_size {
            let (k, n) = (self.pdf_ptr, e - j);
            if self.pdf_buf_is_os {
                self.pdf_os_buf.range_mut(k, k + n).copy_from_slice(self.str_pool.range(j, e));
            } else {
                self.pdf_op_buf.range_mut(k, k + n).copy_from_slice(self.str_pool.range(j, e));
            }
            self.pdf_ptr = k + n;
        } else if !self.pdf_os_mode {
            while j < e {
                self.pdf_room(1);
                let k = self.pdf_ptr;
                let n = (e - j).min(self.pdf_buf_size - k);
                if self.pdf_buf_is_os {
                    self.pdf_os_buf.range_mut(k, k + n).copy_from_slice(self.str_pool.range(j, j + n));
                } else {
                    self.pdf_op_buf.range_mut(k, k + n).copy_from_slice(self.str_pool.range(j, j + n));
                }
                self.pdf_ptr = k + n;
                j += n;
            }
        } else {
            while j < e { self.pdf_out(self.str_pool.at(j)); j += 1; }
        }
    }

    /// §686
    #[inline]
    pub fn pdf_print(&mut self, s: i32) {
        self.pdf_copy_pool_range(self.str_start[s], self.str_start[s + 1]);
    }

    /// §686
    pub fn str_in_str(&mut self, s: i32, r: &[u8], i: i32) -> bool {
        if self.length(s) < i + r.len() as i32 { return false; }
        let mut j = i + self.str_start[s];
        let mut k = 0;
        while j < self.str_start[s + 1] && k < r.len() {
            if self.str_pool.at(j) != r[k] as i32 { return false; }
            j += 1;
            k += 1;
        }
        true
    }

    /// §686
    #[inline]
    pub fn pdf_print_int(&mut self, n: impl Into<i64>) { self.pdfout_print_int(n.into()); }

    fn pdfout_print_int(&mut self, n: i64) {
        let u = n.unsigned_abs();
        if u < 100_000 && self.pdf_ptr + 6 <= self.pdf_buf_size {
            let mut p = self.pdf_ptr as usize;
            let buf = self.pdf_buf_mut();
            if n < 0 { buf[p] = b'-'; p += 1; }
            p += pdfout_write_u32_5(&mut buf[p..], u as u32);
            self.pdf_ptr = p as i32;
            return;
        }
        if n < 0 { self.pdf_out(b'-' as i32); }
        let k = pdfout_digits(u);
        self.pdf_room(k as i32);
        let p = self.pdf_ptr as usize;
        pdfout_put_digits(&mut self.pdf_buf_mut()[p..p + k], u);
        self.pdf_ptr += k as i32;
    }

    /// §686
    pub fn tokens_to_string(&mut self, p: i32) -> i32 {
        if self.selector == NEW_STRING { self.pdf_error(b"tokens", b"tokens_to_string() called while selector = new_string"); }
        self.old_setting = self.selector;
        self.selector = NEW_STRING;
        self.show_token_list(p + 1, NULL, self.pool_size - self.pool_ptr);
        self.selector = self.old_setting;
        self.last_tokens_string = self.make_string();
        self.last_tokens_string
    }

    /// §689. `q` is `i64`, returning its low 32 bits as official pdfTeX wraps.
    #[inline]
    pub fn divide_scaled(&mut self, mut s: i32, mut m: i32, dd: i32) -> i32 {
        let mut sign = 1i64;
        if s < 0 { sign = -sign; s = s.wrapping_neg(); }
        if m < 0 { sign = -sign; m = m.wrapping_neg(); }
        if m == 0 {
            self.pdf_error(b"arithmetic", b"divided by zero");
        } else if m >= MAX_INTEGER / 10 {
            self.pdf_error(b"arithmetic", b"number too big");
        }
        if s >= 0 && m > 0 {
            let p = s as u64 * if (0..=9).contains(&dd) { TEN_POW[dd as usize] } else { self.ten_pow[dd] as u64 };
            let (q, mut r) = self.host.hv.pdfout.div_by_m(p, m);
            let mut q = q as i64;
            if 2 * r >= m { q += 1; r -= m; }
            let r_div = div_ten_pow(r, dd, &self.ten_pow);
            self.scaled_out = wrap32(sign * (s as i64 - r_div as i64));
            wrap32(sign * q)
        } else {
            self.divide_scaled_min(s, m, dd, sign)
        }
    }

    #[cold]
    #[inline(never)]
    fn divide_scaled_min(&mut self, s: i32, m: i32, dd: i32, sign: i64) -> i32 {
        let (mut q, mut r) = ((s / m) as i64, s % m);
        for _ in 1..=dd {
            q = 10 * q + (r.wrapping_mul(10) / m) as i64;
            r = r.wrapping_mul(10) % m;
        }
        if 2 * r >= m { q += 1; r -= m; }
        self.scaled_out = wrap32(sign * (s as i64 - (r / self.ten_pow[dd]) as i64));
        wrap32(sign * q)
    }

    /// §689
    #[inline]
    pub fn round_xn_over_d(&mut self, x: i32, n: i32, d: i32) -> i32 {
        let (p, dl) = ((x as i64).abs() * n as i64, d as i64);
        if dl > 0 && x != i32::MIN && p.abs() < dl << 30 {
            let mut u = p / dl;
            if 2 * (p % dl) >= dl { u += 1; }
            return if x >= 0 { u as i32 } else { -u as i32 };
        }
        self.pdfout_round_xn_over_d(x, n, d)
    }

    #[cold]
    #[inline(never)]
    fn pdfout_round_xn_over_d(&mut self, mut x: i32, n: i32, d: i32) -> i32 {
        let positive = if x >= 0 { true } else { x = x.wrapping_neg(); false };
        let (x, n, d) = (x as i64, n as i64, d as i64);
        let t = (x % 0o100000) * n;
        let mut u = (x / 0o100000) * n + (t / 0o100000);
        let mut v = (u % d) * 0o100000 + (t % 0o100000);
        if u / d >= 0o100000 { self.arith_error = true; } else { u = 0o100000 * (u / d) + (v / d); }
        v %= d;
        if 2 * v >= d { u += 1; }
        wrap32(if positive { u } else { -u })
    }

    /// §689
    pub fn is_bit_set(&mut self, n: i32, s: i32) -> bool {
        let mut m = 1i64;
        for _ in 1..s { m *= 2; }
        (n as i64 / m) % 2 != 0
    }

    /// §690
    pub fn adv_char_width(&mut self, f: i32, c: i32) {
        if self.isscalable(f) {
            let key = ((self.pdf_cur_Tm_a as u32 as u64) << 32) | ((f as u64 + 1) << 8) | c as u64;
            let slot = 2 * ((f.wrapping_mul(43) + c) as usize & (ADV_MEMO_SIZE - 1)) as i32;
            let (s, s_out) = if self.v_pdfout.adv_memo[slot] == key {
                let v = self.v_pdfout.adv_memo[slot + 1];
                ((v >> 32) as i32, v as i32)
            } else {
                let res = self.pdfout_adv_width(f, c);
                if !self.arith_error {
                    self.v_pdfout.adv_memo[slot] = key;
                    self.v_pdfout.adv_memo[slot + 1] = ((res.0 as u32 as u64) << 32) | res.1 as u32 as u64;
                }
                res
            };
            self.pdf_delta_h += s_out;
            self.adv_char_width_s = s;
            self.adv_char_width_s_out = s_out;
        } else {
            let w = self.char_width(f, self.char_info(f, c));
            let x = self.get_pk_char_width(f, w);
            self.pdf_delta_h += x;
        }
    }

    fn pdfout_adv_width(&mut self, f: i32, c: i32) -> (i32, i32) {
        let w = self.char_width(f, self.char_info(f, c));
        if self.pdf_cur_Tm_a == 0 {
            let s = self.divide_scaled(w, self.pdf_font_size[f], 4);
            (s, self.scaled_out)
        } else {
            let a = self.round_xn_over_d(w, 1000, 1000 + self.pdf_cur_Tm_a);
            let s = self.divide_scaled(a, self.pdf_font_size[f], 4);
            let b = self.round_xn_over_d(self.pdf_font_size[f], abs(s), 10000);
            let mut s_out = self.round_xn_over_d(b, 1000 + self.pdf_cur_Tm_a, 1000);
            if s < 0 { s_out = -s_out; }
            (s, s_out)
        }
    }

    /// §690
    pub fn pdf_print_real(&mut self, mut m: i32, mut d: i32) {
        if m != i32::MIN && (0..=9).contains(&d) && self.pdf_ptr + REAL_MAX as i32 <= self.pdf_buf_size {
            let a = m.unsigned_abs();
            let (ip, fr) = match d {
                4 => (a / 10_000, a % 10_000),
                3 => (a / 1_000, a % 1_000),
                2 => (a / 100, a % 100),
                0 => (a, 0),
                1 => (a / 10, a % 10),
                _ => { let t = TEN_POW[d as usize] as u32; (a / t, a % t) }
            };
            let mut p = self.pdf_ptr as usize;
            let buf = self.pdf_buf_mut();
            if m < 0 { buf[p] = b'-'; p += 1; }
            if ip < 100_000 {
                p += pdfout_write_u32_5(&mut buf[p..], ip);
            } else {
                let k = pdfout_digits(ip as u64);
                pdfout_put_digits(&mut buf[p..p + k], ip as u64);
                p += k;
            }
            if fr > 0 {
                buf[p] = b'.';
                p += 1;
                match d {
                    4 => {
                        let (hi, lo) = (2 * (fr / 100) as usize, 2 * (fr % 100) as usize);
                        buf[p] = DIGIT_PAIRS[hi]; buf[p + 1] = DIGIT_PAIRS[hi + 1];
                        buf[p + 2] = DIGIT_PAIRS[lo]; buf[p + 3] = DIGIT_PAIRS[lo + 1];
                        p += 4;
                    }
                    3 => {
                        let hi = (fr / 100) as usize;
                        let lo = 2 * (fr as usize - hi * 100);
                        buf[p] = b'0' + hi as u8;
                        buf[p + 1] = DIGIT_PAIRS[lo]; buf[p + 2] = DIGIT_PAIRS[lo + 1];
                        p += 3;
                    }
                    2 => {
                        let r = 2 * fr as usize;
                        buf[p] = DIGIT_PAIRS[r]; buf[p + 1] = DIGIT_PAIRS[r + 1];
                        p += 2;
                    }
                    1 => { buf[p] = b'0' + fr as u8; p += 1; }
                    _ => {
                        let fd = d as usize;
                        pdfout_put_digits(&mut buf[p..p + fd], fr as u64);
                        p += fd;
                    }
                }
                while buf[p - 1] == b'0' { p -= 1; }
            }
            self.pdf_ptr = p as i32;
            return;
        }
        if m < 0 { self.pdf_out(b'-' as i32); m = m.wrapping_neg(); }
        self.pdf_print_int(m / self.ten_pow[d]);
        m %= self.ten_pow[d];
        if m > 0 {
            self.pdf_out(b'.' as i32);
            d -= 1;
            while m < self.ten_pow[d] { self.pdf_out(b'0' as i32); d -= 1; }
            while m % 10 == 0 { m /= 10; }
            self.pdf_print_int(m);
        }
    }

    /// §690
    pub fn pdf_print_bp(&mut self, s: i32) {
        let m = self.divide_scaled(s, self.one_hundred_bp, self.fixed_decimal_digits + 2);
        self.pdf_print_real(m, self.fixed_decimal_digits);
    }

    /// §690
    pub fn pdf_print_mag_bp(&mut self, mut s: i32) {
        self.prepare_mag();
        if self.mag() != 1000 { s = self.round_xn_over_d(s, self.mag(), 1000); }
        self.pdf_print_bp(s);
    }

    fn pdf_emit_origin_cm(&mut self, h: i32, v: i32, update: bool) {
        if abs(h.wrapping_sub(self.pdf_origin_h)) >= self.min_bp_val || abs(v.wrapping_sub(self.pdf_origin_v)) >= self.min_bp_val {
            self.pdf_print_s(b"1 0 0 1 ");
            self.pdf_print_bp(h.wrapping_sub(self.pdf_origin_h));
            if update { self.pdf_origin_h = self.pdf_origin_h.wrapping_add(self.scaled_out); }
            self.pdf_out(b' ' as i32);
            self.pdf_print_bp(self.pdf_origin_v.wrapping_sub(v));
            if update { self.pdf_origin_v = self.pdf_origin_v.wrapping_sub(self.scaled_out); }
            self.pdf_print_ln_s(b" cm");
        }
    }

    /// §692
    pub fn pdf_set_origin(&mut self, h: i32, v: i32) {
        self.pdf_emit_origin_cm(h, v, true);
        self.pdf_h = self.pdf_origin_h;
        self.pdf_tj_start_h = self.pdf_h;
        self.pdf_v = self.pdf_origin_v;
    }

    /// §692
    pub fn pdf_set_origin_temp(&mut self, h: i32, v: i32) { self.pdf_emit_origin_cm(h, v, false); }

    /// §692
    pub fn pdf_end_string(&mut self) {
        if self.pdf_doing_string { self.pdf_print_s(b")]TJ"); self.pdf_doing_string = false; }
    }

    /// §692
    pub fn pdf_end_string_nl(&mut self) {
        if self.pdf_doing_string { self.pdf_print_ln_s(b")]TJ"); self.pdf_doing_string = false; }
    }

    /// §692
    pub fn get_font_auto_expand_ratio(&mut self, f: i32) -> i32 {
        if self.pdf_font_auto_expand[f] { self.pdf_font_expand_ratio[f] } else { 0 }
    }

    /// §692
    pub fn pdf_set_text_pos(&mut self, v: i32, v_out: i32, f: i32) {
        self.pdf_out(b' ' as i32);
        let pdf_new_Tm_a = self.get_font_auto_expand_ratio(f);
        if pdf_new_Tm_a != 0 || self.pdf_cur_Tm_a != 0 {
            self.pdf_print_real(1000 + pdf_new_Tm_a, 3);
            self.pdf_print_s(b" 0 0 1 ");
            self.pdf_print_bp(self.cur_h.wrapping_sub(self.pdf_origin_h));
            self.pdf_h = self.pdf_origin_h.wrapping_add(self.scaled_out);
            self.pdf_out(b' ' as i32);
            self.pdf_print_bp(self.pdf_origin_v.wrapping_sub(self.cur_v));
            self.pdf_v = self.pdf_origin_v.wrapping_sub(self.scaled_out);
            self.pdf_print_s(b" Tm");
            self.pdf_cur_Tm_a = pdf_new_Tm_a;
            self.pdfassert(self.pdf_cur_Tm_a > -1000);
        } else {
            self.pdf_print_bp(self.cur_h.wrapping_sub(self.pdf_tj_start_h));
            self.pdf_h = self.pdf_tj_start_h.wrapping_add(self.scaled_out);
            self.pdf_out(b' ' as i32);
            self.pdf_print_real(v, self.fixed_decimal_digits);
            self.pdf_v = self.pdf_v.wrapping_sub(v_out);
            self.pdf_print_s(b" Td");
        }
        self.pdf_tj_start_h = self.pdf_h;
        self.pdf_delta_h = 0;
    }

    /// §692
    pub fn pdf_use_font(&mut self, f: i32, fontnum: i32) {
        let _ = self.divide_scaled(self.font_size[f], self.one_hundred_bp, 6);
        self.pdf_font_size[f] = self.scaled_out;
        self.font_used[f] = true;
        self.pdfassert(fontnum > 0 || (fontnum < 0 && self.pdf_font_num[-fontnum] > 0));
        self.pdf_font_num[f] = fontnum;
        if self.pdf_move_chars() > 0 {
            self.pdf_warning(b"", b"Primitive \\pdfmovechars is obsolete.", true, true);
            self.set_pdf_move_chars(0);
        }
    }

    /// §693
    pub fn pdf_init_font(&mut self, f: i32) {
        self.pdfassert(!self.font_used[f]);
        if self.pdf_font_auto_expand[f] && self.pdf_font_blink[f] != NULL_FONT {
            let b = self.pdf_font_blink[f];
            if !self.isscalable(b) { self.pdf_error(b"font expansion", b"auto expansion is only possible with scalable fonts"); }
            if !self.font_used[b] { self.pdf_init_font(b); }
            self.pdf_font_map[f] = self.pdf_font_map[b];
        }
        if self.isscalable(f) {
            let mut i = self.head_tab[OBJ_TYPE_FONT];
            while i != 0 {
                let k = self.obj_info(i);
                if self.isscalable(k)
                    && self.pdf_font_map[k] == self.pdf_font_map[f]
                    && (self.str_eq_str(self.font_name[k], self.font_name[f])
                        || (self.pdf_font_auto_expand[f]
                            && self.pdf_font_blink[f] != NULL_FONT
                            && self.str_eq_str(self.font_name[k], self.font_name[self.pdf_font_blink[f]])))
                {
                    self.pdfassert(self.pdf_font_num[k] != 0);
                    self.pdf_use_font(f, if self.pdf_font_num[k] < 0 { self.pdf_font_num[k] } else { -k });
                    return;
                }
                i = self.obj_link(i);
            }
        }
        self.pdf_create_obj(OBJ_TYPE_FONT, f);
        self.pdf_font_has_space_char[f] = self.hasspacechar(f) && self.char_width(f, self.char_info(f, 32)) > self.one_bp;
        self.pdf_use_font(f, self.obj_ptr);
    }

    /// §693
    pub fn pdf_init_font_cur_val(&mut self) { self.pdf_init_font(self.cur_val); }

    /// §693
    pub fn pdf_set_font(&mut self, f: i32) {
        self.pdf_f = f;
        if !self.font_used[f] { self.pdf_init_font(f); }
        self.set_ff(f);
        let k = self.ff;
        if k != self.pdf_last_f {
            let mut p = self.pdf_font_list;
            'found: {
                while p != NULL {
                    self.set_ff(self.info(p));
                    if self.ff == k { break 'found; }
                    p = self.link(p);
                }
                self.pdf_font_list = self.append_ptr(self.pdf_font_list, f);
            }
        }
        if k == self.pdf_last_f && self.font_size[f] == self.pdf_last_fs { return; }
        self.pdf_print_s(b"/F");
        self.pdf_print_int(k);
        self.pdf_print_resname_prefix();
        self.pdfout_print_size_tf(self.font_size[f]);
        self.pdf_last_f = k;
        self.pdf_last_fs = self.font_size[f];
    }

    #[inline]
    fn pdfout_print_size_tf(&mut self, fs: i32) {
        let slot = ((fs as u32).wrapping_mul(0x9E37_79B1) >> (32 - TF_MEMO_SIZE.trailing_zeros())) as usize;
        let room = self.pdf_ptr + TF_MAX as i32 <= self.pdf_buf_size;
        let e = self.host.hv.pdfout.tf_memo[slot];
        if room && e.len != 0 && e.font_size == fs {
            let (p, n) = (self.pdf_ptr as usize, e.len as usize);
            self.pdf_buf_mut()[p..p + n].copy_from_slice(&e.bytes[..n]);
            self.pdf_ptr += n as i32;
            self.scaled_out = e.scaled_out;
            return;
        }
        let p0 = self.pdf_ptr;
        self.pdf_out(b' ' as i32);
        let m = self.divide_scaled(fs, self.one_hundred_bp, 6);
        let scaled_out = self.scaled_out;
        self.pdf_print_real(m, 4);
        self.pdf_print_s(b" Tf");
        if room {
            let (p0, p1) = (p0 as usize, self.pdf_ptr as usize);
            let mut bytes = [0; TF_MAX];
            bytes[..p1 - p0].copy_from_slice(&self.pdf_buf_mut()[p0..p1]);
            self.host.hv.pdfout.tf_memo[slot] = TfMemo { font_size: fs, scaled_out, len: (p1 - p0) as u8, bytes };
        }
    }

    /// §693
    pub fn pdf_begin_text(&mut self) {
        self.pdf_set_origin(0, self.cur_page_height);
        self.pdf_print_ln_s(b"BT");
        self.pdf_doing_text = true;
        self.pdf_f = NULL_FONT;
        self.pdf_last_f = NULL_FONT;
        self.pdf_last_fs = 0;
        self.pdf_doing_string = false;
        self.pdf_cur_Tm_a = 0;
    }

    /// §693
    pub fn pdf_read_dummy_font(&mut self) {
        if self.pdf_dummy_font == NULL_FONT {
            self.pdf_dummy_font = self.read_font_info(NULL_CS, self.pdf_space_font_name, S_EMPTY, -1000);
            self.pdfmaplinesp();
            self.pdf_mark_char(self.pdf_dummy_font, 32);
        }
    }

    /// §693
    pub fn pdf_insert_interword_space(&mut self) {
        self.pdf_read_dummy_font();
        self.pdf_set_font(self.pdf_dummy_font);
        self.pdf_print_s(b"( )Tj");
    }

    /// §693
    pub fn pdf_begin_string(&mut self, f: i32) {
        if self.pdf_doing_string
            && self.pdf_doing_text
            && f == self.pdf_f
            && !self.gen_faked_interword_space
            && abs(self.cur_v.wrapping_sub(self.pdf_v)) < self.min_bp_val
            && self.get_font_auto_expand_ratio(f) == self.pdf_cur_Tm_a
        {
            let dx = self.cur_h.wrapping_sub(self.pdf_tj_start_h.wrapping_add(self.pdf_delta_h));
            let (x, m, t) = ((dx as i64).abs(), self.pdf_font_size[f], (1000 + self.pdf_cur_Tm_a) as i64);
            let small = if self.pdf_cur_Tm_a == 0 { 2000 * x < m as i64 } else { t > 0 && 2000 * (x * 1000 + t) < m as i64 * t };
            if small && m < MAX_INTEGER / 10 { self.scaled_out = 0; return; }
            if self.pdf_cur_Tm_a == 0 && m > 0 && m < MAX_INTEGER / 10 && dx != i32::MIN {
                let s = self.divide_scaled(dx, m, 3);
                if s > -0o100000 && s < 0o100000 {
                    if s != 0 {
                        if self.pdf_ptr + 8 <= self.pdf_buf_size {
                            let mut p = self.pdf_ptr as usize;
                            let buf = self.pdf_buf_mut();
                            buf[p] = b')'; p += 1;
                            if s > 0 { buf[p] = b'-'; p += 1; }
                            p += pdfout_write_u32_5(&mut buf[p..], s.unsigned_abs());
                            buf[p] = b'(';
                            self.pdf_ptr = (p + 1) as i32;
                        } else {
                            self.pdf_out(b')' as i32);
                            self.pdf_print_int((s as i64).wrapping_neg());
                            self.pdf_out(b'(' as i32);
                        }
                        self.pdf_delta_h = self.pdf_delta_h.wrapping_add(self.scaled_out);
                    }
                    return;
                }
            }
        }
        // Preserve oracle's unset `s_out` value when pdf_cur_Tm_a != 0 and abs(s) >= 0o100000.
        let mut s_out: i64 = match self.v_pdfout.packet_font { 0 => 1 << 46, vf_f => 8 * vf_f as i64 };
        let mut s;
        let (mut must_end_string, mut must_insert_space, mut must_set_text_pos) = (false, false, false);

        if !self.pdf_doing_text { self.pdf_begin_text(); must_set_text_pos = true; }
        if (!self.gen_faked_interword_space && self.pdf_f != f)
            || (self.gen_faked_interword_space && !(self.font_used[f] && self.font_used[self.pdf_f]))
        {
            self.pdf_end_string();
            self.pdf_set_font(f);
        }
        let dx = self.cur_h.wrapping_sub(self.pdf_tj_start_h.wrapping_add(self.pdf_delta_h));
        if self.pdf_cur_Tm_a == 0 {
            s = self.divide_scaled(dx, self.pdf_font_size[f], 3);
            s_out = self.scaled_out as i64;
        } else {
            let a = self.round_xn_over_d(dx, 1000, 1000 + self.pdf_cur_Tm_a);
            s = self.divide_scaled(a, self.pdf_font_size[f], 3);
            if abs(s) < 0o100000 {
                let b = self.round_xn_over_d(self.pdf_font_size[f], abs(s), 1000);
                s_out = self.round_xn_over_d(b, 1000 + self.pdf_cur_Tm_a, 1000) as i64;
                if s < 0 { s_out = -s_out; }
            }
        }
        let (v, v_out) = if abs(self.cur_v.wrapping_sub(self.pdf_v)) >= self.min_bp_val {
            (self.divide_scaled(self.pdf_v.wrapping_sub(self.cur_v), self.one_hundred_bp, self.fixed_decimal_digits + 2), self.scaled_out)
        } else {
            (0, 0)
        };
        if !must_set_text_pos {
            must_set_text_pos = v != 0
                || abs(s) >= 0o100000
                || self.get_font_auto_expand_ratio(f) != self.pdf_cur_Tm_a
                || self.get_font_auto_expand_ratio(f) != self.get_font_auto_expand_ratio(self.pdf_f);
        }
        if must_set_text_pos { must_end_string = true; }
        if self.gen_faked_interword_space
            && self.space(f) > self.one_bp
            && s_out > self.space(f) as i64 - self.space_shrink(f) as i64 - (self.one_bp / 10) as i64
            && v == 0
        {
            must_insert_space = true;
        }
        if must_insert_space {
            if self.pdf_font_has_space_char[f] && self.pdf_doing_string {
                self.pdf_out(b' ' as i32);
                self.adv_char_width(f, 32);
                s -= round(self.adv_char_width_s as f64 / 10.0);
                s_out -= self.adv_char_width_s_out as i64;
                self.pdf_mark_char(f, 32);
            } else {
                must_end_string = true;
            }
        }
        if must_end_string {
            self.pdf_end_string();
            if must_insert_space && !self.pdf_font_has_space_char[f] { self.pdf_insert_interword_space(); }
            self.pdf_set_font(f);
            self.pdf_set_text_pos(v, v_out, f);
            s = 0;
        }
        if self.gen_faked_interword_space && self.pdf_f != f {
            self.pdf_end_string();
            self.pdf_set_font(f);
        }
        if !self.pdf_doing_string {
            self.pdf_print_s(b" [");
            if s == 0 { self.pdf_out(b'(' as i32); }
        }
        if s != 0 {
            if self.pdf_doing_string { self.pdf_out(b')' as i32); }
            self.pdf_print_int((s as i64).wrapping_neg());
            self.pdf_out(b'(' as i32);
            self.pdf_delta_h = self.pdf_delta_h.wrapping_add(s_out as i32);
        }
        self.pdf_doing_string = true;
    }

    /// §693
    pub fn pdf_insert_fake_space(&mut self) {
        let s = self.gen_faked_interword_space;
        self.gen_faked_interword_space = false;
        self.pdf_read_dummy_font();
        self.pdf_begin_string(self.pdf_dummy_font);
        self.pdf_print(b' ' as i32);
        self.adv_char_width(self.pdf_dummy_font, 32);
        self.pdf_end_string_nl();
        self.gen_faked_interword_space = s;
    }

    /// §693
    pub fn pdf_end_text(&mut self) {
        if self.pdf_doing_text {
            self.pdf_end_string_nl();
            self.pdf_print_ln_s(b"ET");
            self.pdf_doing_text = false;
        }
    }

    /// §693
    pub fn pdf_set_rule(&mut self, x: i32, y: i32, w: i32, h: i32) {
        self.pdf_end_text();
        self.pdf_print_ln_s(b"q");
        if h <= self.one_bp {
            self.pdf_set_origin_temp(x, c_int(y as f64 - (h as f64 + 1.0) / 2.0));
            self.pdf_print_s(b"[]0 d 0 J ");
            self.pdf_print_bp(h);
            self.pdf_print_s(b" w 0 0 m ");
            self.pdf_print_bp(w);
            self.pdf_print_ln_s(b" 0 l S");
        } else if w <= self.one_bp {
            self.pdf_set_origin_temp(c_int(x as f64 + (w as f64 + 1.0) / 2.0), y);
            self.pdf_print_s(b"[]0 d 0 J ");
            self.pdf_print_bp(w);
            self.pdf_print_s(b" w 0 0 m 0 ");
            self.pdf_print_bp(h);
            self.pdf_print_ln_s(b" l S");
        } else {
            self.pdf_set_origin_temp(x, y);
            self.pdf_print_s(b"0 0 ");
            self.pdf_print_bp(w);
            self.pdf_out(b' ' as i32);
            self.pdf_print_bp(h);
            self.pdf_print_ln_s(b" re f");
        }
        self.pdf_print_ln_s(b"Q");
    }

    /// §693
    pub fn pdf_rectangle(&mut self, left: i32, top: i32, right: i32, bottom: i32) {
        self.prepare_mag();
        self.pdf_print_s(b"/Rect [");
        self.pdf_print_mag_bp(self.pdf_x(left));
        self.pdf_out(b' ' as i32);
        self.pdf_print_mag_bp(self.pdf_y(bottom));
        self.pdf_out(b' ' as i32);
        self.pdf_print_mag_bp(self.pdf_x(right));
        self.pdf_out(b' ' as i32);
        self.pdf_print_mag_bp(self.pdf_y(top));
        self.pdf_print_ln_s(b"]");
    }

    /// §693
    pub fn slow_print_substr(&mut self, s: i32, max_len: i32) {
        let mut j = self.str_start[s + 1];
        if s >= self.str_ptr || s < 256 {
            self.print(s);
        } else {
            j = self.str_start[s];
            while j < self.str_start[s + 1] && j <= self.str_start[s] + max_len {
                self.print(self.str_pool.at(j));
                j += 1;
            }
        }
        if j < self.str_start[s + 1] { self.print_s(b"..."); }
    }

    /// §693
    pub fn literal(&mut self, s: i32, mut literal_mode: i32, warn: bool) {
        let mut j = self.str_start[s];
        if literal_mode == SCAN_SPECIAL {
            if !(self.str_in_str(s, b"PDF:", 0) || self.str_in_str(s, b"pdf:", 0)) {
                if warn && !(self.str_in_str(s, b"SRC:", 0) || self.str_in_str(s, b"src:", 0) || self.length(s) == 0) {
                    self.print_nl_s(b"Non-PDF special ignored!");
                    self.print_nl_s(b"<special> ");
                    self.slow_print_substr(s, 64);
                    self.print_ln();
                }
                return;
            }
            j += 4;
            if self.str_in_str(s, b"direct:", 4) { j += 7; literal_mode = DIRECT_ALWAYS; }
            else if self.str_in_str(s, b"page:", 4) { j += 5; literal_mode = DIRECT_PAGE; }
            else { literal_mode = SET_ORIGIN; }
        }
        match literal_mode {
            SET_ORIGIN => { self.pdf_end_text(); self.pdf_set_origin(self.cur_h, self.cur_v); }
            DIRECT_PAGE => self.pdf_end_text(),
            DIRECT_ALWAYS => self.pdf_end_string_nl(),
            _ => self.confusion(b"literal1"),
        }
        self.pdf_copy_pool_range(j, self.str_start[s + 1]);
        self.pdf_print_nl();
    }

    // ---- Helpers. ----

    #[inline(always)]
    pub fn pdfout_buf_at(&self, k: i32) -> i32 {
        if self.pdf_buf_is_os { self.pdf_os_buf.at(k) } else { self.pdf_op_buf.at(k) }
    }

    pub fn pdfout_next_stream_is_fontfile(&mut self) { self.host.hv.pdfout.fontfile_stream = true; }

    #[cold]
    fn pdfout_zlib_fail(&mut self) -> ! {
        let name = rstex_kpse::invocation_name();
        self.print_ln();
        self.print_s(b"!pdfTeX error: ");
        self.print_s(&name);
        self.print_s(b": zlib: deflateInit() failed (error code -2)");
        self.print_ln();
        self.remove_pdffile();
        self.print_s(b" ==> Fatal error occurred, no output PDF file produced!");
        self.print_ln();
        self.uexit(1)
    }

    /// Waits for deflate workers and patches `/Length`, `pdf_gone`, and `obj_offset`.
    pub fn pdfout_settle(&mut self) -> u64 {
        let synctex_length = self.synctex_settle();
        self.pdfout_settle_pdf();
        synctex_length
    }

    pub(crate) fn pdfout_settle_pdf(&mut self) {
        let z = &mut self.host.hv.pdfout;
        if z.pending.is_empty() { return; }
        let made = z.pool.as_mut().expect("streams went to the pool").finish_all();
        let pending = core::mem::take(&mut z.pending);
        let Slot::Pdf(p) = &mut self.host.files[PDF_FILE as usize] else { return };
        let (mut gained, mut total, mut digits, mut oc_made) = (
            Vec::with_capacity(pending.len()), 0i64, Vec::with_capacity(20), Vec::with_capacity(pending.len()),
        );
        for (s, z) in pending.iter().zip(&made) {
            digits.clear();
            write_int(&mut digits, z.len() as i64);
            p.patch(s.length_field as u64, &digits);
            if s.length_field == self.pdf_stream_length_offset { self.pdf_stream_length = z.len() as i64; }
            total += z.len() as i64;
            gained.push((s.at, total));
            if let Some(i) = s.entry { oc_made.push((i, z.len() as u64, crate::outcache::sum64(z))); }
        }
        self.host.hv.outcache.settled(&oc_made, &gained);
        p.fill_reserved(pending.iter().map(|s| s.place).zip(made));
        for k in 1..=self.sys_obj_ptr {
            if self.is_obj_written(k) && self.obj_os_idx(k) == -1 {
                let v = self.obj_offset(k);
                let i = gained.partition_point(|g| g.0 < v);
                if i > 0 { self.set_obj_offset(k, v + gained[i - 1].1); }
            }
        }
        self.pdf_gone += total;
    }

    pub(crate) fn pdfout_workers_take(&mut self, member: &mut Vec<u8>, level: i32) -> bool {
        let z = &mut self.host.hv.pdfout;
        if !z.workers_ready_after(member.len() as u64 * SYNCTEX_WEIGHT) { return false; }
        let pool = z.pool.as_mut().expect("workers_ready");
        let next = pool.input_buffer();
        pool.submit_gzip(core::mem::replace(member, next), level);
        true
    }

    pub(crate) fn pdfout_gzip_here(&mut self, input: &[u8], level: i32, out: &mut Vec<u8>) {
        let _p = crate::prof_scope!("deflate");
        rstex_pdfio::flate::gzip_member(&mut self.host.hv.pdfout.deflater, input, level, out);
    }

    pub(crate) fn pdfout_gzip_finish(&mut self) -> Vec<Vec<u8>> {
        self.host.hv.pdfout.pool.as_mut().map_or(Vec::new(), |pool| pool.finish_gzip())
    }

    pub(crate) fn pdfout_small_files_on(&self) -> bool { self.host.hv.pdfout.small_files }
    pub(crate) fn pdfout_take_precompressed(&mut self, pre: std::sync::Arc<crate::spec::StreamCell>) { self.host.hv.pdfout.precompressed = Some(pre); }
    pub(crate) fn pdfout_small_files(&mut self) { self.host.hv.pdfout.small_files = true; }

    pub(crate) fn pdfout_new_file(&mut self) {
        let z = &mut self.host.hv.pdfout;
        z.holding = false; z.held.clear(); z.held_start = 0; z.zip_in.clear(); z.fontfile_stream = false; z.with_workers = false;
    }

    pub fn pdfout_settle_for_good(&mut self) { self.pdfout_settle(); self.host.hv.pdfout.serial_only = true; }

    pub fn pdfout_write_file(&mut self) {
        let Some(p) = self.pdf_out_file() else { return };
        let finished = p.finish();
        self.host.world.pass_pdf_settled();
        let Err(e) = finished else { return };
        let why = platform::os_error_text(&e.error);
        let msg = match e.kept_in {
            Some(kept) => format!("cannot write the output file ({why}): the PDF is in {}", String::from_utf8_lossy(&kept)),
            None => format!("fflush() failed ({why})"),
        };
        self.pdfship_fail(msg.as_bytes())
    }

    pub fn pdfout_write_unfinished(&mut self) {
        self.pdfout_settle();
        let host = &mut self.host;
        if let Slot::Pdf(p) = &mut host.files[PDF_FILE as usize] {
            p.write(&host.hv.pdfout.held);
            host.hv.pdfout.held.clear();
            if p.offset() > 0 {
                let _ = p.finish();
                self.host.world.pass_pdf_settled();
            }
        }
    }

    // ---- External functions. ----

    /// External: utils.c writestreamlength.
    pub fn write_stream_length(&mut self, length: i64, offset: i64) {
        if self.host.hv.pdfout.with_workers {
            let host = &mut self.host;
            host.hv.pdfout.with_workers = false;
            let (mut place, mut at) = (usize::MAX, 0);
            if let Slot::Pdf(p) = &mut host.files[PDF_FILE as usize] {
                p.write(&host.hv.pdfout.held);
                at = p.offset();
                place = p.reserve_chunk();
            }
            let entry = host.hv.pdfout.worker_entry.take();
            host.hv.outcache.worker_at(entry, at);
            host.hv.pdfout.pending.push(PendingStream { length_field: offset, at, place, entry });
        } else if self.fixed_pdf_draftmode == 0 && self.host.hv.pdfout.holding {
            let mut digits = Vec::with_capacity(20);
            write_int(&mut digits, length);
            let host = &mut self.host;
            let at = (offset - host.hv.pdfout.held_start) as usize;
            host.hv.pdfout.held[at..at + digits.len()].copy_from_slice(&digits);
            if let Slot::Pdf(p) = &mut host.files[PDF_FILE as usize] {
                p.write(&host.hv.pdfout.held);
                host.hv.outcache.written_at(p.offset());
            }
        }
        let z = &mut self.host.hv.pdfout;
        z.held.clear();
        z.holding = false;
        z.fontfile_stream = false;
    }

    fn pdfout_record_stream_len(&mut self, n: usize) {
        self.pdf_gone += n as i64;
        self.pdf_stream_length = n as i64;
    }

    /// External: writezip.c, deflating the whole stream at once.
    pub fn write_zip(&mut self, finish: bool) {
        if self.pdf_compress_level() > 9 { self.pdfout_zlib_fail(); }
        let z = &mut self.host.hv.pdfout;
        z.zip_in.extend_from_slice(self.pdf_op_buf.range(0, self.pdf_ptr));
        if !finish { return; }
        let stream = if z.fontfile_stream { Stream::FontFile } else { Stream::Content };
        let level = level_for(1, stream).expect("compressing");
        if z.precompressed.is_some() && (!z.zip_in.is_empty() || z.small_files || z.fontfile_stream) {
            self.confusion(b"precompressed stream");
        }
        let z = &mut self.host.hv.pdfout;
        if let Some(cell) = z.precompressed.take() {
            if let Some(body) = cell.take_body() {
                z.zip_in = body;
            } else {
                if z.workers_ready_after(cell.input_len as u64) {
                    cell.promised(z.pool.as_mut().expect("workers_ready").promise());
                    z.with_workers = true;
                    z.worker_entry = self.host.hv.outcache.to_worker();
                    self.host.hv.outcache.kind = 0;
                    return;
                }
                let bytes = cell.bytes();
                let before = z.held.len();
                z.held.extend_from_slice(&bytes);
                let n = z.held.len() - before;
                self.host.hv.outcache.kind = 0;
                self.pdfout_record_stream_len(n);
                return;
            }
        }
        if z.small_files {
            let before = z.held.len();
            if z.fontfile_stream { stored(&z.zip_in, &mut z.held); } else { deflate_small(&z.zip_in, level, &mut z.held); }
            z.zip_in.clear();
            let n = z.held.len() - before;
            self.pdfout_record_stream_len(n);
            return;
        }
        let oc = &mut self.host.hv.outcache;
        oc.kind = if z.fontfile_stream { b'F' } else if z.serial_only { b'X' } else if oc.kind == 0 { b'C' } else { oc.kind };
        let before = z.held.len();
        if oc.stream(&z.zip_in, level, &mut z.held).is_some() {
            z.zip_in.clear();
            oc.kind = 0;
            let n = z.held.len() - before;
            self.pdfout_record_stream_len(n);
            return;
        }
        if z.workers_ready() {
            let pool = z.pool.as_mut().expect("workers_ready");
            let next = pool.input_buffer();
            pool.submit(core::mem::replace(&mut z.zip_in, next), level);
            z.with_workers = true;
            z.worker_entry = oc.to_worker();
            oc.kind = 0;
            return;
        }
        let _p = crate::prof_scope!("deflate");
        #[cfg(feature = "prof")]
        let _q = crate::prof::scope(match oc.kind {
            b'F' => "deflate: fonts",
            b'I' => "deflate: images",
            b'O' => "deflate: object streams",
            b'X' => "deflate: the xref",
            _ => "deflate: pages, forms and others",
        });
        Deflater::whole(&mut z.deflater, &z.zip_in, level, &mut z.held);
        z.zip_in.clear();
        let n = z.held.len() - before;
        oc.deflated(&z.held[before..]);
        oc.kind = 0;
        self.pdfout_record_stream_len(n);
    }

    pub fn pdfout_bytes(&mut self, b: &[u8]) {
        if self.pdfout_streaming_past_buffer(b.len()) {
            self.pdf_flush();
            self.host.hv.pdfout.zip_in.extend_from_slice(b);
            return;
        }
        let mut rest = b;
        while !rest.is_empty() {
            self.pdf_room(1);
            let n = rest.len().min((self.pdf_buf_size - self.pdf_ptr) as usize);
            let from = self.pdf_ptr as usize;
            self.pdf_buf_mut()[from..from + n].copy_from_slice(&rest[..n]);
            self.pdf_ptr += n as i32;
            rest = &rest[n..];
        }
    }

    pub fn pdfout_bytes_owned(&mut self, b: Vec<u8>) {
        if self.pdfout_streaming_past_buffer(b.len()) {
            self.pdf_flush();
            let z = &mut self.host.hv.pdfout;
            if z.zip_in.is_empty() { z.zip_in = b; } else { z.zip_in.extend_from_slice(&b); }
            return;
        }
        self.pdfout_bytes(&b);
    }

    fn pdfout_streaming_past_buffer(&self, n: usize) -> bool {
        n >= self.pdf_buf_size as usize && !self.pdf_os_mode && self.zip_write_state == ZIP_WRITING && self.fixed_pdf_draftmode == 0
    }

    pub fn write_pdf(&mut self, a: i32, b: i32) {
        let s = if self.pdf_buf_is_os { self.pdf_os_buf.range(a, b + 1) } else { self.pdf_op_buf.range(a, b + 1) };
        let host = &mut self.host;
        if host.hv.pdfout.holding {
            host.hv.pdfout.held.extend_from_slice(s);
        } else if let Slot::Pdf(p) = &mut host.files[PDF_FILE as usize] {
            p.write(s);
        }
    }

    #[inline(always)]
    pub fn pdf_mark_char(&mut self, f: i32, c: i32) {
        let b = self.pdf_char_used[f].at(c / 8) | (1 << (c % 8));
        self.pdf_char_used[f].put(c / 8, b);
    }

    #[inline(always)]
    pub fn pdf_char_marked(&mut self, f: i32, c: i32) -> bool {
        self.pdf_char_used[f].at(c / 8) & (1 << (c % 8)) != 0
    }

    #[inline(always)]
    pub fn pdfassert(&mut self, cond: bool) {
        if !cond { self.confusion(b"pdfassert"); }
    }
}

impl HVars {
    #[inline(always)]
    pub(crate) fn div_magic(&mut self, m: i32) -> (u64, u32) {
        let slot = ((m as u32).wrapping_mul(0x9E37_79B1) >> (32 - DIV_CACHE_SIZE.trailing_zeros())) as usize;
        let e = &mut self.div_cache[slot];
        if e.m != m { *e = compute_div_magic(m); }
        (e.magic, e.shift)
    }

    #[inline(always)]
    fn div_by_m(&mut self, p: u64, m: i32) -> (u64, i32) {
        let (magic, shift) = self.div_magic(m);
        let q = ((p as u128 * magic as u128) >> shift) as u64;
        (q, (p - q * m as u64) as i32)
    }

    fn workers_ready(&mut self) -> bool { self.workers_ready_after(self.zip_in.len() as u64) }

    fn workers_ready_after(&mut self, n: u64) -> bool {
        if self.serial_only { return false; }
        if self.pool.is_some() { return true; }
        let asked = *self.workers_asked.get_or_insert_with(|| {
            platform::env_var(b"RSTEX_DEFLATE_WORKERS").and_then(|v| String::from_utf8_lossy(&v).parse().ok())
        });
        let threads = match asked {
            Some(n) => n,
            None => {
                self.zip_total += n;
                if self.zip_total < WORKERS_AFTER { return false; }
                MAX_WORKERS.min(std::thread::available_parallelism().map_or(1, |n| n.get()) - 1)
            }
        };
        self.pool = DeflatePool::new(threads);
        self.serial_only = self.pool.is_none();
        self.pool.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn div_by_m_is_exact_across_domain() {
        let (mut hv, max_p) = (HVars::default(), (i32::MAX as u64) * 1_000_000_000);
        for m in [1, 2, 3, 4, 5, 7, 10, 100, 1_000, 65_535, 65_536, 65_537, 524_288, 655_360, 786_432, 6_578_176, (1 << 27) - 1, 1 << 27, (1 << 27) + 1, MAX_INTEGER / 10 - 1] {
            let mu = m as u64;
            for p in [0, 1, mu.saturating_sub(1), mu, mu + 1, 2 * mu - 1, 2 * mu, 1000 * mu - 1, 1000 * mu, (max_p / mu) * mu - 1, (max_p / mu) * mu, max_p, (1u64 << 61) - 1] {
                assert_eq!(hv.div_by_m(p, m), (p / mu, (p % mu) as i32));
            }
        }
    }
}
