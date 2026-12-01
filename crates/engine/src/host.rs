//! Host and World, DESIGN.md section 6: everything that is not POD, and every side effect.
//!
//! - **World** is the only path to the operating system.  While a checkpoint may yet be taken, each lookup, read, stat
//!   and variable is recorded as an [`Observation`]; the clock, the shell and the terminal mark the run tainted instead.
//!   Nothing else in the engine touches `std::fs`, `std::env`, `std::process`, `std::io` or
//!   `std::time`; a grep in `tests/` enforces it.
//! - **Input files are memory.**  A file is read whole on open; `input_ln` is memchr plus copy.
//!   Every open input stores its path and logical position, with whole-line semantics.
//! - **Output is a journal.**  Log, `.fls`, `\openout` and SyncTeX streams go through
//!   [`OutFile`], which can keep their bytes for re-materialising on snapshot restore.
//! - **PDF output is a chunk list** with deferred offsets and no seek-back: [`PdfOut`].
//! - **Printing plumbing**: `term_out`, `log_file` and `write_file[j]`, the targets of `selector`,
//!   are reached through `wterm_*`, `wlog_*` and `write_file_*` below.  Part 5's `print_char`,
//!   `print_ln` and friends use only these.
//!
//! Host is the last field of `Tex`, constructed in place, and never snapshotted.  What differs by
//! operating system is in `platform/`; there is no `cfg` here.
//!
//! # What whoever starts the engine has to do
//!
//! This is what `maininit` and `parse_options` of texmfmp.c leave behind.  Nothing here happens by itself, and all
//! of it comes before the first lookup:
//!
//! - [`World::set_program_name`] with `-progname`, or else the dump name: `TEXINPUTS.pdflatex` depends on it.
//! - [`World::init_output_directory`] with `-output-directory`, or `None`.
//! - `format_default_length` and `host.tex_format_default`; `shellenabledp` and `restrictedshell` as
//!   `init_shell_escape` leaves them.  The list of allowed commands is read here, at the first command.
//! - `host.command_line`, `host.c_job_name` (`-jobname`), `host.world.recorder_enabled` (`-recorder`),
//!   `host.output_comment`, `host.translate_filename`.
#![forbid(unsafe_code)]
#![allow(non_snake_case, dead_code)]

use std::io::{BufRead, Read, Write};

use crate::platform::{self, FileStat, path_from_bytes as path_of};
use crate::state::*;

// ---------------------------------------------------------------------------
// File identities.
// ---------------------------------------------------------------------------

/// WEB's file variables are small integers: `log_file` is `LOG_FILE`, `read_file[n]` is
/// `read_file(n)`, `write_file[j]` is `write_file(j)`, `input_file[k]` is `input_file(k)`,
/// `cur_file` is `self.cur_file()`.
pub type FileId = i32;
pub const LOG_FILE: FileId = 0;
pub const DVI_FILE: FileId = 1;
pub const PDF_FILE: FileId = 2;
pub const TFM_FILE: FileId = 3;
pub const VF_FILE: FileId = 4;
pub const FMT_FILE: FileId = 5;
pub const POOL_FILE: FileId = 6;
pub const TERM_IN: FileId = 8;
pub(crate) const READ_FILE_BASE: FileId = 16;
pub(crate) const WRITE_FILE_BASE: FileId = 32;
pub(crate) const INPUT_FILE_BASE: FileId = 64;
const NUM_FILES: usize = INPUT_FILE_BASE as usize + MAX_IN_OPEN_CAP;

/// `read_file[n]`, §506.
#[inline(always)]
pub const fn read_file(n: i32) -> FileId {
    READ_FILE_BASE + n
}
/// `write_file[j]`, §1522.
#[inline(always)]
pub const fn write_file(j: i32) -> FileId {
    WRITE_FILE_BASE + j
}
/// `input_file[k]`, §326.
#[inline(always)]
pub const fn input_file(k: i32) -> FileId {
    INPUT_FILE_BASE + k
}

/// Kpathsea format codes used by WEB.
pub const KPSE_TEX_FORMAT: i32 = rstex_kpse::KPSE_TEX_FORMAT;
pub const KPSE_TFM_FORMAT: i32 = rstex_kpse::KPSE_TFM_FORMAT;
pub const KPSE_VF_FORMAT: i32 = rstex_kpse::KPSE_VF_FORMAT;
pub const KPSE_FMT_FORMAT: i32 = rstex_kpse::KPSE_FMT_FORMAT;
pub const KPSE_PK_FORMAT: i32 = rstex_kpse::KPSE_PK_FORMAT;

/// `version_string` from web2c's generated header, §61.
#[cfg(not(feature = "oracle-banner"))]
pub const VERSION_STRING: &[u8] = b" (rstex)";
#[cfg(feature = "oracle-banner")]
pub const VERSION_STRING: &[u8] = b" (TeX Live 2026/Arch Linux)";
/// kpathsea's `kpathsea_version_string`: the end of `\pdftexbanner` and of the job id.
pub const KPATHSEA_VERSION_STRING: &[u8] = b"kpathsea version 6.4.2";
/// §556.  An end of file is Control-Z at a Windows console.
pub const PROMPT_FILE_NAME_HELP_MSG: &[u8] = if platform::DOSISH { b"(Press Enter to retry, or Control-Z to exit" } else { b"(Press Enter to retry, or Control-D to exit" };

pub use crate::platform::is_dir_sep;

// ---------------------------------------------------------------------------
// World.
// ---------------------------------------------------------------------------

/// How far a run has observed something a checkpoint cannot reproduce.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Taint {
    #[default]
    None,
    /// No checkpoint past this point: `\write18`, pipe input, terminal `\read`, error state.
    Hard,
}

/// One observation of the outside world.  A checkpoint is valid only if each observation in its
/// ordered log would get the same answer now (DESIGN.md section 7).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Observation {
    Lookup { name: Vec<u8>, format: i32, must_exist: bool, found: Option<Vec<u8>> },
    /// `stat` is `None` if there was nothing to read.  `prefix` is how much was read, for a file still open at the
    /// checkpoint, and then `hash` is of that much.
    Read { path: Vec<u8>, stat: Option<FileStat>, hash: u64, prefix: Option<u64>, kind: ReadKind },
    /// `size_only`: `\\pdffilesize` looks at no more than that.
    Stat { path: Vec<u8>, stat: Option<FileStat>, size_only: bool },
    /// `cnf`: asked of kpathsea, which looks in the environment and `texmf.cnf`; otherwise of the environment.
    Env { name: Vec<u8>, value: Option<Vec<u8>>, cnf: bool },
    /// The run wrote this file and closed it: a read of it after this is answered by the run's own bytes.
    Output { path: Vec<u8> },
}

/// How a file read is checked again: DESIGN.md section 7.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadKind {
    /// By its content.
    Project,
    /// In a tree with an `ls-R`: by its stat, then by its content if that differs.
    Tds,
    /// A format: by its stat.
    Format,
}

/// A path as a pass compares it: `./gen.tex` is `gen.tex`.
fn pass_path(p: &[u8]) -> &[u8] {
    p.strip_prefix(b"./").unwrap_or(p)
}

/// What a pass did with one file outside the tree.
#[derive(Clone, Debug, Default)]
pub struct PassFile {
    /// The file's stat when the pass first read it, if that was before it wrote it: only such a read sees what an earlier pass left.
    pub read: Option<FileStat>,
    /// The pass wrote it.
    pub written: bool,
    /// The hash of what the pass found there: what it first read, or else what the file held when the pass began to write it, if it is a `.aux`, `.bcf` or `.idx`.
    pub before: Option<u64>,
    /// And what that was, for a `.aux`.
    pub before_bytes: Option<Vec<u8>>,
    /// What the pass first read of it does not end a line, which TeX's own files do: a pass killed has left it cut where a buffer ended.
    cut_short: bool,
    /// The PDF or DVI file, which is no side file: a document that reads its own size would never settle.  latexmk leaves it out for that reason.  The PDF read by another name is this too.
    pub main_output: bool,
    /// Another name of a file the pass had begun to write when it read this: what it read is its own doing, as under the file's own name.
    pub written_alias: bool,
    /// [`World::pass_keep`] has been here.
    kept: bool,
}

/// How a pass ended, for [`PassRecord::after`].
pub struct PassEnd<'a> {
    /// `\jobname`, if the run got so far.
    pub job: Option<&'a [u8]>,
    pub output_directory: Option<&'a [u8]>,
    /// The status it would exit with.
    pub code: i32,
}

/// A step of a digest of what a pass read: a name, and the hash of what it held.
pub fn pass_digest_step(digest: u64, path: &[u8], hash: u64) -> u64 {
    crate::checkpoint::xxh64(&[pass_path(path), &hash.to_le_bytes()[..]].concat(), digest)
}

/// What a pass of `--until-stable` keeps.  Only the driver of `crates/rstex/src/stable.rs` has one of these made: the engine notes things here and calls `after` at its very end.
pub struct PassRecord {
    /// The pass's number, from 1, and how many there may be.
    pub number: u32,
    pub limit: u32,
    /// Decides what comes next: it returns the status to exit with, or it does not return.
    pub after: fn(&PassRecord, &PassEnd<'_>) -> i32,
    index: std::collections::HashMap<Vec<u8>, usize>,
    list: Vec<(Vec<u8>, PassFile)>,
    /// Names a search did not find.
    pub probes: Vec<Vec<u8>>,
    /// The files a next pass would read otherwise than this one did, once the pass is over.
    pub changed: Vec<Vec<u8>>,
    /// Names the pass looked for and did not find, and then wrote: not in `changed`, since that a next pass would find one is a reason only if the log says it was missed, as latexmk has it.
    pub made: Vec<Vec<u8>>,
    /// The pass began with no `.aux`: as latexmk's first run, it knows no earlier state of what it reads.
    pub no_history: bool,
    /// Among those, one that the pass found cut short and has written whole since: an error of this pass may be nothing of the document's.
    pub repaired: bool,
    /// The `.aux` file made for this pass by [`World::pass_begin`].
    seeded: Option<Vec<u8>>,
    /// The job whose journal the driver has already looked at, if it could tell from the command line.
    pub looked_at: Option<Vec<u8>>,
    /// `<job>.rstex-state`, once the job has its name, and open once this pass has kept something there.
    state_path: Option<Vec<u8>>,
    journal: Option<std::fs::File>,
    /// How far the journal goes, up to its end mark.
    journal_len: u64,
    /// The PDF, while it is open and the file of that name still holds the last run's: `World::pdf_made`.  With its inode, for another spelling of the name.
    held_pdf: Option<(Vec<u8>, u64)>,
    /// For a save that changes nothing, `crates/rstex/src/stable.rs`: what the driver holds of the configuration, the digests of what the last pass read, all of it and what a restored pass found of it, and this pass's second one.
    pub config: u64,
    pub seen: Option<(u64, u64)>,
    pub preamble_digest: u64,
    pub may_collect: bool,
    /// True while this pass may yet turn out to be on what the last one read: then what it asks of the world is kept in `asked`, in the order of a checkpoint's log.
    pub collecting: bool,
    pub asked: Vec<Observation>,
}

/// What latexmk's `set_trivial_aux_fdb` writes when a document has no `.aux`, and LaTeX writes for one page with no references.
const SEED_AUX: &[u8] = b"\\relax \n\\gdef \\@abspage@last{1}\n";

/// `<job>.rstex-state` beside the outputs: what the side files held when this pass began to write them, as long as it runs, `World::pass_keep`, and once it has ended a line that says otherwise at the start of the file.  It is overwritten and not cut: a truncate is a transaction of the file system's, and the state
/// file would have two on each save, which took 2% of hello's CPU.  So it stays as long as what it has held, and what its first line does not speak of counts for nothing.
pub const STATE_SUFFIX: &[u8] = b".rstex-state";
pub const JOURNAL_HEAD: &[u8] = b"rstex-pass 1\n";
/// A pass over, with nothing to say.  Of the journal's length, so that it covers all that makes that one.
const NOTHING_HEAD: &[u8] = b"rstex-none 1\n";
/// What goes after a last entry, and the next one writes over.
const JOURNAL_END: &[u8] = b"E\n";
/// A side file larger than this is left to what a kill leaves of it: what is kept is written once more on each save, and a file of this size is no reference or table of contents.
const JOURNAL_MAX_FILE: u64 = 1 << 26;

/// Where the state of `job` lies.  The name as a run has it may be quoted.
pub fn pass_state_path(dir: Option<&[u8]>, job: &[u8]) -> Vec<u8> {
    let job: Vec<u8> = job.iter().copied().filter(|&c| c != b'"').collect();
    match dir {
        Some(d) if !platform::is_absolute(&job) => [d, b"/", &job, STATE_SUFFIX].concat(),
        _ => [&job[..], STATE_SUFFIX].concat(),
    }
}

fn journal_line<'a>(rest: &mut &'a [u8]) -> Option<&'a [u8]> {
    let e = rest.iter().position(|&c| c == b'\n')?;
    let (line, after) = rest.split_at(e);
    *rest = &after[1..];
    Some(line)
}

fn journal_entry<'a>(rest: &mut &'a [u8]) -> Option<(&'a [u8], Option<&'a [u8]>)> {
    if rest.starts_with(JOURNAL_END) {
        return None;
    }
    let (kind, sizes) = journal_line(rest)?.split_first()?;
    let (name_len, data_len) = std::str::from_utf8(sizes).ok()?.split_once(' ')?;
    let (name_len, data_len) = (name_len.parse::<usize>().ok()?, data_len.parse::<usize>().ok()?);
    let body = rest.get(..name_len.checked_add(data_len)?.checked_add(1)?)?;
    if body.last() != Some(&b'\n') || !matches!(kind, b'K' | b'N') {
        return None;
    }
    *rest = &rest[body.len()..];
    let (name, data) = body[..name_len + data_len].split_at(name_len);
    Some((name, (*kind == b'K').then_some(data)))
}

/// True for a name the journal may speak of: below its own directory, and nothing that `openout_any = p` would keep a document from writing.  The state file lies beside what a document has brought along, and the next build acts on it before anything else, so it can be someone else's: it must not be a way to write `~/.bashrc` or `.git/hooks`.
fn journal_name_ok(name: &[u8]) -> bool {
    !name.is_empty() && !platform::is_absolute(name) && !name.contains(&b'\\') && name.split(|&c| c == b'/').all(|part| part == b"." || part.first() != Some(&b'.'))
}

/// Each side file a pass that did not reach its end had begun to write, by its name below the state file's directory, what it held then, or `None` if it was not there: last first.  A kill can come between two entries, and a disk can fill up within one, so what is not whole does not count.
fn journal_entries(text: &[u8]) -> Option<Vec<(&[u8], Option<&[u8]>)>> {
    let mut rest = text.strip_prefix(JOURNAL_HEAD)?;
    let mut entries = Vec::new();
    while let Some(e) = journal_entry(&mut rest) {
        if journal_name_ok(e.0) {
            entries.push(e);
        }
    }
    entries.reverse();
    Some(entries)
}

/// Puts back what a pass that did not reach its end had begun to write: each file is as that pass found it, and one that was not there goes.  Only then is the journal gone, so a kill in here leaves the next run the same to do.  True if something was done.
pub fn pass_recover(state: &[u8]) -> bool {
    let Ok(text) = std::fs::read(path_of(state)) else { return false };
    pass_recover_from(state, &text)
}

/// [`pass_recover`], with what the file holds at hand.
pub fn pass_recover_from(state: &[u8], text: &[u8]) -> bool {
    let Some(entries) = journal_entries(text) else { return false };
    let dir = &state[..state.iter().rposition(|&c| c == b'/').map_or(0, |k| k + 1)];
    for (name, old) in entries {
        let path = [dir, name].concat();
        let _ = match old {
            Some(bytes) => std::fs::write(path_of(&path), bytes),
            None => std::fs::remove_file(path_of(&path)),
        };
    }
    let _ = std::fs::File::create(path_of(state));
    true
}

impl PassRecord {
    pub fn new(number: u32, limit: u32, after: fn(&PassRecord, &PassEnd<'_>) -> i32) -> Box<PassRecord> {
        Box::new(PassRecord {
            number,
            limit,
            after,
            index: Default::default(),
            list: Vec::new(),
            probes: Vec::new(),
            changed: Vec::new(),
            made: Vec::new(),
            no_history: false,
            repaired: false,
            seeded: None,
            looked_at: None,
            state_path: None,
            journal: None,
            journal_len: 0,
            held_pdf: None,
            config: 0,
            seen: None,
            preamble_digest: 0,
            may_collect: false,
            collecting: false,
            asked: Vec::new(),
        })
    }

    fn slot(&mut self, path: &[u8]) -> usize {
        let key = pass_path(path);
        if let Some(&n) = self.index.get(key) {
            return n;
        }
        let n = self.list.len();
        self.index.insert(key.to_vec(), n);
        self.list.push((key.to_vec(), PassFile::default()));
        n
    }

    /// What the pass did with this path.
    pub fn file(&self, path: &[u8]) -> Option<&PassFile> {
        self.index.get(pass_path(path)).map(|&n| &self.list[n].1)
    }

    /// The pass has ended with all its files closed, and they are what it leaves: `first` goes over the first line of the state file, which is the one step that says so.  False if this pass had no journal there.
    pub fn commit(&self, first: &[u8]) -> bool {
        use std::io::Seek;
        let Some(mut j) = self.journal.as_ref() else { return false };
        let _ = j.seek(std::io::SeekFrom::Start(0)).and_then(|_| j.write_all(first));
        true
    }

    /// As [`PassRecord::commit`], for a pass that wrote no side file.  Its last words on the state file, if it has any.
    pub fn commit_anyway(&self, first: &[u8]) {
        if !self.commit(first) {
            if let Some(state) = &self.state_path {
                if let Ok(mut f) = std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(path_of(state)) {
                    let _ = f.write_all(first);
                }
            }
        }
    }

    /// A pass over, whatever became of it, and it has nothing more to say.
    pub fn commit_nothing(&self) {
        self.commit(NOTHING_HEAD);
    }

    /// All the files outside the tree that the pass read or wrote, in the order it came to them.
    pub fn files(&self) -> impl Iterator<Item = (&[u8], &PassFile)> {
        self.list.iter().map(|(p, f)| (&p[..], f))
    }
}

/// What the driver gives for a format's name: its own format, and the directory made for that alone, to remove once the run holds it.  `crates/rstex/src/autofmt.rs`.
pub type OwnFormat = fn(&[u8]) -> Option<(Vec<u8>, Option<Vec<u8>>)>;

/// What `World::keep_output` saw of a file that the job then makes anew: its bytes, `None` if it was not there, or the file itself under another name.
pub enum Kept {
    Bytes(Option<Vec<u8>>),
    Aside(Vec<u8>),
}

/// The only path to the operating system.
#[derive(Default)]
pub struct World {
    /// Bytes given to the terminal so far, and how many of the next ones a second run of the job, `native_restart`, has no need to give again.
    pub term_written: u64,
    pub term_skip: u64,
    /// A command has run or the terminal was read: this run cannot be done over.
    pub done_once: bool,
    /// What each file that the job opened for writing held before, `None` if there was none, while `\\tikzcd` is armed: a second run has to find it.
    pub kept_outputs: Vec<(Vec<u8>, Kept)>,
    /// True while a checkpoint may yet be taken: only then is anything kept.
    pub recording: bool,
    pub log: Vec<Observation>,
    pub taint: Taint,
    /// What made the taint hard, for `RSTEX_CHECKPOINT_TRACE`.
    pub taint_reason: &'static str,
    /// The `log` entry of each file slot's `Read`, while recording.
    pub(crate) in_obs: Vec<usize>,
    /// The `log` entries whose answer went to TeX itself, since the last page record: such a `Read`, of a file that it reads through a slot, and what a primitive asked that makes tokens of the answer,
    /// `for_tex_since`.  What TeX makes of one is all in the image; what the rest of the program reads, a picture or a font's file, may wait in Host for a later page.
    pub(crate) slot_reads: Vec<usize>,
    /// Every file that the run opens to write is kept as it was, for a run that may follow in this process: `checkpoint/pages/rejoin.rs`.
    pub(crate) keep_all: bool,
    /// The `\\openout` streams open now, and all those of the run.
    pub(crate) open_outputs: Vec<Vec<u8>>,
    pub(crate) written: Vec<Vec<u8>>,
    /// Files the run wrote and closed, with their bytes, in order.
    pub(crate) closed_outputs: Vec<(Vec<u8>, Vec<u8>)>,
    /// Directories searched before everything else: `-output-directory`.
    pub output_directory: Option<Vec<u8>>,
    /// `SOURCE_DATE_EPOCH`, read once, or the clock when it is not set.
    start_time: Option<i64>,
    /// True if `start_time` came from `SOURCE_DATE_EPOCH`.
    source_date_epoch_set: bool,
    /// `cmdlist` of texmfmp.c: `shell_escape_commands`, under a restricted shell.
    shell_cmdlist: Option<Vec<Vec<u8>>>,
    /// `FORCE_SOURCE_DATE`'s value has been complained of: a run that looks for a checkpoint asks for the date first.
    force_warned: bool,
    /// A directory made for this run's format alone, for want of a cache directory, to be removed: `crates/rstex/src/autofmt.rs`.
    pub format_scratch: Option<Vec<u8>>,
    /// The formats of rstex's own that the driver has for names §550 packs, `None` where it has none: [`World::lookup_format`].
    pub own_formats: Vec<(Vec<u8>, Option<Vec<u8>>)>,
    /// How the driver finds one for a name it was not asked about before the run: the format, and the directory made for it alone, if it is in one.
    pub own_format: Option<OwnFormat>,
    /// `recorder_enabled` of openclose.c: `-recorder`.
    pub recorder_enabled: bool,
    /// True if the `.fls` file keeps its bytes for a snapshot, as `journal_outputs` for the others.
    pub journal_recorder: bool,
    /// `recorder_name`, `recorder_file`: the `.fls` file, begun at the first thing to record.
    recorder_name: Vec<u8>,
    recorder_file: Option<OutFile>,
    /// What a pass of `--until-stable` keeps of the files it touches.  `None` in every other run, and then a test of this on each file opened is all it costs.
    pub pass: Option<Box<PassRecord>>,
    /// The file [`World::read_part`] last read whole for a checkpoint or a pass, and what came of it.
    part_memo: Option<PartMemo>,
}

/// A file in one state, by its stat, which was older than a tick of the clock, and the hash of what it held then.
struct PartMemo {
    path: Vec<u8>,
    stat: FileStat,
    hash: u64,
}

impl World {
    pub fn new() -> World {
        World::default()
    }

