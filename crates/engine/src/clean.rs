//! Phase 2, « Nettoyer le document » : retire les informations cachées avant de partager un PDF.
//!
//! - Métadonnées : dictionnaire /Info, métadonnées XMP (document, pages, images), vignettes et
//!   données privées des applications (/PieceInfo).
//! - Pièces jointes : fichiers joints au document et commentaires « pièce jointe ».
//! - Scripts et actions : JavaScript du document, actions à l'ouverture, actions automatiques
//!   (/AA) et liens qui lancent un script, un programme ou envoient un formulaire.
//! - Commentaires : toutes les annotations sauf les liens et les champs de formulaire.
//! - Signets.
//! - Texte invisible : texte présent mais non affiché (mode de rendu 3), y compris celui posé par
//!   la reconnaissance du texte (OCR).
//!
//! Le fichier est toujours réécrit en entier : les versions précédentes gardées par des
//! enregistrements incrémentaux et les objets que plus rien ne référence disparaissent.

use std::collections::HashSet;

use anyhow::{Context, Result, bail};
use lopdf::{Dictionary, Document, Object, ObjectId};
use pdfium_render::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanOptions {
    pub metadata: bool,
    pub attachments: bool,
    pub scripts: bool,
    pub comments: bool,
    pub bookmarks: bool,
    pub hidden_text: bool,
}

/// Ce qui a été retiré.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CleanReport {
    pub metadata: bool,
    pub attachments: usize,
    pub scripts: usize,
    pub comments: usize,
    pub bookmarks: bool,
    pub hidden_text: usize,
    pub before: u64,
    pub after: u64,
}

const TEXT_OBJECT: i32 = 1;
const INVISIBLE: i32 = 3;

/// Retire le texte invisible des pages (objets texte en mode de rendu 3) ; renvoie le nombre
/// d'objets retirés.
pub fn remove_hidden_text(doc: &PdfDocument) -> Result<usize> {
    let b = raw_bindings();
    let mut n = 0;
    for page in doc.pages().iter() {
        let h = page.raw_handle();
        let count = unsafe { b.FPDFPage_CountObjects(h) };
        let mut gone = 0;
        for i in (0..count).rev() {
            let obj = unsafe { b.FPDFPage_GetObject(h, i) };
            if !obj.is_null() && unsafe { b.FPDFPageObj_GetType(obj) } == TEXT_OBJECT && unsafe { b.FPDFTextObj_GetTextRenderMode(obj) } == INVISIBLE && unsafe { b.FPDFPage_RemoveObject(h, obj) } != 0 {
                unsafe { b.FPDFPageObj_Destroy(obj) };
                gone += 1;
            }
        }
        if gone > 0 {
            if unsafe { b.FPDFPage_GenerateContent(h) } == 0 {
                bail!("contenu de la page non régénéré");
            }
            n += gone;
        }
    }
    Ok(n)
}

fn name<'a>(d: &'a Dictionary, key: &[u8]) -> Option<&'a [u8]> {
    d.get(key).ok().and_then(|o| o.as_name().ok())
}

/// Dictionnaire désigné par `o` (direct ou par référence).
fn dict_of<'a>(doc: &'a Document, o: &'a Object) -> Option<&'a Dictionary> {
    match o {
        Object::Dictionary(d) => Some(d),
        Object::Reference(r) => doc.get_dictionary(*r).ok(),
        _ => None,
    }
}

/// Action dangereuse ou cachée : script, lancement d'un programme, envoi ou import de données.
fn risky_action(doc: &Document, o: &Object) -> bool {
    dict_of(doc, o).is_some_and(|a| matches!(name(a, b"S"), Some(b"JavaScript" | b"Launch" | b"SubmitForm" | b"ImportData" | b"Rendition")))
}

