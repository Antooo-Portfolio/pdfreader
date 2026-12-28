//! M2, lot « formulaires et signature » :
//! - champs AcroForm : lecture et saisie par le moteur interactif de PDFium (`FORM_*`), qui
//!   régénère l'apparence de chaque champ (décision du spike M0 : jamais `set_value` seul) ;
//! - « Remplir et signer » sur un document sans champs : texte, coche, date et signature posés
//!   comme annotations Tampon (/Stamp) dont l'apparence contient nos objets (texte, tracé,
//!   image). PDFium ne génère pas l'apparence des zones de texte (/FreeText) ; un tampon s'affiche
//!   et s'imprime partout, et reste un commentaire que l'on peut supprimer.
//!
//! Coordonnées échangées avec l'interface : points PDF depuis le HAUT à gauche de la page.

use anyhow::{Context, Result, bail};
use pdfium_render::prelude::*;

use crate::annotations::pdf_date_now;
use crate::pagetext::{Family, FontCache, TextStyle};

// Types de champ (fpdf_formfill.h).
const FIELD_PUSHBUTTON: i32 = 1;
const FIELD_CHECKBOX: i32 = 2;
const FIELD_RADIOBUTTON: i32 = 3;
pub(crate) const FIELD_COMBOBOX: i32 = 4;
const FIELD_LISTBOX: i32 = 5;
pub(crate) const FIELD_TEXTFIELD: i32 = 6;
const FIELD_SIGNATURE: i32 = 7;

// Drapeaux de champ (ISO 32000-2, tableaux 227, 228, 230, 231).
const FF_READONLY: i32 = 1;
const FF_REQUIRED: i32 = 1 << 1;
const FF_MULTILINE: i32 = 1 << 12;
const FF_PASSWORD: i32 = 1 << 13;
const FF_COMBO_EDIT: i32 = 1 << 18;
const FF_MULTISELECT: i32 = 1 << 21;
const FF_COMB: i32 = 1 << 24;

pub(crate) const WIDGET: i32 = 20;
const STAMP: i32 = 13;

/// Clé privée qui distingue nos tampons « texte », « coche » et « signature ».
pub const KIND_KEY: &str = "PDFReaderKind";

#[derive(Debug, Clone, serde::Serialize)]
pub struct ChoiceOption {
    pub label: String,
    pub selected: bool,
}

/// Un champ de formulaire (un widget : un bouton radio par widget).
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Field {
    /// Rang de l'annotation sur la page : identifiant pour la saisie.
    pub index: i32,
    pub page: i32,
    pub name: String,
    /// Nom lisible (/TU), à défaut le nom technique.
    pub label: String,
    pub kind: &'static str,
    pub rect: [f32; 4],
    pub value: String,
    pub checked: bool,
    /// Valeur d'export d'une case ou d'un bouton radio.
    pub export_value: String,
    pub options: Vec<ChoiceOption>,
    pub read_only: bool,
    pub required: bool,
    pub multiline: bool,
    pub password: bool,
    pub editable_combo: bool,
    pub multi_select: bool,
    pub comb: bool,
    /// Taille de police du champ (0 : automatique).
    pub font_size: f32,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub(crate) fn read_wide(f: impl Fn(*mut u16, u64) -> u64) -> String {
    let len = f(std::ptr::null_mut(), 0);
    if len <= 2 {
        return String::new();
    }
    let mut buf = vec![0u16; (len as usize).div_ceil(2)];
    f(buf.as_mut_ptr(), len);
    while buf.last() == Some(&0) {
        buf.pop();
    }
    String::from_utf16_lossy(&buf)
}

/// Page ouverte pour le moteur de formulaires : PDFium exige `FORM_OnAfterLoadPage` avant toute
/// interaction et `FORM_OnBeforeClosePage` après.
pub(crate) struct FormPage<'a> {
    pub(crate) b: &'a dyn PdfiumLibraryBindings,
    pub(crate) form: FPDF_FORMHANDLE,
    pub(crate) page: FPDF_PAGE,
}

impl<'a> FormPage<'a> {
    pub(crate) fn new(doc: &PdfDocument, page: &PdfPage) -> Option<Self> {
        let form = doc.form()?.raw_handle();
        let b = raw_bindings();
        unsafe { b.FORM_OnAfterLoadPage(page.raw_handle(), form) };
        Some(Self { b, form, page: page.raw_handle() })
    }
}

impl Drop for FormPage<'_> {
    fn drop(&mut self) {
        unsafe {
            self.b.FORM_ForceToKillFocus(self.form);
            self.b.FORM_OnBeforeClosePage(self.page, self.form);
        }
    }
}

pub(crate) struct Annot<'a> {
    pub(crate) b: &'a dyn PdfiumLibraryBindings,
    pub(crate) h: FPDF_ANNOTATION,
    /// Repère de la page affichée : les tampons sont construits dans son repère « up », puis
    /// ramenés au contenu (rectangle et objets de l'apparence).
    pub(crate) frame: crate::Frame,
}

impl Drop for Annot<'_> {
    fn drop(&mut self) {
        unsafe { self.b.FPDFPage_CloseAnnot(self.h) };
    }
}

pub(crate) fn get_annot<'a>(b: &'a dyn PdfiumLibraryBindings, page: FPDF_PAGE, index: i32) -> Option<Annot<'a>> {
    let h = unsafe { b.FPDFPage_GetAnnot(page, index) };
    (!h.is_null()).then_some(Annot { b, h, frame: crate::Frame::plain(0.0, 0.0) })
}

pub(crate) fn rect_of(b: &dyn PdfiumLibraryBindings, a: FPDF_ANNOTATION) -> Option<(f32, f32, f32, f32)> {
    let mut r = FS_RECTF { left: 0.0, top: 0.0, right: 0.0, bottom: 0.0 };
    if unsafe { b.FPDFAnnot_GetRect(a, &mut r) } == 0 {
        return None;
    }
    Some((r.left.min(r.right), r.bottom.min(r.top), r.left.max(r.right), r.bottom.max(r.top)))
}

