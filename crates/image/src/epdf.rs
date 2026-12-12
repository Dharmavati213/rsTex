//! pdftoepdf.cc: `read_pdf_info` and `write_epdf`.

use crate::out::{ObjNo, Op, Slot, SlotAlloc, Writer};
use crate::pdf::{Dict, Doc, Object, OpenError, Page};
use crate::pdffont::make_font_enc;
use crate::{Fail, zround};
use std::collections::HashMap;
use std::sync::Arc;

const MASK_SUPPRESS_PTEX_FILENAME: i32 = 0x02;
const MASK_SUPPRESS_PTEX_PAGENUMBER: i32 = 0x04;
const MASK_SUPPRESS_PTEX_INFODICT: i32 = 0x08;
const BP2INT: f64 = 6578176.0 / 100.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum InObjType { Font, FontDesc, Other }

#[derive(Clone, Debug)]
struct InObj { r: (i32, i32), ty: InObjType, slot: Slot, fd: Slot, enc: Slot, written: bool }

pub struct EpdfDoc { file_name: Vec<u8>, doc: Doc, in_obj_list: InObjList, occurences: i32 }

#[derive(Default)]
struct InObjList { list: Vec<InObj>, index: HashMap<(i32, i32), usize> }
impl InObjList {
    fn find(&self, r: (i32, i32)) -> Option<&InObj> { self.index.get(&r).map(|&i| &self.list[i]) }
}

#[derive(Default)]
pub struct EpdfDocs { docs: Vec<Option<EpdfDoc>> }

#[derive(Clone, Copy, Debug)]
pub struct PdfInfoParams {
    pub page_num: i32, pub page_box: i32,
    pub major_wanted: i32, pub minor_wanted: i32, pub inclusion_errorlevel: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PdfInfo {
    pub selected_page: i32, pub width: i32, pub height: i32, pub rotate: i32, pub pages: i32,
    pub orig_x: i32, pub orig_y: i32, pub has_page_group: bool, pub warning: Option<Vec<u8>>,
}

fn bp2int(p: f32) -> i32 { zround(p as f64 * BP2INT) }

fn get_pagebox(page: &Page, spec: i32) -> Result<[f64; 4], Fail> {
    match spec {
        1 => Ok(page.attrs.media_box), 2 => Ok(page.attrs.crop_box),
        3 => Ok(page.attrs.bleed_box), 4 => Ok(page.attrs.trim_box), 5 => Ok(page.attrs.art_box),
        n => Err(Fail::msg(format!("PDF inclusion: unknown value of pagebox spec ({n})").into_bytes())),
    }
}

impl EpdfDocs {
    pub fn any_open(&self) -> bool { self.docs.iter().any(|d| d.is_some()) }

    pub fn find_document(&mut self, file_name: &[u8]) -> Option<usize> {
        let i = self.docs.iter().position(|d| d.as_ref().is_some_and(|d| d.file_name == file_name))?;
        self.docs[i].as_mut().unwrap().occurences += 1;
        Some(i)
    }

    pub fn add_document(&mut self, file_name: &[u8], data: Vec<u8>) -> Result<usize, Fail> {
        let doc = Doc::open(data).map_err(|e| match e {
            OpenError::Bogus => Fail::bogus_alloc(),
            OpenError::Bad | OpenError::Encrypted => Fail::new("xpdf: reading PDF image failed"),
        })?;
        self.docs.push(Some(EpdfDoc { file_name: file_name.to_vec(), doc, in_obj_list: InObjList::default(), occurences: 0 }));
        Ok(self.docs.len() - 1)
    }

    pub fn epdf_delete(&mut self, i: usize) -> bool {
        if self.docs[i].as_ref().is_some_and(|d| d.occurences < 0) { self.docs[i] = None; return true; }
        false
    }

    pub fn doc_mut(&mut self, i: usize) -> &mut EpdfDoc {
        self.docs[i].as_mut().expect("a document that epdf_delete freed")
    }
}

impl EpdfDoc {
    pub fn data(&self) -> &[u8] { self.doc.data() }

