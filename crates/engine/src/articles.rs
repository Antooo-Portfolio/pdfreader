//! Phase 2, « Articles » : fils de lecture. Un article est une suite de cadres, sur une ou plusieurs pages, à lire
//! dans l'ordre (les colonnes d'un journal). Dans le PDF : /Threads, puis une boucle de /Bead citée aussi par les pages.
//!
//! PDFium ne sait ni les lire ni les écrire : lopdf, sur une copie en clair que l'hôte relit ensuite, comme les liens.

use std::collections::{HashMap, HashSet};

use anyhow::{Context, Result, bail};
use lopdf::{Dictionary, Document, Object, ObjectId, dictionary};
use serde::{Deserialize, Serialize};

use crate::Frame;
use crate::layerview::{self, Layers};
use crate::formedit::text;
use crate::outline::text_string;

/// Au-delà, le fichier est jugé abîmé : le reste est ignoré.
const MAX_BEADS: usize = 5000;

/// Cadre à lire : page (à partir de 0) et position. Dans [`survey`], (gauche, bas, droite, haut) du contenu ; pour
/// l'interface, [x, y, largeur, hauteur] depuis le haut à gauche de la page affichée ([`shown`]).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Bead {
    pub page: i32,
    pub rect: [f32; 4],
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Article {
    /// Rang dans le document avant la modification (None : nouvel article).
    pub from: Option<usize>,
    pub title: String,
    pub author: String,
    pub subject: String,
    pub beads: Vec<Bead>,
}

fn numbers(doc: &Document, o: &Object) -> Vec<f32> {
    let Ok((_, Object::Array(a))) = doc.dereference(o) else { return Vec::new() };
    a.iter().filter_map(|v| doc.dereference(v).ok()?.1.as_float().ok()).collect()
}

fn dict<'a>(doc: &'a Document, o: &'a Object) -> Option<&'a Dictionary> {
    doc.dereference(o).ok().and_then(|(_, o)| o.as_dict().ok())
}

/// Fils du document : objet et dictionnaire.
fn threads(doc: &Document) -> Vec<(Option<ObjectId>, Dictionary)> {
    let list = doc.catalog().ok().and_then(|c| c.get(b"Threads").ok()).and_then(|o| doc.dereference(o).ok()).and_then(|(_, o)| o.as_array().ok());
    list.into_iter().flatten().filter_map(|o| Some((o.as_reference().ok(), dict(doc, o)?.clone()))).collect()
}

/// Cadres d'un fil, dans l'ordre. La boucle revient au premier ; une boucle abîmée s'arrête au premier déjà vu.
fn chain(doc: &Document, thread: &Dictionary) -> Vec<ObjectId> {
    let (mut out, mut seen) = (Vec::new(), HashSet::new());
    let mut next = thread.get(b"F").and_then(Object::as_reference).ok();
    while let Some(id) = next {
        if out.len() >= MAX_BEADS || !seen.insert(id) {
            break;
        }
        let Ok(d) = doc.get_dictionary(id) else { break };
        out.push(id);
        next = d.get(b"N").and_then(Object::as_reference).ok();
    }
    out
}

/// Articles du document ; les cadres sont en coordonnées du contenu (voir [`shown`]).
pub(crate) fn articles(doc: &Document) -> Vec<Article> {
    let list = threads(doc);
    if list.is_empty() {
        return Vec::new();
    }
    let pages: HashMap<ObjectId, i32> = doc.get_pages().into_values().zip(0..).collect();
    list.iter()
        .enumerate()
        .map(|(i, (_, t))| {
            let info = t.get(b"I").ok().and_then(|o| dict(doc, o));
            let says = |k: &[u8]| info.and_then(|d| d.get(k).ok()).map(|o| text(doc, o)).unwrap_or_default();
            // Cadres de pages supprimées ou sans position : ignorés.
            let beads = chain(doc, t).into_iter().filter_map(|id| {
                let d = doc.get_dictionary(id).ok()?;
                let page = *pages.get(&d.get(b"P").and_then(Object::as_reference).ok()?)?;
                let r: [f32; 4] = numbers(doc, d.get(b"R").ok()?).try_into().ok()?;
                Some(Bead { page, rect: [r[0].min(r[2]), r[1].min(r[3]), r[0].max(r[2]), r[1].max(r[3])] })
            });
            Article { from: Some(i), beads: beads.collect(), title: says(b"Title"), author: says(b"Author"), subject: says(b"Subject") }
        })
        .collect()
}

/// Calques et articles d'un PDF en clair, lu une seule fois.
pub fn survey(plain: &[u8]) -> Result<(Option<Layers>, Vec<Article>)> {
    let doc = Document::load_mem(plain).context("lecture du document")?;
    if doc.is_encrypted() {
        bail!("encrypted");
    }
    Ok((layerview::layers(&doc), articles(&doc)))
}

