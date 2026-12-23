//! Phase 2, « Caviarder » : le texte, les images, les champs et les commentaires sous une zone
//! disparaissent vraiment du fichier enregistré (pas seulement de l'écran) ; le reste de la page
//! garde son aspect et son texte reste cherchable ; page pivotée ; contenu dans un formulaire.

use crate::common;

use lopdf::Object;
use pdfium_render::prelude::*;
use pdfreader_engine as eng;
use pdfreader_engine::redact::{self, RedactReport, purge};

fn words(page: &PdfPage) -> Vec<eng::TextWord> {
    eng::text_layer(page).unwrap().into_iter().flatten().collect()
}

/// Caviarde la première page ; renvoie le document relu.
fn apply<'a>(pdfium: &'a Pdfium, doc: &PdfDocument, rects: &[[f32; 4]]) -> (PdfDocument<'a>, RedactReport) {
    let (out, rep) = redact::apply(pdfium, &doc.save_to_bytes().unwrap(), &[(0, rects.to_vec())], [0, 0, 0]).unwrap();
    (pdfium.load_pdf_from_byte_vec(out, None).unwrap(), rep)
}

/// Mot (x, y, l, h depuis le haut) → zone en points depuis le bas de la page affichée.
fn zone(page: &PdfPage, w: &eng::TextWord) -> [f32; 4] {
    let ph = eng::Frame::of(page).height();
    [w.x, ph - (w.y + w.h), w.x + w.w, ph - w.y]
}

fn clean(t: &str) -> String {
    t.trim().trim_matches(|c: char| !c.is_alphanumeric()).to_string()
}

