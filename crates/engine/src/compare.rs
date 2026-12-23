//! Phase 2, « Comparer deux PDF » : ce qui change entre deux versions d'un document.
//!
//! 1. Le texte ([`texts`]) : les mots des deux documents, mis bout à bout, sont alignés. Un texte qui
//!    change de ligne ou de page sans changer de mots n'est donc pas une différence. Les en-têtes et
//!    pieds de page répétés sont comparés à part, une seule fois.
//! 2. L'aspect ([`look`]), une paire de pages à la fois : dessins, images et couleurs là où le texte est
//!    resté en place ; police et taille des mots ; images seules quand le texte a glissé.
//!
//! Toutes les mesures sont en points de la page affichée, depuis le haut à gauche.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

use anyhow::Result;
use pdfium_render::prelude::*;
use serde::Serialize;

use crate::content::{self, Matrix, mul};
use crate::{Frame, TextWord, text_layer};

/// Texte montré pour une différence, au plus.
const MAX_TEXT: usize = 600;
/// Mots d'un passage déplacé, au moins.
const MOVED_WORDS: usize = 6;
/// Différences cherchées pas à pas avant de passer aux repères.
const MAX_EDITS: usize = 1500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ChangeKind {
    Added,
    Removed,
    Replaced,
    Moved,
    PageAdded,
    PageRemoved,
    /// Mêmes mots, autre police ou autre taille.
    Format,
    /// Dessin, image ou couleur.
    Look,
}

/// Zones d'une page.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Place {
    pub page: i32,
    /// [x, y, largeur, hauteur].
    pub rects: Vec<[f32; 4]>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    pub kind: ChangeKind,
    pub old: Vec<Place>,
    pub new: Vec<Place>,
    pub old_text: String,
    pub new_text: String,
    /// Endroit correspondant dans chaque version, même du côté où il n'y a rien : page, hauteur.
    pub old_at: (i32, f32),
    pub new_at: (i32, f32),
    /// En-tête ou pied de page : la différence se répète.
    pub repeated: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Texts {
    pub changes: Vec<Change>,
    /// Pages qui se correspondent ; d'un seul côté : page sans équivalent mais qui partage du texte.
    pub pairs: Vec<(Option<i32>, Option<i32>)>,
    /// Points de repère pour faire défiler les deux versions ensemble : page et hauteur de l'ancienne,
    /// page et hauteur de la nouvelle.
    pub anchors: Vec<(i32, f32, i32, f32)>,
    pub old_words: usize,
    pub new_words: usize,
    /// Mots communs aux deux versions.
    pub same_words: usize,
}

/* ------------------------------------------------------------------ mots */

struct Word {
    text: String,
    /// Mot réduit à ce qui compte pour la comparaison.
    key: String,
    page: i32,
    rect: [f32; 4],
    /// Fin d'un mot coupé en bout de ligne.
    tail: Option<(i32, [f32; 4])>,
}

impl Word {
    fn at(&self) -> (i32, f32) {
        (self.page, self.rect[1])
    }
    fn parts(&self) -> impl Iterator<Item = (i32, [f32; 4])> {
        std::iter::once((self.page, self.rect)).chain(self.tail)
    }
}

fn cjk(c: char) -> bool {
    matches!(c as u32, 0x3040..=0x30FF | 0x3400..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF)
}

