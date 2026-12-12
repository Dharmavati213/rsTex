//! Image readers (PNG, JPEG, JBIG2, PDF inclusion); stateless, outputs `Vec<out::Op>`.
#![forbid(unsafe_code)]

mod crypt;
mod enc_tables;
pub mod epdf;
mod filters;
pub mod jbig2;
pub mod jpg;
pub mod out;
mod pdf;
mod pdffont;
pub mod png;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fail(pub Vec<u8>, pub End);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End { PdftexFail, Exit }

impl Fail {
    pub(crate) fn new(s: &str) -> Fail { Fail(s.as_bytes().to_vec(), End::PdftexFail) }
    pub(crate) fn msg(m: Vec<u8>) -> Fail { Fail(m, End::PdftexFail) }
    pub(crate) fn bogus_alloc() -> Fail { Fail(b"Bogus memory allocation size\n".to_vec(), End::Exit) }
    pub(crate) fn xmalloc(size: usize) -> Fail {
        Fail(format!("fatal: memory exhausted (xmalloc of {size} bytes).\n").into_bytes(), End::Exit)
    }
}

impl std::fmt::Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(&String::from_utf8_lossy(&self.0)) }
}

pub const IMAGE_COLOR_B: i32 = 1;
pub const IMAGE_COLOR_C: i32 = 2;
pub const IMAGE_COLOR_I: i32 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageType { None, Pdf, Png, Jpg, Jbig2 }

pub fn check_type_by_header(h: &[u8]) -> ImageType {
    if h.starts_with(b"\xFF\xD8") { ImageType::Jpg }
    else if h.starts_with(b"\x89PNG\r\n\x1A\n") { ImageType::Png }
    else if h.starts_with(b"\x97\x4A\x42\x32\x0D\x0A\x1A\x0A") { ImageType::Jbig2 }
    else if h.starts_with(b"%PDF-1.") { ImageType::Pdf }
    else { ImageType::None }
}

pub fn check_type_by_extension(name: &[u8]) -> ImageType {
    let Some(i) = name.iter().rposition(|&c| c == b'.') else { return ImageType::None; };
    match name[i..].to_ascii_lowercase().as_slice() {
        b".png" => ImageType::Png,
        b".jpg" | b".jpeg" => ImageType::Jpg,
        b".jbig2" | b".jb2" => ImageType::Jbig2,
        b".pdf" => ImageType::Pdf,
        _ => ImageType::None,
    }
}

pub(crate) fn zround(r: f64) -> i32 {
    if r > 2147483647.0 { 2147483647 }
    else if r < -2147483647.0 { -2147483647 }
    else if r >= 0.0 { (r + 0.5) as i32 }
    else { (r - 0.5) as i32 }
}
