//! `--until-stable` convergence, tool detection, and error handling CLI tests (`-ini`).
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const CATCODES: &str = "\\catcode`\\{=1 \\catcode`\\}=2 \\catcode`\\#=6 \\catcode`\\^=7 \\batchmode\n";
const CITES_A: &str = "\\string\\citation{a}^^J\\string\\bibstyle{mine}^^J\\string\\bibdata{refs}";

fn scratch(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("stable-{name}"));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}
fn write(d: &Path, name: &str, text: &str) { fs::write(d.join(name), text).unwrap(); }
fn doc(d: &Path, body: &str) { write(d, "t.tex", &format!("{CATCODES}{body}\n\\end\n")); }
fn with_error(d: &Path, body: &str) { doc(d, &format!("{body}\\nosuchmacro ")); }
fn rstex(d: &Path, flags: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rstex")).arg("-ini").args(flags).arg("t.tex").current_dir(d).env("XDG_CACHE_HOME", d.join("cache")).stdin(Stdio::null()).output().unwrap()
}
fn until_stable(d: &Path) -> Output { rstex(d, &["--until-stable"]) }
fn err(o: &Output) -> String { String::from_utf8_lossy(&o.stderr).to_string() }

fn ended(o: &Output, passes: u32, result: &str, code: i32) {
    let text = err(o);
    assert!(text.ends_with(&format!("rstex: until-stable: passes={passes} result={result}\n")) || text.contains(&format!("rstex: until-stable: passes={passes} result={result} ")), "{text}");
    assert_eq!(o.status.code(), Some(code), "{text}");
}

fn counter(limit: u32) -> String {
    format!(
        "\\immediate\\openin3=x.dat \\ifeof3 \\count1=0 \\else \\endlinechar=-1 \\read3 to\\a \\count1=\\a\\relax \\endlinechar=13 \\immediate\\closein3 \\fi\n\
         \\ifnum\\count1<{limit} \\advance\\count1 by 1 \\fi\n\
         \\immediate\\openout4=x.dat \\immediate\\write4{{\\the\\count1}}\\immediate\\closeout4 "
    )
}

fn index_doc(d: &Path, entry: &str, error: bool) {
    write(d, "n.tex", &format!("\\def\\entry{{{entry}}}\n"));
    let body = "\\input n.tex \\immediate\\openin3=y.ind \\immediate\\closein3 \\immediate\\openout4=y.idx \\immediate\\write4{\\entry}\\immediate\\closeout4 ";
    if error { with_error(d, body); } else { doc(d, body); }
}

fn bib_doc(d: &Path, aux: &str, error: bool) {
    write(d, "n.tex", &format!("\\def\\auxlines{{{aux}}}\n"));
    let body = "\\input n.tex \\newlinechar=`\\^^J \\immediate\\openin3=y.bbl \\immediate\\closein3 \\immediate\\openout4=y.aux \\immediate\\write4{\\auxlines}\\immediate\\closeout4 ";
    if error { with_error(d, body); } else { doc(d, body); }
}

#[test]
fn convergence_limits_own_writes_and_outdir() {
    let d = scratch("settles");
    write(&d, "x.dat", "0\n");
    doc(&d, &counter(2));
    let o = until_stable(&d);
    ended(&o, 3, "stable", 0);
    assert!(err(&o).contains("pass=1 changed=1 file=x.dat\n") && err(&o).contains("pass=2 changed=1 file=x.dat\n"));
    assert_eq!(fs::read_to_string(d.join("x.dat")).unwrap().trim(), "2");
    ended(&until_stable(&d), 1, "stable", 0);

    write(&d, "x.dat", "0\n");
    doc(&d, &counter(1000));
    ended(&until_stable(&d), 5, "limit", 11);
    write(&d, "x.dat", "0\n");
    ended(&rstex(&d, &["--max-passes=2", "-until-stable"]), 2, "limit", 11);

    let o = rstex(&d, &[]);
    assert!(o.status.success() && err(&o).is_empty() && !d.join("t.rstex-tools").exists());

    let d = scratch("own-same-pdf");
    doc(&d, "\\immediate\\openout4=y.dat \\immediate\\write4{\\relax}\\immediate\\closeout4 \\input y.dat ");
    ended(&until_stable(&d), 1, "stable", 0);
    doc(&d, "\\pdfoutput=1 \\pdfpagewidth=100pt \\pdfpageheight=100pt \\edef\\s{\\pdffilesize{t.pdf}}\\shipout\\hbox{\\vrule height 1pt width 1pt}");
    ended(&until_stable(&d), 1, "stable", 0);

    let d = scratch("outdir");
    fs::create_dir(d.join("o")).unwrap();
    write(&d, "o/x.dat", "0\n");
    doc(&d, &counter(2));
    let o = rstex(&d, &["--until-stable", "-output-directory=o"]);
    ended(&o, 3, "stable", 0);
    assert!(err(&o).contains("file=o/x.dat\n") && d.join("o/x.dat").exists() && !d.join("x.dat").exists());
}

