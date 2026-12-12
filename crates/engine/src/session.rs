//! Engine session interface for the `commute` CLI: renders diagrams to cropped PDFs and SVGs via the native path.
#![forbid(unsafe_code)]
#![deny(unreachable_patterns, unused_variables)]
#![allow(non_snake_case, unused_mut, unused_imports)]

use crate::access::*;
use crate::consts::*;
use crate::host::*;
use crate::native::CD_ARMED;
use crate::raw::*;
use crate::state::*;
use commute::svg::{self, SvgText};
use commute::{BoxRef, Color, Diagram, Matrix, Pt};
use rstex_fontfile::{GlyphNames, OutlineSeg, T1Outlines};
use std::rc::Rc;

pub const SESSION_CS: &[u8] = b"commutesession";
const BOX_CS: &[u8] = b"commutebox";

pub struct Job { pub body: Vec<u8>, pub out: Vec<u8>, pub line: i32 }

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome { Pending, Written, Declined(String), Failed(String), NoSvg(String), Unwritable(String) }

pub struct Config {
    pub jobs: Vec<Job>,
    pub pdf: bool,
    pub svg: bool,
    pub print_box: bool,
    pub library_only: bool,
    pub preset: Vec<u8>,
    pub finish: Option<Box<dyn FnOnce(&[Job], &[Outcome]) -> i32>>,
}

fn compose(o: &Matrix, i: &Matrix) -> Matrix {
    Matrix {
        a: o.a * i.a + o.c * i.b, b: o.b * i.a + o.d * i.b,
        c: o.a * i.c + o.c * i.d, d: o.b * i.c + o.d * i.d,
        e: o.a * i.e + o.c * i.f + o.e, f: o.b * i.e + o.d * i.f + o.f,
    }
}

fn scaled_text(s: i32) -> String {
    let (mut out, mut s) = (String::new(), i64::from(s));
    if s < 0 { out.push('-'); s = -s; }
    out.push_str(&(s / 65536).to_string());
    out.push('.');
    s = 10 * (s % 65536) + 5;
    let mut delta = 10;
    loop {
        if delta > 65536 { s = s + 32768 - 50000; }
        out.push(char::from(b'0' + (s / 65536) as u8));
        s = 10 * (s % 65536);
        delta *= 10;
        if s <= delta { break; }
    }
    out
}

fn leader_step(subtype: i32, mut cur: i32, origin: i32, span: i32, unit: i32) -> (i32, i32, i32) {
    let span2 = span + 10;
    let edge = cur + span2;
    let mut lx = 0;
    if subtype == A_LEADERS {
        let save = cur;
        cur = origin + unit * ((cur - origin) / unit);
        if cur < save { cur += unit; }
    } else {
        let (lq, lr) = (span2 / unit, span2 % unit);
        if subtype == C_LEADERS { cur += lr / 2; }
        else { lx = lr / (lq + 1); cur += (lr - (lq - 1) * lx) / 2; }
    }
    (cur, lx, edge)
}

struct SvgFont { outlines: T1Outlines, names: Option<GlyphNames>, slant: i64, extend: i64, glyphs: Vec<Option<Box<[OutlineSeg]>>> }

#[derive(Default)]
pub struct HVars {
    pub config: Option<Config>,
    outcomes: Vec<Outcome>,
    next: usize,
    current: Option<usize>,
    file_name: i32,
    svg: Vec<u8>,
    svg_failed: Option<String>,
    native: bool,
    declined: Option<String>,
    font_slot: Vec<u32>,
    fonts: Vec<SvgFont>,
    font_files: Vec<(Vec<u8>, Rc<Vec<u8>>)>,
}

struct Walk<'a> { out: &'a mut Vec<u8>, m: Matrix, colors: Vec<[u8; 7]>, open: bool, saved: Vec<Matrix>, failed: Option<String> }

