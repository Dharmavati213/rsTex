//! Bitmap fonts (`tex-glyph.c`, `tex-make.c`, `magstep.c`).
use crate::db::readable_file;
use crate::format::*;
use crate::names::*;
use crate::{Kpse, sys};
use std::io::Write;

const KPSE_SRC_CLIENT_CNF: i32 = 3;
const KPSE_SRC_ENV: i32 = 4;
const KPSE_SRC_CMDLINE: i32 = 6;
const MKTEXPK_ARGV: [&[u8]; 9] = [b"mktexpk", b"--mfmode", b"$MAKETEX_MODE", b"--bdpi", b"$MAKETEX_BASE_DPI", b"--mag", b"$MAKETEX_MAG", b"--dpi", b"$KPATHSEA_DPI"];
const UNIX_BITMAP_SPEC: &[u8] = b"$KPATHSEA_NAME.$KPATHSEA_DPI$KPATHSEA_FORMAT";
const DPI_BITMAP_SPEC: &[u8] = b"dpi$KPATHSEA_DPI/$KPATHSEA_NAME.$KPATHSEA_FORMAT";
const DOS_BITMAP_SPEC: &[u8] = b"$KPATHSEA_DPI/$KPATHSEA_NAME.$KPATHSEA_FORMAT";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GlyphFile { pub name: Vec<u8>, pub dpi: u32 }

#[derive(Clone, Debug, Default)]
pub(crate) struct MakeInfo { program: Option<Vec<u8>>, enabled: bool, level: i32 }

fn bitmap_tolerance_of(r: f64) -> u32 { (r / 500.0 + 1.0) as u32 }

pub fn bitmap_tolerance(dpi1: f64, dpi2: f64) -> bool {
    let tol = bitmap_tolerance_of(dpi2) as f64;
    let lo = if ((dpi2 - tol) as i32) < 0 { 0 } else { (dpi2 - tol) as u32 };
    lo as f64 <= dpi1 && dpi1 <= (dpi2 + tol) as u32 as f64
}

fn magstep(n: i32, bdpi: u32) -> i32 {
    let (mut n, neg) = if n < 0 { (-n, true) } else { (n, false) };
    let mut t = if n & 1 != 0 { n &= !1; 1.095445115 } else { 1.0 };
    while n > 8 { n -= 8; t *= 2.0736; }
    while n > 0 { n -= 2; t *= 1.2; }
    (0.5 + if neg { bdpi as f64 / t } else { bdpi as f64 * t }) as i32
}

pub fn magstep_fix(dpi: u32, bdpi: u32) -> (u32, i32) {
    let (mut mdpi, mut real_dpi, sign, mut m) = (-1, 0u32, if dpi < bdpi { -1 } else { 1 }, 0);
    while real_dpi == 0 && m < 40 {
        mdpi = magstep(m * sign, bdpi);
        if (mdpi - dpi as i32).abs() <= 1 { real_dpi = mdpi as u32; }
        else if (mdpi - dpi as i32) * sign > 0 { real_dpi = dpi; }
        m += 1;
    }
    let m_ret = (real_dpi == (if mdpi != 0 { (m - 1) * sign } else { 0 }) as u32) as i32;
    (if real_dpi != 0 { real_dpi } else { dpi }, m_ret)
}

fn maketex_format(fmtname: &[u8]) -> Option<i32> {
    [(&b"pk"[..], KPSE_PK_FORMAT), (b"mf", KPSE_MF_FORMAT), (b"tex", KPSE_TEX_FORMAT), (b"tfm", KPSE_TFM_FORMAT), (b"fmt", KPSE_FMT_FORMAT), (b"ofm", KPSE_OFM_FORMAT), (b"ocp", KPSE_OCP_FORMAT)]
        .into_iter().find(|(n, _)| file_str_eq(fmtname, n)).map(|(_, f)| f)
}

