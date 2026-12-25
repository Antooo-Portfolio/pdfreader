//! Phase 2, « Redresser et nettoyer un scan » : pages numérisées remises d'aplomb et rendues plus
//! nettes.
//!
//! - Redresser : la page est tournée autour de son centre, avec la couche de texte de l'OCR. L'image
//!   est redessinée droite : tournée par le lecteur, elle s'afficherait floue. Un quart de tour ou une
//!   page à l'envers se corrige par la rotation de la page, sans toucher à l'image.
//! - Blanchir le fond, effacer les poussières et les bords noirs.
//!
//! L'image garde sa résolution (JPEG, ou noir et blanc sans perte si elle l'était).
//!
//! Seules les pages numérisées changent : une image, ou plusieurs, couvrent la page, sans texte
//! visible. Chaque page est étudiée seule ([`study`]), puis tout est écrit d'un coup ([`apply`]).

use anyhow::{Context, Result, bail};
use fax::{BitWriter, Bits, Color, VecWriter, encoder::Encoder};
use lopdf::{Dictionary, Document, Object, Stream};
use pdfium_render::prelude::*;
use serde::{Deserialize, Serialize};

use crate::Frame;
use crate::content::{self, Matrix, bbox, invert, mul};
use crate::pageimages::{clipped, object_matrix, xobject};
use crate::paper::{self, Paper, Pixels, Skew};
use crate::surgery::{self, Surgeon};

const TEXT: i32 = 1;
const PATH: i32 = 2;
const IMAGE: i32 = 3;
const FORM: i32 = 5;
const INVISIBLE: i32 = 3;

/// Résolution à laquelle l'inclinaison est mesurée.
const LOOK_DPI: f32 = 150.0;
/// Images plus grandes : laissées telles quelles (mémoire). A3 à 600 ppp en fait 70 millions.
const MAX_PIXELS: f32 = 75.0e6;
/// Une page penchée de moins que cela est droite.
const STRAIGHT: f32 = 0.08;

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanOptions {
    /// Redresse les pages un peu penchées.
    pub straighten: bool,
    /// Tourne les pages couchées ou à l'envers (demande une langue d'OCR dans Windows).
    pub upright: bool,
    /// Blanchit le papier (jauni, gris, ombré) et renforce l'encre.
    pub whiten: bool,
    /// Efface les poussières et les bords noirs.
    pub clean: bool,
}

/// Ce qui change dans une page.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ScanReport {
    /// La page est-elle numérisée ? Sinon, elle est laissée telle quelle.
    pub scanned: bool,
    /// Degrés dont la page penchait (positif : sens des aiguilles d'une montre).
    pub angle: f32,
    /// Quarts de tour appliqués (sens des aiguilles d'une montre).
    pub quarters: i32,
    pub whitened: bool,
    pub specks: usize,
    pub edges: usize,
}

impl ScanReport {
    pub fn changed(&self) -> bool {
        self.angle != 0.0 || self.quarters != 0 || self.whitened || self.specks + self.edges > 0
    }
}

/// Image réécrite, à dessiner à la place de celles de la page.
struct Redrawn {
    image: Stream,
    place: Matrix,
}

/// Page étudiée, prête à être écrite.
pub struct ScanFix {
    pub page: i32,
    pub report: ScanReport,
    redrawn: Option<Redrawn>,
}

/* ---------------------------------------------------------------- page numérisée ? */

/// Dessins d'une page numérisée.
struct Sheet {
    /// Images de premier niveau, ou groupes qui n'en contiennent que (dans l'ordre du dessin).
    images: Vec<FPDF_PAGEOBJECT>,
    /// L'unique image, si la page n'a qu'elle et que ses pixels se lisent tels quels.
    single: Option<FPDF_PAGEOBJECT>,
    /// Résolution de l'image la plus fine.
    dpi: f32,
    /// Toutes en noir et blanc (1 bit par pixel) ?
    bilevel: bool,
    /// Les images débordent-elles de la page (page rognée) ?
    beyond: bool,
}

#[derive(Default)]
struct Found {
    images: Vec<(FPDF_PAGEOBJECT, Matrix)>,
    paths: usize,
    text: bool,
}

