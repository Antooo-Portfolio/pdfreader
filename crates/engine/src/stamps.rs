//! Phase 2, « Filigrane, en-têtes et pieds de page » : texte répété sur les pages choisies —
//! filigrane (texte ou image, diagonal ou horizontal, transparent, devant ou derrière la page), fond
//! de page (couleur ou image), en-tête et pied de page à gauche, au centre et à droite, avec des
//! champs remplacés page par page ({page}, {pages}, {date}, {fichier}).
//!
//! Tout est placé par rapport à la page telle qu'elle s'affiche (rotation /Rotate comprise). Les
//! objets ajoutés portent la marque « PDFReaderStamp » et le réglage complet : appliquer de
//! nouveau remplace l'ancien jeu, et on peut tout retirer.
//!
//! PDFium n'écrit qu'à la suite du contenu et recopie une image pour chaque page. Les images et ce
//! qui passe derrière la page sont donc écrits dans le fichier (voir `lay`) : un seul groupe partagé
//! par toutes les pages, dans des flux à part ; le contenu d'origine n'est pas touché.

use std::collections::HashMap;
use std::ffi::c_ulong;
use std::path::Path;

use anyhow::{Context, Result, bail};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use pdfium_render::prelude::*;
use serde::{Deserialize, Serialize};

use crate::Frame;
use crate::content::{Matrix, cm, mul, num, scan};
use crate::pagetext::{Family, FontCache, TextStyle};
use crate::surgery::{Parts, dict_at, resources};

pub(crate) const MARK: &str = "PDFReaderStamp";
/// Noms des ressources ajoutées aux pages : groupes du filigrane et du fond, leurs opacités.
const WATERMARK: &str = "PRStampWm";
const BACKGROUND: &str = "PRStampBg";
const WATERMARK_GS: &str = "PRStampWmGs";
const BACKGROUND_GS: &str = "PRStampBgGs";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Watermark {
    pub text: String,
    pub size: f32,
    pub color: [u8; 3],
    /// Opacité, de 0,05 à 1.
    pub opacity: f32,
    pub diagonal: bool,
    /// Image à la place du texte : son fichier, ou vide pour celle que le document contient déjà (le
    /// chemin n'est jamais écrit dans le document).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// Place prise par l'image, en part de la page (0,05 à 1).
    #[serde(default = "half")]
    pub scale: f32,
    /// Dessiné avant le contenu de la page.
    #[serde(default)]
    pub behind: bool,
}

fn half() -> f32 {
    0.5
}

impl Watermark {
    fn is_empty(&self) -> bool {
        self.image.is_none() && self.text.trim().is_empty()
    }
}

/// Fond de page : une image qui couvre la page si elle est donnée (comme [`Watermark::image`]), sinon
/// une couleur.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Background {
    pub color: [u8; 3],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    pub opacity: f32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Band {
    pub left: String,
    pub center: String,
    pub right: String,
}

