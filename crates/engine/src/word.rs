//! Phase 2, « Exporter vers Word » : ce que contient chaque page, dit comme un traitement de texte le
//! dirait (paragraphes, listes, tableaux, colonnes, images). `docx` en écrit le fichier ; `xlsx` et
//! `pptx` partent de la même lecture.
//!
//! Un PDF ne connaît que des lettres et des dessins posés à une place. Une page est lue ainsi :
//! - ses traits forment les tableaux ; ceux qui restent soulignent un texte, le barrent ou le séparent ;
//! - ses textes sont rangés en lignes ; un blanc vertical commun à plusieurs lignes sépare des colonnes
//!   de texte, les cases d'un tableau sans traits, ou deux blocs côte à côte ;
//! - chaque colonne est découpée en paragraphes (voir `paragraph`) ;
//! - ses images et ses dessins deviennent des images, dans le texte ou derrière lui.
//!
//! Mesures en points de la page affichée, depuis le haut à gauche.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use anyhow::{Result, bail};
use image::ImageEncoder;
use pdfium_render::prelude::*;

use crate::content::{Matrix, bbox, mul, point};
use crate::detect::{self, Line, R};
use crate::embed::{self, Face};
use crate::pageimages::{clipped, jpeg_components, object_matrix};
use crate::pagetext::TextStyle;
use crate::paragraph::{self, Align, Block, Scene, bullet, fill, letters, right_to_left, space};
use crate::reading::{LinkAction, PageLink};
use crate::textedit::{Obj, font_name, font_style, object_text};
use crate::{Frame, raw_bindings};

const TEXT: i32 = 1;
const PATH: i32 = 2;
const IMAGE: i32 = 3;
const FORM: i32 = 5;
const INVISIBLE: i32 = 3;
const FILLED_AND_STROKED: i32 = 2;
const WIDGET: i32 = 20;
/// Au-delà, les dessins d'une page (plan, carte) font une seule image.
const MANY: usize = 3000;
/// Blanc le plus étroit entre deux colonnes.
const GUTTER: f32 = 7.0;

/* ---------------------------------------------------------------- document lu */

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Style {
    pub face: usize,
    pub size: f32,
    pub color: [u8; 3],
    pub underline: bool,
    pub strike: bool,
    /// 1 : exposant, -1 : indice.
    pub raise: i8,
    /// Espace ajouté entre les lettres.
    pub spacing: f32,
    pub link: Option<Target>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Target {
    Uri(String),
    Page(i32),
}

#[derive(Debug, Clone)]
pub(crate) struct Run {
    pub text: String,
    pub style: Style,
}

/// Puce ou numéro en tête de paragraphe.
#[derive(Debug, Clone)]
pub(crate) struct Marker {
    pub runs: Vec<Run>,
    /// Abscisse de la marque.
    pub x: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Stop {
    Left,
    Right,
    /// Rempli de points de conduite.
    Dots,
}

#[derive(Debug, Clone)]
pub(crate) struct Para {
    pub runs: Vec<Run>,
    pub align: Align,
    pub left: f32,
    pub right: f32,
    /// Retrait de la première ligne.
    pub indent: f32,
    /// Première ligne de base, écart entre les lignes, nombre de lignes.
    pub base: f32,
    pub pitch: f32,
    pub lines: usize,
    /// Ligne de base et texte de chaque ligne, s'il y en a plusieurs.
    pub rows: Vec<(f32, String)>,
    pub tabs: Vec<(f32, Stop)>,
    pub marker: Option<Marker>,
    /// Trait sous le paragraphe : distance au texte, épaisseur, couleur.
    pub rule: Option<(f32, f32, [u8; 3])>,
    pub rtl: bool,
    /// Fin de la dernière ligne (abscisse) et encre du bloc.
    pub end: f32,
    pub ink: R,
}

#[derive(Debug, Clone)]
pub(crate) struct Picture {
    pub bytes: Vec<u8>,
    pub jpeg: bool,
    pub rect: R,
    pub behind: bool,
    pub alt: String,
    /// Signe que ce petit dessin peut être en tête d'un texte.
    pub sign: Option<char>,
    /// Présentation : tracés du dessin, au lieu d'une image.
    pub shapes: Vec<Shape>,
    /// Présentation : éléments d'un même dessin.
    pub group: usize,
}

/// Suite d'un tracé.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Seg {
    Move(f32, f32),
    Line(f32, f32),
    Curve([f32; 6]),
    Close,
}

/// Contour d'une forme.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Pencil {
    pub width: f32,
    pub color: [u8; 3],
    pub alpha: u8,
    /// Longueurs des tirets et des blancs.
    pub dash: Vec<f32>,
    /// Bouts : 0 nets, 1 ronds, 2 carrés.
    pub cap: i32,
}

/// Forme dessinée : tracé, couleur et opacité du fond, contour.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Shape {
    pub rect: R,
    pub path: Vec<Seg>,
    pub fill: Option<([u8; 3], u8)>,
    pub line: Option<Pencil>,
}

/// Texte écrit de travers, une ligne à la fois : départ de sa ligne de base et angle, en degrés dans le
/// sens des aiguilles d'une montre.
#[derive(Debug, Clone)]
pub(crate) struct Tilted {
    pub runs: Vec<Run>,
    pub at: (f32, f32),
    pub angle: f32,
    /// Fin de la ligne de base, pour y accrocher la suite.
    end: (f32, f32),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Stroke {
    Plain,
    Dotted,
    Double,
}

/// Épaisseur, couleur, dessin.
pub(crate) type Border = Option<(f32, [u8; 3], Stroke)>;

#[derive(Debug, Clone)]
pub(crate) struct Cell {
    pub col: usize,
    pub row: usize,
    pub cols: usize,
    pub rows: usize,
    pub rect: R,
    pub fill: Option<[u8; 3]>,
    /// Haut, gauche, bas, droite.
    pub borders: [Border; 4],
    pub items: Vec<Item>,
}

#[derive(Debug, Clone)]
pub(crate) struct Table {
    pub xs: Vec<f32>,
    pub ys: Vec<f32>,
    pub cells: Vec<Cell>,
}

#[derive(Debug, Clone)]
pub(crate) enum Item {
    Para(Para),
    Table(Table),
    /// Image seule dans la hauteur de sa colonne.
    Picture(Picture),
}

impl Item {
    pub fn rect(&self) -> R {
        match self {
            Item::Para(p) => p.ink,
            Item::Table(t) => R { x0: t.xs[0], y0: t.ys[0], x1: t.xs[t.xs.len() - 1], y1: t.ys[t.ys.len() - 1] },
            Item::Picture(p) => p.rect,
        }
    }
}

/// Tranche de page : une ou plusieurs colonnes de texte.
#[derive(Debug, Clone)]
pub(crate) struct Band {
    pub cols: Vec<(f32, f32, Vec<Item>)>,
}

#[derive(Debug, Clone)]
pub(crate) struct Page {
    pub index: i32,
    pub width: f32,
    pub height: f32,
    pub bands: Vec<Band>,
    /// Images posées à une place de la page, dans l'ordre du dessin.
    pub placed: Vec<Picture>,
    /// Présentation : étiquettes des dessins, et textes de travers.
    pub loose: Vec<Item>,
    pub tilted: Vec<Tilted>,
}

/// Lettres d'un texte, avec leur abscisse et leur style.
type Letters = Vec<(char, f32, Style)>;

/// Bilan d'un export.
#[derive(Debug, Clone, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub pages: usize,
    pub chars: usize,
    pub tables: usize,
    pub pictures: usize,
    /// Pages faites d'une image, sans texte reconnu.
    pub scanned: usize,
    pub bytes: u64,
    /// Classeur : feuilles, nombres et dates reconnus, et s'il a bien une feuille par tableau.
    pub sheets: usize,
    pub numbers: usize,
    pub by_table: bool,
}

/// Export en cours : les pages lues une à une, puis le fichier.
#[derive(Default)]
pub struct Export {
    pub(crate) faces: Vec<Face>,
    known: HashMap<String, usize>,
    /// Textes épaissis par un second tracé.
    heavy: HashSet<(i32, u32)>,
    /// Mots déjà lus, et mots composés vus en bout de ligne (moins les mots coupés).
    words: HashMap<String, usize>,
    compounds: i32,
    /// Lettres écrites sur la page avec chaque police.
    used: HashMap<usize, HashSet<char>>,
    /// Capitales seules, trait très noir : voir `look`.
    looks: HashMap<usize, (bool, bool)>,
    pub(crate) pages: Vec<Page>,
    /// Titres d'après les balises : texte réduit à ses lettres, niveau.
    pub(crate) titles: Vec<(String, u8)>,
    /// Pour une présentation : dessins gardés en formes, textes de travers et étiquettes gardés en texte,
    /// blocs rangés chacun dans le cadre qui le porte.
    slides: bool,
    /// Étiquettes des dessins de la page en cours.
    labels: Vec<Obj>,
    pub report: Report,
}

/* ---------------------------------------------------------------- lecture des objets */

struct Leaf {
    h: FPDF_PAGEOBJECT,
    kind: i32,
    rect: R,
    /// De ses mesures à celles de la page.
    m: Matrix,
    /// En partie caché par une découpe ; fondu avec ce qu'il recouvre autrement que par son opacité.
    cut: bool,
    odd: bool,
}

/// Trait droit.
#[derive(Clone)]
struct Rule {
    flat: bool,
    line: Line,
    width: f32,
    color: [u8; 3],
    /// Tirets ou points.
    dashed: bool,
    leaf: usize,
    used: bool,
}

struct Shade {
    rect: R,
    color: [u8; 3],
    alpha: u8,
    leaf: usize,
    used: bool,
}

#[derive(Default)]
struct Ink {
    leaves: Vec<Leaf>,
    texts: Vec<(Obj, usize)>,
    hidden: Vec<(Obj, usize)>,
    heavy: HashSet<(i32, u32)>,
    rules: Vec<Rule>,
    shades: Vec<Shade>,
    /// Autres dessins et images.
    drawn: Vec<usize>,
    /// Petits signes : disque, cercle, carré.
    signs: HashMap<usize, char>,
    /// Angle des textes de travers, par objet.
    tilts: HashMap<usize, f32>,
}

/// Lettre et son avance, d'après la page elle-même.
type Spot = (char, f32, f32);
/// Espace que le fichier n'écrit pas, devinée par PDFium.
const GAP: char = '\u{e000}';
/// Trait d'union de bout de ligne à garder.
const KEPT: char = '\u{e001}';
/// Places des lettres d'un morceau, retrouvées par l'objet et son départ.
type Spots = HashMap<(i32, u32), Vec<Spot>>;

struct Reader<'a> {
    b: &'a dyn PdfiumLibraryBindings,
    frame: Frame,
    tp: FPDF_TEXTPAGE,
    chars: HashMap<usize, Vec<Spot>>,
    spots: Spots,
    out: Ink,
    slides: bool,
}

/// Point d'un objet, sur la page affichée.
fn seen_at(frame: &Frame, m: &Matrix, x: f32, y: f32) -> (f32, f32) {
    let (x, y) = point(m, x as f64, y as f64);
    let (x, y) = frame.to_view(x as f32, y as f32);
    (x, frame.height() - y)
}

fn overlap(a: &R, b: &R) -> bool {
    a.x0 < b.x1 && b.x0 < a.x1 && a.y0 < b.y1 && b.y0 < a.y1
}

fn union(a: &R, b: &R) -> R {
    R { x0: a.x0.min(b.x0), y0: a.y0.min(b.y0), x1: a.x1.max(b.x1), y1: a.y1.max(b.y1) }
}

fn grown(r: &R, d: f32) -> R {
    R { x0: r.x0 - d, y0: r.y0 - d, x1: r.x1 + d, y1: r.y1 + d }
}

fn inside(a: &R, b: &R, tol: f32) -> bool {
    a.x0 >= b.x0 - tol && a.x1 <= b.x1 + tol && a.y0 >= b.y0 - tol && a.y1 <= b.y1 + tol
}

impl Reader<'_> {
    fn down(&self, r: [f64; 4]) -> R {
        let (l, b, r, t) = self.frame.rect_to_view(r[0] as f32, r[1] as f32, r[2] as f32, r[3] as f32);
        let h = self.frame.height();
        R { x0: l, y0: h - t, x1: r, y1: h - b }
    }

    fn at(&self, m: &Matrix, x: f32, y: f32) -> (f32, f32) {
        seen_at(&self.frame, m, x, y)
    }

    fn walk(&mut self, o: FPDF_PAGEOBJECT, parent: &Matrix, depth: u32, odd: bool) {
        let b = self.b;
        let kind = unsafe { b.FPDFPageObj_GetType(o) };
        let m = mul(&object_matrix(b, o), parent);
        if kind == FORM {
            let odd = odd || unsafe { b.FPDFPageObj_HasTransparency(o) } != 0;
            if depth < 8 {
                for i in 0..unsafe { b.FPDFFormObj_CountObjects(o) } {
                    let child = unsafe { b.FPDFFormObj_GetObject(o, i as _) };
                    if !child.is_null() {
                        self.walk(child, &m, depth + 1, odd);
                    }
                }
            }
            return;
        }
        let (mut l, mut bt, mut r, mut t) = (0f32, 0f32, 0f32, 0f32);
        unsafe { b.FPDFPageObj_GetBounds(o, &mut l, &mut bt, &mut r, &mut t) };
        let whole = bbox(parent, &[l as f64, bt as f64, r as f64, t as f64]);
        let seen = clipped(b, o, parent, whole);
        let rect = self.down(seen);
        let leaf = self.out.leaves.len();
        let page = R { x0: 0.0, y0: 0.0, x1: self.frame.width(), y1: self.frame.height() };
        let gone = seen[0] >= seen[2] && whole[0] < whole[2] || seen[1] >= seen[3] && whole[1] < whole[3] || rect.x1 < 0.0 || rect.y1 < 0.0 || rect.x0 > page.x1 || rect.y0 > page.y1;
        let cut = (0..4).any(|i| (seen[i] - whole[i]).abs() > 0.5) || kind == PATH && round_clip(b, o);
        self.out.leaves.push(Leaf { h: o, kind, rect, m, cut, odd });
        if gone {
            return;
        }
        match kind {
            TEXT => self.text(o, &m, self.down(whole), leaf),
            PATH if self.slides && self.white_card(o, &rect) => self.out.drawn.push(leaf),
            PATH => self.path(o, &m, leaf),
            _ => self.out.drawn.push(leaf),
        }
    }

    fn text(&mut self, o: FPDF_PAGEOBJECT, m: &Matrix, r: R, leaf: usize) {
        let b = self.b;
        let mut fs = 0f32;
        unsafe { b.FPDFTextObj_GetFontSize(o, &mut fs) };
        let size = fs.abs() * (m[2] * m[2] + m[3] * m[3]).sqrt() as f32;
        let (x, y) = self.frame.to_view(m[4] as f32, m[5] as f32);
        let (a, mb, c) = match self.frame.rot {
            1 => (m[1], -m[0], m[3]),
            2 => (-m[0], -m[1], -m[2]),
            3 => (-m[1], m[0], -m[3]),
            _ => (m[0], m[1], m[2]),
        };
        // Une police penchée par sa matrice (faux italique) reste horizontale.
        let k = (a * a + mb * mb).sqrt().max(1e-9);
        let horizontal = mb.abs() < k * 5e-3 && c.abs() < k * 0.45 && a * f64::from(fs) > 0.0;
        let h = self.frame.height();
        let obj = Obj { index: leaf as i32, handle: o, text: object_text(b, o, self.tp), l: r.x0, b: h - r.y1, r: r.x1, t: h - r.y0, x, y, size, font: unsafe { b.FPDFTextObj_GetFont(o) }, horizontal, turn: horizontal.then_some(0) };
        if size < 0.5 {
            return;
        }
        let mode = unsafe { b.FPDFTextObj_GetTextRenderMode(o) };
        let hidden = mode == INVISIBLE;
        // Ni penché, ni en miroir : il s'écrirait de même, tourné.
        let (u, v) = ((m[0] * f64::from(fs), m[1] * f64::from(fs)), (m[2] * f64::from(fs), m[3] * f64::from(fs)));
        let (lu, lv) = (u.0.hypot(u.1), v.0.hypot(v.1));
        if !horizontal && !hidden && u.0 * v.1 - u.1 * v.0 > 0.0 && (u.0 * v.0 + u.1 * v.1).abs() < lu * lv * 0.05 && (lu / lv - 1.0).abs() < 0.15 {
            let (p, q) = (self.at(m, 0.0, 0.0), self.at(m, fs, 0.0));
            self.out.tilts.insert(leaf, (q.1 - p.1).atan2(q.0 - p.0).to_degrees());
        }
        let pieces = if horizontal { self.pieces(&obj) } else { vec![obj] };
        // Rempli et tracé : du faux gras aussi.
        if mode == FILLED_AND_STROKED {
            self.out.heavy.extend(pieces.iter().map(|o| (o.index, o.l.to_bits())));
        }
        let to = if hidden { &mut self.out.hidden } else { &mut self.out.texts };
        to.extend(pieces.into_iter().map(|o| (o, leaf)));
    }

    /// Place de chaque lettre de la page, objet par objet.
    fn read_chars(&mut self) {
        let b = self.b;
        let mut last: Option<usize> = None;
        let mut height = 0f32;
        for i in 0..unsafe { b.FPDFText_CountChars(self.tp) }.max(0) {
            let c = char::from_u32(unsafe { b.FPDFText_GetUnicode(self.tp, i) }).unwrap_or('\u{fffd}');
            if unsafe { b.FPDFText_IsGenerated(self.tp, i) } == 1 {
                if let Some(l) = last.filter(|_| c == ' ').and_then(|k| self.chars.get_mut(&k)) {
                    let x = l.last().map_or(0.0, |s| s.2);
                    l.push((GAP, x, x));
                }
                continue;
            }
            let o = unsafe { b.FPDFText_GetTextObject(self.tp, i) };
            let (mut x, mut y) = (0f64, 0f64);
            let mut r = FS_RECTF { left: 0.0, top: 0.0, right: 0.0, bottom: 0.0 };
            if o.is_null() || unsafe { b.FPDFText_GetCharOrigin(self.tp, i, &mut x, &mut y) } == 0 {
                continue;
            }
            let x0 = self.frame.to_view(x as f32, y as f32).0;
            let boxed = unsafe { b.FPDFText_GetLooseCharBox(self.tp, i, &mut r) } != 0;
            // Partie masquée d'une page rognée.
            if boxed && !self.frame.shows(r.left, r.bottom, r.right, r.top) {
                continue;
            }
            let x1 = if boxed { self.down([r.left as f64, r.bottom.min(r.top) as f64, r.right as f64, r.top.max(r.bottom) as f64]).x1 } else { x0 };
            // Un exposant collé au mot : PDFium croit voir une espace, les avances disent que non.
            let tall = (r.top - r.bottom).abs();
            let raised = (tall - height).abs() > height.max(tall) * 0.2;
            height = tall;
            if let Some(l) = last.filter(|k| raised && *k != o as usize).and_then(|k| self.chars.get_mut(&k))
                && l.last().is_some_and(|s| s.0 == GAP && (x0 - s.1).abs() < tall * 0.08)
            {
                l.pop();
            }
            self.chars.entry(o as usize).or_default().push((c, x0, x1.max(x0)));
            last = Some(o as usize);
        }
    }

    /// Un objet peut porter toute une rangée d'un tableau : un morceau par case.
    fn pieces(&mut self, o: &Obj) -> Vec<Obj> {
        let Some(chars) = self.chars.get(&(o.handle as usize)) else { return vec![o.clone()] };
        let solid = |c: char| !space(c) && !c.is_control() && c != GAP;
        let ordered = chars.iter().filter(|c| solid(c.0)).is_sorted_by(|a, b| a.1 <= b.1 + o.size * 0.1);
        if chars.iter().any(|c| right_to_left(c.0)) {
            // Droite à gauche : l'espace devinée est entre ses voisines, où qu'elles soient.
            let mut out = chars.clone();
            for i in 0..out.len() {
                if out[i].0 == GAP {
                    let x = match (i.checked_sub(1).map(|k| chars[k]), chars.get(i + 1)) {
                        (Some(a), Some(b)) => (a.1.max(b.1) + a.2.min(b.2)) / 2.0,
                        (Some(a), None) => a.1 - 0.01,
                        _ => chars[i].1,
                    };
                    out[i] = (' ', x, x);
                }
            }
            let piece = Obj { text: out.iter().map(|c| c.0).collect(), ..o.clone() };
            self.spots.insert((piece.index, piece.l.to_bits()), out);
            return vec![piece];
        }
        if !ordered || !chars.iter().any(|c| solid(c.0)) {
            return vec![o.clone()];
        }
        // Lettres espacées : PDFium devine une espace après chacune. Seuls les blancs plus larges
        // que les autres séparent des mots.
        let real: Vec<Spot> = chars.iter().filter(|c| solid(c.0)).copied().collect();
        let guessed = chars.windows(2).filter(|w| solid(w[0].0) && w[1].0 == GAP).count();
        let spread: Vec<Spot> = if real.len() >= 4 && guessed * 10 >= real.len() * 6 {
            let mut holes: Vec<f32> = real.windows(2).map(|w| w[1].1 - w[0].2).collect();
            holes.sort_by(f32::total_cmp);
            let wide = holes[holes.len() / 2] * 1.4 + o.size * 0.12;
            let mut out: Vec<Spot> = Vec::with_capacity(real.len());
            for c in real {
                if out.last().is_some_and(|l| c.1 - l.2 > wide) {
                    out.push((' ', out[out.len() - 1].2, c.1));
                }
                out.push(c);
            }
            out
        } else {
            chars.clone()
        };
        let mut parts: Vec<Vec<Spot>> = vec![Vec::new()];
        let mut end: Option<f32> = None;
        for (c, a, b) in spread {
            let far = solid(c) && end.is_some_and(|e| a - e > o.size * 0.36);
            if far {
                parts.push(Vec::new());
            }
            if solid(c) || c == '\u{2}' {
                end = Some(b);
            }
            parts.last_mut().unwrap().push((c, a, b));
        }
        let count = parts.len();
        let mut out = Vec::new();
        for (i, mut p) in parts.into_iter().enumerate() {
            while i + 1 < count && p.last().is_some_and(|c| c.0 == GAP || space(c.0)) {
                p.pop();
            }
            p.iter_mut().filter(|c| c.0 == GAP).for_each(|c| c.0 = ' ');
            let Some(first) = p.iter().find(|c| solid(c.0)).copied() else { continue };
            let mut piece = Obj { text: p.iter().map(|c| c.0).collect(), ..o.clone() };
            // Bords d'après les avances : l'encre d'un point ou d'un « 1 » laisse croire à une espace.
            piece.l = first.1;
            piece.r = p.iter().rev().find(|c| solid(c.0) || c.0 == '\u{2}').map_or(o.r, |c| c.2);
            if i > 0 {
                piece.x = first.1;
            }
            self.spots.insert((piece.index, piece.l.to_bits()), p);
            out.push(piece);
        }
        out
    }

    /// Aplat blanc posé sur un fond : sur du papier il ne se verrait pas, sur une diapositive si.
    fn white_card(&self, o: FPDF_PAGEOBJECT, r: &R) -> bool {
        let b = self.b;
        let (mut fills, mut stroke) = (0i32, 0i32);
        let [mut red, mut green, mut blue, mut a] = [0u32; 4];
        unsafe { b.FPDFPath_GetDrawMode(o, &mut fills, &mut stroke) };
        let white = fills != 0 && unsafe { b.FPDFPageObj_GetFillColor(o, &mut red, &mut green, &mut blue, &mut a) } != 0 && red.min(green).min(blue) > 250 && a > 12;
        white && self.covers(r)
    }

    /// Quelque chose est-il déjà dessiné sous `r` ?
    fn covers(&self, r: &R) -> bool {
        // Les derniers dessinés seulement : une carte en a des dizaines de milliers.
        const LAST: usize = 1500;
        let r = grown(r, 0.2);
        self.out.shades.iter().rev().take(LAST).any(|s| overlap(&s.rect, &r)) || self.out.drawn.iter().rev().take(LAST).any(|l| overlap(&self.out.leaves[*l].rect, &r))
    }

    fn path(&mut self, o: FPDF_PAGEOBJECT, m: &Matrix, leaf: usize) {
        let b = self.b;
        let (mut fills, mut stroke) = (0i32, 0i32);
        unsafe { b.FPDFPath_GetDrawMode(o, &mut fills, &mut stroke) };
        let opacity = std::cell::Cell::new(255u8);
        let color = |get: &dyn Fn(&mut u32, &mut u32, &mut u32, &mut u32)| {
            let (mut r, mut g, mut bl, mut a) = (0u32, 0u32, 0u32, 255u32);
            get(&mut r, &mut g, &mut bl, &mut a);
            opacity.set(a.min(255) as u8);
            (a > 12).then_some([r as u8, g as u8, bl as u8])
        };
        let rect = self.out.leaves[leaf].rect;
        // Un trait blanc ne se voit que sur un fond.
        let line = (stroke != 0).then(|| color(&|r, g, bl, a| unsafe { b.FPDFPageObj_GetStrokeColor(o, r, g, bl, a); })).flatten().filter(|c| c.iter().any(|v| *v < 250) || self.covers(&rect));
        let tint = (fills != 0).then(|| color(&|r, g, bl, a| unsafe { b.FPDFPageObj_GetFillColor(o, r, g, bl, a); })).flatten();
        if line.is_none() && tint.is_none_or(|c| c.iter().all(|v| *v > 250)) {
            return;
        }
        if (rect.w() - rect.h()).abs() < 0.8 && (1.5..7.0).contains(&rect.w()) {
            let n = unsafe { b.FPDFPath_CountSegments(o) };
            let round = (0..n).any(|i| unsafe { b.FPDFPathSegment_GetType(b.FPDFPath_GetPathSegment(o, i)) } == 1);
            match (round, tint.is_some()) {
                (true, true) => self.out.signs.insert(leaf, '•'),
                (true, false) => self.out.signs.insert(leaf, '◦'),
                (false, true) if n <= 5 => self.out.signs.insert(leaf, '▪'),
                _ => None,
            };
        }
        let mut width = 0f32;
        unsafe { b.FPDFPageObj_GetStrokeWidth(o, &mut width) };
        let width = (width * ((m[0] * m[3] - m[1] * m[2]).abs().sqrt() as f32)).clamp(0.25, 60.0);
        // Contours de la forme.
        let mut subs: Vec<(Vec<(f32, f32)>, bool)> = Vec::new();
        let mut curved = false;
        for i in 0..unsafe { b.FPDFPath_CountSegments(o) }.min(4000) {
            let s = unsafe { b.FPDFPath_GetPathSegment(o, i) };
            let (mut x, mut y) = (0f32, 0f32);
            if s.is_null() || unsafe { b.FPDFPathSegment_GetPoint(s, &mut x, &mut y) } == 0 {
                continue;
            }
            let p = self.at(m, x, y);
            match unsafe { b.FPDFPathSegment_GetType(s) } {
                2 => subs.push((vec![p], false)),
                kind => {
                    curved |= kind == 1;
                    if let Some(s) = subs.last_mut() {
                        s.0.push(p);
                    }
                }
            }
            if unsafe { b.FPDFPathSegment_GetClose(s) } != 0
                && let Some(s) = subs.last_mut()
            {
                s.1 = true;
            }
        }
        subs.retain(|s| s.0.len() > 1);
        let dashed = line.is_some() && unsafe { b.FPDFPageObj_GetDashCount(o) } > 0;
        let (mut rules, mut shades) = (Vec::new(), Vec::new());
        let mut rule = |r: &R, width: f32, color: [u8; 3]| {
            let flat = r.w() >= r.h();
            let (x, y) = r.mid();
            let line = if flat { Line { at: y, a: r.x0, b: r.x1 } } else { Line { at: x, a: r.y0, b: r.y1 } };
            rules.push(Rule { flat, line, width, color, dashed, leaf, used: false });
        };
        let mut plain = !curved && subs.len() <= 400;
        for (p, closed) in &subs {
            if !plain {
                break;
            }
            let r = detect::bounds(p);
            let corner = |&(x, y): &(f32, f32)| ((x - r.x0).abs() < 0.5 || (x - r.x1).abs() < 0.5) && ((y - r.y0).abs() < 0.5 || (y - r.y1).abs() < 0.5);
            let boxed = (4..=6).contains(&p.len()) && p.iter().all(corner) && r.w() > 0.0 && r.h() > 0.0;
            // Un trait est souvent dessiné comme un rectangle très fin.
            if let (Some(c), None, true) = (tint, line, r.w().min(r.h()) <= 3.0 && r.w().max(r.h()) >= 4.0 * r.w().min(r.h()) && (boxed || p.len() == 2)) {
                rule(&r, r.w().min(r.h()).max(0.25), c);
                continue;
            }
            if boxed && let Some(c) = tint {
                let r = R { x0: r.x0.max(rect.x0), y0: r.y0.max(rect.y0), x1: r.x1.min(rect.x1), y1: r.y1.min(rect.y1) };
                shades.push(Shade { rect: r, color: c, alpha: opacity.get(), leaf, used: false });
            } else if tint.is_some() {
                plain = false;
            }
            if let Some(c) = line {
                let ends = (*closed && p.len() > 2).then(|| [p[p.len() - 1], p[0]]);
                for w in p.windows(2).map(|w| [w[0], w[1]]).chain(ends) {
                    let s = detect::bounds(&w);
                    if s.w().max(s.h()) < 0.1 {
                        continue;
                    }
                    if s.w().min(s.h()) > 0.6 {
                        plain = false;
                        break;
                    }
                    rule(&s, width, c);
                }
            }
        }
        if plain && !subs.is_empty() {
            self.out.rules.append(&mut rules);
            self.out.shades.append(&mut shades);
        } else {
            let d = if line.is_some() { width / 2.0 } else { 0.0 };
            self.out.leaves[leaf].rect = grown(&rect, d);
            self.out.drawn.push(leaf);
        }
    }
}

