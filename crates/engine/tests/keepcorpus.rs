//! Sur tout le corpus : une ligne raccourcie, un mot caviardé ; le reste de la page ne change pas.

use crate::common;

use pdfium_render::prelude::*;
use pdfreader_engine as eng;

fn render(d: &PdfDocument, p: i32) -> (usize, Vec<u8>) {
    let t = eng::render_page(&d.pages().get(p).unwrap(), 1.0).unwrap();
    (t.width as usize, t.rgba)
}

/// Pixels nettement différents hors de `z` [gauche, haut, droite, bas].
fn outside(a: &(usize, Vec<u8>), b: &(usize, Vec<u8>), z: [f32; 4]) -> usize {
    (0..a.1.len() / 4)
        .filter(|i| {
            let (x, y) = ((i % a.0) as f32, (i / a.0) as f32);
            !(x >= z[0] - 3.0 && x <= z[2] + 3.0 && y >= z[1] - 3.0 && y <= z[3] + 3.0) && (0..3).any(|k| a.1[i * 4 + k].abs_diff(b.1[i * 4 + k]) > 96)
        })
        .count()
}

#[test]
fn whole_corpus_is_preserved() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/generated");
    let Ok(files) = std::fs::read_dir(&dir) else {
        eprintln!("corpus absent : test ignoré");
        return;
    };
    let pdfium = common::pdfium();
    let mut bad = Vec::new();
    for f in files.flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "pdf") && p.metadata().unwrap().len() < 20 << 20) {
        let name = f.file_name().unwrap().to_string_lossy().into_owned();
        let Ok(doc) = eng::open_typed(&pdfium, &f, None) else { continue };
        if eng::is_encrypted(&doc) {
            continue;
        }
        let bytes = doc.save_to_bytes().unwrap();
        for page in 0..doc.pages().len().min(2) {
            let before = render(&doc, page);
            let lines = eng::textedit::lines(&doc.pages().get(page).unwrap(), page);
            let started = std::time::Instant::now();
            if let Some(l) = lines.iter().filter(|l| l.text.chars().count() > 4).nth(lines.len() / 3) {
                let short: String = l.text.chars().take(l.text.chars().count() / 2).collect();
                let r = eng::textedit::rewrite(&pdfium, &bytes, page, &l.objects, &l.text, short.trim()).unwrap_or_else(|e| panic!("{name} p{page} : {e:?}"));
                let d = pdfium.load_pdf_from_byte_slice(&r.bytes, None).unwrap();
                eng::textedit::finish(&d, &d.pages().get(page).unwrap(), &mut Default::default(), &r).unwrap();
                let n = outside(&before, &render(&d, page), [l.rect[0], l.rect[1], l.rect[0] + l.rect[2], l.rect[1] + l.rect[3]]);
                eprintln!("{name} p{page} texte : {n} pixels, police gardée {}, {} ms", r.kept_font, started.elapsed().as_millis());
                if n > 0 {
                    bad.push(format!("{name} p{page} texte {n}"));
                }
            }
            // Paragraphe : laissé tel quel, puis privé d'un mot ; hors de son cadre, rien ne change.
            let paragraphs = eng::paragraph::paragraphs(&doc.pages().get(page).unwrap(), page);
            if let Some(l) = paragraphs.iter().filter(|p| p.layout.is_some() && p.text.contains(' ')).max_by_key(|p| p.layout.map(|l| l.lines)) {
                let started = std::time::Instant::now();
                let short: String = l.text.split(' ').enumerate().filter(|(i, _)| *i != 1).map(|(_, w)| w).collect::<Vec<_>>().join(" ");
                for text in [&l.text, &short] {
                    let r = eng::paragraph::reflow(&pdfium, &bytes, page, &l.objects, &l.text, text).unwrap_or_else(|e| panic!("{name} p{page} « {text} » : {e:?}"));
                    let after = render(&pdfium.load_pdf_from_byte_slice(&r.bytes, None).unwrap(), page);
                    let zone = if *text == l.text { [-9.0; 4] } else { [l.rect[0], l.rect[1], l.rect[0] + l.rect[2].max(l.layout.unwrap().width), l.rect[1] + l.rect[3]] };
                    let n = outside(&before, &after, zone);
                    eprintln!("{name} p{page} paragraphe de {} lignes : {n} pixels, police gardée {}, {} ms", l.layout.unwrap().lines, r.kept_font, started.elapsed().as_millis());
                    if n > 0 {
                        bad.push(format!("{name} p{page} paragraphe {n}"));
                    }
                }
            }
            let started = std::time::Instant::now();
            let (w, h) = { let p = doc.pages().get(page).unwrap(); let f = eng::Frame::of(&p); (f.width(), f.height()) };
            let word = eng::text_layer(&doc.pages().get(page).unwrap()).unwrap().into_iter().flatten().filter(|w| w.t.chars().count() > 3).nth(2);
            let z = word.map_or([w * 0.4, h * 0.4, w * 0.5, h * 0.45], |w| [w.x, w.y, w.x + w.w, w.y + w.h]);
            let (out, rep) = eng::redact::apply(&pdfium, &bytes, &[(page, vec![[z[0], h - z[3], z[2], h - z[1]]])], [0, 0, 0]).unwrap_or_else(|e| panic!("{name} p{page} : {e:?}"));
            let d = pdfium.load_pdf_from_byte_vec(eng::redact::purge(&out).unwrap(), None).unwrap();
            // Le reste de la ligne touchée devient une image : son lissage change un peu.
            let n = outside(&before, &render(&d, page), if rep.chars > 0 { [0.0, z[1], w, z[3]] } else { z });
            eprintln!("{name} p{page} caviardage : {n} pixels, {rep:?}, {} ms", started.elapsed().as_millis());
            if n > 0 {
                bad.push(format!("{name} p{page} caviardage {n}"));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}
