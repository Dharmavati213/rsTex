//! PDF I/O primitives: deflate/inflate (`zlib-rs`), MD5, chunked writer, worker pool, number formatting.
#![forbid(unsafe_code)]

pub mod chunk;
pub mod flate;
pub mod md5;
pub mod numfmt;
pub mod workers;

pub use chunk::ChunkWriter;
pub use flate::{Deflater, InflateError, Inflater, LEVEL_CONTENT, LEVEL_FONTFILE, Stream, deflate, deflate_small, inflate, level_for, stored};
pub use md5::Md5;
pub use numfmt::{write_hex, write_int};
pub use workers::DeflatePool;
