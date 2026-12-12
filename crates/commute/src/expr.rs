//! tikz-cd pgfmath length/number expression subset.

use crate::FontParams;
use crate::pgfmath::{MAX_DIMEN, PT, Sp, divide, mul};
use crate::scan::{Span, is_letter, is_ws};

#[derive(Copy, Clone, Debug, PartialEq)]
pub(crate) struct Value { pub v: Sp, pub units: bool }

pub(crate) struct Ctx { pub font: FontParams, pub lw: Sp }

const MAX_DEPTH: u32 = 32;
struct P<'a> { b: &'a [u8], i: usize, ctx: &'a Ctx }

pub(crate) fn eval(buf: &[u8], s: Span, ctx: &Ctx) -> Option<Value> {
    let b = s.get(buf);
    let mut p = P { b, i: 0, ctx };
    let v = p.expr(0)?;
    p.ws();
    (p.i == b.len()).then_some(v)
}

fn round_digits(b: &[u8], from: usize, to: usize) -> Sp {
    let (mut k, mut a) = ((to - from).min(17), 0);
    while k > 0 { k -= 1; a = (a + Sp::from(b[from + k] - b'0') * 131072) / 10; }
    (a + 1) / 2
}

fn physical(int: Sp, f: Sp, num: Sp, den: Sp) -> Option<Sp> {
    let (mut v, rem) = (int * num / den, int * num % den);
    let f2 = (num * f + PT * rem) / den;
    v += f2 / PT;
    (v < 16384).then_some(v * PT + f2 % PT)
}

