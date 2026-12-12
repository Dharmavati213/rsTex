//! PDF content-stream backend matching PGF's operator stream (spec §§13, 15).

use crate::BoxRef;
use crate::color::Color;
use crate::diagram::{Diagram, Item, Role};
use crate::geom::{Matrix, Seg, sp};
use crate::number::{BpRule, fixed, pgf_bp, pgf_num, print_milli};
use crate::pgfmath::Sp;
use crate::spec::{Dash, Opt};
use crate::tips::TipForm;

pub trait PdfSink {
    fn literal(&mut self, ops: &[u8]);
    fn place_box(&mut self, which: BoxRef);
    fn tex_positions(&self) -> bool { false }
    fn position(&mut self, _x: i64, _y: i64) {}
    fn color_push(&mut self, _ops: &[u8]) {}
    fn color_pop(&mut self) {}
    fn box_color(&mut self, _ops: &[u8]) {}
    fn layers(&self) -> (u32, u32) { (0, 0) }
    fn bp_rule(&self) -> BpRule { BpRule::Factor }
}

const ONE_HUNDRED_BP: Sp = 6578176;
const MIN_BP_VAL: Sp = 66;

fn divide_scaled(s0: Sp) -> (Sp, Sp) {
    let (neg, s) = (s0 < 0, s0.abs());
    let (mut q, mut r) = (s / ONE_HUNDRED_BP, s % ONE_HUNDRED_BP);
    for _ in 0..5 { q = 10 * q + 10 * r / ONE_HUNDRED_BP; r = 10 * r % ONE_HUNDRED_BP; }
    if 2 * r >= ONE_HUNDRED_BP { q += 1; r -= ONE_HUNDRED_BP; }
    let out = s - r / 100_000;
    if neg { (-q, -out) } else { (q, out) }
}

fn bare_color(o: &Opt) -> Option<Color> { if let Opt::Color(c) = *o { Some(c) } else { None } }
fn top_color(run: &[Opt], below: Color) -> Color { run.iter().rev().find_map(bare_color).unwrap_or(below) }

struct Writer<'a, S: PdfSink> {
    out: &'a mut Vec<u8>, sink: &'a mut S, tex: bool, at: (Sp, Sp), origin: (Sp, Sp), rule: BpRule,
}

