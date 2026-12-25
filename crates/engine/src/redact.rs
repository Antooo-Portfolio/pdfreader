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
//! - Contenu des objets de formulaire (XObject) : traité comme celui de la page, dans une copie.
//!
//! Seuls les dessins touchés changent (voir `surgery`) : dégradés, motifs et masques sont gardés.
//!
//! Le document caviardé passe ensuite par `purge` : les ressources que plus aucun contenu
//! n'utilise (ancienne image, ancien flux) et les objets que plus rien ne référence sont retirés,
//! pour que rien de ce qui a été caviardé ne reste dans le fichier enregistré.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use anyhow::{Context, Result, bail};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use pdfium_render::prelude::*;
use serde::{Deserialize, Serialize};

use crate::pagetext::{Family, FontCache, TextStyle};
use crate::surgery::{self, Surgeon};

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
}

fn bounds(b: &dyn PdfiumLibraryBindings, obj: FPDF_PAGEOBJECT) -> R {
    let (mut l, mut bt, mut r, mut t) = (0f32, 0f32, 0f32, 0f32);
    unsafe { b.FPDFPageObj_GetBounds(obj, &mut l, &mut bt, &mut r, &mut t) };
    R::new(l, bt, r, t)
}

/// Caractère du calque de texte de la page (coordonnées de la page).
#[derive(Clone)]
struct Ch {
    c: char,
    rect: R,
    origin: (f32, f32),
    /// Angle des lettres, en radians, sens horaire (PDFium).
    angle: f32,
    removed: bool,
}

/// Mot gardé, à reposer en texte invisible.
struct Word {
    chars: Vec<Ch>,
    /// Venu d'un OCR.
    ocr: bool,
    /// Suivi d'une espace.
    space: bool,
}

/// Image qui remplace un dessin, et sa place dans le repère du flux.
struct Swap {
    op: usize,
    image: Stream,
    mask: Option<Stream>,
    place: M,
}

/// Travail sur une page : lu dans la copie numérotée, puis fait dans le vrai contenu.
struct Ctx<'a> {
    b: &'a dyn PdfiumLibraryBindings,
    doc: FPDF_DOCUMENT,
    page: FPDF_PAGE,
    zones: &'a [R],
    chars: HashMap<usize, Vec<Ch>>,
    work: &'a mut Work,
}

#[derive(Default)]
struct Work {
    report: RedactReport,
    texts: Vec<usize>,
    removed: Vec<usize>,
    swaps: Vec<Swap>,
}

fn op_of(b: &dyn PdfiumLibraryBindings, obj: FPDF_PAGEOBJECT) -> Result<usize> {
    surgery::op_of(b, obj).context("dessin introuvable dans le contenu de la page")
}

