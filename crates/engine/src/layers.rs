//! Calques masqués (« Nettoyer le document ») : ce qu'un document contient sans l'afficher, parce que
//! son calque est éteint à l'ouverture, est retiré pour de bon ; les calques visibles restent.
//!
//! Un calque agit de trois façons : sur une partie du contenu d'une page ou d'un groupe (« /OC …
//! BDC »), sur un groupe ou une image entière (/OC), sur une annotation (/OC). L'état d'un calque est
//! celui que PDFium emploie à l'écran ; il montre pourtant les annotations d'un calque masqué, que les
//! autres lecteurs cachent : elles partent aussi.

use std::collections::{HashMap, HashSet};

use anyhow::{Context, Result, bail};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use pdfium_render::prelude::*;

use crate::content::{Kind, scan};
use crate::surgery::{Parts, Surgeon, decoded, dict_at, resources};

fn name<'a>(d: &'a Dictionary, key: &[u8]) -> Option<&'a [u8]> {
    d.get(key).ok()?.as_name().ok()
}

pub(crate) fn follow<'a>(doc: &'a Document, o: &'a Object) -> &'a Object {
    doc.dereference(o).map_or(o, |(_, o)| o)
}

pub(crate) fn list(doc: &Document, o: Option<&Object>) -> Vec<Object> {
    match o.map(|o| follow(doc, o)) {
        Some(Object::Array(a)) => a.clone(),
        _ => Vec::new(),
    }
}

/// Réglage en vigueur : le premier de /Configs fait pour l'écran, sinon /D (comme PDFium).
pub(crate) fn config_of(doc: &Document, oc: &Dictionary) -> Dictionary {
    let for_view = |d: &Dictionary| match d.get(b"Intent").ok().map(|o| follow(doc, o)) {
        Some(Object::Name(n)) => n == b"View" || n == b"All",
        Some(Object::Array(a)) => a.iter().any(|o| o.as_name().is_ok_and(|n| n == b"View" || n == b"All")),
        _ => false,
    };
    let other = list(doc, oc.get(b"Configs").ok()).iter().filter_map(|c| dict_at(doc, Some(c))).find(for_view);
    other.or_else(|| dict_at(doc, oc.get(b"D").ok())).unwrap_or_default()
}

/// Calque fait pour l'affichage ; les autres (« Design ») sont toujours montrés.
pub(crate) fn viewable(doc: &Document, group: &Dictionary) -> bool {
    match group.get(b"Intent").ok().map(|o| follow(doc, o)) {
        Some(Object::Name(n)) => n == b"View" || n == b"All",
        Some(Object::Array(a)) => a.iter().any(|o| o.as_name().is_ok_and(|n| n == b"View" || n == b"All")),
        _ => true,
    }
}

/// Calques du document qui ne s'affichent pas.
pub(crate) fn hidden_groups(doc: &Document) -> HashSet<ObjectId> {
    let Some(oc) = doc.catalog().ok().and_then(|c| dict_at(doc, c.get(b"OCProperties").ok())) else { return HashSet::new() };
    let config = config_of(doc, &oc);
    let ids = |o: Option<&Object>| -> HashSet<ObjectId> { list(doc, o).iter().filter_map(|o| o.as_reference().ok()).collect() };
    let (on, off) = (ids(config.get(b"ON").ok()), ids(config.get(b"OFF").ok()));
    let base = name(&config, b"BaseState") != Some(b"OFF");
    ids(oc.get(b"OCGs").ok())
        .into_iter()
        .filter(|id| {
            let Ok(g) = doc.get_dictionary(*id) else { return false };
            if !viewable(doc, g) {
                return false;
            }
            // L'usage prévu pour l'écran passe avant le réglage du document.
            let view = dict_at(doc, g.get(b"Usage").ok()).and_then(|u| dict_at(doc, u.get(b"View").ok()));
            if let Some(state) = view.as_ref().and_then(|v| name(v, b"ViewState")) {
                return state == b"OFF";
            }
            if off.contains(id) { true } else if on.contains(id) { false } else { !base }
        })
        .collect()
}