    pub fn read_pdf_info(&mut self, page_name: Option<&[u8]>, p: &PdfInfoParams) -> Result<PdfInfo, Fail> {
        let (doc, mut warning) = (&mut self.doc, None);
        let found = doc.pdf_version() as f32;
        let wanted = (p.major_wanted as f64 + p.minor_wanted as f64 * 0.1) as f32;
        if found as f64 > wanted as f64 + 0.01 {
            let msg = format!(
                "PDF inclusion: found PDF version <{:.1}>, but at most version <{:.1}> allowed",
                found as f64, wanted as f64
            ).into_bytes();
            if p.inclusion_errorlevel > 0 { return Err(Fail::msg(msg)); }
            else if p.inclusion_errorlevel == 0 { warning = Some(msg); }
        }
        let (num_pages, mut page_num) = (doc.num_pages(), p.page_num);
        if let Some(name) = page_name {
            let Some(dest) = doc.find_dest(name) else {
                return Err(Fail::msg([b"PDF inclusion: invalid destination <", name, b">"].concat()));
            };
            let (num, gno) = dest.unwrap_or((-1, -1));
            page_num = doc.find_page(num, gno);
            if page_num == 0 {
                return Err(Fail::msg([b"PDF inclusion: destination is not a page <", name, b">"].concat()));
            }
        } else if page_num <= 0 || page_num > num_pages {
            return Err(Fail::msg(format!("PDF inclusion: required page does not exist <{num_pages}>").into_bytes()));
        }
        let page = doc.get_page(page_num);
        let b = get_pagebox(&page, p.page_box)?;
        let (orig_x, width) = if b[2] > b[0] { (b[0] as f32, (b[2] - b[0]) as f32) } else { (b[2] as f32, (b[0] - b[2]) as f32) };
        let (orig_y, height) = if b[3] > b[1] { (b[1] as f32, (b[3] - b[1]) as f32) } else { (b[3] as f32, (b[1] - b[3]) as f32) };
        Ok(PdfInfo {
            selected_page: page_num, width: bp2int(width), height: bp2int(height),
            rotate: (page.attrs.rotate % 360) as f32 as i32, pages: num_pages,
            orig_x: bp2int(orig_x), orig_y: bp2int(orig_y),
            has_page_group: matches!(page.attrs.group, Object::Dict(_)), warning,
        })
    }

    pub fn epdf_font_queries(&mut self, selected_page: i32) -> Vec<Vec<u8>> {
        let (page, mut out) = (self.doc.get_page(selected_page), Vec::new());
        let Object::Dict(res) = &page.attrs.resources else { return out; };
        let Object::Dict(fonts) = self.doc.lookup(res, b"Font") else { return out; };
        for i in 0..fonts.len() {
            if let Object::Ref(n, g) = fonts.val_nf(i)
                && let Some(c) = font_candidate(&mut self.doc, n, g)
                && !out.contains(&c.basefont)
            {
                out.push(c.basefont);
            }
        }
        out
    }