/* ---------------------------------------------------------------- formes */

/// L'objet est-il découpé par autre chose qu'un rectangle ?
fn round_clip(b: &dyn PdfiumLibraryBindings, o: FPDF_PAGEOBJECT) -> bool {
    let clip = unsafe { b.FPDFPageObj_GetClipPath(o) };
    !clip.is_null()
        && (0..unsafe { b.FPDFClipPath_CountPaths(clip) }).any(|i| {
            let n = unsafe { b.FPDFClipPath_CountPathSegments(clip, i) };
            n > 6 || (0..n).any(|j| unsafe { b.FPDFPathSegment_GetType(b.FPDFClipPath_GetPathSegment(clip, i, j)) } == 1)
        })
}

/// Coins d'un tracé, sous-tracé par sous-tracé.
fn corners(path: &[Seg]) -> Vec<Vec<(f32, f32)>> {
    let mut out: Vec<Vec<(f32, f32)>> = Vec::new();
    for s in path {
        match s {
            Seg::Move(x, y) => out.push(vec![(*x, *y)]),
            Seg::Line(x, y) => out.last_mut().into_iter().for_each(|l| l.push((*x, *y))),
            Seg::Curve(c) => out.last_mut().into_iter().for_each(|l| l.extend([(c[0], c[1]), (c[2], c[3]), (c[4], c[5])])),
            Seg::Close => {}
        }
    }
    out
}

/// Aire signée d'un contour.
fn turn(p: &[(f32, f32)]) -> f32 {
    (0..p.len()).map(|i| (p[i], p[(i + 1) % p.len()])).map(|(a, b)| a.0 * b.1 - b.0 * a.1).sum::<f32>() / 2.0
}

/// Tracé d'un objet de la page, s'il peut être redessiné à l'identique : ni motif, ni dégradé, ni fusion
/// de couleurs, ni découpe.
fn outline(b: &dyn PdfiumLibraryBindings, frame: &Frame, leaf: &Leaf) -> Option<Shape> {
    let o = leaf.h;
    if leaf.kind != PATH || leaf.odd {
        return None;
    }
    let (mut fills, mut stroke) = (0i32, 0i32);
    unsafe { b.FPDFPath_GetDrawMode(o, &mut fills, &mut stroke) };
    let color = |line: bool| {
        let [mut r, mut g, mut bl, mut a] = [0u32; 4];
        let ok = unsafe { if line { b.FPDFPageObj_GetStrokeColor(o, &mut r, &mut g, &mut bl, &mut a) } else { b.FPDFPageObj_GetFillColor(o, &mut r, &mut g, &mut bl, &mut a) } } != 0;
        // PDFium donne ce gris-là aux motifs et aux dégradés.
        (ok && [r, g, bl] != [191; 3]).then_some(([r as u8, g as u8, bl as u8], a.min(255) as u8))
    };
    let fill = if fills != 0 { Some(color(false)?) } else { None };
    let pen = if stroke != 0 { Some(color(true)?) } else { None };
    let solid = fill.is_none_or(|c| c.1 == 255) && pen.is_none_or(|c| c.1 == 255);
    if solid && unsafe { b.FPDFPageObj_HasTransparency(o) } != 0 {
        return None;
    }
    let m = &leaf.m;
    let scale = (m[0] * m[3] - m[1] * m[2]).abs().sqrt() as f32;
    let line = match pen {
        None => None,
        Some((color, alpha)) => {
            // Étiré dans un seul sens, un trait n'a plus partout la même épaisseur.
            let (p, q) = (m[0].hypot(m[1]), m[2].hypot(m[3]));
            if p.max(q) > p.min(q) * 1.15 {
                return None;
            }
            let mut width = 0f32;
            unsafe { b.FPDFPageObj_GetStrokeWidth(o, &mut width) };
            let n = unsafe { b.FPDFPageObj_GetDashCount(o) }.clamp(0, 16) as usize;
            let mut dash = vec![0f32; n];
            if n > 0 {
                unsafe { b.FPDFPageObj_GetDashArray(o, dash.as_mut_ptr(), n) };
            }
            dash.iter_mut().for_each(|d| *d *= scale);
            if dash.iter().sum::<f32>() <= 0.0 {
                dash.clear();
            }
            Some(Pencil { width: (width * scale).max(0.25), color, alpha, dash, cap: unsafe { b.FPDFPageObj_GetLineCap(o) } })
        }
    };
    let count = unsafe { b.FPDFPath_CountSegments(o) };
    if count > 6000 {
        return None;
    }
    let mut path: Vec<Seg> = Vec::with_capacity(count.max(0) as usize);
    let mut bend: Vec<(f32, f32)> = Vec::new();
    for i in 0..count {
        let s = unsafe { b.FPDFPath_GetPathSegment(o, i) };
        let (mut x, mut y) = (0f32, 0f32);
        if s.is_null() || unsafe { b.FPDFPathSegment_GetPoint(s, &mut x, &mut y) } == 0 {
            return None;
        }
        let (x, y) = seen_at(frame, m, x, y);
        if !(x.abs() < 2e4 && y.abs() < 2e4) {
            return None;
        }
        match unsafe { b.FPDFPathSegment_GetType(s) } {
            2 => path.push(Seg::Move(x, y)),
            1 => {
                bend.push((x, y));
                if let [p, q, r] = bend[..] {
                    path.push(Seg::Curve([p.0, p.1, q.0, q.1, r.0, r.1]));
                    bend.clear();
                }
            }
            _ => path.push(Seg::Line(x, y)),
        }
        if unsafe { b.FPDFPathSegment_GetClose(s) } != 0 {
            path.push(Seg::Close);
        }
    }
    let subs = corners(&path);
    let rect = detect::bounds(&subs.concat());
    if leaf.cut {
        // Un rectangle sans contour reste un rectangle une fois découpé.
        let [one] = &subs[..] else { return None };
        let square = |p: &(f32, f32)| ((p.0 - rect.x0).abs() < 0.1 || (p.0 - rect.x1).abs() < 0.1) && ((p.1 - rect.y0).abs() < 0.1 || (p.1 - rect.y1).abs() < 0.1);
        if line.is_some() || one.len() > 5 || !one.iter().all(square) || round_clip(b, o) {
            return None;
        }
        let r = leaf.rect;
        let path = vec![Seg::Move(r.x0, r.y0), Seg::Line(r.x1, r.y0), Seg::Line(r.x1, r.y1), Seg::Line(r.x0, r.y1), Seg::Close];
        return Some(Shape { rect: r, path, fill, line });
    }
    // Deux contours de même sens qui se recouvrent : une présentation y ferait un trou.
    if fills == 2 && subs.len() > 1 {
        if subs.len() > 400 {
            return None;
        }
        let all: Vec<(R, bool)> = subs.iter().map(|s| (detect::bounds(s), turn(s) > 0.0)).collect();
        if (0..all.len()).any(|i| (0..i).any(|k| all[i].1 == all[k].1 && overlap(&all[i].0, &all[k].0))) {
            return None;
        }
    }
    Some(Shape { rect, path, fill, line })
}

/* ---------------------------------------------------------------- images */

/// Dessine les seuls objets `keep` dans le cadre `r`.
fn painted(page: &PdfPage, leaves: &[Leaf], keep: &HashSet<usize>, r: &R, scale: f32) -> Result<(u32, u32, Vec<u8>)> {
    let b = raw_bindings();
    let (w, h) = ((r.w() * scale).round().max(1.0) as i32, (r.h() * scale).round().max(1.0) as i32);
    for (i, l) in leaves.iter().enumerate() {
        unsafe { b.FPDFPageObj_SetIsActive(l.h, keep.contains(&i) as i32) };
    }
    let run = || -> Result<Vec<u8>> {
        let mut bitmap = PdfBitmap::empty(w, h, PdfBitmapFormat::BGRA).map_err(|e| anyhow::anyhow!("{e:?}"))?;
        let config = PdfRenderConfig::new()
            .scale_page_by_factor(scale)
            .set_origin((-r.x0 * scale).round() as i32, (-r.y0 * scale).round() as i32)
            .set_clear_color(PdfColor::new(255, 255, 255, 0))
            // Sans cela, l'origine demandée est ignorée ; les champs sont déjà fondus dans la page.
            .render_form_data(true)
            .render_annotations(false);
        page.render_into_bitmap_with_config(&mut bitmap, &config).map_err(|e| anyhow::anyhow!("{e:?}"))?;
        Ok(bitmap.as_raw_bytes())
    };
    let out = run();
    for l in leaves {
        unsafe { b.FPDFPageObj_SetIsActive(l.h, 1) };
    }
    Ok((w as u32, h as u32, out?))
}

fn encoded(w: u32, h: u32, rgba: &[u8], photo: bool) -> Result<(Vec<u8>, bool)> {
    let mut out = Vec::new();
    let px = rgba.as_chunks::<4>().0;
    let opaque = px.iter().all(|p| p[3] == 255);
    if opaque && photo {
        let rgb: Vec<u8> = px.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 88).encode(&rgb, w, h, image::ExtendedColorType::Rgb8)?;
        return Ok((out, true));
    }
    if opaque {
        let rgb: Vec<u8> = px.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
        image::codecs::png::PngEncoder::new(&mut out).write_image(&rgb, w, h, image::ExtendedColorType::Rgb8)?;
    } else {
        image::codecs::png::PngEncoder::new(&mut out).write_image(rgba, w, h, image::ExtendedColorType::Rgba8)?;
    }
    Ok((out, false))
}

/// JPEG d'origine d'une image, si Word peut le montrer tel quel.
fn original(o: FPDF_PAGEOBJECT) -> (Option<Vec<u8>>, bool) {
    let b = raw_bindings();
    let mut buf = [0u8; 32];
    let photo = (0..unsafe { b.FPDFImageObj_GetImageFilterCount(o) }).any(|i| {
        let n = unsafe { b.FPDFImageObj_GetImageFilter(o, i, buf.as_mut_ptr() as _, 32) } as usize;
        matches!(&buf[..n.saturating_sub(1).min(31)], b"DCTDecode" | b"DCT" | b"JPXDecode")
    });
    if unsafe { b.FPDFImageObj_GetImageFilterCount(o) } != 1 || !photo {
        return (None, photo);
    }
    let n = unsafe { b.FPDFImageObj_GetImageDataRaw(o, std::ptr::null_mut(), 0) };
    let mut raw = vec![0u8; n as usize];
    unsafe { b.FPDFImageObj_GetImageDataRaw(o, raw.as_mut_ptr() as _, n) };
    let good = raw.starts_with(&[0xFF, 0xD8]) && matches!(jpeg_components(&raw), Some(1 | 3));
    (good.then_some(raw), photo)
}

/// Objets de texte cachés par une image opaque `r` dessinée après eux.
fn hidden_under(ink: &Ink, ph: f32, from: usize, r: &R) -> Vec<usize> {
    ink.texts.iter().filter(|(o, l)| !blank(o) && *l < from && inside(&R { x0: o.l, y0: ph - o.t, x1: o.r, y1: ph - o.b }, r, 0.5)).map(|t| t.1).collect()
}

