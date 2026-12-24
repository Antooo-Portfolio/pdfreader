//! Phase 2, « Détecter les champs » : repérer dans une page ce qui ressemble à un espace à remplir.
//!
//! Sources : traits et rectangles du dessin (lignes à remplir, cases, cadres, cellules de tableau
//! vides, cases régulières), et caractères (suites de « _ » ou de points, ☐, ○, « [ ] », « |_|_| »).
//! Chaque trouvaille reçoit pour nom le texte voisin. Dans le doute rien n'est proposé : un texte
//! souligné, un filet de mise en page, un sommaire à points de conduite ou une grille de graphique ne
//! sont pas des champs. Un document numérisé (image) n'a ni traits ni cases à lire.
//!
//! Toutes les mesures sont en points de la page affichée, depuis le haut à gauche.

use std::rc::Rc;

use pdfium_render::prelude::*;

use crate::Frame;
use crate::content::{self, Matrix, mul};
use crate::formedit::FieldKind;

const PATH_OBJECT: i32 = 2;
const IMAGE_OBJECT: i32 = 3;
const FORM_OBJECT: i32 = 5;
/// Au-delà, la page est un dessin (plan, carte) et non un formulaire.
const MAX_LINES: usize = 3000;
const MAX_INK: usize = 20_000;
const MAX_CELLS: usize = 4000;
/// Essais au plus pour fermer les cadres : un dessin serré ne doit pas bloquer le moteur.
const MAX_STEPS: usize = 20_000_000;
/// Tolérance d'alignement des traits.
const TOL: f32 = 1.5;

/// Champ repéré.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub field: FieldKind,
    /// [x, y, largeur, hauteur].
    pub rect: [f32; 4],
    /// Texte voisin (vide : aucun).
    pub label: String,
    pub multiline: bool,
    /// Nombre de cases régulières (0 : champ ordinaire).
    pub comb: u32,
    /// Boutons radio d'un même groupe.
    pub group: Option<usize>,
    /// Question posée au-dessus ou à gauche d'un groupe de boutons radio.
    pub question: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct R {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl R {
    pub fn w(&self) -> f32 {
        self.x1 - self.x0
    }
    pub fn h(&self) -> f32 {
        self.y1 - self.y0
    }
    pub fn mid(&self) -> (f32, f32) {
        ((self.x0 + self.x1) / 2.0, (self.y0 + self.y1) / 2.0)
    }
    pub fn holds(&self, (x, y): (f32, f32)) -> bool {
        x > self.x0 && x < self.x1 && y > self.y0 && y < self.y1
    }
    pub fn common(&self, o: &R) -> f32 {
        (self.x1.min(o.x1) - self.x0.max(o.x0)).max(0.0) * (self.y1.min(o.y1) - self.y0.max(o.y0)).max(0.0)
    }
    pub fn area(&self) -> f32 {
        self.w() * self.h()
    }
    /// Largeur partagée avec `o`.
    fn across(&self, o: &R) -> f32 {
        (self.x1.min(o.x1) - self.x0.max(o.x0)).max(0.0)
    }
}

/// Trait horizontal (`at` : y) ou vertical (`at` : x), de `a` à `b`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Line {
    pub at: f32,
    pub a: f32,
    pub b: f32,
}

impl Line {
    fn spans(&self, a: f32, b: f32) -> bool {
        self.a <= a + TOL && self.b >= b - TOL
    }
}

#[derive(Debug, Clone, Copy)]
struct Glyph {
    c: char,
    /// Encre.
    ink: R,
    /// Place du caractère dans la ligne.
    x0: f32,
    x1: f32,
    base: f32,
    size: f32,
    /// Police de symboles.
    symbol: bool,
}

#[derive(Default)]
struct Drawn {
    h: Vec<Line>,
    v: Vec<Line>,
    circles: Vec<R>,
    /// Aplats clairs sans contour.
    shaded: Vec<R>,
    /// Autres dessins et images : un cadre qui en contient n'est pas vide.
    ink: Vec<R>,
}

/* ------------------------------------------------------------------ lecture de la page */

struct Reader<'a> {
    b: &'a dyn PdfiumLibraryBindings,
    frame: Frame,
    out: Drawn,
}

fn light(c: (u32, u32, u32)) -> f32 {
    (0.299 * c.0 as f32 + 0.587 * c.1 as f32 + 0.114 * c.2 as f32) / 255.0
}

