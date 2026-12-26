//! Phase 2, « Signer avec un certificat ». Les identités de test vivent dans des fichiers
//! temporaires : rien n'est ajouté aux certificats de Windows.
#![cfg(windows)]

use std::path::PathBuf;
use std::sync::OnceLock;

use lopdf::{Document, IncrementalDocument, Object, ObjectId, dictionary};
use pdfium_render::prelude::*;
use pdfreader_engine as eng;
use pdfreader_engine::certs::{self, Identity, NewIdentity, Source};
use pdfreader_engine::sign::{Request, sign};

use crate::common::{corpus, pdfium};

const PASSWORD: &str = "clé d'essai 1";

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pdfreader-sign-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

/// Une seule identité pour tous les tests : créer la clé prend du temps.
pub fn identity() -> &'static (Identity, Source) {
    static ID: OnceLock<(Identity, Source)> = OnceLock::new();
    ID.get_or_init(|| {
        let path = temp("identite.pfx");
        let id = certs::create(&NewIdentity { name: "Élodie \"Lo\" Martin, juriste".into(), organization: "Société d'essai + fils".into(), email: "essai@example.com".into(), file: Some((path.clone(), PASSWORD.into())) }).unwrap();
        (id, Source::File { path, password: PASSWORD.into() })
    })
}

pub fn blank(rotate: i64, crop: bool, fields: bool) -> Vec<u8> {
    let mut d = Document::with_version("1.7");
    let pages = d.new_object_id();
    let mut p = dictionary! {"Type"=>"Page","Parent"=>pages,"MediaBox"=>vec![0.into(),0.into(),400.into(),600.into()],"Rotate"=>rotate};
    if crop {
        p.set("CropBox", vec![Object::from(50), 40.into(), 380.into(), 560.into()]);
    }
    let mut cat = dictionary! {"Type"=>"Catalog","Pages"=>pages};
    if fields {
        let rect = |y: i64| vec![Object::from(40), y.into(), 240.into(), (y + 60).into()];
        let sig = d.add_object(dictionary! {"Type"=>"Annot","Subtype"=>"Widget","FT"=>"Sig","T"=>Object::string_literal("Bon pour accord"),"Rect"=>rect(400),"F"=>4});
        let text = d.add_object(dictionary! {"Type"=>"Annot","Subtype"=>"Widget","FT"=>"Tx","T"=>Object::string_literal("Nom"),"Rect"=>rect(300),"F"=>4});
        p.set("Annots", vec![sig.into(), text.into()]);
        cat.set("AcroForm", dictionary! {"Fields"=>vec![sig.into(), text.into()]});
    }
    let pg = d.add_object(p);
    d.objects.insert(pages, Object::Dictionary(dictionary! {"Type"=>"Pages","Count"=>1,"Kids"=>vec![pg.into()]}));
    let cat = d.add_object(cat);
    d.trailer.set("Root", cat);
    let mut b = Vec::new();
    d.save_to(&mut b).unwrap();
    b
}

pub fn frame(pdfium: &Pdfium, bytes: &[u8]) -> eng::Frame {
    eng::Frame::of(&pdfium.load_pdf_from_byte_slice(bytes, None).unwrap().pages().get(0).unwrap())
}

pub fn request<'a>(frame: eng::Frame, field: Option<i32>, lines: &'a [String]) -> Request<'a> {
    Request { page: 0, frame, field, rect: [60.0, 100.0, 200.0, 70.0], name: "Élodie Martin", reason: "Bon pour accord", location: "Orléans", lines, text_image: None, picture: None, certify: None }
}

pub fn lines() -> Vec<String> {
    ["Signé par Élodie Martin", "Le 23/12/2026 à 10:42", "Motif : bon pour accord"].map(String::from).to_vec()
}

