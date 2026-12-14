//! OS-specific helpers for `rstex-kpse`.
use std::borrow::Cow;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

pub type Stamp = [u64; 5];

#[cfg(target_os = "linux")]
pub fn file_stamp(path: &[u8]) -> Stamp { unix_map::path_stamp(path) }

#[cfg(all(unix, not(target_os = "linux")))]
pub fn file_stamp(path: &[u8]) -> Stamp {
    std::fs::metadata(&*path_of(path)).map_or([0; 5], |m| stamp_of(&m))
}

#[cfg(all(unix, not(target_os = "linux")))]
fn stamp_of(m: &std::fs::Metadata) -> Stamp {
    use std::os::unix::fs::MetadataExt;
    [
        1 + ((m.mode() as u64) << 8), m.size(),
        (m.mtime() as u64).wrapping_mul(1_000_000_000).wrapping_add(m.mtime_nsec() as u64),
        (m.ctime() as u64).wrapping_mul(1_000_000_000).wrapping_add(m.ctime_nsec() as u64),
        m.ino(),
    ]
}

#[cfg(windows)]
pub fn file_stamp(path: &[u8]) -> Stamp {
    match std::fs::metadata(&*path_of(path)) {
        Ok(m) => {
            let t = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos() as u64);
            [1 + ((m.is_dir() as u64) << 8), m.len(), t, 0, 0]
        }
        Err(_) => [0; 5],
    }
}

#[derive(Default)]
pub struct Seen { pub list: Vec<(Vec<u8>, Stamp)>, known: std::collections::HashSet<Vec<u8>> }

static OBSERVING_COUNT: AtomicUsize = AtomicUsize::new(0);
thread_local! { static SEEN: std::cell::RefCell<Option<Seen>> = const { std::cell::RefCell::new(None) }; }

pub fn observe_start() {
    SEEN.with(|s| {
        let mut slot = s.borrow_mut();
        if slot.is_none() { OBSERVING_COUNT.fetch_add(1, Ordering::Relaxed); }
        *slot = Some(Seen::default());
    });
}

#[inline(always)]
pub fn observing() -> bool { OBSERVING_COUNT.load(Ordering::Relaxed) != 0 && SEEN.with(|s| s.borrow().is_some()) }

pub fn observe_take() -> Vec<(Vec<u8>, Stamp)> {
    SEEN.with(|s| {
        let taken = s.borrow_mut().take();
        if taken.is_some() { OBSERVING_COUNT.fetch_sub(1, Ordering::Relaxed); }
        taken
    }).map_or(Vec::new(), |s| s.list)
}

#[inline(always)]
pub fn note(path: &[u8]) {
    if OBSERVING_COUNT.load(Ordering::Relaxed) == 0 { return; }
    note_slow(path);
}

#[cold]
#[inline(never)]
fn note_slow(path: &[u8]) {
    SEEN.with(|s| {
        if let Some(seen) = s.borrow_mut().as_mut() { if seen.known.insert(path.to_vec()) { seen.list.push((path.to_vec(), file_stamp(path))); } }
    });
}

pub fn read_dir(path: &[u8]) -> std::io::Result<std::fs::ReadDir> { note(path); std::fs::read_dir(&*path_of(path)) }
pub fn read_file(path: &[u8]) -> std::io::Result<Vec<u8>> { note(path); std::fs::read(&*path_of(path)) }
pub fn now_ns() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64) }

pub struct FileBytes {
    #[cfg(unix)]
    map: Option<unix_map::Map>,
    data: Vec<u8>,
    pub modified: Option<std::time::SystemTime>,
}

