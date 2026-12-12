//! Flat list of PDF output operations replayed by the engine.

use std::fmt::Write as _;

pub type Slot = u32;

#[derive(Clone, Copy, Debug, Default)]
pub struct SlotAlloc { next: Slot }

impl SlotAlloc {
    pub fn len(&self) -> usize { self.next as usize }
    pub(crate) fn next(&mut self) -> Slot { let s = self.next; self.next += 1; s }
    pub fn advance(&mut self, n: u32) -> Slot { let s = self.next; self.next += n; s }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjNo { Slot(Slot), Known(i32) }

#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    Puts(Vec<u8>),
    CopyInput { start: usize, len: usize },
    NewObj(Slot),
    Num(Slot),
    BeginDict { obj: ObjNo, level: i32 },
    BeginObj { obj: ObjNo, level: i32 },
    EndDict,
    EndObj,
    BeginStream,
    EndStream,
    Flush,
    TexPrint(Vec<u8>),
    Warn(Vec<u8>),
    EpdfFont { fd_slot: Slot, basefont: Vec<u8>, stem_v: i32, charset: Option<Vec<u8>> },
    EpdfFontName { fd_slot: Slot, fn_slot: Slot },
    Precompressed(u32),
}

pub(crate) struct Writer<'s> {
    pub ops: Vec<Op>,
    pub slots: &'s mut SlotAlloc,
    pub last_byte: u8,
}

const PRINTF_BUF_SIZE: usize = 1024;

impl<'s> Writer<'s> {
    pub fn new(slots: &'s mut SlotAlloc) -> Self { Writer { ops: Vec::new(), slots, last_byte: 0 } }

    fn append(&mut self, s: &[u8]) {
        if let Some(Op::Puts(v)) = self.ops.last_mut() { v.extend_from_slice(s); }
        else { self.ops.push(Op::Puts(s.to_vec())); }
    }

    pub fn puts(&mut self, s: &[u8]) {
        self.append(s);
        if let Some(&c) = s.last() { self.last_byte = c; }
    }

    pub fn printf(&mut self, args: std::fmt::Arguments<'_>) {
        let mut s = String::new();
        let _ = s.write_fmt(args);
        let mut b = s.into_bytes();
        b.truncate(PRINTF_BUF_SIZE - 1);
        self.puts(&b);
    }

    pub fn printf_bytes(&mut self, prefix: &[u8], arg: &[u8], suffix: &[u8]) {
        let mut b = Vec::with_capacity(prefix.len() + arg.len() + suffix.len());
        b.extend_from_slice(prefix);
        b.extend_from_slice(arg);
        b.extend_from_slice(suffix);
        b.truncate(PRINTF_BUF_SIZE - 1);
        self.puts(&b);
    }

    pub fn out(&mut self, c: u8) { self.append(&[c]); }
    pub fn newline(&mut self) { if self.last_byte != b'\n' { self.puts(b"\n"); } }
    pub fn op(&mut self, op: Op) { self.ops.push(op); }
    pub fn new_obj(&mut self) -> Slot { let s = self.slots.next(); self.ops.push(Op::NewObj(s)); s }
    pub fn num(&mut self, s: Slot) { self.ops.push(Op::Num(s)); self.last_byte = b'0'; }
    pub fn copy_input(&mut self, start: usize, len: usize) { self.ops.push(Op::CopyInput { start, len }); }
    pub fn raw(&mut self, data: Vec<u8>) { self.ops.push(Op::Puts(data)); }
}