/// Caviarde les pages d'un PDF en clair : pour chacune, `areas` donne son index et ses rectangles en
/// points PDF depuis le bas à gauche de la page affichée (gauche, bas, droite, haut), recouverts de
/// `fill`. Seuls les dessins touchés changent ; le reste de la page garde ses octets. Le résultat
/// doit encore passer par [`purge`].
pub fn apply(pdfium: &Pdfium, plain: &[u8], areas: &[(i32, Vec<[f32; 4]>)], fill: [u8; 3]) -> Result<(Vec<u8>, RedactReport)> {
    let b = raw_bindings();
    let load = |bytes: Vec<u8>| pdfium.load_pdf_from_byte_vec(bytes, None).map_err(|e| anyhow::anyhow!("{e:?}"));
    let doc = load(plain.to_vec())?;
    let mut zones: BTreeMap<i32, Vec<R>> = BTreeMap::new();
    for (index, rects) in areas {
        let frame = crate::Frame::of(&doc.pages().get(*index)?);
        let list = rects.iter().map(|&[x0, y0, x1, y1]| {
            let (l, bt, r, t) = frame.rect_to_content(x0, y0, x1, y1);
            R::new(l, bt, r, t)
        });
        zones.entry(*index).or_default().extend(list.filter(|z| z.r - z.l > 0.01 && z.t - z.b > 0.01));
    }
    drop(doc);
    zones.retain(|_, z| !z.is_empty());
    if zones.is_empty() {
        return Ok((plain.to_vec(), RedactReport::default()));
    }
    let pages: Vec<i32> = zones.keys().copied().collect();
    let mut s = Surgeon::open(plain, &pages)?;
    s.drawn_text = true;
    // Groupes (XObject) touchés : copiés pour cette page, leur contenu numéroté à son tour. L'original
    // reste à une autre page qui l'emploie.
    let mut depth = 0;
    let doc = loop {
        let doc = load(s.tagged()?)?;
        let mut forms = Vec::new();
        for (index, zones) in &zones {
            let page = doc.pages().get(*index)?;
            let h = page.raw_handle();
            let mut todo: Vec<(FPDF_PAGEOBJECT, M)> = (0..unsafe { b.FPDFPage_CountObjects(h) }).map(|i| (unsafe { b.FPDFPage_GetObject(h, i) }, M::ID)).collect();
            while let Some((obj, m)) = todo.pop() {
                if obj.is_null() || unsafe { b.FPDFPageObj_GetType(obj) } != FORM || !zones.iter().any(|z| z.intersects(&m.rect(&bounds(b, obj)))) {
                    continue;
                }
                let k = op_of(b, obj)?;
                if s.is_open(k) {
                    let inner = m.after(&M::of(b, obj));
                    todo.extend((0..unsafe { b.FPDFFormObj_CountObjects(obj) }.max(0)).map(|i| (unsafe { b.FPDFFormObj_GetObject(obj, i as _) }, inner)));
                } else {
                    forms.push(k);
                }
            }
        }
        if forms.is_empty() {
            break doc;
        }
        depth += 1;
        if depth > 32 {
            bail!("groupes trop imbriqués");
        }
        drop(doc);
        for k in forms {
            s.open_form(k)?;
        }
    };

    let mut work = Work::default();
    let mut words: Vec<(i32, Vec<Word>)> = Vec::new();
    for (index, zones) in &zones {
        let page = doc.pages().get(*index)?;
        let h = page.raw_handle();
        let mut ctx = Ctx { b, doc: doc.raw_handle(), page: h, zones, chars: characters(b, h, zones), work: &mut work };
        let mut kept = Vec::new();
        for i in 0..unsafe { b.FPDFPage_CountObjects(h) } {
            visit(&mut ctx, unsafe { b.FPDFPage_GetObject(h, i) }, M::ID, &mut kept)?;
        }
        words.push((*index, kept));
    }
    drop(doc);
    // Les textes d'abord : leurs places sont mesurées sur le contenu encore intact.
    s.remove_text(pdfium, &work.texts, None)?;
    for k in work.removed {
        s.remove(k)?;
    }
    for w in work.swaps {
        s.draw_instead(w.op, w.image, w.mask, &w.place.0.map(f64::from))?;
    }

    // Ajouts purs, dans un flux à part : mots gardés et rectangles pleins ; annotations retirées.
    let doc = load(s.finish()?)?;
    let mut fonts = FontCache::new();
    let mut report = work.report;
    for (index, kept) in &words {
        let page = doc.pages().get(*index)?;
        let h = page.raw_handle();
        for w in kept {
            if let Some(obj) = invisible_word(&doc, &mut fonts, &w.chars.iter().collect::<Vec<_>>(), w.space)? {
                unsafe {
                    if w.ocr {
                        b.FPDFPageObj_AddMark(obj, crate::ocr::MARK);
                    }
                    b.FPDFPage_InsertObject(h, obj);
                }
            }
        }
        for z in &zones[index] {
            unsafe {
                let rect = b.FPDFPageObj_CreateNewRect(z.l, z.b, z.r - z.l, z.t - z.b);
                b.FPDFPageObj_SetFillColor(rect, fill[0] as _, fill[1] as _, fill[2] as _, 255);
                b.FPDFPath_SetDrawMode(rect, 1, 0);
                b.FPDFPage_InsertObject(h, rect);
            }
        }
        report.annotations += annotations(b, h, &zones[index]);
        if unsafe { b.FPDFPage_GenerateContent(h) } == 0 {
            bail!("contenu de la page non régénéré");
        }
    }
    Ok((doc.save_to_bytes().map_err(|e| anyhow::anyhow!("{e:?}"))?, report))
}