    /// Marks the run, with the reason a checkpoint was refused; the taint only ever rises.
    pub fn mark_taint_because(&mut self, t: Taint, why: &'static str) {
        if t > self.taint {
            self.taint = t;
            self.taint_reason = why;
        }
    }

    // ---- kpathsea ----

    /// Finds a file through the search path; a negative answer is an observation too.
    pub fn lookup(&mut self, name: &[u8], format: i32, must_exist: bool) -> Option<Vec<u8>> {
        let _p = crate::prof_scope!("kpse lookup");
        let found = rstex_kpse::find_file(name, format, must_exist);
        if self.recording {
            self.log.push(Observation::Lookup { name: name.to_vec(), format, must_exist, found: found.clone() });
        }
        if let Some(p) = &mut self.pass {
            if found.is_none() {
                p.probes.push(name.to_vec());
            }
            if p.collecting {
                p.asked.push(Observation::Lookup { name: name.to_vec(), format, must_exist, found: found.clone() });
            }
        }
        self.print_kpse_warnings();
        found
    }

    /// `kpse_find_file` of a format, for §550's `w_open_in`.  TeX Live's formats are gzip files, which this engine cannot read, so for a name that finds one, or none, the
    /// driver may give a format of its own: the one it settled before the run, as the checkpoint's key has it, or one it finds now, as for a name typed at the `**` prompt.
    /// What kpathsea said is the observation, since a restore asks that again, and the read of the format is the other.  A format found now is in no key, so the run takes no
    /// checkpoint then.
    pub fn lookup_format(&mut self, name: &[u8]) -> Option<Vec<u8>> {
        let found = self.lookup(name, KPSE_FMT_FORMAT, true);
        let own = match self.own_formats.iter().find(|(n, _)| n == name) {
            Some((_, own)) => own.clone(),
            None => {
                let (own, scratch) = self.own_format.and_then(|f| f(name)).map_or((None, None), |(path, scratch)| (Some(path), scratch));
                if own.is_some() {
                    self.mark_taint_because(Taint::Hard, "a format found once the run had begun");
                    self.pass_stop_collecting();
                }
                if scratch.is_some() {
                    self.remove_format_scratch();
                    self.format_scratch = scratch;
                }
                self.own_formats.push((name.to_vec(), own.clone()));
                own
            }
        };
        own.or(found)
    }

    /// `kpse_find_pk`, which may run `mktexpk`.  Fonts are written after the page that needs them, and a page shipped out refuses a checkpoint, so this is not in
    /// the log, whose lookups a restore makes again: a run that gets here before `\document` is taking no checkpoint.
    pub fn find_pk(&mut self, name: &[u8], dpi: i32, discard_errors: bool) -> Option<(Vec<u8>, rstex_kpse::GlyphFile)> {
        let _p = crate::prof_scope!("kpse lookup");
        rstex_kpse::set_make_tex_discard_errors(discard_errors);
        self.pass_stop_collecting();
        let found = rstex_kpse::find_glyph(name, dpi as u32, KPSE_PK_FORMAT);
        self.mark_taint_because(Taint::Hard, "a bitmap font was looked for");
        self.print_kpse_warnings();
        found
    }

    /// What kpathsea prints at once, each message whole, with its line end (C's `WARNING` and the like); a leaf crate only keeps it.
    pub(crate) fn print_kpse_warnings(&mut self) {
        for w in rstex_kpse::take_warnings() {
            self.stderr_write(&w);
        }
    }

    /// `kpse_var_value`.  Its answer is an observation, as an environment variable's is.
    pub fn var_value(&mut self, var: &[u8]) -> Option<Vec<u8>> {
        let value = rstex_kpse::var_value(var);
        if self.recording {
            self.log.push(Observation::Env { name: var.to_vec(), value: value.clone(), cnf: true });
        }
        if let Some(p) = self.pass.as_mut().filter(|p| p.collecting) {
            p.asked.push(Observation::Env { name: var.to_vec(), value: value.clone(), cnf: true });
        }
        self.print_kpse_warnings();
        value
    }

    /// `texmf_yesno`: a boolean from `texmf.cnf` or the environment.
    pub fn yesno(&mut self, var: &[u8]) -> bool {
        matches!(self.var_value(var).as_deref().and_then(|v| v.first()), Some(b't' | b'y' | b'1'))
    }

    /// `kpse_reset_program_name`: `-progname`, else the dump name.
    pub fn set_program_name(&mut self, name: &[u8]) {
        rstex_kpse::set_program_name(name);
    }

    /// The end of `parse_options`: `-output-directory` goes into `TEXMF_OUTPUT_DIRECTORY`, for
    /// `\write18` children and the output name checks, and without the option that variable is the option.
    pub fn init_output_directory(&mut self, option: Option<&[u8]>) {
        match option {
            Some(d) => {
                rstex_kpse::set_var(b"TEXMF_OUTPUT_DIRECTORY", d);
                self.output_directory = Some(d.to_vec());
            }
            None => self.output_directory = self.env(b"TEXMF_OUTPUT_DIRECTORY"),
        }
    }

    /// `mk_shellcmdlist`: `shell_escape_commands = foo,bar,...`, with no spaces around the commas.
    pub fn set_shell_commands(&mut self, v: &[u8]) {
        let mut l: Vec<Vec<u8>> = v.split(|&c| c == b',').map(<[u8]>::to_vec).collect();
        // Nothing after the last comma is no command.
        if l.last().is_some_and(Vec::is_empty) {
            l.pop();
        }
        self.shell_cmdlist = Some(l);
    }

    /// [`shell_cmd_is_allowed`] with the list of `init_shell_escape`, which it makes at the first command:
    /// only under a restricted shell does anyone ask.
    pub fn shell_cmd_is_allowed(&mut self, cmd: &[u8]) -> (i32, Vec<u8>, Vec<u8>) {
        if self.shell_cmdlist.is_none() {
            if let Some(v) = self.var_value(b"shell_escape_commands") {
                self.set_shell_commands(&v);
            }
        }
        shell_cmd_is_allowed(cmd, self.shell_cmdlist.as_deref())
    }

    // ---- the recorder, openclose.c ----

    /// `recorder_start`.  A name with the process id at first, since the log's name is not known yet.
    fn recorder_start(&mut self) {
        let mut name = rstex_kpse::with_global(|k| k.program_name().to_vec());
        name.extend_from_slice(std::process::id().to_string().as_bytes());
        name.extend_from_slice(b".fls");
        if let Some(dir) = &self.output_directory {
            name = [&dir[..], b"/", &name].concat();
        }
        // A pass killed in these first moments would leave that behind for good, a file more for each.
        if let Some(own) = self.pass_recorder_name() {
            name = own;
        }
        let Some(mut f) = OutFile::create(&name, self.journal_recorder) else {
            // kpathsea's `FATAL_PERROR`, in `xfopen`.
            let why = std::fs::File::create(path_of(&name)).err().map_or_else(String::new, |e| platform::os_error_text(&e));
            let msg = [&rstex_kpse::invocation_name()[..], b": ", &name, b": ", why.as_bytes(), b"\n"].concat();
            self.stderr_write(&msg);
            self.exit(1)
        };
        let cwd = platform::current_dir_bytes();
        f.bytes(b"PWD ");
        f.bytes(&cwd);
        f.byte(b'\n');
        self.recorder_name = name;
        self.recorder_file = Some(f);
    }

    /// C begins the file at the first thing kpathsea reads, `texmf.cnf` in `maininit`.  So a directory it cannot be made in ends the run with nothing said before that, and no banner.  The lines come as they did: what was read is taken at the next one recorded.
    pub fn recorder_begin(&mut self) {
        if self.recorder_enabled && self.recorder_file.is_none() {
            self.recorder_start();
        }
    }

    /// `recorder_change_filename`: the name of the log with `.fls`, once it is known.  `-output-directory` is
    /// added here, since `new_name` does not have it.  In C the file exists by then, since `texmf.cnf` was
    /// recorded at the start of the run.
    pub fn recorder_change_filename(&mut self, new_name: &[u8]) {
        if self.recorder_enabled && self.recorder_file.is_none() {
            self.recorder_start();
        }
        let Some(mut old) = self.recorder_file.take() else {
            return;
        };
        let journal = old.journal.take();
        let total = old.total;
        // An open file cannot be renamed on Windows; everywhere it costs one reopening.
        drop(old);
        let new = match &self.output_directory {
            Some(dir) => [&dir[..], b"/", new_name].concat(),
            None => new_name.to_vec(),
        };
        self.pass_note_output(&new, false);
        // C goes on under the new name whatever `rename` said, which on Unix changes nothing, for the file stays open there.  On Windows it opens that name again, and `xfopen` stops the job if something holds it.
        if platform::publish(&self.recorder_name, &new).is_ok() || platform::DOSISH {
            self.recorder_name = new;
        }
        match OutFile::append(&self.recorder_name) {
            Some(mut f) => {
                f.journal = journal;
                f.total = total;
                self.recorder_file = Some(f);
            }
            None if platform::DOSISH => {
                let msg = [&rstex_kpse::invocation_name()[..], b": ", &self.recorder_name, b": Permission denied\n"].concat();
                self.stderr_write(&msg);
                self.exit(1)
            }
            None => {}
        }
    }

    /// `recorder_record_name`.  What kpathsea read since the last call comes first, since C records it as
    /// it reads, and that was before the name given here was found.
    fn recorder_record_name(&mut self, prefix: &[u8], name: &[u8]) {
        if !self.recorder_enabled {
            return;
        }
        if self.recorder_file.is_none() {
            self.recorder_start();
        }
        let read_by_kpse = rstex_kpse::take_recorded();
        if let Some(f) = &mut self.recorder_file {
            for r in &read_by_kpse {
                f.bytes(b"INPUT ");
                f.bytes(r);
                f.byte(b'\n');
            }
            f.bytes(prefix);
            f.byte(b' ');
            f.bytes(name);
            f.byte(b'\n');
            f.flush();
        }
    }

    /// `recorder_record_input`.  [`World::read`] and [`World::stat`] do this themselves.
    pub fn recorder_record_input(&mut self, name: &[u8]) {
        self.recorder_record_name(b"INPUT", name);
    }

    /// `recorder_record_output`.
    pub fn recorder_record_output(&mut self, name: &[u8]) {
        self.recorder_record_name(b"OUTPUT", name);
    }

    /// What kpathsea read since the last file recorded goes in now, where it would have gone: at the head of the next.
    pub(crate) fn recorder_flush_pending(&mut self) {
        if self.recorder_enabled && self.recorder_file.is_some() {
            let read_by_kpse = rstex_kpse::take_recorded();
            if let Some(f) = &mut self.recorder_file {
                for r in &read_by_kpse {
                    f.bytes(b"INPUT ");
                    f.bytes(r);
                    f.byte(b'\n');
                }
                f.flush();
            }
        }
    }

    /// The name of the `.fls` file and its bytes so far.
    pub(crate) fn recorder_take_journal(&mut self) -> Option<(Vec<u8>, Vec<u8>)> {
        let j = self.recorder_file.as_mut()?.journal.take()?;
        Some((self.recorder_name.clone(), j))
    }

    /// The `.fls` file keeps its bytes again, for a run that goes on recording after a restore.
    pub(crate) fn recorder_journal_on(&mut self) {
        if let (true, Some(f)) = (self.journal_recorder, &mut self.recorder_file) {
            f.journal = Some(Vec::new());
        }
    }

    /// What the `.fls` file gained since the last time.
    pub(crate) fn recorder_drain_journal(&mut self) -> Option<Vec<u8>> {
        Some(core::mem::take(self.recorder_file.as_mut()?.journal.as_mut()?))
    }

    pub(crate) fn recorder_drop_journal(&mut self) {
        if let Some(f) = &mut self.recorder_file {
            f.journal = None;
        }
    }

    /// The name of a pass's `.fls` until it has its job's, one for a job: what a pass killed before that left, the next makes again or takes away.  Only if the command line says the job's name.
    fn pass_recorder_name(&self) -> Option<Vec<u8>> {
        let job = self.pass.as_ref()?.looked_at.as_ref()?;
        let state = pass_state_path(self.output_directory.as_deref(), job);
        Some([&state[..state.len() - STATE_SUFFIX.len()], b".rstex-fls"].concat())
    }

    /// The `.fls` file again, on a restore.
    pub(crate) fn recorder_restore(&mut self, name: Vec<u8>, bytes: &[u8]) -> bool {
        if let Some(left) = self.pass_recorder_name() {
            let _ = std::fs::remove_file(path_of(&left));
        }
        let Some(mut f) = OutFile::create(&name, false) else { return false };
        f.bytes(bytes);
        f.flush();
        self.recorder_name = name;
        self.recorder_file = Some(f);
        true
    }

    /// At the end of the run, what kpathsea read after the last file recorded.
    fn recorder_finish(&mut self) {
        if self.recorder_enabled && self.recorder_file.is_some() {
            let read_by_kpse = rstex_kpse::take_recorded();
            if let Some(f) = &mut self.recorder_file {
                for r in &read_by_kpse {
                    f.bytes(b"INPUT ");
                    f.bytes(r);
                    f.byte(b'\n');
                }
            }
        }
        self.recorder_file = None;
    }

    // ---- a pass of `--until-stable` ----

    /// The job has its name, and has read no side file yet.  In a first pass with no `.aux`, that is what the document finds: see `crates/rstex/src/stable.rs`.
    #[cold]
    pub(crate) fn pass_begin(&mut self, job: &[u8]) {
        self.pass_journal_named(job);
        let name = [job, b".aux"].concat();
        let path = match &self.output_directory {
            Some(d) if !platform::is_absolute(&name) => [&d[..], b"/", &name].concat(),
            _ => name,
        };
        let Some(p) = &self.pass else { return };
        if p.number == 1 && p.seeded.is_none() && platform::file_stat(&path).is_none() {
            // A kill leaves no file that was not there.
            self.pass_keep(&path);
            if std::fs::write(path_of(&path), SEED_AUX).is_ok() {
                if let Some(p) = &mut self.pass {
                    p.seeded = Some(path);
                }
            }
        }
    }

    /// What this pass does from here on is nothing a stat can say again.
    fn pass_stop_collecting(&mut self) {
        if let Some(p) = &mut self.pass {
            p.collecting = false;
            p.asked = Vec::new();
        }
    }

    /// The job has its name, so the journal has one.  If the driver could not tell the name from the command line, what a killed pass began to write is only put back now.  In a run from a checkpoint that was a run that may have read those files by then, and it
    /// goes cold when what it read does not hold.
    #[cold]
    pub(crate) fn pass_journal_named(&mut self, job: &[u8]) {
        let path = pass_state_path(self.output_directory.as_deref(), job);
        let Some(p) = &mut self.pass else { return };
        if p.state_path.is_some() {
            return;
        }
        if p.looked_at.as_deref() != Some(job) {
            pass_recover(&path);
        }
        p.state_path = Some(path);
    }

    /// `path` is about to be written by a stream of this pass, and what it holds goes.  So a killed pass, which leaves part of it, can be undone by the next run: what it holds goes to the journal first.  What the pass writes has the name that pdfTeX gives it from start to end, and the same inode,
    /// so a pass reads what the oracle would at every moment, a `\\write` followed by `\\input`, a program of `\\write18` and the `.fls` among it, and a link is written through.  At its end the pass empties the journal, and what it wrote is the file.  What cannot be kept is left to what a kill leaves of it: a device, a file
    /// over [`JOURNAL_MAX_FILE`], a directory where the journal cannot be made, and a file that does not lie below the state file's directory or that [`journal_name_ok`] does not take.
    pub(crate) fn pass_keep(&mut self, path: &[u8]) {
        let Some(p) = &mut self.pass else { return };
        let n = p.slot(path);
        let f = &mut p.list[n].1;
        if core::mem::replace(&mut f.kept, true) {
            return;
        }
        let known = f.before_bytes.clone();
        // Its name below the state file's directory, or nothing to be done: such a file is the document's own affair.
        let Some(state) = &p.state_path else { return };
        let dir = &state[..state.iter().rposition(|&c| c == b'/').map_or(0, |k| k + 1)];
        let Some(name) = path.strip_prefix(dir).filter(|n| journal_name_ok(n)) else { return };
        let stat = platform::file_stat(path);
        let old = match (&stat, known) {
            (None, _) => None,
            (Some(s), _) if !s.regular || s.size > JOURNAL_MAX_FILE => return,
            (_, Some(bytes)) => Some(bytes),
            (_, None) => match std::fs::read(path_of(path)) {
                Ok(bytes) => Some(bytes),
                Err(_) => return,
            },
        };
        let mut entry = Vec::with_capacity(name.len() + old.as_ref().map_or(0, Vec::len) + 64);
        if p.journal.is_none() {
            let Ok(j) = std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(path_of(state)) else { return };
            p.journal = Some(j);
            entry.extend_from_slice(JOURNAL_HEAD);
        }
        entry.extend_from_slice(format!("{}{} {}\n", if old.is_some() { 'K' } else { 'N' }, name.len(), old.as_ref().map_or(0, Vec::len)).as_bytes());
        entry.extend_from_slice(name);
        entry.extend_from_slice(old.as_deref().unwrap_or(b""));
        entry.push(b'\n');
        let len = entry.len() as u64;
        entry.extend_from_slice(JOURNAL_END);
        // Over the end mark of the last.  If this one is not whole, there is nothing to be done for this file, and the ones before it still count.
        if let Some(mut j) = p.journal.as_ref() {
            use std::io::Seek;
            if p.journal_len == 0 || j.seek(std::io::SeekFrom::Start(p.journal_len)).is_ok() {
                let _ = j.write_all(&entry);
            }
        }
        p.journal_len += len;
    }

