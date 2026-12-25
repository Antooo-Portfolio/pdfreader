//! Panneau Calques : ce qui est lu, ce qui s'affiche selon les choix, et rien dans le document.

use crate::common;

use lopdf::{Document, Object, dictionary};
use pdfium_render::prelude::*;
use pdfreader_engine as eng;
use pdfreader_engine::layerview::{Choices, Layers, arranged, read};

fn plan() -> Vec<u8> {
    std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/plan.pdf")).unwrap()
}

/// Couleur de la page 1 au point donné (repère du PDF).
fn at(pdfium: &Pdfium, bytes: &[u8], x: usize, y: usize) -> [u8; 3] {
    let d = pdfium.load_pdf_from_byte_slice(bytes, None).unwrap();
    let t = eng::render_page(&d.pages().get(0).unwrap(), 1.0).unwrap();
    let k = ((t.height as usize - 1 - y) * t.width as usize + x) * 4;
    let p = &t.rgba[k..k + 3];
    [p[0], p[1], p[2]]
}

const WHITE: [u8; 3] = [255; 3];
const SOCKET: (usize, usize) = (116, 206);
const SOFA: (usize, usize) = (140, 350);
const WALL_A: (usize, usize) = (340, 480);
const WALL_B: (usize, usize) = (420, 480);
const NOTE: (usize, usize) = (660, 460);
const STAMP: (usize, usize) = (622, 526);

fn index(l: &Layers, name: &str) -> usize {
    l.rows.iter().find(|r| r.name == name).unwrap_or_else(|| panic!("{name} absent")).index.unwrap()
}

#[test]
fn the_tree_is_read() {
    let l = read(&plan()).unwrap().unwrap();
    let rows: Vec<(&str, usize, bool, bool, bool)> = l.rows.iter().map(|r| (r.name.as_str(), r.level, r.index.is_some(), r.initial, r.locked)).collect();
    assert_eq!(
        rows,
        [
            ("Murs", 0, true, true, false),
            ("Cotes", 0, true, true, false),
            ("Électricité", 0, true, true, false),
            ("Prises", 1, true, true, false),
            ("Éclairage", 1, true, true, false),
            ("Meubles", 0, true, false, false),
            ("Variantes", 0, false, true, false),
            ("Cloison d'origine", 1, true, true, false),
            ("Cloison déplacée", 1, true, false, false),
            ("Cartouche", 0, true, true, true),
            ("Mention à l'impression", 0, true, false, false),
            // Rangé nulle part par le document : à la suite.
            ("Remarques du bureau", 0, true, false, false),
        ]
    );
    assert!(l.hidden_notes);
}

#[test]
fn choices_show_on_the_page() {
    let pdfium = common::pdfium();
    let src = plan();
    let l = read(&src).unwrap().unwrap();
    let mut c = Choices::new();
    assert_ne!(at(&pdfium, &src, SOCKET.0, SOCKET.1), WHITE);
    assert_eq!(at(&pdfium, &src, SOFA.0, SOFA.1), WHITE);
    // Rien de choisi : seule l'annotation du calque masqué, que PDFium montre à tort, disparaît.
    assert_ne!(at(&pdfium, &src, NOTE.0, NOTE.1), WHITE);
    let calm = arranged(&src, &l, &c).unwrap().unwrap();
    assert_eq!(at(&pdfium, &calm, NOTE.0, NOTE.1), WHITE);
    assert_ne!(at(&pdfium, &calm, SOCKET.0, SOCKET.1), WHITE);

    l.show(&mut c, index(&l, "Prises"), false);
    l.show(&mut c, index(&l, "Meubles"), true);
    l.show(&mut c, index(&l, "Remarques du bureau"), true);
    let out = arranged(&src, &l, &c).unwrap().unwrap();
    assert_eq!(at(&pdfium, &out, SOCKET.0, SOCKET.1), WHITE);
    assert_ne!(at(&pdfium, &out, SOFA.0, SOFA.1), WHITE);
    assert_ne!(at(&pdfium, &out, NOTE.0, NOTE.1), WHITE);

    // Un calque que son usage cache à l'écran s'affiche quand on le demande.
    let tag = |b: &[u8]| (STAMP.0..STAMP.0 + 130).any(|x| at(&pdfium, b, x, STAMP.1) != WHITE);
    assert!(!tag(&out));
    l.show(&mut c, index(&l, "Mention à l'impression"), true);
    assert!(tag(&arranged(&src, &l, &c).unwrap().unwrap()));

    // Une seule variante à la fois.
    l.show(&mut c, index(&l, "Cloison déplacée"), true);
    let out = arranged(&src, &l, &c).unwrap().unwrap();
    assert_eq!(at(&pdfium, &out, WALL_A.0, WALL_A.1), WHITE);
    assert_ne!(at(&pdfium, &out, WALL_B.0, WALL_B.1), WHITE);

    // Verrouillé : reste affiché quand tout s'éteint.
    l.show_all(&mut c, false);
    let lit: Vec<&str> = l.rows.iter().filter(|r| r.index.is_some_and(|i| l.is_on(&c, i))).map(|r| r.name.as_str()).collect();
    assert_eq!(lit, ["Cartouche"]);
    l.show_all(&mut c, true);
    let off: Vec<&str> = l.rows.iter().filter(|r| r.index.is_some_and(|i| !l.is_on(&c, i))).map(|r| r.name.as_str()).collect();
    assert_eq!(off, ["Cloison déplacée"]);
    // Revenir à l'état du document ne laisse aucun choix.
    for r in &l.rows {
        if let Some(i) = r.index {
            l.show(&mut c, i, r.initial);
        }
    }
    assert!(c.is_empty(), "{c:?}");
}