impl Band {
    fn is_empty(&self) -> bool {
        self.left.trim().is_empty() && self.center.trim().is_empty() && self.right.trim().is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StampConfig {
    pub watermark: Option<Watermark>,
    #[serde(default)]
    pub background: Option<Background>,
    pub header: Band,
    pub footer: Band,
    /// Taille du texte des en-têtes et pieds de page.
    pub size: f32,
    pub color: [u8; 3],
    /// Distance au bord de la page (points).
    pub margin: f32,
    /// Pages concernées (index à partir de 0) ; vide : toutes.
    pub pages: Vec<i32>,
    /// Numéro donné à la première page (numérotation qui ne commence pas à 1).
    pub first_number: i32,
}

/// Valeurs des champs pour une page.
pub struct Fields<'a> {
    pub page: i32,
    pub pages: i32,
    pub date: &'a str,
    pub file: &'a str,
}

pub fn fill(template: &str, f: &Fields) -> String {
    template.replace("{page}", &f.page.to_string()).replace("{pages}", &f.pages.to_string()).replace("{date}", f.date).replace("{fichier}", f.file).replace("{file}", f.file)
}

fn utf16(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

unsafe fn mark_named(b: &dyn PdfiumLibraryBindings, obj: FPDF_PAGEOBJECT, name: &str) -> Option<FPDF_PAGEOBJECTMARK> {
    let n = unsafe { b.FPDFPageObj_CountMarks(obj) };
    for i in 0..n {
        let m = unsafe { b.FPDFPageObj_GetMark(obj, i as c_ulong) };
        if m.is_null() {
            continue;
        }
        let mut len: c_ulong = 0;
        unsafe { b.FPDFPageObjMark_GetName(m, std::ptr::null_mut(), 0, &mut len) };
        let mut buf = vec![0u16; len as usize / 2 + 1];
        unsafe { b.FPDFPageObjMark_GetName(m, buf.as_mut_ptr() as _, (buf.len() * 2) as c_ulong, &mut len) };
        if utf16(&buf) == name {
            return Some(m);
        }
    }
    None
}

/// Objet ajouté à la page par un réglage de cette boîte ?
pub(crate) fn is_ours(obj: FPDF_PAGEOBJECT) -> bool {
    marked(obj, MARK)
}

fn marked(obj: FPDF_PAGEOBJECT, mark: &str) -> bool {
    unsafe { mark_named(raw_bindings(), obj, mark) }.is_some()
}

/// Retire les objets qui portent cette marque ; renvoie leur nombre.
pub(crate) fn remove_page(page: &PdfPage, mark: &str) -> usize {
    let b = raw_bindings();
    let h = page.raw_handle();
    let mut n = 0;
    let count = unsafe { b.FPDFPage_CountObjects(h) };
    for i in (0..count).rev() {
        let obj = unsafe { b.FPDFPage_GetObject(h, i) };
        if !obj.is_null() && marked(obj, mark) && unsafe { b.FPDFPage_RemoveObject(h, obj) } != 0 {
            unsafe { b.FPDFPageObj_Destroy(obj) };
            n += 1;
        }
    }
    n
}

/// Réglage déjà appliqué au document (lu sur le premier objet marqué trouvé), pour reprendre la
/// boîte là où on l'avait laissée.
pub fn current(doc: &PdfDocument) -> Option<StampConfig> {
    noted(doc, MARK)
}

/// Réglage gardé sur le premier objet qui porte cette marque.
pub(crate) fn noted<T: serde::de::DeserializeOwned>(doc: &PdfDocument, mark: &str) -> Option<T> {
    let b = raw_bindings();
    for page in doc.pages().iter() {
        let h = page.raw_handle();
        let count = unsafe { b.FPDFPage_CountObjects(h) };
        for i in 0..count {
            let obj = unsafe { b.FPDFPage_GetObject(h, i) };
            if obj.is_null() {
                continue;
            }
            let Some(m) = (unsafe { mark_named(b, obj, mark) }) else { continue };
            let mut len: c_ulong = 0;
            if unsafe { b.FPDFPageObjMark_GetParamStringValue(m, "c", std::ptr::null_mut(), 0, &mut len) } == 0 || len == 0 {
                continue;
            }
            let mut buf = vec![0u16; len as usize / 2 + 1];
            unsafe { b.FPDFPageObjMark_GetParamStringValue(m, "c", buf.as_mut_ptr() as _, (buf.len() * 2) as c_ulong, &mut len) };
            if let Some(json) = crate::pagetext::unhex(&utf16(&buf))
                && let Ok(c) = serde_json::from_str(&json)
            {
                return Some(c);
            }
        }
    }
    None
}

/// Place un texte : `anchor` (0 gauche, 0,5 centre, 1 droite) au point affiché (xd, yd = ligne de
/// base), avec une rotation supplémentaire `extra` (degrés) autour de ce point. L'objet porte la marque `mark`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn place(mark: &str, doc: &PdfDocument, page: &PdfPage, fonts: &mut FontCache, text: &str, style: &TextStyle, alpha: u8, frame: &crate::Frame, xd: f32, yd: f32, anchor: f32, extra: f32, config_json: Option<&str>) -> Result<()> {
    let b = raw_bindings();
    let obj = crate::pagetext::new_text_object(doc, fonts, text, style)?;
    let (mut l, mut bt, mut r, mut t) = (0f32, 0f32, 0f32, 0f32);
    unsafe { b.FPDFPageObj_GetBounds(obj, &mut l, &mut bt, &mut r, &mut t) };
    let width = r - l;
    let (x, y) = frame.to_content(xd, frame.height() - yd);
    let a = (frame.angle() + extra).to_radians();
    let (cos, sin) = (a.cos() as f64, a.sin() as f64);
    // Décalage le long de la ligne de base pour l'alignement, puis rotation et placement.
    let shift = -(width * anchor) as f64;
    unsafe {
        b.FPDFPageObj_Transform(obj, 1.0, 0.0, 0.0, 1.0, shift, 0.0);
        b.FPDFPageObj_Transform(obj, cos, sin, -sin, cos, x as f64, y as f64);
        let [cr, cg, cb] = style.color;
        b.FPDFPageObj_SetFillColor(obj, cr as u32, cg as u32, cb as u32, alpha as u32);
        let m = b.FPDFPageObj_AddMark(obj, mark);
        if let Some(c) = config_json {
            b.FPDFPageObjMark_SetStringParam(doc.raw_handle(), obj, m, "c", c);
        }
        b.FPDFPage_InsertObject(page.raw_handle(), obj);
    }
    Ok(())
}

/// Réglage appliqué.
pub struct Applied<'a> {
    /// Pages touchées.
    pub count: usize,
    /// Document à employer à la place de l'ancien, quand il a fallu le réécrire.
    pub doc: Option<PdfDocument<'a>>,
}