pub fn run(base: &[u8], req: &Request) -> Result<Vec<u8>, String> {
    let signer = certs::open(&identity().1).unwrap();
    sign(base, req, signer.room(), &|parts| signer.sign(parts)).map_err(|e| e.to_string())
}

/// Signatures d'un fichier : étendue et contenu.
fn signatures(bytes: &[u8]) -> Vec<([usize; 4], Vec<u8>)> {
    let d = Document::load_mem(bytes).unwrap();
    let mut out: Vec<_> = d
        .objects
        .values()
        .filter_map(|o| o.as_dict().ok())
        .filter(|s| s.has(b"ByteRange"))
        .map(|s| {
            let r: Vec<usize> = s.get(b"ByteRange").unwrap().as_array().unwrap().iter().map(|n| n.as_i64().unwrap() as usize).collect();
            (r.try_into().unwrap(), s.get(b"Contents").unwrap().as_str().unwrap().to_vec())
        })
        .collect();
    out.sort_by_key(|(r, _): &([usize; 4], _)| r[2]);
    out
}

fn check(bytes: &[u8], (r, cms): &([usize; 4], Vec<u8>)) -> Result<Identity, String> {
    // Tout le fichier de cette version, sauf la signature entre chevrons.
    assert_eq!(r[0], 0);
    assert_eq!((bytes[r[1]], bytes[r[2] - 1]), (b'<', b'>'));
    assert_eq!(r[2] - r[1] - 2, cms.len() * 2);
    certs::verify(cms, &[&bytes[..r[1]], &bytes[r[2]..r[2] + r[3]]]).map_err(|e| e.to_string())
}

pub fn add_field(base: &[u8], edit: impl FnOnce(&mut IncrementalDocument, ObjectId)) -> Vec<u8> {
    let doc = Document::load_mem(base).unwrap();
    let root = doc.trailer.get(b"Root").unwrap().as_reference().unwrap();
    let mut inc = IncrementalDocument::create_from(base.to_vec(), doc);
    inc.opt_clone_object_to_new_document(root).unwrap();
    edit(&mut inc, root);
    let mut out = Vec::new();
    inc.save_to(&mut out).unwrap();
    out
}

#[test]
fn identity_file_is_created_and_protected() {
    let (id, source) = identity();
    assert_eq!(id.name, "Élodie \"Lo\" Martin, juriste");
    assert!(id.self_signed && id.problem.is_none() && id.id.len() == 40, "{id:?}");
    let years = (id.until - id.from) as f64 / 86_400_000.0 / 365.25;
    assert!((years - 5.0).abs() < 0.01 && (certs::now_ms() - id.from - 60_000).abs() < 120_000, "{years} ans, {id:?}");
    assert_eq!(certs::open(source).unwrap().identity(), *id);

    let Source::File { path, .. } = source else { unreachable!() };
    let err = |s: Source| certs::open(&s).err().unwrap().to_string();
    assert_eq!(err(Source::File { path: path.clone(), password: "faux".into() }), "wrong_password");
    assert_eq!(err(Source::File { path: temp("absent.pfx"), password: String::new() }), "bad_file");
    let junk = temp("autre.pfx");
    std::fs::write(&junk, b"%PDF-1.7 pas une identite").unwrap();
    assert_eq!(err(Source::File { path: junk, password: PASSWORD.into() }), "bad_file");
    assert_eq!(err(Source::Store { id: id.id.clone() }), "not_found");
    // Rien n'a été installé dans Windows.
    assert!(certs::list().unwrap().iter().all(|i| i.id != id.id));

    let new = |name: &str, pw: &str| certs::create(&NewIdentity { name: name.into(), organization: String::new(), email: String::new(), file: Some((temp("refus.pfx"), pw.into())) }).unwrap_err().to_string();
    assert_eq!(new("  ", PASSWORD), "bad_name");
    assert_eq!(new(&"x".repeat(65), PASSWORD), "bad_name");
    assert_eq!(new("Jean", "court"), "short_password");
    assert!(!temp("refus.pfx").exists());
}

