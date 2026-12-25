//! Phase 2, « Exporter vers PowerPoint » : écrit la présentation (.pptx, ISO/IEC 29500) d'un document lu
//! par `word`, une diapositive par page.
//!
//! Chaque texte garde sa place dans une zone de texte ; les paragraphes qui se suivent vont dans la même,
//! avec de vraies puces et de vrais numéros. Le plus gros texte du haut de la page devient le titre de la
//! diapositive. Les tableaux restent des tableaux, les dessins des formes, le fond de la page celui de la
//! diapositive.
//!
//! Mesuré dans PowerPoint 16 : une ligne simple vaut 1,2 fois la taille du texte, quelle que soit la
//! police ; voir `drop` pour sa ligne de base.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::path::Path;

use anyhow::Result;

use crate::detect::R;
use crate::docx::{HEAD, Links, bullet_char, edges, emu, escape, hashed, hex, number, plain, zipped};
use crate::embed::Face;
use crate::paragraph::{Align, ideograph, right_to_left};
use crate::word::{Border, Cell, Export, Item, Marker, Page, Para, Pencil, Picture, Report, Run, Seg, Shape, Stop, Stroke, Style, Table, Target, Tilted, by_rows, tabular};

const NS: &str = r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main""#;
/// Hauteur d'une ligne simple, en fraction de la taille.
const LINE: f32 = 1.2;
/// Côtés permis pour une diapositive, en points (1 et 56 pouces).
const SIDES: (f32, f32) = (72.0, 4032.0);

/// Noms donnés aux modèles de diapositive, dans la langue de l'application.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlideOptions {
    pub title_name: String,
    pub body_name: String,
    pub blank_name: String,
}

/* ---------------------------------------------------------------- mesures */

/// Du haut d'une ligne haute de `line` à sa ligne de base. `simple` : hauteur d'une ligne simple,
/// `above` : partie au-dessus de la ligne de base.
fn drop(above: f32, simple: f32, line: f32) -> f32 {
    (above - (simple - line).max(0.0)).max(line * 0.75)
}

fn tall(p: &Para) -> f32 {
    let of = |f: &dyn Fn(&&Run) -> bool| p.runs.iter().filter(f).map(|r| r.style.size).fold(0.0, f32::max);
    let size = of(&|r| r.style.raise == 0);
    if size > 0.0 { size } else { of(&|_| true).max(1.0) }
}

/// Partie des lettres au-dessus de la ligne de base.
fn above(p: &Para, faces: &[Face]) -> f32 {
    let t = tall(p);
    p.runs.iter().filter(|r| r.style.size > t * 0.98).map(|r| faces[r.style.face].rise * r.style.size * LINE).fold(0.0, f32::max)
}

fn last_base(p: &Para) -> f32 {
    p.base + p.pitch * (p.lines.max(1) - 1) as f32
}

/// Avance d'une lettre écrite par PowerPoint, écart ajouté compris.
fn advance(c: char, s: &Style, faces: &[Face]) -> f32 {
    faces[s.face].advance(c).unwrap_or(0.5) * s.size * if s.raise == 0 { 1.0 } else { 0.66 } + s.spacing
}

/// Début de la première ligne, puce comprise.
fn start(p: &Para) -> f32 {
    p.marker.as_ref().map_or(p.left + p.indent.min(0.0), |m| m.x.min(p.left))
}

/// Largeur d'une ligne seule, comme PowerPoint l'écrira.
fn width(p: &Para, faces: &[Face]) -> f32 {
    p.runs.iter().flat_map(|r| r.text.chars().map(|c| advance(c, &r.style, faces))).sum()
}

/// Retours à la ligne de ce paragraphe qui ne tomberaient pas où ils étaient, sur la largeur `room`.
fn misses(p: &Para, faces: &[Face], room: f32, more: f32) -> usize {
    if p.lines < 2 || p.rows.len() != p.lines {
        return 0;
    }
    let solid = |s: &str| s.chars().filter(|c| !c.is_whitespace()).count();
    let mut aims: Vec<(usize, usize)> = Vec::new();
    let (mut seen, mut cut) = (0, 0);
    for (_, t) in &p.rows[..p.rows.len() - 1] {
        seen += solid(t);
        cut += usize::from(t.trim_end().ends_with(['-', '\u{ad}', '\u{2}']));
        aims.push((seen, cut));
    }
    let mut made: Vec<usize> = Vec::new();
    let mut wide = 0;
    let (mut x, mut word, mut letters, mut whole) = (if p.marker.is_none() { p.indent } else { 0.0 }, 0.0, 0, 0);
    for (c, s) in p.runs.iter().flat_map(|r| r.text.chars().map(move |c| (c, &r.style))) {
        let w = advance(c, s, faces) + more;
        let gap = c.is_whitespace() && c != '\u{a0}';
        if gap || c == '-' || ideograph(c) {
            let end = if gap { word } else { word + w };
            if x + end > room && x > 0.0 {
                made.push(whole);
                x = 0.0;
            }
            wide += usize::from(end > room);
            x += word + w;
            word = 0.0;
            letters += usize::from(!gap);
            whole = letters;
        } else {
            word += w;
            letters += 1;
        }
    }
    if x + word > room && x > 0.0 {
        made.push(whole);
    }
    // Un mot plus large que la zone serait coupé.
    wide += usize::from(word > room);
    wide * 100 + made.len().abs_diff(aims.len()) * 10 + made.iter().zip(&aims).filter(|(m, (a, cut))| m.abs_diff(*a) > *cut).count()
}

/// Meilleure largeur pour des paragraphes écrits à partir de `x` : fautes, largeur.
fn best_width(paras: &[&Para], faces: &[Face], x: f32, column: f32) -> (usize, f32) {
    let rights: Vec<f32> = paras.iter().filter(|p| p.lines > 1).map(|p| if p.align == Align::Left || p.align == Align::Justify { p.right - x } else { p.right - p.left }).collect();
    let tries = rights.iter().copied().chain([column]).flat_map(|w| [0.0, 1.0, -1.0, 2.0, -2.0, 4.0, -4.0, 7.0, 10.0].map(|d| w + d)).filter(|w| *w > 4.0);
    let mut best = (usize::MAX, rights.iter().copied().fold(0.0, f32::max));
    for w in tries {
        // Un peu de jeu : les largeurs de PowerPoint ne sont pas exactement celles de la police.
        let of = |w: f32| paras.iter().map(|p| misses(p, faces, w - if matches!(p.align, Align::Left | Align::Justify) { p.left - x } else { 0.0 }, 0.0)).sum::<usize>();
        let n = of(w) * 2 + of(w * 0.985);
        if n < best.0 {
            best = (n, w);
            if n == 0 {
                break;
            }
        }
    }
    best
}

/* ---------------------------------------------------------------- zones de texte */

/// Zone de texte : paragraphes qui se suivent, tous du même alignement.
#[derive(Debug, Clone)]
struct Area {
    paras: Vec<Para>,
    /// Bord droit de la colonne qui la contient.
    column: f32,
    title: bool,
    /// Étiquette d'un dessin.
    label: bool,
}

impl Area {
    fn rect(&self) -> R {
        self.paras.iter().map(|p| p.ink).reduce(|a, b| R { x0: a.x0.min(b.x0), y0: a.y0.min(b.y0), x1: a.x1.max(b.x1), y1: a.y1.max(b.y1) }).unwrap()
    }
}

/// Ce qui sépare deux zones : formes et images qui en contiennent une sans l'autre, traits entre elles.
struct Walls {
    boxes: Vec<R>,
    lines: Vec<R>,
}

impl Walls {
    fn of(page: &Page) -> Walls {
        let (mut boxes, mut lines) = (Vec::new(), Vec::new());
        let paper = page.width * page.height;
        for p in &page.placed {
            if p.shapes.is_empty() {
                boxes.push(p.rect);
            }
            for s in &p.shapes {
                if s.rect.w().min(s.rect.h()) < 3.0 { lines.push(s.rect) } else { boxes.push(s.rect) }
            }
        }
        boxes.retain(|r| r.area() < paper * 0.9);
        Walls { boxes, lines }
    }

    fn between(&self, a: &Para, b: &Para) -> bool {
        let (p, q) = (a.ink.mid(), b.ink.mid());
        let (x0, x1) = (a.ink.x0.min(b.ink.x0), a.ink.x1.max(b.ink.x1));
        self.boxes.iter().any(|r| r.holds(p) != r.holds(q) && (r.holds(p) || r.holds(q)) || r.y0 > p.1 && r.y1 < q.1 && r.x0 < x1 && r.x1 > x0)
            || self.lines.iter().any(|r| r.w() > r.h() && r.y0 > last_base(a) + tall(a) * 0.35 && r.y1 < q.1 && r.x0 < x1 && r.x1 > x0)
    }
}

/// Une ligne à tabulations isolée fait plusieurs textes côte à côte ; plusieurs de suite, une liste.
fn apart(p: &Para) -> Vec<Para> {
    let mut parts: Vec<Vec<Run>> = vec![Vec::new()];
    for r in &p.runs {
        for (i, t) in r.text.split('\t').enumerate() {
            if i > 0 {
                parts.push(Vec::new());
            }
            if !t.is_empty() {
                parts.last_mut().unwrap().push(Run { text: t.into(), style: r.style.clone() });
            }
        }
    }
    let mut out = Vec::new();
    for (i, runs) in parts.into_iter().enumerate().filter(|(_, r)| !r.is_empty()) {
        let mut q = Para { runs, tabs: Vec::new(), ..p.clone() };
        if i > 0 {
            q.marker = None;
            q.indent = 0.0;
            let Some((at, stop)) = p.tabs.get(i - 1) else { return vec![p.clone()] };
            if *stop == Stop::Left {
                q.left = *at;
                q.ink.x0 = *at;
            } else {
                (q.align, q.right, q.ink.x1) = (Align::Right, *at, *at);
            }
        }
        out.push(q);
    }
    out
}

