//! Phase 2, « Détecter les champs » : lignes, cases, cadres, et ce qui n'en est pas.

use std::collections::HashMap;

use lopdf::{Document, Object, Stream, dictionary};
use pdfium_render::prelude::*;
use pdfreader_engine as eng;
use pdfreader_engine::detect::{Found, detect, is_scan};
use pdfreader_engine::fill::{self, Field, FieldInput};
use pdfreader_engine::formedit::{FieldKind, add_found};

use crate::common::{corpus, pdfium};

/// Dessin d'une page de 600 × 800, mesures depuis le haut à gauche.
#[derive(Default, Clone)]
struct Draw(String);

impl Draw {
    fn size(mut self, x: f32, y: f32, size: f32, t: &str) -> Self {
        let t = t.replace('\\', "\\\\").replace('(', "\\(").replace(')', "\\)");
        self.0 += &format!("BT /F {size} Tf {x} {} Td ({t}) Tj ET\n", 800.0 - y);
        self
    }
    fn text(self, x: f32, y: f32, t: &str) -> Self {
        self.size(x, y, 11.0, t)
    }
    fn line(mut self, x0: f32, y0: f32, x1: f32, y1: f32) -> Self {
        self.0 += &format!("{x0} {} m {x1} {} l S\n", 800.0 - y0, 800.0 - y1);
        self
    }
    fn rect(mut self, x: f32, y: f32, w: f32, h: f32, op: &str) -> Self {
        self.0 += &format!("{x} {} {w} {h} re {op}\n", 800.0 - y - h);
        self
    }
    fn circle(mut self, cx: f32, cy: f32, r: f32) -> Self {
        let (cy, k) = (800.0 - cy, r * 0.5523);
        self.0 += &format!("{} {cy} m ", cx + r);
        for [a, b, c, d, e, f] in [[r, k, k, r, 0.0, r], [-k, r, -r, k, -r, 0.0], [-r, -k, -k, -r, 0.0, -r], [k, -r, r, -k, r, 0.0]] {
            self.0 += &format!("{} {} {} {} {} {} c ", cx + a, cy + b, cx + c, cy + d, cx + e, cy + f);
        }
        self.0 += "s\n";
        self
    }
    /// Tableau de colonnes `cols` et de lignes de 20 points.
    fn table(mut self, x: f32, y: f32, cols: &[f32], rows: &[&[&str]]) -> Self {
        for (j, row) in rows.iter().enumerate() {
            let mut at = x;
            for (w, t) in cols.iter().zip(row.iter()) {
                self = self.rect(at, y + j as f32 * 20.0, *w, 20.0, "S");
                if !t.is_empty() {
                    self = self.text(at + 4.0, y + j as f32 * 20.0 + 14.0, t);
                }
                at += w;
            }
        }
        self
    }

    /// PDF d'une page ; `rotate` : pivotée, `crop` : recadrée de 10 points, `wrap` : dessin rangé
    /// dans un objet réutilisable réduit de moitié puis agrandi du double.
    fn pdf(&self, rotate: i64, crop: bool, wrap: bool) -> Vec<u8> {
        let mut d = Document::with_version("1.7");
        let pages = d.new_object_id();
        let font = d.add_object(dictionary! {"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica","Encoding"=>"WinAnsiEncoding"});
        let res = dictionary! {"Font"=>dictionary!{"F"=>font}};
        let (content, res) = if wrap {
            let form = dictionary! {"Type"=>"XObject","Subtype"=>"Form","BBox"=>vec![0.into(),0.into(),600.into(),800.into()],"Matrix"=>vec![Object::Real(0.5),0.into(),0.into(),Object::Real(0.5),0.into(),0.into()],"Resources"=>res};
            let x = d.add_object(Stream::new(form, self.0.clone().into_bytes()));
            ("q 2 0 0 2 0 0 cm /X Do Q".to_string(), dictionary! {"XObject"=>dictionary!{"X"=>x}})
        } else {
            (self.0.clone(), res)
        };
        let content = d.add_object(Stream::new(dictionary! {}, content.into_bytes()));
        let mut p = dictionary! {"Type"=>"Page","Parent"=>pages,"MediaBox"=>vec![0.into(),0.into(),600.into(),800.into()],"Rotate"=>rotate,"Resources"=>res,"Contents"=>content};
        if crop {
            p.set("CropBox", vec![Object::from(10), 10.into(), 590.into(), 790.into()]);
        }
        let pg = d.add_object(p);
        d.objects.insert(pages, Object::Dictionary(dictionary! {"Type"=>"Pages","Count"=>1,"Kids"=>vec![pg.into()]}));
        let cat = d.add_object(dictionary! {"Type"=>"Catalog","Pages"=>pages});
        d.trailer.set("Root", cat);
        let mut b = Vec::new();
        d.save_to(&mut b).unwrap();
        b
    }

