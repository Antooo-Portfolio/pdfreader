//! Phase 2, « Numériser » : pages prises sur un scanner (interface de Windows, tous pilotes WIA), puis
//! écrites dans un PDF.
//!
//! Chaque page est gardée dans un dossier de travail : JPEG tel que le scanner l'a donné, ou PNG pour
//! le noir et blanc, écrit sans perte dans le PDF. Le dossier est à supprimer par l'appelant.

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use image::{ExtendedColorType, ImageDecoder, ImageFormat, ImageReader};
use lopdf::{Dictionary, Document, Object, Stream, dictionary};
use serde::{Deserialize, Serialize};
use windows::Devices::Enumeration::DeviceInformation;
use windows::Devices::Scanners::{
    IImageScannerSourceConfiguration, ImageScanner, ImageScannerAutoCroppingMode, ImageScannerColorMode, ImageScannerFeederConfiguration, ImageScannerFormat, ImageScannerResolution, ImageScannerScanSource,
};
use windows::Foundation::{Rect, Size};
use windows::Graphics::Printing::{PrintMediaSize, PrintOrientation};
use windows::Storage::StorageFolder;
use windows::core::{HSTRING, Interface};
use windows_future::{AsyncOperationProgressHandler, AsyncStatus};

use crate::pageimages::xobject;
use crate::paper::Pixels;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Scanner {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SourceKind {
    /// La vitre.
    Flatbed,
    /// Le chargeur de feuilles.
    Feeder,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Tint {
    Color,
    Gray,
    /// Noir et blanc, sans gris.
    Mono,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Paper {
    A4,
    A5,
    Letter,
    Legal,
    /// Toute la vitre.
    Full,
    /// Taille reconnue par le chargeur.
    Auto,
}

/// Formats proposés, en pouces.
const PAPERS: [(Paper, f32, f32, PrintMediaSize); 4] = [
    (Paper::A4, 8.268, 11.693, PrintMediaSize::IsoA4),
    (Paper::A5, 5.827, 8.268, PrintMediaSize::IsoA5),
    (Paper::Letter, 8.5, 11.0, PrintMediaSize::NorthAmericaLetter),
    (Paper::Legal, 8.5, 14.0, PrintMediaSize::NorthAmericaLegal),
];

/// Ce que sait faire la vitre, ou le chargeur.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    pub kind: SourceKind,
    pub duplex: bool,
    pub tints: Vec<Tint>,
    pub resolutions: Vec<u32>,
    pub papers: Vec<Paper>,
}

/// Numérisation demandée.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    pub scanner: String,
    pub source: SourceKind,
    #[serde(default)]
    pub duplex: bool,
    pub tint: Tint,
    pub resolution: u32,
    pub paper: Paper,
}

/// Fichiers donnés par le scanner, dans l'ordre. `error` : le chargeur s'est arrêté en route, les
/// pages déjà prises sont gardées.
#[derive(Debug)]
pub struct Taken {
    pub files: Vec<PathBuf>,
    pub dpi: [f32; 2],
    pub error: Option<String>,
}

/// Page gardée dans le dossier de travail.
#[derive(Debug, Clone)]
pub struct Page {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub dpi: [f32; 2],
}

/* ------------------------------------------------------------------ appareil */

/// Panne annoncée par Windows ou par le scanner, en un mot connu de l'interface.
fn failure(e: &windows::core::Error) -> anyhow::Error {
    // Codes de WIA (0x802100xx), puis quelques erreurs de Windows.
    let known = match e.code().0 as u32 {
        0x8021_0002 | 0x8021_0014 => "paper_jam",
        0x8021_0003 => "no_paper",
        0x8021_0004 => "paper_problem",
        0x8021_0005 | 0x8021_000A | 0x8021_0013 | 0x8021_0015 | 0x8007_06BA | 0x8007_0015 | 0x8007_048F => "scanner_offline",
        0x8021_0006 | 0x8021_0007 | 0x8021_000D | 0x8007_00AA => "scanner_busy",
        0x8021_0008 => "needs_attention",
        0x8021_0010 => "cover_open",
        0x8007_04C7 | 0x8000_4004 => "cancelled",
        _ => return anyhow::anyhow!("scan_failed: {} (0x{:08X})", e.message(), e.code().0 as u32),
    };
    anyhow::anyhow!(known)
}

/// Attend la fin d'une opération de Windows, qui peut être abandonnée ou trop longue.
fn wait<T>(status: impl Fn() -> windows::core::Result<AsyncStatus>, cancel: impl Fn() -> windows::core::Result<()>, results: impl Fn() -> windows::core::Result<T>, stop: &AtomicBool, limit: Duration) -> Result<T> {
    let start = Instant::now();
    let mut asked: Option<Instant> = None;
    // Abandonnée par l'utilisateur, ou par nous faute de réponse (scanner éteint entre-temps).
    let given_up = || if stop.load(Ordering::Relaxed) { "cancelled" } else { "scanner_offline" };
    loop {
        let now = match status() {
            // E_ASYNC_OPERATION_NOT_STARTED : lancée, mais Windows ne s'y est pas encore mis.
            Err(e) if e.code().0 as u32 == 0x8000_0019 => AsyncStatus::Started,
            other => other.map_err(|e| failure(&e))?,
        };
        match now {
            AsyncStatus::Started => {}
            AsyncStatus::Canceled => bail!(given_up()),
            // Terminée ou en échec : le résultat porte l'erreur.
            _ => return results().map_err(|e| if stop.load(Ordering::Relaxed) { anyhow::anyhow!("cancelled") } else { failure(&e) }),
        }
        match asked {
            None if stop.load(Ordering::Relaxed) || start.elapsed() > limit => {
                let _ = cancel();
                asked = Some(Instant::now());
            }
            // Le scanner ne répond plus : on ne l'attend pas davantage.
            Some(at) if at.elapsed() > Duration::from_secs(20) => bail!(given_up()),
            _ => {}
        }
        std::thread::sleep(Duration::from_millis(60));
    }
}

static NEVER: AtomicBool = AtomicBool::new(false);

/// Scanners joignables.
pub fn list() -> Result<Vec<Scanner>> {
    let selector = ImageScanner::GetDeviceSelector().map_err(|e| failure(&e))?;
    let op = DeviceInformation::FindAllAsyncAqsFilter(&selector).map_err(|e| failure(&e))?;
    let found = wait(|| op.Status(), || op.Cancel(), || op.GetResults(), &NEVER, Duration::from_secs(30))?;
    let mut out: Vec<Scanner> = found
        .into_iter()
        .filter(|d| d.IsEnabled().unwrap_or(true))
        .filter_map(|d| Some(Scanner { id: d.Id().ok()?.to_string(), name: d.Name().ok()?.to_string() }))
        .collect();
    out.sort_by_key(|s| s.name.to_lowercase());
    Ok(out)
}

fn open(id: &str) -> Result<ImageScanner> {
    let op = ImageScanner::FromIdAsync(&HSTRING::from(id)).map_err(|e| failure(&e))?;
    wait(|| op.Status(), || op.Cancel(), || op.GetResults(), &NEVER, Duration::from_secs(45)).map_err(|e| if e.to_string().starts_with("scan_failed") { e.context("scanner_offline") } else { e })
}

/// Résolutions usuelles que le scanner accepte.
fn resolutions(min: f32, max: f32) -> Vec<u32> {
    let out: Vec<u32> = [100, 150, 200, 300, 400, 600].into_iter().filter(|r| *r as f32 >= min - 0.5 && *r as f32 <= max + 0.5).collect();
    if out.is_empty() { vec![max.max(1.0) as u32] } else { out }
}

/// Le papier tient-il dans la zone ? (un A4 déborde de quelques dixièmes de millimètre sur certaines vitres)
fn fits(w: f32, h: f32, area: &Size) -> bool {
    w <= area.Width + 0.1 && h <= area.Height + 0.1
}

fn tints(c: &IImageScannerSourceConfiguration) -> Vec<Tint> {
    let out: Vec<Tint> = [(Tint::Color, ImageScannerColorMode::Color), (Tint::Gray, ImageScannerColorMode::Grayscale), (Tint::Mono, ImageScannerColorMode::Monochrome)]
        .into_iter()
        .filter(|(_, m)| c.IsColorModeSupported(*m).unwrap_or(false))
        .map(|(t, _)| t)
        .collect();
    if out.is_empty() { vec![Tint::Color] } else { out }
}

/// Ce que le scanner sait faire : vitre, chargeur, ou les deux.
pub fn sources(id: &str) -> Result<Vec<Source>> {
    let scanner = open(id)?;
    let has = |s| scanner.IsScanSourceSupported(s).unwrap_or(false);
    let describe = |kind, c: &IImageScannerSourceConfiguration, duplex, papers| -> windows::core::Result<Source> {
        let (min, max) = (c.MinResolution()?, c.MaxResolution()?);
        Ok(Source { kind, duplex, tints: tints(c), resolutions: resolutions(min.DpiX, max.DpiX), papers })
    };
    let mut out = Vec::new();
    if has(ImageScannerScanSource::Flatbed) {
        let flat = || -> windows::core::Result<Source> {
            let c: IImageScannerSourceConfiguration = scanner.FlatbedConfiguration()?.cast()?;
            let area = c.MaxScanArea()?;
            let papers = PAPERS.iter().filter(|(_, w, h, _)| fits(*w, *h, &area)).map(|p| p.0).chain([Paper::Full]).collect();
            describe(SourceKind::Flatbed, &c, false, papers)
        };
        out.push(flat().map_err(|e| failure(&e))?);
    }
    if has(ImageScannerScanSource::Feeder) {
        let feeder = || -> windows::core::Result<Source> {
            let f = scanner.FeederConfiguration()?;
            let c: IImageScannerSourceConfiguration = f.cast()?;
            let area = c.MaxScanArea()?;
            let mut papers: Vec<Paper> = PAPERS.iter().filter(|(_, w, h, m)| f.IsPageSizeSupported(*m, PrintOrientation::Portrait).unwrap_or(false) || fits(*w, *h, &area)).map(|p| p.0).collect();
            if papers.is_empty() || f.CanAutoDetectPageSize().unwrap_or(false) {
                papers.push(Paper::Auto);
            }
            describe(SourceKind::Feeder, &c, f.CanScanDuplex().unwrap_or(false), papers)
        };
        out.push(feeder().map_err(|e| failure(&e))?);
    }
    if out.is_empty() {
        bail!("scan_failed: ni vitre ni chargeur");
    }
    Ok(out)
}

/// Règle le chargeur. Un réglage que le pilote refuse laisse le sien : la page est prise quand même.
fn set_feeder(f: &ImageScannerFeederConfiguration, job: &Job) {
    // 0 : jusqu'à la dernière feuille.
    let _ = f.SetMaxNumberOfPages(0);
    if f.CanScanDuplex().unwrap_or(false) {
        let _ = f.SetDuplex(job.duplex);
    }
    let auto = job.paper == Paper::Auto && f.CanAutoDetectPageSize().unwrap_or(false);
    let _ = f.SetAutoDetectPageSize(auto);
    let Some((_, w, h, media)) = PAPERS.iter().find(|p| p.0 == job.paper) else { return };
    if f.IsPageSizeSupported(*media, PrintOrientation::Portrait).unwrap_or(false) {
        let _ = f.SetPageOrientation(PrintOrientation::Portrait);
        let _ = f.SetPageSize(*media);
    } else if let Ok(area) = f.MaxScanArea() {
        let _ = f.SetSelectedScanRegion(region(*w, *h, &area));
    }
}

fn region(w: f32, h: f32, area: &Size) -> Rect {
    Rect { X: 0.0, Y: 0.0, Width: w.min(area.Width), Height: h.min(area.Height) }
}

/// Numérise dans `folder`, vide au départ. `progress` reçoit le nombre de pages prises.
pub fn scan(job: &Job, folder: &Path, progress: &dyn Fn(u32), stop: &AtomicBool) -> Result<Taken> {
    let start = Instant::now();
    loop {
        let done = attempt(job, folder, progress, stop);
        // Tout juste arrêté, le scanner finit son retour et se dit occupé : on patiente un peu.
        if !done.as_ref().is_err_and(|e| e.to_string() == "scanner_busy") || start.elapsed() > Duration::from_secs(20) {
            return done;
        }
        for _ in 0..20 {
            if stop.load(Ordering::Relaxed) {
                bail!("cancelled");
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// Une numérisation, jusqu'à son terme.
fn attempt(job: &Job, folder: &Path, progress: &dyn Fn(u32), stop: &AtomicBool) -> Result<Taken> {
    let scanner = open(&job.scanner)?;
    let set = || -> windows::core::Result<(ImageScannerScanSource, IImageScannerSourceConfiguration)> {
        let (source, c): (_, IImageScannerSourceConfiguration) = match job.source {
            SourceKind::Flatbed => (ImageScannerScanSource::Flatbed, scanner.FlatbedConfiguration()?.cast()?),
            SourceKind::Feeder => {
                let f = scanner.FeederConfiguration()?;
                set_feeder(&f, job);
                (ImageScannerScanSource::Feeder, f.cast()?)
            }
        };
        c.SetColorMode(match job.tint {
            Tint::Color => ImageScannerColorMode::Color,
            Tint::Gray => ImageScannerColorMode::Grayscale,
            Tint::Mono => ImageScannerColorMode::Monochrome,
        })?;
        let _ = c.SetDesiredResolution(ImageScannerResolution { DpiX: job.resolution as f32, DpiY: job.resolution as f32 });
        if job.source == SourceKind::Flatbed {
            let _ = c.SetAutoCroppingMode(ImageScannerAutoCroppingMode::Disabled);
            let area = c.MaxScanArea()?;
            let (w, h) = PAPERS.iter().find(|p| p.0 == job.paper).map_or((area.Width, area.Height), |p| (p.1, p.2));
            let _ = c.SetSelectedScanRegion(region(w, h, &area));
        }
        // Un JPEG abîmerait le noir et blanc.
        let lossless = [ImageScannerFormat::DeviceIndependentBitmap, ImageScannerFormat::Png, ImageScannerFormat::Tiff];
        let wanted = if job.tint == Tint::Mono { [lossless[0], lossless[1], lossless[2], ImageScannerFormat::Jpeg] } else { [ImageScannerFormat::Jpeg, lossless[0], lossless[1], lossless[2]] };
        if let Some(f) = wanted.into_iter().find(|f| c.IsFormatSupported(*f).unwrap_or(false)) {
            c.SetFormat(f)?;
        }
        Ok((source, c))
    };
    let (source, config) = set().map_err(|e| failure(&e))?;
    let dpi = config.ActualResolution().ok().filter(|r| r.DpiX >= 20.0 && r.DpiY >= 20.0).map_or([job.resolution as f32; 2], |r| [r.DpiX, r.DpiY]);

    let place = StorageFolder::GetFolderFromPathAsync(&HSTRING::from(folder.as_os_str())).map_err(|e| failure(&e))?;
    let place = wait(|| place.Status(), || place.Cancel(), || place.GetResults(), &NEVER, Duration::from_secs(20))?;
    let op = scanner.ScanFilesToFolderAsync(source, &place).map_err(|e| failure(&e))?;
    let count = Arc::new(AtomicU32::new(0));
    let seen = count.clone();
    let _ = op.SetProgress(&AsyncOperationProgressHandler::new(move |_, n: windows::core::Ref<u32>| {
        seen.store(*n, Ordering::Relaxed);
        Ok(())
    }));
    let told = AtomicU32::new(0);
    let status = || {
        let n = count.load(Ordering::Relaxed);
        if told.swap(n, Ordering::Relaxed) != n {
            progress(n);
        }
        op.Status()
    };
    let done = wait(status, || op.Cancel(), || op.GetResults(), stop, Duration::from_secs(3600));
    finish(job.source, folder, dpi, done.err().map(|e| e.to_string()))
}

/// Ce que la numérisation laisse, réussie ou non. Une feuille de la vitre interrompue ne vaut rien.
fn finish(source: SourceKind, folder: &Path, dpi: [f32; 2], error: Option<String>) -> Result<Taken> {
    let files = files(folder)?;
    match error {
        Some(e) if files.is_empty() || source == SourceKind::Flatbed => bail!(e),
        // Chargeur vide après la dernière feuille : ce n'est pas une panne.
        Some(e) if e == "no_paper" => Ok(Taken { files, dpi, error: None }),
        None if files.is_empty() => bail!("no_paper"),
        error => Ok(Taken { files, dpi, error }),
    }
}

/// Fichiers écrits par le scanner, du premier au dernier (« Scan.jpg », « Scan (2).jpg »…).
fn files(folder: &Path) -> Result<Vec<PathBuf>> {
    let mut out: Vec<(std::time::SystemTime, u64, PathBuf)> = std::fs::read_dir(folder)?
        .flatten()
        .filter_map(|f| {
            let m = f.metadata().ok().filter(|m| m.is_file() && m.len() > 0)?;
            let name = f.path().file_stem()?.to_string_lossy().into_owned();
            let digits: String = name.chars().rev().skip_while(|c| !c.is_ascii_digit()).take_while(char::is_ascii_digit).collect();
            Some((m.created().or_else(|_| m.modified()).ok()?, digits.chars().rev().collect::<String>().parse().unwrap_or(0), f.path()))
        })
        .collect();
    out.sort();
    Ok(out.into_iter().map(|f| f.2).collect())
}

/* ------------------------------------------------------------------ pages */

/// Range une page donnée par le scanner dans `folder`, et en fait un aperçu (JPEG).
pub fn keep(raw: &Path, folder: &Path, number: u32, tint: Tint, dpi: [f32; 2]) -> Result<(Page, Vec<u8>)> {
    let bytes = std::fs::read(raw).context("page illisible")?;
    let format = image::guess_format(&bytes).context("page illisible")?;
    let decoder = ImageReader::with_format(Cursor::new(&bytes), format).into_decoder().context("page illisible")?;
    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > crate::images::MAX_PIXELS {
        bail!("page_too_big");
    }
    let plain = matches!(decoder.original_color_type(), ExtendedColorType::L8 | ExtendedColorType::Rgb8);
    let img = image::DynamicImage::from_decoder(decoder).context("page illisible")?;
    let write = |ext: &str, data: &[u8]| -> Result<PathBuf> {
        let path = folder.join(format!("page-{number}.{ext}"));
        std::fs::write(&path, data)?;
        Ok(path)
    };
    let path = if tint == Tint::Mono {
        let mut gray = img.to_luma8();
        gray.iter_mut().for_each(|v| *v = if *v < 128 { 0 } else { 255 });
        let mut data = Cursor::new(Vec::new());
        gray.write_to(&mut data, ImageFormat::Png)?;
        write("png", data.get_ref())?
    } else if format == ImageFormat::Jpeg && plain {
        write("jpg", &bytes)?
    } else {
        write("jpg", &jpeg(&if tint == Tint::Gray { img.to_luma8().into() } else { img.to_rgb8().into() }, 90)?)?
    };
    let k = 480.0 / width.max(height) as f32;
    let (pw, ph) = if k < 1.0 { (((width as f32 * k) as u32).max(1), ((height as f32 * k) as u32).max(1)) } else { (width, height) };
    let preview = jpeg(&image::imageops::thumbnail(&img.to_rgb8(), pw, ph).into(), 82)?;
    Ok((Page { path, width, height, dpi }, preview))
}

fn jpeg(img: &image::DynamicImage, quality: u8) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    img.write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(&mut data, quality)).context("compression de la page")?;
    Ok(data)
}

fn picture(p: &Page) -> Result<Stream> {
    let bytes = std::fs::read(&p.path).context("page illisible")?;
    if p.path.extension().is_some_and(|e| e == "png") {
        let img = image::load_from_memory_with_format(&bytes, ImageFormat::Png).context("page illisible")?.to_luma8();
        return crate::scans::two_tone(&Pixels { w: img.width() as usize, h: img.height() as usize, depth: 1, data: img.into_raw() });
    }
    let gray = ImageReader::with_format(Cursor::new(&bytes), ImageFormat::Jpeg).into_decoder().context("page illisible")?.original_color_type() == ExtendedColorType::L8;
    let mut s = xobject(p.width, p.height, if gray { "DeviceGray" } else { "DeviceRGB" }, bytes);
    s.dict.set("Filter", Object::Name(b"DCTDecode".to_vec()));
    Ok(s.with_compression(false))
}

/// Écrit le PDF des pages numérisées, à leur taille réelle ; pour chacune, quarts de tour demandés.
pub fn pdf(pages: &[(Page, i32)], out: &mut impl std::io::Write) -> Result<()> {
    if pages.is_empty() {
        bail!("aucune page");
    }
    let mut doc = Document::with_version("1.5");
    let tree = doc.new_object_id();
    let mut kids: Vec<Object> = Vec::new();
    for (p, turns) in pages {
        let image = doc.add_object(picture(p)?);
        // Bornes des pages PDF : 200 pouces.
        let size = |px: u32, dpi: f32| (px as f32 * 72.0 / dpi).clamp(3.0, 14_400.0);
        let (w, h) = (size(p.width, p.dpi[0]), size(p.height, p.dpi[1]));
        let content = doc.add_object(Stream::new(Dictionary::new(), format!("q {w:.2} 0 0 {h:.2} 0 0 cm /Im0 Do Q").into_bytes()));
        let mut page = dictionary! {
            "Type" => "Page", "Parent" => tree, "MediaBox" => vec![0.into(), 0.into(), Object::Real(w), Object::Real(h)],
            "Resources" => dictionary! { "XObject" => dictionary! { "Im0" => image } }, "Contents" => content,
        };
        if turns.rem_euclid(4) != 0 {
            page.set("Rotate", i64::from(turns.rem_euclid(4)) * 90);
        }
        kids.push(doc.add_object(page).into());
    }
    doc.objects.insert(tree, dictionary! { "Type" => "Pages", "Count" => kids.len() as i64, "Kids" => kids }.into());
    let root = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => tree });
    doc.trailer.set("Root", root);
    doc.save_to(out).context("écriture du PDF")?;
    out.flush().context("écriture du PDF")
}

/* ------------------------------------------------------------------ essais */

/// Scanner simulé des tests de bout en bout : une vitre et un chargeur recto verso de quatre faces.
/// En gris, le chargeur se bloque après deux pages ; à 600 ppp, il est vide.
pub mod fake {
    use super::*;

    pub fn list() -> Vec<Scanner> {
        vec![Scanner { id: "essai".into(), name: "Scanner d'essai".into() }, Scanner { id: "eteint".into(), name: "Scanner éteint".into() }]
    }

    pub fn sources(id: &str) -> Result<Vec<Source>> {
        if id != "essai" {
            bail!("scanner_offline");
        }
        let tints = vec![Tint::Color, Tint::Gray, Tint::Mono];
        Ok(vec![
            Source { kind: SourceKind::Flatbed, duplex: false, tints: tints.clone(), resolutions: vec![100, 150, 300, 600], papers: vec![Paper::A4, Paper::A5, Paper::Letter, Paper::Full] },
            Source { kind: SourceKind::Feeder, duplex: true, tints, resolutions: vec![100, 150, 300, 600], papers: vec![Paper::A4, Paper::Letter, Paper::Auto] },
        ])
    }

    pub fn scan(job: &Job, folder: &Path, progress: &dyn Fn(u32), stop: &AtomicBool) -> Result<Taken> {
        if job.scanner != "essai" {
            bail!("scanner_offline");
        }
        let feeder = job.source == SourceKind::Feeder;
        if feeder && job.resolution == 600 {
            bail!("no_paper");
        }
        let jam = feeder && job.tint == Tint::Gray;
        let count = if !feeder { 1 } else if job.duplex { 4 } else { 2 };
        let (_, w, h, _) = PAPERS.iter().find(|p| p.0 == job.paper).unwrap_or(&PAPERS[0]);
        let dpi = job.resolution as f32;
        let (w, h) = ((w * dpi).round() as u32, (h * dpi).round() as u32);
        let mut error = None;
        for n in 1..=count {
            for _ in 0..6 {
                std::thread::sleep(Duration::from_millis(80));
                if stop.load(Ordering::Relaxed) {
                    error = Some("cancelled".to_string());
                }
            }
            if jam && n == 3 {
                error = Some("paper_jam".to_string());
            }
            if error.is_some() {
                break;
            }
            // Lignes de « texte » ; la page n porte n carrés en haut.
            let unit = (w / 40).max(2);
            let img = image::RgbImage::from_fn(w, h, |x, y| {
                let (cx, cy) = (x / unit, y / unit);
                let ink = (cy == 3 || cy == 4) && cx >= 4 && (cx - 4) % 3 < 2 && (cx - 4) / 3 < n || cy > 7 && cy % 2 == 0 && (4..35).contains(&cx) && y % unit < unit / 2 && x % unit < unit * 3 / 4;
                image::Rgb(if ink { [30, 34, 60] } else { [250, 250, 246] })
            });
            let name = if n == 1 { "Scan.jpg".to_string() } else { format!("Scan ({n}).jpg") };
            std::fs::write(folder.join(name), jpeg(&img.into(), 88)?)?;
            progress(n);
        }
        finish(job.source, folder, [dpi; 2], error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::{Error, HRESULT};

    /// Opération simulée : `steps` donne son état à chaque question, le dernier restant ensuite.
    fn follow(steps: &[Result<AsyncStatus, i32>], stop: bool, end: Result<u8, i32>) -> String {
        let (asked, dropped) = (AtomicU32::new(0), AtomicBool::new(false));
        let win = |code: i32| Error::from_hresult(HRESULT(code));
        let status = || {
            if dropped.load(Ordering::Relaxed) {
                return Ok(AsyncStatus::Canceled);
            }
            steps[(asked.fetch_add(1, Ordering::Relaxed) as usize).min(steps.len() - 1)].map_err(win)
        };
        let cancel = || {
            dropped.store(true, Ordering::Relaxed);
            Ok(())
        };
        wait(status, cancel, || end.map_err(win), &AtomicBool::new(stop), Duration::from_millis(250)).map_or_else(|e| e.to_string(), |n| n.to_string())
    }

    #[test]
    fn slow_starts_and_silences_are_understood() {
        const NOT_STARTED: i32 = 0x8000_0019_u32 as i32;
        let (going, done, failed) = (Ok(AsyncStatus::Started), Ok(AsyncStatus::Completed), Ok(AsyncStatus::Error));
        // Pas encore démarrée : ce n'est pas une panne.
        assert_eq!(follow(&[Err(NOT_STARTED), Err(NOT_STARTED), going, done], false, Ok(7)), "7");
        assert_eq!(follow(&[going, failed], false, Err(0x8021_0003_u32 as i32)), "no_paper");
        // Scanner éteint entre-temps, ou arrêt demandé.
        assert_eq!(follow(&[going], false, Ok(7)), "scanner_offline");
        assert_eq!(follow(&[going], true, Ok(7)), "cancelled");
    }
}
