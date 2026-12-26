//! Phase 2, « Valider une signature numérique » : signatures intactes, changements permis ou non faits
//! après elles, et signatures d'autres logiciels.
#![cfg(windows)]

use lopdf::{Dictionary, Document, IncrementalDocument, Object, ObjectId, Stream, dictionary};
use pdfreader_engine as eng;
use pdfreader_engine::certcheck::Trust;
use pdfreader_engine::sign::Request;
use pdfreader_engine::signatures::{Change, Purpose, Report, Verdict, check, pdf_date};

use crate::common::{corpus, pdfium};
use crate::sign::{add_field, blank, frame, identity, lines, request, run};

fn signed(base: &[u8], field: Option<i32>) -> Vec<u8> {
    let l = lines();
    let f = frame(&pdfium(), base);
    run(base, &request(f, field, &l)).unwrap()
}

fn reports(bytes: &[u8]) -> Vec<Report> {
    let pages = Document::load_mem(bytes).unwrap().page_iter().count();
    check(bytes, None, pages).unwrap()
}

fn only(bytes: &[u8]) -> Report {
    let mut l = reports(bytes);
    assert_eq!(l.len(), 1);
    l.remove(0)
}

/// Mise à jour ajoutée au fichier, comme le ferait un autre logiciel.
fn edit(base: &[u8], f: impl FnOnce(&mut Editor)) -> Vec<u8> {
    add_field(base, |inc, root| {
        let page = inc.get_prev_documents().page_iter().next().unwrap();
        f(&mut Editor { inc, root, page });
    })
}

struct Editor<'a> {
    inc: &'a mut IncrementalDocument,
    root: ObjectId,
    page: ObjectId,
}

impl Editor<'_> {
    fn dict(&mut self, id: ObjectId) -> &mut Dictionary {
        self.inc.opt_clone_object_to_new_document(id).unwrap();
        self.inc.new_document.get_object_mut(id).unwrap().as_dict_mut().unwrap()
    }
    fn page(&mut self) -> &mut Dictionary {
        self.dict(self.page)
    }
    fn catalog(&mut self) -> &mut Dictionary {
        self.dict(self.root)
    }
    fn add(&mut self, o: impl Into<Object>) -> ObjectId {
        self.inc.new_document.add_object(o)
    }
    /// Premier objet dont le dictionnaire répond au critère.
    fn find(&self, f: impl Fn(&Dictionary) -> bool) -> ObjectId {
        *self.inc.get_prev_documents().objects.iter().find(|(_, o)| o.as_dict().is_ok_and(&f)).unwrap().0
    }
    fn annotate(&mut self, d: Dictionary) -> ObjectId {
        let id = self.add(d);
        let mut list = self.inc.get_prev_documents().get_dictionary(self.page).unwrap().get(b"Annots").and_then(|a| a.as_array()).cloned().unwrap_or_default();
        list.push(id.into());
        self.page().set("Annots", list);
        id
    }
}

/// Page avec texte, police, image et champs ; ressources héritées de l'arbre des pages.
fn rich() -> Vec<u8> {
    add_field(&blank(0, false, true), |inc, root| {
        let tree = inc.get_prev_documents().get_dictionary(root).unwrap().get(b"Pages").unwrap().as_reference().unwrap();
        let page = inc.get_prev_documents().page_iter().next().unwrap();
        let font = inc.new_document.add_object(dictionary! {"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica"});
        let form = inc.new_document.add_object(Stream::new(dictionary! {"Type"=>"XObject","Subtype"=>"Form","BBox"=>vec![0.into(),0.into(),50.into(),50.into()]}, b"0 0 50 50 re f".to_vec()));
        let content = inc.new_document.add_object(Stream::new(dictionary! {}, b"BT /F 14 Tf 40 520 Td (Prix : 100 euros) Tj ET q 1 0 0 1 300 500 cm /X Do Q".to_vec()));
        // Un piège : une police qui se dit « page » pour échapper à la comparaison.
        let state = inc.new_document.add_object(dictionary! {"Type"=>"Page","CA"=>1});
        inc.opt_clone_object_to_new_document(tree).unwrap();
        inc.opt_clone_object_to_new_document(page).unwrap();
        let d = inc.new_document.get_object_mut(tree).unwrap().as_dict_mut().unwrap();
        d.set("Resources", dictionary! {"Font"=>dictionary!{"F"=>font},"XObject"=>dictionary!{"X"=>form},"ExtGState"=>dictionary!{"G"=>state}});
        inc.new_document.get_object_mut(page).unwrap().as_dict_mut().unwrap().set("Contents", content);
    })
}