fn atou(v: Option<Vec<u8>>) -> u32 { crate::atoi(v.as_deref().unwrap_or(b"")) as u32 }

impl Kpse {
    pub fn set_program_enabled(&mut self, format: i32, value: bool, level: i32) {
        let f = &mut self.make[format as usize];
        if level >= f.level { f.enabled = value; f.level = level; }
    }

    pub fn set_make_tex_discard_errors(&mut self, discard: bool) { self.make_tex_discard_errors = discard; }

    pub(crate) fn init_maketex(&mut self, format: i32) {
        let f = format as usize;
        let prog = self.make[f].program.clone().unwrap_or_else(|| MKTEXPK_ARGV[0].to_vec());
        let progval = self.var_value(&prog.to_ascii_uppercase());
        self.make[f].program = Some(prog);
        if let Some(v) = progval.filter(|v| !v.is_empty()) {
            self.set_program_enabled(format, v[0] == b'1', KPSE_SRC_CLIENT_CNF);
        }
    }

    pub(crate) fn init_prog_makepk(&mut self, prefix: &[u8]) {
        if let Some(prog) = sys::getenv(&[prefix, b"MAKEPK"].concat()) {
            for format in [KPSE_PK_FORMAT, KPSE_ANY_GLYPH_FORMAT] {
                self.set_program_enabled(format, true, KPSE_SRC_ENV);
                self.make[format as usize].program = Some(prog.clone());
            }
        }
    }

    pub(crate) fn init_fallback_resolutions(&mut self, envvar: &[u8]) {
        let size_str = self.getenv(envvar).or_else(|| self.getenv(b"TEXSIZES"));
        let size_list = expand_default(size_str.as_deref(), b"");
        let mut sizes = Vec::new();
        for size in path_elements(&size_list) {
            if size.is_empty() { continue; }
            let s = crate::atoi(size) as u32;
            if sizes.last().is_some_and(|&l| s < l) {
                self.warn(&[b"kpathsea: last resort size ", size, b" not in ascending order; ignored"].concat());
            } else { sizes.push(s); }
        }
        if let Some(z) = sizes.iter().position(|&s| s == 0) { sizes.truncate(z); }
        self.fallback_resolutions = Some(sizes);
    }

    fn try_format(&mut self, format: i32) -> Option<Vec<u8>> {
        let specs: &[&[u8]] = if DOSISH { &[UNIX_BITMAP_SPEC, DPI_BITMAP_SPEC, DOS_BITMAP_SPEC] } else { &[UNIX_BITMAP_SPEC, DPI_BITMAP_SPEC] };
        let st = self.init_format(format)?;
        if let Some(sfx) = format_def(format).and_then(|d| d.suffix.first()) { self.set_var(b"KPATHSEA_FORMAT", sfx.as_bytes()); }
        for must_exist in [false, true] {
            for spec in specs {
                let name = self.var_expand(spec);
                if let Some(ret) = self.path_search(&st.path, &name, must_exist) { return Some(ret); }
            }
        }
        None
    }

    fn try_size(&mut self, fontname: &[u8], dpi: u32, format: i32) -> Option<(Vec<u8>, GlyphFile)> {
        self.set_var(b"KPATHSEA_DPI", dpi.to_string().as_bytes());
        let mut ret = if format == KPSE_PK_FORMAT || format == KPSE_ANY_GLYPH_FORMAT { self.try_format(KPSE_PK_FORMAT) } else { None };
        if ret.is_none() && (format == KPSE_GF_FORMAT || format == KPSE_ANY_GLYPH_FORMAT) { ret = self.try_format(KPSE_GF_FORMAT); }
        ret.map(|r| (r, GlyphFile { name: fontname.to_vec(), dpi }))
    }