/// Contenu d'un objet (groupes ouverts).
fn sort(b: &dyn PdfiumLibraryBindings, o: FPDF_PAGEOBJECT, m: &Matrix, depth: usize, out: &mut Found) {
    match unsafe { b.FPDFPageObj_GetType(o) } {
        TEXT => out.text |= unsafe { b.FPDFTextObj_GetTextRenderMode(o) } != INVISIBLE && !blank(b, o),
        IMAGE => out.images.push((o, mul(&object_matrix(b, o), m))),
        FORM if depth < 8 => {
            let inner = mul(&object_matrix(b, o), m);
            for i in 0..unsafe { b.FPDFFormObj_CountObjects(o) }.max(0) {
                let child = unsafe { b.FPDFFormObj_GetObject(o, i as _) };
                if !child.is_null() {
                    sort(b, child, &inner, depth + 1, out);
                }
            }
        }
        // Dégradés, groupes trop imbriqués : ce n'est pas un scan ordinaire.
        PATH => out.paths += 1,
        _ => out.paths += 100,
    }
}

/// Texte sans aucune surface (espaces).
fn blank(b: &dyn PdfiumLibraryBindings, o: FPDF_PAGEOBJECT) -> bool {
    let (mut l, mut bt, mut r, mut t) = (0f32, 0f32, 0f32, 0f32);
    unsafe { b.FPDFPageObj_GetBounds(o, &mut l, &mut bt, &mut r, &mut t) };
    r - l < 0.1 || t - bt < 0.1
}

fn sheet(page: &PdfPage) -> Option<Sheet> {
    let b = raw_bindings();
    let h = page.raw_handle();
    let frame = Frame::of(page);
    let m = frame.matrix();
    let view = bbox(&m, &[0.0, 0.0, frame.width() as f64, frame.height() as f64]);
    let mut s = Sheet { images: Vec::new(), single: None, dpi: 0.0, bilevel: true, beyond: false };
    let (mut paths, mut area, mut count) = (0, 0.0, 0);
    let mut all = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for i in 0..unsafe { b.FPDFPage_CountObjects(h) } {
        let o = unsafe { b.FPDFPage_GetObject(h, i) };
        // Filigrane, en-tête ou fond posé par PDFReader : à part, il ne bouge pas.
        if o.is_null() || crate::stamps::is_ours(o) {
            continue;
        }
        let mut f = Found::default();
        sort(b, o, &content::IDENTITY, 0, &mut f);
        if f.text || (f.paths > 0 && !f.images.is_empty()) {
            return None;
        }
        paths += f.paths;
        for (image, m) in &f.images {
            let r = clipped(b, o, &content::IDENTITY, bbox(m, &[0.0, 0.0, 1.0, 1.0]));
            let part = [r[0].max(view[0]), r[1].max(view[1]), r[2].min(view[2]), r[3].min(view[3])];
            area += (part[2] - part[0]).max(0.0) * (part[3] - part[1]).max(0.0);
            all = [all[0].min(r[0]), all[1].min(r[1]), all[2].max(r[2]), all[3].max(r[3])];
            let mut info = FPDF_IMAGEOBJ_METADATA { width: 0, height: 0, horizontal_dpi: 0.0, vertical_dpi: 0.0, bits_per_pixel: 0, colorspace: 0, marked_content_id: 0 };
            unsafe { b.FPDFImageObj_GetImageMetadata(*image, h, &mut info) };
            s.bilevel &= info.bits_per_pixel == 1;
            let (across, down) = (m[0].hypot(m[1]).max(0.01), m[2].hypot(m[3]).max(0.01));
            s.dpi = s.dpi.max((info.width as f64 / across).max(info.height as f64 / down) as f32 * 72.0);
            count += 1;
            // Gris ou rouge-vert-bleu : PDFium donne les pixels tels quels. Il oublie la couleur d'un pochoir,
            // d'une palette ou d'une encre à part : la page est alors rendue.
            let direct = matches!(info.colorspace as u32, 1 | 2 | 4 | 5 | 7);
            s.single = (count == 1 && *image == o && direct).then_some(*image);
        }
        if !f.images.is_empty() {
            s.images.push(o);
        }
    }
    let whole = (view[2] - view[0]) * (view[3] - view[1]);
    if s.images.is_empty() || paths > 10 || area < whole * 0.5 {
        return None;
    }
    s.beyond = all[0] < view[0] - 2.0 || all[1] < view[1] - 2.0 || all[2] > view[2] + 2.0 || all[3] > view[3] + 2.0;
    Some(s)
}

/* ---------------------------------------------------------------- pixels */

