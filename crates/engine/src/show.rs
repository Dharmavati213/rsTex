//! §191-216 Part 12: displaying boxes, whatsits (§1603), e-TeX (§1704), and mlists (§866-873).
#![forbid(unsafe_code)]
#![deny(unreachable_patterns, unused_variables)]
#![allow(non_snake_case, unused_mut, unused_imports)]

use crate::access::*;
use crate::consts::*;
use crate::host::*;
use crate::raw::*;
use crate::state::*;

impl Tex {
    /// §192
    pub fn print_font_identifier(&mut self, f: i32) {
        let id = if self.pdf_font_blink[f] == NULL_FONT { f } else { self.pdf_font_blink[f] };
        self.print_esc(self.font_id_text(id));
        if self.pdf_tracing_fonts() > 0 {
            self.print_s(b" ("); self.print(self.font_name[f]);
            if self.font_size[f] != self.font_dsize[f] {
                self.print(b'@' as i32); self.print_scaled(self.font_size[f]); self.print_s(b"pt");
            }
            self.print(b')' as i32);
        } else if self.pdf_font_expand_ratio[f] != 0 {
            self.print_s(b" (");
            if self.pdf_font_expand_ratio[f] > 0 { self.print(b'+' as i32); }
            self.print_int(self.pdf_font_expand_ratio[f]);
            self.print(b')' as i32);
        }
    }

    /// §192
    pub fn short_display(&mut self, mut p: i32) {
        while p > MEM_MIN {
            if self.is_char_node(p) {
                if p <= self.mem_end {
                    if self.font(p) != self.font_in_short_display {
                        if self.font(p) > self.font_max { self.print_char(b'*' as i32); } else { self.print_font_identifier(self.font(p)); }
                        self.print_char(b' ' as i32);
                        self.font_in_short_display = self.font(p);
                    }
                    self.print(self.character(p));
                }
            } else {
                match self.ty(p) {
                    HLIST_NODE | VLIST_NODE | INS_NODE | WHATSIT_NODE | MARK_NODE | ADJUST_NODE | UNSET_NODE => self.print_s(b"[]"),
                    RULE_NODE => self.print_char(b'|' as i32),
                    GLUE_NODE => if self.glue_ptr(p) != ZERO_GLUE { self.print_char(b' ' as i32); }
                    MATH_NODE => if self.subtype(p) >= L_CODE { self.print_s(b"[]"); } else { self.print_char(b'$' as i32); }
                    LIGATURE_NODE => self.short_display(self.lig_ptr(p)),
                    DISC_NODE => {
                        self.short_display(self.pre_break(p));
                        self.short_display(self.post_break(p));
                        let mut n = self.replace_count(p);
                        while n > 0 { if self.link(p) != NULL { p = self.link(p); } n -= 1; }
                    }
                    _ => {}
                }
            }
            p = self.link(p);
        }
    }

    /// §194
    pub fn print_font_and_char(&mut self, p: i32) {
        if p > self.mem_end {
            self.print_esc_s(b"CLOBBERED.");
        } else {
            if self.font(p) > self.font_max { self.print_char(b'*' as i32); } else { self.print_font_identifier(self.font(p)); }
            self.print_char(b' ' as i32); self.print(self.character(p));
        }
    }

    /// §194
    pub fn print_mark(&mut self, p: i32) {
        self.print_char(b'{' as i32);
        if p <= 0 || p >= self.toks_top { self.print_esc_s(b"CLOBBERED."); } else { self.show_token_list(p + 1, NULL, self.max_print_line - 10); }
        self.print_char(b'}' as i32);
    }

    /// §194
    pub fn print_rule_dimen(&mut self, d: i32) {
        if self.is_running(d) { self.print_char(b'*' as i32); } else { self.print_scaled(d); }
    }

    /// §195
    pub fn print_glue(&mut self, d: i32, mut order: i32, s: &[u8]) {
        self.print_scaled(d);
        if order < NORMAL || order > FILLL { self.print_s(b"foul"); }
        else if order > NORMAL { self.print_s(b"fil"); while order > FIL { self.print_char(b'l' as i32); order -= 1; } }
        else if !s.is_empty() { self.print_s(s); }
    }

