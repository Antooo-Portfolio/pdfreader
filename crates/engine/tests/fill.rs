//! Tests du lot « formulaires et signature » (M2) : saisie AcroForm par le moteur interactif,
//! tampons texte / coche / signature, enregistrement et relecture.

use std::path::Path;

use pdfreader_engine as eng;
use pdfreader_engine::fill::{self, FieldInput};

use crate::common;
use common::{pdfium, corpus};

fn tmp(name: &str, from: &Path) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("pdfreader-fill-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join(name);
    std::fs::copy(from, &p).unwrap();
    p
}

fn pixel(page: &pdfium_render::prelude::PdfPage, x: f32, y: f32) -> [u8; 3] {
    let t = eng::render_page(page, 1.0).unwrap();
    let i = ((y as i32 * t.width + x as i32) * 4) as usize;
    [t.rgba[i], t.rgba[i + 1], t.rgba[i + 2]]
}

#[test]
fn acroform_fill_save_reload() {
    let Some(src) = corpus("08-formulaire-acroform.pdf") else {
        eprintln!("corpus absent : test ignoré");
        return;
    };
    let path = tmp("form.pdf", &src);
    let pdfium = pdfium();
    {
        let doc = eng::open_typed(&pdfium, &path, None).unwrap();
        let page = doc.pages().get(0).unwrap();
        let fields = fill::fields(&doc, &page, 0);
        let by = |n: &str| fields.iter().find(|f| f.name == n).unwrap_or_else(|| panic!("champ {n} absent : {fields:#?}"));
        assert_eq!(by("nom").kind, "text");
        assert!(by("commentaire").multiline);
        assert_eq!(by("accepte").kind, "checkbox");
        assert!(!by("accepte").checked);
        let radios: Vec<_> = fields.iter().filter(|f| f.name == "formule").collect();
        assert_eq!(radios.len(), 2);
        assert!(radios[0].checked && !radios[1].checked);
        let pays = by("pays");
        assert_eq!(pays.kind, "combo");
        assert_eq!(pays.options.iter().map(|o| o.label.as_str()).collect::<Vec<_>>(), ["France", "Belgique", "Suisse", "Canada"]);
        assert_eq!(by("nom").label, "Nom");

        fill::set_field(&doc, &page, by("nom").index, &FieldInput::Text { value: "Élodie Martin".into() }).unwrap();
        fill::set_field(&doc, &page, by("commentaire").index, &FieldInput::Text { value: "Ligne 1\nLigne 2".into() }).unwrap();
        fill::set_field(&doc, &page, by("accepte").index, &FieldInput::Checked { checked: true }).unwrap();
        fill::set_field(&doc, &page, radios[1].index, &FieldInput::Checked { checked: true }).unwrap();
        fill::set_field(&doc, &page, pays.index, &FieldInput::Choice { index: 2 }).unwrap();

        let after = fill::fields(&doc, &page, 0);
        let by = |n: &str| after.iter().find(|f| f.name == n).unwrap();
        assert_eq!(by("nom").value, "Élodie Martin");
        assert!(by("commentaire").value.contains("Ligne 2"), "{:?}", by("commentaire").value);
        assert!(by("accepte").checked);
        let radios: Vec<_> = after.iter().filter(|f| f.name == "formule").collect();
        assert!(!radios[0].checked && radios[1].checked, "{radios:#?}");
        assert_eq!(by("pays").value, "Suisse");
        eng::save(&doc, &path, true).unwrap();
    }
    let doc = eng::open_typed(&pdfium, &path, None).unwrap();
    let page = doc.pages().get(0).unwrap();
    let f = fill::fields(&doc, &page, 0);
    let by = |n: &str| f.iter().find(|x| x.name == n).unwrap();
    assert_eq!(by("nom").value, "Élodie Martin");
    assert!(by("accepte").checked);
    assert_eq!(by("pays").value, "Suisse");
    assert!(f.iter().filter(|x| x.name == "formule").nth(1).unwrap().checked);
}

