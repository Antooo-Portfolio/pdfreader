//! Phase 2, « Modifier le texte » : ce qui accompagne un paragraphe remis en page. Soulignements, liens et
//! surlignages restent sous leurs mots ; ce qui suit descend s'il le faut ; document protégé.

use crate::common;
use crate::paragraph::{changed, find, list, pdf, pixels};

use lopdf::{Document, Object, dictionary};
use pdfium_render::prelude::*;
use pdfreader_engine as eng;
use pdfreader_engine::paragraph::{Source, reflow, reflow_in};

fn link(rect: [i32; 4], uri: &str) -> Object {
    dictionary! {"Type"=>"Annot","Subtype"=>"Link","Rect"=>rect.map(Object::from).to_vec(),"Border"=>vec![0.into(),0.into(),0.into()],"A"=>dictionary!{"S"=>"URI","URI"=>Object::string_literal(uri)}}.into()
}

fn mark(rect: [i32; 4]) -> Object {
    let [l, b, r, t] = rect;
    dictionary! {"Type"=>"Annot","Subtype"=>"Highlight","Rect"=>rect.map(Object::from).to_vec(),"C"=>vec![1.into(),1.into(),0.into()],"QuadPoints"=>[l, t, r, t, l, b, r, b].map(Object::from).to_vec()}.into()
}

/// Annotations de la page : type et cadre arrondi [gauche, bas, droite, haut].
fn annots(bytes: &[u8]) -> Vec<(String, [i32; 4])> {
    let d = Document::load_mem(bytes).unwrap();
    let list = d.get_page_annotations(d.get_pages()[&1]).unwrap();
    list.iter()
        .map(|a| {
            let r: Vec<i32> = a.get(b"Rect").unwrap().as_array().unwrap().iter().map(|v| v.as_float().unwrap().round() as i32).collect();
            (String::from_utf8_lossy(a.get(b"Subtype").unwrap().as_name().unwrap()).into_owned(), r.try_into().unwrap())
        })
        .collect()
}

/// Traits de la page (gauche, bas, droite, haut), arrondis.
fn lines(pdfium: &Pdfium, bytes: &[u8]) -> Vec<[i32; 4]> {
    let d = pdfium.load_pdf_from_byte_slice(bytes, None).unwrap();
    let page = d.pages().get(0).unwrap();
    let paths = page.objects().iter().filter(|o| o.object_type() == PdfPageObjectType::Path);
    paths.map(|o| o.bounds().unwrap()).map(|r| [r.left().value, r.bottom().value, r.right().value, r.top().value].map(|v| v.round() as i32)).collect()
}

/// Colonne de 50 à 290 (40 lettres de 6 points) ; « tapis rouge » souligné, « vent » en lien, « chat » surligné.
fn dressed(more: &str) -> Vec<u8> {
    let mut s = String::from("BT /F1 10 Tf 12 TL 50 660 Td (Le chat dort sur le tapis rouge du salon) Tj T* (pendant que la pluie tombe dehors puis) Tj T* (le vent souffle.) Tj ET\n");
    s += "0.2 0.2 0.8 rg 170 658 66 0.6 re f 0 g\n";
    s += more;
    pdf(&s, vec![("Annots", vec![mark([68, 657, 92, 669]), link([68, 634, 92, 646], "https://a.example/"), link([50, 598, 110, 610], "https://b.example/")].into())])
}

