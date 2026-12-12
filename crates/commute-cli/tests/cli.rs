//! Integration tests for the `commute` CLI.
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const SQUARE: &str = "x\n\\begin{tikzcd}\nA \\arrow[r,\"f\"] \\arrow[d,\"g\"'] & B \\arrow[d,\"h\"] \\\\\nC \\arrow[r,\"k\"'] & D\n\\end{tikzcd}\ny\n";
const CACHE_VAR: &str = if cfg!(windows) { "LOCALAPPDATA" } else if cfg!(target_os = "macos") { "HOME" } else { "XDG_CACHE_HOME" };

fn tmp(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn commute() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_commute"));
    c.env(CACHE_VAR, Path::new(env!("CARGO_TARGET_TMPDIR")).join("cache")).stdin(Stdio::null());
    c
}

fn tree() -> bool {
    static THERE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *THERE.get_or_init(|| {
        let input = tmp("tree-probe").join("a.tex");
        std::fs::write(&input, "A").unwrap();
        commute().arg(&input).output().unwrap().status.code() != Some(2)
    })
}

fn armed() -> bool {
    let out = commute().arg("--check-tree").output().unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    let armed = said.lines().any(|l| l.starts_with("path=tikz-cd state=armed"));
    assert!(armed || said.lines().any(|l| l.starts_with("path=tikz-cd state=off")), "{said}");
    armed
}

fn pdf_normal(pdf: &Path) -> Vec<u8> {
    let Ok(out) = Command::new("qpdf").args(["--qdf", "--object-streams=disable", "--deterministic-id"]).arg(pdf).arg("-").output() else { return Vec::new() };
    let (mut res, mut i) = (Vec::with_capacity(out.stdout.len()), 0);
    while i < out.stdout.len() {
        res.push(out.stdout[i]);
        if out.stdout[i] == b'/' && out.stdout.get(i + 1) == Some(&b'F') {
            i += 2;
            res.push(b'F');
            while out.stdout.get(i).is_some_and(u8::is_ascii_digit) { i += 1; }
            continue;
        }
        i += 1;
    }
    if let Some(at) = res.windows(6).rposition(|w| w == b"\nxref\n") { res.truncate(at); }
    res
}

fn qpdf_stream(pdf: &Path) -> Option<String> {
    let out = Command::new("qpdf").args(["--qdf", "--object-streams=disable"]).arg(pdf).arg("-").output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let s = text.find("stream\n")? + 7;
    Some(text[s..s + text[s..].find("endstream")?].to_string())
}

fn media_box(pdf: &[u8]) -> (f64, f64) {
    let text = String::from_utf8_lossy(pdf);
    let at = text.find("/MediaBox [0 0 ").unwrap() + 15;
    let mut it = text[at..at + text[at..].find(']').unwrap()].split_whitespace().map(|x| x.parse::<f64>().unwrap());
    (it.next().unwrap(), it.next().unwrap())
}

#[test]
fn writes_a_cropped_pdf_and_svg() {
    if !tree() { return; }
    let dir = tmp("square");
    let input = dir.join("square.tex");
    std::fs::write(&input, SQUARE).unwrap();
    let out = commute().arg("--box").arg(&input).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(said.trim_end().ends_with("pt") && said.lines().count() == 1 && out.stderr.is_empty());
    let pdf = std::fs::read(dir.join("square.pdf")).unwrap();
    assert!(pdf.starts_with(b"%PDF-") && pdf.ends_with(b"%%EOF\n"));
    let (w, h) = media_box(&pdf);
    assert!(w > 40.0 && w < 90.0 && h > 30.0 && h < 70.0, "{w} {h}");
    if let Some(stream) = qpdf_stream(&dir.join("square.pdf")) { assert_eq!(stream.matches(" Tf ").count(), 8); }
    let text = String::from_utf8_lossy(&pdf);
    assert!(text.contains("+CMMI10") && text.contains("/FontFile"));
    let svg = std::fs::read_to_string(dir.join("square.svg")).unwrap();
    assert!(svg.starts_with("<svg ") && svg.ends_with("</svg>\n") && !svg.contains("<text"));
    assert_eq!(svg.matches("<path").count(), 16);
    assert_eq!(svg.matches("<g ").count(), svg.matches("</g>").count());
    if let Ok(o) = Command::new("qpdf").arg("--check").arg(dir.join("square.pdf")).output() {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stdout));
    }
}

