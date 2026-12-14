//! OS-specific platform abstraction layer.
//!
//! `cfg(unix)`, `cfg(windows)`, `cfg(target_os)`, `libc::` and `windows_sys::` appear here and in
//! `crates/kpse`, and nowhere else.  Linux-only tuning is a `cfg` inside this module, never a semantic
//! difference: every platform must produce the same PDF bytes for the same inputs.
//!
//! Besides `raw.rs`, this is the only part of the engine allowed `unsafe`.

#[cfg(not(all(target_pointer_width = "64", target_endian = "little")))]
compile_error!("rstex supports only 64-bit little-endian targets");

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as sys;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as sys;

/// Clocks, counters and the sampler for `crate::prof`, with the feature `prof`.
#[cfg(feature = "prof")]
pub mod prof {
    pub use super::sys::prof::*;

    /// One hardware or software counter, as it read at the end of the run.
    pub struct Counter {
        pub name: &'static str,
        pub value: u64,
        pub enabled_ns: u64,
        /// Below `enabled_ns` if the counter was multiplexed.
        pub running_ns: u64,
    }

    /// What the sampler did.
    pub struct SamplerInfo {
        pub source: &'static str,
        /// Hz for the timer, events per sample for a counter.
        pub period: u64,
        pub samples: u64,
        pub dropped: u64,
        pub frames: u64,
    }
}

/// The alignment and commit granularity of the reservation.
pub const TWO_MIB: usize = 2 << 20;

/// Broken-down time, as `struct tm`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BrokenTime {
    pub year: i32,
    pub month: i32,
    pub day: i32,
    pub hour: i32,
    pub minute: i32,
    pub second: i32,
    /// Seconds east of UTC.
    pub gmtoff: i32,
}

/// What a checkpoint compares to decide whether a file changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileStat {
    pub size: u64,
    pub mtime: i64,
    pub mtime_nsec: i64,
    /// When the inode last changed, in nanoseconds: `utime` can set back `mtime` and not this, so an edit that keeps size,
    /// mtime and inode shows here.  0 where there is no such notion: see [`STAT_SEES_CONTENT`].
    pub change: i64,
    /// 0 where there is no such notion.
    pub inode: u64,
    /// A regular file, which can be read again and say the same: not `/dev/stdin`, not a FIFO.
    pub regular: bool,
}

/// True if an equal [`FileStat`] means the file was not written, which a checkpoint trusts for the files in a TeX tree.
/// Where it is false, those are hashed like the others.
pub const STAT_SEES_CONTENT: bool = sys::STAT_SEES_CONTENT;

/// Reserves `size` bytes of lazily zeroed, lazily committed address space, 2 MiB-aligned.
/// On failure, returns null.
pub fn reserve_zeroed(size: usize) -> *mut u8 {
    sys::reserve_zeroed(size)
}

/// What the process does first, before it has allocated much: on Linux, tells the C allocator that it has one busy thread and no memory to
/// give back, which saves the system calls of growing a thread's arena one page at a time.  On Windows, the handler for the image's pages.
pub fn process_init() {
    sys::process_init()
}

/// The smallest stack [`run_on_stack`] settles for: the oracle's depth of recursion, and much more.
const MIN_STACK: usize = 64 << 20;

/// What a full stack gets: as `overflow` would say it, for it is the same thing, but it can only go to stderr.  Nothing can be flushed from where this is printed, so the log ends some way short
/// of here, and the PDF is not written.
pub const STACK_MESSAGE: &str = "! TeX capacity exceeded, sorry [engine stack size]: recursion too deep; the log is cut short and there is no PDF.\n";

/// Runs `f` on a stack of `size` bytes, only reserved until touched, and returns what it returns.  On a new thread, which is how it can be done everywhere; glibc
/// on Linux can do it on this thread, with one thread and no waking of another on some other CPU.  With less if that much cannot be had, as under `ulimit -v`.  A full stack ends the run with
/// [`STACK_MESSAGE`].  What that costs on Unix, a handler and a signal stack, is in docs/BUILD.md.
pub fn run_on_stack(size: usize, f: impl FnOnce() -> i32 + Send + 'static) -> i32 {
    #[cfg(all(target_os = "linux", target_env = "gnu", not(feature = "prof")))]
    return sys::run_on_new_stack(size, f);
    #[cfg(not(all(target_os = "linux", target_env = "gnu", not(feature = "prof"))))]
    {
        let job = std::sync::Arc::new(std::sync::Mutex::new(Some(f)));
        let mut size = size;
        loop {
            let j = job.clone();
            let thread = std::thread::Builder::new().stack_size(size).spawn(move || {
                sys::engine_stack_begins(size);
                let f = j.lock().unwrap_or_else(|e| e.into_inner()).take();
                f.map_or(101, |f| f())
            });
            match thread {
                Ok(t) => return t.join().unwrap_or(101),
                Err(_) if size > MIN_STACK => size /= 4,
                Err(e) => fatal(&format!("rstex: fatal: cannot start the engine's thread: {}\n", os_error_text(&e))),
            }
        }
    }
}

