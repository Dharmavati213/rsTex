//! Oracle table tests for MD5 and zlib inflate.
use rstex_pdfio::md5::md5;
use rstex_pdfio::*;

fn unhex(s: &str) -> Vec<u8> {
    let v = |c: u8| (c as char).to_digit(16).unwrap() as u8;
    s.as_bytes().chunks_exact(2).map(|p| v(p[0]) * 16 + v(p[1])).collect()
}

fn upper(d: &[u8]) -> String {
    let mut v = Vec::new();
    write_hex(&mut v, d);
    String::from_utf8(v).unwrap()
}

fn pattern(mut x: u32, n: usize) -> Vec<u8> {
    (0..n).map(|_| { x = x.wrapping_mul(1664525).wrapping_add(1013904223); (x >> 24) as u8 }).collect()
}

fn spec<'a>(f: &'a [&'a str]) -> (Vec<u8>, &'a [&'a str]) {
    match f[0] {
        "hex" => (unhex(f[1]), &f[2..]),
        "repeat" => (vec![f[1].parse().unwrap(); f[2].parse().unwrap()], &f[3..]),
        "range" => ((f[1].parse::<u16>().unwrap()..=f[2].parse().unwrap()).map(|b| b as u8).collect(), &f[3..]),
        "pattern" => (pattern(f[1].parse().unwrap(), f[2].parse().unwrap()), &f[3..]),
        other => panic!("unknown input {other}"),
    }
}

#[test]
fn md5_oracle_strings_and_files() {
    let (mut ns, mut nf) = (0, 0);
    for line in include_str!("../testdata/md5_oracle.tsv").lines() {
        let f: Vec<&str> = line.split('\t').collect();
        if f[0] == "file" {
            let data = pattern(f[1].parse().unwrap(), f[2].parse().unwrap());
            assert_eq!(upper(&md5(&data)), f[3]);
            let mut m = Md5::new();
            for c in data.chunks(1024) { m.update(c); }
            assert_eq!(upper(&m.finish()), f[3]);
            nf += 1;
        } else {
            let (data, rest) = spec(&f);
            assert_eq!(upper(&md5(&data)), rest[0], "{line}");
            ns += 1;
        }
    }
    assert!(ns >= 30 && nf >= 20);
}

#[test]
fn inflate_oracle() {
    let mut n = 0;
    for line in include_str!("../testdata/inflate_oracle.tsv").lines() {
        let f: Vec<&str> = line.split('\t').collect();
        let (plain, rest) = spec(&f[1..]);
        let z = unhex(rest[0]);
        let mut out = Vec::new();
        assert_eq!(inflate(&z, &mut out), Ok(z.len()));
        assert_eq!(out, plain);
        let (mut i, mut out) = (Inflater::new(), Vec::new());
        for c in z.chunks(3) { i.push(c, &mut out).unwrap(); }
        assert!(i.finished() && out == plain);
        n += 1;
    }
    assert!(n >= 20);
}
