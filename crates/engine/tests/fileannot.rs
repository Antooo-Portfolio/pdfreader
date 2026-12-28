//! Phase 2 : fichier joint à une page par un commentaire (/FileAttachment).

use pdfium_render::prelude::*;
use pdfreader_engine as eng;
use pdfreader_engine::annotations::{self as an, AnnotPatch};

use crate::common::{corpus, pdfium};

/// Carré de 26 × 26 pixels centré sur l'icône posée en (`x`, `y`).
fn icon(page: &PdfPage, x: i32, y: i32) -> Vec<[u8; 3]> {
    let t = eng::render_page(page, 1.0).unwrap();
    let px = |x: i32, y: i32| {
        let i = ((y * t.width + x) * 4) as usize;
        [t.rgba[i], t.rgba[i + 1], t.rgba[i + 2]]
    };
    (y - 3..y + 23).flat_map(|v| (x - 3..x + 23).map(move |u| (u, v))).map(|(u, v)| px(u, v)).collect()
}

fn close(a: [u8; 3], b: [u8; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) < 12)
}

#[test]
fn file_on_a_page() {
    let Some(src) = corpus("01-texte-10p.pdf") else { return };
    let path = std::env::temp_dir().join(format!("pdfreader-joint-{}.pdf", std::process::id()));
    std::fs::copy(&src, &path).unwrap();
    let pdfium = pdfium();
    let blue = [37, 99, 235];
    let secret: Vec<u8> = "CONTENU-TRES-RECONNAISSABLE ".repeat(40).into_bytes();
    let (first, empty, turned_id);
    {
        let doc = eng::open_typed(&pdfium, &path, None).unwrap();
        let mut page = doc.pages().get(0).unwrap();
        first = an::add_file(&doc, &mut page, 20.0, 20.0, "Relevé d'été.txt", &secret, blue, "Élodie").unwrap();
        empty = an::add_file(&doc, &mut page, 60.0, 20.0, "..\\..\\vide.exe", &[], [255, 225, 77], "Élodie").unwrap();
        let list = an::list(&page, 0);
        let a = list.iter().find(|a| a.id == first).unwrap();
        assert_eq!((a.kind, a.file.as_deref(), a.color, a.author.as_str()), ("file", Some("Relevé d'été.txt"), Some(blue), "Élodie"));
        assert!(a.rect.iter().zip([20.0, 20.0, 20.0, 20.0]).all(|(x, y)| (x - y).abs() < 0.1), "{:?}", a.rect);
        // Icône visible : fond de la couleur choisie, trombone clair ; foncé sur un fond clair.
        let blue_icon = icon(&page, 20, 20);
        assert!(blue_icon.iter().filter(|p| close(**p, blue)).count() > 150);
        assert!(blue_icon[3 * 26 + 6..23 * 26].iter().filter(|p| p.iter().all(|v| *v > 200)).count() > 20);
        assert!(icon(&page, 60, 20).iter().filter(|p| p.iter().all(|v| *v < 110)).count() > 20);
        // Page tournée : même icône, droite, à l'endroit demandé.
        let mut turned = doc.pages().get(1).unwrap();
        turned.set_rotation(PdfPageRenderRotation::Degrees90);
        turned_id = an::add_file(&doc, &mut turned, 20.0, 20.0, "a.pdf", b"%PDF-1.4", blue, "É").unwrap();
        let other = icon(&turned, 20, 20);
        let same = blue_icon.iter().zip(&other).filter(|(a, b)| a.iter().zip(**b).all(|(x, y)| x.abs_diff(y) < 60)).count();
        assert!(same > 640, "{same} pixels sur 676");
        drop((page, turned));
        eng::save(&doc, &path, true).unwrap();
    }
    {
        let doc = eng::open_typed(&pdfium, &path, None).unwrap();
        let mut page = doc.pages().get(0).unwrap();
        assert_eq!(an::file_bytes(&page, &first).unwrap(), ("Relevé d'été.txt".to_string(), secret.clone()));
        assert_eq!(an::file_bytes(&page, &empty).unwrap(), ("vide.exe".to_string(), Vec::new()));
        assert_eq!(an::file_bytes(&doc.pages().get(1).unwrap(), &turned_id).unwrap().1, b"%PDF-1.4");
        // Couleur et description modifiées : l'icône est redessinée, le fichier reste.
        an::update(&mut page, &first, &AnnotPatch { color: Some([200, 0, 0]), contents: Some("À relire".into()), ..Default::default() }).unwrap();
        let a = an::list(&page, 0).into_iter().find(|a| a.id == first).unwrap();
        assert_eq!((a.contents.as_str(), a.color), ("À relire", Some([200, 0, 0])));
        assert!(icon(&page, 20, 20).iter().filter(|p| close(**p, [200, 0, 0])).count() > 150);
        assert_eq!(an::file_bytes(&page, &first).unwrap().1, secret);
        // Une note n'a pas de fichier.
        let note = an::add_note(&mut page, 200.0, 20.0, "x", blue, "É").unwrap();
        assert!(an::file_bytes(&page, &note).is_err());
        an::delete(&mut page, &first).unwrap();
        // Ajouté puis retiré avant tout enregistrement.
        let gone = an::add_file(&doc, &mut page, 300.0, 20.0, "erreur.txt", &secret, blue, "É").unwrap();
        an::delete(&mut page, &gone).unwrap();
        drop(page);
        eng::save_scrubbed(&pdfium, &doc, &path, None).unwrap();
    }
    // Supprimé : le contenu ne reste pas dans le fichier enregistré.
    let d = lopdf::Document::load(&path).unwrap();
    let left = d.objects.values().filter_map(|o| o.as_stream().ok()).any(|s| s.get_plain_content().unwrap_or_default().starts_with(b"CONTENU-TRES"));
    println!("contenu encore présent après suppression : {left}");
    assert!(!left);
    let _ = std::fs::remove_file(&path);
    // Document protégé : il le reste, avec le même mot de passe, et garde ses autres fichiers.
    let Some(locked) = corpus("09-chiffre-aes256.pdf") else { return };
    let kept;
    {
        let doc = eng::open_typed(&pdfium, &locked, Some("test1234")).unwrap();
        let mut page = doc.pages().get(0).unwrap();
        kept = an::add_file(&doc, &mut page, 20.0, 20.0, "gardé.txt", b"texte", blue, "É").unwrap();
        let gone = an::add_file(&doc, &mut page, 60.0, 20.0, "erreur.txt", &secret, blue, "É").unwrap();
        an::delete(&mut page, &gone).unwrap();
        drop(page);
        eng::save_scrubbed(&pdfium, &doc, &path, Some("test1234")).unwrap();
    }
    assert!(eng::open_typed(&pdfium, &path, None).is_err());
    let doc = eng::open_typed(&pdfium, &path, Some("test1234")).unwrap();
    assert_eq!(an::file_bytes(&doc.pages().get(0).unwrap(), &kept).unwrap().1, b"texte");
    assert_eq!(doc.pages().len(), 10);
    drop(doc);
    let _ = std::fs::remove_file(&path);
}