impl FileBytes {
    pub fn from_vec(data: Vec<u8>) -> FileBytes { FileBytes { #[cfg(unix)] map: None, data, modified: None } }

    #[cfg(unix)]
    pub fn open(path: &Path) -> Option<FileBytes> {
        use std::os::fd::AsRawFd;
        let (f, md) = open_private_with(path)?;
        let len = md.len() as usize;
        if len == 0 { return Some(FileBytes::from_vec(Vec::new())); }
        Some(FileBytes { map: Some(unix_map::Map::new(f.as_raw_fd(), len)?), data: Vec::new(), modified: md.modified().ok() })
    }

    #[cfg(windows)]
    pub fn open(path: &Path) -> Option<FileBytes> {
        let (mut f, md) = open_private_with(path)?;
        let mut data = Vec::new();
        std::io::Read::read_to_end(&mut f, &mut data).ok()?;
        let mut b = FileBytes::from_vec(data);
        b.modified = md.modified().ok();
        Some(b)
    }

    #[inline]
    pub fn bytes(&self) -> &[u8] {
        #[cfg(unix)]
        if let Some(m) = &self.map { return m.bytes(); }
        &self.data
    }
}

#[cfg(target_os = "linux")]
pub fn fs_keeps_dir_stamps(path: &[u8]) -> bool {
    const KNOWN: [u64; 7] = [0xEF53, 0x9123_683E, 0x5846_5342, 0x0102_1994, 0x2FC1_2FC1, 0xF2F5_2010, 0xCA45_1A4E];
    unix_map::fs_magic(path).is_some_and(|m| KNOWN.contains(&m))
}
#[cfg(not(target_os = "linux"))]
pub fn fs_keeps_dir_stamps(_path: &[u8]) -> bool { false }

#[cfg(target_os = "linux")]
pub struct HeldDir(std::os::fd::OwnedFd);
#[cfg(not(target_os = "linux"))]
pub struct HeldDir(());

#[cfg(target_os = "linux")]
pub fn hold_dir(path: &[u8]) -> Option<HeldDir> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new().read(true).custom_flags(libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW).open(&*path_of(path)).ok().map(|f| HeldDir(f.into()))
}
#[cfg(not(target_os = "linux"))]
pub fn hold_dir(_path: &[u8]) -> Option<HeldDir> { None }

#[cfg(target_os = "linux")]
pub fn held_stamp(d: &HeldDir) -> Stamp { use std::os::fd::AsRawFd; unix_map::fd_stamp(d.0.as_raw_fd()) }
#[cfg(not(target_os = "linux"))]
pub fn held_stamp(_d: &HeldDir) -> Stamp { [0; 5] }

#[cfg(target_os = "linux")]
pub struct MountWatch(std::fs::File);
#[cfg(not(target_os = "linux"))]
pub struct MountWatch(());

#[cfg(target_os = "linux")]
pub fn watch_mounts() -> Option<MountWatch> { std::fs::File::open("/proc/self/mounts").ok().map(MountWatch) }
#[cfg(not(target_os = "linux"))]
pub fn watch_mounts() -> Option<MountWatch> { None }

#[cfg(target_os = "linux")]
pub fn mounts_changed(w: &MountWatch) -> bool { use std::os::fd::AsRawFd; unix_map::has_priority_event(w.0.as_raw_fd()) }
#[cfg(not(target_os = "linux"))]
pub fn mounts_changed(_w: &MountWatch) -> bool { true }

#[cfg(target_os = "linux")]
pub fn held_dirs_limit() -> usize { (unix_map::open_files_limit() / 4).min(256) as usize }
#[cfg(not(target_os = "linux"))]
pub fn held_dirs_limit() -> usize { 0 }

#[cfg(unix)]
#[allow(unsafe_code)]
mod unix_map {
    #[cfg(target_os = "linux")]
    #[inline]
    fn stat_to_stamp(buf: &libc::stat) -> super::Stamp {
        [
            1 + ((buf.st_mode as u64) << 8), buf.st_size as u64,
            (buf.st_mtime as u64).wrapping_mul(1_000_000_000).wrapping_add(buf.st_mtime_nsec as u64),
            (buf.st_ctime as u64).wrapping_mul(1_000_000_000).wrapping_add(buf.st_ctime_nsec as u64),
            buf.st_ino as u64,
        ]
    }

    #[inline]
    fn with_cstr<R>(name: &[u8], on_nul: R, f: impl FnOnce(*const libc::c_char) -> R) -> R {
        if name.contains(&0) { return on_nul; }
        let mut short = [0u8; 384];
        let long;
        let p = if name.len() < short.len() {
            short[..name.len()].copy_from_slice(name);
            short.as_ptr().cast::<libc::c_char>()
        } else {
            let Ok(c) = std::ffi::CString::new(name) else { return on_nul };
            long = c;
            long.as_ptr()
        };
        f(p)
    }

    #[cfg(target_os = "linux")]
    pub fn fd_stamp(fd: i32) -> super::Stamp {
        unsafe {
            let mut buf: libc::stat = core::mem::zeroed();
            if libc::fstat(fd, &mut buf) != 0 { [0; 5] } else { stat_to_stamp(&buf) }
        }
    }

    #[cfg(target_os = "linux")]
    pub fn path_stamp(path: &[u8]) -> super::Stamp {
        with_cstr(path, [0; 5], |p| unsafe {
            let mut buf: libc::stat = core::mem::zeroed();
            if libc::stat(p, &mut buf) != 0 { [0; 5] } else { stat_to_stamp(&buf) }
        })
    }