/// Remplit le blanc d'un sommaire : PowerPoint n'a pas de points de conduite.
fn dots(p: &mut Para, faces: &[Face]) {
    let Some(k) = p.tabs.iter().position(|t| t.1 == Stop::Dots) else { return };
    let full: f32 = p.runs.iter().flat_map(|r| r.text.chars().filter(|c| *c != '\t').map(|c| advance(c, &r.style, faces))).sum();
    if p.tabs.len() > 1 || p.runs.iter().map(|r| r.text.matches('\t').count()).sum::<usize>() != 1 {
        return;
    }
    let Some(r) = p.runs.iter_mut().find(|r| r.text.contains('\t')) else { return };
    let dot = advance('.', &r.style, faces).max(0.5);
    // PowerPoint arrondit chaque avance : sans ce jeu, le numéro de page passerait à la ligne.
    let n = ((p.tabs[k].0 - p.left - full) * 0.975 / dot - 2.0).clamp(0.0, 400.0) as usize;
    if n > 2 {
        r.text = r.text.replace('\t', &format!(" {}\t", ".".repeat(n)));
    }
}

/// Paragraphes, tableaux et images d'une page, à leur place.
#[derive(Default)]
struct Content {
    areas: Vec<Area>,
    tables: Vec<Table>,
    pictures: Vec<Picture>,
    /// Fonds et bordures des cadres d'une seule case.
    frames: Vec<Cell>,
}

impl Content {
    fn read(page: &Page, faces: &[Face], big: &dyn Fn(&Para) -> bool) -> Content {
        let walls = Walls::of(page);
        let mut out = Content::default();
        for col in page.bands.iter().flat_map(|b| &b.cols) {
            out.items(&col.2, col.1, faces, &walls, big);
        }
        for i in &page.loose {
            if let Item::Para(p) = i {
                out.areas.push(Area { column: p.ink.x1, paras: vec![p.clone()], title: false, label: true });
            }
        }
        out
    }

    fn items(&mut self, items: &[Item], column: f32, faces: &[Face], walls: &Walls, big: &dyn Fn(&Para) -> bool) {
        // Un tableau ou une image entre deux paragraphes les sépare.
        let mut open = false;
        // Même suite de taquets que la ligne voisine.
        let alike = |i: Option<&Item>, p: &Para| matches!(i, Some(Item::Para(q)) if q.tabs.len() == p.tabs.len() && q.tabs.iter().zip(&p.tabs).all(|(a, b)| a.1 == b.1 && (a.0 - b.0).abs() < 3.0));
        for (k, i) in items.iter().enumerate() {
            match i {
                Item::Para(p) => {
                    if p.runs.iter().all(|r| r.text.trim().is_empty()) {
                        continue;
                    }
                    let list = k > 0 && alike(items.get(k - 1), p) || alike(items.get(k + 1), p) || p.tabs.iter().any(|t| t.1 == Stop::Dots);
                    if !p.tabs.is_empty() && !list {
                        for q in apart(p) {
                            self.areas.push(Area { column: q.ink.x1.max(q.right.min(column)), paras: vec![q], title: false, label: false });
                        }
                        open = false;
                        continue;
                    }
                    let mut p = p.clone();
                    dots(&mut p, faces);
                    match self.areas.last_mut().filter(|a| open && joins(a, &p, faces, walls, big)) {
                        Some(a) => a.paras.push(p),
                        None => self.areas.push(Area { paras: vec![p], column, title: false, label: false }),
                    }
                    open = true;
                }
                Item::Picture(p) => {
                    self.pictures.push(p.clone());
                    open = false;
                }
                Item::Table(t) => {
                    open = false;
                    if tabular(t) {
                        self.tables.push(t.clone());
                        continue;
                    }
                    // Sans traits, ses aplats sont déjà parmi les dessins.
                    let traced = t.cells.iter().any(|c| c.borders.iter().any(Option::is_some));
                    self.frames.extend(t.cells.iter().filter(|c| traced && (c.fill.is_some() || c.borders.iter().any(Option::is_some))).map(|c| Cell { items: Vec::new(), ..c.clone() }));
                    // Colonne après colonne : chacune est un bloc.
                    let mut cells: Vec<&Cell> = t.cells.iter().collect();
                    cells.sort_by_key(|c| (c.col, c.row));
                    let mut at = None;
                    let mut run: Vec<Item> = Vec::new();
                    let mut edge = 0.0;
                    for c in cells {
                        if at != Some(c.col) || c.fill.is_some() {
                            self.items(&std::mem::take(&mut run), edge, faces, walls, big);
                        }
                        (at, edge) = (Some(c.col), c.rect.x1);
                        run.extend(c.items.iter().cloned());
                    }
                    self.items(&run, edge, faces, walls, big);
                }
            }
        }
    }
}

/// Le paragraphe `p` continue-t-il cette zone ?
fn joins(a: &Area, p: &Para, faces: &[Face], walls: &Walls, big: &dyn Fn(&Para) -> bool) -> bool {
    let q = a.paras.last().unwrap();
    let (s, t) = (tall(q), tall(p));
    let gap = p.base - last_base(q);
    let flush = |a: Align| if a == Align::Justify { Align::Left } else { a };
    if gap < 1.0 || gap > s.min(t) * LINE * 2.7 || s.max(t) > s.min(t) * 1.5 || big(q) != big(p) || q.rtl != p.rtl || flush(q.align) != flush(p.align) || walls.between(q, p) {
        return false;
    }
    let first = &a.paras[0];
    let near = match flush(p.align) {
        Align::Center => ((p.left + p.right) - (first.left + first.right)).abs() < 6.0,
        Align::Right => (p.right - first.right).abs() < 3.0,
        _ => {
            let x = a.paras.iter().map(start).fold(f32::MAX, f32::min);
            // Un texte rentré sous une puce, ou une puce de niveau inférieur.
            (start(p) - x).abs() < 3.0 || start(p) > x && start(p) - x < 130.0 && (p.marker.is_some() || a.paras.iter().any(|q| (start(p) - q.left).abs() < 3.0))
        }
    };
    if !near {
        return false;
    }
    // Les deux doivent se plier à une même largeur.
    let list: Vec<&Para> = a.paras.iter().chain([p]).collect();
    if list.iter().filter(|p| p.lines > 1).count() < 2 {
        return true;
    }
    let x = list.iter().map(|p| start(p)).fold(f32::MAX, f32::min);
    let alone = best_width(&list[..list.len() - 1], faces, x, a.column - x).0 + best_width(&[p], faces, x, a.column - x).0;
    best_width(&list, faces, x, a.column - x).0 <= alone
}

/// Taille des textes de la page : la plus grande, et la plus courante.
fn sizes(page: &Page) -> (f32, f32) {
    let mut all: Vec<(f32, usize)> = Vec::new();
    fn walk(items: &[Item], all: &mut Vec<(f32, usize)>) {
        for i in items {
            match i {
                Item::Para(p) => all.push((tall(p), plain(&p.runs).trim().chars().count())),
                Item::Table(t) => t.cells.iter().for_each(|c| walk(&c.items, all)),
                Item::Picture(_) => {}
            }
        }
    }
    page.bands.iter().flat_map(|b| &b.cols).for_each(|c| walk(&c.2, &mut all));
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    let half = all.iter().map(|a| a.1).sum::<usize>() / 2;
    let mut seen = 0;
    let usual = all.iter().find(|a| {
        seen += a.1;
        seen >= half.max(1)
    });
    // Un chiffre géant n'est pas un titre.
    let words = |a: &&(f32, usize)| a.1 >= 4;
    (all.iter().rfind(words).map_or(0.0, |a| a.0), usual.map_or(0.0, |a| a.0))
}

/// Titre de la diapositive : le plus gros texte, s'il est court et n'est pas en bas de la page.
fn mark_title(areas: &mut [Area], page: &Page, max: f32, usual: f32) {
    let few = areas.iter().filter(|a| !a.label).count() <= 3;
    let fits = |a: &Area| {
        let p = &a.paras[0];
        let letters: Vec<char> = a.paras.iter().flat_map(|p| p.runs.iter().flat_map(|r| r.text.chars())).collect();
        !a.label && a.paras.len() <= 3 && p.marker.is_none() && tall(p) >= max * 0.95 && (tall(p) > usual * 1.15 || few) && p.base < page.height * 0.62 && a.paras.iter().map(|p| p.lines).sum::<usize>() <= 4 && (3..=200).contains(&letters.len()) && letters.iter().any(|c| c.is_alphabetic())
    };
    let first = areas.iter().enumerate().filter(|(_, a)| fits(a)).min_by(|a, b| a.1.paras[0].base.total_cmp(&b.1.paras[0].base)).map(|x| x.0);
    if let Some(i) = first {
        areas[i].title = true;
    }
}

/* ---------------------------------------------------------------- écriture */

/// Des points de la page aux points de la diapositive.
#[derive(Clone, Copy)]
struct Scale {
    k: f32,
    dx: f32,
    dy: f32,
}

