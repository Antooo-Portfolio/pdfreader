//! Phase 2, « Exporter vers PowerPoint » : une diapositive par page, titres, puces, tableaux, formes,
//! graphiques, liens, formats de page, pages sans texte.

use std::collections::{BTreeMap, HashSet};

use pdfium_render::prelude::*;
use pdfreader_engine::pptx::SlideOptions;
use pdfreader_engine::word::{Export, Report, flatten, visible};

use crate::common;
use crate::word::{at, fixture, pdf, unzip, well_formed};

struct Deck {
    report: Report,
    files: BTreeMap<String, Vec<u8>>,
    /// Contenu de chaque diapositive.
    slides: Vec<String>,
}

impl Deck {
    fn text(&self, name: &str) -> String {
        String::from_utf8(self.files[name].clone()).unwrap()
    }
}

/// Textes d'une diapositive : un paragraphe par ligne.
fn plain(xml: &str) -> String {
    let mut out = String::new();
    for p in xml.split("<a:p>").skip(1) {
        let p = p.split("</a:p>").next().unwrap();
        p.split("<a:t>").skip(1).for_each(|t| out += t.split("</a:t>").next().unwrap());
        out.push('\n');
    }
    out.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&amp;", "&")
}

/// Balises `tag` d'un contenu, avec leurs attributs.
fn tags<'a>(xml: &'a str, tag: &str) -> Vec<&'a str> {
    xml.split(&format!("<{tag} ")).skip(1).map(|t| t.split('>').next().unwrap()).collect()
}

fn attr<'a>(tag: &'a str, name: &str) -> &'a str {
    format!(" {tag}").split(&format!(" {name}=\"")).nth(1).map(|t| t.split('"').next().unwrap().len()).map_or("", |n| {
        let at = if tag.starts_with(&format!("{name}=\"")) { name.len() + 2 } else { tag.find(&format!(" {name}=\"")).unwrap() + name.len() + 3 };
        &tag[at..at + n]
    })
}

fn made(pdfium: &Pdfium, bytes: Vec<u8>, name: &str) -> Deck {
    let d = pdfium.load_pdf_from_byte_vec(visible(pdfium, bytes).unwrap(), None).unwrap();
    let mut e = Export::slides();
    for i in 0..d.pages().len() {
        flatten(&d, i).unwrap();
        e.page(&d, i).unwrap();
    }
    let file: String = name.chars().filter(|c| c.is_alphanumeric()).collect();
    let target = std::env::temp_dir().join(format!("pdfreader-pptx-{}-{file}.pptx", std::process::id()));
    let o = SlideOptions { title_name: "Titre seul".into(), body_name: "Titre et contenu".into(), blank_name: "Vide".into() };
    let report = e.finish_slides(name, &target, &o).unwrap();
    let z = std::fs::read(&target).unwrap();
    // PDFREADER_KEEP : garder les présentations pour les ouvrir dans PowerPoint.
    if let Some(dir) = std::env::var_os("PDFREADER_KEEP") {
        std::fs::copy(&target, std::path::Path::new(&dir).join(format!("{file}.pptx"))).unwrap();
    }
    std::fs::remove_file(&target).unwrap();
    assert_eq!(report.bytes, z.len() as u64);
    let files = unzip(&z);
    let types = String::from_utf8(files["[Content_Types].xml"].clone()).unwrap();
    for (n, b) in &files {
        if n.starts_with("ppt/media/") {
            assert!(types.contains(&format!("Extension=\"{}\"", n.rsplit('.').next().unwrap())), "{n} sans type");
            continue;
        }
        let x = std::str::from_utf8(b).unwrap();
        well_formed(n, x);
        assert!(n.starts_with("[Content") || n.ends_with(".rels") || types.contains(&format!("PartName=\"/{n}\"")), "{n} sans type");
        // PowerPoint « répare » un fichier dont un lien interne mène nulle part.
        if let Some(rest) = n.strip_suffix(".rels") {
            let (dir, _) = rest.split_once("_rels/").unwrap();
            for r in tags(x, "Relationship").iter().filter(|r| attr(r, "TargetMode") != "External") {
                let mut path: Vec<&str> = dir.split('/').filter(|p| !p.is_empty()).collect();
                for part in attr(r, "Target").trim_start_matches('/').split('/') {
                    if part == ".." { path.pop(); } else { path.push(part) }
                }
                assert!(files.contains_key(&path.join("/")), "{n} mène à {} absent", path.join("/"));
            }
        } else if let Some(slide) = n.strip_prefix("ppt/slides/") {
            let ids: Vec<&str> = tags(x, "p:cNvPr").iter().map(|t| attr(t, "id")).collect();
            assert_eq!(ids.iter().collect::<HashSet<_>>().len(), ids.len(), "{n} : deux objets ont le même numéro");
            let rels = files.get(&format!("ppt/slides/_rels/{slide}.rels")).map(|b| String::from_utf8(b.clone()).unwrap()).unwrap_or_default();
            for id in x.split("r:id=\"").skip(1).chain(x.split("r:embed=\"").skip(1)).map(|t| t.split('"').next().unwrap()).filter(|i| !i.is_empty()) {
                assert!(rels.contains(&format!("Id=\"{id}\"")), "{n} : {id} n'existe pas");
            }
        }
    }
    let slides = (1..).map_while(|i| files.get(&format!("ppt/slides/slide{i}.xml"))).map(|b| String::from_utf8(b.clone()).unwrap()).collect();
    Deck { report, files, slides }
}

