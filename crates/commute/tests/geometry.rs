//! Geometry oracle conformance gate against model.py testdata.

mod common;

use commute::{BoxDim, Color, Dash, Diagram, FontParams, Item, Matrix, Pt, Role, Seg, StandardLatex};
use common::{Case, all_cases, all_cases_with, boxes, dir, f};

#[derive(Default)]
struct Extra {
    detail: String, matrix: Option<[f64; 3]>, bbox: Option<[f64; 4]>, oracle: Option<[f64; 5]>,
    ops: Vec<Op>, cell_pos: Vec<(usize, usize, f64, f64)>, label_pos: Vec<(usize, f64, f64, f64, f64)>,
}

#[derive(Clone, Debug)]
enum Op {
    Stroke { what: String, width: f64, cap: u8, join: u8, dash: Vec<f64>, color: Option<Vec<f64>>, segs: Vec<(u8, Vec<f64>)> },
    Fill { x: f64, y: f64, w: f64, h: f64, color: Option<Vec<f64>> },
}

fn nums(s: &str) -> Vec<f64> { s.split_whitespace().map(f).collect() }

fn segs(s: &str) -> Vec<(u8, Vec<f64>)> {
    let mut out: Vec<(u8, Vec<f64>)> = Vec::new();
    for t in s.split_whitespace() {
        match t.as_bytes()[0] {
            b'm' | b'l' | b'c' | b'h' => out.push((t.as_bytes()[0], Vec::new())),
            _ => out.last_mut().unwrap().1.push(f(t)),
        }
    }
    out
}

fn full_cases() -> Vec<(Case, Extra)> {
    all_cases_with(|e: &mut Extra, r| match r[0] {
        "D" => e.detail = r[4].to_string(),
        "M" => e.matrix = Some([f(r[1]), f(r[2]), f(r[3])]),
        "B" => e.bbox = Some([f(r[1]), f(r[2]), f(r[3]), f(r[4])]),
        "O" => e.oracle = Some([f(r[1]), f(r[2]), f(r[3]), f(r[4]), f(r[5])]),
        "X" => e.ops.push(Op::Stroke {
            what: r[1].to_string(), width: f(r[2]), cap: r[3].parse().unwrap(), join: r[4].parse().unwrap(),
            dash: if r[5] == "-" { Vec::new() } else { nums(r[5]) },
            color: if r[6] == "-" { None } else { Some(nums(r[6])) },
            segs: segs(r[7]),
        }),
        "R" => e.ops.push(Op::Fill { x: f(r[1]), y: f(r[2]), w: f(r[3]), h: f(r[4]), color: if r[5] == "-" { None } else { Some(nums(r[5])) } }),
        "T" if r[1] == "cell" => e.cell_pos.push((r[2].parse().unwrap(), r[3].parse().unwrap(), f(r[4]), f(r[5]))),
        "T" => e.label_pos.push((r[2].parse().unwrap(), f(r[3]), f(r[4]), f(r[5]), f(r[6]))),
        other => panic!("unknown record {other}"),
    })
}

const STROKE_BP: f64 = 0.031;
const TEXT_BP: f64 = 0.02;
const BBOX_PT: f64 = 0.0035;
const BP: f64 = 0.99627;

fn comps(c: Color) -> Vec<f64> {
    match c { Color::Gray(g) => vec![g], Color::Rgb(r, g, b) => vec![r, g, b], Color::Cmyk(a, b, c, d) => vec![a, b, c, d] }
}

fn ambient(c: &Case) -> Vec<f64> { if c.file == "15-colors-tikzkeys" && c.index == 6 { vec![0.0, 0.0, 1.0] } else { vec![0.0] } }
fn close(a: &[f64], b: &[f64], eps: f64) -> bool { a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() <= eps) }

#[derive(Default)]
struct Worst { stroke: f64, text: f64, bbox: f64, base: f64, strokes: usize }

fn flatten(segs: &[Seg], m: &Matrix) -> Vec<(u8, Vec<f64>)> {
    let mut out: Vec<_> = segs.iter().map(|s| match s.map(m) {
        Seg::Move(p) => (b'm', vec![p.x, p.y]),
        Seg::Line(p) => (b'l', vec![p.x, p.y]),
        Seg::Curve(a, b, c) => (b'c', vec![a.x, a.y, b.x, b.y, c.x, c.y]),
        Seg::Close => (b'h', vec![]),
    }).collect();
    if out.len() >= 2 && out[0].0 == b'm' && out[1].0 == b'm' { out.remove(0); }
    out
}