/// Page rendue sans ses commentaires ni les objets `without`.
fn render(page: &PdfPage, scale: f32, without: impl Fn(FPDF_PAGEOBJECT) -> bool) -> Result<(usize, usize, Vec<u8>)> {
    let b = raw_bindings();
    let h = page.raw_handle();
    let hidden: Vec<FPDF_PAGEOBJECT> = (0..unsafe { b.FPDFPage_CountObjects(h) }).map(|i| unsafe { b.FPDFPage_GetObject(h, i) }).filter(|o| !o.is_null() && without(*o)).collect();
    let show = |on: bool| hidden.iter().for_each(|o| unsafe {
        b.FPDFPageObj_SetIsActive(*o, on as i32);
    });
    let (w, hh) = ((page.width().value * scale).round().max(1.0) as i32, (page.height().value * scale).round().max(1.0) as i32);
    show(false);
    let out = (|| {
        let mut bitmap = PdfBitmap::empty(w, hh, PdfBitmapFormat::BGRA).map_err(|e| anyhow::anyhow!("{e:?}"))?;
        let config = PdfRenderConfig::new().set_target_size(w, hh).set_clear_color(PdfColor::WHITE).render_form_data(false).render_annotations(false);
        page.render_into_bitmap_with_config(&mut bitmap, &config).map_err(|e| anyhow::anyhow!("{e:?}"))?;
        Ok((w as usize, hh as usize, bitmap.as_raw_bytes()))
    })();
    show(true);
    out
}

/// Pixels d'origine d'une image, ou None si PDFium ne les donne pas tels quels.
fn original(o: FPDF_PAGEOBJECT) -> Option<Pixels> {
    let b = raw_bindings();
    if unsafe { b.FPDFPageObj_HasTransparency(o) } != 0 {
        return None;
    }
    let bm = unsafe { b.FPDFImageObj_GetBitmap(o) };
    if bm.is_null() {
        return None;
    }
    // 1 : gris, 2 : BVR, 3 : BVR et un octet libre.
    let format = unsafe { b.FPDFBitmap_GetFormat(bm) };
    let out = (1..=3).contains(&format).then(|| {
        let (w, h, stride) = unsafe { (b.FPDFBitmap_GetWidth(bm) as usize, b.FPDFBitmap_GetHeight(bm) as usize, b.FPDFBitmap_GetStride(bm) as usize) };
        let buf = unsafe { std::slice::from_raw_parts(b.FPDFBitmap_GetBuffer(bm) as *const u8, stride * h) };
        let depth = if format == 1 { 1 } else { 3 };
        let mut data = Vec::with_capacity(w * h * depth);
        for row in buf.chunks(stride.max(1)).take(h) {
            match format {
                1 => data.extend_from_slice(&row[..w]),
                2 => row.as_chunks::<3>().0.iter().take(w).for_each(|p| data.extend_from_slice(&[p[2], p[1], p[0]])),
                _ => row.as_chunks::<4>().0.iter().take(w).for_each(|p| data.extend_from_slice(&[p[2], p[1], p[0]])),
            }
        }
        Pixels { w, h, depth, data }
    });
    unsafe { b.FPDFBitmap_Destroy(bm) };
    out.filter(|p| p.w > 0 && p.h > 0)
}

/// Page rendue, sans sa transparence.
fn opaque(w: usize, h: usize, rgba: &[u8]) -> Pixels {
    Pixels { w, h, depth: 3, data: rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect() }
}

/// Même image en gris, si elle n'a pas de couleur.
fn plainer(p: Pixels) -> Pixels {
    if p.depth == 3 && paper::colorless(&p) { Pixels { data: p.gray(), depth: 1, ..p } } else { p }
}

/// Image en noir et blanc, compressée sans perte (télécopie, groupe 4).
fn two_tone(p: &Pixels) -> Result<Stream> {
    let width = u16::try_from(p.w).context("image trop large")?;
    let mut e = Encoder::new(VecWriter::new());
    for row in p.data.chunks_exact(p.w) {
        e.encode_line(row.iter().map(|v| if *v < 128 { Color::Black } else { Color::White }), width).map_err(|_| anyhow::anyhow!("compression de l'image"))?;
    }
    let mut out = e.finish().map_err(|_| anyhow::anyhow!("compression de l'image"))?;
    let _ = out.write(Bits { data: 0, len: 0 });
    let mut s = xobject(p.w as u32, p.h as u32, "DeviceGray", out.finish());
    let mut parms = Dictionary::new();
    parms.set("K", Object::Integer(-1));
    parms.set("Columns", Object::Integer(p.w as i64));
    parms.set("Rows", Object::Integer(p.h as i64));
    s.dict.set("BitsPerComponent", Object::Integer(1));
    s.dict.set("Filter", Object::Name(b"CCITTFaxDecode".to_vec()));
    s.dict.set("DecodeParms", Object::Dictionary(parms));
    Ok(s.with_compression(false))
}

