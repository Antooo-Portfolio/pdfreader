//! Une image caviardée quitte le fichier, où que ses ressources soient rangées (héritées de l'arbre
//! des pages, ou par référence).
use crate::common;
use lopdf::{Document, Object, Stream, dictionary};
use pdfreader_engine as eng;

fn page(inherited: bool, by_ref: bool) -> Vec<u8> {
    let mut d = Document::with_version("1.5");
    let pages = d.new_object_id();
    let img = d.add_object(Stream::new(dictionary! {"Type"=>"XObject","Subtype"=>"Image","Width"=>4,"Height"=>1,"ColorSpace"=>"DeviceRGB","BitsPerComponent"=>8}, b"SECRETPIXELS".to_vec()));
    let c = d.add_object(Stream::new(dictionary! {}, b"q /Im gs 100 0 0 100 100 600 cm /Im Do Q".to_vec()));
    let mut x = Object::Dictionary(dictionary! {"Im"=>img});
    if by_ref { x = Object::Reference(d.add_object(x)); }
    // Un réglage graphique du même nom, encore employé, ne la retient pas.
    let res = dictionary! {"XObject"=>x,"ExtGState"=>dictionary!{"Im"=>dictionary!{"ca"=>1}}};
    let mut pg = dictionary! {"Type"=>"Page","Parent"=>pages,"MediaBox"=>vec![0.into(),0.into(),600.into(),800.into()],"Contents"=>c};
    let mut tree = dictionary! {"Type"=>"Pages","Count"=>1};
    if inherited { tree.set("Resources", res); } else { pg.set("Resources", res); }
    let pg = d.add_object(pg);
    tree.set("Kids", vec![pg.into()]);
    d.objects.insert(pages, Object::Dictionary(tree));
    let cat = d.add_object(dictionary! {"Type"=>"Catalog","Pages"=>pages});
    d.trailer.set("Root", cat);
    let mut b = Vec::new();
    d.save_to(&mut b).unwrap();
    b
}

#[test]
fn redacted_image_leaves_the_file() {
    let pdfium = common::pdfium();
    for (inherited, by_ref) in [(false, false), (true, false), (false, true)] {
        let (out, rep) = eng::redact::apply(&pdfium, &page(inherited, by_ref), &[(0, vec![[90.0, 590.0, 210.0, 710.0]])], [0, 0, 0]).unwrap();
        let out = eng::redact::purge(&out).unwrap();
        let left = Document::load_mem(&out).unwrap().objects.values().any(|o| matches!(o, Object::Stream(s) if s.decompressed_content().unwrap_or_else(|_| s.content.clone()).windows(12).any(|w| w == b"SECRETPIXELS")));
        assert!(!left);
        println!("héritées {inherited}, par référence {by_ref} : images {} ; original encore dans le fichier : {left}", rep.images);
    }
}

/// Texte de remplacement (dans le contenu, rangé à part, ou dans l'arbre de structure) : il part avec
/// le texte caviardé ; celui du texte voisin reste.
#[test]
fn alternate_text_is_redacted_too() {
    let pdfium = common::pdfium();
    let mut d = Document::with_version("1.7");
    let pages = d.new_object_id();
    let root = d.new_object_id();
    let font = d.add_object(dictionary! {"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica"});
    let c = d.add_object(Stream::new(dictionary! {}, b"BT /F1 20 Tf 100 600 Td /Span <</MCID 0 /ActualText (SECRETUN)>> BDC (aaaa) Tj EMC 0 -100 Td /P /Pr BDC (bbbb) Tj EMC 0 -100 Td /P <</MCID 2>> BDC (cccc) Tj EMC 0 -100 Td /Span <</MCID 3 /ActualText (GARDE)>> BDC (dddd) Tj EMC ET".to_vec()));
    let props = d.add_object(dictionary! {"MCID"=>1,"ActualText"=>Object::string_literal("SECRETDEUX")});
    let pg = d.add_object(dictionary! {"Type"=>"Page","Parent"=>pages,"MediaBox"=>vec![0.into(),0.into(),600.into(),800.into()],"Contents"=>c,"StructParents"=>0,
        "Resources"=>dictionary!{"Font"=>dictionary!{"F1"=>font},"Properties"=>dictionary!{"Pr"=>props}}});
    let el = d.add_object(dictionary! {"Type"=>"StructElem","S"=>"P","P"=>root,"Pg"=>pg,"K"=>2,"ActualText"=>Object::string_literal("SECRETTROIS")});
    let kept = d.add_object(dictionary! {"Type"=>"StructElem","S"=>"P","P"=>root,"Pg"=>pg,"K"=>3,"Alt"=>Object::string_literal("AUSSI")});
    d.objects.insert(root, Object::Dictionary(dictionary! {"Type"=>"StructTreeRoot","K"=>vec![el.into(), kept.into()]}));
    d.objects.insert(pages, Object::Dictionary(dictionary! {"Type"=>"Pages","Count"=>1,"Kids"=>vec![pg.into()]}));
    let cat = d.add_object(dictionary! {"Type"=>"Catalog","Pages"=>pages,"StructTreeRoot"=>root});
    d.trailer.set("Root", cat);
    let mut b = Vec::new();
    d.save_to(&mut b).unwrap();
    // Une seule lettre sous une petite zone : elle part, même si un texte de remplacement couvre le bloc.
    let (small, rep) = eng::redact::apply(&pdfium, &b, &[(0, vec![[100.0, 595.0, 105.0, 620.0]])], [0, 0, 0]).unwrap();
    assert_eq!(rep.chars, 1);
    let left = Document::load_mem(&eng::redact::purge(&small).unwrap()).unwrap().objects.values().any(|o| matches!(o, Object::Stream(s) if s.decompressed_content().unwrap_or_else(|_| s.content.clone()).windows(4).any(|w| w == b"aaaa" || w == b"SECR")));
    assert!(!left);
    let rects = [600.0, 500.0, 400.0].map(|y| [95.0, y - 6.0, 200.0, y + 20.0]).to_vec();
    let (out, rep) = eng::redact::apply(&pdfium, &b, &[(0, rects)], [0, 0, 0]).unwrap();
    assert_eq!(rep.chars, 12);
    let out = Document::load_mem(&eng::redact::purge(&out).unwrap()).unwrap();
    let mut all = Vec::new();
    for o in out.objects.values() {
        all.extend(format!("{o:?}").into_bytes());
        if let Object::Stream(s) = o {
            all.extend(s.decompressed_content().unwrap_or_else(|_| s.content.clone()));
        }
    }
    let has = |w: &str| all.windows(w.len()).any(|x| x == w.as_bytes());
    for w in ["SECRETUN", "SECRETDEUX", "SECRETTROIS"] {
        let hex: String = w.bytes().map(|b| format!("{b:02X}")).collect();
        assert!(!has(w) && !has(&hex), "« {w} » encore dans le fichier");
    }
    assert!(has("GARDE") && has("AUSSI"), "les descriptions du texte gardé restent");
}
