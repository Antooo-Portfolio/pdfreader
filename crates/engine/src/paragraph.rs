//! Phase 2, « Modifier le texte » : un paragraphe entier, remis en page dans sa colonne.
//!
//! Un PDF ne connaît pas les paragraphes, seulement des morceaux de texte posés à une place. Ils sont
//! retrouvés d'après l'écart entre les lignes, les marges et la place laissée au bout de chaque ligne :
//! une ligne où le premier mot de la suivante aurait tenu finit un paragraphe.
//!
//! À la modification, chaque lettre gardée reste celle du fichier (même code, même crénage) et chaque
//! lettre nouvelle prend le style de ses voisines : un mot gras le reste. Le nouveau texte est écrit à
//! la place de l'ancien, dans le même opérateur, donc dans la même couleur, la même police et le même
//! contenu balisé. Les lignes que la modification n'atteint pas gardent leurs octets ; si leur nombre
//! change au-dessus d'elles, elles sont seulement décalées. Les soulignements, les liens et ce qui vient
//! après suivent (voir `follow`).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use anyhow::{Context, Result, bail};
use pdfium_render::prelude::*;
use serde::{Deserialize, Serialize};

use crate::content::{self, Shown, num};
use crate::embed::{self, Spare};
use crate::follow::{self, Placed, show};
use crate::pagetext::TextStyle;
use crate::surgery::{self, Surgeon};
use crate::textedit::{Obj, TextLine, all_objects, all_objects_in, font_name, font_style, has_glyph, lines, regenerate};

const PATH_OBJECT: i32 = 2;
const IMAGE_OBJECT: i32 = 3;
/// Au-delà, les traits de la page ne sont pas examinés (plans).
const MANY_OBJECTS: i32 = 20_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Align {
    Left,
    Right,
    Center,
    Justify,
}

/// Mise en page d'un paragraphe (points de la page affichée).
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Layout {
    pub align: Align,
    /// Bord gauche et largeur de la colonne.
    pub left: f32,
    pub width: f32,
    /// Retrait de la première ligne (négatif : les suivantes sont en retrait).
    pub indent: f32,
    /// Écart entre deux lignes de base.
    pub leading: f32,
    /// Première ligne de base, depuis le haut.
    pub baseline: f32,
    pub lines: usize,
}

/// Espace où une ligne peut être coupée (une espace insécable ne l'est pas).
pub(crate) fn space(c: char) -> bool {
    c.is_whitespace() && !matches!(c, '\u{a0}' | '\u{202f}' | '\u{2007}')
}

fn blank(o: &Obj) -> bool {
    o.text.trim().is_empty()
}

pub(crate) fn right_to_left(c: char) -> bool {
    matches!(c as u32, 0x590..=0x8FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF)
}

pub(crate) fn ideograph(c: char) -> bool {
    matches!(c as u32, 0x2E80..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF | 0x20000..=0x3FFFF)
}

/* ---------------------------------------------------------------- lignes */

#[derive(Clone)]
pub(crate) struct Row {
    /// Objets de la ligne, dans l'ordre de la page (espaces seuls compris).
    pub parts: Vec<usize>,
    /// Départ du texte, et cadre des lettres.
    pub l: f32,
    pub r: f32,
    pub b: f32,
    pub t: f32,
    pub y: f32,
    pub size: f32,
    /// Objet le plus grand : il donne la ligne de base.
    main: usize,
}

impl Row {
    pub(crate) fn width(&self) -> f32 {
        self.r - self.l
    }
    fn center(&self) -> f32 {
        (self.l + self.r) / 2.0
    }
}

/// Début de ligne d'une liste : puce, ou numéro.
pub(crate) fn bullet(s: &str) -> bool {
    let s = s.trim();
    let mut it = s.chars();
    match (it.next(), it.next()) {
        (Some(c), None) => matches!(c, '•' | '▪' | '■' | '◦' | '‣' | '●' | '○' | '·' | '–' | '—' | '-' | '*' | '➢' | '✓' | '\u{F000}'..='\u{F0FF}'),
        (Some(_), Some(_)) => s.len() <= 5 && s.ends_with(['.', ')', '°']) && s.trim_start_matches('(').trim_end_matches(['.', ')', '°']).chars().all(|c| c.is_ascii_alphanumeric()) && (s.chars().any(|c| c.is_ascii_digit()) || s.chars().filter(|c| c.is_alphabetic()).count() == 1),
        _ => false,
    }
}

/// Premier mot d'une ligne (il peut être fait de plusieurs objets), et l'objet où il commence.
fn first_word(objs: &[Obj], row: &Row) -> (String, usize) {
    let (mut out, mut from) = (String::new(), row.main);
    let mut prev: Option<&Obj> = None;
    for &p in &row.parts {
        let o = &objs[p];
        if !out.is_empty() && (o.text.starts_with(space) || prev.is_some_and(|q| o.l - q.r > q.size.min(o.size) * 0.2)) {
            break;
        }
        let word = o.text.split(space).find(|w| !w.is_empty()).unwrap_or("");
        if out.is_empty() {
            from = p;
        }
        out.push_str(word);
        if !word.is_empty() && !o.text.trim_start().eq(word) {
            break;
        }
        prev = Some(o);
    }
    (out, from)
}

pub(crate) fn rows(objs: &[Obj], frames: &[[f32; 4]]) -> Vec<Row> {
    let mut out: Vec<Row> = Vec::new();
    for (i, o) in objs.iter().enumerate() {
        if blank(o) {
            // Une espace seule suit la ligne en cours ; elle n'en commence pas.
            if let Some(row) = out.last_mut().filter(|r| o.horizontal && objs[r.main].horizontal && (o.y - r.y).abs() <= r.size * 0.5) {
                row.parts.push(i);
            }
            continue;
        }
        if let Some(row) = out.last_mut() {
            let main = &objs[row.main];
            let gap = o.l - row.r;
            let (small, big) = (o.size.min(row.size), o.size.max(row.size));
            let level = (o.y - row.y).abs() <= small * 0.12 || (small < big * 0.86 && (o.y - row.y).abs() <= big * 0.5);
            let far = if bullet(&row.parts.iter().map(|p| objs[*p].text.as_str()).collect::<String>()) { small * 0.4 } else if small < big * 0.7 { small * 0.9 } else { big * 1.2 };
            // Un trait entre les deux : deux cases d'un tableau.
            let cell = || gap > big * 0.05 && frames.iter().any(|f| f[1] < o.y + big * 0.3 && f[3] > o.y && [f[0], f[2]].iter().any(|x| *x > row.r && *x < o.l));
            if o.horizontal && main.horizontal && level && gap >= -big * 0.5 && gap <= far && !cell() {
                row.parts.push(i);
                (row.r, row.b, row.t) = (row.r.max(o.r), row.b.min(o.b), row.t.max(o.t));
                if o.size > row.size * 1.02 {
                    (row.main, row.y, row.size) = (i, o.y, o.size);
                }
                continue;
            }
        }
        let l = if o.text.starts_with(space) || !o.horizontal { o.l } else { o.x };
        out.push(Row { parts: vec![i], l, r: o.r, b: o.b, t: o.t, y: o.y, size: o.size, main: i });
    }
    out
}

/* ---------------------------------------------------------------- texte */

/// Lettre d'un paragraphe : son objet et sa place dans le texte de cet objet (None : espace que le
/// fichier n'écrit pas).
#[derive(Clone, Copy)]
pub(crate) struct Letter {
    pub c: char,
    pub part: usize,
    pub at: Option<usize>,
    pub row: usize,
}

/// Le tiret au bout d'une ligne coupe-t-il un mot (il disparaît si le mot est réuni) ?
fn hyphenated(before: &str, after: &str) -> bool {
    // Mots français toujours écrits avec un trait d'union.
    const TAILS: [&str; 26] = [
        "être", "ci", "là", "il", "ils", "elle", "elles", "on", "vous", "nous", "je", "tu", "moi", "toi", "lui", "leur", "en", "y", "même", "mêmes", "delà", "dessus", "dessous", "dire", "midi", "ce",
    ];
    let word: String = after.chars().take_while(|c| c.is_alphabetic()).collect();
    before.chars().last().is_some_and(char::is_alphabetic) && !before.contains('-') && word.chars().next().is_some_and(char::is_lowercase) && !TAILS.contains(&word.as_str()) && !after[word.len()..].starts_with('-')
}

/// Mot composé (« year-end ») ou adresse, coupé à son trait d'union : le trait reste. Ses deux moitiés
/// sont alors des mots du texte.
fn compound(objs: &[Obj], before: &str, after: &str) -> bool {
    if before.contains(['/', ':', '.', '%', '_']) {
        return true;
    }
    let edge = |c: char| !c.is_alphanumeric();
    let halves = [before.rsplit(edge).next().unwrap_or(""), after.split(edge).next().unwrap_or("")];
    // Chaque moitié est déjà là, au bout ou au début d'une ligne : il en faut une autre.
    let twice = |w: &str| objs.iter().flat_map(|o| o.text.split(edge)).filter(|x| x.to_lowercase() == w.to_lowercase()).count() > 1;
    twice(halves[0]) && twice(halves[1])
}

