//! Phase 2, « Remplacer des pages » : une page prend le contenu d'une page d'un autre PDF.
//!
//! L'objet page reste le même : les signets, les liens qui y mènent, ses propres liens et ses champs de
//! formulaire continuent de fonctionner. Il reçoit le contenu, la taille et les commentaires de la
//! nouvelle page ; ses anciens commentaires restent si on le demande. S'il y a plus de nouvelles
//! pages que d'anciennes, les suivantes sont insérées ; s'il y en a moins, les anciennes en trop
//! sont supprimées. Rien de l'ancien contenu ne reste dans le document, texte de remplacement des
//! documents balisés compris.

use std::collections::HashSet;

use anyhow::{Context, Result, bail};
use lopdf::{Dictionary, Document, Object, ObjectId};
use pdfium_render::prelude::*;

use crate::pages::{self, PageMap};

/// Ce qui vient de la nouvelle page ; le reste (annotations, transitions…) reste à l'ancienne.
const TAKEN: [&[u8]; 10] = [b"Contents", b"Resources", b"MediaBox", b"CropBox", b"BleedBox", b"TrimBox", b"ArtBox", b"Rotate", b"UserUnit", b"Group"];
/// Ce qui décrit l'ancien contenu et ne vaut plus.
const STALE: [&[u8]; 5] = [b"Thumb", b"Metadata", b"PieceInfo", b"LastModified", b"StructParents"];

/// Remplace les pages `old` de `doc` par les pages `new` de `src`, dans l'ordre donné. Renvoie le
/// nouveau document (`doc` n'est pas modifié) et la correspondance des anciennes pages.
pub fn replace<'a>(pdfium: &'a Pdfium, doc: &PdfDocument, src: &PdfDocument, old: &[i32], new: &[i32], keep_comments: bool) -> Result<(PdfDocument<'a>, PageMap)> {
    let n = doc.pages().len();
    let old = pages::checked(doc, old)?;
    if new.is_empty() || new.iter().any(|p| !(0..src.pages().len()).contains(p)) {
        bail!("bad_source_pages");
    }
    if crate::is_encrypted(doc) {
        bail!("replace_encrypted");
    }

    // Nouvelles pages importées à la fin d'une copie, puis fondues dans les anciennes.
    let load = |bytes: Vec<u8>| pdfium.load_pdf_from_byte_vec(bytes, None).context("relecture du document");
    let copy = load(doc.save_to_bytes()?)?;
    pages::import(&copy, src, new, n)?;
    let bytes = merge(&copy.save_to_bytes()?, &old, n as usize, new.len(), keep_comments)?;
    drop(copy);

    let out = load(bytes)?;
    let same = old.len().min(new.len());
    // Les pages importées qui ont donné leur contenu s'en vont, les autres suivent la dernière remplacée.
    let mut map: PageMap = pages::delete(&out, &(n..n + same as i32).collect::<Vec<_>>())?;
    map.truncate(n as usize);
    let mut then = |next: PageMap| map.iter_mut().for_each(|p| *p = p.and_then(|p| next[p as usize]));
    if new.len() > same {
        let extra: Vec<i32> = (n..out.pages().len()).collect();
        then(pages::move_pages(&out, &extra, old[same - 1] + 1)?);
    } else if old.len() > same {
        then(pages::delete(&out, &old[same..])?);
    }
    Ok((out, map))
}

fn name_of<'d>(d: &'d Dictionary, key: &[u8]) -> &'d [u8] {
    d.get(key).ok().and_then(|n| n.as_name().ok()).unwrap_or_default()
}

fn dict_of<'d>(doc: &'d Document, o: &'d Object) -> Option<&'d Dictionary> {
    doc.dereference(o).ok()?.1.as_dict().ok()
}

fn list_of(doc: &Document, o: Option<&Object>) -> Vec<Object> {
    o.and_then(|o| doc.dereference(o).ok()).and_then(|(_, o)| o.as_array().ok().cloned()).unwrap_or_default()
}

