//! Impression native sous Windows (S13) : PDFium dessine directement dans le contexte GDI de
//! l'imprimante (`FPDF_RenderPage`), en vectoriel, sans passer par une image.
//!
//! Chaque page est d'abord copiée dans un document temporaire, puis « aplatie » pour
//! l'impression (`FPDFPage_Flatten`) : c'est le seul moyen d'imprimer en vectoriel les champs de
//! formulaire remplis (PDFium ne les dessine sur un contexte GDI qu'une fois fondus dans la page)
//! et cela applique la règle de la norme : seules les annotations marquées « Imprimer » sortent.
//! Le document ouvert n'est jamais modifié.
//!
//! Si l'auteur n'autorise que l'impression en basse qualité, la page est imprimée comme une image
//! à 150 ppp.

use anyhow::{Context, Result, bail};
use pdfium_render::prelude::*;
use windows::Win32::Foundation::COLORREF;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateDCW, CreatePen, DEVMODE_DUPLEX, DEVMODEW, DIB_RGB_COLORS, DM_COPIES, DM_DUPLEX, DM_IN_BUFFER, DM_ORIENTATION, DM_OUT_BUFFER,
    DeleteDC, DeleteObject, GdiFlush, GetDeviceCaps, GetStockObject, HDC, HOLLOW_BRUSH, HORZRES, IntersectClipRect, LOGPIXELSX, LOGPIXELSY, LineTo, MoveToEx, PHYSICALHEIGHT, PHYSICALOFFSETX,
    PHYSICALOFFSETY, PHYSICALWIDTH, PS_SOLID, Rectangle, ResetDCW, RestoreDC, SRCCOPY, SaveDC, SelectObject, StretchDIBits, VERTRES,
};
use windows::Win32::Graphics::Printing::{ClosePrinter, DocumentPropertiesW, EnumPrintersW, GetDefaultPrinterW, OpenPrinterW, PRINTER_ENUM_CONNECTIONS, PRINTER_ENUM_LOCAL, PRINTER_HANDLE, PRINTER_INFO_4W};
use windows::Win32::Storage::Xps::{AbortDoc, DC_DUPLEX, DOCINFOW, DeviceCapabilitiesW, EndDoc, EndPage, StartDocW, StartPage};
use windows::core::{HSTRING, PCWSTR, PWSTR};

/// FPDF_PRINTING : rendu pour l'impression (pas de lissage d'écran).
const FPDF_PRINTING: i32 = 0x800;
const FPDF_ANNOT: i32 = 0x01;
/// FPDFPage_Flatten : ne fondre que les annotations marquées « Imprimer ».
const FLAT_PRINT: i32 = 2;
const WIDGET: i32 = 20;
const LOW_QUALITY_DPI: f32 = 150.0;

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrinterInfo {
    pub name: String,
    pub is_default: bool,
    /// L'imprimante sait imprimer en recto verso.
    pub duplex: bool,
}