/// Ligatures, apostrophes et guillemets : même mot, écrit par un autre logiciel.
fn key_of(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            'ﬀ' => out.push_str("ff"),
            'ﬁ' => out.push_str("fi"),
            'ﬂ' => out.push_str("fl"),
            'ﬃ' => out.push_str("ffi"),
            'ﬄ' => out.push_str("ffl"),
            'ﬅ' | 'ﬆ' => out.push_str("st"),
            '’' | '‘' | 'ʼ' => out.push('\''),
            '“' | '”' => out.push('"'),
            '\u{2010}' | '\u{2011}' => out.push('-'),
            '\u{00AD}' | '\u{200B}' | '\u{FEFF}' | '\u{2}' | '\u{FFFE}' => {}
            c if c.is_whitespace() || c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

fn push_word(out: &mut Vec<Word>, w: &TextWord, page: i32) {
    let text = w.t.trim();
    let n = text.chars().count();
    if text.chars().any(cjk) && n > 1 {
        // Pas d'espaces entre les mots : un signe à la fois.
        let step = w.w / n as f32;
        for (i, c) in text.chars().enumerate() {
            let key = key_of(&c.to_string());
            if !key.is_empty() {
                out.push(Word { text: c.to_string(), key, page, rect: [w.x + step * i as f32, w.y, step, w.h], tail: None });
            }
        }
        return;
    }
    let key = key_of(text);
    if !key.is_empty() {
        out.push(Word { text: text.to_string(), key, page, rect: [w.x, w.y, w.w, w.h], tail: None });
    }
}

/// Mots d'une ligne, ajoutés à `out` ; un mot coupé par un tiret en fin de ligne est recollé.
fn push_line(out: &mut Vec<Word>, line: &[TextWord], page: i32) {
    for w in line {
        let from = out.len();
        push_word(out, w, page);
        rejoin(out, from);
    }
}

/// Recolle le mot de rang `from` au précédent, s'il en est la fin.
fn rejoin(out: &mut Vec<Word>, from: usize) {
    if from == 0 || from >= out.len() {
        return;
    }
    let (head, next) = (&out[from - 1], &out[from]);
    // PDFium remplace parfois le tiret de coupure par U+0002 (ou U+FFFE), retiré du mot réduit.
    let hidden = head.text.ends_with(['\u{2}', '\u{FFFE}', '\u{00AD}']);
    let cut = hidden || head.key.ends_with('-') && head.key.chars().rev().nth(1).is_some_and(char::is_alphabetic);
    if cut && head.tail.is_none() && next.key.starts_with(char::is_lowercase) && next.page - head.page <= 1 && (next.page != head.page || (next.rect[1] - head.rect[1]).abs() > head.rect[3] * 0.5) {
        let next = out.remove(from);
        let head = &mut out[from - 1];
        head.key = format!("{}{}", head.key.trim_end_matches('-'), next.key);
        head.text = format!("{}{}", head.text.trim_end_matches(['-', '\u{2}', '\u{FFFE}', '\u{00AD}']), next.text);
        head.tail = Some((next.page, next.rect));
    }
}

struct Doc {
    body: Vec<Word>,
    /// En-têtes et pieds de page répétés : première apparition de chacun.
    running: Vec<Word>,
    sizes: Vec<(f32, f32)>,
}

type Lines = Vec<(i32, Vec<Vec<TextWord>>, f32, f32)>;

/// Ligne d'en-tête ou de pied de page réduite à sa forme, les nombres mis à part.
fn shape(line: &[TextWord], h: f32) -> Option<String> {
    let first = line.first()?;
    let mid = first.y + first.h / 2.0;
    let zone = if mid < h * 0.1 { 'h' } else if mid > h * 0.9 { 'b' } else { return None };
    let mut s = String::from(zone);
    let mut digits = false;
    for c in line.iter().flat_map(|w| key_of(&w.t).chars().collect::<Vec<_>>()) {
        if !(c.is_ascii_digit() && digits) {
            s.push(if c.is_ascii_digit() { '#' } else { c });
        }
        digits = c.is_ascii_digit();
    }
    Some(s)
}

fn read(doc: &PdfDocument) -> Result<Lines> {
    let mut out = Vec::new();
    for (i, page) in doc.pages().iter().enumerate() {
        out.push((i as i32, text_layer(&page)?, page.width().value, page.height().value));
    }
    Ok(out)
}

fn count_shapes(lines: &Lines) -> HashMap<String, usize> {
    let mut n: HashMap<String, usize> = HashMap::new();
    for (_, page, _, h) in lines {
        for s in page.iter().filter_map(|l| shape(l, *h)).collect::<HashSet<_>>() {
            *n.entry(s).or_default() += 1;
        }
    }
    n
}

fn split(lines: Lines, repeated: &HashSet<String>) -> Doc {
    let mut d = Doc { body: Vec::new(), running: Vec::new(), sizes: Vec::new() };
    // Pour chaque forme répétée : ses mots à la première apparition, et ceux qui varient ensuite.
    let mut seen: HashMap<String, (usize, Vec<String>)> = HashMap::new();
    let mut varies: HashSet<usize> = HashSet::new();
    for (page, text, w, h) in lines {
        d.sizes.push((w, h));
        for line in &text {
            let Some(s) = shape(line, h).filter(|s| repeated.contains(s)) else {
                push_line(&mut d.body, line, page);
                continue;
            };
            let mut words = Vec::new();
            for w in line {
                push_word(&mut words, w, page);
            }
            match seen.get(&s) {
                Some((from, keys)) => varies.extend(words.iter().zip(keys).enumerate().filter(|(_, (w, k))| w.key != **k).map(|(i, _)| from + i)),
                None => {
                    seen.insert(s, (d.running.len(), words.iter().map(|w| w.key.clone()).collect()));
                    d.running.extend(words);
                }
            }
        }
    }
    // Numéro de page : différent d'une page à l'autre, il ne dit rien d'une version à l'autre.
    for i in varies {
        let key = d.running[i].key.chars().filter(|c| !c.is_ascii_digit()).collect::<String>();
        d.running[i].key = format!("#{key}");
    }
    d
}

/* ------------------------------------------------------------------ alignement */

/// Suite commune : rang dans l'ancienne version, dans la nouvelle, longueur.
type Run = (usize, usize, usize);

/// Plus courte suite de modifications (Myers) ; aucune si elle dépasse `MAX_EDITS`.
fn myers(a: &[u32], b: &[u32]) -> Option<Vec<Run>> {
    let (n, m) = (a.len() as i32, b.len() as i32);
    let max = (n + m).min(MAX_EDITS as i32);
    let off = max + 1;
    let mut v = vec![0i32; (2 * max + 3) as usize];
    let mut trace: Vec<Vec<i32>> = Vec::new();
    let mut end = None;
    'search: for d in 0..=max {
        trace.push(v[(off - d) as usize..=(off + d) as usize].to_vec());
        let mut k = -d;
        while k <= d {
            let i = (off + k) as usize;
            let mut x = if k == -d || (k != d && v[i - 1] < v[i + 1]) { v[i + 1] } else { v[i - 1] + 1 };
            while x < n && x - k < m && a[x as usize] == b[(x - k) as usize] {
                x += 1;
            }
            v[i] = x;
            if x >= n && x - k >= m {
                end = Some(d);
                break 'search;
            }
            k += 2;
        }
    }
    let (mut x, mut y) = (n, m);
    let mut out: Vec<Run> = Vec::new();
    for d in (0..=end?).rev() {
        let row = &trace[d as usize];
        // Valeurs de l'étape précédente, diagonale k entre -d et d.
        let at = |k: i32| if k.abs() <= d { row[(k + d) as usize] } else { 0 };
        let k = x - y;
        let from = if d == 0 { 0 } else if k == -d || (k != d && at(k - 1) < at(k + 1)) { k + 1 } else { k - 1 };
        let (px, py) = if d == 0 { (0, 0) } else { (at(from), at(from) - from) };
        let start = if d == 0 { 0 } else if from == k + 1 { px } else { px + 1 };
        if x > start {
            out.push((start as usize, (start - k) as usize, (x - start) as usize));
        }
        (x, y) = (px, py);
    }
    out.reverse();
    Some(out)
}

/// Groupes de `k` mots présents une seule fois de chaque côté, dans le même ordre des deux côtés.
fn landmarks(a: &[u32], b: &[u32], k: usize) -> Vec<Run> {
    if a.len() < k || b.len() < k {
        return Vec::new();
    }
    let mut at: HashMap<&[u32], (u32, usize, u32, usize)> = HashMap::new();
    for (i, w) in a.windows(k).enumerate() {
        let e = at.entry(w).or_default();
        (e.0, e.1) = (e.0 + 1, i);
    }
    for (j, w) in b.windows(k).enumerate() {
        if let Some(e) = at.get_mut(w) {
            (e.2, e.3) = (e.2 + 1, j);
        }
    }
    let mut both: Vec<(usize, usize)> = at.into_values().filter(|e| e.0 == 1 && e.2 == 1).map(|e| (e.1, e.3)).collect();
    both.sort_unstable();
    increasing(&both).into_iter().map(|(i, j)| (i, j, k)).collect()
}

/// Plus longue suite croissante dans le second rang (le premier est déjà trié).
fn increasing(p: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let mut tails: Vec<usize> = Vec::new();
    let mut prev = vec![usize::MAX; p.len()];
    for i in 0..p.len() {
        let at = tails.partition_point(|&t| p[t].1 < p[i].1);
        if at > 0 {
            prev[i] = tails[at - 1];
        }
        if at == tails.len() { tails.push(i) } else { tails[at] = i }
    }
    let mut out = Vec::new();
    let mut i = tails.last().copied().unwrap_or(usize::MAX);
    while i != usize::MAX {
        out.push(p[i]);
        i = prev[i];
    }
    out.reverse();
    out
}

