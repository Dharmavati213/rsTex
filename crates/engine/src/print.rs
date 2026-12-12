//! §1-37 Parts 1-3: initialization, character set, I/O; §54-71 Part 5: on-line and off-line printing.
#![forbid(unsafe_code)]
#![deny(unreachable_patterns, unused_variables)]
#![allow(non_snake_case, unused_mut, unused_imports)]

use crate::access::*;
use crate::consts::*;
use crate::host::*;
use crate::raw::*;
use crate::state::*;

crate::pod_struct! {
    pub struct Vars {
        pub xord_identity: bool,
    }
}

impl Tex {
    pub fn xord_changed(&mut self) {
        const IDENTITY: [u8; 256] = {
            let (mut t, mut c) = ([0; 256], 0);
            while c < 256 { t[c] = c as u8; c += 1; }
            t
        };
        self.v_print.xord_identity = self.xord.as_slice() == IDENTITY;
    }

    /// §4
    pub fn initialize(&mut self) {
        self.print_init_key_variables_to_1571();
        self.seconds_and_micros();
        self.init_start_time();
        self.print_init_key_variables_from_1629();
        if self.ini_version { self.print_init_table_entries(); }
        self.synctexoffset = INT_BASE + SYNCTEX_CODE;
    }

    /// §21-§1571 Set initial values of key variables (before clock read in §1584).
    pub fn print_init_key_variables_to_1571(&mut self) {
        for i in 0..=0o377 { self.xchr.put(i, i); }
        self.message_printing = false;
        for i in FIRST_TEXT_CHAR..=LAST_TEXT_CHAR { self.xord.put(i, INVALID_CODE); }
        for i in (0o200..=0o377).chain(0..=0o176) { let c = self.xchr.at(i); self.xord.put(c, i); }
        for i in 0..=255 { self.xprn.put(i, (self.eight_bit_p != 0 || (i >= b' ' as i32 && i <= b'~' as i32)) as i32); }
        if self.host.translate_filename.is_some() { self.read_tcx_file(); }
        self.xord_changed();
        self.interaction = if self.interaction_option == UNSPECIFIED_MODE { ERROR_STOP_MODE } else { self.interaction_option };
        (self.deletions_allowed, self.set_box_allowed, self.error_count, self.help_ptr, self.use_err_help, self.interrupt, self.OK_to_interrupt) =
            (true, true, 0, 0, false, 0, true);
        self.two_to_the[0] = 1;
        for k in 1..=30 { self.two_to_the[k] = 2 * self.two_to_the[k - 1]; }
        const SPEC: [i32; 13] = [93032640, 38612034, 17922280, 8662214, 4261238, 2113709, 1052693, 525315, 262400, 131136, 65552, 32772, 16385];
        for (k, &v) in SPEC.iter().enumerate() { self.spec_log[k as i32 + 1] = v; }
        for k in 14..=27 { self.spec_log[k] = self.two_to_the[27 - k]; }
        self.spec_log[28] = 1;
        (self.nest_ptr, self.max_nest_stack, self.save_tail, self.shown_mode) = (0, 0, NULL, 0);
        self.set_mode(VMODE); self.set_head(CONTRIB_HEAD); self.set_tail(CONTRIB_HEAD);
        self.set_eTeX_aux(NULL); self.set_prev_depth(IGNORE_DEPTH); self.set_mode_line(0); self.set_prev_graf(0);
        (self.page_contents, self.page_tail, self.last_glue, self.last_penalty, self.last_kern, self.last_node_type, self.page_max_depth) =
            (EMPTY, PAGE_HEAD, MAX_HALFWORD, 0, 0, -1, 0);
        self.set_page_depth(0);
        for k in INT_BASE..=EQTB_SIZE { self.xeq_level[k] = LEVEL_ONE; }
        self.no_new_control_sequence = true;
        self.set_prim_next(0, 0); self.set_prim_text(0, 0);
        for k in 1..=PRIM_SIZE { self.prim[k] = self.prim[0]; }
        (self.save_ptr, self.cur_level, self.cur_group, self.cur_boundary, self.max_save_stack, self.mag_set, self.csname_depth) =
            (0, LEVEL_ONE, BOTTOM_LEVEL, 0, 0, 0, 0);
        self.set_top_mark(NULL); self.set_first_mark(NULL); self.set_bot_mark(NULL);
        self.set_split_first_mark(NULL); self.set_split_bot_mark(NULL);
        (self.cur_val, self.cur_val_level, self.radix, self.cur_order) = (0, INT_VAL, 0, NORMAL);
        for k in 0..=16 { self.read_open[k] = CLOSED; }
        (self.cond_ptr, self.if_limit, self.cur_if, self.if_line) = (NULL, NORMAL, 0, 0);
        (self.null_character.b0, self.null_character.b1, self.null_character.b2, self.null_character.b3) = (MIN_QUARTERWORD, MIN_QUARTERWORD, MIN_QUARTERWORD, MIN_QUARTERWORD);
        (self.total_pages, self.max_v, self.max_h, self.max_push, self.last_bop, self.doing_leaders, self.dead_cycles, self.cur_s) = (0, 0, 0, 0, -1, false, 0, -1);
        (self.half_buf, self.dvi_limit, self.dvi_ptr, self.dvi_offset, self.dvi_gone, self.down_ptr, self.right_ptr) =
            (self.dvi_buf_size / 2, self.dvi_buf_size, 0, 0, 0, NULL, NULL);
        (self.pdf_mem_ptr, self.pdf_mem_size, self.pdf_gone, self.pdf_os_mode, self.pdf_ptr, self.pdf_op_ptr, self.pdf_os_ptr) =
            (1, INF_PDF_MEM_SIZE, 0, false, 0, 0, 0);
        (self.pdf_os_cur_objnum, self.pdf_os_cntr, self.pdf_buf_size, self.pdf_os_buf_size, self.pdf_buf_is_os, self.pdf_seek_write_length) =
            (0, 0, PDF_OP_BUF_SIZE, INF_PDF_OS_BUF_SIZE, false, false);
        (self.zip_write_state, self.pdf_version_written, self.fixed_pdfoutput_set, self.fixed_pdf_draftmode_set, self.init_pdf_output) =
            (NO_ZIP, false, false, false, false);
        (self.one_bp, self.one_hundred_bp, self.one_hundred_inch, self.one_inch) = (65782, 6578176, 473628672, 226);
        self.ten_pow[0] = 1;
        for i in 1..=9 { self.ten_pow[i] = 10 * self.ten_pow[i - 1]; }
        (self.obj_ptr, self.sys_obj_ptr, self.obj_tab_size, self.dest_names_size) = (0, 0, INF_OBJ_TAB_SIZE, INF_DEST_NAMES_SIZE);
        for k in 1..=HEAD_TAB_MAX { self.head_tab[k] = 0; }
        (self.pdf_box_spec_media, self.pdf_box_spec_crop, self.pdf_box_spec_bleed, self.pdf_box_spec_trim, self.pdf_box_spec_art, self.pdf_dummy_font) =
            (1, 2, 3, 4, 5, NULL_FONT);
        (self.pdf_resname_prefix, self.last_tokens_string, self.vf_nf, self.vf_cur_s, self.vf_stack_ptr) = (0, 0, 0, 0, 0);
        (self.adjust_tail, self.last_badness, self.pre_adjust_tail, self.pack_begin_line) = (NULL, 0, NULL, 0);
        self.empty_field = Word::hh(EMPTY, NULL);
        (self.null_delimiter.b0, self.null_delimiter.b1, self.null_delimiter.b2, self.null_delimiter.b3) = (0, MIN_QUARTERWORD, 0, MIN_QUARTERWORD);
        (self.align_ptr, self.cur_align, self.cur_span, self.cur_loop, self.cur_head, self.cur_tail, self.cur_pre_head, self.cur_pre_tail) =
            (NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL);
        if self.hyph_count != 0 {
            for z in 0..=self.hyph_size { self.hyph_word[z] = 0; self.hyph_list[z] = NULL; self.hyph_link[z] = 0; }
        }
        self.hyph_count = 0;
        self.hyph_next = if HYPH_PRIME + 1 > self.hyph_size { HYPH_PRIME } else { HYPH_PRIME + 1 };
        (self.output_active, self.output_can_end, self.insert_penalties) = (false, false, 0);
        (self.ligature_present, self.cancel_boundary, self.lft_hit, self.rt_hit, self.ins_disc) = (false, false, false, false, false);
        (self.after_token, self.long_help_seen, self.format_ident, self.alt_rule, self.warn_pdfpagebox, self.count_do_snapy) =
            (0, false, 0, NULL, true, 0);
        for k in 0..=17 { self.write_open[k] = false; }
    }