/// `what` on stderr, and the end of the process with the status TeX has for a fatal error: for what comes before TeX can say anything.
pub fn fatal(what: &str) -> ! {
    rstex_kpse::write_stderr(what.as_bytes());
    std::process::exit(1)
}

/// What `strerror` says of `e`, without what Rust adds.
pub fn os_error_text(e: &std::io::Error) -> String {
    let text = e.to_string();
    match text.split_once(" (os error") {
        Some((t, _)) => t.to_string(),
        None => text,
    }
}

/// Lets huge pages back the 2 MiB chunks inside `p..p+size`, part of a reservation, whatever the system's default is.  The rest of a reservation
/// stays with small pages, since a huge page costs the zeroing of 2 MiB however little of it is touched: `Tex::alloc` chooses.  Only a hint.
pub fn advise_huge(p: *mut u8, size: usize) {
    sys::advise_huge(p, size)
}

/// Moves what is in the 2 MiB chunks around `p..p+size` to huge pages now, for a run that has shown it will be long enough to pay for it.
pub fn collapse_huge(p: *mut u8, size: usize) {
    sys::collapse_huge(p, size)
}

/// Asks for the pages of the next `bytes` the allocator hands out, in one go instead of one fault each.  For a short run; only a hint.
pub fn prefault_heap(bytes: usize) {
    sys::prefault_heap(bytes)
}

/// The system's page size.
pub fn page_size() -> usize {
    sys::page_size()
}

/// The code that PNG rows go through on this CPU: the image crate's functions compiled for AVX2 where it has AVX2,
/// which std asks it once, and the plain ones elsewhere.  Both give the same bytes.  Code compiled for a CPU feature
/// can only be called in `unsafe`, which `rstex_image` does not allow, so the choice is made here and handed to it.
pub fn png_kernels() -> rstex_image::png::Kernels {
    use rstex_image::png;
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx2") {
        // SAFETY, for both: the CPU has AVX2, all that the functions were compiled to need.
        return png::Kernels {
            unfilter: |rows, prev, bpp| unsafe { png::unfilter_rows_avx2(rows, prev, bpp) },
            split: |row, color, alpha, rgb, wide| unsafe { png::split_row_avx2(row, color, alpha, rgb, wide) },
        };
    }
    png::Kernels::PLAIN
}

/// Maps `size` bytes of `file` from `offset` over `p..p+size` privately: reads see the file, and a write copies the page.  `p` and `offset` are
/// aligned to [`page_size`], and the range is inside a reservation and holds nothing yet.  False, leaving the range as it was, where the system has no such
/// thing or it fails: the caller reads the bytes instead.
pub fn map_file_private(file: &std::fs::File, offset: u64, p: *mut u8, size: usize) -> bool {
    sys::map_file_private(file, offset, p, size)
}

/// The four lanes of `checkpoint::image_sum` over `data`, whole stripes of 32 bytes: for each stripe, `a[k]` takes its `k`th little-endian word, and then `b[k]`
/// takes `a[k]`, all wrapping.  Where the CPU has AVX2 the four lanes are one register, which takes a third of the instructions; the sums are the same, being the
/// same additions.  Every other CPU and target has [`fletcher_stripes_scalar`].
#[inline]
pub fn fletcher_stripes(data: &[u8], a: &mut [u64; 4], b: &mut [u64; 4]) {
    debug_assert!(data.len() % 32 == 0);
    #[cfg(target_arch = "x86_64")]
    {
        if std::arch::is_x86_feature_detected!("avx2") {
            // SAFETY: the CPU has AVX2, as just asked.
            unsafe { fletcher_stripes_avx2(data, a, b) };
            return;
        }
    }
    fletcher_stripes_scalar(data, a, b)
}

/// [`fletcher_stripes`] a stripe at a time, as `image_sum` always did.  LLVM does not vectorise it.
pub fn fletcher_stripes_scalar(data: &[u8], a: &mut [u64; 4], b: &mut [u64; 4]) {
    for s in data.chunks_exact(32) {
        for k in 0..4 {
            let w = u64::from_le_bytes([s[8 * k], s[8 * k + 1], s[8 * k + 2], s[8 * k + 3], s[8 * k + 4], s[8 * k + 5], s[8 * k + 6], s[8 * k + 7]]);
            a[k] = a[k].wrapping_add(w);
        }
        for k in 0..4 {
            b[k] = b[k].wrapping_add(a[k]);
        }
    }
}