fn compare_path(tag: &str, got: &[(u8, Vec<f64>)], want: &[(u8, Vec<f64>)], worst: &mut Worst) -> Result<(), String> {
    if got.len() != want.len() { return Err(format!("{tag}: {} vs {} segs", got.len(), want.len())); }
    for (g, w) in got.iter().zip(want) {
        if g.0 != w.0 || g.1.len() != w.1.len() { return Err(format!("{tag}: seg kind")); }
        for (a, b) in g.1.iter().zip(&w.1) {
            let dev = (a - b).abs() * BP;
            worst.stroke = worst.stroke.max(dev);
            if dev > STROKE_BP { return Err(format!("{tag}: {a} vs {b}, {dev} bp")); }
        }
    }
    Ok(())
}

fn compare(c: &Case, e: &Extra, d: &Diagram, worst: &mut Worst) -> Result<(), String> {
    let (list, r, mut ops) = (d.draw_list(), d.result(), e.ops.iter());
    let (mut canvas, mut scope_stroke, mut scope_dash) = (Pt::ZERO, None, Dash::default());
    let (mut cell_i, mut label_i, amb) = (0, 0, ambient(c));
    let want_color = |got: Option<Vec<f64>>, want: &Option<Vec<f64>>, tag: &str| {
        let got = got.unwrap_or_else(|| amb.clone());
        match want { Some(w) if !close(&got, w, 1e-4) => Err(format!("{tag}: colour {got:?} vs {w:?}")), _ => Ok(()) }
    };
    for item in &list.items {
        match *item {
            Item::CellBorder { .. } | Item::CellEmpty { .. } | Item::Coordinates { .. } => {}
            Item::CellBox { cell, x, y, .. } => {
                let s = &d.cells()[cell as usize];
                let (rr, cc) = (s.row as usize + 1, s.col as usize + 1);
                let &(wr, wc, wx, wy) = e.cell_pos.get(cell_i).ok_or_else(|| format!("extra cell {rr}-{cc}"))?;
                cell_i += 1;
                if (wr, wc) != (rr, cc) { return Err(format!("cell order {rr}-{cc} vs {wr}-{wc}")); }
                let dev = (x - wx).abs().max((y - wy).abs()) * BP;
                worst.text = worst.text.max(dev);
                if dev > TEXT_BP { return Err(format!("cell {rr}-{cc}: {dev} bp")); }
            }
            Item::ArrowBegin { canvas: cv, color, draw_color, dash, .. } => { canvas = cv; scope_stroke = draw_color.or(color); scope_dash = dash; }
            Item::Stroke { role, path, width, color, canvas: cv } => {
                let what = match role { Role::Halo => "halo", Role::Line => "line", Role::Inner => "inner" };
                let Some(Op::Stroke { what: w, width: ww, cap, join, dash, color: wcol, segs }) = ops.next() else { return Err(format!("extra {what}")); };
                if w != what || (width - ww).abs() * BP > 1e-3 || (*cap, *join) != (0, 0) { return Err(format!("{what} mismatch")); }
                if role != Role::Halo && !close(scope_dash.values(), dash, 2e-3) { return Err(format!("{what} dash")); }
                compare_path(what, &flatten(list.path(path), &Matrix::translate(cv.x, cv.y)), segs, worst)?;
                want_color(color.or(scope_stroke).map(comps), wcol, what)?;
                worst.strokes += 1;
            }
            Item::Tip { mut m, path, width, cap, join, .. } => {
                let Some(Op::Stroke { what: w, width: ww, cap: wc, join: wj, color: wcol, segs, .. }) = ops.next() else { return Err("extra tip".into()); };
                if w != "tip" || (width - ww).abs() * BP > 1e-3 || (cap, join) != (*wc, *wj) { return Err("tip mismatch".into()); }
                m.e += canvas.x; m.f += canvas.y;
                compare_path("tip", &flatten(list.path(path), &m), segs, worst)?;
                want_color(scope_stroke.map(comps), wcol, "tip")?;
                worst.strokes += 1;
            }
            Item::LabelFill { m, x, y, w, h, color, .. } => {
                let Some(Op::Fill { x: wx, y: wy, w: ww, h: wh, color: wcol }) = ops.next() else { return Err("extra fill".into()); };
                let p = m.apply(Pt::new(x, y));
                let dev = [p.x + canvas.x - wx, p.y + canvas.y - wy, w - ww, h - wh].iter().fold(0.0f64, |a, b| a.max(b.abs())) * BP;
                worst.stroke = worst.stroke.max(dev);
                if dev > STROKE_BP { return Err(format!("fill off by {dev} bp")); }
                want_color(Some(comps(color)), wcol, "fill")?;
                worst.strokes += 1;
            }
            Item::LabelBox { label, m, .. } => {
                let &(wi, wx, wy, wc, ws) = e.label_pos.get(label_i).ok_or_else(|| format!("extra label {label}"))?;
                label_i += 1;
                if wi != label as usize { return Err(format!("label order {label} vs {wi}")); }
                let dev = (m.e + canvas.x - wx).abs().max((m.f + canvas.y - wy).abs()) * BP;
                worst.text = worst.text.max(dev);
                if dev > TEXT_BP { return Err(format!("label {label}: {dev} bp")); }
                if (m.a - wc).abs() > 1e-4 || (m.b - ws).abs() > 1e-4 { return Err(format!("label {label} rot")); }
            }
            Item::ArrowEnd => { canvas = Pt::ZERO; scope_stroke = None; scope_dash = Dash::default(); }
        }
    }
    if ops.next().is_some() { return Err("model draws more".into()); }
    if cell_i != e.cell_pos.len() || label_i != e.label_pos.len() { return Err("box count".into()); }
    if !close(&[r.matrix_w, r.matrix_h, r.matrix_d], &e.matrix.unwrap(), 2e-3) { return Err("matrix box".into()); }
    let b = e.bbox.unwrap();
    let dev = [r.minx - b[0], r.miny - b[1], r.maxx - b[2], r.maxy - b[3]].iter().fold(0.0f64, |a, x| a.max(x.abs()));
    worst.bbox = worst.bbox.max(dev);
    if dev > BBOX_PT { return Err(format!("bbox {dev}")); }
    let dev = (r.base - e.oracle.unwrap()[4]).abs();
    worst.base = worst.base.max(dev);
    if dev > 0.01 { return Err(format!("baseline {dev}")); }
    Ok(())
}

