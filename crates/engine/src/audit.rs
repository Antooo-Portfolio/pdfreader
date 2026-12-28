//! Phase 2, « Ce qui prend de la place » : part de chaque famille d'objets dans un fichier PDF, telle qu'elle y est
//! écrite (octets du fichier, compression comprise), et images les plus lourdes.
//!
//! La place d'un objet est mesurée dans le fichier, de son début à son « endobj ». Celle d'un flux d'objets est
//! partagée entre les objets qu'il contient. Ce qui n'appartient à aucun objet encore utilisé est un reste
//! d'anciennes versions (enregistrements successifs) ou la structure du fichier (table des références).

use std::collections::{HashMap, HashSet, VecDeque};

use anyhow::{Context, Result, bail};
use lopdf::content::Content;
use lopdf::xref::XrefEntry;
use lopdf::{Dictionary, Document, Object, ObjectId};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Images,
    Fonts,
    /// Texte et dessins des pages.
    Content,
    /// Commentaires et champs de formulaire, avec leur aspect.
    Annots,
    Attachments,
    /// Balises d'accessibilité.
    Tags,
    /// Métadonnées, vignettes et données privées d'autres logiciels.
    Metadata,
    /// Versions précédentes et objets que plus rien n'utilise.
    Leftovers,
    /// Pages, signets, couleurs, table des références.
    Structure,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Part {
    pub kind: Kind,
    pub bytes: u64,
    /// Nombre d'images, de polices ou de fichiers joints ; 0 pour les autres familles.
    pub count: u32,
}

/// Une des images les plus lourdes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BigImage {
    /// Première page où elle se trouve.
    pub page: Option<u32>,
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
    /// Résolution là où elle est posée le plus grand, si on la connaît.
    pub dpi: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Audit {
    pub total: u64,
    /// De la plus lourde à la plus légère ; leur somme est `total`.
    pub parts: Vec<Part>,
    pub images: Vec<BigImage>,
}

const BIGGEST: usize = 5;
/// Contenu d'une page décompressé, au plus (octets).
const MAX_CONTENT: usize = 200 << 20;

pub(crate) fn name<'a>(d: &'a Dictionary, key: &[u8]) -> Option<&'a [u8]> {
    d.get(key).ok().and_then(|o| o.as_name().ok())
}

pub(crate) fn resolve<'a>(doc: &'a Document, mut o: &'a Object) -> Option<&'a Object> {
    for _ in 0..16 {
        match o {
            Object::Reference(id) => o = doc.objects.get(id)?,
            _ => return Some(o),
        }
    }
    None
}

pub(crate) fn dict_of<'a>(doc: &'a Document, o: &'a Object) -> Option<&'a Dictionary> {
    match resolve(doc, o)? {
        Object::Dictionary(d) => Some(d),
        Object::Stream(s) => Some(&s.dict),
        _ => None,
    }
}

/// Références contenues dans un objet, sauf sous les clés qui remontent (page, parent).
fn refs(o: &Object, down: bool, out: &mut Vec<ObjectId>) {
    let dict = |d: &Dictionary, out: &mut Vec<ObjectId>| {
        for (k, v) in d.iter() {
            if !(down && matches!(k.as_slice(), b"Parent" | b"P" | b"Pg" | b"Page" | b"Dest" | b"D" | b"A" | b"Popup" | b"IRT" | b"StructParent")) {
                refs(v, down, out);
            }
        }
    };
    match o {
        Object::Reference(id) => out.push(*id),
        Object::Array(a) => a.iter().for_each(|x| refs(x, down, out)),
        Object::Dictionary(d) => dict(d, out),
        Object::Stream(s) => dict(&s.dict, out),
        _ => {}
    }
}

/// Objets atteints depuis `from`, `seen` compris.
fn reach(doc: &Document, from: &Object, down: bool, seen: &mut HashSet<ObjectId>) -> Vec<ObjectId> {
    let (mut todo, mut out, mut buf) = (VecDeque::new(), Vec::new(), Vec::new());
    refs(from, down, &mut buf);
    todo.extend(buf.drain(..));
    while let Some(id) = todo.pop_front() {
        let Some(o) = doc.objects.get(&id).filter(|_| seen.insert(id)) else { continue };
        out.push(id);
        refs(o, down, &mut buf);
        todo.extend(buf.drain(..));
    }
    out
}

