//! Phase 2, « Redresser et nettoyer un scan » : pages numérisées fabriquées à partir de vrais
//! textes (penchées, jaunies, ombrées, poussiéreuses, à bords noirs, couchées), puis corrigées.

use crate::common;

use lopdf::{Dictionary, Document, Object, Stream};
use pdfium_render::prelude::*;
use pdfreader_engine as eng;
use pdfreader_engine::scans::{ScanOptions, ScanReport, apply, is_scan, study};

const ALL: ScanOptions = ScanOptions { straighten: true, upright: false, whiten: true, clean: true };

/// Image RVB, haut en premier.
#[derive(Clone)]
struct Pic {
    w: usize,
    h: usize,
    rgb: Vec<u8>,
}

impl Pic {
    fn of(page: &PdfPage, dpi: f32) -> Pic {
        let t = eng::render_page(page, dpi / 72.0).unwrap();
        Pic { w: t.width as usize, h: t.height as usize, rgb: t.rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect() }
    }

    fn at(&self, x: f32, y: f32, out: [f32; 3]) -> [f32; 3] {
        let (x0, y0) = (x.floor(), y.floor());
        let mut c = [0f32; 3];
        for (dx, dy) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
            let (u, v) = (x0 + dx, y0 + dy);
            let k = (1.0 - (x - u).abs()) * (1.0 - (y - v).abs());
            let inside = u >= 0.0 && v >= 0.0 && (u as usize) < self.w && (v as usize) < self.h;
            for n in 0..3 {
                c[n] += k * if inside { self.rgb[(v as usize * self.w + u as usize) * 3 + n] as f32 } else { out[n] };
            }
        }
        c
    }

    /// Penchée de `deg` dans le sens des aiguilles d'une montre ; hors de la feuille : `out`.
    fn tilted(&self, deg: f32, out: [f32; 3]) -> Pic {
        let (s, c) = deg.to_radians().sin_cos();
        let (cx, cy) = (self.w as f32 / 2.0, self.h as f32 / 2.0);
        let rgb = (0..self.w * self.h)
            .flat_map(|i| {
                let (x, y) = ((i % self.w) as f32 + 0.5 - cx, (i / self.w) as f32 + 0.5 - cy);
                self.at(x * c + y * s + cx - 0.5, y * c - x * s + cy - 0.5, out).map(|v| v.round() as u8)
            })
            .collect();
        Pic { rgb, ..*self }
    }

    fn map(mut self, f: impl Fn(usize, usize, [f32; 3]) -> [f32; 3]) -> Pic {
        let w = self.w;
        for (i, p) in self.rgb.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            *p = f(i % w, i / w, p.map(f32::from)).map(|v| v.clamp(0.0, 255.0).round() as u8);
        }
        self
    }

    /// Papier jauni, ombre de la reliure à gauche, encre délavée, grain.
    fn aged(self) -> Pic {
        let w = self.w as f32;
        let mut seed = 7u32;
        let noise: Vec<f32> = (0..self.w * self.h)
            .map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (seed >> 24) as f32 / 255.0 - 0.5
            })
            .collect();
        let row = self.w;
        self.map(move |x, y, p| {
            let shade = 1.0 - 0.45 * (-(x as f32) / (w * 0.06)).exp() - 0.08 * (y as f32 / 3000.0);
            let n = noise[y * row + x] * 10.0;
            let paper = [238.0, 224.0, 192.0];
            [0, 1, 2].map(|k| (60.0 + p[k] / 255.0 * (paper[k] - 60.0)) * shade + n)
        })
    }

    fn dot(&mut self, x: usize, y: usize, side: usize, v: u8) {
        for j in y..(y + side).min(self.h) {
            for i in x..(x + side).min(self.w) {
                self.rgb[(j * self.w + i) * 3..][..3].fill(v);
            }
        }
    }

    fn jpeg(&self) -> Stream {
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 80).encode(&self.rgb, self.w as u32, self.h as u32, image::ExtendedColorType::Rgb8).unwrap();
        self.stream("DeviceRGB", 8, Some("DCTDecode"), out)
    }

    /// Un bit par pixel.
    fn bits(&self) -> Stream {
        let mut out = Vec::new();
        for row in self.rgb.chunks_exact(self.w * 3) {
            for eight in row.chunks(24) {
                out.push(eight.as_chunks::<3>().0.iter().enumerate().fold(0u8, |a, (i, p)| a | (((p[1] >= 128) as u8) << (7 - i))));
            }
        }
        self.stream("DeviceGray", 1, None, out)
    }

    fn stream(&self, space: &str, bits: i64, filter: Option<&str>, data: Vec<u8>) -> Stream {
        let mut d = Dictionary::new();
        for (k, v) in [("Type", "XObject"), ("Subtype", "Image"), ("ColorSpace", space)] {
            d.set(k, Object::Name(v.into()));
        }
        for (k, v) in [("Width", self.w as i64), ("Height", self.h as i64), ("BitsPerComponent", bits)] {
            d.set(k, Object::Integer(v));
        }
        if let Some(f) = filter {
            d.set("Filter", Object::Name(f.into()));
            return Stream::new(d, data).with_compression(false);
        }
        let mut s = Stream::new(d, data);
        s.compress().unwrap();
        s
    }
}

