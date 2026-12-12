//! Deterministic fuzz & adversarial tests across parser, layout, PDF, and SVG.

use commute::pdf::{self, Collect};
use commute::svg::{self, NoText};
use commute::{AllowAll, BoxDim, Color, Diagram, FontParams, Policy, StandardLatex};

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12; x ^= x << 25; x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize { (self.next() % n as u64) as usize }
    fn pick<'a>(&mut self, xs: &[&'a str]) -> &'a str { xs[self.below(xs.len())] }
}

const SOUP: &[&str] = &[
    "\\arrow", "\\ar", "\\rar", "\\lar", "\\dar", "\\uar", "\\urar", "\\ular", "\\drar", "\\dlar", "[", "]", "{", "}", "(", ")",
    "\"", "'", ",", "=", "&", "\\\\", "|", "|[", "]|", " ", "\n", "\n\n", "%", "\\", "#", "$", "^", "_", "~",
    "\\begin{matrix}", "\\end{matrix}", "\\begin", "\\end", "\\begin{tikzcd}", "\\end{tikzcd}", "\\par", "\\foo", "\\alpha", "\\&", "\\,",
    "r", "d", "l", "u", "rr", "dl", "A", "B", "1", "0", ".5", "-", "+", "*", "/", "1pt", "2ex", "3em", "1cm", "1e9", "99999999pt", "0pt",
    "to", "from", "to=", "from=", "1-2", "2-1", "X", "alias=X", "name=X",
    "shift left", "shift right", "shift left=", "shift={(1pt,2pt)}", "xshift=", "yshift=1pt", "transform canvas=", "{xshift=1pt}",
    "bend left", "bend right=", "in=", "out=", "looseness=", "in looseness=", "distance=", "min distance=", "max distance=", "loop", "loop right",
    "start anchor=", "end anchor=", "{[xshift=1ex]north}", "north east", "base", "mid west", "real center", "30", "-400", "1e300",
    "Rightarrow", "hook", "hook'", "two heads", "tail", "harpoon", "harpoon'", "maps to", "dash", "equal", "mapsto", "Mapsto", "rightsquigarrow",
    "squiggly", "squiggly={pre length=0pt}", "squiggly={post length=1000pt}", "dashed", "dotted", "dash pattern=on 1pt off 2pt", "dash pattern=",
    "line width=", "line width=0pt", "line width=.00001pt", "thick", "double", "double distance=", "double line", "draw=none", "draw=red", "red", "red!50!blue", "color=",
    "crossing over", "opacity=", "shorten=", "shorten <=", "shorten >=", "phantom", "description", "marking", "sloped", "swap",
    "near start", "pos=", "above", "below=1pt", "anchor=", "rotate=", "fill=", "font=", "font=\\tiny", "text=blue", "inner sep=", "outer sep=", "minimum width=",
    "row sep=", "column sep=", "sep=", "row sep=huge", "between origins", "between borders", "cramped", "cells=", "arrows=", "labels=", "nodes=", "diagrams=",
    "every arrow/.append style=", "every label/.append style=", "every cell/.append style=", "every matrix/.append style=", "every diagram/.append style=", "a/.style=", "a/.append style=", "a", "b/.style={a,a}", "a/.style={b,b}", "#1",
    "math mode=false", "ampersand replacement=\\&", "background color=", "crossing over clearance=", "baseline=", "baseline=(X.base)", "baseline=(current bounding box.center)",
    "baseline=(\\tikzcdmatrixname-1-1.north)", "arrow style=tikz", "arrow style=Latin Modern", "nodes in empty cells", "text height=", "text depth=", "draw", "rounded corners", "rounded corners=1000pt",
];

fn soup(r: &mut Rng) -> Vec<u8> {
    let mut s = if r.below(2) == 0 { String::from("[") } else { String::new() };
    for _ in 0..r.below(40) { s.push_str(r.pick(SOUP)); }
    s.into_bytes()
}