#[test]
fn stdin_opacity_and_unwritable() {
    if !tree() { return; }
    let dir = tmp("stdin-misc");
    let mut child = commute().args(["-", "-o"]).arg(&dir).args(["--stem", "d", "--svg"]).stdin(Stdio::piped()).spawn().unwrap();
    std::io::Write::write_all(child.stdin.as_mut().unwrap(), br"[sep=large] \alpha \arrow[r,hook] & \mathrm{Hom}").unwrap();
    assert!(child.wait().unwrap().success() && dir.join("d.svg").exists() && !dir.join("d.pdf").exists());

    let op = dir.join("o.tex");
    std::fs::write(&op, r#"A \arrow[r,opacity=0.5,"f"] & B"#).unwrap();
    assert!(commute().arg(&op).status().unwrap().success());
    let pdf = String::from_utf8_lossy(&std::fs::read(dir.join("o.pdf")).unwrap()).into_owned();
    assert!(pdf.contains("/pgf@CA0.5 << /CA 0.5 >>") && pdf.contains("/pgf@ca0.5 << /ca 0.5 >>"));
    assert!(std::fs::read_to_string(dir.join("o.svg")).unwrap().contains("opacity=\"0.5\""));

    let u = dir.join("u.tex");
    std::fs::write(&u, "A").unwrap();
    std::fs::create_dir(dir.join("u.svg")).unwrap();
    let out = commute().arg(&u).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("cannot write"));
}

#[test]
fn several_diagrams_and_recovery() {
    if !tree() { return; }
    let dir = tmp("several");
    let input = dir.join("s.tex");
    std::fs::write(&input, "\\begin{tikzcd} A \\arrow[r] & B \\end{tikzcd}\n\\begin{tikzcd} A \\arrow[r,-Stealth] & B \\end{tikzcd}\n\\begin{tikzcd}[baseline=1ex] A \\arrow[to=3-3] \\end{tikzcd}\n\\begin{tikzcd} A \\arrow[r,Rightarrow,\"f\"] & \\Unheard \\end{tikzcd}\n\\begin{tikzcd} A \\arrow[r,Rightarrow,\"f\"] & B \\end{tikzcd}\n").unwrap();
    let out = commute().arg(&input).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("diagram 2 (line 2): not handled: unknown arrow key: -Stealth") && err.contains("diagram 3 (line 3): not handled: arrow end is not a node") && err.contains("diagram 4 (line 4): not handled: an undefined control sequence in a cell: \\Unheard"), "{err}");
    for (n, there) in [(1, true), (2, false), (3, false), (4, false), (5, true)] {
        assert_eq!((dir.join(format!("s-{n}.pdf")).exists(), dir.join(format!("s-{n}.svg")).exists()), (there, there));
    }

    let s2 = dir.join("surv.tex");
    std::fs::write(&s2, "\\begin{tikzcd}\\texttt{x_y}\\end{tikzcd}\n\\begin{tikzcd}\\write18{x}\\end{tikzcd}\n\\begin{tikzcd}\\texttt{u^v}\\end{tikzcd}\n\\begin{tikzcd}A\\end{tikzcd}\n\\begin{tikzcd}\\vskip 1pt\\end{tikzcd}\n\\begin{tikzcd}\\frac{a}\\end{tikzcd}\n\\begin{tikzcd}B\\end{tikzcd}\n").unwrap();
    let out = commute().arg(&s2).output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1));
    assert!(err.contains("diagram 1 (line 1): ! ") && err.contains("diagram 3 (line 3): ! ") && err.contains("diagram 5 (line 5): not handled") && err.contains("diagram 6 (line 6): not handled") && !err.contains("not reached"), "{err}");
    for (n, there) in [(1, false), (2, true), (3, false), (4, true), (5, false), (6, false), (7, true)] {
        assert_eq!(dir.join(format!("surv-{n}.pdf")).exists(), there, "{n}: {err}");
    }
}

