//! Calques masqués retirés du fichier : texte, tracés, images, groupes, annotations et champs qui ne
//! s'affichent pas disparaissent, l'aspect des pages ne change pas et les calques visibles restent.

use crate::common;

use lopdf::{Dictionary, Document, Object, Stream, dictionary};
use pdfium_render::prelude::*;
use pdfreader_engine as eng;
use pdfreader_engine::layers::remove_hidden;

fn image(rgb: [u8; 3]) -> Stream {
    Stream::new(dictionary! {"Type"=>"XObject","Subtype"=>"Image","Width"=>1,"Height"=>1,"ColorSpace"=>"DeviceRGB","BitsPerComponent"=>8}, rgb.to_vec())
}

fn form(res: Dictionary, content: &[u8]) -> Stream {
    Stream::new(dictionary! {"Type"=>"XObject","Subtype"=>"Form","BBox"=>vec![0.into(),0.into(),600.into(),800.into()],"Resources"=>res}, content.to_vec())
}

/// Deux pages qui partagent leurs ressources. Calques : Plan (visible), Interne (masqué), Etude (masqué
/// par l'usage à l'écran) ; `base_off` : tout est masqué sauf Plan.
fn sample(base_off: bool) -> Vec<u8> {
    let mut d = Document::with_version("1.5");
    let pages = d.new_object_id();
    let ocg = |d: &mut Document, name: &str| d.add_object(dictionary! {"Type"=>"OCG","Name"=>Object::string_literal(name)});
    let plan = ocg(&mut d, "Plan");
    let interne = ocg(&mut d, "CalqueInterne");
    let etude = d.add_object(dictionary! {"Type"=>"OCG","Name"=>Object::string_literal("CalqueEtude"),"Usage"=>dictionary!{"View"=>dictionary!{"ViewState"=>"OFF"}}});
    // Combinaisons : masquée ; visible parce qu'un calque est masqué ; expression masquée.
    let both = d.add_object(dictionary! {"Type"=>"OCMD","OCGs"=>vec![plan.into(), interne.into()],"P"=>"AllOn"});
    let any_off = d.add_object(dictionary! {"Type"=>"OCMD","OCGs"=>vec![plan.into(), interne.into()],"P"=>"AnyOff"});
    let expr = d.add_object(dictionary! {"Type"=>"OCMD","VE"=>vec!["And".into(), plan.into(), Object::Array(vec!["Not".into(), plan.into()])]});
    let font = d.add_object(dictionary! {"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica","Encoding"=>"WinAnsiEncoding"});
    let fonts = dictionary! {"F1"=>font};
    let seen = d.add_object(image([10, 200, 10]));
    let only_hidden = d.add_object(image([1, 2, 3]));
    let nested = d.add_object(image([4, 5, 6]));
    let mut whole = image([7, 8, 9]);
    whole.dict.set("OC", Object::Reference(interne));
    let whole = d.add_object(whole);
    let mut secret_form = form(dictionary! {"Font"=>fonts.clone(),"XObject"=>dictionary!{"N"=>nested}}, b"q 50 0 0 50 0 0 cm /N Do Q BT /F1 12 Tf 60 10 Td (GroupeCache) Tj ET");
    secret_form.dict.set("OC", Object::Reference(etude));
    let secret_form = d.add_object(secret_form);
    let mixed = d.add_object(form(
        dictionary! {"Font"=>fonts.clone(),"Properties"=>dictionary!{"H"=>interne}},
        b"BT /F1 12 Tf 40 300 Td (Avant) Tj /OC /H BDC (DansGroupe) Tj EMC (Apres) Tj ET /OC /H BDC 1 0 0 rg 40 320 30 10 re f EMC 0 0 1 rg 80 320 30 10 re f",
    ));
    let resources = d.add_object(dictionary! {
        "Font"=>fonts,
        "XObject"=>dictionary!{"Seen"=>seen,"Only"=>only_hidden,"Whole"=>whole,"Secret"=>secret_form,"Mixed"=>mixed},
        "Properties"=>dictionary!{"P"=>plan,"H"=>interne,"E"=>etude,"B"=>both,"A"=>any_off,"X"=>expr},
    });
    let one = b"BT /F1 14 Tf 50 700 Td (Debut) Tj /OC /H BDC (SECRET1) Tj /Span <</ActualText (SECRET2)>> BDC EMC EMC (Suite) Tj ET\n\
        /OC /P BDC 0 0.6 0 rg 50 600 100 40 re f BT /F1 14 Tf 50 580 Td (Visible) Tj ET EMC\n\
        /OC /H BDC 0.9 0 0 rg 200 600 100 40 re f q 40 0 0 40 320 600 cm /Only Do Q 2 w 200 500 m 300 550 l S EMC\n\
        /OC /B BDC BT /F1 14 Tf 50 540 Td (SECRET3) Tj ET EMC /OC /A BDC BT /F1 14 Tf 50 520 Td (Combine) Tj ET EMC\n\
        /OC /X BDC BT /F1 14 Tf 50 500 Td (SECRET4) Tj ET EMC /OC /E BDC BT /F1 14 Tf 50 480 Td (SECRET5) Tj ET EMC\n\
        /OC /H BDC q 1 0 0 1 0 0 cm 100 100 50 50 re W n EMC 0 0 0.8 rg 90 90 100 100 re f /OC /H BDC Q EMC\n\
        q 40 0 0 40 400 600 cm /Seen Do Q q 40 0 0 40 450 600 cm /Whole Do Q q 1 0 0 1 300 200 cm /Secret Do Q /Mixed Do"
        .to_vec();
    let c1 = d.add_object(Stream::new(dictionary! {}, one));
    let c2 = d.add_object(Stream::new(dictionary! {}, b"q 1 0 0 1 100 100 cm /Mixed Do Q q 40 0 0 40 400 600 cm /Seen Do Q".to_vec()));
    let note = d.add_object(dictionary! {"Type"=>"Annot","Subtype"=>"Square","Rect"=>vec![300.into(),300.into(),340.into(),340.into()],"Contents"=>Object::string_literal("NoteCachee"),"OC"=>interne});
    let popup = d.add_object(dictionary! {"Type"=>"Annot","Subtype"=>"Popup","Rect"=>vec![350.into(),300.into(),400.into(),340.into()],"Parent"=>note});
    let shown = d.add_object(dictionary! {"Type"=>"Annot","Subtype"=>"Square","Rect"=>vec![300.into(),400.into(),340.into(),440.into()],"Contents"=>Object::string_literal("NoteVisible"),"OC"=>plan});
    let field = d.new_object_id();
    let widget = d.add_object(dictionary! {"Type"=>"Annot","Subtype"=>"Widget","Parent"=>field,"Rect"=>vec![400.into(),300.into(),500.into(),320.into()],"OC"=>interne});
    d.objects.insert(field, Object::Dictionary(dictionary! {"FT"=>"Tx","T"=>Object::string_literal("champ"),"V"=>Object::string_literal("ValeurCachee"),"Kids"=>vec![widget.into()]}));
    let mut kids = Vec::new();
    for (c, annots) in [(c1, vec![note.into(), popup.into(), shown.into(), widget.into()]), (c2, vec![])] {
        kids.push(d.add_object(dictionary! {"Type"=>"Page","Parent"=>pages,"MediaBox"=>vec![0.into(),0.into(),600.into(),800.into()],"Contents"=>c,"Resources"=>resources,"Annots"=>annots}).into());
    }
    d.objects.insert(pages, Object::Dictionary(dictionary! {"Type"=>"Pages","Kids"=>kids,"Count"=>2}));
    let mut config = dictionary! {"Name"=>Object::string_literal("Reglage"),"Order"=>vec![plan.into(), interne.into(), Object::Array(vec![etude.into()])]};
    if base_off {
        config.set("BaseState", "OFF");
        config.set("ON", vec![plan.into()]);
    } else {
        config.set("OFF", vec![interne.into()]);
    }
    let cat = d.add_object(dictionary! {
        "Type"=>"Catalog","Pages"=>pages,
        "OCProperties"=>dictionary!{"OCGs"=>vec![plan.into(), interne.into(), etude.into()],"D"=>config},
        "AcroForm"=>dictionary!{"Fields"=>vec![field.into()]},
    });
    d.trailer.set("Root", cat);
    let mut bytes = Vec::new();
    d.save_to(&mut bytes).unwrap();
    bytes
}