    /// The PDF file is made for the job, as `b_open_out` makes it, or the job sees that it cannot be.  What it leaves is empty, and the bytes come at the end: `PdfOut::finish`.  In a pass of `--until-stable` the file stays as the last run left it until then, so that a killed pass
    /// leaves a whole PDF, for a viewer and for the output cache of the next run.  What it holds until then is held for nobody: `pass_uncover_pdf` sees to anything that could look.
    pub(crate) fn pdf_made(&mut self, path: &[u8]) -> bool {
        let Some(p) = &mut self.pass else {
            return OutFile::create(path, false).is_some();
        };
        let Ok(f) = std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(path_of(path)) else {
            return false;
        };
        let inode = platform::file_stat(path).map_or(0, |s| s.inode);
        drop(f);
        p.held_pdf = Some((pass_path(path).to_vec(), inode));
        true
    }

    /// Whatever could see what the file holds comes next, and it has to see what a plain run has there.  One more thing that a kill then finds empty, for a document that asks that of its own PDF.
    #[cold]
    fn pass_uncover_pdf(&mut self) {
        if let Some((path, _)) = self.pass.as_mut().and_then(|p| p.held_pdf.take()) {
            let _ = std::fs::File::create(path_of(&path));
        }
    }

    /// The file now holds what the job made, or has gone with it.
    pub(crate) fn pass_pdf_settled(&mut self) {
        if let Some(p) = &mut self.pass {
            p.held_pdf = None;
        }
    }

    /// A file is about to be read, or asked for its stat alone.  What is in a tree does not change because a document compiles, and a format is no side file.  The stat comes first, as for a checkpoint.
    #[inline]
    fn pass_note_read(&mut self, path: &[u8]) {
        if self.pass.is_some() {
            self.pass_note_read_now(path);
        }
    }

    fn pass_note_read_now(&mut self, path: &[u8]) {
        if self.pass.as_ref().is_some_and(|p| p.held_pdf.as_ref().is_some_and(|h| h.0 == pass_path(path))) {
            self.pass_uncover_pdf();
        }
        if platform::is_absolute(path) && rstex_kpse::with_global(|k| k.in_database_tree(path)) {
            return;
        }
        let Some(p) = &mut self.pass else { return };
        if p.file(path).is_some_and(|f| f.read.is_some() || f.written || f.main_output || f.written_alias) {
            return;
        }
        if let Some(st) = platform::file_stat(path).filter(|s| s.regular) {
            let the_pdf = p.held_pdf.as_ref().is_some_and(|h| h.1 != 0 && h.1 == st.inode);
            // A whole path, a `..`, a link: the name is not the one the pass writes by, and the file is.
            let alias = !the_pdf && p.list.iter().any(|(q, f)| f.written && !f.main_output && platform::same_file(q, path));
            let n = p.slot(path);
            let f = &mut p.list[n].1;
            if the_pdf {
                f.main_output = true;
                self.pass_uncover_pdf();
            } else if alias {
                f.written_alias = true;
            } else {
                f.read = Some(st);
            }
        }
    }

    /// What the read of a file gave, which is at hand: a hash of a text file is a few microseconds, and most of what a document reads lies in a tree.
    fn pass_note_content(&mut self, path: &[u8], data: &[u8]) {
        let Some(p) = &mut self.pass else { return };
        let Some(&n) = p.index.get(pass_path(path)) else { return };
        let f = &mut p.list[n].1;
        if f.read.is_some() && !f.written && f.before.is_none() {
            f.before = Some(crate::checkpoint::xxh64(data, 0));
            f.cut_short = !matches!(data.last(), None | Some(b'\n' | b'\r'));
            if path.ends_with(b".aux") {
                f.before_bytes = Some(data.to_vec());
            }
        }
    }

    /// The run is about to write this file, which ends what it held.  What a pass still needs of that it takes now: `crates/rstex/src/stable.rs` wants what a bibliography or index program
    /// would have read, and of a file known only by its stat so far the next pass has to be told apart.
    #[inline]
    pub(crate) fn pass_note_output(&mut self, path: &[u8], main_output: bool) {
        if self.pass.is_some() {
            self.pass_note_output_now(path, main_output);
        }
    }

    fn pass_note_output_now(&mut self, path: &[u8], main_output: bool) {
        let Some(p) = &mut self.pass else { return };
        let n = p.slot(path);
        let f = &mut p.list[n].1;
        f.main_output |= main_output;
        if f.written {
            return;
        }
        f.written = true;
        let aux = path.ends_with(b".aux");
        if f.before.is_none() && (f.read.is_some() || aux || path.ends_with(b".bcf") || path.ends_with(b".idx")) {
            if let Ok(old) = std::fs::read(path_of(path)) {
                f.before = Some(crate::checkpoint::xxh64(&old, 0));
                if aux {
                    f.before_bytes = Some(old);
                }
            }
        }
    }

    /// What a checkpoint's restore stands for: the run has read and looked for what its log says, in that order, and it has written what it left closed and what it left open.
    /// Each comes before its file is made again, which is when what it held goes.  A page record's restore stands for the same, with what its log says since the preamble.
    pub(crate) fn pass_note_restored<'a>(&mut self, log: impl Iterator<Item = &'a Observation> + Clone, open: &[&[u8]], pdf: Option<&[u8]>) {
        let mut digest = 0;
        for o in log.clone() {
            match o {
                Observation::Read { path, stat: Some(_), kind: ReadKind::Project, .. } => {
                    self.pass_note_read_now(path);
                    // What it read has just been validated, so the file says the same.  What is kept of a `.aux`, and a file only part read, take a read.
                    if let Ok(data) = std::fs::read(path_of(path)) {
                        self.pass_note_content(path, &data);
                    }
                    // What was found has just been hashed once, and for a file read twice a word is all this takes.
                    let before = self.pass.as_ref().and_then(|p| p.file(path)).and_then(|f| f.before).unwrap_or(0);
                    digest = pass_digest_step(digest, path, before);
                }
                Observation::Lookup { name, found: None, .. } => {
                    if let Some(p) = &mut self.pass {
                        p.probes.push(name.clone());
                    }
                }
                Observation::Output { path } => self.pass_note_output_now(path, false),
                _ => {}
            }
        }
        for path in open {
            self.pass_note_output_now(path, false);
        }
        if let Some(path) = pdf {
            self.pass_note_output_now(path, true);
        }
        // All that the last pass read before this point is what it was, so this may be a save that changed nothing, and then all of it goes in the record.  A clone, on such a save alone: most saves change the main file.
        if let Some(p) = &mut self.pass {
            p.preamble_digest = digest;
            p.collecting = p.may_collect && p.seen.is_some_and(|s| s.1 == digest) && platform::env_var(b"RSTEX_NO_SHORTCUT").is_none();
            if p.collecting {
                p.asked.extend(log.cloned());
            }
        }
    }

    /// The end of a pass, its files all closed: what the next would read differently, which goes into `changed`.
    fn pass_settle(&mut self) {
        self.pass_uncover_pdf();
        let Some(p) = &mut self.pass else { return };
        p.no_history = p.seeded.is_some();
        if let Some(seed) = p.seeded.take() {
            if !p.file(&seed).is_some_and(|f| f.written) {
                let _ = std::fs::remove_file(path_of(&seed));
            }
        }
        let mut changed = Vec::new();
        // The PDF as it is now, which a name read before it was made may turn out to be.
        let main: Vec<&[u8]> = p.list.iter().filter(|(_, f)| f.main_output && f.written).map(|(q, _)| &q[..]).collect();
        for (path, f) in &p.list {
            if f.main_output {
                continue;
            }
            let differs = match (&f.read, f.written) {
                (None, _) => false,
                // A file that is gone is not a source any more, as for latexmk: something made it for the run, and took it away.
                (Some(_), true) => std::fs::read(path_of(path)).is_ok_and(|now| Some(crate::checkpoint::xxh64(&now, 0)) != f.before),
                // Something else has been at it, a save during the pass or a program it started.  With the same content that is nothing.
                (Some(st), false) => {
                    platform::file_stat(path).is_some_and(|now| now != *st)
                        && (f.before.is_none() || std::fs::read(path_of(path)).is_ok_and(|now| Some(crate::checkpoint::xxh64(&now, 0)) != f.before))
                        && !main.iter().any(|m| platform::same_file(m, path))
                }
            };
            if differs {
                changed.push(path.clone());
            }
        }
        // What was looked for and not found, and the run then made: `\input x` finds `x.tex` too.
        let mut made: Vec<Vec<u8>> = Vec::new();
        for name in &p.probes {
            let base = match &self.output_directory {
                Some(d) if !platform::is_absolute(name) => [&d[..], b"/", name].concat(),
                _ => name.clone(),
            };
            for path in [base.clone(), [&base[..], b".tex"].concat()] {
                let key = pass_path(&path);
                if p.file(key).is_some_and(|f| f.written && !f.main_output) && !changed.iter().any(|c| c == key) && !made.iter().any(|c| c == key) && platform::file_stat(key).is_some() {
                    made.push(key.to_vec());
                }
            }
        }
        p.repaired = p.list.iter().any(|(path, f)| f.cut_short && f.written && changed.iter().any(|c| c == path));
        p.changed = changed;
        p.made = made;
    }

    // ---- files ----

    /// `remove(path)`: `remove_pdffile`, on a fatal error.
    pub fn remove_file(&mut self, path: &[u8]) -> bool {
        std::fs::remove_file(path_of(path)).is_ok()
    }

    /// C's `remove`: a directory goes too, if it is empty.  Most often there is nothing there, which the first call says.
    pub fn remove_path(&mut self, path: &[u8]) -> std::io::Result<()> {
        let p = path_of(path);
        match std::fs::remove_file(&p) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound && std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_dir()) => std::fs::remove_dir(&p),
            r => r,
        }
    }

    /// `remove`, and whether it failed with `EACCES`, which SyncTeX reports.
    pub fn remove_path_denied(&mut self, path: &[u8]) -> bool {
        self.remove_path(path).is_err_and(|e| platform::is_access_denied(&e))
    }

    /// `rename`.
    pub fn rename_file(&mut self, from: &[u8], to: &[u8]) -> bool {
        std::fs::rename(path_of(from), path_of(to)).is_ok()
    }

    /// A whole file, published by rename as the PDF is: a viewer may have it open.
    pub fn write_and_publish(&mut self, path: &[u8], bytes: &[u8]) -> bool {
        let tmp = [path, b".rstex-tmp"].concat();
        std::fs::write(path_of(&tmp), bytes).is_ok() && platform::publish(&tmp, path).is_ok()
    }

    /// What the log has gained since it had `asked` entries was asked by a primitive that makes tokens of the answer and keeps nothing else of it, `\\pdffilesize`, `\\pdffilemoddate`, `\\pdfmdfivesum`, `\\pdffiledump`,
    /// the look for the file among it: `slot_reads`.
    pub fn for_tex_since(&mut self, asked: usize) {
        if self.recording {
            self.slot_reads.extend(asked..self.log.len());
        }
    }

    /// Reads a whole file into memory, and records it for the `.fls` file.
    pub fn read(&mut self, path: &[u8]) -> Option<Vec<u8>> {
        let data = self.read_unrecorded(path);
        if data.is_some() {
            self.recorder_record_input(path);
        }
        data
    }

    /// `open_input` records the name as it shows it, without a `./` the user did not write.
    pub(crate) fn read_unrecorded(&mut self, path: &[u8]) -> Option<Vec<u8>> {
        match self.open_noted(path, false)? {
            Opened::Whole(data) => Some(data),
            Opened::Stream(_) => None,
        }
    }

    /// A file opened and read, with what a pass and a checkpoint keep of that: what is not a regular file a [`Opened::Stream`] if `stream`.
    fn open_noted(&mut self, path: &[u8], stream: bool) -> Option<Opened> {
        let _p = crate::prof_scope!("file read");
        self.pass_note_read(path);
        // The stat first: if the file changes in between, it is the stat that is old, and a later run sees a difference.
        let collecting = self.pass.as_ref().is_some_and(|p| p.collecting);
        let stat = if self.recording || collecting { platform::file_stat(path) } else { None };
        let opened = open_file(path, stream);
        // Of a stream nothing is read yet, and what it gives cannot be asked again: a hard taint.
        let data = match &opened {
            Some(Opened::Whole(d)) => Some(&d[..]),
            Some(Opened::Stream(_)) => Some(&[][..]),
            None => None,
        };
        self.note_read(path, stat, data, false);
        opened
    }

    /// What a pass and a checkpoint keep of a read, once it is done: what it gave, `None` if it failed, and the stat from before it.
    fn note_read(&mut self, path: &[u8], stat: Option<FileStat>, data: Option<&[u8]>, is_format: bool) {
        if !is_format {
            if let Some(d) = data {
                self.pass_note_content(path, d);
            }
        }
        if self.pass.as_ref().is_some_and(|p| p.collecting) {
            let hash = data.map_or(0, |d| crate::checkpoint::xxh64(d, 0));
            if let Some(p) = &mut self.pass {
                p.asked.push(Observation::Read { path: path.to_vec(), stat: stat.clone().filter(|_| data.is_some()), hash, prefix: None, kind: ReadKind::Project });
            }
        }
        if self.recording {
            self.checkpoint_note_read(path, stat, data, is_format);
        }
    }

    /// `\\pdffiledump` of texmfmp.c: `fopen`, `fseek` to `offset` and `fread` of `len` bytes, and no more of the file, which a document may dump in
    /// parts of 32 KiB, as media9 does by `pdfbase`, or which may never end, as `/dev/zero`.  Recorded for the `.fls` file; `None` if it does not open.
    /// For a pass and a checkpoint it is a read of the whole file like any other, and a regular file is read whole for them once in each state:
    /// what that gave goes with each part after it, while it is the last file so read and its stat says the same.
    pub fn read_part(&mut self, path: &[u8], offset: i64, len: usize) -> Option<Vec<u8>> {
        let part = self.read_part_unrecorded(path, offset, len)?;
        self.recorder_record_input(path);
        Some(part)
    }

    /// `find_input_file`'s look in `-output-directory`, `access` of a name that is no directory: for a pass and a checkpoint a read, and nothing
    /// for the `.fls` file.
    pub fn can_read(&mut self, path: &[u8]) -> bool {
        self.read_part_unrecorded(path, 0, 0).is_some()
    }

    fn read_part_unrecorded(&mut self, path: &[u8], offset: i64, len: usize) -> Option<Vec<u8>> {
        let noted = self.recording || self.pass.is_some();
        let stat = if noted { platform::file_stat(path) } else { None };
        let again = match (&stat, &self.part_memo) {
            (Some(s), Some(m)) if m.path == path && m.stat == *s => Some(m.hash),
            _ => None,
        };
        // A regular file not yet read in this state is read whole, as any read.  So is one that does not open, a directory, which a read refuses, among them.
        let whole = noted && again.is_none() && stat.as_ref().is_none_or(|s| s.regular);
        // A file with no metadata is no directory: `nul` on Windows, as in open_file.
        let file = if whole { None } else { std::fs::File::open(path_of(path)).ok().filter(|f| f.metadata().map_or(true, |m| !m.is_dir())) };
        let Some(mut file) = file else {
            if !noted {
                return None;
            }
            let data = self.read_unrecorded(path)?;
            // A stamp younger than a tick may stay the same through the next change, and without the change time a stat says nothing of the bytes.
            if let Some(s) = stat.filter(|s| s.regular && platform::STAT_SEES_CONTENT && crate::checkpoint::stamp_is_settled(s)) {
                self.part_memo = Some(PartMemo { path: path.to_vec(), stat: s, hash: crate::checkpoint::xxh64(&data, 0) });
            }
            let from = usize::try_from(offset).map_or(data.len(), |o| o.min(data.len()));
            return Some(data[from..from + len.min(data.len() - from)].to_vec());
        };
        let _p = crate::prof_scope!("file read");
        if noted {
            self.pass_note_read(path);
        }
        let mut part = Vec::new();
        // A seek that fails, as on a FIFO, reads nothing, and C's `fread` gives what there is, up to an error.
        if u64::try_from(offset).is_ok_and(|o| std::io::Seek::seek(&mut file, std::io::SeekFrom::Start(o)).is_ok()) {
            let _ = file.take(len as u64).read_to_end(&mut part);
        }
        match again {
            Some(hash) => {
                if self.pass.as_ref().is_some_and(|p| p.collecting) {
                    if let Some(p) = &mut self.pass {
                        p.asked.push(Observation::Read { path: path.to_vec(), stat: stat.clone(), hash, prefix: None, kind: ReadKind::Project });
                    }
                }
                if self.recording {
                    self.checkpoint_note_read_hash(path, stat, Some(hash), false);
                }
            }
            // What is not a regular file cannot be read again for the same answer: a hard taint.
            None if noted => self.note_read(path, stat, Some(&part), false),
            None => {}
        }
        Some(part)
    }

    /// A file whose contents are in hand some other way counts as read, for the `.fls` file and a checkpoint.  Reading it for that is what having it in hand saves, 5 MB of `pdftex.map` and a third of a restored hello's instructions in the sum alone: so
    /// a file of a tree goes by its stat alone where that sees every change, as a format does, and only something else by its content.
    pub fn record_read(&mut self, path: &[u8]) {
        self.pass_note_read(path);
        if self.pass.as_ref().is_some_and(|p| p.collecting) {
            let stat = platform::file_stat(path);
            if let Some(p) = &mut self.pass {
                p.asked.push(Observation::Read { path: path.to_vec(), stat, hash: 0, prefix: None, kind: ReadKind::Format });
            }
        }
        if self.recording {
            let stat = platform::file_stat(path);
            if platform::STAT_SEES_CONTENT && Self::checkpoint_stat_is_settled(path, &stat) {
                self.log.push(Observation::Read { path: path.to_vec(), stat, hash: 0, prefix: None, kind: ReadKind::Format });
            } else {
                let data = read_whole(path);
                self.checkpoint_note_read(path, stat, data.as_deref(), false);
            }
        }
        self.recorder_record_input(path);
    }

    /// The contents of a file for a thread that works ahead of the engine's, which has no world: they count as nothing read, and what is made of them is used
    /// only once the engine has read the file itself, in its turn, and found these bytes: `pdffont::T1Ahead`.
    pub fn read_ahead(path: &[u8]) -> Option<Vec<u8>> {
        std::fs::read(path_of(path)).ok()
    }

    /// The contents of a file that has already counted as read.
    pub fn read_quietly(&mut self, path: &[u8]) -> Option<Vec<u8>> {
        read_whole(path)
    }

    /// What `open_in` puts in the file table for `path`: a format is opened, for `image.rs` to take what it wants, a regular file is read whole,
    /// and what is not one, a device or a FIFO, is read as `input_ln` asks for it.
    fn open_slot(&mut self, path: &[u8], format: i32) -> Option<Slot> {
        if format == KPSE_FMT_FORMAT {
            return self.open_fmt(path).map(Slot::Fmt);
        }
        let (data, more) = match self.open_noted(path, true)? {
            Opened::Whole(data) => (data, None),
            Opened::Stream(f) => (Vec::new(), Some(f)),
        };
        Some(Slot::In(InFile { path: path.to_vec(), data, pos: 0, more }))
    }

    /// As `read_unrecorded`, for a format, with what it observes: a checkpoint takes a format by its stat, and needs none of its bytes.  A directory opens on Unix, but
    /// reads as nothing.
    fn open_fmt(&mut self, path: &[u8]) -> Option<FmtIn> {
        let _p = crate::prof_scope!("file read");
        let stat = if self.recording { platform::file_stat(path) } else { None };
        let file = std::fs::File::open(path_of(path)).ok();
        let md = file.as_ref().and_then(|f| f.metadata().ok()).filter(|m| !m.is_dir());
        if self.pass.as_ref().is_some_and(|p| p.collecting) {
            let stat = platform::file_stat(path);
            if let Some(p) = &mut self.pass {
                p.asked.push(Observation::Read { path: path.to_vec(), stat, hash: 0, prefix: None, kind: ReadKind::Format });
            }
        }
        // The run holds the file now, and on Unix goes on holding what it maps.  Windows has to wait for the end.  Not a look in `-output-directory` that found nothing, which
        // comes before the search.
        if !platform::DOSISH && md.is_some() {
            self.remove_format_scratch();
        }
        if self.recording {
            self.checkpoint_note_read(path, stat, md.is_some().then_some(&[][..]), true);
        }
        Some(FmtIn { size: md?.len(), file: file? })
    }

    /// `\pdffilemoddate` and the like, which texmfmp.c records too.
    pub fn stat(&mut self, path: &[u8]) -> Option<FileStat> {
        self.stat_kind(path, false)
    }

    /// `\pdffilesize`: of a file the run wrote, the answer is the run's own too.
    pub fn stat_size(&mut self, path: &[u8]) -> Option<FileStat> {
        self.stat_kind(path, true)
    }

    fn stat_kind(&mut self, path: &[u8], size_only: bool) -> Option<FileStat> {
        self.pass_note_read(path);
        let st = platform::file_stat(path);
        if let Some(p) = self.pass.as_mut().filter(|p| p.collecting) {
            p.asked.push(Observation::Stat { path: path.to_vec(), stat: st.clone(), size_only });
        }
        if self.recording {
            if !size_only && self.checkpoint_is_written(path) {
                self.mark_taint_because(Taint::Hard, "the modification date of a file the run wrote");
            }
            self.log.push(Observation::Stat { path: path.to_vec(), stat: st.clone(), size_only });
        }
        if st.is_some() {
            self.recorder_record_input(path);
        }
        st
    }

    /// The time now, as seconds since the epoch and microseconds.
    pub fn clock(&mut self) -> (i64, i32) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| (d.as_secs() as i64, d.subsec_micros() as i32))
            .unwrap_or((0, 0));
        now
    }

    /// An environment variable.
    pub fn env(&mut self, name: &[u8]) -> Option<Vec<u8>> {
        let v = platform::env_var(name);
        // The clock's own variables are not observations: a restore refreshes what comes from them, and the key has the rest.
        if self.recording && name != b"SOURCE_DATE_EPOCH" && name != b"FORCE_SOURCE_DATE" {
            self.log.push(Observation::Env { name: name.to_vec(), value: v.clone(), cnf: false });
        }
        if let Some(p) = self.pass.as_mut().filter(|p| p.collecting) {
            if name != b"SOURCE_DATE_EPOCH" && name != b"FORCE_SOURCE_DATE" {
                p.asked.push(Observation::Env { name: name.to_vec(), value: v.clone(), cnf: false });
            }
        }
        v
    }

    /// `\write18`: runs a command through the shell.  A hard taint.  The child gets what C has put in
    /// the environment: `SELFAUTO*`, `progname`, `engine`, `TEXMF_OUTPUT_DIRECTORY`.
    pub fn shell(&mut self, command: &[u8]) -> i32 {
        self.pass_uncover_pdf();
        self.pass_stop_collecting();
        self.done_once = true;
        self.mark_taint_because(Taint::Hard, "\\write18");
        platform::shell(command, &rstex_kpse::child_env())
    }

    /// `popen(command, "r")`, read to its end.  A hard taint.
    pub fn popen_read(&mut self, command: &[u8]) -> Option<Vec<u8>> {
        self.pass_uncover_pdf();
        self.pass_stop_collecting();
        self.done_once = true;
        self.mark_taint_because(Taint::Hard, "pipe input");
        platform::popen_read(command, &rstex_kpse::child_env())
    }

    /// `popen(command, "w")`.  A hard taint.
    fn popen_write(&mut self, command: &[u8]) -> Option<std::process::Child> {
        self.pass_uncover_pdf();
        self.pass_stop_collecting();
        self.done_once = true;
        self.mark_taint_because(Taint::Hard, "pipe output");
        platform::popen_write(command, &rstex_kpse::child_env())
    }

    /// A line from the terminal, without its terminator; `None` at end of file.  A hard taint.  Like
    /// `input_line`, it stops at LF, CR or CRLF, and what follows stays for the next line.
    pub fn terminal_read_line(&mut self) -> Option<Vec<u8>> {
        self.pass_stop_collecting();
        self.done_once = true;
        self.mark_taint_because(Taint::Hard, "a read from the terminal");
        let mut line = Vec::new();
        let stdin = std::io::stdin();
        let mut lock = stdin.lock();
        let mut b = [0u8; 1];
        loop {
            match lock.read(&mut b) {
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Ok(0) | Err(_) => {
                    if line.is_empty() {
                        return None;
                    }
                    return Some(line);
                }
                Ok(_) => {
                    if b[0] == b'\n' {
                        return Some(line);
                    }
                    if b[0] == b'\r' {
                        if lock.fill_buf().is_ok_and(|rest| rest.first() == Some(&b'\n')) {
                            lock.consume(1);
                        }
                        return Some(line);
                    }
                    line.push(b[0]);
                }
            }
        }
    }

    /// Writes to the terminal.  Output to the terminal is not an observation.
    pub fn terminal_write(&mut self, bytes: &[u8]) {
        let skip = self.term_skip.min(bytes.len() as u64);
        self.term_skip -= skip;
        self.term_written += bytes.len() as u64;
        platform::write_stdout(&bytes[skip as usize..]);
    }

    /// `path` is about to be opened for writing.
    pub(crate) fn keep_output(&mut self, path: &[u8]) {
        crate::checkpoint::told_own(path);
        if !self.kept_outputs.iter().any(|k| k.0 == path) {
            let old = std::fs::read(path_of(path)).ok();
            self.kept_outputs.push((path.to_vec(), Kept::Bytes(old)));
        }
    }

    /// `keep_output` for a file that is about to be made anew and is large, the PDF: it is put aside under the name `aside`, on the same file system if that can be, and comes back by
    /// its name, with nothing of it read or written.  Where it cannot be moved it is read.
    pub(crate) fn keep_output_aside(&mut self, path: &[u8], aside: &[u8]) {
        crate::checkpoint::told_own(path);
        if self.kept_outputs.iter().any(|k| k.0 == path) {
            return;
        }
        if std::fs::rename(path_of(path), path_of(aside)).is_ok() {
            self.kept_outputs.push((path.to_vec(), Kept::Aside(aside.to_vec())));
        } else {
            self.keep_output(path);
        }
    }

    /// Every file that `keep_output` saw as it was.
    pub(crate) fn restore_kept_outputs(&mut self) {
        // The last first: the same file by another spelling then ends as it was first seen.
        for (path, old) in core::mem::take(&mut self.kept_outputs).into_iter().rev() {
            let _ = match old {
                Kept::Bytes(Some(bytes)) => std::fs::write(path_of(&path), bytes),
                Kept::Bytes(None) => std::fs::remove_file(path_of(&path)),
                Kept::Aside(aside) => std::fs::rename(path_of(&aside), path_of(&path)),
            };
        }
    }

    /// Writes to standard error: what C says with `fprintf(stderr, ...)`, and kpathsea's messages.
    pub fn stderr_write(&mut self, bytes: &[u8]) {
        // There is no journal of it, and a restored run would say nothing.
        self.mark_taint_because(Taint::Hard, "a message on stderr");
        platform::write_stderr(bytes);
    }

    fn remove_format_scratch(&mut self) {
        if let Some(d) = self.format_scratch.take() {
            let _ = std::fs::remove_dir_all(path_of(&d));
        }
    }

    /// Ends the process.  In this crate's unit tests, which share one, it panics, so that a test can see the run stop.
    pub fn exit(&mut self, code: i32) -> ! {
        self.remove_format_scratch();
        #[cfg(test)]
        panic!("exit({code})");
        #[cfg(not(test))]
        {
            // What the lookups learned of the trees on the disk is for the next run too.
            rstex_kpse::keep_dirs();
            crate::prof_finish!();
            std::process::exit(code)
        }
    }

    /// `start_time` of texmfmp.c, set once from `SOURCE_DATE_EPOCH` or the clock.
    fn start_time(&mut self) -> i64 {
        if let Some(t) = self.start_time {
            return t;
        }
        let t = match self.env(b"SOURCE_DATE_EPOCH") {
            Some(v) => match strtoull_i64(&v) {
                Some(t) => {
                    self.source_date_epoch_set = true;
                    t
                }
                None => {
                    let msg = [
                        &rstex_kpse::invocation_name()[..],
                        b": fatal: invalid epoch-seconds-timezone value for environment variable $SOURCE_DATE_EPOCH: ",
                        &v,
                        b".\n",
                    ]
                    .concat();
                    self.stderr_write(&msg);
                    self.exit(1)
                }
            },
            None => self.clock().0,
        };
        self.start_time = Some(t);
        t
    }

    /// texmfmp.c `init_start_time`, for ext.rs's `init_start_time` (utils.c `initstarttime`): the start time,
    /// and whether `SOURCE_DATE_EPOCH` gave it, which is what makes `makepdftime` use UTC.
    pub fn init_start_time(&mut self) -> (i64, bool) {
        let t = self.start_time();
        (t, self.source_date_epoch_set)
    }

    /// texmfmp.c `get_date_and_time`: `(minutes, day, month, year)`, honouring `FORCE_SOURCE_DATE`.
    pub fn date_and_time(&mut self) -> (i32, i32, i32, i32) {
        let force = self.env(b"FORCE_SOURCE_DATE");
        let tm = if force.as_deref() == Some(b"1") {
            let t = self.start_time();
            platform::broken_time(t, true)
        } else {
            let (t, _) = self.clock();
            // Whether the variable was not set, the usual case, or invalid: the current time.
            if let Some(v) = force.filter(|v| !v.is_empty() && v != b"0" && !self.force_warned) {
                self.force_warned = true;
                let msg = [
                    &b"warning: invalid value (expected 0 or 1) for environment variable $FORCE_SOURCE_DATE: "[..],
                    &v,
                    b".\n",
                ]
                .concat();
                self.stderr_write(&msg);
            }
            platform::broken_time(t, false)
        };
        (tm.hour * 60 + tm.minute, tm.day, tm.month, tm.year)
    }
}

