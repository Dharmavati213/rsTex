//! Format table (`tex-file.c`).

pub const KPSE_GF_FORMAT: i32 = 0;
pub const KPSE_PK_FORMAT: i32 = 1;
pub(crate) const KPSE_ANY_GLYPH_FORMAT: i32 = 2;
pub const KPSE_TFM_FORMAT: i32 = 3;
pub const KPSE_BIB_FORMAT: i32 = 6;
pub const KPSE_BST_FORMAT: i32 = 7;
pub(crate) const KPSE_CNF_FORMAT: i32 = 8;
pub const KPSE_DB_FORMAT: i32 = 9;
pub const KPSE_FMT_FORMAT: i32 = 10;
pub const KPSE_FONTMAP_FORMAT: i32 = 11;
pub const KPSE_MF_FORMAT: i32 = 13;
pub(crate) const KPSE_OCP_FORMAT: i32 = 19;
pub const KPSE_OFM_FORMAT: i32 = 20;
pub const KPSE_PICT_FORMAT: i32 = 25;
pub const KPSE_TEX_FORMAT: i32 = 26;
pub(crate) const KPSE_TEX_PS_HEADER_FORMAT: i32 = 30;
pub const KPSE_TYPE1_FORMAT: i32 = 32;
pub const KPSE_VF_FORMAT: i32 = 33;
pub const KPSE_TRUETYPE_FORMAT: i32 = 36;
pub const KPSE_WEB2C_FORMAT: i32 = 38;
pub const KPSE_PROGRAM_TEXT_FORMAT: i32 = 39;
pub const KPSE_MISCFONTS_FORMAT: i32 = 41;
pub const KPSE_ENC_FORMAT: i32 = 44;
pub const KPSE_SFD_FORMAT: i32 = 46;
pub const KPSE_OPENTYPE_FORMAT: i32 = 47;
pub const KPSE_LAST_FORMAT: i32 = 59;

pub(crate) const DEFAULT_NONESUCH: &[u8] = b"/nonesuch";
pub(crate) const DEFAULT_TEXMFCNF: &[u8] = b"{$SELFAUTOLOC,$SELFAUTOLOC/share/texmf-local/web2c,$SELFAUTOLOC/share/texmf-dist/web2c,$SELFAUTOLOC/share/texmf/web2c,$SELFAUTOLOC/texmf-local/web2c,$SELFAUTOLOC/texmf-dist/web2c,$SELFAUTOLOC/texmf/web2c,$SELFAUTODIR,$SELFAUTODIR/share/texmf-local/web2c,$SELFAUTODIR/share/texmf-dist/web2c,$SELFAUTODIR/share/texmf/web2c,$SELFAUTODIR/texmf-local/web2c,$SELFAUTODIR/texmf-dist/web2c,$SELFAUTODIR/texmf/web2c,$SELFAUTOGRANDPARENT/texmf-local/web2c,$SELFAUTOPARENT,$SELFAUTOPARENT/share/texmf-local/web2c,$SELFAUTOPARENT/share/texmf-dist/web2c,$SELFAUTOPARENT/share/texmf/web2c,$SELFAUTOPARENT/texmf-local/web2c,$SELFAUTOPARENT/texmf-dist/web2c,$SELFAUTOPARENT/texmf/web2c}";
pub(crate) const DEFAULT_TRFONTS: &[u8] = b"/usr{/local,}/share/groff/{current/font,site-font}/devps";
pub(crate) const DEFAULT_CLUAINPUTS: &[u8] = b"$TEXMFDOTDIR:$SELFAUTOLOC/lib/{$progname,$engine,}/lua//";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DefaultPath { Nonesuch, Cnf, TrFonts, CLua, Program }

#[derive(Clone, Copy, Debug)]
pub(crate) struct FormatDef {
    pub default: DefaultPath,
    pub envs: &'static [&'static str],
    pub program_envs: bool,
    pub suffix: &'static [&'static str],
    pub alt_suffix: &'static [&'static str],
    pub suffix_search_only: bool,
}

const fn f(envs: &'static [&'static str], suffix: &'static [&'static str], alt_suffix: &'static [&'static str], suffix_search_only: bool) -> FormatDef {
    FormatDef { default: DefaultPath::Nonesuch, envs, program_envs: false, suffix, alt_suffix, suffix_search_only }
}
const fn with_default(mut d: FormatDef, default: DefaultPath) -> FormatDef { d.default = default; d }
const NONE: &[&str] = &[];
const PROGRAM: FormatDef = FormatDef { default: DefaultPath::Program, envs: NONE, program_envs: true, suffix: NONE, alt_suffix: NONE, suffix_search_only: false };