#[test]
fn missed_in_log_and_missing_directories() {
    let d = scratch("looked-for");
    doc(&d, &counter(2));
    ended(&until_stable(&d), 1, "stable", 0);
    ended(&until_stable(&d), 2, "stable", 0);

    let d = scratch("missed");
    fs::create_dir(d.join("o")).unwrap();
    doc(&d, "\\immediate\\openin3=y.dat \\ifeof3 \\immediate\\write-1{No file y.dat.}\\fi \\immediate\\closein3 \\immediate\\openout4=y.dat \\immediate\\write4{made}\\immediate\\closeout4 ");
    let o = rstex(&d, &["--until-stable", "-output-directory=o"]);
    assert!(err(&o).contains("pass=1 changed=1 file=o/y.dat\n"));
    ended(&o, 2, "stable", 0);
    ended(&rstex(&d, &["--until-stable", "--max-passes=1"]), 1, "limit", 11);

    let body = "\\immediate\\openout4=sub/dir/x.aux \\immediate\\write4{\\relax}\\immediate\\closeout4 ";
    let d = scratch("no-dir");
    fs::create_dir(d.join("o")).unwrap();
    doc(&d, body);
    ended(&rstex(&d, &["--until-stable", "-output-directory=o"]), 2, "stable", 0);
    assert!(d.join("o/sub/dir/x.aux").exists());
    let d2 = scratch("no-dir-fle");
    fs::create_dir(d2.join("o")).unwrap();
    doc(&d2, body);
    ended(&rstex(&d2, &["--until-stable", "-file-line-error", "-output-directory=o"]), 1, "error", 1);
    assert!(!d2.join("o/sub").exists());
}

#[test]
fn makeindex_bibtex_and_biber_rules() {
    let d = scratch("index");
    index_doc(&d, "one", false);
    let o = until_stable(&d);
    assert!(err(&o).contains("tool=makeindex reason=output-missing file=y.idx\n"));
    ended(&o, 1, "tool", 10);
    write(&d, "y.ind", "made\n");
    ended(&until_stable(&d), 1, "stable", 0);
    index_doc(&d, "two", false);
    let o = until_stable(&d);
    assert!(err(&o).contains("tool=makeindex reason=idx-changed file=y.idx\n"));
    ended(&o, 1, "tool", 10);
    write(&d, "y.ind", "made again\n");
    ended(&until_stable(&d), 1, "stable", 0);
    fs::remove_file(d.join("y.ind")).unwrap();
    assert!(err(&until_stable(&d)).contains("reason=output-missing"));

    let d = scratch("bibtex");
    write(&d, "refs.bib", "@misc{a,}\n");
    write(&d, "mine.bst", "ENTRY{}{}{}\n");
    bib_doc(&d, CITES_A, false);
    ended(&until_stable(&d), 1, "tool", 10);
    write(&d, "y.bbl", "made\n");
    ended(&until_stable(&d), 1, "stable", 0);
    bib_doc(&d, &format!("{CITES_A}^^J\\string\\newlabel{{x}}{{{{1}}{{1}}}}"), false);
    assert_eq!(until_stable(&d).status.code(), Some(0));
    bib_doc(&d, &format!("\\string\\citation{{b}}^^J{CITES_A}"), false);
    assert!(err(&until_stable(&d)).contains("tool=bibtex reason=citations-changed file=y.aux\n"));
    std::thread::sleep(std::time::Duration::from_millis(20));
    write(&d, "y.bbl", "made\n");
    assert!(!err(&until_stable(&d)).contains("tool="));
    write(&d, "refs.bib", "@misc{a,}\n@misc{b,}\n");
    assert!(err(&until_stable(&d)).contains("tool=bibtex reason=source-changed file=y.aux\n"));
    write(&d, "t.rstex-tools", "not this\n");
    assert!(err(&until_stable(&d)).contains("reason=no-record"));

    let d = scratch("biber");
    write(&d, "refs.bib", "@misc{a,}\n");
    let bcf = |cite: &str| write(&d, "n.tex", &format!("\\def\\bcflines{{<bcf:controlfile>^^J<bcf:datasource type=\"file\" datatype=\"bibtex\" glob=\"false\">refs.bib</bcf:datasource>^^J<bcf:citekey>{cite}</bcf:citekey>^^J</bcf:controlfile>}}\n"));
    bcf("a");
    doc(&d, "\\input n.tex \\newlinechar=`\\^^J \\immediate\\openin3=t.bbl \\immediate\\closein3 \\immediate\\openout4=t.bcf \\immediate\\write4{\\bcflines}\\immediate\\closeout4 ");
    assert!(err(&until_stable(&d)).contains("tool=biber reason=output-missing file=t.bcf\n"));
    write(&d, "t.bbl", "made\n");
    ended(&until_stable(&d), 1, "stable", 0);
    bcf("b");
    assert!(err(&until_stable(&d)).contains("tool=biber reason=bcf-changed file=t.bcf\n"));
}