pub(crate) fn is_image(o: &Object) -> bool {
    matches!(o, Object::Stream(s) if name(&s.dict, b"Subtype") == Some(b"Image"))
}

/// Taille d'un objet écrit sans compression, à peu près.
fn weight(o: &Object) -> u64 {
    let dict = |d: &Dictionary| d.iter().map(|(k, v)| k.len() as u64 + 2 + weight(v)).sum::<u64>() + 4;
    match o {
        Object::Null | Object::Boolean(_) | Object::Integer(_) => 4,
        Object::Real(_) => 7,
        Object::Name(n) => n.len() as u64 + 2,
        Object::String(s, _) => s.len() as u64 + 2,
        Object::Reference(_) => 8,
        Object::Array(a) => a.iter().map(weight).sum::<u64>() + 2,
        Object::Dictionary(d) => dict(d),
        Object::Stream(s) => dict(&s.dict) + s.content.len() as u64,
    }
}

fn find(bytes: &[u8], word: &[u8], from: usize) -> Option<usize> {
    bytes.get(from..)?.windows(word.len()).position(|w| w == word).map(|i| from + i)
}

/// Famille de chaque objet : la première qui le réclame l'emporte.
fn families(doc: &Document) -> HashMap<ObjectId, Kind> {
    let mut kinds: HashMap<ObjectId, Kind> = HashMap::new();
    let mut claim = |from: &Object, kind: Kind, deep: bool| {
        let mut ids = Vec::new();
        if deep {
            ids = reach(doc, from, true, &mut HashSet::new());
        } else {
            refs(from, true, &mut ids);
        }
        for id in ids {
            // Une image reste une image, où qu'elle soit employée.
            let own = doc.objects.get(&id).is_some_and(is_image) && kind != Kind::Metadata;
            kinds.entry(id).or_insert(if own { Kind::Images } else { kind });
        }
    };
    let mut fonts = Vec::new();
    for (id, o) in &doc.objects {
        let d = match o {
            Object::Dictionary(d) => d,
            Object::Stream(s) => &s.dict,
            _ => continue,
        };
        for key in [&b"Metadata"[..], b"PieceInfo", b"Thumb"] {
            if let Ok(v) = d.get(key) {
                claim(v, Kind::Metadata, key == b"PieceInfo");
            }
        }
        if let Ok(v) = d.get(b"EF") {
            claim(v, Kind::Attachments, true);
        }
        if name(d, b"Type") == Some(b"Font") || d.has(b"FontDescriptor") {
            fonts.push((*id, o));
        }
    }
    for (id, o) in fonts {
        claim(&Object::Reference(id), Kind::Fonts, false);
        claim(o, Kind::Fonts, true);
    }
    if let Some(tags) = doc.trailer.get(b"Root").ok().and_then(|o| dict_of(doc, o)).and_then(|root| root.get(b"StructTreeRoot").ok()) {
        // Un élément désigne ses commentaires (/OBJR) : ils ne sont pas des balises.
        for id in reach(doc, tags, true, &mut HashSet::new()) {
            let tag = doc.objects.get(&id).is_some_and(|o| match o {
                Object::Dictionary(d) => !d.has(b"Rect") && !matches!(name(d, b"Type"), Some(b"Page" | b"Annot" | b"Font")),
                o => !matches!(o, Object::Stream(_)),
            });
            if tag {
                kinds.entry(id).or_insert(Kind::Tags);
            }
        }
    }
    let mut annots = Vec::new();
    for pid in doc.page_iter() {
        let Ok(d) = doc.get_dictionary(pid) else { continue };
        if let Ok(a) = d.get(b"Annots") {
            annots.push(a);
        }
        for id in doc.get_page_contents(pid) {
            kinds.entry(id).or_insert(Kind::Content);
        }
    }
    for a in annots {
        // Aspects compris ; les polices sont déjà comptées à part.
        for id in reach(doc, a, true, &mut HashSet::new()) {
            let image = doc.objects.get(&id).is_some_and(is_image);
            kinds.entry(id).or_insert(if image { Kind::Images } else { Kind::Annots });
        }
    }
    for (id, o) in &doc.objects {
        let kind = match o {
            Object::Stream(s) => match (name(&s.dict, b"Type"), name(&s.dict, b"Subtype")) {
                (_, Some(b"Image")) => Kind::Images,
                (_, Some(b"Form")) => Kind::Content,
                (Some(b"Font" | b"CMap"), _) => Kind::Fonts,
                _ if s.dict.has(b"PatternType") => Kind::Content,
                _ => Kind::Structure,
            },
            Object::Dictionary(d) if d.has(b"FT") => Kind::Annots,
            _ => Kind::Structure,
        };
        kinds.entry(*id).or_insert(kind);
    }
    kinds
}