/// Tous les flux du fichier, décompressés.
fn streams(bytes: &[u8]) -> Vec<Vec<u8>> {
    let doc = lopdf::Document::load_mem(bytes).unwrap();
    doc.objects.values().filter_map(|o| if let Object::Stream(s) = o { Some(s.decompressed_content().unwrap_or_else(|_| s.content.clone())) } else { None }).collect()
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

fn has_word(s: &[u8], word: &str) -> bool {
    let hex_lo: String = word.bytes().map(|b| format!("{b:02x}")).collect();
    let hex_up = hex_lo.to_uppercase();
    contains(s, word.as_bytes()) || contains(s, hex_lo.as_bytes()) || contains(s, hex_up.as_bytes())
}

/// Nombre de flux du fichier où figure le mot (en clair ou en hexadécimal).
fn leaks(bytes: &[u8], word: &str) -> usize {
    streams(bytes).iter().filter(|s| has_word(s, word)).count()
}

/// Le mot figure-t-il dans le contenu de la première page (formulaires qu'elle emploie compris) ?
fn on_first_page(bytes: &[u8], word: &str) -> bool {
    let doc = lopdf::Document::load_mem(bytes).unwrap();
    let id = *doc.get_pages().get(&1).unwrap();
    let mut all = vec![doc.get_page_content(id)];
    let mut todo: Vec<lopdf::ObjectId> = Vec::new();
    let collect = |d: &lopdf::Dictionary, todo: &mut Vec<lopdf::ObjectId>| {
        let res = match d.get(b"Resources") { Ok(Object::Reference(r)) => doc.get_dictionary(*r).ok(), Ok(Object::Dictionary(x)) => Some(x), _ => None };
        if let Some(Ok(Object::Dictionary(x))) = res.map(|r| r.get(b"XObject")) {
            for (_, v) in x.iter() {
                if let Object::Reference(r) = v { todo.push(*r); }
            }
        }
    };
    collect(doc.get_dictionary(id).unwrap(), &mut todo);
    let mut seen = std::collections::HashSet::new();
    while let Some(r) = todo.pop() {
        if !seen.insert(r) { continue; }
        if let Ok(Object::Stream(s)) = doc.get_object(r) {
            all.push(s.decompressed_content().unwrap_or_else(|_| s.content.clone()));
            collect(&s.dict, &mut todo);
        }
    }
    all.iter().any(|s| has_word(s, word))
}

/// Pixels qui diffèrent nettement, hors des zones (en points depuis le haut, marge comprise).
fn changed_outside(a: &eng::Tile, b: &eng::Tile, scale: f32, zones_top: &[[f32; 4]]) -> f32 {
    let w = a.width as usize;
    let (mut n, mut diff) = (0usize, 0usize);
    for y in 0..a.height as usize {
        for x in 0..w {
            let (px, py) = (x as f32 / scale, y as f32 / scale);
            if zones_top.iter().any(|z| px >= z[0] - 3.0 && px <= z[2] + 3.0 && py >= z[1] - 3.0 && py <= z[3] + 3.0) {
                continue;
            }
            n += 1;
            let o = (y * w + x) * 4;
            if (0..3).any(|k| (a.rgba[o + k] as i32 - b.rgba[o + k] as i32).abs() > 96) {
                diff += 1;
            }
        }
    }
    diff as f32 / n.max(1) as f32
}

fn dark_inside(r: &eng::Tile, scale: f32, z: [f32; 4]) -> bool {
    let w = r.width as usize;
    let (x0, y0, x1, y1) = (((z[0] + 1.0) * scale) as usize, ((z[1] + 1.0) * scale) as usize, ((z[2] - 1.0) * scale) as usize, ((z[3] - 1.0) * scale) as usize);
    (y0..y1).all(|y| (x0..x1).all(|x| r.rgba[(y * w + x) * 4] < 40))
}

#[test]
fn redaction_removes_content_for_good() {
    let (Some(text), Some(scan), Some(form)) = (common::corpus("01-texte-10p.pdf"), common::corpus("06-scan-sans-texte.pdf"), common::corpus("08-formulaire-acroform.pdf")) else {
        eprintln!("corpus absent : test ignoré");
        return;
    };
    let pdfium = common::pdfium();
    let dir = std::env::temp_dir().join(format!("pdfreader-redact-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();

    // --- Texte : un mot de la page 1, choisi pour n'y figurer qu'une fois. ---
    let doc = eng::open_typed(&pdfium, &text, None).unwrap();
    let page = doc.pages().get(0).unwrap();
    let ws = words(&page);
    let count = |s: &str| ws.iter().filter(|w| clean(&w.t) == s).count();
    let target = ws.iter().find(|w| clean(&w.t).chars().count() >= 6 && count(&clean(&w.t)) == 1).expect("mot unique sur la page").clone();
    let secret = clean(&target.t);
    // Un voisin de la même ligne, gardé.
    let neighbour = ws.iter().find(|w| (w.y - target.y).abs() < 1.0 && clean(&w.t).chars().count() >= 4 && clean(&w.t) != secret && (w.x - target.x).abs() > target.w + 4.0).expect("voisin").clone();
    let kept = clean(&neighbour.t);
    eprintln!("caviardé : « {secret} » ; gardé : « {kept} »");
    let original = doc.save_to_bytes().unwrap();
    assert!(on_first_page(&original, &secret), "le mot est bien dans le contenu d'origine");
    let elsewhere = leaks(&original, &secret);
    let before = eng::render_page(&page, 2.0).unwrap();
    let z = zone(&page, &target);
    let (redone, rep) = apply(&pdfium, &doc, &[z]);
    drop(page);
    let doc = redone;
    let page = doc.pages().get(0).unwrap();
    eprintln!("rapport texte : {rep:?}");
    assert!(rep.chars >= secret.chars().count(), "{rep:?}");
    let after = eng::render_page(&page, 2.0).unwrap();
    let top = [target.x, target.y, target.x + target.w, target.y + target.h];
    let changed = changed_outside(&before, &after, 2.0, &[top]);
    assert!(changed < 0.002, "aspect hors de la zone : {:.4} % de pixels changés", changed * 100.0);
    assert!(dark_inside(&after, 2.0, top), "zone recouverte de noir");
    let ws2 = words(&page);
    assert!(!ws2.iter().any(|w| clean(&w.t).contains(&secret)), "mot encore dans le texte de la page");
    let hits = |d: &PdfDocument, q: &str| eng::reading::search(d, 0, 1, q, true, false).unwrap().pages.first().map(|p| p.hits.len()).unwrap_or(0);
    assert_eq!(hits(&doc, &secret), 0);
    assert!(hits(&doc, &kept) >= 1, "le voisin reste cherchable");
    drop(page);
    let purged = purge(&doc.save_to_bytes().unwrap()).unwrap();
    assert!(!on_first_page(&purged, &secret), "« {secret} » encore dans le contenu de la page");
    assert!(leaks(&purged, &secret) < elsewhere, "ancien flux de la page encore dans le fichier ({} → {})", elsewhere, leaks(&purged, &secret));
    let out = dir.join("texte.pdf");
    std::fs::write(&out, &purged).unwrap();
    let back = eng::open_typed(&pdfium, &out, None).unwrap();
    let p = back.pages().get(0).unwrap();
    assert_eq!(eng::render_page(&p, 2.0).unwrap().rgba, after.rgba, "rendu identique après purge");
    assert_eq!(hits(&back, &secret), 0);
    assert!(hits(&back, &kept) >= 1);
    // Les autres pages ne changent pas.
    assert_eq!(eng::render_page(&back.pages().get(1).unwrap(), 1.0).unwrap().rgba, eng::render_page(&eng::open_typed(&pdfium, &text, None).unwrap().pages().get(1).unwrap(), 1.0).unwrap().rgba);
    drop((p, back, doc));

    // --- Page pivotée : le mot visé à l'écran est celui retiré. ---
    let doc = eng::open_typed(&pdfium, &text, None).unwrap();
    eng::pages::rotate(&doc, &[0], 1).unwrap();
    let page = doc.pages().get(0).unwrap();
    let ws = words(&page);
    let t = ws.iter().find(|w| clean(&w.t) == secret).expect("mot sur la page pivotée").clone();
    let (redone, _) = apply(&pdfium, &doc, &[zone(&page, &t)]);
    drop(page);
    let doc = redone;
    let page = doc.pages().get(0).unwrap();
    assert!(!words(&page).iter().any(|w| clean(&w.t).contains(&secret)));
    assert!(words(&page).iter().any(|w| clean(&w.t) == kept), "voisin gardé sur la page pivotée");
    let r = eng::render_page(&page, 2.0).unwrap();
    assert!(dark_inside(&r, 2.0, [t.x, t.y, t.x + t.w, t.y + t.h]), "zone noire à l'endroit visé");
    drop((page, doc));

    // --- Contenu dans un objet de formulaire (page importée comme XObject). ---
    let src = eng::open_typed(&pdfium, &text, None).unwrap();
    let mut doc = pdfium.create_new_pdf().unwrap();
    let b = pdfium.bindings();
    let size = src.pages().get(0).unwrap();
    let (pw, ph) = (size.width().value, size.height().value);
    drop(size);
    let page = doc.pages_mut().create_page_at_end(PdfPagePaperSize::Custom(PdfPoints::new(pw), PdfPoints::new(ph))).unwrap();
    unsafe {
        let x = b.FPDF_NewXObjectFromPage(doc.raw_handle(), src.raw_handle(), 0);
        let f = b.FPDF_NewFormObjectFromXObject(x);
        b.FPDFPage_InsertObject(page.raw_handle(), f);
        b.FPDF_CloseXObject(x);
        b.FPDFPage_GenerateContent(page.raw_handle());
    }
    drop(page);
    let bytes = doc.save_to_bytes().unwrap();
    drop(doc);
    let fp = dir.join("formulaire-xobject.pdf");
    std::fs::write(&fp, &bytes).unwrap();
    let doc = eng::open_typed(&pdfium, &fp, None).unwrap();
    let page = doc.pages().get(0).unwrap();
    let t = words(&page).into_iter().find(|w| clean(&w.t) == secret).expect("mot dans le XObject");
    let before = eng::render_page(&page, 2.0).unwrap();
    let (redone, rep) = apply(&pdfium, &doc, &[zone(&page, &t)]);
    drop(page);
    let doc = redone;
    let page = doc.pages().get(0).unwrap();
    eprintln!("rapport XObject : {rep:?}");
    let changed = changed_outside(&before, &eng::render_page(&page, 2.0).unwrap(), 2.0, &[[t.x, t.y, t.x + t.w, t.y + t.h]]);
    assert!(changed < 0.002, "formulaire déballé : {:.4} % de pixels changés", changed * 100.0);
    assert!(!words(&page).iter().any(|w| clean(&w.t).contains(&secret)));
    assert!(words(&page).iter().any(|w| clean(&w.t) == kept));
    drop(page);
    let purged = purge(&doc.save_to_bytes().unwrap()).unwrap();
    assert!(!on_first_page(&purged, &secret), "mot du XObject encore dans le contenu");
    assert_eq!(leaks(&purged, &secret), 0, "mot du XObject encore dans un flux du fichier");
    drop((doc, src));

    // --- Image numérisée : pixels peints, image d'origine absente du fichier. ---
    let doc = eng::open_typed(&pdfium, &scan, None).unwrap();
    let page = doc.pages().get(0).unwrap();
    let before = eng::render_page(&page, 1.0).unwrap();
    let ph = eng::Frame::of(&page).height();
    let top = [100.0, 150.0, 300.0, 190.0];
    let (redone, rep) = apply(&pdfium, &doc, &[[top[0], ph - top[3], top[2], ph - top[1]]]);
    drop(page);
    let doc = redone;
    let page = doc.pages().get(0).unwrap();
    assert_eq!(rep.images, 1, "{rep:?}");
    let after = eng::render_page(&page, 1.0).unwrap();
    assert!(dark_inside(&after, 1.0, top));
    let changed = changed_outside(&before, &after, 1.0, &[top]);
    assert!(changed < 0.002, "scan hors de la zone : {:.4} %", changed * 100.0);
    drop(page);
    let orig_images: Vec<Vec<u8>> = {
        let d = lopdf::Document::load_mem(&std::fs::read(&scan).unwrap()).unwrap();
        d.objects.values().filter_map(|o| if let Object::Stream(s) = o { (s.dict.get(b"Subtype").ok().and_then(|n| n.as_name().ok()) == Some(b"Image")).then(|| s.content.clone()) } else { None }).collect()
    };
    let purged = purge(&doc.save_to_bytes().unwrap()).unwrap();
    let d = lopdf::Document::load_mem(&purged).unwrap();
    let images: Vec<&lopdf::Stream> = d.objects.values().filter_map(|o| if let Object::Stream(s) = o { (s.dict.get(b"Subtype").ok().and_then(|n| n.as_name().ok()) == Some(b"Image")).then_some(s) } else { None }).collect();
    eprintln!("images avant : {} ; après : {} ; tailles {} → {} octets", orig_images.len(), images.len(), std::fs::metadata(&scan).unwrap().len(), purged.len());
    assert!(images.iter().all(|s| !orig_images.contains(&s.content)), "l'image d'origine est encore dans le fichier");
    drop(doc);

    // --- Champ de formulaire et commentaire touchés : retirés, valeur effacée. ---
    let doc = eng::open_typed(&pdfium, &form, None).unwrap();
    let mut page = doc.pages().get(0).unwrap();
    let fields = eng::fill::fields(&doc, &page, 0);
    let field = fields.iter().find(|f| f.kind == "text").expect("champ texte").clone();
    eng::fill::set_field(&doc, &page, field.index, &eng::fill::FieldInput::Text { value: "SECRET-9137".into() }).unwrap();
    assert!(eng::fill::fields(&doc, &page, 0).iter().any(|f| f.value == "SECRET-9137"));
    let ph = eng::Frame::of(&page).height();
    // rect : x, y, largeur, hauteur depuis le haut.
    let [fx, fy, fw, fh] = field.rect;
    let fz = [fx, ph - (fy + fh), fx + fw, ph - fy];
    eng::annotations::add_markup(&mut page, "highlight", &[fz], [255, 230, 0], 0.4, "Test").unwrap();
    let annots_before = eng::annotations::list(&page, 0).len();
    let (redone, rep) = apply(&pdfium, &doc, &[fz]);
    drop(page);
    let doc = redone;
    let page = doc.pages().get(0).unwrap();
    eprintln!("rapport formulaire : {rep:?}");
    assert!(rep.annotations >= 2, "champ et surlignage retirés : {rep:?}");
    assert!(eng::fill::fields(&doc, &page, 0).iter().all(|f| f.name != field.name || f.rect != field.rect), "champ encore sur la page");
    assert_eq!(eng::annotations::list(&page, 0).len(), annots_before - 1, "surlignage retiré");
    drop(page);
    let purged = purge(&doc.save_to_bytes().unwrap()).unwrap();
    std::fs::write(dir.join("champ.pdf"), &purged).unwrap();
    eprintln!("en clair : {} ; flux : {}", contains(&purged, b"SECRET-9137"), leaks(&purged, "SECRET-9137"));
    assert!(!contains(&purged, b"SECRET-9137") && leaks(&purged, "SECRET-9137") == 0, "valeur du champ encore dans le fichier");
    drop(doc);

    if std::env::var("KEEP").is_err() { let _ = std::fs::remove_dir_all(&dir); }
}