impl<S: PdfSink> Writer<'_, S> {
    #[inline]
    fn lit(&mut self, s: &str) {
        self.settle();
        self.out.extend_from_slice(s.as_bytes());
        self.out.extend_from_slice(b" \n");
    }

    #[inline]
    fn settle(&mut self) {
        if self.tex || self.at == self.origin { return; }
        let (dx, dy) = (self.at.0 - self.origin.0, self.at.1 - self.origin.1);
        if dx.abs() < MIN_BP_VAL && dy.abs() < MIN_BP_VAL { return; }
        let ((qx, ox), (qy, oy)) = (divide_scaled(dx), divide_scaled(dy));
        self.origin.0 += ox; self.origin.1 += oy;
        self.out.extend_from_slice(b"1 0 0 1 ");
        print_milli(self.out, qx);
        self.out.push(b' ');
        print_milli(self.out, qy);
        self.out.extend_from_slice(b" cm\n");
    }

    fn move_to(&mut self, x: f64, y: f64) {
        let p = (sp(x), sp(y));
        if p == self.at { return; }
        self.at = p;
        if self.tex { self.flush(); self.sink.position(p.0, p.1); }
    }

    fn flush(&mut self) { if !self.out.is_empty() { self.sink.literal(self.out); self.out.clear(); } }
    fn place(&mut self, which: BoxRef) { self.settle(); self.flush(); self.sink.place_box(which); }
    fn bp(&mut self, v: f64) { pgf_bp(self.out, self.rule, v); self.out.push(b' '); }
    fn num(&mut self, v: f64) { pgf_num(self.out, v); self.out.push(b' '); }
    fn width(&mut self, w: f64) { self.settle(); self.bp(w); self.out.extend_from_slice(b"w \n"); }
    fn color(&mut self, c: Color, stroke: bool) { self.settle(); color_op(self.out, c, stroke); self.out.push(b'\n'); }

    fn color_stack_text(&mut self, c: Color, to: fn(&mut S, &[u8])) {
        self.flush();
        color_op(self.out, c, false);
        color_op(self.out, c, true);
        self.out.pop();
        to(self.sink, self.out);
        self.out.clear();
    }

    fn cm(&mut self, m: &Matrix, e: f64, f: f64) {
        self.settle();
        self.num(m.a); self.num(m.b); self.num(m.c); self.num(m.d); self.bp(e); self.bp(f);
        self.out.extend_from_slice(b"cm \n");
    }

    fn path(&mut self, segs: &[Seg]) {
        self.settle();
        for &s in segs { seg_ops(self.out, self.rule, s); self.out.push(b'\n'); }
    }

    fn option(&mut self, o: &Opt, width_now: &mut f64, tip_fill: &mut Option<Color>) {
        match *o {
            Opt::Width(v) => { self.width(v); *width_now = v; }
            Opt::Dash(ref v) => { self.settle(); dash_op(self.out, self.rule, v); self.out.push(b'\n'); }
            Opt::Color(c) => {
                if self.tex { self.color_stack_text(c, S::color_push); }
                else { self.color(c, false); self.color(c, true); }
                *tip_fill = None;
            }
            Opt::SetColor(c) => { self.color(c, true); self.color(c, false); *tip_fill = None; }
            Opt::Stroke(c) => { self.color(c, true); *tip_fill = Some(c); }
            Opt::Fill(c) => self.color(c, false),
            Opt::Opacity(v) => {
                self.settle();
                opacity_op(self.out, b"/pgf@CA", v);
                opacity_op(self.out, b"/pgf@ca", v);
                self.out.push(b'\n');
            }
            Opt::Canvas(x, y) => self.cm(&Matrix::IDENTITY, x, y),
        }
    }

    fn run_opts(&mut self, opts: &[Opt]) {
        let (mut w, mut t) = (0.0, None);
        for o in opts { self.option(o, &mut w, &mut t); }
    }

    fn node_open(&mut self, opts: &[Opt]) {
        if opts.is_empty() { return; }
        self.run_opts(opts);
        self.lit("q");
        self.run_opts(opts);
    }

    fn node_path_done(&mut self, opts: &[Opt], below: Color) {
        if !opts.is_empty() { self.pop_colors(opts, top_color(opts, below)); self.lit("Q"); }
    }

    fn pop_colors(&mut self, run: &[Opt], below: Color) {
        if self.tex {
            for _ in run.iter().filter_map(bare_color) { self.flush(); self.sink.color_pop(); }
            return;
        }
        let mut colors = run.iter().rev().filter_map(bare_color);
        if colors.next().is_none() { return; }
        for c in colors.chain(core::iter::once(below)) { self.color(c, false); self.color(c, true); }
    }

    fn boxed(&mut self, which: BoxRef, m: &Matrix, color: Option<Color>, ambient: Color, back: (f64, f64)) {
        self.lit("q");
        self.move_to(m.e, m.f);
        self.settle();
        self.num(m.a); self.num(m.b); self.num(m.c); self.num(m.d);
        self.out.extend_from_slice(b"0.0 0.0 cm \n");
        self.lit("q");
        let c = color.unwrap_or(ambient);
        self.color(c, true);
        self.color(c, false);
        if self.tex && color.is_some() { self.color_stack_text(c, S::box_color); }
        self.place(which);
        self.lit("Q");
        self.move_to(back.0, back.1);
        self.lit("Q");
    }
}

fn word(out: &mut Vec<u8>, s: &str) { out.extend_from_slice(s.as_bytes()); out.push(b' '); }
fn comp(out: &mut Vec<u8>, v: f64) { fixed(out, v, 5); out.push(b' '); }
fn bp(out: &mut Vec<u8>, rule: BpRule, v: f64) { pgf_bp(out, rule, v); out.push(b' '); }

fn color_op(out: &mut Vec<u8>, c: Color, stroke: bool) {
    match c {
        Color::Gray(g) => { comp(out, g); word(out, if stroke { "G" } else { "g" }); }
        Color::Rgb(r, g, b) => { comp(out, r); comp(out, g); comp(out, b); word(out, if stroke { "RG" } else { "rg" }); }
        Color::Cmyk(c, m, y, k) => { comp(out, c); comp(out, m); comp(out, y); comp(out, k); word(out, if stroke { "K" } else { "k" }); }
    }
}

fn dash_op(out: &mut Vec<u8>, rule: BpRule, d: &Dash) {
    word(out, "[");
    for &v in d.values() { bp(out, rule, v); }
    word(out, "] 0.0 d");
}

fn seg_ops(out: &mut Vec<u8>, rule: BpRule, s: Seg) {
    match s {
        Seg::Move(p) => { bp(out, rule, p.x); bp(out, rule, p.y); word(out, "m"); }
        Seg::Line(p) => { bp(out, rule, p.x); bp(out, rule, p.y); word(out, "l"); }
        Seg::Curve(a, b, c) => {
            bp(out, rule, a.x); bp(out, rule, a.y); bp(out, rule, b.x); bp(out, rule, b.y);
            bp(out, rule, c.x); bp(out, rule, c.y); word(out, "c");
        }
        Seg::Close => word(out, "h"),
    }
}