#[test]
fn stamps_text_mark_signature() {
    let Some(src) = corpus("01-texte-10p.pdf") else {
        eprintln!("corpus absent : test ignoré");
        return;
    };
    let path = tmp("stamps.pdf", &src);
    let pdfium = pdfium();
    // Signature : trait noir de 4 px sur fond transparent, 200 × 60.
    let mut img = image::RgbaImage::new(200, 60);
    for x in 10..190 {
        for y in 28..32 {
            img.put_pixel(x, y, image::Rgba([0, 0, 0, 255]));
        }
    }
    let mut png = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    {
        let doc = eng::open_typed(&pdfium, &path, None).unwrap();
        let mut page = doc.pages().get(0).unwrap();
        let t = fill::add_text(&doc, &mut page, 300.0, 700.0, "Élodie Martin\n12 rue des Lilas", 14.0, [0, 0, 160], "Élodie").unwrap();
        let c = fill::add_mark(&mut page, 300.0, 760.0, 16.0, false, [0, 0, 0], "Élodie").unwrap();
        // Signature posée sur une zone blanche à droite (x 400..500).
        let s = fill::add_image(&doc, &mut page, [400.0, 600.0, 100.0, 30.0], &png, "signature", "Élodie").unwrap();
        let list = eng::annotations::list(&page, 0);
        let kinds: Vec<_> = list.iter().map(|a| (a.id.clone(), a.kind)).collect();
        assert!(kinds.contains(&(t.clone(), "text")), "{kinds:?}");
        assert!(kinds.contains(&(c.clone(), "mark")), "{kinds:?}");
        assert!(kinds.contains(&(s.clone(), "signature")), "{kinds:?}");
        let text = list.iter().find(|a| a.id == t).unwrap();
        assert_eq!(text.contents, "Élodie Martin\n12 rue des Lilas");
        // Le texte occupe deux lignes à partir de y = 700 (depuis le haut).
        assert!((text.rect[1] - 700.0).abs() < 4.0 && text.rect[3] > 25.0 && text.rect[3] < 40.0, "{:?}", text.rect);
        // Rendu : le trait de la signature est noir (milieu de l'image), le fond reste blanc
        // (transparence conservée) juste au-dessus du trait.
        let ink = pixel(&page, 450.0, 615.0);
        let around = pixel(&page, 450.0, 603.0);
        assert!(ink[0] < 60, "trait de signature attendu : {ink:?}");
        assert!(around[0] > 240 && around[2] > 240, "fond transparent attendu : {around:?}");
        // Texte bleu foncé quelque part dans sa première ligne.
        let t0 = eng::render_page(&page, 1.0).unwrap();
        let blue = (300..420).flat_map(|x| (702..716).map(move |y| (x, y))).any(|(x, y)| {
            let i = ((y * t0.width + x) * 4) as usize;
            t0.rgba[i + 2] > 100 && t0.rgba[i] < 60
        });
        assert!(blue, "texte bleu attendu");
        eng::save(&doc, &path, true).unwrap();
    }
    let doc = eng::open_typed(&pdfium, &path, None).unwrap();
    let page = doc.pages().get(0).unwrap();
    let list = eng::annotations::list(&page, 0);
    assert_eq!(list.iter().filter(|a| matches!(a.kind, "text" | "mark" | "signature")).count(), 3, "{list:#?}");
    assert!(pixel(&page, 450.0, 615.0)[0] < 60, "signature après relecture");
}

