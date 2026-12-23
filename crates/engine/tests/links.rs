//! Phase 2, « Liens » : ajouter un lien vers une adresse web ou une page, le modifier, le
//! supprimer ; rectangle juste sur une page pivotée ; adresses refusées (javascript:…) ; un
//! lien n'est lu qu'une fois quand la page porte aussi des commentaires.

use crate::common;

use pdfium_render::prelude::*;
use pdfreader_engine as eng;
use pdfreader_engine::links::{LinkOp, LinkTarget, apply, normalize_uri};
use pdfreader_engine::reading::{LinkAction, page_links};

fn frames(doc: &PdfDocument) -> Vec<eng::Frame> {
    doc.pages().iter().map(|p| eng::Frame::of(&p)).collect()
}

fn links(pdfium: &Pdfium, bytes: &[u8], page: i32) -> Vec<eng::reading::PageLink> {
    let d = pdfium.load_pdf_from_byte_slice(bytes, None).unwrap();
    let p = d.pages().get(page).unwrap();
    page_links(&d, &p)
}

fn close(a: [f32; 4], l: &eng::reading::PageLink) -> bool {
    (a[0] - l.x).abs() < 0.6 && (a[1] - l.y).abs() < 0.6 && (a[2] - l.w).abs() < 0.6 && (a[3] - l.h).abs() < 0.6
}

#[test]
fn links_are_added_changed_and_removed() {
    let Some(text) = common::corpus("01-texte-10p.pdf") else {
        eprintln!("corpus absent : test ignoré");
        return;
    };
    // Adresses.
    assert_eq!(normalize_uri("www.exemple.fr").unwrap(), "https://www.exemple.fr");
    assert_eq!(normalize_uri("contact@exemple.fr").unwrap(), "mailto:contact@exemple.fr");
    assert_eq!(normalize_uri("https://exemple.fr/été").unwrap(), "https://exemple.fr/%C3%A9t%C3%A9");
    for bad in ["javascript:alert(1)", "file:///C:/x", "", "pas une adresse"] {
        assert!(normalize_uri(bad).is_err(), "{bad} accepté");
    }

    let pdfium = common::pdfium();
    let doc = eng::open_typed(&pdfium, &text, None).unwrap();
    let fr = frames(&doc);
    // Des commentaires sur la page : chaque lien ne doit être lu qu'une fois.
    let mut p0 = doc.pages().get(0).unwrap();
    eng::annotations::add_markup(&mut p0, "highlight", &[[100.0, 700.0, 200.0, 712.0]], [255, 230, 0], 1.0, "Test").unwrap();
    eng::annotations::add_note(&mut p0, 400.0, 100.0, "note", [255, 230, 0], "Test").unwrap();
    drop(p0);
    let src = doc.save_to_bytes().unwrap();
    drop(doc);
    assert!(links(&pdfium, &src, 0).is_empty());

    // Lien vers une adresse web.
    let r1 = [100.0, 120.0, 150.0, 18.0];
    let b1 = apply(&src, &LinkOp::Add { page: 0, rect: r1, target: LinkTarget::Uri { uri: "exemple.fr/contact".into() } }, &fr).unwrap();
    let l = links(&pdfium, &b1, 0);
    assert_eq!(l.len(), 1);
    assert!(close(r1, &l[0]), "{:?}", (l[0].x, l[0].y, l[0].w, l[0].h));
    assert!(matches!(&l[0].action, LinkAction::Uri { uri } if uri == "https://exemple.fr/contact"), "{:?}", l[0].action);

    // Lien vers la page 5 (index 4), ouverte depuis son haut.
    let r2 = [100.0, 300.0, 80.0, 14.0];
    let b2 = apply(&b1, &LinkOp::Add { page: 0, rect: r2, target: LinkTarget::Page { page: 4 } }, &fr).unwrap();
    let l = links(&pdfium, &b2, 0);
    assert_eq!(l.len(), 2);
    let g = l.iter().find(|x| close(r2, x)).expect("lien vers la page");
    assert!(matches!(g.action, LinkAction::Goto { page: 4, top } if top.unwrap_or(0.0) < 1.0), "{:?}", g.action);

    // Modifier : l'adresse devient un lien vers la page 3 ; puis supprimer le lien de page.
    let b3 = apply(&b2, &LinkOp::Update { page: 0, rect: r1, target: LinkTarget::Page { page: 2 } }, &fr).unwrap();
    let l = links(&pdfium, &b3, 0);
    assert!(matches!(l.iter().find(|x| close(r1, x)).unwrap().action, LinkAction::Goto { page: 2, .. }));
    let b4 = apply(&b3, &LinkOp::Delete { page: 0, rect: r2 }, &fr).unwrap();
    let l = links(&pdfium, &b4, 0);
    assert_eq!(l.len(), 1);
    assert!(close(r1, &l[0]));
    // Lien introuvable, page ou adresse invalide : refus.
    assert!(apply(&b4, &LinkOp::Delete { page: 0, rect: [10.0, 10.0, 5.0, 5.0] }, &fr).is_err());
    assert!(apply(&b4, &LinkOp::Add { page: 0, rect: r2, target: LinkTarget::Page { page: 99 } }, &fr).is_err());
    assert!(apply(&b4, &LinkOp::Add { page: 0, rect: r2, target: LinkTarget::Uri { uri: "javascript:alert(1)".into() } }, &fr).is_err());
    // Le reste du document ne change pas.
    let (a, b) = (pdfium.load_pdf_from_byte_slice(&src, None).unwrap(), pdfium.load_pdf_from_byte_slice(&b4, None).unwrap());
    assert_eq!(b.pages().len(), 10);
    assert_eq!(eng::render_page(&a.pages().get(3).unwrap(), 1.0).unwrap().rgba, eng::render_page(&b.pages().get(3).unwrap(), 1.0).unwrap().rgba);
    drop((a, b));

    // Page pivotée : le rectangle tracé à l'écran est celui du lien.
    let doc = eng::open_typed(&pdfium, &text, None).unwrap();
    eng::pages::rotate(&doc, &[0], 1).unwrap();
    let fr = frames(&doc);
    let src = doc.save_to_bytes().unwrap();
    drop(doc);
    let r = [200.0, 50.0, 120.0, 30.0];
    let out = apply(&src, &LinkOp::Add { page: 0, rect: r, target: LinkTarget::Page { page: 1 } }, &fr).unwrap();
    let l = links(&pdfium, &out, 0);
    assert_eq!(l.len(), 1);
    assert!(close(r, &l[0]), "page pivotée : {:?}", (l[0].x, l[0].y, l[0].w, l[0].h));
    let out = apply(&out, &LinkOp::Delete { page: 0, rect: r }, &fr).unwrap();
    assert!(links(&pdfium, &out, 0).is_empty());
}
