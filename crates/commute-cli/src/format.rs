//! Format and driver generation for `commute`.
use rstex_kpse as kpse;
use std::io::IsTerminal;
use std::path::PathBuf;

const DRIVER: &str = r"\documentclass{article}
\usepackage{amsmath,amssymb}
\usepackage{graphicx,xcolor}
\nofiles
\def\tikzcd{}
\def\endtikzcd{}
\let\arrow\relax \let\ar\relax \let\rar\relax \let\lar\relax \let\dar\relax \let\uar\relax
\let\urar\relax \let\ular\relax \let\drar\relax \let\dlar\relax \let\tikzcdmatrixname\relax
\newbox\commutebox
\makeatletter
\def\pgf@layerlist{main}
\newif\ifpgfpicture
\makeatother
\pdfinfoomitdate=1
\pdfsuppressptexinfo=-1
\pdfgentounicode=0
\pdfobjcompresslevel=0
\begin{document}
{\sbox0{$\relax$}}%
\everyjob{}%
\dump
";

pub fn library_format() -> Result<Vec<u8>, String> {
    let name = format!("commute-{:016x}", kpse::hash64(DRIVER.as_bytes()));
    let note = || {
        if std::io::stderr().is_terminal() { eprintln!("commute: building its format, once; this takes some seconds"); }
    };
    rstex_driver::autofmt::derived(name.as_bytes(), b"pdflatex", DRIVER.as_bytes(), &note)
        .ok_or_else(|| "cannot build a format: is a TeX Live tree installed?".to_string())
}

pub struct Driver { pub file: Vec<u8>, pub dir: Vec<u8> }

pub fn driver(document: Option<&[u8]>, usepackage: &[String], preamble_file: Option<&[u8]>, preamble_text: &[u8], preset: &[u8]) -> Result<Driver, String> {
    let mut text = Vec::with_capacity(document.map_or(0, <[u8]>::len) + 512);
    let has = |t: &[u8], name: &[u8]| t.windows(name.len()).any(|w| w == name);
    match document {
        Some(d) => {
            text.extend_from_slice(d);
            text.extend_from_slice(b"\n\\usepackage{amsmath,amssymb}\n\\usepackage{tikz-cd}\n\\usetikzlibrary{decorations.pathmorphing}\n");
        }
        None => {
            text.extend_from_slice(b"\\documentclass{article}\n");
            if !has(preamble_text, b"amsmath") { text.extend_from_slice(b"\\usepackage{amsmath}\n"); }
            if !has(preamble_text, b"amssymb") { text.extend_from_slice(b"\\usepackage{amssymb}\n"); }
            text.extend_from_slice(b"\\usepackage{tikz-cd}\n\\usetikzlibrary{decorations.pathmorphing}\n");
        }
    }
    for p in usepackage {
        text.extend_from_slice(b"\\usepackage");
        if !p.starts_with('[') { text.push(b'{'); }
        text.extend_from_slice(p.as_bytes());
        text.extend_from_slice(if p.starts_with('[') { b"\n" } else { b"}\n" });
    }
    if let Some(f) = preamble_file { text.extend_from_slice(b"\\input{"); text.extend_from_slice(f); text.extend_from_slice(b"}\n"); }
    if !preset.is_empty() { text.extend_from_slice(b"\\tikzcdset{"); text.extend_from_slice(preset); text.extend_from_slice(b"}\n"); }
    text.extend_from_slice(b"\\nofiles\n\\newbox\\commutebox\n\\pdfinfoomitdate=1\n\\pdfsuppressptexinfo=-1\n\\begin{document}\\relax\n\\commutesession\n\\end{document}\n");
    let dir: PathBuf = kpse::cache_dir().ok_or("no cache directory")?.join("commute").join(format!("{:016x}", kpse::hash64(&text)));
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let file = dir.join("driver.tex");
    if std::fs::read(&file).ok().as_deref() != Some(&text[..]) {
        let tmp = dir.join(format!("driver.tmp-{}", std::process::id()));
        std::fs::write(&tmp, &text).map_err(|e| format!("{}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, &file).map_err(|e| format!("{}: {e}", file.display()))?;
    }
    Ok(Driver { file: rstex_engine::platform::path_to_bytes(&file), dir: rstex_engine::platform::path_to_bytes(&dir) })
}