fn kind_of(t: i32) -> &'static str {
    match t {
        FIELD_PUSHBUTTON => "button",
        FIELD_CHECKBOX => "checkbox",
        FIELD_RADIOBUTTON => "radio",
        FIELD_COMBOBOX => "combo",
        FIELD_LISTBOX => "list",
        FIELD_TEXTFIELD => "text",
        FIELD_SIGNATURE => "signature",
        _ => "unknown",
    }
}

/// Champs de formulaire d'une page (vide si le document n'a pas de formulaire AcroForm).
pub fn fields(doc: &PdfDocument, page: &PdfPage, page_index: i32) -> Vec<Field> {
    let Some(fp) = FormPage::new(doc, page) else { return Vec::new() };
    let b = fp.b;
    let frame = crate::Frame::of(page);
    let n = unsafe { b.FPDFPage_GetAnnotCount(fp.page) };
    let mut out = Vec::new();
    for i in 0..n.min(5000) {
        let Some(a) = get_annot(b, fp.page, i) else { continue };
        if unsafe { b.FPDFAnnot_GetSubtype(a.h) } != WIDGET {
            continue;
        }
        let t = unsafe { b.FPDFAnnot_GetFormFieldType(fp.form, a.h) };
        let Some((l, bt, r, tp)) = rect_of(b, a.h) else { continue };
        let flags = unsafe { b.FPDFAnnot_GetFormFieldFlags(fp.form, a.h) };
        let name = read_wide(|buf, len| unsafe { b.FPDFAnnot_GetFormFieldName(fp.form, a.h, buf, len as _) as u64 });
        let alt = read_wide(|buf, len| unsafe { b.FPDFAnnot_GetFormFieldAlternateName(fp.form, a.h, buf, len as _) as u64 });
        let value = read_wide(|buf, len| unsafe { b.FPDFAnnot_GetFormFieldValue(fp.form, a.h, buf, len as _) as u64 });
        let export_value = read_wide(|buf, len| unsafe { b.FPDFAnnot_GetFormFieldExportValue(fp.form, a.h, buf, len as _) as u64 });
        let mut options = Vec::new();
        if t == FIELD_COMBOBOX || t == FIELD_LISTBOX {
            let count = unsafe { b.FPDFAnnot_GetOptionCount(fp.form, a.h) };
            for k in 0..count.clamp(0, 2000) {
                let label = read_wide(|buf, len| unsafe { b.FPDFAnnot_GetOptionLabel(fp.form, a.h, k, buf, len as _) as u64 });
                let selected = unsafe { b.FPDFAnnot_IsOptionSelected(fp.form, a.h, k) } != 0;
                options.push(ChoiceOption { label, selected });
            }
        }
        let mut font_size = 0f32;
        unsafe { b.FPDFAnnot_GetFontSize(fp.form, a.h, &mut font_size) };
        let checked = (t == FIELD_CHECKBOX || t == FIELD_RADIOBUTTON) && unsafe { b.FPDFAnnot_IsChecked(fp.form, a.h) } != 0;
        out.push(Field {
            index: i,
            page: page_index,
            label: if alt.trim().is_empty() { name.clone() } else { alt },
            name,
            kind: if t == FIELD_TEXTFIELD && crate::barcode::is_barcode(b, a.h) { "barcode" } else { kind_of(t) },
            rect: frame.rect_to_top(l, bt, r, tp),
            value,
            checked,
            export_value,
            options,
            // Champ déjà signé numériquement : plus rien à y poser.
            read_only: flags & FF_READONLY != 0 || (t == FIELD_SIGNATURE && unsafe { b.FPDFAnnot_HasKey(a.h, "V") } != 0),
            required: flags & FF_REQUIRED != 0,
            multiline: flags & FF_MULTILINE != 0,
            password: flags & FF_PASSWORD != 0,
            editable_combo: flags & FF_COMBO_EDIT != 0,
            multi_select: flags & FF_MULTISELECT != 0,
            comb: flags & FF_COMB != 0,
            font_size,
        });
    }
    out
}

/// Valeur à saisir dans un champ.
#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum FieldInput {
    Text { value: String },
    Checked { checked: bool },
    Choice { index: i32 },
}

/// Saisit une valeur comme le ferait l'utilisateur dans PDFium : focus, saisie, perte du focus.
/// PDFium met alors à jour la valeur (/V) et régénère l'apparence de tous les widgets du champ.
pub fn set_field(doc: &PdfDocument, page: &PdfPage, index: i32, input: &FieldInput) -> Result<()> {
    set_field_opts(doc, page, index, input, false)
}

/// `force` : écrit aussi dans un champ en lecture seule (valeur calculée) ; le drapeau est levé
/// le temps de la saisie puis rétabli.
pub fn set_field_opts(doc: &PdfDocument, page: &PdfPage, index: i32, input: &FieldInput, force: bool) -> Result<()> {
    let fp = FormPage::new(doc, page).context("pas de formulaire")?;
    let b = fp.b;
    let a = get_annot(b, fp.page, index).context("champ introuvable")?;
    if unsafe { b.FPDFAnnot_GetSubtype(a.h) } != WIDGET {
        bail!("ce n'est pas un champ");
    }
    let t = unsafe { b.FPDFAnnot_GetFormFieldType(fp.form, a.h) };
    let flags = unsafe { b.FPDFAnnot_GetFormFieldFlags(fp.form, a.h) };
    let restore = flags & FF_READONLY != 0;
    if restore && !force {
        bail!("champ en lecture seule");
    }
    if restore {
        unsafe { b.FPDFAnnot_SetFormFieldFlags(fp.form, a.h, flags & !FF_READONLY) };
    }
    let r = set_value(&fp, &a, t, input);
    if restore {
        unsafe { b.FPDFAnnot_SetFormFieldFlags(fp.form, a.h, flags) };
    }
    r?;
    drop(a);
    drop(fp); // perte du focus : la valeur est validée
    crate::render_page(page, 0.25)?;
    Ok(())
}