#[test]
fn textbox_and_callout() {
    let Some(src) = corpus("01-texte-10p.pdf") else {
        eprintln!("corpus absent : test ignoré");
        return;
    };
    let path = tmp("textbox.pdf", &src);
    let pdfium = pdfium();
    {
        let doc = eng::open_typed(&pdfium, &path, None).unwrap();
        let mut page = doc.pages().get(1).unwrap();
        // Texte long dans une zone étroite : renvoyé à la ligne, la zone grandit.
        let long = "Merci de relire ce paragraphe et de confirmer les montants avant vendredi.";
        let tb = fill::add_textbox(&doc, &mut page, [300.0, 60.0, 150.0, 20.0], long, 10.0, [200, 0, 0], Some([255, 255, 255]), None, "Élodie").unwrap();
        let co = fill::add_textbox(&doc, &mut page, [380.0, 700.0, 140.0, 20.0], "Signature ici", 11.0, [0, 0, 200], None, Some([200.0, 780.0]), "Élodie").unwrap();
        let list = eng::annotations::list(&page, 1);
        let a = list.iter().find(|x| x.id == tb).unwrap();
        assert_eq!(a.kind, "textbox");
        assert_eq!(a.contents, long);
        assert!(a.filled);
        assert_eq!(a.text_box, Some([300.0, 60.0, 150.0, 20.0]));
        // Plusieurs lignes : plus haute que la hauteur minimale demandée.
        assert!(a.rect[3] > 40.0, "zone agrandie attendue : {:?}", a.rect);
        let c = list.iter().find(|x| x.id == co).unwrap();
        assert_eq!(c.kind, "callout");
        assert_eq!(c.anchor, Some([200.0, 780.0]));
        // Le rectangle de la légende englobe le point désigné.
        assert!(c.rect[0] <= 195.0 && c.rect[1] + c.rect[3] >= 784.0, "{:?}", c.rect);

        let t = eng::render_page(&page, 1.0).unwrap();
        let px = |x: i32, y: i32| {
            let i = ((y * t.width + x) * 4) as usize;
            [t.rgba[i], t.rgba[i + 1], t.rgba[i + 2]]
        };
        // Cadre rouge (bord gauche de la zone) et fond blanc par-dessus le texte de la page.
        // Le trait d'un point est lissé sur deux colonnes de pixels.
        let red = (60..90).filter(|&y| (298..=301).any(|x| { let p = px(x, y); p[0] > 150 && p[1] < 140 && p[2] < 140 })).count();
        assert!(red > 10, "cadre rouge attendu ({red})");
        let inside = (302..448).flat_map(|x| (62..90).map(move |y| (x, y))).filter(|&(x, y)| { let p = px(x, y); p[0] > 150 && p[1] < 90 }).count();
        assert!(inside > 30, "texte rouge dans la zone ({inside})");
        // Pointe de la flèche (bleue) au point désigné.
        let tip = (196..206).flat_map(|x| (774..786).map(move |y| (x, y))).filter(|&(x, y)| { let p = px(x, y); p[2] > 150 && p[0] < 90 }).count();
        assert!(tip > 5, "pointe de flèche attendue ({tip})");
        eng::save(&doc, &path, true).unwrap();
    }
    let doc = eng::open_typed(&pdfium, &path, None).unwrap();
    let page = doc.pages().get(1).unwrap();
    let list = eng::annotations::list(&page, 1);
    assert_eq!(list.iter().filter(|a| a.kind == "textbox" || a.kind == "callout").count(), 2);
}

