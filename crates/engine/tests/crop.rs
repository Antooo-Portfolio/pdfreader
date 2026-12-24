//! Phase 2, « Rogner les pages ».

use crate::common::pdfium;
use lopdf::{Document, Object, Stream, dictionary};
use pdfium_render::prelude::*;
use pdfreader_engine as eng;
use pdfreader_engine::crop::{crop, edges};

/// Pages de 600 × 800 : « HAUT » en haut à gauche, « BAS » en bas à droite. `rotate` par page ;
/// `inherited` : dimensions héritées de l'arbre des pages, décalées de l'origine.
fn sample(rotate: &[i64], inherited: bool) -> Vec<u8> {
    let mut d = Document::with_version("1.7");
    let tree = d.new_object_id();
    let font = d.add_object(dictionary! {"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica"});
    let (ox, oy) = if inherited { (50, 100) } else { (0, 0) };
    let media: Object = vec![ox.into(), oy.into(), (ox + 600).into(), (oy + 800).into()].into();
    let kids: Vec<Object> = rotate
        .iter()
        .map(|r| {
            let c = format!("BT /F 20 Tf {} {} Td (HAUT) Tj ET BT /F 20 Tf {} {} Td (BAS) Tj ET", ox + 60, oy + 700, ox + 480, oy + 90);
            let c = d.add_object(Stream::new(dictionary! {}, c.into_bytes()));
            let mut page = dictionary! {"Type"=>"Page","Parent"=>tree,"Contents"=>c,"Rotate"=>*r,"Resources"=>dictionary!{"Font"=>dictionary!{"F"=>font}}};
            if !inherited {
                page.set("MediaBox", media.clone());
            }
            d.add_object(page).into()
        })
        .collect();
    let mut t = dictionary! {"Type"=>"Pages","Count"=>kids.len() as i64,"Kids"=>kids};
    if inherited {
        t.set("MediaBox", media);
    }
    d.objects.insert(tree, Object::Dictionary(t));
    let cat = d.add_object(dictionary! {"Type"=>"Catalog","Pages"=>tree});
    d.trailer.set("Root", cat);
    let mut b = Vec::new();
    d.save_to(&mut b).unwrap();
    b
}

fn size(doc: &PdfDocument, p: i32) -> [i32; 2] {
    let page = doc.pages().get(p).unwrap();
    [page.width().value.round() as i32, page.height().value.round() as i32]
}

fn words(doc: &PdfDocument, p: i32) -> String {
    eng::text_layer(&doc.pages().get(p).unwrap()).unwrap().into_iter().flatten().map(|w| w.t.trim().to_string()).collect::<Vec<_>>().join(" ")
}

#[test]
fn margins_follow_what_is_seen() {
    let pdfium = pdfium();
    for inherited in [false, true] {
        let doc = pdfium.load_pdf_from_byte_vec(sample(&[0, 90, 180, 270], inherited), None).unwrap();
        for p in 0..4 {
            let whole = size(&doc, p);
            assert_eq!(crop(&doc, &[p], None).unwrap_err().to_string(), "not_cropped");
            assert_eq!(size(&doc, p), whole);
            let m = edges(&doc, p).unwrap().unwrap();
            // Rogner tous les bords vides laisse le contenu entier, collé aux bords.
            crop(&doc, &[p], Some(m)).unwrap();
            let now = edges(&doc, p).unwrap().unwrap();
            assert!(now.iter().all(|v| *v <= 2.0), "page {p} : {now:?}");
            let got = size(&doc, p);
            assert!((got[0] as f32 - (whole[0] as f32 - m[0] - m[2])).abs() < 2.0 && (got[1] as f32 - (whole[1] as f32 - m[1] - m[3])).abs() < 2.0, "{got:?}");
            assert!(words(&doc, p).contains("HAUT") && words(&doc, p).contains("BAS"));
            // Rogner de nouveau part de la partie visible ; rétablir rend la page entière.
            crop(&doc, &[p], Some([10.0, 20.0, 30.0, 40.0])).unwrap();
            assert_eq!(size(&doc, p), [got[0] - 40, got[1] - 60]);
            crop(&doc, &[p], None).unwrap();
            assert_eq!(size(&doc, p), whole);
            let after = edges(&doc, p).unwrap().unwrap();
            assert_eq!(after.map(f32::round), m.map(f32::round));
        }
    }
}