impl Scale {
    fn x(&self, v: f32) -> i64 {
        emu(self.dx + v * self.k)
    }
    fn y(&self, v: f32) -> i64 {
        emu(self.dy + v * self.k)
    }
    fn long(&self, v: f32) -> i64 {
        emu(v * self.k)
    }
}

struct Writer<'a> {
    faces: &'a [Face],
    /// Polices du thème : titres, textes.
    fonts: (String, String),
    media: Vec<(String, Vec<u8>)>,
    /// Diapositive de chaque page exportée.
    slides: HashMap<i32, usize>,
    /// Places des numéros de page, et celui de la diapositive en cours.
    numbers: HashSet<Spot>,
    number: Option<String>,
    /// Diapositive en cours.
    current: usize,
    links: Links,
    at: Scale,
    next: u32,
    chars: usize,
}

/// Où un texte est écrit : ce qui y est déjà dit de sa police.
#[derive(Clone, Copy, PartialEq)]
enum Place {
    Title,
    Body,
}

fn rgb((c, alpha): ([u8; 3], u8)) -> String {
    if alpha == 255 { format!("<a:solidFill><a:srgbClr val=\"{}\"/></a:solidFill>", hex(c)) } else { format!("<a:solidFill><a:srgbClr val=\"{}\"><a:alpha val=\"{}\"/></a:srgbClr></a:solidFill>", hex(c), u32::from(alpha) * 100_000 / 255) }
}

/// Taille en centièmes de point ; une taille ronde écrite 32,04 dans le PDF redevient ronde.
fn points(size: f32) -> i32 {
    let near = (size * 2.0).round() / 2.0;
    let size = if (size - near).abs() < 0.08 { near } else { (size * 10.0).round() / 10.0 };
    ((size * 100.0).round() as i32).clamp(100, 400_000)
}

/// Paragraphe prêt à écrire : hauteur de ses lignes, espace avant.
struct Step {
    line: f32,
    before: f32,
}

/// Hauteurs de ligne et espaces qui remettent chaque ligne de base à sa place ; haut et bas du texte.
fn steps(paras: &[Para], faces: &[Face]) -> (Vec<Step>, f32, f32) {
    let mut out: Vec<Step> = Vec::new();
    let mut top = 0.0;
    let mut pen = 0.0;
    for (i, p) in paras.iter().enumerate() {
        let simple = tall(p) * LINE;
        let line = if p.lines > 1 {
            p.pitch
        } else {
            let up = i.checked_sub(1).map_or(f32::MAX, |k| p.base - last_base(&paras[k]));
            let down = paras.get(i + 1).map_or(f32::MAX, |n| n.base - p.base);
            simple.min(up).min(down).max(simple * 0.6)
        };
        let drop = drop(above(p, faces), simple, line);
        if i == 0 {
            top = p.base - drop;
            pen = top;
        }
        let before = (p.base - drop - pen).max(0.0);
        pen += before + line * p.lines.max(1) as f32;
        out.push(Step { line, before });
    }
    (out, top, pen)
}

