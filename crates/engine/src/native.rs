//! Native `tikzcd` diagram fast path: takes over a diagram from real PGF when it can prove the result is
//! identical, otherwise leaves state untouched so real PGF runs.
#![forbid(unsafe_code)]
#![deny(unreachable_patterns, unused_variables)]
#![allow(non_snake_case)]

use crate::consts::*;
use crate::host::*;
use crate::raw::*;
use crate::state::*;
use commute::pdf::{self, PdfSink};
use commute::{AllowAll, BoxDim, BoxRef, Color, Diagram, FontParams, LabelFont, Span, UserKey, UserKeys};
use std::fmt::Write as _;

#[cfg(feature = "commute-probe")]
#[path = "native_probe.rs"]
pub mod probe;
#[allow(dead_code)]
#[path = "native_table.rs"]
mod native_table;
#[path = "native_profile.rs"]
mod native_profile;

pub const CD_ARMED: i32 = 0x100;
const _: () = assert!(crate::checkpoint::CK_ARMED < CD_ARMED);
pub const ARMED_BITS: i32 = crate::checkpoint::CK_ARMED | CD_ARMED;
const CD_STEP: i32 = PRIM_EQTB_BASE + PRIM_PRIME + 1;
const CD_RUNS: i32 = CD_STEP + 1;
const CD_RUNS_CHR: i32 = 258;
pub const CD_LINE_TEXT: i32 = WRITE_TEXT + 1;

const PRIMITIVES: [&[u8]; 58] = [
    b"expandafter", b"ifx", b"let", b"fi", b"def", b"else", b"csname", b"endcsname", b"futurelet", b"relax", b"global", b"string", b"edef", b"the", b"ifcsname", b"iffalse", b"noexpand", b"begingroup",
    b"endgroup", b"advance", b"ignorespaces", b"ifdim", b"ifcat", b"ifnum", b"xdef", b"afterassignment", b"iftrue", b"if", b"meaning", b"detokenize", b"romannumeral", b"aftergroup", b"pdfliteral", b"setbox",
    b"divide", b"gdef", b"multiply", b"box", b"ifcase", b"or", b"unskip", b"ifodd", b"wd", b"ht", b"dp", b"long", b"hskip", b"unhbox", b"hss", b"raise", b"hbox", b"hfil", b"scriptstyle", b"vbox", b"lower",
    b"halign", b"pdfcolorstack", b"ifmmode",
];

const MAX_TOKENS: usize = 1 << 16;
const WALK_BUDGET: u32 = 1 << 16;
const WALK_DEPTH: u32 = 64;
const SCAN_BUDGET: u32 = 1 << 18;

macro_rules! define_names {
    ($($ident:ident => $name:literal),* $(,)?) => {
        #[allow(non_camel_case_types)]
        #[repr(i32)]
        enum NameIdx { $($ident,)* }
        $(const $ident: i32 = NameIdx::$ident as i32;)*
        const NAMES: &[&[u8]] = &[$($name,)*];
    };
}
define_names! {
    N_BEGIN => b"begin", N_END => b"end", N_BEGINGROUP => b"begingroup", N_ENDGROUP => b"endgroup",
    N_AFTERGROUP => b"aftergroup", N_UNSKIP => b"unskip", N_IGNORESPACES => b"ignorespaces", N_RELAX => b"relax",
    N_SELECTFONT => b"selectfont", N_LEAVEVMODE => b"leavevmode", N_EVERYMATH => b"everymath", N_EXPANDAFTER => b"expandafter",
    N_THE => b"the", N_SCRIPTSTYLE => b"scriptstyle", N_CURRENT_COLOR => b"current@color",
    N_SERIAL => b"pgf@picture@serial@count", N_FIG_COUNT => b"tikz@fig@count",
    N_MATRIX_ROW => b"pgfmatrixcurrentrow", N_MATRIX_COL => b"pgfmatrixcurrentcolumn", N_MATRIX_NCOLS => b"pgf@matrix@numberofcolumns",
    N_IFPICTURE => b"ifpgfpicture", N_PROTECTED_TESTOPT => b"@protected@testopt", N_TESTOPT => b"@testopt",
    N_PGF_X => b"pgf@x", N_PGF_Y => b"pgf@y",
    N_PICMINX => b"pgf@picminx", N_PICMAXX => b"pgf@picmaxx", N_PICMINY => b"pgf@picminy", N_PICMAXY => b"pgf@picmaxy",
    N_PATHMINX => b"pgf@pathminx", N_PATHMAXX => b"pgf@pathmaxx", N_PATHMINY => b"pgf@pathminy", N_PATHMAXY => b"pgf@pathmaxy",
    N_LINEWIDTH => b"pgflinewidth",
}

const ENV_TABS: [&[u8]; 22] = [
    b"array", b"tabular", b"tabular*", b"tabularx", b"matrix", b"pmatrix", b"bmatrix", b"Bmatrix", b"vmatrix", b"Vmatrix", b"smallmatrix", b"matrix*", b"pmatrix*", b"bmatrix*", b"Bmatrix*", b"vmatrix*", b"Vmatrix*",
    b"cases", b"dcases", b"rcases", b"aligned", b"alignedat",
];
const ENV_LINES: [&[u8]; 5] = [b"subarray", b"split", b"gathered", b"minipage", b"tabbing"];
const ENV_DISPLAY: [&[u8]; 16] = [b"equation", b"equation*", b"displaymath", b"eqnarray", b"eqnarray*", b"align", b"align*", b"flalign", b"flalign*", b"alignat", b"alignat*", b"gather", b"gather*", b"multline", b"multline*", b"math"];

crate::pod_struct! {
    /// POD state of the native path, embedded in `image.rs`'s `Vars`.
    pub struct Vars {
        pub on: bool,
        pub report: bool,
        pub report_names: bool,
        pub active: bool,
        pub ran: bool,
        pub pending_end: bool,
        pub tikzcd_cs: i32,
        pub endtikzcd_cs: i32,
        pub names: A<i32, 34>,
        pub names_done: bool,
        pub profile: i32,
        pub profile_picked: bool,
        pub guards: i32,
        pub session_cs: i32,
        pub session_box: i32,
    }
}

#[derive(Copy, Clone, PartialEq, Eq, Default)]
enum Stage { #[default] Idle, Fonts, FirstBox, EndFonts, AfterBox, LastFonts, Finish }

#[derive(Copy, Clone, Default)]
struct Memo {
    ptr: i32, deps: (u32, u32), stamp: u32, verdict: u8, local: u8, safe: bool,
    all: (u32, u32), closure_ptr: i32, known: bool, closure_local: u8, closure_stamp: u32,
    walk_lost: bool, closure_lost: bool,
}

#[derive(Default)]
struct Balance { conds: [i32; 16], nconds: usize, braces: i32, groups: i32, bgroups: i32, delims: i32, dollars: bool }

impl Balance {
    fn meaning(&mut self, t: i32, chr: i32) -> bool {
        match t {
            IF_TEST => {
                if self.nconds == self.conds.len() { return false; }
                self.conds[self.nconds] = self.braces;
                self.nconds += 1;
            }
            FI_OR_ELSE => {
                if self.nconds == 0 || self.conds[self.nconds - 1] != self.braces { return false; }
                if chr == FI_CODE { self.nconds -= 1; }
            }
            BEGIN_GROUP => self.groups += 1,
            END_GROUP => { self.groups -= 1; return self.groups >= 0; }
            LEFT_BRACE => self.bgroups += 1,
            RIGHT_BRACE => { self.bgroups -= 1; return self.bgroups >= 0; }
            MATH_SHIFT => self.dollars = !self.dollars,
            LEFT_RIGHT if chr == LEFT_NOAD => self.delims += 1,
            LEFT_RIGHT if chr == RIGHT_NOAD => { self.delims -= 1; return self.delims >= 0; }
            _ => {}
        }
        true
    }
    fn closed(&self) -> bool { self.nconds == 0 && self.braces == 0 && self.groups == 0 && self.bgroups == 0 && self.delims == 0 && !self.dollars }
    fn in_group(&self) -> bool { self.braces > 0 || self.groups > 0 || self.bgroups > 0 }
}

#[derive(Copy, Clone, PartialEq, Eq)]
enum Solidity { Solid, Vanishes, Unknown }

#[derive(Default)]
struct ClosureFile { entries: Vec<ClosureEntry>, deps: Vec<i32> }

#[derive(Copy, Clone)]
struct ClosureEntry { cs: i32, ptr: i32, ty: i32, len: u32, sum: u64, deps: (u32, u32) }

const CLOSURE_NOT_THERE: u32 = u32::MAX;

impl ClosureFile {
    fn decode(b: &[u8]) -> Option<ClosureFile> {
        let word = |at: usize| b.get(at..at + 4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]));
        let (n, m) = (word(0)? as usize, word(4)? as usize);
        let deps_at = 8usize.checked_add(n.checked_mul(32)?)?;
        if b.len() != deps_at.checked_add(m.checked_mul(4)?)? { return None; }
        let mut entries = Vec::with_capacity(n);
        for k in 0..n {
            let at = 8 + 32 * k;
            let sum = u64::from_le_bytes(b[at + 16..at + 24].try_into().ok()?);
            let e = ClosureEntry { cs: word(at)? as i32, ptr: word(at + 4)? as i32, ty: word(at + 8)? as i32, len: word(at + 12)?, sum, deps: (word(at + 24)?, word(at + 28)?) };
            if !(0..EQTB_CAP as i32).contains(&e.cs) || e.deps.0 > e.deps.1 || e.deps.1 as usize > m || entries.last().is_some_and(|l: &ClosureEntry| l.cs >= e.cs) {
                return None;
            }
            entries.push(e);
        }
        let mut deps = Vec::with_capacity(m);
        for k in 0..m {
            let d = word(deps_at + 4 * k)? as i32;
            if !(0..EQTB_CAP as i32).contains(&d) { return None; }
            deps.push(d);
        }
        Some(ClosureFile { entries, deps })
    }

    fn encode(&self) -> Vec<u8> {
        let mut o = Vec::with_capacity(8 + 32 * self.entries.len() + 4 * self.deps.len());
        o.extend_from_slice(&(self.entries.len() as u32).to_le_bytes());
        o.extend_from_slice(&(self.deps.len() as u32).to_le_bytes());
        for e in &self.entries {
            for x in [e.cs as u32, e.ptr as u32, e.ty as u32, e.len] { o.extend_from_slice(&x.to_le_bytes()); }
            o.extend_from_slice(&e.sum.to_le_bytes());
            o.extend_from_slice(&e.deps.0.to_le_bytes());
            o.extend_from_slice(&e.deps.1.to_le_bytes());
        }
        for d in &self.deps { o.extend_from_slice(&(*d as u32).to_le_bytes()); }
        o
    }

    fn find(&self, cs: i32) -> Option<ClosureEntry> { self.entries.binary_search_by_key(&cs, |e| e.cs).ok().map(|k| self.entries[k]) }
}

#[derive(Default)]
struct MemoTable { pages: Vec<Option<Box<[Memo; 256]>>> }

impl MemoTable {
    #[inline]
    fn at(&mut self, cs: i32) -> &mut Memo {
        let page = cs as usize >> 8;
        if self.pages.len() <= page { self.pages.resize_with(page + 64, || None); }
        &mut self.pages[page].get_or_insert_with(|| Box::new([Memo::default(); 256]))[cs as usize & 255]
    }
}

#[derive(Default)]
struct CsCache { cs: Vec<i32>, at: i32, has_undef: bool }

#[derive(Copy, Clone, Default)]
struct HeldEntry { ptr: i32, flags: u8 }

const HELD_STOCK_CHECKED: u8 = 1 << 0;
const HELD_STOCK_YES: u8 = 1 << 1;
const HELD_SAFE_YES: u8 = 1 << 2;
const HELD_KNOWN_YES: u8 = 1 << 3;
const HELD_EVERY_SCOPE_CHECKED: u8 = 1 << 4;
const HELD_EVERY_SCOPE_YES: u8 = 1 << 5;

#[derive(Default)]
pub struct HVars {
    library_bp: Option<commute::BpRule>,
    d: Option<Box<Diagram>>,
    tokens: Vec<i32>,
    lines: Vec<i32>,
    bytes: Vec<u8>,
    pos: Vec<u32>,
    found: Found,
    dead: (i32, i32, i32),
    memo: MemoTable,
    deps: Vec<i32>,
    stamp: u32,
    budget: u32,
    scan_budget: core::cell::Cell<u32>,
    safe_seen: Vec<i32>,
    flat: Vec<(i32, i32)>,
    flat_gen: u32,
    closure_file: Option<ClosureFile>,
    closure_new: Vec<i32>,
    closure_from_file: u32,
    closure_has_list: bool,
    prims: Vec<(i32, i32, i32)>,
    stage: Stage,
    next: usize,
    end_fonts: bool,
    boxes: Vec<i32>,
    cell_dims: Vec<BoxDim>,
    label_dims: Vec<BoxDim>,
    level: i32,
    end_line: i32,
    math_groups_left: i32,
    ops: Vec<u8>,
    list: Vec<i32>,
    scratch: Vec<u8>,
    detail: Option<usize>,
    detail_any: Option<usize>,
    any_cs: CsCache,
    reg_cs: CsCache,
    selectfont_cs: CsCache,
    check_hook_cs: CsCache,
    every_scope_cs: CsCache,
    held_macros: std::collections::BTreeMap<i32, HeldEntry>,
    pending_macros: core::cell::RefCell<Vec<(i32, i32, u8)>>,
    base_colors_cache: Option<(Vec<(i32, i32)>, bool)>,
    pending_base_colors: core::cell::RefCell<Option<(Vec<(i32, i32)>, bool)>>,
    cell_prefix: i32,
    culprit: i32,
    chain: Vec<i32>,
    at_text: Vec<u8>,
    preset: Vec<i32>,
    preset_bytes: usize,
    library_gap: bool,
    preset_in_tokens: usize,
    matrix_number: i32,
    stock: Vec<(i32, i32, i32)>,
    math_stock: (i32, i32),
    held_changes: u64,
    held_written: u64,
    pub restart: Option<Box<dyn FnOnce(u64, &'static str)>>,
    pub restarted: Option<&'static str>,
    line_queue: Vec<i32>,
    breaks: Vec<(usize, i32)>,
    layers: (u32, u32),
    color_stack: i32,
    every_loop_changed: bool,
    made: Vec<(Span, (usize, usize))>,
    bytes_inexact: bool,
    styles_seen: u32,
    every_seen: u32,
    absent_at: i32,
    absent_exist: Vec<i32>,
    absent_num_at: i32,
    absent_num_max_r: usize,
    absent_num_max_c: usize,
    absent_num_cells: std::collections::HashSet<(u32, u32)>,
    absent_num_row_exist: Vec<(usize, i32)>,
    absent_num_col_exist: Vec<(usize, i32)>,
    absent_num_diag_exist: Vec<(usize, i32)>,
    absent_num_cell_exist: std::collections::HashMap<(u32, u32), i32>,
    #[cfg(feature = "commute-probe")]
    pub probe: probe::ProbeState,
}

#[derive(Copy, Clone, Default)]
struct Found { level: i32, loc: i32, param: i32, param_loc: i32, lines: i32, is_file: bool }

impl HVars {
    #[inline]
    fn from_library(&self, at: usize) -> usize { if self.library_gap && at > self.preset_bytes { at - 1 } else { at } }
}

struct Rd {
    level: i32, rec: InStateRecord, loc: i32, param: i32, param_loc: i32, scratch: Vec<u8>,
    i: usize, tok_i: usize, base: i32, state: i32, file_pos: usize, lines: i32, started: bool, at: Found,
}

macro_rules! define_reasons {
    ($($ident:ident => $msg:literal),* $(,)?) => {
        #[allow(non_camel_case_types)]
        #[repr(u8)]
        enum ReasonIdx { _None = 0, $($ident,)* }
        $(const $ident: u8 = ReasonIdx::$ident as u8;)*
        const REASONS: &[&str] = &["", $($msg,)*];
    };
}
define_reasons! {
    R_UNDEFINED => "an undefined control sequence in a cell",
    R_STRUCTURE => "a macro in a cell holds a structural token",
    R_CATCODE => "a macro in a cell changes how text is read",
    R_CSNAME => "a macro in a cell computes a name",
    R_PRIMITIVE => "a primitive that cannot stay in a cell",
    R_ALIGNMENT => "alignment tokens in a cell",
    R_PGF => "PGF's or TikZ's internals in a cell",
    R_OUTER => "an outer macro in a cell",
    R_BUDGET => "the macros of a cell go too deep",
    R_ENV => "an environment in a cell has no meaning that can be checked",
    R_POSITION => "something in a cell depends on its place on the page",
    R_GROUP => "a macro in a cell leaves a group or a conditional open",
    R_FORMULA => "a primitive that has no place in a formula",
    R_PEEK => "a macro in a cell looks at what comes next",
    R_PLACE => "a value in a cell that is another in real PGF's cell",
    R_THE => "\\the of what can hold anything",
    R_LEAK => "a cell changes what the path has already read for the whole diagram",
    R_TRACING => "a macro in a cell sets what real PGF would run differently under",
    R_CELL_START => "what starts a cell is expanded before the cell begins",
    R_AFTER_GROUP => "\\aftergroup at the top of a cell, which real PGF's parser then finds",
}

#[inline] fn is_macro_cmd(t: i32) -> bool { (CALL..END_TEMPLATE).contains(&t) }
#[inline] fn is_left_brace(t: i32) -> bool { t < CS_TOKEN_FLAG && t >> 8 == LEFT_BRACE }
#[inline] fn is_right_brace(t: i32) -> bool { t < CS_TOKEN_FLAG && t >> 8 == RIGHT_BRACE }
#[inline] fn is_pgf_name(name: &[u8]) -> bool { name.starts_with(b"pgf") || name.starts_with(b"tikz") }

#[inline]
fn color_matches_model(model: &[u8], c: Color) -> bool {
    matches!((model, c), (b"", _) | (b"gray", Color::Gray(..)) | (b"rgb", Color::Rgb(..)) | (b"cmyk", Color::Cmyk(..)))
}

fn native_diagram_spans(d: &Diagram) -> Vec<Span> {
    let mut spans = Vec::new();
    for (k, c) in d.cells().iter().enumerate() { spans.push(c.font()); spans.extend_from_slice(d.cell_runs(k)); }
    for l in d.labels() { spans.push(l.text); if let LabelFont::Command(f) = l.font { spans.push(f); } }
    spans
}

fn native_is_tracing(code: i32) -> bool {
    matches!(code, TRACING_MACROS_CODE | TRACING_OUTPUT_CODE | TRACING_COMMANDS_CODE | TRACING_RESTORES_CODE | TRACING_ASSIGNS_CODE | TRACING_GROUPS_CODE | TRACING_IFS_CODE | TRACING_SCAN_TOKENS_CODE | TRACING_NESTING_CODE)
}

fn native_aftergroup_of_latex(name: &[u8]) -> bool {
    matches!(name, b"mathversion" | b"mathversion " | b"boldmath" | b"unboldmath")
}

fn native_runs_a_hook(name: &[u8]) -> bool {
    matches!(name, b"UseHook" | b"UseOneTimeHook" | b"UseHookWithArguments" | b"UseOneTimeHookWithArguments" | b"UseSocket" | b"UseExpandableSocket" | b"UseTaggingSocket" | b"UseExpandableTaggingSocket")
}

const OPAQUE_CS: &[u8] = b"QqQ";
const OPAQUE_CHAR: &[u8] = b"QqZ";

fn native_encode(mut n: i32, out: &mut Vec<u8>) {
    loop { out.push(b'a' + (n % 26) as u8); n /= 26; if n == 0 { break; } }
}

fn native_decode(code: &[u8]) -> Option<i32> {
    let mut n = 0i32;
    for &c in code.iter().rev() {
        if !c.is_ascii_lowercase() { return None; }
        n = n.checked_mul(26)?.checked_add((c - b'a') as i32)?;
    }
    (!code.is_empty()).then_some(n)
}

fn native_plain_char(c: u8) -> Option<i32> {
    Some(match c {
        b'{' => LEFT_BRACE_TOKEN + c as i32, b'}' => RIGHT_BRACE_TOKEN + c as i32,
        b'$' => MATH_SHIFT_TOKEN + c as i32, b'&' => TAB_TOKEN + c as i32,
        b'#' => MAC_PARAM * 256 + c as i32, b' ' => SPACE_TOKEN,
        b'^' => SUP_MARK * 256 + c as i32, b'_' => SUB_MARK * 256 + c as i32,
        b'\\' | b'%' | b'\r' | b'\n' | b'\t' => return None,
        _ if c.is_ascii_alphabetic() => LETTER_TOKEN + c as i32,
        _ => OTHER_TOKEN + c as i32,
    })
}

#[inline] fn native_char_is_plain(t: i32) -> bool { native_plain_char((t & 255) as u8) == Some(t) }
#[inline] fn next_is_letter(t: Option<&i32>) -> bool { t.is_some_and(|&t| t < CS_TOKEN_FLAG && ((t & 255) as u8).is_ascii_alphabetic()) }

fn native_scratch_name(name: &[u8]) -> bool {
    [&b"@temp"[..], b"@gtemp", b"reserved@", b"@x@", b"@next", b"next"].iter().any(|p| name.starts_with(p))
        || name.ends_with(b"next") || name.ends_with(b"next@") || name == b"l__cmd_args_tl"
}

fn native_structural_name(name: &[u8]) -> bool {
    matches!(name, b"arrow" | b"ar" | b"rar" | b"lar" | b"dar" | b"uar" | b"urar" | b"ular" | b"drar" | b"dlar" | b"endtikzcd" | b"tikzcd" | b"pgfmatrixnextcell" | b"pgfmatrixendrow")
}

fn native_global_param(ty: i32) -> bool { matches!(ty, ASSIGN_INT | ASSIGN_DIMEN | ASSIGN_GLUE | ASSIGN_MU_GLUE | DEF_FAMILY | DEF_CODE) }

fn native_param_is_real_pgfs(code: i32) -> bool {
    matches!(
        code,
        TRACING_ONLINE_CODE | TRACING_MACROS_CODE | TRACING_STATS_CODE | TRACING_PARAGRAPHS_CODE | TRACING_PAGES_CODE | TRACING_OUTPUT_CODE | TRACING_LOST_CHARS_CODE | TRACING_COMMANDS_CODE | TRACING_RESTORES_CODE | TRACING_ASSIGNS_CODE | TRACING_GROUPS_CODE | TRACING_IFS_CODE
            | TRACING_SCAN_TOKENS_CODE | TRACING_NESTING_CODE | SHOW_BOX_BREADTH_CODE | SHOW_BOX_DEPTH_CODE | PAUSING_CODE | GLOBAL_DEFS_CODE
    ) || (PDF_OUTPUT_CODE..PDF_INT_PARS).contains(&code)
}

fn native_direct_denied(ty: i32, chr: i32) -> Option<&'static str> {
    const NEXT: &str = "a prefix in a cell that decides how the next token is read";
    match ty {
        LET | DEF | SHORTHAND_DEF | READ_TO_CS => Some("a control sequence assigned in a cell"),
        EXPAND_AFTER | NO_EXPAND | AFTER_ASSIGNMENT => Some(NEXT),
        CONVERT if chr == STRING_CODE || chr == MEANING_CODE => Some(NEXT),
        HALIGN | VALIGN | MATH_SHIFT | MAC_PARAM => Some("an alignment or a formula begun by a name in a cell"),
        _ => None,
    }
}

fn native_takes_text(name: &[u8]) -> i32 {
    match name {
        b"text" | b"mbox" | b"textrm" | b"textbf" | b"textit" | b"textsf" | b"texttt" | b"textsc" | b"textnormal" | b"textup" | b"textsl" | b"textmd" | b"emph" | b"fbox" | b"framebox" | b"makebox" | b"reflectbox" => 1,
        b"parbox" | b"raisebox" | b"scalebox" | b"rotatebox" | b"colorbox" => 2,
        b"resizebox" | b"fcolorbox" => 3,
        _ => 0,
    }
}

fn native_keeps_text(name: &[u8]) -> bool {
    matches!(name, b"tiny" | b"scriptsize" | b"footnotesize" | b"small" | b"normalsize" | b"large" | b"Large" | b"LARGE" | b"huge" | b"Huge" | b"bfseries" | b"mdseries" | b"itshape" | b"slshape" | b"upshape" | b"scshape" | b"rmfamily" | b"sffamily" | b"ttfamily" | b"normalfont" | b"em" | b"color" | b"textcolor" | b"strut" | b"leavevmode" | b"hspace" | b"quad" | b"qquad" | b"enspace" | b"thinspace" | b"LaTeX" | b"TeX")
}

