//! Node, eqtb and list accessors, from WEB's parameterised and alias `@d` macros,
//! plus hand-written helpers.
//!
//! `link(p)` is `self.link(p)`, `link(p):=q` is `self.set_link(p, q)`.  WEB names are kept;
//! `type` is `ty` and `box` is `box_reg`.
#![forbid(unsafe_code)]
#![allow(non_snake_case, clippy::all)]

use crate::consts::*;
use crate::host::*;
use crate::raw::*;
use crate::state::*;

/// 0-arg parameter/equiv accessors: `self.$get($code)` and optional `self.$set($code, v)`.
macro_rules! par_accessors {
    ($get:ident, $set:ident; $( $name:ident $( / $setter:ident )? => $code:expr ),* $(,)?) => {
        $(
            #[inline(always)] pub fn $name(&self) -> i32 { self.$get($code) }
            $( #[inline(always)] pub fn $setter(&mut self, v: i32) { self.$set($code, v); } )?
        )*
    };
    (set $set:ident; $( $setter:ident => $code:expr ),* $(,)?) => {
        $( #[inline(always)] pub fn $setter(&mut self, v: i32) { self.$set($code, v); } )*
    };
}

/// `p`-indexed `equiv(BASE + p)` accessors.
macro_rules! equiv_idx_accessors {
    ($( $name:ident $( / $setter:ident )? => $base:expr ),* $(,)?) => {
        $(
            #[inline(always)] pub fn $name(&self, p: i32) -> i32 { self.equiv($base + p) }
            $( #[inline(always)] pub fn $setter(&mut self, p: i32, v: i32) { self.set_equiv($base + p, v); } )?
        )*
    };
    (set $( $setter:ident => $base:expr ),* $(,)?) => {
        $( #[inline(always)] pub fn $setter(&mut self, p: i32, v: i32) { self.set_equiv($base + p, v); } )*
    };
}

/// `Word`-array field accessors (`mem`, `eqtb`, `save_stack`, `prim`).
macro_rules! word_arr {
    ($arr:ident; $( $get:ident $( / $set:ident )? ($p:ident) => [$idx:expr] . $fg:ident $( / $fs:ident )? ),* $(,)?) => {
        $(
            #[inline(always)] pub fn $get(&self, $p: i32) -> i32 { self.$arr[$idx].$fg() }
            $( #[inline(always)] pub fn $set(&mut self, $p: i32, v: i32) { self.$arr[$idx].$fs(v); } )?
        )*
    };
    (set $arr:ident; $( $set:ident ($p:ident) => [$idx:expr] . $fs:ident ),* $(,)?) => {
        $( #[inline(always)] pub fn $set(&mut self, $p: i32, v: i32) { self.$arr[$idx].$fs(v); } )*
    };
}

/// `p`-indexed delegating accessors (`self.$tget($idx)` / `self.$tset($idx, v)`).
macro_rules! alias_p {
    ($( $get:ident / $set:ident ($p:ident) => $tget:ident / $tset:ident ($idx:expr) ),* $(,)?) => {
        $(
            #[inline(always)] pub fn $get(&self, $p: i32) -> i32 { self.$tget($idx) }
            #[inline(always)] pub fn $set(&mut self, $p: i32, v: i32) { self.$tset($idx, v); }
        )*
    };
    (get $( $get:ident ($p:ident) => $tget:ident ($idx:expr) ),* $(,)?) => {
        $( #[inline(always)] pub fn $get(&self, $p: i32) -> i32 { self.$tget($idx) } )*
    };
    (zero $( $get:ident / $set:ident => $tget:ident / $tset:ident ),* $(,)?) => {
        $(
            #[inline(always)] pub fn $get(&self) -> i32 { self.$tget() }
            #[inline(always)] pub fn $set(&mut self, v: i32) { self.$tset(v); }
        )*
    };
}

/// `pdf_mem[self.$ptr(p) + $off]` accessors (avoids overlapping `&self`/`&mut self` borrow).
macro_rules! pdf_mem_accessors {
    ($ptr:ident; $( $get:ident / $set:ident => $off:expr ),* $(,)?) => {
        $(
            #[inline(always)] pub fn $get(&self, p: i32) -> i32 { self.pdf_mem[self.$ptr(p) + $off] }
            #[inline(always)] pub fn $set(&mut self, p: i32, v: i32) {
                let i = self.$ptr(p) + $off;
                self.pdf_mem[i] = v;
            }
        )*
    };
}

/// Struct field, nested `Word` field, and fixed-index array slot accessors.
macro_rules! field_accessors {
    ($s:ident; $( $get:ident / $set:ident => $f:ident : $ty:ty ),* $(,)?) => {
        $(
            #[inline(always)] pub fn $get(&self) -> $ty { self.$s.$f }
            #[inline(always)] pub fn $set(&mut self, v: $ty) { self.$s.$f = v; }
        )*
    };
    (word $s:ident . $sub:ident; $( $get:ident / $set:ident => $fg:ident / $fs:ident ),* $(,)?) => {
        $(
            #[inline(always)] pub fn $get(&self) -> i32 { self.$s.$sub.$fg() }
            #[inline(always)] pub fn $set(&mut self, v: i32) { self.$s.$sub.$fs(v); }
        )*
    };
    (word $s:ident; $( $get:ident / $set:ident => $fg:ident / $fs:ident ),* $(,)?) => {
        $(
            #[inline(always)] pub fn $get(&self) -> i32 { self.$s.$fg() }
            #[inline(always)] pub fn $set(&mut self, v: i32) { self.$s.$fs(v); }
        )*
    };
    (idx $arr:ident; $( $get:ident / $set:ident => $f:ident : $ty:ty ),* $(,)?) => {
        $(
            #[inline(always)] pub fn $get(&self, p: i32) -> $ty { self.$arr[p].$f }
            #[inline(always)] pub fn $set(&mut self, p: i32, v: $ty) { self.$arr[p].$f = v; }
        )*
    };
    (slot $arr:ident : $ty:ty; $( $get:ident / $set:ident => $idx:expr ),* $(,)?) => {
        $(
            #[inline(always)] pub fn $get(&self) -> $ty { self.$arr[$idx] }
            #[inline(always)] pub fn $set(&mut self, v: $ty) { self.$arr[$idx] = v; }
        )*
    };
}

/// Compact 1-line getters for font/math params, `FourQuarters` fields, and node sub-field offsets.
macro_rules! compact_getters {
    (two $target:ident; $( $name:ident => $k:expr ),* $(,)?) => {
        $( #[inline(always)] pub fn $name(&self, x: i32) -> i32 { self.$target($k, x) } )*
    };
    (one $target:ident; $( $name:ident => $k:expr ),* $(,)?) => {
        $( #[inline(always)] pub fn $name(&self) -> i32 { self.$target($k) } )*
    };
    (qqqq; $( $name:ident => $f:ident ),* $(,)?) => {
        $( #[inline(always)] pub fn $name(&self, p: FourQuarters) -> i32 { p.$f } )*
    };
    (offset; $( $name:ident => $off:expr ),* $(,)?) => {
        $( #[inline(always)] pub fn $name(&self, p: i32) -> i32 { p + $off } )*
    };
}

impl Tex {
    // ---- Node / memory field accessors ----
    word_arr!(mem;
        link / set_link (p) => [p].rh / set_rh,
        info / set_info (p) => [p].lh / set_lh,
        ty / set_ty (p) => [p].b0 / set_b0,
        subtype / set_subtype (p) => [p].b1 / set_b1,
        sync_tag / set_sync_tag (p) => [p - SYNCTEX_FIELD_SIZE].int / set_int,
        sync_line / set_sync_line (p) => [p - SYNCTEX_FIELD_SIZE + 1].int / set_int,
        width / set_width (p) => [p + WIDTH_OFFSET].sc / set_sc,
        depth / set_depth (p) => [p + DEPTH_OFFSET].sc / set_sc,
        height / set_height (p) => [p + HEIGHT_OFFSET].sc / set_sc,
        shift_amount / set_shift_amount (p) => [p + 4].sc / set_sc,
        float_cost / set_float_cost (p) => [p + 1].int / set_int,
        adjust_ptr / set_adjust_ptr (p) => [p + 1].int / set_int,
        stretch / set_stretch (p) => [p + 2].sc / set_sc,
        shrink / set_shrink (p) => [p + 3].sc / set_sc,
        penalty / set_penalty (p) => [p + 1].int / set_int,
        glue_stretch / set_glue_stretch (p) => [p + GLUE_OFFSET].sc / set_sc,
        if_line_field / set_if_line_field (p) => [p + 1].int / set_int,
        location / set_location (p) => [p + 2].int / set_int,
        pdf_left / set_pdf_left (p) => [p + 1].sc / set_sc,
        pdf_top / set_pdf_top (p) => [p + 2].sc / set_sc,
        pdf_right / set_pdf_right (p) => [p + 3].sc / set_sc,
        pdf_bottom / set_pdf_bottom (p) => [p + 4].sc / set_sc,
        pdf_width / set_pdf_width (p) => [p + 1].sc / set_sc,
        pdf_height / set_pdf_height (p) => [p + 2].sc / set_sc,
        pdf_depth / set_pdf_depth (p) => [p + 3].sc / set_sc,
        pdf_annot_objnum / set_pdf_annot_objnum (p) => [p + 6].int / set_int,
        pdf_link_objnum / set_pdf_link_objnum (p) => [p + 6].int / set_int,
        final_skip / set_final_skip (p) => [p + 2].sc / set_sc,
        snapy_comp_ratio / set_snapy_comp_ratio (p) => [p + 1].int / set_int,
        small_fam / set_small_fam (p) => [p].q0 / set_q0,
        small_char / set_small_char (p) => [p].q1 / set_q1,
        large_fam / set_large_fam (p) => [p].q2 / set_q2,
        large_char / set_large_char (p) => [p].q3 / set_q3,
        u_part / set_u_part (p) => [p + HEIGHT_OFFSET].int / set_int,
        v_part / set_v_part (p) => [p + DEPTH_OFFSET].int / set_int,
        expr_e_field / set_expr_e_field (p) => [p + 1].int / set_int,
        expr_t_field / set_expr_t_field (p) => [p + 2].int / set_int,
        expr_n_field / set_expr_n_field (p) => [p + 3].int / set_int,
        sa_int / set_sa_int (p) => [p + 2].int / set_int,
        sa_dim (p) => [p + 2].sc,
    );

    // ---- eqtb, save_stack, and primitive table accessors ----
    word_arr!(eqtb;
        eq_level / set_eq_level (p) => [p].b1 / set_b1,
        eq_type (p) => [p].b0,
        equiv / set_equiv (p) => [p].rh / set_rh,
        del_code / set_del_code (p) => [DEL_CODE_BASE + p].int / set_int,
        count (p) => [COUNT_BASE + p].int,
        int_par / set_int_par (p) => [INT_BASE + p].int / set_int,
        dimen (p) => [SCALED_BASE + p].sc,
        dimen_par / set_dimen_par (p) => [DIMEN_BASE + p].sc / set_sc,
        prim_eq_type / set_prim_eq_type (p) => [PRIM_EQTB_BASE + p].b0 / set_b0,
        prim_equiv / set_prim_equiv (p) => [PRIM_EQTB_BASE + p].rh / set_rh,
        eTeX_state / set_eTeX_state (p) => [ETEX_STATE_BASE + p].int / set_int,
    );
    word_arr!(set eqtb;
        set_prim_eq_level (p) => [PRIM_EQTB_BASE + p].set_b1,
    );
    #[inline(always)]
    pub fn set_eq_type(&mut self, p: i32, v: i32) {
        self.eqtb[p].set_b0(v);
        self.eq_flags_update(p, v);
    }
    word_arr!(save_stack;
        save_type / set_save_type (p) => [p].b0 / set_b0,
        save_level / set_save_level (p) => [p].b1 / set_b1,
        save_index / set_save_index (p) => [p].rh / set_rh,
    );
    word_arr!(prim;
        prim_next / set_prim_next (p) => [p].lh / set_lh,
        prim_text / set_prim_text (p) => [p].rh / set_rh,
    );

    // ---- Node / object field aliases ----
    alias_p!(
        node_size / set_node_size (p) => info / set_info (p),
        llink / set_llink (p) => info / set_info (p + 1),
        rlink / set_rlink (p) => link / set_link (p + 1),
        font / set_font (p) => ty / set_ty (p),
        character / set_character (p) => subtype / set_subtype (p),
        list_ptr / set_list_ptr (p) => link / set_link (p + LIST_OFFSET),
        glue_order / set_glue_order (p) => subtype / set_subtype (p + LIST_OFFSET),
        glue_sign / set_glue_sign (p) => ty / set_ty (p + LIST_OFFSET),
        ins_ptr / set_ins_ptr (p) => info / set_info (p + 4),
        split_top_ptr / set_split_top_ptr (p) => link / set_link (p + 4),
        mark_ptr / set_mark_ptr (p) => link / set_link (p + 1),
        mark_class / set_mark_class (p) => info / set_info (p + 1),
        adjust_pre / set_adjust_pre (p) => subtype / set_subtype (p),
        replace_count / set_replace_count (p) => subtype / set_subtype (p),
        pre_break / set_pre_break (p) => llink / set_llink (p),
        post_break / set_post_break (p) => rlink / set_rlink (p),
        glue_ptr / set_glue_ptr (p) => llink / set_llink (p),
        leader_ptr / set_leader_ptr (p) => rlink / set_rlink (p),
        glue_ref_count / set_glue_ref_count (p) => link / set_link (p),
        stretch_order / set_stretch_order (p) => ty / set_ty (p),
        shrink_order / set_shrink_order (p) => subtype / set_subtype (p),
        margin_char / set_margin_char (p) => info / set_info (p + 2),
        glue_shrink / set_glue_shrink (p) => shift_amount / set_shift_amount (p),
        span_count / set_span_count (p) => subtype / set_subtype (p),
        box_lr / set_box_lr (p) => subtype / set_subtype (p),
        pdf_literal_data / set_pdf_literal_data (p) => link / set_link (p + 1),
        pdf_literal_mode / set_pdf_literal_mode (p) => info / set_info (p + 1),
        pdf_colorstack_stack / set_pdf_colorstack_stack (p) => link / set_link (p + 1),
        pdf_colorstack_cmd / set_pdf_colorstack_cmd (p) => info / set_info (p + 1),
        pdf_colorstack_data / set_pdf_colorstack_data (p) => link / set_link (p + 2),
        pdf_setmatrix_data / set_pdf_setmatrix_data (p) => link / set_link (p + 1),
        pdf_obj_objnum / set_pdf_obj_objnum (p) => info / set_info (p + 1),
        obj_data_ptr / set_obj_data_ptr (p) => obj_aux / set_obj_aux (p),
        pdf_xform_objnum / set_pdf_xform_objnum (p) => info / set_info (p + 4),
        pdf_ximage_objnum / set_pdf_ximage_objnum (p) => info / set_info (p + 4),
        obj_annot_ptr / set_obj_annot_ptr (p) => obj_aux / set_obj_aux (p),
        pdf_annot_data / set_pdf_annot_data (p) => info / set_info (p + 5),
        pdf_link_attr / set_pdf_link_attr (p) => info / set_info (p + 5),
        pdf_link_action / set_pdf_link_action (p) => link / set_link (p + 5),
        pdf_action_type / set_pdf_action_type (p) => ty / set_ty (p),
        pdf_action_named_id / set_pdf_action_named_id (p) => subtype / set_subtype (p),
        pdf_action_id / set_pdf_action_id (p) => link / set_link (p),
        pdf_action_file / set_pdf_action_file (p) => info / set_info (p + 1),
        pdf_action_new_window / set_pdf_action_new_window (p) => link / set_link (p + 1),
        pdf_action_page_tokens / set_pdf_action_page_tokens (p) => info / set_info (p + 2),
        pdf_action_user_tokens / set_pdf_action_user_tokens (p) => info / set_info (p + 2),
        pdf_action_refcount / set_pdf_action_refcount (p) => link / set_link (p + 2),
        pdf_action_struct_id / set_pdf_action_struct_id (p) => link / set_link (p + 3),
        obj_outline_count / set_obj_outline_count (p) => obj_info / set_obj_info (p),
        obj_outline_ptr / set_obj_outline_ptr (p) => obj_aux / set_obj_aux (p),
        obj_dest_ptr / set_obj_dest_ptr (p) => obj_aux / set_obj_aux (p),
        pdf_dest_type / set_pdf_dest_type (p) => ty / set_ty (p + 5),
        pdf_dest_named_id / set_pdf_dest_named_id (p) => subtype / set_subtype (p + 5),
        pdf_dest_id / set_pdf_dest_id (p) => link / set_link (p + 5),
        pdf_dest_xyz_zoom / set_pdf_dest_xyz_zoom (p) => info / set_info (p + 6),
        pdf_dest_objnum / set_pdf_dest_objnum (p) => link / set_link (p + 6),
        pdf_thread_named_id / set_pdf_thread_named_id (p) => subtype / set_subtype (p + 5),
        pdf_thread_id / set_pdf_thread_id (p) => link / set_link (p + 5),
        pdf_thread_attr / set_pdf_thread_attr (p) => info / set_info (p + 6),
        obj_thread_first / set_obj_thread_first (p) => obj_aux / set_obj_aux (p),
        obj_bead_ptr / set_obj_bead_ptr (p) => obj_aux / set_obj_aux (p),
        obj_bead_data / set_obj_bead_data (p) => obj_bead_rect / set_obj_bead_rect (p),
        snap_glue_ptr / set_snap_glue_ptr (p) => info / set_info (p + 1),
        math_type / set_math_type (p) => link / set_link (p),
        fam / set_fam (p) => font / set_font (p),
        thickness / set_thickness (p) => width / set_width (p),
        display_mlist / set_display_mlist (p) => info / set_info (p + 1),
        text_mlist / set_text_mlist (p) => link / set_link (p + 1),
        script_mlist / set_script_mlist (p) => info / set_info (p + 2),
        script_script_mlist / set_script_script_mlist (p) => link / set_link (p + 2),
        extra_info / set_extra_info (p) => info / set_info (p + LIST_OFFSET),
        fitness / set_fitness (p) => subtype / set_subtype (p),
        break_node / set_break_node (p) => rlink / set_rlink (p),
        line_number / set_line_number (p) => llink / set_llink (p),
        cur_break / set_cur_break (p) => rlink / set_rlink (p),
        prev_break / set_prev_break (p) => llink / set_llink (p),
        serial / set_serial (p) => info / set_info (p),
        next_break / set_next_break (p) => prev_break / set_prev_break (p),
        broken_ptr / set_broken_ptr (p) => link / set_link (p + 1),
        broken_ins / set_broken_ins (p) => info / set_info (p + 1),
        last_ins_ptr / set_last_ins_ptr (p) => link / set_link (p + 2),
        best_ins_ptr / set_best_ins_ptr (p) => info / set_info (p + 2),
        what_lang / set_what_lang (p) => link / set_link (p + 1),
        what_lhm / set_what_lhm (p) => ty / set_ty (p + 1),
        what_rhm / set_what_rhm (p) => subtype / set_subtype (p + 1),
        write_tokens / set_write_tokens (p) => link / set_link (p + 1),
        write_stream / set_write_stream (p) => info / set_info (p + 1),
        open_name / set_open_name (p) => link / set_link (p + 1),
        open_area / set_open_area (p) => info / set_info (p + 2),
        open_ext / set_open_ext (p) => link / set_link (p + 2),
        edge_dist / set_edge_dist (p) => depth / set_depth (p),
        sa_index / set_sa_index (p) => ty / set_ty (p),
        sa_used / set_sa_used (p) => subtype / set_subtype (p),
        sa_lev / set_sa_lev (p) => sa_used / set_sa_used (p),
        sa_ref / set_sa_ref (p) => info / set_info (p + 1),
        sa_ptr / set_sa_ptr (p) => link / set_link (p + 1),
        sa_num / set_sa_num (p) => sa_ptr / set_sa_ptr (p),
        sa_top_mark / set_sa_top_mark (p) => info / set_info (p + 1),
        sa_first_mark / set_sa_first_mark (p) => link / set_link (p + 1),
        sa_bot_mark / set_sa_bot_mark (p) => info / set_info (p + 2),
        sa_split_first_mark / set_sa_split_first_mark (p) => link / set_link (p + 2),
        sa_split_bot_mark / set_sa_split_bot_mark (p) => info / set_info (p + 3),
        sa_loc / set_sa_loc (p) => sa_ref / set_sa_ref (p),
    );
    alias_p!(get
        numerator (p) => supscr (p),
        denominator (p) => subscr (p),
        delimiter (p) => nucleus (p),
    );
    alias_p!(zero
        LR_save / set_LR_save => eTeX_aux / set_eTeX_aux,
        LR_box / set_LR_box => eTeX_aux / set_eTeX_aux,
        delim_ptr / set_delim_ptr => eTeX_aux / set_eTeX_aux,
        token_type / set_token_type => index / set_index,
        param_start / set_param_start => limit / set_limit,
    );

    // ---- Integer parameters (`int_par`) ----
    par_accessors!(int_par, set_int_par;
        pretolerance => PRETOLERANCE_CODE,
        tolerance / set_tolerance => TOLERANCE_CODE,
        line_penalty => LINE_PENALTY_CODE,
        hyphen_penalty => HYPHEN_PENALTY_CODE,
        ex_hyphen_penalty => EX_HYPHEN_PENALTY_CODE,
        club_penalty => CLUB_PENALTY_CODE,
        widow_penalty => WIDOW_PENALTY_CODE,
        display_widow_penalty => DISPLAY_WIDOW_PENALTY_CODE,
        broken_penalty => BROKEN_PENALTY_CODE,
        bin_op_penalty => BIN_OP_PENALTY_CODE,
        rel_penalty => REL_PENALTY_CODE,
        pre_display_penalty => PRE_DISPLAY_PENALTY_CODE,
        post_display_penalty => POST_DISPLAY_PENALTY_CODE,
        inter_line_penalty => INTER_LINE_PENALTY_CODE,
        double_hyphen_demerits => DOUBLE_HYPHEN_DEMERITS_CODE,
        final_hyphen_demerits => FINAL_HYPHEN_DEMERITS_CODE,
        adj_demerits => ADJ_DEMERITS_CODE,
        mag / set_mag => MAG_CODE,
        delimiter_factor => DELIMITER_FACTOR_CODE,
        looseness => LOOSENESS_CODE,
        time / set_time => TIME_CODE,
        day / set_day => DAY_CODE,
        month / set_month => MONTH_CODE,
        year / set_year => YEAR_CODE,
        show_box_breadth => SHOW_BOX_BREADTH_CODE,
        show_box_depth => SHOW_BOX_DEPTH_CODE,
        hbadness => HBADNESS_CODE,
        vbadness / set_vbadness => VBADNESS_CODE,
        pausing => PAUSING_CODE,
        tracing_online / set_tracing_online => TRACING_ONLINE_CODE,
        tracing_macros => TRACING_MACROS_CODE,
        tracing_stats / set_tracing_stats => TRACING_STATS_CODE,
        tracing_paragraphs => TRACING_PARAGRAPHS_CODE,
        tracing_pages => TRACING_PAGES_CODE,
        tracing_output => TRACING_OUTPUT_CODE,
        tracing_lost_chars => TRACING_LOST_CHARS_CODE,
        tracing_commands => TRACING_COMMANDS_CODE,
        tracing_restores => TRACING_RESTORES_CODE,
        uc_hyph => UC_HYPH_CODE,
        max_dead_cycles / set_max_dead_cycles => MAX_DEAD_CYCLES_CODE,
        hang_after / set_hang_after => HANG_AFTER_CODE,
        floating_penalty => FLOATING_PENALTY_CODE,
        global_defs => GLOBAL_DEFS_CODE,
        cur_fam => CUR_FAM_CODE,
        escape_char / set_escape_char => ESCAPE_CHAR_CODE,
        default_hyphen_char => DEFAULT_HYPHEN_CHAR_CODE,
        default_skew_char => DEFAULT_SKEW_CHAR_CODE,
        end_line_char / set_end_line_char => END_LINE_CHAR_CODE,
        new_line_char / set_new_line_char => NEW_LINE_CHAR_CODE,
        language => LANGUAGE_CODE,
        left_hyphen_min => LEFT_HYPHEN_MIN_CODE,
        right_hyphen_min => RIGHT_HYPHEN_MIN_CODE,
        holding_inserts => HOLDING_INSERTS_CODE,
        error_context_lines => ERROR_CONTEXT_LINES_CODE,
        synctex / set_synctex => SYNCTEX_CODE,
        tracing_stack_levels => TRACING_STACK_LEVELS_CODE,
        partoken_context => PARTOKEN_CONTEXT_CODE,
        show_stream / set_show_stream => SHOW_STREAM_CODE,
        pdf_adjust_spacing => PDF_ADJUST_SPACING_CODE,
        pdf_protrude_chars => PDF_PROTRUDE_CHARS_CODE,
        pdf_tracing_fonts => PDF_TRACING_FONTS_CODE,
        pdf_adjust_interword_glue => PDF_ADJUST_INTERWORD_GLUE_CODE,
        pdf_prepend_kern => PDF_PREPEND_KERN_CODE,
        pdf_append_kern => PDF_APPEND_KERN_CODE,
        pdf_gen_tounicode => PDF_GEN_TOUNICODE_CODE,
        pdf_output / set_pdf_output => PDF_OUTPUT_CODE,
        pdf_compress_level / set_pdf_compress_level => PDF_COMPRESS_LEVEL_CODE,
        pdf_objcompresslevel / set_pdf_objcompresslevel => PDF_OBJCOMPRESSLEVEL_CODE,
        pdf_decimal_digits / set_pdf_decimal_digits => PDF_DECIMAL_DIGITS_CODE,
        pdf_move_chars / set_pdf_move_chars => PDF_MOVE_CHARS_CODE,
        pdf_image_resolution / set_pdf_image_resolution => PDF_IMAGE_RESOLUTION_CODE,
        pdf_pk_resolution / set_pdf_pk_resolution => PDF_PK_RESOLUTION_CODE,
        pdf_unique_resname => PDF_UNIQUE_RESNAME_CODE,
        pdf_option_always_use_pdfpagebox / set_pdf_option_always_use_pdfpagebox => PDF_OPTION_ALWAYS_USE_PDFPAGEBOX_CODE,
        pdf_option_pdf_inclusion_errorlevel / set_pdf_option_pdf_inclusion_errorlevel => PDF_OPTION_PDF_INCLUSION_ERRORLEVEL_CODE,
        pdf_major_version / set_pdf_major_version => PDF_MAJOR_VERSION_CODE,
        pdf_minor_version / set_pdf_minor_version => PDF_MINOR_VERSION_CODE,
        pdf_force_pagebox / set_pdf_force_pagebox => PDF_FORCE_PAGEBOX_CODE,
        pdf_pagebox => PDF_PAGEBOX_CODE,
        pdf_inclusion_errorlevel / set_pdf_inclusion_errorlevel => PDF_INCLUSION_ERRORLEVEL_CODE,
        pdf_gamma / set_pdf_gamma => PDF_GAMMA_CODE,
        pdf_image_gamma / set_pdf_image_gamma => PDF_IMAGE_GAMMA_CODE,
        pdf_image_hicolor / set_pdf_image_hicolor => PDF_IMAGE_HICOLOR_CODE,
        pdf_image_apply_gamma / set_pdf_image_apply_gamma => PDF_IMAGE_APPLY_GAMMA_CODE,
        pdf_draftmode / set_pdf_draftmode => PDF_DRAFTMODE_CODE,
        pdf_inclusion_copy_font => PDF_INCLUSION_COPY_FONT_CODE,
        pdf_suppress_warning_dup_dest => PDF_SUPPRESS_WARNING_DUP_DEST_CODE,
        pdf_suppress_warning_dup_map => PDF_SUPPRESS_WARNING_DUP_MAP_CODE,
        pdf_suppress_warning_page_group => PDF_SUPPRESS_WARNING_PAGE_GROUP_CODE,
        pdf_info_omit_date => PDF_INFO_OMIT_DATE_CODE,
        pdf_suppress_ptex_info => PDF_SUPPRESS_PTEX_INFO_CODE,
        pdf_omit_charset => PDF_OMIT_CHARSET_CODE,
        pdf_omit_info_dict => PDF_OMIT_INFO_DICT_CODE,
        pdf_omit_procset => PDF_OMIT_PROCSET_CODE,
        pdf_ptex_use_underscore => PDF_PTEX_USE_UNDERSCORE_CODE,
        tracing_assigns => TRACING_ASSIGNS_CODE,
        tracing_groups => TRACING_GROUPS_CODE,
        tracing_ifs => TRACING_IFS_CODE,
        tracing_scan_tokens => TRACING_SCAN_TOKENS_CODE,
        tracing_nesting => TRACING_NESTING_CODE,
        pre_display_direction => PRE_DISPLAY_DIRECTION_CODE,
        last_line_fit => LAST_LINE_FIT_CODE,
        saving_vdiscards => SAVING_VDISCARDS_CODE,
        saving_hyph_codes => SAVING_HYPH_CODES_CODE,
        ignore_primitive_error => IGNORE_PRIMITIVE_ERROR_CODE,
    );
    par_accessors!(set set_int_par;
        set_char_sub_def_min => CHAR_SUB_DEF_MIN_CODE,
        set_char_sub_def_max => CHAR_SUB_DEF_MAX_CODE,
    );

    // ---- Dimension parameters (`dimen_par`) ----
    par_accessors!(dimen_par, set_dimen_par;
        par_indent => PAR_INDENT_CODE,
        math_surround => MATH_SURROUND_CODE,
        line_skip_limit => LINE_SKIP_LIMIT_CODE,
        hsize => HSIZE_CODE,
        vsize => VSIZE_CODE,
        max_depth => MAX_DEPTH_CODE,
        split_max_depth => SPLIT_MAX_DEPTH_CODE,
        box_max_depth => BOX_MAX_DEPTH_CODE,
        hfuzz => HFUZZ_CODE,
        vfuzz / set_vfuzz => VFUZZ_CODE,
        delimiter_shortfall => DELIMITER_SHORTFALL_CODE,
        null_delimiter_space => NULL_DELIMITER_SPACE_CODE,
        script_space => SCRIPT_SPACE_CODE,
        pre_display_size => PRE_DISPLAY_SIZE_CODE,
        display_width => DISPLAY_WIDTH_CODE,
        display_indent => DISPLAY_INDENT_CODE,
        overfull_rule / set_overfull_rule => OVERFULL_RULE_CODE,
        hang_indent => HANG_INDENT_CODE,
        h_offset / set_h_offset => H_OFFSET_CODE,
        v_offset / set_v_offset => V_OFFSET_CODE,
        emergency_stretch => EMERGENCY_STRETCH_CODE,
        pdf_h_origin / set_pdf_h_origin => PDF_H_ORIGIN_CODE,
        pdf_v_origin / set_pdf_v_origin => PDF_V_ORIGIN_CODE,
        pdf_page_width / set_pdf_page_width => PDF_PAGE_WIDTH_CODE,
        pdf_page_height / set_pdf_page_height => PDF_PAGE_HEIGHT_CODE,
        pdf_link_margin => PDF_LINK_MARGIN_CODE,
        pdf_dest_margin => PDF_DEST_MARGIN_CODE,
        pdf_thread_margin => PDF_THREAD_MARGIN_CODE,
        pdf_first_line_height / set_pdf_first_line_height => PDF_FIRST_LINE_HEIGHT_CODE,
        pdf_last_line_depth / set_pdf_last_line_depth => PDF_LAST_LINE_DEPTH_CODE,
        pdf_each_line_height / set_pdf_each_line_height => PDF_EACH_LINE_HEIGHT_CODE,
        pdf_each_line_depth / set_pdf_each_line_depth => PDF_EACH_LINE_DEPTH_CODE,
        pdf_ignored_dimen / set_pdf_ignored_dimen => PDF_IGNORED_DIMEN_CODE,
        pdf_px_dimen / set_pdf_px_dimen => PDF_PX_DIMEN_CODE,
    );

    // ---- Glue parameters (`glue_par`) ----
    par_accessors!(glue_par, set_glue_par;
        baseline_skip => BASELINE_SKIP_CODE,
        left_skip / set_left_skip => LEFT_SKIP_CODE,
        right_skip / set_right_skip => RIGHT_SKIP_CODE,
        split_top_skip / set_split_top_skip => SPLIT_TOP_SKIP_CODE,
        space_skip => SPACE_SKIP_CODE,
        xspace_skip => XSPACE_SKIP_CODE,
    );

    // ---- Equiv table locals and token lists ----
    par_accessors!(equiv, set_equiv;
        par_shape_ptr / set_par_shape_ptr => PAR_SHAPE_LOC,
        output_routine => OUTPUT_ROUTINE_LOC,
        every_par => EVERY_PAR_LOC,
        every_math => EVERY_MATH_LOC,
        every_display => EVERY_DISPLAY_LOC,
        every_hbox => EVERY_HBOX_LOC,
        every_vbox => EVERY_VBOX_LOC,
        every_job => EVERY_JOB_LOC,
        every_cr => EVERY_CR_LOC,
        err_help => ERR_HELP_LOC,
        pdf_pages_attr => PDF_PAGES_ATTR_LOC,
        pdf_page_attr => PDF_PAGE_ATTR_LOC,
        pdf_page_resources => PDF_PAGE_RESOURCES_LOC,
        pdf_pk_mode => PDF_PK_MODE_LOC,
        cur_font / set_cur_font => CUR_FONT_LOC,
        every_eof => EVERY_EOF_LOC,
        inter_line_penalties_ptr => INTER_LINE_PENALTIES_LOC,
        club_penalties_ptr => CLUB_PENALTIES_LOC,
        widow_penalties_ptr => WIDOW_PENALTIES_LOC,
        display_widow_penalties_ptr => DISPLAY_WIDOW_PENALTIES_LOC,
    );
    par_accessors!(link, set_link;
        preamble / set_preamble => ALIGN_HEAD,
    );
    par_accessors!(eTeX_state, set_eTeX_state;
        TeXXeT_state => TEXXET_CODE,
    );

    // ---- Indexed equiv regions ----
    equiv_idx_accessors!(
        skip => SKIP_BASE,
        mu_skip => MU_SKIP_BASE,
        glue_par / set_glue_par => GLUE_BASE,
        box_reg / set_box_reg => BOX_BASE,
        fam_fnt => MATH_FONT_BASE,
        cat_code / set_cat_code => CAT_CODE_BASE,
        lc_code / set_lc_code => LC_CODE_BASE,
        sf_code / set_sf_code => SF_CODE_BASE,
        math_code / set_math_code => MATH_CODE_BASE,
    );
    equiv_idx_accessors!(set
        set_uc_code => UC_CODE_BASE,
    );

    // ---- PDF object data in `pdf_mem` ----
    pdf_mem_accessors!(obj_data_ptr;
        obj_obj_data / set_obj_obj_data => 0,
        obj_obj_is_stream / set_obj_obj_is_stream => 1,
        obj_obj_stream_attr / set_obj_obj_stream_attr => 2,
        obj_obj_is_file / set_obj_obj_is_file => 3,
        obj_xform_width / set_obj_xform_width => 0,
        obj_xform_height / set_obj_xform_height => 1,
        obj_xform_depth / set_obj_xform_depth => 2,
        obj_xform_box / set_obj_xform_box => 3,
        obj_xform_attr / set_obj_xform_attr => 4,
        obj_xform_resources / set_obj_xform_resources => 5,
        obj_ximage_width / set_obj_ximage_width => 0,
        obj_ximage_height / set_obj_ximage_height => 1,
        obj_ximage_depth / set_obj_ximage_depth => 2,
        obj_ximage_attr / set_obj_ximage_attr => 3,
        obj_ximage_data / set_obj_ximage_data => 4,
    );
    pdf_mem_accessors!(obj_outline_ptr;
        obj_outline_title / set_obj_outline_title => 0,
        obj_outline_parent / set_obj_outline_parent => 1,
        obj_outline_prev / set_obj_outline_prev => 2,
        obj_outline_next / set_obj_outline_next => 3,
        obj_outline_first / set_obj_outline_first => 4,
        obj_outline_last / set_obj_outline_last => 5,
        obj_outline_action_objnum / set_obj_outline_action_objnum => 6,
        obj_outline_attr / set_obj_outline_attr => 7,
    );
    pdf_mem_accessors!(obj_bead_ptr;
        obj_bead_rect / set_obj_bead_rect => 0,
        obj_bead_page / set_obj_bead_page => 1,
        obj_bead_next / set_obj_bead_next => 2,
        obj_bead_prev / set_obj_bead_prev => 3,
        obj_bead_attr / set_obj_bead_attr => 4,
    );

    // ---- Input/list/object/mark/trie state field accessors ----
    field_accessors!(cur_input;
        loc / set_loc => loc_field: i32,
        state / set_state => state_field: i32,
        index / set_index => index_field: i32,
        start / set_start => start_field: i32,
        limit / set_limit => limit_field: i32,
        name / set_name => name_field: i32,
        synctex_tag / set_synctex_tag => synctex_tag_field: i32,
    );
    field_accessors!(cur_list;
        mode / set_mode => mode_field: i32,
        head / set_head => head_field: i32,
        tail / set_tail => tail_field: i32,
        eTeX_aux / set_eTeX_aux => eTeX_aux_field: i32,
        prev_graf / set_prev_graf => pg_field: i32,
        aux / set_aux => aux_field: Word,
        mode_line / set_mode_line => ml_field: i32,
    );
    field_accessors!(word cur_list.aux_field;
        prev_depth / set_prev_depth => sc / set_sc,
        space_factor / set_space_factor => lh / set_lh,
        clang / set_clang => rh / set_rh,
        incompleat_noad / set_incompleat_noad => int / set_int,
    );
    field_accessors!(word tmp_w;
        tmp_b0 / set_tmp_b0 => q0 / set_q0,
        tmp_b1 / set_tmp_b1 => q1 / set_q1,
        tmp_b2 / set_tmp_b2 => q2 / set_q2,
        tmp_b3 / set_tmp_b3 => q3 / set_q3,
        tmp_int / set_tmp_int => int / set_int,
    );
    field_accessors!(idx obj_tab;
        obj_info / set_obj_info => int0: i32,
        obj_link / set_obj_link => int1: i32,
        obj_offset / set_obj_offset => int2: i64,
        obj_os_idx / set_obj_os_idx => int3: i32,
        obj_aux / set_obj_aux => int4: i32,
    );
    field_accessors!(slot cur_mark : i32;
        top_mark / set_top_mark => TOP_MARK_CODE,
        first_mark / set_first_mark => FIRST_MARK_CODE,
        bot_mark / set_bot_mark => BOT_MARK_CODE,
        split_first_mark / set_split_first_mark => SPLIT_FIRST_MARK_CODE,
        split_bot_mark / set_split_bot_mark => SPLIT_BOT_MARK_CODE,
    );
    field_accessors!(slot trie_l : i32;
        trie_root / set_trie_root => 0,
    );
    field_accessors!(slot sa_root : i32;
        sa_mark / set_sa_mark => MARK_VAL,
    );
    field_accessors!(slot trie_r : i32;
        hyph_root / set_hyph_root => 0,
    );
    field_accessors!(slot disc_ptr : i32;
        tail_page_disc / set_tail_page_disc => COPY_CODE,
        page_disc / set_page_disc => LAST_BOX_CODE,
        split_disc / set_split_disc => VSPLIT_CODE,
    );

    // ---- Math extension params, FourQuarters fields, and node sub-field offsets ----
    compact_getters!(one mathex;
        default_rule_thickness => 8,
        big_op_spacing1 => 9,
        big_op_spacing2 => 10,
        big_op_spacing3 => 11,
        big_op_spacing4 => 12,
        big_op_spacing5 => 13,
    );
    compact_getters!(qqqq;
        skip_byte => b0,
        next_char => b1,
        op_byte => b2,
        rem_byte => b3,
        ext_top => b0,
        ext_mid => b1,
        ext_bot => b2,
        ext_rep => b3,
        height_depth => b1,
    );
    compact_getters!(offset;
        lig_char => 1,
        nucleus => 1,
        supscr => 2,
        subscr => 3,
        left_delimiter => 4,
        right_delimiter => 5,
        accent_chr => 4,
    );

    // ---- Custom inline helpers ----
    #[inline(always)] pub fn length(&self, p: i32) -> i32 { self.str_start[p + 1] - self.str_start[p] }
    #[inline(always)] pub fn cur_length(&self) -> i32 { self.pool_ptr - self.str_start[self.str_ptr] }
    #[inline(always)] pub fn append_char(&mut self, p: i32) { self.str_pool.put(self.pool_ptr, p); self.pool_ptr += 1; }
    #[inline(always)] pub fn flush_char(&mut self) { self.pool_ptr -= 1; }
    #[inline(always)] pub fn str_room(&mut self, p: i32) { if self.pool_ptr + p > self.pool_size { self.overflow(b"pool size", self.pool_size - self.init_pool_ptr); } }
    #[inline(always)] pub fn flush_string(&mut self) { self.str_ptr -= 1; self.pool_ptr = self.str_start[self.str_ptr]; }
    #[inline(always)] pub fn check_interrupt(&mut self) { if self.interrupt != 0 { self.pause_for_instructions(); } }
    #[inline(always)] pub fn halfp(&self, p: i32) -> i32 { p / 2 }
    #[inline(always)] pub fn next_random(&mut self) { if self.j_random == 0 { self.new_randoms(); } else { self.j_random -= 1; } }
    #[inline(always)] pub fn free_avail(&mut self, p: i32) { self.set_link(p, self.avail); self.avail = p; self.dyn_used -= 1; }
    #[inline(always)] pub fn is_empty(&self, p: i32) -> bool { self.link(p) == EMPTY_FLAG }
    #[inline(always)] pub fn glue_set(&self, p: i32) -> f64 { self.mem[p + GLUE_OFFSET].gr() }
    #[inline(always)] pub fn set_glue_set(&mut self, p: i32, v: f64) { self.mem[p + GLUE_OFFSET].set_gr(v); }
    #[inline(always)] pub fn is_running(&self, p: i32) -> bool { p == NULL_FLAG }
    #[inline(always)] pub fn lig_ptr(&self, p: i32) -> i32 { self.link(self.lig_char(p)) }
    #[inline(always)] pub fn set_lig_ptr(&mut self, p: i32, v: i32) { self.set_link(self.lig_char(p), v); }
    #[inline(always)] pub fn end_LR(&self, p: i32) -> bool { (self.subtype(p) & 1) != 0 }
    #[inline(always)] pub fn end_LR_type(&self, p: i32) -> i32 { L_CODE * (self.subtype(p) / L_CODE) + END_M_CODE }
    #[inline(always)] pub fn begin_LR_type(&self, p: i32) -> i32 { p - AFTER + BEFORE }
    #[inline(always)] pub fn precedes_break(&self, p: i32) -> bool { self.ty(p) < MATH_NODE }
    #[inline(always)] pub fn non_discardable(&self, p: i32) -> bool { self.ty(p) < MATH_NODE }
    #[inline(always)] pub fn node_list_display(&mut self, p: i32) { self.append_char(b'.' as i32); self.show_node_list(p); self.flush_char(); }
    #[inline(always)] pub fn fast_delete_glue_ref(&mut self, p: i32) { if self.glue_ref_count(p) == NULL { self.free_node(p, GLUE_SPEC_SIZE); } else { self.set_glue_ref_count(p, self.glue_ref_count(p) - 1); } }
    #[inline(always)] pub fn add_glue_ref(&mut self, p: i32) { self.set_glue_ref_count(p, self.glue_ref_count(p) + 1); }
    #[inline(always)] pub fn tail_append(&mut self, p: i32) { self.prev_tail = self.tail(); self.set_link(self.tail(), p); self.set_tail(self.link(self.tail())); }
    #[inline(always)] pub fn insert_before_tail(&mut self, p: i32) { self.set_link(self.prev_tail, p); self.set_link(p, self.tail()); self.prev_tail = p; }
    #[inline(always)] pub fn eq_level_field(&self, p: Word) -> i32 { p.b1() }
    #[inline(always)] pub fn eq_type_field(&self, p: Word) -> i32 { p.b0() }
    #[inline(always)] pub fn equiv_field(&self, p: Word) -> i32 { p.rh() }
    #[inline(always)]
    pub fn check_full_save_stack(&mut self) {
        if self.save_ptr > self.max_save_stack {
            self.max_save_stack = self.save_ptr;
            if self.max_save_stack > self.save_size - 7 { self.overflow(b"save size", self.save_size); }
        }
    }
    #[inline(always)] pub fn saved(&self, p: i32) -> i32 { self.save_stack[self.save_ptr + p].int() }
    #[inline(always)] pub fn set_saved(&mut self, p: i32, v: i32) { self.save_stack[self.save_ptr + p].set_int(v); }
    #[inline(always)] pub fn terminal_input(&self) -> bool { self.name() == 0 }
    #[inline(always)]
    pub fn set_trick_count(&mut self) {
        self.first_count = self.tally;
        self.trick_count = (self.tally + 1 + self.error_line - self.half_error_line).max(self.error_line);
    }
    #[inline(always)]
    pub fn push_input(&mut self) {
        if self.input_ptr > self.max_in_stack {
            self.max_in_stack = self.input_ptr;
            if self.input_ptr == self.stack_size { self.overflow(b"input stack size", self.stack_size); }
        }
        self.input_stack[self.input_ptr] = self.cur_input;
        self.input_ptr += 1;
    }
    #[inline(always)] pub fn pop_input(&mut self) { self.input_ptr -= 1; self.cur_input = self.input_stack[self.input_ptr]; }
    #[inline(always)] pub fn back_list(&mut self, p: i32) { self.begin_token_list(p, BACKED_UP); }
    #[inline(always)] pub fn ins_list(&mut self, p: i32) { self.begin_token_list(p, INSERTED); }
    #[inline(always)] pub fn is_hex(&self, p: i32) -> bool { (b'0' as i32..=b'9' as i32).contains(&p) || (b'a' as i32..=b'f' as i32).contains(&p) }
    #[inline(always)] pub fn end_line_char_inactive(&self) -> bool { self.end_line_char() < 0 || self.end_line_char() > 255 }
    #[inline(always)]
    pub fn get_x_token_or_active_char(&mut self) {
        self.get_x_token();
        if self.cur_cmd == RELAX && self.cur_chr == NO_EXPAND_FLAG {
            self.cur_cmd = ACTIVE_CHAR;
            self.cur_chr = self.cur_tok - CS_TOKEN_FLAG - ACTIVE_BASE;
        }
    }
    #[inline(always)] pub fn pack_cur_name(&mut self) { self.pack_file_name(self.cur_name, self.cur_area, self.cur_ext); }
    #[inline(always)] pub fn char_exists(&self, p: FourQuarters) -> bool { p.b0 > MIN_QUARTERWORD }
    #[inline(always)] pub fn char_tag(&self, p: FourQuarters) -> i32 { p.b2 % 4 }
    #[inline(always)] pub fn dvi_out(&mut self, p: i32) { self.dvi_buf.put(self.dvi_ptr, p); self.dvi_ptr += 1; if self.dvi_ptr == self.dvi_limit { self.dvi_swap(); } }
    #[inline(always)] pub fn reflected(&self) -> i32 { 1 - self.cur_dir }
    #[inline(always)] pub fn flushable(&self, p: i32) -> bool { p == self.str_ptr - 1 }
    #[inline(always)] pub fn pdf_offset(&self) -> i64 { self.pdf_gone + self.pdf_ptr as i64 }
    #[inline(always)] pub fn pdf_print_nl(&mut self) { self.pdf_out(PDF_NEW_LINE_CHAR); }
    #[inline(always)] pub fn pdf_print_ln(&mut self, p: i32) { self.pdf_print(p); self.pdf_print_nl(); }
    #[inline(always)] pub fn pdf_print_resname_prefix(&mut self) { if self.pdf_resname_prefix != 0 { self.pdf_print(self.pdf_resname_prefix); } }
    #[inline(always)] pub fn set_obj_fresh(&mut self, p: i32) { self.set_obj_offset(p, -2); }
    #[inline(always)] pub fn set_obj_scheduled(&mut self, p: i32) { if self.obj_offset(p) == -2 { self.set_obj_offset(p, -1); } }
    #[inline(always)] pub fn is_obj_scheduled(&self, p: i32) -> bool { self.obj_offset(p) > -2 }
    #[inline(always)] pub fn is_obj_written(&self, p: i32) -> bool { self.obj_offset(p) > -1 }
    #[inline(always)] pub fn set_ff(&mut self, p: i32) { self.ff = if self.pdf_font_num[p] < 0 { -self.pdf_font_num[p] } else { p }; }
    #[inline(always)] pub fn scripts_allowed(&self, p: i32) -> bool { self.ty(p) >= ORD_NOAD && self.ty(p) < LEFT_NOAD }
    #[inline(always)] pub fn mathex(&self, p: i32) -> i32 { self.font_info[p + self.param_base[self.fam_fnt(3 + self.cur_size)]].sc() }
    #[inline(always)] pub fn cramped_style(&self, p: i32) -> i32 { 2 * (p / 2) + CRAMPED }
    #[inline(always)] pub fn sub_style(&self, p: i32) -> i32 { 2 * (p / 4) + SCRIPT_STYLE + CRAMPED }
    #[inline(always)] pub fn sup_style(&self, p: i32) -> i32 { 2 * (p / 4) + SCRIPT_STYLE + (p % 2) }
    #[inline(always)] pub fn num_style(&self, p: i32) -> i32 { p + 2 - 2 * (p / 6) }
    #[inline(always)] pub fn denom_style(&self, p: i32) -> i32 { 2 * (p / 2) + CRAMPED + 2 - 2 * (p / 6) }
    #[inline(always)] pub fn new_hlist(&self, p: i32) -> i32 { self.mem[self.nucleus(p)].int() }
    #[inline(always)] pub fn set_new_hlist(&mut self, p: i32, v: i32) { let i = self.nucleus(p); self.mem[i].set_int(v); }
    #[inline(always)]
    pub fn cp_skipable(&self, p: i32) -> bool {
        if self.is_char_node(p) { return false; }
        match self.ty(p) {
            INS_NODE | MARK_NODE | ADJUST_NODE | PENALTY_NODE => true,
            WHATSIT_NODE => self.subtype(p) != PDF_REFXIMAGE_NODE && self.subtype(p) != PDF_REFXFORM_NODE,
            DISC_NODE => self.pre_break(p) == NULL && self.post_break(p) == NULL && self.replace_count(p) == 0,
            MATH_NODE => self.width(p) == 0,
            KERN_NODE => self.width(p) == 0 || self.subtype(p) == NORMAL || self.subtype(p) == AUTO_KERN,
            GLUE_NODE => self.glue_ptr(p) == ZERO_GLUE,
            HLIST_NODE => self.width(p) == 0 && self.height(p) == 0 && self.depth(p) == 0 && self.list_ptr(p) == NULL,
            _ => false,
        }
    }
    #[inline(always)] pub fn trie_link(&self, p: i32) -> i32 { self.trie_trl[p] }
    #[inline(always)] pub fn set_trie_link(&mut self, p: i32, v: i32) { self.trie_trl[p] = v; }
    #[inline(always)] pub fn trie_char(&self, p: i32) -> i32 { self.trie_trc.at(p) }
    #[inline(always)] pub fn set_trie_char(&mut self, p: i32, v: i32) { self.trie_trc.put(p, v); }
    #[inline(always)] pub fn trie_op(&self, p: i32) -> i32 { self.trie_tro[p] }
    #[inline(always)] pub fn set_trie_op(&mut self, p: i32, v: i32) { self.trie_tro[p] = v; }
    #[inline(always)] pub fn set_cur_lang(&mut self) { let l = self.language(); self.cur_lang = if l <= 0 || l > 255 { 0 } else { l }; }
    #[inline(always)] pub fn trie_back(&self, p: i32) -> i32 { self.trie_tro[p] }
    #[inline(always)] pub fn set_trie_back(&mut self, p: i32, v: i32) { self.trie_tro[p] = v; }
    #[inline(always)] pub fn set_contrib_tail(&mut self, v: i32) { self.nest[0].tail_field = v; }
    #[inline(always)]
    pub fn adjust_space_factor(&mut self) {
        self.main_s = self.sf_code(self.cur_chr);
        if self.main_s == 1000 {
            self.set_space_factor(1000);
        } else if self.main_s < 1000 {
            if self.main_s > 0 { self.set_space_factor(self.main_s); }
        } else if self.space_factor() < 1000 {
            self.set_space_factor(1000);
        } else {
            self.set_space_factor(self.main_s);
        }
    }
    #[inline(always)] pub fn fam_in_range(&self) -> bool { self.cur_fam() >= 0 && self.cur_fam() < 16 }
    #[inline(always)] pub fn add_action_ref(&mut self, p: i32) { self.set_pdf_action_refcount(p, self.pdf_action_refcount(p) + 1); }
    #[inline(always)]
    pub fn delete_action_ref(&mut self, p: i32) {
        if self.pdf_action_refcount(p) == NULL {
            if self.pdf_action_type(p) == PDF_ACTION_USER {
                self.delete_token_ref(self.pdf_action_user_tokens(p));
            } else {
                if self.pdf_action_file(p) != NULL { self.delete_token_ref(self.pdf_action_file(p)); }
                if self.pdf_action_type(p) == PDF_ACTION_PAGE {
                    self.delete_token_ref(self.pdf_action_page_tokens(p));
                } else if (self.pdf_action_named_id(p) & 1) == 1 {
                    self.delete_token_ref(self.pdf_action_id(p));
                }
                if (self.pdf_action_named_id(p) & 2) == 2 { self.delete_token_ref(self.pdf_action_struct_id(p)); }
            }
            self.free_node(p, PDF_ACTION_SIZE);
        } else {
            self.set_pdf_action_refcount(p, self.pdf_action_refcount(p) - 1);
        }
    }
    #[inline(always)]
    pub fn adv_past(&mut self, p: i32) {
        if self.subtype(p) == LANGUAGE_NODE {
            self.cur_lang = self.what_lang(p);
            self.l_hyf = self.what_lhm(p);
            self.r_hyf = self.what_rhm(p);
        }
    }
    #[inline(always)] pub fn pdf_link_stack_top(&self) -> PdfLinkStackRecord { self.pdf_link_stack[self.pdf_link_stack_ptr] }
    #[inline(always)] pub fn set_pdf_link_stack_top(&mut self, v: PdfLinkStackRecord) { self.pdf_link_stack[self.pdf_link_stack_ptr] = v; }
    #[inline(always)] pub fn eTeX_ex(&self) -> bool { self.eTeX_mode == 1 }
    #[inline(always)] pub fn print_if_line(&mut self, p: i32) { if p != 0 { self.print_s(b" entered on line "); self.print_int(p); } }
    #[inline(always)] pub fn TeXXeT_en(&self) -> bool { self.TeXXeT_state() > 0 }
    #[inline(always)]
    pub fn put_LR(&mut self, p: i32) {
        self.temp_ptr = self.get_avail();
        self.set_info(self.temp_ptr, p);
        self.set_link(self.temp_ptr, self.LR_ptr);
        self.LR_ptr = self.temp_ptr;
    }
    #[inline(always)] pub fn push_LR(&mut self, p: i32) { self.put_LR(self.end_LR_type(p)); }
    #[inline(always)] pub fn pop_LR(&mut self) { self.temp_ptr = self.LR_ptr; self.LR_ptr = self.link(self.temp_ptr); self.free_avail(self.temp_ptr); }
    #[inline(always)] pub fn LR_dir(&self, p: i32) -> i32 { self.subtype(p) / R_CODE }
    #[inline(always)]
    pub fn normalize_glue(&mut self, p: i32) {
        if self.stretch(p) == 0 { self.set_stretch_order(p, NORMAL); }
        if self.shrink(p) == 0 { self.set_shrink_order(p, NORMAL); }
    }
    #[inline(always)] pub fn hex_dig1(&self, p: i32) -> i32 { p / 4096 }
    #[inline(always)] pub fn hex_dig2(&self, p: i32) -> i32 { (p / 256) % 16 }
    #[inline(always)] pub fn hex_dig3(&self, p: i32) -> i32 { (p / 16) % 16 }
    #[inline(always)] pub fn hex_dig4(&self, p: i32) -> i32 { p % 16 }
    #[inline(always)] pub fn sa_type(&self, p: i32) -> i32 { self.sa_index(p) / 16 }
    #[inline(always)] pub fn add_sa_ref(&mut self, p: i32) { self.set_sa_ref(p, self.sa_ref(p) + 1); }
    #[inline(always)] pub fn change_box(&mut self, p: i32) { if self.cur_val < 256 { self.set_box_reg(self.cur_val, p); } else { self.set_sa_box(p); } }
    #[inline(always)]
    pub fn set_sa_box(&mut self, p: i32) {
        self.find_sa_element(BOX_VAL, self.cur_val, false);
        if self.cur_ptr != NULL {
            self.set_sa_ptr(self.cur_ptr, p);
            self.add_sa_ref(self.cur_ptr);
            self.delete_sa_ref(self.cur_ptr);
        }
    }
    #[inline(always)]
    pub fn set_hyph_index(&mut self) {
        self.hyph_index = if self.trie_char(self.hyph_start + self.cur_lang) != self.cur_lang { 0 } else { self.trie_link(self.hyph_start + self.cur_lang) };
    }
    #[inline(always)]
    pub fn set_hc0_lc_code(&mut self, p: i32) {
        self.hc[0] = if self.hyph_index == 0 { self.lc_code(p) } else if self.trie_char(self.hyph_index + p) != p { 0 } else { self.trie_op(self.hyph_index + p) };
    }
}

// ---- Hand-written helpers and well-known string constants ----

/// §653 `billion`.
pub const BILLION: f64 = 1000000000.0;

/// §653 `vet_glue(x)`: returns the `glue_temp` the macro would set, clamped to +-billion.
#[inline(always)]
pub fn vet_glue(x: f64) -> f64 { x.clamp(-BILLION, BILLION) }

/// The well-known strings: WEB string literals that must exist as real string numbers, because
/// they are stored in or compared with `str_number` variables.  `get_strings_started` makes them
/// right after the single-character strings, in this order, so `S_EMPTY` is 256 as in tex.ch.
pub const WELL_KNOWN_STRINGS: &[&[u8]] = &[
    b"", b".tex", b".log", b".dvi", b".pdf", b".fls", b".fmt", b".vf", b"texput", b" (INITEX)",
    b"FONT", b"nullfont", b"notexpanded:", b"pdfprimitive", b"endtemplate", b"inaccessible",
    b"endwrite", b"pdftexspace", b"???", b"?",
];
pub const S_EMPTY: i32 = 256;
pub const S_DOT_TEX: i32 = 257;
pub const S_DOT_LOG: i32 = 258;
pub const S_DOT_DVI: i32 = 259;
pub const S_DOT_PDF: i32 = 260;
pub const S_DOT_FLS: i32 = 261;
pub const S_DOT_FMT: i32 = 262;
pub const S_DOT_VF: i32 = 263;
pub const S_TEXPUT: i32 = 264;
pub const S_INITEX_IDENT: i32 = 265;
pub const S_FONT: i32 = 266;
pub const S_NULLFONT: i32 = 267;
pub const S_NOTEXPANDED: i32 = 268;
pub const S_PDFPRIMITIVE: i32 = 269;
pub const S_ENDTEMPLATE: i32 = 270;
pub const S_INACCESSIBLE: i32 = 271;
pub const S_ENDWRITE: i32 = 272;
pub const S_PDFTEXSPACE: i32 = 273;
pub const S_QUESTIONS: i32 = 274;

impl Tex {
    // ---- §54-71 printing literals ----
    #[inline] pub fn print_s(&mut self, s: &[u8]) { for &c in s { self.print_char(c as i32); } }
    pub fn print_nl_s(&mut self, s: &[u8]) {
        if self.selector < NO_PRINT || (self.term_offset > 0 && odd(self.selector)) || (self.file_offset > 0 && self.selector >= LOG_ONLY) {
            self.print_ln();
        }
        self.print_s(s);
    }
    pub fn print_esc_s(&mut self, s: &[u8]) {
        let c = self.escape_char();
        if (0..256).contains(&c) { self.print(c); }
        self.print_s(s);
    }
    #[cold]
    pub fn print_err_s(&mut self, s: &[u8]) {
        if self.interaction == ERROR_STOP_MODE { self.wake_up_terminal(); }
        if self.file_line_error_style_p != 0 { self.print_file_line(); } else { self.print_nl_s(b"! "); }
        self.print_s(s);
    }
    #[cold]
    pub fn print_ignored_err_s(&mut self, s: &[u8]) {
        self.old_selector_ignored_err = self.selector;
        self.selector = LOG_ONLY;
        self.wlog_cr();
        self.wlog_s(b"ignored: ");
        self.print_s(s);
        self.selector = self.old_selector_ignored_err;
    }
    #[cold] pub fn prompt_input_s(&mut self, s: &[u8]) { self.wake_up_terminal(); self.print_s(s); self.term_input(); }
    /// `help0` to `help6`, §79.  Lines are in reading order; stored reversed as `error` expects.
    #[cold]
    pub fn help(&mut self, lines: &[&'static [u8]]) {
        let n = lines.len();
        self.help_ptr = n as i32;
        for (i, l) in lines.iter().enumerate() { self.host.help_line[n - 1 - i] = l; }
    }
    #[inline] pub fn set_help_line(&mut self, k: i32, s: &'static [u8]) { self.host.help_line[k as usize] = s; }
    #[inline] pub fn help_line(&self, k: i32) -> &'static [u8] { self.host.help_line[k as usize] }
    #[inline] pub fn update_terminal(&mut self) { self.host.term_flush(); }
    #[inline(always)] pub fn clear_terminal(&mut self) {}
    #[inline(always)] pub fn wake_up_terminal(&mut self) {}
    #[cold]
    pub fn succumb(&mut self) -> ! {
        if self.interaction == ERROR_STOP_MODE { self.interaction = SCROLL_MODE; }
        if self.log_opened { self.error(); }
        self.history = FATAL_ERROR_STOP;
        self.jump_out();
    }
    pub fn do_final_end(&mut self) -> ! {
        self.update_terminal();
        self.ready_already = 0;
        let code = if self.history != SPOTLESS && self.history != WARNING_ISSUED { 1 } else { 0 };
        self.uexit(code)
    }

    // ---- §105 arithmetic, §140-160 memory, §274 hash, §299-558 misc ----
    #[inline(always)] pub fn nx_plus_y(&mut self, n: i32, x: i32, y: i32) -> i32 { self.mult_and_add(n, x, y, 0o7777777777) }
    #[inline(always)] pub fn mult_integers(&mut self, n: i32, x: i32) -> i32 { self.mult_and_add(n, x, 0, 0o17777777777) }
    #[inline(always)] pub fn is_char_node(&self, p: i32) -> bool { p >= MEM_SPLIT }
    #[inline(always)]
    pub fn fast_get_avail(&mut self) -> i32 {
        let p = self.avail;
        if p == NULL {
            self.get_avail()
        } else {
            self.avail = self.link(p);
            self.set_link(p, NULL);
            #[cfg(any(feature = "stale_audit", feature = "stale_marks"))]
            self.mem[p].set_lh(crate::raw::STALE);
            self.dyn_used += 1;
            p
        }
    }
    #[inline(always)] pub fn append_list(&mut self, a: i32, b: i32) { let t = self.tail(); self.set_link(t, self.link(a)); self.set_tail(b); }
    #[inline(always)] pub fn text(&self, p: i32) -> i32 { self.hash[p] }
    #[inline(always)] pub fn set_text(&mut self, p: i32, s: i32) { self.hash[p] = s; }
    #[inline(always)] pub fn font_id_text(&self, f: i32) -> i32 { self.hash[FONT_ID_BASE + f] }
    #[inline(always)] pub fn set_font_id_text(&mut self, f: i32, s: i32) { self.hash[FONT_ID_BASE + f] = s; }
    #[inline] pub fn assign_trace(&mut self, p: i32, s: &[u8]) { if self.tracing_assigns() > 0 { self.restore_trace(p, s); } }
    pub fn chr_cmd(&mut self, s: &[u8], chr_code: i32) { self.print_s(s); self.print(chr_code); }
    #[inline(always)] pub fn scanned_result(&mut self, v: i32, l: i32) { self.cur_val = v; self.cur_val_level = l; }
    #[inline(always)] pub fn scan_normal_dimen(&mut self) { self.scan_dimen(false, false, false); }
    pub fn ensure_dvi_open(&mut self) {
        if self.output_file_name == 0 {
            if self.job_name == 0 { self.open_log_file(); }
            self.pack_job_name(S_DOT_DVI);
            while !self.b_open_out(DVI_FILE) { self.prompt_file_name(b"file name for output", S_DOT_DVI); }
            self.output_file_name = self.b_make_name_string(DVI_FILE);
        }
    }

    // ---- §580-584 font metrics ----
    #[inline(always)] pub fn char_info(&self, f: i32, c: i32) -> FourQuarters { self.font_info[self.char_base[f] + c].qqqq() }
    #[inline(always)] pub fn orig_char_info(&self, f: i32, c: i32) -> FourQuarters { self.font_info[self.char_base[f] + c].qqqq() }
    #[inline(always)] pub fn char_width(&self, f: i32, q: FourQuarters) -> i32 { self.font_info[self.width_base[f] + q.b0].sc() }
    #[inline(always)] pub fn char_italic(&self, f: i32, q: FourQuarters) -> i32 { self.font_info[self.italic_base[f] + q.b2 / 4].sc() }
    #[inline(always)] pub fn char_height(&self, f: i32, hd: i32) -> i32 { self.font_info[self.height_base[f] + hd / 16].sc() }
    #[inline(always)] pub fn char_depth(&self, f: i32, hd: i32) -> i32 { self.font_info[self.depth_base[f] + hd % 16].sc() }
    #[inline(always)] pub fn char_kern(&self, f: i32, q: FourQuarters) -> i32 { self.font_info[self.kern_base[f] + 256 * q.b2 + q.b3].sc() }
    #[inline(always)] pub fn lig_kern_start(&self, f: i32, q: FourQuarters) -> i32 { self.lig_kern_base[f] + q.b3 }
    #[inline(always)] pub fn lig_kern_restart(&self, f: i32, q: FourQuarters) -> i32 { self.lig_kern_base[f] + 256 * q.b2 + q.b3 + 32768 - KERN_BASE_OFFSET }
    #[inline(always)] pub fn param(&self, k: i32, f: i32) -> i32 { self.font_info[k + self.param_base[f]].sc() }
    #[inline(always)] pub fn set_param(&mut self, k: i32, f: i32, v: i32) { let i = k + self.param_base[f]; self.font_info[i].set_sc(v); }
    compact_getters!(two param;
        slant => SLANT_CODE,
        space => SPACE_CODE,
        space_shrink => SPACE_SHRINK_CODE,
        x_height => X_HEIGHT_CODE,
        quad => QUAD_CODE,
        extra_space => EXTRA_SPACE_CODE,
    );

    // ---- §653, §673 ----
    pub fn round_glue(&mut self, p: i32, this_box: i32, g_sign: i32, g_order: i32, cur_g: &mut i32, cur_glue: &mut f64) {
        self.g = self.glue_ptr(p);
        let g = self.g;
        self.rule_wd = self.width(g).wrapping_sub(*cur_g);
        if g_sign != NORMAL {
            if g_sign == STRETCHING {
                if self.stretch_order(g) == g_order {
                    *cur_glue += self.stretch(g) as f64;
                    *cur_g = round(vet_glue(self.glue_set(this_box) * *cur_glue));
                }
            } else if self.shrink_order(g) == g_order {
                *cur_glue -= self.shrink(g) as f64;
                *cur_g = round(vet_glue(self.glue_set(this_box) * *cur_glue));
            }
        }
        self.rule_wd = self.rule_wd.wrapping_add(*cur_g);
    }
    #[inline] pub fn is_valid_char(&self, f: i32, c: i32) -> bool { self.font_bc[f] <= c && c <= self.font_ec[f] && self.char_exists(self.orig_char_info(f, c)) }

    // ---- §680 the PDF buffer ----
    #[inline(always)]
    pub fn pdf_quick_out(&mut self, c: i32) {
        if self.pdf_buf_is_os { self.pdf_os_buf.put(self.pdf_ptr, c); } else { self.pdf_op_buf.put(self.pdf_ptr, c); }
        self.pdf_ptr += 1;
    }
    #[inline(always)]
    pub fn pdf_room(&mut self, n: i32) {
        if self.pdf_os_mode && n + self.pdf_ptr > self.pdf_buf_size {
            self.pdf_os_get_os_buf(n);
        } else if !self.pdf_os_mode && n > self.pdf_buf_size {
            self.overflow(b"PDF output buffer", PDF_OP_BUF_SIZE);
        } else if !self.pdf_os_mode && n + self.pdf_ptr > self.pdf_buf_size {
            self.pdf_flush();
        }
    }
    #[inline(always)] pub fn pdf_out(&mut self, c: i32) { self.pdf_room(1); self.pdf_quick_out(c); }
    #[inline(always)] pub fn pdf_buf_mut(&mut self) -> &mut [u8] { if self.pdf_buf_is_os { self.pdf_os_buf.as_mut_slice() } else { self.pdf_op_buf.as_mut_slice() } }
    #[inline]
    pub fn pdf_print_s(&mut self, s: &[u8]) {
        let n = s.len() as i32;
        if self.pdf_ptr + n <= self.pdf_buf_size {
            let p = self.pdf_ptr as usize;
            self.pdf_buf_mut()[p..p + s.len()].copy_from_slice(s);
            self.pdf_ptr += n;
        } else {
            self.pdf_print_s_by_byte(s);
        }
    }
    #[cold] #[inline(never)]
    fn pdf_print_s_by_byte(&mut self, s: &[u8]) { for &c in s { self.pdf_out(c as i32); } }
    #[inline] pub fn pdf_print_ln_s(&mut self, s: &[u8]) { self.pdf_print_s(s); self.pdf_print_nl(); }
    #[inline] pub fn pdf_print_int_ln(&mut self, n: impl Into<i64>) { self.pdf_print_int(n); self.pdf_print_nl(); }

    // ---- §816-844 packing, §876 math parameters, §1392 assignments ----
    #[inline(always)] pub fn hpack_natural(&mut self, p: i32) -> i32 { self.hpack(p, 0, ADDITIONAL) }
    #[inline(always)] pub fn vpack_natural(&mut self, p: i32) -> i32 { self.vpackage(p, 0, ADDITIONAL, MAX_DIMEN) }
    #[inline(always)] pub fn vpack(&mut self, p: i32, h: i32, m: i32) -> i32 { self.vpackage(p, h, m, MAX_DIMEN) }
    #[inline(always)] pub fn left_pw(&mut self, p: i32) -> i32 { self.char_pw(p, LEFT_SIDE) }
    #[inline(always)] pub fn right_pw(&mut self, p: i32) -> i32 { self.char_pw(p, RIGHT_SIDE) }
    #[inline(always)] pub fn mathsy(&self, k: i32, s: i32) -> i32 { self.font_info[k + self.param_base[self.fam_fnt(2 + s)]].sc() }
    compact_getters!(two mathsy;
        math_x_height => 5, math_quad => 6, num1 => 8, num2 => 9, num3 => 10, denom1 => 11, denom2 => 12,
        sup1 => 13, sup2 => 14, sup3 => 15, sub1 => 16, sub2 => 17, sup_drop => 18, sub_drop => 19,
        delim1 => 20, delim2 => 21, axis_height => 22,
    );
    #[inline] pub fn define(&mut self, a: i32, p: i32, t: i32, e: i32) { if a >= 4 { self.geq_define(p, t, e); } else { self.eq_define(p, t, e); } }
    #[inline] pub fn word_define(&mut self, a: i32, p: i32, w: i32) { if a >= 4 { self.geq_word_define(p, w); } else { self.eq_word_define(p, w); } }

    // ---- the POD arena, for what were C statics and `^` arrays; see PodVec in raw.rs ----
    pub fn arena_vec<T: Pod>(&mut self, cap: i32) -> PodVec<T> {
        let words = (cap as usize * core::mem::size_of::<T>()).div_ceil(8) as i32;
        let start = self.arena_top;
        if start as usize + words as usize > ARENA_CAP { self.overflow(b"PDF arena size", ARENA_CAP as i32); }
        self.arena_top = start + words;
        PodVec::from_parts(start, cap)
    }
    pub fn arena_push<T: Pod>(&mut self, v: &mut PodVec<T>, x: T) {
        if v.len == v.cap {
            let cap = v.cap.max(8) * 2;
            let size = core::mem::size_of::<T>();
            let words = (v.cap as usize * size).div_ceil(8);
            if v.cap > 0 && v.start as usize + words == self.arena_top as usize {
                let top = v.start as usize + (cap as usize * size).div_ceil(8);
                if top > ARENA_CAP { self.overflow(b"PDF arena size", ARENA_CAP as i32); }
                self.arena_top = top as i32;
                v.cap = cap;
            } else {
                let bigger = self.arena_vec::<T>(cap);
                *v = v.moved_to(bigger, &mut self.arena);
            }
        }
        v.push_within_cap(&mut self.arena, x);
    }

    // ---- §726, §643, §691, §1159, §1820-1839 ----
    pub fn output_one_char(&mut self, f: i32, c: i32) {
        if self.pdf_font_type[f] == NEW_FONT_TYPE { self.do_vf(f); }
        if self.pdf_font_type[f] == VIRTUAL_FONT_TYPE {
            self.do_vf_packet(f, c);
        } else {
            self.pdf_begin_string(f);
            self.pdf_print_char(f, c);
            self.adv_char_width(f, c);
        }
    }
    #[inline(always)] pub fn synch_h(&mut self) { if self.cur_h != self.dvi_h { self.movement(self.cur_h.wrapping_sub(self.dvi_h), RIGHT1); self.dvi_h = self.cur_h; } }
    #[inline(always)] pub fn synch_v(&mut self) { if self.cur_v != self.dvi_v { self.movement(self.cur_v.wrapping_sub(self.dvi_v), DOWN1); self.dvi_v = self.cur_v; } }
    #[inline(always)] pub fn pdf_x(&self, p: i32) -> i32 { p.wrapping_sub(self.pdf_origin_h) }
    #[inline(always)] pub fn pdf_y(&self, p: i32) -> i32 { self.pdf_origin_v.wrapping_sub(p) }
    field_accessors!(slot page_so_far : i64;
        page_goal / set_page_goal => 0, page_total / set_page_total => 1,
        page_shrink / set_page_shrink => 6, page_depth / set_page_depth => 7,
    );
    pub fn sa_define(&mut self, a: i32, e: bool, sp: i32, sv: i32, p: i32, t: i32, v: i32) {
        if e { if a >= 4 { self.gsa_def(sp, sv); } else { self.sa_def(sp, sv); } } else { self.define(a, p, t, v); }
    }
    pub fn sa_word_define(&mut self, a: i32, e: bool, p: i32, w: i32) {
        if e { if a >= 4 { self.gsa_w_def(p, w); } else { self.sa_w_def(p, w); } } else { self.word_define(a, p, w); }
    }
    pub fn sa_def_box(&mut self, a: i32) {
        self.find_sa_element(BOX_VAL, self.cur_val, true);
        if a >= 4 { self.gsa_def(self.cur_ptr, self.cur_box); } else { self.sa_def(self.cur_ptr, self.cur_box); }
    }
    pub fn fetch_box(&mut self) -> i32 {
        if self.cur_val < 256 {
            self.box_reg(self.cur_val)
        } else {
            self.find_sa_element(BOX_VAL, self.cur_val, false);
            if self.cur_ptr == NULL { NULL } else { self.sa_ptr(self.cur_ptr) }
        }
    }
}

