//! `--until-stable` killed-pass journaling and recovery tests (`-ini`).
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};

const CATCODES: &str = "\\catcode`\\{=1 \\catcode`\\}=2 \\catcode`\\#=6 \\catcode`\\^=7 \\scrollmode\n";
const PAGE: &str = "\\pdfoutput=1 \\pdfpagewidth=100pt \\pdfpageheight=100pt \\pdfcompresslevel=0 \\pdfobjcompresslevel=0 \\shipout\\hbox{\\vrule height 1pt width 1pt}\n";
const SPIN: &str = "\\immediate\\openout9=spinning.mark \\immediate\\closeout9 \\def\\spin{\\spin}\\spin\n";
const MARK: &str = "spinning.mark";

fn long(what: &str) -> String {
    (0..300).map(|k| format!("\\immediate\\write4{{\\def\\string\\said{{{what}}}\\string\\def\\string\\n{{{k}}}\\string\\relax}}\n")).collect()
}
fn long_written(what: &str) -> Vec<u8> {
    (0..300).map(|k| format!("\\def \\said{{{what}}}\\def\\n{{{k}}}\\relax\n")).collect::<String>().into_bytes()
}
fn scratch(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("killed-{name}"));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}
fn doc(d: &Path, body: &str) { fs::write(d.join("t.tex"), format!("{CATCODES}{body}\\end\n")).unwrap(); }
fn command(d: &Path, cwd: &Path, flags: &[&str], name: &str) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_rstex"));
    c.arg("-ini").args(flags).arg(name).current_dir(cwd).env("XDG_CACHE_HOME", d.join("cache")).env("SOURCE_DATE_EPOCH", "1000000000").env("FORCE_SOURCE_DATE", "1").stdin(Stdio::null());
    c
}
fn run(d: &Path, flags: &[&str]) -> Output { command(d, d, flags, "t.tex").output().unwrap() }
fn stable(d: &Path) -> Output { let o = run(d, &["--until-stable"]); assert_eq!(o.status.code(), Some(0)); o }
fn read(d: &Path, name: &str) -> Vec<u8> { fs::read(d.join(name)).unwrap_or_else(|e| panic!("{name}: {e}")) }
fn says(o: &Output, what: &str) -> bool { String::from_utf8_lossy(&o.stdout).contains(what) }
fn kept_in_journal(d: &Path, job: &str, bytes: &[u8]) -> bool { read(d, &format!("{job}.rstex-state")).windows(bytes.len()).any(|w| w == bytes) }