    /// §196
    pub fn print_spec(&mut self, p: i32, s: &[u8]) {
        if p < MEM_MIN || p >= self.lo_mem_max {
            self.print_char(b'*' as i32);
        } else {
            self.print_scaled(self.width(p));
            if !s.is_empty() { self.print_s(s); }
            if self.stretch(p) != 0 { self.print_s(b" plus "); self.print_glue(self.stretch(p), self.stretch_order(p), s); }
            if self.shrink(p) != 0 { self.print_s(b" minus "); self.print_glue(self.shrink(p), self.shrink_order(p), s); }
        }
    }

    fn show_scaled_dims(&mut self, h: i32, d: i32, w: i32) {
        self.print_scaled(h); self.print_char(b'+' as i32); self.print_scaled(d); self.print_s(b")x"); self.print_scaled(w);
    }

    fn show_rule_dims(&mut self, h: i32, d: i32, w: i32) {
        self.print_rule_dimen(h); self.print_char(b'+' as i32); self.print_rule_dimen(d); self.print_s(b")x"); self.print_rule_dimen(w);
    }

    /// §1601
    fn show_pdf_rule_spec(&mut self, p: i32) {
        self.print(b'(' as i32);
        self.show_rule_dims(self.pdf_height(p), self.pdf_depth(p), self.pdf_width(p));
    }

    fn show_named_or_num(&mut self, named: bool, id: i32, name_s: &[u8], num_s: &[u8]) {
        if named { self.print_s(name_s); self.print_mark(id); } else { self.print_s(num_s); self.print_int(id); }
    }