/// Octets de chaque objet dans le fichier, flux d'objets partagés entre leurs objets.
fn sizes(doc: &Document, bytes: &[u8]) -> HashMap<ObjectId, u64> {
    let ids: HashMap<u32, ObjectId> = doc.objects.keys().map(|id| (id.0, *id)).collect();
    let mut starts: Vec<(usize, u32)> = Vec::new();
    let mut inside: HashMap<u32, Vec<ObjectId>> = HashMap::new();
    for (n, e) in &doc.reference_table.entries {
        match e {
            XrefEntry::Normal { offset, .. } if (*offset as usize) < bytes.len() => starts.push((*offset as usize, *n)),
            XrefEntry::Compressed { container, .. } => inside.entry(*container).or_default().extend(ids.get(n)),
            _ => {}
        }
    }
    starts.sort_unstable();
    starts.dedup_by_key(|s| s.0);
    let mut out = HashMap::new();
    for (i, (at, n)) in starts.iter().enumerate() {
        let limit = starts.get(i + 1).map_or(bytes.len(), |s| s.0);
        // Le contenu d'un flux peut contenir n'importe quoi : il est sauté.
        let skip = match ids.get(n).and_then(|id| doc.objects.get(id)) {
            Some(Object::Stream(s)) => s.content.len(),
            _ => 0,
        };
        let end = find(&bytes[..limit], b"endobj", (at + skip).min(limit)).map_or(limit, |e| e + 6);
        let size = (end - at) as u64;
        if let Some(members) = inside.get(n) {
            let whole: u64 = members.iter().map(|id| weight(&doc.objects[id])).sum::<u64>().max(1);
            for id in members {
                *out.entry(*id).or_insert(0) += size * weight(&doc.objects[id]) / whole;
            }
        } else if let Some(id) = ids.get(n) {
            *out.entry(*id).or_insert(0) += size;
        }
    }
    out
}

/// Plus grande taille d'une image sur les pages, en points (largeur, hauteur).
#[derive(Default)]
pub(crate) struct Placements {
    pub(crate) shown: HashMap<ObjectId, (f32, f32)>,
    /// Images employées là où on ne sait pas mesurer (motif, commentaire, contenu illisible).
    pub(crate) unknown: HashSet<ObjectId>,
}

type Matrix = [f32; 6];

fn mul(a: &Matrix, b: &Matrix) -> Matrix {
    [a[0] * b[0] + a[1] * b[2], a[0] * b[1] + a[1] * b[3], a[2] * b[0] + a[3] * b[2], a[2] * b[1] + a[3] * b[3], a[4] * b[0] + a[5] * b[2] + b[4], a[4] * b[1] + a[5] * b[3] + b[5]]
}

fn matrix(o: &[Object]) -> Option<Matrix> {
    let v: Vec<f32> = o.iter().filter_map(|x| x.as_float().ok()).collect();
    v.try_into().ok()
}

/// Images et formulaires nommés par des ressources.
fn xobjects(doc: &Document, resources: &Dictionary) -> HashMap<Vec<u8>, ObjectId> {
    let Some(x) = resources.get(b"XObject").ok().and_then(|o| dict_of(doc, o)) else { return HashMap::new() };
    x.iter().filter_map(|(k, v)| Some((k.clone(), v.as_reference().ok()?))).collect()
}

struct Walk<'a> {
    doc: &'a Document,
    out: Placements,
    walked: HashSet<ObjectId>,
}