/// Un texte corrigé reste le même commentaire, au même endroit, même sur une page pivotée entre-temps.
#[test]
fn corrected_text_stays_in_place() {
    use eng::annotations as an;
    let Some(src) = corpus("01-texte-10p.pdf") else {
        eprintln!("corpus absent : test ignoré");
        return;
    };
    let path = tmp("reecrit.pdf", &src);
    let pdfium = pdfium();
    let ids: Vec<String> = {
        let doc = eng::open_typed(&pdfium, &path, None).unwrap();
        let mut page = doc.pages().get(1).unwrap();
        let ids = [
            fill::add_text(&doc, &mut page, 72.0, 500.0, "\nun peti texte\nposé", 14.0, [0, 0, 160], "Élodie").unwrap(),
            fill::add_textbox(&doc, &mut page, [300.0, 60.0, 150.0, 20.0], "Le loier est dû le cinq.", 10.0, [200, 0, 0], Some([255, 255, 255]), None, "Élodie").unwrap(),
            fill::add_textbox(&doc, &mut page, [380.0, 700.0, 140.0, 20.0], "Signatture ici", 11.0, [0, 0, 200], None, Some([200.0, 780.0]), "Élodie").unwrap(),
        ];
        an::add_reply(&mut page, &ids[1], "D'accord", "Paul").unwrap();
        an::set_status(&mut page, &ids[1], Some("accepted"), Some(true), "Paul").unwrap();
        drop(page);
        // Réponse et statut reliés pour de bon, comme dans un document enregistré par l'application.
        eng::save_as(&pdfium, &doc, &path, &eng::Saving { incremental: true, scrub: false, password: None, replies_from: 0, seal: None }).unwrap();
        ids.to_vec()
    };
    for turned in [0, 1, 3] {
        let doc = eng::open_typed(&pdfium, &path, None).unwrap();
        if turned > 0 {
            eng::pages::rotate(&doc, &[1], turned).unwrap();
        }
        let mut page = doc.pages().get(1).unwrap();
        let before = an::list(&page, 1);
        for (id, text) in ids.iter().zip(["\nun petit texte\nposé", "Le loyer est dû le cinq.", "Signature ici"]) {
            assert!(fill::rewrite(&doc, &mut page, id, text).unwrap());
        }
        let reply = before.iter().find(|a| a.reply_to.is_some()).unwrap().id.clone();
        assert!(!fill::rewrite(&doc, &mut page, &reply, "x").unwrap(), "une réponse n'est pas dessinée");
        assert!(fill::rewrite(&doc, &mut page, &ids[1], " ").is_err());
        drop(page);
        let out = path.with_extension(format!("{turned}.pdf"));
        eng::save(&doc, &out, true).unwrap();
        drop(doc);
        let doc = eng::open_typed(&pdfium, &out, None).unwrap();
        let page = doc.pages().get(1).unwrap();
        let after = an::list(&page, 1);
        assert_eq!(after.len(), before.len());
        for (a, b) in before.iter().zip(&after) {
            assert_eq!((&a.id, a.kind, &a.author, &a.created, &a.status, a.marked, &a.reply_to, a.color, a.font_size, a.text_box, a.anchor, a.filled), (&b.id, b.kind, &b.author, &b.created, &b.status, b.marked, &b.reply_to, b.color, b.font_size, b.text_box, b.anchor, b.filled));
            // Même coin de départ ; seule la largeur d'un texte posé suit ses lettres.
            let moved = (0..4).map(|i| (a.rect[i] - b.rect[i]).abs()).fold(0.0, f32::max);
            assert!(moved < if a.kind == "text" { 5.0 } else { 0.6 }, "tour {turned} : {:?} {:?}", a.rect, b.rect);
        }
        let shown = |t: &str| after.iter().any(|a| a.contents == t);
        assert!(shown("Le loyer est dû le cinq.") && shown("Signature ici") && shown("\nun petit texte\nposé"));
        // Même dessin, à quelques lettres près : le texte est bien dans son cadre, dans le bon sens.
        let ink = |p: &pdfium_render::prelude::PdfPage, r: [f32; 4]| {
            let t = eng::render_page(p, 1.0).unwrap();
            let mut n = 0;
            for y in r[1] as i32 + 3..(r[1] + r[3]) as i32 - 3 {
                for x in r[0] as i32 + 3..(r[0] + r[2]) as i32 - 3 {
                    let i = ((y * t.width + x) * 4) as usize;
                    n += (t.rgba[i] > 150 && t.rgba[i + 1] < 110) as i32;
                }
            }
            n
        };
        let framed = after.iter().find(|a| a.kind == "textbox").unwrap();
        let red = ink(&page, framed.rect);
        println!("tour {turned} : {red} points rouges dans {:?}", framed.rect);
        assert!(red > 30, "texte rouge dans son cadre ({red})");
    }
}

