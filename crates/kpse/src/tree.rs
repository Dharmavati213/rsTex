//! Locating the TeX tree (`RSTEX_TEXMF`, cache, `kpsewhich`, MiKTeX `initexmf`, well-known locations).
use crate::names::*;
use crate::sys;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TreeSource { Explicit, Env, Kpsewhich, Miktex, WellKnown, None }

#[derive(Clone, Debug)]
pub struct Tree {
    pub source: TreeSource,
    pub selfauto: [Vec<u8>; 4],
    pub cnf_default: Option<Vec<u8>>,
    pub vars: Vec<(Vec<u8>, Vec<u8>)>,
    pub builtin_cnf: Option<Vec<u8>>,
    pub walk_roots: Vec<Vec<u8>>,
}

impl Tree {
    pub fn from_selfautoloc(loc: &[u8]) -> Tree {
        let dir = xdirname(loc);
        let parent = xdirname(&dir);
        let grandparent = xdirname(&parent);
        Tree {
            source: TreeSource::Explicit,
            selfauto: [loc.to_vec(), fix_selfdir(dir), fix_selfdir(parent), fix_selfdir(grandparent)],
            cnf_default: None, vars: Vec::new(), builtin_cnf: Some(builtin_cnf(&[])), walk_roots: Vec::new(),
        }
    }
}

fn fix_selfdir(dir: Vec<u8>) -> Vec<u8> { if DOSISH && dir == b"/" { Vec::new() } else { dir } }

fn builtin_cnf(trees: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    if trees.is_empty() {
        out.extend_from_slice(b"TEXMF = /nonesuch\nTEXMFDBS = /nonesuch\n");
    } else {
        let list = trees.join(&b',');
        for v in [&b"TEXMF"[..], b"TEXMFDBS"] {
            out.extend_from_slice(v);
            out.extend_from_slice(b" = {");
            out.extend_from_slice(&list);
            out.extend_from_slice(b"}\n");
        }
    }
    out.extend_from_slice(BUILTIN_CNF_REST);
    out
}

const BUILTIN_CNF_REST: &[u8] = b"\
TEXMFDOTDIR = .
WEB2C = $TEXMF/web2c
TEXINPUTS.tex = $TEXMFDOTDIR;$TEXMF/tex/{plain,generic,latex,}//
TEXINPUTS.latex = $TEXMFDOTDIR;$TEXMF/tex/{latex,generic,}//
TEXINPUTS.pdflatex = $TEXMFDOTDIR;$TEXMF/tex/{latex,generic,}//
TEXINPUTS.etex = $TEXMFDOTDIR;$TEXMF/tex/{plain,generic,latex,}//
TEXINPUTS.pdfetex = $TEXMFDOTDIR;$TEXMF/tex/{plain,generic,latex,}//
TEXINPUTS.pdftex = $TEXMFDOTDIR;$TEXMF/tex/{plain,generic,latex,}//
TEXINPUTS = $TEXMFDOTDIR;$TEXMF/tex/{$progname,generic,latex,}//
TEXFORMATS = $TEXMFDOTDIR;$TEXMF/web2c{/$engine,}
TEXPOOL = $TEXMFDOTDIR;$TEXMF/web2c
VFFONTS = $TEXMFDOTDIR;$TEXMF/fonts/vf//
TFMFONTS = $TEXMFDOTDIR;$TEXMF/fonts/tfm//
TEXFONTMAPS = $TEXMFDOTDIR;$TEXMF/fonts/map/{$progname,pdftex,dvips,}//
BIBINPUTS = $TEXMFDOTDIR;$TEXMF/bibtex/bib//
BSTINPUTS = $TEXMFDOTDIR;$TEXMF/bibtex/{bst,csf}//
TEXPSHEADERS = $TEXMFDOTDIR;$TEXMF/{dvips,fonts/{enc,type1,type42,type3}}//
T1FONTS = $TEXMFDOTDIR;$TEXMF/fonts/type1//
AFMFONTS = $TEXMFDOTDIR;$TEXMF/fonts/afm//
TTFONTS = $TEXMFDOTDIR;$TEXMF/fonts/{truetype,opentype}//
OPENTYPEFONTS = $TEXMFDOTDIR;$TEXMF/fonts/{opentype,truetype}//
ENCFONTS = $TEXMFDOTDIR;$TEXMF/fonts/enc//
CMAPFONTS = $TEXMFDOTDIR;$TEXMF/fonts/cmap//
SFDFONTS = $TEXMFDOTDIR;$TEXMF/fonts/sfd//
PDFTEXCONFIG = $TEXMFDOTDIR;$TEXMF/pdftex/{$progname,}//
MISCFONTS = $TEXMFDOTDIR;$TEXMF/fonts/misc//
TEXDOCS = $TEXMFDOTDIR;$TEXMF/doc//
TEXSOURCES = $TEXMFDOTDIR;$TEXMF/source//
try_std_extension_first = t
texmf_casefold_search = 1
openout_any = p
openin_any = a
parse_first_line = t
log_openout = 0
main_memory = 5000000
extra_mem_top = 0
extra_mem_bot = 0
font_mem_size = 8000000
font_max = 9000
hash_extra = 600000
pool_size = 6250000
string_vacancies = 90000
max_strings = 500000
pool_free = 47500
strings_free = 100
buf_size = 200000
trie_size = 1100000
hyph_size = 8191
nest_size = 1000
max_in_open = 15
param_size = 20000
save_size = 200000
stack_size = 10000
dvi_buf_size = 16384
error_line = 79
half_error_line = 50
max_print_line = 79
";

