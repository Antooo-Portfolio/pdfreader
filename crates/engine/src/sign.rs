//! Phase 2, « Signer avec un certificat » : écrit une signature numérique PAdES dans un PDF.
//!
//! Le fichier d'origine est gardé octet pour octet ; une mise à jour ajoutée à la fin contient le
//! champ, son dessin et la signature. Celle-ci couvre tout le fichier sauf elle-même (/ByteRange).
//! Les signatures déjà présentes restent valides.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use anyhow::{Context, Result, bail};
use lopdf::{Dictionary, Document, IncrementalDocument, Object, ObjectId, Stream, StringFormat, dictionary};

use crate::Frame;
use crate::formedit::{self, FieldKind};
use crate::surgery::dict_at;

/// Où signer et ce qu'on y voit.
pub struct Request<'a> {
    pub page: i32,
    pub frame: Frame,
    /// Champ de signature existant : rang de l'annotation sur la page. Sinon, un champ est créé.
    pub field: Option<i32>,
    /// [x, y, largeur, hauteur] depuis le haut de la page affichée (champ créé).
    pub rect: [f32; 4],
    pub name: &'a str,
    pub reason: &'a str,
    pub location: &'a str,
    /// Texte du cadre ; `text_image` le remplace s'il a des lettres absentes de la police standard.
    pub lines: &'a [String],
    pub text_image: Option<&'a [u8]>,
    /// Signature dessinée (PNG).
    pub picture: Option<&'a [u8]>,
    /// Certifier : ce que les autres pourront encore faire. 1 : rien ; 2 : remplir et signer ;
    /// 3 : remplir, signer et commenter. Seulement pour la première signature du document.
    pub certify: Option<u8>,
}

/// Le texte peut-il s'écrire avec la police standard ?
pub fn writable(s: &str) -> bool {
    s.chars().all(|c| c == '?' || formedit::win_ansi(c.encode_utf8(&mut [0; 4])) != b"?")
}

fn text_string(s: &str) -> Object {
    let clean: String = s.chars().filter(|c| !c.is_control()).take(500).collect();
    if clean.is_ascii() {
        return Object::String(clean.into_bytes(), StringFormat::Literal);
    }
    Object::String([0xFE, 0xFF].into_iter().chain(clean.encode_utf16().flat_map(u16::to_be_bytes)).collect(), StringFormat::Hexadecimal)
}

/// Date PDF, en temps universel.
fn date(ms: i64) -> String {
    let [y, m, d, h, mi, s] = crate::certs::civil(ms);
    format!("D:{y:04}{m:02}{d:02}{h:02}{mi:02}{s:02}Z")
}

/// Première signature du document (certification) : interdit-elle toute modification ?
fn locked(doc: &Document) -> bool {
    let at = |d: &Dictionary, k: &[u8]| dict_at(doc, d.get(k).ok());
    let Some(sig) = doc.catalog().ok().and_then(|c| at(c, b"Perms")).and_then(|p| at(&p, b"DocMDP")) else { return false };
    let refs = sig.get(b"Reference").ok().and_then(|r| doc.dereference(r).ok()).and_then(|(_, r)| r.as_array().ok().cloned()).unwrap_or_default();
    refs.iter().filter_map(|r| dict_at(doc, Some(r))).filter_map(|r| at(&r, b"TransformParams")).any(|p| p.get(b"P").and_then(|p| p.as_i64()).unwrap_or(2) == 1)
}

const MARK: &[u8] = b"PDFRDSIG";

/// Calcule la signature des parties données, mises bout à bout.
pub type SignFn<'a> = &'a dyn Fn(&[&[u8]]) -> Result<Vec<u8>>;