/// Les liens et les champs appartiennent au document ; le reste est un commentaire.
fn is_fixture(doc: &Document, annot: &Object) -> bool {
    dict_of(doc, annot).is_some_and(|d| matches!(name_of(d, b"Subtype"), b"Link" | b"Widget"))
}

/// Fond les `added` pages situées après les `n` premières dans les pages `old`.
fn merge(plain: &[u8], old: &[i32], n: usize, added: usize, keep_comments: bool) -> Result<Vec<u8>> {
    let mut doc = Document::load_mem(plain).context("lecture du document")?;
    let ids: Vec<ObjectId> = doc.get_pages().into_values().collect();
    if ids.len() != n + added || ids.iter().collect::<HashSet<_>>().len() != ids.len() {
        bail!("pages illisibles");
    }
    let fresh = &ids[n..];
    // Une page importée n'a pas de place dans la structure (balises) du document.
    for id in fresh {
        doc.get_dictionary_mut(*id)?.remove(b"StructParents");
    }

    // Pages remplacées, et pages en trop supprimées ensuite : leur description disparaît.
    let gone: HashSet<ObjectId> = old.iter().map(|p| ids[*p as usize]).collect();
    let mut kept: HashSet<ObjectId> = HashSet::new();
    for (&o, &f) in old.iter().map(|p| &ids[*p as usize]).zip(fresh) {
        let mut page = doc.get_dictionary(o)?.clone();
        let new = doc.get_dictionary(f)?.clone();
        for key in TAKEN {
            match new.get(key) {
                Ok(v) => page.set(key, v.clone()),
                Err(_) => {
                    page.remove(key);
                }
            }
        }
        for key in STALE {
            page.remove(key);
        }
        // Absents, ces réglages seraient hérités du document au lieu d'avoir leur valeur par défaut.
        if !page.has(b"CropBox") {
            let whole = page.get(b"MediaBox").context("page sans taille")?.clone();
            page.set("CropBox", whole);
        }
        if !page.has(b"Rotate") {
            page.set("Rotate", 0);
        }
        let mut annots: Vec<Object> = list_of(&doc, page.get(b"Annots").ok());
        annots.retain(|a| keep_comments || is_fixture(&doc, a));
        kept.extend(annots.iter().filter_map(|a| a.as_reference().ok()));
        for mut a in list_of(&doc, new.get(b"Annots").ok()) {
            if is_fixture(&doc, &a) {
                continue;
            }
            let d = match &mut a {
                Object::Reference(r) => doc.get_dictionary_mut(*r).ok(),
                Object::Dictionary(d) => Some(d),
                _ => None,
            };
            let Some(d) = d else { continue };
            d.set("P", o);
            d.remove(b"StructParent");
            annots.push(a);
        }
        if annots.is_empty() {
            page.remove(b"Annots");
        } else {
            page.set("Annots", annots);
        }
        doc.objects.insert(o, Object::Dictionary(page));
    }
    forget_structure(&mut doc, &gone, &kept, plain)?;
    doc.prune_objects();
    let mut out = Vec::new();
    doc.save_to(&mut out).context("écriture du document")?;
    Ok(out)
}

