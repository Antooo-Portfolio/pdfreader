//! Panneau Calques : ce qu'un document a comme calques, et leur affichage au choix de l'utilisateur.
//!
//! PDFium dessine les calques comme le document le demande et n'offre aucun réglage. Le choix de
//! l'utilisateur est donc écrit dans une copie en mémoire, qui ne sert qu'à dessiner : le document
//! ouvert, lui, ne change pas et rien n'en va dans le fichier.

use std::collections::{BTreeMap, HashSet};

use anyhow::{Context, Result, bail};
use lopdf::{Dictionary, Document, Object, ObjectId};
use serde::Serialize;

use crate::layers::{config_of, follow, hidden_groups, is_hidden, list, viewable};
use crate::surgery::dict_at;

/// Calques dont l'état diffère de celui du document (rang dans /OCGs → affiché).
pub type Choices = BTreeMap<usize, bool>;

/// Ligne du panneau : un calque, ou l'intitulé d'un groupe (`index` absent).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Row {
    pub index: Option<usize>,
    pub name: String,
    pub level: usize,
    /// État demandé par le document.
    pub initial: bool,
    /// L'auteur interdit d'en changer (ou le calque n'est pas fait pour l'écran).
    pub locked: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Layers {
    pub rows: Vec<Row>,
    /// Nom de chaque calque, par rang.
    names: Vec<String>,
    /// Groupes dont un seul calque peut être affiché.
    radio: Vec<Vec<usize>>,
    /// Des annotations appartiennent à un calque masqué : PDFium les montrerait quand même.
    pub hidden_notes: bool,
}

const ROWS_MAX: usize = 5000;

/// Calques dans l'ordre de /OCGs, chacun une fois.
fn groups(doc: &Document, oc: &Dictionary) -> Vec<ObjectId> {
    let mut seen = HashSet::new();
    list(doc, oc.get(b"OCGs").ok()).iter().filter_map(|o| o.as_reference().ok()).filter(|id| doc.get_dictionary(*id).is_ok() && seen.insert(*id)).collect()
}

fn text(doc: &Document, o: Option<&Object>) -> String {
    let s = o.and_then(|o| lopdf::decode_text_string(follow(doc, o)).ok()).unwrap_or_default();
    s.chars().filter(|c| !c.is_control()).take(300).collect::<String>().trim().to_string()
}

fn properties(doc: &Document) -> Option<Dictionary> {
    dict_at(doc, doc.catalog().ok()?.get(b"OCProperties").ok())
}

/// Calques d'un document en clair ; None s'il n'en a pas.
pub fn read(plain: &[u8]) -> Result<Option<Layers>> {
    let doc = Document::load_mem(plain).context("lecture du document")?;
    if doc.is_encrypted() {
        bail!("encrypted");
    }
    Ok(layers(&doc))
}

pub(crate) fn layers(doc: &Document) -> Option<Layers> {
    let oc = properties(doc)?;
    let ids = groups(doc, &oc);
    if ids.is_empty() {
        return None;
    }
    let config = config_of(doc, &oc);
    let off = hidden_groups(doc);
    let locked: HashSet<ObjectId> = list(doc, config.get(b"Locked").ok()).iter().filter_map(|o| o.as_reference().ok()).collect();
    let names: Vec<String> = ids.iter().map(|id| text(doc, doc.get_dictionary(*id).ok().and_then(|g| g.get(b"Name").ok()))).collect();
    let row = |i: usize, level: usize| Row {
        index: Some(i),
        name: names[i].clone(),
        level,
        initial: !off.contains(&ids[i]),
        locked: locked.contains(&ids[i]) || !doc.get_dictionary(ids[i]).is_ok_and(|g| viewable(doc, g)),
    };
    let mut rows = Vec::new();
    let mut seen = HashSet::new();
    order(doc, &list(doc, config.get(b"Order").ok()), 0, &mut |item, level| {
        if rows.len() >= ROWS_MAX {
            return;
        }
        match item {
            Ok(id) => {
                if let Some(i) = ids.iter().position(|x| *x == id).filter(|i| seen.insert(*i)) {
                    rows.push(row(i, level));
                }
            }
            Err(name) => rows.push(Row { index: None, name, level, initial: true, locked: false }),
        }
    });
    // Calques que le document ne range nulle part : à la suite.
    rows.extend((0..ids.len()).filter(|i| !seen.contains(i)).map(|i| row(i, 0)));
    let radio = list(doc, config.get(b"RBGroups").ok())
        .iter()
        .map(|g| list(doc, Some(g)).iter().filter_map(|o| ids.iter().position(|x| o.as_reference().is_ok_and(|r| r == *x))).collect::<Vec<_>>())
        .filter(|g| g.len() > 1)
        .collect();
    let hidden_notes = !off.is_empty() && !notes(doc, &off).is_empty();
    Some(Layers { rows, names, radio, hidden_notes })
}

/// Parcourt /Order : un calque, puis le tableau de ce qu'il contient ; un tableau qui commence par un
/// texte porte cet intitulé.
fn order(doc: &Document, items: &[Object], level: usize, out: &mut impl FnMut(Result<ObjectId, String>, usize)) {
    if level > 16 {
        return;
    }
    for (i, o) in items.iter().enumerate() {
        match follow(doc, o) {
            Object::Array(a) => {
                let titled = matches!(a.first().map(|o| follow(doc, o)), Some(Object::String(..)));
                // Sous un calque ou un intitulé : un cran plus loin.
                order(doc, a, if titled || i == 0 { level } else { level + 1 }, out);
            }
            Object::String(..) => {
                let name = text(doc, Some(o));
                if !name.is_empty() {
                    out(Err(name), level);
                    // La suite du tableau est sous cet intitulé.
                    order(doc, &items[i + 1..], level + 1, out);
                    return;
                }
            }
            _ => {
                if let Ok(id) = o.as_reference() {
                    out(Ok(id), level);
                }
            }
        }
    }
}