#[test]
fn fresh_signature_is_valid() {
    let r = only(&signed(&rich(), Some(0)));
    assert_eq!((r.verdict, r.purpose, r.current), (Verdict::Valid, Purpose::Approval, true), "{r:?}");
    assert_eq!((r.field.as_str(), r.page, r.reason.as_str(), r.location.as_str(), r.hash.as_str()), ("Bon pour accord", Some(0), "Bon pour accord", "Orléans", "SHA-256"));
    assert!((r.date.unwrap() - eng::certs::now_ms()).abs() < 60_000);
    assert!(r.changes.is_empty() && r.stamp.is_none());
    let s = r.signer.unwrap();
    assert_eq!((s.name.as_str(), s.trust, s.mine, s.expired, s.sha256.len()), (identity().0.name.as_str(), Trust::SelfSigned, false, false, 64));
    assert!(reports(&rich()).is_empty(), "champ vide : aucune signature");
    // L'affichage et la vérification ne lisent pas le même document : rien n'est garanti.
    let r = check(&signed(&rich(), Some(0)), None, 2).unwrap().remove(0);
    assert_eq!((r.verdict, r.breaking.as_slice()), (Verdict::Changed, &[Change::Unknown][..]));
}

#[test]
fn altered_bytes_are_seen() {
    let good = signed(&rich(), Some(0));
    let at = |what: &[u8]| good.windows(what.len()).rposition(|w| w == what).unwrap();
    let price = good.windows(3).position(|w| w == b"100").unwrap();
    let mut bad = good.clone();
    bad[price] = b'9';
    let r = only(&bad);
    assert_eq!((r.verdict, r.signer.is_none()), (Verdict::Broken, true), "{r:?}");
    // Signature elle-même abîmée.
    let hex = at(b"/Contents<") + 10;
    for (i, c) in [(hex, b'F'), (hex + 900, if good[hex + 900] == b'0' { b'1' } else { b'0' })] {
        let mut bad = good.clone();
        bad[i] = c;
        assert!(matches!(only(&bad).verdict, Verdict::Broken | Verdict::Damaged), "octet {i}");
    }
    // Texte caché dans la partie non couverte, étendue raccourcie ou fausse.
    let mut bad = good.clone();
    let end = hex + good[hex..].iter().position(|c| *c == b'>').unwrap();
    bad[end - 20..end].copy_from_slice(b"> /Reason (autre) /X");
    assert!(check(&bad, None, 1).map_or(true, |l| l.iter().all(|r| r.verdict == Verdict::Damaged)));
    let range = at(b"/ByteRange");
    let mut bad = good.clone();
    let first = range + good[range..].iter().position(|c| *c == b'0').unwrap();
    bad[first] = b'5';
    assert_eq!(only(&bad).verdict, Verdict::Damaged);
}

/// Le parcours normal : commenter, remplir, puis une deuxième signature.
#[test]
fn allowed_changes_keep_it_valid() {
    let one = signed(&rich(), Some(0));
    let two = {
        let pdfium = pdfium();
        let doc = pdfium.load_pdf_from_byte_slice(&one, None).unwrap();
        let mut page = doc.pages().get(0).unwrap();
        let _ = eng::annotations::add_note(&mut page, 50.0, 50.0, "Reçu", [255, 225, 77], "Essai");
        drop(page);
        let mut noted = Vec::new();
        doc.save_to_writer_with_flags(&mut noted, 1).unwrap();
        if let Ok(p) = std::env::var("PDFREADER_SIGN_OUT") {
            std::fs::write(p, &noted).unwrap();
        }
        let r = only(&noted);
        assert_eq!((r.verdict, r.current, r.changes.as_slice()), (Verdict::Valid, false, &[Change::Comments][..]), "{r:?}");
        eng::fill::set_field(&doc, &doc.pages().get(0).unwrap(), 1, &eng::fill::FieldInput::Text { value: "Martin".into() }).unwrap();
        let mut out = Vec::new();
        doc.save_to_writer_with_flags(&mut out, 1).unwrap();
        out
    };
    let r = only(&two);
    assert_eq!((r.verdict, r.changes.as_slice(), r.filled.as_slice()), (Verdict::Valid, &[Change::Filled, Change::Comments][..], &["Nom".to_string()][..]), "{r:?}");
    let three = signed(&two, None);
    let l = reports(&three);
    assert_eq!(l.iter().map(|r| (r.field.as_str(), r.verdict, r.current, r.end)).collect::<Vec<_>>(), [("Bon pour accord", Verdict::Valid, false, one.len()), ("Signature 1", Verdict::Valid, true, three.len())]);
    assert_eq!(l[0].changes, [Change::Signed, Change::Filled, Change::Comments]);
    assert!(only(&three[..l[0].end]).current, "la version signée se rouvre seule");
}

