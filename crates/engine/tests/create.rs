//! Phase 2, « Créer un PDF » : pages blanches, texte mis en pages (coupures, tabulations, sauts de
//! page, polices de secours), contenu du presse-papiers.

use crate::common;

use pdfreader_engine as eng;
use pdfreader_engine::create::{TextPageOptions, blank_pages, text_pdf};
use pdfreader_engine::images::{ImagePageOptions, PageSize, add_image_bytes};
use pdfreader_engine::pagetext::Family;

const A4: TextPageOptions = TextPageOptions { width: 595.28, height: 841.89, margin: 56.7, family: Family::Sans, size: 11.0 };

#[test]
fn blank() {
    let pdfium = common::pdfium();
    let doc = pdfium.create_new_pdf().unwrap();
    blank_pages(&doc, 3, 842.0, 595.0).unwrap();
    assert_eq!(doc.pages().len(), 3);
    let p = doc.pages().get(2).unwrap();
    assert_eq!((p.width().value, p.height().value), (842.0, 595.0));
    assert!(blank_pages(&doc, 0, 595.0, 842.0).is_err() && blank_pages(&doc, 1001, 595.0, 842.0).is_err());
}

/// Lignes d'une page telles que PDFium les relit : texte, gauche, droite, haut.
fn lines(doc: &pdfium_render::prelude::PdfDocument, page: i32) -> Vec<String> {
    doc.pages().get(page).unwrap().text().unwrap().all().lines().map(|l| l.trim_end().to_string()).collect()
}

#[test]
fn text_is_laid_out() {
    let pdfium = common::pdfium();
    // Un paragraphe long : coupé entre les mots, jamais hors des marges, aucun mot perdu.
    let words: Vec<String> = (0..2000).map(|i| format!("mot{i}")).collect();
    let r = text_pdf(&words.join(" "), &A4).unwrap();
    let doc = pdfium.load_pdf_from_byte_vec(r.bytes, None).unwrap();
    assert!(r.pages > 1 && doc.pages().len() as usize == r.pages && r.missing == 0);
    let mut read = Vec::new();
    for p in doc.pages().iter() {
        let t = p.text().unwrap();
        for c in t.chars().iter().filter(|c| c.unicode_char().is_some_and(|c| !c.is_whitespace())) {
            let b = c.loose_bounds().unwrap();
            assert!(b.left().value > 56.0 && b.right().value < 595.28 - 56.0, "{b:?}");
            assert!(b.bottom().value > 54.0 && b.top().value < 841.89 - 54.0, "{b:?}");
        }
        read.extend(t.all().split_whitespace().map(str::to_string));
    }
    assert_eq!(read, words);

    // Un mot plus long que la ligne est coupé ; lignes vides, accents et sauts de page gardés.
    let long = "x".repeat(300);
    let r = text_pdf(&format!("Été à Nîmes\r\n\r\n{long}\nfin\u{c}Seconde page"), &A4).unwrap();
    let doc = pdfium.load_pdf_from_byte_vec(r.bytes, None).unwrap();
    assert_eq!(r.pages, 2);
    let l = lines(&doc, 0);
    assert_eq!(l[0], "Été à Nîmes");
    assert_eq!(l.iter().map(|s| s.matches('x').count()).sum::<usize>(), 300);
    assert!(l.iter().filter(|s| s.contains('x')).count() >= 3 && l.last().unwrap() == "fin", "{l:?}");
    assert_eq!(lines(&doc, 1), ["Seconde page"]);

    // Colonnes d'un tableur : alignées sur les tabulations, quelle que soit la longueur des mots.
    let r = text_pdf("a\t12\nbcd\t7", &A4).unwrap();
    let doc = pdfium.load_pdf_from_byte_vec(r.bytes, None).unwrap();
    let page = doc.pages().get(0).unwrap();
    let t = page.text().unwrap();
    let left = |c: char| t.chars().iter().find(|x| x.unicode_char() == Some(c)).unwrap().loose_bounds().unwrap().left().value;
    assert!((left('1') - 92.7).abs() < 0.5 && (left('7') - 92.7).abs() < 0.5, "{} {}", left('1'), left('7'));

    let err = |t: &str| text_pdf(t, &A4).err().unwrap().to_string();
    assert_eq!((err(" \n\t").as_str(), err(&"a".repeat(1_000_001)).as_str()), ("text_empty", "text_too_long"));
}

#[test]
fn text_uses_other_fonts_when_needed() {
    let pdfium = common::pdfium();
    // Grec et cyrillique : dans la police choisie. Flèche, coche, kanji, émoji : dans une autre.
    for family in [Family::Sans, Family::Serif, Family::Mono] {
        let text = "Αθήνα Москва → ✓ 😀";
        let r = text_pdf(text, &TextPageOptions { family, ..A4 }).unwrap();
        assert_eq!(r.missing, 0, "{family:?}");
        assert!(r.bytes.len() < 60_000, "{} octets : police non réduite", r.bytes.len());
        let doc = pdfium.load_pdf_from_byte_vec(r.bytes, None).unwrap();
        assert_eq!(lines(&doc, 0), [text], "{family:?}");
    }
    // Un caractère que rien ne sait écrire : signalé, remplacé, le reste intact.
    let r = text_pdf("a\u{E123}b", &A4).unwrap();
    let doc = pdfium.load_pdf_from_byte_vec(r.bytes, None).unwrap();
    assert_eq!((r.missing, lines(&doc, 0)), (1, vec!["a?b".to_string()]));
    // Puce de Word.
    let r = text_pdf("\u{F0B7}\tun", &A4).unwrap();
    let doc = pdfium.load_pdf_from_byte_vec(r.bytes, None).unwrap();
    assert_eq!(r.missing, 0);
    assert!(lines(&doc, 0)[0].starts_with('•'));
}

