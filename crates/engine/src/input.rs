//! §319-353 Parts 21-23: syntactic routines, input stacks and states.
#![forbid(unsafe_code)]
#![deny(unreachable_patterns, unused_variables)]
#![allow(non_snake_case, unused_mut, unused_imports)]

use crate::access::*;
use crate::consts::*;
use crate::host::*;
use crate::raw::*;
use crate::state::*;

fn esc_lookup(code: i32, tbl: &[(i32, &'static [u8])]) -> Option<&'static [u8]> {
    tbl.iter().find(|&&(k, _)| k == code).map(|&(_, s)| s)
}

impl Tex {
    /// §320
    pub fn print_cmd_chr(&mut self, cmd: i32, chr_code: i32) {
        let (mut cmd, mut chr_code) = (cmd, chr_code);
        let simple_esc: Option<&[u8]> = match cmd {
            ACCENT => Some(b"accent"), ADVANCE => Some(b"advance"), AFTER_ASSIGNMENT => Some(b"afterassignment"),
            AFTER_GROUP => Some(b"aftergroup"), ASSIGN_FONT_DIMEN => Some(b"fontdimen"), BEGIN_GROUP => Some(b"begingroup"),
            BREAK_PENALTY => Some(b"penalty"), CHAR_NUM => Some(b"char"), CS_NAME => Some(b"csname"),
            DEF_FONT => Some(b"font"), LETTERSPACE_FONT => Some(b"letterspacefont"), PDF_COPY_FONT => Some(b"pdfcopyfont"),
            DELIM_NUM => Some(b"delimiter"), DIVIDE => Some(b"divide"), END_CS_NAME => Some(b"endcsname"),
            END_GROUP => Some(b"endgroup"), HALIGN => Some(b"halign"), HRULE => Some(b"hrule"),
            INSERT => Some(b"insert"), MATH_ACCENT => Some(b"mathaccent"), MATH_CHAR_NUM => Some(b"mathchar"),
            MATH_CHOICE => Some(b"mathchoice"), MULTIPLY => Some(b"multiply"), NO_ALIGN => Some(b"noalign"),
            NO_BOUNDARY => Some(b"noboundary"), NON_SCRIPT => Some(b"nonscript"), OMIT => Some(b"omit"),
            RADICAL => Some(b"radical"), RELAX => Some(b"relax"), SET_BOX => Some(b"setbox"),
            SET_PREV_GRAF => Some(b"prevgraf"), VADJUST => Some(b"vadjust"), VCENTER => Some(b"vcenter"),
            VRULE => Some(b"vrule"), PARTOKEN_NAME => Some(b"partokenname"), PAR_END => Some(b"par"),
            MSKIP => Some(b"mskip"), KERN => Some(b"kern"), MKERN => Some(b"mkern"),
            END_TEMPLATE => Some(b"outer endtemplate"),
            _ => None,
        };
        if let Some(s) = simple_esc { self.print_esc_s(s); return; }
        match cmd {
            LEFT_BRACE => self.chr_cmd(b"begin-group character ", chr_code),
            RIGHT_BRACE => self.chr_cmd(b"end-group character ", chr_code),
            MATH_SHIFT => self.chr_cmd(b"math shift character ", chr_code),
            MAC_PARAM => self.chr_cmd(b"macro parameter character ", chr_code),
            SUP_MARK => self.chr_cmd(b"superscript character ", chr_code),
            SUB_MARK => self.chr_cmd(b"subscript character ", chr_code),
            ENDV => self.print_s(b"end of alignment template"),
            SPACER => self.chr_cmd(b"blank space ", chr_code),
            LETTER => self.chr_cmd(b"the letter ", chr_code),
            OTHER_CHAR => self.chr_cmd(b"the character ", chr_code),
            ASSIGN_GLUE | ASSIGN_MU_GLUE => {
                if chr_code < SKIP_BASE { self.print_skip_param(chr_code - GLUE_BASE); }
                else if chr_code < MU_SKIP_BASE { self.print_esc_s(b"skip"); self.print_int(chr_code - SKIP_BASE); }
                else { self.print_esc_s(b"muskip"); self.print_int(chr_code - MU_SKIP_BASE); }
            }
            ASSIGN_TOKS => {
                if chr_code >= TOKS_BASE {
                    self.print_esc_s(b"toks"); self.print_int(chr_code - TOKS_BASE);
                } else {
                    self.print_esc_s(esc_lookup(chr_code, &[
                        (OUTPUT_ROUTINE_LOC, b"output"), (EVERY_PAR_LOC, b"everypar"), (EVERY_MATH_LOC, b"everymath"),
                        (EVERY_DISPLAY_LOC, b"everydisplay"), (EVERY_HBOX_LOC, b"everyhbox"), (EVERY_VBOX_LOC, b"everyvbox"),
                        (EVERY_JOB_LOC, b"everyjob"), (EVERY_CR_LOC, b"everycr"), (EVERY_EOF_LOC, b"everyeof"),
                        (PDF_PAGES_ATTR_LOC, b"pdfpagesattr"), (PDF_PAGE_ATTR_LOC, b"pdfpageattr"),
                        (PDF_PAGE_RESOURCES_LOC, b"pdfpageresources"), (PDF_PK_MODE_LOC, b"pdfpkmode"),
                    ]).unwrap_or(b"errhelp"));
                }
            }
            ASSIGN_INT => {
                if chr_code < COUNT_BASE { self.print_param(chr_code - INT_BASE); }
                else { self.print_esc_s(b"count"); self.print_int(chr_code - COUNT_BASE); }
            }
            ASSIGN_DIMEN => {
                if chr_code < SCALED_BASE { self.print_length_param(chr_code - DIMEN_BASE); }
                else { self.print_esc_s(b"dimen"); self.print_int(chr_code - SCALED_BASE); }
            }
            EX_SPACE => self.print_esc(b' ' as i32),
            ITAL_CORR => self.print_esc(b'/' as i32),
            EXPAND_AFTER => self.print_esc_s(if chr_code == 0 { b"expandafter" } else { b"unless" }),
            IGNORE_SPACES => self.print_esc_s(if chr_code == 0 { b"ignorespaces" } else { b"pdfprimitive" }),
            NO_EXPAND => self.print_esc_s(if chr_code == 0 { b"noexpand" } else { b"pdfprimitive" }),
            READ_TO_CS => self.print_esc_s(if chr_code == 0 { b"read" } else { b"readline" }),
            MARK => { self.print_esc_s(b"mark"); if chr_code > 0 { self.print_char(b's' as i32); } }
            SET_SHAPE => {
                if let Some(s) = esc_lookup(chr_code, &[
                    (PAR_SHAPE_LOC, b"parshape"), (INTER_LINE_PENALTIES_LOC, b"interlinepenalties"),
                    (CLUB_PENALTIES_LOC, b"clubpenalties"), (WIDOW_PENALTIES_LOC, b"widowpenalties"),
                    (DISPLAY_WIDOW_PENALTIES_LOC, b"displaywidowpenalties"),
                ]) { self.print_esc_s(s); }
            }
            THE => self.print_esc_s(if chr_code == 0 { b"the" } else if chr_code == 1 { b"unexpanded" } else { b"detokenize" }),
            TOKS_REGISTER => { self.print_esc_s(b"toks"); if chr_code != MEM_BOT { self.print_sa_num(chr_code); } }
            VALIGN => self.print_esc_s(match chr_code {
                0 => b"valign", BEGIN_L_CODE => b"beginL", END_L_CODE => b"endL", BEGIN_R_CODE => b"beginR", _ => b"endR",
            }),
            INPUT => self.print_esc_s(if chr_code == 0 { b"input" } else if chr_code == 2 { b"scantokens" } else { b"endinput" }),
            TOP_BOT_MARK => {
                self.print_esc_s(match chr_code % MARKS_CODE {
                    FIRST_MARK_CODE => b"firstmark", BOT_MARK_CODE => b"botmark",
                    SPLIT_FIRST_MARK_CODE => b"splitfirstmark", SPLIT_BOT_MARK_CODE => b"splitbotmark",
                    _ => b"topmark",
                });
                if chr_code >= MARKS_CODE { self.print_char(b's' as i32); }
            }
            REGISTER => {
                if chr_code < MEM_BOT || chr_code > LO_MEM_STAT_MAX { cmd = self.sa_type(chr_code); }
                else { cmd = chr_code - MEM_BOT; chr_code = NULL; }
                self.print_esc_s(match cmd { INT_VAL => b"count", DIMEN_VAL => b"dimen", GLUE_VAL => b"skip", _ => b"muskip" });
                if chr_code != NULL { self.print_sa_num(chr_code); }
            }
            SET_AUX => self.print_esc_s(if chr_code == VMODE { b"prevdepth" } else { b"spacefactor" }),
            SET_PAGE_INT => self.print_esc_s(if chr_code == 0 { b"deadcycles" } else if chr_code == 2 { b"interactionmode" } else { b"insertpenalties" }),
            SET_BOX_DIMEN => self.print_esc_s(if chr_code == WIDTH_OFFSET { b"wd" } else if chr_code == HEIGHT_OFFSET { b"ht" } else { b"dp" }),
            LAST_ITEM => {
                const NUMEXPR_CODE: i32 = ETEX_EXPR - INT_VAL + INT_VAL;
                const DIMEXPR_CODE: i32 = ETEX_EXPR - INT_VAL + DIMEN_VAL;
                const GLUEEXPR_CODE: i32 = ETEX_EXPR - INT_VAL + GLUE_VAL;
                const MUEXPR_CODE: i32 = ETEX_EXPR - INT_VAL + MU_VAL;
                self.print_esc_s(esc_lookup(chr_code, &[
                    (INT_VAL, b"lastpenalty"), (DIMEN_VAL, b"lastkern"), (GLUE_VAL, b"lastskip"),
                    (INPUT_LINE_NO_CODE, b"inputlineno"), (LAST_NODE_TYPE_CODE, b"lastnodetype"), (ETEX_VERSION_CODE, b"eTeXversion"),
                    (CURRENT_GROUP_LEVEL_CODE, b"currentgrouplevel"), (CURRENT_GROUP_TYPE_CODE, b"currentgrouptype"),
                    (CURRENT_IF_LEVEL_CODE, b"currentiflevel"), (CURRENT_IF_TYPE_CODE, b"currentiftype"),
                    (CURRENT_IF_BRANCH_CODE, b"currentifbranch"), (FONT_CHAR_WD_CODE, b"fontcharwd"),
                    (FONT_CHAR_HT_CODE, b"fontcharht"), (FONT_CHAR_DP_CODE, b"fontchardp"), (FONT_CHAR_IC_CODE, b"fontcharic"),
                    (PAR_SHAPE_LENGTH_CODE, b"parshapelength"), (PAR_SHAPE_INDENT_CODE, b"parshapeindent"),
                    (PAR_SHAPE_DIMEN_CODE, b"parshapedimen"), (NUMEXPR_CODE, b"numexpr"), (DIMEXPR_CODE, b"dimexpr"),
                    (GLUEEXPR_CODE, b"glueexpr"), (MUEXPR_CODE, b"muexpr"), (GLUE_STRETCH_ORDER_CODE, b"gluestretchorder"),
                    (GLUE_SHRINK_ORDER_CODE, b"glueshrinkorder"), (GLUE_STRETCH_CODE, b"gluestretch"),
                    (GLUE_SHRINK_CODE, b"glueshrink"), (MU_TO_GLUE_CODE, b"mutoglue"), (GLUE_TO_MU_CODE, b"gluetomu"),
                    (PDFTEX_VERSION_CODE, b"pdftexversion"), (PDF_LAST_OBJ_CODE, b"pdflastobj"),
                    (PDF_LAST_XFORM_CODE, b"pdflastxform"), (PDF_LAST_XIMAGE_CODE, b"pdflastximage"),
                    (PDF_LAST_XIMAGE_PAGES_CODE, b"pdflastximagepages"), (PDF_LAST_ANNOT_CODE, b"pdflastannot"),
                    (PDF_LAST_X_POS_CODE, b"pdflastxpos"), (PDF_LAST_Y_POS_CODE, b"pdflastypos"), (PDF_RETVAL_CODE, b"pdfretval"),
                    (PDF_LAST_XIMAGE_COLORDEPTH_CODE, b"pdflastximagecolordepth"), (ELAPSED_TIME_CODE, b"pdfelapsedtime"),
                    (PDF_SHELL_ESCAPE_CODE, b"pdfshellescape"), (RANDOM_SEED_CODE, b"pdfrandomseed"),
                    (PDF_LAST_LINK_CODE, b"pdflastlink"),
                ]).unwrap_or(b"badness"));
            }
            CONVERT => self.print_esc_s(esc_lookup(chr_code, &[
                (NUMBER_CODE, b"number"), (ROMAN_NUMERAL_CODE, b"romannumeral"), (STRING_CODE, b"string"),
                (MEANING_CODE, b"meaning"), (FONT_NAME_CODE, b"fontname"), (ETEX_REVISION_CODE, b"eTeXrevision"),
                (EXPANDED_CODE, b"expanded"), (PDFTEX_REVISION_CODE, b"pdftexrevision"), (PDFTEX_BANNER_CODE, b"pdftexbanner"),
                (PDF_FONT_NAME_CODE, b"pdffontname"), (PDF_FONT_OBJNUM_CODE, b"pdffontobjnum"), (PDF_FONT_SIZE_CODE, b"pdffontsize"),
                (PDF_PAGE_REF_CODE, b"pdfpageref"), (LEFT_MARGIN_KERN_CODE, b"leftmarginkern"),
                (RIGHT_MARGIN_KERN_CODE, b"rightmarginkern"), (PDF_XFORM_NAME_CODE, b"pdfxformname"),
                (PDF_ESCAPE_STRING_CODE, b"pdfescapestring"), (PDF_ESCAPE_NAME_CODE, b"pdfescapename"),
                (PDF_ESCAPE_HEX_CODE, b"pdfescapehex"), (PDF_UNESCAPE_HEX_CODE, b"pdfunescapehex"),
                (PDF_CREATION_DATE_CODE, b"pdfcreationdate"), (PDF_FILE_MOD_DATE_CODE, b"pdffilemoddate"),
                (PDF_FILE_SIZE_CODE, b"pdffilesize"), (PDF_MDFIVE_SUM_CODE, b"pdfmdfivesum"), (PDF_FILE_DUMP_CODE, b"pdffiledump"),
                (PDF_MATCH_CODE, b"pdfmatch"), (PDF_LAST_MATCH_CODE, b"pdflastmatch"), (PDF_STRCMP_CODE, b"pdfstrcmp"),
                (PDF_COLORSTACK_INIT_CODE, b"pdfcolorstackinit"), (UNIFORM_DEVIATE_CODE, b"pdfuniformdeviate"),
                (NORMAL_DEVIATE_CODE, b"pdfnormaldeviate"), (PDF_INSERT_HT_CODE, b"pdfinsertht"),
                (PDF_XIMAGE_BBOX_CODE, b"pdfximagebbox"),
            ]).unwrap_or(b"jobname")),
            IF_TEST => {
                if chr_code >= UNLESS_CODE { self.print_esc_s(b"unless"); }
                self.print_esc_s(esc_lookup(chr_code % UNLESS_CODE, &[
                    (IF_CAT_CODE, b"ifcat"), (IF_INT_CODE, b"ifnum"), (IF_DIM_CODE, b"ifdim"), (IF_ODD_CODE, b"ifodd"),
                    (IF_VMODE_CODE, b"ifvmode"), (IF_HMODE_CODE, b"ifhmode"), (IF_MMODE_CODE, b"ifmmode"),
                    (IF_INNER_CODE, b"ifinner"), (IF_VOID_CODE, b"ifvoid"), (IF_HBOX_CODE, b"ifhbox"), (IF_VBOX_CODE, b"ifvbox"),
                    (IFX_CODE, b"ifx"), (IF_EOF_CODE, b"ifeof"), (IF_TRUE_CODE, b"iftrue"), (IF_FALSE_CODE, b"iffalse"),
                    (IF_CASE_CODE, b"ifcase"), (IF_PDFPRIMITIVE_CODE, b"ifpdfprimitive"), (IF_DEF_CODE, b"ifdefined"),
                    (IF_CS_CODE, b"ifcsname"), (IF_FONT_CHAR_CODE, b"iffontchar"), (IF_IN_CSNAME_CODE, b"ifincsname"),
                    (IF_PDFABS_NUM_CODE, b"ifpdfabsnum"), (IF_PDFABS_DIM_CODE, b"ifpdfabsdim"),
                ]).unwrap_or(b"if"));
            }
            FI_OR_ELSE => self.print_esc_s(if chr_code == FI_CODE { b"fi" } else if chr_code == OR_CODE { b"or" } else { b"else" }),
            TAB_MARK => if chr_code == SPAN_CODE { self.print_esc_s(b"span"); } else { self.chr_cmd(b"alignment tab character ", chr_code); },
            CAR_RET => self.print_esc_s(if chr_code == CR_CODE { b"cr" } else { b"crcr" }),
            SET_PAGE_DIMEN => self.print_esc_s(match chr_code {
                0 => b"pagegoal", 1 => b"pagetotal", 2 => b"pagestretch", 3 => b"pagefilstretch",
                4 => b"pagefillstretch", 5 => b"pagefilllstretch", 6 => b"pageshrink", _ => b"pagedepth",
            }),
            STOP => self.print_esc_s(if chr_code == 1 { b"dump" } else { b"end" }),
            HSKIP => self.print_esc_s(match chr_code { SKIP_CODE => b"hskip", FIL_CODE => b"hfil", FILL_CODE => b"hfill", SS_CODE => b"hss", _ => b"hfilneg" }),
            VSKIP => self.print_esc_s(match chr_code { SKIP_CODE => b"vskip", FIL_CODE => b"vfil", FILL_CODE => b"vfill", SS_CODE => b"vss", _ => b"vfilneg" }),
            HMOVE => self.print_esc_s(if chr_code == 1 { b"moveleft" } else { b"moveright" }),
            VMOVE => self.print_esc_s(if chr_code == 1 { b"raise" } else { b"lower" }),
            MAKE_BOX => {
                const VBOX_CODE: i32 = VTOP_CODE + VMODE;
                self.print_esc_s(match chr_code {
                    BOX_CODE => b"box", COPY_CODE => b"copy", LAST_BOX_CODE => b"lastbox",
                    VSPLIT_CODE => b"vsplit", VTOP_CODE => b"vtop", VBOX_CODE => b"vbox", _ => b"hbox",
                });
            }
            LEADER_SHIP => self.print_esc_s(match chr_code {
                A_LEADERS => b"leaders", C_LEADERS => b"cleaders", X_LEADERS => b"xleaders", _ => b"shipout",
            }),
            START_PAR => self.print_esc_s(if chr_code == 0 { b"noindent" } else if chr_code == 1 { b"indent" } else { b"quitvmode" }),
            REMOVE_ITEM => self.print_esc_s(if chr_code == GLUE_NODE { b"unskip" } else if chr_code == KERN_NODE { b"unkern" } else { b"unpenalty" }),
            UN_HBOX => self.print_esc_s(if chr_code == COPY_CODE { b"unhcopy" } else { b"unhbox" }),
            UN_VBOX => self.print_esc_s(match chr_code {
                COPY_CODE => b"unvcopy", LAST_BOX_CODE => b"pagediscards", VSPLIT_CODE => b"splitdiscards", _ => b"unvbox",
            }),
            DISCRETIONARY => if chr_code == 1 { self.print_esc(b'-' as i32); } else { self.print_esc_s(b"discretionary"); },
            EQ_NO => self.print_esc_s(if chr_code == 1 { b"leqno" } else { b"eqno" }),
            MATH_COMP => self.print_esc_s(match chr_code {
                ORD_NOAD => b"mathord", OP_NOAD => b"mathop", BIN_NOAD => b"mathbin", REL_NOAD => b"mathrel",
                OPEN_NOAD => b"mathopen", CLOSE_NOAD => b"mathclose", PUNCT_NOAD => b"mathpunct",
                INNER_NOAD => b"mathinner", UNDER_NOAD => b"underline", _ => b"overline",
            }),
            LIMIT_SWITCH => self.print_esc_s(if chr_code == LIMITS { b"limits" } else if chr_code == NO_LIMITS { b"nolimits" } else { b"displaylimits" }),
            MATH_STYLE => self.print_style(chr_code),
            ABOVE => {
                const ABOVE_DELIMS: i32 = DELIMITED_CODE + ABOVE_CODE;
                const OVER_DELIMS: i32 = DELIMITED_CODE + OVER_CODE;
                const ATOP_DELIMS: i32 = DELIMITED_CODE + ATOP_CODE;
                self.print_esc_s(match chr_code {
                    OVER_CODE => b"over", ATOP_CODE => b"atop", ABOVE_DELIMS => b"abovewithdelims",
                    OVER_DELIMS => b"overwithdelims", ATOP_DELIMS => b"atopwithdelims", _ => b"above",
                });
            }
            LEFT_RIGHT => self.print_esc_s(if chr_code == LEFT_NOAD { b"left" } else if chr_code == MIDDLE_NOAD { b"middle" } else { b"right" }),
            PREFIX => self.print_esc_s(match chr_code { 1 => b"long", 2 => b"outer", 8 => b"protected", _ => b"global" }),
            DEF => self.print_esc_s(match chr_code { 0 => b"def", 1 => b"gdef", 2 => b"edef", _ => b"xdef" }),
            LET => self.print_esc_s(if chr_code != NORMAL { b"futurelet" } else { b"let" }),
            SHORTHAND_DEF => self.print_esc_s(match chr_code {
                CHAR_DEF_CODE => b"chardef", MATH_CHAR_DEF_CODE => b"mathchardef", COUNT_DEF_CODE => b"countdef",
                DIMEN_DEF_CODE => b"dimendef", SKIP_DEF_CODE => b"skipdef", MU_SKIP_DEF_CODE => b"muskipdef",
                CHAR_SUB_DEF_CODE => b"charsubdef", _ => b"toksdef",
            }),
            CHAR_GIVEN => { self.print_esc_s(b"char"); self.print_hex(chr_code); }
            MATH_GIVEN => { self.print_esc_s(b"mathchar"); self.print_hex(chr_code); }
            DEF_CODE => self.print_esc_s(match chr_code {
                CAT_CODE_BASE => b"catcode", MATH_CODE_BASE => b"mathcode", LC_CODE_BASE => b"lccode",
                UC_CODE_BASE => b"uccode", SF_CODE_BASE => b"sfcode", _ => b"delcode",
            }),
            DEF_FAMILY => self.print_size(chr_code - MATH_FONT_BASE),
            HYPH_DATA => self.print_esc_s(if chr_code == 1 { b"patterns" } else { b"hyphenation" }),
            ASSIGN_FONT_INT => {
                if let Some(s) = esc_lookup(chr_code, &[
                    (0, b"hyphenchar"), (1, b"skewchar"), (LP_CODE_BASE, b"lpcode"), (RP_CODE_BASE, b"rpcode"),
                    (EF_CODE_BASE, b"efcode"), (TAG_CODE, b"tagcode"), (KN_BS_CODE_BASE, b"knbscode"),
                    (ST_BS_CODE_BASE, b"stbscode"), (SH_BS_CODE_BASE, b"shbscode"), (KN_BC_CODE_BASE, b"knbccode"),
                    (KN_AC_CODE_BASE, b"knaccode"), (NO_LIG_CODE, b"pdfnoligatures"),
                ]) { self.print_esc_s(s); }
            }
            SET_FONT => {
                self.print_s(b"select font ");
                self.slow_print(self.font_name[chr_code]);
                if self.font_size[chr_code] != self.font_dsize[chr_code] {
                    self.print_s(b" at ");
                    self.print_scaled(self.font_size[chr_code]);
                    self.print_s(b"pt");
                }
            }
            SET_INTERACTION => self.print_esc_s(match chr_code {
                BATCH_MODE => b"batchmode", NONSTOP_MODE => b"nonstopmode", SCROLL_MODE => b"scrollmode", _ => b"errorstopmode",
            }),
            IN_STREAM => self.print_esc_s(if chr_code == 0 { b"closein" } else { b"openin" }),
            MESSAGE => self.print_esc_s(if chr_code == 0 { b"message" } else { b"errmessage" }),
            CASE_SHIFT => self.print_esc_s(if chr_code == LC_CODE_BASE { b"lowercase" } else { b"uppercase" }),
            XRAY => self.print_esc_s(match chr_code {
                SHOW_BOX_CODE => b"showbox", SHOW_THE_CODE => b"showthe", SHOW_LISTS_CODE => b"showlists",
                SHOW_GROUPS => b"showgroups", SHOW_TOKENS => b"showtokens", SHOW_IFS => b"showifs", _ => b"show",
            }),
            UNDEFINED_CS => self.print_s(b"undefined"),
            CALL | LONG_CALL | OUTER_CALL | LONG_OUTER_CALL => {
                let mut n = cmd - CALL;
                if self.toks[chr_code + 1] == PROTECTED_TOKEN { n += 4; }
                if odd(n / 4) { self.print_esc_s(b"protected"); }
                if odd(n) { self.print_esc_s(b"long"); }
                if odd(n / 2) { self.print_esc_s(b"outer"); }
                if n > 0 { self.print_char(b' ' as i32); }
                self.print_s(b"macro");
            }
            EXTENSION => {
                if let Some(s) = esc_lookup(chr_code, &[
                    (OPEN_NODE, b"openout"), (WRITE_NODE, b"write"), (CLOSE_NODE, b"closeout"), (SPECIAL_NODE, b"special"),
                    (IMMEDIATE_CODE, b"immediate"), (SET_LANGUAGE_CODE, b"setlanguage"), (PDF_ANNOT_NODE, b"pdfannot"),
                    (PDF_CATALOG_CODE, b"pdfcatalog"), (PDF_DEST_NODE, b"pdfdest"), (PDF_END_LINK_NODE, b"pdfendlink"),
                    (PDF_END_THREAD_NODE, b"pdfendthread"), (PDF_FONT_ATTR_CODE, b"pdffontattr"),
                    (PDF_FONT_EXPAND_CODE, b"pdffontexpand"), (PDF_INCLUDE_CHARS_CODE, b"pdfincludechars"),
                    (PDF_INFO_CODE, b"pdfinfo"), (PDF_LITERAL_NODE, b"pdfliteral"), (PDF_COLORSTACK_NODE, b"pdfcolorstack"),
                    (PDF_SETMATRIX_NODE, b"pdfsetmatrix"), (PDF_SAVE_NODE, b"pdfsave"), (PDF_RESTORE_NODE, b"pdfrestore"),
                    (PDF_MAP_FILE_CODE, b"pdfmapfile"), (PDF_MAP_LINE_CODE, b"pdfmapline"), (PDF_NAMES_CODE, b"pdfnames"),
                    (PDF_OBJ_CODE, b"pdfobj"), (PDF_OUTLINE_CODE, b"pdfoutline"), (PDF_REFOBJ_NODE, b"pdfrefobj"),
                    (PDF_REFXFORM_NODE, b"pdfrefxform"), (PDF_REFXIMAGE_NODE, b"pdfrefximage"),
                    (PDF_SAVE_POS_NODE, b"pdfsavepos"), (PDF_SNAP_REF_POINT_NODE, b"pdfsnaprefpoint"),
                    (PDF_SNAPY_COMP_NODE, b"pdfsnapycomp"), (PDF_SNAPY_NODE, b"pdfsnapy"), (PDF_START_LINK_NODE, b"pdfstartlink"),
                    (PDF_START_THREAD_NODE, b"pdfstartthread"), (PDF_THREAD_NODE, b"pdfthread"),
                    (PDF_TRAILER_CODE, b"pdftrailer"), (PDF_TRAILER_ID_CODE, b"pdftrailerid"), (PDF_XFORM_CODE, b"pdfxform"),
                    (PDF_XIMAGE_CODE, b"pdfximage"), (RESET_TIMER_CODE, b"pdfresettimer"),
                    (SET_RANDOM_SEED_CODE, b"pdfsetrandomseed"), (PDF_NOBUILTIN_TOUNICODE_CODE, b"pdfnobuiltintounicode"),
                    (PDF_GLYPH_TO_UNICODE_CODE, b"pdfglyphtounicode"), (PDF_INTERWORD_SPACE_ON_NODE, b"pdfinterwordspaceon"),
                    (PDF_INTERWORD_SPACE_OFF_NODE, b"pdfinterwordspaceoff"), (PDF_FAKE_SPACE_NODE, b"pdffakespace"),
                    (PDF_RUNNING_LINK_OFF_NODE, b"pdfrunninglinkoff"), (PDF_RUNNING_LINK_ON_NODE, b"pdfrunninglinkon"),
                    (PDF_SPACE_FONT_CODE, b"pdfspacefont"),
                ]) { self.print_esc_s(s); } else { self.print_s(b"[unknown extension!]"); }
            }
            _ => self.print_s(b"[unknown command code!]"),
        }
    }

    /// §321
    pub fn show_cur_cmd_chr(&mut self) {
        self.begin_diagnostic();
        self.print_nl(b'{' as i32);
        if self.mode() != self.shown_mode {
            self.print_mode(self.mode());
            self.print_s(b": ");
            self.shown_mode = self.mode();
        }
        self.print_cmd_chr(self.cur_cmd, self.cur_chr);
        if self.tracing_ifs() > 0 && self.cur_cmd >= IF_TEST && self.cur_cmd <= FI_OR_ELSE {
            self.print_s(b": ");
            let (mut n, l) = if self.cur_cmd == FI_OR_ELSE {
                self.print_cmd_chr(IF_TEST, self.cur_if);
                self.print_char(b' ' as i32);
                (0, self.if_line)
            } else {
                (1, self.line)
            };
            let mut p = self.cond_ptr;
            while p != NULL { n += 1; p = self.link(p); }
            self.print_s(b"(level ");
            self.print_int(n);
            self.print_char(b')' as i32);
            self.print_if_line(l);
        }
        self.print_char(b'}' as i32);
        self.end_diagnostic(false);
    }

    /// §328
    #[cold]
    pub fn runaway(&mut self) {
        if self.scanner_status > SKIPPING {
            let m = match self.scanner_status {
                DEFINING => { self.print_nl_s(b"Runaway definition"); self.tb_def_mark }
                MATCHING => { self.print_nl_s(b"Runaway argument"); self.tb_match_mark }
                ALIGNING => { self.print_nl_s(b"Runaway preamble"); self.tb_align_mark }
                _ => { self.print_nl_s(b"Runaway text"); self.tb_def_mark }
            };
            self.print_char(b'?' as i32);
            self.print_ln();
            self.tb_show(m, self.error_line - 10);
        }
    }

    /// §333
    #[cold]
    pub fn show_context(&mut self) {
        self.base_ptr = self.input_ptr;
        self.input_stack[self.base_ptr] = self.cur_input;
        let (mut nn, mut bottom_line) = (-1, false);
        loop {
            self.cur_input = self.input_stack[self.base_ptr];
            if self.state() != TOKEN_LIST && (self.name() > 19 || self.base_ptr == 0) { bottom_line = true; }
            if self.base_ptr == self.input_ptr || bottom_line || nn < self.error_context_lines() {
                if self.base_ptr == self.input_ptr
                    || self.state() != TOKEN_LIST
                    || self.token_type() != BACKED_UP
                    || !self.at_list_end()
                {
                    self.tally = 0;
                    let old_setting = self.selector;
                    let l;
                    if self.state() != TOKEN_LIST {
                        if self.name() <= 17 {
                            if self.terminal_input() {
                                self.print_nl_s(if self.base_ptr == 0 { b"<*>" } else { b"<insert> " });
                            } else {
                                self.print_nl_s(b"<read ");
                                if self.name() == 17 { self.print_char(b'*' as i32); } else { self.print_int(self.name() - 1); }
                                self.print_char(b'>' as i32);
                            }
                        } else {
                            self.print_nl_s(b"l.");
                            self.print_int(if self.index() == self.in_open { self.line } else { self.line_stack[self.index() + 1] });
                        }
                        self.print_char(b' ' as i32);
                        l = self.begin_pseudoprint();
                        let j = if self.buffer.at(self.limit()) == self.end_line_char() { self.limit() } else { self.limit() + 1 };
                        for i in self.start()..j {
                            if i == self.loc() { self.set_trick_count(); }
                            self.print(self.buffer.at(i));
                        }
                    } else {
                        match self.token_type() {
                            PARAMETER => self.print_nl_s(b"<argument> "),
                            U_TEMPLATE | V_TEMPLATE => self.print_nl_s(b"<template> "),
                            BACKED_UP => self.print_nl_s(if self.at_list_end() { b"<recently read> " } else { b"<to be read again> " }),
                            INSERTED | crate::native::CD_LINE_TEXT => self.print_nl_s(b"<inserted text> "),
                            MACRO => { self.print_ln(); self.print_cs(self.name()); }
                            OUTPUT_TEXT => self.print_nl_s(b"<output> "),
                            EVERY_PAR_TEXT => self.print_nl_s(b"<everypar> "),
                            EVERY_MATH_TEXT => self.print_nl_s(b"<everymath> "),
                            EVERY_DISPLAY_TEXT => self.print_nl_s(b"<everydisplay> "),
                            EVERY_HBOX_TEXT => self.print_nl_s(b"<everyhbox> "),
                            EVERY_VBOX_TEXT => self.print_nl_s(b"<everyvbox> "),
                            EVERY_JOB_TEXT => self.print_nl_s(b"<everyjob> "),
                            EVERY_CR_TEXT => self.print_nl_s(b"<everycr> "),
                            MARK_TEXT => self.print_nl_s(b"<mark> "),
                            EVERY_EOF_TEXT => self.print_nl_s(b"<everyeof> "),
                            WRITE_TEXT => self.print_nl_s(b"<write> "),
                            _ => self.print_nl(b'?' as i32),
                        }
                        l = self.begin_pseudoprint();
                        self.show_token_list(self.start() + 1, self.loc(), 100000);
                    }
                    self.selector = old_setting;
                    if self.trick_count == 1000000 { self.set_trick_count(); }
                    let m = self.tally.min(self.trick_count) - self.first_count;
                    let (mut p, n) = if l + self.first_count <= self.half_error_line {
                        (0, l + self.first_count)
                    } else {
                        self.print_s(b"...");
                        (l + self.first_count - self.half_error_line + 3, self.half_error_line)
                    };
                    for q in p..self.first_count { self.print_char(self.trick_buf[q % self.error_line]); }
                    self.print_ln();
                    for _ in 1..=n { self.print_char(b' ' as i32); }
                    p = self.first_count + if m + n <= self.error_line { m } else { self.error_line - n - 3 };
                    for q in self.first_count..p { self.print_char(self.trick_buf[q % self.error_line]); }
                    if m + n > self.error_line { self.print_s(b"..."); }
                    nn += 1;
                }
            } else if nn == self.error_context_lines() {
                self.print_nl_s(b"...");
                nn += 1;
            }
            if bottom_line { break; }
            self.base_ptr -= 1;
        }
        self.cur_input = self.input_stack[self.input_ptr];
    }

    /// §338 `begin_pseudoprint`
    fn begin_pseudoprint(&mut self) -> i32 {
        let l = self.tally;
        self.tally = 0;
        self.selector = PSEUDO;
        self.trick_count = 1000000;
        l
    }

    /// §345
    pub fn begin_token_list(&mut self, p: i32, t: i32) {
        self.push_input();
        self.set_state(TOKEN_LIST);
        self.set_start(p);
        self.set_token_type(t);
        if t >= MACRO {
            self.add_token_ref(p);
            if t == MACRO {
                self.set_param_start(self.param_ptr);
            } else {
                self.set_loc(p + 1);
                if self.tracing_macros() > 1 {
                    self.begin_diagnostic();
                    self.print_nl_s(b"");
                    match t {
                        MARK_TEXT => self.print_esc_s(b"mark"),
                        WRITE_TEXT => self.print_esc_s(b"write"),
                        _ => self.print_cmd_chr(ASSIGN_TOKS, t - OUTPUT_TEXT + OUTPUT_ROUTINE_LOC),
                    }
                    self.print_s(b"->");
                    self.token_show(p);
                    self.end_diagnostic(false);
                }
            }
        } else {
            self.set_loc(p + 1);
        }
    }

    /// §345 for t=parameter
    #[inline(always)]
    pub fn begin_parameter_list(&mut self, p: i32) {
        self.push_input();
        self.set_state(TOKEN_LIST);
        self.set_start(p);
        self.set_token_type(PARAMETER);
        self.set_loc(p + 1);
    }

    /// §345 for t=macro
    #[inline(always)]
    pub fn begin_macro_list(&mut self, p: i32) {
        self.push_input();
        self.set_state(TOKEN_LIST);
        self.set_start(p);
        self.set_token_type(MACRO);
        self.add_token_ref(p);
        self.set_param_start(self.param_ptr);
    }

    /// §346
    pub fn end_token_list(&mut self) {
        if self.interrupt != 0 { return self.end_token_list_interrupted(); }
        self.end_token_list_level();
    }

    #[cold]
    #[inline(never)]
    fn end_token_list_interrupted(&mut self) {
        if self.interrupt == crate::case_memo::CASE_MEMO_INTERRUPT {
            self.case_memo_level_ends();
            self.end_token_list_level();
        } else {
            self.end_token_list_level();
            self.pause_for_instructions();
        }
    }

    #[inline(always)]
    fn end_token_list_level(&mut self) {
        if self.token_type() >= BACKED_UP {
            if self.token_type() <= INSERTED {
                self.flush_list(self.start());
            } else {
                self.delete_token_ref(self.start());
                if self.token_type() == MACRO {
                    while self.param_ptr > self.param_start() {
                        self.param_ptr -= 1;
                        self.arg_release(self.param_stack[self.param_ptr]);
                    }
                } else if self.token_type() == OUTPUT_TEXT && !self.output_can_end {
                    self.fatal_error(b"Unbalanced output routine");
                } else if self.token_type() == crate::native::CD_LINE_TEXT {
                    self.native_line_ended();
                }
            }
        } else if self.token_type() == U_TEMPLATE {
            if self.align_state > 500000 { self.align_state = 0; }
            else { self.fatal_error(b"(interwoven alignment preambles are not allowed)"); }
        }
        self.pop_input();
    }

    /// §347
    pub fn back_input(&mut self) {
        while self.at_list_end() && self.token_type() != V_TEMPLATE && self.token_type() != OUTPUT_TEXT {
            let p = self.start();
            if self.token_type() == BACKED_UP
                && self.toks[p] == 1
                && self.interrupt == 0
                && !self.rec_at_list_end(self.input_stack[self.input_ptr - 1])
            {
                self.toks[p + 1] = self.cur_tok;
                self.toks[p + 2] = 0;
                self.back_input_align_state();
                self.set_loc(p + 1);
                return;
            }
            if !self.end_finished_list() { self.end_token_list(); }
        }
        let p = self.tok_one(self.cur_tok);
        self.back_input_align_state();
        self.push_input();
        self.set_state(TOKEN_LIST);
        self.set_start(p);
        self.set_token_type(BACKED_UP);
        self.set_loc(p + 1);
    }

    #[inline(always)]
    fn back_input_align_state(&mut self) {
        if self.cur_tok < RIGHT_BRACE_LIMIT {
            if self.cur_tok < LEFT_BRACE_LIMIT { self.align_state -= 1; } else { self.align_state += 1; }
        }
    }

    /// §349
    #[cold]
    pub fn back_error(&mut self) {
        self.OK_to_interrupt = false;
        self.back_input();
        self.OK_to_interrupt = true;
        self.error();
    }

    /// §349
    #[cold]
    pub fn ins_error(&mut self) {
        self.OK_to_interrupt = false;
        self.back_input();
        self.set_token_type(INSERTED);
        self.OK_to_interrupt = true;
        self.error();
    }

    /// §350
    pub fn begin_file_reading(&mut self) {
        if self.in_open == self.max_in_open { self.overflow(b"text input levels", self.max_in_open); }
        if self.first == self.buf_size { self.overflow(b"buffer size", self.buf_size); }
        self.in_open += 1;
        self.push_input();
        self.set_index(self.in_open);
        let k = self.index();
        self.source_filename_stack[k] = 0;
        self.full_source_filename_stack[k] = 0;
        self.eof_seen[k] = false;
        self.grp_stack[k] = self.cur_boundary;
        self.if_stack[k] = self.cond_ptr;
        self.line_stack[k] = self.line;
        self.set_start(self.first);
        self.set_state(MID_LINE);
        self.set_name(0);
        self.set_synctex_tag(0);
    }

    /// §351
    pub fn end_file_reading(&mut self) {
        self.first = self.start();
        self.line = self.line_stack[self.index()];
        if self.name() == 18 || self.name() == 19 { self.pseudo_close(); }
        else if self.name() > 17 { self.a_close(self.cur_file()); }
        self.pop_input();
        self.in_open -= 1;
    }

    /// §352
    #[cold]
    pub fn clear_for_error_prompt(&mut self) {
        while self.state() != TOKEN_LIST && self.terminal_input() && self.input_ptr > 0 && self.loc() > self.limit() {
            self.end_file_reading();
        }
        self.print_ln();
        self.clear_terminal();
    }
}