    #[cfg(target_os = "linux")]
    pub fn path_stamp_nlink(path: &[u8]) -> (super::Stamp, u64) {
        with_cstr(path, ([0; 5], 0), |p| unsafe {
            let mut buf: libc::stat = core::mem::zeroed();
            if libc::stat(p, &mut buf) != 0 { ([0; 5], 0) } else { (stat_to_stamp(&buf), buf.st_nlink as u64) }
        })
    }

    pub fn readable_unix(name: &[u8]) -> super::Readable {
        with_cstr(name, super::Readable::No, |p| unsafe {
            let mut buf: libc::stat = core::mem::zeroed();
            if libc::stat(p, &mut buf) != 0 {
                return if std::io::Error::last_os_error().raw_os_error() == Some(libc::ENAMETOOLONG) { super::Readable::TooLong } else { super::Readable::No };
            }
            let kind = buf.st_mode & libc::S_IFMT;
            if kind == libc::S_IFDIR { return super::Readable::No; }
            let ok = if kind == libc::S_IFREG {
                (buf.st_mode & 0o444) == 0o444 || libc::access(p, libc::R_OK) == 0
            } else { (buf.st_mode & 0o444) != 0 };
            if ok { super::Readable::Yes } else { super::Readable::No }
        })
    }

    #[cfg(target_os = "linux")]
    pub fn has_priority_event(fd: i32) -> bool {
        let mut p = libc::pollfd { fd, events: libc::POLLPRI, revents: 0 };
        unsafe { libc::poll(&mut p, 1, 0) != 0 }
    }

    #[cfg(target_os = "linux")]
    pub fn open_files_limit() -> u64 {
        let mut r = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
        unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut r); }
        r.rlim_cur as u64
    }

    #[cfg(target_os = "linux")]
    pub fn fs_magic(path: &[u8]) -> Option<u64> {
        let c = std::ffi::CString::new(path).ok()?;
        unsafe {
            let mut buf: libc::statfs = core::mem::zeroed();
            (libc::statfs(c.as_ptr(), &mut buf) == 0).then(|| buf.f_type as u64 & 0xFFFF_FFFF)
        }
    }

    pub fn file_size_limit() -> u64 {
        let mut r = libc::rlimit { rlim_cur: libc::RLIM_INFINITY, rlim_max: libc::RLIM_INFINITY };
        unsafe { libc::getrlimit(libc::RLIMIT_FSIZE, &mut r); }
        r.rlim_cur as u64
    }

    pub fn euid() -> u32 { unsafe { libc::geteuid() } }

    pub struct Map { p: *mut libc::c_void, len: usize }
    unsafe impl Send for Map {}

    impl Map {
        pub fn new(fd: i32, len: usize) -> Option<Map> {
            let p = unsafe { libc::mmap(core::ptr::null_mut(), len, libc::PROT_READ, libc::MAP_PRIVATE, fd, 0) };
            (p != libc::MAP_FAILED).then_some(Map { p, len })
        }
        #[inline]
        pub fn bytes(&self) -> &[u8] { unsafe { core::slice::from_raw_parts(self.p as *const u8, self.len) } }
    }
    impl Drop for Map { fn drop(&mut self) { unsafe { libc::munmap(self.p, self.len); } } }
}

#[cfg(unix)]
#[inline]
pub fn path_of(p: &[u8]) -> Cow<'_, Path> { use std::os::unix::ffi::OsStrExt; Cow::Borrowed(Path::new(OsStr::from_bytes(p))) }
#[cfg(windows)]
#[inline]
pub fn path_of(p: &[u8]) -> Cow<'_, Path> { Cow::Owned(PathBuf::from(os_string(p))) }

#[cfg(unix)]
#[inline]
pub fn os_bytes_cow(s: &OsStr) -> Cow<'_, [u8]> { use std::os::unix::ffi::OsStrExt; Cow::Borrowed(s.as_bytes()) }
#[cfg(windows)]
#[inline]
pub fn os_bytes_cow(s: &OsStr) -> Cow<'_, [u8]> { Cow::Owned(os_bytes(s)) }

#[cfg(unix)]
pub fn os_bytes(s: &OsStr) -> Vec<u8> { use std::os::unix::ffi::OsStrExt; s.as_bytes().to_vec() }
#[cfg(windows)]
pub fn os_bytes(s: &OsStr) -> Vec<u8> { use std::os::windows::ffi::OsStrExt; crate::names::wide_to_bytes(&s.encode_wide().collect::<Vec<u16>>()) }

