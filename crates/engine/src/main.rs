//! §1510-1519 Parts 51-52: main program (`main_body` = §1512/§1517, `init_prim`, §1649).
//! Pre-`main_body` setup is in `crates/rstex/src/lib.rs`. DROPPED §1518-1519 (`debug_help`).
#![forbid(unsafe_code)]
#![deny(unreachable_patterns, unused_variables)]
#![allow(non_snake_case, unused_mut, unused_imports)]

use crate::access::*;
use crate::consts::*;
use crate::host::*;
use crate::raw::*;
use crate::state::*;

crate::pod_struct! {
    /// POD state private to this module.
    pub struct Vars {
        /// utils.c `pdftexbanner_init`: `make_pdftex_banner` makes its string once per run.
        pub pdftex_banner_init: bool,
    }
}

/// Non-POD state private to this module, filled by `crates/rstex/src/lib.rs` before `main_body`.
#[derive(Default)]
pub struct HVars {
    /// `dump_name`, §32: the format's name, for §61's ` (preloaded format=...)`.
    pub dump_name: Vec<u8>,
}

/// §1514 prints `hash_size`, 15000 in the oracle.
pub(crate) const ORACLE_HASH_SIZE: i32 = 15000;

/// §1512 `const_chk`, capped by compile-time capacity.
fn main_const_chk(x: i32, inf: i32, sup: i32, cap: usize) -> i32 {
    (if x < inf { inf } else if x > sup { sup } else { x }).min(cap as i32 - 1)
}

impl Tex {
    /// §1512
    pub fn main_body(&mut self) {
        use rstex_kpse::setup_bound_var as sbv;
        self.main_memory = sbv(b"main_memory", 250000);
        self.extra_mem_top = sbv(b"extra_mem_top", 0);
        self.extra_mem_bot = sbv(b"extra_mem_bot", 0);
        self.pool_size = sbv(b"pool_size", 200000);
        self.string_vacancies = sbv(b"string_vacancies", 75000);
        self.pool_free = sbv(b"pool_free", 5000);
        self.max_strings = sbv(b"max_strings", 15000);
        self.strings_free = sbv(b"strings_free", 100);
        self.font_mem_size = sbv(b"font_mem_size", 100000);
        self.font_max = sbv(b"font_max", 500);
        self.trie_size = sbv(b"trie_size", 20000);
        self.hyph_size = sbv(b"hyph_size", 659);
        self.buf_size = sbv(b"buf_size", 3000);
        self.nest_size = sbv(b"nest_size", 50);
        self.max_in_open = sbv(b"max_in_open", 15);
        self.param_size = sbv(b"param_size", 60);
        self.save_size = sbv(b"save_size", 4000);
        self.stack_size = sbv(b"stack_size", 300);
        self.dvi_buf_size = sbv(b"dvi_buf_size", 16384);
        self.error_line = sbv(b"error_line", 79);
        self.half_error_line = sbv(b"half_error_line", 50);
        self.max_print_line = sbv(b"max_print_line", 79);
        self.hash_extra = sbv(b"hash_extra", 0);
        self.expand_depth = sbv(b"expand_depth", 10000);
        self.pk_dpi = sbv(b"pk_dpi", 72);
        self.host.world.print_kpse_warnings();
        self.main_memory = main_const_chk(self.main_memory, INF_MAIN_MEMORY, SUP_MAIN_MEMORY, MEM_CAP);
        if self.ini_version { self.extra_mem_top = 0; self.extra_mem_bot = 0; }
        if self.extra_mem_bot > SUP_MAIN_MEMORY { self.extra_mem_bot = SUP_MAIN_MEMORY; }
        if self.extra_mem_top > SUP_MAIN_MEMORY { self.extra_mem_top = SUP_MAIN_MEMORY; }
        self.trie_size = main_const_chk(self.trie_size, INF_TRIE_SIZE, SUP_TRIE_SIZE, TRIE_CAP);
        self.hyph_size = main_const_chk(self.hyph_size, INF_HYPH_SIZE, SUP_HYPH_SIZE, HYPH_CAP);
        self.buf_size = main_const_chk(self.buf_size, INF_BUF_SIZE, SUP_BUF_SIZE, BUF_CAP);
        self.nest_size = main_const_chk(self.nest_size, INF_NEST_SIZE, SUP_NEST_SIZE, NEST_CAP);
        self.max_in_open = main_const_chk(self.max_in_open, INF_MAX_IN_OPEN, SUP_MAX_IN_OPEN, MAX_IN_OPEN_CAP);
        self.param_size = main_const_chk(self.param_size, INF_PARAM_SIZE, SUP_PARAM_SIZE, PARAM_CAP);
        self.save_size = main_const_chk(self.save_size, INF_SAVE_SIZE, SUP_SAVE_SIZE, SAVE_CAP);
        self.stack_size = main_const_chk(self.stack_size, INF_STACK_SIZE, SUP_STACK_SIZE, STACK_CAP);
        self.dvi_buf_size = main_const_chk(self.dvi_buf_size, INF_DVI_BUF_SIZE, SUP_DVI_BUF_SIZE, DVI_BUF_CAP);
        self.pool_size = main_const_chk(self.pool_size, INF_POOL_SIZE, SUP_POOL_SIZE, POOL_CAP);
        self.string_vacancies = main_const_chk(self.string_vacancies, INF_STRING_VACANCIES, SUP_STRING_VACANCIES, POOL_CAP);
        self.pool_free = main_const_chk(self.pool_free, INF_POOL_FREE, SUP_POOL_FREE, POOL_CAP);
        self.max_strings = main_const_chk(self.max_strings, INF_MAX_STRINGS, SUP_MAX_STRINGS, STR_CAP - 1);
        self.strings_free = main_const_chk(self.strings_free, INF_STRINGS_FREE, SUP_STRINGS_FREE, STR_CAP - 1);
        self.font_mem_size = main_const_chk(self.font_mem_size, INF_FONT_MEM_SIZE, SUP_FONT_MEM_SIZE, FONT_MEM_CAP);
        self.font_max = main_const_chk(self.font_max, INF_FONT_MAX, SUP_FONT_MAX, FONT_CAP);
        self.hash_extra = main_const_chk(self.hash_extra, INF_HASH_EXTRA, SUP_HASH_EXTRA, i32::MAX as usize);
        self.obj_tab_size = main_const_chk(self.obj_tab_size, INF_OBJ_TAB_SIZE, SUP_OBJ_TAB_SIZE, OBJ_TAB_CAP);
        self.pdf_mem_size = main_const_chk(self.pdf_mem_size, INF_PDF_MEM_SIZE, SUP_PDF_MEM_SIZE, PDF_MEM_CAP);
        self.dest_names_size = main_const_chk(self.dest_names_size, INF_DEST_NAMES_SIZE, SUP_DEST_NAMES_SIZE, DEST_NAMES_CAP);
        self.pk_dpi = main_const_chk(self.pk_dpi, INF_PK_DPI, SUP_PK_DPI, i32::MAX as usize);
        if self.error_line > SSUP_ERROR_LINE { self.error_line = SSUP_ERROR_LINE; }

        self.eqtb_top = EQTB_CAP as i32 - 1;
        self.hash_top = self.eqtb_top;
        self.history = FATAL_ERROR_STOP;
        if self.ready_already != 314159 {
            self.initialize();
            crate::prof_phase!("initialize");
            if self.ini_version {
                if !self.get_strings_started() { self.do_final_end(); }
                self.init_prim();
                self.init_str_ptr = self.str_ptr;
                self.init_pool_ptr = self.pool_ptr;
                self.fix_date_and_time();
            }
            self.ready_already = 314159;
        }
        // §55 Initialize output routines; §61 banner
        self.selector = TERM_ONLY;
        self.tally = 0;
        self.term_offset = 0;
        self.file_offset = 0;
        self.wterm_s(BANNER);
        self.wterm_s(VERSION_STRING);
        if self.format_ident == 0 {
            self.wterm_s(b" (preloaded format=");
            let name = core::mem::take(&mut self.host.hv.main.dump_name);
            self.wterm_s(&name);
            self.host.hv.main.dump_name = name;
            self.wterm_ln_s(b")");
        } else {
            self.slow_print(self.format_ident);
            self.print_ln();
        }
        if self.shellenabledp != 0 {
            self.wterm_s(b" ");
            if self.restrictedshell != 0 { self.wterm_s(b"restricted "); }
            self.wterm_ln_s(b"\\write18 enabled.");
        }
        if let Some(name) = self.host.translate_filename.take() {
            self.wterm_s(b" (");
            self.wterm_s(&name);
            self.wterm_ln_s(b")");
            self.host.translate_filename = Some(name);
        }
        self.update_terminal();
        self.job_name = 0;
        self.name_in_progress = false;
        self.log_opened = false;
        self.output_file_name = 0;
        // §353 Initialize input routines
        self.input_ptr = 0;
        self.max_in_stack = 0;
        self.source_filename_stack[0] = 0;
        self.full_source_filename_stack[0] = 0;
        self.in_open = 0;
        self.open_parens = 0;
        self.max_buf_stack = 0;
        self.grp_stack[0] = 0;
        self.if_stack[0] = NULL;
        self.param_ptr = 0;
        self.max_param_stack = 0;
        self.scanner_status = NORMAL;
        self.warning_index = NULL;
        self.first = 1;
        self.set_state(NEW_LINE);
        self.set_start(1);
        self.set_index(0);
        self.line = 0;
        self.set_name(0);
        self.force_eof = false;
        self.align_state = 1000000;
        if !self.init_terminal() { self.do_final_end(); }
        self.set_limit(self.last);
        self.first = self.last + 1;
        // §1648 Enable eTeX if requested
        if (self.etex_p || self.buffer.at(self.loc()) == b'*' as i32) && self.format_ident == S_INITEX_IDENT {
            self.no_new_control_sequence = false;
            self.main_etex_primitives();
            if self.buffer.at(self.loc()) == b'*' as i32 { self.set_loc(self.loc() + 1); }
            self.eTeX_mode = 1;
            self.max_reg_num = 32767;
            self.max_reg_help_line = 1;
        }
        if !self.no_new_control_sequence {
            self.no_new_control_sequence = true;
        } else if self.format_ident == 0 || self.buffer.at(self.loc()) == b'&' as i32 || self.dump_line {
            if self.format_ident != 0 { self.initialize(); }
            if !self.open_fmt_file() { self.do_final_end(); }
            crate::prof_phase!("format read");
            if !self.load_fmt_file() { self.w_close(FMT_FILE); self.do_final_end(); }
            self.w_close(FMT_FILE);
            crate::prof_phase!("format load");
            crate::prof_after_format!(self);
            self.native_pickup_init();
            self.checkpoint_arm();
            if self.host.hv.session.config.is_some() { self.session_arm(); }
            while self.loc() < self.limit() && self.buffer.at(self.loc()) == b' ' as i32 {
                self.set_loc(self.loc() + 1);
            }
        }
        if self.v_image.no_share { self.arg_share_off(); }
        if self.pdf_output_option != 0 { self.set_pdf_output(self.pdf_output_value); }
        if self.pdf_draftmode_option != 0 { self.set_pdf_draftmode(self.pdf_draftmode_value); }
        self.pdf_init_map_file(b"pdftex.map");
        if self.eTeX_ex() { self.wterm_ln_s(b"entering extended mode"); }
        if self.end_line_char_inactive() {
            self.set_limit(self.limit() - 1);
        } else {
            let c = self.end_line_char();
            self.buffer.put(self.limit(), c);
        }
        self.fix_date_and_time();
        if self.trie_not_ready {
            self.set_trie_root(0);
            self.trie_c.put(0, 0);
            self.trie_ptr = 0;
            self.set_hyph_root(0);
            self.hyph_start = 0;
            self.main_init_pdf_font_arrays();
            self.font_ptr = NULL_FONT;
            self.fmem_ptr = 7;
            self.make_pdftex_banner();
            self.font_name[NULL_FONT] = S_NULLFONT;
            self.font_area[NULL_FONT] = S_EMPTY;
            self.hyphen_char[NULL_FONT] = b'-' as i32;
            self.skew_char[NULL_FONT] = -1;
            self.bchar_label[NULL_FONT] = NON_ADDRESS;
            self.font_bchar[NULL_FONT] = NON_CHAR;
            self.font_false_bchar[NULL_FONT] = NON_CHAR;
            self.font_bc[NULL_FONT] = 1;
            self.font_ec[NULL_FONT] = 0;
            self.font_size[NULL_FONT] = 0;
            self.font_dsize[NULL_FONT] = 0;
            self.char_base[NULL_FONT] = 0;
            self.width_base[NULL_FONT] = 0;
            self.height_base[NULL_FONT] = 0;
            self.depth_base[NULL_FONT] = 0;
            self.italic_base[NULL_FONT] = 0;
            self.lig_kern_base[NULL_FONT] = 0;
            self.kern_base[NULL_FONT] = 0;
            self.exten_base[NULL_FONT] = 0;
            self.font_glue[NULL_FONT] = NULL;
            self.font_params[NULL_FONT] = 7;
            self.param_base[NULL_FONT] = -1;
            self.font_k = 0;
            while self.font_k <= 6 { self.font_info[self.font_k].set_sc(0); self.font_k += 1; }
        }
        self.random_seed = (self.microseconds * 1000) + (self.epochseconds % 1000000);
        self.init_randoms(self.random_seed);
        self.selector = if self.interaction == BATCH_MODE { NO_PRINT } else { TERM_ONLY };
        if self.loc() < self.limit() && self.cat_code(self.buffer.at(self.loc())) != ESCAPE {
            self.start_input();
        }
        self.history = SPOTLESS;
        self.synctex_init_command();
        crate::prof_phase!("main_control entered");
        self.main_control();
        crate::prof_phase!("main_control left");
        self.final_cleanup();
        self.close_files_and_terminate();
        self.do_final_end();
    }

