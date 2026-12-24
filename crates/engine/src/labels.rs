//! Phase 2, « Numéroter les pages » : les numéros affichés par les lecteurs PDF (/PageLabels), par
//! exemple i, ii, iii pour les pages de garde puis 1, 2, 3. Rien n'est imprimé sur les pages.

use std::collections::HashMap;

use anyhow::{Context, Result, bail};
use lopdf::{Dictionary, Document, Object};
use pdfium_render::prelude::*;
use serde::{Deserialize, Serialize};

use crate::outline::text_string;
use crate::pages::PageMap;
use crate::raw_bindings;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Style {
    Decimal,
    RomanUpper,
    RomanLower,
    LettersUpper,
    LettersLower,
    /// Pas de numéro : le préfixe seul.
    None,
}

/// Suite de pages numérotées à la file, à partir de la page `start` (index).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    pub start: i32,
    pub style: Style,
    pub prefix: String,
    pub first: i64,
}

/// Numérotation demandée pour des pages (index).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Numbering {
    pub pages: Vec<i32>,
    pub style: Style,
    pub prefix: String,
    pub first: i64,
    /// Les pages qui suivent repartent à 1 (jusqu'à la suite suivante).
    pub restart: bool,
}

/// Plus grand numéro accepté : un chiffre romain de 100 000 aurait cent lettres.
const MAX_FIRST: i64 = 99_999;
const MAX_PREFIX: usize = 40;
const MAX_DEPTH: usize = 24;

/// Numéro affiché de chaque page ; None si le document n'en a pas ou s'ils valent 1, 2, 3…
pub fn shown(doc: &PdfDocument) -> Option<Vec<String>> {
    let (b, h) = (raw_bindings(), doc.raw_handle());
    let mut out = Vec::new();
    for i in 0..doc.pages().len() {
        let size = unsafe { b.FPDF_GetPageLabel(h, i, std::ptr::null_mut(), 0) };
        if size < 2 {
            // Aucune numérotation dans le document.
            return None;
        }
        let mut buf = vec![0u16; (size as usize / 2).min(4096)];
        unsafe { b.FPDF_GetPageLabel(h, i, buf.as_mut_ptr() as *mut _, (buf.len() * 2) as _) };
        let end = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
        out.push(String::from_utf16_lossy(&buf[..end]).chars().filter(|c| !c.is_control()).collect::<String>());
    }
    out.iter().enumerate().any(|(i, l)| *l != (i + 1).to_string()).then_some(out)
}

fn resolve<'a>(doc: &'a Document, o: &'a Object) -> &'a Object {
    doc.dereference(o).map(|(_, o)| o).unwrap_or(o)
}

fn section(doc: &Document, start: i64, o: &Object) -> Option<Section> {
    let d = resolve(doc, o).as_dict().ok()?;
    let get = |k: &[u8]| d.get(k).ok().map(|o| resolve(doc, o));
    let style = match get(b"S").and_then(|o| o.as_name().ok()) {
        Some(b"D") => Style::Decimal,
        Some(b"R") => Style::RomanUpper,
        Some(b"r") => Style::RomanLower,
        Some(b"A") => Style::LettersUpper,
        Some(b"a") => Style::LettersLower,
        _ => Style::None,
    };
    let prefix = get(b"P").and_then(|o| lopdf::decode_text_string(o).ok()).unwrap_or_default();
    let first = get(b"St").and_then(|o| o.as_i64().ok()).unwrap_or(1).max(1);
    Some(Section { start: i32::try_from(start).ok()?, style, prefix, first })
}

fn collect(doc: &Document, node: &Object, depth: usize, out: &mut Vec<Section>) {
    let Ok(d) = resolve(doc, node).as_dict() else { return };
    let list = |k: &[u8]| d.get(k).ok().and_then(|o| resolve(doc, o).as_array().ok());
    for pair in list(b"Nums").into_iter().flat_map(|l| l.as_chunks::<2>().0) {
        if let Some(s) = resolve(doc, &pair[0]).as_i64().ok().and_then(|i| section(doc, i, &pair[1])) {
            out.push(s);
        }
    }
    if depth < MAX_DEPTH {
        for kid in list(b"Kids").into_iter().flatten() {
            collect(doc, kid, depth + 1, out);
        }
    }
}

fn read(doc: &Document, count: i32) -> Vec<Section> {
    let mut out = Vec::new();
    if let Ok(root) = doc.catalog().and_then(|c| c.get(b"PageLabels")) {
        collect(doc, root, 0, &mut out);
    }
    out.retain(|s| (0..count).contains(&s.start));
    out.sort_by_key(|s| s.start);
    out.dedup_by_key(|s| s.start);
    // Des pages sans numérotation avant la première suite : 1, 2, 3…
    if out.first().is_none_or(|s| s.start > 0) {
        out.insert(0, Section { start: 0, style: Style::Decimal, prefix: String::new(), first: 1 });
    }
    out
}

/// Suite et numéro de chaque page.
fn spread(list: &[Section], count: i32) -> Vec<(usize, i64)> {
    let mut at = 0;
    (0..count)
        .map(|p| {
            while list.get(at + 1).is_some_and(|s| s.start <= p) {
                at += 1;
            }
            (at, list[at].first + (p - list[at].start) as i64)
        })
        .collect()
}

/// Une page numérotée : style, préfixe, numéro.
type Mark = (Style, String, i64);

