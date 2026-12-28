//! Phase 2, « Ce qui prend de la place » et réglages avancés de la compression.

use crate::common;

use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary};
use pdfreader_engine as eng;
use pdfreader_engine::audit::{Audit, Kind, audit};
use pdfreader_engine::compress::{CompressOptions, ImageTarget, compress};

/// Image RVB bruitée, sans perte.
fn picture(w: i64, h: i64, seed: u32) -> Stream {
    let mut s = seed;
    let data: Vec<u8> = (0..w * h * 3)
        .map(|_| {
            s = s.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (s >> 16) as u8
        })
        .collect();
    let mut st = Stream::new(dictionary! { "Type" => "XObject", "Subtype" => "Image", "Width" => w, "Height" => h, "BitsPerComponent" => 8, "ColorSpace" => "DeviceRGB" }, data);
    let _ = st.compress();
    st
}

/// Deux pages, chacune avec sa copie de la même image de 800 × 800 et de la même police : posée sur 72 points
/// (800 ppp) en page 1, sur 144 points (400 ppp) dans un formulaire en page 2. Balises, vignette, données privées.
fn sample(second: u32) -> Vec<u8> {
    let mut d = Document::with_version("1.7");
    let pages = d.new_object_id();
    let font = |d: &mut Document| -> ObjectId {
        let file = d.add_object(Stream::new(dictionary! { "Length1" => 5000 }, (0..5000u32).map(|i| ((i * 7919) >> 3) as u8).collect()));
        let desc = d.add_object(dictionary! { "Type" => "FontDescriptor", "FontName" => "Essai", "Flags" => 32, "FontFile2" => file });
        d.add_object(dictionary! { "Type" => "Font", "Subtype" => "TrueType", "BaseFont" => "Essai", "FontDescriptor" => desc })
    };
    let (i1, i2) = (d.add_object(picture(800, 800, 1)), d.add_object(picture(800, 800, second)));
    let (f1, f2) = (font(&mut d), font(&mut d));
    let form = d.add_object(Stream::new(
        dictionary! { "Type" => "XObject", "Subtype" => "Form", "BBox" => vec![0.into(), 0.into(), 1.into(), 1.into()], "Resources" => dictionary! { "XObject" => dictionary! { "Im" => i2 } } },
        b"q 2 0 0 2 0 0 cm /Im Do Q".to_vec(),
    ));
    let thumb = d.add_object(picture(60, 80, 9));
    let secret = d.add_object(Stream::new(Dictionary::new(), vec![b'x'; 3000]));
    let c1 = d.add_object(Stream::new(Dictionary::new(), b"q 72 0 0 72 100 100 cm /Im Do Q".to_vec()));
    let c2 = d.add_object(Stream::new(Dictionary::new(), b"q 72 0 0 72 100 100 cm /Fm Do Q".to_vec()));
    let media: Vec<Object> = vec![0.into(), 0.into(), 595.into(), 842.into()];
    let p1 = d.add_object(dictionary! { "Type" => "Page", "Parent" => pages, "MediaBox" => media.clone(), "Contents" => c1, "Thumb" => thumb, "StructParents" => 0,
        "PieceInfo" => dictionary! { "Essai" => dictionary! { "Private" => secret } }, "Resources" => dictionary! { "XObject" => dictionary! { "Im" => i1 }, "Font" => dictionary! { "F" => f1 } } });
    let p2 = d.add_object(dictionary! { "Type" => "Page", "Parent" => pages, "MediaBox" => media, "Contents" => c2, "Resources" => dictionary! { "XObject" => dictionary! { "Fm" => form }, "Font" => dictionary! { "F" => f2 } } });
    d.objects.insert(pages, Object::Dictionary(dictionary! { "Type" => "Pages", "Count" => 2, "Kids" => vec![p1.into(), p2.into()] }));
    let tag = d.add_object(dictionary! { "Type" => "StructElem", "S" => "P", "Pg" => p1, "K" => 0, "Alt" => Object::string_literal("texte de remplacement ".repeat(40)) });
    let tree = d.add_object(dictionary! { "Type" => "StructTreeRoot", "K" => tag });
    let joined = d.add_object(Stream::new(dictionary! { "Type" => "EmbeddedFile" }, vec![b'y'; 7000]));
    let spec = d.add_object(dictionary! { "Type" => "Filespec", "F" => Object::string_literal("notes.txt"), "EF" => dictionary! { "F" => joined } });
    let names = dictionary! { "EmbeddedFiles" => dictionary! { "Names" => vec![Object::string_literal("notes.txt"), spec.into()] } };
    let root = d.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages, "StructTreeRoot" => tree, "MarkInfo" => dictionary! { "Marked" => true }, "Names" => names });
    d.trailer.set("Root", root);
    let mut out = Vec::new();
    d.save_to(&mut out).unwrap();
    out
}

