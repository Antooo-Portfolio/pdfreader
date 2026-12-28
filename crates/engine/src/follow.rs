//! Phase 2, « Modifier le texte » : ce qui accompagne un paragraphe quand il est remis en page.
//!
//! Le soulignement d'un mot, son lien ou son surlignage n'ont, dans un PDF, aucun rapport avec lui : ce
//! sont un trait et un rectangle posés au même endroit. Ils sont reconnus par leur place, puis remis sous
//! les mêmes mots. Ce qui suit un paragraphe devenu plus long descend d'autant, tant que la page a la place
//! (l'espace libre est pris d'abord, le pied de page ne bouge pas).
//!
//! Rectangles : [gauche, bas, droite, haut], repère de la page affichée, depuis le bas.

use std::collections::{BTreeMap, HashMap, HashSet};

use anyhow::{Context, Result};
use lopdf::{Dictionary, Object, ObjectId};
use pdfium_render::prelude::*;

use crate::Frame;
use crate::content::{self, Kind, Matrix, Shown, mul};
use crate::surgery::{self, Surgeon};

pub(crate) type Rect = [f32; 4];

const TEXT_OBJECT: i32 = 1;
const PATH_OBJECT: i32 = 2;

fn overlaps(a: &Rect, b: &Rect, by: f32) -> bool {
    a[0] + by < b[2] && b[0] + by < a[2] && a[1] + by < b[3] && b[1] + by < a[3]
}

fn within(a: &Rect, b: &Rect, tol: f32) -> bool {
    a[0] >= b[0] - tol && a[1] >= b[1] - tol && a[2] <= b[2] + tol && a[3] <= b[3] + tol
}