    fn found(&self) -> Vec<Found> {
        look(&self.pdf(0, false, false))
    }
}

/// Prend le moteur le temps de la lecture : ne pas appeler en le tenant déjà.
fn look(pdf: &[u8]) -> Vec<Found> {
    let pdfium = pdfium();
    let doc = pdfium.load_pdf_from_byte_slice(pdf, None).unwrap();
    let page = doc.pages().get(0).unwrap();
    detect(&page, &[])
}

fn names(f: &[Found]) -> Vec<(FieldKind, &str)> {
    f.iter().map(|f| (f.field, f.label.as_str())).collect()
}

fn near(a: [f32; 4], b: [f32; 4]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() <= 1.5)
}

use FieldKind::{Checkbox, Radio, Signature, Text};

fn lines() -> Draw {
    Draw::default()
        .text(50.0, 100.0, "Nom :")
        .line(85.0, 102.0, 280.0, 102.0)
        .text(50.0, 130.0, "Ville ..............................")
        .text(50.0, 160.0, "Fait le ___/___/______ par ____________")
        .rect(50.0, 190.0, 10.0, 10.0, "S")
        .text(66.0, 199.0, "Present")
}

#[test]
fn lines_dots_and_underscores() {
    let f = lines().found();
    assert_eq!(names(&f), [(Text, "Nom"), (Text, "Ville"), (Text, "Fait le"), (Text, "par"), (Checkbox, "Present")], "{f:#?}");
    assert!(near(f[0].rect, [85.0, 84.0, 195.0, 18.0]), "{:?}", f[0]);
    // La date ne fait qu'un champ ; les cases gardent leur taille exacte.
    assert!(f[2].rect[2] > 60.0 && near(f[4].rect, [50.0, 190.0, 10.0, 10.0]), "{f:#?}");
}

#[test]
fn several_lines_and_captions() {
    let f = Draw::default()
        .text(50.0, 100.0, "Remarques :")
        .line(50.0, 124.0, 550.0, 124.0)
        .line(50.0, 146.0, 550.0, 146.0)
        .line(50.0, 168.0, 550.0, 168.0)
        .line(60.0, 260.0, 220.0, 260.0)
        .size(128.0, 271.0, 9.0, "Date")
        .line(330.0, 260.0, 520.0, 260.0)
        .size(400.0, 271.0, 9.0, "Signature")
        .text(50.0, 330.0, "Telephone")
        .line(50.0, 356.0, 250.0, 356.0)
        .found();
    assert_eq!(names(&f), [(Text, "Remarques"), (Text, "Remarques"), (Text, "Remarques"), (Text, "Date"), (Signature, "Signature"), (Text, "Telephone")], "{f:#?}");
}

#[test]
fn boxes_and_combs() {
    let mut d = Draw::default().text(50.0, 80.0, "Employeur").rect(50.0, 88.0, 240.0, 22.0, "S").text(50.0, 140.0, "Motif :").rect(50.0, 148.0, 490.0, 82.0, "S").text(50.0, 262.0, "Code");
    for i in 0..8 {
        d = d.rect(130.0 + i as f32 * 15.0, 250.0, 15.0, 17.0, "S");
    }
    let f = d.size(53.0, 299.0, 7.0, "NOM DE FAMILLE").rect(50.0, 290.0, 165.0, 34.0, "S").size(218.0, 299.0, 7.0, "PRENOM").rect(215.0, 290.0, 165.0, 34.0, "S").found();
    assert_eq!(names(&f), [(Text, "Employeur"), (Text, "Motif"), (Text, "Code"), (Text, "NOM DE FAMILLE"), (Text, "PRENOM")], "{f:#?}");
    assert_eq!(f.iter().map(|f| (f.multiline, f.comb)).collect::<Vec<_>>(), [(false, 0), (true, 0), (false, 8), (false, 0), (false, 0)]);
    // Sous le petit libellé, sans le recouvrir.
    assert!(f[3].rect[1] >= 299.0 && f[3].rect[1] + f[3].rect[3] <= 324.0, "{:?}", f[3]);
}