/// PDF d'une page A4 par lot d'images ; `draw` : contenu, où /I0, /I1… sont les images.
fn sheets(pages: Vec<(Vec<Stream>, String)>) -> Vec<u8> {
    let mut doc = Document::with_version("1.7");
    let root = doc.new_object_id();
    let mut kids = Vec::new();
    for (images, draw) in pages {
        let mut x = Dictionary::new();
        for (i, s) in images.into_iter().enumerate() {
            let id = doc.add_object(s);
            x.set(format!("I{i}"), Object::Reference(id));
        }
        let mut font = Dictionary::new();
        for (k, v) in [("Type", "Font"), ("Subtype", "Type1"), ("BaseFont", "Helvetica")] {
            font.set(k, Object::Name(v.into()));
        }
        let mut fonts = Dictionary::new();
        fonts.set("F", Object::Dictionary(font));
        let mut res = Dictionary::new();
        res.set("XObject", Object::Dictionary(x));
        res.set("Font", Object::Dictionary(fonts));
        let c = doc.add_object(Stream::new(Dictionary::new(), draw.into_bytes()));
        let mut p = Dictionary::new();
        p.set("Type", Object::Name("Page".into()));
        p.set("Parent", Object::Reference(root));
        p.set("MediaBox", Object::Array([0, 0, 595, 842].map(Object::Integer).to_vec()));
        p.set("Resources", Object::Dictionary(res));
        p.set("Contents", Object::Reference(c));
        kids.push(Object::Reference(doc.add_object(p)));
    }
    let mut tree = Dictionary::new();
    tree.set("Type", Object::Name("Pages".into()));
    tree.set("Count", Object::Integer(kids.len() as i64));
    tree.set("Kids", Object::Array(kids));
    doc.objects.insert(root, Object::Dictionary(tree));
    let mut cat = Dictionary::new();
    cat.set("Type", Object::Name("Catalog".into()));
    cat.set("Pages", Object::Reference(root));
    let cat = doc.add_object(cat);
    doc.trailer.set("Root", Object::Reference(cat));
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

const FULL: &str = "q 595 0 0 842 0 0 cm /I0 Do Q";

fn load(pdfium: &Pdfium, bytes: Vec<u8>) -> PdfDocument<'_> {
    pdfium.load_pdf_from_byte_vec(bytes, None).unwrap()
}

