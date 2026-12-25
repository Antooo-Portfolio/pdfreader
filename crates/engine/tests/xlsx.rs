//! Phase 2, « Exporter vers Excel » : cases, nombres et dates, cases réunies, tableau coupé par un saut
//! de page, rangées sans filets, feuilles, liens, pages sans texte.

use std::collections::BTreeMap;

use pdfium_render::prelude::*;
use pdfreader_engine as eng;
use pdfreader_engine::word::{Export, Report, flatten, visible};
use pdfreader_engine::xlsx::{Layout, Numbers, SheetOptions};

use crate::common;
use crate::word::{at, fixture, pdf, unzip, well_formed};

struct Book {
    report: Report,
    files: BTreeMap<String, String>,
    names: Vec<String>,
    /// Par feuille : contenu de chaque case, textes entre guillemets, nombres suivis de leur format.
    sheets: Vec<BTreeMap<String, String>>,
}

impl Book {
    fn at(&self, sheet: usize, cell: &str) -> &str {
        self.sheets[sheet].get(cell).map_or("", String::as_str)
    }
}

fn attr<'a>(tag: &'a str, name: &str) -> &'a str {
    tag.split(&format!(" {name}=\"")).nth(1).map_or("", |t| t.split('"').next().unwrap())
}

fn clear(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&amp;", "&")
}

fn texts(xml: &str) -> String {
    clear(&xml.split("<t xml:space=\"preserve\">").skip(1).map(|t| &t[..t.find("</t>").unwrap()]).collect::<String>())
}

fn options(layout: Layout, numbers: Numbers) -> SheetOptions {
    SheetOptions { layout, numbers, day_first: true, table_name: "Tableau".into(), page_name: "Page".into() }
}

fn made(pdfium: &Pdfium, bytes: Vec<u8>, name: &str, o: &SheetOptions) -> anyhow::Result<Book> {
    let d = pdfium.load_pdf_from_byte_vec(visible(pdfium, bytes).unwrap(), None).unwrap();
    let mut e = Export::new();
    for i in 0..d.pages().len() {
        flatten(&d, i).unwrap();
        e.page(&d, i).unwrap();
    }
    let file: String = name.chars().filter(|c| c.is_alphanumeric()).collect();
    let target = std::env::temp_dir().join(format!("pdfreader-xlsx-{}-{file}.xlsx", std::process::id()));
    let report = match e.finish_sheets(name, &target, o) {
        Ok(r) => r,
        Err(e) => {
            assert!(!target.exists(), "fichier laissé malgré l'échec");
            return Err(e);
        }
    };
    let z = std::fs::read(&target).unwrap();
    std::fs::remove_file(&target).unwrap();
    let files: BTreeMap<String, String> = unzip(&z).into_iter().map(|(n, b)| (n, String::from_utf8(b).unwrap())).collect();
    for (n, x) in &files {
        well_formed(n, x);
        assert!(n.starts_with("[Content") || n.ends_with(".rels") || files["[Content_Types].xml"].contains(&format!("PartName=\"/{n}\"")), "{n} sans type");
    }
    let shared: Vec<String> = files["xl/sharedStrings.xml"].split("<si>").skip(1).map(texts).collect();
    let styles = &files["xl/styles.xml"];
    let formats: BTreeMap<&str, String> = styles.split("<numFmt ").skip(1).map(|t| (t.split('"').nth(1).unwrap(), clear(attr(t, "formatCode")))).collect();
    let looks: Vec<&str> = styles[styles.find("<cellXfs").unwrap()..].split("<xf ").skip(1).map(|t| t.split('"').nth(1).unwrap()).collect();
    let names: Vec<String> = files["xl/workbook.xml"].split("<sheet ").skip(1).map(|t| clear(t.split('"').nth(1).unwrap())).collect();
    let sheets = (1..=names.len())
        .map(|i| {
            let x = &files[&format!("xl/worksheets/sheet{i}.xml")];
            let mut last = (0, 0);
            x.split("<c ").skip(1).map(|c| {
                let tag = &c[..c.find('>').unwrap()];
                let name = tag.split('"').nth(1).unwrap().to_string();
                // Excel refuse des cases en désordre ou en double.
                let digits = name.find(|c: char| c.is_ascii_digit()).unwrap();
                let place = (name[digits..].parse::<usize>().unwrap(), name[..digits].bytes().fold(0, |a, b| a * 26 + usize::from(b - b'A') + 1));
                assert!(place > last, "{name} mal rangée");
                last = place;
                let v = c.split("<v>").nth(1).filter(|_| !tag.ends_with('/')).map_or("", |v| v.split('<').next().unwrap());
                let look: usize = attr(tag, "s").parse().unwrap();
                let shown = match (v, attr(tag, "t")) {
                    ("", _) => String::new(),
                    (v, "s") => shared[v.parse::<usize>().unwrap()].clone(),
                    (v, _) => format!("{v} [{}]", formats[looks[look]]),
                };
                (name, shown)
            }).collect()
        })
        .collect();
    Ok(Book { report, files, names, sheets })
}