/// Suites communes de `a` et `b`, dans l'ordre et sans chevauchement.
fn align(a: &[u32], b: &[u32]) -> Vec<Run> {
    let mut out = Vec::new();
    let mut todo = vec![(0, a.len(), 0, b.len())];
    while let Some((mut a0, mut a1, mut b0, mut b1)) = todo.pop() {
        let head = a[a0..a1].iter().zip(&b[b0..b1]).take_while(|(x, y)| x == y).count();
        if head > 0 {
            out.push((a0, b0, head));
            (a0, b0) = (a0 + head, b0 + head);
        }
        let tail = a[a0..a1].iter().rev().zip(b[b0..b1].iter().rev()).take_while(|(x, y)| x == y).count();
        if tail > 0 {
            (a1, b1) = (a1 - tail, b1 - tail);
            out.push((a1, b1, tail));
        }
        if a0 == a1 || b0 == b1 {
            continue;
        }
        let (sa, sb) = (&a[a0..a1], &b[b0..b1]);
        // D'abord les passages uniques : ils montrent la vraie structure (page ajoutée, paragraphe
        // retiré), là où la plus courte suite de modifications pioche des petits mots un peu partout.
        let find = |sizes: &[usize]| sizes.iter().map(|k| landmarks(sa, sb, *k)).find(|m| !m.is_empty());
        let mut marks = find(&[16, 8, 4]);
        if marks.is_none() {
            if sa.len() + sb.len() <= 20_000
                && let Some(runs) = myers(sa, sb)
            {
                out.extend(runs.into_iter().map(|(i, j, n)| (a0 + i, b0 + j, n)));
                continue;
            }
            marks = find(&[2, 1]);
        }
        let marks = marks.unwrap_or_default();
        let (mut i, mut j) = (0usize, 0usize);
        for (x, y, n) in marks {
            // Repères qui se chevauchent : seule la partie nouvelle compte.
            let skip = i.saturating_sub(x).max(j.saturating_sub(y));
            if skip >= n {
                continue;
            }
            let (x, y, n) = (x + skip, y + skip, n - skip);
            out.push((a0 + x, b0 + y, n));
            if x > i || y > j {
                todo.push((a0 + i, a0 + x, b0 + j, b0 + y));
            }
            (i, j) = (x + n, y + n);
        }
        if i > 0 || j > 0 {
            todo.push((a0 + i, a1, b0 + j, b1));
        }
    }
    out.sort_unstable();
    let mut joined: Vec<Run> = Vec::with_capacity(out.len());
    for r in out {
        match joined.last_mut() {
            Some(l) if l.0 + l.2 == r.0 && l.1 + l.2 == r.1 => l.2 += r.2,
            _ => joined.push(r),
        }
    }
    joined
}

fn intern(a: &[Word], b: &[Word]) -> (Vec<u32>, Vec<u32>) {
    let mut ids: HashMap<String, u32> = HashMap::new();
    let mut of = |w: &[Word]| {
        w.iter()
            .map(|w| {
                let n = ids.len() as u32;
                *ids.entry(w.key.clone()).or_insert(n)
            })
            .collect()
    };
    (of(a), of(b))
}

/* ------------------------------------------------------------------ différences */

/// Passage changé : rangs dans l'ancienne version et dans la nouvelle.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Gap {
    a: (usize, usize),
    b: (usize, usize),
}

impl Gap {
    fn size(&self) -> usize {
        (self.a.1 - self.a.0).max(self.b.1 - self.b.0)
    }
}

/// Passages entre les suites communes.
fn between(a: &[Word], b: &[Word], runs: &[Run]) -> Vec<Gap> {
    let mut out: Vec<Gap> = Vec::new();
    let (mut i, mut j) = (0, 0);
    for &(x, y, n) in runs.iter().chain(std::iter::once(&(a.len(), b.len(), 0))) {
        if x > i || y > j {
            out.push(Gap { a: (i, x), b: (j, y) });
        }
        (i, j) = (x + n, y + n);
    }
    out
}

/// Cale les ajouts et les retraits là où ils se lisent le mieux : même alignement, autre découpe.
fn settle(a: &[Word], b: &[Word], runs: &[Run]) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    let (mut i, mut j) = (0, 0);
    for mut g in between(a, b, runs) {
        let s = if g.a.0 == g.a.1 {
            slide(b, g.b, g.b.0 - j)
        } else if g.b.0 == g.b.1 {
            slide(a, g.a, g.a.0 - i)
        } else {
            0
        };
        g = Gap { a: (g.a.0 - s, g.a.1 - s), b: (g.b.0 - s, g.b.1 - s) };
        if g.a.0 > i {
            out.push((i, j, g.a.0 - i));
        }
        (i, j) = (g.a.1, g.b.1);
    }
    if a.len() > i {
        out.push((i, j, a.len() - i));
    }
    out
}

/// Différences à montrer : passages voisins regroupés, coupures de mots écartées.
fn gaps(a: &[Word], b: &[Word], runs: &[Run]) -> Vec<Gap> {
    let out = between(a, b, runs);
    // Phrase réécrite : un petit mot resté pareil au milieu ne la coupe pas en morceaux.
    let mut merged: Vec<Gap> = Vec::new();
    for g in out {
        match merged.last_mut() {
            Some(l) if g.a.0 - l.a.1 <= 2 && l.size().min(g.size()) >= 2 * (g.a.0 - l.a.1) => (l.a.1, l.b.1) = (g.a.1, g.b.1),
            _ => merged.push(g),
        }
    }
    // Mêmes lettres, coupées ou espacées autrement : pas une différence.
    let letters = |w: &[Word]| w.iter().flat_map(|w| w.key.chars()).filter(|c| *c != '-').collect::<String>();
    merged.retain(|g| {
        let (x, y) = (&a[g.a.0..g.a.1], &b[g.b.0..g.b.1]);
        let same = |f: &dyn Fn(&[Word]) -> String| !x.is_empty() && !y.is_empty() && f(x) == f(y);
        let cut = x.iter().chain(y).any(|w| w.tail.is_some());
        !same(&|w| w.iter().map(|w| w.key.as_str()).collect()) && !(cut && same(&letters))
    });
    merged
}

