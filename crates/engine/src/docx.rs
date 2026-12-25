//! Écrit le fichier Word (.docx, ISO/IEC 29500) d'un document lu par `word`.
//!
//! Le texte coule comme dans un document écrit à la main : pas de zones de texte posées une à une. Pour
//! que chaque page garde sa place, l'écriture suit la position où Word en sera (« curseur ») et n'ajoute
//! avant chaque paragraphe que l'espace qui manque. L'interligne simple de Word vaut la hauteur de la
//! police ; mesuré dans Word 16, un interligne plus serré remonte la ligne de base de 80 % de la
//! différence, et un interligne exact la pose à 80 % de sa hauteur.

use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;
use std::io::Write as _;

use anyhow::Result;
use sha2::{Digest, Sha256};

use crate::detect::R;
use crate::embed::Face;
use crate::paragraph::Align;
use crate::word::{Band, Border, Cell, Export, Item, Marker, Page, Para, Picture, Run, Stop, Stroke, Style, Table, Target};

const NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture""#;
pub(crate) const HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
pub(crate) const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
/// Place laissée en bas de page : une police un peu plus haute n'y fait pas naître une page de plus.
const SLACK: f32 = 30.0;

/// Vingtièmes de point.
fn tw(v: f32) -> i32 {
    (v * 20.0).round() as i32
}

/// Unités des dessins (914 400 par pouce).
pub(crate) fn emu(v: f32) -> i64 {
    (f64::from(v) * 12700.0).round() as i64
}

pub(crate) fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            // Caractères interdits en XML.
            c if (c as u32) < 0x20 || c == '\u{fffe}' || c == '\u{ffff}' => {}
            c => out.push(c),
        }
    }
    out
}

