//! Extract `tikzcd` environments and optional document preamble from input bytes.

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Found { pub start: usize, pub end: usize, pub line: i32 }

#[derive(Debug, PartialEq, Eq)]
pub struct Input { pub preamble: Option<Preamble>, pub diagrams: Vec<Found> }

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Preamble { pub class: Option<(usize, usize)>, pub document: usize }

fn class_end(src: &[u8], at: usize) -> Option<usize> {
    let mut i = at + b"\\documentclass".len();
    let skip = |i: &mut usize| while src.get(*i).is_some_and(u8::is_ascii_whitespace) { *i += 1; };
    skip(&mut i);
    if src.get(i) == Some(&b'[') {
        i += src[i..].iter().position(|&c| c == b']')? + 1;
        skip(&mut i);
    }
    (src.get(i) == Some(&b'{')).then_some(())?;
    Some(i + src[i..].iter().position(|&c| c == b'}')? + 1)
}

const BEGIN: &[u8] = b"\\begin{tikzcd}";
const END: &[u8] = b"\\end{tikzcd}";

fn find_live(src: &[u8], needle: &[u8], mut at: usize) -> Option<usize> {
    loop {
        let k = src.get(at..)?.windows(needle.len()).position(|w| w == needle)? + at;
        let mut i = src[..k].iter().rposition(|&c| c == b'\n').map_or(0, |n| n + 1);
        let mut commented = false;
        while i < k {
            match src[i] {
                b'\\' => i += 1,
                b'%' => { commented = true; break; }
                _ => {}
            }
            i += 1;
        }
        if !commented { return Some(k); }
        at = k + needle.len();
    }
}

pub fn read(src: &[u8]) -> Input {
    let mut preamble = None;
    let mut search = 0;
    if let Some(document) = find_live(src, b"\\begin{document}", 0) {
        let class = find_live(&src[..document], b"\\documentclass", 0).and_then(|c| Some((c, class_end(src, c)?)));
        preamble = Some(Preamble { class, document });
        search = document;
    }
    let (mut diagrams, mut line, mut at) = (Vec::new(), 1i32, 0usize);
    while let Some(b) = find_live(src, BEGIN, search) {
        let start = b + BEGIN.len();
        let Some(end) = find_live(src, END, start) else { break };
        line += src[at..b].iter().filter(|&&c| c == b'\n').count() as i32;
        at = b;
        diagrams.push(Found { start, end, line });
        search = end + END.len();
    }
    if diagrams.is_empty() && preamble.is_none() {
        diagrams.push(Found { start: 0, end: src.len(), line: 1 });
    }
    Input { preamble, diagrams }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bodies<'a>(src: &'a [u8], i: &Input) -> Vec<&'a [u8]> {
        i.diagrams.iter().map(|d| &src[d.start..d.end]).collect()
    }

    #[test]
    fn environments_comments_and_preambles() {
        let src = b"text\n\\begin{tikzcd}A\\end{tikzcd}\n\n\\begin{tikzcd} B \\\\ C \\end{tikzcd}\nmore\n";
        let i = read(src);
        assert_eq!(bodies(src, &i), vec![&b"A"[..], &b" B \\\\ C "[..]]);
        assert_eq!((i.diagrams[0].line, i.diagrams[1].line, i.preamble), (2, 4, None));

        let body = b"A \\arrow[r] & B";
        assert_eq!(bodies(body, &read(body)), vec![&body[..]]);

        let cm = b"% \\begin{tikzcd} no \\end{tikzcd}\n50\\% \\begin{tikzcd} yes % \\end{tikzcd}\n\\end{tikzcd}\n";
        assert_eq!(bodies(cm, &read(cm)), vec![&b" yes % \\end{tikzcd}\n"[..]]);

        let doc = b"% head\n\\documentclass{article}\n\\usepackage{x}\n\\begin{document}\n\\begin{tikzcd}A\\end{tikzcd}\n\\end{document}\n";
        let i = read(doc);
        let p = i.preamble.unwrap();
        let (a, b) = p.class.unwrap();
        assert_eq!((&doc[a..b], &doc[a..p.document]), (&b"\\documentclass{article}"[..], &b"\\documentclass{article}\n\\usepackage{x}\n"[..]));
        assert_eq!(bodies(doc, &i), vec![&b"A"[..]]);

        let ml = b"\\documentclass[a4paper,\n  12pt]\n{amsart}\n\\begin{document}\n\\end{document}";
        let p = read(ml).preamble.unwrap();
        assert_eq!(&ml[p.class.unwrap().1..p.document], b"\n");

        let inp = b"\\input{header}\n\\begin{document}\n\\begin{tikzcd}A\\end{tikzcd}\n\\end{document}\n";
        assert_eq!(read(inp).preamble, Some(Preamble { class: None, document: 15 }));
        assert!(read(b"\\documentclass{article}\n\\begin{document}\nx\n\\end{document}\n").diagrams.is_empty());
        assert_eq!(read(b"\\begin{tikzcd}A\\end{tikzcd}\n\\begin{tikzcd}B").diagrams.len(), 1);
    }
}
