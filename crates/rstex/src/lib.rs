//! `rstex` CLI driver: web2c-compatible `parse_options` / `maininit`, checkpoint restoration, and `--until-stable`.
#![deny(unsafe_code)]

pub mod autofmt;
pub mod check_tree;
mod stable;

use rstex_engine::checkpoint::Restored;
use rstex_engine::consts::*;
use rstex_engine::platform;
use rstex_engine::session;
use rstex_engine::state::Tex;

pub const ENGINE_STACK: usize = 1 << 30;
const DUMP_EXT: &[u8] = b".fmt";
const INI_PROGRAM: &[u8] = b"pdfinitex";
const VIR_PROGRAM: &[u8] = b"pdfvirtex";
const SYNCTEX_NO_OPTION: i32 = i32::MAX;
const IN_PROCESS_PASS_LIMIT: u32 = 5;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum HasArg { No, Required, Optional }
use HasArg::*;

const LONG_OPTIONS: &[(&str, HasArg)] = &[
    ("fmt", Required), ("efmt", Required), ("cnf-line", Required), ("help", No), ("ini", No),
    ("interaction", Required), ("halt-on-error", No), ("kpathsea-debug", Required), ("progname", Required),
    ("recorder", No), ("version", No), ("ipc", No), ("ipc-start", No), ("mltex", No), ("enc", No), ("etex", No),
    ("output-comment", Required), ("draftmode", No), ("output-format", Required), ("shell-escape", No),
    ("no-shell-escape", No), ("enable-write18", No), ("disable-write18", No), ("shell-restricted", No),
    ("debug-format", No), ("src-specials", Optional), ("synctex", Required), ("file-line-error-style", No),
    ("no-file-line-error-style", No), ("file-line-error", No), ("no-file-line-error", No), ("jobname", Required),
    ("output-directory", Required), ("parse-first-line", No), ("no-parse-first-line", No),
    ("translate-file", Required), ("default-translate-file", Required), ("8bit", No),
    ("mktex", Required), ("no-mktex", Required),
];

#[derive(Debug, Default, Clone, PartialEq, Eq, Hash)]
struct Options {
    invocation: Vec<u8>,
    argv1: Option<Vec<u8>>,
    ini_version: bool,
    etex_p: bool,
    halt_on_error: bool,
    recorder_enabled: bool,
    debug_format_file: bool,
    shellenabledp: i32,
    restrictedshell: bool,
    file_line_error_style: i32,
    parse_first_line: i32,
    eight_bit: bool,
    user_progname: Option<Vec<u8>>,
    user_cnf_lines: Vec<Vec<u8>>,
    mktex_options: Vec<(Vec<u8>, bool)>,
    c_job_name: Option<Vec<u8>>,
    dump_name: Option<Vec<u8>>,
    dump_option: bool,
    dump_line: bool,
    output_directory: Option<Vec<u8>>,
    output_comment: Option<Vec<u8>>,
    pdf_output_option: i32,
    pdf_output_value: i32,
    pdf_draftmode_option: i32,
    pdf_draftmode_value: i32,
    translate_filename: Option<Vec<u8>>,
    default_translate_filename: Option<Vec<u8>>,
    interaction_option: i32,
    synctexoption: i32,
    no_snapshot: bool,
    no_commute: bool,
    no_share: bool,
    native_font: i32,
    case_memo: i32,
    commute_report: bool,
    commute_report_names: bool,
    until_stable: stable::UntilStable,
    rest: Vec<Vec<u8>>,
    messages: Vec<Vec<u8>>,
}

#[derive(Debug, PartialEq, Eq)]
enum Stop { Print(Vec<u8>), Fail(Vec<u8>) }

fn msg(parts: &[&[u8]]) -> Vec<u8> { let mut m = parts.concat(); m.push(b'\n'); m }
fn warning(parts: &[&[u8]]) -> Vec<u8> { [b"warning: ", &parts.concat()[..], b".\n"].concat() }

fn normalize_quotes(name: &[u8], mesg: &[u8]) -> Result<Vec<u8>, Vec<u8>> {
    let must_quote = name.contains(&b' ');
    let (mut quoted, mut ret) = (false, Vec::with_capacity(name.len() + 2));
    if must_quote { ret.push(b'"'); }
    for &q in name {
        if q == b'"' { quoted = !quoted; } else { ret.push(q); }
    }
    if must_quote { ret.push(b'"'); }
    if quoted { return Err(msg(&[b"! Unbalanced quotes in ", mesg, b" ", name])); }
    Ok(ret)
}