fn center(r: &Rect) -> (f32, f32) {
    ((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0)
}

/* ---------------------------------------------------------------- page */

/// Objet dessiné par la page.
pub(crate) struct Item {
    pub op: usize,
    pub kind: i32,
    pub rect: Rect,
    /// Rien de visible (espaces).
    pub blank: bool,
    color: [u32; 4],
}

/// Objets de la page (document rendu par [`Surgeon::tagged`]). None : l'un d'eux n'est pas identifié.
pub(crate) fn items(page: &PdfPage, frame: &Frame) -> Option<Vec<Item>> {
    let b = raw_bindings();
    let h = page.raw_handle();
    let mut out = Vec::new();
    for i in 0..unsafe { b.FPDFPage_CountObjects(h) } {
        let o = unsafe { b.FPDFPage_GetObject(h, i) };
        if o.is_null() {
            return None;
        }
        let (mut l, mut bt, mut r, mut t) = (0f32, 0f32, 0f32, 0f32);
        unsafe { b.FPDFPageObj_GetBounds(o, &mut l, &mut bt, &mut r, &mut t) };
        let kind = unsafe { b.FPDFPageObj_GetType(o) };
        let (l, bt, r, t) = frame.rect_to_view(l, bt, r, t);
        let [mut cr, mut cg, mut cb, mut ca] = [0u32, 0, 0, 255];
        unsafe { b.FPDFPageObj_GetFillColor(o, &mut cr, &mut cg, &mut cb, &mut ca) };
        out.push(Item { op: surgery::op_of(b, o)?, kind, rect: [l, bt, r, t], blank: kind == TEXT_OBJECT && (r - l < 0.01 || t - bt < 0.01), color: [cr, cg, cb, ca] });
    }
    Some(out)
}

/// Lettre dessinée : son cadre (toute sa chasse) et sa ligne de base.
struct Drawn {
    c: char,
    rect: Rect,
    y: f32,
}

fn drawn(page: &PdfPage, frame: &Frame, ops: &HashSet<usize>) -> Vec<Drawn> {
    let b = raw_bindings();
    let tp = unsafe { b.FPDFText_LoadPage(page.raw_handle()) };
    let mut out = Vec::new();
    if tp.is_null() {
        return out;
    }
    let mut mine: HashMap<usize, bool> = HashMap::new();
    for i in 0..unsafe { b.FPDFText_CountChars(tp) } {
        if unsafe { b.FPDFText_IsGenerated(tp, i) } == 1 {
            continue;
        }
        let o = unsafe { b.FPDFText_GetTextObject(tp, i) };
        if o.is_null() || !*mine.entry(o as usize).or_insert_with(|| surgery::op_of(b, o).is_some_and(|k| ops.contains(&k))) {
            continue;
        }
        let c = char::from_u32(unsafe { b.FPDFText_GetUnicode(tp, i) }).unwrap_or('\u{fffd}');
        let c = if c == '\u{2}' { '-' } else { c };
        if c.is_whitespace() || c.is_control() {
            continue;
        }
        let mut r = FS_RECTF { left: 0.0, top: 0.0, right: 0.0, bottom: 0.0 };
        let (mut x, mut y) = (0f64, 0f64);
        unsafe {
            b.FPDFText_GetLooseCharBox(tp, i, &mut r);
            b.FPDFText_GetCharOrigin(tp, i, &mut x, &mut y);
        }
        let (l, bt, rt, t) = frame.rect_to_view(r.left, r.bottom, r.right, r.top);
        out.push(Drawn { c, rect: [l, bt, rt, t], y: frame.to_view(x as f32, y as f32).1 });
    }
    unsafe { b.FPDFText_ClosePage(tp) };
    out
}

/// Place d'une lettre : sa ligne et son cadre.
pub(crate) type Spot = Option<(usize, Rect)>;

/// Place de chaque lettre de `text` (None : une espace), dessinée par `ops` sur les lignes de base
/// `lines`. None : ce qui est dessiné n'est pas ce texte.
pub(crate) fn spots(page: &PdfPage, frame: &Frame, ops: &HashSet<usize>, lines: &[f32], text: &[char]) -> Option<Vec<Spot>> {
    let mut rows: Vec<Vec<Drawn>> = lines.iter().map(|_| Vec::new()).collect();
    for d in drawn(page, frame, ops) {
        let r = (0..lines.len()).min_by(|a, b| (lines[*a] - d.y).abs().total_cmp(&(lines[*b] - d.y).abs()))?;
        rows[r].push(d);
    }
    for r in &mut rows {
        r.sort_by(|a, b| a.rect[0].total_cmp(&b.rect[0]));
    }
    let mut seen = rows.iter().enumerate().flat_map(|(r, d)| d.iter().map(move |d| (r, d))).peekable();
    let plain = |c: char| match c {
        '’' => '\'',
        '\u{2010}' | '\u{2011}' | '\u{ad}' => '-',
        c => c,
    };
    let mut out = Vec::with_capacity(text.len());
    for &c in text {
        if c.is_whitespace() {
            out.push(None);
            continue;
        }
        // Le tiret d'un mot coupé en fin de ligne n'est pas une lettre du texte.
        while seen.peek().is_some_and(|(_, d)| plain(d.c) == '-' && plain(c) != '-') {
            seen.next();
        }
        let (r, d) = seen.next()?;
        if plain(d.c) != plain(c) {
            return None;
        }
        out.push(Some((r, d.rect)));
    }
    Some(out)
}

/* ---------------------------------------------------------------- annotations */

/// Annotation de la page : son rang dans /Annots.
pub(crate) struct Note {
    at: usize,
    link: bool,
    /// Surlignage, soulignement… : posé sur du texte.
    markup: bool,
    rect: Rect,
    quads: Vec<Rect>,
    /// Ce que vise un lien.
    target: Vec<u8>,
}

fn numbers(o: &Object) -> Vec<f32> {
    o.as_array().map(|a| a.iter().filter_map(|v| v.as_float().ok()).collect()).unwrap_or_default()
}

fn list(s: &Surgeon) -> (Vec<Object>, Option<ObjectId>) {
    let (doc, page) = s.page();
    match doc.get_dictionary(page).ok().and_then(|d| d.get(b"Annots").ok()) {
        Some(Object::Array(a)) => (a.clone(), None),
        Some(Object::Reference(r)) => (doc.get_object(*r).ok().and_then(|o| o.as_array().ok().cloned()).unwrap_or_default(), Some(*r)),
        _ => (Vec::new(), None),
    }
}

pub(crate) fn notes(s: &Surgeon, frame: &Frame) -> Vec<Note> {
    let (doc, _) = s.page();
    let (list, _) = list(s);
    let view = |v: &[f32]| {
        let xs = v.iter().step_by(2).copied();
        let ys = v.iter().skip(1).step_by(2).copied();
        let (l, b, r, t) = frame.rect_to_view(xs.clone().fold(f32::MAX, f32::min), ys.clone().fold(f32::MAX, f32::min), xs.fold(f32::MIN, f32::max), ys.fold(f32::MIN, f32::max));
        [l, b, r, t]
    };
    let mut out = Vec::new();
    for (at, o) in list.iter().enumerate() {
        let Some(d) = surgery::dict_at(doc, Some(o)) else { continue };
        let kind = d.get(b"Subtype").and_then(|n| n.as_name()).unwrap_or_default();
        let rect = d.get(b"Rect").ok().and_then(|r| doc.dereference(r).ok()).map(|(_, r)| numbers(r)).unwrap_or_default();
        if kind == b"Popup" || rect.len() != 4 {
            continue;
        }
        let quads = d.get(b"QuadPoints").map(numbers).unwrap_or_default().as_chunks::<8>().0.iter().map(|q| view(q)).collect();
        let target = [&b"A"[..], b"Dest"].iter().filter_map(|k| d.get(k).ok()).map(|o| format!("{o:?}")).collect::<String>().into_bytes();
        out.push(Note { at, link: kind == b"Link", markup: matches!(kind, b"Highlight" | b"Underline" | b"StrikeOut" | b"Squiggly"), rect: view(&rect), quads, target });
    }
    out
}

/* ---------------------------------------------------------------- ce qui accompagne les mots */

/// Ligne du paragraphe d'origine.
pub(crate) struct Line {
    pub y: f32,
    pub size: f32,
}

enum Worn {
    /// Traits ou fonds dessinés par la page, d'un même aspect.
    Paint(Vec<usize>),
    /// Liens vers une même cible (rangs dans les notes).
    Links(Vec<usize>),
    /// Surlignage d'un commentaire.
    Markup(usize),
}

/// Ce que portent des lettres du paragraphe.
pub(crate) struct Wear {
    what: Worn,
    /// Rangs des lettres dans l'ancien texte.
    pub letters: HashSet<usize>,
    /// Cadre du modèle et ligne où il est.
    model: Rect,
    row: usize,
    /// Le modèle tient sur une ligne : sa hauteur est gardée.
    single: bool,
    /// Débord à gauche de la première lettre, à droite de la dernière.
    pad: (f32, f32),
}

/// Traits, fonds, liens et surlignages posés sur les lettres du paragraphe. Les traits reconnus sont
/// rendus aussi à part : ils ne font pas partie de ce qui suit.
pub(crate) fn worn(items: &[Item], notes: &[Note], lines: &[Line], old: &[Spot]) -> Vec<Wear> {
    let under = |r: &Rect, row: usize| -> Vec<usize> { old.iter().enumerate().filter(|(_, s)| s.is_some_and(|(k, b)| k == row && (r[0] - 0.5..=r[2] + 0.5).contains(&center(&b).0))).map(|(i, _)| i).collect() };
    let ends = |l: &[usize]| Some((old[*l.first()?]?.1[0], old[*l.last()?]?.1[2]));
    let mut out: Vec<Wear> = Vec::new();
    // Lettres qui se suivent, aux espaces près.
    let next = |a: &HashSet<usize>, first: usize| a.iter().max().is_some_and(|m| *m < first && (m + 1..first).all(|i| old[i].is_none()));

    // Objet peint, sa ligne, les lettres qu'il couvre, et ce dont il les dépasse.
    type Paint = (usize, usize, Vec<usize>, (f32, f32));
    let mut paints: Vec<Paint> = Vec::new();
    for (n, it) in items.iter().enumerate().filter(|(_, i)| i.kind == PATH_OBJECT) {
        let [l, b, r, t] = it.rect;
        let hit = lines.iter().enumerate().find_map(|(k, line)| {
            let (h, mid) = (t - b, (b + t) / 2.0 - line.y);
            let thin = h <= line.size * 0.16 + 0.5 && mid > -line.size * 0.4 && mid < line.size * 0.6;
            let band = h > line.size * 0.7 && h < line.size * 1.7 && b > line.y - line.size * 0.6 && t < line.y + line.size * 1.4;
            if !(thin || band) || r - l < 1.0 {
                return None;
            }
            // Un filet de la page ne s'arrête pas aux mots.
            let on = under(&it.rect, k);
            let (from, to) = ends(&on)?;
            let tol = line.size * 0.35;
            ((from - l).abs() <= tol && (r - to).abs() <= tol).then_some((k, on, (from - l, r - to)))
        });
        if let Some((k, on, pad)) = hit {
            paints.push((n, k, on, pad));
        }
    }
    paints.sort_by_key(|p| p.2[0]);
    for (n, row, on, pad) in paints {
        let it = &items[n];
        let alike = |w: &Wear| {
            let Worn::Paint(_) = &w.what else { return false };
            let (a, b) = (lines[w.row].y, lines[row].y);
            let same = items.iter().find(|i| matches!(&w.what, Worn::Paint(v) if v[0] == i.op)).is_some_and(|i| i.color == it.color);
            same && (w.model[1] - a - it.rect[1] + b).abs() < 0.3 && (w.model[3] - a - it.rect[3] + b).abs() < 0.3 && next(&w.letters, on[0])
        };
        match out.iter_mut().find(|w| alike(w)) {
            Some(w) => {
                if let Worn::Paint(v) = &mut w.what {
                    v.push(it.op);
                }
                w.letters.extend(on);
            }
            None => out.push(Wear { what: Worn::Paint(vec![it.op]), letters: on.into_iter().collect(), model: it.rect, row, single: true, pad }),
        }
    }

    for (n, note) in notes.iter().enumerate().filter(|(_, n)| n.link || n.markup) {
        let areas = if note.quads.is_empty() { std::slice::from_ref(&note.rect) } else { &note.quads[..] };
        let mut on: Vec<usize> = areas.iter().flat_map(|r| (0..lines.len()).filter(|k| (r[1]..=r[3]).contains(&(lines[*k].y + lines[*k].size * 0.25))).flat_map(|k| under(r, k)).collect::<Vec<_>>()).collect();
        on.sort_unstable();
        on.dedup();
        let (Some(&first), Some((from, to))) = (on.first(), ends(&on)) else { continue };
        // Posé sur ces mots, et non sur une zone plus grande qui les contient.
        let row = old[first].map_or(0, |s| s.0);
        let single = on.iter().all(|i| old[*i].is_some_and(|s| s.0 == row));
        let tol = lines[row].size * 0.8;
        if note.link && single && note.quads.is_empty() && ((from - note.rect[0]).abs() > tol || (note.rect[2] - to).abs() > tol) {
            continue;
        }
        let model = if single { areas[0] } else { note.rect };
        let pad = if single { ((from - model[0]).clamp(-tol, tol), (model[2] - to).clamp(-tol, tol)) } else { (0.0, 0.0) };
        if note.link
            && let Some(w) = out.iter_mut().find(|w| matches!(&w.what, Worn::Links(v) if notes[v[0]].target == note.target) && next(&w.letters, first))
        {
            if let Worn::Links(v) = &mut w.what {
                v.push(n);
            }
            w.letters.extend(on);
            continue;
        }
        out.push(Wear { what: if note.link { Worn::Links(vec![n]) } else { Worn::Markup(n) }, letters: on.into_iter().collect(), model, row, single, pad });
    }
    out
}

/// Traits et fonds du paragraphe (dessins).
pub(crate) fn painted(worn: &[Wear]) -> HashSet<usize> {
    worn.iter().filter_map(|w| if let Worn::Paint(v) = &w.what { Some(v.iter().copied()) } else { None }).flatten().collect()
}

/// Notes posées sur le paragraphe.
fn noted(worn: &[Wear]) -> HashSet<usize> {
    worn.iter()
        .flat_map(|w| match &w.what {
            Worn::Links(v) => v.clone(),
            Worn::Markup(n) => vec![*n],
            Worn::Paint(_) => Vec::new(),
        })
        .collect()
}

/// Ce que le paragraphe est devenu.
pub(crate) struct Laid<'a> {
    /// Pour chaque lettre du nouveau texte, celle de l'ancien dont elle a le style.
    pub from: &'a [usize],
    pub spots: &'a [Spot],
    /// Nouvelles lignes de base.
    pub lines: &'a [f32],
    pub old: &'a [Line],
}