impl Reader<'_> {
    fn at(&self, m: &Matrix, x: f32, y: f32) -> (f32, f32) {
        let (x, y) = content::point(m, x as f64, y as f64);
        let (x, y) = self.frame.to_view(x as f32, y as f32);
        (x, self.frame.height() - y)
    }

    fn object(&mut self, o: FPDF_PAGEOBJECT, parent: &Matrix, depth: u32) {
        let mut f = FS_MATRIX { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 0.0, f: 0.0 };
        unsafe { self.b.FPDFPageObj_GetMatrix(o, &mut f) };
        let m = mul(&[f.a as f64, f.b as f64, f.c as f64, f.d as f64, f.e as f64, f.f as f64], parent);
        match unsafe { self.b.FPDFPageObj_GetType(o) } {
            FORM_OBJECT if depth < 6 => {
                for i in 0..unsafe { self.b.FPDFFormObj_CountObjects(o) } {
                    let child = unsafe { self.b.FPDFFormObj_GetObject(o, i as _) };
                    if !child.is_null() {
                        self.object(child, &m, depth + 1);
                    }
                }
            }
            IMAGE_OBJECT => {
                let c = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)].map(|(x, y)| self.at(&m, x, y));
                self.out.ink.push(bounds(&c));
            }
            PATH_OBJECT => self.path(o, &m),
            _ => {}
        }
    }

    fn path(&mut self, o: FPDF_PAGEOBJECT, m: &Matrix) {
        let (mut fill, mut stroke) = (0i32, 0i32);
        unsafe { self.b.FPDFPath_GetDrawMode(o, &mut fill, &mut stroke) };
        let (mut r, mut g, mut bl, mut a) = (0u32, 0u32, 0u32, 255u32);
        let mut stroke = stroke != 0;
        if stroke && unsafe { self.b.FPDFPageObj_GetStrokeColor(o, &mut r, &mut g, &mut bl, &mut a) } != 0 {
            // Trait blanc ou transparent : invisible.
            stroke = a > 20 && light((r, g, bl)) < 0.95;
        }
        let mut tint = None;
        if fill != 0 {
            (r, g, bl, a) = (0, 0, 0, 255);
            unsafe { self.b.FPDFPageObj_GetFillColor(o, &mut r, &mut g, &mut bl, &mut a) };
            tint = (a > 20).then(|| light((r, g, bl)));
        }
        if !stroke && tint.is_none() {
            return;
        }
        let mut sub: Vec<(f32, f32)> = Vec::new();
        let (mut curves, mut closed) = (0usize, false);
        let n = unsafe { self.b.FPDFPath_CountSegments(o) };
        for i in 0..n {
            let s = unsafe { self.b.FPDFPath_GetPathSegment(o, i) };
            let (mut x, mut y) = (0f32, 0f32);
            if s.is_null() || unsafe { self.b.FPDFPathSegment_GetPoint(s, &mut x, &mut y) } == 0 {
                continue;
            }
            let kind = unsafe { self.b.FPDFPathSegment_GetType(s) };
            if kind == 2 {
                self.subpath(&sub, curves, closed, stroke, tint);
                sub.clear();
                (curves, closed) = (0, false);
            }
            curves += (kind == 1) as usize;
            sub.push(self.at(m, x, y));
            closed |= unsafe { self.b.FPDFPathSegment_GetClose(s) } != 0;
        }
        self.subpath(&sub, curves, closed, stroke, tint);
    }

    fn subpath(&mut self, p: &[(f32, f32)], curves: usize, closed: bool, stroke: bool, tint: Option<f32>) {
        if p.len() < 2 {
            return;
        }
        let r = bounds(p);
        let lines = p.len() - 1 - curves;
        let corner = |&(x, y): &(f32, f32)| ((x - r.x0).abs() < 0.6 || (x - r.x1).abs() < 0.6) && ((y - r.y0).abs() < 0.6 || (y - r.y1).abs() < 0.6);
        let boxed = curves == 0 && p.len() >= 4 && (closed || tint.is_some() || p.first() == p.last()) && p.iter().all(corner);
        // Aplat très fin : un trait.
        if (boxed || p.len() == 2) && r.w().min(r.h()) <= 2.5 && r.w().max(r.h()) >= 3.0 && (stroke || tint.is_some_and(|t| t < 0.95)) {
            self.edge(&r);
            return;
        }
        let dark = tint.is_some_and(|t| t < 0.75);
        if boxed || (curves > 0 && lines >= 3 && (closed || p.first() == p.last())) {
            // Rectangle, coins arrondis compris.
            if dark {
                self.out.ink.push(r);
            }
            if stroke {
                self.outline(&r);
            } else if !dark && tint.is_some_and(|t| t < 0.985) {
                self.out.shaded.push(r);
            }
            return;
        }
        if curves >= 4 && lines == 0 && stroke && !dark && (6.0..=22.0).contains(&r.w()) && (r.w() / r.h().max(0.1) - 1.0).abs() < 0.2 {
            self.out.circles.push(r);
            return;
        }
        if curves == 0 && stroke && tint.is_none() {
            let mut slanted = false;
            let ends = closed.then(|| [p[p.len() - 1], p[0]]);
            for w in p.windows(2).map(|w| [w[0], w[1]]).chain(ends) {
                let s = bounds(&w);
                if s.w().min(s.h()) <= 0.6 { self.edge(&s) } else { slanted = true }
            }
            if !slanted {
                return;
            }
        }
        if stroke || tint.is_some_and(|t| t < 0.985) {
            self.out.ink.push(r);
        }
    }

    fn edge(&mut self, r: &R) {
        let (x, y) = r.mid();
        if r.w() >= r.h() { self.out.h.push(Line { at: y, a: r.x0, b: r.x1 }) } else { self.out.v.push(Line { at: x, a: r.y0, b: r.y1 }) }
    }

    fn outline(&mut self, r: &R) {
        for y in [r.y0, r.y1] {
            self.out.h.push(Line { at: y, a: r.x0, b: r.x1 });
        }
        for x in [r.x0, r.x1] {
            self.out.v.push(Line { at: x, a: r.y0, b: r.y1 });
        }
    }
}

pub(crate) fn bounds(p: &[(f32, f32)]) -> R {
    p.iter().fold(R { x0: f32::MAX, y0: f32::MAX, x1: f32::MIN, y1: f32::MIN }, |r, &(x, y)| R { x0: r.x0.min(x), y0: r.y0.min(y), x1: r.x1.max(x), y1: r.y1.max(y) })
}

/// Réunit les traits alignés qui se touchent (bordures de cellules voisines, tirets).
pub(crate) fn joined(mut l: Vec<Line>) -> Vec<Line> {
    l.sort_by(|p, q| p.at.total_cmp(&q.at));
    let mut out: Vec<Line> = Vec::new();
    let mut i = 0;
    while i < l.len() {
        let mut j = i + 1;
        while j < l.len() && l[j].at - l[i].at <= 1.0 {
            j += 1;
        }
        let row = &mut l[i..j];
        row.sort_by(|p, q| p.a.total_cmp(&q.a));
        let mut cur = row[0];
        let mut dash = cur.b - cur.a;
        for s in &row[1..] {
            let len = s.b - s.a;
            if s.a - cur.b <= if dash < 8.0 && len < 8.0 { 4.0 } else { TOL } {
                cur.b = cur.b.max(s.b);
                dash = dash.max(len);
            } else {
                out.push(cur);
                (cur, dash) = (*s, len);
            }
        }
        out.push(cur);
        i = j;
    }
    out
}

