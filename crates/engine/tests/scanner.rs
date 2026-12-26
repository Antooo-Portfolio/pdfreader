//! Phase 2, « Numériser » : du scanner (simulé) au PDF.
#![cfg(windows)]

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use lopdf::Document;
use pdfium_render::prelude::*;
use pdfreader_engine::scanner::{self, Job, Page, Paper, SourceKind, Tint, fake};
use pdfreader_engine::scans;

use crate::common::pdfium;

static GO: AtomicBool = AtomicBool::new(false);

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("pdfreader-test-scanner-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("brut")).unwrap();
    d
}

fn job(source: SourceKind, duplex: bool, tint: Tint, resolution: u32, paper: Paper) -> Job {
    Job { scanner: "essai".into(), source, duplex, tint, resolution, paper }
}

fn pdf(pages: &[(Page, i32)]) -> anyhow::Result<Vec<u8>> {
    let mut out = Vec::new();
    scanner::pdf(pages, &mut out).map(|_| out)
}

/// Numérise avec le scanner simulé et range les pages.
fn take(name: &str, j: &Job) -> (Vec<Page>, Option<String>, PathBuf) {
    let d = dir(name);
    let steps = RefCell::new(Vec::new());
    let taken = fake::scan(j, &d.join("brut"), &|n| steps.borrow_mut().push(n), &GO).unwrap();
    assert_eq!(*steps.borrow(), (1..=taken.files.len() as u32).collect::<Vec<_>>());
    let pages = taken.files.iter().zip(1..).map(|(f, n)| {
        let (p, preview) = scanner::keep(f, &d, n, j.tint, taken.dpi).unwrap();
        let small = image::load_from_memory(&preview).unwrap();
        assert!(small.width().max(small.height()) <= 480, "{}", small.height());
        p
    });
    (pages.collect(), taken.error, d)
}

/// Carrés d'encre en haut de la page : son numéro.
fn number(page: &PdfPage) -> usize {
    let bmp = page.render_with_config(&PdfRenderConfig::new().set_target_width(800)).unwrap();
    let (w, rgba) = (bmp.width() as usize, bmp.as_rgba_bytes());
    let row: Vec<bool> = rgba[78 * w * 4..79 * w * 4].as_chunks::<4>().0.iter().map(|p| p[0] < 128).collect();
    row.windows(2).filter(|w| !w[0] && w[1]).count()
}

#[test]
fn scanned_pages_become_a_pdf_at_their_size() {
    for (tint, filter) in [(Tint::Color, "DCTDecode"), (Tint::Mono, "CCITTFaxDecode")] {
        let (pages, error, d) = take(&format!("{tint:?}"), &job(SourceKind::Feeder, true, tint, 150, Paper::A4));
        assert!(pages.len() == 4 && error.is_none());
        if tint == Tint::Color {
            // Le JPEG du scanner n'est pas recompressé.
            assert_eq!(std::fs::read(&pages[1].path).unwrap(), std::fs::read(d.join("brut/Scan (2).jpg")).unwrap());
        }
        // Ordre changé, une page retirée, une autre tournée.
        let bytes = pdf(&[(pages[2].clone(), 0), (pages[0].clone(), 1), (pages[3].clone(), -4)]).unwrap();
        let pdfium = pdfium();
        let doc = pdfium.load_pdf_from_byte_slice(&bytes, None).unwrap();
        let sizes: Vec<(f32, f32)> = doc.pages().iter().map(|p| (p.width().value.round(), p.height().value.round())).collect();
        assert_eq!(sizes, [(595.0, 842.0), (842.0, 595.0), (595.0, 842.0)]);
        assert_eq!((number(&doc.pages().get(0).unwrap()), number(&doc.pages().get(2).unwrap())), (3, 4), "{tint:?}");
        // La suite s'applique : redresser, reconnaître le texte.
        assert!(doc.pages().iter().all(|p| scans::is_scan(&p)));
        let lo = Document::load_mem(&bytes).unwrap();
        let images: Vec<_> = lo.objects.values().filter_map(|o| o.as_stream().ok()).filter(|s| s.dict.has(b"Width")).collect();
        assert!(images.len() == 3 && images.iter().all(|s| s.dict.get(b"Filter").unwrap().as_name().unwrap() == filter.as_bytes()));
        if tint == Tint::Mono {
            assert!(bytes.len() < 60_000, "{} octets", bytes.len());
        }
        let _ = std::fs::remove_dir_all(d);
    }
    assert!(pdf(&[]).is_err());
}

#[test]
fn stopped_feeder_keeps_what_it_has() {
    let (pages, error, d) = take("bourrage", &job(SourceKind::Feeder, true, Tint::Gray, 100, Paper::A4));
    assert_eq!((pages.len(), error.as_deref()), (2, Some("paper_jam")));
    let _ = std::fs::remove_dir_all(d);

    let d = dir("refus");
    let try_scan = |j: &Job, stop: bool| fake::scan(j, &d.join("brut"), &|_| {}, &AtomicBool::new(stop)).unwrap_err().to_string();
    let plain = job(SourceKind::Feeder, false, Tint::Color, 600, Paper::A4);
    assert_eq!(try_scan(&plain, false), "no_paper");
    assert_eq!(try_scan(&Job { resolution: 100, ..plain.clone() }, true), "cancelled");
    assert_eq!(try_scan(&Job { scanner: "eteint".into(), ..plain }, false), "scanner_offline");
    // Arrêt demandé après la première feuille : elle est gardée.
    let stop = AtomicBool::new(false);
    let taken = fake::scan(&job(SourceKind::Feeder, true, Tint::Color, 100, Paper::A4), &d.join("brut"), &|_| stop.store(true, Ordering::Relaxed), &stop).unwrap();
    assert_eq!((taken.files.len(), taken.error.as_deref()), (1, Some("cancelled")));
    std::fs::write(d.join("brut/abime.jpg"), b"\xff\xd8\xff rien").unwrap();
    assert!(scanner::keep(&d.join("brut/abime.jpg"), &d, 9, Tint::Color, [150.0; 2]).is_err());
    let _ = std::fs::remove_dir_all(d);
}

/// Scanners de cet ordinateur : la liste ne doit pas échouer, même vide.
#[test]
fn listing_scanners_works() {
    let found = scanner::list().unwrap();
    println!("{found:?}");
    assert_eq!(scanner::sources("identifiant inconnu").unwrap_err().to_string(), "scanner_offline");
}

/// Vrai scanner : ce qu'il sait faire, puis une page de la vitre.
#[test]
#[ignore = "demande un scanner allumé"]
fn real_scanner() {
    let s = scanner::list().unwrap().into_iter().next().expect("aucun scanner");
    println!("{s:?}\n{:#?}", scanner::sources(&s.id).unwrap());
    let d = dir("vrai");
    let j = Job { scanner: s.id, ..job(SourceKind::Flatbed, false, Tint::Color, 150, Paper::A4) };
    let taken = scanner::scan(&j, &d.join("brut"), &|n| println!("page {n}"), &GO).unwrap();
    println!("{taken:?}");
    let (p, _) = scanner::keep(&taken.files[0], &d, 1, j.tint, taken.dpi).unwrap();
    println!("{p:?}, {} octets, {}", pdf(&[(p.clone(), 0)]).unwrap().len(), d.display());
}