fn pixels(pdfium: &Pdfium, bytes: &[u8]) -> Vec<Vec<u8>> {
    let d = pdfium.load_pdf_from_byte_slice(bytes, None).unwrap();
    d.pages().iter().map(|p| eng::render_page(&p, 1.0).unwrap().rgba).collect()
}

/// Tout ce que contient le fichier, flux décompressés.
fn unpacked(bytes: &[u8]) -> String {
    let d = Document::load_mem(bytes).unwrap();
    d.objects
        .values()
        .map(|o| match o {
            Object::Stream(s) => format!("{:?} {}\n", s.dict, String::from_utf8_lossy(&s.decompressed_content().unwrap_or_else(|_| s.content.clone()))),
            Object::Dictionary(d) => d.iter().map(|(k, v)| format!("{} {} ", String::from_utf8_lossy(k), v.as_str().map(|s| String::from_utf8_lossy(s).into_owned()).unwrap_or_else(|_| format!("{v:?}")))).collect(),
            o => format!("{o:?}\n"),
        })
        .collect()
}

#[test]
fn hidden_layers_leave_the_file() {
    let pdfium = common::pdfium();
    for base_off in [false, true] {
        let src = sample(base_off);
        let before = pixels(&pdfium, &src);
        let (out, n) = remove_hidden(&pdfium, src).unwrap();
        assert_eq!(n, 2);
        let after = pixels(&pdfium, &out);
        assert_eq!(after.len(), 2, "pages");
        for (i, (a, b)) in before.iter().zip(&after).enumerate() {
            assert!(a.chunks(4).any(|p| p != [255, 255, 255, 255]), "page {i} vide");
            // Un texte repositionné peut bouger d'une fraction de pixel : seuls les écarts nets comptent.
            // PDFium montre à tort les annotations d'un calque masqué : leur zone est laissée de côté.
            let annotation = |k: usize| i == 0 && (300..=500).contains(&(k % 600)) && (460..=500).contains(&(k / 600));
            let off = a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0).enumerate().filter(|(k, (a, b))| !annotation(*k) && (0..3).any(|c| a[c].abs_diff(b[c]) > 24)).count();
            assert_eq!(off, 0, "aspect de la page {i} changé (réglage {base_off})");
        }
        let all = unpacked(&out);
        for gone in ["SECRET", "CalqueInterne", "CalqueEtude", "GroupeCache", "DansGroupe", "NoteCachee", "ValeurCachee"] {
            assert!(!all.contains(gone), "{gone} encore dans le fichier");
        }
        for kept in ["Debut", "Suite", "Visible", "Combine", "Avant", "Apres", "NoteVisible", "Plan"] {
            assert!(all.contains(kept), "{kept} a disparu");
        }
        let d = Document::load_mem(&out).unwrap();
        let images: Vec<Vec<u8>> = d.objects.values().filter_map(|o| o.as_stream().ok()).filter(|s| s.dict.has(b"Width")).map(|s| s.decompressed_content().unwrap_or_else(|_| s.content.clone())).collect();
        assert_eq!(images, [vec![10, 200, 10]], "seule l'image visible reste");
        // Un document déjà nettoyé n'est plus touché.
        let (again, n) = remove_hidden(&pdfium, out.clone()).unwrap();
        assert!(n == 0 && again == out);
        // Texte lu par PDFium : le même qu'à l'écran.
        let p = pdfium.load_pdf_from_byte_slice(&out, None).unwrap();
        let text: String = eng::text_layer(&p.pages().get(0).unwrap()).unwrap().into_iter().flatten().map(|w| w.t).collect();
        assert!(text.contains("Debut") && text.contains("Suite") && !text.contains("SECRET"), "{text}");
    }
}

#[test]
fn documents_without_hidden_layers_are_untouched() {
    let pdfium = common::pdfium();
    let src = crate::keepcontent::sample();
    let (out, n) = remove_hidden(&pdfium, src.clone()).unwrap();
    assert!(n == 0 && out == src);
}