impl Writer<'_> {
    fn id(&mut self) -> u32 {
        self.next += 1;
        self.next
    }

    fn rpr(&mut self, tag: &str, text: &str, s: &Style, more: f32, place: Place) -> String {
        let f = &self.faces[s.face];
        let mut x = format!("<a:{tag} sz=\"{}\"", points(s.size * self.at.k));
        if f.bold {
            x += " b=\"1\"";
        }
        if f.italic {
            x += " i=\"1\"";
        }
        if s.underline {
            x += " u=\"sng\"";
        }
        if s.strike {
            x += " strike=\"sngStrike\"";
        }
        if f.caps {
            x += " cap=\"all\"";
        }
        // Une police plus étroite ou plus large que l'originale : l'écart entre les lettres le rattrape.
        let mean = |f: &Face| {
            let w: Vec<f32> = text.chars().filter_map(|c| f.advance(c)).collect();
            if w.is_empty() { 0.0 } else { w.iter().sum::<f32>() / w.len() as f32 / f.scale }
        };
        let gap = s.spacing + more + if f.scale != 1.0 { mean(f) * (f.scale - 1.0) * s.size } else { 0.0 };
        let spc = (gap * self.at.k * 100.0).round() as i32;
        if spc != 0 {
            let _ = write!(x, " spc=\"{}\"", spc.clamp(-40_000, 40_000));
        }
        match s.raise {
            1 => x += " baseline=\"30000\"",
            -1 => x += " baseline=\"-25000\"",
            _ => {}
        }
        x += ">";
        // Le noir est celui du thème.
        if s.color != [0; 3] {
            x += &rgb((s.color, 255));
        }
        let n = escape(&f.family);
        let known = if place == Place::Title { &self.fonts.0 } else { &self.fonts.1 };
        if f.family != *known {
            let _ = write!(x, "<a:latin typeface=\"{n}\"/>");
        }
        if text.chars().any(ideograph) {
            let _ = write!(x, "<a:ea typeface=\"{n}\"/>");
        }
        if text.chars().any(right_to_left) {
            let _ = write!(x, "<a:cs typeface=\"{n}\"/>");
        }
        if matches!(f.family.as_str(), "Symbol" | "Wingdings" | "Wingdings 2" | "Wingdings 3" | "Webdings") {
            let _ = write!(x, "<a:sym typeface=\"{n}\" charset=\"2\"/>");
        }
        let link = match &s.link {
            Some(Target::Uri(u)) => Some((self.links.id("hyperlink", u, true), "")),
            Some(Target::Page(p)) => self.slides.get(p).copied().map(|i| (self.links.id("slide", &format!("slide{}.xml", i + 1), false), " action=\"ppaction://hlinksldjump\"")),
            None => None,
        };
        if let Some((id, action)) = link {
            // Le lien garde la couleur de son texte.
            let _ = write!(x, "<a:hlinkClick r:id=\"{id}\"{action}><a:extLst><a:ext uri=\"{{A12FA001-AC4F-418D-AE19-62706E023703}}\"><ahyp:hlinkClr xmlns:ahyp=\"http://schemas.microsoft.com/office/drawing/2018/hyperlinkcolor\" val=\"tx\"/></a:ext></a:extLst></a:hlinkClick>");
        }
        x + &format!("</a:{tag}>")
    }

    fn runs(&mut self, runs: &[Run], more: f32, place: Place, mut number: Option<String>) -> String {
        let mut out = String::new();
        for r in runs {
            self.chars += r.text.trim().chars().count();
            let props = self.rpr("rPr", &r.text, &r.style, more, place);
            let text = |t: &str| if t.is_empty() { String::new() } else { format!("<a:r>{props}<a:t>{}</a:t></a:r>", escape_tabs(t)) };
            match number.take_if(|n| r.text.contains(n.as_str())) {
                Some(n) => {
                    let (a, b) = r.text.split_once(n.as_str()).unwrap();
                    let _ = write!(out, "{}<a:fld id=\"{{5B2F9C1E-6A53-4B0B-9A5C-0D1F0E4C7A11}}\" type=\"slidenum\">{props}<a:t>{}</a:t></a:fld>{}", text(a), escape(&n), text(b));
                }
                None => out += &text(&r.text),
            }
        }
        out
    }

    /// Puce ou numéro ; `from` : premier numéro de la suite.
    fn bullet(&mut self, m: &Marker, p: &Para, from: Option<u32>) -> Option<String> {
        let text = plain(&m.runs);
        let text = text.trim();
        let (s, t) = (&m.runs[0].style, &p.runs[0].style);
        let mut x = String::new();
        if s.color != t.color {
            let _ = write!(x, "<a:buClr><a:srgbClr val=\"{}\"/></a:buClr>", hex(s.color));
        }
        let size = s.size / t.size;
        if (size - 1.0).abs() > 0.08 {
            let _ = write!(x, "<a:buSzPct val=\"{}\"/>", ((size * 100.0).round() as i32 * 1000).clamp(25_000, 400_000));
        }
        let family = escape(&self.faces[s.face].family);
        if let Some(b) = bullet_char(text) {
            let _ = write!(x, "<a:buFont typeface=\"Arial\"/><a:buChar char=\"{}\"/>", escape(b));
        } else if let Some((form, n)) = numbered(text) {
            let _ = write!(x, "<a:buFont typeface=\"{family}\"/><a:buAutoNum type=\"{form}\"");
            let n = from.unwrap_or(n);
            if n != 1 {
                let _ = write!(x, " startAt=\"{n}\"");
            }
            x += "/>";
        } else {
            let c = text.chars().next().filter(|c| text.chars().count() == 1 && !c.is_alphanumeric())?;
            let _ = write!(x, "<a:buFont typeface=\"{family}\"/><a:buChar char=\"{}\"/>", escape(&c.to_string()));
        }
        Some(x)
    }

    /// Paragraphes d'une zone ou d'une case. `x` : bord gauche du texte, `room` : largeur disponible.
    fn paras(&mut self, paras: &[Para], steps: &[Step], x: f32, room: f32, place: Place) -> String {
        let mut levels: Vec<f32> = Vec::new();
        for p in paras.iter().filter(|p| p.marker.is_some()) {
            if !levels.iter().any(|l| (l - start(p)).abs() < 4.0) {
                levels.push(start(p));
            }
        }
        levels.sort_by(f32::total_cmp);
        let level = |p: &Para| levels.iter().rposition(|l| *l < start(p) + 4.0).unwrap_or(0).min(8);
        // Numéros qui se suivent : même premier numéro, PowerPoint compte le reste.
        let mut firsts: Vec<Option<u32>> = vec![None; paras.len()];
        for i in 0..paras.len() {
            let of = |k: usize| paras[k].marker.as_ref().filter(|m| bullet_char(&plain(&m.runs)).is_none()).and_then(|m| numbered(plain(&m.runs).trim()));
            let Some((form, n)) = of(i) else { continue };
            let last = (0..i).rev().find(|k| level(&paras[*k]) <= level(&paras[i]));
            firsts[i] = last.filter(|k| level(&paras[*k]) == level(&paras[i])).filter(|k| of(*k).is_some_and(|(f, m)| f == form && m + 1 == n)).map_or(Some(n), |k| firsts[k]);
        }
        let mut out = String::new();
        for (i, (p, s)) in paras.iter().zip(steps).enumerate() {
            let mut more = 0.0;
            let mine = room - if matches!(p.align, Align::Left | Align::Justify) { p.left - x } else { 0.0 };
            if misses(p, self.faces, mine, 0.0) > 0 {
                more = (1..=8).flat_map(|k| [-0.05 * k as f32, 0.05 * k as f32]).find(|m| misses(p, self.faces, mine, *m) == 0).unwrap_or(0.0);
            }
            // Ligne seule trop large pour sa case : ses lettres se serrent un peu.
            let wide = width(p, self.faces);
            if p.lines == 1 && p.tabs.is_empty() && wide > mine - 0.3 {
                more = ((mine - 0.5 - wide) / p.runs.iter().map(|r| r.text.chars().count()).sum::<usize>().max(1) as f32).max(-tall(p) * 0.08);
            }
            let bullet = p.marker.as_ref().and_then(|m| self.bullet(m, p, firsts[i]));
            let mut runs = p.runs.clone();
            let left = !p.rtl && matches!(p.align, Align::Left | Align::Justify);
            let (mut margin, mut indent) = if left { (p.left - x, p.indent) } else { (0.0, 0.0) };
            if let Some(m) = &p.marker {
                indent = m.x - p.left;
                if bullet.is_none() {
                    let mut all = m.runs.clone();
                    all.push(Run { text: "\t".into(), style: Style { underline: false, link: None, ..p.runs[0].style.clone() } });
                    all.append(&mut runs);
                    runs = all;
                }
            }
            margin = margin.max(0.0);
            indent = indent.max(-margin);
            // Contrairement à Word, « à droite » veut dire à droite même en arabe.
            let align = match p.align {
                Align::Center => " algn=\"ctr\"",
                Align::Justify => " algn=\"just\"",
                Align::Right => " algn=\"r\"",
                Align::Left => " algn=\"l\"",
            };
            let deep = level(p);
            let lvl = if deep > 0 { format!(" lvl=\"{deep}\"") } else { String::new() };
            let rtl = if p.rtl { " rtl=\"1\"" } else { "" };
            let _ = write!(out, "<a:p><a:pPr marL=\"{}\"{lvl} indent=\"{}\"{align}{rtl}>", self.at.long(margin), self.at.long(indent));
            let even = p.runs.iter().all(|r| r.style.raise != 0 || (r.style.size - tall(p)).abs() < 0.2);
            if p.lines > 1 && !even {
                let _ = write!(out, "<a:lnSpc><a:spcPts val=\"{}\"/></a:lnSpc>", (s.line * self.at.k * 100.0).round() as i32);
            } else {
                let _ = write!(out, "<a:lnSpc><a:spcPct val=\"{}\"/></a:lnSpc>", (s.line / (tall(p) * LINE) * 100_000.0).round() as i32);
            }
            let _ = write!(out, "<a:spcBef><a:spcPts val=\"{}\"/></a:spcBef><a:spcAft><a:spcPts val=\"0\"/></a:spcAft>", if i == 0 { 0 } else { (s.before * self.at.k * 100.0).round().min(158_400.0) as i32 });
            out += bullet.as_deref().unwrap_or("<a:buNone/>");
            let mut tabs: Vec<(f32, &str)> = p.tabs.iter().map(|(at, stop)| (at - x, if *stop == Stop::Left { "l" } else { "r" })).collect();
            if p.marker.is_some() && bullet.is_none() {
                tabs.insert(0, (margin, "l"));
            }
            if !tabs.is_empty() {
                out += "<a:tabLst>";
                for (at, kind) in tabs {
                    let _ = write!(out, "<a:tab pos=\"{}\" algn=\"{kind}\"/>", self.at.long(at.max(0.0)));
                }
                out += "</a:tabLst>";
            }
            out += "</a:pPr>";
                    let number = self.number.clone().filter(|_| self.numbers.contains(&(self.current, p.base.to_bits(), p.ink.x0.to_bits())));
            out += &self.runs(&runs, more, place, number);
            let last = Style { underline: false, strike: false, raise: 0, spacing: 0.0, link: None, ..p.runs[p.runs.len() - 1].style.clone() };
            out += &self.rpr("endParaRPr", "", &last, 0.0, place);
            out += "</a:p>";
        }
        out
    }

    /// Zone de texte à sa place. Une ligne seule n'est pas coupée ; un bloc garde la largeur qui coupe ses
    /// lignes aux mêmes endroits.
    fn area(&mut self, a: &Area, paper: f32) -> String {
        let faces = self.faces;
        let paras = &a.paras;
        let (steps, top, bottom) = steps(paras, faces);
        let flat = |p: &Para| width(p, faces) * 1.04 + 2.0;
        let several = paras.iter().any(|p| p.lines > 1);
        let single = !several && paras.len() == 1 && !a.title && paras[0].tabs.is_empty();
        let align = if paras[0].align == Align::Justify { Align::Left } else { paras[0].align };
        let list: Vec<&Para> = paras.iter().collect();
        let (x0, room) = match align {
            Align::Left => {
                let x = paras.iter().map(start).fold(f32::MAX, f32::min);
                let lone = paras.iter().filter(|p| p.lines == 1).map(|p| p.left - x + p.indent.max(0.0) + if p.tabs.is_empty() { flat(p) } else { p.tabs.last().unwrap().0 - p.left + 1.0 }).fold(0.0, f32::max);
                let wide = if several { best_width(&list, faces, x, a.column - x).1 } else if single { 0.0 } else { (a.column - x).min(paper - x) };
                (x, wide.max(lone))
            }
            side => {
                let lone = paras.iter().filter(|p| p.lines == 1).map(flat).fold(0.0, f32::max);
                let room = if several { best_width(&list, faces, 0.0, paras[0].right - paras[0].left).1.max(lone) } else { lone };
                if side == Align::Right { (paras[0].right - room, room) } else { ((paras[0].left + paras[0].right - room) / 2.0, room) }
            }
        };
        let place = if a.title { Place::Title } else { Place::Body };
        let text = self.paras(paras, &steps, x0, room, place);
        let id = self.id();
        let (name, kind) = if a.title { ("Title", "<p:cNvSpPr><a:spLocks noGrp=\"1\"/></p:cNvSpPr><p:nvPr><p:ph type=\"title\"/></p:nvPr>") } else { ("Text", "<p:cNvSpPr txBox=\"1\"/><p:nvPr/>") };
        let at = self.at;
        format!(
            "<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"{name} {id}\"/>{kind}</p:nvSpPr><p:spPr><a:xfrm><a:off x=\"{}\" y=\"{}\"/><a:ext cx=\"{}\" cy=\"{}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom><a:noFill/></p:spPr><p:txBody><a:bodyPr wrap=\"{}\" lIns=\"0\" tIns=\"0\" rIns=\"0\" bIns=\"0\" anchor=\"t\">{}</a:bodyPr><a:lstStyle/>{text}</p:txBody></p:sp>",
            at.x(x0),
            at.y(top),
            at.long(room).max(1),
            at.long(bottom - top).max(1),
            if single { "none" } else { "square" },
            if a.title { "<a:noAutofit/>" } else { "<a:spAutoFit/>" },
        )
    }

    /// Texte de travers : une zone tournée autour de son centre.
    fn tilted(&mut self, t: &Tilted) -> String {
        let size = t.runs.iter().map(|r| r.style.size).fold(1.0, f32::max);
        let high = size * LINE;
        let base = t.runs.iter().map(|r| self.faces[r.style.face].rise * r.style.size * LINE).fold(0.0, f32::max);
        let wide = t.runs.iter().flat_map(|r| r.text.chars().map(|c| advance(c, &r.style, self.faces))).sum::<f32>().max(1.0);
        let (sin, cos) = t.angle.to_radians().sin_cos();
        // Du départ de la ligne de base au centre de la zone, le long puis en travers.
        let (u, v) = (wide / 2.0, high / 2.0 - base);
        let (cx, cy) = (t.at.0 + cos * u - sin * v, t.at.1 + sin * u + cos * v);
        let turn = (f64::from(t.angle.rem_euclid(360.0)) * 60_000.0).round() as i64;
        let runs = self.runs(&t.runs, 0.0, Place::Body, None);
        let id = self.id();
        let at = self.at;
        format!(
            "<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"Text {id}\"/><p:cNvSpPr txBox=\"1\"/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm rot=\"{turn}\"><a:off x=\"{}\" y=\"{}\"/><a:ext cx=\"{}\" cy=\"{}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom><a:noFill/></p:spPr><p:txBody><a:bodyPr wrap=\"none\" lIns=\"0\" tIns=\"0\" rIns=\"0\" bIns=\"0\" anchor=\"t\"><a:noAutofit/></a:bodyPr><a:lstStyle/><a:p><a:pPr algn=\"l\"/>{runs}</a:p></p:txBody></p:sp>",
            at.x(cx - wide / 2.0),
            at.y(cy - high / 2.0),
            at.long(wide),
            at.long(high),
        )
    }

    fn table(&mut self, t: &Table) -> String {
        let (rows, cols) = (t.ys.len() - 1, t.xs.len() - 1);
        let at = self.at;
        let mut x = String::from("<a:tbl><a:tblPr firstRow=\"1\"/><a:tblGrid>");
        for w in t.xs.windows(2) {
            let _ = write!(x, "<a:gridCol w=\"{}\"/>", at.long(w[1] - w[0]).max(1));
        }
        x += "</a:tblGrid>";
        for r in 0..rows {
            let _ = write!(x, "<a:tr h=\"{}\">", at.long(t.ys[r + 1] - t.ys[r]).max(1));
            for c in 0..cols {
                match t.cells.iter().find(|k| (k.row..k.row + k.rows).contains(&r) && (k.col..k.col + k.cols).contains(&c)) {
                    Some(k) => x += &self.cell(k, r, c),
                    None => x += "<a:tc><a:txBody><a:bodyPr/><a:lstStyle/><a:p><a:endParaRPr sz=\"100\"/></a:p></a:txBody><a:tcPr marL=\"0\" marR=\"0\" marT=\"0\" marB=\"0\"/></a:tc>",
                }
            }
            x += "</a:tr>";
        }
        x += "</a:tbl>";
        let id = self.id();
        format!(
            "<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"{id}\" name=\"Table {id}\"/><p:cNvGraphicFramePr><a:graphicFrameLocks noGrp=\"1\"/></p:cNvGraphicFramePr><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"{}\" y=\"{}\"/><a:ext cx=\"{}\" cy=\"{}\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\">{x}</a:graphicData></a:graphic></p:graphicFrame>",
            at.x(t.xs[0]),
            at.y(t.ys[0]),
            at.long(t.xs[cols] - t.xs[0]),
            at.long(t.ys[rows] - t.ys[0]),
        )
    }

    /// Case, ou la place qu'une case réunie occupe dans la rangée `r`, colonne `c`.
    fn cell(&mut self, k: &Cell, r: usize, c: usize) -> String {
        let mut open = String::from("<a:tc");
        if k.rows > 1 && r == k.row {
            let _ = write!(open, " rowSpan=\"{}\"", k.rows);
        }
        if k.cols > 1 && c == k.col {
            let _ = write!(open, " gridSpan=\"{}\"", k.cols);
        }
        if c > k.col {
            open += " hMerge=\"1\"";
        }
        if r > k.row {
            open += " vMerge=\"1\"";
        }
        let mut paras = Vec::new();
        if (r, c) == (k.row, k.col) {
            flat(&k.items, &mut paras);
            paras.sort_by(|a, b| a.base.total_cmp(&b.base));
        }
        let box_ = k.rect;
        // Nombres serrés contre le bord droit, titres au milieu de la case : l'alignement se voit aux marges.
        for p in paras.iter_mut().filter(|p| p.lines == 1 && p.align == Align::Left && p.tabs.is_empty() && p.marker.is_none() && !p.rtl) {
            let (l, r) = (p.ink.x0 - box_.x0, box_.x1 - p.ink.x1);
            if (l - r).abs() < 1.5 && l > tall(p) {
                (p.align, p.left, p.right, p.indent) = (Align::Center, box_.x0, box_.x1, 0.0);
            } else if r > -1.0 && r < tall(p) * 1.2 && l > r + 3.0 {
                (p.align, p.left, p.right, p.indent) = (Align::Right, box_.x0, p.ink.x1, 0.0);
            }
        }
        let (mut left, mut right, mut top) = (0.0, 0.0, 0.0);
        let mut body = String::from("<a:p><a:endParaRPr sz=\"100\"/></a:p>");
        if !paras.is_empty() {
            let (mut steps, y0, y1) = steps(&paras, self.faces);
            let high = y1 - y0;
            // Une rangée grandit si son texte n'y tient pas : il se serre plutôt.
            top = (y0 - box_.y0).min(box_.h() - high).max(0.0);
            if high > box_.h() {
                let k = (box_.h() / high).max(0.75);
                steps.iter_mut().for_each(|s| (s.line, s.before) = (s.line * k, s.before * k));
            }
            let is = |p: &&Para, a: Align| p.align == a || a == Align::Left && p.align == Align::Justify;
            let list: Vec<&Para> = paras.iter().collect();
            let lefts = paras.iter().filter(|p| is(p, Align::Left)).map(start).fold(f32::MAX, f32::min);
            if lefts < f32::MAX {
                left = (lefts - box_.x0).max(0.0);
            }
            let rights = paras.iter().filter(|p| is(p, Align::Right)).map(|p| p.right).fold(f32::MIN, f32::max);
            if rights > f32::MIN {
                right = (box_.x1 - rights).max(0.0);
            }
            if paras.iter().all(|p| is(&p, Align::Center)) {
                let d = (paras[0].left + paras[0].right) / 2.0 - box_.mid().0;
                (left, right) = ((2.0 * d).max(0.0), (-2.0 * d).max(0.0));
            }
            if paras.iter().any(|p| p.lines > 1) {
                let room = box_.w() - left - right;
                let (_, w) = best_width(&list, self.faces, box_.x0 + left, room);
                let spare = (room - w).max(0.0);
                match list[0].align {
                    Align::Center => (left, right) = (left + spare / 2.0, right + spare / 2.0),
                    Align::Right => left += spare,
                    _ => right += spare,
                }
            }
            // Ligne seule plus large que ce qui reste : elle prend les marges.
            let need = paras.iter().filter(|p| p.lines == 1).map(|p| width(p, self.faces) + 1.0 + if is(&p, Align::Left) { p.left - lefts } else { 0.0 }).fold(0.0, f32::max);
            let short = need - (box_.w() - left - right);
            if short > 0.0 && lefts == f32::MAX {
                left = (left - short).max(0.0);
            } else if short > 0.0 {
                right = (right - short).max(0.0);
            }
            // PowerPoint élargirait la première des colonnes réunies pour y loger une grande marge.
            if k.cols > 1 && lefts < f32::MAX {
                left = 0.0;
            }
            body = self.paras(&paras, &steps, box_.x0 + left, box_.w() - left - right, Place::Body);
        }
        let mut x = format!("{open}><a:txBody><a:bodyPr/><a:lstStyle/>{body}</a:txBody><a:tcPr marL=\"{}\" marR=\"{}\" marT=\"{}\" marB=\"0\">", self.at.long(left), self.at.long(right), self.at.long(top));
        for (tag, b) in [("lnL", &k.borders[1]), ("lnR", &k.borders[3]), ("lnT", &k.borders[0]), ("lnB", &k.borders[2])] {
            x += &self.border(tag, b);
        }
        x += &k.fill.map_or("<a:noFill/>".into(), |c| rgb((c, 255)));
        x + "</a:tcPr></a:tc>"
    }

    fn border(&self, tag: &str, b: &Border) -> String {
        let Some((width, color, kind)) = b else { return format!("<a:{tag} w=\"0\"><a:noFill/></a:{tag}>") };
        let (compound, dash) = match kind {
            Stroke::Double => (" cmpd=\"dbl\"", "solid"),
            Stroke::Dotted => ("", "sysDot"),
            Stroke::Plain => ("", "solid"),
        };
        format!("<a:{tag} w=\"{}\"{compound}>{}<a:prstDash val=\"{dash}\"/></a:{tag}>", self.at.long(*width).max(3175), rgb((*color, 255)))
    }

    fn line(&self, l: &Option<Pencil>) -> String {
        let Some(l) = l else { return "<a:ln><a:noFill/></a:ln>".into() };
        let cap = ["flat", "rnd", "sq"][l.cap.clamp(0, 2) as usize];
        let mut x = format!("<a:ln w=\"{}\" cap=\"{cap}\">{}", self.at.long(l.width).max(3175), rgb((l.color, l.alpha)));
        if !l.dash.is_empty() {
            // Un nombre impair de longueurs se répète, traits et blancs échangés.
            let all: Vec<f32> = if l.dash.len() % 2 == 1 { l.dash.repeat(2) } else { l.dash.clone() };
            x += "<a:custDash>";
            for d in all.chunks(2) {
                let of = |v: f32| ((v / l.width * 100_000.0).round() as i64).clamp(1000, 100_000_000);
                let _ = write!(x, "<a:ds d=\"{}\" sp=\"{}\"/>", of(d[0]), of(d[1]));
            }
            x += "</a:custDash>";
        }
        x + "<a:miter lim=\"800000\"/></a:ln>"
    }

    fn shape(&mut self, s: &Shape) -> String {
        let at = self.at;
        let id = self.id();
        let (x, y) = (at.x(s.rect.x0), at.y(s.rect.y0));
        let (w, h) = (at.long(s.rect.w()), at.long(s.rect.h()));
        let line = self.line(&s.line);
        if let ([Seg::Move(ax, ay), Seg::Line(bx, by)], Some(_)) = (&s.path[..], &s.line) {
            let flip = if (bx - ax) * (by - ay) < 0.0 { " flipV=\"1\"" } else { "" };
            return format!("<p:cxnSp><p:nvCxnSpPr><p:cNvPr id=\"{id}\" name=\"Line {id}\"/><p:cNvCxnSpPr/><p:nvPr/></p:nvCxnSpPr><p:spPr><a:xfrm{flip}><a:off x=\"{x}\" y=\"{y}\"/><a:ext cx=\"{w}\" cy=\"{h}\"/></a:xfrm><a:prstGeom prst=\"line\"><a:avLst/></a:prstGeom>{line}</p:spPr></p:cxnSp>");
        }
        let form = match known_form(s) {
            Some(name) => format!("<a:prstGeom prst=\"{name}\"><a:avLst/></a:prstGeom>"),
            None => {
                let mut g = format!("<a:custGeom><a:avLst/><a:gdLst/><a:ahLst/><a:cxnLst/><a:rect l=\"0\" t=\"0\" r=\"r\" b=\"b\"/><a:pathLst><a:path w=\"{}\" h=\"{}\">", w.max(1), h.max(1));
                let pt = |g: &mut String, px: f32, py: f32| {
                    let _ = write!(g, "<a:pt x=\"{}\" y=\"{}\"/>", at.long(px - s.rect.x0), at.long(py - s.rect.y0));
                };
                for seg in &s.path {
                    match seg {
                        Seg::Move(px, py) => {
                            g += "<a:moveTo>";
                            pt(&mut g, *px, *py);
                            g += "</a:moveTo>";
                        }
                        Seg::Line(px, py) => {
                            g += "<a:lnTo>";
                            pt(&mut g, *px, *py);
                            g += "</a:lnTo>";
                        }
                        Seg::Curve(c) => {
                            g += "<a:cubicBezTo>";
                            c.chunks(2).for_each(|p| pt(&mut g, p[0], p[1]));
                            g += "</a:cubicBezTo>";
                        }
                        Seg::Close => g += "<a:close/>",
                    }
                }
                g + "</a:path></a:pathLst></a:custGeom>"
            }
        };
        let fill = s.fill.map_or("<a:noFill/>".into(), rgb);
        format!("<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"Shape {id}\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"{x}\" y=\"{y}\"/><a:ext cx=\"{w}\" cy=\"{h}\"/></a:xfrm>{form}{fill}{line}</p:spPr></p:sp>")
    }

    /// Range une image parmi les fichiers ; rend le lien de la diapositive vers elle.
    fn stored(&mut self, p: &Picture) -> String {
        let name = format!("media/{}.{}", hashed(&p.bytes), if p.jpeg { "jpeg" } else { "png" });
        if !self.media.iter().any(|m| m.0 == name) {
            self.media.push((name.clone(), p.bytes.clone()));
        }
        self.links.id("image", &format!("../{name}"), false)
    }

    fn picture(&mut self, p: &Picture) -> String {
        if !p.shapes.is_empty() {
            return p.shapes.iter().map(|s| self.shape(s)).collect();
        }
        let (rel, id, at) = (self.stored(p), self.id(), self.at);
        format!(
            "<p:pic><p:nvPicPr><p:cNvPr id=\"{id}\" name=\"Image {id}\" descr=\"{}\"/><p:cNvPicPr><a:picLocks noChangeAspect=\"1\"/></p:cNvPicPr><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed=\"{rel}\"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm><a:off x=\"{}\" y=\"{}\"/><a:ext cx=\"{}\" cy=\"{}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr></p:pic>",
            escape(&p.alt),
            at.x(p.rect.x0),
            at.y(p.rect.y0),
            at.long(p.rect.w()).max(1),
            at.long(p.rect.h()).max(1),
        )
    }

    /// Dessins et images : ce qui forme un même dessin est groupé, et se déplace d'un bloc.
    fn pictures(&mut self, list: &[Picture]) -> String {
        let mut out = String::new();
        let mut i = 0;
        while i < list.len() {
            let group = list[i].group;
            let end = if group == 0 { i + 1 } else { (i..list.len()).find(|k| list[*k].group != group).unwrap_or(list.len()) };
            let mine = &list[i..end];
            if mine.iter().map(|p| p.shapes.len().max(1)).sum::<usize>() == 1 {
                out += &self.picture(&mine[0]);
            } else {
                let r = mine.iter().map(|p| p.rect).reduce(|a, b| R { x0: a.x0.min(b.x0), y0: a.y0.min(b.y0), x1: a.x1.max(b.x1), y1: a.y1.max(b.y1) }).unwrap();
                let id = self.id();
                let at = self.at;
                let (x, y, w, h) = (at.x(r.x0), at.y(r.y0), at.long(r.w()).max(1), at.long(r.h()).max(1));
                let inner: String = mine.iter().map(|p| self.picture(p)).collect();
                let _ = write!(out, "<p:grpSp><p:nvGrpSpPr><p:cNvPr id=\"{id}\" name=\"Group {id}\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x=\"{x}\" y=\"{y}\"/><a:ext cx=\"{w}\" cy=\"{h}\"/><a:chOff x=\"{x}\" y=\"{y}\"/><a:chExt cx=\"{w}\" cy=\"{h}\"/></a:xfrm></p:grpSpPr>{inner}</p:grpSp>");
            }
            i = end;
        }
        out
    }

    /// Fond de la diapositive : l'aplat ou l'image qui couvre toute la page, sous le reste.
    fn background(&mut self, page: &Page, list: &mut Vec<Picture>, written: bool) -> String {
        let whole = |r: &R| r.x0 < 1.0 && r.y0 < 1.0 && r.x1 > page.width - 1.0 && r.y1 > page.height - 1.0;
        let mut out = String::new();
        while let Some(p) = list.first().filter(|p| whole(&p.rect) && self.at.dx == 0.0 && self.at.dy == 0.0) {
            out = match &p.shapes[..] {
                [] if written && (p.jpeg || out.is_empty()) => {
                    let rel = self.stored(&p.clone());
                    format!("<p:bg><p:bgPr><a:blipFill><a:blip r:embed=\"{rel}\"/><a:stretch><a:fillRect/></a:stretch></a:blipFill><a:effectLst/></p:bgPr></p:bg>")
                }
                [s] if s.line.is_none() && known_form(s) == Some("rect") && s.fill.is_some_and(|f| f.1 == 255) => format!("<p:bg><p:bgPr>{}<a:effectLst/></p:bgPr></p:bg>", rgb(s.fill.unwrap())),
                _ => break,
            };
            list.remove(0);
        }
        out
    }
}