/// Image des seuls objets `keep`, à la finesse des images qu'ils contiennent ; vrai si elle est opaque.
fn raster(page: &PdfPage, frame: &Frame, ink: &Ink, keep: &HashSet<usize>, r: R) -> Result<Option<(Picture, bool)>> {
    let b = raw_bindings();
    let images = keep.iter().filter(|l| ink.leaves[**l].kind == IMAGE).count();
    let one = (keep.len() == 1).then(|| *keep.iter().next().unwrap());
    let mut scale = 200.0 / 72.0;
    let mut photo = false;
    let mut raw = None;
    if images == keep.len() {
        // À la finesse de l'image elle-même.
        let mut best = 0f32;
        for l in keep {
            let leaf = &ink.leaves[*l];
            let (mut iw, mut ih) = (0u32, 0u32);
            unsafe { b.FPDFImageObj_GetImagePixelSize(leaf.h, &mut iw, &mut ih) };
            let all = R { x0: 0.0, y0: 0.0, x1: leaf.rect.w().max(1.0), y1: leaf.rect.h().max(1.0) };
            best = best.max((iw as f32 * ih as f32 / all.area()).sqrt());
            let (data, p) = original(leaf.h);
            photo |= p;
            if one.is_some() {
                raw = data;
            }
        }
        scale = best.clamp(1.0, 330.0 / 72.0);
    }
    scale = scale.min((8e6 / r.area().max(1.0)).sqrt());
    let (w, h, rgba) = painted(page, &ink.leaves, keep, &r, scale)?;
    if rgba.as_chunks::<4>().0.iter().all(|p| p[3] < 8 || p[..3].iter().all(|v| *v > 252)) {
        return Ok(None);
    }
    let opaque = rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 255);
    let upright = one.is_some_and(|l| {
        let m = object_matrix(b, ink.leaves[l].h);
        let whole = bbox(&m, &[0.0, 0.0, 1.0, 1.0]);
        frame.rot == 0 && m[1].abs() < 1e-3 && m[2].abs() < 1e-3 && m[0] > 0.0 && m[3] > 0.0 && ((whole[2] - whole[0]) as f32 - r.w()).abs() < 0.7 && ((whole[3] - whole[1]) as f32 - r.h()).abs() < 0.7
    });
    let (bytes, jpeg) = match raw.filter(|_| opaque && upright) {
        Some(raw) => (raw, true),
        None => encoded(w, h, &rgba, photo)?,
    };
    Ok(Some((Picture { bytes, jpeg, rect: r, behind: false, alt: String::new(), sign: None, shapes: Vec::new(), group: 0 }, opaque)))
}

/// Partie d'un dessin de présentation.
enum Piece {
    Shapes(Vec<Shape>),
    /// Objets qui ne peuvent être qu'une image.
    Leaves(HashSet<usize>),
}

fn blended(b: &dyn PdfiumLibraryBindings, leaf: &Leaf) -> bool {
    leaf.odd || unsafe { b.FPDFPageObj_HasTransparency(leaf.h) } != 0
}

/// Découpe un dessin, de l'arrière vers l'avant, en formes et en images. `None` : trop de tracés, ou trop
/// de morceaux qui n'en sont pas.
fn traced(b: &dyn PdfiumLibraryBindings, frame: &Frame, ink: &Ink, keep: &HashSet<usize>, spent: &mut usize) -> Option<Vec<(R, Piece)>> {
    const SHAPES: usize = 400;
    const POINTS: usize = 30_000;
    let mut order: Vec<usize> = keep.iter().copied().collect();
    order.sort_unstable();
    if order.len() > SHAPES {
        return None;
    }
    let mut out: Vec<(R, Piece)> = Vec::new();
    let mut cost = 0;
    for l in order {
        let leaf = &ink.leaves[l];
        match outline(b, frame, leaf) {
            Some(s) => {
                cost += s.path.len() + 20;
                if s.fill.is_none() && s.line.is_none() || s.path.len() < 2 {
                    continue;
                }
                let rect = grown(&s.rect, s.line.as_ref().map_or(0.0, |l| l.width / 2.0));
                match out.last_mut() {
                    Some((r, Piece::Shapes(v))) => {
                        *r = union(r, &rect);
                        v.push(s);
                    }
                    _ => out.push((rect, Piece::Shapes(vec![s]))),
                }
            }
            // Fondu avec ce qu'il recouvre (ombre, « produit ») : seul, il n'aurait pas le même aspect.
            None if blended(b, leaf) && out.iter().any(|p| overlap(&p.0, &leaf.rect)) => return None,
            None => match out.last_mut() {
                Some((r, Piece::Leaves(v))) if leaf.kind != IMAGE && v.iter().all(|l| ink.leaves[*l].kind != IMAGE) => {
                    *r = union(r, &leaf.rect);
                    v.insert(l);
                }
                _ => out.push((leaf.rect, Piece::Leaves(HashSet::from([l])))),
            },
        }
    }
    if *spent + cost > POINTS || out.len() > 60 {
        return None;
    }
    *spent += cost;
    Some(out)
}

impl Export {
    /// Images de la page : dessins et photos voisins réunis, avec les étiquettes des schémas.
    fn pictures(&mut self, page: &PdfPage, frame: &Frame, ink: &mut Ink) -> Result<Vec<Picture>> {
        let b = raw_bindings();
        let (pw, ph) = (frame.width(), frame.height());
        let whole = R { x0: 0.0, y0: 0.0, x1: pw, y1: ph };
        struct Part {
            rect: R,
            leaf: usize,
            /// Aplat sous un texte : jamais réuni aux dessins posés dessus.
            under: bool,
        }
        let mut parts: Vec<Part> = Vec::new();
        let words: Vec<R> = ink.texts.iter().filter(|(o, _)| o.horizontal && !o.text.trim().is_empty()).map(|(o, _)| R { x0: o.l, y0: ph - o.t, x1: o.r, y1: ph - o.b }).collect();
        for l in &ink.drawn {
            let r = ink.leaves[*l].rect;
            let under = r.area() > whole.area() * 0.5;
            parts.push(Part { rect: r, leaf: *l, under });
        }
        let mut seen: HashSet<usize> = HashSet::new();
        for s in ink.shades.iter().filter(|s| !s.used && s.color.iter().any(|v| *v < 250)) {
            let under = s.rect.area() > whole.area() * 0.5 || words.iter().any(|w| inside(w, &s.rect, 1.0));
            parts.push(Part { rect: s.rect, leaf: s.leaf, under });
            seen.insert(s.leaf);
        }
        for r in ink.rules.iter().filter(|r| !r.used && !seen.contains(&r.leaf)) {
            let d = r.width / 2.0;
            let rect = if r.flat { R { x0: r.line.a, y0: r.line.at - d, x1: r.line.b, y1: r.line.at + d } } else { R { x0: r.line.at - d, y0: r.line.a, x1: r.line.at + d, y1: r.line.b } };
            parts.push(Part { rect, leaf: r.leaf, under: false });
        }
        // Texte penché ou vertical : dessiné avec le reste.
        for (o, leaf) in ink.texts.iter().filter(|(o, _)| !o.horizontal && !o.text.trim().is_empty()) {
            let r = R { x0: o.l, y0: ph - o.t, x1: o.r, y1: ph - o.b };
            parts.push(Part { rect: r, leaf: *leaf, under: r.area() > whole.area() * 0.1 });
        }
        parts.retain(|p| overlap(&grown(&p.rect, 0.1), &whole));
        parts.sort_by_key(|p| p.leaf);
        // Dessins qui se touchent, ou lettres d'un logo : un seul.
        let reach = |p: &R, q: &R| (p.h().min(q.h()) * 0.3).clamp(2.0, 14.0);
        let mut id: Vec<usize> = (0..parts.len()).collect();
        fn root(id: &mut [usize], mut i: usize) -> usize {
            while id[i] != i {
                id[i] = id[id[i]];
                i = id[i];
            }
            i
        }
        if parts.len() > MANY {
            id.fill(0);
        } else {
            for i in 0..parts.len() {
                for j in i + 1..parts.len() {
                    let (p, q) = (&parts[i], &parts[j]);
                    if p.leaf == q.leaf || (p.under == q.under && !p.under && overlap(&grown(&p.rect, reach(&p.rect, &q.rect)), &q.rect)) {
                        let (a, b) = (root(&mut id, i), root(&mut id, j));
                        id[a.max(b)] = a.min(b);
                    }
                }
            }
        }
        // Fond posé entre deux dessins d'un même groupe : il en fait partie, sinon il en cacherait un bout.
        let mut reach: BTreeMap<usize, (usize, usize, R)> = BTreeMap::new();
        for (i, p) in parts.iter().enumerate() {
            let k = root(&mut id, i);
            let e = reach.entry(k).or_insert((p.leaf, p.leaf, p.rect));
            *e = (e.0.min(p.leaf), e.1.max(p.leaf), union(&e.2, &p.rect));
        }
        for i in (0..parts.len()).filter(|i| parts[*i].under) {
            let (k, p) = (root(&mut id, i), &parts[i]);
            for (g, e) in &reach {
                if *g != k && e.0 < p.leaf && p.leaf < e.1 && overlap(&e.2, &p.rect) {
                    let (a, b) = (root(&mut id, k), root(&mut id, *g));
                    id[a.max(b)] = a.min(b);
                }
            }
        }
        let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for i in 0..parts.len() {
            groups.entry(root(&mut id, i)).or_default().push(i);
        }
        let mut out: Vec<Picture> = Vec::new();
        let mut taken: HashSet<usize> = HashSet::new();
        // Tracés déjà gardés sur la page : au-delà, un plan ou une carte reste une image.
        let mut spent = 0;
        for g in groups.values() {
            let r = g.iter().map(|i| parts[*i].rect).reduce(|a, b| union(&a, &b)).unwrap();
            let r = R { x0: r.x0.max(0.0), y0: r.y0.max(0.0), x1: r.x1.min(pw), y1: r.y1.min(ph) };
            if r.w().max(r.h()) < 1.0 {
                continue;
            }
            let mut keep: HashSet<usize> = g.iter().map(|i| parts[*i].leaf).collect();
            let images = keep.iter().filter(|l| ink.leaves[**l].kind == IMAGE).count();
            let mut alt = String::new();
            // Schéma, logo : ses étiquettes en font partie.
            let schema = images < keep.len() && (keep.len() > 5 || keep.iter().any(|l| ink.drawn.contains(l))) && !g.iter().any(|i| parts[*i].under) && r.area() < whole.area() * 0.7;
            if schema && self.slides {
                let near = grown(&r, 3.0);
                let labels: Vec<(Obj, usize)> = ink.texts.iter().filter(|(o, l)| !taken.contains(l) && o.horizontal && !blank(o) && near.holds(((o.l + o.r) / 2.0, ph - (o.t + o.b) / 2.0))).cloned().collect();
                let letters: usize = labels.iter().map(|(o, _)| o.text.trim().chars().count()).sum();
                let area: f32 = labels.iter().map(|(o, _)| (o.r - o.l) * (o.t - o.b)).sum();
                // Chaque étiquette restera un texte, à sa place dans le dessin.
                if labels.len() > 2 && letters < 500 && area < r.area() * 0.3 {
                    taken.extend(labels.iter().map(|l| l.1));
                    self.labels.extend(labels.into_iter().map(|l| l.0));
                }
            } else if schema {
                let near = grown(&r, 3.0);
                let labels: Vec<&(Obj, usize)> = ink.texts.iter().filter(|(o, l)| !taken.contains(l) && o.horizontal && !o.text.trim().is_empty() && near.holds(((o.l + o.r) / 2.0, ph - (o.t + o.b) / 2.0))).collect();
                let letters: usize = labels.iter().map(|(o, _)| o.text.trim().chars().count()).sum();
                let area: f32 = labels.iter().map(|(o, _)| (o.r - o.l) * (o.t - o.b)).sum();
                let wide = labels.iter().any(|(o, _)| o.r - o.l > 200.0 || o.size > 18.0);
                if labels.len() > 2 && letters < 500 && area < r.area() * 0.3 && !wide {
                    alt = labels.iter().map(|(o, _)| o.text.trim()).collect::<Vec<_>>().join(" ");
                    keep.extend(labels.iter().map(|(_, l)| *l));
                }
            }
            let r = keep.iter().filter(|l| ink.leaves[**l].kind == TEXT).map(|l| ink.leaves[*l].rect).fold(r, |a, b| union(&a, &b));
            if self.slides
                && let Some(pieces) = traced(b, frame, ink, &keep, &mut spent)
            {
                let sign = if keep.len() == 1 { ink.signs.get(keep.iter().next().unwrap()).copied() } else { None };
                let group = if pieces.len() > 1 && r.area() < whole.area() * 0.6 { out.len() + 1 } else { 0 };
                for (rect, what) in pieces {
                    match what {
                        Piece::Shapes(shapes) => out.push(Picture { bytes: Vec::new(), jpeg: false, rect, behind: false, alt: String::new(), sign, shapes, group }),
                        Piece::Leaves(keep) => {
                            if let Some((p, opaque)) = raster(page, frame, ink, &keep, rect)? {
                                if opaque {
                                    let from = *keep.iter().min().unwrap();
                                    taken.extend(hidden_under(ink, ph, from, &p.rect));
                                }
                                out.push(Picture { group, ..p });
                            }
                        }
                    }
                }
                taken.extend(&keep);
                continue;
            }
            // Aplat d'une couleur : quelques points suffisent.
            if g.len() == 1
                && keep.len() == 1
                && let Some(s) = ink.shades.iter().find(|s| s.leaf == parts[g[0]].leaf)
            {
                let px = [s.color[0], s.color[1], s.color[2], s.alpha].repeat(16);
                out.push(Picture { bytes: encoded(4, 4, &px, false)?.0, jpeg: false, rect: r, behind: false, alt, sign: ink.signs.get(&parts[g[0]].leaf).copied(), shapes: Vec::new(), group: 0 });
                continue;
            }
            let Some((p, opaque)) = raster(page, frame, ink, &keep, r)? else { continue };
            // Texte caché sous une image opaque : il ne se voit pas dans le PDF.
            if opaque && images == keep.len() {
                let from = *keep.iter().min().unwrap();
                taken.extend(hidden_under(ink, ph, from, &r));
            }
            taken.extend(&keep);
            let sign = if keep.len() == 1 { ink.signs.get(keep.iter().next().unwrap()).copied() } else { None };
            out.push(Picture { alt, sign, ..p });
        }
        ink.texts.retain(|(o, l)| o.horizontal && !taken.contains(l));
        for p in &mut out {
            p.behind = ink.texts.iter().any(|(o, _)| !o.text.trim().is_empty() && overlap(&R { x0: o.l, y0: ph - o.t, x1: o.r, y1: ph - o.b }, &p.rect));
        }
        Ok(out)
    }
}

/* ---------------------------------------------------------------- tableaux tracés */

fn cluster(mut v: Vec<f32>, tol: f32) -> Vec<f32> {
    v.sort_by(f32::total_cmp);
    let mut out: Vec<f32> = Vec::new();
    for x in v {
        if out.last().is_none_or(|l| x - l > tol) {
            out.push(x);
        }
    }
    out
}

/// Un second trait court-il le long de celui-ci (total d'une colonne souligné deux fois) ?
fn twin(rules: &[Rule], r: &Rule) -> bool {
    rules.iter().any(|q| q.flat == r.flat && (1.2..4.5).contains(&(q.line.at - r.line.at).abs()) && (q.line.a - r.line.a).abs() < 1.5 && (q.line.b - r.line.b).abs() < 1.5 && q.line.b - q.line.a > 8.0)
}

/// Trait qui suit un bord de case.
fn border(rules: &[Rule], flat: bool, at: f32, a: f32, b: f32) -> Border {
    let mut cover = 0.0;
    let mut best: Border = None;
    for r in rules.iter().filter(|r| r.flat == flat && (r.line.at - at).abs() < 2.6) {
        let part = r.line.b.min(b) - r.line.a.max(a);
        if part > 0.0 {
            cover += part;
            if best.is_none_or(|(w, ..)| r.width > w) {
                best = Some((r.width, r.color, if twin(rules, r) { Stroke::Double } else if r.dashed { Stroke::Dotted } else { Stroke::Plain }));
            }
        }
    }
    best.filter(|_| cover >= (b - a) * 0.6)
}

/// Tableau ouvert sur les côtés (filets et séparations, sans bord) : ses bords sont ajoutés.
fn enclose(h: &mut Vec<Line>, v: &mut Vec<Line>) {
    let mut open: Vec<(Line, Line)> = Vec::new();
    for l in v.iter().filter(|l| l.b - l.a > 12.0) {
        let mine: Vec<&Line> = h.iter().filter(|t| t.at > l.a - 3.0 && t.at < l.b + 3.0 && t.a < l.at - 5.0 && t.b > l.at + 5.0).collect();
        if mine.len() < 2 {
            continue;
        }
        let (a, b) = mine.iter().fold((f32::MAX, f32::MIN), |s, t| (s.0.min(t.a), s.1.max(t.b)));
        if mine.iter().filter(|t| (t.a - a).abs() < 3.0 && (t.b - b).abs() < 3.0).count() * 3 >= mine.len() * 2 {
            open.push((Line { at: 0.0, a, b }, *l));
        }
    }
    for (t, l) in open {
        for x in [t.a, t.b] {
            if !v.iter().any(|q| (q.at - x).abs() < 3.0 && q.a < l.b - 3.0 && q.b > l.a + 3.0) {
                v.push(Line { at: x, ..l });
            }
        }
        for y in [l.a, l.b] {
            if !h.iter().any(|q| (q.at - y).abs() < 3.0 && q.a < t.b && q.b > t.a) {
                h.push(Line { at: y, ..t });
            }
        }
    }
    h.sort_by(|a, b| a.at.total_cmp(&b.at));
    v.sort_by(|a, b| a.at.total_cmp(&b.at));
}

struct Grid {
    xs: Vec<f32>,
    ys: Vec<f32>,
    /// Case : colonne, ligne, nombre de colonnes et de lignes.
    slots: Vec<[usize; 4]>,
}

impl Grid {
    fn rect(&self, s: &[usize; 4]) -> R {
        R { x0: self.xs[s[0]], y0: self.ys[s[1]], x1: self.xs[s[0] + s[2]], y1: self.ys[s[1] + s[3]] }
    }
    fn area(&self) -> R {
        R { x0: self.xs[0], y0: self.ys[0], x1: self.xs[self.xs.len() - 1], y1: self.ys[self.ys.len() - 1] }
    }
}

/// Cases dessinées chacune avec son cadre, à un cheveu les unes des autres : rapprochées.
fn abutted(mut c: Vec<R>) -> Vec<R> {
    if c.len() > 1500 {
        return c;
    }
    for i in 0..c.len() {
        for j in 0..c.len() {
            let (p, q) = (c[i], c[j]);
            let tall = p.y1.min(q.y1) - p.y0.max(q.y0) > p.h().min(q.h()) * 0.8;
            let wide = p.x1.min(q.x1) - p.x0.max(q.x0) > p.w().min(q.w()) * 0.8;
            if (0.3..5.0).contains(&(q.x0 - p.x1)) && tall {
                let x = (q.x0 + p.x1) / 2.0;
                (c[i].x1, c[j].x0) = (x, x);
            } else if (0.3..5.0).contains(&(q.y0 - p.y1)) && wide {
                let y = (q.y0 + p.y1) / 2.0;
                (c[i].y1, c[j].y0) = (y, y);
            }
        }
    }
    c
}

/// Tableaux tracés de la page, et quadrillages de ses graphiques.
fn grids(ink: &Ink, page: &R) -> (Vec<Grid>, Vec<R>) {
    let lines = |flat: bool| detect::joined(ink.rules.iter().filter(|r| r.flat == flat && r.width < 8.0).map(|r| r.line).collect());
    let (mut h, mut v) = (lines(true), lines(false));
    enclose(&mut h, &mut v);
    if h.len() > 3000 || v.len() > 3000 {
        return (Vec::new(), Vec::new());
    }
    let cells = abutted(detect::cells(&h, &v));
    let ids = detect::tables(&cells);
    let mut groups: BTreeMap<usize, Vec<R>> = BTreeMap::new();
    for (c, id) in cells.iter().zip(ids) {
        groups.entry(id).or_default().push(*c);
    }
    let mut out: Vec<Grid> = Vec::new();
    let mut charts: Vec<R> = Vec::new();
    for g in groups.values() {
        let xs = cluster(g.iter().flat_map(|c| [c.x0, c.x1]).collect(), 2.0);
        let ys = cluster(g.iter().flat_map(|c| [c.y0, c.y1]).collect(), 2.0);
        let (nx, ny) = (xs.len() - 1, ys.len() - 1);
        if nx == 0 || ny == 0 || nx > 60 || nx * ny > 20_000 {
            continue;
        }
        let near = |v: &[f32], x: f32| v.iter().enumerate().min_by(|a, b| (a.1 - x).abs().total_cmp(&(b.1 - x).abs())).unwrap().0;
        let mut taken = vec![false; nx * ny];
        let mut slots = Vec::new();
        for c in g {
            let (a, b, l, t) = (near(&xs, c.x0), near(&xs, c.x1), near(&ys, c.y0), near(&ys, c.y1));
            if b <= a || t <= l || (l..t).any(|y| (a..b).any(|x| taken[y * nx + x])) {
                continue;
            }
            (l..t).for_each(|y| (a..b).for_each(|x| taken[y * nx + x] = true));
            slots.push([a, l, b - a, t - l]);
        }
        for i in (0..nx * ny).filter(|i| !taken[*i]) {
            slots.push([i % nx, i / nx, 1, 1]);
        }
        slots.sort_by_key(|s| (s[1], s[0]));
        let grid = Grid { xs, ys, slots };
        let area = grid.area();
        let words = ink.texts.iter().filter(|(o, _)| o.horizontal && !o.text.trim().is_empty() && area.holds(((o.l + o.r) / 2.0, page.y1 - (o.t + o.b) / 2.0))).count();
        // Un cadre autour de la page n'est pas un tableau ; un quadrillage traversé par un dessin est un graphique.
        let frame = g.len() == 1 && area.area() > page.area() * 0.35;
        let chart = ink.drawn.iter().map(|l| &ink.leaves[*l].rect).filter(|r| overlap(r, &area) && !inside(&area, r, 1.0)).any(|r| !grid.slots.iter().any(|s| inside(r, &grid.rect(s), 3.0)) && r.w() > 6.0 && r.h() > 6.0);
        // Des barres qui passent d'une rangée à l'autre sans suivre les lignes : un graphique aussi.
        let bar = |r: &R| {
            let on = |v: &[f32], x: f32| v.iter().any(|l| (l - x).abs() < 2.0);
            let crosses = |v: &[f32], a: f32, b: f32| v.iter().any(|l| a < l - 2.0 && b > l + 2.0);
            let off = [on(&grid.xs, r.x0), on(&grid.xs, r.x1), on(&grid.ys, r.y0), on(&grid.ys, r.y1)].iter().filter(|o| !**o).count();
            (crosses(&grid.xs, r.x0, r.x1) || crosses(&grid.ys, r.y0, r.y1)) && off >= 3
        };
        let bars = ink.shades.iter().filter(|s| overlap(&s.rect, &area) && inside(&s.rect, &grown(&area, 3.0), 0.0) && bar(&s.rect)).count();
        if chart || bars >= 2 {
            charts.push(area);
        } else if words > 0 && !frame {
            out.push(grid);
        }
    }
    // Un cadre autour d'un tableau : le tableau seul.
    let areas: Vec<R> = out.iter().map(Grid::area).collect();
    let mut i = 0;
    out.retain(|_| {
        i += 1;
        !areas.iter().enumerate().any(|(j, a)| j != i - 1 && inside(a, &areas[i - 1], 0.5) && a.area() < areas[i - 1].area())
    });
    (out, charts)
}