#[cfg(unix)]
fn os_string(p: &[u8]) -> OsString { use std::os::unix::ffi::OsStrExt; OsStr::from_bytes(p).to_os_string() }
#[cfg(windows)]
fn os_string(p: &[u8]) -> OsString { use std::os::windows::ffi::OsStringExt; OsString::from_wide(&crate::names::bytes_to_wide(p)) }

pub fn getenv(name: &[u8]) -> Option<Vec<u8>> {
    if name.is_empty() || name.contains(&b'=') || name.contains(&0) { return None; }
    #[cfg(unix)] { use std::os::unix::ffi::OsStrExt; std::env::var_os(OsStr::from_bytes(name)).map(|v| os_bytes(&v)) }
    #[cfg(windows)] { std::env::var_os(os_string(name)).map(|v| os_bytes(&v)) }
}

pub const HOME_VAR: &[u8] = if cfg!(windows) { b"USERPROFILE" } else { b"HOME" };

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Readable { Yes, No, TooLong }

#[cfg(unix)]
#[inline]
pub fn readable(name: &[u8]) -> Readable { note(name); unix_map::readable_unix(name) }

#[cfg(windows)]
pub fn readable(name: &[u8]) -> Readable {
    note(name);
    match std::fs::metadata(&*path_of(name)) {
        Ok(m) => if m.is_dir() { Readable::No } else { Readable::Yes },
        Err(e) if e.raw_os_error() == Some(206) => Readable::TooLong,
        Err(_) if crate::names::names_null_device(name) && std::fs::File::open(&*path_of(name)).is_ok() => Readable::Yes,
        Err(_) => Readable::No,
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn directory_says(path: &[u8]) -> Option<Vec<u8>> {
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Storage::FileSystem::{FindClose, FindFirstFileW, WIN32_FIND_DATAW};
    let mut wide = crate::names::bytes_to_wide(path);
    wide.push(0);
    unsafe {
        let mut data: WIN32_FIND_DATAW = core::mem::zeroed();
        let h = FindFirstFileW(wide.as_ptr(), &mut data);
        if h == INVALID_HANDLE_VALUE { return None; }
        FindClose(h);
        let n = data.cFileName.iter().position(|&c| c == 0).unwrap_or(data.cFileName.len());
        Some(crate::names::wide_to_bytes(&data.cFileName[..n]))
    }
}

#[cfg(windows)]
pub fn long_path_of(name: &[u8]) -> Option<Vec<u8>> {
    thread_local! { static DIRS: std::cell::RefCell<std::collections::HashMap<Vec<u8>, Vec<u8>>> = std::cell::RefCell::new(Default::default()); }
    if !name.is_ascii() { return None; }
    crate::names::long_path(name, 500, &mut |part, last| {
        if last { return directory_says(part); }
        DIRS.with(|d| {
            if let Some(known) = d.borrow().get(part) { return Some(known.clone()); }
            let said = directory_says(part)?;
            d.borrow_mut().insert(part.to_vec(), said.clone());
            Some(said)
        })
    })
}
#[cfg(unix)]
pub fn long_path_of(_name: &[u8]) -> Option<Vec<u8>> { None }

pub fn write_stderr(bytes: &[u8]) {
    use std::io::Write;
    #[cfg(windows)]
    if std::io::IsTerminal::is_terminal(&std::io::stderr()) {
        let _ = std::io::stderr().write_all(String::from_utf8_lossy(bytes).as_bytes());
        return;
    }
    let _ = std::io::stderr().write_all(bytes);
}

pub fn open_append(name: &[u8]) -> Option<std::fs::File> { std::fs::OpenOptions::new().append(true).create(true).open(&*path_of(name)).ok() }

pub fn run_mktex(args: &[Vec<u8>], env: &[(Vec<u8>, Vec<u8>)], discard_errors: bool, selfautoloc: &[u8]) -> Vec<u8> {
    use std::process::{Command, Stdio};
    let prog = if cfg!(windows) {
        let dir: Vec<u8> = selfautoloc.iter().map(|&c| if c == b'/' { b'\\' } else { c }).collect();
        let full = [&dir[..], b"\\", &args[0][..]].concat();
        if !discard_errors { write_stderr(&[&b"\nThe command name is "[..], &full, b"\n"].concat()); }
        full
    } else { args[0].clone() };
    let mut c = Command::new(&*path_of(&prog));
    c.args(args[1..].iter().map(|a| os_string(a))).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(if discard_errors { Stdio::null() } else { Stdio::inherit() });
    for (name, value) in env { c.env(os_string(name), os_string(value)); }
    match c.output() {
        Ok(o) => o.stdout,
        Err(e) => {
            if !discard_errors {
                let text = e.to_string();
                let text = text.split(" (os error").next().unwrap_or(&text);
                write_stderr(&[&args[0][..], b": ", text.as_bytes(), b"\n"].concat());
            }
            Vec::new()
        }
    }
}

pub fn is_dir(name: &[u8]) -> bool {
    if name != b"/" { note(name); }
    std::fs::metadata(&*path_of(name)).is_ok_and(|m| m.is_dir())
}

pub fn path_missing(name: &[u8]) -> bool {
    let err = std::fs::metadata(&*path_of(name)).err();
    #[cfg(unix)]
    return err.and_then(|e| e.raw_os_error()).is_some_and(|c| c == libc::ENOENT || c == libc::ENOTDIR);
    #[cfg(not(unix))]
    return err.is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound);
}

#[cfg(target_os = "linux")]
pub fn dir_stamp_nlink(name: &[u8]) -> (Stamp, u64) { note(name); unix_map::path_stamp_nlink(name) }
#[cfg(all(unix, not(target_os = "linux")))]
pub fn dir_stamp_nlink(name: &[u8]) -> (Stamp, u64) {
    use std::os::unix::fs::MetadataExt;
    note(name);
    std::fs::metadata(&*path_of(name)).map_or(([0; 5], 0), |m| (stamp_of(&m), m.nlink()))
}
#[cfg(windows)]
pub fn dir_stamp_nlink(name: &[u8]) -> (Stamp, u64) { (file_stamp(name), 0) }

pub const ENTRY_OTHER: u8 = 0;
pub const ENTRY_DIR: u8 = 1;
pub const ENTRY_ASK: u8 = 2;

pub fn entry_kind(e: &std::fs::DirEntry) -> u8 {
    match e.file_type() {
        Ok(t) if t.is_dir() => ENTRY_DIR,
        Ok(t) if t.is_symlink() => ENTRY_ASK,
        Ok(_) => ENTRY_OTHER,
        Err(_) => ENTRY_ASK,
    }
}

pub fn entry_is_dir(e: &std::fs::DirEntry) -> bool {
    match entry_kind(e) { ENTRY_DIR => true, ENTRY_OTHER => false, _ => is_dir(&os_bytes(e.path().as_os_str())) }
}

#[cfg(unix)]
pub fn same_file(a: &[u8], b: &[u8]) -> bool {
    use std::os::unix::fs::MetadataExt;
    note(a); note(b);
    matches!((std::fs::metadata(&*path_of(a)), std::fs::metadata(&*path_of(b))), (Ok(x), Ok(y)) if x.dev() == y.dev() && x.ino() == y.ino())
}
#[cfg(windows)]
pub fn same_file(a: &[u8], b: &[u8]) -> bool { note(a); note(b); std::fs::metadata(&*path_of(a)).is_ok() && std::fs::metadata(&*path_of(b)).is_ok() }

#[cfg(unix)]
pub fn home_of_user(user: &[u8]) -> Option<Vec<u8>> {
    let text = read_file(b"/etc/passwd").ok()?;
    text.split(|&c| c == b'\n').find_map(|line| {
        let mut f = line.split(|&c| c == b':');
        (f.next() == Some(user)).then(|| f.nth(4).map(|d| d.to_vec()))?
    })
}
#[cfg(windows)]
pub fn home_of_user(_user: &[u8]) -> Option<Vec<u8>> { None }

pub fn find_on_path(prog: &str) -> Option<PathBuf> {
    const SUFFIXES: &[&str] = if cfg!(windows) { &[".exe", ".cmd", ".bat", ".com"] } else { &[""] };
    find_on(&std::env::var_os("PATH")?, prog, SUFFIXES)
}

fn find_on(path: &OsStr, prog: &str, suffixes: &[&str]) -> Option<PathBuf> {
    for dir in std::env::split_paths(path).filter(|d| d.is_absolute()) {
        for s in suffixes {
            let c = dir.join(format!("{prog}{s}"));
            if std::fs::metadata(&c).is_ok_and(|m| m.is_file()) { return Some(c); }
        }
    }
    None
}

pub fn known_kpsewhich() -> Option<PathBuf> {
    let p = Path::new("/Library/TeX/texbin/kpsewhich");
    (cfg!(target_os = "macos") && p.is_file()).then(|| p.to_path_buf())
}

pub fn path_var() -> Vec<u8> { std::env::var_os("PATH").map(|v| os_bytes(&v)).unwrap_or_default() }

pub fn stamp(path: &Path) -> Option<(u64, u64)> {
    let md = std::fs::metadata(path).ok()?;
    Some((md.len(), md.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs()))
}

pub fn capture(prog: &Path, args: &[&str]) -> Option<Vec<u8>> {
    std::process::Command::new(prog).args(args)
        .env_remove("TEXMFCNF").env_remove("KPSE_DOT").env("KPATHSEA_WARNING", "0")
        .stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null())
        .output().ok().map(|o| o.stdout)
}

