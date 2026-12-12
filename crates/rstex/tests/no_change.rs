//! `--until-stable` unchanged-save shortcut tests (Unix, `-ini`).
#![cfg(unix)]
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const CATCODES: &str = "\\catcode`\\{=1 \\catcode`\\}=2 \\catcode`\\#=6 \\catcode`\\^=7 \\scrollmode\n";
const PAGE: &str = "\\pdfoutput=1 \\pdfpagewidth=100pt \\pdfpageheight=100pt \\shipout\\hbox{\\vrule height 1pt width 1pt}\n";

fn scratch(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("nochange-{name}"));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn doc(d: &Path, body: &str) { fs::write(d.join("t.tex"), format!("{CATCODES}{body}\\end\n")).unwrap(); }

fn command(d: &Path, flags: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_rstex"));
    c.arg("-ini").arg("--until-stable").args(flags).arg("t.tex").current_dir(d).env("XDG_CACHE_HOME", d.join("cache")).env_remove("TEXINPUTS").env_remove("BIBINPUTS").stdin(Stdio::null());
    c
}

fn run(d: &Path) -> Output { command(d, &[]).output().unwrap() }
fn text(o: &Output) -> String { String::from_utf8_lossy(&o.stderr).to_string() }
fn answered(o: &Output) -> bool { text(o).contains("passes=0 result=stable") && o.status.code() == Some(0) }
fn age() { std::thread::sleep(std::time::Duration::from_millis(2100)); }

fn settle_with(go: &dyn Fn() -> Output) {
    age();
    for _ in 0..4 {
        let o = go();
        assert_eq!(o.status.code(), Some(0), "{}", text(&o));
        if answered(&o) { return; }
    }
    panic!("no save was answered");
}
fn settle(d: &Path) { settle_with(&|| run(d)); }

fn state(d: &Path) -> Vec<(String, std::time::SystemTime, Vec<u8>)> {
    let mut v: Vec<_> = fs::read_dir(d).unwrap().flatten().filter(|e| e.path().is_file())
        .map(|e| (e.file_name().to_string_lossy().to_string(), e.metadata().unwrap().modified().unwrap(), fs::read(e.path()).unwrap()))
        .collect();
    v.sort();
    v
}

fn usual(d: &Path) {
    fs::write(d.join("dep.tex"), "\\def\\said{old}\n").unwrap();
    doc(d, &format!("\\input dep.tex \\immediate\\openin3=gen.dat \\ifeof3 \\else\\immediate\\closein3 \\fi{PAGE}\\immediate\\openout4=x.dat \\immediate\\write4{{\\said}}\\immediate\\closeout4 "));
}

#[test]
fn unchanged_save_and_edits() {
    let d = scratch("nothing");
    usual(&d);
    settle(&d);
    let before = state(&d);
    let o = run(&d);
    assert!(answered(&o) && o.stdout.is_empty() && text(&o) == "rstex: until-stable: passes=0 result=stable\n" && state(&d) == before);
    fs::write(d.join("t.tex"), fs::read(d.join("t.tex")).unwrap()).unwrap();
    fs::write(d.join("dep.tex"), fs::read(d.join("dep.tex")).unwrap()).unwrap();
    assert!(answered(&run(&d)));

    let f = fs::File::options().write(true).open(d.join("dep.tex")).unwrap();
    let was = f.metadata().unwrap().modified().unwrap();
    fs::write(d.join("dep.tex"), "\\def\\said{new}\n").unwrap();
    f.set_modified(was).unwrap();
    assert!(!answered(&run(&d)) && fs::read_to_string(d.join("x.dat")).unwrap().contains("new"));
    assert!(fs::read(d.join("t.rstex-state")).unwrap().starts_with(b"rstex-seen 1 "));

    let p = scratch("plain");
    usual(&p);
    assert!(Command::new(env!("CARGO_BIN_EXE_rstex")).args(["-ini", "t.tex"]).current_dir(&p).env("XDG_CACHE_HOME", p.join("cache")).stdin(Stdio::null()).status().unwrap().success());
    assert!(!p.join("t.rstex-state").exists());
}