    pub fn write_epdf(&mut self, p: &EpdfParams<'_>, slots: &mut SlotAlloc) -> Result<EpdfOutput, Fail> {
        self.occurences -= 1;
        let mut c = Copier {
            w: Writer::new(slots), doc: &mut self.doc, list: &mut self.in_obj_list,
            encodings: Vec::new(), fm: p.fontmap_hits, copy_font: p.inclusion_copy_font,
        };
        let sep: &[u8] = if p.use_underscore { b"_" } else { b"." };
        let page = c.doc.get_page(p.selected_page);
        let page_ref = c.doc.get_page_ref(p.selected_page);
        let Object::Dict(page_dict) = c.doc.fetch(page_ref.0, page_ref.1, 0) else {
            return Err(Fail::new("PDF inclusion: invalid page"));
        };
        let rotate = page.attrs.rotate;
        c.w.puts(b"/Type /XObject\n/Subtype /Form\n/FormType 1\n");
        if p.suppress_ptex_info & MASK_SUPPRESS_PTEX_FILENAME == 0 {
            let name = convert_string_to_pdf_string(&self.file_name)?;
            c.w.printf_bytes(&[b"/PTEX", sep, b"FileName ("].concat(), &name, b")\n");
        }
        if p.suppress_ptex_info & MASK_SUPPRESS_PTEX_PAGENUMBER == 0 {
            c.w.printf(format_args!("/PTEX{}PageNumber {}\n", sep[0] as char, p.selected_page));
        }
        if p.suppress_ptex_info & MASK_SUPPRESS_PTEX_INFODICT == 0
            && let Object::Ref(n, g) = c.doc.doc_info_nf()
        {
            c.w.printf(format_args!("/PTEX{}InfoDict ", sep[0] as char));
            let s = c.add_in_obj(InObjType::Other, (n, g), 0, 0)?;
            c.w.num(s); c.w.puts(b" 0 R\n");
        }
        let pb = get_pagebox(&page, p.page_box)?;
        if rotate != 0 && rotate % 90 == 0 {
            c.w.op(Op::TexPrint(format!(", page is rotated {rotate} degrees").into_bytes()));
            let sc = match rotate {
                90 => Some([0.0, -1.0, 1.0, 0.0, pb[0] - pb[1], pb[1] + pb[2]]),
                180 => Some([-1.0, 0.0, 0.0, -1.0, pb[0] + pb[2], pb[1] + pb[3]]),
                270 => Some([0.0, 1.0, -1.0, 0.0, pb[0] + pb[3], pb[1] - pb[0]]),
                _ => None,
            };
            if let Some(s) = sc {
                let m = format!("/Matrix [{:.8} {:.8} {:.8} {:.8} {:.8} {:.8}]\n", s[0], s[1], s[2], s[3], s[4], s[5]);
                c.w.puts(&stripzeros(m.as_bytes()));
            }
        }
        let bbox = format!("/BBox [{:.8} {:.8} {:.8} {:.8}]\n", pb[0], pb[1], pb[2], pb[3]);
        c.w.puts(&stripzeros(bbox.as_bytes()));

        let meta = page_dict.get_nf(b"Metadata");
        if !meta.is_null() && !matches!(meta, Object::Ref(..)) {
            c.w.op(Op::Warn(b"PDF inclusion: /Metadata must be indirect object".to_vec()));
        }
        for key in [&b"LastModified"[..], b"Metadata", b"PieceInfo", b"SeparationInfo"] {
            let o = page_dict.get_nf(key);
            if !o.is_null() { c.w.newline(); c.w.printf_bytes(b"/", key, b" "); c.copy_object(&o)?; }
        }
        let (mut page_group_val, mut group_dict) = (p.page_group_val, None::<Arc<Dict>>);
        if !page_dict.get_nf(b"Group").is_null() {
            if page_group_val == 0 {
                if !p.suppress_warning_page_group {
                    c.w.op(Op::Warn(b"PDF inclusion: multiple pdfs with page group included in a single page".to_vec()));
                }
                c.w.newline(); c.w.puts(b"/Group ");
                let o = page_dict.get_nf(b"Group");
                c.copy_object(&o)?;
            } else {
                if !matches!(c.doc.lookup(&page_dict, b"Group"), Object::Dict(_)) {
                    return Err(Fail::new("PDF inclusion: /Group dict missing"));
                }
                match &page.attrs.group {
                    Object::Dict(d) => group_dict = Some(d.clone()),
                    _ => return Err(Fail::new("PDF inclusion: /Group dict missing")),
                }
                c.w.printf(format_args!("/Group {page_group_val} 0 R\n"));
            }
        }
        if let Object::Dict(res) = &page.attrs.resources {
            c.w.newline(); c.w.puts(b"/Resources <<\n");
            for i in 0..res.len() {
                let v = res.val_nf(i);
                let obj2 = c.doc.resolve(&v, 0);
                match res.key(i) {
                    b"Font" => c.copy_font_resources(&obj2)?,
                    b"ProcSet" => c.copy_proc_set(&obj2)?,
                    key => c.copy_other_resources(&obj2, key)?,
                }
            }
            c.w.puts(b">>\n");
        } else {
            c.w.op(Op::Warn(b"PDF inclusion: /Resources missing. 'This practice is not recommended' (PDF Ref)".to_vec()));
        }
        match &c.doc.resolve(&page.contents, 0) {
            Object::Stream(s) => {
                if !c.doc.lookup(&s.dict, b"F").is_null() {
                    return Err(Fail::new("PDF inclusion: Unsupported external stream"));
                }
                c.w.puts(b"/Length ");
                let o = c.doc.lookup(&s.dict, b"Length");
                if o.is_null() { return Err(Fail::new("PDF inclusion: content stream without /Length")); }
                c.copy_object(&o)?; c.w.puts(b"\n");
                let o = c.doc.lookup(&s.dict, b"Filter");
                if !o.is_null() {
                    c.w.puts(b"/Filter "); c.copy_object(&o)?; c.w.puts(b"\n");
                    let dp = c.doc.lookup(&s.dict, b"DecodeParms");
                    if !dp.is_null() { c.w.puts(b"/DecodeParms "); c.copy_object(&dp)?; c.w.puts(b"\n"); }
                }
                c.w.puts(b">>\nstream\n");
                c.copy_raw_stream(s);
                c.w.op(Op::EndStream);
            }
            Object::Array(a) => {
                c.w.op(Op::BeginStream);
                for i in 0..a.len() {
                    let Object::Stream(s) = c.doc.array_get(a, i) else {
                        return Err(Fail::new("PDF inclusion: invalid contents array"));
                    };
                    let d = c.doc.decode_stream(&s, 0);
                    if let Some(name) = d.unsupported {
                        return Err(Fail::msg([b"PDF inclusion: content stream filter not supported: ", name.as_slice()].concat()));
                    }
                    c.w.last_byte = d.data.last().copied().unwrap_or(0);
                    if !d.data.is_empty() { c.w.raw(d.data); }
                    if i + 1 < a.len() { c.w.newline(); }
                }
                c.w.op(Op::EndStream);
            }
            _ => { c.w.op(Op::BeginStream); c.w.op(Op::EndStream); }
        }
        c.write_encodings()?;
        if let Some(d) = group_dict {
            c.w.op(Op::BeginObj { obj: ObjNo::Known(page_group_val), level: 2 });
            c.copy_object(&Object::Dict(d))?; c.w.puts(b"\n");
            c.w.op(Op::EndObj);
            page_group_val = 0;
        }
        c.write_refs()?;
        Ok(EpdfOutput { ops: c.w.ops, page_group_val })
    }
}

#[derive(Clone, Copy, Debug)]
pub struct EpdfParams<'a> {
    pub selected_page: i32, pub page_box: i32, pub page_group_val: i32,
    pub suppress_ptex_info: i32, pub use_underscore: bool, pub suppress_warning_page_group: bool,
    pub inclusion_copy_font: bool, pub fontmap_hits: &'a [Vec<u8>],
}