    /// §1517 / §1501: only `pdf_font_attr` is non-zero in a fresh image.
    pub fn main_init_pdf_font_arrays(&mut self) {
        for f in FONT_BASE..=self.font_ptr { self.pdf_font_attr[f] = S_EMPTY; }
    }

    fn main_wlog_int(&mut self, n: impl Into<i64>) {
        let s = n.into().to_string();
        self.wlog_s(s.as_bytes());
    }

    /// §1513
    pub fn close_files_and_terminate(&mut self) {
        self.pf_report();
        self.native_tree_report();
        self.native_report_restart();
        for k in 0..=15 {
            if self.write_open[k] { self.a_close(write_file(k)); }
        }
        self.set_new_line_char(-1);
        if self.tracing_stats() > 0 && self.log_opened {
            // §1514 Output statistics about this job
            self.wlog_ln_s(b" ");
            self.wlog_ln_s(b"Here is how much of TeX's memory you used:");
            let plural = |t: &mut Self, n: i32| if n != 1 { t.wlog_s(b"s"); };
            self.wlog_s(b" ");
            self.main_wlog_int(self.str_ptr - self.init_str_ptr);
            self.wlog_s(b" string");
            plural(self, self.str_ptr - self.init_str_ptr);
            self.wlog_s(b" out of ");
            self.main_wlog_int(self.max_strings - self.init_str_ptr);
            self.wlog_cr();
            self.wlog_s(b" ");
            self.main_wlog_int(self.pool_ptr - self.init_pool_ptr);
            self.wlog_s(b" string characters out of ");
            self.main_wlog_int(self.pool_size - self.init_pool_ptr);
            self.wlog_cr();
            self.wlog_s(b" ");
            self.main_wlog_int(self.lo_mem_max - MEM_MIN + self.mem_end - self.hi_mem_min + 2);
            self.wlog_s(b" words of memory out of ");
            self.main_wlog_int(self.mem_end + 1 - MEM_MIN);
            self.wlog_cr();
            self.wlog_s(b" ");
            self.main_wlog_int(self.cs_count);
            self.wlog_s(b" multiletter control sequences out of ");
            self.main_wlog_int(ORACLE_HASH_SIZE);
            self.wlog_s(b"+");
            self.main_wlog_int(self.hash_extra);
            self.wlog_cr();
            self.wlog_s(b" ");
            self.main_wlog_int(self.fmem_ptr);
            self.wlog_s(b" words of font info for ");
            self.main_wlog_int(self.font_ptr - FONT_BASE);
            self.wlog_s(b" font");
            plural(self, self.font_ptr - FONT_BASE);
            self.wlog_s(b", out of ");
            self.main_wlog_int(self.font_mem_size);
            self.wlog_s(b" for ");
            self.main_wlog_int(self.font_max - FONT_BASE);
            self.wlog_cr();
            self.wlog_s(b" ");
            self.main_wlog_int(self.hyph_count);
            self.wlog_s(b" hyphenation exception");
            plural(self, self.hyph_count);
            self.wlog_s(b" out of ");
            self.main_wlog_int(self.hyph_size);
            self.wlog_cr();
            let stacks = [
                (self.max_in_stack, b"i," as &[u8]), (self.max_nest_stack, b"n,"),
                (self.max_param_stack, b"p,"), (self.max_buf_stack + 1, b"b,"),
                (self.max_save_stack + 6, b"s stack positions out of "),
                (self.stack_size, b"i,"), (self.nest_size, b"n,"), (self.param_size, b"p,"),
                (self.buf_size, b"b,"), (self.save_size, b"s"),
            ];
            self.wlog_s(b" ");
            for (v, suf) in stacks { self.main_wlog_int(v); self.wlog_s(suf); }
            self.wlog_cr();
        }
        self.wake_up_terminal();
        if !self.fixed_pdfoutput_set { self.fix_pdfoutput(); }
        if self.fixed_pdfoutput > 0 {
            if self.history == FATAL_ERROR_STOP {
                self.remove_pdffile();
                self.synctex_abort(self.log_opened);
                self.print_err_s(b" ==> Fatal error occurred, no output PDF file produced!");
            } else {
                self.main_finish_pdf();
                if self.log_opened {
                    self.wlog_cr();
                    self.wlog_ln_s(b"PDF statistics:");
                    let mut wstat = |t: &mut Self, n: i32, mid: &[u8], cap: i32, sup: i32| {
                        t.wlog_s(b" "); t.main_wlog_int(n); t.wlog_s(mid); t.main_wlog_int(cap);
                        t.wlog_s(b" (max. "); t.main_wlog_int(sup); t.wlog_s(b")"); t.wlog_cr();
                    };
                    wstat(self, self.obj_ptr, b" PDF objects out of ", self.obj_tab_size, SUP_OBJ_TAB_SIZE);
                    if self.pdf_os_cntr > 0 {
                        self.wlog_s(b" ");
                        self.main_wlog_int((self.pdf_os_cntr - 1) * PDF_OS_MAX_OBJS + self.pdf_os_objidx + 1);
                        self.wlog_s(b" compressed objects within ");
                        self.main_wlog_int(self.pdf_os_cntr);
                        self.wlog_s(b" object stream");
                        if self.pdf_os_cntr > 1 { self.wlog_s(b"s"); }
                        self.wlog_cr();
                    }
                    wstat(self, self.pdf_dest_names_ptr, b" named destinations out of ", self.dest_names_size, SUP_DEST_NAMES_SIZE);
                    wstat(self, self.pdf_mem_ptr, b" words of extra memory for PDF output out of ", self.pdf_mem_size, SUP_PDF_MEM_SIZE);
                }
            }
        } else {
            // §670 Finish the DVI file
            while self.cur_s > -1 {
                if self.cur_s > 0 { self.dvi_out(POP); }
                else { self.dvi_out(EOP); self.total_pages += 1; }
                self.cur_s -= 1;
            }
            if self.total_pages == 0 {
                self.print_nl_s(b"No pages of output.");
            } else if self.cur_s != -2 {
                self.dvi_out(POST);
                self.dvi_four(self.last_bop);
                self.last_bop = self.dvi_offset + self.dvi_ptr - 5;
                self.dvi_four(25400000);
                self.dvi_four(473628672);
                self.prepare_mag();
                self.dvi_four(self.mag());
                self.dvi_four(self.max_v);
                self.dvi_four(self.max_h);
                self.dvi_out(self.max_push / 256);
                self.dvi_out(self.max_push % 256);
                self.dvi_out((self.total_pages / 256) % 256);
                self.dvi_out(self.total_pages % 256);
                while self.font_ptr > FONT_BASE {
                    if self.font_used[self.font_ptr] { self.dvi_font_def(self.font_ptr); }
                    self.font_ptr -= 1;
                }
                self.dvi_out(POST_POST);
                self.dvi_four(self.last_bop);
                self.dvi_out(ID_BYTE);
                for _ in 0..4 + ((self.dvi_buf_size - self.dvi_ptr) % 4) { self.dvi_out(223); }
                if self.dvi_limit == self.half_buf { self.write_dvi(self.half_buf, self.dvi_buf_size - 1); }
                if self.dvi_ptr > 0x7FFFFFFF - self.dvi_offset {
                    self.cur_s = -2;
                    self.fatal_error(b"dvi length exceeds \"7FFFFFFF");
                }
                if self.dvi_ptr > 0 { self.write_dvi(0, self.dvi_ptr - 1); }
                self.print_nl_s(b"Output written on ");
                self.print_file_name(0, self.output_file_name, 0);
                self.print_s(b" (");
                self.print_int(self.total_pages);
                self.print_s(if self.total_pages != 1 { b" pages" } else { b" page" });
                self.print_s(b", ");
                self.print_int(self.dvi_offset + self.dvi_ptr);
                self.print_s(b" bytes).");
                self.b_close(DVI_FILE);
            }
        }
        self.synctex_terminate(self.log_opened);
        if self.log_opened {
            self.wlog_cr();
            self.a_close(LOG_FILE);
            self.selector -= 2;
            if self.selector == TERM_ONLY {
                self.print_nl_s(b"Transcript written on ");
                self.print_file_name(0, self.log_name, 0);
                self.print_char(b'.' as i32);
            }
        }
        self.print_ln();
        if self.edit_name_start != 0 && self.interaction > BATCH_MODE {
            self.call_edit(self.edit_name_start, self.edit_name_length, self.edit_line);
        }
    }