pub fn from_tree_dirs(dirs: &[Vec<u8>], source: TreeSource) -> Tree {
    let dir = &dirs[0];
    let parent = xdirname(dir);
    let bin = [&parent[..], b"/bin"].concat();
    let loc = [&bin[..], b"/rstex"].concat();
    let grandparent = xdirname(&parent);
    let has_cnf = dirs.iter().any(|d| sys::readable(&[&d[..], b"/web2c/texmf.cnf"].concat()) == sys::Readable::Yes);
    let (mut vars, mut builtin_cnf_v, mut walk_roots, mut cnf_default) = (Vec::new(), None, Vec::new(), None);
    if has_cnf {
        vars.push((b"TEXMFDIST".to_vec(), dir.clone()));
        vars.push((b"TEXMFROOT".to_vec(), parent.clone()));
        if dirs.len() > 1 {
            let mut aux = Vec::new();
            for d in &dirs[1..] { aux.extend_from_slice(d); aux.push(b','); }
            vars.push((b"TEXMFAUXTREES".to_vec(), aux));
        }
        let mut c = parent.clone();
        for d in dirs { c.push(ENV_SEP); c.extend_from_slice(d); c.extend_from_slice(b"/web2c"); }
        cnf_default = Some(c);
    } else {
        builtin_cnf_v = Some(builtin_cnf(dirs));
        for d in dirs {
            if sys::readable(&[&d[..], b"/ls-R"].concat()) != sys::Readable::Yes { walk_roots.push(d.clone()); }
        }
    }
    Tree { source, selfauto: [loc, fix_selfdir(bin), fix_selfdir(parent), fix_selfdir(grandparent)], cnf_default, vars, builtin_cnf: builtin_cnf_v, walk_roots }
}

fn parse_kpsewhich_answer(out: &[u8]) -> Option<Tree> {
    let mut lines = out.split(|&c| c == b'\n').map(|l| l.strip_suffix(b"\r").unwrap_or(l));
    let (vars, cnf) = (lines.next()?, lines.next()?);
    let f: Vec<&[u8]> = vars.split(|&c| c == b'|').collect();
    if f.len() != 4 || !absolute_p(f[0], false) || f[0].contains(&b'$') || cnf.is_empty() { return None; }
    Some(Tree {
        source: TreeSource::Kpsewhich,
        selfauto: [f[0].to_vec(), f[1].to_vec(), f[2].to_vec(), f[3].to_vec()],
        cnf_default: Some(cnf.to_vec()), vars: Vec::new(), builtin_cnf: None, walk_roots: Vec::new(),
    })
}