fn photo(p: &Pixels) -> Result<Stream> {
    let mut data = Vec::new();
    let kind = if p.depth == 1 { image::ExtendedColorType::L8 } else { image::ExtendedColorType::Rgb8 };
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut data, 85).encode(&p.data, p.w as u32, p.h as u32, kind).context("compression de l'image")?;
    let mut s = xobject(p.w as u32, p.h as u32, if p.depth == 1 { "DeviceGray" } else { "DeviceRGB" }, data);
    s.dict.set("Filter", Object::Name(b"DCTDecode".to_vec()));
    Ok(s.with_compression(false))
}

/* ---------------------------------------------------------------- étude */

/// La page est-elle numérisée ?
pub fn is_scan(page: &PdfPage) -> bool {
    sheet(page).is_some()
}

/// Quarts de tour (sens des aiguilles d'une montre) à donner à la page pour lire son texte : celui
/// des deux sens possibles où l'OCR de Windows lit nettement le plus de mots.
fn turns(rgba: &[u8], w: usize, h: usize, sideways: bool) -> i32 {
    let read = |q: i32| {
        let (tw, th) = if q % 2 == 1 { (h, w) } else { (w, h) };
        let mut out = vec![255u8; tw * th * 4];
        for (i, p) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x, y) = (i % tw, i / tw);
            // Pixel de la page d'origine qui vient là après `q` quarts de tour.
            let (sx, sy) = match q {
                1 => (y, h - 1 - x),
                2 => (w - 1 - x, h - 1 - y),
                3 => (w - 1 - y, x),
                _ => (x, y),
            };
            let s = (sy * w + sx) * 4;
            *p = [rgba[s + 2], rgba[s + 1], rgba[s], 255];
        }
        crate::ocr::legible(out, tw as u32, th as u32)
    };
    let (a, b) = if sideways { (1, 3) } else { (0, 2) };
    let (na, nb) = (read(a), read(b));
    let (q, most, least) = if na >= nb { (a, na, nb) } else { (b, nb, na) };
    // Trop peu de mots, ou réponse indécise : la page reste comme elle est.
    if most >= 150 && most * 2 >= least * 3 { q } else { 0 }
}

/// Étudie une page, sans rien changer au document.
pub fn study(page: &PdfPage, index: i32, opts: &ScanOptions) -> Result<ScanFix> {
    let mut fix = ScanFix { page: index, report: ScanReport::default(), redrawn: None };
    let Some(sheet) = sheet(page) else { return Ok(fix) };
    fix.report.scanned = true;
    let (pw, ph) = (page.width().value.max(1.0), page.height().value.max(1.0));
    let dpi = LOOK_DPI.min((8.0e6 / (pw * ph)).sqrt() * 72.0);
    let foreign = |o: FPDF_PAGEOBJECT| !sheet.images.contains(&o);
    let (w, h, rgba) = render(page, dpi / 72.0, foreign)?;
    if opts.straighten || opts.upright {
        let gray = opaque(w, h, &rgba).gray();
        if let Some(Skew { angle, sideways }) = paper::skew(&gray, w, h, dpi) {
            if opts.straighten && angle.abs() >= STRAIGHT {
                fix.report.angle = angle;
            }
            if opts.upright {
                fix.report.quarters = turns(&rgba, w, h, sideways);
            }
        }
    }
    if opts.whiten || opts.clean || fix.report.angle != 0.0 {
        redraw(page, &sheet, opts, &mut fix)?;
    }
    Ok(fix)
}