/// [`fletcher_stripes`] with the lanes `a` and `b` in one register each: two stripes a turn, and one more if their number is odd.
///
/// # Safety
/// The CPU has AVX2.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn fletcher_stripes_avx2(data: &[u8], a: &mut [u64; 4], b: &mut [u64; 4]) {
    use core::arch::x86_64::*;
    let n = data.len() / 32;
    let p = data.as_ptr() as *const __m256i;
    // SAFETY: unaligned loads and stores of 32 bytes, each all inside `a`, `b` or one of the `n` whole stripes of `data`.  x86 is little-endian, so lane k of a
    // stripe is its word k.
    unsafe {
        let mut va = _mm256_loadu_si256(a.as_ptr() as *const __m256i);
        let mut vb = _mm256_loadu_si256(b.as_ptr() as *const __m256i);
        let mut i = 0;
        while i + 2 <= n {
            va = _mm256_add_epi64(va, _mm256_loadu_si256(p.add(i)));
            vb = _mm256_add_epi64(vb, va);
            va = _mm256_add_epi64(va, _mm256_loadu_si256(p.add(i + 1)));
            vb = _mm256_add_epi64(vb, va);
            i += 2;
        }
        if i < n {
            va = _mm256_add_epi64(va, _mm256_loadu_si256(p.add(i)));
            vb = _mm256_add_epi64(vb, va);
        }
        _mm256_storeu_si256(a.as_mut_ptr() as *mut __m256i, va);
        _mm256_storeu_si256(b.as_mut_ptr() as *mut __m256i, vb);
    }
}

/// Reads `file` from its start to its end onto `out`, as `Read::read_to_end` does, for a regular file just opened, whose metadata has just said `size`.  `std`'s own
/// asks the system for the size and the position again before it reads: two system calls more for each file a run reads whole.
pub fn read_to_end_sized(file: &mut std::fs::File, size: u64, out: &mut Vec<u8>) -> std::io::Result<()> {
    sys::read_to_end_sized(file, size, out)
}

/// Reads exactly `buf.len()` bytes of `file` at `offset`, without moving a file position.
pub fn read_exact_at(file: &std::fs::File, offset: u64, buf: &mut [u8]) -> bool {
    sys::read_exact_at(file, offset, buf)
}

/// Fills each of `bufs` in turn from the bytes of `file` at `offset`, as [`read_exact_at`] would one after the other, in one system call where the system has one:
/// Linux's `preadv`.  Elsewhere it is those reads.
pub fn read_exact_vectored_at(file: &std::fs::File, offset: u64, bufs: &mut [&mut [u8]]) -> bool {
    #[cfg(target_os = "linux")]
    return sys::read_exact_vectored_at(file, offset, bufs);
    #[cfg(not(target_os = "linux"))]
    {
        let mut offset = offset;
        for b in bufs {
            if !read_exact_at(file, offset, b) {
                return false;
            }
            offset += b.len() as u64;
        }
        true
    }
}

/// Maps what is at `p..p+size` for reading, so that looking at it takes no fault for each page.  Only a hint.
pub fn populate_read(p: *mut u8, size: usize) {
    sys::populate_read(p, size)
}

/// Gives back a reservation.
///
/// # Safety
/// `p` came from [`reserve_zeroed`] with this `size`, and nothing refers to it any more.
pub unsafe fn release(p: *mut u8, size: usize) {
    unsafe { sys::release(p, size) }
}

/// A private buffer as fast to fill as the image, for a checkpoint's copy of it: a reservation of its own, with huge pages where the system has them, since all of it gets
/// filled.  A worker writes it out while the engine goes on.
pub struct HugeBuf {
    p: *mut u8,
    len: usize,
}

// SAFETY: the buffer is owned, and the raw pointer is only ever used through `&self` or `&mut self`.
unsafe impl Send for HugeBuf {}

impl HugeBuf {
    /// `len` zero bytes, or `None`.
    pub fn new(len: usize) -> Option<HugeBuf> {
        let p = reserve_zeroed(len.max(1));
        if p.is_null() {
            return None;
        }
        advise_huge(p, len);
        let buf = HugeBuf { p, len };
        if commit_range(p, len) { Some(buf) } else { None }
    }

    /// As [`HugeBuf::new`] with small pages and nothing committed, for something sparse: a page not yet touched is zero and costs nothing, on Windows by the handler of every reservation.
    pub fn new_small(len: usize) -> Option<HugeBuf> {
        let p = reserve_zeroed(len.max(1));
        if p.is_null() {
            return None;
        }
        Some(HugeBuf { p, len })
    }

    pub fn as_slice(&self) -> &[u8] {
        // SAFETY: `p..p+len` is ours, committed, and zero or written since.
        unsafe { core::slice::from_raw_parts(self.p, self.len) }
    }

    pub fn as_mut_slice(&mut self) -> &mut [u8] {
        // SAFETY: as above, and `&mut self` makes it the only reference.
        unsafe { core::slice::from_raw_parts_mut(self.p, self.len) }
    }
}