pub fn capture_kpsewhich(prog: &Path, args: &[&str]) -> Option<Vec<u8>> {
    std::process::Command::new(prog).args(args)
        .env_remove("TEXMFCNF").env_remove("KPSE_DOT").env("KPATHSEA_WARNING", "0")
        .env("TEXMFDBS", "/nonesuch")
        .stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null())
        .output().ok().map(|o| o.stdout)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CacheRule { Windows, MacOs, Xdg }

pub(crate) fn cache_dir_under(rule: CacheRule, get: &dyn Fn(&[u8]) -> Option<Vec<u8>>) -> Option<Vec<u8>> {
    let nonempty = |name: &[u8]| get(name).filter(|v| !v.is_empty());
    match rule {
        CacheRule::Windows => match nonempty(b"LOCALAPPDATA") {
            Some(d) => Some([&d[..], b"\\rstex\\cache"].concat()),
            None => Some([&nonempty(b"USERPROFILE")?[..], b"\\AppData\\Local\\rstex\\cache"].concat()),
        },
        CacheRule::MacOs => Some([&nonempty(b"HOME")?[..], b"/Library/Caches/rstex"].concat()),
        CacheRule::Xdg => match nonempty(b"XDG_CACHE_HOME").filter(|x| x.first() == Some(&b'/')) {
            Some(x) => Some([&x[..], b"/rstex"].concat()),
            None => Some([&nonempty(b"HOME")?[..], b"/.cache/rstex"].concat()),
        },
    }
}