/// Ce que désigne `o` (un calque, ou une combinaison de calques) est-il masqué ?
pub(crate) fn is_hidden(doc: &Document, off: &HashSet<ObjectId>, o: &Object) -> bool {
    if o.as_reference().is_ok_and(|r| off.contains(&r)) {
        return true;
    }
    let Ok(d) = follow(doc, o).as_dict() else { return false };
    if name(d, b"Type") != Some(b"OCMD") {
        return false;
    }
    if let Some(e) = d.get(b"VE").ok().filter(|e| follow(doc, e).as_array().is_ok()) {
        return !shows(doc, off, e, 0);
    }
    let states: Vec<bool> = match d.get(b"OCGs") {
        Ok(o @ Object::Reference(r)) if follow(doc, o).as_dict().is_ok() => vec![!off.contains(r)],
        o => list(doc, o.ok()).iter().filter_map(|o| o.as_reference().ok()).map(|r| !off.contains(&r)).collect(),
    };
    if states.is_empty() {
        return false;
    }
    !match name(d, b"P") {
        Some(b"AllOn") => states.iter().all(|on| *on),
        Some(b"AnyOff") => states.iter().any(|on| !on),
        Some(b"AllOff") => states.iter().all(|on| !on),
        _ => states.iter().any(|on| *on),
    }
}

/// Expression de visibilité : [/And …], [/Or …], [/Not …] ou un calque.
fn shows(doc: &Document, off: &HashSet<ObjectId>, e: &Object, depth: usize) -> bool {
    let Ok(a) = follow(doc, e).as_array() else { return !e.as_reference().is_ok_and(|r| off.contains(&r)) };
    if depth > 32 {
        return true;
    }
    let mut rest = a.iter().skip(1).map(|e| shows(doc, off, e, depth + 1));
    match a.first().and_then(|n| n.as_name().ok()) {
        Some(b"And") => rest.all(|v| v),
        Some(b"Or") => rest.any(|v| v),
        Some(b"Not") => !rest.next().unwrap_or(false),
        _ => true,
    }
}

/// Endroit qui a un contenu : une page, un groupe, un motif.
struct Place {
    id: ObjectId,
    page: bool,
    res: Dictionary,
}

/// Tous les contenus du document. Un groupe sans ressources emploie celles de qui le dessine.
fn places(doc: &Document) -> Vec<Place> {
    let mut out: Vec<Place> = doc.get_pages().into_values().map(|id| Place { id, page: true, res: resources(doc, id) }).collect();
    let mut poor: HashMap<ObjectId, Option<Dictionary>> = HashMap::new();
    for (id, o) in &doc.objects {
        let Ok(s) = o.as_stream() else { continue };
        if name(&s.dict, b"Subtype") == Some(b"Form") || s.dict.get(b"PatternType").is_ok() {
            match dict_at(doc, s.dict.get(b"Resources").ok()) {
                Some(res) => out.push(Place { id: *id, page: false, res }),
                None => {
                    poor.insert(*id, None);
                }
            }
        }
    }
    let mut at = 0;
    while at < out.len() && !poor.is_empty() {
        for id in children(doc, &out[at].res) {
            if poor.remove(&id).is_some() {
                let res = out[at].res.clone();
                out.push(Place { id, page: false, res });
            }
        }
        at += 1;
    }
    out
}

/// Groupes et images que ces ressources nomment.
fn children(doc: &Document, res: &Dictionary) -> Vec<ObjectId> {
    dict_at(doc, res.get(b"XObject").ok()).iter().flat_map(|d| d.iter()).filter_map(|(_, o)| o.as_reference().ok()).collect()
}

/// Groupes et images réellement dessinés par ce contenu.
fn drawn(doc: &Document, p: &Place) -> Result<Vec<ObjectId>> {
    let Some(names) = dict_at(doc, p.res.get(b"XObject").ok()) else { return Ok(Vec::new()) };
    let mut s = if p.page { Parts::read(doc, p.id)?.joined() } else { decoded(doc.get_object(p.id)?.as_stream()?)? };
    Ok(scan(&mut s).ops.iter().filter_map(|op| if let Kind::Object(Some(n)) = &op.kind { names.get(n).ok()?.as_reference().ok() } else { None }).collect())
}

/// Efface toute mention des objets `gone`.
fn forget(o: &mut Object, gone: &HashSet<ObjectId>) {
    match o {
        Object::Array(a) => {
            a.retain(|o| !o.as_reference().is_ok_and(|r| gone.contains(&r)));
            a.iter_mut().for_each(|o| forget(o, gone));
        }
        Object::Dictionary(d) => forget_in(d, gone),
        Object::Stream(s) => forget_in(&mut s.dict, gone),
        _ => {}
    }
}

fn forget_in(d: &mut Dictionary, gone: &HashSet<ObjectId>) {
    let keys: Vec<Vec<u8>> = d.iter().filter(|(_, v)| v.as_reference().is_ok_and(|r| gone.contains(&r))).map(|(k, _)| k.clone()).collect();
    keys.iter().for_each(|k| {
        d.remove(k);
    });
    d.iter_mut().for_each(|(_, v)| forget(v, gone));
}

