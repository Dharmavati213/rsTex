//! PDF reader following xpdf 4.06 (Object, Dict, Array, Lexer, Parser, XRef, Catalog, Page, PDFDoc).

use crate::crypt::{self, Crypt};
use crate::filters;
use std::collections::HashMap;
use std::sync::Arc;

const OBJECT_RECURSION_LIMIT: i32 = 500;
const XREF_SEARCH_SIZE: usize = 1024;
const HEADER_SEARCH_SIZE: usize = 1024;
const TOK_BUF_SIZE: usize = 128;
const OBJ_CACHE_SIZE: usize = 32;
const DICT_INDEX_MIN: usize = 32;
const XREF_ENTRIES_MAX: usize = i32::MAX as usize / 16;

const SPECIAL: [u8; 256] = {
    let mut t = [0u8; 256];
    let ws = [0usize, 9, 10, 12, 13, 32];
    let dl = [b'%', b'(', b')', b'/', b'<', b'>', b'[', b']', b'{', b'}'];
    let mut i = 0;
    while i < ws.len() { t[ws[i]] = 1; i += 1; }
    i = 0;
    while i < dl.len() { t[dl[i] as usize] = 2; i += 1; }
    t
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cmd { LBracket, RBracket, LDict, RDict, Ref, Obj, EndObj, Stream, EndStream, Id, Other }

#[derive(Clone, Debug)]
pub enum Object {
    Bool(bool), Int(i32), Real(f64), Str(Arc<Vec<u8>>), Name(Arc<Vec<u8>>), Null,
    Array(Arc<Vec<Object>>), Dict(Arc<Dict>), Stream(Arc<StreamObj>), Ref(i32, i32),
    Cmd(Cmd), Error, Eof, None,
}

impl Object {
    #[inline] fn is_static_cmd(&self, cmd: Cmd) -> bool { matches!(self, Object::Cmd(c) if *c == cmd) }
    pub fn is_null(&self) -> bool { matches!(self, Object::Null) }
    pub fn is_name(&self, s: &[u8]) -> bool { matches!(self, Object::Name(n) if n.as_slice() == s) }
    pub fn as_num(&self) -> Option<f64> {
        match self { Object::Int(i) => Some(*i as f64), Object::Real(r) => Some(*r), _ => None }
    }
    pub fn type_name(&self) -> &'static str {
        match self {
            Object::Bool(_) => "boolean", Object::Int(_) => "integer", Object::Real(_) => "real",
            Object::Str(_) => "string", Object::Name(_) => "name", Object::Null => "null",
            Object::Array(_) => "array", Object::Dict(_) => "dictionary", Object::Stream(_) => "stream",
            Object::Ref(..) => "ref", Object::Cmd(_) => "cmd", Object::Error => "error",
            Object::Eof => "eof", Object::None => "none",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Dict { entries: Vec<(Vec<u8>, Object)>, index: HashMap<Vec<u8>, usize> }

impl Dict {
    pub fn len(&self) -> usize { self.entries.len() }
    fn position(&self, key: &[u8]) -> Option<usize> {
        if self.entries.len() > DICT_INDEX_MIN { self.index.get(key).copied() }
        else { self.entries.iter().position(|(k, _)| k == key) }
    }
    pub(crate) fn add(&mut self, key: Vec<u8>, val: Object) {
        if let Some(i) = self.position(&key) { self.entries[i].1 = val; return; }
        let n = self.entries.len();
        if n == DICT_INDEX_MIN {
            for (i, (k, _)) in self.entries.iter().enumerate() { self.index.insert(k.clone(), i); }
        }
        if n >= DICT_INDEX_MIN { self.index.insert(key.clone(), n); }
        self.entries.push((key, val));
    }
    pub fn get_nf(&self, key: &[u8]) -> Object {
        self.position(key).map_or(Object::Null, |i| self.entries[i].1.clone())
    }
    pub fn key(&self, i: usize) -> &[u8] { &self.entries[i].0 }
    pub fn val_nf(&self, i: usize) -> Object { self.entries[i].1.clone() }
}

#[derive(Debug)]
pub struct StreamObj {
    pub dict: Arc<Dict>, pub start: usize, pub length: u64, has_xref: bool, decrypt: Option<(i32, i32)>,
}

#[derive(Debug)]
pub struct Decoded { pub data: Vec<u8>, pub unsupported: Option<Vec<u8>> }

struct Lexer { data: Arc<[u8]>, pos: u64, end: u64, exhausted: bool }

impl Lexer {
    fn new(data: Arc<[u8]>, pos: u64, end: u64) -> Self { Lexer { data, pos, end, exhausted: false } }
    fn get_char(&mut self) -> i32 {
        if self.exhausted { return -1; }
        if self.pos < self.end { let c = self.data[self.pos as usize] as i32; self.pos += 1; c }
        else { self.exhausted = true; -1 }
    }
    fn look_char(&self) -> i32 {
        if !self.exhausted && self.pos < self.end { self.data[self.pos as usize] as i32 } else { -1 }
    }
    fn skip_to_next_line(&mut self) {
        loop {
            match self.get_char() {
                -1 | 10 => return,
                13 => { if self.look_char() == 10 { self.get_char(); } return; }
                _ => {}
            }
        }
    }

    fn get_obj(&mut self) -> Object {
        let mut comment = false;
        let ch = loop {
            let c = self.get_char();
            if c == -1 { return Object::Eof; }
            if comment { if c == 13 || c == 10 { comment = false; } }
            else if c == b'%' as i32 { comment = true; }
            else if SPECIAL[c as usize] != 1 { break c as u8; }
        };
        match ch {
            b'0'..=b'9' | b'+' | b'-' | b'.' => self.number(ch),
            b'(' => self.string(),
            b'/' => self.name(),
            b'[' => Object::Cmd(Cmd::LBracket),
            b']' => Object::Cmd(Cmd::RBracket),
            b'<' => if self.look_char() == b'<' as i32 { self.get_char(); Object::Cmd(Cmd::LDict) } else { self.hex_string() },
            b'>' => if self.look_char() == b'>' as i32 { self.get_char(); Object::Cmd(Cmd::RDict) } else { Object::Error },
            b')' | b'{' | b'}' => Object::Error,
            _ => {
                let (mut buf, mut n) = ([0u8; TOK_BUF_SIZE], 1);
                buf[0] = ch;
                loop {
                    let c = self.look_char();
                    if c == -1 || SPECIAL[c as usize] != 0 { break; }
                    self.get_char();
                    if n + 1 == TOK_BUF_SIZE { break; }
                    buf[n] = c as u8; n += 1;
                }
                match &buf[..n] {
                    b"true" => Object::Bool(true), b"false" => Object::Bool(false), b"null" => Object::Null,
                    b"R" => Object::Cmd(Cmd::Ref), b"obj" => Object::Cmd(Cmd::Obj), b"endobj" => Object::Cmd(Cmd::EndObj),
                    b"stream" => Object::Cmd(Cmd::Stream), b"endstream" => Object::Cmd(Cmd::EndStream),
                    b"ID" => Object::Cmd(Cmd::Id), _ => Object::Cmd(Cmd::Other),
                }
            }
        }
    }

    fn number(&mut self, first: u8) -> Object {
        let is_digit = |c: i32| (b'0' as i32..=b'9' as i32).contains(&c);
        let (mut neg, mut double_minus, mut xf, mut xi, mut real) = (false, false, 0.0f64, 0i32, false);
        match first {
            b'+' => {}
            b'-' => {
                neg = true;
                if self.look_char() == b'-' as i32 {
                    double_minus = true;
                    while { self.get_char(); self.look_char() == b'-' as i32 } {}
                }
            }
            b'.' => real = true,
            _ => { xi = (first - b'0') as i32; xf = xi as f64; }
        }
        if !real {
            loop {
                let c = self.look_char();
                if is_digit(c) {
                    self.get_char();
                    xi = xi.wrapping_mul(10).wrapping_add(c - b'0' as i32);
                    if xf < 1e20 { xf = xf * 10.0 + (c - b'0' as i32) as f64; }
                } else if c == b'.' as i32 { self.get_char(); real = true; break; }
                else { break; }
            }
        }
        if !real {
            while { let c = self.look_char(); c == b'-' as i32 || is_digit(c) } { self.get_char(); }
            if neg { xi = xi.wrapping_neg(); }
            if double_minus { xi = 0; }
            return Object::Int(xi);
        }
        let mut scale = 0.1f64;
        loop {
            let c = self.look_char();
            if c == b'-' as i32 { self.get_char(); continue; }
            if !is_digit(c) { break; }
            self.get_char();
            xf += scale * (c - b'0' as i32) as f64;
            scale *= 0.1;
        }
        while { let c = self.look_char(); c == b'-' as i32 || is_digit(c) } { self.get_char(); }
        Object::Real(if neg { -xf } else { xf })
    }

    fn string(&mut self) -> Object {
        let (mut s, mut num_paren, mut done) = (Vec::new(), 1, false);
        while !done {
            let mut c2 = -1;
            let c = self.get_char();
            match c {
                -1 => done = true,
                0x28 => { num_paren += 1; c2 = c; }
                0x29 => { num_paren -= 1; if num_paren == 0 { done = true; } else { c2 = c; } }
                0x0d => { if self.look_char() == 10 { self.get_char(); } c2 = 10; }
                0x5c => match self.get_char() {
                    0x6e => c2 = 10, 0x72 => c2 = 13, 0x74 => c2 = 9, 0x62 => c2 = 8, 0x66 => c2 = 12,
                    c @ (0x5c | 0x28 | 0x29) => c2 = c,
                    c @ 0x30..=0x37 => {
                        c2 = c - 0x30;
                        for _ in 0..2 {
                            let cn = self.look_char();
                            if !(0x30..=0x37).contains(&cn) { break; }
                            self.get_char(); c2 = (c2 << 3) + (cn - 0x30);
                        }
                    }
                    0x0d => { if self.look_char() == 10 { self.get_char(); } }
                    0x0a => {}
                    -1 => done = true,
                    c => c2 = c,
                },
                _ => c2 = c,
            }
            if c2 != -1 { s.push(c2 as u8); }
        }
        Object::Str(Arc::new(s))
    }

    fn name(&mut self) -> Object {
        let hex = |c: i32| match c {
            0x30..=0x39 => Some(c - 0x30), 0x41..=0x46 => Some(c - 0x41 + 10),
            0x61..=0x66 => Some(c - 0x61 + 10), _ => None,
        };
        let (mut s, mut invalid) = (Vec::new(), false);
        loop {
            let mut c = self.look_char();
            if c == -1 || SPECIAL[c as usize] != 0 { break; }
            self.get_char();
            if c == b'#' as i32 && let Some(h1) = hex(self.look_char()) {
                c = h1; self.get_char();
                if let Some(h2) = hex(self.look_char()) {
                    c = (c << 4) + h2; self.get_char();
                    if c == 0 { invalid = true; }
                }
            }
            s.push(c as u8);
        }
        if invalid { Object::Error } else { Object::Name(Arc::new(s)) }
    }

    fn hex_string(&mut self) -> Object {
        let (mut s, mut m, mut c2, mut n_err) = (Vec::new(), 0, 0i32, 0);
        while n_err < 100 {
            let c = self.get_char();
            if c == b'>' as i32 || c == -1 { break; }
            if SPECIAL[c as usize] != 1 {
                c2 = c2.wrapping_shl(4);
                match c {
                    0x30..=0x39 => c2 += c - 0x30, 0x41..=0x46 => c2 += c - 0x41 + 10,
                    0x61..=0x66 => c2 += c - 0x61 + 10, _ => n_err += 1,
                }
                m += 1;
                if m == 2 { s.push(c2 as u8); c2 = 0; m = 0; }
            }
        }
        if m == 1 { s.push((c2 << 4) as u8); }
        Object::Str(Arc::new(s))
    }
}

struct Parser {
    lexer: Lexer, buf1: Object, buf2: Object, inline_img: i32,
    allow_streams: bool, key: Option<(Crypt, i32, i32)>,
}

impl Parser {
    fn new(mut lexer: Lexer, allow_streams: bool) -> Self {
        let (buf1, buf2) = (lexer.get_obj(), lexer.get_obj());
        Parser { lexer, buf1, buf2, inline_img: 0, allow_streams, key: None }
    }

    fn shift(&mut self) {
        if self.inline_img > 0 { self.inline_img = if self.inline_img < 2 { self.inline_img + 1 } else { 0 }; }
        else if self.buf2.is_static_cmd(Cmd::Id) { self.lexer.get_char(); self.inline_img = 1; }
        self.buf1 = std::mem::replace(&mut self.buf2, Object::Null);
        if self.inline_img <= 0 { self.buf2 = self.lexer.get_obj(); }
    }

    fn get_obj(&mut self, mut doc: Option<&mut Doc>, simple_only: bool, recursion: i32) -> Object {
        if self.inline_img == 2 {
            self.buf1 = self.lexer.get_obj(); self.buf2 = self.lexer.get_obj(); self.inline_img = 0;
        }
        if !simple_only && recursion < OBJECT_RECURSION_LIMIT && self.buf1.is_static_cmd(Cmd::LBracket) {
            self.shift();
            let mut a = Vec::new();
            while !self.buf1.is_static_cmd(Cmd::RBracket) && !matches!(self.buf1, Object::Eof) {
                a.push(self.get_obj(doc.as_deref_mut(), false, recursion + 1));
            }
            self.shift();
            Object::Array(Arc::new(a))
        } else if !simple_only && recursion < OBJECT_RECURSION_LIMIT && self.buf1.is_static_cmd(Cmd::LDict) {
            self.shift();
            let mut d = Dict::default();
            while !self.buf1.is_static_cmd(Cmd::RDict) && !matches!(self.buf1, Object::Eof) {
                if let Object::Name(key) = &self.buf1 {
                    let key = key.as_ref().clone();
                    self.shift();
                    if matches!(self.buf1, Object::Eof | Object::Error) { break; }
                    let v = self.get_obj(doc.as_deref_mut(), false, recursion + 1);
                    d.add(key, v);
                } else { self.shift(); }
            }
            let dict = Arc::new(d);
            if self.allow_streams && self.buf2.is_static_cmd(Cmd::Stream) {
                self.make_stream(doc, &dict, recursion + 1).map_or(Object::Error, |s| Object::Stream(Arc::new(s)))
            } else { self.shift(); Object::Dict(dict) }
        } else if let Object::Int(num) = self.buf1 {
            self.shift();
            if let Object::Int(gno) = self.buf1 && self.buf2.is_static_cmd(Cmd::Ref) {
                let r = if num >= 0 && gno >= 0 { Object::Ref(num, gno) } else { Object::Error };
                self.shift(); self.shift();
                return r;
            }
            Object::Int(num)
        } else {
            let o = match (&self.buf1, &self.key) {
                (Object::Str(s), Some((c, n, g))) => Object::Str(Arc::new(crypt::decrypt(c, *n, *g, s))),
                _ => self.buf1.clone(),
            };
            self.shift();
            o
        }
    }

    fn make_stream(&mut self, mut doc: Option<&mut Doc>, dict: &Arc<Dict>, recursion: i32) -> Option<StreamObj> {
        self.lexer.skip_to_next_line();
        if self.lexer.exhausted { return None; }
        let (pos, has_xref) = (self.lexer.pos, doc.is_some());
        let (mut have_length, mut length) = (false, 0u64);
        if let Some(e) = doc.as_ref().and_then(|d| d.get_stream_end(pos)) {
            length = e - pos; have_length = true;
        } else {
            let obj = match doc.as_deref_mut() {
                Some(d) => d.lookup_r(dict, b"Length", recursion),
                None => dict.get_nf(b"Length"),
            };
            if let Object::Int(n) = obj { length = n as u32 as u64; have_length = true; }
        }
        if self.lexer.exhausted { return None; }
        let end = self.lexer.end;
        if !have_length {
            let (mut p, mut found) = (pos, false);
            while p < end {
                let c = self.lexer.data[p as usize]; p += 1;
                if c == b'e' {
                    let n = (end - p).min(8);
                    let hit = &self.lexer.data[p as usize..(p + n) as usize] == b"ndstream";
                    p += n;
                    if hit { length = p - 9 - pos; found = true; break; }
                }
            }
            self.lexer.pos = p;
            if !found { return None; }
        } else {
            let (mut p, mut c) = (pos.saturating_add(length), -1);
            for _ in 0..100 {
                c = if p < end { let v = self.lexer.data[p as usize] as i32; p += 1; v } else { -1 };
                if !filters::lexer_is_space(c) { break; }
            }
            let mut found = false;
            if c == b'e' as i32 {
                let n = (end - p).min(8);
                found = &self.lexer.data[p as usize..(p + n) as usize] == b"ndstream";
                p += n;
            }
            if !found { length += 5000; }
            self.lexer.pos = p;
        }
        let mut decrypt = None;
        if let (Some((_, n, g)), Some(d)) = (&self.key, doc) {
            let f = d.lookup_r(dict, b"Filter", recursion);
            let marked = match &f {
                Object::Array(a) if !a.is_empty() => d.resolve(&a[0], recursion).is_name(b"Crypt"),
                o => o.is_name(b"Crypt"),
            };
            if !marked { decrypt = Some((*n, *g)); }
        }
        Some(StreamObj { dict: dict.clone(), start: pos as usize, length, has_xref, decrypt })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum EntryType { Free, Uncompressed, Compressed }

#[derive(Clone, Copy, Debug)]
struct XRefEntry { offset: i64, gno: i32, ty: EntryType }

const FREE_ENTRY: XRefEntry = XRefEntry { offset: -1, gno: 0, ty: EntryType::Free };

struct ObjectStream { nums: Vec<i32>, objs: Vec<Object> }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenError { Bad, Encrypted, Bogus }

#[derive(Clone, Debug)]
pub struct PageAttrs {
    pub media_box: [f64; 4], pub crop_box: [f64; 4], have_crop_box: bool,
    pub bleed_box: [f64; 4], pub trim_box: [f64; 4], pub art_box: [f64; 4],
    pub rotate: i32, pub group: Object, pub resources: Object,
}

impl Default for PageAttrs {
    fn default() -> Self {
        let b = [0.0, 0.0, 50.0, 50.0];
        PageAttrs {
            media_box: b, crop_box: b, have_crop_box: false, bleed_box: b, trim_box: b, art_box: b,
            rotate: 0, group: Object::Null, resources: Object::Null,
        }
    }
}

fn clamp_box(v: &mut f64, lo: f64, hi: f64) { if *v < lo { *v = lo; } else if *v > hi { *v = hi; } }

fn clip_to(b: &mut [f64; 4], r: &[f64; 4]) {
    clamp_box(&mut b[0], r[0], r[2]); clamp_box(&mut b[2], r[0], r[2]);
    clamp_box(&mut b[1], r[1], r[3]); clamp_box(&mut b[3], r[1], r[3]);
}

#[derive(Clone, Debug)]
pub struct Page { pub attrs: PageAttrs, pub contents: Object }

struct PageTreeNode { r: (i32, i32), count: i32, parent: Option<usize>, kids: Option<Vec<usize>>, attrs: Option<PageAttrs> }

pub struct Doc {
    data: Arc<[u8]>, start: u64, entries: Vec<XRefEntry>, last: i32, trailer: Object, root: (i32, i32),
    stream_ends: Vec<u64>, objstrs: HashMap<i32, Arc<ObjectStream>>,
    obj_cache: [Option<(i32, i32, Object)>; OBJ_CACHE_SIZE],
    crypt: Option<Crypt>, may_print: bool, pdf_version: f64,
    nodes: Vec<PageTreeNode>, num_pages: i32, pages: Vec<Option<Page>>, page_refs: Vec<(i32, i32)>,
    dests: Object, name_tree: Object, bogus: bool,
}

impl Doc {
    pub fn open(data: Vec<u8>) -> Result<Doc, OpenError> {
        let mut doc = Doc {
            data: data.into(), start: 0, entries: Vec::new(), last: -1, trailer: Object::None, root: (0, 0),
            stream_ends: Vec::new(), objstrs: HashMap::new(), obj_cache: [const { None }; OBJ_CACHE_SIZE],
            crypt: None, may_print: true, pdf_version: 0.0, nodes: Vec::new(), num_pages: 0,
            pages: Vec::new(), page_refs: Vec::new(), dests: Object::Null, name_tree: Object::Null, bogus: false,
        };
        doc.check_header();
        match doc.setup2(false) {
            Ok(()) => {}
            Err(e @ (OpenError::Encrypted | OpenError::Bogus)) => return Err(e),
            Err(OpenError::Bad) => { doc.reset_xref(); doc.setup2(true)?; }
        }
        if !doc.may_print { return Err(OpenError::Encrypted); }
        Ok(doc)
    }

    pub fn pdf_version(&self) -> f64 { self.pdf_version }
    pub fn num_pages(&self) -> i32 { self.num_pages }
    pub fn data(&self) -> &[u8] { &self.data }
    fn file_len(&self) -> u64 { self.data.len() as u64 }

    fn reset_xref(&mut self) {
        self.entries.clear(); self.last = -1; self.trailer = Object::None; self.root = (0, 0);
        self.stream_ends.clear(); self.objstrs.clear(); self.obj_cache = [const { None }; OBJ_CACHE_SIZE];
        self.crypt = None; self.may_print = true;
        self.nodes.clear(); self.num_pages = 0; self.pages.clear(); self.page_refs.clear();
    }

    fn check_header(&mut self) {
        let mut hdr = [0u8; HEADER_SEARCH_SIZE + 1];
        let n = self.data.len().min(HEADER_SEARCH_SIZE);
        hdr[..n].copy_from_slice(&self.data[..n]);
        let Some(i) = (0..HEADER_SEARCH_SIZE - 5).find(|&i| &hdr[i..i + 5] == b"%PDF-") else { return; };
        self.start = i as u64;
        let rest = &hdr[i + 5..];
        let rest = &rest[..rest.iter().position(|&c| c == 0).unwrap_or(rest.len())];
        let is_delim = |c: u8| matches!(c, b' ' | b'\t' | b'\n' | b'\r');
        let Some(s) = rest.iter().position(|&c| !is_delim(c)) else { return; };
        let rest = &rest[s..];
        let e = rest.iter().position(|&c| is_delim(c)).unwrap_or(rest.len());
        self.pdf_version = atof(&rest[..e]);
    }

    fn setup2(&mut self, repair: bool) -> Result<(), OpenError> {
        if !self.xref_init(repair) { return Err(if self.bogus { OpenError::Bogus } else { OpenError::Bad }); }
        if let Object::Dict(encrypt) = self.trailer_lookup(b"Encrypt") {
            let id = self.trailer_lookup(b"ID");
            match crypt::check_encryption(self, &encrypt, &id) {
                crypt::Check::None => {}
                crypt::Check::Key(c, may_print) => {
                    self.crypt = Some(c); self.may_print = may_print;
                    self.objstrs.clear(); self.obj_cache = [const { None }; OBJ_CACHE_SIZE];
                }
                crypt::Check::Refused => return Err(OpenError::Encrypted),
            }
        }
        let Object::Dict(cat) = self.fetch(self.root.0, self.root.1, 0) else { return Err(OpenError::Bad); };
        if !self.read_page_tree(&cat) { return Err(OpenError::Bad); }
        self.dests = self.lookup(&cat, b"Dests");
        self.name_tree = match self.lookup(&cat, b"Names") {
            Object::Dict(n) => self.lookup(&n, b"Dests"),
            _ => Object::Null,
        };
        Ok(())
    }

    fn xref_init(&mut self, repair: bool) -> bool {
        if repair {
            if !self.construct_xref() { return false; }
        } else {
            let mut pos = self.get_start_xref();
            if pos == 0 { return false; }
            let (mut pos_set, mut ok) = (Vec::new(), true);
            while self.read_xref(&mut pos, &mut pos_set, false, &mut ok) {}
            if !ok { return false; }
        }
        let root = match &self.trailer { Object::Dict(d) => d.get_nf(b"Root"), _ => Object::Null };
        if let Object::Ref(n, g) = root { self.root = (n, g); true } else { self.construct_xref() }
    }

    fn get_start_xref(&self) -> u64 {
        let buf = &self.data[self.data.len().saturating_sub(XREF_SEARCH_SIZE)..];
        let n = buf.len();
        let Some(i) = (0..n.saturating_sub(8)).rev().find(|&i| &buf[i..i + 9] == b"startxref") else { return 0; };
        let mut p = i + 9;
        while p < n && matches!(buf[p], 0x20 | 0x09..=0x0d) { p += 1; }
        let mut x = 0u64;
        while p < n && buf[p].is_ascii_digit() {
            let d = (buf[p] - b'0') as u64;
            if x > (i64::MAX as u64 - d) / 10 { break; }
            x = 10 * x + d; p += 1;
        }
        x
    }

    fn file_lexer(&self, pos: u64) -> Lexer { Lexer::new(self.data.clone(), pos, self.file_len()) }

    fn read_xref(&mut self, pos: &mut u64, pos_set: &mut Vec<u64>, hybrid: bool, ok: &mut bool) -> bool {
        if pos_set.contains(pos) { return false; }
        pos_set.push(*pos);
        let at = self.start.saturating_add(*pos);
        let n = self.file_len().saturating_sub(at).min(100) as usize;
        let buf = if n > 0 { &self.data[at as usize..at as usize + n] } else { &[] };
        let i = buf.iter().position(|&c| !filters::lexer_is_space(c as i32)).unwrap_or(n);
        if !hybrid && i + 4 < n && &buf[i..i + 4] == b"xref" && filters::lexer_is_space(buf[i + 4] as i32) {
            return self.read_xref_table(pos, i + 5, pos_set, ok);
        }
        let mut parser = Parser::new(self.file_lexer(at), true);
        let fail = |ok: &mut bool| { if !hybrid { *ok = false; } false };
        if !matches!(parser.get_obj(None, true, 0), Object::Int(_))
            || !matches!(parser.get_obj(None, true, 0), Object::Int(_))
            || !parser.get_obj(None, true, 0).is_static_cmd(Cmd::Obj)
        {
            return fail(ok);
        }
        let Object::Stream(s) = parser.get_obj(None, false, 0) else { return fail(ok); };
        self.read_xref_stream(&s, pos, ok)
    }

    fn grow_to(&mut self, n: usize) -> bool {
        if n > self.entries.len() {
            if n >= XREF_ENTRIES_MAX { self.bogus = true; return false; }
            self.entries.resize(n, FREE_ENTRY);
        }
        true
    }

    fn read_xref_table(&mut self, pos: &mut u64, offset: usize, pos_set: &mut Vec<u64>, ok: &mut bool) -> bool {
        let (mut p, len, data) = (self.start.saturating_add(*pos).saturating_add(offset as u64), self.file_len(), self.data.clone());
        let getc = |p: &mut u64| if *p < len { let c = data[*p as usize] as i32; *p += 1; c } else { -1 };
        let sp = filters::lexer_is_space;
        let next_ns = |p: &mut u64| loop { let c = getc(p); if !sp(c) { break c; } };
        let is_dig = |c: i32| (b'0' as i32..=b'9' as i32).contains(&c);
        macro_rules! err1 { () => {{ *ok = false; return false; }}; }
        loop {
            let mut c = next_ns(&mut p);
            if c == b't' as i32 {
                let mut w = [0u8; 6];
                for s in &mut w { let v = getc(&mut p); if v < 0 { err1!(); } *s = v as u8; }
                if &w != b"railer" { err1!(); }
                break;
            }
            if !is_dig(c) { err1!(); }
            let mut first = 0i32;
            loop {
                let d = c - b'0' as i32;
                if first > (i32::MAX - d) / 10 { err1!(); }
                first = first * 10 + d; c = getc(&mut p);
                if !is_dig(c) { break; }
            }
            if !sp(c) { err1!(); }
            c = next_ns(&mut p);
            let mut n = 0i32;
            loop {
                let d = c - b'0' as i32;
                if d < -(i32::MAX / 10) || n > i32::MAX.wrapping_sub(d) / 10 { err1!(); }
                n = n.wrapping_mul(10).wrapping_add(d); c = getc(&mut p);
                if !is_dig(c) { break; }
            }
            if !sp(c) || first > i32::MAX - n { err1!(); }
            if first + n > self.entries.len() as i32 {
                let mut ns = if self.entries.is_empty() { 512i64 } else { self.entries.len() as i64 };
                loop {
                    if ns > (i32::MAX / 2) as i64 { err1!(); }
                    ns <<= 1;
                    if (first + n) as i64 <= ns { break; }
                }
                if !self.grow_to(ns as usize) { err1!(); }
            }
            let mut i = first;
            while i < first + n {
                c = next_ns(&mut p);
                let mut off = 0i64;
                loop { off = off.wrapping_mul(10).wrapping_add((c - b'0' as i32) as i64); c = getc(&mut p); if !is_dig(c) { break; } }
                if !sp(c) { err1!(); }
                c = next_ns(&mut p);
                let mut gno = 0i32;
                loop { gno = gno.wrapping_mul(10).wrapping_add(c - b'0' as i32); c = getc(&mut p); if !is_dig(c) { break; } }
                if !sp(c) { err1!(); }
                let ty = match next_ns(&mut p) { 0x6e => EntryType::Uncompressed, 0x66 => EntryType::Free, _ => err1!() };
                if !sp(getc(&mut p)) { err1!(); }
                if i >= 0 && self.entries[i as usize].offset == -1 {
                    self.entries[i as usize] = XRefEntry { offset: off, gno, ty };
                    if i == 1 && first == 1 && off == 0 && gno == 65535 && ty == EntryType::Free {
                        i = 0; first = 0;
                        self.entries[0] = self.entries[1]; self.entries[1].offset = -1;
                    }
                    if i > self.last { self.last = i; }
                }
                i += 1;
            }
        }
        let mut parser = Parser::new(self.file_lexer(p), true);
        let Object::Dict(d) = parser.get_obj(None, false, 0) else { err1!(); };
        let more = match d.get_nf(b"Prev") {
            Object::Int(n) | Object::Ref(n, _) => { *pos = n as u32 as u64; true }
            _ => false,
        };
        if matches!(self.trailer, Object::None) { self.trailer = Object::Dict(d.clone()); }
        if let Object::Int(n) = d.get_nf(b"XRefStm") {
            let mut pos2 = n as u32 as u64;
            self.read_xref(&mut pos2, pos_set, true, ok);
            if !*ok { err1!(); }
        }
        more
    }

    fn read_xref_stream(&mut self, s: &Arc<StreamObj>, pos: &mut u64, ok: &mut bool) -> bool {
        let dict = s.dict.clone();
        macro_rules! fail { () => {{ *ok = false; return false; }}; }
        let Object::Int(new_size) = dict.get_nf(b"Size") else { fail!(); };
        if new_size < 0 || !self.grow_to(new_size as usize) { fail!(); }
        let Object::Array(wa) = dict.get_nf(b"W") else { fail!(); };
        if wa.len() < 3 { fail!(); }
        let mut w = [0i32; 3];
        for i in 0..3 { let Object::Int(v) = wa[i] else { fail!(); }; w[i] = v; }
        if w.iter().any(|&v| !(0..=8).contains(&v)) { fail!(); }
        let decoded = self.decode_stream(s, 0);
        let mut cursor = 0usize;
        match dict.get_nf(b"Index") {
            Object::Array(idx) => {
                for pair in idx.chunks_exact(2) {
                    let (Object::Int(first), Object::Int(n)) = (&pair[0], &pair[1]) else { fail!(); };
                    if *first < 0 || *n < 0 || !self.read_xref_stream_section(&decoded.data, &mut cursor, &w, *first, *n) {
                        fail!();
                    }
                }
            }
            _ => if !self.read_xref_stream_section(&decoded.data, &mut cursor, &w, 0, new_size) { fail!(); },
        }
        let more = match dict.get_nf(b"Prev") { Object::Int(n) => { *pos = n as u32 as u64; true } _ => false };
        if matches!(self.trailer, Object::None) { self.trailer = Object::Dict(dict); }
        more
    }

    fn read_xref_stream_section(&mut self, d: &[u8], cur: &mut usize, w: &[i32; 3], first: i32, n: i32) -> bool {
        let Some(top) = first.checked_add(n) else { return false; };
        if top > self.entries.len() as i32 {
            let mut ns = if self.entries.is_empty() { 1024i64 } else { 2 * self.entries.len() as i64 };
            while (top as i64) > ns { ns <<= 1; }
            if ns > i32::MAX as i64 || !self.grow_to(ns as usize) { return false; }
        }
        let read = |cur: &mut usize, k: i32| -> Option<i64> {
            let mut v = 0i64;
            for _ in 0..k { v = (v << 8).wrapping_add(*d.get(*cur)? as i64); *cur += 1; }
            Some(v)
        };
        for i in first..top {
            let ty = if w[0] == 0 { 1 } else { let Some(v) = read(cur, w[0]) else { return false; }; v };
            let (Some(offset), Some(gno)) = (read(cur, w[1]), read(cur, w[2])) else { return false; };
            if offset < 0 || ((gno < 0 || gno > i32::MAX as i64) && ty != 0) { return false; }
            if self.entries[i as usize].offset == -1 {
                let t = match ty { 0 => EntryType::Free, 1 => EntryType::Uncompressed, 2 => EntryType::Compressed, _ => return false };
                self.entries[i as usize] = XRefEntry { offset, gno: gno as i32, ty: t };
                if i > self.last { self.last = i; }
            }
        }
        true
    }

    fn construct_xref(&mut self) -> bool {
        let (mut stream_obj_nums, mut last_obj_num) = (Vec::new(), -1);
        self.root = (-1, 0); self.stream_ends.clear();
        let data = self.data.clone();
        let d: &[u8] = &data;
        let at = |p: usize| d.get(p).copied().unwrap_or(0);
        let starts = |p: usize, s: &[u8]| d.len() >= p + s.len() && &d[p..p + s.len()] == s;
        let (mut p, mut sol, mut space) = (self.start as usize, true, true);
        while p < d.len() {
            if sol && starts(p, b"trailer") {
                self.construct_trailer_dict((p + 7) as u64); p += 7; sol = false; space = false;
            } else if sol && starts(p, b"endstream") {
                self.stream_ends.push(p as u64); p += 9; sol = false; space = false;
            } else if space && at(p).is_ascii_digit() {
                p = self.construct_object_entry(d, p, &mut last_obj_num);
                if self.bogus { return false; }
                sol = false; space = false;
            } else if at(p) == b'>' && at(p + 1) == b'>' {
                p += 2; sol = false; space = false;
                while matches!(at(p), b'\t' | b'\n' | 0x0c | b'\r' | b' ') && p < d.len() {
                    if matches!(at(p), b'\n' | b'\r') { sol = true; }
                    space = true; p += 1;
                }
                if starts(p, b"stream") {
                    if last_obj_num >= 0 { stream_obj_nums.push(last_obj_num); }
                    p += 6; sol = false; space = false;
                }
            } else {
                let c = at(p);
                if c == b'\n' || c == b'\r' { sol = true; space = true; }
                else if filters::lexer_is_space(c as i32) { space = true; }
                else { sol = false; space = false; }
                p += 1;
            }
        }
        for &num in &stream_obj_nums {
            let gno = self.entries[num as usize].gno;
            let Object::Stream(s) = self.fetch(num, gno, 0) else { continue; };
            let ty = self.lookup(&s.dict, b"Type");
            if ty.is_name(b"XRef") { self.save_trailer_dict(&s.dict, true); }
            else if ty.is_name(b"ObjStm") { self.construct_object_stream_entries(&s, num); }
        }
        self.root.0 >= 0
    }

    fn construct_trailer_dict(&mut self, pos: u64) {
        let mut parser = Parser::new(self.file_lexer(pos), false);
        if let Object::Dict(d) = parser.get_obj(None, false, 0) { self.save_trailer_dict(&d, false); }
    }

    fn save_trailer_dict(&mut self, dict: &Arc<Dict>, is_xref_stream: bool) {
        if let Object::Ref(num, gno) = dict.get_nf(b"Root") && (!is_xref_stream || num <= self.last) {
            self.root = (num, gno); self.trailer = Object::Dict(dict.clone());
        }
    }

    fn construct_object_entry(&mut self, d: &[u8], start: usize, obj_num: &mut i32) -> usize {
        let at = |p: usize| d.get(p).copied().unwrap_or(0);
        let blank = |c: u8| matches!(c, b'\t' | 0x0c | b' ');
        let read_int = |p: &mut usize| {
            let mut v = 0i32;
            loop { v = v * 10 + (at(*p) - b'0') as i32; *p += 1; if !(at(*p).is_ascii_digit() && v < 100_000_000) { break v; } }
        };
        let mut p = start;
        let num = read_int(&mut p);
        if !blank(at(p)) { return p; }
        while { p += 1; blank(at(p)) } {}
        if !at(p).is_ascii_digit() { return p; }
        let gno = read_int(&mut p);
        if !blank(at(p)) { return p; }
        while { p += 1; blank(at(p)) } {}
        if d.len() < p + 3 || &d[p..p + 3] != b"obj" { return p; }
        if self.construct_xref_entry(num, gno, start as i64 - self.start as i64, EntryType::Uncompressed) { *obj_num = num; }
        p
    }

    fn construct_object_stream_entries(&mut self, s: &Arc<StreamObj>, obj_str_num: i32) {
        let Object::Int(n) = self.lookup(&s.dict, b"N") else { return; };
        if !(1..=1_000_000).contains(&n) { return; }
        let bytes: Arc<[u8]> = self.decode_stream(s, 0).data.into();
        let len = bytes.len() as u64;
        let mut parser = Parser::new(Lexer::new(bytes, 0, len), false);
        for i in 0..n {
            if let (Object::Int(num), Object::Int(_)) = (parser.get_obj(None, true, 0), parser.get_obj(None, true, 0))
                && (0..1_000_000).contains(&num)
            {
                self.construct_xref_entry(num, i, obj_str_num as i64, EntryType::Compressed);
            }
        }
    }

    fn construct_xref_entry(&mut self, num: i32, gno: i32, pos: i64, ty: EntryType) -> bool {
        if num as usize >= self.entries.len() && !self.grow_to(((num as usize) + 256) & !255) { return false; }
        let e = &mut self.entries[num as usize];
        if e.ty == EntryType::Free || gno >= e.gno {
            *e = XRefEntry { offset: pos, gno, ty };
            self.obj_cache[(num as usize) & (OBJ_CACHE_SIZE - 1)] = None;
            if num > self.last { self.last = num; }
        }
        true
    }

    fn get_stream_end(&self, stream_start: u64) -> Option<u64> {
        if self.stream_ends.is_empty() || stream_start > *self.stream_ends.last().unwrap() { return None; }
        Some(self.stream_ends[self.stream_ends.partition_point(|&e| e < stream_start)])
    }

    fn num_objects(&self) -> i32 { self.last + 1 }

    pub fn fetch(&mut self, num: i32, gno: i32, recursion: i32) -> Object {
        if num < 0 || num as usize >= self.entries.len() { return Object::Null; }
        let e = self.entries[num as usize];
        match e.ty {
            EntryType::Uncompressed => {
                if e.gno != gno { return Object::Null; }
                let slot = (num as usize) & (OBJ_CACHE_SIZE - 1);
                if recursion < OBJECT_RECURSION_LIMIT
                    && let Some((cn, cg, ref cached)) = self.obj_cache[slot] && cn == num && cg == gno
                {
                    return cached.clone();
                }
                let at = (self.start as i64).wrapping_add(e.offset);
                if at < 0 { return Object::Null; }
                let mut parser = Parser::new(self.file_lexer(at as u64), true);
                let (o1, o2, o3) = (parser.get_obj(Some(self), true, 0), parser.get_obj(Some(self), true, 0), parser.get_obj(Some(self), true, 0));
                if !matches!(o1, Object::Int(n) if n == num) || !matches!(o2, Object::Int(g) if g == gno) || !o3.is_static_cmd(Cmd::Obj) {
                    return Object::Null;
                }
                parser.key = self.crypt.clone().map(|c| (c, num, gno));
                let obj = parser.get_obj(Some(self), false, recursion);
                if recursion == 0 { self.obj_cache[slot] = Some((num, gno, obj.clone())); }
                obj
            }
            EntryType::Compressed => {
                if e.offset < 0 || e.offset >= self.entries.len() as i64 || self.entries[e.offset as usize].ty != EntryType::Uncompressed {
                    return Object::Null;
                }
                self.get_object_stream_object(e.offset as i32, e.gno, num, recursion)
            }
            EntryType::Free => Object::Null,
        }
    }

    fn get_object_stream_object(&mut self, obj_str_num: i32, obj_idx: i32, obj_num: i32, recursion: i32) -> Object {
        if recursion >= OBJECT_RECURSION_LIMIT { return Object::Null; }
        let os = match self.objstrs.get(&obj_str_num) {
            Some(o) => o.clone(),
            None => match self.load_object_stream(obj_str_num, recursion + 1) {
                Some(o) => { let a = Arc::new(o); self.objstrs.insert(obj_str_num, a.clone()); a }
                None => return Object::Null,
            },
        };
        if obj_idx < 0 || obj_idx as usize >= os.nums.len() || obj_num != os.nums[obj_idx as usize] { return Object::Null; }
        os.objs[obj_idx as usize].clone()
    }

    fn load_object_stream(&mut self, obj_str_num: i32, recursion: i32) -> Option<ObjectStream> {
        let Object::Stream(s) = self.fetch(obj_str_num, 0, recursion) else { return None; };
        let Object::Int(n) = self.lookup_r(&s.dict, b"N", recursion) else { return None; };
        let Object::Int(first) = self.lookup_r(&s.dict, b"First", recursion) else { return None; };
        if n <= 0 || first < 0 || n > 1_000_000 { return None; }
        let bytes: Arc<[u8]> = self.decode_stream(&s, recursion).data.into();
        let (len, first) = (bytes.len() as u64, first as u64);
        let (mut nums, mut offsets) = (Vec::with_capacity(n as usize), Vec::with_capacity(n as usize));
        {
            let mut parser = Parser::new(Lexer::new(bytes.clone(), 0, first.min(len)), false);
            for i in 0..n as usize {
                let (Object::Int(a), Object::Int(b)) = (parser.get_obj(Some(self), true, 0), parser.get_obj(Some(self), true, 0))
                    else { return None; };
                if a < 0 || b < 0 || (i > 0 && b < offsets[i - 1]) { return None; }
                nums.push(a); offsets.push(b);
            }
        }
        let mut objs = Vec::with_capacity(n as usize);
        for i in 0..n as usize {
            let from = first + offsets[i] as u64;
            let to = if i + 1 < n as usize { first + offsets[i + 1] as u64 } else { len };
            let mut parser = Parser::new(Lexer::new(bytes.clone(), from.min(len), to.min(len)), false);
            objs.push(parser.get_obj(Some(self), false, 0));
        }
        Some(ObjectStream { nums, objs })
    }

    pub fn resolve(&mut self, o: &Object, recursion: i32) -> Object {
        match o { Object::Ref(n, g) => self.fetch(*n, *g, recursion), _ => o.clone() }
    }
    fn lookup_r(&mut self, d: &Dict, key: &[u8], recursion: i32) -> Object { let v = d.get_nf(key); self.resolve(&v, recursion) }
    pub fn lookup(&mut self, d: &Dict, key: &[u8]) -> Object { self.lookup_r(d, key, 0) }
    pub fn array_get(&mut self, a: &[Object], i: usize) -> Object { a.get(i).map_or(Object::Null, |o| self.resolve(o, 0)) }
    fn trailer_lookup(&mut self, key: &[u8]) -> Object {
        match self.trailer.clone() { Object::Dict(d) => self.lookup(&d, key), _ => Object::Null }
    }
    pub fn doc_info_nf(&self) -> Object {
        match &self.trailer { Object::Dict(d) => d.get_nf(b"Info"), _ => Object::Null }
    }

    pub fn decrypted_raw(&self, s: &StreamObj) -> Option<Vec<u8>> {
        let (Some((n, g)), Some(c)) = (s.decrypt, &self.crypt) else { return None; };
        let (start, len) = self.raw_range(s);
        Some(crypt::decrypt(c, n, g, &self.data[start..start + len]))
    }

    pub fn raw_range(&self, s: &StreamObj) -> (usize, usize) {
        let len = self.data.len() as u64;
        let start = (s.start as u64).min(len);
        let end = (s.start as u64).saturating_add(s.length).min(len);
        (start as usize, (end - start) as usize)
    }

    pub fn decode_stream(&mut self, s: &StreamObj, recursion: i32) -> Decoded {
        let (start, n) = self.raw_range(s);
        let (data, decrypted, dict) = (self.data.clone(), self.decrypted_raw(s), s.dict.clone());
        let raw: &[u8] = decrypted.as_deref().unwrap_or(&data[start..start + n]);
        let get = |doc: &mut Doc, key: &[u8]| if s.has_xref { doc.lookup_r(&dict, key, recursion) } else { dict.get_nf(key) };
        let mut obj = get(self, b"Filter");
        if obj.is_null() { obj = get(self, b"F"); }
        let mut params = get(self, b"DecodeParms");
        if params.is_null() { params = get(self, b"DP"); }
        let (mut cur, mut out) = (None::<Vec<u8>>, Decoded { data: Vec::new(), unsupported: None });
        let n_filters = match &obj { Object::Name(_) => 1, Object::Array(a) => a.len(), _ => 0 };
        for i in 0..n_filters {
            let (f, p) = match &obj {
                Object::Name(_) => (obj.clone(), params.clone()),
                Object::Array(a) => (
                    if s.has_xref { self.resolve(&a[i], recursion) } else { a[i].clone() },
                    match &params {
                        Object::Array(pa) if i < pa.len() => if s.has_xref { self.resolve(&pa[i], recursion) } else { pa[i].clone() },
                        _ => Object::Null,
                    },
                ),
                _ => unreachable!(),
            };
            let Object::Name(name) = &f else { cur = Some(Vec::new()); break; };
            let input = cur.as_deref().unwrap_or(raw);
            match self.make_filter(name, input, &p, s.has_xref, recursion) {
                FilterResult::Data(v) => cur = Some(v),
                FilterResult::Same => {}
                FilterResult::Eof => { cur = Some(Vec::new()); break; }
                FilterResult::Unsupported => { out.unsupported = Some(name.as_ref().clone()); cur = Some(Vec::new()); break; }
            }
        }
        out.data = cur.unwrap_or_else(|| raw.to_vec());
        out
    }

    fn make_filter(&mut self, name: &[u8], input: &[u8], params: &Object, xref: bool, recursion: i32) -> FilterResult {
        let int_param = |doc: &mut Doc, key: &[u8], default: i32| {
            if let Object::Dict(d) = params
                && let Object::Int(i) = if xref { doc.lookup_r(d, key, recursion) } else { d.get_nf(key) }
            {
                return i;
            }
            default
        };
        match name {
            b"ASCIIHexDecode" | b"AHx" => FilterResult::Data(filters::ascii_hex(input)),
            b"ASCII85Decode" | b"A85" => FilterResult::Data(filters::ascii85(input)),
            b"RunLengthDecode" | b"RL" => FilterResult::Data(filters::run_length(input)),
            b"LZWDecode" | b"LZW" | b"FlateDecode" | b"Fl" => {
                let (pred, cols, colors, bits) = (
                    int_param(self, b"Predictor", 1), int_param(self, b"Columns", 1),
                    int_param(self, b"Colors", 1), int_param(self, b"BitsPerComponent", 8),
                );
                let v = if matches!(name, b"LZWDecode" | b"LZW") {
                    filters::lzw(input, int_param(self, b"EarlyChange", 1))
                } else { filters::flate(input) };
                FilterResult::Data(apply_predictor(v, pred, cols, colors, bits))
            }
            b"CCITTFaxDecode" | b"CCF" | b"DCTDecode" | b"DCT" | b"JBIG2Decode" | b"JPXDecode" => FilterResult::Unsupported,
            b"Crypt" => FilterResult::Same,
            _ => FilterResult::Eof,
        }
    }

    fn read_page_tree(&mut self, cat: &Dict) -> bool {
        let top_ref = cat.get_nf(b"Pages");
        let Object::Ref(tn, tg) = top_ref else { return false; };
        let Object::Dict(top) = self.fetch(tn, tg, 0) else { return false; };
        let num_pages = match self.lookup(&top, b"Count") {
            Object::Int(n) if n == 0 || n > 50000 => {
                let mut touched = vec![false; self.num_objects().max(0) as usize];
                self.count_page_tree(&top_ref, &mut touched)
            }
            Object::Int(n) => n,
            _ => 1,
        };
        if num_pages < 0 { self.num_pages = 0; return false; }
        self.num_pages = num_pages;
        self.nodes.clear();
        self.nodes.push(PageTreeNode { r: (tn, tg), count: num_pages, parent: None, kids: None, attrs: None });
        self.pages = vec![None; num_pages as usize];
        self.page_refs = vec![(-1, -1); num_pages as usize];
        true
    }

    fn count_page_tree(&mut self, node_ref: &Object, touched: &mut [bool]) -> i32 {
        let node = if let Object::Ref(n, g) = node_ref {
            if *n < 0 || *n >= self.num_objects() || touched[*n as usize] { return 0; }
            touched[*n as usize] = true;
            self.fetch(*n, *g, 0)
        } else { node_ref.clone() };
        let mut n = 0i32;
        if let Object::Dict(d) = node {
            let kids_ref = d.get_nf(b"Kids");
            let kids = if let Object::Ref(kn, kg) = kids_ref && kn >= 0 && kn < self.num_objects() {
                if touched[kn as usize] { return 0; }
                touched[kn as usize] = true;
                self.fetch(kn, kg, 0)
            } else { kids_ref };
            if let Object::Array(a) = kids {
                for k in a.iter() {
                    let n2 = self.count_page_tree(k, touched);
                    n = if n2 < i32::MAX - n { n + n2 } else { i32::MAX };
                }
            } else { n = 1; }
        }
        n
    }

    fn load_page(&mut self, pg: i32) { self.load_page2(pg, pg - 1, 0); }

    fn load_page2(&mut self, pg: i32, rel_pg: i32, node: usize) {
        let idx = (pg - 1) as usize;
        let empty = || Some(Page { attrs: PageAttrs::default(), contents: Object::Null });
        if rel_pg >= self.nodes[node].count { self.pages[idx] = empty(); return; }
        if self.nodes[node].kids.is_none() {
            let r = self.nodes[node].r;
            let mut p = self.nodes[node].parent;
            while let Some(i) = p {
                if self.nodes[i].r == r { self.pages[idx] = empty(); return; }
                p = self.nodes[i].parent;
            }
            let Object::Dict(page_obj) = self.fetch(r.0, r.1, 0) else { self.pages[idx] = empty(); return; };
            let parent_attrs = self.nodes[node].parent.and_then(|i| self.nodes[i].attrs.clone());
            let attrs = self.page_attrs(parent_attrs.as_ref(), &page_obj);
            if let Object::Array(kids) = self.lookup(&page_obj, b"Kids") {
                self.nodes[node].attrs = Some(attrs);
                let mut list = Vec::new();
                for k in kids.iter() {
                    if let Object::Ref(kn, kg) = k && let Object::Dict(kd) = self.fetch(*kn, *kg, 0) {
                        let count = match self.lookup(&kd, b"Count") { Object::Int(c) => c, _ => 1 };
                        self.nodes.push(PageTreeNode { r: (*kn, *kg), count, parent: Some(node), kids: None, attrs: None });
                        list.push(self.nodes.len() - 1);
                    }
                }
                self.nodes[node].kids = Some(list);
            } else {
                self.page_refs[idx] = r;
                self.pages[idx] = Some(make_page(&page_obj, attrs));
            }
        }
        if let Some(kids) = self.nodes[node].kids.clone() {
            let mut rel = rel_pg;
            for k in kids {
                if rel < self.nodes[k].count { self.load_page2(pg, rel, k); return; }
                rel -= self.nodes[k].count;
            }
            self.pages[idx] = empty();
        }
    }

    fn page_attrs(&mut self, attrs: Option<&PageAttrs>, dict: &Dict) -> PageAttrs {
        let (mut media_box, mut crop_box, mut have_crop_box, mut rotate) = match attrs {
            Some(a) => (a.media_box, a.crop_box, a.have_crop_box, a.rotate),
            None => ([0.0, 0.0, 612.0, 792.0], [0.0; 4], false, 0),
        };
        if let Some(b) = self.read_box(dict, b"MediaBox") { media_box = b; }
        if let Some(b) = self.read_box(dict, b"CropBox") { crop_box = b; have_crop_box = true; }
        if !have_crop_box { crop_box = media_box; }
        let bleed_box = self.read_box(dict, b"BleedBox").unwrap_or(crop_box);
        let trim_box = self.read_box(dict, b"TrimBox").unwrap_or(crop_box);
        let art_box = self.read_box(dict, b"ArtBox").unwrap_or(crop_box);
        if let Object::Int(r) = self.lookup(dict, b"Rotate") { rotate = r; }
        rotate = rotate.rem_euclid(360);
        let (group, child, parent_res) = (self.lookup(dict, b"Group"), self.lookup(dict, b"Resources"), attrs.map(|a| a.resources.clone()));
        let resources = match (&parent_res, &child) {
            (Some(Object::Dict(parent)), Object::Dict(child)) => {
                let mut res = Dict::default();
                for i in 0..parent.len() {
                    let v = parent.val_nf(i);
                    if let Object::Dict(sub1) = self.resolve(&v, 0) {
                        let mut sub2 = Dict::default();
                        for j in 0..sub1.len() { sub2.add(sub1.key(j).to_vec(), sub1.val_nf(j)); }
                        res.add(parent.key(i).to_vec(), Object::Dict(Arc::new(sub2)));
                    }
                }
                for i in 0..child.len() {
                    let v = child.val_nf(i);
                    if let Object::Dict(sub1) = self.resolve(&v, 0) {
                        let key = child.key(i);
                        if let Object::Dict(mut sub2) = res.get_nf(key) {
                            let m = Arc::make_mut(&mut sub2);
                            for j in 0..sub1.len() { m.add(sub1.key(j).to_vec(), sub1.val_nf(j)); }
                            res.add(key.to_vec(), Object::Dict(sub2));
                        } else { res.add(key.to_vec(), Object::Dict(sub1)); }
                    }
                }
                Object::Dict(Arc::new(res))
            }
            (Some(Object::Dict(p)), _) => Object::Dict(p.clone()),
            (_, Object::Dict(c)) => Object::Dict(c.clone()),
            _ => Object::Null,
        };
        PageAttrs { media_box, crop_box, have_crop_box, bleed_box, trim_box, art_box, rotate, group, resources }
    }

    fn read_box(&mut self, dict: &Dict, key: &[u8]) -> Option<[f64; 4]> {
        let Object::Array(a) = self.lookup(dict, key) else { return None; };
        if a.len() != 4 { return None; }
        let (mut t, mut ok) = ([0.0; 4], true);
        for (i, slot) in t.iter_mut().enumerate() {
            match self.array_get(&a, i).as_num() { Some(v) => *slot = v, None => ok = false }
        }
        if !ok { return None; }
        for v in &mut t { clamp_box(v, -1e9, 1e9); }
        if t[0] > t[2] { t.swap(0, 2); }
        if t[1] > t[3] { t.swap(1, 3); }
        Some(t)
    }

    pub fn get_page(&mut self, i: i32) -> Page {
        let idx = (i - 1) as usize;
        if self.pages[idx].is_none() { self.load_page(i); }
        self.pages[idx].clone().unwrap_or_else(|| Page { attrs: PageAttrs::default(), contents: Object::Null })
    }

    pub fn get_page_ref(&mut self, i: i32) -> (i32, i32) {
        let idx = (i - 1) as usize;
        if self.pages[idx].is_none() { self.load_page(i); }
        self.page_refs[idx]
    }

    pub fn find_page(&mut self, num: i32, gno: i32) -> i32 {
        for i in 0..self.num_pages {
            if self.pages[i as usize].is_none() { self.load_page(i + 1); }
            if self.page_refs[i as usize] == (num, gno) { return i + 1; }
        }
        0
    }

    pub fn find_dest(&mut self, name: &[u8]) -> Option<Option<(i32, i32)>> {
        let mut found = None;
        if let Object::Dict(d) = self.dests.clone() {
            let o = self.lookup(&d, name);
            if !o.is_null() { found = Some(o); }
        }
        if found.is_none() {
            let tree = self.name_tree.clone();
            if matches!(tree, Object::Dict(_)) {
                let mut touched = vec![false; self.num_objects().max(0) as usize];
                let o = self.find_dest_in_tree(&tree, &tree, name, &mut touched);
                if !o.is_null() { found = Some(o); }
            }
        }
        let arr = match found? {
            Object::Array(a) => a,
            Object::Dict(d) => match self.lookup(&d, b"D") { Object::Array(a) => a, _ => return None },
            _ => return None,
        };
        self.link_dest(&arr)
    }

    fn link_dest(&mut self, a: &[Object]) -> Option<Option<(i32, i32)>> {
        if a.len() < 2 { return None; }
        let page = match &a[0] { Object::Int(_) => None, Object::Ref(n, g) => Some((*n, *g)), _ => return None };
        let Object::Name(kind) = self.array_get(a, 1) else { return None; };
        match kind.as_slice() {
            b"XYZ" => for i in 2..5 {
                if a.len() > i { let o = self.array_get(a, i); if !o.is_null() && o.as_num().is_none() { return None; } }
            },
            b"Fit" | b"FitB" => {}
            b"FitH" | b"FitV" | b"FitBH" | b"FitBV" if a.len() >= 3 => {}
            b"FitR" if a.len() >= 6 => {}
            _ => return None,
        }
        Some(page)
    }

    fn find_dest_in_tree(&mut self, tree_ref: &Object, tree: &Object, name: &[u8], touched: &mut [bool]) -> Object {
        if let Object::Ref(n, _) = tree_ref {
            if *n < 0 || *n >= self.num_objects() || touched[*n as usize] { return Object::Null; }
            touched[*n as usize] = true;
        }
        let Object::Dict(d) = tree else { return Object::Null; };
        if let Object::Array(names) = self.lookup(d, b"Names") {
            for i in (0..names.len()).step_by(2) {
                if let Object::Str(n1) = self.array_get(&names, i) {
                    match name.cmp(&n1) {
                        std::cmp::Ordering::Equal => return self.array_get(&names, i + 1),
                        std::cmp::Ordering::Less => return Object::Null,
                        std::cmp::Ordering::Greater => {}
                    }
                }
            }
            return Object::Null;
        }
        if let Object::Array(kids) = self.lookup(d, b"Kids") {
            for k in kids.iter() {
                let kid = self.resolve(k, 0);
                if let Object::Dict(kd) = &kid
                    && let Object::Array(lim) = self.lookup(kd, b"Limits")
                    && let Object::Str(lo) = self.array_get(&lim, 0) && name >= lo.as_slice()
                    && let Object::Str(hi) = self.array_get(&lim, 1) && name <= hi.as_slice()
                {
                    return self.find_dest_in_tree(k, &kid, name, touched);
                }
            }
        }
        Object::Null
    }
}

enum FilterResult { Data(Vec<u8>), Same, Eof, Unsupported }

fn apply_predictor(v: Vec<u8>, pred: i32, cols: i32, colors: i32, bits: i32) -> Vec<u8> {
    if pred != 1 && let Some(p) = filters::predict(&v, pred, cols, colors, bits) { p } else { v }
}

fn make_page(page_dict: &Dict, mut attrs: PageAttrs) -> Page {
    let media = attrs.media_box;
    clip_to(&mut attrs.crop_box, &media); clip_to(&mut attrs.bleed_box, &media);
    clip_to(&mut attrs.trim_box, &media); clip_to(&mut attrs.art_box, &media);
    let (annots, contents) = (page_dict.get_nf(b"Annots"), page_dict.get_nf(b"Contents"));
    if !matches!(annots, Object::Ref(..) | Object::Array(_) | Object::Null)
        || !matches!(contents, Object::Ref(..) | Object::Array(_) | Object::Null)
    {
        return Page { attrs: PageAttrs::default(), contents: Object::Null };
    }
    Page { attrs, contents }
}

pub(crate) fn atof(s: &[u8]) -> f64 {
    let mut i = usize::from(matches!(s.first(), Some(b'+' | b'-')));
    let d0 = i;
    while i < s.len() && s[i].is_ascii_digit() { i += 1; }
    let mut seen = i > d0;
    if s.get(i) == Some(&b'.') {
        i += 1;
        let f0 = i;
        while i < s.len() && s[i].is_ascii_digit() { i += 1; }
        seen |= i > f0;
    }
    if !seen { return 0.0; }
    if matches!(s.get(i), Some(b'e' | b'E')) {
        let mut j = i + 1 + usize::from(matches!(s.get(i + 1), Some(b'+' | b'-')));
        let e0 = j;
        while j < s.len() && s[j].is_ascii_digit() { j += 1; }
        if j > e0 { i = j; }
    }
    std::str::from_utf8(&s[..i]).ok().and_then(|t| t.parse::<f64>().ok()).unwrap_or(0.0)
}
