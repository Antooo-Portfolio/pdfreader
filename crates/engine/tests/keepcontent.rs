//! Modifier le texte, caviarder et retirer le texte caché ne touchent que ce qui est visé : les
//! dégradés, motifs, images en ligne, masques et découpes du reste de la page restent identiques, et
//! le texte voisin ne bouge pas.

use crate::common;

use lopdf::{Document, Object, Stream, dictionary};
use pdfium_render::prelude::*;
use pdfreader_engine as eng;

const W: usize = 600;

/// Page de 600 × 800 : dégradé (sh), motif de dégradé (scn), image en ligne, masque doux, groupe avec
/// dégradé et texte, lignes de texte enchaînées sans repositionnement, texte invisible.
pub fn sample() -> Vec<u8> {
    let mut d = Document::with_version("1.5");
    let pages = d.new_object_id();
    let f = d.add_object(dictionary! {"FunctionType"=>2,"Domain"=>vec![0.into(),1.into()],"C0"=>vec![1.into(),0.into(),0.into()],"C1"=>vec![0.into(),0.into(),1.into()],"N"=>1});
    let shading = |space: &str, x0: i64, x1: i64| dictionary! {"ShadingType"=>2,"ColorSpace"=>space,"Coords"=>vec![x0.into(),0.into(),x1.into(),0.into()],"Function"=>f,"Extend"=>vec![true.into(),true.into()]};
    let sh = d.add_object(shading("DeviceRGB", 50, 250));
    let pattern = d.add_object(dictionary! {"Type"=>"Pattern","PatternType"=>2,"Shading"=>shading("DeviceRGB", 300, 550)});
    let font = d.add_object(dictionary! {"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica","Encoding"=>"WinAnsiEncoding"});
    let gf = d.add_object(dictionary! {"FunctionType"=>2,"Domain"=>vec![0.into(),1.into()],"C0"=>vec![0.into()],"C1"=>vec![1.into()],"N"=>1});
    let gray = dictionary! {"ShadingType"=>2,"ColorSpace"=>"DeviceGray","Coords"=>vec![50.into(),0.into(),250.into(),0.into()],"Function"=>gf,"Extend"=>vec![true.into(),true.into()]};
    let mask = d.add_object(Stream::new(
        dictionary! {"Type"=>"XObject","Subtype"=>"Form","BBox"=>vec![0.into(),0.into(),600.into(),800.into()],"Group"=>dictionary!{"S"=>"Transparency","CS"=>"DeviceGray"},"Resources"=>dictionary!{"Shading"=>dictionary!{"G"=>gray}}},
        b"/G sh".to_vec(),
    ));
    let soft = dictionary! {"Type"=>"ExtGState","SMask"=>dictionary!{"Type"=>"Mask","S"=>"Luminosity","G"=>mask}};
    let form = d.add_object(Stream::new(
        dictionary! {"Type"=>"XObject","Subtype"=>"Form","BBox"=>vec![0.into(),0.into(),300.into(),100.into()],"Matrix"=>vec![2.into(),0.into(),0.into(),2.into(),0.into(),0.into()],
            "Resources"=>dictionary!{"Shading"=>dictionary!{"Sh0"=>sh},"Font"=>dictionary!{"F1"=>font}}},
        b"q 100 10 60 20 re W n /Sh0 sh Q BT /F1 8 Tf 10 40 Td (Groupe) Tj ( interne) Tj ET".to_vec(),
    ));
    // Deux flux : la coupure tombe entre deux textes.
    let one = b"q 50 700 200 60 re W n /Sh0 sh Q\n\
        /Pattern cs /P0 scn 300 700 250 60 re f\n\
        q 60 0 0 60 50 600 cm BI /W 2 /H 1 /CS /RGB /BPC 8 /F /AHx ID ff00ffff00ff> EI Q\n\
        q /Soft gs 0 0.5 0 rg 50 500 200 60 re f Q\n\
        q 1 0 0 1 200 100 cm /Grp Do Q\n\
        0 g BT /F1 14 Tf 50 460 Td (Premier) Tj ( secret) Tj ( dernier) Tj 0 -20 Td (Ligne deux) Tj ET"
        .to_vec();
    let two = b"BT /F1 14 Tf 2 Tc 80 Tz 16 TL 50 400 Td [(Avant )-200(visible)] TJ 3 Tr ( CACHE) Tj 0 Tr ( apres) Tj 0 0 1 rg (Suivante) ' ET\n0.2 0.4 0.6 rg 400 400 50 50 re f 1 0 0 RG 300 300 m 340 340 l S".to_vec();
    let c1 = d.add_object(Stream::new(dictionary! {}, one));
    let c2 = d.add_object(Stream::new(dictionary! {}, two));
    let page = d.add_object(dictionary! {"Type"=>"Page","Parent"=>pages,"MediaBox"=>vec![0.into(),0.into(),600.into(),800.into()],"Contents"=>vec![c1.into(),c2.into()]});
    let resources = dictionary! {"XObject"=>dictionary!{"Grp"=>form},"Shading"=>dictionary!{"Sh0"=>sh},"Pattern"=>dictionary!{"P0"=>pattern},"ExtGState"=>dictionary!{"Soft"=>soft},"Font"=>dictionary!{"F1"=>font}};
    d.objects.insert(pages, Object::Dictionary(dictionary! {"Type"=>"Pages","Kids"=>vec![page.into()],"Count"=>1,"Resources"=>resources}));
    let cat = d.add_object(dictionary! {"Type"=>"Catalog","Pages"=>pages});
    d.trailer.set("Root", cat);
    let mut bytes = Vec::new();
    d.save_to(&mut bytes).unwrap();
    bytes
}