fn getopt_step<'a>(args: &'a [Vec<u8>], optind: &mut usize, o: &mut Options) -> Option<(&'static str, Option<&'a [u8]>)> {
    let arg = &args[*optind];
    let dashes: &[u8] = if arg.starts_with(b"--") { b"--" } else { b"-" };
    let body = &arg[dashes.len()..];
    let eq = body.iter().position(|&c| c == b'=');
    let name = &body[..eq.unwrap_or(body.len())];
    let prog = o.invocation.clone();
    *optind += 1;
    let mut found = LONG_OPTIONS.iter().find(|(n, _)| n.as_bytes() == name);
    if found.is_none() {
        let matches: Vec<_> = LONG_OPTIONS.iter().filter(|(n, _)| n.as_bytes().starts_with(name)).collect();
        found = matches.first().copied();
        if matches.len() > 1 {
            if !platform::GLIBC_GETOPT {
                o.messages.push(msg(&[&prog, b": option `", arg, b"' is ambiguous"]));
                return None;
            }
            let mut m = [&prog[..], b": option '", dashes, body, b"' is ambiguous; possibilities:"].concat();
            for (n, _) in matches { m.extend_from_slice(&[b" '", dashes, n.as_bytes(), b"'"].concat()); }
            m.push(b'\n');
            o.messages.push(m);
            return None;
        }
    }
    let Some(&(opt, has_arg)) = found else {
        let open: &[u8] = if platform::GLIBC_GETOPT { b": unrecognized option '" } else { b": unrecognized option `" };
        o.messages.push(msg(&[&prog, open, dashes, body, b"'"]));
        return None;
    };
    let mut value: Option<&[u8]> = None;
    if let Some(e) = eq {
        if has_arg == No {
            let open: &[u8] = if platform::GLIBC_GETOPT { b": option '" } else { b": option `" };
            o.messages.push(msg(&[&prog, open, dashes, opt.as_bytes(), b"' doesn't allow an argument"]));
            return None;
        }
        value = Some(&body[e + 1..]);
    } else if has_arg == Required {
        if *optind < args.len() {
            value = Some(&args[*optind]);
            *optind += 1;
        } else {
            let m: &[&[u8]] = if platform::GLIBC_GETOPT {
                &[&prog, b": option '", dashes, opt.as_bytes(), b"' requires an argument"]
            } else {
                &[&prog, b": option `", arg, b"' requires an argument"]
            };
            o.messages.push(msg(m));
            return None;
        }
    }
    Some((opt, value))
}

fn dropped(o: &mut Options, what: &[u8]) { o.messages.push(warning(&[what, b" is not supported; ignoring it"])); }

fn invocation_of(argv0: &[u8], dos: bool) -> Vec<u8> {
    if !dos { return argv0.to_vec(); }
    let base = rstex_kpse::names::xbasename_g::<true>(argv0);
    match base.len().checked_sub(4) {
        Some(n) if base[n..].eq_ignore_ascii_case(b".exe") => base[..n].to_vec(),
        _ => base.to_vec(),
    }
}

fn turn_backslashes(a: &mut [u8]) {
    if a.len() > 2 && a[0].is_ascii_alphabetic() && a[1] == b':' && a[2] == b'\\' && platform::is_absolute(a) {
        for c in a.iter_mut().filter(|c| **c == b'\\') { *c = b'/'; }
    }
}