fn glyphs(b: &dyn PdfiumLibraryBindings, page: &PdfPage, frame: &Frame) -> Vec<Glyph> {
    let text = unsafe { b.FPDFText_LoadPage(page.raw_handle()) };
    if text.is_null() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for i in 0..unsafe { b.FPDFText_CountChars(text) } {
        let Some(c) = char::from_u32(unsafe { b.FPDFText_GetUnicode(text, i) }) else { continue };
        if c.is_whitespace() || c == '\0' {
            continue;
        }
        let mut loose = FS_RECTF { left: 0.0, top: 0.0, right: 0.0, bottom: 0.0 };
        let (mut l, mut r, mut bt, mut t) = (0f64, 0f64, 0f64, 0f64);
        let (mut ox, mut oy) = (0f64, 0f64);
        let ok = unsafe {
            b.FPDFText_GetLooseCharBox(text, i, &mut loose) != 0 && b.FPDFText_GetCharBox(text, i, &mut l, &mut r, &mut bt, &mut t) != 0 && b.FPDFText_GetCharOrigin(text, i, &mut ox, &mut oy) != 0
        };
        if !ok {
            continue;
        }
        let top = |l: f32, b: f32, r: f32, t: f32| {
            let [x, y, w, h] = frame.rect_to_top(l, b, r, t);
            R { x0: x, y0: y, x1: x + w, y1: y + h }
        };
        let place = top(loose.left, loose.bottom, loose.right, loose.top);
        let ink = top(l as f32, bt as f32, r as f32, t as f32);
        let mut name = [0u8; 128];
        let mut flags = 0;
        let len = unsafe { b.FPDFText_GetFontInfo(text, i, name.as_mut_ptr() as *mut _, name.len() as _, &mut flags) } as usize;
        let font = String::from_utf8_lossy(&name[..len.min(name.len())]).to_lowercase();
        out.push(Glyph {
            c,
            ink,
            x0: place.x0,
            x1: place.x1,
            base: frame.height() - frame.to_view(ox as f32, oy as f32).1,
            size: (place.h() * 0.85).max(1.0),
            symbol: font.contains("dingbats") || font.contains("wingdings"),
        });
    }
    unsafe { b.FPDFText_ClosePage(text) };
    out
}

/* ------------------------------------------------------------------ texte */

/// Lignes de texte : caractères de même ligne de base, de gauche à droite.
fn rows(mut g: Vec<Glyph>) -> Vec<Vec<Glyph>> {
    g.sort_by(|p, q| p.base.total_cmp(&q.base));
    let mut out: Vec<Vec<Glyph>> = Vec::new();
    for c in g {
        match out.last_mut() {
            Some(row) if c.base - row[0].base <= 2.0 => row.push(c),
            _ => out.push(vec![c]),
        }
    }
    for row in &mut out {
        row.sort_by(|p, q| p.x0.total_cmp(&q.x0));
    }
    out
}

const SQUARES: &str = "☐□▢◻◽❏❐❑❒⬜";
const CIRCLES: &str = "○◯❍⚪";

/// Case (Some(false)) ou rond (Some(true)) dessiné par un caractère.
fn mark(g: &Glyph) -> Option<bool> {
    if SQUARES.contains(g.c) {
        return Some(false);
    }
    if CIRCLES.contains(g.c) {
        return Some(true);
    }
    // Wingdings et ZapfDingbats sans table Unicode : code du caractère, parfois décalé de 0xF000.
    match (g.symbol, g.c as u32 & 0xFF) {
        (true, 0x6F | 0x71 | 0x72 | 0xA8) => Some(false),
        (true, 0x6D | 0xA1) => Some(true),
        _ => None,
    }
}

fn filler(c: char) -> bool {
    matches!(c, '_' | '.' | '…' | '·' | '‥' | '|')
}

/// Texte d'une suite de caractères, espaces rétablies.
fn words(g: &[&Glyph]) -> String {
    let mut s = String::new();
    for (i, c) in g.iter().enumerate() {
        if i > 0 && c.x0 - g[i - 1].x1 > c.size * 0.12 {
            s.push(' ');
        }
        s.push(c.c);
    }
    s
}

/// Libellé débarrassé de la ponctuation des bords, à une longueur raisonnable.
fn tidy(s: &str) -> String {
    let s = s.trim_matches(|c: char| c.is_whitespace() || filler(c) || SQUARES.contains(c) || CIRCLES.contains(c) || matches!(c, ':' | '*' | ';' | ',' | '-' | '–' | '•' | '[' | ']'));
    let mut out = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if out.chars().count() > 80 {
        // Longue question : sa fin est la plus proche du champ, son début la désigne mieux.
        out = out.chars().take(80).collect::<String>().trim_end().to_string();
    }
    out
}

struct Page {
    rows: Vec<Vec<Glyph>>,
    d: Drawn,
    w: f32,
    h: f32,
}

impl Page {
    fn all(&self) -> impl Iterator<Item = &Glyph> {
        self.rows.iter().flatten()
    }

    /// Texte qui finit juste à gauche de `x`, à la hauteur `y0`..`y1`.
    fn left_of(&self, x: f32, y0: f32, y1: f32, gap: f32) -> String {
        for row in &self.rows {
            let near: Vec<&Glyph> = row.iter().filter(|g| g.x1 <= x + 2.0 && g.base > y0 && g.base < y1 && mark(g).is_none()).collect();
            let Some(last) = near.last() else { continue };
            if x - last.x1 > gap {
                continue;
            }
            // Vers la gauche, jusqu'à un vide, un autre espace à remplir ou un trait vertical.
            let mut from = near.len() - 1;
            while from > 0 {
                let (p, q) = (near[from - 1], near[from]);
                let wall = self.d.v.iter().any(|v| v.at > p.x1 - 1.0 && v.at < q.x0 + 1.0 && v.a < p.base && v.b > p.base - 2.0);
                if q.x0 - p.x1 > q.size * 1.6 || p.c == '_' || wall || (filler(p.c) && from > 1 && filler(near[from - 2].c)) {
                    break;
                }
                from -= 1;
            }
            let s = tidy(&words(&near[from..]));
            if !s.is_empty() {
                return s;
            }
        }
        String::new()
    }

    /// Texte qui commence juste à droite de `r` ; s'arrête avant `stop`.
    fn right_of(&self, r: &R, stop: f32) -> String {
        let cy = r.mid().1;
        for row in &self.rows {
            let near: Vec<&Glyph> = row.iter().filter(|g| g.x0 >= r.x1 - 1.0 && g.x1 <= stop && (g.base - g.size * 0.35 - cy).abs() < r.h().max(g.size) * 0.5).collect();
            let Some(first) = near.first() else { continue };
            if first.x0 - r.x1 > 18.0 {
                continue;
            }
            let end = (1..near.len()).find(|&i| near[i].x0 - near[i - 1].x1 > near[i].size * 1.6 || mark(near[i]).is_some()).unwrap_or(near.len());
            let s = tidy(&words(&near[..end]));
            if !s.is_empty() {
                return s;
            }
        }
        String::new()
    }