#[test]
fn later_edits_are_reported() {
    let good = signed(&rich(), Some(0));
    let is = |k: &'static [u8], v: &'static [u8]| move |d: &Dictionary| d.get(k).and_then(|n| n.as_name()).is_ok_and(|n| n == v);
    type Edit = Box<dyn Fn(&mut Editor)>;
    let cases: Vec<(&str, Option<Change>, Edit)> = vec![
        ("rien", None, Box::new(|e| { e.page(); })),
        ("métadonnées", None, Box::new(|e| { let m = e.add(Stream::new(dictionary! {}, b"<x/>".to_vec())); e.catalog().set("Metadata", m); })),
        ("archivage", Some(Change::Archive), Box::new(|e| { e.catalog().set("DSS", dictionary! {"Certs"=>Object::Array(vec![])}); })),
        ("signets", Some(Change::Bookmarks), Box::new(|e| { let o = e.add(dictionary! {"Count"=>0}); e.catalog().set("Outlines", o); })),
        ("contenu remplacé", Some(Change::Content), Box::new(|e| { let c = e.add(Stream::new(dictionary! {}, b"BT /F 14 Tf 40 520 Td (Prix : 900 euros) Tj ET".to_vec())); e.page().set("Contents", c); })),
        ("même objet de contenu", Some(Change::Content), Box::new(|e| {
            let id = e.inc.get_prev_documents().get_dictionary(e.page).unwrap().get(b"Contents").unwrap().as_reference().unwrap();
            e.inc.new_document.set_object(id, Stream::new(dictionary! {}, b"BT /F 14 Tf 40 520 Td (Prix : 900 euros) Tj ET".to_vec()));
        })),
        ("police", Some(Change::Content), Box::new(move |e| { let id = e.find(is(b"BaseFont", b"Helvetica")); e.dict(id).set("BaseFont", "Symbol"); })),
        ("dessin réutilisé", Some(Change::Content), Box::new(|e| {
            let id = *e.inc.get_prev_documents().objects.iter().find(|(_, o)| o.as_stream().is_ok_and(|s| s.dict.get(b"Subtype").and_then(|n| n.as_name()).is_ok_and(|n| n == b"Form") && s.content.starts_with(b"0 0 50"))).unwrap().0;
            e.inc.new_document.set_object(id, Stream::new(dictionary! {"Type"=>"XObject","Subtype"=>"Form","BBox"=>vec![0.into(),0.into(),50.into(),50.into()]}, b"1 0 0 rg 0 0 50 50 re f".to_vec()));
        })),
        ("faux objet page", Some(Change::Content), Box::new(|e| { let id = e.find(|d| d.has(b"CA")); e.dict(id).set("CA", 0); })),
        ("ressources héritées", Some(Change::Content), Box::new(|e| { let id = e.find(|d| d.has(b"Kids") && d.has(b"Count")); e.dict(id).set("Resources", dictionary! {}); })),
        ("page rognée", Some(Change::Content), Box::new(|e| e.page().set("CropBox", vec![0.into(), 0.into(), 400.into(), 300.into()]))),
        ("page pivotée", Some(Change::Content), Box::new(|e| e.page().set("Rotate", 180))),
        ("page ajoutée", Some(Change::Pages), Box::new(|e| {
            let tree = e.find(|d| d.has(b"Kids") && d.has(b"Count"));
            let new = e.add(dictionary! {"Type"=>"Page","Parent"=>tree,"MediaBox"=>vec![0.into(),0.into(),100.into(),100.into()]});
            let page = e.page;
            let d = e.dict(tree);
            d.set("Kids", vec![new.into(), page.into()]);
            d.set("Count", 2);
        })),
        ("champ ajouté", Some(Change::Fields), Box::new(|e| { e.annotate(dictionary! {"Subtype"=>"Widget","FT"=>"Tx","T"=>Object::string_literal("Prix"),"V"=>Object::string_literal("900"),"Rect"=>vec![40.into(),500.into(),200.into(),540.into()]}); })),
        ("champ déplacé", Some(Change::Fields), Box::new(move |e| { let id = e.find(is(b"FT", b"Tx")); e.dict(id).set("Rect", vec![0.into(), 0.into(), 400.into(), 400.into()]); })),
        ("champs retirés", Some(Change::Fields), Box::new(|e| { e.page().remove(b"Annots"); })),
        ("signature redessinée", Some(Change::Signature), Box::new(move |e| { let id = e.find(is(b"FT", b"Sig")); let look = e.add(Stream::new(dictionary! {"Subtype"=>"Form"}, vec![])); e.dict(id).set("AP", dictionary! {"N"=>look}); })),
        ("motif réécrit", Some(Change::Signature), Box::new(|e| { let id = e.find(|d| d.has(b"ByteRange")); e.dict(id).set("Reason", Object::string_literal("Refus")); })),
        ("calques", Some(Change::Document), Box::new(|e| e.catalog().set("OCProperties", dictionary! {"OCGs"=>Object::Array(vec![])}))),
        ("action à l'ouverture", Some(Change::Document), Box::new(|e| e.catalog().set("OpenAction", dictionary! {"S"=>"JavaScript","JS"=>Object::string_literal("app.alert(1)")}))),
        ("dessin posé dessus", Some(Change::Comments), Box::new(|e| { e.annotate(dictionary! {"Subtype"=>"Square","Rect"=>vec![0.into(),0.into(),400.into(),600.into()]}); })),
        ("valeur changée", Some(Change::Filled), Box::new(move |e| { let id = e.find(is(b"FT", b"Tx")); e.dict(id).set("V", Object::string_literal("900")); })),
        ("champ de signature prévu", Some(Change::Signed), Box::new(|e| { e.annotate(dictionary! {"Subtype"=>"Widget","FT"=>"Sig","T"=>Object::string_literal("Témoin"),"Rect"=>vec![40.into(),50.into(),200.into(),90.into()]}); })),
    ];
    for (name, want, change) in cases {
        let r = only(&edit(&good, |e| change(e)));
        let mut wanted: Vec<Change> = want.into_iter().collect();
        if name == "champs retirés" {
            wanted.push(Change::Signature);
        }
        assert_eq!(r.changes, wanted, "{name}");
        let fine = want.is_none_or(|c| matches!(c, Change::Archive | Change::Bookmarks | Change::Comments | Change::Filled | Change::Signed));
        assert_eq!(r.verdict, if fine { Verdict::Valid } else { Verdict::Changed }, "{name}");
        // Ce qui est dit de la signature vient toujours de la version signée.
        assert_eq!((r.reason.as_str(), r.signer.is_some(), r.current), ("Bon pour accord", true, false), "{name}");
        assert_eq!(r.pages.is_empty(), want != Some(Change::Content), "{name}");
    }
}