fn parse_options(args: &[Vec<u8>]) -> Result<Options, Stop> {
    let mut o = Options {
        invocation: args.first().map_or_else(|| b"rstex".to_vec(), |a| invocation_of(a, platform::DOSISH)),
        argv1: args.iter().skip(1).find(|a| !stable::is_option(a)).cloned(),
        interaction_option: UNSPECIFIED_MODE,
        synctexoption: SYNCTEX_NO_OPTION,
        native_font: 1,
        case_memo: 1,
        ..Options::default()
    };
    let mut optind = 1;
    while optind < args.len() {
        let arg = &args[optind];
        if arg.first() != Some(&b'-') || arg.len() == 1 { break; }
        if arg == b"--" { optind += 1; break; }
        match arg.as_slice() {
            b"--no-snapshot" | b"-no-snapshot" => { o.no_snapshot = true; optind += 1; continue; }
            b"--no-commute" | b"-no-commute" => { o.no_commute = true; optind += 1; continue; }
            b"--commute-report" | b"-commute-report" => { o.commute_report = true; optind += 1; continue; }
            b"--commute-report=names" => { o.commute_report = true; o.commute_report_names = true; optind += 1; continue; }
            _ if stable::is_option(arg) => {
                if let Some(name) = arg.strip_prefix(stable::NAME) { o.invocation = name.to_vec(); }
                stable::take_option(arg, &mut o.until_stable).map_err(Stop::Fail)?;
                optind += 1;
                continue;
            }
            _ => {}
        }
        let Some((opt, value)) = getopt_step(args, &mut optind, &mut o) else { continue };
        let v = value.unwrap_or(b"");
        match opt {
            "ini" => o.ini_version = true,
            "etex" => o.etex_p = true,
            "halt-on-error" => o.halt_on_error = true,
            "recorder" => o.recorder_enabled = true,
            "debug-format" => o.debug_format_file = true,
            "shell-escape" | "enable-write18" => o.shellenabledp = 1,
            "no-shell-escape" | "disable-write18" => o.shellenabledp = -1,
            "shell-restricted" => { o.shellenabledp = 1; o.restrictedshell = true; }
            "file-line-error-style" | "file-line-error" => o.file_line_error_style = 1,
            "no-file-line-error-style" | "no-file-line-error" => o.file_line_error_style = -1,
            "parse-first-line" => o.parse_first_line = 1,
            "no-parse-first-line" => o.parse_first_line = -1,
            "8bit" => o.eight_bit = true,
            "kpathsea-debug" => {}
            "progname" => o.user_progname = Some(v.to_vec()),
            "cnf-line" => o.user_cnf_lines.push(v.to_vec()),
            "jobname" => o.c_job_name = Some(normalize_quotes(v, b"jobname").map_err(Stop::Fail)?),
            "fmt" | "efmt" => { o.dump_name = Some(v.to_vec()); o.dump_option = true; }
            "output-directory" => o.output_directory = Some(v.to_vec()),
            "output-comment" => {
                if v.len() < 256 {
                    o.output_comment = Some(v.to_vec());
                } else {
                    o.messages.push(warning(&[b"Comment truncated to 255 characters from ", v.len().to_string().as_bytes(), b". (", v, b")"]));
                    o.output_comment = Some(v[..255].to_vec());
                }
            }
            "output-format" => {
                o.pdf_output_option = 1;
                if v == b"dvi" { o.pdf_output_value = 0; }
                else if v == b"pdf" { o.pdf_output_value = 2; }
                else {
                    o.messages.push(warning(&[b"Ignoring unknown value `", v, b"' for --output-format"]));
                    o.pdf_output_option = 0;
                }
            }
            "draftmode" => { o.pdf_draftmode_option = 1; o.pdf_draftmode_value = 1; }
            "translate-file" => o.translate_filename = Some(v.to_vec()),
            "default-translate-file" => o.default_translate_filename = Some(v.to_vec()),
            "interaction" => match v {
                b"batchmode" => o.interaction_option = BATCH_MODE,
                b"nonstopmode" => o.interaction_option = NONSTOP_MODE,
                b"scrollmode" => o.interaction_option = SCROLL_MODE,
                b"errorstopmode" => o.interaction_option = ERROR_STOP_MODE,
                _ => o.messages.push(warning(&[b"Ignoring unknown argument `", v, b"' to --interaction"])),
            },
            "synctex" => o.synctexoption = strtol0(v),
            "help" => return Err(Stop::Print(usage())),
            "version" => return Err(Stop::Print(version())),
            "mltex" => dropped(&mut o, b"-mltex"),
            "enc" => dropped(&mut o, b"-enc"),
            "ipc" | "ipc-start" => dropped(&mut o, b"-ipc"),
            "src-specials" => dropped(&mut o, b"-src-specials"),
            "mktex" => o.mktex_options.push((v.to_vec(), true)),
            "no-mktex" => o.mktex_options.push((v.to_vec(), false)),
            _ => unreachable!("every name in LONG_OPTIONS has an arm"),
        }
    }
    o.rest = args[optind.min(args.len())..].to_vec();
    Ok(o)
}

fn strtol0(s: &[u8]) -> i32 {
    let s = std::str::from_utf8(s).unwrap_or("").trim_start();
    let (neg, s) = match s.strip_prefix('-') { Some(r) => (true, r), None => (false, s.strip_prefix('+').unwrap_or(s)) };
    let (radix, digits) = match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        Some(r) => (16, r),
        None if s.starts_with('0') => (8, s),
        None => (10, s),
    };
    let end = digits.find(|c: char| !c.is_digit(radix)).unwrap_or(digits.len());
    let n = i64::from_str_radix(&digits[..end], radix).unwrap_or(0);
    (if neg { -n } else { n }).clamp(i32::MIN as i64, i32::MAX as i64) as i32
}

fn usage() -> Vec<u8> {
    b"Usage: rstex [OPTION]... [TEXNAME[.tex]] [COMMANDS]
   or: rstex [OPTION]... \\FIRST-LINE
   or: rstex [OPTION]... &FMT ARGS
  Run a pdfTeX-compatible engine on TEXNAME, usually creating TEXNAME.pdf.
  Options may start with one dash or two, and be shortened to any unique prefix.

-cnf-line=STRING        parse STRING as a configuration file line
-draftmode              switch on draft mode (generates no output PDF)
-enc, -ipc, -mltex, -src-specials   accepted and ignored: not supported
-etex                   enable e-TeX extensions
[-no]-file-line-error   disable/enable file:line:error style messages
-fmt=FMTNAME            use FMTNAME instead of program name or a %& line
-halt-on-error          stop processing at the first error
-help                   display this help and exit
-ini                    be pdfinitex, for dumping formats
-interaction=STRING     set interaction mode (STRING=batchmode/nonstopmode/
                          scrollmode/errorstopmode)
-jobname=STRING         set the job name to STRING
-kpathsea-debug=NUMBER  accepted and ignored
-output-comment=STRING  use STRING for DVI file comment instead of date
-output-directory=DIR   use existing DIR as the directory to write files in
-output-format=FORMAT   use FORMAT for job output; FORMAT is `dvi' or `pdf'
[-no]-parse-first-line  disable/enable parsing of first line of input file
-no-snapshot            do not restore or write a preamble checkpoint or page records,
                          or take anything from the last PDF
-no-commute             run real PGF for every tikzcd
-commute-report         say in the log what became of each tikzcd
-check-tree             as the first option: say whether this TeX tree is one that
                          the fast paths know, and what to do if not, and exit
-progname=STRING        set program (and fmt) name to STRING
-recorder               enable filename recorder
[-no]-shell-escape      disable/enable \\write18{SHELL COMMAND}
-shell-restricted       enable restricted \\write18
-synctex=NUMBER         generate SyncTeX data for previewers
-translate-file=TCXNAME use the TCX file TCXNAME; only cp227 is supported
-until-stable           run passes until the side files a pass reads stop changing;
                          status 10 and a line on stderr if bibtex, biber or
                          makeindex must run, 11 if -max-passes is reached
-max-passes=N           the most passes -until-stable runs, by default 5
-8bit                   make all characters printable by default
-version                output version information and exit
".to_vec()
}