/// Applique le réglage (en remplaçant l'éventuel jeu précédent). `file` et `date` remplissent
/// {fichier} et {date}. En cas d'erreur, le document peut rester à moitié modifié.
pub fn apply<'a>(pdfium: &'a Pdfium, doc: &PdfDocument, fonts: &mut FontCache, config: &StampConfig, file: &str, date: &str) -> Result<Applied<'a>> {
    let total = doc.pages().len();
    let wanted: Vec<i32> = if config.pages.is_empty() { (0..total).collect() } else { config.pages.iter().copied().filter(|p| (0..total).contains(p)).collect() };
    if config.watermark.as_ref().is_none_or(Watermark::is_empty) && config.background.is_none() && config.header.is_empty() && config.footer.is_empty() {
        bail!("nothing_to_apply");
    }
    let b = raw_bindings();
    // Ce que PDFium ne sait pas poser : images, fond, filigrane derrière la page.
    let laid = config.watermark.as_ref().filter(|w| !w.is_empty() && (w.behind || w.image.is_some()));
    let rewritten = laid.is_some() || config.background.is_some();
    if rewritten && crate::is_encrypted(doc) {
        bail!("stamps_encrypted");
    }
    // Images lues avant de toucher aux pages : un fichier refusé ne change rien.
    let kept = |w: &Option<String>| w.as_deref() == Some("");
    let old = if laid.is_some_and(|w| kept(&w.image)) || config.background.as_ref().is_some_and(|g| kept(&g.image)) {
        Some(Document::load_mem(&doc.save_to_bytes()?).context("lecture du document")?)
    } else {
        None
    };
    let source = |image: &Option<String>, name: &str| -> Result<Option<Source>> {
        match (image.as_deref(), &old) {
            (Some(""), Some(old)) => Ok(Some(Source::Kept(old, laid_form(old, name).context("image_missing")?))),
            (Some(path), _) => Ok(Some(Source::New(Box::new(crate::pageimages::load(Path::new(path))?)))),
            (None, _) => Ok(None),
        }
    };
    let mark_image = laid.map(|w| source(&w.image, WATERMARK)).transpose()?.flatten();
    let back_image = config.background.as_ref().map(|g| source(&g.image, BACKGROUND)).transpose()?.flatten();
    let mut todo: Vec<Laid> = Vec::new();
    // Le réglage complet est gardé (en hexadécimal) sur le premier objet ajouté, sans les chemins.
    let mut noted = config.clone();
    for image in [noted.watermark.as_mut().map(|w| &mut w.image), noted.background.as_mut().map(|g| &mut g.image)].into_iter().flatten().flatten() {
        image.clear();
    }
    let json = crate::pagetext::hex(&serde_json::to_string(&noted)?);
    let mut first = true;
    let size = config.size.clamp(4.0, 72.0);
    let margin = config.margin.clamp(0.0, 200.0);
    let band_style = TextStyle { family: Family::Sans, bold: false, italic: false, size, color: config.color };
    for p in 0..total {
        let page = doc.pages().get(p)?;
        remove_page(&page, MARK);
        if wanted.contains(&p) {
            let frame = crate::Frame::of(&page);
            let (dw, dh) = (frame.width(), frame.height());
            let f = Fields { page: config.first_number + wanted.iter().position(|x| *x == p).unwrap_or(0) as i32, pages: config.first_number - 1 + wanted.len() as i32, date, file };
            let tag = |first: &mut bool| -> Option<String> { if std::mem::take(first) { Some(json.clone()) } else { None } };
            if rewritten {
                todo.push(Laid { page: p, frame, text: laid.filter(|w| w.image.is_none()).map(|w| fill(&w.text, &f)).unwrap_or_default() });
            }
            if let Some(w) = &config.watermark
                && laid.is_none()
                && !w.is_empty()
            {
                let st = TextStyle { family: Family::Sans, bold: true, italic: false, size: w.size.clamp(8.0, 400.0), color: w.color };
                let alpha = (w.opacity.clamp(0.05, 1.0) * 255.0).round() as u8;
                // Centre de la page ; ligne de base décalée d'un tiers de la taille pour centrer.
                // (vers le bas de la ligne, perpendiculairement au sens du texte).
                let extra = if w.diagonal { 45.0f32 } else { 0.0 };
                let dy = st.size * 0.33;
                let (cx, cy) = (dw / 2.0 + dy * extra.to_radians().sin(), dh / 2.0 + dy * extra.to_radians().cos());
                place(MARK, doc, &page, fonts, &fill(&w.text, &f), &st, alpha, &frame, cx, cy, 0.5, extra, tag(&mut first).as_deref())?;
            }
            for (band, top) in [(&config.header, true), (&config.footer, false)] {
                let yd = if top { margin + size * 0.8 } else { dh - margin };
                for (txt, x, anchor) in [(&band.left, margin, 0.0), (&band.center, dw / 2.0, 0.5), (&band.right, dw - margin, 1.0)] {
                    let s = fill(txt, &f);
                    if !s.trim().is_empty() {
                        place(MARK, doc, &page, fonts, &s, &band_style, 255, &frame, x, yd, anchor, 0.0, tag(&mut first).as_deref())?;
                    }
                }
            }
        }
        if unsafe { b.FPDFPage_GenerateContent(page.raw_handle()) } == 0 {
            bail!("contenu de la page non régénéré");
        }
    }
    if !rewritten {
        return Ok(Applied { count: wanted.len(), doc: None });
    }
    let texts = match laid {
        Some(w) if w.image.is_none() => Some(text_forms(pdfium, w, &todo)?),
        _ => None,
    };
    let bytes = lay(&doc.save_to_bytes()?, config, laid, &todo, texts.as_ref(), mark_image, back_image, first.then_some(json.as_str()))?;
    let doc = pdfium.load_pdf_from_byte_vec(bytes, None).map_err(|e| anyhow::anyhow!("{e:?}"))?;
    Ok(Applied { count: wanted.len(), doc: Some(doc) })
}