fn set_value(fp: &FormPage, a: &Annot, t: i32, input: &FieldInput) -> Result<()> {
    let b = fp.b;
    let (l, bt, r, tp) = rect_of(b, a.h).context("champ sans position")?;
    let (cx, cy) = (((l + r) / 2.0) as f64, ((bt + tp) / 2.0) as f64);
    let click = || unsafe {
        b.FORM_OnMouseMove(fp.form, fp.page, 0, cx, cy);
        b.FORM_OnLButtonDown(fp.form, fp.page, 0, cx, cy);
        b.FORM_OnLButtonUp(fp.form, fp.page, 0, cx, cy);
    };
    match (t, input) {
        (FIELD_TEXTFIELD, FieldInput::Text { value }) | (FIELD_COMBOBOX, FieldInput::Text { value }) => {
            if unsafe { b.FORM_SetFocusedAnnot(fp.form, a.h) } == 0 {
                click();
            }
            let w = wide(value);
            unsafe {
                b.FORM_SelectAllText(fp.form, fp.page);
                b.FORM_ReplaceSelection(fp.form, fp.page, w.as_ptr() as _);
            }
        }
        (FIELD_CHECKBOX | FIELD_RADIOBUTTON, FieldInput::Checked { checked }) => {
            let now = unsafe { b.FPDFAnnot_IsChecked(fp.form, a.h) } != 0;
            // Un bouton radio coché ne se décoche pas en cliquant dessus (comportement normal).
            if now != *checked {
                click();
            }
        }
        (FIELD_COMBOBOX | FIELD_LISTBOX, FieldInput::Choice { index }) => {
            if unsafe { b.FORM_SetFocusedAnnot(fp.form, a.h) } == 0 {
                bail!("le champ refuse le focus");
            }
            if unsafe { b.FORM_SetIndexSelected(fp.form, fp.page, *index, 1) } == 0 {
                bail!("choix refusé");
            }
        }
        _ => bail!("saisie incompatible avec ce champ"),
    }
    // La saisie est validée à la perte du focus (dans l'appelant) : on la provoque ici, tant que
    // le drapeau de lecture seule est encore levé.
    unsafe { b.FORM_ForceToKillFocus(fp.form) };
    Ok(())
}

/* ------------------------------------------------------------------ tampons « Remplir et signer » */

/// FPDF_PAGEOBJ_TEXT.
const TEXT_OBJECT: i32 = 1;

struct Obj<'a> {
    b: &'a dyn PdfiumLibraryBindings,
    h: FPDF_PAGEOBJECT,
}

impl Obj<'_> {
    fn bounds(&self) -> (f32, f32, f32, f32) {
        let (mut l, mut bt, mut r, mut t) = (0f32, 0f32, 0f32, 0f32);
        unsafe { self.b.FPDFPageObj_GetBounds(self.h, &mut l, &mut bt, &mut r, &mut t) };
        (l, bt, r, t)
    }
}

fn new_stamp<'a>(b: &'a dyn PdfiumLibraryBindings, page: &PdfPage) -> Result<Annot<'a>> {
    let h = unsafe { b.FPDFPage_CreateAnnot(page.raw_handle(), STAMP as _) };
    if h.is_null() {
        bail!("PDFium n'a pas pu créer l'annotation");
    }
    Ok(Annot { b, h, frame: crate::Frame::of(page) })
}

fn finish_stamp(a: &Annot, kind: &str, contents: &str, author: &str, rect: (f32, f32, f32, f32)) -> Result<String> {
    let b = a.b;
    let (l, bt, rt, t) = a.frame.rect_to_content(rect.0, rect.1, rect.2, rect.3);
    let r = FS_RECTF { left: l, bottom: bt, right: rt, top: t };
    unsafe { b.FPDFAnnot_SetRect(a.h, &r) };
    let name = format!("pdfreader-{kind}-{}", pdf_date_now().trim_start_matches("D:").trim_end_matches('Z'));
    let name = format!("{name}-{:x}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0));
    let now = pdf_date_now();
    unsafe {
        b.FPDFAnnot_SetStringValue_str(a.h, "NM", &name);
        b.FPDFAnnot_SetStringValue_str(a.h, "T", author);
        b.FPDFAnnot_SetStringValue_str(a.h, "M", &now);
        b.FPDFAnnot_SetStringValue_str(a.h, "CreationDate", &now);
        b.FPDFAnnot_SetStringValue_str(a.h, "Contents", contents);
        b.FPDFAnnot_SetStringValue_str(a.h, KIND_KEY, kind);
        // Drapeau Imprimer : la signature et le texte saisi doivent sortir à l'impression.
        b.FPDFAnnot_SetFlags(a.h, 4);
    }
    Ok(name)
}

fn append(a: &Annot, obj: Obj) -> Result<()> {
    unsafe { a.frame.place(obj.h) };
    if unsafe { a.b.FPDFAnnot_AppendObject(a.h, obj.h) } == 0 {
        unsafe { a.b.FPDFPageObj_Destroy(obj.h) };
        bail!("PDFium a refusé l'objet");
    }
    Ok(())
}

/// Objets d'un commentaire et rectangle qui les entoure (gauche, bas, droite, haut).
type Drawn<'a> = (Vec<Obj<'a>>, (f32, f32, f32, f32));

/// Une ligne en Helvetica, sa ligne de base en (`x`, `y`).
fn line_object<'a>(b: &'a dyn PdfiumLibraryBindings, doc: &PdfDocument, line: &str, size: f32, rgb: [u8; 3], [x, y]: [f32; 2]) -> Result<Obj<'a>> {
    let h = unsafe { b.FPDFPageObj_NewTextObj(doc.raw_handle(), "Helvetica", size) };
    if h.is_null() {
        bail!("police indisponible");
    }
    let w = wide(line);
    unsafe {
        b.FPDFText_SetText(h, w.as_ptr() as _);
        b.FPDFPageObj_SetFillColor(h, rgb[0] as u32, rgb[1] as u32, rgb[2] as u32, 255);
        b.FPDFPageObj_Transform(h, 1.0, 0.0, 0.0, 1.0, x as f64, y as f64);
    }
    Ok(Obj { b, h })
}