fn version() -> Vec<u8> {
    format!("rstex {}\nCompatible with {}\n", env!("CARGO_PKG_VERSION"), String::from_utf8_lossy(&BANNER[8..])).into_bytes()
}

fn set_program_name(invocation: &[u8], progname: &[u8]) {
    let own = if platform::DOSISH { platform::own_file_name() } else { None };
    rstex_kpse::with_global(|k| { k.set_invocation_name(own.as_deref().unwrap_or(invocation)); k.set_program_name(progname); });
}

fn find_fmt(name: &[u8]) -> Option<Vec<u8>> {
    if let Some(f) = rstex_kpse::find_file(name, rstex_kpse::KPSE_FMT_FORMAT, false) {
        std::fs::File::open(platform::path_from_bytes(&f)).ok()?;
        return Some(f);
    }
    autofmt::can_build(name.strip_suffix(b".fmt")?).then(|| name.to_vec())
}

fn first_line(path: &[u8]) -> Option<Vec<u8>> {
    use std::io::BufRead;
    let f = std::fs::File::open(platform::path_from_bytes(path)).ok()?;
    let mut line = Vec::new();
    std::io::BufReader::new(f).read_until(b'\n', &mut line).ok()?;
    line.truncate(line.iter().position(|&c| c == b'\n' || c == b'\r').unwrap_or(line.len()));
    Some(line)
}

fn yesno(var: &[u8]) -> bool {
    matches!(rstex_kpse::var_value(var).as_deref().and_then(|v| v.first()), Some(b't' | b'y' | b'1'))
}

fn program_basename(invocation: &[u8]) -> Vec<u8> {
    rstex_kpse::names::remove_suffix(rstex_kpse::names::xbasename(invocation)).to_vec()
}

#[derive(Debug, PartialEq, Eq, Hash)]
struct Init {
    program_name: Vec<u8>,
    dump_name: Vec<u8>,
    format_default: Vec<u8>,
    format_default_length: i32,
    own_formats: Vec<(Vec<u8>, Option<Vec<u8>>)>,
    file_line_error_style_p: bool,
    parse_first_line_p: bool,
    output_comment: Option<Vec<u8>>,
    shellenabledp: bool,
    restrictedshell: bool,
    command_line: Vec<u8>,
}