impl Walk<'_> {
    fn begin_path(&mut self) {
        if !self.open {
            self.open = true;
            let c = *self.colors.last().expect("the box's own colour is at the bottom");
            self.out.extend_from_slice(b"<path fill=\"");
            self.out.extend_from_slice(&c);
            self.out.extend_from_slice(b"\" d=\"");
        } else { self.out.push(b' '); }
    }

    fn end_path(&mut self) {
        if self.open { self.open = false; self.out.extend_from_slice(b"\"/>\n"); }
    }

    fn set_color(&mut self, c: [u8; 7]) {
        if self.colors.last() != Some(&c) { self.end_path(); }
        *self.colors.last_mut().expect("the box's own colour is at the bottom") = c;
    }

    fn push_color(&mut self, c: [u8; 7]) {
        if self.colors.last() != Some(&c) { self.end_path(); }
        self.colors.push(c);
    }

    fn pop_color(&mut self) {
        if self.colors.len() > 1 {
            let c = self.colors.pop().expect("more than one");
            if self.colors.last() != Some(&c) { self.end_path(); }
        }
    }

    fn point(&mut self, x: f64, y: f64) {
        let p = self.m.apply(Pt::new(x, y));
        svg::number(self.out, p.x); self.out.push(b' '); svg::number(self.out, p.y);
    }

    fn rule(&mut self, x: i32, y: i32, w: i32, h: i32) {
        let (x0, x1) = (f64::from(x) / 65536.0, (f64::from(x) + f64::from(w)) / 65536.0);
        let (y0, y1) = (f64::from(y) / 65536.0, (f64::from(y) - f64::from(h)) / 65536.0);
        self.begin_path();
        self.out.extend_from_slice(b"M "); self.point(x0, y0);
        self.out.extend_from_slice(b" L "); self.point(x1, y0);
        self.out.extend_from_slice(b" L "); self.point(x1, y1);
        self.out.extend_from_slice(b" L "); self.point(x0, y1);
        self.out.extend_from_slice(b" Z");
    }
}

struct SvgBoxes<'a> { t: &'a mut Tex, cells: &'a [i32], labels: &'a [i32] }

impl SvgText for SvgBoxes<'_> {
    fn place_box(&mut self, out: &mut Vec<u8>, which: BoxRef, transform: &Matrix, fill: &str) {
        let b = match which {
            BoxRef::Cell(i) => self.cells.get(i as usize).copied(),
            BoxRef::Label(i) => self.labels.get(i as usize).copied(),
        };
        let Some(b) = b.filter(|&b| b != NULL) else { return };
        let mut color = [0u8; 7];
        color.copy_from_slice(&fill.as_bytes()[..7]);
        let mut w = Walk { out, m: *transform, colors: vec![color], open: false, saved: Vec::new(), failed: None };
        self.t.session_list(&mut w, b, 0, 0);
        w.end_path();
        if let Some(why) = w.failed { self.t.host.hv.session.svg_failed.get_or_insert(why); }
    }
}

impl Tex {
    pub fn session_configure(&mut self, config: Option<Config>) {
        if config.is_some() {
            self.host.term_capture = Some(Vec::new());
            self.host.hv.outcache.literal = true;
        }
        self.host.hv.session.config = config;
    }

    #[inline]
    pub(crate) fn session_on(&self) -> bool { self.host.hv.session.config.is_some() }

    #[inline]
    pub(crate) fn session_real_because(&mut self, why: String) { self.host.hv.session.declined = Some(why); }

    pub(crate) fn session_library_only(&self) -> bool { self.host.hv.session.config.as_ref().is_some_and(|c| c.library_only) }

    #[cold]
    pub fn session_arm(&mut self) {
        let (n, at) = (SESSION_CS.len() as i32, self.first);
        for (k, &c) in SESSION_CS.iter().enumerate() { self.buffer.put(at + k as i32, c as i32); }
        let keep = self.no_new_control_sequence;
        self.no_new_control_sequence = false;
        let cs = self.id_lookup(at, n);
        self.no_new_control_sequence = keep;
        self.eqtb[cs] = Word::hb(256, RELAX + CD_ARMED, LEVEL_ONE);
        self.eq_flags_update(cs, RELAX + CD_ARMED);
        self.v_image.cd.session_cs = cs;
        if self.session_library_only() {
            crate::platform::prefault_heap(1 << 20);
            self.v_image.cd.on = true;
            self.v_image.cd.report_names = true;
            self.native_after_prefixed();
            self.pdfout_small_files();
        }
    }