/* ---------------------------------------------------------------- images, fond, derrière la page */

/// Page à compléter, et texte de son filigrane.
struct Laid {
    page: i32,
    frame: Frame,
    text: String,
}

/// D'où vient une image : un fichier, ou le document tel qu'il était.
enum Source<'a> {
    New(Box<crate::pageimages::Picture>),
    Kept(&'a Document, ObjectId),
}

/// Textes de filigrane, chacun dessiné une fois, centré sur l'origine.
struct Texts {
    doc: Document,
    /// Texte → sa page dans `doc`, et le rectangle qu'il occupe.
    at: HashMap<String, (ObjectId, [f32; 4])>,
}

fn text_forms(pdfium: &Pdfium, w: &Watermark, pages: &[Laid]) -> Result<Texts> {
    let b = raw_bindings();
    let mut tmp = pdfium.create_new_pdf().map_err(|e| anyhow::anyhow!("{e:?}"))?;
    let mut fonts = FontCache::new();
    let style = TextStyle { family: Family::Sans, bold: true, italic: false, size: w.size.clamp(8.0, 400.0), color: w.color };
    let mut boxes: Vec<(String, [f32; 4])> = Vec::new();
    for l in pages {
        if l.text.trim().is_empty() || boxes.iter().any(|(t, _)| *t == l.text) {
            continue;
        }
        let page = tmp.pages_mut().create_page_at_end(PdfPagePaperSize::a4()).map_err(|e| anyhow::anyhow!("{e:?}"))?;
        let obj = crate::pagetext::new_text_object(&tmp, &mut fonts, &l.text, &style)?;
        let (mut x0, mut y0, mut x1, mut y1) = (0f32, 0f32, 0f32, 0f32);
        unsafe {
            b.FPDFPageObj_GetBounds(obj, &mut x0, &mut y0, &mut x1, &mut y1);
            b.FPDFPageObj_Transform(obj, 1.0, 0.0, 0.0, 1.0, (-(x1 - x0) / 2.0) as f64, (-style.size * 0.33) as f64);
            b.FPDFPageObj_GetBounds(obj, &mut x0, &mut y0, &mut x1, &mut y1);
            b.FPDFPage_InsertObject(page.raw_handle(), obj);
            if b.FPDFPage_GenerateContent(page.raw_handle()) == 0 {
                bail!("contenu de la page non régénéré");
            }
        }
        // Un peu d'air : les accents dépassent parfois du cadre annoncé.
        let air = style.size;
        boxes.push((l.text.clone(), [x0 - air, y0 - air, x1 + air, y1 + air]));
    }
    let doc = Document::load_mem(&tmp.save_to_bytes()?).context("lecture du filigrane")?;
    let ids: Vec<ObjectId> = doc.get_pages().into_values().collect();
    Ok(Texts { at: boxes.into_iter().zip(ids).map(|((t, r), id)| (t, (id, r))).collect(), doc })
}

