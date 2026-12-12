//! Cross-platform line-ending handling through the CLI (`-ini`, no TeX tree needed).
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const CACHE_VAR: &str = if cfg!(windows) { "LOCALAPPDATA" } else if cfg!(target_os = "macos") { "HOME" } else { "XDG_CACHE_HOME" };

fn scratch(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("line-endings-{name}"));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn run(work: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rstex"))
        .args(["-ini", "-no-snapshot", "-interaction=nonstopmode", "doc.tex"])
        .current_dir(work).env(CACHE_VAR, work.join("cache")).env("SOURCE_DATE_EPOCH", "1700000000").env("FORCE_SOURCE_DATE", "1")
        .stdin(Stdio::null()).output().unwrap()
}

fn document(eol: &str) -> String {
    [
        "\\catcode`\\{=1 \\catcode`\\}=2 \\catcode`\\^=7 \\catcode`\\#=6",
        "\\pdfoutput=1 \\pdfinfoomitdate=1 \\pdftrailerid{}",
        "\\pdfpagewidth=100pt \\pdfpageheight=100pt",
        "\\immediate\\openout3=side.out \\immediate\\write3{a line}",
        "\\newlinechar=`\\^^J \\immediate\\write3{two^^Jlines} \\immediate\\closeout3",
        "\\openin4=read.in \\endlinechar=-1 \\read4 to \\x \\message{[\\x]} \\read4 to \\x \\message{[\\x]} \\closein4 \\endlinechar=13",
        "\\message{[blanks follow]}    ",
        "\\shipout\\hbox{\\vrule width 10pt height 10pt}\\end",
    ].join(eol)
}

#[test]
fn line_endings_and_bom() {
    let mut results = Vec::new();
    for (name, eol) in [("lf", "\n"), ("crlf", "\r\n"), ("cr", "\r")] {
        let d = scratch(name);
        std::fs::write(d.join("doc.tex"), document(eol)).unwrap();
        std::fs::write(d.join("read.in"), ["first  ", "second", ""].join(eol)).unwrap();
        let o = run(&d);
        let text = String::from_utf8_lossy(&o.stdout);
        assert!(o.status.success() && text.contains("[first] [second] [blanks follow]"), "{name}: {text}");
        let (log, side, pdf) = (std::fs::read(d.join("doc.log")).unwrap(), std::fs::read(d.join("side.out")).unwrap(), std::fs::read(d.join("doc.pdf")).unwrap());
        assert_eq!(side, b"a line\ntwo\nlines\n");
        assert!(!log.contains(&b'\r') && !o.stdout.contains(&b'\r'));
        results.push((log, side, pdf));
    }
    assert!(results[0] == results[1] && results[0] == results[2]);

    let d = scratch("mark");
    std::fs::write(d.join("doc.tex"), "\u{feff}\\catcode`\\{=1 \\catcode`\\}=2 \\message{\\ifhmode[in a paragraph]\\else[no paragraph]\\fi}\\end\n").unwrap();
    let want = if rstex_engine::platform::DOSISH { "[no paragraph]" } else { "[in a paragraph]" };
    assert!(String::from_utf8_lossy(&run(&d).stdout).contains(want));
}

#[test]
fn checkout_preserves_fixture_line_endings() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().parent().unwrap();
    let read = |rel: &str| std::fs::read(root.join(rel)).unwrap();
    let crlf = read("tests/integration/files/crlf-all.tex");
    assert!(crlf.windows(2).any(|w| w == b"\r\n") && !crlf.iter().enumerate().any(|(i, &c)| c == b'\n' && (i == 0 || crlf[i - 1] != b'\r')));
    let cr = read("tests/integration/files/cr-only.tex");
    assert!(cr.contains(&b'\r') && !cr.contains(&b'\n') && !read("tests/cross_os/plain.tex").contains(&b'\r'));
    let mut seen = 0;
    for data in std::fs::read_dir(root.join("crates")).unwrap().flatten().map(|c| c.path().join("testdata")).filter(|d| d.is_dir()) {
        for f in std::fs::read_dir(&data).unwrap().flatten().map(|e| e.path()).filter(|p| p.is_file()) {
            assert!(!std::fs::read(&f).unwrap().windows(2).any(|w| w == b"\r\n"), "{}", f.display());
            seen += 1;
        }
    }
    assert!(seen > 40, "{seen}");
}