fn cache_dir_name() -> Option<PathBuf> {
    let rule = if cfg!(windows) { CacheRule::Windows } else if cfg!(target_os = "macos") { CacheRule::MacOs } else { CacheRule::Xdg };
    Some(path_of(&cache_dir_under(rule, &getenv)?).into_owned()).filter(|d| d.is_absolute())
}

pub fn cache_dir() -> Option<PathBuf> {
    static CHECKED: std::sync::Mutex<Option<(PathBuf, bool)>> = std::sync::Mutex::new(None);
    let d = cache_dir_name()?;
    let mut c = CHECKED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((name, ok)) = &*c { if *name == d { return ok.then_some(d); } }
    let ok = private_dir(&d);
    *c = Some((d.clone(), ok));
    ok.then_some(d)
}

#[cfg(unix)]
fn owner_above(d: &Path) -> Option<u32> {
    use std::os::unix::fs::MetadataExt;
    d.ancestors().find_map(|a| std::fs::metadata(a).ok()).map(|m| m.uid())
}
#[cfg(unix)]
fn dir_can_be_trusted(is_dir: bool, uid: u32, mode: u32, euid: u32) -> bool { is_dir && uid == euid && mode & 0o022 == 0 }
#[cfg(unix)]
fn file_can_be_trusted(is_file: bool, uid: u32, mode: u32, euid: u32) -> bool { is_file && uid == euid && mode & 0o022 == 0 }

#[cfg(unix)]
fn private_dir(d: &Path) -> bool {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    let euid = unix_map::euid();
    if std::fs::symlink_metadata(d).is_err() {
        if euid == 0 && owner_above(d) != Some(0) { return false; }
        if let Some(p) = d.parent() { let _ = std::fs::create_dir_all(p); }
        let _ = std::fs::DirBuilder::new().mode(0o700).create(d);
    }
    let Ok(m) = std::fs::symlink_metadata(d) else { return false };
    dir_can_be_trusted(m.file_type().is_dir(), m.uid(), m.mode(), euid)
        && (m.mode() & 0o077 == 0 || std::fs::set_permissions(d, std::fs::Permissions::from_mode(m.mode() & 0o700)).is_ok())
}
#[cfg(windows)]
fn private_dir(d: &Path) -> bool { let _ = std::fs::create_dir_all(d); std::fs::symlink_metadata(d).is_ok_and(|m| m.file_type().is_dir()) }

