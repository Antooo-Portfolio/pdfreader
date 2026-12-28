//! Phase 2, « Modifier le texte », par paragraphe : paragraphes reconnus, remis en page dans leur
//! colonne (gauche, justifié, centré), styles gardés, lignes intactes laissées telles quelles, reste de
//! la page inchangé, refus et avertissements.

use crate::common;

use lopdf::{Document, Object, Stream, dictionary};
use pdfium_render::prelude::*;
use pdfreader_engine as eng;
use pdfreader_engine::paragraph::{Align, paragraphs, reflow};
use pdfreader_engine::textedit::TextLine;

/// Page de 600 × 800 avec ce contenu. F1 : Courier (0,6 em par lettre) ; F2 : Courier gras ; F3 : Times.
pub fn pdf(content: &str, page_more: Vec<(&str, Object)>) -> Vec<u8> {
    let mut d = Document::with_version("1.5");
    let pages = d.new_object_id();
    let mut font = |name: &str| d.add_object(dictionary! {"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>name,"Encoding"=>"WinAnsiEncoding"});
    let fonts = dictionary! {"F1"=>font("Courier"),"F2"=>font("Courier-Bold"),"F3"=>font("Times-Roman")};
    let f = d.add_object(dictionary! {"FunctionType"=>2,"Domain"=>vec![0.into(),1.into()],"C0"=>vec![1.into(),0.into(),0.into()],"C1"=>vec![0.into(),0.into(),1.into()],"N"=>1});
    let sh = d.add_object(dictionary! {"ShadingType"=>2,"ColorSpace"=>"DeviceRGB","Coords"=>vec![50.into(),0.into(),250.into(),0.into()],"Function"=>f,"Extend"=>vec![true.into(),true.into()]});
    let c = d.add_object(Stream::new(dictionary! {}, content.as_bytes().to_vec()));
    let mut page = dictionary! {"Type"=>"Page","Parent"=>pages,"MediaBox"=>vec![0.into(),0.into(),600.into(),800.into()],"Contents"=>c,"Resources"=>dictionary!{"Font"=>fonts,"Shading"=>dictionary!{"Sh0"=>sh}}};
    for (k, v) in page_more {
        page.set(k, v);
    }
    let page = d.add_object(page);
    d.objects.insert(pages, Object::Dictionary(dictionary! {"Type"=>"Pages","Kids"=>vec![page.into()],"Count"=>1}));
    let cat = d.add_object(dictionary! {"Type"=>"Catalog","Pages"=>pages});
    d.trailer.set("Root", cat);
    let mut bytes = Vec::new();
    d.save_to(&mut bytes).unwrap();
    bytes
}

pub fn list(pdfium: &Pdfium, bytes: &[u8]) -> Vec<TextLine> {
    let d = pdfium.load_pdf_from_byte_slice(bytes, None).unwrap();
    paragraphs(&d.pages().get(0).unwrap(), 0)
}

pub fn find(ps: &[TextLine], start: &str) -> TextLine {
    ps.iter().find(|p| p.text.starts_with(start)).unwrap_or_else(|| panic!("« {start} » absent : {:#?}", ps.iter().map(|p| &p.text).collect::<Vec<_>>())).clone()
}

pub fn pixels(pdfium: &Pdfium, bytes: &[u8]) -> (usize, Vec<u8>) {
    let d = pdfium.load_pdf_from_byte_slice(bytes, None).unwrap();
    let t = eng::render_page(&d.pages().get(0).unwrap(), 1.0).unwrap();
    (t.width as usize, t.rgba)
}

/// Pixels nettement différents entre deux pages, hors d'une bande [haut, bas].
pub fn changed(a: &(usize, Vec<u8>), b: &(usize, Vec<u8>), band: [f32; 2]) -> usize {
    (0..a.1.len() / 4).filter(|i| !(band[0]..=band[1]).contains(&((i / a.0) as f32)) && (0..3).any(|k| a.1[i * 4 + k].abs_diff(b.1[i * 4 + k]) > 60)).count()
}

/// Un titre, un paragraphe (gras au milieu, opérateurs variés, crénage), une adresse, une liste, un
/// paragraphe justifié par Tw avec un mot coupé, un centré ; un dégradé et du texte à la suite.
fn sample() -> String {
    let mut s = String::from("q 50 740 200 40 re W n /Sh0 sh Q\n");
    s += "BT /F2 16 Tf 50 700 Td (Titre du document) Tj ET\n";
    // Colonne de 50 à 290 : 40 lettres de 6 points.
    s += "/P <</MCID 0>> BDC 0.1 0.2 0.6 rg BT /F1 10 Tf 12 TL 50 660 Td (Le chat dort sur le ) Tj /F2 10 Tf (tapis rouge) Tj /F1 10 Tf ( du) Tj\n";
    s += "T* [(salon pendant que la pluie tombe )-30(dehors)] TJ (sans bruit et que le vent souffle fort) '\n";
    s += "0 0 (dans la rue.) \" 0 -40 Td (Suite relative) Tj ( et fin) Tj ET EMC 0 g\n";
    s += "BT /F1 10 Tf 12 TL 50 560 Td (Exemple SARL) Tj T* (12 rue Verte) Tj T* (69000 Lyon) Tj ET\n";
    s += "BT /F1 10 Tf 12 TL 50 500 Td (\\225) Tj 14 0 Td (Une puce dont le texte est assez long) Tj T* (pour deux lignes.) Tj ET\n";
    s += "BT /F3 12 Tf 14 TL 320 660 Td 2.206 Tw (Le texte justifie occupe toute la) Tj 1.562 Tw T* (largeur de la colonne et le mon-) Tj\n";
    s
}

#[test]
fn paragraphs_are_found() {
    let pdfium = common::pdfium();
    let mut s = sample();
    s += "0 Tw T* (sieur finit ici.) Tj ET\n";
    s += "BT /F1 10 Tf 12 TL 330 500 Td (Un texte au milieu de sa colonne) Tj 48 -12 Td (sur deux lignes.) Tj ET\n";
    // Bord irrégulier en pleine phrase, notes numérotées en exposant, table des matières.
    s += "BT /F1 10 Tf 12 TL 50 400 Td (Un passage dont la premiere ligne reste) Tj T* (courte alors que le mot suivant) Tj T* (y tenait bien mieux, sans pour cela que) Tj T* (la phrase soit finie.) Tj ET\n";
    s += "BT /F1 6 Tf 50 304 Td (1) Tj /F1 10 Tf 5 -4 Td (Source : un premier ouvrage tres connu) Tj /F1 6 Tf -5 -8 Td (2) Tj /F1 10 Tf 5 -4 Td (Source : un second ouvrage tres connu) Tj ET\n";
    s += "BT /F1 10 Tf 12 TL 50 250 Td (Premier chapitre du livre .......... 1) Tj T* (Second chapitre du livre ........... 8) Tj ET\n";
    let bytes = pdf(&s, vec![]);
    let ps = list(&pdfium, &bytes);
    assert_eq!(find(&ps, "Un passage").layout.unwrap().lines, 4);
    assert_eq!(find(&ps, "2").text, "2 Source : un second ouvrage tres connu");
    assert_eq!(find(&ps, "Second chapitre").layout.unwrap().lines, 1);
    for p in &ps {
        eprintln!("{:?} {:?}", p.text, p.layout);
    }
    let body = find(&ps, "Le chat");
    assert_eq!(body.text, "Le chat dort sur le tapis rouge du salon pendant que la pluie tombe dehors sans bruit et que le vent souffle fort dans la rue.");
    let l = body.layout.unwrap();
    assert_eq!((l.align, l.lines), (Align::Left, 4));
    assert!((l.left - 50.0).abs() < 0.1 && (l.leading - 12.0).abs() < 0.1 && (l.baseline - 140.0).abs() < 0.1, "{l:?}");
    assert_eq!((body.color, body.font.as_str(), body.bold), ([26, 51, 153], "Courier", false));
    for alone in ["Titre du document", "Exemple SARL", "12 rue Verte", "69000 Lyon", "Suite relative et fin"] {
        assert_eq!(find(&ps, alone).text, alone);
    }
    assert_eq!(find(&ps, "Une puce").layout.unwrap().lines, 2);
    let j = find(&ps, "Le texte");
    assert_eq!(j.text, "Le texte justifie occupe toute la largeur de la colonne et le monsieur finit ici.");
    assert_eq!((j.layout.unwrap().align, j.layout.unwrap().lines), (Align::Justify, 3));
    assert_eq!((find(&ps, "Un texte au").layout.unwrap().align, find(&ps, "Un texte au").layout.unwrap().lines), (Align::Center, 2));
}

#[test]
fn a_paragraph_is_laid_out_again() {
    let pdfium = common::pdfium();
    let bytes = pdf(&(sample() + "0 Tw T* (sieur finit ici.) Tj ET\n"), vec![]);
    let before = pixels(&pdfium, &bytes);
    let ps = list(&pdfium, &bytes);
    let body = find(&ps, "Le chat");
    let edit = |p: &TextLine, text: &str| reflow(&pdfium, &bytes, 0, &p.objects, &p.text, text);

    // Rien de changé : la page est identique.
    let same = edit(&body, &body.text).unwrap();
    assert_eq!(changed(&before, &pixels(&pdfium, &same.bytes), [-1.0, -1.0]), 0);

    // Texte plus long : une ligne de plus, dans la même colonne, à la place des anciennes.
    let r = edit(&body, &body.text.replace("dort", "gris dort tres profondement et longtemps")).unwrap();
    assert!(r.kept_font && !r.covers);
    let after = pixels(&pdfium, &r.bytes);
    assert_eq!(changed(&before, &after, [128.0, 192.0]), 0, "le reste de la page n'a pas bougé");
    let ps2 = list(&pdfium, &r.bytes);
    let again = find(&ps2, "Le chat gris");
    assert_eq!(again.text, body.text.replace("dort", "gris dort tres profondement et longtemps"));
    assert_eq!(again.layout.unwrap().lines, 5);
    assert!(again.layout.unwrap().width <= 241.0, "{:?}", again.layout);
    assert_eq!(find(&ps2, "Suite relative").rect, find(&ps, "Suite relative").rect);
    // Le gras est resté sur les mêmes mots, et le mot remplacé prend le style de l'ancien.
    let bold = |bytes: &[u8]| {
        let d = pdfium.load_pdf_from_byte_slice(bytes, None).unwrap();
        eng::textedit::lines(&d.pages().get(0).unwrap(), 0).into_iter().filter(|l| l.bold && l.size < 12.0).map(|l| l.text).collect::<Vec<_>>().join(" ")
    };
    assert_eq!(bold(&r.bytes), "tapis rouge");
    assert_eq!(bold(&edit(&body, &body.text.replace("tapis rouge", "canape neuf")).unwrap().bytes), "canape neuf");
    // Mots ajoutés à côté du gras : ils ne le deviennent pas ; lettres collées à un mot gras : si.
    assert_eq!(bold(&edit(&body, &body.text.replace("tapis rouge", "beau tapis rouge et bleu")).unwrap().bytes), "tapis rouge");
    assert_eq!(bold(&edit(&body, &body.text.replace("tapis rouge", "tapis rouges")).unwrap().bytes), "tapis rouges");

    // Le contenu balisé est toujours celui du paragraphe.
    let content = |b: &[u8]| Document::load_mem(b).unwrap().get_page_content(Document::load_mem(b).unwrap().get_pages()[&1]);
    let c = String::from_utf8_lossy(&content(&r.bytes)).into_owned();
    let (a, z) = (c.find("MCID 0").unwrap(), c.find("EMC").unwrap());
    assert_eq!(c[a..z].matches("Td").count(), c.matches("Td").count() - c[..a].matches("Td").count() - c[z..].matches("Td").count());
    assert!(c.matches("BT").count() == 5, "aucun bloc ajouté");

    // Plus court : les lignes suivantes remontent. Saut de ligne voulu : gardé.
    let r = edit(&body, "Le chat dort.\nLe vent souffle fort dans la rue.").unwrap();
    let ps3 = list(&pdfium, &r.bytes);
    assert!((find(&ps3, "Le vent").layout.unwrap().baseline - 152.0).abs() < 0.1);
    assert_eq!(find(&ps3, "Le chat").text, "Le chat dort.");
    assert_eq!(changed(&before, &pixels(&pdfium, &r.bytes), [128.0, 180.0]), 0);

    // Effacé.
    let r = edit(&body, " ").unwrap();
    assert!(!list(&pdfium, &r.bytes).iter().any(|p| p.text.contains("chat")));
    assert_eq!(changed(&before, &pixels(&pdfium, &r.bytes), [128.0, 180.0]), 0);

    // Trop long pour la place : signalé ; page changée : refusé ; bas de page dépassé : refusé.
    let r = edit(&body, &format!("{0} {0} {0}", body.text)).unwrap();
    assert!(r.pushed && !r.covers, "ce qui suit descend");
    let r = edit(&body, &vec![body.text.as_str(); 15].join(" ")).unwrap();
    assert!(r.covers && !r.pushed);
    assert!(reflow(&pdfium, &bytes, 0, &body.objects, "autre texte", "x").err().unwrap().to_string().contains("stale"));
    assert!(edit(&body, &"mot ".repeat(3000)).err().unwrap().to_string().contains("no_room"));
}

#[test]
fn justified_lines_and_hyphens() {
    let pdfium = common::pdfium();
    let bytes = pdf(&(sample() + "0 Tw T* (sieur finit ici.) Tj ET\n"), vec![]);
    let before = pixels(&pdfium, &bytes);
    let j = find(&list(&pdfium, &bytes), "Le texte justifie");
    let edges = j.layout.unwrap();
    // Dernière ligne changée : les deux premières, tiret compris, ne bougent pas.
    let r = reflow(&pdfium, &bytes, 0, &j.objects, &j.text, &j.text.replace("finit ici", "finit bien")).unwrap();
    assert_eq!(changed(&before, &pixels(&pdfium, &r.bytes), [157.0, 175.0]), 0);
    // Début changé : le mot coupé est réuni, les lignes pleines touchent les deux bords.
    let text = j.text.replace("toute la largeur", "vraiment toute la grande largeur");
    let r = reflow(&pdfium, &bytes, 0, &j.objects, &j.text, &text).unwrap();
    let p = find(&list(&pdfium, &r.bytes), "Le texte justifie");
    assert_eq!(p.text, text);
    let l = p.layout.unwrap();
    assert_eq!(l.align, Align::Justify);
    assert!((l.left - edges.left).abs() < 0.1 && (l.width - edges.width).abs() < 1.0, "{l:?} {edges:?}");
}

/// Page tournée et recadrée, texte dessiné par une matrice à l'envers (comme Edge), Tz et Tc.
#[test]
fn any_frame_and_matrix() {
    let pdfium = common::pdfium();
    let body = "q 0.75 0 0 -0.75 30 770 cm BT /F1 1 Tf 20 0 0 -20 40 60 Tm 0.05 Tc 90 Tz (Un texte pose dans un repere a) Tj 0 -1.3 Td (l'envers, comme ceux des) Tj 0 -1.3 Td (navigateurs.) Tj ET Q";
    for rotate in [0, 90, 180, 270] {
        // Contenu tourné avec la page : il paraît droit.
        let turn = match rotate {
            90 => "0 1 -1 0 600 0 cm ",
            180 => "-1 0 0 -1 600 800 cm ",
            270 => "0 -1 1 0 0 800 cm ",
            _ => "",
        };
        let bytes = pdf(&format!("{turn}{body}"), vec![("Rotate", rotate.into()), ("CropBox", vec![10.into(), 10.into(), 590.into(), 790.into()].into())]);
        let ps = list(&pdfium, &bytes);
        let p = find(&ps, "Un texte");
        assert_eq!(p.layout.unwrap().lines, 3, "{rotate} : {ps:?}");
        let text = p.text.replace("pose", "correctement pose");
        let r = reflow(&pdfium, &bytes, 0, &p.objects, &p.text, &text).unwrap();
        let q = find(&list(&pdfium, &r.bytes), "Un texte");
        let (a, b) = (p.layout.unwrap(), q.layout.unwrap());
        assert_eq!(q.text, text, "{rotate}");
        assert!((a.left - b.left).abs() < 0.1 && (a.baseline - b.baseline).abs() < 0.1 && (a.leading - b.leading).abs() < 0.1 && b.width < a.width + 1.0, "{rotate} : {a:?} {b:?}");
    }
}

/// Lettres absentes d'une police réduite : la police installée du même nom les fournit.
#[test]
fn missing_letters_come_from_the_installed_font() {
    let Some(sub) = common::corpus("14-police-integree.pdf") else {
        eprintln!("corpus absent : test ignoré");
        return;
    };
    let pdfium = common::pdfium();
    let bytes = std::fs::read(sub).unwrap();
    let p = find(&list(&pdfium, &bytes), "Une ligne simple");
    let r = reflow(&pdfium, &bytes, 0, &p.objects, &p.text, "Zèbre et kiwi, une ligne simple").unwrap();
    assert!(r.kept_font, "Arial est installée avec Windows");
    assert!(r.bytes.len() < bytes.len() + 60_000, "police réduite aux lettres employées : {}", r.bytes.len() - bytes.len());
    let d = pdfium.load_pdf_from_byte_slice(&r.bytes, None).unwrap();
    let page = d.pages().get(0).unwrap();
    let text: String = eng::text_layer(&page).unwrap().into_iter().flatten().map(|w| w.t).collect();
    assert!(text.replace(' ', "").contains("Zèbreetkiwi,unelignesimple"), "{text}");
    // Une seconde modification repart de ce texte.
    let q = find(&list(&pdfium, &r.bytes), "Zèbre");
    let r = reflow(&pdfium, &r.bytes, 0, &q.objects, &q.text, "Zèbre et kiwi").unwrap();
    assert_eq!(find(&list(&pdfium, &r.bytes), "Zèbre").text, "Zèbre et kiwi");
    // Alphabet que la police d'origine n'a pas ailleurs non plus : écrit quand même.
    let r = reflow(&pdfium, &bytes, 0, &p.objects, &p.text, "Привет Ωmega").unwrap();
    assert_eq!(find(&list(&pdfium, &r.bytes), "Привет").text, "Привет Ωmega");
}