fn run(c: &Case, d: &mut Diagram) -> Result<(), String> {
    let font = c.font.unwrap_or(FontParams::ARTICLE_10PT);
    if let Err(e) = d.parse(c.preset.as_bytes(), c.source.as_bytes(), font, &StandardLatex) {
        return Err(format!("{}\t{}", e.reason, String::from_utf8_lossy(d.text(e.at))));
    }
    let (cells, labels) = boxes(c, d);
    d.layout(&cells, &labels).map(|_| ()).map_err(|e| format!("{}\t{}", e.reason, String::from_utf8_lossy(d.text(e.at))))
}

#[test]
fn model_and_unsupported_conformance() {
    let cases = full_cases();
    let (mut d, mut worst, mut den, mut failures) = (Diagram::new(), Worst::default(), 0, Vec::new());
    let (mut got_unsup, mut handled_extra) = (Vec::new(), Vec::new());
    for (c, ex) in &cases {
        let tag = format!("{}#{}", c.file, c.index);
        match run(c, &mut d) {
            Err(e) => {
                if c.status == "OK" { den += 1; failures.push(format!("{tag}: Unsupported: {e}")); }
                got_unsup.push(format!("{}\t{}\t{e}", c.file, c.index).trim_end().to_string());
            }
            Ok(()) if c.status == "OK" => {
                den += 1;
                for s in d.cells() {
                    let logged = c.cells.iter().any(|(r, col, _)| *r == s.row as usize + 1 && *col == s.col as usize + 1);
                    assert_eq!(s.has_node, logged, "{tag}: cell {}-{}", s.row + 1, s.col + 1);
                }
                assert_eq!(d.labels().len(), c.labels.len(), "{tag}: label count");
                if let Err(e) = compare(c, ex, &d, &mut worst) { failures.push(format!("{tag}: {e}")); }
            }
            Ok(()) => handled_extra.push(format!("{tag} ({}: {})", c.status, ex.detail)),
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
    assert!(den >= 196);
    let mut expected: Vec<String> = std::fs::read_to_string(dir().join("unsupported.tsv")).unwrap().lines().map(|l| l.trim_end().to_string()).collect();
    expected.sort(); got_unsup.sort();
    assert_eq!(got_unsup, expected);
    assert_eq!(handled_extra, ["20-arrow-styles#3 (SKIP: diagrams key)", "23-unknown-keys#8 (DIFF: matrix dimensions differ)"]);
}

#[test]
fn setbox_worked_example_and_edge_cases() {
    let (mut d, cases) = (Diagram::new(), all_cases());
    for (file, index, w, h, dp) in [("17-baseline", 14, 57.17142, 25.88748, 23.15279), ("17-baseline", 15, 56.80893, 13.22772, 3.65973)] {
        run(cases.iter().find(|c| c.file == file && c.index == index).unwrap(), &mut d).unwrap();
        let r = d.result();
        assert!((r.width - w).abs() < 2e-3 && (r.height - h).abs() < 2e-3 && (r.depth - dp).abs() < 2e-3);
    }
    run(cases.iter().find(|c| c.file == "01-square").unwrap(), &mut d).unwrap();
    let r = *d.result();
    assert!((r.matrix_w - 57.64163).abs() < 1e-3 && (r.matrix_h - 42.64579).abs() < 1e-3 && (r.matrix_d - 3.65971).abs() < 1e-3);
    assert!((r.width - 58.66599).abs() < 2e-3 && (r.height - 25.88748).abs() < 2e-3 && (r.depth - 26.35966).abs() < 2e-3);

    let paren = BoxDim { w: 3.8889, h: 7.5, d: 2.5 };
    let letter = BoxDim { w: 7.50002, h: 6.83331, d: 0.0 };
    for (src, cell, warns) in [
        (r"A \arrow[to=1-1]", letter, true), (r"A \arrow[to=1-1, start anchor=center]", letter, true),
        (r"A \arrow[to=1-1, end anchor=center, bend left]", letter, true), (r"A \arrow[loop, start anchor=center, bend left]", letter, true),
        (r"|[alias=Z]| A \arrow[from=Z, to=Z, start anchor=center, shift left]", letter, true),
        (r"( \arrow[to=1-1, start anchor=real center]", paren, true), (r"A \arrow[to=1-1, start anchor=real center]", letter, false),
        (r"A \arrow[to=1-1, start anchor=north]", letter, false), (r"A \arrow[to=1-1, start anchor=center, end anchor=center]", letter, false),
        (r"A \arrow[loop right, start anchor=center]", letter, false), (r"A \arrow[to=1-1, out=60, in=30, start anchor=center]", letter, false),
        (r"A \arrow[r, end anchor=center] & B", letter, false),
    ] {
        d.parse(b"", src.as_bytes(), FontParams::ARTICLE_10PT, &StandardLatex).unwrap();
        d.layout(&vec![cell; d.cells().len()], &vec![BoxDim::default(); d.labels().len()]).unwrap();
        assert_eq!(d.has_arrow_to_itself(), warns, "{src}");
    }

    for (src, w, h) in [(r"[column sep=-3cm] A & B", Some(0.0), None), (r"[row sep=-3cm] A \\ B", None, Some(0.0)), (r"[sep=-3cm] A & B \\ C & D", Some(0.0), Some(0.0))] {
        d.parse(b"", src.as_bytes(), FontParams::ARTICLE_10PT, &StandardLatex).unwrap();
        d.layout(&vec![letter; d.cells().len()], &[]).unwrap();
        let r = *d.result();
        assert!(r.matrix_w >= 0.0 && r.matrix_h >= 0.0 && r.matrix_d >= 0.0);
        if let Some(w) = w { assert_eq!(r.matrix_w, w); }
        if let Some(h) = h { assert_eq!(r.matrix_h, h); }
    }

    let mut res = |src: &str| {
        d.parse(b"", src.as_bytes(), FontParams::ARTICLE_10PT, &StandardLatex).unwrap();
        d.layout(&vec![letter; d.cells().len()], &[]).unwrap();
        (*d.result(), d.draw_list().items.iter().find_map(|i| match i { Item::CellBorder { rounded, .. } => Some(rounded.is_some()), _ => None }))
    };
    assert_eq!(res(r"[cells={nodes={draw}, text height=-1pt}] A"), res(r"[cells={nodes={draw}, text height=0pt}] A"));
    assert_eq!(res(r"[cells={nodes={draw}, text depth=-1pt}] A \\ B"), res(r"[cells={nodes={draw}, text depth=0pt}] A \\ B"));
    assert_ne!(res(r"[cells={text height=1pt}] A").0, res(r"[cells={text height=0pt}] A").0);
    assert_eq!(res(r"[cells={nodes={draw, rounded corners=-1pt}}] A").1, Some(true));
    assert_eq!(res(r"[cells={nodes={draw, rounded corners=-20pt}}] A").1, Some(true));
    assert_eq!(res(r"[cells={nodes={draw, rounded corners=0pt}}] A").1, Some(false));
}