/// Un ajout « B C. B » se lit aussi « C. B B » : recul (au plus `room` mots) qui le fait commencer
/// en haut d'une page, sinon après une fin de phrase, sinon en début de ligne.
fn slide(w: &[Word], (from, to): (usize, usize), room: usize) -> usize {
    let score = |i: usize| match i {
        0 => 3,
        i if w[i - 1].page != w[i].page => 3,
        i if w[i - 1].key.ends_with(['.', '!', '?', ':', ';']) => 2,
        i if (w[i - 1].rect[1] - w[i].rect[1]).abs() > w[i].rect[3] * 0.5 => 1,
        _ => 0,
    };
    let mut best = (score(from), 0);
    for s in 1..=room.min(from) {
        if w[from - s].key != w[to - s].key {
            break;
        }
        if score(from - s) > best.0 {
            best = (score(from - s), s);
        }
    }
    best.1
}

/// Zones d'une suite de mots : un rectangle par ligne.
fn places<'a>(words: impl Iterator<Item = &'a Word>) -> Vec<Place> {
    let mut out: Vec<Place> = Vec::new();
    for (page, r) in words.flat_map(|w| w.parts()) {
        if out.last().is_none_or(|p| p.page != page) {
            out.push(Place { page, rects: Vec::new() });
        }
        let Some(rects) = out.last_mut().map(|p| &mut p.rects) else { continue };
        match rects.last_mut() {
            // Suite de la même ligne, à une espace près (pas la colonne d'à côté).
            Some(l) if (l[1] + l[3] / 2.0 - r[1] - r[3] / 2.0).abs() < l[3].min(r[3]) * 0.5 && r[0] >= l[0] - 1.0 && r[0] - (l[0] + l[2]) < r[3] * 2.5 => {
                let (x1, y1) = ((l[0] + l[2]).max(r[0] + r[2]), (l[1] + l[3]).max(r[1] + r[3]));
                (l[0], l[1]) = (l[0].min(r[0]), l[1].min(r[1]));
                (l[2], l[3]) = (x1 - l[0], y1 - l[1]);
            }
            _ => rects.push(r),
        }
    }
    out
}

fn text_of<'a>(words: impl Iterator<Item = &'a Word>) -> String {
    let mut s = String::new();
    let mut cjk_before = false;
    for w in words {
        let wide = w.text.chars().all(cjk);
        if !s.is_empty() && !(wide && cjk_before) {
            s.push(' ');
        }
        cjk_before = wide;
        s.push_str(&w.text);
        if s.chars().count() > MAX_TEXT {
            s = s.chars().take(MAX_TEXT).collect::<String>() + "…";
            break;
        }
    }
    s
}

/// Endroit d'un passage ; vide : juste après le mot qui précède.
fn spot(w: &[Word], (from, to): (usize, usize)) -> (i32, f32) {
    if from < to { w[from].at() } else { from.checked_sub(1).and_then(|i| w.get(i)).or(w.first()).map_or((0, 0.0), Word::at) }
}

fn changes(a: &[Word], b: &[Word], gaps: &[Gap], lone_a: &HashSet<i32>, lone_b: &HashSet<i32>, repeated: bool) -> Vec<Change> {
    // Passage retiré à un endroit et retrouvé tel quel à un autre.
    let keys = |w: &[Word]| w.iter().map(|w| w.key.clone()).collect::<Vec<_>>();
    let mut gone: HashMap<Vec<String>, Vec<usize>> = HashMap::new();
    for (i, g) in gaps.iter().enumerate().filter(|(_, g)| g.b.0 == g.b.1 && g.a.1 - g.a.0 >= MOVED_WORDS) {
        gone.entry(keys(&a[g.a.0..g.a.1])).or_default().push(i);
    }
    let mut moved: HashMap<usize, usize> = HashMap::new();
    for (i, g) in gaps.iter().enumerate().filter(|(_, g)| g.a.0 == g.a.1 && g.b.1 - g.b.0 >= MOVED_WORDS) {
        if let Some(from) = gone.get_mut(&keys(&b[g.b.0..g.b.1])).and_then(Vec::pop) {
            moved.insert(i, from);
        }
    }
    let taken: HashSet<usize> = moved.values().copied().collect();
    let mut out = Vec::new();
    for (i, g) in gaps.iter().enumerate().filter(|(i, _)| !taken.contains(i)) {
        let span = moved.get(&i).map_or(g.a, |from| gaps[*from].a);
        // Les pages ajoutées ou supprimées en entier ont leur propre ligne.
        let old: Vec<&Word> = a[span.0..span.1].iter().filter(|w| moved.contains_key(&i) || !lone_a.contains(&w.page)).collect();
        let new: Vec<&Word> = b[g.b.0..g.b.1].iter().filter(|w| moved.contains_key(&i) || !lone_b.contains(&w.page)).collect();
        let kind = match (old.is_empty(), new.is_empty()) {
            (true, true) => continue,
            _ if moved.contains_key(&i) => ChangeKind::Moved,
            (true, false) => ChangeKind::Added,
            (false, true) => ChangeKind::Removed,
            _ => ChangeKind::Replaced,
        };
        out.push(Change {
            kind,
            old: places(old.iter().copied()),
            new: places(new.iter().copied()),
            old_text: text_of(old.iter().copied()),
            new_text: text_of(new.iter().copied()),
            old_at: old.first().map_or_else(|| spot(a, (span.0, span.0)), |w| w.at()),
            new_at: new.first().map_or_else(|| spot(b, (g.b.0, g.b.0)), |w| w.at()),
            repeated,
        });
    }
    out
}

/* ------------------------------------------------------------------ pages */

/// Petite image grise de la page, pour reconnaître les pages sans texte.
fn thumb(doc: &PdfDocument, page: i32) -> Option<Vec<f32>> {
    let p = doc.pages().get(page).ok()?;
    let t = paint(&p, 160.0 / p.width().value.max(p.height().value).max(1.0)).ok()?;
    let mut out = vec![(0f32, 0f32); 24 * 24];
    for y in 0..t.height {
        for x in 0..t.width {
            let k = ((y * t.width + x) * 4) as usize;
            let c = &mut out[((y * 24 / t.height) * 24 + x * 24 / t.width) as usize];
            *c = (c.0 + t.rgba[k..k + 3].iter().map(|v| *v as f32).sum::<f32>() / 3.0, c.1 + 1.0);
        }
    }
    Some(out.into_iter().map(|(s, n)| s / n.max(1.0)).collect())
}