#[cfg(unix)]
fn open_checked(o: &mut std::fs::OpenOptions, path: &Path) -> Option<(std::fs::File, std::fs::Metadata)> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let f = o.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path).ok()?;
    let m = f.metadata().ok()?;
    file_can_be_trusted(m.is_file(), m.uid(), m.mode(), unix_map::euid()).then_some((f, m))
}
#[cfg(windows)]
fn open_checked(o: &mut std::fs::OpenOptions, path: &Path) -> Option<(std::fs::File, std::fs::Metadata)> {
    let f = o.open(path).ok()?;
    let m = f.metadata().ok()?;
    m.is_file().then_some((f, m))
}

fn open_private_with(path: &Path) -> Option<(std::fs::File, std::fs::Metadata)> { open_checked(std::fs::OpenOptions::new().read(true), path) }
pub fn open_private(path: &Path) -> Option<std::fs::File> { open_private_with(path).map(|(f, _)| f) }

pub fn open_private_to_update(path: &Path) -> Option<std::fs::File> {
    let mut o = std::fs::OpenOptions::new();
    o.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    open_checked(&mut o, path).map(|(f, _)| f)
}

pub fn create_private(path: &Path) -> std::io::Result<std::fs::File> {
    let _ = std::fs::remove_file(path);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(path)
}

pub fn may_write_file_of(len: u64) -> bool {
    #[cfg(unix)] { len <= unix_map::file_size_limit() }
    #[cfg(windows)] { let _ = len; true }
}

pub fn publish_path(path: &Path, data: &[u8]) {
    let Some(dir) = path.parent() else { return };
    if !may_write_file_of(data.len() as u64) || std::fs::create_dir_all(dir).is_err() { return; }
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    if create_private(&tmp).and_then(|mut f| std::io::Write::write_all(&mut f, data)).is_err() { let _ = std::fs::remove_file(&tmp); return; }
    for _ in 0..if cfg!(windows) { 5 } else { 1 } {
        if std::fs::rename(&tmp, path).is_ok() { return; }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let _ = std::fs::remove_file(&tmp);
}

const CACHE_KEEP: usize = 8;
const CACHE_KEEP_YOUNG: u64 = 3600;
const CACHE_STALE_TMP: u64 = 86400;
const CACHE_MARK_USED: u64 = 86400;

fn age_of(t: Option<std::time::SystemTime>) -> u64 { t.and_then(|t| std::time::SystemTime::now().duration_since(t).ok()).map_or(0, |d| d.as_secs()) }

pub fn cache_mark_used(path: &Path, modified: Option<std::time::SystemTime>) {
    if age_of(modified) > CACHE_MARK_USED {
        if let Ok(f) = std::fs::OpenOptions::new().write(true).open(path) { let _ = f.set_modified(std::time::SystemTime::now()); }
    }
}

pub fn cache_prune(dir: &Path, prefix: &str) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut kind = Vec::new();
    for e in rd.flatten() {
        let name = e.file_name();
        let Some(name) = name.to_str().filter(|n| n.starts_with(prefix)) else { continue };
        let _ = name;
        let Ok(md) = e.metadata() else { continue };
        let age = age_of(md.modified().ok());
        if e.path().extension().and_then(|x| x.to_str()).is_some_and(|x| x.starts_with("tmp")) {
            if age > CACHE_STALE_TMP { let _ = std::fs::remove_file(e.path()); }
            continue;
        }
        kind.push((age, e.path()));
    }
    kind.sort();
    for (age, path) in kind.into_iter().skip(CACHE_KEEP) { if age > CACHE_KEEP_YOUNG { let _ = std::fs::remove_file(path); } }
}

pub fn well_known_trees() -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut years = |root: &[u8]| {
        let Ok(rd) = std::fs::read_dir(&*path_of(root)) else { return };
        let mut ys: Vec<_> = rd.flatten().map(|e| os_bytes(&e.file_name())).filter(|n| !n.is_empty() && n.iter().all(u8::is_ascii_digit)).collect();
        ys.sort();
        for y in ys.iter().rev() { out.push([root, b"/", y, b"/texmf-dist"].concat()); }
    };
    #[cfg(windows)] {
        years(&[&getenv(b"SystemDrive").unwrap_or_else(|| b"C:".to_vec())[..], b"/texlive"].concat());
        if let Some(d) = getenv(b"APPDATA") { out.push([&d[..], b"/TinyTeX/texmf-dist"].concat()); }
    }
    #[cfg(unix)] {
        years(b"/usr/local/texlive");
        years(b"/opt/texlive");
        let home = getenv(b"HOME").unwrap_or_default();
        #[cfg(target_os = "macos")] { out.push(b"/Library/TeX/Root/texmf-dist".to_vec()); out.push([&home[..], b"/Library/TinyTeX/texmf-dist"].concat()); }
        #[cfg(not(target_os = "macos"))] { out.push([&home[..], b"/.TinyTeX/texmf-dist"].concat()); }
        for p in [&b"/usr/share/texmf-dist"[..], b"/usr/share/texlive/texmf-dist", b"/usr/share/texmf"] { out.push(p.to_vec()); }
    }
    out
}