/// Remet sous les mêmes mots ce qu'ils portaient.
pub(crate) fn wear(s: &mut Surgeon, frame: &Frame, worn: &[Wear], notes: &[Note], laid: &Laid) -> Result<()> {
    let mut changes: Vec<(usize, Change)> = Vec::new();
    for w in worn {
        // Cadres, ligne par ligne, des lettres qui se suivent.
        let mut runs: Vec<(usize, Rect)> = Vec::new();
        let mut open = false;
        for (i, spot) in laid.spots.iter().enumerate() {
            let Some((row, r)) = *spot else { continue };
            if !w.letters.contains(&laid.from[i]) {
                open = false;
                continue;
            }
            match runs.last_mut().filter(|(k, _)| open && *k == row) {
                Some((_, b)) => *b = [b[0].min(r[0]), b[1].min(r[1]), b[2].max(r[2]), b[3].max(r[3])],
                None => runs.push((row, r)),
            }
            open = true;
        }
        let home = laid.old[w.row].y;
        let places: Vec<Rect> = runs
            .iter()
            .map(|(row, r)| if w.single { [r[0] - w.pad.0, w.model[1] - home + laid.lines[*row], r[2] + w.pad.1, w.model[3] - home + laid.lines[*row]] } else { *r })
            .collect();
        match &w.what {
            Worn::Paint(ops) => {
                if let [one] = places[..]
                    && ops.len() == 1
                    && within(&one, &w.model, 0.3)
                    && within(&w.model, &one, 0.3)
                {
                    continue;
                }
                s.repaint(ops, &places.iter().map(|p| stretch(frame, &w.model, p)).collect::<Vec<_>>())?;
            }
            Worn::Links(v) => {
                for (i, n) in v.iter().enumerate() {
                    let many = i + 1 == v.len() && places.len() > v.len();
                    let boxed = !notes[*n].quads.is_empty();
                    let change = match places.get(i) {
                        None => Change::Gone,
                        Some(_) if many && boxed => Change::Quads(places[i..].to_vec(), false),
                        Some(_) if many => Change::Rects(places[i..].to_vec()),
                        Some(p) if boxed => Change::Quads(vec![*p], false),
                        Some(p) => Change::Rects(vec![*p]),
                    };
                    changes.push((notes[*n].at, change));
                }
            }
            Worn::Markup(n) => {
                // Le commentaire reste, même si ses mots sont partis.
                let others: Vec<Rect> = notes[*n].quads.iter().filter(|q| !laid.old.iter().any(|l| (q[1]..=q[3]).contains(&(l.y + l.size * 0.25)))).copied().collect();
                if !places.is_empty() {
                    changes.push((notes[*n].at, Change::Quads([places, others].concat(), true)));
                }
            }
        }
    }
    change(s, frame, changes)
}