pub(crate) fn letters(objs: &[Obj], rows: &[Row]) -> Vec<Letter> {
    let mut out: Vec<Letter> = Vec::new();
    for (ri, row) in rows.iter().enumerate() {
        if let Some(last) = out.last().copied().filter(|l| !space(l.c)) {
            let before: String = out.iter().rev().skip(1).map(|l| l.c).take_while(|c| !space(*c)).collect::<Vec<_>>().into_iter().rev().collect();
            let after = first_word(objs, row).0;
            if matches!(last.c, '-' | '\u{ad}') && !before.is_empty() && after.starts_with(char::is_alphabetic) {
                if hyphenated(&before, &after) && !compound(objs, &before, &after) || last.c == '\u{ad}' {
                    out.pop();
                }
            } else {
                out.push(Letter { c: ' ', part: last.part, at: None, row: ri - 1 });
            }
        }
        let mut prev: Option<&Obj> = None;
        // Un objet vide entre deux mots : l'espace y était écrite à part, une étroite suffit.
        let mut hollow = false;
        for &p in &row.parts {
            let o = &objs[p];
            if let (Some(q), false) = (prev, blank(o))
                && o.l - q.r > q.size.min(o.size) * if hollow { 0.08 } else { 0.2 }
                && let Some(last) = out.last().copied().filter(|l| !space(l.c) && !o.text.starts_with(space))
            {
                out.push(Letter { c: ' ', part: last.part, at: None, row: ri });
            }
            for (at, c) in o.text.chars().enumerate() {
                if space(c) || c.is_control() && c != '\u{2}' {
                    if !c.is_control() && out.last().is_some_and(|l| !space(l.c)) {
                        out.push(Letter { c: ' ', part: p, at: Some(at), row: ri });
                    }
                    continue;
                }
                // PDFium rend par ce code le tiret d'un mot coupé en fin de ligne.
                out.push(Letter { c: if c == '\u{2}' { '-' } else { c }, part: p, at: Some(at), row: ri });
            }
            hollow = blank(o);
            if !hollow {
                prev = Some(o);
            }
        }
    }
    while out.last().is_some_and(|l| space(l.c)) {
        out.pop();
    }
    out
}

fn text_of(l: &[Letter]) -> String {
    l.iter().map(|l| l.c).collect()
}

/* ---------------------------------------------------------------- paragraphes */

#[derive(Clone)]
pub(crate) struct Block {
    pub rows: Vec<Row>,
    pub align: Align,
    pub left: f32,
    pub right: f32,
    pub indent: f32,
    pub leading: f32,
}

pub(crate) struct Scene {
    pub width: f32,
    /// Traits, cadres et images de la page (gauche, bas, droite, haut).
    pub frames: Vec<[f32; 4]>,
}

impl Scene {
    fn of(page: &PdfPage, frame: &crate::Frame) -> Scene {
        let b = raw_bindings();
        let h = page.raw_handle();
        let count = unsafe { b.FPDFPage_CountObjects(h) };
        let mut frames = Vec::new();
        for i in (0..count).filter(|_| count <= MANY_OBJECTS) {
            let o = unsafe { b.FPDFPage_GetObject(h, i) };
            if o.is_null() || !matches!(unsafe { b.FPDFPageObj_GetType(o) }, PATH_OBJECT | IMAGE_OBJECT) {
                continue;
            }
            let (mut l, mut bt, mut r, mut t) = (0f32, 0f32, 0f32, 0f32);
            unsafe { b.FPDFPageObj_GetBounds(o, &mut l, &mut bt, &mut r, &mut t) };
            let (l, bt, r, t) = frame.rect_to_view(l, bt, r, t);
            frames.push([l, bt, r, t]);
        }
        Scene { width: frame.width(), frames }
    }
}

fn close(a: f32, b: f32, size: f32) -> bool {
    (a - b).abs() <= size * 0.12 + 0.4
}

/// Styles d'une ligne : police et couleur de chacun de ses morceaux. Une police jointe deux fois au
/// document (PowerPoint range à part les apostrophes et les tirets) en est une seule.
fn styles(objs: &[Obj], row: &Row, names: &mut HashMap<usize, String>) -> HashSet<(String, [u32; 4])> {
    let mut name = |o: &Obj| names.entry(o.font as usize).or_insert_with(|| font_name(raw_bindings(), o.font)).clone();
    row.parts.iter().filter(|p| !blank(&objs[**p])).map(|p| (name(&objs[*p]), fill(&objs[*p]))).collect()
}

pub(crate) fn fill(o: &Obj) -> [u32; 4] {
    let [mut r, mut g, mut b, mut a] = [0u32, 0, 0, 255];
    unsafe { raw_bindings().FPDFPageObj_GetFillColor(o.handle, &mut r, &mut g, &mut b, &mut a) };
    [r, g, b, a]
}

/// Largeur d'un mot dans la police d'un objet ; à défaut, approchée.
fn word_width(o: &Obj, word: &str) -> f32 {
    let glyph = |c: char| {
        let mut w = 0f32;
        (unsafe { raw_bindings().FPDFFont_GetGlyphWidth(o.font, c as u32, o.size, &mut w) } != 0 && w > 0.0).then_some(w)
    };
    word.chars().map(|c| glyph(c).unwrap_or(o.size * 0.5)).sum()
}

pub(crate) fn blocks(objs: &[Obj], scene: &Scene) -> Vec<Block> {
    let all = rows(objs, &scene.frames);
    let mut names = HashMap::new();
    let keys: Vec<_> = all.iter().map(|r| styles(objs, r, &mut names)).collect();
    let reversed: Vec<bool> = all.iter().map(|r| r.parts.iter().any(|p| objs[*p].text.contains(right_to_left))).collect();
    let starts: Vec<(String, usize)> = all.iter().map(|r| first_word(objs, r)).collect();
    let words: Vec<f32> = starts.iter().map(|(w, o)| word_width(&objs[*o], w)).collect();
    // Note de bas de page : la ligne commence par son numéro, en exposant.
    let notes: Vec<bool> = starts.iter().zip(&all).map(|((w, o), r)| objs[*o].size < r.size * 0.8 && w.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '*' | '†'))).collect();
    let starts: Vec<&str> = starts.iter().map(|(w, _)| w.as_str()).collect();
    let text = |r: &Row| r.parts.iter().map(|q| objs[*q].text.as_str()).collect::<String>();
    // Table des matières, comptes : une entrée par ligne, avec des points de conduite.
    let leaders: Vec<bool> = all.iter().map(|r| ["....", ". . .", "……", "___"].iter().any(|d| text(r).contains(d))).collect();
    // Bord droit du texte pour une marge gauche donnée.
    let edge = |l: f32, size: f32| all.iter().filter(|r| close(r.l, l, size)).map(|r| r.r).fold(f32::MIN, f32::max);
    let step = |a: &Row, b: &Row| a.y - b.y;
    let near = |a: &Row, b: &Row| (a.size - b.size).abs() <= a.size * 0.05 && step(a, b) >= a.size * 0.85 && step(a, b) <= a.size * 2.6 && a.l < b.r && b.l < a.r;
    // Écart le plus serré entre deux lignes de cette taille : au-delà, c'est l'espace entre paragraphes.
    let tight = |size: f32| all.windows(2).filter(|w| near(&w[0], &w[1]) && (w[0].size - size).abs() <= size * 0.05).map(|w| step(&w[0], &w[1])).fold(f32::MAX, f32::min);

    // Lignes qui se suivent avec le même pas, le même style et une marge commune.
    let mut runs: Vec<Vec<usize>> = Vec::new();
    for i in 0..all.len() {
        let n = &all[i];
        let joined = runs.last().is_some_and(|run| {
            let last = *run.last().unwrap();
            let p = &all[last];
            if !objs[n.main].horizontal || !objs[p.main].horizontal || reversed[i] || reversed[last] || !near(p, n) || keys[last].is_disjoint(&keys[i]) || bullet(starts[i]) || notes[i] || leaders[i] || leaders[last] {
                return false;
            }
            let (d, size) = (step(p, n), n.size);
            if run.len() > 1 {
                if (d - step(&all[run[0]], &all[run[1]])).abs() > size * 0.12 {
                    return false;
                }
            } else {
                let next_alike = all.get(i + 1).is_some_and(|m| near(n, m) && (step(n, m) - d).abs() <= size * 0.12);
                if d > tight(size) * 1.25 && !next_alike {
                    return false;
                }
            }
            let first = &all[run[0]];
            let left = match run.get(1) {
                Some(second) => close(all[*second].l, n.l, size),
                None => close(p.l, n.l, size) || (p.l > n.l && p.l - n.l < size * 5.0) || (bullet(starts[last]) && n.l - p.l < size * 5.0 && n.l > p.l),
            };
            let center = run.iter().all(|r| close(all[*r].center(), n.center(), size));
            let right = run.iter().all(|r| close(all[*r].r, n.r, size));
            // Trois lignes centrées dont deux ont par hasard la même marge restent centrées.
            left && (run.len() < 3 || close(all[run[1]].l, all[run[2]].l, size)) && !(center && run.len() > 1 && !close(first.l, all[run[1]].l, size)) || center || right
        });
        if joined { runs.last_mut().unwrap().push(i) } else { runs.push(vec![i]) }
    }

    // Lignes finies avant le bord : fins de paragraphe.
    let mut paras: Vec<Vec<usize>> = Vec::new();
    for run in runs {
        let widest = run.iter().map(|i| all[*i].width()).fold(0.0, f32::max);
        let right = run.iter().map(|i| all[*i].r).fold(f32::MIN, f32::max);
        let body = run.get(1).or(run.first()).map_or(0.0, |i| all[*i].l);
        let ragged = run.iter().skip(1).any(|i| !close(all[*i].l, body, all[*i].size));
        let mut cur: Vec<usize> = Vec::new();
        for &i in &run {
            if let Some(&last) = cur.last() {
                let (p, n) = (&all[last], &all[i]);
                let text = text(p);
                let tail = text.trim_end();
                let need = p.size * 0.25 + words[i];
                let tol = p.size * 0.05;
                let full = if ragged { p.width() + need > widest - tol } else { p.r + need > right - tol };
                let page = ragged || p.r + need > edge(n.l, n.size) - tol;
                let goes_on = starts[i].trim_start_matches(|c: char| !c.is_alphanumeric()).starts_with(char::is_lowercase) || tail.ends_with([',', '-', '\u{2}', '\u{ad}']) && tail.contains(char::is_alphanumeric);
                let indented = !ragged && cur.len() > 1 && n.l > body + n.size * 0.5;
                let ends = tail.ends_with(['.', ':', ';', '!', '?']);
                let long = p.width() >= p.size * 18.0 || (run.len() >= 4 && !ends);
                // Bord irrégulier : une ligne presque pleine au milieu d'une phrase continue aussi.
                let open = !ends && p.width() >= widest * 0.75 && p.width() >= p.size * if goes_on { 12.0 } else { 20.0 };
                if indented || !(full && (goes_on || page && long) || open) {
                    paras.push(std::mem::take(&mut cur));
                }
            }
            cur.push(i);
        }
        paras.push(cur);
    }

    let mut out: Vec<Block> = paras.into_iter().map(|p| shape(p.into_iter().map(|i| all[i].clone()).collect(), &all, scene, &edge)).collect();
    // Deux lignes ne suffisent pas à voir une justification : les autres paragraphes de la colonne le disent.
    let font = |b: &Block| (objs[b.rows[0].main].font, (b.rows[0].size * 10.0) as i32);
    let justified: Vec<_> = out.iter().filter(|b| b.align == Align::Justify).map(|b| (b.left, b.right, font(b))).collect();
    for b in out.iter_mut().filter(|b| b.align == Align::Left && b.rows.len() <= 2) {
        let column = justified.iter().find(|(l, r, f)| *f == font(b) && close(*l, b.left, b.rows[0].size) && b.rows[..b.rows.len() - 1].iter().all(|row| close(row.r, *r, row.size)));
        if let Some((_, r, _)) = column {
            (b.align, b.right) = (Align::Justify, *r);
        }
    }
    out
}