fn part(a: &Audit, kind: Kind) -> (u64, u32) {
    a.parts.iter().find(|p| p.kind == kind).map_or((0, 0), |p| (p.bytes, p.count))
}

fn check_sum(a: &Audit, bytes: &[u8]) {
    assert_eq!(a.total, bytes.len() as u64);
    assert_eq!(a.parts.iter().map(|p| p.bytes).sum::<u64>().abs_diff(a.total) / 1000, 0, "{a:?}");
}

/// Côtés et couleur des images du document.
fn pictures(pdf: &[u8]) -> Vec<(i64, String)> {
    let d = Document::load_mem(pdf).unwrap();
    let mut v: Vec<_> = d
        .objects
        .values()
        .filter_map(|o| o.as_stream().ok())
        .filter(|s| s.dict.get(b"Subtype").is_ok_and(|o| o.as_name().ok() == Some(b"Image")))
        .map(|s| (s.dict.get(b"Width").unwrap().as_i64().unwrap(), String::from_utf8_lossy(s.dict.get(b"ColorSpace").unwrap().as_name().unwrap()).to_string()))
        .collect();
    v.sort();
    v
}

#[test]
fn audit_measures_each_family() {
    let plain = sample(1);
    let a = audit(&plain).unwrap();
    println!("{a:#?}");
    check_sum(&a, &plain);
    assert_eq!(part(&a, Kind::Images).1, 2);
    assert_eq!(part(&a, Kind::Fonts).1, 2);
    assert!((10_000..12_000).contains(&part(&a, Kind::Fonts).0));
    assert!((7000..7300).contains(&part(&a, Kind::Attachments).0) && part(&a, Kind::Attachments).1 == 1);
    assert!(part(&a, Kind::Tags).0 > 800 && part(&a, Kind::Content).0 > 100);
    // La vignette est une image, mais pas une image du document.
    assert!(part(&a, Kind::Metadata).0 > 15_000);
    assert_eq!(part(&a, Kind::Leftovers).0, 0);
    let seen: Vec<_> = a.images.iter().map(|i| (i.page, i.width, i.dpi)).collect();
    assert_eq!(seen.len(), 2);
    assert!(seen.contains(&(Some(0), 800, Some(800))) && seen.contains(&(Some(1), 800, Some(400))), "{seen:?}");
}