/// Transformation du contenu qui met le rectangle `a` à la place de `b`.
fn stretch(frame: &Frame, a: &Rect, b: &Rect) -> Matrix {
    let [sx, sy] = [0, 1].map(|i| if a[i + 2] - a[i] < 0.01 { 1.0 } else { f64::from(b[i + 2] - b[i]) / f64::from(a[i + 2] - a[i]) });
    let view = [sx, 0.0, 0.0, sy, f64::from(b[0]) - sx * f64::from(a[0]), f64::from(b[1]) - sy * f64::from(a[1])];
    in_content(frame, &view)
}

/// Transformation de la page affichée, dite dans le repère du contenu.
fn in_content(frame: &Frame, view: &Matrix) -> Matrix {
    let f = frame.matrix();
    let back = content::invert(&f).unwrap_or(content::IDENTITY);
    mul(&mul(&back, view), &f)
}

enum Change {
    /// Rectangles : le premier pour l'annotation, les autres pour ses copies.
    Rects(Vec<Rect>),
    /// Zones ; l'apparence est-elle à refaire ?
    Quads(Vec<Rect>, bool),
    /// Descend de tant.
    Down(f32),
    Gone,
}

fn change(s: &mut Surgeon, frame: &Frame, changes: Vec<(usize, Change)>) -> Result<()> {
    if changes.is_empty() {
        return Ok(());
    }
    let (mut list, holder) = list(s);
    let (doc, page) = s.page_mut();
    let real = |v: &[f32]| Object::Array(v.iter().map(|x| Object::Real(*x)).collect());
    let flat = |r: &Rect| {
        let (l, b, rt, t) = frame.rect_to_content(r[0], r[1], r[2], r[3]);
        [l, b, rt, t]
    };
    let mut gone = HashSet::new();
    for (at, c) in changes {
        let Some(mut d) = surgery::dict_at(doc, list.get(at)) else { continue };
        let mut copies: Vec<Dictionary> = Vec::new();
        match c {
            Change::Gone => {
                gone.insert(at);
                continue;
            }
            Change::Rects(r) => {
                d.set("Rect", real(&flat(&r[0])));
                for r in &r[1..] {
                    let mut e = d.clone();
                    e.remove(b"NM");
                    e.remove(b"StructParent");
                    e.set("Rect", real(&flat(r)));
                    copies.push(e);
                }
            }
            Change::Quads(q, redraw) => {
                let mut points = Vec::new();
                for r in &q {
                    let p = frame.quad(r[0], r[1], r[2], r[3]);
                    points.extend([p.x1, p.y1, p.x2, p.y2, p.x3, p.y3, p.x4, p.y4]);
                }
                let all = q.iter().fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |a, r| [a[0].min(r[0]), a[1].min(r[1]), a[2].max(r[2]), a[3].max(r[3])]);
                d.set("QuadPoints", real(&points));
                d.set("Rect", real(&flat(&all)));
                if redraw {
                    d.remove(b"AP");
                    d.remove(crate::annotations::PDFIUM_GENERATED.as_bytes());
                }
            }
            Change::Down(by) => {
                let v = in_content(frame, &[1.0, 0.0, 0.0, 1.0, 0.0, -f64::from(by)]);
                let v = [v[4] as f32, v[5] as f32];
                let shift = |o: &Object| real(&numbers(o).iter().enumerate().map(|(i, x)| x + v[i % 2]).collect::<Vec<_>>());
                for key in [&b"Rect"[..], b"QuadPoints", b"Vertices", b"L", b"CL"] {
                    if let Some(o) = d.get(key).ok().and_then(|o| doc.dereference(o).ok()).map(|(_, o)| shift(o)) {
                        d.set(key, o);
                    }
                }
                if let Ok(Object::Array(strokes)) = d.get(b"InkList") {
                    let new = strokes.iter().map(shift).collect();
                    d.set("InkList", Object::Array(new));
                }
            }
        }
        match list[at] {
            Object::Reference(id) => {
                doc.objects.insert(id, Object::Dictionary(d));
            }
            _ => list[at] = Object::Dictionary(d),
        }
        for c in copies {
            let id = doc.add_object(Object::Dictionary(c));
            list.push(Object::Reference(id));
        }
    }
    let list: Vec<Object> = list.into_iter().enumerate().filter(|(i, _)| !gone.contains(i)).map(|(_, o)| o).collect();
    match holder {
        Some(r) => {
            doc.objects.insert(r, Object::Array(list));
        }
        None => doc.get_dictionary_mut(page)?.set("Annots", Object::Array(list)),
    }
    Ok(())
}