    /// §1629-§1879 Set initial values of key variables (after clock read in §1584).
    pub fn print_init_key_variables_from_1629(&mut self) {
        (self.pdf_first_outline, self.pdf_last_outline, self.pdf_parent_outline, self.pdf_obj_count, self.pdf_xform_count, self.pdf_ximage_count) = (0, 0, 0, 0, 0, 0);
        (self.pdf_dest_names_ptr, self.pdf_info_toks, self.pdf_catalog_toks, self.pdf_names_toks, self.pdf_catalog_openaction) = (0, NULL, NULL, NULL, 0);
        (self.pdf_trailer_toks, self.pdf_trailer_id_toks, self.gen_faked_interword_space, self.gen_running_link, self.pdf_space_font_name) =
            (NULL, NULL, false, true, S_PDFTEXSPACE);
        (self.pdf_link_stack_ptr, self.LR_ptr, self.LR_problems, self.cur_dir, self.pseudo_files) = (0, NULL, 0, LEFT_TO_RIGHT, NULL);
        self.set_sa_mark(NULL);
        (self.sa_null, self.sa_chain, self.sa_level) = (Word::hh(NULL, NULL), NULL, LEVEL_ZERO);
        self.set_page_disc(NULL); self.set_split_disc(NULL);
        (self.edit_name_start, self.stop_at_space, self.halting_on_error_p, self.expand_depth_count) = (0, true, false, 0);
    }

