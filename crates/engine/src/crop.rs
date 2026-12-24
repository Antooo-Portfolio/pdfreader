//! Phase 2, « Rogner les pages » : choisir la partie visible de chaque page (/CropBox). Le contenu
//! hors du cadre est masqué, pas supprimé : la page entière peut toujours être rétablie.
//!
//! Les marges sont données telles qu'on les voit (gauche, haut, droite, bas, en points), par rapport
//! à la partie visible actuelle, quelle que soit la rotation de la page.

use anyhow::{Result, bail};
use pdfium_render::prelude::*;

use crate::pages::{PageMap, checked};
use crate::{Frame, raw_bindings, render_page};

/// Plus petit côté accepté pour la partie visible (points).
const MIN_SIDE: f32 = 10.0;
/// Écart de couleur (sur 255) à partir duquel un point n'est plus du fond.
const INK: i32 = 40;

fn set_box(page: &PdfPage, l: f32, b: f32, r: f32, t: f32) {
    // PDFium recalcule aussitôt les dimensions de la page.
    unsafe { raw_bindings().FPDFPage_SetCropBox(page.raw_handle(), l, b, r, t) };
}

/// Réduit la partie visible des pages de `margins`, ou (None) rétablit les pages entières. Toutes les
/// pages sont vérifiées avant d'en toucher une ; « not_cropped » si aucune n'était rognée.
pub fn crop(doc: &PdfDocument, pages: &[i32], margins: Option<[f32; 4]>) -> Result<PageMap> {
    let pages = checked(doc, pages)?;
    if let Some(m) = margins {
        if m.iter().any(|v| !v.is_finite() || *v < 0.0) {
            bail!("marges refusées");
        }
        for p in &pages {
            let f = Frame::of(&doc.pages().get(*p)?);
            if f.width() - m[0] - m[2] < MIN_SIDE || f.height() - m[1] - m[3] < MIN_SIDE {
                bail!("crop_small {}", p + 1);
            }
        }
    }
    let mut changed = margins.is_some();
    for p in &pages {
        let page = doc.pages().get(*p)?;
        match margins {
            Some([ml, mt, mr, mb]) => {
                let f = Frame::of(&page);
                let (l, b, r, t) = f.rect_to_content(ml, mb, f.width() - mr, f.height() - mt);
                set_box(&page, l, b, r, t);
            }
            None => {
                // PDFium limite le cadre à la page (/MediaBox, parfois héritée) : un cadre immense
                // donne la page entière, dont on écrit ensuite les vraies dimensions.
                const ALL: f32 = 1e6;
                let old = Frame::of(&page);
                set_box(&page, -ALL, -ALL, ALL, ALL);
                let f = Frame::of(&page);
                let (l, b, r, t) = f.rect_to_content(0.0, 0.0, f.width(), f.height());
                set_box(&page, l, b, r, t);
                changed |= f.width() - old.width() > 0.5 || f.height() - old.height() > 0.5;
            }
        }
    }
    if !changed {
        bail!("not_cropped");
    }
    Ok((0..doc.pages().len()).map(Some).collect())
}

/// Bords vides autour du contenu d'une page (gauche, haut, droite, bas, en points) ; None : page vide.
pub fn edges(doc: &PdfDocument, index: i32) -> Result<Option<[f32; 4]>> {
    let page = doc.pages().get(index)?;
    let f = Frame::of(&page);
    let (w, h) = (f.width(), f.height());
    let scale = (1200.0 / w.max(h)).min(1.0);
    let tile = render_page(&page, scale)?;
    // Une page de largeur non entière laisse la dernière colonne (ou ligne) de l'image non peinte.
    let size = ((w * scale + 0.01).floor() as usize, (h * scale + 0.01).floor() as usize);
    Ok(ink_box(&tile.rgba, tile.width as usize, size).map(|[x0, y0, x1, y1]| {
        let pt = |v: usize| v as f32 / scale;
        [pt(x0).min(w), pt(y0).min(h), (w - pt(x1)).max(0.0), (h - pt(y1)).max(0.0)]
    }))
}

/// Rectangle (x0, y0, x1, y1 exclus) qui contient tout ce qui se détache du fond. Le fond est la
/// couleur la plus fréquente du bord ; `row` : largeur d'une ligne de l'image ; un point isolé (poussière d'un scan) ne compte pas.
fn ink_box(rgba: &[u8], row: usize, (w, h): (usize, usize)) -> Option<[usize; 4]> {
    if w < 3 || h < 3 || row < w || rgba.len() < row * h * 4 {
        return None;
    }
    let at = |x: usize, y: usize| &rgba[(y * row + x) * 4..(y * row + x) * 4 + 3];
    let border = (0..w).flat_map(|x| [(x, 0), (x, h - 1)]).chain((0..h).flat_map(|y| [(0, y), (w - 1, y)]));
    // Couleurs regroupées par tranches de 32 : somme des composantes et nombre de points.
    let mut bins = vec![[0u32; 4]; 512];
    for (x, y) in border {
        let c = at(x, y);
        let bin = &mut bins[(c[0] as usize >> 5) << 6 | (c[1] as usize >> 5) << 3 | c[2] as usize >> 5];
        for k in 0..3 {
            bin[k] += c[k] as u32;
        }
        bin[3] += 1;
    }
    let top = bins.iter().max_by_key(|b| b[3])?;
    let back = [0, 1, 2].map(|k| (top[k] / top[3].max(1)) as i32);
    let ink: Vec<bool> = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).map(|(x, y)| at(x, y)).map(|c| (0..3).any(|k| (c[k] as i32 - back[k]).abs() > INK)).collect();
    let mut out: Option<[usize; 4]> = None;
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if !ink[i] || !((x > 0 && ink[i - 1]) || (x + 1 < w && ink[i + 1]) || (y > 0 && ink[i - w]) || (y + 1 < h && ink[i + w])) {
                continue;
            }
            out = Some(match out {
                None => [x, y, x + 1, y + 1],
                Some([a, b, c, d]) => [a.min(x), b.min(y), c.max(x + 1), d.max(y + 1)],
            });
        }
    }
    out
}