/// Pages sans texte commun, entre deux paires sûres : par leur image si leur nombre diffère, sinon
/// dans l'ordre.
fn pair_gap(old: &PdfDocument, new: &PdfDocument, a: Vec<i32>, b: Vec<i32>) -> Vec<(i32, i32)> {
    if a.len() == b.len() || a.is_empty() || b.is_empty() || a.len().max(b.len()) > 300 {
        return a.into_iter().zip(b).collect();
    }
    let (ta, tb): (Vec<_>, Vec<_>) = (a.iter().map(|p| thumb(old, *p)).collect(), b.iter().map(|p| thumb(new, *p)).collect());
    let like = |i: usize, j: usize| match (&ta[i], &tb[j]) {
        (Some(x), Some(y)) => x.iter().zip(y).map(|(x, y)| (x - y).abs()).sum::<f32>() / (x.len() as f32) < 4.0,
        _ => false,
    };
    // Plus longue suite commune de pages semblables.
    let (n, m) = (a.len(), b.len());
    let mut best = vec![vec![0u16; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            best[i][j] = if like(i, j) { best[i + 1][j + 1] + 1 } else { best[i + 1][j].max(best[i][j + 1]) };
        }
    }
    let (mut i, mut j, mut out) = (0, 0, Vec::new());
    let (mut wait_a, mut wait_b) = (Vec::new(), Vec::new());
    while i < n || j < m {
        if i < n && j < m && like(i, j) && best[i][j] == best[i + 1][j + 1] + 1 {
            out.extend(wait_a.drain(..).zip(wait_b.drain(..)));
            out.push((a[i], b[j]));
            (i, j) = (i + 1, j + 1);
        } else if j >= m || (i < n && best[i + 1][j] >= best[i][j + 1]) {
            wait_a.push(a[i]);
            i += 1;
        } else {
            wait_b.push(b[j]);
            j += 1;
        }
    }
    out.extend(wait_a.into_iter().zip(wait_b));
    out
}

/// Compare le texte de deux documents.
pub fn texts(old: &PdfDocument, new: &PdfDocument) -> Result<Texts> {
    let (la, lb) = (read(old)?, read(new)?);
    let (na, nb) = (count_shapes(&la), count_shapes(&lb));
    let repeated: HashSet<String> = na.into_iter().chain(nb).filter(|(_, n)| *n >= 3).map(|(s, _)| s).collect();
    let (a, b) = (split(la, &repeated), split(lb, &repeated));

    let (ka, kb) = intern(&a.body, &b.body);
    let runs = settle(&a.body, &b.body, &align(&ka, &kb));
    let same: usize = runs.iter().map(|r| r.2).sum();

    // Pages qui partagent le plus de mots, dans le même ordre.
    let mut shared: HashMap<(i32, i32), usize> = HashMap::new();
    let (mut some_a, mut some_b) = (HashSet::new(), HashSet::new());
    for &(i, j, n) in &runs {
        for k in 0..n {
            let (p, q) = (a.body[i + k].page, b.body[j + k].page);
            *shared.entry((p, q)).or_default() += 1;
            some_a.insert(p);
            some_b.insert(q);
        }
    }
    let mut best_a: HashMap<i32, (usize, i32)> = HashMap::new();
    let mut best_b: HashMap<i32, (usize, i32)> = HashMap::new();
    for (&(p, q), &n) in &shared {
        let e = best_a.entry(p).or_insert((n, q));
        *e = (*e).max((n, q));
        let e = best_b.entry(q).or_insert((n, p));
        *e = (*e).max((n, p));
    }
    let mut sure: Vec<(usize, usize)> = best_a.iter().filter(|(p, (_, q))| best_b.get(q).is_some_and(|x| x.1 == **p)).map(|(p, (_, q))| (*p as usize, *q as usize)).collect();
    sure.sort_unstable();
    let mut sure: Vec<(i32, i32)> = increasing(&sure).into_iter().map(|(p, q)| (p as i32, q as i32)).collect();
    sure.push((a.sizes.len() as i32, b.sizes.len() as i32));
    let mut pairs: Vec<(i32, i32)> = Vec::new();
    let (mut p, mut q) = (0, 0);
    for (x, y) in sure {
        // Entre deux paires : seulement des pages dont le texte n'est nulle part ailleurs.
        let free_a: Vec<i32> = (p..x).filter(|p| !some_a.contains(p)).collect();
        let free_b: Vec<i32> = (q..y).filter(|q| !some_b.contains(q)).collect();
        pairs.extend(pair_gap(old, new, free_a, free_b));
        if x < a.sizes.len() as i32 {
            pairs.push((x, y));
        }
        (p, q) = (x + 1, y + 1);
    }
    let (in_a, in_b): (HashSet<i32>, HashSet<i32>) = pairs.iter().copied().unzip();
    let lone_a: HashSet<i32> = (0..a.sizes.len() as i32).filter(|p| !in_a.contains(p) && !some_a.contains(p)).collect();
    let lone_b: HashSet<i32> = (0..b.sizes.len() as i32).filter(|p| !in_b.contains(p) && !some_b.contains(p)).collect();

    let mut list = changes(&a.body, &b.body, &gaps(&a.body, &b.body, &runs), &lone_a, &lone_b, false);
    let (ra, rb) = intern(&a.running, &b.running);
    list.extend(changes(&a.running, &b.running, &gaps(&a.running, &b.running, &settle(&a.running, &b.running, &align(&ra, &rb))), &HashSet::new(), &HashSet::new(), true));
    // De l'autre côté : le bas de la page qui précède.
    let beside = |page: i32, new_side: bool| {
        let near = pairs.iter().map(|&(p, q)| if new_side { (q, p) } else { (p, q) }).filter(|(p, _)| *p < page).max();
        let sizes = if new_side { &a.sizes } else { &b.sizes };
        near.map_or((0, 0.0), |(_, p)| (p, sizes[p as usize].1))
    };
    let whole = |p: i32, s: &[(f32, f32)]| vec![Place { page: p, rects: vec![[0.0, 0.0, s[p as usize].0, s[p as usize].1]] }];
    for &p in &lone_a {
        list.push(Change { kind: ChangeKind::PageRemoved, old: whole(p, &a.sizes), new: Vec::new(), old_text: text_of(a.body.iter().filter(|w| w.page == p)), new_text: String::new(), old_at: (p, 0.0), new_at: beside(p, false), repeated: false });
    }
    for &p in &lone_b {
        list.push(Change { kind: ChangeKind::PageAdded, old: Vec::new(), new: whole(p, &b.sizes), old_text: String::new(), new_text: text_of(b.body.iter().filter(|w| w.page == p)), old_at: beside(p, true), new_at: (p, 0.0), repeated: false });
    }
    list.sort_by(|x, y| x.new_at.0.cmp(&y.new_at.0).then(x.new_at.1.total_cmp(&y.new_at.1)).then(x.old_at.0.cmp(&y.old_at.0)).then(x.old_at.1.total_cmp(&y.old_at.1)));

    // Repères de défilement : environ tous les 60 points, toujours en avançant des deux côtés.
    let mut marks: Vec<(i32, f32, i32, f32)> = pairs.iter().map(|&(p, q)| (p, 0.0, q, 0.0)).collect();
    for &(i, j, n) in &runs {
        let mut last = (-1, 0.0);
        for k in 0..n {
            let at = a.body[i + k].at();
            if at.0 != last.0 || at.1 - last.1 > 60.0 {
                let to = b.body[j + k].at();
                marks.push((at.0, at.1, to.0, to.1));
                last = at;
            }
        }
    }
    marks.sort_by(|x, y| x.0.cmp(&y.0).then(x.1.total_cmp(&y.1)));
    let mut anchors: Vec<(i32, f32, i32, f32)> = Vec::new();
    for m in marks {
        if anchors.last().is_none_or(|l| (m.0 > l.0 || m.1 > l.1) && (m.2 > l.2 || (m.2 == l.2 && m.3 > l.3))) {
            anchors.push(m);
        }
    }

    let mut all: Vec<(Option<i32>, Option<i32>)> = pairs.iter().map(|&(p, q)| (Some(p), Some(q))).collect();
    all.extend((0..a.sizes.len() as i32).filter(|p| !in_a.contains(p) && !lone_a.contains(p)).map(|p| (Some(p), None)));
    all.extend((0..b.sizes.len() as i32).filter(|p| !in_b.contains(p) && !lone_b.contains(p)).map(|p| (None, Some(p))));
    Ok(Texts { changes: list, pairs: all, anchors, old_words: a.body.len(), new_words: b.body.len(), same_words: same })
}

