//! Phase 2, « Créer un PDF depuis Word, Excel ou PowerPoint ».
#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use pdfreader_engine::office::{self, How, Kind, Tool};

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("pdfreader-test-office-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

const PLAIN: How = How { tool: Tool::Office, one_page_wide: false };

/// Refusés avant de lancer un logiciel ; rien n'est écrit, ni laissé derrière.
#[test]
fn unsuitable_files_are_refused_first() {
    let d = dir("refus");
    let try_one = |name: &str, bytes: &[u8]| {
        let source = d.join(name);
        std::fs::write(&source, bytes).unwrap();
        office::convert(&source, &d.join("sortie.pdf"), &d.join("travail"), PLAIN, &AtomicBool::new(false)).unwrap_err().to_string()
    };
    assert_eq!(try_one("image.png", b"x"), "office_kind");
    // Document moderne chiffré : enveloppe des anciens fichiers.
    assert_eq!(try_one("secret.docx", b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1 suite"), "office_password");
    let gone = office::convert(&d.join("absent.docx"), &d.join("sortie.pdf"), &d.join("travail"), PLAIN, &AtomicBool::new(false)).unwrap_err().to_string();
    assert!(gone.starts_with("office_read"), "{gone}");
    assert!(!d.join("sortie.pdf").exists());
    assert_eq!(std::fs::read_dir(d.join("travail")).unwrap().count(), 0);
    std::fs::remove_dir_all(d).unwrap();
}

/// Vrais Word, Excel, PowerPoint et LibreOffice de cet ordinateur, sur les fichiers du dossier `DOSSIER`.
/// Nom contenant « large » : aussi avec une page de large ; « abime » : un échec est attendu.
#[test]
#[ignore = "demande Office ou LibreOffice"]
fn real_office() {
    let folder = std::env::var("DOSSIER").expect("DOSSIER");
    let d = PathBuf::from(&folder).join("pdf");
    std::fs::create_dir_all(&d).unwrap();
    let mut files: Vec<PathBuf> = std::fs::read_dir(&folder).unwrap().flatten().map(|f| f.path()).filter(|p| office::kind(p).is_some()).collect();
    files.sort();
    let only = std::env::var("AVEC").unwrap_or_default();
    let mut wrong = 0;
    for f in &files {
        let name = f.file_name().unwrap().to_string_lossy().to_string();
        let kind = office::kind(f).unwrap();
        let before = std::fs::read(f).unwrap();
        for tool in office::tools(kind) {
            if !only.is_empty() && !format!("{tool:?}").eq_ignore_ascii_case(&only) {
                continue;
            }
            for one_page_wide in if name.contains("large") && tool == Tool::Office { vec![false, true] } else { vec![false] } {
                let target = d.join(format!("{name}-{tool:?}{}.pdf", if one_page_wide { "-1" } else { "" }));
                let start = Instant::now();
                let r = office::convert(f, &target, &d.join("travail"), How { tool, one_page_wide }, &AtomicBool::new(false)).map_err(|e| e.to_string());
                println!("{name} {tool:?} {} : {:.1} s, {r:?}", if one_page_wide { "une page de large" } else { "" }, start.elapsed().as_secs_f32());
                wrong += (r.is_err() != (name.contains("abime") || name.contains("secret"))) as u32;
            }
        }
        assert_eq!(std::fs::read(f).unwrap(), before, "original intact");
    }
    assert_eq!(std::fs::read_dir(d.join("travail")).unwrap().count(), 0, "dossier de travail vidé");
    assert_eq!(wrong, 0);
}

/// Arrêt en route : la main est rendue tout de suite, et rien ne reste.
#[test]
#[ignore = "demande Office ou LibreOffice"]
fn real_office_can_be_stopped() {
    let source = std::env::var("FICHIER").expect("FICHIER");
    let source = Path::new(&source);
    let d = dir("arret");
    for tool in office::tools(office::kind(source).unwrap_or(Kind::Word)) {
        let stop = AtomicBool::new(false);
        let r = std::thread::scope(|t| {
            t.spawn(|| {
                std::thread::sleep(Duration::from_millis(1500));
                stop.store(true, Ordering::Relaxed);
            });
            let start = Instant::now();
            let r = office::convert(source, &d.join("sortie.pdf"), &d.join("travail"), How { tool, one_page_wide: false }, &stop).map_err(|e| e.to_string());
            println!("{tool:?} : {r:?} en {:.1} s", start.elapsed().as_secs_f32());
            r
        });
        assert_eq!(r.unwrap_err(), "cancelled");
    }
    std::thread::sleep(Duration::from_secs(14));
    assert!(!d.join("sortie.pdf").exists());
    assert_eq!(std::fs::read_dir(d.join("travail")).unwrap().count(), 0);
    std::fs::remove_dir_all(d).unwrap();
}