struct Shot {
    rgba: Vec<u8>,
    words: Vec<eng::TextWord>,
}

fn shot(pdfium: &Pdfium, bytes: &[u8]) -> Shot {
    let d = pdfium.load_pdf_from_byte_slice(bytes, None).unwrap();
    let p = d.pages().get(0).unwrap();
    Shot { rgba: eng::render_page(&p, 1.0).unwrap().rgba, words: eng::text_layer(&p).unwrap().into_iter().flatten().collect() }
}

impl Shot {
    fn word(&self, w: &str) -> Option<&eng::TextWord> {
        self.words.iter().find(|x| x.t.trim() == w)
    }
    fn at(&self, x: usize, y: usize) -> [u8; 3] {
        let i = (y * W + x) * 4;
        [self.rgba[i], self.rgba[i + 1], self.rgba[i + 2]]
    }
}

/// Pixels nettement différents hors de `zone` [gauche, haut, droite, bas].
fn outside(a: &Shot, b: &Shot, zone: [f32; 4]) -> usize {
    (0..a.rgba.len() / 4)
        .filter(|i| {
            let (x, y) = ((i % W) as f32, (i / W) as f32);
            !(x >= zone[0] - 2.0 && x <= zone[2] + 2.0 && y >= zone[1] - 2.0 && y <= zone[3] + 2.0) && (0..3).any(|k| a.rgba[i * 4 + k].abs_diff(b.rgba[i * 4 + k]) > 60)
        })
        .count()
}

/// La page d'essai montre bien ce que PDFium perd en la réécrivant.
#[test]
fn sample_is_drawn() {
    let pdfium = common::pdfium();
    let s = shot(&pdfium, &sample());
    assert!(s.at(60, 70)[0] > 200 && s.at(240, 70)[2] > 200, "dégradé");
    assert!(s.at(310, 70)[0] > 200 && s.at(540, 70)[2] > 200, "motif");
    assert_eq!(s.at(60, 170), [255, 0, 255], "image en ligne");
    assert!(s.at(60, 270)[0] > 200 && s.at(240, 270)[0] < 60, "masque doux");
    assert!(s.word("secret").is_some() && s.word("interne").is_some(), "{:?}", s.words.iter().map(|w| &w.t).collect::<Vec<_>>());
}

/// Témoin : la réécriture par PDFium abîme cette page (raison d'être de `surgery`).
#[test]
fn pdfium_loses_content() {
    let pdfium = common::pdfium();
    let before = shot(&pdfium, &sample());
    let d = pdfium.load_pdf_from_byte_vec(sample(), None).unwrap();
    let mut p = d.pages().get(0).unwrap();
    let l = eng::textedit::lines(&p, 0).into_iter().find(|l| l.text.contains("Ligne deux")).unwrap();
    eng::textedit::edit(&d, &mut p, &mut Default::default(), &l.objects, &l.text, "Ligne").unwrap();
    drop(p);
    let after = shot(&pdfium, &d.save_to_bytes().unwrap());
    let n = outside(&before, &after, [40.0, 340.0, 300.0, 370.0]);
    eprintln!("pixels changés par PDFium : {n}");
    assert!(n > 5000);
}

fn retype(pdfium: &Pdfium, bytes: &[u8], from: &str, to: &str) -> anyhow::Result<(Vec<u8>, bool)> {
    let d = pdfium.load_pdf_from_byte_slice(bytes, None).unwrap();
    let l = eng::textedit::lines(&d.pages().get(0).unwrap(), 0).into_iter().find(|l| l.text == from).unwrap_or_else(|| panic!("ligne « {from} »"));
    let r = eng::textedit::rewrite(pdfium, bytes, 0, &l.objects, &l.text, to)?;
    let d = pdfium.load_pdf_from_byte_slice(&r.bytes, None).unwrap();
    let p = d.pages().get(0).unwrap();
    eng::textedit::finish(&d, &p, &mut Default::default(), &r)?;
    drop(p);
    Ok((d.save_to_bytes().unwrap(), r.kept_font))
}

/// Les mots cités sont au même endroit dans les deux pages.
fn still(a: &Shot, b: &Shot, words: &[&str]) {
    for w in words {
        let (x, y) = (a.word(w).unwrap_or_else(|| panic!("{w} avant")), b.word(w).unwrap_or_else(|| panic!("{w} après : {:?}", b.words.iter().map(|w| &w.t).collect::<Vec<_>>())));
        assert!((x.x - y.x).abs() < 0.05 && (x.y - y.y).abs() < 0.05, "« {w} » a bougé : {},{} → {},{}", x.x, x.y, y.x, y.y);
    }
}