/* ------------------------------------------------------------------ aspect */

/// Image d'une page, reconnue par ses données.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Picture {
    pub id: String,
    pub page: i32,
    pub rect: [f32; 4],
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Looks {
    pub changes: Vec<Change>,
    /// Faux : le texte a glissé, seules les polices et les images sont comparées.
    pub checked: bool,
    /// Images des pages non superposables, à rapprocher sur tout le document.
    pub old_pictures: Vec<Picture>,
    pub new_pictures: Vec<Picture>,
}

/// Page sans ses commentaires, champs remplis compris.
fn paint(page: &PdfPage, scale: f32) -> Result<crate::Tile> {
    let (w, h) = ((page.width().value * scale).ceil().max(1.0) as i32, (page.height().value * scale).ceil().max(1.0) as i32);
    let mut bitmap = PdfBitmap::empty(w, h, PdfBitmapFormat::BGRA).map_err(|e| anyhow::anyhow!("{e:?}"))?;
    let config = PdfRenderConfig::new().scale_page_by_factor(scale).set_clear_color(PdfColor::WHITE).render_form_data(true).render_annotations(false);
    page.render_into_bitmap_with_config(&mut bitmap, &config).map_err(|e| anyhow::anyhow!("{e:?}"))?;
    Ok(crate::Tile { width: w, height: h, rgba: bitmap.as_raw_bytes() })
}

fn pictures(page: &PdfPage, index: i32) -> Vec<Picture> {
    fn walk(b: &dyn PdfiumLibraryBindings, o: FPDF_PAGEOBJECT, parent: &Matrix, frame: &Frame, page: i32, depth: u32, out: &mut Vec<Picture>) {
        let mut f = FS_MATRIX { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 0.0, f: 0.0 };
        unsafe { b.FPDFPageObj_GetMatrix(o, &mut f) };
        let m = mul(&[f.a as f64, f.b as f64, f.c as f64, f.d as f64, f.e as f64, f.f as f64], parent);
        match unsafe { b.FPDFPageObj_GetType(o) } {
            5 if depth < 6 => {
                for i in 0..unsafe { b.FPDFFormObj_CountObjects(o) } {
                    let child = unsafe { b.FPDFFormObj_GetObject(o, i as _) };
                    if !child.is_null() {
                        walk(b, child, &m, frame, page, depth + 1, out);
                    }
                }
            }
            3 => {
                let len = unsafe { b.FPDFImageObj_GetImageDataRaw(o, std::ptr::null_mut(), 0) };
                let mut data = vec![0u8; len as usize];
                unsafe { b.FPDFImageObj_GetImageDataRaw(o, data.as_mut_ptr() as *mut _, len) };
                let mut h = std::collections::hash_map::DefaultHasher::new();
                data.hash(&mut h);
                let p = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)].map(|(x, y)| content::point(&m, x, y));
                let (l, r) = p.iter().fold((f64::MAX, f64::MIN), |(l, r), p| (l.min(p.0), r.max(p.0)));
                let (bt, t) = p.iter().fold((f64::MAX, f64::MIN), |(l, r), p| (l.min(p.1), r.max(p.1)));
                let rect = frame.rect_to_top(l as f32, bt as f32, r as f32, t as f32);
                // Puces et filets dessinés par une minuscule image : sans intérêt ici.
                if rect[2].min(rect[3]) >= 8.0 {
                    out.push(Picture { id: format!("{len:x}-{:x}", h.finish()), page, rect });
                }
            }
            _ => {}
        }
    }
    let (b, frame, mut out) = (raw_bindings(), Frame::of(page), Vec::new());
    let h = page.raw_handle();
    for i in 0..unsafe { b.FPDFPage_CountObjects(h) } {
        let o = unsafe { b.FPDFPage_GetObject(h, i) };
        if !o.is_null() {
            walk(b, o, &content::IDENTITY, &frame, index, 0, &mut out);
        }
    }
    out
}

fn page_words(page: &PdfPage, index: i32) -> Result<Vec<Word>> {
    let mut out = Vec::new();
    for line in text_layer(page)? {
        push_line(&mut out, &line, index);
    }
    Ok(out)
}