/// Calque de texte : chaque caractère, rangé par objet, et s'il est touché.
fn characters(b: &dyn PdfiumLibraryBindings, page: FPDF_PAGE, zones: &[R]) -> HashMap<usize, Vec<Ch>> {
    let mut chars: HashMap<usize, Vec<Ch>> = HashMap::new();
    let tp = unsafe { b.FPDFText_LoadPage(page) };
    if tp.is_null() {
        return chars;
    }
    for i in 0..unsafe { b.FPDFText_CountChars(tp) } {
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
        let angle = unsafe { b.FPDFText_GetCharAngle(tp, i) };
        chars.entry(obj as usize).or_default().push(Ch { c, rect, origin: (ox as f32, oy as f32), angle: angle.max(0.0), removed: zones.iter().any(|z| hit(z, &rect)) });
    }
    unsafe { b.FPDFText_ClosePage(tp) };
    chars
}

/// Un objet de la page ou d'un groupe ; `m` : matrice de son conteneur vers la page.
fn visit(ctx: &mut Ctx, obj: FPDF_PAGEOBJECT, m: M, words: &mut Vec<Word>) -> Result<()> {
    let b = ctx.b;
    if obj.is_null() {
        return Ok(());
    }
    let local = bounds(b, obj);
    let area = m.rect(&local);
    if !ctx.zones.iter().any(|z| z.intersects(&area)) {
        return Ok(());
    }
    match unsafe { b.FPDFPageObj_GetType(obj) } {
        TEXT => text(ctx, obj, m, local, words)?,
        IMAGE => image(ctx, obj, m, local)?,
        PATH | SHADING => {
            if ctx.zones.iter().any(|z| z.contains(&area)) {
                ctx.work.removed.push(op_of(b, obj)?);
                ctx.work.report.paths += 1;
            }
        }
        FORM => {
            let inner = m.after(&M::of(b, obj));
            for i in 0..unsafe { b.FPDFFormObj_CountObjects(obj) }.max(0) {
                visit(ctx, unsafe { b.FPDFFormObj_GetObject(obj, i as _) }, inner, words)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// Pixels RVBA (haut en premier) → image PDF, avec son masque si elle n'est pas opaque.
fn picture(w: usize, h: usize, rgba: &[u8]) -> (Stream, Option<Stream>) {
    let flate = |space: &str, data: Vec<u8>| {
        let mut s = crate::pageimages::xobject(w as u32, h as u32, space, data);
        let _ = s.compress();
        s
    };
    let color = flate("DeviceRGB", rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect());
    let mask = rgba.as_chunks::<4>().0.iter().any(|p| p[3] != 255).then(|| flate("DeviceGray", rgba.as_chunks::<4>().0.iter().map(|p| p[3]).collect()));
    (color, mask)
}

/// Pixels d'une image de PDFium, en RVBA ; l'image est libérée.
fn pixels(b: &dyn PdfiumLibraryBindings, bm: FPDF_BITMAP) -> (usize, usize, Vec<u8>) {
    let (w, h) = unsafe { (b.FPDFBitmap_GetWidth(bm).max(0) as usize, b.FPDFBitmap_GetHeight(bm).max(0) as usize) };
    // 1 : gris, 2 : BVR, 3 : BVR et un octet libre, 4 : BVRA.
    let format = unsafe { b.FPDFBitmap_GetFormat(bm) };
    let bpp = match format {
        1 => 1,
        2 => 3,
        _ => 4,
    };
    let stride = unsafe { b.FPDFBitmap_GetStride(bm) } as usize;
    let buf = unsafe { std::slice::from_raw_parts(b.FPDFBitmap_GetBuffer(bm) as *const u8, stride * h) };
    let mut out = Vec::with_capacity(w * h * 4);
    for row in buf.chunks(stride.max(1)).take(h) {
        for p in row.chunks_exact(bpp).take(w) {
            out.extend_from_slice(&match format {
                1 => [p[0], p[0], p[0], 255],
                2 | 3 => [p[2], p[1], p[0], 255],
                _ => [p[2], p[1], p[0], p[3]],
            });
        }
    }
    unsafe { b.FPDFBitmap_Destroy(bm) };
    (w, h, out)
}

fn text(ctx: &mut Ctx, obj: FPDF_PAGEOBJECT, m: M, local: R, words: &mut Vec<Word>) -> Result<()> {
    let b = ctx.b;
    let list = ctx.chars.remove(&(obj as usize)).unwrap_or_default();
    let removed = list.iter().filter(|c| c.removed).count();
    // Objet sans caractère connu mais touché : retiré entièrement (on ne sait pas ce qu'il dit).
    if !list.is_empty() && removed == 0 {
        return Ok(());
    }
    let op = op_of(b, obj)?;
    if unsafe { b.FPDFTextObj_GetTextRenderMode(obj) } != INVISIBLE {
        let mut erase: Vec<R> = ctx.zones.to_vec();
        erase.extend(list.iter().filter(|c| c.removed).map(|c| c.rect.grow(0.3)));
        // Dans un groupe agrandi ou réduit, la finesse reste celle de la page.
        let [a, bb, c, d, ..] = m.0;
        let scale = SCALE * (a * d - bb * c).abs().sqrt().clamp(0.01, 100.0);
        let bm = unsafe { b.FPDFTextObj_GetRenderedBitmap(ctx.doc, ctx.page, obj, scale) };
        if !bm.is_null() {
            let (w, h, mut px) = pixels(b, bm);
            let mut left = false;
            for (i, p) in px.as_chunks_mut::<4>().0.iter_mut().enumerate().filter(|(_, p)| p[3] != 0) {
                let (x, y) = m.apply(local.l + ((i % w) as f32 + 0.5) / scale, local.t - ((i / w) as f32 + 0.5) / scale);
                if erase.iter().any(|z| z.has(x, y)) {
                    *p = [0; 4];
                } else {
                    left = true;
                }
            }
            if left {
                let (image, mask) = picture(w, h, &px);
                let (pw, ph) = (w as f32 / scale, h as f32 / scale);
                ctx.work.swaps.push(Swap { op, image, mask, place: M([pw, 0.0, 0.0, ph, local.l, local.t - ph]) });
            }
        }
    }
    // Mots gardés : suites de caractères non retirés, coupées aux espaces et aux caractères retirés.
    let ocr = unsafe { crate::ocr::is_ours(b, obj) };
    let mut word: Vec<Ch> = Vec::new();
    ctx.work.report.chars += removed.max(1);
    for c in list {
        if !(c.removed || c.c.is_whitespace() || c.c.is_control()) {
            word.push(c);
        } else if !word.is_empty() {
            words.push(Word { chars: std::mem::take(&mut word), ocr, space: true });
        }
    }
    if !word.is_empty() {
        words.push(Word { chars: word, ocr, space: false });
    }
    ctx.work.texts.push(op);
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

fn image(ctx: &mut Ctx, obj: FPDF_PAGEOBJECT, m: M, local: R) -> Result<()> {
    let b = ctx.b;
    let op = op_of(b, obj)?;
    let bm = unsafe { b.FPDFImageObj_GetRenderedBitmap(ctx.doc, ctx.page, obj) };
    if bm.is_null() {
        // Image illisible mais touchée : retirée.
        ctx.work.removed.push(op);
        ctx.work.report.images += 1;
        return Ok(());
    }
    let (w, h, mut px) = pixels(b, bm);
    let (pw, ph) = ((local.r - local.l) / w.max(1) as f32, (local.t - local.b) / h.max(1) as f32);
    let mut painted = false;
    for (i, p) in px.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let (x, y) = m.apply(local.l + ((i % w) as f32 + 0.5) * pw, local.t - ((i / w) as f32 + 0.5) * ph);
        if ctx.zones.iter().any(|z| z.has(x, y)) {
            *p = [0, 0, 0, 255];
            painted = true;
        }
    }
    if painted {
        let (image, mask) = picture(w, h, &px);
        ctx.work.swaps.push(Swap { op, image, mask, place: M([local.r - local.l, 0.0, 0.0, local.t - local.b, local.l, local.b]) });
        ctx.work.report.images += 1;
    }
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
    let mut users: Vec<(Res, Used)> = Vec::new();
    let names_in = |content: &[u8]| -> Option<Used> {
        let ops = lopdf::content::Content::decode(content).ok()?;
        let mut set = HashSet::new();
        for op in ops.operations {
            let cat = category(&op.operator);
            for o in op.operands {
                collect_names(&o, cat, &mut set);
            }
        }
        Some(set)
    };
    let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
    own_resources(&mut doc, &pages);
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
    let mut shared: HashMap<ObjectId, Used> = HashMap::new();
    let mut direct: Vec<(ObjectId, Used)> = Vec::new();
    for (res, set) in users {
        match res {
            Res::Indirect(r) => shared.entry(r).or_default().extend(set),
            Res::Direct(owner) => direct.push((owner, set)),
        }
    }
    let sort = |doc: &Document, mut res: Dictionary, used: &Used| {
        // Catégorie rangée à part (référence) : copiée, pour être triée aussi.
        for cat in CATEGORIES {
            if let Ok(Object::Reference(r)) = res.get(cat)
                && let Ok(d) = doc.get_dictionary(*r)
            {
                let d = d.clone();
                res.set(cat, Object::Dictionary(d));
            }
        }
        prune_resources(&mut res, used);
        Object::Dictionary(res)
    };
    for (owner, used) in direct {
        let Some(res) = (match doc.objects.get(&owner) {
            Some(Object::Dictionary(d)) => d.get(b"Resources").ok(),
            Some(Object::Stream(s)) => s.dict.get(b"Resources").ok(),
            _ => None,
        })
        .and_then(|r| r.as_dict().ok())
        .cloned() else {
            continue;
        };
        let res = sort(&doc, res, &used);
        match doc.objects.get_mut(&owner) {
            Some(Object::Dictionary(d)) => d.set("Resources", res),
            Some(Object::Stream(s)) => s.dict.set("Resources", res),
            _ => {}
        }
    }
    for (id, used) in shared {
        if let Some(d) = doc.get_dictionary(id).ok().cloned() {
            let res = sort(&doc, d, &used);
            doc.objects.insert(id, res);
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

/// Donne à chaque page les ressources qu'elle hérite, et les retire de l'arbre des pages : sinon
/// l'arbre garderait dans le fichier un contenu que plus aucune page n'emploie.
fn own_resources(doc: &mut Document, pages: &[ObjectId]) {
    let mut nodes: HashSet<ObjectId> = HashSet::new();
    for id in pages {
        let mut found = doc.get_dictionary(*id).ok().and_then(|d| d.get(b"Resources").ok()).cloned();
        let inherited = found.is_none();
        let mut cur = *id;
        for _ in 0..64 {
            let Some(up) = doc.get_dictionary(cur).ok().and_then(|d| d.get(b"Parent").ok()).and_then(|p| p.as_reference().ok()) else { break };
            nodes.insert(up);
            found = found.or_else(|| doc.get_dictionary(up).ok().and_then(|d| d.get(b"Resources").ok()).cloned());
            cur = up;
        }
        if inherited
            && let Some(r) = found
            && let Ok(d) = doc.get_dictionary_mut(*id)
        {
            d.set("Resources", r);
        }
    }
    for n in nodes.iter().filter(|n| !pages.contains(n)) {
        if let Ok(d) = doc.get_dictionary_mut(*n) {
            d.remove(b"Resources");
        }
    }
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

/// Noms qu'un contenu emploie, avec la catégorie de ressources où chacun est cherché (vide : inconnue,
/// donc toutes). Une image inutile ne reste pas parce qu'un réglage graphique porte le même nom.
type Used = HashSet<(&'static [u8], Vec<u8>)>;

fn category(operator: &str) -> &'static [u8] {
    match operator {
        "Do" => b"XObject",
        "Tf" => b"Font",
        "gs" => b"ExtGState",
        "scn" | "SCN" => b"Pattern",
        "sh" => b"Shading",
        "BMC" | "BDC" | "MP" | "DP" => b"Properties",
        "cs" | "CS" => b"ColorSpace",
        _ => b"",
    }
}

fn collect_names(o: &Object, cat: &'static [u8], set: &mut Used) {
    match o {
        Object::Name(n) => {
            set.insert((cat, n.clone()));
        }
        Object::Array(a) => a.iter().for_each(|x| collect_names(x, cat, set)),
        Object::Dictionary(d) => d.iter().for_each(|(_, x)| collect_names(x, cat, set)),
        _ => {}
    }
}

const CATEGORIES: [&[u8]; 6] = [b"XObject", b"Font", b"ExtGState", b"Pattern", b"Shading", b"Properties"];

/// Retire des catégories de ressources nommées les entrées que le contenu n'emploie pas.
fn prune_resources(res: &mut Dictionary, used: &Used) {
    for cat in CATEGORIES {
        if let Ok(Object::Dictionary(d)) = res.get_mut(cat) {
            let gone: Vec<Vec<u8>> = d.iter().map(|(k, _)| k.clone()).filter(|k| !used.contains(&(cat, k.clone())) && !used.contains(&(b"", k.clone()))).collect();
            for k in gone {
                d.remove(&k);
            }
        }
    }
}
