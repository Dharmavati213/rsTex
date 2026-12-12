//! Shared testdata table reader.

use commute::{BoxDim, Diagram, FontParams};

#[allow(dead_code)]
#[derive(Default, Clone)]
pub struct Case {
    pub file: String, pub index: usize, pub status: String, pub preset: String, pub source: String,
    pub font: Option<FontParams>, pub cells: Vec<(usize, usize, BoxDim)>, pub labels: Vec<BoxDim>,
}

pub fn f(s: &str) -> f64 { s.parse().unwrap_or_else(|_| panic!("not a number: {s}")) }
pub fn unesc(s: &str) -> String { s.replace("^^J", "\n").replace("^^I", "\t") }
pub fn dir() -> std::path::PathBuf { std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata") }

pub fn all_cases_with<E: Default>(mut extra: impl FnMut(&mut E, &[&str])) -> Vec<(Case, E)> {
    let mut names: Vec<_> = std::fs::read_dir(dir().join("cd")).unwrap().map(|e| e.unwrap().path()).collect();
    names.sort();
    let mut out: Vec<(Case, E)> = Vec::new();
    for p in names {
        for line in std::fs::read_to_string(&p).unwrap().lines() {
            let r: Vec<&str> = line.split('\t').collect();
            if r[0] == "D" {
                let mut e = E::default();
                extra(&mut e, &r);
                out.push((Case { file: r[1].to_string(), index: r[2].parse().unwrap(), status: r[3].to_string(), ..Case::default() }, e));
            } else {
                let (c, e) = out.last_mut().unwrap();
                match r[0] {
                    "P" => c.preset = unesc(r[1]),
                    "S" => c.source = unesc(r[1]),
                    "F" => c.font = Some(FontParams { ex: f(r[1]), em: f(r[2]), rt: f(r[3]), ax: f(r[4]) }),
                    "C" => c.cells.push((r[1].parse().unwrap(), r[2].parse().unwrap(), BoxDim { w: f(r[3]), h: f(r[4]), d: f(r[5]) })),
                    "L" => c.labels.push(BoxDim { w: f(r[1]), h: f(r[2]), d: f(r[3]) }),
                    _ => extra(e, &r),
                }
            }
        }
    }
    out
}

pub fn all_cases() -> Vec<Case> { all_cases_with::<()>(|_, _| {}).into_iter().map(|(c, _)| c).collect() }

pub fn boxes(c: &Case, d: &Diagram) -> (Vec<BoxDim>, Vec<BoxDim>) {
    let cells = d.cells().iter().map(|s| {
        c.cells.iter().find(|(r, col, _)| *r == s.row as usize + 1 && *col == s.col as usize + 1).map_or(BoxDim::default(), |x| x.2)
    }).collect();
    let mut labels = c.labels.clone();
    labels.resize(d.labels().len().max(labels.len()), BoxDim::default());
    (cells, labels)
}