/* ---------------------------------------------------------------- ce qui suit */

/// Le paragraphe, avant et après.
pub(crate) struct Grown {
    /// Colonne, bas et haut d'origine.
    pub rect: Rect,
    /// Dernière ligne de base d'origine, et de combien la nouvelle est plus bas.
    pub last: f32,
    pub by: f32,
    pub leading: f32,
    pub size: f32,
    /// Dessins du paragraphe.
    pub own: HashSet<usize>,
}

/// Ce qui descend, et de combien.
pub(crate) struct Push {
    ops: Vec<(usize, f32)>,
    notes: Vec<(usize, f32)>,
    rects: HashMap<usize, Rect>,
}

impl Push {
    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }
}

/// Cherche comment faire de la place sous le paragraphe. None : pas possible sans rien recouvrir.
pub(crate) fn plan(items: &[Item], notes: &[Note], worn: &[Wear], page: (f32, f32), g: &Grown) -> Option<Push> {
    // D'abord en gardant l'air entre les paragraphes, sinon en le prenant.
    [1.2, 0.5].iter().find_map(|air| plan_with(items, notes, worn, page, g, g.leading * air))
}

fn plan_with(items: &[Item], notes: &[Note], worn: &[Wear], (width, height): (f32, f32), g: &Grown, air: f32) -> Option<Push> {
    struct Below {
        rect: Rect,
        blank: bool,
        op: Option<usize>,
        note: Option<usize>,
    }
    let limit = g.last + g.size * 0.15;
    let others: Vec<&Item> = items.iter().filter(|i| !g.own.contains(&i.op)).collect();
    // Largeur concernée : jusqu'aux colonnes voisines, s'il y en a à côté du paragraphe.
    let (mut lo, mut hi) = (0f32, width);
    for i in others.iter().filter(|i| i.kind == TEXT_OBJECT && !i.blank && i.rect[1] < g.rect[3] && i.rect[3] > g.rect[1]) {
        if i.rect[0] >= g.rect[2] - g.size * 0.5 {
            hi = hi.min(i.rect[0] - 0.5);
        } else if i.rect[2] <= g.rect[0] + g.size * 0.5 {
            lo = lo.max(i.rect[2] + 0.5);
        }
    }
    let worn = noted(worn);
    let mut below: Vec<Below> = others.iter().filter(|i| i.rect[3] < limit).map(|i| Below { rect: i.rect, blank: i.blank, op: Some(i.op), note: None }).collect();
    below.extend(notes.iter().enumerate().filter(|(n, a)| a.rect[3] < limit && !worn.contains(n)).map(|(n, a)| Below { rect: a.rect, blank: false, op: None, note: Some(n) }));
    below.sort_by(|a, b| b.rect[3].total_cmp(&a.rect[3]));

    // De haut en bas : ce qui dépasse de la colonne (un tableau, une image) emmène ce qui est sous lui.
    let mut out = Push { ops: Vec::new(), notes: Vec::new(), rects: HashMap::new() };
    let (mut by, mut floor) = (g.by, g.rect[1]);
    for o in &below {
        let [l, b, r, t] = o.rect;
        if l > hi || r < lo {
            continue;
        }
        if !o.blank {
            (lo, hi) = (lo.min(l), hi.max(r));
            let gap = floor - t;
            // Pied de page : il reste où il est.
            if t < height * 0.085 && gap > air.min(g.leading) * 0.8 {
                if by > 0.0 && gap - by < air.min(g.leading) * 0.5 {
                    return None;
                }
                break;
            }
            if gap > air {
                by = (by - (gap - air)).max(0.0);
            }
            if by <= 0.01 {
                break;
            }
            if b - by < b.min(height * 0.05) {
                return None;
            }
            floor = floor.min(b);
        }
        if let Some(op) = o.op {
            out.ops.push((op, by));
            out.rects.insert(op, o.rect);
        }
        if let Some(n) = o.note {
            out.notes.push((n, by));
        }
    }

    // Rien ne doit en recouvrir un autre, ni sortir de son cadre.
    let moved: HashMap<usize, f32> = out.ops.iter().copied().collect();
    let still: Vec<&&Item> = others.iter().filter(|i| !i.blank && !moved.contains_key(&i.op)).collect();
    if still.len() * (moved.len() + 1) > 20_000_000 {
        return None;
    }
    let ink = |i: &&&Item| !i.blank;
    let grown = (g.rect, [g.rect[0], g.rect[1] - g.by, g.rect[2], g.rect[3]]);
    let shifts = others.iter().filter(ink).filter_map(|i| moved.get(&i.op).map(|by| (i.rect, [i.rect[0], i.rect[1] - by, i.rect[2], i.rect[3] - by])));
    for (was, now) in shifts.chain([grown]) {
        for s in &still {
            let bad = if within(&was, &s.rect, 1.0) { !within(&now, &s.rect, 1.0) } else { overlaps(&now, &s.rect, 1.0) && !overlaps(&was, &s.rect, 1.0) };
            if bad {
                return None;
            }
        }
    }
    Some(out)
}