/// Lignes d'un texte posé sur la page, depuis le coin haut gauche (`x`, `top`).
fn text_objects<'a>(b: &'a dyn PdfiumLibraryBindings, doc: &PdfDocument, [x, top]: [f32; 2], text: &str, size: f32, rgb: [u8; 3]) -> Result<Drawn<'a>> {
    let mut objs = Vec::new();
    let (mut l, mut bt, mut r, mut t) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for (i, line) in text.lines().map(str::trim_end).enumerate() {
        if line.is_empty() {
            continue;
        }
        // Ligne de base : hauteur de capitale (≈ 0,8 em) sous le haut, interligne 1,2.
        let obj = line_object(b, doc, line, size, rgb, [x, top - size * 0.8 - size * 1.2 * i as f32])?;
        let (ol, ob, or, ot) = obj.bounds();
        (l, bt, r, t) = (l.min(ol), bt.min(ob), r.max(or), t.max(ot));
        objs.push(obj);
    }
    if objs.is_empty() {
        bail!("texte vide");
    }
    let pad = 1.0;
    Ok((objs, (l - pad, bt - pad, r + pad, t + pad)))
}

/// Texte posé sur la page (formulaire plat) : une ou plusieurs lignes en Helvetica, le coin haut
/// gauche du texte en (`x`, `y`) depuis le haut. Renvoie l'identifiant du commentaire.
#[allow(clippy::too_many_arguments)]
pub fn add_text(doc: &PdfDocument, page: &mut PdfPage, x: f32, y: f32, text: &str, size: f32, rgb: [u8; 3], author: &str) -> Result<String> {
    let b = raw_bindings();
    let size = size.clamp(4.0, 144.0);
    let (objs, rect) = text_objects(b, doc, [x, crate::Frame::of(page).height() - y], text, size, rgb)?;
    let a = new_stamp(b, page)?;
    // Le rectangle d'abord : PDFium fixe la boîte de l'apparence au premier ajout d'objet.
    let name = finish_stamp(&a, "text", text, author, rect)?;
    unsafe { b.FPDFAnnot_SetStringValue_str(a.h, "PDFReaderSize", &format!("{size}")) };
    for o in objs {
        append(&a, o)?;
    }
    Ok(name)
}

/// Coche (✓) ou croix (✗) tracée, de `size` points de côté, coin haut gauche en (`x`, `y`).
pub fn add_mark(page: &mut PdfPage, x: f32, y: f32, size: f32, cross: bool, rgb: [u8; 3], author: &str) -> Result<String> {
    let b = raw_bindings();
    let s = size.clamp(4.0, 96.0);
    let page_h = crate::Frame::of(page).height();
    let (x0, y1) = (x, page_h - y);
    let y0 = y1 - s;
    let a = new_stamp(b, page)?;
    let strokes: Vec<Vec<(f32, f32)>> = if cross {
        vec![vec![(x0 + s * 0.15, y1 - s * 0.15), (x0 + s * 0.85, y0 + s * 0.15)], vec![(x0 + s * 0.85, y1 - s * 0.15), (x0 + s * 0.15, y0 + s * 0.15)]]
    } else {
        vec![vec![(x0 + s * 0.1, y0 + s * 0.5), (x0 + s * 0.4, y0 + s * 0.15), (x0 + s * 0.9, y1 - s * 0.1)]]
    };
    let name = finish_stamp(&a, if cross { "cross" } else { "check" }, if cross { "✗" } else { "✓" }, author, (x0, y0, x0 + s, y1))?;
    for st in strokes {
        let (sx, sy) = st[0];
        let h = unsafe { b.FPDFPageObj_CreateNewPath(sx, sy) };
        if h.is_null() {
            bail!("tracé impossible");
        }
        unsafe {
            for &(px, py) in &st[1..] {
                b.FPDFPath_LineTo(h, px, py);
            }
            b.FPDFPageObj_SetStrokeColor(h, rgb[0] as u32, rgb[1] as u32, rgb[2] as u32, 255);
            b.FPDFPageObj_SetStrokeWidth(h, (s * 0.12).max(1.0));
            b.FPDFPageObj_SetLineCap(h, 1);
            b.FPDFPageObj_SetLineJoin(h, 1);
            // Mode : pas de remplissage (0), contour (1).
            b.FPDFPath_SetDrawMode(h, 0, 1);
        }
        append(&a, Obj { b, h })?;
    }
    Ok(name)
}

/// Image PNG décodée, de taille raisonnable.
fn decode_png(png: &[u8]) -> Result<image::RgbaImage> {
    let img = image::load_from_memory_with_format(png, image::ImageFormat::Png).context("image illisible")?.to_rgba8();
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 || w > 4096 || h > 4096 {
        bail!("taille d'image refusée");
    }
    Ok(img)
}

/// Objet image (transparence comprise) étiré au rectangle [gauche, bas, largeur, hauteur], en points
/// depuis le bas de la page affichée.
fn image_object<'a>(b: &'a dyn PdfiumLibraryBindings, doc: &PdfDocument, img: &image::RgbaImage, [x, y, rw, rh]: [f32; 4]) -> Result<Obj<'a>> {
    let (w, h) = img.dimensions();
    unsafe {
        // FPDFBitmap_BGRA = 4.
        let bmp = b.FPDFBitmap_CreateEx(w as i32, h as i32, 4, std::ptr::null_mut(), 0);
        if bmp.is_null() {
            bail!("mémoire insuffisante");
        }
        let stride = b.FPDFBitmap_GetStride(bmp) as usize;
        let buf = std::slice::from_raw_parts_mut(b.FPDFBitmap_GetBuffer(bmp) as *mut u8, stride * h as usize);
        for (py, row) in img.rows().enumerate() {
            for (px, p) in row.enumerate() {
                let o = py * stride + px * 4;
                buf[o] = p[2];
                buf[o + 1] = p[1];
                buf[o + 2] = p[0];
                buf[o + 3] = p[3];
            }
        }
        let obj = b.FPDFPageObj_NewImageObj(doc.raw_handle());
        if obj.is_null() {
            b.FPDFBitmap_Destroy(bmp);
            bail!("image impossible");
        }
        let ok = b.FPDFImageObj_SetBitmap(std::ptr::null_mut(), 0, obj, bmp);
        b.FPDFBitmap_Destroy(bmp);
        if ok == 0 {
            b.FPDFPageObj_Destroy(obj);
            bail!("image refusée par PDFium");
        }
        // Une image occupe le carré unité : on l'étire au rectangle voulu.
        b.FPDFPageObj_Transform(obj, rw as f64, 0.0, 0.0, rh as f64, x as f64, y as f64);
        Ok(Obj { b, h: obj })
    }
}

