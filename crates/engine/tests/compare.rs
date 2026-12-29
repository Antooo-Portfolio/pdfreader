//! Phase 2, « Comparer deux PDF » : texte ajouté, retiré, remplacé, déplacé, pages, police, aspect.

use lopdf::{Document, Object, Stream, dictionary};
use pdfium_render::prelude::*;
use pdfreader_engine::compare::{Change, ChangeKind, Looks, Texts, look, texts};

use crate::common::{corpus, pdfium};
use ChangeKind::*;

const SENTENCES: [&str; 12] = [
    "Le bailleur loue au locataire un appartement de trois pieces.",
    "Le loyer mensuel est fixe a 850 euros hors charges.",
    "Le depot de garantie correspond a un mois de loyer.",
    "La duree du contrat est de trois ans renouvelables.",
    "Le locataire entretient les lieux et les equipements.",
    "Toute sous-location est interdite sans accord ecrit.",
    "Les travaux importants restent a la charge du proprietaire.",
    "Un etat des lieux est dresse a l'entree et a la sortie.",
    "Le preavis de depart est de trois mois pour le locataire.",
    "Une assurance habitation est obligatoire chaque annee.",
    "Les charges sont regularisees au mois de janvier.",
    "Le present contrat est soumis au droit francais.",
];

/// Une page de 600 × 800 : dessin et images, mesures depuis le haut à gauche.
#[derive(Default, Clone)]
struct Page {
    ops: String,
    images: Vec<u8>,
}

impl Page {
    fn font(mut self, x: f32, y: f32, font: &str, size: f32, t: &str) -> Self {
        let t = t.replace('(', "\\(").replace(')', "\\)");
        self.ops += &format!("BT /{font} {size} Tf {x} {} Td ({t}) Tj ET\n", 800.0 - y);
        self
    }
    fn text(self, x: f32, y: f32, t: &str) -> Self {
        self.font(x, y, "F", 11.0, t)
    }
    fn lines(mut self, y: f32, t: &[&str]) -> Self {
        for (i, l) in t.iter().enumerate() {
            self = self.text(50.0, y + i as f32 * 16.0, l);
        }
        self
    }
    fn raw(mut self, ops: &str) -> Self {
        self.ops += ops;
        self
    }
    /// Carré de 100 points, d'une seule teinte.
    fn image(mut self, x: f32, y: f32, tone: u8) -> Self {
        self.ops += &format!("q 100 0 0 100 {x} {} cm /I{} Do Q\n", 800.0 - y - 100.0, self.images.len());
        self.images.push(tone);
        self
    }
}