    fn try_resolution(&mut self, fontname: &[u8], dpi: u32, format: i32) -> Option<(Vec<u8>, GlyphFile)> {
        if let Some(r) = self.try_size(fontname, dpi, format) { return Some(r); }
        let tol = bitmap_tolerance_of(dpi as f64);
        let lo = if (dpi as i32 - tol as i32) < 0 { 0 } else { dpi - tol };
        for r in lo..=dpi + tol {
            if r != dpi { if let Some(found) = self.try_size(fontname, r, format) { return Some(found); } }
        }
        None
    }

    fn try_fontmap(&mut self, fontname: &mut Vec<u8>, dpi: u32, format: i32) -> Option<(Vec<u8>, GlyphFile)> {
        let mapped_names = self.fontmap_lookup(fontname)?;
        let first_name = mapped_names.first()?.clone();
        for mapped_name in &mapped_names {
            self.set_var(b"KPATHSEA_NAME", mapped_name);
            if let Some(r) = self.try_resolution(mapped_name, dpi, format) { *fontname = mapped_name.clone(); return Some(r); }
        }
        if self.fontmap_lookup(&first_name).is_none() { *fontname = first_name; }
        None
    }

    fn try_fallback_resolutions(&mut self, fontname: &[u8], dpi: u32, format: i32) -> Option<(Vec<u8>, GlyphFile)> {
        let sizes = self.fallback_resolutions.clone()?;
        if sizes.is_empty() { return None; }
        let mut loc = sizes.iter().enumerate().min_by_key(|&(_, &s)| s.abs_diff(dpi)).unwrap().0 as i32;
        let (max_loc, mut lower_loc, mut upper_loc) = (sizes.len() as i32, loc - 1, loc + 1);
        loop {
            let fallback = sizes[loc as usize];
            if fallback != dpi { if let Some(r) = self.try_resolution(fontname, fallback, format) { return Some(r); } }
            const FAR: u32 = i32::MAX as u32;
            let lower_diff = if lower_loc > -1 { dpi.wrapping_sub(sizes[lower_loc as usize]) } else { FAR };
            let upper_diff = if upper_loc < max_loc { sizes[upper_loc as usize].wrapping_sub(dpi) } else { FAR };
            if lower_diff == FAR && upper_diff == FAR { return None; }
            if lower_diff < upper_diff { loc = lower_loc; lower_loc -= 1; } else { loc = upper_loc; upper_loc += 1; }
        }
    }

    pub fn find_glyph(&mut self, passed_fontname: &[u8], dpi: u32, format: i32) -> Option<(Vec<u8>, GlyphFile)> {
        self.ensure_cnf();
        let mut fontname = passed_fontname.to_vec();
        self.set_var(b"KPATHSEA_NAME", &fontname);
        let mut ret = self.try_resolution(&fontname, dpi, format);
        if ret.is_none() {
            ret = self.try_fontmap(&mut fontname, dpi, format);
            if ret.is_none() && !absolute_p(&fontname, true) {
                self.set_var(b"KPATHSEA_DPI", dpi.to_string().as_bytes());
                if let Some(made) = self.make_tex(format, &fontname) { ret = Some((made, GlyphFile { name: fontname.clone(), dpi })); }
            }
            if ret.is_none() && self.fallback_resolutions.is_some() { ret = self.try_fallback_resolutions(&fontname, dpi, format); }
        }
        ret
    }

    fn set_maketex_mag(&mut self) {
        let (dpi, bdpi) = (atou(self.getenv(b"KPATHSEA_DPI")), atou(self.getenv(b"MAKETEX_BASE_DPI")));
        assert!(dpi != 0 && bdpi != 0);
        let (_, mut m) = magstep_fix(dpi, bdpi);
        let q = if m == 0 {
            if bdpi <= 4000 { format!("{}+{}/{}", dpi / bdpi, dpi % bdpi, bdpi) }
            else {
                let (f, r) = (bdpi / 4000, bdpi % 4000);
                if f > 1 {
                    if r > 0 { format!("{}+{}/({}*{}+{})", dpi / bdpi, dpi % bdpi, f, (bdpi - r) / f, r) }
                    else { format!("{}+{}/({}*{})", dpi / bdpi, dpi % bdpi, f, bdpi / f) }
                } else { format!("{}+{}/(4000+{})", dpi / bdpi, dpi % bdpi, r) }
            }
        } else {
            let sign = if m < 0 { m = -m; "-" } else { "" };
            format!("magstep\\({}{}.{}\\)", sign, m / 2, (m & 1) * 5)
        };
        self.set_var(b"MAKETEX_MAG", q.as_bytes());
    }