/// Réécrit l'image de la page, si elle y gagne.
fn redraw(page: &PdfPage, sheet: &Sheet, opts: &ScanOptions, fix: &mut ScanFix) -> Result<()> {
    let b = raw_bindings();
    let frame = Frame::of(page);
    let dpi = sheet.dpi.clamp(72.0, 1200.0);
    let (iw, ih) = (page.width().value / 72.0 * dpi, page.height().value / 72.0 * dpi);
    if iw * ih > MAX_PIXELS {
        return Ok(());
    }
    // Une seule image : ses propres pixels. Plusieurs (bandes, calques d'un scanner « compact ») :
    // réunies en une seule, à la résolution de la plus fine.
    let (mut pixels, place) = match sheet.single.and_then(|o| Some((original(o)?, object_matrix(b, o)))) {
        Some((p, m)) if p.w * p.h <= MAX_PIXELS as usize => (p, m),
        Some(_) => return Ok(()),
        None if sheet.beyond => return Ok(()),
        None => {
            let (w, h, rgba) = render(page, dpi / 72.0, |o| !sheet.images.contains(&o))?;
            (opaque(w, h, &rgba), mul(&[frame.width() as f64, 0.0, 0.0, frame.height() as f64, 0.0, 0.0], &frame.matrix()))
        }
    };
    // Deux couleurs, mais pas toujours noir et blanc : l'encre d'un pochoir peut être bleue.
    let bilevel = sheet.bilevel && paper::colorless(&pixels);
    if bilevel && pixels.depth == 3 {
        pixels = Pixels { data: pixels.gray(), depth: 1, ..pixels };
    }
    let paper = if bilevel { None } else { Paper::read(&pixels, dpi) };
    if let Some(p) = &paper
        && opts.whiten
    {
        fix.report.whitened = paper::whiten(&mut pixels, p);
    }
    // Sans papier reconnaissable (photo), rien n'est effacé.
    if opts.clean && (bilevel || paper.is_some()) {
        let c = paper::clean(&mut pixels, paper.as_ref(), fix.report.whitened, dpi);
        (fix.report.specks, fix.report.edges) = (c.specks, c.edges);
    }
    if fix.report.whitened || fix.report.specks + fix.report.edges > 0 || fix.report.angle != 0.0 {
        if !bilevel {
            pixels = plainer(pixels);
        }
        let mut place = place;
        if fix.report.angle != 0.0 {
            let turn = turning(&frame, fix.report.angle);
            // En noir et blanc, une image peu fine est doublée : ses lettres restent lisses.
            let double = if bilevel && dpi < 250.0 && pixels.w.max(pixels.h) < 16_000 { 2 } else { 1 };
            let size = (pixels.w * double, pixels.h * double);
            // Pixels (haut en premier) → carré unité → page.
            let grid = |w: usize, h: usize| mul(&[1.0 / w as f64, 0.0, 0.0, -1.0 / h as f64, 0.0, 1.0], &place);
            let (Some(back), Some(from)) = (invert(&turn), invert(&grid(pixels.w, pixels.h))) else { bail!("image aplatie") };
            let m = mul(&mul(&grid(size.0, size.1), &back), &from);
            let gray = |c: [f32; 3]| if pixels.depth == 1 { [(c[0] * 77.0 + c[1] * 150.0 + c[2] * 29.0) / 256.0; 3] } else { c };
            let bare = paper.as_ref().filter(|_| !opts.whiten);
            pixels = paper::resample(&pixels, size, &m, |x, y| {
                let sheet = bare.map_or([255.0; 3], |p| gray(p.at(x, y).0));
                // Une bande noire laissée en place continue jusqu'au bord : elle pourra être effacée plus tard.
                let edge = pixels.at(x, y);
                if edge[1] < sheet[1] * 0.4 { edge } else { sheet }
            });
            // La page entière sera tournée, texte compris : l'image, déjà droite, l'est à rebours.
            place = mul(&place, &back);
        }
        let image = if bilevel { two_tone(&pixels)? } else { photo(&pixels)? };
        fix.redrawn = Some(Redrawn { image, place });
    }
    Ok(())
}

/// Rotation du contenu autour du centre de la page affichée, qui redresse une page penchée de `angle`.
fn turning(frame: &Frame, angle: f32) -> Matrix {
    let (cx, cy) = content::point(&frame.matrix(), frame.width() as f64 / 2.0, frame.height() as f64 / 2.0);
    let (s, c) = (angle as f64).to_radians().sin_cos();
    [c, s, -s, c, cx - c * cx + s * cy, cy - s * cx - c * cy]
}

/* ---------------------------------------------------------------- écriture */