#[test]
fn error_recovery_pre_pass_tools_spaces_and_cut_bcf() {
    let d = scratch("error-index");
    index_doc(&d, "one", true);
    ended(&until_stable(&d), 1, "error", 1);
    let o = until_stable(&d);
    assert!(err(&o).contains("tool=makeindex reason=output-missing file=y.idx\n"));
    ended(&o, 0, "tool", 10);
    ended(&until_stable(&d), 1, "error", 1);
    index_doc(&d, "one", false);
    ended(&until_stable(&d), 1, "tool", 10);
    write(&d, "y.ind", "made\n");
    ended(&until_stable(&d), 1, "stable", 0);
    index_doc(&d, "two", true);
    ended(&until_stable(&d), 1, "error", 1);
    index_doc(&d, "two", false);
    ended(&until_stable(&d), 1, "stable", 0);

    let d = scratch("error-bib");
    write(&d, "refs.bib", "@misc{a,}\n");
    bib_doc(&d, CITES_A, true);
    ended(&until_stable(&d), 1, "error", 1);
    ended(&until_stable(&d), 0, "tool", 10);
    std::thread::sleep(std::time::Duration::from_millis(20));
    write(&d, "y.bbl", "made\n");
    ended(&until_stable(&d), 1, "error", 1);
    write(&d, "refs.bib", "@misc{a,}\n@misc{b,}\n");
    ended(&until_stable(&d), 0, "tool", 10);

    let d = scratch("error-bcf");
    write(&d, "t.bbl", "from before\n");
    with_error(&d, "\\immediate\\openin3=t.bbl \\immediate\\closein3 \\immediate\\openout4=t.bcf \\immediate\\write4{<bcf:controlfile>}\\immediate\\closeout4 ");
    ended(&until_stable(&d), 1, "error", 1);
    assert!(!d.join("t.bcf").exists() && d.join("t.bbl-SAVE-ERROR").exists() && d.join("t.bcf-SAVE-ERROR").exists());

    let d = scratch("spaces");
    write(&d, "my doc.tex", &format!("{CATCODES}\\immediate\\openin2=\"my doc\".aux \\ifeof2 \\immediate\\write-1{{NO AUX}}\\else \\immediate\\write-1{{AUX THERE}}\\fi \\immediate\\closein2 \\immediate\\openout4=\"my doc\".aux \\immediate\\write4{{\\relax}}\\immediate\\closeout4 \\end\n"));
    let o = Command::new(env!("CARGO_BIN_EXE_rstex")).args(["-ini", "--until-stable", "my doc.tex"]).current_dir(&d).env("XDG_CACHE_HOME", d.join("cache")).stdin(Stdio::null()).output().unwrap();
    assert!(o.status.success() && fs::read_to_string(d.join("my doc.log")).unwrap().contains("AUX THERE"));
}

#[cfg(unix)]
#[test]
fn external_changes_and_same_process_signal() {
    use std::os::unix::process::ExitStatusExt;
    let d = scratch("outside");
    write(&d, "dep.tex", "\\relax\n");
    write(&d, "same.sh", "printf '\\\\relax\\n' > dep.new; mv dep.new dep.tex\n");
    doc(&d, "\\input dep.tex \\immediate\\write18{sh same.sh}");
    ended(&rstex(&d, &["--until-stable", "-shell-escape"]), 1, "stable", 0);
    write(&d, "other.sh", "test -f done || { touch done; printf '\\\\relax \\\\relax\\n' > dep.new; mv dep.new dep.tex; }\n");
    doc(&d, "\\input dep.tex \\immediate\\write18{sh other.sh}");
    ended(&rstex(&d, &["--until-stable", "-shell-escape"]), 2, "stable", 0);

    write(&d, "t.aux", "\n");
    fs::remove_file(d.join("done")).unwrap();
    write(&d, "dep.tex", "\\relax\n");
    with_error(&d, "\\input dep.tex \\immediate\\write18{sh other.sh}");
    ended(&rstex(&d, &["--until-stable", "-shell-escape"]), 2, "error", 1);

    let d = scratch("signal");
    write(&d, "x.dat", "0\n");
    doc(&d, &format!("{}\\count2=0 \\loop\\advance\\count2 by 1 \\ifnum\\count2<200000 \\repeat ", counter(1_000_000)).replace("\\loop", "\\def\\loop#1\\repeat{\\def\\body{#1}\\iterate}\\def\\iterate{\\body\\expandafter\\iterate\\fi}\\loop"));
    let mut child = Command::new(env!("CARGO_BIN_EXE_rstex")).args(["-ini", "--until-stable", "--max-passes=1000000", "t.tex"])
        .current_dir(&d).env("XDG_CACHE_HOME", d.join("cache")).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    for _ in 0..12000 {
        if fs::read_to_string(d.join("x.dat")).is_ok_and(|t| t.trim().parse::<u32>().unwrap_or(0) >= 2) { break; }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    Command::new("kill").args(["-KILL", &child.id().to_string()]).status().unwrap();
    assert_eq!(child.wait().unwrap().signal(), Some(9));
}