/// Fait descendre ce que dit `push`. Faux : la page ne s'y prête pas, rien n'a été changé.
pub(crate) fn push(s: &mut Surgeon, pdfium: &Pdfium, frame: &Frame, notes: &[Note], push: &Push) -> Result<bool> {
    let by: HashMap<usize, f32> = push.ops.iter().copied().collect();
    let down = |p: f32| in_content(frame, &[1.0, 0.0, 0.0, 1.0, 0.0, -f64::from(p)]);
    let (scan, bytes) = s.page_scan();
    // Déplacement `m` du contenu, écrit là où la matrice est `ctm`.
    let local = |ctm: &Matrix, m: &Matrix| content::invert(ctm).map(|i| content::cm(&mul(&mul(ctm, m), &i)));
    let back = |m: &Matrix| [1.0, 0.0, 0.0, 1.0, -m[4], -m[5]];
    let mut edits: Vec<(usize, usize, Vec<u8>)> = Vec::new();

    // Niveaux q … Q dont tout descend ensemble : leur découpe descend avec eux.
    let end = |l: &content::Level| l.end.unwrap_or(bytes.len());
    let mut whole: Vec<usize> = Vec::new();
    for (i, l) in scan.levels.iter().enumerate().skip(1) {
        if whole.iter().any(|w| l.start >= scan.levels[*w].start && end(l) <= end(&scan.levels[*w])) || scan.blocks.iter().any(|b| b.0 < l.start && l.start < b.1) {
            continue;
        }
        let mut inside = scan.ops.iter().enumerate().filter(|(_, o)| o.start >= l.start && o.end <= end(l)).map(|(k, _)| by.get(&k).copied());
        let Some(Some(first)) = inside.next() else { continue };
        if inside.all(|p| p.is_some_and(|p| (p - first).abs() < 1e-3)) {
            let Some(cm) = local(&l.ctm, &down(first)) else { return Ok(false) };
            edits.push((l.start + 1, l.start + 1, format!(" {cm} ").into_bytes()));
            whole.push(i);
        }
    }

    // Découpes en vigueur : elles doivent laisser voir ce qui descend.
    let clear = |k: usize, level: usize, at: usize| {
        let (Some(r), Some(p)) = (push.rects.get(&k), by.get(&k)) else { return false };
        scan.chain(level).iter().flat_map(|l| &scan.levels[*l].clips).filter(|c| c.0 < at).all(|(_, c)| {
            let (l, b, r2, t) = frame.rect_to_view(c[0] as f32, c[1] as f32, c[2] as f32, c[3] as f32);
            let seen = [r[0].max(l), r[1].max(b), r[2].min(r2), r[3].min(t)];
            seen[1] >= seen[3] || seen[1] - p >= b - 1.0
        })
    };
    let mut blocks: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for &(k, p) in &push.ops {
        let op = &scan.ops[k];
        if let Some(w) = whole.iter().find(|w| op.start >= scan.levels[**w].start && op.end <= end(&scan.levels[**w])) {
            let l = &scan.levels[*w];
            if !clear(k, l.parent.unwrap_or(0), l.start) {
                return Ok(false);
            }
            continue;
        }
        if !clear(k, op.level, op.start) {
            return Ok(false);
        }
        let from = match &op.kind {
            Kind::Text(_) => {
                blocks.entry(op.block.map_or(usize::MAX, |b| b.0)).or_default().push(k);
                continue;
            }
            Kind::Shading | Kind::Path { clip: true, .. } => return Ok(false),
            Kind::Path { from, .. } => from.unwrap_or(op.start),
            Kind::Object(_) => op.start,
        };
        let m = down(p);
        let (Some(a), Some(z)) = (local(&op.ctm, &m), local(&op.ctm, &back(&m))) else { return Ok(false) };
        edits.push((from, from, format!(" {a} ").into_bytes()));
        edits.push((op.end, op.end, format!(" {z} ").into_bytes()));
    }

    // Blocs de texte : entiers si tout y descend, sinon morceau par morceau.
    let mut single: Vec<usize> = Vec::new();
    for (from, ks) in blocks {
        let Some(&(_, to)) = scan.blocks.iter().find(|b| b.0 == from) else { return Ok(false) };
        let all = scan.ops.iter().filter(|o| o.block.is_some_and(|b| b.0 == from)).count();
        if all == ks.len() && ks.iter().all(|k| (by[k] - by[&ks[0]]).abs() < 1e-3) {
            let ctm = scan.ops[ks[0]].block.map_or(content::IDENTITY, |b| b.1);
            let m = down(by[&ks[0]]);
            let (Some(a), Some(z)) = (local(&ctm, &m), local(&ctm, &back(&m))) else { return Ok(false) };
            edits.push((from, from, format!(" {a} ").into_bytes()));
            edits.push((to, to, format!(" {z} ").into_bytes()));
        } else {
            single.extend(ks);
        }
    }
    if !single.is_empty() {
        let (gauges, _) = s.gauge(pdfium, &single, &[])?;
        for k in single {
            let g = gauges.get(&k).context("position du texte inconnue")?;
            let (x, y) = frame.to_view(g.before.0 as f32, g.before.1 as f32);
            let items = content::shown(s.source(k)?);
            let piece = Placed { at: (f64::from(x), f64::from(y - by[&k])), raw: true, text: show(&items) };
            let Some(with) = placed(g, s.op(k)?, frame, &[piece]) else { return Ok(false) };
            s.replace_plain(k, with)?;
        }
    }
    s.graft(edits);

    let changes = push.notes.iter().map(|(n, p)| (notes[*n].at, Change::Down(*p))).collect();
    change(s, frame, changes)?;
    Ok(true)
}