#[test]
fn files_coming_going_and_shadowing() {
    let d = scratch("comes-goes");
    usual(&d);
    settle(&d);
    fs::write(d.join(".t.tex.swp"), "swap\n").unwrap();
    assert!(answered(&run(&d)));
    fs::write(d.join("gen.dat"), "here\n").unwrap();
    assert!(!answered(&run(&d)));
    settle(&d);
    fs::remove_file(d.join("dep.tex")).unwrap();
    assert!(!answered(&run(&d)));

    let d = scratch("shadow");
    fs::create_dir(d.join("elsewhere")).unwrap();
    fs::create_dir(d.join("later")).unwrap();
    fs::write(d.join("elsewhere/lib.tex"), "\\def\\said{far}\n").unwrap();
    doc(&d, &format!("\\input lib {PAGE}\\immediate\\openout4=x.dat \\immediate\\write4{{\\said}}\\immediate\\closeout4 "));
    let path = format!(".:{}:{}:", d.join("elsewhere").display(), d.join("later").display());
    let go = || command(&d, &[]).env("TEXINPUTS", &path).output().unwrap();
    settle_with(&go);
    fs::write(d.join("later/lib.tex"), "\\def\\said{later}\n").unwrap();
    assert!(answered(&go()));
    fs::write(d.join("lib.tex"), "\\def\\said{near}\n").unwrap();
    assert!(!answered(&go()) && fs::read_to_string(d.join("x.dat")).unwrap().contains("near"));
    fs::remove_file(d.join("lib.tex")).unwrap();
    assert!(!answered(&go()));

    let d = scratch("case-sub-out");
    fs::create_dir_all(d.join("sub")).unwrap();
    doc(&d, &format!("\\immediate\\openin3=lib.dat \\ifeof3 \\else\\immediate\\closein3 \\fi\\immediate\\openin3=sub/lib.dat \\ifeof3 \\else\\immediate\\closein3 \\fi{PAGE}"));
    settle(&d);
    fs::write(d.join("LIB.dat"), "here\n").unwrap();
    assert!(!answered(&run(&d)));
    settle(&d);
    fs::write(d.join("sub/lib.dat"), "here\n").unwrap();
    assert!(!answered(&run(&d)));
}

#[test]
fn outputs_flags_env_and_damaged_record() {
    let d = scratch("outputs-flags");
    usual(&d);
    settle(&d);
    for (what, gone) in [("t.pdf", true), ("x.dat", false)] {
        if gone { fs::remove_file(d.join(what)).unwrap(); } else { fs::write(d.join(what), b"tampered\n").unwrap(); }
        assert!(!answered(&run(&d)));
        settle(&d);
    }
    assert!(!answered(&command(&d, &["-file-line-error"]).output().unwrap()));
    assert!(!answered(&command(&d, &[]).env("max_print_line", "100").output().unwrap()));
    assert!(!answered(&command(&d, &[]).env("TEXINPUTS", "/nowhere:").output().unwrap()));
    assert!(!answered(&command(&d, &[]).env("RSTEX_NO_SHORTCUT", "1").output().unwrap()));
    assert!(!answered(&command(&d, &["--no-snapshot"]).output().unwrap()));
    settle(&d);

    let good = fs::read(d.join("t.rstex-state")).unwrap();
    assert!(good.starts_with(b"rstex-stable 1\n"));
    let mut flipped = good.clone();
    flipped[good.len() / 2] ^= 1;
    fs::write(d.join("t.rstex-state"), &flipped).unwrap();
    assert!(!answered(&run(&d)));
    for cut in [0, 15, good.len() - 1] {
        fs::write(d.join("t.rstex-state"), &good[..cut]).unwrap();
        let o = run(&d);
        assert!(o.status.code() == Some(0) && !answered(&o));
    }
}

#[test]
fn file_queries_errors_and_bibtex_sources() {
    let d = scratch("size-date");
    fs::write(d.join("other.dat"), "12345\n").unwrap();
    doc(&d, &format!("\\edef\\s{{\\pdffilesize{{other.dat}}}}{PAGE}"));
    settle(&d);
    fs::write(d.join("other.dat"), "54321\n").unwrap();
    assert!(answered(&run(&d)));
    fs::write(d.join("other.dat"), "123456\n").unwrap();
    assert!(!answered(&run(&d)));
    doc(&d, &format!("\\edef\\s{{\\pdffilemoddate{{other.dat}}}}{PAGE}"));
    settle(&d);
    fs::write(d.join("other.dat"), "123456\n").unwrap();
    assert!(!answered(&run(&d)));

    let err = scratch("error");
    doc(&err, "\\nosuchmacro ");
    for _ in 0..2 {
        let o = run(&err);
        assert!(o.status.code() == Some(1) && text(&o).contains("passes=1 result=error"));
    }

    let body = format!("\\immediate\\openin3=t.bbl \\immediate\\closein3 {PAGE}\\immediate\\openout4=t.aux \\immediate\\write4{{\\string\\citation{{a}}}}\\immediate\\write4{{\\string\\bibstyle{{plain}}}}\\immediate\\write4{{\\string\\bibdata{{refs}}}}\\immediate\\closeout4 ");
    let d = scratch("bib");
    fs::create_dir(d.join("bibs")).unwrap();
    fs::write(d.join("bibs/refs.bib"), "@book{a, title={A}}\n").unwrap();
    doc(&d, &body);
    let bibs = d.join("bibs").display().to_string() + ":";
    let go = || command(&d, &[]).env("BIBINPUTS", &bibs).env("BSTINPUTS", d.join("bibs")).output().unwrap();
    assert_eq!(go().status.code(), Some(10));
    fs::write(d.join("t.bbl"), "\\relax\n").unwrap();
    age();
    for _ in 0..5 {
        let o = go();
        if answered(&o) { break; }
        assert!(o.status.code() == Some(0) || o.status.code() == Some(10));
    }
    fs::write(d.join("bibs/refs.bib"), "@book{a, title={B}}\n").unwrap();
    let o = go();
    assert!(o.status.code() == Some(10) && text(&o).contains("tool=bibtex reason=source-changed"));
    fs::write(d.join("refs.bib"), "@book{a, title={C}}\n").unwrap();
    assert_eq!(go().status.code(), Some(10));
}
