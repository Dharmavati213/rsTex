//! Control sequence / environment allowlist for unexpanded cells and labels.

use crate::csnames::STANDARD;

pub trait Policy {
    fn control_sequence(&self, name: &[u8]) -> bool;
    fn environment(&self, name: &[u8]) -> bool;
}

#[derive(Copy, Clone, Debug, Default)]
pub struct StandardLatex;

impl Policy for StandardLatex {
    fn control_sequence(&self, name: &[u8]) -> bool {
        STANDARD.binary_search_by(|s| s.as_bytes().cmp(name)).is_ok()
    }

    fn environment(&self, name: &[u8]) -> bool {
        matches!(
            name,
            b"matrix" | b"pmatrix" | b"bmatrix" | b"Bmatrix" | b"vmatrix" | b"Vmatrix" | b"smallmatrix"
                | b"array" | b"cases" | b"aligned" | b"alignedat" | b"gathered" | b"split" | b"subarray"
        )
    }
}

#[derive(Copy, Clone, Debug, Default)]
pub struct AllowAll;

impl Policy for AllowAll {
    fn control_sequence(&self, _: &[u8]) -> bool { true }
    fn environment(&self, _: &[u8]) -> bool { true }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_sorted_and_safe() {
        assert!(STANDARD.windows(2).all(|w| w[0].as_bytes() < w[1].as_bytes()));
        for s in ["arrow", "ar", "rar", "tikzcdset", "tikzset", "def", "let", "par", "path", "draw", "node", "pgfmatrixnextcell"] {
            assert!(!StandardLatex.control_sequence(s.as_bytes()), "{s}");
        }
        for s in ["alpha", "mathrm", "frac", "displaystyle", "lrcorner", "square", "text", "phantom", "Huge"] {
            assert!(StandardLatex.control_sequence(s.as_bytes()), "{s}");
        }
        assert!(StandardLatex.environment(b"pmatrix") && !StandardLatex.environment(b"tikzcd") && !StandardLatex.environment(b"mine"));
    }
}