fn parse_miktex_report(out: &[u8]) -> Vec<Vec<u8>> {
    let (mut roots, mut others) = (Vec::new(), Vec::new());
    for line in out.split(|&c| c == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let Some(colon) = line.iter().position(|&c| c == b':') else { continue };
        let (key, mut value) = (&line[..colon], &line[colon + 1..]);
        while value.first().is_some_and(|&c| is_space(c)) { value = &value[1..]; }
        if value.is_empty() { continue; }
        let slash: Vec<u8> = value.iter().map(|&c| if c == b'\\' { b'/' } else { c }).collect();
        if key.starts_with(b"Root") && key.len() > 4 && key[4..].iter().all(u8::is_ascii_digit) { roots.push(slash); }
        else if matches!(key, b"UserInstall" | b"UserConfig" | b"UserData" | b"CommonInstall" | b"CommonConfig" | b"CommonData") { others.push(slash); }
    }
    let mut list = if roots.is_empty() { others } else { roots };
    let mut seen = Vec::new();
    list.retain(|d| if seen.contains(d) { false } else { seen.push(d.clone()); true });
    list
}

const CACHE_MAGIC: &[u8] = b"rstex-kpse-tree 1";
const KPSEWHICH_ARGS: [&str; 2] = ["--expand-var=$SELFAUTOLOC|$SELFAUTODIR|$SELFAUTOPARENT|$SELFAUTOGRANDPARENT", "--show-path=cnf"];

fn cache_text(tree: &Tree, prog: &std::path::Path, stamp: (u64, u64), roots: &[Vec<u8>]) -> Vec<u8> {
    let mut out = [CACHE_MAGIC, b"\n"].concat();
    let mut put = |k: &str, v: &[u8]| { out.extend_from_slice(k.as_bytes()); out.push(b'='); out.extend_from_slice(v); out.push(b'\n'); };
    put("path", &sys::path_var());
    put("prog", &sys::os_bytes(prog.as_os_str()));
    put("stamp", format!("{}:{}", stamp.0, stamp.1).as_bytes());
    match tree.source {
        TreeSource::Miktex => for r in roots { put("root", r); },
        _ => {
            for (k, v) in [("loc", &tree.selfauto[0]), ("dir", &tree.selfauto[1]), ("parent", &tree.selfauto[2]), ("grandparent", &tree.selfauto[3])] { put(k, v); }
            if let Some(c) = &tree.cnf_default { put("cnf", c); }
        }
    }
    out
}

fn cache_read(text: &[u8]) -> Option<Tree> {
    let mut lines = text.split(|&c| c == b'\n');
    if lines.next()? != CACHE_MAGIC { return None; }
    let (mut prog, mut stamp, mut path, mut cnf) = (None, None, None, None);
    let (mut loc, mut dir, mut parent, mut grandparent, mut roots) = (None, None, None, None, Vec::new());
    for l in lines {
        let Some(eq) = l.iter().position(|&c| c == b'=') else { continue };
        match (&l[..eq], &l[eq + 1..]) {
            (b"path", v) => path = Some(v),
            (b"prog", v) => prog = Some(v),
            (b"stamp", v) => stamp = Some(v),
            (b"loc", v) => loc = Some(v),
            (b"dir", v) => dir = Some(v),
            (b"parent", v) => parent = Some(v),
            (b"grandparent", v) => grandparent = Some(v),
            (b"cnf", v) => cnf = Some(v),
            (b"root", v) => roots.push(v.to_vec()),
            _ => {}
        }
    }
    if path? != &sys::path_var()[..] { return None; }
    let prog = sys::path_of(prog?);
    if !prog.is_absolute() { return None; }
    let (size, mtime) = sys::stamp(&prog)?;
    if stamp? != format!("{size}:{mtime}").as_bytes() { return None; }
    if !roots.is_empty() { return Some(from_tree_dirs(&roots, TreeSource::Miktex)); }
    Some(Tree {
        source: TreeSource::Kpsewhich,
        selfauto: [loc?.to_vec(), dir?.to_vec(), parent?.to_vec(), grandparent?.to_vec()],
        cnf_default: cnf.map(<[u8]>::to_vec), vars: Vec::new(), builtin_cnf: None, walk_roots: Vec::new(),
    })
}

fn cache_file() -> Option<std::path::PathBuf> { Some(sys::cache_dir()?.join("kpse-tree")) }