impl Walk<'_> {
    /// Suit les transformations d'un contenu ; faux s'il est illisible.
    fn content(&mut self, content: &[u8], names: &HashMap<Vec<u8>, ObjectId>, base: Matrix, depth: u32) -> bool {
        let Ok(ops) = Content::decode(content) else { return false };
        let (mut m, mut stack) = (base, Vec::new());
        for op in &ops.operations {
            match op.operator.as_str() {
                "q" if stack.len() < 256 => stack.push(m),
                "Q" => m = stack.pop().unwrap_or(m),
                "cm" => {
                    if let Some(c) = matrix(&op.operands) {
                        m = mul(&c, &m);
                    }
                }
                "Do" => {
                    let Some(id) = op.operands.first().and_then(|o| o.as_name().ok()).and_then(|n| names.get(n)) else { continue };
                    self.draw(*id, m, names, depth);
                }
                _ => {}
            }
        }
        true
    }

    fn draw(&mut self, id: ObjectId, m: Matrix, names: &HashMap<Vec<u8>, ObjectId>, depth: u32) {
        let doc = self.doc;
        let Some(Object::Stream(s)) = doc.objects.get(&id) else { return };
        if name(&s.dict, b"Subtype") == Some(b"Image") {
            let e = self.out.shown.entry(id).or_default();
            *e = (e.0.max(m[0].hypot(m[1])), e.1.max(m[2].hypot(m[3])));
            return;
        }
        // Formulaire : ses ressources, sinon celles de la page.
        let own = s.dict.get(b"Resources").ok().and_then(|o| dict_of(doc, o)).map(|r| xobjects(doc, r));
        let names = own.as_ref().unwrap_or(names);
        if names.is_empty() {
            self.walked.insert(id);
            return;
        }
        let inner = s.dict.get(b"Matrix").ok().and_then(|o| resolve(doc, o)).and_then(|o| o.as_array().ok()).and_then(|a| matrix(a));
        let text = s.get_plain_content_with_limit(MAX_CONTENT).unwrap_or_default();
        if depth < 8 && self.content(&text, names, inner.map_or(m, |i| mul(&i, &m)), depth + 1) {
            self.walked.insert(id);
        }
    }
}

/// Taille des images là où elles sont posées.
pub(crate) fn placements(doc: &Document) -> Placements {
    let mut w = Walk { doc, out: Placements::default(), walked: HashSet::new() };
    for pid in doc.page_iter() {
        let Ok((own, inherited)) = doc.get_page_resources(pid) else { continue };
        let mut names = HashMap::new();
        for r in inherited.iter().rev().filter_map(|id| doc.get_dictionary(*id).ok()).chain(own) {
            names.extend(xobjects(doc, r));
        }
        if names.is_empty() {
            continue;
        }
        let unit = doc.get_dictionary(pid).ok().and_then(|d| d.get(b"UserUnit").ok()).and_then(|o| o.as_float().ok()).filter(|u| *u > 0.0).unwrap_or(1.0);
        if !w.content(&doc.get_page_content_with_limit(pid, MAX_CONTENT).unwrap_or_default(), &names, [unit, 0.0, 0.0, unit, 0.0, 0.0], 0) {
            w.out.unknown.extend(names.values());
        }
    }
    // Ressources d'un contenu qui n'a pas été suivi : commentaire, motif, police dessinée.
    for (id, o) in &doc.objects {
        let d = match o {
            Object::Stream(s) => &s.dict,
            Object::Dictionary(d) if name(d, b"Type") == Some(b"Font") => d,
            _ => continue,
        };
        if !w.walked.contains(id) && let Some(r) = d.get(b"Resources").ok().and_then(|r| dict_of(doc, r)) {
            w.out.unknown.extend(xobjects(doc, r).values());
        }
    }
    // Un masque de transparence a la taille de son image.
    for (id, o) in &doc.objects {
        let Object::Stream(s) = o else { continue };
        for mask in [&b"SMask"[..], b"Mask"].iter().filter_map(|k| s.dict.get(k).ok()?.as_reference().ok()) {
            if w.out.unknown.contains(id) {
                w.out.unknown.insert(mask);
            } else if let Some(&(x, y)) = w.out.shown.get(id) {
                let e = w.out.shown.entry(mask).or_default();
                *e = (e.0.max(x), e.1.max(y));
            }
        }
    }
    w.out
}

impl Placements {
    /// Résolution (points par pouce) d'une image là où elle est posée le plus grand.
    pub(crate) fn dpi(&self, id: &ObjectId, width: i64, height: i64) -> Option<f32> {
        let &(w, h) = self.shown.get(id).filter(|_| !self.unknown.contains(id))?;
        (w > 0.1 && h > 0.1).then(|| (width as f32 / w).max(height as f32 / h) * 72.0)
    }
}