/// Retire d'un PDF en clair ce que contiennent ses calques masqués ; renvoie le fichier et le nombre de
/// calques retirés. Le contenu des pages garde son aspect.
pub fn remove_hidden(pdfium: &Pdfium, plain: Vec<u8>) -> Result<(Vec<u8>, usize)> {
    let mut doc = Document::load_mem(&plain).context("lecture du document")?;
    if doc.is_encrypted() {
        bail!("encrypted");
    }
    let off = hidden_groups(&doc);
    if off.is_empty() {
        return Ok((plain, 0));
    }
    drop(plain);
    let mut gone = off.clone();
    // Images et groupes dont le dessin part : retirés du fichier si rien d'autre ne les dessine.
    let mut suspects: Vec<ObjectId> = Vec::new();

    // Combinaisons de calques : masquées, elles partent ; visibles, elles ne dépendent plus de ce qui part.
    let mut combined: Vec<(ObjectId, bool)> = Vec::new();
    for (id, o) in &doc.objects {
        if o.as_dict().is_ok_and(|d| name(d, b"Type") == Some(b"OCMD")) {
            combined.push((*id, is_hidden(&doc, &off, &Object::Reference(*id))));
        }
    }

    // Annotations d'un calque masqué, avec leur fenêtre et leur champ de formulaire.
    let hides = |doc: &Document, o: &Object| follow(doc, o).as_dict().ok().and_then(|d| d.get(b"OC").ok()).is_some_and(|oc| is_hidden(doc, &off, oc));
    let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
    for page in &pages {
        let annots = list(&doc, doc.get_dictionary(*page)?.get(b"Annots").ok());
        if !annots.iter().any(|a| hides(&doc, a)) {
            continue;
        }
        let dead: HashSet<ObjectId> = annots.iter().filter(|a| hides(&doc, a)).filter_map(|a| a.as_reference().ok()).collect();
        let parent = |a: &Object| follow(&doc, a).as_dict().ok().and_then(|d| d.get(b"Parent").ok()?.as_reference().ok()).filter(|_| follow(&doc, a).as_dict().is_ok_and(|d| name(d, b"Subtype") == Some(b"Popup")));
        let (out, kept): (Vec<Object>, Vec<Object>) = annots.iter().cloned().partition(|a| hides(&doc, a) || parent(a).is_some_and(|p| dead.contains(&p)));
        gone.extend(out.iter().filter_map(|a| a.as_reference().ok()));
        doc.get_dictionary_mut(*page)?.set("Annots", Object::Array(kept));
    }
    // Champ dont toutes les cases sont parties : sa valeur part aussi.
    loop {
        let empty: Vec<ObjectId> = doc
            .objects
            .iter()
            .filter(|(id, o)| {
                !gone.contains(id)
                    && o.as_dict().is_ok_and(|d| {
                        let kids = list(&doc, d.get(b"Kids").ok());
                        d.has(b"T") && !kids.is_empty() && kids.iter().all(|k| k.as_reference().is_ok_and(|r| gone.contains(&r)))
                    })
            })
            .map(|(id, _)| *id)
            .collect();
        if empty.is_empty() {
            break;
        }
        gone.extend(empty);
    }

    // Groupe ou image d'un calque masqué : vidé, où qu'il soit dessiné.
    let blank: Vec<ObjectId> = doc.objects.iter().filter(|(_, o)| o.as_stream().is_ok_and(|s| s.dict.get(b"OC").is_ok_and(|oc| is_hidden(&doc, &off, oc)))).map(|(id, _)| *id).collect();
    for id in blank {
        suspects.extend(dict_at(&doc, doc.get_object(id)?.as_stream()?.dict.get(b"Resources").ok()).iter().flat_map(|r| children(&doc, r)));
        let mut d = Dictionary::new();
        d.set("Type", Object::Name(b"XObject".to_vec()));
        d.set("Subtype", Object::Name(b"Form".to_vec()));
        d.set("BBox", Object::Array(vec![Object::Integer(0); 4]));
        doc.objects.insert(id, Object::Stream(Stream::new(d, Vec::new())));
    }

    // Parties de contenu : seuls les endroits qui emploient un calque masqué sont retouchés. Un groupe est
    // retouché comme une page, posée le temps du travail à la fin du document.
    let uses = |doc: &Document, res: &Dictionary| -> HashSet<Vec<u8>> {
        dict_at(doc, res.get(b"Properties").ok()).iter().flat_map(|d| d.iter()).filter(|(_, o)| is_hidden(doc, &off, o)).map(|(k, _)| k.clone()).collect()
    };
    let mut names: Vec<(i32, HashSet<Vec<u8>>)> = Vec::new();
    let mut borrowed: Vec<(ObjectId, ObjectId)> = Vec::new();
    for p in places(&doc) {
        let n = uses(&doc, &p.res);
        if n.is_empty() {
            continue;
        }
        if p.page {
            names.push((pages.iter().position(|id| *id == p.id).context("page inconnue")? as i32, n));
            continue;
        }
        let bytes = decoded(doc.get_object(p.id)?.as_stream()?)?;
        let content = doc.add_object(Object::Stream(Stream::new(Dictionary::new(), bytes)));
        let mut d = Dictionary::new();
        d.set("Type", Object::Name(b"Page".to_vec()));
        d.set("MediaBox", Object::Array([0, 0, 600, 800].map(Object::Integer).to_vec()));
        d.set("Contents", Object::Reference(content));
        d.set("Resources", Object::Dictionary(p.res));
        names.push(((pages.len() + borrowed.len()) as i32, n));
        borrowed.push((p.id, doc.add_object(Object::Dictionary(d))));
    }
    if !names.is_empty() {
        let root = doc.catalog()?.get(b"Pages")?.as_reference()?;
        // Page d'accueil des groupes : une branche de plus sous la racine de l'arbre des pages.
        if !borrowed.is_empty() {
            for (_, page) in &borrowed {
                doc.get_dictionary_mut(*page)?.set("Parent", Object::Reference(root));
            }
            let mut kids = list(&doc, doc.get_dictionary(root)?.get(b"Kids").ok());
            kids.extend(borrowed.iter().map(|(_, page)| Object::Reference(*page)));
            let d = doc.get_dictionary_mut(root)?;
            d.set("Kids", Object::Array(kids));
            d.set("Count", Object::Integer((pages.len() + borrowed.len()) as i64));
        }
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).context("écriture du document")?;
        let mut s = Surgeon::open(&bytes, &names.iter().map(|(p, _)| *p).collect::<Vec<_>>())?;
        drop(bytes);
        suspects.extend(s.hide(pdfium, &names.into_iter().map(|(_, n)| n).collect::<Vec<_>>())?);
        doc = Document::load_mem(&s.finish()?).context("lecture du document retouché")?;
        for (group, page) in &borrowed {
            let bytes = Parts::read(&doc, *page)?.joined();
            let res = resources(&doc, *page);
            let s = doc.get_object_mut(*group)?.as_stream_mut()?;
            s.dict.remove(b"DecodeParms");
            s.dict.set("Resources", Object::Dictionary(res));
            s.set_plain_content(bytes);
            let _ = s.compress();
            gone.insert(*page);
        }
        if !borrowed.is_empty() {
            doc.get_dictionary_mut(root)?.set("Count", Object::Integer(pages.len() as i64));
        }
    }

    for (id, hidden) in combined {
        if hidden {
            gone.insert(id);
        } else if let Ok(d) = doc.get_dictionary_mut(id)
            && [&b"OCGs"[..], b"VE"].iter().any(|k| d.get(k).is_ok_and(|o| mentions(o, &off)))
        {
            for k in [&b"OCGs"[..], b"VE", b"P"] {
                d.remove(k);
            }
        }
    }

    // Ce que plus personne ne dessine ne reste pas, même nommé par des ressources partagées.
    if !suspects.is_empty() {
        let all = places(&doc);
        let mut closed: HashSet<ObjectId> = HashSet::new();
        while let Some(id) = suspects.pop() {
            if closed.insert(id) {
                suspects.extend(all.iter().filter(|p| p.id == id && !p.page).flat_map(|p| children(&doc, &p.res)));
            }
        }
        let mut live: Vec<&Place> = all.iter().filter(|p| !closed.contains(&p.id)).collect();
        while let Some(p) = live.pop() {
            if gone.contains(&p.id) {
                continue;
            }
            for id in drawn(&doc, p)? {
                if closed.remove(&id) {
                    live.extend(all.iter().filter(|q| q.id == id));
                }
            }
        }
        gone.extend(closed);
    }

    doc.objects.values_mut().for_each(|o| forget(o, &gone));
    // Plus aucun calque : le document n'en parle plus.
    let root = doc.trailer.get(b"Root")?.as_reference()?;
    let left = dict_at(&doc, doc.catalog()?.get(b"OCProperties").ok()).map(|oc| list(&doc, oc.get(b"OCGs").ok()).len());
    if left == Some(0) {
        doc.get_dictionary_mut(root)?.remove(b"OCProperties");
    }
    doc.prune_objects();
    let mut out = Vec::new();
    doc.save_to(&mut out).context("écriture du document")?;
    Ok((out, off.len()))
}

fn mentions(o: &Object, ids: &HashSet<ObjectId>) -> bool {
    match o {
        Object::Reference(r) => ids.contains(r),
        Object::Array(a) => a.iter().any(|o| mentions(o, ids)),
        _ => false,
    }
}