#[test]
fn chinese_wraps_without_spaces() {
    let text = "汉字排版测试".repeat(40);
    let Ok(r) = text_pdf(&text, &A4) else { panic!("texte refusé") };
    if r.missing > 0 {
        eprintln!("aucune police chinoise installée : test ignoré");
        return;
    }
    let pdfium = common::pdfium();
    let doc = pdfium.load_pdf_from_byte_vec(r.bytes, None).unwrap();
    let l = lines(&doc, 0);
    assert!(l.len() >= 5, "{l:?}");
    assert_eq!(l.concat(), text);
}

/// Le presse-papiers est lu pour de vrai, mais dans une station de fenêtres à part : celui de
/// l'utilisateur n'est jamais touché. Comme tout le programme change de station, l'essai se fait
/// dans un second programme.
#[cfg(windows)]
#[test]
fn clipboard_is_read() {
    let out = std::process::Command::new(std::env::current_exe().unwrap()).args(["create::clipboard_apart", "--exact", "--ignored", "--nocapture", "--test-threads=1"]).output().unwrap();
    let log = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success() && log.contains("1 passed"), "{log}");
}

#[cfg(windows)]
#[test]
#[ignore = "lancé par clipboard_is_read"]
fn clipboard_apart() {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::DataExchange::*;
    use windows::Win32::System::Memory::*;
    use windows::Win32::System::StationsAndDesktops::*;
    use windows::core::{PCWSTR, w};

    unsafe {
        let station = CreateWindowStationW(PCWSTR::null(), 0, 0x37F, None).expect("station de fenêtres");
        SetProcessWindowStation(station).expect("changement de station");
        // Tout ce que le test écrit doit aller dans cette station : sinon, on s'arrête là.
        let mut name = [0u16; 128];
        GetUserObjectInformationW(HANDLE(station.0), UOI_NAME, Some(name.as_mut_ptr() as _), 256, None).unwrap();
        assert!(!String::from_utf16_lossy(&name).starts_with("WinSta0"));
    }
    let put = |items: &[(u32, Vec<u8>)]| unsafe {
        OpenClipboard(None).unwrap();
        EmptyClipboard().unwrap();
        for (format, bytes) in items {
            let h = GlobalAlloc(GMEM_MOVEABLE, bytes.len()).unwrap();
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), GlobalLock(h) as *mut u8, bytes.len());
            let _ = GlobalUnlock(h);
            SetClipboardData(*format, Some(HANDLE(h.0))).unwrap();
        }
        CloseClipboard().unwrap();
    };
    let utf16 = |s: &str| s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
    let read = || eng::clipboard::read().unwrap();

    put(&[]);
    let c = read();
    assert!(c.files.is_empty() && c.text.is_none() && c.image.is_none());

    // Image de Windows : 2 × 2, 32 bits, dont l'octet « alpha » vaut 0 (elle reste opaque).
    let mut dib = Vec::new();
    for v in [40u32, 2, 2, 1 | 32 << 16, 0, 16, 0, 0, 0, 0] {
        dib.extend(v.to_le_bytes());
    }
    dib.extend([0, 0, 255, 0].repeat(4));
    put(&[(8, dib), (13, utf16("Été\tdéjà"))]);
    let c = read();
    assert_eq!(c.text.as_deref(), Some("Été\tdéjà"));
    let i = c.image.unwrap();
    assert_eq!((i.width, i.height), (2, 2));
    let px = image::load_from_memory(&i.png).unwrap().to_rgba8();
    assert!(px.pixels().all(|p| p.0 == [255, 0, 0, 255]));

    // PNG transparent : préféré à l'image de Windows.
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(1000, 500, image::Rgba([0, 0, 255, 128])).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    put(&[(unsafe { RegisterClipboardFormatW(w!("PNG")) }, png.clone())]);
    let i = read().image.unwrap();
    assert!(i.png == png && (i.width, i.height) == (1000, 500));
    assert_eq!(image::load_from_memory(&i.preview).unwrap().width(), 640);
    // Un contenu abîmé est ignoré, sans erreur.
    put(&[(8, vec![40, 0, 0, 0, 255, 255, 255, 127]), (13, utf16("  "))]);
    let c = read();
    assert!(c.image.is_none() && c.text.is_none());

    // Fichiers copiés dans l'Explorateur (DROPFILES).
    let mut drop = Vec::new();
    for v in [20u32, 0, 0, 0, 1] {
        drop.extend(v.to_le_bytes());
    }
    drop.extend(utf16("C:\\Été\\a.pdf"));
    drop.extend(utf16("C:\\b.png"));
    drop.extend([0, 0]);
    put(&[(15, drop)]);
    let c = read();
    assert_eq!(c.files, [std::path::PathBuf::from("C:\\Été\\a.pdf"), "C:\\b.png".into()]);
}

#[test]
fn image_from_memory() {
    let pdfium = common::pdfium();
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(96, 48, image::Rgba([200, 0, 0, 255])).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    let doc = pdfium.create_new_pdf().unwrap();
    add_image_bytes(&doc, 0, png, &ImagePageOptions { size: PageSize::Image, margin: 0.0 }).unwrap();
    let p = doc.pages().get(0).unwrap();
    assert_eq!((p.width().value, p.height().value), (72.0, 36.0));
    assert!(add_image_bytes(&doc, 1, b"rien".to_vec(), &ImagePageOptions { size: PageSize::A4, margin: 0.0 }).is_err());
}