    #[cold]
    pub fn session_step(&mut self) {
        if !self.session_on() || !self.v_image.ck.at_big_switch || self.expand_depth_count != 0 || self.scanner_status != NORMAL { return; }
        if self.host.hv.session.outcomes.is_empty() {
            let n = self.host.hv.session.config.as_ref().map_or(0, |c| c.jobs.len());
            self.host.hv.session.outcomes = vec![Outcome::Pending; n];
            self.session_first();
        }
        if self.session_library_only() {
            if self.host.hv.session.current.is_some() { self.session_library_done(); }
            self.session_next();
        } else if self.host.hv.session.current.is_some() { self.session_page_size(); } else { self.session_next(); }
        (self.cur_cmd, self.cur_chr, self.cur_cs) = (RELAX, 256, self.v_image.cd.session_cs);
    }

    fn session_first(&mut self) {
        let cs = self.find_cs(BOX_CS);
        if cs != UNDEFINED_CONTROL_SEQUENCE { self.v_image.cd.session_box = self.equiv(cs); }
        if self.job_name == 0 && self.session_library_only() { self.job_name = self.session_string(b"commute"); }
        self.host.hv.session.file_name = self.session_string(b"commute");
    }

    fn session_string(&mut self, s: &[u8]) -> i32 {
        for &c in s { self.str_pool.put(self.pool_ptr, c as i32); self.pool_ptr += 1; }
        self.make_string()
    }

    fn session_next(&mut self) {
        let (k, n, library_only) = (self.host.hv.session.next, self.host.hv.session.config.as_ref().map_or(0, |c| c.jobs.len()), self.session_library_only());
        if k >= n { if library_only { self.session_end(); } return; }
        let s = &mut self.host.hv.session;
        (s.next, s.current, s.native, s.svg_failed, s.declined) = (k + 1, Some(k), false, None, None);
        s.svg.clear();
        if library_only { self.history = SPOTLESS; self.error_count = 0; }
        self.native_session_reset();
        let (mut data, line) = {
            let job = &self.host.hv.session.config.as_ref().expect("session_on").jobs[k];
            let mut d = Vec::with_capacity(job.body.len() + 64);
            d.extend_from_slice(if library_only { b"\\tikzcd " } else { b"\\setbox\\commutebox\\hbox{\\begin{tikzcd}" });
            d.extend_from_slice(&job.body);
            if job.body.rsplit(|&c| c == b'\n').next().unwrap_or(&[]).contains(&b'%') { d.push(b'\n'); }
            d.extend_from_slice(if library_only { b"\\endtikzcd\\commutesession\n" } else { b"\\end{tikzcd}}\\commutesession\n\\shipout\\box\\commutebox\n" });
            (d, job.line)
        };
        let _ = &mut data;
        self.session_open(data, line);
    }

    fn session_open(&mut self, data: Vec<u8>, line: i32) {
        self.begin_file_reading();
        let (name, f) = (self.host.hv.session.file_name, self.cur_file());
        self.host.files[f as usize] = Slot::In(InFile { path: b"commute".to_vec(), data, pos: 0, more: None });
        self.set_name(name);
        self.source_filename_stack[self.in_open] = name;
        self.full_source_filename_stack[self.in_open] = name;
        self.open_parens += 1;
        self.set_state(NEW_LINE);
        self.line = line;
        let _ = self.input_ln(f, false);
        self.firm_up_the_line();
        if self.end_line_char_inactive() { self.set_limit(self.limit() - 1); } else { self.buffer.put(self.limit(), self.end_line_char()); }
        self.first = self.limit() + 1;
        self.set_loc(self.start());
    }

    fn session_close_file(&mut self) { self.end_file_reading(); self.open_parens -= 1; }

    fn session_error(&mut self) -> Option<String> {
        self.host.term_flush();
        let text = self.host.term_capture.take()?;
        self.host.term_capture = Some(Vec::with_capacity(text.capacity()));
        if self.history < ERROR_MESSAGE_ISSUED { return None; }
        Some(text.split(|&c| c == b'\n').find(|l| l.starts_with(b"! ")).map_or_else(|| "an error".to_string(), |l| String::from_utf8_lossy(l).into_owned()))
    }

    pub(crate) fn session_declined(&mut self, why: String) {
        if !self.session_library_only() { return; }
        if let Some(k) = self.host.hv.session.current.take() { self.host.hv.session.outcomes[k] = Outcome::Declined(why); }
        self.session_close_file();
        self.session_next();
    }

