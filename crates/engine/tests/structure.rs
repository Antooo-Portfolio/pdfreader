//! Lecture par les balises : ordre, titres, listes, tableaux, images décrites, langue.

use crate::common;
use pdfreader_engine::structure::{self, ReadNode, Reading};

/// Écriture courte d'une page lue : `h1(Titre)`, `list[item(a) item(b)]`…
fn short(nodes: &[ReadNode]) -> String {
    let one = |n: &ReadNode| {
        let level = if n.level > 0 { n.level.to_string() } else { String::new() };
        let span = if n.cols > 0 { format!("×{}", n.cols) } else { String::new() };
        let lang = if n.lang.is_empty() { String::new() } else { format!("@{}", n.lang) };
        let row = if n.of_row { "-row" } else { "" };
        let body = if !n.kids.is_empty() {
            format!("[{}]", short(&n.kids))
        } else {
            format!("({}{})", n.text, n.alt)
        };
        format!("{}{level}{row}{span}{lang}{body}", n.role)
    };
    nodes.iter().map(one).collect::<Vec<_>>().join(" ")
}

fn read_bytes(bytes: &[u8]) -> Option<Reading> {
    let pdfium = common::pdfium();
    let doc = pdfium.load_pdf_from_byte_slice(bytes, None).unwrap();
    let page = doc.pages().get(0).unwrap();
    structure::read(&doc, &page).unwrap()
}

/// PDF écrit à la main : contenu de la page, éléments de structure à partir de l'objet 10 (la
/// racine), numéros de contenu dans l'ordre des parents donnés, et objets de plus.
fn pdf(content: &str, elements: &[(u32, &str)], parents: &[u32], extra: &[(u32, String)], resources: &str) -> Vec<u8> {
    let mut objs: Vec<(u32, String)> = vec![
        (1, "<</Type/Catalog/Pages 2 0 R/MarkInfo<</Marked true>>/StructTreeRoot 10 0 R/Lang(fr-FR)>>".into()),
        (2, "<</Type/Pages/Kids[3 0 R]/Count 1>>".into()),
        (3, format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 400 400]/Contents 4 0 R/StructParents 0/Resources<</Font<</F 5 0 R>>{resources}>>>>")),
        (4, format!("<</Length {}>>stream\n{content}\nendstream", content.len())),
        (5, "<</Type/Font/Subtype/Type1/BaseFont/Helvetica/Encoding/WinAnsiEncoding>>".into()),
        (6, format!("<</Nums[0[{}]]>>", parents.iter().map(|p| format!("{p} 0 R ")).collect::<String>())),
    ];
    objs.extend(elements.iter().map(|(n, s)| (*n, s.to_string())));
    objs.extend(extra.iter().cloned());
    objs.sort_by_key(|(n, _)| *n);
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut at = Vec::new();
    for (n, s) in &objs {
        at.push((*n, out.len()));
        out.extend(format!("{n} 0 obj{s}endobj\n").bytes());
    }
    let xref = out.len();
    out.extend(b"xref\n");
    for (n, o) in &at {
        out.extend(format!("{n} 1\n{o:010} 00000 n \n").bytes());
    }
    out.extend(format!("trailer<</Size 99/Root 1 0 R>>\nstartxref\n{xref}\n%%EOF").bytes());
    out
}

fn say(mcid: Option<i32>, x: i32, y: i32, text: &str) -> String {
    let show = format!("BT /F 12 Tf {x} {y} Td ({text}) Tj ET\n");
    match mcid {
        Some(id) => format!("/P <</MCID {id}>> BDC\n{show}EMC\n"),
        None => show,
    }
}

const ROOT: &str = "<</Type/StructTreeRoot/K 11 0 R/ParentTree 6 0 R>>";