#[test]
fn audit_sees_old_versions_and_object_streams() {
    // Même document, flux d'objets : la somme reste exacte.
    let (packed, _) = compress(&sample(2), &CompressOptions::default(), 842.0).unwrap();
    let a = audit(&packed).unwrap();
    check_sum(&a, &packed);
    assert_eq!((part(&a, Kind::Images).1, part(&a, Kind::Fonts).1), (2, 1), "{a:?}");
    assert!(part(&a, Kind::Tags).0 > 0);
    // Ajout d'une version : le contenu de la page 1 est remplacé, l'image n'est plus utilisée.
    let before = sample(2);
    let old = Document::load_mem(&before).unwrap();
    let mut inc = lopdf::IncrementalDocument::create_from(before, old.clone());
    let page = old.get_pages()[&1];
    let mut dict = old.get_dictionary(page).unwrap().clone();
    dict.set("Resources", Dictionary::new());
    inc.new_document.objects.insert(page, Object::Dictionary(dict));
    let mut twice = Vec::new();
    inc.save_to(&mut twice).unwrap();
    let a = audit(&twice).unwrap();
    check_sum(&a, &twice);
    assert_eq!(part(&a, Kind::Images).1, 1);
    assert!(part(&a, Kind::Leftovers).0 > 1_900_000, "{a:?}");
    // Chiffré : refusé ; abîmé : une erreur, pas un plantage.
    if let Some(p) = common::corpus("09-chiffre-aes256.pdf") {
        assert_eq!(audit(&std::fs::read(p).unwrap()).unwrap_err().to_string(), "encrypted");
    }
    assert!(audit(b"%PDF-1.7 rien").is_err());
    for f in ["01-texte-10p.pdf", "02-texte-1000p.pdf", "04-vectoriel-transparence.pdf", "08-formulaire-acroform.pdf"] {
        let Some(p) = common::corpus(f) else { continue };
        let bytes = std::fs::read(p).unwrap();
        let t = std::time::Instant::now();
        let a = audit(&bytes).unwrap();
        println!("{f} : {:?} en {:?}", a.parts.iter().map(|p| (p.kind, p.bytes, p.count)).collect::<Vec<_>>(), t.elapsed());
        check_sum(&a, &bytes);
    }
}

#[test]
fn images_are_reduced_where_they_are_placed() {
    let at = |dpi| CompressOptions { images: Some(ImageTarget { dpi, quality: 75 }), ..Default::default() };
    // Deux images différentes : 200 ppp sur un pouce, puis sur deux.
    let (out, r) = compress(&sample(2), &at(200.0), 842.0).unwrap();
    assert_eq!(r.images_recompressed, 2);
    assert_eq!(pictures(&out).iter().map(|p| p.0).collect::<Vec<_>>(), [60, 200, 400]);
    // La même image deux fois : un seul exemplaire, assez fin pour le plus grand emploi.
    let (out, r) = compress(&sample(1), &at(200.0), 842.0).unwrap();
    assert_eq!(pictures(&out).iter().map(|p| p.0).collect::<Vec<_>>(), [60, 400]);
    // Image, fichier de police, description, police.
    assert_eq!(r.duplicates, 4);
    // Toujours lisible, et toujours dessinée sur les deux pages.
    let pdfium = common::pdfium();
    let f = std::env::temp_dir().join(format!("pdfreader-audit-{}.pdf", std::process::id()));
    std::fs::write(&f, &out).unwrap();
    let doc = eng::open_typed(&pdfium, &f, None).unwrap();
    for p in 0..2 {
        let t = eng::render_page(&doc.pages().get(p).unwrap(), 1.0).unwrap();
        let px = ((t.height as usize - 130) * t.width as usize + 130) * 4;
        assert!(t.rgba[px] < 250, "image absente de la page {p}");
    }
    drop(doc);
    let _ = std::fs::remove_file(&f);
}