/* ---------------------------------------------------------------- texte */

struct Marks {
    spots: Spots,
    /// Traits qui soulignent ou barrent : début, fin, hauteur, barré.
    lines: Vec<(f32, f32, f32, bool)>,
    links: Vec<PageLink>,
}

/// Lettres d'un morceau, sans ses points de conduite.
fn count(o: &Obj) -> usize {
    o.text.trim().chars().filter(|c| !matches!(c, '.' | '…' | '·' | '_')).count()
}

fn blank(o: &Obj) -> bool {
    o.text.trim().is_empty()
}

fn glyph_width(o: &Obj, c: char) -> Option<f32> {
    let mut w = 0f32;
    (unsafe { raw_bindings().FPDFFont_GetGlyphWidth(o.font, c as u32, o.size, &mut w) } != 0 && w > 0.0).then_some(w)
}

/// Lettres d'un objet, de gauche à droite : début et fin de chacune.
fn spots(o: &Obj, known: &Spots) -> Vec<(f32, f32)> {
    if let Some(s) = known.get(&(o.index, o.l.to_bits())).filter(|s| s.len() == o.text.chars().count()) {
        return s.iter().map(|s| (s.1, s.2)).collect();
    }
    let widths: Vec<f32> = o.text.chars().map(|c| if c.is_control() { 0.0 } else { glyph_width(o, c).unwrap_or(o.size * 0.5) }).collect();
    let k = (o.r - o.l) / widths.iter().sum::<f32>().max(0.01);
    let mut x = o.l;
    widths
        .iter()
        .map(|w| {
            let a = x;
            x += w * k;
            (a, x)
        })
        .collect()
}

/// Objets rangés ligne par ligne, de gauche à droite.
fn in_lines(mut objs: Vec<Obj>) -> Vec<Obj> {
    // Les plus grands d'abord : ils donnent la ligne de base ; un exposant la rejoint.
    let mut order: Vec<usize> = (0..objs.len()).collect();
    order.sort_by(|a, b| objs[*b].size.total_cmp(&objs[*a].size).then(objs[*b].y.total_cmp(&objs[*a].y)));
    let mut lines: Vec<(f32, f32, Vec<usize>)> = Vec::new();
    for i in order {
        let o = &objs[i];
        let found = lines
            .iter_mut()
            .filter(|(y, size, l)| {
                let d = (o.y - *y).abs();
                d <= o.size * 0.15 || (o.size < *size * 0.86 && o.y - *y < *size * 0.55 && *y - o.y < *size * 0.4 && l.iter().any(|j| (objs[*j].l - o.r).abs().min((o.l - objs[*j].r).abs()) < *size * 0.6))
            })
            .min_by(|a, b| (a.0 - o.y).abs().total_cmp(&(b.0 - o.y).abs()));
        match found {
            Some((_, _, l)) => l.push(i),
            None => lines.push((o.y, o.size, vec![i])),
        }
    }
    lines.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut slots: Vec<Option<Obj>> = objs.drain(..).map(Some).collect();
    let mut out = Vec::with_capacity(slots.len());
    for (_, _, mut l) in lines {
        l.sort_by(|a, b| slots[*a].as_ref().unwrap().l.total_cmp(&slots[*b].as_ref().unwrap().l));
        // Une espace seule suit son mot, même posée à la même abscisse.
        out.extend(l.into_iter().filter_map(|i| slots[i].take()));
    }
    out
}

/// Ligne justifiée aux espaces très larges : une seule ligne de texte, pas des colonnes. Ses blancs sont
/// tous pareils, ou les lignes voisines vont d'un bord à l'autre sans blanc. Les mots sont rapprochés.
fn stretched(objs: &mut [Obj]) {
    struct Whole {
        y: f32,
        size: f32,
        l: f32,
        r: f32,
        parts: Vec<usize>,
        wide: f32,
    }
    let mut lines: Vec<Whole> = Vec::new();
    let mut i = 0;
    while i < objs.len() {
        let end = (i + 1..objs.len()).find(|k| (objs[*k].y - objs[i].y).abs() > objs[i].size * 0.1).unwrap_or(objs.len());
        let parts: Vec<usize> = (i..end).filter(|k| !blank(&objs[*k])).collect();
        i = end;
        let (Some(a), Some(b)) = (parts.first(), parts.last()) else { continue };
        let wide = parts.windows(2).map(|w| objs[w[1]].l - objs[w[0]].r).fold(0.0, f32::max);
        lines.push(Whole { y: objs[*a].y, size: objs[*a].size, l: objs[*a].l, r: objs[*b].r, parts, wide });
    }
    for (n, line) in lines.iter().enumerate() {
        let size = line.size;
        if line.wide <= size || line.wide > size * 6.0 {
            continue;
        }
        let holes: Vec<f32> = line.parts.windows(2).map(|w| objs[w[1]].l - objs[w[0]].r).collect();
        let low = holes.iter().copied().fold(f32::MAX, f32::min);
        let words = line.parts.iter().filter(|k| objs[**k].text.chars().any(char::is_alphabetic)).count();
        let even = holes.len() >= 3 && low > size * 0.4 && line.wide < size * 3.5 && line.wide < low * 1.3 + 1.0 && words * 5 >= line.parts.len() * 4 && line.parts.iter().all(|k| !objs[*k].text.trim().contains(' '));
        let full = |o: Option<&Whole>| o.is_some_and(|o| (o.y - line.y).abs() < size * 2.2 && (o.size - size).abs() < 0.5 && o.wide < size && (o.l - line.l).abs() < 1.5 && (o.r - line.r).abs() < 1.5 && o.r - o.l > size * 12.0);
        if even || full(lines.get(n + 1)) || n > 0 && full(lines.get(n - 1)) {
            for w in line.parts.windows(2).filter(|w| objs[w[1]].l - objs[w[0]].r > size * 0.3).map(|w| [w[0], w[1]]).collect::<Vec<_>>() {
                objs[w[0]].r = objs[w[1]].l - size * 0.3;
            }
        }
    }
}

/// Morceau de page à ranger.
#[derive(Clone)]
struct Elem {
    rect: R,
    /// Hauteur qui compte pour dire que deux morceaux sont côte à côte.
    core: (f32, f32),
    kind: Kind,
}

#[derive(Clone)]
enum Kind {
    /// Objets d'une ligne de texte, et sa taille.
    Row(Vec<Obj>, f32, usize),
    Table(Box<Table>),
    Picture(Box<Picture>),
}

struct Region<'a> {
    marks: &'a Marks,
    rules: &'a [Rule],
    shades: &'a [Shade],
    frames: Vec<[f32; 4]>,
    page: R,
}

/// Lignes de texte de `objs`, morceaux séparés par un grand blanc.
fn row_elems(objs: Vec<Obj>, frames: &[[f32; 4]], ph: f32) -> Vec<Elem> {
    let mut objs = in_lines(objs);
    stretched(&mut objs);
    let mut out: Vec<Elem> = Vec::new();
    for r in paragraph::rows(&objs, frames) {
        let parts: Vec<Obj> = r.parts.iter().map(|p| objs[*p].clone()).collect();
        let chars = parts.iter().map(count).sum();
        let rect = R { x0: r.l, y0: ph - r.t, x1: r.r, y1: ph - r.b };
        let base = ph - r.y;
        // Une puce et son texte ne font qu'un.
        if let Some(Elem { rect: q, kind: Kind::Row(p, size, n), .. }) = out.last_mut()
            && bullet(&p.iter().map(|o| o.text.as_str()).collect::<String>())
            && (ph - p[0].y - base).abs() < r.size * 0.3
            && rect.x0 >= q.x1
            && rect.x0 - q.x1 < r.size * 5.0
        {
            *q = union(q, &rect);
            (*size, *n) = (r.size, *n + chars);
            p.extend(parts);
            continue;
        }
        out.push(Elem { rect, core: (base - r.size * 0.72, base + r.size * 0.05), kind: Kind::Row(parts, r.size, chars) });
    }
    out
}

/// Morceaux côte à côte, du haut vers le bas.
fn slabs(elems: Vec<Elem>) -> Vec<Vec<Elem>> {
    let mut e = elems;
    e.sort_by(|a, b| a.core.0.total_cmp(&b.core.0));
    let mut out: Vec<(f32, Vec<Elem>)> = Vec::new();
    for x in e {
        match out.last_mut() {
            Some((bottom, l)) if x.core.0 < *bottom - 0.5 => {
                *bottom = bottom.max(x.core.1);
                l.push(x);
            }
            _ => out.push((x.core.1, vec![x])),
        }
    }
    out.into_iter().map(|s| s.1).collect()
}