fn pdf(pages: &[Page]) -> Vec<u8> {
    let mut d = Document::with_version("1.7");
    let root = d.new_object_id();
    let mut font = |name: &str| d.add_object(dictionary! {"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>name,"Encoding"=>"WinAnsiEncoding"});
    let (regular, bold) = (font("Helvetica"), font("Helvetica-Bold"));
    let mut kids: Vec<Object> = Vec::new();
    for p in pages {
        let mut x = lopdf::Dictionary::new();
        for (i, tone) in p.images.iter().enumerate() {
            let img = d.add_object(Stream::new(dictionary! {"Type"=>"XObject","Subtype"=>"Image","Width"=>4,"Height"=>4,"ColorSpace"=>"DeviceGray","BitsPerComponent"=>8}, vec![*tone; 16]));
            x.set(format!("I{i}"), img);
        }
        let content = d.add_object(Stream::new(dictionary! {}, p.ops.clone().into_bytes()));
        let page = dictionary! {"Type"=>"Page","Parent"=>root,"MediaBox"=>vec![0.into(),0.into(),600.into(),800.into()],"Resources"=>dictionary!{"Font"=>dictionary!{"F"=>regular,"B"=>bold},"XObject"=>x},"Contents"=>content};
        kids.push(d.add_object(page).into());
    }
    d.objects.insert(root, Object::Dictionary(dictionary! {"Type"=>"Pages","Count"=>kids.len() as i64,"Kids"=>kids}));
    let cat = d.add_object(dictionary! {"Type"=>"Catalog","Pages"=>root});
    d.trailer.set("Root", cat);
    let mut b = Vec::new();
    d.save_to(&mut b).unwrap();
    b
}

/// Compare deux documents : texte, puis aspect de chaque paire de pages.
fn run(old: &[Page], new: &[Page]) -> (Texts, Vec<Looks>) {
    run_pdf(&pdf(old), &pdf(new))
}

fn run_pdf(old: &[u8], new: &[u8]) -> (Texts, Vec<Looks>) {
    let pdfium = pdfium();
    let open = |b: &[u8]| -> PdfDocument { pdfium.load_pdf_from_byte_vec(b.to_vec(), None).unwrap() };
    let (a, b) = (open(old), open(new));
    let t = texts(&a, &b).unwrap();
    let l = t.pairs.iter().map(|&(p, q)| look(&a, &b, p, q).unwrap()).collect();
    (t, l)
}

fn brief(c: &[Change]) -> Vec<(ChangeKind, &str, &str)> {
    c.iter().map(|c| (c.kind, c.old_text.as_str(), c.new_text.as_str())).collect()
}

/// Résumé lisible en cas d'échec.
fn short(l: &[Looks]) -> String {
    let zone = |c: &Change| format!("{:?} « {} » {:?} -> {:?}", c.kind, c.new_text, c.old.iter().map(|p| &p.rects).collect::<Vec<_>>(), c.new.iter().map(|p| &p.rects).collect::<Vec<_>>());
    l.iter().map(|l| format!("\nvérifiée {} : {:#?}", l.checked, l.changes.iter().take(8).map(zone).collect::<Vec<_>>())).collect()
}

/// Aucune différence d'aspect, toutes les pages vérifiées.
fn plain(l: &[Looks]) -> bool {
    l.iter().all(|l| l.checked && l.changes.is_empty())
}

fn contract() -> Page {
    Page::default().font(50.0, 60.0, "B", 16.0, "Contrat de location").lines(100.0, &SENTENCES).raw("0.5 w 50 720 500 0 re S\n")
}

#[test]
fn identical_documents_have_no_difference() {
    let (t, l) = run(&[contract(), contract().image(50.0, 400.0, 80)], &[contract(), contract().image(50.0, 400.0, 80)]);
    assert!(t.changes.is_empty() && plain(&l), "{:#?} {}", t.changes, short(&l));
    assert_eq!(t.pairs, [(Some(0), Some(0)), (Some(1), Some(1))]);
    assert_eq!(t.old_words, t.same_words);
}

#[test]
fn words_added_removed_and_replaced() {
    let mut s = SENTENCES;
    s[1] = "Le loyer mensuel est fixe a 920 euros hors charges.";
    s[4] = "Le locataire entretient soigneusement les lieux et les equipements.";
    s[9] = "Une assurance est obligatoire chaque annee.";
    let new = Page::default().font(50.0, 60.0, "B", 16.0, "Contrat de location").lines(100.0, &s).raw("0.5 w 50 720 500 0 re S\n");
    let (t, l) = run(&[contract()], &[new]);
    assert_eq!(brief(&t.changes), [(Replaced, "850", "920"), (Added, "", "soigneusement"), (Removed, "habitation", "")]);
    // Zones justes, et endroit donné des deux côtés.
    let c = &t.changes[0];
    assert_eq!((c.old.len(), c.old[0].rects.len(), c.old[0].page), (1, 1, 0));
    assert!((c.old[0].rects[0][1] - 107.0).abs() < 6.0 && c.old[0].rects[0][2] < 25.0, "{c:?}");
    assert!(t.changes[1].old_at.0 == 0 && (t.changes[1].old_at.1 - 155.0).abs() < 8.0, "{:?}", t.changes[1]);
    // Le reste de la page est identique : rien de plus à signaler.
    assert!(plain(&l), "{}", short(&l));
}

/// Le même texte, coupé autrement en lignes et en pages, avec un mot coupé et une ligature.
#[test]
fn reflowed_text_is_not_a_difference() {
    let all: Vec<&str> = SENTENCES.iter().flat_map(|s| s.split(' ')).collect();
    let flow = |per_line: usize, per_page: usize| -> Vec<Page> {
        let lines: Vec<String> = all.chunks(per_line).map(|c| c.join(" ")).collect();
        lines.chunks(per_page).map(|p| Page::default().lines(150.0, &p.iter().map(String::as_str).collect::<Vec<_>>())).collect()
    };
    let (t, _) = run(&flow(9, 40), &flow(6, 7));
    assert!(t.changes.is_empty(), "{:#?}", t.changes);
    // Les repères de défilement avancent des deux côtés, jusqu'aux dernières pages.
    assert!(t.anchors.len() >= 3 && t.anchors.last().unwrap().2 >= 2, "{:?}", t.anchors);
    assert!(t.anchors.windows(2).all(|w| (w[0].0, w[0].1) < (w[1].0, w[1].1) && (w[0].2, w[0].3) < (w[1].2, w[1].3)));

    let (t, _) = run(&[Page::default().lines(200.0, &["Le proprietaire accepte les conditions generales."])], &[Page::default().lines(200.0, &["Le proprie-", "taire accepte les conditions gene-", "rales."])]);
    assert!(t.changes.is_empty(), "{:#?}", t.changes);
    // Un vrai tiret, coupé en bout de ligne d'un seul côté.
    let (t, _) = run(&[Page::default().lines(200.0, &["Toute sous-location est interdite."])], &[Page::default().lines(200.0, &["Toute sous-", "location est interdite."])]);
    assert!(t.changes.is_empty(), "{:#?}", t.changes);
}

#[test]
fn moved_paragraph() {
    let mut s = SENTENCES.to_vec();
    let p = s.remove(2);
    s.insert(8, p);
    let (t, _) = run(&[Page::default().lines(100.0, &SENTENCES)], &[Page::default().lines(100.0, &s)]);
    assert_eq!(brief(&t.changes), [(Moved, SENTENCES[2], SENTENCES[2])]);
    assert!(t.changes[0].old_at.1 < t.changes[0].new_at.1);
}

/// Un paragraphe entier ajouté commence au début de sa phrase, pas au milieu de la précédente.
#[test]
fn added_sentence_starts_where_it_should() {
    let old = ["Le loyer est du le premier du mois.", "Le reste est inchange."];
    let new = ["Le loyer est du le premier du mois.", "Le loyer est revise chaque annee.", "Le reste est inchange."];
    let (t, _) = run(&[Page::default().lines(200.0, &old)], &[Page::default().lines(200.0, &new)]);
    assert_eq!(brief(&t.changes), [(Added, "", "Le loyer est revise chaque annee.")]);
}

#[test]
fn rewritten_sentence_is_one_change() {
    let old = ["Avant tout.", "Le client peut resilier son abonnement a tout moment par courrier.", "Apres tout."];
    let new = ["Avant tout.", "Toute resiliation demandee par le client prend effet sous trente jours.", "Apres tout."];
    let (t, _) = run(&[Page::default().lines(200.0, &old)], &[Page::default().lines(200.0, &new)]);
    assert!(t.changes.len() <= 2 && t.changes.iter().all(|c| c.kind == Replaced), "{:#?}", brief(&t.changes));
}

/// En-têtes et numéros de page : une page de plus ne les fait pas tous changer.
#[test]
fn running_headers_are_compared_once() {
    let doc = |n: usize, title: &str, skip: Option<usize>| -> Vec<Page> {
        (0..n)
            .filter(|i| Some(*i) != skip)
            .enumerate()
            .map(|(p, i)| {
                let body: Vec<String> = (0..12).map(|k| format!("Article {i}{k} qui parle du sujet {} et de sa suite {}.", i * 31 + k, k * 17 + i)).collect();
                Page::default().text(50.0, 40.0, title).lines(150.0, &body.iter().map(String::as_str).collect::<Vec<_>>()).text(280.0, 770.0, &format!("Page {}", p + 1))
            })
            .collect()
    };
    let (t, l) = run(&doc(6, "Rapport annuel version 1", Some(2)), &doc(6, "Rapport annuel version 2", None));
    let c = brief(&t.changes);
    assert_eq!(t.changes.len(), 2, "{c:#?}");
    assert_eq!(c[0], (Replaced, "1", "2"));
    assert!(t.changes[0].repeated);
    assert_eq!((t.changes[1].kind, t.changes[1].new[0].page), (PageAdded, 2));
    assert!(t.changes[1].new_text.contains("Article 20"));
    assert_eq!(t.pairs, [(Some(0), Some(0)), (Some(1), Some(1)), (Some(2), Some(3)), (Some(3), Some(4)), (Some(4), Some(5))]);
    assert!(plain(&l), "{}", short(&l));
}

#[test]
fn drawings_images_and_colours() {
    let old = contract().image(50.0, 400.0, 80).raw("1 0 0 rg 300 300 80 40 re f\n");
    let new = contract().image(50.0, 400.0, 200).raw("0 0 1 rg 300 300 80 40 re f 0 g 2 w 50 200 m 250 200 l S\n");
    let (t, l) = run(&[old], &[new]);
    assert!(t.changes.is_empty());
    let c = &l[0].changes;
    assert!(l[0].checked && c.len() == 3 && c.iter().all(|c| c.kind == Look), "{c:#?}");
    let near = |r: [f32; 4], w: [f32; 4]| r.iter().zip(w).all(|(a, b)| (a - b).abs() <= 6.0);
    for want in [[50.0, 400.0, 100.0, 100.0], [300.0, 460.0, 80.0, 40.0], [50.0, 598.0, 200.0, 4.0]] {
        assert!(c.iter().any(|c| near(c.new[0].rects[0], want)), "{want:?} {c:#?}");
    }
}

/// Décalage de toute la page (marge différente) : pas une différence d'aspect.
#[test]
fn shifted_page_is_the_same() {
    let shift = Page { ops: format!("1 0 0 1 7.3 -11.6 cm\n{}", contract().ops), images: Vec::new() };
    let (t, l) = run(&[contract()], &[shift]);
    assert!(t.changes.is_empty() && plain(&l), "{}", short(&l));
}

/// Trois lignes ajoutées en haut : le texte descend, le logo reste en place, une image disparaît.
#[test]
fn text_slides_around_a_fixed_logo() {
    let long: Vec<&str> = SENTENCES.iter().chain(&SENTENCES[..8]).copied().collect();
    let mut more = vec!["Une premiere clause nouvelle entre ici.", "Une deuxieme clause la suit.", "Une troisieme enfin."];
    more.extend(&long);
    let page = |t: &[&str]| Page::default().image(450.0, 20.0, 60).lines(150.0, t);
    let (t, l) = run(&[page(&long)], &[page(&more)]);
    assert_eq!(t.changes.len(), 1, "{:#?}", brief(&t.changes));
    assert!(plain(&l), "{}", short(&l));
    let (_, l) = run(&[page(&long).image(300.0, 600.0, 10)], &[page(&more)]);
    assert!(l[0].checked && l[0].changes.len() == 1 && l[0].changes[0].kind == Look, "{}", short(&l));
    assert!((l[0].changes[0].old[0].rects[0][1] - 600.0).abs() < 6.0, "{}", short(&l));
}

#[test]
fn bold_and_larger_text() {
    let line = |f: &str, size: f32| Page::default().lines(100.0, &SENTENCES).text(50.0, 400.0, "Le prix est de").font(130.0, 400.0, f, size, "deux mille euros").text(300.0, 400.0, "par an.");
    let (t, l) = run(&[line("F", 11.0)], &[line("B", 11.0)]);
    assert!(t.changes.is_empty());
    assert_eq!(brief(&l[0].changes), [(Format, "deux mille euros", "deux mille euros")], "{}", short(&l));
    let (_, l) = run(&[line("F", 11.0)], &[line("F", 14.0)]);
    assert_eq!(l[0].changes.iter().filter(|c| c.kind == Format).count(), 1, "{}", short(&l));
}

/// Texte qui glisse : les images sont relevées des deux côtés, reconnues par leur contenu.
#[test]
fn pictures_of_reflowed_pages() {
    let long: Vec<&str> = SENTENCES.iter().chain(&SENTENCES[..8]).copied().collect();
    let mut more = long.clone();
    more.splice(10..10, ["Une premiere clause nouvelle entre ici.", "Une deuxieme clause la suit.", "Une troisieme enfin."]);
    let (t, l) = run(&[Page::default().lines(100.0, &long).image(50.0, 600.0, 10)], &[Page::default().lines(100.0, &more).image(50.0, 650.0, 10).image(300.0, 650.0, 99)]);
    assert!(t.changes.iter().all(|c| c.kind == Added), "{:#?}", brief(&t.changes));
    assert!(!l[0].checked, "{}", short(&l));
    assert_eq!((l[0].old_pictures.len(), l[0].new_pictures.len()), (1, 2));
    assert_eq!(l[0].old_pictures[0].id, l[0].new_pictures[0].id);
    assert_ne!(l[0].old_pictures[0].id, l[0].new_pictures[1].id);
}

/// Pages sans texte : la page ajoutée au milieu est reconnue par son image.
#[test]
fn pages_without_text() {
    let p = |x: f32, tone: u8| Page::default().image(x, 100.0, tone).image(400.0 - x, 500.0, tone).raw(&format!("0 g {x} 300 200 60 re f\n"));
    let old = [p(50.0, 10), p(150.0, 90), p(250.0, 30)];
    let new = [p(50.0, 10), p(350.0, 60), p(150.0, 90), p(250.0, 30)];
    let (t, l) = run(&old, &new);
    assert_eq!(brief(&t.changes), [(PageAdded, "", "")]);
    assert_eq!(t.changes[0].new[0].page, 1);
    assert_eq!(t.pairs, [(Some(0), Some(0)), (Some(1), Some(2)), (Some(2), Some(3))]);
    assert!(plain(&l), "{}", short(&l));
}

/// Les commentaires ne comptent pas ; un champ rempli, si.
#[test]
fn comments_are_ignored_and_form_values_are_not() {
    let (Some(text), Some(form)) = (corpus("01-texte-10p.pdf"), corpus("08-formulaire-acroform.pdf")) else { return };
    let (text, form) = (std::fs::read(text).unwrap(), std::fs::read(form).unwrap());
    let (noted, filled) = {
        let pdfium = pdfium();
        let doc = pdfium.load_pdf_from_byte_slice(&text, None).unwrap();
        let mut page = doc.pages().get(0).unwrap();
        pdfreader_engine::add_highlight(&mut page, &[[60.0, 600.0, 300.0, 640.0]], (255, 230, 0), "Test").unwrap();
        pdfreader_engine::annotations::add_note(&mut page, 300.0, 400.0, "Note", [255, 200, 0], "Test").unwrap();
        drop(page);
        let noted = doc.save_to_bytes().unwrap();
        let doc = pdfium.load_pdf_from_byte_slice(&form, None).unwrap();
        let page = doc.pages().get(0).unwrap();
        let first = pdfreader_engine::fill::fields(&doc, &page, 0).remove(0);
        pdfreader_engine::fill::set_field(&doc, &page, first.index, &pdfreader_engine::fill::FieldInput::Text { value: "Durand Anne".into() }).unwrap();
        drop(page);
        (noted, doc.save_to_bytes().unwrap())
    };
    let (t, l) = run_pdf(&text, &noted);
    assert!(t.changes.is_empty() && plain(&l), "{}", short(&l));
    let (t, l) = run_pdf(&form, &filled);
    assert!(t.changes.is_empty() && l[0].checked && l[0].changes.len() == 1, "{:#?} {}", t.changes, short(&l));
}

/// Chaque document du corpus, comparé à lui-même : rien, quelles que soient ses pages (tournées, sans
/// texte, en japonais, transparentes).
#[test]
fn every_corpus_document_equals_itself() {
    for name in ["01-texte-10p", "03-courier-non-embarquee", "04-vectoriel-transparence", "05-cjk-non-embarque", "06-scan-sans-texte", "07-tailles-mixtes-rotation", "08-formulaire-acroform", "13-formulaire-calculs", "15-formulaire-a-plat"] {
        let Some(f) = corpus(&format!("{name}.pdf")) else { continue };
        let f = std::fs::read(f).unwrap();
        let (t, l) = run_pdf(&f, &f);
        assert!(t.changes.is_empty() && plain(&l), "{name} {:#?} {}", brief(&t.changes), short(&l));
        assert!(t.pairs.iter().all(|(p, q)| p == q), "{name} {:?}", t.pairs);
    }
}

/// Mille pages, dont une retirée et une déplacée : juste et rapide.
#[test]
fn a_thousand_pages() {
    let Some(f) = corpus("02-texte-1000p.pdf") else { return };
    let f = std::fs::read(f).unwrap();
    let pdfium = pdfium();
    let old = pdfium.load_pdf_from_byte_slice(&f, None).unwrap();
    let new = pdfium.load_pdf_from_byte_slice(&f, None).unwrap();
    new.pages().get(500).unwrap().delete().unwrap();
    let t0 = std::time::Instant::now();
    let t = texts(&old, &new).unwrap();
    eprintln!("1000 pages : {:?}, {} mots", t0.elapsed(), t.old_words);
    assert!(t.changes.len() == 1 && t.changes[0].kind == PageRemoved && t.changes[0].old[0].page == 500, "{:#?}", brief(&t.changes));
    assert_eq!(t.pairs.len(), 999);
    let t0 = std::time::Instant::now();
    for &(p, q) in &t.pairs[495..515] {
        assert!(plain(&[look(&old, &new, p, q).unwrap()]));
    }
    eprintln!("aspect, 20 pages : {:?}", t0.elapsed());
}

/// Le contrat du corpus : une ligne par vraie différence, et rien d'autre.
#[test]
fn two_versions_of_a_contract() {
    let (Some(a), Some(b)) = (corpus("16-contrat-v1.pdf"), corpus("17-contrat-v2.pdf")) else { return };
    let (t, l) = run_pdf(&std::fs::read(a).unwrap(), &std::fs::read(b).unwrap());
    assert_eq!(t.changes.iter().map(|c| c.kind).collect::<Vec<_>>(), [Replaced, Added, Removed, Moved, PageAdded], "{:#?}", brief(&t.changes));
    let c = brief(&t.changes);
    assert_eq!((c[0], c[1]), ((Replaced, "850", "920"), (Added, "", "soigneusement")));
    // Page ajoutée à la fin : sa place dans l'ancienne version est le bas de la dernière page.
    assert!(t.changes[4].old_at.0 == 1 && t.changes[4].old_at.1 > 800.0, "{:?}", t.changes[4].old_at);
    assert!(c[2].1.starts_with("Les animaux") && c[2].1.ends_with("l'immeuble."), "{c:#?}");
    assert!(l[0].changes.is_empty(), "{}", short(&l));
    assert_eq!(l[1].changes.iter().map(|c| c.kind).collect::<Vec<_>>(), [Format, Look], "{}", short(&l));
}

/// Plan de cinq mètres de côté : comparé quand même, vite et sans épuiser la mémoire.
#[test]
fn a_giant_page() {
    let plan = |extra: &str| {
        let mut d = Document::load_mem(&pdf(&[Page::default().raw(&format!("60 w 1000 1000 9000 9000 re S {extra}"))])).unwrap();
        let page = d.page_iter().next().unwrap();
        d.get_object_mut(page).unwrap().as_dict_mut().unwrap().set("MediaBox", vec![0.into(), 0.into(), 14000.into(), 14000.into()]);
        let mut b = Vec::new();
        d.save_to(&mut b).unwrap();
        b
    };
    let (_, l) = run_pdf(&plan(""), &plan("3000 3000 2000 1000 re f"));
    assert!(l[0].checked && l[0].changes.len() == 1, "{}", short(&l));
    let r = l[0].changes[0].new[0].rects[0];
    assert!((r[0] - 3000.0).abs() < 60.0 && (r[1] - 10_000.0).abs() < 60.0 && (r[2] - 2000.0).abs() < 100.0, "{r:?}");
}