fn cap_op(out: &mut Vec<u8>, cap: u8) { out.push(b'0' + cap); word(out, " J"); }
fn join_op(out: &mut Vec<u8>, join: u8) { out.push(b'0' + join); word(out, " j"); }

fn tip_setup(out: &mut Vec<u8>, rule: BpRule, form: TipForm, width: Option<f64>, cap: u8, join: u8) {
    let set_w = |out: &mut Vec<u8>| { if let Some(w) = width { bp(out, rule, w); word(out, "w"); } };
    match form {
        TipForm::WidthFirst => { set_w(out); word(out, "[ ] 0.0 d"); cap_op(out, cap); join_op(out, join); }
        TipForm::WidthLast => { word(out, "[ ] 0.0 d"); cap_op(out, cap); join_op(out, join); set_w(out); }
        TipForm::WidthMiddle => { word(out, "[ ] 0.0 d"); set_w(out); cap_op(out, cap); join_op(out, join); }
        TipForm::JoinFirst => { word(out, "[ ] 0.0 d"); join_op(out, join); cap_op(out, cap); set_w(out); }
        TipForm::Fill => {}
    }
}

pub fn emit<S: PdfSink>(d: &Diagram, ambient: Color, scratch: &mut Vec<u8>, sink: &mut S) {
    let (list, r) = (d.draw_list(), d.result());
    scratch.clear();
    let (tex, (layers_before, layers_after), rule) = (sink.tex_positions(), sink.layers(), sink.bp_rule());
    let mut w = Writer { out: scratch, sink, tex, at: (0, 0), origin: (0, 0), rule };

    w.lit("q");
    w.color(ambient, true);
    w.color(ambient, false);
    w.settle();
    pgf_bp(w.out, rule, 0.4);
    w.out.extend_from_slice(b" w \n");
    for _ in 0..layers_before { w.lit("q"); w.lit("Q"); }
    w.lit("q");
    let cell_lw = d.cell_line_width();
    if cell_lw != 0.4 && sp(cell_lw) != crate::keys::CELL_LW { w.width(cell_lw); }
    w.lit("q"); w.lit("q");
    let (mx, my) = (r.matrix_x, r.matrix_y);
    w.move_to(mx, my);
    w.settle();
    w.out.extend_from_slice(b"1.0 0.0 0.0 1.0 0.0 0.0 cm \n");
    w.lit("q");

    let rt = d.font().rt;
    let (mut in_matrix, mut width_now, mut tip_fill, mut in_double) = (true, rt, None, false);
    let (mut arrow_opts, mut fill, mut border): (&[Opt], _, _) = (&[], None, None);
    let close_matrix = |w: &mut Writer<'_, S>| { w.move_to(mx, my); w.lit("Q"); w.move_to(0.0, 0.0); w.lit("Q"); w.lit("Q"); };

    for item in &list.items {
        if in_double && matches!(item, Item::LabelFill { .. } | Item::LabelBox { .. } | Item::ArrowEnd) {
            w.lit("Q"); in_double = false;
        }
        if in_matrix && !matches!(item, Item::CellBorder { .. } | Item::CellBox { .. } | Item::CellEmpty { .. }) {
            close_matrix(&mut w); in_matrix = false;
        }
        match *item {
            Item::CellBorder { x, y, w: bw, h, rounded, ox, oy, .. } => border = Some((x, y, bw, h, ox, oy, rounded)),
            Item::CellBox { cell, x, y, color, ox, oy, base, opts } => {
                let (base, opts) = (list.options(base), list.options(opts));
                let below = top_color(base, ambient);
                w.move_to(ox, oy); w.lit("q"); w.run_opts(base); w.lit("q"); w.node_open(opts);
                if let Some((x, y, bw, h, ox, oy, rounded)) = border.take() {
                    match rounded {
                        Some(p) => {
                            let t = Matrix::translate(-ox, -oy);
                            w.settle();
                            for s in list.path(p) { seg_ops(w.out, rule, s.map(&t)); w.out.push(b'\n'); }
                        }
                        None => { w.settle(); w.bp(x - ox); w.bp(y - oy); w.bp(bw); w.bp(h); w.out.extend_from_slice(b"re \n"); }
                    }
                    w.lit("S");
                }
                w.node_path_done(opts, below);
                w.boxed(BoxRef::Cell(cell), &Matrix::translate(x, y), color, ambient, (ox, oy));
                w.pop_colors(opts, below);
                w.lit("Q"); w.lit("Q");
                w.pop_colors(base, ambient);
            }
            Item::CellEmpty { ox, oy, base } => {
                let base = list.options(base);
                w.move_to(ox, oy); w.lit("q"); w.run_opts(base); w.lit("Q"); w.pop_colors(base, ambient);
            }
            Item::Coordinates { n } => for _ in 0..n { w.lit("q"); w.lit("Q"); },
            Item::Stroke { role: Role::Halo, path, width, color, .. } => {
                w.lit("q"); w.lit("q");
                if let Some(c) = color { w.color(c, true); }
                w.width(width); w.path(list.path(path)); w.lit("S"); w.lit("Q"); w.lit("Q");
            }
            Item::ArrowBegin { opts, .. } => {
                w.lit("q"); tip_fill = None;
                arrow_opts = list.options(opts);
                for o in arrow_opts { w.option(o, &mut width_now, &mut tip_fill); }
            }
            Item::Stroke { role: Role::Line, path, width, .. } => {
                if (width - width_now).abs() > 1e-9 { w.lit("q"); w.width(width); width_now = width; in_double = true; }
                w.path(list.path(path)); w.lit("S");
            }
            Item::Stroke { role: Role::Inner, path, width, color, .. } => {
                w.lit("q"); w.width(width);
                if let Some(c) = color { w.color(c, true); }
                w.path(list.path(path)); w.lit("S"); w.lit("Q");
            }
            Item::Tip { m, path, width, own_width, cap, join, form } => {
                w.lit("q");
                if let Some(c) = tip_fill { w.color(c, false); }
                w.cm(&m, m.e, m.f);
                word(w.out, "q");
                tip_setup(w.out, rule, form, own_width.then_some(width), cap, join);
                for &s in list.path(path) { seg_ops(w.out, rule, s); }
                w.out.extend_from_slice(if form == TipForm::Fill { b"f Q  \n" } else { b"S Q  \n" });
                w.lit("Q");
            }
            Item::LabelFill { m, x, y, w: bw, h, path, .. } => fill = Some((m, x, y, bw, h, path)),
            Item::LabelBox { label, m, color, opts } => {
                let (opts, below) = (list.options(opts), top_color(arrow_opts, ambient));
                w.lit("q"); w.node_open(opts);
                if let Some((m, x, y, bw, h, path)) = fill.take() {
                    if m.is_translation() {
                        w.settle(); w.bp(m.e + x); w.bp(m.f + y); w.bp(bw); w.bp(h); w.out.extend_from_slice(b"re \n");
                    } else {
                        w.path(list.path(path));
                    }
                    w.lit("f");
                }
                w.node_path_done(opts, below);
                w.boxed(BoxRef::Label(label), &m, color, ambient, (0.0, 0.0));
                w.pop_colors(opts, below);
                w.lit("Q");
            }
            Item::ArrowEnd => { w.pop_colors(arrow_opts, ambient); w.lit("Q"); width_now = rt; }
        }
    }
    if in_matrix { close_matrix(&mut w); }
    w.lit("Q");
    for _ in 0..layers_after { w.lit("q"); w.lit("Q"); }
    w.lit("n"); w.lit("Q"); w.flush();
}