    fn main_rev_obj_list(&mut self, head_idx: i32) {
        let (mut k, mut l) = (self.head_tab[head_idx], 0);
        loop {
            let i = self.obj_link(k);
            self.set_obj_link(k, l);
            l = k;
            k = i;
            if k == 0 { break; }
        }
        self.head_tab[head_idx] = l;
    }

    fn main_pdf_trailer_common(&mut self) {
        if self.pdf_trailer_toks != NULL {
            self.pdf_print_toks_ln(self.pdf_trailer_toks);
            self.delete_token_ref(self.pdf_trailer_toks);
            self.pdf_trailer_toks = NULL;
        }
        if self.pdf_trailer_id_toks != NULL {
            self.print_ID_alt(self.pdf_trailer_id_toks);
        } else if !self.session_on() {
            self.print_ID(self.output_file_name);
        }
    }

    /// §794. False if the file could not be written (`commute` session).
    pub fn main_finish_pdf(&mut self) -> bool {
        let (mut a, mut b, mut c, mut i, mut j, mut k, mut l): (i32, i32, i32, i32, i32, i32, i32);
        let mut written = true;
        if self.total_pages == 0 {
            self.print_nl_s(b"No pages of output.");
            if self.pdf_gone > 0 { self.garbage_warning(); }
        } else {
            if self.fixed_pdf_draftmode == 0 {
                self.pdf_flush();
                if self.total_pages % PAGES_TREE_KIDS_MAX != 0 {
                    self.set_obj_info(self.pdf_last_pages, self.total_pages % PAGES_TREE_KIDS_MAX);
                }
                self.flush_jbig2_page0_objects();
                // §799 Check for non-existing pages
                k = self.head_tab[OBJ_TYPE_PAGE];
                while self.obj_aux(k) == 0 {
                    self.pdf_warning(b"dest", b"Page ", true, false);
                    self.print_int(self.obj_info(k));
                    self.print_s(b" has been referenced but does not exist!");
                    self.print_ln(); self.print_ln();
                    k = self.obj_link(k);
                }
                self.head_tab[OBJ_TYPE_PAGE] = k;
                // §800 Reverse linked lists of Page and Pages objects
                self.main_rev_obj_list(OBJ_TYPE_PAGE);
                self.pages_tail = self.head_tab[OBJ_TYPE_PAGES];
                self.main_rev_obj_list(OBJ_TYPE_PAGES);
                // §796 / §798 Check for non-existing destinations
                k = self.head_tab[OBJ_TYPE_DEST];
                while k != 0 { self.pdf_fix_dest(k); k = self.obj_link(k); }
                k = self.head_tab[OBJ_TYPE_STRUCT_DEST];
                while k != 0 { self.pdf_fix_struct_dest(k); k = self.obj_link(k); }
                // §801 Output fonts definition
                for k in FONT_BASE + 1..=self.font_ptr {
                    if self.font_used[k] && self.hasfmentry(k) && self.pdf_font_num[k] < 0 {
                        let i = -self.pdf_font_num[k];
                        let ok = self.pdf_font_num[i] > 0;
                        self.pdfassert(ok);
                        for j in 0..=255 {
                            if self.pdf_char_marked(k, j) { self.pdf_mark_char(i, j); }
                        }
                        let (li, lk) = (self.length(self.pdf_font_attr[i]), self.length(self.pdf_font_attr[k]));
                        if li == 0 && lk != 0 {
                            self.pdf_font_attr[i] = self.pdf_font_attr[k];
                        } else if lk == 0 && li != 0 {
                            self.pdf_font_attr[k] = self.pdf_font_attr[i];
                        } else if li != 0 && lk != 0 && !self.str_eq_str(self.pdf_font_attr[i], self.pdf_font_attr[k]) {
                            self.pdf_warning(b"\\pdffontattr", b"fonts ", true, false);
                            self.print_font_identifier(i);
                            self.print_s(b" and ");
                            self.print_font_identifier(k);
                            self.print_s(b" have conflicting attributes; I will ignore the attributes assigned to ");
                            self.print_font_identifier(i);
                            self.print_ln(); self.print_ln();
                        }
                    }
                }
                self.fixed_gen_tounicode = self.pdf_gen_tounicode();
                k = self.head_tab[OBJ_TYPE_FONT];
                while k != 0 {
                    self.f = self.obj_info(k);
                    let ok = self.pdf_font_num[self.f] > 0;
                    self.pdfassert(ok);
                    self.do_pdf_font(k, self.f);
                    k = self.obj_link(k);
                }
                self.write_fontstuff();
                crate::prof_phase!("fonts written");
                // §802 Output pages tree
                a = self.sys_obj_ptr + 1;
                l = self.head_tab[OBJ_TYPE_PAGES];
                k = self.head_tab[OBJ_TYPE_PAGE];
                b = 0;
                loop {
                    i = 0; c = 0;
                    let is_root = self.obj_link(l) == 0;
                    loop {
                        if !is_root {
                            if i % PAGES_TREE_KIDS_MAX == 0 {
                                self.pdf_last_pages = self.pdf_new_objnum();
                                if c == 0 { c = self.pdf_last_pages; }
                                self.set_obj_link(self.pages_tail, self.pdf_last_pages);
                                self.pages_tail = self.pdf_last_pages;
                                self.set_obj_link(self.pdf_last_pages, 0);
                                self.set_obj_info(self.pdf_last_pages, self.obj_info(l));
                            } else {
                                self.set_obj_info(self.pdf_last_pages, self.obj_info(self.pdf_last_pages) + self.obj_info(l));
                            }
                        }
                        self.pdf_begin_dict(l, 1);
                        self.pdf_print_ln_s(b"/Type /Pages");
                        self.pdf_int_entry_ln(b"Count", self.obj_info(l));
                        if !is_root { self.pdf_indirect_ln(b"Parent", self.pdf_last_pages); }
                        self.pdf_print_s(b"/Kids [");
                        j = 0;
                        loop {
                            self.pdf_print_int(k);
                            self.pdf_print_s(b" 0 R ");
                            k = self.obj_link(k);
                            j += 1;
                            if (l < a && j == self.obj_info(l)) || k == 0 || (k == b && b != 0) || j == PAGES_TREE_KIDS_MAX { break; }
                        }
                        self.remove_last_space();
                        self.pdf_print_ln_s(b"]");
                        if k == 0 { k = self.head_tab[OBJ_TYPE_PAGES]; self.head_tab[OBJ_TYPE_PAGES] = 0; }
                        if is_root && self.pdf_pages_attr() != NULL { self.pdf_print_toks_ln(self.pdf_pages_attr()); }
                        self.pdf_end_dict();
                        i += 1;
                        l = self.obj_link(l);
                        if l == c { break; }
                    }
                    b = c;
                    if l == 0 { break; }
                }
                // §788 Output outlines
                let outlines = if self.pdf_first_outline != 0 {
                    self.pdf_new_dict(OBJ_TYPE_OTHERS, 0, 1);
                    let out = self.obj_ptr;
                    l = self.pdf_first_outline;
                    k = 0;
                    loop {
                        k += 1;
                        a = self.open_subentries(l);
                        if self.obj_outline_count(l) > 0 { k += a; }
                        self.set_obj_outline_parent(l, self.obj_ptr);
                        l = self.obj_outline_next(l);
                        if l == 0 { break; }
                    }
                    self.pdf_print_ln_s(b"/Type /Outlines");
                    self.pdf_indirect_ln(b"First", self.pdf_first_outline);
                    self.pdf_indirect_ln(b"Last", self.pdf_last_outline);
                    self.pdf_int_entry_ln(b"Count", k);
                    self.pdf_end_dict();
                    k = self.head_tab[OBJ_TYPE_OUTLINE];
                    while k != 0 {
                        if self.obj_outline_parent(k) == self.pdf_parent_outline {
                            if self.obj_outline_prev(k) == 0 { self.pdf_first_outline = k; }
                            if self.obj_outline_next(k) == 0 { self.pdf_last_outline = k; }
                        }
                        self.pdf_begin_dict(k, 1);
                        self.pdf_indirect_ln(b"Title", self.obj_outline_title(k));
                        self.pdf_indirect_ln(b"A", self.obj_outline_action_objnum(k));
                        for (key, val) in [
                            (b"Parent" as &[u8], self.obj_outline_parent(k)), (b"Prev", self.obj_outline_prev(k)),
                            (b"Next", self.obj_outline_next(k)), (b"First", self.obj_outline_first(k)),
                            (b"Last", self.obj_outline_last(k)),
                        ] {
                            if val != 0 { self.pdf_indirect_ln(key, val); }
                        }
                        if self.obj_outline_count(k) != 0 { self.pdf_int_entry_ln(b"Count", self.obj_outline_count(k)); }
                        if self.obj_outline_attr(k) != 0 {
                            self.pdf_print_toks_ln(self.obj_outline_attr(k));
                            self.delete_token_ref(self.obj_outline_attr(k));
                            self.set_obj_outline_attr(k, NULL);
                        }
                        self.pdf_end_dict();
                        k = self.obj_link(k);
                    }
                    out
                } else { 0 };
                // §804 Output name tree
                let mut dests = 0;
                if self.pdf_dest_names_ptr != 0 {
                    self.sort_dest_names(0, self.pdf_dest_names_ptr - 1);
                    let (mut names_head, mut names_tail, mut is_names) = (0, 0, true);
                    k = 0; b = 0;
                    loop {
                        loop {
                            self.pdf_create_obj(OBJ_TYPE_OTHERS, 0);
                            l = self.obj_ptr;
                            if b == 0 { b = l; }
                            if names_head == 0 { names_head = l; names_tail = l; }
                            else { self.set_obj_link(names_tail, l); names_tail = l; }
                            self.set_obj_link(names_tail, 0);
                            self.pdf_begin_dict(l, 1);
                            j = 0;
                            if is_names {
                                self.set_obj_info(l, self.dest_names[k].objname);
                                self.pdf_print_s(b"/Names [");
                                loop {
                                    self.pdf_print_str(self.dest_names[k].objname);
                                    self.pdf_out(b' ' as i32);
                                    self.pdf_print_int(self.dest_names[k].objnum);
                                    self.pdf_print_s(b" 0 R ");
                                    j += 1; k += 1;
                                    if j == NAME_TREE_KIDS_MAX || k == self.pdf_dest_names_ptr { break; }
                                }
                                self.remove_last_space();
                                self.pdf_print_ln_s(b"]");
                                self.set_obj_aux(l, self.dest_names[k - 1].objname);
                                if k == self.pdf_dest_names_ptr { is_names = false; k = names_head; b = 0; }
                            } else {
                                self.set_obj_info(l, self.obj_info(k));
                                self.pdf_print_s(b"/Kids [");
                                loop {
                                    self.pdf_print_int(k);
                                    self.pdf_print_s(b" 0 R ");
                                    j += 1;
                                    self.set_obj_aux(l, self.obj_aux(k));
                                    k = self.obj_link(k);
                                    if j == NAME_TREE_KIDS_MAX || k == b || self.obj_link(k) == 0 { break; }
                                }
                                self.remove_last_space();
                                self.pdf_print_ln_s(b"]");
                                if k == b { b = 0; }
                            }
                            self.pdf_print_s(b"/Limits [");
                            self.pdf_print_str(self.obj_info(l));
                            self.pdf_out(b' ' as i32);
                            self.pdf_print_str(self.obj_aux(l));
                            self.pdf_print_ln_s(b"]");
                            self.pdf_end_dict();
                            if b == 0 { break; }
                        }
                        if k == l { dests = l; break; }
                    }
                }
                let names_tree = if dests != 0 || self.pdf_names_toks != NULL {
                    self.pdf_new_dict(OBJ_TYPE_OTHERS, 0, 1);
                    if dests != 0 { self.pdf_indirect_ln(b"Dests", dests); }
                    if self.pdf_names_toks != NULL {
                        self.pdf_print_toks_ln(self.pdf_names_toks);
                        self.delete_token_ref(self.pdf_names_toks);
                        self.pdf_names_toks = NULL;
                    }
                    self.pdf_end_dict();
                    self.obj_ptr
                } else { 0 };
                // §790 Output article threads
                let threads = if self.head_tab[OBJ_TYPE_THREAD] != 0 {
                    self.pdf_new_obj(OBJ_TYPE_OTHERS, 0, 1);
                    let th = self.obj_ptr;
                    self.pdf_out(b'[' as i32);
                    k = self.head_tab[OBJ_TYPE_THREAD];
                    while k != 0 { self.pdf_print_int(k); self.pdf_print_s(b" 0 R "); k = self.obj_link(k); }
                    self.remove_last_space();
                    self.pdf_print_ln_s(b"]");
                    self.pdf_end_obj();
                    k = self.head_tab[OBJ_TYPE_THREAD];
                    while k != 0 { self.out_thread(k); k = self.obj_link(k); }
                    th
                } else { 0 };
                // §806 Output catalog object
                self.pdf_new_dict(OBJ_TYPE_OTHERS, 0, 1);
                let root = self.obj_ptr;
                self.pdf_print_ln_s(b"/Type /Catalog");
                self.pdf_indirect_ln(b"Pages", self.pdf_last_pages);
                if threads != 0 { self.pdf_indirect_ln(b"Threads", threads); }
                if outlines != 0 { self.pdf_indirect_ln(b"Outlines", outlines); }
                if names_tree != 0 { self.pdf_indirect_ln(b"Names", names_tree); }
                if self.pdf_catalog_toks != NULL {
                    self.pdf_print_toks_ln(self.pdf_catalog_toks);
                    self.delete_token_ref(self.pdf_catalog_toks);
                    self.pdf_catalog_toks = NULL;
                }
                if self.pdf_catalog_openaction != 0 { self.pdf_indirect_ln(b"OpenAction", self.pdf_catalog_openaction); }
                self.pdf_end_dict();
                if self.pdf_omit_info_dict() == 0 { self.pdf_print_info(); }
                if self.pdf_os_enable {
                    self.pdf_os_switch(true);
                    self.pdf_os_write_objstream();
                    self.pdf_flush();
                    self.pdf_os_switch(false);
                    self.pdfout_settle_for_good();
                    // §814 Cross-reference stream dictionary
                    self.pdf_new_dict(OBJ_TYPE_OTHERS, 0, 0);
                    let off = self.obj_offset(self.sys_obj_ptr);
                    let w = if off as f64 / 256.0 > 16777215.0 { 5 } else if off > 16777215 { 4 } else if off > 65535 { 3 } else { 2 };
                    self.main_free_objects();
                    self.pdf_print_ln_s(b"/Type /XRef");
                    self.pdf_print_s(b"/Index [0 ");
                    self.pdf_print_int(self.obj_ptr + 1);
                    self.pdf_print_ln_s(b"]");
                    self.pdf_int_entry_ln(b"Size", self.obj_ptr + 1);
                    self.pdf_print_s(b"/W [1 ");
                    self.pdf_print_int(w);
                    self.pdf_print_ln_s(b" 1]");
                    self.pdf_indirect_ln(b"Root", root);
                    if self.pdf_omit_info_dict() == 0 { self.pdf_indirect_ln(b"Info", self.obj_ptr - 1); }
                    self.main_pdf_trailer_common();
                    self.pdf_print_nl();
                    self.pdf_begin_stream();
                    for k in 0..=self.sys_obj_ptr {
                        if !self.is_obj_written(k) {
                            self.pdf_out(0); self.pdf_out_bytes(self.obj_link(k), w); self.pdf_out(255);
                        } else if self.obj_os_idx(k) == -1 {
                            self.pdf_out(1); self.pdf_out_bytes(self.obj_offset(k), w); self.pdf_out(0);
                        } else {
                            self.pdf_out(2); self.pdf_out_bytes(self.obj_offset(k), w); self.pdf_out(self.obj_os_idx(k));
                        }
                    }
                    self.pdf_end_stream();
                    self.pdf_flush();
                } else {
                    // §813 Output obj_tab & §815 trailer
                    self.pdfout_settle_for_good();
                    self.main_free_objects();
                    self.pdf_save_offset = self.pdf_offset();
                    self.pdf_print_ln_s(b"xref");
                    self.pdf_print_s(b"0 ");
                    self.pdf_print_int_ln(self.obj_ptr + 1);
                    self.pdf_print_fw_int(self.obj_link(0), 10);
                    self.pdf_print_ln_s(b" 65535 f ");
                    for k in 1..=self.obj_ptr {
                        if !self.is_obj_written(k) {
                            self.pdf_print_fw_int(self.obj_link(k), 10);
                            self.pdf_print_ln_s(b" 00000 f ");
                        } else {
                            self.pdf_print_fw_int(self.obj_offset(k), 10);
                            self.pdf_print_ln_s(b" 00000 n ");
                        }
                    }
                    self.pdf_print_ln_s(b"trailer");
                    self.pdf_print_s(b"<< ");
                    self.pdf_int_entry_ln(b"Size", self.sys_obj_ptr + 1);
                    self.pdf_indirect_ln(b"Root", root);
                    if self.pdf_omit_info_dict() == 0 { self.pdf_indirect_ln(b"Info", self.sys_obj_ptr); }
                    self.main_pdf_trailer_common();
                    self.pdf_print_ln_s(b" >>");
                }
                self.pdf_print_ln_s(b"startxref");
                self.pdf_print_int_ln(if self.pdf_os_enable { self.obj_offset(self.sys_obj_ptr) } else { self.pdf_save_offset });
                self.pdf_print_ln_s(b"%%EOF");
                self.pdf_flush();
                if self.session_on() {
                    if let Some(p) = self.pdf_out_file() { written = p.finish().is_ok(); }
                } else {
                    self.pdfout_write_file();
                    self.host.hv.outcache.publish();
                }
                self.print_nl_s(b"Output written on ");
                self.print_file_name(0, self.output_file_name, 0);
                self.print_s(b" (");
                self.print_int(self.total_pages);
                self.print_s(b" page");
                if self.total_pages != 1 { self.print_char(b's' as i32); }
                self.print_s(b", ");
                self.print_int(self.pdf_offset());
                self.print_s(b" bytes).");
            }
            self.libpdffinish();
            if self.fixed_pdf_draftmode == 0 {
                self.b_close(PDF_FILE);
                crate::prof_phase!("PDF closed");
            } else {
                self.pdf_warning(b"", b"\\pdfdraftmode enabled, not changing output pdf", true, true);
            }
        }
        written
    }