fn of(name: &str, contents: &[&str]) -> Deck {
    made(&common::pdfium(), pdf(contents), name)
}

#[test]
fn a_title_and_real_bullets() {
    let body = at("F2", 32.0, 60.0, 720.0, "Les points du mois")
        + &at("F1", 18.0, 60.0, 640.0, "\\225")
        + &at("F1", 18.0, 80.0, 640.0, "Ventes en hausse")
        + &at("F1", 18.0, 60.0, 610.0, "\\225")
        + &at("F1", 18.0, 80.0, 610.0, "Marge stable")
        + &at("F1", 18.0, 60.0, 580.0, "\\225")
        + &at("F1", 18.0, 80.0, 580.0, "Trois sites ouverts");
    let d = of("puces", &[&body, &body]);
    assert_eq!((d.slides.len(), d.report.pages), (2, 2));
    let s = &d.slides[0];
    assert_eq!(s.matches("<p:ph type=\"title\"").count(), 1, "{s}");
    assert_eq!(s.matches("<a:buChar ").count(), 3, "{s}");
    assert_eq!(plain(s), "Les points du mois\nVentes en hausse\nMarge stable\nTrois sites ouverts\n");
    assert!(s.contains("sz=\"3200\"") || d.text("ppt/slideMasters/slideMaster1.xml").contains("sz=\"3200\""));
}

#[test]
fn a_drawn_table_is_a_real_table() {
    let mut c = String::from("1 w 0 G\n");
    for y in [600, 630, 660, 690] {
        c += &format!("60 {y} m 420 {y} l S\n");
    }
    for x in [60, 240, 330, 420] {
        c += &format!("{x} 600 m {x} 690 l S\n");
    }
    for (i, row) in [["Produit", "Prix", "Total"], ["Papier", "4,20", "168,00"], ["Encre", "31,50", "1 249,00"]].iter().enumerate() {
        let y = 670.0 - 30.0 * i as f32;
        c += &at("F1", 10.0, 66.0, y, row[0]);
        // Alignés à droite, à 6 points du bord : la case doit le dire, pas une grande marge.
        for (k, x) in [(1, 324.0), (2, 414.0)] {
            c += &at("F1", 10.0, x - row[k].chars().map(|c| if matches!(c, ',' | ' ') { 2.78 } else if c == 'T' { 6.11 } else if c.is_ascii_digit() || matches!(c, 'o' | 'a') { 5.56 } else if c == 'P' { 6.67 } else if c == 'r' { 3.33 } else if c == 'x' { 5.0 } else { 2.22 }).sum::<f32>(), y, row[k]);
        }
    }
    let d = of("tableau", &[&c]);
    let s = &d.slides[0];
    assert_eq!((d.report.tables, s.matches("<a:tbl>").count(), s.matches("<a:tr ").count(), s.matches("<a:gridCol ").count()), (1, 1, 3, 3));
    assert_eq!(plain(s), "Produit\nPrix\nTotal\nPapier\n4,20\n168,00\nEncre\n31,50\n1 249,00\n");
    assert_eq!(s.matches("algn=\"r\"").count(), 6, "{s}");
    let widths: Vec<i64> = tags(s, "a:gridCol").iter().map(|t| attr(t, "w").parse::<i64>().unwrap() / 12_700).collect();
    assert_eq!(widths, [180, 90, 90]);
}

#[test]
fn the_grid_of_a_chart_is_not_a_table() {
    let mut c = String::from("1 w 0 G\n");
    for y in (400..=600).step_by(40) {
        c += &format!("100 {y} m 400 {y} l S\n");
    }
    c += "100 400 m 100 600 l S 400 400 m 400 600 l S\n0.2 0.4 0.8 rg\n";
    for (x, h) in [(120, 90), (200, 130), (280, 175)] {
        c += &format!("{x} 400 40 {h} re f\n");
    }
    c += "0 g\n";
    for (x, t) in [(130.0, "T1"), (210.0, "T2"), (290.0, "T3")] {
        c += &at("F1", 10.0, x, 386.0, t);
    }
    let d = of("graphique", &[&c]);
    let s = &d.slides[0];
    assert_eq!((d.report.tables, s.matches("<a:tbl>").count()), (0, 0));
    assert_eq!(s.matches("<a:srgbClr val=\"3366CC\"/>").count(), 3, "les trois barres : {s}");
    assert_eq!(plain(s).lines().filter(|l| l.starts_with('T')).count(), 3, "{s}");
}