    /// `Init ... Tini` in §8: §182-§1854 Initialize table entries (INITEX only).
    pub fn print_init_table_entries(&mut self) {
        self.toks_init();
        for k in MEM_BOT + 1..=LO_MEM_STAT_MAX { self.mem[k].set_sc(0); }
        let mut k = MEM_BOT;
        while k <= LO_MEM_STAT_MAX {
            self.set_glue_ref_count(k, NULL + 1); self.set_stretch_order(k, NORMAL); self.set_shrink_order(k, NORMAL);
            k += GLUE_SPEC_SIZE;
        }
        self.set_stretch(FIL_GLUE, UNITY); self.set_stretch_order(FIL_GLUE, FIL);
        self.set_stretch(FILL_GLUE, UNITY); self.set_stretch_order(FILL_GLUE, FILL);
        self.set_stretch(SS_GLUE, UNITY); self.set_stretch_order(SS_GLUE, FIL);
        self.set_shrink(SS_GLUE, UNITY); self.set_shrink_order(SS_GLUE, FIL);
        self.set_stretch(FIL_NEG_GLUE, -UNITY); self.set_stretch_order(FIL_NEG_GLUE, FIL);
        self.rover = LO_MEM_STAT_MAX + 1;
        self.set_link(self.rover, EMPTY_FLAG); self.set_node_size(self.rover, 1000);
        self.set_llink(self.rover, self.rover); self.set_rlink(self.rover, self.rover);
        self.lo_mem_max = self.rover + 1000;
        self.set_link(self.lo_mem_max, NULL); self.set_info(self.lo_mem_max, NULL);
        for k in HI_MEM_STAT_MIN..=MEM_TOP { self.mem[k] = self.mem[self.lo_mem_max]; }
        self.set_link(END_SPAN, WEB_MAX_QUARTERWORD + 1); self.set_info(END_SPAN, NULL);
        self.set_ty(LAST_ACTIVE, HYPHENATED); self.set_line_number(LAST_ACTIVE, MAX_HALFWORD); self.set_subtype(LAST_ACTIVE, 0);
        self.set_subtype(PAGE_INS_HEAD, 255); self.set_ty(PAGE_INS_HEAD, SPLIT_UP); self.set_link(PAGE_INS_HEAD, PAGE_INS_HEAD);
        self.set_ty(PAGE_HEAD, GLUE_NODE); self.set_subtype(PAGE_HEAD, NORMAL);
        (self.avail, self.mem_end, self.hi_mem_min, self.var_used, self.dyn_used) =
            (NULL, MEM_TOP, HI_MEM_STAT_MIN, LO_MEM_STAT_MAX + 1 - MEM_BOT, HI_MEM_STAT_USAGE);
        self.set_eq_type(UNDEFINED_CONTROL_SEQUENCE, UNDEFINED_CS);
        self.set_equiv(UNDEFINED_CONTROL_SEQUENCE, NULL); self.set_eq_level(UNDEFINED_CONTROL_SEQUENCE, LEVEL_ZERO);
        for k in ACTIVE_BASE..=EQTB_SIZE { self.eqtb[k] = self.eqtb[UNDEFINED_CONTROL_SEQUENCE]; }
        self.set_equiv(GLUE_BASE, ZERO_GLUE); self.set_eq_level(GLUE_BASE, LEVEL_ONE); self.set_eq_type(GLUE_BASE, GLUE_REF);
        for k in GLUE_BASE + 1..=LOCAL_BASE - 1 { self.eqtb[k] = self.eqtb[GLUE_BASE]; }
        self.set_glue_ref_count(ZERO_GLUE, self.glue_ref_count(ZERO_GLUE) + LOCAL_BASE - GLUE_BASE);
        self.set_par_shape_ptr(NULL); self.set_eq_type(PAR_SHAPE_LOC, SHAPE_REF); self.set_eq_level(PAR_SHAPE_LOC, LEVEL_ONE);
        for k in ETEX_PEN_BASE..=ETEX_PENS - 1 { self.eqtb[k] = self.eqtb[PAR_SHAPE_LOC]; }
        for k in OUTPUT_ROUTINE_LOC..=TOKS_BASE + 255 { self.eqtb[k] = self.eqtb[UNDEFINED_CONTROL_SEQUENCE]; }
        self.set_box_reg(0, NULL); self.set_eq_type(BOX_BASE, BOX_REF); self.set_eq_level(BOX_BASE, LEVEL_ONE);
        for k in BOX_BASE + 1..=BOX_BASE + 255 { self.eqtb[k] = self.eqtb[BOX_BASE]; }
        self.set_cur_font(NULL_FONT); self.set_eq_type(CUR_FONT_LOC, DATA); self.set_eq_level(CUR_FONT_LOC, LEVEL_ONE);
        for k in MATH_FONT_BASE..=MATH_FONT_BASE + 47 { self.eqtb[k] = self.eqtb[CUR_FONT_LOC]; }
        self.set_equiv(CAT_CODE_BASE, 0); self.set_eq_type(CAT_CODE_BASE, DATA); self.set_eq_level(CAT_CODE_BASE, LEVEL_ONE);
        for k in CAT_CODE_BASE + 1..=INT_BASE - 1 { self.eqtb[k] = self.eqtb[CAT_CODE_BASE]; }
        for k in 0..=255 { self.set_cat_code(k, OTHER_CHAR); self.set_math_code(k, k); self.set_sf_code(k, 1000); }
        self.set_cat_code(CARRIAGE_RETURN, CAR_RET); self.set_cat_code(b' ' as i32, SPACER);
        self.set_cat_code(b'\\' as i32, ESCAPE); self.set_cat_code(b'%' as i32, COMMENT);
        self.set_cat_code(INVALID_CODE, INVALID_CHAR); self.set_cat_code(NULL_CODE, IGNORE);
        for k in b'0' as i32..=b'9' as i32 { self.set_math_code(k, k + VAR_CODE); }
        let case = b'a' as i32 - b'A' as i32;
        for k in b'A' as i32..=b'Z' as i32 {
            self.set_cat_code(k, LETTER); self.set_cat_code(k + case, LETTER);
            self.set_math_code(k, k + VAR_CODE + 0x100); self.set_math_code(k + case, k + case + VAR_CODE + 0x100);
            self.set_lc_code(k, k + case); self.set_lc_code(k + case, k + case);
            self.set_uc_code(k, k); self.set_uc_code(k + case, k); self.set_sf_code(k, 999);
        }
        for k in INT_BASE..=DEL_CODE_BASE - 1 { self.eqtb[k].set_int(0); }
        self.set_char_sub_def_min(256); self.set_char_sub_def_max(-1);
        self.set_mag(1000); self.set_tolerance(10000); self.set_hang_after(1); self.set_max_dead_cycles(25);
        self.set_escape_char(b'\\' as i32); self.set_end_line_char(CARRIAGE_RETURN);
        for k in 0..=255 { self.set_del_code(k, -1); }
        self.set_del_code(b'.' as i32, 0); self.set_show_stream(-1);
        for k in DIMEN_BASE..=EQTB_SIZE { self.eqtb[k].set_sc(0); }
        (self.prim_used, self.hash_used, self.hash_high, self.cs_count) = (PRIM_SIZE, FROZEN_CONTROL_SEQUENCE, 0, 0);
        self.set_eq_type(FROZEN_DONT_EXPAND, DONT_EXPAND); self.set_text(FROZEN_DONT_EXPAND, S_NOTEXPANDED);
        self.set_eq_type(FROZEN_PRIMITIVE, IGNORE_SPACES); self.set_equiv(FROZEN_PRIMITIVE, 1);
        self.set_eq_level(FROZEN_PRIMITIVE, LEVEL_ONE); self.set_text(FROZEN_PRIMITIVE, S_PDFPRIMITIVE);
        let origin = (self.one_hundred_inch + 50) / 100;
        self.set_pdf_h_origin(origin); self.set_pdf_v_origin(origin);
        self.set_pdf_compress_level(9); self.set_pdf_objcompresslevel(0); self.set_pdf_decimal_digits(3);
        self.set_pdf_image_resolution(72); self.set_pdf_major_version(1); self.set_pdf_minor_version(4);
        self.set_pdf_gamma(1000); self.set_pdf_image_gamma(2200); self.set_pdf_image_hicolor(1);
        self.set_pdf_image_apply_gamma(0); self.set_pdf_px_dimen(self.one_bp); self.set_pdf_draftmode(0);
        self.set_pdf_ignored_dimen(IGNORE_DEPTH);
        let ign = self.pdf_ignored_dimen();
        self.set_pdf_each_line_height(ign); self.set_pdf_each_line_depth(ign);
        self.set_pdf_first_line_height(ign); self.set_pdf_last_line_depth(ign);
        for k in -TRIE_OP_SIZE..=TRIE_OP_SIZE { self.trie_op_hash[k] = 0; }
        for k in 0..=255 { self.trie_used[k] = MIN_TRIE_OP; }
        (self.max_op_used, self.trie_op_ptr, self.trie_not_ready) = (MIN_TRIE_OP, 0, true);
        self.set_text(FROZEN_PROTECTION, S_INACCESSIBLE);
        if self.ini_version { self.format_ident = S_INITEX_IDENT; }
        self.set_text(END_WRITE, S_ENDWRITE); self.set_eq_level(END_WRITE, LEVEL_ONE);
        self.set_eq_type(END_WRITE, OUTER_CALL); self.set_equiv(END_WRITE, NULL);
        (self.eTeX_mode, self.max_reg_num, self.max_reg_help_line) = (0, 255, 0);
        for i in INT_VAL..=TOK_VAL { self.sa_root[i] = NULL; }
    }