/// Paragraphes d'une case, sans ses tableaux de mise en page.
fn flat(items: &[Item], out: &mut Vec<Para>) {
    for i in items {
        match i {
            Item::Para(p) if p.runs.iter().any(|r| !r.text.trim().is_empty()) => out.push(p.clone()),
            Item::Table(t) => t.cells.iter().for_each(|c| flat(&c.items, out)),
            _ => {}
        }
    }
}

/// Images des cases : un tableau de PowerPoint n'en contient pas, elles sont posées dessus.
fn inner_pictures(t: &Table, out: &mut Vec<Picture>) {
    for i in t.cells.iter().flat_map(|c| &c.items) {
        match i {
            Item::Picture(p) => out.push(p.clone()),
            Item::Table(t) => inner_pictures(t, out),
            Item::Para(_) => {}
        }
    }
}

/// Rectangle ou ellipse : PowerPoint a les siens, plus commodes à retoucher.
fn known_form(s: &Shape) -> Option<&'static str> {
    let r = &s.rect;
    let near = |a: f32, b: f32| (a - b).abs() < 0.15;
    let corner = |x: f32, y: f32| (near(x, r.x0) || near(x, r.x1)) && (near(y, r.y0) || near(y, r.y1));
    let path: Vec<&Seg> = s.path.iter().filter(|p| **p != Seg::Close).collect();
    let closed = s.fill.is_some() || s.path.len() > path.len();
    let ends: Vec<(f32, f32)> = path.iter().map(|p| match p {
        Seg::Move(x, y) | Seg::Line(x, y) => (*x, *y),
        Seg::Curve(c) => (c[4], c[5]),
        Seg::Close => (0.0, 0.0),
    }).collect();
    let once = path.iter().filter(|p| matches!(p, Seg::Move(..))).count() == 1;
    if !once || !closed {
        return None;
    }
    if path[1..].iter().all(|p| matches!(p, Seg::Line(..))) {
        let four = ends.len() == 4 || ends.len() == 5 && near(ends[0].0, ends[4].0) && near(ends[0].1, ends[4].1);
        let turns = ends.windows(2).all(|w| near(w[0].0, w[1].0) != near(w[0].1, w[1].1));
        return (four && turns && ends.iter().all(|e| corner(e.0, e.1))).then_some("rect");
    }
    let (cx, cy) = r.mid();
    let round = path.len() == 5 && path[1..].iter().all(|p| matches!(p, Seg::Curve(..)));
    let poles = ends.iter().all(|e| near(e.0, cx) && (near(e.1, r.y0) || near(e.1, r.y1)) || near(e.1, cy) && (near(e.0, r.x0) || near(e.0, r.x1)));
    // Des courbes d'ellipse : leurs points de contrôle sont à 55 % du rayon.
    let bent = path[1..].iter().zip(&ends).all(|(p, from)| match p {
        Seg::Curve(c) => {
            let d = (c[0] - from.0).abs() / (r.w() / 2.0) + (c[1] - from.1).abs() / (r.h() / 2.0);
            (d - 0.552).abs() < 0.03
        }
        _ => false,
    });
    (round && poles && bent).then_some("ellipse")
}