/// Signe `base` ; `room` : place réservée à la signature, calculée par `signer` sur les octets couverts.
/// Erreurs : « unreadable », « encrypted », « xfa », « certified », « signed_field », « not_a_signature »,
/// « already_signed » (certification qui ne serait pas la première signature).
pub fn sign(base: &[u8], req: &Request, room: usize, signer: SignFn) -> Result<Vec<u8>> {
    let mut doc = Document::load_mem(base).map_err(|e| anyhow::anyhow!("unreadable: {e}"))?;
    if doc.is_encrypted() {
        bail!("encrypted");
    }
    if locked(&doc) {
        bail!("certified");
    }
    if req.certify.is_some() && crate::signatures::is_signed(&doc) {
        bail!("already_signed");
    }
    let old_max = doc.max_id;
    let root = doc.trailer.get(b"Root").and_then(|r| r.as_reference()).map_err(|_| anyhow::anyhow!("unreadable: catalogue"))?;
    let page = formedit::page_id(&doc, req.page)?;
    // Objets existants modifiés : eux seuls sont réécrits, avec les nouveaux.
    let mut touched: BTreeSet<ObjectId> = BTreeSet::new();

    let widget = match req.field {
        Some(index) => {
            let (mut list, holder) = formedit::annots(&doc, page);
            let inline = usize::try_from(index).ok().and_then(|i| list.get(i)).is_some_and(|o| o.as_dict().is_ok());
            let id = formedit::target(&mut doc, &mut list, index)?;
            if formedit::kind_of(&doc, id) != Some(FieldKind::Signature) {
                bail!("not_a_signature");
            }
            if inline {
                formedit::set_annots(&mut doc, page, list, holder)?;
                touched.insert(holder.unwrap_or(page));
            }
            id
        }
        None => {
            let taken = formedit::names(&doc);
            let name = formedit::free_name("Signature", |n| taken.contains_key(n));
            let rect = formedit::place(&req.frame, req.rect)?;
            // Imprimée, et protégée d'un déplacement par mégarde.
            let mut d = dictionary! { "Type" => "Annot", "Subtype" => "Widget", "FT" => "Sig", "F" => 132, "P" => page, "Rect" => formedit::rect_object(rect), "T" => text_string(&name) };
            if req.frame.rot != 0 {
                d.set("MK", dictionary! { "R" => 90 * req.frame.rot as i64 });
            }
            let id = doc.add_object(d);
            let (mut list, holder) = formedit::annots(&doc, page);
            list.push(id.into());
            formedit::set_annots(&mut doc, page, list, holder)?;
            touched.insert(holder.unwrap_or(page));
            id
        }
    };
    let field = formedit::field_of(&doc, widget);
    register(&mut doc, root, field, req.field.is_none(), &mut touched)?;

    let mut sig = dictionary! {
        "Type" => "Sig", "Filter" => "Adobe.PPKLite", "SubFilter" => "ETSI.CAdES.detached",
        "ByteRange" => vec![Object::Integer(0), 9_999_999_999i64.into(), 9_999_999_999i64.into(), 9_999_999_999i64.into()],
        "Contents" => Object::String([MARK, &vec![0; room.max(64) - MARK.len()]].concat(), StringFormat::Hexadecimal),
        "M" => Object::string_literal(date(crate::certs::now_ms())),
        "Name" => text_string(req.name),
    };
    for (key, v) in [("Reason", req.reason), ("Location", req.location)] {
        if !v.trim().is_empty() {
            sig.set(key, text_string(v.trim()));
        }
    }
    if let Some(level) = req.certify {
        let params = dictionary! { "Type" => "TransformParams", "P" => i64::from(level.clamp(1, 3)), "V" => "1.2" };
        sig.set("Reference", vec![Object::from(dictionary! { "Type" => "SigRef", "TransformMethod" => "DocMDP", "TransformParams" => params })]);
    }
    let sig = doc.add_object(sig);
    if req.certify.is_some() {
        let mut perms = dict_at(&doc, doc.catalog()?.get(b"Perms").ok()).unwrap_or_default();
        perms.set("DocMDP", Object::Reference(sig));
        doc.catalog_mut()?.set("Perms", perms);
        touched.insert(root);
    }
    doc.get_dictionary_mut(field)?.set("V", Object::Reference(sig));
    let look = appearance(&mut doc, widget, req)?;
    let w = doc.get_dictionary_mut(widget)?;
    w.set("AP", dictionary! { "N" => look });
    w.remove(b"AS");
    touched.extend([field, widget]);

    // Mise à jour ajoutée au fichier.
    let written: Vec<(ObjectId, Object)> = doc.objects.iter().filter(|(id, _)| id.0 > old_max || touched.contains(id)).map(|(id, o)| (*id, o.clone())).collect();
    let max = doc.max_id;
    let mut inc = IncrementalDocument::create_from(base.to_vec(), doc);
    for (id, o) in written {
        inc.new_document.set_object(id, o);
    }
    inc.new_document.max_id = max;
    let mut out = Vec::with_capacity(base.len() + room * 2 + 65_536);
    inc.save_to(&mut out).context("écriture de la signature")?;
    drop(inc);
    if !out.starts_with(base) {
        bail!("le fichier d'origine a changé");
    }

    // Emplacements réservés, cherchés dans la partie ajoutée.
    let find = |out: &[u8], from: usize, what: &[u8]| out[from..].windows(what.len()).position(|w| w == what).map(|i| i + from);
    let hex: String = MARK.iter().map(|b| format!("{b:02X}")).collect();
    let start = find(&out, base.len(), format!("<{hex}").as_bytes()).context("emplacement de la signature introuvable")?;
    let end = find(&out, start, b">").context("emplacement de la signature introuvable")? + 1;
    let range = find(&out, base.len(), b"/ByteRange").context("étendue introuvable")?;
    let (open, close) = (find(&out, range, b"[").context("étendue introuvable")?, find(&out, range, b"]").context("étendue introuvable")?);
    let text = format!("0 {start} {end} {}", out.len() - end);
    let width = close - open - 1;
    if text.len() > width {
        bail!("étendue trop longue");
    }
    out[open + 1..close].copy_from_slice(format!("{text:<width$}").as_bytes());

    let cms = signer(&[&out[..start], &out[end..]])?;
    let place = &mut out[start + 1..end - 1];
    if cms.len() * 2 > place.len() {
        bail!("signature trop longue");
    }
    place.fill(b'0');
    for (slot, b) in place.as_chunks_mut::<2>().0.iter_mut().zip(&cms) {
        slot.copy_from_slice(format!("{b:02X}").as_bytes());
    }
    Ok(out)
}