/// Suites les plus longues qui donnent ces numéros.
fn gather(marks: &[Mark]) -> Vec<Section> {
    let mut out: Vec<Section> = Vec::new();
    for (i, (style, prefix, n)) in marks.iter().enumerate() {
        let follows = out.last().is_some_and(|s| s.style == *style && s.prefix == *prefix && (*style == Style::None || s.first + (i as i64 - s.start as i64) == *n));
        if !follows {
            out.push(Section { start: i as i32, style: *style, prefix: prefix.clone(), first: *n });
        }
    }
    out
}

fn write(doc: &mut Document, list: &[Section]) -> Result<()> {
    let usual = matches!(list, [s] if s.style == Style::Decimal && s.prefix.is_empty() && s.first == 1);
    if usual {
        doc.catalog_mut()?.remove(b"PageLabels");
        return Ok(());
    }
    let mut nums = Vec::new();
    for s in list {
        let mut d = Dictionary::new();
        let style: Option<&[u8]> = match s.style {
            Style::Decimal => Some(b"D"),
            Style::RomanUpper => Some(b"R"),
            Style::RomanLower => Some(b"r"),
            Style::LettersUpper => Some(b"A"),
            Style::LettersLower => Some(b"a"),
            Style::None => None,
        };
        if let Some(n) = style {
            d.set("S", Object::Name(n.to_vec()));
        }
        if !s.prefix.is_empty() {
            d.set("P", text_string(&s.prefix));
        }
        if s.first != 1 {
            d.set("St", Object::Integer(s.first));
        }
        nums.push(Object::Integer(s.start as i64));
        nums.push(Object::Dictionary(d));
    }
    let mut tree = Dictionary::new();
    tree.set("Nums", Object::Array(nums));
    let id = doc.add_object(Object::Dictionary(tree));
    doc.catalog_mut()?.set("PageLabels", Object::Reference(id));
    Ok(())
}

fn load(plain: &[u8]) -> Result<(Document, i32)> {
    let doc = Document::load_mem(plain).context("lecture du document")?;
    if doc.is_encrypted() {
        bail!("encrypted");
    }
    let count = doc.get_pages().len() as i32;
    Ok((doc, count))
}

fn save(mut doc: Document) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    doc.save_to(&mut out)?;
    Ok(out)
}

/// Numérote des pages d'un PDF en clair ; None : retour à 1, 2, 3… pour tout le document.
pub fn number(plain: &[u8], wanted: Option<&Numbering>) -> Result<Vec<u8>> {
    let (mut doc, count) = load(plain)?;
    let Some(w) = wanted else {
        doc.catalog_mut()?.remove(b"PageLabels");
        return save(doc);
    };
    let mut pages = w.pages.clone();
    pages.sort_unstable();
    pages.dedup();
    if pages.is_empty() || pages.iter().any(|p| !(0..count).contains(p)) {
        bail!("bad_page");
    }
    if !(1..=MAX_FIRST).contains(&w.first) || w.prefix.chars().count() > MAX_PREFIX || w.prefix.chars().any(char::is_control) {
        bail!("bad_label");
    }
    let list = read(&doc, count);
    let ids = spread(&list, count);
    let mut marks: Vec<Mark> = ids.iter().map(|(s, n)| (list[*s].style, list[*s].prefix.clone(), *n)).collect();
    for (k, p) in pages.iter().enumerate() {
        marks[*p as usize] = (w.style, w.prefix.clone(), w.first + k as i64);
    }
    let last = *pages.last().unwrap() as usize;
    if w.restart && last + 1 < count as usize {
        // Jusqu'à la prochaine suite, telle qu'elle était.
        for (k, p) in (last + 1..count as usize).take_while(|p| ids[*p].0 == ids[last + 1].0).enumerate() {
            marks[p].2 = 1 + k as i64;
        }
    }
    write(&mut doc, &gather(&marks))?;
    save(doc)
}

/// Après une opération sur les pages, chaque suite garde ses pages et se renumérote à la file ; une
/// page ajoutée prend la suite de la précédente. `before` : numérotation lue par `sections` avant
/// l'opération ; `plain` : document après elle.
pub fn follow(plain: &[u8], before: &[Section], map: &PageMap) -> Result<Vec<u8>> {
    let (mut doc, count) = load(plain)?;
    let old = spread(before, map.len() as i32);
    let mut from: Vec<Option<usize>> = vec![None; count as usize];
    for (o, n) in map.iter().enumerate() {
        if let Some(slot) = n.and_then(|n| from.get_mut(n as usize)) {
            *slot = Some(old[o].0);
        }
    }
    let mut current = from.iter().flatten().next().copied().unwrap_or(0);
    let mut next: HashMap<usize, i64> = HashMap::new();
    let marks: Vec<Mark> = from
        .iter()
        .map(|f| {
            current = f.unwrap_or(current);
            let s = &before[current];
            let n = next.entry(current).or_insert(s.first);
            *n += 1;
            (s.style, s.prefix.clone(), *n - 1)
        })
        .collect();
    write(&mut doc, &gather(&marks))?;
    save(doc)
}

/// Suites de numéros d'un PDF en clair (toujours au moins une).
pub fn sections(plain: &[u8]) -> Result<Vec<Section>> {
    let (doc, count) = load(plain)?;
    Ok(read(&doc, count))
}