#[test]
fn many_in_one_file_matches_individual() {
    if !tree() { return; }
    let dir = tmp("many");
    let bodies = [
        r#"A \arrow[r,"f"] & \mathbb{B}"#,
        r#"\mathfrak{g} \arrow[d,red,"\alpha"'] \\ \textcolor{blue}{H}"#,
        r#"A \arrow[r,"f"] & \mathbb{B}"#,
        r#"\frac{a}{b} \arrow[r,bend left,dashed] & \sqrt{x} \arrow[l,opacity=0.5,"\xrightarrow{y}"]"#,
    ];
    let preset = ["every arrow/.append style={thick}"];
    std::fs::write(dir.join("all.tex"), bodies.iter().map(|b| format!("\\begin{{tikzcd}}{b}\\end{{tikzcd}}\n")).collect::<String>()).unwrap();
    assert!(commute().arg("--preset").args(preset).arg(dir.join("all.tex")).status().unwrap().success());
    for (k, b) in bodies.iter().enumerate() {
        let name = format!("one{k}");
        std::fs::write(dir.join(format!("{name}.tex")), format!("\\begin{{tikzcd}}{b}\\end{{tikzcd}}\n")).unwrap();
        assert!(commute().arg("--preset").args(preset).arg(dir.join(format!("{name}.tex"))).status().unwrap().success());
        assert_eq!(std::fs::read(dir.join(format!("{name}.svg"))).unwrap(), std::fs::read(dir.join(format!("all-{}.svg", k + 1))).unwrap());
        assert_eq!(pdf_normal(&dir.join(format!("{name}.pdf"))), pdf_normal(&dir.join(format!("all-{}.pdf", k + 1))));
    }
    let first = std::fs::read(dir.join("one0.pdf")).unwrap();
    assert!(commute().arg("--preset").args(preset).arg(dir.join("one0.tex")).status().unwrap().success());
    assert_eq!(first, std::fs::read(dir.join("one0.pdf")).unwrap());
}

#[test]
fn preamble_document_and_real_pgf() {
    if !tree() { return; }
    let dir = tmp("preamble");
    std::fs::write(dir.join("pre.tex"), "\\newcommand{\\Thing}{\\mathscr{T}}\n\\tikzcdset{arrow style=tikz}\n").unwrap();
    std::fs::write(dir.join("d.tex"), "\\Thing \\arrow[r] & B \\\\ C & D").unwrap();
    let out = commute().current_dir(&dir).args(["--usepackage", "mathrsfs", "--preamble", "pre.tex", "d.tex"]).output().unwrap();
    let want = if armed() { Some(0) } else { Some(3) };
    assert_eq!(out.status.code(), want);
    assert_eq!(dir.join("d.svg").exists(), want == Some(0));
    let first = std::fs::read(dir.join("d.pdf")).unwrap();
    std::fs::remove_file(dir.join("d.pdf")).unwrap();
    assert_eq!(commute().current_dir(&dir).args(["--usepackage", "mathrsfs", "--preamble", "pre.tex", "d.tex"]).status().unwrap().code(), want);
    assert_eq!(first, std::fs::read(dir.join("d.pdf")).unwrap());

    std::fs::write(dir.join("doc.tex"), "\\documentclass[12pt]{article}\n\\usepackage{tikz-cd}\n\\newcommand{\\Mine}{M}\n\\begin{document}\n\\begin{tikzcd}\\Mine \\arrow[r] & B\\end{tikzcd}\n\\begin{tikzcd}\\Mine\\end{tikzcd}\n\\end{document}\n").unwrap();
    assert_eq!(commute().current_dir(&dir).arg("doc.tex").status().unwrap().code(), want);
    assert!(dir.join("doc-1.pdf").exists() && dir.join("doc-2.pdf").exists());

    std::fs::write(dir.join("r.tex"), "A \\arrow[r,-Stealth] & B").unwrap();
    assert_eq!(commute().current_dir(&dir).arg("r.tex").status().unwrap().code(), Some(1));
    let out = commute().current_dir(&dir).args(["--real-pgf", "r.tex"]).output().unwrap();
    assert_eq!(out.status.code(), Some(3));
    assert!(dir.join("r.pdf").exists() && String::from_utf8_lossy(&out.stderr).contains("no SVG"));
    assert!(commute().current_dir(&dir).args(["--real-pgf", "--pdf", "r.tex"]).status().unwrap().success());
}