/// Signature (ou initiales) : image PNG avec transparence, posée dans le rectangle
/// [x, y, largeur, hauteur] (points depuis le haut).
pub fn add_image(doc: &PdfDocument, page: &mut PdfPage, rect: [f32; 4], png: &[u8], kind: &str, author: &str) -> Result<String> {
    let img = decode_png(png)?;
    let b = raw_bindings();
    let [x, y, rw, rh] = rect;
    let page_h = crate::Frame::of(page).height();
    let a = new_stamp(b, page)?;
    let name = finish_stamp(&a, kind, if kind == "initials" { "Initiales" } else { "Signature" }, author, (x, page_h - y - rh, x + rw, page_h - y))?;
    append(&a, image_object(b, doc, &img, [x, page_h - y - rh, rw, rh])?)?;
    Ok(name)
}

/* ------------------------------------------------------------------ zone de texte et légende */

/// Largeur d'un texte en Helvetica à la taille donnée (objet de mesure jeté aussitôt).
fn text_width(b: &dyn PdfiumLibraryBindings, doc: &PdfDocument, text: &str, size: f32) -> f32 {
    text_width_in(b, doc, text, size, "Helvetica")
}

fn text_width_in(b: &dyn PdfiumLibraryBindings, doc: &PdfDocument, text: &str, size: f32, font: &str) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    unsafe {
        let h = b.FPDFPageObj_NewTextObj(doc.raw_handle(), font, size);
        if h.is_null() {
            return text.chars().count() as f32 * size * 0.5;
        }
        let w = wide(text);
        b.FPDFText_SetText(h, w.as_ptr() as _);
        let (mut l, mut bt, mut r, mut t) = (0f32, 0f32, 0f32, 0f32);
        b.FPDFPageObj_GetBounds(h, &mut l, &mut bt, &mut r, &mut t);
        b.FPDFPageObj_Destroy(h);
        (r - l).max(0.0)
    }
}

/// Coupe le texte en lignes qui tiennent dans `width` (mots entiers ; un mot trop long est coupé).
pub fn wrap(b: &dyn PdfiumLibraryBindings, doc: &PdfDocument, text: &str, size: f32, width: f32) -> Vec<String> {
    let mut out = Vec::new();
    for para in text.lines() {
        let mut line = String::new();
        for word in para.split_whitespace() {
            let candidate = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
            if text_width(b, doc, &candidate, size) <= width {
                line = candidate;
                continue;
            }
            if !line.is_empty() {
                out.push(std::mem::take(&mut line));
            }
            if text_width(b, doc, word, size) <= width {
                line = word.to_string();
                continue;
            }
            // Mot plus large que la zone : coupé caractère par caractère.
            let mut piece = String::new();
            for ch in word.chars() {
                let next = format!("{piece}{ch}");
                if !piece.is_empty() && text_width(b, doc, &next, size) > width {
                    out.push(std::mem::take(&mut piece));
                    piece.push(ch);
                } else {
                    piece = next;
                }
            }
            line = piece;
        }
        out.push(line);
    }
    out
}

fn new_path(b: &dyn PdfiumLibraryBindings, pts: &[(f32, f32)], close: bool, stroke: Option<([u8; 3], f32)>, fill: Option<[u8; 3]>) -> Result<FPDF_PAGEOBJECT> {
    unsafe {
        let (x0, y0) = pts[0];
        let h = b.FPDFPageObj_CreateNewPath(x0, y0);
        if h.is_null() {
            bail!("tracé impossible");
        }
        for &(x, y) in &pts[1..] {
            b.FPDFPath_LineTo(h, x, y);
        }
        if close {
            b.FPDFPath_Close(h);
        }
        if let Some((c, w)) = stroke {
            b.FPDFPageObj_SetStrokeColor(h, c[0] as u32, c[1] as u32, c[2] as u32, 255);
            b.FPDFPageObj_SetStrokeWidth(h, w);
            b.FPDFPageObj_SetLineJoin(h, 1);
            b.FPDFPageObj_SetLineCap(h, 1);
        }
        if let Some(c) = fill {
            b.FPDFPageObj_SetFillColor(h, c[0] as u32, c[1] as u32, c[2] as u32, 255);
        }
        // Remplissage : 0 aucun, 1 pair-impair ; contour : oui ou non.
        b.FPDFPath_SetDrawMode(h, if fill.is_some() { 1 } else { 0 }, stroke.is_some() as i32);
        Ok(h)
    }
}

/// Zone de texte ou légende à dessiner ; mêmes mesures que `add_textbox`.
struct TextBox<'t> {
    rect: [f32; 4],
    text: &'t str,
    size: f32,
    rgb: [u8; 3],
    fill: Option<[u8; 3]>,
    anchor: Option<[f32; 2]>,
}

