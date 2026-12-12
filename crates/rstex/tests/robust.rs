//! Robustness CLI tests (`-ini`, no TeX tree required).
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn scratch(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("robust-{name}"));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn ini(work: &Path, first_line: &str) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_rstex"));
    c.args(["-ini", "-no-snapshot", first_line]).current_dir(work).env("XDG_CACHE_HOME", work.join("cache")).stdin(Stdio::null());
    c
}

#[cfg(unix)]
#[test]
fn ci_check_tree_wrapper_warns_and_never_fails() {
    use std::os::unix::fs::PermissionsExt;
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/ci/check_tree.py");
    if Command::new("python3").arg("--version").output().is_err() { return; }
    let d = scratch("ci-warning");
    let run = |program: &Path| {
        let o = Command::new("python3").arg("-I").arg(&script).arg(program).stdin(Stdio::null()).output().unwrap();
        (o.status.code(), String::from_utf8_lossy(&o.stdout).into_owned())
    };
    for (name, body, warning) in [
        ("armed", "echo path=tikz-cd state=armed profile=x; exit 0", None),
        ("off", "echo 'path=tikz-cd state=off why=100% of it'; exit 1", Some("::warning title=A fast path is off on TeX Live of today::path=tikz-cd state=off why=100%25 of it.")),
        ("nothing", "echo 'rstex: check-tree: no answer: x'; exit 2", Some("::warning title=rstex --check-tree has no answer::status 2: rstex: check-tree: no answer: x")),
        ("panic", "echo thread panicked >&2; exit 101", Some("::warning title=rstex --check-tree has no answer::status 101: thread panicked")),
        ("crash", "kill -SEGV $$", Some("::warning title=rstex --check-tree has no answer::status -11")),
    ] {
        let p = d.join(name);
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        let (status, out) = run(&p);
        assert_eq!(status, Some(0), "{name}: {out}");
        match warning {
            Some(w) => assert!(out.lines().any(|l| l.starts_with(w)), "{name}: {out}"),
            None => assert!(!out.contains("::warning"), "{name}: {out}"),
        }
    }
    let (status, out) = run(&d.join("no-such-program"));
    assert!(status == Some(0) && out.starts_with("::warning title=rstex --check-tree has no answer::"), "{out}");
}

#[cfg(unix)]
#[test]
fn planted_kpsewhich_and_readonly_dir() {
    use std::os::unix::fs::PermissionsExt;
    let d = scratch("planted-kpsewhich");
    let planted = d.join("kpsewhich");
    std::fs::write(&planted, "#!/bin/sh\necho \"$*\" >> planted-ran.txt\nexit 1\n").unwrap();
    std::fs::set_permissions(&planted, std::fs::Permissions::from_mode(0o755)).unwrap();
    for (k, first) in ["", ".", "./"].into_iter().enumerate() {
        let mut path = std::ffi::OsString::from(first);
        path.push(":");
        path.push(std::env::var_os("PATH").unwrap_or_default());
        let o = ini(&d, "\\end").env("PATH", &path).env("XDG_CACHE_HOME", d.join(format!("cache-{k}"))).env_remove("RSTEX_TEXMF").output().unwrap();
        assert_eq!(o.status.code(), Some(0));
    }
    assert_eq!(std::fs::read_to_string(d.join("planted-ran.txt")).unwrap_or_default(), "");

    let ro = scratch("readonly");
    std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o555)).unwrap();
    let o = ini(&ro, "\\end").env("XDG_CACHE_HOME", ro.parent().unwrap().join("robust-readonly-cache")).output().unwrap();
    std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(o.status.code() == Some(1) && String::from_utf8_lossy(&o.stdout).contains("I can't write on file `texput.log'"));
}

#[test]
fn openout_failure_aborts_in_batchmode() {
    let d = scratch("openout");
    let o = ini(&d, "\\batchmode\\immediate\\openout3=no/such/directory/x \\end").output().unwrap();
    let log = String::from_utf8_lossy(&std::fs::read(d.join("texput.log")).unwrap()).into_owned();
    assert!(o.status.code() == Some(1) && log.contains("*** (job aborted, file error in nonstop mode)"));
}

#[cfg(unix)]
#[test]
fn interrupt_and_terminal_flushing() {
    use std::io::Read;
    let d = scratch("interrupt");
    let mut child = ini(&d, "\\catcode`\\{=1 \\catcode`\\}=2 \\def\\a{\\a}\\a").stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let (mut out, mut text, mut byte) = (child.stdout.take().unwrap(), Vec::new(), [0]);
    while !text.contains(&b'\n') && out.read(&mut byte).unwrap() == 1 { text.push(byte[0]); }
    std::thread::sleep(std::time::Duration::from_millis(200));
    Command::new("kill").args(["-INT", &child.id().to_string()]).status().unwrap();
    out.read_to_end(&mut text).unwrap();
    let o = child.wait_with_output().unwrap();
    let s = String::from_utf8_lossy(&text);
    assert!(o.status.code() == Some(1) && s.contains("! Interruption.") && (s.contains("End of file on the terminal") || s.contains("Emergency stop")));

    if Command::new("python3").arg("--version").output().is_err() { return; }
    let td = scratch("terminal");
    let work = td.join("work");
    std::fs::create_dir_all(&work).unwrap();
    const PTY: &str = "import os,pty,subprocess,sys\nm,s=pty.openpty()\np=subprocess.Popen(sys.argv[2:],cwd=sys.argv[1],stdin=subprocess.DEVNULL,stdout=s,stderr=s)\nos.close(s)\nout=b''\nwhile True:\n try: d=os.read(m,65536)\n except OSError: break\n if not d: break\n out+=d\np.wait()\nsys.stdout.buffer.write(out)\n";
    let o = Command::new("python3").args(["-I", "-c", PTY]).arg(&work).arg(env!("CARGO_BIN_EXE_rstex"))
        .args(["-ini", "-no-snapshot", "-interaction=nonstopmode", "\\catcode`\\{=1 \\catcode`\\}=2 \\immediate\\write16{LINE-ONE}\\immediate\\openout3=../up.txt \\end"])
        .env("XDG_CACHE_HOME", td.join("cache")).stdin(Stdio::null()).output().unwrap();
    let s = String::from_utf8_lossy(&o.stdout);
    let (line, refused) = (s.find("LINE-ONE\r\n"), s.find(": Not writing to ../up.txt"));
    assert!(line.is_some() && refused.is_some() && line < refused, "{s}");
}

#[cfg(target_os = "linux")]
#[test]
fn full_disk_leaves_no_partial_format() {
    let d = scratch("full-format");
    std::os::unix::fs::symlink("/dev/full", d.join("x.fmt.rstex-tmp")).unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_rstex")).args(["-ini", "-no-snapshot", "-jobname=x", "\\dump"])
        .current_dir(&d).env("XDG_CACHE_HOME", d.join("cache")).stdin(Stdio::null()).output().unwrap();
    assert!(o.status.code() == Some(1) && String::from_utf8_lossy(&o.stderr).contains("! Could not write") && !d.join("x.fmt").exists());
}