    /// §37
    pub fn init_terminal(&mut self) -> bool {
        self.t_open_in();
        if self.last > self.first {
            self.set_loc(self.first);
            while self.loc() < self.last && self.buffer.at(self.loc()) == b' ' as i32 { self.set_loc(self.loc() + 1); }
            if self.loc() < self.last { return true; }
        }
        loop {
            self.wake_up_terminal(); self.wterm_s(b"**"); self.update_terminal();
            if !self.input_ln(TERM_IN, true) {
                self.wterm_cr(); self.wterm_ln_s(b"! End of file on the terminal... why?");
                return false;
            }
            self.set_loc(self.first);
            while self.loc() < self.last && self.buffer.at(self.loc()) == b' ' as i32 { self.set_loc(self.loc() + 1); }
            if self.loc() < self.last { return true; }
            self.wterm_ln_s(b"Please type the name of your input file.");
        }
    }

    /// §57
    pub fn print_ln(&mut self) {
        match self.selector {
            TERM_AND_LOG => { self.wterm_cr(); self.wlog_cr(); self.term_offset = 0; self.file_offset = 0; }
            LOG_ONLY => { self.wlog_cr(); self.file_offset = 0; }
            TERM_ONLY => { self.wterm_cr(); self.term_offset = 0; }
            NO_PRINT | PSEUDO | NEW_STRING => {}
            _ => self.write_file_ln(self.selector),
        }
    }

