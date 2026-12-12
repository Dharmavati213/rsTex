//! Native tikz-cd geometry and PDF/SVG output.
#![forbid(unsafe_code)]

mod color;
mod csnames;
mod diagram;
mod expr;
mod geom;
mod keys;
mod node;
mod number;
mod parse;
mod path;
mod pgfmath;
mod policy;
mod scan;
mod spec;
mod tips;

pub mod pdf;
pub mod svg;

pub use color::{Color, base_colors};
pub use diagram::{BoxDim, Diagram, DrawList, Item, Layout, PathRef, Role};
pub use geom::{Matrix, Pt, Seg};
pub use number::BpRule;
pub use policy::{AllowAll, Policy, StandardLatex};
pub use scan::Span;
pub use spec::{Anchor, CellSpec, Dash, LabelFont, LabelSpec, NextCell, NoUserKeys, Opt, Unsupported, UserKey, UserKeys};
pub use tips::TipForm;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Ambient font parameters in points (spec §4).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct FontParams {
    pub ex: f64,
    pub em: f64,
    pub rt: f64,
    pub ax: f64,
}

impl FontParams {
    /// article, 10pt, Computer Modern.
    pub const ARTICLE_10PT: FontParams = FontParams { ex: 4.30554, em: 10.00002, rt: 0.39998, ax: 2.5 };
}

#[inline]
pub(crate) fn font_sp(v: f64) -> pgfmath::Sp { geom::sp(v) }

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum BoxRef { Cell(u32), Label(u32) }