fn maininit(o: &mut Options, cached_own_formats: Option<&[(Vec<u8>, Option<Vec<u8>>)]>) -> Result<Init, Stop> {
    if let Some(dir) = &o.output_directory { rstex_kpse::set_var(b"TEXMF_OUTPUT_DIRECTORY", dir); }
    else if let Some(dir) = platform::env_var(b"TEXMF_OUTPUT_DIRECTORY") { o.output_directory = Some(dir); }
    if o.until_stable.on { if let Some(dir) = &o.output_directory { stable::search_paths(dir); } }
    if o.user_progname.is_none() { o.user_progname = o.dump_name.clone(); }
    let mut program_name = match &o.user_progname {
        Some(p) => p.clone(),
        None => {
            let b = program_basename(&o.invocation);
            if rstex_kpse::names::file_str_eq(&b, b"rstex") { b"pdftex".to_vec() } else { b }
        }
    };
    set_program_name(&o.invocation, &program_name);
    for (fmt, value) in &o.mktex_options { rstex_kpse::maketex_option(fmt, *value); }
    for l in &o.user_cnf_lines { rstex_kpse::cnf_line_env_progname(l); }
    if let Some(last) = o.rest.last_mut() { turn_backslashes(last); }
    let mut main_input_file = None;
    if let Some(mut a) = o.rest.first().cloned().filter(|a| !matches!(a.first(), Some(b'&' | b'\\'))) {
        turn_backslashes(&mut a);
        let name = normalize_quotes(&a, b"argument").map_err(Stop::Fail)?;
        let unquoted = if name.first() == Some(&b'"') { &name[1..name.len() - 1] } else { &name[..] };
        main_input_file = rstex_kpse::find_file(unquoted, rstex_kpse::KPSE_TEX_FORMAT, false);
        o.rest[0] = name;
    }
    if main_input_file.is_none() && platform::DOSISH {
        if let Some(last) = o.rest.last().filter(|n| !matches!(n.first(), None | Some(b'-' | b'&' | b'\\'))).cloned() {
            let name = normalize_quotes(&last, b"argument").map_err(Stop::Fail)?;
            let unquoted = if name.first() == Some(&b'"') { &name[1..name.len() - 1] } else { &name[..] };
            main_input_file = rstex_kpse::find_file(unquoted, rstex_kpse::KPSE_TEX_FORMAT, false);
            *o.rest.last_mut().expect("just looked at") = name;
        }
    }
    let tri = |v: i32, var: &[u8]| if v < 0 { false } else if v == 0 { yesno(var) } else { true };
    let file_line_error_style_p = tri(o.file_line_error_style, b"file_line_error_style");
    let parse_first_line_p = tri(o.parse_first_line, b"parse_first_line");
    if parse_first_line_p && (o.dump_name.is_none() || o.translate_filename.is_none()) {
        parse_first_line(o, main_input_file.as_deref(), &mut program_name);
    }
    if o.translate_filename.is_none() { o.translate_filename = o.default_translate_filename.clone(); }
    if let Some(t) = &o.translate_filename {
        if rstex_kpse::names::remove_suffix(rstex_kpse::names::xbasename(t)) != b"cp227" {
            o.messages.push(warning(&[b"the TCX reader is dropped, so `", t, b"' gets the table of cp227.tcx"]));
        }
        let with_ext = if rstex_kpse::names::find_suffix(t).is_none() { [&t[..], b".tcx"].concat() } else { t.clone() };
        if rstex_kpse::find_file(&with_ext, rstex_kpse::KPSE_WEB2C_FORMAT, true).is_none() {
            o.messages.push(warning(&[b"Could not open char translation file `", &with_ext, b"'"]));
        }
    }
    let mut virversion = false;
    if rstex_kpse::names::file_str_eq(&program_name, INI_PROGRAM) || rstex_kpse::names::file_str_eq(&program_name, b"initex") {
        o.ini_version = true;
    } else if rstex_kpse::names::file_str_eq(&program_name, VIR_PROGRAM) || rstex_kpse::names::file_str_eq(&program_name, b"virtex") {
        virversion = true;
    }
    if main_input_file.is_none() {
        if let Some(a1) = o.argv1.as_deref().and_then(|a| a.strip_prefix(b"&")) { o.dump_name = Some(a1.to_vec()); }
    }
    if o.dump_name.is_none() {
        o.dump_name = Some(if virversion { b"plain".to_vec() } else { program_name.clone() });
    }
    if !o.ini_version && o.etex_p { o.messages.push(b"-etex only works with -ini\n".to_vec()); }
    let dump_name = o.dump_name.clone().expect("set just above");
    let ext_len = DUMP_EXT.len();
    let with_ext = if dump_name.len() > ext_len && rstex_kpse::names::file_str_eq(&dump_name[dump_name.len() - ext_len..], DUMP_EXT) {
        dump_name.clone()
    } else {
        [&dump_name[..], DUMP_EXT].concat()
    };
    let format_default = [&b" "[..], &with_ext].concat();
    let format_default_length = with_ext.len() as i32;
    let (mut shellenabledp, mut restrictedshell) = (o.shellenabledp, o.restrictedshell);
    if shellenabledp < 0 { shellenabledp = 0; }
    else if shellenabledp == 0 {
        match rstex_kpse::var_value(b"shell_escape").as_deref().and_then(|v| v.first()) {
            Some(b't' | b'y' | b'1') => shellenabledp = 1,
            Some(b'p') => { shellenabledp = 1; restrictedshell = true; }
            _ => {}
        }
    }
    if o.output_comment.is_none() { o.output_comment = rstex_kpse::var_value(b"output_comment"); }
    let mut command_line = Vec::new();
    for a in &o.rest { command_line.extend_from_slice(a); command_line.push(b' '); }
    while matches!(command_line.last(), Some(b' ' | b'\r' | b'\n')) { command_line.pop(); }
    let mut own_formats = Vec::new();
    let line = &command_line[command_line.iter().position(|&c| c != b' ').unwrap_or(command_line.len())..];
    let first = match line.split_first() {
        None => None,
        Some((b'&', name)) => Some([&name[..name.iter().position(|&c| c == b' ').unwrap_or(name.len())], &with_ext[with_ext.len() - ext_len..]].concat()),
        Some(_) => (!o.ini_version || o.dump_line).then(|| with_ext.clone()),
    };
    if let Some(name) = first {
        let own = match cached_own_formats.and_then(|c| c.iter().find(|(n, _)| *n == name)) {
            Some((_, path)) => { let _ = rstex_kpse::var_value(b""); path.clone() }
            None => autofmt::resolve(&name),
        };
        own_formats.push((name, own));
    }
    Ok(Init {
        program_name, dump_name, format_default, format_default_length, own_formats, file_line_error_style_p,
        parse_first_line_p, output_comment: o.output_comment.clone(), shellenabledp: shellenabledp != 0, restrictedshell, command_line,
    })
}