/// Champ inscrit au formulaire, qui annonce une signature (/SigFlags : enregistrer sans réécrire).
fn register(doc: &mut Document, root: ObjectId, field: ObjectId, add: bool, touched: &mut BTreeSet<ObjectId>) -> Result<()> {
    let held = doc.catalog()?.get(b"AcroForm").ok().cloned();
    let at = held.as_ref().and_then(|o| o.as_reference().ok()).filter(|r| doc.get_dictionary(*r).is_ok());
    let mut form = dict_at(doc, held.as_ref()).unwrap_or_default();
    if form.has(b"XFA") {
        bail!("xfa");
    }
    if add {
        let shared = form.get(b"Fields").ok().and_then(|f| f.as_reference().ok()).filter(|r| doc.get_object(*r).is_ok_and(|o| o.as_array().is_ok()));
        if let Some(r) = shared {
            doc.get_object_mut(r)?.as_array_mut()?.push(field.into());
            touched.insert(r);
        } else {
            let mut list = form.get(b"Fields").ok().and_then(|f| f.as_array().ok().cloned()).unwrap_or_default();
            list.push(field.into());
            form.set("Fields", list);
        }
    }
    let flags = form.get(b"SigFlags").and_then(|f| f.as_i64()).unwrap_or(0);
    form.set("SigFlags", flags | 3);
    match at {
        Some(r) => {
            *doc.get_dictionary_mut(r)? = form;
            touched.insert(r);
        }
        None => {
            let id = doc.add_object(form);
            doc.catalog_mut()?.set("AcroForm", Object::Reference(id));
            touched.insert(root);
        }
    }
    Ok(())
}

/* ------------------------------------------------------------------ dessin */

/// Largeurs de Helvetica, de l'espace au tilde (millièmes).
#[rustfmt::skip]
const WIDTHS: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556,
    1015, 667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 278, 278, 278, 469, 556,
    333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584,
];

fn width(s: &str) -> f32 {
    s.chars().map(|c| f32::from((c as usize).checked_sub(32).and_then(|i| WIDTHS.get(i)).copied().unwrap_or(if c.is_uppercase() { 722 } else { 556 })) / 1000.0).sum()
}

/// Lignes coupées aux espaces pour tenir dans `max` (largeur pour un corps de 1).
fn wrap(lines: &[String], max: f32) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for l in lines.iter().filter(|l| !l.trim().is_empty()) {
        let mut cur = String::new();
        for word in l.split_whitespace() {
            let next = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
            if !cur.is_empty() && width(&next) > max {
                out.push(std::mem::replace(&mut cur, word.to_string()));
            } else {
                cur = next;
            }
        }
        out.push(cur);
    }
    out
}

/// Image PNG en objet PDF, transparence comprise ; renvoie aussi ses dimensions.
fn picture(doc: &mut Document, png: &[u8]) -> Result<(ObjectId, f32, f32)> {
    let img = image::load_from_memory_with_format(png, image::ImageFormat::Png).context("image illisible")?.to_rgba8();
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 || w > 4096 || h > 4096 {
        bail!("taille d'image refusée");
    }
    let (mut rgb, mut alpha) = (Vec::with_capacity((w * h * 3) as usize), Vec::with_capacity((w * h) as usize));
    for p in img.pixels() {
        rgb.extend_from_slice(&p.0[..3]);
        alpha.push(p.0[3]);
    }
    let mut add = |space: &str, data: Vec<u8>, mask: Option<ObjectId>| {
        let mut d = dictionary! { "Type" => "XObject", "Subtype" => "Image", "Width" => w as i64, "Height" => h as i64, "ColorSpace" => space, "BitsPerComponent" => 8 };
        if let Some(m) = mask {
            d.set("SMask", Object::Reference(m));
        }
        let mut s = Stream::new(d, data);
        let _ = s.compress();
        doc.add_object(s)
    };
    let mask = add("DeviceGray", alpha, None);
    Ok((add("DeviceRGB", rgb, Some(mask)), w as f32, h as f32))
}

