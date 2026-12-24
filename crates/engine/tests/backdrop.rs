//! Filigrane en image, fond de page et filigrane derrière le texte : bien placés (page pivotée
//! comprise), partagés entre les pages, repris sans leur fichier, retirés sans trace.

use crate::common;

use lopdf::{Document, Object};
use pdfium_render::prelude::*;
use pdfreader_engine as eng;
use pdfreader_engine::pagetext::FontCache;
use pdfreader_engine::stamps::{Background, Band, StampConfig, Watermark, apply, current, remove};

fn config(watermark: Option<Watermark>, background: Option<Background>) -> StampConfig {
    StampConfig { watermark, background, header: Band::default(), footer: Band::default(), size: 10.0, color: [0, 0, 0], margin: 30.0, pages: vec![], first_number: 1 }
}

fn mark(text: &str, image: Option<&str>, behind: bool) -> Watermark {
    Watermark { text: text.into(), size: 72.0, color: [255, 0, 0], opacity: 1.0, diagonal: false, image: image.map(str::to_string), scale: 0.5, behind }
}

fn shot(doc: &PdfDocument, page: i32) -> (Vec<u8>, usize, usize) {
    let t = eng::render_page(&doc.pages().get(page).unwrap(), 1.0).unwrap();
    (t.rgba, t.width as usize, t.height as usize)
}

/// Couleur du point (part de la largeur, part de la hauteur).
fn at(s: &(Vec<u8>, usize, usize), x: f32, y: f32) -> [u8; 3] {
    let i = ((y * s.2 as f32) as usize * s.1 + (x * s.1 as f32) as usize) * 4;
    [s.0[i], s.0[i + 1], s.0[i + 2]]
}

fn near(a: [u8; 3], b: [u8; 3]) -> bool {
    (0..3).all(|i| a[i].abs_diff(b[i]) <= 6)
}

/// Images du fichier, en objets.
fn images(bytes: &[u8]) -> usize {
    Document::load_mem(bytes).unwrap().objects.values().filter(|o| o.as_stream().is_ok_and(|s| s.dict.get(b"Subtype").is_ok_and(|n| *n == Object::Name(b"Image".to_vec())))).count()
}

