//! Phase 2, « Images de la page » : ajouter, déplacer, redimensionner, pivoter, remplacer et
//! supprimer. Le reste de la page (dégradé, image en ligne, texte, découpes) ne change pas.

use crate::common;

use lopdf::{Document, Object, Stream, dictionary};
use pdfium_render::prelude::*;
use pdfreader_engine as eng;
use pdfreader_engine::pageimages::{ImageOp, PageImage, apply, list, nearest};

const W: usize = 600;
const H: usize = 800;

/// Page de 600 × 800 : image rognée, image en ligne, groupe d'une image, dégradé, texte, et une image
/// qui partage une découpe avec un carré gris.
fn sample(rotate: i64) -> Vec<u8> {
    let mut d = Document::with_version("1.5");
    let pages = d.new_object_id();
    let mut image = |rgb: [u8; 3]| d.add_object(Stream::new(dictionary! {"Type"=>"XObject","Subtype"=>"Image","Width"=>2,"Height"=>1,"ColorSpace"=>"DeviceRGB","BitsPerComponent"=>8}, [rgb, rgb].concat()));
    let (red, green, blue) = (image([255, 0, 0]), image([0, 200, 0]), image([0, 0, 255]));
    let form = d.add_object(Stream::new(
        dictionary! {"Type"=>"XObject","Subtype"=>"Form","BBox"=>vec![0.into(),0.into(),1.into(),1.into()],"Resources"=>dictionary!{"XObject"=>dictionary!{"In"=>blue}}},
        b"q 1 0 0 1 0 0 cm /In Do Q".to_vec(),
    ));
    let f = d.add_object(dictionary! {"FunctionType"=>2,"Domain"=>vec![0.into(),1.into()],"C0"=>vec![1.into(),0.into(),0.into()],"C1"=>vec![0.into(),0.into(),1.into()],"N"=>1});
    let sh = d.add_object(dictionary! {"ShadingType"=>2,"ColorSpace"=>"DeviceRGB","Coords"=>vec![50.into(),0.into(),150.into(),0.into()],"Function"=>f,"Extend"=>vec![true.into(),true.into()]});
    let font = d.add_object(dictionary! {"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica"});
    let content = b"q 200 200 50 50 re W n 100 0 0 100 180 180 cm /Red Do Q\n\
        q 50 50 100 40 re W n /Sh0 sh Q\n\
        q 60 0 0 60 300 300 cm BI /W 2 /H 1 /CS /RGB /BPC 8 /F /AHx ID ff00ffff00ff> EI Q\n\
        q 80 0 0 40 400 500 cm /Grp Do Q\n\
        q 30 400 200 100 re W n 0.5 g 30 400 60 60 re f q 40 0 0 40 100 410 cm /Green Do Q Q\n\
        BT /F1 12 Tf 72 700 Td (Bonjour) Tj ET\n1 0 0 1 3 3 cm"
        .to_vec();
    let c = d.add_object(Stream::new(dictionary! {}, content));
    let page = d.add_object(dictionary! {"Type"=>"Page","Parent"=>pages,"MediaBox"=>vec![0.into(),0.into(),600.into(),800.into()],"Rotate"=>rotate,"Contents"=>c});
    let resources = dictionary! {"XObject"=>dictionary!{"Red"=>red,"Green"=>green,"Grp"=>form},"Shading"=>dictionary!{"Sh0"=>sh},"Font"=>dictionary!{"F1"=>font}};
    d.objects.insert(pages, Object::Dictionary(dictionary! {"Type"=>"Pages","Kids"=>vec![page.into()],"Count"=>1,"Resources"=>resources}));
    let cat = d.add_object(dictionary! {"Type"=>"Catalog","Pages"=>pages});
    d.trailer.set("Root", cat);
    let mut bytes = Vec::new();
    d.save_to(&mut bytes).unwrap();
    bytes
}

struct Shot {
    images: Vec<PageImage>,
    rgba: Vec<u8>,
    width: usize,
    text: String,
}

impl Shot {
    /// Couleur au point (x, y) depuis le haut de la page affichée.
    fn at(&self, x: usize, y: usize) -> [u8; 3] {
        let i = (y * self.width + x) * 4;
        [self.rgba[i], self.rgba[i + 1], self.rgba[i + 2]]
    }
}

