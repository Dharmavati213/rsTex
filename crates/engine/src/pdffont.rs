//! §703-726 Part 32e: font processing, map files (`MapBase` cache), font descriptors/encodings/dictionaries,
//! Type1/TTF/OTF/T3 wrappers, ToUnicode, HZ font expansion, letter-spacing, and VF packet execution.
#![forbid(unsafe_code)]
#![deny(unreachable_patterns, unused_variables)]
#![allow(non_snake_case, unused_mut, unused_imports)]

use crate::access::*;
use crate::consts::*;
use crate::host::*;
use crate::platform;
use crate::raw::*;
use crate::state::*;

mod writet3;

use rstex_fontfile as ff;
use rstex_fontfile::{
    CodeSet, FmEntry, FmMode, FontDims, FontError, GlyphNames, GlyphSet, GlyphUnicodeMap, MapType, SealedGlyphMap, T1Carry,
    TtfCmapCache,
};

type Arena = A<u64, ARENA_CAP>;

const FM_DUMMY: i32 = -1;
const NONTFM: &[u8] = b"<nontfm>";
const LINK_TFM: i32 = 1;
const LINK_PS: i32 = 2;
const NON_EXISTENT_PATH: &[u8] = b"///...";
const PRINTF_MAX: usize = 1023;
const SMALL_BUF_SIZE: usize = 256;
const SUBFONT_C: &[u8] = b"../../../texk/web2c/pdftexdir/subfont.c";
const PACKET_STACK_CAP: usize = 16;
const T1_AHEAD_THREADS: usize = 6;

crate::pod_struct! {
    pub struct Span { pub off: i32, pub len: i32 }
}

const NO_SPAN: Span = Span { off: 0, len: -1 };
const FM_REC_ZERO: FmRec = FmRec {
    tfm_name: NO_SPAN, ps_name: NO_SPAN, ff_name: NO_SPAN, encname: NO_SPAN,
    slant: 0, extend: 0, fd_flags: 0, ty: 0, pid: 0, eid: 0, links: 0, subfont: 0, in_use: 0, _pad: 0,
};

crate::pod_struct! {
    pub struct FmRec {
        pub tfm_name: Span,
        pub ps_name: Span,
        pub ff_name: Span,
        pub encname: Span,
        pub slant: i64,
        pub extend: i64,
        pub fd_flags: i32,
        pub ty: i32,
        pub pid: i32,
        pub eid: i32,
        pub links: i32,
        pub subfont: i32,
        pub in_use: i32,
        pub _pad: i32,
    }
}

impl FmRec {
    #[inline] fn is_subsetted(&self) -> bool { self.ty & ff::F_SUBSETTED as i32 != 0 }
    #[inline] fn is_std_t1font(&self) -> bool { self.ty & ff::F_STDT1FONT as i32 != 0 }
    #[inline] fn is_subfont(&self) -> bool { self.ty & ff::F_SUBFONT as i32 != 0 }
    #[inline] fn is_type1(&self) -> bool { self.ty & ff::F_TYPE1 as i32 != 0 }
    #[inline] fn is_truetype(&self) -> bool { self.ty & ff::F_TRUETYPE as i32 != 0 }
    #[inline] fn is_opentype(&self) -> bool { self.ty & ff::F_OTF as i32 != 0 }
    #[inline] fn is_pk(&self) -> bool { self.ty & ff::F_PK as i32 != 0 }
    #[inline] fn is_reencoded(&self) -> bool { self.encname.len >= 0 }
    #[inline] fn is_fontfile(&self) -> bool { self.ff_name.len >= 0 }
    #[inline] fn is_builtin(&self) -> bool { !self.is_fontfile() }
}

crate::pod_struct! { pub struct FfRec { pub ff_name: Span, pub ff_path: Span } }
crate::pod_struct! { pub struct SfdRec { pub name: Span, pub first: i32, pub n: i32 } }
crate::pod_struct! { pub struct SfRec { pub infix: Span, pub charcodes: [i64; 256] } }
crate::pod_struct! {
    pub struct FeRec { pub name: Span, pub names: Span, pub fe_objnum: i32, pub tx: [u8; 32], pub space_at_32: bool, pub _pad: [u8; 3] }
}
crate::pod_struct! {
    pub struct FdRec {
        pub fm: i32, pub fd_objnum: i32, pub fn_objnum: i32, pub stem_v: i32,
        pub stem_v_set: bool, pub all_glyphs: bool, pub in_tree: bool, pub _pad: u8,
    }
}
crate::pod_struct! { pub struct GlItem { pub fd: i32, pub name: Span } }
crate::pod_struct! { pub struct VfEnt { pub first: i32, pub n: i32 } }

crate::pod_struct! {
    /// POD state private to this module.
    pub struct Vars {
        pub trees: bool,
        pub mitem_has_line: bool,
        pub mitem_line: A<u8, 32>,
        pub mitem_line_len: i32,
        pub pool: PodVec<u8>,
        pub fm_tab: PodVec<FmRec>,
        pub tfm_hash: PodVec<i32>,
        pub tfm_hash_used: i32,
        pub ps_hash: PodVec<i32>,
        pub ps_hash_used: i32,
        pub ff_tab: PodVec<FfRec>,
        pub sfd_tab: PodVec<SfdRec>,
        pub sf_tab: PodVec<SfRec>,
        pub fe_tab: PodVec<FeRec>,
        pub fd_tab: PodVec<FdRec>,
        pub gl_items: PodVec<GlItem>,
        pub vf_tab: PodVec<VfEnt>,
        pub vf_pack: PodVec<Span>,
        pub packet_data_ptr: i32,
        pub packet_stack_ptr: i32,
        pub packet_stack: A<[i32; 2], PACKET_STACK_CAP>,
        pub gtu_log: PodVec<u8>,
        pub gtu_sealed: PodVec<u8>,
        pub gtu_sealed_upto: i32,
        pub gtu_sealed_hash: [u64; 2],
        pub non_existent_path: i32,
        pub make_tex_discard_errors: bool,
        pub base_on: bool,
        pub base_path: Span,
        pub base_stamp: A<u64, 5>,
        pub base_taken: PodVec<u8>,
    }
}

struct MapBase {
    file: rstex_kpse::CachedFile,
    fm_count: i32,
    tfm_cap: i32,
    ps_cap: i32,
    at_tfm: usize,
    at_ps: usize,
    at_pool: usize,
}

const FM_REC_SIZE: usize = core::mem::size_of::<FmRec>();
const MAP_BASE_FRONT: usize = 5 * 8 + 4 * 4;

impl MapBase {
    fn new(file: rstex_kpse::CachedFile) -> Option<MapBase> {
        let f = file.front();
        if f.len() != MAP_BASE_FRONT { return None; }
        let n = |i: usize| i32::from_le_bytes(f[40 + i * 4..44 + i * 4].try_into().unwrap());
        let (fm_count, tfm_cap, ps_cap) = (n(0), n(1), n(2));
        let at_tfm = fm_count as usize * FM_REC_SIZE;
        let at_ps = at_tfm + tfm_cap as usize * 4;
        let at_pool = at_ps + ps_cap as usize * 4;
        Some(MapBase { fm_count, tfm_cap, ps_cap, at_tfm, at_ps, at_pool, file })
    }

    fn stamp(&self) -> rstex_kpse::Stamp {
        let f = self.file.front();
        core::array::from_fn(|i| u64::from_le_bytes(f[i * 8..i * 8 + 8].try_into().unwrap()))
    }

    fn rec(&self, i: i32) -> Result<FmRec, rstex_kpse::Corrupt> {
        let b = self.file.body(i as usize * FM_REC_SIZE, FM_REC_SIZE)?;
        let mut r = FM_REC_ZERO;
        pod_bytes_mut(&mut r).copy_from_slice(b);
        Ok(r)
    }

    fn span(&self, s: Span) -> Result<&[u8], rstex_kpse::Corrupt> {
        self.file.body(self.at_pool + s.off as usize, s.len.max(0) as usize)
    }

    fn slot(&self, at: usize, i: i32) -> Result<i32, rstex_kpse::Corrupt> {
        let b = self.file.body(at + i as usize * 4, 4)?;
        Ok(i32::from_le_bytes(b.try_into().map_err(|_| rstex_kpse::Corrupt)?))
    }

    fn probe(&self, at: usize, cap: i32, name: &[u8], pred: impl Fn(&MapBase, &FmRec) -> Result<bool, rstex_kpse::Corrupt>) -> Result<i32, rstex_kpse::Corrupt> {
        if cap == 0 { return Ok(-1); }
        let mask = cap - 1;
        let mut i = name_hash(name) as i32 & mask;
        loop {
            let e = self.slot(at, i)?;
            if e <= 0 { return Ok(-1); }
            let r = self.rec(e - 1)?;
            if pred(self, &r)? { return Ok(e - 1); }
            i = (i + 1) & mask;
        }
    }

    fn find_tfm(&self, name: &[u8]) -> Result<i32, rstex_kpse::Corrupt> {
        self.probe(self.at_tfm, self.tfm_cap, name, |b, r| Ok(b.span(r.tfm_name)? == name))
    }

    fn find_ps(&self, name: &[u8], slant: i64, extend: i64) -> Result<i32, rstex_kpse::Corrupt> {
        self.probe(self.at_ps, self.ps_cap, name, |b, r| Ok(r.slant == slant && r.extend == extend && b.span(r.ps_name)? == name))
    }
}

fn map_base_key(path: &[u8]) -> u64 {
    rstex_kpse::hash64(&[&crate::image::FMT_CHECKSUM.to_le_bytes()[..], b"map", path].concat())
}

fn map_base_name(key: u64) -> String { format!("map-{key:016x}") }

pub(crate) struct OutlineSource {
    pub path: Vec<u8>,
    pub file: std::rc::Rc<Vec<u8>>,
    pub names: Option<GlyphNames>,
    pub slant: i64,
    pub extend: i64,
}

#[derive(Default)]
struct Fd {
    fontname: Vec<u8>,
    subset_tag: Option<[u8; 6]>,
    ff_found: bool,
    ff_objnum: i32,
    write_ttf_glyph_names: bool,
    font_dim: FontDims,
    fe: Option<i32>,
    builtin_glyph_names: Option<GlyphNames>,
    tx_tree: Option<CodeSet>,
    gl_tree: GlyphSet,
}

struct Fo {
    fo_objnum: i32, tex_font: i32, fm: i32, fd: i32, fe: Option<i32>,
    cw_objnum: i32, first_char: i32, last_char: i32, tounicode_objnum: i32,
}

#[derive(Default)]
pub struct HVars {
    cur_file_name: Option<Vec<u8>>,
    fb: Vec<u8>,
    used_tags: Vec<[u8; 6]>,
    t1_carry: T1Carry,
    cmaps: TtfCmapCache,
    gtu: GlyphUnicodeMap,
    gtu_applied: i32,
    fos: Vec<Fo>,
    fds: Vec<Fd>,
    gl_applied: i32,
    map_base: Option<MapBase>,
    map_unclean: bool,
    map_quiet: bool,
    t1_ahead: Option<std::sync::Arc<T1Ahead>>,
    fe_glyph_names: Vec<Option<(Span, std::sync::Arc<GlyphNames>)>>,
}

struct T1Ahead {
    jobs: Vec<T1Job>,
    next: std::sync::atomic::AtomicUsize,
    done: std::sync::Condvar,
}

struct T1Job {
    fd: i32, path: Vec<u8>, subsetted: bool, all_glyphs: bool, slant: i64, extend: i64,
    fontname: Vec<u8>, tx: Option<CodeSet>, dims: FontDims, gl: GlyphSet,
    state: std::sync::Mutex<T1JobState>,
}

enum T1JobState { Waiting, Running, Done(Box<T1Done>), Taken }

struct T1Done { data: Vec<u8>, dims: FontDims, gl: GlyphSet, out: Vec<u8>, result: Result<ff::T1Output, FontError> }

impl T1Ahead {
    fn run(&self, k: usize) {
        let job = &self.jobs[k];
        {
            let mut s = job.state.lock().unwrap_or_else(|e| e.into_inner());
            if !matches!(*s, T1JobState::Waiting) { return; }
            *s = T1JobState::Running;
        }
        let done = World::read_ahead(&job.path).map(|data| {
            let (mut dims, mut gl, mut out) = (job.dims, job.gl.clone(), Vec::with_capacity(data.len()));
            let inp = ff::T1Input {
                font: &data, subsetted: job.subsetted, all_glyphs: job.all_glyphs, slant: job.slant, extend: job.extend,
                fontname: &job.fontname, tx_codes: job.tx.as_ref(), used_tags: &[], decrypt: crate::raw::eexec_decrypt,
            };
            let result = ff::write_t1(&inp, &mut dims, &mut gl, &mut T1Carry::default(), &mut out);
            Box::new(T1Done { data, dims, gl, out, result })
        });
        *job.state.lock().unwrap_or_else(|e| e.into_inner()) = done.map_or(T1JobState::Taken, T1JobState::Done);
        self.done.notify_all();
    }

    fn work(&self) {
        loop {
            let k = self.next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if k >= self.jobs.len() { return; }
            self.run(k);
        }
    }

    fn take(&self, fd: i32) -> Option<(&T1Job, Box<T1Done>)> {
        let k = self.jobs.iter().position(|j| j.fd == fd)?;
        self.run(k);
        let job = &self.jobs[k];
        let mut s = job.state.lock().unwrap_or_else(|e| e.into_inner());
        while matches!(*s, T1JobState::Running) { s = self.done.wait(s).unwrap_or_else(|e| e.into_inner()); }
        match core::mem::replace(&mut *s, T1JobState::Taken) { T1JobState::Done(d) => Some((job, d)), _ => None }
    }
}

fn strtol10(b: &[u8]) -> (i64, usize) {
    let mut i = 0;
    while i < b.len() && matches!(b[i], b' ' | 9..=13) { i += 1; }
    let neg = i < b.len() && b[i] == b'-';
    if i < b.len() && (b[i] == b'-' || b[i] == b'+') { i += 1; }
    let (start, mut v) = (i, 0i64);
    while i < b.len() && b[i].is_ascii_digit() {
        let d = (b[i] - b'0') as i64;
        v = v.saturating_mul(10);
        v = if neg { v.saturating_sub(d) } else { v.saturating_add(d) };
        i += 1;
    }
    if i == start { (0, 0) } else { (v, i) }
}

fn find_sub(s: &[u8], what: &[u8]) -> Option<usize> { s.windows(what.len()).position(|w| w == what) }

fn parse_ps_name(ps_name: &[u8]) -> (&[u8], i64, i64) {
    let s = if ps_name.len() > 7 && ps_name[..6].iter().all(|c| c.is_ascii_uppercase()) && ps_name[6] == b'+' {
        &ps_name[7..]
    } else { ps_name };
    let (mut slant, mut extend, mut end) = (0i64, 0i64, s.len());
    if let Some(a) = find_sub(s, b"-Slant_") {
        let b = &s[a + 7..];
        let (sl, e) = strtol10(b);
        let sl = sl as i32 as i64;
        if e != 0 && e == b.len() { slant = sl; end = a; }
        else if e != 0 {
            if let Some(c) = find_sub(&b[e..], b"-Extend_") {
                let d = &b[e + c + 8..];
                let (ex, e2) = strtol10(d);
                if e2 != 0 && e2 == d.len() { slant = sl; extend = ex as i32 as i64; end = a; }
            }
        }
    } else if let Some(a) = find_sub(s, b"-Extend_") {
        let b = &s[a + 8..];
        let (ex, e) = strtol10(b);
        if e != 0 && e == b.len() { extend = ex as i32 as i64; end = a; }
    }
    (&s[..end], slant, extend)
}

fn name_hash(name: &[u8]) -> u32 {
    let mut h: u32 = 2166136261;
    for &b in name { h = (h ^ b as u32).wrapping_mul(16777619); }
    h
}

#[inline]
fn span_bytes(pool: PodVec<u8>, arena: &Arena, s: Span) -> &[u8] {
    if s.len <= 0 { &[] } else { &pool.as_slice(arena)[s.off as usize..(s.off + s.len) as usize] }
}

fn span_eq(pool: PodVec<u8>, arena: &Arena, s: Span, key: &[u8]) -> bool {
    s.len == key.len() as i32 && span_bytes(pool, arena, s) == key
}

fn span_hash(pool: PodVec<u8>, arena: &Arena, s: Span) -> u32 { name_hash(span_bytes(pool, arena, s)) }

fn hash_slot(tab: PodVec<i32>, v: &Vars, arena: &mut Arena, name: &[u8], pred: impl Fn(&FmRec, &Arena) -> bool) -> i32 {
    if tab.cap == 0 { return -1; }
    let mask = tab.cap - 1;
    let mut i = name_hash(name) as i32 & mask;
    loop {
        let e = tab.get(arena, i);
        if e == 0 { return -1; }
        if e > 0 && pred(&v.fm_tab.get(arena, e - 1), arena) { return i; }
        i = (i + 1) & mask;
    }
}

fn tfm_slot(v: &Vars, arena: &mut Arena, name: &[u8]) -> i32 {
    hash_slot(v.tfm_hash, v, arena, name, |fm, a| span_eq(v.pool, a, fm.tfm_name, name))
}

fn ps_slot(v: &Vars, arena: &mut Arena, name: &[u8], slant: i64, extend: i64) -> i32 {
    hash_slot(v.ps_hash, v, arena, name, |fm, a| fm.slant == slant && fm.extend == extend && span_eq(v.pool, a, fm.ps_name, name))
}

fn pack_glyph_names(names: &GlyphNames) -> Vec<u8> {
    let mut packed = Vec::with_capacity(2048);
    for c in 0..256 {
        if !names.is_notdef(c) {
            packed.push(c as u8);
            packed.extend_from_slice(names.name(c));
            packed.push(0);
        }
    }
    packed
}

