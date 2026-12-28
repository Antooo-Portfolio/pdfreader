//! Phase 2, « Protéger par certificat » : seuls les destinataires ouvrent, droits par personne, protection remise à
//! l'enregistrement, documents plus anciens (AES-128, RC4) et fichiers faits par un autre logiciel.

use crate::common;

use std::path::PathBuf;

use pdfium_render::prelude::*;
use pdfreader_engine as eng;
use pdfreader_engine::certs::{self, NewIdentity, Recipient, Source};
use pdfreader_engine::pubsec::{self, Seal, Sealing};
use pdfreader_engine::security::{Allowed, full_rights, plain_bytes};

const PASSWORD: &str = "essai-pubsec";

struct Person {
    source: Source,
    certificate: PathBuf,
}

/// Identité dans un fichier .pfx et son certificat public : rien n'est mis dans Windows.
fn person(dir: &std::path::Path, name: &str) -> Person {
    let pfx = dir.join(format!("{name}.pfx"));
    certs::create(&NewIdentity { name: name.into(), organization: String::new(), email: String::new(), file: Some((pfx.clone(), PASSWORD.into())) }).unwrap();
    let source = Source::File { path: pfx, password: PASSWORD.into() };
    let certificate = dir.join(format!("{name}.cer"));
    certs::save_public(&source, &certificate).unwrap();
    Person { source, certificate }
}

fn text(doc: &PdfDocument) -> String {
    eng::text_layer(&doc.pages().get(0).unwrap()).unwrap().iter().flatten().map(|w| w.t.clone()).collect()
}

fn holds(bytes: &[u8], what: &[u8]) -> bool {
    bytes.windows(what.len()).any(|w| w == what)
}

#[test]
fn sealed_for_people() {
    let Some(src) = common::corpus("01-texte-10p.pdf") else {
        eprintln!("corpus absent : test ignoré");
        return;
    };
    let pdfium = common::pdfium();
    let dir = std::env::var("PDFREADER_PUBSEC_OUT").map(PathBuf::from).unwrap_or_else(|_| std::env::temp_dir().join(format!("pdfreader-pubsec-{}", std::process::id())));
    std::fs::create_dir_all(&dir).unwrap();
    let (author, reader, other) = (person(&dir, "Auteur"), person(&dir, "Lectrice"), person(&dir, "Autre"));
    let file = |p: &Person| Recipient::File { path: p.certificate.clone() };
    assert_eq!(certs::describe(&file(&reader)).unwrap().name, "Lectrice");
    assert_eq!(certs::describe(&file(&reader)).unwrap().problem, None);
    assert!(certs::describe(&Recipient::File { path: src.clone() }).unwrap_err().to_string().contains("bad_certificate"));

    let allowed = Allowed { print: true, print_high_quality: false, copy: false, annotate: true, fill_forms: true, modify: false };
    let seal = Seal::new(&Sealing { owners: vec![file(&author)], readers: vec![file(&reader)], allowed: Some(allowed) }).unwrap();
    let plain = std::fs::read(&src).unwrap();
    let sealed = seal.close(&plain).unwrap();
    std::fs::write(dir.join("protege.pdf"), &sealed).unwrap();
    assert!(pubsec::is_sealed(&sealed) && !pubsec::is_sealed(&plain));
    assert!(!holds(&sealed, b"Texte simple"), "rien en clair");

    // L'auteur a tous les droits, la lectrice ceux qu'il lui donne, les autres n'ouvrent pas.
    let load = |bytes: &[u8], who: &Person| {
        let (work, seal) = pubsec::open(bytes.to_vec(), Some(&who.source), None).unwrap();
        assert!(!holds(&work, b"Texte simple"));
        (pdfium.load_pdf_from_byte_vec(work, Some(&seal.password.clone())).unwrap(), seal)
    };
    let (doc, _) = load(&sealed, &author);
    assert!(full_rights(&doc) && doc.pages().len() == 10 && text(&doc).contains("page 1"));
    let (doc, seal) = load(&sealed, &reader);
    let p = eng::permissions(&doc);
    assert!(p.print && !p.print_high_quality && !p.copy && !p.modify && p.annotate && p.fill_forms, "{p:?}");
    assert_eq!(pubsec::open(sealed.clone(), Some(&other.source), None).unwrap_err().to_string(), "certificate_required");
    let wrong = Source::File { path: dir.join("Lectrice.pfx"), password: "non".into() };
    assert!(pubsec::open(sealed.clone(), Some(&wrong), None).unwrap_err().to_string().contains("wrong_password"));

    // La lectrice commente et enregistre : la protection et les droits de chacun restent.
    let mut page = doc.pages().get(0).unwrap();
    page.annotations_mut().create_text_annotation("Remarque").unwrap();
    drop(page);
    let mut work = Vec::new();
    doc.save_to_writer_with_flags(&mut work, 1).unwrap();
    let again = seal.close(&work).unwrap();
    assert!(!holds(&again, b"Texte simple") && !holds(&again, b"Standard"));
    std::fs::write(dir.join("commente.pdf"), &again).unwrap();
    // Rouvert dans la même session, sans l'identité.
    let (_, same) = pubsec::open(again.clone(), Some(&other.source), Some(&seal)).unwrap();
    assert_ne!(same.password, "");
    let (doc, _) = load(&again, &author);
    assert!(full_rights(&doc));
    assert_eq!(doc.pages().get(0).unwrap().annotations().len(), 1);
    let (doc, _) = load(&again, &reader);
    assert!(!full_rights(&doc));

    // L'auteur retire la protection.
    let (doc, _) = load(&again, &author);
    let clear = plain_bytes(&doc).unwrap();
    assert!(text(&pdfium.load_pdf_from_byte_vec(clear, None).unwrap()).contains("page 1"));

    assert!(Seal::new(&Sealing { owners: vec![], readers: vec![], allowed: None }).unwrap_err().to_string().contains("no_recipient"));
    if std::env::var("PDFREADER_PUBSEC_OUT").is_err() {
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

/// Fichiers faits par pyHanko (`PDFREADER_PUBSEC_IN` : dossier avec `essai.pfx` et des PDF).
#[test]
#[ignore]
fn files_from_elsewhere() {
    let dir = PathBuf::from(std::env::var("PDFREADER_PUBSEC_IN").unwrap());
    let pdfium = common::pdfium();
    let source = Source::File { path: dir.join("essai.pfx"), password: PASSWORD.into() };
    let mut seen = 0;
    for f in std::fs::read_dir(&dir).unwrap().flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "pdf")) {
        let bytes = std::fs::read(&f).unwrap();
        let name = f.file_name().unwrap().to_string_lossy().into_owned();
        let (work, seal) = pubsec::open(bytes, Some(&source), None).unwrap_or_else(|e| panic!("{name} : {e:#}"));
        let doc = pdfium.load_pdf_from_byte_vec(work.clone(), Some(&seal.password.clone())).unwrap();
        println!("{name} : {} pages, {:?}, {:?}", doc.pages().len(), eng::permissions(&doc), text(&doc).chars().take(40).collect::<String>());
        assert!(text(&doc).contains("page 1"), "{name}");
        std::fs::create_dir_all(dir.join("rendus")).unwrap();
        std::fs::write(dir.join("rendus").join(&name), seal.close(&work).unwrap()).unwrap();
        seen += 1;
    }
    assert!(seen > 0);
}