/// Cadres placés dans les pages affichées ; `frame` : repère d'une page.
pub fn shown(mut list: Vec<Article>, mut frame: impl FnMut(i32) -> Option<Frame>) -> Vec<Article> {
    let mut known: HashMap<i32, Option<Frame>> = HashMap::new();
    for a in &mut list {
        a.beads.retain_mut(|b| {
            let Some(f) = *known.entry(b.page).or_insert_with(|| frame(b.page)) else { return false };
            let [l, bt, r, t] = b.rect;
            b.rect = f.rect_to_top(l, bt, r, t);
            true
        });
    }
    list
}

/// Remplace les articles du document. `frames` : repère de chaque page affichée.
pub fn write(plain: &[u8], list: &[Article], frames: &[Frame]) -> Result<Vec<u8>> {
    let mut doc = Document::load_mem(plain).context("lecture du document")?;
    if doc.is_encrypted() {
        bail!("encrypted");
    }
    let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
    let (old, before) = (threads(&doc), articles(&doc));
    // Les anciens cadres disparaissent ; un article gardé conserve son objet, que des liens peuvent viser.
    for id in old.iter().flat_map(|(_, t)| chain(&doc, t)).collect::<Vec<_>>() {
        doc.objects.remove(&id);
    }
    for p in &pages {
        doc.get_dictionary_mut(*p)?.remove(b"B");
    }
    let mut refs: Vec<Object> = Vec::new();
    let mut on_page: HashMap<i32, Vec<(f32, f32, ObjectId)>> = HashMap::new();
    let mut taken = HashSet::new();
    for a in list {
        if a.beads.is_empty() {
            continue;
        }
        let source = a.from.filter(|i| *i < old.len() && taken.insert(*i));
        let thread = source.and_then(|i| old[i].0).unwrap_or_else(|| doc.new_object_id());
        let mut d = source.map(|i| old[i].1.clone()).unwrap_or_default();
        let mut info = d.get(b"I").ok().and_then(|o| dict(&doc, o)).cloned().unwrap_or_default();
        let was = source.map(|i| &before[i]);
        for (key, new, old) in [("Title", &a.title, was.map(|w| &w.title)), ("Author", &a.author, was.map(|w| &w.author)), ("Subject", &a.subject, was.map(|w| &w.subject))] {
            if Some(new) == old {
                continue;
            }
            if new.trim().is_empty() {
                info.remove(key.as_bytes());
            } else {
                info.set(key, text_string(new.trim()));
            }
        }
        let ids: Vec<ObjectId> = a.beads.iter().map(|_| doc.new_object_id()).collect();
        for (i, b) in a.beads.iter().enumerate() {
            let (Some(&page), Some(f)) = (pages.get(b.page as usize), frames.get(b.page as usize)) else { bail!("bad_page") };
            let [x, y, w, h] = b.rect;
            if w < 1.0 || h < 1.0 {
                bail!("too_small");
            }
            let top = f.height();
            let (l, bt, r, t) = f.rect_to_content(x, top - (y + h), x + w, top - y);
            let bead = dictionary! {
                "Type" => "Bead", "T" => thread, "P" => page,
                "N" => ids[(i + 1) % ids.len()], "V" => ids[(i + ids.len() - 1) % ids.len()],
                "R" => vec![Object::Real(l), Object::Real(bt), Object::Real(r), Object::Real(t)],
            };
            doc.objects.insert(ids[i], Object::Dictionary(bead));
            on_page.entry(b.page).or_default().push((y, x, ids[i]));
        }
        d.set("Type", "Thread");
        d.set("F", ids[0]);
        d.set("I", info);
        doc.objects.insert(thread, Object::Dictionary(d));
        refs.push(Object::Reference(thread));
    }
    for (page, mut beads) in on_page {
        beads.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        doc.get_dictionary_mut(pages[page as usize])?.set("B", beads.into_iter().map(|b| Object::Reference(b.2)).collect::<Vec<_>>());
    }
    let holder = doc.catalog()?.get(b"Threads").and_then(Object::as_reference).ok();
    match (refs.is_empty(), holder) {
        (true, _) => {
            doc.catalog_mut()?.remove(b"Threads");
        }
        (false, Some(id)) => {
            doc.objects.insert(id, Object::Array(refs));
        }
        (false, None) => doc.catalog_mut()?.set("Threads", refs),
    }
    doc.prune_objects();
    let mut out = Vec::new();
    doc.save_to(&mut out).context("écriture du document")?;
    Ok(out)
}