fn plausible(r: &mut Rng) -> Vec<u8> {
    let keys = |r: &mut Rng, s: &mut String| {
        for _ in 0..r.below(4) {
            s.push_str(r.pick(SOUP));
            if r.below(2) == 0 { s.push_str(r.pick(&["1pt", "2", "30", ".5", "-1ex", "red", "none", "north", "{(1pt,1pt)}", "1000000pt", "0pt"])); }
            s.push(',');
        }
    };
    let mut s = String::from("[");
    keys(r, &mut s); s.push(']');
    let (rows, cols) = (1 + r.below(3), 1 + r.below(3));
    for i in 0..rows {
        for j in 0..cols {
            if j > 0 { s.push('&'); }
            if r.below(4) > 0 { s.push_str("A "); }
            for _ in 0..r.below(3) {
                s.push_str("\\arrow[");
                s.push_str(r.pick(&["r", "d", "l", "u", "rd", "ul", "", "loop", "to=1-1", "from=1-1", "bend left"]));
                s.push(','); keys(r, &mut s);
                if r.below(2) == 0 {
                    s.push_str("\"f\"");
                    if r.below(2) == 0 { s.push_str("{name=X,"); keys(r, &mut s); s.push('}'); }
                }
                s.push(']');
            }
        }
        if i + 1 < rows { s.push_str("\\\\"); }
    }
    s.into_bytes()
}

fn mutate(r: &mut Rng, base: &[u8]) -> Vec<u8> {
    let mut v = base.to_vec();
    for _ in 0..1 + r.below(6) {
        if v.is_empty() { break; }
        let i = r.below(v.len());
        match r.below(6) {
            0 => v[i] = (r.next() & 0xff) as u8,
            1 => { v.remove(i); }
            2 => v.insert(i, b"\\{}[]\"&,=|%#"[r.below(12)]),
            3 => { let t = r.pick(SOUP).as_bytes().to_vec(); v.splice(i..i, t); }
            4 => { let j = i + r.below((v.len() - i).min(40)); let seg = v[i..j].to_vec(); v.splice(j..j, seg); }
            _ => v.truncate(i),
        }
    }
    v
}

fn measure(r: &mut Rng) -> BoxDim {
    let pick = |r: &mut Rng| match r.below(12) {
        0 => 0.0, 1 => f64::NAN, 2 => f64::INFINITY, 3 => f64::NEG_INFINITY,
        4 => 1e300, 5 => -1e300, 6 => 16383.99999, 7 => -5.0,
        _ => (r.next() % 2000) as f64 / 100.0,
    };
    BoxDim { w: pick(r), h: pick(r), d: pick(r) }
}

#[allow(clippy::too_many_arguments)]
fn run(d: &mut Diagram, r: &mut Rng, input: &[u8], preset: &[u8], font: FontParams, policy: &dyn Policy, pdf_buf: &mut Vec<u8>, stats: &mut [u64; 3]) {
    if d.parse(preset, input, font, policy).is_err() { return; }
    stats[0] += 1;
    let cells: Vec<BoxDim> = d.cells().iter().map(|_| measure(r)).collect();
    let labels: Vec<BoxDim> = d.labels().iter().map(|_| measure(r)).collect();
    for s in 0..d.cells().len() { let _ = d.cell_content(s).count(); }
    if d.layout(&cells, &labels).is_err() { return; }
    stats[1] += 1;
    let mut sink = Collect::default();
    pdf::emit(d, Color::BLACK, pdf_buf, &mut sink);
    let mut depth = 0i64;
    for t in sink.ops.split(|c| *c == b' ' || *c == b'\n') {
        match t { b"q" => depth += 1, b"Q" => depth -= 1, _ => {} }
        assert!(depth >= 0, "unbalanced: {}", String::from_utf8_lossy(input));
    }
    assert_eq!(depth, 0);
    let mut out = Vec::new();
    svg::emit(d, Color::BLACK, &mut out, &mut NoText);
    assert!(out.ends_with(b"</svg>\n"));
    stats[2] += 1;
}