impl TextBox<'_> {
    fn pad(&self) -> f32 {
        (self.size * 0.4).max(3.0)
    }
    fn lines(&self, b: &dyn PdfiumLibraryBindings, doc: &PdfDocument) -> Vec<String> {
        wrap(b, doc, self.text, self.size, self.rect[2].max(self.size * 3.0) - self.pad() * 2.0)
    }

    /// Cadre, flèche et lignes, sur une page de hauteur `page_h`.
    fn objects<'a>(&self, b: &'a dyn PdfiumLibraryBindings, doc: &PdfDocument, page_h: f32) -> Result<Drawn<'a>> {
        let (size, rgb, pad) = (self.size, self.rgb, self.pad());
        let [x, y, w, min_h] = self.rect;
        let w = w.max(size * 3.0);
        let lines = self.lines(b, doc);
        let h = min_h.max(lines.len() as f32 * size * 1.2 + pad * 2.0 - size * 0.2);
        // Coordonnées PDF (origine en bas).
        let (l, r, t, bt) = (x, x + w, page_h - y, page_h - y - h);
        let border = 1.0f32;
        let path = |pts: &[(f32, f32)], close: bool, fill: Option<[u8; 3]>| new_path(b, pts, close, Some((rgb, border)), fill).map(|h| Obj { b, h });
        let mut objs = vec![path(&[(l, bt), (r, bt), (r, t), (l, t)], true, self.fill)?];
        let (mut ul, mut ub, mut ur, mut ut) = (l - border, bt - border, r + border, t + border);
        if let Some([ax, ay]) = self.anchor {
            let ay = page_h - ay;
            // Départ au milieu du côté de la zone le plus proche du point.
            let (sx, sy) = if ax < l || ax > r { (ax.clamp(l, r), (bt + t) / 2.0) } else { ((l + r) / 2.0, ay.clamp(bt, t)) };
            let (dx, dy) = (ax - sx, ay - sy);
            let len = (dx * dx + dy * dy).sqrt();
            if len > 2.0 {
                objs.push(path(&[(sx, sy), (ax, ay)], false, None)?);
                let (ux, uy) = (dx / len, dy / len);
                let head = (size * 0.7).max(6.0);
                let (bx, by) = (ax - ux * head, ay - uy * head);
                let (px, py) = (-uy * head * 0.45, ux * head * 0.45);
                objs.push(path(&[(ax, ay), (bx + px, by + py), (bx - px, by - py)], true, Some(rgb))?);
                ul = ul.min(ax - head);
                ur = ur.max(ax + head);
                ub = ub.min(ay - head);
                ut = ut.max(ay + head);
            }
        }
        for (i, line) in lines.iter().enumerate().filter(|(_, l)| !l.is_empty()) {
            objs.push(line_object(b, doc, line, size, rgb, [l + pad, t - pad - size * 0.8 - size * 1.2 * i as f32])?);
        }
        Ok((objs, (ul, ub, ur, ut)))
    }
}

/// Zone de texte encadrée ; avec `anchor`, légende : une flèche relie la zone au point désigné.
/// `rect` : [x, y, largeur, hauteur minimale] depuis le haut ; la hauteur grandit pour tout le
/// texte. `fill` : fond (blanc conseillé pour la lisibilité), sinon transparent.
#[allow(clippy::too_many_arguments)]
pub fn add_textbox(
    doc: &PdfDocument,
    page: &mut PdfPage,
    rect: [f32; 4],
    text: &str,
    size: f32,
    rgb: [u8; 3],
    fill: Option<[u8; 3]>,
    anchor: Option<[f32; 2]>,
    author: &str,
) -> Result<String> {
    if text.trim().is_empty() {
        bail!("texte vide");
    }
    let b = raw_bindings();
    let size = size.clamp(4.0, 144.0);
    let look = TextBox { rect, text, size, rgb, fill, anchor };
    let (objs, around) = look.objects(b, doc, crate::Frame::of(page).height())?;
    let [x, y, w, min_h] = [rect[0], rect[1], rect[2].max(size * 3.0), rect[3]];
    let a = new_stamp(b, page)?;
    let kind = if anchor.is_some() { "callout" } else { "textbox" };
    let name = finish_stamp(&a, kind, text, author, around)?;
    unsafe {
        b.FPDFAnnot_SetStringValue_str(a.h, "PDFReaderSize", &format!("{size}"));
        b.FPDFAnnot_SetStringValue_str(a.h, "PDFReaderBox", &format!("{x} {y} {w} {min_h}"));
        if let Some([ax, ay]) = anchor {
            b.FPDFAnnot_SetStringValue_str(a.h, "PDFReaderAnchor", &format!("{ax} {ay}"));
        }
        if fill.is_some() {
            b.FPDFAnnot_SetStringValue_str(a.h, "PDFReaderFill", "1");
        }
    }
    for o in objs {
        append(&a, o)?;
    }
    Ok(name)
}