fn parse_first_line(o: &mut Options, filename: Option<&[u8]>, program_name: &mut Vec<u8>) {
    let Some(first_line) = filename.and_then(first_line) else { return };
    let Some(mut s) = first_line.strip_prefix(b"%&") else { return };
    while matches!(s.first(), Some(b' ' | b'\t')) { s = &s[1..]; }
    let mut part: Vec<&[u8]> = Vec::new();
    while !s.is_empty() && part.len() != 3 {
        let e = s.iter().position(|&c| c == b' ').unwrap_or(s.len());
        part.push(&s[..e]);
        s = &s[e..];
        while s.first() == Some(&b' ') { s = &s[1..]; }
    }
    let mut p = 0;
    if p < part.len() && part[p].first() != Some(&b'-') {
        if o.dump_name.is_none() && find_fmt(&[part[0], DUMP_EXT].concat()).is_some() {
            o.dump_name = Some(part[0].to_vec());
            *program_name = part[0].to_vec();
            set_program_name(&o.invocation, part[0]);
            o.dump_line = true;
        }
        p += 1;
    }
    if p < part.len() && o.translate_filename.is_none() {
        let a = part[p];
        let val = if a == b"--translate-file" || a == b"-translate-file" { part.get(p + 1).copied() }
            else { a.strip_prefix(b"--translate-file=").or_else(|| a.strip_prefix(b"-translate-file=")) };
        if let Some(v) = val.filter(|v| !v.is_empty()) { o.translate_filename = Some(v.to_vec()); }
    }
}

fn own_format_now(name: &[u8]) -> Option<(Vec<u8>, Option<Vec<u8>>)> {
    Some((autofmt::resolve(name)?, autofmt::take_scratch()))
}

fn apply(o: &Options, i: &Init, t: &mut Tex) {
    t.ini_version = o.ini_version;
    t.etex_p = o.etex_p;
    t.halt_on_error_p = o.halt_on_error as i32;
    t.debug_format_file = o.debug_format_file;
    t.shellenabledp = i.shellenabledp as i32;
    t.restrictedshell = i.restrictedshell as i32;
    t.file_line_error_style_p = i.file_line_error_style_p as i32;
    t.parse_first_line_p = i.parse_first_line_p as i32;
    t.eight_bit_p = o.eight_bit as i32;
    t.dump_option = o.dump_option;
    t.dump_line = o.dump_line;
    t.pdf_output_option = o.pdf_output_option;
    t.pdf_output_value = o.pdf_output_value;
    t.pdf_draftmode_option = o.pdf_draftmode_option;
    t.pdf_draftmode_value = o.pdf_draftmode_value;
    t.interaction_option = o.interaction_option;
    t.synctexoption = o.synctexoption;
    t.format_default_length = i.format_default_length;
    t.host.tex_format_default = i.format_default.clone();
    t.host.world.own_formats = i.own_formats.clone();
    t.host.world.own_format = Some(own_format_now);
    t.host.command_line = i.command_line.clone();
    t.host.translate_filename = o.translate_filename.clone();
    t.host.output_comment = i.output_comment.clone();
    t.host.world.output_directory = o.output_directory.clone();
    t.host.hv.main.dump_name = i.dump_name.clone();
    t.host.hv.outcache.literal = o.no_snapshot || o.ini_version;
    t.host.c_job_name = o.c_job_name.clone();
    t.host.world.recorder_enabled = o.recorder_enabled;
    t.host.world.tds_pack_ini = o.ini_version;
    t.v_image.cd.on = !o.no_commute && !o.ini_version;
    t.v_image.no_share = o.no_share;
    t.v_image.pf.mode = if o.ini_version { 0 } else { o.native_font };
    t.v_image.cm.mode = if o.ini_version { 0 } else { o.case_memo };
    t.v_image.cd.report = o.commute_report;
    t.v_image.cd.report_names = o.commute_report_names;
    t.host.term_lines = platform::stdout_is_terminal();
}

fn write_all(to_stderr: bool, bytes: &[u8]) {
    if to_stderr { platform::write_stderr(bytes); } else { platform::write_stdout(bytes); }
}

fn reset_pass_kpse(output_directory: Option<&[u8]>) -> bool {
    match output_directory {
        Some(dir) => rstex_kpse::reset_for_pass(&[b".", dir]),
        None => rstex_kpse::reset_for_pass(&[b"."]),
    }
}

fn invalidate_work_dirs(output_directory: Option<&[u8]>) {
    match output_directory {
        Some(dir) => rstex_kpse::invalidate_dirs(&[b".", dir]),
        None => rstex_kpse::invalidate_dirs(&[b"."]),
    }
}

struct PassContext {
    args: Vec<Vec<u8>>,
    own_formats: Option<Vec<(Vec<u8>, Option<Vec<u8>>)>>,
    recorder_enabled: bool,
    output_directory: Option<Vec<u8>>,
    in_process_count: u32,
    rejoined: bool,
}

static PASS_CTX: std::sync::Mutex<Option<PassContext>> = std::sync::Mutex::new(None);