#[test]
fn print_only_layers_still_print() {
    let pdfium = common::pdfium();
    let src = plan();
    let l = read(&src).unwrap().unwrap();
    let mut c = Choices::new();
    l.show(&mut c, index(&l, "Prises"), false);
    let out = arranged(&src, &l, &c).unwrap().unwrap();
    let ink = |bytes: &[u8]| {
        let d = pdfium.load_pdf_from_byte_slice(bytes, None).unwrap();
        let p = d.pages().get(0).unwrap();
        let t = p.render_with_config(&PdfRenderConfig::new().use_print_quality(true)).unwrap();
        let (w, h) = (t.width() as usize, t.height() as usize);
        let px = t.as_rgba_bytes();
        let dark = |x: usize, y: usize| px[((h - 1 - y) * w + x) * 4 + 1] < 250;
        ((STAMP.0..STAMP.0 + 130).any(|x| dark(x, STAMP.1)), dark(SOCKET.0, SOCKET.1))
    };
    assert_eq!(ink(&src), (true, true));
    assert_eq!(ink(&out), (true, false));
}

/// Réglage de remplacement (/Configs) : le même que celui de PDFium.
#[test]
fn another_configuration_for_the_screen() {
    let pdfium = common::pdfium();
    let mut d = Document::load_mem(&plan()).unwrap();
    let root = d.trailer.get(b"Root").unwrap().as_reference().unwrap();
    let mut oc = d.get_dictionary(root).unwrap().get(b"OCProperties").unwrap().as_dict().unwrap().clone();
    oc.set("Configs", vec![Object::Dictionary(dictionary! {"Name"=>Object::string_literal("x")}), Object::Dictionary(dictionary! {"Intent"=>"View","OFF"=>vec![Object::Reference((13, 0))]})]);
    d.get_dictionary_mut(root).unwrap().set("OCProperties", oc);
    let mut src = Vec::new();
    d.save_to(&mut src).unwrap();
    let l = read(&src).unwrap().unwrap();
    let on = |n: &str| l.rows.iter().find(|r| r.name == n).unwrap().initial;
    assert_eq!((on("Prises"), on("Meubles")), (false, true));
    assert_eq!(at(&pdfium, &src, SOCKET.0, SOCKET.1), WHITE);
    assert_ne!(at(&pdfium, &src, SOFA.0, SOFA.1), WHITE);
    let mut c = Choices::new();
    l.show(&mut c, index(&l, "Prises"), true);
    let out = arranged(&src, &l, &c).unwrap().unwrap();
    assert_ne!(at(&pdfium, &out, SOCKET.0, SOCKET.1), WHITE);
    assert_ne!(at(&pdfium, &out, SOFA.0, SOFA.1), WHITE);
}

#[test]
fn documents_with_and_without_layers() {
    let other = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/scans.pdf")).unwrap();
    assert_eq!(read(&other).unwrap(), None);
    // Les calques ont changé entre-temps : le choix n'est pas appliqué à d'autres.
    let l = read(&plan()).unwrap().unwrap();
    assert!(arranged(&other, &l, &Choices::from([(0, false)])).is_err());
}

/// Durées sur un gros plan (à lancer à la main, version optimisée).
#[test]
#[ignore]
fn big_plan() {
    let pdfium = common::pdfium();
    let mut d = Document::load_mem(&plan()).unwrap();
    let mut noise = 1u32;
    let mut fill = Vec::new();
    for _ in 0..40_000 {
        let data: Vec<u8> = (0..3000).map(|_| { noise = noise.wrapping_mul(1664525).wrapping_add(1013904223); (noise >> 24) as u8 }).collect();
        fill.push(Object::Reference(d.add_object(lopdf::Stream::new(dictionary! {}, data))));
    }
    // Nommés par le catalogue : PDFium n'écrit que ce qui sert.
    let root = d.trailer.get(b"Root").unwrap().as_reference().unwrap();
    d.get_dictionary_mut(root).unwrap().set("Remplissage", fill);
    let mut src = Vec::new();
    d.save_to(&mut src).unwrap();
    let doc = pdfium.load_pdf_from_byte_slice(&src, None).unwrap();
    let time = |what: &str, t: std::time::Instant| println!("{what} : {} ms", t.elapsed().as_millis());
    println!("{} Mo", src.len() >> 20);
    let t = std::time::Instant::now();
    let plain = eng::security::plain_bytes(&doc).unwrap();
    time("copie", t);
    let t = std::time::Instant::now();
    let l = read(&plain).unwrap().unwrap();
    time("lecture", t);
    let t = std::time::Instant::now();
    let out = arranged(&plain, &l, &Choices::from([(3, false)])).unwrap().unwrap();
    time("arrangement", t);
    let t = std::time::Instant::now();
    pdfium.load_pdf_from_byte_vec(out, None).unwrap();
    time("ouverture", t);
}