/// Remplace le texte d'un texte posé, d'une zone de texte ou d'une légende, sur place : l'auteur, le
/// statut et les réponses restent. Renvoie faux si ce commentaire n'est pas l'un d'eux.
pub fn rewrite(doc: &PdfDocument, page: &mut PdfPage, id: &str, text: &str) -> Result<bool> {
    let b = raw_bindings();
    let Some(old) = crate::annotations::list(page, 0).into_iter().find(|a| a.id == id && matches!(a.kind, "text" | "textbox" | "callout")) else {
        return Ok(false);
    };
    let index = crate::annotations::index_of(page, id).context("commentaire introuvable")?;
    let size = old.font_size.unwrap_or(12.0);
    let rgb = old.color.unwrap_or([0, 0, 0]);
    let look = |text| old.text_box.map(|rect| TextBox { rect, text, size, rgb, fill: old.filled.then_some([255, 255, 255]), anchor: old.anchor });
    // Début de la première ligne écrite : là où elle serait sur une page de hauteur nulle…
    let (lines, [x, top]) = match look(&old.contents) {
        Some(b0) => (b0.lines(b, doc), [b0.rect[0] + b0.pad(), -b0.rect[1] - b0.pad()]),
        None => (old.contents.lines().map(|l| l.trim_end().to_string()).collect(), [0.0, 0.0]),
    };
    let rank = lines.iter().position(|l| !l.is_empty()).unwrap_or(0);
    let start = [x, top - size * 0.8 - size * 1.2 * rank as f32];
    // … et là où elle est : la page a pu être pivotée ou rognée depuis.
    let place = {
        let a = get_annot(b, page.raw_handle(), index).context("commentaire introuvable")?;
        let n = unsafe { b.FPDFAnnot_GetObjectCount(a.h) };
        (0..n.min(64)).find_map(|i| unsafe {
            let o = b.FPDFAnnot_GetObject(a.h, i);
            let mut m = FS_MATRIX { a: 0.0, b: 0.0, c: 0.0, d: 0.0, e: 0.0, f: 0.0 };
            if o.is_null() || b.FPDFPageObj_GetType(o) != TEXT_OBJECT || b.FPDFPageObj_GetMatrix(o, &mut m) == 0 {
                return None;
            }
            // Un quart de tour exact, sans agrandissement : ce que nous écrivons.
            let (c, s) = (m.a.round(), m.b.round());
            let ours = (m.a - c).abs() + (m.b - s).abs() < 0.01 && c.abs() + s.abs() == 1.0;
            ours.then(|| [c, s, -s, c, m.e - (c * start[0] - s * start[1]), m.f - (s * start[0] + c * start[1])].map(f64::from))
        })
    };
    let Some(m) = place else { bail!("ce texte a été dessiné par un autre logiciel") };
    let (objs, (l, bt, r, t)) = match look(text) {
        Some(b1) if !text.trim().is_empty() => b1.objects(b, doc, 0.0)?,
        _ => text_objects(b, doc, [0.0, 0.0], text, size, rgb)?,
    };
    let at = |x: f32, y: f32| ((m[0] as f32 * x + m[2] as f32 * y + m[4] as f32), (m[1] as f32 * x + m[3] as f32 * y + m[5] as f32));
    let ((x0, y0), (x1, y1)) = (at(l, bt), at(r, t));
    // L'apparence est retirée puis refaite ; PDFium garde l'ancienne tant que le commentaire est ouvert.
    unsafe { b.FPDFAnnot_SetAP(get_annot(b, page.raw_handle(), index).context("commentaire introuvable")?.h, 0, std::ptr::null()) };
    let a = get_annot(b, page.raw_handle(), index).context("commentaire introuvable")?;
    unsafe {
        b.FPDFAnnot_SetRect(a.h, &FS_RECTF { left: x0.min(x1), bottom: y0.min(y1), right: x0.max(x1), top: y0.max(y1) });
        b.FPDFAnnot_SetStringValue_str(a.h, "Contents", text);
        b.FPDFAnnot_SetStringValue_str(a.h, "M", &pdf_date_now());
        for o in objs {
            b.FPDFPageObj_Transform(o.h, m[0], m[1], m[2], m[3], m[4], m[5]);
            if b.FPDFAnnot_AppendObject(a.h, o.h) == 0 {
                b.FPDFPageObj_Destroy(o.h);
                bail!("PDFium a refusé l'objet");
            }
        }
    }
    Ok(true)
}

/* ------------------------------------------------------------------ tampons prédéfinis */

/// Tampons prédéfinis : identifiant de l'interface, nom standard PDF (/Name, reconnu par les
/// autres lecteurs), couleur.
pub const PRESETS: [(&str, &str, [u8; 3]); 9] = [
    ("approved", "Approved", [22, 120, 60]),
    ("notApproved", "NotApproved", [190, 30, 45]),
    ("draft", "Draft", [31, 78, 158]),
    ("final", "Final", [22, 120, 60]),
    ("confidential", "Confidential", [190, 30, 45]),
    ("forComment", "ForComment", [31, 78, 158]),
    ("forPublicRelease", "ForPublicRelease", [31, 78, 158]),
    ("notForPublicRelease", "NotForPublicRelease", [190, 30, 45]),
    ("expired", "Expired", [190, 30, 45]),
];

/// Rectangle aux coins arrondis (contour seul).
#[allow(clippy::too_many_arguments)]
fn rounded_rect(b: &dyn PdfiumLibraryBindings, l: f32, bt: f32, r: f32, t: f32, radius: f32, rgb: [u8; 3], width: f32) -> Result<FPDF_PAGEOBJECT> {
    let k = 0.5523 * radius; // approximation d'un quart de cercle par une courbe de Bézier
    unsafe {
        let h = b.FPDFPageObj_CreateNewPath(l + radius, bt);
        if h.is_null() {
            bail!("tracé impossible");
        }
        b.FPDFPath_LineTo(h, r - radius, bt);
        b.FPDFPath_BezierTo(h, r - radius + k, bt, r, bt + radius - k, r, bt + radius);
        b.FPDFPath_LineTo(h, r, t - radius);
        b.FPDFPath_BezierTo(h, r, t - radius + k, r - radius + k, t, r - radius, t);
        b.FPDFPath_LineTo(h, l + radius, t);
        b.FPDFPath_BezierTo(h, l + radius - k, t, l, t - radius + k, l, t - radius);
        b.FPDFPath_LineTo(h, l, bt + radius);
        b.FPDFPath_BezierTo(h, l, bt + radius - k, l + radius - k, bt, l + radius, bt);
        b.FPDFPath_Close(h);
        b.FPDFPageObj_SetStrokeColor(h, rgb[0] as u32, rgb[1] as u32, rgb[2] as u32, 255);
        b.FPDFPageObj_SetStrokeWidth(h, width);
        b.FPDFPath_SetDrawMode(h, 0, 1);
        Ok(h)
    }
}

/// Tampon prédéfini centré en (`x`, `y`) depuis le haut : `label` (déjà traduit) en capitales,
/// `subtitle` facultatif (nom et date). Renvoie l'identifiant du commentaire.
#[allow(clippy::too_many_arguments)]
pub fn add_preset_stamp(doc: &PdfDocument, page: &mut PdfPage, fonts: &mut FontCache, x: f32, y: f32, preset: &str, label: &str, subtitle: Option<&str>, author: &str) -> Result<String> {
    let Some(&(_, pdf_name, color)) = PRESETS.iter().find(|p| p.0 == preset) else { bail!("tampon inconnu : {preset}") };
    let look = StampLook { text: label.to_uppercase(), details: subtitle.unwrap_or_default().to_string(), color, size: 18.0, frame: true };
    let (a, name) = draw_stamp(doc, page, fonts, x, y, "preset", &look, None, author)?;
    unsafe { a.b.FPDFAnnot_SetStringValue_str(a.h, "PDFReaderPreset", preset) };
    // /Name est un nom PDF ; l'API ne sait écrire que des chaînes : on garde le nom standard
    // dans une clé privée lisible (les autres lecteurs utilisent l'apparence, toujours présente).
    unsafe { a.b.FPDFAnnot_SetStringValue_str(a.h, "PDFReaderStampName", pdf_name) };
    Ok(name)
}