/// Groupe posé par une application précédente.
fn laid_form(doc: &Document, name: &str) -> Option<ObjectId> {
    doc.get_pages().into_values().find_map(|p| dict_at(doc, resources(doc, p).get(b"XObject").ok())?.get(name.as_bytes()).ok()?.as_reference().ok())
}

/// Copie `o` et tout ce qu'il désigne d'un document à l'autre.
fn graft(from: &Document, to: &mut Document, o: &Object, seen: &mut HashMap<ObjectId, ObjectId>) -> Object {
    match o {
        Object::Reference(r) => {
            if let Some(id) = seen.get(r) {
                return Object::Reference(*id);
            }
            let id = to.new_object_id();
            seen.insert(*r, id);
            let copy = from.get_object(*r).map_or(Object::Null, |o| graft(from, to, o, seen));
            to.objects.insert(id, copy);
            Object::Reference(id)
        }
        Object::Array(a) => Object::Array(a.iter().map(|o| graft(from, to, o, seen)).collect()),
        Object::Dictionary(d) => Object::Dictionary(graft_dict(from, to, d, seen)),
        Object::Stream(s) => {
            let mut copy = s.clone();
            copy.dict = graft_dict(from, to, &s.dict, seen);
            Object::Stream(copy)
        }
        other => other.clone(),
    }
}

fn graft_dict(from: &Document, to: &mut Document, d: &Dictionary, seen: &mut HashMap<ObjectId, ObjectId>) -> Dictionary {
    let mut out = Dictionary::new();
    for (k, v) in d.iter() {
        out.set(k.clone(), graft(from, to, v, seen));
    }
    out
}

fn form(bbox: [f64; 4], res: Dictionary, content: Vec<u8>) -> Stream {
    let mut d = Dictionary::new();
    d.set("Type", Object::Name(b"XObject".to_vec()));
    d.set("Subtype", Object::Name(b"Form".to_vec()));
    d.set("BBox", Object::Array(bbox.iter().map(|v| Object::Real(*v as f32)).collect()));
    d.set("Resources", Object::Dictionary(res));
    Stream::new(d, content)
}