/// Alignement et colonne d'un paragraphe.
fn shape(rows: Vec<Row>, all: &[Row], scene: &Scene, edge: &dyn Fn(f32, f32) -> f32) -> Block {
    let n = rows.len();
    let first = &rows[0];
    let size = first.size;
    let leading = if n > 1 { (first.y - rows[n - 1].y) / (n - 1) as f32 } else { size * 1.2 };
    let max_r = |rows: &[Row]| rows.iter().map(|r| r.r).fold(f32::MIN, f32::max);
    let min_l = |rows: &[Row]| rows.iter().map(|r| r.l).fold(f32::MAX, f32::min);
    if n > 1 {
        let same = |v: &dyn Fn(&Row) -> f32, rows: &[Row]| rows.iter().all(|r| close(v(r), v(&rows[0]), size));
        if same(&|r| r.l, &rows[1..]) && (n > 2 || close(rows[0].l, rows[1].l, size) || !(same(&Row::center, &rows) || same(&|r| r.r, &rows))) {
            let (left, indent) = (rows[1].l, first.l - rows[1].l);
            let indent = if close(indent, 0.0, size) && indent.abs() < 0.5 { 0.0 } else { indent };
            let right = max_r(&rows);
            if n > 2 && same(&|r| r.r, &rows[..n - 1]) {
                return Block { align: Align::Justify, left, right: max_r(&rows[..n - 1]).max(rows[n - 1].r), indent, leading, rows };
            }
            // Bord irrégulier : la vraie colonne est au moins aussi large que la plus longue ligne ;
            // celle de la page convient tant qu'aucune ligne n'aurait pu y prendre un mot de plus.
            let page = edge(left, size);
            let right = if page > right && page - right < size * 3.0 { page } else { right };
            return Block { align: Align::Left, left, right, indent, leading, rows };
        }
        let align = if same(&Row::center, &rows) { Align::Center } else { Align::Right };
        return Block { align, left: min_l(&rows), right: max_r(&rows), indent: 0.0, leading, rows };
    }
    // Une seule ligne : sa colonne se devine d'après la page.
    let (l0, r0) = (min_l(all), max_r(all));
    let alone = all.iter().filter(|r| close(r.l, first.l, size)).count() < 2;
    let inside = first.l > l0 + size;
    let center = first.center();
    let mut align = Align::Left;
    if alone && inside {
        if (center - scene.width / 2.0).abs() < 2.0 || (center - (l0 + r0) / 2.0).abs() < 2.0 {
            align = Align::Center;
        } else if (first.r - r0).abs() < 1.0 && (first.l > scene.width / 2.0 || all.iter().filter(|r| (r.r - r0).abs() < 1.0).count() > 1) {
            align = Align::Right;
        }
    }
    let column = edge(first.l, size);
    let margin = l0.clamp(0.0, scene.width / 4.0);
    let mut right = if align == Align::Left && column > first.r + 1.0 { column } else { r0.max(scene.width - margin) };
    let mut left = if align == Align::Left { first.l } else { l0.min(margin) };
    // Ce qui est à côté sur la même ligne, et les traits d'un tableau.
    let beside = |b: f32, t: f32| b < first.t - size * 0.1 && t > first.b + size * 0.1;
    for r in all.iter().filter(|r| beside(r.b, r.t)) {
        if r.l >= first.r - 0.5 {
            right = right.min(r.l - size * 0.5);
        } else if r.r <= first.l + 0.5 {
            left = left.max((r.r + size * 0.5).min(first.l));
        }
    }
    for [l, b, r, t] in scene.frames.iter().copied().filter(|f| beside(f[1], f[3])) {
        if r - l < 3.0 {
            if l >= first.r - 0.5 {
                right = right.min(l - 2.0);
            } else if r <= first.l + 0.5 {
                left = left.max((r + 2.0).min(first.l));
            }
        } else if l <= first.l + 0.5 && r >= first.r - 0.5 && b <= first.b + 1.0 && t >= first.t - 1.0 && r - l < scene.width * 0.95 {
            right = right.min(r - (first.l - l).clamp(1.0, size));
            left = left.max((l + 1.0).min(first.l));
        }
    }
    right = right.max(first.r);
    if align == Align::Center {
        let half = (right - center).min(center - left).max(first.width() / 2.0);
        (left, right) = (center - half, center + half);
    }
    if align == Align::Right {
        right = first.r;
    }
    Block { align, left: if align == Align::Left { first.l } else { left }, right, indent: 0.0, leading, rows }
}

fn describe(objs: &[Obj], block: &Block, index: i32, (page, turn): (&crate::Frame, u8), text: String) -> TextLine {
    let frame = page.turned(turn);
    let page_h = frame.height();
    let b = raw_bindings();
    let rows = &block.rows;
    // Style de l'aperçu : celui du plus grand nombre de lettres.
    let mut count: BTreeMap<usize, (usize, usize)> = BTreeMap::new();
    for p in rows.iter().flat_map(|r| &r.parts) {
        count.entry(objs[*p].font as usize).or_insert((0, *p)).0 += objs[*p].text.trim().chars().count();
    }
    let main = &objs[count.values().max_by_key(|v| v.0).map_or(rows[0].main, |v| v.1)];
    let name = font_name(b, main.font);
    let (family, bold, italic) = font_style(b, main.font, &name);
    let (l, bt, r, t) = rows.iter().fold((f32::MAX, f32::MAX, f32::MIN, f32::MIN), |(l, bt, r, t), o| (l.min(o.l), bt.min(o.b), r.max(o.r), t.max(o.t)));
    let color = fill(main);
    let (cl, cb, cr, ct) = frame.rect_to_content(l, bt, r, t);
    TextLine {
        objects: rows.iter().flat_map(|r| &r.parts).map(|p| objs[*p].index).collect(),
        page: index,
        rect: page.rect_to_top(cl, cb, cr, ct),
        text,
        font: name,
        size: (rows[0].size * 100.0).round() / 100.0,
        bold,
        italic,
        family,
        color: [color[0] as u8, color[1] as u8, color[2] as u8],
        embedded: unsafe { b.FPDFFont_GetIsEmbedded(main.font) } != 0,
        layout: Some(Layout { align: block.align, left: block.left, width: block.right - block.left, indent: block.indent, leading: block.leading, baseline: page_h - rows[0].y, lines: rows.len() }),
        turn,
    }
}