/// Imprimantes installées (locales et connexions réseau), l'imprimante par défaut en premier.
pub fn printers() -> Vec<PrinterInfo> {
    let default = default_printer();
    let mut out = Vec::new();
    unsafe {
        let flags = PRINTER_ENUM_LOCAL | PRINTER_ENUM_CONNECTIONS;
        let (mut needed, mut count) = (0u32, 0u32);
        let _ = EnumPrintersW(flags, PCWSTR::null(), 4, None, &mut needed, &mut count);
        if needed == 0 {
            return out;
        }
        // Tampon aligné sur 8 octets : il contient des structures avec des pointeurs.
        let mut buf = vec![0u64; (needed as usize).div_ceil(8)];
        let bytes = std::slice::from_raw_parts_mut(buf.as_mut_ptr() as *mut u8, needed as usize);
        if EnumPrintersW(flags, PCWSTR::null(), 4, Some(bytes), &mut needed, &mut count).is_err() {
            return out;
        }
        let infos = std::slice::from_raw_parts(buf.as_ptr() as *const PRINTER_INFO_4W, count as usize);
        for info in infos {
            if info.pPrinterName.is_null() {
                continue;
            }
            let name = info.pPrinterName.to_string().unwrap_or_default();
            if name.is_empty() {
                continue;
            }
            let duplex = DeviceCapabilitiesW(&HSTRING::from(&name), PCWSTR::null(), DC_DUPLEX, None, None) == 1;
            out.push(PrinterInfo { is_default: default.as_deref() == Some(name.as_str()), name, duplex });
        }
    }
    out.sort_by(|a, b| b.is_default.cmp(&a.is_default).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    out
}

/// Taille de la feuille par défaut de l'imprimante, en points, en portrait (pour l'aperçu).
pub fn sheet_size(printer: &str) -> Option<[f32; 2]> {
    let name = HSTRING::from(printer);
    let devmode = load_devmode(&name).ok()?;
    unsafe {
        let hdc = CreateDCW(PCWSTR::null(), &name, PCWSTR::null(), Some(devmode.as_ptr() as *const DEVMODEW));
        if hdc.is_invalid() {
            return None;
        }
        let cap = |i| GetDeviceCaps(Some(hdc), i) as f32;
        let (w, h) = (cap(PHYSICALWIDTH) / cap(LOGPIXELSX).max(1.0) * 72.0, cap(PHYSICALHEIGHT) / cap(LOGPIXELSY).max(1.0) * 72.0);
        let _ = DeleteDC(hdc);
        (w > 0.0 && h > 0.0).then_some([w.min(h), w.max(h)])
    }
}

fn default_printer() -> Option<String> {
    unsafe {
        let mut len = 0u32;
        let _ = GetDefaultPrinterW(None, &mut len);
        if len == 0 {
            return None;
        }
        let mut buf = vec![0u16; len as usize];
        if !GetDefaultPrinterW(Some(PWSTR(buf.as_mut_ptr())), &mut len).as_bool() {
            return None;
        }
        Some(String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(buf.len())]))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Scale {
    /// Ajuster à la zone imprimable (agrandit ou réduit).
    Fit,
    /// Taille réelle (100 %).
    Actual,
    /// Taille réelle, réduite seulement si la page dépasse.
    Shrink,
    /// Pourcentage choisi (`custom_scale`).
    Custom,
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Orientation {
    /// Selon chaque page : portrait ou paysage.
    Auto,
    Portrait,
    Landscape,
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Duplex {
    None,
    /// Retourner sur le bord long (comme un livre).
    Long,
    /// Retourner sur le bord court (comme un bloc-notes).
    Short,
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum GridKind {
    /// Plusieurs pages par feuille.
    Pages,
    /// Deux pages côte à côte, sans blanc au milieu : la feuille se plie.
    Booklet,
    /// Une page agrandie sur plusieurs feuilles.
    Poster,
}

/// Cases d'une feuille (ou feuilles d'une affiche), remplies ligne par ligne.
#[derive(Debug, Clone, Copy, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Grid {
    pub kind: GridKind,
    pub cols: u8,
    pub rows: u8,
    /// Cadre autour des pages ; repères de collage d'une affiche.
    pub lines: bool,
}

impl Grid {
    fn cells(&self) -> usize {
        self.cols as usize * self.rows as usize
    }
}

/// Blanc entre les pages d'une même feuille, recouvrement des feuilles d'une affiche (1 cm),
/// longueur de ses repères (points).
const GUTTER: f32 = 12.0;
const OVERLAP: f32 = 28.35;
const TICK: f32 = 14.0;
const MAX_CELLS: usize = 36;

#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrintOptions {
    pub printer: String,
    /// Pages à imprimer, dans l'ordre (index 0) ; dans une grille, -1 : case blanche.
    pub pages: Vec<i32>,
    /// Plusieurs pages par feuille, livret ou affiche (l'échelle est alors calculée).
    #[serde(default)]
    pub grid: Option<Grid>,
    pub scale: Scale,
    /// Pourcentage pour `Scale::Custom`.
    #[serde(default = "hundred")]
    pub custom_scale: f32,
    pub orientation: Orientation,
    pub duplex: Duplex,
    #[serde(default = "one")]
    pub copies: u16,
    /// Imprimer les commentaires (surlignages, notes, dessins…). Les champs de formulaire et ce
    /// qui a été posé avec « Remplir et signer » sont toujours imprimés.
    pub comments: bool,
    /// Fichier de sortie, pour les imprimantes « fichier » (tests ; sinon le pilote le demande).
    #[serde(default)]
    pub output_file: Option<String>,
    #[serde(default)]
    pub title: String,
}

fn hundred() -> f32 {
    100.0
}
fn one() -> u16 {
    1
}

/// DEVMODE de l'imprimante (réglages par défaut de l'utilisateur), dans un tampon aligné.
fn load_devmode(printer: &HSTRING) -> Result<Vec<u64>> {
    unsafe {
        let mut h = PRINTER_HANDLE::default();
        OpenPrinterW(printer, &mut h, None).with_context(|| format!("imprimante introuvable : {printer}"))?;
        let size = DocumentPropertiesW(None, h, printer, None, None, 0);
        if size <= 0 {
            let _ = ClosePrinter(h);
            bail!("réglages de l'imprimante illisibles");
        }
        let mut buf = vec![0u64; (size as usize).div_ceil(8) + 1];
        let r = DocumentPropertiesW(None, h, printer, Some(buf.as_mut_ptr() as *mut DEVMODEW), None, DM_OUT_BUFFER.0);
        let _ = ClosePrinter(h);
        if r < 0 {
            bail!("réglages de l'imprimante illisibles");
        }
        Ok(buf)
    }
}

/// Fait valider par le pilote les réglages modifiés (il corrige ce qu'il ne sait pas faire).
fn validate_devmode(printer: &HSTRING, buf: &mut [u64]) {
    unsafe {
        let mut h = PRINTER_HANDLE::default();
        if OpenPrinterW(printer, &mut h, None).is_ok() {
            let p = buf.as_mut_ptr() as *mut DEVMODEW;
            DocumentPropertiesW(None, h, printer, Some(p), Some(p as *const DEVMODEW), (DM_IN_BUFFER | DM_OUT_BUFFER).0);
            let _ = ClosePrinter(h);
        }
    }
}

/// Une impression en cours. Les faces sont envoyées une à une (`side`), ce qui permet au thread
/// moteur de continuer à servir l'affichage entre deux pages. Abandonnée (`Drop`) sans `finish`,
/// l'impression est annulée.
pub struct PrintJob {
    hdc: HDC,
    printer: HSTRING,
    devmode: Vec<u64>,
    opts: PrintOptions,
    landscape: Option<bool>,
    finished: bool,
}

// Le contexte GDI n'est utilisé que par le thread moteur, qui possède la tâche.
unsafe impl Send for PrintJob {}

impl PrintJob {
    pub fn start(opts: &PrintOptions) -> Result<Self> {
        if opts.pages.is_empty() {
            bail!("aucune page à imprimer");
        }
        if opts.grid.is_some_and(|g| !(1..=MAX_CELLS).contains(&g.cells())) {
            bail!("disposition impossible");
        }
        let printer = HSTRING::from(opts.printer.as_str());
        let mut devmode = load_devmode(&printer)?;
        unsafe {
            let dm = &mut *(devmode.as_mut_ptr() as *mut DEVMODEW);
            dm.dmFields |= DM_DUPLEX | DM_COPIES;
            dm.dmDuplex = DEVMODE_DUPLEX(match opts.duplex {
                Duplex::None => 1,
                Duplex::Long => 2,
                Duplex::Short => 3,
            });
            dm.Anonymous1.Anonymous1.dmCopies = opts.copies.clamp(1, 999) as i16;
            match opts.orientation {
                Orientation::Auto => {}
                o => {
                    dm.dmFields |= DM_ORIENTATION;
                    dm.Anonymous1.Anonymous1.dmOrientation = if o == Orientation::Landscape { 2 } else { 1 };
                }
            }
        }
        validate_devmode(&printer, &mut devmode);
        let title = HSTRING::from(if opts.title.is_empty() { "PDFReader" } else { opts.title.as_str() });
        let out = opts.output_file.as_deref().map(HSTRING::from);
        unsafe {
            let hdc = CreateDCW(PCWSTR::null(), &printer, PCWSTR::null(), Some(devmode.as_ptr() as *const DEVMODEW));
            if hdc.is_invalid() {
                bail!("imprimante indisponible : {}", opts.printer);
            }
            let info = DOCINFOW {
                cbSize: std::mem::size_of::<DOCINFOW>() as i32,
                lpszDocName: PCWSTR(title.as_ptr()),
                lpszOutput: out.as_ref().map(|s| PCWSTR(s.as_ptr())).unwrap_or(PCWSTR::null()),
                ..Default::default()
            };
            if StartDocW(hdc, &info) <= 0 {
                let _ = DeleteDC(hdc);
                bail!("l'imprimante a refusé le document (impression annulée ?)");
            }
            let landscape = match opts.orientation {
                Orientation::Auto => None,
                o => Some(o == Orientation::Landscape),
            };
            Ok(Self { hdc, printer, devmode, opts: opts.clone(), landscape, finished: false })
        }
    }

    /// Nombre de faces à imprimer (étapes de la progression).
    pub fn sides(&self) -> usize {
        match &self.opts.grid {
            None => self.opts.pages.len(),
            Some(g) if g.kind == GridKind::Poster => self.opts.pages.len() * g.cells(),
            Some(g) => self.opts.pages.len().div_ceil(g.cells()),
        }
    }

    /// Imprime une face. `vector = false` : image à 150 ppp (impression « basse qualité » seule
    /// autorisée par l'auteur).
    pub fn side(&mut self, doc: &PdfDocument, side: usize, vector: bool) -> Result<()> {
        let b = raw_bindings();
        let comments = self.opts.comments;
        let load = |index: i32| -> Result<(FlatPage, f32, f32)> {
            let copy = FlatPage::new(b, doc, index, comments)?;
            let (w, h) = unsafe { (b.FPDF_GetPageWidthF(copy.page), b.FPDF_GetPageHeightF(copy.page)) };
            if w <= 0.0 || h <= 0.0 {
                bail!("page {} illisible", index + 1);
            }
            Ok((copy, w, h))
        };
        let Some(g) = self.opts.grid else {
            let index = *self.opts.pages.get(side).context("face inconnue")?;
            let (copy, w_pt, h_pt) = load(index)?;
            // Orientation automatique : la feuille suit chaque page.
            if self.opts.orientation == Orientation::Auto {
                self.turn(w_pt > h_pt);
            }
            let s = Sheet::of(self.hdc);
            let fit = (s.area_w / w_pt).min(s.area_h / h_pt * s.dpi_x / s.dpi_y);
            // Pixels d'imprimante par point PDF, en x et en y.
            let (kx, ky) = match self.opts.scale {
                Scale::Fit => s.both(fit),
                Scale::Actual => s.both(s.dpi_x / 72.0),
                Scale::Shrink => s.both(fit.min(s.dpi_x / 72.0)),
                Scale::Custom => s.both(s.dpi_x / 72.0 * self.opts.custom_scale.clamp(10.0, 400.0) / 100.0),
            };
            let (w, h) = (w_pt * kx, h_pt * ky);
            // Centré sur la feuille entière (et non sur la zone imprimable, parfois décentrée).
            return self.face(|hdc| draw(b, hdc, &copy, s.place((s.phys_w - w) / 2.0, (s.phys_h - h) / 2.0, w, h), (w_pt, h_pt), vector));
        };

        self.turn(match self.opts.orientation {
            Orientation::Auto => g.cols > g.rows,
            o => o == Orientation::Landscape,
        });
        let s = Sheet::of(self.hdc);
        // Marges égales de chaque côté : le pli d'un livret tombe au milieu de la feuille.
        let mx = s.off_x.max(s.phys_w - s.off_x - s.area_w).max(0.0);
        let my = s.off_y.max(s.phys_h - s.off_y - s.area_h).max(0.0);
        let (use_w, use_h) = (s.phys_w - 2.0 * mx, s.phys_h - 2.0 * my);
        let (cols, rows) = (g.cols as f32, g.rows as f32);
        let pt = |v: f32| (v * s.dpi_x / 72.0, v * s.dpi_y / 72.0);

        if g.kind == GridKind::Poster {
            let index = *self.opts.pages.get(side / g.cells()).context("face inconnue")?;
            let tile = side % g.cells();
            let (c, r) = ((tile % g.cols as usize) as f32, (tile / g.cols as usize) as f32);
            let (copy, w_pt, h_pt) = load(index)?;
            let (ox, oy) = pt(OVERLAP);
            // L'affiche : les feuilles côte à côte, chacune recouvrant la précédente.
            let (all_w, all_h) = (cols * use_w - (cols - 1.0) * ox, rows * use_h - (rows - 1.0) * oy);
            let (kx, ky) = s.both((all_w / w_pt).min(all_h / h_pt * s.dpi_x / s.dpi_y));
            let (w, h) = (w_pt * kx, h_pt * ky);
            let x = mx + (all_w - w) / 2.0 - c * (use_w - ox);
            let y = my + (all_h - h) / 2.0 - r * (use_h - oy);
            return self.face(|hdc| unsafe {
                let clip = s.place(mx, my, use_w, use_h);
                SaveDC(hdc);
                IntersectClipRect(hdc, clip.0, clip.1, clip.0 + clip.2, clip.1 + clip.3);
                let done = draw(b, hdc, &copy, s.place(x, y, w, h), (w_pt, h_pt), vector);
                let _ = RestoreDC(hdc, -1);
                if g.lines {
                    // Repères : la feuille suivante se pose bord à bord dessus.
                    let (tx, ty) = pt(TICK);
                    let marks = |hdc: HDC, x0: f32, y0: f32, x1: f32, y1: f32| {
                        let (a, z) = (s.place(x0, y0, 0.0, 0.0), s.place(x1, y1, 0.0, 0.0));
                        let _ = MoveToEx(hdc, a.0, a.1, None);
                        let _ = LineTo(hdc, z.0, z.1);
                    };
                    with_pen(hdc, s.dpi_x, || {
                        if c + 1.0 < cols {
                            let x = mx + use_w - ox;
                            marks(hdc, x, my, x, my + ty);
                            marks(hdc, x, my + use_h - ty, x, my + use_h);
                        }
                        if r + 1.0 < rows {
                            let y = my + use_h - oy;
                            marks(hdc, mx, y, mx + tx, y);
                            marks(hdc, mx + use_w - tx, y, mx + use_w, y);
                        }
                    });
                }
                done
            });
        }

        let start = side * g.cells();
        let pages: Vec<i32> = self.opts.pages.iter().skip(start).take(g.cells()).copied().collect();
        if pages.is_empty() {
            bail!("face inconnue");
        }
        let (gx, gy) = if g.kind == GridKind::Booklet { (0.0, 0.0) } else { pt(GUTTER) };
        let (cw, ch) = ((use_w - (cols - 1.0) * gx) / cols, (use_h - (rows - 1.0) * gy) / rows);
        self.face(|hdc| {
            for (i, index) in pages.into_iter().enumerate() {
                // Case blanche (fin d'un livret).
                if index < 0 {
                    continue;
                }
                let (c, r) = ((i % g.cols as usize) as f32, (i / g.cols as usize) as f32);
                let (copy, w_pt, h_pt) = load(index)?;
                let (kx, ky) = s.both((cw / w_pt).min(ch / h_pt * s.dpi_x / s.dpi_y));
                let (w, h) = (w_pt * kx, h_pt * ky);
                let at = s.place(mx + c * (cw + gx) + (cw - w) / 2.0, my + r * (ch + gy) + (ch - h) / 2.0, w, h);
                draw(b, hdc, &copy, at, (w_pt, h_pt), vector)?;
                if g.lines {
                    with_pen(hdc, s.dpi_x, || unsafe {
                        let old = SelectObject(hdc, GetStockObject(HOLLOW_BRUSH));
                        let _ = Rectangle(hdc, at.0, at.1, at.0 + at.2, at.1 + at.3);
                        SelectObject(hdc, old);
                    });
                }
            }
            Ok(())
        })
    }

    /// Tourne la feuille (portrait, paysage) avant une face.
    fn turn(&mut self, landscape: bool) {
        if self.landscape == Some(landscape) {
            return;
        }
        unsafe {
            let dm = &mut *(self.devmode.as_mut_ptr() as *mut DEVMODEW);
            dm.dmFields |= DM_ORIENTATION;
            dm.Anonymous1.Anonymous1.dmOrientation = if landscape { 2 } else { 1 };
            validate_devmode(&self.printer, &mut self.devmode);
            let hdc = ResetDCW(self.hdc, self.devmode.as_ptr() as *const DEVMODEW);
            if !hdc.is_invalid() {
                self.hdc = hdc;
            }
        }
        self.landscape = Some(landscape);
    }

    fn face(&self, content: impl FnOnce(HDC) -> Result<()>) -> Result<()> {
        unsafe {
            if StartPage(self.hdc) <= 0 {
                bail!("l'imprimante a refusé la page");
            }
            let done = content(self.hdc);
            let ended = EndPage(self.hdc) > 0;
            done?;
            if !ended {
                bail!("l'impression de la page a échoué");
            }
            Ok(())
        }
    }

    /// Termine le document : il part à l'imprimante.
    pub fn finish(mut self) -> Result<()> {
        self.finished = true;
        if unsafe { EndDoc(self.hdc) } <= 0 {
            bail!("l'impression n'a pas pu être terminée");
        }
        Ok(())
    }
}

/// Feuille de l'imprimante, en pixels.
struct Sheet {
    area_w: f32,
    area_h: f32,
    phys_w: f32,
    phys_h: f32,
    off_x: f32,
    off_y: f32,
    dpi_x: f32,
    dpi_y: f32,
}

impl Sheet {
    fn of(hdc: HDC) -> Self {
        let cap = |i| unsafe { GetDeviceCaps(Some(hdc), i) as f32 };
        let (area_w, area_h) = (cap(HORZRES), cap(VERTRES));
        Self {
            area_w,
            area_h,
            phys_w: cap(PHYSICALWIDTH).max(area_w),
            phys_h: cap(PHYSICALHEIGHT).max(area_h),
            off_x: cap(PHYSICALOFFSETX),
            off_y: cap(PHYSICALOFFSETY),
            dpi_x: cap(LOGPIXELSX).max(1.0),
            dpi_y: cap(LOGPIXELSY).max(1.0),
        }
    }
    /// Échelle horizontale, et la verticale qui garde les proportions.
    fn both(&self, k: f32) -> (f32, f32) {
        (k, k * self.dpi_y / self.dpi_x)
    }
    /// Rectangle de la feuille (x, y, largeur, hauteur) dans le repère de la zone imprimable.
    fn place(&self, x: f32, y: f32, w: f32, h: f32) -> (i32, i32, i32, i32) {
        ((x - self.off_x).round() as i32, (y - self.off_y).round() as i32, w.round() as i32, h.round() as i32)
    }
}

/// Trait gris fin (un quart de point).
fn with_pen(hdc: HDC, dpi: f32, lines: impl FnOnce()) {
    unsafe {
        let pen = CreatePen(PS_SOLID, (dpi / 288.0).round().max(1.0) as i32, COLORREF(0x0080_8080));
        let old = SelectObject(hdc, pen.into());
        lines();
        SelectObject(hdc, old);
        let _ = DeleteObject(pen.into());
    }
}

/// Dessine une page préparée dans un rectangle (x, y, largeur, hauteur).
fn draw(b: &dyn PdfiumLibraryBindings, hdc: HDC, copy: &FlatPage, (x, y, w, h): (i32, i32, i32, i32), (w_pt, h_pt): (f32, f32), vector: bool) -> Result<()> {
    unsafe {
        if vector {
            b.FPDF_RenderPage(hdc, copy.page, x, y, w, h, 0, FPDF_PRINTING);
            return Ok(());
        }
        let bw = (w_pt / 72.0 * LOW_QUALITY_DPI).round().max(1.0) as i32;
        let bh = (h_pt / 72.0 * LOW_QUALITY_DPI).round().max(1.0) as i32;
        // FPDFBitmap_BGRx = 3 : 32 bits par pixel, comme le DIB déclaré plus bas.
        let bmp = b.FPDFBitmap_CreateEx(bw, bh, 3, std::ptr::null_mut(), 0);
        if bmp.is_null() {
            bail!("mémoire insuffisante");
        }
        b.FPDFBitmap_FillRect(bmp, 0, 0, bw, bh, 0xFFFF_FFFF);
        b.FPDF_RenderPageBitmap(bmp, copy.page, 0, 0, bw, bh, 0, FPDF_PRINTING);
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: b.FPDFBitmap_GetStride(bmp) / 4,
                biHeight: -bh, // de haut en bas
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let sent = StretchDIBits(hdc, x, y, w, h, 0, 0, bw, bh, Some(b.FPDFBitmap_GetBuffer(bmp) as *const _), &bmi, DIB_RGB_COLORS, SRCCOPY);
        // L'image n'est libérée qu'une fois lue.
        let _ = GdiFlush();
        b.FPDFBitmap_Destroy(bmp);
        if sent == 0 {
            bail!("image refusée par l'imprimante");
        }
    }
    Ok(())
}

impl Drop for PrintJob {
    fn drop(&mut self) {
        unsafe {
            if !self.finished {
                AbortDoc(self.hdc);
            }
            let _ = DeleteDC(self.hdc);
        }
    }
}

/// Copie d'une page dans un document temporaire, aplatie pour l'impression.
struct FlatPage<'a> {
    b: &'a dyn PdfiumLibraryBindings,
    doc: FPDF_DOCUMENT,
    page: FPDF_PAGE,
}

impl<'a> FlatPage<'a> {
    fn new(b: &'a dyn PdfiumLibraryBindings, src: &PdfDocument, index: i32, comments: bool) -> Result<Self> {
        unsafe {
            let doc = b.FPDF_CreateNewDocument();
            if doc.is_null() {
                bail!("mémoire insuffisante");
            }
            let mut this = Self { b, doc, page: std::ptr::null_mut() };
            if b.FPDF_ImportPages(doc, src.raw_handle(), &(index + 1).to_string(), 0) == 0 {
                bail!("la page {} n'a pas pu être préparée", index + 1);
            }
            this.page = b.FPDF_LoadPage(doc, 0);
            if this.page.is_null() {
                bail!("la page {} n'a pas pu être préparée", index + 1);
            }
            if !comments {
                // Sans les commentaires : on garde les champs et ce qui a été posé avec « Remplir
                // et signer » (texte, coche, signature), qui font partie du document rempli.
                for i in (0..b.FPDFPage_GetAnnotCount(this.page)).rev() {
                    let a = b.FPDFPage_GetAnnot(this.page, i);
                    if a.is_null() {
                        continue;
                    }
                    let keep = b.FPDFAnnot_GetSubtype(a) as i32 == WIDGET || b.FPDFAnnot_HasKey(a, crate::fill::KIND_KEY) != 0;
                    b.FPDFPage_CloseAnnot(a);
                    if !keep {
                        b.FPDFPage_RemoveAnnot(this.page, i);
                    }
                }
            }
            // Un petit rendu fait générer par PDFium les apparences manquantes (surlignage d'un
            // autre logiciel sans /AP, par exemple) : l'aplatissement ne garde que les apparences.
            let tiny = b.FPDFBitmap_CreateEx(16, 16, 3, std::ptr::null_mut(), 0);
            if !tiny.is_null() {
                b.FPDF_RenderPageBitmap(tiny, this.page, 0, 0, 16, 16, 0, FPDF_ANNOT);
                b.FPDFBitmap_Destroy(tiny);
            }
            // 0 : échec ; 1 : fait ; 2 : rien à fondre.
            if b.FPDFPage_Flatten(this.page, FLAT_PRINT) == 0 {
                bail!("la page {} n'a pas pu être préparée", index + 1);
            }
            // La page chargée ne voit pas le contenu ajouté : on la recharge.
            b.FPDF_ClosePage(this.page);
            this.page = b.FPDF_LoadPage(doc, 0);
            if this.page.is_null() {
                bail!("la page {} n'a pas pu être préparée", index + 1);
            }
            Ok(this)
        }
    }
}

impl Drop for FlatPage<'_> {
    fn drop(&mut self) {
        unsafe {
            if !self.page.is_null() {
                self.b.FPDF_ClosePage(self.page);
            }
            self.b.FPDF_CloseDocument(self.doc);
        }
    }
}

/// Imprime d'une traite (outils en ligne de commande et tests).
pub fn print(doc: &PdfDocument, opts: &PrintOptions, vector: bool) -> Result<()> {
    let mut job = PrintJob::start(opts)?;
    for i in 0..job.sides() {
        job.side(doc, i, vector)?;
    }
    job.finish()
}