/// PDF imprimé par un navigateur : tout ce que ses balises disent, dans l'ordre du document et non
/// dans celui de l'écran (la première colonne écrite est affichée à droite).
#[test]
fn browser_document() {
    let r = read_bytes(include_bytes!("data/balise.pdf")).expect("page balisée");
    assert_eq!(r.lang, "fr");
    let s = short(&r.nodes);
    for part in [
        "h1(Rapport annuel) p(Ce document sert à vérifier l'ordre de lecture. Il contient un paragraphe assez long pour passer à la ligne, avec un mot en gras et un lien vers un site au milieu de la phrase.) h2(Deux colonnes)",
        "p(Premier texte, affiché dans la colonne de droite.) p(Second texte, affiché dans la colonne de gauche.)",
        "item[text(Deuxième point) list[item(Détail du deuxième point)]]] list[item(1. Étape une) item(2. Étape deux)]",
        "table[row[header(Ville) header(Habitants)] row[header-row(Lyon) cell(520 000)] row[cell×2(Chiffres arrondis)]]",
        "figure(Courbe des ventes en hausse) p@en(This sentence is written in English.)",
    ] {
        assert!(s.contains(part), "{part}\n{s}");
    }
    let place = |t: &str| r.nodes.iter().find(|n| n.text.starts_with(t) || n.alt.starts_with(t)).and_then(|n| n.rect).unwrap();
    let (first, second, image) = (place("Premier"), place("Second"), place("Courbe"));
    assert!(first[0] > second[0] + 100.0, "{first:?} {second:?}");
    assert!(image[2] > 50.0 && image[3] > 20.0, "{image:?}");
}

/// L'ordre des balises l'emporte sur celui du fichier ; le décor n'est pas lu ; un texte sans
/// balise n'est jamais perdu.
#[test]
fn order_artifacts_and_untagged_text() {
    let content = [
        format!("/Artifact BMC\n{}EMC\n", say(None, 50, 380, "En-tete")),
        say(Some(2), 50, 100, "Troisieme bloc"),
        say(Some(0), 50, 300, "Premier bloc sur deux lignes, avec une infor-"),
        format!("/P <</MCID 0>> BDC\n{}EMC\n", say(None, 50, 285, "mation et la suite.")),
        say(Some(1), 50, 200, "Titre du milieu"),
        say(None, 50, 50, "Sans balise"),
    ]
    .concat();
    let elements = [
        (10, ROOT),
        (11, "<</S/Document/P 10 0 R/Lang(fr)/K[12 0 R 13 0 R 14 0 R]>>"),
        (12, "<</S/Paragraphe/P 11 0 R/Pg 3 0 R/K 0>>"),
        (13, "<</S/H3/P 11 0 R/Pg 3 0 R/K 1>>"),
        (14, "<</S/P/P 11 0 R/Pg 3 0 R/K 2/Lang(en)>>"),
    ];
    let r = read_bytes(&pdf(&content, &elements, &[12, 13, 14], &[], "")).expect("page balisée");
    assert_eq!(
        short(&r.nodes),
        "p(Premier bloc sur deux lignes, avec une information et la suite.) h3(Titre du milieu) p@en(Troisieme bloc) p(Sans balise)"
    );
}

/// Balises trop partielles ou absentes : la lecture ordinaire est gardée.
#[test]
fn hardly_tagged_pages_are_left_alone() {
    let content = [say(Some(0), 50, 300, "Un mot"), say(None, 50, 200, "Tout le reste de la page n'a aucune balise")].concat();
    let elements = [(10, ROOT), (11, "<</S/P/P 10 0 R/Pg 3 0 R/K 0>>")];
    assert!(read_bytes(&pdf(&content, &elements, &[11], &[], "")).is_none());
    assert!(read_bytes(&pdf(&say(None, 50, 200, "Rien"), &[(10, "<</Type/StructTreeRoot>>")], &[], &[], "")).is_none());
}