/// Nettoie un PDF en clair selon `opts`.
pub fn clean(plain: &[u8], opts: &CleanOptions) -> Result<(Vec<u8>, CleanReport)> {
    let mut doc = Document::load_mem(plain).context("lecture du document")?;
    if doc.is_encrypted() {
        bail!("encrypted");
    }
    let mut report = CleanReport { before: plain.len() as u64, ..Default::default() };
    let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
    let catalog_id = doc.trailer.get(b"Root").ok().and_then(|o| o.as_reference().ok()).context("catalogue absent")?;

    if opts.metadata {
        report.metadata = doc.trailer.remove(b"Info").is_some();
        for (_, o) in doc.objects.iter_mut() {
            let d = match o {
                Object::Dictionary(d) => d,
                Object::Stream(s) => &mut s.dict,
                _ => continue,
            };
            for key in [&b"Metadata"[..], b"PieceInfo", b"Thumb", b"LastModified"] {
                if d.remove(key).is_some() {
                    report.metadata = true;
                }
            }
        }
    }

    // Annotations de chaque page : retirées selon les options, actions risquées enlevées.
    for pid in &pages {
        let annots: Vec<Object> = match doc.get_dictionary(*pid).ok().and_then(|d| d.get(b"Annots").ok()) {
            Some(Object::Array(a)) => a.clone(),
            Some(Object::Reference(r)) => doc.get_object(*r).ok().and_then(|o| o.as_array().ok().cloned()).unwrap_or_default(),
            _ => continue,
        };
        let mut kept = Vec::with_capacity(annots.len());
        let mut removed_parents: HashSet<ObjectId> = HashSet::new();
        for a in &annots {
            let Some(d) = dict_of(&doc, a) else {
                kept.push(a.clone());
                continue;
            };
            let subtype = name(d, b"Subtype").unwrap_or_default();
            let drop = (opts.attachments && subtype == b"FileAttachment") || (opts.comments && !matches!(subtype, b"Link" | b"Widget"));
            if drop {
                if subtype == b"FileAttachment" && opts.attachments {
                    report.attachments += 1;
                } else if subtype != b"Popup" {
                    report.comments += 1;
                }
                if let Ok(r) = a.as_reference() {
                    removed_parents.insert(r);
                }
            } else {
                kept.push(a.clone());
            }
        }
        // Fenêtres dont le commentaire a disparu.
        kept.retain(|a| {
            let parent = dict_of(&doc, a).and_then(|d| d.get(b"Parent").ok()).and_then(|p| p.as_reference().ok());
            !(dict_of(&doc, a).and_then(|d| name(d, b"Subtype")) == Some(b"Popup") && parent.is_some_and(|p| removed_parents.contains(&p)))
        });
        if kept.len() != annots.len() {
            if let Ok(d) = doc.get_dictionary_mut(*pid) {
                d.set("Annots", Object::Array(kept));
            }
        }
    }

    if opts.attachments {
        let tree = names_dict(&mut doc, catalog_id).and_then(|n| n.remove(b"EmbeddedFiles"));
        if let Some(tree) = tree {
            // Arbre des noms : paires (nom, fichier) ; un arbre à branches compte pour un.
            report.attachments += dict_of(&doc, &tree).and_then(|t| t.get(b"Names").ok()).and_then(|n| n.as_array().ok()).map(|a| a.len() / 2).unwrap_or(1).max(1);
        }
        for (_, o) in doc.objects.iter_mut() {
            if let Object::Dictionary(d) = o {
                d.remove(b"AF");
            }
        }
        if let Ok(c) = doc.get_dictionary_mut(catalog_id) {
            c.remove(b"AF");
        }
    }

    if opts.scripts {
        if let Some(names) = names_dict(&mut doc, catalog_id) {
            if names.remove(b"JavaScript").is_some() {
                report.scripts += 1;
            }
        }
        // Action à l'ouverture qui n'est pas une simple destination.
        let open_risky = doc.get_dictionary(catalog_id).ok().and_then(|c| c.get(b"OpenAction").ok()).is_some_and(|o| risky_action(&doc, o));
        if open_risky {
            if let Ok(c) = doc.get_dictionary_mut(catalog_id) {
                c.remove(b"OpenAction");
                report.scripts += 1;
            }
        }
        // Actions automatiques partout, actions risquées des liens et des champs.
        let risky: Vec<ObjectId> = doc
            .objects
            .iter()
            .filter_map(|(id, o)| {
                let d = o.as_dict().ok()?;
                d.get(b"A").ok().filter(|a| risky_action(&doc, a)).map(|_| *id)
            })
            .collect();
        for id in risky {
            if let Ok(d) = doc.get_dictionary_mut(id) {
                d.remove(b"A");
                report.scripts += 1;
            }
        }
        for (_, o) in doc.objects.iter_mut() {
            let d = match o {
                Object::Dictionary(d) => d,
                Object::Stream(s) => &mut s.dict,
                _ => continue,
            };
            if d.remove(b"AA").is_some() {
                report.scripts += 1;
            }
        }
    }

    if opts.bookmarks {
        if let Ok(c) = doc.get_dictionary_mut(catalog_id) {
            report.bookmarks = c.remove(b"Outlines").is_some();
            if name(c, b"PageMode") == Some(b"UseOutlines") {
                c.set("PageMode", Object::Name(b"UseNone".to_vec()));
            }
        }
    }

    doc.prune_objects();
    doc.compress();
    let mut out = Vec::new();
    doc.save_to(&mut out).context("écriture du document nettoyé")?;
    report.after = out.len() as u64;
    Ok((out, report))
}

/// Dictionnaire /Names du catalogue (rendu direct s'il était une référence).
fn names_dict(doc: &mut Document, catalog: ObjectId) -> Option<&mut Dictionary> {
    let target = match doc.get_dictionary(catalog).ok()?.get(b"Names").ok()? {
        Object::Reference(r) => Some(*r),
        Object::Dictionary(_) => None,
        _ => return None,
    };
    match target {
        Some(r) => doc.get_dictionary_mut(r).ok(),
        None => doc.get_dictionary_mut(catalog).ok()?.get_mut(b"Names").ok()?.as_dict_mut().ok(),
    }
}