    /// §1603
    fn show_whatsit(&mut self, p: i32) {
        match self.subtype(p) {
            OPEN_NODE => {
                self.print_write_whatsit(b"openout", p); self.print_char(b'=' as i32);
                self.print_file_name(self.open_name(p), self.open_area(p), self.open_ext(p));
            }
            WRITE_NODE => { self.print_write_whatsit(b"write", p); self.print_mark(self.write_tokens(p)); }
            CLOSE_NODE => self.print_write_whatsit(b"closeout", p),
            SPECIAL_NODE => { self.print_esc_s(b"special"); self.print_mark(self.write_tokens(p)); }
            LATESPECIAL_NODE => { self.print_esc_s(b"special"); self.print_s(b" shipout"); self.print_mark(self.write_tokens(p)); }
            LANGUAGE_NODE => {
                self.print_esc_s(b"setlanguage"); self.print_int(self.what_lang(p));
                self.print_s(b" (hyphenmin "); self.print_int(self.what_lhm(p));
                self.print_char(b',' as i32); self.print_int(self.what_rhm(p)); self.print_char(b')' as i32);
            }
            PDF_LITERAL_NODE | PDF_LATELITERAL_NODE => {
                self.print_esc_s(b"pdfliteral");
                if self.subtype(p) == PDF_LATELITERAL_NODE { self.print_s(b" shipout"); }
                match self.pdf_literal_mode(p) {
                    SET_ORIGIN => {}
                    DIRECT_PAGE => self.print_s(b" page"),
                    DIRECT_ALWAYS => self.print_s(b" direct"),
                    _ => self.confusion(b"literal2"),
                }
                self.print_mark(self.pdf_literal_data(p));
            }
            PDF_COLORSTACK_NODE => {
                self.print_esc_s(b"pdfcolorstack "); self.print_int(self.pdf_colorstack_stack(p));
                match self.pdf_colorstack_cmd(p) {
                    COLORSTACK_SET => self.print_s(b" set "),
                    COLORSTACK_PUSH => self.print_s(b" push "),
                    COLORSTACK_POP => self.print_s(b" pop"),
                    COLORSTACK_CURRENT => self.print_s(b" current"),
                    _ => self.confusion(b"pdfcolorstack"),
                }
                if self.pdf_colorstack_cmd(p) <= COLORSTACK_DATA { self.print_mark(self.pdf_colorstack_data(p)); }
            }
            PDF_SETMATRIX_NODE => { self.print_esc_s(b"pdfsetmatrix"); self.print_mark(self.pdf_setmatrix_data(p)); }
            PDF_SAVE_NODE => self.print_esc_s(b"pdfsave"),
            PDF_RESTORE_NODE => self.print_esc_s(b"pdfrestore"),
            PDF_REFOBJ_NODE => {
                let n = self.pdf_obj_objnum(p);
                self.print_esc_s(b"pdfrefobj");
                if self.obj_obj_is_stream(n) > 0 {
                    if self.obj_obj_stream_attr(n) != NULL { self.print_s(b" attr"); self.print_mark(self.obj_obj_stream_attr(n)); }
                    self.print_s(b" stream");
                }
                if self.obj_obj_is_file(n) > 0 { self.print_s(b" file"); }
                self.print_mark(self.obj_obj_data(n));
            }
            PDF_REFXFORM_NODE => {
                let n = self.pdf_xform_objnum(p);
                self.print_esc_s(b"pdfrefxform"); self.print(b'(' as i32);
                self.show_scaled_dims(self.obj_xform_height(n), self.obj_xform_depth(n), self.obj_xform_width(n));
            }
            PDF_REFXIMAGE_NODE => {
                let n = self.pdf_ximage_objnum(p);
                self.print_esc_s(b"pdfrefximage"); self.print(b'(' as i32);
                self.show_scaled_dims(self.obj_ximage_height(n), self.obj_ximage_depth(n), self.obj_ximage_width(n));
            }
            PDF_ANNOT_NODE => { self.print_esc_s(b"pdfannot"); self.show_pdf_rule_spec(p); self.print_mark(self.pdf_annot_data(p)); }
            PDF_START_LINK_NODE => {
                self.print_esc_s(b"pdfstartlink"); self.show_pdf_rule_spec(p);
                if self.pdf_link_attr(p) != NULL { self.print_s(b" attr"); self.print_mark(self.pdf_link_attr(p)); }
                self.print_s(b" action");
                let a = self.pdf_link_action(p);
                if self.pdf_action_type(a) == PDF_ACTION_USER {
                    self.print_s(b" user"); self.print_mark(self.pdf_action_user_tokens(a));
                } else {
                    if self.pdf_action_file(a) != NULL { self.print_s(b" file"); self.print_mark(self.pdf_action_file(a)); }
                    match self.pdf_action_type(a) {
                        PDF_ACTION_GOTO => self.show_named_or_num(self.pdf_action_named_id(a) % 2 == 1, self.pdf_action_id(a), b" goto name", b" goto num"),
                        PDF_ACTION_PAGE => { self.print_s(b" page"); self.print_int(self.pdf_action_id(a)); self.print_mark(self.pdf_action_page_tokens(a)); }
                        PDF_ACTION_THREAD => self.show_named_or_num(self.pdf_action_named_id(a) % 2 == 1, self.pdf_action_id(a), b" thread name", b" thread num"),
                        _ => self.pdf_error(b"displaying", b"unknown action type"),
                    }
                }
            }
            PDF_END_LINK_NODE => self.print_esc_s(b"pdfendlink"),
            PDF_DEST_NODE => {
                self.print_esc_s(b"pdfdest");
                if self.pdf_dest_objnum(p) != NULL { self.print_s(b" struct"); self.print_int(self.pdf_dest_objnum(p)); }
                self.show_named_or_num(self.pdf_dest_named_id(p) > 0, self.pdf_dest_id(p), b" name", b" num");
                self.print(b' ' as i32);
                match self.pdf_dest_type(p) {
                    PDF_DEST_XYZ => {
                        self.print_s(b"xyz");
                        if self.pdf_dest_xyz_zoom(p) != PDF_ZOOM_NULL { self.print_s(b" zoom"); self.print_int(self.pdf_dest_xyz_zoom(p)); }
                    }
                    PDF_DEST_FITBH => self.print_s(b"fitbh"),
                    PDF_DEST_FITBV => self.print_s(b"fitbv"),
                    PDF_DEST_FITB => self.print_s(b"fitb"),
                    PDF_DEST_FITH => self.print_s(b"fith"),
                    PDF_DEST_FITV => self.print_s(b"fitv"),
                    PDF_DEST_FITR => { self.print_s(b"fitr"); self.show_pdf_rule_spec(p); }
                    PDF_DEST_FIT => self.print_s(b"fit"),
                    _ => self.print_s(b"unknown!"),
                }
            }
            PDF_THREAD_NODE | PDF_START_THREAD_NODE => {
                self.print_esc_s(if self.subtype(p) == PDF_THREAD_NODE { b"pdfthread" } else { b"pdfstartthread" });
                self.show_pdf_rule_spec(p);
                if self.pdf_thread_attr(p) != NULL { self.print_s(b" attr"); self.print_mark(self.pdf_thread_attr(p)); }
                self.show_named_or_num(self.pdf_thread_named_id(p) > 0, self.pdf_thread_id(p), b" name", b" num");
            }
            PDF_END_THREAD_NODE => self.print_esc_s(b"pdfendthread"),
            PDF_SAVE_POS_NODE => self.print_esc_s(b"pdfsavepos"),
            PDF_SNAP_REF_POINT_NODE => self.print_esc_s(b"pdfsnaprefpoint"),
            PDF_SNAPY_NODE => {
                self.print_esc_s(b"pdfsnapy"); self.print_char(b' ' as i32);
                self.print_spec(self.snap_glue_ptr(p), b""); self.print_char(b' ' as i32);
                self.print_spec(self.final_skip(p), b"");
            }
            PDF_SNAPY_COMP_NODE => { self.print_esc_s(b"pdfsnapycomp"); self.print_char(b' ' as i32); self.print_int(self.snapy_comp_ratio(p)); }
            PDF_INTERWORD_SPACE_ON_NODE => self.print_esc_s(b"pdfinterwordspaceon"),
            PDF_INTERWORD_SPACE_OFF_NODE => self.print_esc_s(b"pdfinterwordspaceoff"),
            PDF_FAKE_SPACE_NODE => self.print_esc_s(b"pdffakespace"),
            PDF_RUNNING_LINK_OFF_NODE => self.print_esc_s(b"pdfrunninglinkoff"),
            PDF_RUNNING_LINK_ON_NODE => self.print_esc_s(b"pdfrunninglinkon"),
            _ => self.print_s(b"whatsit?"),
        }
    }

