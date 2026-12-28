//! Phase 2, « Réponses dans les autres lecteurs » : /IRT écrit à l'enregistrement, protégé ou non, sans gêner une signature.

use crate::common;

use lopdf::{Dictionary, Document, LoadOptions, Object};
use pdfium_render::prelude::Pdfium;
use pdfreader_engine as eng;
use pdfreader_engine::annotations as an;
use std::path::PathBuf;

fn temp(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("pdfreader-fils-{name}-{}.pdf", std::process::id()))
}

fn how(password: Option<&str>, incremental: bool, replies_from: u64) -> eng::Saving<'_> {
    eng::Saving { incremental, scrub: false, password, replies_from }
}

/// Réponses telles qu'un autre lecteur les voit : (texte, texte du commentaire visé).
fn threads(bytes: &[u8], password: Option<&str>) -> Vec<(String, String)> {
    let doc = Document::load_mem_with_options(bytes, password.map(LoadOptions::with_password).unwrap_or_default()).unwrap();
    let words = |d: &Dictionary| lopdf::decode_text_string(d.get(b"Contents").unwrap()).unwrap();
    let mut out = Vec::new();
    for page in doc.get_pages().into_values() {
        let Ok(list) = doc.get_dictionary(page).unwrap().get(b"Annots").and_then(|o| doc.dereference(o)).map(|(_, o)| o.as_array().unwrap()) else { continue };
        for o in list {
            let d = doc.dereference(o).unwrap().1.as_dict().unwrap();
            if let Ok(parent) = d.get(b"IRT") {
                assert!(list.contains(parent), "le commentaire visé est sur la page");
                assert_eq!(d.get(b"RT").unwrap(), &Object::Name(b"R".to_vec()));
                assert!(!d.has(b"PDFReaderReplyTo"));
                out.push((words(d), words(doc.get_dictionary(parent.as_reference().unwrap()).unwrap())));
            }
        }
    }
    out
}

fn pair(a: &str, b: &str) -> (String, String) {
    (a.into(), b.into())
}

/// Commente la page 1, répond, réagit, enregistre ; renvoie l'identifiant du commentaire.
fn talk(pdfium: &Pdfium, src: &std::path::Path, out: &std::path::Path, password: Option<&str>, incremental: bool) -> String {
    let doc = eng::open_typed(pdfium, src, password).unwrap();
    let mut page = doc.pages().get(0).unwrap();
    let note = an::add_note(&mut page, 300.0, 60.0, "Déjà vérifié ?", [255, 200, 0], "Camille").unwrap();
    an::add_reply(&mut page, &note, "Oui, été 2026", "Paul").unwrap();
    an::react(&mut page, &note, "like", "Paul").unwrap();
    drop(page);
    eng::save_as(pdfium, &doc, out, &how(password, incremental, 0)).unwrap();
    note
}

#[test]
fn replies_are_linked_when_saved() {
    let (Some(plain), Some(locked)) = (common::corpus("01-texte-10p.pdf"), common::corpus("09-chiffre-aes256.pdf")) else {
        eprintln!("corpus absent : test ignoré");
        return;
    };
    let pdfium = common::pdfium();
    for (name, src, password, incremental) in [("ajout", &plain, None, true), ("complet", &plain, None, false), ("protege", &locked, Some("test1234"), true), ("protege-complet", &locked, Some("test1234"), false)] {
        let out = temp(name);
        let note = talk(&pdfium, src, &out, password, incremental);
        let bytes = std::fs::read(&out).unwrap();
        assert_eq!(bytes.starts_with(&std::fs::read(src).unwrap()), incremental, "{name}");
        let both = [pair("Oui, été 2026", "Déjà vérifié ?"), pair("👍", "Déjà vérifié ?")];
        assert_eq!(threads(&bytes, password), both, "{name}");

        // Relu ici : les mêmes réponses. Une de plus, puis enregistré de nouveau.
        let doc = eng::open_typed(&pdfium, &out, password).unwrap();
        let mut page = doc.pages().get(0).unwrap();
        let list = an::list(&page, 0);
        assert_eq!(list.iter().map(|a| (a.contents.as_str(), a.reply_to.as_deref(), a.reaction)).collect::<Vec<_>>(), [("Déjà vérifié ?", None, None), ("Oui, été 2026", Some(note.as_str()), None), ("👍", Some(note.as_str()), Some("like"))], "{name}");
        an::add_reply(&mut page, &note, "Merci", "Camille").unwrap();
        drop(page);
        let again = temp(&format!("{name}-2"));
        eng::save_as(&pdfium, &doc, &again, &how(password, true, 0)).unwrap();
        assert_eq!(threads(&std::fs::read(&again).unwrap(), password), [both[0].clone(), both[1].clone(), pair("Merci", "Déjà vérifié ?")], "{name}");

        // Supprimer le commentaire emporte ses réponses reliées.
        drop(doc);
        let doc = eng::open_typed(&pdfium, &again, password).unwrap();
        let mut page = doc.pages().get(0).unwrap();
        an::delete(&mut page, &note).unwrap();
        assert!(an::list(&page, 0).is_empty(), "{name}");
        drop((page, doc));
        for f in [out, again] {
            std::fs::remove_file(f).ok();
        }
    }
}