#[test]
fn hidden_text_is_not_offered() {
    let pdfium = pdfium();
    let doc = pdfium.load_pdf_from_byte_vec(sample(&[0, 90], false), None).unwrap();
    // Moitié haute de la première page : « BAS » n'est plus visible.
    crop(&doc, &[0], Some([0.0, 0.0, 0.0, 400.0])).unwrap();
    assert_eq!(words(&doc, 0), "HAUT");
    assert!(words(&doc, 1).contains("BAS"));
    let hits = eng::search(&doc, 0, 2, "BAS", false, false).unwrap();
    assert_eq!(hits.pages.iter().filter(|h| !h.hits.is_empty()).map(|h| h.page).collect::<Vec<_>>(), [1]);
    let found = eng::navigation::search_snippets(&doc, 0, 2, "BAS", false, false, 0).unwrap();
    assert_eq!(found.hits.iter().map(|h| h.page).collect::<Vec<_>>(), [1]);
    // Le caviardage, lui, doit savoir que le texte masqué est toujours dans le fichier.
    let first = eng::search(&doc, 0, 1, "BAS", false, false).unwrap();
    assert_eq!((first.pages[0].hits.len(), first.pages[0].hidden.len()), (0, 1));
    let [x, y, w, h] = first.pages[0].hidden[0][0];
    let area = [x - 0.5, 400.0 - (y + h) - 0.5, x + w + 0.5, 400.0 - y + 0.5];
    let (gone, report) = eng::redact::apply(&pdfium, &doc.save_to_bytes().unwrap(), &[(0, vec![area])], [0, 0, 0]).unwrap();
    assert!(report.chars > 0, "{report:?}");
    let gone = pdfium.load_pdf_from_byte_vec(gone, None).unwrap();
    crop(&gone, &[0], None).unwrap();
    assert_eq!(words(&gone, 0), "HAUT");
    // L'extrait autour d'un mot visible ne montre pas le texte masqué, l'export en texte non plus.
    let found = eng::navigation::search_snippets(&doc, 0, 1, "HAUT", false, false, 0).unwrap();
    assert_eq!((found.hits[0].before.as_str(), found.hits[0].after.as_str()), ("", ""));
    assert_eq!(eng::export::text(&doc, &[0]).unwrap(), "HAUT\r\n");
    let whole = eng::export::text(&doc, &[1]).unwrap();
    assert!(whole.contains("HAUT") && whole.contains("BAS"), "{whole:?}");
    let mut word = eng::word::Export::new();
    word.page(&doc, 0).unwrap();
    let target = std::env::temp_dir().join(format!("pdfreader-rogne-{}.docx", std::process::id()));
    let report = word.finish("rogné", &target).unwrap();
    std::fs::remove_file(&target).unwrap();
    assert_eq!(report.chars, 4, "{report:?}");
}

#[test]
fn bad_margins_change_nothing() {
    let pdfium = pdfium();
    let doc = pdfium.load_pdf_from_byte_vec(sample(&[0, 90], false), None).unwrap();
    // 700 points de large restent possibles sur la page couchée (800), pas sur la première (600).
    let err = crop(&doc, &[0, 1], Some([350.0, 0.0, 350.0, 0.0])).unwrap_err().to_string();
    assert_eq!(err, "crop_small 1");
    assert!(crop(&doc, &[0], Some([-5.0, 0.0, 0.0, 0.0])).is_err());
    assert!(crop(&doc, &[7], None).is_err());
    assert_eq!((size(&doc, 0), size(&doc, 1)), ([600, 800], [800, 600]));
}

#[test]
fn crop_survives_saving_and_empty_pages_have_no_edges() {
    let pdfium = pdfium();
    let doc = pdfium.load_pdf_from_byte_vec(sample(&[0], true), None).unwrap();
    crop(&doc, &[0], Some([30.0, 40.0, 50.0, 60.0])).unwrap();
    let back = pdfium.load_pdf_from_byte_vec(doc.save_to_bytes().unwrap(), None).unwrap();
    assert_eq!(size(&back, 0), [520, 700]);
    crop(&back, &[0], None).unwrap();
    assert_eq!(size(&back, 0), [600, 800]);
    eng::pages::insert_blank(&back, 1, 300.0, 400.0).unwrap();
    assert_eq!(edges(&back, 1).unwrap(), None);
}

/// Page de largeur non entière (A4 exact) : les quatre bords blancs sont vus, sur chaque page.
#[test]
fn the_four_blank_edges_of_an_a4_page() {
    let Some(p) = crate::common::corpus("01-texte-10p.pdf") else { return };
    let pdfium = pdfium();
    let doc = pdfium.load_pdf_from_byte_vec(std::fs::read(p).unwrap(), None).unwrap();
    for i in 0..doc.pages().len() {
        let e = edges(&doc, i).unwrap().unwrap();
        assert!(e.iter().all(|v| (30.0..120.0).contains(v)), "page {i} : {e:?}");
    }
}

/// Un lien hors du cadre recouvrirait la page voisine à l'écran.
#[test]
fn hidden_links_are_not_offered() {
    let pdfium = pdfium();
    let link = |y: f32| eng::links::LinkOp::Add { page: 0, rect: [60.0, y, 80.0, 20.0], target: eng::links::LinkTarget::Uri { uri: "https://exemple.fr/".into() } };
    let mut file = sample(&[0], false);
    for y in [50.0, 700.0] {
        file = eng::links::apply(&file, &link(y), &[eng::Frame::plain(600.0, 800.0)]).unwrap();
    }
    let doc = pdfium.load_pdf_from_byte_vec(file, None).unwrap();
    let count = |doc: &PdfDocument| eng::page_links(doc, &doc.pages().get(0).unwrap()).len();
    assert_eq!(count(&doc), 2);
    crop(&doc, &[0], Some([0.0, 0.0, 0.0, 400.0])).unwrap();
    assert_eq!(count(&doc), 1);
    crop(&doc, &[0], None).unwrap();
    assert_eq!(count(&doc), 2);
}