/// « 3) » : forme de la numérotation, valeur.
fn numbered(s: &str) -> Option<(&'static str, u32)> {
    let (a, form, n, b) = number(s)?;
    let form = match (form, a.as_str(), b.as_str()) {
        ("decimal", "", ".") => "arabicPeriod",
        ("decimal", "", ")") => "arabicParenR",
        ("decimal", "(", ")") => "arabicParenBoth",
        ("decimal", "", "") => "arabicPlain",
        ("lowerLetter", "", ".") => "alphaLcPeriod",
        ("lowerLetter", "", ")") => "alphaLcParenR",
        ("lowerLetter", "(", ")") => "alphaLcParenBoth",
        ("upperLetter", "", ".") => "alphaUcPeriod",
        ("upperLetter", "", ")") => "alphaUcParenR",
        ("upperLetter", "(", ")") => "alphaUcParenBoth",
        _ => return None,
    };
    Some((form, n))
}

/// Texte d'un morceau ; la tabulation s'y écrit telle quelle.
fn escape_tabs(s: &str) -> String {
    s.split('\t').map(escape).collect::<Vec<_>>().join("\t")
}

/// Police la plus employée par ces paragraphes.
fn favourite<'a>(paras: impl Iterator<Item = &'a Para>, faces: &[Face]) -> Option<String> {
    let mut seen: HashMap<&str, usize> = HashMap::new();
    for r in paras.flat_map(|p| &p.runs) {
        *seen.entry(&faces[r.style.face].family).or_default() += r.text.chars().count();
    }
    seen.into_iter().max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(a.0))).map(|x| x.0.to_string())
}

