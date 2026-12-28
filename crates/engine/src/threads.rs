//! Phase 2, « Réponses dans les autres lecteurs » : relier chaque réponse à son commentaire comme le veut la norme.
//!
//! PDFium ne sait pas écrire de référence : nos réponses nomment d'abord leur commentaire dans une clé privée
//! ([`crate::annotations`]). Au moment d'enregistrer, une petite mise à jour ajoutée à la fin du fichier remplace cette
//! clé par le vrai lien (/IRT et /RT) ; les autres logiciels rangent alors la réponse sous le commentaire. Rien de ce
//! qui précède n'est réécrit : les signatures restent valides.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};

use anyhow::{Context, Result, bail};
use lopdf::{Dictionary, Document, IncrementalDocument, LoadOptions, Object, ObjectId};
use pdfium_render::prelude::Pdfium;

use crate::annotations::REPLY_KEY;
use crate::formedit::{annots, text};

/// Au-delà, le fichier n'est pas chargé en mémoire : les réponses gardent leur clé privée.
const MAX_BYTES: u64 = 256 * 1024 * 1024;

/// Y a-t-il une réponse à relier ? PDFium et lopdf écrivent les annotations modifiées en clair, même dans un document
/// protégé (seuls les textes sont chiffrés).
fn mentions(bytes: &[u8]) -> bool {
    let key = REPLY_KEY.as_bytes();
    bytes.windows(key.len()).any(|w| w[0] == key[0] && w == key)
}

/// La même chose dans un fichier, à partir de `from`, par morceaux.
fn file_mentions(f: &mut File, from: u64) -> Result<bool> {
    f.seek(SeekFrom::Start(from))?;
    let mut buf = vec![0u8; 1 << 20];
    let mut kept = 0;
    loop {
        let n = f.read(&mut buf[kept..])?;
        if n == 0 {
            return Ok(false);
        }
        let end = kept + n;
        if mentions(&buf[..end]) {
            return Ok(true);
        }
        // La clé peut être à cheval sur deux morceaux.
        kept = end.min(REPLY_KEY.len() - 1);
        buf.copy_within(end - kept..end, 0);
    }
}

fn dict<'a>(doc: &'a Document, o: &'a Object) -> Option<&'a Dictionary> {
    match o {
        Object::Dictionary(d) => Some(d),
        Object::Reference(r) => doc.get_dictionary(*r).ok(),
        _ => None,
    }
}

/// Ce qu'il faut ajouter à la fin de `pdf` pour relier ses réponses ; None s'il n'y en a pas à relier.
pub fn links(pdf: &[u8], password: Option<&str>) -> Result<Option<Vec<u8>>> {
    let doc = Document::load_mem_with_options(pdf, password.map(LoadOptions::with_password).unwrap_or_default()).context("lecture du document")?;
    if doc.is_encrypted() {
        bail!("encrypted");
    }
    // (page, ses annotations, l'objet qui les porte, [(réponse, commentaire)])
    type Todo = (ObjectId, Vec<Object>, Option<ObjectId>, Vec<(usize, usize)>);
    let mut todo: Vec<Todo> = Vec::new();
    for page in doc.get_pages().into_values() {
        let (list, holder) = annots(&doc, page);
        let string = |o: &Object, key: &[u8]| dict(&doc, o).and_then(|d| d.get(key).ok()).map(|v| text(&doc, v)).filter(|s| !s.is_empty());
        let waiting: Vec<(usize, String)> = list
            .iter()
            .enumerate()
            .filter(|(_, o)| dict(&doc, o).is_some_and(|d| !d.has(b"IRT")))
            .filter_map(|(i, o)| Some((i, string(o, REPLY_KEY.as_bytes())?)))
            .collect();
        if waiting.is_empty() {
            continue;
        }
        let names: HashMap<String, usize> = list.iter().enumerate().rev().filter_map(|(i, o)| Some((string(o, b"NM")?, i))).collect();
        let pairs: Vec<(usize, usize)> = waiting.into_iter().filter_map(|(i, name)| Some((i, *names.get(&name)?))).filter(|(i, parent)| i != parent).collect();
        if !pairs.is_empty() {
            todo.push((page, list, holder, pairs));
        }
    }
    if todo.is_empty() {
        return Ok(None);
    }

    let mut inc = IncrementalDocument::create_from(pdf.to_vec(), doc);
    for (page, mut list, holder, pairs) in todo {
        let mut moved = false;
        // Un lien ne peut viser qu'un objet numéroté ; PDFium écrit ses annotations dans la page même.
        let mut numbered = |inc: &mut IncrementalDocument, i: usize| -> Result<ObjectId> {
            if let Object::Reference(r) = list[i] {
                return Ok(r);
            }
            let id = inc.new_document.add_object(std::mem::replace(&mut list[i], Object::Null));
            list[i] = Object::Reference(id);
            moved = true;
            Ok(id)
        };
        for (reply, parent) in pairs {
            let (reply, parent) = (numbered(&mut inc, reply)?, numbered(&mut inc, parent)?);
            inc.opt_clone_object_to_new_document(reply)?;
            let d = inc.new_document.get_object_mut(reply)?.as_dict_mut()?;
            d.set("IRT", Object::Reference(parent));
            d.set("RT", Object::Name(b"R".to_vec()));
            d.remove(REPLY_KEY.as_bytes());
        }
        if !moved {
            continue;
        }
        match holder {
            Some(r) => inc.new_document.set_object(r, Object::Array(list)),
            None => {
                inc.opt_clone_object_to_new_document(page)?;
                inc.new_document.get_object_mut(page)?.as_dict_mut()?.set("Annots", Object::Array(list));
            }
        }
    }
    let mut out = Vec::with_capacity(pdf.len() + 16 * 1024);
    inc.save_to(&mut out)?;
    if !out.starts_with(pdf) {
        bail!("mise à jour inattendue");
    }
    Ok(Some(out.split_off(pdf.len())))
}

/// Relie les réponses d'un document en mémoire. `from` : ne rien faire si aucune réponse n'a été écrite après cette position.
/// Un document qui ne s'y prête pas reste tel quel : PDFReader y retrouve ses réponses par la clé privée.
pub fn complete(mut pdf: Vec<u8>, password: Option<&str>, from: u64) -> Vec<u8> {
    let from = usize::try_from(from).unwrap_or(usize::MAX).min(pdf.len());
    if pdf.len() as u64 <= MAX_BYTES
        && mentions(&pdf[from..])
        && let Ok(Some(more)) = links(&pdf, password)
    {
        pdf.extend(more);
    }
    pdf
}

/// La même chose pour un fichier en cours d'écriture, relu par PDFium avant d'être complété.
pub(crate) fn complete_file(pdfium: &Pdfium, f: &mut File, password: Option<&str>, from: u64) -> Result<()> {
    if f.metadata()?.len() <= MAX_BYTES && file_mentions(f, from)? {
        let mut pdf = Vec::new();
        f.seek(SeekFrom::Start(0))?;
        f.read_to_end(&mut pdf)?;
        let before = pdf.len();
        let pages = |b: &[u8]| pdfium.load_pdf_from_byte_slice(b, password).map(|d| d.pages().len()).ok();
        let expected = pages(&pdf);
        let pdf = complete(pdf, password, from);
        if pdf.len() > before && expected.is_some() && pages(&pdf) == expected {
            f.seek(SeekFrom::End(0))?;
            f.write_all(&pdf[before..])?;
        }
    }
    Ok(())
}
