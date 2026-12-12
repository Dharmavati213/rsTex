//! Zero-allocation reuse and speed checks.

mod common;

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::time::Instant;

use commute::pdf::{self, PdfSink};
use commute::svg::{self, NoText};
use commute::{BoxDim, BoxRef, Color, Diagram, StandardLatex};
use common::{all_cases, boxes};

struct Counting;
thread_local! { static COUNT: Cell<u64> = const { Cell::new(0) }; }

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 { COUNT.with(|c| c.set(c.get() + 1)); unsafe { System.alloc(l) } }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) { unsafe { System.dealloc(p, l) } }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 { COUNT.with(|c| c.set(c.get() + 1)); unsafe { System.realloc(p, l, n) } }
}

#[global_allocator]
static ALLOC: Counting = Counting;

#[derive(Default)]
struct Null(usize);
impl PdfSink for Null {
    fn literal(&mut self, ops: &[u8]) { self.0 += ops.len(); }
    fn place_box(&mut self, _: BoxRef) { self.0 += 1; }
}

fn load_ok(d: &mut Diagram) -> (Vec<common::Case>, Vec<(Vec<BoxDim>, Vec<BoxDim>)>) {
    let cases: Vec<_> = all_cases().into_iter().filter(|c| c.status == "OK").collect();
    let measured = cases.iter().map(|c| {
        d.parse(c.preset.as_bytes(), c.source.as_bytes(), c.font.unwrap(), &StandardLatex).unwrap();
        boxes(c, d)
    }).collect();
    (cases, measured)
}

#[test]
fn nothing_is_allocated_once_the_buffers_have_grown() {
    let mut d = Diagram::new();
    let (cases, measured) = load_ok(&mut d);
    let (mut scratch, mut svg_out, mut sink) = (Vec::new(), Vec::new(), Null::default());
    let mut pass = |d: &mut Diagram| {
        for (c, (cells, labels)) in cases.iter().zip(&measured) {
            d.parse(c.preset.as_bytes(), c.source.as_bytes(), c.font.unwrap(), &StandardLatex).unwrap();
            d.layout(cells, labels).unwrap();
            pdf::emit(d, Color::BLACK, &mut scratch, &mut sink);
            svg_out.clear();
            svg::emit(d, Color::BLACK, &mut svg_out, &mut NoText);
        }
    };
    pass(&mut d);
    let before = COUNT.with(Cell::get);
    pass(&mut d);
    assert_eq!(COUNT.with(Cell::get) - before, 0);
    assert!(sink.0 > 0);
}

#[test]
fn nor_when_styles_take_a_value() {
    let preset = b"/tikz/.cd,w/.style={line width=#1},/tikz/commutative diagrams/.cd,lab/.style={\"#1\"},big/.style={row sep=#1}";
    let env = br#"[big=3em] A \arrow[r,w=1pt,lab=f] \arrow[d,w=2pt,lab=g] & B \\ C"#;
    let (mut d, mut scratch, mut sink) = (Diagram::new(), Vec::new(), Null::default());
    let mut pass = |d: &mut Diagram| {
        d.parse(preset, env, commute::FontParams::ARTICLE_10PT, &StandardLatex).unwrap();
        let cells = vec![BoxDim { w: 7.0, h: 7.0, d: 0.0 }; d.cells().len()];
        let labels = vec![BoxDim { w: 3.0, h: 5.0, d: 1.0 }; d.labels().len()];
        let before = COUNT.with(Cell::get);
        d.parse(preset, env, commute::FontParams::ARTICLE_10PT, &StandardLatex).unwrap();
        d.layout(&cells, &labels).unwrap();
        pdf::emit(d, Color::BLACK, &mut scratch, &mut sink);
        COUNT.with(Cell::get) - before
    };
    pass(&mut d);
    assert_eq!(pass(&mut d), 0);
}

#[test]
fn time_per_diagram() {
    let mut d = Diagram::new();
    let (cases, measured) = load_ok(&mut d);
    let (mut scratch, mut sink, rounds) = (Vec::new(), Null::default(), 200u32);
    let t = Instant::now();
    for _ in 0..rounds {
        for (c, (cells, labels)) in cases.iter().zip(&measured) {
            d.parse(c.preset.as_bytes(), c.source.as_bytes(), c.font.unwrap(), &StandardLatex).unwrap();
            d.layout(cells, labels).unwrap();
            pdf::emit(&d, Color::BLACK, &mut scratch, &mut sink);
        }
    }
    let per_diagram = t.elapsed().as_secs_f64() / f64::from(rounds) / cases.len() as f64 * 1e6;
    assert!(sink.0 > 0 && per_diagram < 1000.0, "{per_diagram} us");
}
