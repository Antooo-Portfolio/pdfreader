//! Phase 2, « Exporter en image » : une page rendue en PNG (sans perte) ou JPEG (qualité réglable)
//! à la résolution choisie, avec ou sans les commentaires et les champs remplis.

use std::io::Write;
use std::path::Path;

use anyhow::{Result, bail};
use image::ImageEncoder;
use pdfium_render::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImageKind {
    Png,
    Jpeg,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageOptions {
    pub format: ImageKind,
    /// Points par pouce (72 = taille réelle à l'écran).
    pub dpi: f32,
    /// Qualité JPEG, de 1 à 100 (ignorée en PNG).
    pub quality: u8,
    /// Commentaires et champs de formulaire remplis inclus dans l'image.
    pub annotations: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageResult {
    pub width: u32,
    pub height: u32,
    /// Résolution réellement utilisée (réduite si l'image aurait été démesurée).
    pub dpi: f32,
    pub bytes: u64,
}

/// Plafond de l'image : 100 millions de pixels (400 Mo en mémoire), 30 000 pixels de côté.
const MAX_PIXELS: f64 = 100e6;
const MAX_SIDE: f64 = 30_000.0;

/// Résolution utilisable pour une page de `w` × `h` points, au plus `dpi`.
pub fn capped_dpi(w: f32, h: f32, dpi: f32) -> f32 {
    let dpi = dpi.clamp(18.0, 2400.0) as f64;
    let (w, h) = (w.max(1.0) as f64, h.max(1.0) as f64);
    let px = |d: f64| (w * d / 72.0, h * d / 72.0);
    let (pw, ph) = px(dpi);
    let mut k: f64 = 1.0;
    if pw * ph > MAX_PIXELS {
        k = k.min((MAX_PIXELS / (pw * ph)).sqrt());
    }
    if pw.max(ph) > MAX_SIDE {
        k = k.min(MAX_SIDE / pw.max(ph));
    }
    (dpi * k) as f32
}

/// Rend la page et l'encode ; renvoie l'image encodée, ses dimensions et la résolution utilisée.
pub fn page_image(page: &PdfPage, opts: &ImageOptions) -> Result<(Vec<u8>, u32, u32, f32)> {
    let dpi = capped_dpi(page.width().value, page.height().value, opts.dpi);
    let scale = dpi / 72.0;
    let w = (page.width().value * scale).round().max(1.0) as i32;
    let h = (page.height().value * scale).round().max(1.0) as i32;
    let mut bitmap = PdfBitmap::empty(w, h, PdfBitmapFormat::BGRA).map_err(|e| anyhow::anyhow!("{e:?}"))?;
    let config = PdfRenderConfig::new()
        .set_target_size(w, h)
        .set_clear_color(PdfColor::WHITE)
        .render_form_data(opts.annotations)
        .render_annotations(opts.annotations);
    page.render_into_bitmap_with_config(&mut bitmap, &config).map_err(|e| anyhow::anyhow!("{e:?}"))?;
    let rgba = bitmap.as_raw_bytes();
    if rgba.len() != (w * h * 4) as usize {
        bail!("rendu inattendu");
    }
    let mut out = Vec::new();
    match opts.format {
        ImageKind::Png => {
            image::codecs::png::PngEncoder::new(&mut out).write_image(&rgba, w as u32, h as u32, image::ExtendedColorType::Rgba8)?;
        }
        ImageKind::Jpeg => {
            // Fond blanc déjà peint : on retire la couche alpha.
            let rgb: Vec<u8> = rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
            let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, opts.quality.clamp(1, 100));
            enc.set_pixel_density(image::codecs::jpeg::PixelDensity::dpi(dpi.round() as u16));
            enc.encode(&rgb, w as u32, h as u32, image::ExtendedColorType::Rgb8)?;
        }
    }
    Ok((out, w as u32, h as u32, dpi))
}

/// Exporte une page dans `target` (écriture atomique).
pub fn export_page(page: &PdfPage, opts: &ImageOptions, target: &Path) -> Result<ImageResult> {
    let (bytes, width, height, dpi) = page_image(page, opts)?;
    crate::atomic_write(target, |f| {
        f.write_all(&bytes)?;
        Ok(())
    })?;
    Ok(ImageResult { width, height, dpi, bytes: bytes.len() as u64 })
}



/// Texte d'une page, sans ce que cache un rognage. Lu lettre à lettre : la lecture d'un bloc de
/// pdfium-render se limite à la page non pivotée et perdait du texte sur les pages tournées.
fn shown_text(page: &PdfPage) -> Result<String> {
    let frame = crate::Frame::of(page);
    let text = page.text().map_err(|e| anyhow::anyhow!("{e:?}"))?;
    let (mut out, mut line) = (String::new(), String::new());
    let mut cut = false;
    for ch in text.chars().iter() {
        let Some(c) = ch.unicode_char() else { continue };
        if c == '\n' {
            // Une ligne entièrement masquée ne laisse pas de ligne vide.
            if !cut || !line.trim().is_empty() {
                out.push_str(line.trim_end_matches('\r'));
                out.push('\n');
            }
            line.clear();
            cut = false;
        } else if c.is_whitespace() || ch.loose_bounds().map_or(true, |r| frame.shows(r.left().value, r.bottom().value, r.right().value, r.top().value)) {
            // PDFium note ainsi le trait d'union d'un mot coupé en fin de ligne.
            line.push(if c == '\u{2}' { '-' } else { c });
        } else {
            cut = true;
        }
    }
    if !cut || !line.trim().is_empty() {
        out.push_str(&line);
    }
    Ok(out)
}

/// Phase 2, « Exporter en texte » : le texte des pages choisies (toutes si `pages` est vide),
/// lignes terminées par CR LF, une ligne vide entre deux pages.
pub fn text(doc: &PdfDocument, pages: &[i32]) -> Result<String> {
    let total = doc.pages().len();
    let list: Vec<i32> = if pages.is_empty() { (0..total).collect() } else { pages.iter().copied().filter(|&p| p >= 0 && p < total).collect() };
    let mut out = String::new();
    for (k, p) in list.iter().enumerate() {
        let page = doc.pages().get(*p).map_err(|e| anyhow::anyhow!("{e:?}"))?;
        let t = shown_text(&page)?;
        if k > 0 {
            out.push_str("\r\n\r\n");
        }
        // Fins de ligne ramenées à CR LF ; caractères de contrôle (sauf tabulation) retirés.
        let mut prev_cr = false;
        for c in t.chars() {
            match c {
                '\r' => out.push_str("\r\n"),
                '\n' if prev_cr => {}
                '\n' => out.push_str("\r\n"),
                '\t' => out.push(c),
                c if c.is_control() => {}
                c => out.push(c),
            }
            prev_cr = c == '\r';
        }
        while out.ends_with("\r\n") {
            out.truncate(out.len() - 2);
        }
    }
    out.push_str("\r\n");
    Ok(out)
}