    /// §58
    #[inline]
    pub fn print_char(&mut self, s: i32) {
        if self.selector == NEW_STRING {
            if self.pool_ptr < self.pool_size { self.append_char(s); }
            self.tally += 1;
        } else { self.print_char_to_file(s); }
    }

    #[inline(never)]
    fn print_char_to_file(&mut self, s: i32) {
        if s == self.new_line_char() && self.selector < PSEUDO { self.print_ln(); return; }
        match self.selector {
            TERM_AND_LOG => {
                let c = self.xchr.at(s);
                self.wterm_char(c); self.wlog_char(c);
                self.term_offset += 1; self.file_offset += 1;
                if self.term_offset == self.max_print_line { self.wterm_cr(); self.term_offset = 0; }
                if self.file_offset == self.max_print_line { self.wlog_cr(); self.file_offset = 0; }
            }
            LOG_ONLY => {
                let c = self.xchr.at(s); self.wlog_char(c); self.file_offset += 1;
                if self.file_offset == self.max_print_line { self.print_ln(); }
            }
            TERM_ONLY => {
                let c = self.xchr.at(s); self.wterm_char(c); self.term_offset += 1;
                if self.term_offset == self.max_print_line { self.print_ln(); }
            }
            NO_PRINT => {}
            PSEUDO => if self.tally < self.trick_count { let k = self.tally % self.error_line; self.trick_buf[k] = s; }
            _ => { let c = self.xchr.at(s); self.write_file_char(self.selector, c); }
        }
        self.tally += 1;
    }