/// Groupe qui dessine une image à sa taille naturelle, et cette taille.
fn image_form(doc: &mut Document, source: Source) -> Result<(ObjectId, (f64, f64))> {
    match source {
        Source::Kept(old, id) => {
            let Object::Reference(new) = graft(old, doc, &Object::Reference(id), &mut HashMap::new()) else { bail!("image_missing") };
            let bbox: Vec<f64> = doc.get_object(new)?.as_stream()?.dict.get(b"BBox")?.as_array()?.iter().filter_map(|v| v.as_float().ok()).map(f64::from).collect();
            match bbox[..] {
                [_, _, w, h] if w > 0.0 && h > 0.0 => Ok((new, (w, h))),
                _ => bail!("image_missing"),
            }
        }
        Source::New(p) => {
            let mut image = p.image;
            if let Some(mask) = p.mask {
                let id = doc.add_object(Object::Stream(mask));
                image.dict.set("SMask", Object::Reference(id));
            }
            let id = doc.add_object(Object::Stream(image));
            let mut names = Dictionary::new();
            names.set("Im0", Object::Reference(id));
            let mut res = Dictionary::new();
            res.set("XObject", Object::Dictionary(names));
            let (w, h) = p.size;
            let content = format!("q {} /Im0 Do Q", cm(&mul(&p.upright, &[w, 0.0, 0.0, h, 0.0, 0.0])));
            Ok((doc.add_object(Object::Stream(form([0.0, 0.0, w, h], res, content.into_bytes()))), (w, h)))
        }
    }
}