#[derive(Copy, Clone)]
struct OpenBox { depth: i32, args: i32 }

fn native_opens_argument(t: i32) -> bool { (t < CS_TOKEN_FLAG && t >> 8 == LEFT_BRACE) || t == OTHER_TOKEN + b'[' as i32 }
fn native_in_box(b: Option<OpenBox>, braces: i32) -> bool { b.is_some_and(|b| b.args == 1 && braces > b.depth) }

fn native_close_box(b: &mut Option<OpenBox>, braces: i32, next_opens: bool) {
    if let Some(o) = *b {
        if braces <= o.depth { *b = if o.args > 1 && next_opens { Some(OpenBox { depth: o.depth, args: o.args - 1 }) } else { None }; }
    }
}

fn native_is_math_delimiter(cs: i32) -> bool { [b'(', b')', b'[', b']'].iter().any(|&c| cs == SINGLE_BASE + c as i32) }

fn native_group_end(tokens: &[i32], mut k: usize, b: usize) -> Option<usize> {
    let mut depth = 1;
    while k < b {
        let t = tokens[k];
        k += 1;
        if t < CS_TOKEN_FLAG {
            match t >> 8 {
                LEFT_BRACE => depth += 1,
                RIGHT_BRACE => { depth -= 1; if depth == 0 { return Some(k); } }
                _ => {}
            }
        }
    }
    None
}

impl Tex {
    // ---- Arming ----

    #[cold]
    pub fn native_input_opened(&mut self) {
        if self.ini_version { return; }
        let (a, b) = (self.cur_name, self.cur_ext);
        let name = self.str_pool.range(self.str_start[a], self.str_start[a + 1]);
        let ext = self.str_pool.range(self.str_start[b], self.str_start[b + 1]);
        if (name.ends_with(b"tikzlibrarycd.code") && ext == b".tex") || (name.ends_with(b"tikzlibrarycd.code.tex") && ext.is_empty()) {
            self.v_image.ck.pending |= crate::checkpoint::PENDING_NATIVE;
        }
    }

    #[cold]
    pub fn native_after_prefixed(&mut self) {
        if !self.v_image.cd.on { self.v_image.ck.pending &= !crate::checkpoint::PENDING_NATIVE; return; }
        let cs = self.find_cs(b"tikzcd");
        if cs == UNDEFINED_CONTROL_SEQUENCE { return; }
        let t = self.eq_type(cs);
        if t != CALL { return; }
        self.v_image.ck.pending &= !crate::checkpoint::PENDING_NATIVE;
        if self.prim_text(PRIM_PRIME + 1) != 0 || self.prim_text(PRIM_PRIME + 2) != 0 { return; }
        self.v_image.cd.tikzcd_cs = cs;
        self.set_eq_type(cs, t + CD_ARMED);
        self.eqtb[CD_STEP] = Word::hb(256, RELAX + CD_ARMED, LEVEL_ONE);
        self.eq_flags_update(CD_STEP, RELAX + CD_ARMED);
        let relax = self.text(FROZEN_RELAX);
        self.set_text(CD_STEP, relax);
        self.eqtb[CD_RUNS] = Word::hb(CD_RUNS_CHR, RELAX, LEVEL_ONE);
        self.eq_flags_update(CD_RUNS, RELAX);
        self.set_text(CD_RUNS, relax);
    }

    #[cold]
    #[inline(never)]
    pub fn native_trap(&mut self) {
        self.cur_cmd -= CD_ARMED;
        let cs = self.cur_cs;
        if cs == CD_STEP { self.native_step(); return; }
        if cs == self.v_image.cd.session_cs { self.session_step(); return; }
        if self.tracing_assigns() > 0 || self.tracing_restores() > 0 { self.set_eq_type(cs, self.cur_cmd); }
        if cs == self.v_image.cd.endtikzcd_cs {
            if self.v_image.cd.pending_end {
                self.v_image.cd.pending_end = false;
                self.cur_cmd = RELAX; self.cur_chr = 256;
            }
            return;
        }
        if cs == self.v_image.cd.tikzcd_cs && self.cur_cmd == CALL && self.v_image.ck.at_big_switch
            && self.expand_depth_count == 0 && self.scanner_status == NORMAL && !self.v_image.cd.active
        { self.native_try(); }
    }

    fn native_try(&mut self) {
        match self.native_decide() {
            Err(reason) => {
                if self.session_library_only() {
                    let mut at = core::mem::take(&mut self.host.hv.native.at_text);
                    let culprit = core::mem::take(&mut self.host.hv.native.culprit);
                    if at.is_empty() && culprit != 0 { at = [b"\\", self.native_name(culprit)].concat(); }
                    let why = if at.is_empty() { reason.to_string() } else { format!("{reason}: {}", String::from_utf8_lossy(&at)) };
                    self.session_declined(why);
                    self.cur_cmd = RELAX; self.cur_chr = 256;
                    return;
                }
                if self.session_on() { let why = self.native_decline_text(reason); self.session_real_because(why); }
                if self.v_image.cd.report {
                    let mut text = reason.as_bytes().to_vec();
                    if let Some(k) = self.host.hv.native.detail.take() { text.extend_from_slice(b": "); text.extend_from_slice(self.nt().guard.get(k).0); }
                    if let Some(k) = self.host.hv.native.detail_any.take() { text.extend_from_slice(b": "); text.extend_from_slice(self.nt().guard_any[k]); }
                    let at = core::mem::take(&mut self.host.hv.native.at_text);
                    if !at.is_empty() { text.extend_from_slice(b": "); text.extend_from_slice(&at[..at.len().min(60)]); }
                    let cs = core::mem::take(&mut self.host.hv.native.culprit);
                    if cs != 0 && self.v_image.cd.report_names {
                        text.extend_from_slice(b": "); text.extend_from_slice(self.native_name(cs));
                        for c in core::mem::take(&mut self.host.hv.native.chain) {
                            text.extend_from_slice(b" < "); text.extend_from_slice(self.native_name(c));
                        }
                    }
                    self.native_report(b"[[commute fallback]] ", &text);
                }
            }
            Ok(()) => {
                if self.v_image.cd.report { self.native_report(b"[[commute native]]", b""); }
                self.native_commit();
                self.native_start();
            }
        }
    }

    fn native_report(&mut self, a: &[u8], b: &[u8]) {
        if !self.log_opened { return; }
        let (inside, offset) = (self.file_offset > 0, self.file_offset);
        if inside { self.wlog_cr(); }
        self.wlog_s(a); self.wlog_s(b);
        if inside { self.wlog_s(b" %"); }
        self.wlog_cr();
        self.file_offset = offset;
    }

    // ---- Deciding ----

    fn native_names(&mut self) {
        if self.v_image.cd.names_done { return; }
        self.v_image.cd.names_done = true;
        for (k, n) in NAMES.iter().enumerate() {
            let cs = self.find_cs(n);
            self.v_image.cd.names[k as i32] = if cs == UNDEFINED_CONTROL_SEQUENCE { 0 } else { cs };
        }
        let e = self.find_cs(b"endtikzcd");
        if e != UNDEFINED_CONTROL_SEQUENCE && self.eq_type(e) == CALL {
            self.v_image.cd.endtikzcd_cs = e;
            self.set_eq_type(e, CALL + CD_ARMED);
        }
    }