#[test]
fn words_keep_their_underline_link_and_highlight() {
    let pdfium = common::pdfium();
    let bytes = dressed("");
    let p = find(&list(&pdfium, &bytes), "Le chat");
    let edit = |text: String| reflow(&pdfium, &bytes, 0, &p.objects, &p.text, &text).unwrap().bytes;

    // Rien de changé : rien ne bouge.
    assert_eq!(changed(&pixels(&pdfium, &bytes), &pixels(&pdfium, &edit(p.text.clone())), [-1.0, -1.0]), 0);

    // Un mot de 5 lettres et une espace avant : 36 points plus loin, sur la même ligne.
    let r = edit(p.text.replace("Le chat", "Le petit chat").replace(" du salon", ""));
    assert_eq!(lines(&pdfium, &r), [[206, 658, 272, 659]]);
    assert_eq!(annots(&r)[0].1, [104, 657, 128, 669]);

    // Coupés par la fin de la ligne : un trait par ligne. Le lien suit son mot.
    let r = edit(p.text.replace("dort", "gris dort enfin"));
    assert_eq!(find(&list(&pdfium, &r), "Le chat").text, p.text.replace("dort", "gris dort enfin"));
    let mut l = lines(&pdfium, &r);
    l.sort_by_key(|r| -r[1]);
    assert_eq!(l, [[236, 658, 266, 659], [50, 646, 80, 647]]);
    let vent = annots(&r)[1].1;
    assert!(vent[2] - vent[0] == 24 && vent != [68, 634, 92, 646], "{vent:?}");
    let at = find_word(&pdfium, &r, "vent");
    assert!((at[0] - vent[0] as f32).abs() < 1.5 && (at[1] - vent[1] as f32).abs() < 4.0, "{at:?} {vent:?}");

    // Mot ajouté au milieu d'un passage souligné : souligné. Passage effacé : son trait et son lien aussi.
    assert_eq!(lines(&pdfium, &edit(p.text.replace("tapis rouge du salon", "tapis bien rouge"))), [[170, 658, 266, 659]]);
    let r = edit(p.text.replace("tapis rouge ", "").replace("vent ", ""));
    assert!(lines(&pdfium, &r).is_empty());
    assert_eq!(annots(&r).len(), 2);
    // Tout effacé : le commentaire reste, ainsi que le lien d'en dessous.
    let r = edit(String::new());
    assert_eq!((lines(&pdfium, &r).len(), annots(&r).len()), (0, 2));
}

/// Coin bas gauche d'un mot de la page.
fn find_word(pdfium: &Pdfium, bytes: &[u8], word: &str) -> [f32; 2] {
    let d = pdfium.load_pdf_from_byte_slice(bytes, None).unwrap();
    let w = eng::text_layer(&d.pages().get(0).unwrap()).unwrap().into_iter().flatten().find(|w| w.t.trim() == word).unwrap();
    [w.x, 800.0 - w.y - w.h]
}

#[test]
fn what_follows_moves_down() {
    let pdfium = common::pdfium();
    // Un paragraphe juste après, un cadre et son texte dans un niveau découpé, un pied de page.
    let more = "BT /F1 10 Tf 12 TL 50 616 Td (La suite du texte, juste en dessous.) Tj T* (Et son lien) Tj ET\n\
        q 50 540 240 50 re W n 0.9 g 50 540 240 50 re f 0 g BT /F1 10 Tf 60 556 Td (Texte du cadre) Tj ET Q\n\
        0 0 1 RG 50 530 m 290 530 l S\n\
        BT /F1 10 Tf 50 30 Td (Page 1 sur 3) Tj ET\n";
    let bytes = dressed(more);
    let before = list(&pdfium, &bytes);
    let p = find(&before, "Le chat");
    let edit = |bytes: &[u8], text: &str| reflow(&pdfium, bytes, 0, &p.objects, &p.text, text).unwrap();
    let top = |bytes: &[u8], start: &str| find(&list(&pdfium, bytes), start).rect[1];

    // Deux lignes de plus : 24 points.
    let r = edit(&bytes, &p.text.replace("souffle", "souffle tres fort depuis ce matin, sans que personne ne sache quand il va se calmer"));
    assert!(r.pushed && !r.covers);
    assert_eq!(find(&list(&pdfium, &r.bytes), "Le chat").layout.unwrap().lines, 5);
    for start in ["La suite", "Et son lien", "Texte du cadre"] {
        assert!((top(&r.bytes, start) - top(&bytes, start) - 24.0).abs() < 0.1, "{start}");
    }
    assert_eq!(top(&r.bytes, "Page 1"), top(&bytes, "Page 1"));
    assert_eq!(annots(&r.bytes)[2].1, [50, 574, 110, 586]);
    let l = lines(&pdfium, &r.bytes);
    assert!(l.contains(&[50, 516, 290, 566]) && l.iter().any(|r| (505..=506).contains(&r[1])), "{l:?}");
    // Le dessin de la suite est le même, 24 points plus bas.
    let (a, b) = (pixels(&pdfium, &bytes), pixels(&pdfium, &r.bytes));
    let band = |p: &(usize, Vec<u8>), from: usize| p.1[from * p.0 * 4..(from + 115) * p.0 * 4].to_vec();
    assert_eq!(band(&a, 170), band(&b, 194));

    // Pas assez de place : le paragraphe est écrit, et le recouvrement signalé.
    let r = edit(&bytes, &format!("{} {}", p.text, "mot ".repeat(440)));
    assert!(r.covers && !r.pushed);
    assert_eq!(top(&r.bytes, "La suite"), top(&bytes, "La suite"));

    // Tout dans un même bloc de texte : seule la suite descend.
    let one = pdf("BT /F1 10 Tf 12 TL 50 660 Td (Un premier paragraphe de texte qui tient) Tj T* (sur deux lignes.) Tj 0 -20 Td (Le second ) Tj /F2 10 Tf (paragraphe) Tj /F1 10 Tf ( le suit.) Tj ET", vec![]);
    let ps = list(&pdfium, &one);
    let (p, q) = (find(&ps, "Un premier"), find(&ps, "Le second"));
    let r = reflow(&pdfium, &one, 0, &p.objects, &p.text, &format!("{} Avec une phrase de plus, puis encore une autre.", p.text)).unwrap();
    assert!(r.pushed);
    let after = find(&list(&pdfium, &r.bytes), "Le second");
    assert_eq!(after.text, q.text);
    assert!((after.rect[0] - q.rect[0]).abs() < 0.01 && (after.rect[1] - q.rect[1] - 12.0).abs() < 0.1, "{after:?} {q:?}");
}