#[test]
fn signature_covers_everything_and_detects_changes() {
    let pdfium = pdfium();
    let base = blank(0, false, false);
    let l = lines();
    let out = run(&base, &request(frame(&pdfium, &base), None, &l)).unwrap();
    if let Ok(p) = std::env::var("PDFREADER_SIGN_OUT") {
        std::fs::write(p, &out).unwrap();
    }
    assert!(out.starts_with(&base), "le fichier d'origine est gardé");
    let sigs = signatures(&out);
    assert_eq!(sigs.len(), 1);
    let (r, cms) = &sigs[0];
    assert_eq!(r[2] + r[3], out.len(), "jusqu'à la fin du fichier");
    assert_eq!(check(&out, &sigs[0]).unwrap().name, identity().0.name);

    // Un octet changé avant ou après la signature : refusée.
    for at in [20, r[1] - 5, r[2] + 3, out.len() - 8] {
        let mut bad = out.clone();
        bad[at] ^= 1;
        assert!(certs::verify(cms, &[&bad[..r[1]], &bad[r[2]..]]).is_err(), "octet {at}");
    }

    // CAdES : certificat du signataire couvert (son SHA-256), pas d'heure de signature dans le CMS.
    let has = |what: &[u8]| cms.windows(what.len()).any(|w| w == what);
    assert!(has(&[0x06, 0x0B, 0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x02, 0x2F]), "signing-certificate-v2");
    assert!(!has(&[0x06, 0x09, 0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x05]), "signing-time");
    assert!(cms.iter().rev().take_while(|b| **b == 0).count() > 1000, "de la marge reste");

    let d = Document::load_mem(&out).unwrap();
    let form = d.get_dictionary(d.catalog().unwrap().get(b"AcroForm").unwrap().as_reference().unwrap()).unwrap();
    assert_eq!(form.get(b"SigFlags").unwrap().as_i64().unwrap(), 3);
    let sig = d.objects.values().filter_map(|o| o.as_dict().ok()).find(|s| s.has(b"ByteRange")).unwrap();
    assert_eq!(sig.get(b"SubFilter").unwrap().as_name().unwrap(), b"ETSI.CAdES.detached");
    let date = String::from_utf8(sig.get(b"M").unwrap().as_str().unwrap().to_vec()).unwrap();
    assert!(date.len() == 17 && date.starts_with("D:20") && date.ends_with('Z'), "{date}");
    let reread = pdfium.load_pdf_from_byte_slice(&out, None).unwrap();
    assert_eq!(reread.signatures().len(), 1);
}

#[test]
fn frame_is_drawn_upright_on_turned_and_cropped_pages() {
    let pdfium = pdfium();
    let l = lines();
    for (rot, crop) in [(0, false), (90, false), (180, true), (270, true), (90, true)] {
        let base = blank(rot, crop, false);
        let out = run(&base, &request(frame(&pdfium, &base), None, &l)).unwrap();
        let doc = pdfium.load_pdf_from_byte_slice(&out, None).unwrap();
        let page = doc.pages().get(0).unwrap();
        let f = eng::fill::fields(&doc, &page, 0).remove(0);
        assert_eq!((f.kind, f.name.as_str()), ("signature", "Signature 1"));
        assert!(f.rect.iter().zip([60.0, 100.0, 200.0, 70.0]).all(|(a, b)| (a - b).abs() < 0.6), "{rot} : {:?}", f.rect);
        let t = eng::render_page(&page, 2.0).unwrap();
        let ink = |x0: i32, y0: i32, x1: i32, y1: i32| (y0 * 2..y1 * 2).flat_map(|y| (x0 * 2..x1 * 2).map(move |x| (x, y))).filter(|(x, y)| t.rgba[((y * t.width + x) * 4) as usize] < 110).count();
        let inside = ink(60, 100, 260, 170);
        assert!(inside > 300, "{rot} : {inside} pixels écrits");
        assert_eq!(ink(0, 0, t.width / 2, t.height / 2), inside, "{rot} : rien hors du cadre");
        // Droit : trois lignes alignées à gauche, donc plus d'encre à gauche qu'à droite.
        assert!(ink(60, 100, 160, 170) > ink(160, 100, 260, 170), "{rot} : texte à l'endroit");
        // Trois lignes séparées par du blanc.
        let rows: Vec<bool> = (100..170).map(|y| ink(60, y, 260, y + 1) > 0).collect();
        assert_eq!(rows.windows(2).filter(|w| !w[0] && w[1]).count(), 3, "{rot} : trois lignes");
    }
}