/// Place d'un numéro de page : diapositive, ligne de base, début.
type Spot = (usize, u32, u32);

/// Numéros de page écrits en haut ou en bas : leurs places, et le numéro de la première diapositive.
fn page_numbers(pages: &[Page]) -> (HashSet<Spot>, Vec<Option<String>>, i64) {
    let mut copy = pages.to_vec();
    let around = edges(&mut copy);
    let gaps: Vec<i64> = around.iter().enumerate().filter_map(|(i, a)| Some(a.1.as_ref()?.parse::<i64>().ok()? - i as i64)).collect();
    let Some(first) = gaps.first().copied().filter(|g| gaps.len() > 1 && (0..=9000).contains(g) && gaps.iter().all(|x| x == g)) else {
        return (HashSet::new(), vec![None; pages.len()], 1);
    };
    let mut spots = HashSet::new();
    for (i, (sides, number)) in around.iter().enumerate() {
        let Some(n) = number else { continue };
        for x in sides.iter().flat_map(|e| &e.items) {
            if let Item::Para(p) = x
                && plain(&p.runs).split(|c: char| !c.is_ascii_digit()).any(|w| w == n)
            {
                spots.insert((i, p.base.to_bits(), p.ink.x0.to_bits()));
            }
        }
    }
    (spots, around.into_iter().map(|a| a.1).collect(), first)
}

/* ---------------------------------------------------------------- fichier */

const EMPTY_TREE: &str = "<p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/><a:chOff x=\"0\" y=\"0\"/><a:chExt cx=\"0\" cy=\"0\"/></a:xfrm></p:grpSpPr>";

fn theme(fonts: &(String, String)) -> String {
    let color = |tag: &str, v: &str| format!("<a:{tag}><a:srgbClr val=\"{v}\"/></a:{tag}>");
    let colors: String = [("dk1", "000000"), ("lt1", "FFFFFF"), ("dk2", "44546A"), ("lt2", "E7E6E6"), ("accent1", "4472C4"), ("accent2", "ED7D31"), ("accent3", "A5A5A5"), ("accent4", "FFC000"), ("accent5", "5B9BD5"), ("accent6", "70AD47"), ("hlink", "0563C1"), ("folHlink", "954F72")].iter().map(|(t, v)| color(t, v)).collect();
    let font = |tag: &str, f: &str| format!("<a:{tag}><a:latin typeface=\"{}\"/><a:ea typeface=\"\"/><a:cs typeface=\"\"/></a:{tag}>", escape(f));
    let fill = "<a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill>";
    format!(
        "{HEAD}<a:theme xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" name=\"PDF\"><a:themeElements><a:clrScheme name=\"PDF\">{colors}</a:clrScheme><a:fontScheme name=\"PDF\">{}{}</a:fontScheme><a:fmtScheme name=\"PDF\"><a:fillStyleLst>{}</a:fillStyleLst><a:lnStyleLst>{}</a:lnStyleLst><a:effectStyleLst>{}</a:effectStyleLst><a:bgFillStyleLst>{}</a:bgFillStyleLst></a:fmtScheme></a:themeElements></a:theme>",
        font("majorFont", &fonts.0),
        font("minorFont", &fonts.1),
        fill.repeat(3),
        [6350, 12700, 19050].map(|w| format!("<a:ln w=\"{w}\">{fill}<a:prstDash val=\"solid\"/></a:ln>")).concat(),
        "<a:effectStyle><a:effectLst/></a:effectStyle>".repeat(3),
        fill.repeat(3)
    )
}

/// Emplacement vide d'un modèle.
fn holder(id: u32, kind: &str, r: [f32; 4], anchor: &str, name: &str) -> String {
    let [x, y, w, h] = r.map(emu);
    format!("<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"{0}\"/><p:cNvSpPr><a:spLocks noGrp=\"1\"/></p:cNvSpPr><p:nvPr><p:ph {kind}/></p:nvPr></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"{x}\" y=\"{y}\"/><a:ext cx=\"{w}\" cy=\"{h}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr anchor=\"{anchor}\"><a:normAutofit/></a:bodyPr><a:lstStyle/><a:p><a:r><a:rPr/><a:t>{0}</a:t></a:r></a:p></p:txBody></p:sp>", escape(name))
}