/// Signature de l'auteur, qui limite les modifications, et champs verrouillés par un signataire.
#[test]
fn signer_rules_are_followed() {
    let certified = |level: Option<i64>, lock: Option<(&str, &[&str])>| {
        let mut refs: Vec<Object> = Vec::new();
        if let Some(p) = level {
            refs.push(dictionary! {"Type"=>"SigRef","TransformMethod"=>"DocMDP","TransformParams"=>dictionary! {"P"=>p}}.into());
        }
        if let Some((action, names)) = lock {
            refs.push(dictionary! {"TransformMethod"=>"FieldMDP","TransformParams"=>dictionary! {"Action"=>action,"Fields"=>names.iter().map(|n| Object::string_literal(*n)).collect::<Vec<_>>()}}.into());
        }
        // Les règles sont écrites dans le motif réservé, avant de signer.
        let signer = eng::certs::open(&identity().1).unwrap();
        let l = lines();
        let base = rich();
        let plain = run(&base, &request(frame(&pdfium(), &base), Some(0), &l)).unwrap();
        resign(&plain, refs, &signer)
    };
    let note = |b: &[u8]| edit(b, |e| { e.annotate(dictionary! {"Subtype"=>"Text","Rect"=>vec![0.into(),0.into(),20.into(),20.into()]}); });
    let fill = |b: &[u8]| edit(b, |e| { let id = e.find(|d| d.get(b"FT").and_then(|n| n.as_name()).is_ok_and(|n| n == b"Tx")); e.dict(id).set("V", Object::string_literal("x")); });
    let archive = |b: &[u8]| edit(b, |e| e.catalog().set("DSS", dictionary! {"Certs"=>Object::Array(vec![])}));
    let verdict = |b: &[u8]| { let r = only(b); (r.purpose == Purpose::Certification, r.verdict == Verdict::Valid) };
    for (level, comments, filling) in [(1, false, false), (2, false, true), (3, true, true)] {
        let c = certified(Some(level), None);
        assert_eq!(verdict(&c), (true, true), "niveau {level}");
        assert_eq!((verdict(&note(&c)), verdict(&fill(&c)), verdict(&archive(&c))), ((true, comments), (true, filling), (true, true)), "niveau {level}");
    }
    for (lock, ok) in [(("All", &[][..]), false), (("Include", &["Nom"][..]), false), (("Include", &["No"][..]), true), (("Exclude", &["Nom"][..]), true), (("Exclude", &["Autre"][..]), false)] {
        let c = certified(None, Some(lock));
        assert_eq!((verdict(&c), verdict(&fill(&c)), verdict(&note(&c))), ((false, true), (false, ok), (false, true)), "{lock:?}");
    }
}