    fn session_library_done(&mut self) {
        let Some(k) = self.host.hv.session.current.take() else { return };
        let b = self.box_reg(self.v_image.cd.session_box);
        self.set_box_reg(self.v_image.cd.session_box, NULL);
        self.session_close_file();
        let error = self.session_error();
        let in_order = self.cur_level == LEVEL_ONE && self.nest_ptr == 0 && !self.v_image.cd.active;
        let outcome = if let Some(e) = error {
            if b != NULL { self.flush_node_list(b); }
            Outcome::Failed(e)
        } else if b == NULL || !in_order {
            if b != NULL { self.flush_node_list(b); }
            Outcome::Failed("TeX did not get to the end of the diagram".to_string())
        } else { self.session_write(k, b) };
        self.host.hv.session.outcomes[k] = outcome;
        if !in_order { self.session_end(); }
    }

    fn session_print_box(&mut self, k: usize, w: i32, h: i32, d: i32) {
        let Some(c) = self.host.hv.session.config.as_ref().filter(|c| c.print_box) else { return };
        let mut line = c.jobs[k].out.clone();
        line.extend_from_slice(format!(" {}pt {}pt {}pt\n", scaled_text(w), scaled_text(h), scaled_text(d)).as_bytes());
        self.host.world.terminal_write(&line);
    }

    fn session_write(&mut self, k: usize, b: i32) -> Outcome {
        let (pdf, svg) = self.host.hv.session.config.as_ref().map_or((false, false), |c| (c.pdf, c.svg));
        let mut base = self.host.hv.session.config.as_ref().map_or_else(Vec::new, |c| c.jobs[k].out.clone());
        let shift = self.native_session_shift();
        self.session_print_box(k, self.width(b), (self.height(b) - shift).max(0), shift.max(0));
        let mut outcome = Outcome::Written;
        if svg {
            if let Some(why) = self.host.hv.session.svg_failed.take() {
                outcome = Outcome::NoSvg(why);
            } else {
                let (text, at) = (core::mem::take(&mut self.host.hv.session.svg), base.len());
                base.extend_from_slice(b".svg");
                if !self.host.world.write_and_publish(&base, &text) { outcome = Outcome::Unwritable(String::from_utf8_lossy(&base).into_owned()); }
                base.truncate(at);
                self.host.hv.session.svg = text;
            }
        }
        if pdf {
            base.extend_from_slice(b".pdf");
            self.host.files[PDF_FILE as usize] = Slot::Pdf(PdfOut::new(&base));
            self.output_file_name = self.host.hv.session.file_name;
            self.session_set_page(b);
            self.ship_out(b);
            if !self.main_finish_pdf() { outcome = Outcome::Unwritable(String::from_utf8_lossy(&base).into_owned()); }
            self.session_new_pdf();
            if let Some(e) = self.session_error() { outcome = Outcome::Failed(e); }
        } else { self.flush_node_list(b); }
        outcome
    }

    fn session_set_page(&mut self, b: i32) {
        self.set_h_offset(-self.pdf_h_origin() - 1);
        self.set_v_offset(-self.pdf_v_origin() - 1);
        self.set_pdf_page_width(self.width(b));
        self.set_pdf_page_height(self.height(b) + self.depth(b));
    }

    pub(crate) fn session_page_resources(&mut self, d: &Diagram) {
        let mut text = Vec::new();
        commute::pdf::opacity_resources(d, &mut text);
        if self.pdf_page_resources() != NULL {
            self.delete_token_ref(self.pdf_page_resources());
            self.set_equiv(PDF_PAGE_RESOURCES_LOC, NULL);
        }
        if !text.is_empty() {
            let m = self.tb_mark();
            for &c in &text { self.tb_push(if c == b' ' { SPACE_TOKEN } else { OTHER_TOKEN + c as i32 }); }
            let p = self.tb_commit(m);
            self.set_equiv(PDF_PAGE_RESOURCES_LOC, p);
        }
    }