/// Texte dessiné par un formulaire XObject : il suit le contenu marqué qui l'appelle, ou ses
/// propres numéros s'ils ne se confondent pas avec ceux de la page.
#[test]
fn text_inside_forms() {
    let form = |s: String| format!("<</Type/XObject/Subtype/Form/BBox[0 0 400 400]/StructParents 1/Resources<</Font<</F 5 0 R>>>>/Length {}>>stream\n{s}\nendstream", s.len());
    let extra = [(20, form(say(None, 50, 300, "Dans un formulaire"))), (21, form(say(Some(7), 50, 200, "Numero du formulaire")))];
    let content = format!("{}/P <</MCID 1>> BDC\n/A Do\nEMC\n/B Do\n", say(Some(0), 50, 100, "Dernier bloc de la page"));
    let elements = [
        (10, ROOT),
        (11, "<</S/Sect/P 10 0 R/K[13 0 R 14 0 R 12 0 R]>>"),
        (12, "<</S/P/P 11 0 R/Pg 3 0 R/K 0>>"),
        (13, "<</S/P/P 11 0 R/Pg 3 0 R/K 1>>"),
        (14, "<</S/P/P 11 0 R/Pg 3 0 R/K<</Type/MCR/Pg 3 0 R/Stm 21 0 R/MCID 7>>>>"),
    ];
    let r = read_bytes(&pdf(&content, &elements, &[12, 13, 14], &extra, "/XObject<</A 20 0 R/B 21 0 R>>")).expect("page balisée");
    let s = short(&r.nodes);
    assert!(s.starts_with("p(Dans un formulaire)") && s.contains("(Numero du formulaire)") && s.contains("p(Dernier bloc de la page)"), "{s}");
}

/// Structures bancales : liste sans point pour la porter, case hors d'un tableau, arbre en boucle.
#[test]
fn odd_trees() {
    let content = (0..5).map(|i| say(Some(i), 50, 300 - i * 40, ["Un", "Deux", "Dedans", "Perdue", "Legende"][i as usize])).collect::<String>();
    let elements = [
        (10, ROOT),
        (11, "<</S/Document/P 10 0 R/K[12 0 R 16 0 R 17 0 R 11 0 R]>>"),
        (12, "<</S/L/P 11 0 R/K[13 0 R 14 0 R 15 0 R]>>"),
        (13, "<</S/LI/P 12 0 R/Pg 3 0 R/K 0>>"),
        (14, "<</S/LI/P 12 0 R/Pg 3 0 R/K 1>>"),
        (15, "<</S/L/P 12 0 R/K 18 0 R>>"),
        (18, "<</S/LI/P 15 0 R/Pg 3 0 R/K 2>>"),
        (16, "<</S/TD/P 11 0 R/Pg 3 0 R/K 3>>"),
        (17, "<</S/Table/P 11 0 R/K 19 0 R>>"),
        (19, "<</S/Caption/P 17 0 R/Pg 3 0 R/K 4>>"),
    ];
    let r = read_bytes(&pdf(&content, &elements, &[13, 14, 18, 16, 19], &[], "")).expect("page balisée");
    assert_eq!(short(&r.nodes), "list[item(Un) item[text(Deux) list[item(Dedans)]]] p(Perdue) p(Legende)");
}

/// Pages du corpus sans balises : aucune lecture balisée, donc rien ne change pour elles.
#[test]
fn untagged_corpus() {
    for f in ["01-texte-10p.pdf", "06-scan-sans-texte.pdf", "07-tailles-mixtes-rotation.pdf"] {
        let Some(p) = common::corpus(f) else { continue };
        assert!(read_bytes(&std::fs::read(p).unwrap()).is_none(), "{f}");
    }
}

/// Affiche la lecture de fichiers au choix : `PDFS="a.pdf;b.pdf" cargo test … structure::dump -- --nocapture --ignored`.
#[test]
#[ignore]
fn dump() {
    for f in std::env::var("PDFS").unwrap_or_default().split(';').filter(|s| !s.is_empty()) {
        println!("== {f}\n{}", read_bytes(&std::fs::read(f).unwrap()).map_or("non balisé".into(), |r| format!("{} {}", r.lang, short(&r.nodes))));
    }
}
