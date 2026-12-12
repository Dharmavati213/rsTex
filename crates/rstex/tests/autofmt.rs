//! Format auto-build CLI tests (skipped when no TeX tree is installed).
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

#[cfg(windows)]
const CACHE_VAR: (&str, &str) = ("LOCALAPPDATA", "rstex/cache");
#[cfg(target_os = "macos")]
const CACHE_VAR: (&str, &str) = ("HOME", "Library/Caches/rstex");
#[cfg(not(any(windows, target_os = "macos")))]
const CACHE_VAR: (&str, &str) = ("XDG_CACHE_HOME", "rstex");

fn scratch(name: &str) -> (PathBuf, PathBuf, PathBuf) {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("autofmt-{name}"));
    let _ = std::fs::remove_dir_all(&d);
    let (work, cache) = (d.join("work"), d.join("cache"));
    std::fs::create_dir_all(&work).unwrap();
    (d, work, cache)
}

fn rstex(work: &Path, cache: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_rstex"));
    c.args(args).current_dir(work).env(CACHE_VAR.0, cache).stdin(Stdio::null());
    c
}

fn run(work: &Path, cache: &Path, args: &[&str]) -> Output { rstex(work, cache, args).output().unwrap() }

fn run_typed(work: &Path, cache: &Path, args: &[&str], typed: &str) -> Output {
    let mut c = rstex(work, cache, args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    std::io::Write::write_all(c.stdin.as_mut().unwrap(), typed.as_bytes()).unwrap();
    c.wait_with_output().unwrap()
}

fn text(o: &Output) -> String { format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)) }

fn formats(cache: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(cache.join(CACHE_VAR.1)) else { return Vec::new() };
    rd.flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("fmt-"))
        .flat_map(|d| std::fs::read_dir(d.path()).unwrap().flatten())
        .map(|f| f.path())
        .filter(|p| p.extension().is_some_and(|x| x == "fmt"))
        .collect()
}

fn tree_is_there(work: &Path, cache: &Path) -> bool {
    let probe = work.parent().unwrap().join("probe");
    std::fs::create_dir_all(&probe).unwrap();
    run(&probe, cache, &["-ini", "-interaction=batchmode", "\\relax\\input plain \\end"]).status.success()
}

#[test]
fn build_reuse_rebuild_and_stale_lock() {
    let (_, work, cache) = scratch("once");
    if !tree_is_there(&work, &cache) { return; }
    std::fs::write(work.join("a.tex"), "Hello.\\end\n").unwrap();
    let o = run(&work, &cache, &["a.tex"]);
    assert!(o.status.success() && text(&o).contains("(preloaded format=pdftex") && work.join("a.pdf").exists());
    assert_eq!(String::from_utf8_lossy(&o.stderr), "rstex: building the format pdftex\n");
    assert!(!String::from_utf8_lossy(&std::fs::read(work.join("a.log")).unwrap()).contains("building the format"));
    let f = formats(&cache);
    assert!(f.len() == 1 && f[0].ends_with("pdftex.fmt"));
    let mut work_files: Vec<_> = std::fs::read_dir(&work).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
    work_files.sort();
    assert_eq!(work_files, ["a.log", "a.pdf", "a.tex"]);

    let when = std::fs::metadata(&f[0]).unwrap().modified().unwrap();
    let o = run(&work, &cache, &["a.tex"]);
    assert!(o.status.success() && std::fs::metadata(&f[0]).unwrap().modified().unwrap() == when && o.stderr.is_empty());

    std::fs::remove_file(&f[0]).unwrap();
    std::fs::write(f[0].with_extension("lock"), b"").unwrap();
    let o = rstex(&work, &cache, &["a.tex"]).env("RSTEX_FMT_VERBOSE", "1").output().unwrap();
    assert!(o.status.success() && text(&o).contains("Beginning to dump on file pdftex.fmt") && !f[0].with_extension("lock").exists());

    let deps = f[0].with_extension("deps");
    let mut bytes = std::fs::read(&deps).unwrap();
    let n = bytes.len();
    bytes[n / 2] ^= 1;
    std::fs::write(&deps, &bytes).unwrap();
    let when = std::fs::metadata(&f[0]).unwrap().modified().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    assert!(run(&work, &cache, &["a.tex"]).status.success());
    assert_ne!(std::fs::metadata(&f[0]).unwrap().modified().unwrap(), when);
    assert_ne!(std::fs::read(&deps).unwrap(), bytes);
}