/// Paragraphes modifiables de la page, dans l'ordre du contenu. Les textes qui ne peuvent pas être
/// remis en page (penchés, écrits de droite à gauche) y sont ligne par ligne, sans `layout`. Un texte écrit
/// de côté est lu en tournant la page.
pub fn paragraphs(page: &PdfPage, index: i32) -> Vec<TextLine> {
    let frame = crate::Frame::of(page);
    let mut plain = lines(page, index);
    let mut out = Vec::new();
    for (turn, objs, scene) in sides(page, &frame) {
        for block in blocks(&objs, &scene) {
            let parts = block.rows.iter().flat_map(|r| &r.parts);
            let other = |p: &usize| objs[*p].turn.is_some_and(|t| t != 0);
            if parts.clone().any(other) {
                continue;
            }
            if parts.clone().any(|p| !objs[*p].horizontal || objs[*p].text.contains(right_to_left)) {
                let own: HashSet<i32> = parts.map(|p| objs[*p].index).collect();
                out.extend(plain.extract_if(.., |l| l.objects.iter().any(|o| own.contains(o))));
                continue;
            }
            let text = text_of(&letters(&objs, &block.rows));
            if !text.is_empty() {
                out.push(describe(&objs, &block, index, (&frame, turn), text));
            }
        }
    }
    out
}

/// La page vue dans chaque sens où du texte y est écrit : quarts de tour, objets et décor.
fn sides(page: &PdfPage, frame: &crate::Frame) -> impl Iterator<Item = (u8, Vec<Obj>, Scene)> {
    let turns: BTreeSet<u8> = all_objects_in(page, frame).iter().filter(|o| !blank(o)).filter_map(|o| o.turn).chain([0]).collect();
    turns.into_iter().map(move |k| {
        let f = frame.turned(k);
        (k, all_objects_in(page, &f), Scene::of(page, &f))
    })
}

/* ---------------------------------------------------------------- nouveau texte */

/// Pour chaque lettre du nouveau texte, la lettre de l'ancien qu'elle garde, et celle dont elle prend
/// le style. `looks` : style de chaque lettre de l'ancien texte.
fn trace(old: &[char], looks: &[usize], new: &[char]) -> Vec<(Option<usize>, usize)> {
    let mut kept: Vec<Option<usize>> = vec![None; new.len()];
    // Style proposé par le texte remplacé.
    let mut hint: Vec<Option<usize>> = vec![None; new.len()];
    let same = |a: &[char], b: &[char]| a.iter().zip(b).take_while(|(a, b)| a == b).count();
    let back = |a: &[char], b: &[char]| a.iter().rev().zip(b.iter().rev()).take_while(|(a, b)| a == b).count();
    let mut fit = |(a0, a1): (usize, usize), (b0, b1): (usize, usize)| {
        let head = same(&old[a0..a1], &new[b0..b1]);
        let tail = back(&old[a0 + head..a1], &new[b0 + head..b1]);
        for k in 0..head {
            kept[b0 + k] = Some(a0 + k);
        }
        for k in 0..tail {
            kept[b1 - 1 - k] = Some(a1 - 1 - k);
        }
        let (a, b) = ((a0 + head, a1 - tail), (b0 + head, b1 - tail));
        if let Some(from) = (a.0..a.1).find(|i| !space(old[*i])).filter(|_| head == 0) {
            hint[b.0..b.1].fill(Some(from));
        }
        (a, b)
    };
    let (a, b) = fit((0, old.len()), (0, new.len()));
    // Entre le début et la fin communs : mots communs, dans le même ordre.
    let words = |t: &[char], (from, to): (usize, usize)| {
        let mut out: Vec<(usize, usize)> = Vec::new();
        for i in from..to {
            match out.last_mut() {
                Some(w) if !space(t[i]) && !space(t[i - 1]) => w.1 = i + 1,
                _ => out.push((i, i + 1)),
            }
        }
        out
    };
    let (wa, wb) = (words(old, a), words(new, b));
    if a.0 < a.1 && b.0 < b.1 && wa.len() * wb.len() <= 4_000_000 {
        let eq = |i: usize, j: usize| old[wa[i].0..wa[i].1] == new[wb[j].0..wb[j].1];
        // Le plus de lettres gardées ; une espace ne compte qu'à égalité.
        let worth = |i: usize| if space(old[wa[i].0]) { 1 } else { 100 * (wa[i].1 - wa[i].0) as u32 };
        let w = wb.len() + 1;
        let mut best = vec![0u32; (wa.len() + 1) * w];
        for i in (0..wa.len()).rev() {
            for j in (0..wb.len()).rev() {
                best[i * w + j] = if eq(i, j) { best[(i + 1) * w + j + 1] + worth(i) } else { best[(i + 1) * w + j].max(best[i * w + j + 1]) };
            }
        }
        let (mut i, mut j, mut from) = (0, 0, (a.0, b.0));
        while i < wa.len() && j < wb.len() {
            if eq(i, j) {
                fit((from.0, wa[i].0), (from.1, wb[j].0));
                fit(wa[i], wb[j]);
                from = (wa[i].1, wb[j].1);
                (i, j) = (i + 1, j + 1);
            } else if best[(i + 1) * w + j] >= best[i * w + j + 1] {
                i += 1;
            } else {
                j += 1;
            }
        }
        fit((from.0, a.1), (from.1, b.1));
    }
    // Texte ajouté : collé à un mot, il en prend le style ; mot nouveau entre deux styles, il prend le plus
    // courant du paragraphe (l'espace qui le sépare d'un mot gras n'est pas une indication).
    let drawn = |i: &usize| kept[*i].filter(|_| !space(new[*i]));
    let common = |o: usize| looks.iter().zip(old).filter(|(l, c)| **l == looks[o] && !space(**c)).count();
    let mut out: Vec<(Option<usize>, usize)> = Vec::with_capacity(new.len());
    for i in 0..new.len() {
        let style = kept[i].or(hint[i]).or_else(|| {
            let before = (0..i).rev().find_map(|k| drawn(&k).map(|o| (k, o)));
            let after = (i..new.len()).find_map(|k| drawn(&k).map(|o| (k, o)));
            let (Some((b, was)), Some((a, next))) = (before, after) else { return before.or(after).map(|n| n.1) };
            let joined = |from: usize, to: usize| !new[from..to].iter().any(|c| space(*c));
            Some(match (joined(b, i + 1), joined(i, a)) {
                (true, _) => was,
                (_, true) => next,
                _ if common(next) > common(was) => next,
                _ => was,
            })
        });
        out.push((kept[i], style.unwrap_or(0)));
    }
    out
}

/// Lettre dessinée par un opérateur : son code, son texte et le recul écrit avant elle.
struct Glyph {
    code: Vec<u8>,
    text: String,
    back: f64,
}

/// Lettres de chaque objet texte, d'après PDFium (une ligature n'en fait qu'une).
fn read_glyphs(page: &PdfPage) -> HashMap<usize, Vec<String>> {
    let b = raw_bindings();
    let tp = unsafe { b.FPDFText_LoadPage(page.raw_handle()) };
    let mut out: HashMap<usize, Vec<String>> = HashMap::new();
    if tp.is_null() {
        return out;
    }
    let mut last: Option<(usize, f64, f64)> = None;
    for i in 0..unsafe { b.FPDFText_CountChars(tp) } {
        if unsafe { b.FPDFText_IsGenerated(tp, i) } == 1 {
            continue;
        }
        let o = unsafe { b.FPDFText_GetTextObject(tp, i) } as usize;
        let c = char::from_u32(unsafe { b.FPDFText_GetUnicode(tp, i) }).unwrap_or('\u{fffd}');
        let (mut x, mut y) = (0f64, 0f64);
        unsafe { b.FPDFText_GetCharOrigin(tp, i, &mut x, &mut y) };
        let of = out.entry(o).or_default();
        match of.last_mut() {
            Some(s) if last == Some((o, x, y)) => s.push(c),
            _ => of.push(c.into()),
        }
        last = Some((o, x, y));
    }
    unsafe { b.FPDFText_ClosePage(tp) };
    out
}