pub(crate) fn try_run_next_pass(number: u32) -> Option<i32> {
    if cfg!(test) || platform::env_var(b"RSTEX_PASS_EXEC").is_some_and(|v| !v.is_empty() && v != b"0") { return None; }
    let (args, own_formats, recorder_enabled, output_directory) = {
        let guard = PASS_CTX.lock().unwrap_or_else(|e| e.into_inner());
        let ctx = guard.as_ref()?;
        if ctx.rejoined || ctx.in_process_count >= IN_PROCESS_PASS_LIMIT { return None; }
        (ctx.args.clone(), ctx.own_formats.clone(), ctx.recorder_enabled, ctx.output_directory.clone())
    };
    let next_args = stable::next_pass_bytes(&args, number);
    if recorder_enabled {
        if !reset_pass_kpse(output_directory.as_deref()) { rstex_kpse::reset_global(); }
    } else { invalidate_work_dirs(output_directory.as_deref()); let _ = rstex_kpse::take_warnings(); }
    Some(run_job(next_args, None, None, own_formats.as_deref()))
}

fn set_restart(t: &mut Tex, args: &[Vec<u8>], o: &Options, init: &Init, cache_formats: bool) {
    let (again, cached) = (args.to_vec(), cache_formats.then(|| init.own_formats.clone()));
    t.host.hv.native.restart = Some(Box::new(move |written, why| {
        rstex_kpse::reset_global();
        let code = run_job(again, None, Some(Second::PathOff(written, why)), cached.as_deref());
        rstex_kpse::keep_dirs();
        std::process::exit(code)
    }));
    let (again, cached, recorder, outdir) = (args.to_vec(), cache_formats.then(|| init.own_formats.clone()), o.recorder_enabled, o.output_directory.clone());
    t.pages_rejoin_set_restart(Box::new(move |written, moved, before| {
        if recorder { rstex_kpse::reset_global(); }
        else { invalidate_work_dirs(outdir.as_deref()); let _ = rstex_kpse::take_warnings(); }
        let code = run_job(again, None, Some(Second::Rejoined(written, moved, before)), cached.as_deref());
        rstex_kpse::keep_dirs();
        std::process::exit(code)
    }));
}