    fn native_decide(&mut self) -> Result<(), &'static str> {
        self.native_profile_pick();
        self.native_names();
        self.native_checks()?;
        if self.session_library_only() { self.native_session_preset()?; } else { self.native_guards()?; }
        self.native_read()?;
        self.native_bytes()?;
        let font = self.native_font_params();
        let mut d = self.host.hv.native.d.take().unwrap_or_default();
        let r = self.native_parse(&mut d, font);
        self.host.hv.native.d = Some(d);
        r
    }

    fn native_session_preset(&mut self) -> Result<(), &'static str> {
        if !self.host.hv.native.preset.is_empty() { return Ok(()); }
        let Some(mut line) = self.host.hv.session.config.as_ref().map(|c| c.preset.clone()) else { return Ok(()) };
        if line.is_empty() { return Ok(()); }
        for c in &mut line { if *c == b'\n' || *c == b'\r' { *c = b' '; } }
        line.extend_from_slice(&[b',', 13]);
        let mut rd = Rd { level: 0, rec: self.cur_input, loc: 0, param: 0, param_loc: 0, scratch: line, i: 0, tok_i: 0, base: 0, state: MID_LINE, file_pos: 0, lines: 0, started: true, at: Found::default() };
        let mut tokens = Vec::new();
        loop {
            match self.native_file_token(&mut rd)? {
                0 => break,
                t if t == CS_TOKEN_FLAG + self.par_loc => {}
                t => tokens.push(t),
            }
        }
        self.host.hv.native.preset = tokens;
        Ok(())
    }

    pub(crate) fn native_session_reset(&mut self) { self.host.hv.native.dead = (0, 0, 0); }

    pub(crate) fn native_session_shift(&self) -> i32 {
        self.host.hv.native.d.as_ref().map_or(0, |d| {
            let l = d.result();
            (l.base * 65536.0).round() as i32 - (l.miny * 65536.0).round() as i32
        })
    }

    pub(crate) fn native_session_color_stack(&self) -> i32 { self.host.hv.native.color_stack }

    fn native_parse(&mut self, d: &mut Diagram, font: FontParams) -> Result<(), &'static str> {
        let n = self.host.hv.native.preset_bytes;
        let r = d.parse_with(&self.host.hv.native.bytes[..n], &self.host.hv.native.bytes[n..], font, &AllowAll, &DocKeys(&*self));
        self.native_commit_pending_keys();
        if let Err(u) = r {
            if self.v_image.cd.report_names { self.host.hv.native.at_text = d.text(u.at).to_vec(); }
            return Err(u.reason);
        }
        self.native_offsets(d);
        self.native_made(d)?;
        self.native_vet(d)?;
        let left = self.host.hv.native.math_groups_left;
        if left != i32::MAX && !self.native_math_groups_enough(d, left) { return Err("this diagram may use up the math groups"); }
        let hv = &mut self.host.hv.native;
        hv.cell_dims.clear(); hv.cell_dims.resize(d.cells().len(), BoxDim::default());
        hv.label_dims.clear(); hv.label_dims.resize(d.labels().len(), BoxDim::default());
        d.layout(&hv.cell_dims, &hv.label_dims).map_err(|u| u.reason)?;
        if d.has_arrow_to_itself() && !self.session_library_only() { return Err("real PGF warns of an arrow from a node to itself"); }
        if d.opacities().next().is_some() && !self.session_library_only() { return Err("opacity needs a page resource"); }
        if d.has_squiggly() && !self.session_library_only() && !self.native_exists(b"tikz@library@decorations.pathmorphing@loaded") {
            return Err("a squiggly arrow without its library");
        }
        if self.host.hv.native.every_loop_changed && d.has_loop() { return Err("every loop is not as installed, and this diagram has a loop"); }
        let cells: Vec<(u32, u32)> = d.cells().iter().map(|c| (c.row, c.col)).collect();
        self.native_absent_numbered(d.rows(), d.cols(), &cells)
    }

    #[inline] fn native_cmd(&self, cs: i32) -> i32 { self.eq_type(cs) & !ARMED_BITS }
    #[inline] fn native_is_macro(&self, cs: i32) -> bool { cs != UNDEFINED_CONTROL_SEQUENCE && is_macro_cmd(self.native_cmd(cs)) }

    #[inline]
    fn native_plain_body(&self, cs: i32) -> Option<i32> {
        self.native_is_macro(cs).then(|| self.equiv(cs)).filter(|&p| self.toks[p + 1] == END_MATCH_TOKEN).map(|p| p + 2)
    }

    #[inline]
    fn native_body_after_params(&self, ptr: i32) -> Option<i32> {
        let mut p = ptr + 1;
        while self.toks[p] != END_MATCH_TOKEN { if self.toks[p] == 0 { return None; } p += 1; }
        Some(p + 1)
    }

    fn native_cs_cache<'a>(&mut self, pick: fn(&mut HVars) -> &mut CsCache, names: impl ExactSizeIterator<Item = &'a [u8]>) {
        let (n, hash_high) = (names.len(), self.hash_high);
        let c = pick(&mut self.host.hv.native);
        if c.cs.len() == n && (!c.has_undef || c.at == hash_high) { return; }
        let mut cs = core::mem::take(&mut c.cs);
        cs.resize(n, UNDEFINED_CONTROL_SEQUENCE);
        let mut has_undef = false;
        for (k, name) in names.enumerate() {
            if cs[k] == UNDEFINED_CONTROL_SEQUENCE { cs[k] = self.find_cs(name); has_undef |= cs[k] == UNDEFINED_CONTROL_SEQUENCE; }
        }
        let c = pick(&mut self.host.hv.native);
        c.cs = cs; c.at = hash_high; c.has_undef = has_undef;
    }

    fn native_exists(&self, name: &[u8]) -> bool {
        let cs = self.find_cs(name);
        cs != UNDEFINED_CONTROL_SEQUENCE && !matches!(self.native_cmd(cs), UNDEFINED_CS | RELAX)
    }

    fn native_release_held(&mut self, old: i32, new: i32) {
        if old != 0 { self.delete_token_ref(old); }
        if new != 0 { self.add_token_ref(new); }
        if old != new { self.host.hv.native.held_changes += 1; }
    }

    fn native_hold_macro(&mut self, cs: i32, ptr: i32, set_flags: u8) {
        let old = match self.host.hv.native.held_macros.get_mut(&cs) {
            Some(e) if e.ptr == ptr => { e.flags |= set_flags; return; }
            Some(e) => { let old = e.ptr; e.ptr = ptr; e.flags = set_flags; old }
            None => { self.host.hv.native.held_macros.insert(cs, HeldEntry { ptr, flags: set_flags }); 0 }
        };
        self.native_release_held(old, ptr);
    }

    #[inline]
    fn native_held_flag(&self, cs: i32, ptr: i32, mask: u8) -> Option<u8> {
        self.host.hv.native.held_macros.get(&cs).filter(|e| e.ptr == ptr && (e.flags & mask) != 0).map(|e| e.flags)
    }

    fn native_commit_pending_keys(&mut self) {
        let pending = core::mem::take(&mut *self.host.hv.native.pending_macros.borrow_mut());
        for (cs, ptr, flags) in pending { self.native_hold_macro(cs, ptr, flags); }
        let base = self.host.hv.native.pending_base_colors.borrow_mut().take();
        if let Some((entries, res)) = base {
            for &(cs, ptr) in &entries { self.native_hold_macro(cs, ptr, 0); }
            self.host.hv.native.base_colors_cache = Some((entries, res));
        }
    }

    fn native_absent_numbered(&mut self, rows: usize, cols: usize, cells: &[(u32, u32)]) -> Result<(), &'static str> {
        const BAD: &str = "a style of a row or a column";
        let hash_high = self.hash_high;
        if self.host.hv.native.absent_num_at != hash_high || self.host.hv.native.absent_num_at == 0 {
            let hv = &mut self.host.hv.native;
            hv.absent_num_at = hash_high; hv.absent_num_max_r = 0; hv.absent_num_max_c = 0;
            hv.absent_num_cells.clear(); hv.absent_num_row_exist.clear(); hv.absent_num_col_exist.clear();
            hv.absent_num_diag_exist.clear(); hv.absent_num_cell_exist.clear();
        }
        let mut buf = String::new();
        let prev_r = self.host.hv.native.absent_num_max_r;
        if rows > prev_r {
            buf.reserve(64);
            for r in (prev_r + 1)..=rows {
                buf.clear(); let _ = write!(buf, "pgfk@/tikz/row {r}/.@cmd");
                let cs = self.find_cs(buf.as_bytes());
                if cs != UNDEFINED_CONTROL_SEQUENCE { self.host.hv.native.absent_num_row_exist.push((r, cs)); }
                if r != 1 {
                    buf.clear(); let _ = write!(buf, "pgfk@/tikz/commutative diagrams/{r}-row diagram/.@cmd");
                    let cs = self.find_cs(buf.as_bytes());
                    if cs != UNDEFINED_CONTROL_SEQUENCE { self.host.hv.native.absent_num_diag_exist.push((r, cs)); }
                }
            }
            self.host.hv.native.absent_num_max_r = rows;
        }
        let prev_c = self.host.hv.native.absent_num_max_c;
        if cols > prev_c {
            buf.reserve(64);
            for c in (prev_c + 1)..=cols {
                buf.clear(); let _ = write!(buf, "pgfk@/tikz/column {c}/.@cmd");
                let cs = self.find_cs(buf.as_bytes());
                if cs != UNDEFINED_CONTROL_SEQUENCE { self.host.hv.native.absent_num_col_exist.push((c, cs)); }
            }
            self.host.hv.native.absent_num_max_c = cols;
        }
        for &(r, c) in cells {
            if !self.host.hv.native.absent_num_cells.contains(&(r, c)) {
                buf.reserve(64); buf.clear(); let _ = write!(buf, "pgfk@/tikz/row {} column {}/.@cmd", r + 1, c + 1);
                let cs = self.find_cs(buf.as_bytes());
                self.host.hv.native.absent_num_cells.insert((r, c));
                if cs != UNDEFINED_CONTROL_SEQUENCE { self.host.hv.native.absent_num_cell_exist.insert((r, c), cs); }
            }
        }
        let defined = |cs: i32| !matches!(self.native_cmd(cs), UNDEFINED_CS | RELAX);
        let hv = &self.host.hv.native;
        if hv.absent_num_row_exist.iter().any(|&(r, cs)| r <= rows && defined(cs))
            || (!hv.absent_num_cell_exist.is_empty() && cells.iter().any(|k| hv.absent_num_cell_exist.get(k).is_some_and(|&cs| defined(cs))))
            || hv.absent_num_col_exist.iter().any(|&(c, cs)| c <= cols && defined(cs))
            || (rows != 1 && hv.absent_num_diag_exist.iter().any(|&(r, cs)| r == rows && defined(cs)))
        { return Err(BAD); }
        Ok(())
    }

    fn native_guards(&mut self) -> Result<(), &'static str> {
        if self.v_image.cd.guards == 0 { self.native_guards_build(); }
        const CHANGED: &str = "a macro or key of tikz-cd or PGF is not as installed";
        let hv = &mut self.host.hv.native;
        hv.preset.clear(); hv.every_loop_changed = false; hv.styles_seen = 0; hv.every_seen = 0;
        let mut p = self.v_image.cd.guards + 1;
        for k in 0..self.nt().guard.len() {
            let (cs, t, e) = (self.toks[p] - 1, self.toks[p + 1] - 1, self.toks[p + 2] - 1);
            let w = self.eqtb[cs];
            if (cs == 0 || w.b0() & !ARMED_BITS != t || w.rh() != e) && !self.native_guard_again(k, p) && !self.native_guard_told(k) {
                self.host.hv.native.detail = Some(k);
                return Err(CHANGED);
            }
            p += 3;
        }
        self.native_styles_finish()?;
        if !self.native_every_scope_stock() { self.host.hv.native.at_text = b"every scope".to_vec(); return Err(CHANGED); }
        let any = self.nt().guard_any;
        self.native_cs_cache(|hv| &mut hv.any_cs, any.iter().copied());
        for k in 0..any.len() {
            let cs = self.host.hv.native.any_cs.cs[k];
            if !self.native_is_macro(cs) { continue; }
            let ptr = self.equiv(cs);
            if self.native_held_flag(cs, ptr, HELD_KNOWN_YES).is_none() {
                if !self.nt_known(self.native_macro_hash(cs, ptr)) { self.host.hv.native.detail_any = Some(k); return Err(CHANGED); }
                self.native_hold_macro(cs, ptr, HELD_KNOWN_YES);
            }
        }
        let hv = &mut self.host.hv.native;
        if hv.absent_at != self.hash_high || hv.absent_at == 0 {
            hv.absent_at = self.hash_high;
            let mut exist = core::mem::take(&mut hv.absent_exist);
            exist.clear();
            for &n in self.nt().absent {
                let cs = self.find_cs(n);
                if cs != UNDEFINED_CONTROL_SEQUENCE { exist.push(cs); }
            }
            self.host.hv.native.absent_exist = exist;
        }
        for k in 0..self.host.hv.native.absent_exist.len() {
            if !matches!(self.eq_type(self.host.hv.native.absent_exist[k]), UNDEFINED_CS | RELAX) {
                return Err("a style that tikz-cd looks for is defined");
            }
        }
        self.native_registers()
    }

    fn native_every_scope_stock(&mut self) -> bool {
        self.native_cs_cache(|hv| &mut hv.every_scope_cs, [&b"pgfk@/tikz/every scope/.@cmd"[..]].into_iter());
        let cs = self.host.hv.native.every_scope_cs.cs[0];
        if cs == UNDEFINED_CONTROL_SEQUENCE { return true; }
        if !self.native_is_macro(cs) { return false; }
        let ptr = self.equiv(cs);
        if let Some(f) = self.native_held_flag(cs, ptr, HELD_EVERY_SCOPE_CHECKED) { return (f & HELD_EVERY_SCOPE_YES) != 0; }
        let ok = self.native_every_scope_check(ptr);
        self.native_hold_macro(cs, ptr, HELD_EVERY_SCOPE_CHECKED | if ok { HELD_EVERY_SCOPE_YES } else { 0 });
        ok
    }

    fn native_every_scope_check(&self, ptr: i32) -> bool {
        let (also, saved) = (self.find_cs(b"pgfkeysalso"), self.find_cs(b"tikz@intersect@namedpaths@outside"));
        let Some(mut p) = self.native_body_after_params(ptr) else { return false };
        while self.toks[p] != 0 {
            if self.toks[p] != CS_TOKEN_FLAG + also || !is_left_brace(self.toks[p + 1]) { return false; }
            p += 2;
            let (open, mut depth, mut library) = (p, 1, false);
            while depth > 0 {
                let t = self.toks[p];
                if t == 0 { return false; }
                if t < CS_TOKEN_FLAG {
                    match t >> 8 { LEFT_BRACE => depth += 1, RIGHT_BRACE => depth -= 1, _ => {} }
                } else if (saved != UNDEFINED_CONTROL_SEQUENCE && t == CS_TOKEN_FLAG + saved) || self.native_name(t - CS_TOKEN_FLAG).starts_with(b"l__tikzspath_") {
                    library = true;
                }
                p += 1;
            }
            if p - 1 != open && !library { return false; }
        }
        true
    }

    fn native_registers(&mut self) -> Result<(), &'static str> {
        let regs = self.nt().registers;
        self.native_cs_cache(|hv| &mut hv.reg_cs, regs.iter().map(|&(n, _)| n));
        for (k, &(n, installed)) in regs.iter().enumerate() {
            let cs = self.host.hv.native.reg_cs.cs[k];
            if cs == UNDEFINED_CONTROL_SEQUENCE { continue; }
            let v = match self.eq_type(cs) {
                ASSIGN_INT | ASSIGN_DIMEN => self.eqtb[self.equiv(cs)].int(),
                REGISTER => { let p = self.equiv(cs); if p < MEM_BOT || p > LO_MEM_STAT_MAX { self.sa_int(p) } else { 0 } }
                _ => 0,
            };
            if v != installed {
                self.host.hv.native.at_text = n.to_vec();
                return Err("a register that a key of TikZ writes is not as installed");
            }
        }
        Ok(())
    }

    fn native_guard_told(&mut self, k: usize) -> bool {
        const CD: &[u8] = b"pgfk@/tikz/commutative diagrams/";
        let name = self.nt().guard.get(k).0;
        if name == b"pgf@ar@means@>" { return self.native_gt_told(); }
        if name == b"pgfk@/tikz/every loop/.@cmd" || name == b"pgfk@/tikz/every loop/.@body" { self.host.hv.native.every_loop_changed = true; return true; }
        if name == b"iftikzcd@mathmode" { self.native_preset_text(b"math mode=false,"); return true; }
        if let Some(tip) = name.strip_prefix(b"pgf@ar@means@").filter(|t| t.starts_with(b"tikzcd ")) { return self.native_style_entry(k, tip); }
        let Some(key) = name.strip_prefix(CD) else { return false };
        for (bit, every) in [&b"every arrow"[..], b"every label", b"every cell", b"every matrix", b"every diagram"].iter().enumerate() {
            if key.starts_with(every) && matches!(&key[every.len()..], b"/.@cmd" | b"/.@body") {
                if self.host.hv.native.every_seen & 1 << bit != 0 { return true; }
                self.host.hv.native.every_seen |= 1 << bit;
                return self.native_every_appended(every);
            }
        }
        if ((key.starts_with(b"row sep/") || key.starts_with(b"column sep/")) && !key.contains(&b'.'))
            || matches!(key, b"background color" | b"crossing over clearance")
        { return self.native_value_key(key); }
        false
    }

    fn native_value_key(&mut self, key: &[u8]) -> bool {
        let full: Vec<u8> = b"pgfk@/tikz/commutative diagrams/".iter().chain(key).copied().collect();
        let Some(mut p) = self.native_plain_body(self.find_cs(&full)) else { return false };
        self.native_preset_text(key);
        self.native_preset_text(b"={");
        while self.toks[p] != 0 { let x = self.toks[p]; self.host.hv.native.preset.push(x); p += 1; }
        self.native_preset_text(b"},");
        true
    }

    fn native_every_appended(&mut self, every: &[u8]) -> bool {
        let base: Vec<u8> = b"pgfk@/tikz/commutative diagrams/".iter().chain(every).copied().collect();
        let (body_name, cmd_name): (Vec<u8>, Vec<u8>) = (base.iter().chain(b"/.@body").copied().collect(), base.iter().chain(b"/.@cmd").copied().collect());
        let (body, cmd) = (self.find_cs(&body_name), self.find_cs(&cmd_name));
        let Some(stock) = self.nt().guard.find(&body_name) else { return false };
        if body == UNDEFINED_CONTROL_SEQUENCE || cmd == UNDEFINED_CONTROL_SEQUENCE || self.eq_type(body) != CALL || self.eq_type(cmd) != LONG_CALL { return false; }
        let (also, start) = (self.find_cs(b"pgfkeysalso"), self.equiv(body) + 1);
        if self.toks[start] != END_MATCH_TOKEN { return false; }
        let Some(mut q) = self.native_body_after_params(self.equiv(cmd)) else { return false };
        let mut r = start + 1;
        while self.toks[r] != 0 && self.toks[r] == self.toks[q] { r += 1; q += 1; }
        if self.toks[r] != 0 || self.toks[q] != 0 { return false; }
        let (mut p, mut first) = (start + 1, true);
        while self.toks[p] != 0 {
            if self.toks[p] != CS_TOKEN_FLAG + also || !is_left_brace(self.toks[p + 1]) { return false; }
            let (open, mut depth, mut q) = (p + 2, 1, p + 2);
            loop {
                let x = self.toks[q];
                if x == 0 { return false; }
                if x < CS_TOKEN_FLAG {
                    match x >> 8 { LEFT_BRACE => depth += 1, RIGHT_BRACE => depth -= 1, MAC_PARAM | OUT_PARAM => return false, _ => {} }
                }
                if depth == 0 { break; }
                q += 1;
            }
            if first {
                first = false;
                if self.native_macro_hash_to(body, self.equiv(body), q + 1) != stock { return false; }
            } else {
                self.native_preset_text(every); self.native_preset_text(b"/.append style={");
                for i in open..q { let x = self.toks[i]; self.host.hv.native.preset.push(x); }
                self.native_preset_text(b"},");
            }
            p = q + 1;
        }
        !first
    }

    fn native_preset_text(&mut self, text: &[u8]) {
        let hv = &mut self.host.hv.native;
        for &c in text {
            hv.preset.push(match c {
                b'{' => LEFT_BRACE_TOKEN + c as i32, b'}' => RIGHT_BRACE_TOKEN + c as i32, b' ' => SPACE_TOKEN,
                _ if c.is_ascii_alphabetic() => LETTER_TOKEN + c as i32, _ => OTHER_TOKEN + c as i32,
            });
        }
    }

    fn native_gt_told(&mut self) -> bool {
        let Some(mut p) = self.native_plain_body(self.find_cs(b"pgf@ar@means@>")) else { return false };
        let mut text = Vec::new();
        while self.toks[p] != 0 {
            if self.toks[p] < CS_TOKEN_FLAG { text.push((self.toks[p] & 255) as u8); }
            p += 1;
        }
        let word: &[u8] = match text.as_slice() {
            b"{stealth}{}" if !self.native_exists(b"pgf@ar@means@stealth") => b"stealth",
            b"{latex}{}" if !self.native_exists(b"pgf@ar@means@latex") => b"latex",
            _ => b"other",
        };
        for s in [&b">="[..], word, b","] { self.native_preset_text(s); }
        true
    }

    fn native_style_entry(&mut self, k: usize, tip: &[u8]) -> bool {
        let name = self.nt().guard.get(k).0;
        let cs = self.find_cs(name);
        if cs == UNDEFINED_CONTROL_SEQUENCE { return false; }
        let Some(h) = self.native_meaning_hash(cs) else { return false };
        for (bit, (_, entries)) in self.nt().styles.iter().enumerate() {
            if entries.iter().any(|e| e.0 == name && e.1 == h) { self.host.hv.native.styles_seen |= 1 << bit; return true; }
        }
        self.native_preset_text(tip); self.native_preset_text(b"/.tip=x,");
        true
    }

    fn native_styles_finish(&mut self) -> Result<(), &'static str> {
        const BAD: &str = "tikz-cd's tips are set to no known arrow style";
        let seen = self.host.hv.native.styles_seen;
        if seen == 0 { return Ok(()); }
        let Some((_, (style, entries))) = self.nt().styles.iter().enumerate().find(|(b, _)| seen == 1 << *b) else { return Err(BAD) };
        for s in [&b"arrow style="[..], style, b","] { self.native_preset_text(s); }
        for &(name, h) in entries.iter() {
            let cs = self.find_cs(name);
            if cs == UNDEFINED_CONTROL_SEQUENCE { return Err(BAD); }
            if self.native_meaning_hash(cs) != Some(h) {
                self.native_preset_text(name.strip_prefix(b"pgf@ar@means@").unwrap_or(name));
                self.native_preset_text(b"/.tip=x,");
            }
        }
        Ok(())
    }

    pub fn native_guards_build(&mut self) {
        self.native_profile_pick();
        let m = self.tb_mark();
        for (name, h) in self.nt().guard.iter() {
            let cs = self.find_cs(name);
            let (mut t, mut e) = (-1, -1);
            if cs != UNDEFINED_CONTROL_SEQUENCE && self.native_meaning_hash(cs) == Some(h) {
                let w = self.eqtb[cs];
                let ty = w.b0() & !ARMED_BITS;
                if is_macro_cmd(ty) { self.add_token_ref(w.rh()); }
                (t, e) = (ty, w.rh());
            }
            self.tb_push(if cs == UNDEFINED_CONTROL_SEQUENCE { 1 } else { cs + 1 });
            self.tb_push(if t < 0 { 0xffff } else { t + 1 });
            self.tb_push(e.max(0) + 1);
        }
        self.v_image.cd.guards = self.tb_commit(m);
    }

    fn native_guard_again(&mut self, k: usize, p: i32) -> bool {
        let (name, h) = self.nt().guard.get(k);
        let cs = self.find_cs(name);
        if cs == UNDEFINED_CONTROL_SEQUENCE || self.native_meaning_hash(cs) != Some(h) { return false; }
        let w = self.eqtb[cs];
        let ty = w.b0() & !ARMED_BITS;
        if is_macro_cmd(ty) { self.add_token_ref(w.rh()); }
        self.toks[p] = cs + 1; self.toks[p + 1] = ty + 1; self.toks[p + 2] = w.rh() + 1;
        true
    }

    fn native_active_in_code_stock(&self) -> bool {
        let cs = self.find_cs(b"iftikz@handle@active@code");
        if cs == UNDEFINED_CONTROL_SEQUENCE { return true; }
        let w = self.eqtb[cs];
        w.b0() & !ARMED_BITS == IF_TEST
            && (w.rh() == IF_FALSE_CODE
                || (w.rh() == IF_TRUE_CODE && b";:|!,<>\"'-=.".iter().all(|&c| self.cat_code(c as i32) == OTHER_CHAR) && self.cat_code(b'$' as i32) == MATH_SHIFT))
    }

    fn native_checks(&mut self) -> Result<(), &'static str> {
        if self.pdf_output() <= 0 { return Err("not PDF output"); }
        if self.pausing() > 0 { return Err("\\pausing"); }
        if self.every_hbox() != NULL { return Err("\\everyhbox is not empty"); }
        if self.every_vbox() != NULL { return Err("\\everyvbox is not empty"); }
        if self.global_defs() != 0 { return Err("\\globaldefs is not zero"); }
        if self.escape_char() != b'\\' as i32 { return Err("\\escapechar is not a backslash"); }
        if self.box_max_depth() != MAX_DIMEN { return Err("\\boxmaxdepth has a limit"); }
        if (b'a'..=b'z').chain(b'A'..=b'Z').any(|c| self.cat_code(c as i32) != LETTER) { return Err("a letter of another category"); }
        if !self.native_primitives_stock() { return Err("a primitive of real PGF's has another meaning"); }
        if !self.native_active_in_code_stock() { return Err("`handle active characters in code`, and one of its characters is not as it makes them"); }
        if !self.native_math_stock() { return Err("what each $ runs is not LaTeX's"); }
        self.native_selectfont_stock()?;
        const CHECK_HOOKS: [&[u8]; 4] = [b"__hook selectfont", b"__hook_toplevel selectfont", b"__hook_next selectfont", b"color"];
        self.native_cs_cache(|hv| &mut hv.check_hook_cs, CHECK_HOOKS.into_iter());
        for (k, &name) in CHECK_HOOKS.iter().enumerate() {
            let cs = self.host.hv.native.check_hook_cs.cs[k];
            if self.native_is_macro(cs) {
                let ptr = self.equiv(cs);
                if self.native_held_flag(cs, ptr, HELD_KNOWN_YES).is_some() { continue; }
                if self.nt_known(self.native_macro_hash(cs, ptr)) { self.native_hold_macro(cs, ptr, HELD_KNOWN_YES); continue; }
                if !(name.starts_with(b"__") && self.native_quiet(cs, &mut 4096)) {
                    self.host.hv.native.at_text = name.to_vec();
                    return Err("a macro that real PGF runs by itself is the document's");
                }
            }
        }
        if !self.native_hook_empty(b"env/tikzcd/end") { return Err("a hook at the end of the environment"); }
        if self.TeXXeT_en() { return Err("\\TeXXeTstate is not zero"); }
        if self.native_tracing_on() { return Err("tracing is on"); }
        if [N_BEGINGROUP, N_ENDGROUP, N_AFTERGROUP, N_UNSKIP, N_IGNORESPACES, N_RELAX, N_SELECTFONT, N_LEAVEVMODE, N_EVERYMATH, N_EXPANDAFTER, N_THE, N_SCRIPTSTYLE].iter().any(|&k| self.v_image.cd.names[k] == 0) {
            return Err("not LaTeX");
        }
        let p = self.v_image.cd.names[N_IFPICTURE];
        if p == 0 || self.eq_type(p) != IF_TEST || self.equiv(p) != IF_FALSE_CODE { return Err("inside a picture"); }
        if self.math_surround() != 0 { return Err("\\mathsurround is not zero"); }
        let normal = self.find_cs(b"normalbaselines");
        self.host.hv.native.cell_prefix = 0;
        if !self.native_baselines_normal() {
            if normal == UNDEFINED_CONTROL_SEQUENCE { return Err("no \\normalbaselines"); }
            self.host.hv.native.cell_prefix = CS_TOKEN_FLAG + normal;
        }
        if !self.native_everymath_harmless() { return Err("\\everymath does more than choose a style"); }
        let Some(left) = self.native_math_groups_left() else { return Err("a math version has used up its math groups") };
        self.host.hv.native.math_groups_left = left;
        let Some(ambient) = self.native_ambient_color() else { return Err("the current colour is not in a form that can be read") };
        if !self.native_color_model().is_some_and(|m| color_matches_model(&m, ambient)) { return Err("the current colour is not in xcolor's target model"); }
        let current = self.find_cs(b"XC@current@color");
        if current != UNDEFINED_CONTROL_SEQUENCE && self.native_xcolor_parts(current).is_none_or(|s| !s.1) {
            return Err("the current colour is in a model PGF has no operators for");
        }
        let e = self.v_image.cd.endtikzcd_cs;
        if e == 0 || self.eq_type(e) < CD_ARMED { return Err("\\endtikzcd was changed"); }
        let Some(layers) = self.native_layers() else { return Err("the layers of \\pgfsetlayers have no main") };
        self.host.hv.native.layers = layers;
        let Some(stack) = self.native_color_stack() else { return Err("no colour stack in \\@pdfcolorstack") };
        self.host.hv.native.color_stack = stack;
        Ok(())
    }

    fn native_quiet(&self, cs: i32, budget: &mut u32) -> bool {
        if *budget == 0 { return false; }
        *budget -= 1;
        let mut p = self.equiv(cs) + 1;
        while self.toks[p] != 0 {
            let t = self.toks[p];
            p += 1;
            if t < CS_TOKEN_FLAG { continue; }
            let d = t - CS_TOKEN_FLAG;
            match self.native_cmd(d) {
                PREFIX | MESSAGE | XRAY | EXTENSION | ADVANCE | MULTIPLY | DIVIDE => return false,
                CALL | LONG_CALL if d != cs && !self.native_quiet(d, budget) => return false,
                _ => {}
            }
        }
        true
    }

    fn native_primitives_stock(&mut self) -> bool {
        let same = |t: &Tex, e: &(i32, i32, i32)| { let w = t.eqtb[e.0]; w.b0() & !ARMED_BITS == e.1 && w.rh() == e.2 };
        let mut list = core::mem::take(&mut self.host.hv.native.stock);
        if !list.is_empty() && list.iter().all(|e| same(self, e)) { self.host.hv.native.stock = list; return true; }
        list.clear();
        for name in PRIMITIVES {
            let cs = self.find_cs(name);
            if cs == UNDEFINED_CONTROL_SEQUENCE { return false; }
            let (w, p) = (self.eqtb[cs], self.prim_lookup(self.text(cs)));
            if p == UNDEFINED_PRIMITIVE || self.prim_eq_type(p) != w.b0() & !ARMED_BITS || self.prim_equiv(p) != w.rh() { return false; }
            list.push((cs, w.b0() & !ARMED_BITS, w.rh()));
        }
        self.host.hv.native.stock = list;
        true
    }

    fn native_tokens_are(&self, mut p: i32, names: &[&[u8]]) -> Option<i32> {
        for &name in names {
            let t = self.toks[p];
            let same = match name {
                b"{" => t == LEFT_BRACE_TOKEN + b'{' as i32,
                b"}" => t == RIGHT_BRACE_TOKEN + b'}' as i32,
                _ => t >= CS_TOKEN_FLAG && self.native_name(t - CS_TOKEN_FLAG) == name,
            };
            if !same { return None; }
            p += 1;
        }
        Some(p)
    }

    fn native_math_stock(&mut self) -> bool {
        let (every, check) = (self.every_math(), self.find_cs(b"check@mathfonts"));
        if check == UNDEFINED_CONTROL_SEQUENCE || self.eq_type(check) != CALL { return false; }
        let body = self.equiv(check);
        if self.host.hv.native.math_stock == (every, body) { return true; }
        if every == NULL { return false; }
        let (mut q, mut budget) = (every + 1, 4096);
        for name in [&b"aftergroup"[..], b"@ignorefalse", b"advance", b"@math@level", b"@ne", b"check@mathfonts", b"the", b"everymath"] {
            while self.toks[q] != 0 && self.native_tokens_are(q, &[name]).is_none() {
                let t = self.toks[q];
                if t < CS_TOKEN_FLAG || !self.native_no_trace(t - CS_TOKEN_FLAG, &mut budget) { return false; }
                q += 1;
            }
            if self.toks[q] == 0 { return false; }
            q += 1;
        }
        if self.toks[q] != 0 || self.toks[body + 1] != END_MATCH_TOKEN { return false; }
        const CHECK_BODY: [&[u8]; 16] = [
            b"ifx", b"glb@currsize", b"f@size", b"else", b"glb@settings", b"init@restore@glb@settings", b"fi", b"let", b"curr@math@size", b"f@size", b"def", b"init@restore@glb@settings", b"{", b"aftergroup",
            b"restglb@settings", b"}",
        ];
        let Some(mut q) = self.native_tokens_are(body + 2, &CHECK_BODY) else { return false };
        while self.toks[q] != 0 {
            let Some(next) = self.native_tokens_are(q, &[b"aftergroup"]) else { return false };
            let r = self.toks[next];
            if r < CS_TOKEN_FLAG || !self.native_name(r - CS_TOKEN_FLAG).starts_with(b"mv@") { return false; }
            q = next + 1;
        }
        let (old_every, old_body) = self.host.hv.native.math_stock;
        self.native_release_held(old_every, every);
        self.native_release_held(old_body, body);
        self.host.hv.native.math_stock = (every, body);
        true
    }

    fn native_selectfont_stock(&mut self) -> Result<(), &'static str> {
        const NAMES: [(&[u8], &str); 4] = [
            (b"selectfont", "\\selectfont is not LaTeX's"), (b"selectfont ", "\\selectfont is not LaTeX's"),
            (b"normalbaselines", "\\normalbaselines is not LaTeX's"), (b"offinterlineskip", "\\offinterlineskip is not LaTeX's"),
        ];
        self.native_cs_cache(|hv| &mut hv.selectfont_cs, [NAMES[0].0, NAMES[1].0, NAMES[2].0, NAMES[3].0, b"__hook selectfont"].into_iter());
        for (k, &(_, why)) in NAMES.iter().enumerate() {
            let cs = self.host.hv.native.selectfont_cs.cs[k];
            if cs != UNDEFINED_CONTROL_SEQUENCE {
                if !self.native_is_macro(cs) { return Err(why); }
                let ptr = self.equiv(cs);
                if self.native_held_flag(cs, ptr, HELD_SAFE_YES).is_some() { continue; }
                if self.nt_safe(self.native_macro_hash(cs, ptr)) { self.native_hold_macro(cs, ptr, HELD_SAFE_YES); continue; }
                if !self.native_no_trace(cs, &mut 4096) { return Err(why); }
            }
        }
        let hook_cs = self.host.hv.native.selectfont_cs.cs[4];
        if hook_cs == UNDEFINED_CONTROL_SEQUENCE || self.native_plain_body(hook_cs).is_some_and(|p| self.toks[p] == 0) || self.native_no_trace(hook_cs, &mut 4096) {
            Ok(())
        } else { Err("a hook of \\selectfont leaves a trace") }
    }

    fn native_no_trace(&self, cs: i32, budget: &mut i32) -> bool {
        let w = self.eqtb[cs];
        let t = w.b0() & !ARMED_BITS;
        if !is_macro_cmd(t) {
            return !matches!(t, PREFIX | MESSAGE | EXTENSION | LETTER | OTHER_CHAR | CHAR_NUM | CHAR_GIVEN | LEADER_SHIP | UN_HBOX | UN_VBOX | UNDEFINED_CS | STOP | INPUT | XRAY);
        }
        let Some(mut p) = self.native_body_after_params(w.rh()) else { return false };
        while self.toks[p] != 0 {
            let x = self.toks[p];
            p += 1; *budget -= 1;
            if *budget < 0 { return false; }
            if x < CS_TOKEN_FLAG { continue; }
            let d = x - CS_TOKEN_FLAG;
            if d == cs { continue; }
            let y = self.native_cmd(d);
            if (y == DEF && self.eqtb[d].rh() >= 2) || !self.native_no_trace(d, budget) { return false; }
        }
        true
    }

    fn native_hook_empty(&self, hook: &[u8]) -> bool {
        let named = |head: &[u8]| -> Vec<u8> { head.iter().chain(hook).copied().collect() };
        let cs = self.find_cs(&named(b"__hook "));
        if cs == UNDEFINED_CONTROL_SEQUENCE || matches!(self.native_cmd(cs), UNDEFINED_CS | RELAX) { return true; }
        let Some(p) = self.native_plain_body(cs) else { return false };
        if self.toks[p] == 0 { return true; }
        let (top, next) = (named(b"__hook_toplevel "), named(b"__hook_next "));
        self.toks[p] == CS_TOKEN_FLAG + self.find_cs(&top)
            && self.toks[p + 1] == CS_TOKEN_FLAG + self.find_cs(&next)
            && self.toks[p + 2] == 0
            && self.native_value_is(&top, b"") && self.native_value_is(&next, b"")
    }

    fn native_tracing_on(&self) -> bool {
        self.tracing_macros() > 0 || self.tracing_commands() > 0 || self.tracing_assigns() > 0 || self.tracing_restores() > 0
            || self.tracing_groups() > 0 || self.tracing_ifs() > 0 || self.tracing_scan_tokens() > 0 || self.tracing_nesting() > 0 || self.tracing_output() > 0
    }

    fn native_color_stack(&self) -> Option<i32> {
        let mut cs = self.find_cs(b"@pdfcolorstack");
        if cs == UNDEFINED_CONTROL_SEQUENCE { return None; }
        if self.eq_type(cs) == CALL {
            let p = self.native_plain_body(cs)?;
            if self.toks[p] < CS_TOKEN_FLAG || self.toks[p + 1] != 0 { return None; }
            cs = self.toks[p] - CS_TOKEN_FLAG;
        }
        match self.eq_type(cs) {
            CHAR_GIVEN => Some(self.equiv(cs)),
            ASSIGN_DIMEN => Some(self.eqtb[self.equiv(cs)].sc()),
            _ => self.native_count_of(cs),
        }
    }

    fn native_layers(&self) -> Option<(u32, u32)> {
        let cs = self.find_cs(b"pgf@layerlist");
        if cs == UNDEFINED_CONTROL_SEQUENCE || self.eq_type(cs) != CALL { return None; }
        let mut p = self.native_plain_body(cs)?;
        let (mut before, mut after, mut main, mut word, mut matched) = (0, 0, false, 0usize, true);
        loop {
            let t = self.toks[p];
            p += 1;
            if t != 0 && (t >= CS_TOKEN_FLAG || t & 255 != b',' as i32) {
                matched &= t < CS_TOKEN_FLAG && b"main".get(word) == Some(&((t & 255) as u8));
                word += 1;
                continue;
            }
            if word == 4 && matched { main = true; } else if main { after += 1; } else { before += 1; }
            (word, matched) = (0, true);
            if t == 0 { break; }
        }
        main.then_some((before, after))
    }

    fn native_baselines_normal(&self) -> bool {
        let skip = |name: &[u8]| {
            let cs = self.find_cs(name);
            (cs != UNDEFINED_CONTROL_SEQUENCE && self.eq_type(cs) == ASSIGN_GLUE).then(|| self.equiv(cs))
        };
        let (Some(b), Some(l)) = (skip(b"normalbaselineskip"), skip(b"normallineskip")) else { return false };
        let limit = self.find_cs(b"normallineskiplimit");
        if limit == UNDEFINED_CONTROL_SEQUENCE || self.eq_type(limit) != ASSIGN_DIMEN { return false; }
        let same = |a: i32, b: i32| {
            a == b || (self.width(a) == self.width(b) && self.stretch(a) == self.stretch(b) && self.shrink(a) == self.shrink(b)
                && self.stretch_order(a) == self.stretch_order(b) && self.shrink_order(a) == self.shrink_order(b))
        };
        same(self.equiv(GLUE_BASE + BASELINE_SKIP_CODE), self.equiv(b))
            && same(self.equiv(GLUE_BASE + LINE_SKIP_CODE), self.equiv(l))
            && self.line_skip_limit() == self.eqtb[self.equiv(limit)].sc()
    }

    fn native_everymath_harmless(&self) -> bool {
        let cs = self.v_image.cd.names[N_EVERYMATH];
        if self.eq_type(cs) != ASSIGN_TOKS { return false; }
        let p = self.equiv(self.equiv(cs));
        if p == NULL { return true; }
        let mut q = p + 1;
        while self.toks[q] != 0 {
            let t = self.toks[q]; q += 1;
            if t < CS_TOKEN_FLAG || !matches!(self.eq_type(t - CS_TOKEN_FLAG), MATH_STYLE | RELAX) { return false; }
        }
        true
    }

    fn native_math_groups_left(&self) -> Option<i32> {
        const MORE_THAN_A_DIAGRAM_USES: i32 = 4;
        let cs = self.find_cs(b"check@mathfonts");
        if !self.native_is_macro(cs) { return None; }
        let mut q = self.equiv(cs) + 1;
        while self.toks[q] != 0 {
            let t = self.toks[q]; q += 1;
            if t >= CS_TOKEN_FLAG {
                let r = t - CS_TOKEN_FLAG;
                let name = self.native_name(r);
                if name.starts_with(b"mv@") && name.ends_with(b"@reset") && !self.native_plain_body(r).is_some_and(|p| self.toks[p] == 0) { return None; }
            }
        }
        let mut q = self.native_plain_body(self.find_cs(b"math@version"))?;
        let mut name = b"c@mv@".to_vec();
        while self.toks[q] != 0 {
            if self.toks[q] >= CS_TOKEN_FLAG { return None; }
            name.push(self.toks[q] as u8); q += 1;
        }
        let (used, top, local) = (self.find_cs(&name), self.find_cs(b"e@mathgroup@top"), self.find_cs(b"c@localmathalphabets"));
        if used == UNDEFINED_CONTROL_SEQUENCE || top == UNDEFINED_CONTROL_SEQUENCE || local == UNDEFINED_CONTROL_SEQUENCE || self.eq_type(top) != CHAR_GIVEN { return None; }
        let left = self.equiv(top) - self.native_count_of(local)? - self.native_count_of(used)?;
        if left > MORE_THAN_A_DIAGRAM_USES { return Some(i32::MAX); }
        name.drain(..2);
        let list = self.find_cs(&name);
        if !self.native_is_macro(list) { return None; }
        let (group, mut unused, mut q) = (CS_TOKEN_FLAG + self.find_cs(b"select@group"), 0, self.equiv(list) + 1);
        while self.toks[q] != 0 { unused += i32::from(self.toks[q] == group); q += 1; }
        Some(if unused <= left { i32::MAX } else { left })
    }

    fn native_math_groups_enough(&self, d: &Diagram, left: i32) -> bool {
        let (group, protect, tokens) = (self.find_cs(b"select@group"), self.find_cs(b"protect"), &self.host.hv.native.tokens);
        let mut todo = Vec::new();
        for s in (0..d.cells().len()).flat_map(|k| d.cell_runs(k).iter().copied()).chain(d.labels().iter().map(|l| l.text)) {
            if let Some((a, b)) = self.native_span(s) {
                todo.extend(tokens[a..b].iter().filter(|&&t| t >= CS_TOKEN_FLAG).map(|&t| t - CS_TOKEN_FLAG));
            }
        }
        let (mut seen, mut budget, mut first_used) = (std::collections::HashSet::new(), WALK_BUDGET, 0);
        while let Some(cs) = todo.pop() {
            if !seen.insert(cs) || !self.native_is_macro(cs) { continue; }
            let ptr = self.equiv(cs);
            let Some(mut q) = self.native_body_after_params(ptr) else { continue };
            if self.toks[q] == CS_TOKEN_FLAG + group { first_used += 1; continue; }
            if self.nt_safe(self.native_macro_hash(cs, ptr)) {
                if self.toks[q] == CS_TOKEN_FLAG + protect && self.toks[q + 1] >= CS_TOKEN_FLAG { todo.push(self.toks[q + 1] - CS_TOKEN_FLAG); }
                continue;
            }
            while self.toks[q] != 0 {
                if budget == 0 { return false; }
                budget -= 1;
                if self.toks[q] >= CS_TOKEN_FLAG { todo.push(self.toks[q] - CS_TOKEN_FLAG); }
                q += 1;
            }
        }
        first_used <= left
    }

    fn native_font_params(&self) -> FontParams {
        let f = self.cur_font();
        let dim = |k: i32, f: i32| if self.font_params[f] >= k { f64::from(self.param(k, f)) / 65536.0 } else { 0.0 };
        FontParams { ex: dim(X_HEIGHT_CODE, f), em: dim(QUAD_CODE, f), rt: dim(8, self.fam_fnt(3 + TEXT_SIZE)), ax: dim(22, self.fam_fnt(2 + TEXT_SIZE)) }
    }

    // ---- Reading ahead ----

    #[inline]
    fn native_level(&self, k: i32) -> InStateRecord { if k == self.input_ptr { self.cur_input } else { self.input_stack[k] } }

    fn native_next(&mut self, rd: &mut Rd) -> Result<i32, &'static str> {
        loop {
            if rd.rec.state_field == TOKEN_LIST {
                if rd.param_loc != 0 {
                    let t = self.toks[rd.param_loc];
                    if t != 0 {
                        rd.at = Found { level: rd.level, loc: rd.loc, param: rd.param, param_loc: rd.param_loc, lines: 0, is_file: false };
                        rd.param_loc += 1;
                        return Ok(t);
                    }
                    rd.param_loc = 0;
                    continue;
                }
                let t = self.toks[rd.loc];
                if t == 0 {
                    if matches!(rd.rec.index_field, U_TEMPLATE | V_TEMPLATE | OUTPUT_TEXT | MARK_TEXT | WRITE_TEXT) {
                        return Err("the end of an alignment's template or the like");
                    }
                    if rd.level == 0 { return Err("no \\end{tikzcd} within reach"); }
                    rd.level -= 1;
                    rd.rec = self.native_level(rd.level);
                    rd.loc = rd.rec.loc_field;
                    rd.started = false;
                    continue;
                }
                rd.loc += 1;
                if t >> 8 == OUT_PARAM {
                    let p = self.param_stack[rd.rec.limit_field + (t & 255) - 1];
                    rd.param = p; rd.param_loc = p + 1;
                    continue;
                }
                rd.at = Found { level: rd.level, loc: rd.loc - 1, param: 0, param_loc: 0, lines: 0, is_file: false };
                return Ok(t);
            }
            if !rd.started {
                rd.started = true;
                if self.host.hv.native.dead == (self.in_open, self.line, rd.rec.loc_field) { return Err("no \\end{tikzcd} within reach"); }
                rd.scratch.clear();
                let (a, b) = (rd.rec.loc_field, rd.rec.limit_field);
                if a <= b { rd.scratch.extend_from_slice(self.buffer.range(a, b + 1)); }
                rd.i = 0; rd.base = a; rd.state = rd.rec.state_field;
            }
            let t = self.native_file_token(rd)?;
            if t != 0 {
                rd.at = Found { level: rd.level, loc: rd.base + rd.tok_i as i32, param: 0, param_loc: 0, lines: rd.lines, is_file: true };
                return Ok(t);
            }
            self.native_next_line(rd)?;
        }
    }

    fn native_next_line(&mut self, rd: &mut Rd) -> Result<(), &'static str> {
        const END: &str = "no \\end{tikzcd} within reach";
        if rd.rec.name_field < 20 || self.force_eof { return Err(END); }
        if self.end_line_char() != 13 || self.cat_code(13) != CAR_RET { return Err("\\endlinechar is not the usual one"); }
        let Slot::In(i) = &self.host.files[input_file(rd.rec.index_field) as usize] else { return Err(END) };
        if i.more.is_some() { return Err(END); }
        if rd.lines == 0 { rd.file_pos = i.pos; }
        let Some(data) = i.data.get(rd.file_pos..).filter(|d| !d.is_empty()) else { return Err(END) };
        let n = host_line_end(data);
        rd.scratch.clear();
        if self.v_print.xord_identity { rd.scratch.extend_from_slice(&data[..n]); }
        else { rd.scratch.extend(data[..n].iter().map(|&c| self.xord[c as i32])); }
        while rd.scratch.last() == Some(&b' ') { rd.scratch.pop(); }
        rd.scratch.push(13);
        let mut next = rd.file_pos + n;
        if let Some(&term) = i.data.get(next) {
            next += 1;
            if term == b'\r' && i.data.get(next) == Some(&b'\n') { next += 1; }
        }
        rd.file_pos = next; rd.lines += 1; rd.i = 0; rd.base = rd.rec.start_field; rd.state = NEW_LINE;
        Ok(())
    }

    fn native_file_token(&mut self, rd: &mut Rd) -> Result<i32, &'static str> {
        const REDUCED: &str = "^^ notation";
        loop {
            let Some(&c) = rd.scratch.get(rd.i) else { return Ok(0) };
            rd.tok_i = rd.i; rd.i += 1;
            let cat = self.cat_code(c as i32);
            match cat {
                IGNORE => {}
                SPACER => if rd.state == MID_LINE { rd.state = SKIP_BLANKS; return Ok(SPACE_TOKEN); }
                ESCAPE => {
                    let Some(&c2) = rd.scratch.get(rd.i) else { return Err("a backslash at the end of a line") };
                    let cat2 = self.cat_code(c2 as i32);
                    let cs = if cat2 == LETTER {
                        let start = rd.i;
                        let mut k = start + 1;
                        while k < rd.scratch.len() && self.cat_code(rd.scratch[k] as i32) == LETTER { k += 1; }
                        if k + 1 < rd.scratch.len() && self.cat_code(rd.scratch[k] as i32) == SUP_MARK && rd.scratch[k] == rd.scratch[k + 1] { return Err(REDUCED); }
                        let cs = if k == start + 1 { SINGLE_BASE + c2 as i32 } else { self.find_cs(&rd.scratch[start..k]) };
                        if cs == UNDEFINED_CONTROL_SEQUENCE {
                            if self.v_image.cd.report_names { self.host.hv.native.at_text = rd.scratch[start - 1..k].to_vec(); }
                            return Err(REASONS[R_UNDEFINED as usize]);
                        }
                        rd.i = k; rd.state = SKIP_BLANKS;
                        cs
                    } else {
                        if cat2 == SUP_MARK && rd.scratch.get(rd.i + 1) == Some(&c2) { return Err(REDUCED); }
                        rd.i += 1; rd.state = if cat2 == SPACER { SKIP_BLANKS } else { MID_LINE };
                        SINGLE_BASE + c2 as i32
                    };
                    return Ok(CS_TOKEN_FLAG + cs);
                }
                ACTIVE_CHAR => { rd.state = MID_LINE; return Ok(CS_TOKEN_FLAG + ACTIVE_BASE + c as i32); }
                SUP_MARK => {
                    if rd.scratch.get(rd.i) == Some(&c) { return Err(REDUCED); }
                    rd.state = MID_LINE;
                    return Ok(cat * 256 + c as i32);
                }
                INVALID_CHAR => return Err("an invalid character"),
                COMMENT => rd.i = rd.scratch.len(),
                CAR_RET => {
                    rd.i = rd.scratch.len();
                    if rd.state == MID_LINE { return Ok(SPACE_TOKEN); }
                    else if rd.state == NEW_LINE { return Ok(CS_TOKEN_FLAG + self.par_loc); }
                }
                _ => { rd.state = MID_LINE; return Ok(cat * 256 + c as i32); }
            }
        }
    }

    fn native_read(&mut self) -> Result<(), &'static str> {
        const END: &str = "no \\end{tikzcd} within reach";
        let mut tokens = core::mem::take(&mut self.host.hv.native.tokens);
        let mut lines = core::mem::take(&mut self.host.hv.native.lines);
        let scratch = core::mem::take(&mut self.host.hv.native.scratch);
        tokens.clear(); lines.clear();
        tokens.extend_from_slice(&self.host.hv.native.preset);
        lines.resize(tokens.len(), 0);
        self.host.hv.native.preset_in_tokens = tokens.len();
        let rec = self.cur_input;
        let mut rd = Rd { level: self.input_ptr, rec, loc: rec.loc_field, param: 0, param_loc: 0, scratch, i: 0, tok_i: 0, base: 0, state: 0, file_pos: 0, lines: 0, started: false, at: Found::default() };
        let r = self.native_scan(&mut rd, &mut tokens, &mut lines);
        if r == Err(END) && rd.rec.state_field != TOKEN_LIST { self.host.hv.native.dead = (self.in_open, self.line, rd.rec.loc_field); }
        let hv = &mut self.host.hv.native;
        hv.tokens = tokens; hv.lines = lines; hv.scratch = core::mem::take(&mut rd.scratch);
        r
    }

    fn native_scan(&mut self, rd: &mut Rd, tokens: &mut Vec<i32>, lines: &mut Vec<i32>) -> Result<(), &'static str> {
        let (begin, end) = (CS_TOKEN_FLAG + self.v_image.cd.names[N_BEGIN], CS_TOKEN_FLAG + self.v_image.cd.names[N_END]);
        let (endtikzcd, tikzcd, par) = (CS_TOKEN_FLAG + self.v_image.cd.endtikzcd_cs, CS_TOKEN_FLAG + self.v_image.cd.tikzcd_cs, CS_TOKEN_FLAG + self.par_loc);
        let (mut depth, mut envs): (i32, Vec<(usize, usize)>) = (0, Vec::new());
        loop {
            let t = self.native_next(rd)?;
            let at = rd.at;
            if tokens.len() >= MAX_TOKENS { return Err("no \\end{tikzcd} within reach"); }
            if t == par { return Err("a blank line or \\par in the body"); }
            if t == tikzcd { return Err("nested tikzcd"); }
            if t == CS_TOKEN_FLAG + ACTIVE_BASE + b'&' as i32 { return Err("& is active before the matrix makes it so"); }
            if t == endtikzcd {
                if depth != 0 || !envs.is_empty() { return Err("\\end{tikzcd} inside a group"); }
                self.host.hv.native.found = at;
                return Ok(());
            }
            if t == end || t == begin {
                let start = tokens.len();
                tokens.push(t); lines.push(self.native_line_of(rd));
                let t2 = self.native_next(rd)?;
                if !is_left_brace(t2) { return Err("\\begin or \\end without a name"); }
                tokens.push(t2); lines.push(0);
                let name_at = tokens.len();
                loop {
                    let t3 = self.native_next(rd)?;
                    if t3 >= CS_TOKEN_FLAG || !matches!(t3 >> 8, LETTER | OTHER_CHAR | RIGHT_BRACE) { return Err("\\begin or \\end with a computed name"); }
                    if t3 >> 8 == RIGHT_BRACE { break; }
                    tokens.push(t3); lines.push(0);
                }
                let name_end = tokens.len();
                let is_tikzcd = name_end - name_at == 6 && b"tikzcd".iter().enumerate().all(|(k, &c)| tokens[name_at + k] & 255 == c as i32);
                if t == begin {
                    if is_tikzcd { return Err("nested tikzcd"); }
                    envs.push((name_at, name_end));
                } else if let Some(e) = envs.pop() {
                    if e.1 - e.0 != name_end - name_at || !(0..name_end - name_at).all(|k| tokens[e.0 + k] & 255 == tokens[name_at + k] & 255) {
                        return Err("\\end of another environment in the body");
                    }
                } else {
                    if !is_tikzcd { return Err("no \\end{tikzcd} within reach"); }
                    if depth != 0 { return Err("\\end{tikzcd} inside a group"); }
                    tokens.truncate(start); lines.truncate(start);
                    self.host.hv.native.found = at;
                    return Ok(());
                }
                tokens.push(RIGHT_BRACE_TOKEN + b'}' as i32); lines.push(0);
                continue;
            }
            if t < CS_TOKEN_FLAG {
                match t >> 8 {
                    LEFT_BRACE => depth += 1,
                    RIGHT_BRACE => { depth -= 1; if depth < 0 { return Err("an extra } in the body"); } }
                    TAB_MARK if !at.is_file => return Err("& of a list's own: the oracle stops there"),
                    _ => {}
                }
            }
            tokens.push(t); lines.push(self.native_line_of(rd));
        }
    }

    #[inline]
    fn native_line_of(&self, rd: &Rd) -> i32 { if rd.rec.state_field == TOKEN_LIST { 0 } else { self.line + rd.lines } }

    fn native_bytes(&mut self) -> Result<(), &'static str> {
        let tokens = core::mem::take(&mut self.host.hv.native.tokens);
        let mut bytes = core::mem::take(&mut self.host.hv.native.bytes);
        let mut pos = core::mem::take(&mut self.host.hv.native.pos);
        bytes.clear(); pos.clear();
        let (mut r, preset_tokens) = (Ok(()), self.host.hv.native.preset_in_tokens);
        self.host.hv.native.preset_bytes = 0; self.host.hv.native.bytes_inexact = false;
        for (k, &t) in tokens.iter().enumerate() {
            if k == preset_tokens { self.host.hv.native.preset_bytes = bytes.len(); }
            if t >= CS_TOKEN_FLAG {
                self.native_write_cs(t - CS_TOKEN_FLAG, next_is_letter(tokens.get(k + 1)), &mut bytes);
            } else {
                let (cmd, c) = (t >> 8, (t & 255) as u8);
                let expected = match cmd {
                    LEFT_BRACE => c == b'{', RIGHT_BRACE => c == b'}', MATH_SHIFT => c == b'$', TAB_MARK => c == b'&',
                    MAC_PARAM => c == b'#', SPACER => c == b' ', SUP_MARK => c == b'^', SUB_MARK => c == b'_',
                    LETTER | OTHER_CHAR => !matches!(c, b'\\' | b'{' | b'}' | b'%' | b'&' | b'#' | b'$' | b'\r' | b'\n' | b'\t'),
                    _ => false,
                };
                if !expected { r = Err("a character with an unusual category"); break; }
                if !native_char_is_plain(t) { self.host.hv.native.bytes_inexact = true; }
                if c != b' ' || bytes.last() != Some(&b' ') { bytes.push(c); }
            }
            pos.resize(bytes.len(), k as u32);
        }
        let hv = &mut self.host.hv.native;
        if preset_tokens >= tokens.len() { hv.preset_bytes = bytes.len(); }
        hv.tokens = tokens; hv.bytes = bytes; hv.pos = pos;
        r
    }

    #[inline]
    fn native_span(&self, s: Span) -> Option<(usize, usize)> {
        let hv = &self.host.hv.native;
        if s.is_empty() { return Some((0, 0)); }
        let (a, b) = (hv.from_library(s.start as usize), hv.from_library(s.end as usize - 1));
        if b >= hv.pos.len() { return hv.made.iter().find(|m| m.0 == s).map(|m| m.1); }
        Some((hv.pos[a] as usize, hv.pos[b] as usize + 1))
    }

    fn native_made(&mut self, d: &Diagram) -> Result<(), &'static str> {
        self.host.hv.native.made.clear();
        let limit = self.host.hv.native.pos.len();
        for s in native_diagram_spans(d) {
            let hv = &self.host.hv.native;
            if s.is_empty() || hv.from_library(s.end as usize - 1) < limit || hv.made.iter().any(|m| m.0 == s) { continue; }
            if hv.bytes_inexact { return Err("the text of a style's value holds a character of an unusual category"); }
            let mut tokens = core::mem::take(&mut self.host.hv.native.tokens);
            let a = tokens.len();
            let ok = self.native_read_back(d.text(s), &mut tokens);
            let b = tokens.len();
            let hv = &mut self.host.hv.native;
            hv.lines.resize(b, 0); hv.tokens = tokens;
            if !ok { return Err("the text of a style cannot be read back"); }
            hv.made.push((s, (a, b)));
        }
        Ok(())
    }

    fn native_read_back(&self, text: &[u8], out: &mut Vec<i32>) -> bool {
        let mut i = 0;
        while i < text.len() {
            let c = text[i]; i += 1;
            if c != b'\\' {
                let Some(t) = native_plain_char(c) else { return false };
                out.push(t);
                continue;
            }
            let Some(&n) = text.get(i) else { return false };
            if !n.is_ascii_alphabetic() { out.push(CS_TOKEN_FLAG + SINGLE_BASE + n as i32); i += 1; continue; }
            let start = i;
            while i < text.len() && text[i].is_ascii_alphabetic() { i += 1; }
            let name = &text[start..i];
            if let Some(code) = name.strip_prefix(OPAQUE_CS) {
                let Some(cs) = native_decode(code) else { return false };
                out.push(CS_TOKEN_FLAG + cs);
            } else if let Some(code) = name.strip_prefix(OPAQUE_CHAR) {
                let Some(t) = native_decode(code) else { return false };
                out.push(t);
            } else {
                let cs = self.find_cs(name);
                if cs == UNDEFINED_CONTROL_SEQUENCE { return false; }
                out.push(CS_TOKEN_FLAG + cs);
            }
            if text.get(i) == Some(&b' ') { i += 1; }
        }
        true
    }

    fn native_style_text(&self, mut p: i32, out: &mut Vec<u8>) {
        loop {
            let t = self.toks[p]; p += 1;
            if t == 0 { return; }
            if t >= CS_TOKEN_FLAG { self.native_write_cs(t - CS_TOKEN_FLAG, next_is_letter(Some(&self.toks[p])), out); }
            else if t >> 8 == OUT_PARAM { out.push(b'#'); out.push(b'0' + (t & 255) as u8); }
            else if t >> 8 == MAC_PARAM { out.extend_from_slice(b"##"); }
            else if native_char_is_plain(t) { out.push((t & 255) as u8); }
            else {
                out.push(b'\\'); out.extend_from_slice(OPAQUE_CHAR); native_encode(t, out);
                if next_is_letter(Some(&self.toks[p])) { out.push(b' '); }
            }
        }
    }

    fn native_write_cs(&self, cs: i32, before_letter: bool, out: &mut Vec<u8>) {
        out.push(b'\\');
        if (SINGLE_BASE..NULL_CS).contains(&cs) {
            let c = (cs - SINGLE_BASE) as u8;
            out.push(c);
            if c.is_ascii_alphabetic() && before_letter { out.push(b' '); }
            return;
        }
        let s = if cs >= HASH_BASE { self.text(cs) } else { 0 };
        let name = if s > 0 && s < self.str_ptr { self.str_pool.range(self.str_start[s], self.str_start[s + 1]) } else { &[] };
        if !name.is_empty() && name.iter().all(|c| c.is_ascii_alphabetic()) && cs >= HASH_BASE {
            out.extend_from_slice(name);
        } else {
            out.extend_from_slice(OPAQUE_CS); native_encode(cs, out);
        }
        if before_letter { out.push(b' '); }
    }

    fn native_offsets(&mut self, d: &Diagram) {
        let hv = &mut self.host.hv.native;
        let n = hv.preset_bytes as u32;
        hv.library_gap = d.text(Span { start: n, end: n + 1 }) == b"," && d.text(Span { start: n + 1, end: hv.bytes.len() as u32 + 1 }) == &hv.bytes[n as usize..];
    }

    // ---- Real meanings & vetting ----

    fn native_vet(&mut self, d: &Diagram) -> Result<(), &'static str> {
        let hv = &mut self.host.hv.native;
        hv.stamp = hv.stamp.wrapping_add(1).max(1);
        hv.budget = WALK_BUDGET; hv.scan_budget.set(SCAN_BUDGET); hv.safe_seen.clear();
        self.native_vet_keys(d)?;
        if !d.cells().iter().any(|c| c.has_node) { return Err("a diagram with no node"); }
        if !d.math_mode() && !self.native_math_fonts_in_place() { return Err("text in cells, and the math fonts of this size not yet set"); }
        if d.names_math_font_params() {
            if !self.native_math_fonts_in_place() { return Err("rule_thickness or axis_height in the keys, and the math fonts of this size not yet set"); }
            if !d.reads_math_fonts_at_end() { return Err("rule_thickness or axis_height in the keys, and no arrow or baseline to read them last"); }
        }
        self.native_vet_next_cells(d)?;
        for i in 0..d.cells().len() {
            let c = d.cells()[i];
            if !c.has_node { continue; }
            self.native_vet_text(c.font(), false, false, false)?;
            let runs = d.cell_runs(i);
            if let Some((a, b)) = runs.first().and_then(|&s| self.native_span(s)).filter(|&(a, _)| !self.native_after_options(a)) {
                if let Err(why) = self.native_cell_start(a, b) {
                    let t = self.host.hv.native.tokens[a];
                    if t >= CS_TOKEN_FLAG { self.host.hv.native.culprit = t - CS_TOKEN_FLAG; }
                    return Err(why);
                }
            }
            if runs.len() > 1 && !d.math_mode() { return Err("text on both sides of an arrow"); }
            for &run in runs { self.native_vet_text(run, d.math_mode(), false, !d.math_mode())?; }
            if let Some(&first) = runs.first() { self.native_vet_start(first).map_err(|r| REASONS[r as usize])?; }
        }
        for l in d.labels() {
            if let LabelFont::Command(f) = l.font { self.native_vet_text(f, false, false, false)?; }
            self.native_vet_text(l.text, d.math_mode(), !d.has_ampersand_replacement(), !d.math_mode())?;
        }
        self.native_math_active().map_err(|r| REASONS[r as usize])?;
        if self.session_library_only() { return Ok(()); }
        self.native_primitives().map_err(|r| REASONS[r as usize])?;
        self.native_closure().map_err(|r| REASONS[r as usize])
    }

    fn native_vet_next_cells(&self, d: &Diagram) -> Result<(), &'static str> {
        const WHY: &str = "what an & is given in [...] would be expanded by real PGF's \\xdef";
        for &s in d.next_cell_options() {
            let Some((a, b)) = self.native_span(s) else { return Err(WHY) };
            for &t in &self.host.hv.native.tokens[a..b] {
                if if t >= CS_TOKEN_FLAG { self.native_cmd(t - CS_TOKEN_FLAG) > MAX_COMMAND } else { matches!(t >> 8, TAB_MARK | MAC_PARAM) } {
                    return Err(WHY);
                }
            }
        }
        Ok(())
    }

    fn native_math_fonts_in_place(&self) -> bool {
        let (a, b) = (self.find_cs(b"glb@currsize"), self.find_cs(b"f@size"));
        if a == UNDEFINED_CONTROL_SEQUENCE || b == UNDEFINED_CONTROL_SEQUENCE || !is_macro_cmd(self.eq_type(a)) || !is_macro_cmd(self.eq_type(b)) { return false; }
        let (mut p, mut q) = (self.equiv(a) + 1, self.equiv(b) + 1);
        while self.toks[p] == self.toks[q] { if self.toks[p] == 0 { return true; } p += 1; q += 1; }
        false
    }

    fn native_vet_keys(&mut self, d: &Diagram) -> Result<(), &'static str> {
        if !self.host.hv.native.bytes_inexact { return Ok(()); }
        let (from, n) = (self.host.hv.native.preset_in_tokens, self.host.hv.native.tokens.len());
        let mut text = vec![false; n];
        for s in native_diagram_spans(d) {
            if let Some((a, b)) = self.native_span(s) { text[a.min(n)..b.min(n)].fill(true); }
        }
        for k in from..n {
            let t = self.host.hv.native.tokens[k];
            if t < CS_TOKEN_FLAG && !text[k] && !native_char_is_plain(t) { return Err("a character of an unusual category in a key"); }
        }
        Ok(())
    }

    fn native_vet_text(&mut self, s: Span, math: bool, label: bool, text: bool) -> Result<(), &'static str> {
        const UNBALANCED: &str = REASONS[R_GROUP as usize];
        let Some((a, b)) = self.native_span(s) else { return Err("the text of a cell or label is made by a style") };
        if text {
            let tokens = &self.host.hv.native.tokens;
            if b > a && b < tokens.len() && tokens[b] == SPACE_TOKEN && (tokens[b - 1] >= CS_TOKEN_FLAG || !matches!(tokens[b - 1] >> 8, LETTER | OTHER_CHAR | MATH_SHIFT)) {
                return Err("a blank after what leaves nothing, in text");
            }
        }
        let (mut envs, mut nenvs, mut bal, mut wants_box, mut open_env, mut lines_arg, mut boxed, mut k) =
            ([0u8; 8], 0, Balance::default(), false, Vec::new(), 0, None::<OpenBox>, a);
        while k < b {
            let t = self.host.hv.native.tokens[k]; k += 1;
            if t < CS_TOKEN_FLAG {
                match t >> 8 {
                    TAB_MARK if label || nenvs == 0 || envs[nenvs - 1] != 2 => return Err(REASONS[R_ALIGNMENT as usize]),
                    LEFT_BRACE => bal.braces += 1,
                    RIGHT_BRACE => {
                        if bal.braces == lines_arg { lines_arg = 0; }
                        bal.braces -= 1;
                        let next = if k < b { self.host.hv.native.tokens[k] } else { 0 };
                        native_close_box(&mut boxed, bal.braces, native_opens_argument(next));
                    }
                    MATH_SHIFT => {
                        if math && !native_in_box(boxed, bal.braces) { return Err("$ in a math cell"); }
                        bal.dollars = !bal.dollars;
                    }
                    SUP_MARK | SUB_MARK if text && !bal.dollars && !native_in_box(boxed, bal.braces) => return Err(REASONS[R_FORMULA as usize]),
                    SUP_MARK | SUB_MARK if k == b => return Err("a superscript or subscript at the end of a run"),
                    OTHER_CHAR if k == b && t & 255 == b'`' as i32 => return Err("a character constant at the end of a run"),
                    _ => {}
                }
                continue;
            }
            let cs = t - CS_TOKEN_FLAG;
            if bal.in_group() && native_aftergroup_of_latex(self.native_name(cs)) { continue; }
            if cs == self.v_image.cd.names[N_BEGIN] {
                let name = self.native_env_name(k);
                if ENV_DISPLAY.contains(&name.as_slice()) { return Err(REASONS[R_FORMULA as usize]); }
                let (n, m) = self.native_env_css(&name);
                self.native_walk_cs(n, 0).map_err(|r| REASONS[r as usize])?;
                self.native_walk_cs(m, 0).map_err(|r| REASONS[r as usize])?;
                if nenvs == envs.len() { return Err(UNBALANCED); }
                envs[nenvs] = self.native_env_kind(&name, n); nenvs += 1;
                if self.v_image.cd.report_names { open_env = name; }
                continue;
            }
            if cs == self.v_image.cd.names[N_END] { if nenvs == 0 { return Err(UNBALANCED); } nenvs -= 1; continue; }
            if cs == SINGLE_BASE + b'\\' as i32 {
                if (nenvs == 0 || envs[nenvs - 1] == 0) && lines_arg == 0 {
                    if self.v_image.cd.report_names && nenvs > 0 { self.host.hv.native.at_text = open_env.clone(); }
                    return Err(REASONS[R_STRUCTURE as usize]);
                }
                continue;
            }
            if k < b && lines_arg == 0 && matches!(self.native_name(cs), b"substack" | b"shortstack") && self.native_is_stock(cs) && is_left_brace(self.host.hv.native.tokens[k]) {
                lines_arg = bal.braces + 1;
            }
            if native_is_math_delimiter(cs) { return Err("math shift inside the diagram"); }
            let w = self.eqtb[cs];
            let (ty, chr) = (w.b0() & !ARMED_BITS, w.rh());
            if let Some(why) = native_direct_denied(ty, chr) { return Err(why); }
            if !bal.meaning(ty, chr) { return Err(UNBALANCED); }
            if k >= a + 2 && native_global_param(ty) {
                let before = self.host.hv.native.tokens[k - 2];
                if before >= CS_TOKEN_FLAG && self.native_cmd(before - CS_TOKEN_FLAG) == PREFIX { return Err(REASONS[R_LEAK as usize]); }
            }
            if boxed.is_none() {
                let next = if k < b { self.host.hv.native.tokens[k] } else { 0 };
                let args = if matches!(ty, MAKE_BOX | VCENTER) { 1 }
                    else if native_opens_argument(next) && self.native_is_stock(cs) { native_takes_text(self.native_name(cs)) }
                    else { 0 };
                if args > 0 { boxed = Some(OpenBox { depth: bal.braces, args }); }
            }
            if ty == MESSAGE && chr == 1 { return Err(REASONS[R_FORMULA as usize]); }
            if text && !bal.dollars && !native_in_box(boxed, bal.braces) && is_macro_cmd(ty) {
                let name = self.native_name(cs);
                if !(native_takes_text(name) > 0 || native_keeps_text(name)) || !self.native_is_stock(cs) {
                    self.host.hv.native.culprit = cs;
                    return Err("a macro in a cell of text");
                }
            }
            if text && !bal.dollars && !native_in_box(boxed, bal.braces) && matches!(ty, MATH_CHAR_NUM | MATH_GIVEN | MATH_COMP | DELIM_NUM | LEFT_RIGHT | ABOVE | RADICAL | MATH_STYLE | MATH_CHOICE | NON_SCRIPT | MKERN | LIMIT_SWITCH | MSKIP | MATH_ACCENT) {
                return Err(REASONS[R_FORMULA as usize]);
            }
            match ty {
                HMOVE | VMOVE => wants_box = true,
                MAKE_BOX | VCENTER => wants_box = false,
                AFTER_GROUP if !bal.in_group() => return Err(REASONS[R_AFTER_GROUP as usize]),
                THE if chr == 0 && (k == b || !self.native_the_takes(self.host.hv.native.tokens[k])) => return Err(REASONS[R_THE as usize]),
                CS_NAME | IF_TEST if ty == CS_NAME || chr == IF_CS_CODE => { k = self.native_vet_name(k, b, ty == CS_NAME)?; continue; }
                _ => {}
            }
            self.native_walk_cs(cs, 0).map_err(|r| REASONS[r as usize])?;
            if is_macro_cmd(ty) {
                if !self.native_args_fit(cs, k, b, 0) { self.host.hv.native.culprit = cs; return Err("a macro in a cell looks for its argument beyond the run"); }
                if k == b && self.native_peeks(cs, &mut 4096) { return Err(REASONS[R_PEEK as usize]); }
            } else if k == b && !self.native_complete(ty, chr, k) {
                return Err("a primitive at the end of a run looks for what follows");
            }
        }
        if !bal.closed() || nenvs != 0 { return Err(UNBALANCED); }
        if wants_box { return Err("a primitive at the end of a run looks for what follows"); }
        Ok(())
    }

    fn native_after_options(&self, k: usize) -> bool {
        self.host.hv.native.tokens[..k].iter().rev().find(|&&t| t != SPACE_TOKEN).is_some_and(|&t| t < CS_TOKEN_FLAG && t & 255 == b'|' as i32)
    }

    fn native_vet_start(&mut self, s: Span) -> Result<(), u8> {
        let Some((a, b)) = self.native_span(s) else { return Ok(()) };
        let tokens = &self.host.hv.native.tokens;
        let Some(k) = (a..b).find(|&k| tokens[k] != SPACE_TOKEN) else { return Ok(()) };
        if self.native_after_options(k) { return Ok(()); }
        let mut budget = 4096;
        for &t in &tokens[k..b] { if t != SPACE_TOKEN && !self.native_start_token(t, &mut budget)? { break; } }
        Ok(())
    }

    fn native_start_token(&self, t: i32, budget: &mut i32) -> Result<bool, u8> {
        if t < CS_TOKEN_FLAG { return Ok(false); }
        let cs = t - CS_TOKEN_FLAG;
        let w = self.eqtb[cs];
        if matches!(self.native_name(cs), b"@protected@testopt" | b"@testopt" | b"@ifnextchar" | b"kernel@ifnextchar" | b"@ifstar" | b"@ifstar " | b"@dblarg" | b"@protected@testopt ") {
            return Ok(false);
        }
        match w.b0() & !ARMED_BITS {
            CALL..END_TEMPLATE if self.native_is_expl3(cs) => Ok(false),
            CALL..END_TEMPLATE => self.native_start_body(w.rh(), budget),
            IF_TEST if matches!(w.rh() % UNLESS_CODE, IF_VMODE_CODE | IF_HMODE_CODE | IF_MMODE_CODE | IF_INNER_CODE | IF_FONT_CHAR_CODE) => Err(R_CELL_START),
            CONVERT if matches!(w.rh(), FONT_NAME_CODE | PDF_FONT_NAME_CODE) => Err(R_CELL_START),
            DEF_FONT | ASSIGN_FONT_DIMEN | ASSIGN_FONT_INT | SET_AUX | SET_PREV_GRAF | LAST_ITEM => Err(R_CELL_START),
            IF_TEST | FI_OR_ELSE | EXPAND_AFTER | THE | CONVERT | CS_NAME => Ok(true),
            _ => Ok(false),
        }
    }

    fn native_start_body(&self, ptr: i32, budget: &mut i32) -> Result<bool, u8> {
        if self.toks[ptr + 1] == PROTECTED_TOKEN { return Ok(false); }
        let Some(mut p) = self.native_body_after_params(ptr) else { return Ok(false) };
        let (mut open, mut named) = (0, 0);
        while self.toks[p] != 0 {
            let t = self.toks[p]; p += 1; *budget -= 1;
            if *budget < 0 { return Err(R_CELL_START); }
            if named > 0 { named -= 1; continue; }
            if t >= CS_TOKEN_FLAG {
                let w = self.eqtb[t - CS_TOKEN_FLAG];
                let ty = w.b0() & !ARMED_BITS;
                if ty == IF_TEST { open += 1; if w.rh() % UNLESS_CODE == IFX_CODE { named = 2; } }
                else if ty == FI_OR_ELSE && w.rh() == FI_CODE && open > 0 { open -= 1; continue; }
                if !self.native_start_token(t, budget)? && open == 0 { return Ok(false); }
            } else if open == 0 { return Ok(false); }
        }
        Ok(true)
    }

    fn native_vet_name(&mut self, mut i: usize, b: usize, used: bool) -> Result<usize, &'static str> {
        let mut name = Vec::new();
        while i < b {
            let x = self.host.hv.native.tokens[i]; i += 1;
            if x >= CS_TOKEN_FLAG {
                if self.native_cmd(x - CS_TOKEN_FLAG) != END_CS_NAME { return Err(REASONS[R_CSNAME as usize]); }
                if used {
                    let found = self.find_cs(&name);
                    if found != UNDEFINED_CONTROL_SEQUENCE {
                        self.native_walk_cs(found, 0).map_err(|r| REASONS[r as usize])?;
                        if is_macro_cmd(self.native_cmd(found)) && !self.native_args_fit(found, i, b, 0) {
                            return Err("a macro in a cell looks for its argument beyond the run");
                        }
                    }
                }
                return Ok(i);
            }
            name.push((x & 255) as u8);
        }
        Err(REASONS[R_CSNAME as usize])
    }

    fn native_the_takes(&self, next: i32) -> bool {
        next >= CS_TOKEN_FLAG && matches!(
            self.native_cmd(next - CS_TOKEN_FLAG),
            ASSIGN_INT | ASSIGN_DIMEN | ASSIGN_GLUE | ASSIGN_MU_GLUE | ASSIGN_FONT_DIMEN | ASSIGN_FONT_INT | SET_AUX | SET_PREV_GRAF | SET_PAGE_DIMEN | SET_PAGE_INT | SET_BOX_DIMEN | SET_SHAPE | DEF_CODE | DEF_FAMILY | SET_FONT | DEF_FONT | REGISTER | LAST_ITEM | CHAR_GIVEN | MATH_GIVEN
        )
    }

    fn native_peeks(&self, cs: i32, budget: &mut u32) -> bool {
        if *budget == 0 { return true; }
        *budget -= 1;
        let ptr = self.equiv(cs);
        if self.nt_known(self.native_macro_hash(cs, ptr)) { return false; }
        let mut p = ptr + 1;
        while self.toks[p] != 0 {
            let t = self.toks[p]; p += 1;
            if t < CS_TOKEN_FLAG { continue; }
            let d = t - CS_TOKEN_FLAG;
            let w = self.eqtb[d];
            let ty = w.b0() & !ARMED_BITS;
            if (ty == LET && w.rh() != NORMAL) || (is_macro_cmd(ty) && d != cs && self.native_peeks(d, budget)) { return true; }
        }
        false
    }

    fn native_complete(&self, ty: i32, chr: i32, k: usize) -> bool {
        match ty {
            RELAX | SPACER | LETTER | OTHER_CHAR | CHAR_GIVEN | MATH_GIVEN | EX_SPACE | NO_BOUNDARY | ITAL_CORR | MATH_STYLE | LIMIT_SWITCH | NON_SCRIPT | SET_FONT | ABOVE | REMOVE_ITEM | IGNORE_SPACES | START_PAR | BEGIN_GROUP | END_GROUP
            | RIGHT_BRACE | LEFT_BRACE | VRULE | FI_OR_ELSE | MATH_SHIFT | MESSAGE => true,
            HSKIP => chr < SKIP_CODE,
            DISCRETIONARY => chr == 1,
            ASSIGN_INT | ASSIGN_DIMEN | ASSIGN_GLUE | ASSIGN_MU_GLUE | REGISTER | LAST_ITEM | SET_BOX_DIMEN | ASSIGN_FONT_DIMEN | ASSIGN_FONT_INT => {
                let before = if k >= 2 { self.host.hv.native.tokens[k - 2] } else { 0 };
                before >= CS_TOKEN_FLAG && matches!(self.native_cmd(before - CS_TOKEN_FLAG), THE | CONVERT)
            }
            _ => false,
        }
    }

    fn native_args_fit(&self, cs: i32, k: usize, b: usize, depth: u32) -> bool {
        if !is_macro_cmd(self.native_cmd(cs)) { return true; }
        if depth > 16 { return false; }
        let mut p = self.equiv(cs) + 1;
        if self.toks[p] == PROTECTED_TOKEN { p += 1; }
        let Some((k, p)) = self.native_match(p, k, b) else { return false };
        let body = p + 1;
        let first = self.toks[body];
        let target = if first == CS_TOKEN_FLAG + self.v_image.cd.names[N_PROTECTED_TESTOPT] { self.toks[body + 2] }
            else if first == CS_TOKEN_FLAG + self.v_image.cd.names[N_TESTOPT] { self.toks[body + 1] } else { 0 };
        if target >= CS_TOKEN_FLAG {
            let cs = target - CS_TOKEN_FLAG;
            if !is_macro_cmd(self.native_cmd(cs)) { return true; }
            let mut q = self.equiv(cs) + 1;
            if k < b && self.host.hv.native.tokens[k] == OTHER_TOKEN + b'[' as i32 { return self.native_match(q, k, b).is_some(); }
            while self.toks[q] != 0 && self.toks[q] != END_MATCH_TOKEN && self.toks[q] != OTHER_TOKEN + b']' as i32 { q += 1; }
            return self.toks[q] != OTHER_TOKEN + b']' as i32 || self.native_match(q + 1, k, b).is_some();
        }
        if !self.native_body_fits(body, cs, k, b) { return false; }
        let (mut last, mut q) = (0, body);
        while self.toks[q] != 0 { last = self.toks[q]; q += 1; }
        last < CS_TOKEN_FLAG || last - CS_TOKEN_FLAG == cs || native_scratch_name(self.native_name(last - CS_TOKEN_FLAG)) || self.native_args_fit(last - CS_TOKEN_FLAG, k, b, depth + 1)
    }

    fn native_body_fits(&self, mut q: i32, cs: i32, mut k: usize, b: usize) -> bool {
        let mut wanted = 0;
        while self.toks[q] != 0 {
            let t = self.toks[q]; q += 1;
            if wanted > 0 {
                if t == SPACE_TOKEN { continue; }
                if is_left_brace(t) {
                    let mut depth = 1;
                    while depth > 0 && self.toks[q] != 0 {
                        let x = self.toks[q];
                        if x < CS_TOKEN_FLAG { match x >> 8 { LEFT_BRACE => depth += 1, RIGHT_BRACE => depth -= 1, _ => {} } }
                        q += 1;
                    }
                }
                wanted -= 1;
                continue;
            }
            if t < CS_TOKEN_FLAG || t - CS_TOKEN_FLAG == cs { continue; }
            let d = t - CS_TOKEN_FLAG;
            let w = self.eqtb[d];
            let ty = w.b0() & !ARMED_BITS;
            if ty == IF_TEST && w.rh() == IFX_CODE { q += 2; continue; }
            if is_macro_cmd(ty) && !native_scratch_name(self.native_name(d)) { wanted = self.native_undelimited(d); }
        }
        let tokens = &self.host.hv.native.tokens;
        while wanted > 0 {
            while k < b && tokens[k] == SPACE_TOKEN { k += 1; }
            if k >= b { return false; }
            let t = tokens[k]; k += 1;
            if is_right_brace(t) { return false; }
            if is_left_brace(t) { let Some(e) = native_group_end(tokens, k, b) else { return false }; k = e; }
            wanted -= 1;
        }
        true
    }

    fn native_undelimited(&self, cs: i32) -> u32 {
        let mut p = self.equiv(cs) + 1;
        if self.toks[p] == PROTECTED_TOKEN { p += 1; }
        let mut n = u32::from(self.native_name(cs) == b"use@mathgroup");
        while self.toks[p] != END_MATCH_TOKEN {
            let x = self.toks[p];
            if x == 0 || x >= CS_TOKEN_FLAG || x >> 8 != MATCH { return 0; }
            n += 1; p += 1;
        }
        n
    }

    fn native_match(&self, p: i32, k: usize, b: usize) -> Option<(usize, i32)> {
        let budget = &self.host.hv.native.scan_budget;
        if budget.get() == 0 { return None; }
        let r = self.native_match_tokens(p, k, b);
        budget.set(budget.get().saturating_sub((r.map_or(b, |x| x.0).saturating_sub(k) + 1) as u32));
        r
    }

    fn native_match_tokens(&self, mut p: i32, mut k: usize, b: usize) -> Option<(usize, i32)> {
        let tokens = &self.host.hv.native.tokens;
        loop {
            let x = self.toks[p];
            if x == END_MATCH_TOKEN || x == 0 { return Some((k, p)); }
            if x >= CS_TOKEN_FLAG || x >> 8 != MATCH {
                if k >= b || tokens[k] != x { return None; }
                k += 1; p += 1; continue;
            }
            let next = self.toks[p + 1]; p += 1;
            if next == END_MATCH_TOKEN || (next < CS_TOKEN_FLAG && next >> 8 == MATCH) {
                while k < b && tokens[k] == SPACE_TOKEN { k += 1; }
                if k >= b { return None; }
                let t = tokens[k]; k += 1;
                if is_right_brace(t) { return None; }
                if is_left_brace(t) { k = native_group_end(tokens, k, b)?; }
                continue;
            }
            let mut q = p;
            while self.toks[q] != END_MATCH_TOKEN && self.toks[q] != 0 && (self.toks[q] >= CS_TOKEN_FLAG || self.toks[q] >> 8 != MATCH) { q += 1; }
            let delim = q - p;
            loop {
                if k >= b { return None; }
                if (0..delim).all(|i| k + (i as usize) < b && tokens[k + i as usize] == self.toks[p + i]) { k += delim as usize; break; }
                let t = tokens[k]; k += 1;
                if is_right_brace(t) { return None; }
                if is_left_brace(t) { k = native_group_end(tokens, k, b)?; }
            }
            p = q;
        }
    }

    fn native_cell_start(&self, a: usize, b: usize) -> Result<(), &'static str> {
        const WHY: &str = "what a cell starts with is expanded outside it";
        let mut budget = 256;
        for k in a..b {
            let t = self.host.hv.native.tokens[k];
            match self.native_solid(t, false, 0, &mut budget) {
                Solidity::Solid => {
                    if t >= CS_TOKEN_FLAG && self.native_starts_with_argument(t - CS_TOKEN_FLAG) {
                        let tokens = &self.host.hv.native.tokens;
                        let mut i = k + 1;
                        while i < b && tokens[i] == SPACE_TOKEN { i += 1; }
                        if i < b && is_left_brace(tokens[i]) { i += 1; }
                        if i < b && !is_right_brace(tokens[i]) && self.native_solid(tokens[i], false, 0, &mut budget) != Solidity::Solid { return Err(WHY); }
                    }
                    return Ok(());
                }
                Solidity::Vanishes => if t >= CS_TOKEN_FLAG && self.native_takes_any(t - CS_TOKEN_FLAG) { return Err(WHY); }
                Solidity::Unknown => return Err(WHY),
            }
        }
        Err(WHY)
    }

    fn native_starts_with_argument(&self, cs: i32) -> bool {
        self.native_is_macro(cs) && self.native_body_after_params(self.equiv(cs)).is_some_and(|p| self.toks[p] < CS_TOKEN_FLAG && self.toks[p] >> 8 == OUT_PARAM)
    }

    fn native_takes_any(&self, cs: i32) -> bool {
        if !self.native_is_macro(cs) { return false; }
        let p = self.equiv(cs) + 1;
        (if self.toks[p] == PROTECTED_TOKEN { self.toks[p + 1] } else { self.toks[p] }) != END_MATCH_TOKEN
    }

    fn native_solid(&self, t: i32, from_macro: bool, depth: u32, budget: &mut u32) -> Solidity {
        if t < CS_TOKEN_FLAG {
            return match t >> 8 {
                SPACER => Solidity::Vanishes,
                MATCH => Solidity::Unknown,
                OTHER_CHAR if from_macro && t & 255 == b'|' as i32 => Solidity::Unknown,
                _ => Solidity::Solid,
            };
        }
        let cs = t - CS_TOKEN_FLAG;
        if cs == ACTIVE_BASE + b'|' as i32 || cs == ACTIVE_BASE + b';' as i32 || cs == ACTIVE_BASE + b':' as i32 { return Solidity::Unknown; }
        let w = self.eqtb[cs];
        let ty = w.b0() & !ARMED_BITS;
        if !is_macro_cmd(ty) {
            return match ty {
                EXPAND_AFTER | NO_EXPAND | INPUT | IF_TEST | FI_OR_ELSE | CS_NAME | CONVERT | THE | TOP_BOT_MARK | UNDEFINED_CS | OMIT | NO_ALIGN | CAR_RET | TAB_MARK => Solidity::Unknown,
                _ => Solidity::Solid,
            };
        }
        if cs == self.v_image.cd.names[N_PROTECTED_TESTOPT] || cs == self.v_image.cd.names[N_TESTOPT] || matches!(self.native_name(cs), b"@ifundefined" | b"@ifnextchar" | b"@ifstar") {
            return Solidity::Solid;
        }
        if depth > 32 || *budget == 0 { return Solidity::Unknown; }
        *budget -= 1;
        let mut p = w.rh() + 1;
        if self.toks[p] == PROTECTED_TOKEN { return Solidity::Solid; }
        while self.toks[p] != END_MATCH_TOKEN { p += 1; }
        p += 1;
        let mut parameter = false;
        while self.toks[p] != 0 {
            let t = self.toks[p]; p += 1;
            if t < CS_TOKEN_FLAG && t >> 8 == OUT_PARAM { parameter = true; continue; }
            match self.native_solid(t, true, depth + 1, budget) {
                Solidity::Vanishes => {}
                s => return s,
            }
        }
        if parameter { Solidity::Unknown } else { Solidity::Vanishes }
    }

    fn native_math_active(&mut self) -> Result<(), u8> {
        for c in 0..256 {
            if self.math_code(c) == 0x8000 {
                if !self.nt().active_kept && matches!(c as u8, b';' | b':' | b'|') && self.cat_code(c) != ACTIVE_CHAR { continue; }
                match self.native_walk_cs(ACTIVE_BASE + c, 0) {
                    Err(R_UNDEFINED) | Ok(()) => {}
                    Err(r) => return Err(r),
                }
            }
        }
        Ok(())
    }

    fn native_primitives(&mut self) -> Result<(), u8> {
        self.native_primitive_list();
        let prims = core::mem::take(&mut self.host.hv.native.prims);
        let mut r = Ok(());
        for &(cs, cmd, chr) in &prims {
            let w = self.eqtb[cs];
            let t = w.b0() & !ARMED_BITS;
            if t == cmd && w.rh() == chr { continue; }
            if t == UNDEFINED_CS { r = Err(R_UNDEFINED); break; }
            if is_macro_cmd(t) {
                self.native_closure_known(cs, w.rh());
                let m = *self.host.hv.native.memo.at(cs);
                if m.closure_local != 0 { r = Err(m.closure_local); self.host.hv.native.culprit = cs; break; }
                if !m.known { self.host.hv.native.safe_seen.push(cs); }
            }
        }
        self.host.hv.native.prims = prims;
        r
    }

    fn native_primitive_list(&mut self) {
        if !self.host.hv.native.prims.is_empty() { return; }
        let mut prims = Vec::new();
        for p in 1..=PRIM_SIZE {
            let s = self.prim_text(p) - 1;
            if s < 256 || s >= self.str_ptr { continue; }
            let name = self.str_pool.range(self.str_start[s], self.str_start[s + 1]).to_vec();
            let cs = self.find_cs(&name);
            if cs != UNDEFINED_CONTROL_SEQUENCE { prims.push((cs, self.prim_eq_type(p), self.prim_equiv(p))); }
        }
        prims.sort_unstable_by_key(|p| p.0);
        self.host.hv.native.prims = prims;
    }

    fn native_is_primitive(&mut self, cs: i32) -> bool {
        self.native_primitive_list();
        self.host.hv.native.prims.binary_search_by_key(&cs, |p| p.0).is_ok()
    }

    fn native_closure_known(&mut self, cs: i32, ptr: i32) -> bool {
        let m = *self.host.hv.native.memo.at(cs);
        if m.closure_ptr == ptr && !m.closure_lost { return m.known; }
        if m.closure_ptr != ptr { self.native_release_held(m.closure_ptr, ptr); }
        let start = self.host.hv.native.deps.len() as u32;
        let (known, local) = if self.native_closure_in_file(cs, ptr) { (true, 0) } else { self.native_closure_look(cs, ptr) };
        let end = self.host.hv.native.deps.len() as u32;
        let m = self.host.hv.native.memo.at(cs);
        m.closure_ptr = ptr; m.closure_lost = false; m.known = known; m.closure_local = local; m.all = (start, end);
        known
    }

    fn native_closure_in_file(&mut self, cs: i32, ptr: i32) -> bool {
        if self.host.hv.native.closure_has_list { return false; }
        if self.host.hv.native.closure_file.is_none() {
            self.host.hv.native.closure_file = Some(self.checkpoint_closure_read().and_then(|b| ClosureFile::decode(&b)).unwrap_or_default());
        }
        let Some(e) = self.host.hv.native.closure_file.as_ref().and_then(|f| f.find(cs)) else { return false };
        if e.ptr != ptr || e.ty != self.native_cmd(cs) || self.native_closure_sum(ptr) != (e.len, e.sum) { return false; }
        let hv = &mut self.host.hv.native;
        let file = hv.closure_file.as_ref().expect("just looked");
        hv.deps.extend_from_slice(&file.deps[e.deps.0 as usize..e.deps.1 as usize]);
        hv.closure_from_file += 1;
        true
    }

    fn native_closure_sum(&self, ptr: i32) -> (u32, u64) {
        const PRIME: u64 = 0x0000_0100_0000_01b3;
        let (mut h, mut p) = (0xcbf2_9ce4_8422_2325u64, ptr + 1);
        loop {
            let t = self.toks[p];
            if t == 0 { return ((p - ptr - 1) as u32, h); }
            h = (h ^ t as u32 as u64).wrapping_mul(PRIME);
            p += 1;
        }
    }

    pub(crate) fn native_closure_keep(&mut self) {
        let mut new = core::mem::take(&mut self.host.hv.native.closure_new);
        new.sort_unstable(); new.dedup();
        let old = self.host.hv.native.closure_file.take().unwrap_or_default();
        new.retain(|&cs| { let ptr = self.host.hv.native.memo.at(cs).closure_ptr; old.find(cs).is_none_or(|e| e.ptr == ptr) });
        if new.is_empty() { return; }
        let Some(ck) = self.checkpoint_closure_image() else { return };
        let (eqtb_at, toks_at) = crate::state::POD_SECTIONS.iter().fold((None, None), |(e, t), s| match s.name {
            "eqtb" => (Some(s.offset), t), "toks" => (e, Some(s.offset)), _ => (e, t),
        });
        let (Some(eqtb_at), Some(toks_at)) = (eqtb_at, toks_at) else { return };
        let (mut added, mut buf) = (Vec::<(ClosureEntry, Vec<i32>)>::with_capacity(new.len()), Vec::new());
        for cs in new {
            let (m, w) = (*self.host.hv.native.memo.at(cs), self.eqtb[cs]);
            let ty = w.b0() & !ARMED_BITS;
            if !m.known || m.closure_ptr == 0 || w.rh() != m.closure_ptr { continue; }
            let ptr = m.closure_ptr;
            let mut was = [0u8; 8];
            if !ck.read(eqtb_at + cs as usize * 8, &mut was) { continue; }
            let was = Word::from_raw(u64::from_le_bytes(was));
            if was.rh() != ptr {
                added.push((ClosureEntry { cs, ptr: was.rh(), ty: 0, len: CLOSURE_NOT_THERE, sum: 0, deps: (0, 0) }, Vec::new()));
                continue;
            }
            if was.b0() & !ARMED_BITS != ty { continue; }
            let (len, sum) = self.native_closure_sum(ptr);
            let (at, n) = (toks_at + (ptr as usize + 1) * 4, (len as usize + 1) * 4);
            buf.resize(n, 0);
            if !ck.read(at, &mut buf) || buf[..] != *crate::raw::image_bytes(self, at, n) { continue; }
            added.push((ClosureEntry { cs, ptr, ty, len, sum, deps: (0, 0) }, self.host.hv.native.deps[m.all.0 as usize..m.all.1 as usize].to_vec()));
        }
        if added.is_empty() { return; }
        let mut all: Vec<_> = old.entries.iter().filter(|e| added.binary_search_by_key(&e.cs, |a| a.0.cs).is_err())
            .map(|e| (*e, old.deps[e.deps.0 as usize..e.deps.1 as usize].to_vec())).collect();
        all.append(&mut added);
        all.sort_by_key(|a| a.0.cs);
        let mut file = ClosureFile::default();
        for (mut e, d) in all {
            let a = file.deps.len() as u32;
            file.deps.extend_from_slice(&d);
            e.deps = (a, file.deps.len() as u32);
            file.entries.push(e);
        }
        self.checkpoint_closure_write(&file.encode());
    }

    pub(crate) fn native_closure_counts(&self) -> (u32, usize) { (self.host.hv.native.closure_from_file, self.host.hv.native.closure_new.len()) }

    fn native_closure_look(&mut self, cs: i32, ptr: i32) -> (bool, u8) {
        let known = self.nt_known(self.native_macro_hash(cs, ptr));
        if known && !self.host.hv.native.closure_has_list && self.checkpoint_has_closure_file() { self.host.hv.native.closure_new.push(cs); }
        let (mut local, mut p, mut named, mut assigned) = (0, ptr + 1, 0, false);
        while self.toks[p] != 0 {
            let t = self.toks[p]; p += 1;
            let (target, only_named) = (core::mem::take(&mut assigned), named > 0);
            if only_named { named -= 1; }
            if t < CS_TOKEN_FLAG {
                if !known && t >> 8 == TAB_MARK && !only_named { local = R_ALIGNMENT; }
                if t == OTHER_TOKEN + b'`' as i32 { named = 1; }
                continue;
            }
            let d = t - CS_TOKEN_FLAG;
            let w = self.eqtb[d];
            let ty = w.b0() & !ARMED_BITS;
            assigned = matches!(ty, LET | DEF);
            if !known {
                if !only_named && (d == ACTIVE_BASE + b'&' as i32 || matches!(ty, TAB_MARK | CAR_RET | OMIT | NO_ALIGN)) { local = R_ALIGNMENT; }
                else if !only_named && (d == SINGLE_BASE + b'\\' as i32 || native_structural_name(self.native_name(d))) { local = R_STRUCTURE; }
                match ty { LET | DEF => named = 1, IF_TEST if w.rh() == IFX_CODE => named = 2, _ => {} }
            }
            if d == SINGLE_BASE + b'\\' as i32 { continue; }
            let name = self.native_name(d);
            let skip = native_scratch_name(name) || [&b"pgf"[..], b"tikz", b"endpgf", b"endtikz"].iter().any(|q| name.starts_with(q)) || matches!(name, b"par" | b"@par" | b"@@par");
            if !skip && !target { self.host.hv.native.deps.push(d); }
        }
        (known, local)
    }

    fn native_closure(&mut self) -> Result<(), u8> {
        let r = self.native_closure_walk();
        if r.is_err() {
            let hv = &mut self.host.hv.native;
            hv.flat.clear(); hv.flat_gen += 1; hv.held_changes += 1;
        }
        r
    }

    fn native_closure_walk(&mut self) -> Result<(), u8> {
        let hv = &mut self.host.hv.native;
        hv.flat_gen = hv.flat_gen.max(1);
        let generation = hv.flat_gen;
        let mut flat = core::mem::take(&mut hv.flat);
        let mut todo = Vec::new();
        flat.retain(|&(cs, ptr)| { let same = self.eqtb[cs].rh() == ptr; if !same { todo.push(cs); } same });
        let hv = &mut self.host.hv.native;
        hv.flat = flat;
        hv.held_changes += !todo.is_empty() as u64;
        for &cs in &todo { hv.memo.at(cs).closure_stamp = 0; }
        loop {
            let hv = &mut self.host.hv.native;
            let Some(cs) = todo.pop().or_else(|| hv.safe_seen.pop()) else { break };
            let w = self.eqtb[cs];
            if !is_macro_cmd(w.b0() & !ARMED_BITS) {
                let m = hv.memo.at(cs);
                if m.closure_stamp != generation { m.closure_stamp = generation; hv.flat.push((cs, w.rh())); hv.held_changes += 1; }
                continue;
            }
            if hv.budget == 0 { return Err(R_BUDGET); }
            hv.budget -= 1;
            self.native_closure_known(cs, w.rh());
            let hv = &mut self.host.hv.native;
            let m = hv.memo.at(cs);
            if m.closure_local != 0 { let r = m.closure_local; hv.culprit = cs; return Err(r); }
            if m.closure_stamp == generation { continue; }
            m.closure_stamp = generation;
            let (a, b) = m.all;
            hv.flat.push((cs, w.rh())); hv.held_changes += 1;
            todo.extend_from_slice(&hv.deps[a as usize..b as usize]);
        }
        Ok(())
    }

    fn native_env_kind(&self, name: &[u8], cs: i32) -> u8 {
        let kind = if ENV_TABS.contains(&name) { 2 } else if ENV_LINES.contains(&name) { 1 } else { 0 };
        if kind != 0 && self.native_is_stock(cs) { kind } else { 0 }
    }

    fn native_is_stock(&self, cs: i32) -> bool { self.native_is_macro(cs) && self.nt_known(self.native_macro_hash(cs, self.equiv(cs))) }

    fn native_env_name(&self, k: usize) -> Vec<u8> {
        let (tokens, mut v, mut i) = (&self.host.hv.native.tokens, Vec::new(), k + 1);
        while i < tokens.len() && tokens[i] < CS_TOKEN_FLAG && tokens[i] >> 8 != RIGHT_BRACE { v.push((tokens[i] & 255) as u8); i += 1; }
        v
    }

    fn native_env_css(&self, name: &[u8]) -> (i32, i32) {
        let end: Vec<u8> = b"end".iter().chain(name).copied().collect();
        (self.find_cs(name), self.find_cs(&end))
    }

    fn native_walk_cs(&mut self, cs: i32, depth: u32) -> Result<(), u8> {
        if cs == UNDEFINED_CONTROL_SEQUENCE { return Err(R_UNDEFINED); }
        if cs == ACTIVE_BASE + b'!' as i32 { return Err(R_PGF); }
        if matches!(cs - ACTIVE_BASE, x if x == b';' as i32 || x == b':' as i32 || x == b'|' as i32) && !self.nt().active_kept && self.cat_code(cs - ACTIVE_BASE) != ACTIVE_CHAR {
            return Err(R_PGF);
        }
        if cs == ACTIVE_BASE + b'&' as i32 { return Err(R_ALIGNMENT); }
        let w = self.eqtb[cs];
        let t = w.b0() & !ARMED_BITS;
        if is_macro_cmd(t) {
            if t >= OUTER_CALL { return Err(R_OUTER); }
            if w.rh() == self.equiv(self.par_loc) { return Err(R_FORMULA); }
            let name = self.native_name(cs);
            if matches!(name, b"definecolor" | b"colorlet" | b"providecolor" | b"xglobal" | b"xdefinecolor" | b"definecolors" | b"providecolors" | b"definecolorset" | b"providecolorset" | b"selectcolormodel" | b"definecolorseries" | b"tracingall" | b"tracingnone" | b"loggingall" | b"showoutput") {
                return Err(R_LEAK);
            }
            if matches!(name, b"eqno" | b"leqno") { return Err(R_FORMULA); }
            return self.native_walk_macro(cs, w.rh(), depth);
        }
        match self.native_meaning_of(cs, t, w.rh()) { 0 => Ok(()), r => Err(r) }
    }

    fn native_name(&self, cs: i32) -> &[u8] {
        if cs < HASH_BASE || (cs > EQTB_SIZE && cs > self.eqtb_top) { return &[]; }
        let s = self.text(cs);
        if s <= 0 || s >= self.str_ptr { return &[]; }
        self.str_pool.range(self.str_start[s], self.str_start[s + 1])
    }

    fn native_is_structural(&self, t: i32) -> bool {
        if t < CS_TOKEN_FLAG { return t >> 8 == TAB_MARK; }
        let cs = t - CS_TOKEN_FLAG;
        cs == SINGLE_BASE + b'\\' as i32 || cs == ACTIVE_BASE + b'&' as i32 || cs == self.v_image.cd.names[N_END] || native_structural_name(self.native_name(cs))
    }

    fn native_meaning_of(&self, cs: i32, t: i32, chr: i32) -> u8 {
        if cs >= HASH_BASE {
            let name = self.native_name(cs);
            if is_pgf_name(name) { return R_PGF; }
            if native_structural_name(name) { return R_STRUCTURE; }
        }
        match t {
            UNDEFINED_CS => R_UNDEFINED,
            XRAY | STOP | INPUT | READ_TO_CS | IN_STREAM | PARTOKEN_NAME => R_PRIMITIVE,
            LEADER_SHIP if chr == A_LEADERS - 1 => R_PRIMITIVE,
            DEF_CODE if chr == CAT_CODE_BASE => R_CATCODE,
            ASSIGN_INT if chr == INT_BASE + END_LINE_CHAR_CODE => R_CATCODE,
            ASSIGN_INT if chr == INT_BASE + GLOBAL_DEFS_CODE || native_is_tracing(chr - INT_BASE) => R_TRACING,
            ASSIGN_TOKS if matches!(chr, EVERY_HBOX_LOC | EVERY_VBOX_LOC | EVERY_MATH_LOC) => R_TRACING,
            PAR_END | VSKIP | HRULE | UN_HBOX | UN_VBOX | EQ_NO | END_CS_NAME => R_FORMULA,
            TOP_BOT_MARK | CASE_SHIFT => R_CSNAME,
            ASSIGN_FONT_DIMEN | ASSIGN_FONT_INT | DEF_FONT => R_LEAK,
            EXTENSION if chr == OPEN_NODE => R_LEAK,
            DEF_CODE if chr == MATH_CODE_BASE => R_LEAK,
            ASSIGN_TOKS | TOKS_REGISTER if chr < TOKS_BASE || (cs >= HASH_BASE && matches!(self.native_name(cs), b"everymath" | b"everydisplay")) => R_LEAK,
            ASSIGN_INT if native_param_is_real_pgfs(chr - INT_BASE) => R_LEAK,
            TAB_MARK | CAR_RET | OMIT | NO_ALIGN => R_ALIGNMENT,
            LAST_ITEM if matches!(chr, LAST_NODE_TYPE_CODE | INPUT_LINE_NO_CODE | BADNESS_CODE | PDF_LAST_OBJ_CODE | PDF_LAST_XFORM_CODE | PDF_LAST_XIMAGE_CODE | PDF_LAST_XIMAGE_PAGES_CODE | PDF_LAST_ANNOT_CODE | PDF_LAST_X_POS_CODE | PDF_LAST_Y_POS_CODE | PDF_LAST_XIMAGE_COLORDEPTH_CODE | PDF_LAST_LINK_CODE | CURRENT_GROUP_LEVEL_CODE | CURRENT_GROUP_TYPE_CODE | CURRENT_IF_LEVEL_CODE | CURRENT_IF_TYPE_CODE | CURRENT_IF_BRANCH_CODE) => R_PLACE,
            EXTENSION => match chr {
                WRITE_NODE | CLOSE_NODE | SPECIAL_NODE | IMMEDIATE_CODE | PDF_LITERAL_NODE | PDF_COLORSTACK_NODE | SET_LANGUAGE_CODE | PDF_REFXIMAGE_NODE | PDF_REFXFORM_NODE | PDF_SAVE_NODE | PDF_RESTORE_NODE | PDF_SETMATRIX_NODE => 0,
                _ => R_POSITION,
            },
            _ => 0,
        }
    }

    fn native_walk_macro(&mut self, cs: i32, ptr: i32, depth: u32) -> Result<(), u8> {
        if depth > WALK_DEPTH { return Err(R_BUDGET); }
        let hv = &mut self.host.hv.native;
        if hv.budget == 0 { return Err(R_BUDGET); }
        hv.budget -= 1;
        let (stamp, m) = (hv.stamp, *hv.memo.at(cs));
        if m.ptr == ptr && m.stamp == stamp && !m.walk_lost { return if m.verdict == 0 { Ok(()) } else { Err(m.verdict) }; }
        let m = if m.ptr == ptr && !m.walk_lost { m } else {
            if m.ptr != ptr { self.native_release_held(m.ptr, ptr); }
            self.native_analyse(cs, ptr, m)
        };
        let hv = &mut self.host.hv.native;
        if m.local != 0 { hv.culprit = cs; }
        if m.safe { hv.safe_seen.push(cs); }
        *hv.memo.at(cs) = Memo { stamp, verdict: m.local, ..m };
        if m.local != 0 { return Err(m.local); }
        let (a, b) = m.deps;
        for k in a..b {
            let dep = self.host.hv.native.deps[k as usize];
            if let Err(r) = self.native_walk_cs(dep, depth + 1) {
                self.host.hv.native.memo.at(cs).verdict = r;
                if self.v_image.cd.report_names { self.host.hv.native.chain.push(cs); }
                return Err(r);
            }
        }
        Ok(())
    }

    fn native_analyse(&mut self, cs: i32, ptr: i32, old: Memo) -> Memo {
        let mut m = if native_aftergroup_of_latex(self.native_name(cs)) {
            Memo { ptr, local: R_AFTER_GROUP, ..Memo::default() }
        } else if native_runs_a_hook(self.native_name(cs)) {
            Memo { ptr, local: R_STRUCTURE, ..Memo::default() }
        } else {
            let h = self.native_macro_hash(cs, ptr);
            if self.nt_safe(h) { Memo { ptr, safe: true, ..Memo::default() } } else { self.native_analyse_body(cs, ptr, h) }
        };
        m.closure_ptr = old.closure_ptr; m.known = old.known; m.closure_local = old.closure_local;
        m.all = old.all; m.closure_stamp = old.closure_stamp; m.closure_lost = old.closure_lost;
        m
    }

    #[cfg(feature = "commute-probe")]
    pub fn native_severe(&self, cs: i32, t: i32, chr: i32) -> bool {
        matches!(self.native_meaning_of(cs, t, chr), R_CATCODE | R_PRIMITIVE | R_POSITION)
    }

    fn native_analyse_body(&mut self, cs: i32, ptr: i32, h: u64) -> Memo {
        let mut m = Memo { ptr, ..Memo::default() };
        let name = self.native_name(cs);
        if is_pgf_name(name) { m.local = R_PGF; return m; }
        if native_structural_name(name) { m.local = R_STRUCTURE; return m; }
        let (stock, start) = (self.nt_known(h), self.host.hv.native.deps.len() as u32);
        let (begin, end, backslash) = (self.v_image.cd.names[N_BEGIN], self.v_image.cd.names[N_END], SINGLE_BASE + b'\\' as i32);
        let (mut aligned, mut boxed, mut mmode, mut mmode_else) = (false, None::<OpenBox>, 0usize, false);
        let (mut envs, mut nenvs, mut bal) = ([0u8; 8], 0, Balance::default());
        let mut p = ptr + 1;
        while self.toks[p] != END_MATCH_TOKEN && self.toks[p] != 0 { p += 1; }
        let (mut prev, mut named, mut target, mut value, mut code) = (0, 0, false, false, false);
        loop {
            let t = self.toks[p]; p += 1;
            if t == 0 { break; }
            if named > 0 && t != END_MATCH_TOKEN {
                named -= 1;
                let name_is_ours = target && t >= CS_TOKEN_FLAG && is_pgf_name(self.native_name(t - CS_TOKEN_FLAG));
                if !stock && (name_is_ours || self.native_is_structural(t)) { m.local = if name_is_ours { R_PGF } else { R_STRUCTURE }; break; }
                if !stock && target && t >= CS_TOKEN_FLAG && self.native_is_primitive(t - CS_TOKEN_FLAG) { m.local = R_LEAK; break; }
                if !stock && code && t < CS_TOKEN_FLAG && matches!(t >> 8, LEFT_BRACE | RIGHT_BRACE) { m.local = R_GROUP; break; }
                code = false; target = false; prev = t;
                continue;
            }
            let is_value = value && t != OTHER_TOKEN + b'=' as i32 && t != SPACE_TOKEN;
            if t < CS_TOKEN_FLAG {
                if is_value { value = false; }
                match t >> 8 {
                    TAB_MARK if !aligned && (nenvs == 0 || envs[nenvs - 1] != 2) => { m.local = R_ALIGNMENT; break; }
                    LEFT_BRACE if !is_value => bal.braces += 1,
                    RIGHT_BRACE if !is_value => { bal.braces -= 1; native_close_box(&mut boxed, bal.braces, native_opens_argument(self.toks[p])); }
                    MATH_SHIFT if !is_value => {
                        if !stock && !mmode_else && !native_in_box(boxed, bal.braces) { m.local = R_FORMULA; break; }
                        bal.dollars = !bal.dollars;
                    }
                    _ => {}
                }
                if t == OTHER_TOKEN + b'`' as i32 { named = 1; code = true; }
                prev = t;
                continue;
            }
            let d = t - CS_TOKEN_FLAG;
            if d == end {
                let Some((name, after)) = self.native_env_name_in_body(p) else { m.local = R_ENV; break; };
                if name == b"tikzcd" || (nenvs == 0 && !stock) { m.local = R_ENV; break; }
                nenvs = nenvs.saturating_sub(1); p = after; prev = t;
                continue;
            }
            let w = self.eqtb[d];
            let ty = w.b0() & !ARMED_BITS;
            if ty == CS_NAME && w.rh() == 0 {
                let (mut q, mut name, mut fixed) = (p, Vec::new(), true);
                while self.toks[q] != 0 {
                    let x = self.toks[q];
                    if x >= CS_TOKEN_FLAG {
                        if self.native_cmd(x - CS_TOKEN_FLAG) == END_CS_NAME { break; }
                        fixed = false; break;
                    }
                    if x >> 8 == OUT_PARAM { fixed = false; break; }
                    name.push((x & 255) as u8); q += 1;
                }
                if !fixed || self.toks[q] == 0 { m.local = R_CSNAME; break; }
                let found = self.find_cs(&name);
                if found != UNDEFINED_CONTROL_SEQUENCE { self.host.hv.native.deps.push(found); }
                p = q + 1;
                continue;
            }
            if d == begin {
                let Some((name, after)) = self.native_env_name_in_body(p) else { m.local = R_ENV; break; };
                if ENV_DISPLAY.contains(&name.as_slice()) { m.local = R_FORMULA; break; }
                if name == b"tikzcd" || nenvs == envs.len() { m.local = R_ENV; break; }
                let (n, e) = self.native_env_css(&name);
                if n == UNDEFINED_CONTROL_SEQUENCE || e == UNDEFINED_CONTROL_SEQUENCE { m.local = R_ENV; break; }
                self.host.hv.native.deps.extend_from_slice(&[n, e]);
                envs[nenvs] = if stock { 2 } else { self.native_env_kind(&name, n) }; nenvs += 1; p = after;
                continue;
            }
            if d == backslash {
                let assigned = prev >= CS_TOKEN_FLAG && matches!(self.native_cmd(prev - CS_TOKEN_FLAG), LET | DEF);
                if !assigned && !aligned && (nenvs == 0 || envs[nenvs - 1] == 0) { m.local = R_STRUCTURE; break; }
                prev = t; continue;
            }
            if !is_value && !bal.meaning(ty, w.rh()) && !stock { m.local = R_GROUP; break; }
            value = false;
            if !stock && native_global_param(ty) && prev >= CS_TOKEN_FLAG && self.native_cmd(prev - CS_TOKEN_FLAG) == PREFIX { m.local = R_LEAK; break; }
            if !stock && native_is_math_delimiter(d) { m.local = R_FORMULA; break; }
            match ty {
                HALIGN | VALIGN if !stock && !native_in_box(boxed, bal.braces) => { m.local = R_FORMULA; break; }
                HALIGN | VALIGN => aligned = true,
                MAKE_BOX | VCENTER if boxed.is_none() => boxed = Some(OpenBox { depth: bal.braces, args: 1 }),
                CALL..END_TEMPLATE if boxed.is_none() && native_opens_argument(self.toks[p]) && native_takes_text(self.native_name(d)) > 0 && self.native_is_stock(d) => {
                    boxed = Some(OpenBox { depth: bal.braces, args: native_takes_text(self.native_name(d)) });
                }
                IF_TEST if w.rh() == IF_MMODE_CODE && !mmode_else => mmode = bal.nconds,
                FI_OR_ELSE if w.rh() == ELSE_CODE && mmode != 0 && mmode == bal.nconds => mmode_else = true,
                FI_OR_ELSE if w.rh() == FI_CODE && mmode > bal.nconds => { mmode = 0; mmode_else = false; }
                TAB_MARK | CAR_RET | OMIT | NO_ALIGN if !aligned && (nenvs == 0 || envs[nenvs - 1] != 2) => { m.local = R_ALIGNMENT; break; }
                TAB_MARK | CAR_RET | OMIT | NO_ALIGN => { prev = t; continue; }
                IF_TEST if w.rh() == IFX_CODE => named = 2,
                IF_TEST if w.rh() == IF_CS_CODE => {
                    let mut q = p;
                    while self.toks[q] != 0 && (self.toks[q] < CS_TOKEN_FLAG || self.native_cmd(self.toks[q] - CS_TOKEN_FLAG) != END_CS_NAME) { q += 1; }
                    if self.toks[q] == 0 { m.local = R_GROUP; break; }
                    p = q + 1; continue;
                }
                IF_TEST if w.rh() == IF_DEF_CODE => named = 1,
                LET if w.rh() == NORMAL => { named = 1; target = true; value = true; }
                DEF => { named = 1; target = true; }
                AFTER_GROUP if !bal.in_group() => { m.local = R_AFTER_GROUP; break; }
                THE if !stock && w.rh() == 0 && !self.native_the_takes(self.toks[p]) => { m.local = R_THE; break; }
                _ => {}
            }
            if ty == UNDEFINED_CS && self.native_undefined_is_fine(d) { prev = t; continue; }
            if self.native_is_expl3(d) {
                if self.native_name(d) == b"__cmd_start:nNNnnn" && self.native_group_has_v(p) { m.local = R_CATCODE; break; }
                if !is_macro_cmd(ty) || self.nt_known(self.native_macro_hash(d, w.rh())) { prev = t; continue; }
            }
            if is_macro_cmd(ty) {
                if ty >= OUTER_CALL { m.local = R_OUTER; break; }
                self.host.hv.native.deps.push(d);
            } else {
                let r = self.native_meaning_of(d, ty, w.rh());
                if r != 0 && !(stock && matches!(r, R_FORMULA | R_PEEK | R_PLACE | R_LEAK)) {
                    m.local = r;
                    if self.v_image.cd.report_names { self.host.hv.native.chain.push(d); }
                    break;
                }
                if r == 0 { self.host.hv.native.deps.push(d); }
            }
            prev = t;
        }
        if m.local == 0 && !stock && (!bal.closed() || nenvs != 0) { m.local = R_GROUP; }
        m.deps = (start, self.host.hv.native.deps.len() as u32);
        m
    }

    fn native_env_name_in_body(&self, p: i32) -> Option<(Vec<u8>, i32)> {
        if !is_left_brace(self.toks[p]) { return None; }
        let (mut name, mut q) = (Vec::new(), p + 1);
        while !is_right_brace(self.toks[q]) {
            let x = self.toks[q];
            if x == 0 || x >= CS_TOKEN_FLAG || x >> 8 == OUT_PARAM { return None; }
            name.push((x & 255) as u8); q += 1;
        }
        Some((name, q + 1))
    }

    fn native_undefined_is_fine(&self, cs: i32) -> bool {
        if cs < SINGLE_BASE { return cs != ACTIVE_BASE + b'&' as i32; }
        let name = self.native_name(cs);
        name.contains(&b'@') || matches!(name, b"equal" | b"isodd" | b"lengthtest" | b"boolean" | b"isundefined" | b"AND" | b"OR" | b"NOT")
    }

    fn native_is_expl3(&self, cs: i32) -> bool {
        let name = self.native_name(cs);
        name.contains(&b':') || name.starts_with(b"__") || name.starts_with(b"l__") || name.starts_with(b"g__") || name.starts_with(b"c__")
    }

    fn native_group_has_v(&self, mut p: i32) -> bool {
        if !is_left_brace(self.toks[p]) { return false; }
        let mut depth = 1; p += 1;
        while depth > 0 && self.toks[p] != 0 {
            let t = self.toks[p];
            if t < CS_TOKEN_FLAG {
                match t >> 8 { LEFT_BRACE => depth += 1, RIGHT_BRACE => depth -= 1, _ if t & 255 == b'v' as i32 => return true, _ => {} }
            }
            p += 1;
        }
        false
    }

    pub fn native_macro_hash(&self, cs: i32, ptr: i32) -> u64 { self.native_macro_hash_to(cs, ptr, i32::MAX) }

    fn native_macro_hash_to(&self, cs: i32, ptr: i32, end: i32) -> u64 {
        const PRIME: u64 = 0x0000_0100_0000_01b3;
        let mut h = self.native_hash_name(0xcbf2_9ce4_8422_2325u64, cs);
        h = (h ^ (0x100 + self.native_cmd(cs) as u64)).wrapping_mul(PRIME);
        let mut p = ptr + 1;
        loop {
            let t = self.toks[p];
            if t == 0 || p >= end { return h; }
            p += 1;
            if t >= CS_TOKEN_FLAG { h = self.native_hash_name((h ^ 0x200).wrapping_mul(PRIME), t - CS_TOKEN_FLAG); }
            else { h = (h ^ (0x400 + t as u64)).wrapping_mul(PRIME); }
        }
    }

    pub fn native_meaning_hash(&self, cs: i32) -> Option<u64> {
        let w = self.eqtb[cs];
        let t = w.b0() & !ARMED_BITS;
        Some(if is_macro_cmd(t) { self.native_macro_hash(cs, w.rh()) }
            else if t == IF_TEST { 0x5357_0000 + w.rh() as u64 }
            else { 0x5052_0000_0000_0000 + ((t as u64) << 32) + w.rh() as u32 as u64 })
    }

    #[inline]
    fn native_hash_name(&self, mut h: u64, cs: i32) -> u64 {
        const PRIME: u64 = 0x0000_0100_0000_01b3;
        if cs < NULL_CS { return (h ^ (0x1000 + cs as u64)).wrapping_mul(PRIME); }
        for &c in self.native_name(cs) { h = (h ^ c as u64).wrapping_mul(PRIME); }
        h
    }

    // ---- Committing ----

    fn native_commit(&mut self) {
        let f = self.host.hv.native.found;
        while self.input_ptr > f.level { self.end_token_list(); }
        if f.is_file {
            for _ in 0..f.lines {
                self.line += 1; self.first = self.start();
                let file = self.cur_file();
                let ok = self.input_ln(file, true);
                debug_assert!(ok);
                self.firm_up_the_line();
                if self.end_line_char_inactive() { self.set_limit(self.limit() - 1); }
                else { self.buffer.put(self.limit(), self.end_line_char()); }
                self.first = self.limit() + 1;
            }
            self.set_loc(f.loc); self.set_state(MID_LINE);
        } else if f.param != 0 {
            self.set_loc(f.loc); self.begin_parameter_list(f.param); self.set_loc(f.param_loc);
        } else { self.set_loc(f.loc); }
    }

    // ---- Typesetting ----

    fn native_open_hbox(&mut self) {
        self.set_saved(0, 0); self.save_ptr += 1;
        self.set_saved(0, ADDITIONAL); self.set_saved(1, 0); self.save_ptr += 2;
        self.new_save_level(HBOX_GROUP);
        self.normal_paragraph(); self.push_nest();
        self.set_mode(-HMODE); self.set_space_factor(1000);
    }

    fn native_zero_glue(&mut self, code: i32) {
        if self.equiv(GLUE_BASE + code) != ZERO_GLUE {
            self.add_glue_ref(ZERO_GLUE);
            self.eq_define(GLUE_BASE + code, GLUE_REF, ZERO_GLUE);
        }
    }

    fn native_run_list(&mut self) {
        let list = core::mem::take(&mut self.host.hv.native.list);
        let breaks = core::mem::take(&mut self.host.hv.native.breaks);
        if self.state() == TOKEN_LIST && self.token_type() == INSERTED && self.at_list_end() { self.end_token_list(); }
        let mut end = list.len();
        for k in (0..=breaks.len()).rev() {
            let start = if k == 0 { 0 } else { breaks[k - 1].0 };
            let m = self.tb_mark();
            for &t in &list[start..end] { self.tb_push(t); }
            if k == breaks.len() { self.tb_push(CS_TOKEN_FLAG + CD_STEP); }
            let p = self.tb_commit(m);
            if k == breaks.len() { self.begin_token_list(p, INSERTED); }
            else { self.begin_token_list(p, CD_LINE_TEXT); self.delete_token_ref(p); }
            end = start;
        }
        let hv = &mut self.host.hv.native;
        hv.line_queue.clear(); hv.line_queue.extend(breaks.iter().rev().map(|b| b.1));
        hv.breaks = breaks; hv.breaks.clear(); hv.list = list;
    }

    fn native_run_tokens(&mut self, toks: &[i32]) {
        self.host.hv.native.list.clear();
        self.host.hv.native.list.extend_from_slice(toks);
        self.native_run_list();
    }

    fn native_cs_token(&self, k: i32) -> i32 { CS_TOKEN_FLAG + self.v_image.cd.names[k] }

    fn native_start(&mut self) {
        self.v_image.cd.active = true;
        self.align_state += 1;
        self.host.hv.native.end_line = self.line;
        self.line = self.native_first_cell_line();
        self.native_global_counts();
        self.native_open_hbox();
        self.native_zero_glue(SPACE_SKIP_CODE);
        self.native_zero_glue(XSPACE_SKIP_CODE);
        let hv = &mut self.host.hv.native;
        hv.level = self.cur_level; hv.boxes.clear(); hv.next = 0; hv.end_fonts = false; hv.stage = Stage::Fonts;
        let tok = self.native_cs_token(N_SELECTFONT);
        self.native_run_tokens(&[tok]);
        self.cur_cmd = RELAX; self.cur_chr = 256;
    }

    fn native_global_counts(&mut self) {
        self.native_global_add(N_SERIAL, 1);
        self.native_global_add(N_FIG_COUNT, 1);
        self.host.hv.native.matrix_number = self.native_count_read(N_FIG_COUNT).unwrap_or(0);
    }

    fn native_left_behind(&mut self, d: &Diagram, minx: i32, maxx: i32, miny: i32, maxy: i32) {
        self.native_matrix_counts(d);
        let cs = self.find_cs(b"tikzcdmatrixname");
        let n = self.host.hv.native.matrix_number;
        if cs != UNDEFINED_CONTROL_SEQUENCE {
            let m = self.tb_mark();
            self.tb_push(END_MATCH_TOKEN);
            for &c in b"tikz@f@" { self.tb_push(LETTER_TOKEN + c as i32); }
            for c in n.to_string().bytes() { self.tb_push(OTHER_TOKEN + c as i32); }
            let p = self.tb_commit(m);
            self.geq_define(cs, CALL, p);
        }
        self.native_last_next_cell(d);
        const S16K: i32 = 16000 * 65536;
        for (k, v) in [
            (N_PGF_X, 0), (N_PGF_Y, 0), (N_PICMINX, minx), (N_PICMAXX, maxx), (N_PICMINY, miny), (N_PICMAXY, maxy),
            (N_PATHMINX, S16K), (N_PATHMAXX, -S16K), (N_PATHMINY, S16K), (N_PATHMAXY, -S16K), (N_LINEWIDTH, 26214),
        ] { self.native_global_set(k, v); }
    }

    fn native_last_next_cell(&mut self, d: &Diagram) {
        let cs = self.find_cs(b"pgf@matrix@last@nextcell@options");
        if cs == UNDEFINED_CONTROL_SEQUENCE { return; }
        let (mut a, mut b) = match d.last_next_cell() {
            commute::NextCell::None => return,
            commute::NextCell::Plain => (0, 0),
            commute::NextCell::Options(s) => match self.native_span(s) { Some(r) => r, None => return },
        };
        let m = self.tb_mark();
        self.tb_push(END_MATCH_TOKEN);
        if let commute::NextCell::Plain = d.last_next_cell() {
            for t in [OTHER_TOKEN + b'0' as i32, LETTER_TOKEN + b'p' as i32, LETTER_TOKEN + b't' as i32] { self.tb_push(t); }
        } else {
            let tokens = &self.host.hv.native.tokens;
            if b > a + 1 && is_left_brace(tokens[a]) && is_right_brace(tokens[b - 1]) {
                let mut depth = 0;
                let single = tokens[a..b].iter().enumerate().all(|(k, &t)| {
                    if is_left_brace(t) { depth += 1; } else if is_right_brace(t) { depth -= 1; }
                    depth > 0 || (k == b - a - 1 && depth == 0)
                });
                if single { a += 1; b -= 1; }
            }
            for k in a..b { let t = self.host.hv.native.tokens[k]; self.tb_push(t); }
        }
        let p = self.tb_commit(m);
        self.geq_define(cs, CALL, p);
    }

    fn native_matrix_counts(&mut self, d: &Diagram) {
        let rows = d.rows() as i32;
        let last = d.cells().iter().filter(|c| c.row as i32 == rows - 1).count() as i32;
        self.native_global_set(N_MATRIX_ROW, rows);
        self.native_global_set(N_MATRIX_COL, last);
        self.native_global_set(N_MATRIX_NCOLS, d.cols() as i32);
    }

    fn native_count_read(&mut self, k: i32) -> Option<i32> {
        let cs = self.v_image.cd.names[k];
        (cs != 0).then(|| self.native_count_of(cs)).flatten()
    }

    fn native_count_of(&self, cs: i32) -> Option<i32> {
        match self.eq_type(cs) {
            ASSIGN_INT => Some(self.eqtb[self.equiv(cs)].int()),
            REGISTER => { let p = self.equiv(cs); (p < MEM_BOT || p > LO_MEM_STAT_MAX).then(|| self.sa_int(p)) }
            _ => None,
        }
    }

    fn native_global_set(&mut self, k: i32, v: i32) {
        let cs = self.v_image.cd.names[k];
        match self.eq_type(cs) {
            ASSIGN_INT | ASSIGN_DIMEN => { let p = self.equiv(cs); self.geq_word_define(p, v); }
            REGISTER => { let p = self.equiv(cs); self.gsa_w_def(p, v); }
            _ => {}
        }
    }

    fn native_global_add(&mut self, k: i32, by: i32) {
        if let Some(v) = self.native_count_read(k) { self.native_global_set(k, v + by); }
    }

    fn native_step(&mut self) {
        if !self.v_image.ck.at_big_switch || self.expand_depth_count != 0 || self.scanner_status != NORMAL || !self.v_image.cd.active { return; }
        match self.host.hv.native.stage {
            Stage::Idle => {}
            Stage::Fonts | Stage::EndFonts => {
                self.host.hv.native.stage = Stage::FirstBox;
                if self.native_font_parse() { self.native_next_box(); }
            }
            Stage::FirstBox => self.native_next_box(),
            Stage::AfterBox => {
                if !self.native_take_box() { self.native_failed("a cell was not left as it began"); return; }
                self.native_next_box();
            }
            Stage::LastFonts => self.native_close_waiting(),
            Stage::Finish => self.native_finish(),
        }
    }

    fn native_font_parse(&mut self) -> bool {
        let font = self.native_font_params();
        let mut d = self.host.hv.native.d.take().unwrap_or_default();
        let mut ok = true;
        if d.font() != font {
            let bytes = core::mem::take(&mut self.host.hv.native.bytes);
            let n = self.host.hv.native.preset_bytes;
            let r = d.parse_with(&bytes[..n], &bytes[n..], font, &AllowAll, &DocKeys(&*self));
            self.host.hv.native.bytes = bytes;
            self.native_commit_pending_keys();
            ok = r.is_ok();
        }
        self.host.hv.native.d = Some(d);
        if !ok { self.native_failed("the second parse differs"); }
        ok
    }

    fn native_take_box(&mut self) -> bool {
        if self.cur_level != self.host.hv.native.level || self.mode() != -HMODE { return false; }
        let b = self.tail();
        if b == self.head() || self.is_char_node(b) || self.ty(b) != HLIST_NODE { return false; }
        let mut p = self.head();
        while self.link(p) != b { p = self.link(p); }
        self.set_link(p, NULL); self.set_tail(p);
        self.host.hv.native.boxes.push(b);
        true
    }

    fn native_first_cell_line(&mut self) -> i32 {
        let d = self.host.hv.native.d.take().unwrap_or_default();
        let first = (0..d.cells().len()).find_map(|k| d.cell_runs(k).first().copied());
        let line = first.and_then(|s| self.native_span(s)).and_then(|r| self.host.hv.native.lines.get(r.0).copied()).filter(|&l| l != 0);
        self.host.hv.native.d = Some(d);
        line.unwrap_or(self.host.hv.native.end_line)
    }

    fn native_next_box(&mut self) {
        let d = self.host.hv.native.d.take().unwrap_or_default();
        let (ncells, math, mut k) = (d.cells().len(), d.math_mode(), self.host.hv.native.next);
        while k < ncells && !d.cells()[k].has_node { k += 1; }
        if k < ncells {
            self.host.hv.native.next = k + 1;
            let (c, runs) = (d.cells()[k], d.cell_runs(k).to_vec());
            let first = c.node_start().or(runs.first().copied()).and_then(|s| self.native_span(s)).map(|r| r.0);
            self.line = first.and_then(|a| self.host.hv.native.lines.get(a).copied()).filter(|&l| l != 0).unwrap_or(self.host.hv.native.end_line);
            self.native_box_tokens(&[c.font()], &runs, math, false, true, &d);
            self.native_zero_glue(TAB_SKIP_CODE);
            if self.every_cr() != NULL { self.eq_define(EVERY_CR_LOC, ASSIGN_TOKS, NULL); }
            self.host.hv.native.d = Some(d);
            return;
        }
        let (l, end_fonts) = (k - ncells, d.reads_math_fonts_at_end());
        if end_fonts && !self.host.hv.native.end_fonts {
            self.host.hv.native.end_fonts = true; self.host.hv.native.d = Some(d);
            self.line = self.host.hv.native.end_line; self.host.hv.native.stage = Stage::EndFonts;
            let list = [MATH_SHIFT_TOKEN + b'$' as i32, self.native_cs_token(N_RELAX), MATH_SHIFT_TOKEN + b'$' as i32];
            self.native_run_tokens(&list);
            return;
        }
        if l < d.labels().len() {
            self.host.hv.native.next = k + 1; self.line = self.host.hv.native.end_line;
            let spec = d.labels()[l];
            let runs = [spec.text];
            match spec.font {
                LabelFont::Script => self.native_box_tokens(&[], &runs, math, true, false, &d),
                LabelFont::Text => self.native_box_tokens(&[Span::EMPTY], &runs, math, false, false, &d),
                LabelFont::Command(f) => self.native_box_tokens(&[f], &runs, math, false, false, &d),
            }
            self.host.hv.native.d = Some(d);
            return;
        }
        self.host.hv.native.d = Some(d);
        self.line = self.host.hv.native.end_line; self.host.hv.native.stage = Stage::LastFonts;
        let list = [MATH_SHIFT_TOKEN + b'$' as i32, self.native_cs_token(N_RELAX), MATH_SHIFT_TOKEN + b'$' as i32, self.native_cs_token(N_SELECTFONT)];
        self.native_run_tokens(if end_fonts { &list } else { &list[3..] });
    }

    fn native_box_tokens(&mut self, fonts: &[Span], runs: &[Span], math: bool, script: bool, cell: bool, d: &Diagram) {
        let replacement = d.has_ampersand_replacement();
        let mut list = core::mem::take(&mut self.host.hv.native.list); list.clear();
        let prefix = self.host.hv.native.cell_prefix;
        if cell && prefix != 0 { list.push(prefix); }
        list.push(self.native_cs_token(N_BEGINGROUP));
        if script {
            list.extend_from_slice(&[
                self.native_cs_token(N_EVERYMATH), self.native_cs_token(N_EXPANDAFTER), LEFT_BRACE_TOKEN + b'{' as i32,
                self.native_cs_token(N_THE), self.native_cs_token(N_EVERYMATH), self.native_cs_token(N_SCRIPTSTYLE), RIGHT_BRACE_TOKEN + b'}' as i32,
            ]);
        }
        for &f in fonts { let (a, b) = self.native_span(f).unwrap_or((0, 0)); list.extend_from_slice(&self.host.hv.native.tokens[a..b]); }
        if math { list.push(MATH_SHIFT_TOKEN + b'$' as i32); }
        list.extend_from_slice(&[LEFT_BRACE_TOKEN + b'{' as i32, self.native_cs_token(N_AFTERGROUP), self.native_cs_token(N_UNSKIP), self.native_cs_token(N_IGNORESPACES)]);
        let relax = self.native_cs_token(N_RELAX);
        let mut breaks = core::mem::take(&mut self.host.hv.native.breaks); breaks.clear();
        let mut at_line = self.line;
        for (n, &s) in runs.iter().enumerate() {
            if n > 0 { list.push(CS_TOKEN_FLAG + CD_RUNS); }
            let (a, b) = self.native_span(s).unwrap_or((0, 0));
            for k in a..b {
                let t = self.host.hv.native.tokens[k];
                if cell {
                    let l = self.host.hv.native.lines.get(k).copied().unwrap_or(0);
                    if l != 0 && l != at_line { breaks.push((list.len(), l)); at_line = l; }
                }
                if t >> 8 == TAB_MARK && t < CS_TOKEN_FLAG && !replacement { list.extend_from_slice(&[t, relax]); }
                list.push(t);
            }
        }
        list.push(RIGHT_BRACE_TOKEN + b'}' as i32);
        if math { list.push(MATH_SHIFT_TOKEN + b'$' as i32); }
        list.extend_from_slice(&[self.native_cs_token(N_ENDGROUP), RIGHT_BRACE_TOKEN + b'}' as i32]);
        self.host.hv.native.list = list; self.host.hv.native.breaks = breaks;
        self.native_open_hbox(); self.align_state += 1;
        self.host.hv.native.stage = Stage::AfterBox;
        self.native_run_list();
    }

    fn native_close_waiting(&mut self) {
        self.unsave(); self.save_ptr -= 3;
        self.flush_node_list(self.link(self.head()));
        self.pop_nest();
        self.line = self.host.hv.native.end_line;
        self.host.hv.native.stage = Stage::Finish;
        if self.session_library_only() { self.native_run_tokens(&[]); }
        else { let e = self.native_cs_token(N_LEAVEVMODE); self.native_run_tokens(&[e]); }
    }

    #[cold]
    pub fn native_restart(&mut self, why: &'static str) {
        if self.host.world.done_once { return; }
        let Some(again) = self.host.hv.native.restart.take() else { return };
        self.checkpoint_say(&format!("the job runs again with the native path off: {why}"));
        self.host.checkpoint.join();
        self.host.world.restore_kept_outputs();
        again(self.host.world.term_written, why);
    }

    pub(crate) fn native_held(&mut self) -> Option<Vec<u8>> {
        let hv = &mut self.host.hv.native;
        if hv.held_changes == hv.held_written { return None; }
        hv.held_written = hv.held_changes;
        let mut out = Vec::with_capacity(1 << 12);
        let mut put = |x: i32| out.extend_from_slice(&x.to_le_bytes());
        put(hv.math_stock.0); put(hv.math_stock.1); put(hv.flat_gen as i32); put(hv.flat.len() as i32);
        for &(cs, ptr) in &hv.flat { put(cs); put(ptr); }
        put(hv.held_macros.len() as i32);
        for (&cs, e) in &hv.held_macros { put(cs); put(e.ptr); }
        for (k, page) in hv.memo.pages.iter().enumerate() {
            let Some(page) = page else { continue };
            for (j, m) in page.iter().enumerate() {
                if m.ptr != 0 || m.closure_ptr != 0 { put((k << 8 | j) as i32); put(m.ptr); put(m.closure_ptr); }
            }
        }
        Some(out)
    }

    pub(crate) fn native_held_restore(&mut self, mut rest: &[u8]) -> bool {
        let top = self.toks_top;
        let is_list = |p: i32| p == 0 || (p >= NULL_LIST && p < top);
        let is_cs = |cs: i32| (0..EQTB_CAP as i32).contains(&cs);
        let next = |s: &mut &[u8]| -> Option<i32> {
            let (c, tail) = s.split_at_checked(4)?; *s = tail;
            Some(i32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        };
        let (Some(every), Some(body), Some(generation), Some(n)) = (next(&mut rest), next(&mut rest), next(&mut rest), next(&mut rest)) else { return false };
        if !is_list(every) || !is_list(body) || n < 0 { return false; }
        let hv = &mut self.host.hv.native;
        hv.math_stock = (every, body); hv.flat_gen = generation as u32; hv.closure_has_list = n > 0;
        hv.flat = Vec::with_capacity(n as usize);
        for _ in 0..n as usize {
            let (Some(cs), Some(ptr)) = (next(&mut rest), next(&mut rest)) else { return false };
            if !is_cs(cs) { return false; }
            hv.flat.push((cs, ptr)); hv.memo.at(cs).closure_stamp = generation as u32;
        }
        let Some(hm) = next(&mut rest) else { return false };
        if hm < 0 { return false; }
        hv.held_macros.clear();
        for _ in 0..hm as usize {
            let (Some(cs), Some(ptr)) = (next(&mut rest), next(&mut rest)) else { return false };
            if !is_cs(cs) || !is_list(ptr) { return false; }
            hv.held_macros.insert(cs, HeldEntry { ptr, flags: 0 });
        }
        if rest.len() % 12 != 0 { return false; }
        while !rest.is_empty() {
            let (Some(cs), Some(ptr), Some(closure_ptr)) = (next(&mut rest), next(&mut rest), next(&mut rest)) else { return false };
            if !is_cs(cs) || !is_list(ptr) || !is_list(closure_ptr) { return false; }
            let m = hv.memo.at(cs);
            m.ptr = ptr; m.closure_ptr = closure_ptr; m.walk_lost = ptr != 0; m.closure_lost = closure_ptr != 0;
        }
        true
    }

    #[cold] pub fn native_on_error(&mut self) { if self.v_image.cd.active { self.native_restart("an error in a cell"); } }
    #[cold] pub fn native_on_diagnostic(&mut self) { if self.native_tracing_on() { self.native_restart("tracing in a cell"); } }
    #[cold] pub fn native_on_show(&mut self) { self.native_restart("the inside of a box is shown"); }

    #[cold]
    pub fn native_on_errmessage(&mut self, s: i32) {
        if self.str_pool.range(self.str_start[s], self.str_start[s + 1]).windows(14).any(|w| w == b"No shape named") {
            self.native_restart("a picture asks for a node that may be of a diagram of this path");
        }
    }

    #[cold]
    pub fn native_report_restart(&mut self) {
        if let Some(why) = self.host.hv.native.restarted.take() {
            if self.v_image.cd.report { self.native_report(b"[[commute restart]] ", why.as_bytes()); }
        }
    }

    #[cold]
    pub fn native_line_ended(&mut self) {
        if let Some(l) = self.host.hv.native.line_queue.pop() { self.line = l; }
    }

    fn native_failed(&mut self, why: &'static str) {
        self.native_restart(why);
        self.native_report(b"[[commute failure]] ", why.as_bytes());
        self.v_image.cd.active = false;
        self.host.hv.native.stage = Stage::Idle;
    }

    fn native_color_model(&self) -> Option<Vec<u8>> {
        let m = self.find_cs(b"XC@tgt@mod");
        if m == UNDEFINED_CONTROL_SEQUENCE || self.eq_type(m) != CALL { return None; }
        let mut p = self.equiv(m) + 1;
        if self.toks[p] >> 8 != MATCH || self.toks[p + 1] != END_MATCH_TOKEN { return None; }
        p += 2;
        if self.toks[p] >> 8 == OUT_PARAM && self.toks[p + 1] == 0 { return Some(Vec::new()); }
        let mut name = Vec::with_capacity(4);
        while self.toks[p] != 0 {
            if self.toks[p] >= CS_TOKEN_FLAG { return None; }
            name.push((self.toks[p] & 255) as u8); p += 1;
        }
        Some(name)
    }

    fn native_value_is(&self, name: &[u8], text: &[u8]) -> bool {
        let Some(mut p) = self.native_plain_body(self.find_cs(name)) else { return false };
        for &c in text {
            if self.toks[p] >= CS_TOKEN_FLAG || self.toks[p] & 255 != c as i32 { return false; }
            p += 1;
        }
        self.toks[p] == 0
    }

    fn native_named_color(&self, name: &[u8]) -> Option<Color> { self.native_named_spec(name).filter(|s| s.1).map(|s| s.0) }

    fn native_named_spec(&self, name: &[u8]) -> Option<(Color, bool)> {
        let mut buf = [0u8; 256];
        self.native_xcolor_parts(self.find_cs(native_key_name(&mut buf, b"\\color@", name, b"")?))
    }

    fn native_xcolor_parts(&self, cs: i32) -> Option<(Color, bool)> {
        let mut p = self.native_plain_body(cs)?;
        if self.toks[p] != CS_TOKEN_FLAG + self.find_cs(b"xcolor@") { return None; }
        p += 1;
        for _ in 0..2 {
            if !is_left_brace(self.toks[p]) || !is_right_brace(self.toks[p + 1]) { break; }
            p += 2;
        }
        if !is_left_brace(self.toks[p]) { return None; }
        p += 1;
        let mut s = Vec::with_capacity(48);
        while self.toks[p] != 0 && !is_right_brace(self.toks[p]) {
            if self.toks[p] >= CS_TOKEN_FLAG { return None; }
            s.push((self.toks[p] & 255) as u8); p += 1;
        }
        if !is_right_brace(self.toks[p]) || !is_left_brace(self.toks[p + 1]) { return None; }
        p += 2;
        let (mut model, mut n) = ([0u8; 4], 0);
        while self.toks[p] != 0 && !is_right_brace(self.toks[p]) {
            if self.toks[p] >= CS_TOKEN_FLAG || n == model.len() { return None; }
            model[n] = (self.toks[p] & 255) as u8; n += 1; p += 1;
        }
        let pgf = matches!(&model[..n], b"rgb" | b"cmy" | b"cmyk" | b"gray");
        native_color_of_operators(&s).map(|c| (c, pgf))
    }

    fn native_ambient_color(&self) -> Option<Color> {
        let cs = self.v_image.cd.names[N_CURRENT_COLOR];
        if cs == 0 { return Some(Color::Gray(0.0)); }
        let mut p = self.native_plain_body(cs)?;
        let mut s = Vec::new();
        while self.toks[p] != 0 {
            if self.toks[p] >= CS_TOKEN_FLAG { return None; }
            s.push((self.toks[p] & 255) as u8); p += 1;
        }
        native_color_of_operators(&s)
    }

    fn native_finish(&mut self) {
        let mut d = self.host.hv.native.d.take().unwrap_or_default();
        let boxes = core::mem::take(&mut self.host.hv.native.boxes);
        let mut cell_dims = core::mem::take(&mut self.host.hv.native.cell_dims); cell_dims.clear();
        let mut label_dims = core::mem::take(&mut self.host.hv.native.label_dims); label_dims.clear();
        let dim = |t: &Tex, b: i32| BoxDim { w: f64::from(t.width(b)) / 65536.0, h: f64::from(t.height(b)) / 65536.0, d: f64::from(t.depth(b)) / 65536.0 };
        let (mut at, mut boxes_of_cells) = (0, Vec::with_capacity(d.cells().len()));
        for c in d.cells() {
            if c.has_node { cell_dims.push(dim(self, boxes[at])); boxes_of_cells.push(boxes[at]); at += 1; }
            else { cell_dims.push(BoxDim::default()); boxes_of_cells.push(NULL); }
        }
        let boxes_of_labels: Vec<i32> = boxes[at..].to_vec();
        for &b in &boxes_of_labels { label_dims.push(dim(self, b)); }
        let ambient = self.native_ambient_color().unwrap_or(Color::Gray(0.0));
        let layout = d.layout(&cell_dims, &label_dims).map(|l| *l);
        self.v_image.cd.active = false; self.v_image.cd.pending_end = true;
        self.host.hv.native.stage = Stage::Idle; self.align_state -= 1;
        match layout {
            Err(u) => {
                self.native_failed(u.reason);
                for &b in &boxes { self.flush_node_list(b); }
                self.cur_box = self.new_null_box();
                self.box_end(0);
            }
            Ok(l) => {
                const FAR: f64 = 4000.0;
                if l.maxx - l.minx > FAR || l.maxy - l.miny > FAR { self.native_restart("a diagram of over 4000pt"); }
                if d.has_arrow_to_itself() && !self.session_library_only() { self.native_restart("real PGF warns of an arrow from a node to itself"); }
                if self.session_on() { self.session_svg(&d, ambient, &boxes_of_cells, &boxes_of_labels); }
                if self.session_library_only() { self.session_page_resources(&d); }
                let mut scratch = core::mem::take(&mut self.host.hv.native.ops);
                let mut sink = Sink::new(&mut *self, &boxes_of_cells, &boxes_of_labels);
                pdf::emit(&d, ambient, &mut scratch, &mut sink);
                let (first, seg) = (sink.first, sink.seg);
                self.host.hv.native.ops = scratch;
                let hss = self.new_glue(SS_GLUE); self.set_link(seg, hss);
                let inner = self.new_null_box(); self.set_list_ptr(inner, first);
                let sp = |v: f64| (v * 65536.0).round() as i32;
                self.native_left_behind(&d, sp(l.minx), sp(l.maxx), sp(l.miny), sp(l.maxy));
                self.v_image.cd.ran = true;
                self.set_shift_amount(inner, sp(l.miny));
                let spec = self.new_spec(ZERO_GLUE); self.set_width(spec, sp(-l.minx));
                let k = self.new_glue(spec); self.set_link(k, inner);
                let outer = self.new_null_box();
                self.set_list_ptr(outer, k);
                self.set_width(outer, sp(l.maxx) - sp(l.minx));
                self.set_height(outer, sp(l.maxy) - sp(l.miny));
                self.set_depth(outer, 0);
                if self.session_library_only() { self.set_box_reg(self.v_image.cd.session_box, outer); }
                else { self.cur_box = outer; self.box_end(sp(l.base) - sp(l.miny)); }
            }
        }
        self.cur_cmd = RELAX; self.cur_chr = 256;
        let hv = &mut self.host.hv.native;
        hv.boxes = boxes; hv.cell_dims = cell_dims; hv.label_dims = label_dims; hv.d = Some(d);
    }
}