pub(crate) static FORMATS: [FormatDef; KPSE_LAST_FORMAT as usize] = [
    f(&["GFFONTS", "GLYPHFONTS", "TEXFONTS"], &["gf"], NONE, true),
    f(&["PKFONTS", "TEXPKS", "GLYPHFONTS", "TEXFONTS"], &["pk"], NONE, true),
    f(&["GLYPHFONTS", "TEXFONTS"], NONE, NONE, true),
    f(&["TFMFONTS", "TEXFONTS"], &[".tfm"], NONE, true),
    f(&["AFMFONTS", "TEXFONTS"], &[".afm"], NONE, false),
    f(&["MFBASES", "TEXMFINI"], &[".base"], NONE, false),
    f(&["BIBINPUTS", "TEXBIB"], &[".bib"], NONE, true),
    f(&["BSTINPUTS"], &[".bst"], NONE, false),
    with_default(f(&["TEXMFCNF"], &[".cnf"], NONE, false), DefaultPath::Cnf),
    f(&["TEXMFDBS"], &["ls-R", "ls-r"], NONE, false),
    f(&["TEXFORMATS", "TEXMFINI"], &[".fmt"], NONE, false),
    f(&["TEXFONTMAPS", "TEXFONTS"], &[".map"], NONE, false),
    f(&["MPMEMS", "TEXMFINI"], &[".mem"], NONE, false),
    f(&["MFINPUTS"], &[".mf"], NONE, false),
    f(&["MFPOOL", "TEXMFINI"], &[".pool"], NONE, false),
    f(&["MFTINPUTS"], &[".mft"], NONE, false),
    f(&["MPINPUTS"], &[".mp"], NONE, false),
    f(&["MPPOOL", "TEXMFINI"], &[".pool"], NONE, false),
    f(&["MPSUPPORT"], NONE, NONE, false),
    f(&["OCPINPUTS"], &[".ocp"], NONE, true),
    f(&["OFMFONTS", "TEXFONTS"], &[".ofm", ".tfm"], NONE, true),
    f(&["OPLFONTS", "TEXFONTS"], &[".opl"], &[".pl"], true),
    f(&["OTPINPUTS"], &[".otp"], NONE, true),
    f(&["OVFFONTS", "TEXFONTS"], &[".ovf", ".vf"], NONE, true),
    f(&["OVPFONTS", "TEXFONTS"], &[".ovp"], &[".vpl"], true),
    f(&["TEXPICTS", "TEXINPUTS"], NONE, &[".eps", ".epsi"], false),
    f(&["TEXINPUTS"], &[".tex"], &[".sty", ".cls", ".fd", ".aux", ".bbl", ".def", ".clo", ".ldf"], false),
    f(&["TEXDOCS"], NONE, NONE, false),
    f(&["TEXPOOL", "TEXMFINI"], &[".pool"], NONE, false),
    f(&["TEXSOURCES"], NONE, &[".dtx", ".ins"], false),
    f(&["TEXPSHEADERS", "PSHEADERS"], NONE, &[".pro"], false),
    with_default(f(&["TRFONTS"], NONE, NONE, false), DefaultPath::TrFonts),
    f(&["T1FONTS", "T1INPUTS", "TEXFONTS", "TEXPSHEADERS", "PSHEADERS"], &[".pfa", ".pfb"], NONE, false),
    f(&["VFFONTS", "TEXFONTS"], &[".vf"], NONE, true),
    f(&["TEXCONFIG"], NONE, NONE, false),
    f(&["TEXINDEXSTYLE", "INDEXSTYLE"], &[".ist"], NONE, false),
    f(&["TTFONTS", "TEXFONTS"], &[".ttf", ".ttc", ".TTF", ".TTC", ".dfont"], NONE, false),
    f(&["T42FONTS", "TEXFONTS"], &[".t42", ".T42"], NONE, false),
    f(&["WEB2C"], NONE, NONE, false),
    PROGRAM, PROGRAM,
    f(&["MISCFONTS", "TEXFONTS"], NONE, NONE, false),
    f(&["WEBINPUTS"], &[".web"], &[".ch"], false),
    f(&["CWEBINPUTS"], &[".w", ".web"], &[".ch"], false),
    f(&["ENCFONTS", "TEXFONTS"], &[".enc"], NONE, true),
    f(&["CMAPFONTS", "TEXFONTS"], NONE, NONE, false),
    f(&["SFDFONTS", "TEXFONTS"], &[".sfd"], NONE, true),
    f(&["OPENTYPEFONTS", "TEXFONTS"], &[".otf", ".OTF"], NONE, true),
    f(&["PDFTEXCONFIG"], NONE, NONE, false),
    f(&["LIGFONTS", "TEXFONTS"], &[".lig"], NONE, true),
    f(&["TEXMFSCRIPTS"], NONE, NONE, false),
    f(&["LUAINPUTS"], &[".lua", ".luatex", ".luc", ".luctex", ".texlua", ".texluc", ".tlu"], NONE, true),
    f(&["FONTFEATURES"], &[".fea"], NONE, true),
    f(&["FONTCIDMAPS"], &[".cid", ".cidmap"], NONE, true),
    f(&["MLBIBINPUTS", "BIBINPUTS", "TEXBIB"], &[".mlbib", ".bib"], NONE, true),
    f(&["MLBSTINPUTS", "BSTINPUTS"], &[".mlbst", ".bst"], NONE, true),
    with_default(f(&["CLUAINPUTS"], &[".dll", ".so"], NONE, true), DefaultPath::CLua),
    f(&["RISINPUTS"], &[".ris"], NONE, true),
    f(&["BLTXMLINPUTS"], &[".bltxml"], NONE, true),
];

pub(crate) fn format_def(format: i32) -> Option<&'static FormatDef> {
    usize::try_from(format).ok().and_then(|i| FORMATS.get(i))
}
