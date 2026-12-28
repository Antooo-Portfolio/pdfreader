//! Tous les tests du moteur dans un seul programme : un seul assemblage final au lieu d'un par
//! fichier. Un fichier ajouté dans ce dossier doit être déclaré ici (vérifié par `all_files_are_run`).

mod articles;
mod common;

mod annotations;
mod audit;
mod backdrop;
mod clean;
mod compare;
mod compress;
mod create;
mod crop;
mod detect;
mod export;
mod fileannot;
mod bates;
mod reactions;
mod threads;
mod fill;
mod follow;
mod formedit;
mod images;
mod keepcontent;
mod keepcorpus;
mod labels;
mod layers;
mod layerview;
mod links;
mod metadata;
mod ocr;
mod office;
mod pageimages;
mod pages;
mod pagetext;
mod paragraph;
mod pptx;
mod print;
mod reading;
mod redact;
mod redactleak;
mod replace;
mod rotation;
mod scanner;
mod scans;
mod pubsec;
mod security;
mod sign;
mod signatures;
mod spelling;
mod stamp;
mod stamps;
mod structure;
mod textedit;
mod word;
mod xlsx;

/// Un fichier de test oublié ici ne serait jamais lancé, sans que rien ne le dise.
#[test]
fn all_files_are_run() {
    let declared = include_str!("all.rs");
    for f in std::fs::read_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests")).unwrap() {
        let name = f.unwrap().file_name().into_string().unwrap();
        if let Some(n) = name.strip_suffix(".rs").filter(|n| *n != "all") {
            assert!(declared.lines().any(|l| l == format!("mod {n};")), "tests/{name} n'est pas déclaré dans tests/all.rs");
        }
    }
}