/// Certification écrite par PDFReader : relue, respectée, une seule fois et en premier.
#[test]
fn author_can_certify() {
    let l = lines();
    let base = rich();
    let certify = |base: &[u8], field: Option<i32>, level: Option<u8>| {
        let f = frame(&pdfium(), base);
        run(base, &Request { certify: level, ..request(f, field, &l) })
    };
    let note = |b: &[u8]| edit(b, |e| { e.annotate(dictionary! {"Subtype"=>"Text","Rect"=>vec![0.into(),0.into(),20.into(),20.into()]}); });
    let fill = |b: &[u8]| edit(b, |e| { let id = e.find(|d| d.get(b"FT").and_then(|n| n.as_name()).is_ok_and(|n| n == b"Tx")); e.dict(id).set("V", Object::string_literal("x")); });
    for (level, comments, filling) in [(1u8, false, false), (2, false, true), (3, true, true)] {
        // Dans un champ existant, puis dans un cadre créé.
        for field in [Some(0), None] {
            let c = certify(&base, field, Some(level)).unwrap();
            assert!(c.starts_with(&base));
            let r = only(&c);
            assert_eq!((r.purpose, r.verdict, r.allowed, r.current), (Purpose::Certification, Verdict::Valid, Some(i64::from(level)), true), "niveau {level}");
            for (after, ok) in [(note(&c), comments), (fill(&c), filling)] {
                assert_eq!(only(&after).verdict == Verdict::Valid, ok, "niveau {level}");
                assert_eq!(eng::signatures::breaks_certification(&c, &after, None), !ok, "niveau {level}");
            }
            assert!(!eng::signatures::breaks_certification(&c, &c, None));

            // Un autre signataire ensuite : permis, sauf si l'auteur interdit tout.
            let second = certify(&c, None, None);
            if level == 1 {
                assert_eq!(second.unwrap_err(), "certified");
            } else {
                let second = second.unwrap();
                let r = reports(&second);
                assert_eq!(r.iter().map(|r| (r.purpose, r.verdict)).collect::<Vec<_>>(), [(Purpose::Certification, Verdict::Valid), (Purpose::Approval, Verdict::Valid)]);
                assert!(!eng::signatures::breaks_certification(&c, &second, None));
                assert_eq!(certify(&c, None, Some(2)).unwrap_err(), "already_signed");
            }
        }
    }
    // Après une signature simple : refusé, et rien à perdre.
    let plain = certify(&base, None, None).unwrap();
    assert_eq!((only(&plain).purpose, only(&plain).allowed), (Purpose::Approval, None));
    assert_eq!(certify(&plain, None, Some(1)).unwrap_err(), "already_signed");
    assert!(!eng::signatures::breaks_certification(&plain, &note(&plain), None));

    // PDFium lit le même niveau : c'est lui qui dit à l'application qu'un document est certifié.
    let c = certify(&base, None, Some(2)).unwrap();
    let pdfium = pdfium();
    let level = |b: &[u8]| pdfium.load_pdf_from_byte_slice(b, None).unwrap().signatures().iter().any(|s| s.modification_detection_permission().is_ok());
    assert!(level(&c) && !level(&plain));
}

