//! Phase 2, « Numéroter les pages ».

use crate::common::pdfium;
use lopdf::{Document, Object, dictionary};
use pdfium_render::prelude::*;
use pdfreader_engine as eng;
use pdfreader_engine::labels::{Numbering, Style, follow, number, sections, shown};

fn pages(n: i64, labels: Option<Object>) -> Vec<u8> {
    let mut d = Document::with_version("1.7");
    let tree = d.new_object_id();
    let kids: Vec<Object> = (0..n).map(|_| d.add_object(dictionary! {"Type"=>"Page","Parent"=>tree,"MediaBox"=>vec![0.into(),0.into(),300.into(),400.into()]}).into()).collect();
    d.objects.insert(tree, dictionary! {"Type"=>"Pages","Count"=>n,"Kids"=>kids}.into());
    let mut c = dictionary! {"Type"=>"Catalog","Pages"=>tree};
    if let Some(l) = labels {
        c.set("PageLabels", l);
    }
    let c = d.add_object(c);
    d.trailer.set("Root", c);
    let mut b = Vec::new();
    d.save_to(&mut b).unwrap();
    b
}

fn seen(p: &Pdfium, b: &[u8]) -> String {
    shown(&p.load_pdf_from_byte_slice(b, None).unwrap()).map_or("aucun".into(), |l| l.join(" "))
}

fn ask(pages: std::ops::Range<i32>, style: Style, prefix: &str, first: i64, restart: bool) -> Numbering {
    Numbering { pages: pages.collect(), style, prefix: prefix.into(), first, restart }
}

#[test]
fn cover_pages_in_roman_then_numbers() {
    let p = pdfium();
    let b = pages(8, None);
    assert_eq!(seen(&p, &b), "aucun");
    let b = number(&b, Some(&ask(0..3, Style::RomanLower, "", 1, true))).unwrap();
    assert_eq!(seen(&p, &b), "i ii iii 1 2 3 4 5");
    // Une annexe à la fin ; ce qui précède ne bouge pas.
    let b = number(&b, Some(&ask(6..8, Style::LettersUpper, "Annexe ", 2, true))).unwrap();
    assert_eq!(seen(&p, &b), "i ii iii 1 2 3 Annexe B Annexe C");
    // Renuméroter le milieu s'arrête à la suite suivante.
    let b = number(&b, Some(&ask(3..4, Style::Decimal, "é-", 9, true))).unwrap();
    assert_eq!(seen(&p, &b), "i ii iii é-9 1 2 Annexe B Annexe C");
    let b = number(&b, None).unwrap();
    assert_eq!(seen(&p, &b), "aucun");
    // Sans « repartir », les pages suivantes gardent leur rang.
    let b = number(&b, Some(&ask(0..2, Style::None, "Couverture", 1, false))).unwrap();
    assert_eq!(seen(&p, &b), "Couverture Couverture 3 4 5 6 7 8");
}

#[test]
fn numbers_follow_the_pages() {
    let p = pdfium();
    let start = number(&pages(7, None), Some(&ask(0..3, Style::RomanLower, "", 1, true))).unwrap();
    let before = sections(&start).unwrap();
    let after = |run: &dyn Fn(&PdfDocument) -> eng::pages::PageMap| {
        let doc = p.load_pdf_from_byte_vec(start.clone(), None).unwrap();
        let map = run(&doc);
        seen(&p, &follow(&doc.save_to_bytes().unwrap(), &before, &map).unwrap())
    };
    assert_eq!(after(&|d| eng::pages::delete(d, &[1]).unwrap()), "i ii 1 2 3 4");
    assert_eq!(after(&|d| eng::pages::insert_blank(d, 0, 300.0, 400.0).unwrap()), "i ii iii iv 1 2 3 4");
    assert_eq!(after(&|d| eng::pages::insert_blank(d, 5, 300.0, 400.0).unwrap()), "i ii iii 1 2 3 4 5");
    // Une page déplacée emporte sa numérotation.
    assert_eq!(after(&|d| eng::pages::move_pages(d, &[0], 7).unwrap()), "i ii 1 2 3 4 iii");
    assert_eq!(after(&|d| eng::pages::delete(d, &[0, 1, 2]).unwrap()), "aucun");
}

#[test]
fn trees_of_other_programs_and_bad_requests() {
    let p = pdfium();
    // Arbre en deux niveaux, première suite plus loin que la première page.
    let low: Object = dictionary! {"Limits"=>vec![2.into(),2.into()],"Nums"=>vec![2.into(), dictionary!{"S"=>"R","St"=>4}.into()]}.into();
    let high: Object = dictionary! {"Limits"=>vec![4.into(),4.into()],"Nums"=>vec![4.into(), dictionary!{"P"=>Object::string_literal("Z")}.into()]}.into();
    let b = pages(6, Some(dictionary! {"Kids"=>vec![low, high]}.into()));
    let b = number(&b, Some(&ask(5..6, Style::Decimal, "", 1, false))).unwrap();
    assert_eq!(seen(&p, &b), "1 2 IV V Z 1");
    assert!(number(&b, Some(&ask(5..7, Style::Decimal, "", 1, false))).is_err());
    assert!(number(&b, Some(&ask(0..0, Style::Decimal, "", 1, false))).is_err());
    assert!(number(&b, Some(&ask(0..1, Style::RomanLower, "", 0, false))).is_err());
    assert!(number(&b, Some(&ask(0..1, Style::RomanLower, "", 1_000_000, false))).is_err());
}