macro_rules! font_code_setter {
    ($fn_name:ident, $field:ident, $init:expr, $lo:expr, $hi:expr) => {
        pub fn $fn_name(&mut self, f: i32, c: i32, i: i32) {
            if self.$field[f] == 0 { self.$field[f] = self.init_font_base($init); }
            let v = self.fix_int(i, $lo, $hi);
            self.pdf_mem[self.$field[f] + c] = v;
        }
    };
}

macro_rules! font_code_getter {
    ($fn_name:ident, $field:ident) => {
        #[inline]
        pub fn $fn_name(&mut self, f: i32, c: i32) -> i32 {
            if self.$field[f] == 0 { 0 } else { self.pdf_mem[self.$field[f] + c] }
        }
    };
}

impl Tex {
    // ---- Strings and files ----

    fn pdffont_pool_room(&mut self, n: i32) {
        let pool = self.v_pdffont.pool;
        if pool.len + n > pool.cap {
            let bigger = self.arena_vec::<u8>((pool.cap * 2).max(pool.len + n).max(1024));
            self.v_pdffont.pool = pool.moved_to(bigger, &mut self.arena);
        }
    }

    fn pdffont_pool_add(&mut self, s: &[u8]) -> Span {
        self.pdffont_pool_room(s.len() as i32);
        let mut pool = self.v_pdffont.pool;
        let off = pool.len;
        for &c in s { pool.push_within_cap(&mut self.arena, c); }
        self.v_pdffont.pool = pool;
        Span { off, len: s.len() as i32 }
    }

    fn pdffont_pool_add_opt(&mut self, s: Option<&[u8]>) -> Span { s.map_or(NO_SPAN, |b| self.pdffont_pool_add(b)) }
    fn pdffont_bytes(&self, s: Span) -> Vec<u8> { span_bytes(self.v_pdffont.pool, &self.arena, s).to_vec() }
    fn pdffont_bytes_opt(&self, s: Span) -> Option<Vec<u8>> { (s.len >= 0).then(|| self.pdffont_bytes(s)) }