pub(crate) fn native_color_of_operators(s: &[u8]) -> Option<Color> {
    let w: Vec<&str> = core::str::from_utf8(s).ok()?.split_ascii_whitespace().collect();
    let num = |x: &str| x.parse::<f64>().ok();
    match w.as_slice() {
        [g, "g", ..] => Some(Color::Gray(num(g)?)),
        [r, g, b, "rg", ..] => Some(Color::Rgb(num(r)?, num(g)?, num(b)?)),
        [c, m, y, k, "k", ..] => Some(Color::Cmyk(num(c)?, num(m)?, num(y)?, num(k)?)),
        _ => None,
    }
}

struct DocKeys<'a>(&'a Tex);

fn native_key_name<'b>(buf: &'b mut [u8; 256], dir: &[u8], key: &[u8], tail: &[u8]) -> Option<&'b [u8]> {
    let n = dir.len() + key.len() + tail.len();
    if n > buf.len() { return None; }
    buf[..dir.len()].copy_from_slice(dir);
    buf[dir.len()..dir.len() + key.len()].copy_from_slice(key);
    buf[dir.len() + key.len()..n].copy_from_slice(tail);
    Some(&buf[..n])
}

const KEY_DIRS: [(&[u8], UserKey); 2] = [(b"pgfk@/tikz/commutative diagrams/", UserKey::Cd), (b"pgfk@/tikz/", UserKey::Tikz)];