    /// Ligne de texte la plus proche au-dessus de `r`, à `dist` points au plus ; dit aussi si elle
    /// se termine comme une question.
    fn above(&self, r: &R, dist: f32) -> Option<(String, bool)> {
        self.rows
            .iter()
            .rev()
            // Une ligne de cases à cocher n'est pas une question.
            .filter(|row| !row.iter().any(|g| mark(g).is_some()))
            .filter_map(|row| {
                // Groupes de mots entiers qui passent au-dessus.
                let near: Vec<&Glyph> = row.chunk_by(|p, q| q.x0 - p.x1 <= q.size * 1.6).filter(|s| s[s.len() - 1].x1 > r.x0 - 4.0 && s[0].x0 < r.x1).flatten().collect();
                let low = near.iter().map(|g| g.ink.y1).fold(f32::MIN, f32::max);
                (!near.is_empty() && low <= r.y0 + 2.0 && r.y0 - low <= dist && near[0].x0 < r.x0 + r.w() * 0.6).then(|| words(&near))
            })
            .map(|s| (tidy(&s), s.trim_end().ends_with([':', '?'])))
            .find(|(s, _)| !s.is_empty())
    }

    /// Quelques mots seuls au-dessus d'un trait, qui commencent avec lui sans le remplir.
    fn heading(&self, l: &Line, dist: f32) -> String {
        for row in self.rows.iter().rev().filter(|row| row[0].base < l.at - 8.0 && l.at - row[0].base <= dist) {
            let Some(near) = row.chunk_by(|p, q| q.x0 - p.x1 <= q.size * 1.6).find(|s| (s[0].x0 - l.a).abs() < 5.0) else { continue };
            let s = words(&near.iter().collect::<Vec<_>>());
            if near[near.len() - 1].x1 <= l.b && s.split_whitespace().count() <= 5 && s.starts_with(char::is_alphabetic) && !s.ends_with(['.', ',', ';']) {
                return tidy(&s);
            }
            break;
        }
        String::new()
    }

    /// Titre de colonne centré sur `r`, au-dessus.
    fn column(&self, r: &R) -> String {
        let x = r.mid().0;
        self.rows
            .iter()
            .rev()
            .filter(|row| row[0].base <= r.y0 + 2.0 && r.y0 - row[0].base < 220.0)
            .filter_map(|row| row.chunk_by(|p, q| q.x0 - p.x1 <= q.size * 0.9).find(|s| ((s[0].x0 + s[s.len() - 1].x1) / 2.0 - x).abs() < 8.0))
            .map(|s| tidy(&words(&s.iter().collect::<Vec<_>>())))
            .find(|s| !s.is_empty())
            .unwrap_or_default()
    }

    /// Hauteur libre au-dessus d'un trait ; les caractères du trait lui-même ne comptent pas.
    fn free_above(&self, r: &Line) -> f32 {
        let span = R { x0: r.a + 1.0, y0: 0.0, x1: r.b - 1.0, y1: r.at };
        let text = self.all().filter(|g| !((g.base - r.at).abs() < 4.0 && (filler(g.c) || matches!(g.c, '/' | '-')))).filter(|g| g.ink.across(&span) > 0.3 && g.ink.y0 < r.at - 1.5).map(|g| g.ink.y1);
        let rules = self.d.h.iter().filter(|h| h.at < r.at - 2.0 && h.b.min(r.b) - h.a.max(r.a) > 2.0).map(|h| h.at);
        let ink = self.d.ink.iter().filter(|i| i.y0 < r.at - 1.5 && i.across(&span) > 0.5 && i.area() < self.w * self.h * 0.6).map(|i| i.y1);
        r.at - text.chain(rules).chain(ink).fold(0.0, f32::max)
    }
}

fn is_signature(label: &str) -> bool {
    let l = label.to_lowercase();
    ["signature", "signed", "sign here", "unterschrift"].iter().any(|w| l.contains(w))
}

/* ------------------------------------------------------------------ cadres */

/// Plus petits cadres fermés par les traits ; aucun si le dessin est trop serré pour un formulaire.
pub(crate) fn cells(h: &[Line], v: &[Line]) -> Vec<R> {
    let mut out = Vec::new();
    let mut steps = 0;
    for (ti, t) in h.iter().enumerate() {
        // Verticales qui partent de ce trait vers le bas, de gauche à droite.
        let down: Vec<&Line> = v.iter().filter(|l| l.at >= t.a - TOL && l.at <= t.b + TOL && l.a <= t.at + TOL && l.b > t.at + 3.0).collect();
        for (i, a) in down.iter().enumerate() {
            'right: for b in &down[i + 1..] {
                if b.at - a.at < 3.0 {
                    continue;
                }
                for u in &h[ti + 1..] {
                    steps += 1;
                    if steps > MAX_STEPS || out.len() > MAX_CELLS {
                        return Vec::new();
                    }
                    if u.at - t.at < 3.0 {
                        continue;
                    }
                    if u.at > a.b + TOL || u.at > b.b + TOL {
                        break;
                    }
                    if u.spans(a.at, b.at) {
                        out.push(R { x0: a.at, y0: t.at, x1: b.at, y1: u.at });
                        break 'right;
                    }
                }
            }
        }
    }
    out
}

/// Numéro du tableau de chaque cadre : ceux qui se touchent vont ensemble.
pub(crate) fn tables(c: &[R]) -> Vec<usize> {
    let mut id: Vec<usize> = (0..c.len()).collect();
    fn root(id: &mut [usize], mut i: usize) -> usize {
        while id[i] != i {
            id[i] = id[id[i]];
            i = id[i];
        }
        i
    }
    for i in 0..c.len() {
        for j in i + 1..c.len() {
            let (p, q) = (&c[i], &c[j]);
            let side = ((p.x1 - q.x0).abs() < TOL || (q.x1 - p.x0).abs() < TOL) && p.y1.min(q.y1) - p.y0.max(q.y0) > 2.0;
            let stack = ((p.y1 - q.y0).abs() < TOL || (q.y1 - p.y0).abs() < TOL) && p.across(q) > 2.0;
            if side || stack {
                let (a, b) = (root(&mut id, i), root(&mut id, j));
                id[a] = b;
            }
        }
    }
    (0..c.len()).map(|i| root(&mut id, i)).collect()
}

