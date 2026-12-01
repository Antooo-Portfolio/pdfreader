//! Phase 2, « Nettoyer le document » et « Exporter en texte » : métadonnées, pièces jointes,
//! scripts, commentaires, signets et texte invisible retirés du fichier, le reste intact ; texte
//! brut des pages.

mod common;

use lopdf::Object;
use pdfium_render::prelude::*;
use pdfreader_engine as eng;
use pdfreader_engine::clean::{CleanOptions, clean, remove_hidden_text};
use pdfreader_engine::ocr::{OcrWord, add_layer};
use pdfreader_engine::pagetext::FontCache;

const ALL: CleanOptions = CleanOptions { metadata: true, attachments: true, scripts: true, comments: true, bookmarks: true, hidden_text: true };

/// Une clé figure-t-elle dans un dictionnaire du fichier (dictionnaires imbriqués compris) ?
fn has_key(bytes: &[u8], key: &[u8]) -> bool {
    fn deep(o: &Object, key: &[u8]) -> bool {
        match o {
            Object::Dictionary(d) => d.has(key) || d.iter().any(|(_, v)| deep(v, key)),
            Object::Stream(s) => s.dict.has(key) || s.dict.iter().any(|(_, v)| deep(v, key)),
            Object::Array(a) => a.iter().any(|v| deep(v, key)),
            _ => false,
        }
    }
    let doc = lopdf::Document::load_mem(bytes).unwrap();
    doc.objects.values().any(|o| deep(o, key))
}

fn names(bytes: &[u8], key: &[u8]) -> usize {
    let doc = lopdf::Document::load_mem(bytes).unwrap();
    doc.objects.values().filter(|o| o.as_dict().ok().and_then(|d| d.get(b"Subtype").ok()).and_then(|n| n.as_name().ok()) == Some(key)).count()
}