/// Largeurs occupées, réunies si le blanc entre elles est trop étroit.
fn spans<'a>(e: impl Iterator<Item = &'a Elem>) -> Vec<(f32, f32)> {
    let mut v: Vec<(f32, f32)> = e.map(|e| (e.rect.x0, e.rect.x1)).collect();
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<(f32, f32)> = Vec::new();
    for (a, b) in v {
        match out.last_mut() {
            Some(l) if a - l.1 < GUTTER => l.1 = l.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

fn gaps(s: &[(f32, f32)]) -> Vec<(f32, f32)> {
    s.windows(2).map(|w| (w[0].1, w[1].0)).collect()
}

/// Blancs qui restent quand `s` occupe la page.
fn left_free(gaps: &[(f32, f32)], s: &[(f32, f32)]) -> Vec<(f32, f32)> {
    let mut out = Vec::new();
    for g in gaps {
        let mut a = g.0;
        for (l, r) in s {
            if *l > a && *l < g.1 && *l - a >= GUTTER {
                out.push((a, *l));
            }
            if *r > a && *l < g.1 {
                a = *r;
            }
        }
        if g.1 - a >= GUTTER {
            out.push((a, g.1));
        }
    }
    out
}

enum Side {
    /// Colonnes de texte qui se lisent l'une après l'autre.
    Columns,
    /// Tableau sans traits.
    Grid,
    /// Blocs côte à côte.
    Blocks,
    /// Quelques lignes avec des tabulations.
    Lines,
}

/// Colonnes de texte suivi, et colonnes qui portent autre chose que du texte.
fn flows(run: &[Vec<Elem>], cols: &[(f32, f32)]) -> (usize, usize) {
    let (mut flowing, mut fed) = (0, 0);
    for (c, col) in cols.iter().enumerate() {
        let near = |e: &&Elem| {
            let x = e.rect.mid().0;
            cols.iter().position(|c| x <= c.1 + 0.1).unwrap_or(cols.len() - 1) == c
        };
        let mine: Vec<&Elem> = run.iter().flatten().filter(near).collect();
        let mut rows: Vec<(f32, usize)> = mine.iter().filter_map(|e| if let Kind::Row(_, _, n) = &e.kind { Some((e.rect.w(), *n)) } else { None }).collect();
        rows.sort_by(|a, b| a.0.total_cmp(&b.0));
        let letters: usize = rows.iter().map(|r| r.1).sum();
        if rows.len() >= 4 && letters >= rows.len() * 17 && rows[rows.len() / 2].0 >= (col.1 - col.0) * 0.6 {
            flowing += 1;
        } else if mine.iter().any(|e| !matches!(e.kind, Kind::Row(..))) {
            fed += 1;
        }
    }
    (flowing, fed)
}

fn usual_size(run: &[Vec<Elem>]) -> f32 {
    let mut v: Vec<f32> = run.iter().flatten().filter_map(|e| if let Kind::Row(_, s, _) = e.kind { Some(s) } else { None }).collect();
    v.sort_by(f32::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(10.0)
}

/// Encre d'un morceau, objet par objet.
fn inks(e: &Elem) -> Vec<(f32, f32)> {
    match &e.kind {
        Kind::Row(o, _, _) => o.iter().filter(|o| !blank(o)).map(|o| (o.l, o.r)).collect(),
        _ => vec![(e.rect.x0, e.rect.x1)],
    }
}

/// Blancs verticaux que presque toutes les rangées de `run` respectent : les colonnes d'un tableau.
fn separators(run: &[Vec<Elem>]) -> Vec<(f32, f32)> {
    let mut voters: Vec<Vec<(f32, f32)>> = run.iter().filter(|s| s.len() > 1).map(|s| s.iter().flat_map(inks).collect()).collect();
    if voters.len() < 3 {
        return Vec::new();
    }
    // Les titres de colonnes, en tête, peuvent en couvrir plusieurs.
    if voters.len() > 4 {
        voters.drain(..2);
    }
    let n = voters.len();
    let size = usual_size(run);
    let mut at: Vec<f32> = voters.iter().flatten().flat_map(|s| [s.0, s.1]).collect();
    at.sort_by(f32::total_cmp);
    at.dedup();
    let mut free: Vec<(f32, f32)> = Vec::new();
    for w in at.windows(2) {
        let x = (w[0] + w[1]) / 2.0;
        if voters.iter().filter(|v| v.iter().any(|s| s.0 < x && x < s.1)).count() > n / 15 {
            continue;
        }
        match free.last_mut() {
            Some(l) if l.1 >= w[0] => l.1 = w[1],
            _ => free.push((w[0], w[1])),
        }
    }
    let least = size * if n >= 5 { 0.35 } else { 0.8 };
    free.retain(|s| {
        let x = (s.0 + s.1) / 2.0;
        let both = voters.iter().filter(|v| v.iter().any(|i| i.1 < x) && v.iter().any(|i| i.0 > x)).count();
        s.1 - s.0 >= least && both >= 2 && both * 10 >= n * 3
    });
    // Une colonne presque vide n'en est pas une.
    let mut out: Vec<(f32, f32)> = Vec::new();
    for s in free {
        match out.last_mut() {
            Some(l) if voters.iter().filter(|v| v.iter().any(|i| i.0 < s.0 - 0.5 && i.1 > l.1 + 0.5)).count() < 2 => l.1 = s.1,
            _ => out.push(s),
        }
    }
    out
}

/// Coupe un morceau aux blancs du tableau, et dit les colonnes de chaque part.
fn split(e: Elem, seps: &[(f32, f32)], z: &Region, size: f32, ink: (f32, f32)) -> Vec<(Elem, usize, usize)> {
    let mid = |s: &(f32, f32)| (s.0 + s.1) / 2.0;
    let place = |a: f32, b: f32| {
        let c = seps.iter().filter(|s| mid(s) < a + 1.5).count();
        (c, seps.iter().filter(|s| mid(s) < b - 1.5).count().max(c))
    };
    let Kind::Row(objs, big, _) = e.kind else {
        let (a, b) = place(e.rect.x0, e.rect.x1);
        return vec![(e, a, b)];
    };
    let column = |x: f32| seps.iter().filter(|s| mid(s) < x).count();
    let mut parts: Vec<Vec<Obj>> = vec![Vec::new()];
    let mut end = f32::MIN;
    let mut last = 0;
    // Titres serrés, plus larges que les nombres qu'ils coiffent : chacun à la colonne de son milieu.
    let mut tight = false;
    for o in objs {
        let hole = |s: &&(f32, f32)| end <= mid(s) && o.l >= mid(s) && o.l - end >= (s.1 - s.0).min(size) * 0.6;
        if !blank(&o) {
            let here = column((o.l + o.r) / 2.0);
            if end > f32::MIN && seps.iter().any(|s| hole(&s)) {
                parts.push(Vec::new());
            } else if end > f32::MIN && here > last && o.l - end > size * 0.5 {
                parts.push(Vec::new());
                tight = true;
            }
            (end, last) = (end.max(o.r), here);
        }
        parts.last_mut().unwrap().push(o);
    }
    let many = parts.len() > 1;
    parts
        .into_iter()
        .map(|p| {
            let (x0, x1) = p.iter().filter(|o| !blank(o)).fold((f32::MAX, f32::MIN), |a, o| (a.0.min(o.l), a.1.max(o.r)));
            let rect = if many { R { x0, x1, ..e.rect } } else { e.rect };
            let (mut a, mut b) = place(rect.x0, rect.x1);
            if tight && b == a + 1 {
                (a, b) = (column(rect.mid().0), column(rect.mid().0));
            }
            // Un filet sous un titre dit les colonnes qu'il couvre.
            if p.iter().any(|o| o.text.contains(char::is_alphabetic))
                && let Some(r) = z.rules.iter().find(|r| r.flat && r.line.a <= rect.x0 + 1.0 && r.line.b >= rect.x1 - 1.0 && r.line.at > e.core.1 - 2.0 && r.line.at < e.core.1 + size && r.line.b - r.line.a < (ink.1 - ink.0) * 0.8) {
                let (c, d) = place(r.line.a, r.line.b);
                (a, b) = (a.min(c), b.max(d));
            }
            let n = p.iter().map(count).sum();
            (Elem { rect, core: e.core, kind: Kind::Row(p, big, n) }, a, b)
        })
        .collect()
}

/// Deux tranches assez proches pour un même tableau, ou séparées par un filet.
fn close(a: &[Elem], b: &[Elem], z: &Region) -> bool {
    let low = a.iter().map(|e| e.core.1).fold(f32::MIN, f32::max);
    let high = b.iter().map(|e| e.core.0).fold(f32::MAX, f32::min);
    let (x0, x1) = a.iter().chain(b).fold((f32::MAX, f32::MIN), |s, e| (s.0.min(e.rect.x0), s.1.max(e.rect.x1)));
    high - low < 42.0 || (high - low < 90.0 && z.rules.iter().any(|r| r.flat && r.line.at > low && r.line.at < high && r.line.a < x0 + 5.0 && r.line.b > x1 - 5.0))
}

/// Tableau sans traits qui commence à la tranche `i` : sa fin et ses colonnes.
fn table_from(slabs: &[Vec<Elem>], i: usize, z: &Region) -> Option<(usize, Vec<(f32, f32)>)> {
    let row = |e: &Elem| if let Kind::Row(_, _, n) = &e.kind { Some(*n) } else { None };
    let prose = |s: &Vec<Elem>| s.iter().any(|e| row(e).is_none_or(|n| n >= 90)) || (s.len() == 1 && row(&s[0]).is_some_and(|n| n >= 70));
    let mut end = i;
    let mut j = i;
    while j < slabs.len() && !prose(&slabs[j]) && (j == i || close(&slabs[j - 1], &slabs[j], z)) {
        if slabs[j].len() > 1 {
            end = j + 1;
        }
        j += 1;
    }
    let run = &slabs[i..end.max(i)];
    let seps = separators(run);
    if seps.is_empty() {
        return None;
    }
    let (x0, x1) = run.iter().flatten().fold((f32::MAX, f32::MIN), |a, e| (a.0.min(e.rect.x0), a.1.max(e.rect.x1)));
    let mut cols: Vec<(f32, f32)> = Vec::new();
    let mut from = x0;
    for s in &seps {
        cols.push((from, s.0));
        from = s.1;
    }
    cols.push((from, x1));
    let multi: Vec<&Vec<Elem>> = run.iter().filter(|s| s.len() > 1).collect();
    let fits = multi.iter().filter(|s| seps.iter().any(|q| s.iter().any(|e| e.rect.x1 <= q.0 + 1.0) && s.iter().any(|e| e.rect.x0 >= q.1 - 1.0))).count();
    (fits * 5 >= multi.len() * 4 && multi.len() * 3 >= run.len() && flows(run, &cols).0 < 2).then_some((end, seps))
}

/// Ce que forment des morceaux côte à côte ; vrai si ce n'est sûrement pas un tableau (sommaire, texte).
fn side_kind(run: &[Vec<Elem>], cols: &[(f32, f32)], nested: bool) -> (Side, bool) {
    let of = |e: &Elem| cols.iter().position(|c| e.rect.x0 >= c.0 - 0.1 && e.rect.x1 <= c.1 + 0.1).unwrap_or(0);
    let several = |s: &&Vec<Elem>| spans(s.iter()).len() > 1;
    let multi = run.iter().filter(several).count();
    let aligned = run.iter().filter(several).filter(|s| (0..cols.len()).all(|c| s.iter().filter(|e| of(e) == c).count() <= 1)).count();
    let (flowing, fed) = flows(run, cols);
    let widths: Vec<f32> = cols.iter().map(|c| c.1 - c.0).collect();
    let even = widths.iter().copied().fold(0.0, f32::max) <= widths.iter().copied().fold(f32::MAX, f32::min) * 1.7;
    if (2..=4).contains(&cols.len()) && flowing > 0 && (flowing == cols.len() || (flowing + fed == cols.len() && even)) {
        return (if nested { Side::Blocks } else { Side::Columns }, false);
    }
    // Sommaire : titres à gauche, numéros de page à droite.
    let numbers = cols.len() == 2 && run.iter().flatten().filter(|e| of(e) == 1).all(|e| matches!(&e.kind, Kind::Row(o, _, n) if *n <= 5 && o.iter().all(|o| o.text.trim().chars().all(char::is_alphanumeric))));
    let only_rows = run.iter().flatten().all(|e| matches!(e.kind, Kind::Row(..)));
    if aligned * 10 >= multi * 8 {
        if only_rows && (multi == 1 || (cols.len() == 2 && (multi < 3 || numbers))) {
            return (Side::Lines, numbers && multi >= 3);
        }
        return (Side::Grid, false);
    }
    // Libellés d'un tableau : chacun a sa valeur sur la même ligne. Un texte suivi, non.
    let paired = run.iter().filter(several).filter(|s| s.iter().all(|e| (e.core.1 - s[0].core.1).abs() < 2.0)).count();
    (Side::Blocks, flowing > 0 && paired * 10 < run.len() * 6)
}

/// Dessin d'une police sans équivalent : minuscules dessinées comme des capitales, lettres très noires.
fn look(o: &Obj, used: Option<&HashSet<char>>) -> (bool, bool) {
    let b = raw_bindings();
    let (mut small, mut tall, mut inked, mut room) = (0, 0, 0f32, 0f32);
    for c in used.into_iter().flatten().filter(|c| c.is_ascii_alphabetic()) {
        let path = unsafe { b.FPDFFont_GetGlyphPath(o.font, *c as u32, 1.0) };
        if path.is_null() {
            continue;
        }
        let (mut top, mut area, mut first, mut last) = (0f32, 0f32, (0f32, 0f32), (0f32, 0f32));
        for i in 0..unsafe { b.FPDFGlyphPath_CountGlyphSegments(path) }.min(2000) {
            let seg = unsafe { b.FPDFGlyphPath_GetGlyphPathSegment(path, i) };
            let (mut x, mut y) = (0f32, 0f32);
            if seg.is_null() || unsafe { b.FPDFPathSegment_GetPoint(seg, &mut x, &mut y) } == 0 {
                continue;
            }
            top = top.max(y);
            if unsafe { b.FPDFPathSegment_GetType(seg) } == 2 {
                area += last.0 * first.1 - first.0 * last.1;
                first = (x, y);
            } else {
                area += last.0 * y - x * last.1;
            }
            last = (x, y);
        }
        area += last.0 * first.1 - first.0 * last.1;
        let mut w = 0f32;
        unsafe { b.FPDFFont_GetGlyphWidth(o.font, *c as u32, 1.0, &mut w) };
        if top <= 0.0 || w <= 0.0 {
            continue;
        }
        inked += area.abs() / 2.0;
        room += w * top;
        if "acemnorsuvwxz".contains(*c) {
            small += 1;
            tall += usize::from(top > 0.62);
        }
    }
    (small >= 2 && tall == small, room > 0.0 && inked / room > 0.44)
}

/// Ligne lue de gauche à droite, remise dans l'ordre où elle s'écrit : de droite à gauche, sauf les
/// nombres et les mots d'une autre écriture.
fn logical(line: &mut [(char, f32, Style)]) {
    let end = if line.last().is_some_and(|c| c.0 == ' ') { line.len() - 1 } else { line.len() };
    let line = &mut line[..end];
    line.sort_by(|a, b| b.1.total_cmp(&a.1));
    let ltr = |c: char| c.is_alphanumeric() && !right_to_left(c);
    let mut i = 0;
    while i < line.len() {
        if !ltr(line[i].0) {
            i += 1;
            continue;
        }
        let stop = (i..line.len()).find(|k| right_to_left(line[*k].0)).unwrap_or(line.len());
        let end = (i..stop).rev().find(|k| ltr(line[*k].0)).unwrap() + 1;
        line[i..end].reverse();
        i = end;
    }
}

impl Export {
    /// Traits d'union en bout de ligne : ceux d'un mot composé (« year-end ») sont marqués pour rester.
    fn hyphens(&mut self, objs: &mut [Obj]) {
        let edge = |c: char| !c.is_alphanumeric();
        for o in objs.iter() {
            for w in o.text.split(edge).filter(|w| w.chars().count() > 1) {
                *self.words.entry(w.to_lowercase()).or_default() += 1;
            }
        }
        for i in 0..objs.len() {
            let text = objs[i].text.trim_end().to_string();
            let Some(before) = text.strip_suffix(['-', '\u{2}']) else { continue };
            let Some(next) = objs[i + 1..].iter().find(|o| !blank(o)).filter(|n| n.y < objs[i].y - objs[i].size * 0.5) else { continue };
            let (a, b) = (before.rsplit(edge).next().unwrap_or("").to_lowercase(), next.text.split(edge).next().unwrap_or("").to_lowercase());
            if a.is_empty() || b.is_empty() {
                continue;
            }
            let count = |w: &str| self.words.get(w).copied().unwrap_or(0);
            let keep = if count(&format!("{a}{b}")) > 0 {
                self.compounds -= 1;
                false
            } else if count(&a) > 1 && count(&b) > 1 {
                self.compounds += 1;
                true
            } else {
                self.compounds > 0
            };
            if keep || before.contains(['/', '%', '_']) {
                objs[i].text = format!("{before}{KEPT}");
            }
        }
    }

    fn face_of(&mut self, o: &Obj) -> usize {
        let b = raw_bindings();
        let name = font_name(b, o.font);
        let (family, bold, italic) = font_style(b, o.font, &name);
        let bold = bold || self.heavy.contains(&(o.index, o.l.to_bits()));
        let script = o.text.chars().find(|c| paragraph::ideograph(*c));
        let font = o.font as usize;
        let look = *self.looks.entry(font).or_insert_with(|| look(o, self.used.get(&font)));
        let key = format!("{name}|{bold}{italic}{family:?}{}{}", script.is_some(), look.0);
        if let Some(i) = self.known.get(&key) {
            return *i;
        }
        let widths: HashMap<char, f64> = self.used.get(&(o.font as usize)).into_iter().flatten().copied().filter(char::is_ascii_alphanumeric).filter_map(|c| {
            let mut w = 0f32;
            (unsafe { b.FPDFFont_GetGlyphWidth(o.font, c as u32, 1000.0, &mut w) } != 0 && w > 0.0).then_some((c, f64::from(w)))
        }).collect();
        let style = TextStyle { family, bold, italic, size: o.size, color: [0; 3] };
        let mut face = embed::face(&name, &style, &widths, look);
        if let Some(c) = script {
            let kana = o.text.chars().any(|c| matches!(c as u32, 0x3040..=0x30FF));
            let family = if (0xAC00..=0xD7AF).contains(&(c as u32)) { "Malgun Gothic" } else if kana || name.contains("Heisei") || name.contains("Koz") { "Yu Gothic" } else { "Microsoft YaHei" };
            face = Face { family: family.into(), above: 1.06, height: 1.32, rise: 0.8, scale: 1.0, advances: Default::default(), ..face };
        }
        // Un écart infime ne vaut pas une mise à l'échelle.
        if (face.scale - 1.0).abs() < 0.02 {
            face.scale = 1.0;
        }
        // Word ne connaît que des centièmes.
        face.scale = (face.scale * 100.0).round() / 100.0;
        self.faces.push(face);
        self.known.insert(key, self.faces.len() - 1);
        self.faces.len() - 1
    }

    /// Ajoute un texte de travers à la ligne qu'il continue, ou commence une ligne.
    fn tilt(&mut self, o: &Obj, angle: f32, ph: f32, out: &mut Vec<Tilted>) {
        let text: String = o.text.chars().filter(|c| !c.is_control() && *c != '\u{ad}').collect();
        if text.trim().is_empty() {
            return;
        }
        let c = fill(o);
        let style = Style { face: self.face_of(o), size: o.size, color: [c[0] as u8, c[1] as u8, c[2] as u8], underline: false, strike: false, raise: 0, spacing: 0.0, link: None };
        let long: f32 = text.chars().map(|c| glyph_width(o, c).unwrap_or(o.size * 0.5)).sum();
        let (cos, sin) = (angle.to_radians().cos(), angle.to_radians().sin());
        let at = (o.x, ph - o.y);
        let end = (at.0 + cos * long, at.1 + sin * long);
        if let Some(t) = out.last_mut().filter(|t| (t.angle - angle).abs() < 0.5) {
            // Écart le long de la ligne, et en travers.
            let (dx, dy) = (at.0 - t.end.0, at.1 - t.end.1);
            let (along, across) = (dx * cos + dy * sin, dy * cos - dx * sin);
            if across.abs() < o.size * 0.1 && (-o.size * 0.3..o.size * 0.7).contains(&along) {
                let last = t.runs.last_mut().unwrap();
                if along > o.size * 0.15 && !last.text.ends_with(' ') && !text.starts_with(' ') {
                    last.text.push(' ');
                }
                if last.style == style { last.text += &text } else { t.runs.push(Run { text, style }) }
                t.end = end;
                return;
            }
        }
        out.push(Tilted { runs: vec![Run { text, style }], at, angle, end });
    }

    /// Lettres d'un paragraphe et leur style.
    fn runs(&mut self, objs: &[Obj], block: &Block, z: &Region) -> (Vec<(char, f32, Style)>, bool) {
        let ph = z.page.y1;
        let list = letters(objs, &block.rows);
        let rtl = list.iter().any(|l| right_to_left(l.c));
        let mut faces: HashMap<usize, (Style, Vec<(f32, f32)>)> = HashMap::new();
        for r in &block.rows {
            for &p in &r.parts {
                let o = &objs[p];
                let small = o.size < r.size * 0.86;
                let raise = if small && o.y - r.y > r.size * 0.15 { 1 } else if small && r.y - o.y > r.size * 0.05 { -1 } else { 0 };
                let c = fill(o);
                let style = Style {
                    face: self.face_of(o),
                    size: if raise != 0 { r.size } else { o.size },
                    color: [c[0] as u8, c[1] as u8, c[2] as u8],
                    underline: false,
                    strike: false,
                    raise,
                    spacing: 0.0,
                    link: None,
                };
                faces.insert(p, (style, spots(o, &z.marks.spots)));
            }
        }
        // Espace ajouté entre les lettres (titres espacés).
        let mut extra: Vec<f32> = Vec::new();
        for w in list.windows(2) {
            let (Some(i), Some(k), false) = (w[0].at, w[1].at, space(w[0].c) || space(w[1].c)) else { continue };
            let o = &objs[w[0].part];
            let (Some(a), Some(b), Some(g)) = (faces[&w[0].part].1.get(i), faces[&w[1].part].1.get(k), glyph_width(o, w[0].c)) else { continue };
            if w[0].row == w[1].row && z.marks.spots.contains_key(&(o.index, o.l.to_bits())) {
                extra.push(b.0 - a.0 - g);
            }
        }
        extra.sort_by(f32::total_cmp);
        let size = block.rows[0].size;
        let spacing = extra.get(extra.len() / 2).copied().filter(|e| e.abs() > size * 0.015 && *e < size * 0.6 && *e > -size * 0.1).map_or(0.0, |e| (e * 20.0).round() / 20.0);
        let mut out: Vec<(char, f32, Style)> = Vec::with_capacity(list.len());
        let mut kept = false;
        // Début de chaque ligne dans `out`.
        let mut starts = vec![0];
        let mut row = 0;
        for l in &list {
            if l.row > row && !(l.c == ' ' && l.at.is_none()) {
                row = l.row;
                starts.push(out.len());
            }
            let kept = std::mem::replace(&mut kept, l.c == KEPT);
            let (style, spots) = &faces[&l.part];
            let mut style = style.clone();
            style.spacing = spacing;
            let (a, b) = l.at.and_then(|a| spots.get(a)).copied().unwrap_or((objs[l.part].r, objs[l.part].r));
            let (x, base) = ((a + b) / 2.0, ph - block.rows[l.row].y);
            for (from, to, _, strike) in z.marks.lines.iter().filter(|m| m.0 - 1.0 <= x && x <= m.1 + 1.0 && (if m.3 { base - m.2 > size * 0.1 && base - m.2 < size * 0.55 } else { m.2 - base > -size * 0.08 && m.2 - base < size * 0.4 })) {
                let _ = (from, to);
                if *strike { style.strike = true } else { style.underline = true }
            }
            let y = base - size * 0.3;
            style.link = z.marks.links.iter().find(|k| x >= k.x - 0.5 && x <= k.x + k.w + 0.5 && y >= k.y - 1.0 && y <= k.y + k.h + 1.0).and_then(|k| match &k.action {
                LinkAction::Uri { uri } => Some(Target::Uri(uri.clone())),
                LinkAction::Goto { page, .. } => Some(Target::Page(*page)),
                LinkAction::None => None,
            });
            match l.c {
                '\u{FB00}'..='\u{FB04}' => {
                    let s = ["ff", "fi", "fl", "ffi", "ffl"][l.c as usize - 0xFB00];
                    out.extend(s.chars().map(|c| (c, a, style.clone())));
                }
                '\u{ad}' => {}
                KEPT => out.push(('-', a, style)),
                ' ' if l.at.is_none() && kept => {}
                '\u{2010}' => out.push(('-', a, style)),
                c if c.is_control() || c == '\u{fffe}' || c == '\u{ffff}' => {}
                c => out.push((c, a, style)),
            }
        }
        if rtl {
            starts.push(out.len());
            for w in starts.windows(2) {
                logical(&mut out[w[0]..w[1]]);
            }
        }
        // Une espace isolée ne change pas de style au milieu de deux mots pareils.
        for i in 1..out.len().saturating_sub(1) {
            if out[i].0 == ' ' && out[i - 1].2 == out[i + 1].2 {
                out[i].2 = out[i - 1].2.clone();
            }
        }
        (out, rtl)
    }

    /// Paragraphes d'une colonne `(gauche, droite)`.
    fn paragraphs(&mut self, elems: Vec<Elem>, (left, right): (f32, f32), z: &Region, nested: bool) -> Vec<Item> {
        let ph = z.page.y1;
        let objs: Vec<Obj> = elems.into_iter().flat_map(|e| if let Kind::Row(o, _, _) = e.kind { o } else { Vec::new() }).collect();
        if objs.is_empty() {
            return Vec::new();
        }
        let mut objs = in_lines(objs);
        stretched(&mut objs);
        self.hyphens(&mut objs);
        let blocks = paragraph::blocks(&objs, &Scene { width: z.page.x1, frames: z.frames.clone() });
        let blocks: Vec<Block> = blocks.into_iter().flat_map(|b| apart(&objs, b)).collect();
        let mut out: Vec<Para> = Vec::new();
        let mut marker: Option<(Letters, f32, f32)> = None;
        for b in &blocks {
            let (mut text, rtl) = self.runs(&objs, b, z);
            if text.is_empty() {
                continue;
            }
            let (first, last) = (&b.rows[0], &b.rows[b.rows.len() - 1]);
            let base = ph - first.y;
            let ink = R { x0: b.rows.iter().map(|r| r.l).fold(f32::MAX, f32::min), y0: ph - b.rows.iter().map(|r| r.t).fold(f32::MIN, f32::max), x1: b.rows.iter().map(|r| r.r).fold(f32::MIN, f32::max), y1: ph - b.rows.iter().map(|r| r.b).fold(f32::MAX, f32::min) };
            let plain: String = text.iter().map(|t| t.0).collect();
            // Une puce seule attend son texte.
            let alone = bullet(&plain) && b.rows.len() == 1;
            let same_line = |x: &Para| x.lines == 1 && (x.base - base).abs() < first.size * 0.15 && ink.x0 > x.end;
            if alone && marker.is_none() && !out.last().is_some_and(|p| (p.base - base).abs() < first.size * 0.15) && blocks.iter().any(|q| (q.rows[0].y - first.y).abs() < first.size * 0.3 && q.rows[0].l > ink.x1 && q.rows[0].l - ink.x1 < first.size * 5.0 && q.rows[0].parts.iter().any(|p| objs[*p].text.contains(char::is_alphabetic))) {
                marker = Some((text, ink.x0, base));
                continue;
            }
            let mut p = Para {
                runs: Vec::new(),
                align: b.align,
                left: b.left,
                right: b.right,
                indent: if matches!(b.align, Align::Left | Align::Justify) { b.indent } else { 0.0 },
                base,
                pitch: if b.rows.len() > 1 { b.leading } else { 0.0 },
                lines: b.rows.len(),
                rows: if b.rows.len() > 1 && !rtl { b.rows.iter().map(|r| (ph - r.y, letters(&objs, std::slice::from_ref(r)).iter().map(|l| l.c).collect())).collect() } else { Vec::new() },
                tabs: Vec::new(),
                marker: None,
                rule: None,
                rtl,
                end: last.r,
                ink,
            };
            if let Some((m, x, y)) = marker.take() {
                if (y - base).abs() < first.size * 0.3 {
                    p.marker = Some(Marker { runs: merged(m), x });
                    p.ink.x0 = x;
                } else {
                    out.push(Para { runs: merged(m), align: Align::Left, left: x, right, indent: 0.0, base: y, pitch: 0.0, lines: 1, rows: Vec::new(), tabs: Vec::new(), marker: None, rule: None, rtl: false, end: x + 5.0, ink: R { x0: x, y0: y - 5.0, x1: x + 5.0, y1: y } });
                }
            } else if let Some(k) = text.iter().position(|t| space(t.0)).filter(|k| bullet(&plain.chars().take(*k).collect::<String>()) && text[k + 1..].iter().any(|t| t.0.is_alphabetic())) {
                // Puce et texte dans le même morceau.
                let rest = text.split_off(k + 1);
                text.pop();
                let x = rest[0].1;
                p.marker = Some(Marker { runs: merged(std::mem::replace(&mut text, rest)), x: first.l });
                if b.rows.len() == 1 {
                    (p.left, p.indent) = (x, 0.0);
                } else {
                    p.indent = 0.0;
                }
                p.align = if b.align == Align::Justify { Align::Justify } else { Align::Left };
            }
            // Une seule ligne : sa place dans la colonne dit son alignement.
            if b.rows.len() == 1 && p.marker.is_none() {
                p.align = Align::Left;
                (p.left, p.right) = (first.l, right);
                let (l, r) = (first.l - left, right - first.r);
                let room = first.size * 1.2;
                if rtl || (r.abs() < 1.5 && l > (right - left) * 0.35 && l > room) {
                    (p.align, p.left, p.right) = (Align::Right, left, first.r);
                } else if l > room && r > room && (l - r).abs() < (first.size * 0.35).max(2.5) {
                    (p.align, p.left, p.right) = (Align::Center, left, right);
                }
            }
            if p.align == Align::Justify {
                // Des lignes de longueurs presque égales ne sont pas justifiées pour autant : une vraie
                // justification étire leurs espaces, plus ou moins d'une ligne à l'autre.
                let extra = text[0].2.spacing;
                let gap = |r: &paragraph::Row| {
                    let list = letters(&objs, std::slice::from_ref(r));
                    let count = list.iter().filter(|l| l.c == ' ').count();
                    let solid: f32 = list.iter().filter(|l| l.c != ' ').map(|l| extra + glyph_width(&objs[l.part], l.c).unwrap_or(r.size * 0.5)).sum();
                    (count > 0).then(|| (r.width() - solid) / count as f32 / r.size)
                };
                let (l, h) = b.rows[..b.rows.len() - 1].iter().filter_map(gap).fold((f32::MAX, f32::MIN), |a, g| (a.0.min(g), a.1.max(g)));
                if h - l < 0.04 && b.rows.len() < 8 {
                    p.align = Align::Left;
                }
            }
            if b.rows.len() > 1 && p.align != Align::Justify {
                // Largeur qui coupe les lignes aux mêmes endroits : celle de la colonne si elle convient.
                let gap = |r: &paragraph::Row| r.size * 0.25;
                let extra = text[0].2.spacing;
                let face = self.faces[text[0].2.face].clone();
                let edge = |r: &paragraph::Row| (if p.align == Align::Left { r.l - p.left } else { 0.0 }) + natural(&objs, r, extra, &face);
                let words = b.rows.iter().skip(1).map(Some).chain([None]);
                let ranges: Vec<(f32, f32)> = b.rows.iter().zip(words).map(|(r, n)| (edge(r), n.map_or(f32::MAX, |n| edge(r) + gap(r) + word_width(&objs, n)))).collect();
                let good = |w: f32| ranges.iter().filter(|(l, h)| *l <= w && w < *h).count();
                let low = ranges.iter().map(|r| r.0).max_by(|a, b| good(*a + 0.1).cmp(&good(*b + 0.1)).then(a.total_cmp(b))).unwrap_or(0.0);
                let high = ranges.iter().map(|r| r.1).filter(|h| *h > low).fold(f32::MAX, f32::min).max(low + 1.0);
                let fit = low + ((high - low) / 2.0).min(8.0);
                let mid = (b.left + b.right) / 2.0;
                let column = match p.align {
                    Align::Left => right - p.left,
                    Align::Center if ((left + right) / 2.0 - mid).abs() < 2.0 => right - left,
                    Align::Right if (right - b.right).abs() < 2.0 => right - left,
                    _ => 0.0,
                };
                let wide = if column >= low - 0.5 && column < high - 1.0 { column } else { fit };
                // Police remplacée : l'écart entre les lettres rattrape les retours à la ligne.
                let list = letters(&objs, &b.rows);
                let spaces = |c: &mut dyn Iterator<Item = char>| c.filter(|c| *c == ' ').count();
                let lost = spaces(&mut list.iter().map(|l| l.c)).saturating_sub(spaces(&mut text.iter().map(|t| t.0)));
                let mut aim: Vec<usize> = Vec::new();
                let (mut row, mut seen) = (0, 0usize);
                for l in &list {
                    if l.c == ' ' {
                        seen += 1;
                    } else if l.row > row {
                        row = l.row;
                        aim.push(seen.saturating_sub(lost));
                    }
                }
                let start = if p.align == Align::Left { p.indent } else { 0.0 };
                let miss = |wide: f32, more: f32| {
                    let made = wrapped(&text, &self.faces, wide, start, more);
                    made.len().abs_diff(aim.len()) * 100 + made.iter().filter(|k| !aim.contains(k)).count()
                };
                let mut best = (miss(wide, 0.0), wide, 0.0);
                if best.0 > 0 {
                    for (more, wide) in (1..=8).flat_map(|k| [-0.05 * k as f32, 0.05 * k as f32]).flat_map(|m| [0.0, 2.0, -2.0, 4.0, -4.0].map(|d| (m, wide + d))).chain([fit, wide + 1.0, wide - 1.0, wide + 2.0, wide - 2.0, wide + 4.0, wide - 4.0].map(|w| (0.0, w))) {
                        let n = miss(wide, more);
                        if n < best.0 || (n == best.0 && more.abs() < f32::abs(best.2)) {
                            best = (n, wide, more);
                        }
                    }
                }
                let (_, wide, more) = best;
                if more != 0.0 {
                    text.iter_mut().for_each(|t| t.2.spacing += more);
                }
                match p.align {
                    Align::Left => p.right = p.left + wide,
                    Align::Center => (p.left, p.right) = (mid - wide / 2.0, mid + wide / 2.0),
                    _ => (p.left, p.right) = (b.right - wide, b.right),
                }
            }
            dotted(&mut text, &mut p);
            p.runs = merged(text);
            // Suite de la dernière ligne d'un paragraphe, après un blanc.
            let ends_here = |x: &Para| x.lines > 1 && x.tabs.is_empty() && (x.base + x.pitch * (x.lines - 1) as f32 - base).abs() < first.size * 0.15 && ink.x0 > x.end && ink.x0 - x.end < first.size * 4.0;
            if p.lines == 1 && p.tabs.is_empty() && p.marker.is_none() && let Some(x) = out.last_mut().filter(|x| ends_here(x)) {
                x.runs.last_mut().unwrap().text.push(' ');
                if let Some(l) = x.rows.last_mut() {
                    l.1.push(' ');
                    l.1.extend(p.runs.iter().map(|r| r.text.as_str()));
                }
                x.runs.append(&mut p.runs);
                (x.end, x.ink) = (ink.x1, union(&x.ink, &ink));
                continue;
            }
            // Suite d'une ligne à tabulations.
            if let Some(x) = out.last_mut().filter(|x| same_line(x) && p.lines == 1) {
                if nested && x.tabs.is_empty() && ink.x0 - x.end < first.size * if self.slides { 0.8 } else { 2.5 } {
                    if ink.x0 - x.end > first.size * 0.12 {
                        x.runs.last_mut().unwrap().text.push(' ');
                    }
                    x.runs.append(&mut p.runs);
                    (x.end, x.ink) = (ink.x1, union(&x.ink, &ink));
                    if x.align == Align::Right {
                        x.right = ink.x1;
                    }
                    continue;
                }
                let stop = if (ink.x1 - right).abs() < 3.0 { (ink.x1, Stop::Right) } else { (ink.x0, Stop::Left) };
                if x.tabs.is_empty() && x.align != Align::Left {
                    (x.align, x.left, x.right) = (Align::Left, x.ink.x0, right);
                }
                let mut tab = x.runs.last().map(|r| r.style.clone()).unwrap_or(p.runs[0].style.clone());
                (tab.underline, tab.link) = (false, None);
                x.runs.push(Run { text: "\t".into(), style: tab });
                x.runs.append(&mut p.runs);
                x.tabs.push(stop);
                x.tabs.append(&mut p.tabs);
                (x.end, x.ink, x.right) = (ink.x1, union(&x.ink, &ink), right);
                continue;
            }
            out.push(p);
        }
        if let Some((m, x, y)) = marker {
            out.push(Para { runs: merged(m), align: Align::Left, left: x, right, indent: 0.0, base: y, pitch: 0.0, lines: 1, rows: Vec::new(), tabs: Vec::new(), marker: None, rule: None, rtl: false, end: x + 5.0, ink: R { x0: x, y0: y - 5.0, x1: x + 5.0, y1: y } });
        }
        agree(&mut out, (left, right));
        out.into_iter().map(Item::Para).collect()
    }

    /// Tableau sans traits : une ligne par rangée de texte ; `seps`, blancs entre ses colonnes.
    fn grid(&mut self, run: Vec<Vec<Elem>>, seps: &[(f32, f32)], z: &Region) -> Table {
        let size = usual_size(&run);
        let n = seps.len() + 1;
        let ink = run.iter().flatten().fold((f32::MAX, f32::MIN), |a, e| (a.0.min(e.rect.x0), a.1.max(e.rect.x1)));
        let edges = |s: &Vec<Elem>| s.iter().fold((f32::MAX, f32::MIN), |a, e| (a.0.min(e.rect.y0), a.1.max(e.rect.y1)));
        let core = |s: &Vec<Elem>| s.iter().map(|e| e.core.1).fold(f32::MIN, f32::max);
        let cores: Vec<f32> = run.iter().map(core).collect();
        let steps: Vec<f32> = cores.windows(2).map(|w| w[1] - w[0]).collect();
        let (low, high) = steps.iter().fold((f32::MAX, 0f32), |a, s| (a.0.min(*s), a.1.max(*s)));
        // Bandes de couleur : tout ce que l'une contient est une même rangée.
        let band = |s: &Vec<Elem>| {
            let y = core(s) - size * 0.3;
            z.shades.iter().position(|s| s.rect.y0 < y && y < s.rect.y1 && s.rect.h() < size * 9.0 && s.rect.x1.min(ink.1) - s.rect.x0.max(ink.0) > (ink.1 - ink.0) * 0.5)
        };
        let mut rows: Vec<Vec<(Elem, usize, usize)>> = Vec::new();
        let mut last_band = None;
        let mut bounds: Vec<(f32, f32)> = Vec::new();
        let facts: Vec<_> = run.iter().map(|s| (band(s), edges(s))).collect();
        let mut made: Vec<Vec<(Elem, usize, usize)>> = run.into_iter().map(|s| s.into_iter().flat_map(|e| split(e, seps, z, size, ink)).collect()).collect();
        for s in &mut made {
            // Un titre plus large que sa colonne empiète sur la voisine : chacun la sienne.
            s.sort_by(|a, b| a.0.rect.x0.total_cmp(&b.0.rect.x0));
            for i in 1..s.len() {
                let (p, q) = s.split_at_mut(i);
                let (p, q) = (&mut p[i - 1], &mut q[0]);
                if p.2 >= q.1 && p.0.rect.x1 <= q.0.rect.x0 + 1.0 {
                    if q.2 > p.2 {
                        q.1 = p.2 + 1;
                    } else if p.1 < q.1 {
                        p.2 = q.1 - 1;
                    }
                }
            }
        }
        let mut counts: Vec<usize> = made.iter().map(Vec::len).filter(|n| *n > 1).collect();
        counts.sort_unstable();
        let usual = counts.get(counts.len() / 2).copied().unwrap_or(2);
        // Un filet entre deux lignes les sépare.
        let ruled = |k: usize| z.rules.iter().any(|r| r.flat && r.line.b - r.line.a > size * 2.0 && r.line.a < ink.1 && r.line.b > ink.0 && r.line.at > cores[k] - 1.0 && r.line.at < cores[k + 1] - size * 0.5);
        let full = |k: usize| z.rules.iter().any(|r| r.flat && r.line.b.min(ink.1) - r.line.a.max(ink.0) > (ink.1 - ink.0) * 0.8 && r.line.at > cores[k] - 1.0 && r.line.at < cores[k + 1] - size * 0.5);
        let traced = (0..steps.len()).filter(|k| full(*k)).count();
        // Suite d'une case sur plusieurs lignes : peu de morceaux, collée à la rangée la plus proche.
        let mut glued = vec![false; made.len()];
        if traced >= 3 && traced * 3 >= steps.len() {
            // Chaque rangée a son filet : tout ce qui est entre deux filets va ensemble.
            (0..steps.len()).for_each(|k| glued[k + 1] = !full(k));
        }
        for i in 0..made.len() {
            let short = made[i].len() * 2 <= usual || (usual < 4 && made[i].len() < usual);
            if !short || low >= high * 0.8 || traced * 3 >= steps.len().max(1) {
                continue;
            }
            let near = |k: usize| steps.get(k).copied().filter(|d| *d < (low + high) / 2.0 && !ruled(k));
            let (up, down) = (i.checked_sub(1).and_then(near), near(i));
            match (up, down) {
                (Some(u), Some(d)) if d < u - 0.4 => glued[i + 1] = true,
                (Some(_), _) => glued[i] = true,
                (None, Some(_)) => glued[i + 1] = true,
                _ => {}
            }
        }
        for (i, (made, (b, e))) in made.into_iter().zip(facts).enumerate() {
            let clash = |r: &Vec<(Elem, usize, usize)>| made.iter().any(|m| m.1 > 0 && r.iter().any(|q| q.1 <= m.2 && m.1 <= q.2));
            let follows = glued[i] || i > 0 && b.is_some() && b == last_band && !rows.last().is_some_and(clash);
            last_band = b;
            match rows.last_mut().filter(|_| follows) {
                Some(r) => {
                    r.extend(made);
                    let l = bounds.last_mut().unwrap();
                    *l = (l.0.min(e.0), l.1.max(e.1));
                }
                None => {
                    rows.push(made);
                    bounds.push(e);
                }
            }
        }
        // Entre deux rangées : un trait ou le bord d'un aplat s'il y en a un, sinon le milieu.
        let (x0, x1) = ink;
        let snap = |a: f32, b: f32| {
            let cut = |y: f32| (a - 1.0..=b + 1.0).contains(&y);
            let shade = z.shades.iter().filter(|s| s.rect.x1.min(x1) - s.rect.x0.max(x0) > (x1 - x0) * 0.3).flat_map(|s| [s.rect.y0, s.rect.y1]).find(|y| cut(*y));
            let found: Vec<&Rule> = z.rules.iter().filter(|r| r.flat && cut(r.line.at) && r.line.a < x1 && r.line.b > x0 && r.line.b - r.line.a > 8.0).collect();
            let cover = |y: f32| found.iter().filter(|r| (r.line.at - y).abs() < 1.5).map(|r| r.line.b - r.line.a).sum::<f32>();
            shade.or_else(|| found.iter().map(|r| r.line.at).max_by(|p, q| cover(*p).total_cmp(&cover(*q))))
        };
        let mut ys = vec![snap(bounds[0].0 - size * 1.5, bounds[0].0).unwrap_or(bounds[0].0 - 1.0)];
        let mut spaced: Vec<Vec<(Elem, usize, usize)>> = Vec::new();
        let mut rows = rows.into_iter();
        for w in bounds.windows(2) {
            spaced.extend(rows.next());
            let (a, b) = (w[0].1.min(w[1].0), w[1].0.max(w[0].1));
            // Aplat, blanc, aplat : une rangée vide entre les deux.
            let wide = |s: &&Shade| s.rect.x1.min(x1) - s.rect.x0.max(x0) > (x1 - x0) * 0.3;
            let edge = |f: &dyn Fn(&R) -> f32| z.shades.iter().filter(wide).map(|s| f(&s.rect)).find(|y| (a - 1.0..=b + 1.0).contains(y));
            if let (Some(p), Some(q)) = (edge(&|r| r.y1), edge(&|r| r.y0))
                && q - p > 4.0
            {
                ys.extend([p.max(ys[ys.len() - 1] + 1.0), q]);
                spaced.push(Vec::new());
                continue;
            }
            let y = snap(a, b).unwrap_or((w[0].1 + w[1].0) / 2.0);
            ys.push(y.max(ys[ys.len() - 1] + 1.0));
        }
        spaced.extend(rows);
        let end = bounds[bounds.len() - 1].1;
        ys.push(snap(end, end + size * 1.5).unwrap_or(end + 1.0).max(ys[ys.len() - 1] + 1.0));
        // Bords du tableau : ceux de ses traits ou de ses aplats.
        let (top, bottom) = (ys[0], ys[ys.len() - 1]);
        let wide = |a: f32, b: f32, y: f32| y >= top - 2.0 && y <= bottom + 2.0 && a <= x0 + 1.0 && b >= x1 - 1.0 && a > x0 - 40.0 && b < x1 + 40.0;
        let flats = detect::joined(z.rules.iter().filter(|r| r.flat).map(|r| r.line).collect());
        let reach = flats.iter().filter(|l| wide(l.a, l.b, l.at)).map(|l| (l.a, l.b)).chain(z.shades.iter().filter(|s| wide(s.rect.x0, s.rect.x1, s.rect.mid().1)).map(|s| (s.rect.x0, s.rect.x1))).next();
        let (l, r) = reach.unwrap_or((x0, x1 + 1.0));
        let mut xs = vec![l.min(x0)];
        // Le plus à droite de ce qui finit dans la colonne, le plus à gauche de ce qui commence dans la suivante.
        let reach: Vec<(f32, f32)> = (0..seps.len()).map(|c| spaced.iter().flatten().fold((f32::MIN, f32::MAX), |a, m| (if m.2 == c { a.0.max(m.0.rect.x1) } else { a.0 }, if m.1 == c + 1 { a.1.min(m.0.rect.x0) } else { a.1 }))).collect();
        xs.extend(seps.iter().zip(&reach).map(|(s, (a, b))| {
            let rule = z.rules.iter().find(|r| !r.flat && r.line.at > s.0 - 1.0 && r.line.at < s.1 + 1.0 && r.line.a < bottom && r.line.b > top);
            rule.map_or(if a < b && *a > x0 && *b < x1 { (a + b) / 2.0 } else { (s.0 + s.1) / 2.0 }, |r| r.line.at)
        }));
        xs.push(r.max(x1));
        // Seuls les filets qui vont d'une colonne à une autre bordent des cases.
        let lined: Vec<Rule> = z.rules.iter().filter(|r| !r.flat || along(&xs, r)).cloned().collect();
        let mut cells = Vec::new();
        for (y, row) in spaced.into_iter().enumerate() {
            // Morceaux réunis dans leurs colonnes ; un titre peut en couvrir plusieurs.
            let mut mine: Vec<(usize, usize, Vec<Elem>)> = Vec::new();
            for (e, mut a, mut b) in row {
                let mut all = vec![e];
                mine.retain_mut(|m| {
                    let touch = m.0 <= b && a <= m.1;
                    if touch {
                        (a, b) = (a.min(m.0), b.max(m.1));
                        all.append(&mut m.2);
                    }
                    !touch
                });
                mine.push((a, b, all));
            }
            for c in 0..n {
                if !mine.iter().any(|m| m.0 <= c && c <= m.1) {
                    mine.push((c, c, Vec::new()));
                }
            }
            mine.sort_by_key(|m| m.0);
            for (a, b, e) in mine {
                let rect = R { x0: xs[a], y0: ys[y], x1: xs[b + 1], y1: ys[y + 1] };
                let items = self.stack(e, (rect.x0, rect.x1), z, true);
                cells.push(cell(z, &lined, [a, y, b - a + 1, 1], rect, items));
            }
        }
        let mut t = Table { xs, ys, cells };
        align_columns(&mut t);
        t
    }

    /// Range les morceaux d'une colonne ou d'une case, du haut vers le bas ; les blocs côte à côte
    /// deviennent un tableau sans bords.
    fn stack(&mut self, elems: Vec<Elem>, span: (f32, f32), z: &Region, nested: bool) -> Vec<Item> {
        self.bands(elems, span, z, nested).into_iter().flat_map(|b| b.cols).flat_map(|c| c.2).collect()
    }

    fn bands(&mut self, elems: Vec<Elem>, span: (f32, f32), z: &Region, nested: bool) -> Vec<Band> {
        let slabs = slabs(elems);
        let mut out: Vec<Band> = Vec::new();
        let mut plain: Vec<Elem> = Vec::new();
        let put = |me: &mut Self, out: &mut Vec<Band>, plain: &mut Vec<Elem>, more: Vec<Item>| {
            let (rows, others): (Vec<Elem>, Vec<Elem>) = std::mem::take(plain).into_iter().partition(|e| matches!(e.kind, Kind::Row(..)));
            // Les paragraphes ne traversent ni tableau ni image.
            let mut cuts: Vec<f32> = others.iter().map(|e| e.core.0).collect();
            cuts.sort_by(f32::total_cmp);
            let mut groups: BTreeMap<usize, Vec<Elem>> = BTreeMap::new();
            for r in rows {
                groups.entry(cuts.iter().filter(|c| **c < r.core.0).count()).or_default().push(r);
            }
            let mut items: Vec<Item> = groups.into_values().flat_map(|g| me.paragraphs(g, span, z, nested)).collect();
            items.extend(others.into_iter().map(|e| match e.kind {
                Kind::Table(t) => Item::Table(*t),
                Kind::Picture(p) => Item::Picture(*p),
                Kind::Row(..) => unreachable!(),
            }));
            items.extend(more);
            items.sort_by(|a, b| top_of(a).total_cmp(&top_of(b)));
            if items.is_empty() {
                return;
            }
            match out.last_mut() {
                Some(b) if b.cols.len() == 1 => b.cols[0].2.append(&mut items),
                _ => out.push(Band { cols: vec![(span.0, span.1, items)] }),
            }
        };
        let mut i = 0;
        while i < slabs.len() {
            let first = spans(slabs[i].iter());
            if first.len() < 2 {
                plain.extend(slabs[i].iter().cloned());
                i += 1;
                continue;
            }
            // Lignes suivantes qui respectent les mêmes blancs.
            let (mut free, mut last, mut j) = (gaps(&first), i, i + 1);
            let low = |s: &Vec<Elem>| s.iter().map(|e| e.core.1).fold(f32::MIN, f32::max);
            let high = |s: &Vec<Elem>| s.iter().map(|e| e.core.0).fold(f32::MAX, f32::min);
            while j < slabs.len() && close(&slabs[j - 1], &slabs[j], z) {
                let s = spans(slabs[j].iter());
                let rest = left_free(&free, &s);
                let several = s.len() > 1;
                // Une ligne de plusieurs morceaux doit partager un blanc intérieur.
                let shares = !several || rest.iter().any(|g| s.iter().any(|a| a.1 <= g.0 + 0.1) && s.iter().any(|a| a.0 >= g.1 - 0.1));
                if rest.is_empty() || !shares || (rest.len() < free.len() && last > i) {
                    break;
                }
                free = rest;
                if several {
                    last = j;
                }
                j += 1;
            }
            let mut end = last + 1;
            let cols = spans(slabs[i..end].iter().flatten());
            if cols.len() < 2 {
                plain.extend(slabs[i].iter().cloned());
                i += 1;
                continue;
            }
            let (kind, contents) = side_kind(&slabs[i..end], &cols, nested);
            // Un tableau, titres de colonnes compris.
            if !matches!(kind, Side::Columns)
                && !contents
                && let Some((stop, seps)) = table_from(&slabs, i, z)
            {
                let t = self.grid(slabs[i..stop].to_vec(), &seps, z);
                put(self, &mut out, &mut plain, vec![Item::Table(t)]);
                i = stop;
                continue;
            }
            match kind {
                Side::Lines => {
                    plain.extend(slabs[i..end].iter().flatten().cloned());
                }
                Side::Columns => {
                    // La plus longue colonne continue seule.
                    while end < j {
                        let s = &slabs[end];
                        let near = high(s) - low(&slabs[end - 1]);
                        let size = s.iter().find_map(|e| if let Kind::Row(_, z, _) = e.kind { Some(z) } else { None }).unwrap_or(10.0);
                        if near > size * 1.6 || !s.iter().all(|e| cols.iter().any(|c| e.rect.x0 >= c.0 - 1.0 && e.rect.x1 <= c.1 + 1.0)) {
                            break;
                        }
                        end += 1;
                    }
                    put(self, &mut out, &mut plain, Vec::new());
                    let mut mine: Vec<Vec<Elem>> = vec![Vec::new(); cols.len()];
                    for e in slabs[i..end].iter().flatten() {
                        let c = cols.iter().enumerate().min_by(|a, b| (a.1.0 - e.rect.x0).abs().total_cmp(&(b.1.0 - e.rect.x0).abs())).unwrap().0;
                        mine[c].push(e.clone());
                    }
                    let made = mine.into_iter().zip(&cols).map(|(e, c)| (c.0, c.1, self.stack(e, *c, z, true))).collect();
                    out.push(Band { cols: made });
                }
                Side::Grid => {
                    let t = self.grid(slabs[i..end].to_vec(), &gaps(&cols), z);
                    put(self, &mut out, &mut plain, vec![Item::Table(t)]);
                }
                Side::Blocks => {
                    let all: Vec<Elem> = slabs[i..end].iter().flatten().cloned().collect();
                    let (y0, y1) = all.iter().fold((f32::MAX, f32::MIN), |a, e| (a.0.min(e.rect.y0), a.1.max(e.rect.y1)));
                    let mut xs = vec![cols[0].0];
                    xs.extend(cols.windows(2).map(|w| w[1].0 - GUTTER / 2.0));
                    xs.push(cols[cols.len() - 1].1 + 1.0);
                    let mut cells = Vec::new();
                    for (c, col) in cols.iter().enumerate() {
                        let mine: Vec<Elem> = all.iter().filter(|e| e.rect.x0 >= col.0 - 0.1 && e.rect.x1 <= col.1 + 0.1).cloned().collect();
                        let rect = R { x0: xs[c], y0, x1: xs[c + 1], y1 };
                        let items = self.stack(mine, (col.0, col.1), z, true);
                        cells.push(Cell { col: c, row: 0, cols: 1, rows: 1, rect, fill: None, borders: [None; 4], items });
                    }
                    put(self, &mut out, &mut plain, vec![Item::Table(Table { xs, ys: vec![y0, y1], cells })]);
                }
            }
            i = end;
        }
        put(self, &mut out, &mut plain, Vec::new());
        out
    }
}

fn top_of(i: &Item) -> f32 {
    match i {
        Item::Para(p) => p.base - p.runs.iter().map(|r| r.style.size).fold(0.0, f32::max) * 0.7,
        _ => i.rect().y0,
    }
}

/// Un filet va-t-il d'un bord de colonne à un autre ?
fn along(xs: &[f32], r: &Rule) -> bool {
    let near = |x: f32| x < xs[0] || x > xs[xs.len() - 1] || xs.iter().any(|c| (c - x).abs() < 9.0);
    near(r.line.a) && near(r.line.b)
}

/// Case : son contenu, l'aplat qui la couvre, les traits qui la bordent.
fn cell(z: &Region, rules: &[Rule], at: [usize; 4], rect: R, items: Vec<Item>) -> Cell {
    let fill = z.shades.iter().rfind(|s| s.rect.common(&rect) > rect.area() * 0.8 && s.rect.area() < z.page.area() * 0.8).map(|s| s.color).filter(|c| c.iter().any(|v| *v < 252));
    let free: Vec<Rule> = rules.iter().filter(|r| r.line.b - r.line.a > 1.0).cloned().collect();
    let borders = [border(&free, true, rect.y0, rect.x0, rect.x1), border(&free, false, rect.x0, rect.y0, rect.y1), border(&free, true, rect.y1, rect.x0, rect.x1), border(&free, false, rect.x1, rect.y0, rect.y1)];
    Cell { col: at[0], row: at[1], cols: at[2], rows: at[3], rect, fill, borders, items }
}

/// Alignement des cases d'une colonne, d'après ses lignes seules.
fn align_columns(t: &mut Table) {
    for c in 0..t.xs.len() - 1 {
        let one = |x: &Cell| (x.col == c && x.cols == 1 && x.items.len() == 1).then(|| if let Item::Para(p) = &x.items[0] { (p.lines == 1 && p.tabs.is_empty() && p.marker.is_none()).then_some((p.ink.x0, p.ink.x1)) } else { None }).flatten();
        let ink: Vec<(f32, f32)> = t.cells.iter().filter_map(one).collect();
        if ink.len() < 2 {
            continue;
        }
        let spread = |f: &dyn Fn(&(f32, f32)) -> f32| {
            let mut v: Vec<f32> = ink.iter().map(f).collect();
            v.sort_by(f32::total_cmp);
            let mid = v[v.len() / 2];
            (v.iter().filter(|x| (**x - mid).abs() < 1.5).count(), mid)
        };
        let (l, r, m) = (spread(&|a| a.0), spread(&|a| a.1), spread(&|a| (a.0 + a.1) / 2.0));
        let (align, edge) = if l.0 >= r.0 && l.0 >= m.0 { (Align::Left, l.1) } else if r.0 >= m.0 { (Align::Right, r.1) } else { (Align::Center, m.1) };
        for x in t.cells.iter_mut().filter(|x| x.col == c && x.cols == 1) {
            let (a, b) = (x.rect.x0, x.rect.x1);
            for i in &mut x.items {
                let Item::Para(p) = i else { continue };
                if p.lines > 1 || !p.tabs.is_empty() || p.marker.is_some() || p.rtl {
                    continue;
                }
                let fits = match align {
                    Align::Left => (p.ink.x0 - edge).abs() < 1.5,
                    Align::Right => (p.ink.x1 - edge).abs() < 1.5,
                    _ => true,
                };
                match align {
                    Align::Right if fits => (p.align, p.left, p.right) = (Align::Right, a, p.ink.x1),
                    Align::Center => {
                        let mid = (p.ink.x0 + p.ink.x1) / 2.0;
                        let half = (mid - a).min(b - mid);
                        (p.align, p.left, p.right) = (Align::Center, mid - half, mid + half);
                    }
                    _ => (p.align, p.left, p.right) = (Align::Left, p.ink.x0, b),
                }
            }
        }
    }
}

/// Largeur d'une ligne écrite sans étirer ses espaces.
fn natural(objs: &[Obj], r: &paragraph::Row, extra: f32, face: &Face) -> f32 {
    let list = letters(objs, std::slice::from_ref(r));
    list.iter().map(|l| extra + if l.c == ' ' { face.advance(' ').unwrap_or(0.25) * r.size } else { glyph_width(&objs[l.part], l.c).unwrap_or(r.size * 0.5) }).sum()
}

/// Où Word coupera ce texte sur cette largeur, avec ses polices : nombre d'espaces avant chaque
/// nouvelle ligne.
fn wrapped(text: &[(char, f32, Style)], faces: &[Face], width: f32, indent: f32, more: f32) -> Vec<usize> {
    let mut out = Vec::new();
    let (mut x, mut word, mut seen) = (indent, 0.0, 0);
    for (c, _, s) in text {
        let w = faces[s.face].advance(*c).unwrap_or(0.5) * (s.size * 2.0).round() / 2.0 * if s.raise == 0 { 1.0 } else { 0.65 } + s.spacing + more;
        if *c == ' ' || *c == '-' {
            // L'espace en fin de ligne déborde sans compter.
            let solid = if *c == '-' { word + w } else { word };
            if x + solid > width && x > 0.0 {
                out.push(seen);
                x = 0.0;
            }
            x += word + w;
            word = 0.0;
            seen += usize::from(*c == ' ');
        } else {
            word += w;
        }
    }
    if x + word > width && x > 0.0 {
        out.push(seen);
    }
    out
}

/// Largeur de ce qui remonterait d'une ligne sur la précédente : son premier mot.
fn word_width(objs: &[Obj], r: &paragraph::Row) -> f32 {
    let list = letters(objs, std::slice::from_ref(r));
    let end = list.iter().position(|l| l.c == ' ').unwrap_or(list.len());
    let end = list[..end].iter().position(|l| l.c == '-').map_or(end, |h| h + 1);
    list[..end].iter().map(|l| glyph_width(&objs[l.part], l.c).unwrap_or(r.size * 0.5)).sum()
}

/// Lignes seules qui se suivent : le même bord droit ou le même milieu dit leur alignement.
fn agree(paras: &mut [Para], (left, right): (f32, f32)) {
    let alone = |p: &Para| p.lines == 1 && p.align == Align::Left && p.marker.is_none() && p.tabs.is_empty() && !p.rtl;
    let mut found: Vec<Option<Align>> = vec![None; paras.len()];
    for i in 1..paras.len() {
        let (a, b) = (&paras[i - 1], &paras[i]);
        let size = a.runs[0].style.size.min(b.runs[0].style.size);
        if !alone(a) || !alone(b) || b.base - a.base > size * 4.0 || (a.ink.x0 - b.ink.x0).abs() < size * 0.8 {
            continue;
        }
        let kind = if (a.ink.x1 - b.ink.x1).abs() < 1.5 { Align::Right } else if ((a.ink.x0 + a.ink.x1) - (b.ink.x0 + b.ink.x1)).abs() < 2.0 { Align::Center } else { continue };
        (found[i - 1], found[i]) = (Some(kind), Some(kind));
    }
    for (p, kind) in paras.iter_mut().zip(found) {
        match kind {
            Some(Align::Right) => (p.align, p.left, p.right) = (Align::Right, left, p.ink.x1),
            Some(Align::Center) => {
                let mid = (p.ink.x0 + p.ink.x1) / 2.0;
                let half = (mid - left).min(right - mid);
                (p.align, p.left, p.right) = (Align::Center, mid - half, mid + half);
            }
            _ => {}
        }
    }
}

/// Lignes centrées ou alignées à droite : une ligne finie avant le bord ne continue pas sur la suivante.
fn apart(objs: &[Obj], b: Block) -> Vec<Block> {
    if !matches!(b.align, Align::Center | Align::Right) || b.rows.len() < 2 {
        return vec![b];
    }
    let widest = b.rows.iter().map(|r| r.width()).fold(0.0, f32::max);
    let mut out: Vec<Block> = Vec::new();
    for r in &b.rows {
        let word = word_width(objs, r);
        match out.last_mut() {
            Some(l) if l.rows[l.rows.len() - 1].width() + r.size * 0.25 + word > widest - r.size * 0.2 => l.rows.push(r.clone()),
            _ => out.push(Block { rows: vec![r.clone()], ..b.clone() }),
        }
    }
    out
}

/// Points de conduite : une tabulation remplie de points.
fn dotted(text: &mut Vec<(char, f32, Style)>, p: &mut Para) {
    if p.lines != 1 {
        return;
    }
    let mut i = 0;
    while i < text.len() {
        if !matches!(text[i].0, '.' | '…' | '·') {
            i += 1;
            continue;
        }
        let end = (i..text.len()).find(|k| !matches!(text[*k].0, '.' | '…' | '·' | ' ')).unwrap_or(text.len());
        let dots: usize = text[i..end].iter().map(|t| match t.0 { '…' => 3, ' ' => 0, _ => 1 }).sum();
        if dots < 5 || end == text.len() || i == 0 {
            i = end.max(i + 1);
            continue;
        }
        let start = if text[i - 1].0 == ' ' { i - 1 } else { i };
        let style = text[i].2.clone();
        text.splice(start..end, [('\t', 0.0, style)]);
        p.tabs.push((p.ink.x1, Stop::Dots));
        p.align = Align::Left;
        p.right = p.right.max(p.ink.x1);
        if p.marker.is_none() {
            p.left = p.ink.x0;
        }
        return;
    }
}

fn merged(text: Vec<(char, f32, Style)>) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    for (c, _, style) in text {
        match out.last_mut() {
            Some(r) if r.style == style => r.text.push(c),
            _ => out.push(Run { text: c.into(), style }),
        }
    }
    out
}

/* ---------------------------------------------------------------- pages */

/// Prépare une copie du document : les champs de formulaire deviennent du texte, les commentaires sont
/// laissés de côté.
pub fn flatten(doc: &PdfDocument, index: i32) -> Result<()> {
    let b = raw_bindings();
    let page = doc.pages().get(index).map_err(|e| anyhow::anyhow!("{e:?}"))?;
    let h = page.raw_handle();
    let mut widgets = 0;
    for i in (0..unsafe { b.FPDFPage_GetAnnotCount(h) }).rev() {
        let a = unsafe { b.FPDFPage_GetAnnot(h, i) };
        let kind = if a.is_null() { 0 } else { unsafe { b.FPDFAnnot_GetSubtype(a) } };
        unsafe { b.FPDFPage_CloseAnnot(a) };
        // Les liens (2) restent : ils ne se dessinent pas.
        if kind == WIDGET {
            widgets += 1;
        } else if kind != 2 {
            unsafe { b.FPDFPage_RemoveAnnot(h, i) };
        }
    }
    if widgets > 0 && unsafe { b.FPDFPage_Flatten(h, 0) } == 0 {
        bail!("champs de la page {} illisibles", index + 1);
    }
    Ok(())
}

/// Copie du document (en clair) sans ses calques masqués : ce qui ne se voit pas ne s'exporte pas.
pub fn visible(pdfium: &Pdfium, plain: Vec<u8>) -> Result<Vec<u8>> {
    if !plain.windows(13).any(|w| w == b"/OCProperties") {
        return Ok(plain);
    }
    Ok(crate::layers::remove_hidden(pdfium, plain)?.0)
}

impl Export {
    pub fn new() -> Export {
        Export::default()
    }

    /// Lecture pour une présentation.
    pub fn slides() -> Export {
        Export { slides: true, ..Export::default() }
    }

    /// Lit une page.
    pub fn page(&mut self, doc: &PdfDocument, index: i32) -> Result<()> {
        let b = raw_bindings();
        let page = doc.pages().get(index).map_err(|e| anyhow::anyhow!("{e:?}"))?;
        let h = page.raw_handle();
        let frame = Frame::of(&page);
        let (pw, ph) = (frame.width(), frame.height());
        let whole = R { x0: 0.0, y0: 0.0, x1: pw, y1: ph };
        let tp = unsafe { b.FPDFText_LoadPage(h) };
        let mut reader = Reader { b, frame, tp, chars: HashMap::new(), spots: Spots::new(), out: Ink::default(), slides: self.slides };
        reader.read_chars();
        for i in 0..unsafe { b.FPDFPage_CountObjects(h) } {
            let o = unsafe { b.FPDFPage_GetObject(h, i) };
            if !o.is_null() {
                reader.walk(o, &crate::content::IDENTITY, 0, false);
            }
        }
        if !tp.is_null() {
            unsafe { b.FPDFText_ClosePage(tp) };
        }
        let (mut ink, spots) = (reader.out, reader.spots);
        // Partie masquée d'une page rognée.
        for list in [&mut ink.texts, &mut ink.hidden] {
            list.retain(|(o, _)| whole.holds(((o.l + o.r) / 2.0, ph - (o.b + o.t) / 2.0)));
        }
        ink.rules.retain(|r| {
            let (a, z, w, h) = (r.line.a, r.line.b, whole.x1, whole.y1);
            if r.flat { a < w && z > 0.0 && (0.0..=h).contains(&r.line.at) } else { a < h && z > 0.0 && (0.0..=w).contains(&r.line.at) }
        });
        ink.shades.retain(|s| overlap(&s.rect, &whole));
        let count = |t: &[(Obj, usize)]| t.iter().map(|(o, _)| o.text.trim().chars().count()).sum::<usize>();
        let big = |ink: &Ink, l: usize| ink.leaves[l].kind == IMAGE && ink.leaves[l].rect.area() > whole.area() * 0.5;
        // Page numérisée : son texte reconnu, sans l'image ; sinon l'image seule.
        let scan = ink.drawn.iter().any(|l| big(&ink, *l));
        if count(&ink.texts) < 20 && count(&ink.hidden) >= 5 {
            let hidden = std::mem::take(&mut ink.hidden);
            ink.texts.extend(hidden);
            ink.drawn = ink.drawn.iter().copied().filter(|l| !big(&ink, *l)).collect();
        } else if scan && count(&ink.texts) < 5 {
            self.report.scanned += 1;
        }
        // Le même texte dessiné deux fois (faux gras, ombre).
        type Place = (f32, f32, (i32, u32));
        let mut seen: HashMap<String, Vec<Place>> = HashMap::new();
        self.heavy = std::mem::take(&mut ink.heavy);
        ink.texts.retain(|(o, _)| {
            if blank(o) {
                return true;
            }
            let at = seen.entry(o.text.clone()).or_default();
            let twice = at.iter().find(|(x, y, _)| (x - o.x).abs() < o.size * 0.12 && (y - o.y).abs() < o.size * 0.12);
            if let Some((x, y, key)) = twice {
                // Décalé d'un cheveu : du faux gras.
                if (x - o.x).abs().max((y - o.y).abs()) > 0.05 {
                    self.heavy.insert(*key);
                }
                return false;
            }
            at.push((o.x, o.y, (o.index, o.l.to_bits())));
            true
        });
        self.used.clear();
        self.looks.clear();
        for (o, _) in &ink.texts {
            self.used.entry(o.font as usize).or_default().extend(o.text.chars());
        }
        if ink.drawn.len() + ink.rules.len() + ink.shades.len() > MANY * 3 {
            let leaves: HashSet<usize> = ink.rules.iter().map(|r| r.leaf).chain(ink.shades.iter().map(|s| s.leaf)).collect();
            ink.drawn.extend(leaves);
            ink.rules.clear();
            ink.shades.clear();
        }

        // Textes de travers : un graphique en a quelques-uns, un plan des centaines, laissés au dessin.
        let mut tilted: Vec<Tilted> = Vec::new();
        self.labels.clear();
        if self.slides && ink.texts.iter().filter(|t| ink.tilts.contains_key(&t.1)).count() <= 150 {
            let (turned, straight): (Vec<_>, Vec<_>) = std::mem::take(&mut ink.texts).into_iter().partition(|t| ink.tilts.contains_key(&t.1));
            ink.texts = straight;
            for (o, l) in turned {
                self.tilt(&o, ink.tilts[&l], ph, &mut tilted);
            }
        }

        // Traits : tableaux, puis soulignements.
        let (mut grids, charts) = grids(&ink, &whole);
        let mut boxes: Vec<R> = Vec::new();
        if self.slides {
            // Un cadre seul reste un dessin, et son texte à part.
            boxes = grids.iter().filter(|g| g.slots.len() < 2).map(Grid::area).collect();
            grids.retain(|g| g.slots.len() > 1);
            // Autour d'un graphique, chaque texte est une étiquette.
            for c in &charts {
                let near = R { x0: c.x0 - 34.0, y0: c.y0 - 14.0, x1: c.x1 + 14.0, y1: c.y1 + 26.0 };
                let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut ink.texts).into_iter().partition(|(o, _)| o.horizontal && near.holds(((o.l + o.r) / 2.0, ph - (o.t + o.b) / 2.0)));
                ink.texts = rest;
                self.labels.extend(mine.into_iter().map(|t| t.0));
            }
        }
        for g in &grids {
            let a = grown(&g.area(), 2.5);
            for r in ink.rules.iter_mut() {
                let d = &r.line;
                let (x, y) = if r.flat { ((d.a + d.b) / 2.0, d.at) } else { (d.at, (d.a + d.b) / 2.0) };
                r.used |= a.holds((x, y)) && (if r.flat { d.a >= a.x0 && d.b <= a.x1 } else { d.a >= a.y0 && d.b <= a.y1 });
            }
        }
        let table_rules: Vec<Rule> = ink.rules.iter().filter(|r| r.used).cloned().collect();
        let mut lines = Vec::new();
        let known = ink.rules.clone();
        for r in ink.rules.iter_mut().filter(|r| r.flat && !r.used && r.width <= 3.0 && !twin(&known, r)) {
            let (a, z, y) = (r.line.a, r.line.b, r.line.at);
            let mut cover = [0f32; 2];
            for (o, _) in ink.texts.iter().filter(|(o, _)| o.horizontal && !blank(o)) {
                let d = y - (ph - o.y);
                let part = (o.r.min(z) - o.l.max(a)).max(0.0);
                if d > -o.size * 0.06 && d < o.size * 0.3 {
                    cover[0] += part;
                } else if -d > o.size * 0.15 && -d < o.size * 0.5 {
                    cover[1] += part;
                }
            }
            for (k, c) in cover.iter().enumerate() {
                if *c >= (z - a) * 0.72 && z - a > 1.5 {
                    lines.push((a, z, y, k == 1));
                    r.used = true;
                    break;
                }
            }
        }
        let marks = Marks { spots, lines, links: crate::page_links(doc, &page) };

        // Aplats repris par une case de tableau.
        for g in &grids {
            let a = grown(&g.area(), 2.0);
            for s in ink.shades.iter_mut() {
                s.used |= inside(&s.rect, &a, 0.0);
            }
        }
        let frames: Vec<[f32; 4]> = ink.rules.iter().filter(|r| !r.flat).map(|r| [r.line.at - 0.2, ph - r.line.b, r.line.at + 0.2, ph - r.line.a]).collect();

        // Tableaux sans traits verticaux : leurs filets et leurs aplats sont repris avant les dessins.
        let mut shades = std::mem::take(&mut ink.shades);
        let mut rules = std::mem::take(&mut ink.rules);
        let region = Region { marks: &marks, rules: &rules, shades: &shades, frames, page: whole };
        let mut texts: Vec<Obj> = ink.texts.iter().filter(|(o, _)| o.horizontal).map(|(o, _)| o.clone()).collect();
        let mut fixed: Vec<Elem> = Vec::new();
        for g in &grids {
            let area = g.area();
            let center = |o: &Obj| ((o.l + o.r) / 2.0, ph - o.y - o.size * 0.3);
            let (mine, rest): (Vec<Obj>, Vec<Obj>) = texts.into_iter().partition(|o| area.holds(center(o)));
            texts = rest;
            let mut cells = Vec::new();
            let zone = Region { marks: &marks, rules: &table_rules, shades: &shades, frames: region.frames.clone(), page: whole };
            for s in &g.slots {
                let r = g.rect(s);
                let objs: Vec<Obj> = mine.iter().filter(|o| { let (x, y) = center(o); x >= r.x0 && x < r.x1 && y >= r.y0 && y < r.y1 }).cloned().collect();
                let rows = row_elems(objs, &[], ph);
                let items = self.stack(rows, (r.x0, r.x1), &zone, true);
                cells.push(cell(&zone, zone.rules, *s, r, items));
            }
            let t = Table { xs: g.xs.clone(), ys: g.ys.clone(), cells };
            fixed.push(Elem { rect: area, core: (area.y0, area.y1), kind: Kind::Table(Box::new(t)) });
        }
        // Présentation : le texte d'un encadré ne se range qu'avec lui-même.
        let cards = if self.slides { cards(&ink, &shades, boxes, &texts, &fixed, &whole) } else { Vec::new() };
        // Premier rangement, sans image : il dit quels filets et quels aplats sont à un tableau.
        let span = |e: &[Elem]| e.iter().fold((f32::MAX, f32::MIN), |a, e| (a.0.min(e.rect.x0), a.1.max(e.rect.x1)));
        let mut tables: Vec<(R, Vec<f32>)> = Vec::new();
        for all in zones(&cards, texts.clone(), fixed.clone(), &region.frames, ph) {
            let bands = self.bands(all.clone(), span(&all), &region, false);
            collect_tables(&bands, self.slides, &mut tables);
        }
        for (t, xs) in &tables {
            let a = grown(t, 2.5);
            rules.iter_mut().for_each(|r| r.used |= r.flat && along(xs, r) && r.line.a >= a.x0 - 1.0 && r.line.b <= a.x1 + 1.0 && r.line.at >= a.y0 && r.line.at <= a.y1);
            shades.iter_mut().for_each(|s| s.used |= inside(&s.rect, &a, 1.0));
        }
        // Filets sous un paragraphe : retrouvés après coup, ils ne sont pas des dessins.
        let mut under: Vec<Rule> = Vec::new();
        let walls: Vec<Line> = rules.iter().filter(|r| !r.flat && !r.used).map(|r| r.line).collect();
        // Le côté d'un cadre reste avec son cadre.
        let framed = |r: &Rule| walls.iter().any(|w| (w.at - r.line.a).abs().min((w.at - r.line.b).abs()) < 2.0 && w.a < r.line.at + 2.0 && w.b > r.line.at - 2.0);
        for r in rules.iter_mut().filter(|r| r.flat && !r.used && r.width <= 6.0 && r.line.b - r.line.a > 60.0 && !framed(r)) {
            under.push(r.clone());
            r.used = true;
        }
        ink.rules = rules;
        ink.shades = shades;
        let mut placed = self.pictures(&page, &frame, &mut ink)?;
        let kept: HashSet<i32> = ink.texts.iter().map(|(_, l)| *l as i32).collect();
        if self.slides {
            let texts: Vec<Obj> = texts.into_iter().filter(|o| kept.contains(&o.index)).collect();
            let (shades, rules) = (std::mem::take(&mut ink.shades), ink.rules.clone());
            let zone = Region { marks: &marks, rules: &rules, shades: &shades, frames: Vec::new(), page: whole };
            let mut bands = Vec::new();
            for all in zones(&cards, texts, fixed, &[], ph) {
                bands.extend(self.bands(all.clone(), span(&all), &zone, false));
            }
            let mut loose = Vec::new();
            for l in clusters(std::mem::take(&mut self.labels), &placed, ph) {
                let rows = row_elems(l, &[], ph);
                loose.extend(self.paragraphs(rows.clone(), span(&rows), &zone, true));
            }
            // Les filets restent des traits.
            for r in under {
                let ends = [Seg::Move(r.line.a.max(0.0), r.line.at), Seg::Line(r.line.b.min(pw), r.line.at)];
                let line = Pencil { width: r.width, color: r.color, alpha: 255, dash: if r.dashed { vec![r.width * 3.0, r.width * 3.0] } else { Vec::new() }, cap: 0 };
                let rect = R { x0: r.line.a.max(0.0), y0: r.line.at, x1: r.line.b.min(pw), y1: r.line.at };
                placed.push(Picture { bytes: Vec::new(), jpeg: false, rect, behind: true, alt: String::new(), sign: None, shapes: vec![Shape { rect, path: ends.to_vec(), fill: None, line: Some(line) }], group: 0 });
            }
            placed.retain(|p| p.sign.is_none_or(|c| !bands.iter_mut().flat_map(|b| &mut b.cols).any(|col| bulleted(&mut col.2, &p.rect, c))));
            self.report.pages += 1;
            self.pages.push(Page { index, width: pw, height: ph, bands, placed, loose, tilted });
            return Ok(());
        }
        let rows = row_elems(texts.into_iter().filter(|o| kept.contains(&o.index)).collect(), &[], ph);
        // Les images que rien ne recouvre entrent dans le texte.
        let mut elems: Vec<Elem> = rows.into_iter().chain(fixed).collect();
        let mut alone: Vec<Elem> = Vec::new();
        let all: Vec<R> = placed.iter().map(|p| p.rect).collect();
        placed.retain(|p| {
            let stacked = all.iter().filter(|q| overlap(q, &p.rect)).count() > 1;
            let small = p.rect.w().min(p.rect.h()) < 12.0 || p.rect.w().max(p.rect.h()) < 40.0;
            let bleeds = p.rect.x0 < 2.0 || p.rect.x1 > pw - 2.0 || p.rect.y0 < 2.0 || p.rect.y1 > ph - 2.0;
            let whole = bleeds || p.rect.area() > whole.area() * 0.6 && !elems.is_empty();
            // Une image collée à plusieurs lignes, ou plus haute que la sienne, les écarterait.
            let beside = elems.iter().any(|e| e.core.0 < p.rect.y1 && e.core.1 > p.rect.y0 && (e.rect.x0 - p.rect.x1).max(p.rect.x0 - e.rect.x1) < GUTTER);
            if p.behind || small || whole || beside || stacked || elems.iter().any(|e| overlap(&e.rect, &p.rect)) {
                return true;
            }
            alone.push(Elem { rect: p.rect, core: (p.rect.y0, p.rect.y1), kind: Kind::Picture(Box::new(p.clone())) });
            false
        });
        let shades = std::mem::take(&mut ink.shades);
        let rules = ink.rules.clone();
        let zone = Region { marks: &marks, rules: &rules, shades: &shades, frames: Vec::new(), page: whole };
        // Une image à côté d'un texte reste à sa place, sauf dans une page en colonnes.
        let mut bands = Vec::new();
        for pass in 0..2 {
            let mut tried = elems.clone();
            tried.extend(alone.iter().cloned());
            if tried.is_empty() {
                break;
            }
            bands = self.bands(tried, span(&elems.iter().chain(&alone).cloned().collect::<Vec<_>>()), &zone, false);
            let beside = |p: &R| bands.iter().any(|b| b.cols.iter().any(|c| c.2.iter().any(|i| matches!(i, Item::Table(t) if holds_picture(t, p)))));
            let (out, stay): (Vec<Elem>, Vec<Elem>) = alone.iter().cloned().partition(|e| beside(&e.rect));
            if out.is_empty() || pass == 1 {
                break;
            }
            alone = stay;
            placed.extend(out.into_iter().filter_map(|e| if let Kind::Picture(p) = e.kind { Some(*p) } else { None }));
        }
        elems.clear();
        underline_paragraphs(&mut bands, under, &mut placed, &whole)?;
        placed.retain(|p| p.sign.is_none_or(|c| !bands.iter_mut().flat_map(|b| &mut b.cols).any(|col| bulleted(&mut col.2, &p.rect, c))));
        if let Ok(Some(reading)) = crate::structure::read(doc, &page) {
            headings(&reading.nodes, &mut self.titles);
        }
        self.report.pages += 1;
        self.pages.push(Page { index, width: pw, height: ph, bands, placed, loose: Vec::new(), tilted });
        Ok(())
    }

    /// Écrit le fichier Word.
    pub fn finish(mut self, title: &str, target: &Path) -> Result<Report> {
        let bytes = crate::docx::write(&mut self, title)?;
        crate::atomic_write(target, |f| {
            use std::io::Write;
            f.write_all(&bytes)?;
            Ok(())
        })?;
        self.report.bytes = bytes.len() as u64;
        Ok(self.report)
    }
}

/// Encadrés d'une diapositive : aplats, formes fermées et images qui portent du texte, du plus petit au
/// plus grand. Les cases colorées d'un tableau, collées les unes aux autres, n'en sont pas.
fn cards(ink: &Ink, shades: &[Shade], boxes: Vec<R>, texts: &[Obj], fixed: &[Elem], page: &R) -> Vec<R> {
    let b = raw_bindings();
    let ph = page.y1;
    let closed = |l: &usize| {
        let leaf = &ink.leaves[*l];
        leaf.kind == IMAGE || leaf.kind == PATH && unsafe { b.FPDFPath_CountSegments(leaf.h) } <= 24
    };
    let mut all: Vec<R> = shades.iter().filter(|s| !s.used).map(|s| s.rect).chain(ink.drawn.iter().filter(|l| closed(l)).map(|l| ink.leaves[*l].rect)).chain(boxes).collect();
    all.retain(|r| r.area() < page.area() * 0.6 && r.w().min(r.h()) > 6.0);
    all.sort_by(|a, b| a.area().total_cmp(&b.area()));
    // La même forme dessinée deux fois : ombre, fond puis contour.
    let near = |a: &R, b: &R| (a.x0 - b.x0).abs().max((a.x1 - b.x1).abs()).max((a.y0 - b.y0).abs()).max((a.y1 - b.y1).abs()) < 3.0;
    all.dedup_by(|a, b| near(a, b));
    let touch = |a: &R, b: &R| {
        let (w, h) = (a.x1.min(b.x1) - a.x0.max(b.x0), a.y1.min(b.y1) - a.y0.max(b.y0));
        let (beside, above) = (w.abs() < 2.5 && h > a.h().min(b.h()) * 0.6, h.abs() < 2.5 && w > a.w().min(b.w()) * 0.6);
        beside && (a.h() - b.h()).abs() < 3.0 || above && (a.w() - b.w()).abs() < 3.0
    };
    let words: Vec<(R, f32)> = texts.iter().filter(|o| !blank(o)).map(|o| (R { x0: o.l, y0: ph - o.t, x1: o.r, y1: ph - o.b }, ph - o.y)).collect();
    let kept: Vec<R> = all
        .iter()
        .filter(|r| {
            let mine: Vec<&(R, f32)> = words.iter().filter(|w| r.holds(w.0.mid())).collect();
            if mine.is_empty() || mine.iter().any(|w| !inside(&w.0, r, 4.0)) || all.iter().any(|q| touch(r, q)) || fixed.iter().any(|f| overlap(&f.rect, r) && !inside(&f.rect, r, 2.0)) {
                return false;
            }
            // Bande d'un tableau : une seule ligne, en plusieurs morceaux.
            let one = mine.iter().all(|w| (w.1 - mine[0].1).abs() < 2.0);
            let mut x: Vec<(f32, f32)> = mine.iter().map(|w| (w.0.x0, w.0.x1)).collect();
            x.sort_by(|a, b| a.0.total_cmp(&b.0));
            !(one && x.windows(2).any(|w| w[1].0 - w[0].1 > 12.0))
        })
        .copied()
        .collect();
    kept
}

/// Range textes et tableaux par encadré ; d'abord ce qui n'est dans aucun.
fn zones(cards: &[R], texts: Vec<Obj>, fixed: Vec<Elem>, frames: &[[f32; 4]], ph: f32) -> Vec<Vec<Elem>> {
    let home = |p: (f32, f32)| cards.iter().position(|c| c.holds(p)).map_or(0, |i| i + 1);
    let mut objs: Vec<Vec<Obj>> = vec![Vec::new(); cards.len() + 1];
    let mut last = 0;
    for o in texts {
        // Une espace seule suit le mot d'avant.
        if !blank(&o) {
            last = home(((o.l + o.r) / 2.0, ph - (o.b + o.t) / 2.0));
        }
        objs[last].push(o);
    }
    let mut out: Vec<Vec<Elem>> = objs.into_iter().map(|o| row_elems(o, frames, ph)).collect();
    for e in fixed {
        out[home(e.rect.mid())].push(e);
    }
    out.retain(|z| !z.is_empty());
    let corner = |z: &Vec<Elem>| z.iter().fold((f32::MAX, f32::MAX), |a, e| (a.0.min(e.rect.y0), a.1.min(e.rect.x0)));
    by_rows(&mut out, 8.0, |z| corner(z));
    out
}

/// Range de haut en bas, et de gauche à droite ce qui est à la même hauteur, à `tol` près. `place` : haut,
/// gauche. (Comparer deux à deux « à peu près à la même hauteur » ne donnerait pas un ordre.)
pub(crate) fn by_rows<T>(v: &mut [T], tol: f32, place: impl Fn(&T) -> (f32, f32)) {
    v.sort_by(|a, b| place(a).0.total_cmp(&place(b).0));
    let mut i = 0;
    while i < v.len() {
        let top = place(&v[i]).0;
        let end = (i..v.len()).find(|k| place(&v[*k]).0 - top >= tol).unwrap_or(v.len());
        v[i..end].sort_by(|a, b| place(a).1.total_cmp(&place(b).1));
        i = end.max(i + 1);
    }
}

/// Étiquettes d'un dessin : les lignes d'une même étiquette ensemble, les autres à part.
fn clusters(objs: Vec<Obj>, placed: &[Picture], ph: f32) -> Vec<Vec<Obj>> {
    let rects: Vec<R> = placed.iter().flat_map(|p| &p.shapes).filter(|s| s.path.len() > 2).map(|s| s.rect).collect();
    let mid = |o: &Obj| ((o.l + o.r) / 2.0, ph - (o.b + o.t) / 2.0);
    let homes: Vec<Vec<usize>> = objs.iter().map(|o| (0..rects.len()).filter(|i| rects[*i].holds(mid(o))).collect()).collect();
    let mut id: Vec<usize> = (0..objs.len()).collect();
    for i in 0..objs.len() {
        for j in 0..i {
            let (a, b) = (&objs[i], &objs[j]);
            let size = a.size.min(b.size);
            let dy = (a.y - b.y).abs();
            let beside = dy < size * 0.3 && (a.l - b.r).max(b.l - a.r) < size * 0.45;
            let below = dy >= size * 0.3 && dy < size * 1.45 && (a.size - b.size).abs() < size * 0.06 && a.l < b.r && b.l < a.r;
            if (beside || below) && homes[i] == homes[j] && id[i] != id[j] {
                let (from, to) = (id[i].max(id[j]), id[i].min(id[j]));
                id.iter_mut().filter(|k| **k == from).for_each(|k| *k = to);
            }
        }
    }
    let mut out: BTreeMap<usize, Vec<Obj>> = BTreeMap::new();
    for (o, k) in objs.into_iter().zip(id) {
        out.entry(k).or_default().push(o);
    }
    out.into_values().collect()
}

fn headings(nodes: &[crate::structure::ReadNode], out: &mut Vec<(String, u8)>) {
    for n in nodes {
        if n.role == "h" {
            fn all(n: &crate::structure::ReadNode) -> String {
                n.text.clone() + &n.kids.iter().map(all).collect::<String>()
            }
            let text = crate::docx::squeeze(&all(n));
            if !text.is_empty() {
                out.push((text, n.level));
            }
        } else {
            headings(&n.kids, out);
        }
    }
}

/// Donne la puce dessinée en `r` au paragraphe qu'elle précède.
fn bulleted(items: &mut [Item], r: &R, sign: char) -> bool {
    items.iter_mut().any(|i| match i {
        Item::Para(p) => {
            let style = p.runs[0].style.clone();
            let (size, y) = (style.size, r.mid().1);
            let start = p.left + p.indent;
            let fits = p.marker.is_none() && !p.rtl && matches!(p.align, Align::Left | Align::Justify) && r.w() < size * 0.55 && start > r.x1 && start - r.x1 < size * 2.5 && y < p.base && y > p.base - size * 0.8 && (p.lines == 1 || p.indent.abs() < 1.0);
            if fits {
                p.indent = 0.0;
                p.left = start;
                p.marker = Some(Marker { runs: vec![Run { text: sign.into(), style: Style { underline: false, strike: false, raise: 0, spacing: 0.0, link: None, ..style } }], x: r.x0 });
                p.ink.x0 = r.x0;
            }
            fits
        }
        Item::Table(t) => t.cells.iter_mut().any(|c| bulleted(&mut c.items, r, sign)),
        Item::Picture(_) => false,
    })
}

fn holds_picture(t: &Table, p: &R) -> bool {
    t.cells.iter().flat_map(|c| &c.items).any(|i| match i {
        Item::Picture(q) => q.rect == *p,
        Item::Table(t) => holds_picture(t, p),
        Item::Para(_) => false,
    })
}

/// Vrai tableau pour une présentation, ou blocs posés côte à côte ?
pub(crate) fn tabular(t: &Table) -> bool {
    let (rows, cols) = (t.ys.len() - 1, t.xs.len() - 1);
    if t.cells.len() < 2 || t.cells.iter().any(|c| c.items.iter().any(|i| matches!(i, Item::Table(n) if tabular(n)))) {
        return false;
    }
    let drawn = t.cells.iter().filter(|c| c.fill.is_some() || c.borders.iter().any(Option::is_some)).count();
    if drawn * 2 >= t.cells.len() {
        return rows > 1 || cols > 1;
    }
    // Sans traits ni couleurs : des rangées de cases d'une ligne.
    let full: Vec<&Cell> = t.cells.iter().filter(|c| !c.items.is_empty()).collect();
    let short = full.iter().filter(|c| matches!(&c.items[..], [Item::Para(p)] if p.lines == 1 && p.tabs.is_empty())).count();
    rows >= 3 && cols >= 2 && short * 5 >= full.len() * 4 && full.len() * 3 >= rows * cols * 2
}

fn collect_tables(bands: &[Band], slides: bool, out: &mut Vec<(R, Vec<f32>)>) {
    for i in bands.iter().flat_map(|b| &b.cols).flat_map(|c| &c.2) {
        if let Item::Table(t) = i
            && t.cells.len() > 1
            && t.ys.len() > 2
            && (!slides || tabular(t))
        {
            out.push((i.rect(), t.xs.clone()));
        }
    }
}

/// Filet sous un paragraphe : une bordure ; sinon il est dessiné à sa place.
fn underline_paragraphs(bands: &mut [Band], rules: Vec<Rule>, placed: &mut Vec<Picture>, page: &R) -> Result<()> {
    for r in rules {
        let (a, b, y) = (r.line.a, r.line.b, r.line.at);
        let mut best: Option<&mut Para> = None;
        for p in bands.iter_mut().flat_map(|b| &mut b.cols).flat_map(|c| &mut c.2) {
            if let Item::Para(p) = p {
                let base = p.base + p.pitch * (p.lines - 1) as f32;
                let fits = (p.left.min(p.ink.x0) - a).abs() < 4.0 && (p.lines == 1 || (p.right - b).abs() < 6.0) && p.align != Align::Center && p.tabs.is_empty() || (p.left - a).abs() < 4.0 && (p.right - b).abs() < 6.0;
                if fits && y > base && y - base < 30.0 && p.rule.is_none() && best.as_ref().is_none_or(|q| q.base < p.base) {
                    best = Some(p);
                }
            }
        }
        match best {
            Some(p) => {
                p.right = if p.align == Align::Left && p.lines == 1 { b } else { p.right };
                p.rule = Some((y - r.width / 2.0, r.width, r.color));
            }
            None => {
                let d = r.width / 2.0;
                let rect = R { x0: a.max(0.0), y0: y - d, x1: b.min(page.x1), y1: y + d };
                let px: Vec<u8> = [r.color[0], r.color[1], r.color[2], 255].repeat(4);
                let (bytes, _) = encoded(2, 2, &px, false)?;
                placed.push(Picture { bytes, jpeg: false, rect, behind: true, alt: String::new(), sign: None, shapes: Vec::new(), group: 0 });
            }
        }
    }
    Ok(())
}