/// Octets par lettre de la police d'un opérateur (None : encodage inconnu, ou écriture verticale).
fn code_width(s: &Surgeon, font: &[u8]) -> Option<usize> {
    let d = s.resource("Font", font)?;
    if d.get(b"Subtype").and_then(|t| t.as_name()).ok()? != b"Type0" {
        return Some(1);
    }
    match d.get(b"Encoding").and_then(|e| e.as_name()) {
        Ok(n) if n.ends_with(b"-V") => None,
        Ok(n) if n.starts_with(b"Identity") || n.windows(4).any(|w| w == b"UCS2" || w == b"UTF1") => Some(2),
        Ok(_) => None,
        Err(_) => Some(2),
    }
}

/// Lettres d'un opérateur, si elles correspondent une à une à celles que PDFium lit.
fn glyphs(items: &[Shown], width: usize, read: &[String]) -> Option<Vec<Glyph>> {
    let mut out: Vec<Glyph> = Vec::new();
    let mut back = 0.0;
    for it in items {
        match it {
            Shown::Back(v) => back += v,
            Shown::Codes(c) if c.len() % width == 0 => {
                for code in c.chunks(width) {
                    out.push(Glyph { code: code.to_vec(), text: String::new(), back: std::mem::take(&mut back) });
                }
            }
            Shown::Codes(_) => return None,
        }
    }
    if out.len() != read.len() {
        return None;
    }
    for (g, t) in out.iter_mut().zip(read) {
        g.text = t.replace('\u{2}', "-");
    }
    Some(out)
}

/// Rang de la lettre dessinée pour chaque caractère du texte d'un objet.
fn places(text: &str, glyphs: &[Glyph]) -> Option<Vec<Option<usize>>> {
    let (mut g, mut inside) = (0, 0);
    let mut out = Vec::new();
    for c in text.chars() {
        let c = if c == '\u{2}' { '-' } else { c };
        if glyphs.get(g).and_then(|g| g.text.chars().nth(inside)) == Some(c) {
            out.push(Some(g));
            inside += 1;
            if inside == glyphs[g].text.chars().count() {
                (g, inside) = (g + 1, 0);
            }
        } else if c.is_whitespace() || c.is_control() {
            out.push(None);
        } else {
            return None;
        }
    }
    Some(out)
}

/// Caractère à employer si la police n'a pas celui voulu, sans que le sens change.
fn alike(c: char) -> &'static [char] {
    match c {
        '\'' => &['’'],
        '’' => &['\''],
        '\u{a0}' | '\u{202f}' => &[' ', '\u{a0}'],
        '\u{2010}' | '\u{2011}' => &['-'],
        _ => &[],
    }
}

/// Signe courant de même dessin, pour une police de remplacement : bien des polices n'ont pas le trait
/// d'union typographique.
fn common(c: char) -> char {
    match c {
        '\u{2010}' | '\u{2011}' => '-',
        c => c,
    }
}

/// Objet texte du paragraphe et ce qu'il dessine.
struct Part {
    /// Opérateur du contenu.
    op: usize,
    glyphs: Vec<Glyph>,
    places: Vec<Option<usize>>,
}

/// Lettre du nouveau texte.
struct New {
    c: char,
    /// Lettre d'origine (rang dans l'ancien texte).
    old: Option<usize>,
    part: usize,
    /// Code à écrire ; vide : déjà dessinée avec la précédente (ligature). None : la police ne l'a pas.
    code: Option<Vec<u8>>,
    back: f64,
    spare: Option<usize>,
}

/// Morceau à écrire : même objet d'origine, même police.
#[derive(Clone)]
struct Seg {
    part: usize,
    spare: Option<usize>,
    items: Vec<Shown>,
    width: f64,
}

struct Piece {
    /// Départ de la plume (repère affiché, depuis le bas).
    at: (f64, f64),
    spare: Option<usize>,
    items: Vec<Shown>,
    /// Morceau d'origine, tel quel (espaces entre mots compris).
    raw: bool,
}

enum Line {
    /// Ligne d'origine, à sa place ou décalée.
    Kept(usize),
    Laid(Vec<(f64, Seg)>),
}

/// Ajoute des codes à la suite, dans la même chaîne si rien ne les sépare.
fn push_codes(items: &mut Vec<Shown>, back: f64, code: &[u8]) {
    if back.abs() > 1e-6 {
        items.push(Shown::Back(back));
    }
    if code.is_empty() {
        return;
    }
    match items.last_mut() {
        Some(Shown::Codes(c)) => c.extend_from_slice(code),
        _ => items.push(Shown::Codes(code.to_vec())),
    }
}

/// Paragraphe remis en page.
pub struct Reflowed {
    pub bytes: Vec<u8>,
    /// Aucune autre police n'a été employée (celle installée sous le même nom compte comme la même).
    pub kept_font: bool,
    /// Le paragraphe, plus long, recouvre ce qui le suit.
    pub covers: bool,
    /// Ce qui le suit est descendu pour lui faire de la place.
    pub pushed: bool,
}

/// Document à modifier : en clair, ou protégé et son mot de passe.
#[derive(Clone, Copy)]
pub enum Source<'a> {
    Plain(&'a [u8]),
    Sealed(&'a [u8], &'a str),
}

impl Source<'_> {
    pub(crate) fn open(self, page: i32) -> Result<Surgeon> {
        match self {
            Source::Plain(b) => Surgeon::open(b, &[page]),
            Source::Sealed(b, password) => Surgeon::unseal(b, password, &[page]),
        }
    }
    fn password(&self) -> Option<&str> {
        if let Source::Sealed(_, p) = self { Some(p) } else { None }
    }
}

/// Remplace le texte d'un paragraphe (vide : il est effacé) et le remet en page dans sa colonne ; un
/// saut de ligne est gardé. `objects` et `expected` viennent de [`paragraphs`] : si la page a changé
/// depuis, la modification est refusée (« stale »). `plain` : PDF en clair.
pub fn reflow(pdfium: &Pdfium, plain: &[u8], index: i32, objects: &[i32], expected: &str, new_text: &str) -> Result<Reflowed> {
    reflow_in(pdfium, Source::Plain(plain), index, objects, expected, new_text)
}

/// Comme [`reflow`], aussi pour un document protégé : il garde sa protection.
pub fn reflow_in(pdfium: &Pdfium, source: Source, index: i32, objects: &[i32], expected: &str, new_text: &str) -> Result<Reflowed> {
    let wanted = tidy(new_text);
    for trust in [true, false] {
        let r = attempt(pdfium, source, index, objects, expected, &wanted, trust)?;
        // Contrôle : le texte relu doit être celui voulu.
        let back = pdfium.load_pdf_from_byte_vec(r.bytes.clone(), source.password()).map_err(|e| anyhow::anyhow!("{e:?}"))?;
        let read: String = all_objects(&back.pages().get(index)?).iter().map(|o| compact(&o.text)).collect();
        if read.contains(&compact(&wanted)) {
            return Ok(r);
        }
    }
    bail!("unwritable")
}

/// Espaces simples, sans rien en trop autour des sauts de ligne.
fn tidy(s: &str) -> String {
    let lines: Vec<String> = s.replace("\r\n", "\n").split(['\n', '\r']).map(|l| l.split(space).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")).collect();
    lines.join("\n").trim_matches('\n').to_string()
}

fn compact(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace() && !c.is_control() && !matches!(c, '-' | '\u{ad}' | '\u{2010}' | '\u{2011}')).map(|c| if c == '’' { '\'' } else { c }).collect()
}