#[derive(Clone, Debug)]
pub struct EpdfOutput { pub ops: Vec<Op>, pub page_group_val: i32 }

struct FontCandidate {
    basefont: Vec<u8>, desc_ref: (i32, i32), stem_v: i32, charset: Option<Vec<u8>>, font_dict: Arc<Dict>,
}

fn font_candidate(doc: &mut Doc, num: i32, gno: i32) -> Option<FontCandidate> {
    let Object::Dict(font_dict) = doc.fetch(num, gno, 0) else { return None; };
    if !doc.lookup(&font_dict, b"Subtype").is_name(b"Type1") { return None; }
    let Object::Name(basefont) = doc.lookup(&font_dict, b"BaseFont") else { return None; };
    let Object::Ref(dn, dg) = font_dict.get_nf(b"FontDescriptor") else { return None; };
    let Object::Dict(desc) = doc.fetch(dn, dg, 0) else { return None; };
    let has_file = matches!(doc.lookup(&desc, b"FontFile"), Object::Stream(_))
        || matches!(doc.lookup(&desc, b"FontFile3"), Object::Stream(s) if doc.lookup(&s.dict, b"Subtype").is_name(b"Type1C"));
    if !has_file { return None; }
    let stem_v = zround(doc.lookup(&desc, b"StemV").as_num().unwrap_or(0.0));
    let charset = match doc.lookup(&desc, b"CharSet") { Object::Str(s) => Some(s.as_ref().clone()), _ => None };
    Some(FontCandidate { basefont: basefont.as_ref().clone(), desc_ref: (dn, dg), stem_v, charset, font_dict })
}