#[test]
fn a_ruled_invoice_becomes_real_numbers() {
    let p = common::pdfium();
    let b = made(&p, fixture("tableaux.pdf"), "facture", &options(Layout::Table, Numbers::Auto)).unwrap();
    assert_eq!(b.names, ["Tableau 1", "Tableau 2"]);
    assert_eq!((b.report.tables, b.report.sheets, b.report.by_table), (2, 2, true));
    let is = |c: &str, v: &str| assert_eq!(b.at(0, c), v, "{c}");
    is("A1", "Désignation");
    // Un code qui commence par zéro reste entier.
    is("B2", "00087");
    is("C2", "40 [0]");
    is("D2", "4.2 [0.00\" €\"]");
    is("E4", "-25 [0.00\" €\"]");
    is("E5", "2498 [#,##0.00\" €\"]");
    is("A6", "Total HT");
    is("E6", "2830 [#,##0.00\" €\"]");
    let x = &b.files["xl/worksheets/sheet1.xml"];
    assert!(x.contains("<mergeCell ref=\"A6:D6\"/>"), "{x}");
    assert!(b.files["xl/styles.xml"].contains("<left style=\"thin\">") && b.files["xl/styles.xml"].contains("FFDBE8F5"));
    // Le texte autour n'y est pas.
    assert!(!b.files["xl/sharedStrings.xml"].contains("Paiement"));
}

#[test]
fn a_table_cut_by_a_page_break_is_one_sheet() {
    let p = common::pdfium();
    let b = made(&p, fixture("tableaux.pdf"), "releve", &options(Layout::Table, Numbers::Auto)).unwrap();
    let s = &b.sheets[1];
    assert_eq!((b.at(1, "A1"), b.at(1, "E1")), ("Date", "Solde"));
    // 40 + 12 lignes ; les titres répétés en haut de page n'y sont qu'une fois.
    assert_eq!(s.values().filter(|v| *v == "Date").count(), 1);
    assert_eq!(b.at(1, "A2"), "46023 [dd\\/mm\\/yyyy]");
    assert_eq!((b.at(1, "C2"), b.at(1, "D2"), b.at(1, "D3")), ("120.5 [0.00]", "", "850 [0.00]"));
    assert_eq!(b.at(1, "E53"), "9980.55 [#,##0.00]");
    assert!(!s.contains_key("A54"));
}

#[test]
fn sheets_by_page_or_one_for_all() {
    let p = common::pdfium();
    let b = made(&p, fixture("tableaux.pdf"), "pages", &options(Layout::Page, Numbers::Auto)).unwrap();
    assert_eq!(b.names, ["Page 1", "Page 2", "Page 3"]);
    assert_eq!((b.at(0, "A1"), b.at(0, "A4"), b.at(0, "C5")), ("Facture n° 2026-0148", "Désignation", "40 [0]"));
    assert!(b.sheets[0].values().any(|v| v == "Paiement à trente jours, sans escompte."));
    assert_eq!(b.at(2, "A1"), "Date");
    let b = made(&p, fixture("tableaux.pdf"), "a/b : tout", &options(Layout::Whole, Numbers::Text)).unwrap();
    assert_eq!(b.names, ["a b   tout"]);
    assert!(b.sheets[0].values().any(|v| v == "1 249,00 €") && b.report.numbers == 0);
    // Numéros de page laissés de côté.
    assert!(!b.sheets[0].values().any(|v| v.contains("/ 3")), "{:?}", b.sheets[0]);
}

#[test]
fn rows_without_lines_between_them_are_told_apart() {
    let p = common::pdfium();
    // Un cadre et des traits verticaux seulement ; une désignation sur deux lignes, son montant au milieu.
    let mut s = String::from("1 w\n50 600 300 100 re S\n200 600 m 200 700 l S\n");
    for (y, t) in [(680, "Papier"), (656, "Encre noire"), (644, "grande taille"), (620, "Livraison")] {
        s += &at("F1", 10.0, 56.0, y as f32, t);
    }
    for (y, t) in [(680, "12,50"), (650, "7,00"), (620, "3,25")] {
        s += &at("F1", 10.0, 260.0, y as f32, t);
    }
    let b = made(&p, pdf(&[&s]), "rangees", &options(Layout::Table, Numbers::Auto)).unwrap();
    let col = |c: &str| (1..=3).map(|r| b.at(0, &format!("{c}{r}")).to_string()).collect::<Vec<_>>();
    assert_eq!(col("A"), ["Papier", "Encre noire grande taille", "Livraison"]);
    assert_eq!(col("B"), ["12.5 [0.00]", "7 [0.00]", "3.25 [0.00]"]);
}

#[test]
fn text_is_never_a_formula_and_links_survive() {
    let p = common::pdfium();
    let s = at("F1", 12.0, 50.0, 700.0, "=1+1 & <b>") + &at("F1", 12.0, 50.0, 660.0, "Autre ligne");
    let b = made(&p, pdf(&[&s]), "formule", &options(Layout::Table, Numbers::Auto)).unwrap();
    // Sans tableau : une feuille par page, et le bilan le dit.
    assert_eq!((b.names[0].as_str(), b.report.tables, b.report.by_table), ("Page 1", 0, false));
    assert_eq!(b.at(0, "A1"), "=1+1 & <b>");
    assert!(!b.files["xl/worksheets/sheet1.xml"].contains("<f"));
    let b = made(&p, fixture("balise.pdf"), "liens", &options(Layout::Page, Numbers::Auto)).unwrap();
    assert!(b.files["xl/worksheets/sheet1.xml"].contains("<hyperlink ref="));
    assert!(b.files["xl/worksheets/_rels/sheet1.xml.rels"].contains("TargetMode=\"External\""));
}

#[test]
fn pages_without_text_write_no_file() {
    let p = common::pdfium();
    let e = made(&p, pdf(&["q 600 0 0 800 0 0 cm /Im Do Q\n"]), "scan", &options(Layout::Table, Numbers::Auto)).err().expect("refus");
    assert_eq!(e.to_string(), "no_text");
    if let Some(f) = common::corpus("05-cjk-non-embarque.pdf") {
        let plain = eng::security::plain_bytes(&p.load_pdf_from_file(&f, None).unwrap()).unwrap();
        assert!(made(&p, plain, "cjk", &options(Layout::Whole, Numbers::Auto)).unwrap().report.chars > 50);
    }
}
