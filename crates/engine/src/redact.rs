//! Phase 2, « Caviarder » : supprime réellement ce qui se trouve sous les zones marquées, puis
//! les recouvre d'un rectangle plein.
//!
//! - Texte : les caractères touchés sont retirés du fichier. L'objet texte touché est remplacé
//!   par son image (300 ppp) où les caractères retirés sont effacés : le reste de la ligne garde
//!   exactement son aspect. Les mots gardés restent cherchables et sélectionnables (texte
//!   invisible posé dessus). Le texte invisible d'un OCR est traité de même, sans image.
//! - Images : les pixels sous la zone sont peints de la couleur du rectangle.
//! - Tracés : ceux qui tiennent entièrement dans une zone sont retirés ; ceux qui la dépassent
//!   sont gardés (le rectangle les recouvre).
//! - Commentaires, liens et champs de formulaire touchés : retirés, avec leurs fenêtres et leurs
//!   réponses ; la valeur d'un champ retiré est effacée.
//! - Contenu des objets de formulaire (XObject) : traité comme celui de la page.
//!
//! Le document caviardé passe ensuite par `purge` : les ressources que plus aucun contenu
//! n'utilise (ancienne image, ancien flux) et les objets que plus rien ne référence sont retirés,
//! pour que rien de ce qui a été caviardé ne reste dans le fichier enregistré.

use std::collections::{BTreeSet, HashMap, HashSet};

use anyhow::{Context, Result, bail};
use lopdf::{Dictionary, Document, Object, ObjectId};
use pdfium_render::prelude::*;
use serde::{Deserialize, Serialize};

use crate::pagetext::{Family, FontCache, TextStyle};

const TEXT: i32 = 1;
const PATH: i32 = 2;
const IMAGE: i32 = 3;
const SHADING: i32 = 4;
const FORM: i32 = 5;
const INVISIBLE: i32 = 3;
const POPUP: i32 = 16;
const WIDGET: i32 = 20;
/// Résolution de l'image qui remplace un objet texte touché.
const SCALE: f32 = 300.0 / 72.0;

/// Ce qui a été retiré.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RedactReport {
    pub chars: usize,
    pub images: usize,
    pub paths: usize,
    pub annotations: usize,
}

impl RedactReport {
    pub fn add(&mut self, o: &RedactReport) {
        self.chars += o.chars;
        self.images += o.images;
        self.paths += o.paths;
        self.annotations += o.annotations;
    }
}

/// Rectangle dans l'espace du contenu de la page (gauche, bas, droite, haut).
#[derive(Debug, Clone, Copy)]
struct R {
    l: f32,
    b: f32,
    r: f32,
    t: f32,
}

impl R {
    fn new(x0: f32, y0: f32, x1: f32, y1: f32) -> R {
        R { l: x0.min(x1), b: y0.min(y1), r: x0.max(x1), t: y0.max(y1) }
    }
    fn overlap(&self, o: &R) -> f32 {
        let w = self.r.min(o.r) - self.l.max(o.l);
        let h = self.t.min(o.t) - self.b.max(o.b);
        if w > 0.0 && h > 0.0 { w * h } else { 0.0 }
    }
    fn intersects(&self, o: &R) -> bool {
        self.overlap(o) > 0.0
    }
    fn contains(&self, o: &R) -> bool {
        o.l >= self.l - 0.01 && o.r <= self.r + 0.01 && o.b >= self.b - 0.01 && o.t <= self.t + 0.01
    }
    fn has(&self, x: f32, y: f32) -> bool {
        x >= self.l && x <= self.r && y >= self.b && y <= self.t
    }
    fn grow(&self, d: f32) -> R {
        R { l: self.l - d, b: self.b - d, r: self.r + d, t: self.t + d }
    }
}

/// Un caractère est retiré s'il est touché de façon visible : son centre dans la zone, ou au
/// moins un cinquième de sa boîte.
fn hit(z: &R, c: &R) -> bool {
    let (cx, cy) = ((c.l + c.r) / 2.0, (c.b + c.t) / 2.0);
    if z.has(cx, cy) {
        return true;
    }
    let area = (c.r - c.l) * (c.t - c.b);
    area > 0.0001 && z.overlap(c) >= area * 0.2
}

/// Matrice affine (a, b, c, d, e, f) : x' = a x + c y + e, y' = b x + d y + f.
#[derive(Debug, Clone, Copy)]
struct M([f32; 6]);