pub fn discover(env: &dyn Fn(&[u8]) -> Option<Vec<u8>>) -> Tree {
    if let Some(v) = env(b"RSTEX_TEXMF").filter(|v| !v.is_empty()) {
        let dirs: Vec<Vec<u8>> = path_elements(&v).into_iter().filter(|e| !e.is_empty()).map(<[u8]>::to_vec).collect();
        if !dirs.is_empty() { return from_tree_dirs(&dirs, TreeSource::Env); }
    }
    if let Some(file) = cache_file() {
        let mut text = Vec::new();
        if sys::open_private(&file).is_some_and(|mut f| std::io::Read::read_to_end(&mut f, &mut text).is_ok()) {
            if let Some(t) = cache_read(&text) { return t; }
        }
    }
    if let Some(prog) = sys::find_on_path("kpsewhich").or_else(sys::known_kpsewhich) {
        if let Some(t) = sys::capture_kpsewhich(&prog, &KPSEWHICH_ARGS).and_then(|o| parse_kpsewhich_answer(&o)) {
            if let (Some(file), Some(stamp)) = (cache_file(), sys::stamp(&prog)) { sys::publish_path(&file, &cache_text(&t, &prog, stamp, &[])); }
            return t;
        }
    }
    if let Some(prog) = sys::find_on_path("initexmf") {
        if let Some(out) = sys::capture(&prog, &["--report"]) {
            let roots: Vec<Vec<u8>> = parse_miktex_report(&out).into_iter().filter(|d| sys::is_dir(d)).collect();
            if !roots.is_empty() {
                let t = from_tree_dirs(&roots, TreeSource::Miktex);
                if let (Some(file), Some(stamp)) = (cache_file(), sys::stamp(&prog)) { sys::publish_path(&file, &cache_text(&t, &prog, stamp, &roots)); }
                return t;
            }
        }
    }
    for d in sys::well_known_trees() {
        if sys::readable(&[&d[..], b"/web2c/texmf.cnf"].concat()) == sys::Readable::Yes { return from_tree_dirs(&[d], TreeSource::WellKnown); }
    }
    let miktex: Vec<Vec<u8>> = sys::well_known_miktex().into_iter().filter(|d| sys::is_dir(d)).collect();
    if !miktex.is_empty() { return from_tree_dirs(&miktex, TreeSource::Miktex); }
    Tree { source: TreeSource::None, selfauto: [b".".to_vec(), b".".to_vec(), b".".to_vec(), b".".to_vec()], cnf_default: None, vars: Vec::new(), builtin_cnf: Some(builtin_cnf(&[])), walk_roots: Vec::new() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parsers_and_cache_roundtrip() {
        let t = parse_kpsewhich_answer(b"/usr/bin|/usr|/|/\n/usr/bin:/usr/share/texmf-dist/web2c\n").unwrap();
        assert_eq!((&t.selfauto[0][..], t.cnf_default.as_deref(), t.source), (&b"/usr/bin"[..], Some(&b"/usr/bin:/usr/share/texmf-dist/web2c"[..]), TreeSource::Kpsewhich));
        assert!(parse_kpsewhich_answer(b"$SELFAUTOLOC|a|b|c\n/x\n").is_none() && parse_kpsewhich_answer(b"").is_none());
        let r = parse_miktex_report(b"Root0: C:\\Users\\u\\MiKTeX\r\nRoot1: C:\\Local\\MiKTeX\r\nUserInstall: C:\\Local\\MiKTeX\r\n");
        assert_eq!(r, vec![b"C:/Users/u/MiKTeX".to_vec(), b"C:/Local/MiKTeX".to_vec()]);
        assert_eq!(parse_miktex_report(b"UserInstall: /a\nUserConfig: /b\nUserData: /b\n"), vec![b"/a".to_vec(), b"/b".to_vec()]);
        assert!(builtin_cnf(&[b"/a".to_vec(), b"/b".to_vec()]).starts_with(b"TEXMF = {/a,/b}\nTEXMFDBS = {/a,/b}\n"));
        assert!(builtin_cnf(&[]).starts_with(b"TEXMF = /nonesuch\n"));

        let exe = std::env::current_exe().unwrap();
        let st = sys::stamp(&exe).unwrap();
        let text = cache_text(&t, &exe, st, &[]);
        let back = cache_read(&text).unwrap();
        assert_eq!((&back.selfauto, &back.cnf_default), (&t.selfauto, &t.cnf_default));
        assert!(cache_read(&cache_text(&t, &exe, (st.0 + 1, st.1), &[])).is_none());
        let rel = std::path::Path::new("Cargo.toml");
        assert!(cache_read(&cache_text(&t, rel, sys::stamp(rel).unwrap(), &[])).is_none());
    }
}