/* ------------------------------------------------------------------ recherche */

struct Search {
    p: Rc<Page>,
    /// Champs déjà présents, à laisser tranquilles.
    busy: Vec<R>,
    found: Vec<Found>,
}

fn as_r(r: [f32; 4]) -> R {
    R { x0: r[0], y0: r[1], x1: r[0] + r[2], y1: r[1] + r[3] }
}

impl Search {
    fn push(&mut self, field: FieldKind, r: R, label: String) -> bool {
        let r = R { x0: r.x0.max(0.0), y0: r.y0.max(0.0), x1: r.x1.min(self.p.w), y1: r.y1.min(self.p.h) };
        if r.w() < 4.0 || r.h() < 4.0 || self.busy.iter().any(|b| b.common(&r) > 0.2 * b.area().min(r.area())) {
            return false;
        }
        self.busy.push(r);
        self.found.push(Found { field, rect: [r.x0, r.y0, r.w(), r.h()], label, multiline: false, comb: 0, group: None, question: String::new() });
        true
    }

    fn text(&mut self, r: R, label: String) -> bool {
        let signature = is_signature(&label);
        let ok = self.push(if signature { FieldKind::Signature } else { FieldKind::Text }, r, label);
        if let (true, Some(f)) = (ok, self.found.last_mut()) {
            f.multiline = !signature && r.h() >= 34.0;
        }
        ok
    }

    /// Cases et ronds écrits avec un caractère, ou « [ ] ».
    fn marks(&mut self) {
        let mut boxes: Vec<(R, bool)> = Vec::new();
        for row in &self.p.rows {
            for (i, g) in row.iter().enumerate() {
                if let Some(round) = mark(g) {
                    let r = if g.ink.w() > 3.0 && g.ink.h() > 3.0 { g.ink } else { R { x0: g.x0, y0: g.base - g.size * 0.75, x1: g.x1, y1: g.base } };
                    boxes.push((r, round));
                } else if g.c == '['
                    && let Some(e) = row.get(i + 1).filter(|e| e.c == ']' && (2.0..20.0).contains(&(e.x0 - g.x1)))
                {
                    boxes.push((R { x0: g.ink.x0, y0: g.ink.y0, x1: e.ink.x1, y1: g.ink.y1 }, false));
                }
            }
        }
        self.buttons(boxes);
    }

    /// Cases à cocher et boutons radio, avec le texte qui les suit.
    fn buttons(&mut self, boxes: Vec<(R, bool)>) {
        for (r, round) in &boxes {
            // Le texte s'arrête à la case suivante de la ligne.
            let stop = boxes.iter().filter(|(o, _)| o.x0 > r.x1 && (o.mid().1 - r.mid().1).abs() < r.h()).map(|(o, _)| o.x0).fold(f32::MAX, f32::min);
            let mut label = self.p.right_of(r, stop);
            if label.is_empty() {
                label = self.p.left_of(r.x0, r.y0, r.y1 + 3.0, 30.0);
            }
            self.push(if *round { FieldKind::Radio } else { FieldKind::Checkbox }, *r, label);
        }
    }