    /// §812 Build a linked list of free objects
    fn main_free_objects(&mut self) {
        let mut l = 0;
        self.set_obj_fresh(l);
        for k in 1..=self.sys_obj_ptr {
            if !self.is_obj_written(k) { self.set_obj_link(l, k); l = k; }
        }
        self.set_obj_link(l, 0);
    }

    /// §1515
    pub fn final_cleanup(&mut self) {
        self.pages_end_of_body();
        let c = self.cur_chr; // 0 for \end, 1 for \dump
        if c != 1 { self.set_new_line_char(-1); }
        if self.job_name == 0 { self.open_log_file(); }
        while self.input_ptr > 0 {
            if self.state() == TOKEN_LIST { self.end_token_list(); } else { self.end_file_reading(); }
        }
        while self.open_parens > 0 { self.print_s(b" )"); self.open_parens -= 1; }
        if self.cur_level > LEVEL_ONE {
            self.print_nl(b'(' as i32);
            self.print_esc_s(b"end occurred ");
            self.print_s(b"inside a group at level ");
            self.print_int(self.cur_level - LEVEL_ONE);
            self.print_char(b')' as i32);
            if self.eTeX_ex() { self.show_save_groups(); }
        }
        while self.cond_ptr != NULL {
            self.print_nl(b'(' as i32);
            self.print_esc_s(b"end occurred ");
            self.print_s(b"when ");
            self.print_cmd_chr(IF_TEST, self.cur_if);
            if self.if_line != 0 { self.print_s(b" on line "); self.print_int(self.if_line); }
            self.print_s(b" was incomplete)");
            self.if_line = self.if_line_field(self.cond_ptr);
            self.cur_if = self.subtype(self.cond_ptr);
            self.temp_ptr = self.cond_ptr;
            self.cond_ptr = self.link(self.cond_ptr);
            self.free_node(self.temp_ptr, IF_NODE_SIZE);
        }
        if self.history != SPOTLESS && (self.history == WARNING_ISSUED || self.interaction < ERROR_STOP_MODE) && self.selector == TERM_AND_LOG {
            self.selector = TERM_ONLY;
            self.print_nl_s(b"(see the transcript file for additional information)");
            self.selector = TERM_AND_LOG;
        }
        if c == 1 {
            if self.ini_version {
                for c in TOP_MARK_CODE..=SPLIT_BOT_MARK_CODE {
                    if self.cur_mark[c] != NULL { self.delete_token_ref(self.cur_mark[c]); }
                }
                if self.sa_mark() != NULL && self.do_marks(DESTROY_MARKS, 0, self.sa_mark()) { self.set_sa_mark(NULL); }
                for c in LAST_BOX_CODE..=VSPLIT_CODE { self.flush_node_list(self.disc_ptr[c]); }
                if self.last_glue != MAX_HALFWORD { self.delete_glue_ref(self.last_glue); }
                self.store_fmt_file();
                return;
            }
            self.print_nl_s(b"(\\dump is performed only by INITEX)");
        }
    }