impl Drop for HugeBuf {
    fn drop(&mut self) {
        // SAFETY: from `reserve_zeroed`, with the size it was asked for, and no slice outlives `self`.
        unsafe { release(self.p, self.len.max(1)) }
    }
}

/// A file as a slice, to read: mapped and not copied where the system can do that, and read into memory where not.
pub struct FileView {
    p: *const u8,
    len: usize,
    bytes: Vec<u8>,
}

// SAFETY: it only reads, and the mapping is owned.
unsafe impl Send for FileView {}

impl FileView {
    /// The first `len` bytes of `file`, which must be there and stay there.
    pub fn new(file: &std::fs::File, len: usize) -> Option<FileView> {
        Self::new_inner(file, len, true)
    }

    /// Lazy-faulting variant for files with sparse random access.
    pub fn new_lazy(file: &std::fs::File, len: usize) -> Option<FileView> {
        Self::new_inner(file, len, false)
    }

    fn new_inner(file: &std::fs::File, len: usize, populate: bool) -> Option<FileView> {
        if len == 0 {
            return Some(FileView { p: core::ptr::null(), len: 0, bytes: Vec::new() });
        }
        let p = if env_var(b"RSTEX_PAGE_NO_MAP").is_none() {
            if populate { sys::map_file_view(file, len) } else { sys::map_file_view_lazy(file, len) }
        } else { core::ptr::null() };
        if !p.is_null() {
            return Some(FileView { p, len, bytes: Vec::new() });
        }
        let mut bytes = vec![0; len];
        if read_exact_at(file, 0, &mut bytes) { Some(FileView { p: core::ptr::null(), len, bytes }) } else { None }
    }

    pub fn as_slice(&self) -> &[u8] {
        if self.p.is_null() {
            return &self.bytes;
        }
        // SAFETY: `p..p+len` is a mapping of ours, for as long as `self` lives.
        unsafe { core::slice::from_raw_parts(self.p, self.len) }
    }
}

impl Drop for FileView {
    fn drop(&mut self) {
        if !self.p.is_null() {
            // SAFETY: from `map_file_view` with this length, and no slice outlives `self`.
            unsafe { sys::unmap_file_view(self.p, self.len) }
        }
    }
}

/// Makes `p..p+size`, inside a reservation, usable by the kernel as well as by us.  It is needed before
/// a system call fills pages or reads them directly: on Windows `ReadFile` into uncommitted pages, and `WriteFile` from them, fail rather than
/// faulting.  A no-op where pages commit on any first touch.  False if the system has no more to commit.
pub fn commit_range(p: *mut u8, size: usize) -> bool {
    sys::commit_range(p, size)
}

/// Seconds east of UTC, from what the same moment is in local time and in UTC: a zone is less than a day away.  Plain, so that it can be tested where it is not needed.
pub fn zone_offset(local: &BrokenTime, utc: &BrokenTime) -> i32 {
    let clock = |t: &BrokenTime| t.hour * 3600 + t.minute * 60 + t.second;
    let mut off = clock(local) - clock(utc);
    if (local.year, local.month, local.day) != (utc.year, utc.month, utc.day) {
        off += if (local.year, local.month, local.day) > (utc.year, utc.month, utc.day) { 86400 } else { -86400 };
    }
    off
}

/// `epoch`, in UTC or in local time.
pub fn broken_time(epoch: i64, utc: bool) -> BrokenTime {
    sys::broken_time(epoch, utc)
}

/// A variable for a child process, as bytes.
pub type EnvVar = (Vec<u8>, Vec<u8>);

/// Runs a command through the system's shell, `\write18`, with `env` added to the environment it
/// inherits; returns its exit status, or -1.
pub fn shell(command: &[u8], env: &[EnvVar]) -> i32 {
    sys::shell(command, env)
}

/// glibc has a `getopt_long` of its own, and elsewhere texmfmp.c gets kpathsea's getopt.c, whose messages are in other words.
pub const GLIBC_GETOPT: bool = cfg!(all(target_os = "linux", target_env = "gnu"));

/// The name of this program's file as the system has it, which is `kpse_invocation_name` under `#ifdef WIN32`: kpathsea finds that by `SearchPath`, whatever `argv[0]` says.
pub fn own_file_name() -> Option<Vec<u8>> {
    std::env::current_exe().ok()?.file_name().map(|n| path_to_bytes(std::path::Path::new(n)))
}

/// True if a child process can have this directory as its working directory.
pub fn can_work_in(path: &std::path::Path) -> bool {
    sys::can_work_in(path)
}

/// Finds a program along `PATH` with Windows's `SearchPath`: nothing, on a system that has none.
pub fn search_path(name: &[u8], extension: &str) -> Option<Vec<u8>> {
    sys::search_path(name, extension)
}