fn attempt(pdfium: &Pdfium, source: Source, index: i32, objects: &[i32], expected: &str, wanted: &str, trust: bool) -> Result<Reflowed> {
    let b = raw_bindings();
    let mut s = source.open(index)?;
    let doc = pdfium.load_pdf_from_byte_vec(s.tagged()?, None).map_err(|e| anyhow::anyhow!("{e:?}"))?;
    let page = doc.pages().get(index)?;
    let frame = crate::Frame::of(&page);

    // Le paragraphe, retrouvé par ses objets, sinon par son texte s'il est le seul à le porter.
    let mut found = None;
    for (turn, objs, scene) in sides(&page, &frame) {
        let mut all: Vec<(Block, Vec<Letter>)> = blocks(&objs, &scene).into_iter().map(|b| (letters(&objs, &b.rows), b)).map(|(l, b)| (b, l)).filter(|(b, l)| text_of(l) == expected && b.rows.iter().flat_map(|r| &r.parts).all(|p| objs[*p].horizontal)).collect();
        let exact = all.iter().position(|(b, _)| b.rows.iter().flat_map(|r| &r.parts).map(|p| objs[*p].index).eq(objects.iter().copied()));
        let (block, old) = match exact {
            Some(i) => all.swap_remove(i),
            None if all.len() == 1 => all.remove(0),
            None => continue,
        };
        found = Some((turn, objs, scene, block, old));
        break;
    }
    let (turn, objs, scene, block, old) = found.context("stale")?;
    // Une note écrite de côté ne pousse pas le texte de la page, sauf si toute la page est dans ce sens.
    let count = |f: &dyn Fn(&Obj) -> bool| objs.iter().filter(|o| f(o)).map(|o| o.text.len()).sum::<usize>();
    let alone = turn != 0 && count(&|o| o.horizontal) * 2 < count(&|_| true);
    let frame = frame.turned(turn);
    let rows = &block.rows;
    // Lettres dessinées par chaque objet de la page : elles donnent les codes de chaque police.
    let read = read_glyphs(&page);
    let ops: Vec<Option<usize>> = objs.iter().map(|o| surgery::op_of(b, o.handle)).collect();
    let mut widths: HashMap<Vec<u8>, Option<usize>> = HashMap::new();
    let mut learned: HashMap<usize, HashMap<char, Vec<u8>>> = HashMap::new();
    let mut parts: HashMap<usize, Part> = HashMap::new();
    let mine: Vec<usize> = rows.iter().flat_map(|r| r.parts.iter().copied()).collect();
    let mut code_len: HashMap<usize, usize> = HashMap::new();
    for (i, o) in objs.iter().enumerate() {
        let own = mine.contains(&i);
        let Some(op) = ops[i] else {
            if own {
                bail!("stale");
            }
            continue;
        };
        let width = match &s.op(op)?.text.font {
            Some((name, _)) => *widths.entry(name.clone()).or_insert_with(|| code_width(&s, name)),
            None => None,
        };
        let seen = read.get(&(o.handle as usize)).map_or(&[][..], |v| v.as_slice());
        let drawn = match width {
            Some(w) => glyphs(&content::shown(s.source(op)?), w, seen),
            None => None,
        };
        let font = o.font as usize;
        if let Some(w) = width {
            code_len.insert(font, w);
        }
        for g in drawn.iter().flatten() {
            let mut it = g.text.chars();
            if let (Some(c), None) = (it.next(), it.next()) {
                learned.entry(font).or_default().entry(c).or_insert_with(|| g.code.clone());
            }
        }
        // Lettre seule, sans dessin, que PDFium ne lit pas : une espace (Edge et Chrome écrivent ainsi).
        if seen.is_empty()
            && o.horizontal
            && (o.t - o.b < 0.01 || o.r - o.l < 0.01)
            && let Some(w) = width
            && let [Shown::Codes(code)] = &content::shown(s.source(op)?)[..]
            && code.len() == w
        {
            learned.entry(font).or_default().entry(' ').or_insert_with(|| code.clone());
        }
        if own {
            let (glyphs, places) = drawn.and_then(|d| places(&o.text, &d).map(|p| (d, p))).unwrap_or_default();
            parts.insert(i, Part { op, glyphs, places });
        }
    }

    // Ce que portent les mots (soulignements, liens, surlignages), et le reste de la page.
    let own: HashSet<usize> = parts.values().map(|p| p.op).collect();
    let items = follow::items(&page, &frame).filter(|i| i.len() <= MANY_OBJECTS as usize);
    let notes = follow::notes(&s, &frame);
    let from: Vec<follow::Line> = rows.iter().map(|r| follow::Line { y: r.y, size: r.size }).collect();
    let was: Vec<char> = old.iter().map(|l| l.c).collect();
    let spots = follow::spots(&page, &frame, &own, &from.iter().map(|l| l.y).collect::<Vec<_>>(), &was);
    let worn = spots.map(|sp| follow::worn(items.as_deref().unwrap_or_default(), &notes, &from, &sp)).unwrap_or_default();

    // Chaque lettre du nouveau texte : celle qu'elle garde, son style, son code.
    let chars: Vec<char> = wanted.chars().collect();
    let mut seen = Vec::new();
    let looks: Vec<usize> = old
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let wears: Vec<usize> = (0..worn.len()).filter(|w| worn[*w].letters.contains(&i)).collect();
            let key = (objs[l.part].font as usize, fill(&objs[l.part]), wears);
            seen.iter().position(|k| *k == key).unwrap_or_else(|| {
                seen.push(key);
                seen.len() - 1
            })
        })
        .collect();
    let traced = trace(&was, &looks, &chars);
    let glyph_of = |i: usize| -> Option<(usize, usize)> {
        let l = &old[traced.get(i)?.0?];
        Some((l.part, (*parts[&l.part].places.get(l.at?)?)?))
    };
    let mut new: Vec<New> = Vec::with_capacity(chars.len());
    for (i, &c) in chars.iter().enumerate() {
        let (from, style) = traced[i];
        let mut n = New { c, old: from, part: old[style].part, code: None, back: 0.0, spare: None };
        if let Some((p, g)) = glyph_of(i) {
            let glyph = &parts[&p].glyphs[g];
            let len = glyph.text.chars().count();
            let before = (1..len).take_while(|k| i >= *k && glyph_of(i - k) == Some((p, g))).count();
            if (0..len).all(|k| glyph_of(i - before + k) == Some((p, g))) {
                n.code = Some(if before == 0 { glyph.code.clone() } else { Vec::new() });
                if before == 0 && g > 0 && i > 0 && !space(chars[i - 1]) && glyph_of(i - 1) == Some((p, g - 1)) {
                    n.back = glyph.back;
                }
            }
        }
        new.push(n);
    }
    let known = |learned: &HashMap<usize, HashMap<char, Vec<u8>>>, part: usize, c: char| {
        let of = learned.get(&(objs[part].font as usize))?;
        of.get(&c).or_else(|| alike(c).iter().find_map(|a| of.get(a))).cloned()
    };
    if trust {
        // Police non intégrée : celle de l'ordinateur a toutes ses lettres, PDFium en donne les codes.
        // (Pour une police intégrée, souvent réduite, il ne dit pas lesquelles manquent.)
        let mut ask: BTreeMap<usize, (usize, BTreeSet<char>)> = BTreeMap::new();
        for n in new.iter().filter(|n| n.code.is_none()) {
            let o = &objs[n.part];
            let c = if space(n.c) { ' ' } else { n.c };
            if known(&learned, n.part, c).is_none() && unsafe { b.FPDFFont_GetIsEmbedded(o.font) } == 0 && (c == ' ' || has_glyph(b, o.font, c, o.size)) {
                ask.entry(o.font as usize).or_insert((n.part, BTreeSet::new())).1.insert(c);
            }
        }
        for (font, (part, asked)) in &ask {
            let wide: Vec<u16> = asked.iter().collect::<String>().encode_utf16().chain(std::iter::once(0)).collect();
            if unsafe { b.FPDFText_SetText(objs[*part].handle, wide.as_ptr() as _) } == 0 {
                bail!("texte refusé par PDFium pour la police {font}");
            }
        }
        if !ask.is_empty() {
            regenerate(&page)?;
            let bytes = doc.save_to_bytes()?;
            for (font, (part, asked)) in &ask {
                let Some(text) = surgery::string_of(&bytes, index, parts[part].op) else { continue };
                let codes: Vec<u8> = content::shown(&text).into_iter().filter_map(|s| if let Shown::Codes(c) = s { Some(c) } else { None }).flatten().collect();
                let w = code_len.get(font).copied().unwrap_or(1);
                if codes.len() == asked.len() * w {
                    learned.entry(*font).or_default().extend(asked.iter().copied().zip(codes.chunks(w).map(<[u8]>::to_vec)));
                }
            }
        }
        for n in new.iter_mut().filter(|n| n.code.is_none() && !space(n.c)) {
            n.code = known(&learned, n.part, n.c);
        }
    }

    // Lettres que la police n'a pas : une autre, pour tout le morceau de mot concerné.
    let mut lacking: BTreeMap<usize, (usize, BTreeSet<char>)> = BTreeMap::new();
    let mut i = 0;
    while i < new.len() {
        let end = (i..new.len()).find(|j| new[*j].part != new[i].part || space(new[*j].c)).unwrap_or(new.len()).max(i + 1);
        if !space(new[i].c) && new[i..end].iter().any(|n| n.code.is_none()) {
            let font = objs[new[i].part].font as usize;
            for n in &mut new[i..end] {
                n.spare = Some(font);
                lacking.entry(font).or_insert((n.part, BTreeSet::new())).1.insert(common(n.c));
            }
        }
        i = end;
    }
    let mut kept_font = true;
    let mut names: HashMap<usize, String> = HashMap::new();
    for (font, (part, text)) in &lacking {
        let handle = objs[*part].font;
        let name = font_name(b, handle);
        let (family, bold, italic) = font_style(b, handle, &name);
        let style = TextStyle { family, bold, italic, size: objs[*part].size, color: [0; 3] };
        // Toujours les mêmes lettres : le choix de la police ne doit pas changer d'une fois à l'autre.
        let sample: BTreeSet<char> = learned.get(font).into_iter().flat_map(|l| l.keys()).copied().filter(|c| c.is_alphanumeric()).collect();
        let widths: HashMap<char, f64> = sample
            .iter()
            .rev()
            .take(20)
            .filter_map(|c| {
                let mut w = 0f32;
                (unsafe { b.FPDFFont_GetGlyphWidth(handle, *c as u32, 1000.0, &mut w) } != 0 && w > 0.0).then_some((*c, f64::from(w)))
            })
            .collect();
        let (spare, same) = embed::spare(&name, &style, text, &widths).context("font_missing")?;
        kept_font &= same;
        for n in new.iter_mut().filter(|n| n.spare == Some(*font)) {
            n.code = Some(spare.code(common(n.c)).context("font_missing")?);
            n.back = 0.0;
        }
        names.insert(*font, s.add_font(|d| Spare::write(spare, d))?);
    }

    // Mesure : ce qu'occupe chaque morceau de mot, dans l'état du contenu à cet endroit.
    let segs = |from: usize, to: usize| -> Vec<Seg> {
        let mut out: Vec<Seg> = Vec::new();
        for n in &new[from..to] {
            if out.last().is_none_or(|l| l.part != n.part || l.spare != n.spare) {
                out.push(Seg { part: n.part, spare: n.spare, items: Vec::new(), width: 0.0 });
            }
            let items = &mut out.last_mut().unwrap().items;
            let back = if items.is_empty() { 0.0 } else { n.back };
            push_codes(items, back, n.code.as_deref().unwrap_or_default());
        }
        out
    };
    let fonts: HashMap<usize, (String, f64)> = parts.iter().filter_map(|(i, p)| s.op(p.op).ok()?.text.font.as_ref().map(|(n, size)| (*i, (content::name(n), *size)))).collect();
    let written = |part: usize, spare: Option<usize>, items: &[Shown]| -> Result<String> {
        let (own, size) = fonts.get(&part).context("police inconnue")?;
        Ok(match spare {
            Some(f) => format!("/{} {} Tf {} {own} {} Tf", names[&f], num(*size), show(items), num(*size)),
            None => show(items),
        })
    };
    let atoms = atoms(&new, &old);
    let mut trials: Vec<(usize, String)> = Vec::new();
    let mut rank: HashMap<(usize, String), usize> = HashMap::new();
    let mut measured = |part: usize, spare: Option<usize>, items: &[Shown]| -> Result<usize> {
        // La police d'essai n'est pas remise : la mesure suit dans le même état.
        let key = (parts[&part].op, format!("0 Tw {}", written(part, spare, items)?));
        Ok(*rank.entry(key.clone()).or_insert_with(|| {
            trials.push(key);
            trials.len() - 1
        }))
    };
    let mut words: Vec<Vec<Seg>> = Vec::with_capacity(atoms.len());
    let mut ids: Vec<Vec<usize>> = Vec::with_capacity(atoms.len());
    for a in &atoms {
        let w = segs(a.from, a.to);
        ids.push(w.iter().map(|s| measured(s.part, s.spare, &s.items)).collect::<Result<_>>()?);
        words.push(w);
    }
    let blanks: BTreeSet<usize> = new.iter().filter(|n| n.c == ' ').map(|n| n.part).collect();
    let mut gaps: HashMap<usize, (Option<Vec<u8>>, usize)> = HashMap::new();
    for part in blanks {
        let code = known(&learned, part, ' ');
        let id = match &code {
            Some(c) => measured(part, None, &[Shown::Codes(c.clone())])?,
            None => 0,
        };
        gaps.insert(part, (code, id));
    }
    let ops: Vec<usize> = parts.values().map(|p| p.op).collect();
    let (gauges, sizes) = s.gauge(pdfium, &ops, &trials)?;
    let em = |part: usize| -> f64 {
        let (x, y) = gauges[&parts[&part].op].em;
        x.hypot(y)
    };
    if parts.keys().any(|p| em(*p) < 1e-6) {
        bail!("taille nulle");
    }
    let along = |part: usize, id: usize| -> f64 {
        let (e, v) = (gauges[&parts[&part].op].em, sizes[id]);
        (v.0 * e.0 + v.1 * e.1) / em(part)
    };
    for (w, ids) in words.iter_mut().zip(&ids) {
        for (s, id) in w.iter_mut().zip(ids) {
            s.width = along(s.part, *id);
        }
    }
    let gaps: HashMap<usize, (Option<Vec<u8>>, f64)> = gaps.into_iter().map(|(p, (code, id))| (p, if code.is_some() { (code, along(p, id)) } else { (None, own_space(&objs[p])) })).collect();

    // Mise en page.
    let size = f64::from(rows[0].size);
    let (left, right, indent) = (f64::from(block.left), f64::from(block.right), f64::from(block.indent));
    let flush = matches!(block.align, Align::Left | Align::Justify);
    let ends = |row: usize| (old.iter().position(|l| l.row == row && !space(l.c)), old.iter().rposition(|l| l.row == row && !space(l.c)));
    let spans: Vec<(Option<usize>, Option<usize>)> = (0..rows.len()).map(ends).collect();
    let mut out: Vec<Line> = Vec::new();
    let mut at = 0;
    while at < atoms.len() {
        if atoms[at].from == atoms[at].to {
            // Ligne laissée vide.
            out.push(Line::Laid(Vec::new()));
            at += 1;
            continue;
        }
        let begin = if flush { left + if out.is_empty() { indent } else { 0.0 } } else { 0.0 };
        let avail = if flush { right - begin } else { right - left };
        let gap_before = |a: usize| atoms[a].space.map_or(0.0, |sp| gaps[&new[sp].part].1);
        let wide = |a: usize| words[a].iter().map(|s| s.width).sum::<f64>();
        // Ligne d'origine que rien ne change ?
        if let Some((k, next)) = kept_row(&new, &atoms, at, &spans, |k, next| {
            let place = !flush || (k == 0) == out.is_empty() || indent.abs() < 0.5;
            let row = &rows[k];
            let last = k + 1 == rows.len();
            place
                && match next {
                    // La suite n'a pas bougé.
                    None => true,
                    // Fin du texte, ou retour à la ligne voulu : une ligne étirée ne peut pas le rester.
                    Some(None) => block.align != Align::Justify || last,
                    Some(Some(a)) => {
                        let taken = if flush { f64::from(row.r) - begin } else { f64::from(row.width()) };
                        !(block.align == Align::Justify && last) && taken + gap_before(a) + wide(a) > avail + 0.5
                    }
                }
        }) {
            out.push(Line::Kept(k));
            at = next;
            continue;
        }
        // Un mot entier : le morceau et ses suites.
        let whole = |a: usize| (a + 1..atoms.len()).find(|i| !atoms[*i].joint).unwrap_or(atoms.len());
        let (mut end, mut blank, mut count) = (whole(at), 0.0, 0);
        let mut width: f64 = (at..end).map(wide).sum();
        while end < atoms.len() && !atoms[end].forced {
            let (g, w) = (gap_before(end), (end..whole(end)).map(wide).sum::<f64>());
            let give = if block.align == Align::Justify { (blank + g) * 0.15 } else { 0.0 };
            if width + g + w > avail + 0.5 + give {
                break;
            }
            width += g + w;
            blank += g;
            count += usize::from(g > 0.0);
            end = whole(end);
        }
        let forced = end == atoms.len() || atoms[end].forced;
        let stretch = if count > 0 && ((block.align == Align::Justify && !forced) || width > avail) { (avail - width) / count as f64 } else { 0.0 };
        let mut x = match block.align {
            Align::Left | Align::Justify => begin,
            Align::Right => right - width,
            Align::Center => (left + right - width) / 2.0,
        };
        let mut line: Vec<(f64, Seg)> = Vec::new();
        for a in at..end {
            if let Some(sp) = atoms[a].space.filter(|_| a > at) {
                let part = new[sp].part;
                let (code, w) = &gaps[&part];
                let gap = w + stretch;
                let after = words[a].first().map(|s| (s.part, s.spare));
                match line.last_mut() {
                    // Même objet avant et après : une seule chaîne, espace comprise.
                    Some((_, l)) if l.part == part && l.spare.is_none() => {
                        if let Some(c) = code {
                            push_codes(&mut l.items, 0.0, c);
                        }
                        if after == Some((part, None)) {
                            let more = if code.is_some() { stretch } else { gap };
                            push_codes(&mut l.items, -more * 1000.0 / em(part), &[]);
                        }
                    }
                    _ => {
                        if let Some(c) = code {
                            line.push((x, Seg { part, spare: None, items: vec![Shown::Codes(c.clone())], width: *w }));
                        }
                    }
                }
                x += gap;
            }
            for (n, s) in words[a].iter().enumerate() {
                match line.last_mut() {
                    Some((_, l)) if (n == 0 && atoms[a].space.is_none_or(|sp| new[sp].part == s.part)) && l.part == s.part && l.spare.is_none() && s.spare.is_none() && a > at => {
                        for i in &s.items {
                            match i {
                                Shown::Codes(c) => push_codes(&mut l.items, 0.0, c),
                                Shown::Back(v) => push_codes(&mut l.items, *v, &[]),
                            }
                        }
                    }
                    _ => line.push((x, s.clone())),
                }
                x += s.width;
            }
        }
        out.push(Line::Laid(line));
        at = end;
    }

    // Place de chaque ligne : celles d'origine d'abord, puis au même pas.
    let base = |r: usize| match rows.get(r) {
        Some(row) => f64::from(row.y),
        None => f64::from(rows[rows.len() - 1].y) - f64::from(block.leading) * (r + 1 - rows.len()) as f64,
    };
    let bottom = base(out.len().max(1) - 1) - size * 0.25;
    if out.len() > rows.len() && bottom < 0.0 {
        bail!("no_room");
    }
    // Ce que les lignes ajoutées touchent : un trait, une image, ou un texte plus près que leur interligne.
    let last = base(rows.len() - 1) as f32;
    let foot = base(out.len().max(1) - 1) as f32;
    let (x0, x1) = ((left + indent.min(0.0)) as f32, right as f32);
    let under = |l: f32, r: f32| l < x1 && r > x0;
    let near = |o: &Obj| o.y < last - 1.0 && o.y > foot - block.leading * 0.9;
    let old_bottom = rows.iter().map(|r| r.b).fold(f32::MAX, f32::min);
    let crossed = |f: &[f32; 4]| f[1] < old_bottom - 0.5 && f[3] > bottom as f32 && !(f[1] <= bottom as f32 && f[3] >= rows[0].t - 1.0);
    let touches = out.len() > rows.len() && (objs.iter().enumerate().any(|(i, o)| !blank(o) && !parts.contains_key(&i) && under(o.l, o.r) && near(o)) || scene.frames.iter().any(|f| under(f[0], f[2]) && crossed(f)));

    // Morceaux à écrire à la place de chaque objet d'origine.
    let row_of: HashMap<usize, usize> = rows.iter().enumerate().flat_map(|(r, row)| row.parts.iter().map(move |p| (*p, r))).collect();
    let pen = |part: usize| {
        let (x, y) = gauges[&parts[&part].op].before;
        let (x, y) = frame.to_view(x as f32, y as f32);
        (f64::from(x), f64::from(y))
    };
    let mut pieces: HashMap<usize, Vec<Piece>> = HashMap::new();
    let mut still: HashSet<usize> = HashSet::new();
    for (r, line) in out.iter().enumerate() {
        match line {
            Line::Kept(k) => {
                let dy = base(r) - f64::from(rows[*k].y);
                for &p in &rows[*k].parts {
                    let (x, y) = pen(p);
                    if dy.abs() < 0.005 {
                        still.insert(p);
                    }
                    let items = content::shown(s.source(parts[&p].op)?);
                    pieces.entry(p).or_default().push(Piece { at: (x, y + dy), spare: None, items, raw: true });
                }
            }
            Line::Laid(segs) => {
                for (x, seg) in segs {
                    let y = base(r) + pen(seg.part).1 - f64::from(rows[row_of[&seg.part]].y);
                    pieces.entry(seg.part).or_default().push(Piece { at: (*x, y), spare: seg.spare, items: seg.items.clone(), raw: false });
                }
            }
        }
    }
    for (&p, part) in &parts {
        let list = pieces.remove(&p).unwrap_or_default();
        if still.contains(&p) && list.len() == 1 {
            continue;
        }
        // Objet illisible (un symbole) dans une ligne refaite : laissé où il est, sauf s'il double un
        // autre objet du texte (faux gras).
        let o = &objs[p];
        if list.is_empty() && o.text.is_empty() && o.r > o.l && !parts.keys().any(|q| *q != p && !blank(&objs[*q]) && close(objs[*q].x, o.x, o.size) && close(objs[*q].y, o.y, o.size)) {
            continue;
        }
        let list: Vec<Placed> = list.iter().map(|piece| Ok(Placed { at: piece.at, raw: piece.raw, text: written(p, piece.spare, &piece.items)? })).collect::<Result<_>>()?;
        let with = follow::placed(&gauges[&part.op], s.op(part.op)?, &frame, &list).context("matrice non inversible")?;
        s.replace(part.op, with)?;
    }

    // Soulignements, liens et surlignages : sous les mêmes mots.
    if !worn.is_empty() {
        let copy = pdfium.load_pdf_from_byte_vec(s.tagged()?, None).map_err(|e| anyhow::anyhow!("{e:?}"))?;
        let lines: Vec<f32> = (0..out.len().max(1)).map(|r| base(r) as f32).collect();
        if let Some(spots) = follow::spots(&copy.pages().get(index)?, &frame, &own, &lines, &chars) {
            let from_old: Vec<usize> = traced.iter().map(|t| t.1).collect();
            follow::wear(&mut s, &frame, &worn, &notes, &follow::Laid { from: &from_old, spots: &spots, lines: &lines, old: &from })?;
        }
    }

    // Paragraphe plus long : ce qui le suit descend, si la page a la place.
    let (mut covers, mut pushed) = (touches, false);
    if let Some(items) = items.filter(|_| out.len() > rows.len() && !alone) {
        let mut own = own;
        own.extend(follow::painted(&worn));
        let top = rows.iter().map(|r| r.t).fold(f32::MIN, f32::max);
        let grown = follow::Grown { rect: [x0, old_bottom, x1, top], last, by: last - foot, leading: block.leading, size: rows[0].size, own };
        if let Some(plan) = follow::plan(&items, &notes, &worn, (frame.width(), frame.height()), &grown) {
            if plan.is_empty() {
                covers = false;
            } else if follow::push(&mut s, pdfium, &frame, &notes, &plan)? {
                (covers, pushed) = (false, true);
            }
        }
    }
    Ok(Reflowed { bytes: s.finish()?, kept_font, covers, pushed })
}