    fn misstex(&mut self, args: &[Vec<u8>]) {
        if self.missfont.is_none() && !self.make_tex_discard_errors {
            let missfont_name = match self.var_value(b"MISSFONT_LOG") {
                None => Some(b"missfont.log".to_vec()),
                Some(v) if v.first() == Some(&b'1') => Some(b"missfont.log".to_vec()),
                Some(v) if v.is_empty() || v[0] == b'0' => None,
                Some(v) => Some(v),
            };
            if let Some(name) = missfont_name {
                let outdir = if absolute_p(&name, false) { None } else { self.getenv(b"TEXMF_OUTPUT_DIRECTORY") };
                let mut shown = match outdir { Some(d) => [&d[..], b"/", &name[..]].concat(), None => name.clone() };
                self.missfont = sys::open_append(&shown);
                if self.missfont.is_none() {
                    if let Some(d) = self.var_value(b"TEXMFOUTPUT") {
                        shown = [&d[..], b"/", &name[..]].concat();
                        self.missfont = sys::open_append(&shown);
                    }
                }
                if self.missfont.is_some() {
                    let _ = std::io::stderr().write_all(&[&b"kpathsea: Appending font creation commands to "[..], &shown, b".\n"].concat());
                }
            }
        }
        if let Some(f) = &mut self.missfont {
            let mut line = args.join(&b' ');
            line.push(b'\n');
            let _ = f.write_all(&line);
        }
    }

    fn maketex(&mut self, args: &[Vec<u8>]) -> Option<Vec<u8>> {
        if !self.make_tex_discard_errors {
            let mut m = b"\nkpathsea: Running".to_vec();
            for a in args { m.push(b' '); m.extend_from_slice(a); }
            m.push(b'\n');
            let _ = std::io::stderr().write_all(&m);
        }
        let mut name = sys::run_mktex(args, &self.child_env(), self.make_tex_discard_errors, &self.tree.selfauto[0]);
        if let Some(cut) = name.iter().position(|&c| c == 0) { name.truncate(cut); }
        while matches!(name.last(), Some(b'\n' | b'\r')) { name.pop(); }
        let mut ret = None;
        if !name.is_empty() {
            let mut f = name.clone();
            if readable_file(&mut f) { ret = Some(f); }
            else if name.len() > 1 {
                let _ = std::io::stderr().write_all(&[&b"warning: kpathsea: "[..], &args[0], b" output `", &name, b"' instead of a filename.\n"].concat());
            }
        }
        match &ret {
            None => self.misstex(args),
            Some(f) if self.db_state == crate::DbState::Ready && self.db_usable() => self.db_insert(f),
            Some(_) => {}
        }
        ret
    }

    pub(crate) fn make_tex(&mut self, format: i32, base: &[u8]) -> Option<Vec<u8>> {
        self.init_format(format)?;
        let spec = &self.make[format as usize];
        if spec.program.is_none() || !spec.enabled || base.first() == Some(&b'-') { return None; }
        if !base.iter().all(|&c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'+' | b'_' | b'.') || is_dir_sep_ch(c)) { return None; }
        self.set_maketex_mag();
        let mut args: Vec<Vec<u8>> = MKTEXPK_ARGV.iter().map(|a| self.var_expand(a)).collect();
        args.push(base.to_vec());
        self.maketex(&args)
    }
}