/// Écrit les pages étudiées dans un PDF en clair.
pub fn apply(pdfium: &Pdfium, plain: &[u8], fixes: Vec<ScanFix>) -> Result<Vec<u8>> {
    let b = raw_bindings();
    let mut fixes: Vec<ScanFix> = fixes.into_iter().filter(|f| f.report.changed()).collect();
    let redrawn: Vec<i32> = fixes.iter().filter(|f| f.redrawn.is_some()).map(|f| f.page).collect();
    let mut bytes = std::borrow::Cow::Borrowed(plain);
    if !redrawn.is_empty() {
        let mut s = Surgeon::open(plain, &redrawn)?;
        let doc = pdfium.load_pdf_from_byte_vec(s.tagged()?, None).map_err(|e| anyhow::anyhow!("{e:?}"))?;
        for f in &mut fixes {
            let Some(new) = f.redrawn.take() else { continue };
            let page = doc.pages().get(f.page)?;
            let Some(sheet) = sheet(&page) else { bail!("page numérisée introuvable") };
            let ops: Vec<usize> = sheet.images.iter().map(|o| surgery::op_of(b, *o).context("image introuvable dans le contenu de la page")).collect::<Result<_>>()?;
            // La première image cède sa place à la nouvelle, les autres s'en vont.
            for k in &ops[1..] {
                s.remove(*k)?;
            }
            s.draw_instead(ops[0], new.image, None, &new.place)?;
        }
        drop(doc);
        // L'ancienne image, que plus rien ne dessine, ne reste pas dans le fichier.
        bytes = crate::redact::purge(&s.finish()?)?.into();
    }
    let turned: Vec<&ScanFix> = fixes.iter().filter(|f| f.report.angle != 0.0 || f.report.quarters != 0).collect();
    if turned.is_empty() {
        return Ok(bytes.into_owned());
    }
    let frames: Vec<Frame> = {
        let doc = pdfium.load_pdf_from_byte_vec(bytes.to_vec(), None).map_err(|e| anyhow::anyhow!("{e:?}"))?;
        turned.iter().map(|f| Ok(Frame::of(&doc.pages().get(f.page)?))).collect::<Result<_>>()?
    };
    let mut doc = Document::load_mem(&bytes).context("lecture du document")?;
    if doc.is_encrypted() {
        bail!("encrypted");
    }
    let ids: Vec<_> = doc.get_pages().into_values().collect();
    for (f, frame) in turned.iter().zip(frames) {
        let id = *usize::try_from(f.page).ok().and_then(|p| ids.get(p)).context("bad_page")?;
        if f.report.angle != 0.0 {
            let m = turning(&frame, f.report.angle);
            surgery::turn(&mut doc, id, &m, crate::stamps::MARK)?;
            follow(&mut doc, id, &m);
        }
        if f.report.quarters != 0 {
            let now = frame.rot as i64 * 90;
            doc.get_dictionary_mut(id)?.set("Rotate", Object::Integer((now + f.report.quarters as i64 * 90).rem_euclid(360)));
        }
    }
    let mut out = Vec::new();
    doc.save_to(&mut out).context("écriture du document")?;
    Ok(out)
}

/// Commentaires, liens et champs de la page : déplacés avec ce qu'ils désignent (un rectangle ne
/// penche pas : c'est son centre qui suit).
fn follow(doc: &mut Document, page: lopdf::ObjectId, m: &Matrix) {
    let list = doc.get_dictionary(page).ok().and_then(|d| d.get(b"Annots").ok()).and_then(|o| doc.dereference(o).ok()).and_then(|(_, o)| o.as_array().ok().cloned()).unwrap_or_default();
    let numbers = |o: &Object| -> Vec<f64> { o.as_array().map(|a| a.iter().filter_map(|v| v.as_float().ok()).map(f64::from).collect()).unwrap_or_default() };
    for id in list.iter().filter_map(|o| o.as_reference().ok()) {
        let Ok(d) = doc.get_dictionary_mut(id) else { continue };
        let r = d.get(b"Rect").map(numbers).unwrap_or_default();
        let [x0, y0, x1, y1] = r[..] else { continue };
        let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
        let (nx, ny) = content::point(m, cx, cy);
        let by = [nx - cx, ny - cy];
        let shift = |o: &Object| Object::Array(numbers(o).iter().enumerate().map(|(i, v)| Object::Real((v + by[i % 2]) as f32)).collect());
        for key in [&b"Rect"[..], b"QuadPoints", b"Vertices", b"L", b"CL"] {
            if let Ok(o) = d.get(key)
                && o.as_array().is_ok()
            {
                let new = shift(o);
                d.set(key, new);
            }
        }
        if let Ok(Object::Array(strokes)) = d.get(b"InkList") {
            let new = strokes.iter().map(shift).collect();
            d.set("InkList", Object::Array(new));
        }
    }
}