#[test]
fn second_signature_keeps_the_first_valid() {
    let pdfium = pdfium();
    let base = blank(0, false, true);
    let l = lines();
    let one = run(&base, &request(frame(&pdfium, &base), Some(0), &l)).unwrap();
    let d = Document::load_mem(&one).unwrap();
    assert_eq!(d.objects.values().filter_map(|o| o.as_dict().ok()).filter(|w| w.get(b"FT").and_then(|t| t.as_name()).is_ok_and(|t| t == b"Sig")).count(), 1, "champ existant rempli, pas de nouveau champ");
    let two = run(&one, &request(frame(&pdfium, &one), None, &l)).unwrap();
    assert!(two.starts_with(&one));
    let sigs = signatures(&two);
    assert_eq!(sigs.len(), 2);
    for s in &sigs {
        check(&two, s).unwrap();
    }
    let doc = pdfium.load_pdf_from_byte_slice(&two, None).unwrap();
    let names: Vec<_> = eng::fill::fields(&doc, &doc.pages().get(0).unwrap(), 0).into_iter().map(|f| f.name).collect();
    assert_eq!(names, ["Bon pour accord", "Nom", "Signature 1"]);

    let refuse = |field| run(&two, &request(frame(&pdfium, &two), Some(field), &l)).unwrap_err();
    assert_eq!(refuse(0), "signed_field");
    assert_eq!(refuse(1), "not_a_signature");
    assert_eq!(refuse(9), "field_not_found");
}

/// Commenter un document signé puis l'enregistrer ne casse pas la signature.
#[test]
fn comment_after_signing_keeps_it_valid() {
    let pdfium = pdfium();
    let base = blank(0, false, true);
    let l = lines();
    let one = run(&base, &request(frame(&pdfium, &base), Some(0), &l)).unwrap();
    let doc = pdfium.load_pdf_from_byte_slice(&one, None).unwrap();
    let field = |d: &PdfDocument, i: usize| eng::fill::fields(d, &d.pages().get(0).unwrap(), 0).remove(i);
    assert!(field(&doc, 0).read_only && !field(&doc, 1).read_only);
    let mut page = doc.pages().get(0).unwrap();
    let _ = eng::annotations::add_note(&mut page, 50.0, 50.0, "Reçu", [255, 225, 77], "Essai");
    drop(page);
    eng::fill::set_field(&doc, &doc.pages().get(0).unwrap(), 1, &eng::fill::FieldInput::Text { value: "Martin".into() }).unwrap();
    let mut two = Vec::new();
    doc.save_to_writer_with_flags(&mut two, 1).unwrap();
    assert!(two.starts_with(&one) && two.len() > one.len());
    check(&two, &signatures(&two)[0]).unwrap();
    // Puis une seconde signature, sur cette nouvelle version.
    let three = run(&two, &request(frame(&pdfium, &two), None, &l)).unwrap();
    for s in &signatures(&three) {
        check(&three, s).unwrap();
    }
    let last = pdfium.load_pdf_from_byte_slice(&three, None).unwrap();
    assert_eq!(last.signatures().iter().filter(|s| !s.bytes().is_empty()).count(), 2);
}