fn median(mut v: Vec<f32>) -> f32 {
    v.sort_by(f32::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(0.0)
}

/// Compare l'aspect de deux pages qui se correspondent (ou relève les images d'une page seule).
pub fn look(old: &PdfDocument, new: &PdfDocument, old_page: Option<i32>, new_page: Option<i32>) -> Result<Looks> {
    fn open<'a>(d: &'a PdfDocument, p: Option<i32>) -> Result<Option<PdfPage<'a>>> {
        p.map(|p| d.pages().get(p).map_err(|e| anyhow::anyhow!("{e:?}"))).transpose()
    }
    let (pa, pb) = (open(old, old_page)?, open(new, new_page)?);
    let (Some(pa), Some(pb), Some(ia), Some(ib)) = (&pa, &pb, old_page, new_page) else {
        return Ok(Looks {
            old_pictures: pa.zip(old_page).map(|(p, i)| pictures(&p, i)).unwrap_or_default(),
            new_pictures: pb.zip(new_page).map(|(p, i)| pictures(&p, i)).unwrap_or_default(),
            ..Default::default()
        });
    };
    let (a, b) = (page_words(pa, ia)?, page_words(pb, ib)?);
    let (ka, kb) = intern(&a, &b);
    let same: Vec<(usize, usize)> = align(&ka, &kb).into_iter().flat_map(|(i, j, n)| (0..n).map(move |k| (i + k, j + k))).collect();

    // Police ou taille : même mot, autre largeur ou autre hauteur.
    let differs = |x: f32, y: f32| (x - y).abs() > 1.0 && (x / y.max(0.1) - 1.0).abs() > 0.05;
    let restyled: Vec<(usize, usize)> =
        same.iter().copied().filter(|&(i, j)| a[i].tail.is_none() && b[j].tail.is_none() && (differs(a[i].rect[2], b[j].rect[2]) || differs(a[i].rect[3], b[j].rect[3]))).collect();
    let mut changes = Vec::new();
    let style = |x: &[(usize, usize)]| {
        let (old, new) = (x.iter().map(|p| &a[p.0]), x.iter().map(|p| &b[p.1]));
        Change {
            kind: ChangeKind::Format,
            old: places(old.clone()),
            new: places(new.clone()),
            old_text: text_of(old),
            new_text: text_of(new),
            old_at: a[x[0].0].at(),
            new_at: b[x[0].1].at(),
            repeated: false,
        }
    };
    if restyled.len() * 2 > same.len() && restyled.len() > 8 {
        changes.push(style(&restyled));
    } else {
        changes.extend(restyled.chunk_by(|p, q| q.0 - p.0 <= 2 && q.1 - p.1 <= 2).map(style));
    }

    // Décalage commun à presque tous les mots : les deux pages se superposent.
    let shift = |k: usize| median(same.iter().map(|&(i, j)| b[j].rect[k] - a[i].rect[k]).collect());
    let (dx, dy) = if same.len() >= 5 { (shift(0), shift(1)) } else { (0.0, 0.0) };
    let still = |&(i, j): &(usize, usize)| (b[j].rect[0] - a[i].rect[0] - dx).abs() <= 1.0 && (b[j].rect[1] - a[i].rect[1] - dy).abs() <= 1.0;
    let steady: Vec<(usize, usize)> = same.iter().copied().filter(still).collect();
    let size = |p: &PdfPage| (p.width().value, p.height().value);
    let ((wa, ha), (wb, hb)) = (size(pa), size(pb));
    let fits = (wa - wb).abs() < 2.0 && (ha - hb).abs() < 2.0;
    // Presque aucun mot commun alors qu'il y a du texte : rien à superposer.
    let rewritten = same.len() < 5 && a.len().max(b.len()) >= 20;
    if !fits || rewritten || steady.len() * 10 < same.len() * 7 {
        return Ok(Looks { changes, checked: false, old_pictures: pictures(pa, ia), new_pictures: pictures(pb, ib) });
    }

    // Mots ajoutés, retirés ou décalés : déjà dits, ou sans intérêt ici.
    let (keep_a, keep_b): (HashSet<usize>, HashSet<usize>) = steady.iter().filter(|p| !restyled.contains(p)).copied().unzip();
    let mut hide: Vec<[f32; 4]> = Vec::new();
    for w in a.iter().enumerate().filter(|(i, _)| !keep_a.contains(i)).map(|(_, w)| w) {
        hide.extend(w.parts().map(|(_, r)| [r[0] + dx, r[1] + dy, r[2], r[3]]));
    }
    hide.extend(b.iter().enumerate().filter(|(j, _)| !keep_b.contains(j)).flat_map(|(_, w)| w.parts().map(|(_, r)| r)));
    // Plan géant : moins de détail plutôt que des gigaoctets d'image.
    let scale = SCALE.min((MAX_PIXELS / (wb * hb).max(1.0)).sqrt());
    let (ta, tb) = (paint(pa, scale)?, paint(pb, scale)?);
    let regions = if ta.rgba == tb.rgba { Vec::new() } else { differences(&ta, &tb, scale, (dx, dy), &hide) };
    let area: f32 = regions.iter().map(|r| r[2] * r[3]).sum();
    let regions = if regions.len() > 40 || area > wb * hb * 0.5 { vec![[0.0, 0.0, wb, hb]] } else { regions };
    changes.extend(regions.into_iter().map(|r| {
        let o = if r[2] >= wb { r } else { [r[0] - dx, r[1] - dy, r[2], r[3]] };
        Change {
            kind: ChangeKind::Look,
            old: vec![Place { page: ia, rects: vec![o] }],
            new: vec![Place { page: ib, rects: vec![r] }],
            old_text: String::new(),
            new_text: String::new(),
            old_at: (ia, o[1].max(0.0)),
            new_at: (ib, r[1]),
            repeated: false,
        }
    }));
    Ok(Looks { changes, checked: true, ..Default::default() })
}

/// Moyenne de chaque pixel avec ses voisins.
fn blur(t: &crate::Tile) -> crate::Tile {
    let (w, h) = (t.width as usize, t.height as usize);
    let mut rgba = vec![255u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            for c in 0..3 {
                let (mut sum, mut n) = (0u32, 0u32);
                for v in y.saturating_sub(1)..(y + 2).min(h) {
                    for u in x.saturating_sub(1)..(x + 2).min(w) {
                        (sum, n) = (sum + t.rgba[(v * w + u) * 4 + c] as u32, n + 1);
                    }
                }
                rgba[(y * w + x) * 4 + c] = (sum / n) as u8;
            }
        }
    }
    crate::Tile { width: t.width, height: t.height, rgba }
}

/// Pixels par point.
const SCALE: f32 = 1.5;
/// Pixels d'une page comparée, au plus.
const MAX_PIXELS: f32 = 12e6;
/// Côté d'une case de comparaison, en pixels.
const CELL: i32 = 6;