fn wait_for(child: &mut Child, what: &str, until: &dyn Fn() -> bool) {
    for _ in 0..30_000 {
        if until() { return; }
        assert!(child.try_wait().unwrap().is_none(), "the run ended before {what}");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    panic!("waited too long for {what}");
}

fn killed_at_the_mark(d: &Path, cwd: &Path, flags: &[&str], name: &str, look: &dyn Fn()) {
    let mark = cwd.join(MARK);
    let _ = fs::remove_file(&mark);
    let mut child = command(d, cwd, flags, name).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    wait_for(&mut child, "the mark", &|| mark.exists());
    look();
    child.kill().unwrap();
    child.wait().unwrap();
    let _ = fs::remove_file(&mark);
}

fn listing(d: &Path) -> Vec<(String, Vec<u8>)> {
    let mut v: Vec<_> = fs::read_dir(d).unwrap().flatten().filter(|e| e.path().is_file())
        .map(|e| (e.file_name().to_string_lossy().to_string(), fs::read(e.path()).unwrap()))
        .filter(|e| e.0 != "t.tex" && e.0 != MARK && !e.0.ends_with(".rstex-state") && !e.0.ends_with(".rstex-tools"))
        .collect();
    v.sort();
    v
}

fn nothing_left(d: &Path) {
    assert!(!listing(d).iter().any(|(n, _)| n.contains(".rstex-tmp")));
    for e in fs::read_dir(d).unwrap().flatten() {
        if e.file_name().to_string_lossy().ends_with(".rstex-state") {
            assert!(!fs::read(e.path()).unwrap().starts_with(b"rstex-pass"));
        }
    }
}

fn reader(what: &str) -> String {
    format!("\\def\\said{{none}}\\immediate\\openin3=x.dat \\ifeof3 \\else\\immediate\\closein3 \\input x.dat \\fi\\immediate\\write16{{said=\\said}}{PAGE}\\immediate\\openout4=x.dat {}\\immediate\\closeout4 ", long(what))
}

#[test]
fn killed_pass_preserves_pdf_and_recovers_side_files() {
    let d = scratch("whole");
    doc(&d, &reader("one"));
    stable(&d);
    let (pdf, dat) = (read(&d, "t.pdf"), read(&d, "x.dat"));
    assert!(pdf.starts_with(b"%PDF") && dat.len() > 4096);
    doc(&d, &format!("\\def\\said{{none}}{PAGE}\\immediate\\openout4=x.dat {}{SPIN}", long("two")));
    killed_at_the_mark(&d, &d, &["--until-stable"], "t.tex", &|| {
        assert_eq!(read(&d, "t.pdf"), pdf);
        let now = read(&d, "x.dat");
        assert!(now.len() > 1000 && now.len() < dat.len() && kept_in_journal(&d, "t", &dat));
    });
    doc(&d, &reader("one"));
    let o = stable(&d);
    assert!(says(&o, "said=one") && String::from_utf8_lossy(&o.stderr).contains("passes=1 result=stable"));
    assert_eq!((read(&d, "x.dat"), read(&d, "t.pdf")), (dat, pdf));
    nothing_left(&d);

    let d = scratch("later");
    fs::write(d.join("x.dat"), "\\relax\n").unwrap();
    doc(&d, &format!("\\immediate\\openin3=x.dat \\ifeof3 \\else\\immediate\\closein3 \\input x.dat \\fi{PAGE}\\immediate\\openout4=x.dat {}\\immediate\\closeout4 \\ifx\\said\\undefined\\else {SPIN}\\fi", long("one")));
    killed_at_the_mark(&d, &d, &["--until-stable"], "t.tex", &|| {});
    let first = long_written("one");
    assert!(kept_in_journal(&d, "t", &first));
    doc(&d, &reader("one"));
    assert!(says(&stable(&d), "said=one") && read(&d, "x.dat") == first);
    nothing_left(&d);
}

#[test]
fn newly_made_files_and_job_naming_recovery() {
    let d = scratch("made");
    doc(&d, &format!("{PAGE}\\immediate\\openout4=x.dat {}{SPIN}", long("two")));
    killed_at_the_mark(&d, &d, &["--until-stable"], "t.tex", &|| assert!(read(&d, "x.dat").len() > 1000));
    doc(&d, &reader("one"));
    assert!(says(&stable(&d), "said=none") && !d.join("t.aux").exists());
    nothing_left(&d);

    let d = scratch("jobname-outdir");
    fs::create_dir_all(d.join("o")).unwrap();
    fs::create_dir_all(d.join("elsewhere")).unwrap();
    doc(&d, &reader("one"));
    command(&d, &d, &["--until-stable", "-output-directory=o"], "t.tex").output().unwrap();
    let dat = read(&d.join("o"), "x.dat");
    doc(&d, &format!("\\immediate\\openout4=x.dat {}{SPIN}", long("two")));
    let mut child = command(&d, &d, &["--until-stable", "-output-directory=o"], "t.tex").stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    wait_for(&mut child, "the mark", &|| d.join("o").join(MARK).exists());
    child.kill().unwrap();
    child.wait().unwrap();
    doc(&d, &reader("one"));
    let o = command(&d, &d.join("elsewhere"), &["--until-stable", "-output-directory=../o"], "../t.tex").output().unwrap();
    assert!(says(&o, "said=one") && read(&d.join("o"), "x.dat") == dat);
    nothing_left(&d.join("o"));
}

#[test]
fn matches_plain_run_for_io_pdf_failures_and_recorder() {
    let body = format!(
        "\\immediate\\openin3=y.dat \\ifeof3 \\immediate\\write16{{y absent}}\\else\\immediate\\read3 to\\a \\immediate\\write16{{y: \\a}}\\immediate\\closein3 \\fi\n\
         \\immediate\\openout4=y.dat \\immediate\\write16{{empty: [\\pdffilesize{{y.dat}}]}}\n\
         {}\\immediate\\write16{{part: [\\pdffilesize{{y.dat}}][\\pdfmdfivesum file{{y.dat}}]}}\\immediate\\closeout4 \\input y.dat \\immediate\\write16{{said=\\said,\\n}}\n{PAGE}",
        long("written")
    );
    let go = |flags: &[&str], name: &str| {
        let d = scratch(name);
        doc(&d, &body);
        fs::write(d.join("y.dat"), "as it was found\n").unwrap();
        let o = run(&d, flags);
        (listing(&d), o.stdout)
    };
    assert_eq!(go(&[], "read-plain"), go(&["--until-stable", "--max-passes=1"], "read-flag"));

    for (name, b) in [("no-page", "\\pdfoutput=1 "), ("fatal-after-page", &format!("{PAGE}\\input no-such-file ")[..]), ("error-in-page", &format!("{PAGE}\\nosuchmacro ")[..])] {
        let run_case = |flags: &[&str], tag: &str| {
            let d = scratch(&format!("{name}-{tag}"));
            doc(&d, PAGE);
            stable(&d);
            doc(&d, b);
            let o = run(&d, flags);
            (o.status.code(), listing(&d))
        };
        assert_eq!(run_case(&[], "plain"), run_case(&["--until-stable"], "flag"), "{name}");
    }

    let d = scratch("recorder");
    doc(&d, PAGE);
    fs::write(d.join("t.rstex-fls"), "PWD LEFT-BEHIND\n").unwrap();
    assert!(run(&d, &["--until-stable", "-recorder"]).status.success());
    let fls = String::from_utf8(read(&d, "t.fls")).unwrap();
    assert!(fls.starts_with("PWD ") && !fls.contains("LEFT-BEHIND") && !d.join("t.rstex-fls").exists());
}

#[test]
fn cut_journal_and_plain_run_isolation() {
    let d = scratch("cut-journal");
    doc(&d, PAGE);
    let whole = "rstex-pass 1\nK5 5\na.datwas a\nN5 0\nb.dat\nK5 5\nc.datwas c\n";
    let end = |w: &str| whole.find(w).unwrap() + w.len() + 1;
    let (a, b, c) = (end("a.datwas a"), end("b.dat"), end("c.datwas c"));
    for cut in [0, a - 1, a, b, c - 1, c] {
        for (name, text) in [("a.dat", "cut a"), ("b.dat", "made"), ("c.dat", "cut c")] { fs::write(d.join(name), text).unwrap(); }
        fs::write(d.join("t.rstex-state"), &whole[..cut]).unwrap();
        assert!(run(&d, &["--until-stable"]).status.success());
        assert_eq!(fs::read_to_string(d.join("a.dat")).ok().as_deref(), Some(if cut >= a { "was a" } else { "cut a" }));
        assert_eq!(fs::read_to_string(d.join("b.dat")).ok(), if cut >= b { None } else { Some("made".to_string()) });
        assert_eq!(fs::read_to_string(d.join("c.dat")).ok().as_deref(), Some(if cut >= c { "was c" } else { "cut c" }));
    }
    fs::write(d.join("t.rstex-state"), "rstex-pass 1\nK5 5\na.datfirst\nK7 6\n./a.datsecond\n").unwrap();
    assert!(run(&d, &["--until-stable"]).status.success() && read(&d, "a.dat") == b"first");

    fs::write(d.join("t.rstex-state"), "rstex-pass 1\n/nowhere\n").unwrap();
    assert!(run(&d, &[]).status.success() && read(&d, "t.rstex-state").len() == 22);
}

#[cfg(unix)]
#[test]
fn unix_permissions_links_own_pdf_dvi_and_sandboxing() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
    let top = scratch("planted");
    let d = top.join("doc");
    fs::create_dir_all(d.join(".git/hooks")).unwrap();
    fs::create_dir_all(d.join("sub")).unwrap();
    doc(&d, PAGE);
    let outside = top.join("outside.dat");
    for (name, target) in [("../outside.dat", outside.clone()), (".git/hooks/pre-commit", d.join(".git/hooks/pre-commit")), (".hidden", d.join(".hidden"))] {
        for kind in ['K', 'N'] {
            fs::write(&target, "left alone\n").unwrap();
            let (len, body) = if kind == 'K' { (7, "planted") } else { (0, "") };
            fs::write(d.join("t.rstex-state"), format!("rstex-pass 1\n{kind}{} {len}\n{name}{body}\n", name.len())).unwrap();
            assert!(run(&d, &["--until-stable"]).status.success());
            assert_eq!(fs::read_to_string(&target).unwrap(), "left alone\n");
        }
    }

    let d = scratch("mode-links");
    fs::create_dir(d.join("real")).unwrap();
    doc(&d, &format!("\\immediate\\openout4=x.dat \\immediate\\write4{{new}}\\immediate\\closeout4 {PAGE}"));
    fs::write(d.join("x.dat"), "old\n").unwrap();
    fs::set_permissions(d.join("x.dat"), fs::Permissions::from_mode(0o640)).unwrap();
    let inode = fs::metadata(d.join("x.dat")).unwrap().ino();
    stable(&d);
    assert_eq!((fs::metadata(d.join("x.dat")).unwrap().ino(), fs::metadata(d.join("x.dat")).unwrap().mode() & 0o777), (inode, 0o640));

    let d = scratch("own-pdf");
    doc(&d, PAGE);
    stable(&d);
    doc(&d, &format!("{PAGE}\\immediate\\write16{{[\\pdffilesize{{./t.pdf}}][\\pdfmdfivesum file{{./t.pdf}}]}}"));
    let o = run(&d, &["--until-stable", "--max-passes=1"]);
    assert!(says(&o, "[0][D41D8CD98F00B204E9800998ECF8427E]"));

    let d = scratch("dvi");
    let page = "\\shipout\\hbox{\\vrule height 1pt width 1pt}";
    doc(&d, page);
    let flags = ["--until-stable", "-output-format=dvi"];
    assert!(run(&d, &flags).status.success());
    let dvi = read(&d, "t.dvi");
    doc(&d, &format!("{page}{SPIN}"));
    killed_at_the_mark(&d, &d, &flags, "t.tex", &|| assert!(kept_in_journal(&d, "t", &dvi)));
    doc(&d, &format!("\\immediate\\write16{{[\\pdffilesize{{t.dvi}}]}}{page}"));
    assert!(says(&run(&d, &flags), &format!("[{}]", dvi.len())) && read(&d, "t.dvi") == dvi);
    symlink("/dev/null", d.join("dev.dat")).unwrap();
    doc(&d, "\\immediate\\openout4=dev.dat \\immediate\\write4{x}\\immediate\\closeout4 ");
    stable(&d);
    nothing_left(&d);
}