    fn add_prims(&mut self, list: &[(&[u8], i32, i32)]) {
        for &(name, cmd, chr) in list { self.primitive(name, cmd, chr); }
    }

    fn add_prims_base(&mut self, cmd: i32, base: i32, list: &[(&[u8], i32)]) {
        for &(name, off) in list { self.primitive(name, cmd, base + off); }
    }

    fn freeze_last(&mut self, frozen: i32) {
        let s = self.text(self.cur_val);
        self.set_text(frozen, s);
        self.eqtb[frozen] = self.eqtb[self.cur_val];
    }

    /// §1516 (exact primitive registration order preserved for string pool / hash parity)
    pub fn init_prim(&mut self) {
        self.no_new_control_sequence = false;
        self.first = 0;
        // §244
        self.add_prims_base(ASSIGN_GLUE, GLUE_BASE, &[
            (b"lineskip", LINE_SKIP_CODE), (b"baselineskip", BASELINE_SKIP_CODE), (b"parskip", PAR_SKIP_CODE),
            (b"abovedisplayskip", ABOVE_DISPLAY_SKIP_CODE), (b"belowdisplayskip", BELOW_DISPLAY_SKIP_CODE),
            (b"abovedisplayshortskip", ABOVE_DISPLAY_SHORT_SKIP_CODE), (b"belowdisplayshortskip", BELOW_DISPLAY_SHORT_SKIP_CODE),
            (b"leftskip", LEFT_SKIP_CODE), (b"rightskip", RIGHT_SKIP_CODE), (b"topskip", TOP_SKIP_CODE),
            (b"splittopskip", SPLIT_TOP_SKIP_CODE), (b"tabskip", TAB_SKIP_CODE), (b"spaceskip", SPACE_SKIP_CODE),
            (b"xspaceskip", XSPACE_SKIP_CODE), (b"parfillskip", PAR_FILL_SKIP_CODE),
        ]);
        self.add_prims_base(ASSIGN_MU_GLUE, GLUE_BASE, &[
            (b"thinmuskip", THIN_MU_SKIP_CODE), (b"medmuskip", MED_MU_SKIP_CODE), (b"thickmuskip", THICK_MU_SKIP_CODE),
        ]);
        // §248
        self.add_prims_base(ASSIGN_TOKS, 0, &[
            (b"output", OUTPUT_ROUTINE_LOC), (b"everypar", EVERY_PAR_LOC), (b"everymath", EVERY_MATH_LOC),
            (b"everydisplay", EVERY_DISPLAY_LOC), (b"everyhbox", EVERY_HBOX_LOC), (b"everyvbox", EVERY_VBOX_LOC),
            (b"everyjob", EVERY_JOB_LOC), (b"everycr", EVERY_CR_LOC), (b"errhelp", ERR_HELP_LOC),
            (b"pdfpagesattr", PDF_PAGES_ATTR_LOC), (b"pdfpageattr", PDF_PAGE_ATTR_LOC),
            (b"pdfpageresources", PDF_PAGE_RESOURCES_LOC), (b"pdfpkmode", PDF_PK_MODE_LOC),
        ]);
        // §256
        self.add_prims_base(ASSIGN_INT, INT_BASE, &[
            (b"pretolerance", PRETOLERANCE_CODE), (b"tolerance", TOLERANCE_CODE), (b"linepenalty", LINE_PENALTY_CODE),
            (b"hyphenpenalty", HYPHEN_PENALTY_CODE), (b"exhyphenpenalty", EX_HYPHEN_PENALTY_CODE), (b"clubpenalty", CLUB_PENALTY_CODE),
            (b"widowpenalty", WIDOW_PENALTY_CODE), (b"displaywidowpenalty", DISPLAY_WIDOW_PENALTY_CODE), (b"brokenpenalty", BROKEN_PENALTY_CODE),
            (b"binoppenalty", BIN_OP_PENALTY_CODE), (b"relpenalty", REL_PENALTY_CODE), (b"predisplaypenalty", PRE_DISPLAY_PENALTY_CODE),
            (b"postdisplaypenalty", POST_DISPLAY_PENALTY_CODE), (b"interlinepenalty", INTER_LINE_PENALTY_CODE),
            (b"doublehyphendemerits", DOUBLE_HYPHEN_DEMERITS_CODE), (b"finalhyphendemerits", FINAL_HYPHEN_DEMERITS_CODE),
            (b"adjdemerits", ADJ_DEMERITS_CODE), (b"mag", MAG_CODE), (b"delimiterfactor", DELIMITER_FACTOR_CODE),
            (b"looseness", LOOSENESS_CODE), (b"time", TIME_CODE), (b"day", DAY_CODE), (b"month", MONTH_CODE), (b"year", YEAR_CODE),
            (b"showboxbreadth", SHOW_BOX_BREADTH_CODE), (b"showboxdepth", SHOW_BOX_DEPTH_CODE), (b"hbadness", HBADNESS_CODE),
            (b"vbadness", VBADNESS_CODE), (b"pausing", PAUSING_CODE), (b"tracingonline", TRACING_ONLINE_CODE),
            (b"tracingmacros", TRACING_MACROS_CODE), (b"tracingstats", TRACING_STATS_CODE), (b"tracingparagraphs", TRACING_PARAGRAPHS_CODE),
            (b"tracingpages", TRACING_PAGES_CODE), (b"tracingoutput", TRACING_OUTPUT_CODE), (b"tracinglostchars", TRACING_LOST_CHARS_CODE),
            (b"tracingcommands", TRACING_COMMANDS_CODE), (b"tracingrestores", TRACING_RESTORES_CODE), (b"uchyph", UC_HYPH_CODE),
            (b"outputpenalty", OUTPUT_PENALTY_CODE), (b"maxdeadcycles", MAX_DEAD_CYCLES_CODE), (b"hangafter", HANG_AFTER_CODE),
            (b"floatingpenalty", FLOATING_PENALTY_CODE), (b"globaldefs", GLOBAL_DEFS_CODE), (b"fam", CUR_FAM_CODE),
            (b"escapechar", ESCAPE_CHAR_CODE), (b"defaulthyphenchar", DEFAULT_HYPHEN_CHAR_CODE), (b"defaultskewchar", DEFAULT_SKEW_CHAR_CODE),
            (b"endlinechar", END_LINE_CHAR_CODE), (b"newlinechar", NEW_LINE_CHAR_CODE), (b"language", LANGUAGE_CODE),
            (b"lefthyphenmin", LEFT_HYPHEN_MIN_CODE), (b"righthyphenmin", RIGHT_HYPHEN_MIN_CODE), (b"holdinginserts", HOLDING_INSERTS_CODE),
            (b"errorcontextlines", ERROR_CONTEXT_LINES_CODE), (b"tracingstacklevels", TRACING_STACK_LEVELS_CODE),
        ]);
        self.primitive(b"partokenname", PARTOKEN_NAME, 0);
        self.add_prims_base(ASSIGN_INT, INT_BASE, &[
            (b"partokencontext", PARTOKEN_CONTEXT_CODE), (b"showstream", SHOW_STREAM_CODE), (b"pdfoutput", PDF_OUTPUT_CODE),
            (b"pdfcompresslevel", PDF_COMPRESS_LEVEL_CODE), (b"pdfobjcompresslevel", PDF_OBJCOMPRESSLEVEL_CODE),
            (b"pdfdecimaldigits", PDF_DECIMAL_DIGITS_CODE), (b"pdfmovechars", PDF_MOVE_CHARS_CODE),
            (b"pdfimageresolution", PDF_IMAGE_RESOLUTION_CODE), (b"pdfpkresolution", PDF_PK_RESOLUTION_CODE),
            (b"pdfuniqueresname", PDF_UNIQUE_RESNAME_CODE), (b"pdfoptionpdfminorversion", PDF_MINOR_VERSION_CODE),
            (b"pdfoptionalwaysusepdfpagebox", PDF_OPTION_ALWAYS_USE_PDFPAGEBOX_CODE),
            (b"pdfoptionpdfinclusionerrorlevel", PDF_OPTION_PDF_INCLUSION_ERRORLEVEL_CODE),
            (b"pdfmajorversion", PDF_MAJOR_VERSION_CODE), (b"pdfminorversion", PDF_MINOR_VERSION_CODE),
            (b"pdfforcepagebox", PDF_FORCE_PAGEBOX_CODE), (b"pdfpagebox", PDF_PAGEBOX_CODE),
            (b"pdfinclusionerrorlevel", PDF_INCLUSION_ERRORLEVEL_CODE), (b"pdfgamma", PDF_GAMMA_CODE),
            (b"pdfimagegamma", PDF_IMAGE_GAMMA_CODE), (b"pdfimagehicolor", PDF_IMAGE_HICOLOR_CODE),
            (b"pdfimageapplygamma", PDF_IMAGE_APPLY_GAMMA_CODE), (b"pdfadjustspacing", PDF_ADJUST_SPACING_CODE),
            (b"pdfprotrudechars", PDF_PROTRUDE_CHARS_CODE), (b"pdftracingfonts", PDF_TRACING_FONTS_CODE),
            (b"pdfadjustinterwordglue", PDF_ADJUST_INTERWORD_GLUE_CODE), (b"pdfprependkern", PDF_PREPEND_KERN_CODE),
            (b"pdfappendkern", PDF_APPEND_KERN_CODE), (b"pdfgentounicode", PDF_GEN_TOUNICODE_CODE),
            (b"pdfdraftmode", PDF_DRAFTMODE_CODE), (b"pdfinclusioncopyfonts", PDF_INCLUSION_COPY_FONT_CODE),
            (b"pdfsuppresswarningdupdest", PDF_SUPPRESS_WARNING_DUP_DEST_CODE), (b"pdfsuppresswarningdupmap", PDF_SUPPRESS_WARNING_DUP_MAP_CODE),
            (b"pdfsuppresswarningpagegroup", PDF_SUPPRESS_WARNING_PAGE_GROUP_CODE), (b"pdfinfoomitdate", PDF_INFO_OMIT_DATE_CODE),
            (b"pdfsuppressptexinfo", PDF_SUPPRESS_PTEX_INFO_CODE), (b"pdfomitcharset", PDF_OMIT_CHARSET_CODE),
            (b"pdfomitinfodict", PDF_OMIT_INFO_DICT_CODE), (b"pdfomitprocset", PDF_OMIT_PROCSET_CODE),
            (b"pdfptexuseunderscore", PDF_PTEX_USE_UNDERSCORE_CODE),
        ]);
        // §266
        self.add_prims_base(ASSIGN_DIMEN, DIMEN_BASE, &[
            (b"parindent", PAR_INDENT_CODE), (b"mathsurround", MATH_SURROUND_CODE), (b"lineskiplimit", LINE_SKIP_LIMIT_CODE),
            (b"hsize", HSIZE_CODE), (b"vsize", VSIZE_CODE), (b"maxdepth", MAX_DEPTH_CODE), (b"splitmaxdepth", SPLIT_MAX_DEPTH_CODE),
            (b"boxmaxdepth", BOX_MAX_DEPTH_CODE), (b"hfuzz", HFUZZ_CODE), (b"vfuzz", VFUZZ_CODE),
            (b"delimitershortfall", DELIMITER_SHORTFALL_CODE), (b"nulldelimiterspace", NULL_DELIMITER_SPACE_CODE),
            (b"scriptspace", SCRIPT_SPACE_CODE), (b"predisplaysize", PRE_DISPLAY_SIZE_CODE), (b"displaywidth", DISPLAY_WIDTH_CODE),
            (b"displayindent", DISPLAY_INDENT_CODE), (b"overfullrule", OVERFULL_RULE_CODE), (b"hangindent", HANG_INDENT_CODE),
            (b"hoffset", H_OFFSET_CODE), (b"voffset", V_OFFSET_CODE), (b"emergencystretch", EMERGENCY_STRETCH_CODE),
            (b"pdfhorigin", PDF_H_ORIGIN_CODE), (b"pdfvorigin", PDF_V_ORIGIN_CODE), (b"pdfpagewidth", PDF_PAGE_WIDTH_CODE),
            (b"pdfpageheight", PDF_PAGE_HEIGHT_CODE), (b"pdflinkmargin", PDF_LINK_MARGIN_CODE), (b"pdfdestmargin", PDF_DEST_MARGIN_CODE),
            (b"pdfthreadmargin", PDF_THREAD_MARGIN_CODE), (b"pdffirstlineheight", PDF_FIRST_LINE_HEIGHT_CODE),
            (b"pdflastlinedepth", PDF_LAST_LINE_DEPTH_CODE), (b"pdfeachlineheight", PDF_EACH_LINE_HEIGHT_CODE),
            (b"pdfeachlinedepth", PDF_EACH_LINE_DEPTH_CODE), (b"pdfignoreddimen", PDF_IGNORED_DIMEN_CODE), (b"pdfpxdimen", PDF_PX_DIMEN_CODE),
        ]);
        // §287
        self.add_prims(&[
            (b" ", EX_SPACE, 0), (b"/", ITAL_CORR, 0), (b"accent", ACCENT, 0), (b"advance", ADVANCE, 0),
            (b"afterassignment", AFTER_ASSIGNMENT, 0), (b"aftergroup", AFTER_GROUP, 0), (b"begingroup", BEGIN_GROUP, 0),
            (b"char", CHAR_NUM, 0), (b"csname", CS_NAME, 0), (b"delimiter", DELIM_NUM, 0), (b"divide", DIVIDE, 0),
            (b"endcsname", END_CS_NAME, 0), (b"endgroup", END_GROUP, 0),
        ]);
        self.freeze_last(FROZEN_END_GROUP);
        self.add_prims(&[
            (b"expandafter", EXPAND_AFTER, 0), (b"font", DEF_FONT, 0), (b"letterspacefont", LETTERSPACE_FONT, 0),
            (b"pdfcopyfont", PDF_COPY_FONT, 0), (b"fontdimen", ASSIGN_FONT_DIMEN, 0), (b"halign", HALIGN, 0),
            (b"hrule", HRULE, 0), (b"ignorespaces", IGNORE_SPACES, 0), (b"insert", INSERT, 0), (b"mark", MARK, 0),
            (b"mathaccent", MATH_ACCENT, 0), (b"mathchar", MATH_CHAR_NUM, 0), (b"mathchoice", MATH_CHOICE, 0),
            (b"multiply", MULTIPLY, 0), (b"noalign", NO_ALIGN, 0), (b"noboundary", NO_BOUNDARY, 0),
            (b"noexpand", NO_EXPAND, 0), (b"pdfprimitive", NO_EXPAND, 1), (b"nonscript", NON_SCRIPT, 0),
            (b"omit", OMIT, 0), (b"parshape", SET_SHAPE, PAR_SHAPE_LOC), (b"penalty", BREAK_PENALTY, 0),
            (b"prevgraf", SET_PREV_GRAF, 0), (b"radical", RADICAL, 0), (b"read", READ_TO_CS, 0), (b"relax", RELAX, 256),
        ]);
        self.freeze_last(FROZEN_RELAX);
        self.add_prims(&[
            (b"setbox", SET_BOX, 0), (b"the", THE, 0), (b"toks", TOKS_REGISTER, MEM_BOT), (b"vadjust", VADJUST, 0),
            (b"valign", VALIGN, 0), (b"vcenter", VCENTER, 0), (b"vrule", VRULE, 0),
        ]);
        // §356
        self.primitive(b"par", PAR_END, 256);
        self.par_loc = self.cur_val;
        self.par_token = CS_TOKEN_FLAG + self.par_loc;
        // §402, §410, §437, §442
        self.add_prims(&[
            (b"input", INPUT, 0), (b"endinput", INPUT, 1),
            (b"topmark", TOP_BOT_MARK, TOP_MARK_CODE), (b"firstmark", TOP_BOT_MARK, FIRST_MARK_CODE),
            (b"botmark", TOP_BOT_MARK, BOT_MARK_CODE), (b"splitfirstmark", TOP_BOT_MARK, SPLIT_FIRST_MARK_CODE),
            (b"splitbotmark", TOP_BOT_MARK, SPLIT_BOT_MARK_CODE),
            (b"count", REGISTER, MEM_BOT + INT_VAL), (b"dimen", REGISTER, MEM_BOT + DIMEN_VAL),
            (b"skip", REGISTER, MEM_BOT + GLUE_VAL), (b"muskip", REGISTER, MEM_BOT + MU_VAL),
            (b"spacefactor", SET_AUX, HMODE), (b"prevdepth", SET_AUX, VMODE),
            (b"deadcycles", SET_PAGE_INT, 0), (b"insertpenalties", SET_PAGE_INT, 1),
            (b"wd", SET_BOX_DIMEN, WIDTH_OFFSET), (b"ht", SET_BOX_DIMEN, HEIGHT_OFFSET), (b"dp", SET_BOX_DIMEN, DEPTH_OFFSET),
        ]);
        self.add_prims_base(LAST_ITEM, 0, &[
            (b"lastpenalty", INT_VAL), (b"lastkern", DIMEN_VAL), (b"lastskip", GLUE_VAL), (b"inputlineno", INPUT_LINE_NO_CODE),
            (b"badness", BADNESS_CODE), (b"pdftexversion", PDFTEX_VERSION_CODE), (b"pdflastobj", PDF_LAST_OBJ_CODE),
            (b"pdflastxform", PDF_LAST_XFORM_CODE), (b"pdflastximage", PDF_LAST_XIMAGE_CODE),
            (b"pdflastximagepages", PDF_LAST_XIMAGE_PAGES_CODE), (b"pdflastannot", PDF_LAST_ANNOT_CODE),
            (b"pdflastxpos", PDF_LAST_X_POS_CODE), (b"pdflastypos", PDF_LAST_Y_POS_CODE), (b"pdfretval", PDF_RETVAL_CODE),
            (b"pdflastximagecolordepth", PDF_LAST_XIMAGE_COLORDEPTH_CODE), (b"pdfelapsedtime", ELAPSED_TIME_CODE),
            (b"pdfshellescape", PDF_SHELL_ESCAPE_CODE), (b"pdfrandomseed", RANDOM_SEED_CODE), (b"pdflastlink", PDF_LAST_LINK_CODE),
        ]);
        // §494
        self.add_prims_base(CONVERT, 0, &[
            (b"number", NUMBER_CODE), (b"romannumeral", ROMAN_NUMERAL_CODE), (b"string", STRING_CODE), (b"meaning", MEANING_CODE),
            (b"fontname", FONT_NAME_CODE), (b"expanded", EXPANDED_CODE), (b"pdftexrevision", PDFTEX_REVISION_CODE),
            (b"pdftexbanner", PDFTEX_BANNER_CODE), (b"pdffontname", PDF_FONT_NAME_CODE), (b"pdffontobjnum", PDF_FONT_OBJNUM_CODE),
            (b"pdffontsize", PDF_FONT_SIZE_CODE), (b"pdfpageref", PDF_PAGE_REF_CODE), (b"leftmarginkern", LEFT_MARGIN_KERN_CODE),
            (b"rightmarginkern", RIGHT_MARGIN_KERN_CODE), (b"pdfxformname", PDF_XFORM_NAME_CODE),
            (b"pdfescapestring", PDF_ESCAPE_STRING_CODE), (b"pdfescapename", PDF_ESCAPE_NAME_CODE), (b"pdfescapehex", PDF_ESCAPE_HEX_CODE),
            (b"pdfunescapehex", PDF_UNESCAPE_HEX_CODE), (b"pdfcreationdate", PDF_CREATION_DATE_CODE),
            (b"pdffilemoddate", PDF_FILE_MOD_DATE_CODE), (b"pdffilesize", PDF_FILE_SIZE_CODE), (b"pdfmdfivesum", PDF_MDFIVE_SUM_CODE),
            (b"pdffiledump", PDF_FILE_DUMP_CODE), (b"pdfmatch", PDF_MATCH_CODE), (b"pdflastmatch", PDF_LAST_MATCH_CODE),
            (b"pdfstrcmp", PDF_STRCMP_CODE), (b"pdfcolorstackinit", PDF_COLORSTACK_INIT_CODE),
            (b"pdfuniformdeviate", UNIFORM_DEVIATE_CODE), (b"pdfnormaldeviate", NORMAL_DEVIATE_CODE),
            (b"jobname", JOB_NAME_CODE), (b"pdfinsertht", PDF_INSERT_HT_CODE), (b"pdfximagebbox", PDF_XIMAGE_BBOX_CODE),
        ]);
        // §513, §517, §579, §956
        self.add_prims_base(IF_TEST, 0, &[
            (b"if", IF_CHAR_CODE), (b"ifcat", IF_CAT_CODE), (b"ifnum", IF_INT_CODE), (b"ifdim", IF_DIM_CODE),
            (b"ifodd", IF_ODD_CODE), (b"ifvmode", IF_VMODE_CODE), (b"ifhmode", IF_HMODE_CODE), (b"ifmmode", IF_MMODE_CODE),
            (b"ifinner", IF_INNER_CODE), (b"ifvoid", IF_VOID_CODE), (b"ifhbox", IF_HBOX_CODE), (b"ifvbox", IF_VBOX_CODE),
            (b"ifx", IFX_CODE), (b"ifeof", IF_EOF_CODE), (b"iftrue", IF_TRUE_CODE), (b"iffalse", IF_FALSE_CODE),
            (b"ifcase", IF_CASE_CODE), (b"ifpdfprimitive", IF_PDFPRIMITIVE_CODE),
        ]);
        self.primitive(b"fi", FI_OR_ELSE, FI_CODE);
        self.freeze_last(FROZEN_FI);
        self.add_prims(&[(b"or", FI_OR_ELSE, OR_CODE), (b"else", FI_OR_ELSE, ELSE_CODE), (b"nullfont", SET_FONT, NULL_FONT)]);
        self.freeze_last(FROZEN_NULL_FONT);
        self.add_prims(&[(b"span", TAB_MARK, SPAN_CODE), (b"cr", CAR_RET, CR_CODE)]);
        self.freeze_last(FROZEN_CR);
        self.primitive(b"crcr", CAR_RET, CR_CR_CODE);
        self.set_text(FROZEN_END_TEMPLATE, S_ENDTEMPLATE);
        self.set_text(FROZEN_ENDV, S_ENDTEMPLATE);
        self.set_eq_type(FROZEN_ENDV, ENDV);
        self.set_equiv(FROZEN_ENDV, NULL_LIST);
        self.set_eq_level(FROZEN_ENDV, LEVEL_ONE);
        self.eqtb[FROZEN_END_TEMPLATE] = self.eqtb[FROZEN_ENDV];
        self.set_eq_type(FROZEN_END_TEMPLATE, END_TEMPLATE);
        // §1160..§1366
        self.add_prims(&[
            (b"pagegoal", SET_PAGE_DIMEN, 0), (b"pagetotal", SET_PAGE_DIMEN, 1), (b"pagestretch", SET_PAGE_DIMEN, 2),
            (b"pagefilstretch", SET_PAGE_DIMEN, 3), (b"pagefillstretch", SET_PAGE_DIMEN, 4), (b"pagefilllstretch", SET_PAGE_DIMEN, 5),
            (b"pageshrink", SET_PAGE_DIMEN, 6), (b"pagedepth", SET_PAGE_DIMEN, 7),
            (b"end", STOP, 0), (b"dump", STOP, 1),
            (b"hskip", HSKIP, SKIP_CODE), (b"hfil", HSKIP, FIL_CODE), (b"hfill", HSKIP, FILL_CODE),
            (b"hss", HSKIP, SS_CODE), (b"hfilneg", HSKIP, FIL_NEG_CODE),
            (b"vskip", VSKIP, SKIP_CODE), (b"vfil", VSKIP, FIL_CODE), (b"vfill", VSKIP, FILL_CODE),
            (b"vss", VSKIP, SS_CODE), (b"vfilneg", VSKIP, FIL_NEG_CODE),
            (b"mskip", MSKIP, MSKIP_CODE), (b"kern", KERN, EXPLICIT), (b"mkern", MKERN, MU_GLUE),
            (b"moveleft", HMOVE, 1), (b"moveright", HMOVE, 0), (b"raise", VMOVE, 1), (b"lower", VMOVE, 0),
            (b"box", MAKE_BOX, BOX_CODE), (b"copy", MAKE_BOX, COPY_CODE), (b"lastbox", MAKE_BOX, LAST_BOX_CODE),
            (b"vsplit", MAKE_BOX, VSPLIT_CODE), (b"vtop", MAKE_BOX, VTOP_CODE),
            (b"vbox", MAKE_BOX, VTOP_CODE + VMODE), (b"hbox", MAKE_BOX, VTOP_CODE + HMODE),
            (b"shipout", LEADER_SHIP, A_LEADERS - 1), (b"leaders", LEADER_SHIP, A_LEADERS),
            (b"cleaders", LEADER_SHIP, C_LEADERS), (b"xleaders", LEADER_SHIP, X_LEADERS),
            (b"indent", START_PAR, 1), (b"noindent", START_PAR, 0), (b"quitvmode", START_PAR, 2),
            (b"unpenalty", REMOVE_ITEM, PENALTY_NODE), (b"unkern", REMOVE_ITEM, KERN_NODE), (b"unskip", REMOVE_ITEM, GLUE_NODE),
            (b"unhbox", UN_HBOX, BOX_CODE), (b"unhcopy", UN_HBOX, COPY_CODE), (b"unvbox", UN_VBOX, BOX_CODE), (b"unvcopy", UN_VBOX, COPY_CODE),
            (b"-", DISCRETIONARY, 1), (b"discretionary", DISCRETIONARY, 0), (b"eqno", EQ_NO, 0), (b"leqno", EQ_NO, 1),
            (b"mathord", MATH_COMP, ORD_NOAD), (b"mathop", MATH_COMP, OP_NOAD), (b"mathbin", MATH_COMP, BIN_NOAD),
            (b"mathrel", MATH_COMP, REL_NOAD), (b"mathopen", MATH_COMP, OPEN_NOAD), (b"mathclose", MATH_COMP, CLOSE_NOAD),
            (b"mathpunct", MATH_COMP, PUNCT_NOAD), (b"mathinner", MATH_COMP, INNER_NOAD),
            (b"underline", MATH_COMP, UNDER_NOAD), (b"overline", MATH_COMP, OVER_NOAD),
            (b"displaylimits", LIMIT_SWITCH, NORMAL), (b"limits", LIMIT_SWITCH, LIMITS), (b"nolimits", LIMIT_SWITCH, NO_LIMITS),
            (b"displaystyle", MATH_STYLE, DISPLAY_STYLE), (b"textstyle", MATH_STYLE, TEXT_STYLE),
            (b"scriptstyle", MATH_STYLE, SCRIPT_STYLE), (b"scriptscriptstyle", MATH_STYLE, SCRIPT_SCRIPT_STYLE),
            (b"above", ABOVE, ABOVE_CODE), (b"over", ABOVE, OVER_CODE), (b"atop", ABOVE, ATOP_CODE),
            (b"abovewithdelims", ABOVE, DELIMITED_CODE + ABOVE_CODE), (b"overwithdelims", ABOVE, DELIMITED_CODE + OVER_CODE),
            (b"atopwithdelims", ABOVE, DELIMITED_CODE + ATOP_CODE),
            (b"left", LEFT_RIGHT, LEFT_NOAD), (b"right", LEFT_RIGHT, RIGHT_NOAD),
        ]);
        self.freeze_last(FROZEN_RIGHT);
        // §1386..§1524
        self.add_prims(&[
            (b"long", PREFIX, 1), (b"outer", PREFIX, 2), (b"global", PREFIX, 4),
            (b"def", DEF, 0), (b"gdef", DEF, 1), (b"edef", DEF, 2), (b"xdef", DEF, 3),
            (b"let", LET, NORMAL), (b"futurelet", LET, NORMAL + 1),
            (b"chardef", SHORTHAND_DEF, CHAR_DEF_CODE), (b"mathchardef", SHORTHAND_DEF, MATH_CHAR_DEF_CODE),
            (b"countdef", SHORTHAND_DEF, COUNT_DEF_CODE), (b"dimendef", SHORTHAND_DEF, DIMEN_DEF_CODE),
            (b"skipdef", SHORTHAND_DEF, SKIP_DEF_CODE), (b"muskipdef", SHORTHAND_DEF, MU_SKIP_DEF_CODE),
            (b"toksdef", SHORTHAND_DEF, TOKS_DEF_CODE),
            (b"catcode", DEF_CODE, CAT_CODE_BASE), (b"mathcode", DEF_CODE, MATH_CODE_BASE), (b"lccode", DEF_CODE, LC_CODE_BASE),
            (b"uccode", DEF_CODE, UC_CODE_BASE), (b"sfcode", DEF_CODE, SF_CODE_BASE), (b"delcode", DEF_CODE, DEL_CODE_BASE),
            (b"textfont", DEF_FAMILY, MATH_FONT_BASE), (b"scriptfont", DEF_FAMILY, MATH_FONT_BASE + SCRIPT_SIZE),
            (b"scriptscriptfont", DEF_FAMILY, MATH_FONT_BASE + SCRIPT_SCRIPT_SIZE),
            (b"hyphenation", HYPH_DATA, 0), (b"patterns", HYPH_DATA, 1),
            (b"hyphenchar", ASSIGN_FONT_INT, 0), (b"skewchar", ASSIGN_FONT_INT, 1),
            (b"lpcode", ASSIGN_FONT_INT, LP_CODE_BASE), (b"rpcode", ASSIGN_FONT_INT, RP_CODE_BASE),
            (b"efcode", ASSIGN_FONT_INT, EF_CODE_BASE), (b"tagcode", ASSIGN_FONT_INT, TAG_CODE),
            (b"knbscode", ASSIGN_FONT_INT, KN_BS_CODE_BASE), (b"stbscode", ASSIGN_FONT_INT, ST_BS_CODE_BASE),
            (b"shbscode", ASSIGN_FONT_INT, SH_BS_CODE_BASE), (b"knbccode", ASSIGN_FONT_INT, KN_BC_CODE_BASE),
            (b"knaccode", ASSIGN_FONT_INT, KN_AC_CODE_BASE), (b"pdfnoligatures", ASSIGN_FONT_INT, NO_LIG_CODE),
            (b"batchmode", SET_INTERACTION, BATCH_MODE), (b"nonstopmode", SET_INTERACTION, NONSTOP_MODE),
            (b"scrollmode", SET_INTERACTION, SCROLL_MODE), (b"errorstopmode", SET_INTERACTION, ERROR_STOP_MODE),
            (b"openin", IN_STREAM, 1), (b"closein", IN_STREAM, 0), (b"message", MESSAGE, 0), (b"errmessage", MESSAGE, 1),
            (b"lowercase", CASE_SHIFT, LC_CODE_BASE), (b"uppercase", CASE_SHIFT, UC_CODE_BASE),
            (b"show", XRAY, SHOW_CODE), (b"showbox", XRAY, SHOW_BOX_CODE), (b"showthe", XRAY, SHOW_THE_CODE),
            (b"showlists", XRAY, SHOW_LISTS_CODE),
            (b"openout", EXTENSION, OPEN_NODE), (b"write", EXTENSION, WRITE_NODE),
        ]);
        self.write_loc = self.cur_val;
        self.add_prims(&[(b"closeout", EXTENSION, CLOSE_NODE), (b"special", EXTENSION, SPECIAL_NODE)]);
        self.freeze_last(FROZEN_SPECIAL);
        self.add_prims_base(EXTENSION, 0, &[
            (b"immediate", IMMEDIATE_CODE), (b"setlanguage", SET_LANGUAGE_CODE), (b"pdfliteral", PDF_LITERAL_NODE),
            (b"pdfcolorstack", PDF_COLORSTACK_NODE), (b"pdfsetmatrix", PDF_SETMATRIX_NODE), (b"pdfsave", PDF_SAVE_NODE),
            (b"pdfrestore", PDF_RESTORE_NODE), (b"pdfobj", PDF_OBJ_CODE), (b"pdfrefobj", PDF_REFOBJ_NODE),
            (b"pdfxform", PDF_XFORM_CODE), (b"pdfrefxform", PDF_REFXFORM_NODE), (b"pdfximage", PDF_XIMAGE_CODE),
            (b"pdfrefximage", PDF_REFXIMAGE_NODE), (b"pdfannot", PDF_ANNOT_NODE), (b"pdfstartlink", PDF_START_LINK_NODE),
            (b"pdfendlink", PDF_END_LINK_NODE), (b"pdfoutline", PDF_OUTLINE_CODE), (b"pdfdest", PDF_DEST_NODE),
            (b"pdfthread", PDF_THREAD_NODE), (b"pdfstartthread", PDF_START_THREAD_NODE), (b"pdfendthread", PDF_END_THREAD_NODE),
            (b"pdfsavepos", PDF_SAVE_POS_NODE), (b"pdfsnaprefpoint", PDF_SNAP_REF_POINT_NODE), (b"pdfsnapy", PDF_SNAPY_NODE),
            (b"pdfsnapycomp", PDF_SNAPY_COMP_NODE), (b"pdfinfo", PDF_INFO_CODE), (b"pdfcatalog", PDF_CATALOG_CODE),
            (b"pdfnames", PDF_NAMES_CODE), (b"pdfincludechars", PDF_INCLUDE_CHARS_CODE), (b"pdffontattr", PDF_FONT_ATTR_CODE),
            (b"pdfmapfile", PDF_MAP_FILE_CODE), (b"pdfmapline", PDF_MAP_LINE_CODE), (b"pdftrailer", PDF_TRAILER_CODE),
            (b"pdftrailerid", PDF_TRAILER_ID_CODE), (b"pdfresettimer", RESET_TIMER_CODE), (b"pdfsetrandomseed", SET_RANDOM_SEED_CODE),
            (b"pdffontexpand", PDF_FONT_EXPAND_CODE), (b"pdfglyphtounicode", PDF_GLYPH_TO_UNICODE_CODE),
            (b"pdfnobuiltintounicode", PDF_NOBUILTIN_TOUNICODE_CODE), (b"pdfinterwordspaceon", PDF_INTERWORD_SPACE_ON_NODE),
            (b"pdfinterwordspaceoff", PDF_INTERWORD_SPACE_OFF_NODE), (b"pdffakespace", PDF_FAKE_SPACE_NODE),
            (b"pdfrunninglinkoff", PDF_RUNNING_LINK_OFF_NODE), (b"pdfrunninglinkon", PDF_RUNNING_LINK_ON_NODE),
            (b"pdfspacefont", PDF_SPACE_FONT_CODE),
        ]);
        self.primitive(b"synctex", ASSIGN_INT, INT_BASE + SYNCTEX_CODE);
        self.no_new_control_sequence = true;
    }