/// Empreinte d'une image : deux fois la même n'est écrite qu'une fois.
pub(crate) fn hashed(b: &[u8]) -> String {
    Sha256::digest(b).iter().take(10).map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn hex(c: [u8; 3]) -> String {
    format!("{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

/* ---------------------------------------------------------------- archive */

/// Archive ZIP minimale (sans dates, pour que deux exports identiques le soient octet par octet).
pub(crate) fn zipped(files: &[(String, Vec<u8>)]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut index = Vec::new();
    for (name, data) in files {
        let packed = !name.ends_with(".jpeg") && !name.ends_with(".png");
        let body = if packed {
            let mut e = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
            e.write_all(data)?;
            e.finish()?
        } else {
            data.clone()
        };
        let mut crc = flate2::Crc::new();
        crc.update(data);
        let mut head = Vec::new();
        head.extend(20u16.to_le_bytes());
        head.extend(0x0800u16.to_le_bytes());
        head.extend((if packed { 8u16 } else { 0 }).to_le_bytes());
        head.extend(0u16.to_le_bytes());
        head.extend(0x21u16.to_le_bytes());
        head.extend(crc.sum().to_le_bytes());
        head.extend(u32::try_from(body.len())?.to_le_bytes());
        head.extend(u32::try_from(data.len())?.to_le_bytes());
        head.extend(u16::try_from(name.len())?.to_le_bytes());
        head.extend(0u16.to_le_bytes());
        let at = u32::try_from(out.len())?;
        out.extend(b"PK\x03\x04");
        out.extend(&head);
        out.extend(name.as_bytes());
        out.extend(&body);
        index.extend(b"PK\x01\x02");
        index.extend(20u16.to_le_bytes());
        index.extend(&head);
        index.extend([0u8; 10]);
        index.extend(at.to_le_bytes());
        index.extend(name.as_bytes());
    }
    let at = u32::try_from(out.len())?;
    let n = u16::try_from(files.len())?;
    out.extend(&index);
    out.extend(b"PK\x05\x06");
    out.extend([0u8; 4]);
    out.extend(n.to_le_bytes());
    out.extend(n.to_le_bytes());
    out.extend(u32::try_from(index.len())?.to_le_bytes());
    out.extend(at.to_le_bytes());
    out.extend([0u8; 2]);
    Ok(out)
}

/* ---------------------------------------------------------------- parties du document */

/// Relations d'une partie (corps, en-tête, pied de page).
#[derive(Default, Clone)]
pub(crate) struct Links {
    pub out: Vec<(String, String, bool)>,
}

impl Links {
    pub fn id(&mut self, kind: &str, target: &str, external: bool) -> String {
        let row = (format!("{REL}/{kind}"), target.to_string(), external);
        let i = self.out.iter().position(|r| *r == row).unwrap_or_else(|| {
            self.out.push(row);
            self.out.len() - 1
        });
        format!("rId{}", i + 1)
    }

    pub fn xml(&self) -> String {
        let mut s = format!("{HEAD}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">");
        for (i, (kind, target, external)) in self.out.iter().enumerate() {
            let mode = if *external { " TargetMode=\"External\"" } else { "" };
            let _ = write!(s, "<Relationship Id=\"rId{}\" Type=\"{kind}\" Target=\"{}\"{mode}/>", i + 1, escape(target));
        }
        s + "</Relationships>"
    }
}

enum Piece {
    Para { props: String, before: f32, after: f32, line: String, body: String },
    Table(String),
}

/// Numérotation d'une liste.
struct List {
    /// Forme du numéro (« bullet », « decimal »…), texte, premier numéro.
    form: &'static str,
    text: String,
    start: u32,
    left: f32,
    hang: f32,
    face: usize,
}

/// Style de base d'un paragraphe : ce qui n'a pas à être redit pour chaque morceau.
#[derive(Clone, PartialEq)]
struct Base {
    face: usize,
    size: f32,
    color: [u8; 3],
}

struct Writer<'a> {
    faces: &'a [Face],
    normal: Base,
    titles: Vec<Option<Base>>,
    lists: Vec<List>,
    media: Vec<(String, Vec<u8>)>,
    /// Pages visées par un lien.
    aimed: BTreeSet<i32>,
    links: Links,
    next_id: u32,
    pieces: Vec<Piece>,
    pending: Vec<Picture>,
    mark: Option<i32>,
    /// Numéro de page à écrire comme un champ, dans un en-tête : valeur attendue.
    number: Option<String>,
}

/// Ce qu'un paragraphe du corps est, en plus de son texte.
#[derive(Clone, Copy, Default)]
struct Role {
    title: u8,
    list: Option<usize>,
}

/// Repère d'une colonne : bords, et position où Word en est.
struct Pen {
    left: f32,
    right: f32,
    y: f32,
}

fn heights(faces: &[Face], runs: &[Run]) -> (f32, f32, bool) {
    let mut out = (0f32, 0f32);
    let mut low = f32::MAX;
    for r in runs.iter().filter(|r| r.style.raise == 0 || runs.len() == 1) {
        let f = &faces[r.style.face];
        let h = f.height * r.style.size;
        out = (out.0.max(f.above * r.style.size), out.1.max(h));
        low = low.min(h);
    }
    if out.1 == 0.0 {
        let size = runs.first().map_or(11.0, |r| r.style.size);
        return (size * 0.93, size * 1.15, true);
    }
    (out.0, out.1, low > out.1 * 0.97)
}

pub(crate) fn plain(runs: &[Run]) -> String {
    runs.iter().map(|r| r.text.as_str()).collect()
}

impl Writer<'_> {
    fn id(&mut self) -> u32 {
        self.next_id += 1;
        self.next_id
    }

    fn rpr(&self, s: &Style, base: &Base, rtl: bool) -> String {
        let (f, b) = (&self.faces[s.face], &self.faces[base.face]);
        let mut x = String::new();
        if f.family != b.family {
            let n = escape(&f.family);
            let _ = write!(x, "<w:rFonts w:ascii=\"{n}\" w:hAnsi=\"{n}\" w:eastAsia=\"{n}\" w:cs=\"{n}\"/>");
        }
        for (on, was, tag) in [(f.bold, b.bold, "b"), (f.italic, b.italic, "i")] {
            if on != was {
                let v = if on { "" } else { " w:val=\"0\"" };
                let _ = write!(x, "<w:{tag}{v}/><w:{tag}Cs{v}/>");
            }
        }
        if f.caps != b.caps {
            x += if f.caps { "<w:caps/>" } else { "<w:caps w:val=\"0\"/>" };
        }
        if s.strike {
            x += "<w:strike/>";
        }
        if s.color != base.color {
            let _ = write!(x, "<w:color w:val=\"{}\"/>", hex(s.color));
        }
        if tw(s.spacing) != 0 {
            let _ = write!(x, "<w:spacing w:val=\"{}\"/>", tw(s.spacing));
        }
        if f.scale != 1.0 {
            let _ = write!(x, "<w:w w:val=\"{}\"/>", (f.scale * 100.0).round() as i32);
        }
        let half = |v: f32| (v * 2.0).round().max(2.0) as i32;
        if half(s.size) != half(base.size) {
            let _ = write!(x, "<w:sz w:val=\"{0}\"/><w:szCs w:val=\"{0}\"/>", half(s.size));
        }
        if s.underline {
            x += "<w:u w:val=\"single\"/>";
        }
        match s.raise {
            1 => x += "<w:vertAlign w:val=\"superscript\"/>",
            -1 => x += "<w:vertAlign w:val=\"subscript\"/>",
            _ => {}
        }
        if rtl {
            x += "<w:rtl/>";
        }
        if x.is_empty() { x } else { format!("<w:rPr>{x}</w:rPr>") }
    }

    fn text(&self, s: &str) -> String {
        let mut out = String::new();
        for (i, part) in s.split('\t').enumerate() {
            if i > 0 {
                out += "<w:tab/>";
            }
            if !part.is_empty() {
                let keep = if part.starts_with(' ') || part.ends_with(' ') || part.contains("  ") { " xml:space=\"preserve\"" } else { "" };
                let _ = write!(out, "<w:t{keep}>{}</w:t>", escape(part));
            }
        }
        out
    }

    fn runs(&mut self, runs: &[Run], base: &Base, rtl: bool) -> String {
        let mut out = String::new();
        let mut i = 0;
        while i < runs.len() {
            let link = runs[i].style.link.clone();
            let end = (i..runs.len()).find(|k| runs[*k].style.link != link).unwrap_or(runs.len());
            let mut inner = String::new();
            for r in &runs[i..end] {
                let props = self.rpr(&r.style, base, rtl);
                // Numéro de page d'un en-tête : un champ.
                if let Some(n) = self.number.clone().filter(|n| r.text.contains(n.as_str())) {
                    let (a, b) = r.text.split_once(n.as_str()).unwrap();
                    for (t, field) in [(a, false), (n.as_str(), true), (b, false)] {
                        if t.is_empty() {
                            continue;
                        }
                        let body = self.text(t);
                        if field {
                            let _ = write!(inner, "<w:r>{props}<w:fldChar w:fldCharType=\"begin\"/></w:r><w:r>{props}<w:instrText xml:space=\"preserve\"> PAGE </w:instrText></w:r><w:r>{props}<w:fldChar w:fldCharType=\"separate\"/></w:r><w:r>{props}{body}</w:r><w:r>{props}<w:fldChar w:fldCharType=\"end\"/></w:r>");
                        } else {
                            let _ = write!(inner, "<w:r>{props}{body}</w:r>");
                        }
                    }
                    self.number = None;
                    continue;
                }
                let _ = write!(inner, "<w:r>{props}{}</w:r>", self.text(&r.text));
            }
            match link {
                Some(Target::Uri(u)) => {
                    let id = self.links.id("hyperlink", &u, true);
                    let _ = write!(out, "<w:hyperlink r:id=\"{id}\">{inner}</w:hyperlink>");
                }
                Some(Target::Page(p)) if self.aimed.contains(&p) => {
                    let _ = write!(out, "<w:hyperlink w:anchor=\"page_{}\">{inner}</w:hyperlink>", p + 1);
                }
                _ => out += &inner,
            }
            i = end;
        }
        out
    }

    fn picture(&mut self, p: &Picture, inline: bool, order: usize) -> String {
        let ext = if p.jpeg { "jpeg" } else { "png" };
        let sum = hashed(&p.bytes);
        let name = format!("media/{sum}.{ext}");
        if !self.media.iter().any(|m| m.0 == name) {
            self.media.push((name.clone(), p.bytes.clone()));
        }
        let rel = self.links.id("image", &name, false);
        let id = self.id();
        let (w, h) = (emu(p.rect.w()).max(1), emu(p.rect.h()).max(1));
        let alt = escape(&p.alt);
        let graphic = format!(
            "<a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:pic><pic:nvPicPr><pic:cNvPr id=\"{id}\" name=\"Image {id}\"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed=\"{rel}\"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{w}\" cy=\"{h}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic>"
        );
        let what = format!("<wp:docPr id=\"{id}\" name=\"Image {id}\" descr=\"{alt}\"/><wp:cNvGraphicFramePr/>{graphic}");
        if inline {
            return format!("<w:r><w:drawing><wp:inline distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\"><wp:extent cx=\"{w}\" cy=\"{h}\"/>{what}</wp:inline></w:drawing></w:r>");
        }
        let behind = u8::from(p.behind);
        let (x, y) = (emu(p.rect.x0), emu(p.rect.y0));
        format!(
            "<w:r><w:drawing><wp:anchor distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\" simplePos=\"0\" relativeHeight=\"{}\" behindDoc=\"{behind}\" locked=\"0\" layoutInCell=\"1\" allowOverlap=\"1\"><wp:simplePos x=\"0\" y=\"0\"/><wp:positionH relativeFrom=\"page\"><wp:posOffset>{x}</wp:posOffset></wp:positionH><wp:positionV relativeFrom=\"page\"><wp:posOffset>{y}</wp:posOffset></wp:positionV><wp:extent cx=\"{w}\" cy=\"{h}\"/><wp:effectExtent l=\"0\" t=\"0\" r=\"0\" b=\"0\"/><wp:wrapNone/>{what}</wp:anchor></w:drawing></w:r>",
            // Word attend de grands nombres ; plus petits, il range à l'envers ce qui est derrière le texte.
            251_658_240 + order * 1024
        )
    }

    /// Images posées et signets en attente : ils s'accrochent au paragraphe qui vient.
    fn hooked(&mut self) -> String {
        let mut out = String::new();
        if let Some(p) = self.mark.take().filter(|p| self.aimed.contains(p)) {
            let id = self.id();
            let _ = write!(out, "<w:bookmarkStart w:id=\"{id}\" w:name=\"page_{}\"/><w:bookmarkEnd w:id=\"{id}\"/>", p + 1);
        }
        for (i, p) in std::mem::take(&mut self.pending).iter().enumerate() {
            out += &self.picture(p, false, i);
        }
        out
    }

    /// Paragraphe vide de la hauteur voulue.
    fn blank(&mut self, height: f32) {
        let body = self.hooked();
        self.pieces.push(Piece::Para { props: String::new(), before: 0.0, after: 0.0, line: format!("w:line=\"{}\" w:lineRule=\"exact\"", tw(height).max(20)), body });
    }

    /// `room` : écart avec la ligne de base du voisin le plus proche, au-dessus ou au-dessous.
    fn para(&mut self, p: &Para, role: Role, pen: &mut Pen, room: f32) {
        let base = match role.title {
            0 => self.normal.clone(),
            t => self.titles[t as usize - 1].clone().unwrap_or(self.normal.clone()),
        };
        let mut runs = p.runs.clone();
        let mut start = p.left + p.indent;
        let mut hang = p.indent;
        if let Some(Marker { runs: m, x }) = &p.marker {
            (start, hang) = (p.left, x - p.left);
            if role.list.is_none() {
                let mut all = m.clone();
                let mut tab = p.runs[0].clone();
                (tab.text, tab.style.underline, tab.style.link) = ("\t".into(), false, None);
                all.push(tab);
                all.append(&mut runs);
                runs = all;
            }
        }
        let _ = start;
        let (above, height, even) = heights(self.faces, &p.runs);
        let pitch = if p.lines > 1 { p.pitch } else { height.min(room.max(height * 0.55)) };
        let (line, off) = if p.lines > 1 && !even {
            (format!("w:line=\"{}\" w:lineRule=\"exact\"", tw(pitch)), pitch * 0.8)
        } else {
            let off = if pitch >= height { above } else { above - (height - pitch) * 0.8 };
            (format!("w:line=\"{}\" w:lineRule=\"auto\"", (240.0 * pitch / height).round() as i32), off)
        };
        let before = (p.base - off - pen.y).max(0.0);
        pen.y += before + pitch * p.lines as f32;
        let mut x = String::new();
        if role.title > 0 {
            let _ = write!(x, "<w:pStyle w:val=\"Heading{}\"/>", role.title);
        }
        if let Some(l) = role.list {
            let _ = write!(x, "<w:numPr><w:ilvl w:val=\"0\"/><w:numId w:val=\"{}\"/></w:numPr>", l + 1);
        }
        if let Some((y, width, color)) = p.rule {
            let text = p.base + p.pitch * (p.lines - 1) as f32 + (pitch - off);
            let gap = (y - text).clamp(0.0, 31.0);
            let _ = write!(x, "<w:pBdr><w:bottom w:val=\"single\" w:sz=\"{}\" w:space=\"{}\" w:color=\"{}\"/></w:pBdr>", (width * 8.0).round().clamp(2.0, 96.0) as i32, gap.round() as i32, hex(color));
            pen.y += gap + width;
        }
        if !p.tabs.is_empty() {
            x += "<w:tabs>";
            for (at, stop) in &p.tabs {
                let kind = if *stop == Stop::Left { "left" } else { "right" };
                let dots = if *stop == Stop::Dots { " w:leader=\"dot\"" } else { "" };
                let _ = write!(x, "<w:tab w:val=\"{kind}\"{dots} w:pos=\"{}\"/>", tw(at - pen.left));
            }
            x += "</w:tabs>";
        }
        if p.rtl {
            x += "<w:bidi/>";
        }
        // Un rien de plus à droite : l'arrondi des largeurs ne doit pas couper une ligne pleine.
        let slack = if p.align == Align::Justify { 0.4 } else if p.lines > 1 { 0.0 } else { 1.6 };
        let (mut a, mut b) = (p.left - pen.left, pen.right - p.right - slack);
        if (p.lines == 1 && p.align == Align::Left && p.rule.is_none()) || b.abs() < 2.0 {
            b = b.min(0.0);
        }
        if a.abs() < 0.75 {
            a = 0.0;
        }
        // Ligne seule : elle peut déborder un peu si la police de remplacement est plus large.
        if p.lines == 1 && p.tabs.is_empty() && p.rule.is_none() {
            let width = p.ink.x1 - if p.marker.is_some() { p.left } else { p.ink.x0 };
            let spare = width * 0.12 + 2.0;
            let short = width + spare - (pen.right - b - pen.left - a);
            if short > 0.0 {
                match p.align {
                    Align::Right => a -= short,
                    Align::Center => (a, b) = (a - short / 2.0, b - short / 2.0),
                    _ => b -= short,
                }
            }
        }
        if p.rtl {
            std::mem::swap(&mut a, &mut b);
        }
        let mut props = x;
        let mut ind = String::new();
        let (l, r, f) = (tw(a), tw(b), tw(hang));
        if l != 0 || role.list.is_some() {
            let _ = write!(ind, " w:left=\"{l}\"");
        }
        if r != 0 {
            let _ = write!(ind, " w:right=\"{r}\"");
        }
        if f > 0 {
            let _ = write!(ind, " w:firstLine=\"{f}\"");
        } else if f < 0 {
            let _ = write!(ind, " w:hanging=\"{}\"", -f);
        }
        let mut tail = String::new();
        if !ind.is_empty() {
            let _ = write!(tail, "<w:ind{ind}/>");
        }
        match (p.align, p.rtl) {
            (Align::Center, _) => tail += "<w:jc w:val=\"center\"/>",
            (Align::Justify, _) => tail += "<w:jc w:val=\"both\"/>",
            (Align::Right, false) | (Align::Left, true) => tail += "<w:jc w:val=\"right\"/>",
            _ => {}
        }
        // La marque de fin garde la taille du texte : elle compte dans la hauteur de la ligne.
        let mark = self.rpr(&Style { underline: false, strike: false, raise: 0, spacing: 0.0, link: None, ..p.runs[p.runs.len() - 1].style.clone() }, &base, false);
        tail += &mark;
        props += "\u{1}";
        props += &tail;
        let mut body = self.hooked();
        body += &self.runs(&runs, &base, p.rtl);
        self.pieces.push(Piece::Para { props, before, after: 0.0, line, body });
    }

    fn inline(&mut self, p: &Picture, pen: &mut Pen) {
        let before = (p.rect.y0 - pen.y).max(0.0);
        let (l, r) = (p.rect.x0 - pen.left, pen.right - p.rect.x1);
        let props = if (l - r).abs() < 3.0 && l > 3.0 { "\u{1}<w:jc w:val=\"center\"/>".to_string() } else if tw(l) != 0 { format!("\u{1}<w:ind w:left=\"{}\"/>", tw(l)) } else { "\u{1}".into() };
        let mut body = self.hooked();
        body += &self.picture(p, true, 0);
        self.pieces.push(Piece::Para { props: props + "<w:rPr><w:sz w:val=\"2\"/><w:szCs w:val=\"2\"/></w:rPr>", before, after: 0.0, line: "w:line=\"240\" w:lineRule=\"auto\"".into(), body });
        pen.y += before + p.rect.h();
    }

    /// Avance jusqu'à `y` avant un tableau, qui n'a pas d'espace avant à lui.
    fn descend(&mut self, y: f32, pen: &mut Pen) {
        let gap = y - pen.y;
        let after_table = matches!(self.pieces.last(), Some(Piece::Table(_)));
        if gap < 1.0 && !after_table && self.pending.is_empty() && self.mark.is_none() {
            return;
        }
        match self.pieces.last_mut() {
            Some(Piece::Para { after, .. }) if self.pending.is_empty() && self.mark.is_none() => *after += gap.max(0.0),
            _ => {
                let h = gap.max(1.0);
                self.blank(h);
                pen.y += h;
                return;
            }
        }
        pen.y += gap.max(0.0);
    }

    fn items(&mut self, items: &[Item], roles: &Roles, pen: &mut Pen) {
        let base = |i: &Item, last: bool| if let Item::Para(p) = i { Some(p.base + if last { p.pitch * (p.lines - 1) as f32 } else { 0.0 }) } else { None };
        for (k, i) in items.iter().enumerate() {
            match i {
                Item::Para(p) => {
                    let up = k.checked_sub(1).and_then(|k| base(&items[k], true)).map(|b| p.base - b);
                    let down = items.get(k + 1).and_then(|i| base(i, false)).map(|b| b - p.base - p.pitch * (p.lines - 1) as f32);
                    let room = [up, down].into_iter().flatten().filter(|d| *d > 1.0).fold(f32::MAX, f32::min);
                    self.para(p, roles.of(p), pen, room);
                }
                Item::Picture(p) => self.inline(p, pen),
                Item::Table(t) => {
                    self.descend(t.ys[0], pen);
                    let x = self.table(t, roles, pen);
                    self.pieces.push(Piece::Table(x));
                    pen.y = pen.y.max(t.ys[0]) + t.ys[t.ys.len() - 1] - t.ys[0];
                }
            }
        }
    }

    fn table(&mut self, t: &Table, roles: &Roles, pen: &Pen) -> String {
        let (nx, ny) = (t.xs.len() - 1, t.ys.len() - 1);
        // Marges des cases : le plus petit retrait de leurs textes.
        let near = |f: &dyn Fn(&Cell, &Para) -> f32| {
            t.cells.iter().flat_map(|c| c.items.iter().map(move |i| (c, i))).filter_map(|(c, i)| if let Item::Para(p) = i { Some(f(c, p)) } else { None }).fold(f32::MAX, f32::min)
        };
        let clear = |v: f32| if v == f32::MAX { 0.0 } else { v.clamp(0.0, 7.0) };
        let ml = clear(near(&|c, p| p.marker.as_ref().map_or(p.left + p.indent.min(0.0), |m| m.x).min(p.ink.x0) - c.rect.x0));
        let mr = clear(near(&|c, p| c.rect.x1 - p.ink.x1)).min(ml.max(2.0));
        let mut s = format!(
            "<w:tbl><w:tblPr><w:tblW w:w=\"{}\" w:type=\"dxa\"/><w:tblInd w:w=\"{}\" w:type=\"dxa\"/><w:tblLayout w:type=\"fixed\"/><w:tblCellMar><w:left w:w=\"{}\" w:type=\"dxa\"/><w:right w:w=\"{}\" w:type=\"dxa\"/></w:tblCellMar></w:tblPr><w:tblGrid>",
            tw(t.xs[nx] - t.xs[0]),
            tw(t.xs[0] - pen.left),
            tw(ml),
            tw(mr)
        );
        for w in t.xs.windows(2) {
            let _ = write!(s, "<w:gridCol w:w=\"{}\"/>", tw(w[1] - w[0]));
        }
        s += "</w:tblGrid>";
        for y in 0..ny {
            // Word ajoute à la hauteur d'une rangée le trait qui la borde.
            let edge = t.cells.iter().filter(|c| c.row == y).filter_map(|c| c.borders[0]).chain(t.cells.iter().filter(|c| y > 0 && c.row + c.rows == y).filter_map(|c| c.borders[2])).map(|b| b.0 * if b.2 == Stroke::Double { 3.0 } else { 1.0 }).fold(0.0, f32::max);
            let h = (t.ys[y + 1] - t.ys[y] - edge).max(1.0);
            let _ = write!(s, "<w:tr><w:trPr><w:trHeight w:val=\"{}\"/></w:trPr>", tw(h).max(1));
            let mut x = 0;
            while x < nx {
                let Some(c) = t.cells.iter().find(|c| c.col <= x && x < c.col + c.cols && c.row <= y && y < c.row + c.rows) else {
                    let _ = write!(s, "<w:tc><w:tcPr><w:tcW w:w=\"{}\" w:type=\"dxa\"/></w:tcPr><w:p/></w:tc>", tw(t.xs[x + 1] - t.xs[x]));
                    x += 1;
                    continue;
                };
                let _ = write!(s, "<w:tc><w:tcPr><w:tcW w:w=\"{}\" w:type=\"dxa\"/>", tw(c.rect.w()));
                if c.cols > 1 {
                    let _ = write!(s, "<w:gridSpan w:val=\"{}\"/>", c.cols);
                }
                if c.rows > 1 {
                    s += if c.row == y { "<w:vMerge w:val=\"restart\"/>" } else { "<w:vMerge/>" };
                }
                if c.borders.iter().any(Border::is_some) {
                    s += "<w:tcBorders>";
                    for (side, b) in ["top", "left", "bottom", "right"].iter().zip(&c.borders) {
                        if let Some((w, color, stroke)) = b {
                            let kind = match stroke { Stroke::Plain => "single", Stroke::Dotted => "dotted", Stroke::Double => "double" };
                            let _ = write!(s, "<w:{side} w:val=\"{kind}\" w:sz=\"{}\" w:space=\"0\" w:color=\"{}\"/>", (w * 8.0).round().clamp(2.0, 96.0) as i32, hex(*color));
                        }
                    }
                    s += "</w:tcBorders>";
                }
                if let Some(f) = c.fill {
                    let _ = write!(s, "<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"{}\"/>", hex(f));
                }
                s += "</w:tcPr>";
                if c.row == y {
                    let outer = std::mem::take(&mut self.pieces);
                    let mut inner = Pen { left: c.rect.x0 + ml, right: c.rect.x1 - mr, y: c.rect.y0 };
                    self.items(&c.items, roles, &mut inner);
                    if !matches!(self.pieces.last(), Some(Piece::Para { .. })) {
                        self.blank(1.0);
                    }
                    let made = std::mem::replace(&mut self.pieces, outer);
                    s += &joined(&made);
                } else {
                    s += "<w:p><w:pPr><w:spacing w:line=\"20\" w:lineRule=\"exact\"/></w:pPr></w:p>";
                }
                s += "</w:tc>";
                x = c.col + c.cols;
            }
            s += "</w:tr>";
        }
        s + "</w:tbl>"
    }

    /// Ajoute au dernier paragraphe, ou à un nouveau après un tableau.
    fn append(&mut self, run: &str, section: Option<&str>) {
        if !matches!(self.pieces.last(), Some(Piece::Para { .. })) {
            self.blank(1.0);
        }
        if let Some(Piece::Para { props, body, .. }) = self.pieces.last_mut() {
            *body += run;
            if let Some(s) = section {
                if !props.contains('\u{1}') {
                    props.push('\u{1}');
                }
                *props += s;
            }
        }
    }
}

fn joined(pieces: &[Piece]) -> String {
    let mut s = String::new();
    for p in pieces {
        match p {
            Piece::Table(t) => s += t,
            Piece::Para { props, before, after, line, body } => {
                // Ordre imposé des propriétés : l'espacement vient avant les retraits.
                let mut space = String::new();
                if tw(*before) > 0 {
                    let _ = write!(space, " w:before=\"{}\"", tw(*before));
                }
                if tw(*after) > 0 {
                    let _ = write!(space, " w:after=\"{}\"", tw(*after));
                }
                if line != "w:line=\"240\" w:lineRule=\"auto\"" {
                    space = space + " " + line;
                }
                if !space.is_empty() {
                    space = format!("<w:spacing{space}/>");
                }
                let all = if props.contains('\u{1}') { props.replacen('\u{1}', &space, 1) } else { props.clone() + &space };
                s += "<w:p>";
                if !all.is_empty() {
                    let _ = write!(s, "<w:pPr>{all}</w:pPr>");
                }
                s += body;
                s += "</w:p>";
            }
        }
    }
    s
}

/* ---------------------------------------------------------------- titres et listes */

/// Rôle de chaque paragraphe, retrouvé par sa place.
#[derive(Default)]
struct Roles {
    map: HashMap<(u32, u32, u32), Role>,
}

fn spot(p: &Para) -> (u32, u32, u32) {
    (p.base.to_bits(), p.ink.x0.to_bits(), p.runs.as_ptr() as usize as u32)
}

impl Roles {
    fn of(&self, p: &Para) -> Role {
        self.map.get(&spot(p)).copied().unwrap_or_default()
    }
}

fn each<'a>(items: &'a [Item], cells: bool, f: &mut dyn FnMut(&'a Para, bool)) {
    for i in items {
        match i {
            Item::Para(p) => f(p, cells),
            Item::Table(t) => t.cells.iter().for_each(|c| each(&c.items, true, f)),
            Item::Picture(_) => {}
        }
    }
}

fn all_paras<'a>(pages: &'a [Page], f: &mut dyn FnMut(&'a Para, bool)) {
    for i in pages.iter().flat_map(|p| &p.bands).flat_map(|b| &b.cols) {
        each(&i.2, false, f);
    }
}

fn base_of(p: &Para) -> Base {
    let s = &p.runs.iter().max_by_key(|r| r.text.chars().count()).unwrap().style;
    Base { face: s.face, size: s.size, color: s.color }
}

/// Niveau de titre des paragraphes, par leur place.
type Levels = HashMap<(u32, u32, u32), u8>;

/// Style courant du document, et niveau des titres d'après leur taille ou les balises.
fn ranks(e: &Export) -> (Base, Vec<Option<Base>>, Levels) {
    let mut count: Vec<(Base, usize)> = Vec::new();
    all_paras(&e.pages, &mut |p, _| {
        for r in &p.runs {
            let b = Base { face: r.style.face, size: (r.style.size * 2.0).round() / 2.0, color: r.style.color };
            let n = r.text.chars().count();
            match count.iter_mut().find(|(c, _)| c.size == b.size && c.color == b.color && e.faces[c.face].family == e.faces[b.face].family && e.faces[c.face].bold == e.faces[b.face].bold && e.faces[c.face].italic == e.faces[b.face].italic) {
                Some(c) => c.1 += n,
                None => count.push((b, n)),
            }
        }
    });
    let total: usize = count.iter().map(|c| c.1).sum();
    let normal = count.iter().max_by_key(|c| c.1).map_or(Base { face: 0, size: 11.0, color: [0; 3] }, |c| c.0.clone());
    let mut found: Vec<((i32, bool), &Para)> = Vec::new();
    let mut titles: Vec<Option<Base>> = vec![None; 6];
    let mut map = HashMap::new();
    let tagged: HashMap<String, u8> = e.titles.iter().cloned().collect();
    all_paras(&e.pages, &mut |p, cell| {
        let text = plain(&p.runs);
        let base = base_of(p);
        if !tagged.is_empty() {
            let whole = p.marker.as_ref().map(|m| plain(&m.runs)).unwrap_or_default() + &text;
            if let Some(level) = tagged.get(&squeeze(&whole)).or_else(|| tagged.get(&squeeze(&text))) {
                map.insert(spot(p), (*level).clamp(1, 6));
                titles[usize::from((*level).clamp(1, 6)) - 1].get_or_insert(base);
            }
            return;
        }
        let n = text.chars().count();
        let bold = p.runs.iter().all(|r| e.faces[r.style.face].bold || r.text.trim().is_empty());
        let big = base.size > normal.size * 1.12;
        let strong = bold && !e.faces[normal.face].bold && base.size > normal.size * 0.97 && !text.trim_end().ends_with(['.', ',', ';']) && p.lines <= 2;
        if cell || p.lines > 3 || !(2..=160).contains(&n) || !p.tabs.is_empty() || !text.chars().any(char::is_alphabetic) || !(big || strong) {
            return;
        }
        found.push((((base.size * 2.0).round() as i32, bold), p));
    });
    // Une mise en forme trop fréquente n'est pas un titre.
    let mut keys: Vec<(i32, bool)> = found.iter().map(|f| f.0).collect();
    keys.sort_by(|a, b| b.cmp(a));
    keys.dedup();
    keys.retain(|k| found.iter().filter(|f| f.0 == *k).map(|f| plain(&f.1.runs).chars().count()).sum::<usize>() * 4 <= total);
    for (k, p) in found {
        if let Some(level) = keys.iter().position(|x| *x == k).filter(|l| *l < 4) {
            map.insert(spot(p), level as u8 + 1);
            titles[level].get_or_insert(base_of(p));
        }
    }
    (normal, titles, map)
}

pub(crate) fn squeeze(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

pub(crate) fn bullet_char(s: &str) -> Option<&'static str> {
    Some(match s.trim().chars().next()? {
        '•' | '·' | '●' | '\u{F0B7}' => "•",
        '▪' | '■' | '\u{F0A7}' | '\u{F06E}' => "▪",
        '◦' | '○' | '\u{F06F}' => "◦",
        '–' => "–",
        '—' => "—",
        '-' => "-",
        '*' => "*",
        '‣' | '➢' | '\u{F0D8}' => "‣",
        '✓' | '\u{F0FC}' => "✓",
        '\u{F000}'..='\u{F0FF}' => "•",
        _ => return None,
    })
}

/// « 3) » : avant, forme, valeur, après.
pub(crate) fn number(s: &str) -> Option<(String, &'static str, u32, String)> {
    let s = s.trim();
    let from = s.find(|c: char| c.is_ascii_alphanumeric())?;
    let end = s[from..].find(|c: char| !c.is_ascii_alphanumeric()).map_or(s.len(), |e| from + e);
    let (a, v, b) = (&s[..from], &s[from..end], &s[end..]);
    if let Ok(n) = v.parse::<u32>() {
        return (!v.starts_with('0') && n < 1000).then(|| (a.into(), "decimal", n, b.into()));
    }
    let c = v.chars().next().filter(|_| v.len() == 1)?;
    let form = if c.is_ascii_lowercase() { "lowerLetter" } else { "upperLetter" };
    Some((a.into(), form, u32::from(c.to_ascii_lowercase() as u8 - b'a') + 1, b.into()))
}

fn lists(pages: &[Page], map: &mut HashMap<(u32, u32, u32), Role>) -> Vec<List> {
    let mut out: Vec<List> = Vec::new();
    struct Open {
        form: &'static str,
        text: String,
        x: f32,
        last: u32,
        items: Vec<(u32, u32, u32)>,
        list: List,
    }
    let mut open: Vec<Open> = Vec::new();
    let mut done: Vec<Open> = Vec::new();
    all_paras(pages, &mut |p, _| {
        let Some(m) = &p.marker else { return };
        let text = plain(&m.runs);
        let (left, hang, face) = (p.left, p.left - m.x, m.runs[0].style.face);
        if let Some(b) = bullet_char(&text) {
            let same = |l: &List| l.form == "bullet" && l.text == b && (l.hang - hang).abs() < 1.0;
            let i = out.iter().position(same).unwrap_or_else(|| {
                out.push(List { form: "bullet", text: b.into(), start: 1, left, hang, face: p.runs[0].style.face });
                out.len() - 1
            });
            map.entry(spot(p)).or_default().list = Some(i);
            return;
        }
        let Some((a, form, n, b)) = number(&text) else { return };
        let shape = format!("{a}%1{b}");
        if let Some(o) = open.iter_mut().find(|o| o.form == form && o.text == shape && (o.x - m.x).abs() < 6.0 && o.last + 1 == n) {
            o.last = n;
            o.items.push(spot(p));
            return;
        }
        if n == 1 {
            // Une nouvelle liste ferme celle de même forme.
            if let Some(i) = open.iter().position(|o| o.form == form && o.text == shape && (o.x - m.x).abs() < 6.0) {
                done.push(open.remove(i));
            }
            open.push(Open { form, text: shape.clone(), x: m.x, last: 1, items: vec![spot(p)], list: List { form, text: shape, start: 1, left, hang, face } });
        }
    });
    done.append(&mut open);
    for o in done.into_iter().filter(|o| o.items.len() > 1) {
        out.push(o.list);
        for i in o.items {
            map.entry(i).or_default().list = Some(out.len() - 1);
        }
    }
    out
}

/* ---------------------------------------------------------------- en-têtes et pieds de page */

#[derive(Default, Clone)]
pub(crate) struct Edge {
    pub items: Vec<Item>,
    pub pictures: Vec<Picture>,
}

fn digits_apart(s: &str) -> (String, Vec<String>) {
    let (mut shape, mut nums) = (String::new(), Vec::new());
    let mut cur = String::new();
    for c in s.chars() {
        if c.is_ascii_digit() {
            cur.push(c);
            continue;
        }
        if !cur.is_empty() {
            nums.push(std::mem::take(&mut cur));
            shape.push('#');
        }
        shape.push(c);
    }
    if !cur.is_empty() {
        nums.push(cur);
        shape.push('#');
    }
    (shape, nums)
}

/// Sort des pages les textes et images répétés en haut et en bas. Rend, page par page, l'en-tête, le
/// pied, et le numéro de page qu'ils portent.
pub(crate) fn edges(pages: &mut [Page]) -> Vec<([Edge; 2], Option<String>)> {
    let n = pages.len();
    let mut out: Vec<([Edge; 2], Option<String>)> = vec![Default::default(); n];
    if n < 2 {
        return out;
    }
    let near = |h: f32, r: &R, foot: bool| if foot { r.y0 > h * 0.86 } else { r.y1 < h * 0.14 };
    let key = |i: &Item, p: &Page, foot: bool| -> Option<String> {
        if !near(p.height, &i.rect(), foot) {
            return None;
        }
        let r = i.rect();
        match i {
            Item::Para(x) => Some(format!("{foot}|{}|{}|{:.0}x{:.0}", digits_apart(&plain(&x.runs)).0, (x.base / 3.0).round(), p.width, p.height)),
            Item::Picture(x) => Some(format!("{foot}|{}|{}|{}", hashed(&x.bytes), (r.x0 / 3.0).round(), (r.y0 / 3.0).round())),
            Item::Table(_) => None,
        }
    };
    let placed_key = |x: &Picture, p: &Page| -> Option<(String, bool)> {
        let foot = near(p.height, &x.rect, true);
        (foot || near(p.height, &x.rect, false)).then(|| (format!("{}|{}|{}", hashed(&x.bytes), (x.rect.x0 / 3.0).round(), (x.rect.y0 / 3.0).round()), foot))
    };
    let mut seen: HashMap<String, usize> = HashMap::new();
    for p in pages.iter() {
        let mut mine: BTreeSet<String> = BTreeSet::new();
        for i in p.bands.iter().flat_map(|b| &b.cols).flat_map(|c| &c.2) {
            mine.extend([false, true].into_iter().filter_map(|f| key(i, p, f)));
        }
        mine.extend(p.placed.iter().filter_map(|x| placed_key(x, p).map(|k| k.0)));
        for k in mine {
            *seen.entry(k).or_default() += 1;
        }
    }
    let often = |k: &String| seen.get(k).is_some_and(|c| *c >= 3 || *c * 2 >= n && *c >= 2);
    let mut numbers: HashMap<String, Vec<(usize, Vec<String>)>> = HashMap::new();
    for (pi, p) in pages.iter_mut().enumerate() {
        let shape = p.clone();
        for foot in [false, true] {
            let Some(cols) = (if foot { p.bands.last_mut() } else { p.bands.first_mut() }).map(|b| &mut b.cols).filter(|c| c.len() == 1) else { continue };
            let items = &mut cols[0].2;
            let is = |i: &Item| key(i, &shape, foot).filter(|k| often(k));
            let count = if foot { items.iter().rev().take_while(|i| is(i).is_some()).count() } else { items.iter().take_while(|i| is(i).is_some()).count() };
            let taken: Vec<Item> = if foot { items.split_off(items.len() - count) } else { items.drain(..count).collect() };
            for i in &taken {
                if let (Item::Para(x), Some(k)) = (i, is(i)) {
                    let nums = digits_apart(&plain(&x.runs)).1;
                    if !nums.is_empty() {
                        numbers.entry(k).or_default().push((pi, nums));
                    }
                }
            }
            out[pi].0[usize::from(foot)].items = taken;
        }
        let all = std::mem::take(&mut p.placed);
        for x in all {
            match placed_key(&x, &shape).filter(|(k, _)| often(k)) {
                Some((_, foot)) => out[pi].0[usize::from(foot)].pictures.push(x),
                None => p.placed.push(x),
            }
        }
        p.bands.retain(|b| b.cols.iter().any(|c| !c.2.is_empty()));
    }
    // Un nombre qui suit celui des pages est leur numéro.
    for v in numbers.values() {
        for at in 0..v.iter().map(|x| x.1.len()).min().unwrap_or(0) {
            let gap = |x: &(usize, Vec<String>)| x.1[at].parse::<i64>().ok().map(|n| n - pages[x.0].index as i64);
            let first = gap(&v[0]);
            if first.is_some() && v.len() > 1 && v.iter().all(|x| gap(x) == first) {
                for x in v {
                    out[x.0].1.get_or_insert(x.1[at].clone());
                }
                break;
            }
        }
    }
    out
}

/* ---------------------------------------------------------------- document */

/// Mise en page d'une suite de pages.
#[derive(Clone, PartialEq)]
struct Sheet {
    width: f32,
    height: f32,
    left: f32,
    right: f32,
    top: f32,
    bottom: f32,
    head: f32,
    foot: f32,
    refs: String,
}

struct Section {
    sheet: Sheet,
    cols: Vec<(f32, f32)>,
    kind: &'static str,
    number: Option<u32>,
}

fn section(s: &Section) -> String {
    let h = &s.sheet;
    let mut x = format!("<w:sectPr>{}<w:type w:val=\"{}\"/>", h.refs, s.kind);
    let turn = if h.width > h.height { " w:orient=\"landscape\"" } else { "" };
    let _ = write!(x, "<w:pgSz w:w=\"{}\" w:h=\"{}\"{turn}/>", tw(h.width), tw(h.height));
    let _ = write!(x, "<w:pgMar w:top=\"{}\" w:right=\"{}\" w:bottom=\"{}\" w:left=\"{}\" w:header=\"{}\" w:footer=\"{}\" w:gutter=\"0\"/>", tw(h.top), tw(h.width - h.right), tw(h.bottom), tw(h.left), tw(h.head), tw(h.foot));
    if let Some(n) = s.number {
        let _ = write!(x, "<w:pgNumType w:start=\"{n}\"/>");
    }
    if s.cols.len() > 1 {
        let _ = write!(x, "<w:cols w:num=\"{}\" w:equalWidth=\"0\">", s.cols.len());
        for (i, c) in s.cols.iter().enumerate() {
            let from = if i == 0 { h.left } else { c.0 };
            let to = if i + 1 == s.cols.len() { h.right.max(c.1) } else { c.1 };
            let space = s.cols.get(i + 1).map_or(0.0, |n| n.0 - c.1);
            let _ = write!(x, "<w:col w:w=\"{}\" w:space=\"{}\"/>", tw(to - from), tw(space));
        }
        x += "</w:cols>";
    }
    x + "</w:sectPr>"
}

/// Valeur la plus fréquente, à un point près.
fn usual(v: impl Iterator<Item = f32>) -> Option<f32> {
    let v: Vec<f32> = v.collect();
    v.iter().copied().max_by_key(|x| v.iter().filter(|y| (*y - x).abs() < 1.0).count())
}

/// Le paragraphe `b`, en haut d'une page, continue-t-il `a`, en bas de la précédente ?
fn continues(a: &Para, b: &Para) -> bool {
    let (x, y) = (plain(&a.runs), plain(&b.runs));
    let (s, t) = (base_of(a), base_of(b));
    a.lines > 1
        && b.marker.is_none()
        && a.tabs.is_empty()
        && b.tabs.is_empty()
        && a.rule.is_none()
        && a.rtl == b.rtl
        && s.face == t.face
        && (s.size - t.size).abs() < 0.3
        && (a.align == b.align || b.lines == 1)
        && a.end > a.right - (a.right - a.left) * 0.25
        && (a.left - b.ink.x0).abs() < 3.0
        && !x.trim_end().ends_with(['.', '!', '?', ':', ';', '»', '”'])
        && y.trim_start().starts_with(char::is_lowercase)
}

fn joined_paras(a: &Para, b: &Para) -> Para {
    let mut p = a.clone();
    let text = plain(&p.runs);
    if text.ends_with('-') && text.chars().rev().nth(1).is_some_and(char::is_alphabetic) {
        let last = p.runs.last_mut().unwrap();
        last.text.pop();
    } else {
        p.runs.last_mut().unwrap().text.push(' ');
    }
    p.runs.extend(b.runs.iter().cloned());
    p.lines += b.lines;
    p
}

pub(crate) fn write(e: &mut Export, title: &str) -> Result<Vec<u8>> {
    let mut pages = std::mem::take(&mut e.pages);
    let around = edges(&mut pages);
    // Un paragraphe à cheval sur deux pages n'en fait qu'un.
    let mut bridged = vec![false; pages.len()];
    for i in 1..pages.len() {
        let (before, after) = pages.split_at_mut(i);
        let (a, b) = (&mut before[i - 1], &mut after[0]);
        let same = a.width == b.width && a.height == b.height && a.bands.last().is_some_and(|x| x.cols.len() == 1) && b.bands.first().is_some_and(|x| x.cols.len() == 1);
        if !same || b.bands[0].cols[0].2.len() + b.bands.len() < 3 && !b.placed.is_empty() {
            continue;
        }
        let k = a.bands.len() - 1;
        let bottom = a.height * 0.6;
        let join = match (a.bands[k].cols[0].2.last(), b.bands[0].cols[0].2.first()) {
            (Some(Item::Para(x)), Some(Item::Para(y))) if x.ink.y1 > bottom && continues(x, y) => Some(joined_paras(x, y)),
            _ => None,
        };
        if let Some(p) = join {
            *a.bands[k].cols[0].2.last_mut().unwrap() = Item::Para(p);
            // Laissé en tête de page, vide : il dit où le texte en est.
            if let Some(Item::Para(y)) = b.bands[0].cols[0].2.first_mut() {
                y.runs.clear();
            }
            bridged[i] = true;
        }
    }
    let bridges: Vec<Option<Para>> = pages.iter_mut().zip(&bridged).map(|(p, b)| if *b && let Item::Para(x) = p.bands[0].cols[0].2.remove(0) { Some(x) } else { None }).collect();

    e.pages = pages;
    e.report.chars = 0;
    let (mut chars, mut tables, mut pictures) = (0, 0, 0);
    fn tally(items: &[Item], n: &mut (usize, usize, usize)) {
        for i in items {
            match i {
                Item::Para(p) => n.0 += p.runs.iter().map(|r| r.text.trim().chars().count()).sum::<usize>(),
                Item::Table(t) => {
                    n.1 += usize::from(t.ys.len() > 2);
                    t.cells.iter().for_each(|c| tally(&c.items, n));
                }
                Item::Picture(_) => n.2 += 1,
            }
        }
    }
    for p in &e.pages {
        let mut n = (0, 0, p.placed.len());
        p.bands.iter().flat_map(|b| &b.cols).for_each(|c| tally(&c.2, &mut n));
        (chars, tables, pictures) = (chars + n.0, tables + n.1, pictures + n.2);
    }
    (e.report.chars, e.report.tables, e.report.pictures) = (chars, tables, pictures);

    if e.faces.is_empty() {
        e.faces.push(Face { family: "Calibri".into(), bold: false, italic: false, caps: false, above: 0.95, height: 1.22, rise: 0.78, scale: 1.0, advances: Default::default() });
    }
    let (normal, titles, levels) = ranks(e);
    let mut roles = Roles::default();
    for (k, level) in levels {
        roles.map.insert(k, Role { title: level, list: None });
    }
    let lists = lists(&e.pages, &mut roles.map);
    let mut aimed = BTreeSet::new();
    all_paras(&e.pages, &mut |p, _| {
        for r in &p.runs {
            if let Some(Target::Page(n)) = r.style.link
                && e.pages.iter().any(|p| p.index == n)
            {
                aimed.insert(n);
            }
        }
    });
    let mut w = Writer { faces: &e.faces, normal, titles, lists, media: Vec::new(), aimed, links: Links::default(), next_id: 0, pieces: Vec::new(), pending: Vec::new(), mark: None, number: None };

    // En-têtes et pieds : une partie par contenu différent.
    let mut parts: Vec<(String, String, Links)> = Vec::new();
    let any = around.iter().any(|(e, _)| e.iter().any(|x| !x.items.is_empty() || !x.pictures.is_empty()));
    struct Around {
        refs: String,
        head: f32,
        foot: f32,
        /// Bas de l'en-tête, haut du pied.
        limits: (f32, f32),
    }
    let mut arounds: Vec<Around> = Vec::new();
    // Même contenu, au numéro de page près : la même partie sert à toutes ces pages.
    let mut known: HashMap<String, (usize, f32, f32)> = HashMap::new();
    let bounds: Vec<(f32, f32)> = e.pages.iter().map(|p| margins(e.pages.iter().filter(|q| alike(p, q))).unwrap_or((56.0, p.width - 56.0))).collect();
    for ((p, (edge, number)), &(left, right)) in e.pages.iter().zip(&around).zip(&bounds) {
        let mut a = Around { refs: String::new(), head: 20.0, foot: 20.0, limits: (0.0, p.height) };
        if any {
            for (k, x) in edge.iter().enumerate() {
                let name = signature(x, k, number.as_deref(), p);
                let top = x.items.iter().map(|i| i.rect().y0).fold(f32::MAX, f32::min);
                let start = if top == f32::MAX { 20.0 } else { (top - 3.0).max(0.0) };
                let (i, start, end) = known.get(&name).copied().unwrap_or_else(|| {
                let outer = std::mem::take(&mut w.links);
                let mut pen = Pen { left, right, y: start };
                w.pending = x.pictures.clone();
                w.number = number.clone();
                w.items(&x.items, &Roles::default(), &mut pen);
                if w.pieces.is_empty() {
                    w.blank(1.0);
                    pen.y += 1.0;
                }
                if !matches!(w.pieces.last(), Some(Piece::Para { .. })) {
                    w.blank(1.0);
                }
                w.number = None;
                let made = joined(&std::mem::take(&mut w.pieces));
                let links = std::mem::replace(&mut w.links, outer);
                let tag = if k == 0 { "hdr" } else { "ftr" };
                let xml = format!("{HEAD}<w:{tag} {NS}>{made}</w:{tag}>");
                parts.push((tag.into(), xml, links));
                (parts.len() - 1, start, pen.y)
                });
                known.insert(name, (i, start, end));
                let tag = if k == 0 { "hdr" } else { "ftr" };
                let id = w.links.id(if k == 0 { "header" } else { "footer" }, &format!("{tag}{}.xml", i + 1), false);
                let _ = write!(a.refs, "<w:{}Reference w:type=\"default\" r:id=\"{id}\"/>", if k == 0 { "header" } else { "footer" });
                if top < f32::MAX {
                    if k == 0 {
                        (a.head, a.limits.0) = (start, end);
                    } else {
                        (a.foot, a.limits.1) = ((p.height - end).max(0.0), start);
                    }
                }
            }
        }
        arounds.push(a);
    }

    // Suites de pages de même format, de mêmes bords.
    let mut sheets: Vec<Sheet> = Vec::new();
    let mut i = 0;
    while i < e.pages.len() {
        let (p, a) = (&e.pages[i], &arounds[i]);
        let end = (i..e.pages.len()).find(|k| !alike(&e.pages[*k], p) || arounds[*k].refs != a.refs).unwrap_or(e.pages.len());
        let group = &e.pages[i..end];
        let (left, right) = bounds[i];
        let body = |p: &Page| p.bands.iter().flat_map(|b| &b.cols).flat_map(|c| &c.2).map(Item::rect).fold((f32::MAX, 0f32), |a, r| (a.0.min(r.y0), a.1.max(r.y1)));
        let (top, low) = group.iter().map(body).fold((f32::MAX, 0f32), |a, b| (a.0.min(b.0), a.1.max(b.1)));
        let limits = arounds[i..end].iter().fold((0f32, f32::MAX), |a, x| (a.0.max(x.limits.0), a.1.min(x.limits.1)));
        let top = if top == f32::MAX { 56.0 } else { (top - 4.0).max(limits.0).max(0.0) };
        let floor = if limits.1 < p.height { p.height - limits.1 + 1.0 } else { 6.0 };
        let bottom = (p.height - low - SLACK).max(floor).min(p.height * 0.5);
        let head = arounds[i].head.min(top);
        let sheet = Sheet { width: p.width, height: p.height, left, right, top, bottom, head, foot: arounds[i].foot, refs: a.refs.clone() };
        let sheet = Sheet { foot: sheet.foot.min(bottom - 1.0).max(0.0), head: sheet.head.min(top - 1.0).max(0.0), ..sheet };
        sheets.resize(end, sheet);
        i = end;
    }

    let mut open: Option<Section> = None;
    let mut count = 0u32;
    for (i, p) in e.pages.iter().enumerate() {
        let sheet = &sheets[i];
        let shown = around[i].1.as_ref().and_then(|n| n.parse::<u32>().ok());
        count += 1;
        let number = shown.filter(|n| *n != count);
        count = shown.unwrap_or(count);
        let mut y = sheet.top;
        let empty = Band { cols: vec![(sheet.left, sheet.right, Vec::new())] };
        let bands: Vec<&Band> = if p.bands.is_empty() { vec![&empty] } else { p.bands.iter().collect() };
        for (k, b) in bands.into_iter().enumerate() {
            let cols: Vec<(f32, f32)> = if b.cols.len() > 1 { b.cols.iter().map(|c| (c.0, c.1)).collect() } else { Vec::new() };
            let start = k == 0;
            let same = open.as_ref().is_some_and(|o| o.sheet == *sheet && o.cols == cols) && cols.is_empty() && (!start || number.is_none());
            if !same {
                if let Some(o) = open.take() {
                    let x = section(&o);
                    // Une fin de section porte sur son dernier paragraphe.
                    w.append("", Some(&x));
                }
                open = Some(Section { sheet: sheet.clone(), cols: cols.clone(), kind: if start { "nextPage" } else { "continuous" }, number: number.filter(|_| start) });
            } else if start && i > 0 && bridges[i].is_none() {
                w.append("<w:r><w:br w:type=\"page\"/></w:r>", None);
            }
            if start {
                w.pending = p.placed.clone();
                w.mark = Some(p.index);
                // Word ignore l'espace avant un paragraphe en haut de page : une ligne vide le remplace.
                let first = b.cols.iter().flat_map(|c| c.2.first()).map(|i| i.rect().y0).fold(f32::MAX, f32::min);
                if i > 0 && cols.is_empty() && bridges[i].is_none() && first < f32::MAX && first - y > 12.0 {
                    let h = first - y - 8.0;
                    w.blank(h);
                    y += h;
                }
                if let Some(x) = &bridges[i].as_ref().filter(|_| same) {
                    y = x.base + x.pitch * (x.lines - 1) as f32 + base_height(x) * 0.25;
                }
            }
            let mut low = y;
            for (c, col) in b.cols.iter().enumerate() {
                if c > 0 {
                    // Dans un paragraphe à part : la fin de paragraphe passe avec lui en tête de colonne.
                    w.blank(1.0);
                    w.append("<w:r><w:br w:type=\"column\"/></w:r>", None);
                }
                let mut pen = if cols.is_empty() { Pen { left: sheet.left, right: sheet.right, y } } else { Pen { left: if c == 0 { sheet.left } else { col.0 }, right: if c + 1 == b.cols.len() { sheet.right.max(col.1) } else { col.1 }, y } };
                w.items(&col.2, &roles, &mut pen);
                low = low.max(pen.y);
            }
            y = low;
        }
        if !w.pending.is_empty() || w.mark.is_some_and(|m| w.aimed.contains(&m)) || p.bands.is_empty() {
            w.blank(1.0);
        }
        w.mark = None;
    }
    if !matches!(w.pieces.last(), Some(Piece::Para { .. })) {
        w.blank(1.0);
    }
    let last = open.map(|o| section(&o)).unwrap_or_default();
    let body = joined(&std::mem::take(&mut w.pieces));

    let mut links = std::mem::take(&mut w.links);
    links.id("styles", "styles.xml", false);
    links.id("settings", "settings.xml", false);
    if !w.lists.is_empty() {
        links.id("numbering", "numbering.xml", false);
    }
    let kinds = "application/vnd.openxmlformats-officedocument.wordprocessingml";
    let mut types = format!("{HEAD}<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"png\" ContentType=\"image/png\"/><Default Extension=\"jpeg\" ContentType=\"image/jpeg\"/><Override PartName=\"/word/document.xml\" ContentType=\"{kinds}.document.main+xml\"/><Override PartName=\"/word/styles.xml\" ContentType=\"{kinds}.styles+xml\"/><Override PartName=\"/word/settings.xml\" ContentType=\"{kinds}.settings+xml\"/><Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/>");
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    if !w.lists.is_empty() {
        let _ = write!(types, "<Override PartName=\"/word/numbering.xml\" ContentType=\"{kinds}.numbering+xml\"/>");
        files.push(("word/numbering.xml".into(), numbering(&w).into_bytes()));
    }
    for (i, (tag, xml, rels)) in parts.iter().enumerate() {
        let kind = if tag == "hdr" { "header" } else { "footer" };
        let _ = write!(types, "<Override PartName=\"/word/{tag}{}.xml\" ContentType=\"{kinds}.{kind}+xml\"/>", i + 1);
        files.push((format!("word/{tag}{}.xml", i + 1), xml.clone().into_bytes()));
        if !rels.out.is_empty() {
            files.push((format!("word/_rels/{tag}{}.xml.rels", i + 1), rels.xml().into_bytes()));
        }
    }
    types += "</Types>";
    let mut root = Links::default();
    root.id("officeDocument", "word/document.xml", false);
    root.out.push(("http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties".into(), "docProps/core.xml".into(), false));
    let core = format!("{HEAD}<cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:title>{}</dc:title></cp:coreProperties>", escape(title));
    let settings = format!("{HEAD}<w:settings {NS}><w:defaultTabStop w:val=\"708\"/><w:compat><w:noColumnBalance/><w:compatSetting w:name=\"compatibilityMode\" w:uri=\"http://schemas.microsoft.com/office/word\" w:val=\"15\"/></w:compat></w:settings>");
    let mut all = vec![
        ("[Content_Types].xml".to_string(), types.into_bytes()),
        ("_rels/.rels".into(), root.xml().into_bytes()),
        ("docProps/core.xml".into(), core.into_bytes()),
        ("word/document.xml".into(), format!("{HEAD}<w:document {NS}><w:body>{body}{last}</w:body></w:document>").into_bytes()),
        ("word/_rels/document.xml.rels".into(), links.xml().into_bytes()),
        ("word/styles.xml".into(), styles(&w).into_bytes()),
        ("word/settings.xml".into(), settings.into_bytes()),
    ];
    all.append(&mut files);
    all.extend(std::mem::take(&mut w.media).into_iter().map(|(n, b)| (format!("word/{n}"), b)));
    zipped(&all)
}

fn base_height(p: &Para) -> f32 {
    if p.pitch > 0.0 { p.pitch } else { p.ink.h() * 1.3 }
}

/// Pages de même format.
fn alike(a: &Page, b: &Page) -> bool {
    (a.width - b.width).abs() < 1.0 && (a.height - b.height).abs() < 1.0
}

/// Ce qu'un en-tête montre, sans son numéro de page.
fn signature(x: &Edge, side: usize, number: Option<&str>, p: &Page) -> String {
    let mut out = format!("{side}|{:.0}x{:.0}|{}", p.width, p.height, number.is_some());
    let mut left = number;
    for i in &x.items {
        match i {
            Item::Para(q) => {
                let (shape, nums) = digits_apart(&plain(&q.runs));
                let _ = write!(out, "|{shape}");
                for n in nums {
                    if left == Some(n.as_str()) {
                        left = None;
                    } else {
                        let _ = write!(out, ",{n}");
                    }
                }
            }
            Item::Picture(q) => {
                let _ = write!(out, "|{}", hashed(&q.bytes));
            }
            Item::Table(_) => {}
        }
    }
    x.pictures.iter().for_each(|q| {
        let _ = write!(out, "|{}", hashed(&q.bytes));
    });
    out
}

/// Bords gauche et droit habituels du texte.
fn margins<'a>(pages: impl Iterator<Item = &'a Page>) -> Option<(f32, f32)> {
    let mut v: Vec<(f32, f32, f32)> = Vec::new();
    for p in pages {
        let (mut l, mut r) = (f32::MAX, f32::MIN);
        for i in p.bands.iter().flat_map(|b| &b.cols).flat_map(|c| &c.2) {
            let q = i.rect();
            (l, r) = (l.min(q.x0), r.max(if let Item::Para(x) = i { q.x1.max(if x.lines > 1 { x.right } else { 0.0 }) } else { q.x1 }));
        }
        if l < r {
            v.push((l.max(0.0), r.min(p.width), p.width));
        }
    }
    let left = usual(v.iter().map(|x| x.0))?;
    let right = usual(v.iter().map(|x| x.1))?;
    // Une page peu remplie ne resserre pas les marges : au moins autant à droite qu'à gauche.
    let width = v[0].2;
    Some((left, right.max((width - left).min(width - 28.0)).max(left + 40.0)))
}

fn styles(w: &Writer) -> String {
    let rpr = |b: &Base, extra: bool| {
        let f = &w.faces[b.face];
        let n = escape(&f.family);
        let mut x = format!("<w:rFonts w:ascii=\"{n}\" w:hAnsi=\"{n}\" w:eastAsia=\"{n}\" w:cs=\"{n}\"/>");
        for (on, tag) in [(f.bold, "b"), (f.italic, "i")] {
            if on || extra {
                let v = if on { "" } else { " w:val=\"0\"" };
                let _ = write!(x, "<w:{tag}{v}/><w:{tag}Cs{v}/>");
            }
        }
        if f.caps {
            x += "<w:caps/>";
        }
        let _ = write!(x, "<w:color w:val=\"{}\"/>", hex(b.color));
        let half = (b.size * 2.0).round().max(2.0) as i32;
        let _ = write!(x, "<w:sz w:val=\"{half}\"/><w:szCs w:val=\"{half}\"/>");
        x
    };
    let mut s = format!("{HEAD}<w:styles {NS}><w:docDefaults><w:rPrDefault><w:rPr>{}</w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:before=\"0\" w:after=\"0\" w:line=\"240\" w:lineRule=\"auto\"/></w:pPr></w:pPrDefault></w:docDefaults><w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/><w:qFormat/></w:style><w:style w:type=\"table\" w:default=\"1\" w:styleId=\"TableNormal\"><w:name w:val=\"Normal Table\"/><w:uiPriority w:val=\"99\"/><w:semiHidden/><w:unhideWhenUsed/><w:tblPr><w:tblInd w:w=\"0\" w:type=\"dxa\"/><w:tblCellMar><w:top w:w=\"0\" w:type=\"dxa\"/><w:left w:w=\"0\" w:type=\"dxa\"/><w:bottom w:w=\"0\" w:type=\"dxa\"/><w:right w:w=\"0\" w:type=\"dxa\"/></w:tblCellMar></w:tblPr></w:style>", rpr(&w.normal, false));
    for (i, t) in w.titles.iter().enumerate() {
        if let Some(b) = t {
            let n = i + 1;
            let _ = write!(s, "<w:style w:type=\"paragraph\" w:styleId=\"Heading{n}\"><w:name w:val=\"heading {n}\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/><w:uiPriority w:val=\"9\"/><w:qFormat/><w:pPr><w:keepNext/><w:outlineLvl w:val=\"{i}\"/></w:pPr><w:rPr>{}</w:rPr></w:style>", rpr(b, true));
        }
    }
    s + "</w:styles>"
}

fn numbering(w: &Writer) -> String {
    let mut s = format!("{HEAD}<w:numbering {NS}>");
    for (i, l) in w.lists.iter().enumerate() {
        // Puces : les signes que Word pose lui-même.
        let (sign, font) = match l.text.as_str() {
            "•" if l.form == "bullet" => ("\u{F0B7}", "Symbol"),
            "▪" => ("\u{F0A7}", "Wingdings"),
            "‣" => ("\u{F0D8}", "Wingdings"),
            "✓" => ("\u{F0FC}", "Wingdings"),
            "◦" => ("o", "Courier New"),
            t => (t, w.faces[l.face].family.as_str()),
        };
        let n = escape(font);
        let _ = write!(
            s,
            "<w:abstractNum w:abstractNumId=\"{i}\"><w:multiLevelType w:val=\"singleLevel\"/><w:lvl w:ilvl=\"0\"><w:start w:val=\"{}\"/><w:numFmt w:val=\"{}\"/><w:lvlText w:val=\"{}\"/><w:lvlJc w:val=\"left\"/><w:pPr><w:ind w:left=\"{}\" w:hanging=\"{}\"/></w:pPr><w:rPr><w:rFonts w:ascii=\"{n}\" w:hAnsi=\"{n}\" w:cs=\"{n}\" w:hint=\"default\"/></w:rPr></w:lvl></w:abstractNum>",
            l.start,
            l.form,
            escape(sign),
            tw(l.left.max(0.0)),
            tw(l.hang.max(0.0))
        );
    }
    for i in 0..w.lists.len() {
        let _ = write!(s, "<w:num w:numId=\"{}\"><w:abstractNumId w:val=\"{i}\"/></w:num>", i + 1);
    }
    s + "</w:numbering>"
}
