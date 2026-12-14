//! Format auto-build and caching for `rstex` and `commute`.
use rstex_engine::platform;
use rstex_kpse as kpse;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

static ENGINE_PREFIX: OnceLock<&'static [&'static str]> = OnceLock::new();
static SCRATCH: Mutex<Option<Vec<u8>>> = Mutex::new(None);

pub fn set_engine_prefix(prefix: &'static [&'static str]) { let _ = ENGINE_PREFIX.set(prefix); }
pub(crate) fn engine_prefix() -> &'static [&'static str] { ENGINE_PREFIX.get().copied().unwrap_or(&[]) }
pub(crate) fn take_scratch() -> Option<Vec<u8>> { SCRATCH.lock().unwrap_or_else(|e| e.into_inner()).take() }
pub(crate) fn can_build(base: &[u8]) -> bool { recipe(base).is_some() }

const RACY_NS: u64 = 2_000_000_000;
const WAIT: Duration = Duration::from_secs(600);
const WAIT_SILENTLY: Duration = Duration::from_secs(10);
const KEEP_DIRS: usize = 4;
const DERIVED_RECHECK: Duration = Duration::from_secs(60);
const OLD_DIR: Duration = Duration::from_secs(3600);
const NOT_FOR_A_BUILD: [&str; 10] = [
    "TEXINPUTS", "TEXFORMATS", "TEXMF_OUTPUT_DIRECTORY", "TEXMFOUTPUT", "TEXMFDOTDIR", "TEXEDIT", "KPSE_DOT", "SOURCE_DATE_EPOCH", "FORCE_SOURCE_DATE", "RSTEX_FMT_VERBOSE",
];
const USER_TREES: [&str; 3] = ["TEXMFHOME", "TEXMFVAR", "TEXMFCONFIG"];
const BUILTIN_RECIPES: [(&[u8], &str); 2] = [(b"pdflatex", "*pdflatex.ini"), (b"pdftex", "*pdfetex.ini")];

pub(crate) fn resolve(name: &[u8]) -> Option<Vec<u8>> {
    let base = name.strip_suffix(b".fmt").unwrap_or(name);
    if base.is_empty() || base.contains(&b'/') || base.contains(&b'\\') { return None; }
    let with_ext = [base, b".fmt"].concat();
    let found = kpse::find_file(&with_ext, kpse::KPSE_FMT_FORMAT, false);
    if let Some(dir) = format_dir() {
        let fmt = dir.join(platform::path_from_bytes(&with_ext));
        let deps = dir.join(platform::path_from_bytes(&[base, b".deps"].concat()));
        let key = kpse::hash64(&with_ext);
        let (mut checked_foreign, mut foreign_info) = (false, None);
        if let Some(f) = kpse::CachedFile::open(&deps, key) {
            if let Some((foreign, entries)) = parse_deps(f.front()) {
                if let Some(found) = &found {
                    let known_foreign = foreign.filter(|(fp, fs)| *fp == found.as_slice() && fs[0] != 0).is_some_and(|(_, fs)| kpse::file_stamp(found) == fs);
                    if !known_foreign {
                        if rstex_engine::image::fmt_file_is_this_builds(&platform::path_from_bytes(found)) { return None; }
                    } else {
                        checked_foreign = true;
                        foreign_info = foreign.map(|(_, fs)| (found.as_slice(), fs));
                    }
                }
                if entries_hold(entries) { return Some(platform::path_to_bytes(&fmt)); }
            }
        } else if verbose() && deps.exists() {
            eprintln!("rstex: the list {} is there and cannot be used", deps.display());
        }
        if !checked_foreign {
            if let Some(found) = &found {
                let st = kpse::file_stamp(found);
                if rstex_engine::image::fmt_file_is_this_builds(&platform::path_from_bytes(found)) { return None; }
                if st[0] != 0 { foreign_info = Some((found.as_slice(), st)); }
            }
        }
        let args = recipe(base)?;
        let job = Build { dir: &dir, fmt: &fmt, deps: &deps, key, name: base, progname: base, args: &args, also: &[], driver: None, foreign: foreign_info };
        match build_once(&job) {
            Built::Yes => return Some(platform::path_to_bytes(&fmt)),
            Built::Failed => return None,
            Built::NoRoom => {}
        }
    } else if let Some(found) = &found {
        if rstex_engine::image::fmt_file_is_this_builds(&platform::path_from_bytes(found)) { return None; }
    }
    build_for_this_run(base, &recipe(base)?)
}