pub fn well_known_miktex() -> Vec<Vec<u8>> {
    #[allow(unused_mut)]
    let mut out = Vec::new();
    #[cfg(windows)] {
        if let Some(d) = getenv(b"LOCALAPPDATA") { out.push([&d[..], b"/Programs/MiKTeX"].concat()); }
        if let Some(d) = getenv(b"ProgramFiles") { out.push([&d[..], b"/MiKTeX"].concat()); }
    }
    #[cfg(target_os = "macos")] { out.push(b"/Applications/MiKTeX Console.app/Contents/Resources/miktex-dist".to_vec()); }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_rules_trust_pruning_and_path_lookup() {
        let at = |rule, vars: &[(&[u8], &[u8])]| cache_dir_under(rule, &|name| vars.iter().find(|(k, _)| *k == name).map(|(_, v)| v.to_vec()));
        assert_eq!(at(CacheRule::Xdg, &[(b"HOME", b"/h")]).unwrap(), b"/h/.cache/rstex");
        assert_eq!(at(CacheRule::Xdg, &[(b"HOME", b"/h"), (b"XDG_CACHE_HOME", b"/x")]).unwrap(), b"/x/rstex");
        assert_eq!(at(CacheRule::Xdg, &[(b"HOME", b"/h"), (b"XDG_CACHE_HOME", b"rel")]).unwrap(), b"/h/.cache/rstex");
        assert_eq!(at(CacheRule::MacOs, &[(b"HOME", b"/Users/u")]).unwrap(), b"/Users/u/Library/Caches/rstex");
        assert_eq!(at(CacheRule::Windows, &[(b"USERPROFILE", b"C:\\u")]).unwrap(), b"C:\\u\\AppData\\Local\\rstex\\cache");
        #[cfg(unix)] {
            assert!(dir_can_be_trusted(true, 1000, 0o40755, 1000) && !dir_can_be_trusted(true, 1000, 0o40775, 1000) && !dir_can_be_trusted(false, 1000, 0o120777, 1000));
            assert!(file_can_be_trusted(true, 1000, 0o100644, 1000) && !file_can_be_trusted(true, 1001, 0o100600, 1000) && !file_can_be_trusted(true, 1000, 0o100620, 1000));
        }

        let here = Path::new(env!("CARGO_MANIFEST_DIR"));
        for rel in ["", ".", "./", "../kpse"] {
            assert_eq!(find_on(&std::env::join_paths([Path::new(rel)]).unwrap(), "Cargo", &[".toml"]), None);
            assert_eq!(find_on(&std::env::join_paths([Path::new(rel), here]).unwrap(), "Cargo", &[".toml"]), Some(here.join("Cargo.toml")));
        }

        let d = std::env::temp_dir().join(format!("rstex-kpse-prune-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let aged = |p: &Path, age: u64| {
            std::fs::write(p, b"x").unwrap();
            let t = std::time::SystemTime::now() - std::time::Duration::from_secs(age);
            std::fs::OpenOptions::new().write(true).open(p).unwrap().set_modified(t).unwrap();
        };
        for k in 0..10u64 { aged(&d.join(format!("kpse-index-{k:02}")), CACHE_KEEP_YOUNG + 100 + k * 100); }
        aged(&d.join("kpse-index-99.tmp123"), CACHE_STALE_TMP + 100);
        aged(&d.join("kpse-index-98.tmp124"), 100);
        cache_prune(&d, "kpse-index-");
        for k in 0..10 { assert_eq!(d.join(format!("kpse-index-{k:02}")).exists(), k < CACHE_KEEP); }
        assert!(!d.join("kpse-index-99.tmp123").exists() && d.join("kpse-index-98.tmp124").exists());
        let p = d.join("f");
        aged(&p, CACHE_MARK_USED + 100);
        cache_mark_used(&p, std::fs::metadata(&p).unwrap().modified().ok());
        assert!(age_of(std::fs::metadata(&p).unwrap().modified().ok()) < 100);
        let _ = std::fs::remove_dir_all(&d);
    }
}