impl UserKeys for DocKeys<'_> {
    fn user_key(&self, name: &[u8], out: &mut Vec<u8>) -> UserKey {
        let (t, mut buf) = (self.0, [0u8; 256]);
        let direction = !name.is_empty() && name.iter().all(|c| matches!(c, b'r' | b'd' | b'l' | b'u'));
        for &(dir, kind) in &KEY_DIRS[..if direction { 1 } else { 2 }] {
            let Some(full) = native_key_name(&mut buf, dir, name, b"/.@cmd") else { return UserKey::Standard };
            let cs = t.find_cs(full);
            if !t.native_is_macro(cs) { continue; }
            let ptr = t.equiv(cs);
            let is_stock = if let Some(f) = t.native_held_flag(cs, ptr, HELD_STOCK_CHECKED) {
                (f & HELD_STOCK_YES) != 0
            } else {
                let mut pending = t.host.hv.native.pending_macros.borrow_mut();
                if let Some(&(_, _, f)) = pending.iter().rev().find(|x| x.0 == cs && x.1 == ptr && (x.2 & HELD_STOCK_CHECKED) != 0) {
                    (f & HELD_STOCK_YES) != 0
                } else {
                    let ok = t.nt_stock_key(t.native_macro_hash(cs, ptr));
                    pending.push((cs, ptr, HELD_STOCK_CHECKED | if ok { HELD_STOCK_YES } else { 0 }));
                    ok
                }
            };
            if is_stock { return UserKey::Standard; }
            if name == b"settings" && !(t.native_value_is(b"pgfk@/tikz/quiver/pos", b"0.35") && t.native_value_is(b"pgfk@/tikz/quiver/height", b"0")) {
                out.extend_from_slice(b"\\relax"); return kind;
            }
            let pgfeov = t.find_cs(b"pgfeov");
            if t.toks[ptr + 1] >> 8 == MATCH && t.toks[ptr + 2] == CS_TOKEN_FLAG + pgfeov && t.toks[ptr + 3] == END_MATCH_TOKEN {
                t.native_style_text(ptr + 4, out);
            } else { out.extend_from_slice(b"\\relax"); }
            return kind;
        }
        UserKey::Standard
    }

    fn default_value(&self, name: &[u8], out: &mut Vec<u8>) -> bool {
        let (t, mut buf) = (self.0, [0u8; 256]);
        for (dir, _) in KEY_DIRS {
            let Some(full) = native_key_name(&mut buf, dir, name, b"/.@def") else { return false };
            let cs = t.find_cs(full);
            if cs == UNDEFINED_CONTROL_SEQUENCE { continue; }
            let Some(p) = t.native_plain_body(cs) else { return false };
            t.native_style_text(p, out);
            return true;
        }
        false
    }

    fn color(&self, name: &[u8]) -> Option<Color> {
        let c = self.0.native_named_color(name)?;
        color_matches_model(&self.0.native_color_model()?, c).then_some(c)
    }

    fn color_pgf_cannot_set(&self, name: &[u8]) -> bool { self.0.native_named_spec(name).is_some_and(|s| !s.1) }

    fn base_colors(&self) -> bool {
        let t = self.0;
        if let Some((ref entries, res)) = t.host.hv.native.base_colors_cache {
            let &(m_cs, m_ptr) = &entries[0];
            if t.eq_type(m_cs) == CALL && t.equiv(m_cs) == m_ptr
                && entries[1..].iter().all(|&(cs, ptr)| is_macro_cmd(t.native_cmd(cs)) && t.equiv(cs) == ptr)
            { return res; }
        }
        let res = t.native_color_model().is_some_and(|m| m.is_empty()) && commute::base_colors().all(|(name, c)| t.native_named_color(name) == Some(c));
        let m_cs = t.find_cs(b"XC@tgt@mod");
        if m_cs != UNDEFINED_CONTROL_SEQUENCE && t.eq_type(m_cs) == CALL && t.find_cs(b"xcolor@") != UNDEFINED_CONTROL_SEQUENCE {
            let (mut entries, mut buf, mut all_macros) = (Vec::with_capacity(24), [0u8; 256], true);
            entries.push((m_cs, t.equiv(m_cs)));
            for (name, _) in commute::base_colors() {
                let Some(full) = native_key_name(&mut buf, b"\\color@", name, b"") else { all_macros = false; break; };
                let cs = t.find_cs(full);
                if !t.native_is_macro(cs) { all_macros = false; break; }
                entries.push((cs, t.equiv(cs)));
            }
            if all_macros { *t.host.hv.native.pending_base_colors.borrow_mut() = Some((entries, res)); }
        }
        res
    }
}