/// Complète le contenu des pages : fond, puis filigrane, avant ou après le contenu d'origine.
/// `config_json` : réglage à garder sur le premier objet, si PDFium n'en a pas déjà posé.
#[allow(clippy::too_many_arguments)]
fn lay(plain: &[u8], config: &StampConfig, mark: Option<&Watermark>, pages: &[Laid], texts: Option<&Texts>, mark_image: Option<Source>, back_image: Option<Source>, mut config_json: Option<&str>) -> Result<Vec<u8>> {
    let mut doc = Document::load_mem(plain).context("lecture du document")?;
    let ids: Vec<ObjectId> = doc.get_pages().into_values().collect();
    // L'image précédente ne reste pas dans le fichier.
    for id in &ids {
        let mut res = resources(&doc, *id);
        let mut changed = false;
        for (kind, names) in [(&b"XObject"[..], [WATERMARK, BACKGROUND]), (b"ExtGState", [WATERMARK_GS, BACKGROUND_GS])] {
            let Some(mut d) = dict_at(&doc, res.get(kind).ok()) else { continue };
            if names.iter().filter(|n| d.remove(n.as_bytes()).is_some()).count() > 0 {
                res.set(kind.to_vec(), Object::Dictionary(d));
                changed = true;
            }
        }
        if changed {
            doc.get_dictionary_mut(*id)?.set("Resources", Object::Dictionary(res));
        }
    }
    let mark_image = mark_image.map(|s| image_form(&mut doc, s)).transpose()?;
    let back_image = back_image.map(|s| image_form(&mut doc, s)).transpose()?;
    // Un même texte (sans numéro de page) ne donne qu'un groupe.
    let mut forms: HashMap<&str, ObjectId> = HashMap::new();
    let mut seen = HashMap::new();
    if let Some(t) = texts {
        for (text, (page, r)) in &t.at {
            let res = graft_dict(&t.doc, &mut doc, &resources(&t.doc, *page), &mut seen);
            let mut s = form(r.map(f64::from), res, Parts::read(&t.doc, *page)?.joined());
            let _ = s.compress();
            forms.insert(text, doc.add_object(Object::Stream(s)));
        }
    }
    let mut state = |opacity: f32| {
        let mut d = Dictionary::new();
        d.set("Type", Object::Name(b"ExtGState".to_vec()));
        d.set("ca", Object::Real(opacity.clamp(0.05, 1.0)));
        Object::Reference(doc.add_object(Object::Dictionary(d)))
    };
    let mark_state = mark.map(|w| state(w.opacity));
    let back_state = config.background.as_ref().map(|g| state(g.opacity));

    for l in pages {
        let id = *usize::try_from(l.page).ok().and_then(|p| ids.get(p)).context("bad_page")?;
        let view = l.frame.matrix();
        let (pw, ph) = (l.frame.width() as f64, l.frame.height() as f64);
        let (mut xobjects, mut states) = (Vec::new(), Vec::new());
        let (mut under, mut over) = (String::new(), String::new());
        let mut open = || match config_json.take() {
            Some(c) => format!("/{MARK} <</c ({c})>> BDC q"),
            None => format!("/{MARK} BMC q"),
        };
        if let (Some(g), Some(gs)) = (&config.background, &back_state) {
            states.push((BACKGROUND_GS, gs.clone()));
            under += &format!("{} /{BACKGROUND_GS} gs {} ", open(), cm(&view));
            let page = format!("0 0 {} {} re", num(pw), num(ph));
            match &back_image {
                // Couvre toute la page ; ce qui dépasse est coupé.
                Some((form, (w, h))) => {
                    xobjects.push((BACKGROUND, *form));
                    let k = (pw / w).max(ph / h);
                    under += &format!("{page} W n {} /{BACKGROUND} Do", cm(&[k, 0.0, 0.0, k, (pw - w * k) / 2.0, (ph - h * k) / 2.0]));
                }
                None => {
                    let [r, v, b] = g.color.map(|c| num(c as f64 / 255.0));
                    under += &format!("{r} {v} {b} rg {page} f");
                }
            }
            under += " Q EMC\n";
        }
        if let (Some(w), Some(gs)) = (mark, &mark_state) {
            let a = if w.diagonal { 45f64.to_radians() } else { 0.0 };
            let centre: Matrix = [a.cos(), a.sin(), -a.sin(), a.cos(), pw / 2.0, ph / 2.0];
            let placed = match &mark_image {
                Some((form, (iw, ih))) => {
                    let k = w.scale.clamp(0.05, 1.0) as f64 * (pw / iw).min(ph / ih);
                    Some((*form, mul(&[k, 0.0, 0.0, k, -iw * k / 2.0, -ih * k / 2.0], &centre)))
                }
                None => forms.get(l.text.as_str()).map(|f| (*f, centre)),
            };
            if let Some((form, m)) = placed {
                xobjects.push((WATERMARK, form));
                states.push((WATERMARK_GS, gs.clone()));
                let text = format!("{} /{WATERMARK_GS} gs {} /{WATERMARK} Do Q EMC\n", open(), cm(&mul(&m, &view)));
                if w.behind { under += &text } else { over += &text }
            }
        }
        let mut res = resources(&doc, id);
        let mut names = dict_at(&doc, res.get(b"XObject").ok()).unwrap_or_default();
        xobjects.into_iter().for_each(|(n, id)| names.set(n, Object::Reference(id)));
        res.set("XObject", Object::Dictionary(names));
        let mut names = dict_at(&doc, res.get(b"ExtGState").ok()).unwrap_or_default();
        states.into_iter().for_each(|(n, o)| names.set(n, o));
        res.set("ExtGState", Object::Dictionary(names));

        let parts = Parts::read(&doc, id)?;
        let mut s = parts.joined();
        let sc = scan(&mut s);
        if !over.is_empty() {
            s = crate::pageimages::append(&s, &sc, &over);
        }
        if !under.is_empty() {
            s = crate::surgery::prepended(&s, &under);
        }
        parts.write(&mut doc, id, &s)?;
        doc.get_dictionary_mut(id)?.set("Resources", Object::Dictionary(res));
    }
    crate::surgery::share_fonts(&mut doc);
    doc.prune_objects();
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).context("écriture du document")?;
    Ok(bytes)
}

/// Retire filigranes, en-têtes et pieds de page ajoutés par PDFReader ; renvoie le nombre d'objets retirés.
pub fn remove(doc: &PdfDocument) -> Result<usize> {
    remove_marked(doc, MARK)
}

pub(crate) fn remove_marked(doc: &PdfDocument, mark: &str) -> Result<usize> {
    let b = raw_bindings();
    let mut n = 0;
    for p in 0..doc.pages().len() {
        let page = doc.pages().get(p)?;
        let k = remove_page(&page, mark);
        if k > 0 && unsafe { b.FPDFPage_GenerateContent(page.raw_handle()) } == 0 {
            bail!("contenu de la page non régénéré");
        }
        n += k;
    }
    Ok(n)
}