#[test]
fn refuses_what_it_cannot_sign_properly() {
    let pdfium = pdfium();
    let base = blank(0, false, false);
    let l = lines();
    let f = frame(&pdfium, &base);
    let xfa = add_field(&base, |inc, root| {
        inc.new_document.get_object_mut(root).unwrap().as_dict_mut().unwrap().set("AcroForm", dictionary! {"Fields"=>Object::Array(vec![]),"XFA"=>Object::string_literal("x")});
    });
    assert_eq!(run(&xfa, &request(f, None, &l)).unwrap_err(), "xfa");
    let certified = |p: i64| {
        add_field(&base, |inc, root| {
            let lock = dictionary! {"Type"=>"Sig","Reference"=>vec![Object::Dictionary(dictionary! {"TransformMethod"=>"DocMDP","TransformParams"=>dictionary! {"P"=>p}})]};
            inc.new_document.get_object_mut(root).unwrap().as_dict_mut().unwrap().set("Perms", dictionary! {"DocMDP"=>lock});
        })
    };
    assert_eq!(run(&certified(1), &request(f, None, &l)).unwrap_err(), "certified");
    assert!(run(&certified(2), &request(f, None, &l)).is_ok(), "signatures permises");
    assert!(run(b"%PDF-1.7 rien", &request(f, None, &l)).unwrap_err().starts_with("unreadable"));
    let mut far = request(f, None, &l);
    far.page = 7;
    assert_eq!(run(&base, &far).unwrap_err(), "bad_page");
    // Le signataire échoue : l'erreur remonte telle quelle.
    let e = sign(&base, &request(f, None, &l), 9000, &|_| anyhow::bail!("cancelled")).unwrap_err();
    assert_eq!(e.to_string(), "cancelled");
    if let Some(p) = corpus("09-chiffre-aes256.pdf") {
        assert_eq!(run(&std::fs::read(p).unwrap(), &request(f, None, &l)).unwrap_err(), "encrypted");
    }
}

#[test]
fn drawn_signature_and_foreign_letters_are_images() {
    let pdfium = pdfium();
    let base = blank(0, false, false);
    let png = |color: [u8; 4]| {
        let img = image::RgbaImage::from_fn(120, 60, |x, y| if (x / 10 + y / 10) % 2 == 0 { image::Rgba(color) } else { image::Rgba([0, 0, 0, 0]) });
        let mut b = std::io::Cursor::new(Vec::new());
        img.write_to(&mut b, image::ImageFormat::Png).unwrap();
        b.into_inner()
    };
    let (red, blue) = (png([220, 0, 0, 255]), png([0, 0, 220, 255]));
    let l = lines();
    let mut req = request(frame(&pdfium, &base), None, &l);
    req.picture = Some(&red);
    req.text_image = Some(&blue);
    let out = run(&base, &req).unwrap();
    check(&out, &signatures(&out)[0]).unwrap();
    let doc = pdfium.load_pdf_from_byte_slice(&out, None).unwrap();
    let t = eng::render_page(&doc.pages().get(0).unwrap(), 1.0).unwrap();
    let mean_x = |c: usize| {
        let xs: Vec<i32> = (0..t.width * t.height).filter(|i| { let p = &t.rgba[(i * 4) as usize..]; p[c] > 180 && p[1] < 60 && p[2 - c] < 60 }).map(|i| i % t.width).collect();
        assert!(xs.len() > 200, "couleur {c} : {} pixels", xs.len());
        xs.iter().sum::<i32>() / xs.len() as i32
    };
    assert!(mean_x(0) < mean_x(2), "signature dessinée à gauche, texte à droite");
    // Le fond reste transparent : pas de noir autour des lettres.
    assert!(!t.rgba.as_chunks::<4>().0.iter().any(|p| p[0] < 60 && p[1] < 60 && p[2] < 60));
    assert!(eng::sign::writable("Élodie Œuvré, 5 € ?") && !eng::sign::writable("Łukasz") && !eng::sign::writable("田中"));
    // Zone invisible ou minuscule : pas d'erreur.
    req.rect = [10.0, 10.0, 0.0, 0.0];
    assert!(run(&base, &req).is_ok());
}