/// Refait la signature d'un fichier en y ajoutant des règles (/Reference).
fn resign(plain: &[u8], refs: Vec<Object>, signer: &eng::certs::Signer) -> Vec<u8> {
    let mut d = Document::load_mem(plain).unwrap();
    let id = *d.objects.iter().find(|(_, o)| o.as_dict().is_ok_and(|d| d.has(b"ByteRange"))).unwrap().0;
    let sig = d.get_dictionary_mut(id).unwrap();
    sig.set("Reference", refs);
    let wide = || Object::Integer(9_999_999_999);
    sig.set("ByteRange", vec![0.into(), wide(), wide(), wide()]);
    let room = signer.room();
    sig.set("Contents", Object::String(vec![0xAB; room], lopdf::StringFormat::Hexadecimal));
    let mut out = Vec::new();
    d.save_to(&mut out).unwrap();
    let find = |out: &[u8], what: &[u8]| out.windows(what.len()).position(|w| w == what).unwrap();
    let a = find(&out, b"<ABABABAB");
    let b = a + 2 + room * 2;
    assert_eq!(out[b - 1], b'>');
    let r = find(&out, b"/ByteRange");
    let (o, c) = (r + find(&out[r..], b"["), r + find(&out[r..], b"]"));
    let text = format!("{:<w$}", format!("0 {a} {b} {}", out.len() - b), w = c - o - 1);
    out[o + 1..c].copy_from_slice(text.as_bytes());
    let cms: String = signer.sign(&[&out[..a], &out[b..]]).unwrap().iter().map(|b| format!("{b:02X}")).collect();
    out[a + 1..b - 1].fill(b'0');
    out[a + 1..a + 1 + cms.len()].copy_from_slice(cms.as_bytes());
    out
}