/// Le temps ajouté à l'enregistrement d'un document de mille pages reste imperceptible.
#[test]
fn duration_of_linking_a_thousand_pages() {
    let Some(src) = common::corpus("02-texte-1000p.pdf") else { return };
    let pdfium = common::pdfium();
    let out = temp("mille");
    let t = std::time::Instant::now();
    talk(&pdfium, &src, &out, None, true);
    let took = t.elapsed();
    eprintln!("mille pages : {took:?}");
    assert_eq!(threads(&std::fs::read(&out).unwrap(), None).len(), 2);
    assert!(took.as_secs_f32() < 5.0, "{took:?}");
    std::fs::remove_file(&out).ok();
}

#[test]
fn linked_replies_follow_their_page() {
    let Some(src) = common::corpus("01-texte-10p.pdf") else { return };
    let pdfium = common::pdfium();
    let out = temp("pages");
    let note = talk(&pdfium, &src, &out, None, true);
    let from = eng::open_typed(&pdfium, &out, None).unwrap();
    // Page copiée dans un autre document : le fil est entier, et le reste une fois enregistré.
    let to = pdfium.create_new_pdf().unwrap();
    eng::pages::insert_from(&to, &from, None, 0).unwrap();
    let copy = temp("copie");
    eng::save_as(&pdfium, &to, &copy, &how(None, false, 0)).unwrap();
    assert_eq!(threads(&std::fs::read(&copy).unwrap(), None).len(), 2);
    let doc = eng::open_typed(&pdfium, &copy, None).unwrap();
    assert_eq!(an::list(&doc.pages().get(0).unwrap(), 0).iter().filter(|a| a.reply_to.as_deref() == Some(&note)).count(), 2);
    drop((from, to, doc));
    for f in [out, copy] {
        std::fs::remove_file(f).ok();
    }
}

/// Document signé : la signature reste valide, et rien n'est relié tant que les commentaires n'ont pas changé.
#[test]
fn signed_documents_keep_their_signature() {
    use eng::signatures::{Change, Verdict, check};
    let signed = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/signed/rsa-sha512.pdf");
    let pdfium = common::pdfium();
    let size = std::fs::metadata(&signed).unwrap().len();
    let pages = eng::open_typed(&pdfium, &signed, None).unwrap().pages().len() as usize;
    let before = check(&std::fs::read(&signed).unwrap(), None, pages).unwrap();
    assert_eq!(before[0].verdict, Verdict::Valid);

    let doc = eng::open_typed(&pdfium, &signed, None).unwrap();
    let mut page = doc.pages().get(0).unwrap();
    let note = an::add_note(&mut page, 300.0, 60.0, "Reçu", [255, 200, 0], "Camille").unwrap();
    an::add_reply(&mut page, &note, "Merci", "Paul").unwrap();
    drop(page);
    // Écrit sans lien, comme le faisaient les versions précédentes.
    let old = temp("ancien");
    eng::save(&doc, &old, true).unwrap();
    let out = temp("signe");
    eng::save_as(&pdfium, &doc, &out, &how(None, true, size)).unwrap();
    let bytes = std::fs::read(&out).unwrap();
    assert_eq!(threads(&bytes, None), [pair("Merci", "Reçu")]);
    let report = check(&bytes, None, pages).unwrap();
    assert_eq!(report[0].verdict, Verdict::Valid);
    assert_eq!(report[0].changes, [Change::Comments]);
    drop(doc);

    let doc = eng::open_typed(&pdfium, &old, None).unwrap();
    let same = temp("inchange");
    let length = std::fs::metadata(&old).unwrap().len();
    eng::save_as(&pdfium, &doc, &same, &how(None, true, length)).unwrap();
    assert!(threads(&std::fs::read(&same).unwrap(), None).is_empty());
    drop(doc);
    for f in [old, out, same] {
        std::fs::remove_file(f).ok();
    }
}