#[test]
fn images_and_backgrounds() {
    let Some(src) = common::corpus("01-texte-10p.pdf") else {
        eprintln!("corpus absent : test ignoré");
        return;
    };
    let pdfium = common::pdfium();
    let dir = std::env::temp_dir().join(format!("pdfreader-backdrop-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // Moitié gauche rouge, moitié droite bleue ; image large, à moitié transparente en bas.
    let logo = dir.join("logo-de-test.png");
    image::RgbaImage::from_fn(200, 100, |x, y| image::Rgba([if x < 100 { 255 } else { 0 }, 0, if x < 100 { 0 } else { 255 }, if y < 50 { 255 } else { 0 }])).save(&logo).unwrap();
    let photo = dir.join("photo.jpg");
    image::RgbImage::from_pixel(300, 100, image::Rgb([200, 220, 240])).save(&photo).unwrap();
    let (logo, photo) = (logo.to_str().unwrap().to_string(), photo.to_str().unwrap().to_string());

    let doc = eng::open_typed(&pdfium, &src, None).unwrap();
    eng::pages::rotate(&doc, &[1], 1).unwrap();
    let origin: Vec<_> = (0..3).map(|p| shot(&doc, p)).collect();
    let mut fonts = FontCache::new();

    // --- Filigrane en image, devant : centré, à la moitié de la page, droit même sur la page pivotée. ---
    let c = config(Some(mark("", Some(&logo), false)), None);
    let r = apply(&pdfium, &doc, &mut fonts, &c, "", "").unwrap();
    assert_eq!(r.count, 10);
    let one = r.doc.expect("document réécrit");
    for p in [0, 1] {
        let s = shot(&one, p);
        assert!(near(at(&s, 0.3, 0.49), [255, 0, 0]) && near(at(&s, 0.7, 0.49), [0, 0, 255]), "logo de la page {p}");
        assert_eq!(at(&s, 0.3, 0.51), at(&origin[p as usize], 0.3, 0.51), "bas transparent (page {p})");
        assert_eq!(at(&s, 0.2, 0.49), at(&origin[p as usize], 0.2, 0.49), "à côté du logo (page {p})");
        assert!(eng::pageimages::list(&one.pages().get(p).unwrap(), p).is_empty(), "le filigrane n'est pas une image de la page");
    }
    let saved = one.save_to_bytes().unwrap();
    assert_eq!(images(&saved), 2, "une image et son masque pour les dix pages");
    // Ni le chemin ni le nom du fichier dans le document, même dans le réglage gardé.
    let kept = current(&one).expect("réglage relu");
    assert_eq!(kept.watermark.as_ref().unwrap().image.as_deref(), Some(""));
    assert_eq!(kept, config(Some(mark("", Some(""), false)), None));

    // --- Même image reprise du document, en diagonale, avec un fond en image. ---
    let mut w = kept.watermark.unwrap();
    w.diagonal = true;
    w.behind = true;
    let c = config(Some(w), Some(Background { color: [0, 0, 0], image: Some(photo), opacity: 1.0 }));
    let two = apply(&pdfium, &one, &mut fonts, &c, "", "").unwrap().doc.unwrap();
    for p in [0, 1] {
        let s = shot(&two, p);
        for (x, y) in [(0.005, 0.005), (0.995, 0.005), (0.005, 0.995), (0.995, 0.995)] {
            assert!(near(at(&s, x, y), [200, 220, 240]), "fond au coin {x} {y} (page {p}) : {:?}", at(&s, x, y));
        }
        // En diagonale : la partie rouge en bas à gauche, la bleue en haut à droite.
        let has = |x0: f32, y0: f32, c: [u8; 3]| (0..40).flat_map(|i| (0..40).map(move |j| (i, j))).any(|(i, j)| near(at(&s, x0 + i as f32 * 0.005, y0 + j as f32 * 0.005), c));
        assert!(has(0.3, 0.48, [255, 0, 0]) && has(0.5, 0.35, [0, 0, 255]), "logo en diagonale (page {p})");
    }
    assert_eq!(images(&two.save_to_bytes().unwrap()), 3);

    // --- Fond de couleur et texte derrière la page : le texte d'origine passe devant. ---
    let c = config(Some(mark("PAGE {page} Ω", None, true)), Some(Background { color: [0, 200, 0], image: None, opacity: 0.5 }));
    let three = apply(&pdfium, &two, &mut fonts, &c, "", "").unwrap().doc.unwrap();
    assert_eq!(images(&three.save_to_bytes().unwrap()), 0, "les images remplacées ont quitté le fichier");
    for (p, orig) in origin.iter().enumerate() {
        let s = shot(&three, p as i32);
        assert!(near(at(&s, 0.01, 0.01), [127, 227, 127]), "{:?}", at(&s, 0.01, 0.01));
        // Tout ce qui était noir l'est resté ; le blanc est devenu vert, ou rouge sous le filigrane.
        let (mut black, mut red) = (0, 0);
        for (a, b) in orig.0.as_chunks::<4>().0.iter().zip(s.0.as_chunks::<4>().0) {
            if a[..3] == [0, 0, 0] {
                assert!(b[0] < 8 && b[1] < 8 && b[2] < 8, "texte d'origine recouvert : {b:?}");
                black += 1;
            }
            red += (b[0] > 240 && b[1] < 20 && b[2] < 20) as usize;
        }
        assert!(black > 20 && red > 500, "noir {black}, rouge {red} (page {p})");
        let text: String = eng::text_layer(&three.pages().get(p as i32).unwrap()).unwrap().into_iter().flatten().map(|w| w.t).collect();
        assert!(text.replace(' ', "").contains(&format!("PAGE{}Ω", p + 1)), "{text}");
    }
    assert_eq!(current(&three), Some(c));

    // --- Enregistré, relu, tout retiré : les pages d'origine, au pixel près. ---
    let out = dir.join("fond.pdf");
    eng::save(&three, &out, false).unwrap();
    let back = eng::open_typed(&pdfium, &out, None).unwrap();
    assert_eq!(remove(&back).unwrap(), 20);
    assert!(current(&back).is_none());
    for (p, orig) in origin.iter().enumerate() {
        assert!(shot(&back, p as i32).0 == orig.0, "page {p} rendue à l'origine");
    }
    // Retirée, l'image ne reste pas dans le fichier.
    let one = pdfium.load_pdf_from_byte_vec(saved, None).unwrap();
    assert_eq!(remove(&one).unwrap(), 10);
    let clean = dir.join("sans.pdf");
    eng::save(&one, &clean, false).unwrap();
    assert_eq!(images(&std::fs::read(&clean).unwrap()), 0, "image encore dans le fichier");

    // --- Erreurs : fichier absent, image reprise d'un document qui n'en a pas. ---
    for image in ["Z:\\absent.png", ""] {
        assert!(apply(&pdfium, &back, &mut fonts, &config(Some(mark("", Some(image), false)), None), "", "").is_err());
    }
    drop((doc, one, two, three, back));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Dégradés, motifs et image en ligne gardés ; état graphique laissé ouvert par la page sans effet.
#[test]
fn page_content_is_kept() {
    let pdfium = common::pdfium();
    let mut d = Document::load_mem(&crate::keepcontent::sample()).unwrap();
    let page = d.get_pages()[&1];
    let mut ids = d.get_dictionary(page).unwrap().get(b"Contents").unwrap().as_array().unwrap().clone();
    let open = d.add_object(lopdf::Stream::new(lopdf::Dictionary::new(), b"q 0.5 0 0 0.5 100 100 cm 0 0 10 10 re W n".to_vec()));
    ids.push(open.into());
    d.get_dictionary_mut(page).unwrap().set("Contents", ids);
    let mut bytes = Vec::new();
    d.save_to(&mut bytes).unwrap();
    let doc = pdfium.load_pdf_from_byte_slice(&bytes, None).unwrap();
    let origin = shot(&doc, 0);
    // Fond posé et filigrane devant malgré la découpe restée ouverte.
    let mut fonts = FontCache::new();
    let dir = std::env::temp_dir().join(format!("pdfreader-backdrop2-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let logo = dir.join("vert.png");
    image::RgbImage::from_pixel(10, 10, image::Rgb([0, 255, 0])).save(&logo).unwrap();
    let c = config(Some(mark("", logo.to_str(), false)), Some(Background { color: [250, 240, 230], image: None, opacity: 1.0 }));
    let new = apply(&pdfium, &doc, &mut fonts, &c, "", "").unwrap().doc.unwrap();
    let s = shot(&new, 0);
    assert!(near(at(&s, 0.5, 0.5), [0, 255, 0]) && near(at(&s, 0.01, 0.99), [250, 240, 230]));
    // Le dégradé du haut de la page n'a pas bougé.
    for x in [0.1, 0.2, 0.3, 0.4] {
        assert_eq!(at(&s, x, 0.1), at(&origin, x, 0.1));
    }
    // Deux fois de suite, puis retiré : la page d'origine.
    let again = apply(&pdfium, &new, &mut fonts, &c, "", "").unwrap().doc.unwrap();
    assert!(shot(&again, 0).0 == s.0);
    remove(&again).unwrap();
    assert!(shot(&again, 0).0 == origin.0, "page rendue à l'origine");
    drop((doc, new, again));
    let _ = std::fs::remove_dir_all(&dir);
}