impl M {
    const ID: M = M([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    fn of(b: &dyn PdfiumLibraryBindings, obj: FPDF_PAGEOBJECT) -> M {
        let mut m = FS_MATRIX { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 0.0, f: 0.0 };
        unsafe { b.FPDFPageObj_GetMatrix(obj, &mut m) };
        M([m.a, m.b, m.c, m.d, m.e, m.f])
    }
    fn apply(&self, x: f32, y: f32) -> (f32, f32) {
        let [a, b, c, d, e, f] = self.0;
        (a * x + c * y + e, b * x + d * y + f)
    }
    /// `self` après `inner` : p ↦ self(inner(p)).
    fn after(&self, inner: &M) -> M {
        let [a, b, c, d, e, f] = self.0;
        let [a2, b2, c2, d2, e2, f2] = inner.0;
        M([a * a2 + c * b2, b * a2 + d * b2, a * c2 + c * d2, b * c2 + d * d2, a * e2 + c * f2 + e, b * e2 + d * f2 + f])
    }
    fn rect(&self, r: &R) -> R {
        let pts = [self.apply(r.l, r.b), self.apply(r.r, r.b), self.apply(r.l, r.t), self.apply(r.r, r.t)];
        let mut out = R { l: f32::MAX, b: f32::MAX, r: f32::MIN, t: f32::MIN };
        for (x, y) in pts {
            out.l = out.l.min(x);
            out.r = out.r.max(x);
            out.b = out.b.min(y);
            out.t = out.t.max(y);
        }
        out
    }
    fn fs(&self) -> FS_MATRIX {
        let [a, b, c, d, e, f] = self.0;
        FS_MATRIX { a, b, c, d, e, f }
    }
}

fn bounds(b: &dyn PdfiumLibraryBindings, obj: FPDF_PAGEOBJECT) -> R {
    let (mut l, mut bt, mut r, mut t) = (0f32, 0f32, 0f32, 0f32);
    unsafe { b.FPDFPageObj_GetBounds(obj, &mut l, &mut bt, &mut r, &mut t) };
    R::new(l, bt, r, t)
}

/// Caractère du calque de texte de la page (coordonnées de la page).
struct Ch {
    c: char,
    rect: R,
    origin: (f32, f32),
    /// Angle des lettres, en radians, sens horaire (PDFium).
    angle: f32,
    removed: bool,
}

/// Où se trouve un objet : directement dans la page, ou dans un objet de formulaire.
#[derive(Clone, Copy)]
enum Holder {
    Page,
    Form(FPDF_PAGEOBJECT),
}

struct Ctx<'a> {
    b: &'a dyn PdfiumLibraryBindings,
    doc: FPDF_DOCUMENT,
    page: FPDF_PAGE,
    zones: Vec<R>,
    chars: HashMap<usize, Vec<Ch>>,
    report: RedactReport,
    /// Objets à insérer dans la page après le parcours : (index, objet).
    inserts: Vec<(usize, FPDF_PAGEOBJECT)>,
    /// Mots gardés à reposer en texte invisible : (caractères, objet d'origine, venu d'un OCR,
    /// suivi d'une espace).
    words: Vec<(Vec<usize>, usize, bool, bool)>,
}

/// Caviarde une page : `rects` en points PDF depuis le bas à gauche de la page affichée (gauche,
/// bas, droite, haut), recouverts de `fill`.
pub fn apply(doc: &PdfDocument, page: &PdfPage, fonts: &mut FontCache, rects: &[[f32; 4]], fill: [u8; 3]) -> Result<RedactReport> {
    let b = raw_bindings();
    let frame = crate::Frame::of(page);
    let zones: Vec<R> = rects
        .iter()
        .map(|&[x0, y0, x1, y1]| {
            let (l, bt, r, t) = frame.rect_to_content(x0, y0, x1, y1);
            R::new(l, bt, r, t)
        })
        .filter(|z| z.r - z.l > 0.01 && z.t - z.b > 0.01)
        .collect();
    if zones.is_empty() {
        return Ok(RedactReport::default());
    }
    let h = page.raw_handle();
    // Formulaires (XObject) touchés : déballés dans la page, leurs objets à leur place. Le flux
    // d'origine n'est plus employé par cette page (il reste à une autre page qui l'emploie).
    for _ in 0..8 {
        let mut unpacked = false;
        let count = unsafe { b.FPDFPage_CountObjects(h) };
        for idx in (0..count).rev() {
            let obj = unsafe { b.FPDFPage_GetObject(h, idx) };
            if !obj.is_null() && unsafe { b.FPDFPageObj_GetType(obj) } == FORM && zones.iter().any(|z| z.intersects(&bounds(b, obj))) {
                unpack(b, h, idx as usize, obj);
                unpacked = true;
            }
        }
        if !unpacked {
            break;
        }
    }
    let mut ctx = Ctx { b, doc: doc.raw_handle(), page: h, zones, chars: HashMap::new(), report: RedactReport::default(), inserts: Vec::new(), words: Vec::new() };

    // Calque de texte : chaque caractère, son objet et s'il est touché.
    let tp = unsafe { b.FPDFText_LoadPage(h) };
    if !tp.is_null() {
        let n = unsafe { b.FPDFText_CountChars(tp) };
        for i in 0..n {
            let obj = unsafe { b.FPDFText_GetTextObject(tp, i) };
            if obj.is_null() {
                continue;
            }
            let (mut l, mut r, mut bt, mut t) = (0f64, 0f64, 0f64, 0f64);
            unsafe { b.FPDFText_GetCharBox(tp, i, &mut l, &mut r, &mut bt, &mut t) };
            let (mut ox, mut oy) = (0f64, 0f64);
            unsafe { b.FPDFText_GetCharOrigin(tp, i, &mut ox, &mut oy) };
            let rect = R::new(l as f32, bt as f32, r as f32, t as f32);
            let c = char::from_u32(unsafe { b.FPDFText_GetUnicode(tp, i) }).unwrap_or('\u{fffd}');
            let removed = ctx.zones.iter().any(|z| hit(z, &rect));
            let angle = unsafe { b.FPDFText_GetCharAngle(tp, i) };
            ctx.chars.entry(obj as usize).or_default().push(Ch { c, rect, origin: (ox as f32, oy as f32), angle: if angle < 0.0 { 0.0 } else { angle }, removed });
        }
        unsafe { b.FPDFText_ClosePage(tp) };
    }

    // Objets de la page, du dernier au premier (les index restent valables).
    let count = unsafe { b.FPDFPage_CountObjects(h) };
    for idx in (0..count).rev() {
        let obj = unsafe { b.FPDFPage_GetObject(h, idx) };
        if !obj.is_null() {
            visit(&mut ctx, fonts, Holder::Page, idx as usize, idx as usize, obj, M::ID)?;
        }
    }
    let Ctx { inserts, words, chars, mut report, zones, .. } = ctx;
    // Les images de remplacement prennent la place des objets retirés (de la fin vers le début).
    let mut inserts = inserts;
    inserts.sort_by_key(|(i, _)| std::cmp::Reverse(*i));
    for (i, obj) in inserts {
        let n = unsafe { b.FPDFPage_CountObjects(h) } as usize;
        if unsafe { b.FPDFPage_InsertObjectAtIndex(h, obj, i.min(n)) } == 0 {
            unsafe { b.FPDFPage_InsertObject(h, obj) };
        }
    }
    // Mots gardés : texte invisible, cherchable et sélectionnable.
    for (word, owner, ocr, space) in &words {
        if let Some(list) = chars.get(owner) {
            let chs: Vec<&Ch> = word.iter().map(|&k| &list[k]).collect();
            if let Some(obj) = invisible_word(doc, fonts, &chs, *space)? {
                unsafe {
                    if *ocr {
                        b.FPDFPageObj_AddMark(obj, crate::ocr::MARK);
                    }
                    b.FPDFPage_InsertObject(h, obj);
                }
            }
        }
    }
    // Rectangles pleins par-dessus.
    for z in &zones {
        unsafe {
            let rect = b.FPDFPageObj_CreateNewRect(z.l, z.b, z.r - z.l, z.t - z.b);
            b.FPDFPageObj_SetFillColor(rect, fill[0] as _, fill[1] as _, fill[2] as _, 255);
            b.FPDFPath_SetDrawMode(rect, 1, 0);
            b.FPDFPage_InsertObject(h, rect);
        }
    }
    report.annotations = annotations(b, h, &zones);
    if unsafe { b.FPDFPage_GenerateContent(h) } == 0 {
        bail!("contenu de la page non régénéré");
    }
    Ok(report)
}

/// Un objet (de la page ou d'un formulaire) : `index` dans son conteneur, `page_index` place de
/// l'objet de premier niveau dans la page, `m` matrice du conteneur vers la page.
fn visit(ctx: &mut Ctx, fonts: &mut FontCache, holder: Holder, index: usize, page_index: usize, obj: FPDF_PAGEOBJECT, m: M) -> Result<()> {
    let b = ctx.b;
    let kind = unsafe { b.FPDFPageObj_GetType(obj) };
    let local = bounds(b, obj);
    let area = m.rect(&local);
    if !ctx.zones.iter().any(|z| z.intersects(&area)) {
        return Ok(());
    }
    match kind {
        TEXT => text(ctx, fonts, holder, index, page_index, obj, m, local)?,
        IMAGE => image(ctx, holder, index, page_index, obj, m, local)?,
        PATH | SHADING => {
            if ctx.zones.iter().any(|z| z.contains(&area)) {
                remove(b, ctx.page, holder, obj);
                ctx.report.paths += 1;
            }
        }
        FORM => {
            let inner = m.after(&M::of(b, obj));
            let n = unsafe { b.FPDFFormObj_CountObjects(obj) };
            for i in (0..n.max(0)).rev() {
                let child = unsafe { b.FPDFFormObj_GetObject(obj, i as _) };
                if !child.is_null() {
                    visit(ctx, fonts, Holder::Form(obj), i as usize, page_index, child, inner)?;
                }
            }
        }
        _ => {}
    }
    Ok(())
}

/// Sort les objets d'un formulaire dans la page (même place, même aspect) et retire le formulaire.
fn unpack(b: &dyn PdfiumLibraryBindings, page: FPDF_PAGE, idx: usize, form: FPDF_PAGEOBJECT) {
    let m = M::of(b, form);
    let n = unsafe { b.FPDFFormObj_CountObjects(form) }.max(0);
    let children: Vec<FPDF_PAGEOBJECT> = (0..n).map(|i| unsafe { b.FPDFFormObj_GetObject(form, i as _) }).filter(|c| !c.is_null()).collect();
    let [a, bb, c, d, e, f] = m.0;
    for (k, child) in children.into_iter().enumerate() {
        unsafe {
            if b.FPDFFormObj_RemoveObject(form, child) == 0 {
                continue;
            }
            b.FPDFPageObj_Transform(child, a as f64, bb as f64, c as f64, d as f64, e as f64, f as f64);
            if b.FPDFPage_InsertObjectAtIndex(page, child, idx + 1 + k) == 0 {
                b.FPDFPage_InsertObject(page, child);
            }
        }
    }
    unsafe {
        if b.FPDFPage_RemoveObject(page, form) != 0 {
            b.FPDFPageObj_Destroy(form);
        }
    }
}

fn remove(b: &dyn PdfiumLibraryBindings, page: FPDF_PAGE, holder: Holder, obj: FPDF_PAGEOBJECT) {
    unsafe {
        let ok = match holder {
            Holder::Page => b.FPDFPage_RemoveObject(page, obj),
            Holder::Form(f) => b.FPDFFormObj_RemoveObject(f, obj),
        };
        if ok != 0 {
            b.FPDFPageObj_Destroy(obj);
        }
    }
}

/// Place d'un objet de remplacement : à la place de l'objet dans la page, ou juste après l'objet
/// de formulaire qui le contenait.
fn slot(holder: Holder, index: usize, page_index: usize) -> usize {
    match holder {
        Holder::Page => index,
        Holder::Form(_) => page_index + 1,
    }
}

#[allow(clippy::too_many_arguments)]
fn text(ctx: &mut Ctx, _fonts: &mut FontCache, holder: Holder, index: usize, page_index: usize, obj: FPDF_PAGEOBJECT, m: M, local: R) -> Result<()> {
    let b = ctx.b;
    let key = obj as usize;
    let (removed, total) = ctx.chars.get(&key).map(|l| (l.iter().filter(|c| c.removed).count(), l.len())).unwrap_or((0, 0));
    // Objet sans caractère connu mais touché : retiré entièrement (on ne sait pas ce qu'il dit).
    if total > 0 && removed == 0 {
        return Ok(());
    }
    let invisible = unsafe { b.FPDFTextObj_GetTextRenderMode(obj) } == INVISIBLE;
    let ocr = unsafe { crate::ocr::is_ours(b, obj) };
    let mut erase: Vec<R> = ctx.zones.clone();
    if let Some(list) = ctx.chars.get(&key) {
        erase.extend(list.iter().filter(|c| c.removed).map(|c| c.rect.grow(0.3)));
    }
    if !invisible {
        let bm = unsafe { b.FPDFTextObj_GetRenderedBitmap(ctx.doc, ctx.page, obj, SCALE) };
        if !bm.is_null() {
            let (w, h) = unsafe { (b.FPDFBitmap_GetWidth(bm), b.FPDFBitmap_GetHeight(bm)) };
            let stride = unsafe { b.FPDFBitmap_GetStride(bm) } as usize;
            let buf = unsafe { std::slice::from_raw_parts_mut(b.FPDFBitmap_GetBuffer(bm) as *mut u8, stride * h.max(0) as usize) };
            let mut opaque = false;
            for y in 0..h.max(0) as usize {
                for x in 0..w.max(0) as usize {
                    let o = y * stride + x * 4;
                    if buf[o + 3] == 0 {
                        continue;
                    }
                    let (px, py) = m.apply(local.l + (x as f32 + 0.5) / SCALE, local.t - (y as f32 + 0.5) / SCALE);
                    if erase.iter().any(|z| z.has(px, py)) {
                        buf[o..o + 4].copy_from_slice(&[0, 0, 0, 0]);
                    } else {
                        opaque = true;
                    }
                }
            }
            if opaque {
                let img = unsafe { b.FPDFPageObj_NewImageObj(ctx.doc) };
                if !img.is_null() && unsafe { b.FPDFImageObj_SetBitmap(std::ptr::null_mut(), 0, img, bm) } != 0 {
                    let place = m.after(&M([w as f32 / SCALE, 0.0, 0.0, h as f32 / SCALE, local.l, local.t - h as f32 / SCALE]));
                    unsafe { b.FPDFPageObj_SetMatrix(img, &place.fs()) };
                    ctx.inserts.push((slot(holder, index, page_index), img));
                } else if !img.is_null() {
                    unsafe { b.FPDFPageObj_Destroy(img) };
                }
            }
            unsafe { b.FPDFBitmap_Destroy(bm) };
        }
    }
    // Mots gardés : suites de caractères non retirés, coupées aux espaces et aux caractères retirés.
    if let Some(list) = ctx.chars.get(&key) {
        let mut word: Vec<usize> = Vec::new();
        for (k, c) in list.iter().enumerate() {
            if c.removed || c.c.is_whitespace() || c.c.is_control() {
                if !word.is_empty() {
                    ctx.words.push((std::mem::take(&mut word), key, ocr, true));
                }
            } else {
                word.push(k);
            }
        }
        if !word.is_empty() {
            ctx.words.push((word, key, ocr, false));
        }
    }
    ctx.report.chars += if total == 0 { 1 } else { removed };
    remove(b, ctx.page, holder, obj);
    Ok(())
}

/// Mot gardé, en texte invisible posé sur sa place (police standard étirée à sa longueur).
/// `space` : une espace finale garde les mots séparés au copier-coller.
fn invisible_word(doc: &PdfDocument, fonts: &mut FontCache, chs: &[&Ch], space: bool) -> Result<Option<FPDF_PAGEOBJECT>> {
    let b = raw_bindings();
    let Some(first) = chs.first() else { return Ok(None) };
    let text: String = chs.iter().map(|c| c.c).collect();
    // Direction de lecture (angle en sens horaire) et étendue du mot le long de cette direction.
    let (dx, dy) = (first.angle.cos(), -first.angle.sin());
    let (nx, ny) = (-dy, dx);
    let (mut lo, mut hi, mut size) = (f32::MAX, f32::MIN, 0f32);
    for c in chs {
        let mut across = (f32::MAX, f32::MIN);
        for (x, y) in [(c.rect.l, c.rect.b), (c.rect.r, c.rect.b), (c.rect.l, c.rect.t), (c.rect.r, c.rect.t)] {
            let (rx, ry) = (x - first.origin.0, y - first.origin.1);
            let along = rx * dx + ry * dy;
            lo = lo.min(along);
            hi = hi.max(along);
            let a = rx * nx + ry * ny;
            across = (across.0.min(a), across.1.max(a));
        }
        size = size.max(across.1 - across.0);
    }
    let length = hi - lo;
    if length <= 0.01 {
        return Ok(None);
    }
    let size = (size * 1.15).clamp(2.0, 400.0);
    let style = TextStyle { family: Family::Sans, bold: false, italic: false, size, color: [0, 0, 0] };
    let obj = crate::pagetext::new_text_object(doc, fonts, &text, &style)?;
    let r = bounds(b, obj);
    let natural = (r.r - r.l).max(0.01);
    let sx = length / natural;
    // Étiré le long de la ligne, tourné dans le sens de lecture, posé à l'origine du mot.
    let (sx0, sy0) = (first.origin.0 + dx * lo, first.origin.1 + dy * lo);
    let place = M([dx, dy, nx, ny, sx0, sy0]).after(&M([sx, 0.0, 0.0, 1.0, -r.l * sx, 0.0]));
    unsafe {
        b.FPDFPageObj_Transform(obj, place.0[0] as f64, place.0[1] as f64, place.0[2] as f64, place.0[3] as f64, place.0[4] as f64, place.0[5] as f64);
        b.FPDFTextObj_SetTextRenderMode(obj, INVISIBLE as _);
        if space {
            let wide: Vec<u16> = format!("{text} ").encode_utf16().chain(std::iter::once(0)).collect();
            b.FPDFText_SetText(obj, wide.as_ptr() as _);
        }
    }
    Ok(Some(obj))
}

fn image(ctx: &mut Ctx, holder: Holder, index: usize, page_index: usize, obj: FPDF_PAGEOBJECT, m: M, local: R) -> Result<()> {
    let b = ctx.b;
    let bm = unsafe { b.FPDFImageObj_GetRenderedBitmap(ctx.doc, ctx.page, obj) };
    if bm.is_null() {
        // Image illisible mais touchée : retirée.
        remove(b, ctx.page, holder, obj);
        ctx.report.images += 1;
        return Ok(());
    }
    let (w, h) = unsafe { (b.FPDFBitmap_GetWidth(bm).max(1), b.FPDFBitmap_GetHeight(bm).max(1)) };
    let format = unsafe { b.FPDFBitmap_GetFormat(bm) };
    let bpp = match format {
        1 => 1,
        2 => 3,
        _ => 4,
    };
    let stride = unsafe { b.FPDFBitmap_GetStride(bm) } as usize;
    let buf = unsafe { std::slice::from_raw_parts_mut(b.FPDFBitmap_GetBuffer(bm) as *mut u8, stride * h as usize) };
    let (pw, ph) = ((local.r - local.l) / w as f32, (local.t - local.b) / h as f32);
    let mut painted = false;
    for y in 0..h as usize {
        for x in 0..w as usize {
            let (px, py) = m.apply(local.l + (x as f32 + 0.5) * pw, local.t - (y as f32 + 0.5) * ph);
            if ctx.zones.iter().any(|z| z.has(px, py)) {
                let o = y * stride + x * bpp;
                match bpp {
                    1 => buf[o] = 0,
                    3 => buf[o..o + 3].copy_from_slice(&[0, 0, 0]),
                    _ => buf[o..o + 4].copy_from_slice(&[0, 0, 0, 255]),
                }
                painted = true;
            }
        }
    }
    if painted {
        // Image entièrement opaque (scan) : écrite sans masque de transparence.
        let opaque = bpp == 4 && (0..h as usize).all(|y| (0..w as usize).all(|x| buf[y * stride + x * 4 + 3] == 255));
        let source = if opaque { unsafe { b.FPDFBitmap_Create(w, h, 0) } } else { std::ptr::null_mut() };
        if !source.is_null() {
            let s2 = unsafe { b.FPDFBitmap_GetStride(source) } as usize;
            let dst = unsafe { std::slice::from_raw_parts_mut(b.FPDFBitmap_GetBuffer(source) as *mut u8, s2 * h as usize) };
            for y in 0..h as usize {
                dst[y * s2..y * s2 + w as usize * 4].copy_from_slice(&buf[y * stride..y * stride + w as usize * 4]);
            }
        }
        let used = if source.is_null() { bm } else { source };
        let img = unsafe { b.FPDFPageObj_NewImageObj(ctx.doc) };
        let ok = !img.is_null() && unsafe { b.FPDFImageObj_SetBitmap(std::ptr::null_mut(), 0, img, used) } != 0;
        if !source.is_null() {
            unsafe { b.FPDFBitmap_Destroy(source) };
        }
        if ok {
            let place = m.after(&M([local.r - local.l, 0.0, 0.0, local.t - local.b, local.l, local.b]));
            unsafe { b.FPDFPageObj_SetMatrix(img, &place.fs()) };
            ctx.inserts.push((slot(holder, index, page_index), img));
            remove(b, ctx.page, holder, obj);
            ctx.report.images += 1;
        } else {
            if !img.is_null() {
                unsafe { b.FPDFPageObj_Destroy(img) };
            }
            unsafe { b.FPDFBitmap_Destroy(bm) };
            bail!("image non remplacée");
        }
    }
    unsafe { b.FPDFBitmap_Destroy(bm) };
    Ok(())
}

/// Commentaires, liens et champs touchés : retirés, avec leurs fenêtres et leurs réponses.
fn annotations(b: &dyn PdfiumLibraryBindings, page: FPDF_PAGE, zones: &[R]) -> usize {
    let n = unsafe { b.FPDFPage_GetAnnotCount(page) };
    struct A {
        subtype: i32,
        hit: bool,
        links: Vec<i32>,
        name: Option<String>,
        reply_to: Option<String>,
    }
    let read = |a: FPDF_ANNOTATION, key: &str| -> Option<String> {
        unsafe {
            if b.FPDFAnnot_HasKey(a, key) == 0 {
                return None;
            }
            let len = b.FPDFAnnot_GetStringValue(a, key, std::ptr::null_mut(), 0);
            let mut buf = vec![0u16; (len as usize).div_ceil(2).max(1)];
            b.FPDFAnnot_GetStringValue(a, key, buf.as_mut_ptr(), len);
            while buf.last() == Some(&0) {
                buf.pop();
            }
            Some(String::from_utf16_lossy(&buf))
        }
    };
    let mut all = Vec::new();
    for i in 0..n {
        let a = unsafe { b.FPDFPage_GetAnnot(page, i) };
        if a.is_null() {
            all.push(A { subtype: 0, hit: false, links: vec![], name: None, reply_to: None });
            continue;
        }
        let subtype = unsafe { b.FPDFAnnot_GetSubtype(a) };
        let mut r = FS_RECTF { left: 0.0, top: 0.0, right: 0.0, bottom: 0.0 };
        let rect = (unsafe { b.FPDFAnnot_GetRect(a, &mut r) } != 0).then(|| R::new(r.left, r.bottom, r.right, r.top));
        let hit = subtype != POPUP && rect.is_some_and(|r| zones.iter().any(|z| z.intersects(&r)));
        // Liens vers d'autres annotations : fenêtre, parent, réponse à.
        let mut links = Vec::new();
        for key in ["Popup", "Parent", "IRT"] {
            let l = unsafe { b.FPDFAnnot_GetLinkedAnnot(a, key) };
            if !l.is_null() {
                let j = unsafe { b.FPDFPage_GetAnnotIndex(page, l) };
                if j >= 0 {
                    links.push(j);
                }
                unsafe { b.FPDFPage_CloseAnnot(l) };
            }
        }
        all.push(A { subtype, hit, links, name: read(a, "NM"), reply_to: read(a, "PDFReaderReplyTo") });
        unsafe { b.FPDFPage_CloseAnnot(a) };
    }
    // Propagation : fenêtre d'un retiré, réponse ou fenêtre dont le parent est retiré.
    let mut gone: BTreeSet<usize> = all.iter().enumerate().filter(|(_, a)| a.hit).map(|(i, _)| i).collect();
    loop {
        let mut more = Vec::new();
        let names: HashSet<&str> = gone.iter().filter_map(|&i| all[i].name.as_deref()).collect();
        for (i, a) in all.iter().enumerate() {
            if gone.contains(&i) {
                for &j in &a.links {
                    if all.get(j as usize).is_some_and(|t| t.subtype == POPUP) && !gone.contains(&(j as usize)) {
                        more.push(j as usize);
                    }
                }
            } else if a.links.iter().any(|&j| gone.contains(&(j as usize))) || a.reply_to.as_deref().is_some_and(|r| names.contains(r)) {
                more.push(i);
            }
        }
        if more.is_empty() {
            break;
        }
        gone.extend(more);
    }
    for &i in gone.iter().rev() {
        unsafe {
            if all[i].subtype == WIDGET {
                // Valeur du champ effacée (sur le widget et sur le champ parent).
                let a = b.FPDFPage_GetAnnot(page, i as i32);
                if !a.is_null() {
                    for mode in 0..3 {
                        b.FPDFAnnot_SetAP(a, mode, std::ptr::null());
                    }
                    for target in [a, b.FPDFAnnot_GetLinkedAnnot(a, "Parent")] {
                        if !target.is_null() && b.FPDFAnnot_HasKey(target, "V") != 0 {
                            b.FPDFAnnot_SetStringValue_str(target, "V", "");
                        }
                        if target != a && !target.is_null() {
                            b.FPDFPage_CloseAnnot(target);
                        }
                    }
                    b.FPDFPage_CloseAnnot(a);
                }
            }
            b.FPDFPage_RemoveAnnot(page, i as i32);
        }
    }
    gone.iter().filter(|&&i| all[i].subtype != POPUP).count()
}

/// Retire du fichier ce que plus rien n'utilise : entrées de ressources que le contenu (page ou
/// formulaire) ne nomme plus, vignettes et données privées des pages, objets non référencés.
/// `plain` : PDF en clair.
pub fn purge(plain: &[u8]) -> Result<Vec<u8>> {
    let mut doc = Document::load_mem(plain).context("lecture du document")?;
    if doc.is_encrypted() {
        bail!("encrypted");
    }
    // Contenus : (où sont leurs ressources, noms employés).
    enum Res {
        /// Dictionnaire direct dans l'objet (page ou flux de formulaire).
        Direct(ObjectId),
        Indirect(ObjectId),
    }
    let mut users: Vec<(Res, HashSet<Vec<u8>>)> = Vec::new();
    let names_in = |content: &[u8]| -> Option<HashSet<Vec<u8>>> {
        let ops = lopdf::content::Content::decode(content).ok()?;
        let mut set = HashSet::new();
        for op in ops.operations {
            for o in op.operands {
                collect_names(&o, &mut set);
            }
        }
        Some(set)
    };
    let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
    for id in &pages {
        let content = doc.get_page_content(*id);
        let Some(set) = names_in(&content) else { continue };
        let Ok(dict) = doc.get_dictionary(*id) else { continue };
        match dict.get(b"Resources") {
            Ok(Object::Reference(r)) => users.push((Res::Indirect(*r), set)),
            Ok(Object::Dictionary(_)) => users.push((Res::Direct(*id), set)),
            _ => {}
        }
    }
    let forms: Vec<ObjectId> = doc
        .objects
        .iter()
        .filter(|(_, o)| matches!(o, Object::Stream(s) if s.dict.get(b"Subtype").ok().and_then(|n| n.as_name().ok()) == Some(b"Form")))
        .map(|(id, _)| *id)
        .collect();
    for id in forms {
        let Ok(Object::Stream(s)) = doc.get_object(id) else { continue };
        let data = s.decompressed_content().unwrap_or_else(|_| s.content.clone());
        let Some(set) = names_in(&data) else { continue };
        match s.dict.get(b"Resources") {
            Ok(Object::Reference(r)) => users.push((Res::Indirect(*r), set)),
            Ok(Object::Dictionary(_)) => users.push((Res::Direct(id), set)),
            _ => {}
        }
    }
    // Dictionnaires partagés : union des noms de tous leurs utilisateurs.
    let mut shared: HashMap<ObjectId, HashSet<Vec<u8>>> = HashMap::new();
    let mut direct: Vec<(ObjectId, HashSet<Vec<u8>>)> = Vec::new();
    for (res, set) in users {
        match res {
            Res::Indirect(r) => shared.entry(r).or_default().extend(set),
            Res::Direct(owner) => direct.push((owner, set)),
        }
    }
    for (owner, used) in direct {
        match doc.objects.get_mut(&owner) {
            Some(Object::Dictionary(d)) => prune_resources(d.get_mut(b"Resources").ok().and_then(|r| r.as_dict_mut().ok()), &used),
            Some(Object::Stream(s)) => prune_resources(s.dict.get_mut(b"Resources").ok().and_then(|r| r.as_dict_mut().ok()), &used),
            _ => {}
        }
    }
    for (id, used) in shared {
        if let Some(Object::Dictionary(d)) = doc.objects.get_mut(&id) {
            prune_resources(Some(d), &used);
        }
    }
    drop_orphan_fields(&mut doc, &pages);
    // Vignettes et données privées d'application : elles peuvent montrer l'ancien contenu.
    for id in &pages {
        if let Ok(d) = doc.get_dictionary_mut(*id) {
            d.remove(b"Thumb");
            d.remove(b"PieceInfo");
        }
    }
    doc.prune_objects();
    doc.compress();
    let mut out = Vec::new();
    doc.save_to(&mut out).context("écriture du document caviardé")?;
    Ok(out)
}

/// Champs de formulaire dont le widget n'est plus sur aucune page (caviardé) : retirés de
/// /AcroForm, sinon leur valeur et leur apparence resteraient dans le fichier.
fn drop_orphan_fields(doc: &mut Document, pages: &[ObjectId]) {
    let mut on_pages: HashSet<ObjectId> = HashSet::new();
    for id in pages {
        let Ok(d) = doc.get_dictionary(*id) else { continue };
        let annots = match d.get(b"Annots") {
            Ok(Object::Array(a)) => a.clone(),
            Ok(Object::Reference(r)) => doc.get_object(*r).ok().and_then(|o| o.as_array().ok().cloned()).unwrap_or_default(),
            _ => Vec::new(),
        };
        on_pages.extend(annots.iter().filter_map(|o| o.as_reference().ok()));
    }
    let Ok(catalog) = doc.catalog() else { return };
    let form_id = match catalog.get(b"AcroForm") {
        Ok(Object::Reference(r)) => Some(*r),
        _ => None,
    };
    let is_widget = |doc: &Document, id: ObjectId| doc.get_dictionary(id).ok().and_then(|d| d.get(b"Subtype").ok()).and_then(|n| n.as_name().ok()) == Some(b"Widget");
    // Garde-t-on ce champ ? (et liste filtrée de ses enfants)
    fn keep(doc: &Document, id: ObjectId, on_pages: &HashSet<ObjectId>, is_widget: &dyn Fn(&Document, ObjectId) -> bool, edits: &mut Vec<(ObjectId, Vec<Object>)>, depth: u32) -> bool {
        if depth > 32 {
            return true;
        }
        let Ok(d) = doc.get_dictionary(id) else { return true };
        if let Ok(Object::Array(kids)) = d.get(b"Kids") {
            if kids.is_empty() {
                return true;
            }
            let kept: Vec<Object> = kids.iter().filter(|k| k.as_reference().map(|r| keep(doc, r, on_pages, is_widget, edits, depth + 1)).unwrap_or(true)).cloned().collect();
            if kept.len() != kids.len() {
                edits.push((id, kept.clone()));
            }
            return !kept.is_empty();
        }
        !is_widget(doc, id) || on_pages.contains(&id)
    }
    let fields: Vec<Object> = {
        let form = match form_id {
            Some(r) => doc.get_dictionary(r).ok(),
            None => catalog.get(b"AcroForm").ok().and_then(|o| o.as_dict().ok()),
        };
        match form.and_then(|f| f.get(b"Fields").ok()) {
            Some(Object::Array(a)) => a.clone(),
            _ => return,
        }
    };
    let mut edits = Vec::new();
    let kept: Vec<Object> = fields.iter().filter(|f| f.as_reference().map(|r| keep(doc, r, &on_pages, &is_widget, &mut edits, 0)).unwrap_or(true)).cloned().collect();
    for (id, kids) in edits {
        if let Ok(d) = doc.get_dictionary_mut(id) {
            d.set("Kids", Object::Array(kids));
        }
    }
    if kept.len() != fields.len() {
        let form = match form_id {
            Some(r) => doc.get_dictionary_mut(r).ok(),
            None => doc.catalog_mut().ok().and_then(|c| c.get_mut(b"AcroForm").ok()).and_then(|o| o.as_dict_mut().ok()),
        };
        if let Some(f) = form {
            f.set("Fields", Object::Array(kept));
        }
    }
}

fn collect_names(o: &Object, set: &mut HashSet<Vec<u8>>) {
    match o {
        Object::Name(n) => {
            set.insert(n.clone());
        }
        Object::Array(a) => a.iter().for_each(|x| collect_names(x, set)),
        Object::Dictionary(d) => d.iter().for_each(|(_, x)| collect_names(x, set)),
        _ => {}
    }
}

/// Retire des catégories de ressources nommées les entrées que le contenu n'emploie pas.
fn prune_resources(res: Option<&mut Dictionary>, used: &HashSet<Vec<u8>>) {
    let Some(res) = res else { return };
    for cat in [&b"XObject"[..], b"Font", b"ExtGState", b"Pattern", b"Shading", b"Properties"] {
        if let Ok(Object::Dictionary(d)) = res.get_mut(cat) {
            let gone: Vec<Vec<u8>> = d.iter().map(|(k, _)| k.clone()).filter(|k| !used.contains(k)).collect();
            for k in gone {
                d.remove(&k);
            }
        }
    }
}