#[test]
fn tables_to_fill_and_tables_of_data() {
    let f = Draw::default().table(50.0, 100.0, &[150.0, 80.0, 80.0], &[&["Article", "Nombre", "Prix"], &["Papier", "", ""], &["Encre", "", ""]]).found();
    assert_eq!(names(&f), [(Text, "Papier – Nombre"), (Text, "Papier – Prix"), (Text, "Encre – Nombre"), (Text, "Encre – Prix")], "{f:#?}");
    let bill = Draw::default().table(50.0, 100.0, &[150.0, 80.0, 80.0], &[&["Article", "Nombre", "Prix"], &["Papier", "10", "42"], &["Encre", "2", "36"], &["Total", "", "78"]]).found();
    assert!(bill.is_empty(), "{bill:#?}");
}

/// Formulaire administratif : chaque case porte son petit libellé, une seule est sans texte.
#[test]
fn labelled_cells_are_not_data() {
    let mut d = Draw::default();
    for i in 0..12 {
        let (x, y) = (50.0 + (i % 3) as f32 * 160.0, 100.0 + (i / 3) as f32 * 34.0);
        d = d.rect(x, y, 160.0, 34.0, "S");
        if i != 7 {
            d = d.size(x + 3.0, y + 9.0, 7.0, &format!("RUBRIQUE {}", (b'A' + i as u8) as char));
        }
    }
    let f = d.found();
    assert_eq!(f.len(), 12, "{f:#?}");
    assert_eq!((f[0].label.as_str(), f[11].label.as_str()), ("RUBRIQUE A", "RUBRIQUE L"));
}

#[test]
fn radios_in_rows_columns_and_grids() {
    let mut d = Draw::default().text(50.0, 100.0, "Paiement :").circle(125.0, 96.0, 5.0).text(135.0, 100.0, "Carte").circle(205.0, 96.0, 5.0).text(215.0, 100.0, "Especes");
    d = d.text(50.0, 140.0, "Votre avis ?");
    for (i, t) in ["Bon", "Moyen", "Mauvais"].iter().enumerate() {
        let y = 160.0 + i as f32 * 18.0;
        d = d.circle(65.0, y - 4.0, 5.0).text(76.0, y, t);
    }
    for i in 0..3 {
        d = d.text(257.0 + i as f32 * 40.0, 260.0, &(i + 1).to_string());
    }
    for (j, t) in ["Accueil", "Delais"].iter().enumerate() {
        let y = 280.0 + j as f32 * 20.0;
        d = d.text(65.0, y, t);
        for i in 0..3 {
            d = d.circle(260.0 + i as f32 * 40.0, y - 4.0, 5.0);
        }
    }
    let f = d.found();
    assert!(f.len() == 11 && f.iter().all(|f| f.field == Radio), "{f:#?}");
    let groups: Vec<_> = f.iter().map(|f| (f.question.as_str(), f.label.as_str())).collect();
    assert_eq!(groups[..5], [("Paiement", "Carte"), ("Paiement", "Especes"), ("Votre avis ?", "Bon"), ("Votre avis ?", "Moyen"), ("Votre avis ?", "Mauvais")]);
    assert_eq!(groups[5..], [("Accueil", "1"), ("Accueil", "2"), ("Accueil", "3"), ("Delais", "1"), ("Delais", "2"), ("Delais", "3")]);
    let g = |i: usize| f[i].group.unwrap();
    assert!(g(0) == g(1) && g(2) == g(4) && g(5) == g(7) && g(8) == g(10) && g(0) != g(2) && g(5) != g(8));
}