#[test]
fn chosen_elements_are_removed() {
    // Sans perte : seuls les doublons partent.
    let (out, r) = compress(&sample(1), &CompressOptions::default(), 842.0).unwrap();
    assert_eq!((r.duplicates, r.images_recompressed), (4, 0));
    let a = audit(&out).unwrap();
    assert!(part(&a, Kind::Tags).0 > 0 && part(&a, Kind::Attachments).0 > 0 && part(&a, Kind::Metadata).0 > 0);
    assert_eq!(pictures(&out).last().unwrap().1, "DeviceRGB");
    // Tout retirer, en gris.
    let all = CompressOptions { images: None, gray: true, private: true, tags: true, attachments: true };
    let (out, _) = compress(&sample(1), &all, 842.0).unwrap();
    let a = audit(&out).unwrap();
    assert_eq!((part(&a, Kind::Tags).0, part(&a, Kind::Attachments).0, part(&a, Kind::Metadata).0), (0, 0, 0), "{a:?}");
    assert_eq!(pictures(&out), [(800, "DeviceGray".to_string())]);
    // Masque avec une couleur de fond en trois composantes : l'image reste en couleur.
    let mut d = Document::load_mem(&out).unwrap();
    let mut mask = picture(8, 8, 3);
    mask.dict.set("Matte", vec![0.into(), 0.into(), 0.into()]);
    let mask = d.add_object(mask);
    let id = *d.objects.iter().find(|(_, o)| o.as_stream().is_ok_and(|s| s.dict.get(b"Width").is_ok_and(|w| w.as_i64().ok() == Some(800)))).unwrap().0;
    let mut image = picture(800, 800, 4);
    image.dict.set("SMask", mask);
    d.objects.insert(id, Object::Stream(image));
    let mut with_matte = Vec::new();
    d.save_to(&mut with_matte).unwrap();
    let (out, _) = compress(&with_matte, &all, 842.0).unwrap();
    assert_eq!(pictures(&out).last().unwrap(), &(800, "DeviceRGB".to_string()));
}

/// Tous les PDF d'un dossier : somme de l'audit, durée, et aspect des pages après une compression sans perte.
/// `DOSSIER=… cargo test -p pdfreader-engine --test all real_audit -- --ignored --nocapture`
#[test]
#[ignore = "dossier à donner"]
fn real_audit() {
    let dir = std::env::var("DOSSIER").expect("DOSSIER");
    let pdfium = common::pdfium();
    let tmp = std::env::temp_dir().join(format!("pdfreader-real-audit-{}.pdf", std::process::id()));
    let mut wrong = Vec::new();
    for f in std::fs::read_dir(dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "pdf")) {
        let name = f.file_name().unwrap().to_string_lossy().to_string();
        let bytes = std::fs::read(&f).unwrap();
        let t = std::time::Instant::now();
        let a = match audit(&bytes) {
            Ok(a) => a,
            Err(e) => {
                println!("{name} : {e:#}");
                continue;
            }
        };
        let took = t.elapsed();
        let sum: u64 = a.parts.iter().map(|p| p.bytes).sum();
        println!("{name} : {} Ko en {took:?} {:?}", a.total / 1024, a.parts.iter().map(|p| format!("{:?} {} %", p.kind, p.bytes * 100 / a.total.max(1))).collect::<Vec<_>>());
        if sum.abs_diff(a.total) > a.total / 200 + 64 {
            wrong.push(format!("{name} : somme {sum} pour {}", a.total));
        }
        if a.total > 60 << 20 {
            continue;
        }
        let t = std::time::Instant::now();
        let (out, r) = compress(&bytes, &CompressOptions::default(), 842.0).unwrap();
        println!("    sans perte : {} Ko, {} doublons, {:?}", out.len() / 1024, r.duplicates, t.elapsed());
        std::fs::write(&tmp, &out).unwrap();
        let (Ok(x), Ok(y)) = (eng::open_typed(&pdfium, &f, None), eng::open_typed(&pdfium, &tmp, None)) else {
            wrong.push(format!("{name} : illisible après compression"));
            continue;
        };
        for p in 0..x.pages().len().min(12) {
            let shot = |d: &pdfium_render::prelude::PdfDocument| eng::render_page(&d.pages().get(p).unwrap(), 0.7).unwrap().rgba;
            if shot(&x) != shot(&y) {
                wrong.push(format!("{name} : page {} différente", p + 1));
            }
        }
    }
    let _ = std::fs::remove_file(&tmp);
    assert!(wrong.is_empty(), "{wrong:#?}");
}
