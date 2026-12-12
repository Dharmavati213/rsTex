//! xcolor base colours and mix expressions (`red!50!blue`).

#[derive(Copy, Clone, Debug, PartialEq)]
pub enum Color { Gray(f64), Rgb(f64, f64, f64), Cmyk(f64, f64, f64, f64) }

impl Color {
    pub const BLACK: Color = Color::Gray(0.0);
    pub const WHITE: Color = Color::Gray(1.0);
}

#[derive(Copy, Clone, PartialEq)]
enum Model { Gray, Rgb, Cmyk }

struct Base { name: &'static [u8], model: Model, gray: f64, rgb: [f64; 3], cmyk: [f64; 4] }

const fn b(name: &'static [u8], model: Model, gray: f64, rgb: [f64; 3], cmyk: [f64; 4]) -> Base {
    Base { name, model, gray, rgb, cmyk }
}

static BASES: [Base; 19] = [
    b(b"red", Model::Rgb, 0.3, [1.0, 0.0, 0.0], [0.0, 1.0, 1.0, 0.0]),
    b(b"green", Model::Rgb, 0.59, [0.0, 1.0, 0.0], [1.0, 0.0, 1.0, 0.0]),
    b(b"blue", Model::Rgb, 0.11, [0.0, 0.0, 1.0], [1.0, 1.0, 0.0, 0.0]),
    b(b"brown", Model::Rgb, 0.5475, [0.75, 0.5, 0.25], [0.0, 0.25, 0.5, 0.25]),
    b(b"lime", Model::Rgb, 0.815, [0.75, 1.0, 0.0], [0.25, 0.0, 1.0, 0.0]),
    b(b"orange", Model::Rgb, 0.595, [1.0, 0.5, 0.0], [0.0, 0.5, 1.0, 0.0]),
    b(b"pink", Model::Rgb, 0.825, [1.0, 0.75, 0.75], [0.0, 0.25, 0.25, 0.0]),
    b(b"purple", Model::Rgb, 0.2525, [0.75, 0.0, 0.25], [0.0, 0.75, 0.5, 0.25]),
    b(b"teal", Model::Rgb, 0.35, [0.0, 0.5, 0.5], [0.5, 0.0, 0.0, 0.5]),
    b(b"violet", Model::Rgb, 0.205, [0.5, 0.0, 0.5], [0.0, 0.5, 0.0, 0.5]),
    b(b"cyan", Model::Cmyk, 0.7, [0.0, 1.0, 1.0], [1.0, 0.0, 0.0, 0.0]),
    b(b"magenta", Model::Cmyk, 0.41, [1.0, 0.0, 1.0], [0.0, 1.0, 0.0, 0.0]),
    b(b"yellow", Model::Cmyk, 0.89, [1.0, 1.0, 0.0], [0.0, 0.0, 1.0, 0.0]),
    b(b"olive", Model::Cmyk, 0.4945, [0.5, 0.5, 0.0], [0.0, 0.0, 1.0, 0.5]),
    b(b"black", Model::Gray, 0.0, [0.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0]),
    b(b"darkgray", Model::Gray, 0.25, [0.25, 0.25, 0.25], [0.0, 0.0, 0.0, 0.75]),
    b(b"gray", Model::Gray, 0.5, [0.5, 0.5, 0.5], [0.0, 0.0, 0.0, 0.5]),
    b(b"lightgray", Model::Gray, 0.75, [0.75, 0.75, 0.75], [0.0, 0.0, 0.0, 0.25]),
    b(b"white", Model::Gray, 1.0, [1.0, 1.0, 1.0], [0.0, 0.0, 0.0, 0.0]),
];

pub fn base_colors() -> impl Iterator<Item = (&'static [u8], Color)> {
    BASES.iter().map(|b| (b.name, match b.model {
        Model::Gray => Color::Gray(b.gray),
        Model::Rgb => Color::Rgb(b.rgb[0], b.rgb[1], b.rgb[2]),
        Model::Cmyk => Color::Cmyk(b.cmyk[0], b.cmyk[1], b.cmyk[2], b.cmyk[3]),
    }))
}

fn base(name: &[u8]) -> Option<&'static Base> { BASES.iter().find(|b| b.name == name) }

fn percent(s: &[u8]) -> Option<f64> {
    if s.is_empty() || s.len() > 12 { return None; }
    let (mut mant, mut den, mut seen_dot, mut digits) = (0.0f64, 1.0f64, false, 0);
    for &c in s {
        match c {
            b'0'..=b'9' => { mant = mant * 10.0 + f64::from(c - b'0'); digits += 1; if seen_dot { den *= 10.0; } }
            b'.' if !seen_dot => seen_dot = true,
            _ => return None,
        }
    }
    let v = mant / den;
    if digits == 0 || v > 100.0 { None } else { Some(v / 100.0) }
}

fn trim(mut s: &[u8]) -> &[u8] {
    while let [b' ' | b'\n' | b'\t', rest @ ..] = s { s = rest; }
    while let [rest @ .., b' ' | b'\n' | b'\t'] = s { s = rest; }
    s
}

pub(crate) fn looks_like_color(s: &[u8]) -> bool { s.contains(&b'!') || base(s).is_some() }

pub(crate) fn parse(s: &[u8]) -> Option<Color> {
    let mut parts = s.split(|&c| c == b'!');
    let first = base(trim(parts.next()?))?;
    let mut model = first.model;
    let mut it = s.split(|&c| c == b'!').skip(1);
    while let Some(p) = it.next() {
        percent(trim(p))?;
        if let Some(n) = it.next() {
            let n = base(trim(n))?;
            if model == Model::Gray { model = n.model; }
        }
    }
    let load = |b: &Base| match model {
        Model::Gray => [b.gray, 0.0, 0.0, 0.0],
        Model::Rgb => [b.rgb[0], b.rgb[1], b.rgb[2], 0.0],
        Model::Cmyk => b.cmyk,
    };
    let mut c = load(first);
    while let Some(p) = parts.next() {
        let p = percent(trim(p))?;
        let next = match parts.next() { Some(n) => base(trim(n))?, None => base(b"white")? };
        let o = load(next);
        for i in 0..4 { c[i] = p * c[i] + (1.0 - p) * o[i]; }
    }
    Some(match model {
        Model::Gray => Color::Gray(c[0]),
        Model::Rgb => Color::Rgb(c[0], c[1], c[2]),
        Model::Cmyk => Color::Cmyk(c[0], c[1], c[2], c[3]),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pdflatex_mixes_and_rejects() {
        for (s, want) in [
            (&b"black!30!red"[..], &[0.7, 0.0, 0.0][..]), (b"red!30!black", &[0.3, 0.0, 0.0]),
            (b"red!30", &[1.0, 0.7, 0.7]), (b"cyan!50", &[0.5, 0.0, 0.0, 0.0]),
            (b"cyan!50!red", &[0.5, 0.5, 0.5, 0.0]), (b"red!50!cyan", &[0.5, 0.5, 0.5]),
            (b"black!50", &[0.5]), (b"orange", &[1.0, 0.5, 0.0]),
            (b"red!20!blue!40!green", &[0.08, 0.6, 0.32]), (b"yellow!50!black", &[0.0, 0.0, 0.5, 0.5]),
        ] {
            let c = parse(s).unwrap();
            let got: &[f64] = match &c { Color::Gray(g) => &[*g], Color::Rgb(r, g, b) => &[*r, *g, *b], Color::Cmyk(a, b, c, d) => &[*a, *b, *c, *d] };
            assert_eq!(got.len(), want.len());
            for (a, b) in got.iter().zip(want) { assert!((a - b).abs() < 1e-9, "{c:?} {want:?}"); }
        }
        for s in [&b"foo"[..], b"", b"red!", b"red!x", b"red!50!foo", b"-red", b".!50!red", b"red!200", b"!!", b"red!!+"] {
            assert_eq!(parse(s), None);
        }
    }
}