/* ---------------------------------------------------------------- écriture du texte */

pub(crate) fn show(items: &[Shown]) -> String {
    let mut s = String::from("[");
    for i in items {
        match i {
            Shown::Codes(c) => {
                s.push('<');
                c.iter().for_each(|b| s.push_str(&format!("{b:02X}")));
                s.push('>');
            }
            Shown::Back(v) => s += &format!(" {} ", content::num(*v)),
        }
    }
    s + "] TJ"
}

/// Morceau de texte à écrire à une place donnée (départ de la plume, page affichée).
pub(crate) struct Placed {
    pub at: (f64, f64),
    /// Morceau d'origine, tel quel (espace ajouté entre les mots compris).
    pub raw: bool,
    /// Opérateurs qui le dessinent.
    pub text: String,
}

/// Ce qui remplace un opérateur de texte pour que `list` soit dessiné à sa place ; ce qui suit
/// l'opérateur ne bouge pas. None : texte écrasé par sa matrice.
pub(crate) fn placed(g: &surgery::Gauge, op: &content::Op, frame: &Frame, list: &[Placed]) -> Option<Vec<u8>> {
    let num = content::num;
    let det = g.x.0 * g.y.1 - g.x.1 * g.y.0;
    if det.abs() < 1e-12 {
        return None;
    }
    let tw = op.text.word_space;
    let mut with = format!(" {}", surgery::lead(op));
    let (mut cx, mut cy, mut plain) = (0.0, 0.0, false);
    for piece in list {
        let (px, py) = frame.to_content(piece.at.0 as f32, piece.at.1 as f32);
        let v = (f64::from(px) - g.origin.0, f64::from(py) - g.origin.1);
        let (tx, ty) = ((v.0 * g.y.1 - v.1 * g.y.0) / det, (v.1 * g.x.0 - v.0 * g.x.1) / det);
        // L'espace ajouté entre les mots servait à étirer l'ancienne ligne.
        if tw != 0.0 && plain == piece.raw {
            plain = !piece.raw;
            with += &format!("{} Tw ", num(if plain { 0.0 } else { tw }));
        }
        with += &format!("{} {} Td {} ", num(tx - cx), num(ty - cy), piece.text);
        (cx, cy) = (tx, ty);
    }
    if plain {
        with += &format!("{} Tw ", num(tw));
    }
    // Retour où l'opérateur d'origine laissait la plume : ce qui le suit ne bouge pas.
    if !list.is_empty() {
        with += &format!("{} {} Td ", num(-cx), num(-cy));
    }
    let from = if list.is_empty() { g.before } else { g.origin };
    let d = (g.after.0 - from.0, g.after.1 - from.1);
    let n = -1000.0 * (d.0 * g.em.0 + d.1 * g.em.1) / (g.em.0 * g.em.0 + g.em.1 * g.em.1);
    if n.abs() > 1e-3 {
        with += &format!("[{}] TJ ", num(n));
    }
    Some(with.into_bytes())
}