pub fn find_glyph(name: &[u8], dpi: u32, format: i32) -> Option<(Vec<u8>, GlyphFile)> { crate::with_global(|k| k.find_glyph(name, dpi, format)) }
pub fn set_program_enabled(format: i32, value: bool, level: i32) { crate::with_global(|k| k.set_program_enabled(format, value, level)); }
pub fn set_make_tex_discard_errors(discard: bool) { crate::with_global(|k| k.set_make_tex_discard_errors(discard)); }

pub fn maketex_option(fmtname: &[u8], value: bool) {
    match maketex_format(fmtname) {
        Some(fmt) => set_program_enabled(fmt, value, KPSE_SRC_CMDLINE),
        None => { let _ = std::io::stderr().write_all(&[&b"\nkpathsea: Unknown mktex format: "[..], fmtname, b"\n"].concat()); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Config, Tree};

    #[test]
    fn magstep_tolerance_and_glyph_lookup() {
        assert_eq!((magstep(0, 600), magstep(1, 600), magstep(2, 600), magstep(-2, 600), magstep(10, 600)), (600, 657, 720, 500, 1493));
        assert_eq!((magstep_fix(721, 600), magstep_fix(700, 600), magstep_fix(499, 600), magstep_fix(657, 600)), ((720, 0), (700, 0), (500, 0), (657, 0)));
        assert!(bitmap_tolerance(602.0, 600.0) && !bitmap_tolerance(603.0, 600.0) && bitmap_tolerance(598.0, 600.0) && !bitmap_tolerance(597.0, 600.0));
        assert_eq!((maketex_format(b"pk"), maketex_format(b"tfm"), maketex_format(b"nosuch")), (Some(KPSE_PK_FORMAT), Some(KPSE_TFM_FORMAT), None));

        let d = std::env::temp_dir().join(format!("rstex-glyph-{}", std::process::id()));
        for sub in ["a", "b", "dpi600"] { std::fs::create_dir_all(d.join(sub)).unwrap(); }
        std::fs::write(d.join("ls-R"), b"% ls-R\n./:\nls-R\n\n./a:\nread.pk\n").unwrap();
        for p in ["a/read.pk", "b/read.pk", "b/made.pk", "aaa.601pk", "dpi600/bbb.pk"] { std::fs::write(d.join(p), b"x").unwrap(); }
        let mut top = d.to_str().unwrap().replace('\\', "/").into_bytes();
        normalize_path(&mut top);
        let mut tree = Tree::from_selfautoloc(b"/nonexistent/bin");
        tree.cnf_default = Some(b"/nonexistent".to_vec());
        let mut k = Kpse::new(Config { process_env: false, tree: Some(tree.clone()), vars: vec![(b"TEXMFDBS".to_vec(), top.clone())], ..Config::default() });
        k.ensure_db();
        let elt = [&top[..], b"//"].concat();
        k.db_insert(&[&top[..], b"/b/made.pk"].concat());
        assert_eq!(k.db_search(b"made.pk", &elt, false).unwrap().len(), 1);
        assert_eq!(k.db_search(b"made.pk", &[&top[..], b"/a//"].concat(), false).unwrap().len(), 0);

        let mut kg = Kpse::new(Config { process_env: false, tree: Some(tree), vars: vec![(b"PKFONTS".to_vec(), d.to_str().unwrap().as_bytes().to_vec()), (b"MKTEXPK".to_vec(), b"0".to_vec())], ..Config::default() });
        assert_eq!(kg.find_glyph(b"aaa", 600, KPSE_PK_FORMAT).unwrap().1.dpi, 601);
        assert_eq!(kg.find_glyph(b"bbb", 600, KPSE_PK_FORMAT).unwrap().1.dpi, 600);
        assert!(kg.find_glyph(b"ccc", 600, KPSE_PK_FORMAT).is_none());
        let _ = std::fs::remove_dir_all(&d);
    }
}