/// Rien de tout cela n'est à remplir.
#[test]
fn ordinary_pages_give_nothing() {
    let mut d = Draw::default().size(50.0, 60.0, 14.0, "Titre souligne").line(50.0, 62.0, 145.0, 62.0).text(50.0, 90.0, "Un mot souligne dans une phrase.").line(68.0, 91.5, 88.0, 91.5).line(50.0, 110.0, 550.0, 110.0);
    for (i, (t, n)) in [("Introduction", "1"), ("Methode", "4"), ("Annexe", "iv")].iter().enumerate() {
        d = d.text(50.0, 130.0 + i as f32 * 16.0, &format!("{t} {} {n}", ".".repeat(80)));
    }
    // Graphique : quadrillage et courbe.
    for i in 0..6 {
        d = d.line(80.0, 250.0 + i as f32 * 20.0, 380.0, 250.0 + i as f32 * 20.0).text(55.0, 254.0 + i as f32 * 20.0, "10");
    }
    for i in 0..7 {
        d = d.line(80.0 + i as f32 * 50.0, 250.0, 80.0 + i as f32 * 50.0, 350.0);
    }
    d = d.line(80.0, 340.0, 200.0, 270.0).line(200.0, 270.0, 380.0, 300.0);
    d = d.rect(50.0, 400.0, 300.0, 45.0, "S").text(60.0, 418.0, "Ce cadre contient seulement").text(60.0, 434.0, "un avertissement.").rect(20.0, 20.0, 560.0, 760.0, "S");
    d = d.line(50.0, 700.0, 150.0, 700.0).size(50.0, 710.0, 8.0, "1 Note de bas de page assez longue pour depasser le trait.");
    let f = d.found();
    assert!(f.is_empty(), "{f:#?}");
}

/// Un quadrillage très serré (plan, papier millimétré) ne bloque pas le moteur.
#[test]
fn dense_drawings_stay_fast() {
    let mut d = Draw::default();
    for i in 0..1400 {
        let v = 5.0 + i as f32 * 0.4;
        d = d.line(5.0, v * 1.3, 595.0, v * 1.3).line(v, 5.0, v, 795.0);
    }
    // Lignes à remplir par centaines, chacune avec son libellé.
    let mut many = Draw::default();
    for i in 0..260 {
        for j in 0..6 {
            let (x, y) = (10.0 + j as f32 * 95.0, 12.0 + i as f32 * 3.0);
            many = many.size(x, y, 2.0, "ab").line(x + 5.0, y, x + 80.0, y).rect(x + 84.0, y - 2.0, 2.0, 2.0, "S");
        }
    }
    for d in [d, many] {
        let pdf = d.pdf(0, false, false);
        let t = std::time::Instant::now();
        assert!(look(&pdf).is_empty());
        assert!(t.elapsed().as_secs() < 10, "{:?}", t.elapsed());
        println!("{:?}", t.elapsed());
    }
}

fn bases() -> HashMap<FieldKind, String> {
    HashMap::from([(Text, "Texte".into()), (Checkbox, "Case".into()), (Radio, "Choix".into()), (Signature, "Signature".into())])
}

/// Repère et crée, comme l'application.
fn create<'a>(pdfium: &'a Pdfium, pdf: &[u8]) -> (PdfDocument<'a>, Vec<(i32, Vec<i32>)>) {
    let doc = pdfium.load_pdf_from_byte_slice(pdf, None).unwrap();
    let mut pages = Vec::new();
    for i in 0..doc.pages().len() {
        let p = doc.pages().get(i).unwrap();
        let busy: Vec<_> = fill::fields(&doc, &p, i).iter().map(|f| f.rect).collect();
        let f = detect(&p, &busy);
        if !f.is_empty() {
            pages.push((i, eng::Frame::of(&p), f));
        }
    }
    let (bytes, added) = add_found(pdf, &pages, &bases(), "Option").unwrap();
    (pdfium.load_pdf_from_byte_vec(bytes, None).unwrap(), added)
}

fn fields(doc: &PdfDocument, page: i32) -> Vec<Field> {
    fill::fields(doc, &doc.pages().get(page).unwrap(), page)
}