/// Aspect d'un tampon : texte principal, lignes plus petites dessous, couleur, cadre.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct StampLook {
    pub text: String,
    /// Lignes sous le texte (ou sous l'image), séparées par des retours à la ligne.
    pub details: String,
    pub color: [u8; 3],
    /// Taille du texte principal, ou largeur de l'image, en points.
    pub size: f32,
    pub frame: bool,
}

/// Lignes de détail gardées sur un tampon.
const DETAIL_LINES: usize = 5;

/// Tampon personnalisé centré en (`x`, `y`) depuis le haut : texte, ou image PNG si `png` n'est pas
/// vide (`look.text` n'est alors que son nom). Renvoie l'identifiant du commentaire.
#[allow(clippy::too_many_arguments)]
pub fn add_custom_stamp(doc: &PdfDocument, page: &mut PdfPage, fonts: &mut FontCache, x: f32, y: f32, look: &StampLook, png: &[u8], author: &str) -> Result<String> {
    let img = if png.is_empty() { None } else { Some(decode_png(png)?) };
    Ok(draw_stamp(doc, page, fonts, x, y, "custom", look, img.as_ref(), author)?.1)
}

/// Dessine un tampon centré en (`x`, `y`), ramené dans la page s'il en dépassait.
#[allow(clippy::too_many_arguments)]
fn draw_stamp(doc: &PdfDocument, page: &mut PdfPage, fonts: &mut FontCache, x: f32, y: f32, kind: &str, look: &StampLook, img: Option<&image::RgbaImage>, author: &str) -> Result<(Annot<'static>, String)> {
    let clean = |s: &str, max: usize| s.chars().filter(|c| !c.is_control()).take(max).collect::<String>().trim().to_string();
    let title = clean(&look.text, 60);
    if title.is_empty() {
        bail!("tampon sans texte");
    }
    let details: Vec<String> = look.details.lines().map(|l| clean(l, 100)).filter(|l| !l.is_empty()).take(DETAIL_LINES).collect();
    let b = raw_bindings();
    let frame = crate::Frame::of(page);
    let (page_w, page_h) = (frame.width(), frame.height());
    // Proportions d'un tampon de 18 points : détails de 8 points, marge de 8, interligne de 11.
    let size = if img.is_some() { 18.0 } else { look.size.clamp(6.0, 144.0) };
    let k = size / 18.0;
    let (small, pad, leading) = (8.0 * k, if look.frame { 8.0 * k } else { 1.0 }, 11.0 * k);
    let style = |size: f32, bold: bool| TextStyle { family: Family::Sans, bold, italic: false, size, color: look.color };
    // Objets construits à l'origine, puis centrés une fois la largeur connue : (objet, gauche, droite).
    let mut lines: Vec<(FPDF_PAGEOBJECT, f32, f32)> = Vec::new();
    let mut line = |text: &str, st: &TextStyle| -> Result<()> {
        let h = crate::pagetext::new_text_object(doc, fonts, text, st)?;
        let (l, _, r, _) = Obj { b, h }.bounds();
        lines.push((h, l, r));
        Ok(())
    };
    if img.is_none() {
        line(&title, &style(size, true))?;
    }
    for d in &details {
        line(d, &style(small, false))?;
    }
    let widest = lines.iter().map(|(_, l, r)| r - l).fold(0.0f32, f32::max);
    // Image : la largeur demandée, réduite s'il le faut pour tenir dans la page avec ses détails.
    let under = leading * details.len() as f32;
    let picture = img.map(|i| {
        let ratio = i.height() as f32 / i.width() as f32;
        let w = look.size.clamp(10.0, 2000.0).min(page_w - pad * 2.0).min((page_h - pad * 2.0 - under) / ratio).max(1.0);
        (i, w, w * ratio)
    });
    let (body_w, body_h) = picture.map_or((0.0, size), |(_, w, h)| (w, h));
    let w = widest.max(body_w) + pad * 2.0;
    let h = body_h + under + pad * 2.0;
    // Centré sur le point cliqué, sans sortir de la page.
    let inside = |c: f32, len: f32, max: f32| (c - len / 2.0).min(max - len).max(0.0);
    let (l, bt) = (inside(x, w, page_w), page_h - inside(y, h, page_h) - h);
    let (r, t) = (l + w, bt + h);
    let mut objs: Vec<Obj> = Vec::new();
    if look.frame {
        objs.push(Obj { b, h: rounded_rect(b, l, bt, r, t, 5.0 * k, look.color, 2.0 * k)? });
        objs.push(Obj { b, h: rounded_rect(b, l + 3.0 * k, bt + 3.0 * k, r - 3.0 * k, t - 3.0 * k, 3.0 * k, look.color, 0.75 * k)? });
    }
    if let Some((i, iw, ih)) = picture {
        objs.push(image_object(b, doc, i, [l + (w - iw) / 2.0, t - pad - ih, iw, ih])?);
    }
    // Lignes de base : le texte principal en haut, les détails remontent depuis le bas.
    let count = details.len();
    let first_detail = lines.len() - count;
    for (n, (hobj, ol, or)) in lines.into_iter().enumerate() {
        let base = if n < first_detail { t - pad - size * 0.8 } else { bt + pad - k + leading * (count - 1 - (n - first_detail)) as f32 };
        unsafe { b.FPDFPageObj_Transform(hobj, 1.0, 0.0, 0.0, 1.0, (l + (w - (or - ol)) / 2.0 - ol) as f64, base as f64) };
        objs.push(Obj { b, h: hobj });
    }
    let a = new_stamp(b, page)?;
    let contents = if details.is_empty() { title } else { format!("{title} — {}", details.join(" · ")) };
    let edge = if look.frame { k.max(1.0) } else { 0.0 };
    let name = finish_stamp(&a, kind, &contents, author, (l - edge, bt - edge, r + edge, t + edge))?;
    for obj in objs {
        append(&a, obj)?;
    }
    Ok((a, name))
}
