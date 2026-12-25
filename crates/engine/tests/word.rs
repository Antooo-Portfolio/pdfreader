//! Phase 2, « Exporter vers Word » : fichier bien formé, titres, styles, listes, tableaux, colonnes,
//! exposants, écriture de droite à gauche, champs remplis, calques masqués, pages numérisées.

use crate::common;

use std::collections::BTreeMap;
use std::io::Read;

use lopdf::{Document, Object, Stream, dictionary};
use pdfium_render::prelude::*;
use pdfreader_engine as eng;
use pdfreader_engine::word::{Export, Report, flatten, visible};

/// Pages de 600 × 800 avec ces contenus. F1 : Helvetica ; F2 : Helvetica gras ; F3 : hébreu (les lettres
/// a à z valent alef et la suite) ; Im : image grise.
pub fn pdf(contents: &[&str]) -> Vec<u8> {
    let mut d = Document::with_version("1.5");
    let pages = d.new_object_id();
    let mut font = |name: &str| d.add_object(dictionary! {"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>name,"Encoding"=>"WinAnsiEncoding"});
    let (f1, f2) = (font("Helvetica"), font("Helvetica-Bold"));
    let map = "/CIDInit /ProcSet findresource begin 12 dict begin begincmap /CMapName /X def /CMapType 2 def 1 begincodespacerange <00> <FF> endcodespacerange 2 beginbfrange <20> <40> <0020> <61> <7A> <05D0> endbfrange endcmap end end";
    let map = d.add_object(Stream::new(dictionary! {}, map.as_bytes().to_vec()));
    let f3 = d.add_object(dictionary! {"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica","Encoding"=>"WinAnsiEncoding","ToUnicode"=>map});
    let im = d.add_object(Stream::new(dictionary! {"Type"=>"XObject","Subtype"=>"Image","Width"=>8,"Height"=>8,"ColorSpace"=>"DeviceGray","BitsPerComponent"=>8}, (0..64).map(|i| (i * 3) as u8).collect()));
    let res = d.add_object(dictionary! {"Font"=>dictionary!{"F1"=>f1,"F2"=>f2,"F3"=>f3},"XObject"=>dictionary!{"Im"=>im}});
    let kids: Vec<Object> = contents
        .iter()
        .map(|c| {
            let c = d.add_object(Stream::new(dictionary! {}, c.as_bytes().to_vec()));
            d.add_object(dictionary! {"Type"=>"Page","Parent"=>pages,"MediaBox"=>vec![0.into(),0.into(),600.into(),800.into()],"Contents"=>c,"Resources"=>res}).into()
        })
        .collect();
    let n = kids.len() as i64;
    d.objects.insert(pages, Object::Dictionary(dictionary! {"Type"=>"Pages","Kids"=>kids,"Count"=>n}));
    let cat = d.add_object(dictionary! {"Type"=>"Catalog","Pages"=>pages});
    d.trailer.set("Root", cat);
    let mut bytes = Vec::new();
    d.save_to(&mut bytes).unwrap();
    bytes
}

pub fn at(font: &str, size: f32, x: f32, y: f32, text: &str) -> String {
    format!("BT /{font} {size} Tf {x} {y} Td ({text}) Tj ET\n")
}

/// Fichiers contenus dans un .docx, d'après sa table finale.
pub fn unzip(z: &[u8]) -> BTreeMap<String, Vec<u8>> {
    let u16_at = |i: usize| usize::from(u16::from_le_bytes([z[i], z[i + 1]]));
    let u32_at = |i: usize| u32::from_le_bytes(z[i..i + 4].try_into().unwrap()) as usize;
    let end = (0..z.len() - 21).rev().find(|i| z[*i..].starts_with(b"PK\x05\x06")).expect("fin d'archive");
    let mut i = u32_at(end + 16);
    let mut out = BTreeMap::new();
    for _ in 0..u16_at(end + 10) {
        assert!(z[i..].starts_with(b"PK\x01\x02"));
        let (method, crc, packed, size, n) = (u16_at(i + 10), u32_at(i + 16), u32_at(i + 20), u32_at(i + 24), u16_at(i + 28));
        let name = String::from_utf8(z[i + 46..i + 46 + n].to_vec()).unwrap();
        let local = u32_at(i + 42);
        let from = local + 30 + u16_at(local + 26) + u16_at(local + 28);
        let raw = &z[from..from + packed];
        let mut data = Vec::new();
        if method == 8 {
            flate2::read::DeflateDecoder::new(raw).read_to_end(&mut data).unwrap();
        } else {
            data = raw.to_vec();
        }
        let mut sum = flate2::Crc::new();
        sum.update(&data);
        assert_eq!((data.len(), sum.sum() as usize), (size, crc), "{name}");
        assert!(out.insert(name, data).is_none(), "fichier en double");
        i += 46 + n + u16_at(i + 30) + u16_at(i + 32);
    }
    out
}

/// Chaque balise ouverte est fermée, dans l'ordre ; pas de « & » isolé.
pub fn well_formed(name: &str, xml: &str) {
    let mut open: Vec<&str> = Vec::new();
    let mut rest = xml;
    while let Some(i) = rest.find('<') {
        let (text, tag) = rest.split_at(i);
        for (k, _) in text.match_indices('&') {
            assert!(["&amp;", "&lt;", "&gt;", "&quot;", "&#"].iter().any(|e| text[k..].starts_with(e)), "{name} : & isolé");
        }
        let end = tag.find('>').expect("balise finie");
        let t = &tag[1..end];
        if let Some(n) = t.strip_prefix('/') {
            assert_eq!(open.pop(), Some(n), "{name}");
        } else if !t.starts_with('?') && !t.ends_with('/') {
            open.push(t.split_whitespace().next().unwrap());
        }
        rest = &tag[end + 1..];
    }
    assert!(open.is_empty(), "{name} : {open:?}");
}

struct Doc {
    report: Report,
    files: BTreeMap<String, Vec<u8>>,
    body: String,
}

impl Doc {
    /// Texte de chaque paragraphe ; tabulations comprises.
    fn paras(&self) -> Vec<String> {
        self.body.split("<w:p>").skip(1).map(plain).collect()
    }
    /// XML du paragraphe qui contient ce texte.
    fn para(&self, text: &str) -> &str {
        self.body.split("<w:p>").skip(1).map(|p| &p[..p.find("</w:p>").unwrap()]).find(|p| plain(p).contains(text)).unwrap_or_else(|| panic!("« {text} » absent : {:#?}", self.paras()))
    }
    fn has(&self, name: &str) -> bool {
        self.files.keys().any(|k| k.contains(name))
    }
}

fn plain(xml: &str) -> String {
    let mut out = String::new();
    for t in xml.replace("<w:tab/>", "<w:t>\t</w:t>").split("<w:t").skip(1).filter(|t| t.starts_with(['>', ' '])) {
        out += &t[t.find('>').unwrap() + 1..t.find("</w:t>").unwrap()];
    }
    out
}

/// Passe par les mêmes étapes que l'application.
fn export(pdfium: &Pdfium, bytes: Vec<u8>, name: &str) -> Doc {
    let d = pdfium.load_pdf_from_byte_vec(visible(pdfium, bytes).unwrap(), None).unwrap();
    let mut e = Export::new();
    for i in 0..d.pages().len() {
        flatten(&d, i).unwrap();
        e.page(&d, i).unwrap();
    }
    let file: String = name.chars().filter(|c| c.is_alphanumeric()).collect();
    let target = std::env::temp_dir().join(format!("pdfreader-word-{}-{file}.docx", std::process::id()));
    let report = e.finish(name, &target).unwrap();
    let z = std::fs::read(&target).unwrap();
    std::fs::remove_file(&target).unwrap();
    assert_eq!(report.bytes, z.len() as u64);
    assert_eq!(report.pages, d.pages().len() as usize);
    let files = unzip(&z);
    let types = String::from_utf8(files["[Content_Types].xml"].clone()).unwrap();
    for (n, data) in &files {
        if n.ends_with(".xml") || n.ends_with(".rels") {
            well_formed(n, std::str::from_utf8(data).unwrap());
        }
        let ext = n.rsplit('.').next().unwrap();
        assert!(n.starts_with("[Content") || types.contains(&format!("Extension=\"{ext}\"")) || types.contains(&format!("PartName=\"/{n}\"")), "{n} sans type");
        // Les liens internes mènent à un fichier présent.
        if n.ends_with(".rels") {
            let rels = std::str::from_utf8(data).unwrap();
            for r in rels.split("<Relationship ").skip(1).filter(|r| !r.contains("TargetMode=\"External\"")) {
                let t = r.split("Target=\"").nth(1).unwrap().split('"').next().unwrap();
                assert!(files.contains_key(t) || files.contains_key(&format!("word/{t}")), "{n} : {t} absent");
            }
        }
    }
    let body = String::from_utf8(files["word/document.xml"].clone()).unwrap();
    Doc { report, files, body }
}

pub fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data").join(name)).unwrap()
}

#[test]
fn headings_lists_links_and_tables_of_a_tagged_file() {
    let p = common::pdfium();
    let d = export(&p, fixture("balise.pdf"), "balise");
    assert!(d.para("Rapport annuel").contains("Heading1"));
    assert!(d.para("Deux colonnes").contains("Heading2"));
    let first = d.para("Ce document sert");
    assert!(first.contains("<w:b/>") && first.contains("<w:hyperlink"), "{first}");
    // Un paragraphe sur deux lignes n'en fait qu'un.
    assert!(plain(first).contains("avec un mot en gras et un lien vers un site au milieu de la phrase."), "{}", plain(first));
    assert!(d.para("Premier point").contains("<w:numPr>"));
    assert!(d.para("Étape deux").contains("<w:numPr>"));
    // Les puces et les numéros sont ceux de Word, pas du texte.
    assert!(!d.paras().iter().any(|t| t.starts_with('•') || t.starts_with("1.")), "{:?}", d.paras());
    assert_eq!(d.report.tables, 1);
    let table = &d.body[d.body.find("<w:tbl>").unwrap()..d.body.find("</w:tbl>").unwrap()];
    assert_eq!(table.matches("<w:tr>").count(), 3);
    assert!(table.contains("<w:gridSpan w:val=\"2\"/>"));
    assert!(plain(table).starts_with("VilleHabitantsLyon520"), "{}", plain(table));
}

#[test]
fn paragraphs_keep_alignment_and_join_cut_words() {
    let p = common::pdfium();
    let d = export(&p, fixture("paragraphes.pdf"), "paragraphes");
    assert!(d.para("Règlement intérieur").contains("<w:jc w:val=\"center\"/>"));
    assert!(d.para("Les salles sont").contains("<w:jc w:val=\"both\"/>"));
    let text = d.paras().join("\n");
    assert!(plain(d.para("Le présent règlement")).ends_with("dix jours."), "{text}");
    assert_eq!(d.paras().iter().filter(|t| !t.trim().is_empty()).count(), 4, "{text}");
}

#[test]
fn raised_and_lowered_letters_stay_in_their_line() {
    let p = common::pdfium();
    // « H2O » avec un indice, « m2 » avec un exposant, au milieu d'une phrase.
    let s = "BT /F1 12 Tf 50 700 Td (Formule H) Tj /F1 9 Tf -3 Ts (2) Tj /F1 12 Tf 0 Ts (O, surface en m) Tj /F1 9 Tf 5 Ts (2) Tj /F1 12 Tf 0 Ts ( de la piece principale.) Tj ET\n".to_string() + &at("F1", 12.0, 50.0, 684.0, "La ligne suivante continue la phrase sans changer de paragraphe ici.");
    let d = export(&p, pdf(&[&s]), "exposants");
    let x = d.para("Formule");
    assert!(plain(x).contains("H2O, surface en m2 de la piece principale."), "{}", plain(x));
    assert_eq!((x.matches("subscript").count(), x.matches("superscript").count()), (1, 1), "{x}");
}

#[test]
fn a_drawn_table_keeps_its_cells() {
    let p = common::pdfium();
    let mut s = String::from("1 w\n");
    for y in [600, 630, 660, 690] {
        s += &format!("50 {y} m 350 {y} l S\n");
    }
    for x in [50, 150, 250, 350] {
        s += &format!("{x} 600 m {x} 690 l S\n");
    }
    for (r, row) in [["Ville", "2025", "2026"], ["Lyon", "12", "15"], ["Nice", "7", "9"]].iter().enumerate() {
        for (c, t) in row.iter().enumerate() {
            s += &at(if r == 0 { "F2" } else { "F1" }, 11.0, 56.0 + 100.0 * c as f32, 670.0 - 30.0 * r as f32, t);
        }
    }
    s += &at("F1", 11.0, 50.0, 560.0, "Texte sous le tableau.");
    let d = export(&p, pdf(&[&s]), "tableau");
    assert_eq!(d.report.tables, 1);
    assert_eq!((d.body.matches("<w:tr>").count(), d.body.matches("<w:tc>").count()), (3, 9));
    let cells: Vec<String> = d.body.split("<w:tc>").skip(1).map(|c| plain(&c[..c.find("</w:tc>").unwrap()])).collect();
    assert_eq!(cells, ["Ville", "2025", "2026", "Lyon", "12", "15", "Nice", "7", "9"]);
    assert!(d.body.contains("<w:tcBorders>"));
    let after = &d.body[d.body.rfind("</w:tbl>").unwrap()..];
    assert!(plain(after).contains("Texte sous le tableau."));
}

#[test]
fn columns_are_read_one_after_the_other() {
    let p = common::pdfium();
    let mut s = String::new();
    for i in 0..14 {
        let y = 700.0 - 14.0 * i as f32;
        s += &at("F1", 10.0, 50.0, y, &format!("gauche{i} de la colonne un avec des mots pour remplir"));
        s += &at("F1", 10.0, 320.0, y, &format!("droite{i} de la colonne deux avec des mots pour remplir"));
    }
    let d = export(&p, pdf(&[&s]), "colonnes");
    let all = d.paras().join(" ");
    let place = |t: &str| all.find(t).unwrap_or_else(|| panic!("{t} absent de {all}"));
    assert!(place("gauche0") < place("gauche13") && place("gauche13") < place("droite0") && place("droite0") < place("droite13"));
    assert!(d.body.contains("<w:cols ") && d.report.tables == 0, "{}", &d.body[d.body.len() - 600..]);
}

#[test]
fn right_to_left_text_is_written_in_reading_order() {
    let p = common::pdfium();
    // À l'écran, de gauche à droite : « edc 26 ba. » se lit « ab 26 cde ».
    let s = at("F3", 14.0, 300.0, 700.0, ".edc 26 ba");
    let d = export(&p, pdf(&[&s]), "droite-a-gauche");
    let x = d.body.split("<w:p>").find(|x| x.contains('\u{5d0}')).unwrap();
    assert_eq!(plain(x).trim(), "\u{5d0}\u{5d1} 26 \u{5d2}\u{5d3}\u{5d4}.");
    assert!(x.contains("<w:bidi/>") && x.contains("<w:rtl/>"), "{x}");
}

#[test]
fn hidden_layers_are_not_exported() {
    let p = common::pdfium();
    let d = export(&p, fixture("calques-masques.pdf"), "calques");
    let all = d.paras().join(" ");
    assert!(all.contains("Visible") && all.contains("Combine"), "{all}");
    for secret in ["SECRET", "GroupeCache", "ValeurCachee", "DansGroupe"] {
        for (n, f) in &d.files {
            assert!(!f.windows(secret.len()).any(|w| w == secret.as_bytes()), "{secret} dans {n}");
        }
    }
}

#[test]
fn a_scan_is_one_picture_and_is_counted() {
    let p = common::pdfium();
    let text = at("F1", 12.0, 50.0, 700.0, "Une page avec du texte ordinaire.");
    let d = export(&p, pdf(&["q 600 0 0 800 0 0 cm /Im Do Q\n", &text]), "scan");
    assert_eq!((d.report.scanned, d.report.pictures), (1, 1));
    assert!(d.has("word/media/"));
    assert!(d.paras().join(" ").contains("Une page avec du texte ordinaire."));
}

#[test]
fn odd_characters_and_empty_pages_do_not_break_the_file() {
    let p = common::pdfium();
    let s = at("F1", 12.0, 50.0, 700.0, "A & B <c> \"d\" \\001\\002 fin");
    let d = export(&p, pdf(&["", &s, ""]), "vide & <titre>");
    assert!(d.paras().join(" ").contains("A &amp; B &lt;c&gt;"), "{:?}", d.paras());
    // Trois pages de même format : deux sauts de page, les pages vides comprises.
    assert_eq!(d.body.matches("<w:br w:type=\"page\"/>").count(), 2);
}

#[test]
fn filled_fields_and_page_sizes_of_the_corpus() {
    let p = common::pdfium();
    let plain_of = |f: &str| common::corpus(f).map(|f| eng::security::plain_bytes(&p.load_pdf_from_file(&f, None).unwrap()).unwrap());
    if let Some(b) = plain_of("08-formulaire-acroform.pdf") {
        assert!(export(&p, b, "formulaire").paras().join(" ").contains("France"));
    }
    if let Some(b) = plain_of("07-tailles-mixtes-rotation.pdf") {
        let d = export(&p, b, "tailles");
        assert_eq!(d.body.matches("<w:sectPr>").count(), d.report.pages);
        assert!(d.body.contains("w:orient=\"landscape\"") && d.body.contains("<w:pgSz w:w=\"12240\" w:h=\"15840\""));
    }
    if let Some(b) = plain_of("01-texte-10p.pdf") {
        // Le numéro de page est au pied de page, pas dans le texte.
        let d = export(&p, b, "texte");
        assert!(d.has("word/ftr") && !d.paras().iter().any(|t| t.trim() == "3 / 10"), "{:?}", d.files.keys());
    }
}