/// Zones de `b` qui ne ressemblent pas à `a` décalé de `shift` points ; `hide` : zones à ignorer.
fn differences(a: &crate::Tile, b: &crate::Tile, scale: f32, shift: (f32, f32), hide: &[[f32; 4]]) -> Vec<[f32; 4]> {
    let (sx, sy) = ((shift.0 * scale).round() as i32, (shift.1 * scale).round() as i32);
    let (w, h) = (b.width, b.height);
    let mut hidden = vec![false; (w * h) as usize];
    for r in hide {
        let pad = 2.5;
        let (x0, y0) = (((r[0] - pad) * scale).max(0.0) as i32, ((r[1] - pad) * scale).max(0.0) as i32);
        let (x1, y1) = ((((r[0] + r[2] + pad) * scale) as i32).min(w), (((r[1] + r[3] + pad) * scale) as i32).min(h));
        for y in y0..y1 {
            for x in x0..x1 {
                hidden[(y * w + x) as usize] = true;
            }
        }
    }
    // Décalage d'une fraction de pixel : les bords lissés ne tombent pas pareil, on adoucit les deux.
    let split = |v: f32| (v * scale - (v * scale).round()).abs() > 0.05;
    let soft = split(shift.0) || split(shift.1);
    let blurred = soft.then(|| (blur(a), blur(b)));
    let (a, b) = blurred.as_ref().map_or((a, b), |(x, y)| (x, y));
    let limit = if soft { 48 } else { 40 };
    const PAPER: [u8; 3] = [255; 3];
    fn at(t: &crate::Tile, x: i32, y: i32) -> [u8; 3] {
        if x < 0 || y < 0 || x >= t.width || y >= t.height {
            return PAPER;
        }
        let k = ((y * t.width + x) * 4) as usize;
        [t.rgba[k], t.rgba[k + 1], t.rgba[k + 2]]
    }
    let far = |p: [u8; 3], q: [u8; 3]| p.iter().zip(q).map(|(a, b)| a.abs_diff(b)).max().unwrap_or(0);
    // Le texte a pu glisser autour d'un logo ou d'un cadre resté en place : les deux sont acceptés.
    let shifts = [(sx, sy), (0, 0)];
    let shifts = &shifts[..if (sx, sy) == (0, 0) { 1 } else { 2 }];
    // Lissage des bords : un pixel ne diffère que s'il ne ressemble à aucun de ses voisins d'en face.
    let odd = |p: [u8; 3], t: &crate::Tile, x: i32, y: i32| (-1..=1).all(|v| (-1..=1).all(|u| far(p, at(t, x + u, y + v)) > limit));
    let (cols, lines) = (w / CELL + 1, h / CELL + 1);
    let mut count = vec![0u16; (cols * lines) as usize];
    for y in 0..h {
        for x in 0..w {
            if hidden[(y * w + x) as usize] {
                continue;
            }
            let (p, q) = (at(a, x - sx, y - sy), at(b, x, y));
            if far(p, q) <= limit {
                continue;
            }
            let (ax, ay) = (x - sx, y - sy);
            if shifts.iter().all(|s| odd(p, b, ax + s.0, ay + s.1)) || shifts.iter().all(|s| odd(q, a, x - s.0, y - s.1)) {
                count[((y / CELL) * cols + x / CELL) as usize] += 1;
            }
        }
    }
    // Cases voisines réunies (à deux cases près).
    let mut left: Vec<bool> = count.iter().map(|n| *n >= 3).collect();
    let mut out = Vec::new();
    for s in 0..left.len() {
        if !left[s] {
            continue;
        }
        left[s] = false;
        let (mut todo, mut cells, mut pixels) = (vec![s as i32], Vec::new(), 0u32);
        while let Some(c) = todo.pop() {
            let (x, y) = (c % cols, c / cols);
            cells.push((x, y));
            pixels += count[c as usize] as u32;
            for v in (y - 2).max(0)..=(y + 2).min(lines - 1) {
                for u in (x - 2).max(0)..=(x + 2).min(cols - 1) {
                    let n = (v * cols + u) as usize;
                    if left[n] {
                        left[n] = false;
                        todo.push(n as i32);
                    }
                }
            }
        }
        if pixels < 8 {
            continue;
        }
        let (x0, y0) = cells.iter().fold((i32::MAX, i32::MAX), |m, c| (m.0.min(c.0), m.1.min(c.1)));
        let (x1, y1) = cells.iter().fold((0, 0), |m, c| (m.0.max(c.0), m.1.max(c.1)));
        let r = [x0 * CELL, y0 * CELL, ((x1 + 1) * CELL).min(w), ((y1 + 1) * CELL).min(h)].map(|v| v as f32 / scale);
        out.push([r[0], r[1], r[2] - r[0], r[3] - r[1]]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Les suites trouvées sont communes, ordonnées et sans chevauchement.
    fn check(a: &[u32], b: &[u32]) -> usize {
        let (mut i, mut j, mut n) = (0, 0, 0);
        for (x, y, k) in align(a, b) {
            assert!(x >= i && y >= j && k > 0, "{x} {y} {k}");
            assert_eq!(a[x..x + k], b[y..y + k]);
            (i, j, n) = (x + k, y + k, n + k);
        }
        n
    }

    #[test]
    fn alignment_is_exact_on_random_edits() {
        let mut seed = 7u64;
        let mut rnd = |n: u64| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) % n
        };
        for round in 0..300 {
            let a: Vec<u32> = (0..rnd(60)).map(|_| rnd(8) as u32).collect();
            let mut b = a.clone();
            for _ in 0..rnd(8) {
                let at = rnd(b.len() as u64 + 1) as usize;
                if round % 2 == 0 || b.is_empty() || at == b.len() { b.insert(at, rnd(8) as u32) } else { b.remove(at); }
            }
            // Référence : plus longue suite commune, calculée simplement.
            let mut t = vec![vec![0usize; b.len() + 1]; a.len() + 1];
            for i in (0..a.len()).rev() {
                for j in (0..b.len()).rev() {
                    t[i][j] = if a[i] == b[j] { t[i + 1][j + 1] + 1 } else { t[i + 1][j].max(t[i][j + 1]) };
                }
            }
            check(&a, &b);
            assert_eq!(myers(&a, &b).map(|r| r.iter().map(|r| r.2).sum()), Some(t[0][0]), "{a:?} {b:?}");
        }
    }

    /// Très gros documents, puis documents sans rapport : rapide, sans épuiser la mémoire.
    #[test]
    fn alignment_scales() {
        let a: Vec<u32> = (0..400_000u32).map(|i| i.wrapping_mul(2654435761) % 5000).collect();
        let mut b = a.clone();
        b.splice(1000..1200, 0..50);
        b.splice(300_000..300_000, 9000..19_000);
        let t = std::time::Instant::now();
        let n = check(&a, &b);
        assert!(n >= 399_700, "{n}");
        let c: Vec<u32> = (0..300_000u32).map(|i| i.wrapping_mul(40503) % 4999).collect();
        check(&a, &c);
        assert!(t.elapsed().as_secs() < 30, "{:?}", t.elapsed());
    }
}
