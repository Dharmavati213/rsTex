//! Batch harness for `tests/corpus/cd/compare_library.py`.

use std::io::{BufRead, Write};

use commute::pdf::{self, Collect};
use commute::{AllowAll, BoxDim, Color, Diagram, FontParams, Policy, StandardLatex};

fn sp(s: &str) -> f64 { s.parse::<i64>().unwrap_or(0) as f64 / 65536.0 }

fn bytes<R: BufRead>(r: &mut R, n: usize) -> Vec<u8> {
    let mut v = vec![0; n + 1];
    r.read_exact(&mut v).unwrap();
    v.pop();
    v
}

fn main() {
    let (stdin, stdout) = (std::io::stdin(), std::io::stdout());
    let (mut input, mut out) = (stdin.lock(), std::io::BufWriter::new(stdout.lock()));
    let (mut d, mut scratch, mut line) = (Diagram::new(), Vec::new(), String::new());
    let (mut name, mut font, mut ambient) = (String::new(), FontParams::ARTICLE_10PT, Color::BLACK);
    let (mut cells, mut labels, mut preset): (Vec<(u32, u32, BoxDim)>, Vec<BoxDim>, Vec<u8>) = (Vec::new(), Vec::new(), Vec::new());
    let mut only_parse: Option<&dyn Policy> = None;
    loop {
        line.clear();
        if input.read_line(&mut line).unwrap() == 0 { break; }
        let f: Vec<&str> = line.split_whitespace().collect();
        match f.first().copied() {
            Some("JOB") => { name = f[1].to_string(); cells.clear(); labels.clear(); preset.clear(); ambient = Color::BLACK; }
            Some("FONT") => font = FontParams { ex: sp(f[1]), em: sp(f[2]), rt: sp(f[3]), ax: sp(f[4]) },
            Some("AMBIENT") => {
                let c: Vec<f64> = f[2..].iter().map(|x| x.parse::<f64>().unwrap() / 1000.0).collect();
                ambient = match c.len() { 1 => Color::Gray(c[0]), 3 => Color::Rgb(c[0], c[1], c[2]), _ => Color::Cmyk(c[0], c[1], c[2], c[3]) };
            }
            Some("CELL") => cells.push((f[1].parse().unwrap(), f[2].parse().unwrap(), BoxDim { w: sp(f[3]), h: sp(f[4]), d: sp(f[5]) })),
            Some("LABEL") => labels.push(BoxDim { w: sp(f[1]), h: sp(f[2]), d: sp(f[3]) }),
            Some("PRESET") => preset = bytes(&mut input, f[1].parse().unwrap()),
            Some("PARSE") => only_parse = Some(if f[1] == "standard" { &StandardLatex } else { &AllowAll }),
            Some("ENV") => {
                let env = bytes(&mut input, f[1].parse().unwrap());
                if let Some(policy) = only_parse {
                    match d.parse(&preset, &env, font, policy) {
                        Ok(()) => writeln!(out, "RES {name} ok").unwrap(),
                        Err(u) => writeln!(out, "RES {name} declined {}", u.reason).unwrap(),
                    }
                    continue;
                }
                run(&mut d, &mut out, &name, font, ambient, &preset, &env, &cells, &labels, &mut scratch);
            }
            _ => {}
        }
    }
    out.flush().unwrap();
}

#[allow(clippy::too_many_arguments)]
fn run<W: Write>(d: &mut Diagram, out: &mut W, name: &str, font: FontParams, ambient: Color, preset: &[u8], env: &[u8], cells: &[(u32, u32, BoxDim)], labels: &[BoxDim], scratch: &mut Vec<u8>) {
    if let Err(u) = d.parse(preset, env, font, &AllowAll) {
        write!(out, "RES {name} declined {}\t", u.reason).unwrap();
        let at: Vec<u8> = d.text(u.at).iter().copied().filter(|&c| c != b'\n').take(60).collect();
        out.write_all(&at).unwrap();
        writeln!(out).unwrap();
        return;
    }
    let (mut cdims, mut bad, mut used) = (Vec::with_capacity(d.cells().len()), None, 0);
    for c in d.cells() {
        let found = cells.iter().find(|x| x.0 == c.row + 1 && x.1 == c.col + 1);
        if c.has_node && found.is_none() { bad = Some(format!("no box for the node in {}-{}", c.row + 1, c.col + 1)); }
        if !c.has_node && found.is_some() { bad = Some(format!("a box for a cell without a node, {}-{}", c.row + 1, c.col + 1)); }
        used += usize::from(found.is_some());
        cdims.push(found.map_or(BoxDim::default(), |x| x.2));
    }
    if used != cells.len() { bad = bad.or(Some(format!("{} boxes for {} nodes", cells.len(), used))); }
    if labels.len() != d.labels().len() { bad = bad.or(Some(format!("{} label boxes for {} labels", labels.len(), d.labels().len()))); }
    if let Some(b) = bad { writeln!(out, "RES {name} boxes {b}").unwrap(); return; }
    if let Err(u) = d.layout(&cdims, labels) { writeln!(out, "RES {name} declined {}", u.reason).unwrap(); return; }
    let (r, mut c) = (*d.result(), Collect::default());
    pdf::emit(d, ambient, scratch, &mut c);
    let s = |x: f64| (x * 65536.0).round() as i64;
    writeln!(out, "RES {name} ok").unwrap();
    writeln!(out, "BOX {} {} {} {} {} {} {} {}", s(r.minx), s(r.miny), s(r.maxx), s(r.maxy), s(r.base), s(r.width), s(r.height), s(r.depth)).unwrap();
    writeln!(out, "OPS {}", c.ops.len()).unwrap();
    out.write_all(&c.ops).unwrap();
    writeln!(out).unwrap();
}