#[test]
fn format_naming_and_missing_formats() {
    let (_, work, cache) = scratch("named");
    if !tree_is_there(&work, &cache) { return; }
    std::fs::write(work.join("a.tex"), "\\message{[\\fmtname]}\\end\n").unwrap();
    for args in [&["-fmt=pdftex", "a.tex"][..], &["-fmt=pdftex.fmt", "a.tex"], &["&pdftex", "a.tex"], &["-interaction=nonstopmode", "&pdftex", "a.tex"]] {
        let o = run(&work, &cache, args);
        assert!(o.status.success() && text(&o).contains("[plain]"), "{args:?}");
    }
    assert!(run_typed(&work, &cache, &[], "&pdftex a\n").status.success());
    assert_eq!(formats(&cache).len(), 1);
    std::fs::write(work.join("mine.tex"), "\\def\\fmtname{mine}\\dump\n").unwrap();
    assert!(run(&work, &cache, &["-ini", "-jobname=mine", "&pdftex", "mine.tex"]).status.success() && work.join("mine.fmt").exists());
    let o = run(&work, &cache, &["-fmt=mine", "a.tex"]);
    assert!(o.status.success() && text(&o).contains("[mine]"));
    let sorry = "Sorry, I can't find the format `rstex-no-such-format.fmt'; will try `pdftex.fmt'.";
    assert!(text(&run(&work, &cache, &["-interaction=nonstopmode", "&rstex-no-such-format", "a.tex"])).contains(sorry));
    assert!(text(&run_typed(&work, &cache, &[], "&rstex-no-such-format a\n")).contains(sorry));
    assert!(text(&run(&work, &cache, &["-fmt=rstex-no-such-format", "a.tex"])).contains("I can't find the format file `rstex-no-such-format.fmt'!"));
    assert!(text(&run(&work, &cache, &["-progname=rstex-no-such-format", "a.tex"])).contains("I can't find the format file `rstex-no-such-format.fmt'!"));
    assert_eq!(formats(&cache).len(), 1);
}

#[test]
fn doc_vars_and_user_texmf_cnf_do_not_affect_format() {
    let (d, work, cache) = scratch("user-cnf");
    if !tree_is_there(&work, &cache) { return; }
    let at = |p: &str| d.join(p).to_string_lossy().replace('\\', "/");
    let texmfcnf = |dir: &str| format!("{}{}", at(dir), if cfg!(windows) { ";" } else { ":" });
    let result = || std::fs::read_to_string(work.join("result.txt")).map(|r| r.trim().to_string()).and_then(|r| std::fs::remove_file(work.join("result.txt")).map(|_| r)).unwrap_or_default();
    let write = "\\immediate\\openout1=result.txt \\immediate\\write1{\\the\\pdfpagewidth}\\immediate\\closeout1 \\end\n";
    std::fs::write(work.join("a.tex"), write).unwrap();
    std::fs::write(work.join("b.tex"), format!("\\input mymacros {}", write.replace("{\\the", "{\\mine:\\the"))).unwrap();
    assert!(run(&work, &cache, &["a.tex"]).status.success());
    let width = result();
    assert!(width.ends_with("pt") && formats(&cache).len() == 1);
    for (var, val) in [("TEXMFOUTPUT", "out-a"), ("TEXEDIT", "vi +%d %s"), ("TEXMFDOTDIR", ".")] {
        let o = rstex(&work, &cache, &["a.tex"]).env(var, val).output().unwrap();
        assert!(o.status.success() && o.stderr.is_empty() && formats(&cache).len() == 1);
        let _ = result();
    }
    std::fs::create_dir_all(d.join("macros")).unwrap();
    std::fs::write(d.join("macros/mymacros.tex"), "\\def\\mine{from macros}\n").unwrap();
    std::fs::create_dir_all(d.join("cnf-macros")).unwrap();
    std::fs::write(d.join("cnf-macros/texmf.cnf"), format!("TEXINPUTS.pdftex = .;{}//\n", at("macros"))).unwrap();
    assert!(rstex(&work, &cache, &["b.tex"]).env("TEXMFCNF", texmfcnf("cnf-macros")).output().unwrap().status.success());
    assert_eq!(result(), format!("from macros:{width}"));
    std::fs::create_dir_all(d.join("paper")).unwrap();
    std::fs::write(d.join("paper/pdftexconfig.tex"), "\\pdfpagewidth=100 true mm\n").unwrap();
    std::fs::create_dir_all(d.join("cnf-paper")).unwrap();
    std::fs::write(d.join("cnf-paper/texmf.cnf"), format!("TEXINPUTS.pdftex = .;{}//;$TEXMF/tex/{{plain,generic,}}//\n", at("paper"))).unwrap();
    assert!(rstex(&work, &cache, &["a.tex"]).env("TEXMFCNF", texmfcnf("cnf-paper")).output().unwrap().status.success());
    assert_eq!(result(), width);
}

#[test]
fn unwritable_cache_and_concurrent_builds() {
    let (d, work, _) = scratch("nocache");
    if !tree_is_there(&work, &d.join("probe-cache")) { return; }
    let not_a_dir = d.join("file");
    std::fs::write(&not_a_dir, b"").unwrap();
    std::fs::write(work.join("a.tex"), "Hello.\\end\n").unwrap();
    let o = rstex(&work, &not_a_dir, &["a.tex"]).env("RSTEX_FMT_VERBOSE", "1").output().unwrap();
    assert!(o.status.success() && text(&o).contains("no cache directory can be used"));

    let (md, _, cache) = scratch("many");
    let children: Vec<_> = (0..4).map(|i| {
        let w = md.join(format!("w{i}"));
        std::fs::create_dir_all(&w).unwrap();
        std::fs::write(w.join("a.tex"), "Hello.\\end\n").unwrap();
        (w.clone(), rstex(&w, &cache, &["a.tex"]).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap())
    }).collect();
    for (w, c) in children {
        let o = c.wait_with_output().unwrap();
        assert!(o.status.success() && w.join("a.pdf").exists(), "{}", text(&o));
    }
    assert_eq!(formats(&cache).len(), 1);
}
