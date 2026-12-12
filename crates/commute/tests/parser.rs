//! Parser grammar, key resolution, styles, user keys, and rejection tests.

use commute::{AllowAll, BoxDim, Color, Diagram, FontParams, Item, LabelFont, NextCell, Policy, Role, Seg, StandardLatex, Unsupported, UserKey, UserKeys};

const F: FontParams = FontParams::ARTICLE_10PT;

fn parse_with(src: &str, policy: &dyn Policy) -> Result<Diagram, &'static str> {
    let mut d = Diagram::new();
    d.parse(b"", src.as_bytes(), F, policy).map(|()| d).map_err(|u| u.reason)
}
fn accepted(src: &str) -> Diagram { parse_with(src, &StandardLatex).unwrap_or_else(|e| panic!("refused {src}: {e}")) }
fn refused(src: &str) -> &'static str { parse_with(src, &StandardLatex).err().unwrap_or_else(|| panic!("accepted: {src}")) }
fn with_preset(preset: &str, env: &str) -> Result<Diagram, &'static str> {
    let mut d = Diagram::new();
    d.parse(preset.as_bytes(), env.as_bytes(), F, &StandardLatex).map(|()| d).map_err(|u| u.reason)
}
fn lay_out(d: &mut Diagram) {
    d.layout(&vec![BoxDim { w: 8.0, h: 7.0, d: 0.0 }; d.cells().len()], &vec![BoxDim { w: 4.0, h: 5.0, d: 1.0 }; d.labels().len()]).unwrap();
}
fn content(d: &Diagram, cell: usize) -> String {
    d.cell_content(cell).map(|s| String::from_utf8_lossy(s).into_owned()).collect::<Vec<_>>().join("|")
}