/// Corrige toutes les pages ; garde l'avant et l'après si PDFREADER_KEEP donne un dossier.
fn fixed(pdfium: &Pdfium, name: &str, plain: Vec<u8>, opts: &ScanOptions) -> (Vec<u8>, Vec<ScanReport>) {
    let doc = load(pdfium, plain.clone());
    let mut fixes = Vec::new();
    for (i, page) in doc.pages().iter().enumerate() {
        let t = std::time::Instant::now();
        let f = study(&page, i as i32, opts).unwrap();
        eprintln!("{name} p{} : {:?} en {:?}", i + 1, f.report, t.elapsed());
        fixes.push(f);
    }
    let reports = fixes.iter().map(|f| f.report).collect();
    let out = apply(pdfium, &plain, fixes).unwrap();
    eprintln!("{name} : {} → {} octets", plain.len(), out.len());
    if let Ok(dir) = std::env::var("PDFREADER_KEEP") {
        let back = load(pdfium, out.clone());
        for (side, d) in [("avant", &doc), ("apres", &back)] {
            for (i, page) in d.pages().iter().enumerate() {
                let p = Pic::of(&page, 110.0);
                image::RgbImage::from_raw(p.w as u32, p.h as u32, p.rgb).unwrap().save(format!("{dir}/{name}-{}-{side}.png", i + 1)).unwrap();
            }
        }
        std::fs::write(format!("{dir}/{name}.pdf"), &out).unwrap();
    }
    (out, reports)
}

/// Page de texte nette, à 300 ppp.
fn text_page(pdfium: &Pdfium) -> Option<Pic> {
    let src = common::corpus("01-texte-10p.pdf")?;
    let doc = eng::open_typed(pdfium, &src, None).unwrap();
    let p = Pic::of(&doc.pages().get(0).unwrap(), 300.0);
    Some(p)
}

#[test]
fn tilted_pages_are_straightened() {
    let pdfium = common::pdfium();
    let Some(p) = text_page(&pdfium) else { return };
    let angles = [-7.3f32, -2.0, -0.35, 0.0, 0.5, 1.2, 4.6, 11.0];
    let plain = sheets(angles.iter().map(|a| (vec![p.tilted(*a, [255.0; 3]).jpeg()], FULL.to_string())).collect());
    let only = ScanOptions { whiten: false, clean: false, ..ALL };
    let (out, reports) = fixed(&pdfium, "penche", plain, &only);
    for (a, r) in angles.iter().zip(&reports) {
        assert!(r.scanned && (r.angle - a).abs() < 0.06, "{a} : {r:?}");
        assert!(!r.whitened && r.specks == 0);
    }
    // Relue, chaque page est droite : plus rien à faire.
    let doc = load(&pdfium, out);
    for (i, page) in doc.pages().iter().enumerate() {
        assert_eq!(study(&page, i as i32, &only).unwrap().report.angle, 0.0, "page {i}");
    }
}

#[test]
fn an_old_scan_becomes_clean() {
    let pdfium = common::pdfium();
    let Some(p) = text_page(&pdfium) else { return };
    let mut old = p.tilted(1.8, [255.0; 3]).aged();
    for (x, y) in [(300, 3300), (1200, 3280), (2300, 1700), (2330, 300), (900, 60)] {
        old.dot(x, y, 4, 70);
    }
    // Feuille posée de travers sur la vitre : bande noire en bas et coin à droite.
    let (w, h) = (old.w, old.h);
    let old = old.map(move |x, y, p| if y + 60 > h || (w - x) * 40 < y { [18.0; 3] } else { p });
    let (out, reports) = fixed(&pdfium, "ancien", sheets(vec![(vec![old.jpeg()], FULL.to_string())]), &ALL);
    let r = reports[0];
    assert!((r.angle - 1.8).abs() < 0.06 && r.whitened && r.specks >= 5 && r.edges >= 2, "{r:?}");
    let doc = load(&pdfium, out);
    let got = Pic::of(&doc.pages().get(0).unwrap(), 100.0);
    let bare = got.rgb.as_chunks::<3>().0.iter().filter(|p| p.iter().all(|v| *v >= 250)).count() as f32 / (got.w * got.h) as f32;
    assert!(bare > 0.8, "papier blanc : {bare}");
}

/// Part de l'encre d'une page qui se retrouve à la même place dans l'autre.
fn same_ink(a: &Pic, b: &Pic) -> f32 {
    let dark = |p: &Pic, x: usize, y: usize| p.rgb[(y * p.w + x) * 3 + 1] < 140;
    let (mut ink, mut hit) = (0, 0);
    for y in 2..a.h.min(b.h) - 2 {
        for x in 2..a.w.min(b.w) - 2 {
            if dark(a, x, y) {
                ink += 1;
                hit += (y - 2..=y + 2).any(|v| (x - 2..=x + 2).any(|u| dark(b, u, v))) as usize;
            }
        }
    }
    hit as f32 / ink.max(1) as f32
}