/// M3 : calculs (fonctions standard, notation simplifiée, script personnalisé), validations,
/// contrôle de saisie, scripts piégés, bac à sable ; valeurs et lecture seule conservées à
/// l'enregistrement.
#[test]
fn form_calculations_and_sandbox() {
    use eng::fill::{FieldInput, fields, set_field};
    use eng::formcalc::{after_change, run_script_for_test, sfn_for_test};
    // Bac à sable : rien du système n'est visible ; boucle sans fin interrompue.
    let (v, _) = run_script_for_test(
        "event.value = [typeof require, typeof process, typeof std, typeof os, typeof fetch, typeof XMLHttpRequest, typeof app.launchURL, typeof importScripts].join(',');",
        &[],
    )
    .unwrap();
    assert!(v.split(',').all(|x| x == "undefined"), "{v}");
    let t0 = std::time::Instant::now();
    assert!(run_script_for_test("while (true) {}", &[]).is_err(), "boucle interrompue");
    assert!(t0.elapsed().as_millis() < 2000, "interrompue vite : {:?}", t0.elapsed());
    assert!(run_script_for_test("var a = []; while (true) a.push(new Array(100000).fill(1));", &[]).is_err(), "mémoire limitée");
    let (v, _) = run_script_for_test("event.value = this.getField('a').value * 2 + getField('b').value;", &[("a", "1,5"), ("b", "2")]).unwrap();
    assert_eq!(v, "5");
    assert_eq!(sfn_for_test("a + b * 2", &[("a", "1"), ("b", "2")]), Some(5.0));
    assert_eq!(sfn_for_test("(a + b) / 0", &[("a", "1"), ("b", "2")]), Some(0.0));
    assert_eq!(sfn_for_test(r"prix\ unitaire * 2", &[("prix unitaire", "3")]), Some(6.0));
    assert_eq!(sfn_for_test("a +", &[]), None);
    assert_eq!(eng::formcalc::format_number(0.1 + 0.2), "0.3");

    let Some(src) = common::corpus("13-formulaire-calculs.pdf") else {
        eprintln!("corpus absent : test ignoré");
        return;
    };
    let pdfium = pdfium();
    let dir = std::env::temp_dir().join(format!("pdfreader-calc-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let saved = dir.join("calc.pdf");
    let doc = eng::open_typed(&pdfium, &src, None).unwrap();
    let page = doc.pages().get(0).unwrap();
    let idx = |name: &str| fields(&doc, &page, 0).iter().find(|f| f.name == name).map(|f| f.index).unwrap();
    let val = |name: &str| fields(&doc, &page, 0).iter().find(|f| f.name == name).map(|f| f.value.clone()).unwrap();
    let type_in = |name: &str, value: &str| {
        let old = val(name);
        let i = idx(name);
        set_field(&doc, &page, i, &FieldInput::Text { value: value.into() }).unwrap();
        after_change(&doc, 0, i, &old, true).unwrap()
    };
    let t0 = std::time::Instant::now();
    type_in("qte", "3");
    let o = type_in("prix", "12,5");
    assert_eq!(val("total"), "37.5");
    assert_eq!(val("net"), "37.5");
    assert_eq!(val("tva"), "7.5");
    assert_eq!(val("ttc"), "45");
    assert_eq!(o.changed_pages, vec![0]);
    assert!(o.script_errors >= 1, "les deux pièges échouent sans tout bloquer");
    assert_eq!(val("piege2"), "", "app.launchURL n'existe pas : rien d'écrit");
    type_in("remise", "5");
    assert_eq!((val("net").as_str(), val("tva").as_str(), val("ttc").as_str()), ("32.5", "6.5", "39"));
    assert!(t0.elapsed().as_secs() < 10, "calculs en {:?}", t0.elapsed());

    // Refus : hors plage, pas un nombre, validation personnalisée ; la valeur précédente revient.
    let o = type_in("qte", "150");
    assert_eq!(o.rejected.as_deref(), Some("range:0:100"));
    assert_eq!(val("qte"), "3");
    let o = type_in("qte", "abc");
    assert_eq!(o.rejected.as_deref(), Some("number"));
    assert_eq!(val("qte"), "3");
    let o = type_in("code", "12");
    assert_eq!(o.rejected.as_deref(), Some("message:Le code doit avoir 4 caractères."));
    assert_eq!(val("code"), "");
    let o = type_in("code", "1234");
    assert!(o.rejected.is_none());
    assert_eq!(val("code"), "1234");

    // Enregistrement : valeurs calculées conservées, champs toujours en lecture seule.
    eng::save(&doc, &saved, true).unwrap();
    drop(page);
    drop(doc);
    let doc = eng::open_typed(&pdfium, &saved, None).unwrap();
    let page = doc.pages().get(0).unwrap();
    let fl = fields(&doc, &page, 0);
    let get = |n: &str| fl.iter().find(|f| f.name == n).unwrap();
    assert_eq!(get("ttc").value, "39");
    assert!(get("ttc").read_only && get("total").read_only, "lecture seule rétablie");
    assert!(!get("qte").read_only);
    drop(page);
    drop(doc);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Tampons personnalisés : texte avec détails, image avec légende, alphabet hors Windows-1252, coin de
/// page, page tournée ; l'aspect survit à l'enregistrement.
#[test]
fn custom_stamps() {
    let Some(src) = corpus("01-texte-10p.pdf") else {
        eprintln!("corpus absent : test ignoré");
        return;
    };
    let path = tmp("custom-stamps.pdf", &src);
    let pdfium = pdfium();
    let look = |text: &str, details: &str, size: f32| fill::StampLook { text: text.into(), details: details.into(), color: [200, 0, 0], size, frame: true };
    // Logo : carré bleu opaque de 40 × 20 pixels.
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(40, 20, image::Rgba([0, 0, 220, 255])).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    // Pixels d'une couleur dans une zone [x, y, largeur, hauteur], points depuis le haut.
    let count = |page: &pdfium_render::prelude::PdfPage, r: [f32; 4], is: fn(&[u8]) -> bool| {
        let img = eng::render_page(page, 1.0).unwrap();
        let (x0, y0) = (r[0].max(0.0) as i32, r[1].max(0.0) as i32);
        let (x1, y1) = (((r[0] + r[2]) as i32).min(img.width as i32), ((r[1] + r[3]) as i32).min(img.height as i32));
        (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))).filter(|(x, y)| is(&img.rgba[((y * img.width as i32 + x) * 4) as usize..][..4])).count()
    };
    let red = |p: &[u8]| p[0] > 150 && p[1] < 90 && p[2] < 90;
    let blue = |p: &[u8]| p[2] > 180 && p[0] < 60;
    let (small, big, greek, logo, corner);
    {
        let doc = eng::open_typed(&pdfium, &path, None).unwrap();
        let mut fonts = eng::pagetext::FontCache::new();
        let mut page = doc.pages().get(0).unwrap();
        let mut add = |x: f32, y: f32, l: &fill::StampLook, png: &[u8]| fill::add_custom_stamp(&doc, &mut page, &mut fonts, x, y, l, png, "Élodie").unwrap();
        small = add(150.0, 100.0, &look("Reçu", "", 12.0), &[]);
        big = add(420.0, 100.0, &look("Reçu", "Élodie · 24 décembre 2026\n\n12 rue des Lilas", 24.0), &[]);
        greek = add(300.0, 300.0, &look("Εγκρίθηκε", "Иван Петров", 18.0), &[]);
        logo = add(300.0, 450.0, &look("Mon logo", "SIRET 000 000 000", 120.0), &png);
        corner = add(0.0, 0.0, &look("Au coin", "", 18.0), &[]);
        assert!(fill::add_custom_stamp(&doc, &mut page, &mut fonts, 10.0, 10.0, &look("  ", "x", 18.0), &[], "É").is_err(), "sans texte");
        assert!(fill::add_custom_stamp(&doc, &mut page, &mut fonts, 10.0, 10.0, &look("x", "", 18.0), b"pas une image", "É").is_err(), "image illisible");
        assert_eq!(fonts.len(), 2, "une police grasse et une maigre intégrées, une seule fois");
        // Page tournée d'un quart de tour : le tampon reste droit, à l'endroit cliqué.
        let mut turned = doc.pages().get(1).unwrap();
        turned.set_rotation(pdfium_render::prelude::PdfPageRenderRotation::Degrees90);
        let id = fill::add_custom_stamp(&doc, &mut turned, &mut fonts, 400.0, 200.0, &look("Tournée", "détail", 18.0), &[], "É").unwrap();
        let r = eng::annotations::list(&turned, 1).into_iter().find(|a| a.id == id).unwrap().rect;
        assert!((r[0] + r[2] / 2.0 - 400.0).abs() < 1.5 && (r[1] + r[3] / 2.0 - 200.0).abs() < 1.5 && r[2] > r[3], "{r:?}");
        assert!(count(&turned, r, red) > 200);
        drop(turned);
        drop(page);
        eng::save(&doc, &path, true).unwrap();
    }
    let doc = eng::open_typed(&pdfium, &path, None).unwrap();
    let page = doc.pages().get(0).unwrap();
    let list = eng::annotations::list(&page, 0);
    let get = |id: &str| list.iter().find(|a| a.id == id).unwrap();
    assert!([&small, &big, &greek, &logo, &corner].iter().all(|id| get(id).kind == "stamp"));
    assert_eq!(get(&big).contents, "Reçu — Élodie · 24 décembre 2026 · 12 rue des Lilas");
    assert_eq!(get(&logo).contents, "Mon logo — SIRET 000 000 000");
    let (s, b) = (get(&small).rect, get(&big).rect);
    assert!(b[3] > s[3] * 2.0 && (s[0] + s[2] / 2.0 - 150.0).abs() < 1.5, "{s:?} {b:?}");
    let c = get(&corner).rect;
    assert!(c[0] >= -2.0 && c[1] >= -2.0, "ramené dans la page : {c:?}");
    // Le logo garde ses proportions (120 × 60 points), au-dessus de sa légende rouge.
    let l = get(&logo).rect;
    let ink = count(&page, l, blue);
    assert!((6600..7500).contains(&ink), "logo : {ink} pixels");
    assert!(count(&page, [l[0] + 6.0, l[1] + l[3] - 20.0, l[2] - 12.0, 14.0], |p| p[0] as i32 > p[1] as i32 + 50) > 60, "légende sous le logo");
    // Grec et cyrillique : de vraies lettres entre les bords du cadre, pas des cases vides.
    let g = get(&greek).rect;
    assert!(count(&page, [g[0] + 8.0, g[1] + 8.0, g[2] - 16.0, g[3] - 16.0], red) > 150, "texte grec");
}