/// Page pivotée, recadrée, dessin dans un objet réutilisable : mêmes champs, au même endroit.
#[test]
fn turned_cropped_and_nested_pages() {
    let d = lines();
    let plain = d.found();
    for (rotate, crop, wrap) in [(0, true, false), (0, false, true), (0, true, true)] {
        let f = look(&d.pdf(rotate, crop, wrap));
        let off = if crop { 10.0 } else { 0.0 };
        assert_eq!(names(&f), names(&plain), "{rotate} {crop} {wrap}");
        for (a, b) in f.iter().zip(&plain) {
            assert!(near(a.rect, [b.rect[0] - off, b.rect[1] - off, b.rect[2], b.rect[3]]), "{a:?} {b:?}");
        }
    }
    // Page pivotée : le texte y est écrit couché, donc droit à l'écran.
    let mut turned = Draw("0 1 -1 0 600 0 cm\n".into());
    turned.0 += "BT /F 11 Tf 50 500 Td (Nom :) Tj ET 85 498 m 280 498 l S 50 440 12 12 re S BT /F 11 Tf 68 442 Td (Present) Tj ET\n";
    let pdf = turned.pdf(90, true, false);
    let f = look(&pdf);
    assert_eq!(names(&f), [(Text, "Nom"), (Checkbox, "Present")], "{f:#?}");
    let pdfium = pdfium();
    let (doc, _) = create(&pdfium, &pdf);
    let made = fields(&doc, 0);
    assert!(made.iter().zip(&f).all(|(m, f)| near(m.rect, f.rect)), "{:?}\n{f:?}", made.iter().map(|m| m.rect).collect::<Vec<_>>());
}

#[test]
fn found_fields_can_be_filled() {
    let Some(path) = corpus("15-formulaire-a-plat.pdf") else { return };
    let pdfium = pdfium();
    let pdf = std::fs::read(path).unwrap();
    let (doc, added) = create(&pdfium, &pdf);
    assert_eq!(added.iter().map(|(p, l)| (*p, l.len())).collect::<Vec<_>>(), [(1, 8), (2, 2)]);
    assert!(fields(&doc, 0).is_empty());
    let f = fields(&doc, 1);
    assert_eq!(f.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["Nom", "Ville", "Oui", "Non", "Paiement", "Paiement", "Code client", "Signature"]);
    assert_eq!(f.iter().map(|f| f.index).collect::<Vec<_>>(), added[0].1);
    let page = doc.pages().get(1).unwrap();
    fill::set_field(&doc, &page, f[0].index, &FieldInput::Text { value: "Durand".into() }).unwrap();
    fill::set_field(&doc, &page, f[6].index, &FieldInput::Text { value: "12345678".into() }).unwrap();
    fill::set_field(&doc, &page, f[2].index, &FieldInput::Checked { checked: true }).unwrap();
    fill::set_field(&doc, &page, f[5].index, &FieldInput::Checked { checked: true }).unwrap();
    drop(page);
    let again = pdfium.load_pdf_from_byte_vec(doc.save_to_bytes().unwrap(), None).unwrap();
    let g = fields(&again, 1);
    assert_eq!((g[0].value.as_str(), g[6].value.as_str()), ("Durand", "12345678"));
    assert_eq!(g.iter().map(|f| f.checked).collect::<Vec<_>>(), [false, false, true, false, false, true, false, false]);
    // Relancer ne crée rien de plus.
    for i in 0..again.pages().len() {
        let p = again.pages().get(i).unwrap();
        let busy: Vec<_> = fill::fields(&again, &p, i).iter().map(|f| f.rect).collect();
        assert!(detect(&p, &busy).is_empty(), "page {i}");
    }
}

/// Deux libellés identiques, et un nom déjà pris : les noms restent uniques.
#[test]
fn names_stay_unique() {
    let d = Draw::default().text(50.0, 100.0, "M. Nom :").line(100.0, 102.0, 280.0, 102.0).text(50.0, 140.0, "M. Nom :").line(100.0, 142.0, 280.0, 142.0).rect(50.0, 180.0, 10.0, 10.0, "S").circle(55.0, 225.0, 5.0);
    let pdfium = pdfium();
    let (doc, _) = create(&pdfium, &d.pdf(0, false, false));
    assert_eq!(fields(&doc, 0).iter().map(|f| f.name.clone()).collect::<Vec<_>>(), ["M Nom", "M Nom 2", "Case 1", "Choix 1"]);
}

#[test]
fn scans_are_recognized() {
    let (Some(scan), Some(text)) = (corpus("06-scan-sans-texte.pdf"), corpus("01-texte-10p.pdf")) else { return };
    let pdfium = pdfium();
    let is = |p: &std::path::Path| {
        let d = pdfium.load_pdf_from_byte_vec(std::fs::read(p).unwrap(), None).unwrap();
        is_scan(&d.pages().get(0).unwrap())
    };
    assert!(is(&scan) && !is(&text));
}
