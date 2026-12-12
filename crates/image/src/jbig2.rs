//! writejbig2.c: `read_jbig2_info`, `write_jbig2` and `flushjbig2page0objects`.

use crate::Fail;
use crate::out::{ObjNo, Op, Slot, SlotAlloc, Writer};

const PREMATURE: &str = "getc() failed; premature end of JBIG2 image file";

#[derive(Clone, Debug, Default)]
struct SegInfo {
    segnum: u32, isrefered: bool, refers: bool, seghdrflags: u32, pageassocsizeflag: bool,
    countofrefered: u32, fieldlen: u32, segnumwidth: u32, segpage: i64, segdatalen: u32,
    hdrstart: i64, hdrend: i64, datastart: i64, dataend: i64,
    endofstripeflag: bool, endofpageflag: bool, pageinfoflag: bool, endoffileflag: bool,
}

#[derive(Clone, Debug, Default)]
struct PageInfo {
    segments: Vec<SegInfo>, pagenum: u32, width: u32, height: u32,
    xres: u32, yres: u32, stripinginfo: u32, stripedheight: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Jbig2File {
    filesize: i64, pages: Vec<PageInfo>, page0: Option<PageInfo>,
    filehdrflags: u32, sequentialaccess: bool, numofpages: u32, pdfpage0: Option<Slot>,
}

impl Jbig2File {
    fn page_ref(&self, page: u32, idx: usize) -> &PageInfo {
        if page > 0 { &self.pages[idx] } else { self.page0.as_ref().unwrap() }
    }
    fn seg_mut(&mut self, page: u32, idx: usize, s: usize) -> &mut SegInfo {
        if page > 0 { &mut self.pages[idx].segments[s] } else { &mut self.page0.as_mut().unwrap().segments[s] }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Jbig2Info { pub pages: i32, pub width: i32, pub height: i32, pub x_res: i32, pub y_res: i32 }

struct Rd<'a> { d: &'a [u8], pos: i64 }

impl Rd<'_> {
    fn getc(&mut self) -> Result<u32, Fail> {
        if self.pos >= 0 && (self.pos as u64) < self.d.len() as u64 {
            let c = self.d[self.pos as usize];
            self.pos += 1;
            Ok(c as u32)
        } else { Err(Fail::new(PREMATURE)) }
    }
    fn read2(&mut self) -> Result<u32, Fail> { Ok((self.getc()? << 8) + self.getc()?) }
    fn read4(&mut self) -> Result<u32, Fail> { Ok(self.read2()?.wrapping_shl(16).wrapping_add(self.read2()?)) }
    fn read_w(&mut self, w: u32) -> Result<u32, Fail> {
        match w { 1 => self.getc(), 2 => self.read2(), _ => self.read4() }
    }
    fn seek(&mut self, p: i64) -> Result<(), Fail> {
        if p < 0 { return Err(Fail::new("fseeko failed")); }
        self.pos = p;
        Ok(())
    }
}

fn getstreamlen(segs: &[SegInfo], refer: bool) -> i64 {
    segs.iter().filter(|s| refer || s.isrefered).map(|s| (s.hdrend - s.hdrstart) + (s.dataend - s.datastart)).sum()
}

fn readfilehdr(fip: &mut Jbig2File, r: &mut Rd<'_>) -> Result<(), Fail> {
    r.seek(0)?;
    for &id in b"\x97JB2\r\n\x1a\n" {
        if r.getc()? != id as u32 {
            return Err(Fail::new("readfilehdr(): reading JBIG2 image file failed: ID string missing"));
        }
    }
    fip.filehdrflags = r.getc()?;
    fip.sequentialaccess = fip.filehdrflags & 1 != 0;
    if fip.sequentialaccess { fip.filesize = r.d.len() as i64; r.seek(9)?; }
    if fip.filehdrflags >> 1 == 0 { fip.numofpages = r.read4()?; }
    Ok(())
}

fn checkseghdrflags(sip: &mut SegInfo) -> Result<(), Fail> {
    (sip.endofstripeflag, sip.endofpageflag, sip.pageinfoflag, sip.endoffileflag) = (false, false, false, false);
    match sip.seghdrflags & 0x3f {
        0 | 4 | 6 | 7 | 16 | 20 | 22 | 23 | 36 | 38 | 39 | 40 | 42 | 43 | 52 | 53 | 62 => {}
        48 => sip.pageinfoflag = true,
        49 => sip.endofpageflag = true,
        50 => sip.endofstripeflag = true,
        51 => sip.endoffileflag = true,
        _ => return Err(Fail::new("checkseghdrflags(): unknown segment type in JBIG2 image file")),
    }
    Ok(())
}

fn readseghdr(fip: &Jbig2File, r: &mut Rd<'_>, sip: &mut SegInfo) -> Result<bool, Fail> {
    sip.hdrstart = r.pos;
    if fip.sequentialaccess && sip.hdrstart == fip.filesize { return Ok(false); }
    sip.segnum = r.read4()?;
    sip.seghdrflags = r.getc()?;
    checkseghdrflags(sip)?;
    if fip.sequentialaccess && sip.endoffileflag { return Ok(true); }
    sip.pageassocsizeflag = (sip.seghdrflags >> 6) & 1 != 0;
    sip.countofrefered = r.getc()? >> 5;
    if sip.countofrefered < 5 { sip.fieldlen = 1; }
    else { sip.fieldlen = 5 + sip.countofrefered / 8; r.seek(r.pos + sip.fieldlen as i64 - 1)?; }
    sip.segnumwidth = if sip.segnum <= 256 { 1 } else if sip.segnum <= 65536 { 2 } else { 4 };
    for _ in 0..sip.countofrefered { r.read_w(sip.segnumwidth)?; }
    sip.segpage = if sip.pageassocsizeflag { r.read4()? as i64 } else { r.getc()? as i64 };
    sip.segdatalen = r.read4()?;
    sip.hdrend = r.pos;
    Ok(true)
}

pub fn rd_jbig2_info(data: &[u8]) -> Result<Jbig2File, Fail> {
    let (mut fip, mut r) = (Jbig2File::default(), Rd { d: data, pos: 0 });
    let (mut streampos, mut currentpage) = (0i64, 0i64);
    readfilehdr(&mut fip, &mut r)?;
    if !fip.sequentialaccess {
        let mut tmp = SegInfo::default();
        while !tmp.endoffileflag { readseghdr(&fip, &mut r, &mut tmp)?; }
        streampos = tmp.hdrend;
        readfilehdr(&mut fip, &mut r)?;
    }
    loop {
        let mut sip = SegInfo::default();
        if !readseghdr(&fip, &mut r, &mut sip)? || sip.endoffileflag { break; }
        let in_pages = sip.segpage > 0;
        if in_pages {
            if sip.segpage > currentpage { fip.pages.push(PageInfo::default()); currentpage = sip.segpage; }
        } else if fip.page0.is_none() { fip.page0 = Some(PageInfo::default()); }
        sip.datastart = if !fip.sequentialaccess { streampos } else { sip.hdrend };
        sip.dataend = sip.datastart + sip.segdatalen as i64;
        if !fip.sequentialaccess && (sip.pageinfoflag || sip.endofstripeflag) { r.seek(sip.datastart)?; }
        let mut seekdist = sip.segdatalen as i64;
        let last_page = if in_pages { fip.pages.len() - 1 } else { 0 };
        {
            let pip = if in_pages { &mut fip.pages[last_page] } else { fip.page0.as_mut().unwrap() };
            if sip.pageinfoflag {
                pip.pagenum = sip.segpage as u32;
                pip.width = r.read4()?; pip.height = r.read4()?;
                pip.xres = r.read4()?; pip.yres = r.read4()?;
                r.getc()?;
                pip.stripinginfo = r.read2()?;
                seekdist -= 19;
            }
            if sip.endofstripeflag { pip.stripedheight = r.read4()?; seekdist -= 4; }
        }
        if !fip.sequentialaccess && (sip.pageinfoflag || sip.endofstripeflag) { r.seek(sip.hdrend)?; }
        if !fip.sequentialaccess { streampos += sip.segdatalen as i64; } else { r.seek(r.pos + seekdist)?; }
        let pip = if in_pages { &mut fip.pages[last_page] } else { fip.page0.as_mut().unwrap() };
        if sip.endofpageflag && currentpage != 0 && (pip.stripinginfo >> 15) != 0 { pip.height = pip.stripedheight; }
        if !sip.endofpageflag { pip.segments.push(sip); }
    }
    Ok(fip)
}

fn find_page(pages: &[PageInfo], pagenum: u32) -> Option<usize> { pages.iter().position(|p| p.pagenum == pagenum) }

pub fn read_jbig2_info(fip: &Jbig2File, selected_page: i32) -> Result<Jbig2Info, Fail> {
    if selected_page < 1 {
        return Err(Fail::msg(
            format!("read_jbig2_info(): page {selected_page} not in JBIG2 image file; page must be > 0").into_bytes(),
        ));
    }
    let Some(i) = find_page(&fip.pages, selected_page as u32) else {
        return Err(Fail::msg(format!("read_jbig2_info(): page {selected_page} not found in JBIG2 image file").into_bytes()));
    };
    let pip = &fip.pages[i];
    Ok(Jbig2Info {
        pages: fip.numofpages as i32, width: pip.width as i32, height: pip.height as i32,
        x_res: (pip.xres as f64 * 0.0254 + 0.5) as i32, y_res: (pip.yres as f64 * 0.0254 + 0.5) as i32,
    })
}

fn markpage0seg(page0: &mut PageInfo, r: &mut Rd<'_>, referedseg: u32) -> Result<(), Fail> {
    if let Some(i) = page0.segments.iter().position(|s| s.segnum == referedseg) {
        if !page0.segments[i].refers && page0.segments[i].countofrefered > 0 { checkseghdr(page0, r, i)?; }
        page0.segments[i].isrefered = true;
    }
    Ok(())
}

fn checkseghdr(page0: &mut PageInfo, r: &mut Rd<'_>, i: usize) -> Result<(), Fail> {
    let s = &page0.segments[i];
    let (fieldlen, count, width, assoc) = (s.fieldlen, s.countofrefered, s.segnumwidth, s.pageassocsizeflag);
    r.seek(r.pos + fieldlen as i64 + 5)?;
    for _ in 0..count {
        let referedseg = r.read_w(width)?;
        if !page0.segments[i].refers { markpage0seg(page0, r, referedseg)?; }
    }
    if count > 0 { page0.segments[i].refers = true; }
    r.seek(r.pos + if assoc { 8 } else { 5 })?;
    Ok(())
}

fn wr_jbig2(fip: &mut Jbig2File, data: &[u8], page: u32, slots: &mut SlotAlloc) -> Result<Vec<Op>, Fail> {
    let mut w = Writer::new(slots);
    let page_index = if page > 0 {
        let i = find_page(&fip.pages, page).ok_or_else(|| Fail::new("write_jbig2(): page not found"))?;
        let pip = &fip.pages[i];
        let (width, height, len) = (pip.width as i32, pip.height as i32, getstreamlen(&pip.segments, true));
        w.puts(b"/Type /XObject\n/Subtype /Image\n");
        w.printf(format_args!("/Width {width}\n/Height {height}\n"));
        w.puts(b"/ColorSpace /DeviceGray\n/BitsPerComponent 1\n");
        w.printf(format_args!("/Length {len}\n"));
        w.puts(b"/Filter [/JBIG2Decode]\n");
        if fip.page0.is_some() {
            let slot = *fip.pdfpage0.get_or_insert_with(|| w.new_obj());
            w.puts(b"/DecodeParms [<< /JBIG2Globals "); w.num(slot); w.puts(b" 0 R >>]\n");
        }
        i
    } else {
        let obj = fip.pdfpage0.map_or(ObjNo::Known(0), ObjNo::Slot);
        w.op(Op::BeginDict { obj, level: 0 });
        let len = getstreamlen(&fip.page0.as_ref().unwrap().segments, false);
        w.printf(format_args!("/Length {len}\n"));
        0
    };
    w.puts(b">>\nstream\n");
    let mut r = Rd { d: data, pos: 0 };
    let nsegs = fip.page_ref(page, page_index).segments.len();
    for s in 0..nsegs {
        let sip = &fip.page_ref(page, page_index).segments[s];
        if sip.isrefered || page > 0 {
            let hdrstart = sip.hdrstart;
            r.seek(hdrstart)?;
            writeseghdr(fip, &mut r, &mut w, page, page_index, s)?;
            let sip = &fip.page_ref(page, page_index).segments[s];
            let (datastart, dataend) = (sip.datastart, sip.dataend);
            r.seek(datastart)?;
            for _ in datastart..dataend { w.out(r.getc()? as u8); }
        }
    }
    w.op(Op::EndStream);
    Ok(w.ops)
}

fn writeseghdr(
    fip: &mut Jbig2File, r: &mut Rd<'_>, w: &mut Writer<'_>, page: u32, page_index: usize, s: usize,
) -> Result<(), Fail> {
    let sip = &fip.page_ref(page, page_index).segments[s];
    let (fieldlen, count, width, assoc, segpage) =
        (sip.fieldlen, sip.countofrefered, sip.segnumwidth, sip.pageassocsizeflag, sip.segpage);
    for _ in 0..5 + fieldlen { w.out(r.getc()? as u8); }
    for _ in 0..count {
        let v = r.read_w(width)?;
        match width {
            1 => w.out(v as u8),
            2 => { w.out((v >> 8) as u8); w.out(v as u8); }
            _ => for sh in [24, 16, 8, 0] { w.out((v >> sh) as u8); }
        }
        let refers = fip.page_ref(page, page_index).segments[s].refers;
        if let Some(p0) = fip.page0.as_mut() && !refers { markpage0seg(p0, r, v)?; }
    }
    if count > 0 { fip.seg_mut(page, page_index, s).refers = true; }
    if assoc { for _ in 0..3 { r.getc()?; w.out(0); } }
    r.getc()?;
    w.out(u8::from(segpage > 0));
    for _ in 0..4 { w.out(r.getc()? as u8); }
    Ok(())
}

pub fn write_jbig2(fip: &mut Jbig2File, data: &[u8], selected_page: i32, slots: &mut SlotAlloc) -> Result<Vec<Op>, Fail> {
    let i = find_page(&fip.pages, selected_page as u32).ok_or_else(|| Fail::new("write_jbig2(): page not found"))?;
    wr_jbig2(fip, data, fip.pages[i].pagenum, slots)
}

pub fn flush_page0(fip: &mut Jbig2File, data: &[u8], slots: &mut SlotAlloc) -> Result<Vec<Op>, Fail> {
    if fip.page0.is_some() { wr_jbig2(fip, data, 0, slots) } else { Ok(Vec::new()) }
}