fn shot(pdfium: &Pdfium, bytes: &[u8]) -> Shot {
    let d = pdfium.load_pdf_from_byte_slice(bytes, None).unwrap();
    let p = d.pages().get(0).unwrap();
    let t = eng::render_page(&p, 1.0).unwrap();
    let width = eng::Frame::of(&p).width().round() as usize;
    Shot { images: list(&p, 0), rgba: t.rgba, width, text: p.text().unwrap().all() }
}

fn run(pdfium: &Pdfium, bytes: &[u8], op: &ImageOp) -> anyhow::Result<(Vec<u8>, Option<usize>)> {
    let d = pdfium.load_pdf_from_byte_slice(bytes, None).unwrap();
    let p = d.pages().get(0).unwrap();
    let (out, m) = apply(bytes, 0, &eng::Frame::of(&p), &list(&p, 0), op)?;
    let s = shot(pdfium, &out);
    Ok((out, m.and_then(|m| nearest(&s.images, &m))))
}

fn same(a: [f32; 4], b: [f32; 4]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.6)
}

/// Fichiers image de test : JPEG 40 × 20 (gauche rouge, droite bleue), PNG à moitié transparent.
fn files() -> (std::path::PathBuf, std::path::PathBuf, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("pdfreader-pageimages-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let j = image::RgbImage::from_fn(40, 20, |x, _| image::Rgb(if x < 20 { [220, 0, 0] } else { [0, 0, 220] }));
    let p = image::RgbaImage::from_fn(30, 30, |x, _| image::Rgba([0, 160, 0, if x < 15 { 255 } else { 0 }]));
    j.save(dir.join("a.jpg")).unwrap();
    p.save(dir.join("b.png")).unwrap();
    std::fs::write(dir.join("c.png"), b"pas une image").unwrap();
    (dir.join("a.jpg"), dir.join("b.png"), dir.join("c.png"))
}

#[test]
fn page_images_are_edited_in_place() {
    let pdfium = common::pdfium();
    let src = sample(0);
    let base = shot(&pdfium, &src);
    let rects: Vec<[f32; 4]> = base.images.iter().map(|i| i.rect).collect();
    eprintln!("{rects:?}");
    // Rouge (rognée), en ligne, groupe, verte.
    assert_eq!(rects.len(), 4);
    let want = [[200.0, 550.0, 50.0, 50.0], [300.0, 440.0, 60.0, 60.0], [400.0, 260.0, 80.0, 40.0], [100.0, 350.0, 40.0, 40.0]];
    for (r, w) in rects.iter().zip(want) {
        assert!(same(*r, w), "{r:?} / {w:?}");
    }
    assert!(base.images[2].key.group && base.images[2].pixels == [2, 1]);
    const RED: [u8; 3] = [255, 0, 0];
    const WHITE: [u8; 3] = [255, 255, 255];
    let key = |i: usize| base.images[i].key.clone();
    /* Le dégradé, le carré gris et le texte ne bougent jamais. */
    let intact = |s: &Shot| {
        for (x, y) in [(60, 730), (140, 730), (40, 390)] {
            assert_eq!(s.at(x, y), base.at(x, y), "({x}, {y})");
        }
        assert!(s.text.contains("Bonjour"));
    };

    // --- Déplacer et agrandir l'image rognée : son cadre suit. ---
    let (out, sel) = run(&pdfium, &src, &ImageOp::Place { image: key(0), rect: [400.0, 600.0, 100.0, 80.0] }).unwrap();
    let s = shot(&pdfium, &out);
    assert_eq!(sel, Some(0));
    assert!(same(s.images[0].rect, [400.0, 600.0, 100.0, 80.0]), "{:?}", s.images[0].rect);
    assert_eq!((s.at(220, 570), s.at(410, 610), s.at(495, 675), s.at(510, 640), s.at(450, 690)), (WHITE, RED, RED, WHITE, WHITE));
    intact(&s);
    assert_eq!(s.at(320, 470), base.at(320, 470), "image en ligne");
    // Une seconde fois, depuis le fichier obtenu : retour à la place de départ, même aspect.
    let k = s.images[0].key.clone();
    let (back, _) = run(&pdfium, &out, &ImageOp::Place { image: k, rect: rects[0] }).unwrap();
    let diff = shot(&pdfium, &back).rgba.iter().zip(&base.rgba).filter(|(a, b)| a.abs_diff(**b) > 8).count();
    assert!(diff < 40, "{diff} octets différents après l'aller-retour");

    // --- Image en ligne et groupe. ---
    for (i, color) in [(1, [255, 0, 255]), (2, [0, 0, 255])] {
        let (out, sel) = run(&pdfium, &src, &ImageOp::Place { image: key(i), rect: [30.0, 20.0, 50.0, 30.0] }).unwrap();
        let s = shot(&pdfium, &out);
        assert!(same(s.images[sel.unwrap()].rect, [30.0, 20.0, 50.0, 30.0]));
        assert_eq!(s.at(50, 35), color);
        assert_eq!(s.at(rects[i][0] as usize + 20, rects[i][1] as usize + 20), WHITE);
        intact(&s);
    }

    // --- Image d'un bloc découpé avec un autre dessin : elle en sort sans être coupée. ---
    let (out, sel) = run(&pdfium, &src, &ImageOp::Place { image: key(3), rect: [500.0, 100.0, 60.0, 60.0] }).unwrap();
    let s = shot(&pdfium, &out);
    assert!(same(s.images[sel.unwrap()].rect, [500.0, 100.0, 60.0, 60.0]), "{:?}", s.images);
    assert_eq!((s.at(530, 130), s.at(120, 370)), ([0, 200, 0], WHITE));
    intact(&s);

    // --- Pivoter : un quart de tour autour du centre. ---
    let (out, sel) = run(&pdfium, &src, &ImageOp::Rotate { image: key(2), quarters: 1 }).unwrap();
    let s = shot(&pdfium, &out);
    assert!(same(s.images[sel.unwrap()].rect, [420.0, 240.0, 40.0, 80.0]), "{:?}", s.images[sel.unwrap()].rect);
    intact(&s);

    // --- Ajouter. ---
    let (jpg, png, bad) = files();
    let (out, sel) = run(&pdfium, &src, &ImageOp::Add { path: jpg.clone(), x: 300.0, y: 100.0 }).unwrap();
    let s = shot(&pdfium, &out);
    assert_eq!((s.images.len(), sel), (5, Some(4)));
    // 40 × 20 pixels à 96 ppp : 30 × 15 points ; malgré la matrice laissée en fin de page.
    assert!(same(s.images[4].rect, [285.0, 92.5, 30.0, 15.0]), "{:?}", s.images[4].rect);
    assert!(s.at(290, 100)[0] > 180 && s.at(310, 100)[2] > 180);
    intact(&s);
    assert!(out.windows(2).any(|w| w == [0xFF, 0xD8]), "JPEG intégré tel quel");
    // Pivotée d'un quart horaire : la gauche (rouge) passe en haut.
    let (r, sel) = run(&pdfium, &out, &ImageOp::Rotate { image: s.images[4].key.clone(), quarters: 1 }).unwrap();
    let t = shot(&pdfium, &r);
    assert!(same(t.images[sel.unwrap()].rect, [292.5, 85.0, 15.0, 30.0]));
    assert!(t.at(300, 90)[0] > 180 && t.at(300, 110)[2] > 180);

    // --- Remplacer : même cadre, proportions gardées, transparence. ---
    let (out, sel) = run(&pdfium, &src, &ImageOp::Replace { image: key(2), path: png.clone() }).unwrap();
    let s = shot(&pdfium, &out);
    assert_eq!((s.images.len(), sel), (4, Some(2)));
    assert!(same(s.images[2].rect, [420.0, 260.0, 40.0, 40.0]), "{:?}", s.images[2].rect);
    assert_eq!((s.at(430, 280), s.at(450, 280), s.at(405, 280)), ([0, 160, 0], WHITE, WHITE));
    intact(&s);

    // --- Supprimer : l'image disparaît aussi du fichier. ---
    let (out, _) = run(&pdfium, &src, &ImageOp::Delete { image: key(0) }).unwrap();
    let s = shot(&pdfium, &out);
    assert_eq!((s.images.len(), s.at(220, 570)), (3, WHITE));
    intact(&s);
    // (Ses ressources venaient de l'arbre des pages, sans autre page pour les employer : elles y
    // restent ; après une première modification, la page a les siennes.)
    let k = s.images.iter().find(|i| same(i.rect, rects[3])).unwrap().key.clone();
    let (out, _) = run(&pdfium, &out, &ImageOp::Delete { image: k }).unwrap();
    assert_eq!(shot(&pdfium, &out).images.len(), 2);

    // --- Refus. ---
    let err = |op: ImageOp| run(&pdfium, &src, &op).unwrap_err().to_string();
    assert_eq!(err(ImageOp::Add { path: bad, x: 0.0, y: 0.0 }), "bad_image");
    let mut wrong = key(0);
    wrong.matrix[4] += 5.0;
    assert_eq!(err(ImageOp::Delete { image: wrong }), "stale");
    assert_eq!(err(ImageOp::Place { image: key(0), rect: [0.0, 0.0, 0.0, 10.0] }), "bad_rect");

    // --- Page pivotée : ce qui est tracé à l'écran est ce qu'on obtient, image droite. ---
    for rotate in [90, 180, 270] {
        let src = sample(rotate);
        let s = shot(&pdfium, &src);
        assert_eq!(s.images.len(), 4);
        let (out, sel) = run(&pdfium, &src, &ImageOp::Place { image: s.images[0].key.clone(), rect: [100.0, 300.0, 60.0, 90.0] }).unwrap();
        let t = shot(&pdfium, &out);
        assert!(same(t.images[sel.unwrap()].rect, [100.0, 300.0, 60.0, 90.0]), "{rotate} : {:?}", t.images[0].rect);
        assert_eq!(t.at(130, 340), RED);
        let (out, sel) = run(&pdfium, &src, &ImageOp::Add { path: jpg.clone(), x: 300.0, y: 100.0 }).unwrap();
        let t = shot(&pdfium, &out);
        assert!(same(t.images[sel.unwrap()].rect, [285.0, 92.5, 30.0, 15.0]), "{rotate}");
        assert!(t.at(290, 100)[0] > 180 && t.at(310, 100)[2] > 180, "{rotate} : image de travers");
    }
    let _ = (W, H);
    let _ = std::fs::remove_dir_all(jpg.parent().unwrap());
}

#[test]
fn a_scanned_page_can_be_replaced() {
    let (Some(scan), Some(vector)) = (common::corpus("06-scan-sans-texte.pdf"), common::corpus("04-vectoriel-transparence.pdf")) else {
        eprintln!("corpus absent : test ignoré");
        return;
    };
    let pdfium = common::pdfium();
    let bytes = std::fs::read(&scan).unwrap();
    let s = shot(&pdfium, &bytes);
    assert_eq!(s.images.len(), 1, "{:?}", s.images);
    let (out, _) = run(&pdfium, &bytes, &ImageOp::Delete { image: s.images[0].key.clone() }).unwrap();
    assert!(shot(&pdfium, &out).images.is_empty());
    assert!(out.len() < bytes.len(), "l'image reste dans le fichier : {} → {}", bytes.len(), out.len());
    // Page vectorielle avec transparence : ajouter puis supprimer rend exactement la même page.
    let dir = std::env::temp_dir().join(format!("pdfreader-image2-{}.png", std::process::id()));
    image::RgbImage::from_pixel(50, 50, image::Rgb([10, 20, 30])).save(&dir).unwrap();
    let bytes = std::fs::read(&vector).unwrap();
    let before = shot(&pdfium, &bytes);
    let (out, sel) = run(&pdfium, &bytes, &ImageOp::Add { path: dir.clone(), x: 200.0, y: 200.0 }).unwrap();
    let mid = shot(&pdfium, &out);
    assert_ne!(mid.rgba, before.rgba);
    let (out, _) = run(&pdfium, &out, &ImageOp::Delete { image: mid.images[sel.unwrap()].key.clone() }).unwrap();
    assert_eq!(shot(&pdfium, &out).rgba, before.rgba);
    let _ = std::fs::remove_file(dir);
}