#[test]
fn text_edit_keeps_the_page() {
    let pdfium = common::pdfium();
    let src = sample();
    let before = shot(&pdfium, &src);
    let texts: Vec<String> = eng::textedit::lines(&pdfium.load_pdf_from_byte_slice(&src, None).unwrap().pages().get(0).unwrap(), 0).into_iter().map(|l| l.text).collect();
    eprintln!("{texts:?}");
    // Police d'origine, texte plus court puis plus long ; police proche ; ligne effacée.
    for (from, to, kept) in [("Ligne deux", "Ligne", true), ("Premier  secret  dernier", "Premier texte nettement plus long", true), ("Suivante", "Привет", false), ("Ligne deux", "", true)] {
        let (out, k) = retype(&pdfium, &src, from, to).unwrap();
        assert_eq!(k, kept, "{to}");
        let after = shot(&pdfium, &out);
        let y = 800.0 - if from.starts_with("Premier") { 460.0 } else if from == "Suivante" { 384.0 } else { 440.0 };
        assert_eq!(outside(&before, &after, [45.0, y - 14.0, 320.0, y + 6.0]), 0, "« {from} » → « {to} »");
        let d = pdfium.load_pdf_from_byte_slice(&out, None).unwrap();
        let ls: Vec<String> = eng::textedit::lines(&d.pages().get(0).unwrap(), 0).into_iter().map(|l| l.text).collect();
        assert!(!ls.iter().any(|l| l == from) && (to.is_empty() || ls.iter().any(|l| l == to)), "{ls:?}");
        still(&before, &after, &["visible", "interne"]);
        // Deux modifications de suite.
        let (twice, _) = retype(&pdfium, &out, "Avant visible", "Avant").unwrap_or_else(|e| panic!("{e}"));
        still(&after, &shot(&pdfium, &twice), &["apres"]);
    }
    assert!(eng::textedit::rewrite(&pdfium, &src, 0, &[0], "absent", "x").is_err());
    // Voie de PDFium (documents protégés) : cette page est refusée, une page simple acceptée.
    let harmless = |d: &PdfDocument| {
        let l = eng::textedit::lines(&d.pages().get(0).unwrap(), 0).remove(1);
        eng::textedit::harmless(&pdfium, d, 0, &l.objects, &l.text, "Autre").unwrap()
    };
    assert!(!harmless(&pdfium.load_pdf_from_byte_slice(&src, None).unwrap()));
    if let Some(p) = common::corpus("01-texte-10p.pdf") {
        assert!(harmless(&eng::open_typed(&pdfium, &p, None).unwrap()));
    }
}

#[test]
fn hidden_text_goes_alone() {
    let pdfium = common::pdfium();
    let src = sample();
    let before = shot(&pdfium, &src);
    let (out, n) = eng::clean::remove_hidden_text(&pdfium, src).unwrap();
    assert_eq!(n, 1);
    let after = shot(&pdfium, &out);
    assert!(after.word("CACHE").is_none());
    still(&before, &after, &["visible", "apres", "Suivante", "secret"]);
    assert!(before.rgba == after.rgba, "aspect inchangé");
}

#[test]
fn redaction_keeps_the_page() {
    let pdfium = common::pdfium();
    let src = sample();
    let before = shot(&pdfium, &src);
    // Un mot de la page, un mot du groupe, un tracé, un bout d'image en ligne.
    let zones = ["secret", "interne"].map(|w| before.word(w).unwrap()).map(|w| [w.x, w.y, w.x + w.w, w.y + w.h]);
    for z in [zones[0], zones[1], [395.0, 345.0, 455.0, 405.0], [50.0, 140.0, 75.0, 200.0]] {
        let (out, rep) = eng::redact::apply(&pdfium, &src, &[(0, vec![[z[0], 800.0 - z[3], z[2], 800.0 - z[1]]])], [0, 0, 0]).unwrap();
        let out = eng::redact::purge(&out).unwrap();
        eprintln!("{z:?} {rep:?}");
        assert!(rep.chars + rep.images + rep.paths > 0);
        let after = shot(&pdfium, &out);
        assert!(outside(&before, &after, z) < 12, "{z:?} : {}", outside(&before, &after, z));
        assert_eq!(after.at(((z[0] + z[2]) / 2.0) as usize, ((z[1] + z[3]) / 2.0) as usize), [0, 0, 0]);
        if z == zones[0] || z == zones[1] {
            let gone = if z == zones[0] { "secret" } else { "interne" };
            assert!(after.word(gone).is_none());
            for o in Document::load_mem(&out).unwrap().objects.values() {
                if let Object::Stream(s) = o {
                    let c = s.decompressed_content().unwrap_or_else(|_| s.content.clone());
                    assert!(!c.windows(gone.len()).any(|w| w == gone.as_bytes()), "« {gone} » encore dans le fichier");
                }
            }
            still(&before, &after, &["visible", "apres", "Suivante", if gone == "secret" { "dernier" } else { "Groupe" }]);
        }
    }
}