#[derive(Clone, Copy)]
enum Second {
    PathOff(u64, &'static str),
    Rejoined(u64, (i64, u64, u64), bool),
}

impl Second {
    fn apply(self, t: &mut Tex) {
        match self {
            Second::PathOff(written, why) => { t.host.world.term_skip = written; t.host.hv.native.restarted = Some(why); }
            Second::Rejoined(written, moved, before) => { t.host.world.term_skip = written; t.pages_rejoin_second(moved, before); }
        }
    }
}

pub fn run(args: Vec<Vec<u8>>, session: Option<session::Config>) -> i32 {
    if args.get(1).is_some_and(|a| a == b"--check-tree" || a == b"-check-tree") { return check_tree::check(); }
    run_job(args, session, None, None)
}

fn run_job(args: Vec<Vec<u8>>, session: Option<session::Config>, second: Option<Second>, cached_own_formats: Option<&[(Vec<u8>, Option<Vec<u8>>)]>) -> i32 {
    rstex_engine::prof_engine_start!();
    let mut o = match parse_options(&args) {
        Ok(o) => o,
        Err(Stop::Print(s)) => { write_all(false, &s); return 0; }
        Err(Stop::Fail(s)) => { write_all(true, &s); return 1; }
    };
    rstex_engine::prof_phase!("options parsed");
    let job = if o.until_stable.on { stable::job_from_command_line(o.c_job_name.as_deref(), o.rest.first().map(|a| &a[..])) } else { None };
    let mut state = stable::State::Nothing;
    if o.until_stable.on {
        let dir = o.output_directory.clone().or_else(|| platform::env_var(b"TEXMF_OUTPUT_DIRECTORY"));
        state = stable::look(dir.as_deref(), job.as_deref());
        if let stable::State::Record(record) = &state {
            if o.until_stable.pass == 1 && second.is_none() && !o.no_snapshot && o.messages.is_empty() && stable::answered_early(record, &args, dir.as_deref()) {
                stable::say_nothing_changed();
                return 0;
            }
        }
    }
    let init = match maininit(&mut o, cached_own_formats) {
        Ok(i) => i,
        Err(Stop::Print(s)) => { write_all(false, &s); return 0; }
        Err(Stop::Fail(s)) => { write_all(true, &s); return 1; }
    };
    let scratch = autofmt::take_scratch();
    let cache_formats = scratch.is_none();
    let until_stable = core::mem::take(&mut o.until_stable);
    let warnings = rstex_kpse::take_warnings();
    if second.is_none() {
        for m in &o.messages { write_all(true, m); }
        for m in warnings { write_all(true, &m); }
        if let Some(status) = stable::before_the_first_pass(until_stable, o.c_job_name.as_deref(), &init.command_line, o.output_directory.as_deref()) {
            return status;
        }
    }
    o.no_commute |= matches!(second, Some(Second::PathOff(..))) || platform::env_var(b"RSTEX_NO_COMMUTE").is_some();
    o.no_share |= platform::env_var(b"RSTEX_NO_SHARE").is_some();
    if platform::env_var(b"RSTEX_NO_CASE_MEMO").is_some() { o.case_memo = 0; }
    else if platform::env_var(b"RSTEX_CASE_MEMO_CHECK").is_some() { o.case_memo = 2; }
    else if platform::env_var(b"RSTEX_CASE_MEMO_EAGER").is_some() { o.case_memo = 3; }
    if platform::env_var(b"RSTEX_NO_PF").is_some() { o.native_font = 0; }
    else if platform::env_var(b"RSTEX_PF_PEAK").is_some() { o.native_font = 2; }
    rstex_engine::prof_phase!("kpse init");
    let snapshot = !o.no_snapshot && !o.ini_version && !init.command_line.is_empty() && platform::env_var(b"RSTEX_NO_SNAPSHOT").is_none();
    let config = if snapshot || until_stable.on { rstex_engine::checkpoint::checkpoint_config(&config_bytes(&o, &init)) } else { None };
    let mut seen = None;
    if until_stable.on {
        match state {
            stable::State::Seen(s) => seen = Some(s),
            stable::State::Record(record) if until_stable.pass == 1 && second.is_none() && !o.no_snapshot && config.is_some() => {
                match stable::unchanged(&record, config.as_deref().unwrap_or(b""), o.output_directory.as_deref()) {
                    stable::Answer::Unchanged => { stable::say_nothing_changed(); return 0; }
                    stable::Answer::Changed => {}
                    stable::Answer::ChangedAfterLookups => {
                        if o.recorder_enabled && !rstex_kpse::reset_for_pass(&[]) {
                            rstex_kpse::reset_global();
                            if let Ok(mut again) = parse_options(&args) { let _ = maininit(&mut again, cache_formats.then_some(init.own_formats.as_slice())); }
                        }
                        let _ = rstex_kpse::take_warnings();
                    }
                }
            }
            _ => {}
        }
    }
    let config_hash = config.as_deref().map_or(0, |c| rstex_engine::checkpoint::xxh64(c, 0));
    let sessionless = session.is_none();
    if until_stable.on && sessionless {
        let mut guard = PASS_CTX.lock().unwrap_or_else(|e| e.into_inner());
        let (prev_count, prev_rejoined) = guard.as_ref().map_or((0, false), |c| (c.in_process_count, c.rejoined));
        *guard = Some(PassContext {
            args: args.clone(),
            own_formats: cache_formats.then(|| init.own_formats.clone()),
            recorder_enabled: o.recorder_enabled,
            output_directory: o.output_directory.clone(),
            in_process_count: if second.is_some() { prev_count } else { prev_count + 1 },
            rejoined: prev_rejoined || matches!(second, Some(Second::Rejoined(..))),
        });
    }
    let mut t = Tex::alloc();
    rstex_engine::prof_image!(t);
    rstex_engine::prof_phase!("image reserved");
    let configure = |t: &mut Tex, scratch: Option<Vec<u8>>, session: Option<session::Config>| {
        apply(&o, &init, t);
        t.host.world.format_scratch = scratch;
        stable::install(&mut t.host.world, until_stable, job.clone(), seen, config_hash, snapshot, o.no_snapshot);
        t.session_configure(session);
        if sessionless { set_restart(t, &args, &o, &init, cache_formats); }
        if let Some(second) = second { second.apply(t); }
    };
    configure(t, scratch, session);
    if let Some(config) = config.filter(|_| snapshot) {
        if let Some(key) = t.checkpoint_key(config, config_hash) {
            let found = t.checkpoint_try_restore(&key);
            if found == Restored::Yes {
                let _pass_moment = rstex_kpse::one_moment();
                t.checkpoint_resume();
                return 0;
            }
            if found == Restored::ColdImageDirty {
                let (session, scratch) = (t.host.hv.session.config.take(), t.host.world.format_scratch.take());
                Tex::dealloc(t);
                t = Tex::alloc();
                rstex_engine::prof_image!(t);
                if until_stable.on { stable::recover(o.output_directory.as_deref(), job.as_deref()); }
                configure(t, scratch, session);
            }
            if found != Restored::Cold && o.recorder_enabled {
                if !rstex_kpse::reset_for_pass(&[]) {
                    rstex_kpse::reset_global();
                    if let Ok(mut again) = parse_options(&args) { let _ = maininit(&mut again, cache_formats.then_some(init.own_formats.as_slice())); }
                }
                let _ = rstex_kpse::take_warnings();
            }
            t.checkpoint_begin_recording(key);
        }
    }
    let _pass_moment = rstex_kpse::one_moment();
    t.host.world.recorder_begin();
    t.main_body();
    0
}

fn config_bytes(o: &Options, init: &Init) -> Vec<u8> {
    struct Bytes(Vec<u8>);
    impl std::hash::Hasher for Bytes {
        fn finish(&self) -> u64 { 0 }
        fn write(&mut self, b: &[u8]) { self.0.extend_from_slice(b); }
    }
    let mut b = Bytes(Vec::with_capacity(2048));
    std::hash::Hash::hash(o, &mut b);
    std::hash::Hash::hash(init, &mut b);
    b.0
}

pub fn panic_message(info: &std::panic::PanicHookInfo<'_>) {
    rstex_engine::spec::panic_on_a_picture_thread();
    platform::write_stderr(format!("rstex: internal error: {info}\nThis is a bug in rstex, not in the document.\n").as_bytes());
}