/// `strtoull(s, &endptr, 10)`, as `init_start_time` tests it: `None` if something follows the number or
/// it is out of range.  An empty string is 0 and a negative number wraps, as in C.
fn strtoull_i64(s: &[u8]) -> Option<i64> {
    let mut p = 0;
    while s.get(p).is_some_and(|c| matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')) {
        p += 1;
    }
    let neg = s.get(p) == Some(&b'-');
    if neg || s.get(p) == Some(&b'+') {
        p += 1;
    }
    let digits = s.get(p).is_some_and(u8::is_ascii_digit);
    if !digits {
        // No conversion: endptr is the start of the string.
        return if s.is_empty() { Some(0) } else { None };
    }
    let mut n: u64 = 0;
    while let Some(c) = s.get(p).filter(|c| c.is_ascii_digit()) {
        n = n.checked_mul(10)?.checked_add((c - b'0') as u64)?;
        p += 1;
    }
    if p != s.len() {
        return None;
    }
    Some(if neg { n.wrapping_neg() as i64 } else { n as i64 })
}

/// `Isspace` of texmfmp.c.
fn shell_isspace(c: u8) -> bool {
    c == b' ' || c == b'\t'
}

/// `shell_cmd_is_allowed` of texmfmp.c: `(allow, safecmd, cmdname)`.  `allow` is -1 for an invalid quotation
/// of an argument, 0 if the command is not allowed, and 2 if it is allowed under a restricted shell.  `safecmd` has
/// each argument quoted, so that no embedded command runs; `cmdname` is the first word, checked against `cmdlist`.
pub fn shell_cmd_is_allowed(cmd: &[u8], cmdlist: Option<&[Vec<u8>]>) -> (i32, Vec<u8>, Vec<u8>) {
    let quote = platform::SHELL_QUOTE;
    let at = |i: usize| cmd.get(i).copied().unwrap_or(0);
    let mut s = 0;
    while shell_isspace(at(s)) {
        s += 1;
    }
    let start = s;
    while !shell_isspace(at(s)) && at(s) != 0 {
        s += 1;
    }
    let cmdname = cmd[start..s].to_vec();
    if !cmdlist.is_some_and(|l| l.iter().any(|c| c == &cmdname)) {
        return (0, Vec::new(), cmdname);
    }
    let mut d = cmdname.clone();
    // pre: the previous character is a white space.
    let mut pre = true;
    while at(s) != 0 {
        // Quotation given by a user: " should always be used, and ' is an error at once.
        if at(s) == b'\'' {
            return (-1, d, cmdname);
        }
        if at(s) == b'"' {
            // All arguments are quoted, so a closing quote is needed if the previous character is not a
            // white space: --format="other text files" becomes '--format=''other text files', and
            // "--format"="other text files" on Windows.
            if !pre {
                if platform::DOSISH && at(s - 1) == b'=' {
                    let n = d.len();
                    d[n - 1] = quote;
                    d.push(b'=');
                } else {
                    d.push(quote);
                }
            }
            pre = false;
            d.push(quote);
            s += 1;
            while at(s) != b'"' {
                // An illegal ', or the closing quotation mark is missing.
                if at(s) == b'\'' || at(s) == 0 {
                    return (-1, d, cmdname);
                }
                d.push(at(s));
                s += 1;
            }
            // The closing quotation mark is written afterwards.
            s += 1;
            // What follows it must be a white space or the end.
            if !shell_isspace(at(s)) && at(s) != 0 {
                return (-1, d, cmdname);
            }
        } else if pre && !shell_isspace(at(s)) {
            // The beginning of a usual argument.
            pre = false;
            d.push(quote);
            d.push(at(s));
            s += 1;
        } else if !pre && shell_isspace(at(s)) {
            // The end of a usual argument.
            pre = true;
            d.push(quote);
            d.push(at(s));
            s += 1;
        } else {
            d.push(at(s));
            s += 1;
        }
    }
    if !pre {
        d.push(quote);
    }
    (2, d, cmdname)
}

// ---------------------------------------------------------------------------
// Files.
// ---------------------------------------------------------------------------

/// The most of what is not a regular file, a device or a FIFO, that a read of a whole file takes: `/dev/zero` never ends, and would fill memory.  Every buffer
/// pdfTeX reads such a file into is smaller, a line of a map file, the object stream, so it says the same of it; `\\pdfmdfivesum` of it never ends there.
/// `input_ln` and `\\pdffiledump` read only what they ask for, as texmfmp.c does.
const DEVICE_READ_MAX: u64 = 1 << 26;

/// What [`InFile`] reads of a device or a FIFO at a time, once it has used up what it has.
const DEVICE_PIECE: usize = 1 << 16;

/// What a file that opened turned out to be.
enum Opened {
    /// All of it: a regular file, or the first [`DEVICE_READ_MAX`] bytes of what is not one.
    Whole(Vec<u8>),
    /// What is not a regular file, to be read as it is asked for.
    Stream(std::fs::File),
}

/// `std::fs::read`, with what is not a regular file kept to [`DEVICE_READ_MAX`] bytes, or left open to be read as asked if `stream`.  A directory is `None`,
/// as a read of one fails.  A file that opens and has no metadata is not a regular one: Windows has none of `nul`, which reads as empty, as fopen and getc
/// read it there.
fn open_file(path: &[u8], stream: bool) -> Option<Opened> {
    let mut f = std::fs::File::open(path_of(path)).ok()?;
    let md = f.metadata().ok();
    let mut data = Vec::new();
    if let Some(m) = md.as_ref().filter(|m| m.is_file()) {
        platform::read_to_end_sized(&mut f, m.len(), &mut data).ok()?;
    } else if md.as_ref().is_some_and(|m| m.is_dir()) {
        return None;
    } else if stream {
        return Some(Opened::Stream(f));
    } else {
        f.take(DEVICE_READ_MAX).read_to_end(&mut data).ok()?;
    }
    Some(Opened::Whole(data))
}

/// A whole file, as [`open_file`] reads it.
fn read_whole(path: &[u8]) -> Option<Vec<u8>> {
    match open_file(path, false)? {
        Opened::Whole(data) => Some(data),
        Opened::Stream(_) => None,
    }
}

/// An input file: the whole contents, its path, and the logical position.  What is not a regular file is read as it is asked for, so `data` is what has
/// been read of it so far, and `more` the file while it has not ended.
pub struct InFile {
    pub path: Vec<u8>,
    pub data: Vec<u8>,
    pub pos: usize,
    pub more: Option<std::fs::File>,
}

impl InFile {
    /// One byte, or -1 at end of file: `getc`.
    #[inline(always)]
    pub fn getc(&mut self) -> i32 {
        match self.data.get(self.pos) {
            Some(&b) => {
                self.pos += 1;
                b as i32
            }
            None if self.more.is_some() => self.getc_more(),
            None => -1,
        }
    }

    #[cold]
    fn getc_more(&mut self) -> i32 {
        if self.eof() {
            return -1;
        }
        self.getc()
    }

    #[inline(always)]
    pub fn eof(&mut self) -> bool {
        while self.pos >= self.data.len() && self.more.is_some() {
            self.read_more();
        }
        self.pos >= self.data.len()
    }

    /// texmfmp.c's `input_line` reads with `getc` up to the end of a line, the byte after a CR, or a line too long for the buffer: so does this, of a file
    /// that is not regular, until `data[pos..]` holds that, or `limit` bytes, or the file has ended.  A device such as `/dev/zero` never ends, and the writer
    /// of a FIFO may wait for what the run does with a line.
    pub fn fill_line(&mut self, limit: usize) {
        let mut from = self.pos;
        while self.more.is_some() {
            let have = &self.data[from..];
            let n = host_line_end(have);
            if n + 1 < have.len() || n < have.len() && have[n] == b'\n' {
                return;
            }
            if self.data.len() - self.pos >= limit {
                return;
            }
            // A CR that ends what is in hand is looked at again, with what follows it.
            from = self.data.len().saturating_sub(1).max(self.pos);
            self.read_more();
        }
    }

    /// Up to [`DEVICE_PIECE`] more bytes of the file; at its end, or at an error, `fread`'s end too, there are no more.
    fn read_more(&mut self) {
        let Some(f) = &mut self.more else { return };
        let old = self.data.len();
        self.data.resize(old + DEVICE_PIECE, 0);
        let got = loop {
            match f.read(&mut self.data[old..]) {
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                r => break r.unwrap_or(0),
            }
        };
        self.data.truncate(old + got);
        if got == 0 {
            self.more = None;
        }
    }
}

/// Where an output stream's bytes go.
enum Sink {
    File(std::fs::File),
    /// `\openout` to a pipe: the child, and its standard input until the stream closes.
    Pipe(std::process::Child, Option<std::process::ChildStdin>),
    Closed,
}

impl Sink {
    /// A write to a pipe whose reader has gone is no error here, as C's `pclose` does not make one of it.
    fn write_all(&mut self, s: &[u8]) -> std::io::Result<()> {
        match self {
            Sink::File(f) => f.write_all(s),
            Sink::Pipe(_, Some(stdin)) => {
                let _ = stdin.write_all(s);
                Ok(())
            }
            Sink::Pipe(_, None) | Sink::Closed => Ok(()),
        }
    }
}

/// An output stream with its own buffer, and optionally its whole history, the journal.
pub struct OutFile {
    pub path: Vec<u8>,
    sink: Sink,
    buf: Vec<u8>,
    /// The bytes that may wait in `buf`: 1 on a pipe, which C leaves unbuffered.
    limit: usize,
    /// Bytes written so far: the logical position.
    pub total: u64,
    /// All bytes, when journalling: re-materialised on snapshot restore.
    pub journal: Option<Vec<u8>>,
    /// The name this file takes when it closes: a format is published by rename.
    publish_as: Option<Vec<u8>>,
    /// The first write that failed: stdio keeps that for `fclose`.  The bytes after it go the same way and the job goes on, as the oracle's does.
    failed: Option<std::io::Error>,
}

/// As stdio has it on most file systems: a run that is killed, or that crashes, leaves about the log the oracle would, and a log of a megabyte takes 250 calls, a millisecond or so.
pub(crate) const OUT_BUF: usize = 1 << 12;

