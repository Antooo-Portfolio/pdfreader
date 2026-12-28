//! Phase 2, « Numérotation Bates » : numéros continus, au bon coin (page tournée comprise),
//! indépendants des en-têtes, remplacés puis retirés sans toucher au texte d'origine.

use crate::common;

use pdfium_render::prelude::*;
use pdfreader_engine as eng;
use pdfreader_engine::bates::{Bates, Corner, apply, current, remove};
use pdfreader_engine::pagetext::FontCache;
use pdfreader_engine::stamps::{self, Band, StampConfig};

fn text(doc: &PdfDocument, page: i32) -> String {
    eng::text_layer(&doc.pages().get(page).unwrap()).unwrap().into_iter().flatten().map(|w| w.t).collect()
}

/// Caractères triés : l'ordre peut changer quand le contenu est régénéré.
fn bag(doc: &PdfDocument, page: i32) -> Vec<char> {
    let mut v: Vec<char> = text(doc, page).chars().filter(|c| !c.is_whitespace()).collect();
    v.sort();
    v
}

/// Boîte de l'encre rouge sur la page affichée (pixels = points).
fn red(doc: &PdfDocument, page: i32) -> Option<[u32; 4]> {
    let t = eng::render_page(&doc.pages().get(page).unwrap(), 1.0).unwrap();
    let w = t.width as u32;
    let mut r: Option<[u32; 4]> = None;
    for (i, px) in t.rgba.as_chunks::<4>().0.iter().enumerate() {
        if px[0] > 150 && px[1] < 110 && px[2] < 110 {
            let (x, y) = (i as u32 % w, i as u32 / w);
            let b = r.get_or_insert([x, y, x, y]);
            *b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
        }
    }
    r
}

fn config() -> Bates {
    Bates { prefix: "DOS-".into(), suffix: "-É".into(), digits: 6, start: 98, corner: Corner::BottomRight, size: 12.0, color: [255, 0, 0], margin: 30.0, pages: vec![] }
}

#[test]
fn bates_numbers() {
    let Some(src) = common::corpus("01-texte-10p.pdf") else {
        eprintln!("corpus absent : test ignoré");
        return;
    };
    let pdfium = common::pdfium();
    let dir = std::env::temp_dir().join(format!("pdfreader-bates-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let doc = eng::open_typed(&pdfium, &src, None).unwrap();
    let mut fonts = FontCache::new();
    let original: Vec<Vec<char>> = (0..10).map(|p| bag(&doc, p)).collect();
    eng::pages::rotate(&doc, &[1], 1).unwrap();
    assert!(current(&doc).is_none());

    // Un pied de page déjà là : les deux vivent côte à côte.
    let band = |s: &str| Band { left: s.into(), center: String::new(), right: String::new() };
    let foot = StampConfig { watermark: None, background: None, header: band(""), footer: band("Pied {page}"), size: 10.0, color: [0, 0, 0], margin: 30.0, pages: vec![], first_number: 1 };
    stamps::apply(&pdfium, &doc, &mut fonts, &foot, "a.pdf", "").unwrap();

    assert_eq!(apply(&doc, &mut fonts, &config()).unwrap(), 10);
    assert_eq!(current(&doc), Some(config()));
    assert!(stamps::current(&doc).is_some());
    for (p, n) in [(0, "DOS-000098-É"), (2, "DOS-000100-É"), (9, "DOS-000107-É")] {
        let t = text(&doc, p);
        assert!(t.contains(n) && t.contains(&format!("Pied {}", p + 1)), "page {p} : {t}");
    }
    // En bas à droite de la page affichée, même tournée ; droit (plus large que haut).
    for p in [0, 1] {
        let page = doc.pages().get(p).unwrap();
        let (w, h) = (page.width().value, page.height().value);
        let b = red(&doc, p).expect("numéro visible").map(|v| v as f32);
        assert!((b[2] - (w - 30.0)).abs() < 4.0 && (b[3] - (h - 30.0)).abs() < 5.0 && b[2] - b[0] > 3.0 * (b[3] - b[1]), "page {p} : {b:?} dans {w}×{h}");
    }

    if let Ok(out) = std::env::var("PDFREADER_BATES_OUT") {
        let o = eng::export::ImageOptions { format: eng::export::ImageKind::Png, dpi: 80.0, quality: 90, annotations: true };
        for i in [0, 1] {
            eng::export::export_page(&doc.pages().get(i).unwrap(), &o, std::path::Path::new(&format!("{out}.{i}.png"))).unwrap();
        }
    }
    // De nouveau, sur quelques pages : les anciens numéros disparaissent partout.
    let again = Bates { prefix: String::new(), suffix: String::new(), digits: 3, start: 1, corner: Corner::TopLeft, pages: vec![4, 2, 99], ..config() };
    assert_eq!(apply(&doc, &mut fonts, &again).unwrap(), 2);
    assert!((0..10).all(|p| !text(&doc, p).contains("DOS-")));
    assert!(text(&doc, 2).contains("001") && text(&doc, 4).contains("002") && red(&doc, 3).is_none());
    let b = red(&doc, 2).unwrap();
    assert!(b[0].abs_diff(30) < 4 && b[1].abs_diff(30) < 5, "{b:?}");

    // Enregistré, relu, retiré ; le pied de page reste, puis tout redevient comme avant.
    let out = dir.join("numerote.pdf");
    eng::save(&doc, &out, false).unwrap();
    let back = eng::open_typed(&pdfium, &out, None).unwrap();
    assert_eq!(current(&back), Some(again));
    assert_eq!(remove(&back).unwrap(), 2);
    assert!(current(&back).is_none() && text(&back, 2).contains("Pied 3"));
    stamps::remove(&back).unwrap();
    for (p, before) in original.iter().enumerate() {
        assert_eq!(&bag(&back, p as i32), before, "page {p}");
    }

    // Refus : rien à numéroter, numéro trop grand, texte sur plusieurs lignes.
    for bad in [Bates { pages: vec![50], ..config() }, Bates { start: 999_999_999_999_999, ..config() }, Bates { prefix: "a\nb".into(), ..config() }] {
        assert!(apply(&back, &mut fonts, &bad).is_err());
    }
    let long = Bates { digits: 2, start: 12345, ..config() };
    assert_eq!(long.label(12345), "DOS-12345-É");
    std::fs::remove_dir_all(&dir).ok();
}