    /// Cadres et cellules. Renvoie les cadres reconnus, pour que leurs bords ne comptent pas comme des
    /// lignes à remplir.
    fn boxes(&mut self) -> Vec<R> {
        let p = Rc::clone(&self.p);
        let c = cells(&p.d.h, &p.d.v);
        let table = tables(&c);
        let page = p.w * p.h;
        let inside: Vec<Vec<Glyph>> = c.iter().map(|r| p.all().filter(|g| r.holds(g.ink.mid())).copied().collect()).collect();
        let drawn = |r: &R| p.d.ink.iter().any(|i| i.area() < page * 0.6 && i.common(r) > 0.15 * i.area().min(r.area())) || p.d.circles.iter().any(|i| i.common(r) > 0.0);
        let empty: Vec<bool> = c.iter().zip(&inside).map(|(r, t)| t.is_empty() && !drawn(r)).collect();
        let mut members: Vec<Vec<usize>> = vec![Vec::new(); c.len()];
        table.iter().enumerate().for_each(|(i, t)| members[*t].push(i));

        // Cases régulières : au moins trois petites cases vides, égales et côte à côte.
        let small = |r: &R| (6.0..=24.0).contains(&r.w()) && (8.0..=32.0).contains(&r.h());
        let mut used = vec![false; c.len()];
        let mut combs = Vec::new();
        let mut order: Vec<usize> = (0..c.len()).filter(|i| small(&c[*i]) && empty[*i]).collect();
        order.sort_by(|a, b| c[*a].x0.total_cmp(&c[*b].x0));
        for &i in &order {
            if used[i] {
                continue;
            }
            let mut chain = vec![i];
            while let Some(&n) = order.iter().find(|&&j| {
                let (last, q) = (&c[chain[chain.len() - 1]], &c[j]);
                !used[j] && !chain.contains(&j) && (-TOL..=3.0).contains(&(q.x0 - last.x1)) && (last.y0 - q.y0).abs() < TOL && (last.y1 - q.y1).abs() < TOL && (last.w() - q.w()).abs() < TOL
            }) {
                chain.push(n);
            }
            let stacked = |k: &usize| c.iter().any(|q| q.across(&c[*k]) > 3.0 && ((q.y0 - c[*k].y1).abs() < 3.0 || (q.y1 - c[*k].y0).abs() < 3.0));
            if chain.len() >= 3 && !chain.iter().any(stacked) {
                chain.iter().for_each(|k| used[*k] = true);
                combs.push(chain);
            }
        }
        for chain in combs {
            let (a, z) = (c[chain[0]], c[chain[chain.len() - 1]]);
            let r = R { x1: z.x1, ..a };
            let label = self.near(&r);
            if self.push(FieldKind::Text, r, label)
                && let Some(f) = self.found.last_mut()
            {
                f.comb = chain.len() as u32;
            }
        }

        // Petits carrés isolés : cases à cocher.
        let square = |r: &R| (5.0..=22.0).contains(&r.w()) && (5.0..=22.0).contains(&r.h()) && (r.w() / r.h() - 1.0).abs() < 0.25;
        let checks: Vec<usize> = (0..c.len()).filter(|i| !used[*i] && empty[*i] && square(&c[*i])).collect();
        checks.iter().for_each(|i| used[*i] = true);
        self.buttons(checks.iter().map(|i| (c[*i], false)).collect());

        // Petit libellé en haut de sa case, avec de la place dessous.
        let topped = |i: usize| {
            let (r, t) = (&c[i], &inside[i]);
            let (top, low) = t.iter().fold((f32::MAX, f32::MIN), |(a, b), g| (a.min(g.ink.y0), b.max(g.ink.y1)));
            !t.is_empty() && t[0].size <= 8.5 && r.y1 - low >= 14.0 && top - r.y0 < (r.y1 - low) * 0.5 && t.iter().filter(|g| g.c.is_alphabetic()).count() * 2 > t.len()
        };
        for (i, r) in c.iter().enumerate() {
            if used[i] || r.w() < 18.0 || r.h() < 9.0 || r.area() > page * 0.45 {
                continue;
            }
            let count = members[table[i]].len();
            let written = members[table[i]].iter().copied().filter(|k| !inside[*k].is_empty()).count();
            // Tableau presque entièrement rempli : des données, pas un formulaire.
            let data = count >= 9 && written * 10 >= count * 7 && members[table[i]].iter().filter(|k| topped(**k)).count() * 2 < written;
            if empty[i] {
                // Quadrillage sans aucun texte : papier quadrillé, graphique.
                if data || (count >= 9 && written == 0) {
                    continue;
                }
                let beside = |right: bool| -> Vec<usize> {
                    members[table[i]].iter().copied().filter(|k| *k != i && c[*k].y0 < r.mid().1 && c[*k].y1 > r.mid().1 && if right { c[*k].x0 > r.x1 - TOL } else { c[*k].x1 < r.x0 + TOL }).collect::<Vec<_>>()
                };
                let over = |up: bool| -> Vec<usize> {
                    members[table[i]].iter().copied().filter(|k| *k != i && c[*k].x0 < r.mid().0 && c[*k].x1 > r.mid().0 && if up { c[*k].y1 < r.y0 + TOL } else { c[*k].y0 > r.y1 - TOL }).collect::<Vec<_>>()
                };
                let (left, up) = (beside(false), over(true));
                // Coin vide en haut à gauche, entre les titres de lignes et de colonnes.
                let titled = |list: Vec<usize>| list.iter().any(|k| !inside[*k].is_empty());
                if left.is_empty() && up.is_empty() && titled(beside(true)) && titled(over(false)) {
                    continue;
                }
                let title = |list: Vec<usize>, close: bool| {
                    let mut l: Vec<usize> = list.into_iter().filter(|k| !inside[*k].is_empty()).collect();
                    l.sort_by(|a, b| c[*a].x0.total_cmp(&c[*b].x0).then(c[*b].y0.total_cmp(&c[*a].y0)));
                    let k = if close { l.first() } else { l.last() };
                    k.map(|k| self.cell_text(&inside[*k])).unwrap_or_default()
                };
                let (row, col) = (title(left, count > 3), title(up, true));
                let label = match (row.is_empty(), col.is_empty()) {
                    (false, false) if count > 3 => format!("{row} – {col}"),
                    (false, _) => row,
                    (_, false) => col,
                    _ => self.near(r),
                };
                self.text(inset(r), label);
                continue;
            }
            // Cadre qui porte son propre libellé : le champ prend la place qui reste.
            if inside[i].is_empty() || drawn(r) || inside[i].iter().any(|g| filler(g.c) && g.c != '.' || mark(g).is_some()) {
                continue;
            }
            let lines = rows(inside[i].clone());
            let ink = inside[i].iter().map(|g| g.ink).reduce(|a, b| R { x0: a.x0.min(b.x0), y0: a.y0.min(b.y0), x1: a.x1.max(b.x1), y1: a.y1.max(b.y1) }).unwrap_or(*r);
            let label = self.cell_text(&inside[i]);
            let colon = lines.last().and_then(|l| l.last()).is_some_and(|g| g.c == ':');
            let below = r.y1 - ink.y1;
            let room = below >= 14.0 && ink.y0 - r.y0 < below * 0.5;
            if lines.len() <= 2 && ((colon && room) || (topped(i) && !data)) && r.w() >= 30.0 {
                self.text(inset(&R { y0: ink.y1 + 1.0, ..*r }), label);
            } else if lines.len() == 1 && colon && r.x1 - ink.x1 >= 40.0 {
                self.text(inset(&R { x0: ink.x1 + 3.0, ..*r }), label);
            }
        }
        c
    }

    fn cell_text(&self, g: &[Glyph]) -> String {
        tidy(&rows(g.to_vec()).iter().map(|r| words(&r.iter().collect::<Vec<_>>())).collect::<Vec<_>>().join(" "))
    }

    /// Libellé d'un cadre isolé : à gauche, sinon au-dessus.
    fn near(&self, r: &R) -> String {
        let (y0, y1) = if r.h() > 40.0 { (r.y0, r.y0 + 24.0) } else { (r.y0, r.y1 + 3.0) };
        let left = self.p.left_of(r.x0, y0, y1, 60.0);
        if !left.is_empty() {
            return left;
        }
        self.p.above(r, 16.0).map(|a| a.0).unwrap_or_else(|| self.p.left_of(r.x0, y0, y1, 260.0))
    }

    /// Aplats clairs et vides, s'ils ont un libellé.
    fn shades(&mut self) {
        let page = self.p.w * self.p.h;
        for r in self.p.d.shaded.clone() {
            let vacant = !self.p.all().any(|g| r.holds(g.ink.mid())) && !self.p.d.ink.iter().any(|i| i.area() < page * 0.6 && i.common(&r) > 0.0);
            if r.w() < 30.0 || r.h() < 10.0 || r.h() > 160.0 || !vacant || r.area() > page * 0.3 {
                continue;
            }
            let label = self.near(&r);
            if !label.is_empty() {
                self.text(inset(&r), label);
            }
        }
    }

