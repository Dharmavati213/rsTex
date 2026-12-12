//! Evaluated diagram records: cells, arrows, labels, settings.

use crate::color::Color;
use crate::expr::Value;
use crate::geom::pt;
use crate::pgfmath::{Sp, Xy};
use crate::scan::Span;
use crate::tips::GtTip;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Unsupported { pub reason: &'static str, pub at: Span }

impl Unsupported {
    pub(crate) const fn new(reason: &'static str, at: Span) -> Unsupported { Unsupported { reason, at } }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum UserKey { Standard, Cd, Tikz }

pub trait UserKeys {
    fn user_key(&self, name: &[u8], out: &mut Vec<u8>) -> UserKey;
    fn default_value(&self, _name: &[u8], _out: &mut Vec<u8>) -> bool { false }
    fn color(&self, _name: &[u8]) -> Option<Color> { None }
    fn color_pgf_cannot_set(&self, _name: &[u8]) -> bool { false }
    fn base_colors(&self) -> bool { true }
}

#[derive(Copy, Clone, Debug, Default)]
pub struct NoUserKeys;

impl UserKeys for NoUserKeys {
    #[inline]
    fn user_key(&self, _name: &[u8], _out: &mut Vec<u8>) -> UserKey { UserKey::Standard }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Anchor {
    Center, West, East, North, South, NorthEast, NorthWest, SouthEast, SouthWest,
    Base, BaseWest, BaseEast, Mid, MidWest, MidEast, Text, RealCenter, RealWest, RealEast,
    Angle(i64),
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) enum End { Home, Rel(i64, i64), Abs(u32, u32), Name(Span) }

#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) enum TipName {
    Cap, ImpliesCap, To, ToReversed, LeftTo, RightTo, DoubleTo, Bar, ImpliesBar,
    LeftHook, RightHook, Implies, PlainTo,
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) enum ArrowStyle { Default, LatinModern, Tikz }

#[derive(Copy, Clone, Debug, PartialEq, Default)]
pub struct Dash { pub n: u8, pub v: [f64; 8] }

impl Dash {
    pub(crate) fn two(a: Sp, b: Sp) -> Dash { Dash { n: 2, v: [pt(a), pt(b), 0.0, 0.0, 0.0, 0.0, 0.0, 0.0] } }
    #[inline] pub fn values(&self) -> &[f64] { &self.v[..usize::from(self.n).min(8)] }
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) struct Curve {
    pub relative: bool, pub out: Sp, pub inn: Sp, pub l_out: Sp, pub l_in: Sp,
    pub min_out: Sp, pub max_out: Sp, pub min_in: Sp, pub max_in: Sp,
}

impl Curve {
    pub(crate) const DEFAULT: Curve = Curve {
        relative: false, out: 45 * crate::pgfmath::PT, inn: 135 * crate::pgfmath::PT,
        l_out: crate::pgfmath::PT, l_in: crate::pgfmath::PT,
        min_out: 0, max_out: 10000 * crate::pgfmath::PT, min_in: 0, max_in: 10000 * crate::pgfmath::PT,
    };
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) struct QuiverCurve { pub pos: Sp, pub height: Value }

#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) enum Shift { Left(Sp), Translate(Xy) }

#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) enum LabelXform { Shift(Xy), Rotate(Sp), Scale(Sp) }

#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum NextCell { #[default] None, Plain, Options(Span) }

#[derive(Copy, Clone, Debug, PartialEq)]
pub enum LabelFont { Script, Text, Command(Span) }

#[derive(Copy, Clone, Debug, PartialEq)]
pub enum Opt { Width(f64), Dash(Dash), Color(Color), SetColor(Color), Stroke(Color), Fill(Color), Opacity(f64), Canvas(f64, f64) }

pub(crate) type OptRange = (u32, u32);

#[derive(Copy, Clone, Debug)]
pub(crate) struct ArrowSpec {
    pub r: u32, pub c: u32, pub start: End, pub end: End,
    pub sa: Option<Anchor>, pub ea: Option<Anchor>,
    pub xlate_s: Xy, pub xlate_e: Xy, pub shiftable: bool, pub shifts: (u32, u32),
    pub lw: Sp, pub tips: [TipName; 2], pub double: bool, pub double_tikz: Option<Sp>,
    pub double_seen: bool, pub double_color: Option<Color>, pub double_bg: bool,
    pub dash: Dash, pub squiggly: bool, pub sq_seg: Sp, pub sq_amp: Sp,
    pub sq_pre: Option<Sp>, pub sq_post: Option<Sp>,
    pub draw: bool, pub phantom: bool, pub phantom_at: u8,
    pub color: Option<Color>, pub text_color: Option<Color>, pub opacity: Option<f64>,
    pub short_s: Sp, pub short_e: Sp, pub pos: Sp, pub swap: bool, pub sloped: bool, pub upside: bool,
    pub curve: Option<Curve>, pub quiver: Option<QuiverCurve>, pub is_loop: bool, pub bend: Sp,
    pub overlay: bool, pub crossing: bool, pub canvas: Xy, pub opts: OptRange, pub labels: (u32, u32),
    pub own_every_label: [Span; 4], pub own_every_label_n: u8,
}

#[derive(Copy, Clone, Debug)]
pub struct LabelSpec {
    pub text: Span, pub font: LabelFont, pub color: Option<Color>,
    pub(crate) raw_swap: bool, pub(crate) raw_opts: Span,
    pub(crate) ixs: Sp, pub(crate) iys: Sp, pub(crate) outer: Option<Sp>,
    pub(crate) min_w: Sp, pub(crate) min_h: Sp, pub(crate) pos: Sp,
    pub(crate) swap: bool, pub(crate) auto: bool, pub(crate) anchor: Anchor, pub(crate) asym: bool,
    pub(crate) fill: Option<Color>, pub(crate) name: Span, pub(crate) alias: Span,
    pub(crate) sloped: bool, pub(crate) upside: bool, pub(crate) overlay: bool,
    pub(crate) xforms: (u32, u32), pub(crate) opts: OptRange,
}

pub(crate) const CELL_IXS: u8 = 1;
pub(crate) const CELL_IYS: u8 = 2;
pub(crate) const CELL_FONT: u8 = 4;
pub(crate) const CELL_ROUNDED: u8 = 8;
pub(crate) const CELL_ALIAS: u8 = 16;
pub(crate) const CELL_HEIGHT: u8 = 32;
pub(crate) const CELL_DEPTH: u8 = 64;

#[derive(Copy, Clone, Debug)]
pub(crate) struct CellOpts {
    pub ixs: Sp, pub iys: Sp, pub font: Span, pub color: Option<Color>,
    pub nodes_color: Option<Color>, pub nodes_set: u8, pub draw: bool, pub rounded: Sp,
    pub alias: Span, pub text_height: Option<Sp>, pub text_depth: Option<Sp>,
    pub opts_base: OptRange, pub opts_nodes: OptRange, pub opts_own: OptRange,
}

#[derive(Copy, Clone, Debug)]
pub struct CellSpec {
    pub row: u32, pub col: u32, pub has_node: bool,
    pub(crate) content: (u32, u32), pub(crate) opts: CellOpts, pub(crate) node_at: Span,
}

impl CellSpec {
    #[inline] pub fn font(&self) -> Span { self.opts.font }
    #[inline] pub fn node_start(&self) -> Option<Span> { (!self.node_at.is_empty()).then_some(self.node_at) }
}

#[derive(Copy, Clone, Debug)]
pub(crate) struct RowSpec { pub first_cell: u32, pub ncells: u32, pub sep: Sp, pub fixed: bool }

#[derive(Copy, Clone, Debug)]
pub(crate) struct ColSpec { pub sep: Sp, pub fixed: bool, pub created_row: u32 }

#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) enum Baseline { Dim(Sp), Node { node: BaseNode, anchor: Anchor, yshift: Sp } }

#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) enum BaseNode { Matrix, Cell(u32, u32), Name(Span), BoundingBox }

#[derive(Copy, Clone, Debug)]
pub(crate) struct Settings {
    pub rowsep: Sp, pub colsep: Sp, pub row_fixed: bool, pub col_fixed: bool,
    pub cell: CellOpts, pub mat_inner: Sp, pub baseline: Baseline, pub bg: Option<Color>,
    pub clearance: Sp, pub math_mode: bool, pub style: ArrowStyle, pub cell_lw: Sp,
    pub nodes_in_empty: bool, pub amp: Span, pub gt: GtTip, pub tips_changed: u16, pub cell_font: bool,
}