fn write(e: &mut Export, title: &str, o: &SlideOptions) -> Result<Vec<u8>> {
    let pages = std::mem::take(&mut e.pages);
    if e.faces.is_empty() {
        e.faces.push(Face { family: "Calibri".into(), bold: false, italic: false, caps: false, above: 0.95, height: 1.22, rise: 0.78, scale: 1.0, advances: Default::default() });
    }
    // Une présentation n'a qu'un format : celui de la plupart des pages.
    let same = |a: &Page, b: &Page| (a.width - b.width).abs() < 1.0 && (a.height - b.height).abs() < 1.0;
    let size = pages.iter().max_by_key(|p| pages.iter().filter(|q| same(p, q)).count()).map_or((960.0, 540.0), |p| (p.width, p.height));
    let fit = (SIDES.1 / size.0.max(size.1)).min(1.0).max(SIDES.0 / size.0.min(size.1).max(1.0));
    let (wide, high) = ((size.0 * fit).min(SIDES.1), (size.1 * fit).min(SIDES.1));

    let faces = std::mem::take(&mut e.faces);
    let mut contents: Vec<Content> = Vec::new();
    for page in &pages {
        let (max, usual) = sizes(page);
        let big = |p: &Para| tall(p) >= max * 0.95 && tall(p) > usual * 1.15;
        let mut c = Content::read(page, &faces, &big);
        mark_title(&mut c.areas, page, max, usual);
        // Le titre, les textes de haut en bas, puis les étiquettes.
        by_rows(&mut c.areas, 6.0, |a| (a.rect().y0, a.rect().x0));
        c.areas.sort_by_key(|a| (!a.title, a.label));
        let mut inside = Vec::new();
        c.tables.iter().for_each(|t| inner_pictures(t, &mut inside));
        // Sous le reste, dans l'ordre du dessin ; les images des cases, après leur tableau.
        let mut under = page.placed.clone();
        under.append(&mut c.pictures);
        c.pictures = under;
        contents.push(Content { frames: std::mem::take(&mut c.frames), ..c });
        contents.last_mut().unwrap().pictures.extend(inside.into_iter().map(|p| Picture { behind: false, group: usize::MAX, ..p }));
    }
    let all = |title: bool| contents.iter().flat_map(|c| &c.areas).filter(move |a| a.title == title).flat_map(|a| &a.paras);
    let body = favourite(all(false), &faces).or_else(|| favourite(all(true), &faces)).unwrap_or("Calibri".into());
    let fonts = (favourite(all(true), &faces).unwrap_or(body.clone()), body);
    let (numbers, number_of, first) = page_numbers(&pages);

    let mut w = Writer {
        faces: &faces,
        fonts: fonts.clone(),
        media: Vec::new(),
        slides: pages.iter().enumerate().map(|(i, p)| (p.index, i)).collect(),
        numbers,
        number: None,
        current: 0,
        links: Links::default(),
        at: Scale { k: 1.0, dx: 0.0, dy: 0.0 },
        next: 1,
        chars: 0,
    };
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    let (mut tables, mut drawn) = (0, 0);
    for (i, (page, mut c)) in pages.iter().zip(contents).enumerate() {
        let k = (wide / page.width).min(high / page.height);
        let off = |a: f32| if a < 0.75 { 0.0 } else { a / 2.0 };
        w.at = Scale { k, dx: off(wide - page.width * k), dy: off(high - page.height * k) };
        (w.current, w.number, w.next, w.links) = (i, number_of[i].clone(), 1, Links::default());
        let titled = c.areas.iter().any(|a| a.title);
        w.links.id("slideLayout", &format!("../slideLayouts/slideLayout{}.xml", if titled { 2 } else { 3 }), false);
        let over: Vec<Picture> = c.pictures.extract_if(.., |p| p.group == usize::MAX).map(|p| Picture { group: 0, ..p }).collect();
        drawn += c.pictures.len() + over.len();
        tables += c.tables.len();
        let bg = w.background(page, &mut c.pictures, !c.areas.is_empty());
        let mut tree = w.pictures(&c.pictures);
        for f in &c.frames {
            let r = f.rect;
            let square = vec![Seg::Move(r.x0, r.y0), Seg::Line(r.x1, r.y0), Seg::Line(r.x1, r.y1), Seg::Line(r.x0, r.y1), Seg::Close];
            let pen = |b: &(f32, [u8; 3], Stroke)| Pencil { width: b.0, color: b.1, alpha: 255, dash: if b.2 == Stroke::Dotted { vec![b.0, b.0] } else { Vec::new() }, cap: 0 };
            let around = f.borders.iter().all(|b| b.is_some() && *b == f.borders[0]);
            tree += &w.shape(&Shape { rect: r, path: square, fill: f.fill.map(|c| (c, 255)), line: f.borders[0].as_ref().filter(|_| around).map(pen) });
            let sides = [(r.x0, r.y0, r.x1, r.y0), (r.x0, r.y0, r.x0, r.y1), (r.x0, r.y1, r.x1, r.y1), (r.x1, r.y0, r.x1, r.y1)];
            for (b, (x0, y0, x1, y1)) in f.borders.iter().zip(sides).filter(|_| !around) {
                if let Some(b) = b {
                    tree += &w.shape(&Shape { rect: R { x0, y0, x1, y1 }, path: vec![Seg::Move(x0, y0), Seg::Line(x1, y1)], fill: None, line: Some(pen(b)) });
                }
            }
        }
        for t in &c.tables {
            tree += &w.table(t);
        }
        tree += &w.pictures(&over);
        for a in &c.areas {
            tree += &w.area(a, page.width);
        }
        for t in &page.tilted {
            tree += &w.tilted(t);
        }
        files.push((format!("ppt/slides/slide{}.xml", i + 1), format!("{HEAD}<p:sld {NS}><p:cSld>{bg}<p:spTree>{EMPTY_TREE}{tree}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>").into_bytes()));
        files.push((format!("ppt/slides/_rels/slide{}.xml.rels", i + 1), w.links.xml().into_bytes()));
    }
    (e.report.chars, e.report.tables, e.report.pictures) = (w.chars, tables, drawn);

    // Modèles : titre et contenu, titre seul, vide.
    let m = (wide.min(high) * 0.07).max(4.0);
    let head = [m, m, wide - 2.0 * m, high * 0.16];
    let below = [m, m * 1.4 + high * 0.16, wide - 2.0 * m, high * 0.84 - m * 2.4];
    let text = (high.min(wide) / 540.0).clamp(0.25, 7.0);
    let mut root = Links::default();
    let mut deck = Links::default();
    let mut master = Links::default();
    let main = deck.id("slideMaster", "slideMasters/slideMaster1.xml", false);
    deck.id("theme", "theme/theme1.xml", false);
    let mut layouts = String::new();
    for (i, (name, kind, inner)) in [
        (&o.body_name, "obj", format!("{}{}", holder(2, "type=\"title\"", head, "ctr", "Title"), holder(3, "idx=\"1\"", below, "t", "Text"))),
        (&o.title_name, "titleOnly", holder(2, "type=\"title\"", head, "ctr", "Title")),
        (&o.blank_name, "blank", String::new()),
    ]
    .into_iter()
    .enumerate()
    {
        let id = master.id("slideLayout", &format!("../slideLayouts/slideLayout{}.xml", i + 1), false);
        let _ = write!(layouts, "<p:sldLayoutId id=\"{}\" r:id=\"{id}\"/>", 2_147_483_649u32 + i as u32);
        files.push((format!("ppt/slideLayouts/slideLayout{}.xml", i + 1), format!("{HEAD}<p:sldLayout {NS} type=\"{kind}\" preserve=\"1\"><p:cSld name=\"{}\"><p:spTree>{EMPTY_TREE}{inner}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sldLayout>", escape(name)).into_bytes()));
        let mut back = Links::default();
        back.id("slideMaster", "../slideMasters/slideMaster1.xml", false);
        files.push((format!("ppt/slideLayouts/_rels/slideLayout{}.xml.rels", i + 1), back.xml().into_bytes()));
    }
    master.id("theme", "../theme/theme1.xml", false);
    let props = |size: f32, font: &str| format!("<a:defRPr sz=\"{}\"><a:solidFill><a:schemeClr val=\"tx1\"/></a:solidFill><a:latin typeface=\"+{font}-lt\"/><a:ea typeface=\"+{font}-ea\"/><a:cs typeface=\"+{font}-cs\"/></a:defRPr>", ((size * text) as i32).clamp(100, 400_000));
    let level = |i: usize, size: f32, bullet: bool| {
        let step = emu(18.0 * text);
        let (margin, hang, sign) = if bullet { (step * i as i64, -step, "<a:buFont typeface=\"Arial\"/><a:buChar char=\"•\"/>") } else { (0, 0, "<a:buNone/>") };
        format!("<a:lvl{i}pPr marL=\"{margin}\" indent=\"{hang}\" algn=\"l\">{sign}{}</a:lvl{i}pPr>", props(size, "mn"))
    };
    let plain_levels: String = (1..=9).map(|i| level(i, 1800.0, false)).collect();
    let styles = format!("<p:txStyles><p:titleStyle><a:lvl1pPr algn=\"l\"><a:buNone/>{}</a:lvl1pPr></p:titleStyle><p:bodyStyle>{}</p:bodyStyle><p:otherStyle>{}</p:otherStyle></p:txStyles>", props(3200.0, "mj"), (1..=5).map(|i| level(i, 2000.0 - 200.0 * (i - 1) as f32, true)).collect::<String>(), plain_levels);
    files.push(("ppt/slideMasters/slideMaster1.xml".into(), format!("{HEAD}<p:sldMaster {NS}><p:cSld><p:bg><p:bgPr><a:solidFill><a:schemeClr val=\"bg1\"/></a:solidFill><a:effectLst/></p:bgPr></p:bg><p:spTree>{EMPTY_TREE}{}{}</p:spTree></p:cSld><p:clrMap bg1=\"lt1\" tx1=\"dk1\" bg2=\"lt2\" tx2=\"dk2\" accent1=\"accent1\" accent2=\"accent2\" accent3=\"accent3\" accent4=\"accent4\" accent5=\"accent5\" accent6=\"accent6\" hlink=\"hlink\" folHlink=\"folHlink\"/><p:sldLayoutIdLst>{layouts}</p:sldLayoutIdLst>{styles}</p:sldMaster>", holder(2, "type=\"title\"", head, "ctr", "Title"), holder(3, "type=\"body\" idx=\"1\"", below, "t", "Text")).into_bytes()));
    files.push(("ppt/slideMasters/_rels/slideMaster1.xml.rels".into(), master.xml().into_bytes()));
    files.push(("ppt/theme/theme1.xml".into(), theme(&fonts).into_bytes()));
    let mut ids = String::new();
    for i in 0..pages.len() {
        let id = deck.id("slide", &format!("slides/slide{}.xml", i + 1), false);
        let _ = write!(ids, "<p:sldId id=\"{}\" r:id=\"{id}\"/>", 256 + i);
    }
    let from = if first == 1 { String::new() } else { format!(" firstSlideNum=\"{first}\"") };
    let deck_xml = format!(
        "{HEAD}<p:presentation {NS}{from}><p:sldMasterIdLst><p:sldMasterId id=\"2147483648\" r:id=\"{main}\"/></p:sldMasterIdLst><p:sldIdLst>{ids}</p:sldIdLst><p:sldSz cx=\"{}\" cy=\"{}\"/><p:notesSz cx=\"6858000\" cy=\"9144000\"/><p:defaultTextStyle>{}</p:defaultTextStyle></p:presentation>",
        emu(wide),
        emu(high),
        plain_levels
    );
    root.id("officeDocument", "ppt/presentation.xml", false);
    root.out.push(("http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties".into(), "docProps/core.xml".into(), false));
    let core = format!("{HEAD}<cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:title>{}</dc:title></cp:coreProperties>", escape(title));
    files.push(("ppt/presentation.xml".into(), deck_xml.into_bytes()));
    files.push(("ppt/_rels/presentation.xml.rels".into(), deck.xml().into_bytes()));
    let mut types = format!("{HEAD}<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Default Extension=\"png\" ContentType=\"image/png\"/><Default Extension=\"jpeg\" ContentType=\"image/jpeg\"/><Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/>");
    for (name, _) in files.iter().filter(|f| !f.0.ends_with(".rels")) {
        let kind = match name.split('/').nth(1).unwrap_or("") {
            "slides" => "presentationml.slide",
            "slideLayouts" => "presentationml.slideLayout",
            "slideMasters" => "presentationml.slideMaster",
            "theme" => "theme",
            _ => "presentationml.presentation.main",
        };
        let _ = write!(types, "<Override PartName=\"/{name}\" ContentType=\"application/vnd.openxmlformats-officedocument.{kind}+xml\"/>");
    }
    types += "</Types>";
    let mut out = vec![("[Content_Types].xml".to_string(), types.into_bytes()), ("_rels/.rels".into(), root.xml().into_bytes()), ("docProps/core.xml".into(), core.into_bytes())];
    out.append(&mut files);
    out.extend(std::mem::take(&mut w.media).into_iter().map(|(n, b)| (format!("ppt/{n}"), b)));
    zipped(&out)
}

impl Export {
    /// Écrit la présentation PowerPoint (lecture commencée par `Export::slides`).
    pub fn finish_slides(mut self, title: &str, target: &Path, options: &SlideOptions) -> Result<Report> {
        let bytes = write(&mut self, title, options)?;
        crate::atomic_write(target, |f| {
            use std::io::Write;
            f.write_all(&bytes)?;
            Ok(())
        })?;
        self.report.bytes = bytes.len() as u64;
        Ok(self.report)
    }
}