struct Sink<'a> { t: &'a mut Tex, first: i32, seg: i32, tail: i32, cells: &'a [i32], labels: &'a [i32], box_color: i32 }

impl<'a> Sink<'a> {
    fn new(t: &'a mut Tex, cells: &'a [i32], labels: &'a [i32]) -> Sink<'a> {
        let mut s = Sink { t, first: NULL, seg: NULL, tail: NULL, cells, labels, box_color: NULL };
        s.segment(0, 0);
        s
    }

    fn segment(&mut self, x: i32, y: i32) {
        let b = self.t.new_null_box();
        self.t.set_shift_amount(b, -y);
        if self.seg == NULL { self.first = b; } else { self.t.set_link(self.seg, b); }
        self.seg = b; self.tail = NULL;
        if x != 0 { let k = self.t.new_kern(x); self.push(k); }
    }

    fn literal_tokens(&mut self, ops: &[u8]) -> i32 {
        let t = &mut *self.t;
        let (m, n) = (t.tb_mark(), ops.len() as i32);
        if m + n <= t.tb_limit {
            for (d, &c) in t.tb.range_mut(m, m + n).iter_mut().zip(ops) {
                *d = if c == b' ' { SPACE_TOKEN } else { OTHER_TOKEN + c as i32 };
            }
            t.tb_ptr = m + n;
        } else {
            for &c in ops { t.tb_push(if c == b' ' { SPACE_TOKEN } else { OTHER_TOKEN + c as i32 }); }
        }
        t.tb_commit(m)
    }

    fn stack_node(&mut self, cmd: i32, data: i32) -> i32 {
        let t = &mut *self.t;
        let n = t.get_node(if cmd == COLORSTACK_POP { PDF_COLORSTACK_GETTER_NODE_SIZE } else { PDF_COLORSTACK_SETTER_NODE_SIZE });
        t.set_ty(n, WHATSIT_NODE); t.set_subtype(n, PDF_COLORSTACK_NODE); t.set_link(n, NULL);
        let stack = t.host.hv.native.color_stack;
        t.set_pdf_colorstack_stack(n, stack); t.set_pdf_colorstack_cmd(n, cmd);
        if cmd != COLORSTACK_POP { t.set_pdf_colorstack_data(n, data); }
        n
    }

    fn push(&mut self, n: i32) {
        if self.tail == NULL { self.t.set_list_ptr(self.seg, n); } else { self.t.set_link(self.tail, n); }
        self.tail = n;
    }
}

impl PdfSink for Sink<'_> {
    fn bp_rule(&self) -> commute::BpRule { self.t.nt_bp_rule() }