pub fn derived(name: &[u8], base: &[u8], driver: &[u8], before_build: &dyn Fn()) -> Option<Vec<u8>> {
    let dir = format_dir()?;
    let fmt = dir.join(platform::path_from_bytes(&[name, b".fmt"].concat()));
    let deps = dir.join(platform::path_from_bytes(&[name, b".deps"].concat()));
    let key = kpse::hash64(&[name, b".fmt"].concat());
    if std::fs::metadata(&deps).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a < DERIVED_RECHECK) && fmt.is_file() {
        return Some(platform::path_to_bytes(&fmt));
    }
    if deps_hold(&deps, key) {
        if let Ok(f) = std::fs::OpenOptions::new().write(true).open(&deps) { let _ = f.set_modified(std::time::SystemTime::now()); }
        return Some(platform::path_to_bytes(&fmt));
    }
    before_build();
    let from = resolve(base);
    let first = if from.is_some() { [b"&../", base].concat() } else { [b"&", base].concat() };
    let also = kpse::CachedFile::open(&dir.join(platform::path_from_bytes(&[base, b".deps"].concat())), kpse::hash64(&[base, b".fmt"].concat()))
        .and_then(|f| parse_deps(f.front()).map(|(_, e)| e.to_vec()))
        .unwrap_or_default();
    let args = vec![b"-translate-file=cp227.tcx".to_vec(), first, b"driver.tex".to_vec()];
    let job = Build { dir: &dir, fmt: &fmt, deps: &deps, key, name, progname: base, args: &args, also: &also, driver: Some(driver), foreign: None };
    (build_once(&job) == Built::Yes).then(|| platform::path_to_bytes(&fmt))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Built { Yes, Failed, NoRoom }

fn build_for_this_run(base: &[u8], args: &[Vec<u8>]) -> Option<Vec<u8>> {
    let near = kpse::var_value(b"TEXMF_OUTPUT_DIRECTORY").map_or_else(|| PathBuf::from("."), |d| platform::path_from_bytes(&d));
    let name = format!(".rstex-format-{}-{}", std::process::id(), kpse::now_ns());
    let mut dir = std::env::current_dir().ok()?.join(near).join(&name);
    if !platform::can_work_in(&dir) { dir = std::env::temp_dir().join(name); }
    let mut b = std::fs::DirBuilder::new();
    platform::dir_builder_private(&mut b);
    if let Err(e) = b.create(&dir) {
        eprintln!("rstex: no place to build the format {}: no cache directory can be used, and {}: {}", String::from_utf8_lossy(base), dir.display(), platform::os_error_text(&e));
        return None;
    }
    if verbose() { eprintln!("rstex: no cache directory can be used: this run builds the format {} for itself", String::from_utf8_lossy(base)); }
    let fmt = dir.join(platform::path_from_bytes(&[base, b".fmt"].concat()));
    if !run_build(&dir, &dir.join("no-such-tree"), base, base, args) { return None; }
    *SCRATCH.lock().unwrap_or_else(|e| e.into_inner()) = Some(platform::path_to_bytes(&dir));
    Some(platform::path_to_bytes(&fmt))
}

fn not_for_a_build(name: &str) -> bool {
    USER_TREES.contains(&name) || NOT_FOR_A_BUILD.iter().any(|n| name.strip_prefix(n).is_some_and(|r| r.is_empty() || r.starts_with('.') || r.starts_with('_')))
}