#[test]
fn columns_and_frames_are_respected() {
    let pdfium = common::pdfium();
    let more = "BT /F1 10 Tf 50 616 Td (La suite de la colonne) Tj ET\n\
        BT /F1 10 Tf 12 TL 320 660 Td (La seconde colonne commence ici et ne) Tj T* (doit pas bouger.) Tj 0 -36 Td (Sa suite non plus.) Tj ET\n";
    let bytes = dressed(more);
    let ps = list(&pdfium, &bytes);
    let p = find(&ps, "Le chat");
    let longer = format!("{} Puis il se calme, et le chat se rendort sans avoir rien vu.", p.text);
    let r = reflow(&pdfium, &bytes, 0, &p.objects, &p.text, &longer).unwrap();
    let after = list(&pdfium, &r.bytes);
    assert!(r.pushed);
    assert!(find(&after, "La suite").rect[1] > find(&ps, "La suite").rect[1] + 10.0);
    for start in ["La seconde", "Sa suite"] {
        assert_eq!(find(&after, start).rect, find(&ps, start).rect);
    }
    // Paragraphe dans un cadre trop petit : rien ne sort du cadre en silence.
    let framed = dressed("0 0 0 RG 40 628 260 50 re S BT /F1 10 Tf 50 616 Td (Sous le cadre) Tj ET\n");
    let p = find(&list(&pdfium, &framed), "Le chat");
    let r = reflow(&pdfium, &framed, 0, &p.objects, &p.text, &longer).unwrap();
    assert!(r.covers && !r.pushed);
}

/// Document protégé : modifié par paragraphe, il garde ses deux mots de passe et ses droits.
#[test]
fn a_protected_document_stays_protected() {
    let pdfium = common::pdfium();
    let allowed = eng::security::Allowed { print: true, print_high_quality: true, copy: false, annotate: true, fill_forms: true, modify: true };
    let plain = dressed("");
    let sealed = eng::security::protect(&plain, &eng::security::Protection { open_password: Some("lire".into()), restrictions: Some(("droits".into(), allowed)) }).unwrap();
    let p = find(&list(&pdfium, &plain), "Le chat");
    let text = p.text.replace("dort", "gris dort");
    for password in ["lire", "droits"] {
        let r = reflow_in(&pdfium, Source::Sealed(&sealed, password), 0, &p.objects, &p.text, &text).unwrap();
        assert!(!r.bytes.windows(9).any(|w| w == b"a.example"), "rien en clair");
        assert!(pdfium.load_pdf_from_byte_slice(&r.bytes, None).is_err());
        for again in ["lire", "droits"] {
            let d = pdfium.load_pdf_from_byte_slice(&r.bytes, Some(again)).unwrap();
            assert!(eng::is_encrypted(&d));
            assert_eq!(eng::permissions(&d).copy, again == "droits");
            assert_eq!(find(&eng::paragraph::paragraphs(&d.pages().get(0).unwrap(), 0), "Le chat").text, text);
        }
    }
    // Une seule ligne, aussi.
    let line = |b: &[u8], p: Option<&str>| eng::textedit::lines(&pdfium.load_pdf_from_byte_slice(b, p).unwrap().pages().get(0).unwrap(), 0).remove(0);
    let l = line(&plain, None);
    let r = eng::textedit::rewrite_in(&pdfium, Source::Sealed(&sealed, "lire"), 0, &l.objects, &l.text, &l.text.replace("chat", "chat chat")).unwrap();
    assert!(r.kept_font && pdfium.load_pdf_from_byte_slice(&r.bytes, None).is_err());
    assert!(line(&r.bytes, Some("droits")).text.contains("chat chat"));
    assert!(reflow_in(&pdfium, Source::Sealed(&sealed, "faux"), 0, &p.objects, &p.text, &text).is_err());
}