    fn literal(&mut self, ops: &[u8]) {
        let ops = ops.strip_suffix(b"\n").unwrap_or(ops);
        if ops.is_empty() { return; }
        let p = self.literal_tokens(ops);
        let t = &mut *self.t;
        let n = t.get_node(WRITE_NODE_SIZE);
        t.set_ty(n, WHATSIT_NODE); t.set_subtype(n, PDF_LITERAL_NODE);
        t.set_pdf_literal_mode(n, SET_ORIGIN); t.set_pdf_literal_data(n, p); t.set_link(n, NULL);
        self.push(n);
    }

    fn place_box(&mut self, which: BoxRef) {
        let b = match which { BoxRef::Cell(i) => self.cells[i as usize], BoxRef::Label(i) => self.labels[i as usize] };
        if b == NULL { return; }
        let w = self.t.width(b);
        self.t.set_shift_amount(b, 0);
        if self.box_color != NULL {
            let (push, pop) = (self.stack_node(COLORSTACK_PUSH, self.box_color), self.stack_node(COLORSTACK_POP, NULL));
            self.box_color = NULL;
            let first = self.t.list_ptr(b);
            self.t.set_list_ptr(b, push); self.t.set_link(push, first);
            let mut last = push;
            while self.t.link(last) != NULL { last = self.t.link(last); }
            self.t.set_link(last, pop);
        }
        self.t.set_link(b, NULL); self.push(b);
        let k = self.t.new_kern(-w); self.push(k);
    }

    fn color_push(&mut self, ops: &[u8]) { let p = self.literal_tokens(ops); let n = self.stack_node(COLORSTACK_PUSH, p); self.push(n); }
    fn color_pop(&mut self) { let n = self.stack_node(COLORSTACK_POP, NULL); self.push(n); }
    fn box_color(&mut self, ops: &[u8]) { self.box_color = self.literal_tokens(ops); }
    fn tex_positions(&self) -> bool { true }
    fn layers(&self) -> (u32, u32) { self.t.host.hv.native.layers }
    fn position(&mut self, x: i64, y: i64) { self.segment(x as i32, y as i32); }
}