    fn session_page_size(&mut self) {
        let Some(k) = self.host.hv.session.current.take() else { return };
        let b = self.box_reg(self.v_image.cd.session_box);
        let (pdf, svg) = self.host.hv.session.config.as_ref().map_or((false, false), |c| (c.pdf, c.svg));
        let out = self.host.hv.session.config.as_ref().map_or_else(Vec::new, |c| c.jobs[k].out.clone());
        let error = self.session_error();
        let mut outcome = Outcome::Written;
        if svg && error.is_none() {
            if !self.host.hv.session.native {
                let why = self.host.hv.session.declined.take().map_or(String::new(), |w| {
                    let ask = if w.contains("not as installed") { "; `commute --check-tree` says whether that is this TeX tree" } else { "" };
                    format!(": {w}{ask}")
                });
                outcome = Outcome::NoSvg(format!("real PGF drew it, and only the library draws SVG{why}"));
            } else if let Some(why) = self.host.hv.session.svg_failed.take() {
                outcome = Outcome::NoSvg(why);
            } else {
                let (text, path) = (core::mem::take(&mut self.host.hv.session.svg), [&out[..], b".svg"].concat());
                if !self.host.world.write_and_publish(&path, &text) { outcome = Outcome::Unwritable(String::from_utf8_lossy(&path).into_owned()); }
            }
        }
        if error.is_none() && b != NULL { self.session_print_box(k, self.width(b), self.height(b), self.depth(b)); }
        if error.is_none() && pdf && b != NULL {
            self.session_set_page(b);
            let path = [&out[..], b".pdf"].concat();
            if self.output_file_name == 0 {
                self.host.files[PDF_FILE as usize] = Slot::Pdf(PdfOut::new(&path));
                self.output_file_name = self.host.hv.session.file_name;
            } else if let Slot::Pdf(p) = &mut self.host.files[PDF_FILE as usize] { p.path = path; }
        }
        if let Some(e) = error { outcome = Outcome::Failed(e); }
        self.host.hv.session.outcomes[k] = outcome;
    }

    fn session_end(&mut self) -> ! {
        let _ = self.session_error();
        let (jobs, finish) = match self.host.hv.session.config.as_mut() {
            Some(c) => (core::mem::take(&mut c.jobs), c.finish.take()),
            None => (Vec::new(), None),
        };
        let code = finish.map_or(0, |f| f(&jobs, &self.host.hv.session.outcomes));
        self.host.term_capture = None; self.host.term_buf.clear(); self.host.hv.session.config = None;
        self.uexit(code)
    }

    #[cold]
    pub fn session_at_exit(&mut self, code: i32) -> i32 {
        let message = self.host.term_capture.take()
            .and_then(|t| t.split(|&c| c == b'\n').find(|l| l.starts_with(b"! ")).filter(|_| code != 0).map(|l| String::from_utf8_lossy(l).into_owned()));
        let (mut outcomes, at) = (core::mem::take(&mut self.host.hv.session.outcomes), self.host.hv.session.current);
        let Some(c) = self.host.hv.session.config.as_mut() else { return code };
        let jobs = core::mem::take(&mut c.jobs);
        let Some(f) = c.finish.take() else { return code };
        outcomes.resize(jobs.len(), Outcome::Pending);
        match (message, at) {
            (Some(m), at) => if let Some(o) = outcomes.get_mut(at.unwrap_or(0)) { *o = Outcome::Failed(m); }
            (None, Some(k)) if code != 0 => outcomes[k] = Outcome::Failed("TeX stopped here".to_string()),
            _ => {}
        }
        f(&jobs, &outcomes).max(code)
    }

    fn session_new_pdf(&mut self) {
        (self.total_pages, self.max_v, self.max_h, self.dead_cycles, self.cur_s, self.pdf_gone) = (0, 0, 0, 0, -1, 0);
        (self.pdf_os_mode, self.pdf_ptr, self.pdf_op_ptr, self.pdf_os_ptr, self.pdf_os_cur_objnum, self.pdf_os_cntr, self.pdf_os_objidx) = (false, 0, 0, 0, 0, 0, 0);
        (self.pdf_buf_size, self.pdf_buf_is_os, self.pdf_seek_write_length, self.pdf_save_offset, self.zip_write_state) = (PDF_OP_BUF_SIZE, false, false, 0, NO_ZIP);
        (self.pdf_version_written, self.init_pdf_output, self.obj_ptr, self.sys_obj_ptr) = (false, false, 0, 0);
        for k in 1..=HEAD_TAB_MAX { self.head_tab[k] = 0; }
        (self.pdf_last_pages, self.pdf_last_page, self.pdf_last_stream, self.pages_tail, self.pdf_dest_names_ptr) = (0, 0, 0, 0, 0);
        (self.pdf_first_outline, self.pdf_last_outline, self.pdf_parent_outline, self.pdf_obj_count, self.pdf_xform_count, self.pdf_ximage_count) = (0, 0, 0, 0, 0, 0);
        self.pdfobj_new_file(); self.pdfout_new_file(); self.pdffont_new_file();
    }

