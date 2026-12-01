//! Phase 2, « Liens » : ajouter, modifier et supprimer un lien vers une page du document ou une
//! adresse web.
//!
//! PDFium ne sait pas écrire une destination interne (/Dest) : les liens sont écrits avec lopdf
//! dans une copie en clair du document, que l'hôte relit ensuite (comme le caviardage). Un lien
//! existant est retrouvé par son rectangle.

use anyhow::{Context, Result, bail};
use lopdf::{Dictionary, Document, Object, ObjectId, StringFormat};
use serde::{Deserialize, Serialize};

use crate::Frame;

/// Cible d'un lien.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum LinkTarget {
    Uri { uri: String },
    /// Page du document (index à partir de 0), affichée depuis son haut.
    Page { page: i32 },
}

/// Opération sur les liens d'une page. `rect` : [x, y, largeur, hauteur] en points depuis le haut à
/// gauche de la page affichée (comme les liens lus par `page_links`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum LinkOp {
    Add { page: i32, rect: [f32; 4], target: LinkTarget },
    Update { page: i32, rect: [f32; 4], target: LinkTarget },
    Delete { page: i32, rect: [f32; 4] },
}

/// Adresse web acceptée : http(s), mailto ; « www.… » complété en https. Les caractères hors ASCII
/// sont encodés (%XX). Les autres schémas (javascript:, file:…) sont refusés.
pub fn normalize_uri(s: &str) -> Result<String> {
    let s = s.trim();
    if s.is_empty() {
        bail!("bad_uri");
    }
    let lower = s.to_ascii_lowercase();
    let full = if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:") {
        s.to_string()
    } else if !lower.contains(':') && (lower.starts_with("www.") || lower.contains('.')) && !lower.contains(' ') {
        if lower.contains('@') && !lower.contains('/') { format!("mailto:{s}") } else { format!("https://{s}") }
    } else {
        bail!("bad_uri");
    };
    if full.chars().any(|c| c.is_control() || c == ' ') {
        bail!("bad_uri");
    }
    let mut out = String::new();
    for c in full.chars() {
        if c.is_ascii() {
            out.push(c);
        } else {
            let mut buf = [0u8; 4];
            for b in c.encode_utf8(&mut buf).bytes() {
                out.push_str(&format!("%{b:02X}"));
            }
        }
    }
    Ok(out)
}

fn rect_of(frame: &Frame, r: [f32; 4]) -> (f32, f32, f32, f32) {
    let [x, y, w, h] = r;
    let ph = frame.height();
    frame.rect_to_content(x, ph - (y + h), x + w, ph - y)
}

fn real(o: &Object) -> Option<f32> {
    match o {
        Object::Integer(i) => Some(*i as f32),
        Object::Real(f) => Some(*f),
        _ => None,
    }
}

/// /Annots de la page, avec l'objet qui les porte (la page, ou le tableau référencé).
fn annots(doc: &Document, page: ObjectId) -> (Vec<Object>, Option<ObjectId>) {
    match doc.get_dictionary(page).ok().and_then(|d| d.get(b"Annots").ok()) {
        Some(Object::Array(a)) => (a.clone(), None),
        Some(Object::Reference(r)) => (doc.get_object(*r).ok().and_then(|o| o.as_array().ok().cloned()).unwrap_or_default(), Some(*r)),
        _ => (Vec::new(), None),
    }
}

fn set_annots(doc: &mut Document, page: ObjectId, list: Vec<Object>, holder: Option<ObjectId>) {
    match holder {
        Some(r) => {
            doc.objects.insert(r, Object::Array(list));
        }
        None => {
            if let Ok(d) = doc.get_dictionary_mut(page) {
                d.set("Annots", Object::Array(list));
            }
        }
    }
}

/// Index (dans /Annots) du lien dont le rectangle est `(l, b, r, t)`, à un point près.
fn find(doc: &Document, list: &[Object], want: (f32, f32, f32, f32)) -> Option<usize> {
    list.iter().position(|a| {
        let d = match a {
            Object::Reference(r) => doc.get_dictionary(*r).ok(),
            Object::Dictionary(d) => Some(d),
            _ => None,
        };
        let Some(d) = d else { return false };
        if d.get(b"Subtype").ok().and_then(|n| n.as_name().ok()) != Some(b"Link") {
            return false;
        }
        let Some(r) = d.get(b"Rect").ok().and_then(|r| r.as_array().ok()) else { return false };
        let v: Vec<f32> = r.iter().filter_map(real).collect();
        if v.len() != 4 {
            return false;
        }
        let (l, b, rt, t) = (v[0].min(v[2]), v[1].min(v[3]), v[0].max(v[2]), v[1].max(v[3]));
        (l - want.0).abs() < 1.0 && (b - want.1).abs() < 1.0 && (rt - want.2).abs() < 1.0 && (t - want.3).abs() < 1.0
    })
}