    /// Suites de « _ » ou de points, dates « __/__/____ », cases « |_|_| ».
    fn runs(&mut self) {
        // Trait à remplir, première case régulière, suite de points.
        let mut out: Vec<(Line, u32, bool, bool)> = Vec::new();
        for row in &self.p.rows {
            let mut i = 0;
            while i < row.len() {
                if !filler(row[i].c) {
                    i += 1;
                    continue;
                }
                let dots = !matches!(row[i].c, '_' | '|');
                let same = |c: char| if dots { filler(c) && !matches!(c, '_' | '|') } else { matches!(c, '_' | '|') };
                let mut j = i + 1;
                while j < row.len() {
                    let gap = row[j].x0 - row[j - 1].x1;
                    // « / » entre deux suites : une date.
                    let slash = !dots && matches!(row[j].c, '/' | '-') && row.get(j + 1).is_some_and(|n| n.c == '_') && row[j - 1].c == '_';
                    let after = !dots && matches!(row[j - 1].c, '/' | '-') && j - 1 > i;
                    if gap > row[j].size * if slash || after { 0.8 } else { 0.7 } || !(same(row[j].c) || slash) {
                        break;
                    }
                    j += 1;
                }
                let run = &row[i..j];
                let line = Line { at: run.iter().map(|g| if g.c == '|' { g.base } else { g.ink.y1.max(g.base) }).fold(f32::MIN, f32::max), a: run[0].x0, b: run[run.len() - 1].x1 };
                let bars = run.iter().filter(|g| g.c == '|').count();
                let blanks = run.iter().filter(|g| g.c == '_').count();
                let comb = if bars >= 3 { run.split(|g| g.c == '|').filter(|s| !s.is_empty()).count() as u32 } else { 0 };
                let rest: String = row[j..].iter().map(|g| g.c).collect();
                // Sommaire : points de conduite suivis d'un numéro de page.
                let contents = dots && !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit() || "ivxlcIVXLC".contains(c));
                let long = if dots { run.len() >= 5 || run.iter().any(|g| g.c == '…') && run.len() >= 2 } else { blanks >= 3 };
                if long && line.b - line.a >= if dots { 28.0 } else { 14.0 } && !contents {
                    let label = !self.p.left_of(line.a, line.at - 8.0, line.at + 4.0, 40.0).is_empty();
                    out.push((line, comb, label, !dots));
                }
                i = j;
            }
        }
        for (line, comb, labelled, drawn) in out {
            // Entre deux mots de la même ligne, une suite de « _ » est toujours à remplir.
            if self.line(&line, labelled, drawn && line.b - line.a < self.p.w * 0.45) && comb > 0
                && let Some(f) = self.found.last_mut()
            {
                f.comb = comb;
            }
        }
    }

    /// Traits horizontaux qui n'appartiennent à aucun cadre.
    fn rules(&mut self, c: &[R]) {
        let p = Rc::clone(&self.p);
        let edge = |l: &Line| c.iter().any(|r| ((r.y0 - l.at).abs() < TOL || (r.y1 - l.at).abs() < TOL) && r.x1.min(l.b) - r.x0.max(l.a) > 2.0);
        let crossed = |l: &Line| p.d.v.iter().any(|v| v.at > l.a - TOL && v.at < l.b + TOL && v.a < l.at + 1.0 && v.b > l.at - 1.0);
        let free: Vec<Line> = p.d.h.iter().filter(|l| l.b - l.a >= 24.0 && !edge(l) && !crossed(l)).copied().collect();
        for l in free {
            let labelled = !self.p.left_of(l.a, l.at - 8.0, l.at + 5.0, 30.0).is_empty();
            self.line(&l, labelled, false);
        }
    }

    /// Champ posé sur un trait, si quelque chose montre qu'il est à remplir.
    fn line(&mut self, l: &Line, labelled: bool, sure: bool) -> bool {
        let free = self.p.free_above(l);
        if free < 8.0 {
            // Texte juste au-dessus : souligné, ou filet sous une ligne de tableau.
            return false;
        }
        let bottom = R { x0: l.a, y0: l.at - 4.0, x1: l.b, y1: l.at };
        let mut label = if labelled { self.p.left_of(l.a, l.at - 8.0, l.at + 5.0, 40.0) } else { String::new() };
        let mut ok = labelled || sure;
        if !ok {
            // Suite d'une ligne déjà reconnue : même bord droit ou gauche, juste au-dessus.
            let before = self.found.iter().rev().find(|f| {
                let p = as_r(f.rect);
                f.field == FieldKind::Text && f.comb == 0 && (8.0..=40.0).contains(&(l.at - p.y1)) && ((p.x1 - l.b).abs() < 8.0 || (p.x0 - l.a).abs() < 8.0) && free >= (l.at - p.y1) - 3.0
            });
            if let Some(f) = before {
                (label, ok) = (f.label.clone(), true);
            }
        }
        if !ok && let Some((s, true)) = self.p.above(&bottom, 40.0) {
            // Question au-dessus.
            (label, ok) = (s, true);
        }
        if !ok && free >= 14.0 && l.b - l.a <= self.p.w * 0.6 {
            // Libellé court au-dessus, au début du trait.
            label = self.p.heading(l, 32.0);
            ok = !label.is_empty();
        }
        if !ok && free >= 14.0 && l.b - l.a <= self.p.w * 0.6 {
            // Légende centrée ou alignée sous le trait (« Date », « Signature du locataire »).
            for row in &self.p.rows {
                let near: Vec<&Glyph> = row.iter().filter(|g| g.x1 > l.a - 3.0 && g.x0 < l.b + 3.0).collect();
                let (Some(a), Some(z)) = (near.first(), near.last()) else { continue };
                let top = near.iter().map(|g| g.ink.y0).fold(f32::MAX, f32::min);
                let alone = !row.iter().any(|g| (g.x1 <= l.a - 3.0 && a.x0 - g.x1 < g.size) || (g.x0 >= l.b + 3.0 && g.x0 - z.x1 < g.size));
                let centred = ((a.x0 + z.x1) / 2.0 - (l.a + l.b) / 2.0).abs() < (l.b - l.a) * 0.15 || (a.x0 - l.a).abs() < 5.0;
                if (0.5..=13.0).contains(&(top - l.at)) && alone && centred {
                    let s = words(&near);
                    if s.split_whitespace().count() <= 5 && !s.starts_with(|c: char| !c.is_alphabetic()) && !s.trim_end().ends_with(['.', ':']) {
                        (label, ok) = (tidy(&s), true);
                    }
                    break;
                }
            }
        }
        if !ok {
            return false;
        }
        let height = (free - 1.0).min(if is_signature(&label) { 40.0 } else { 18.0 });
        let sig = is_signature(&label);
        self.push(if sig { FieldKind::Signature } else { FieldKind::Text }, R { x0: l.a, y0: l.at - height, x1: l.b, y1: l.at }, label)
    }

    /// Boutons radio réunis : ceux d'une même ligne, sinon ceux d'une même colonne serrée.
    fn groups(&mut self) {
        let radios: Vec<usize> = (0..self.found.len()).filter(|i| self.found[*i].field == FieldKind::Radio).collect();
        let r = |s: &Self, i: usize| as_r(s.found[i].rect);
        let level = |s: &Self, i: usize, j: usize| (r(s, i).mid().1 - r(s, j).mid().1).abs() < 4.0;
        let mut next = 0;
        for &i in &radios {
            if self.found[i].group.is_some() {
                continue;
            }
            let mut group: Vec<usize> = radios.iter().copied().filter(|j| level(self, i, *j)).collect();
            if group.len() == 1 {
                // Colonne : un seul bouton par ligne, espacés régulièrement.
                let mut last = i;
                while let Some(&n) = radios.iter().find(|&&j| {
                    let (p, q) = (r(self, last), r(self, j));
                    self.found[j].group.is_none() && (p.x0 - q.x0).abs() < 4.0 && (4.0..=32.0).contains(&(q.mid().1 - p.mid().1)) && radios.iter().filter(|k| level(self, j, **k)).count() == 1
                }) {
                    group.push(n);
                    last = n;
                }
            }
            let first = r(self, group.iter().copied().min_by(|a, b| r(self, *a).x0.total_cmp(&r(self, *b).x0)).unwrap_or(i));
            // Boutons sans texte, en colonnes (notes de 1 à 5) : le titre de la colonne les désigne.
            let bare = group.len() > 1 && group.iter().all(|j| self.found[*j].label.is_empty());
            if bare {
                for &j in &group {
                    self.found[j].label = self.p.column(&r(self, j));
                }
            }
            let mut question = self.p.left_of(first.x0, first.y0, first.y1 + 3.0, if bare { 300.0 } else { 80.0 });
            if question.is_empty() {
                question = self.p.above(&R { x1: first.x1 + 120.0, ..first }, 24.0).map(|a| a.0).unwrap_or_default();
            }
            for j in group {
                self.found[j].group = Some(next);
                self.found[j].question = question.clone();
            }
            next += 1;
        }
    }
}