#[test]
fn macro_change_hsb_and_preamble_errors() {
    if !tree() { return; }
    let dir = tmp("changed");
    std::fs::write(dir.join("pre.tex"), "\\makeatletter\\let\\orig@pgfscope\\pgfscope\\def\\pgfscope{\\orig@pgfscope}\\makeatother\n").unwrap();
    std::fs::write(dir.join("d.tex"), "A \\arrow[r] & B").unwrap();
    let out = commute().current_dir(&dir).args(["--preamble", "pre.tex", "d.tex"]).output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(3));
    assert!(dir.join("d.pdf").exists() && !dir.join("d.svg").exists() && err.contains("not as installed: pgfscope"));
    assert!(commute().current_dir(&dir).args(["--pdf", "--preamble", "pre.tex", "d.tex"]).status().unwrap().success());

    let hsb = tmp("hsb");
    std::fs::write(hsb.join("pre.tex"), "\\usepackage{xcolor}\n\\definecolor{cc}{hsb}{0.6,0.5,0.8}\n\\definecolor{ok}{rgb}{0.4,0.56,0.8}\n").unwrap();
    std::fs::write(hsb.join("d.tex"), "\\begin{tikzcd} A \\arrow[d, \"g\" {fill=cc}] \\\\ B \\end{tikzcd}\n\\begin{tikzcd} A \\arrow[d, \"g\" {fill=ok}] \\\\ B \\end{tikzcd}\n").unwrap();
    let out = commute().current_dir(&hsb).args(["--preamble", "pre.tex", "d.tex"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("Unsupported color model `hsb'") && !hsb.join("d-1.pdf").exists() && hsb.join("d-2.pdf").exists());

    for (name, preamble, body) in [("pre", "\\undefinedinthepreamble\n", "A \\arrow[r] & B"), ("cell", "\\newcommand{\\Mine}{M}\n", "\\text{a_b} \\arrow[r] & B")] {
        let d = tmp(&format!("error-{name}"));
        std::fs::write(d.join("p.tex"), preamble).unwrap();
        std::fs::write(d.join("d.tex"), body).unwrap();
        let out = commute().current_dir(&d).args(["--preamble", "p.tex", "d.tex"]).output().unwrap();
        assert_eq!(out.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&out.stderr).contains("diagram 1 (line 1): ! ") && !d.join("d.pdf").exists() && !d.join("d.svg").exists());
    }
}

#[test]
fn check_tree_pgf_version_and_usage_errors() {
    let dir = tmp("errors");
    let code = |args: &[&str]| commute().args(args).output().unwrap().status.code();
    for bad in [&[][..], &["--nonsense", "x"], &["a", "b"], &["--pdf", "--svg", "x"], &["-o"], &[dir.join("missing.tex").to_str().unwrap()]] {
        assert_eq!(code(bad), Some(2));
    }
    assert_eq!((code(&["--version"]), code(&["--help"])), (Some(0), Some(0)));
    if !tree() { return; }
    let out = commute().arg("--check-tree").output().unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    for path in ["path=tikz-cd ", "path=pickup@font ", "path=checkpoint "] { assert!(said.lines().any(|l| l.starts_with(path)), "{said}"); }
    assert!(said.contains("LaTeX "));
    assert_eq!(out.status.code(), Some(said.lines().any(|l| l.starts_with("path=") && l.contains(" state=off")) as i32));

    let sep = if cfg!(windows) { ';' } else { ':' };
    for (version, width) in [("3.1.11a", "0.3985 w"), ("3.1.12", "0.39851 w")] {
        let d = tmp(&format!("pgf-{version}"));
        std::fs::write(d.join("pgf.revision.tex"), format!("\\def\\pgfrevision{{{version}}}\n\\def\\pgfversion{{{version}}}\n\\def\\pgfrevisiondate{{2026-01-01}}\n\\def\\pgfversiondate{{2026-01-01}}\n")).unwrap();
        let input = d.join("a.tex");
        std::fs::write(&input, SQUARE).unwrap();
        let out = commute().current_dir(&d).env("XDG_CACHE_HOME", d.join("cache")).env("TEXINPUTS", format!("{}{sep}", d.display())).arg(&input).output().unwrap();
        assert_eq!(out.status.code(), Some(0));
        if let Some(stream) = qpdf_stream(&d.join("a-1.pdf")) { assert!(stream.contains(width), "{version}: {stream}"); }
    }
}