impl OutFile {
    fn new(path: &[u8], sink: Sink, limit: usize, journal: bool) -> OutFile {
        OutFile {
            path: path.to_vec(),
            sink,
            buf: Vec::with_capacity(limit),
            limit,
            total: 0,
            journal: if journal { Some(Vec::new()) } else { None },
            publish_as: None,
            failed: None,
        }
    }
    pub(crate) fn create(path: &[u8], journal: bool) -> Option<OutFile> {
        let file = std::fs::File::create(path_of(path)).ok()?;
        Some(OutFile::new(path, Sink::File(file), OUT_BUF, journal))
    }
    /// The stream a checkpoint or a page record had open, with what was on the disk then on the disk and what waited in its buffer in the buffer again, so that it goes on as it was.
    pub(crate) fn restored(path: &[u8], bytes: &[u8], waiting: usize) -> Option<OutFile> {
        let mut o = OutFile::create(path, false)?;
        let on_disk = bytes.len().checked_sub(waiting)?;
        if waiting >= o.limit {
            return None;
        }
        o.write_out(&bytes[..on_disk]);
        o.buf.extend_from_slice(&bytes[on_disk..]);
        o.total = bytes.len() as u64;
        Some(o)
    }
    /// What has not gone to the file yet.
    pub(crate) fn waiting(&self) -> usize {
        self.buf.len()
    }
    /// True if a write has failed, and nothing is said yet.
    pub(crate) fn has_failed_already(&self) -> bool {
        self.failed.is_some()
    }
    pub(crate) fn is_pipe(&self) -> bool {
        matches!(self.sink, Sink::Pipe(..))
    }
    /// Opens an existing file to go on writing: the recorder after its rename.
    fn append(path: &[u8]) -> Option<OutFile> {
        let file = std::fs::OpenOptions::new().append(true).create(true).open(path_of(path)).ok()?;
        Some(OutFile::new(path, Sink::File(file), OUT_BUF, false))
    }
    fn pipe(path: &[u8], mut child: std::process::Child, journal: bool) -> OutFile {
        let stdin = child.stdin.take();
        OutFile::new(path, Sink::Pipe(child, stdin), 1, journal)
    }
    #[inline(always)]
    pub fn byte(&mut self, b: u8) {
        self.buf.push(b);
        self.total += 1;
        if self.buf.len() >= self.limit {
            self.flush();
        }
        if let Some(j) = &mut self.journal {
            j.push(b);
        }
    }
    pub fn bytes(&mut self, s: &[u8]) {
        if self.buf.len() + s.len() > self.limit {
            self.flush();
        }
        if s.len() >= self.limit {
            self.write_out(s);
        } else {
            self.buf.extend_from_slice(s);
            if self.buf.len() >= self.limit {
                self.flush();
            }
        }
        self.total += s.len() as u64;
        if let Some(j) = &mut self.journal {
            j.extend_from_slice(s);
        }
    }
    /// These, one after the other, in as few calls as the system takes: no copy, and no page for one.
    pub(crate) fn parts(&mut self, parts: &[Vec<u8>]) {
        self.flush();
        if let Some(j) = &mut self.journal {
            for p in parts {
                j.extend_from_slice(p);
            }
        }
        let mut slices: Vec<std::io::IoSlice<'_>> = parts.iter().map(|p| std::io::IoSlice::new(p)).collect();
        let mut rest = &mut slices[..];
        while !rest.is_empty() {
            let wrote = match &mut self.sink {
                Sink::File(f) => f.write_vectored(rest),
                _ => Ok(rest.iter().map(|s| s.len()).sum()),
            };
            match wrote {
                Ok(0) => {
                    self.failed.get_or_insert(std::io::ErrorKind::WriteZero.into());
                    break;
                }
                Ok(n) => {
                    self.total += n as u64;
                    std::io::IoSlice::advance_slices(&mut rest, n);
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => {
                    self.failed.get_or_insert(e);
                    break;
                }
            }
        }
    }
    pub fn flush(&mut self) {
        if !self.buf.is_empty() {
            let _p = crate::prof_scope!("log and aux write");
            let buf = core::mem::take(&mut self.buf);
            self.write_out(&buf);
            self.buf = buf;
            self.buf.clear();
        }
    }
    fn write_out(&mut self, s: &[u8]) {
        if let Err(e) = self.sink.write_all(s) {
            self.failed.get_or_insert(e);
        }
    }
    /// Gives the name it is to have to a file that is all there, and says if it could not.  An `Err` leaves it for `Drop` to take away.
    pub(crate) fn publish(&mut self) -> std::io::Result<()> {
        self.flush();
        if self.failed.is_none() {
            if let Some(dest) = self.publish_as.clone() {
                self.sink = Sink::Closed;
                match platform::publish(&self.path, &dest) {
                    Ok(()) => self.publish_as = None,
                    Err(e) => self.failed = Some(e),
                }
            }
        }
        match &self.failed {
            Some(e) => Err(std::io::Error::new(e.kind(), platform::os_error_text(e))),
            None => Ok(()),
        }
    }
    /// True if a write failed so far.
    pub(crate) fn has_failed(&mut self) -> bool {
        self.flush();
        self.failed.is_some()
    }
}

impl Drop for OutFile {
    fn drop(&mut self) {
        self.flush();
        // `pclose`: the end of its input lets the child finish, and we wait for that.
        if let Sink::Pipe(child, stdin) = &mut self.sink {
            drop(stdin.take());
            let _ = child.wait();
        }
        if let Some(dest) = self.publish_as.take() {
            // A job that stops half way through `store_fmt_file` leaves what the oracle's `fopen` and `fwrite` have left: a file the next run reports as bad.  One that could not be written goes.
            self.sink = Sink::Closed;
            if self.failed.is_some() {
                let _ = std::fs::remove_file(path_of(&self.path));
            } else {
                let _ = platform::publish(&self.path, &dest);
            }
        } else if let Some(e) = self.failed.take() {
            // `close_file`: "This probably doesn't need to be a fatal error."
            platform::write_stderr(format!("fclose: {}\n", platform::os_error_text(&e)).as_bytes());
        }
    }
}

/// What [`PdfOut::finish`] says if the file is not as it should be.
#[derive(Debug)]
pub struct PdfNotWritten {
    pub error: std::io::Error,
    /// Where the whole PDF is, if it is anywhere.
    pub kept_in: Option<Vec<u8>>,
}

/// PDF output: `rstex_pdfio::ChunkWriter`, a list of chunks with deferred fields and no seek-back, and
/// the name it is published under.  Bytes are appended; a field whose value is not yet known, such as
/// `/Length`, is overwritten by its absolute offset with [`PdfOut::patch`], as §685's `write_stream_length` does.
#[derive(Default)]
pub struct PdfOut {
    pub path: Vec<u8>,
    w: rstex_pdfio::ChunkWriter,
}

impl PdfOut {
    pub fn new(path: &[u8]) -> PdfOut {
        PdfOut { path: path.to_vec(), w: rstex_pdfio::ChunkWriter::new() }
    }
    /// What has been written so far back in the list: a restore, for a file that [`World::pdf_made`] has seen to.
    pub(crate) fn reopen(path: &[u8], bytes: &[u8]) -> PdfOut {
        let mut p = PdfOut::new(path);
        p.write(bytes);
        p
    }
    /// The offset the next byte will have: `pdf_offset`.
    #[inline(always)]
    pub fn offset(&self) -> i64 {
        self.w.offset()
    }
    /// Appends bytes.
    #[inline]
    pub fn write(&mut self, s: &[u8]) {
        self.w.write(s);
    }
    /// Appends a chunk that is ready, without copying it: what a worker deflated.
    pub fn push_chunk(&mut self, chunk: Vec<u8>) {
        self.w.push_chunk(chunk);
    }
    /// Keeps a place for what a worker is deflating.
    pub fn reserve_chunk(&mut self) -> usize {
        self.w.reserve_chunk()
    }
    /// Puts what the workers made in its places.
    pub fn fill_reserved(&mut self, filled: impl IntoIterator<Item = (usize, Vec<u8>)>) {
        self.w.fill_reserved(filled);
    }
    /// Overwrites bytes already written, by offset, also across chunks.
    pub fn patch(&mut self, offset: u64, s: &[u8]) {
        self.w.patch(offset, s);
    }
    /// Writes every chunk to the file, and it is only the file when that has all worked: a viewer goes on seeing the last one, and a job that stops leaves no half a PDF.  So by a
    /// temporary and a rename, wherever that leaves what the oracle's `fopen` leaves.  The file has its mode, and in place is the way for a symbolic link, which is written through,
    /// for a device or a second name, for a directory with no room for another file, and for whatever else makes the rename fail.  The `Err` says why not, and if the bytes are all
    /// there under another name, which name: a file that a Windows viewer holds has no other way to get them out.
    pub fn finish(&mut self) -> Result<(), PdfNotWritten> {
        let _p = crate::prof_scope!("PDF file write");
        let path = path_of(&self.path);
        let keeps = std::fs::symlink_metadata(&path).ok().filter(platform::replaceable).map(|m| m.permissions());
        let mut tmp = self.path.clone();
        tmp.extend_from_slice(b".rstex-tmp");
        let mut written = false;
        if let Some(mode) = keeps {
            let result = self.write_file(&tmp).and_then(|()| std::fs::set_permissions(path_of(&tmp), mode));
            written = result.is_ok();
            if written {
                if platform::publish(&tmp, &self.path).is_ok() {
                    return Ok(());
                }
            } else {
                // First of all when the disk is full.
                let _ = std::fs::remove_file(path_of(&tmp));
            }
        }
        match self.write_file(&self.path) {
            Ok(()) => {
                let _ = std::fs::remove_file(path_of(&tmp));
                Ok(())
            }
            Err(error) => Err(PdfNotWritten { error, kept_in: written.then_some(tmp) }),
        }
    }
    fn write_file(&self, path: &[u8]) -> std::io::Result<()> {
        let mut f = std::fs::File::create(path_of(path))?;
        self.w.write_to(&mut f)?;
        Ok(())
    }
    /// The whole output, for tests.
    pub fn contents(&self) -> Vec<u8> {
        self.w.contents()
    }
    /// The output from this offset on, in pieces.
    pub fn for_each_from(&self, from: u64, f: impl FnMut(&[u8])) {
        self.w.for_each_from(from, f)
    }
}

/// A format or a checkpoint being loaded.  Its sections go straight to their places in the image, read or mapped, with no copy of the file in between.
pub struct FmtIn {
    file: std::fs::File,
    pub size: u64,
}

impl FmtIn {
    /// `file`, with its size; `None` for what has none.
    pub fn new(file: std::fs::File) -> Option<FmtIn> {
        let size = file.metadata().ok().filter(|m| !m.is_dir())?.len();
        Some(FmtIn { file, size })
    }
    /// `buf.len()` bytes at `offset`; false past the end.
    pub fn read_at(&self, offset: u64, buf: &mut [u8]) -> bool {
        platform::read_exact_at(&self.file, offset, buf)
    }
    /// Each of `bufs` in turn, from the bytes at `offset`: what [`FmtIn::read_at`] would do for them one after the other, in one system call.
    pub fn read_vectored_at(&self, offset: u64, bufs: &mut [&mut [u8]]) -> bool {
        platform::read_exact_vectored_at(&self.file, offset, bufs)
    }
    /// Maps `dst`, whole pages of the image holding nothing yet, onto the file at `offset`; false if that cannot be done, and then nothing changed.
    pub fn map_at(&self, offset: u64, dst: &mut [u8]) -> bool {
        platform::map_file_private(&self.file, offset, dst.as_mut_ptr(), dst.len())
    }
}

/// True if the file begins with these bytes.
pub fn file_starts_with(path: &std::path::Path, start: &[u8]) -> bool {
    let mut buf = vec![0; start.len()];
    std::fs::File::open(path).and_then(|mut f| f.read_exact(&mut buf)).is_ok() && buf == start
}

/// One slot of the file table.
#[derive(Default)]
pub enum Slot {
    #[default]
    Closed,
    In(InFile),
    Fmt(FmtIn),
    Out(OutFile),
    Pdf(PdfOut),
}

// ---------------------------------------------------------------------------
// Host.
// ---------------------------------------------------------------------------

/// Everything that is not POD.
pub struct Host {
    pub world: World,
    /// §79: help lines are static strings.  `help_ptr` stays in the image.
    pub help_line: [&'static [u8]; 6],
    pub files: Vec<Slot>,
    /// Text for the terminal not yet written.
    pub term_buf: Vec<u8>,
    /// Standard output is a terminal, where `term_buf` goes out at each line's end, as stdio has `stdout` there, which tex.ch's change to §32 makes `term_out`: `wterm_char` and `wterm_s`.  Otherwise it
    /// waits for 4 KiB or `update_terminal`, as stdio's buffer does for a pipe or a file.  The bytes are the same either way.  The program says so from `platform::stdout_is_terminal`, in rstex's
    /// `apply`: what uses this crate otherwise, its own tests among them, which read `term_buf`, has the buffer of a pipe whatever its standard output is.
    pub term_lines: bool,
    /// The terminal is `commute`'s, which says what it has to say itself: `session.rs`.
    pub term_capture: Option<Vec<u8>>,
    /// The first line given on the command line, read by `t_open_in`.
    pub command_line: Vec<u8>,
    /// `-output-comment`, §1869.
    pub output_comment: Option<Vec<u8>>,
    /// `TEX_format_default`, §546: as C's `DUMP_VAR`, the name of the format file with its `.fmt` after a blank,
    /// "adjust array for Pascal", so WEB's `TEX_format_default[j]` is index `j`.
    pub tex_format_default: Vec<u8>,
    /// `translate_filename`: printed in the banner.  The table itself is the hardcoded cp227 one.
    pub translate_filename: Option<Vec<u8>>,
    /// `fullnameoffile` of openclose.c.
    pub full_name_of_file: Option<Vec<u8>>,
    /// `c_job_name` of texmfmp.c: `-jobname`.
    pub c_job_name: Option<Vec<u8>>,
    /// True if output streams keep their bytes.
    pub journal_outputs: bool,
    pub checkpoint: crate::checkpoint::HostState,
    pub hv: HostVars,
}

/// Per-module non-POD state.  Each `HVars` is declared in its module's own file.
#[derive(Default)]
pub struct HostVars {
    pub print: crate::print::HVars,
    pub strings: crate::strings::HVars,
    pub errors: crate::errors::HVars,
    pub arith: crate::arith::HVars,
    pub mem: crate::mem::HVars,
    pub nodes: crate::nodes::HVars,
    pub show: crate::show::HVars,
    pub copy: crate::copy::HVars,
    pub eqtb: crate::eqtb::HVars,
    pub nest: crate::nest::HVars,
    pub hash: crate::hash::HVars,
    pub save: crate::save::HVars,
    pub toks: crate::toks::HVars,
    pub input: crate::input::HVars,
    pub getnext: crate::getnext::HVars,
    pub expand: crate::expand::HVars,
    pub macrocall: crate::macrocall::HVars,
    pub scan: crate::scan::HVars,
    pub buildtoks: crate::buildtoks::HVars,
    pub cond: crate::cond::HVars,
    pub files: crate::files::HVars,
    pub tfm: crate::tfm::HVars,
    pub dvi: crate::dvi::HVars,
    pub pdfout: crate::pdfout::HVars,
    pub outcache: crate::outcache::HVars,
    pub pdfobj: crate::pdfobj::HVars,
    pub pdffont: crate::pdffont::HVars,
    pub pdfship: crate::pdfship::HVars,
    pub pack: crate::pack::HVars,
    pub mathdata: crate::mathdata::HVars,
    pub mlist: crate::mlist::HVars,
    pub align: crate::align::HVars,
    pub linebreak: crate::linebreak::HVars,
    pub hyph: crate::hyph::HVars,
    pub page: crate::page::HVars,
    pub control: crate::control::HVars,
    pub build: crate::build::HVars,
    pub mathbuild: crate::mathbuild::HVars,
    pub prefixed: crate::prefixed::HVars,
    pub image: crate::image::HVars,
    pub native: crate::native::HVars,
    pub session: crate::session::HVars,
    pub main: crate::main::HVars,
    pub ext: crate::ext::HVars,
    pub etex: crate::etex::HVars,
    pub web2c: crate::web2c::HVars,
    pub synctex: crate::synctex::HVars,
    pub case_memo: crate::case_memo::HVars,
}

impl Host {
    pub fn new() -> Host {
        let mut files = Vec::with_capacity(NUM_FILES);
        files.resize_with(NUM_FILES, Slot::default);
        Host {
            world: World::new(),
            help_line: [b""; 6],
            files,
            term_buf: Vec::with_capacity(1 << 12),
            term_lines: false,
            term_capture: None,
            command_line: Vec::new(),
            output_comment: None,
            tex_format_default: Vec::new(),
            translate_filename: None,
            full_name_of_file: None,
            c_job_name: None,
            journal_outputs: false,
            checkpoint: Default::default(),
            hv: HostVars::default(),
        }
    }

    /// `update_terminal`, §34.
    pub fn term_flush(&mut self) {
        // In this crate's unit tests the terminal is the buffer: `toks::testkit::printed` takes what is in it.
        if cfg!(not(test)) && !self.term_buf.is_empty() {
            let b = core::mem::take(&mut self.term_buf);
            match &mut self.term_capture {
                Some(c) => c.extend_from_slice(&b),
                None => self.world.terminal_write(&b),
            }
            if let Some(j) = &mut self.checkpoint.term_journal {
                j.extend_from_slice(&b);
            }
            self.term_buf = b;
            self.term_buf.clear();
        }
    }

    /// A new stream on `path`, for the slot `f`.  The PDF is a chunk list that publishes by rename at the end; this
    /// creates the file now, empty, as the oracle's `fopen` does, so that the job sees whether it can.  If the job ends
    /// with no pages, that empty file is what stays, as on the oracle, which takes the file away if it wrote anything
    /// (`garbage_warning`).  During the run the oracle's file holds what stdio has flushed, from the end of the first
    /// stream on, and this one nothing: PORTING section 15, "The job's own PDF, during the run".
    fn out_slot(&mut self, f: FileId, path: &[u8]) -> Option<Slot> {
        if f == PDF_FILE {
            self.hv.outcache.capture(path);
            self.world.pdf_made(path).then(|| Slot::Pdf(PdfOut::new(path)))
        } else if f == FMT_FILE {
            // A running job may have this file mapped, so it is replaced, never changed in place.
            let tmp = [path, b".rstex-tmp"].concat();
            let mut o = OutFile::create(&tmp, false)?;
            o.publish_as = Some(path.to_vec());
            Some(Slot::Out(o))
        } else {
            Some(Slot::Out(OutFile::create(path, self.journal_outputs)?))
        }
    }

    #[inline(always)]
    fn out(&mut self, f: FileId) -> Option<&mut OutFile> {
        match &mut self.files[f as usize] {
            Slot::Out(o) => Some(o),
            _ => None,
        }
    }