fn strips(p: &Pic, n: usize) -> (Vec<Stream>, String) {
    let each = p.h / n;
    let mut draw = String::new();
    let mut images = Vec::new();
    for i in 0..n {
        let part = Pic { w: p.w, h: each, rgb: p.rgb[i * each * p.w * 3..(i + 1) * each * p.w * 3].to_vec() };
        images.push(part.jpeg());
        draw += &format!("q 595 0 0 {} 0 {} cm /I{i} Do Q ", 842.0 / n as f32, 842.0 * (n - 1 - i) as f32 / n as f32);
    }
    (images, draw)
}

/// Façons dont les scanners rangent une page : bandes, encre en pochoir sur un fond de couleur,
/// pochoir seul, noir et blanc, page tournée. Toutes deviennent la même page droite.
#[test]
fn every_kind_of_scan_is_read() {
    let pdfium = common::pdfium();
    let Some(p) = text_page(&pdfium) else { return };
    let bent = p.tilted(2.3, [255.0; 3]);
    let stencil = |p: &Pic| {
        let mut s = p.bits();
        s.dict.remove(b"ColorSpace");
        s.dict.set("ImageMask", Object::Boolean(true));
        s
    };
    let ground = Pic { w: 100, h: 140, rgb: [235, 228, 205].repeat(100 * 140) };
    let turned = Pic { w: bent.h, h: bent.w, rgb: (0..bent.w * bent.h).flat_map(|i| { let (x, y) = (i % bent.h, i / bent.h); bent.rgb[((bent.h - 1 - x) * bent.w + y) * 3..][..3].to_vec() }).collect() };
    let pages = vec![
        strips(&bent, 7),
        (vec![ground.jpeg(), stencil(&bent)], "q 595 0 0 842 0 0 cm /I0 Do Q q 0.1 0.1 0.1 rg 595 0 0 842 0 0 cm /I1 Do Q".into()),
        (vec![stencil(&bent)], "0 g ".to_string() + FULL),
        (vec![bent.bits()], FULL.into()),
        // Pixels couchés, remis debout par la matrice.
        (vec![turned.jpeg()], "q 0 842 -595 0 595 0 cm /I0 Do Q".into()),
        // « Q » en trop et état laissé ouvert.
        (vec![bent.jpeg()], "Q q 0.5 0 0 0.5 0 0 cm q 1190 0 0 1684 0 0 cm /I0 Do".into()),
    ];
    let n = pages.len();
    let (out, reports) = fixed(&pdfium, "sortes", sheets(pages), &ALL);
    let doc = load(&pdfium, out.clone());
    let want = Pic::of(&load(&pdfium, sheets(vec![(vec![p.jpeg()], FULL.into())])).pages().get(0).unwrap(), 100.0);
    for (i, r) in reports.iter().enumerate() {
        let page = doc.pages().get(i as i32).unwrap();
        let same = same_ink(&want, &Pic::of(&page, 100.0));
        eprintln!("sortes p{} : encre {same}", i + 1);
        assert!(r.scanned && (r.angle - 2.3).abs() < 0.06 && same > 0.97, "page {i} : {r:?}, {same}");
        // Bandes et calques réunis : une seule image, et l'ancienne n'est plus dans le fichier.
        assert_eq!(eng::pageimages::list(&page, i as i32).len(), 1, "page {i}");
    }
    let images = Document::load_mem(&out).unwrap().objects.values().filter(|o| o.as_stream().is_ok_and(|s| s.dict.get(b"Subtype").and_then(|v| v.as_name()).is_ok_and(|v| v == b"Image"))).count();
    assert_eq!(images, n);
}