#[test]
fn whole_corpus_can_be_signed() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/generated");
    let Ok(files) = std::fs::read_dir(&dir) else { return };
    let pdfium = pdfium();
    let l = lines();
    let mut n = 0;
    for f in files.flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "pdf") && p.metadata().unwrap().len() < 20 << 20) {
        let name = f.file_name().unwrap().to_string_lossy().into_owned();
        let base = std::fs::read(&f).unwrap();
        let Ok(doc) = pdfium.load_pdf_from_byte_slice(&base, None) else { continue };
        if eng::is_encrypted(&doc) {
            continue;
        }
        let out = run(&base, &request(frame(&pdfium, &base), None, &l)).unwrap_or_else(|e| panic!("{name} : {e}"));
        check(&out, signatures(&out).last().unwrap()).unwrap_or_else(|e| panic!("{name} : {e}"));
        let after = pdfium.load_pdf_from_byte_slice(&out, None).unwrap();
        assert_eq!(after.pages().len(), doc.pages().len(), "{name}");
        // Hors du cadre, la première page n'a pas bougé.
        let (a, b) = (eng::render_page(&doc.pages().get(0).unwrap(), 1.0).unwrap(), eng::render_page(&after.pages().get(0).unwrap(), 1.0).unwrap());
        let moved = (0..a.width * a.height).filter(|i| { let (x, y) = (i % a.width, i / a.width); !((58..=262).contains(&x) && (98..=172).contains(&y)) && a.rgba[(i * 4) as usize..][..3] != b.rgba[(i * 4) as usize..][..3] }).count();
        assert_eq!(moved, 0, "{name}");
        n += 1;
    }
    eprintln!("{n} fichiers signés");
}

/// À la main : ajoute une identité aux certificats de Windows, signe avec, puis la retire.
#[test]
#[ignore = "touche au magasin de certificats de l'utilisateur"]
fn real_windows_store() {
    let count = certs::list().unwrap().len();
    let id = certs::create(&NewIdentity { name: "Essai PDFReader (à supprimer)".into(), organization: String::new(), email: String::new(), file: None }).unwrap();
    let job = std::panic::catch_unwind(|| {
        assert!(certs::list().unwrap().contains(&id));
        let signer = certs::open(&Source::Store { id: id.id.clone() }).unwrap();
        let cms = signer.sign(&[b"abc", b"def"]).unwrap();
        assert_eq!(certs::verify(&cms, &[b"abcdef"]).unwrap().id, id.id);
    });
    certs::remove(&id.id).unwrap();
    assert!(job.is_ok());
    assert_eq!(certs::list().unwrap().len(), count, "rien ne reste");
}

/// À la main : signe avec les fichiers .pfx du dossier PDFREADER_SIGN_PFX (mot de passe « essai »).
#[test]
#[ignore = "demande des fichiers .pfx"]
fn foreign_identities() {
    let l = lines();
    let base = blank(0, false, false);
    for f in std::fs::read_dir(std::env::var("PDFREADER_SIGN_PFX").unwrap()).unwrap().flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "pfx")) {
        let signer = certs::open(&Source::File { path: f.clone(), password: "essai".into() }).unwrap();
        println!("{} : {:?}", f.display(), signer.identity());
        let out = sign(&base, &request(eng::Frame::plain(400.0, 600.0), None, &l), signer.room(), &|p| signer.sign(p)).unwrap();
        assert_eq!(check(&out, &signatures(&out)[0]).unwrap(), signer.identity());
        std::fs::write(f.with_extension("pdf"), &out).unwrap();
    }
}