/// What `cmd /c` is given for a command on Windows: `kpathsea_fsyscp_system` of knj.c.  `'` is `"`, and a command with a blank in it goes in one more pair of quotes, since `cmd` takes off the first and the last
/// quote of its line when it begins with one: `"a b.exe" "c d"` would otherwise reach it as `a b.exe" "c d`.  `kpathsea_fsyscp_popen` puts in the same pair, and `runpopen` has changed the `'` by then.
/// A plain function, so that it can be tested where it does not apply.
pub fn cmd_argument(command: &[u8]) -> Vec<u8> {
    let blank = command.iter().any(|&c| c == b' ' || c == b'\t');
    let mut out = Vec::with_capacity(command.len() + 2);
    if blank {
        out.push(b'"');
    }
    out.extend(command.iter().map(|&c| if c == b'\'' { b'"' } else { c }));
    if blank {
        out.push(b'"');
    }
    out
}

/// What C's `system` returns for a command that exited with `code`, for the message of `runsystem`.
pub fn system_status(code: i32) -> i32 {
    sys::system_status(code)
}

/// `popen(command, "r")`, up to the end of the output: the bytes it wrote, or `None` if it could not start.
/// Its standard error stays ours.
pub fn popen_read(command: &[u8], env: &[EnvVar]) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut child = sys::shell_command(command, env).stdout(std::process::Stdio::piped()).spawn().ok()?;
    let mut out = Vec::new();
    if let Some(mut o) = child.stdout.take() {
        let _ = o.read_to_end(&mut out);
    }
    let _ = child.wait();
    Some(out)
}

/// `popen(command, "w")`: the child, with its standard input a pipe.
pub fn popen_write(command: &[u8], env: &[EnvVar]) -> Option<std::process::Child> {
    sys::shell_command(command, env).stdin(std::process::Stdio::piped()).spawn().ok()
}

/// `catch_interrupt` of texmfmp.c: from now on an interrupt from the user sets `*cell`, TeX's `interrupt`, which it looks at between tokens, unless the process was started with
/// interrupts ignored.  `cell` lies in the image, which does not move.
pub fn catch_interrupt(cell: &mut i32) {
    sys::catch_interrupt(cell)
}

/// `DOSISH` of kpathsea: the system quotes and names commands as Windows does.
pub const DOSISH: bool = sys::DOSISH;

/// `QUOTE` of texmfmp.c: what a restricted `\write18` puts around each argument.
pub const SHELL_QUOTE: u8 = sys::SHELL_QUOTE;

/// TeX sees file names as bytes; the conversion happens at this boundary.
pub fn path_from_bytes(p: &[u8]) -> std::path::PathBuf {
    sys::path_from_bytes(p)
}

/// The bytes TeX sees for a path.
pub fn path_to_bytes(p: &std::path::Path) -> Vec<u8> {
    sys::path_to_bytes(p)
}

/// An environment variable.
pub fn env_var(name: &[u8]) -> Option<Vec<u8>> {
    sys::env_var(name)
}

/// Size, modification time and identity of a file.
pub fn file_stat(path: &[u8]) -> Option<FileStat> {
    sys::file_stat(path)
}

/// Size, modification time, identity and permission/owner token of a file.
pub fn file_stat_perm(path: &[u8]) -> Option<(FileStat, u64)> {
    sys::file_stat_perm(path)
}

/// Fast platform scan for `\n` or `\r` when available.
#[inline]
pub fn find_line_end(data: &[u8]) -> Option<usize> {
    sys::find_line_end(data)
}

/// True if both names are one file that exists: a whole path, a `..`, a symbolic link or a second link.  By device and inode, where there are such things, and by the canonical path elsewhere, which
/// does not see a second link.
pub fn same_file(a: &[u8], b: &[u8]) -> bool {
    sys::same_file(a, b)
}

/// This program again, in place of this process where the system can do that, with these arguments, of which the first is what it says it was called.  If it returns,
/// it returns the status to exit with: the new program's where it ran as a child, or 1 with a message if it would not start.
pub fn run_again(args: &[std::ffi::OsString]) -> i32 {
    sys::run_again(args)
}

/// `IS_DIR_SEP`, §542.
#[inline(always)]
pub fn is_dir_sep(c: i32) -> bool {
    sys::is_dir_sep(c)
}

/// True if a file name is absolute, as `kpse_absolute_p`.
pub fn is_absolute(name: &[u8]) -> bool {
    sys::is_absolute(name)
}

/// A directory that `b` makes is for its owner alone.
pub fn dir_builder_private(b: &mut std::fs::DirBuilder) {
    sys::dir_builder_private(b)
}