/// Fichiers signés par OpenSSL (voir data/signed/make.py).
#[test]
fn other_software_signatures() {
    let get = |name: &str| only(&std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/data/signed/{name}.pdf"))).unwrap());
    let day = |s: &str| pdf_date(s).unwrap();
    // Tous les fichiers sont essayés avant de conclure : le résultat peut dépendre de la version de Windows.
    let mut wrong = Vec::new();
    for (name, who, hash) in [("rsa-sha512", "Camille Essai", "SHA-512"), ("ec-horodate", "Dominique Essai", "SHA-256"), ("rsa-pss", "Camille Essai", "SHA-256"), ("ancien-sha1", "Camille Essai", "SHA-1")] {
        let r = get(name);
        if (r.verdict, r.current, r.hash.as_str()) != (Verdict::Valid, true, hash) {
            wrong.push(format!("{name} : {r:?}"));
            continue;
        }
        let s = r.signer.unwrap();
        assert_eq!((s.name.as_str(), s.issuer.as_str(), s.trust, s.expired), (who, "Autorite fictive PDFReader", Trust::UnknownIssuer, false), "{name}");
        assert!(r.date.is_some_and(|d| (d - day("D:20261224")).abs() < 400 * 86_400_000), "{name} : date du signataire");
        assert_eq!(r.stamp.map(|s| (s.by, s.trusted)), (name == "ec-horodate").then(|| ("Horodatage fictif".to_string(), false)), "{name}");
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    let old = get("perime");
    assert_eq!((old.verdict, old.date), (Verdict::Valid, Some(day("D:20200615120000Z"))));
    assert!(old.signer.unwrap().expired);
    let t = get("horodatage");
    assert_eq!((t.verdict, t.purpose, t.stamp.unwrap().by.as_str()), (Verdict::Valid, Purpose::Timestamp, "Horodatage fictif"));
    let x = get("tres-ancien");
    assert_eq!((x.verdict, x.name.as_str()), (Verdict::Unsupported, "Camille Essai"));

    // Un octet changé : aucune n'est plus valable.
    for name in ["rsa-sha512", "ec-horodate", "rsa-pss", "ancien-sha1", "perime", "horodatage"] {
        let mut b = std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/data/signed/{name}.pdf"))).unwrap();
        let i = b.windows(7).position(|w| w == b"Contrat").unwrap();
        b[i] = b'X';
        assert_eq!(only(&b).verdict, Verdict::Broken, "{name}");
    }

    // RSA-PSS est contrôlé ici, pas par la fonction de Windows : signature, date et réglage changés.
    let pss = std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/signed/rsa-pss.pdf")).unwrap();
    let start = pss.windows(10).rposition(|w| w == b"/Contents<").unwrap() + 10;
    let cms: Vec<u8> = (start..).step_by(2).map_while(|i| u8::from_str_radix(std::str::from_utf8(pss.get(i..i + 2)?).ok()?, 16).ok()).collect();
    let len = 4 + u16::from_be_bytes([cms[2], cms[3]]) as usize;
    let find = |what: &[u8]| cms[..len].windows(what.len()).rposition(|w| w == what).unwrap();
    // Dernier octet de la signature ; année de la date signée ; sel annoncé (20 en hexadécimal).
    for (what, at) in [("signature", len - 1), ("date", find(&[0x17, 0x0D]) + 3), ("sel", find(&[0x02, 0x01, 0x20]) + 2)] {
        let mut b = pss.clone();
        let changed = format!("{:02x}", cms[at] ^ 1);
        b[start + at * 2..start + at * 2 + 2].copy_from_slice(changed.as_bytes());
        assert_eq!(only(&b).verdict, Verdict::Broken, "rsa-pss : {what}");
    }
}

#[test]
fn dates_and_trusted_authorities() {
    assert_eq!(pdf_date("D:19700101000000Z"), Some(0));
    assert_eq!(pdf_date("D:20261223103000+01'00'"), pdf_date("D:20261223093000Z"));
    assert_eq!(pdf_date("D:20261223103000-0530"), pdf_date("D:20261223160000Z"));
    assert_eq!(pdf_date("2026"), pdf_date("D:20260101000000"));
    for bad in ["", "D:", "D:20261341", "D:2026é101", "hier"] {
        assert_eq!(pdf_date(bad), None, "{bad}");
    }
    for ms in [0i64, 951_782_400_000, 1_798_061_308_000, -86_400_000] {
        assert_eq!(eng::certs::from_civil(eng::certs::civil(ms)), Some(ms));
    }
    assert!(eng::certcheck::trusted_roots() > 0, "les autorités de Windows sont reconnues");
}

/// Tout le corpus, signé puis relu : toujours valable, et commenter ne change rien au verdict.
#[test]
fn whole_corpus_checks_out() {
    let Some(any) = corpus("01-texte-10p.pdf") else { return };
    for f in std::fs::read_dir(any.parent().unwrap()).unwrap().flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "pdf") && p.metadata().unwrap().len() < 20 << 20) {
        let name = f.file_name().unwrap().to_string_lossy().into_owned();
        let base = std::fs::read(&f).unwrap();
        let pdfium = pdfium();
        let Ok(doc) = pdfium.load_pdf_from_byte_slice(&base, None) else { continue };
        if eng::is_encrypted(&doc) {
            continue;
        }
        let l = lines();
        let one = run(&base, &request(eng::Frame::of(&doc.pages().get(0).unwrap()), None, &l)).unwrap();
        let r = only(&one);
        assert_eq!((r.verdict, r.current), (Verdict::Valid, true), "{name}");
        let doc = pdfium.load_pdf_from_byte_slice(&one, None).unwrap();
        let mut page = doc.pages().get(0).unwrap();
        let _ = eng::annotations::add_note(&mut page, 50.0, 50.0, "Reçu", [255, 225, 77], "Essai");
        drop(page);
        let mut two = Vec::new();
        doc.save_to_writer_with_flags(&mut two, 1).unwrap();
        let r = only(&two);
        assert_eq!((r.verdict, r.changes), (Verdict::Valid, vec![Change::Comments]), "{name}");
    }
}