    pub(crate) fn session_svg(&mut self, d: &Diagram, ambient: Color, cells: &[i32], labels: &[i32]) {
        self.host.hv.session.native = true;
        if !self.host.hv.session.config.as_ref().is_some_and(|c| c.svg) { return; }
        let mut out = core::mem::take(&mut self.host.hv.session.svg);
        out.clear();
        svg::emit(d, ambient, &mut out, &mut SvgBoxes { t: &mut *self, cells, labels });
        self.host.hv.session.svg = out;
    }

    fn session_list(&mut self, w: &mut Walk<'_>, b: i32, h: i32, v: i32) {
        if self.ty(b) == VLIST_NODE { self.session_vlist(w, b, h, v); } else { self.session_hlist(w, b, h, v); }
    }

    fn session_hlist(&mut self, w: &mut Walk<'_>, this_box: i32, h: i32, v: i32) {
        let (mut cur_g, mut cur_glue, g_order, g_sign) = (0i32, 0.0f64, self.glue_order(this_box), self.glue_sign(this_box));
        let (base_line, left_edge, mut cur_h, mut p) = (v, h, h, self.list_ptr(this_box));
        while p != NULL {
            if self.is_char_node(p) {
                let (f, c) = (self.font(p), self.character(p));
                if self.is_valid_char(f, c) { self.session_glyph(w, f, c, cur_h, base_line); cur_h += self.char_width(f, self.char_info(f, c)); }
                p = self.link(p); continue;
            }
            match self.ty(p) {
                HLIST_NODE | VLIST_NODE => {
                    if self.list_ptr(p) != NULL { self.session_list(w, p, cur_h, base_line + self.shift_amount(p)); }
                    cur_h += self.width(p);
                }
                RULE_NODE => { let (ht, dp, wd) = (self.height(p), self.depth(p), self.width(p)); self.session_hrule(w, this_box, cur_h, base_line, ht, dp, wd); cur_h += wd; }
                WHATSIT_NODE => self.session_whatsit(w, p, cur_h, base_line),
                GLUE_NODE => {
                    self.round_glue(p, this_box, g_sign, g_order, &mut cur_g, &mut cur_glue);
                    let wd = self.rule_wd;
                    if self.subtype(p) >= A_LEADERS {
                        let leader = self.leader_ptr(p);
                        if self.ty(leader) == RULE_NODE {
                            let (ht, dp) = (self.height(leader), self.depth(leader));
                            self.session_hrule(w, this_box, cur_h, base_line, ht, dp, wd);
                            cur_h += wd;
                        } else if self.width(leader) > 0 && wd > 0 {
                            let lw = self.width(leader);
                            let (mut h, lx, edge) = leader_step(self.subtype(p), cur_h, left_edge, wd, lw);
                            while h + lw <= edge { self.session_list(w, leader, h, base_line + self.shift_amount(leader)); h += lw + lx; }
                            cur_h = edge - 10;
                        } else { cur_h += wd; }
                    } else { cur_h += wd; }
                }
                MARGIN_KERN_NODE | KERN_NODE | MATH_NODE => cur_h += self.width(p),
                LIGATURE_NODE => {
                    let q = self.lig_char(p);
                    let (f, c) = (self.font(q), self.character(q));
                    if self.is_valid_char(f, c) { self.session_glyph(w, f, c, cur_h, base_line); cur_h += self.char_width(f, self.char_info(f, c)); }
                }
                _ => {}
            }
            p = self.link(p);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn session_hrule(&mut self, w: &mut Walk<'_>, this_box: i32, x: i32, base_line: i32, ht: i32, dp: i32, wd: i32) {
        let ht = if self.is_running(ht) { self.height(this_box) } else { ht };
        let dp = if self.is_running(dp) { self.depth(this_box) } else { dp };
        if ht + dp > 0 && wd > 0 { w.rule(x, base_line + dp, wd, ht + dp); }
    }

    fn session_vlist(&mut self, w: &mut Walk<'_>, this_box: i32, h: i32, v: i32) {
        let (mut cur_g, mut cur_glue, g_order, g_sign) = (0i32, 0.0f64, self.glue_order(this_box), self.glue_sign(this_box));
        let (left_edge, mut cur_v) = (h, v - self.height(this_box));
        let (top_edge, mut p) = (cur_v, self.list_ptr(this_box));
        while p != NULL {
            if self.is_char_node(p) { break; }
            match self.ty(p) {
                HLIST_NODE | VLIST_NODE => {
                    cur_v += self.height(p);
                    if self.list_ptr(p) != NULL { self.session_list(w, p, left_edge + self.shift_amount(p), cur_v); }
                    cur_v += self.depth(p);
                }
                RULE_NODE => {
                    let (ht, dp, wd) = (self.height(p), self.depth(p), self.width(p));
                    let wd = if self.is_running(wd) { self.width(this_box) } else { wd };
                    cur_v += ht + dp;
                    if ht + dp > 0 && wd > 0 { w.rule(left_edge, cur_v, wd, ht + dp); }
                }
                WHATSIT_NODE => self.session_whatsit(w, p, left_edge, cur_v),
                GLUE_NODE => {
                    let g = self.glue_ptr(p);
                    let mut ht = self.width(g) - cur_g;
                    if g_sign == STRETCHING && self.stretch_order(g) == g_order {
                        cur_glue += self.stretch(g) as f64; cur_g = round(vet_glue(self.glue_set(this_box) * cur_glue));
                    } else if g_sign == SHRINKING && self.shrink_order(g) == g_order {
                        cur_glue -= self.shrink(g) as f64; cur_g = round(vet_glue(self.glue_set(this_box) * cur_glue));
                    }
                    ht += cur_g;
                    if self.subtype(p) >= A_LEADERS {
                        let leader = self.leader_ptr(p);
                        if self.ty(leader) == RULE_NODE {
                            let wd = self.width(leader);
                            let wd = if self.is_running(wd) { self.width(this_box) } else { wd };
                            cur_v += ht;
                            if ht > 0 && wd > 0 { w.rule(left_edge, cur_v, wd, ht); }
                        } else if self.height(leader) + self.depth(leader) > 0 && ht > 0 {
                            let lh = self.height(leader) + self.depth(leader);
                            let (mut v, lx, edge) = leader_step(self.subtype(p), cur_v, top_edge, ht, lh);
                            while v + lh <= edge { self.session_list(w, leader, left_edge + self.shift_amount(leader), v + self.height(leader)); v += lh + lx; }
                            cur_v = edge - 10;
                        } else { cur_v += ht; }
                    } else { cur_v += ht; }
                }
                KERN_NODE => cur_v += self.width(p),
                _ => {}
            }
            p = self.link(p);
        }
    }

    fn session_whatsit(&mut self, w: &mut Walk<'_>, p: i32, x: i32, y: i32) {
        match self.subtype(p) {
            PDF_COLORSTACK_NODE => {
                if self.pdf_colorstack_stack(p) != self.native_session_color_stack() { return; }
                match self.pdf_colorstack_cmd(p) {
                    COLORSTACK_POP => w.pop_color(),
                    cmd @ (COLORSTACK_PUSH | COLORSTACK_SET) => {
                        let text = self.session_toks_text(self.pdf_colorstack_data(p));
                        let Some(c) = crate::native::native_color_of_operators(&text) else {
                            w.failed.get_or_insert_with(|| "a colour in a form that cannot be read".to_string()); return;
                        };
                        if cmd == COLORSTACK_PUSH { w.push_color(svg::hex(c)); } else { w.set_color(svg::hex(c)); }
                    }
                    _ => {}
                }
            }
            PDF_SAVE_NODE => w.saved.push(w.m),
            PDF_RESTORE_NODE => if let Some(m) = w.saved.pop() { w.m = m; }
            PDF_SETMATRIX_NODE => {
                let text = self.session_toks_text(self.pdf_setmatrix_data(p));
                let v: Vec<f64> = String::from_utf8_lossy(&text).split_ascii_whitespace().filter_map(|x| x.parse().ok()).collect();
                let [a, b, c, d] = v[..] else {
                    w.failed.get_or_insert_with(|| "a \\pdfsetmatrix in a form that cannot be read".to_string()); return;
                };
                let (px, py) = (f64::from(x) / 65536.0, f64::from(y) / 65536.0);
                w.m = compose(&w.m, &Matrix { a, b: -b, c: -c, d, e: px - a * px + c * py, f: py + b * px - d * py });
            }
            PDF_LITERAL_NODE | PDF_LATELITERAL_NODE => {
                if self.pdf_literal_data(p) != NULL && !self.session_toks_text(self.pdf_literal_data(p)).is_empty() {
                    w.failed.get_or_insert_with(|| "a \\pdfliteral in a cell has no outline".to_string());
                }
            }
            PDF_REFXIMAGE_NODE | PDF_REFXFORM_NODE => { w.failed.get_or_insert_with(|| "an image in a cell has no outline".to_string()); }
            _ => {}
        }
    }

    fn session_toks_text(&mut self, p: i32) -> Vec<u8> {
        let s = self.tokens_to_string(p);
        let text = self.str_pool.range(self.str_start[s], self.str_start[s + 1]).to_vec();
        self.flush_str(s);
        text
    }

    pub(crate) fn session_font_file(&mut self, path: &[u8]) -> Option<Rc<Vec<u8>>> {
        if !self.session_on() { return self.host.world.read(path).map(Rc::new); }
        if let Some((_, d)) = self.host.hv.session.font_files.iter().find(|f| f.0 == path) { return Some(d.clone()); }
        let d = Rc::new(self.host.world.read(path)?);
        self.host.hv.session.font_files.push((path.to_vec(), d.clone()));
        Some(d)
    }

    fn session_glyph(&mut self, w: &mut Walk<'_>, f: i32, c: i32, x: i32, y: i32) {
        let Some(slot) = self.session_font(f, w) else { return };
        if self.host.hv.session.fonts[slot].glyphs[c as usize].is_none() {
            let font = &self.host.hv.session.fonts[slot];
            let name = match &font.names { Some(n) => n.name(c as usize), None => font.outlines.encoding_name(c as usize) };
            let path = font.outlines.glyph(name).unwrap_or_default().into_boxed_slice();
            self.host.hv.session.fonts[slot].glyphs[c as usize] = Some(path);
        }
        let (size, ox, oy) = (f64::from(self.font_size[f]) / 65536.0, f64::from(x) / 65536.0, f64::from(y) / 65536.0);
        let font = &self.host.hv.session.fonts[slot];
        let fm = font.outlines.font_matrix;
        let extend = if font.extend != 0 { font.extend as f64 / 1000.0 } else { 1.0 };
        let (a, b, cc, d) = (fm[0] * extend, fm[1], fm[2] + fm[3] * (font.slant as f64 / 1000.0), fm[3]);
        let at = |u: f64, v: f64| (ox + (a * u + cc * v) * size, oy - (b * u + d * v) * size);
        let path = font.glyphs[c as usize].as_deref().unwrap_or(&[]);
        if path.is_empty() { return; }
        w.begin_path();
        for (k, s) in path.iter().enumerate() {
            if k > 0 { w.out.push(b' '); }
            match *s {
                OutlineSeg::Move(u, v) => { w.out.extend_from_slice(b"M "); let (px, py) = at(u, v); w.point(px, py); }
                OutlineSeg::Line(u, v) => { w.out.extend_from_slice(b"L "); let (px, py) = at(u, v); w.point(px, py); }
                OutlineSeg::Curve(u1, v1, u2, v2, u3, v3) => {
                    w.out.extend_from_slice(b"C ");
                    for (j, (u, v)) in [(u1, v1), (u2, v2), (u3, v3)].into_iter().enumerate() {
                        if j > 0 { w.out.push(b' '); }
                        let (px, py) = at(u, v); w.point(px, py);
                    }
                }
                OutlineSeg::Close => w.out.push(b'Z'),
            }
        }
    }

    fn session_font(&mut self, f: i32, w: &mut Walk<'_>) -> Option<usize> {
        let k = f as usize;
        let slots = &mut self.host.hv.session.font_slot;
        if slots.len() <= k { slots.resize(k + 1, 0); }
        if slots[k] != 0 { return Some(slots[k] as usize - 1); }
        let source = match self.pdffont_outline_source(f) { Ok(s) => s, Err(why) => { w.failed.get_or_insert(why); return None; } };
        let Some(outlines) = T1Outlines::parse(&source.file) else {
            w.failed.get_or_insert_with(|| format!("font file {} cannot be read", String::from_utf8_lossy(&source.path)));
            return None;
        };
        let hv = &mut self.host.hv.session;
        hv.fonts.push(SvgFont { outlines, names: source.names, slant: source.slant, extend: source.extend, glyphs: vec![None; 256] });
        hv.font_slot[k] = hv.fonts.len() as u32;
        Some(hv.fonts.len() - 1)
    }
}