/// Mesure un fichier PDF, tel qu'il est sur le disque.
pub fn audit(bytes: &[u8]) -> Result<Audit> {
    let doc = Document::load_mem(bytes).context("lecture du document")?;
    if doc.is_encrypted() || doc.trailer.has(b"Encrypt") {
        bail!("encrypted");
    }
    let mut live = HashSet::new();
    reach(&doc, &Object::Dictionary(doc.trailer.clone()), false, &mut live);
    let (kinds, sizes) = (families(&doc), sizes(&doc, bytes));
    let mut sums: HashMap<Kind, (u64, u32)> = HashMap::new();
    let mut used = 0;
    for (id, size) in &sizes {
        let o = &doc.objects[id];
        let table = matches!(o, Object::Stream(s) if matches!(name(&s.dict, b"Type"), Some(b"XRef" | b"ObjStm")));
        let kind = match kinds.get(id) {
            _ if table => Kind::Structure,
            Some(k) if live.contains(id) => *k,
            _ => Kind::Leftovers,
        };
        let one = match kind {
            Kind::Images => is_image(o),
            Kind::Attachments => matches!(o, Object::Stream(_)),
            Kind::Fonts => o.as_dict().is_ok_and(|d| name(d, b"Type") == Some(b"Font") && !matches!(name(d, b"Subtype"), Some(b"CIDFontType0" | b"CIDFontType2"))),
            _ => false,
        };
        let e = sums.entry(kind).or_default();
        *e = (e.0 + size, e.1 + one as u32);
        used += size;
    }
    let total = bytes.len() as u64;
    // Hors des objets : table des références, ou restes d'anciennes versions s'il y en a eu.
    let rest = total.saturating_sub(used);
    let head = &bytes[..bytes.len().min(2048)];
    let ends = bytes.windows(5).filter(|w| *w == b"%%EOF").count() - usize::from(find(head, b"/Linearized", 0).is_some() && find(bytes, b"%%EOF", 0).is_some());
    sums.entry(if ends > 1 { Kind::Leftovers } else { Kind::Structure }).or_default().0 += rest;
    let mut parts: Vec<Part> = sums.into_iter().filter(|(_, (bytes, _))| *bytes > 0).map(|(kind, (bytes, count))| Part { kind, bytes, count }).collect();
    parts.sort_by_key(|p| std::cmp::Reverse(p.bytes));

    let mut heavy: Vec<(ObjectId, u64)> = sizes.iter().filter(|(id, _)| live.contains(id) && kinds.get(id) == Some(&Kind::Images) && is_image(&doc.objects[id])).map(|(id, s)| (*id, *s)).collect();
    heavy.sort_by_key(|h| (std::cmp::Reverse(h.1), h.0));
    heavy.truncate(BIGGEST);
    let mut images = Vec::new();
    if !heavy.is_empty() {
        let place = placements(&doc);
        let wanted: HashSet<ObjectId> = heavy.iter().map(|h| h.0).collect();
        let mut first: HashMap<ObjectId, u32> = HashMap::new();
        // Chaque objet n'est visité qu'une fois : la première page qui l'emploie le garde.
        let mut seen = HashSet::new();
        for (n, pid) in doc.page_iter().enumerate() {
            seen.insert(pid);
            let Some(page) = doc.objects.get(&pid) else { continue };
            for id in reach(&doc, page, true, &mut seen).into_iter().filter(|id| wanted.contains(id)) {
                first.entry(id).or_insert(n as u32);
            }
        }
        for (id, bytes) in heavy {
            let Ok(d) = doc.objects[&id].as_stream().map(|s| &s.dict) else { continue };
            let side = |k: &[u8]| d.get(k).ok().and_then(|o| resolve(&doc, o)).and_then(|o| o.as_i64().ok()).unwrap_or(0).clamp(0, 1 << 30);
            let (width, height) = (side(b"Width"), side(b"Height"));
            images.push(BigImage { page: first.get(&id).copied(), width: width as u32, height: height as u32, bytes, dpi: place.dpi(&id, width, height).map(|d| d.round() as u32) });
        }
    }
    Ok(Audit { total, parts, images })
}