impl P<'_> {
    fn ws(&mut self) { while self.i < self.b.len() && is_ws(self.b[self.i]) { self.i += 1; } }
    fn peek(&self) -> u8 { self.b.get(self.i).copied().unwrap_or(0) }

    fn expr(&mut self, depth: u32) -> Option<Value> {
        let mut a = self.term(depth)?;
        loop {
            self.ws();
            match self.peek() {
                b'+' => { self.i += 1; let t = self.term(depth)?; a = Value { v: a.v + t.v, units: a.units || t.units }; }
                b'-' => { self.i += 1; let t = self.term(depth)?; a = Value { v: a.v - t.v, units: a.units || t.units }; }
                _ => return Some(a),
            }
        }
    }

    fn term(&mut self, depth: u32) -> Option<Value> {
        let mut a = self.factor(depth)?;
        loop {
            self.ws();
            match self.peek() {
                b'*' => { self.i += 1; let t = self.factor(depth)?; a = Value { v: mul(t.v, a.v), units: a.units || t.units }; }
                b'/' => { self.i += 1; let t = self.factor(depth)?; a = Value { v: divide(a.v, t.v)?, units: a.units || t.units }; }
                _ => return Some(a),
            }
        }
    }

    fn factor(&mut self, depth: u32) -> Option<Value> {
        if depth >= MAX_DEPTH { return None; }
        self.ws();
        match self.peek() {
            b'+' => { self.i += 1; self.factor(depth + 1) }
            b'-' => { self.i += 1; let t = self.factor(depth + 1)?; Some(Value { v: -t.v, units: t.units }) }
            b'(' => {
                self.i += 1;
                let v = self.expr(depth + 1)?;
                self.ws();
                if self.peek() != b')' { return None; }
                self.i += 1;
                Some(v)
            }
            b'\\' => self.linewidth(PT),
            b'0'..=b'9' | b'.' => self.number(),
            c if is_letter(c) => self.word(),
            _ => None,
        }
    }

    fn linewidth(&mut self, k: Sp) -> Option<Value> {
        const NAME: &[u8] = b"\\pgflinewidth";
        if self.b.get(self.i..self.i + NAME.len()) != Some(NAME) { return None; }
        self.i += NAME.len();
        (!is_letter(self.peek())).then_some(Value { v: mul(k, self.ctx.lw), units: true })
    }

    fn number(&mut self) -> Option<Value> {
        let (mut int, mut digits) = (0 as Sp, 0u32);
        while self.peek().is_ascii_digit() {
            int = int.saturating_mul(10).saturating_add(Sp::from(self.peek() - b'0'));
            self.i += 1; digits += 1;
        }
        let mut f = 0;
        if self.peek() == b'.' {
            self.i += 1;
            let from = self.i;
            while self.peek().is_ascii_digit() { self.i += 1; digits += 1; }
            f = round_digits(self.b, from, self.i);
        }
        if digits == 0 { return None; }
        if self.b.get(self.i..self.i + 2) == Some(b"sp") && int <= MAX_DIMEN {
            self.i += 2;
            return Some(Value { v: int, units: true });
        }
        if int >= 16384 { return None; }
        let v = int * PT + f;
        self.ws();
        if self.peek() == b'\\' { return self.linewidth(v); }
        let font = self.ctx.font;
        let scaled = match self.b.get(self.i..self.i + 2) {
            Some(b"pt") => v,
            Some(b"cm") => physical(int, f, 7227, 254)?,
            Some(b"mm") => physical(int, f, 7227, 2540)?,
            Some(b"bp") => physical(int, f, 7227, 7200)?,
            Some(b"in") => physical(int, f, 7227, 100)?,
            Some(b"pc") => physical(int, f, 12, 1)?,
            Some(b"cc") => physical(int, f, 14856, 1157)?,
            Some(b"dd") => physical(int, f, 1238, 1157)?,
            Some(b"ex") => mul(v, crate::font_sp(font.ex)),
            Some(b"em") => mul(v, crate::font_sp(font.em)),
            _ => return Some(Value { v, units: false }),
        };
        if self.b.get(self.i + 2).copied().is_some_and(is_letter) { return None; }
        self.i += 2;
        (scaled.abs() <= MAX_DIMEN).then_some(Value { v: scaled, units: true })
    }

    fn word(&mut self) -> Option<Value> {
        let start = self.i;
        while is_letter(self.peek()) || self.peek() == b'_' { self.i += 1; }
        let f = self.ctx.font;
        match &self.b[start..self.i] {
            b"rule_thickness" => Some(Value { v: crate::font_sp(f.rt), units: true }),
            b"axis_height" => Some(Value { v: crate::font_sp(f.ax), units: true }),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pgfmath::dec;

    fn ev(s: &str) -> Option<(Sp, bool)> {
        let ctx = Ctx { font: FontParams { ex: 4.0, em: 10.0, rt: 0.4, ax: 2.5 }, lw: PT / 2 };
        eval(s.as_bytes(), Span::new(0, s.len()), &ctx).map(|v| (v.v, v.units))
    }

    #[test]
    fn expr_eval_and_rejects() {
        for (s, w) in [
            ("3pt", (3 * PT, true)), ("2.5em", (25 * PT, true)), ("10pt+1ex", (14 * PT, true)),
            ("+0.5ex", (2 * PT, true)), (".5*1ex", (2 * PT, true)), ("7\\pgflinewidth", (7 * PT / 2, true)),
            ("\\pgflinewidth", (PT / 2, true)), ("2*rule_thickness", (2 * crate::font_sp(0.4), true)),
            ("(1pt+1pt)/2", (PT, true)), ("5mm", (dec(b"14.22636"), true)), ("1cm", (dec(b"28.45274"), true)),
            ("1in", (dec(b"72.26999"), true)), ("1bp", (dec(b"1.00374"), true)), ("1pc", (12 * PT, true)),
            ("65536sp", (PT, true)), ("-(1)", (-PT, false)), ("0.5", (PT / 2, false)), ("2", (2 * PT, false)),
            ("2.4", (dec(b"2.4"), false)), ("0.56", (36700, false)), ("1.15", (75366, false)),
        ] {
            assert_eq!(ev(s), Some(w), "{s}");
        }
        for s in ["", "1pt+", "foo", "1foo", "\\the\\dimen0", "1/0", "(1", "1pt)", "2^3", "1ptx", "--"] {
            assert_eq!(ev(s), None, "{s}");
        }
        assert_eq!(ev(&"(".repeat(100_000)), None);
        assert_eq!(ev(&"-".repeat(100_000)), None);
    }
}