struct UsedEncoding { enc: Slot, is_cid: bool, names: Vec<Option<Vec<u8>>> }

struct Copier<'a, 's> {
    w: Writer<'s>, doc: &'a mut Doc, list: &'a mut InObjList,
    encodings: Vec<UsedEncoding>, fm: &'a [Vec<u8>], copy_font: bool,
}

impl Copier<'_, '_> {
    fn add_in_obj(&mut self, ty: InObjType, r: (i32, i32), fd: Slot, enc: Slot) -> Result<Slot, Fail> {
        if r.0 == 0 { return Err(Fail::new("PDF inclusion: invalid reference")); }
        if let Some(p) = self.list.find(r) { return Ok(p.slot); }
        let slot = if ty == InObjType::FontDesc { fd } else { self.w.new_obj() };
        self.list.index.insert(r, self.list.list.len());
        self.list.list.push(InObj { r, ty, slot, fd, enc, written: false });
        Ok(slot)
    }

    fn copy_name(&mut self, s: &[u8]) {
        self.w.puts(b"/");
        for &c in s {
            if c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'-' | b'+') { self.w.out(c); }
            else { self.w.printf(format_args!("#{c:02X}")); }
        }
    }

    fn copy_dict_entry(&mut self, d: &Dict, i: usize) -> Result<(), Fail> {
        self.copy_name(d.key(i)); self.w.puts(b" ");
        let v = d.val_nf(i);
        self.copy_object(&v)?; self.w.puts(b"\n");
        Ok(())
    }

    fn copy_dict(&mut self, d: &Dict) -> Result<(), Fail> {
        for i in 0..d.len() { self.copy_dict_entry(d, i)?; }
        Ok(())
    }

    fn copy_font_dict(&mut self, d: &Dict, r: &InObj) -> Result<(), Fail> {
        self.w.puts(b"<<\n");
        for i in 0..d.len() {
            let k = d.key(i);
            if k.starts_with(b"FontDescriptor") || k.starts_with(b"BaseFont") || k.starts_with(b"Encoding") { continue; }
            self.copy_dict_entry(d, i)?;
        }
        self.w.puts(b"/FontDescriptor "); self.w.num(r.fd); self.w.puts(b" 0 R\n");
        let fn_slot = self.w.slots.next();
        self.w.op(Op::EpdfFontName { fd_slot: r.fd, fn_slot });
        self.w.puts(b"/BaseFont "); self.w.num(fn_slot); self.w.puts(b" 0 R\n");
        self.w.puts(b"/Encoding "); self.w.num(r.enc); self.w.puts(b" 0 R\n>>");
        Ok(())
    }

    fn copy_raw_stream(&mut self, s: &crate::pdf::StreamObj) {
        if let Some(d) = self.doc.decrypted_raw(s) {
            self.w.last_byte = d.last().copied().unwrap_or(0);
            if !d.is_empty() { self.w.raw(d); }
            return;
        }
        let (start, n) = self.doc.raw_range(s);
        self.w.last_byte = if n > 0 { self.doc.data()[start + n - 1] } else { 0 };
        if n > 0 { self.w.copy_input(start, n); }
    }

    fn copy_proc_set(&mut self, obj: &Object) -> Result<(), Fail> {
        let Object::Array(a) = obj else {
            return Err(Fail::msg(format!("PDF inclusion: invalid ProcSet array type <{}>", obj.type_name()).into_bytes()));
        };
        self.w.puts(b"/ProcSet [ ");
        for o in a.iter() {
            let Object::Name(n) = o else {
                return Err(Fail::msg(format!("PDF inclusion: invalid ProcSet entry type <{}>", o.type_name()).into_bytes()));
            };
            self.copy_name(n); self.w.puts(b" ");
        }
        self.w.puts(b"]\n");
        Ok(())
    }

    fn copy_font(&mut self, tag: &[u8], font_ref: (i32, i32)) -> Result<(), Fail> {
        if let Some(p) = self.list.find(font_ref) {
            let slot = p.slot;
            self.copy_name(tag); self.w.puts(b" "); self.w.num(slot); self.w.puts(b" 0 R ");
            return Ok(());
        }
        let cand = if self.copy_font { None } else { font_candidate(self.doc, font_ref.0, font_ref.1) };
        if let Some(c) = cand.filter(|c| self.fm.contains(&c.basefont)) {
            let fd_slot = self.w.slots.next();
            self.w.op(Op::EpdfFont { fd_slot, basefont: c.basefont.clone(), stem_v: c.stem_v, charset: c.charset.clone() });
            self.add_in_obj(InObjType::FontDesc, c.desc_ref, fd_slot, 0)?;
            self.copy_name(tag);
            let e = make_font_enc(self.doc, &c.font_dict);
            let enc = self.w.new_obj();
            self.encodings.push(UsedEncoding { enc, is_cid: e.is_cid, names: e.names });
            let font = self.add_in_obj(InObjType::Font, font_ref, fd_slot, enc)?;
            self.w.puts(b" "); self.w.num(font); self.w.puts(b" 0 R ");
        } else {
            self.copy_name(tag); self.w.puts(b" ");
            self.copy_object(&Object::Ref(font_ref.0, font_ref.1))?;
        }
        Ok(())
    }

    fn copy_font_resources(&mut self, obj: &Object) -> Result<(), Fail> {
        let Object::Dict(d) = obj else {
            return Err(Fail::msg(format!("PDF inclusion: invalid font resources dict type <{}>", obj.type_name()).into_bytes()));
        };
        self.w.puts(b"/Font << ");
        for i in 0..d.len() {
            let f = d.val_nf(i);
            match &f {
                Object::Ref(n, g) => self.copy_font(d.key(i), (*n, *g))?,
                Object::Dict(_) => { self.copy_name(d.key(i)); self.w.puts(b" "); self.copy_object(&f)?; }
                o => return Err(Fail::msg(format!("PDF inclusion: invalid font in reference type <{}>", o.type_name()).into_bytes())),
            }
        }
        self.w.puts(b">>\n");
        Ok(())
    }

    fn copy_other_resources(&mut self, obj: &Object, key: &[u8]) -> Result<(), Fail> {
        let bad_msg = if key == b"Subtype" {
            (!matches!(obj, Object::Name(_))).then_some(&b"PDF inclusion: Subtype in Resources dict is not a name (key '"[..])
        } else {
            (!matches!(obj, Object::Dict(_))).then_some(&b"PDF inclusion: invalid other resource which is no dict (key '"[..])
        };
        if let Some(pre) = bad_msg {
            let suf = format!("', type <{}>); ignored.", obj.type_name());
            self.w.op(Op::Warn([pre, key, suf.as_bytes()].concat()));
            return Ok(());
        }
        self.copy_name(key); self.w.puts(b" "); self.copy_object(obj)
    }

    fn copy_object(&mut self, obj: &Object) -> Result<(), Fail> {
        match obj {
            Object::Bool(b) => self.w.puts(if *b { b"true" } else { b"false" }),
            Object::Int(i) => self.w.printf(format_args!("{i}")),
            Object::Real(r) => { let s = convert_num_to_pdf(*r); self.w.puts(&s); }
            Object::Str(s) => self.copy_string(s),
            Object::Name(n) => self.copy_name(n),
            Object::Null => self.w.puts(b"null"),
            Object::Array(a) => {
                self.w.puts(b"[");
                for o in a.iter() {
                    if !matches!(o, Object::Name(_)) { self.w.puts(b" "); }
                    self.copy_object(o)?;
                }
                self.w.puts(b"]");
            }
            Object::Dict(d) => { self.w.puts(b"<<\n"); self.copy_dict(d)?; self.w.puts(b">>"); }
            Object::Stream(s) => {
                self.w.puts(b"<<\n"); self.copy_dict(&s.dict)?; self.w.puts(b">>\nstream\n");
                self.copy_raw_stream(s); self.w.puts(b"\nendstream");
            }
            Object::Ref(n, g) => {
                if *n == 0 { return Err(Fail::new("PDF inclusion: reference to invalid object (is the included pdf broken?)")); }
                let s = self.add_in_obj(InObjType::Other, (*n, *g), 0, 0)?;
                self.w.num(s); self.w.puts(b" 0 R");
            }
            o => return Err(Fail::msg(format!("PDF inclusion: type <{}> cannot be copied", o.type_name()).into_bytes())),
        }
        Ok(())
    }

    fn copy_string(&mut self, s: &[u8]) {
        if !s.contains(&0) {
            self.w.puts(b"(");
            for &c in s {
                if matches!(c, b'(' | b')' | b'\\') { self.w.printf(format_args!("\\{}", c as char)); }
                else if !(0x20..=0x7f).contains(&c) { self.w.printf(format_args!("\\{c:03o}")); }
                else { self.w.out(c); }
            }
            self.w.puts(b")");
        } else {
            self.w.puts(b"<");
            for &c in s { self.w.printf(format_args!("{c:02x}")); }
            self.w.puts(b">");
        }
    }

    fn write_refs(&mut self) -> Result<(), Fail> {
        let mut i = 0;
        while i < self.list.list.len() {
            if !self.list.list[i].written {
                self.list.list[i].written = true;
                let r = self.list.list[i].clone();
                let obj = self.doc.fetch(r.r.0, r.r.1, 0);
                let num = ObjNo::Slot(r.slot);
                match r.ty {
                    InObjType::Font => {
                        let Object::Dict(d) = &obj else {
                            return Err(Fail::msg(format!("PDF inclusion: invalid dict type <{}>", obj.type_name()).into_bytes()));
                        };
                        self.w.op(Op::BeginObj { obj: num, level: 2 });
                        self.copy_font_dict(d, &r)?; self.w.puts(b"\n"); self.w.op(Op::EndObj);
                    }
                    InObjType::Other => {
                        let level = if matches!(obj, Object::Stream(_)) { 0 } else { 2 };
                        self.w.op(Op::BeginObj { obj: num, level });
                        self.copy_object(&obj)?; self.w.puts(b"\n"); self.w.op(Op::EndObj);
                    }
                    InObjType::FontDesc => {}
                }
            }
            i += 1;
        }
        Ok(())
    }

    fn write_encodings(&mut self) -> Result<(), Fail> {
        while let Some(r) = self.encodings.pop() {
            if r.is_cid {
                return Err(Fail::new("PDF inclusion: CID fonts are not supported (try to disable font replacement to fix this)"));
            }
            self.w.op(Op::BeginDict { obj: ObjNo::Slot(r.enc), level: 1 });
            self.w.puts(b"/Type /Encoding\n/Differences [");
            let mut i_old = -2;
            for (i, n) in r.names.iter().enumerate() {
                if let Some(name) = n {
                    let i = i as i32;
                    if i == i_old + 1 { self.w.printf_bytes(b"/", name, b""); }
                    else if i_old == -2 { self.w.printf_bytes(format!("{i}/").as_bytes(), name, b""); }
                    else { self.w.printf_bytes(format!(" {i}/").as_bytes(), name, b""); }
                    i_old = i;
                }
            }
            self.w.puts(b"]\n"); self.w.op(Op::EndDict);
        }
        Ok(())
    }
}