/// Largeur de l'espace d'une police qui n'en écrit pas.
fn own_space(o: &Obj) -> f64 {
    let mut w = 0f32;
    let ok = unsafe { raw_bindings().FPDFFont_GetGlyphWidth(o.font, ' ' as u32, o.size, &mut w) } != 0;
    f64::from(if ok && w > o.size * 0.1 && w < o.size * 0.65 { w } else { o.size * 0.28 })
}

/// Bout de texte qui ne se coupe pas : lettres [from, to), espace qui le précède.
struct Atom {
    from: usize,
    to: usize,
    space: Option<usize>,
    /// Commence une ligne (retour à la ligne voulu).
    forced: bool,
    /// Suite d'un mot que l'ancien texte coupait en fin de ligne : ne s'en sépare que si cette ligne
    /// reste telle quelle.
    joint: bool,
}

fn atoms(new: &[New], old: &[Letter]) -> Vec<Atom> {
    let mut out: Vec<Atom> = Vec::new();
    let (mut sp, mut forced, mut open) = (None, true, false);
    for (i, n) in new.iter().enumerate() {
        if n.c == '\n' {
            if forced {
                // Deux sauts de suite : une ligne vide.
                out.push(Atom { from: i, to: i, space: None, forced: true, joint: false });
            }
            (sp, forced, open) = (None, true, false);
            continue;
        }
        if space(n.c) {
            (sp, open) = (Some(i), false);
            continue;
        }
        // Coupure permise après un trait d'union entre deux lettres, et entre idéogrammes.
        let cut = open && i > 1 && ((new[i - 1].c == '-' && new[i - 2].c.is_alphabetic() && n.c.is_alphabetic()) || (ideograph(n.c) && ideograph(new[i - 1].c)));
        let joint = open && !cut && matches!((new[i - 1].old, n.old), (Some(a), Some(b)) if b == a + 1 && old[a].row != old[b].row);
        if open && !cut && !joint {
            out.last_mut().unwrap().to = i + 1;
        } else {
            out.push(Atom { from: i, to: i + 1, space: sp.take(), forced, joint });
            (forced, open) = (false, true);
        }
    }
    out
}