/// Document balisé : retire de l'arbre de structure ce qui décrivait le contenu des pages `gone`,
/// avec les textes de remplacement qui le répètent.
fn forget_structure(doc: &mut Document, gone: &HashSet<ObjectId>, kept: &HashSet<ObjectId>, before: &[u8]) -> Result<()> {
    let Some(root) = doc.catalog().ok().and_then(|c| c.get(b"StructTreeRoot").ok()).and_then(|r| r.as_reference().ok()) else { return Ok(()) };
    let page_of = |d: &Dictionary| d.get(b"Pg").and_then(|p| p.as_reference()).ok();

    /// Enfants restants, et si quelque chose est parti.
    fn trim(doc: &Document, kids: &Object, page: Option<ObjectId>, gone: &HashSet<ObjectId>, kept: &HashSet<ObjectId>) -> (Vec<Object>, bool) {
        let (_, plain) = doc.dereference(kids).unwrap_or((None, kids));
        let list = plain.as_array().map_or_else(|_| vec![kids.clone()], |a| a.clone());
        let before = list.len();
        let mut lost = false;
        let left: Vec<Object> = list
            .into_iter()
            .filter_map(|k| {
                let target = doc.dereference(&k).map_or(&k, |(_, o)| o);
                let left_page = |p: Option<ObjectId>| p.is_some_and(|p| gone.contains(&p));
                match target {
                    Object::Integer(_) => (!left_page(page)).then_some(k),
                    Object::Dictionary(d) => {
                        let own = d.get(b"Pg").and_then(|p| p.as_reference()).ok().or(page);
                        if d.has(b"MCID") {
                            (!left_page(own)).then_some(k)
                        } else if name_of(d, b"Type") == b"OBJR" {
                            let annot = d.get(b"Obj").and_then(|o| o.as_reference()).ok();
                            (!left_page(own) || annot.is_some_and(|a| kept.contains(&a))).then_some(k)
                        } else if let (Object::Dictionary(_), Ok(below)) = (&k, d.get(b"K")) {
                            // Élément écrit sur place : traité ici, les autres le sont à part.
                            let (rest, cut) = trim(doc, below, d.get(b"Pg").and_then(|p| p.as_reference()).ok(), gone, kept);
                            if !cut {
                                return Some(k);
                            }
                            lost = true;
                            let mut d = d.clone();
                            silence(&mut d);
                            d.set("K", rest);
                            Some(Object::Dictionary(d))
                        } else {
                            Some(k)
                        }
                    }
                    _ => Some(k),
                }
            })
            .collect();
        let lost = lost || left.len() != before;
        (left, lost)
    }
    fn silence(d: &mut Dictionary) {
        for key in [&b"ActualText"[..], b"Alt", b"E", b"T"] {
            d.remove(key);
        }
    }

    let elements: Vec<ObjectId> = doc.objects.iter().filter(|(_, o)| o.as_dict().is_ok_and(|d| d.has(b"K") && (d.has(b"S") || name_of(d, b"Type") == b"StructTreeRoot"))).map(|(id, _)| *id).collect();
    let mut touched = Vec::new();
    for id in elements {
        let d = doc.get_dictionary(id)?;
        let (left, lost) = trim(doc, d.get(b"K")?, page_of(d), gone, kept);
        if lost {
            doc.get_dictionary_mut(id)?.set("K", left);
            touched.push(id);
        }
    }
    let mut done = HashSet::new();
    while let Some(id) = touched.pop() {
        if done.insert(id)
            && let Ok(d) = doc.get_dictionary_mut(id)
        {
            silence(d);
            touched.extend(d.get(b"P").and_then(|p| p.as_reference()));
        }
    }

    // Renvois du contenu vers ses éléments, rangés sous le numéro de chaque page.
    let source = Document::load_mem(before)?;
    let numbers: HashSet<i64> = gone.iter().filter_map(|p| source.get_dictionary(*p).ok()?.get(b"StructParents").ok()?.as_i64().ok()).collect();
    let mut nodes: Vec<Object> = doc.get_dictionary(root)?.get(b"ParentTree").ok().cloned().into_iter().collect();
    // Arbre écrit sur place : rangé à part pour être traité comme les autres.
    if let Some(node @ Object::Dictionary(_)) = nodes.first_mut() {
        *node = Object::Reference(doc.add_object(node.clone()));
        doc.get_dictionary_mut(root)?.set("ParentTree", node.clone());
    }
    let mut seen = HashSet::new();
    while let Some(node) = nodes.pop() {
        let Object::Reference(id) = node else { continue };
        if !seen.insert(id) {
            continue;
        }
        let Ok(d) = doc.get_dictionary(id) else { continue };
        nodes.extend(list_of(doc, d.get(b"Kids").ok()));
        let nums = list_of(doc, d.get(b"Nums").ok());
        if nums.is_empty() {
            continue;
        }
        let left: Vec<Object> = nums.chunks(2).filter(|c| !c[0].as_i64().is_ok_and(|n| numbers.contains(&n))).flatten().cloned().collect();
        doc.get_dictionary_mut(id)?.set("Nums", left);
    }
    Ok(())
}