    #[inline]
    fn print_string_to_string(&mut self, s: i32) {
        let (a, b) = (self.str_start[s], self.str_start[s + 1]);
        self.tally += b - a;
        let n = (b - a).min(self.pool_size - self.pool_ptr).max(0);
        self.str_pool.copy_within(a, self.pool_ptr, n);
        self.pool_ptr += n;
    }

    /// §59
    pub fn print(&mut self, s: i32) {
        if self.selector == NEW_STRING && (s as u32) < 256 && s < self.str_ptr && !self.message_printing {
            self.print_char(s);
        } else { self.print_other(s); }
    }

    #[inline(never)]
    fn print_other(&mut self, mut s: i32) {
        if s >= self.str_ptr {
            s = S_QUESTIONS;
        } else if s < 256 {
            if s < 0 {
                s = S_QUESTIONS;
            } else {
                if self.selector > PSEUDO && !self.message_printing { self.print_char(s); return; }
                if s == self.new_line_char() {
                    if self.selector < PSEUDO { self.print_ln(); return; }
                    if self.message_printing { self.print_char(s); return; }
                }
                if self.xprn.at(s) != 0 { self.print_char(s); return; }
                let nl = self.new_line_char();
                self.set_new_line_char(-1);
                for j in self.str_start[s]..self.str_start[s + 1] { self.print_char(self.str_pool.at(j)); }
                self.set_new_line_char(nl);
                return;
            }
        }
        if self.selector == NEW_STRING { self.print_string_to_string(s); return; }
        for j in self.str_start[s]..self.str_start[s + 1] { self.print_char(self.str_pool.at(j)); }
    }