/// Texte écrit de côté ou à l'envers : lu en tournant la page, remis en page dans son sens.
#[test]
fn sideways_text_is_laid_out_again() {
    let pdfium = common::pdfium();
    let words = "(Une note ecrite sur le cote, qui) Tj T* (tient sur deux lignes) Tj ET Q\n";
    let straight = "BT /F1 10 Tf 12 TL 50 660 Td (Le texte de la page, qui reste droit) Tj ET\n";
    for (turn, cm) in [(1, "0 1 -1 0 500 200 cm"), (2, "-1 0 0 -1 500 300 cm"), (3, "0 -1 1 0 500 500 cm")] {
        let bytes = pdf(&format!("{straight}q {cm} BT /F1 10 Tf 12 TL 0 0 Td {words}"), vec![]);
        let ps = list(&pdfium, &bytes);
        let p = find(&ps, "Une note");
        assert_eq!((ps.len(), p.turn, p.layout.unwrap().lines), (2, turn, 2), "{ps:?}");
        assert_eq!(p.rect[3] > p.rect[2], turn != 2, "cadre dans la page : {:?}", p.rect);
        let text = p.text.replace("Une note", "Une courte note").replace("tient", "tient maintenant");
        let r = reflow(&pdfium, &bytes, 0, &p.objects, &p.text, &text).unwrap();
        let ps = list(&pdfium, &r.bytes);
        let q = find(&ps, "Une courte");
        let (a, b) = (p.layout.unwrap(), q.layout.unwrap());
        assert_eq!((q.text, q.turn), (text, turn));
        assert!((a.left - b.left).abs() < 0.1 && (a.baseline - b.baseline).abs() < 0.1 && (a.leading - b.leading).abs() < 0.1, "{a:?} {b:?}");
        assert_eq!(find(&ps, "Le texte de la page").turn, 0);
    }
    // Texte penché : une ligne, sans mise en page.
    let bytes = pdf("q 0.7071 0.7071 -0.7071 0.7071 200 200 cm BT /F1 10 Tf (Brouillon) Tj ET Q", vec![]);
    let p = find(&list(&pdfium, &bytes), "Brouillon");
    assert!(p.layout.is_none() && p.turn == 0);
}

/// Document du scénario : protection plus ancienne (RC4), ouvert sans mot de passe.
#[test]
fn an_older_protection_is_kept() {
    let pdfium = common::pdfium();
    let bytes = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/suite.pdf")).unwrap();
    let ps = list(&pdfium, &bytes);
    let p = find(&ps, "Les cotisations");
    let text = p.text.replace("au bureau", "au bureau ou aupres de l'accueil de la maison des associations, pendant les heures d'ouverture,");
    let r = reflow_in(&pdfium, Source::Sealed(&bytes, ""), 0, &p.objects, &p.text, &text).unwrap();
    let d = pdfium.load_pdf_from_byte_slice(&r.bytes, None).unwrap();
    assert!(r.pushed && !r.covers && eng::is_encrypted(&d) && !eng::permissions(&d).copy);
    let after = eng::paragraph::paragraphs(&d.pages().get(0).unwrap(), 0);
    assert_eq!(find(&after, "Les cotisations").text, text);
    assert_eq!(find(&after, "Page 1").rect, find(&ps, "Page 1").rect);
    assert_eq!(find(&after, "Mention").rect, find(&ps, "Mention").rect);
}