/// Images à palette, inversées, ou à l'encre de couleur : les couleurs de la page restent.
#[test]
fn colours_survive() {
    let pdfium = common::pdfium();
    let Some(p) = text_page(&pdfium) else { return };
    let bent = p.tilted(1.5, [255.0; 3]);
    // Encre bleue sur papier blanc, dans une palette ; 1 ou 8 bits par pixel, ou pochoir bleu.
    let one = |palette: bool, mask: bool| {
        let mut s = bent.bits();
        if mask {
            s.dict.remove(b"ColorSpace");
            s.dict.set("ImageMask", Object::Boolean(true));
        }
        if palette {
            let table = Object::String(vec![0x14, 0x28, 0xC8, 255, 255, 255], lopdf::StringFormat::Hexadecimal);
            s.dict.set("ColorSpace", Object::Array(vec![Object::Name("Indexed".into()), Object::Name("DeviceRGB".into()), Object::Integer(1), table]));
        }
        s
    };
    let mut wide = bent.stream("DeviceGray", 8, None, bent.rgb.as_chunks::<3>().0.iter().map(|c| (c[1] > 140) as u8).collect());
    wide.dict.set("ColorSpace", one(true, false).dict.get(b"ColorSpace").unwrap().clone());
    let mask = one(false, true);
    let ink = one(true, false);
    let mut negative = Pic { rgb: bent.rgb.iter().map(|v| 255 - v).collect(), ..bent }.bits();
    negative.dict.set("Decode", Object::Array([1, 0].map(Object::Integer).to_vec()));
    let pages = vec![
        (vec![ink], FULL.to_string()),
        (vec![wide], FULL.to_string()),
        (vec![mask], "0.08 0.16 0.78 rg ".to_string() + FULL),
        (vec![negative], FULL.to_string()),
    ];
    let (out, reports) = fixed(&pdfium, "couleurs", sheets(pages), &ALL);
    let doc = load(&pdfium, out);
    let want = Pic::of(&load(&pdfium, sheets(vec![(vec![p.jpeg()], FULL.into())])).pages().get(0).unwrap(), 100.0);
    for (i, r) in reports.iter().enumerate() {
        let now = Pic::of(&doc.pages().get(i as i32).unwrap(), 100.0);
        let same = same_ink(&want, &now);
        // Pixels nettement bleus, et part de blanc.
        let blue = now.rgb.as_chunks::<3>().0.iter().filter(|c| c[2] as i32 - c[0] as i32 > 90).count();
        let white = now.rgb.as_chunks::<3>().0.iter().filter(|c| c.iter().all(|v| *v > 245)).count() as f32 / (now.w * now.h) as f32;
        eprintln!("couleurs p{} : encre {same}, bleu {blue}, blanc {white}", i + 1);
        assert!((r.angle - 1.5).abs() < 0.06 && same > 0.97 && white > 0.8 && (blue > 1000) == (i < 3), "page {i} : {r:?}");
    }
}

/// Le fichier d'essai de l'application, puis une seconde fois : plus rien à corriger, plus rien à écrire.
#[test]
fn twice_changes_nothing_more() {
    let pdfium = common::pdfium();
    let plain = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/scans.pdf")).unwrap();
    let (once, r) = fixed(&pdfium, "essai", plain, &ALL);
    assert!((r[0].angle + 1.8).abs() < 0.02 && r[0].whitened && r[0].specks > 5 && r[0].edges == 2, "{r:?}");
    assert!(r[1].angle == 0.0 && r[1].whitened && !r[2].scanned, "{r:?}");
    let (again, r) = fixed(&pdfium, "essai2", once.clone(), &ALL);
    assert!(r.iter().all(|r| !r.changed()) && again == once, "{r:?}");
    // Redressée d'abord, nettoyée ensuite : les bandes noires, devenues obliques, s'effacent aussi.
    let plain = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/scans.pdf")).unwrap();
    let (straight, _) = fixed(&pdfium, "essai3", plain, &ScanOptions { whiten: false, clean: false, ..ALL });
    let (clean, r) = fixed(&pdfium, "essai4", straight, &ALL);
    assert!(r[0].angle == 0.0 && r[0].edges == 2, "{r:?}");
    let p = Pic::of(&load(&pdfium, clean).pages().get(0).unwrap(), 60.0);
    let dark = (0..p.w * p.h).filter(|i| (i % p.w > p.w * 9 / 10 || i / p.w < p.h / 20) && p.rgb[i * 3] < 128).count();
    assert!(dark < 5, "{dark} points noirs au bord");
}