/// Ligne d'origine que le nouveau texte reprend telle quelle à partir du morceau `at`, et morceau
/// suivant. `fits(ligne, suite)` décide : suite inchangée (None), fin de ligne voulue (Some(None)) ou
/// autre mot (Some(Some(morceau))).
fn kept_row(new: &[New], atoms: &[Atom], at: usize, spans: &[(Option<usize>, Option<usize>)], fits: impl Fn(usize, Option<Option<usize>>) -> bool) -> Option<(usize, usize)> {
    let from = atoms[at].from;
    let first = new[from].old?;
    let k = spans.iter().position(|s| s.0 == Some(first))?;
    let last = spans[k].1?;
    // Les lettres de la ligne, toutes, dans l'ordre (une espace peut avoir été retapée).
    let len = last - first + 1;
    if from + len > new.len() || (0..len).any(|i| new[from + i].old != Some(first + i)) {
        return None;
    }
    let end = from + len;
    let next = atoms.iter().position(|a| a.from >= end).unwrap_or(atoms.len());
    if atoms[at + 1..next].iter().any(|a| a.forced) || atoms[next - 1].to > end {
        return None;
    }
    let follow = match atoms.get(next) {
        None => (k + 1 < spans.len()).then_some(None),
        Some(a) if a.forced => Some(None),
        Some(a) => {
            let alike = spans.get(k + 1).and_then(|s| s.0).is_some_and(|o| (0..a.to - a.from).all(|i| new[a.from + i].old == Some(o + i)));
            if a.joint && !alike {
                return None;
            }
            (!alike).then_some(Some(next))
        }
    };
    fits(k, follow).then_some((k, next))
}