#[test]
fn shapes_keep_their_form_and_colour() {
    let c = "1 0 0 rg 100 500 200 100 re f\n0 0.5 0 rg 400 550 m 450 600 l 500 550 l 450 500 l h f\n".to_string() + "1 g\n" + &at("F1", 14.0, 150.0, 545.0, "Dans le cadre");
    let d = of("formes", &[&c]);
    let s = &d.slides[0];
    assert!(s.contains("prst=\"rect\"") && s.contains("<a:srgbClr val=\"FF0000\"/>"), "{s}");
    assert!(s.contains("<a:custGeom>") && s.contains("<a:srgbClr val=\"008000\"/>"), "{s}");
    assert!(plain(s).contains("Dans le cadre") && s.contains("<a:srgbClr val=\"FFFFFF\"/>"), "{s}");
    assert!(!d.files.keys().any(|n| n.starts_with("ppt/media/")), "une forme simple n'a pas à devenir une image");
}

#[test]
fn page_sizes_scans_and_odd_characters() {
    use lopdf::{Document, Object};
    let scan = "600 0 0 800 0 0 cm /Im Do";
    let odd = at("F1", 12.0, 50.0, 700.0, "a < b & \"c\" \\001 \\(fin\\)");
    let mut d = Document::load_mem(&pdf(&[&odd, "", scan])).unwrap();
    // La dernière page est en paysage : elle tient dans la même diapositive.
    let last = *d.get_pages().values().last().unwrap();
    d.get_object_mut(last).unwrap().as_dict_mut().unwrap().set("Rotate", Object::Integer(90));
    let mut bytes = Vec::new();
    d.save_to(&mut bytes).unwrap();
    let deck = made(&common::pdfium(), bytes, "formats");
    assert_eq!((deck.slides.len(), deck.report.scanned), (3, 1));
    assert!(plain(&deck.slides[0]).contains("a < b & \"c\"") && plain(&deck.slides[0]).contains("(fin)"));
    assert_eq!(plain(&deck.slides[1]).trim(), "");
    let size = tags(&deck.text("ppt/presentation.xml"), "p:sldSz").iter().map(|t| (attr(t, "cx").parse::<i64>().unwrap(), attr(t, "cy").parse::<i64>().unwrap())).next().unwrap();
    assert_eq!(size, (600 * 12_700, 800 * 12_700));
    // L'image tournée reste entière dans la diapositive, au bon rapport.
    let s = &deck.slides[2];
    assert_eq!((deck.report.pictures, s.contains("r:embed=")), (1, true), "{s}");
}

#[test]
fn the_corpus_exports_whole() {
    let pdfium = common::pdfium();
    let d = made(&pdfium, fixture("tableaux.pdf"), "tableaux");
    assert_eq!((d.slides.len(), d.report.tables), (3, 3));
    assert!(plain(&d.slides[0]).contains("Total HT") && d.slides[0].contains("gridSpan="), "{}", d.slides[0]);
    let tagged = made(&pdfium, fixture("balise.pdf"), "balise");
    assert!(tagged.report.chars > 100);
    let hidden = made(&pdfium, fixture("calques-masques.pdf"), "calques");
    assert_eq!(hidden.slides.len(), hidden.report.pages);
}

/// Une carte : des milliers de tracés colorés, blancs, et d'étiquettes. L'export reste rapide, en image.
#[test]
fn a_dense_map_stays_quick() {
    let mut c = String::new();
    for i in 0..12_000 {
        let (x, y) = ((i * 37) % 580, (i * 91) % 780);
        c += &match i % 3 {
            0 => format!("0.{} 0.6 0.4 rg {x} {y} 9 7 re f\n", i % 9 + 1),
            1 => format!("1 G 0.5 w {x} {y} m {} {} l S\n", x + 15, y + 11),
            _ => format!("0.2 0.3 0.{} RG {x} {y} m {} {} {} {} {} {y} c S\n", i % 9 + 1, x + 5, y + 9, x + 9, y - 6, x + 14),
        };
    }
    c += "0 g\n";
    for i in 0..600 {
        c += &at("F1", 5.0, ((i * 53) % 560) as f32, ((i * 131) % 780) as f32, "Rue");
    }
    let start = std::time::Instant::now();
    let d = of("carte", &[&c]);
    assert!(d.slides[0].len() < 3_000_000, "{} octets", d.slides[0].len());
    assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
    println!("carte : {:?}, {} octets", start.elapsed(), d.slides[0].len());
}