#[test]
fn clean_removes_hidden_information() {
    let (Some(text), Some(att), Some(calc)) = (common::corpus("01-texte-10p.pdf"), common::corpus("12-pieces-jointes.pdf"), common::corpus("13-formulaire-calculs.pdf")) else {
        eprintln!("corpus absent : test ignoré");
        return;
    };
    let pdfium = common::pdfium();
    let dir = std::env::temp_dir().join(format!("pdfreader-clean-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let reopen = |bytes: &[u8], name: &str| {
        let p = dir.join(name);
        std::fs::write(&p, bytes).unwrap();
        p
    };

    // --- Pièces jointes : retirées du fichier ; le contenu des pages ne change pas. ---
    let src = std::fs::read(&att).unwrap();
    assert!(has_key(&src, b"EmbeddedFiles"));
    let (out, rep) = clean(&src, &CleanOptions { attachments: true, ..Default::default() }).unwrap();
    eprintln!("pièces jointes : {rep:?}");
    assert!(rep.attachments >= 3, "{rep:?}");
    assert!(!has_key(&out, b"EmbeddedFiles") && !has_key(&out, b"EF") && names(&out, b"FileAttachment") == 0, "pièce jointe encore dans le fichier");
    let p = reopen(&out, "sans-pj.pdf");
    let (a, b) = (eng::open_typed(&pdfium, &att, None).unwrap(), eng::open_typed(&pdfium, &p, None).unwrap());
    assert_eq!(eng::navigation::attachments(&b).len(), 0);
    assert!(!eng::navigation::attachments(&a).is_empty());
    assert_eq!(eng::render_page(&a.pages().get(0).unwrap(), 1.0).unwrap().rgba, eng::render_page(&b.pages().get(0).unwrap(), 1.0).unwrap().rgba);
    drop((a, b));

    // --- Scripts : calculs et actions automatiques retirés ; champs gardés. ---
    let src = std::fs::read(&calc).unwrap();
    assert!(has_key(&src, b"AA") || has_key(&src, b"JS"), "le formulaire de calcul a des scripts");
    let (out, rep) = clean(&src, &CleanOptions { scripts: true, ..Default::default() }).unwrap();
    eprintln!("scripts : {rep:?}");
    assert!(rep.scripts >= 1 && !has_key(&out, b"AA") && !has_key(&out, b"JavaScript"));
    let p = reopen(&out, "sans-scripts.pdf");
    let d = eng::open_typed(&pdfium, &p, None).unwrap();
    let before = eng::open_typed(&pdfium, &calc, None).unwrap();
    assert_eq!(eng::fill::fields(&d, &d.pages().get(0).unwrap(), 0).len(), eng::fill::fields(&before, &before.pages().get(0).unwrap(), 0).len(), "champs gardés");
    drop((d, before));

    // --- Métadonnées, commentaires, signets, texte invisible ; liens et rendu intacts. ---
    let doc = eng::open_typed(&pdfium, &text, None).unwrap();
    let mut page = doc.pages().get(0).unwrap();
    let clean_render = eng::render_page(&page, 1.0).unwrap();
    eng::annotations::add_markup(&mut page, "highlight", &[[100.0, 700.0, 300.0, 712.0]], [255, 230, 0], 0.5, "Test").unwrap();
    eng::annotations::add_note(&mut page, 400.0, 100.0, "remarque confidentielle", [255, 230, 0], "Test").unwrap();
    let words = vec![vec![OcrWord { text: "invisible".into(), x: 100.0, y: 760.0, w: 60.0, h: 10.0 }, OcrWord { text: "caché".into(), x: 170.0, y: 760.0, w: 40.0, h: 10.0 }]];
    add_layer(&doc, &page, &mut FontCache::new(), &words).unwrap();
    drop(page);
    let src = doc.save_to_bytes().unwrap();
    drop(doc);
    assert!(lopdf::Document::load_mem(&src).unwrap().trailer.get(b"Info").is_ok(), "le document a des métadonnées");

    // Texte invisible : retiré par PDFium avant la réécriture (comme le fait l'hôte).
    let d = pdfium.load_pdf_from_byte_vec(src.clone(), None).unwrap();
    let n = remove_hidden_text(&d).unwrap();
    assert_eq!(n, 2, "deux mots invisibles retirés");
    let src2 = d.save_to_bytes().unwrap();
    drop(d);
    let (out, rep) = clean(&src2, &ALL).unwrap();
    eprintln!("tout : {rep:?}");
    assert!(rep.metadata && rep.bookmarks && rep.comments >= 2, "{rep:?}");
    let lo = lopdf::Document::load_mem(&out).unwrap();
    assert!(lo.trailer.get(b"Info").is_err(), "/Info encore là");
    assert!(!has_key(&out, b"Metadata") && !has_key(&out, b"Outlines"));
    assert_eq!(names(&out, b"Highlight") + names(&out, b"Text") + names(&out, b"Popup"), 0, "commentaires encore là");
    assert!(!out.windows(b"confidentielle".len()).any(|w| w == b"confidentielle"), "texte de la note encore là");
    let p = reopen(&out, "propre.pdf");
    let d = eng::open_typed(&pdfium, &p, None).unwrap();
    let pg = d.pages().get(0).unwrap();
    assert!(eng::annotations::list(&pg, 0).is_empty());
    assert!(eng::reading::bookmarks(&d).is_empty());
    assert!(!eng::text_layer(&pg).unwrap().into_iter().flatten().any(|w| w.t.contains("invisible") || w.t.contains("caché")));
    assert_eq!(eng::render_page(&pg, 1.0).unwrap().rgba, clean_render.rgba, "aspect de la page inchangé");
    assert_eq!(d.pages().len(), 10);
    drop((pg, d));

    // --- Export en texte. ---
    let d = eng::open_typed(&pdfium, &text, None).unwrap();
    let all = eng::export::text(&d, &[]).unwrap();
    assert!(all.contains("Texte simple — page 1") && all.contains("Texte simple — page 10"), "{}", &all[..200.min(all.len())]);
    assert!(all.match_indices('\n').all(|(i, _)| i > 0 && all.as_bytes()[i - 1] == b'\r'), "fins de ligne CR LF");
    let two = eng::export::text(&d, &[1]).unwrap();
    assert!(two.contains("page 2") && !two.contains("page 1\r") && !two.contains("— page 3"));
    drop(d);

    let _ = std::fs::remove_dir_all(&dir);
}