    /// §60
    pub fn slow_print(&mut self, s: i32) {
        if s >= self.str_ptr || s < 256 { self.print(s); }
        else if self.selector == NEW_STRING && !self.message_printing { self.print_string_to_string(s); }
        else { for j in self.str_start[s]..self.str_start[s + 1] { self.print(self.str_pool.at(j)); } }
    }

    /// §62
    pub fn print_nl(&mut self, s: i32) {
        if self.selector < NO_PRINT || (self.term_offset > 0 && odd(self.selector)) || (self.file_offset > 0 && self.selector >= LOG_ONLY) {
            self.print_ln();
        }
        self.print(s);
    }

    /// §63
    pub fn print_esc(&mut self, s: i32) {
        let c = self.escape_char();
        if (0..256).contains(&c) { self.print(c); }
        self.slow_print(s);
    }

    /// §64
    pub fn print_the_digs(&mut self, mut k: i32) {
        while k > 0 {
            k -= 1;
            let d = self.dig[k];
            self.print_char(if d < 10 { b'0' as i32 + d } else { b'A' as i32 - 10 + d });
        }
    }

    /// §65
    pub fn print_int(&mut self, n: impl Into<i64>) {
        let (mut n, mut k): (i64, i32) = (n.into(), 0);
        if n < 0 {
            self.print_char(b'-' as i32);
            if n > -100000000 { n = -n; } else {
                let mut m = -1 - n;
                n = m / 10; m = (m % 10) + 1; k = 1;
                if m < 10 { self.dig[0] = m as i32; } else { self.dig[0] = 0; n += 1; }
            }
        }
        loop { self.dig[k] = (n % 10) as i32; n /= 10; k += 1; if n == 0 { break; } }
        self.print_the_digs(k);
    }

    /// §66
    pub fn print_two(&mut self, n: i32) {
        let n = abs(n) % 100;
        self.print_char(b'0' as i32 + n / 10); self.print_char(b'0' as i32 + n % 10);
    }

    /// §67
    pub fn print_hex(&mut self, mut n: i32) {
        let mut k = 0;
        self.print_char(b'"' as i32);
        loop { self.dig[k] = n % 16; n /= 16; k += 1; if n == 0 { break; } }
        self.print_the_digs(k);
    }

    /// §69
    pub fn print_roman_int(&mut self, mut n: i32) {
        const ROMAN: &[u8] = b"m2d5c2l5x2v5i";
        let digit = |i: usize| ROMAN[i] as i32;
        let (mut j, mut v) = (0, 1000);
        loop {
            while n >= v { self.print_char(digit(j)); n -= v; }
            if n <= 0 { return; }
            let mut k = j + 2;
            let mut u = v / (digit(k - 1) - b'0' as i32);
            if ROMAN[k - 1] == b'2' { k += 2; u /= digit(k - 1) - b'0' as i32; }
            if n + u >= v { self.print_char(digit(k)); n += u; }
            else { j += 2; v /= digit(j - 1) - b'0' as i32; }
        }
    }

    /// §70
    pub fn print_current_string(&mut self) {
        for j in self.str_start[self.str_ptr]..self.pool_ptr { self.print_char(self.str_pool.at(j)); }
    }

    /// §71
    pub fn term_input(&mut self) {
        self.update_terminal();
        if !self.input_ln(TERM_IN, true) { self.set_limit(0); self.fatal_error(b"End of file on the terminal!"); }
        self.term_offset = 0;
        self.selector -= 1;
        if self.last != self.first { for k in self.first..=self.last - 1 { self.print(self.buffer.at(k)); } }
        self.print_ln();
        self.selector += 1;
    }
}