pub fn opacity_resources(d: &Diagram, out: &mut Vec<u8>) {
    let list = d.draw_list();
    let mut vals: Vec<u64> = Vec::new();
    let mut note = |o: &Opt| if let Opt::Opacity(v) = *o { vals.push(v.to_bits()); };
    for item in &list.items {
        match *item {
            Item::ArrowBegin { opts, .. } | Item::LabelBox { opts, .. } => list.options(opts).iter().for_each(&mut note),
            Item::CellBox { base, opts, .. } => list.options(base).iter().chain(list.options(opts)).for_each(&mut note),
            Item::CellEmpty { base, .. } => list.options(base).iter().for_each(&mut note),
            _ => {}
        }
    }
    if vals.is_empty() { return; }
    vals.sort_unstable(); vals.dedup();
    out.extend_from_slice(b"/ExtGState << ");
    for (name, key) in [(&b"/pgf@CA"[..], &b" << /CA "[..]), (b"/pgf@ca", b" << /ca ")] {
        for &bits in &vals {
            let v = f64::from_bits(bits);
            out.extend_from_slice(name); fixed(out, v, 5); out.extend_from_slice(key); fixed(out, v, 5); out.extend_from_slice(b" >> ");
        }
    }
    out.extend_from_slice(b">>");
}

fn opacity_op(out: &mut Vec<u8>, name: &[u8], v: f64) {
    out.extend_from_slice(name); fixed(out, v, 5); out.extend_from_slice(b" gs ");
}

#[derive(Default)]
pub struct Collect { pub ops: Vec<u8> }

impl PdfSink for Collect {
    fn literal(&mut self, ops: &[u8]) { self.ops.extend_from_slice(ops); }
    fn place_box(&mut self, which: BoxRef) {
        use std::io::Write;
        let _ = match which { BoxRef::Cell(i) => writeln!(self.ops, "%cell{i}"), BoxRef::Label(i) => writeln!(self.ops, "%label{i}") };
    }
}