pub(crate) fn convert_num_to_pdf(mut n: f64) -> Vec<u8> {
    const EPSILON: f64 = 0.5e-6;
    if n.abs() < EPSILON { return b"0".to_vec(); }
    let mut buf = Vec::with_capacity(24);
    if n < 0.0 { buf.push(b'-'); n = -n; }
    n += EPSILON;
    let to_i32 = |x: f64| if (-2147483649.0..2147483648.0).contains(&x) { x as i32 } else { i32::MIN };
    let ival = to_i32(n.floor());
    buf.extend_from_slice(ival.to_string().as_bytes());
    let mut fval = to_i32(((n - ival as f64) * 1_000_000.0).floor());
    if fval != 0 {
        buf.push(b'.');
        let (mut digits, mut len) = ([0u8; 6], 6usize);
        while fval % 10 == 0 && len > 0 { len -= 1; fval /= 10; }
        for i in (0..len).rev() { digits[i] = (fval % 10 + 48) as u8; fval /= 10; }
        buf.extend_from_slice(&digits[..len]);
    }
    buf
}

pub(crate) fn stripzeros(a: &[u8]) -> Vec<u8> {
    #[derive(Clone, Copy, PartialEq)]
    enum S { NoNum, DotNoNum, Int, Dot, LeadDot, Frac }
    let (mut out, mut s, mut t, mut q, mut r) = (a.to_vec(), S::NoNum, S::NoNum, 0usize, 0usize);
    for &c in a {
        s = match s {
            S::NoNum if c.is_ascii_digit() => S::Int,
            S::NoNum if c == b'.' => S::LeadDot,
            S::DotNoNum if c != b'.' && !c.is_ascii_digit() => S::NoNum,
            S::Int if c == b'.' => S::Dot,
            S::Int if !c.is_ascii_digit() => S::NoNum,
            S::Dot | S::LeadDot if c.is_ascii_digit() => S::Frac,
            S::Dot | S::LeadDot if c == b'.' => S::DotNoNum,
            S::Dot | S::LeadDot => S::NoNum,
            S::Frac if c == b'.' => S::DotNoNum,
            S::Frac if !c.is_ascii_digit() => S::NoNum,
            x => x,
        };
        match s {
            S::Dot => r = q,
            S::LeadDot => r = q + 1,
            S::Frac if c > b'0' => r = q + 1,
            S::NoNum if (t == S::Frac || t == S::Dot) && r != 0 => {
                q = r; r -= 1;
                if out[r] == b'.' { out[r] = b'0'; }
                r = 0;
            }
            _ => {}
        }
        out[q] = c; q += 1; t = s;
    }
    out.truncate(q);
    out
}

pub(crate) fn convert_string_to_pdf_string(input: &[u8]) -> Result<Vec<u8>, Fail> {
    let mut out = Vec::with_capacity(input.len() + 8);
    for &c in input {
        if out.len() + 5 > 1024 { return Err(Fail::new("buffer overflow in convertStringToPDFString")); }
        if !(b'!'..=b'~').contains(&c) { out.extend_from_slice(format!("\\{c:03o}").as_bytes()); }
        else if matches!(c, b'(' | b')' | b'\\') { out.push(b'\\'); out.push(c); }
        else { out.push(c); }
    }
    Ok(out)
}