/// Page tournée, rognée : le texte de l'OCR et les commentaires suivent, le filigrane ne bouge pas.
#[test]
fn what_lies_on_the_page_follows() {
    let pdfium = common::pdfium();
    let Some(p) = text_page(&pdfium) else { return };
    let mut doc = Document::load_mem(&sheets(vec![(vec![p.tilted(-2.0, [255.0; 3]).jpeg()], FULL.to_string())])).unwrap();
    let page = *doc.get_pages().values().next().unwrap();
    let mut note = Dictionary::new();
    note.set("Type", Object::Name("Annot".into()));
    note.set("Subtype", Object::Name("Highlight".into()));
    note.set("Rect", Object::Array([500, 700, 540, 712].map(Object::Integer).to_vec()));
    note.set("QuadPoints", Object::Array([500, 712, 540, 712, 500, 700, 540, 700].map(Object::Integer).to_vec()));
    let note = doc.add_object(note);
    let d = doc.get_dictionary_mut(page).unwrap();
    d.set("Rotate", Object::Integer(90));
    d.set("CropBox", Object::Array([20, 30, 575, 812].map(Object::Integer).to_vec()));
    d.set("Annots", Object::Array(vec![Object::Reference(note)]));
    let mut plain = Vec::new();
    doc.save_to(&mut plain).unwrap();

    // Un mot reconnu, posé sur « Texte » ; un filigrane.
    let typed = load(&pdfium, plain);
    let mut fonts = eng::pagetext::FontCache::new();
    let word = {
        let page = typed.pages().get(0).unwrap();
        let word = eng::ocr::OcrWord { text: "repère".into(), x: 700.0, y: 60.0, w: 60.0, h: 14.0 };
        eng::ocr::add_layer(&typed, &page, &mut fonts, &[vec![word.clone()]]).unwrap();
        word
    };
    let config: eng::stamps::StampConfig = serde_json::from_value(serde_json::json!({
        "watermark": { "text": "COPIE", "size": 60.0, "color": [200, 0, 0], "opacity": 1.0, "diagonal": false }, "header": { "left": "", "center": "", "right": "" }, "footer": { "left": "", "center": "", "right": "" }, "size": 10.0, "color": [0, 0, 0], "margin": 30.0, "pages": [], "firstNumber": 1
    })).unwrap();
    let stamped = eng::stamps::apply(&pdfium, &typed, &mut fonts, &config, "essai", "").unwrap();
    let typed = stamped.doc.unwrap_or(typed);
    let red = |d: &PdfDocument| {
        let p = Pic::of(&d.pages().get(0).unwrap(), 100.0);
        let all: Vec<(usize, usize)> = p.rgb.as_chunks::<3>().0.iter().enumerate().filter(|(_, c)| c[0] > 150 && c[1] < 60).map(|(i, _)| (i % p.w, i / p.w)).collect();
        (all.iter().map(|v| v.0).min().unwrap(), all.iter().map(|v| v.1).min().unwrap(), all.iter().map(|v| v.0).max().unwrap(), all.iter().map(|v| v.1).max().unwrap())
    };
    let before = red(&typed);
    let plain = typed.save_to_bytes().unwrap();
    let (out, reports) = fixed(&pdfium, "suivi", plain, &ScanOptions { whiten: false, clean: false, ..ALL });
    let r = reports[0];
    assert!(r.scanned && (r.angle + 2.0).abs() < 0.06, "{r:?}");
    let back = load(&pdfium, out.clone());
    // À un point près : le lissage de ses bords dépend de ce qui est dessous.
    let after = red(&back);
    let off = [after.0.abs_diff(before.0), after.1.abs_diff(before.1), after.2.abs_diff(before.2), after.3.abs_diff(before.3)];
    assert!(off.iter().all(|d| *d <= 1), "le filigrane reste à sa place : {before:?} {after:?}");

    // Rotation de −2° autour du centre de la page affichée (782 × 555 points).
    let (cx, cy) = (391.0f32, 277.5f32);
    let moved = |x: f32, y: f32| {
        let (s, c) = (-2.0f32).to_radians().sin_cos();
        let (x, y) = (x - cx, y - cy);
        (cx + x * c + y * s, cy + y * c - x * s)
    };
    let found = eng::text_layer(&back.pages().get(0).unwrap()).unwrap().into_iter().flatten().find(|w| w.t.trim() == "repère").expect("mot de l'OCR");
    let want = moved(word.x + 30.0, word.y + 7.0);
    assert!((found.x + found.w / 2.0 - want.0).abs() < 4.0 && (found.y + found.h / 2.0 - want.1).abs() < 4.0, "{want:?} : {found:?}");
    let doc = Document::load_mem(&out).unwrap();
    let rect: Vec<f32> = doc.objects.values().filter_map(|o| o.as_dict().ok()).find(|d| d.get(b"Subtype").and_then(|v| v.as_name()).is_ok_and(|v| v == b"Highlight")).unwrap().get(b"Rect").unwrap().as_array().unwrap().iter().map(|v| v.as_float().unwrap()).collect();
    // Centre du surlignage dans la page tournée d'un quart de tour : (y − 30, x − 20).
    let want = moved(706.0 - 30.0, 520.0 - 20.0);
    let got = ((rect[1] + rect[3]) / 2.0 - 30.0, (rect[0] + rect[2]) / 2.0 - 20.0);
    assert!((got.0 - want.0).abs() < 0.3 && (got.1 - want.1).abs() < 0.3 && (rect[2] - rect[0] - 40.0).abs() < 0.01, "{want:?} : {got:?}");
}

