//! Phase 2, « Réactions » : une réponse signée et datée, relue après enregistrement ; la même du même auteur se retire.

use crate::common;

use pdfreader_engine as eng;
use pdfreader_engine::annotations as an;

#[test]
fn reactions_on_a_comment() {
    let Some(src) = common::corpus("01-texte-10p.pdf") else {
        eprintln!("corpus absent : test ignoré");
        return;
    };
    let pdfium = common::pdfium();
    let out = std::env::temp_dir().join(format!("pdfreader-reactions-{}.pdf", std::process::id()));
    let note = {
        let doc = eng::open_typed(&pdfium, &src, None).unwrap();
        let mut page = doc.pages().get(0).unwrap();
        let note = an::add_note(&mut page, 300.0, 60.0, "On garde ?", [255, 200, 0], "Camille").unwrap();
        an::add_reply(&mut page, &note, "👍", "Paul").unwrap();
        assert!(an::react(&mut page, &note, "like", "Paul").unwrap().is_some());
        assert!(an::react(&mut page, &note, "love", "Paul").unwrap().is_some());
        assert!(an::react(&mut page, &note, "like", "Dominique").unwrap().is_some());
        // Une seconde fois : seule celle de Paul s'en va.
        assert!(an::react(&mut page, &note, "like", "Paul").unwrap().is_none());
        assert!(an::react(&mut page, &note, "bizarre", "Paul").is_err());
        assert!(an::react(&mut page, "absent", "like", "Paul").is_err());
        drop(page);
        eng::save(&doc, &out, true).unwrap();
        note
    };
    let doc = eng::open_typed(&pdfium, &out, None).unwrap();
    let mut page = doc.pages().get(0).unwrap();
    let list = an::list(&page, 0);
    let mut got: Vec<_> = list.iter().filter(|a| a.reply_to.as_deref() == Some(&note)).map(|a| (a.reaction, a.author.as_str(), a.contents.as_str())).collect();
    got.sort();
    // La réponse « 👍 » écrite à la main reste une réponse.
    assert_eq!(got, [(None, "Paul", "👍"), (Some("like"), "Dominique", "👍"), (Some("love"), "Paul", "❤️")]);
    assert!(list.iter().all(|a| a.created.is_some()));
    // Supprimer le commentaire emporte ses réactions.
    an::delete(&mut page, &note).unwrap();
    assert!(an::list(&page, 0).is_empty());
    std::fs::remove_file(&out).ok();
}