    fn pdffont_make_cstring(&self, s: i32) -> Vec<u8> {
        let b = self.str_pool.range(self.str_start[s], self.str_start[s + 1]);
        b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())].to_vec()
    }

    fn pdffont_make_tex_string(&mut self, s: &[u8]) -> i32 {
        if s.is_empty() { return S_EMPTY; }
        self.str_room(s.len() as i32);
        for &c in s { self.append_char(c as i32); }
        self.make_string()
    }

    fn pdffont_set_cur_file_name(&mut self, s: &[u8]) {
        self.host.hv.pdffont.cur_file_name = Some(s.to_vec());
        let n = self.pdffont_make_tex_string(s);
        self.pack_file_name(n, S_EMPTY, S_EMPTY);
    }

    fn pdffont_cur_file_name_is_name_of_file(&mut self) {
        let n = self.name_of_file_bytes();
        self.host.hv.pdffont.cur_file_name = Some(n);
    }

    fn pdffont_open_input(&mut self, format: i32) -> Option<Vec<u8>> {
        let (path, data) = self.pdffont_locate_input(format)?;
        if data.is_some() { return data; }
        let Some(data) = self.host.world.read(&path) else { self.pdffont_fail(b"fopen failed"); };
        Some(data)
    }

    fn pdffont_locate_input(&mut self, format: i32) -> Option<(Vec<u8>, Option<Vec<u8>>)> {
        let name = self.name_of_file_bytes();
        self.host.full_name_of_file = None;
        if let Some(mut p) = self.host.world.output_directory.clone().filter(|_| !platform::is_absolute(&name)) {
            p.push(b'/');
            p.extend_from_slice(&name);
            if let Some(data) = self.host.world.read(&p) {
                self.set_name_of_file(&p);
                self.host.full_name_of_file = Some(p.clone());
                return Some((p, Some(data)));
            }
        }
        let path = self.host.world.lookup(&name, format, true)?;
        self.host.full_name_of_file = Some(path.clone());
        let has_dot = |b: &[u8]| b.len() >= 2 && b[0] == b'.' && platform::is_dir_sep(b[1] as i32);
        let shown = if has_dot(&path) && !has_dot(&name) { path[2..].to_vec() } else { path.clone() };
        self.set_name_of_file(&shown);
        Some((path, None))
    }

    fn pdffont_tex_printf(&mut self, parts: &[&[u8]]) {
        let mut left = PRINTF_MAX;
        for p in parts {
            let n = p.len().min(left);
            self.print_s(&p[..n]);
            left -= n;
        }
    }

    fn pdffont_invocation_name(&self) -> Vec<u8> { rstex_kpse::with_global(|k| k.invocation_name().to_vec()) }

    fn pdffont_warn(&mut self, msg: &[u8]) {
        self.host.hv.pdffont.map_unclean = true;
        if self.host.hv.pdffont.map_quiet { return; }
        self.print_ln(); self.print_ln();
        let name = self.pdffont_invocation_name();
        self.pdffont_tex_printf(&[b"pdfTeX warning: ", &name]);
        if let Some(c) = self.host.hv.pdffont.cur_file_name.clone() { self.pdffont_tex_printf(&[b" (file ", &c, b")"]); }
        self.pdffont_tex_printf(&[b": "]);
        self.print_s(&msg[..msg.len().min(PRINTF_MAX)]);
        self.print_ln();
    }

    fn pdffont_safe_print(&mut self, s: &[u8]) { for &c in s { self.print(c as i8 as i32); } }

    fn pdffont_fail(&mut self, msg: &[u8]) -> ! {
        self.print_ln();
        self.pdffont_safe_print(b"!pdfTeX error: ");
        let name = self.pdffont_invocation_name();
        self.pdffont_safe_print(&name);
        if let Some(c) = self.host.hv.pdffont.cur_file_name.clone() {
            self.pdffont_safe_print(b" (file "); self.pdffont_safe_print(&c); self.pdffont_safe_print(b")");
        }
        self.pdffont_safe_print(b": ");
        self.pdffont_safe_print(&msg[..msg.len().min(PRINTF_MAX)]);
        self.print_ln();
        self.remove_pdffile();
        self.pdffont_safe_print(b" ==> Fatal error occurred, no output PDF file produced!");
        self.print_ln();
        self.uexit(1)
    }

    fn pdffont_font_error(&mut self, e: FontError) -> ! {
        for w in &e.warnings { self.pdffont_warn(w); }
        if e.exit { self.c_library_exit(&e.message) }
        self.pdffont_fail(&e.message)
    }

    fn pdffont_warnings(&mut self, w: &[Vec<u8>]) { for m in w { self.pdffont_warn(m); } }

    // ---- PDF output ----

    #[inline]
    fn pdffont_pdf_puts(&mut self, s: &[u8]) {
        self.pdf_room(s.len() as i32 + 1);
        let p = self.pdf_ptr as usize;
        self.pdf_buf_mut()[p..p + s.len()].copy_from_slice(s);
        self.pdf_ptr += s.len() as i32;
    }

    fn pdffont_pdf_printf(&mut self, parts: &[&[u8]]) {
        let mut total = 0usize;
        for p in parts { total = (total + p.len()).min(PRINTF_MAX); if total == PRINTF_MAX { break; } }
        self.pdf_room(total as i32 + 1);
        let (mut dst, mut rem, buf) = (self.pdf_ptr as usize, total, self.pdf_buf_mut());
        for p in parts {
            let take = p.len().min(rem);
            buf[dst..dst + take].copy_from_slice(&p[..take]);
            dst += take; rem -= take;
            if rem == 0 { break; }
        }
        self.pdf_ptr += total as i32;
    }

    fn pdffont_pdf_puts_long(&mut self, s: &[u8]) { for chunk in s.chunks(1000) { self.pdffont_pdf_puts(chunk); } }

    // ---- mapfile.c ----

    fn pdffont_fm(&mut self, i: i32) -> FmRec { self.v_pdffont.fm_tab.get(&mut self.arena, i) }

    fn pdffont_fm_commit(&mut self, fm: &FmEntry<'_>, subfont: i32) -> i32 {
        let rec = FmRec {
            tfm_name: self.pdffont_pool_add(fm.tfm_name),
            ps_name: self.pdffont_pool_add_opt(fm.ps_name),
            ff_name: self.pdffont_pool_add_opt(fm.ff_name),
            encname: self.pdffont_pool_add_opt(fm.encname),
            slant: fm.slant, extend: fm.extend, fd_flags: fm.fd_flags, ty: fm.ty as i32,
            pid: fm.pid as i32, eid: fm.eid as i32, links: 0, subfont, in_use: 0, _pad: 0,
        };
        let mut t = self.v_pdffont.fm_tab;
        self.arena_push(&mut t, rec);
        self.v_pdffont.fm_tab = t;
        t.len - 1
    }

    fn pdffont_tab_insert(&mut self, is_ps: bool, name: &[u8], fm: i32) {
        let (mut tab, mut used) = if is_ps { (self.v_pdffont.ps_hash, self.v_pdffont.ps_hash_used) }
            else { (self.v_pdffont.tfm_hash, self.v_pdffont.tfm_hash_used) };
        if (used + 1) * 2 > tab.cap {
            let cap = (tab.cap * 2).max(1024);
            let mut new_tab = self.arena_vec::<i32>(cap);
            for _ in 0..cap { new_tab.push_within_cap(&mut self.arena, 0); }
            used = 0;
            for k in 0..tab.len {
                let e = tab.get(&mut self.arena, k);
                if e > 0 {
                    let r = self.v_pdffont.fm_tab.get(&mut self.arena, e - 1);
                    let mut i = span_hash(self.v_pdffont.pool, &self.arena, if is_ps { r.ps_name } else { r.tfm_name }) as i32 & (cap - 1);
                    while new_tab.get(&mut self.arena, i) != 0 { i = (i + 1) & (cap - 1); }
                    new_tab.set(&mut self.arena, i, e);
                    used += 1;
                }
            }
            tab = new_tab;
        }
        let mask = tab.cap - 1;
        let mut i = name_hash(name) as i32 & mask;
        loop {
            let e = tab.get(&mut self.arena, i);
            if e <= 0 { if e == 0 { used += 1; } break; }
            i = (i + 1) & mask;
        }
        tab.set(&mut self.arena, i, fm + 1);
        if is_ps { self.v_pdffont.ps_hash = tab; self.v_pdffont.ps_hash_used = used; }
        else { self.v_pdffont.tfm_hash = tab; self.v_pdffont.tfm_hash_used = used; }
    }

    fn pdffont_avl_do_entry(&mut self, fm: &FmEntry<'_>, subfont: i32, mode: FmMode) {
        let suppress_warn = self.pdf_suppress_warning_dup_map() > 0;
        let mut rec = -1;
        'exit: {
            if fm.tfm_name != NONTFM {
                let slot = self.pdffont_tfm_slot(fm.tfm_name);
                if slot >= 0 {
                    let tab = self.v_pdffont.tfm_hash;
                    let p = tab.get(&mut self.arena, slot) - 1;
                    match mode {
                        FmMode::DupIgnore => {
                            self.host.hv.pdffont.map_unclean = true;
                            if !suppress_warn {
                                let m = [b"fontmap entry for `".as_slice(), fm.tfm_name, b"' already exists, duplicates ignored"].concat();
                                self.pdffont_warn(&m);
                            }
                            break 'exit;
                        }
                        FmMode::Replace | FmMode::Delete => {
                            let mut r = self.pdffont_fm(p);
                            if r.in_use != 0 {
                                let m = [b"fontmap entry for `".as_slice(), fm.tfm_name, b"' has been used, replace/delete not allowed"].concat();
                                self.pdffont_warn(&m);
                                break 'exit;
                            }
                            tab.set(&mut self.arena, slot, -1);
                            r.links &= !LINK_TFM;
                            self.v_pdffont.fm_tab.set(&mut self.arena, p, r);
                        }
                    }
                }
                if mode != FmMode::Delete {
                    rec = self.pdffont_fm_commit(fm, subfont);
                    self.pdffont_tab_insert(false, fm.tfm_name, rec);
                    let mut r = self.pdffont_fm(rec);
                    r.links |= LINK_TFM;
                    self.v_pdffont.fm_tab.set(&mut self.arena, rec, r);
                }
            }
            if let Some(ps) = fm.ps_name {
                let slot = self.pdffont_ps_slot(ps, fm.slant, fm.extend);
                if slot >= 0 {
                    let tab = self.v_pdffont.ps_hash;
                    let p = tab.get(&mut self.arena, slot) - 1;
                    match mode {
                        FmMode::DupIgnore => break 'exit,
                        FmMode::Replace | FmMode::Delete => {
                            let mut r = self.pdffont_fm(p);
                            if r.in_use != 0 { break 'exit; }
                            tab.set(&mut self.arena, slot, -1);
                            r.links &= !LINK_PS;
                            self.v_pdffont.fm_tab.set(&mut self.arena, p, r);
                        }
                    }
                }
                if mode != FmMode::Delete && fm.is_t1fontfile() && fm.is_included() {
                    if rec < 0 { rec = self.pdffont_fm_commit(fm, subfont); }
                    self.pdffont_tab_insert(true, ps, rec);
                    let mut r = self.pdffont_fm(rec);
                    r.links |= LINK_PS;
                    self.v_pdffont.fm_tab.set(&mut self.arena, rec, r);
                }
            }
        }
    }

    fn pdffont_read_sfd(&mut self, sfd_name: &[u8]) -> Option<(i32, i32)> {
        let tab = self.v_pdffont.sfd_tab;
        for i in 0..tab.len {
            let s = tab.get(&mut self.arena, i);
            if span_eq(self.v_pdffont.pool, &self.arena, s.name, sfd_name) { return Some((s.first, s.n)); }
        }
        self.pdffont_set_cur_file_name(sfd_name);
        let Some(data) = self.pdffont_open_input(rstex_kpse::KPSE_SFD_FORMAT) else {
            self.pdffont_warn(b"cannot open SFD file for reading");
            self.host.hv.pdffont.cur_file_name = None;
            return None;
        };
        self.pdffont_tex_printf(&[b"{", sfd_name]);
        let sfd = ff::read_sfd(&data).unwrap_or_else(|e| self.pdffont_font_error(e));
        self.pdffont_tex_printf(&[b"}"]);
        let first = self.v_pdffont.sf_tab.len;
        for sf in &sfd.subfonts {
            let infix = self.pdffont_pool_add(&sf.infix);
            let mut t = self.v_pdffont.sf_tab;
            self.arena_push(&mut t, SfRec { infix, charcodes: *sf.charcodes });
            self.v_pdffont.sf_tab = t;
        }
        let (name, n) = (self.pdffont_pool_add(sfd_name), sfd.subfonts.len() as i32);
        let mut t = self.v_pdffont.sfd_tab;
        self.arena_push(&mut t, SfdRec { name, first, n });
        self.v_pdffont.sfd_tab = t;
        Some((first, n))
    }

    fn pdffont_handle_subfont_fm(&mut self, fm: &FmEntry<'_>, mode: FmMode) -> bool {
        let Some((prefix, sfd_part)) = ff::subfont_parts(fm.tfm_name) else { return false };
        self.host.hv.pdffont.map_unclean = true;
        let mut buf = sfd_part.to_vec();
        if buf.len() + 4 > SMALL_BUF_SIZE {
            let m = [b"buffer overflow at file ".as_slice(), SUBFONT_C, b", line 196"].concat();
            self.pdffont_fail(&m);
        }
        buf.extend_from_slice(b".sfd");
        let Some((first, n)) = self.pdffont_read_sfd(&buf) else { return false };
        let ((pid, eid), ty) = (if fm.pid == -1 { (3, 1) } else { (fm.pid, fm.eid) }, fm.ty | ff::F_SUBFONT);
        for k in first..first + n {
            let sf = self.v_pdffont.sf_tab.get(&mut self.arena, k);
            let mut name = prefix.to_vec();
            name.extend_from_slice(&self.pdffont_bytes(sf.infix));
            let fm2 = FmEntry {
                tfm_name: &name, ps_name: None, fd_flags: ff::FD_FLAGS_NOT_SET_IN_MAPLINE,
                slant: 0, extend: 0, encname: None, ff_name: fm.ff_name, ty, pid, eid,
            };
            self.pdffont_avl_do_entry(&fm2, k + 1, mode);
        }
        true
    }

    fn pdffont_fm_scan_line(&mut self, line: &[u8], mode: FmMode) {
        let scan = ff::fm_scan_line(line).unwrap_or_else(|e| self.pdffont_font_error(e));
        self.pdffont_warnings(&scan.warnings);
        if let Some(fm) = scan.entry {
            if !self.pdffont_handle_subfont_fm(&fm, mode) { self.pdffont_avl_do_entry(&fm, 0, mode); }
        }
    }

    fn pdffont_fm_read_lines(&mut self, data: &[u8], mode: FmMode) {
        self.pdffont_pool_room(data.len() as i32);
        let (mut pos, mut buf) = (0, [0u8; 1024]);
        while let Some(line) = ff::fm_read_line(data, &mut pos, &mut buf).unwrap_or_else(|e| self.pdffont_font_error(e)) {
            self.pdffont_fm_scan_line(line, mode);
        }
    }

    fn pdffont_fm_read_file(&mut self, name: &[u8], mode: FmMode) {
        self.pdffont_set_cur_file_name(name);
        match self.pdffont_open_input(rstex_kpse::KPSE_FONTMAP_FORMAT) {
            None => self.pdffont_warn(b"cannot open font map file"),
            Some(data) => {
                self.pdffont_cur_file_name_is_name_of_file();
                let shown = self.name_of_file_bytes();
                self.pdffont_tex_printf(&[b"{", &shown]);
                self.pdffont_fm_read_lines(&data, mode);
                self.pdffont_tex_printf(&[b"}"]);
            }
        }
    }

    fn pdffont_fm_read_default(&mut self) {
        self.v_pdffont.trees = true;
        if !self.v_pdffont.mitem_has_line { return; }
        let _p = crate::prof_scope!("pdftex.map read and parse");
        let name = self.v_pdffont.mitem_line.range(0, self.v_pdffont.mitem_line_len).to_vec();
        self.pdffont_set_cur_file_name(&name);
        match self.pdffont_locate_input(rstex_kpse::KPSE_FONTMAP_FORMAT) {
            None => self.pdffont_warn(b"cannot open font map file"),
            Some((path, data)) => {
                let stamp = rstex_kpse::file_stamp(&path);
                let parse = if data.is_none() && self.pdffont_map_base_use(&path, stamp) {
                    None
                } else {
                    Some(data.unwrap_or_else(|| self.host.world.read(&path).unwrap_or_else(|| self.pdffont_fail(b"fopen failed"))))
                };
                self.pdffont_cur_file_name_is_name_of_file();
                let shown = self.name_of_file_bytes();
                self.pdffont_tex_printf(&[b"{", &shown]);
                if let Some(data) = parse {
                    self.host.hv.pdffont.map_unclean = self.v_pdffont.fm_tab.len != 0;
                    self.pdffont_fm_read_lines(&data, FmMode::DupIgnore);
                    self.pdffont_map_base_publish(&path, stamp);
                }
                self.pdffont_tex_printf(&[b"}"]);
            }
        }
        self.v_pdffont.mitem_has_line = false;
        self.host.hv.pdffont.cur_file_name = None;
    }

    fn pdffont_map_base_use(&mut self, path: &[u8], stamp: rstex_kpse::Stamp) -> bool {
        if !platform::is_absolute(path) || self.v_pdffont.fm_tab.len != 0 { return false; }
        let key = map_base_key(path);
        let Some(base) = rstex_kpse::cache_open(&map_base_name(key), key).and_then(MapBase::new).filter(|b| b.stamp() == stamp) else {
            return false;
        };
        self.host.world.record_read(path);
        self.v_pdffont.base_on = true;
        self.v_pdffont.base_path = self.pdffont_pool_add(path);
        self.v_pdffont.base_stamp = A(stamp);
        self.host.hv.pdffont.map_base = Some(base);
        true
    }

    fn pdffont_map_base_bytes(&mut self, key: u64, stamp: rstex_kpse::Stamp) -> Vec<u8> {
        let v = self.v_pdffont;
        let mut front = Vec::with_capacity(MAP_BASE_FRONT);
        for x in stamp { front.extend_from_slice(&x.to_le_bytes()); }
        for x in [v.fm_tab.len, v.tfm_hash.len, v.ps_hash.len, v.pool.len] { front.extend_from_slice(&x.to_le_bytes()); }
        let mut body = Vec::with_capacity(v.fm_tab.len as usize * FM_REC_SIZE + (v.tfm_hash.len + v.ps_hash.len) as usize * 4 + v.pool.len as usize);
        for i in 0..v.fm_tab.len { let r = v.fm_tab.get(&mut self.arena, i); body.extend_from_slice(pod_bytes(&r)); }
        for tab in [v.tfm_hash, v.ps_hash] {
            for i in 0..tab.len { body.extend_from_slice(&tab.get(&mut self.arena, i).to_le_bytes()); }
        }
        for i in 0..v.pool.len { body.push(v.pool.get(&mut self.arena, i)); }
        rstex_kpse::make_cached_file(key, &front, &body)
    }

    fn pdffont_map_base_publish(&mut self, path: &[u8], stamp: rstex_kpse::Stamp) {
        const RACY_NS: u64 = 2_000_000_000;
        if self.host.hv.pdffont.map_unclean || !platform::is_absolute(path) || stamp[0] == 0 || stamp[2].max(stamp[3]) + RACY_NS > rstex_kpse::now_ns() {
            return;
        }
        let key = map_base_key(path);
        let bytes = self.pdffont_map_base_bytes(key, stamp);
        rstex_kpse::cache_publish(&map_base_name(key), &bytes);
    }

    fn pdffont_map_base_find(&mut self) {
        if self.host.hv.pdffont.map_base.is_some() { return; }
        let (path, stamp) = (self.pdffont_bytes(self.v_pdffont.base_path), self.v_pdffont.base_stamp.0);
        let key = map_base_key(&path);
        if let Some(base) = rstex_kpse::cache_open(&map_base_name(key), key).and_then(MapBase::new).filter(|b| b.stamp() == stamp) {
            self.host.hv.pdffont.map_base = Some(base);
            return;
        }
        let data = self.host.world.read_quietly(&path).unwrap_or_default();
        let keep = self.v_pdffont;
        self.v_pdffont.fm_tab = PodVec::EMPTY; self.v_pdffont.tfm_hash = PodVec::EMPTY; self.v_pdffont.tfm_hash_used = 0;
        self.v_pdffont.ps_hash = PodVec::EMPTY; self.v_pdffont.ps_hash_used = 0; self.v_pdffont.pool = PodVec::EMPTY;
        self.v_pdffont.base_on = false;
        self.host.hv.pdffont.map_quiet = true;
        self.pdffont_fm_read_lines(&data, FmMode::DupIgnore);
        self.host.hv.pdffont.map_quiet = false;
        let bytes = self.pdffont_map_base_bytes(key, stamp);
        self.v_pdffont = keep;
        self.host.hv.pdffont.map_base = rstex_kpse::CachedFile::from_vec(bytes, key).and_then(MapBase::new);
    }

    fn pdffont_map_base_lost(&mut self) {
        let path = self.pdffont_bytes(self.v_pdffont.base_path);
        rstex_kpse::cache_remove(&map_base_name(map_base_key(&path)));
        self.host.hv.pdffont.map_base = None;
    }

    fn pdffont_map_base_take(&mut self, i: i32) -> Result<(), rstex_kpse::Corrupt> {
        let Some(base) = &self.host.hv.pdffont.map_base else { return Err(rstex_kpse::Corrupt) };
        let r = base.rec(i)?;
        let tfm = base.span(r.tfm_name)?.to_vec();
        let opt = |s: Span| if s.len < 0 { Ok(None) } else { Ok(Some(base.span(s)?.to_vec())) };
        let (ps, ff_name, encname) = (opt(r.ps_name)?, opt(r.ff_name)?, opt(r.encname)?);
        let fm_count = base.fm_count;
        if self.v_pdffont.base_taken.cap == 0 {
            let n = fm_count / 8 + 1;
            let mut t = self.arena_vec::<u8>(n);
            for _ in 0..n { t.push_within_cap(&mut self.arena, 0); }
            self.v_pdffont.base_taken = t;
        }
        let taken = self.v_pdffont.base_taken;
        let bits = taken.get(&mut self.arena, i / 8);
        taken.set(&mut self.arena, i / 8, bits | 1 << (i % 8));
        let rec = FmRec {
            tfm_name: self.pdffont_pool_add(&tfm),
            ps_name: self.pdffont_pool_add_opt(ps.as_deref()),
            ff_name: self.pdffont_pool_add_opt(ff_name.as_deref()),
            encname: self.pdffont_pool_add_opt(encname.as_deref()),
            ..r
        };
        let mut t = self.v_pdffont.fm_tab;
        self.arena_push(&mut t, rec);
        self.v_pdffont.fm_tab = t;
        if r.links & LINK_TFM != 0 { self.pdffont_tab_insert(false, &tfm, t.len - 1); }
        if let (true, Some(ps)) = (r.links & LINK_PS != 0, &ps) { self.pdffont_tab_insert(true, ps, t.len - 1); }
        Ok(())
    }

    fn pdffont_map_base_taken(&mut self, i: i32) -> bool {
        let taken = self.v_pdffont.base_taken;
        taken.cap != 0 && taken.get(&mut self.arena, i / 8) & (1 << (i % 8)) != 0
    }

    fn pdffont_map_base_lookup(&mut self, find: &dyn Fn(&MapBase) -> Result<i32, rstex_kpse::Corrupt>) -> bool {
        loop {
            self.pdffont_map_base_find();
            let Some(base) = &self.host.hv.pdffont.map_base else { return false };
            let moved = match find(base) {
                Ok(i) if i < 0 || self.pdffont_map_base_taken(i) => return false,
                Ok(i) => self.pdffont_map_base_take(i),
                Err(c) => Err(c),
            };
            if moved.is_ok() { return true; }
            self.pdffont_map_base_lost();
        }
    }

    fn pdffont_tfm_slot(&mut self, name: &[u8]) -> i32 {
        let slot = tfm_slot(&self.v_pdffont, &mut self.arena, name);
        if slot < 0 && self.v_pdffont.base_on && self.pdffont_map_base_lookup(&|b| b.find_tfm(name)) {
            return tfm_slot(&self.v_pdffont, &mut self.arena, name);
        }
        slot
    }

    fn pdffont_ps_slot(&mut self, name: &[u8], slant: i64, extend: i64) -> i32 {
        let slot = ps_slot(&self.v_pdffont, &mut self.arena, name, slant, extend);
        if slot < 0 && self.v_pdffont.base_on && self.pdffont_map_base_lookup(&|b| b.find_ps(name, slant, extend)) {
            return ps_slot(&self.v_pdffont, &mut self.arena, name, slant, extend);
        }
        slot
    }

    fn pdffont_process_map_item(&mut self, s: &[u8], ty: MapType) {
        let item = ff::process_map_item(s, ty);
        if item.flush_default { self.v_pdffont.mitem_has_line = false; }
        if self.v_pdffont.mitem_has_line { self.pdffont_fm_read_default(); }
        if !item.item.is_empty() {
            self.v_pdffont.trees = true;
            match ty {
                MapType::MapFile => self.pdffont_fm_read_file(item.item, item.mode),
                MapType::MapLine => {
                    self.host.hv.pdffont.cur_file_name = None;
                    self.pdffont_fm_scan_line(item.item, item.mode);
                }
            }
            self.host.hv.pdffont.cur_file_name = None;
        }
    }

    fn pdffont_fmlookup(&mut self, f: i32) -> i32 {
        if !self.v_pdffont.trees { self.pdffont_fm_read_default(); }
        let tfm = self.pdffont_make_cstring(self.font_name[f]);
        let slot = self.pdffont_tfm_slot(&tfm);
        if slot < 0 { return FM_DUMMY; }
        let i = self.v_pdffont.tfm_hash.get(&mut self.arena, slot) - 1;
        let mut r = self.pdffont_fm(i);
        r.in_use = 1;
        self.v_pdffont.fm_tab.set(&mut self.arena, i, r);
        (i + 1) * 2 + r.is_pk() as i32
    }

    #[inline] fn pdffont_fm_index(&self, f: i32) -> i32 { (self.pdf_font_map[f] >> 1) - 1 }

    pub fn hasfmentry(&mut self, f: i32) -> bool {
        if self.pdf_font_map[f] == 0 { self.pdf_font_map[f] = self.pdffont_fmlookup(f); }
        self.pdf_font_map[f] != FM_DUMMY
    }

    #[inline] pub fn isscalable(&mut self, f: i32) -> bool { self.hasfmentry(f) && self.pdf_font_map[f] & 1 == 0 }

    pub fn hasspacechar(&mut self, f: i32) -> bool {
        if !self.isscalable(f) { return false; }
        let fm = self.pdffont_fm(self.pdffont_fm_index(f));
        if fm.is_reencoded() {
            let fe = self.pdffont_get_fe_entry(fm.encname);
            return self.v_pdffont.fe_tab.get(&mut self.arena, fe).space_at_32;
        }
        false
    }

    fn pdffont_check_ff_exist(&mut self, ff_name: &[u8], is_tt: bool) -> Option<Vec<u8>> {
        let tab = self.v_pdffont.ff_tab;
        for i in 0..tab.len {
            let r = tab.get(&mut self.arena, i);
            if span_eq(self.v_pdffont.pool, &self.arena, r.ff_name, ff_name) { return self.pdffont_bytes_opt(r.ff_path); }
        }
        let format = if is_tt { rstex_kpse::KPSE_TRUETYPE_FORMAT } else { rstex_kpse::KPSE_TYPE1_FORMAT };
        let path = self.host.world.lookup(ff_name, format, false);
        let rec = FfRec { ff_name: self.pdffont_pool_add(ff_name), ff_path: self.pdffont_pool_add_opt(path.as_deref()) };
        let mut t = self.v_pdffont.ff_tab;
        self.arena_push(&mut t, rec);
        self.v_pdffont.ff_tab = t;
        path
    }

    pub fn pdffont_lookup_fontmap(&mut self, ps_name: &[u8]) -> i32 {
        if !self.v_pdffont.trees { self.pdffont_fm_read_default(); }
        let (s, slant, extend) = parse_ps_name(ps_name);
        let slot = self.pdffont_ps_slot(s, slant, extend);
        if slot < 0 { return -1; }
        let i = self.v_pdffont.ps_hash.get(&mut self.arena, slot) - 1;
        let ff_span = self.pdffont_fm(i).ff_name;
        let ff_name = self.pdffont_bytes(ff_span);
        if self.pdffont_check_ff_exist(&ff_name, false).is_some() { i } else { -1 }
    }

    fn pdffont_process_map_toks(&mut self, t: i32, ty: MapType) {
        let s = self.tokens_to_string(t);
        let b = self.pdffont_make_cstring(s);
        self.pdffont_process_map_item(&b, ty);
        self.flush_str(self.last_tokens_string);
    }

    pub fn pdfmapfile(&mut self, t: i32) { self.pdffont_process_map_toks(t, MapType::MapFile); }
    pub fn pdfmapline(&mut self, t: i32) { self.pdffont_process_map_toks(t, MapType::MapLine); }
    pub fn pdfmaplinesp(&mut self) { self.pdffont_process_map_item(b"=pdftexspace PdfTeX-Space <pdftexspace.pfb", MapType::MapLine); }

    pub fn pdf_init_map_file(&mut self, map_name: &[u8]) {
        for (i, &c) in map_name.iter().enumerate() { self.v_pdffont.mitem_line.put(i as i32, c as i32); }
        self.v_pdffont.mitem_line_len = map_name.len() as i32;
        self.v_pdffont.mitem_has_line = true;
    }

    // ---- tounicode.c ----

    fn pdffont_gtu_sync(&mut self) {
        let log = self.v_pdffont.gtu_log;
        let mut at = self.host.hv.pdffont.gtu_applied;
        if at > log.len { self.host.hv.pdffont.gtu = GlyphUnicodeMap::new(); at = 0; }
        at = at.max(self.v_pdffont.gtu_sealed_upto);
        let bytes = log.as_slice(&self.arena);
        let word = |p: i32| i32::from_le_bytes(bytes[p as usize..p as usize + 4].try_into().unwrap());
        while at < log.len {
            let (a, b) = (word(at), word(at + 4));
            let g = &bytes[at as usize + 8..(at + 8 + a) as usize];
            let u = &bytes[(at + 8 + a) as usize..(at + 8 + a + b) as usize];
            at += 8 + a + b;
            let _ = self.host.hv.pdffont.gtu.deftounicode(g, u);
        }
        self.host.hv.pdffont.gtu_applied = at;
    }

    pub fn pdffont_gtu_seal(&mut self) {
        self.v_pdffont.gtu_sealed_upto = 0;
        self.host.hv.pdffont.gtu = GlyphUnicodeMap::new();
        self.host.hv.pdffont.gtu_applied = 0;
        self.pdffont_gtu_sync();
        let bytes = self.host.hv.pdffont.gtu.to_bytes();
        let mut sealed = self.arena_vec::<u8>(bytes.len() as i32);
        for &c in &bytes { sealed.push_within_cap(&mut self.arena, c); }
        self.v_pdffont.gtu_sealed = sealed;
        self.v_pdffont.gtu_sealed_upto = self.v_pdffont.gtu_log.len;
        let h = crate::outcache::table_hash(&bytes);
        self.v_pdffont.gtu_sealed_hash = [h as u64, (h >> 64) as u64];
    }

    fn pdffont_log_add(&mut self, s: &[u8]) {
        let mut log = self.v_pdffont.gtu_log;
        for &c in s { self.arena_push(&mut log, c); }
        self.v_pdffont.gtu_log = log;
    }

    pub fn def_tounicode(&mut self, glyph: i32, unistr: i32) {
        let (g, u) = (self.pdffont_make_cstring(glyph), self.pdffont_make_cstring(unistr));
        self.pdffont_gtu_sync();
        match self.host.hv.pdffont.gtu.deftounicode(&g, &u) {
            Ok(Some(w)) => self.pdffont_warn(&w),
            Ok(None) => {}
            Err(e) => self.pdffont_font_error(e),
        }
        self.pdffont_log_add(&(g.len() as u32).to_le_bytes());
        self.pdffont_log_add(&(u.len() as u32).to_le_bytes());
        self.pdffont_log_add(&g);
        self.pdffont_log_add(&u);
        self.host.hv.pdffont.gtu_applied = self.v_pdffont.gtu_log.len;
    }

    fn pdffont_write_tounicode(&mut self, names: &GlyphNames, tfmname: &[u8], encname: Option<&[u8]>) -> i32 {
        self.pdffont_gtu_sync();
        if !self.host.hv.pdffont.gtu.exists() && !SealedGlyphMap::new(self.v_pdffont.gtu_sealed.as_slice(&self.arena)).exists() {
            self.pdffont_warn(b"no GlyphToUnicode entry has been inserted yet!");
            self.fixed_gen_tounicode = 0;
            return 0;
        }
        let mut out = core::mem::take(&mut self.host.hv.pdffont.fb);
        out.clear();
        let oc_key = self.pdffont_tounicode_key(names, tfmname, encname);
        let mut warnings = Vec::new();
        if !oc_key.is_some_and(|k| self.host.hv.outcache.cmap_lookup(k)) {
            let mut gtu = core::mem::take(&mut self.host.hv.pdffont.gtu);
            let r = ff::write_tounicode(names, tfmname, encname, &mut gtu, SealedGlyphMap::new(self.v_pdffont.gtu_sealed.as_slice(&self.arena)), &mut out);
            self.host.hv.pdffont.gtu = gtu;
            warnings = r.unwrap_or_else(|e| self.pdffont_font_error(e));
            if let (Some(k), true) = (oc_key, warnings.is_empty()) { self.host.hv.outcache.cmap_keep(k, out.len()); }
        }
        let objnum = self.pdf_new_objnum();
        self.pdf_begin_dict(objnum, 0);
        self.pdf_begin_stream();
        self.pdfout_bytes(&out);
        self.pdf_end_stream();
        self.host.hv.outcache.derived_written();
        self.host.hv.pdffont.fb = out;
        self.pdffont_warnings(&warnings);
        objnum
    }

    fn pdffont_tounicode_key(&mut self, names: &GlyphNames, tfmname: &[u8], encname: Option<&[u8]>) -> Option<u128> {
        if !self.host.hv.outcache.on() || self.pdf_compress_level() <= 0 { return None; }
        let _p = crate::prof_scope!("outcache cmap key");
        let mut rest = Vec::with_capacity(2048);
        for part in [tfmname, encname.unwrap_or_default()] {
            rest.extend_from_slice(&(part.len() as u32).to_le_bytes());
            rest.extend_from_slice(part);
        }
        rest.push(encname.is_some() as u8);
        for c in 0..256 {
            let name: &[u8] = if names.is_notdef(c) { b"\0" } else { names.name(c) };
            rest.extend_from_slice(&(name.len() as u32).to_le_bytes());
            rest.extend_from_slice(name);
        }
        let [lo, hi] = self.v_pdffont.gtu_sealed_hash;
        Some(self.host.hv.outcache.cmap_key(&rest, &self.v_pdffont.gtu_log.as_slice(&self.arena)[self.v_pdffont.gtu_sealed_upto as usize..], (hi as u128) << 64 | lo as u128))
    }

    // ---- writeenc.c ----

    fn pdffont_get_fe_entry(&mut self, encname: Span) -> i32 {
        let (tab, s) = (self.v_pdffont.fe_tab, self.pdffont_bytes(encname));
        for i in 0..tab.len {
            let r = tab.get(&mut self.arena, i);
            if span_eq(self.v_pdffont.pool, &self.arena, r.name, &s) { return i; }
        }
        self.pdffont_set_cur_file_name(&s);
        let Some(data) = self.pdffont_open_input(rstex_kpse::KPSE_ENC_FORMAT) else {
            self.pdffont_fail(b"cannot open encoding file for reading");
        };
        self.pdffont_tex_printf(&[b"{"]);
        self.pdffont_cur_file_name_is_name_of_file();
        let shown = self.name_of_file_bytes();
        self.pdffont_tex_printf(&[&shown]);
        let names = ff::load_enc_file(&data).unwrap_or_else(|e| self.pdffont_font_error(e));
        self.pdffont_tex_printf(&[b"}"]);
        self.host.hv.pdffont.cur_file_name = None;
        let rec = FeRec {
            name: encname, names: self.pdffont_pool_add(&pack_glyph_names(&names)),
            fe_objnum: 0, tx: [0; 32], space_at_32: names.name(32) == b"space", _pad: [0; 3],
        };
        let mut t = self.v_pdffont.fe_tab;
        self.arena_push(&mut t, rec);
        self.v_pdffont.fe_tab = t;
        t.len - 1
    }

    fn pdffont_fe_set_glyph_names(&mut self, fe: i32, names: &GlyphNames) {
        let span = self.pdffont_pool_add(&pack_glyph_names(names));
        let mut r = self.v_pdffont.fe_tab.get(&mut self.arena, fe);
        r.names = span;
        r.space_at_32 = names.name(32) == b"space";
        self.v_pdffont.fe_tab.set(&mut self.arena, fe, r);
        if (fe as usize) < self.host.hv.pdffont.fe_glyph_names.len() {
            self.host.hv.pdffont.fe_glyph_names[fe as usize] = Some((span, std::sync::Arc::new(names.clone())));
        }
    }

    fn pdffont_fe_glyph_names_arc(&mut self, fe: i32) -> std::sync::Arc<GlyphNames> {
        if self.host.hv.pdffont.fe_glyph_names.len() > self.v_pdffont.fe_tab.len as usize {
            self.host.hv.pdffont.fe_glyph_names.clear();
        }
        let r = self.v_pdffont.fe_tab.get(&mut self.arena, fe);
        let idx = fe as usize;
        if let Some(Some((span, cached))) = self.host.hv.pdffont.fe_glyph_names.get(idx) {
            if span.off == r.names.off && span.len == r.names.len { return cached.clone(); }
        }
        let packed = span_bytes(self.v_pdffont.pool, &self.arena, r.names);
        let (mut names, mut i) = (GlyphNames::new(), 0);
        while i < packed.len() {
            let start = i + 1;
            let end = start + packed[start..].iter().position(|&c| c == 0).unwrap_or(packed.len() - start);
            names.set(packed[i] as usize, &packed[start..end]);
            i = end + 1;
        }
        let arc = std::sync::Arc::new(names);
        if self.host.hv.pdffont.fe_glyph_names.len() <= idx {
            self.host.hv.pdffont.fe_glyph_names.resize_with(idx + 1, || None);
        }
        self.host.hv.pdffont.fe_glyph_names[idx] = Some((r.names, arc.clone()));
        arc
    }

    fn pdffont_fe_glyph_names(&mut self, fe: i32) -> GlyphNames { (*self.pdffont_fe_glyph_names_arc(fe)).clone() }

    fn pdffont_write_fontencodings(&mut self) {
        let tab = self.v_pdffont.fe_tab;
        let mut order: Vec<(Vec<u8>, i32)> = (0..tab.len).map(|i| {
            let r = tab.get(&mut self.arena, i);
            (self.pdffont_bytes(r.name), i)
        }).collect();
        order.sort();
        for (_, i) in order {
            let r = tab.get(&mut self.arena, i);
            if r.fe_objnum != 0 {
                let names = self.pdffont_fe_glyph_names_arc(i);
                self.pdf_begin_dict(r.fe_objnum, 1);
                self.pdffont_pdf_puts(b"/Type /Encoding\n/Differences [");
                let mut b = Vec::with_capacity(1024);
                ff::write_enc_differences(&names, &CodeSet(r.tx), &mut b);
                self.pdffont_pdf_puts_long(&b);
                self.pdffont_pdf_puts(b"]\n");
                self.pdf_end_dict();
            }
        }
    }

    // ---- writefont.c ----

    fn pdffont_fds_sync(&mut self) {
        let tab = self.v_pdffont.fd_tab;
        for k in self.host.hv.pdffont.fds.len() as i32..tab.len {
            let r = tab.get(&mut self.arena, k);
            let fm = self.pdffont_fm(r.fm);
            let mut fd = Fd { fontname: self.pdffont_bytes(fm.ps_name), ..Fd::default() };
            if r.stem_v_set { fd.font_dim[ff::STEMV_CODE] = ff::IntParm { val: r.stem_v, set: true }; }
            self.host.hv.pdffont.fds.push(fd);
        }
        let items = self.v_pdffont.gl_items;
        for a in self.host.hv.pdffont.gl_applied..items.len {
            let it = items.get(&mut self.arena, a);
            let name = self.pdffont_bytes(it.name);
            self.host.hv.pdffont.fds[it.fd as usize].gl_tree.insert(&name);
        }
        self.host.hv.pdffont.gl_applied = items.len;
    }

    fn pdffont_lookup_fd_entry(&mut self, s: Span, slant: i64, extend: i64) -> i32 {
        let (name, tab) = (self.pdffont_bytes(s), self.v_pdffont.fd_tab);
        for i in 0..tab.len {
            let r = tab.get(&mut self.arena, i);
            if r.in_tree {
                let fm = self.pdffont_fm(r.fm);
                if fm.slant == slant && fm.extend == extend && span_eq(self.v_pdffont.pool, &self.arena, fm.ff_name, &name) { return i; }
            }
        }
        -1
    }

    fn pdffont_new_fd(&mut self, fm: i32, in_tree: bool) -> i32 {
        let rec = FdRec { fm, fd_objnum: 0, fn_objnum: 0, stem_v: 0, stem_v_set: false, all_glyphs: false, in_tree, _pad: 0 };
        let mut t = self.v_pdffont.fd_tab;
        self.arena_push(&mut t, rec);
        self.v_pdffont.fd_tab = t;
        t.len - 1
    }

    fn pdffont_preset_fontmetrics(&mut self, d: &mut FontDims, f: i32) {
        let fs = self.pdf_font_size[f];
        let angle = -ff::atan(self.get_slant(f) as f64 / 65536.0) * (180.0 / core::f64::consts::PI);
        d[ff::ITALIC_ANGLE_CODE].val = self.divide_scaled(angle as i64 as i32, fs, 3);
        let h = self.get_charheight(f, b'h' as i32); d[ff::ASCENT_CODE].val = self.divide_scaled(h, fs, 3);
        let cap = self.get_charheight(f, b'H' as i32); d[ff::CAPHEIGHT_CODE].val = self.divide_scaled(cap, fs, 3);
        let y = self.get_chardepth(f, b'y' as i32); d[ff::DESCENT_CODE].val = (-self.divide_scaled(y, fs, 3)).min(0);
        let dot = self.get_charwidth(f, b'.' as i32); d[ff::STEMV_CODE].val = self.divide_scaled(dot / 3, fs, 3);
        let x = self.get_x_height(f); d[ff::XHEIGHT_CODE].val = self.divide_scaled(x, fs, 3);
        d[ff::FONTBBOX1_CODE].val = 0;
        d[ff::FONTBBOX2_CODE].val = d[ff::DESCENT_CODE].val;
        let q = self.get_quad(f); d[ff::FONTBBOX3_CODE].val = self.divide_scaled(q, fs, 3);
        d[ff::FONTBBOX4_CODE].val = d[ff::CAPHEIGHT_CODE].val.max(d[ff::ASCENT_CODE].val);
        for k in d.iter_mut().take(ff::INT_KEYS_NUM) { k.set = true; }
    }

    fn pdffont_create_fontdescriptor(&mut self, fm_i: i32, fe: Option<i32>, f: i32, in_tree: bool) -> i32 {
        let fm = self.pdffont_fm(fm_i);
        let i = self.pdffont_new_fd(fm_i, in_tree);
        let mut fd = Fd {
            fontname: self.pdffont_bytes(if fm.ps_name.len >= 0 { fm.ps_name } else { fm.tfm_name }),
            fe, ..Fd::default()
        };
        let mut dims = fd.font_dim;
        self.pdffont_preset_fontmetrics(&mut dims, f);
        fd.font_dim = dims;
        self.host.hv.pdffont.fds.push(fd);
        i
    }

    fn pdffont_write_fontname(&mut self, fd: i32, key: Option<&[u8]>) {
        let d = &self.host.hv.pdffont.fds[fd as usize];
        let (name, tag) = (d.fontname.clone(), d.subset_tag);
        self.pdffont_pdf_puts(b"/");
        if let Some(k) = key { self.pdffont_pdf_printf(&[k, b" /"]); }
        if let Some(t) = tag { self.pdffont_pdf_printf(&[&t, b"+"]); }
        self.pdffont_pdf_printf(&[&name, b"\n"]);
    }

    fn pdffont_writet1(&mut self, i: i32, fd: &mut Fd, rec: &FdRec, fm: &FmRec) -> (i32, i32, i32) {
        let ff_name = self.pdffont_bytes(fm.ff_name);
        let Some(path) = self.pdffont_check_ff_exist(&ff_name, fm.is_truetype()) else {
            self.pdffont_set_cur_file_name(&ff_name);
            self.pdffont_fail(b"cannot open Type 1 font file for reading");
        };
        self.host.hv.pdffont.cur_file_name = Some(path.clone());
        let subsetted = fm.is_subsetted();
        let (open, close): (&[u8], &[u8]) = if subsetted { (b"<", b">") } else { (b"<<", b">>") };
        let oc_key = self.pdffont_t1_key(&path, fd, rec, fm);
        if let Some(key) = oc_key {
            self.host.hv.outcache.stats.fonts += 1;
            if let Some(hit) = self.host.hv.outcache.font_lookup(key) {
                let free = hit.tag.is_none_or(|t| !self.host.hv.pdffont.used_tags.contains(&t));
                if free && self.host.hv.pdffont.t1_carry.fits(&hit.carry) {
                    self.host.world.record_read(&path);
                    self.pdffont_tex_printf(&[open, &path]);
                    fd.ff_found = true;
                    self.host.hv.pdffont.t1_carry.apply(&hit.carry);
                    fd.font_dim = hit.dims; fd.gl_tree = hit.gl;
                    self.pdffont_tex_printf(&[close]);
                    self.host.hv.pdffont.cur_file_name = None;
                    fd.fontname = hit.fontname; fd.subset_tag = hit.tag;
                    if let Some(t) = hit.tag { self.host.hv.pdffont.used_tags.push(t); }
                    fd.builtin_glyph_names = hit.builtin;
                    self.host.hv.pdffont.fb.clear();
                    self.host.hv.outcache.stats.font_hits += 1;
                    return hit.lengths;
                }
                self.host.hv.outcache.font_refused();
            }
        }
        let Some(data) = self.session_font_file(&path) else { self.pdffont_fail(b"cannot open Type 1 font file for reading"); };
        self.pdffont_tex_printf(&[open, &path]);
        fd.ff_found = true;
        let mut out = core::mem::take(&mut self.host.hv.pdffont.fb); out.clear();
        let mut carry = core::mem::take(&mut self.host.hv.pdffont.t1_carry);
        let tags = core::mem::take(&mut self.host.hv.pdffont.used_tags);
        let preset = core::mem::take(&mut fd.fontname);
        let inp = ff::T1Input {
            font: &data, subsetted, all_glyphs: rec.all_glyphs, slant: fm.slant, extend: fm.extend,
            fontname: &preset, tx_codes: fd.tx_tree.as_ref(), used_tags: &tags, decrypt: crate::raw::eexec_decrypt,
        };
        let ahead = self.host.hv.pdffont.t1_ahead.clone().and_then(|a| {
            let _p = crate::prof_scope!("write_t1: taken from a job");
            let (job, d) = a.take(i)?;
            let same = job.path == path && d.data == *data && job.subsetted == inp.subsetted
                && job.all_glyphs == inp.all_glyphs && job.slant == inp.slant && job.extend == inp.extend
                && job.fontname == inp.fontname && job.tx.as_ref() == inp.tx_codes
                && job.dims == fd.font_dim && job.gl == fd.gl_tree;
            let o = d.result.ok().filter(|o| same && carry.fits_exact(&o.carry_use) && o.subset_tag.is_none_or(|t| !tags.contains(&t)))?;
            Some((o, d.dims, d.gl, d.out))
        });
        let r = match ahead {
            Some((mut o, dims, gl, made)) => {
                carry.rebase(&mut o.carry_use); carry.apply(&o.carry_use);
                fd.font_dim = dims; fd.gl_tree = gl; out = made;
                Ok(o)
            }
            None => {
                let _p = crate::prof_scope!("write_t1: parse and subset");
                ff::write_t1(&inp, &mut fd.font_dim, &mut fd.gl_tree, &mut carry, &mut out)
            }
        };
        self.host.hv.pdffont.t1_carry = carry;
        self.host.hv.pdffont.used_tags = tags;
        let o = r.unwrap_or_else(|e| self.pdffont_font_error(e));
        self.pdffont_warnings(&o.warnings);
        self.pdffont_tex_printf(&[close]);
        self.host.hv.pdffont.cur_file_name = None;
        if let Some(key) = oc_key.filter(|_| o.warnings.is_empty() && o.carry_use.reusable) {
            let hit = crate::outcache::FontHit {
                lengths: (o.length1, o.length2, o.length3), tag: o.subset_tag, fontname: o.fontname.clone(),
                dims: fd.font_dim, gl: fd.gl_tree.clone(), builtin: o.builtin_glyph_names.clone(), carry: o.carry_use.clone(),
            };
            self.host.hv.outcache.font_keep(key, &hit, out.len());
        }
        fd.fontname = o.fontname; fd.subset_tag = o.subset_tag;
        if let Some(t) = o.subset_tag { self.host.hv.pdffont.used_tags.push(t); }
        fd.builtin_glyph_names = o.builtin_glyph_names;
        self.host.hv.pdffont.fb = out;
        (o.length1, o.length2, o.length3)
    }

    fn pdffont_t1_key(&mut self, path: &[u8], fd: &Fd, rec: &FdRec, fm: &FmRec) -> Option<u128> {
        if !self.host.hv.outcache.on() || self.pdf_compress_level() <= 0 { return None; }
        let _p = crate::prof_scope!("outcache font key");
        let stamp = rstex_kpse::file_stamp(path);
        if !crate::outcache::stamp_settled(&stamp) { return None; }
        let mut stamp_bytes = Vec::with_capacity(40);
        for s in stamp { stamp_bytes.extend_from_slice(&s.to_le_bytes()); }
        let flags = [fm.is_subsetted() as u8, rec.all_glyphs as u8];
        let mut nums = [0u8; 16];
        nums[..8].copy_from_slice(&fm.slant.to_le_bytes());
        nums[8..].copy_from_slice(&fm.extend.to_le_bytes());
        let mut dims = Vec::with_capacity(fd.font_dim.len() * 5);
        for p in &fd.font_dim { dims.extend_from_slice(&p.val.to_le_bytes()); dims.push(p.set as u8); }
        let mut gl = Vec::with_capacity(256);
        for g in fd.gl_tree.iter() { gl.extend_from_slice(g); gl.push(0); }
        let tx: &[u8] = fd.tx_tree.as_ref().map_or(&[], |c| &c.0);
        Some(self.host.hv.outcache.font_key(&[path, &stamp_bytes, &flags, &nums, &fd.fontname, tx, &[fd.tx_tree.is_some() as u8], &gl, &dims]))
    }

    fn pdffont_writettf(&mut self, fd: &mut Fd, fm: &FmRec) -> i32 {
        let (ff_name, subsetted) = (self.pdffont_bytes(fm.ff_name), fm.is_subsetted());
        self.pdffont_set_cur_file_name(&ff_name);
        if subsetted && fd.fe.is_none() && !fm.is_subfont() { self.pdffont_fail(b"Subset TrueType must be a reencoded or a subfont"); }
        let Some(data) = self.pdffont_open_input(rstex_kpse::KPSE_TRUETYPE_FORMAT) else {
            self.pdffont_fail(b"cannot open TrueType font file for reading");
        };
        self.pdffont_cur_file_name_is_name_of_file();
        let shown = self.name_of_file_bytes();
        self.pdffont_tex_printf(&[if subsetted { b"<" } else { b"<<" }, &shown]);
        fd.ff_found = true;
        self.pdf_save_offset = self.pdf_offset();
        self.pdf_flush();
        let fe_names = fd.fe.map(|e| self.pdffont_fe_glyph_names_arc(e));
        let subfont = (fm.subfont > 0).then(|| self.v_pdffont.sf_tab.get(&mut self.arena, fm.subfont - 1).charcodes);
        let tfm_name = self.pdffont_bytes(fm.tfm_name);
        let mut out = core::mem::take(&mut self.host.hv.pdffont.fb); out.clear();
        let mut cmaps = core::mem::take(&mut self.host.hv.pdffont.cmaps);
        let tags = core::mem::take(&mut self.host.hv.pdffont.used_tags);
        let preset = core::mem::take(&mut fd.fontname);
        let mut tx = fd.tx_tree.unwrap_or_default();
        let inp = ff::TtfInput {
            font: &data, file_name: &shown, ff_name: &ff_name, tfm_name: &tfm_name, subsetted,
            fontname: &preset, fe_names: fe_names.as_deref(), subfont: subfont.as_ref(),
            pid: fm.pid, eid: fm.eid, write_ttf_glyph_names: fd.write_ttf_glyph_names, used_tags: &tags,
        };
        let r = ff::write_ttf(&inp, &mut fd.font_dim, &mut fd.gl_tree, &mut tx, &mut cmaps, &mut out);
        self.host.hv.pdffont.cmaps = cmaps; self.host.hv.pdffont.used_tags = tags;
        let o = r.unwrap_or_else(|e| self.pdffont_font_error(e));
        self.pdffont_warnings(&o.warnings);
        fd.tx_tree = Some(tx); fd.fontname = o.fontname; fd.subset_tag = o.subset_tag;
        if let Some(t) = o.subset_tag { self.host.hv.pdffont.used_tags.push(t); }
        self.pdffont_tex_printf(&[if subsetted { b">" } else { b">>" }]);
        self.host.hv.pdffont.cur_file_name = None;
        self.host.hv.pdffont.fb = out;
        o.length
    }

    fn pdffont_writeotf(&mut self, fd: &mut Fd, fm: &FmRec) {
        let ff_name = self.pdffont_bytes(fm.ff_name);
        self.pdffont_set_cur_file_name(&ff_name);
        if fm.is_subsetted() { self.pdffont_fail(b"OTF fonts must be included entirely"); }
        let Some(data) = self.pdffont_open_input(rstex_kpse::KPSE_OPENTYPE_FORMAT) else {
            self.pdffont_fail(b"cannot open OpenType font file for reading");
        };
        self.pdffont_cur_file_name_is_name_of_file();
        let shown = self.name_of_file_bytes();
        self.pdffont_tex_printf(&[b"<<", &shown]);
        fd.ff_found = true;
        let mut out = core::mem::take(&mut self.host.hv.pdffont.fb); out.clear();
        let warnings = ff::write_otf(&data, false, &mut fd.font_dim, &mut out).unwrap_or_else(|e| self.pdffont_font_error(e));
        self.pdffont_warnings(&warnings);
        self.pdffont_tex_printf(&[b">>"]);
        self.host.hv.pdffont.cur_file_name = None;
        self.host.hv.pdffont.fb = out;
    }

    fn pdffont_write_fontfile(&mut self, i: i32, fd: &mut Fd, rec: &FdRec, fm: &FmRec) {
        let mut lengths = (0, 0, 0);
        if fm.is_type1() { lengths = self.pdffont_writet1(i, fd, rec, fm); }
        else if fm.is_truetype() { lengths.0 = self.pdffont_writettf(fd, fm); }
        else if fm.is_opentype() { self.pdffont_writeotf(fd, fm); }
        if !fd.ff_found { return; }
        fd.ff_objnum = self.pdf_new_objnum();
        self.pdf_begin_dict(fd.ff_objnum, 0);
        if fm.is_type1() {
            let (mut ba, mut bb, mut bc) = ([0u8; 16], [0u8; 16], [0u8; 16]);
            self.pdffont_pdf_printf(&[
                b"/Length1 ", fmt_i32_buf(&mut ba, lengths.0), b"\n/Length2 ", fmt_i32_buf(&mut bb, lengths.1),
                b"\n/Length3 ", fmt_i32_buf(&mut bc, lengths.2), b"\n",
            ]);
        } else if fm.is_truetype() {
            let mut ba = [0u8; 16];
            self.pdffont_pdf_printf(&[b"/Length1 ", fmt_i32_buf(&mut ba, lengths.0), b"\n"]);
        } else if fm.is_opentype() {
            self.pdffont_pdf_puts(b"/Subtype /Type1C\n");
        }
        self.pdfout_next_stream_is_fontfile();
        self.pdf_begin_stream();
        let out = core::mem::take(&mut self.host.hv.pdffont.fb);
        self.pdfout_bytes(&out);
        self.host.hv.pdffont.fb = out;
        self.pdf_end_stream();
        self.host.hv.outcache.derived_written();
    }

    fn pdffont_write_fontdescriptor(&mut self, i: i32) {
        let mut rec = self.v_pdffont.fd_tab.get(&mut self.arena, i);
        let fm = self.pdffont_fm(rec.fm);
        if fm.is_fontfile() {
            let mut fd = core::mem::take(&mut self.host.hv.pdffont.fds[i as usize]);
            self.pdffont_write_fontfile(i, &mut fd, &rec, &fm);
            self.host.hv.pdffont.fds[i as usize] = fd;
        }
        if rec.fn_objnum != 0 {
            self.pdf_begin_obj(rec.fn_objnum, 1);
            self.pdffont_write_fontname(i, None);
            self.pdf_end_obj();
        }
        if rec.fd_objnum == 0 {
            rec.fd_objnum = self.pdf_new_objnum();
            self.v_pdffont.fd_tab.set(&mut self.arena, i, rec);
        }
        self.pdf_begin_dict(rec.fd_objnum, 1);
        self.pdffont_pdf_puts(b"/Type /FontDescriptor\n");
        self.pdffont_write_fontname(i, Some(b"FontName"));
        let (ps_name, tfm_name) = (self.pdffont_bytes_opt(fm.ps_name), self.pdffont_bytes(fm.tfm_name));
        let ff_found = self.host.hv.pdffont.fds[i as usize].ff_found;
        let (fd_flags, w) = ff::font_descriptor_flags(fm.fd_flags, ff_found, ps_name.as_deref(), &tfm_name, fm.is_std_t1font());
        if let Some(w) = w { self.pdffont_warn(&w); }
        let mut num = [0u8; 16];
        self.pdffont_pdf_printf(&[b"/Flags ", fmt_i32_buf(&mut num, fd_flags), b"\n"]);
        let ff_name = self.pdffont_bytes_opt(fm.ff_name).unwrap_or_default();
        let mut dims = self.host.hv.pdffont.fds[i as usize].font_dim;
        if let Some(w) = ff::fix_fontmetrics(&mut dims, &ff_name) { self.pdffont_warn(&w); }
        self.host.hv.pdffont.fds[i as usize].font_dim = dims;
        let mut b = Vec::with_capacity(160);
        ff::write_fontmetrics(&dims, &mut b);
        self.pdffont_pdf_puts(&b);
        if ff_found {
            if self.pdf_omit_charset() == 0 && fm.is_subsetted() && fm.is_type1() {
                let mut cs = Vec::with_capacity(512);
                for g in self.host.hv.pdffont.fds[i as usize].gl_tree.iter() {
                    cs.push(b'/');
                    cs.extend_from_slice(&g[..g.len().min(PRINTF_MAX - 1)]);
                }
                self.pdffont_pdf_puts(b"/CharSet (");
                self.pdffont_pdf_puts_long(&cs);
                self.pdffont_pdf_puts(b")\n");
            }
            let n = fmt_i32_buf(&mut num, self.host.hv.pdffont.fds[i as usize].ff_objnum);
            let key: Option<&[u8]> = if fm.is_type1() { Some(b"/FontFile ") } else if fm.is_truetype() { Some(b"/FontFile2 ") } else if fm.is_opentype() { Some(b"/FontFile3 ") } else { None };
            if let Some(k) = key { self.pdffont_pdf_printf(&[k, n, b" 0 R\n"]); }
        }
        self.pdf_end_dict();
    }

    fn pdffont_write_fontdescriptors(&mut self) {
        let tab = self.v_pdffont.fd_tab;
        let mut order: Vec<(Vec<u8>, i64, i64, i32)> = (0..tab.len).filter_map(|i| {
            let r = tab.get(&mut self.arena, i);
            r.in_tree.then(|| { let fm = self.pdffont_fm(r.fm); (self.pdffont_bytes(fm.ff_name), fm.slant, fm.extend, i) })
        }).collect();
        order.sort();
        self.pdffont_t1_ahead(&order);
        for (_, _, _, i) in order { self.pdffont_write_fontdescriptor(i); }
        self.host.hv.pdffont.t1_ahead = None;
    }

    fn pdffont_t1_ahead(&mut self, order: &[(Vec<u8>, i64, i64, i32)]) {
        if order.len() < 2 || self.session_on() || self.host.hv.outcache.has_derived() { return; }
        let asked: Option<usize> = platform::env_var(b"RSTEX_FONT_THREADS").and_then(|v| String::from_utf8_lossy(&v).parse().ok());
        if asked == Some(0) { return; }
        let mut jobs = Vec::new();
        for &(_, _, _, i) in order {
            let rec = self.v_pdffont.fd_tab.get(&mut self.arena, i);
            let fm = self.pdffont_fm(rec.fm);
            if !fm.is_fontfile() || !fm.is_type1() { continue; }
            let ff_name = self.pdffont_bytes(fm.ff_name);
            let Some(path) = self.pdffont_check_ff_exist(&ff_name, fm.is_truetype()) else { continue };
            let fd = &self.host.hv.pdffont.fds[i as usize];
            jobs.push(T1Job {
                fd: i, path, subsetted: fm.is_subsetted(), all_glyphs: rec.all_glyphs, slant: fm.slant, extend: fm.extend,
                fontname: fd.fontname.clone(), tx: fd.tx_tree, dims: fd.font_dim, gl: fd.gl_tree.clone(),
                state: std::sync::Mutex::new(T1JobState::Waiting),
            });
        }
        if jobs.len() < 2 { return; }
        let threads = asked.unwrap_or_else(|| (std::thread::available_parallelism().map_or(1, |n| n.get()) - 1).min(jobs.len() / 2))
            .min(T1_AHEAD_THREADS).min(jobs.len() - 1);
        let ahead = std::sync::Arc::new(T1Ahead { jobs, next: std::sync::atomic::AtomicUsize::new(1), done: std::sync::Condvar::new() });
        for _ in 0..threads {
            let a = ahead.clone();
            if std::thread::Builder::new().stack_size(1 << 18).spawn(move || a.work()).is_err() { break; }
        }
        self.host.hv.pdffont.t1_ahead = Some(ahead);
    }

    fn pdffont_write_fontdictionary(&mut self, mut fo: Fo) -> Fo {
        let fm = self.pdffont_fm(fo.fm);
        let tfm_name = self.pdffont_bytes(fm.tfm_name);
        if (self.fixed_gen_tounicode > 0 && !self.pdf_font_nobuiltin_tounicode[fo.tex_font]) || tfm_name == b"dummy-space" {
            if let Some(fe) = fo.fe {
                let names = self.pdffont_fe_glyph_names_arc(fe);
                let enc_span = self.v_pdffont.fe_tab.get(&mut self.arena, fe).name;
                let enc = self.pdffont_bytes(enc_span);
                fo.tounicode_objnum = self.pdffont_write_tounicode(&names, &tfm_name, Some(&enc));
            } else if fm.is_type1() {
                let Some(names) = self.host.hv.pdffont.fds[fo.fd as usize].builtin_glyph_names.take() else {
                    self.pdffont_fail(b"builtin glyph names is empty");
                };
                fo.tounicode_objnum = self.pdffont_write_tounicode(&names, &tfm_name, None);
                self.host.hv.pdffont.fds[fo.fd as usize].builtin_glyph_names = Some(names);
            }
        }
        self.pdf_begin_dict(fo.fo_objnum, 1);
        self.pdffont_pdf_puts(b"/Type /Font\n/Subtype /");
        if fm.is_type1() || fm.is_opentype() { self.pdffont_pdf_puts(b"Type1\n"); }
        else if fm.is_truetype() { self.pdffont_pdf_puts(b"TrueType\n"); }
        self.pdffont_write_fontname(fo.fd, Some(b"BaseFont"));
        let d = self.v_pdffont.fd_tab.get(&mut self.arena, fo.fd);
        let (mut ba, mut bb, mut bc) = ([0u8; 16], [0u8; 16], [0u8; 16]);
        self.pdffont_pdf_printf(&[b"/FontDescriptor ", fmt_i32_buf(&mut ba, d.fd_objnum), b" 0 R\n"]);
        self.pdffont_pdf_printf(&[
            b"/FirstChar ", fmt_i32_buf(&mut ba, fo.first_char), b"\n/LastChar ", fmt_i32_buf(&mut bb, fo.last_char),
            b"\n/Widths ", fmt_i32_buf(&mut bc, fo.cw_objnum), b" 0 R\n",
        ]);
        if fm.is_type1() || fm.is_opentype() {
            if let Some(fe) = fo.fe {
                let n = self.v_pdffont.fe_tab.get(&mut self.arena, fe).fe_objnum;
                if n != 0 { self.pdffont_pdf_printf(&[b"/Encoding ", fmt_i32_buf(&mut ba, n), b" 0 R\n"]); }
            }
        }
        if fo.tounicode_objnum != 0 {
            self.pdffont_pdf_printf(&[b"/ToUnicode ", fmt_i32_buf(&mut ba, fo.tounicode_objnum), b" 0 R\n"]);
        }
        if self.pdf_font_attr[fo.tex_font] != S_EMPTY {
            self.pdf_print(self.pdf_font_attr[fo.tex_font]);
            self.pdffont_pdf_puts(b"\n");
        }
        self.pdf_end_dict();
        fo
    }

    fn pdffont_write_fontdictionaries(&mut self) {
        let fos = core::mem::take(&mut self.host.hv.pdffont.fos);
        let mut keyed: Vec<(Vec<u8>, Fo)> = fos.into_iter().map(|fo| {
            let s = self.pdffont_fm(fo.fm).tfm_name;
            (self.pdffont_bytes(s), fo)
        }).collect();
        keyed.sort_by(|a, b| a.0.cmp(&b.0));
        for (_, fo) in keyed { let _ = self.pdffont_write_fontdictionary(fo); }
    }

    pub fn write_fontstuff(&mut self) {
        let _p = crate::prof_scope!("write_fontstuff");
        self.pdffont_fds_sync();
        self.pdffont_write_fontdescriptors();
        self.pdffont_write_fontencodings();
        self.pdffont_write_fontdictionaries();
    }

    fn pdffont_marked(&self, f: i32) -> CodeSet {
        CodeSet(core::array::from_fn(|i| self.pdf_char_used[f].at(i as i32) as u8))
    }

    fn pdffont_write_charwidth_array(&mut self, f: i32, first_char: i32, last_char: i32) -> i32 {
        let cw_objnum = self.pdf_new_objnum();
        self.pdf_begin_obj(cw_objnum, 1);
        self.pdffont_pdf_puts(b"[");
        let mut num = [0u8; 16];
        for i in first_char..=last_char {
            let w = self.get_charwidth(f, i);
            let w = self.divide_scaled(w, self.pdf_font_size[f], 4);
            self.pdffont_pdf_puts(fmt_i32_buf(&mut num, w / 10));
            if w % 10 != 0 { self.pdffont_pdf_printf(&[b".", fmt_i32_buf(&mut num, w % 10)]); }
            if i != last_char { self.pdffont_pdf_puts(b" "); }
        }
        self.pdffont_pdf_puts(b"]\n");
        self.pdf_end_obj();
        cw_objnum
    }

    fn pdffont_create_fontdictionary(&mut self, fm_i: i32, font_objnum: i32, f: i32) {
        self.pdffont_fds_sync();
        let (fm, marked) = (self.pdffont_fm(fm_i), self.pdffont_marked(f));
        let (first_char, last_char) = ff::get_char_range(&marked, self.font_bc[f], self.font_ec[f]);
        let fe = fm.is_reencoded().then(|| {
            let e = self.pdffont_get_fe_entry(fm.encname);
            if fm.is_type1() || fm.is_opentype() {
                let mut r = self.v_pdffont.fe_tab.get(&mut self.arena, e);
                if r.fe_objnum == 0 { r.fe_objnum = self.pdf_new_objnum(); }
                let mut tx = CodeSet(r.tx);
                ff::mark_chars(&mut tx, &marked, first_char, last_char);
                r.tx = tx.0;
                self.v_pdffont.fe_tab.set(&mut self.arena, e, r);
            }
            e
        });
        let (fd, cw_objnum) = if !fm.is_builtin() {
            let fd = if fm.is_type1() {
                let found = self.pdffont_lookup_fd_entry(fm.ff_name, fm.slant, fm.extend);
                if found < 0 { self.pdffont_create_fontdescriptor(fm_i, fe, f, true) } else { found }
            } else {
                self.pdffont_create_fontdescriptor(fm_i, fe, f, false)
            };
            let cw = self.pdffont_write_charwidth_array(f, first_char, last_char);
            if let Some(e) = fe {
                if fm.is_subsetted() {
                    let names = self.pdffont_fe_glyph_names_arc(e);
                    ff::mark_reenc_glyphs(&names, &marked, first_char, last_char, &mut self.host.hv.pdffont.fds[fd as usize].gl_tree);
                }
            }
            if fe.is_none() || !fm.is_type1() {
                let d = &mut self.host.hv.pdffont.fds[fd as usize];
                let mut tx = d.tx_tree.unwrap_or_default();
                ff::mark_chars(&mut tx, &marked, first_char, last_char);
                d.tx_tree = Some(tx);
                if fe.is_some() && fm.is_truetype() { d.write_ttf_glyph_names = true; }
            }
            if !fm.is_type1() { self.pdffont_write_fontdescriptor(fd); }
            (fd, cw)
        } else {
            let cw = self.pdffont_write_charwidth_array(f, first_char, last_char);
            let fd = self.pdffont_create_fontdescriptor(fm_i, fe, f, false);
            self.pdffont_write_fontdescriptor(fd);
            if !fm.is_std_t1font() {
                let ps = self.pdffont_bytes_opt(fm.ps_name).unwrap_or_default();
                let m = [b"font `".as_slice(), &ps, b"' is not a standard font; I suppose it is available to your PDF viewer then"].concat();
                self.pdffont_warn(&m);
            }
            (fd, cw)
        };
        let fo = Fo { fo_objnum: font_objnum, tex_font: f, fm: fm_i, fd, fe, cw_objnum, first_char, last_char, tounicode_objnum: 0 };
        if fm.is_type1() { self.host.hv.pdffont.fos.push(fo); } else { let _ = self.pdffont_write_fontdictionary(fo); }
    }

    pub(crate) fn pdffont_new_file(&mut self) {
        for f in FONT_BASE + 1..=self.font_ptr {
            if self.font_used[f] || self.pdf_font_num[f] != 0 {
                self.font_used[f] = false; self.pdf_font_num[f] = 0; self.pdf_char_used[f] = A([0; 32]);
            }
        }
        let fe = self.v_pdffont.fe_tab;
        for i in 0..fe.len {
            let mut r = fe.get(&mut self.arena, i);
            r.fe_objnum = 0; r.tx = [0; 32];
            fe.set(&mut self.arena, i, r);
        }
        self.v_pdffont.fd_tab.len = 0;
        self.v_pdffont.gl_items.len = 0;
        let h = &mut self.host.hv.pdffont;
        h.fos.clear(); h.fds.clear(); h.used_tags.clear(); h.gl_applied = 0;
    }

    pub(crate) fn pdffont_outline_source(&mut self, f: i32) -> Result<OutlineSource, String> {
        let name = String::from_utf8_lossy(self.str_pool.range(self.str_start[self.font_name[f]], self.str_start[self.font_name[f] + 1])).into_owned();
        if !self.isscalable(f) { return Err(format!("font {name} is not a Type 1 font")); }
        let fm = self.pdffont_fm(self.pdffont_fm_index(f));
        if !fm.is_type1() || fm.ff_name.len <= 0 { return Err(format!("font {name} is not a Type 1 font with a file")); }
        let ff_name = self.pdffont_bytes(fm.ff_name);
        let Some(path) = self.pdffont_check_ff_exist(&ff_name, false) else {
            return Err(format!("font file {} is not there", String::from_utf8_lossy(&ff_name)));
        };
        let Some(file) = self.session_font_file(&path) else {
            return Err(format!("font file {} cannot be read", String::from_utf8_lossy(&ff_name)));
        };
        let names = fm.is_reencoded().then(|| { let e = self.pdffont_get_fe_entry(fm.encname); self.pdffont_fe_glyph_names(e) });
        Ok(OutlineSource { path, file, names, slant: fm.slant, extend: fm.extend })
    }

    pub fn do_pdf_font(&mut self, font_objnum: i32, f: i32) {
        let _p = crate::prof_scope!("do_pdf_font");
        let (first, last) = ff::get_char_range(&self.pdffont_marked(f), self.font_bc[f], self.font_ec[f]);
        if first > last { return; }
        if !self.isscalable(f) {
            let fm = (self.pdf_font_map[f] != FM_DUMMY).then(|| self.pdffont_fm_index(f));
            self.pdffont_writet3(fm, font_objnum, f);
            return;
        }
        let i = self.pdffont_fm_index(f);
        self.pdffont_create_fontdictionary(i, font_objnum, f);
    }

    // ---- epdf.c ----

    pub fn pdffont_is_subsetable(&mut self, fm: i32) -> bool { self.pdffont_fm(fm).is_subsetted() }

    pub fn pdffont_epdf_create_fontdescriptor(&mut self, fm_i: i32, stem_v: i32) -> i32 {
        let mut fm = self.pdffont_fm(fm_i);
        let found = self.pdffont_lookup_fd_entry(fm.ff_name, fm.slant, fm.extend);
        if found >= 0 { return found; }
        fm.in_use = 1;
        self.v_pdffont.fm_tab.set(&mut self.arena, fm_i, fm);
        let i = self.pdffont_new_fd(fm_i, true);
        let mut r = self.v_pdffont.fd_tab.get(&mut self.arena, i);
        r.fd_objnum = self.pdf_new_objnum(); r.stem_v = stem_v; r.stem_v_set = true;
        self.v_pdffont.fd_tab.set(&mut self.arena, i, r);
        i
    }

    pub fn pdffont_get_fd_objnum(&mut self, fd: i32) -> i32 { self.v_pdffont.fd_tab.get(&mut self.arena, fd).fd_objnum }

    pub fn pdffont_get_fn_objnum(&mut self, fd: i32) -> i32 {
        let mut r = self.v_pdffont.fd_tab.get(&mut self.arena, fd);
        if r.fn_objnum == 0 { r.fn_objnum = self.pdf_new_objnum(); self.v_pdffont.fd_tab.set(&mut self.arena, fd, r); }
        r.fn_objnum
    }

    pub fn pdffont_epdf_mark_glyphs(&mut self, fd: i32, charset: &[u8]) {
        let space = |c: u8| matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 12);
        let mut b = 0;
        while b < charset.len() && space(charset[b]) { b += 1; }
        let mut s = b + 1;
        while s < charset.len() {
            let mut p = s;
            while p < charset.len() && charset[p] != b'/' && !space(charset[p]) { p += 1; }
            let name = self.pdffont_pool_add(&charset[s..p]);
            while p < charset.len() && space(charset[p]) { p += 1; }
            let mut t = self.v_pdffont.gl_items;
            self.arena_push(&mut t, GlItem { fd, name });
            self.v_pdffont.gl_items = t;
            s = p + 1;
        }
    }

    pub fn pdffont_embed_whole_font(&mut self, fd: i32) {
        let mut r = self.v_pdffont.fd_tab.get(&mut self.arena, fd);
        r.all_glyphs = true;
        self.v_pdffont.fd_tab.set(&mut self.arena, fd, r);
    }

    // ---- §705: HZ font expansion ----

    pub fn set_tag_code(&mut self, f: i32, c: i32, i: i32) {
        if !self.is_valid_char(f, c) { return; }
        let mut fixedi = abs(self.fix_int(i, -7, 0));
        let k = self.char_base[f] + c;
        for (bit, tag) in [(4, EXT_TAG), (2, LIST_TAG), (1, LIG_TAG)] {
            if fixedi >= bit {
                if self.char_tag(self.char_info(f, c)) == tag {
                    let v = self.op_byte(self.char_info(f, c)) - tag;
                    self.font_info[k].set_q2(v);
                }
                fixedi -= bit;
            }
        }
    }

    pub fn set_no_ligatures(&mut self, f: i32) {
        for c in self.font_bc[f]..=self.font_ec[f] {
            let ci = self.orig_char_info(f, c);
            if self.char_exists(ci) && self.char_tag(ci) == LIG_TAG {
                let (k, v) = (self.char_base[f] + c, self.op_byte(ci) - LIG_TAG);
                self.font_info[k].set_q2(v);
            }
        }
    }

    pub fn init_font_base(&mut self, v: i32) -> i32 {
        let i = self.pdf_get_mem(256);
        for j in 0..=255 { self.pdf_mem[i + j] = v; }
        i
    }

    font_code_setter!(set_lp_code, pdf_font_lp_base, 0, -1000, 1000);
    font_code_setter!(set_rp_code, pdf_font_rp_base, 0, -1000, 1000);
    pub fn set_ef_code(&mut self, f: i32, c: i32, i: i32) {
        if self.pdf_font_ef_base[f] == 0 { self.pdf_font_ef_base[f] = self.init_font_base(1000); }
        let v = self.fix_int(i, 0, 1000);
        self.pdf_mem[self.pdf_font_ef_base[f] + c] = v;
        self.v_pack.char_ex_epoch += 1;
    }
    font_code_setter!(set_kn_bs_code, pdf_font_kn_bs_base, 0, -1000, 1000);
    font_code_setter!(set_st_bs_code, pdf_font_st_bs_base, 0, -1000, 1000);
    font_code_setter!(set_sh_bs_code, pdf_font_sh_bs_base, 0, -1000, 1000);
    font_code_setter!(set_kn_bc_code, pdf_font_kn_bc_base, 0, -1000, 1000);
    font_code_setter!(set_kn_ac_code, pdf_font_kn_ac_base, 0, -1000, 1000);

    fn pdffont_node_char_font(&self, p: i32) -> Option<(i32, i32)> {
        if self.is_char_node(p) { Some((self.character(p), self.font(p))) }
        else if self.ty(p) == LIGATURE_NODE { let l = self.lig_char(p); Some((self.character(l), self.font(l))) }
        else { None }
    }

    pub fn adjust_interword_glue(&mut self, p: i32, g: i32) {
        if !(!self.is_char_node(g) && self.ty(g) == GLUE_NODE) {
            self.pdf_warning(b"adjust_interword_glue", b"g is not a glue", true, true);
            return;
        }
        if p == self.head() { return; }
        let cf = self.pdffont_node_char_font(p).or_else(|| {
            if self.ty(p) == KERN_NODE && self.subtype(p) == AUTO_KERN && self.save_tail != NULL {
                let mut r = self.save_tail;
                while self.link(r) != NULL && self.link(r) != p { r = self.link(r); }
                if self.link(r) == p { return self.pdffont_node_char_font(r); }
            }
            None
        });
        let Some((c, f)) = cf else { return };
        let (kn, st, sh) = (self.get_kn_bs_code(f, c), self.get_st_bs_code(f, c), self.get_sh_bs_code(f, c));
        if kn != 0 || st != 0 || sh != 0 {
            let q = self.new_spec(self.glue_ptr(g));
            self.delete_glue_ref(self.glue_ptr(g));
            let d = self.round_xn_over_d(self.quad(f), kn, 1000); self.set_width(q, self.width(q) + d);
            let d = self.round_xn_over_d(self.quad(f), st, 1000); self.set_stretch(q, self.stretch(q) + d);
            let d = self.round_xn_over_d(self.quad(f), sh, 1000); self.set_shrink(q, self.shrink(q) + d);
            self.set_glue_ptr(g, q);
        }
    }

    pub fn get_auto_kern(&mut self, f: i32, l: i32, r: i32) -> i32 {
        self.pdfassert(l >= 0 && r >= 0);
        if self.pdf_append_kern() <= 0 && self.pdf_prepend_kern() <= 0 { return NULL; }
        let mut tmp_w = 0;
        if self.pdf_append_kern() > 0 && l < NON_CHAR {
            let k = self.get_kn_ac_code(f, l);
            if k != 0 { tmp_w = self.round_xn_over_d(self.quad(f), k, 1000); }
        }
        if self.pdf_prepend_kern() > 0 && r < NON_CHAR {
            let k = self.get_kn_bc_code(f, r);
            if k != 0 { tmp_w += self.round_xn_over_d(self.quad(f), k, 1000); }
        }
        if tmp_w != 0 { let p = self.new_kern(tmp_w); self.set_subtype(p, AUTO_KERN); return p; }
        NULL
    }

    pub fn expand_font_name(&mut self, f: i32, e: i32) -> i32 {
        let old = self.selector;
        self.selector = NEW_STRING;
        self.print(self.font_name[f]);
        if e > 0 { self.print(b'+' as i32); }
        self.print_int(e);
        self.selector = old;
        self.make_string()
    }

    fn pdffont_copy_header(&mut self, k: i32, f: i32) {
        self.pdf_font_attr[k] = S_EMPTY;
        self.hyphen_char[k] = self.hyphen_char[f]; self.skew_char[k] = self.skew_char[f];
        self.font_bchar[k] = self.font_bchar[f]; self.font_false_bchar[k] = self.font_false_bchar[f];
        self.font_bc[k] = self.font_bc[f]; self.font_ec[k] = self.font_ec[f];
        self.font_size[k] = self.font_size[f]; self.font_dsize[k] = self.font_dsize[f];
        self.font_params[k] = self.font_params[f]; self.font_glue[k] = self.font_glue[f];
        self.bchar_label[k] = self.bchar_label[f];
    }

    fn pdffont_alloc_slot(&mut self) -> i32 {
        self.font_ptr += 1;
        if self.font_ptr >= self.font_max { self.overflow(b"maximum internal font number (font_max)", self.font_max); }
        self.font_ptr
    }

    fn pdffont_scale_info(&mut self, dst: i32, src: i32, n: i32, e: i32) {
        for i in 0..n {
            let v = self.round_xn_over_d(self.font_info[src + i].sc(), 1000 + e, 1000);
            self.font_info[dst + i].set_sc(v);
        }
    }

    pub fn auto_expand_font(&mut self, f: i32, e: i32) -> i32 {
        let k = self.pdffont_alloc_slot();
        self.pdffont_copy_header(k, f);
        self.font_name[k] = self.expand_font_name(f, e);
        self.font_area[k] = self.font_area[f];
        self.set_font_id_text(k, self.font_id_text(f));
        self.char_base[k] = self.char_base[f]; self.height_base[k] = self.height_base[f];
        self.depth_base[k] = self.depth_base[f]; self.lig_kern_base[k] = self.lig_kern_base[f];
        self.exten_base[k] = self.exten_base[f]; self.param_base[k] = self.param_base[f];
        let (nw, ni, nk) = (
            self.height_base[f] - self.width_base[f],
            self.lig_kern_base[f] - self.italic_base[f],
            self.exten_base[f] - (self.kern_base[f] + KERN_BASE_OFFSET),
        );
        if self.fmem_ptr + nw + ni + nk >= self.font_mem_size {
            self.overflow(b"number of words of font memory (font_mem_size)", self.font_mem_size);
        }
        self.width_base[k] = self.fmem_ptr;
        self.italic_base[k] = self.width_base[k] + nw;
        self.kern_base[k] = self.italic_base[k] + ni - KERN_BASE_OFFSET;
        self.fmem_ptr += nw + ni + nk;
        self.pdffont_scale_info(self.width_base[k], self.width_base[f], nw, e);
        self.pdffont_scale_info(self.italic_base[k], self.italic_base[f], ni, e);
        self.pdffont_scale_info(self.kern_base[k] + KERN_BASE_OFFSET, self.kern_base[f] + KERN_BASE_OFFSET, nk, e);
        k
    }

    pub fn copy_expand_params(&mut self, k: i32, f: i32, e: i32) {
        macro_rules! ensure_and_copy {
            ($($field:ident : $init:expr),+) => {
                $(if self.$field[f] == 0 { self.$field[f] = self.init_font_base($init); } self.$field[k] = self.$field[f];)+
            };
        }
        self.pdf_font_expand_ratio[k] = e;
        self.pdf_font_step[k] = self.pdf_font_step[f];
        self.pdf_font_auto_expand[k] = self.pdf_font_auto_expand[f];
        self.pdf_font_blink[k] = f;
        ensure_and_copy!(
            pdf_font_rp_base: 0, pdf_font_lp_base: 0, pdf_font_ef_base: 1000,
            pdf_font_kn_bs_base: 0, pdf_font_st_bs_base: 0, pdf_font_sh_bs_base: 0,
            pdf_font_kn_bc_base: 0, pdf_font_kn_ac_base: 0
        );
    }

    fn pdffont_has_area(&self, k: i32) -> bool {
        let s = self.font_area[k];
        self.str_pool.range(self.str_start[s], self.str_start[s + 1]) != NON_EXISTENT_PATH
    }

    pub fn tfm_lookup(&mut self, s: i32, fs: i32) -> i32 {
        for k in FONT_BASE + 1..=self.font_ptr {
            if self.pdffont_has_area(k) && self.str_eq_str(self.font_name[k], s) && (fs == 0 || self.font_size[k] == fs) {
                self.flush_str(s);
                return k;
            }
        }
        NULL_FONT
    }

    pub fn load_expand_font(&mut self, f: i32, e: i32) -> i32 {
        let s = self.expand_font_name(f, e);
        let mut k = self.tfm_lookup(s, self.font_size[f]);
        if k == NULL_FONT {
            k = if self.pdf_font_auto_expand[f] { self.auto_expand_font(f, e) }
                else { self.read_font_info(NULL_CS, s, S_EMPTY, self.font_size[f]) };
        }
        if k != NULL_FONT { self.copy_expand_params(k, f, e); }
        k
    }

    pub fn fix_expand_value(&mut self, f: i32, mut e: i32) -> i32 {
        if e == 0 { return 0; }
        let (neg, max_expand) = if e < 0 {
            e = -e; (true, -self.pdf_font_expand_ratio[self.pdf_font_shrink[f]])
        } else {
            (false, self.pdf_font_expand_ratio[self.pdf_font_stretch[f]])
        };
        if e > max_expand { e = max_expand; }
        else {
            let step = self.pdf_font_step[f];
            if e % step > 0 { e = step * self.round_xn_over_d(e, 1, step); }
        }
        if neg { -e } else { e }
    }

    pub fn get_expand_font(&mut self, f: i32, e: i32) -> i32 {
        let mut k = self.pdf_font_elink[f];
        while k != NULL_FONT {
            if self.pdf_font_expand_ratio[k] == e { return k; }
            k = self.pdf_font_elink[k];
        }
        k = self.load_expand_font(f, e);
        self.pdf_font_elink[k] = self.pdf_font_elink[f];
        self.pdf_font_elink[f] = k;
        self.pack_forget_subst_memo();
        k
    }

    pub fn expand_font(&mut self, f: i32, e: i32) -> i32 {
        if e == 0 { return f; }
        let e = self.fix_expand_value(f, e);
        if e == 0 { return f; }
        if self.pdf_font_elink[f] == NULL_FONT { self.pdf_error(b"font expansion", b"uninitialized pdf_font_elink"); }
        self.get_expand_font(f, e)
    }

    pub fn set_expand_params(&mut self, f: i32, auto_expand: bool, stretch_limit: i32, shrink_limit: i32, font_step: i32, expand_ratio: i32) {
        self.pack_forget_subst_memo();
        self.pdf_font_step[f] = font_step;
        self.pdf_font_auto_expand[f] = auto_expand;
        if stretch_limit > 0 { self.pdf_font_stretch[f] = self.get_expand_font(f, stretch_limit); }
        if shrink_limit > 0 { self.pdf_font_shrink[f] = self.get_expand_font(f, -shrink_limit); }
        if expand_ratio != 0 { self.pdf_font_expand_ratio[f] = expand_ratio; }
    }

    pub fn vf_expand_local_fonts(&mut self, f: i32) {
        self.pdfassert(self.pdf_font_type[f] == VIRTUAL_FONT_TYPE);
        for k in 0..self.vf_local_font_num[f] {
            let lf = self.vf_i_fnts[self.vf_default_font[f] + k];
            self.set_expand_params(
                lf, self.pdf_font_auto_expand[f], self.pdf_font_expand_ratio[self.pdf_font_stretch[f]],
                -self.pdf_font_expand_ratio[self.pdf_font_shrink[f]], self.pdf_font_step[f], self.pdf_font_expand_ratio[f],
            );
            if self.pdf_font_type[lf] == VIRTUAL_FONT_TYPE { self.vf_expand_local_fonts(lf); }
        }
    }

    pub fn read_expand_font(&mut self) {
        self.scan_font_ident();
        let f = self.cur_val;
        if f == NULL_FONT { self.pdf_error(b"font expansion", b"invalid font identifier"); }
        if self.pdf_font_blink[f] != NULL_FONT {
            self.pdf_error(b"font expansion", b"\\pdffontexpand cannot be used this way (the base font has been expanded)");
        }
        self.scan_optional_equals();
        self.scan_int(); let mut stretch_limit = self.fix_int(self.cur_val, 0, 1000);
        self.scan_int(); let mut shrink_limit = self.fix_int(self.cur_val, 0, 500);
        self.scan_int(); let font_step = self.fix_int(self.cur_val, 0, 100);
        if font_step == 0 { self.pdf_error(b"font expansion", b"invalid step"); }
        stretch_limit = (stretch_limit - stretch_limit % font_step).max(0);
        shrink_limit = (shrink_limit - shrink_limit % font_step).max(0);
        if stretch_limit == 0 && shrink_limit == 0 { self.pdf_error(b"font expansion", b"invalid limit(s)"); }
        let auto_expand = self.scan_keyword(b"autoexpand");
        if auto_expand { self.get_x_token(); if self.cur_cmd != SPACER { self.back_input(); } }
        if self.pdf_font_expand_ratio[f] != 0 {
            self.pdf_error(b"font expansion", b"this font has been expanded by another font so it cannot be used now");
        }
        if self.pdf_font_step[f] != 0 {
            if self.pdf_font_step[f] != font_step { self.pdf_error(b"font expansion", b"font has been expanded with different expansion step"); }
            if (self.pdf_font_stretch[f] == NULL_FONT && stretch_limit != 0)
                || (self.pdf_font_stretch[f] != NULL_FONT && self.pdf_font_expand_ratio[self.pdf_font_stretch[f]] != stretch_limit)
            { self.pdf_error(b"font expansion", b"font has been expanded with different stretch limit"); }
            if (self.pdf_font_shrink[f] == NULL_FONT && shrink_limit != 0)
                || (self.pdf_font_shrink[f] != NULL_FONT && -self.pdf_font_expand_ratio[self.pdf_font_shrink[f]] != shrink_limit)
            { self.pdf_error(b"font expansion", b"font has been expanded with different shrink limit"); }
            if self.pdf_font_auto_expand[f] != auto_expand { self.pdf_error(b"font expansion", b"font has been expanded with different auto expansion value"); }
        } else {
            if self.pdf_font_type[f] != NEW_FONT_TYPE && self.pdf_font_type[f] != VIRTUAL_FONT_TYPE {
                self.pdf_warning(b"font expansion", b"font should be expanded before its first use", true, true);
            }
            self.set_expand_params(f, auto_expand, stretch_limit, shrink_limit, font_step, 0);
            if self.pdf_font_type[f] == VIRTUAL_FONT_TYPE { self.vf_expand_local_fonts(f); }
        }
    }

    // ---- §706: letter-spacing & font copy ----

    pub fn letter_space_font(&mut self, u: i32, f: i32, e: i32) -> i32 {
        let k = self.read_font_info(u, self.font_name[f], S_EMPTY, self.font_size[f]);
        if self.scan_keyword(b"nolig") { self.set_no_ligatures(k); }
        let nw = self.height_base[k] - self.width_base[k];
        if self.quad(k) == 0 && self.quad(f) > 0 { let q = self.quad(f); self.set_param(QUAD_CODE, k, q); }
        if self.quad(k) == 0 { self.pdf_warning(b"\\letterspacefont", b"font has zero em size (\\fontdimen6)", true, true); }
        for i in 0..nw {
            let d = self.round_xn_over_d(self.quad(k), e, 1000);
            let v = self.font_info[self.width_base[k] + i].sc() + d;
            self.font_info[self.width_base[k] + i].set_sc(v);
        }
        self.str_room(self.length(self.font_name[k]) + 7);
        let old = self.selector;
        self.selector = NEW_STRING;
        self.print(self.font_name[k]);
        if e > 0 { self.print(b'+' as i32); }
        self.print_int(e); self.print_s(b"ls");
        self.selector = old;
        self.font_name[k] = self.make_string();
        self.allocvffnts();
        self.vf_e_fnts[self.vf_nf] = 0; self.vf_i_fnts[self.vf_nf] = f; self.vf_nf += 1;
        self.vf_local_font_num[k] = 1; self.vf_default_font[k] = self.vf_nf - 1; self.pdf_font_type[k] = VIRTUAL_FONT_TYPE;
        let (mut vf_z, mut vf_alpha) = (self.font_size[f] as i64, 16i64);
        while vf_z >= 0o40000000 { vf_z /= 2; vf_alpha += vf_alpha; }
        let vf_beta = 256 / vf_alpha;
        vf_alpha *= vf_z;
        let mut w = self.round_xn_over_d(self.quad(f), e, 2000) as i64;
        if w >= 0 { self.set_tmp_b0(0); } else { self.set_tmp_b0(255); w += vf_alpha; }
        let mut r = w * vf_beta;
        if vf_z == 0 { self.pdf_error(b"\\letterspacefont", b"font has zero size"); }
        self.set_tmp_b1((r / vf_z) as i32); r %= vf_z;
        if r == 0 { self.set_tmp_b2(0); } else { r *= 256; self.set_tmp_b2((r / vf_z) as i32); r %= vf_z; }
        if r == 0 { self.set_tmp_b3(0); } else { r *= 256; self.set_tmp_b3((r / vf_z) as i32); }
        self.vf_packet_base[k] = self.new_vf_packet(k);
        self.c = self.font_bc[k];
        let for_end = self.font_ec[k];
        while self.c <= for_end {
            self.str_room(12);
            let right = [RIGHT1 + 3, self.tmp_b0(), self.tmp_b1(), self.tmp_b2(), self.tmp_b3()];
            for b in right { self.append_char(b); }
            if self.c >= SET1 { self.append_char(SET1); }
            self.append_char(self.c);
            for b in right { self.append_char(b); }
            let s = self.make_string();
            self.storepacket(k, self.c, s);
            self.flush_str(s);
            self.c += 1;
        }
        k
    }

    fn pdffont_frozen_font_name(&mut self, u: i32) -> i32 {
        if u >= HASH_BASE { self.text(u) }
        else if u >= SINGLE_BASE { if u == NULL_CS { S_FONT } else { u - SINGLE_BASE } }
        else {
            let old = self.selector;
            self.selector = NEW_STRING;
            self.print_s(b"FONT"); self.print(u - ACTIVE_BASE);
            self.selector = old;
            self.str_room(1);
            self.make_string()
        }
    }

    fn pdffont_finish_font_def(&mut self, u: i32, t: i32, f: i32) {
        self.set_equiv(u, f);
        self.eqtb[FONT_ID_BASE + f] = self.eqtb[u];
        self.eq_flags_update(FONT_ID_BASE + f, self.eq_type(u));
        self.set_font_id_text(f, t);
    }

    pub fn new_letterspaced_font(&mut self, a: i32) {
        self.get_r_token();
        let (u, t) = (self.cur_cs, self.pdffont_frozen_font_name(self.cur_cs));
        self.define(a, u, SET_FONT, NULL_FONT);
        self.scan_optional_equals(); self.scan_font_ident();
        let k = self.cur_val;
        self.scan_int();
        let e = self.fix_int(self.cur_val, -1000, 1000);
        let f = self.letter_space_font(u, k, e);
        self.pdffont_finish_font_def(u, t, f);
    }

    pub fn is_letterspaced_font(&mut self, f: i32) -> bool {
        if self.pdf_font_type[f] != VIRTUAL_FONT_TYPE { return false; }
        let (j, mut i) = (self.str_start[self.font_name[f]], self.str_start[self.font_name[f] + 1] - 1);
        if self.str_pool.at(i - 1) != b'l' as i32 || self.str_pool.at(i) != b's' as i32 { return false; }
        i -= 2;
        while i >= j && (b'0' as i32..=b'9' as i32).contains(&self.str_pool.at(i)) { i -= 1; }
        i >= j && matches!(self.str_pool.at(i), x if x == b'+' as i32 || x == b'-' as i32)
    }

    pub fn copy_font_info(&mut self, f: i32) -> i32 {
        if self.pdf_font_expand_ratio[f] != 0 || self.pdf_font_step[f] != 0 {
            self.pdf_error(b"\\pdfcopyfont", b"cannot copy an expanded font");
        }
        if self.is_letterspaced_font(f) { self.pdf_error(b"\\pdfcopyfont", b"cannot copy a letterspaced font"); }
        let k = self.pdffont_alloc_slot();
        self.pdffont_copy_header(k, f);
        self.font_name[k] = self.font_name[f];
        if self.v_pdffont.non_existent_path == 0 {
            self.v_pdffont.non_existent_path = self.pdffont_make_tex_string(NON_EXISTENT_PATH);
        }
        self.font_area[k] = self.v_pdffont.non_existent_path;
        let (bc, ec) = (self.font_bc[f], self.font_ec[f]);
        self.char_base[k] = self.fmem_ptr - bc;
        self.width_base[k] = self.char_base[k] + ec + 1;
        self.height_base[k] = self.width_base[k] + (self.height_base[f] - self.width_base[f]);
        self.depth_base[k] = self.height_base[k] + (self.depth_base[f] - self.height_base[f]);
        self.italic_base[k] = self.depth_base[k] + (self.italic_base[f] - self.depth_base[f]);
        self.lig_kern_base[k] = self.italic_base[k] + (self.lig_kern_base[f] - self.italic_base[f]);
        self.kern_base[k] = self.lig_kern_base[k] + (self.kern_base[f] - self.lig_kern_base[f]);
        self.exten_base[k] = self.kern_base[k] + (self.exten_base[f] - self.kern_base[f]);
        self.param_base[k] = self.exten_base[k] + (self.param_base[f] - self.exten_base[f]);
        let lf = (self.param_base[f] - self.char_base[f]) + self.font_params[f] + 1;
        if self.fmem_ptr + lf >= self.font_mem_size {
            self.overflow(b"number of words of font memory (font_mem_size)", self.font_mem_size);
        }
        for i in 0..lf { self.font_info[self.char_base[k] + bc + i] = self.font_info[self.char_base[f] + bc + i]; }
        self.fmem_ptr += lf;
        k
    }

    pub fn make_font_copy(&mut self, a: i32) {
        self.get_r_token();
        let (u, t) = (self.cur_cs, self.pdffont_frozen_font_name(self.cur_cs));
        self.define(a, u, SET_FONT, NULL_FONT);
        self.scan_optional_equals(); self.scan_font_ident();
        let f = self.copy_font_info(self.cur_val);
        self.pdffont_finish_font_def(u, t, f);
    }

    // ---- §710-719: VF file reading ----

    pub fn vf_error(&mut self, filename: i32, msg: &[u8]) {
        self.str_room(self.length(filename) + 3);
        let old = self.selector;
        self.selector = NEW_STRING;
        self.print(filename); self.print_s(b".vf");
        let s = self.make_string();
        self.selector = old;
        let t = self.str_pool.range(self.str_start[s], self.str_start[s + 1]).to_vec();
        self.pdf_error(&t, msg);
    }

    pub fn vf_byte(&mut self) -> i32 {
        let i = self.getc(VF_FILE);
        if i < 0 { self.pdf_error(b"vf", b"unexpected EOF or error"); }
        i
    }

    pub fn vf_read_signed(&mut self, mut k: i32) -> i32 {
        self.pdfassert(k > 0 && k <= 4);
        let mut i = self.vf_byte();
        if i >= 128 { i -= 256; }
        while k > 1 { i = i * 256 + self.vf_byte(); k -= 1; }
        i
    }

    pub fn vf_read_unsigned(&mut self, mut k: i32) -> i32 {
        self.pdfassert(k > 0 && k <= 4);
        let mut i = self.vf_byte();
        if k == 4 && i >= 128 { self.vf_error(self.font_name[self.f], b"number too big"); }
        while k > 1 { i = i * 256 + self.vf_byte(); k -= 1; }
        i
    }

    pub fn vf_local_font_warning(&mut self, f: i32, k: i32, s: &[u8]) {
        self.print_nl_s(s); self.print_s(b" in local font "); self.print(self.font_name[k]);
        self.print_s(b" in virtual font "); self.print(self.font_name[f]); self.print_s(b".vf ignored.");
    }

    pub fn vf_def_font(&mut self, f: i32) -> i32 {
        let cs = FourQuarters { b0: self.vf_byte(), b1: self.vf_byte(), b2: self.vf_byte(), b3: self.vf_byte() };
        let v = self.vf_read_signed(4);
        let fs = self.store_scaled_f(v, self.font_size[f]);
        let ds = self.vf_read_signed(4) / 0o20;
        let v = self.vf_byte(); self.set_tmp_b0(v);
        let v = self.vf_byte(); self.set_tmp_b1(v);
        while self.tmp_b0() > 0 { self.set_tmp_b0(self.tmp_b0() - 1); let _ = self.vf_byte(); }
        self.str_room(self.tmp_b1());
        while self.tmp_b1() > 0 { self.set_tmp_b1(self.tmp_b1() - 1); let v = self.vf_byte(); self.append_char(v); }
        let s = self.make_string();
        let mut k = self.tfm_lookup(s, fs);
        if k == NULL_FONT { k = self.read_font_info(NULL_CS, s, S_EMPTY, fs); }
        if k != NULL_FONT {
            let fc = self.font_check[k];
            if (cs.b0 | cs.b1 | cs.b2 | cs.b3) != 0 && (fc.b0 | fc.b1 | fc.b2 | fc.b3) != 0
                && (cs.b0 != fc.b0 || cs.b1 != fc.b1 || cs.b2 != fc.b2 || cs.b3 != fc.b3)
            { self.vf_local_font_warning(f, k, b"checksum mismatch"); }
            if ds != self.font_dsize[k] { self.vf_local_font_warning(f, k, b"design size mismatch"); }
            if self.pdf_font_step[f] != 0 {
                self.set_expand_params(
                    k, self.pdf_font_auto_expand[f], self.pdf_font_expand_ratio[self.pdf_font_stretch[f]],
                    -self.pdf_font_expand_ratio[self.pdf_font_shrink[f]], self.pdf_font_step[f], self.pdf_font_expand_ratio[f],
                );
            }
        }
        k
    }

    pub fn do_vf(&mut self, f: i32) {
        const SET4: i32 = SET1 + 3; const PUT4: i32 = PUT1 + 3; const RIGHT4: i32 = RIGHT1 + 3;
        const W4: i32 = W1 + 3; const X4: i32 = X1 + 3; const DOWN4: i32 = DOWN1 + 3;
        const Y4: i32 = Y1 + 3; const Z4: i32 = Z1 + 3; const XXX4: i32 = XXX1 + 3;

        self.pdf_font_type[f] = REAL_FONT_TYPE;
        if (self.session_library_only() && self.isscalable(f)) || self.auto_expand_vf(f) { return; }
        let mut stack_level = 0;
        self.pack_file_name(self.font_name[f], S_EMPTY, S_DOT_VF);
        if !self.vf_b_open_in(VF_FILE) { return; }
        if self.vf_byte() != PRE { self.vf_error(self.font_name[f], b"PRE command expected"); }
        if self.vf_byte() != VF_ID { self.vf_error(self.font_name[f], b"wrong id byte"); }
        let mut cmd_length = self.vf_byte();
        for _ in 0..cmd_length { let _ = self.vf_byte(); }
        let (b0, b1, b2, b3) = (self.vf_byte(), self.vf_byte(), self.vf_byte(), self.vf_byte());
        self.set_tmp_b0(b0); self.set_tmp_b1(b1); self.set_tmp_b2(b2); self.set_tmp_b3(b3);
        let fc = self.font_check[f];
        if (b0 | b1 | b2 | b3) != 0 && (fc.b0 | fc.b1 | fc.b2 | fc.b3) != 0
            && (b0 != fc.b0 || b1 != fc.b1 || b2 != fc.b2 || b3 != fc.b3)
        {
            self.print_nl_s(b"checksum mismatch in font "); self.print(self.font_name[f]); self.print_s(b".vf ignored");
        }
        if self.vf_read_signed(4) / 0o20 != self.font_dsize[f] {
            self.print_nl_s(b"design size mismatch in font "); self.print(self.font_name[f]); self.print_s(b".vf ignored");
        }
        self.update_terminal();
        let (mut cmd, save_vf_nf) = (self.vf_byte(), self.vf_nf);
        while (FNT_DEF1..=FNT_DEF1 + 3).contains(&cmd) {
            self.allocvffnts();
            self.vf_e_fnts[self.vf_nf] = self.vf_read_unsigned(cmd - FNT_DEF1 + 1);
            self.vf_i_fnts[self.vf_nf] = self.vf_def_font(f);
            self.vf_nf += 1;
            cmd = self.vf_byte();
        }
        self.vf_default_font[f] = save_vf_nf;
        self.vf_local_font_num[f] = self.vf_nf - save_vf_nf;
        self.vf_packet_base[f] = self.new_vf_packet(f);
        while cmd <= LONG_CHAR {
            let (mut packet_length, cc, tfm_width) = if cmd == LONG_CHAR {
                let pl = self.vf_read_unsigned(4);
                let cc = self.vf_read_unsigned(4);
                if !self.is_valid_char(f, cc) { self.vf_error(self.font_name[f], b"invalid character code"); }
                let v = self.vf_read_signed(4);
                (pl, cc, self.store_scaled_f(v, self.font_size[f]))
            } else {
                let cc = self.vf_byte();
                if !self.is_valid_char(f, cc) { self.vf_error(self.font_name[f], b"invalid character code"); }
                let v = self.vf_read_unsigned(3);
                (cmd, cc, self.store_scaled_f(v, self.font_size[f]))
            };
            if packet_length < 0 { self.vf_error(self.font_name[f], b"negative packet length"); }
            if packet_length > VF_MAX_PACKET_LENGTH { self.vf_error(self.font_name[f], b"packet length too long"); }
            if tfm_width != self.char_width(f, self.char_info(f, cc)) {
                self.print_nl_s(b"character width mismatch in font "); self.print(self.font_name[f]); self.print_s(b".vf ignored");
            }
            self.str_room(packet_length);
            while packet_length > 0 {
                cmd = self.vf_byte();
                packet_length -= 1;
                if (SET_CHAR_0..=SET_CHAR_0 + 127).contains(&cmd) {
                    cmd_length = 0;
                } else if (FNT_NUM_0..=FNT_NUM_0 + 63).contains(&cmd) || (FNT1..=FNT1 + 3).contains(&cmd) {
                    let k = if cmd >= FNT1 { packet_length -= cmd - FNT1 + 1; self.vf_read_unsigned(cmd - FNT1 + 1) } else { cmd - FNT_NUM_0 };
                    if k >= 256 { self.vf_error(self.font_name[f], b"too many local fonts"); }
                    let mut n = 0;
                    while n < self.vf_local_font_num[f] && self.vf_e_fnts[self.vf_default_font[f] + n] != k { n += 1; }
                    if n == self.vf_local_font_num[f] { self.vf_error(self.font_name[f], b"undefined local font"); }
                    if k <= 63 { self.append_char(FNT_NUM_0 + k); } else { self.append_char(FNT1); self.append_char(k); }
                    cmd_length = 0; cmd = NOP;
                } else {
                    match cmd {
                        SET_RULE | PUT_RULE => cmd_length = 8,
                        SET1..=SET4 => cmd_length = cmd - SET1 + 1,
                        PUT1..=PUT4 => cmd_length = cmd - PUT1 + 1,
                        RIGHT1..=RIGHT4 => cmd_length = cmd - RIGHT1 + 1,
                        W1..=W4 => cmd_length = cmd - W1 + 1,
                        X1..=X4 => cmd_length = cmd - X1 + 1,
                        DOWN1..=DOWN4 => cmd_length = cmd - DOWN1 + 1,
                        Y1..=Y4 => cmd_length = cmd - Y1 + 1,
                        Z1..=Z4 => cmd_length = cmd - Z1 + 1,
                        XXX1..=XXX4 => {
                            cmd_length = self.vf_read_unsigned(cmd - XXX1 + 1);
                            packet_length -= cmd - XXX1 + 1;
                            if cmd_length > VF_MAX_PACKET_LENGTH { self.vf_error(self.font_name[f], b"packet length too long"); }
                            if cmd_length < 0 { self.vf_error(self.font_name[f], b"string of negative length"); }
                            self.append_char(XXX1); self.append_char(cmd_length);
                            cmd = NOP;
                        }
                        W0 | X0 | Y0 | Z0 | NOP => cmd_length = 0,
                        PUSH => {
                            cmd_length = 0;
                            if stack_level == VF_STACK_SIZE { self.overflow(b"virtual font stack size", VF_STACK_SIZE); }
                            stack_level += 1;
                        }
                        POP => {
                            cmd_length = 0;
                            if stack_level == 0 { self.vf_error(self.font_name[f], b"more POPs than PUSHs in character"); }
                            stack_level -= 1;
                        }
                        _ => self.vf_error(self.font_name[f], b"improver DVI command"),
                    }
                }
                if cmd != NOP { self.append_char(cmd); }
                packet_length -= cmd_length;
                while cmd_length > 0 { cmd_length -= 1; let v = self.vf_byte(); self.append_char(v); }
            }
            if stack_level != 0 { self.vf_error(self.font_name[f], b"more PUSHs than POPs in character packet"); }
            if packet_length != 0 { self.vf_error(self.font_name[f], b"invalid packet length or DVI command in packet"); }
            let s = self.make_string();
            self.storepacket(f, cc, s);
            self.flush_str(s);
            cmd = self.vf_byte();
        }
        if cmd != POST { self.vf_error(self.font_name[f], b"POST command expected"); }
        self.b_close(VF_FILE);
        self.pdf_font_type[f] = VIRTUAL_FONT_TYPE;
    }

    pub fn pdf_check_vf_cur_val(&mut self) {
        let f = self.cur_val;
        self.do_vf(f);
        if self.pdf_font_type[f] == VIRTUAL_FONT_TYPE { self.pdf_error(b"font", b"command cannot be used with virtual font"); }
    }

    pub fn auto_expand_vf(&mut self, f: i32) -> bool {
        if !self.pdf_font_auto_expand[f] || self.pdf_font_blink[f] == NULL_FONT { return false; }
        let bf = self.pdf_font_blink[f];
        if self.pdf_font_type[bf] == NEW_FONT_TYPE { self.do_vf(bf); }
        if self.pdf_font_type[bf] != VIRTUAL_FONT_TYPE { return false; }
        let e = self.pdf_font_expand_ratio[f];
        for k in 0..self.vf_local_font_num[bf] {
            let lf = self.vf_default_font[bf] + k;
            self.allocvffnts();
            self.vf_e_fnts[self.vf_nf] = self.vf_e_fnts[lf];
            self.vf_i_fnts[self.vf_nf] = self.auto_expand_font(self.vf_i_fnts[lf], e);
            self.copy_expand_params(self.vf_i_fnts[self.vf_nf], self.vf_i_fnts[lf], e);
            self.vf_nf += 1;
        }
        self.vf_packet_base[f] = self.vf_packet_base[bf];
        self.vf_local_font_num[f] = self.vf_local_font_num[bf];
        self.vf_default_font[f] = self.vf_nf - self.vf_local_font_num[f];
        self.pdf_font_type[f] = VIRTUAL_FONT_TYPE;
        true
    }

    // ---- §725-726: VF packet execution ----

    pub fn packet_read_signed(&mut self, mut k: i32) -> i32 {
        self.pdfassert(k > 0 && k <= 4);
        let mut i = self.packet_byte();
        if i >= 128 { i -= 256; }
        while k > 1 { i = i * 256 + self.packet_byte(); k -= 1; }
        i
    }

    pub fn packet_read_unsigned(&mut self, mut k: i32) -> i32 {
        self.pdfassert(k > 0 && k <= 4);
        let mut i = self.packet_byte();
        if k == 4 && i >= 128 { self.vf_error(self.font_name[self.f], b"number too big"); }
        while k > 1 { i = i * 256 + self.packet_byte(); k -= 1; }
        i
    }

    pub fn packet_scaled(&mut self, k: i32, fs: i32) -> i32 { let v = self.packet_read_signed(k); self.store_scaled_f(v, fs) }

    pub fn do_vf_packet(&mut self, vf_f: i32, mut c: i32) {
        const SET4: i32 = SET1 + 3; const PUT4: i32 = PUT1 + 3; const RIGHT4: i32 = RIGHT1 + 3;
        const W4: i32 = W1 + 3; const X4: i32 = X1 + 3; const DOWN4: i32 = DOWN1 + 3;
        const Y4: i32 = Y1 + 3; const Z4: i32 = Z1 + 3; const XXX4: i32 = XXX1 + 3;

        self.vf_cur_s += 1;
        if self.vf_cur_s > VF_MAX_RECURSION { self.overflow(b"max level recursion of virtual fonts", VF_MAX_RECURSION); }
        let (save_cur_v, save_cur_h) = (self.cur_v, self.cur_h);
        self.push_packet_state();
        self.start_packet(vf_f, c);
        let save_packet_font = self.v_pdfout.packet_font;
        self.v_pdfout.packet_font = vf_f;
        let mut f = self.vf_i_fnts[self.vf_default_font[vf_f]];
        let (mut w, mut x, mut y, mut z) = (0, 0, 0, 0);
        while self.vf_packet_length > 0 {
            let cmd = self.packet_byte();
            let char_move: bool;
            'continue_: {
                'do_char: {
                    if (SET_CHAR_0..=SET_CHAR_0 + 127).contains(&cmd) {
                        if !self.is_valid_char(f, cmd) { self.char_warning(f, cmd); break 'continue_; }
                        c = cmd; char_move = true; break 'do_char;
                    } else if (FNT_NUM_0..=FNT_NUM_0 + 63).contains(&cmd) || cmd == FNT1 {
                        let k = if cmd == FNT1 { self.packet_byte() } else { cmd - FNT_NUM_0 };
                        let mut n = 0;
                        while n < self.vf_local_font_num[vf_f] && self.vf_e_fnts[self.vf_default_font[vf_f] + n] != k { n += 1; }
                        if n == self.vf_local_font_num[vf_f] { self.pdf_error(b"vf", b"local font not found"); }
                        f = self.vf_i_fnts[self.vf_default_font[vf_f] + n];
                    } else {
                        match cmd {
                            PUSH => {
                                let p = self.vf_stack_ptr;
                                self.vf_stack[p] = VfStackRecord { stack_h: self.cur_h, stack_v: self.cur_v, stack_w: w, stack_x: x, stack_y: y, stack_z: z };
                                self.vf_stack_ptr += 1;
                            }
                            POP => {
                                self.vf_stack_ptr -= 1;
                                let s = self.vf_stack[self.vf_stack_ptr];
                                self.cur_h = s.stack_h; self.cur_v = s.stack_v; w = s.stack_w; x = s.stack_x; y = s.stack_y; z = s.stack_z;
                            }
                            SET1..=SET4 | PUT1..=PUT4 => {
                                let (v, mv) = if (SET1..=SET1 + 3).contains(&cmd) {
                                    (self.packet_read_unsigned(cmd - SET1 + 1), true)
                                } else {
                                    (self.packet_read_unsigned(cmd - PUT1 + 1), false)
                                };
                                self.set_tmp_int(v);
                                if !self.is_valid_char(f, v) { self.char_warning(f, v); break 'continue_; }
                                c = v; char_move = mv; break 'do_char;
                            }
                            SET_RULE | PUT_RULE => {
                                self.rule_ht = self.packet_scaled(4, self.font_size[vf_f]);
                                self.rule_wd = self.packet_scaled(4, self.font_size[vf_f]);
                                if self.rule_wd > 0 && self.rule_ht > 0 {
                                    self.pdf_set_rule(self.cur_h, self.cur_v, self.rule_wd, self.rule_ht);
                                    if cmd == SET_RULE { self.cur_h += self.rule_wd; }
                                }
                            }
                            RIGHT1..=RIGHT4 => self.cur_h += self.packet_scaled(cmd - RIGHT1 + 1, self.font_size[vf_f]),
                            W0 | W1..=W4 => { if cmd > W0 { w = self.packet_scaled(cmd - W0, self.font_size[vf_f]); } self.cur_h += w; }
                            X0 | X1..=X4 => { if cmd > X0 { x = self.packet_scaled(cmd - X0, self.font_size[vf_f]); } self.cur_h += x; }
                            DOWN1..=DOWN4 => self.cur_v += self.packet_scaled(cmd - DOWN1 + 1, self.font_size[vf_f]),
                            Y0 | Y1..=Y4 => { if cmd > Y0 { y = self.packet_scaled(cmd - Y0, self.font_size[vf_f]); } self.cur_v += y; }
                            Z0 | Z1..=Z4 => { if cmd > Z0 { z = self.packet_scaled(cmd - Z0, self.font_size[vf_f]); } self.cur_v += z; }
                            XXX1..=XXX4 => {
                                let v = self.packet_read_unsigned(cmd - XXX1 + 1);
                                self.set_tmp_int(v);
                                self.str_room(v);
                                while self.tmp_int() > 0 {
                                    self.set_tmp_int(self.tmp_int() - 1);
                                    let b = self.packet_byte();
                                    self.append_char(b);
                                }
                                let s = self.make_string();
                                self.literal(s, SCAN_SPECIAL, false);
                                self.flush_str(s);
                            }
                            _ => self.pdf_error(b"vf", b"invalid DVI command"),
                        }
                    }
                    break 'continue_;
                }
                if self.is_valid_char(f, c) { self.output_one_char(f, c); } else { self.char_warning(f, c); }
                if char_move { self.cur_h += self.char_width(f, self.char_info(f, c)); }
            }
        }
        self.v_pdfout.packet_font = save_packet_font;
        self.pop_packet_state();
        self.cur_v = save_cur_v; self.cur_h = save_cur_h;
        self.vf_cur_s -= 1;
    }

    // ---- vfpacket.c ----

    pub fn new_vf_packet(&mut self, f: i32) -> i32 {
        let n = self.font_ec[f] - self.font_bc[f] + 1;
        let mut pack = self.v_pdffont.vf_pack;
        let first = pack.len;
        for _ in 0..n { self.arena_push(&mut pack, Span { off: 0, len: 0 }); }
        self.v_pdffont.vf_pack = pack;
        let mut t = self.v_pdffont.vf_tab;
        self.arena_push(&mut t, VfEnt { first, n });
        self.v_pdffont.vf_tab = t;
        t.len - 1
    }

    pub fn storepacket(&mut self, f: i32, c: i32, s: i32) {
        let (a, l) = (self.str_start[s], self.str_start[s + 1] - self.str_start[s]);
        self.pdffont_pool_room(l);
        let mut pool = self.v_pdffont.pool;
        let off = pool.len;
        for k in 0..l { pool.push_within_cap(&mut self.arena, self.str_pool[a + k]); }
        self.v_pdffont.pool = pool;
        let e = self.v_pdffont.vf_tab.get(&mut self.arena, self.vf_packet_base[f]);
        self.v_pdffont.vf_pack.set(&mut self.arena, e.first + c - self.font_bc[f], Span { off, len: l });
    }

    pub fn start_packet(&mut self, f: i32, c: i32) {
        let e = self.v_pdffont.vf_tab.get(&mut self.arena, self.vf_packet_base[f]);
        let p = self.v_pdffont.vf_pack.get(&mut self.arena, e.first + c - self.font_bc[f]);
        self.v_pdffont.packet_data_ptr = p.off;
        self.vf_packet_length = p.len;
    }

    #[inline]
    pub fn packet_byte(&mut self) -> i32 {
        self.vf_packet_length -= 1;
        let b = self.v_pdffont.pool.get(&mut self.arena, self.v_pdffont.packet_data_ptr);
        self.v_pdffont.packet_data_ptr += 1;
        b as i32
    }

    pub fn push_packet_state(&mut self) {
        let p = self.v_pdffont.packet_stack_ptr;
        self.v_pdffont.packet_stack[p] = [self.v_pdffont.packet_data_ptr, self.vf_packet_length];
        self.v_pdffont.packet_stack_ptr = p + 1;
    }

    pub fn pop_packet_state(&mut self) {
        if self.v_pdffont.packet_stack_ptr == 0 { self.pdffont_fail(b"packet stack empty, impossible to pop"); }
        self.v_pdffont.packet_stack_ptr -= 1;
        let [ptr, len] = self.v_pdffont.packet_stack[self.v_pdffont.packet_stack_ptr];
        self.v_pdffont.packet_data_ptr = ptr;
        self.vf_packet_length = len;
    }

    pub fn allocvffnts(&mut self) {
        if self.vf_nf >= FONT_CAP as i32 { self.overflow(b"virtual font local fonts", FONT_CAP as i32); }
    }

    font_code_getter!(get_kn_bs_code, pdf_font_kn_bs_base);
    font_code_getter!(get_st_bs_code, pdf_font_st_bs_base);
    font_code_getter!(get_sh_bs_code, pdf_font_sh_bs_base);
    font_code_getter!(get_kn_bc_code, pdf_font_kn_bc_base);
    font_code_getter!(get_kn_ac_code, pdf_font_kn_ac_base);
}

fn fmt_i32_buf(buf: &mut [u8; 16], v: i32) -> &[u8] {
    let (mut u, mut i) = (v.unsigned_abs(), buf.len());
    loop { i -= 1; buf[i] = b'0' + (u % 10) as u8; u /= 10; if u == 0 { break; } }
    if v < 0 { i -= 1; buf[i] = b'-'; }
    &buf[i..]
}

fn int_bytes(v: i32) -> Vec<u8> { v.to_string().into_bytes() }