fn environment_key() -> u64 {
    let mut vars: Vec<Vec<u8>> = Vec::new();
    let mut total = 0usize;
    for (k, v) in std::env::vars_os() {
        let Some(ks) = k.to_str() else { continue };
        if (ks.starts_with("TEX") || ks.starts_with("TFM")) && !not_for_a_build(ks) {
            let kb = platform::path_to_bytes(Path::new(&k));
            let vb = platform::path_to_bytes(Path::new(&v));
            let mut row = Vec::with_capacity(kb.len() + vb.len() + 2);
            row.extend_from_slice(&kb);
            row.push(b'=');
            row.extend_from_slice(&vb);
            row.push(b'\n');
            total += row.len();
            vars.push(row);
        }
    }
    vars.sort();
    let mut buf = Vec::with_capacity(total);
    for r in &vars { buf.extend_from_slice(r); }
    kpse::hash64(&buf)
}

fn format_dir() -> Option<PathBuf> {
    let tree = kpse::with_global(|k| k.tree_key());
    Some(kpse::cache_dir()?.join(format!("fmt-{}-{tree:016x}-{:016x}", rstex_engine::image::FMT_BUILD_ID, environment_key())))
}

fn recipe(base: &[u8]) -> Option<Vec<Vec<u8>>> {
    if let Some(path) = kpse::find_file(b"fmtutil.cnf", kpse::KPSE_WEB2C_FORMAT, true) {
        if let Ok(text) = std::fs::read(platform::path_from_bytes(&path)) {
            for line in text.split(|&c| c == b'\n') {
                let mut f = line.split(|c| c.is_ascii_whitespace()).filter(|w| !w.is_empty());
                if f.next() == Some(base) && f.next() == Some(b"pdftex") {
                    f.next();
                    return Some(f.map(<[u8]>::to_vec).collect());
                }
            }
            return None;
        }
    }
    let (_, ini) = BUILTIN_RECIPES.iter().find(|(n, _)| *n == base)?;
    Some(vec![b"-translate-file=cp227.tcx".to_vec(), ini.as_bytes().to_vec()])
}

fn put_foreign(out: &mut Vec<u8>, foreign: Option<(&[u8], kpse::Stamp)>) {
    match foreign {
        Some((path, st)) if !path.is_empty() && st[0] != 0 => {
            out.extend_from_slice(&(path.len() as u32).to_le_bytes());
            for x in st { out.extend_from_slice(&x.to_le_bytes()); }
            out.extend_from_slice(path);
        }
        _ => out.extend_from_slice(&0u32.to_le_bytes()),
    }
}

fn parse_deps(front: &[u8]) -> Option<(Option<(&[u8], kpse::Stamp)>, &[u8])> {
    let (len_bytes, rest) = front.split_at_checked(4)?;
    let len = u32::from_le_bytes(len_bytes.try_into().unwrap()) as usize;
    if len == 0 { return Some((None, rest)); }
    let (st_bytes, rest) = rest.split_at_checked(40)?;
    let st: kpse::Stamp = core::array::from_fn(|i| u64::from_le_bytes(st_bytes[i * 8..i * 8 + 8].try_into().unwrap()));
    let (path, entries) = rest.split_at_checked(len)?;
    Some((Some((path, st)), entries))
}

fn put_dep(out: &mut Vec<u8>, path: &[u8], st: &kpse::Stamp) {
    for x in st { out.extend_from_slice(&x.to_le_bytes()); }
    out.extend_from_slice(&(path.len() as u32).to_le_bytes());
    out.extend_from_slice(path);
}

fn entries_hold(entries: &[u8]) -> bool {
    if entries.is_empty() { return false; }
    let mut b = entries;
    while !b.is_empty() {
        let Some((head, rest)) = b.split_at_checked(44) else { return false };
        let st: kpse::Stamp = core::array::from_fn(|i| u64::from_le_bytes(head[i * 8..i * 8 + 8].try_into().unwrap()));
        let len = u32::from_le_bytes(head[40..44].try_into().unwrap()) as usize;
        let Some((path, rest)) = rest.split_at_checked(len) else { return false };
        let now = kpse::file_stamp(path);
        if now != st {
            if verbose() { eprintln!("rstex: {} has changed since the format was built: {st:?} is now {now:?}", String::from_utf8_lossy(path)); }
            return false;
        }
        b = rest;
    }
    true
}