/// Écrit la cible dans le dictionnaire du lien (l'ancienne action ou destination est remplacée).
fn set_target(d: &mut Dictionary, target: &LinkTarget, pages: &[ObjectId], frames: &[Frame]) -> Result<()> {
    d.remove(b"A");
    d.remove(b"Dest");
    match target {
        LinkTarget::Uri { uri } => {
            let uri = normalize_uri(uri)?;
            let mut a = Dictionary::new();
            a.set("S", Object::Name(b"URI".to_vec()));
            a.set("URI", Object::String(uri.into_bytes(), StringFormat::Literal));
            d.set("A", Object::Dictionary(a));
        }
        LinkTarget::Page { page } => {
            let Some(&pid) = pages.get(*page as usize) else { bail!("bad_page") };
            let (left, top) = frames.get(*page as usize).map(|f| f.dest_of_top(0.0)).unwrap_or((None, None));
            let num = |v: Option<f32>| v.map(Object::Real).unwrap_or(Object::Null);
            d.set("Dest", Object::Array(vec![Object::Reference(pid), Object::Name(b"XYZ".to_vec()), num(left), num(top), Object::Null]));
        }
    }
    Ok(())
}

/// Applique `op` à un PDF en clair ; `frames` : repère de chaque page affichée.
pub fn apply(plain: &[u8], op: &LinkOp, frames: &[Frame]) -> Result<Vec<u8>> {
    let mut doc = Document::load_mem(plain).context("lecture du document")?;
    if doc.is_encrypted() {
        bail!("encrypted");
    }
    let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
    let page = match op {
        LinkOp::Add { page, .. } | LinkOp::Update { page, .. } | LinkOp::Delete { page, .. } => *page,
    };
    let (Some(&pid), Some(frame)) = (pages.get(page as usize), frames.get(page as usize)) else { bail!("bad_page") };
    let (mut list, holder) = annots(&doc, pid);
    match op {
        LinkOp::Add { rect, target, .. } => {
            let (l, b, r, t) = rect_of(frame, *rect);
            if r - l < 1.0 || t - b < 1.0 {
                bail!("rectangle trop petit");
            }
            let mut d = Dictionary::new();
            d.set("Type", Object::Name(b"Annot".to_vec()));
            d.set("Subtype", Object::Name(b"Link".to_vec()));
            d.set("Rect", Object::Array(vec![Object::Real(l), Object::Real(b), Object::Real(r), Object::Real(t)]));
            d.set("Border", Object::Array(vec![Object::Integer(0), Object::Integer(0), Object::Integer(0)]));
            d.set("F", Object::Integer(4));
            d.set("P", Object::Reference(pid));
            let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
            d.set("NM", Object::String(format!("PDFReader-link-{nonce:x}").into_bytes(), StringFormat::Literal));
            set_target(&mut d, target, &pages, frames)?;
            let id = doc.add_object(Object::Dictionary(d));
            list.push(Object::Reference(id));
        }
        LinkOp::Update { rect, target, .. } => {
            let Some(i) = find(&doc, &list, rect_of(frame, *rect)) else { bail!("link_not_found") };
            match list[i].clone() {
                Object::Reference(r) => {
                    let d = doc.get_dictionary_mut(r)?;
                    let mut copy = d.clone();
                    set_target(&mut copy, target, &pages, frames)?;
                    *doc.get_dictionary_mut(r)? = copy;
                }
                Object::Dictionary(mut d) => {
                    set_target(&mut d, target, &pages, frames)?;
                    list[i] = Object::Dictionary(d);
                }
                _ => bail!("link_not_found"),
            }
        }
        LinkOp::Delete { rect, .. } => {
            let Some(i) = find(&doc, &list, rect_of(frame, *rect)) else { bail!("link_not_found") };
            list.remove(i);
        }
    }
    set_annots(&mut doc, pid, list, holder);
    doc.prune_objects();
    let mut out = Vec::new();
    doc.save_to(&mut out).context("écriture du document")?;
    Ok(out)
}