/// Champ un peu en retrait des bords d'un cadre.
fn inset(r: &R) -> R {
    R { x0: r.x0 + 1.0, y0: r.y0 + 1.0, x1: r.x1 - 1.0, y1: r.y1 - 1.0 }
}

/// Page numérisée : une image et aucun texte d'origine ; ses lignes et ses cases ne se lisent pas.
pub fn is_scan(page: &PdfPage) -> bool {
    let b = raw_bindings();
    let h = page.raw_handle();
    !crate::ocr::has_text(page) && (0..unsafe { b.FPDFPage_CountObjects(h) }).any(|i| unsafe { b.FPDFPageObj_GetType(b.FPDFPage_GetObject(h, i)) } == IMAGE_OBJECT)
}

/// Champs repérés sur la page, dans l'ordre de lecture ; `busy` : cadres des champs existants.
pub fn detect(page: &PdfPage, busy: &[[f32; 4]]) -> Vec<Found> {
    let b = raw_bindings();
    let frame = Frame::of(page);
    let h = page.raw_handle();
    let mut reader = Reader { b, frame, out: Drawn::default() };
    for i in 0..unsafe { b.FPDFPage_CountObjects(h) } {
        let o = unsafe { b.FPDFPage_GetObject(h, i) };
        if !o.is_null() {
            reader.object(o, &content::IDENTITY, 0);
        }
    }
    let mut d = reader.out;
    (d.h, d.v) = (joined(d.h), joined(d.v));
    if d.h.len() > MAX_LINES || d.v.len() > MAX_LINES || d.ink.len() > MAX_INK {
        return Vec::new();
    }
    let p = Page { rows: rows(glyphs(b, page, &frame)), d, w: frame.width(), h: frame.height() };
    let mut s = Search { p: Rc::new(p), busy: busy.iter().map(|r| as_r(*r)).collect(), found: Vec::new() };
    s.marks();
    let circles: Vec<(R, bool)> = s.p.d.circles.iter().filter(|c| !s.p.all().any(|g| c.holds(g.ink.mid()))).map(|c| (*c, true)).collect();
    s.buttons(circles);
    let c = s.boxes();
    s.shades();
    s.runs();
    s.rules(&c);
    s.groups();
    in_order(s.found)
}

/// Ordre de lecture : par lignes, de haut en bas puis de gauche à droite.
fn in_order(mut f: Vec<Found>) -> Vec<Found> {
    let mid = |f: &Found| f.rect[1] + f.rect[3] / 2.0;
    let low = |f: &Found| f.rect[1] + f.rect[3];
    f.sort_by(|a, b| mid(a).total_cmp(&mid(b)));
    let mut out: Vec<Found> = Vec::with_capacity(f.len());
    let mut rest = f.into_iter().peekable();
    while let Some(first) = rest.next() {
        let (y, tall, foot) = (mid(&first), first.rect[3], low(&first));
        let mut row = vec![first];
        while let Some(n) = rest.next_if(|n| mid(n) - y <= (tall.min(n.rect[3]) / 2.0).max(4.0) || (low(n) - foot).abs() < 3.0) {
            row.push(n);
        }
        row.sort_by(|a, b| a.rect[0].total_cmp(&b.rect[0]));
        out.extend(row);
    }
    out
}