/// Publishes a finished file: rename, with a retry on Windows, since a reader may hold it open.
pub fn publish(tmp: &[u8], dest: &[u8]) -> std::io::Result<()> {
    sys::publish(tmp, dest)
}

/// `chgto_oem` of synctex.c: a file's name as a `.synctex` file has it.  As it stands but on Windows, where it is in the code page of the system's file calls.
pub fn name_for_file_apis(name: &[u8]) -> std::borrow::Cow<'_, [u8]> {
    sys::name_for_file_apis(name)
}

/// What goes to the terminal, flushed.
pub fn write_stdout(bytes: &[u8]) {
    sys::write_stdout(bytes)
}

/// True if standard output is what C's stdio calls a terminal, and writes out as each line ends, or sooner: glibc and macOS give `stdout` a line buffer when `isatty` says so, and on Windows
/// the C runtime writes to a character device at each call.  A pipe or a file has a full buffer, which goes out when it is full and at `fflush`.
pub fn stdout_is_terminal() -> bool {
    sys::stdout_is_terminal()
}

/// What goes to standard error.
pub fn write_stderr(bytes: &[u8]) {
    rstex_kpse::write_stderr(bytes)
}

/// True if a rename over this file leaves what `fopen (name, "w")` on it would leave: not a symbolic link, which C writes through, or a device, or a file that has another name too.
pub fn replaceable(m: &std::fs::Metadata) -> bool {
    sys::replaceable(m)
}

/// C's `errno == EACCES` after a call that gave this.
pub fn is_access_denied(e: &std::io::Error) -> bool {
    sys::is_access_denied(e)
}

