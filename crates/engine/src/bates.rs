//! Phase 2, « Numérotation Bates » : un numéro continu sur chaque page d'un dossier (préfixe, nombre
//! à largeur fixe, suffixe), pour citer une page sans ambiguïté. Le texte est écrit dans la page,
//! droit même sur une page tournée. Il porte sa propre marque : les en-têtes et pieds de page de
//! [`crate::stamps`] ne sont pas touchés, et numéroter de nouveau remplace les anciens numéros.

use anyhow::{Result, bail};
use pdfium_render::prelude::*;
use serde::{Deserialize, Serialize};

use crate::Frame;
use crate::pagetext::{Family, FontCache, TextStyle};
use crate::stamps;

const MARK: &str = "PDFReaderBates";
/// Plus grand numéro accepté : exact aussi du côté de l'interface.
const LAST: u64 = 999_999_999_999_999;
const AFFIX: usize = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Corner {
    TopLeft,
    TopCenter,
    TopRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Bates {
    pub prefix: String,
    pub suffix: String,
    /// Chiffres du nombre, complété par des zéros (jamais coupé s'il en a davantage).
    pub digits: u8,
    /// Numéro de la première page.
    pub start: u64,
    pub corner: Corner,
    pub size: f32,
    pub color: [u8; 3],
    /// Distance au bord de la page (points).
    pub margin: f32,
    /// Pages numérotées (index à partir de 0) ; vide : toutes.
    #[serde(default)]
    pub pages: Vec<i32>,
}

impl Bates {
    /// Numéro complet, tel qu'il est écrit.
    pub fn label(&self, n: u64) -> String {
        format!("{}{n:0width$}{}", self.prefix, self.suffix, width = self.digits.clamp(1, 15) as usize)
    }
}

/// Réglage déjà appliqué au document.
pub fn current(doc: &PdfDocument) -> Option<Bates> {
    stamps::noted(doc, MARK)
}

/// Retire les numéros ; renvoie leur nombre.
pub fn remove(doc: &PdfDocument) -> Result<usize> {
    stamps::remove_marked(doc, MARK)
}

/// Numérote les pages (en remplaçant les numéros précédents) ; renvoie leur nombre. En cas
/// d'erreur, le document peut rester à moitié modifié.
pub fn apply(doc: &PdfDocument, fonts: &mut FontCache, config: &Bates) -> Result<usize> {
    let total = doc.pages().len();
    let wanted: Vec<i32> = (0..total).filter(|p| config.pages.is_empty() || config.pages.contains(p)).collect();
    if wanted.is_empty() {
        bail!("nothing_to_apply");
    }
    let bad = |s: &str| s.chars().count() > AFFIX || s.chars().any(char::is_control);
    if bad(&config.prefix) || bad(&config.suffix) || config.start.saturating_add(wanted.len() as u64 - 1) > LAST {
        bail!("bad_number");
    }
    let json = crate::pagetext::hex(&serde_json::to_string(config)?);
    let size = config.size.clamp(4.0, 72.0);
    let margin = config.margin.clamp(0.0, 200.0);
    let style = TextStyle { family: Family::Sans, bold: false, italic: false, size, color: config.color };
    let mut next = config.start;
    for p in 0..total {
        let page = doc.pages().get(p)?;
        let removed = stamps::remove_page(&page, MARK);
        let numbered = wanted.binary_search(&p).is_ok();
        if numbered {
            let frame = Frame::of(&page);
            let (w, h) = (frame.width(), frame.height());
            let (x, anchor) = match config.corner {
                Corner::TopLeft | Corner::BottomLeft => (margin, 0.0),
                Corner::TopCenter | Corner::BottomCenter => (w / 2.0, 0.5),
                Corner::TopRight | Corner::BottomRight => (w - margin, 1.0),
            };
            let y = match config.corner {
                Corner::TopLeft | Corner::TopCenter | Corner::TopRight => margin + size * 0.8,
                _ => h - margin,
            };
            let noted = (next == config.start).then_some(json.as_str());
            stamps::place(MARK, doc, &page, fonts, &config.label(next), &style, 255, &frame, x, y, anchor, 0.0, noted)?;
            next += 1;
        }
        if (removed > 0 || numbered) && unsafe { raw_bindings().FPDFPage_GenerateContent(page.raw_handle()) } == 0 {
            bail!("contenu de la page non régénéré");
        }
    }
    Ok(wanted.len())
}