#[test]
fn cells_comments_options_and_old_syntax() {
    let d = accepted(r"A & B \\ C");
    assert_eq!((d.rows(), d.cols(), d.cells().len(), content(&d, 1)), (2, 2, 3, "B".into()));
    assert!(d.cells().iter().all(|c| c.has_node));
    assert_eq!(accepted(r" & {} & \arrow[l] ").cells().iter().map(|c| c.has_node).collect::<Vec<_>>(), [false, true, true]);
    assert!(accepted(r"[nodes in empty cells] A & \\ & B").cells().iter().all(|c| c.has_node));
    let d = accepted("A & B \\\\\n");
    assert_eq!((d.rows(), d.cells().len(), d.cells()[2].has_node), (2, 3, false));
    assert_eq!(content(&accepted(r"A \arrow[r] B & C"), 0), "A|B");

    let d = accepted("A % comment & \\\\ {\n  \\arrow[r] % another\n  &\n  B");
    assert_eq!((d.rows(), content(&d, 0), d.arrows()), (1, "A".into(), 1));
    assert_eq!(content(&accepted("\\alpha%\nb & c"), 0), "\\alpha b");
    assert_eq!(content(&accepted(r"5\% & c"), 0), r"5\%");
    accepted("A %\n%\n& B");
    for s in ["A\n\n& B", "A\n  \n& B", "A %\n\n& B"] { assert_eq!(refused(s), "empty line (\\par) inside the diagram"); }
    assert_eq!(refused(r"A \par & B"), "\\par inside the diagram");

    assert_eq!(accepted(r#"A \arrow[r,"{[x]}"] & B"#).text(accepted(r#"A \arrow[r,"{[x]}"] & B"#).labels()[0].text), b"[x]");
    let d = accepted(r#"A \arrow[r,"{f,g}","a=b"] & B"#);
    assert_eq!((d.text(d.labels()[0].text), d.text(d.labels()[1].text)), (&b"f,g"[..], &b"a=b"[..]));
    assert_eq!(accepted(r#"A \arrow[ r , , "f" ,] & B"#).labels().len(), 1);
    for s in [r#"A \arrow[r,"f"{near start} anything=here] & B"#, r#"A \arrow[r,"f"'{near start}] & B"#, r#"A \arrow[r,"f"' near start] & B"#] { accepted(s); }
    assert_eq!((refused(r#"A \arrow[r,"f] & B"#), refused(r"A \arrow[r & B")), ("label without a closing quote", "unterminated arrow options"));

    let d = accepted(r"A \arrow{r}{f}{g} & B");
    assert_eq!((d.arrows(), d.labels().len(), d.text(d.labels()[1].text)), (1, 2, &b"g"[..]));
    assert_eq!(accepted(r"A \arrow[two heads]{r}[swap]{p}[near end]{q} & B").labels().len(), 2);
    for s in [r"A \rar \dar & B \\ C \urar & D \ar[u] \ular \lar", r"A \drar[hook]{f} & \\ & B \ular[dashed]", r"A \arrow[r] {B} & C"] {
        let mut d = accepted(s); lay_out(&mut d);
    }
    assert_eq!((refused(r"A \arrow & B"), refused(r"A \arrow{r}[swap] f & B")), ("\\arrow without [ or {", "positional label options without a label in braces"));
}

#[test]
fn policy_structure_and_unknown_keys_refused() {
    for (s, why) in [
        (r"\pb & B", "control sequence that may hide structure"), (r"A \nextrow C", "control sequence that may hide structure"),
        (r"\tikzset{x} & B", "control sequence that may hide structure"), (r"\def\x{y} A", "control sequence that may hide structure"),
        (r#"A \arrow[r,"\mine"] & B"#, "control sequence that may hide structure"), (r"\begin{mine} a \end{mine} & B", "environment that may hide structure"),
        (r"A \begin{tikzcd} B \end{tikzcd}", "nested tikzcd"), (r"A \end{tikzcd}", "\\end without its \\begin"),
        (r"{A & B}", "cell separator inside a group"), (r"A }", "unbalanced braces"), (r"{A", "unbalanced braces"),
        (r"\begin{matrix} a", "unclosed environment"), (r"\begin{matrix} a \end{pmatrix}", "\\end without its \\begin"),
        (r"{\arrow[r]} & B", "arrow command inside a group"), (r"$x$ & B", "$ in a math cell"), (r"# & B", "# in a cell"),
        (r"\[ a \] & B", "math shift inside the diagram"), (r"|x| & B", "cell starting with | but not |[...]|"),
        ("A \\", "a backslash at the end of the diagram"), (r"A \\* B", "\\\\*"),
        (r"A \arrow[r,Rrightarrow] & B", "unknown arrow key"), (r"A \arrow[r,-Stealth] & B", "unknown arrow key"),
        (r"A \arrow[r,relative] & B", "unknown arrow key"), (r"A \arrow[r,font=\tiny] & B", "unknown arrow key"),
        (r"A \arrow[r,foo=bar] & B", "unknown arrow key"), (r#"A \arrow[r,"f"{draw}] & B"#, "unknown label key"),
        (r#"A \arrow[r,"f"{auto=right}] & B"#, "unknown label key"), (r"|[fill=red]| A", "unknown cell key"),
        (r"[nodes={red}] A", "unknown diagram option"), (r"[transform shape] A", "unknown diagram option"),
        (r#"["f"] A"#, "label in the diagram's options"), (r"[arrow style=math font] A", "arrow style other than Latin Modern and tikz"),
        (r"[every arrow/.style={thick}] A", "tikz-cd's own styles are modified"), (r"[hook/.style={thick}] A", "tikz-cd's own styles are modified"),
        (r"[1-row diagram/.style={}] A", "N-row diagram style"), (r"[row sep/foo=1cm] A", "separation name tikz-cd does not define"),
        (r"A \arrow[r,red!x] & B", "colour not known without xcolor"), (r"A \arrow[r,color=mine] & B", "colour not known without xcolor"),
        (r"A \arrow[r,shorten=\the\dimen0] & B", "expression outside the supported subset of pgfmath"),
        (r"A \arrow[r,double distance=2pt] & B", "double distance without double"),
        (r"[baseline=(X)] A", "baseline coordinate outside the supported forms"),
        (r"[baseline=(current bounding box.base)] A", "baseline coordinate outside the supported forms"),
        (r"A \arrow[r,squiggly={segment length=1pt}] & B", "decoration key other than pre and post length"),
        (r"A \arrow[r,squiggly={pre length=2\pgflinewidth}] & B", "decoration length in terms of the line width"),
        (r"[scale=2] A \arrow[r] & B", "scale on the diagram"),
    ] { assert_eq!(refused(s), why, "{s}"); }
    assert_eq!(content(&parse_with(r"\pb & B", &AllowAll).unwrap(), 0), r"\pb");
    for ok in [
        r"\alpha_{\mathrm{x}}^{2} & \frac{a}{b} & \displaystyle\bigoplus_{i\in I} A_i & \begin{pmatrix} a & b \\ c & d \end{pmatrix}",
        r"[math mode=false] $x$ & B", r"\text{$x$} & B", r"[scale=1] A \arrow[r] & B",
    ] { accepted(ok); }
}

#[test]
fn styles_seps_key_order_cells_double_and_labels() {
    let mut d = accepted(r#"[foo/.style={hook,"x"}] A \arrow[r,foo] & B"#);
    assert_eq!(d.labels().len(), 1); lay_out(&mut d);
    accepted(r"[every node/.style={scale=.5},column 2/.style={red},row 1/.style={font=\tiny}] A & B");
    assert_eq!(refused(r"[foo/.style={#1,#2}] A \arrow[r,foo=x] & B"), "style with a parameter");
    assert_eq!(refused(r"[foo/.style={##1}] A \arrow[r,foo=x] & B"), "style with a parameter");
    assert_eq!(refused(r"[foo/.style={red,#1}] A \arrow[r,foo] & B"), "style with a parameter and no value");
    assert_eq!(refused(r"[foo/.style={foo}] A \arrow[r,foo] & B"), "key lists nested too deeply");
    assert_eq!(refused("[a/.style={b,b,b,b,b,b,b,b},b/.style={c,c,c,c,c,c,c,c},c/.style={d,d,d,d,d,d,d,d},d/.style={e,e,e,e,e,e,e,e},e/.style={r}] A \\arrow[a] & B"), "user styles expand too far");
    let mut d = with_preset(r"arrows={thick},every label/.append style={inner sep=3pt},mine/.style={dashed}", r"A \arrow[r,mine,red,thin] & B").unwrap();
    lay_out(&mut d);
    assert_eq!(with_preset("row sep=large", "A").err(), Some("separation set outside the diagram"));

    let (mut a, mut b) = (accepted(r"A &[1cm] B \\ C & D"), accepted(r"A & B \\ C &[1cm] D"));
    lay_out(&mut a); lay_out(&mut b);
    assert!((a.result().matrix_w - b.result().matrix_w - 28.45274).abs() < 1e-3);
    let mut d = accepted(r"[column sep={2cm,between origins}] A & BBBBBB & C"); lay_out(&mut d);
    assert!((d.result().matrix_w - (2.0 * 56.90548 + 8.0 + 2.0 * 4.30554)).abs() < 1e-3);
    let (mut d, mut e) = (accepted(r"[sep=small] A \\ B"), accepted(r"[row sep=0.9em] A \\ B"));
    lay_out(&mut d); lay_out(&mut e);
    assert_eq!(d.result().matrix_h, e.result().matrix_h);

    let dash_of = |src: &str| {
        let mut d = accepted(src); lay_out(&mut d);
        d.draw_list().items.iter().find_map(|i| match i { Item::ArrowBegin { dash, .. } => Some(dash.values().to_vec()), _ => None }).unwrap()
    };
    let (v1, v2) = (dash_of(r"A \arrow[r,thick,dashed] & B"), dash_of(r"A \arrow[r,dashed,thick] & B"));
    assert!((v1[0] - 5.6).abs() < 1e-4 && (v1[1] - 3.2).abs() < 1e-4 && (v2[0] - 7.0 * F.rt).abs() < 1e-3);
    let mut d = accepted(r"A \arrow[r,d] & B \\ C"); lay_out(&mut d);
    let (s, e) = d.draw_list().items.iter().find_map(|i| match i {
        Item::Stroke { role: Role::Line, path, .. } => {
            let segs = d.draw_list().path(*path);
            let Seg::Move(a) = segs[0] else { panic!() };
            let (Seg::Line(b) | Seg::Curve(_, _, b)) = *segs.last().unwrap() else { panic!() };
            Some((a, b))
        }
        _ => None,
    }).unwrap();
    assert!((s.x - e.x).abs() < 1e-6);

    let font = |src: &str| { let d = accepted(src); String::from_utf8_lossy(d.text(d.cells()[0].font())).into_owned() };
    for (src, w) in [
        (r"[cells={nodes={font=\small}, font=\large}] A", r"\small"), (r"[cells={nodes={font=\small}}, cells={font=\large}] A", r"\small"),
        (r"[cells={font=\large, nodes={font=\small}}] A", r"\small"), (r"[cells={nodes={font=\small}}] |[font=\large]| A", r"\large"),
        (r"[cells={font=\large}, font=\small] A", r"\large"), (r"[font=\small, cells={font=\large}] A", r"\large"),
        (r"[cells={nodes={font=\large}}, font=\small] A", r"\large"), (r"[cells={font=}, font=\small] A", ""),
        (r"[font=\small, cells={inner sep=1pt}, font=\large] A", r"\large"),
    ] { assert_eq!(font(src), w, "{src}"); }
    assert_eq!(with_preset(r"cells={font=\large}", r"[font=\small] A").unwrap().text(with_preset(r"cells={font=\large}", r"[font=\small] A").unwrap().cells()[0].font()), br"\large");
    assert_eq!(refused(r"|[nodes={inner sep=5pt}]| A"), "nodes= where every node has run");
    assert_eq!(refused(r"[cells={nodes={nodes={inner sep=5pt}}}] A"), "nodes= where every node has run");

    let inner = |src: &str| {
        let mut d = accepted(src); lay_out(&mut d);
        d.draw_list().items.iter().find_map(|i| match *i { Item::Stroke { role: Role::Inner, width, color, .. } => Some((width, color)), _ => None }).unwrap()
    };
    let (line, white) = inner(r"A \arrow[r,Rightarrow] & B");
    assert!((line - (0.45 * F.ex - F.rt)).abs() < 1e-4 && white == Some(Color::WHITE));
    for src in [r"A \arrow[r,double,Rightarrow] & B", r"A \arrow[r,Rightarrow,double] & B", r"A \arrow[r,double distance=2pt,Rightarrow] & B", r"[arrows={double}] A \arrow[r,equal] & B", r"A \arrow[r,double=red,Rightarrow] & B"] {
        assert_eq!(inner(src), (line, white), "{src}");
    }
    assert_eq!(inner(r"A \arrow[r,Rightarrow,double=red] & B"), (line, Some(Color::Rgb(1.0, 0.0, 0.0))));
    assert_eq!((inner(r"A \arrow[r,Rightarrow,double distance=2pt] & B").0, inner(r"A \arrow[r,Rightarrow,double,double distance=1pt] & B").0), (2.0, 1.0));
    assert!((inner(r"A \arrow[r,double] & B").0 - 0.6).abs() < 1e-4);

    let d = accepted(r#"[labels={font=\small}] A \arrow[r,phantom,"f"] \arrow[d,labels={font=\small},phantom,"g"] \arrow[dr,phantom,labels={font=\small},"h"] & B \\ C & D"#);
    assert_eq!((d.labels()[0].font, d.labels()[1].font), (LabelFont::Text, LabelFont::Text));
    assert!(matches!(d.labels()[2].font, LabelFont::Command(s) if d.text(s) == b"\\small"));
    let d = accepted(r#"[arrows={text=red}] A \arrow[r,text=red,color=blue,"f"] \arrow[d,text=red,blue,"g"] \arrow[dr,blue,text=red,draw=blue,"h"] \arrow[rr,color=blue,"k"] & B & E \\ C & D"#);
    let (red, blue) = (Some(Color::Rgb(1.0, 0.0, 0.0)), Some(Color::Rgb(0.0, 0.0, 1.0)));
    assert_eq!(d.labels().iter().map(|l| l.color).collect::<Vec<_>>(), [blue, blue, red, blue]);
}

#[test]
fn arrow_ends_directories_tips_next_cell_and_node_start() {
    let layout_err = |s: &str| {
        let mut d = accepted(s);
        d.layout(&vec![BoxDim::default(); d.cells().len()], &vec![BoxDim::default(); d.labels().len()]).err().map(|e| e.reason)
    };
    let bad = Some("arrow end is not a node");
    for s in [r"A \arrow[r] & ", r"A \arrow[rr] & B", r"A \arrow[u] & B", r"A \arrow[to=2-1] & B", r"A \arrow[to=0-1] & B", r"A \arrow[to=X] & B", r"A \arrow[r,from=X] & B", r#"A \arrow[to=U] \arrow[r,"f"{name=U}] & B"#, r"A \arrow[rrr,loop,looseness=2] & B"] {
        assert_eq!(layout_err(s), bad, "{s}");
    }
    for s in [r#"A \arrow[r,"f"{name=U}] \arrow[to=U] & B"#, r"A \arrow[to=X] & |[alias=X]| B", r"A \arrow[to=1-2] & B", r"A \arrow[to=\tikzcdmatrixname-1-2] & B", r"A \arrow[] & B", r"A \arrow[rrr,loop] & B"] {
        assert_eq!(layout_err(s), None, "{s}");
    }
    let mut d = Diagram::new();
    assert_eq!(d.layout(&[], &[]).unwrap_err().reason, "layout without a parsed diagram");
    d.parse(b"", b"A & B", F, &StandardLatex).unwrap();
    assert_eq!(d.layout(&[BoxDim::default()], &[]).unwrap_err().reason, "fewer measured boxes than cells and labels");
    let _ = d.parse(b"", b"A \\arrow[foo] & B", F, &StandardLatex);
    assert_eq!(d.layout(&[BoxDim::default(); 2], &[]).unwrap_err().reason, "layout without a parsed diagram");

    let d = with_preset(r##"lab/.style={"#1"}"##, r"A \arrow[r,lab=f] \arrow[d,lab=g] & B \\ C").unwrap();
    assert_eq!(d.labels().iter().map(|l| d.text(l.text)).collect::<Vec<_>>(), [&b"f"[..], b"g"]);
    with_preset(r"dflt/.style={draw=#1},dflt/.default=red", r"A \arrow[r,dflt] & B").unwrap();
    assert_eq!(with_preset(r"x/.style={x=#1#1}", r"A \arrow[r,x=a] & B").err(), Some("key lists nested too deeply"));
    assert_eq!(with_preset(r"/tikz/.cd,s/.style={shift left},/tikz/commutative diagrams/.cd", r"A \arrow[r,s] & B").err(), Some("a TikZ key under a name of tikz-cd's"));
    with_preset(r"/tikz/.cd,s/.style={dashed},/tikz/commutative diagrams/.cd", r"A \arrow[r,s] & B").unwrap();
    for bad in ["every node", "every path", "every matrix", "column 2", "row 1"] {
        assert_eq!(with_preset(&format!("/tikz/.cd,{bad}/.style={{red}},/tikz/commutative diagrams/.cd"), "A").err(), Some("a style TikZ runs by itself"));
    }
    assert_eq!(with_preset(r"/pgf/.cd,x=1", "A").err(), Some("key under /pgf"));
    assert_eq!(with_preset(r"s/.style={inner sep=1pt}", r"|[s]| A").err(), Some("unknown cell key"));
    with_preset(r"/tikz/.cd,s/.style={inner sep=1pt},/tikz/commutative diagrams/.cd", r"|[s]| A").unwrap();
    with_preset(r"t/.code={\pgfsetarrowsstart{tikzcd to}}", r"A \arrow[r,t] & B").unwrap();
    assert_eq!(with_preset(r"c/.code={\relax}", r"A \arrow[r,c] & B").err(), Some("key defined by code"));
    assert_eq!(with_preset(r"hook/.code={\relax}", "A").err(), Some("tikz-cd's own styles are modified"));
    with_preset(r"row sep/roomy/.initial=3cm,row sep/roomy=4cm", r"[row sep=roomy] A \\ B").unwrap();
    assert_eq!(with_preset(r"tikzcd left hook/.tip={Bar}", r"A \arrow[r,hook] & B").err(), Some("a tip redefined by the document"));
    assert_eq!(with_preset("", r"[>=Latex] A \arrow[r,->] & B").err(), Some("an arrow tip set by >"));
    with_preset("arrow style=tikz", r"[>=stealth] A \arrow[r] & B").unwrap();
    assert_eq!(with_preset("arrow style=tikz,arrow style=Latin Modern", "A").err(), Some("a second arrow style"));

    assert_eq!(accepted(r"A \arrow[d] \\ B").last_next_cell(), NextCell::None);
    assert_eq!(accepted(r"A \arrow[r] & B").last_next_cell(), NextCell::Plain);
    let d = accepted(r"A \arrow[r] &[2cm] B \\ C &[ {1cm} ] D");
    assert_eq!(d.next_cell_options().len(), 2);
    assert!(matches!(d.last_next_cell(), NextCell::Options(s) if d.text(s) == b" {1cm} "));
    assert!(refused(r"A & \begin{pmatrix} a & [b] \end{pmatrix}").contains("takes for options"));

    let starts = |src: &str| { let d = accepted(src); d.cells().iter().map(|c| c.node_start().map(|s| String::from_utf8_lossy(d.text(s)).into_owned())).collect::<Vec<_>>() };
    let at = |s: &str| Some(s.to_string());
    assert_eq!(starts("|[font=\\small]|\nA \\arrow[r] & \\arrow[l]\nB & C \\ar[l]"), [at("|"), at("\\arrow"), None]);
    assert_eq!(starts("\\dar[\"f\"] \\\\ |[red]| \\uar \\\\ \\arrow[u] A"), [at("\\dar"), at("|"), at("\\arrow")]);
    assert_eq!(starts("[nodes in empty cells] & \\lar \\\\ \\\\ A &"), [at("&"), at("\\lar"), at("\\\\"), None, None]);
}

struct Keys;
impl UserKeys for Keys {
    fn user_key(&self, name: &[u8], out: &mut Vec<u8>) -> UserKey {
        let (place, text): (_, &[u8]) = match name {
            b"mono" => (UserKey::Cd, b"\\pgfkeysalso {hook,#1}\\pgfkeysalso {\"f\"}"),
            b"tsty" => (UserKey::Tikz, b"\\pgfkeysalso {dashed}"),
            b"code" => (UserKey::Cd, b"\\pgfsetlinewidth {1pt}"),
            b"thin" => (UserKey::Tikz, b"\\pgfkeysalso {line width=#1}"),
            b"dflt" => (UserKey::Cd, b"\\pgfkeysalso {line width=#1}"),
            b"curve" => (UserKey::Tikz, b"\\pgfkeysalso {settings={#1},to path={(\\tikztostart )..controls ($(\\tikztostart )!\\pv {pos}!(\\tikztotarget )!\\pv {height}!270:(\\tikztotarget )$)and ($(\\tikztostart )!1-\\pv {pos}!(\\tikztotarget )!\\pv {height}!270:(\\tikztotarget )$)..(\\tikztotarget )\\tikztonodes }}"),
            b"settings" => (UserKey::Tikz, b"\\tikzset {quiver/.cd,#1}\\def \\pv ##1{\\pgfkeysvalueof {/tikz/quiver/##1}}"),
            _ => return UserKey::Standard,
        };
        out.extend_from_slice(text);
        place
    }
    fn default_value(&self, name: &[u8], out: &mut Vec<u8>) -> bool { if name == b"dflt" { out.extend_from_slice(b"2pt"); true } else { false } }
    fn color(&self, name: &[u8]) -> Option<Color> { (name == b"mine").then_some(Color::Rgb(0.25, 0.5, 0.75)) }
    fn color_pgf_cannot_set(&self, name: &[u8]) -> bool { name == b"hue" }
}

struct White(Option<Color>);
const INK: Color = Color::Rgb(0.25, 0.5, 0.75);
impl UserKeys for White {
    fn user_key(&self, _: &[u8], _: &mut Vec<u8>) -> UserKey { UserKey::Standard }
    fn color(&self, name: &[u8]) -> Option<Color> { match name { b"white" => self.0, b"ink" => Some(INK), _ => None } }
    fn base_colors(&self) -> bool { false }
}

fn bg_drawn(keys: &dyn UserKeys, src: &str) -> Result<Vec<(&'static str, Color)>, &'static str> {
    let mut d = Diagram::new();
    d.parse_with(b"", src.as_bytes(), F, &StandardLatex, keys).map_err(|u| u.reason)?;
    lay_out(&mut d);
    Ok(d.draw_list().items.iter().filter_map(|i| match *i {
        Item::LabelFill { color, .. } => Some(("fill", color)),
        Item::Stroke { role: Role::Halo, color: Some(c), .. } => Some(("halo", c)),
        Item::Stroke { role: Role::Inner, color: Some(c), .. } => Some(("inner", c)),
        _ => None,
    }).collect())
}

#[test]
fn user_keys_quiver_and_background_colors() {
    let mut d = Diagram::new();
    let parse = |d: &mut Diagram, env: &str| d.parse_with(b"", env.as_bytes(), F, &StandardLatex, &Keys).map_err(|u: Unsupported| u.reason);
    parse(&mut d, r"A \arrow[r,mono=thick] & B").unwrap();
    assert_eq!(d.text(d.labels()[0].text), b"f");
    parse(&mut d, r"A \arrow[r,tsty] \arrow[d,tsty] & B \\ C").unwrap();
    assert_eq!(parse(&mut d, r"A \arrow[r,code] & B"), Err("key defined by code"));
    assert_eq!(parse(&mut d, r"A \arrow[r,thin] & B"), Err("style with a parameter and no value"));
    for ok in [r"A \arrow[r,thin=2pt] & B", r"A \arrow[r,dflt] & B", r"A \arrow[r,curve={height=-12pt}] & B", r#"A \arrow[r,mine,"f"{mine},draw=mine] & |[mine]| B"#] {
        parse(&mut d, ok).unwrap();
    }
    assert_eq!(parse(&mut d, r"A \arrow[r,draw=other] & B"), Err("colour not known without xcolor"));
    for env in [r#"A \arrow[r,"f"{fill=hue}] & B"#, r"A \arrow[r,hue] & B", r#"A \arrow[r,"f"{hue}] & B"#, r"|[hue]| A"] {
        assert_eq!(parse(&mut d, env), Err("colour in a model PGF has no operators for"));
    }

    let quiver = concat!(
        r"/tikz/.cd,curve/.style={settings={#1},to path={(\tikztostart)",
        " .. controls ($(\\tikztostart)!\\pv{pos}!(\\tikztotarget)!\\pv{height}!270:(\\tikztotarget)$)",
        " and ($(\\tikztostart)!1-\\pv{pos}!(\\tikztotarget)!\\pv{height}!270:(\\tikztotarget)$) .. (\\tikztotarget)\\tikztonodes}},",
        "settings/.code={\\tikzset{quiver/.cd,#1} \\def\\pv##1{\\pgfkeysvalueof{/tikz/quiver/##1}}},",
        "quiver/.cd,pos/.initial=0.35,height/.initial=0,/tikz/commutative diagrams/.cd"
    );
    with_preset(quiver, r"A \arrow[r,curve={height=-12pt}] & B").unwrap();
    assert_eq!(with_preset(&format!("{quiver},/tikz/quiver/.cd,pos=0.5"), "A").err(), Some("a default of quiver changed"));
    assert_eq!(with_preset(quiver, r"A \arrow[r,curve={width=2pt}] & B").err(), Some("curve key other than height and pos"));

    let cmyk = Color::Cmyk(0.0, 0.0, 0.0, 0.0);
    let (keys, none, why) = (White(Some(cmyk)), White(None), Err("colour computed from what the document has changed"));
    assert_eq!(bg_drawn(&keys, r#"A \arrow[r,"f" description] & B"#), Ok(vec![("fill", cmyk)]));
    assert_eq!(bg_drawn(&keys, r"A \arrow[r,crossing over] & B"), Ok(vec![("halo", cmyk)]));
    assert_eq!(bg_drawn(&keys, r"A \arrow[r,Rightarrow] & B"), Ok(vec![("inner", cmyk)]));
    assert_eq!(bg_drawn(&commute::NoUserKeys, r#"A \arrow[r,"f" description] & B"#), Ok(vec![("fill", Color::WHITE)]));
    assert_eq!(bg_drawn(&none, r#"A \arrow[r,"f"] & B"#), Ok(vec![]));
    assert_eq!(bg_drawn(&none, r#"A \arrow[r,"f" description] & B"#), why);
    assert_eq!(bg_drawn(&none, r"A \arrow[r,double=ink] & B"), Ok(vec![("inner", INK)]));
    assert_eq!(bg_drawn(&none, r#"[background color=ink] A \arrow[r,"f" description,crossing over] & B"#), Ok(vec![("halo", INK), ("fill", INK)]));
    assert_eq!(bg_drawn(&keys, r"[background color=ink] A \arrow[r,double] & B"), Ok(vec![("inner", cmyk)]));
    assert_eq!(bg_drawn(&keys, r"[background color=ink] A \arrow[r,Rightarrow,double] & B"), Ok(vec![("inner", INK)]));
    assert_eq!(bg_drawn(&keys, r"[background color=ink] A \arrow[r,Rightarrow,double=white] & B"), Ok(vec![("inner", cmyk)]));
    assert_eq!(bg_drawn(&none, r"[background color=ink] A \arrow[r,double] & B"), why);
    assert_eq!(bg_drawn(&none, r"[background color=ink] A \arrow[r,Leftrightarrow] & B"), Ok(vec![("inner", INK)]));
}