fn deps_hold(deps: &Path, key: u64) -> bool {
    let Some(f) = kpse::CachedFile::open(deps, key) else {
        if verbose() && deps.exists() { eprintln!("rstex: the list {} is there and cannot be used", deps.display()); }
        return false;
    };
    parse_deps(f.front()).is_some_and(|(_, entries)| entries_hold(entries))
}

fn verbose() -> bool { std::env::var_os("RSTEX_FMT_VERBOSE").is_some_and(|v| !v.is_empty()) }
fn no_room(why: &str) { if verbose() { eprintln!("rstex: {why}"); } }

struct Build<'a> {
    dir: &'a Path,
    fmt: &'a Path,
    deps: &'a Path,
    key: u64,
    name: &'a [u8],
    progname: &'a [u8],
    args: &'a [Vec<u8>],
    also: &'a [u8],
    driver: Option<&'a [u8]>,
    foreign: Option<(&'a [u8], kpse::Stamp)>,
}

fn build_once(job: &Build<'_>) -> Built {
    let (dir, deps, key, base) = (job.dir, job.deps, job.key, job.name);
    if let Err(e) = std::fs::create_dir_all(dir) {
        no_room(&format!("cannot make the directory {} for the format: {}", dir.display(), platform::os_error_text(&e)));
        return Built::NoRoom;
    }
    let (lock, started, mut said) = (deps.with_extension("lock"), std::time::Instant::now(), false);
    loop {
        let file = std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(&lock);
        match file.as_ref().map(std::fs::File::try_lock) {
            Ok(Ok(())) => {
                let built = if deps_hold(deps, key) { Built::Yes } else { build(job) };
                let _ = std::fs::remove_file(&lock);
                return built;
            }
            Ok(Err(std::fs::TryLockError::WouldBlock)) => {}
            _ => return build(job),
        }
        drop(file);
        std::thread::sleep(Duration::from_millis(20));
        if deps_hold(deps, key) { return Built::Yes; }
        if started.elapsed() > WAIT { return build(job); }
        if !said && started.elapsed() > WAIT_SILENTLY {
            eprintln!("rstex: waiting for another run to build the format {}", String::from_utf8_lossy(base));
            said = true;
        }
    }
}

fn run_build(tmp: &Path, no_such_tree: &Path, base: &[u8], progname: &[u8], args: &[Vec<u8>]) -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let mut c = Command::new(exe);
    c.args(engine_prefix())
        .arg("-ini")
        .arg(platform::path_from_bytes(&[b"-jobname=", base].concat()))
        .arg(platform::path_from_bytes(&[b"-progname=", progname].concat()))
        .arg("-recorder");
    for a in args { c.arg(platform::path_from_bytes(a)); }
    c.current_dir(tmp).stdin(Stdio::null());
    if verbose() || ENGINE_PREFIX.get().is_none() { eprintln!("rstex: building the format {}", String::from_utf8_lossy(base)); }
    if !verbose() { c.stdout(Stdio::null()).stderr(Stdio::null()); }
    for (k, _) in std::env::vars_os() {
        if not_for_a_build(&k.to_string_lossy()) { c.env_remove(&k); }
    }
    if std::env::var_os("TEXMFCNF").is_some_and(|v| !v.is_empty()) {
        let names: Vec<&[u8]> = NOT_FOR_A_BUILD.iter().map(|n| n.as_bytes()).collect();
        for (name, value) in names.iter().zip(kpse::with_global(|k| k.installation_cnf_values(&names, progname))) {
            if let Some(v) = value { c.env(platform::path_from_bytes(name), platform::path_from_bytes(&v)); }
        }
    }
    for t in USER_TREES { c.env(t, no_such_tree); }
    let built = tmp.join(platform::path_from_bytes(&[base, b".fmt"].concat()));
    let ok = c.status().is_ok_and(|s| s.success()) && built.is_file();
    if !ok { eprintln!("rstex: the format {} did not build: see {}", String::from_utf8_lossy(base), tmp.join(platform::path_from_bytes(&[base, b".log"].concat())).display()); }
    ok
}