/// The working directory as `xgetcwd` gives it, with `/` on Windows too.
pub fn current_dir_bytes() -> Vec<u8> {
    let mut d = std::env::current_dir().map(|d| path_to_bytes(&d)).unwrap_or_default();
    if DOSISH {
        for c in d.iter_mut().filter(|c| **c == b'\\') {
            *c = b'/';
        }
    }
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The kernel a CPU with AVX2 takes gives the scalar loop's lanes, from any lanes, over any number of stripes at any alignment.
    #[test]
    fn fletcher_stripes_are_the_scalar_ones() {
        let data: Vec<u8> = (0..20000u32).map(|k| (k.wrapping_mul(2246822519).rotate_left(11) >> 7) as u8).collect();
        let lanes = [[0u64; 4], [1, u64::MAX, 1 << 63, 0x0123_4567_89ab_cdef], [u64::MAX; 4]];
        for stripes in (0..=9).chain([31, 128, 600]) {
            for start in [0, 1, 8, 31] {
                let d = &data[start..start + 32 * stripes];
                for (i, &a0) in lanes.iter().enumerate() {
                    let b0 = lanes[(i + 1) % lanes.len()];
                    let (mut a, mut b) = (a0, b0);
                    fletcher_stripes_scalar(d, &mut a, &mut b);
                    let (mut a1, mut b1) = (a0, b0);
                    fletcher_stripes(d, &mut a1, &mut b1);
                    assert_eq!((a, b), (a1, b1), "{stripes} stripes from {start}");
                    #[cfg(target_arch = "x86_64")]
                    if std::arch::is_x86_feature_detected!("avx2") {
                        let (mut a2, mut b2) = (a0, b0);
                        // SAFETY: the CPU has AVX2.
                        unsafe { fletcher_stripes_avx2(d, &mut a2, &mut b2) };
                        assert_eq!((a, b), (a2, b2), "{stripes} stripes from {start}");
                    }
                }
            }
        }
    }

    #[test]
    fn reservation_is_aligned_zeroed_and_lazy() {
        // A large reservation costs nothing until touched.
        let size = 1usize << 33;
        let p = reserve_zeroed(size);
        assert!(!p.is_null());
        assert_eq!(p as usize % TWO_MIB, 0);
        commit_range(p, 4096);
        // SAFETY: both offsets are inside the reservation.
        unsafe {
            assert_eq!(p.read(), 0);
            p.add(size - 1).write(7);
            assert_eq!(p.add(size - 1).read(), 7);
            release(p, size);
        }
    }

    #[test]
    fn time_is_broken_down() {
        // 2023-11-14 22:13:20 UTC
        let t = broken_time(1700000000, true);
        assert_eq!((t.year, t.month, t.day, t.hour, t.minute, t.second), (2023, 11, 14, 22, 13, 20));
        assert_eq!(t.gmtoff, 0);
    }

    #[test]
    fn a_zone_is_what_lies_between_two_clocks() {
        let at = |year, month, day, hour, minute| BrokenTime { year, month, day, hour, minute, ..BrokenTime::default() };
        assert_eq!(zone_offset(&at(2026, 3, 5, 12, 0), &at(2026, 3, 5, 12, 0)), 0);
        assert_eq!(zone_offset(&at(2026, 3, 5, 14, 30), &at(2026, 3, 5, 12, 0)), 9000);
        assert_eq!(zone_offset(&at(2026, 3, 5, 7, 0), &at(2026, 3, 5, 12, 0)), -18000);
        // Across a day, a month and a year, each way.
        assert_eq!(zone_offset(&at(2026, 3, 6, 1, 0), &at(2026, 3, 5, 23, 0)), 7200);
        assert_eq!(zone_offset(&at(2026, 2, 1, 1, 0), &at(2026, 1, 31, 23, 0)), 7200);
        assert_eq!(zone_offset(&at(2026, 1, 1, 1, 0), &at(2025, 12, 31, 23, 0)), 7200);
        assert_eq!(zone_offset(&at(2026, 1, 31, 20, 0), &at(2026, 2, 1, 1, 0)), -18000);
        assert_eq!(zone_offset(&at(2025, 12, 31, 14, 0), &at(2026, 1, 1, 2, 0)), -43200);
    }

    #[test]
    fn what_rust_adds_to_an_error_goes() {
        let e = std::io::Error::from_raw_os_error(2);
        assert!(!os_error_text(&e).contains("os error"), "{e}");
        assert_eq!(os_error_text(&std::io::Error::other("as it is")), "as it is");
    }

    #[test]
    fn paths_round_trip_as_bytes() {
        let b = b"some/dir/file.tex";
        assert_eq!(path_to_bytes(&path_from_bytes(b)), b);
    }

    /// A stack that fills up says so, in a process of its own, and this is that process when the variable says so.
    #[test]
    fn a_full_stack_has_a_message_and_a_status() {
        #[allow(unconditional_recursion)]
        fn deeper(n: u64) -> u64 {
            let mut room = [n; 64];
            core::hint::black_box(&mut room);
            deeper(n + 1) + room[n as usize % 64]
        }
        if env_var(b"RSTEX_TEST_FULL_STACK").is_some() {
            run_on_stack(MIN_STACK, || deeper(0) as i32);
            return;
        }
        let o = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "platform::tests::a_full_stack_has_a_message_and_a_status", "--nocapture", "--test-threads=1"])
            .env("RSTEX_TEST_FULL_STACK", "1")
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(err.contains(STACK_MESSAGE), "{err}");
        assert_eq!(o.status.code(), Some(1), "{err}");
    }

    /// Any other fault is left alone, and is what it would have been.
    #[cfg(unix)]
    #[test]
    fn another_fault_stays_what_it_is() {
        if env_var(b"RSTEX_TEST_OTHER_FAULT").is_some() {
            run_on_stack(MIN_STACK, || {
                // SAFETY: not at all: this is the fault.
                unsafe { core::ptr::null_mut::<u64>().write_volatile(1) };
                0
            });
            return;
        }
        let o = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "platform::tests::another_fault_stays_what_it_is", "--nocapture", "--test-threads=1"])
            .env("RSTEX_TEST_OTHER_FAULT", "1")
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(!err.contains(STACK_MESSAGE), "{err}");
        assert_eq!(o.status.code(), None, "a signal ended it: {err}");
    }

    #[test]
    fn shell_reports_status() {
        assert_eq!(shell(b"exit 3", &[]), 3);
    }

    /// `chgto_oem`: for an ASCII name there is nothing to change anywhere, and a runner's code page has one byte for the character here.
    #[test]
    fn a_name_for_a_synctex_file() {
        assert_eq!(&*name_for_file_apis(b"c:/a/doc.tex"), b"c:/a/doc.tex");
        #[cfg(unix)]
        assert_eq!(&*name_for_file_apis("caf\u{e9}.tex".as_bytes()), "caf\u{e9}.tex".as_bytes());
        #[cfg(windows)]
        // SAFETY: no arguments to get wrong.
        if unsafe { windows_sys::Win32::Globalization::GetACP() } == 1252 {
            assert_eq!(&*name_for_file_apis("caf\u{e9}.tex".as_bytes()), b"caf\xe9.tex");
        }
    }

    /// What goes to `cmd /c`, whichever system this runs on.
    #[test]
    fn a_command_for_cmd_has_its_quotes() {
        assert_eq!(cmd_argument(b"dir"), b"dir");
        assert_eq!(cmd_argument(b"exit 3"), b"\"exit 3\"");
        assert_eq!(cmd_argument(b"a\tb"), b"\"a\tb\"");
        assert_eq!(cmd_argument(b"\"a b.exe\" \"c d\""), b"\"\"a b.exe\" \"c d\"\"");
        assert_eq!(cmd_argument(b"'a b.exe' 'c d'"), b"\"\"a b.exe\" \"c d\"\"");
        assert_eq!(cmd_argument(b"it's"), b"it\"s");
        assert_eq!(cmd_argument(b""), b"");
    }

    /// `cmd` takes off the first and the last quote of a line that begins with one: this reaches it whole only through [`cmd_argument`].
    #[cfg(windows)]
    #[test]
    fn a_quoted_program_with_quoted_arguments_goes_through_cmd() {
        assert_eq!(shell(b"\"%COMSPEC%\" /c \"exit 4\"", &[]), 4);
        assert_eq!(shell(b"'%COMSPEC%' /c 'exit 5'", &[]), 5);
        assert_eq!(popen_read(b"\"%COMSPEC%\" /c \"echo seen\"", &[]).unwrap().trim_ascii(), b"seen");
    }

    #[cfg(unix)]
    #[test]
    fn a_child_sees_what_it_is_given() {
        let env = [(b"RSTEX_PLATFORM_TEST".to_vec(), b"seen".to_vec())];
        assert_eq!(shell(b"test \"$RSTEX_PLATFORM_TEST\" = seen", &env), 0);
        assert_eq!(popen_read(b"echo \"$RSTEX_PLATFORM_TEST\"", &env).unwrap(), b"seen\n");
    }

    /// `system` and `popen` run `/bin/sh`, whatever the `PATH` says: an `sh` that comes first on it is not run, for `\write18`, a pipe either way, or an editor.  The child's `PATH` is the one
    /// a name would be looked up in, so the test needs no change to this process's.
    #[cfg(unix)]
    #[test]
    fn the_shell_is_bin_sh_whatever_the_path_holds() {
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("rstex-platform-sh-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ran = dir.join("ran");
        let sh = dir.join("sh");
        std::fs::write(&sh, format!("#!/bin/sh\necho \"$*\" >> '{}'\nexec /bin/sh \"$@\"\n", ran.display())).unwrap();
        std::fs::set_permissions(&sh, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = [dir.as_os_str().as_bytes(), b":", &env_var(b"PATH").unwrap_or_default()].concat();
        let env = [(b"PATH".to_vec(), path)];
        assert_eq!(shell(b"exit 3", &env), 3);
        assert_eq!(popen_read(b"echo seen", &env).unwrap(), b"seen\n");
        assert!(popen_write(b"cat >/dev/null", &env).unwrap().wait().unwrap().success());
        // By the name `sh`, as `system` and `popen` give it, which the shell's own messages begin with.
        assert_eq!(popen_read(b"echo \"$0\"", &env).unwrap(), b"sh\n");
        let said = std::fs::read_to_string(&ran).unwrap_or_default();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(said, "", "the sh on the PATH ran");
    }

    #[cfg(unix)]
    #[test]
    fn a_pipe_takes_what_is_written() {
        use std::io::Write;
        let dir = std::env::temp_dir().join(format!("rstex-platform-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("out");
        let cmd = format!("cat > '{}'", path.display());
        let mut child = popen_write(cmd.as_bytes(), &[]).unwrap();
        child.stdin.take().unwrap().write_all(b"abc\n").unwrap();
        child.wait().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"abc\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A vectored read fills its buffers as reads one after the other would: empty ones between, more of them than one call takes, a file's end in the last.  Past
    /// the end it fails, as `read_exact_at` does.  And a file read whole is what is in it, whatever its size said.
    #[test]
    fn reads_get_what_the_file_holds() {
        let dir = std::env::temp_dir().join(format!("rstex-platform-read-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("data");
        let data: Vec<u8> = (0..300_000u32).map(|k| (k.wrapping_mul(2654435761) >> 20) as u8).collect();
        std::fs::write(&path, &data).unwrap();
        let f = std::fs::File::open(&path).unwrap();
        let lens: Vec<usize> = (0..150).map(|k| [0, 1, 7, 164, 4096, 0, 33][k % 7]).collect();
        let total: usize = lens.iter().sum();
        for start in [0, 5, data.len() - total] {
            let mut room = vec![0u8; total];
            let mut bufs: Vec<&mut [u8]> = Vec::new();
            let mut rest = &mut room[..];
            for &n in &lens {
                let (b, r) = rest.split_at_mut(n);
                bufs.push(b);
                rest = r;
            }
            assert!(read_exact_vectored_at(&f, start as u64, &mut bufs));
            assert_eq!(room, data[start..start + total]);
        }
        let mut one = [0u8; 2];
        assert!(!read_exact_vectored_at(&f, data.len() as u64 - 1, &mut [&mut one[..]]));
        assert!(read_exact_vectored_at(&f, 0, &mut [&mut [][..], &mut [][..]]));
        // Closed before the directory goes, which Windows may refuse while a file in it is open.
        drop(f);
        for size in [0, 10, data.len() as u64, data.len() as u64 + 100] {
            let mut f = std::fs::File::open(&path).unwrap();
            let mut out = Vec::new();
            read_to_end_sized(&mut f, size, &mut out).unwrap();
            assert!(out == data, "size {size}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