    fn show_frac_delim(&mut self, d: i32, label: &[u8]) {
        if self.small_fam(d) != 0 || self.small_char(d) != MIN_QUARTERWORD || self.large_fam(d) != 0 || self.large_char(d) != MIN_QUARTERWORD {
            self.print_s(label); self.print_delimiter(d);
        }
    }

    /// §200
    pub fn show_node_list(&mut self, mut p: i32) {
        if self.cur_length() > self.depth_threshold {
            if p > NULL { self.print_s(b" []"); }
            return;
        }
        let mut n = 0;
        while p > MEM_MIN {
            self.print_ln(); self.print_current_string();
            if p > self.mem_end { self.print_s(b"Bad link, display aborted."); return; }
            n += 1;
            if n > self.breadth_max { self.print_s(b"etc."); return; }
            if self.is_char_node(p) {
                self.print_font_and_char(p);
            } else {
                match self.ty(p) {
                    HLIST_NODE | VLIST_NODE | UNSET_NODE => {
                        match self.ty(p) {
                            HLIST_NODE => self.print_esc(b'h' as i32),
                            VLIST_NODE => self.print_esc(b'v' as i32),
                            _ => self.print_esc_s(b"unset"),
                        }
                        self.print_s(b"box(");
                        self.show_scaled_dims(self.height(p), self.depth(p), self.width(p));
                        if self.ty(p) == UNSET_NODE {
                            if self.span_count(p) != MIN_QUARTERWORD {
                                self.print_s(b" ("); self.print_int(self.span_count(p) + 1); self.print_s(b" columns)");
                            }
                            if self.glue_stretch(p) != 0 { self.print_s(b", stretch "); self.print_glue(self.glue_stretch(p), self.glue_order(p), b""); }
                            if self.glue_shrink(p) != 0 { self.print_s(b", shrink "); self.print_glue(self.glue_shrink(p), self.glue_sign(p), b""); }
                        } else {
                            let g = self.glue_set(p);
                            if g != 0.0 && self.glue_sign(p) != NORMAL {
                                self.print_s(b", glue set ");
                                if self.glue_sign(p) == SHRINKING { self.print_s(b"- "); }
                                if g.abs() > 20000.0 {
                                    if g > 0.0 { self.print_char(b'>' as i32); } else { self.print_s(b"< -"); }
                                    self.print_glue(20000 * UNITY, self.glue_order(p), b"");
                                } else { self.print_glue(round(UNITY as f64 * g), self.glue_order(p), b""); }
                            }
                            if self.shift_amount(p) != 0 { self.print_s(b", shifted "); self.print_scaled(self.shift_amount(p)); }
                            if self.eTeX_ex() && self.ty(p) == HLIST_NODE && self.box_lr(p) == DLIST { self.print_s(b", display"); }
                        }
                        self.node_list_display(self.list_ptr(p));
                    }
                    RULE_NODE => { self.print_esc_s(b"rule("); self.show_rule_dims(self.height(p), self.depth(p), self.width(p)); }
                    INS_NODE => {
                        self.print_esc_s(b"insert"); self.print_int(self.subtype(p));
                        self.print_s(b", natural size "); self.print_scaled(self.height(p));
                        self.print_s(b"; split("); self.print_spec(self.split_top_ptr(p), b"");
                        self.print_char(b',' as i32); self.print_scaled(self.depth(p));
                        self.print_s(b"); float cost "); self.print_int(self.float_cost(p));
                        self.node_list_display(self.ins_ptr(p));
                    }
                    WHATSIT_NODE => self.show_whatsit(p),
                    GLUE_NODE => {
                        if self.subtype(p) >= A_LEADERS {
                            self.print_esc_s(b"");
                            if self.subtype(p) == C_LEADERS { self.print_char(b'c' as i32); }
                            else if self.subtype(p) == X_LEADERS { self.print_char(b'x' as i32); }
                            self.print_s(b"leaders "); self.print_spec(self.glue_ptr(p), b"");
                            self.node_list_display(self.leader_ptr(p));
                        } else {
                            self.print_esc_s(b"glue");
                            if self.subtype(p) != NORMAL {
                                self.print_char(b'(' as i32);
                                if self.subtype(p) < COND_MATH_GLUE { self.print_skip_param(self.subtype(p) - 1); }
                                else if self.subtype(p) == COND_MATH_GLUE { self.print_esc_s(b"nonscript"); }
                                else { self.print_esc_s(b"mskip"); }
                                self.print_char(b')' as i32);
                            }
                            if self.subtype(p) != COND_MATH_GLUE {
                                self.print_char(b' ' as i32);
                                self.print_spec(self.glue_ptr(p), if self.subtype(p) < COND_MATH_GLUE { b"" } else { b"mu" });
                            }
                        }
                    }
                    MARGIN_KERN_NODE => {
                        self.print_esc_s(b"kern"); self.print_scaled(self.width(p));
                        self.print_s(if self.subtype(p) == LEFT_SIDE { b" (left margin)" } else { b" (right margin)" });
                    }
                    KERN_NODE => {
                        if self.subtype(p) != MU_GLUE {
                            self.print_esc_s(b"kern");
                            if self.subtype(p) != NORMAL { self.print_char(b' ' as i32); }
                            self.print_scaled(self.width(p));
                            if self.subtype(p) == ACC_KERN { self.print_s(b" (for accent)"); }
                            if self.subtype(p) == AUTO_KERN { self.print_s(b" (for \\pdfprependkern/\\pdfappendkern)"); }
                        } else { self.print_esc_s(b"mkern"); self.print_scaled(self.width(p)); self.print_s(b"mu"); }
                    }
                    MATH_NODE => {
                        if self.subtype(p) > AFTER {
                            self.print_esc_s(if self.end_LR(p) { b"end" } else { b"begin" });
                            self.print_char(if self.subtype(p) > R_CODE { b'R' } else if self.subtype(p) > L_CODE { b'L' } else { b'M' } as i32);
                        } else {
                            self.print_esc_s(b"math");
                            self.print_s(if self.subtype(p) == BEFORE { b"on" } else { b"off" });
                            if self.width(p) != 0 { self.print_s(b", surrounded "); self.print_scaled(self.width(p)); }
                        }
                    }
                    LIGATURE_NODE => {
                        self.print_font_and_char(self.lig_char(p)); self.print_s(b" (ligature ");
                        if self.subtype(p) > 1 { self.print_char(b'|' as i32); }
                        self.font_in_short_display = self.font(self.lig_char(p));
                        self.short_display(self.lig_ptr(p));
                        if odd(self.subtype(p)) { self.print_char(b'|' as i32); }
                        self.print_char(b')' as i32);
                    }
                    PENALTY_NODE => { self.print_esc_s(b"penalty "); self.print_int(self.penalty(p)); }
                    DISC_NODE => {
                        self.print_esc_s(b"discretionary");
                        if self.replace_count(p) > 0 { self.print_s(b" replacing "); self.print_int(self.replace_count(p)); }
                        self.node_list_display(self.pre_break(p));
                        self.append_char(b'|' as i32); self.show_node_list(self.post_break(p)); self.flush_char();
                    }
                    MARK_NODE => {
                        self.print_esc_s(b"mark");
                        if self.mark_class(p) != 0 { self.print_char(b's' as i32); self.print_int(self.mark_class(p)); }
                        self.print_mark(self.mark_ptr(p));
                    }
                    ADJUST_NODE => {
                        self.print_esc_s(b"vadjust");
                        if self.adjust_pre(p) != 0 { self.print_s(b" pre "); }
                        self.node_list_display(self.adjust_ptr(p));
                    }
                    STYLE_NODE => self.print_style(self.subtype(p)),
                    CHOICE_NODE => {
                        self.print_esc_s(b"mathchoice");
                        for (ch, list) in [(b'D', self.display_mlist(p)), (b'T', self.text_mlist(p)), (b'S', self.script_mlist(p)), (b's', self.script_script_mlist(p))] {
                            self.append_char(ch as i32); self.show_node_list(list); self.flush_char();
                        }
                    }
                    ORD_NOAD | OP_NOAD | BIN_NOAD | REL_NOAD | OPEN_NOAD | CLOSE_NOAD | PUNCT_NOAD | INNER_NOAD
                    | RADICAL_NOAD | OVER_NOAD | UNDER_NOAD | VCENTER_NOAD | ACCENT_NOAD | LEFT_NOAD | RIGHT_NOAD => {
                        match self.ty(p) {
                            ORD_NOAD => self.print_esc_s(b"mathord"),
                            OP_NOAD => self.print_esc_s(b"mathop"),
                            BIN_NOAD => self.print_esc_s(b"mathbin"),
                            REL_NOAD => self.print_esc_s(b"mathrel"),
                            OPEN_NOAD => self.print_esc_s(b"mathopen"),
                            CLOSE_NOAD => self.print_esc_s(b"mathclose"),
                            PUNCT_NOAD => self.print_esc_s(b"mathpunct"),
                            INNER_NOAD => self.print_esc_s(b"mathinner"),
                            OVER_NOAD => self.print_esc_s(b"overline"),
                            UNDER_NOAD => self.print_esc_s(b"underline"),
                            VCENTER_NOAD => self.print_esc_s(b"vcenter"),
                            RADICAL_NOAD => { self.print_esc_s(b"radical"); self.print_delimiter(self.left_delimiter(p)); }
                            ACCENT_NOAD => { self.print_esc_s(b"accent"); self.print_fam_and_char(self.accent_chr(p)); }
                            LEFT_NOAD => { self.print_esc_s(b"left"); self.print_delimiter(self.delimiter(p)); }
                            RIGHT_NOAD => {
                                self.print_esc_s(if self.subtype(p) == NORMAL { b"right" } else { b"middle" });
                                self.print_delimiter(self.delimiter(p));
                            }
                            _ => {}
                        }
                        if self.ty(p) < LEFT_NOAD {
                            if self.subtype(p) != NORMAL { self.print_esc_s(if self.subtype(p) == LIMITS { b"limits" } else { b"nolimits" }); }
                            self.print_subsidiary_data(self.nucleus(p), b'.' as i32);
                        }
                        self.print_subsidiary_data(self.supscr(p), b'^' as i32);
                        self.print_subsidiary_data(self.subscr(p), b'_' as i32);
                    }
                    FRACTION_NOAD => {
                        self.print_esc_s(b"fraction, thickness ");
                        if self.thickness(p) == DEFAULT_CODE { self.print_s(b"= default"); } else { self.print_scaled(self.thickness(p)); }
                        self.show_frac_delim(self.left_delimiter(p), b", left-delimiter ");
                        self.show_frac_delim(self.right_delimiter(p), b", right-delimiter ");
                        self.print_subsidiary_data(self.numerator(p), b'\\' as i32);
                        self.print_subsidiary_data(self.denominator(p), b'/' as i32);
                    }
                    _ => self.print_s(b"Unknown node type!"),
                }
            }
            p = self.link(p);
        }
    }

    /// §216
    pub fn show_box(&mut self, p: i32) {
        if self.v_image.cd.ran && self.show_box_depth() > 0 { self.native_on_show(); }
        self.depth_threshold = self.show_box_depth();
        self.breadth_max = self.show_box_breadth();
        if self.breadth_max <= 0 { self.breadth_max = 5; }
        if self.pool_ptr as i64 + self.depth_threshold as i64 >= self.pool_size as i64 {
            self.depth_threshold = self.pool_size - self.pool_ptr - 1;
        }
        self.show_node_list(p);
        self.print_ln();
    }
}