fn goes_on_the_list(path: &[u8]) -> bool {
    platform::is_absolute(path) && !std::fs::metadata(platform::path_from_bytes(path)).is_ok_and(|m| !m.is_file() && !m.is_dir())
}

fn build(job: &Build<'_>) -> Built {
    let (dir, fmt, deps, key, base) = (job.dir, job.fmt, job.deps, job.key, job.name);
    let mut tmp = dir.join(format!("tmp-{}", std::process::id()));
    let apart = !platform::can_work_in(&tmp);
    if apart {
        if job.driver.is_some() { return Built::NoRoom; }
        tmp = std::env::temp_dir().join(format!("rstex-format-{}-{}", std::process::id(), kpse::now_ns()));
    }
    let _ = std::fs::remove_dir_all(&tmp);
    if std::fs::create_dir_all(&tmp).is_err() { return Built::NoRoom; }
    if let Some(d) = job.driver { if std::fs::write(tmp.join("driver.tex"), d).is_err() { return Built::NoRoom; } }
    let begun = kpse::now_ns();
    if !run_build(&tmp, &dir.join("no-such-tree"), base, job.progname, job.args) { return Built::Failed; }
    let built = tmp.join(platform::path_from_bytes(&[base, b".fmt"].concat()));
    let fls = std::fs::read(tmp.join(platform::path_from_bytes(&[base, b".fls"].concat()))).unwrap_or_default();
    let mut list = Vec::with_capacity(64 + job.also.len() + fls.len());
    put_foreign(&mut list, job.foreign.filter(|(_, st)| st[0] != 0 && st[2].max(st[3]) + RACY_NS < begun));
    list.extend_from_slice(job.also);
    let (mut settled, mut listed, mut prior) = (true, std::collections::HashSet::new(), job.also);
    while !prior.is_empty() {
        let Some((head, rest)) = prior.split_at_checked(44) else { break };
        let len = u32::from_le_bytes(head[40..44].try_into().unwrap()) as usize;
        let Some((path, rest)) = rest.split_at_checked(len) else { break };
        listed.insert(path);
        prior = rest;
    }
    for line in fls.split(|&c| c == b'\n') {
        let Some(path) = line.strip_prefix(b"INPUT ") else { continue };
        if !goes_on_the_list(path) || !listed.insert(path) { continue; }
        let st = kpse::file_stamp(path);
        let quiet = st[2].max(st[3]) + RACY_NS < begun;
        if !quiet && verbose() { eprintln!("rstex: {} changed around this build, so the next run builds again", String::from_utf8_lossy(path)); }
        settled &= quiet;
        put_dep(&mut list, path, &st);
    }
    let built = if apart {
        let here = dir.join(format!("tmp-{}.fmt", std::process::id()));
        if let Err(e) = std::fs::copy(&built, &here) {
            no_room(&format!("cannot put the format in {}: {}", here.display(), platform::os_error_text(&e)));
            let _ = std::fs::remove_dir_all(&tmp);
            return Built::NoRoom;
        }
        here
    } else { built };
    if let Err(e) = platform::publish(&platform::path_to_bytes(&built), &platform::path_to_bytes(fmt)) {
        no_room(&format!("cannot put the format in place as {}: {}", fmt.display(), platform::os_error_text(&e)));
        return Built::NoRoom;
    }
    let fmt_bytes = platform::path_to_bytes(fmt);
    put_dep(&mut list, &fmt_bytes, &kpse::file_stamp(&fmt_bytes));
    if settled { kpse::publish_path(deps, &kpse::make_cached_file(key, &list, &[])); }
    let _ = std::fs::remove_dir_all(&tmp);
    prune(dir);
    Built::Yes
}

fn prune(current: &Path) {
    let Some(parent) = current.parent() else { return };
    let Ok(rd) = std::fs::read_dir(parent) else { return };
    let mut dirs: Vec<_> = rd.flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("fmt-") && e.path() != current)
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    dirs.sort();
    dirs.reverse();
    for (when, d) in dirs.into_iter().skip(KEEP_DIRS - 1) {
        if when.elapsed().is_ok_and(|a| a > OLD_DIR) { let _ = std::fs::remove_dir_all(d); }
    }
}
