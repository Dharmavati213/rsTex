//! PDF operator stream conformance, balance, and deterministic hash pinning.

mod common;

use commute::pdf::{self, Collect};
use commute::{Color, Diagram, StandardLatex};
use common::{all_cases, boxes, dir};

const STROKE_BP: f64 = 0.031;
const PDF_HASH: u64 = 0x5c7f_5932_ba9f_0b1a;
const SVG_HASH: u64 = 0xcbc6_462a_1ef8_590c;

fn arrows_of(c: &common::Case, d: &mut Diagram) -> String {
    d.parse(c.preset.as_bytes(), c.source.as_bytes(), c.font.unwrap(), &StandardLatex).unwrap();
    let (cells, labels) = boxes(c, d);
    d.layout(&cells, &labels).unwrap();
    let (mut sink, mut scratch) = (Collect::default(), Vec::new());
    pdf::emit(d, Color::BLACK, &mut scratch, &mut sink);
    let s = String::from_utf8(sink.ops).unwrap();
    let at = s.rfind("%cell").unwrap_or(0);
    let mut depth = s[..at].split_whitespace().fold(0, |d, t| match t { "q" => d + 1, "Q" => d - 1, _ => d });
    let mut from = at;
    for t in s[at..].split_inclusive(char::is_whitespace) {
        from += t.len();
        match t.trim() { "q" => depth += 1, "Q" => depth -= 1, _ => {} }
        if depth == 2 { break; }
    }
    let tail = &s[from..];
    let tail = tail[..tail.rfind("Q \nn \nQ").unwrap_or(tail.len())].trim();
    tail.strip_prefix("1 0 0 1").map_or(tail, |t| t[t.find("cm").map_or(0, |i| i + 2)..].trim()).to_string()
}

#[test]
fn single_arrows_read_like_pgf() {
    let (cases, table) = (all_cases(), std::fs::read_to_string(dir().join("pdf_forms.tsv")).unwrap());
    let (mut d, mut compared, mut failures) = (Diagram::new(), 0, Vec::new());
    for line in table.lines() {
        let r: Vec<&str> = line.split('\t').collect();
        let (file, index, want) = (r[0], r[1].parse::<usize>().unwrap(), r[2]);
        let c = cases.iter().find(|c| c.file == file && c.index == index).unwrap();
        let got = arrows_of(c, &mut d);
        compared += 1;
        let g: Vec<&str> = got.split_whitespace().filter(|t| !t.starts_with('%')).collect();
        let w: Vec<&str> = want.split_whitespace().collect();
        if g.len() != w.len() { failures.push(format!("{file}#{index}: {} vs {} tokens", g.len(), w.len())); continue; }
        for (a, b) in g.iter().zip(&w) {
            if a == b { continue; }
            match (a.parse::<f64>(), b.parse::<f64>()) {
                (Ok(x), Ok(y)) if (x - y).abs() <= STROKE_BP => {}
                _ => failures.push(format!("{file}#{index}: {a} vs {b}")),
            }
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
    assert!(compared >= 50);
}

#[test]
fn every_stream_is_balanced_and_pinned() {
    let fnv = |h: &mut u64, bytes: &[u8]| {
        for &b in bytes { *h = (*h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01B3); }
    };
    let (mut hp, mut hs) = (0xCBF2_9CE4_8422_2325u64, 0xCBF2_9CE4_8422_2325u64);
    let (mut d, mut scratch, mut svg_out) = (Diagram::new(), Vec::new(), Vec::new());
    for c in all_cases().iter().filter(|c| c.status == "OK") {
        let tag = format!("{}#{}", c.file, c.index);
        d.parse(c.preset.as_bytes(), c.source.as_bytes(), c.font.unwrap(), &StandardLatex).unwrap();
        let (cells, labels) = boxes(c, &d);
        d.layout(&cells, &labels).unwrap();
        let mut sink = Collect::default();
        pdf::emit(&d, Color::BLACK, &mut scratch, &mut sink);
        fnv(&mut hp, &sink.ops);
        let s = String::from_utf8(sink.ops).unwrap();
        let mut depth = 0i32;
        for t in s.split_whitespace() {
            match t { "q" => depth += 1, "Q" => depth -= 1, _ => {} }
            assert!(depth >= 0, "{tag}: Q without q");
        }
        assert_eq!(depth, 0, "{tag}: unbalanced");
        let n_boxes = s.matches("%cell").count() + s.matches("%label").count();
        assert_eq!(n_boxes, d.cells().iter().filter(|x| x.has_node).count() + d.labels().len(), "{tag}");
        svg_out.clear();
        commute::svg::emit(&d, Color::BLACK, &mut svg_out, &mut commute::svg::NoText);
        fnv(&mut hs, &svg_out);
    }
    assert_eq!((hp, hs), (PDF_HASH, SVG_HASH));
}