    /// The input file in a slot.  Reading a closed file is `getc` on a null `FILE*` in the oracle:
    /// a crash; here it is an end of file.
    #[inline(always)]
    pub fn in_file(&mut self, f: FileId) -> Option<&mut InFile> {
        match &mut self.files[f as usize] {
            Slot::In(i) => Some(i),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// The engine's use of it: Part 3's file operations and the print targets.
// ---------------------------------------------------------------------------

/// How many bytes `input_line` of texmfmp.c passes over at the start of a file, under `#ifdef WIN32`: the mark of UTF-16 in either order, as if the rest were text, and that of UTF-8 if a byte up to 0x7e
/// follows it.  A plain function, so that it can be tested where it does not apply.
pub(crate) fn byte_order_mark(data: &[u8]) -> usize {
    match data {
        [0xff, 0xfe, ..] | [0xfe, 0xff, ..] => 2,
        [0xef, 0xbb, 0xbf, k4, ..] if *k4 <= 0x7e => 3,
        _ => 0,
    }
}

/// Where the line at the start of `data` ends: the first `\n` or `\r`, or the end.  Sixteen bytes at a time on x86-64 and
/// eight elsewhere; a line is 40 bytes or so, and this is the only look at most of them.
#[inline]
pub(crate) fn host_line_end(data: &[u8]) -> usize {
    #[cfg(target_arch = "x86_64")]
    return host_line_end_sixteen(data);
    #[cfg(not(target_arch = "x86_64"))]
    host_line_end_words(data)
}

/// `host_line_end` sixteen bytes at a time.  Safe code that LLVM makes into SSE2, which every x86-64 has: a load, two
/// compares, an or and a mask of the bytes' high bits.  What is left after the last whole sixteen goes eight at a time.
/// Not on other machines, where a mask of a vector's bytes takes more than this saves.
#[cfg(target_arch = "x86_64")]
#[inline]
fn host_line_end_sixteen(data: &[u8]) -> usize {
    let (chunks, rest) = data.as_chunks::<16>();
    let mut at = 0;
    for c in chunks {
        let mut m = 0u32;
        for (i, &b) in c.iter().enumerate() {
            m |= (((b == b'\n') | (b == b'\r')) as u32) << i;
        }
        if m != 0 {
            return at + m.trailing_zeros() as usize;
        }
        at += 16;
    }
    at + host_line_end_words(rest)
}

/// `host_line_end` eight bytes at a time, with the usual test for a zero byte in a word.
#[inline]
fn host_line_end_words(data: &[u8]) -> usize {
    const ONES: u64 = 0x0101_0101_0101_0101;
    const HIGHS: u64 = 0x8080_8080_8080_8080;
    let mut chunks = data.chunks_exact(8);
    let mut at = 0;
    for w in &mut chunks {
        let w = u64::from_le_bytes(w.try_into().unwrap());
        let (a, b) = (w ^ (ONES * b'\n' as u64), w ^ (ONES * b'\r' as u64));
        let z = (a.wrapping_sub(ONES) & !a | b.wrapping_sub(ONES) & !b) & HIGHS;
        if z != 0 {
            return at + (z.trailing_zeros() / 8) as usize;
        }
        at += 8;
    }
    at + chunks.remainder().iter().position(|&c| c == b'\n' || c == b'\r').unwrap_or(chunks.remainder().len())
}

impl Tex {
    /// `cur_file`, §326: `input_file[index]`.
    #[inline(always)]
    pub fn cur_file(&self) -> FileId {
        input_file(self.cur_input.index_field)
    }

    /// The current `name_of_file[1..=name_length]`.
    pub fn name_of_file_bytes(&self) -> Vec<u8> {
        self.name_of_file.range(1, self.name_length + 1).to_vec()
    }

    /// Replaces `name_of_file`, as `open_input` does when a search finds a longer path.
    pub fn set_name_of_file(&mut self, s: &[u8]) {
        let n = s.len().min(FILE_NAME_CAP - 2);
        self.name_of_file.as_mut_slice()[1..1 + n].copy_from_slice(&s[..n]);
        self.name_of_file[n as i32 + 1] = 0;
        self.name_length = n as i32;
    }

    // ---- print targets ----

    /// `wterm(c)` for one character, §56.  On a terminal a line's end sends the line, as `putc` does on a line-buffered stream.
    #[inline(always)]
    pub fn wterm_char(&mut self, c: i32) {
        self.host.term_buf.push(c as u8);
        if self.host.term_buf.len() >= 1 << 12 || (c == b'\n' as i32 && self.host.term_lines) {
            self.host.term_flush();
        }
    }
    /// `wterm('abc')`, §56.  On a terminal what there is up to its last line's end goes out, and the rest waits, as glibc's `fputs` does on a line-buffered stream.
    pub fn wterm_s(&mut self, s: &[u8]) {
        if self.host.term_lines {
            if let Some(i) = s.iter().rposition(|&c| c == b'\n') {
                self.host.term_buf.extend_from_slice(&s[..=i]);
                self.host.term_flush();
                return self.wterm_s(&s[i + 1..]);
            }
        }
        self.host.term_buf.extend_from_slice(s);
        if self.host.term_buf.len() >= 1 << 12 {
            self.host.term_flush();
        }
    }
    /// `wterm_ln('abc')`.
    pub fn wterm_ln_s(&mut self, s: &[u8]) {
        self.wterm_s(s);
        self.wterm_cr();
    }
    /// `wterm_cr`.
    #[inline]
    pub fn wterm_cr(&mut self) {
        self.wterm_char(b'\n' as i32);
    }
    /// Bytes written to the log so far.
    pub(crate) fn host_log_total(&self) -> i64 {
        match &self.host.files[LOG_FILE as usize] {
            Slot::Out(o) => o.total as i64,
            _ => 0,
        }
    }
    /// `wlog(c)` for one character.
    #[inline(always)]
    pub fn wlog_char(&mut self, c: i32) {
        if let Some(o) = self.host.out(LOG_FILE) {
            o.byte(c as u8);
        }
    }
    /// `wlog('abc')`.
    pub fn wlog_s(&mut self, s: &[u8]) {
        if let Some(o) = self.host.out(LOG_FILE) {
            o.bytes(s);
        }
    }
    /// `wlog_ln('abc')`.
    pub fn wlog_ln_s(&mut self, s: &[u8]) {
        self.wlog_s(s);
        self.wlog_cr();
    }
    /// `wlog_cr`.
    #[inline]
    pub fn wlog_cr(&mut self) {
        self.wlog_char(b'\n' as i32);
    }
    /// `write(write_file[j], c)`: an `\openout` stream.
    #[inline(always)]
    pub fn write_file_char(&mut self, j: i32, c: i32) {
        if let Some(o) = self.host.out(write_file(j)) {
            o.byte(c as u8);
        }
    }
    /// `write_ln(write_file[j])`.
    #[inline]
    pub fn write_file_ln(&mut self, j: i32) {
        self.write_file_char(j, b'\n' as i32);
    }

    // ---- opening and closing ----

    /// `open_input` of openclose.c.  `name_of_file` becomes the full name opened, `full_name_of_file` what was
    /// found, and for a TFM file `tfm_temp` its first byte, "to pretend we're Pascal".
    fn open_in(&mut self, f: FileId, format: i32) -> bool {
        let name = self.name_of_file_bytes();
        self.host.full_name_of_file = None;
        // Look in -output-directory first, if the name is not absolute, since .aux and such get written
        // there.  Only the name as it stands.  A directory reads as nothing.
        let mut opened: Option<Slot> = None;
        if let Some(dir) = self.host.world.output_directory.clone() {
            if !platform::is_absolute(&name) {
                let fname = [&dir[..], b"/", &name].concat();
                if let Some(s) = self.host.world.open_slot(&fname, format) {
                    self.set_name_of_file(&fname);
                    self.host.full_name_of_file = Some(fname);
                    opened = Some(s);
                }
            }
        }
        // No file means do the normal search.
        if opened.is_none() {
            // Only \openin need not exist, and .vf files: pounding the disk for those is overkill.
            let must_exist = (format != KPSE_TEX_FORMAT || self.tex_input_type != 0) && format != KPSE_VF_FORMAT;
            let found = if format == KPSE_FMT_FORMAT { self.host.world.lookup_format(&name) } else { self.host.world.lookup(&name, format, must_exist) };
            let Some(path) = found else {
                return false;
            };
            let Some(s) = self.host.world.open_slot(&path, format) else {
                return false;
            };
            self.host.full_name_of_file = Some(path.clone());
            // Found in the current directory: no ./ in front, since `(./foo.tex ...)` looks dumb, unless the user
            // said ./foo.
            let c0 = path.first().copied().unwrap_or(0);
            let c1 = path.get(1).copied().unwrap_or(0) as i32;
            if c0 == b'.' && is_dir_sep(c1) && (self.name_of_file.at(1) != b'.' as i32 || !is_dir_sep(self.name_of_file.at(2))) {
                self.set_name_of_file(&path[2..]);
            } else {
                self.set_name_of_file(&path);
            }
            opened = Some(s);
        }
        let Some(slot) = opened else {
            return false;
        };
        let shown = self.name_of_file_bytes();
        self.host.world.recorder_record_input(&shown);
        if self.host.world.recording {
            self.host.world.in_obs[f as usize] = self.host.world.log.len() - 1;
            self.host.world.slot_reads.push(self.host.world.log.len() - 1);
        }
        self.host.files[f as usize] = slot;
        // An empty file gives -1 here, and read_font_info then finds the file bad.
        if format == KPSE_TFM_FORMAT {
            self.tfm_temp = self.getc(f);
        }
        true
    }

    /// `open_output` of openclose.c: in `-output-directory`, and if the name will not open, in `TEXMFOUTPUT`.
    fn open_out(&mut self, f: FileId) -> bool {
        let name = self.name_of_file_bytes();
        let absolute = platform::is_absolute(&name);
        let mut path = name.clone();
        if let Some(dir) = &self.host.world.output_directory {
            if !absolute {
                path = [&dir[..], b"/", &name].concat();
            }
        }
        let main_output = f == PDF_FILE || f == DVI_FILE;
        self.host.world.pass_note_output(&path, main_output);
        if (f >= write_file(0) && self.v_image.cd.tikzcd_cs != 0) || self.host.world.keep_all {
            self.host.world.keep_output(&path);
        }
        let side_file = f >= write_file(0) || f == DVI_FILE;
        if side_file {
            self.host.world.pass_keep(&path);
        }
        let mut slot = self.host.out_slot(f, &path);
        if slot.is_none() && !absolute {
            if let Some(dir) = self.host.world.var_value(b"TEXMFOUTPUT").filter(|d| !d.is_empty()) {
                path = [&dir[..], b"/", &name].concat();
                self.host.world.pass_note_output(&path, main_output);
                if side_file {
                    self.host.world.pass_keep(&path);
                }
                slot = self.host.out_slot(f, &path);
                // That the first place could not be written is an observation, and there is no asking it again without writing.
                self.host.world.mark_taint_because(Taint::Hard, "an output went to TEXMFOUTPUT");
            }
        }
        let Some(slot) = slot else {
            return false;
        };
        self.host.files[f as usize] = slot;
        if path != name {
            self.set_name_of_file(&path);
        }
        if self.host.world.recording && f != LOG_FILE {
            self.host.world.checkpoint_note_open_out(&path);
        }
        self.host.world.recorder_record_output(&path);
        true
    }

    /// The command `runpopen` runs for `cmd`, or `None` with a message, if it may not run.
    fn runpopen(&mut self, cmd: &[u8]) -> Option<Vec<u8>> {
        let mut cmd = cmd.to_vec();
        if platform::DOSISH {
            for c in cmd.iter_mut() {
                if *c == b'\'' {
                    *c = b'"';
                }
            }
        }
        if self.restrictedshell == 0 {
            return Some(cmd);
        }
        match self.host.world.shell_cmd_is_allowed(&cmd) {
            (2, safecmd, _) => Some(safecmd),
            (-1, _, _) => {
                let msg = [&b"\nrunpopen quotation error in command line: "[..], &cmd, b"\n"].concat();
                self.host.world.stderr_write(&msg);
                None
            }
            (_, _, cmdname) => {
                let msg = [&b"\nrunpopen command not allowed: "[..], &cmdname, b"\n"].concat();
                self.host.world.stderr_write(&msg);
                None
            }
        }
    }

    /// `a_open_in(f, format)`, texmfmp.c `open_in_or_pipe`: `\input|"cmd"` and `\openin` of one, if shell
    /// escapes are enabled at all.  Its output is read to the end here.
    pub fn a_open_in(&mut self, f: FileId, format: i32) -> bool {
        if self.shellenabledp != 0 && self.name_of_file.at(1) == b'|' as i32 {
            let fname = self.name_of_file_bytes();
            self.host.full_name_of_file = Some(fname.clone());
            self.host.world.recorder_record_input(&fname[1..]);
            let Some(cmd) = self.runpopen(&fname[1..]) else {
                return false;
            };
            let Some(data) = self.host.world.popen_read(&cmd) else {
                return false;
            };
            self.host.files[f as usize] = Slot::In(InFile { path: fname, data, pos: 0, more: None });
            return true;
        }
        self.open_in(f, format)
    }
    /// `a_open_out(f)`, texmfmp.c `open_out_or_pipe`: `\openout` of `|cmd`.  TeX may have appended `.tex`;
    /// it goes away only if the command is a bare word.
    pub fn a_open_out(&mut self, f: FileId) -> bool {
        if self.shellenabledp != 0 && self.name_of_file.at(1) == b'|' as i32 {
            let fname = self.name_of_file_bytes();
            let mut cmd = &fname[1..];
            if !cmd.contains(&b' ') && !cmd.contains(&b'>') && fname.ends_with(b".tex") {
                cmd = &cmd[..cmd.len() - 4];
            }
            let child = match self.runpopen(cmd) {
                Some(c) => self.host.world.popen_write(&c),
                None => None,
            };
            self.host.world.recorder_record_output(&fname[1..]);
            let Some(child) = child else {
                return false;
            };
            let journal = self.host.journal_outputs;
            self.host.files[f as usize] = Slot::Out(OutFile::pipe(&fname, child, journal));
            return true;
        }
        self.open_out(f)
    }
    /// `b_open_in(f)`: a TFM file.
    pub fn b_open_in(&mut self, f: FileId) -> bool {
        self.open_in(f, KPSE_TFM_FORMAT)
    }
    /// `b_open_out(f)`: a DVI or PDF file.
    pub fn b_open_out(&mut self, f: FileId) -> bool {
        self.open_out(f)
    }
    /// `w_open_in(f)`: a format file.
    pub fn w_open_in(&mut self, f: FileId) -> bool {
        self.open_in(f, KPSE_FMT_FORMAT)
    }
    /// `w_open_out(f)`.
    pub fn w_open_out(&mut self, f: FileId) -> bool {
        self.open_out(f)
    }
    /// `tex_b_openin(f)`: a binary file found on the TeX path.
    pub fn tex_b_openin(&mut self, f: FileId) -> bool {
        self.open_in(f, KPSE_TEX_FORMAT)
    }
    /// `vf_b_open_in(f)`.
    pub fn vf_b_open_in(&mut self, f: FileId) -> bool {
        self.open_in(f, KPSE_VF_FORMAT)
    }
    /// `a_close(f)`; closing a closed file is harmless.
    pub fn a_close(&mut self, f: FileId) {
        if let Slot::Out(o) = &mut self.host.files[f as usize] {
            if let Some(j) = o.journal.take() {
                let path = o.path.clone();
                self.host.world.checkpoint_note_close_out(&path, j);
            }
        }
        self.host.files[f as usize] = Slot::Closed;
    }
    /// `b_close(f)`.  The PDF chunk list is finished by its owner before closing; if it was not, the file stays as
    /// `b_open_out` made it.  Only `remove_pdffile` removes it, through [`Tex::pdf_close_and_remove`].
    pub fn b_close(&mut self, f: FileId) {
        self.host.files[f as usize] = Slot::Closed;
    }
    /// What utils.c `removepdffile` does when its test passes: `xfclose(pdffile)`, then `remove`.  Nothing written by
    /// then has reached the file, since the chunk list goes with the slot.
    pub fn pdf_close_and_remove(&mut self) {
        if let Slot::Pdf(p) = core::mem::take(&mut self.host.files[PDF_FILE as usize]) {
            self.host.world.pass_pdf_settled();
            self.host.world.remove_file(&p.path);
        }
    }
    /// `w_close(f)`.  A format that was being written takes its name here.
    pub fn w_close(&mut self, f: FileId) {
        if let Slot::Out(o) = &mut self.host.files[f as usize] {
            if let Err(e) = o.publish() {
                let msg = format!("! Could not write {}: {}.\n", String::from_utf8_lossy(&o.path), platform::os_error_text(&e));
                self.host.world.stderr_write(msg.as_bytes());
                self.uexit(1);
            }
        }
        self.host.files[f as usize] = Slot::Closed;
    }
    /// `kpse_in_name_ok(name_of_file)`.
    pub fn kpse_in_name_ok(&mut self) -> bool {
        let n = self.name_of_file_bytes();
        rstex_kpse::in_name_ok(&n)
    }
    /// `kpse_out_name_ok(name_of_file)`.
    pub fn kpse_out_name_ok(&mut self) -> bool {
        let n = self.name_of_file_bytes();
        let ok = rstex_kpse::out_name_ok(&n);
        if !ok {
            self.host.world.mark_taint_because(Taint::Hard, "a message on stderr"); // kpathsea's own, about the name
        }
        ok
    }
    /// `texmf_yesno(var)`: a boolean from `texmf.cnf`.
    pub fn texmf_yesno(&mut self, var: &[u8]) -> bool {
        self.host.world.yesno(var)
    }

    // ---- reading ----

    /// `getc(f)`: one byte, -1 at end of file.
    #[inline(always)]
    pub fn getc(&mut self, f: FileId) -> i32 {
        match self.host.in_file(f) {
            Some(i) => i.getc(),
            None => -1,
        }
    }
    /// web2c's `eof(f)`: nothing more to read.  Not C's `feof`, which is true only after a read has failed: §602,
    /// the one place WEB says that, has `tfm_temp` for it.
    pub fn feof(&mut self, f: FileId) -> bool {
        match self.host.in_file(f) {
            Some(i) => i.eof(),
            None => true,
        }
    }

    /// §31 `input_ln`, as texmfmp.c `input_line`: reads a line into `buffer[first..]`, sets `last`,
    /// removes trailing spaces (only spaces), recognises LF, CR and CRLF, and applies `xord`.
    pub fn input_ln(&mut self, f: FileId, _bypass_eoln: bool) -> bool {
        let first = self.first as usize;
        let size = self.buf_size as usize;
        self.last = self.first;
        let mut last = first;
        // Its loop does not read when `last<bufsize` fails at once, and then `i` is still EOF: the longest line of a file can leave `first` at buf_size, and the terminal has ended for an error's prompt.
        if first >= size {
            return false;
        }
        if f == TERM_IN {
            self.host.term_flush();
            let Some(line) = self.host.world.terminal_read_line() else {
                return false;
            };
            let n = line.len();
            if n > 0 && first + n >= size {
                self.line_too_long();
            }
            self.buffer.as_mut_slice()[first..first + n].copy_from_slice(&line[..n]);
            last += n;
        } else {
            let Some(i) = self.host.in_file(f) else {
                return false;
            };
            if i.more.is_some() {
                i.fill_line(size - first);
            }
            // `f != Poptr`: a pipe's name begins with its bar.
            if platform::DOSISH && i.pos == 0 && i.path.first() != Some(&b'|') {
                i.pos = byte_order_mark(&i.data);
            }
            let data = &i.data[i.pos..];
            if data.is_empty() {
                return false;
            }
            let n = host_line_end(data);
            // `last<bufsize` stops the loop of input_line one short of the terminator, so a line
            // that just reaches buf_size does not fit either.
            if n > 0 && first + n >= size {
                self.line_too_long();
            }
            let (term, mut next) = (data.get(n).copied(), i.pos + n);
            self.buffer.as_mut_slice()[first..first + n].copy_from_slice(&data[..n]);
            last += n;
            if term.is_some() {
                next += 1;
                if term == Some(b'\r') && i.data.get(next) == Some(&b'\n') {
                    next += 1;
                }
            }
            i.pos = next;
        }
        self.buffer[last as i32] = b' ';
        if last as i32 >= self.max_buf_stack {
            self.max_buf_stack = last as i32;
        }
        while last > first && self.buffer[last as i32 - 1] == b' ' {
            last -= 1;
        }
        // §31's `buffer[k]:=xord[buffer[k]]`, which leaves the line as it is while `xord` is the identity: print.rs, `xord_identity`.
        if !self.v_print.xord_identity {
            for k in first..=last {
                let c = self.buffer.at(k as i32);
                let x = self.xord[c];
                self.buffer[k as i32] = x;
            }
        }
        self.last = last as i32;
        true
    }

    #[cold]
    fn line_too_long(&mut self) -> ! {
        self.host.term_flush();
        let msg = format!(
            "! Unable to read an entire line---bufsize={}.\nPlease increase buf_size in texmf.cnf.\n",
            self.buf_size
        );
        self.host.world.stderr_write(msg.as_bytes());
        self.uexit(1)
    }

    // ---- writing ----

    /// The PDF chunk list, while the PDF file is open.
    pub fn pdf_out_file(&mut self) -> Option<&mut PdfOut> {
        match &mut self.host.files[PDF_FILE as usize] {
            Slot::Pdf(p) => Some(p),
            _ => None,
        }
    }

    // ---- the rest of the world ----

    /// `date_and_time(time,day,month,year)`, §241: returns `(time, day, month, year)`.  "Besides getting the date and time here, we also set up the interrupt handler, for no
    /// particularly good reason."
    pub fn date_and_time(&mut self) -> (i32, i32, i32, i32) {
        platform::catch_interrupt(&mut self.interrupt);
        self.host.world.date_and_time()
    }
    /// `seconds_and_micros(epochseconds,microseconds)`, §1584.
    pub fn seconds_and_micros(&mut self) {
        let (s, u) = self.host.world.clock();
        self.epochseconds = s as i32;
        self.microseconds = u;
    }
    /// `runsystem(cmd)`, §1617, of texmfmp.c: -1 for a quotation error, 0 if the command may not run, 1 if any
    /// command may, 2 if this one may under a restricted shell.  Not its exit status, which is only
    /// reported on stderr.  `cmd` ends at its first null byte, like the C string §1617 builds.
    pub fn runsystem(&mut self, cmd: &[u8]) -> i32 {
        self.host.term_flush();
        if self.shellenabledp <= 0 {
            return 0;
        }
        let cmd = cmd.split(|&c| c == 0).next().unwrap_or(b"");
        let mut status = 0;
        let allow;
        if self.restrictedshell == 0 {
            allow = 1;
            status = self.host.world.shell(cmd);
        } else {
            let (a, safecmd, _) = self.host.world.shell_cmd_is_allowed(cmd);
            allow = a;
            if allow == 2 {
                // A command including a '|' is not allowed in restricted mode, for security.
                if safecmd.contains(&b'|') {
                    return 0;
                }
                status = self.host.world.shell(&safecmd);
            }
        }
        if status != 0 {
            let msg = format!("system returned with code {}\n", platform::system_status(status));
            self.host.world.stderr_write(msg.as_bytes());
        }
        allow
    }
    /// `uexit(code)`, §81.
    pub fn uexit(&mut self, code: i32) -> ! {
        self.host.checkpoint.join();
        self.host.term_flush();
        self.host.world.recorder_finish();
        // SyncTeX's file still open: an exit with no §1513, as utils.c `pdftex_fail` and texmfmp.c `input_line` make.  Under `-synctex` below 0 the oracle's file is a `FILE *`, which `exit`
        // flushes, so all that was recorded is in it, a sheet half done or an `Input:` line after the last one.  A `gzFile` is not flushed, and the container is not the oracle's anyway: DESIGN section 9.
        if self.v_image.sync.file_open && self.v_image.sync.no_gz {
            self.synctex_cut();
        }
        self.pdfout_write_unfinished();
        // Dropping the slots flushes every output stream.
        for s in self.host.files.iter_mut() {
            *s = Slot::Closed;
        }
        let code = if self.host.world.pass.is_some() { self.pass_over(code) } else { code };
        let code = if self.host.hv.session.config.is_some() { self.session_at_exit(code) } else { code };
        self.host.world.exit(code)
    }
    /// A C library's `fprintf(stderr, msg)` and `exit(1)`, as kpathsea's `xmalloc` and xpdf's `greallocn` end the program
    /// on a size they will not allocate: stdio flushes the terminal, the log and what `pdf_flush` wrote, as they stand, and
    /// nothing of §1513 runs.
    #[cold]
    pub fn c_library_exit(&mut self, msg: &[u8]) -> ! {
        self.host.term_flush();
        self.host.world.stderr_write(msg);
        self.uexit(1)
    }
    /// `--until-stable`: the job's name as its files have it.  `\jobname` keeps the quotes of a name with a space in it, and `pack_job_name` leaves them out.
    fn pass_job(&mut self) -> Vec<u8> {
        let mut job = self.make_cstring(self.job_name);
        job.retain(|&c| c != b'"');
        job
    }
    /// `--until-stable`: the job has its name.
    pub(crate) fn pass_job_named(&mut self) {
        if self.host.world.pass.is_some() {
            let job = self.pass_job();
            self.host.world.pass_begin(&job);
        }
    }
    /// `--until-stable`: a restore is about to make files again, and what they hold now has to stay.
    pub(crate) fn pass_journal_named(&mut self) {
        let job = self.make_cstring(self.job_name);
        self.host.world.pass_journal_named(&job);
    }
    /// `--until-stable`: everything of this pass is on the disk.  Another pass takes over this process there, or this one's status comes back.
    #[cold]
    fn pass_over(&mut self, code: i32) -> i32 {
        self.host.world.remove_format_scratch();
        self.host.world.pass_settle();
        // Where this process waits for the next pass, and does not become it, the next pass has to be able to take the chain.
        self.host.checkpoint.page_lock_off();
        let job = (self.job_name != 0).then(|| self.pass_job());
        let Some(p) = self.host.world.pass.take() else { return code };
        (p.after)(&p, &PassEnd { job: job.as_deref(), output_directory: self.host.world.output_directory.as_deref(), code })
    }
    /// `t_open_in`, §33: the first line comes from the command line.
    pub fn t_open_in(&mut self) {
        let line = core::mem::take(&mut self.host.command_line);
        self.buffer[self.first] = 0;
        let first = self.first as usize;
        let n = line.len().min(self.buf_size as usize - first);
        self.buffer.as_mut_slice()[first..first + n].copy_from_slice(&line[..n]);
        let mut last = first + n;
        // One past the last character that is not a space or a line terminator.  Tabs stay.
        while last > first && matches!(self.buffer[last as i32 - 1], b' ' | b'\r' | b'\n') {
            last -= 1;
        }
        self.last = last as i32;
        for k in first..last {
            let c = self.buffer.at(k as i32);
            let x = self.xord[c];
            self.buffer[k as i32] = x;
        }
    }
}

/// For the unit tests of other modules, which are not allowed `std::fs`: files in a directory of their own.
#[cfg(test)]
pub(crate) mod testfs {
    use super::platform;

    /// A new directory, as the bytes of an area: with its last separator.
    pub fn scratch(name: &str) -> Vec<u8> {
        let d = std::env::temp_dir().join(format!("rstex-test-{}-{}", std::process::id(), name));
        std::fs::create_dir_all(&d).unwrap();
        let mut b = platform::path_to_bytes(&d);
        b.push(b'/');
        b
    }

    /// A file of that directory.
    pub fn write(dir: &[u8], name: &str, data: &[u8]) {
        std::fs::write(platform::path_from_bytes(&[dir, name.as_bytes()].concat()), data).unwrap();
    }

    /// The whole directory goes.
    pub fn remove(dir: &[u8]) {
        std::fs::remove_dir_all(platform::path_from_bytes(dir)).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stream_comes_back_as_it_was() {
        let d = scratch();
        std::fs::create_dir_all(&d).unwrap();
        let path = d.join("restored.out");
        let bytes = platform::path_to_bytes(&path);
        let mut o = OutFile::restored(&bytes, b"on the disk, and waiting", 7).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"on the disk, and ", "what waited is not there yet");
        assert_eq!((o.total, o.waiting()), (24, 7));
        o.bytes(b".");
        assert_eq!(std::fs::read(&path).unwrap(), b"on the disk, and ");
        drop(o);
        assert_eq!(std::fs::read(&path).unwrap(), b"on the disk, and waiting.");
        assert!(OutFile::restored(&bytes, b"short", 6).is_none(), "more waiting than there is");
        assert!(OutFile::restored(&bytes, &vec![0; 2 * OUT_BUF], OUT_BUF).is_none(), "more than the buffer holds");
        let _ = std::fs::remove_file(&path);
    }

    fn scratch() -> std::path::PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!("rstex-host-test-{}-{:?}", std::process::id(), std::thread::current().id()));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn bytes(p: &std::path::Path) -> Vec<u8> {
        platform::path_to_bytes(p)
    }

    /// Bytes this thread has read so far, where Linux says: `rchar` of `/proc/thread-self/io`.
    fn bytes_read_by_thread() -> Option<u64> {
        let io = std::fs::read_to_string("/proc/thread-self/io").ok()?;
        io.lines().find_map(|l| l.strip_prefix("rchar: ")).and_then(|n| n.trim().parse().ok())
    }

    /// A file of `n` bytes that are not all alike.
    fn varied(n: usize) -> Vec<u8> {
        (0..n).map(|k| (k * 7 + k / 251) as u8).collect()
    }

    /// `\pdffiledump` in parts, as media9 dumps a video, reads the parts and not the whole file each time: 64 parts of a 4 MiB file
    /// read 256 MiB when each was a read of the whole.
    #[test]
    fn a_dump_reads_its_part_alone() {
        let d = scratch().join("dump-parts");
        std::fs::create_dir_all(&d).unwrap();
        let path = d.join("big.bin");
        let data = varied(4 << 20);
        std::fs::write(&path, &data).unwrap();
        let p = bytes(&path);
        let mut w = World::new();
        let before = bytes_read_by_thread();
        for k in 0..64 {
            let part = w.read_part(&p, k * 65536 + 3, 32767).unwrap();
            assert_eq!(part, &data[k as usize * 65536 + 3..][..32767]);
        }
        if let (Some(a), Some(b)) = (before, bytes_read_by_thread()) {
            assert!(b - a < 4 << 20, "{} bytes read for 2 MiB of parts", b - a);
        }
        assert_eq!(w.read_part(&p, (4 << 20) - 2, 8).unwrap(), &data[(4 << 20) - 2..], "what there is");
        assert_eq!(w.read_part(&p, 5 << 20, 8).unwrap(), b"", "past the end");
        assert_eq!(w.read_part(&p, -1, 8).unwrap(), b"", "a seek that fails");
        assert_eq!(w.read_part(&bytes(&d.join("none.bin")), 0, 8), None);
        assert_eq!(w.read_part(&bytes(&d), 0, 8), None, "a directory, which a read refuses");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// While a checkpoint may be taken, each part is a read of the whole file, with its hash, which is read and hashed once while the file stays
    /// as it was: then the part alone.  A file changed is read again.
    #[test]
    fn a_dump_in_parts_is_a_read_of_the_file_each_time() {
        let d = scratch().join("dump-noted");
        std::fs::create_dir_all(&d).unwrap();
        let path = d.join("big.bin");
        let data = varied(4 << 20);
        std::fs::write(&path, &data).unwrap();
        let p = bytes(&path);
        // A stamp younger than 2 s is not trusted to show the next change.
        std::thread::sleep(std::time::Duration::from_millis(2100));
        let mut w = World::new();
        w.recording = true;
        let before = bytes_read_by_thread();
        for k in 0..64 {
            let part = w.read_part(&p, k * 65536, 32767).unwrap();
            assert_eq!(part, &data[k as usize * 65536..][..32767]);
        }
        if let (Some(a), Some(b)) = (before, bytes_read_by_thread()) {
            assert!(b - a < 8 << 20, "{} bytes read for one whole read and 2 MiB of parts", b - a);
        }
        let whole = crate::checkpoint::xxh64(&data, 0);
        let st = platform::file_stat(&p);
        assert_eq!(w.log.len(), 64);
        for o in &w.log {
            assert!(matches!(o, Observation::Read { path, stat, hash, prefix: None, .. } if *path == p && *stat == st && *hash == whole), "{:?}", o);
        }
        assert_eq!(w.taint, Taint::None);
        let mut other = data.clone();
        other[1 << 20] ^= 1;
        std::fs::write(&path, &other).unwrap();
        assert_eq!(w.read_part(&p, (1 << 20) - 1, 2).unwrap(), &other[(1 << 20) - 1..][..2]);
        assert!(matches!(w.log.last(), Some(Observation::Read { hash, .. }) if *hash == crate::checkpoint::xxh64(&other, 0)));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A device is read as texmfmp.c reads it, `fseek` and `fread`: `/dev/zero` never ends.  For a checkpoint it cannot be asked again.
    #[test]
    fn a_dump_of_a_device_reads_what_it_asks_for() {
        if platform::DOSISH {
            return; // no /dev/zero
        }
        let mut w = World::new();
        assert_eq!(w.read_part(b"/dev/zero", 0, 8).unwrap(), [0; 8]);
        w.recording = true;
        assert_eq!(w.read_part(b"/dev/zero", 1 << 40, 3).unwrap(), [0; 3]);
        assert_eq!(w.taint, Taint::Hard);
        assert!(w.can_read(b"/dev/zero"));
    }

    #[test]
    fn world_records_observations() {
        let mut w = World::new();
        assert_eq!(w.taint, Taint::None);
        let _ = w.env(b"RSTEX_SURELY_UNSET_VAR");
        assert!(w.log.is_empty(), "nothing is kept unless a checkpoint may be taken");
        w.recording = true;
        let _ = w.env(b"RSTEX_SURELY_UNSET_VAR");
        assert!(matches!(w.log.last(), Some(Observation::Env { value: None, .. })));
        assert_eq!(w.lookup(b"/rstex/surely/not/here.tex", KPSE_TEX_FORMAT, true), None);
        assert!(matches!(w.log.last(), Some(Observation::Lookup { found: None, .. })));
        let st = w.shell(b"exit 3");
        assert_eq!(st, 3);
        assert_eq!(w.taint, Taint::Hard);
        w.mark_taint_because(Taint::None, "");
        assert_eq!(w.taint, Taint::Hard, "taint only rises");
    }

    /// A child sees what C's xputenv would have put in the environment.
    #[test]
    fn shell_passes_the_kpathsea_environment() {
        if platform::DOSISH {
            return; // these commands are for sh, and its quote
        }
        rstex_kpse::set_var(b"RSTEX_HOST_TEST_VAR", b"from-kpse");
        let mut w = World::new();
        assert_eq!(w.shell(b"test \"$RSTEX_HOST_TEST_VAR\" = from-kpse"), 0);
        assert_eq!(w.popen_read(b"echo \"$RSTEX_HOST_TEST_VAR\"").unwrap(), b"from-kpse\n");
        assert_eq!(w.shell(b"test -n \"$SELFAUTOLOC\" && test -n \"$progname\" && test -n \"$engine\""), 0);
    }

    fn cmdlist(l: &[&str]) -> Vec<Vec<u8>> {
        l.iter().map(|c| c.as_bytes().to_vec()).collect()
    }

    /// The cases of the comments in texmfmp.c, with QUOTE as on this platform: the tests run on Unix.
    #[test]
    fn restricted_shell_quotes_every_argument() {
        if platform::DOSISH {
            return; // these commands are for sh, and its quote
        }
        let l = cmdlist(&["kpsewhich", "repstopdf"]);
        let check = |cmd: &str, allow: i32, safe: &str, name: &str| {
            let (a, s, n) = shell_cmd_is_allowed(cmd.as_bytes(), Some(&l));
            assert_eq!((a, n.as_slice()), (allow, name.as_bytes()), "{}", cmd);
            if allow == 2 {
                assert_eq!(String::from_utf8_lossy(&s), safe, "{}", cmd);
            }
        };
        check("kpsewhich", 2, "kpsewhich", "kpsewhich");
        check("  kpsewhich  a", 2, "kpsewhich  'a'", "kpsewhich");
        check("kpsewhich a b", 2, "kpsewhich 'a' 'b'", "kpsewhich");
        check("kpsewhich\ta", 2, "kpsewhich\t'a'", "kpsewhich");
        check("kpsewhich a ", 2, "kpsewhich 'a' ", "kpsewhich");
        check(
            "kpsewhich --progname=dvipdfm --format=\"other text files\" config",
            2,
            "kpsewhich '--progname=dvipdfm' '--format=''other text files' 'config'",
            "kpsewhich",
        );
        check("kpsewhich \"a b\"", 2, "kpsewhich 'a b'", "kpsewhich");
        check("kpsewhich a;rm", 2, "kpsewhich 'a;rm'", "kpsewhich");
        check("kpsewhich 'a'", -1, "", "kpsewhich");
        check("kpsewhich \"a", -1, "", "kpsewhich");
        check("kpsewhich \"a'b\"", -1, "", "kpsewhich");
        check("kpsewhich \"a\"b", -1, "", "kpsewhich");
        check("ls -l", 0, "", "ls");
        check("kpsewhic", 0, "", "kpsewhic");
        check("", 0, "", "");
        assert_eq!(shell_cmd_is_allowed(b"ls", None).0, 0);
    }

    #[test]
    fn set_shell_commands_is_mk_shellcmdlist() {
        let mut w = World::new();
        w.set_shell_commands(b"bibtex,kpsewhich,");
        assert_eq!(w.shell_cmdlist.as_ref().map(Vec::len), Some(2));
        assert_eq!(w.shell_cmdlist.as_deref().unwrap(), &cmdlist(&["bibtex", "kpsewhich"])[..]);
        assert_eq!(w.shell_cmd_is_allowed(b"kpsewhich x").0, 2);
        assert_eq!(w.shell_cmd_is_allowed(b"rm x").0, 0);
    }

    #[test]
    fn strtoull_as_init_start_time_uses_it() {
        assert_eq!(strtoull_i64(b"1700000000"), Some(1700000000));
        assert_eq!(strtoull_i64(b""), Some(0));
        assert_eq!(strtoull_i64(b"  12"), Some(12));
        assert_eq!(strtoull_i64(b"+12"), Some(12));
        assert_eq!(strtoull_i64(b"-1"), Some(-1));
        assert_eq!(strtoull_i64(b"12x"), None);
        assert_eq!(strtoull_i64(b" "), None);
        assert_eq!(strtoull_i64(b"x"), None);
        assert_eq!(strtoull_i64(b"99999999999999999999"), None);
    }

    /// `runsystem` answers what §1617 prints, not the exit status.
    #[test]
    fn runsystem_returns_allow() {
        if platform::DOSISH {
            return; // these commands are for sh, and its quote
        }
        let t = Tex::alloc();
        assert_eq!(t.runsystem(b"exit 3\0"), 0, "shell escapes are off");
        t.shellenabledp = 1;
        assert_eq!(t.runsystem(b"exit 3\0"), 1, "any command");
        assert_eq!(t.runsystem(b"true"), 1);
        t.restrictedshell = 1;
        assert_eq!(t.runsystem(b"true"), 0, "not in texmf.cnf's list of commands");
        assert!(t.host.world.shell_cmdlist.is_some(), "it was read at the first command");
        t.host.world.set_shell_commands(b"true,false");
        assert_eq!(t.runsystem(b"true a b\0"), 2);
        assert_eq!(t.runsystem(b"false"), 2, "its status is only reported");
        assert_eq!(t.runsystem(b"true 'a'"), -1);
        assert_eq!(t.runsystem(b"true a|b"), 0, "a pipe character is not allowed");
        assert_eq!(t.runsystem(b"rm x"), 0);
        Tex::dealloc(t);
    }

    #[test]
    fn pipes_read_and_write() {
        if platform::DOSISH {
            return; // these commands are for sh, and its quote
        }
        let t = Tex::alloc();
        t.first = 1;
        t.buf_size = 1000;
        for i in 0..256 {
            t.xord[i] = i as u8;
            t.xchr[i] = i as u8;
        }
        let dir = scratch();
        // Off: the name is a name, and no such file exists.
        t.set_name_of_file(b"|echo one");
        assert!(!t.a_open_in(input_file(1), KPSE_TEX_FORMAT));
        t.shellenabledp = 1;
        t.set_name_of_file(b"|echo one");
        assert!(t.a_open_in(input_file(1), KPSE_TEX_FORMAT));
        assert_eq!(t.name_of_file_bytes(), b"|echo one", "the name stays");
        assert_eq!(t.host.full_name_of_file.as_deref(), Some(&b"|echo one"[..]));
        assert!(t.input_ln(input_file(1), true));
        assert_eq!(t.buffer.range(t.first, t.last), b"one");
        assert!(!t.input_ln(input_file(1), true));
        t.a_close(input_file(1));
        // A write pipe.  .tex comes off a bare word only, and the second command is not one.
        let out = dir.join("pipe-out");
        let name = format!("|cat > '{}'", out.display());
        t.set_name_of_file(name.as_bytes());
        assert!(t.a_open_out(write_file(0)));
        t.write_file_char(0, b'x' as i32);
        t.write_file_ln(0);
        t.a_close(write_file(0));
        assert_eq!(std::fs::read(&out).unwrap(), b"x\n");
        // Restricted, with no list: nothing runs.
        t.restrictedshell = 1;
        t.set_name_of_file(b"|echo one");
        assert!(!t.a_open_in(input_file(1), KPSE_TEX_FORMAT));
        std::fs::remove_dir_all(&dir).unwrap();
        Tex::dealloc(t);
    }

    /// The first byte is read at the open, and C's feof is what `tfm_temp` says: read_font_info relies on both.
    #[test]
    fn a_tfm_open_reads_the_first_byte() {
        let t = Tex::alloc();
        let dir = scratch();
        let f = dir.join("x.tfm");
        std::fs::write(&f, b"\x12\x34").unwrap();
        t.set_name_of_file(&bytes(&f));
        assert!(t.b_open_in(TFM_FILE));
        assert_eq!(t.tfm_temp, 0x12);
        assert_eq!(t.getc(TFM_FILE), 0x34);
        assert_eq!(t.getc(TFM_FILE), -1);
        t.b_close(TFM_FILE);
        let e = dir.join("empty.tfm");
        std::fs::write(&e, b"").unwrap();
        t.set_name_of_file(&bytes(&e));
        assert!(t.b_open_in(TFM_FILE));
        assert_eq!(t.tfm_temp, -1);
        t.b_close(TFM_FILE);
        // Other binary opens read nothing.
        t.tfm_temp = 7;
        let v = dir.join("x.vf");
        std::fs::write(&v, b"\x12\x34").unwrap();
        t.set_name_of_file(&bytes(&v));
        assert!(t.vf_b_open_in(VF_FILE));
        assert_eq!(t.tfm_temp, 7);
        assert_eq!(t.getc(VF_FILE), 0x12);
        t.b_close(VF_FILE);
        std::fs::remove_dir_all(&dir).unwrap();
        Tex::dealloc(t);
    }

    #[test]
    fn output_directory_comes_first_for_input_and_output() {
        let t = Tex::alloc();
        let dir = scratch();
        let d = bytes(&dir);
        t.host.world.output_directory = Some(d.clone());
        t.set_name_of_file(b"made.tex");
        assert!(t.a_open_out(write_file(1)));
        let full = [&d[..], b"/made.tex"].concat();
        assert_eq!(t.name_of_file_bytes(), full, "the name becomes what was opened");
        t.write_file_char(1, b'z' as i32);
        t.write_file_ln(1);
        t.a_close(write_file(1));
        t.set_name_of_file(b"made.tex");
        t.tex_input_type = 1;
        assert!(t.a_open_in(input_file(2), KPSE_TEX_FORMAT));
        assert_eq!(t.name_of_file_bytes(), full);
        assert_eq!(t.host.full_name_of_file.as_deref(), Some(&full[..]));
        t.a_close(input_file(2));
        // A directory there is not a file, and the search then finds nothing.
        std::fs::create_dir_all(dir.join("adir")).unwrap();
        t.set_name_of_file(b"adir");
        assert!(!t.a_open_in(input_file(2), KPSE_TEX_FORMAT));
        assert_eq!(t.host.full_name_of_file, None);
        std::fs::remove_dir_all(&dir).unwrap();
        Tex::dealloc(t);
    }

    #[test]
    fn the_recorder_follows_openclose() {
        let t = Tex::alloc();
        let dir = scratch();
        let d = bytes(&dir);
        t.host.world.output_directory = Some(d.clone());
        t.host.world.recorder_enabled = true;
        // What kpathsea read earlier does not matter here: only the lines of this test are looked at.
        t.set_name_of_file(b"rec.log");
        assert!(t.a_open_out(LOG_FILE));
        t.a_close(LOG_FILE);
        t.host.world.recorder_change_filename(b"rec.fls");
        t.host.world.recorder_record_input(b"some/input.tex");
        t.host.world.recorder_finish();
        let fls = String::from_utf8(std::fs::read(dir.join("rec.fls")).unwrap()).unwrap();
        let mut lines = fls.lines();
        assert!(lines.next().unwrap().starts_with("PWD "));
        let rest: Vec<&str> = lines.filter(|l| l.ends_with("rec.log") || l.ends_with("input.tex")).collect();
        assert_eq!(rest, vec![format!("OUTPUT {}/rec.log", dir.display()).as_str(), "INPUT some/input.tex"]);
        std::fs::remove_dir_all(&dir).unwrap();
        Tex::dealloc(t);
    }

    #[test]
    fn a_full_line_does_not_fit_and_a_shorter_one_does() {
        // The line that does not fit ends the process, so only the one that does is tried here.
        let t = Tex::alloc();
        for i in 0..256 {
            t.xord[i] = i as u8;
        }
        t.first = 1;
        t.buf_size = 6;
        let dir = scratch();
        let f = dir.join("line.tex");
        std::fs::write(&f, b"abcd\n").unwrap();
        t.set_name_of_file(&bytes(&f));
        assert!(t.a_open_in(input_file(1), KPSE_TEX_FORMAT));
        assert!(t.input_ln(input_file(1), true));
        assert_eq!(t.last, 5);
        t.a_close(input_file(1));
        std::fs::remove_dir_all(&dir).unwrap();
        Tex::dealloc(t);
    }

    #[test]
    fn first_line_loses_only_trailing_blanks_and_terminators() {
        let t = Tex::alloc();
        for i in 0..256 {
            t.xord[i] = i as u8;
        }
        t.first = 1;
        t.buf_size = 100;
        t.host.command_line = b"a\tb\t \r\n  ".to_vec();
        t.t_open_in();
        assert_eq!(t.buffer.range(t.first, t.last), b"a\tb\t");
        // Only once.
        t.t_open_in();
        assert_eq!(t.last, t.first);
        Tex::dealloc(t);
    }

    /// A close of what was never finished leaves the empty file `b_open_out` made, as on the oracle, and the bytes in
    /// the chunk list do not reach it.  Only `remove_pdffile` makes the file go.
    #[test]
    fn an_unfinished_pdf_stays_empty_until_removed() {
        let t = Tex::alloc();
        let dir = scratch();
        let f = dir.join("o.pdf");
        t.set_name_of_file(&bytes(&f));
        assert!(t.b_open_out(PDF_FILE));
        assert!(f.exists());
        t.pdf_out_file().unwrap().write(b"never published");
        t.b_close(PDF_FILE);
        assert_eq!(std::fs::read(&f).unwrap(), b"");
        t.set_name_of_file(&bytes(&f));
        assert!(t.b_open_out(PDF_FILE));
        t.pdf_out_file().unwrap().write(b"never published");
        t.pdf_close_and_remove();
        assert!(!f.exists());
        // Finished, it stays through the close.
        t.set_name_of_file(&bytes(&f));
        assert!(t.b_open_out(PDF_FILE));
        t.pdf_out_file().unwrap().write(b"published");
        t.pdf_out_file().unwrap().finish().unwrap();
        t.b_close(PDF_FILE);
        assert_eq!(std::fs::read(&f).unwrap(), b"published");
        std::fs::remove_dir_all(&dir).unwrap();
        Tex::dealloc(t);
    }

    #[test]
    fn pdf_patches_by_offset_and_publishes() {
        let dir = scratch();
        let f = dir.join("o.pdf");
        let mut p = PdfOut::new(&bytes(&f));
        p.write(b"0123456789");
        let at = p.offset();
        p.write(b"          ");
        p.patch(at as u64, b"42");
        p.finish().unwrap();
        assert_eq!(std::fs::read(&f).unwrap(), b"012345678942        ");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Every place of either terminator in data up to 80 bytes long, after bytes one bit or the high bit away from them, and a second
    /// terminator after the first: both searches against a plain one.  The eight-byte search is the one on other machines.
    #[test]
    fn host_line_end_finds_the_first_terminator() {
        let naive = |d: &[u8]| d.iter().position(|&c| c == b'\n' || c == b'\r').unwrap_or(d.len());
        for fill in [b'a', b'\n' ^ 0x80, b'\r' ^ 0x80, b'\n' ^ 1, b'\r' ^ 1, b'\n' ^ 0x10, 0xff, 0] {
            for len in 0..80 {
                let mut d = vec![fill; len];
                assert_eq!(host_line_end(&d), len, "fill {fill:#x} len {len}");
                assert_eq!(host_line_end_words(&d), len, "fill {fill:#x} len {len}");
                for at in 0..len {
                    for t in [b'\n', b'\r'] {
                        d[at] = t;
                        if at + 3 < len {
                            d[at + 3] = b'\n' + b'\r' - t;
                        }
                        assert_eq!(host_line_end(&d), naive(&d), "fill {fill:#x} len {len} at {at}");
                        assert_eq!(host_line_end_words(&d), naive(&d), "fill {fill:#x} len {len} at {at}");
                        d.fill(fill);
                    }
                }
            }
        }
    }

    /// `input_ln` leaves a line as it is while `xord` is the identity, as §24 has it, and applies `xord` once it moves a byte, and in
    /// a zeroed image, which has not been through §24.
    #[test]
    fn input_ln_applies_xord_unless_it_is_the_identity() {
        let t = Tex::alloc();
        t.first = 1;
        t.buf_size = 1000;
        let dir = scratch();
        let f = dir.join("a.tex");
        std::fs::write(&f, b"abc\nabc\nabc\n").unwrap();
        t.set_name_of_file(&bytes(&f));
        assert!(t.a_open_in(input_file(1), KPSE_TEX_FORMAT));
        assert!(!t.v_print.xord_identity);
        assert!(t.input_ln(input_file(1), true));
        assert_eq!(t.buffer.range(t.first, t.last), b"\0\0\0", "a zeroed xord sends every byte to 0");
        t.print_init_key_variables_to_1571();
        assert!(t.v_print.xord_identity, "§24 leaves the identity");
        assert!(t.input_ln(input_file(1), true));
        assert_eq!(t.buffer.range(t.first, t.last), b"abc");
        t.xord[b'b' as i32] = b'x';
        t.xord_changed();
        assert!(!t.v_print.xord_identity);
        assert!(t.input_ln(input_file(1), true));
        assert_eq!(t.buffer.range(t.first, t.last), b"axc");
        std::fs::remove_dir_all(&dir).unwrap();
        Tex::dealloc(t);
    }

    #[test]
    fn input_ln_handles_terminators_and_trailing_spaces() {
        let t = Tex::alloc();
        for i in 0..256 {
            t.xord[i] = i as u8;
        }
        t.first = 1;
        t.buf_size = 1000;
        let dir = scratch();
        let f = dir.join("a.tex");
        std::fs::write(&f, b"one  \r\ntwo\rthree\n\nlast").unwrap();
        t.set_name_of_file(&bytes(&f));
        assert!(t.a_open_in(input_file(1), KPSE_TEX_FORMAT));
        let mut lines = Vec::new();
        while t.input_ln(input_file(1), true) {
            lines.push(t.buffer.range(t.first, t.last).to_vec());
        }
        assert_eq!(lines, vec![&b"one"[..], b"two", b"three", b"", b"last"]);
        assert!(t.feof(input_file(1)));
        std::fs::remove_dir_all(&dir).unwrap();
        Tex::dealloc(t);
    }

    /// A FIFO in a directory of its own, for a test that writes to it from a thread.  Not on Windows, which has no `mkfifo`.
    fn fifo(name: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let dir = scratch().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("lines.fifo");
        assert!(std::process::Command::new("mkfifo").arg(&path).status().unwrap().success());
        (dir, path)
    }

    /// What is not a regular file is read a line at a time, as `input_line` reads it: the writer of a FIFO sends the second line only once the first is in,
    /// and a CR at the end of what has come is looked at again with what follows it.  A reader that waited for the end would have the rest after 10 s.
    #[test]
    fn a_fifo_is_read_a_line_at_a_time() {
        if platform::DOSISH {
            return;
        }
        let t = Tex::alloc();
        for i in 0..256 {
            t.xord[i] = i as u8;
        }
        t.first = 1;
        t.buf_size = 1000;
        let (dir, path) = fifo("fifo-lines");
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let to = path.clone();
        let writer = std::thread::spawn(move || {
            let mut w = std::fs::OpenOptions::new().write(true).open(&to).unwrap();
            w.write_all(b"one\n").unwrap();
            let in_time = wait.recv_timeout(std::time::Duration::from_secs(10)).is_ok();
            w.write_all(b"two\r").unwrap();
            std::thread::sleep(std::time::Duration::from_millis(50));
            w.write_all(b"\nthree").unwrap();
            in_time
        });
        t.set_name_of_file(&bytes(&path));
        assert!(t.a_open_in(input_file(1), KPSE_TEX_FORMAT));
        assert!(t.input_ln(input_file(1), true));
        assert_eq!(t.buffer.range(t.first, t.last), b"one");
        // A writer that has given up waiting has ended, and the assertion below says so.
        let _ = go.send(());
        let mut lines = Vec::new();
        while t.input_ln(input_file(1), true) {
            lines.push(t.buffer.range(t.first, t.last).to_vec());
        }
        assert_eq!(lines, vec![&b"two"[..], b"three"]);
        assert!(t.feof(input_file(1)));
        assert!(writer.join().unwrap(), "the first line came before the writer had ended");
        std::fs::remove_dir_all(&dir).unwrap();
        Tex::dealloc(t);
    }

    /// A line of a FIFO that does not end is read as far as the buffer goes, as `input_line` reads it, and no further: then it is too long.
    #[test]
    fn a_fifo_line_is_read_as_far_as_the_buffer() {
        if platform::DOSISH {
            return;
        }
        let (dir, path) = fifo("fifo-long");
        let to = path.clone();
        let writer = std::thread::spawn(move || {
            let mut w = std::fs::OpenOptions::new().write(true).open(&to).unwrap();
            // Until the reader lets go of it: the pipe holds less than this.
            let _ = w.write_all(&[b'x'; 4 * DEVICE_PIECE]);
        });
        let mut i = InFile { path: bytes(&path), data: Vec::new(), pos: 0, more: Some(std::fs::File::open(&path).unwrap()) };
        i.fill_line(1000);
        assert!(i.data.len() >= 1000 && i.data.len() < 3 * DEVICE_PIECE, "{} bytes", i.data.len());
        assert_eq!(host_line_end(&i.data), i.data.len());
        assert!(i.more.is_some(), "the line has not been read to its end");
        drop(i);
        writer.join().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A read of a whole file takes what is not a regular file only up to [`DEVICE_READ_MAX`]: `\\pdfximage`, a map file and `\\pdfobj file` of
    /// `/dev/zero` then say what pdfTeX says, which reads them into buffers smaller than that.  `\\input` reads it as it is asked for.
    #[test]
    fn a_whole_read_of_a_device_stops() {
        if platform::DOSISH {
            return;
        }
        let (dir, path) = fifo("fifo-whole");
        let to = path.clone();
        let writer = std::thread::spawn(move || {
            let mut w = std::fs::OpenOptions::new().write(true).open(&to).unwrap();
            let piece = vec![7u8; 1 << 20];
            for _ in 0..(DEVICE_READ_MAX >> 20) + 1 {
                if w.write_all(&piece).is_err() {
                    break;
                }
            }
        });
        let mut w = World::new();
        let data = w.read(&bytes(&path)).unwrap();
        assert_eq!(data.len() as u64, DEVICE_READ_MAX);
        drop(data);
        writer.join().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `nul` on Windows opens and has no metadata.  It is a device, empty, for a whole read and for `\\input`, as fopen and getc have it there.
    #[test]
    fn nul_on_windows_is_an_empty_device() {
        if !platform::DOSISH {
            return;
        }
        let mut w = World::new();
        assert_eq!(w.read(b"nul").as_deref(), Some(&b""[..]));
        assert!(matches!(open_file(b"nul", true), Some(Opened::Stream(_))));
    }

    /// The cases of `input_line`'s `#ifdef WIN32`.
    #[test]
    fn what_is_a_byte_order_mark_on_windows() {
        assert_eq!(byte_order_mark(b"\xef\xbb\xbf\\relax"), 3);
        assert_eq!(byte_order_mark(b"\xef\xbb\xbf\n"), 3);
        assert_eq!(byte_order_mark(b"\xef\xbb\xbf"), 0, "there is no fourth byte");
        assert_eq!(byte_order_mark(b"\xef\xbb\xbf\x7f"), 0);
        assert_eq!(byte_order_mark(b"\xef\xbb\xbf\xc3\xa9"), 0, "not ASCII");
        assert_eq!(byte_order_mark(b"\xff\xfea"), 2);
        assert_eq!(byte_order_mark(b"\xfe\xffa"), 2);
        assert_eq!(byte_order_mark(b"\xff\xfe"), 2);
        assert_eq!(byte_order_mark(b"\xff\xffa"), 0);
        assert_eq!(byte_order_mark(b"\xef\xbba"), 0);
        assert_eq!(byte_order_mark(b"\xef"), 0);
        assert_eq!(byte_order_mark(b"\\relax"), 0);
        assert_eq!(byte_order_mark(b""), 0);
    }

    #[test]
    fn output_routes_through_host() {
        let t = Tex::alloc();
        let dir = scratch();
        let f = dir.join("o.log");
        t.set_name_of_file(&bytes(&f));
        t.host.journal_outputs = true;
        assert!(t.a_open_out(LOG_FILE));
        t.wlog_s(b"abc");
        t.wlog_char(b'd' as i32);
        t.wlog_cr();
        match &t.host.files[LOG_FILE as usize] {
            Slot::Out(o) => {
                assert_eq!(o.total, 5);
                assert_eq!(o.journal.as_deref(), Some(&b"abcd\n"[..]));
            }
            _ => panic!("log not open"),
        }
        t.a_close(LOG_FILE);
        assert_eq!(std::fs::read(&f).unwrap(), b"abcd\n");
        std::fs::remove_dir_all(&dir).unwrap();
        Tex::dealloc(t);
    }

    #[test]
    fn section_table_is_consistent() {
        let mut v: Vec<&PodSection> = POD_SECTIONS.iter().collect();
        assert_eq!(v[0].name, "prefix");
        v.sort_by_key(|s| s.offset);
        let host_at = core::mem::offset_of!(Tex, host);
        let mut end = 0usize;
        for s in v.iter() {
            // mem appears twice, as mem_lo and mem_hi over one array.
            if s.name == "mem_hi" {
                continue;
            }
            assert!(s.offset >= end, "{} overlaps its predecessor", s.name);
            assert!(s.offset - end < 4096, "gap before {}", s.name);
            end = s.offset + s.elem_size * s.cap;
        }
        assert!(end <= host_at);
        assert!(host_at - end < 4096, "the table misses the end of the image");
        let t = Tex::alloc();
        t.toks_init();
        for s in POD_SECTIONS {
            let (a, b) = (s.live)(t);
            assert!(a <= b || s.name == "mem_hi", "{}: live range {}..{}", s.name, a, b);
            assert!(b <= s.cap, "{}: live range ends past capacity: {} > {}", s.name, b, s.cap);
        }
        Tex::dealloc(t);
    }

    /// A hint to the system, which must leave what is in those pages as it was, and the rest zero.
    #[test]
    fn collapsing_the_hot_chunks_changes_no_byte() {
        let t = Tex::alloc();
        let top = crate::consts::MEM_MAX;
        t.cur_chr = 1234;
        t.eqtb[7].set_rh(5678);
        t.mem[1].set_rh(91011);
        t.mem[top].set_rh(121314);
        t.char_base[3] = 151617;
        t.image_collapse_hot();
        assert_eq!((t.cur_chr, t.eqtb[7].rh(), t.mem[1].rh(), t.mem[top].rh(), t.char_base[3]), (1234, 5678, 91011, 121314, 151617));
        assert_eq!((t.eqtb[8].rh(), t.mem[2].rh(), t.mem[top - 1].rh(), t.char_base[4]), (0, 0, 0, 0));
        Tex::dealloc(t);
    }

    /// A format load must not touch what §1517 has already set up: docs/PORTING.md, image.rs.
    #[test]
    fn format_sections_leave_the_live_state_alone() {
        let in_format = |name: &str| POD_SECTIONS.iter().find(|s| s.name == name).unwrap().in_format;
        for live in ["prefix", "buffer", "input_stack", "nest", "save_stack", "param_stack", "tb", "tx", "name_of_file", "dvi_buf", "pdf_os_buf", "dest_names", "xeq_level", "font_used", "pdf_font_type", "pdf_char_used"] {
            assert!(!in_format(live), "{} is live during §1517 or set up by it, so a format must not hold it", live);
        }
        for dumped in ["eqtb", "toks", "hash", "hash_tab", "mem_lo", "mem_hi", "str_pool", "str_start", "font_info", "font_glue", "hyf_next", "hyph_list", "trie_trc", "pdf_mem", "obj_tab", "arena"] {
            assert!(in_format(dumped), "{} is dumped by §1485-1507, or replaces what is", dumped);
        }
    }
}