impl Layers {
    pub fn len(&self) -> usize {
        self.names.len()
    }
    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    fn row(&self, index: usize) -> Option<&Row> {
        self.rows.iter().find(|r| r.index == Some(index))
    }

    pub fn is_on(&self, choices: &Choices, index: usize) -> bool {
        choices.get(&index).copied().unwrap_or_else(|| self.row(index).is_some_and(|r| r.initial))
    }

    fn put(&self, choices: &mut Choices, index: usize, on: bool) {
        match self.row(index) {
            Some(r) if r.locked => {}
            Some(r) if r.initial == on => {
                choices.remove(&index);
            }
            Some(_) => {
                choices.insert(index, on);
            }
            None => {}
        }
    }

    /// Affiche ou masque un calque ; dans un groupe à choix unique, les autres s'éteignent.
    pub fn show(&self, choices: &mut Choices, index: usize, on: bool) {
        self.put(choices, index, on);
        if on && self.is_on(choices, index) {
            for other in self.radio.iter().filter(|g| g.contains(&index)).flatten().filter(|i| **i != index) {
                self.put(choices, *other, false);
            }
        }
    }

    /// Affiche ou masque tous les calques qui peuvent l'être ; un groupe à choix unique garde un seul calque.
    pub fn show_all(&self, choices: &mut Choices, on: bool) {
        let lit: Vec<usize> = (0..self.len()).filter(|i| self.is_on(choices, *i)).collect();
        for i in 0..self.len() {
            let taken = self.radio.iter().filter(|g| g.contains(&i)).any(|g| g.iter().any(|o| *o != i && (lit.contains(o) || (*o < i && self.is_on(choices, *o)))));
            if !(on && taken) {
                self.put(choices, i, on);
            }
        }
    }
}

/// Annotations d'un calque masqué : (page, rang).
fn notes(doc: &Document, off: &HashSet<ObjectId>) -> Vec<(ObjectId, usize)> {
    let mut out = Vec::new();
    for page in doc.get_pages().into_values() {
        let annots = list(doc, doc.get_dictionary(page).ok().and_then(|p| p.get(b"Annots").ok()));
        out.extend(annots.iter().enumerate().filter(|(_, a)| follow(doc, a).as_dict().ok().and_then(|d| d.get(b"OC").ok()).is_some_and(|oc| is_hidden(doc, off, oc))).map(|(i, _)| (page, i)));
    }
    out
}

/// Copie du document qui s'affiche selon `choices` ; None si le document lui-même convient.
pub fn arranged(plain: &[u8], layers: &Layers, choices: &Choices) -> Result<Option<Vec<u8>>> {
    let mut doc = Document::load_mem(plain).context("lecture du document")?;
    let mut oc = properties(&doc).unwrap_or_default();
    let ids = groups(&doc, &oc);
    if ids.len() != layers.len() || !ids.iter().zip(&layers.names).all(|(id, n)| text(&doc, doc.get_dictionary(*id).ok().and_then(|g| g.get(b"Name").ok())) == *n) {
        bail!("layers_changed");
    }
    if !choices.is_empty() {
        let mut config = config_of(&doc, &oc);
        let chosen: HashSet<ObjectId> = choices.keys().map(|i| ids[*i]).collect();
        for (key, state) in [("ON", true), ("OFF", false)] {
            let mut a = list(&doc, config.get(key.as_bytes()).ok());
            a.retain(|o| !o.as_reference().is_ok_and(|r| chosen.contains(&r)));
            a.extend(choices.iter().filter(|(_, on)| **on == state).map(|(i, _)| Object::Reference(ids[*i])));
            config.set(key, a);
        }
        oc.set("D", config);
        oc.remove(b"Configs");
        // L'usage prévu par l'auteur passerait avant le choix ; les autres calques gardent le leur.
        for id in chosen {
            doc.get_dictionary_mut(id)?.remove(b"Usage");
        }
        let root = doc.trailer.get(b"Root").and_then(Object::as_reference).context("catalogue")?;
        doc.get_dictionary_mut(root)?.set("OCProperties", oc);
    }
    let off = hidden_groups(&doc);
    let notes = if off.is_empty() { Vec::new() } else { notes(&doc, &off) };
    if choices.is_empty() && notes.is_empty() {
        return Ok(None);
    }
    for (page, i) in notes {
        let mut annots = list(&doc, doc.get_dictionary(page)?.get(b"Annots").ok());
        let hide = |d: &mut Dictionary| {
            let f = d.get(b"F").and_then(Object::as_i64).unwrap_or(0);
            d.set("F", f | 2);
        };
        match &mut annots[i] {
            Object::Reference(r) => hide(doc.get_dictionary_mut(*r)?),
            Object::Dictionary(d) => {
                hide(d);
                doc.get_dictionary_mut(page)?.set("Annots", annots);
            }
            _ => {}
        }
    }
    let mut out = Vec::with_capacity(plain.len());
    doc.save_to(&mut out).context("copie d'affichage")?;
    Ok(Some(out))
}