    /// §1649-§1864 Generate all eTeX primitives, in §1648.
    fn main_etex_primitives(&mut self) {
        self.add_prims(&[
            (b"lastnodetype", LAST_ITEM, LAST_NODE_TYPE_CODE), (b"eTeXversion", LAST_ITEM, ETEX_VERSION_CODE),
            (b"eTeXrevision", CONVERT, ETEX_REVISION_CODE), (b"everyeof", ASSIGN_TOKS, EVERY_EOF_LOC),
            (b"tracingassigns", ASSIGN_INT, INT_BASE + TRACING_ASSIGNS_CODE), (b"tracinggroups", ASSIGN_INT, INT_BASE + TRACING_GROUPS_CODE),
            (b"tracingifs", ASSIGN_INT, INT_BASE + TRACING_IFS_CODE), (b"tracingscantokens", ASSIGN_INT, INT_BASE + TRACING_SCAN_TOKENS_CODE),
            (b"tracingnesting", ASSIGN_INT, INT_BASE + TRACING_NESTING_CODE),
            (b"predisplaydirection", ASSIGN_INT, INT_BASE + PRE_DISPLAY_DIRECTION_CODE),
            (b"lastlinefit", ASSIGN_INT, INT_BASE + LAST_LINE_FIT_CODE), (b"savingvdiscards", ASSIGN_INT, INT_BASE + SAVING_VDISCARDS_CODE),
            (b"savinghyphcodes", ASSIGN_INT, INT_BASE + SAVING_HYPH_CODES_CODE),
            (b"ignoreprimitiveerror", ASSIGN_INT, INT_BASE + IGNORE_PRIMITIVE_ERROR_CODE),
            (b"currentgrouplevel", LAST_ITEM, CURRENT_GROUP_LEVEL_CODE), (b"currentgrouptype", LAST_ITEM, CURRENT_GROUP_TYPE_CODE),
            (b"currentiflevel", LAST_ITEM, CURRENT_IF_LEVEL_CODE), (b"currentiftype", LAST_ITEM, CURRENT_IF_TYPE_CODE),
            (b"currentifbranch", LAST_ITEM, CURRENT_IF_BRANCH_CODE),
            (b"fontcharwd", LAST_ITEM, FONT_CHAR_WD_CODE), (b"fontcharht", LAST_ITEM, FONT_CHAR_HT_CODE),
            (b"fontchardp", LAST_ITEM, FONT_CHAR_DP_CODE), (b"fontcharic", LAST_ITEM, FONT_CHAR_IC_CODE),
            (b"parshapelength", LAST_ITEM, PAR_SHAPE_LENGTH_CODE), (b"parshapeindent", LAST_ITEM, PAR_SHAPE_INDENT_CODE),
            (b"parshapedimen", LAST_ITEM, PAR_SHAPE_DIMEN_CODE),
            (b"showgroups", XRAY, SHOW_GROUPS), (b"showtokens", XRAY, SHOW_TOKENS),
            (b"unexpanded", THE, 1), (b"detokenize", THE, SHOW_TOKENS), (b"showifs", XRAY, SHOW_IFS),
            (b"interactionmode", SET_PAGE_INT, 2), (b"middle", LEFT_RIGHT, MIDDLE_NOAD),
            (b"TeXXeTstate", ASSIGN_INT, ETEX_STATE_BASE + TEXXET_CODE),
            (b"beginL", VALIGN, BEGIN_L_CODE), (b"endL", VALIGN, END_L_CODE), (b"beginR", VALIGN, BEGIN_R_CODE), (b"endR", VALIGN, END_R_CODE),
            (b"scantokens", INPUT, 2), (b"readline", READ_TO_CS, 1), (b"unless", EXPAND_AFTER, 1),
            (b"ifdefined", IF_TEST, IF_DEF_CODE), (b"ifcsname", IF_TEST, IF_CS_CODE), (b"iffontchar", IF_TEST, IF_FONT_CHAR_CODE),
            (b"ifincsname", IF_TEST, IF_IN_CSNAME_CODE), (b"ifpdfabsnum", IF_TEST, IF_PDFABS_NUM_CODE), (b"ifpdfabsdim", IF_TEST, IF_PDFABS_DIM_CODE),
            (b"protected", PREFIX, 8),
            (b"numexpr", LAST_ITEM, ETEX_EXPR - INT_VAL + INT_VAL), (b"dimexpr", LAST_ITEM, ETEX_EXPR - INT_VAL + DIMEN_VAL),
            (b"glueexpr", LAST_ITEM, ETEX_EXPR - INT_VAL + GLUE_VAL), (b"muexpr", LAST_ITEM, ETEX_EXPR - INT_VAL + MU_VAL),
            (b"gluestretchorder", LAST_ITEM, GLUE_STRETCH_ORDER_CODE), (b"glueshrinkorder", LAST_ITEM, GLUE_SHRINK_ORDER_CODE),
            (b"gluestretch", LAST_ITEM, GLUE_STRETCH_CODE), (b"glueshrink", LAST_ITEM, GLUE_SHRINK_CODE),
            (b"mutoglue", LAST_ITEM, MU_TO_GLUE_CODE), (b"gluetomu", LAST_ITEM, GLUE_TO_MU_CODE),
            (b"marks", MARK, MARKS_CODE), (b"topmarks", TOP_BOT_MARK, TOP_MARK_CODE + MARKS_CODE),
            (b"firstmarks", TOP_BOT_MARK, FIRST_MARK_CODE + MARKS_CODE), (b"botmarks", TOP_BOT_MARK, BOT_MARK_CODE + MARKS_CODE),
            (b"splitfirstmarks", TOP_BOT_MARK, SPLIT_FIRST_MARK_CODE + MARKS_CODE),
            (b"splitbotmarks", TOP_BOT_MARK, SPLIT_BOT_MARK_CODE + MARKS_CODE),
            (b"pagediscards", UN_VBOX, LAST_BOX_CODE), (b"splitdiscards", UN_VBOX, VSPLIT_CODE),
            (b"interlinepenalties", SET_SHAPE, INTER_LINE_PENALTIES_LOC), (b"clubpenalties", SET_SHAPE, CLUB_PENALTIES_LOC),
            (b"widowpenalties", SET_SHAPE, WIDOW_PENALTIES_LOC), (b"displaywidowpenalties", SET_SHAPE, DISPLAY_WIDOW_PENALTIES_LOC),
        ]);
    }