/// Ce qui n'est pas un scan ne change pas ; ni une page déjà nette.
#[test]
fn other_pages_are_left_alone() {
    let pdfium = common::pdfium();
    let Some(p) = text_page(&pdfium) else { return };
    let bent = p.tilted(3.0, [255.0; 3]);
    let plain = sheets(vec![
        // Diapositive : image de fond et vrai texte.
        (vec![bent.jpeg()], FULL.to_string() + " BT /F 20 Tf 50 50 Td (Vrai texte) Tj ET"),
        // Petite image dans une page vide.
        (vec![bent.jpeg()], "q 200 0 0 280 100 100 cm /I0 Do Q".into()),
        (vec![], "0 0 100 100 re f".into()),
        (vec![p.jpeg()], FULL.into()),
    ]);
    let doc = load(&pdfium, plain.clone());
    let scans: Vec<bool> = doc.pages().iter().map(|p| is_scan(&p)).collect();
    assert_eq!(scans, [false, false, false, true]);
    let (out, reports) = fixed(&pdfium, "autres", plain.clone(), &ALL);
    assert!(reports.iter().all(|r| !r.changed()), "{reports:?}");
    assert_eq!(out, plain, "document inchangé");
}

/// Pages couchées ou à l'envers, remises debout grâce à l'OCR de Windows.
#[test]
fn sideways_pages_are_turned_upright() {
    if eng::ocr::languages().is_empty() {
        eprintln!("aucune langue OCR installée dans Windows : test ignoré");
        return;
    }
    let pdfium = common::pdfium();
    let Some(p) = text_page(&pdfium) else { return };
    let plain = sheets((0..4).map(|_| (vec![p.jpeg()], FULL.to_string())).collect());
    let doc = load(&pdfium, plain);
    for q in 0..4 {
        eng::pages::rotate(&doc, &[q], q).unwrap();
    }
    let only = ScanOptions { straighten: false, upright: true, whiten: false, clean: false };
    let (out, reports) = fixed(&pdfium, "couchees", doc.save_to_bytes().unwrap(), &only);
    assert_eq!(reports.iter().map(|r| r.quarters).collect::<Vec<_>>(), [0, 3, 2, 1]);
    let doc = load(&pdfium, out);
    assert!(doc.pages().iter().all(|p| eng::Frame::of(&p).rot == 0));
}