#[test]
fn no_input_panics() {
    let iters: u64 = std::env::var("COMMUTE_FUZZ_ITERS").ok().and_then(|s| s.parse().ok()).unwrap_or(150_000);
    let mut names: Vec<_> = std::fs::read_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/cd")).unwrap().map(|e| e.unwrap().path()).collect();
    names.sort();
    let mut corpus: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
    for p in names {
        for line in std::fs::read_to_string(&p).unwrap().lines() {
            let r: Vec<&str> = line.split('\t').collect();
            match r[0] {
                "D" => corpus.push((Vec::new(), Vec::new())),
                "P" => corpus.last_mut().unwrap().0 = r[1].replace("^^J", "\n").replace("^^I", "\t").into_bytes(),
                "S" => corpus.last_mut().unwrap().1 = r[1].replace("^^J", "\n").replace("^^I", "\t").into_bytes(),
                _ => {}
            }
        }
    }
    let (mut r, mut d, mut pdf_buf, mut stats) = (Rng(0x9E37_79B9_7F4A_7C15), Diagram::new(), Vec::new(), [0u64; 3]);
    let fonts = [
        FontParams::ARTICLE_10PT, FontParams { ex: 0.0, em: 0.0, rt: 0.0, ax: 0.0 },
        FontParams { ex: 1e9, em: 1e9, rt: 1e-9, ax: -1e9 },
        FontParams { ex: f64::NAN, em: f64::INFINITY, rt: f64::NAN, ax: f64::NEG_INFINITY },
    ];
    for i in 0..iters {
        let font = if i % 8 == 0 { fonts[r.below(fonts.len())] } else { FontParams::ARTICLE_10PT };
        let (input, preset) = match i % 8 {
            0 => { let n = r.below(120); ((0..n).map(|_| (r.next() & 0xff) as u8).collect(), Vec::new()) }
            1 | 2 => (soup(&mut r), Vec::new()),
            3 => (soup(&mut r), soup(&mut r)),
            4 | 5 => (plausible(&mut r), Vec::new()),
            _ => { let (p, b) = &corpus[r.below(corpus.len())]; (mutate(&mut r, b), p.clone()) }
        };
        let policy: &dyn Policy = if i % 2 == 0 { &StandardLatex } else { &AllowAll };
        run(&mut d, &mut r, &input, &preset, font, policy, &mut pdf_buf, &mut stats);
    }
    assert!(stats[2] > iters / 50, "too few inputs reach the backends: {stats:?}");
}

#[test]
fn pathological_inputs_are_refused_or_survive() {
    let (mut d, mut scratch, mut out) = (Diagram::new(), Vec::new(), Vec::new());
    let long = |s: &str, n: usize| s.repeat(n);
    let inputs = [
        long("{", 200_000), long("}", 200_000), long("[", 200_000), long("\\", 200_001),
        long("&", 200_000), long("\\\\", 100_000), long("\\arrow[r]", 20_000), long("\\arrow[", 20_000),
        format!("\\arrow[r,{}]", long("r", 200_000)), format!("\\arrow[{}]", long("l,", 100_000)),
        format!("\\arrow[r,shorten={}1pt{}]", long("(", 50_000), long(")", 50_000)),
        format!("\\arrow[r,shorten={}1pt]", long("-", 100_000)),
        format!("\\arrow[{}r{}]", long("nodes={", 10_000), long("}", 10_000)),
        format!("[cells={{{}inner sep=1pt{}}}]A", long("nodes={", 10_000), long("}", 10_000)),
        r"[a/.style={a}]\arrow[a]".into(),
        r"[a/.style={b,b,b,b,b,b,b,b},b/.style={c,c,c,c,c,c,c,c},c/.style={d,d,d,d,d,d,d,d},d/.style={e,e,e,e,e,e,e,e},e/.style={f,f,f,f,f,f,f,f},f/.style={g,g,g,g,g,g,g,g},g/.style={r}]\arrow[a]".into(),
        r"[column sep=100000pt]A\arrow[r,squiggly,line width=.00001pt]&B".into(),
        r"[column sep=100000pt]A\arrow[r,squiggly,line width=0pt]&B".into(),
        r"[column sep=100000pt]A\arrow[r,squiggly,bend left,line width=.00001pt]&B".into(),
        r"A\arrow[r,start anchor=1e300]&B".into(),
        format!("A\\arrow[r,in={},out=9]&B", long("9", 400)),
        format!("A\\arrow[{}]", long("to=1-1,", 10_000)),
        long("\\begin{matrix}", 100), long("\\end{matrix}", 100),
        String::from_utf8_lossy(&[0xff, 0xfe, b'\\', 0xff, b'{', 0x80, b'}']).into_owned(),
    ];
    for s in &inputs {
        for policy in [&StandardLatex as &dyn Policy, &AllowAll] {
            if d.parse(b"", s.as_bytes(), FontParams::ARTICLE_10PT, policy).is_ok() {
                let cells = vec![BoxDim { w: 5.0, h: 5.0, d: 1.0 }; d.cells().len()];
                let labels = vec![BoxDim::default(); d.labels().len()];
                if d.layout(&cells, &labels).is_ok() {
                    pdf::emit(&d, Color::BLACK, &mut scratch, &mut Collect::default());
                    out.clear();
                    svg::emit(&d, Color::BLACK, &mut out, &mut NoText);
                }
            }
        }
    }
}