    /// External: utils.c `makepdftexbanner`, sets `pdftex_banner` once.
    pub fn make_pdftex_banner(&mut self) {
        if self.v_main.pdftex_banner_init { return; }
        self.str_room((BANNER.len() + VERSION_STRING.len() + 1 + KPATHSEA_VERSION_STRING.len()) as i32);
        for &c in BANNER { self.append_char(c as i32); }
        for &c in VERSION_STRING { self.append_char(c as i32); }
        self.append_char(b' ' as i32);
        for &c in KPATHSEA_VERSION_STRING { self.append_char(c as i32); }
        self.pdftex_banner = self.make_string();
        self.v_main.pdftex_banner_init = true;
    }

    /// External: texmfmp.c `readtcxfile`. Finds the file and installs `cp227.tcx`.
    pub fn read_tcx_file(&mut self) {
        let Some(name) = self.host.translate_filename.take() else { return; };
        let name = if rstex_kpse::names::find_suffix(&name).is_none() { [&name[..], b".tcx"].concat() } else { name };
        let Some(found) = self.host.world.lookup(&name, rstex_kpse::KPSE_WEB2C_FORMAT, true) else { return; };
        self.host.translate_filename = Some(found);
        self.main_install_cp227();
    }

    /// `cp227.tcx`: 0x09..=0x0b and 0x80..=0xff are printable and identity-mapped.
    fn main_install_cp227(&mut self) {
        for c in (0x09..=0x0b).chain(0x80..=0xff) {
            self.xord.put(c, c); self.xchr.put(c, c); self.xprn.put(c, 1);
        }
        self.xord_changed();
    }
}