/// Dessin du cadre : signature dessinée à gauche (ou en haut d'un cadre étroit), texte à côté.
fn appearance(doc: &mut Document, widget: ObjectId, req: &Request) -> Result<ObjectId> {
    let (l, b, r, t) = formedit::rect_of(doc, widget).unwrap_or_default();
    let turn = dict_at(doc, doc.get_dictionary(widget)?.get(b"MK").ok()).and_then(|m| m.get(b"R").and_then(|r| r.as_i64()).ok()).unwrap_or(0).rem_euclid(360) / 90;
    let (cw, ch) = (r - l, t - b);
    let (w, h) = if turn % 2 == 1 { (ch, cw) } else { (cw, ch) };
    let matrix = match turn {
        1 => [0.0, 1.0, -1.0, 0.0, cw, 0.0],
        2 => [-1.0, 0.0, 0.0, -1.0, cw, ch],
        3 => [0.0, -1.0, 1.0, 0.0, 0.0, ch],
        _ => [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
    };
    let mut s = String::new();
    let mut images = Dictionary::new();
    let mut resources = Dictionary::new();
    // Champ invisible (sans surface) : rien à dessiner.
    if w > 4.0 && h > 4.0 {
        let pad = (w.min(h) * 0.06).clamp(1.0, 4.0);
        let whole = [pad, pad, w - 2.0 * pad, h - 2.0 * pad];
        let words = !req.lines.is_empty() || req.text_image.is_some();
        // [x, y, largeur, hauteur], y vers le haut.
        let (drawn, text) = match (req.picture.is_some(), words) {
            (true, true) if w > h * 1.6 => ([whole[0], whole[1], whole[2] * 0.42, whole[3]], [whole[0] + whole[2] * 0.46, whole[1], whole[2] * 0.54, whole[3]]),
            (true, true) => ([whole[0], whole[1] + whole[3] * 0.48, whole[2], whole[3] * 0.52], [whole[0], whole[1], whole[2], whole[3] * 0.44]),
            _ => (whole, whole),
        };
        let mut paint = |doc: &mut Document, png: &[u8], area: [f32; 4], name: &str, center: bool| -> Result<()> {
            let (id, iw, ih) = picture(doc, png)?;
            let k = (area[2] / iw).min(area[3] / ih);
            let (dw, dh) = (iw * k, ih * k);
            let x = if center { area[0] + (area[2] - dw) / 2.0 } else { area[0] };
            images.set(name, Object::Reference(id));
            write!(s, "q {dw:.2} 0 0 {dh:.2} {x:.2} {:.2} cm /{name} Do Q ", area[1] + (area[3] - dh) / 2.0)?;
            Ok(())
        };
        if let Some(png) = req.picture {
            paint(doc, png, drawn, "Dessin", true)?;
        }
        if let Some(png) = req.text_image {
            paint(doc, png, text, "Texte", false)?;
        } else if words {
            // Plus grand corps qui tient, de 11 à 3 points.
            let fits = |size: f32| {
                let lines = wrap(req.lines, text[2] / size);
                let ok = lines.len() as f32 * size * 1.18 <= text[3] && lines.iter().all(|l| width(l) * size <= text[2]);
                (ok, lines)
            };
            let size = (6..=22).rev().map(|n| n as f32 / 2.0).find(|n| fits(*n).0).unwrap_or(3.0);
            let lines = fits(size).1;
            let lead = size * 1.18;
            let top = text[1] + (text[3] + lines.len() as f32 * lead) / 2.0 - size * 0.9;
            write!(s, "q {:.2} {:.2} {:.2} {:.2} re W n BT /Helv {size:.1} Tf 0 g {lead:.2} TL {:.2} {top:.2} Td ", text[0], text[1], text[2], text[3], text[0])?;
            for l in &lines {
                s.push('<');
                formedit::win_ansi(l).iter().try_for_each(|b| write!(s, "{b:02X}"))?;
                s.push_str("> Tj T* ");
            }
            s.push_str("ET Q ");
            let font = doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica", "Encoding" => "WinAnsiEncoding" });
            resources.set("Font", dictionary! { "Helv" => font });
        }
    }
    if !images.is_empty() {
        resources.set("XObject", images);
    }
    let d = dictionary! {
        "Type" => "XObject", "Subtype" => "Form", "FormType" => 1,
        "BBox" => vec![0.into(), 0.into(), Object::Real(w), Object::Real(h)],
        "Matrix" => matrix.iter().map(|v| Object::Real(*v)).collect::<Vec<_>>(),
        "Resources" => resources,
    };
    Ok(doc.add_object(Stream::new(d, s.into_bytes())))
}
